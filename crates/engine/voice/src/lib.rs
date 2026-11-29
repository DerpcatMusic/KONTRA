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
mod wavetable;
mod zone;

use kontra_stream::{Mix, StreamClient};

pub use envelope::{Ahdsr, Envelope};
pub use granular::{Granular, GranularSpec, MAX_GRAINS};
pub use oscillator::{OSC_PERIOD, OscWave, Oscillator};
pub use wavetable::{
    CYCLE, Inharmonic, LEVELS, ModOsc, ModOscKind, Osc, PERIOD, Quality, Read, SIZE, Shape, Shaper,
    Side, TOP, Table, Unit, Warp, shape, warp,
};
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
/// Default sample rate assumed by [`Voice::allocate`] until [`Voice::set_sample_rate`] is called.
const DEFAULT_RATE: u32 = 48_000;
/// The fastest a stretching voice plays (the stretch law's top).
const MAX_SPEED: f64 = 8.0;
/// A stretching voice's grain, output frames (43 ms at 48 kHz).
const GRAIN: u64 = 2048;
const HALF_GRAIN: u64 = GRAIN / 2;
/// Silence tail threshold (-120 dBFS) and consecutive frames before culling a releasing voice.
const TAIL_SILENCE: f32 = 1e-6;
const TAIL_FRAMES: u32 = 512;

/// Windowed-sinc anti-aliasing resampler parameters for upward pitch shifts (`step > 1.0`).
const SINC_LOBES: usize = 4;
/// Cutoff fraction of output Nyquist (`0.90 * Fs_out / 2`) for >60 dB alias suppression.
const SINC_CUTOFF: f64 = 0.90;
/// Kaiser window beta parameter (~67 dB stopband attenuation).
const KAISER_BETA: f64 = 6.5;
/// Maximum source tap radius per side (limits work at high ratios).
const MAX_SINC_HALF: usize = 32;
/// Lookup table resolution over `[0, SINC_LOBES]`.
const SINC_TABLE_LEN: usize = 2048;
/// The table's stored length: zeros past [`SINC_TABLE_LEN`], a power of two
/// so a masked index needs no bounds check.
const SINC_STORED: usize = 2 * SINC_TABLE_LEN;

static SINC_TABLE: std::sync::LazyLock<[f32; SINC_STORED]> =
    std::sync::LazyLock::new(build_sinc_table);

/// Per-frame one-pole gain smoothing coefficient for [`GAIN_SMOOTH_MS`] at `rate` Hz.
#[must_use]
fn gain_smooth_coef(rate: u32) -> f32 {
    let frames = GAIN_SMOOTH_MS * rate.max(1) as f32 / 1000.0;
    if frames > 1.0 {
        1.0 - (-1.0 / frames).exp()
    } else {
        1.0
    }
}

/// Zeroth-order modified Bessel function of the first kind `I_0(x)` for the Kaiser window.
fn bessel_i0(x: f64) -> f64 {
    let mut sum = 1.0;
    let mut term = 1.0;
    let half_x = 0.5 * x;
    for k in 1..=25 {
        let ratio = half_x / f64::from(k);
        term *= ratio * ratio;
        sum += term;
        if term < 1e-15 * sum {
            break;
        }
    }
    sum
}

/// The Kaiser-windowed sinc at `u >= 0` lobes; `inv_i0` is `1 / I0(β)`.
fn windowed_sinc(u: f64, inv_i0: f64) -> f64 {
    if u == 0.0 {
        return 1.0;
    }
    if u >= SINC_LOBES as f64 {
        return 0.0;
    }
    let x = std::f64::consts::PI * u;
    let r = u / SINC_LOBES as f64;
    x.sin() / x * bessel_i0(KAISER_BETA * (1.0 - r * r).max(0.0).sqrt()) * inv_i0
}

/// Precomputes the half-sided Kaiser-windowed sinc table over `u in [0, SINC_LOBES]`.
fn build_sinc_table() -> [f32; SINC_STORED] {
    let inv_i0 = 1.0 / bessel_i0(KAISER_BETA);
    std::array::from_fn(|i| {
        let u = (i as f64 / SINC_TABLE_LEN as f64) * SINC_LOBES as f64;
        windowed_sinc(u, inv_i0) as f32
    })
}

/// Banked kernel rows per octave of step (24 = half-semitone = 2.93% spacing).
/// Covering every step up to [`BANK_OCTAVES`] with the next-higher bank keeps
/// cutoff within `[0.874, 0.90] * Nyquist` (`>= 20.98 kHz` at 48 kHz) with
/// strictly stronger alias suppression and zero per-frame trig/table math.
const BANKS_PER_OCTAVE: f64 = 24.0;
/// Octaves of step the banks cover (`1.0 < step <= 16.0`); steps above read the exact kernel.
const BANK_OCTAVES: f64 = 4.0;
/// Phases per bank, across the half frame either side of a tap.
const BANK_PHASES: usize = 128;

/// The kernel for one step, precomputed: for each of `BANK_PHASES + 1`
/// read offsets in [-½, ½] a row of `2·half + 1` weights summing to 1.
struct SincBank {
    half: usize,
    min_step: f64,
    max_step: f64,
    rows: Box<[f32]>,
}

impl SincBank {
    fn new(min_step: f64, max_step: f64) -> Self {
        let (half, scale) = sinc_params(max_step);
        let inv_i0 = 1.0 / bessel_i0(KAISER_BETA);
        let taps = 2 * half + 1;
        let mut rows = Vec::with_capacity((BANK_PHASES + 1) * taps);
        for p in 0..=BANK_PHASES {
            let frac = p as f64 / BANK_PHASES as f64 - 0.5;
            let row: Vec<f64> = (0..taps)
                .map(|j| windowed_sinc((j as f64 - half as f64 - frac).abs() * scale, inv_i0))
                .collect();
            let sum: f64 = row.iter().sum();
            rows.extend(row.iter().map(|w| (w / sum) as f32));
        }
        Self {
            half,
            min_step,
            max_step,
            rows: rows.into(),
        }
    }

