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

use std::sync::LazyLock;

use crossbeam_queue::ArrayQueue;

pub use window::SampleInterpolation;
use window::{
    Ramp, WindowBuf, fill_window, interpolate_window, window_frames, window_span_with_bank,
};

use kontra_stream::{Mix, Sample, StreamClient};

/// Capacity of the lock-free audio-to-control reclaim ring for retired voice
/// [`Region`] and [`Table`] handles (prevents `Arc<Sample>` / `Arc<[Loop]>` /
/// `Arc<Table>` deallocations on the real-time audio thread).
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
    // Only defer when dropping could free the final `Arc` reference; otherwise
    // dropping is a wait-free atomic decrement and avoids pinning purged samples.
    if region_would_drop(&region) {
        drop(RETIRED_PAYLOADS.push(RetiredPayload::Region(region)));
    }
}

#[inline]
fn retire_table(table: Table) {
    if table_would_drop(&table) {
        let arcs = RetiredPayload::TableArcs(table.data, table.spans, table.quad);
        drop(RETIRED_PAYLOADS.push(arcs));
    }
}

/// Drains and drops retired voice [`Region`] / [`Table`] handles off the audio thread.
/// Returns the number of handles reclaimed.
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

pub use envelope::{Ahdsr, Envelope};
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
pub use zone::{Loop, Loops, Region};

use fade::Fade;
pub use fade::{FadeCurve, FadeTarget};

/// How the host renders: live, where a read never waits, or offline (a
/// bounce), where a read waits for the sample pages it needs.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum RenderMode {
    #[default]
    Live,
    Offline,
}

/// Result of [`Voice::render_pre_amp`]: constant stereo gain or per-frame curve in `amp_out`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum PreAmpGain {
    Const([f32; 2]),
    PerFrame,
}

/// Which side of a voice's amplitude envelope and gain stage an insert callback
/// runs on ([`Voice::render_through_stages`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VoiceStage {
    /// Before the amplitude envelope, fade, lag, and voice gain/pan matrix.
    PreAmp,
    /// After the amplitude envelope, fade, lag, and voice gain/pan matrix.
    PostAmp,
}

/// Source frames decoded per inner chunk. Bounds per-voice memory, not pitch.
const SCRATCH: usize = 512;
/// Source frames a voice decodes ahead in one read, in playback order
/// (loops unrolled, crossfades blended): chunks slice it instead of
/// assembling their window from the sample each time.
const AHEAD: usize = 1024;
/// A voice whose gain matrix and its target both stay under this (-140 dB)
/// is culled: it renders nothing, while its cursor, envelope and gain move on.
const CULL: f32 = 1e-7;
/// Source frames a culled voice with pre-amp inserts replays through them,
/// output discarded, when it comes back: their state as if they had run.
const PREROLL: usize = 2048;
/// Highest pitch step (source frames per output frame): +4 octaves at 4× rate.
pub const MAX_STEP: f64 = 64.0;
/// Output frames of source asked for ahead of the cursor each render.
pub const LOOKAHEAD: f64 = 8192.0;
/// One-pole gain smoothing time constant (ms), rate-invariant across host rates.
const GAIN_SMOOTH_MS: f32 = 1.0;
/// Micro-declick fade-in duration (ms) after DFD missing frames become resident.
const MISSING_DECLICK_MS: f32 = 3.0;
/// Default sample rate assumed by [`Voice::allocate`] until [`Voice::set_sample_rate`] is called.
const DEFAULT_RATE: u32 = 48_000;
/// The fastest a stretching voice plays (the stretch law's top).
const MAX_SPEED: f64 = 8.0;
/// A stretching voice's grain, output frames (43 ms at 48 kHz).
const GRAIN: u64 = 2048;

#[inline]
const fn stretch_grain_len(rate: u32) -> u64 {
    let mult = (rate + DEFAULT_RATE / 2) / DEFAULT_RATE;
    GRAIN * if mult > 1 { mult as u64 } else { 1 }
}
/// Silence tail threshold (-120 dBFS) and consecutive frames before culling a releasing voice.
const TAIL_SILENCE: f32 = 1e-6;
const TAIL_FRAMES: u32 = 512;

/// Number of frames in the [`MISSING_DECLICK_MS`] fade-in at `rate` Hz (minimum 16 frames).
#[must_use]
fn missing_declick_frames(rate: u32) -> u32 {
    (MISSING_DECLICK_MS * rate.max(1) as f32 / 1000.0)
        .round()
        .max(16.0) as u32
}

/// Per-frame one-pole gain smoothing coefficient for [`GAIN_SMOOTH_MS`] at `rate` Hz.
#[must_use]
fn gain_smooth_coef(rate: u32) -> f32 {
    let frames = GAIN_SMOOTH_MS * rate.max(1) as f32 / 1000.0;
    if frames > 1.0 {
        1.0 - kontra_dsp_core::math::fast_exp_f32(-1.0 / frames)
    } else {
        1.0
    }
}

/// How each output channel (row) takes each source channel (column).
pub type Gain = [[f32; 2]; 2];

/// How many lagging gains a voice glides, each a one-pole of its own.
pub const LAGS: usize = 4;

/// A voice's lagging gains ([`Lag`]), multiplied.
pub type Lags = [Lag; LAGS];

/// A gain gliding as a one-pole toward `gain`, `coef` of the way each frame
/// (1: at once).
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

    /// Toward `gain` with time constant `tau_ms` at `rate`.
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

/// Everything a voice needs to start, resolved by the engine from the plan.
#[derive(Clone)]
pub struct VoiceStart {
    pub region: Region,
    /// Onset loop shift `[start, length]` as fractions of sample frames (zero
    /// leaves loops untouched; the caller negates it for a reversed region).
    /// Applied into [`Voice`]'s inline loop array with zero allocation.
    pub loop_shift: [f32; 2],
    /// Optional modulated channel matrix overriding [`Region::mix`] at onset.
    pub mix: Option<Mix>,
    /// Optional modulated wavetable read state overriding [`Table::read`] at onset.
    pub read: Option<Read>,
    /// Optional real-time synth oscillator overriding sample playback (zero allocation).
    pub oscillator: Option<Oscillator>,
    /// Optional real-time granular cloud generator reading from `region` (zero allocation).
    pub granular: Option<GranularSpec>,
    /// Source frames per output frame: pitch and sample-rate ratio together.
    pub step: f64,
    pub gain: Gain,
    /// Slower gains on top of `gain`: the routes that lag, each its own.
    pub lag: Lags,
    pub envelope: Ahdsr,
    /// A fade its event asked for before it started; one up to a gain starts
    /// it from silence.
    pub fade: Option<(FadeTarget, u32, FadeCurve)>,
    /// Source time per output frame over the pitch's: 1 plays as recorded;
    /// otherwise the voice stretches time at its own pitch.
    pub speed: f64,
}

/// What a voice does when its key goes up.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum KeyUp {
    /// Its envelope releases.
    Release,
    /// It plays on to its end (a one-shot).
    PlayOn,
}

/// Where a voice is between its start and its end.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Life {
    /// Its key is down.
    Held,
    /// Its key is up; the engine frame its envelope began releasing (a
    /// one-shot's never does).
    Released(Option<u64>),
    /// Fading out to its end: no longer counted as playing.
    Ending(Option<u64>),
}

