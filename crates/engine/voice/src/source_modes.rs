//! Specialized real-time sampler source-mode DSP engines:
//! - Tempo-synced multi-slice [`BeatMachineSpec`] sequencer
//! - Phase-locked cepstral formant-preserving STFT [`TimeMachineProSpec`] phase vocoder
//! - Transient-preserving WSOLA [`TimeMachine2Spec`]
//! - Classic granular OLA [`TimeMachine1Spec`]
//! - Pitch-locked harmonic formant [`ToneMachineSpec`] with DC blocker
//! - Variable-clock 12-bit DAC + 4-pole resonant SSM2044 reconstruction LP [`VintageDacSpec`]
//!
//! All processing is zero-allocation on the audio thread and denormal-safe.

use std::f32::consts::{PI, TAU};
use std::sync::LazyLock;

use kontra_dsp_core::{
    flush_f32 as flush32,
    math::{fast_exp2_f32, fast_log2_f32, fast_quarter_sine_f32, fast_tanh_f32},
};

#[inline(always)]
fn fast_hann_f32(p: f32) -> f32 {
    let s = fast_quarter_sine_f32(1.0 - (2.0 * p.clamp(0.0, 1.0) - 1.0).abs());
    s * s
}
use kontra_stream::{Decoded, Mix, StreamClient};
use moose_dsp::fft::{Complex, RealFft};

use crate::{Loop, Region};

/// Precomputed 512-point periodic Hann window shared across all voices (zero per-voice memory).
static HANN_512: LazyLock<[f32; STFT_N]> = LazyLock::new(|| {
    let mut hann = [0.0f32; STFT_N];
    for (i, w) in hann.iter_mut().enumerate() {
        *w = 0.5 - 0.5 * (TAU * i as f32 / STFT_N as f32).cos();
    }
    hann
});
/// Eagerly initializes shared source-mode lookup tables off the audio thread.
pub(crate) fn init_tables() {
    let _ = &*HANN_512;
}
/// Maximum inline slice markers per Beat Machine voice (zero RT allocation).
pub const MAX_BEAT_SLICES: usize = 256;
const STFT_N: usize = 512;
const STFT_HALF: usize = STFT_N / 2;
const STFT_BINS: usize = STFT_HALF + 1;
const STFT_HOP: usize = 128; // 75% overlap Hann^2 COLA (gain = 1.5)
const WSOLA_SEARCH: usize = 64;
const WSOLA_CORR: usize = 64;
const WSOLA_MAX_SCALE: usize = 4;
/// One Beat Machine slice boundary in source frames and musical beat offset.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct BeatSlice {
    pub start_frame: u64,
    pub end_frame: u64,
    pub beat_offset: f64,
}
/// Configuration for tempo-synced Beat Machine slice playback.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BeatMachineSpec {
    pub slices: [BeatSlice; MAX_BEAT_SLICES],
    pub slice_count: usize,
    pub tempo_bpm: f64,
    pub attack_ms: f32,
    pub release_ms: f32,
    pub selected_slice: Option<usize>,
    pub out_rate: u32,
}
impl Default for BeatMachineSpec {
    fn default() -> Self {
        Self::from_slices(&[], 120.0, 48_000)
    }
}
impl BeatMachineSpec {
    #[must_use]
    pub fn from_slices(slices: &[BeatSlice], tempo_bpm: f64, out_rate: u32) -> Self {
        let mut arr = [BeatSlice::default(); MAX_BEAT_SLICES];
        let count = slices.len().min(MAX_BEAT_SLICES);
        if let (Some(dst), Some(src)) = (arr.get_mut(..count), slices.get(..count)) {
            dst.copy_from_slice(src);
        }
        Self {
            slices: arr,
            slice_count: count,
            tempo_bpm: tempo_bpm.clamp(10.0, 960.0),
            attack_ms: 0.5,
            release_ms: 10.0,
            selected_slice: None,
            out_rate: out_rate.max(8_000),
        }
    }
    /// Slice `i`, or an empty one at beat 0 past the last.
    fn slice(&self, i: usize) -> BeatSlice {
        self.slices.get(i).copied().unwrap_or_default()
    }
}
#[inline]
fn grain_frames(ms: f32, lo: f32, hi: f32, rate: u32, min_f: f64) -> f64 {
    (f64::from(ms.clamp(lo, hi)) * 0.001 * f64::from(rate)).clamp(min_f, 8192.0)
}

/// Configuration for classic Time Machine 1 (fixed-grain OLA).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct TimeMachine1Spec {
    pub speed: f64,
    pub grain_ms: f32,
    pub smooth: f32,
    pub out_rate: u32,
}
/// Configuration for Time Machine 2 (transient-preserving WSOLA).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct TimeMachine2Spec {
    pub speed: f64,
    pub grain_ms: f32,
    pub transient_copy: bool,
    pub out_rate: u32,
}
impl TimeMachine2Spec {
    /// Output frames a copied transient plays for.
    fn lock_frames(&self) -> u32 {
        ((f64::from(self.out_rate) * 0.016).round() as u32).max(64)
    }
}
/// Configuration for Time Machine Pro (phase-locked cepstral formant-preserving STFT).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TimeMachineProSpec {
    pub speed: f64,
    pub keep_formants: bool,
    pub formant_shift: f32,
    pub envelope_order: f32,
    pub out_rate: u32,
}
/// Configuration for Tone Machine (pitch-locked harmonic formant voicing + DC filter).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ToneMachineSpec {
    pub speed: f64,
    pub formant: f32,
    pub smooth: f32,
    pub dc_filter: bool,
    pub out_rate: u32,
}
/// Vintage sampler DAC model.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum VintageModel {
    /// 26.04 kHz variable-clock 12-bit DAC + 4-pole resonant SSM2044 reconstruction LP.
    #[default]
    S1200,
    /// 40 kHz 12-bit DAC + warm analog soft saturation + 4-pole reconstruction LP.
    Mp60,
}
/// Configuration for vintage variable-clock DAC & resonant reconstruction filter modes.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct VintageDacSpec {
    pub model: VintageModel,
    /// Filter mode (`1` = bypass, `2` = Low, `3` = Mid-Low, `4` = Mid, `5` = High).
    pub filter_mode: u8,
    pub out_rate: u32,
}
/// High-level sampler source-mode selector attached to [`crate::Voice`].
#[derive(Clone, Debug, PartialEq)]
pub enum SourceModeSpec {
    BeatMachine(Box<BeatMachineSpec>),
    TimeMachine1(TimeMachine1Spec),
    TimeMachine2(TimeMachine2Spec),
    TimeMachinePro(TimeMachineProSpec),
    ToneMachine(ToneMachineSpec),
    Vintage(VintageDacSpec),
}
/// Context passed into [`SourceModeEngine::render`] on each voice chunk.
pub struct ModeRenderCtx<'a> {
    pub region: &'a Region,
    pub loops: &'a [Loop],
    pub released: bool,
    pub client: &'a StreamClient,
    pub mix: Option<&'a Mix>,
    pub decoded: &'a mut Decoded,
    pub win: &'a mut [[f32; 2]],
    pub step: f64,
    pub step_inc: f64,
    pub speed: f64,
    pub rate_ratio: f64,
}
// Shared zero-allocation DSP helpers
#[inline]
fn effective_region_start(region: &Region, loops: &[Loop]) -> u64 {
    loops
        .iter()
        .filter(|l| l.end > l.start)
        .map(|l| l.start)
        .fold(region.start, u64::min)
}
#[inline]
fn wrap_in(p: f64, ls: f64, le: f64) -> f64 {
    ls + (p - ls).rem_euclid(le - ls)
}
#[derive(Default, Clone, Copy)]
struct LoopState {
    idx: Option<usize>,
    repeats: u32,
    prev: Option<(usize, u32)>,
}
#[inline]
fn active_loop_entry(loops: &[Loop], released: bool) -> Option<(usize, &Loop)> {
    loops
        .iter()
        .enumerate()
        .find(|(_, l)| l.end > l.start && l.count != 1 && !(l.until_release && released))
}
impl LoopState {
    /// The loop being played and how often it still wraps, if it does.
    fn wraps_left<'a>(&self, loops: &'a [Loop], released: bool) -> Option<(&'a Loop, u64)> {
        let (idx, l) = active_loop_entry(loops, released)?;
        let done = self.repeats * u32::from(self.idx == Some(idx));
        let left = match l.count {
            0 => u32::MAX,
            count => (count - 1).saturating_sub(done),
        };
        (left > 0).then_some((l, u64::from(left)))
    }
    #[inline]
    fn active_bounds(&self, loops: &[Loop], released: bool) -> Option<(f64, f64)> {
        let (l, _) = self.wraps_left(loops, released)?;
        Some((l.start as f64, l.end as f64))
    }
    #[inline]
    fn wrap_pos(&mut self, pos: &mut f64, loops: &[Loop], released: bool) -> bool {
        let Some((idx, l)) = active_loop_entry(loops, released) else {
            return false;
        };
        let (ls, le, count) = (l.start as f64, l.end as f64, l.count);
        if self.idx != Some(idx) && *pos >= ls {
            if let Some(old) = self.idx.filter(|_| self.repeats > 0) {
                self.prev = Some((old, self.repeats));
            }
            (self.idx, self.repeats) = (Some(idx), 0);
        }
        let len = le - ls;
        if *pos < le || len <= 0.0 || (count != 0 && self.repeats + 1 >= count) {
            return false;
        }
        let wraps = ((*pos - ls) / len).floor() as u32;
        if count != 0 {
            let allowed = (count - 1).saturating_sub(self.repeats);
            if wraps > allowed {
                (self.repeats, *pos) = (count - 1, *pos - f64::from(allowed) * len);
                return false;
            }
        }
        self.repeats = self.repeats.saturating_add(wraps.max(1));
        *pos = wrap_in(*pos, ls, le);
        true
    }
}
/// What a stretching source mode reads next, for the disk stream.
pub(crate) struct StretchReads {
    /// (first frame, frames) around the cursor, then each grain: the mode may
    /// read them at once.
    near: [(u64, u64); 3],
    /// Source frames the cursor moves per output frame.
    pub(crate) moves: f64,
    loop_state: LoopState,
}
impl StretchReads {
    /// Calls `f(first, frames, due, pace)` for what to fetch now: what the mode
    /// may read at once, then `ahead` frames past the cursor's. `due` is the
    /// output frame from now that needs `first`, `pace` the source frames
    /// needed per output frame from there.
    pub(crate) fn requests(
        &self,
        (region, loops, released): (&Region, &[Loop], bool),
        ahead: u64,
        mut f: impl FnMut(u64, u64, u64, f64),
    ) {
        let [(low, len), ..] = self.near;
        let near = self.near.map(|range| (range, f64::INFINITY));
        for (range, pace) in near.into_iter().chain([((low + len, ahead), self.moves)]) {
            self.runs(region, loops, released, range, |offset, first, frames| {
                f(first, frames, (offset as f64 / pace) as u64, pace);
            });
        }
    }
    /// Calls `f(offset, first, frames)` for the source frames under
    /// `from..from + len` as the mode moves through its loop: to the loop's end,
    /// through the passes left, then on to the region's end.
    fn runs(
        &self,
        region: &Region,
        loops: &[Loop],
        released: bool,
        (from, len): (u64, u64),
        mut f: impl FnMut(u64, u64, u64),
    ) {
        let stop = from + len;
        let mut run = |at: u64, first: u64, frames: u64| {
            if frames > 0 {
                // The kernel around the last frame reads past it, a loop's end too.
                let frames = frames + 2 * crate::resample::MAX_SINC_HALF as u64;
                f(
                    at - from,
                    first,
                    frames.min(region.end.saturating_sub(first)),
                );
            }
        };
        let Some((l, wraps)) = self.loop_state.wraps_left(loops, released) else {
            return run(from, from, len);
        };
        let size = l.end - l.start;
        let looped = wraps.saturating_mul(size);
        let (wrap, exit) = (from.max(l.end), l.end.saturating_add(looped));
        run(from, from, stop.min(l.end).saturating_sub(from));
        let passes = stop.min(exit).saturating_sub(wrap);
        let into = (wrap - l.start) % size;
        let first = passes.min(size - into);
        run(wrap, l.start + into, first);
        run(wrap + first, l.start, (passes - first).min(size));
        let tail = from.max(exit);
        run(tail, tail - looped, stop.saturating_sub(tail));
    }
}
#[derive(Clone, Copy)]
struct LoopTl {
    ls: i64,
    le: i64,
    v_end: i64,
    prev: Option<(i64, i64, i64)>,
}

