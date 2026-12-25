//! Lossless declarative schema and bidirectional IR mappers for all 16
//! [`kontra_ir::Generator`] variants, wavetables, and oscillator waveforms.

use kontra_ir as ir;
use serde::{Deserialize, Serialize};

use crate::Error;
use crate::mods_schema::{MsegCurveSpec, map_mseg_curve, unmap_mseg_curve};

const fn default_half_f32() -> f32 {
    0.5
}

fn is_zero_u64(v: &u64) -> bool {
    *v == 0
}

fn is_zero_f32(v: &f32) -> bool {
    *v == 0.0
}

fn is_false(v: &bool) -> bool {
    !*v
}

/// Chaotic attractor equations for [`OscWaveSpec::Chaos`] ([`ir::Attractor`]).
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "attractor", rename_all = "snake_case")]
pub enum AttractorSpec {
    Lorenz { sigma: f32, rho: f32, beta: f32 },
    Rossler { a: f32, b: f32, c: f32 },
}

/// Complete waveform enum covering all 9 [`ir::Wave`] variants (v1-compatible).
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "wave", rename_all = "snake_case")]
#[allow(clippy::large_enum_variant)]
pub enum OscWaveSpec {
    Sine,
    Saw,
    Ramp,
    Square {
        #[serde(default = "default_half_f32")]
        width: f32,
    },
    Triangle,
    #[serde(alias = "random")]
    Noise,
    SmoothRandom,
    Multi {
        weights: [f32; 6],
        width: f32,
        #[serde(default, skip_serializing_if = "is_false")]
        normalize: bool,
    },
    Chaos {
        #[serde(flatten)]
        attractor: AttractorSpec,
        step: f32,
        scale: f32,
    },
    Curve {
        knots: MsegCurveSpec,
    },
}

pub(crate) fn map_wave(w: OscWaveSpec) -> ir::Wave {
    match w {
        OscWaveSpec::Sine => ir::Wave::Sine,
        OscWaveSpec::Saw => ir::Wave::Saw,
        OscWaveSpec::Ramp => ir::Wave::Ramp,
        OscWaveSpec::Square { width } => ir::Wave::Square { width },
        OscWaveSpec::Triangle => ir::Wave::Triangle,
        OscWaveSpec::Noise => ir::Wave::Random,
        OscWaveSpec::SmoothRandom => ir::Wave::SmoothRandom,
        OscWaveSpec::Multi {
            weights,
            width,
            normalize,
        } => ir::Wave::Multi {
            weights,
            width,
            normalize,
        },
        OscWaveSpec::Chaos {
            attractor,
            step,
            scale,
        } => ir::Wave::Chaos {
            attractor: match attractor {
                AttractorSpec::Lorenz { sigma, rho, beta } => {
                    ir::Attractor::Lorenz { sigma, rho, beta }
                }
                AttractorSpec::Rossler { a, b, c } => ir::Attractor::Rossler { a, b, c },
            },
            step,
            scale,
        },
        OscWaveSpec::Curve { knots } => ir::Wave::Curve(map_mseg_curve(knots)),
    }
}