pub struct Voice {
    region: Option<Region>,
    /// Per-voice inline copies of `region`'s mutable loop/mix/wavetable state
    /// so [`Region`] stays compact (64 B) while [`Voice::start`] and live
    /// modulation never allocate on the audio thread.
    loops: Loops,
    mix: Option<Mix>,
    table: Option<Table>,
    osc: Option<Oscillator>,
    granular_state: Option<Box<Granular>>,
    granular_active: bool,
    interpolation: SampleInterpolation,
    /// Position at `elapsed == 0`; moved only when the step changes, so the
    /// cursor is the same whatever block sizes rendered it (rule 3).
    anchor: f64,
    elapsed: u64,
    step: f64,
    /// How the step moves from the anchor on (a glide), frame by frame.
    ramp: Ramp,
    gain: Gain,
    target: Gain,
    /// Per-frame one-pole gain smoothing coefficient derived from the host sample rate.
    gain_smooth: f32,
    lagged: [f32; LAGS],
    lag: Lags,
    env: Envelope,
    fade: Fade,
    life: Life,
    /// The codec block last decoded for the frames read and for the blend.
    decoded: [Box<kontra_stream::Decoded>; 2],
    /// Cursor position of the note's release, once it came.
    released: Option<u64>,
    missing: u64,
    /// See [`VoiceStart::speed`]; the cursor moves at `step · speed`.
    speed: f64,
    /// Sample rate divided by host sample rate (`zone.sample_rate / host_rate`).
    rate_ratio: f64,
    /// Active loop tuning multiplier (1.0 outside tuned loop repeats).
    loop_tune: f64,
    /// Consecutive frames below `-120 dB` while releasing/ending.
    silent_tail: u32,
    /// A stretching voice's two read heads, each a pitch-rate cursor that
    /// restarts at the cursor once a grain, half a grain apart.
    heads: [f64; 2],
    /// Frames since the stretch began, which places its grains.
    grain: u64,
    #[cfg(feature = "trace")]
    last_peak: f32,
    /// A host's offline render: a read waits for its pages.
    mode: RenderMode,
    offline_wait_timeouts: u64,
    /// Frames decoded ahead ([`AHEAD`]), from unrolled position `ahead_lo`;
    /// `ahead_len` 0 when they are not valid. They hold for the release
    /// state they were read with; a new channel matrix clears them.
    ahead: Box<[[f32; 2]]>,
    ahead_lo: i64,
    ahead_len: usize,
    ahead_key: Option<u64>,
    /// After a read ahead met frames not yet streamed, chunks before this
    /// position read their own window.
    ahead_retry: i64,
    /// Its last chunk was culled ([`CULL`]).
    culled: bool,
    /// True after a DFD cache miss / unresident deferred head produced zeros,
    /// arming a short half-cosine declick fade-in when resident audio resumes.
    was_missing: bool,
    missing_declick_left: u32,
    missing_declick_total: u32,
    /// Cached `Region::has_tuned_loop(&self.loops)` computed once in `start`.
    has_tuned_loop: bool,
    /// Cursor position and release state at the last DFD prefetch walk.
    last_prefetch_pos: i64,
    last_prefetch_released: Option<u64>,
    source_hook: Option<(SourceHookFn, HookState)>,
    source_engine: Box<SourceModeEngine>,
    synth_work: Box<SynthWorkBuf>,
    sample_rate: f32,
}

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

impl Voice {
    #[must_use]
    pub fn allocate() -> Self {
        Self::allocate_with_granular(true)
    }

    #[must_use]
    pub fn allocate_with_granular(with_granular: bool) -> Self {
        // Eagerly initialize static tables and the lock-free reclaim ring off the audio thread.
        resample::init();
        let _ = LazyLock::force(&RETIRED_PAYLOADS);
        Self {
            region: None,
            loops: Loops::new(),
            mix: None,
            table: None,
            osc: None,
            granular_state: with_granular
                .then(|| Box::new(Granular::new(GranularSpec::default(), DEFAULT_RATE))),
            granular_active: false,
            interpolation: SampleInterpolation::Native,
            anchor: 0.0,
            elapsed: 0,
            step: 1.0,
            ramp: Ramp::NONE,
            gain: [[0.0; 2]; 2],
            target: [[0.0; 2]; 2],
            gain_smooth: gain_smooth_coef(DEFAULT_RATE),
            lagged: [1.0; LAGS],
            lag: [Lag::NONE; LAGS],
            env: Envelope::new(Ahdsr::GATE),
            fade: Fade::NONE,
            life: Life::Held,
            decoded: [kontra_stream::Decoded::new(), kontra_stream::Decoded::new()],
            released: None,
            missing: 0,
            speed: 1.0,
            rate_ratio: 1.0,
            loop_tune: 1.0,
            silent_tail: 0,
            heads: [0.0; 2],
            grain: 0,
            #[cfg(feature = "trace")]
            last_peak: 0.0,
            mode: RenderMode::Live,
            ahead: vec![[0.0; 2]; AHEAD].into_boxed_slice(),
            ahead_lo: 0,
            ahead_len: 0,
            ahead_key: None,
            ahead_retry: i64::MIN,
            culled: false,
            was_missing: false,
            missing_declick_left: 0,
            missing_declick_total: missing_declick_frames(DEFAULT_RATE),
            has_tuned_loop: false,
            last_prefetch_pos: i64::MIN,
            source_hook: None,
            source_engine: SourceModeEngine::allocate(),
            synth_work: SynthWorkBuf::allocate(),
            sample_rate: DEFAULT_RATE as f32,
            last_prefetch_released: None,
            offline_wait_timeouts: 0,
        }
    }

    /// Configures host sample rate for rate-invariant gain smoothing.
    pub fn set_sample_rate(&mut self, rate: u32) {
        self.sample_rate = rate.max(1) as f32;
        self.gain_smooth = gain_smooth_coef(rate);
        self.missing_declick_total = missing_declick_frames(rate);
    }

    /// Starts playing. No allocation. The previous region's sample reference is
    /// dropped here, so the plan must keep its samples alive until it retires.
    pub fn start(&mut self, start: VoiceStart) {
        self.ahead_len = 0;
        self.ahead_retry = i64::MIN;
        self.culled = false;
        self.was_missing = false;
        self.missing_declick_left = 0;
        self.last_prefetch_pos = i64::MIN;
        self.last_prefetch_released = None;
        self.loops.clear();
        // Capped at inline capacity (8) so the audio thread never spills to the heap.
        let loops = start.region.loops_slice().iter().take(8);
        self.loops.extend(loops.copied());
        if start.loop_shift[0] != 0.0 || start.loop_shift[1] != 0.0 {
            zone::shift_loops(
                &mut self.loops,
                start.region.sample.frames(),
                start.region.start,
                start.region.end,
                start.loop_shift[0],
                start.loop_shift[1],
            );
        }
        self.mix = start.mix.or_else(|| start.region.mix.as_deref().copied());
        if let Some(prev) =
            std::mem::replace(&mut self.table, start.region.table.as_deref().cloned())
        {
            retire_table(prev);
        }
        self.osc = start.oscillator;
        if let Some(osc) = self.osc {
            let seed =
                osc.phase.to_bits() ^ start.step.to_bits().rotate_left(19) ^ 0x9E37_79B9_7F4A_7C15;
            self.synth_work.reset(seed);
        }
        let rate = self.sample_rate.round().max(1.0) as u32;
        self.granular_active = start
            .granular
            .zip(self.granular_state.as_mut())
            .is_some_and(|(spec, g)| {
                g.reset(spec, rate);
                true
            });
        if let (Some(read), Some(table)) = (start.read, self.table.as_mut()) {
            table.read = read;
        }
        if let Some(prev) = self.region.replace(start.region) {
            retire_region(prev);
        }
        self.anchor = 0.0;
        self.elapsed = 0;
        self.step = clamp_step(start.step);
        self.ramp = Ramp::NONE;
        self.gain = start.gain;
        self.target = start.gain;
        self.lagged = start.lag.map(|l| l.gain);
        self.lag = start.lag;
        self.env = Envelope::new(start.envelope);
        self.fade = match start.fade {
            Some((FadeTarget::Hold(level), ..)) if level > 0.0 => Fade::SILENT,
            _ => Fade::NONE,
        };
        self.life = Life::Held;
        if let Some((target, frames, curve)) = start.fade {
            self.fade_along(target, frames, curve);
        }
        self.released = None;
        self.missing = 0;
        self.set_speed(start.speed);
        self.rate_ratio = 1.0;
        self.has_tuned_loop = zone::Region::has_tuned_loop(&self.loops);
        self.loop_tune = 1.0;
        self.silent_tail = 0;
        self.heads = [0.0; 2];
        self.grain = 0;
        self.source_hook = None;
        self.interpolation = SampleInterpolation::Native;
        self.source_engine.deactivate();
        #[cfg(feature = "trace")]
        {
            self.last_peak = 0.0;
        }
    }

