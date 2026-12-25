//! The dynamics and time effects' settings in physical units.

use std::borrow::Cow;

use crate::{Network, Rate, Section, Shared};

macro_rules! effect_struct {
    (
        $(#[$meta:meta])*
        pub struct $name:ident {
            $($ty:ty => [$($field:ident),+ $(,)?];)*
        }
    ) => {
        $(#[$meta])*
        #[derive(Clone, Copy, Debug, PartialEq)]
        pub struct $name {
            $($(pub $field: $ty,)+)*
        }
    };
}

/// Stereo detector link topology for [`Compressor`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CompLinkMode {
    /// Dual-mono unlinked L/R detection.
    Unlinked,
    /// Linked via signed stereo sum `0.5 * (L + R)`.
    StereoSum,
    /// Linked via peak-max `max(|L|, |R|)`.
    #[default]
    StereoMax,
}

effect_struct! {
    /// A feed-forward or feedback compressor in physical units.
    pub struct Compressor {
        f32 => [threshold_db, ratio, knee_db, attack_ms, release_ms, makeup_db, makeup_slope, mix];
        bool => [link];
        CompLinkMode => [link_mode];
        Detector => [detector];
        Option<f32> => [sidechain_hz];
        Option<u16> => [sidechain_bus];
    }
}

impl Compressor {
    /// The whole make-up gain in dB at the current threshold and ratio.
    pub fn makeup(&self) -> f32 {
        let reduction = -self.threshold_db * (1.0 - 1.0 / self.ratio.max(1.0));
        self.makeup_db + self.makeup_slope * reduction
    }
}

/// A compressor, then a waveshaper (channel strip dynamics + drive).
#[derive(Clone, Debug, PartialEq)]
pub struct Strip {
    pub compressor: Compressor,
    pub shaper: crate::Shaper,
}

/// What a compressor's level detector reads and how its transfer curve and ballistics behave.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Detector {
    Input,
    Output,
    Trigger,
    Enhanced,
    Bus { auto_release: bool },
}

effect_struct! {
    /// A transient shaper: gain in dB from its attack and sustain envelopes.
    pub struct Transient {
        f32 => [attack, sustain, gain_db];
        bool => [clip];
        Option<u16> => [sidechain_bus];
    }
}

effect_struct! {
    /// A peak limiter with optional soft knee, smoothing, and lookahead.
    pub struct Limiter {
        f32 => [input_db, ceiling_db, release_ms, knee_db, attack_ms, smooth_ms, slow, lookahead_ms];
        bool => [clip];
    }
}

impl Limiter {
    /// A peak follower and clip at full scale: no knee, smoothing or lookahead.
    pub const PEAK: Self = Self {
        input_db: 0.0,
        ceiling_db: 0.0,
        release_ms: 0.0,
        knee_db: 0.0,
        attack_ms: 0.0,
        smooth_ms: 0.0,
        slow: 0.0,
        lookahead_ms: 0.0,
        clip: true,
    };
}

/// A delay length: fixed, or in quarter-note beats at the host's tempo.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum DelayTime {
    Ms(f32),
    Beats(f32),
}

/// A 2×2 gain matrix, row `j` the gains of channels 0 and 1 into channel `j`.
pub type Matrix = [[f32; 2]; 2];

/// Each channel to itself.
pub const IDENTITY: Matrix = [[1.0, 0.0], [0.0, 1.0]];

effect_struct! {
    /// Lumped LC delay-line scanner vibrato in physical units.
    pub struct Scanner {
        u8 => [sections];
        f32 => [henry, farad, last_farad, load_ohm, hz, lead, split_hz, high, blend, mix];
        [f32; 6] => [shunt_ohm];
        [u8; 9] => [taps];
    }
}

/// Extended delay parameters for sidechain ducking, alternating A/B groove, and diffusion.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ReplikaExt {
    pub duck_amount: f32,
    pub duck_sense: f32,
    pub duck_release: f32,
    pub shuffle: f32,
    pub feel: f32,
    pub accent: f32,
    pub diffuse: bool,
    pub diffuse_size: f32,
    pub diffuse_amount: f32,
    pub diffuse_dense: bool,
}

/// Three-modulator tape transport parameters (wow, flutter, scrape, saturation, age, gated noise).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WowFlutterExt {
    pub wow: f32,
    pub flutter: f32,
    pub scrape: f32,
    pub speed: f32,
    pub stereo: f32,
    pub age: f32,
    pub saturation: f32,
    pub gate: bool,
}

