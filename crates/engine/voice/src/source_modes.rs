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

use kontra_dsp_core::{flush_f32 as flush32, math::fast_tanh_f32};
use kontra_stream::{Decoded, Mix, StreamClient};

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
pub const MAX_BEAT_SLICES: usize = 64;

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
            tempo_bpm: tempo_bpm.clamp(20.0, 300.0),
            attack_ms: 0.5,
            release_ms: 10.0,
            selected_slice: None,
            out_rate: out_rate.max(8_000),
        }
    }
}

/// Configuration for classic Time Machine 1 (fixed-grain OLA).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TimeMachine1Spec {
    pub speed: f64,
    pub grain_ms: f32,
    pub smooth: f32,
    pub out_rate: u32,
}

/// Configuration for Time Machine 2 (transient-preserving WSOLA).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TimeMachine2Spec {
    pub speed: f64,
    pub grain_ms: f32,
    pub transient_copy: bool,
    pub out_rate: u32,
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
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ToneMachineSpec {
    pub speed: f64,
    pub formant: f32,
    pub smooth: f32,
    pub dc_filter: bool,
    pub out_rate: u32,
}

/// Vintage sampler DAC model.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VintageModel {
    /// 26.04 kHz variable-clock 12-bit DAC + 4-pole resonant SSM2044 reconstruction LP.
    S1200,
    /// 40 kHz 12-bit DAC + warm analog soft saturation + 4-pole reconstruction LP.
    Mp60,
}

/// Configuration for vintage variable-clock DAC & resonant reconstruction filter modes.
#[derive(Clone, Copy, Debug, PartialEq)]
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

// ---------------------------------------------------------------------------
// Shared zero-allocation DSP helpers
// ---------------------------------------------------------------------------

fn read_region_span(
    region: &Region,
    client: &StreamClient,
    mix: Option<&Mix>,
    decoded: &mut Decoded,
    first: i64,
    win: &mut [[f32; 2]],
) -> u32 {
    let len = win.len();
    let map = |frame: u64| {
        usize::try_from(
            i64::try_from(frame)
                .unwrap_or(i64::MAX)
                .saturating_sub(first),
        )
        .unwrap_or(0)
        .min(len)
    };
    let (from, to) = (map(region.start), map(region.end));
    let (head, rest) = win.split_at_mut(from);
    head.fill([0.0; 2]);
    let (body, tail) = rest.split_at_mut(to.saturating_sub(from));
    tail.fill([0.0; 2]);
    if body.is_empty() {
        return 0;
    }
    let source = u64::try_from(first.saturating_add(from as i64)).unwrap_or(0);
    region
        .sample
        .read_cached(client, source, body, mix, Some(decoded))
        .missing
}

#[inline]
fn sample_cubic(buf: &[[f32; 2]], x: f64) -> [f32; 2] {
    if buf.is_empty() || !x.is_finite() {
        return [0.0; 2];
    }
    let max_i = (buf.len() - 1) as i64;
    let i1 = x.floor() as i64;
    let t = (x - i1 as f64) as f32;
    let get = |idx: i64| {
        buf.get(idx.clamp(0, max_i) as usize)
            .copied()
            .unwrap_or([0.0; 2])
    };
    let (y0, y1, y2, y3) = (get(i1 - 1), get(i1), get(i1 + 1), get(i1 + 2));
    let interp = |a: f32, b: f32, c: f32, d: f32| -> f32 {
        let c0 = b;
        let c1 = 0.5 * (c - a);
        let c2 = a - 2.5 * b + 2.0 * c - 0.5 * d;
        let c3 = 0.5 * (d - a) + 1.5 * (b - c);
        ((c3 * t + c2) * t + c1) * t + c0
    };
    [
        interp(y0[0], y1[0], y2[0], y3[0]),
        interp(y0[1], y1[1], y2[1], y3[1]),
    ]
}

#[inline]
fn read_source_bandlimited(
    ctx: &mut ModeRenderCtx<'_>,
    pos: f64,
    stride: f64,
    out: &mut [[f32; 2]],
) -> u32 {
    let abs = stride.abs();
    let Some(bank) = (abs > 1.0 + 1e-6)
        .then(|| crate::resample::SincBank::of(abs))
        .flatten()
    else {
        return read_source_at(ctx, pos, stride, out);
    };
    if out.is_empty() {
        return 0;
    }
    let (before, after) = (bank.half, bank.padded_frames - bank.half);
    let win_len = ctx.win.len();
    let end_pos = pos + stride * (out.len() - 1) as f64;
    let lo = pos.min(end_pos).floor() as i64 - before as i64;
    let hi = pos.max(end_pos).floor() as i64 + after as i64 + 2;
    let need = usize::try_from(hi - lo).unwrap_or(usize::MAX);
    if need > 0
        && need <= win_len
        && let Some(sub) = ctx.win.get_mut(..need)
    {
        let miss = read_region_span(ctx.region, ctx.client, ctx.mix, ctx.decoded, lo, sub);
        let origin = lo as f64;
        for (k, frame) in out.iter_mut().enumerate() {
            *frame = crate::granular::read_at(sub, pos + stride * k as f64 - origin, Some(bank));
        }
        return miss;
    }
    let span = (before + after + 3).min(win_len);
    let mut miss = 0u32;
    let mut p = pos;
    for frame in out.iter_mut() {
        let first = p.floor() as i64 - before as i64;
        if let Some(sub) = ctx.win.get_mut(..span) {
            miss += read_region_span(ctx.region, ctx.client, ctx.mix, ctx.decoded, first, sub);
            *frame = crate::granular::read_at(sub, p - first as f64, Some(bank));
        }
        p += stride;
    }
    miss
}

#[inline]
fn read_source_at(ctx: &mut ModeRenderCtx<'_>, pos: f64, stride: f64, out: &mut [[f32; 2]]) -> u32 {
    if out.is_empty() {
        return 0;
    }
    let end_pos = pos + stride * out.len() as f64;
    let lo = pos.min(end_pos).floor() as i64 - 2;
    let hi = pos.max(end_pos).ceil() as i64 + 3;
    let need = usize::try_from(hi - lo).unwrap_or(0);
    let win_len = ctx.win.len();
    if need == 0 || need > win_len {
        // Chunked fallback for very large pitch ratios.
        let mut miss = 0u32;
        let mut p = pos;
        for frame in out.iter_mut() {
            let base = p.floor() as i64 - 1;
            let span = 4.min(win_len);
            if let Some(sub) = ctx.win.get_mut(..span) {
                miss += read_region_span(ctx.region, ctx.client, ctx.mix, ctx.decoded, base, sub);
                *frame = sample_cubic(sub, p - base as f64);
            }
            p += stride;
        }
        return miss;
    }
    let Some(sub) = ctx.win.get_mut(..need) else {
        return 0;
    };
    let miss = read_region_span(ctx.region, ctx.client, ctx.mix, ctx.decoded, lo, sub);
    let origin = lo as f64;
    for (k, frame) in out.iter_mut().enumerate() {
        *frame = sample_cubic(sub, pos + stride * k as f64 - origin);
    }
    miss
}

