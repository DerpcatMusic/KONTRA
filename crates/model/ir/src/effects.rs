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

effect_struct! {
    /// Dynamic four-band spectral/formant morphing filter.
    pub struct SpectralMorph {
        f32 => [morph, amount];
        u8 => [bank];
        bool => [tracking];
    }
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
        f32 => [threshold_db, ratio, knee_db, attack_ms, release_ms, makeup_db, gain_db];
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

/// Reverb tank character for [`ReverbDelight`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum DelightType {
    #[default]
    Spring,
    Plate,
    Algorithmic,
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