fn read_span_slice(
    ctx: &mut ModeRenderCtx<'_>,
    bounds: (u64, u64),
    first: i64,
    dst: std::ops::Range<usize>,
) -> u32 {
    let Some(win) = ctx.win.get_mut(dst) else {
        return 0;
    };
    crate::granular::fill_source(
        ctx.region,
        ctx.client,
        ctx.mix,
        ctx.decoded,
        bounds,
        first,
        win,
    )
}

fn read_region_span(
    ctx: &mut ModeRenderCtx<'_>,
    start_floor: u64,
    first: i64,
    len: usize,
    loop_tl: Option<LoopTl>,
) -> u32 {
    let Some(tl) = loop_tl else {
        return read_span_slice(ctx, (start_floor, ctx.region.end), first, 0..len);
    };
    let (ls, le, v_end) = (tl.ls, tl.le, tl.v_end);
    let (l_len, mut miss, mut done) = (le - ls, 0u32, 0usize);
    let full_b = (start_floor, ctx.region.end);
    let clamp_b = |a: i64, b: i64| {
        (
            u64::try_from(a).unwrap_or(start_floor),
            u64::try_from(b)
                .unwrap_or(ctx.region.end)
                .min(ctx.region.end),
        )
    };
    let loop_b = clamp_b(ls, le);
    while done < len {
        let (v, rem) = (first.saturating_add(done as i64), len - done);
        let span_take = |d: i64| usize::try_from(d).unwrap_or(rem).min(rem).max(1);
        let (phys, take, b) = if v < ls {
            if let Some((pls, ple, p_floor)) = tl.prev
                && v < pls
            {
                if v < p_floor {
                    (
                        v.saturating_add(pls.saturating_sub(p_floor)),
                        span_take(p_floor.saturating_sub(v)),
                        full_b,
                    )
                } else {
                    let phys = pls + (v - pls).rem_euclid(ple - pls);
                    let span = ple.saturating_sub(phys).min(pls.saturating_sub(v));
                    (phys, span_take(span), clamp_b(pls, ple))
                }
            } else {
                (v, span_take(ls.saturating_sub(v)), full_b)
            }
        } else if v >= v_end {
            (le.saturating_add(v.saturating_sub(v_end)), rem, full_b)
        } else {
            let phys = ls + (v - ls).rem_euclid(l_len);
            let span = le.saturating_sub(phys).min(v_end.saturating_sub(v));
            (phys, span_take(span), loop_b)
        };
        miss += read_span_slice(ctx, b, phys, done..done + take);
        done += take;
    }
    miss
}
#[inline]
fn sample_cubic(buf: &[[f32; 2]], x: f64) -> [f32; 2] {
    if buf.is_empty() || !x.is_finite() {
        return [0.0; 2];
    }
    let (max_i, i1) = ((buf.len() - 1) as i64, x.floor() as i64);
    let get = |i: i64| {
        buf.get(i.clamp(0, max_i) as usize)
            .copied()
            .unwrap_or([0.0; 2])
    };
    crate::resample::hermite_stereo(
        get(i1 - 1),
        get(i1),
        get(i1 + 1),
        get(i1 + 2),
        (x - i1 as f64) as f32,
    )
}
#[inline]
fn read_source_with_bank(
    ctx: &mut ModeRenderCtx<'_>,
    pos: f64,
    stride: f64,
    bank: Option<&crate::resample::SincBank>,
    loop_tl: Option<LoopTl>,
    out: &mut [[f32; 2]],
) -> u32 {
    if out.is_empty() {
        return 0;
    }
    let (before, after) = bank.map_or((2, 3), |b| (b.half, b.padded_frames - b.half));
    let sample_at = |sub: &[[f32; 2]], x: f64| match bank {
        Some(b) => crate::granular::read_at(sub, x, Some(b)),
        None => sample_cubic(sub, x),
    };
    let win_len = ctx.win.len();
    let end_pos = pos + stride * (out.len() - 1) as f64;
    let lo = pos.min(end_pos).floor() as i64 - before as i64;
    let hi = pos.max(end_pos).floor() as i64 + after as i64 + 2;
    let need = usize::try_from(hi - lo).unwrap_or(usize::MAX);
    let start_floor = effective_region_start(ctx.region, ctx.loops);
    if need > 0 && need <= win_len {
        let miss = read_region_span(ctx, start_floor, lo, need, loop_tl);
        if let Some(sub) = ctx.win.get(..need) {
            for (k, frame) in out.iter_mut().enumerate() {
                *frame = sample_at(sub, pos + stride * k as f64 - lo as f64);
            }
        }
        return miss;
    }
    let (span, mut miss, mut p) = ((before + after + 3).min(win_len), 0u32, pos);
    for frame in out.iter_mut() {
        let first = p.floor() as i64 - before as i64;
        miss += read_region_span(ctx, start_floor, first, span, loop_tl);
        if let Some(sub) = ctx.win.get(..span) {
            *frame = sample_at(sub, p - first as f64);
        }
        p += stride;
    }
    miss
}

#[inline]
fn read_source_bandlimited(
    ctx: &mut ModeRenderCtx<'_>,
    pos: f64,
    stride: f64,
    out: &mut [[f32; 2]],
) -> u32 {
    let bank = crate::resample::SincBank::above_unity(stride.abs());
    read_source_with_bank(ctx, pos, stride, bank, None, out)
}

fn read_source_bandlimited_looped(
    ctx: &mut ModeRenderCtx<'_>,
    pos: f64,
    stride: f64,
    lp: LoopState,
    out: &mut [[f32; 2]],
) -> u32 {
    let bank = crate::resample::SincBank::above_unity(stride.abs());
    if out.is_empty() || stride <= 0.0 {
        return read_source_with_bank(ctx, pos, stride, bank, None, out);
    }
    let pad = bank.map_or(5.0, |b| (b.padded_frames - b.half + 2) as f64);
    let win_end = pos + stride * ((out.len() - 1) as f64) + pad;
    let prev_of = |e: Option<(usize, u32)>| {
        let (i, r) = e.filter(|&(_, r)| r > 0)?;
        let l = ctx
            .loops
            .get(i)
            .filter(|l| l.end > l.start && l.count != 1)?;
        Some((l, r))
    };
    let cur_prev = lp
        .idx
        .filter(|_| lp.repeats > 0)
        .map(|i| (i, lp.repeats))
        .or(lp.prev);
    let (l, repeats, exited, prev) = match active_loop_entry(ctx.loops, ctx.released) {
        Some((idx, al)) => {
            let same = lp.idx == Some(idx);
            let pe = if same { lp.prev } else { cur_prev };
            (al, if same { lp.repeats } else { 0 }, false, prev_of(pe))
        }
        None => match prev_of(cur_prev) {
            Some((pl, r)) => (pl, r, true, None),
            None => return read_source_with_bank(ctx, pos, stride, bank, None, out),
        },
    };
    let ls = i64::try_from(l.start).unwrap_or(0);
    let le = i64::try_from(l.end).unwrap_or(0);
    let l_len = le.saturating_sub(ls);
    let max_wraps = match (exited, l.count) {
        (true, 0) => Some(repeats),
        (true, c) => Some(repeats.min(c - 1)),
        (false, 0) => None,
        (false, c) => Some(c - 1),
    };
    let prev_tl = prev.and_then(|(pl, pr)| {
        let pls = i64::try_from(pl.start).unwrap_or(0);
        let ple = i64::try_from(pl.end).unwrap_or(0);
        let p_len = ple.saturating_sub(pls);
        (pls <= ls && p_len > 0).then(|| {
            let p_floor = pls.saturating_sub(i64::from(pr.min(4096)).saturating_mul(p_len));
            (pls, ple, p_floor)
        })
    });
    if l_len <= 0
        || (prev_tl.is_none() && repeats == 0 && (max_wraps == Some(0) || win_end < l.end as f64))
    {
        return read_source_with_bank(ctx, pos, stride, bank, None, out);
    }
    let eff_r = max_wraps.map_or(repeats.min(4096), |_| repeats);
    let v_pos = pos + f64::from(eff_r) * (l_len as f64);
    let v_end = max_wraps.map_or(i64::MAX, |m| {
        ls.saturating_add(i64::from(m).saturating_add(1).saturating_mul(l_len))
    });
    let tl = LoopTl {
        ls,
        le,
        v_end,
        prev: prev_tl,
    };
    read_source_with_bank(ctx, v_pos, stride, bank, Some(tl), out)
}