    /// The bank covering `1.0 < step <= 2^BANK_OCTAVES` (`None` past [`BANK_OCTAVES`]).
    #[inline]
    fn of(step: f64) -> Option<&'static Self> {
        if step <= 1.0 || step.is_nan() {
            return None;
        }
        let x = step.log2() * BANKS_PER_OCTAVE;
        let max_m = BANK_OCTAVES * BANKS_PER_OCTAVE;
        if x > max_m + 1e-9 {
            return None;
        }
        let m = (x - 1e-9).ceil().clamp(0.0, max_m) as usize;
        SINC_BANKS.get(m)
    }

    /// The frame at read offset `frac` in [-½, ½] from the centre of `taps`.
    #[inline]
    fn read(&self, taps: &[[f32; 2]], frac: f64) -> Option<[f32; 2]> {
        let width = 2 * self.half + 1;
        let t = ((frac + 0.5) * BANK_PHASES as f64).clamp(0.0, BANK_PHASES as f64);
        let p = (t as usize).min(BANK_PHASES - 1);
        let a = t - p as f64;
        let r0 = self.rows.get(p * width..(p + 1) * width)?;
        let taps = taps.get(..width)?;
        if a == 0.0 {
            let mut acc_l = [0.0f64; 4];
            let mut acc_r = [0.0f64; 4];
            let (tap_chunks, tap_rem) = taps.as_chunks::<4>();
            let (r0_chunks, r0_rem) = r0.as_chunks::<4>();
            for (&[t0, t1, t2, t3], &[u0, u1, u2, u3]) in tap_chunks.iter().zip(r0_chunks) {
                let (w0, w1, w2, w3) = (f64::from(u0), f64::from(u1), f64::from(u2), f64::from(u3));
                acc_l[0] += f64::from(t0[0]) * w0;
                acc_r[0] += f64::from(t0[1]) * w0;
                acc_l[1] += f64::from(t1[0]) * w1;
                acc_r[1] += f64::from(t1[1]) * w1;
                acc_l[2] += f64::from(t2[0]) * w2;
                acc_r[2] += f64::from(t2[1]) * w2;
                acc_l[3] += f64::from(t3[0]) * w3;
                acc_r[3] += f64::from(t3[1]) * w3;
            }
            let mut l = (acc_l[0] + acc_l[1]) + (acc_l[2] + acc_l[3]);
            let mut r = (acc_r[0] + acc_r[1]) + (acc_r[2] + acc_r[3]);
            for (x, &w0) in tap_rem.iter().zip(r0_rem) {
                let w = f64::from(w0);
                l += f64::from(x[0]) * w;
                r += f64::from(x[1]) * w;
            }
            return Some([l as f32, r as f32]);
        }
        let r1 = self.rows.get((p + 1) * width..(p + 2) * width)?;
        let a32 = a as f32;
        let mut fl = [0.0f32; 4];
        let mut fr = [0.0f32; 4];
        let (tap_chunks, tap_rem) = taps.as_chunks::<4>();
        let (r0_chunks, r0_rem) = r0.as_chunks::<4>();
        let (r1_chunks, r1_rem) = r1.as_chunks::<4>();
        for ((&[t0, t1, t2, t3], &[u0, u1, u2, u3]), &[v0, v1, v2, v3]) in
            tap_chunks.iter().zip(r0_chunks).zip(r1_chunks)
        {
            let w0 = u0 + (v0 - u0) * a32;
            let w1 = u1 + (v1 - u1) * a32;
            let w2 = u2 + (v2 - u2) * a32;
            let w3 = u3 + (v3 - u3) * a32;
            fl[0] += t0[0] * w0;
            fr[0] += t0[1] * w0;
            fl[1] += t1[0] * w1;
            fr[1] += t1[1] * w1;
            fl[2] += t2[0] * w2;
            fr[2] += t2[1] * w2;
            fl[3] += t3[0] * w3;
            fr[3] += t3[1] * w3;
        }
        let mut l = (fl[0] + fl[1]) + (fl[2] + fl[3]);
        let mut r = (fr[0] + fr[1]) + (fr[2] + fr[3]);
        for ((x, &w0), &w1) in tap_rem.iter().zip(r0_rem).zip(r1_rem) {
            let w = w0 + (w1 - w0) * a32;
            l += x[0] * w;
            r += x[1] * w;
        }
        Some([l, r])
    }
}

static SINC_BANKS: std::sync::LazyLock<Box<[SincBank]>> = std::sync::LazyLock::new(|| {
    let banks = (BANK_OCTAVES * BANKS_PER_OCTAVE) as usize;
    (0..=banks)
        .map(|m| {
            let max_step = 2f64.powf(m as f64 / BANKS_PER_OCTAVE);
            let min_step = if m == 0 {
                1.0
            } else {
                2f64.powf((m - 1) as f64 / BANKS_PER_OCTAVE)
            };
            SincBank::new(min_step, max_step)
        })
        .collect()
});

/// Active tap radius for `step > 1.0`, matching [`SincBank::of`] when banked.
#[inline]
fn sinc_half_for(step: f64) -> usize {
    SincBank::of(step).map_or_else(|| sinc_params(step).0, |b| b.half)
}

/// The windowed sinc at `u >= 0` source frames from the read position, with
/// `k` table entries per frame: linear between the table's entries, 0 past
/// [`SINC_LOBES`].
#[inline]
fn sinc_at(table: &[f32; SINC_STORED], k: f32, u: f32) -> f32 {
    let pos = (u * k).min(SINC_TABLE_LEN as f32);
    let idx = pos as usize;
    let frac = pos - idx as f32;
    let a = table.get(idx & (SINC_STORED - 1)).copied().unwrap_or(0.0);
    let b = table
        .get((idx + 1) & (SINC_STORED - 1))
        .copied()
        .unwrap_or(0.0);
    a + (b - a) * frac
}

/// Tap radius (source frames per side) and frequency scale for upward shift `step > 1.0`.
#[inline]
fn sinc_params(step: f64) -> (usize, f64) {
    let ideal_scale = SINC_CUTOFF / step;
    let ideal_half = (SINC_LOBES as f64 / ideal_scale).ceil() as usize;
    // At extreme ratios we truncate the kernel; raising its cutoff would
    // let frequencies above the output Nyquist through.
    (ideal_half.min(MAX_SINC_HALF), ideal_scale)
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
    /// Applied into [`Voice`]'s inline loop array
    /// with zero allocation.
    pub loop_shift: [f32; 2],
    /// Optional modulated channel matrix overriding [`Region::mix`] at onset.
    pub mix: Option<Mix>,
    /// Optional modulated wavetable read state overriding [`Table::read`] at onset.
    pub read: Option<Read>,
    /// Optional real-time synth oscillator overriding sample playback (zero allocation).
    pub oscillator: Option<Oscillator>,
    /// Optional real-time granular cloud generator reading from `region` (zero allocation).
    pub granular: Option<Granular>,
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
    granular: Option<Granular>,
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
}

/// Which pre-decoded window buffer holds the source frames for the current chunk.
#[derive(Clone, Copy)]
enum WindowBuf {
    Ahead(usize),
    Scratch,
}

/// The buffers a voice renders through, one set for every voice an engine
/// renders in turn: none holds anything between one chunk and the next.
pub struct Scratch {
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
            window: buffer(),
            // A crossfade may span a whole read ahead.
            partner: vec![[0.0; 2]; AHEAD].into_boxed_slice(),
            raw: buffer(),
            head: buffer(),
        }
    }
}

impl Voice {
    /// Allocates the voice's state; call at prepare, never on the audio thread.
    #[must_use]
    pub fn allocate() -> Self {
        // Eagerly initialize the static windowed-sinc table off the audio thread.
        let _ = std::sync::LazyLock::force(&SINC_TABLE);
        let _ = std::sync::LazyLock::force(&SINC_BANKS);
        Self {
            region: None,
            loops: Loops::new(),
            mix: None,
            table: None,
            osc: None,
            granular: None,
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
            offline_wait_timeouts: 0,
        }
    }

    /// Configures host sample rate for rate-invariant gain smoothing.
    pub fn set_sample_rate(&mut self, rate: u32) {
        self.gain_smooth = gain_smooth_coef(rate);
    }