    /// Retriggers an active voice on a rapid repeated note without hard-resetting
    /// the amplitude envelope or gain smoother to silence (avoiding step clicks
    /// while restarting the sample/synth cursor cleanly). No allocation.
    pub fn retrigger(&mut self, start: VoiceStart) {
        let (prev_env, prev_gain, prev_lagged, prev_fade) =
            (self.env, self.gain, self.lagged, self.fade);
        let active = self.is_active();
        let (envelope, has_fade) = (start.envelope, start.fade.is_some());
        self.start(start);
        if active {
            (self.env, self.gain, self.lagged) = (prev_env, prev_gain, prev_lagged);
            self.env.retrigger(envelope);
            if !has_fade {
                self.fade = prev_fade;
            }
        }
    }

    /// Sets the amplitude envelope's release duration before [`Self::key_up`].
    pub fn set_release_frames(&mut self, frames: u32) {
        self.env.set_release(frames);
    }

    pub fn release(&mut self) {
        let at = self.at(0) as u64;
        self.released = self.released.or(Some(at));
        self.last_prefetch_pos = i64::MIN;
        self.env.release();
    }

    /// Its key went up at engine frame `now`.
    pub fn key_up(&mut self, now: u64, key_up: KeyUp) {
        let at = (key_up == KeyUp::Release).then(|| {
            self.release();
            now
        });
        self.life = match self.life {
            Life::Ending(_) => Life::Ending(at),
            _ => Life::Released(at),
        };
    }

    /// Ends it through its envelope's release at engine frame `now` (a voice
    /// stopped by a rule that releases): it no longer counts as playing.
    /// `true` when this first sets it ending.
    pub fn end_by_release(&mut self, now: u64) -> bool {
        let first = !self.is_ending();
        let at = self.released_at().unwrap_or(now);
        let position = self.at(0) as u64;
        self.released = self.released.or(Some(position));
        self.last_prefetch_pos = i64::MIN;
        self.env.force_release();
        self.life = Life::Ending(Some(at));
        first
    }

    /// Fades over `frames` to `target`; ending (a stolen or choked voice)
    /// is click-free, and a fade already ending it ends at the sooner.
    /// `true` when this fade first sets it ending.
    pub fn fade(&mut self, target: FadeTarget, frames: u32) -> bool {
        self.fade_along(target, frames, FadeCurve::Linear)
    }

    /// As [`Self::fade`], along `curve`.
    pub fn fade_along(&mut self, target: FadeTarget, frames: u32, curve: FadeCurve) -> bool {
        self.fade.start(target, frames, curve);
        let first = target == FadeTarget::End && !self.is_ending();
        if target == FadeTarget::End {
            self.life = Life::Ending(self.released_at());
        }
        first
    }

    /// Its key is up (an ending voice's may still be down).
    #[must_use]
    pub fn is_released(&self) -> bool {
        matches!(self.life, Life::Released(_))
    }
    /// Fading to its end: it no longer counts as playing.
    #[must_use]
    pub fn is_ending(&self) -> bool {
        matches!(self.life, Life::Ending(_))
    }
    /// The engine frame its envelope began releasing.
    #[must_use]
    pub fn released_at(&self) -> Option<u64> {
        match self.life {
            Life::Held => None,
            Life::Released(at) | Life::Ending(at) => at,
        }
    }

    fn clear_payload(&mut self) {
        self.loops.clear();
        self.mix = None;
        if let Some(table) = self.table.take() {
            retire_table(table);
        }
        self.osc = None;
        self.granular_active = false;
        self.interpolation = SampleInterpolation::Native;
    }

    /// Stops at once, without a release. Routes any active [`Region`] and
    /// [`Table`] into the lock-free reclaim ring so `Arc` drops never run on
    /// the audio thread.
    pub fn kill(&mut self) {
        if let Some(region) = self.region.take() {
            retire_region(region);
        }
        self.clear_payload();
    }

    pub fn set_speed(&mut self, speed: f64) {
        self.speed = if speed.is_finite() {
            speed.clamp(0.0, MAX_SPEED)
        } else {
            1.0
        };
    }

    /// Toggles sample playback direction (`playDirection` modulation).
    /// When flipping mid-note on a non-looped region, mirrors `anchor` inside
    /// the region span so playback immediately reverses from the current frame.
    pub fn set_reverse(&mut self, reverse: bool) {
        let Some(region) = self.region.as_mut() else {
            return;
        };
        if region.reverse == reverse {
            return;
        }
        let span = region.end.saturating_sub(region.start) as f64;
        if span > 1.0 && self.anchor > 0.0 && self.anchor < span {
            self.anchor = (span - 1.0 - self.anchor).clamp(0.0, span - 1.0);
        }
        region.reverse = reverse;
        self.last_prefetch_pos = i64::MIN;
        self.ahead_len = 0;
        self.ahead_retry = i64::MIN;
    }

    pub fn set_rate_ratio(&mut self, ratio: f64) {
        self.rate_ratio = if ratio.is_finite() && ratio > 0.0 {
            ratio.clamp(0.05, 16.0)
        } else {
            1.0
        };
    }

    pub fn set_source_hook(&mut self, hook: Option<(SourceHookFn, HookState)>) {
        self.source_hook = hook;
    }
    pub fn set_sample_interpolation(&mut self, interpolation: SampleInterpolation) {
        self.interpolation = interpolation;
    }

    pub fn source_hook(&self) -> Option<&HookState> {
        self.source_hook.as_ref().map(|(_, s)| s)
    }

    pub fn source_hook_mut(&mut self) -> Option<&mut HookState> {
        self.source_hook.as_mut().map(|(_, s)| s)
    }

    /// Configures or deactivates the voice's pre-allocated specialized sampler
    /// source-mode DSP engine in place (zero allocation or deallocation on RT).
    pub fn configure_source_mode(&mut self, spec: Option<&SourceModeSpec>) {
        self.source_engine.configure(spec);
    }

    /// Updates live parameters of an active source-mode engine in place without
    /// resetting cursor/phase if the mode matches; otherwise reconfigures.
    pub fn update_source_mode(&mut self, spec: Option<&SourceModeSpec>) {
        self.source_engine.update_params(spec);
    }

    /// Configures Beat Machine in place from a borrowed spec (zero allocation).
    pub fn configure_beat_machine(&mut self, spec: &BeatMachineSpec) {
        self.source_engine.configure_beat_machine(spec);
    }

    /// Updates live Beat Machine parameters in place without resetting playback cursor.
    pub fn update_beat_machine(&mut self, spec: &BeatMachineSpec) {
        self.source_engine.update_beat_machine(spec);
    }

    /// Normalized grain/window phase (`0.0..1.0`) of an active source-mode engine.
    #[must_use]
    pub fn source_mode_phase(&self) -> f64 {
        self.source_engine.grain_phase()
    }
    /// Seeds normalized grain/window phase (`0.0..1.0`) for legato handoff.
    pub fn set_source_mode_phase(&mut self, phase: f64) {
        self.source_engine.set_grain_phase(phase);
    }

    /// Returns `true` if a specialized source-mode engine is currently active.
    #[must_use]
    pub fn is_source_mode_active(&self) -> bool {
        self.source_engine.is_active()
    }
    /// Mutable access to the active specialized source-mode engine, if any.
    pub fn source_mode_engine_mut(&mut self) -> Option<&mut SourceModeEngine> {
        self.source_engine
            .is_active()
            .then_some(&mut *self.source_engine)
    }

    /// Updates host tempo (BPM) for tempo-synced Beat Machine slice playback.
    pub fn set_tempo_bpm(&mut self, bpm: f64) {
        self.source_engine.set_tempo_bpm(bpm);
    }
    #[must_use]
    pub fn base_step(&self) -> f64 {
        self.ramp.step_at(self.step, self.elapsed)
    }

    pub fn ramp_step_to(&mut self, to: f64, frames: u32) {
        let (cur, target) = (self.base_step(), clamp_step(to));
        if frames == 0 || (target - cur).abs() <= 1e-12 {
            self.set_step(target);
        } else {
            self.set_step_ramp(cur, target, frames);
        }
    }