#[inline]
fn princarg(phase: f32) -> f32 {
    let p = (phase + PI).rem_euclid(TAU) - PI;
    if p.is_finite() { p } else { 0.0 }
}

fn cepstral_envelope_512(
    fft: &mut RealFft<f32>,
    mag: &[f32; STFT_BINS],
    lifter: usize,
    out_log_env: &mut [f32; STFT_BINS],
) {
    let mut time = [0.0f32; STFT_N];
    let mut bins = mag.map(|m| Complex::new(m.max(1e-5).ln(), 0.0));
    fft.inverse(&mut bins, &mut time);
    let (cut, knee) = (lifter.clamp(6, 64), lifter.clamp(6, 64) * 3 / 4);
    for k in 1..STFT_HALF {
        let w = if k >= cut {
            0.0
        } else if k > knee {
            0.5 * (1.0 + (PI * (k - knee) as f32 / (cut - knee).max(1) as f32).cos())
        } else {
            1.0
        };
        if let Some(v) = time.get_mut(k) {
            *v *= w;
        }
        if let Some(v) = time.get_mut(STFT_N - k) {
            *v *= w;
        }
    }
    time[STFT_HALF] = 0.0;
    fft.forward(&mut time, &mut bins);
    *out_log_env = bins.map(|bin| bin.re);
}

fn snap_rising_zero(ctx: &mut ModeRenderCtx<'_>, target: f64) -> f64 {
    let mut buf = [[0.0f32; 2]; 128];
    let floor = effective_region_start(ctx.region, ctx.loops) as f64;
    let start = (target.floor() - 64.0).max(floor);
    let _ = read_source_with_bank(ctx, start, 1.0, None, None, &mut buf);
    let mid = (target - start).round().clamp(1.0, 126.0) as usize;
    let (mut best_dist, mut best) = (usize::MAX, target);
    for (k, &[a, b]) in buf.array_windows::<2>().enumerate() {
        if a[0] + a[1] <= 0.0 && b[0] + b[1] > 0.0 && (k + 1).abs_diff(mid) < best_dist {
            best_dist = (k + 1).abs_diff(mid);
            best = start + (k + 1) as f64;
        }
    }
    best.clamp(floor, (ctx.region.end as f64 - 1.0).max(floor))
}

#[inline]
fn svf_peak_step(x: f32, g: f32, k: f32, a: f32, ic1: &mut f32, ic2: &mut f32) -> f32 {
    let a1 = 1.0 / (1.0 + g * (g + k));
    let (a2, a3) = (g * a1, g * g * a1);
    let v3 = x - *ic2;
    let (v1, v2) = (a1 * *ic1 + a2 * v3, *ic2 + a2 * *ic1 + a3 * v3);
    (*ic1, *ic2) = (flush32(2.0 * v1 - *ic1), flush32(2.0 * v2 - *ic2));
    x + a * (k * v1)
}
// 1. Beat Machine (Tempo-synced ZoneSlices sequencer)
#[derive(Default)]
struct BeatMachineState {
    spec: BeatMachineSpec,
    /// Monotonic musical beat position (accumulated incrementally so live BPM
    /// changes never skip or double-trigger slices retroactively).
    beat_pos: f64,
    next_slice: usize,
    active_slice: Option<usize>,
    active_pos: f64,
    active_elapsed: u64,
    prev_pos: f64,
    prev_end: u64,
    xfade_left: u32,
    xfade_total: u32,
    done: bool,
}
impl BeatMachineState {
    fn new(spec: BeatMachineSpec) -> Self {
        let mut st = Self {
            spec,
            xfade_total: ((spec.out_rate as f32 * 0.0015).round() as u32).max(4),
            ..Self::default()
        };
        if let Some(sel) = st.spec.selected_slice {
            if let Some(s) = st
                .spec
                .slices
                .get(sel)
                .filter(|_| sel < st.spec.slice_count)
            {
                (st.active_slice, st.active_pos, st.next_slice) =
                    (Some(sel), s.start_frame as f64, st.spec.slice_count);
            } else {
                st.done = true;
            }
        }
        st
    }
    fn loop_end_beats(&self, sr: f64) -> f64 {
        let count = self.spec.slice_count;
        if count == 0 {
            return 0.0;
        }
        let last = self.spec.slice(count - 1);
        let step_beats = if count >= 2 {
            (last.beat_offset - self.spec.slice(count - 2).beat_offset).max(0.25)
        } else {
            let bpm = self.spec.tempo_bpm.clamp(10.0, 960.0);
            ((last.end_frame.saturating_sub(last.start_frame) as f64 / sr) * (bpm / 60.0)).max(0.25)
        };
        (last.beat_offset.max(0.0) + step_beats).max(0.25)
    }
    fn render(&mut self, ctx: &mut ModeRenderCtx<'_>, out: &mut [[f32; 2]]) -> (u32, usize, bool) {
        if self.done || self.spec.slice_count == 0 {
            out.fill([0.0; 2]);
            return (0, 0, true);
        }
        let sr = f64::from(self.spec.out_rate);
        let atk_frames = (f64::from(self.spec.attack_ms.max(0.0)) * 0.001 * sr).max(1.0);
        let rel_frames = (f64::from(self.spec.release_ms.max(0.5)) * 0.001 * sr).max(1.0);
        let beats_per_frame = self.spec.tempo_bpm.clamp(10.0, 960.0) / (60.0 * sr);
        let looped = self.spec.selected_slice.is_none()
            && active_loop_entry(ctx.loops, ctx.released).is_some();
        let loop_end = if looped { self.loop_end_beats(sr) } else { 0.0 };
        let (mut miss, mut written) = (0u32, 0usize);
        for (i, frame) in out.iter_mut().enumerate() {
            let step = (ctx.step + ctx.step_inc * i as f64).max(0.01);
            if looped && self.next_slice >= self.spec.slice_count && self.beat_pos >= loop_end {
                (self.beat_pos, self.next_slice) = (self.beat_pos - loop_end, 0);
            }
            while self.next_slice < self.spec.slice_count
                && self.beat_pos >= self.spec.slice(self.next_slice).beat_offset.max(0.0)
            {
                if let Some(cur_s) = self.active_slice.and_then(|c| self.spec.slices.get(c)) {
                    (self.prev_pos, self.prev_end, self.xfade_left) =
                        (self.active_pos, cur_s.end_frame, self.xfade_total);
                }
                if let Some(s) = self.spec.slices.get(self.next_slice).copied() {
                    (self.active_slice, self.active_pos, self.active_elapsed) =
                        (Some(self.next_slice), s.start_frame as f64, 0);
                }
                self.next_slice += 1;
            }
            let fade_out = if self.xfade_left > 0 {
                self.xfade_left as f32 / self.xfade_total as f32
            } else {
                0.0
            };
            let mut cur_s = [0.0f32; 2];
            if let Some(s) = self
                .active_slice
                .and_then(|i| self.spec.slices.get(i))
                .copied()
            {
                let end_f = s.end_frame.min(ctx.region.end) as f64;
                if self.active_pos < end_f {
                    let mut one = [[0.0f32; 2]; 1];
                    miss += read_source_bandlimited(ctx, self.active_pos, step, &mut one);
                    let atk_g = if self.spec.attack_ms > 1e-4 {
                        ((self.active_elapsed as f64) / atk_frames).min(1.0) as f32
                    } else {
                        1.0
                    };
                    let rel_g =
                        (((end_f - self.active_pos) / step) / rel_frames).clamp(0.0, 1.0) as f32;
                    let env = atk_g * rel_g * (1.0 - fade_out);
                    cur_s = [one[0][0] * env, one[0][1] * env];
                    (self.active_pos, self.active_elapsed) =
                        (self.active_pos + step, self.active_elapsed + 1);
                } else {
                    self.active_slice = None;
                }
            }
            if self.xfade_left > 0 {
                let mut prev = [[0.0f32; 2]; 1];
                if self.prev_pos < self.prev_end as f64 {
                    miss += read_source_bandlimited(ctx, self.prev_pos, step, &mut prev);
                    self.prev_pos += step;
                }
                cur_s = [
                    cur_s[0] + prev[0][0] * fade_out,
                    cur_s[1] + prev[0][1] * fade_out,
                ];
                self.xfade_left -= 1;
            }
            (*frame, self.beat_pos, written) =
                (cur_s, self.beat_pos + beats_per_frame, written + 1);
            if !looped
                && self.active_slice.is_none()
                && self.next_slice >= self.spec.slice_count
                && self.xfade_left == 0
            {
                self.done = true;
                break;
            }
        }
        (miss, written, self.done)
    }
}

// 2. Time Machine Pro (Phase-Locked Cepstral Formant-Preserving STFT Vocoder)

struct TimeMachineProState {
    spec: TimeMachineProSpec,
    hq: bool,
    read_pos: f64,
    loop_state: LoopState,
    started: bool,
    tail_drained: bool,
    prev_ana_phase: [[f32; STFT_BINS]; 2],
    synth_phase: [[f32; STFT_BINS]; 2],
    ola: [[f32; 2]; STFT_N],
    ola_read: usize,
    ready: usize,
    done: bool,
}

