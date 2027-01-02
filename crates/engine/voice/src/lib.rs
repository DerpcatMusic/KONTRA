//! One sampler voice: cursor, interpolation, envelope, gain (02-ENGINE.md §5).
//!
//! A voice never waits for storage. It reads through `kontra-stream`; frames
//! not in memory are silence and counted, and the cursor keeps moving, so a
//! note is never late and never drifts (rule 4).

mod align;
mod envelope;
mod fade;
mod granular;
mod mod_waves;
mod oscillator;
mod physical;
mod resample;
mod source_modes;
mod synth_cores;
mod wavetable;
mod window;
mod zone;

use crossbeam_queue::ArrayQueue;
use fade::Fade;
use kontra_stream::{Mix, Sample, StreamClient};
use std::sync::LazyLock;
use window::{
    Ramp, WindowBuf, fill_window, interpolate_window, simple_forward_pos, window_frames,
    window_span_with_bank,
};

pub use envelope::{Ahdsr, Envelope};
pub use fade::{FadeCurve, FadeTarget};
pub use granular::{GrainEnvelope, Granular, GranularMode, GranularSpec, MAX_GRAINS};
pub use oscillator::{OSC_PERIOD, OscWave, Oscillator};
pub use source_modes::{
    BeatMachineSpec, BeatSlice, MAX_BEAT_SLICES, ModeRenderCtx, SourceModeEngine, SourceModeSpec,
    TimeMachine1Spec, TimeMachine2Spec, TimeMachineProSpec, ToneMachineSpec, VintageDacSpec,
    VintageModel,
};
pub use synth_cores::{SynthCore, SynthKind, SynthWorkBuf};
pub use wavetable::{
    CYCLE, Inharmonic, LEVELS, ModOsc, ModOscKind, Osc, PERIOD, Quality, Read, SIZE, Shape, Shaper,
    Side, TOP, Table, Unit, Warp, shape, warp,
};
pub use window::SampleInterpolation;
pub use zone::{Loop, Loops, Region};

const RETIRED_RING_CAPACITY: usize = 4096;
enum RetiredPayload {
    Region(Region),
    TableArcs(
        std::sync::Arc<[i16]>,
        std::sync::Arc<[(u32, u32)]>,
        Option<std::sync::Arc<[i16]>>,
    ),
}
static RETIRED_PAYLOADS: LazyLock<ArrayQueue<RetiredPayload>> =
    LazyLock::new(|| ArrayQueue::new(RETIRED_RING_CAPACITY));

#[inline]
fn is_last<T: ?Sized>(arc: &std::sync::Arc<T>) -> bool {
    std::sync::Arc::strong_count(arc) <= 1
}
#[inline]
fn table_would_drop(t: &Table) -> bool {
    is_last(&t.data) || is_last(&t.spans) || t.quad.as_ref().is_some_and(is_last)
}
#[inline]
fn region_would_drop(r: &Region) -> bool {
    is_last(&r.sample)
        || r.loops.as_ref().is_some_and(is_last)
        || r.mix.as_ref().is_some_and(is_last)
        || r.table
            .as_ref()
            .is_some_and(|t| is_last(t) || table_would_drop(t))
}
#[inline]
fn retire_region(region: Region) {
    if region_would_drop(&region) {
        drop(RETIRED_PAYLOADS.push(RetiredPayload::Region(region)));
    }
}
#[inline]
fn retire_table(table: Table) {
    if table_would_drop(&table) {
        drop(RETIRED_PAYLOADS.push(RetiredPayload::TableArcs(
            table.data,
            table.spans,
            table.quad,
        )));
    }
}
/// Drains and drops retired voice [`Region`] / [`Table`] handles off the audio thread.
pub fn drain_retired() -> usize {
    let mut n = 0usize;
    while let Some(item) = RETIRED_PAYLOADS.pop() {
        match item {
            RetiredPayload::Region(region) => drop(region),
            RetiredPayload::TableArcs(data, spans, quad) => drop((data, spans, quad)),
        }
        n += 1;
    }
    n
}
/// Number of retired voice handles currently queued for off-thread reclamation.
#[must_use]
pub fn retired_len() -> usize {
    RETIRED_PAYLOADS.len()
}