static WOWFLUTTER_TAG_SLICE: [f32; 1] = [2.0e20];

fn pack3(a: f32, b: f32, c: f32) -> f32 {
    let q = |x: f32| (x.clamp(0.0, 1.0) * 200.0).round() as u32;
    (q(a) * 40_401 + q(b) * 201 + q(c)) as f32
}

fn unpack3(v: f32) -> (f32, f32, f32) {
    let n = (v.round() as u32).min(8_120_600);
    let a = (n / 40_401) as f32 / 200.0;
    let rem = n % 40_401;
    let b = (rem / 201) as f32 / 200.0;
    let c = (rem % 201) as f32 / 200.0;
    (a, b, c)
}

/// A modulated stereo delay in physical units.
#[derive(Clone, Debug, PartialEq)]
pub struct Delay {
    pub time: DelayTime,
    pub depth_ms: f32,
    pub second_head: bool,
    pub input: Matrix,
    pub feedback: Matrix,
    pub output: Matrix,
    pub damping_hz: f32,
    pub low_cut_hz: f32,
    pub steep_low_cut: bool,
    pub body: Cow<'static, [crate::Section]>,
    pub triangle_s: Option<f32>,
    pub shape: Cow<'static, [f32]>,
    pub noise: [f32; 2],
    pub high_shelf: Option<crate::Bell>,
    pub spread_ms: f32,
    pub rate: Rate,
    pub phase: f32,
    pub direct: f32,
}

impl Delay {
    /// Attaches [`ReplikaExt`] metadata in zero-allocation `Copy` fields
    /// (`direct <= -1.0`, `phase`, `damping_hz <= -1.0`), leaving `shape` borrowed.
    pub fn set_replika_ext(&mut self, ext: ReplikaExt) {
        self.direct = -(1.0 + pack3(ext.duck_amount, ext.duck_sense, ext.duck_release));
        self.phase = pack3(ext.shuffle, ext.feel, ext.accent);
        let flags = f32::from(u8::from(ext.diffuse) * 2 + u8::from(ext.diffuse_dense)) / 200.0;
        self.damping_hz = -(1.0 + pack3(ext.diffuse_size, ext.diffuse_amount, flags));
    }

    /// Reads [`ReplikaExt`] metadata when attached.
    #[must_use]
    pub fn replika_ext(&self) -> Option<ReplikaExt> {
        if self.direct > -1.0 || self.damping_hz > -1.0 || self.wow_flutter_ext().is_some() {
            return None;
        }
        let (duck_amount, duck_sense, duck_release) = unpack3(-self.direct - 1.0);
        let (shuffle, feel, accent) = unpack3(self.phase);
        let (diffuse_size, diffuse_amount, flags_f) = unpack3(-self.damping_hz - 1.0);
        let flags = (flags_f * 200.0).round() as u8;
        Some(ReplikaExt {
            duck_amount,
            duck_sense,
            duck_release,
            shuffle,
            feel,
            accent,
            diffuse: (flags & 2) != 0,
            diffuse_size,
            diffuse_amount,
            diffuse_dense: (flags & 1) != 0,
        })
    }

    /// Attaches [`WowFlutterExt`] metadata in zero-allocation `Copy` fields with a
    /// static borrowed marker slice in `shape`.
    pub fn set_wow_flutter_ext(&mut self, ext: WowFlutterExt) {
        self.shape = Cow::Borrowed(&WOWFLUTTER_TAG_SLICE);
        self.feedback = [[ext.wow, ext.flutter], [ext.scrape, ext.speed]];
        self.spread_ms = ext.stereo;
        self.low_cut_hz = ext.age;
        self.direct = ext.saturation;
        self.steep_low_cut = ext.gate;
    }

    /// Reads [`WowFlutterExt`] metadata when attached.
    #[must_use]
    pub fn wow_flutter_ext(&self) -> Option<WowFlutterExt> {
        if self.shape.as_ref() != WOWFLUTTER_TAG_SLICE {
            return None;
        }
        Some(WowFlutterExt {
            wow: self.feedback[0][0],
            flutter: self.feedback[0][1],
            scrape: self.feedback[1][0],
            speed: self.feedback[1][1],
            stereo: self.spread_ms,
            age: self.low_cut_hz,
            saturation: self.direct,
            gate: self.steep_low_cut,
        })
    }
}