/// In-place radix-2 Cooley-Tukey complex FFT (`N = 512`, zero heap allocation).
fn fft_512(re: &mut [f32; STFT_N], im: &mut [f32; STFT_N], inverse: bool) {
    let mut j = 0usize;
    for i in 1..STFT_N {
        let mut bit = STFT_N >> 1;
        while (j & bit) != 0 {
            j ^= bit;
            bit >>= 1;
        }
        j ^= bit;
        if i < j {
            re.swap(i, j);
            im.swap(i, j);
        }
    }
    let sign = if inverse { 1.0f32 } else { -1.0f32 };
    let mut len = 2usize;
    while len <= STFT_N {
        let half = len >> 1;
        let ang = sign * TAU / len as f32;
        let (w_sin, w_cos) = ang.sin_cos();
        for (re_blk, im_blk) in re.chunks_exact_mut(len).zip(im.chunks_exact_mut(len)) {
            let (re_lo, re_hi) = re_blk.split_at_mut(half);
            let (im_lo, im_hi) = im_blk.split_at_mut(half);
            let (mut wr, mut wi) = (1.0f32, 0.0f32);
            for (((ur, ui), vr_slot), vi_slot) in re_lo
                .iter_mut()
                .zip(im_lo.iter_mut())
                .zip(re_hi.iter_mut())
                .zip(im_hi.iter_mut())
            {
                let (rb, ib) = (*vr_slot, *vi_slot);
                let vr = rb * wr - ib * wi;
                let vi = rb * wi + ib * wr;
                let (ra, ia) = (*ur, *ui);
                *ur = ra + vr;
                *ui = ia + vi;
                *vr_slot = ra - vr;
                *vi_slot = ia - vi;
                let next_wr = wr * w_cos - wi * w_sin;
                wi = wr * w_sin + wi * w_cos;
                wr = next_wr;
            }
        }
        len <<= 1;
    }
    if inverse {
        let inv_n = 1.0 / STFT_N as f32;
        for (r, x) in re.iter_mut().zip(im.iter_mut()) {
            *r *= inv_n;
            *x *= inv_n;
        }
    }
}

#[inline]
fn princarg(phase: f32) -> f32 {
    let p = (phase + PI).rem_euclid(TAU) - PI;
    if p.is_finite() { p } else { 0.0 }
}

/// Extracts smoothed cepstral log-magnitude spectral envelope (`0..=256` bins).
fn cepstral_envelope_512(
    mag: &[f32; STFT_BINS],
    lifter: usize,
    out_log_env: &mut [f32; STFT_BINS],
) {
    let mut re = [0.0f32; STFT_N];
    let mut im = [0.0f32; STFT_N];
    for (k, &m) in mag.iter().enumerate() {
        let lm = m.max(1e-5).ln();
        if let Some(slot) = re.get_mut(k) {
            *slot = lm;
        }
        if k > 0
            && k < STFT_HALF
            && let Some(mirror) = re.get_mut(STFT_N - k)
        {
            *mirror = lm;
        }
    }
    fft_512(&mut re, &mut im, true);
    im.fill(0.0);
    let cut = lifter.clamp(6, 64);
    for k in 1..STFT_HALF {
        let w = if k < cut {
            if k > cut * 3 / 4 {
                let t = (k - cut * 3 / 4) as f32 / (cut - cut * 3 / 4).max(1) as f32;
                0.5 * (1.0 + (PI * t).cos())
            } else {
                1.0
            }
        } else {
            0.0
        };
        if let Some(v) = re.get_mut(k) {
            *v *= w;
        }
        if let Some(v) = re.get_mut(STFT_N - k) {
            *v *= w;
        }
    }
    if let Some(nyq) = re.get_mut(STFT_HALF) {
        *nyq = 0.0;
    }
    fft_512(&mut re, &mut im, false);
    if let Some(src) = re.get(..STFT_BINS) {
        out_log_env.copy_from_slice(src);
    }
}

/// Snaps a granular reset target to the nearest rising zero-crossing within ±64 samples
/// so overlapping grains stay phase-aligned without destructive comb cancellation or splice clicks.
fn snap_rising_zero(ctx: &mut ModeRenderCtx<'_>, target: f64) -> f64 {
    let mut buf = [[0.0f32; 2]; 128];
    let start = (target.floor() - 64.0).max(ctx.region.start as f64);
    let _ = read_source_at(ctx, start, 1.0, &mut buf);
    let mid = (target - start).round().clamp(1.0, 126.0) as usize;
    let mut best_dist = usize::MAX;
    let mut best = target;
    for k in 1..buf.len() {
        if let (Some(a), Some(b)) = (buf.get(k - 1), buf.get(k)) {
            let m0 = a[0] + a[1];
            let m1 = b[0] + b[1];
            if m0 <= 0.0 && m1 > 0.0 {
                let d = k.abs_diff(mid);
                if d < best_dist {
                    best_dist = d;
                    best = start + k as f64;
                }
            }
        }
    }
    best.clamp(
        ctx.region.start as f64,
        (ctx.region.end as f64 - 1.0).max(ctx.region.start as f64),
    )
}

/// 2nd-order TPT SVF peaking filter step (used by Tone Machine formant bank).
#[inline]
fn svf_peak_step(x: f32, g: f32, k: f32, a: f32, ic1: &mut f32, ic2: &mut f32) -> f32 {
    let a1 = 1.0 / (1.0 + g * (g + k));
    let a2 = g * a1;
    let a3 = g * a2;
    let v3 = x - *ic2;
    let v1 = a1 * *ic1 + a2 * v3;
    let v2 = *ic2 + a2 * *ic1 + a3 * v3;
    *ic1 = flush32(2.0 * v1 - *ic1);
    *ic2 = flush32(2.0 * v2 - *ic2);
    x + a * (k * v1)
}