    /// Changes pitch from the next frame.
    pub fn set_step(&mut self, step: f64) {
        self.anchor = self.at(0);
        self.elapsed = 0;
        self.step = clamp_step(step);
        self.last_prefetch_pos = i64::MIN;
        self.ramp = Ramp::NONE;
    }

    /// Changes pitch from the next frame to `from`, moving it linearly frame
    /// by frame to `to` over `frames` frames and holding there: a glide is
    /// smooth within a control step, not a stair of them.
    pub fn set_step_ramp(&mut self, from: f64, to: f64, frames: u32) {
        self.set_step(from);
        if frames > 0 {
            self.ramp = Ramp {
                per_frame: (clamp_step(to) - self.step) / f64::from(frames),
                frames: u64::from(frames),
            };
        }
    }

    /// Changes gain, smoothed over a few milliseconds.
    pub fn set_gain(&mut self, gain: Gain) {
        self.target = gain;
    }
    /// Changes the lagging gain, gliding at its own pace.
    pub fn set_lag(&mut self, lag: Lags) {
        self.lag = lag;
    }

    #[inline(always)]
    fn chunk_src<'a>(
        ahead: &'a [[f32; 2]],
        scratch: &'a Scratch,
        unity_src: Option<(WindowBuf, usize)>,
        len: usize,
    ) -> &'a [[f32; 2]] {
        match unity_src {
            Some((WindowBuf::Ahead(from), start)) => ahead
                .get(from + start..from + start + len)
                .unwrap_or_default(),
            Some((WindowBuf::Scratch, start)) => {
                scratch.window.get(start..start + len).unwrap_or_default()
            }
            None => scratch.raw.get(..len).unwrap_or_default(),
        }
    }

    #[inline(always)]
    fn raw_dst<'a, const PRE_AMP: bool>(
        out: &'a mut [[f32; 2]],
        raw: &'a mut [[f32; 2]],
        done: usize,
        n: usize,
    ) -> &'a mut [[f32; 2]] {
        if PRE_AMP {
            out.get_mut(done..done + n)
        } else {
            raw.get_mut(..n)
        }
        .unwrap_or_default()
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

    /// Whether a frame leaves its fade, lags and gain bit for bit as they
    /// are (the envelope aside): then frames can be skipped in one step.
    #[inline(always)]
    fn settled(&self) -> bool {
        if !self.fade_and_lags_settled() {
            return false;
        }
        if self.gain == self.target {
            return true;
        }
        let still = |at: f32, to: f32, coef: f32| (at + (to - at) * coef).to_bits() == at.to_bits();
        self.gain
            .as_flattened()
            .iter()
            .zip(self.target.as_flattened())
            .all(|(&g, &t)| still(g, t, self.gain_smooth))
    }

    #[inline(always)]
    fn lags_settled(&self) -> bool {
        let still = |at: f32, to: f32, coef: f32| {
            at == to || (at + (to - at) * coef).to_bits() == at.to_bits()
        };
        self.lagged
            .iter()
            .zip(&self.lag)
            .all(|(&at, l)| still(at, l.gain, l.coef))
    }

    /// Whether a zero lag holds every frame of the next chunk at exactly
    /// zero, whatever the source, envelope, fade and gain do. Held voices
    /// with a moving gain keep their own closed-form smoother.
    #[inline(always)]
    fn muted(&self, releasing: bool) -> bool {
        self.lagged_product() == 0.0
            && self.lags_settled()
            && (releasing || self.gain == self.target || self.env.held().is_none())
    }

    /// Moves a [`Self::muted`] voice `n` frames on, as mixing them would:
    /// envelope, fade, gain and the silent tail. False once the voice ends.
    fn advance_muted(&mut self, n: usize, releasing: bool) -> bool {
        let tail = releasing && (self.fade.is_ending() || self.env.is_releasing());
        // Once a chunk, as mixing does: a running fade needs tick rounding.
        let settled = self.fade.settled() && !self.fade.ended();
        let (mut levels, mut done, mut alive) = ([0.0; 64], 0, true);
        while done < n && alive {
            let span = self.fade.live_frames((n - done).min(64));
            let lv = levels.get_mut(..span).unwrap_or_default();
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

    #[inline(always)]
    fn lagged_product(&self) -> f32 {
        self.lagged.iter().product()
    }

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

    /// Changes the channel matrix (live cells) from the next chunk read.
    ///
    /// ponytail: a step at each refresh, not smoothed like the gain; ramp it
    /// per chunk if a fast sweep zippers.
    pub fn set_mix(&mut self, mix: Mix) {
        // Compared here, once a span, rather than at every chunk's read.
        if self.region.is_some() && self.mix != Some(mix) {
            self.mix = Some(mix);
            self.ahead_len = 0;
            // A mix that moves every span would throw each read ahead away.
            self.ahead_retry = self.at(0) as i64 + (AHEAD / 4) as i64;
        }
    }

    /// Where a wavetable voice reads its table from now on; others ignore it.
    pub fn set_read(&mut self, read: Read) {
        if let Some(table) = self.table.as_mut() {
            table.read = read;
        }
    }

    /// Current normalized wavetable read position (`0.0..=1.0`), if playing a wavetable.
    #[must_use]
    pub fn wavetable_position(&self) -> Option<f32> {
        self.table.as_ref().map(|t| t.read.position)
    }

    /// Updates the running amplitude envelope smoothly without clicks.
    pub fn update_envelope(&mut self, settings: Ahdsr) {
        self.env.update_params(settings);
    }
    /// Current gain matrix including its envelope and lag, before sample and effects.
    #[must_use]
    pub fn current_gain(&self) -> Gain {
        let level = self.lagged_product() * self.env.output_gain() * self.fade.level();
        self.gain.map(|row| row.map(|gain| gain * level))
    }

    /// The gain the voice is moving to, its lagging gain included.
    #[must_use]
    pub fn target_gain(&self) -> Gain {
        let lagged: f32 = self.lag.iter().map(|l| l.gain).product();
        self.target.map(|row| row.map(|g| g * lagged))
    }

    #[must_use]
    pub fn is_active(&self) -> bool {
        self.region.is_some()
    }
    /// Current amplitude envelope stage, for offline inspection.
    #[must_use]
    pub fn envelope_stage(&self) -> &'static str {
        self.env.stage_name()
    }
    /// Current amplitude envelope level, 0..=1.
    pub fn envelope_level(&self) -> f32 {
        self.env.level()
    }
    /// Peak of this voice's last render call before group effects, when tracing is enabled.
    #[cfg(feature = "trace")]
    #[must_use]
    pub fn last_peak(&self) -> f32 {
        self.last_peak
    }
    /// How the host renders: offline, a read waits for its pages; never
    /// offline in a live host.
    pub fn set_render_mode(&mut self, mode: RenderMode) {
        self.mode = mode;
    }
    /// How many offline page waits timed out, including previous notes in this slot.
    #[must_use]
    pub fn offline_wait_timeouts(&self) -> u64 {
        self.offline_wait_timeouts
    }
    /// Source frames this voice read while their data was not in memory.
    #[must_use]
    pub fn missing_frames(&self) -> u64 {
        self.missing
    }
    /// Whether this voice's last chunk was culled below [`CULL`].
    #[must_use]
    #[inline]
    pub fn is_culled(&self) -> bool {
        self.culled
    }
    /// Applies a ~3 ms half-cosine fade-in when recovering from unresident DFD
    /// frames (`missing_frames` zero-fill -> resident PCM) so deferred-head
    /// playback or disk misses never snap `0.0 -> ±full-scale` in 1 sample.
    #[inline]
    fn apply_missing_declick(&mut self, buf: &mut [[f32; 2]], chunk_missing: bool) {
        let total = self.missing_declick_total.max(1);
        let inv_total = 1.0 / total as f32;
        for frame in buf.iter_mut() {
            if chunk_missing && frame[0] == 0.0 && frame[1] == 0.0 {
                self.was_missing = true;
                self.missing_declick_left = total;
                continue;
            }
            if self.was_missing {
                self.was_missing = false;
                self.missing_declick_left = total;
            }
            if self.missing_declick_left > 0 {
                let pos = total - self.missing_declick_left;
                let t = pos as f32 * inv_total;
                let gain = 0.5 - 0.5 * (std::f32::consts::PI * t).cos();
                frame[0] *= gain;
                frame[1] *= gain;
                self.missing_declick_left -= 1;
            }
        }
    }

    /// Source frames per output frame at the current pitch (including active loop tuning).
    #[must_use]
    pub fn step(&self) -> f64 {
        self.ramp.step_at(self.step, self.elapsed) * self.loop_tune
    }

    /// Frames played so far, in source frames from the region start.
    #[must_use]
    pub fn position(&self) -> f64 {
        self.at(0)
    }
    /// The sample frame playing now in `region` (this voice's), through its
    /// loops and reverse.
    #[must_use]
    pub fn sample_frame(&self, region: &Region) -> Option<u64> {
        let loops = if self.region.is_some() {
            self.loops.as_slice()
        } else {
            region.loops_slice()
        };
        region
            .locate_with(loops, self.at(0).max(0.) as u64, self.released)
            .map(|run| run.first)
    }

    /// Cursor position `ahead` output frames from now.
    fn at(&self, ahead: u64) -> f64 {
        self.anchor
            + self.ramp.travel(self.step, self.elapsed + ahead) * self.speed * self.loop_tune
    }

    /// Mixes the next `out.len()` frames into `out`. `now` is the sample time of
    /// `out[0]`, the deadline for the pages this render asks the store for.
    pub fn render(
        &mut self,
        scratch: &mut Scratch,
        client: &StreamClient,
        now: u64,
        out: &mut [[f32; 2]],
    ) {
        self.render_inner::<false, true, false>(scratch, client, now, out, &mut [], |_, _| {});
    }

    /// As [`Self::render`], with `insert` run on the interpolated signal
    /// before the envelope and gain (a voice's own effects), in chunks of at
    /// most 512 frames.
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

    /// As [`Self::render`], with `insert` invoked on both sides of the voice's
    /// amplitude envelope, fade, lag and gain/pan stage: [`VoiceStage::PreAmp`]
    /// on the interpolated chunk before amp, and [`VoiceStage::PostAmp`] on the
    /// amp-shaped chunk before mixing into `out`.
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

    fn sync_loop_tune(&mut self, region: &Region, released: Option<u64>) -> Option<f64> {
        let pos = self.at(0);
        let (target_tune, run_left) =
            region.tune_span(&self.loops, pos.max(0.0) as u64, released)?;
        if (target_tune - self.loop_tune).abs() > 1e-9 {
            self.anchor = pos;
            self.step = self.ramp.step_at(self.step, self.elapsed);
            self.ramp.frames = self.ramp.frames.saturating_sub(self.elapsed);
            self.elapsed = 0;
            self.loop_tune = target_tune;
        }
        Some(pos.max(0.0).floor() + run_left as f64)
    }

    /// `PLAIN`: no inserts see the voice; `PRE_AMP`: write raw frames into `out`
    /// and return/write the amp envelope curve in `amp_out`.
    fn render_inner<const POST: bool, const PLAIN: bool, const PRE_AMP: bool>(
        &mut self,
        scratch: &mut Scratch,
        client: &StreamClient,
        now: u64,
        out: &mut [[f32; 2]],
        amp_out: &mut [[f32; 2]],
        mut insert: impl FnMut(VoiceStage, &mut [[f32; 2]]),
    ) -> PreAmpGain {
        #[cfg(feature = "trace")]
        {
            self.last_peak = 0.0;
        }
        let released = self.released;
        let stretched = self.speed != 1.0;
        let synth = self.table.is_some() || self.osc.is_some() || self.granular_active;
        let custom_mode = !synth && (self.source_hook.is_some() || self.source_engine.is_active());
        let unity =
            !stretched && self.ramp.per_frame == 0.0 && self.step == 1.0 && self.loop_tune == 1.0;
        // All streaming paths share the same request horizon and cursor.
        // A failed direct read can fall through without another prefetch.
        if !synth
            && let Some(region) = &self.region
            && !region.sample.is_all_pinned()
        {
            let sample = &region.sample;
            let cur = if unity {
                self.anchor + self.elapsed as f64
            } else {
                self.at(0)
            };
            // A stretching voice's heads trail or lead the cursor by up to a grain.
            let from = if stretched {
                self.heads.iter().fold(cur, |a, &h| a.min(h))
            } else {
                cur
            };
            let from_i64 = from as i64;
            let need_prefetch = stretched
                || self.mode == RenderMode::Offline
                || self.last_prefetch_released != released
                || from_i64 < self.last_prefetch_pos
                || from_i64 >= self.last_prefetch_pos.saturating_add(512);
            if need_prefetch {
                let step = self.step() * self.speed;
                // At slow pitches, reach the next 512-frame prefetch check
                // plus interpolation and decode margin before advancing.
                let urgent = AHEAD.max(512 + (step * 128.0).ceil() as usize);
                let ahead = ((LOOKAHEAD * step) as usize)
                    .min(client.lookahead_limit(sample))
                    .max(urgent)
                    + (cur - from) as usize;
                let inv_step = 1.0 / step;
                region.runs_with(&self.loops, from_i64, ahead, released, |offset, run| {
                    // The voice reaches this run `offset` source frames from now.
                    let due = if step == 1.0 {
                        now + offset as u64
                    } else {
                        now + (offset as f64 * inv_step) as u64
                    };
                    prefetch_run(sample, client, run, due, step);
                });
                self.last_prefetch_pos = from_i64;
                self.last_prefetch_released = released;
            }
        }

        // Fast straight-through unity-pitch sustain path: zero Region move,
        // no scratch.window copy (fused decode+scale into out).
        if cfg!(not(feature = "trace"))
            && PLAIN
            && !POST
            && !out.is_empty()
            && !synth
            && !custom_mode
            && unity
            && !self.has_tuned_loop
            && self.anchor.fract() == 0.0
            && self.mix.is_none()
            && self.mode == RenderMode::Live
            && !self.culled
            && !self.was_missing
            && self.missing_declick_left == 0
            && self.released.is_none()
            && !self.is_ending()
            && let Some(held) = self.env.held()
            && self.settled()
            // A muted voice reads nothing at all, further down.
            && (PRE_AMP || self.lagged_product() != 0.0)
            && self.gain[0][1] == 0.0
            && self.gain[1][0] == 0.0
            && (self.gain[0][0].abs() >= CULL || self.gain[1][1].abs() >= CULL)
            && let Some(region) = self.region.as_ref()
            && !region.reverse
        {
            let pos_i64 = self.anchor as i64 + self.elapsed as i64;
            if pos_i64 >= 0 {
                let pos = pos_i64 as u64;
                let n = out.len() as u64;
                let sample_pos = if self.loops.is_empty() {
                    let p = region.start.saturating_add(pos);
                    (p.saturating_add(n) < region.end).then_some(p)
                } else if let [l] = self.loops.as_slice()
                    && !l.alternating
                    && l.count == 0
                    && l.start < l.end
                    && l.start >= region.start
                    && l.end <= region.end
                {
                    let fade = l.crossfade.min(l.end - l.start).min(l.start);
                    let safe_end = l.end - fade;
                    let raw_p = region.start.saturating_add(pos);
                    let mapped = if raw_p < l.end {
                        raw_p
                    } else {
                        l.start + (raw_p - l.start) % (l.end - l.start)
                    };
                    (mapped.saturating_add(n) <= safe_end).then_some(mapped)
                } else {
                    None
                };
                if let Some(sp) = sample_pos {
                    let level = held * self.fade.level() * self.lagged_product();
                    let (gl, gr) = (self.gain[0][0] * level, self.gain[1][1] * level);
                    if PRE_AMP {
                        out.fill([0.0; 2]);
                    }
                    let (mgl, mgr) = if PRE_AMP { (1.0, 1.0) } else { (gl, gr) };
                    if let Some(read) =
                        region
                            .sample
                            .mix_scaled_cached(sp, out, mgl, mgr, &mut self.decoded[0])
                    {
                        self.missing += u64::from(read.missing);
                        if read.missing != 0 {
                            self.last_prefetch_pos = i64::MIN;
                        }
                        self.env.skip_sustain(out.len());
                        self.silent_tail = 0;
                        self.elapsed += n;
                        return PreAmpGain::Const([gl, gr]);
                    }
                }
            }
        }

        let Some(region) = self.region.take() else {
            if PRE_AMP {
                out.fill([0.0; 2]);
            }
            return PreAmpGain::Const([0.0, 0.0]);
        };
        // A live voice never stalls waiting on storage (02-ENGINE.md §5): any
        // unresident frames render as silence while the cursor keeps exact time,
        // preserving phase alignment across multi-mic layers. Offline bounces
        // settle inside `read_window`.
        let has_tuned = !synth && !custom_mode && self.has_tuned_loop;
        let releasing = self.released.is_some() || self.is_ending();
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
        let mut done = 0;
        let mut alive = true;
        let mut gain_mode: Option<PreAmpGain> = None;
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
                self.sync_loop_tune(&region, released)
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
            let mut n = fit.min(out.len() - done);
            if stretched {
                std::hint::cold_path();
                // Heads restart only at a chunk's start.
                let half_grain = stretch_grain_len(self.sample_rate as u32) / 2;
                n = n.min((half_grain - self.grain % half_grain) as usize);
            }
            if let Some(boundary) = tune_boundary
                && self.at(n as u64) >= boundary
            {
                // The first cursor at or beyond the boundary belongs to the
                // next chunk. Search the same ramp positions that rendering uses.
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
            // A voice with post-amp inserts is never culled: their tails ring on.
            let silent = !POST
                && !synth
                && !stretched
                && !releasing
                && self.gain.as_flattened().iter().all(|g| g.abs() < CULL)
                && self.target.as_flattened().iter().all(|g| g.abs() < CULL);
            let muted = plain_sample && !PRE_AMP && !silent && self.muted(releasing);
            if silent {
                std::hint::cold_path();
                self.culled = true;
            } else if self.culled {
                std::hint::cold_path();
                self.culled = false;
                if !PLAIN && !synth && !stretched {
                    self.preroll(scratch, client, &region, &mut insert);
                }
            }
            // For plain unity-pitch integer-aligned playback, read directly from
            // the decoded window into the amp/mix stage with zero `scratch.raw` copy.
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
            } else if let Some(mut osc) = self.osc.take() {
                let raw = Self::raw_dst::<PRE_AMP>(out, &mut scratch.raw, done, n);
                let sr = self.sample_rate;
                if self.ramp.per_frame == 0.0 {
                    osc.render_const_with_work(
                        &mut self.synth_work,
                        sr,
                        self.step * self.loop_tune,
                        raw,
                    );
                } else {
                    let (base_step, elapsed, ramp, loop_tune) =
                        (self.step, self.elapsed, self.ramp, self.loop_tune);
                    osc.render_with_work(
                        &mut self.synth_work,
                        sr,
                        |i| ramp.step_at(base_step, elapsed + i) * loop_tune,
                        raw,
                    );
                }
                self.osc = Some(osc);
                raw.len()
            } else if self.granular_active
                && let Some(mut gran) = self.granular_state.take()
            {
                let raw = Self::raw_dst::<PRE_AMP>(out, &mut scratch.raw, done, n);
                let cur_step = self.step();
                let [main_decoded, _] = &mut self.decoded;
                let miss = gran.render(
                    &region,
                    client,
                    self.mix.as_ref(),
                    main_decoded,
                    &mut scratch.window,
                    cur_step,
                    raw,
                );
                self.missing += u64::from(miss);
                self.granular_state = Some(gran);
                raw.len()
            } else if let Some(mut tbl) = self.table.take() {
                let raw = Self::raw_dst::<PRE_AMP>(out, &mut scratch.raw, done, n);
                // The frames still gliding, then those at a held step.
                let (ramp, rate_mul) = (self.ramp, self.speed * self.loop_tune);
                let gliding = if ramp.per_frame == 0.0 {
                    0
                } else {
                    ramp.frames.saturating_sub(self.elapsed).min(n as u64)
                };
                let held = ramp.step_at(self.step, self.elapsed + gliding);
                if let Some((head, tail)) = raw.split_at_mut_checked(gliding as usize) {
                    let first = ramp.step_at(self.step, self.elapsed) * rate_mul;
                    let glide = Some((first, ramp.per_frame * rate_mul));
                    tbl.render(|i| self.at(i), glide, self.step(), head);
                    let hold = Some((held * rate_mul, 0.0));
                    tbl.render(|i| self.at(gliding + i), hold, held * self.loop_tune, tail);
                }
                self.table = Some(tbl);
                raw.len()
            } else if self.source_engine.is_active() {
                let (raw, inc, step, released) = (
                    Self::raw_dst::<PRE_AMP>(out, &mut scratch.raw, done, n),
                    self.active_ramp_inc(),
                    self.step(),
                    self.released.is_some(),
                );
                let [decoded, _] = &mut self.decoded;
                let mut ctx = ModeRenderCtx {
                    region: &region,
                    loops: &self.loops,
                    released,
                    client,
                    mix: self.mix.as_ref(),
                    decoded,
                    win: &mut scratch.window,
                    step,
                    step_inc: inc,
                    speed: self.speed,
                    rate_ratio: self.rate_ratio,
                };
                let (miss, written, finished) = self.source_engine.render(&mut ctx, raw);
                self.missing += u64::from(miss);
                alive &= !finished;
                written
            } else if let Some((func, mut st)) = self.source_hook.take() {
                let (raw, inc, step) = (
                    Self::raw_dst::<PRE_AMP>(out, &mut scratch.raw, done, n),
                    self.active_ramp_inc(),
                    self.step(),
                );
                let [decoded, _] = &mut self.decoded;
                let ctx = HookCtx {
                    region: &region,
                    client,
                    mix: self.mix.as_ref(),
                    decoded,
                    win: &mut scratch.window,
                    speed: self.speed,
                    rate_ratio: self.rate_ratio,
                };
                let (miss, written, finished) = func(&mut st, ctx, step, inc, raw);
                self.source_hook = Some((func, st));
                self.missing += u64::from(miss);
                alive &= !finished;
                written
            } else if stretched {
                let k = self.read_stretched(scratch, client, &region, n);
                if PRE_AMP
                    && let (Some(dst), Some(src)) =
                        (out.get_mut(done..done + k), scratch.raw.get(..k))
                {
                    dst.copy_from_slice(src);
                }
                k
            } else if PLAIN
                && !POST
                && self.ramp.per_frame == 0.0
                && (self.step * self.loop_tune) == 1.0
                && self.anchor.fract() == 0.0
            {
                let pos = self.anchor as i64 + self.elapsed as i64;
                // A declick edits its frames, so it reads its own window.
                let ahead = (!PRE_AMP && !self.was_missing && self.missing_declick_left == 0)
                    .then(|| self.read_ahead(scratch, client, &region, pos, n))
                    .flatten();
                if let Some(from) = ahead {
                    unity_src = Some((WindowBuf::Ahead(from), 0));
                    n
                } else if let Some(window) = if PRE_AMP {
                    out.get_mut(done..done + n)
                } else {
                    scratch.window.get_mut(..n)
                } {
                    self.settle_offline(client, &region, pos, window.len(), 1.0);
                    let ctx = (&self.loops, released, self.mix.as_ref());
                    let missing = fill_window(
                        &region,
                        client,
                        ctx,
                        pos,
                        &mut scratch.partner,
                        &mut self.decoded,
                        window,
                    );
                    self.missing += u64::from(missing);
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
                self.read_window(scratch, client, &region, n, cursor, ramp, raw_dst)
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
                && (chunk_missing || self.was_missing || self.missing_declick_left > 0)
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
                let raw = scratch.raw.get_mut(..limit).unwrap_or_default();
                insert(VoiceStage::PreAmp, raw);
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
                if !self.was_missing {
                    self.missing_declick_left =
                        self.missing_declick_left.saturating_sub(limit as u32);
                }
                alive &= self.advance_muted(limit, releasing);
            } else if POST {
                let raw = scratch.raw.get_mut(..limit).unwrap_or_default();
                let mut amp_frames = 0usize;
                let mut max_gc = 0.0f32;
                for sample in raw.iter_mut() {
                    let level = self.env.tick() * self.fade.next() * self.tick_lags();
                    smooth_gain_matrix(&mut self.gain, self.target, self.gain_smooth);
                    let [[ll, lr], [rl, rr]] = self.gain;
                    max_gc =
                        max_gc.max(level.abs() * (ll.abs() + lr.abs()).max(rl.abs() + rr.abs()));
                    let (left, right) =
                        apply_matrix(self.gain, sample[0] * level, sample[1] * level);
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
                let decaying = self.fade.is_ending() || self.env.is_releasing();
                let check_tail = releasing && !chunk_missing && decaying && max_gc < TAIL_SILENCE;
                for (frame, &[left, right]) in out.iter_mut().skip(done).zip(post.iter()) {
                    record_peak!(self, left, right);
                    frame[0] += left;
                    frame[1] += right;
                    if advance_tail(&mut self.silent_tail, check_tail, left, right) {
                        alive = false;
                        break;
                    }
                }
            } else if let Some(held) = self.env.held().filter(|_| !releasing && self.settled()) {
                let level = held * self.fade.level() * self.lagged_product();
                let gain = self.gain;
                let count = if PRE_AMP {
                    let g = [
                        (gain[0][0] + gain[0][1]) * level,
                        (gain[1][0] + gain[1][1]) * level,
                    ];
                    fill_const_amp(&mut gain_mode, amp_out, g, limit);
                    limit
                } else {
                    let src = Self::chunk_src(&self.ahead, scratch, unity_src, limit);
                    let dst_slice = out.get_mut(done..done + src.len()).unwrap_or_default();
                    if gain[0][1] == 0.0 && gain[1][0] == 0.0 {
                        let (gl, gr) = (gain[0][0] * level, gain[1][1] * level);
                        #[cfg(not(feature = "trace"))]
                        kontra_dsp_core::simd::mix_scaled_stereo(dst_slice, src, gl, gr);
                        #[cfg(feature = "trace")]
                        for (frame, &[l, r]) in dst_slice.iter_mut().zip(src.iter()) {
                            let (left, right) = (l * gl, r * gr);
                            self.last_peak = self.last_peak.max(left.abs()).max(right.abs());
                            frame[0] += left;
                            frame[1] += right;
                        }
                    } else {
                        for (frame, &[l, r]) in dst_slice.iter_mut().zip(src.iter()) {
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
            } else if !PRE_AMP
                && cfg!(not(feature = "trace"))
                && self.fade_and_lags_settled()
                && self.gain == self.target
                && !releasing
                && self.gain[0][1] == 0.0
                && self.gain[1][0] == 0.0
            {
                #[cfg(not(feature = "trace"))]
                {
                    let level_scale = self.fade.level() * self.lagged_product();
                    let (gl, gr) = (self.gain[0][0] * level_scale, self.gain[1][1] * level_scale);
                    let src = Self::chunk_src(&self.ahead, scratch, unity_src, limit);
                    let dst_slice = out.get_mut(done..done + src.len()).unwrap_or_default();
                    let (written, ended) = self.env.mix_stereo_diag(dst_slice, src, gl, gr);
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
                let level = held * self.fade.level() * self.lagged_product();
                use kontra_stream::Sample as S;
                let (cur, tgt, c) = (
                    [self.gain[0][0], self.gain[1][1]],
                    [self.target[0][0], self.target[1][1]],
                    self.gain_smooth,
                );
                let (gl, gr, count) = if PRE_AMP {
                    promote_amp(&mut gain_mode, amp_out, done);
                    let (gl, gr) = if let Some(a) = amp_out.get_mut(done..done + limit) {
                        S::fill_smooth_diag_amp(a, cur, tgt, c, level)
                    } else {
                        (cur[0], cur[1])
                    };
                    silence(amp_out, done + limit..done + n);
                    (gl, gr, limit)
                } else {
                    let src = Self::chunk_src(&self.ahead, scratch, unity_src, limit);
                    let dst = out.get_mut(done..done + src.len()).unwrap_or_default();
                    let (gl, gr) = S::mix_smooth_diag_stereo(dst, src, cur, tgt, c, level);
                    (gl, gr, src.len())
                };
                (self.gain[0][0], self.gain[1][1]) = (gl, gr);
                if count > 0 {
                    self.env.skip_sustain(count);
                    self.silent_tail = 0;
                }
            } else {
                use kontra_dsp_core::simd::mix_env_chunk;
                if PRE_AMP {
                    promote_amp(&mut gain_mode, amp_out, done);
                }
                let tail = releasing
                    && !chunk_missing
                    && (self.fade.is_ending() || self.env.is_releasing());
                let fixed = self.gain == self.target;
                let settled = self.fade_and_lags_settled();
                let (mut silent_tail, mut gain, mut levels, mut off) =
                    (self.silent_tail, self.gain, [0f32; 64], 0usize);
                let c_len = Self::chunk_src(&self.ahead, scratch, unity_src, limit).len();
                let total = if PRE_AMP { limit } else { c_len };
                while off < total && alive {
                    let Some(lv) = levels.get_mut(..(total - off).min(64)) else {
                        break;
                    };
                    let (m, scale) = if settled {
                        let (w, ended) = self.env.fill_levels(lv);
                        alive &= !ended;
                        (w, self.fade.level() * self.lagged_product())
                    } else {
                        // Preserve tick rounding during a fade. Do not advance
                        // the envelope after a stopping fade's last sample.
                        let span = self.fade.live_frames(lv.len());
                        let (w, ended) =
                            self.env.fill_ticks(lv.get_mut(..span).unwrap_or_default());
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
                    let cfg = (self.gain_smooth, scale, fixed, cfg!(not(feature = "trace")));
                    let tcfg = (&mut silent_tail, tail, TAIL_SILENCE, TAIL_FRAMES);
                    let src = Self::chunk_src(&self.ahead, scratch, unity_src, limit);
                    let (w, stop, _peak) = mix_env_chunk::<PRE_AMP>(
                        dst,
                        if PRE_AMP { None } else { src.get(off..off + m) },
                        lv.get(..m).unwrap_or_default(),
                        &mut gain,
                        self.target,
                        cfg,
                        tcfg,
                    );
                    record_peak!(self, _peak, 0.0_f32);
                    off += w;
                    alive &= !stop;
                }
                if PRE_AMP {
                    silence(amp_out, done + off..done + n);
                }
                (self.gain, self.silent_tail) = (gain, silent_tail);
            }
            let pos_before = self.at(0);
            self.elapsed += n as u64;
            let ended = if silent && self.source_engine.is_active() {
                let motion = (self.at(0) - pos_before, self.speed, self.rate_ratio);
                self.source_engine.advance_silent(
                    &region,
                    &self.loops,
                    released.is_some(),
                    n,
                    motion,
                )
            } else {
                !synth
                    && (!custom_mode || silent)
                    && region.finished_with(&self.loops, self.at(0), released)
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
        if alive {
            self.region = Some(region);
        } else {
            retire_region(region);
            self.clear_payload();
        }
        gain_mode.unwrap_or(PreAmpGain::Const([0.0, 0.0]))
    }

    /// Replays the [`PREROLL`] source frames before the cursor through the
    /// pre-amp inserts at the current step, output discarded: a voice back
    /// from being culled resumes with its filters' state as if they had run.
    fn preroll(
        &mut self,
        scratch: &mut Scratch,
        client: &StreamClient,
        region: &Region,
        insert: &mut impl FnMut(VoiceStage, &mut [[f32; 2]]),
    ) {
        let (step, now, missing) = (self.step(), self.at(0), self.missing);
        let frames = PREROLL.min((now / step).max(0.0) as usize);
        let fit = fit_frames(step).min(SCRATCH);
        let mut done = 0;
        while done < frames {
            let n = fit.min(frames - done);
            let from = now - step * (frames - done) as f64;
            let filled = self.read_window(
                scratch,
                client,
                region,
                n,
                (from, 0, step),
                Ramp::NONE,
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

    /// `n` frames of a stretching voice into `raw`: its two heads read at the
    /// pitch's rate, each faded in and out over its grain (triangles that sum
    /// to one), so the cursor moves at `speed` while the pitch holds. A head
    /// restarts near the cursor, where it meets the other head in phase
    /// ([`Self::restart_at`]). Head 0 plays the note's start in full.
    // ponytail: a fixed 2048-frame grain; Time Machine's grain length and
    // smoothing are held for scripts, not played.
    fn read_stretched(
        &mut self,
        scratch: &mut Scratch,
        client: &StreamClient,
        region: &Region,
        n: usize,
    ) -> usize {
        let at = self.at(0);
        let step = self.step();
        let grain_len = stretch_grain_len(self.sample_rate as u32);
        let half_grain = grain_len / 2;
        if self.grain % grain_len == half_grain {
            self.heads[0] = self.restart_at(scratch, client, region, (self.heads[1], at, step));
        }
        if self.grain.is_multiple_of(grain_len) {
            self.heads[1] = self.restart_at(scratch, client, region, (self.heads[0], at, step));
        }
        let (h0, h1) = (self.heads[0], self.heads[1]);
        let a = self.read_window(scratch, client, region, n, (h0, 0, step), Ramp::NONE, None);
        if let (Some(head), Some(raw)) = (scratch.head.get_mut(..a), scratch.raw.get(..a)) {
            head.copy_from_slice(raw);
        }
        let filled =
            a.min(self.read_window(scratch, client, region, n, (h1, 0, step), Ramp::NONE, None));
        let grain = self.grain;
        let inv_grain = 1.0 / grain_len as f32;
        let pairs = scratch.raw.iter_mut().zip(scratch.head.iter()).take(filled);
        for (i, (b, a)) in pairs.enumerate() {
            let phase = ((grain + half_grain + i as u64) % grain_len) as f32 * inv_grain;
            let w = 1.0 - (2.0 * phase - 1.0).abs();
            *b = [w * a[0] + (1.0 - w) * b[0], w * a[1] + (1.0 - w) * b[1]];
        }
        for h in &mut self.heads {
            *h += n as f64 * step;
        }
        self.grain += n as u64;
        filled
    }

    /// Where a head restarting at the cursor `at` starts, the other head now
    /// at `other`, both reading at `step`: moved by up to [`align::RADIUS`]
    /// output frames to where its first frames best match the other head's
    /// next ones ([`align`]). The search reads ahead of what plays, so the
    /// frames it finds not in memory are not counted as missing.
    fn restart_at(
        &mut self,
        scratch: &mut Scratch,
        client: &StreamClient,
        region: &Region,
        (other, at, step): (f64, f64, f64),
    ) -> f64 {
        let min_span = (align::SPAN + 2 * align::MIN_RADIUS + 4) as f64;
        let stride = (min_span * step / (SCRATCH - 4) as f64).ceil().max(1.0);
        let a_step = step * stride;
        let mono_fit = (((SCRATCH - 4) as f64 / a_step.max(1e-6)).floor() as usize).max(1);
        let radius = align::RADIUS.min(mono_fit.saturating_sub(align::SPAN + 4) / 2);
        if radius < align::MIN_RADIUS {
            return at;
        }
        let missing = self.missing;
        let mut template = [0.0; align::SPAN];
        let mut candidates = [0.0; align::CANDIDATES];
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

    fn settle_offline(
        &mut self,
        client: &StreamClient,
        region: &Region,
        lo: i64,
        len: usize,
        step: f64,
    ) {
        if self.mode != RenderMode::Offline {
            return;
        }
        std::hint::cold_path();
        region.runs_with(&self.loops, lo, len, self.released, |_, run| {
            prefetch_run(&region.sample, client, run, 0, step);
        });
        if !client.settle(std::time::Duration::from_secs(5)) {
            self.offline_wait_timeouts += 1;
        }
    }

    /// The mono sums of `out.len()` frames of the region read from `base`
    /// at `step`, linearly interpolated: plain, but enough to match
    /// waveforms by. False when the read window cannot hold them all.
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
            (base, 0, step),
            Ramp::NONE,
            None,
        ) else {
            return false;
        };
        let window = Self::window_slice(&self.ahead, &scratch.window, buf, span);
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

    /// Where `self.ahead` holds the `span` frames from unrolled position `lo`,
    /// decoding [`AHEAD`] more when it does not. None when they cannot all be
    /// had: a stretching or offline voice, or frames not yet streamed.
    #[inline]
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
            && lo + span as i64 <= self.ahead_lo + self.ahead_len as i64
        {
            return Some((lo - self.ahead_lo) as usize);
        }
        std::hint::cold_path();
        if self.mode != RenderMode::Live || self.speed != 1.0 || lo < self.ahead_retry {
            return None;
        }
        let missing = fill_window(
            region,
            client,
            (&self.loops, key, self.mix.as_ref()),
            lo,
            &mut scratch.partner,
            &mut self.decoded,
            &mut self.ahead,
        );
        if missing != 0 {
            self.ahead_len = 0;
            self.ahead_retry = lo + (AHEAD / 4) as i64;
            return None;
        }
        (self.ahead_lo, self.ahead_len, self.ahead_key) = (lo, AHEAD, key);
        (span <= AHEAD).then_some(0)
    }

    /// Ensures the decoded source window for `n` frames at cursor `cur`
    /// is available in either `self.ahead` or `scratch.window`, returning which buffer
    /// holds it along with `(lo, span)`.
    #[allow(
        clippy::too_many_arguments,
        reason = "takes each buffer and coefficient as its own argument"
    )]
    #[inline]
    fn prepare_window(
        &mut self,
        scratch: &mut Scratch,
        client: &StreamClient,
        region: &Region,
        n: usize,
        cur: (f64, u64, f64),
        ramp: Ramp,
        bank: Option<&'static resample::SincBank>,
    ) -> Option<(WindowBuf, i64, usize)> {
        let (lo, span) = window_span_with_bank(n, cur, ramp, bank, self.interpolation);
        let span = span.min(SCRATCH);
        if let Some(from) = self.read_ahead(scratch, client, region, lo, span) {
            return Some((WindowBuf::Ahead(from), lo, span));
        }
        let step = ramp.step_at(cur.2, cur.1);
        self.settle_offline(client, region, lo, span, step);
        let window = scratch.window.get_mut(..span)?;
        let ctx = (&self.loops, self.released, self.mix.as_ref());
        let missing = fill_window(
            region,
            client,
            ctx,
            lo,
            &mut scratch.partner,
            &mut self.decoded,
            window,
        );
        self.missing += u64::from(missing);
        Some((WindowBuf::Scratch, lo, span))
    }

    /// Reads the region about a cursor at the pitch's step, frame `i` at
    /// `base + travel(frames + i)` (a closed form from the anchor, so every
    /// host block size lands on the same positions), and interpolates `n`
    /// frames into `raw`; returns how many it filled.
    #[allow(clippy::too_many_arguments, reason = "optional direct raw destination")]
    fn read_window(
        &mut self,
        scratch: &mut Scratch,
        client: &StreamClient,
        region: &Region,
        n: usize,
        cursor: (f64, u64, f64),
        ramp: Ramp,
        raw_dst: Option<&mut [[f32; 2]]>,
    ) -> usize {
        let bank = (self.interpolation == SampleInterpolation::Native
            && ramp.per_frame == 0.0
            && cursor.2 > 1.0)
            .then(|| resample::SincBank::of(cursor.2))
            .flatten();
        let Some((buf, lo, span)) =
            self.prepare_window(scratch, client, region, n, cursor, ramp, bank)
        else {
            return 0;
        };
        let window = Self::window_slice(&self.ahead, &scratch.window, buf, span);
        let dst = raw_dst.unwrap_or(&mut scratch.raw);
        interpolate_window(
            window,
            dst,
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