effect_struct! {
    /// Pitch-shifting echo with two gliding heads per stereo line.
    pub struct Shifter {
        DelayTime => [time];
        f32 => [right, feedback, cross];
        [f32; 2] => [speed];
    }
}

effect_struct! {
    /// First-order allpass phaser (`stages` in 1..=24) around a feedback loop.
    pub struct Phaser {
        u8 => [stages];
        bool => [triangle];
        f32 => [hz, spread_hz, exponent, feedback, phase];
        Rate => [rate];
    }
}

effect_struct! {
    /// Second-order allpass notch phaser (`stages` in 1..=12) with band-passed feedback loop.
    pub struct Notches {
        u8 => [stages];
        f32 => [
            hz, octaves, spread, spread_swing, spread_limit,
            feedback, loop_width, loop_top,
            rounding, depth, warp, phase, mix, low_cut_hz, internal_hz,
        ];
        Rate => [rate];
        Polarity => [polarity];
    }
}

pub const ENSEMBLE_VOICES: usize = 7;

/// A [`ENSEMBLE_VOICES`]-voice swept chorus ensemble with circulant feedback scatter.
#[derive(Clone, Debug, PartialEq)]
pub struct Ensemble {
    pub voices: Shared<EnsembleVoices>,
    pub span: f32,
    pub hz: f32,
    pub sweep: f32,
    pub levels: [f32; ENSEMBLE_VOICES],
    pub angles: [f32; ENSEMBLE_VOICES],
    pub scatter: [f32; ENSEMBLE_VOICES],
    pub feedback: f32,
    pub polarity: Polarity,
    pub input: f32,
    pub wet: f32,
    pub direct: f32,
    pub shelf: Section,
}

effect_struct! {
    /// Shared fixed voice table for [`Ensemble`].
    pub struct EnsembleVoices {
        [f32; ENSEMBLE_VOICES] => [delay, rate, start, bend, wobble_rate, wobble, smooth_hz];
        [Section; ENSEMBLE_VOICES] => [filter];
    }
}

/// Whether a signal passes as it is or inverted.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Polarity {
    Normal,
    Inverted,
}

effect_struct! {
    /// Four stereo combs on one input with swept, thru-zero, or scanning heads.
    pub struct CombBank {
        f32 => [root_hz, lowest_hz, feedback, voices, damping, depth, offset, scan_depth, width, mix];
        [f32; 4] => [ratio, detune];
        Rate => [rate];
        Polarity => [polarity];
        CombMode => [mode];
        ScanShape => [scan_shape];
    }
}

effect_struct! {
    /// Per-voice feedback or feed-forward comb filter.
    pub struct Comb {
        f32 => [hz, feedback, octaves];
        bool => [forward];
    }
}

/// The lowest `hz` a [`Comb`] reaches: its line's length.
pub const COMB_LOWEST_HZ: f32 = 20.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CombMode {
    Standard,
    ThruZero,
    Scan,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ScanShape {
    Triangle,
    SawUp,
    SawDown,
}

/// An algorithmic reverb in physical units.
#[derive(Clone, Debug, PartialEq)]
pub struct Reverb {
    pub seconds: f32,
    pub size: f32,
    pub network: Option<Network>,
    pub damping: f32,
    pub diffusion: f32,
    pub predelay_ms: f32,
    pub high_cut_hz: f32,
    pub low_shelf_db: f32,
    pub stereo: f32,
    pub modulation_ms: f32,
    pub modulation_hz: f32,
}

effect_struct! {
    /// Low and high cut Hz of a response's early and late parts, plus optional crossover.
    pub struct ImpulseCuts {
        [f32; 2] => [early, late];
        Option<f32> => [crossover];
    }
}

impl ImpulseCuts {
    const OPEN_RANGE: [f32; 2] = [20.0, 20_000.0];
    const OPEN: Self = Self {
        early: Self::OPEN_RANGE,
        late: Self::OPEN_RANGE,
        crossover: None,
    };
}

/// A setting of how a convolution slot's response is prepared ([`crate::KnobTarget::Impulse`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ImpulseKnob {
    PredelayMs,
    Cut { late: bool, high: bool },
    Size { late: bool },
    Length,
    Reverse,
    AutoGain,
    ErLrBoundary,
}

const fn pick(pair: [f32; 2], second: bool) -> f32 {
    let [a, b] = pair;
    if second { b } else { a }
}

const fn pick_mut(pair: &mut [f32; 2], second: bool) -> &mut f32 {
    let [a, b] = pair;
    if second { b } else { a }
}