// ---------------------------------------------------------------------------
// 1. Beat Machine (Tempo-synced ZoneSlices sequencer)
// ---------------------------------------------------------------------------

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
            beat_pos: 0.0,
            next_slice: 0,
            active_slice: None,
            active_pos: 0.0,
            active_elapsed: 0,
            prev_pos: 0.0,
            prev_end: 0,
            xfade_left: 0,
            xfade_total: ((spec.out_rate as f32 * 0.0015).round() as u32).max(4),
            done: false,
        };
        st.init_selected();
        st
    }

    fn reset_in_place(&mut self, spec: &BeatMachineSpec) {
        self.spec = *spec;
        self.beat_pos = 0.0;
        self.next_slice = 0;
        self.active_slice = None;
        self.active_pos = 0.0;
        self.active_elapsed = 0;
        self.prev_pos = 0.0;
        self.prev_end = 0;
        self.xfade_left = 0;
        self.xfade_total = ((spec.out_rate as f32 * 0.0015).round() as u32).max(4);
        self.done = false;
        self.init_selected();
    }

    fn init_selected(&mut self) {
        if let Some(sel) = self.spec.selected_slice {
            if let Some(s) = self
                .spec
                .slices
                .get(sel)
                .filter(|_| sel < self.spec.slice_count)
            {
                self.active_slice = Some(sel);
                self.active_pos = s.start_frame as f64;
                self.next_slice = self.spec.slice_count;
            } else {
                self.done = true;
            }
        }
    }

    fn slice_beat(&self, idx: usize) -> f64 {
        self.spec
            .slices
            .get(idx)
            .map_or(0.0, |s| s.beat_offset.max(0.0))
    }

    fn loop_end_beats(&self, sr: f64) -> f64 {
        let count = self.spec.slice_count;
        if count == 0 {
            return 0.0;
        }
        let last = self.spec.slices.get(count - 1).copied().unwrap_or_default();
        let step_beats = if count >= 2 {
            let prev = self.spec.slices.get(count - 2).copied().unwrap_or_default();
            (last.beat_offset - prev.beat_offset).max(0.25)
        } else {
            let bpm = self.spec.tempo_bpm.clamp(20.0, 300.0);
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
        let beats_per_frame = self.spec.tempo_bpm.clamp(20.0, 300.0) / (60.0 * sr);
        let looped = self.spec.selected_slice.is_none()
            && ctx
                .loops
                .iter()
                .any(|l| l.end > l.start && l.count != 1 && !(l.until_release && ctx.released));
        let loop_end = if looped { self.loop_end_beats(sr) } else { 0.0 };
        let mut miss = 0u32;
        let mut written = 0usize;

        for (i, frame) in out.iter_mut().enumerate() {
            let step = (ctx.step + ctx.step_inc * i as f64).max(0.01);
            if looped && self.next_slice >= self.spec.slice_count && self.beat_pos >= loop_end {
                self.beat_pos -= loop_end;
                self.next_slice = 0;
            }
            // Trigger any slice whose tempo-synced musical beat position has arrived.
            while self.next_slice < self.spec.slice_count
                && self.beat_pos >= self.slice_beat(self.next_slice)
            {
                if let Some(cur) = self.active_slice
                    && let Some(cur_s) = self.spec.slices.get(cur)
                {
                    self.prev_pos = self.active_pos;
                    self.prev_end = cur_s.end_frame;
                    self.xfade_left = self.xfade_total;
                }
                if let Some(s) = self.spec.slices.get(self.next_slice).copied() {
                    self.active_slice = Some(self.next_slice);
                    self.active_pos = s.start_frame as f64;
                    self.active_elapsed = 0;
                }
                self.next_slice += 1;
            }

            let fade_out = if self.xfade_left > 0 {
                self.xfade_left as f32 / self.xfade_total as f32
            } else {
                0.0
            };
            let fade_in = if self.xfade_left > 0 {
                1.0 - fade_out
            } else {
                1.0
            };

            let mut cur_s = [0.0f32; 2];
            if let Some(idx) = self.active_slice
                && let Some(s) = self.spec.slices.get(idx).copied()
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
                    let rem_out = (end_f - self.active_pos) / step;
                    let rel_g = (rem_out / rel_frames).clamp(0.0, 1.0) as f32;
                    let env = atk_g * rel_g * fade_in;
                    cur_s = [one[0][0] * env, one[0][1] * env];
                    self.active_pos += step;
                    self.active_elapsed += 1;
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
                cur_s[0] += prev[0][0] * fade_out;
                cur_s[1] += prev[0][1] * fade_out;
                self.xfade_left -= 1;
            }

            *frame = cur_s;
            self.beat_pos += beats_per_frame;
            written += 1;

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

// ---------------------------------------------------------------------------
// 2. Time Machine Pro (Phase-Locked Cepstral Formant-Preserving STFT Vocoder)
// ---------------------------------------------------------------------------

struct TimeMachineProState {
    spec: TimeMachineProSpec,
    read_pos: f64,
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
            read_pos: 0.0,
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

    fn reset_in_place(&mut self, spec: TimeMachineProSpec) {
        self.spec = spec;
        self.read_pos = 0.0;
        self.started = false;
        self.tail_drained = false;
        self.prev_ana_phase[0].fill(0.0);
        self.prev_ana_phase[1].fill(0.0);
        self.synth_phase[0].fill(0.0);
        self.synth_phase[1].fill(0.0);
        self.ola.fill([0.0; 2]);
        self.ola_read = 0;
        self.ready = 0;
        self.done = false;
    }

    fn synthesize_hop(&mut self, ctx: &mut ModeRenderCtx<'_>, step: f64) -> u32 {
        let hann = &*HANN_512;
        let eff_speed = (self.spec.speed * ctx.speed).clamp(0.05, 8.0);
        let rate_ratio = ctx.rate_ratio.max(0.05);
        let pitch_step = step.max(0.05);
        let ana_hop = eff_speed * rate_ratio * STFT_HOP as f64;
        let pitch_ratio = (pitch_step / rate_ratio).clamp(0.25, 4.0);
        let apply_formant = (self.spec.keep_formants && (pitch_ratio - 1.0).abs() > 0.02)
            || self.spec.formant_shift.abs() > 0.01;
        let formant_ratio = (self.spec.formant_shift.clamp(-2.0, 2.0)).exp2();
        let lifter = (10.0 + self.spec.envelope_order.clamp(0.0, 1.0) * 26.0).round() as usize;

        // Read Frame B (pitched at `pitch_step`) centered at `read_pos`.
        let half_b = (STFT_HALF as f64) * pitch_step;
        let mut frame_b = [[0.0f32; 2]; STFT_N];
        let mut miss =
            read_source_bandlimited(ctx, self.read_pos - half_b, pitch_step, &mut frame_b);

        // Read Frame A (unpitched original spectrum) when preserving/shifting formants.
        let mut frame_a = [[0.0f32; 2]; STFT_N];
        if apply_formant {
            let half_a = (STFT_HALF as f64) * rate_ratio;
            miss += read_source_bandlimited(ctx, self.read_pos - half_a, rate_ratio, &mut frame_a);
        }

        let phase_scale = (ana_hop / (STFT_HOP as f64 * pitch_step)).clamp(0.05, 8.0) as f32;
        let cola_norm = 1.0f32 / 1.5; // 4 overlapping Hann^2 windows at 75% overlap sum to 1.5

        for ch in 0..2 {
            let mut re = [0.0f32; STFT_N];
            let mut im = [0.0f32; STFT_N];
            for ((dst, src), &w) in re.iter_mut().zip(&frame_b).zip(hann) {
                *dst = src.get(ch).copied().unwrap_or(0.0) * w;
            }
            fft_512(&mut re, &mut im, false);

            let mut mag_b = [0.0f32; STFT_BINS];
            let mut ph_b = [0.0f32; STFT_BINS];
            for (((m, p), &r), &i_v) in mag_b.iter_mut().zip(&mut ph_b).zip(&re).zip(&im) {
                *m = r.hypot(i_v);
                *p = i_v.atan2(r);
            }

            // Nearest-peak Identity Phase Locking (Laroche & Dolson): lock both the
            // left and right skirts of every spectral peak to its nearest peak's rotation.
            let mut peaks = [0usize; STFT_BINS];
            let mut peak_count = 0usize;
            if mag_b[0] >= mag_b[1] && mag_b[0] > 1e-6 {
                peaks[0] = 0;
                peak_count = 1;
            }
            for (k, &[prev, cur, next]) in mag_b.array_windows::<3>().enumerate() {
                if cur >= prev
                    && cur >= next
                    && cur > 1e-6
                    && let Some(slot) = peaks.get_mut(peak_count)
                {
                    *slot = k + 1;
                    peak_count += 1;
                }
            }
            if mag_b[STFT_HALF] >= mag_b[STFT_HALF - 1]
                && mag_b[STFT_HALF] > 1e-6
                && let Some(slot) = peaks.get_mut(peak_count)
            {
                *slot = STFT_HALF;
                peak_count += 1;
            }

            let mut new_synth = [0.0f32; STFT_BINS];
            let Some(prev_ana_ch) = self.prev_ana_phase.get_mut(ch) else {
                continue;
            };
            let Some(synth_ch) = self.synth_phase.get_mut(ch) else {
                continue;
            };
            if !self.started || peak_count == 0 {
                new_synth.copy_from_slice(&ph_b);
            } else {
                let mut peak_rot = [0.0f32; STFT_BINS];
                for (pi, &pk_bin) in peaks.iter().take(peak_count).enumerate() {
                    let ph = ph_b.get(pk_bin).copied().unwrap_or(0.0);
                    let prev_ph = prev_ana_ch.get(pk_bin).copied().unwrap_or(0.0);
                    let syn = synth_ch.get(pk_bin).copied().unwrap_or(0.0);
                    let omega = TAU * pk_bin as f32 * STFT_HOP as f32 / STFT_N as f32;
                    let expected = omega * phase_scale;
                    let dev = princarg(ph - prev_ph - expected);
                    let true_inc = (expected + dev) / phase_scale.max(0.05);
                    let next_syn = princarg(syn + true_inc);
                    if let Some(dst) = new_synth.get_mut(pk_bin) {
                        *dst = next_syn;
                    }
                    if let Some(rot_slot) = peak_rot.get_mut(pi) {
                        *rot_slot = next_syn - ph;
                    }
                }
                // Lock every bin (including both left & right skirts) to its nearest peak.
                let mut pi = 0usize;
                for (k, (&ph, dst)) in ph_b.iter().zip(&mut new_synth).enumerate() {
                    while pi + 1 < peak_count {
                        let cur_pk = peaks.get(pi).copied().unwrap_or(0);
                        let nxt_pk = peaks.get(pi + 1).copied().unwrap_or(cur_pk);
                        if k.abs_diff(nxt_pk) < k.abs_diff(cur_pk) {
                            pi += 1;
                        } else {
                            break;
                        }
                    }
                    let pk_bin = peaks.get(pi).copied().unwrap_or(0);
                    if k != pk_bin {
                        let rot = peak_rot.get(pi).copied().unwrap_or(0.0);
                        *dst = princarg(ph + rot);
                    }
                }
            }
            *prev_ana_ch = ph_b;
            *synth_ch = new_synth;

            // Cepstral formant preservation & independent formant shifting.
            if apply_formant {
                let mut re_a = [0.0f32; STFT_N];
                let mut im_a = [0.0f32; STFT_N];
                for ((dst, src), &w) in re_a.iter_mut().zip(&frame_a).zip(hann) {
                    *dst = src.get(ch).copied().unwrap_or(0.0) * w;
                }
                fft_512(&mut re_a, &mut im_a, false);
                let mut mag_a = [0.0f32; STFT_BINS];
                for ((m, &r), &i_v) in mag_a.iter_mut().zip(&re_a).zip(&im_a) {
                    *m = r.hypot(i_v);
                }
                let mut env_a = [0.0f32; STFT_BINS];
                let mut env_b = [0.0f32; STFT_BINS];
                cepstral_envelope_512(&mag_a, lifter, &mut env_a);
                cepstral_envelope_512(&mag_b, lifter, &mut env_b);
                for (k, (m_b, &e_b)) in mag_b.iter_mut().zip(&env_b).enumerate() {
                    let src_bin = if self.spec.keep_formants {
                        (k as f32 / formant_ratio).clamp(0.0, STFT_HALF as f32)
                    } else {
                        (k as f32 / (formant_ratio * pitch_ratio as f32))
                            .clamp(0.0, STFT_HALF as f32)
                    };
                    let lo = (src_bin.floor() as usize).min(STFT_HALF);
                    let hi = (lo + 1).min(STFT_HALF);
                    let frac = src_bin - lo as f32;
                    let ea_lo = env_a.get(lo).copied().unwrap_or(0.0);
                    let ea_hi = env_a.get(hi).copied().unwrap_or(ea_lo);
                    let target_log = ea_lo + (ea_hi - ea_lo) * frac;
                    // Acoustic vocal-tract spectral tilt for explicit formant shifts (0 when unshifted).
                    let norm_f = (k as f32 / (STFT_HALF as f32 * 0.25)).min(1.0) - 0.5;
                    let tract_tilt = self.spec.formant_shift.clamp(-2.0, 2.0) * 1.4 * norm_f;
                    let corr = (target_log - e_b + tract_tilt).clamp(-3.2, 3.2).exp();
                    *m_b *= corr;
                }
            }

            // Reconstruct Hermitian-symmetric complex spectrum & IFFT.
            for (k, (&m, &ph)) in mag_b.iter().zip(&new_synth).enumerate() {
                let (s, c) = ph.sin_cos();
                let (rv, iv) = (m * c, m * s);
                if let (Some(rk), Some(ik)) = (re.get_mut(k), im.get_mut(k)) {
                    *rk = rv;
                    *ik = iv;
                }
                if k > 0
                    && k < STFT_HALF
                    && let (Some(rm), Some(im_m)) = (re.get_mut(STFT_N - k), im.get_mut(STFT_N - k))
                {
                    *rm = rv;
                    *im_m = -iv;
                }
            }
            im[0] = 0.0;
            if let Some(nyq_im) = im.get_mut(STFT_HALF) {
                *nyq_im = 0.0;
            }
            fft_512(&mut re, &mut im, true);

            // Overlap-add into circular output buffer.
            for (i, (&r_val, &w)) in re.iter().zip(hann).enumerate() {
                let idx = (self.ola_read + i) & (STFT_N - 1);
                if let Some(slot) = self.ola.get_mut(idx).and_then(|f| f.get_mut(ch)) {
                    *slot += r_val * w * cola_norm;
                }
            }
        }

        self.started = true;
        self.read_pos += ana_hop;
        self.ready += STFT_HOP;
        miss
    }

    fn render(&mut self, ctx: &mut ModeRenderCtx<'_>, out: &mut [[f32; 2]]) -> (u32, usize, bool) {
        if self.done {
            out.fill([0.0; 2]);
            return (0, 0, true);
        }
        if !self.started {
            self.read_pos = ctx.region.start as f64;
        }
        let mut miss = 0u32;
        let mut written = 0usize;
        let end = ctx.region.end as f64;

        for (i, frame) in out.iter_mut().enumerate() {
            if self.ready == 0 {
                if self.read_pos >= end {
                    if !self.tail_drained && self.started {
                        self.tail_drained = true;
                        // Drain the final overlap-added STFT hop tail (128 samples).
                        self.ready = STFT_HOP;
                    } else {
                        self.done = true;
                        break;
                    }
                } else {
                    let step = (ctx.step + ctx.step_inc * i as f64).max(0.05);
                    miss += self.synthesize_hop(ctx, step);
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

// ---------------------------------------------------------------------------
// 3. Time Machine 2 (Transient-Preserving WSOLA) & Time Machine 1 (Classic OLA)
// ---------------------------------------------------------------------------

struct TimeMachine2State {
    spec: TimeMachine2Spec,
    cursor: f64,
    grain_pos: [f64; 2],
    grain_phase: f64,
    transient_lock_left: u32,
    transient_cooldown: u32,
    transient_pos: f64,
    fast_energy: f32,
    bg_energy: f32,
    init: bool,
    done: bool,
}

impl TimeMachine2State {
    fn new(spec: TimeMachine2Spec) -> Self {
        Self {
            spec,
            cursor: 0.0,
            grain_pos: [0.0; 2],
            grain_phase: 0.0,
            transient_lock_left: 0,
            transient_cooldown: 0,
            transient_pos: 0.0,
            fast_energy: 0.0,
            bg_energy: 0.05,
            init: false,
            done: false,
        }
    }

    fn best_wsola_offset(
        &self,
        ctx: &mut ModeRenderCtx<'_>,
        ref_pos: f64,
        cand_center: f64,
        step: f64,
    ) -> f64 {
        let scale = ((self.spec.out_rate.max(1) + 24_000) / 48_000).clamp(1, WSOLA_MAX_SCALE as u32)
            as usize;
        let (corr, search) = (WSOLA_CORR * scale, WSOLA_SEARCH * scale);
        let mut ref_buf = [[0.0f32; 2]; WSOLA_CORR * WSOLA_MAX_SCALE];
        let mut cand_buf = [[0.0f32; 2]; (WSOLA_CORR + 2 * WSOLA_SEARCH) * WSOLA_MAX_SCALE];
        let (Some(ref_slice), Some(cand_slice)) = (
            ref_buf.get_mut(..corr),
            cand_buf.get_mut(..corr + 2 * search),
        ) else {
            return cand_center;
        };
        let _ = read_source_at(ctx, ref_pos, step, ref_slice);
        let _ = read_source_at(ctx, cand_center - search as f64 * step, step, cand_slice);
        let mut ref_energy = 0.0f32;
        for rf in ref_slice.iter() {
            let a = 0.5 * (rf[0] + rf[1]);
            ref_energy += a * a;
        }
        if ref_energy <= 1e-12 {
            return cand_center;
        }
        let mut best_off = 0i32;
        let mut best_corr = -2.0f32;
        let mut any_energy = false;
        for (shift, cand_win) in cand_slice.windows(corr).enumerate() {
            let (mut dot, mut cand_energy) = (0.0f32, 0.0f32);
            for (rf, cf) in ref_slice.iter().zip(cand_win) {
                let a = 0.5 * (rf[0] + rf[1]);
                let b = 0.5 * (cf[0] + cf[1]);
                dot += a * b;
                cand_energy += b * b;
            }
            if cand_energy <= 1e-12 {
                continue;
            }
            any_energy = true;
            let score = dot / (ref_energy * cand_energy).sqrt();
            let off = shift as i32 - search as i32;
            if score > best_corr || (score == best_corr && off.abs() < best_off.abs()) {
                best_corr = score;
                best_off = off;
            }
        }
        if !any_energy {
            best_off = 0;
        }
        cand_center + f64::from(best_off) * step
    }

    fn render(&mut self, ctx: &mut ModeRenderCtx<'_>, out: &mut [[f32; 2]]) -> (u32, usize, bool) {
        if self.done {
            out.fill([0.0; 2]);
            return (0, 0, true);
        }
        if !self.init {
            let start = ctx.region.start as f64;
            self.cursor = start;
            self.grain_pos = [start, start];
            self.init = true;
        }
        let eff_speed = (self.spec.speed * ctx.speed).clamp(0.05, 8.0);
        let grain_len = (f64::from(self.spec.grain_ms.clamp(8.0, 160.0))
            * 0.001
            * f64::from(self.spec.out_rate))
        .clamp(256.0, 8192.0);
        let half_grain = grain_len * 0.5;
        let lock_len = ((f64::from(self.spec.out_rate) * 0.016).round() as u32).max(64);
        let fast_decay = (-1.0 / (0.0012 * f64::from(self.spec.out_rate))).exp() as f32;
        let fast_rise = 1.0 - fast_decay;
        let bg_decay = (-1.0 / (0.030 * f64::from(self.spec.out_rate))).exp() as f32;
        let bg_rise = 1.0 - bg_decay;
        let end = ctx.region.end as f64;
        let mut miss = 0u32;
        let mut written = 0usize;

        for (i, frame) in out.iter_mut().enumerate() {
            if self.cursor >= end {
                self.done = true;
                break;
            }
            let step = (ctx.step + ctx.step_inc * i as f64).max(0.05);
            if self.transient_cooldown > 0 {
                self.transient_cooldown -= 1;
            }

            if self.transient_lock_left > 0 {
                let mut one = [[0.0f32; 2]; 1];
                miss += read_source_bandlimited(ctx, self.transient_pos, step, &mut one);
                *frame = one[0];
                self.transient_pos += step;
                if eff_speed < 0.99 {
                    // During time-stretch slowdown, advance cursor past the transient so it never double-triggers.
                    self.cursor = self.cursor.max(self.transient_pos);
                } else {
                    self.cursor += eff_speed * ctx.rate_ratio;
                }
                self.grain_pos = [self.cursor, self.cursor];
                self.transient_lock_left -= 1;
                written += 1;
                continue;
            }

            if self.grain_pos[0] >= end {
                self.grain_pos[0] = self.cursor;
            }
            if self.grain_pos[1] >= end {
                self.grain_pos[1] = self.cursor;
            }
            let mut s0 = [[0.0f32; 2]; 1];
            let mut s1 = [[0.0f32; 2]; 1];
            miss += read_source_bandlimited(ctx, self.grain_pos[0], step, &mut s0);
            miss += read_source_bandlimited(ctx, self.grain_pos[1], step, &mut s1);

            // Transient detection via fast (1.2 ms) vs slow (30 ms) RMS envelope ratio:
            // steady sine/harmonic tones keep `fast / slow ~ 1.0` (never false-trigger),
            // while percussive attacks spike > 8x and lock cleanly at unity rate.
            if self.spec.transient_copy {
                let e0 = s0[0][0] * s0[0][0] + s0[0][1] * s0[0][1];
                let e1 = s1[0][0] * s1[0][0] + s1[0][1] * s1[0][1];
                let (inst_e, lead_pos, lead_sample) = if e0 >= e1 {
                    (e0, self.grain_pos[0], s0[0])
                } else {
                    (e1, self.grain_pos[1], s1[0])
                };
                self.fast_energy = self.fast_energy * fast_decay + inst_e * fast_rise;
                if self.transient_cooldown == 0
                    && inst_e > 0.08
                    && self.fast_energy > self.bg_energy * 8.0
                {
                    self.transient_lock_left = lock_len;
                    self.transient_cooldown = (grain_len as u32).max(lock_len * 2);
                    self.transient_pos = lead_pos + step;
                    if eff_speed < 0.99 {
                        self.cursor = self.cursor.max(self.transient_pos);
                    } else {
                        self.cursor += eff_speed * ctx.rate_ratio;
                    }
                    self.grain_pos = [self.cursor, self.cursor];
                    self.grain_phase = 0.0;
                    *frame = lead_sample;
                    written += 1;
                    continue;
                }
                self.bg_energy = self.bg_energy * bg_decay + inst_e * bg_rise;
            }

            let p0 = self.grain_phase / grain_len;
            let w0 = 0.5 - 0.5 * (TAU * p0 as f32).cos();
            let w1 = 1.0 - w0;
            *frame = [s0[0][0] * w0 + s1[0][0] * w1, s0[0][1] * w0 + s1[0][1] * w1];

            self.grain_pos[0] += step;
            self.grain_pos[1] += step;
            self.cursor += eff_speed * ctx.rate_ratio;
            let prev_phase = self.grain_phase;
            self.grain_phase += 1.0;

            if self.grain_phase >= grain_len {
                self.grain_phase %= grain_len;
                self.grain_pos[0] =
                    self.best_wsola_offset(ctx, self.grain_pos[1], self.cursor, step);
            } else if prev_phase < half_grain && self.grain_phase >= half_grain {
                self.grain_pos[1] =
                    self.best_wsola_offset(ctx, self.grain_pos[0], self.cursor, step);
            }
            written += 1;
        }
        (miss, written, self.done)
    }
}

struct TimeMachine1State {
    spec: TimeMachine1Spec,
    cursor: f64,
    grain_pos: [f64; 2],
    grain_phase: f64,
    init: bool,
    done: bool,
}

impl TimeMachine1State {
    fn new(spec: TimeMachine1Spec) -> Self {
        Self {
            spec,
            cursor: 0.0,
            grain_pos: [0.0; 2],
            grain_phase: 0.0,
            init: false,
            done: false,
        }
    }

    fn render(&mut self, ctx: &mut ModeRenderCtx<'_>, out: &mut [[f32; 2]]) -> (u32, usize, bool) {
        if self.done {
            out.fill([0.0; 2]);
            return (0, 0, true);
        }
        if !self.init {
            let start = ctx.region.start as f64;
            self.cursor = start;
            self.grain_pos = [start, start];
            self.init = true;
        }
        let eff_speed = (self.spec.speed * ctx.speed).clamp(0.05, 8.0);
        let grain_len = (f64::from(self.spec.grain_ms.clamp(4.0, 200.0))
            * 0.001
            * f64::from(self.spec.out_rate))
        .clamp(128.0, 8192.0);
        let half_grain = grain_len * 0.5;
        let smooth = self.spec.smooth.clamp(0.0, 1.0);
        let end = ctx.region.end as f64;
        let mut miss = 0u32;
        let mut written = 0usize;

        for (i, frame) in out.iter_mut().enumerate() {
            if self.cursor >= end {
                self.done = true;
                break;
            }
            let step = (ctx.step + ctx.step_inc * i as f64).max(0.05);
            if self.grain_pos[0] >= end {
                self.grain_pos[0] = self.cursor;
            }
            if self.grain_pos[1] >= end {
                self.grain_pos[1] = self.cursor;
            }
            let mut s0 = [[0.0f32; 2]; 1];
            let mut s1 = [[0.0f32; 2]; 1];
            miss += read_source_bandlimited(ctx, self.grain_pos[0], step, &mut s0);
            miss += read_source_bandlimited(ctx, self.grain_pos[1], step, &mut s1);

            let p0 = (self.grain_phase / grain_len) as f32;
            let tri = 1.0 - (2.0 * p0 - 1.0).abs();
            let hann = 0.5 - 0.5 * (TAU * p0).cos();
            let w0 = tri + (hann - tri) * smooth;
            let w1 = 1.0 - w0;
            *frame = [s0[0][0] * w0 + s1[0][0] * w1, s0[0][1] * w0 + s1[0][1] * w1];

            self.grain_pos[0] += step;
            self.grain_pos[1] += step;
            self.cursor += eff_speed * ctx.rate_ratio;
            let prev_phase = self.grain_phase;
            self.grain_phase += 1.0;

            if self.grain_phase >= grain_len {
                self.grain_phase %= grain_len;
                self.grain_pos[0] = snap_rising_zero(ctx, self.cursor);
            } else if prev_phase < half_grain && self.grain_phase >= half_grain {
                self.grain_pos[1] = snap_rising_zero(ctx, self.cursor);
            }
            written += 1;
        }
        (miss, written, self.done)
    }
}

// ---------------------------------------------------------------------------
// 4. Tone Machine (Pitch-Locked Harmonic Formant Voicing + DC Filter)
// ---------------------------------------------------------------------------

struct ToneMachineState {
    spec: ToneMachineSpec,
    cursor: f64,
    grain_pos: [f64; 2],
    grain_phase: f64,
    svf_ic1: [[f32; 3]; 2],
    svf_ic2: [[f32; 3]; 2],
    dc_x1: [f32; 2],
    dc_y1: [f32; 2],
    init: bool,
    done: bool,
}

impl ToneMachineState {
    fn new(spec: ToneMachineSpec) -> Self {
        Self {
            spec,
            cursor: 0.0,
            grain_pos: [0.0; 2],
            grain_phase: 0.0,
            svf_ic1: [[0.0; 3]; 2],
            svf_ic2: [[0.0; 3]; 2],
            dc_x1: [0.0; 2],
            dc_y1: [0.0; 2],
            init: false,
            done: false,
        }
    }

    fn render(&mut self, ctx: &mut ModeRenderCtx<'_>, out: &mut [[f32; 2]]) -> (u32, usize, bool) {
        if self.done {
            out.fill([0.0; 2]);
            return (0, 0, true);
        }
        if !self.init {
            let start = ctx.region.start as f64;
            self.cursor = start;
            self.grain_pos = [start, start];
            self.init = true;
        }
        let eff_speed = (self.spec.speed * ctx.speed).clamp(0.05, 8.0);
        let sr = f64::from(self.spec.out_rate);
        let base_period = (sr / 110.0) / ctx.step.max(0.25);
        let grain_len = (base_period * (1.5 + 2.5 * f64::from(self.spec.smooth.clamp(0.0, 1.0))))
            .clamp(128.0, 2048.0);
        let half_grain = grain_len * 0.5;
        if self.grain_phase >= grain_len {
            self.grain_phase %= grain_len;
            self.grain_pos[0] = self.cursor;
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
        let end = ctx.region.end as f64;
        let mut miss = 0u32;
        let mut written = 0usize;

        for (i, frame) in out.iter_mut().enumerate() {
            if self.cursor >= end {
                self.done = true;
                break;
            }
            let step = (ctx.step + ctx.step_inc * i as f64).max(0.05);
            let stride =
                (grain_stride * (step / ctx.rate_ratio.max(0.05)).powf(0.15)).clamp(0.05, 8.0);
            if self.grain_pos[0] >= end {
                self.grain_pos[0] = self.cursor;
            }
            if self.grain_pos[1] >= end {
                self.grain_pos[1] = self.cursor;
            }
            let mut s0 = [[0.0f32; 2]; 1];
            let mut s1 = [[0.0f32; 2]; 1];
            miss += read_source_bandlimited(ctx, self.grain_pos[0], stride, &mut s0);
            miss += read_source_bandlimited(ctx, self.grain_pos[1], stride, &mut s1);

            let p = (self.grain_phase / grain_len) as f32;
            let w0 = 0.5 - 0.5 * (TAU * p).cos();
            let w1 = 1.0 - w0;
            let mut y = [s0[0][0] * w0 + s1[0][0] * w1, s0[0][1] * w0 + s1[0][1] * w1];

            for ((((y_ch, ic1), ic2), dc_x), dc_y) in y
                .iter_mut()
                .zip(&mut self.svf_ic1)
                .zip(&mut self.svf_ic2)
                .zip(&mut self.dc_x1)
                .zip(&mut self.dc_y1)
            {
                let mut v = *y_ch;
                for ((&(g, k, a), c1), c2) in g_k_a.iter().zip(ic1.iter_mut()).zip(ic2.iter_mut()) {
                    v = svf_peak_step(v, g, k, a, c1, c2);
                }
                if self.spec.dc_filter {
                    let hp = v - *dc_x + dc_r * *dc_y;
                    *dc_x = v;
                    *dc_y = flush32(hp);
                    v = hp;
                }
                *y_ch = v;
            }
            *frame = y;

            self.grain_pos[0] += stride;
            self.grain_pos[1] += stride;
            self.cursor += eff_speed * ctx.rate_ratio;
            let prev_phase = self.grain_phase;
            self.grain_phase += 1.0;

            if self.grain_phase >= grain_len {
                self.grain_phase %= grain_len;
                self.grain_pos[0] = snap_rising_zero(ctx, self.cursor);
            } else if prev_phase < half_grain && self.grain_phase >= half_grain {
                self.grain_pos[1] = snap_rising_zero(ctx, self.cursor);
            }
            written += 1;
        }
        (miss, written, self.done)
    }
}

// ---------------------------------------------------------------------------
// 5. Vintage S1200 & MP60 (Variable-Clock 12-bit DAC + 4-Pole Resonant LP)
// ---------------------------------------------------------------------------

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
    fn new(spec: VintageDacSpec) -> Self {
        Self {
            spec,
            pos: 0.0,
            dac_phase: 1.0,
            hold: [0.0; 2],
            stages: [[0.0; 4]; 2],
            init: false,
            done: false,
        }
    }

    fn filter_cutoff_and_res(&self) -> Option<(f32, f32)> {
        match self.spec.model {
            VintageModel::S1200 => match self.spec.filter_mode {
                1 => None, // Bypass: raw 26.04 kHz DAC imaging
                2 => Some((2_400.0, 1.35)),
                3 => Some((4_600.0, 1.25)),
                4 => Some((7_500.0, 1.15)),
                _ => Some((11_000.0, 1.05)),
            },
            VintageModel::Mp60 => Some((16_000.0, 0.35)),
        }
    }

    fn render(&mut self, ctx: &mut ModeRenderCtx<'_>, out: &mut [[f32; 2]]) -> (u32, usize, bool) {
        if self.done {
            out.fill([0.0; 2]);
            return (0, 0, true);
        }
        if !self.init {
            self.pos = ctx.region.start as f64;
            self.init = true;
        }
        let out_rate = f64::from(self.spec.out_rate);
        let levels = 2048.0f32; // Signed 12-bit DAC (-2048..2047)
        let filter = self.filter_cutoff_and_res().map(|(fc, res)| {
            let w = (PI * fc.clamp(200.0, self.spec.out_rate as f32 * 0.44)
                / self.spec.out_rate as f32)
                .tan();
            let g = w / (1.0 + w);
            (g, res)
        });
        let end = ctx.region.end as f64;
        let mut miss = 0u32;
        let mut written = 0usize;

        for (i, frame) in out.iter_mut().enumerate() {
            if self.pos >= end {
                self.done = true;
                break;
            }
            let step = (ctx.step + ctx.step_inc * i as f64).max(0.05);
            let pitch_ratio = (step / ctx.rate_ratio.max(0.05)).clamp(0.25, 2.0);
            // Variable-clock DAC: S1200 shifts its 26.04 kHz clock directly with pitch!
            let dac_hz = match self.spec.model {
                VintageModel::S1200 => (26_040.0 * pitch_ratio).clamp(4_000.0, 52_080.0),
                VintageModel::Mp60 => 40_000.0,
            };
            let dac_inc = (dac_hz / out_rate).clamp(0.05, 1.0);

            self.dac_phase += dac_inc;
            if self.dac_phase >= 1.0 {
                self.dac_phase -= self.dac_phase.floor();
                let mut one = [[0.0f32; 2]; 1];
                miss += read_source_at(ctx, self.pos, step, &mut one);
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
                    let fb = res * fast_tanh_f32(st[3]);
                    let mut x = fast_tanh_f32(*s_ch - fb);
                    for pole in st.iter_mut() {
                        let y = *pole + g * (x - *pole);
                        *pole = flush32(y);
                        x = y;
                    }
                    *s_ch = x;
                }
            }

            *frame = s;
            self.pos += step;
            written += 1;
        }
        (miss, written, self.done)
    }
}

// ---------------------------------------------------------------------------
// Unified SourceModeEngine wrapper
// ---------------------------------------------------------------------------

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

/// Stateful, zero-RT-allocation sampler source-mode DSP engine.
///
/// Pre-allocated once per [`crate::Voice`] inside [`crate::Voice::allocate`]
/// and reconfigured in place via [`Self::configure`] / [`Self::deactivate`] on
/// the audio thread without any heap allocation or deallocation.
pub struct SourceModeEngine {
    inner: ModeInner,
}

impl SourceModeEngine {
    /// Allocates an inactive reusable engine slot once at voice allocation time.
    #[must_use]
    pub fn allocate() -> Box<Self> {
        init_tables();
        Box::new(Self {
            inner: ModeInner::None,
        })
    }

    /// Constructs a standalone engine for tests or offline use.
    #[must_use]
    pub fn new(spec: SourceModeSpec) -> Self {
        init_tables();
        let mut eng = Self {
            inner: ModeInner::None,
        };
        eng.configure(Some(&spec));
        eng
    }

    /// Returns `true` if a specialized source mode is active on this voice.
    #[must_use]
    pub const fn is_active(&self) -> bool {
        !matches!(self.inner, ModeInner::None)
    }
    /// Deactivates any active mode in place with zero deallocation.
    pub fn deactivate(&mut self) {
        self.inner = ModeInner::None;
    }
    /// Reconfigures this pre-allocated engine in place with zero heap allocation
    /// or deallocation on the audio thread.
    pub fn configure(&mut self, spec: Option<&SourceModeSpec>) {
        match spec {
            None => self.inner = ModeInner::None,
            Some(SourceModeSpec::BeatMachine(s)) => self.configure_beat_machine(s),
            Some(SourceModeSpec::TimeMachine1(s)) => {
                self.inner = ModeInner::TimeMachine1(TimeMachine1State::new(*s));
            }
            Some(SourceModeSpec::TimeMachine2(s)) => {
                self.inner = ModeInner::TimeMachine2(TimeMachine2State::new(*s));
            }
            Some(SourceModeSpec::TimeMachinePro(s)) => {
                if let ModeInner::TimeMachinePro(st) = &mut self.inner {
                    st.reset_in_place(*s);
                } else {
                    self.inner = ModeInner::TimeMachinePro(TimeMachineProState::new(*s));
                }
            }
            Some(SourceModeSpec::ToneMachine(s)) => {
                self.inner = ModeInner::ToneMachine(ToneMachineState::new(*s));
            }
            Some(SourceModeSpec::Vintage(s)) => {
                self.inner = ModeInner::Vintage(VintageSamplerState::new(*s));
            }
        }
    }

    /// Configures Beat Machine in place from a borrowed [`BeatMachineSpec`] with zero allocation.
    pub fn configure_beat_machine(&mut self, spec: &BeatMachineSpec) {
        if let ModeInner::BeatMachine(st) = &mut self.inner {
            st.reset_in_place(spec);
        } else {
            self.inner = ModeInner::BeatMachine(BeatMachineState::new(*spec));
        }
    }

    /// Updates live Beat Machine parameters in place without resetting playback cursor/phase.
    pub fn update_beat_machine(&mut self, spec: &BeatMachineSpec) {
        if let ModeInner::BeatMachine(st) = &mut self.inner {
            st.spec.tempo_bpm = spec.tempo_bpm.clamp(20.0, 300.0);
            st.spec.attack_ms = spec.attack_ms;
            st.spec.release_ms = spec.release_ms;
        } else {
            self.configure_beat_machine(spec);
        }
    }

    /// Updates live parameters in place without resetting playback cursor/phase
    /// if the engine is already running the same mode; otherwise reconfigures.
    pub fn update_params(&mut self, spec: Option<&SourceModeSpec>) {
        match (spec, &mut self.inner) {
            (Some(SourceModeSpec::BeatMachine(s)), ModeInner::BeatMachine(st)) => {
                st.spec.tempo_bpm = s.tempo_bpm.clamp(20.0, 300.0);
                st.spec.attack_ms = s.attack_ms;
                st.spec.release_ms = s.release_ms;
            }
            (Some(SourceModeSpec::TimeMachine1(s)), ModeInner::TimeMachine1(st)) => {
                st.spec = *s;
            }
            (Some(SourceModeSpec::TimeMachine2(s)), ModeInner::TimeMachine2(st)) => {
                st.spec = *s;
            }
            (Some(SourceModeSpec::TimeMachinePro(s)), ModeInner::TimeMachinePro(st)) => {
                st.spec = *s;
            }
            (Some(SourceModeSpec::ToneMachine(s)), ModeInner::ToneMachine(st)) => {
                st.spec = *s;
            }
            (Some(SourceModeSpec::Vintage(s)), ModeInner::Vintage(st)) => {
                st.spec = *s;
            }
            _ => self.configure(spec),
        }
    }

    /// Normalized grain/window phase (`0.0..1.0`) for legato handoff across voices.
    #[must_use]
    pub fn grain_phase(&self) -> f64 {
        match &self.inner {
            ModeInner::TimeMachine1(st) => {
                let len = (f64::from(st.spec.grain_ms.clamp(4.0, 200.0))
                    * 0.001
                    * f64::from(st.spec.out_rate))
                .clamp(128.0, 8192.0);
                (st.grain_phase / len).rem_euclid(1.0)
            }
            ModeInner::TimeMachine2(st) => {
                let len = (f64::from(st.spec.grain_ms.clamp(8.0, 160.0))
                    * 0.001
                    * f64::from(st.spec.out_rate))
                .clamp(256.0, 8192.0);
                (st.grain_phase / len).rem_euclid(1.0)
            }
            ModeInner::ToneMachine(st) => (st.grain_phase / 512.0).rem_euclid(1.0),
            ModeInner::TimeMachinePro(st) => (st.ola_read as f64 / STFT_N as f64).rem_euclid(1.0),
            _ => 0.0,
        }
    }

    /// Seeds normalized grain/window phase (`0.0..1.0`) for legato handoff.
    pub fn set_grain_phase(&mut self, phase: f64) {
        let p = phase.rem_euclid(1.0);
        match &mut self.inner {
            ModeInner::TimeMachine1(st) => {
                let len = (f64::from(st.spec.grain_ms.clamp(4.0, 200.0))
                    * 0.001
                    * f64::from(st.spec.out_rate))
                .clamp(128.0, 8192.0);
                st.grain_phase = p * len;
            }
            ModeInner::TimeMachine2(st) => {
                let len = (f64::from(st.spec.grain_ms.clamp(8.0, 160.0))
                    * 0.001
                    * f64::from(st.spec.out_rate))
                .clamp(256.0, 8192.0);
                st.grain_phase = p * len;
            }
            ModeInner::ToneMachine(st) => {
                st.grain_phase = p * 512.0;
            }
            _ => {}
        }
    }

    /// Updates host tempo (BPM) live for Beat Machine slice grid spacing.
    pub fn set_tempo_bpm(&mut self, bpm: f64) {
        if let ModeInner::BeatMachine(st) = &mut self.inner {
            st.spec.tempo_bpm = bpm.clamp(20.0, 300.0);
        }
    }

    /// Updates playback speed ratio live for Time Machine / Tone Machine modes.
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

    /// Renders `out.len()` stereo frames using the configured sampler source mode.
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
            ModeInner::TimeMachinePro(st) => st.render(ctx, out),
            ModeInner::ToneMachine(st) => st.render(ctx, out),
            ModeInner::Vintage(st) => st.render(ctx, out),
        }
    }
}