impl TimeMachineProState {
    fn new(spec: TimeMachineProSpec) -> Self {
        Self {
            spec,
            hq: true,
            read_pos: 0.0,
            loop_state: LoopState::default(),
            started: false,
            tail_drained: false,
            prev_ana_phase: [[0.0; STFT_BINS]; 2],
            synth_phase: [[0.0; STFT_BINS]; 2],
            ola: [[0.0; 2]; STFT_N],
            ola_read: 0,
            ready: 0,
            done: false,
        }
    }

    #[inline]
    fn wrap_loop(&mut self, loops: &[Loop], released: bool) {
        self.loop_state
            .wrap_pos(&mut self.read_pos, loops, released);
    }
    fn synthesize_hop(
        &mut self,
        ctx: &mut ModeRenderCtx<'_>,
        fft: &mut RealFft<f32>,
        step: f64,
    ) -> u32 {
        let hann = &*HANN_512;
        let eff_speed = (self.spec.speed * ctx.speed).clamp(0.05, 8.0);
        let rate_ratio = ctx.rate_ratio.max(0.05);
        let pitch_step = step.max(0.05);
        let ana_hop = eff_speed * rate_ratio * STFT_HOP as f64;
        let pitch_ratio = (pitch_step / rate_ratio).clamp(0.25, 4.0);
        let apply_formant = (self.spec.keep_formants && (pitch_ratio - 1.0).abs() > 0.02)
            || self.spec.formant_shift.abs() > 0.01;
        let formant_ratio = (self.spec.formant_shift.clamp(-2.0, 2.0)).exp2();
        let env_ord = self.spec.envelope_order.clamp(0.0, 1.0);
        let lifter_f = if self.hq {
            10.0 + env_ord * 26.0
        } else {
            8.0 + env_ord * 10.0
        };
        let lifter = lifter_f.round() as usize;
        let (lp, rp) = (self.loop_state, self.read_pos);
        let (mut frame_b, mut frame_a) = ([[0.0f32; 2]; STFT_N], [[0.0f32; 2]; STFT_N]);
        let mut miss = read_source_bandlimited_looped(
            ctx,
            rp - (STFT_HALF as f64) * pitch_step,
            pitch_step,
            lp,
            &mut frame_b,
        );
        if apply_formant {
            miss += read_source_bandlimited_looped(
                ctx,
                rp - (STFT_HALF as f64) * rate_ratio,
                rate_ratio,
                lp,
                &mut frame_a,
            );
        }
        let phase_scale = (ana_hop / (STFT_HOP as f64 * pitch_step)).clamp(0.05, 8.0) as f32;
        let cola_norm = 1.0f32 / 1.5;
        for ch in 0..2 {
            let (mut time, mut bins) = ([0.0f32; STFT_N], [Complex::new(0.0f32, 0.0); STFT_BINS]);
            for ((dst, src), &w) in time.iter_mut().zip(&frame_b).zip(hann) {
                *dst = src.get(ch).copied().unwrap_or(0.0) * w;
            }
            fft.forward(&mut time, &mut bins);
            let mut mag_b = bins.map(|b| b.re.hypot(b.im));
            let ph_b = bins.map(|b| b.im.atan2(b.re));
            let (mut peaks, mut peak_count) = ([0usize; STFT_BINS], 0usize);
            let mut push_peak = |k: usize| {
                if let Some(slot) = peaks.get_mut(peak_count) {
                    *slot = k;
                    peak_count += 1;
                }
            };
            if mag_b[0] >= mag_b[1] && mag_b[0] > 1e-6 {
                push_peak(0);
            }
            for (k, &[prev, cur, next]) in mag_b.array_windows::<3>().enumerate() {
                if cur >= prev && cur >= next && cur > 1e-6 {
                    push_peak(k + 1);
                }
            }
            if mag_b[STFT_HALF] >= mag_b[STFT_HALF - 1] && mag_b[STFT_HALF] > 1e-6 {
                push_peak(STFT_HALF);
            }
            let mut new_synth = [0.0f32; STFT_BINS];
            let (Some(prev_ana_ch), Some(synth_ch)) = (
                self.prev_ana_phase.get_mut(ch),
                self.synth_phase.get_mut(ch),
            ) else {
                continue;
            };
            let step_bin = |k: usize, ph: f32, prev: f32, syn: f32| {
                let exp = TAU * k as f32 * STFT_HOP as f32 / STFT_N as f32 * phase_scale;
                princarg(syn + (exp + princarg(ph - prev - exp)) / phase_scale.max(0.05))
            };
            let at = |a: &[f32; STFT_BINS], k: usize| a.get(k).copied().unwrap_or(0.0);
            if !self.started || (self.hq && peak_count == 0) {
                new_synth.copy_from_slice(&ph_b);
            } else if !self.hq {
                for (k, dst) in new_synth.iter_mut().enumerate() {
                    *dst = step_bin(k, at(&ph_b, k), at(prev_ana_ch, k), at(synth_ch, k));
                }
            } else {
                let mut peak_rot = [0.0f32; STFT_BINS];
                for (pi, &pk) in peaks.iter().take(peak_count).enumerate() {
                    let ph = at(&ph_b, pk);
                    let next = step_bin(pk, ph, at(prev_ana_ch, pk), at(synth_ch, pk));
                    if let Some(d) = new_synth.get_mut(pk) {
                        *d = next;
                    }
                    if let Some(r) = peak_rot.get_mut(pi) {
                        *r = next - ph;
                    }
                }
                let mut pi = 0usize;
                for (k, (&ph, dst)) in ph_b.iter().zip(&mut new_synth).enumerate() {
                    while pi + 1 < peak_count
                        && k.abs_diff(peaks.get(pi + 1).copied().unwrap_or(0))
                            < k.abs_diff(peaks.get(pi).copied().unwrap_or(0))
                    {
                        pi += 1;
                    }
                    if k != peaks.get(pi).copied().unwrap_or(0) {
                        *dst = princarg(ph + at(&peak_rot, pi));
                    }
                }
            }
            (*prev_ana_ch, *synth_ch) = (ph_b, new_synth);
            if apply_formant {
                for ((dst, src), &w) in time.iter_mut().zip(&frame_a).zip(hann) {
                    *dst = src.get(ch).copied().unwrap_or(0.0) * w;
                }
                fft.forward(&mut time, &mut bins);
                let mag_a = bins.map(|bin| bin.re.hypot(bin.im));
                let (mut env_a, mut env_b) = ([0.0f32; STFT_BINS], [0.0f32; STFT_BINS]);
                cepstral_envelope_512(fft, &mag_a, lifter, &mut env_a);
                cepstral_envelope_512(fft, &mag_b, lifter, &mut env_b);
                let denom = if self.spec.keep_formants {
                    formant_ratio
                } else {
                    formant_ratio * pitch_ratio as f32
                };
                let tilt_gain = self.spec.formant_shift.clamp(-2.0, 2.0) * 1.4;
                for (k, (m_b, &e_b)) in mag_b.iter_mut().zip(&env_b).enumerate() {
                    let src_bin = (k as f32 / denom).clamp(0.0, STFT_HALF as f32);
                    let lo = (src_bin.floor() as usize).min(STFT_HALF);
                    let ea_lo = at(&env_a, lo);
                    let target_log = ea_lo
                        + (at(&env_a, (lo + 1).min(STFT_HALF)) - ea_lo) * (src_bin - lo as f32);
                    let norm_f = (k as f32 / (STFT_HALF as f32 * 0.25)).min(1.0) - 0.5;
                    *m_b *= (target_log - e_b + tilt_gain * norm_f)
                        .clamp(-3.2, 3.2)
                        .exp();
                }
            }
            for ((bin, &m), &ph) in bins.iter_mut().zip(&mag_b).zip(&new_synth) {
                let (sin, cos) = ph.sin_cos();
                *bin = Complex::new(m * cos, m * sin);
            }
            fft.inverse(&mut bins, &mut time);
            for (i, (&r_val, &w)) in time.iter().zip(hann).enumerate() {
                if let Some(slot) = self
                    .ola
                    .get_mut((self.ola_read + i) & (STFT_N - 1))
                    .and_then(|f| f.get_mut(ch))
                {
                    *slot += r_val * w * cola_norm;
                }
            }
        }
        self.started = true;
        self.read_pos += ana_hop;
        self.wrap_loop(ctx.loops, ctx.released);
        self.ready += STFT_HOP;
        miss
    }
    fn render(
        &mut self,
        ctx: &mut ModeRenderCtx<'_>,
        fft: &mut RealFft<f32>,
        out: &mut [[f32; 2]],
    ) -> (u32, usize, bool) {
        if self.done {
            out.fill([0.0; 2]);
            return (0, 0, true);
        }
        if !self.started {
            self.read_pos = self.read_pos.max(ctx.region.start as f64);
        }
        let (mut miss, mut written, end) = (0u32, 0usize, ctx.region.end as f64);
        for (i, frame) in out.iter_mut().enumerate() {
            if self.ready == 0 {
                self.wrap_loop(ctx.loops, ctx.released);
                if self.read_pos >= end {
                    if !self.tail_drained && self.started {
                        self.tail_drained = true;
                        self.ready = STFT_HOP;
                    } else {
                        self.done = true;
                        break;
                    }
                } else {
                    miss += self.synthesize_hop(
                        ctx,
                        fft,
                        (ctx.step + ctx.step_inc * i as f64).max(0.05),
                    );
                }
            }
            let s = self
                .ola
                .get_mut(self.ola_read)
                .map_or([0.0; 2], |slot| std::mem::replace(slot, [0.0; 2]));
            self.ola_read = (self.ola_read + 1) & (STFT_N - 1);
            self.ready -= 1;
            *frame = [flush32(s[0]), flush32(s[1])];
            written += 1;
        }
        (miss, written, self.done)
    }
}
// 3. Time Machine 2 (Transient-Preserving WSOLA) & Time Machine 1 (Classic OLA)
#[derive(Default)]
struct OlaCursor {
    cursor: f64,
    loop_state: LoopState,
    grain_pos: [f64; 2],
    grain_phase: f64,
    init: bool,
    done: bool,
}
impl OlaCursor {
    fn begin(&mut self, start: u64, out: &mut [[f32; 2]]) -> bool {
        if self.done {
            out.fill([0.0; 2]);
            return false;
        }
        if !std::mem::replace(&mut self.init, true) {
            (self.cursor, self.grain_pos) = (start as f64, [start as f64; 2]);
        }
        true
    }
    fn wrap_cursor(&mut self, loops: &[Loop], released: bool) {
        if self.loop_state.wrap_pos(&mut self.cursor, loops, released)
            && let Some((_, l)) = active_loop_entry(loops, released)
        {
            let (ls, le) = (l.start as f64, l.end as f64);
            self.grain_pos = self
                .grain_pos
                .map(|g| if g >= le { wrap_in(g, ls, le) } else { g });
        }
    }
    fn step_grains(
        &mut self,
        ctx: &mut ModeRenderCtx<'_>,
        stride: f64,
        cursor_inc: f64,
        grain_len: f64,
        reset: impl FnOnce(&mut ModeRenderCtx<'_>, f64, f64) -> f64,
    ) {
        self.grain_pos[0] += stride;
        self.grain_pos[1] += stride;
        self.cursor += cursor_inc;
        self.wrap_cursor(ctx.loops, ctx.released);
        let prev = self.grain_phase;
        self.grain_phase += 1.0;
        if self.grain_phase >= grain_len {
            self.grain_phase %= grain_len;
            self.grain_pos[0] = reset(ctx, self.grain_pos[1], self.cursor);
        } else if prev < grain_len * 0.5 && self.grain_phase >= grain_len * 0.5 {
            self.grain_pos[1] = reset(ctx, self.grain_pos[0], self.cursor);
        }
    }
    fn read_pair(
        &mut self,
        ctx: &mut ModeRenderCtx<'_>,
        stride: f64,
        end: f64,
    ) -> (u32, [f32; 2], [f32; 2]) {
        let lp = self.loop_state.active_bounds(ctx.loops, ctx.released);
        self.grain_pos = self.grain_pos.map(|g| match lp {
            Some((ls, le)) if g >= le => wrap_in(g, ls, le),
            _ if g >= end => self.cursor,
            _ => g,
        });
        let (mut s0, mut s1) = ([[0.0f32; 2]; 1], [[0.0f32; 2]; 1]);
        let miss = read_source_bandlimited(ctx, self.grain_pos[0], stride, &mut s0)
            + read_source_bandlimited(ctx, self.grain_pos[1], stride, &mut s1);
        (miss, s0[0], s1[0])
    }
    fn advance_silent(
        &mut self,
        start: f64,
        end: f64,
        delta: f64,
        loops: &[Loop],
        released: bool,
    ) -> bool {
        if !std::mem::replace(&mut self.init, true) {
            self.cursor = start;
        }
        self.cursor += delta;
        self.loop_state.wrap_pos(&mut self.cursor, loops, released);
        self.grain_pos = [self.cursor; 2];
        self.done |= self.cursor >= end;
        self.done
    }
}
#[derive(Default)]
struct TimeMachine2State {
    spec: TimeMachine2Spec,
    ola: OlaCursor,
    transient_lock_left: u32,
    transient_cooldown: u32,
    transient_pos: f64,
    fast_energy: f32,
    bg_energy: f32,
}
fn best_wsola_offset(
    out_rate: u32,
    ctx: &mut ModeRenderCtx<'_>,
    ref_pos: f64,
    cand_center: f64,
    step: f64,
) -> f64 {
    let scale = ((out_rate.max(1) + 24_000) / 48_000).clamp(1, WSOLA_MAX_SCALE as u32) as usize;
    let (corr, search) = (WSOLA_CORR * scale, WSOLA_SEARCH * scale);
    let mut ref_buf = [[0.0f32; 2]; WSOLA_CORR * WSOLA_MAX_SCALE];
    let mut cand_buf = [[0.0f32; 2]; (WSOLA_CORR + 2 * WSOLA_SEARCH) * WSOLA_MAX_SCALE];
    let (Some(ref_slice), Some(cand_slice)) = (
        ref_buf.get_mut(..corr),
        cand_buf.get_mut(..corr + 2 * search),
    ) else {
        return cand_center;
    };
    let _ = read_source_with_bank(ctx, ref_pos, step, None, None, ref_slice);
    let _ = read_source_with_bank(
        ctx,
        cand_center - search as f64 * step,
        step,
        None,
        None,
        cand_slice,
    );
    let ref_e: f32 = ref_slice
        .iter()
        .map(|r| (0.5 * (r[0] + r[1])).powi(2))
        .sum();
    if ref_e <= 1e-12 {
        return cand_center;
    }
    let (mut best_off, mut best_corr) = (0i32, -2.0f32);
    for (shift, cand_win) in cand_slice.windows(corr).enumerate() {
        let (mut dot, mut cand_e) = (0.0f32, 0.0f32);
        for (rf, cf) in ref_slice.iter().zip(cand_win) {
            let (a, b) = (0.5 * (rf[0] + rf[1]), 0.5 * (cf[0] + cf[1]));
            dot += a * b;
            cand_e += b * b;
        }
        if cand_e <= 1e-12 {
            continue;
        }
        let (score, off) = (dot / (ref_e * cand_e).sqrt(), shift as i32 - search as i32);
        if score > best_corr || (score == best_corr && off.abs() < best_off.abs()) {
            (best_corr, best_off) = (score, off);
        }
    }
    cand_center + f64::from(best_off) * step
}

impl TimeMachine2State {
    fn render(&mut self, ctx: &mut ModeRenderCtx<'_>, out: &mut [[f32; 2]]) -> (u32, usize, bool) {
        if !self.ola.begin(ctx.region.start, out) {
            return (0, 0, true);
        }
        let eff_speed = (self.spec.speed * ctx.speed).clamp(0.05, 8.0);
        let grain_len = grain_frames(self.spec.grain_ms, 8.0, 160.0, self.spec.out_rate, 256.0);
        let lock_len = self.spec.lock_frames();
        let fast_decay = (-1.0 / (0.0012 * f64::from(self.spec.out_rate))).exp() as f32;
        let bg_decay = (-1.0 / (0.030 * f64::from(self.spec.out_rate))).exp() as f32;
        let (fast_rise, bg_rise) = (1.0 - fast_decay, 1.0 - bg_decay);
        let (end, mut miss, mut written) = (ctx.region.end as f64, 0u32, 0usize);

        let step_cur = |cur: f64, tp: f64, inc: f64| {
            if eff_speed < 0.99 {
                cur.max(tp)
            } else {
                cur + inc
            }
        };
        for (i, frame) in out.iter_mut().enumerate() {
            self.ola.wrap_cursor(ctx.loops, ctx.released);
            if self.ola.cursor >= end {
                self.ola.done = true;
                break;
            }
            let step = (ctx.step + ctx.step_inc * i as f64).max(0.05);
            self.transient_cooldown = self.transient_cooldown.saturating_sub(1);
            if self.transient_lock_left > 0 {
                let mut one = [[0.0f32; 2]; 1];
                miss += read_source_bandlimited(ctx, self.transient_pos, step, &mut one);
                self.transient_pos += step;
                self.ola.cursor = step_cur(
                    self.ola.cursor,
                    self.transient_pos,
                    eff_speed * ctx.rate_ratio,
                );
                self.ola.wrap_cursor(ctx.loops, ctx.released);
                if let Some((ls, le)) = self.ola.loop_state.active_bounds(ctx.loops, ctx.released)
                    && self.transient_pos >= le
                {
                    self.transient_pos = wrap_in(self.transient_pos, ls, le);
                }
                (
                    *frame,
                    self.ola.grain_pos,
                    self.transient_lock_left,
                    written,
                ) = (
                    one[0],
                    [self.ola.cursor; 2],
                    self.transient_lock_left - 1,
                    written + 1,
                );
                continue;
            }
            let (m, s0, s1) = self.ola.read_pair(ctx, step, end);
            miss += m;
            if self.spec.transient_copy {
                let (e0, e1) = (s0[0] * s0[0] + s0[1] * s0[1], s1[0] * s1[0] + s1[1] * s1[1]);
                let (inst_e, lead_pos, lead_sample) = if e0 >= e1 {
                    (e0, self.ola.grain_pos[0], s0)
                } else {
                    (e1, self.ola.grain_pos[1], s1)
                };
                self.fast_energy = self.fast_energy * fast_decay + inst_e * fast_rise;
                if self.transient_cooldown == 0
                    && inst_e > 0.08
                    && self.fast_energy > self.bg_energy * 8.0
                {
                    self.transient_lock_left = lock_len;
                    self.transient_cooldown = (grain_len as u32).max(lock_len * 2);
                    self.transient_pos = lead_pos + step;
                    self.ola.cursor = step_cur(
                        self.ola.cursor,
                        self.transient_pos,
                        eff_speed * ctx.rate_ratio,
                    );
                    (self.ola.grain_pos, self.ola.grain_phase, *frame, written) =
                        ([self.ola.cursor; 2], 0.0, lead_sample, written + 1);
                    continue;
                }
                self.bg_energy = self.bg_energy * bg_decay + inst_e * bg_rise;
            }
            let w0 = fast_hann_f32((self.ola.grain_phase / grain_len) as f32);
            let w1 = 1.0 - w0;
            *frame = [s0[0] * w0 + s1[0] * w1, s0[1] * w0 + s1[1] * w1];
            let rate = self.spec.out_rate;
            self.ola.step_grains(
                ctx,
                step,
                eff_speed * ctx.rate_ratio,
                grain_len,
                |c, r, p| best_wsola_offset(rate, c, r, p, step),
            );
            written += 1;
        }
        (miss, written, self.ola.done)
    }
}
#[derive(Default)]
struct TimeMachine1State {
    spec: TimeMachine1Spec,
    ola: OlaCursor,
}
impl TimeMachine1State {
    fn render(&mut self, ctx: &mut ModeRenderCtx<'_>, out: &mut [[f32; 2]]) -> (u32, usize, bool) {
        if !self.ola.begin(ctx.region.start, out) {
            return (0, 0, true);
        }
        let eff_speed = (self.spec.speed * ctx.speed).clamp(0.05, 8.0);
        let grain_len = grain_frames(self.spec.grain_ms, 4.0, 200.0, self.spec.out_rate, 128.0);
        let smooth = self.spec.smooth.clamp(0.0, 1.0);
        let (end, mut miss, mut written) = (ctx.region.end as f64, 0u32, 0usize);
        for (i, frame) in out.iter_mut().enumerate() {
            self.ola.wrap_cursor(ctx.loops, ctx.released);
            if self.ola.cursor >= end {
                self.ola.done = true;
                break;
            }
            let step = (ctx.step + ctx.step_inc * i as f64).max(0.05);
            let (m, s0, s1) = self.ola.read_pair(ctx, step, end);
            miss += m;
            let p0 = ((self.ola.grain_phase / grain_len) as f32).clamp(0.0, 1.0);
            let tri = 1.0 - (2.0 * p0 - 1.0).abs();
            let s = fast_quarter_sine_f32(tri);
            let w0 = tri + (s * s - tri) * smooth;
            let w1 = 1.0 - w0;
            *frame = [s0[0] * w0 + s1[0] * w1, s0[1] * w0 + s1[1] * w1];
            self.ola.step_grains(
                ctx,
                step,
                eff_speed * ctx.rate_ratio,
                grain_len,
                |c, _, p| snap_rising_zero(c, p),
            );
            written += 1;
        }
        (miss, written, self.ola.done)
    }
}
// 4. Tone Machine (Pitch-Locked Harmonic Formant Voicing + DC Filter)
#[derive(Default)]
struct ToneMachineState {
    spec: ToneMachineSpec,
    ola: OlaCursor,
    svf_ic1: [[f32; 3]; 2],
    svf_ic2: [[f32; 3]; 2],
    dc_x1: [f32; 2],
    dc_y1: [f32; 2],
}
impl ToneMachineState {
    fn render(&mut self, ctx: &mut ModeRenderCtx<'_>, out: &mut [[f32; 2]]) -> (u32, usize, bool) {
        if !self.ola.begin(ctx.region.start, out) {
            return (0, 0, true);
        }
        let eff_speed = (self.spec.speed * ctx.speed).clamp(0.05, 8.0);
        let sr = f64::from(self.spec.out_rate);
        let base_period = (sr / 110.0) / ctx.step.max(0.25);
        let grain_len = (base_period * (1.5 + 2.5 * f64::from(self.spec.smooth.clamp(0.0, 1.0))))
            .clamp(128.0, 2048.0);
        if self.ola.grain_phase >= grain_len {
            self.ola.grain_phase %= grain_len;
            self.ola.grain_pos[0] = self.ola.cursor;
        }
        let formant_scale = (self.spec.formant.clamp(-2.0, 2.0)).exp2();
        let grain_stride = (ctx.rate_ratio * f64::from(formant_scale)).clamp(0.05, 8.0);
        let formant_bands: [(f32, f32, f32); 3] = [
            (520.0 * formant_scale, 3.0, 0.35),
            (1450.0 * formant_scale, 3.6, 0.45),
            (2850.0 * formant_scale, 4.0, 0.30),
        ];
        let g_k_a = formant_bands.map(|(hz, q, a)| {
            let fc = hz.clamp(90.0, self.spec.out_rate as f32 * 0.42);
            ((PI * fc / self.spec.out_rate as f32).tan(), 1.0 / q, a)
        });
        let dc_r = (1.0 - TAU * 22.0 / self.spec.out_rate as f32).clamp(0.95, 0.9995);
        let inv_rr = 1.0 / ctx.rate_ratio.max(0.05);
        let calc_stride = |step: f64| {
            let ratio = (step.max(0.05) * inv_rr) as f32;
            (grain_stride * f64::from(fast_exp2_f32(0.15 * fast_log2_f32(ratio)))).clamp(0.05, 8.0)
        };
        let const_stride = (ctx.step_inc == 0.0).then(|| calc_stride(ctx.step));
        let (end, mut miss, mut written) = (ctx.region.end as f64, 0u32, 0usize);
        for (i, frame) in out.iter_mut().enumerate() {
            if self.ola.cursor >= end {
                self.ola.done = true;
                break;
            }
            let stride =
                const_stride.unwrap_or_else(|| calc_stride(ctx.step + ctx.step_inc * i as f64));
            let (m, s0, s1) = self.ola.read_pair(ctx, stride, end);
            miss += m;
            let w0 = fast_hann_f32((self.ola.grain_phase / grain_len) as f32);
            let w1 = 1.0 - w0;
            let mut y = [s0[0] * w0 + s1[0] * w1, s0[1] * w0 + s1[1] * w1];
            for ((((y_ch, ic1), ic2), dc_x), dc_y) in y
                .iter_mut()
                .zip(&mut self.svf_ic1)
                .zip(&mut self.svf_ic2)
                .zip(&mut self.dc_x1)
                .zip(&mut self.dc_y1)
            {
                let mut v = *y_ch;
                for ((&(g, k, a), c1), c2) in g_k_a.iter().zip(ic1).zip(ic2) {
                    v = svf_peak_step(v, g, k, a, c1, c2);
                }
                if self.spec.dc_filter {
                    let hp = v - *dc_x + dc_r * *dc_y;
                    (*dc_x, *dc_y, v) = (v, flush32(hp), hp);
                }
                *y_ch = v;
            }
            *frame = y;
            self.ola.step_grains(
                ctx,
                stride,
                eff_speed * ctx.rate_ratio,
                grain_len,
                |c, _, p| snap_rising_zero(c, p),
            );
            written += 1;
        }
        (miss, written, self.ola.done)
    }
}
// 5. Vintage S1200 & MP60 (Variable-Clock 12-bit DAC + 4-Pole Resonant LP)
#[derive(Default)]
struct VintageSamplerState {
    spec: VintageDacSpec,
    pos: f64,
    dac_phase: f64,
    hold: [f32; 2],
    /// 4-pole resonant analog reconstruction filter states (`[ch][stage]`).
    stages: [[f32; 4]; 2],
    init: bool,
    done: bool,
}
impl VintageSamplerState {
    fn render(&mut self, ctx: &mut ModeRenderCtx<'_>, out: &mut [[f32; 2]]) -> (u32, usize, bool) {
        if self.done {
            out.fill([0.0; 2]);
            return (0, 0, true);
        }
        if !std::mem::replace(&mut self.init, true) {
            self.pos = ctx.region.start as f64;
        }
        let (out_rate, levels) = (f64::from(self.spec.out_rate), 2048.0f32);
        let filter = match self.spec.model {
            VintageModel::S1200 => match self.spec.filter_mode {
                1 => None,
                2 => Some((2_400.0, 1.35)),
                3 => Some((4_600.0, 1.25)),
                4 => Some((7_500.0, 1.15)),
                _ => Some((11_000.0, 1.05)),
            },
            VintageModel::Mp60 => Some((16_000.0, 0.35)),
        }
        .map(|(fc, res): (f32, f32)| {
            let sr = self.spec.out_rate as f32;
            let w = (PI * fc.clamp(200.0, sr * 0.44) / sr).tan();
            (w / (1.0 + w), res)
        });
        let (end, mut miss, mut written) = (ctx.region.end as f64, 0u32, 0usize);

        for (i, frame) in out.iter_mut().enumerate() {
            if self.pos >= end {
                self.done = true;
                break;
            }
            let step = (ctx.step + ctx.step_inc * i as f64).max(0.05);
            let dac_hz = match self.spec.model {
                VintageModel::S1200 => (26_040.0
                    * (step / ctx.rate_ratio.max(0.05)).clamp(0.25, 2.0))
                .clamp(4_000.0, 52_080.0),
                VintageModel::Mp60 => 40_000.0,
            };
            self.dac_phase += (dac_hz / out_rate).clamp(0.05, 1.0);
            if self.dac_phase >= 1.0 {
                self.dac_phase -= self.dac_phase.floor();
                let mut one = [[0.0f32; 2]; 1];
                miss += read_source_with_bank(ctx, self.pos, step, None, None, &mut one);
                for (h_ch, &raw_ch) in self.hold.iter_mut().zip(&one[0]) {
                    let pre = if self.spec.model == VintageModel::Mp60 {
                        fast_tanh_f32(raw_ch * 1.15)
                    } else {
                        raw_ch.clamp(-1.0, 1.0)
                    };
                    *h_ch = (pre * levels).round() / levels;
                }
            }
            let mut s = self.hold;
            if let Some((g, res)) = filter {
                for (s_ch, st) in s.iter_mut().zip(&mut self.stages) {
                    let mut x = fast_tanh_f32(*s_ch - res * fast_tanh_f32(st[3]));
                    for pole in st.iter_mut() {
                        x = *pole + g * (x - *pole);
                        *pole = flush32(x);
                    }
                    *s_ch = x;
                }
            }
            (*frame, self.pos, written) = (s, self.pos + step, written + 1);
        }
        (miss, written, self.done)
    }
}
// Unified SourceModeEngine wrapper
#[allow(
    clippy::large_enum_variant,
    reason = "held once inside Box<SourceModeEngine> so RT mode switches never allocate or drop"
)]
enum ModeInner {
    None,
    BeatMachine(BeatMachineState),
    TimeMachine1(TimeMachine1State),
    TimeMachine2(TimeMachine2State),
    TimeMachinePro(TimeMachineProState),
    ToneMachine(ToneMachineState),
    Vintage(VintageSamplerState),
}
/// Stateful, zero-RT-allocation sampler source-mode DSP engine, pre-allocated
/// once per [`crate::Voice`] and reconfigured in place via [`Self::configure`].
pub struct SourceModeEngine {
    inner: ModeInner,
    fft: RealFft<f32>,
}
impl SourceModeEngine {
    #[must_use]
    pub fn allocate() -> Box<Self> {
        init_tables();
        Box::new(Self {
            inner: ModeInner::None,
            fft: RealFft::new(STFT_N),
        })
    }
    #[must_use]
    pub fn new(spec: SourceModeSpec) -> Self {
        let mut eng = *Self::allocate();
        eng.configure(Some(&spec));
        eng
    }
    #[must_use]
    pub const fn is_active(&self) -> bool {
        !matches!(self.inner, ModeInner::None)
    }
    pub fn deactivate(&mut self) {
        self.inner = ModeInner::None;
    }
    pub fn configure(&mut self, spec: Option<&SourceModeSpec>) {
        use ModeInner as M;
        use SourceModeSpec as S;
        self.inner = match spec {
            None => M::None,
            Some(S::BeatMachine(s)) => M::BeatMachine(BeatMachineState::new(**s)),
            Some(S::TimeMachine1(s)) => M::TimeMachine1(TimeMachine1State {
                spec: *s,
                ola: OlaCursor::default(),
            }),
            Some(S::TimeMachine2(s)) => M::TimeMachine2(TimeMachine2State {
                spec: *s,
                bg_energy: 0.05,
                ..Default::default()
            }),
            Some(S::TimeMachinePro(s)) => M::TimeMachinePro(TimeMachineProState::new(*s)),
            Some(S::ToneMachine(s)) => M::ToneMachine(ToneMachineState {
                spec: *s,
                ..Default::default()
            }),
            Some(S::Vintage(s)) => M::Vintage(VintageSamplerState {
                spec: *s,
                dac_phase: 1.0,
                ..Default::default()
            }),
        };
    }
    pub fn configure_beat_machine(&mut self, spec: &BeatMachineSpec) {
        self.inner = ModeInner::BeatMachine(BeatMachineState::new(*spec));
    }
    pub fn update_beat_machine(&mut self, spec: &BeatMachineSpec) {
        if let ModeInner::BeatMachine(st) = &mut self.inner {
            st.spec.tempo_bpm = spec.tempo_bpm.clamp(10.0, 960.0);
            (st.spec.attack_ms, st.spec.release_ms) = (spec.attack_ms, spec.release_ms);
        } else {
            self.configure_beat_machine(spec);
        }
    }
    pub fn update_params(&mut self, spec: Option<&SourceModeSpec>) {
        use ModeInner as M;
        use SourceModeSpec as S;
        match (spec, &mut self.inner) {
            (Some(S::BeatMachine(s)), M::BeatMachine(_)) => self.update_beat_machine(s),
            (Some(S::TimeMachine1(s)), M::TimeMachine1(st)) => st.spec = *s,
            (Some(S::TimeMachine2(s)), M::TimeMachine2(st)) => st.spec = *s,
            (Some(S::TimeMachinePro(s)), M::TimeMachinePro(st)) => st.spec = *s,
            (Some(S::ToneMachine(s)), M::ToneMachine(st)) => st.spec = *s,
            (Some(S::Vintage(s)), M::Vintage(st)) => st.spec = *s,
            _ => self.configure(spec),
        }
    }
    fn ola_grain_len(&self) -> f64 {
        match &self.inner {
            ModeInner::TimeMachine1(s) => {
                grain_frames(s.spec.grain_ms, 4.0, 200.0, s.spec.out_rate, 128.0)
            }
            ModeInner::TimeMachine2(s) => {
                grain_frames(s.spec.grain_ms, 8.0, 160.0, s.spec.out_rate, 256.0)
            }
            ModeInner::ToneMachine(_) => 512.0,
            _ => 1.0,
        }
    }
    /// What a time-stretching mode reads from its own cursor on, at the voice's
    /// (step, speed, rate ratio). `None` for the modes that keep to the voice's
    /// cursor.
    pub(crate) fn stretch_reads(
        &self,
        start: u64,
        (step, speed, rate_ratio): (f64, f64, f64),
    ) -> Option<StretchReads> {
        let moves = |own: f64| (own * speed).clamp(0.05, 8.0) * rate_ratio;
        let range = |at: f64, before: f64, after: f64| {
            let low = (at - before).max(0.0);
            (low as u64, (at + after - low).ceil() as u64)
        };
        let grain = self.ola_grain_len() * step;
        // (cursors, own speed, frames a grain may start from its cursor, its frames)
        let (ola, own, search, grain) = match &self.inner {
            ModeInner::TimeMachinePro(s) => {
                let half = STFT_HALF as f64 * step.max(rate_ratio);
                let from = if s.started { 0.0 } else { start as f64 };
                return Some(StretchReads {
                    near: [range(s.read_pos.max(from), half, half), (0, 0), (0, 0)],
                    moves: moves(s.spec.speed),
                    loop_state: s.loop_state,
                });
            }
            ModeInner::TimeMachine1(s) => (&s.ola, s.spec.speed, 0.0, grain),
            ModeInner::TimeMachine2(s) => {
                let search = (WSOLA_SEARCH * WSOLA_MAX_SCALE) as f64 * step;
                // A copied transient plays on from a grain at the note's pitch.
                let copied = s.spec.lock_frames() * u32::from(s.spec.transient_copy);
                let grain = grain + f64::from(copied) * step;
                (&s.ola, s.spec.speed, search, grain)
            }
            // At most 2048 steps, at up to four times the formant.
            ModeInner::ToneMachine(s) => (&s.ola, s.spec.speed, 0.0, 8192.0 * rate_ratio),
            ModeInner::None | ModeInner::BeatMachine(_) | ModeInner::Vintage(_) => return None,
        };
        let begun = ola.init.then_some((ola.cursor, ola.grain_pos));
        let (cursor, [a, b]) = begun.unwrap_or((start as f64, [start as f64; 2]));
        Some(StretchReads {
            near: [
                range(cursor, search, search + grain),
                range(a, 0.0, grain),
                range(b, 0.0, grain),
            ],
            moves: moves(own),
            loop_state: ola.loop_state,
        })
    }
    #[must_use]
    pub fn grain_phase(&self) -> f64 {
        let len = self.ola_grain_len();
        match &self.inner {
            ModeInner::TimeMachine1(s) => (s.ola.grain_phase / len).rem_euclid(1.0),
            ModeInner::TimeMachine2(s) => (s.ola.grain_phase / len).rem_euclid(1.0),
            ModeInner::ToneMachine(s) => (s.ola.grain_phase / len).rem_euclid(1.0),
            ModeInner::TimeMachinePro(s) => (s.ola_read as f64 / STFT_N as f64).rem_euclid(1.0),
            _ => 0.0,
        }
    }
    pub fn set_grain_phase(&mut self, phase: f64) {
        let scaled = phase.rem_euclid(1.0) * self.ola_grain_len();
        match &mut self.inner {
            ModeInner::TimeMachine1(s) => s.ola.grain_phase = scaled,
            ModeInner::TimeMachine2(s) => s.ola.grain_phase = scaled,
            ModeInner::ToneMachine(s) => s.ola.grain_phase = scaled,
            _ => {}
        }
    }
    pub fn set_tempo_bpm(&mut self, bpm: f64) {
        if let ModeInner::BeatMachine(st) = &mut self.inner {
            st.spec.tempo_bpm = bpm.clamp(10.0, 960.0);
        }
    }
    pub fn set_tmpro_hq(&mut self, hq: bool) {
        if let ModeInner::TimeMachinePro(st) = &mut self.inner {
            st.hq = hq;
        }
    }
    #[must_use]
    pub const fn tmpro_hq(&self) -> bool {
        matches!(&self.inner, ModeInner::TimeMachinePro(st) if st.hq)
    }
    #[must_use]
    pub fn active_spec(&self) -> Option<SourceModeSpec> {
        use SourceModeSpec as S;
        match &self.inner {
            ModeInner::None => None,
            ModeInner::BeatMachine(s) => Some(S::BeatMachine(Box::new(s.spec))),
            ModeInner::TimeMachine1(s) => Some(S::TimeMachine1(s.spec)),
            ModeInner::TimeMachine2(s) => Some(S::TimeMachine2(s.spec)),
            ModeInner::TimeMachinePro(s) => Some(S::TimeMachinePro(s.spec)),
            ModeInner::ToneMachine(s) => Some(S::ToneMachine(s.spec)),
            ModeInner::Vintage(s) => Some(S::Vintage(s.spec)),
        }
    }
    pub fn set_speed(&mut self, speed: f64) {
        let s = speed.clamp(0.05, 8.0);
        match &mut self.inner {
            ModeInner::TimeMachine1(st) => st.spec.speed = s,
            ModeInner::TimeMachine2(st) => st.spec.speed = s,
            ModeInner::TimeMachinePro(st) => st.spec.speed = s,
            ModeInner::ToneMachine(st) => st.spec.speed = s,
            ModeInner::None | ModeInner::BeatMachine(_) | ModeInner::Vintage(_) => {}
        }
    }
    pub(crate) fn advance_silent(
        &mut self,
        region: &Region,
        loops: &[Loop],
        released: bool,
        frames: usize,
        (delta_pos, speed, rate_ratio): (f64, f64, f64),
    ) -> bool {
        let (start, end, n) = (region.start as f64, region.end as f64, frames as f64);
        let tm_delta = |s: f64| (s * speed).clamp(0.05, 8.0) * rate_ratio * n;
        let step_ola = |ola: &mut OlaCursor, s: f64| {
            ola.advance_silent(start, end, tm_delta(s), loops, released)
        };
        match &mut self.inner {
            ModeInner::None => true,
            ModeInner::BeatMachine(st) => {
                if st.done || st.spec.slice_count == 0 {
                    st.done = true;
                } else if let Some(sel) = st.spec.selected_slice {
                    st.active_pos += delta_pos;
                    st.done |= st.active_pos >= st.spec.slice(sel).end_frame as f64;
                } else if active_loop_entry(loops, released).is_none() {
                    let sr = f64::from(st.spec.out_rate).max(1.0);
                    let bps = st.spec.tempo_bpm.clamp(10.0, 960.0) / (60.0 * sr);
                    st.beat_pos += n * bps;
                    let last = st.spec.slice(st.spec.slice_count - 1);
                    let last_end = last.beat_offset.max(0.0)
                        + last.end_frame.saturating_sub(last.start_frame) as f64 * bps;
                    st.done |= st.beat_pos >= st.loop_end_beats(sr).max(last_end);
                }
                st.done
            }
            ModeInner::TimeMachine1(s) => step_ola(&mut s.ola, s.spec.speed),
            ModeInner::TimeMachine2(s) => step_ola(&mut s.ola, s.spec.speed),
            ModeInner::ToneMachine(s) => step_ola(&mut s.ola, s.spec.speed),
            ModeInner::TimeMachinePro(s) => {
                s.read_pos = s.read_pos.max(start) + tm_delta(s.spec.speed);
                s.wrap_loop(loops, released);
                s.done |= s.read_pos >= end;
                s.done
            }
            ModeInner::Vintage(s) => {
                if !std::mem::replace(&mut s.init, true) {
                    s.pos = start;
                }
                s.pos += delta_pos;
                s.done |= s.pos >= end;
                s.done
            }
        }
    }
    pub fn render(
        &mut self,
        ctx: &mut ModeRenderCtx<'_>,
        out: &mut [[f32; 2]],
    ) -> (u32, usize, bool) {
        match &mut self.inner {
            ModeInner::None => {
                out.fill([0.0; 2]);
                (0, 0, true)
            }
            ModeInner::BeatMachine(st) => st.render(ctx, out),
            ModeInner::TimeMachine1(st) => st.render(ctx, out),
            ModeInner::TimeMachine2(st) => st.render(ctx, out),
            ModeInner::TimeMachinePro(st) => st.render(ctx, &mut self.fft, out),
            ModeInner::ToneMachine(st) => st.render(ctx, out),
            ModeInner::Vintage(st) => st.render(ctx, out),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kontra_stream::{BlobKey, Encoding, MemSource, SampleFmt, Store, StoreConfig};
    use std::sync::Arc;

    fn make_sine_region(store: &mut Store, frames: u64, hz: f64, sr: u32) -> Region {
        let fmt = SampleFmt {
            encoding: Encoding::F32,
            channels: 1,
        };
        let bytes: Vec<u8> = (0..frames)
            .flat_map(|i| {
                let t = i as f64 / f64::from(sr);
                let s = ((std::f64::consts::TAU * hz * t).sin() * 0.6
                    + (std::f64::consts::TAU * 2.0 * hz * t).sin() * 0.25)
                    as f32;
                s.to_le_bytes()
            })
            .collect();
        let sample = store
            .load(
                &BlobKey {
                    file: format!("srcmode-{frames}-{hz}").into(),
                    offset: 0,
                    fmt,
                },
                Arc::new(MemSource::new(fmt, bytes)),
                frames,
                std::slice::from_ref(&(0..frames)),
            )
            .expect("load sample");
        Region {
            sample,
            start: 0,
            end: frames,
            loops: None,
            reverse: false,
            mix: None,
            table: None,
        }
    }

    /// Every page of the window a hop reads is due now, however slowly the
    /// window moves; the frames after it are due as it gets there.
    #[test]
    fn what_a_stretching_mode_reads_at_once_is_due_at_once() {
        let mut store = Store::new(StoreConfig::DEFAULT).expect("store");
        let region = make_sine_region(&mut store, 96_000, 220.0, 48_000);
        let eng = SourceModeEngine::new(SourceModeSpec::TimeMachinePro(TimeMachineProSpec {
            speed: 0.05,
            keep_formants: true,
            formant_shift: 0.0,
            envelope_order: 0.5,
            out_rate: 48_000,
        }));
        let reads = eng.stretch_reads(48_000, (8.0, 1.0, 1.0)).expect("reads");
        // When frame `n` is first due, as the stream counts it along a run.
        let due = |n: u64| {
            let mut due = None::<u64>;
            reads.requests((&region, &[], false), 4_096, |first, frames, at, pace| {
                if (first..first + frames).contains(&n) {
                    let here = at + ((n - first) as f64 / pace) as u64;
                    due = Some(due.map_or(here, |d| d.min(here)));
                }
            });
            due
        };
        // 512 frames at a step of 8, around the start.
        for n in [46_000, 48_000, 50_000] {
            assert_eq!(due(n), Some(0), "frame {n}");
        }
        assert_eq!(due(50_048 + 1_000), Some(20_000));
        assert_eq!(due(60_000), None);
    }

    #[test]
    fn beat_machine_supports_over_64_slices_and_fast_tempo_scaling() {
        let sr = 48_000u32;
        let slice_len = 240u64;
        let slice_count = 96usize;
        assert!(slice_count > 64 && slice_count <= MAX_BEAT_SLICES);
        let total = slice_len * slice_count as u64;
        let mut store = Store::new(StoreConfig::DEFAULT).expect("store");
        let region = make_sine_region(&mut store, total, 440.0, sr);
        let slices: Vec<BeatSlice> = (0..slice_count)
            .map(|i| BeatSlice {
                start_frame: i as u64 * slice_len,
                end_frame: (i as u64 + 1) * slice_len,
                beat_offset: i as f64 * 0.05,
            })
            .collect();
        // 480 BPM (= 120 BPM * 4x saved speed) must not be clamped to 300 BPM.
        let spec = BeatMachineSpec::from_slices(&slices, 480.0, sr);
        assert_eq!(spec.slice_count, slice_count);
        assert!((spec.tempo_bpm - 480.0).abs() < 1e-6);

        let mut eng = SourceModeEngine::new(SourceModeSpec::BeatMachine(Box::new(spec)));
        match eng.active_spec() {
            Some(SourceModeSpec::BeatMachine(s)) => {
                assert_eq!(s.slice_count, slice_count);
                assert!((s.tempo_bpm - 480.0).abs() < 1e-6);
            }
            other => panic!("expected BeatMachine spec, got {other:?}"),
        }
        let client = store.client();
        let mut decoded = Decoded::new();
        let mut win = vec![[0.0f32; 2]; 512];
        let mut out = vec![[0.0f32; 2]; 30_000];
        let mut ctx = ModeRenderCtx {
            region: &region,
            loops: &[],
            released: false,
            client: &client,
            mix: None,
            decoded: &mut decoded,
            win: &mut win,
            step: 1.0,
            step_inc: 0.0,
            speed: 1.0,
            rate_ratio: 1.0,
        };
        let (miss, written, done) = eng.render(&mut ctx, &mut out);
        assert_eq!(miss, 0);
        assert!(done, "96 slices at 480 BPM should finish within 30k frames");
        assert!(written > 20_000 && written < 30_000, "written={written}");
        // Slice #80 triggers at beat 4.0 -> 4.0 / (480/60) * 48000 = 24000 frames; verify audio there!
        let late_peak = out[23_500..written]
            .iter()
            .map(|f| f[0].abs().max(f[1].abs()))
            .fold(0.0f32, f32::max);
        assert!(
            late_peak > 0.1,
            "slices past #64 must produce audible audio (peak={late_peak})"
        );
        assert!(
            out[..written]
                .iter()
                .all(|f| f[0].is_finite() && f[1].is_finite())
        );
    }

    #[test]
    fn tmpro_hq_flag_toggles_phase_locking_cleanly() {
        let sr = 48_000u32;
        let mut store = Store::new(StoreConfig::DEFAULT).expect("store");
        let region = make_sine_region(&mut store, 16_384, 330.0, sr);
        let render = |hq: bool| {
            let mut eng =
                SourceModeEngine::new(SourceModeSpec::TimeMachinePro(TimeMachineProSpec {
                    speed: 0.6,
                    keep_formants: true,
                    formant_shift: 0.35,
                    envelope_order: 0.7,
                    out_rate: sr,
                }));
            eng.set_tmpro_hq(hq);
            assert_eq!(eng.tmpro_hq(), hq);
            let client = store.client();
            let mut decoded = Decoded::new();
            let mut win = vec![[0.0f32; 2]; 2048];
            let mut out = vec![[0.0f32; 2]; 4096];
            let mut ctx = ModeRenderCtx {
                region: &region,
                loops: &[],
                released: false,
                client: &client,
                mix: None,
                decoded: &mut decoded,
                win: &mut win,
                step: 1.25,
                step_inc: 0.0,
                speed: 1.0,
                rate_ratio: 1.0,
            };
            let _ = eng.render(&mut ctx, &mut out);
            out
        };
        let hi = render(true);
        let lo = render(false);
        assert!(hi.iter().all(|f| f[0].is_finite() && f[1].is_finite()));
        assert!(lo.iter().all(|f| f[0].is_finite() && f[1].is_finite()));
        let peak_hi = hi.iter().map(|f| f[0].abs()).fold(0.0f32, f32::max);
        let peak_lo = lo.iter().map(|f| f[0].abs()).fold(0.0f32, f32::max);
        assert!(peak_hi > 0.1 && peak_lo > 0.1, "peaks {peak_hi} {peak_lo}");
        let diff_rms = (hi[512..]
            .iter()
            .zip(&lo[512..])
            .map(|(a, b)| {
                let d = a[0] - b[0];
                d * d
            })
            .sum::<f32>()
            / (hi.len() - 512) as f32)
            .sqrt();
        assert!(
            diff_rms > 1e-3,
            "HQ vs standard TMPro should differ measurably (diff_rms={diff_rms})"
        );
    }

    #[test]
    fn effective_region_start_allows_loop_starting_before_region_start() {
        let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
        let mut region = make_sine_region(&mut store, 4096, 220.0, 48_000);
        region.start = 1500;
        let loops = [Loop {
            start: 400,
            end: 2000,
            ..Default::default()
        }];
        let start_floor = effective_region_start(&region, &loops);
        assert_eq!(start_floor, 400);
        assert_eq!(effective_region_start(&region, &[]), 1500);

        let client = store.client();
        let mut decoded = Decoded::new();
        let mut buf = [[0.0f32; 2]; 128];
        let mut ctx = ModeRenderCtx {
            region: &region,
            loops: &loops,
            released: false,
            client: &client,
            mix: None,
            decoded: &mut decoded,
            win: &mut buf,
            step: 1.0,
            step_inc: 0.0,
            speed: 1.0,
            rate_ratio: 1.0,
        };
        let missing = read_region_span(&mut ctx, start_floor, 400, 128, None);
        assert_eq!(missing, 0);
        let peak = buf.iter().map(|f| f[0].abs()).fold(0.0f32, f32::max);
        assert!(
            peak > 0.1,
            "frames inside loop.start..region.start must not be zeroed (peak={peak})"
        );
    }
}