impl ImpulseKnob {
    /// Sets this knob of `law` to `y`; returns `false` when `law` already had that value.
    pub fn apply(self, law: &mut crate::Impulse, y: f32, fresh: Option<crate::Normalize>) -> bool {
        let on = y > 0.5;
        match self {
            Self::Reverse => std::mem::replace(&mut law.reverse, on) != on,
            Self::AutoGain => {
                let want = fresh.filter(|_| on);
                std::mem::replace(&mut law.normalize, want) != want
            }
            Self::ErLrBoundary => {
                let want = Some(y.clamp(0.0, 1.0));
                std::mem::replace(&mut law.er_lr_boundary, want) != want
            }
            _ => self
                .field_mut(law)
                .is_some_and(|at| std::mem::replace(at, y) != y),
        }
    }

    /// This knob's setting in `law` (switches read `0.0` or `1.0`).
    #[must_use]
    pub fn read(self, law: &crate::Impulse) -> f32 {
        match self {
            Self::Reverse => f32::from(u8::from(law.reverse)),
            Self::AutoGain => f32::from(u8::from(law.normalize.is_some())),
            Self::ErLrBoundary => law
                .er_lr_boundary
                .or_else(|| law.cuts.and_then(|c| c.crossover))
                .unwrap_or(0.5),
            Self::PredelayMs => law.predelay_ms,
            Self::Length => law.length,
            Self::Size { late } => pick(law.size, late),
            Self::Cut { late, high } => {
                let range =
                    law.cuts.map_or(
                        ImpulseCuts::OPEN_RANGE,
                        |c| if late { c.late } else { c.early },
                    );
                pick(range, high)
            }
        }
    }

    fn field_mut(self, law: &mut crate::Impulse) -> Option<&mut f32> {
        Some(match self {
            Self::PredelayMs => &mut law.predelay_ms,
            Self::Length => &mut law.length,
            Self::Size { late } => pick_mut(&mut law.size, late),
            Self::Cut { late, high } => {
                let cuts = law.cuts.get_or_insert(ImpulseCuts::OPEN);
                pick_mut(
                    if late {
                        &mut cuts.late
                    } else {
                        &mut cuts.early
                    },
                    high,
                )
            }
            Self::Reverse | Self::AutoGain | Self::ErLrBoundary => return None,
        })
    }
}