pub type HookState = ([f64; 6], [f32; 20], [u64; 3]);
pub struct HookCtx<'a> {
    pub region: &'a Region,
    pub client: &'a StreamClient,
    pub mix: Option<&'a Mix>,
    pub decoded: &'a mut kontra_stream::Decoded,
    pub win: &'a mut [[f32; 2]],
    pub speed: f64,
    pub rate_ratio: f64,
}
pub type SourceHookFn =
    fn(&mut HookState, HookCtx<'_>, f64, f64, &mut [[f32; 2]]) -> (u32, usize, bool);

/// Reads a stereo frame from `win` at `x` using Sinc (`hq_step`) or 4-point Hermite.
#[must_use]
pub fn resample_frame(win: &[[f32; 2]], x: f64, hq_step: Option<f64>) -> [f32; 2] {
    hq_step
        .and_then(resample::SincBank::of)
        .and_then(|bank| bank.read_at(win, x))
        .unwrap_or_else(|| granular::read_at(win, x, None))
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum RenderMode {
    #[default]
    Live,
    Offline,
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum PreAmpGain {
    Const([f32; 2]),
    PerFrame,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VoiceStage {
    PreAmp,
    PostAmp,
}

const SCRATCH: usize = 512;
const AHEAD: usize = 1024;
const CULL: f32 = 1e-7;
const PREROLL: usize = 2048;
pub const MAX_STEP: f64 = 64.0;
pub const LOOKAHEAD: f64 = 8192.0;
const GAIN_SMOOTH_MS: f32 = 1.0;
const MISSING_DECLICK_MS: f32 = 3.0;
const DEFAULT_RATE: u32 = 48_000;
const MAX_SPEED: f64 = 8.0;
const GRAIN: u64 = 2048;
const TAIL_SILENCE: f32 = 1e-6;
const TAIL_FRAMES: u32 = 512;

#[inline]
const fn stretch_grain_len(rate: u32) -> u64 {
    let mult = (rate + DEFAULT_RATE / 2) / DEFAULT_RATE;
    GRAIN * if mult > 1 { mult as u64 } else { 1 }
}
fn missing_declick_frames(rate: u32) -> u16 {
    (MISSING_DECLICK_MS * rate.max(1) as f32 / 1000.0)
        .round()
        .clamp(16.0, f32::from(u16::MAX)) as u16
}
fn gain_smooth_coef(rate: u32) -> f32 {
    let frames = GAIN_SMOOTH_MS * rate.max(1) as f32 / 1000.0;
    if frames > 1.0 {
        1.0 - kontra_dsp_core::math::fast_exp_f32(-1.0 / frames)
    } else {
        1.0
    }
}

pub type Gain = [[f32; 2]; 2];
pub const LAGS: usize = 4;
pub type Lags = [Lag; LAGS];

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Lag {
    pub gain: f32,
    pub coef: f32,
}
impl Lag {
    pub const NONE: Self = Self {
        gain: 1.0,
        coef: 1.0,
    };
    #[must_use]
    pub fn new(gain: f32, tau_ms: f32, rate: u32) -> Self {
        let frames = tau_ms * rate as f32 / 1000.0;
        let coef = if frames > 1.0 {
            1.0 - (-1.0 / frames).exp()
        } else {
            1.0
        };
        Self { gain, coef }
    }
}

#[derive(Clone)]
pub struct VoiceStart {
    pub region: Region,
    pub loop_shift: [f32; 2],
    pub mix: Option<Mix>,
    pub read: Option<Read>,
    pub oscillator: Option<Oscillator>,
    pub granular: Option<GranularSpec>,
    pub step: f64,
    pub gain: Gain,
    pub lag: Lags,
    pub envelope: Ahdsr,
    pub fade: Option<(FadeTarget, u32, FadeCurve)>,
    pub speed: f64,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum KeyUp {
    Release,
    PlayOn,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Life {
    Held,
    Released,
    Ending,
}

const NO_FRAME: u64 = u64::MAX;
const FLAG_SOURCE_ENGINE: u16 = 1 << 0;
const FLAG_HAS_MIX: u16 = 1 << 1;
const FLAG_HAS_TABLE: u16 = 1 << 2;
const FLAG_HAS_OSC: u16 = 1 << 3;
const FLAG_GRANULAR: u16 = 1 << 4;
const FLAG_HAS_HOOK: u16 = 1 << 5;
const FLAG_HAS_TUNED_LOOP: u16 = 1 << 6;
const FLAG_CULLED: u16 = 1 << 7;
const FLAG_WAS_MISSING: u16 = 1 << 8;
const FLAG_AHEAD_RETRY: u16 = 1 << 9;
const FLAG_COLD_DIRTY: u16 = 1 << 10;
const SYNTH_MASK: u16 = FLAG_HAS_TABLE | FLAG_HAS_OSC | FLAG_GRANULAR;
const CUSTOM_MODE_MASK: u16 = FLAG_SOURCE_ENGINE | FLAG_HAS_HOOK;
const CLEAR_PAYLOAD_COLD_MASK: u16 = FLAG_HAS_MIX | FLAG_HAS_TABLE | FLAG_HAS_OSC | FLAG_GRANULAR;
const COLD_ACTIVE_MASK: u16 = CUSTOM_MODE_MASK | CLEAR_PAYLOAD_COLD_MASK;

/// Cold / infrequent per-voice state boxed off the hot [`Voice`] cache lines.
struct VoiceCold {
    loops: Loops,
    mix: Option<Mix>,
    table: Option<Table>,
    osc: Option<Oscillator>,
    granular_state: Option<Box<Granular>>,
    source_hook: Option<(SourceHookFn, HookState)>,
    source_engine: Box<SourceModeEngine>,
    synth_work: Box<SynthWorkBuf>,
    decoded_blend: Box<kontra_stream::Decoded>,
    heads: [f64; 2],
    grain: u64,
    rate_ratio: f64,
    offline_wait_timeouts: u64,
    ahead_retry: i64,
    life_release_frame: Option<u64>,
}

/// Hot per-voice state separated from `region` so `render_inner` borrows `&Region` in place.
struct VoiceCore {
    loop0: Loop,
    loop_count: u8,
    interpolation: SampleInterpolation,
    mode: RenderMode,
    flags: u16,
    ahead_len: u16,
    missing_declick_left: u16,
    missing_declick_total: u16,
    anchor: f64,
    elapsed: u64,
    step: f64,
    ramp: Ramp,
    gain: Gain,
    target: Gain,
    gain_smooth: f32,
    sample_rate: f32,
    lagged: [f32; LAGS],
    lag: Lags,
    env: Envelope,
    fade: Fade,
    life: Life,
    decoded_main: Box<kontra_stream::Decoded>,
    ahead: Box<[[f32; 2]; AHEAD]>,
    ahead_lo: i64,
    ahead_key: u64,
    released: u64,
    missing: u64,
    speed: f64,
    loop_tune: f64,
    silent_tail: u32,
    #[cfg(feature = "trace")]
    last_peak: f32,
    last_prefetch_pos: i64,
    last_prefetch_released: u64,
    cold: Box<VoiceCold>,
}

pub struct Voice {
    region: Option<Region>,
    core: VoiceCore,
}

#[cfg(not(feature = "trace"))]
const _: () = assert!(std::mem::size_of::<Voice>() <= 512);

/// Buffers reused by voices rendered in turn. Only interpolation
/// coefficients, independent of the sample and voice, persist across reads.
pub struct Scratch {
    exact_rows: Box<[resample::ExactRow]>,
    /// Source frames read before interpolation.
    window: Box<[[f32; 2]]>,
    /// The frames a loop crossfade blends in.
    partner: Box<[[f32; 2]]>,
    /// Interpolated frames before the envelope and gain.
    raw: Box<[[f32; 2]]>,
    /// Head 0's frames while head 1 reads.
    head: Box<[[f32; 2]]>,
}

impl Scratch {
    /// Allocates the buffers; call at prepare, never on the audio thread.
    #[must_use]
    pub fn allocate() -> Self {
        let buffer = || vec![[0.0; 2]; SCRATCH].into_boxed_slice();
        Self {
            exact_rows: resample::ExactRow::allocate(),
            window: buffer(),
            // A crossfade may span a whole read ahead.
            partner: vec![[0.0; 2]; AHEAD].into_boxed_slice(),
            raw: buffer(),
            head: buffer(),
        }
    }
}

#[inline]
fn step_margin(step: f64) -> usize {
    if step > 1.0 {
        2 * (resample::sinc_half_for(step) + 1) + 7
    } else {
        6
    }
}

/// Output frames one read window of [`SCRATCH`] source frames holds at up to
/// `peak` source frames per output frame, the interpolator's margin left.
fn fit_frames(peak: f64) -> usize {
    (((SCRATCH.saturating_sub(step_margin(peak))) as f64 / peak).floor() as usize).max(1)
}

#[inline]
fn prefetch_run(sample: &Sample, client: &StreamClient, run: zone::Run, due: u64, step: f64) {
    let low = if run.descending {
        run.first + 1 - run.count as u64
    } else {
        run.first
    };
    sample.prefetch(client, low, run.count as u64, due, step, run.descending);
    if let Some(xf) = run.crossfade() {
        let xf_due = if due == 0 {
            0
        } else {
            due + (xf.offset as f64 / step) as u64
        };
        sample.prefetch(
            client,
            xf.partner_low,
            xf.count as u64,
            xf_due,
            step,
            xf.descending,
        );
    }
}

#[inline(always)]
fn smooth_gain_matrix(gain: &mut Gain, target: Gain, smooth: f32) {
    for (g, t) in gain
        .as_flattened_mut()
        .iter_mut()
        .zip(target.as_flattened())
    {
        *g += (t - *g) * smooth;
    }
}

#[inline(always)]
fn apply_matrix([[ll, lr], [rl, rr]]: Gain, l: f32, r: f32) -> (f32, f32) {
    (ll * l + lr * r, rl * l + rr * r)
}

#[inline(always)]
fn advance_tail(silent_tail: &mut u32, check: bool, left: f32, right: f32) -> bool {
    if check && left.abs().max(right.abs()) < TAIL_SILENCE {
        *silent_tail += 1;
        *silent_tail >= TAIL_FRAMES
    } else {
        *silent_tail = 0;
        false
    }
}

macro_rules! record_peak {
    ($self:expr, $l:expr, $r:expr) => {
        #[cfg(feature = "trace")]
        {
            $self.last_peak = $self.last_peak.max($l.abs()).max($r.abs());
        }
    };
}

impl VoiceCore {
    #[inline(always)]
    fn has_flag(&self, flag: u16) -> bool {
        (self.flags & flag) != 0
    }
    #[inline(always)]
    fn set_flag(&mut self, flag: u16, on: bool) {
        if on {
            self.flags |= flag;
        } else {
            self.flags &= !flag;
        }
    }
    #[inline(always)]
    fn loops_slice(&self) -> &[Loop] {
        match self.loop_count {
            0 => &[],
            1 => std::slice::from_ref(&self.loop0),
            _ => self.cold.loops.as_slice(),
        }
    }
    #[inline(always)]
    fn mix_ref(&self) -> Option<&Mix> {
        if self.has_flag(FLAG_HAS_MIX) {
            self.cold.mix.as_ref()
        } else {
            None
        }
    }
    #[inline(always)]
    fn released_opt(&self) -> Option<u64> {
        (self.released != NO_FRAME).then_some(self.released)
    }
    #[inline(always)]
    fn at(&self, ahead: u64) -> f64 {
        self.anchor
            + self.ramp.travel(self.step, self.elapsed + ahead) * self.speed * self.loop_tune
    }
    #[inline(always)]
    fn step(&self) -> f64 {
        self.ramp.step_at(self.step, self.elapsed) * self.loop_tune
    }
    #[inline(always)]
    fn active_ramp_inc(&self) -> f64 {
        if self.ramp.per_frame == 0.0 || self.elapsed >= self.ramp.frames {
            0.0
        } else {
            self.ramp.per_frame * self.loop_tune
        }
    }
    #[inline(always)]
    fn fade_and_lags_settled(&self) -> bool {
        self.fade.settled() && !self.fade.ended() && self.lags_settled()
    }
    #[inline(always)]
    fn settled(&self) -> bool {
        self.fade_and_lags_settled()
            && (self.gain == self.target
                || self
                    .gain
                    .as_flattened()
                    .iter()
                    .zip(self.target.as_flattened())
                    .all(|(&g, &t)| (g + (t - g) * self.gain_smooth).to_bits() == g.to_bits()))
    }
    #[inline(always)]
    fn lags_settled(&self) -> bool {
        self.lagged
            .iter()
            .zip(&self.lag)
            .all(|(&at, l)| at == l.gain || (at + (l.gain - at) * l.coef).to_bits() == at.to_bits())
    }
    #[inline(always)]
    fn muted(&self, releasing: bool) -> bool {
        self.lagged_product() == 0.0
            && self.lags_settled()
            && (releasing || self.gain == self.target || self.env.held().is_none())
    }
    #[inline(always)]
    fn lagged_product(&self) -> f32 {
        self.lagged.iter().product()
    }
    #[inline]
    fn tick_lags(&mut self) -> f32 {
        let mut lagged = 1.0;
        for (at, l) in self.lagged.iter_mut().zip(&self.lag) {
            *at += (l.gain - *at) * l.coef;
            lagged *= *at;
        }
        lagged
    }
    #[inline]
    fn scaled_cursor_ramp(&self) -> ((f64, u64, f64), Ramp) {
        (
            (self.anchor, self.elapsed, self.step * self.loop_tune),
            Ramp {
                per_frame: self.ramp.per_frame * self.loop_tune,
                frames: self.ramp.frames,
            },
        )
    }

    #[inline]
    fn fill_window_into(
        &mut self,
        region: &Region,
        client: &StreamClient,
        lo: i64,
        released: Option<u64>,
        partner: &mut [[f32; 2]],
        dst: Option<&mut [[f32; 2]]>,
    ) -> u32 {
        let cold = &mut *self.cold;
        let loops: &[Loop] = match self.loop_count {
            0 => &[],
            1 => std::slice::from_ref(&self.loop0),
            _ => cold.loops.as_slice(),
        };
        let mix = if (self.flags & FLAG_HAS_MIX) != 0 {
            cold.mix.as_ref()
        } else {
            None
        };
        let target = dst.unwrap_or(&mut *self.ahead);
        fill_window(
            region,
            client,
            (loops, released, mix),
            lo,
            partner,
            (&mut self.decoded_main, &mut cold.decoded_blend),
            target,
        )
    }

    #[inline]
    fn clear_payload(&mut self) {
        let had_cold = self.loop_count > 1 || (self.flags & CLEAR_PAYLOAD_COLD_MASK) != 0;
        self.loop_count = 0;
        self.flags &= !(CLEAR_PAYLOAD_COLD_MASK | FLAG_HAS_TUNED_LOOP);
        self.interpolation = SampleInterpolation::Native;
        if had_cold {
            self.clear_payload_cold();
        }
    }

    #[inline(never)]
    fn clear_payload_cold(&mut self) {
        self.cold.loops.clear();
        self.cold.mix = None;
        if let Some(table) = self.cold.table.take() {
            retire_table(table);
        }
        self.cold.osc = None;
    }

    #[inline(never)]
    fn start_cold(&mut self, start: &VoiceStart) {
        let loops = start.region.loops_slice();
        let count = loops.len().min(8);
        self.cold.loops.clear();
        if count > 1 {
            self.cold.loops.extend(loops.iter().take(count).copied());
            apply_loop_shift(&mut self.cold.loops, &start.region, start.loop_shift);
            self.loop0 = self.cold.loops.first().copied().unwrap_or_default();
        } else if let Some(&l) = loops.first() {
            self.loop0 = l;
            apply_loop_shift(
                std::slice::from_mut(&mut self.loop0),
                &start.region,
                start.loop_shift,
            );
        }
        self.loop_count = count as u8;
        self.cold.mix = start.mix.or_else(|| start.region.mix.as_deref().copied());
        if let Some(prev) =
            std::mem::replace(&mut self.cold.table, start.region.table.as_deref().cloned())
        {
            retire_table(prev);
        }
        self.cold.osc = start.oscillator;
        if let Some(osc) = self.cold.osc {
            self.cold.synth_work.reset(
                osc.phase.to_bits() ^ start.step.to_bits().rotate_left(19) ^ 0x9E37_79B9_7F4A_7C15,
            );
        }
        let rate = self.sample_rate.round().max(1.0) as u32;
        let gran = start
            .granular
            .zip(self.cold.granular_state.as_mut())
            .is_some_and(|(spec, g)| {
                g.reset(spec, rate);
                true
            });
        if let (Some(read), Some(table)) = (start.read, self.cold.table.as_mut()) {
            table.read = read;
        }
        (self.cold.ahead_retry, self.cold.rate_ratio) = (i64::MIN, 1.0);
        (self.cold.heads, self.cold.grain) = ([0.0; 2], 0);
        self.cold.source_hook = None;
        self.cold.source_engine.deactivate();
        let flag = |on: bool, bit: u16| if on { bit } else { 0 };
        self.flags = flag(self.cold.mix.is_some(), FLAG_HAS_MIX)
            | flag(self.cold.table.is_some(), FLAG_HAS_TABLE)
            | flag(self.cold.osc.is_some(), FLAG_HAS_OSC)
            | flag(gran, FLAG_GRANULAR)
            | flag(
                zone::Region::has_tuned_loop(self.loops_slice()),
                FLAG_HAS_TUNED_LOOP,
            )
            | flag(self.speed != 1.0, FLAG_COLD_DIRTY);
    }

    #[inline(always)]
    fn chunk_src<'a>(
        ahead: &'a [[f32; 2]],
        scratch: &'a Scratch,
        unity_src: Option<(WindowBuf, usize)>,
        len: usize,
    ) -> &'a [[f32; 2]] {
        match unity_src {
            Some((WindowBuf::Ahead(from), start)) => ahead.get(from + start..from + start + len),
            Some((WindowBuf::Scratch, start)) => scratch.window.get(start..start + len),
            None => scratch.raw.get(..len),
        }
        .unwrap_or_default()
    }

    #[inline(never)]
    fn advance_muted(&mut self, n: usize, releasing: bool) -> bool {
        let tail = releasing && (self.fade.is_ending() || self.env.is_releasing());
        let settled = self.fade.settled() && !self.fade.ended();
        let (mut levels, mut done, mut alive) = ([0.0; 64], 0, true);
        while done < n && alive {
            let lv = levels
                .get_mut(..self.fade.live_frames((n - done).min(64)))
                .unwrap_or_default();
            let (frames, ended) = if settled {
                self.env.fill_levels(lv)
            } else {
                let (w, ended) = self.env.fill_ticks(lv);
                self.fade.scale(lv.get_mut(..w).unwrap_or_default());
                (w, ended || self.fade.ended())
            };
            if self.gain != self.target {
                for _ in 0..frames {
                    let before = self.gain;
                    smooth_gain_matrix(&mut self.gain, self.target, self.gain_smooth);
                    if self.gain == before {
                        break;
                    }
                }
            }
            self.silent_tail = if tail {
                self.silent_tail + frames as u32
            } else {
                0
            };
            alive = !ended && self.silent_tail < TAIL_FRAMES;
            done += frames;
        }
        alive
    }

    #[inline(never)]
    #[cold]
    fn apply_missing_declick(&mut self, buf: &mut [[f32; 2]], chunk_missing: bool) {
        let total = self.missing_declick_total.max(1);
        let inv_total = 1.0 / f32::from(total);
        for frame in buf.iter_mut() {
            if chunk_missing && *frame == [0.0, 0.0] {
                self.set_flag(FLAG_WAS_MISSING, true);
                self.missing_declick_left = total;
                continue;
            }
            if self.has_flag(FLAG_WAS_MISSING) {
                self.set_flag(FLAG_WAS_MISSING, false);
                self.missing_declick_left = total;
            }
            if self.missing_declick_left > 0 {
                let s = kontra_dsp_core::math::fast_quarter_sine_f32(
                    f32::from(total - self.missing_declick_left) * inv_total,
                );
                let gain = s * s;
                *frame = [frame[0] * gain, frame[1] * gain];
                self.missing_declick_left -= 1;
            }
        }
    }

    #[inline(never)]
    fn do_prefetch(
        &mut self,
        region: &Region,
        client: &StreamClient,
        now: u64,
        released: Option<u64>,
        cur: f64,
        stretched: bool,
    ) {
        let sample = &region.sample;
        let from = if stretched {
            self.cold.heads.iter().fold(cur, |a, &h| a.min(h))
        } else {
            cur
        };
        let from_i64 = from as i64;
        let step = self.step() * self.speed;
        let urgent = AHEAD.max(512 + (step * 128.0).ceil() as usize);
        let ahead = ((LOOKAHEAD * step) as usize)
            .min(client.lookahead_limit(sample))
            .max(urgent)
            + (cur - from) as usize;
        let inv_step = 1.0 / step;
        region.runs_with(
            self.loops_slice(),
            from_i64,
            ahead,
            released,
            |offset, run| {
                let due = now
                    + if step == 1.0 {
                        offset as u64
                    } else {
                        (offset as f64 * inv_step) as u64
                    };
                prefetch_run(sample, client, run, due, step);
            },
        );
        self.last_prefetch_pos = from_i64;
        self.last_prefetch_released = released.unwrap_or(NO_FRAME);
    }

    #[inline(never)]
    fn sync_loop_tune(&mut self, region: &Region, released: Option<u64>) -> Option<f64> {
        let pos = self.at(0);
        let (target_tune, run_left) =
            region.tune_span(self.loops_slice(), pos.max(0.0) as u64, released)?;
        if (target_tune - self.loop_tune).abs() > 1e-9 {
            self.anchor = pos;
            self.step = self.ramp.step_at(self.step, self.elapsed);
            self.ramp.frames = self.ramp.frames.saturating_sub(self.elapsed);
            self.elapsed = 0;
            self.loop_tune = target_tune;
        }
        Some(pos.max(0.0).floor() + run_left as f64)
    }

    #[inline(never)]
    fn render_synth_chunk<const PRE_AMP: bool>(
        &mut self,
        region: &Region,
        scratch: &mut Scratch,
        client: &StreamClient,
        out: &mut [[f32; 2]],
        (done, n): (usize, usize),
    ) -> usize {
        let raw = if PRE_AMP {
            out.get_mut(done..done + n)
        } else {
            scratch.raw.get_mut(..n)
        }
        .unwrap_or_default();
        if self.has_flag(FLAG_HAS_OSC) {
            let (sr, base, elapsed, ramp, lt) = (
                self.sample_rate,
                self.step,
                self.elapsed,
                self.ramp,
                self.loop_tune,
            );
            let cold = &mut *self.cold;
            if let Some(osc) = cold.osc.as_mut() {
                if ramp.per_frame == 0.0 {
                    osc.render_const_with_work(&mut cold.synth_work, sr, base * lt, raw);
                } else {
                    osc.render_with_work(
                        &mut cold.synth_work,
                        sr,
                        |i| ramp.step_at(base, elapsed + i) * lt,
                        raw,
                    );
                }
                return raw.len();
            }
        }
        if self.has_flag(FLAG_GRANULAR) {
            let cur_step = self.step();
            let cold = &mut *self.cold;
            let mix = if (self.flags & FLAG_HAS_MIX) != 0 {
                cold.mix.as_ref()
            } else {
                None
            };
            if let Some(gran) = cold.granular_state.as_deref_mut() {
                self.missing += u64::from(gran.render(
                    region,
                    client,
                    mix,
                    &mut self.decoded_main,
                    &mut scratch.window,
                    cur_step,
                    raw,
                ));
                return raw.len();
            }
        }
        if self.has_flag(FLAG_HAS_TABLE) {
            let (anchor, elapsed, step, ramp, rate_mul, lt) = (
                self.anchor,
                self.elapsed,
                self.step,
                self.ramp,
                self.speed * self.loop_tune,
                self.loop_tune,
            );
            let at = |ahead: u64| anchor + ramp.travel(step, elapsed + ahead) * rate_mul;
            let gliding = if ramp.per_frame == 0.0 {
                0
            } else {
                ramp.frames.saturating_sub(elapsed).min(n as u64)
            };
            let held = ramp.step_at(step, elapsed + gliding);
            if let Some(tbl) = self.cold.table.as_mut()
                && let Some((head, tail)) = raw.split_at_mut_checked(gliding as usize)
            {
                let first = ramp.step_at(step, elapsed) * rate_mul;
                tbl.render(
                    at,
                    Some((first, ramp.per_frame * rate_mul)),
                    ramp.step_at(step, elapsed) * lt,
                    head,
                );
                tbl.render(
                    |i| at(gliding + i),
                    Some((held * rate_mul, 0.0)),
                    held * lt,
                    tail,
                );
            }
            return raw.len();
        }
        0
    }

    #[inline(never)]
    fn render_custom_chunk<const PRE_AMP: bool>(
        &mut self,
        region: &Region,
        scratch: &mut Scratch,
        client: &StreamClient,
        out: &mut [[f32; 2]],
        (done, n): (usize, usize),
    ) -> (usize, bool) {
        let raw = if PRE_AMP {
            out.get_mut(done..done + n)
        } else {
            scratch.raw.get_mut(..n)
        }
        .unwrap_or_default();
        let (inc, step, speed, released) = (
            self.active_ramp_inc(),
            self.step(),
            self.speed,
            self.released != NO_FRAME,
        );
        let cold = &mut *self.cold;
        let mix = if (self.flags & FLAG_HAS_MIX) != 0 {
            cold.mix.as_ref()
        } else {
            None
        };
        if (self.flags & FLAG_SOURCE_ENGINE) != 0 {
            let loops: &[Loop] = match self.loop_count {
                0 => &[],
                1 => std::slice::from_ref(&self.loop0),
                _ => cold.loops.as_slice(),
            };
            let mut ctx = ModeRenderCtx {
                region,
                loops,
                released,
                client,
                mix,
                decoded: &mut self.decoded_main,
                win: &mut scratch.window,
                step,
                step_inc: inc,
                speed,
                rate_ratio: cold.rate_ratio,
            };
            let (miss, written, finished) = cold.source_engine.render(&mut ctx, raw);
            self.missing += u64::from(miss);
            return (written, !finished);
        }
        if (self.flags & FLAG_HAS_HOOK) != 0
            && let Some((func, st)) = cold.source_hook.as_mut()
        {
            let ctx = HookCtx {
                region,
                client,
                mix,
                decoded: &mut self.decoded_main,
                win: &mut scratch.window,
                speed,
                rate_ratio: cold.rate_ratio,
            };
            let (miss, written, finished) = func(st, ctx, step, inc, raw);
            self.missing += u64::from(miss);
            return (written, !finished);
        }
        (0, true)
    }

    #[inline(never)]
    fn render_post_amp_chunk(
        &mut self,
        scratch: &mut Scratch,
        out: &mut [[f32; 2]],
        (done, limit): (usize, usize),
        (releasing, chunk_missing): (bool, bool),
        insert: &mut impl FnMut(VoiceStage, &mut [[f32; 2]]),
    ) -> bool {
        let mut alive = true;
        let raw = scratch.raw.get_mut(..limit).unwrap_or_default();
        let (mut amp_frames, mut max_gc) = (0usize, 0.0f32);
        for sample in raw.iter_mut() {
            let level = self.env.tick() * self.fade.next() * self.tick_lags();
            smooth_gain_matrix(&mut self.gain, self.target, self.gain_smooth);
            let [[ll, lr], [rl, rr]] = self.gain;
            max_gc = max_gc.max(level.abs() * (ll.abs() + lr.abs()).max(rl.abs() + rr.abs()));
            let (left, right) = apply_matrix(self.gain, sample[0] * level, sample[1] * level);
            *sample = [left, right];
            amp_frames += 1;
            if self.env.is_off() || self.fade.ended() {
                alive = false;
                break;
            }
        }
        let post = raw.get_mut(..amp_frames).unwrap_or_default();
        if !post.is_empty() {
            insert(VoiceStage::PostAmp, post);
        }
        let check_tail = releasing
            && !chunk_missing
            && (self.fade.is_ending() || self.env.is_releasing())
            && max_gc < TAIL_SILENCE;
        for (frame, &[left, right]) in out.iter_mut().skip(done).zip(post.iter()) {
            record_peak!(self, left, right);
            frame[0] += left;
            frame[1] += right;
            if advance_tail(&mut self.silent_tail, check_tail, left, right) {
                alive = false;
                break;
            }
        }
        alive
    }

    #[inline(never)]
    fn render_env_chunk_fallback<const PRE_AMP: bool>(
        &mut self,
        scratch: &Scratch,
        (out, amp_out): (&mut [[f32; 2]], &mut [[f32; 2]]),
        unity_src: Option<(WindowBuf, usize)>,
        (done, limit, n): (usize, usize, usize),
        (releasing, chunk_missing): (bool, bool),
    ) -> bool {
        let tail =
            releasing && !chunk_missing && (self.fade.is_ending() || self.env.is_releasing());
        let (fixed, settled) = (self.gain == self.target, self.fade_and_lags_settled());
        let (mut silent_tail, mut gain, mut levels, mut off, mut alive) =
            (self.silent_tail, self.gain, [0f32; 64], 0usize, true);
        let total = if PRE_AMP {
            limit
        } else {
            Self::chunk_src(self.ahead.as_slice(), scratch, unity_src, limit).len()
        };
        while off < total && alive {
            let Some(lv) = levels.get_mut(..(total - off).min(64)) else {
                break;
            };
            let (m, scale) = if settled {
                let (w, ended) = self.env.fill_levels(lv);
                alive &= !ended;
                (w, self.fade.level() * self.lagged_product())
            } else {
                let span = self.fade.live_frames(lv.len());
                let (w, ended) = self.env.fill_ticks(lv.get_mut(..span).unwrap_or_default());
                if self.lags_settled() {
                    let lag = self.lagged_product();
                    let lv = lv.get_mut(..w).unwrap_or_default();
                    self.fade.scale(lv);
                    for level in lv {
                        *level *= lag;
                    }
                } else {
                    for level in lv.iter_mut().take(w) {
                        *level = *level * self.fade.next() * self.tick_lags();
                    }
                }
                alive &= !ended && !self.fade.ended();
                (w, 1.0)
            };
            let dst = (if PRE_AMP { &mut *amp_out } else { &mut *out })
                .get_mut(done + off..done + off + m)
                .unwrap_or_default();
            let src = Self::chunk_src(self.ahead.as_slice(), scratch, unity_src, limit);
            let (w, stop, _peak) = kontra_dsp_core::simd::mix_env_chunk::<PRE_AMP>(
                dst,
                if PRE_AMP { None } else { src.get(off..off + m) },
                lv.get(..m).unwrap_or_default(),
                &mut gain,
                self.target,
                (self.gain_smooth, scale, fixed, cfg!(not(feature = "trace"))),
                (&mut silent_tail, tail, TAIL_SILENCE, TAIL_FRAMES),
            );
            record_peak!(self, _peak, 0.0_f32);
            off += w;
            alive &= !stop;
        }
        if PRE_AMP {
            silence(amp_out, done + off..done + n);
        }
        (self.gain, self.silent_tail) = (gain, silent_tail);
        alive
    }

    /// Asks for the frames a stretching source mode reads: it moves through the
    /// sample at its own speed, so the voice's own cursor ends up elsewhere.
    fn prefetch_stretch(
        &mut self,
        region: &Region,
        client: &StreamClient,
        now: u64,
        (low, span, moves): (u64, f64, f64),
    ) {
        let at = low as i64;
        if self.mode != RenderMode::Offline
            && self.last_prefetch_released == self.released
            && at >= self.last_prefetch_pos
            && at < self.last_prefetch_pos.saturating_add(512)
        {
            return;
        }
        let sample = &region.sample;
        let ahead = ((LOOKAHEAD * moves) as usize)
            .min(client.lookahead_limit(sample))
            .max(AHEAD.max(512 + (moves * 128.0).ceil() as usize));
        let reads = (low, ahead as u64 + span.ceil() as u64);
        let released = self.released_opt().is_some();
        let fetch = |offset: u64, first, count| {
            // The mode may read the first `span` frames right away.
            let due = now + ((offset as f64 - span).max(0.0) / moves) as u64;
            sample.prefetch(client, first, count, due, moves, false);
        };
        source_modes::forward_runs(region, self.loops_slice(), released, reads, fetch);
        self.last_prefetch_pos = at;
        self.last_prefetch_released = self.released;
    }

    fn render_with_region<const POST: bool, const PLAIN: bool, const PRE_AMP: bool>(
        &mut self,
        region: &Region,
        scratch: &mut Scratch,
        client: &StreamClient,
        now: u64,
        (out, amp_out): (&mut [[f32; 2]], &mut [[f32; 2]]),
        mut insert: impl FnMut(VoiceStage, &mut [[f32; 2]]),
    ) -> (bool, PreAmpGain) {
        #[cfg(feature = "trace")]
        {
            self.last_peak = 0.0;
        }
        let released = self.released_opt();
        let stretched = self.speed != 1.0;
        let synth = (self.flags & SYNTH_MASK) != 0;
        let custom_mode = !synth && (self.flags & CUSTOM_MODE_MASK) != 0;
        let unity =
            !stretched && self.ramp.per_frame == 0.0 && self.step == 1.0 && self.loop_tune == 1.0;
        let streamed = !synth && !region.sample.is_all_pinned();
        if streamed
            && !region.reverse
            && self.has_flag(FLAG_SOURCE_ENGINE)
            && let Some(reads) = (self.cold.source_engine).stretch_reads(
                region.start,
                (self.step(), self.speed, self.cold.rate_ratio),
            )
        {
            self.prefetch_stretch(region, client, now, reads);
        } else if streamed {
            let cur = if unity {
                self.anchor + self.elapsed as f64
            } else {
                self.at(0)
            };
            let cur_i64 = cur as i64;
            if stretched
                || self.mode == RenderMode::Offline
                || self.last_prefetch_released != self.released
                || cur_i64 < self.last_prefetch_pos
                || cur_i64 >= self.last_prefetch_pos.saturating_add(512)
            {
                self.do_prefetch(region, client, now, released, cur, stretched);
            }
        }

        // Fast straight-through unity-pitch sustain path: direct decode or fused decode+scale.
        if cfg!(not(feature = "trace"))
            && PLAIN
            && !POST
            && !out.is_empty()
            && !synth
            && !custom_mode
            && unity
            && !self.has_flag(FLAG_HAS_TUNED_LOOP | FLAG_HAS_MIX | FLAG_CULLED | FLAG_WAS_MISSING)
            && self.anchor.fract() == 0.0
            && self.mode == RenderMode::Live
            && self.missing_declick_left == 0
            && released.is_none()
            && self.life != Life::Ending
            && let Some(held) = self.env.held()
            && self.settled()
            && (PRE_AMP || self.lagged_product() != 0.0)
            && self.gain[0][1] == 0.0
            && self.gain[1][0] == 0.0
            && (self.gain[0][0].abs() >= CULL || self.gain[1][1].abs() >= CULL)
            && !region.reverse
        {
            let (pos_i64, n) = (self.anchor as i64 + self.elapsed as i64, out.len());
            if let Some(sp) = simple_forward_pos(region, self.loops_slice(), pos_i64, n, None)
                && (self.loop_count > 0 || sp.saturating_add(n as u64) < region.end)
            {
                let level = held * self.fade.level() * self.lagged_product();
                let (gl, gr) = (self.gain[0][0] * level, self.gain[1][1] * level);
                let miss = if PRE_AMP {
                    let m = region
                        .sample
                        .read_cached(client, sp, out, None, Some(&mut self.decoded_main))
                        .missing;
                    if m != 0 {
                        self.apply_missing_declick(out, true);
                    }
                    Some(m)
                } else {
                    region
                        .sample
                        .mix_scaled_cached(sp, out, gl, gr, &mut self.decoded_main)
                        .map(|r| r.missing)
                };
                if let Some(m) = miss {
                    self.missing += u64::from(m);
                    if m != 0 {
                        self.last_prefetch_pos = i64::MIN;
                    }
                    self.env.skip_sustain(n);
                    self.silent_tail = 0;
                    self.elapsed += n as u64;
                    return (true, PreAmpGain::Const([gl, gr]));
                }
            }
        }

        let has_tuned = !synth && !custom_mode && self.has_flag(FLAG_HAS_TUNED_LOOP);
        let releasing = released.is_some() || self.life == Life::Ending;
        let plain_sample = PLAIN && !POST && !synth && !custom_mode && !stretched;
        let plain_unity = plain_sample
            && !has_tuned
            && self.ramp.per_frame == 0.0
            && (self.step * self.loop_tune) == 1.0
            && self.anchor.fract() == 0.0;
        let fixed_fit = if synth || custom_mode || plain_unity {
            SCRATCH
        } else if !has_tuned
            && self.ramp.per_frame == 0.0
            && self.step == 1.0
            && self.loop_tune == 1.0
        {
            SCRATCH - 4
        } else {
            0
        };
        let (mut done, mut alive, mut gain_mode) = (0, true, None::<PreAmpGain>);
        let promote_amp = |gm: &mut Option<PreAmpGain>, amp: &mut [[f32; 2]], d: usize| {
            if let Some(PreAmpGain::Const(prev)) = *gm
                && let Some(p) = amp.get_mut(..d)
            {
                p.fill(prev);
            }
            *gm = Some(PreAmpGain::PerFrame);
        };
        while done < out.len() && alive {
            let tune_boundary = if has_tuned {
                std::hint::cold_path();
                self.sync_loop_tune(region, released)
            } else {
                None
            };
            let rem_out = out.len() - done;
            let fit = if fixed_fit > 0 {
                fixed_fit
            } else {
                let peak = self.ramp.peak(self.step) * self.loop_tune;
                if rem_out <= 64 && peak <= 4.0 {
                    rem_out
                } else {
                    fit_frames(peak)
                }
            };
            let mut n = fit.min(rem_out);
            if stretched {
                std::hint::cold_path();
                let half_grain = stretch_grain_len(self.sample_rate as u32) / 2;
                n = n.min((half_grain - self.cold.grain % half_grain) as usize);
            }
            if let Some(boundary) = tune_boundary
                && self.at(n as u64) >= boundary
            {
                let (mut lo, mut hi) = (1, n);
                while lo < hi {
                    let mid = lo + (hi - lo) / 2;
                    if self.at(mid as u64) >= boundary {
                        hi = mid;
                    } else {
                        lo = mid + 1;
                    }
                }
                n = lo;
            }
            let missing_before = self.missing;
            let silent = !POST
                && !synth
                && !stretched
                && !releasing
                && self.gain.as_flattened().iter().all(|g| g.abs() < CULL)
                && self.target.as_flattened().iter().all(|g| g.abs() < CULL);
            let muted = plain_sample && !PRE_AMP && !silent && self.muted(releasing);
            if silent {
                std::hint::cold_path();
                self.set_flag(FLAG_CULLED, true);
            } else if self.has_flag(FLAG_CULLED) {
                std::hint::cold_path();
                self.set_flag(FLAG_CULLED, false);
                if !PLAIN && !synth && !stretched {
                    self.preroll(scratch, client, region, &mut insert);
                }
            }
            let mut unity_src: Option<(WindowBuf, usize)> = None;
            let filled = if silent {
                if PRE_AMP {
                    silence(out, done..done + n);
                }
                if custom_mode {
                    n
                } else {
                    let (cursor, ramp) = self.scaled_cursor_ramp();
                    window_frames(scratch, n, cursor, ramp, self.interpolation)
                }
            } else if muted {
                n
            } else if synth {
                self.render_synth_chunk::<PRE_AMP>(region, scratch, client, out, (done, n))
            } else if custom_mode {
                let (written, keep) =
                    self.render_custom_chunk::<PRE_AMP>(region, scratch, client, out, (done, n));
                alive &= keep;
                written
            } else if stretched {
                let k = self.read_stretched(scratch, client, region, n);
                if PRE_AMP
                    && let (Some(dst), Some(src)) =
                        (out.get_mut(done..done + k), scratch.raw.get(..k))
                {
                    dst.copy_from_slice(src);
                }
                k
            } else if plain_unity {
                let pos = self.anchor as i64 + self.elapsed as i64;
                let direct_sp = (self.mode == RenderMode::Live)
                    .then(|| simple_forward_pos(region, self.loops_slice(), pos, n, released))
                    .flatten();
                let ahead = direct_sp
                    .is_none()
                    .then(|| {
                        (!PRE_AMP
                            && !self.has_flag(FLAG_WAS_MISSING)
                            && self.missing_declick_left == 0)
                            .then(|| self.read_ahead(scratch, client, region, pos, n))
                            .flatten()
                    })
                    .flatten();
                if let Some(from) = ahead {
                    unity_src = Some((WindowBuf::Ahead(from), 0));
                    n
                } else if let Some(window) = if PRE_AMP {
                    out.get_mut(done..done + n)
                } else {
                    scratch.window.get_mut(..n)
                } {
                    let miss = if let Some(sp) = direct_sp {
                        let mix = if self.has_flag(FLAG_HAS_MIX) {
                            self.cold.mix.as_ref()
                        } else {
                            None
                        };
                        region
                            .sample
                            .read_cached(client, sp, window, mix, Some(&mut self.decoded_main))
                            .missing
                    } else {
                        if self.mode == RenderMode::Offline {
                            self.settle_offline_slow(client, region, pos, window.len(), 1.0);
                        }
                        self.fill_window_into(
                            region,
                            client,
                            pos,
                            released,
                            &mut scratch.partner,
                            Some(window),
                        )
                    };
                    self.missing += u64::from(miss);
                    if !PRE_AMP {
                        unity_src = Some((WindowBuf::Scratch, 0));
                    }
                    n
                } else {
                    0
                }
            } else {
                let (cursor, ramp) = self.scaled_cursor_ramp();
                let raw_dst = if PRE_AMP {
                    out.get_mut(done..done + n)
                } else {
                    None
                };
                self.read_window(scratch, client, region, n, (cursor, ramp), raw_dst)
            };
            let chunk_missing = self.missing != missing_before;
            if chunk_missing {
                self.last_prefetch_pos = i64::MIN;
            }
            let limit = filled.min(out.len().saturating_sub(done));
            if PRE_AMP {
                silence(out, done + limit..done + n);
            }
            if limit > 0
                && !silent
                && !muted
                && (chunk_missing
                    || self.has_flag(FLAG_WAS_MISSING)
                    || self.missing_declick_left > 0)
            {
                let buf = if PRE_AMP {
                    out.get_mut(done..done + limit)
                } else if let Some((WindowBuf::Scratch, off)) = unity_src {
                    scratch.window.get_mut(off..off + limit)
                } else {
                    scratch.raw.get_mut(..limit)
                };
                if let Some(buf) = buf {
                    self.apply_missing_declick(buf, chunk_missing);
                }
            }
            if !PLAIN && limit > 0 && !silent {
                insert(
                    VoiceStage::PreAmp,
                    scratch.raw.get_mut(..limit).unwrap_or_default(),
                );
            }
            let fill_const_amp =
                |gm: &mut Option<PreAmpGain>, amp: &mut [[f32; 2]], g: [f32; 2], k: usize| {
                    if k == n && (gm.is_none() || *gm == Some(PreAmpGain::Const(g))) {
                        *gm = Some(PreAmpGain::Const(g));
                    } else {
                        promote_amp(gm, amp, done);
                        if let Some(a) = amp.get_mut(done..done + k) {
                            a.fill(g);
                        }
                        silence(amp, done + k..done + n);
                    }
                };
            if silent {
                if PRE_AMP {
                    fill_const_amp(&mut gain_mode, amp_out, [0.0, 0.0], n);
                }
                let skipped = limit > 0 && self.settled() && self.env.skip_sustain(limit);
                if skipped {
                    self.silent_tail = 0;
                }
                for _ in 0..if skipped { 0 } else { limit } {
                    self.env.tick();
                    self.fade.next();
                    self.tick_lags();
                    smooth_gain_matrix(&mut self.gain, self.target, self.gain_smooth);
                    if self.env.is_off() || self.fade.ended() {
                        alive = false;
                        break;
                    }
                    self.silent_tail = 0;
                }
            } else if muted {
                if !self.has_flag(FLAG_WAS_MISSING) {
                    self.missing_declick_left = self
                        .missing_declick_left
                        .saturating_sub(limit.min(usize::from(u16::MAX)) as u16);
                }
                alive &= self.advance_muted(limit, releasing);
            } else if POST {
                alive &= self.render_post_amp_chunk(
                    scratch,
                    out,
                    (done, limit),
                    (releasing, chunk_missing),
                    &mut insert,
                );
            } else if let Some(held) = self.env.held().filter(|_| !releasing && self.settled()) {
                let (level, gain) = (held * self.fade.level() * self.lagged_product(), self.gain);
                let count = if PRE_AMP {
                    fill_const_amp(
                        &mut gain_mode,
                        amp_out,
                        [
                            (gain[0][0] + gain[0][1]) * level,
                            (gain[1][0] + gain[1][1]) * level,
                        ],
                        limit,
                    );
                    limit
                } else {
                    let src = Self::chunk_src(self.ahead.as_slice(), scratch, unity_src, limit);
                    let dst = out.get_mut(done..done + src.len()).unwrap_or_default();
                    if gain[0][1] == 0.0 && gain[1][0] == 0.0 {
                        let (gl, gr) = (gain[0][0] * level, gain[1][1] * level);
                        #[cfg(not(feature = "trace"))]
                        kontra_dsp_core::simd::mix_scaled_stereo(dst, src, gl, gr);
                        #[cfg(feature = "trace")]
                        for (frame, &[l, r]) in dst.iter_mut().zip(src.iter()) {
                            let (left, right) = (l * gl, r * gr);
                            self.last_peak = self.last_peak.max(left.abs()).max(right.abs());
                            frame[0] += left;
                            frame[1] += right;
                        }
                    } else {
                        for (frame, &[l, r]) in dst.iter_mut().zip(src.iter()) {
                            let (left, right) = apply_matrix(gain, l * level, r * level);
                            record_peak!(self, left, right);
                            frame[0] += left;
                            frame[1] += right;
                        }
                    }
                    src.len()
                };
                if count > 0 {
                    self.env.skip_sustain(count);
                    self.silent_tail = 0;
                }
            } else if cfg!(not(feature = "trace"))
                && self.fade_and_lags_settled()
                && self.gain == self.target
                && !releasing
                && self.gain[0][1] == 0.0
                && self.gain[1][0] == 0.0
            {
                #[cfg(not(feature = "trace"))]
                {
                    let ls = self.fade.level() * self.lagged_product();
                    let (gl, gr) = (self.gain[0][0] * ls, self.gain[1][1] * ls);
                    let (written, ended) = if PRE_AMP {
                        promote_amp(&mut gain_mode, amp_out, done);
                        let (w, e) = amp_out
                            .get_mut(done..done + limit)
                            .map_or((0, false), |a| self.env.fill_stereo_diag(a, gl, gr));
                        silence(amp_out, done + w..done + n);
                        (w, e)
                    } else {
                        let src = Self::chunk_src(self.ahead.as_slice(), scratch, unity_src, limit);
                        self.env.mix_stereo_diag(
                            out.get_mut(done..done + src.len()).unwrap_or_default(),
                            src,
                            gl,
                            gr,
                        )
                    };
                    if ended {
                        alive = false;
                    }
                    if written > 0 {
                        self.silent_tail = 0;
                    }
                }
            } else if cfg!(not(feature = "trace"))
                && let Some(held) = self.env.held().filter(|_| {
                    !releasing
                        && self.fade_and_lags_settled()
                        && self.gain[0][1] == 0.0
                        && self.gain[1][0] == 0.0
                        && self.target[0][1] == 0.0
                        && self.target[1][0] == 0.0
                })
            {
                let (level, cur, tgt, c) = (
                    held * self.fade.level() * self.lagged_product(),
                    [self.gain[0][0], self.gain[1][1]],
                    [self.target[0][0], self.target[1][1]],
                    self.gain_smooth,
                );
                let (gl, gr, count) = if PRE_AMP {
                    promote_amp(&mut gain_mode, amp_out, done);
                    let (gl, gr) = amp_out
                        .get_mut(done..done + limit)
                        .map_or((cur[0], cur[1]), |a| {
                            kontra_dsp_core::simd::fill_smooth_diag_amp_simd(a, cur, tgt, c, level)
                        });
                    silence(amp_out, done + limit..done + n);
                    (gl, gr, limit)
                } else {
                    let src = Self::chunk_src(self.ahead.as_slice(), scratch, unity_src, limit);
                    let (gl, gr) = kontra_dsp_core::simd::mix_smooth_diag_stereo_simd(
                        out.get_mut(done..done + src.len()).unwrap_or_default(),
                        src,
                        cur,
                        tgt,
                        c,
                        level,
                    );
                    (gl, gr, src.len())
                };
                (self.gain[0][0], self.gain[1][1]) = (gl, gr);
                if count > 0 {
                    self.env.skip_sustain(count);
                    self.silent_tail = 0;
                }
            } else {
                if PRE_AMP {
                    promote_amp(&mut gain_mode, amp_out, done);
                }
                alive &= self.render_env_chunk_fallback::<PRE_AMP>(
                    scratch,
                    (out, amp_out),
                    unity_src,
                    (done, limit, n),
                    (releasing, chunk_missing),
                );
            }
            let pos_before = self.at(0);
            self.elapsed += n as u64;
            let ended = if silent && self.has_flag(FLAG_SOURCE_ENGINE) {
                let (delta, speed, cold) = (self.at(0) - pos_before, self.speed, &mut *self.cold);
                let loops = match self.loop_count {
                    0 => &[][..],
                    1 => std::slice::from_ref(&self.loop0),
                    _ => cold.loops.as_slice(),
                };
                cold.source_engine.advance_silent(
                    region,
                    loops,
                    released.is_some(),
                    n,
                    (delta, speed, cold.rate_ratio),
                )
            } else {
                !synth
                    && (!custom_mode || silent)
                    && region.finished_with(self.loops_slice(), self.at(0), released)
            };
            alive &= !ended;
            done += n;
        }
        let total = out.len();
        if PRE_AMP && done < total {
            silence(out, done..total);
            if gain_mode.is_some() {
                promote_amp(&mut gain_mode, amp_out, done);
                silence(amp_out, done..total);
            }
        }
        (alive, gain_mode.unwrap_or(PreAmpGain::Const([0.0, 0.0])))
    }

    #[inline(never)]
    fn preroll(
        &mut self,
        scratch: &mut Scratch,
        client: &StreamClient,
        region: &Region,
        insert: &mut impl FnMut(VoiceStage, &mut [[f32; 2]]),
    ) {
        let (step, now, missing) = (self.step(), self.at(0), self.missing);
        let frames = PREROLL.min((now / step).max(0.0) as usize);
        let (fit, mut done) = (fit_frames(step).min(SCRATCH), 0);
        while done < frames {
            let n = fit.min(frames - done);
            let filled = self.read_window(
                scratch,
                client,
                region,
                n,
                ((now - step * (frames - done) as f64, 0, step), Ramp::NONE),
                None,
            );
            let Some(raw) = scratch.raw.get_mut(..filled).filter(|r| !r.is_empty()) else {
                break;
            };
            insert(VoiceStage::PreAmp, raw);
            done += n;
        }
        self.missing = missing;
    }

    #[inline(never)]
    fn read_stretched(
        &mut self,
        scratch: &mut Scratch,
        client: &StreamClient,
        region: &Region,
        n: usize,
    ) -> usize {
        let (at, step, grain_len) = (
            self.at(0),
            self.step(),
            stretch_grain_len(self.sample_rate as u32),
        );
        let half_grain = grain_len / 2;
        if self.cold.grain % grain_len == half_grain {
            let h1 = self.cold.heads[1];
            self.cold.heads[0] = self.restart_at(scratch, client, region, (h1, at, step));
        }
        if self.cold.grain.is_multiple_of(grain_len) {
            let h0 = self.cold.heads[0];
            self.cold.heads[1] = self.restart_at(scratch, client, region, (h0, at, step));
        }
        let (h0, h1) = (self.cold.heads[0], self.cold.heads[1]);
        let a = self.read_window(
            scratch,
            client,
            region,
            n,
            ((h0, 0, step), Ramp::NONE),
            None,
        );
        if let (Some(head), Some(raw)) = (scratch.head.get_mut(..a), scratch.raw.get(..a)) {
            head.copy_from_slice(raw);
        }
        let filled = a.min(self.read_window(
            scratch,
            client,
            region,
            n,
            ((h1, 0, step), Ramp::NONE),
            None,
        ));
        let (grain, inv_grain) = (self.cold.grain, 1.0 / grain_len as f32);
        for (i, (b, a)) in scratch
            .raw
            .iter_mut()
            .zip(scratch.head.iter())
            .take(filled)
            .enumerate()
        {
            let w = 1.0
                - (2.0 * ((grain + half_grain + i as u64) % grain_len) as f32 * inv_grain - 1.0)
                    .abs();
            *b = [w * a[0] + (1.0 - w) * b[0], w * a[1] + (1.0 - w) * b[1]];
        }
        for h in &mut self.cold.heads {
            *h += n as f64 * step;
        }
        self.cold.grain += n as u64;
        filled
    }

    fn restart_at(
        &mut self,
        scratch: &mut Scratch,
        client: &StreamClient,
        region: &Region,
        (other, at, step): (f64, f64, f64),
    ) -> f64 {
        let stride = ((align::SPAN + 2 * align::MIN_RADIUS + 4) as f64 * step
            / (SCRATCH - 4) as f64)
            .ceil()
            .max(1.0);
        let a_step = step * stride;
        let mono_fit = (((SCRATCH - 4) as f64 / a_step.max(1e-6)).floor() as usize).max(1);
        let radius = align::RADIUS.min(mono_fit.saturating_sub(align::SPAN + 4) / 2);
        if radius < align::MIN_RADIUS {
            return at;
        }
        let (missing, mut template, mut candidates) =
            (self.missing, [0.0; align::SPAN], [0.0; align::CANDIDATES]);
        let shift = if self.read_mono(scratch, client, region, (other, a_step), &mut template)
            && let Some(template) = align::Template::new(&template)
            && let Some(candidates) = candidates.get_mut(..align::SPAN + 2 * radius)
            && self.read_mono(
                scratch,
                client,
                region,
                (at - radius as f64 * a_step, a_step),
                candidates,
            ) {
            align::best_shift(&template, candidates, radius)
        } else {
            0
        };
        self.missing = missing;
        at + shift as f64 * a_step
    }

    #[inline(always)]
    fn window_slice<'a>(
        ahead: &'a [[f32; 2]],
        scratch_window: &'a [[f32; 2]],
        buf: WindowBuf,
        span: usize,
    ) -> &'a [[f32; 2]] {
        match buf {
            WindowBuf::Ahead(from) => ahead.get(from..from + span),
            WindowBuf::Scratch => scratch_window.get(..span),
        }
        .unwrap_or_default()
    }

    #[inline(never)]
    #[cold]
    fn settle_offline_slow(
        &mut self,
        client: &StreamClient,
        region: &Region,
        lo: i64,
        len: usize,
        step: f64,
    ) {
        region.runs_with(
            self.loops_slice(),
            lo,
            len,
            self.released_opt(),
            |_, run| {
                prefetch_run(&region.sample, client, run, 0, step);
            },
        );
        if !client.settle(std::time::Duration::from_secs(5)) {
            self.cold.offline_wait_timeouts += 1;
        }
    }

    fn read_mono(
        &mut self,
        scratch: &mut Scratch,
        client: &StreamClient,
        region: &Region,
        (base, step): (f64, f64),
        out: &mut [f32],
    ) -> bool {
        let Some((buf, lo, span)) = self.prepare_window(
            scratch,
            client,
            region,
            out.len(),
            ((base, 0, step), Ramp::NONE, None),
        ) else {
            return false;
        };
        let window = Self::window_slice(self.ahead.as_slice(), &scratch.window, buf, span);
        for (i, v) in out.iter_mut().enumerate() {
            let x = base + step * i as f64 - lo as f64;
            let b = x.floor();
            let Some(&[y0, y1]) = usize::try_from(b as i64)
                .ok()
                .and_then(|b| window.get(b..b + 2))
            else {
                return false;
            };
            let (y0, y1) = (y0[0] + y0[1], y1[0] + y1[1]);
            *v = 0.5 * (y0 + (y1 - y0) * (x - b) as f32);
        }
        true
    }

    #[inline(always)]
    fn read_ahead(
        &mut self,
        scratch: &mut Scratch,
        client: &StreamClient,
        region: &Region,
        lo: i64,
        span: usize,
    ) -> Option<usize> {
        let key = self.released;
        if self.ahead_len > 0
            && self.ahead_key == key
            && lo >= self.ahead_lo
            && lo + span as i64 <= self.ahead_lo + i64::from(self.ahead_len)
        {
            return Some((lo - self.ahead_lo) as usize);
        }
        self.read_ahead_miss(scratch, client, region, lo, span, key)
    }

    #[inline(never)]
    fn read_ahead_miss(
        &mut self,
        scratch: &mut Scratch,
        client: &StreamClient,
        region: &Region,
        lo: i64,
        span: usize,
        key: u64,
    ) -> Option<usize> {
        if span > AHEAD
            || self.mode != RenderMode::Live
            || self.speed != 1.0
            || (self.has_flag(FLAG_AHEAD_RETRY) && lo < self.cold.ahead_retry)
        {
            return None;
        }
        let missing = self.fill_window_into(
            region,
            client,
            lo,
            (key != NO_FRAME).then_some(key),
            &mut scratch.partner,
            None,
        );
        if missing != 0 {
            self.ahead_len = 0;
            self.cold.ahead_retry = lo + (AHEAD / 4) as i64;
            self.flags |= FLAG_AHEAD_RETRY | FLAG_COLD_DIRTY;
            return None;
        }
        (self.ahead_lo, self.ahead_len, self.ahead_key) = (lo, AHEAD as u16, key);
        Some(0)
    }

    #[inline]
    fn prepare_window(
        &mut self,
        scratch: &mut Scratch,
        client: &StreamClient,
        region: &Region,
        n: usize,
        (cur, ramp, bank): ((f64, u64, f64), Ramp, Option<&'static resample::SincBank>),
    ) -> Option<(WindowBuf, i64, usize)> {
        let (lo, span) = window_span_with_bank(n, cur, ramp, bank, self.interpolation);
        let span = span.min(SCRATCH);
        if let Some(from) = self.read_ahead(scratch, client, region, lo, span) {
            return Some((WindowBuf::Ahead(from), lo, span));
        }
        if self.mode == RenderMode::Offline {
            self.settle_offline_slow(client, region, lo, span, ramp.step_at(cur.2, cur.1));
        }
        let window = scratch.window.get_mut(..span)?;
        let missing = self.fill_window_into(
            region,
            client,
            lo,
            self.released_opt(),
            &mut scratch.partner,
            Some(window),
        );
        self.missing += u64::from(missing);
        Some((WindowBuf::Scratch, lo, span))
    }

    fn read_window(
        &mut self,
        scratch: &mut Scratch,
        client: &StreamClient,
        region: &Region,
        n: usize,
        (cursor, ramp): ((f64, u64, f64), Ramp),
        raw_dst: Option<&mut [[f32; 2]]>,
    ) -> usize {
        let bank = (self.interpolation == SampleInterpolation::Native
            && ramp.per_frame == 0.0
            && cursor.2 > 1.0)
            .then(|| resample::SincBank::of(cursor.2))
            .flatten();
        let Some((buf, lo, span)) =
            self.prepare_window(scratch, client, region, n, (cursor, ramp, bank))
        else {
            return 0;
        };
        let window = Self::window_slice(self.ahead.as_slice(), &scratch.window, buf, span);
        interpolate_window(
            window,
            raw_dst.unwrap_or(&mut scratch.raw),
            lo,
            n,
            cursor,
            ramp,
            bank,
            &mut scratch.exact_rows,
            self.interpolation,
        )
    }
}

impl Voice {
    #[must_use]
    pub fn allocate() -> Self {
        Self::allocate_with_granular(true)
    }

    #[must_use]
    pub fn allocate_with_granular(with_granular: bool) -> Self {
        resample::init();
        let _ = LazyLock::force(&RETIRED_PAYLOADS);
        let cold = Box::new(VoiceCold {
            loops: Loops::new(),
            mix: None,
            table: None,
            osc: None,
            granular_state: with_granular
                .then(|| Box::new(Granular::new(GranularSpec::default(), DEFAULT_RATE))),
            source_hook: None,
            source_engine: SourceModeEngine::allocate(),
            synth_work: SynthWorkBuf::allocate(),
            decoded_blend: kontra_stream::Decoded::new(),
            heads: [0.0; 2],
            grain: 0,
            rate_ratio: 1.0,
            offline_wait_timeouts: 0,
            ahead_retry: i64::MIN,
            life_release_frame: None,
        });
        Self {
            region: None,
            core: VoiceCore {
                loop0: Loop::default(),
                loop_count: 0,
                interpolation: SampleInterpolation::Native,
                mode: RenderMode::Live,
                flags: 0,
                ahead_len: 0,
                missing_declick_left: 0,
                missing_declick_total: missing_declick_frames(DEFAULT_RATE),
                anchor: 0.0,
                elapsed: 0,
                step: 1.0,
                ramp: Ramp::NONE,
                gain: [[0.0; 2]; 2],
                target: [[0.0; 2]; 2],
                gain_smooth: gain_smooth_coef(DEFAULT_RATE),
                sample_rate: DEFAULT_RATE as f32,
                lagged: [1.0; LAGS],
                lag: [Lag::NONE; LAGS],
                env: Envelope::new(Ahdsr::GATE),
                fade: Fade::NONE,
                life: Life::Held,
                decoded_main: kontra_stream::Decoded::new(),
                ahead: Box::new([[0.0; 2]; AHEAD]),
                ahead_lo: 0,
                ahead_key: NO_FRAME,
                released: NO_FRAME,
                missing: 0,
                speed: 1.0,
                loop_tune: 1.0,
                silent_tail: 0,
                #[cfg(feature = "trace")]
                last_peak: 0.0,
                last_prefetch_pos: i64::MIN,
                last_prefetch_released: NO_FRAME,
                cold,
            },
        }
    }

    pub fn set_sample_rate(&mut self, rate: u32) {
        self.core.sample_rate = rate.max(1) as f32;
        self.core.gain_smooth = gain_smooth_coef(rate);
        self.core.missing_declick_total = missing_declick_frames(rate);
    }

    pub fn start(&mut self, start: VoiceStart) {
        let c = &mut self.core;
        (
            c.ahead_len,
            c.missing_declick_left,
            c.last_prefetch_pos,
            c.last_prefetch_released,
        ) = (0, 0, i64::MIN, NO_FRAME);
        (c.anchor, c.elapsed, c.step, c.ramp) = (0.0, 0, clamp_step(start.step), Ramp::NONE);
        (c.gain, c.target, c.lagged, c.lag) =
            (start.gain, start.gain, start.lag.map(|l| l.gain), start.lag);
        c.env = Envelope::new(start.envelope);
        c.fade = match start.fade {
            Some((FadeTarget::Hold(level), ..)) if level > 0.0 => Fade::SILENT,
            _ => Fade::NONE,
        };
        (
            c.life,
            c.released,
            c.missing,
            c.loop_tune,
            c.silent_tail,
            c.interpolation,
        ) = (Life::Held, NO_FRAME, 0, 1.0, 0, SampleInterpolation::Native);
        c.speed = if start.speed.is_finite() {
            start.speed.clamp(0.0, MAX_SPEED)
        } else {
            1.0
        };
        #[cfg(feature = "trace")]
        {
            c.last_peak = 0.0;
        }
        let loops = start.region.loops_slice();
        let need_cold = (c.flags & (COLD_ACTIVE_MASK | FLAG_AHEAD_RETRY | FLAG_COLD_DIRTY)) != 0
            || c.loop_count > 1
            || loops.len() > 1
            || start.mix.is_some()
            || start.region.mix.is_some()
            || start.region.table.is_some()
            || start.oscillator.is_some()
            || start.granular.is_some()
            || c.speed != 1.0;
        if need_cold {
            c.start_cold(&start);
        } else if let Some(&l) = loops.first() {
            (c.loop0, c.loop_count) = (l, 1);
            apply_loop_shift(
                std::slice::from_mut(&mut c.loop0),
                &start.region,
                start.loop_shift,
            );
            c.flags = if (c.loop0.tune_ratio - 1.0).abs() > 1e-6 {
                FLAG_HAS_TUNED_LOOP
            } else {
                0
            };
        } else {
            (c.loop_count, c.flags) = (0, 0);
        }
        if let Some((target, frames, curve)) = start.fade {
            self.fade_along(target, frames, curve);
        }
        if let Some(prev) = self.region.replace(start.region) {
            retire_region(prev);
        }
    }

    pub fn retrigger(&mut self, start: VoiceStart) {
        let (prev_env, prev_gain, prev_lagged, prev_fade) = (
            self.core.env,
            self.core.gain,
            self.core.lagged,
            self.core.fade,
        );
        let (active, envelope, has_fade) = (self.is_active(), start.envelope, start.fade.is_some());
        self.start(start);
        if active {
            (self.core.env, self.core.gain, self.core.lagged) = (prev_env, prev_gain, prev_lagged);
            self.core.env.retrigger(envelope);
            if !has_fade {
                self.core.fade = prev_fade;
            }
        }
    }

    pub fn set_release_frames(&mut self, frames: u32) {
        self.core.env.set_release(frames);
    }
    pub fn release(&mut self) {
        if self.core.released == NO_FRAME {
            self.core.released = self.core.at(0) as u64;
        }
        self.core.last_prefetch_pos = i64::MIN;
        self.core.env.release();
    }
    pub fn key_up(&mut self, now: u64, key_up: KeyUp) {
        self.core.cold.life_release_frame = (key_up == KeyUp::Release).then(|| {
            self.release();
            now
        });
        if self.core.life != Life::Ending {
            self.core.life = Life::Released;
        }
    }
    pub fn end_by_release(&mut self, now: u64) -> bool {
        let (first, at) = (!self.is_ending(), self.released_at().unwrap_or(now));
        if self.core.released == NO_FRAME {
            self.core.released = self.core.at(0) as u64;
        }
        self.core.last_prefetch_pos = i64::MIN;
        self.core.env.force_release();
        self.core.cold.life_release_frame = Some(at);
        self.core.life = Life::Ending;
        first
    }
    pub fn fade(&mut self, target: FadeTarget, frames: u32) -> bool {
        self.fade_along(target, frames, FadeCurve::Linear)
    }
    pub fn fade_along(&mut self, target: FadeTarget, frames: u32, curve: FadeCurve) -> bool {
        self.core.fade.start(target, frames, curve);
        let first = target == FadeTarget::End && !self.is_ending();
        if target == FadeTarget::End {
            self.core.cold.life_release_frame = self.released_at();
            self.core.life = Life::Ending;
        }
        first
    }
    #[must_use]
    pub fn is_released(&self) -> bool {
        self.core.life == Life::Released
    }
    #[must_use]
    pub fn is_ending(&self) -> bool {
        self.core.life == Life::Ending
    }
    #[must_use]
    pub fn released_at(&self) -> Option<u64> {
        (self.core.life != Life::Held)
            .then_some(self.core.cold.life_release_frame)
            .flatten()
    }
    pub fn kill(&mut self) {
        if let Some(region) = self.region.take() {
            retire_region(region);
        }
        self.core.clear_payload();
    }
    pub fn set_speed(&mut self, speed: f64) {
        let clamped = if speed.is_finite() {
            speed.clamp(0.0, MAX_SPEED)
        } else {
            1.0
        };
        self.core.speed = clamped;
        if clamped != 1.0 {
            self.core.flags |= FLAG_COLD_DIRTY;
        }
    }
    pub fn set_reverse(&mut self, reverse: bool) {
        let Some(region) = self.region.as_mut() else {
            return;
        };
        if region.reverse == reverse {
            return;
        }
        let span = region.end.saturating_sub(region.start) as f64;
        if span > 1.0 && self.core.anchor > 0.0 && self.core.anchor < span {
            self.core.anchor = (span - 1.0 - self.core.anchor).clamp(0.0, span - 1.0);
        }
        region.reverse = reverse;
        self.core.last_prefetch_pos = i64::MIN;
        self.core.ahead_len = 0;
        self.core.set_flag(FLAG_AHEAD_RETRY, false);
    }
    pub fn set_rate_ratio(&mut self, ratio: f64) {
        self.core.cold.rate_ratio = if ratio.is_finite() && ratio > 0.0 {
            ratio.clamp(0.05, 16.0)
        } else {
            1.0
        };
        self.core.flags |= FLAG_COLD_DIRTY;
    }
    pub fn set_source_hook(&mut self, hook: Option<(SourceHookFn, HookState)>) {
        self.core.set_flag(FLAG_HAS_HOOK, hook.is_some());
        self.core.cold.source_hook = hook;
    }
    pub fn set_sample_interpolation(&mut self, interpolation: SampleInterpolation) {
        self.core.interpolation = interpolation;
    }
    pub fn source_hook(&self) -> Option<&HookState> {
        self.core
            .has_flag(FLAG_HAS_HOOK)
            .then(|| self.core.cold.source_hook.as_ref().map(|(_, s)| s))
            .flatten()
    }
    pub fn source_hook_mut(&mut self) -> Option<&mut HookState> {
        self.core
            .has_flag(FLAG_HAS_HOOK)
            .then(|| self.core.cold.source_hook.as_mut().map(|(_, s)| s))
            .flatten()
    }
    pub fn configure_source_mode(&mut self, spec: Option<&SourceModeSpec>) {
        self.core.cold.source_engine.configure(spec);
        let active = self.core.cold.source_engine.is_active();
        self.core.set_flag(FLAG_SOURCE_ENGINE, active);
    }
    pub fn update_source_mode(&mut self, spec: Option<&SourceModeSpec>) {
        self.core.cold.source_engine.update_params(spec);
        let active = self.core.cold.source_engine.is_active();
        self.core.set_flag(FLAG_SOURCE_ENGINE, active);
    }
    pub fn configure_beat_machine(&mut self, spec: &BeatMachineSpec) {
        self.core.cold.source_engine.configure_beat_machine(spec);
        self.core.set_flag(FLAG_SOURCE_ENGINE, true);
    }
    pub fn update_beat_machine(&mut self, spec: &BeatMachineSpec) {
        self.core.cold.source_engine.update_beat_machine(spec);
        self.core.set_flag(FLAG_SOURCE_ENGINE, true);
    }
    #[must_use]
    pub fn source_mode_phase(&self) -> f64 {
        if self.core.has_flag(FLAG_SOURCE_ENGINE) {
            self.core.cold.source_engine.grain_phase()
        } else {
            0.0
        }
    }
    pub fn set_source_mode_phase(&mut self, phase: f64) {
        if self.core.has_flag(FLAG_SOURCE_ENGINE) {
            self.core.cold.source_engine.set_grain_phase(phase);
        }
    }
    #[must_use]
    #[inline(always)]
    pub fn is_source_mode_active(&self) -> bool {
        self.core.has_flag(FLAG_SOURCE_ENGINE)
    }
    pub fn source_mode_engine_mut(&mut self) -> Option<&mut SourceModeEngine> {
        self.core
            .has_flag(FLAG_SOURCE_ENGINE)
            .then_some(&mut *self.core.cold.source_engine)
    }
    pub fn set_tempo_bpm(&mut self, bpm: f64) {
        if self.core.has_flag(FLAG_SOURCE_ENGINE) {
            self.core.cold.source_engine.set_tempo_bpm(bpm);
        }
    }
    #[must_use]
    pub fn base_step(&self) -> f64 {
        self.core.ramp.step_at(self.core.step, self.core.elapsed)
    }
    pub fn ramp_step_to(&mut self, to: f64, frames: u32) {
        let (cur, target) = (self.base_step(), clamp_step(to));
        if frames == 0 || (target - cur).abs() <= 1e-12 {
            self.set_step(target);
        } else {
            self.set_step_ramp(cur, target, frames);
        }
    }
    pub fn set_step(&mut self, step: f64) {
        (
            self.core.anchor,
            self.core.elapsed,
            self.core.step,
            self.core.last_prefetch_pos,
            self.core.ramp,
        ) = (self.core.at(0), 0, clamp_step(step), i64::MIN, Ramp::NONE);
    }
    pub fn set_step_ramp(&mut self, from: f64, to: f64, frames: u32) {
        self.set_step(from);
        if frames > 0 {
            self.core.ramp = Ramp {
                per_frame: (clamp_step(to) - self.core.step) / f64::from(frames),
                frames: u64::from(frames),
            };
        }
    }
    pub fn set_gain(&mut self, gain: Gain) {
        self.core.target = gain;
    }
    pub fn set_lag(&mut self, lag: Lags) {
        self.core.lag = lag;
    }
    pub fn set_mix(&mut self, mix: Mix) {
        if self.region.is_some() && self.core.mix_ref() != Some(&mix) {
            self.core.cold.mix = Some(mix);
            self.core.ahead_len = 0;
            self.core.cold.ahead_retry = self.core.at(0) as i64 + (AHEAD / 4) as i64;
            self.core.flags |= FLAG_HAS_MIX | FLAG_AHEAD_RETRY | FLAG_COLD_DIRTY;
        }
    }
    pub fn set_read(&mut self, read: Read) {
        if self.core.has_flag(FLAG_HAS_TABLE)
            && let Some(table) = self.core.cold.table.as_mut()
        {
            table.read = read;
        }
    }
    #[must_use]
    pub fn wavetable_position(&self) -> Option<f32> {
        self.core
            .has_flag(FLAG_HAS_TABLE)
            .then(|| self.core.cold.table.as_ref().map(|t| t.read.position))
            .flatten()
    }
    pub fn update_envelope(&mut self, settings: Ahdsr) {
        self.core.env.update_params(settings);
    }
    #[must_use]
    pub fn current_gain(&self) -> Gain {
        let level =
            self.core.lagged_product() * self.core.env.output_gain() * self.core.fade.level();
        self.core.gain.map(|row| row.map(|g| g * level))
    }
    #[must_use]
    pub fn target_gain(&self) -> Gain {
        let lagged: f32 = self.core.lag.iter().map(|l| l.gain).product();
        self.core.target.map(|row| row.map(|g| g * lagged))
    }
    #[must_use]
    #[inline(always)]
    pub fn is_active(&self) -> bool {
        self.region.is_some()
    }
    #[must_use]
    pub fn envelope_stage(&self) -> &'static str {
        self.core.env.stage_name()
    }
    pub fn envelope_level(&self) -> f32 {
        self.core.env.level()
    }
    #[cfg(feature = "trace")]
    #[must_use]
    pub fn last_peak(&self) -> f32 {
        self.core.last_peak
    }
    pub fn set_render_mode(&mut self, mode: RenderMode) {
        self.core.mode = mode;
    }
    #[must_use]
    pub fn offline_wait_timeouts(&self) -> u64 {
        self.core.cold.offline_wait_timeouts
    }
    #[must_use]
    pub fn missing_frames(&self) -> u64 {
        self.core.missing
    }
    #[must_use]
    #[inline(always)]
    pub fn is_culled(&self) -> bool {
        self.core.has_flag(FLAG_CULLED)
    }
    #[must_use]
    pub fn step(&self) -> f64 {
        self.core.step()
    }
    #[must_use]
    pub fn position(&self) -> f64 {
        self.core.at(0)
    }
    #[must_use]
    pub fn sample_frame(&self, region: &Region) -> Option<u64> {
        let loops = if self.region.is_some() {
            self.core.loops_slice()
        } else {
            region.loops_slice()
        };
        region
            .locate_with(
                loops,
                self.core.at(0).max(0.) as u64,
                self.core.released_opt(),
            )
            .map(|r| r.first)
    }

    pub fn render(
        &mut self,
        scratch: &mut Scratch,
        client: &StreamClient,
        now: u64,
        out: &mut [[f32; 2]],
    ) {
        self.render_inner::<false, true, false>(scratch, client, now, out, &mut [], |_, _| {});
    }
    pub fn render_through(
        &mut self,
        scratch: &mut Scratch,
        client: &StreamClient,
        now: u64,
        out: &mut [[f32; 2]],
        mut insert: impl FnMut(&mut [[f32; 2]]),
    ) {
        self.render_inner::<false, false, false>(
            scratch,
            client,
            now,
            out,
            &mut [],
            |stage, io| {
                if stage == VoiceStage::PreAmp {
                    insert(io);
                }
            },
        );
    }
    pub fn render_pre_amp(
        &mut self,
        scratch: &mut Scratch,
        client: &StreamClient,
        now: u64,
        raw_out: &mut [[f32; 2]],
        amp_out: &mut [[f32; 2]],
    ) -> PreAmpGain {
        let total = raw_out.len().min(amp_out.len());
        let (Some(raw), Some(amp)) = (raw_out.get_mut(..total), amp_out.get_mut(..total)) else {
            return PreAmpGain::Const([0.0, 0.0]);
        };
        self.render_inner::<false, true, true>(scratch, client, now, raw, amp, |_, _| {})
    }
    pub fn render_through_stages(
        &mut self,
        scratch: &mut Scratch,
        client: &StreamClient,
        now: u64,
        out: &mut [[f32; 2]],
        insert: impl FnMut(VoiceStage, &mut [[f32; 2]]),
    ) {
        self.render_inner::<true, false, false>(scratch, client, now, out, &mut [], insert);
    }

    #[inline]
    fn render_inner<const POST: bool, const PLAIN: bool, const PRE_AMP: bool>(
        &mut self,
        scratch: &mut Scratch,
        client: &StreamClient,
        now: u64,
        out: &mut [[f32; 2]],
        amp_out: &mut [[f32; 2]],
        insert: impl FnMut(VoiceStage, &mut [[f32; 2]]),
    ) -> PreAmpGain {
        let Some(region) = self.region.as_ref() else {
            if PRE_AMP {
                out.fill([0.0; 2]);
            }
            return PreAmpGain::Const([0.0, 0.0]);
        };
        let (alive, gm) = self.core.render_with_region::<POST, PLAIN, PRE_AMP>(
            region,
            scratch,
            client,
            now,
            (out, amp_out),
            insert,
        );
        if !alive {
            std::hint::cold_path();
            if let Some(region) = self.region.take() {
                retire_region(region);
            }
            self.core.clear_payload();
        }
        gm
    }
}

fn apply_loop_shift(loops: &mut [Loop], r: &Region, shift: [f32; 2]) {
    if shift != [0.0, 0.0] {
        zone::shift_loops(loops, r.sample.frames(), r.start, r.end, shift[0], shift[1]);
    }
}
fn silence(buf: &mut [[f32; 2]], range: std::ops::Range<usize>) {
    buf.get_mut(range).unwrap_or_default().fill([0.0; 2]);
}
fn clamp_step(step: f64) -> f64 {
    if step.is_finite() {
        step.clamp(1.0 / 1024.0, MAX_STEP)
    } else {
        1.0
    }
}
#[cfg(test)]
mod bench_64_tests {
    use super::*;
    use kontra_stream::{BlobKey, Encoding, SampleFmt, Source, Store, StoreConfig};
    use std::io;
    use std::sync::Arc;

    struct SineSource(Vec<u8>);
    impl Source for SineSource {
        fn read(&self, first: u64, dst: &mut [u8]) -> io::Result<()> {
            let off = first as usize * 4;
            let src = self.0.get(off..off + dst.len()).unwrap_or_default();
            dst.get_mut(..src.len())
                .unwrap_or_default()
                .copy_from_slice(src);
            Ok(())
        }
    }

    #[test]
    #[ignore = "bench_64"]
    fn bench_unity_64_vs_256_vs_1024() {
        let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
        let frames = 65_536u64;
        let mut raw = Vec::with_capacity(frames as usize * 4);
        for i in 0..frames {
            let v = ((std::f32::consts::TAU * 440.0 * i as f32 / 48_000.0).sin() * 20_000.0) as i16;
            raw.extend_from_slice(&v.to_le_bytes());
            raw.extend_from_slice(&(-v).to_le_bytes());
        }
        let src: Arc<dyn Source> = Arc::new(SineSource(raw));
        let key = BlobKey {
            file: Arc::from("bench64"),
            offset: 0,
            fmt: SampleFmt {
                encoding: Encoding::I16,
                channels: 2,
            },
        };
        #[allow(
            clippy::single_range_in_vec_init,
            reason = "a list of ranges that here holds one range"
        )]
        let pinned = store
            .load(&key, Arc::clone(&src), frames, &[0..frames])
            .unwrap();
        let streamed_key = BlobKey {
            file: Arc::from("bench64-dfd"),
            ..key
        };
        #[allow(
            clippy::single_range_in_vec_init,
            reason = "a list of ranges that here holds one range"
        )]
        let streamed = store.load(&streamed_key, src, frames, &[0..4096]).unwrap();
        let client = store.client();
        for (tag, sample) in [("pinned", pinned), ("streamed-cache", streamed)] {
            let region = Region {
                sample,
                start: 0,
                end: frames,
                loops: Some(Arc::from([Loop {
                    start: 8192,
                    end: 57344,
                    ..Loop::default()
                }])),
                mix: None,
                table: None,
                reverse: false,
            };
            for &blk in &[64usize, 256, 1024] {
                let mut voices: Vec<Voice> = (0..300).map(|_| Voice::allocate()).collect();
                for v in &mut voices {
                    v.start(VoiceStart {
                        region: region.clone(),
                        loop_shift: [0.0; 2],
                        mix: None,
                        read: None,
                        oscillator: None,
                        granular: None,
                        step: 1.0,
                        gain: [[0.5, 0.0], [0.0, 0.5]],
                        lag: [Lag::NONE; LAGS],
                        envelope: Ahdsr::GATE,
                        fade: None,
                        speed: 1.0,
                    });
                }
                let mut scratch = Scratch::allocate();
                let mut out = vec![[0.0f32; 2]; blk];
                // Warm up + settle streamed cache pages past pinned head
                for b in 0..80 {
                    out.fill([0.0; 2]);
                    for v in &mut voices {
                        v.render(&mut scratch, &client, (b * blk) as u64, &mut out);
                    }
                    if b == 0 {
                        client.settle(std::time::Duration::from_secs(2));
                    }
                }
                let blocks = (300 * 256 / blk).max(60);
                let t0 = std::time::Instant::now();
                for b in 0..blocks {
                    out.fill([0.0; 2]);
                    for v in &mut voices {
                        v.render(&mut scratch, &client, ((80 + b) * blk) as u64, &mut out);
                    }
                    std::hint::black_box(&out);
                }
                let ns_f = t0.elapsed().as_nanos() as f64 / (blocks * blk) as f64;
                eprintln!(
                    "{tag:<15} 300v blk={blk:<4} | {ns_f:6.1} ns/f ({:.2} ns/vf)",
                    ns_f / 300.0
                );
            }
        }
    }

    #[test]
    #[allow(clippy::unwrap_used, clippy::expect_used)]
    fn retired_payloads_do_not_drop_on_audio_thread_until_drained() {
        use kontra_stream::{BlobKey, Encoding, MemSource, SampleFmt, Store, StoreConfig};
        use std::sync::Arc;

        crate::drain_retired();
        let mut store = Store::new(StoreConfig::DEFAULT).expect("store");
        let client = store.client();
        let fmt = SampleFmt {
            encoding: Encoding::F32,
            channels: 1,
        };
        let pcm: Vec<u8> = (0..64).flat_map(|_| 0.25f32.to_le_bytes()).collect();
        let key_kill = BlobKey {
            file: Arc::from("retire-kill"),
            offset: 0,
            fmt,
        };
        let src: Arc<dyn Source> = Arc::new(MemSource::new(fmt, pcm));
        let sample_kill = store
            .load(
                &key_kill,
                Arc::clone(&src),
                64,
                std::slice::from_ref(&(0..64)),
            )
            .expect("load sample for kill");
        let loops_kill: Arc<[Loop]> = Arc::from([Loop {
            start: 0,
            end: 32,
            ..Loop::default()
        }]);
        let weak_sample_kill = Arc::downgrade(&sample_kill);
        let weak_loops_kill = Arc::downgrade(&loops_kill);

        let mut voice = Voice::allocate();
        voice.start(VoiceStart {
            region: Region {
                sample: sample_kill,
                start: 0,
                end: 64,
                loops: Some(loops_kill),
                mix: None,
                table: None,
                reverse: false,
            },
            loop_shift: [0.0; 2],
            mix: None,
            read: None,
            oscillator: None,
            granular: None,
            step: 1.0,
            gain: [[1.0, 0.0], [0.0, 1.0]],
            lag: [Lag::NONE; LAGS],
            envelope: Ahdsr::GATE,
            fade: None,
            speed: 1.0,
        });

        // Audio-thread kill must retire Arcs without dropping the last strong reference.
        voice.kill();
        assert_eq!(
            weak_sample_kill.strong_count(),
            1,
            "kill() must not drop Arc<Sample> on audio thread"
        );
        assert_eq!(
            weak_loops_kill.strong_count(),
            1,
            "kill() must not drop Arc<[Loop]> on audio thread"
        );

        // Now test natural voice finish inside `render()`.
        let key_end = BlobKey {
            file: Arc::from("retire-end"),
            offset: 0,
            fmt,
        };
        let sample_end = store
            .load(&key_end, src, 64, std::slice::from_ref(&(0..64)))
            .expect("load sample for finish");
        let weak_sample_end = Arc::downgrade(&sample_end);
        voice.start(VoiceStart {
            region: Region {
                sample: sample_end,
                start: 0,
                end: 16,
                loops: None,
                mix: None,
                table: None,
                reverse: false,
            },
            loop_shift: [0.0; 2],
            mix: None,
            read: None,
            oscillator: None,
            granular: None,
            step: 1.0,
            gain: [[1.0, 0.0], [0.0, 1.0]],
            lag: [Lag::NONE; LAGS],
            envelope: Ahdsr::GATE,
            fade: None,
            speed: 1.0,
        });
        let mut scratch = Scratch::allocate();
        let mut out = [[0.0f32; 2]; 64];
        voice.render(&mut scratch, &client, 0, &mut out);
        assert!(
            !voice.is_active(),
            "16-frame one-shot must finish within 64 frames"
        );
        assert_eq!(
            weak_sample_end.strong_count(),
            1,
            "render() finish must not drop Arc<Sample> on audio thread"
        );

        // Control-thread drain drops all retired payloads off the audio thread.
        crate::drain_retired();
        assert_eq!(weak_sample_kill.strong_count(), 0);
        assert_eq!(weak_loops_kill.strong_count(), 0);
        assert_eq!(weak_sample_end.strong_count(), 0);
    }

    #[test]
    fn render_pre_amp_matches_render_through_and_f64_oracle() {
        use kontra_stream::{BlobKey, Encoding, MemSource, SampleFmt, Source, Store, StoreConfig};
        let mut store = Store::new(StoreConfig::DEFAULT).expect("store");
        let client = store.client();
        let fmt = SampleFmt {
            encoding: Encoding::F32,
            channels: 2,
        };
        let frames = 2048usize;
        let mut pcm = Vec::with_capacity(frames * 8);
        for i in 0..frames {
            let l = (i as f32 * 0.13).sin() * 0.7;
            let r = (i as f32 * 0.19 + 0.5).cos() * 0.6;
            pcm.extend_from_slice(&l.to_le_bytes());
            pcm.extend_from_slice(&r.to_le_bytes());
        }
        let key = BlobKey {
            file: Arc::from("pre-amp-oracle"),
            offset: 0,
            fmt,
        };
        let src: Arc<dyn Source> = Arc::new(MemSource::new(fmt, pcm));
        let sample = store
            .load(
                &key,
                src,
                frames as u64,
                std::slice::from_ref(&(0..frames as u64)),
            )
            .expect("load stereo sample");

        struct Case {
            name: &'static str,
            step: f64,
            init_gain: [[f32; 2]; 2],
            target_gain: [[f32; 2]; 2],
            lag: [Lag; LAGS],
            envelope: Ahdsr,
            release_at: Option<usize>,
            expect_const_first: bool,
        }

        let cases = [
            Case {
                name: "sustain_const_unity",
                step: 1.0,
                init_gain: [[0.8, 0.0], [0.0, 0.6]],
                target_gain: [[0.8, 0.0], [0.0, 0.6]],
                lag: [Lag::NONE; LAGS],
                envelope: Ahdsr::GATE,
                release_at: None,
                expect_const_first: true,
            },
            Case {
                name: "sustain_moving_diag_hermite",
                step: 0.73,
                init_gain: [[0.2, 0.0], [0.0, 0.9]],
                target_gain: [[0.95, 0.0], [0.0, 0.25]],
                lag: [Lag::NONE; LAGS],
                envelope: Ahdsr::GATE,
                release_at: None,
                expect_const_first: false,
            },
            Case {
                name: "attack_release_sinc_moving_diag",
                step: 1.47,
                init_gain: [[0.5, 0.0], [0.0, 0.5]],
                target_gain: [[1.1, 0.0], [0.0, 0.3]],
                lag: [Lag::NONE; LAGS],
                envelope: Ahdsr {
                    attack: 48,
                    hold: 16,
                    decay: 64,
                    sustain: 0.6,
                    release: 96,
                    attack_shape: 0.0,
                    ..Ahdsr::GATE
                },
                release_at: Some(2),
                expect_const_first: false,
            },
            Case {
                name: "cross_coupled_matrix",
                step: 1.0,
                init_gain: [[0.7, 0.2], [-0.15, 0.8]],
                target_gain: [[0.4, -0.1], [0.25, 0.6]],
                lag: [Lag::NONE; LAGS],
                envelope: Ahdsr::GATE,
                release_at: None,
                expect_const_first: false,
            },
        ];

        for case in &cases {
            for &blk in &[1usize, 7, 16, 63, 64, 65, 128, 256, 512] {
                let mut v_opt = Voice::allocate();
                let mut v_ref = Voice::allocate();
                let start_cfg = |s: &Arc<Sample>| VoiceStart {
                    region: Region {
                        sample: Arc::clone(s),
                        start: 0,
                        end: frames as u64,
                        loops: None,
                        mix: None,
                        table: None,
                        reverse: false,
                    },
                    loop_shift: [0.0; 2],
                    mix: None,
                    read: None,
                    oscillator: None,
                    granular: None,
                    step: case.step,
                    gain: case.init_gain,
                    lag: case.lag,
                    envelope: case.envelope,
                    fade: None,
                    speed: 1.0,
                };
                v_opt.start(start_cfg(&sample));
                v_ref.start(start_cfg(&sample));
                v_opt.set_gain(case.target_gain);
                v_ref.set_gain(case.target_gain);

                let mut scratch_opt = Scratch::allocate();
                let mut scratch_ref = Scratch::allocate();
                let mut raw_opt = vec![[0.0f32; 2]; blk];
                let mut amp_opt = vec![[0.0f32; 2]; blk];
                let mut raw_ref = vec![[0.0f32; 2]; blk];
                let mut amp_ref = vec![[0.0f32; 2]; blk];

                for iter in 0..4 {
                    if case.release_at == Some(iter) {
                        v_opt.release();
                        v_ref.release();
                    }
                    raw_opt.fill([0.0; 2]);
                    amp_opt.fill([0.0; 2]);
                    raw_ref.fill([0.0; 2]);
                    amp_ref.fill([0.0; 2]);

                    let mode = v_opt.render_pre_amp(
                        &mut scratch_opt,
                        &client,
                        0,
                        &mut raw_opt,
                        &mut amp_opt,
                    );
                    if iter == 0 && case.expect_const_first {
                        assert!(
                            matches!(mode, PreAmpGain::Const(_)),
                            "{} blk={blk}: expected PreAmpGain::Const on settled sustain",
                            case.name
                        );
                    }
                    let mut ref_pos = 0usize;
                    v_ref.render_through(&mut scratch_ref, &client, 0, &mut amp_ref, |raw| {
                        let m = raw.len();
                        if let Some(dst_slice) = raw_ref.get_mut(ref_pos..ref_pos + m) {
                            dst_slice.copy_from_slice(raw);
                        }
                        ref_pos += m;
                        raw.fill([1.0, 1.0]);
                    });
                    assert_eq!(
                        v_opt.is_active(),
                        v_ref.is_active(),
                        "{} blk={blk} iter={iter}: active",
                        case.name
                    );
                    for j in 0..blk {
                        let Some(&ro) = raw_opt.get(j) else { break };
                        let Some(&rr) = raw_ref.get(j) else { break };
                        let ao = match mode {
                            PreAmpGain::Const(g) => g,
                            PreAmpGain::PerFrame => amp_opt.get(j).copied().unwrap_or([0.0; 2]),
                        };
                        let ar = amp_ref.get(j).copied().unwrap_or([0.0; 2]);
                        let prod_opt = [
                            f64::from(ro[0]) * f64::from(ao[0]),
                            f64::from(ro[1]) * f64::from(ao[1]),
                        ];
                        let prod_ref = [
                            f64::from(rr[0]) * f64::from(ar[0]),
                            f64::from(rr[1]) * f64::from(ar[1]),
                        ];
                        for ((c, (&ro_c, &rr_c)), ((&ao_c, &ar_c), (&po_c, &pr_c))) in ro
                            .iter()
                            .zip(&rr)
                            .enumerate()
                            .zip(ao.iter().zip(&ar).zip(prod_opt.iter().zip(&prod_ref)))
                        {
                            assert!(
                                (f64::from(ro_c) - f64::from(rr_c)).abs() <= 1e-6,
                                "{} blk={blk} iter={iter} j={j} c={c}: raw {ro_c} vs {rr_c}",
                                case.name,
                            );
                            assert!(
                                (f64::from(ao_c) - f64::from(ar_c)).abs() <= 1e-5,
                                "{} blk={blk} iter={iter} j={j} c={c}: amp {ao_c} vs {ar_c}",
                                case.name,
                            );
                            assert!(
                                (po_c - pr_c).abs() <= 1e-5,
                                "{} blk={blk} iter={iter} j={j} c={c}: out {po_c} vs {pr_c}",
                                case.name,
                            );
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn voice_and_voice_start_stay_compact_without_inline_granular() {
        assert!(
            std::mem::size_of::<Voice>() < 2048,
            "Voice bloated to {} bytes (Granular must stay out of inline Voice)",
            std::mem::size_of::<Voice>()
        );
        assert!(
            std::mem::size_of::<VoiceStart>() < 1024,
            "VoiceStart bloated to {} bytes (Granular must stay out of VoiceStart)",
            std::mem::size_of::<VoiceStart>()
        );
    }
}