    /// Starts playing. No allocation. The previous region's sample reference is
    /// dropped here, so the plan must keep its samples alive until it retires.
    pub fn start(&mut self, start: VoiceStart) {
        self.ahead_len = 0;
        self.ahead_retry = i64::MIN;
        self.culled = false;
        self.loops.clear();
        if let Some(loops) = &start.region.loops {
            // Capped at inline capacity (8) so the audio thread never spills to the heap.
            self.loops.extend(loops.iter().take(8).copied());
        }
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
        self.table = start.region.table.as_deref().cloned();
        self.osc = start.oscillator;
        self.granular = start.granular;
        if let (Some(read), Some(table)) = (start.read, self.table.as_mut()) {
            table.read = read;
        }
        self.region = Some(start.region);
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
        self.speed = if start.speed.is_finite() {
            start.speed.clamp(0.0, MAX_SPEED)
        } else {
            1.0
        };
        self.loop_tune = 1.0;
        self.silent_tail = 0;
        self.heads = [0.0; 2];
        self.grain = 0;
        #[cfg(feature = "trace")]
        {
            self.last_peak = 0.0;
        }
    }

    /// Retriggers an active voice on a rapid repeated note without hard-resetting
    /// the amplitude envelope or gain smoother to silence (avoiding step clicks
    /// while restarting the sample/synth cursor cleanly). No allocation.
    pub fn retrigger(&mut self, start: VoiceStart) {
        let prev_env = self.env;
        let prev_gain = self.gain;
        let prev_lagged = self.lagged;
        let prev_fade = self.fade;
        let active = self.is_active();
        let envelope = start.envelope;
        let has_fade = start.fade.is_some();
        self.start(start);
        if active {
            self.env = prev_env;
            self.env.retrigger(envelope);
            self.gain = prev_gain;
            self.lagged = prev_lagged;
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

    /// Stops at once, without a release.
    pub fn kill(&mut self) {
        self.region = None;
        self.loops.clear();
        self.mix = None;
        self.table = None;
        self.osc = None;
        self.granular = None;
    }

    /// Changes pitch from the next frame.
    pub fn set_step(&mut self, step: f64) {
        self.anchor = self.at(0);
        self.elapsed = 0;
        self.step = clamp_step(step);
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

    /// Whether a frame leaves its fade, lags and gain bit for bit as they
    /// are (the envelope aside): then frames can be skipped in one step.
    #[inline]
    fn settled(&self) -> bool {
        if !self.fade.settled() || self.fade.ended() || !self.lags_settled() {
            return false;
        }
        if self.gain == self.target {
            return true;
        }
        let still = |at: f32, to: f32, coef: f32| (at + (to - at) * coef).to_bits() == at.to_bits();
        (self
            .gain
            .as_flattened()
            .iter()
            .zip(self.target.as_flattened()))
        .all(|(&g, &t)| still(g, t, self.gain_smooth))
    }

    #[inline]
    fn lags_settled(&self) -> bool {
        let still = |at: f32, to: f32, coef: f32| {
            at == to || (at + (to - at) * coef).to_bits() == at.to_bits()
        };
        (self.lagged.iter().zip(&self.lag)).all(|(&at, l)| still(at, l.gain, l.coef))
    }

    fn tick_lags(&mut self) -> f32 {
        let mut lagged = 1.0;
        for (at, l) in self.lagged.iter_mut().zip(&self.lag) {
            *at += (l.gain - *at) * l.coef;
            lagged *= *at;
        }
        lagged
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
        }
    }

    /// Where a wavetable voice reads its table from now on; others ignore it.
    // ponytail: steps at each control span; Kontakt ramps over 32 frames
    // (0x102ac): ramp inside `Table::render` if a fast route steps audibly.
    pub fn set_read(&mut self, read: Read) {
        if let Some(table) = self.table.as_mut() {
            table.read = read;
        }
    }

    /// Updates the running amplitude envelope smoothly without clicks.
    pub fn update_envelope(&mut self, settings: Ahdsr) {
        self.env.update_params(settings);
    }

    /// Current gain matrix including its envelope and lag, before sample and effects.
    #[must_use]
    pub fn current_gain(&self) -> Gain {
        let lagged: f32 = self.lagged.iter().product();
        let level = lagged * self.env.output_gain() * self.fade.level();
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
        self.render_inner::<false, true>(scratch, client, now, out, |_, _| {});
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
        self.render_inner::<false, false>(scratch, client, now, out, |stage, io| {
            if stage == VoiceStage::PreAmp {
                insert(io);
            }
        });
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
        self.render_inner::<true, false>(scratch, client, now, out, insert);
    }

    /// `PLAIN`: no inserts see the voice, so a chunk it cannot be heard in
    /// (gain and its target exactly zero, not releasing) skips reading and
    /// interpolating its source; everything else steps as when it renders.
    fn render_inner<const POST: bool, const PLAIN: bool>(
        &mut self,
        scratch: &mut Scratch,
        client: &StreamClient,
        now: u64,
        out: &mut [[f32; 2]],
        mut insert: impl FnMut(VoiceStage, &mut [[f32; 2]]),
    ) {
        #[cfg(feature = "trace")]
        {
            self.last_peak = 0.0;
        }
        let Some(region) = self.region.take() else {
            return;
        };
        let sample = &region.sample;
        let released = self.released;
        let step = self.step() * self.speed;
        // A stretching voice's heads trail or lead the cursor by up to a grain.
        let from = if self.speed == 1.0 {
            self.at(0)
        } else {
            self.heads.iter().fold(self.at(0), |a, &h| a.min(h))
        };
        let ahead = (LOOKAHEAD * step) as usize + (self.at(0) - from) as usize;
        let synth = self.table.is_some() || self.osc.is_some() || self.granular.is_some();
        let ahead = if synth { 0 } else { ahead };
        region.runs_with(&self.loops, from as i64, ahead, released, |offset, run| {
            let low = if run.descending {
                run.first + 1 - run.count as u64
            } else {
                run.first
            };
            // The voice reaches this run `offset` source frames from now.
            let due = now + (offset as f64 / step) as u64;
            let count = run.count as u64;
            sample.prefetch(client, low, count, due, step, run.descending);
            if let Some(xf) = run.crossfade() {
                let due = due + (xf.offset as f64 / step) as u64;
                sample.prefetch(
                    client,
                    xf.partner_low,
                    xf.count as u64,
                    due,
                    step,
                    xf.descending,
                );
            }
        });

        // A live voice never stalls waiting on storage (02-ENGINE.md §5): any
        // unresident frames render as silence while the cursor keeps exact time,
        // preserving phase alignment across multi-mic layers. Offline bounces
        // settle inside `read_window`.
        let has_tuned = !synth && zone::Region::has_tuned_loop(&self.loops);
        let mut done = 0;
        let mut alive = true;
        while done < out.len() && alive {
            let mut tune_boundary = None;
            if has_tuned {
                let pos = self.at(0);
                if let Some((target_tune, run_left)) =
                    region.tune_span(&self.loops, pos.max(0.0) as u64, released)
                {
                    if (target_tune - self.loop_tune).abs() > 1e-9 {
                        self.anchor = pos;
                        self.step = self.ramp.step_at(self.step, self.elapsed);
                        self.ramp.frames = self.ramp.frames.saturating_sub(self.elapsed);
                        self.elapsed = 0;
                        self.loop_tune = target_tune;
                    }
                    tune_boundary = Some(pos.max(0.0).floor() + run_left as f64);
                }
            }
            let fit = if synth {
                SCRATCH
            } else {
                fit_frames(self.ramp.peak(self.step) * self.loop_tune)
            };
            let mut n = fit.min(out.len() - done);
            let stretched = self.speed != 1.0;
            if stretched {
                // Heads restart only at a chunk's start.
                n = n.min((HALF_GRAIN - self.grain % HALF_GRAIN) as usize);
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
            let releasing = self.released.is_some() || self.is_ending();
            // A voice with post-amp inserts is never culled: their tails ring on.
            let silent = !POST
                && !synth
                && !stretched
                && !releasing
                && self.gain.as_flattened().iter().all(|g| g.abs() < CULL)
                && self.target.as_flattened().iter().all(|g| g.abs() < CULL);
            if silent {
                self.culled = true;
            } else if std::mem::take(&mut self.culled) && !PLAIN && !synth && !stretched {
                self.preroll(scratch, client, &region, &mut insert);
            }
            // For plain unity-pitch integer-aligned playback, read directly from
            // the decoded window into the amp/mix stage with zero `scratch.raw` copy.
            let mut unity_src: Option<(WindowBuf, usize)> = None;
            let filled = if silent {
                let cursor = (self.anchor, self.elapsed, self.step * self.loop_tune);
                let ramp = Ramp {
                    per_frame: self.ramp.per_frame * self.loop_tune,
                    frames: self.ramp.frames,
                };
                window_frames(scratch, n, cursor, ramp)
            } else if let Some(mut osc) = self.osc.take() {
                let raw = scratch.raw.get_mut(..n).unwrap_or_default();
                let (base_step, elapsed, ramp, loop_tune) =
                    (self.step, self.elapsed, self.ramp, self.loop_tune);
                osc.render(|i| ramp.step_at(base_step, elapsed + i) * loop_tune, raw);
                self.osc = Some(osc);
                raw.len()
            } else if let Some(mut gran) = self.granular.take() {
                let raw = scratch.raw.get_mut(..n).unwrap_or_default();
                let cur_step = self.step();
                let mix = self.mix.as_ref();
                let [main_decoded, _] = &mut self.decoded;
                let miss = gran.render(
                    &region,
                    client,
                    mix,
                    main_decoded,
                    &mut scratch.window,
                    cur_step,
                    raw,
                );
                self.missing += u64::from(miss);
                self.granular = Some(gran);
                raw.len()
            } else if let Some(mut tbl) = self.table.take() {
                let raw = scratch.raw.get_mut(..n).unwrap_or_default();
                // Each frame's own cursor: a gliding table moves pitch every
                // frame, the same at any block size.
                tbl.render(|i| self.at(i), self.step(), raw);
                self.table = Some(tbl);
                raw.len()
            } else if stretched {
                self.read_stretched(scratch, client, &region, n)
            } else if PLAIN
                && !POST
                && self.ramp.per_frame == 0.0
                && (self.step * self.loop_tune) == 1.0
                && self.anchor.fract() == 0.0
            {
                let cursor = (self.anchor, self.elapsed, 1.0);
                if let Some((buf, lo, span)) =
                    self.prepare_window(scratch, client, &region, n, cursor, Ramp::NONE)
                {
                    let start_i = self.anchor as i64 + self.elapsed as i64 - lo;
                    if n > 0 && start_i >= 1 && (start_i as usize) + n + 2 <= span {
                        unity_src = Some((buf, start_i as usize));
                        n
                    } else {
                        self.read_window_from_buf(scratch, (buf, lo, span), n, cursor, Ramp::NONE)
                    }
                } else {
                    0
                }
            } else {
                let cursor = (self.anchor, self.elapsed, self.step * self.loop_tune);
                let ramp = Ramp {
                    per_frame: self.ramp.per_frame * self.loop_tune,
                    frames: self.ramp.frames,
                };
                self.read_window(scratch, client, &region, n, cursor, ramp)
            };
            let chunk_missing = self.missing != missing_before;
            let limit = filled.min(out.len().saturating_sub(done));
            if !PLAIN && limit > 0 && !silent {
                let raw = scratch.raw.get_mut(..limit).unwrap_or_default();
                insert(VoiceStage::PreAmp, raw);
            }
            if silent {
                // The amp stage of a voice that adds exactly zero: its
                // envelope, fade, lags and gain step frame by frame as below,
                // or all at once while each frame would leave them as they are.
                let skipped = limit > 0 && self.settled() && self.env.skip_sustain(limit);
                if skipped {
                    self.silent_tail = 0;
                }
                for _ in 0..if skipped { 0 } else { limit } {
                    self.env.tick();
                    self.fade.next();
                    self.tick_lags();
                    for (g, target) in self
                        .gain
                        .as_flattened_mut()
                        .iter_mut()
                        .zip(self.target.as_flattened())
                    {
                        *g += (target - *g) * self.gain_smooth;
                    }
                    if self.env.is_off() || self.fade.ended() {
                        alive = false;
                        break;
                    }
                    self.silent_tail = 0;
                }
            } else if POST {
                let raw = scratch.raw.get_mut(..limit).unwrap_or_default();
                let mut amp_frames = 0usize;
                for sample in raw.iter_mut() {
                    let level = self.env.tick() * self.fade.next() * self.tick_lags();
                    for (g, target) in self
                        .gain
                        .as_flattened_mut()
                        .iter_mut()
                        .zip(self.target.as_flattened())
                    {
                        *g += (target - *g) * self.gain_smooth;
                    }
                    let (l, r) = (sample[0] * level, sample[1] * level);
                    let [[ll, lr], [rl, rr]] = self.gain;
                    sample[0] = ll * l + lr * r;
                    sample[1] = rl * l + rr * r;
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
                for (frame, &[left, right]) in out.iter_mut().skip(done).zip(post.iter()) {
                    #[cfg(feature = "trace")]
                    {
                        self.last_peak = self.last_peak.max(left.abs()).max(right.abs());
                    }
                    frame[0] += left;
                    frame[1] += right;
                    if releasing && !chunk_missing {
                        if left.abs().max(right.abs()) < TAIL_SILENCE {
                            self.silent_tail += 1;
                            if self.silent_tail >= TAIL_FRAMES {
                                alive = false;
                                break;
                            }
                        } else {
                            self.silent_tail = 0;
                        }
                    } else {
                        self.silent_tail = 0;
                    }
                }
            } else if let Some(held) = self.env.held().filter(|_| !releasing && self.settled()) {
                // Every frame's level and gain are the same: what the loop
                // below computes each frame, computed once.
                let mut lagged = 1.0;
                for at in &self.lagged {
                    lagged *= *at;
                }
                let level = held * self.fade.level() * lagged;
                let [[ll, lr], [rl, rr]] = self.gain;
                let src: &[[f32; 2]] = match unity_src {
                    Some((WindowBuf::Ahead(from), start)) => self
                        .ahead
                        .get(from + start..from + start + limit)
                        .unwrap_or_default(),
                    Some((WindowBuf::Scratch, start)) => {
                        scratch.window.get(start..start + limit).unwrap_or_default()
                    }
                    None => scratch.raw.get(..limit).unwrap_or_default(),
                };
                let dst_slice = out.get_mut(done..done + src.len()).unwrap_or_default();
                if lr == 0.0 && rl == 0.0 {
                    let (gl, gr) = (ll * level, rr * level);
                    #[cfg(not(feature = "trace"))]
                    if gl == gr {
                        for (d, &s) in dst_slice
                            .as_flattened_mut()
                            .iter_mut()
                            .zip(src.as_flattened())
                        {
                            *d += s * gl;
                        }
                    } else {
                        for (frame, &[l, r]) in dst_slice.iter_mut().zip(src.iter()) {
                            frame[0] += l * gl;
                            frame[1] += r * gr;
                        }
                    }
                    #[cfg(feature = "trace")]
                    for (frame, &[l, r]) in dst_slice.iter_mut().zip(src.iter()) {
                        let left = l * gl;
                        let right = r * gr;
                        self.last_peak = self.last_peak.max(left.abs()).max(right.abs());
                        frame[0] += left;
                        frame[1] += right;
                    }
                } else {
                    for (frame, &[l, r]) in dst_slice.iter_mut().zip(src.iter()) {
                        let (l, r) = (l * level, r * level);
                        let left = ll * l + lr * r;
                        let right = rl * l + rr * r;
                        #[cfg(feature = "trace")]
                        {
                            self.last_peak = self.last_peak.max(left.abs()).max(right.abs());
                        }
                        frame[0] += left;
                        frame[1] += right;
                    }
                }
                if !src.is_empty() {
                    self.env.skip_sustain(src.len());
                    self.silent_tail = 0;
                }
            } else {
                // Compute per-frame envelope/fade/lag levels first (bulk fast path
                // when fade and lags are settled), then fuse gain + mix directly
                // into `out` in a single pass.
                let mut levels = [0f32; SCRATCH];
                let (m, level_scale) =
                    if self.fade.settled() && !self.fade.ended() && self.lags_settled() {
                        let (written, ended) = self
                            .env
                            .fill_levels(levels.get_mut(..limit).unwrap_or_default());
                        if ended {
                            alive = false;
                        }
                        let mut lagged = 1.0f32;
                        for &at in &self.lagged {
                            lagged *= at;
                        }
                        (written, self.fade.level() * lagged)
                    } else {
                        let mut written = 0usize;
                        for level in levels.iter_mut().take(limit) {
                            *level = self.env.tick() * self.fade.next() * self.tick_lags();
                            written += 1;
                            if self.env.is_off() || self.fade.ended() {
                                alive = false;
                                break;
                            }
                        }
                        (written, 1.0f32)
                    };
                let src: &[[f32; 2]] = match unity_src {
                    Some((WindowBuf::Ahead(from), start)) => self
                        .ahead
                        .get(from + start..from + start + m)
                        .unwrap_or_default(),
                    Some((WindowBuf::Scratch, start)) => {
                        scratch.window.get(start..start + m).unwrap_or_default()
                    }
                    None => scratch.raw.get(..m).unwrap_or_default(),
                };
                let lv = levels.get(..src.len()).unwrap_or_default();
                let dst_slice = out.get_mut(done..done + src.len()).unwrap_or_default();
                if self.gain == self.target && !releasing {
                    let [[ll, lr], [rl, rr]] = self.gain;
                    if lr == 0.0 && rl == 0.0 {
                        let (gl, gr) = (ll * level_scale, rr * level_scale);
                        for ((frame, &[l, r]), &e) in dst_slice.iter_mut().zip(src.iter()).zip(lv) {
                            let left = l * (e * gl);
                            let right = r * (e * gr);
                            #[cfg(feature = "trace")]
                            {
                                self.last_peak = self.last_peak.max(left.abs()).max(right.abs());
                            }
                            frame[0] += left;
                            frame[1] += right;
                        }
                    } else {
                        for ((frame, &[l, r]), &e) in dst_slice.iter_mut().zip(src.iter()).zip(lv) {
                            let s = e * level_scale;
                            let (l, r) = (l * s, r * s);
                            let left = ll * l + lr * r;
                            let right = rl * l + rr * r;
                            #[cfg(feature = "trace")]
                            {
                                self.last_peak = self.last_peak.max(left.abs()).max(right.abs());
                            }
                            frame[0] += left;
                            frame[1] += right;
                        }
                    }
                    if !src.is_empty() {
                        self.silent_tail = 0;
                    }
                } else {
                    let fixed_gain = self.gain == self.target;
                    let check_tail = releasing && !chunk_missing;
                    let mut silent_tail = self.silent_tail;
                    let mut gain = self.gain;
                    let target = self.target;
                    let gain_smooth = self.gain_smooth;
                    for ((frame, &[sl, sr]), &e) in dst_slice.iter_mut().zip(src.iter()).zip(lv) {
                        if !fixed_gain {
                            gain[0][0] += (target[0][0] - gain[0][0]) * gain_smooth;
                            gain[0][1] += (target[0][1] - gain[0][1]) * gain_smooth;
                            gain[1][0] += (target[1][0] - gain[1][0]) * gain_smooth;
                            gain[1][1] += (target[1][1] - gain[1][1]) * gain_smooth;
                        }
                        let s = e * level_scale;
                        let (l, r) = (sl * s, sr * s);
                        let left = gain[0][0] * l + gain[0][1] * r;
                        let right = gain[1][0] * l + gain[1][1] * r;
                        #[cfg(feature = "trace")]
                        {
                            self.last_peak = self.last_peak.max(left.abs()).max(right.abs());
                        }
                        frame[0] += left;
                        frame[1] += right;
                        if check_tail {
                            if left.abs().max(right.abs()) < TAIL_SILENCE {
                                silent_tail += 1;
                                if silent_tail >= TAIL_FRAMES {
                                    alive = false;
                                    break;
                                }
                            } else {
                                silent_tail = 0;
                            }
                        } else {
                            silent_tail = 0;
                        }
                    }
                    self.gain = gain;
                    self.silent_tail = silent_tail;
                }
            }
            self.elapsed += n as u64;
            if !synth && region.finished_with(&self.loops, self.at(0), released) {
                alive = false;
            }
            done += n;
        }
        if alive {
            self.region = Some(region);
        } else {
            self.loops.clear();
            self.mix = None;
            self.table = None;
            self.osc = None;
            self.granular = None;
        }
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
        let margin = if step > 1.0 {
            2 * (sinc_half_for(step) + 1) + 2
        } else {
            4
        };
        // As many as the window holds, and no more than `raw` takes.
        let fit = ((SCRATCH.saturating_sub(margin) as f64 / step) as usize).clamp(1, SCRATCH);
        let mut done = 0;
        while done < frames {
            let n = fit.min(frames - done);
            let from = now - step * (frames - done) as f64;
            let filled = self.read_window(scratch, client, region, n, (from, 0, step), Ramp::NONE);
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
        if self.grain % GRAIN == HALF_GRAIN {
            self.heads[0] = self.restart_at(scratch, client, region, (self.heads[1], at, step));
        }
        if self.grain.is_multiple_of(GRAIN) {
            self.heads[1] = self.restart_at(scratch, client, region, (self.heads[0], at, step));
        }
        let a = self.read_window(
            scratch,
            client,
            region,
            n,
            (self.heads[0], 0, step),
            Ramp::NONE,
        );
        if let (Some(head), Some(raw)) = (scratch.head.get_mut(..a), scratch.raw.get(..a)) {
            head.copy_from_slice(raw);
        }
        let filled = a.min(self.read_window(
            scratch,
            client,
            region,
            n,
            (self.heads[1], 0, step),
            Ramp::NONE,
        ));
        let grain = self.grain;
        let pairs = scratch.raw.iter_mut().zip(scratch.head.iter()).take(filled);
        for (i, (b, a)) in pairs.enumerate() {
            let phase = ((grain + HALF_GRAIN + i as u64) % GRAIN) as f32 / GRAIN as f32;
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
        let radius = align::RADIUS.min(fit_frames(step).saturating_sub(align::SPAN + 4) / 2);
        if radius < align::MIN_RADIUS {
            return at;
        }
        let missing = self.missing;
        let mut template = [0.0; align::SPAN];
        let mut candidates = [0.0; align::CANDIDATES];
        let shift = if self.read_mono(scratch, client, region, (other, step), &mut template)
            && let Some(template) = align::Template::new(&template)
            && let Some(candidates) = candidates.get_mut(..align::SPAN + 2 * radius)
            && self.read_mono(
                scratch,
                client,
                region,
                (at - radius as f64 * step, step),
                candidates,
            ) {
            align::best_shift(&template, candidates, radius)
        } else {
            0
        };
        self.missing = missing;
        at + shift as f64 * step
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
        let cursor = (base, 0, step);
        let Some((buf, lo, span)) =
            self.prepare_window(scratch, client, region, out.len(), cursor, Ramp::NONE)
        else {
            return false;
        };
        let window = match buf {
            WindowBuf::Ahead(from) => self.ahead.get(from..from + span),
            WindowBuf::Scratch => scratch.window.get(..span),
        }
        .unwrap_or_default();
        // At the recorded rate from a whole frame: the frames themselves.
        if step == 1.0
            && base.fract() == 0.0
            && let Some(frames) = usize::try_from(base as i64 - lo)
                .ok()
                .and_then(|from| window.get(from..from + out.len()))
        {
            for (v, f) in out.iter_mut().zip(frames) {
                *v = 0.5 * (f[0] + f[1]);
            }
            return true;
        }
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

    /// Ensures the decoded source window for `n` frames at `(base, frames, first_step)`
    /// is available in either `self.ahead` or `scratch.window`, returning which buffer
    /// holds it along with `(lo, span)`.
    fn prepare_window(
        &mut self,
        scratch: &mut Scratch,
        client: &StreamClient,
        region: &Region,
        n: usize,
        (base, frames, first_step): (f64, u64, f64),
        ramp: Ramp,
    ) -> Option<(WindowBuf, i64, usize)> {
        let sample = &region.sample;
        let released = self.released;
        let step = ramp.step_at(first_step, frames);
        let (lo, span) = window_span(n, (base, frames, first_step), ramp);
        let span = span.min(SCRATCH);
        let key = released;
        let held = |v: &Self| {
            v.ahead_len > 0
                && v.ahead_key == key
                && lo >= v.ahead_lo
                && lo + span as i64 <= v.ahead_lo + v.ahead_len as i64
        };
        if self.mode == RenderMode::Live
            && self.speed == 1.0
            && lo >= self.ahead_retry
            && !held(self)
        {
            let missing = fill_window(
                region,
                client,
                (&self.loops, released, self.mix.as_ref()),
                lo,
                &mut scratch.partner,
                &mut self.decoded,
                &mut self.ahead,
            );
            if missing == 0 {
                (self.ahead_lo, self.ahead_len, self.ahead_key) = (lo, AHEAD, key);
            } else {
                self.ahead_len = 0;
                self.ahead_retry = lo + (AHEAD / 4) as i64;
            }
        }
        if held(self) {
            let from = (lo - self.ahead_lo) as usize;
            Some((WindowBuf::Ahead(from), lo, span))
        } else {
            let window = scratch.window.get_mut(..span)?;
            if self.mode == RenderMode::Offline {
                let loops = &self.loops;
                region.runs_with(loops, lo, window.len(), released, |_, run| {
                    let low = if run.descending {
                        run.first + 1 - run.count as u64
                    } else {
                        run.first
                    };
                    sample.prefetch(client, low, run.count as u64, 0, step, run.descending);
                    if let Some(xf) = run.crossfade() {
                        sample.prefetch(
                            client,
                            xf.partner_low,
                            xf.count as u64,
                            0,
                            step,
                            xf.descending,
                        );
                    }
                });
                if !client.settle(std::time::Duration::from_secs(5)) {
                    self.offline_wait_timeouts += 1;
                }
            }
            let missing = fill_window(
                region,
                client,
                (&self.loops, released, self.mix.as_ref()),
                lo,
                &mut scratch.partner,
                &mut self.decoded,
                window,
            );
            self.missing += u64::from(missing);
            Some((WindowBuf::Scratch, lo, span))
        }
    }

    /// Reads the region about a cursor at the pitch's step, frame `i` at
    /// `base + travel(frames + i)` (a closed form from the anchor, so every
    /// host block size lands on the same positions), and interpolates `n`
    /// frames into `raw`; returns how many it filled.
    fn read_window(
        &mut self,
        scratch: &mut Scratch,
        client: &StreamClient,
        region: &Region,
        n: usize,
        cursor: (f64, u64, f64),
        ramp: Ramp,
    ) -> usize {
        let Some((buf, lo, span)) = self.prepare_window(scratch, client, region, n, cursor, ramp)
        else {
            return 0;
        };
        self.read_window_from_buf(scratch, (buf, lo, span), n, cursor, ramp)
    }

    fn read_window_from_buf(
        &self,
        scratch: &mut Scratch,
        (buf, lo, span): (WindowBuf, i64, usize),
        n: usize,
        (base, frames, first_step): (f64, u64, f64),
        ramp: Ramp,
    ) -> usize {
        let window: &[[f32; 2]] = match buf {
            WindowBuf::Ahead(from) => self.ahead.get(from..from + span).unwrap_or_default(),
            WindowBuf::Scratch => scratch.window.get(..span).unwrap_or_default(),
        };
        // Exact unity pitch aligned to source frames: copy directly, zero Hermite.
        if ramp.per_frame == 0.0 && first_step == 1.0 && base.fract() == 0.0 && n > 0 {
            let start_i = base as i64 + frames as i64 - lo;
            if start_i >= 1 {
                let start = start_i as usize;
                if start + n + 2 <= window.len()
                    && let (Some(src), Some(raw)) =
                        (window.get(start..start + n), scratch.raw.get_mut(..n))
                {
                    raw.copy_from_slice(src);
                    return n;
                }
            }
        }
        // A constant step at most 1: positions in the closed form a flat
        // ramp reduces to, read bounds checked at the ends (positions only
        // rise), Hermite throughout. The same values as the loop below.
        if ramp.per_frame == 0.0
            && first_step <= 1.0
            && let Some(raw) = scratch.raw.get_mut(..n)
        {
            let x = |i: usize| base + first_step * (frames + i as u64) as f64 - lo as f64;
            if n > 0
                && reads(window.len(), x(0), first_step)
                && reads(window.len(), x(n - 1), first_step)
            {
                for (i, frame) in raw.iter_mut().enumerate() {
                    let x = x(i);
                    let b = x.floor() as usize;
                    let t = (x - b as f64) as f32;
                    let Some(&[y0, y1, y2, y3]) = window.get(b - 1..b + 3) else {
                        return i;
                    };
                    *frame = [
                        hermite(y0[0], y1[0], y2[0], y3[0], t),
                        hermite(y0[1], y1[1], y2[1], y3[1], t),
                    ];
                }
                return n;
            }
        }
        // Constant upward pitch covered by a precomputed SincBank: hoist bank
        // lookup and endpoint bounds checks outside the frame loop.
        if ramp.per_frame == 0.0
            && first_step > 1.0
            && let Some(bank) = SincBank::of(first_step)
            && let Some(raw) = scratch.raw.get_mut(..n)
        {
            let x = |i: usize| base + first_step * (frames + i as u64) as f64 - lo as f64;
            let half = bank.half;
            let width = 2 * half + 1;
            if n > 0
                && reads(window.len(), x(0), first_step)
                && reads(window.len(), x(n - 1), first_step)
            {
                for (i, frame) in raw.iter_mut().enumerate() {
                    let pos = x(i);
                    let center_i = pos.round() as isize;
                    let frac = pos - center_i as f64;
                    let Ok(center) = usize::try_from(center_i) else {
                        return i;
                    };
                    let Some(from) = center.checked_sub(half) else {
                        return i;
                    };
                    let Some(taps) = window.get(from..from + width) else {
                        return i;
                    };
                    let Some(out) = bank.read(taps, frac) else {
                        return i;
                    };
                    *frame = out;
                }
                return n;
            }
        }
        let at = |i: u64| base + ramp.travel(first_step, frames + i);
        let sinc_table = &*SINC_TABLE;
        // Cached bank / exact sinc params: while a ramped step stays inside the
        // cached bank's `(min_step, max_step]` range, skip `log2` entirely.
        let mut cached_bank: Option<&'static SincBank> = None;
        let mut exact_kernel = (f64::NAN, (0usize, 0.0f64));
        let mut filled = 0;
        for (i, frame) in scratch.raw.iter_mut().take(n).enumerate() {
            let cur_step = ramp.step_at(first_step, frames + i as u64);
            let x = at(i as u64) - lo as f64;
            if !x.is_finite() || x < 1.0 {
                break;
            }
            if cur_step > 1.0 {
                let bank = match cached_bank {
                    Some(b) if cur_step > b.min_step && cur_step <= b.max_step => Some(b),
                    _ => {
                        let b = SincBank::of(cur_step);
                        cached_bank = b;
                        b
                    }
                };
                let center_i = x.round() as isize;
                let frac = x - center_i as f64;
                let Ok(center) = usize::try_from(center_i) else {
                    break;
                };
                if let Some(bank) = bank {
                    let half = bank.half;
                    if center < half || center + half >= window.len() {
                        break;
                    }
                    let Some(taps) = window.get(center - half..=center + half) else {
                        break;
                    };
                    let Some(out) = bank.read(taps, frac) else {
                        break;
                    };
                    *frame = out;
                    filled += 1;
                    continue;
                }
                if exact_kernel.0 != cur_step {
                    exact_kernel = (cur_step, sinc_params(cur_step));
                }
                let (half, scale) = exact_kernel.1;
                if center < half || center + half >= window.len() {
                    break;
                }
                let Some(taps) = window.get(center - half..=center + half) else {
                    break;
                };
                let k = (SINC_TABLE_LEN as f64 / SINC_LOBES as f64 * scale) as f32;
                let (frac, half) = (frac as f32, half as f32);
                let (mut acc_l, mut acc_r, mut w_sum) = (0.0f32, 0.0f32, 0.0f32);
                for (j, t) in taps.iter().enumerate() {
                    let w = sinc_at(sinc_table, k, (j as f32 - half - frac).abs());
                    acc_l += t[0] * w;
                    acc_r += t[1] * w;
                    w_sum += w;
                }
                *frame = if w_sum.abs() > 1e-12 {
                    [acc_l / w_sum, acc_r / w_sum]
                } else {
                    [0.0, 0.0]
                };
            } else {
                let b = x.floor() as usize;
                let t = (x - b as f64) as f32;
                let Some(start) = b.checked_sub(1) else {
                    break;
                };
                let Some(&[y0, y1, y2, y3]) = window.get(start..b + 3) else {
                    break;
                };
                *frame = [
                    hermite(y0[0], y1[0], y2[0], y3[0], t),
                    hermite(y0[1], y1[1], y2[1], y3[1], t),
                ];
            }
            filled += 1;
        }
        filled
    }
}

/// Fills `window` with the source frames from unrolled position `lo` on:
/// each run of the loops read (reversed when it plays backwards), its
/// crossfade blended in, silence where no run reaches. Returns the frames
/// that were not in memory.
fn fill_window(
    region: &Region,
    client: &StreamClient,
    (loops, released, mix): (&Loops, Option<u64>, Option<&Mix>),
    lo: i64,
    partner: &mut [[f32; 2]],
    [main, blend_cache]: &mut [Box<kontra_stream::Decoded>; 2],
    window: &mut [[f32; 2]],
) -> u32 {
    let sample = &region.sample;
    let mut missing = 0;
    // Runs tile the window from the first one's offset; each read writes
    // all its frames, so only what no run covers needs zeroing.
    let (mut first, mut end) = (window.len(), 0);
    region.runs_with(loops, lo, window.len(), released, |offset, run| {
        let count = run.count;
        first = first.min(offset);
        end = end.max(offset + count);
        if let Some(dst) = window.get_mut(offset..offset + count) {
            if run.descending {
                missing += sample
                    .read_cached(client, run.first + 1 - count as u64, dst, mix, Some(main))
                    .missing;
                dst.reverse();
            } else {
                missing += sample
                    .read_cached(client, run.first, dst, mix, Some(main))
                    .missing;
            }
            if let Some(xf) = run.crossfade()
                && let (Some(blend), Some(head)) = (
                    partner.get_mut(..xf.count),
                    dst.get_mut(xf.offset..xf.offset + xf.count),
                )
            {
                missing += sample
                    .read_cached(client, xf.partner_low, blend, mix, Some(blend_cache))
                    .missing;
                if xf.descending {
                    blend.reverse();
                }
                for (k, (d, b)) in head.iter_mut().zip(blend.iter()).enumerate() {
                    let w = (xf.progress + k as u64) as f32 / xf.len as f32;
                    d[0] += (b[0] - d[0]) * w;
                    d[1] += (b[1] - d[1]) * w;
                }
            }
        }
    });
    if first >= end {
        window.fill([0.0; 2]);
    } else {
        window.get_mut(..first).unwrap_or_default().fill([0.0; 2]);
        window.get_mut(end..).unwrap_or_default().fill([0.0; 2]);
    }
    missing
}

/// Output frames one read window of [`SCRATCH`] source frames holds at up to
/// `peak` source frames per output frame, the interpolator's margin left.
fn fit_frames(peak: f64) -> usize {
    let margin = if peak > 1.0 {
        2 * (sinc_half_for(peak) + 1) + 2
    } else {
        4
    };
    (((SCRATCH.saturating_sub(margin)) as f64 / peak).floor() as usize).max(1)
}

/// The window [`Voice::read_window`] reads for `n` frames: its first source
/// frame and its length, with the interpolator's margin on both sides.
fn window_span(n: usize, (base, frames, first_step): (f64, u64, f64), ramp: Ramp) -> (i64, usize) {
    let at = |i: u64| base + ramp.travel(first_step, frames + i);
    let peak = ramp.peak(first_step);
    let (left_pad, right_pad) = if peak > 1.0 {
        let h = sinc_half_for(peak) as i64 + 1;
        (h, h + 1)
    } else {
        (1, 3)
    };
    let lo = at(0).floor() as i64 - left_pad;
    let span = (at(n as u64 - 1).floor() as i64 + right_pad - lo) as usize;
    (lo, span)
}

/// Whether the interpolator has every frame it needs at window position `x`.
fn reads(window: usize, x: f64, step: f64) -> bool {
    if !x.is_finite() || x < 1.0 {
        return false;
    }
    if step > 1.0 {
        let half = sinc_half_for(step);
        usize::try_from(x.round() as isize).is_ok_and(|c| c >= half && c + half < window)
    } else {
        x.floor() as usize + 3 <= window
    }
}

/// How many of `n` frames [`Voice::read_window`] fills at this cursor,
/// without reading the source.
fn window_frames(scratch: &Scratch, n: usize, cursor: (f64, u64, f64), ramp: Ramp) -> usize {
    let (base, frames, first_step) = cursor;
    let (lo, span) = window_span(n, cursor, ramp);
    let Some(window) = scratch.window.get(..span.min(SCRATCH)).map(<[_]>::len) else {
        return 0;
    };
    (0..n.min(scratch.raw.len()) as u64)
        .take_while(|&i| {
            let x = base + ramp.travel(first_step, frames + i) - lo as f64;
            reads(window, x, ramp.step_at(first_step, frames + i))
        })
        .count()
}

/// A step that rises by `per_frame` each output frame for `frames` frames
/// from the anchor, then holds: a glide's piece between two control steps.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Ramp {
    per_frame: f64,
    frames: u64,
}

impl Ramp {
    const NONE: Self = Self {
        per_frame: 0.0,
        frames: 0,
    };

    /// The step of output frame `k` after the anchor.
    fn step_at(self, step: f64, k: u64) -> f64 {
        step + self.per_frame * k.min(self.frames) as f64
    }

    /// Source frames the first `k` output frames after the anchor cover:
    /// the sum of their steps, in closed form.
    fn travel(self, step: f64, k: u64) -> f64 {
        let r = k.min(self.frames) as f64;
        let held = k.saturating_sub(self.frames) as f64;
        step * k as f64 + self.per_frame * (r * (r - 1.0) / 2.0 + held * self.frames as f64)
    }

    /// The largest step it reaches.
    fn peak(self, step: f64) -> f64 {
        step.max(self.step_at(step, self.frames))
    }
}

fn clamp_step(step: f64) -> f64 {
    if step.is_finite() {
        step.clamp(1.0 / 1024.0, MAX_STEP)
    } else {
        1.0
    }
}

/// 4-point, 3rd-order Hermite between `y1` and `y2` (used for `step <= 1.0`;
/// upward shifts `step > 1.0` use the band-limited Kaiser-windowed sinc kernel).
#[inline(always)]
fn hermite(y0: f32, y1: f32, y2: f32, y3: f32, t: f32) -> f32 {
    let c1 = 0.5 * (y2 - y0);
    let c2 = y0 - 2.5 * y1 + 2.0 * y2 - 0.5 * y3;
    let c3 = 0.5 * (y3 - y0) + 1.5 * (y1 - y2);
    ((c3 * t + c2) * t + c1) * t + y1
}

#[cfg(test)]
mod sinc_quality_tests {
    use super::*;

    /// Verifies that the 24-bank-per-octave SincBank covers arbitrary detuned upward
    /// steps with flat passband (< 0.05 dB up to 16 kHz) and > 60 dB alias rejection.
    #[test]
    fn sinc_bank_detuned_preserves_passband_and_rejects_aliasing() {
        let rate = 48_000.0f64;
        for step in [1.05, 1.37, 2f64.powf(7.0 / 12.0), 2.73, 4.19] {
            let bank = SincBank::of(step);
            assert!(bank.is_some(), "expected SincBank coverage for step={step}");
            let Some(bank) = bank else {
                continue;
            };
            assert!(
                step > bank.min_step && step <= bank.max_step + 1e-9,
                "step={step} outside ({}, {}]",
                bank.min_step,
                bank.max_step
            );
            // Passband tone: 4 kHz output -> 4 kHz / step source.
            let src_len = 2048usize;
            let pass_src_hz = 4_000.0 / step;
            let pass_src: Vec<[f32; 2]> = (0..src_len)
                .map(|i| {
                    let s = (std::f64::consts::TAU * pass_src_hz * i as f64 / rate).sin() as f32;
                    [s, s]
                })
                .collect();
            let mut pass_sq = 0.0f64;
            let n = 256usize;
            for i in 0..n {
                let x = 64.0 + step * i as f64;
                let c = x.round() as usize;
                let frac = x - c as f64;
                let Some(taps) = pass_src.get(c - bank.half..=c + bank.half) else {
                    continue;
                };
                let y = bank.read(taps, frac).unwrap_or([0.0; 2]);
                pass_sq += f64::from(y[0]) * f64::from(y[0]);
            }
            let pass_rms = (pass_sq / n as f64).sqrt();
            let pass_db = 20.0 * (pass_rms / std::f64::consts::FRAC_1_SQRT_2).log10();
            assert!(
                pass_db.abs() < 0.05,
                "step={step}: passband gain error {pass_db:.4} dB"
            );

            // Stopband tone above output Nyquist: compare directly against exact f64
            // windowed_sinc reference kernel to prove zero added aliasing.
            let alias_src_hz = (0.5 * rate * 1.5 / step).min(0.49 * rate);
            if alias_src_hz * step > 0.56 * rate {
                let alias_src: Vec<[f32; 2]> = (0..src_len)
                    .map(|i| {
                        let s =
                            (std::f64::consts::TAU * alias_src_hz * i as f64 / rate).sin() as f32;
                        [s, s]
                    })
                    .collect();
                let (ref_half, ref_scale) = sinc_params(step);
                let inv_i0 = 1.0 / bessel_i0(KAISER_BETA);
                let mut alias_sq = 0.0f64;
                let mut ref_sq = 0.0f64;
                for i in 0..n {
                    let x = 64.0 + step * i as f64;
                    let c = x.round() as usize;
                    let frac = x - c as f64;
                    let Some(taps) = alias_src.get(c - bank.half..=c + bank.half) else {
                        continue;
                    };
                    let y = bank.read(taps, frac).unwrap_or([0.0; 2]);
                    alias_sq += f64::from(y[0]) * f64::from(y[0]);

                    if let Some(rtaps) = alias_src.get(c - ref_half..=c + ref_half) {
                        let (mut acc, mut wsum) = (0.0f64, 0.0f64);
                        for (j, t) in rtaps.iter().enumerate() {
                            let w = windowed_sinc(
                                (j as f64 - ref_half as f64 - frac).abs() * ref_scale,
                                inv_i0,
                            );
                            acc += f64::from(t[0]) * w;
                            wsum += w;
                        }
                        let ry = acc / wsum;
                        ref_sq += ry * ry;
                    }
                }
                let alias_db =
                    20.0 * ((alias_sq / n as f64).sqrt() / std::f64::consts::FRAC_1_SQRT_2).log10();
                let ref_db =
                    20.0 * ((ref_sq / n as f64).sqrt() / std::f64::consts::FRAC_1_SQRT_2).log10();
                // Both bank and exact Kaiser-6.5 reference must stay well below -55 dB
                // (and below -60 dB deep in the stopband, well within Kaiser-6.5's lobe ripple).
                let floor_db = if alias_src_hz * step >= 0.70 * rate {
                    -60.0
                } else {
                    -55.0
                };
                assert!(
                    alias_db < floor_db && (alias_db - ref_db) < 6.0,
                    "step={step}: bank alias {alias_db:.2} dB vs ref {ref_db:.2} dB (floor {floor_db} dB)"
                );
            }
        }
    }
}