effect_struct! {
    /// Control-clocked allpass or vowel filter (`cutoff` and `resonance` in `0..=1`).
    pub struct Clocked {
        ClockedShape => [shape];
        f32 => [cutoff, resonance];
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ClockedShape {
    Allpass,
    VowelLow,
    VowelHigh,
}

effect_struct! {
    /// Three parallel resonant band-pass vowel formants.
    pub struct Formant {
        f32 => [talk, sharp, size];
        VowelSet => [set];
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VowelSet {
    First,
    Second,
}

effect_struct! {
    /// Three state-variable stages in series with peak normalisation and output gain.
    pub struct Cascade {
        f32 => [hz, gain];
        [f32; 2] => [shifts];
        [CascadeStage; 3] => [stages];
    }
}

effect_struct! {
    /// One stage of a [`Cascade`].
    pub struct CascadeStage {
        f32 => [q, limit, peak, morph, wet];
    }
}

effect_struct! {
    /// Two-rotor rotary speaker with independent horn/drum speeds and inertia.
    pub struct Rotary {
        bool => [fast];
        f32 => [
            horn_slow_hz, horn_fast_hz, drum_slow_hz, drum_fast_hz,
            accel_hi, accel_lo, crossover_hz, balance, distance, mix,
        ];
    }
}

effect_struct! {
    /// Rhythmic step/pulse amplitude gater with optional internal noise and stutter.
    pub struct Gater {
        Rate => [rate];
        f32 => [shape, noise, mix];
        bool => [stutter, mute_input, active];
    }
}

effect_struct! {
    /// Tempo-synced real-time loop/stutter masher.
    pub struct BeatMasher {
        f32 => [length_beats, rotate, gate, mix];
        bool => [reverse, wrap, mash];
    }
}

effect_struct! {
    /// Tempo-synced beat capture and slice-reordering engine.
    pub struct BeatSlicer {
        u8 => [bars, pattern, style];
        f32 => [buzz, mix];
        bool => [gate, slice];
    }
}

effect_struct! {
    /// Dual-window raised-cosine reverse granular engine.
    pub struct ReverseGrain {
        f32 => [speed, grain_ms, pitch_ratio, mix];
        bool => [forward, invert_grains, reverse];
    }
}

effect_struct! {
    /// Real-time WSOLA / overlap-add pitch-shift and time-stretch processor.
    pub struct TransposeStretch {
        f32 => [semitones, amount, grain_ms, mix];
        bool => [stretch, grain_mode];
        u8 => [bars];
    }
}

effect_struct! {
    /// Dual independent stereo delay with per-channel pre-delay and cross-feedback.
    pub struct DualDelay {
        DelayTime => [predelay_l, predelay_r, time_l, time_r];
        f32 => [feedback_l, feedback_r, cross_feedback, level_l, level_r, width];
    }
}

effect_struct! {
    /// Stereo pitch-detuning widener above a crossover split.
    pub struct StereoDetune {
        f32 => [split_hz, ratio, spread, mix];
    }
}

effect_struct! {
    /// Four-stage resonant wah filter in physical units.
    pub struct Wah {
        f32 => [peak_hz, peak_q, peak_gain, low_hz, low_gain, mid_hz, mid_gain, high_hz, high_gain];
        bool => [mono];
    }
}

/// Dynamic 16-band ERB spectral/formant morphing filter (AET / DYX).
#[derive(Clone, Debug, PartialEq)]
pub struct SpectralMorph {
    pub morph: f32,
    pub amount: f32,
    pub bank: u8,
    pub tracking: bool,
    /// Optional decoded AET / DYX 16-band ERB spectral fingerprint layers (`-24..=+24 dB`).
    pub fingerprints: Option<std::sync::Arc<[[f32; 16]]>>,
}

effect_struct! {
    /// Frequency-selective noise gate and downward expander in physical units.
    pub struct Gate {
        f32 => [
            threshold_db, exp_threshold_db, ratio, range_db, hysteresis_db,
            attack_ms, hold_ms, release_ms, mix,
        ];
        Option<f32> => [sc_hpf_hz, sc_lpf_hz];
        bool => [link];
        Option<u16> => [sidechain_bus];
    }
}

/// Filter response mode for [`AutoWah`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum AutoWahMode {
    LowPass,
    #[default]
    BandPass,
    HighPass,
    Peak,
}

effect_struct! {
    /// Envelope-follower and LFO-modulated resonant auto-wah in physical units.
    pub struct AutoWah {
        f32 => [base_hz, depth, sensitivity, attack_ms, release_ms, resonance, level_db, mix];
        Rate => [rate];
        AutoWahMode => [mode];
        bool => [invert];
    }
}

/// LFO waveform shape for [`Tremolo`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum TremoloShape {
    #[default]
    Sine,
    Triangle,
    Saw,
    Square,
}

effect_struct! {
    /// Stereo amplitude tremolo and auto-pan processor in physical units.
    pub struct Tremolo {
        TremoloShape => [shape];
        Rate => [rate];
        f32 => [depth, stereo_phase_deg, smooth, gain];
    }
}

effect_struct! {
    /// Single band of a [`MultibandComp`] crossover dynamics processor.
    pub struct MultibandBand {
        f32 => [
            threshold_db,
            ratio,
            knee_db,
            attack_ms,
            release_ms,
            makeup_db,
            gain_db,
            upward_threshold_db,
            upward_ratio,
            upward_max_gain_db,
        ];
        bool => [bypass, solo];
    }
}

effect_struct! {
    /// Three-band phase-aligned crossover dynamics processor in physical units.
    pub struct MultibandComp {
        f32 => [low_hz, high_hz, output_db, mix];
        [MultibandBand; 3] => [bands];
        Option<f32> => [sidechain_hz];
        Option<u16> => [sidechain_bus];
    }
}

/// Reverb spring tank character for [`ReverbDelight`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum DelightType {
    /// Large lush 4-spring combo tank (Spring A).
    #[default]
    SpringA,
    /// Smaller, tighter, brighter spring tank (Spring B).
    SpringB,
}

effect_struct! {
    /// Combo reverb tank, tone stack, and bias tremolo in physical units.
    pub struct ReverbDelight {
        bool => [verb_on, bright, trem_on, mono];
        DelightType => [verb_type];
        Rate => [trem_rate];
        f32 => [verb_volume, volume, bass_db, treble_db, trem_depth, trem_sag];
    }
}

effect_struct! {
    /// 2D surround panner (`offset_x`/`offset_y` or `azimuth`/`distance`) in physical units.
    pub struct SurroundPanner {
        f32 => [offset_x, offset_y, distance, azimuth, size, divergence, lfe_db, gain];
        bool => [polar];
    }
}

impl Compressor {
    /// Builds a clamped physical-unit compressor configuration.
    #[must_use]
    #[allow(clippy::too_many_arguments)]
    pub fn physical(
        thr: f32,
        ratio: f32,
        knee: f32,
        atk_ms: f32,
        rel_ms: f32,
        makeup_db: f32,
        makeup_slope: f32,
        mix: f32,
        link_mode: CompLinkMode,
        detector: Detector,
        sidechain_hz: Option<f32>,
    ) -> Self {
        Self {
            threshold_db: thr.clamp(-60.0, 0.0),
            ratio: ratio.clamp(1.0, 40.0),
            knee_db: knee.clamp(0.0, 24.0),
            attack_ms: atk_ms.clamp(0.02, 250.0),
            release_ms: rel_ms.clamp(5.0, 2000.0),
            makeup_db: makeup_db.clamp(-24.0, 24.0),
            makeup_slope,
            mix: mix.clamp(0.0, 1.0),
            link: link_mode != CompLinkMode::Unlinked,
            link_mode,
            detector,
            sidechain_hz,
            sidechain_bus: None,
        }
    }
}

impl MultibandBand {
    /// Builds a clamped single crossover dynamics band (downward-only by default,
    /// `upward_ratio = 1.0`).
    #[must_use]
    #[allow(clippy::too_many_arguments)]
    pub fn physical(
        thr: f32,
        ratio: f32,
        knee: f32,
        atk_ms: f32,
        rel_ms: f32,
        makeup_db: f32,
        gain_db: f32,
        solo: bool,
    ) -> Self {
        Self {
            threshold_db: thr.clamp(-60.0, 0.0),
            ratio: ratio.clamp(1.0, 100.0),
            knee_db: knee,
            attack_ms: atk_ms.clamp(0.1, 250.0),
            release_ms: rel_ms.clamp(2.0, 2000.0),
            makeup_db: makeup_db.clamp(-24.0, 24.0),
            gain_db: gain_db.clamp(-24.0, 24.0),
            upward_threshold_db: -40.0,
            upward_ratio: 1.0,
            upward_max_gain_db: 18.0,
            bypass: false,
            solo,
        }
    }
}

impl MultibandComp {
    /// Builds a clamped 3-band crossover dynamics processor.
    #[must_use]
    pub fn three_band(
        low_hz: f32,
        high_hz: f32,
        output_db: f32,
        mix: f32,
        bands: [MultibandBand; 3],
    ) -> Self {
        Self {
            low_hz: low_hz.clamp(40.0, 4000.0),
            high_hz: high_hz.clamp(500.0, 16_000.0),
            output_db: output_db.clamp(-24.0, 24.0),
            mix: mix.clamp(0.0, 1.0),
            bands,
            sidechain_hz: None,
            sidechain_bus: None,
        }
    }
}

impl Gate {
    /// Builds a standard stereo noise gate in physical units.
    #[must_use]
    pub fn simple(threshold_db: f32, attack_ms: f32, release_ms: f32, mix: f32) -> Self {
        let thr = threshold_db.clamp(-90.0, 0.0);
        Self {
            threshold_db: thr,
            exp_threshold_db: (thr - 6.0).max(-96.0),
            ratio: 10.0,
            range_db: -60.0,
            hysteresis_db: 2.0,
            attack_ms: attack_ms.clamp(0.1, 100.0),
            hold_ms: 10.0,
            release_ms: release_ms.clamp(5.0, 2000.0),
            mix: mix.clamp(0.0, 1.0),
            sc_hpf_hz: None,
            sc_lpf_hz: None,
            link: true,
            sidechain_bus: None,
        }
    }
}

impl Limiter {
    /// Builds a lookahead brickwall peak limiter.
    #[must_use]
    pub fn brickwall(input_db: f32, ceiling_db: f32, release_ms: f32, lookahead_ms: f32) -> Self {
        Self {
            input_db: input_db.clamp(-24.0, 36.0),
            ceiling_db: ceiling_db.clamp(-24.0, 0.0),
            release_ms: release_ms.clamp(1.0, 2000.0),
            lookahead_ms,
            ..Self::PEAK
        }
    }
}

impl Formant {
    /// Builds a clamped 3-band parallel vowel formant filter.
    #[must_use]
    pub fn physical(talk: f32, sharp: f32, size: f32, second: bool) -> Self {
        Self {
            talk: talk.clamp(0.0, 1.0),
            sharp: sharp.clamp(0.05, 1.0),
            size: size.clamp(0.0, 1.0),
            set: if second {
                VowelSet::Second
            } else {
                VowelSet::First
            },
        }
    }
}

impl AutoWah {
    /// Builds an envelope-following resonant auto-wah.
    #[must_use]
    #[allow(clippy::too_many_arguments)]
    pub fn envelope(
        base_hz: f32,
        depth: f32,
        sensitivity: f32,
        attack_ms: f32,
        release_ms: f32,
        resonance: f32,
        level_db: f32,
        mode: AutoWahMode,
    ) -> Self {
        Self {
            base_hz,
            depth: depth.clamp(0.0, 1.0),
            sensitivity: sensitivity.clamp(0.0, 1.0),
            attack_ms,
            release_ms,
            resonance: resonance.clamp(0.05, 0.95),
            level_db: level_db.clamp(-24.0, 24.0),
            mix: 1.0,
            rate: Rate::Hz(0.0),
            mode,
            invert: false,
        }
    }
}

impl Wah {
    /// Builds a 4-stage resonant wah pedal.
    #[must_use]
    pub fn pedal(peak_hz: f32, peak_q: f32, peak_gain: f32) -> Self {
        Self {
            peak_hz,
            peak_q,
            peak_gain,
            low_hz: 120.0,
            low_gain: 0.25,
            mid_hz: 900.0,
            mid_gain: 0.4,
            high_hz: 4500.0,
            high_gain: 0.35,
            mono: false,
        }
    }
}

impl Rotary {
    /// Builds a clamped 2-rotor speaker configuration.
    #[must_use]
    #[allow(clippy::too_many_arguments)]
    pub fn physical(
        fast: bool,
        horn_fast: f32,
        horn_slow: f32,
        drum_fast: f32,
        drum_slow: f32,
        accel_hi: f32,
        accel_lo: f32,
        cross_hz: f32,
        balance: f32,
        distance: f32,
        mix: f32,
    ) -> Self {
        Self {
            fast,
            horn_slow_hz: horn_slow.clamp(0.1, 15.0),
            horn_fast_hz: horn_fast.clamp(0.1, 15.0),
            drum_slow_hz: drum_slow.clamp(0.1, 15.0),
            drum_fast_hz: drum_fast.clamp(0.1, 15.0),
            accel_hi: accel_hi.clamp(0.05, 10.0),
            accel_lo: accel_lo.clamp(0.05, 10.0),
            crossover_hz: cross_hz.clamp(100.0, 20_000.0),
            balance: balance.clamp(0.0, 1.0),
            distance: distance.clamp(0.0, 1.0),
            mix: mix.clamp(0.0, 1.0),
        }
    }
}

impl Reverb {
    /// Builds a basic algorithmic feedback-delay-network reverb.
    #[must_use]
    pub fn basic(seconds: f32, damping: f32, predelay_ms: f32, high_cut_hz: f32) -> Self {
        Self {
            seconds: seconds.clamp(0.05, 30.0),
            size: 0.05,
            network: None,
            damping: damping.clamp(0.0, 1.0),
            diffusion: 0.7,
            predelay_ms: predelay_ms.clamp(0.0, 500.0),
            high_cut_hz: high_cut_hz.clamp(200.0, 20_000.0),
            low_shelf_db: 0.0,
            stereo: 1.0,
            modulation_ms: 0.3,
            modulation_hz: 0.5,
        }
    }
}

impl Notches {
    /// Builds a 2nd-order allpass notch phaser.
    #[must_use]
    pub fn simple(
        stages: u8,
        lo_hz: f32,
        hi_hz: f32,
        feedback: f32,
        depth: f32,
        phase: f32,
        rate: Rate,
    ) -> Self {
        let lo = lo_hz.clamp(20.0, 10_000.0);
        let hi = hi_hz.max(lo * 1.1).clamp(40.0, 20_000.0);
        let d = depth.clamp(0.0, 1.0);
        let st = f32::from(stages.max(1));
        Self {
            stages: stages.max(1),
            hz: lo,
            octaves: (hi / lo).log2().clamp(0.1, 10.0),
            spread: 0.5,
            spread_swing: 0.0,
            spread_limit: 2.7,
            feedback: feedback.clamp(-0.95, 0.95),
            loop_width: 1.0 / (0.25 / st).tan(),
            loop_top: 0.1,
            rounding: 0.0,
            depth: d,
            warp: 0.1,
            phase,
            mix: d,
            low_cut_hz: 5.0,
            internal_hz: 90_000.0,
            rate,
            polarity: Polarity::Normal,
        }
    }
}

impl ReplikaExt {
    /// Builds a ducker + diffusion delay extension.
    #[must_use]
    pub fn duck_diffuse(
        duck_amount: f32,
        duck_sense: f32,
        duck_release: f32,
        diffuse: bool,
        diffuse_size: f32,
        diffuse_amount: f32,
        diffuse_dense: bool,
    ) -> Self {
        Self {
            duck_amount: duck_amount.clamp(0.0, 1.0),
            duck_sense: duck_sense.clamp(0.0, 1.0),
            duck_release: duck_release.clamp(0.0, 1.0),
            shuffle: 0.0,
            feel: 0.0,
            accent: 0.0,
            diffuse,
            diffuse_size: diffuse_size.clamp(0.0, 1.0),
            diffuse_amount: diffuse_amount.clamp(0.0, 1.0),
            diffuse_dense,
        }
    }
}

impl CombBank {
    /// Builds a tuned 4-comb resonator bank.
    #[must_use]
    #[allow(clippy::too_many_arguments)]
    pub fn tuned(
        root_hz: f32,
        ratio: [f32; 4],
        detune: [f32; 4],
        feedback: f32,
        voices: f32,
        damping: f32,
        depth: f32,
        mix: f32,
    ) -> Self {
        Self {
            root_hz: root_hz.clamp(20.0, 4000.0),
            ratio,
            detune,
            lowest_hz: 20.0,
            feedback: feedback.clamp(0.0, 0.985),
            voices: voices.clamp(0.25, 1.0),
            damping: damping.clamp(0.0, 1.0),
            depth: depth.clamp(0.0, 1.0),
            rate: Rate::Hz(0.5),
            offset: 0.0,
            polarity: Polarity::Normal,
            mode: CombMode::Standard,
            scan_depth: 0.0,
            scan_shape: ScanShape::Triangle,
            width: 0.5,
            mix: mix.clamp(0.0, 1.0),
        }
    }
}

impl DualDelay {
    /// Builds an independent L/R stereo delay.
    #[must_use]
    pub fn stereo(time_l: DelayTime, time_r: DelayTime, feedback: f32) -> Self {
        let fb = feedback.clamp(-0.98, 0.98);
        Self {
            predelay_l: DelayTime::Ms(0.0),
            predelay_r: DelayTime::Ms(0.0),
            time_l,
            time_r,
            feedback_l: fb,
            feedback_r: fb,
            cross_feedback: 0.0,
            level_l: 1.0,
            level_r: 1.0,
            width: 1.0,
        }
    }
}

impl TransposeStretch {
    /// Builds a real-time granular pitch shifter.
    #[must_use]
    pub fn pitch(semitones: f32, grain_ms: f32, mix: f32) -> Self {
        Self {
            semitones: semitones.clamp(-24.0, 24.0),
            amount: 1.0,
            grain_ms: grain_ms.clamp(10.0, 250.0),
            mix: mix.clamp(0.0, 1.0),
            stretch: false,
            grain_mode: true,
            bars: 1,
        }
    }
}

impl ReverseGrain {
    /// Builds a dual-window granular delay.
    #[must_use]
    pub fn grain(speed: f32, grain_ms: f32, pitch_ratio: f32, reverse: bool, mix: f32) -> Self {
        Self {
            speed: speed.clamp(0.1, 8.0),
            grain_ms: grain_ms.clamp(10.0, 500.0),
            pitch_ratio,
            mix: mix.clamp(0.0, 1.0),
            forward: !reverse,
            invert_grains: false,
            reverse,
        }
    }
}

impl BeatMasher {
    /// Builds a tempo-synced beat repeat masher.
    #[must_use]
    pub fn repeat(length_beats: f32, gate: f32, mash: bool, mix: f32) -> Self {
        Self {
            length_beats: length_beats.clamp(0.0625, 8.0),
            rotate: 0.0,
            gate: gate.clamp(0.05, 1.0),
            mix: mix.clamp(0.0, 1.0),
            reverse: false,
            wrap: true,
            mash,
        }
    }
}