pub(crate) fn unmap_wave(w: ir::Wave) -> OscWaveSpec {
    match w {
        ir::Wave::Sine => OscWaveSpec::Sine,
        ir::Wave::Saw => OscWaveSpec::Saw,
        ir::Wave::Ramp => OscWaveSpec::Ramp,
        ir::Wave::Square { width } => OscWaveSpec::Square { width },
        ir::Wave::Triangle => OscWaveSpec::Triangle,
        ir::Wave::Random => OscWaveSpec::Noise,
        ir::Wave::SmoothRandom => OscWaveSpec::SmoothRandom,
        ir::Wave::Multi {
            weights,
            width,
            normalize,
        } => OscWaveSpec::Multi {
            weights,
            width,
            normalize,
        },
        ir::Wave::Chaos {
            attractor,
            step,
            scale,
        } => OscWaveSpec::Chaos {
            attractor: match attractor {
                ir::Attractor::Lorenz { sigma, rho, beta } => {
                    AttractorSpec::Lorenz { sigma, rho, beta }
                }
                ir::Attractor::Rossler { a, b, c } => AttractorSpec::Rossler { a, b, c },
            },
            step,
            scale,
        },
        ir::Wave::Curve(curve) => OscWaveSpec::Curve {
            knots: unmap_mseg_curve(curve),
        },
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum QualitySpec {
    Lofi,
    Medium,
    #[default]
    High,
    Best,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TuneUnitSpec {
    #[default]
    Semitones,
    Ratio,
    Hz,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ModOscKindSpec {
    Off,
    Fm,
    FmBy,
    FmFeedback,
    Pm,
    PmPost,
    PmFeedback,
    Ring,
    Mix,
    Blend,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct ModOscSpec {
    pub kind: ModOscKindSpec,
    pub amount: f32,
    pub tune: f32,
    pub tune_range: [f32; 2],
    pub fm_hz: f32,
    pub wave: u8,
    #[serde(default)]
    pub unit: TuneUnitSpec,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct InharmonicSpec {
    pub on: bool,
    pub amount: f32,
    pub range: [f32; 2],
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SideSpec {
    Minus,
    Plus,
    Both,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "warp_shape", rename_all = "snake_case")]
pub enum WarpShapeSpec {
    Off,
    Sync,
    Cosine,
    Arcsine,
    CosineArcsine,
    Pulse,
    Skew { reach: f32, side: SideSpec },
    Flip,
    Mirror,
    Quantize,
    Seesaw,
    Exp,
    Log,
    LogExp,
    Bend { side: SideSpec },
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "form_shaper", rename_all = "snake_case")]
pub enum FormShaperSpec {
    Off,
    Edges,
    Window,
    Saturate,
    Fold,
    Blinds { slices: u8 },
    Arch,
    Peak,
    Fall,
    Wrap,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct WarpSpec {
    pub shape: WarpShapeSpec,
    pub shaper: FormShaperSpec,
    pub amount: f32,
}

/// Full band-limited wavetable specification ([`ir::Wavetable`]).
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct WavetableSpec {
    pub position: f32,
    pub phase: f32,
    pub phase_random: f32,
    pub gain: f32,
    pub inharmonic: InharmonicSpec,
    pub modosc: ModOscSpec,
    #[serde(default)]
    pub quality: QualitySpec,
    pub warps: [WarpSpec; 2],
}

pub(crate) const fn map_wavetable(w: WavetableSpec) -> ir::Wavetable {
    ir::Wavetable {
        position: w.position,
        phase: w.phase,
        phase_random: w.phase_random,
        gain: w.gain,
        inharmonic: ir::Inharmonic {
            on: w.inharmonic.on,
            amount: w.inharmonic.amount,
            range: (w.inharmonic.range[0], w.inharmonic.range[1]),
        },
        modosc: ir::ModOsc {
            kind: match w.modosc.kind {
                ModOscKindSpec::Off => ir::ModOscKind::Off,
                ModOscKindSpec::Fm => ir::ModOscKind::Fm,
                ModOscKindSpec::FmBy => ir::ModOscKind::FmBy,
                ModOscKindSpec::FmFeedback => ir::ModOscKind::FmFeedback,
                ModOscKindSpec::Pm => ir::ModOscKind::Pm,
                ModOscKindSpec::PmPost => ir::ModOscKind::PmPost,
                ModOscKindSpec::PmFeedback => ir::ModOscKind::PmFeedback,
                ModOscKindSpec::Ring => ir::ModOscKind::Ring,
                ModOscKindSpec::Mix => ir::ModOscKind::Mix,
                ModOscKindSpec::Blend => ir::ModOscKind::Blend,
            },
            amount: w.modosc.amount,
            tune: w.modosc.tune,
            tune_range: (w.modosc.tune_range[0], w.modosc.tune_range[1]),
            fm_hz: w.modosc.fm_hz,
            wave: w.modosc.wave,
            unit: match w.modosc.unit {
                TuneUnitSpec::Semitones => ir::TuneUnit::Semitones,
                TuneUnitSpec::Ratio => ir::TuneUnit::Ratio,
                TuneUnitSpec::Hz => ir::TuneUnit::Hz,
            },
        },
        quality: match w.quality {
            QualitySpec::Lofi => ir::Quality::Lofi,
            QualitySpec::Medium => ir::Quality::Medium,
            QualitySpec::High => ir::Quality::High,
            QualitySpec::Best => ir::Quality::Best,
        },
        warps: [map_warp(w.warps[0]), map_warp(w.warps[1])],
    }
}

const fn map_side(s: SideSpec) -> ir::Side {
    match s {
        SideSpec::Minus => ir::Side::Minus,
        SideSpec::Plus => ir::Side::Plus,
        SideSpec::Both => ir::Side::Both,
    }
}

const fn unmap_side(s: ir::Side) -> SideSpec {
    match s {
        ir::Side::Minus => SideSpec::Minus,
        ir::Side::Plus => SideSpec::Plus,
        ir::Side::Both => SideSpec::Both,
    }
}

const fn map_warp(w: WarpSpec) -> ir::Warp {
    ir::Warp {
        shape: match w.shape {
            WarpShapeSpec::Off => ir::WarpShape::Off,
            WarpShapeSpec::Sync => ir::WarpShape::Sync,
            WarpShapeSpec::Cosine => ir::WarpShape::Cosine,
            WarpShapeSpec::Arcsine => ir::WarpShape::Arcsine,
            WarpShapeSpec::CosineArcsine => ir::WarpShape::CosineArcsine,
            WarpShapeSpec::Pulse => ir::WarpShape::Pulse,
            WarpShapeSpec::Skew { reach, side } => ir::WarpShape::Skew {
                reach,
                side: map_side(side),
            },
            WarpShapeSpec::Flip => ir::WarpShape::Flip,
            WarpShapeSpec::Mirror => ir::WarpShape::Mirror,
            WarpShapeSpec::Quantize => ir::WarpShape::Quantize,
            WarpShapeSpec::Seesaw => ir::WarpShape::Seesaw,
            WarpShapeSpec::Exp => ir::WarpShape::Exp,
            WarpShapeSpec::Log => ir::WarpShape::Log,
            WarpShapeSpec::LogExp => ir::WarpShape::LogExp,
            WarpShapeSpec::Bend { side } => ir::WarpShape::Bend {
                side: map_side(side),
            },
        },
        shaper: match w.shaper {
            FormShaperSpec::Off => ir::FormShaper::Off,
            FormShaperSpec::Edges => ir::FormShaper::Edges,
            FormShaperSpec::Window => ir::FormShaper::Window,
            FormShaperSpec::Saturate => ir::FormShaper::Saturate,
            FormShaperSpec::Fold => ir::FormShaper::Fold,
            FormShaperSpec::Blinds { slices } => ir::FormShaper::Blinds(slices),
            FormShaperSpec::Arch => ir::FormShaper::Arch,
            FormShaperSpec::Peak => ir::FormShaper::Peak,
            FormShaperSpec::Fall => ir::FormShaper::Fall,
            FormShaperSpec::Wrap => ir::FormShaper::Wrap,
        },
        amount: w.amount,
    }
}

pub(crate) const fn unmap_wavetable(w: ir::Wavetable) -> WavetableSpec {
    WavetableSpec {
        position: w.position,
        phase: w.phase,
        phase_random: w.phase_random,
        gain: w.gain,
        inharmonic: InharmonicSpec {
            on: w.inharmonic.on,
            amount: w.inharmonic.amount,
            range: [w.inharmonic.range.0, w.inharmonic.range.1],
        },
        modosc: ModOscSpec {
            kind: match w.modosc.kind {
                ir::ModOscKind::Off => ModOscKindSpec::Off,
                ir::ModOscKind::Fm => ModOscKindSpec::Fm,
                ir::ModOscKind::FmBy => ModOscKindSpec::FmBy,
                ir::ModOscKind::FmFeedback => ModOscKindSpec::FmFeedback,
                ir::ModOscKind::Pm => ModOscKindSpec::Pm,
                ir::ModOscKind::PmPost => ModOscKindSpec::PmPost,
                ir::ModOscKind::PmFeedback => ModOscKindSpec::PmFeedback,
                ir::ModOscKind::Ring => ModOscKindSpec::Ring,
                ir::ModOscKind::Mix => ModOscKindSpec::Mix,
                ir::ModOscKind::Blend => ModOscKindSpec::Blend,
            },
            amount: w.modosc.amount,
            tune: w.modosc.tune,
            tune_range: [w.modosc.tune_range.0, w.modosc.tune_range.1],
            fm_hz: w.modosc.fm_hz,
            wave: w.modosc.wave,
            unit: match w.modosc.unit {
                ir::TuneUnit::Semitones => TuneUnitSpec::Semitones,
                ir::TuneUnit::Ratio => TuneUnitSpec::Ratio,
                ir::TuneUnit::Hz => TuneUnitSpec::Hz,
            },
        },
        quality: match w.quality {
            ir::Quality::Lofi => QualitySpec::Lofi,
            ir::Quality::Medium => QualitySpec::Medium,
            ir::Quality::High => QualitySpec::High,
            ir::Quality::Best => QualitySpec::Best,
        },
        warps: [unmap_warp(w.warps[0]), unmap_warp(w.warps[1])],
    }
}

const fn unmap_warp(w: ir::Warp) -> WarpSpec {
    WarpSpec {
        shape: match w.shape {
            ir::WarpShape::Off => WarpShapeSpec::Off,
            ir::WarpShape::Sync => WarpShapeSpec::Sync,
            ir::WarpShape::Cosine => WarpShapeSpec::Cosine,
            ir::WarpShape::Arcsine => WarpShapeSpec::Arcsine,
            ir::WarpShape::CosineArcsine => WarpShapeSpec::CosineArcsine,
            ir::WarpShape::Pulse => WarpShapeSpec::Pulse,
            ir::WarpShape::Skew { reach, side } => WarpShapeSpec::Skew {
                reach,
                side: unmap_side(side),
            },
            ir::WarpShape::Flip => WarpShapeSpec::Flip,
            ir::WarpShape::Mirror => WarpShapeSpec::Mirror,
            ir::WarpShape::Quantize => WarpShapeSpec::Quantize,
            ir::WarpShape::Seesaw => WarpShapeSpec::Seesaw,
            ir::WarpShape::Exp => WarpShapeSpec::Exp,
            ir::WarpShape::Log => WarpShapeSpec::Log,
            ir::WarpShape::LogExp => WarpShapeSpec::LogExp,
            ir::WarpShape::Bend { side } => WarpShapeSpec::Bend {
                side: unmap_side(side),
            },
        },
        shaper: match w.shaper {
            ir::FormShaper::Off => FormShaperSpec::Off,
            ir::FormShaper::Edges => FormShaperSpec::Edges,
            ir::FormShaper::Window => FormShaperSpec::Window,
            ir::FormShaper::Saturate => FormShaperSpec::Saturate,
            ir::FormShaper::Fold => FormShaperSpec::Fold,
            ir::FormShaper::Blinds(slices) => FormShaperSpec::Blinds { slices },
            ir::FormShaper::Arch => FormShaperSpec::Arch,
            ir::FormShaper::Peak => FormShaperSpec::Peak,
            ir::FormShaper::Fall => FormShaperSpec::Fall,
            ir::FormShaper::Wrap => FormShaperSpec::Wrap,
        },
        amount: w.amount,
    }
}

/// Declarative group generator descriptor covering all 16 [`ir::Generator`] variants.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
#[allow(clippy::large_enum_variant)]
pub enum GeneratorSpec {
    Pcm {
        sample: String,
        #[serde(default, skip_serializing_if = "is_zero_u64")]
        start: u64,
        #[serde(default, skip_serializing_if = "is_zero_u64")]
        end: u64,
        #[serde(default, skip_serializing_if = "is_false")]
        reverse: bool,
    },
    Wavetable {
        #[serde(flatten)]
        wavetable: WavetableSpec,
    },
    Oscillator {
        #[serde(flatten)]
        wave: OscWaveSpec,
        #[serde(default, skip_serializing_if = "is_zero_f32")]
        tune_semitones: f32,
        #[serde(default, skip_serializing_if = "is_zero_f32")]
        phase: f32,
    },
    Granular {
        sample: String,
        grain_ms: f32,
        density: f32,
        #[serde(default, skip_serializing_if = "is_zero_f32")]
        position: f32,
        #[serde(default, skip_serializing_if = "is_zero_f32")]
        pitch_semitones: f32,
        #[serde(default, skip_serializing_if = "is_zero_f32")]
        spread: f32,
    },
    Additive {
        max_harmonics: u16,
        even_odd: f32,
        slope: f32,
        dissonance: f32,
        beating: f32,
        comb_freq: f32,
        comb_depth: f32,
        cutoff_hz: f32,
        filter_q: f32,
        filter_type: u8,
        filter_order: u8,
        harm_shift: f32,
        freq_shift: f32,
        stretch: f32,
        phase_spread: f32,
        start_phase: f32,
        detune: f32,
        voices: u8,
        #[serde(default, skip_serializing_if = "is_false")]
        safe_bass: bool,
        #[serde(default, skip_serializing_if = "is_zero_f32")]
        tune_semitones: f32,
    },
    UnisonSaw {
        num_oscs: u8,
        detune: f32,
        detune_curve: f32,
        detune_keytrack: f32,
        blend: f32,
        pan_spread: f32,
        phase_spread: f32,
        mod_depth: f32,
        mod_speed: f32,
        osc_mode: u8,
        stack_mode: u8,
        #[serde(default, skip_serializing_if = "is_zero_f32")]
        tune_semitones: f32,
    },
    Wavefolder {
        harmonic: f32,
        timbre: f32,
        symmetry: f32,
        rounding: f32,
        order: u8,
        freq_mod: f32,
        depth_mod: f32,
        phase_mod: f32,
        wav_mod: u8,
        type_mod: u8,
        ratio: f32,
        sine_type: u8,
        filter_mode: u8,
        gate: f32,
        #[serde(default, skip_serializing_if = "is_false")]
        auto_gate: bool,
        resonance: f32,
        #[serde(default, skip_serializing_if = "is_zero_f32")]
        tune_semitones: f32,
    },
    PhaseDistortion {
        depth: f32,
        inflexion: f32,
        shape: u8,
        symmetry: f32,
        swing: f32,
        scale: f32,
        fuzz: f32,
        random: f32,
        oversampling: u8,
        #[serde(default, skip_serializing_if = "is_zero_f32")]
        tune_semitones: f32,
    },
    Fm3Op {
        morph: f32,
        depth: f32,
        balance: f32,
        feedback_b: f32,
        feedback_c: f32,
        shift_b: f32,
        shift_c: f32,
        warp_b: f32,
        warp_c: f32,
        ring_mod: f32,
        transient: f32,
        shape: u8,
        oversampling: u8,
        #[serde(default, skip_serializing_if = "is_zero_f32")]
        tune_semitones: f32,
    },
    FormantPulse {
        formant: f32,
        formant_shift: f32,
        num_formants: u8,
        pulse_width: f32,
        resonance: f32,
        mode: u8,
        phoneme: f32,
        mod_type: u8,
        mod_depth: f32,
        mod_rate: f32,
        morph_time: f32,
        #[serde(default, skip_serializing_if = "is_zero_f32")]
        tune_semitones: f32,
    },
    PluckedString {
        decay: f32,
        brightness: f32,
        excitation_brightness: f32,
        excitation_cutoff: f32,
        noise_volume: f32,
        pick_position: f32,
        pick_depth: f32,
        coupling: f32,
        detune: f32,
        num_strings: u8,
        inharmonicity: f32,
        harmonic_damp: f32,
        hf_bridge_loss: f32,
        stereo: f32,
        #[serde(default, skip_serializing_if = "is_false")]
        sustained: bool,
        #[serde(default, skip_serializing_if = "is_zero_f32")]
        tune_semitones: f32,
    },
    BowedModal {
        bow_force: f32,
        bow_velocity: f32,
        bow_position: f32,
        bow_volume: f32,
        bridge_volume: f32,
        absorption: f32,
        air_absorption: f32,
        decay: f32,
        dynamic_friction: f32,
        hysteresis: f32,
        inharmonicity: f32,
        tension_mult: f32,
        instrument: u8,
        stroke_freq: f32,
        #[serde(default, skip_serializing_if = "is_zero_f32")]
        tune_semitones: f32,
    },
    HarmonicResonator {
        band_coarse: [f32; 6],
        band_fine: [f32; 6],
        band_gain: [f32; 6],
        band_coupling: [f32; 6],
        band_enable: [bool; 6],
        attack_time: f32,
        decay_time: f32,
        decay_scaling: f32,
        gain_noise: f32,
        gain_transient: f32,
        gain_texture: f32,
        noise_cutoff: f32,
        #[serde(default, skip_serializing_if = "is_false")]
        noise_on: bool,
        tone: f32,
        tilt: f32,
        mix: f32,
        width: f32,
        #[serde(default, skip_serializing_if = "is_zero_f32")]
        tune_semitones: f32,
    },
    AdaptiveStretch {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        sample: Option<String>,
        sample_start: f32,
        sample_start_ms: f32,
        window_ms: f32,
        tempo_mult: f32,
        pitch_semitones: f32,
        transient_sens: f32,
        #[serde(default, skip_serializing_if = "is_false")]
        legato: bool,
    },
    SpectralScrub {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        sample: Option<String>,
        position: f32,
        direction: f32,
        speed: f32,
        pitch_semitones: f32,
        noise_mix: f32,
        sin_mix: f32,
        transient_mix: f32,
        envelope_preserve: f32,
        #[serde(default, skip_serializing_if = "is_false")]
        preserve_stereo: bool,
        window_ms: f32,
        window_overlap: f32,
    },
    DualTexture {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        sample: Option<String>,
        gain1: f32,
        gain2: f32,
        pan1: f32,
        pan2: f32,
        pitch1: f32,
        pitch2: f32,
        highpass_hz: f32,
        lowpass_hz: f32,
        bandpass_hz: f32,
        bandwidth: f32,
        #[serde(default, skip_serializing_if = "is_false")]
        bp_on: bool,
        #[serde(default, skip_serializing_if = "is_false")]
        peak_on: bool,
        peak_freq_hz: f32,
        peak_gain_db: f32,
        peak_q: f32,
        mix: f32,
        width: f32,
        sample_start: f32,
        random_start: f32,
        #[serde(default, skip_serializing_if = "is_false")]
        legato: bool,
        #[serde(default, skip_serializing_if = "is_zero_f32")]
        tune_semitones: f32,
    },
}

impl GeneratorSpec {
    /// Returns `true` when this generator synthesizes audio directly without
    /// requiring a PCM sample on each zone.
    #[must_use]
    pub fn is_synth_without_sample(&self) -> bool {
        match self {
            Self::Oscillator { .. }
            | Self::Additive { .. }
            | Self::UnisonSaw { .. }
            | Self::Wavefolder { .. }
            | Self::PhaseDistortion { .. }
            | Self::Fm3Op { .. }
            | Self::FormantPulse { .. }
            | Self::PluckedString { .. }
            | Self::BowedModal { .. }
            | Self::HarmonicResonator { .. } => true,
            Self::AdaptiveStretch { sample, .. }
            | Self::SpectralScrub { sample, .. }
            | Self::DualTexture { sample, .. } => sample.is_none(),
            Self::Pcm { .. } | Self::Wavetable { .. } | Self::Granular { .. } => false,
        }
    }

    /// Returns the referenced sample path, if any.
    #[must_use]
    pub fn sample_path(&self) -> Option<&str> {
        match self {
            Self::Pcm { sample, .. } | Self::Granular { sample, .. } => Some(sample.as_str()),
            Self::AdaptiveStretch { sample, .. }
            | Self::SpectralScrub { sample, .. }
            | Self::DualTexture { sample, .. } => sample.as_deref(),
            _ => None,
        }
    }

    /// Returns a mutable reference to the referenced sample path, if any.
    pub fn sample_path_mut(&mut self) -> Option<&mut String> {
        match self {
            Self::Pcm { sample, .. } | Self::Granular { sample, .. } => Some(sample),
            Self::AdaptiveStretch { sample, .. }
            | Self::SpectralScrub { sample, .. }
            | Self::DualTexture { sample, .. } => sample.as_mut(),
            _ => None,
        }
    }
}

/// Maps any [`GeneratorSpec`] into [`ir::Generator`] (exhaustive over all 16 variants).
pub(crate) fn map_generator(
    g: &GeneratorSpec,
    add_sample: &mut impl FnMut(&str) -> usize,
) -> ir::Generator {
    match g {
        GeneratorSpec::Pcm {
            sample,
            start,
            end,
            reverse,
        } => ir::Generator::Pcm {
            sample: add_sample(sample),
            start: *start,
            end: *end,
            reverse: *reverse,
        },
        GeneratorSpec::Wavetable { wavetable } => {
            ir::Generator::Wavetable(map_wavetable(*wavetable))
        }
        GeneratorSpec::Oscillator {
            wave,
            tune_semitones,
            phase,
        } => ir::Generator::Oscillator {
            wave: map_wave(*wave),
            tune_semitones: *tune_semitones,
            phase: *phase,
        },
        GeneratorSpec::Granular {
            sample,
            grain_ms,
            density,
            position,
            pitch_semitones,
            spread,
        } => ir::Generator::Granular {
            sample: add_sample(sample),
            grain_ms: *grain_ms,
            density: *density,
            position: *position,
            pitch_semitones: *pitch_semitones,
            spread: *spread,
        },
        GeneratorSpec::Additive {
            max_harmonics,
            even_odd,
            slope,
            dissonance,
            beating,
            comb_freq,
            comb_depth,
            cutoff_hz,
            filter_q,
            filter_type,
            filter_order,
            harm_shift,
            freq_shift,
            stretch,
            phase_spread,
            start_phase,
            detune,
            voices,
            safe_bass,
            tune_semitones,
        } => ir::Generator::Additive {
            max_harmonics: *max_harmonics,
            even_odd: *even_odd,
            slope: *slope,
            dissonance: *dissonance,
            beating: *beating,
            comb_freq: *comb_freq,
            comb_depth: *comb_depth,
            cutoff_hz: *cutoff_hz,
            filter_q: *filter_q,
            filter_type: *filter_type,
            filter_order: *filter_order,
            harm_shift: *harm_shift,
            freq_shift: *freq_shift,
            stretch: *stretch,
            phase_spread: *phase_spread,
            start_phase: *start_phase,
            detune: *detune,
            voices: *voices,
            safe_bass: *safe_bass,
            tune_semitones: *tune_semitones,
        },
        GeneratorSpec::UnisonSaw {
            num_oscs,
            detune,
            detune_curve,
            detune_keytrack,
            blend,
            pan_spread,
            phase_spread,
            mod_depth,
            mod_speed,
            osc_mode,
            stack_mode,
            tune_semitones,
        } => ir::Generator::UnisonSaw {
            num_oscs: *num_oscs,
            detune: *detune,
            detune_curve: *detune_curve,
            detune_keytrack: *detune_keytrack,
            blend: *blend,
            pan_spread: *pan_spread,
            phase_spread: *phase_spread,
            mod_depth: *mod_depth,
            mod_speed: *mod_speed,
            osc_mode: *osc_mode,
            stack_mode: *stack_mode,
            tune_semitones: *tune_semitones,
        },
        GeneratorSpec::Wavefolder {
            harmonic,
            timbre,
            symmetry,
            rounding,
            order,
            freq_mod,
            depth_mod,
            phase_mod,
            wav_mod,
            type_mod,
            ratio,
            sine_type,
            filter_mode,
            gate,
            auto_gate,
            resonance,
            tune_semitones,
        } => ir::Generator::Wavefolder {
            harmonic: *harmonic,
            timbre: *timbre,
            symmetry: *symmetry,
            rounding: *rounding,
            order: *order,
            freq_mod: *freq_mod,
            depth_mod: *depth_mod,
            phase_mod: *phase_mod,
            wav_mod: *wav_mod,
            type_mod: *type_mod,
            ratio: *ratio,
            sine_type: *sine_type,
            filter_mode: *filter_mode,
            gate: *gate,
            auto_gate: *auto_gate,
            resonance: *resonance,
            tune_semitones: *tune_semitones,
        },
        GeneratorSpec::PhaseDistortion {
            depth,
            inflexion,
            shape,
            symmetry,
            swing,
            scale,
            fuzz,
            random,
            oversampling,
            tune_semitones,
        } => ir::Generator::PhaseDistortion {
            depth: *depth,
            inflexion: *inflexion,
            shape: *shape,
            symmetry: *symmetry,
            swing: *swing,
            scale: *scale,
            fuzz: *fuzz,
            random: *random,
            oversampling: *oversampling,
            tune_semitones: *tune_semitones,
        },
        GeneratorSpec::Fm3Op {
            morph,
            depth,
            balance,
            feedback_b,
            feedback_c,
            shift_b,
            shift_c,
            warp_b,
            warp_c,
            ring_mod,
            transient,
            shape,
            oversampling,
            tune_semitones,
        } => ir::Generator::Fm3Op {
            morph: *morph,
            depth: *depth,
            balance: *balance,
            feedback_b: *feedback_b,
            feedback_c: *feedback_c,
            shift_b: *shift_b,
            shift_c: *shift_c,
            warp_b: *warp_b,
            warp_c: *warp_c,
            ring_mod: *ring_mod,
            transient: *transient,
            shape: *shape,
            oversampling: *oversampling,
            tune_semitones: *tune_semitones,
        },
        GeneratorSpec::FormantPulse {
            formant,
            formant_shift,
            num_formants,
            pulse_width,
            resonance,
            mode,
            phoneme,
            mod_type,
            mod_depth,
            mod_rate,
            morph_time,
            tune_semitones,
        } => ir::Generator::FormantPulse {
            formant: *formant,
            formant_shift: *formant_shift,
            num_formants: *num_formants,
            pulse_width: *pulse_width,
            resonance: *resonance,
            mode: *mode,
            phoneme: *phoneme,
            mod_type: *mod_type,
            mod_depth: *mod_depth,
            mod_rate: *mod_rate,
            morph_time: *morph_time,
            tune_semitones: *tune_semitones,
        },
        GeneratorSpec::PluckedString {
            decay,
            brightness,
            excitation_brightness,
            excitation_cutoff,
            noise_volume,
            pick_position,
            pick_depth,
            coupling,
            detune,
            num_strings,
            inharmonicity,
            harmonic_damp,
            hf_bridge_loss,
            stereo,
            sustained,
            tune_semitones,
        } => ir::Generator::PluckedString {
            decay: *decay,
            brightness: *brightness,
            excitation_brightness: *excitation_brightness,
            excitation_cutoff: *excitation_cutoff,
            noise_volume: *noise_volume,
            pick_position: *pick_position,
            pick_depth: *pick_depth,
            coupling: *coupling,
            detune: *detune,
            num_strings: *num_strings,
            inharmonicity: *inharmonicity,
            harmonic_damp: *harmonic_damp,
            hf_bridge_loss: *hf_bridge_loss,
            stereo: *stereo,
            sustained: *sustained,
            tune_semitones: *tune_semitones,
        },
        GeneratorSpec::BowedModal {
            bow_force,
            bow_velocity,
            bow_position,
            bow_volume,
            bridge_volume,
            absorption,
            air_absorption,
            decay,
            dynamic_friction,
            hysteresis,
            inharmonicity,
            tension_mult,
            instrument,
            stroke_freq,
            tune_semitones,
        } => ir::Generator::BowedModal {
            bow_force: *bow_force,
            bow_velocity: *bow_velocity,
            bow_position: *bow_position,
            bow_volume: *bow_volume,
            bridge_volume: *bridge_volume,
            absorption: *absorption,
            air_absorption: *air_absorption,
            decay: *decay,
            dynamic_friction: *dynamic_friction,
            hysteresis: *hysteresis,
            inharmonicity: *inharmonicity,
            tension_mult: *tension_mult,
            instrument: *instrument,
            stroke_freq: *stroke_freq,
            tune_semitones: *tune_semitones,
        },
        GeneratorSpec::HarmonicResonator {
            band_coarse,
            band_fine,
            band_gain,
            band_coupling,
            band_enable,
            attack_time,
            decay_time,
            decay_scaling,
            gain_noise,
            gain_transient,
            gain_texture,
            noise_cutoff,
            noise_on,
            tone,
            tilt,
            mix,
            width,
            tune_semitones,
        } => ir::Generator::HarmonicResonator {
            band_coarse: *band_coarse,
            band_fine: *band_fine,
            band_gain: *band_gain,
            band_coupling: *band_coupling,
            band_enable: *band_enable,
            attack_time: *attack_time,
            decay_time: *decay_time,
            decay_scaling: *decay_scaling,
            gain_noise: *gain_noise,
            gain_transient: *gain_transient,
            gain_texture: *gain_texture,
            noise_cutoff: *noise_cutoff,
            noise_on: *noise_on,
            tone: *tone,
            tilt: *tilt,
            mix: *mix,
            width: *width,
            tune_semitones: *tune_semitones,
        },
        GeneratorSpec::AdaptiveStretch {
            sample,
            sample_start,
            sample_start_ms,
            window_ms,
            tempo_mult,
            pitch_semitones,
            transient_sens,
            legato,
        } => ir::Generator::AdaptiveStretch {
            sample: sample.as_deref().map(add_sample),
            sample_start: *sample_start,
            sample_start_ms: *sample_start_ms,
            window_ms: *window_ms,
            tempo_mult: *tempo_mult,
            pitch_semitones: *pitch_semitones,
            transient_sens: *transient_sens,
            legato: *legato,
        },
        GeneratorSpec::SpectralScrub {
            sample,
            position,
            direction,
            speed,
            pitch_semitones,
            noise_mix,
            sin_mix,
            transient_mix,
            envelope_preserve,
            preserve_stereo,
            window_ms,
            window_overlap,
        } => ir::Generator::SpectralScrub {
            sample: sample.as_deref().map(add_sample),
            position: *position,
            direction: *direction,
            speed: *speed,
            pitch_semitones: *pitch_semitones,
            noise_mix: *noise_mix,
            sin_mix: *sin_mix,
            transient_mix: *transient_mix,
            envelope_preserve: *envelope_preserve,
            preserve_stereo: *preserve_stereo,
            window_ms: *window_ms,
            window_overlap: *window_overlap,
        },
        GeneratorSpec::DualTexture {
            sample,
            gain1,
            gain2,
            pan1,
            pan2,
            pitch1,
            pitch2,
            highpass_hz,
            lowpass_hz,
            bandpass_hz,
            bandwidth,
            bp_on,
            peak_on,
            peak_freq_hz,
            peak_gain_db,
            peak_q,
            mix,
            width,
            sample_start,
            random_start,
            legato,
            tune_semitones,
        } => ir::Generator::DualTexture {
            sample: sample.as_deref().map(add_sample),
            gain1: *gain1,
            gain2: *gain2,
            pan1: *pan1,
            pan2: *pan2,
            pitch1: *pitch1,
            pitch2: *pitch2,
            highpass_hz: *highpass_hz,
            lowpass_hz: *lowpass_hz,
            bandpass_hz: *bandpass_hz,
            bandwidth: *bandwidth,
            bp_on: *bp_on,
            peak_on: *peak_on,
            peak_freq_hz: *peak_freq_hz,
            peak_gain_db: *peak_gain_db,
            peak_q: *peak_q,
            mix: *mix,
            width: *width,
            sample_start: *sample_start,
            random_start: *random_start,
            legato: *legato,
            tune_semitones: *tune_semitones,
        },
    }
}

/// Losslessly unmaps any [`ir::Generator`] into [`GeneratorSpec`] (exhaustive over all 16 variants).
pub(crate) fn unmap_generator(
    g: &ir::Generator,
    sample_ref: &impl Fn(usize) -> Result<String, Error>,
) -> Result<GeneratorSpec, Error> {
    Ok(match *g {
        ir::Generator::Pcm {
            sample,
            start,
            end,
            reverse,
        } => GeneratorSpec::Pcm {
            sample: sample_ref(sample)?,
            start,
            end,
            reverse,
        },
        ir::Generator::Wavetable(wt) => GeneratorSpec::Wavetable {
            wavetable: unmap_wavetable(wt),
        },
        ir::Generator::Oscillator {
            wave,
            tune_semitones,
            phase,
        } => GeneratorSpec::Oscillator {
            wave: unmap_wave(wave),
            tune_semitones,
            phase,
        },
        ir::Generator::Granular {
            sample,
            grain_ms,
            density,
            position,
            pitch_semitones,
            spread,
        } => GeneratorSpec::Granular {
            sample: sample_ref(sample)?,
            grain_ms,
            density,
            position,
            pitch_semitones,
            spread,
        },
        ir::Generator::Additive {
            max_harmonics,
            even_odd,
            slope,
            dissonance,
            beating,
            comb_freq,
            comb_depth,
            cutoff_hz,
            filter_q,
            filter_type,
            filter_order,
            harm_shift,
            freq_shift,
            stretch,
            phase_spread,
            start_phase,
            detune,
            voices,
            safe_bass,
            tune_semitones,
        } => GeneratorSpec::Additive {
            max_harmonics,
            even_odd,
            slope,
            dissonance,
            beating,
            comb_freq,
            comb_depth,
            cutoff_hz,
            filter_q,
            filter_type,
            filter_order,
            harm_shift,
            freq_shift,
            stretch,
            phase_spread,
            start_phase,
            detune,
            voices,
            safe_bass,
            tune_semitones,
        },
        ir::Generator::UnisonSaw {
            num_oscs,
            detune,
            detune_curve,
            detune_keytrack,
            blend,
            pan_spread,
            phase_spread,
            mod_depth,
            mod_speed,
            osc_mode,
            stack_mode,
            tune_semitones,
        } => GeneratorSpec::UnisonSaw {
            num_oscs,
            detune,
            detune_curve,
            detune_keytrack,
            blend,
            pan_spread,
            phase_spread,
            mod_depth,
            mod_speed,
            osc_mode,
            stack_mode,
            tune_semitones,
        },
        ir::Generator::Wavefolder {
            harmonic,
            timbre,
            symmetry,
            rounding,
            order,
            freq_mod,
            depth_mod,
            phase_mod,
            wav_mod,
            type_mod,
            ratio,
            sine_type,
            filter_mode,
            gate,
            auto_gate,
            resonance,
            tune_semitones,
        } => GeneratorSpec::Wavefolder {
            harmonic,
            timbre,
            symmetry,
            rounding,
            order,
            freq_mod,
            depth_mod,
            phase_mod,
            wav_mod,
            type_mod,
            ratio,
            sine_type,
            filter_mode,
            gate,
            auto_gate,
            resonance,
            tune_semitones,
        },
        ir::Generator::PhaseDistortion {
            depth,
            inflexion,
            shape,
            symmetry,
            swing,
            scale,
            fuzz,
            random,
            oversampling,
            tune_semitones,
        } => GeneratorSpec::PhaseDistortion {
            depth,
            inflexion,
            shape,
            symmetry,
            swing,
            scale,
            fuzz,
            random,
            oversampling,
            tune_semitones,
        },
        ir::Generator::Fm3Op {
            morph,
            depth,
            balance,
            feedback_b,
            feedback_c,
            shift_b,
            shift_c,
            warp_b,
            warp_c,
            ring_mod,
            transient,
            shape,
            oversampling,
            tune_semitones,
        } => GeneratorSpec::Fm3Op {
            morph,
            depth,
            balance,
            feedback_b,
            feedback_c,
            shift_b,
            shift_c,
            warp_b,
            warp_c,
            ring_mod,
            transient,
            shape,
            oversampling,
            tune_semitones,
        },
        ir::Generator::FormantPulse {
            formant,
            formant_shift,
            num_formants,
            pulse_width,
            resonance,
            mode,
            phoneme,
            mod_type,
            mod_depth,
            mod_rate,
            morph_time,
            tune_semitones,
        } => GeneratorSpec::FormantPulse {
            formant,
            formant_shift,
            num_formants,
            pulse_width,
            resonance,
            mode,
            phoneme,
            mod_type,
            mod_depth,
            mod_rate,
            morph_time,
            tune_semitones,
        },
        ir::Generator::PluckedString {
            decay,
            brightness,
            excitation_brightness,
            excitation_cutoff,
            noise_volume,
            pick_position,
            pick_depth,
            coupling,
            detune,
            num_strings,
            inharmonicity,
            harmonic_damp,
            hf_bridge_loss,
            stereo,
            sustained,
            tune_semitones,
        } => GeneratorSpec::PluckedString {
            decay,
            brightness,
            excitation_brightness,
            excitation_cutoff,
            noise_volume,
            pick_position,
            pick_depth,
            coupling,
            detune,
            num_strings,
            inharmonicity,
            harmonic_damp,
            hf_bridge_loss,
            stereo,
            sustained,
            tune_semitones,
        },
        ir::Generator::BowedModal {
            bow_force,
            bow_velocity,
            bow_position,
            bow_volume,
            bridge_volume,
            absorption,
            air_absorption,
            decay,
            dynamic_friction,
            hysteresis,
            inharmonicity,
            tension_mult,
            instrument,
            stroke_freq,
            tune_semitones,
        } => GeneratorSpec::BowedModal {
            bow_force,
            bow_velocity,
            bow_position,
            bow_volume,
            bridge_volume,
            absorption,
            air_absorption,
            decay,
            dynamic_friction,
            hysteresis,
            inharmonicity,
            tension_mult,
            instrument,
            stroke_freq,
            tune_semitones,
        },
        ir::Generator::HarmonicResonator {
            band_coarse,
            band_fine,
            band_gain,
            band_coupling,
            band_enable,
            attack_time,
            decay_time,
            decay_scaling,
            gain_noise,
            gain_transient,
            gain_texture,
            noise_cutoff,
            noise_on,
            tone,
            tilt,
            mix,
            width,
            tune_semitones,
        } => GeneratorSpec::HarmonicResonator {
            band_coarse,
            band_fine,
            band_gain,
            band_coupling,
            band_enable,
            attack_time,
            decay_time,
            decay_scaling,
            gain_noise,
            gain_transient,
            gain_texture,
            noise_cutoff,
            noise_on,
            tone,
            tilt,
            mix,
            width,
            tune_semitones,
        },
        ir::Generator::AdaptiveStretch {
            sample,
            sample_start,
            sample_start_ms,
            window_ms,
            tempo_mult,
            pitch_semitones,
            transient_sens,
            legato,
        } => GeneratorSpec::AdaptiveStretch {
            sample: sample.map(sample_ref).transpose()?,
            sample_start,
            sample_start_ms,
            window_ms,
            tempo_mult,
            pitch_semitones,
            transient_sens,
            legato,
        },
        ir::Generator::SpectralScrub {
            sample,
            position,
            direction,
            speed,
            pitch_semitones,
            noise_mix,
            sin_mix,
            transient_mix,
            envelope_preserve,
            preserve_stereo,
            window_ms,
            window_overlap,
        } => GeneratorSpec::SpectralScrub {
            sample: sample.map(sample_ref).transpose()?,
            position,
            direction,
            speed,
            pitch_semitones,
            noise_mix,
            sin_mix,
            transient_mix,
            envelope_preserve,
            preserve_stereo,
            window_ms,
            window_overlap,
        },
        ir::Generator::DualTexture {
            sample,
            gain1,
            gain2,
            pan1,
            pan2,
            pitch1,
            pitch2,
            highpass_hz,
            lowpass_hz,
            bandpass_hz,
            bandwidth,
            bp_on,
            peak_on,
            peak_freq_hz,
            peak_gain_db,
            peak_q,
            mix,
            width,
            sample_start,
            random_start,
            legato,
            tune_semitones,
        } => GeneratorSpec::DualTexture {
            sample: sample.map(sample_ref).transpose()?,
            gain1,
            gain2,
            pan1,
            pan2,
            pitch1,
            pitch2,
            highpass_hz,
            lowpass_hz,
            bandpass_hz,
            bandwidth,
            bp_on,
            peak_on,
            peak_freq_hz,
            peak_gain_db,
            peak_q,
            mix,
            width,
            sample_start,
            random_start,
            legato,
            tune_semitones,
        },
    })
}
