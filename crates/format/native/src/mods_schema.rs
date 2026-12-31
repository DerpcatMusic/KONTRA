//! Lossless declarative schema and bidirectional IR mappers for all
//! modulation sources, targets, laws, LFOs, MSEG breakpoint envelopes,
//! transfer shapers, blends, and envelope followers.

use kontra_ir as ir;
use serde::{Deserialize, Serialize};

use crate::effects_schema::{RateSpec, map_rate, unmap_rate};
use crate::generators_schema::{OscWaveSpec, map_wave, unmap_wave};

const fn default_one_f32() -> f32 {
    1.0
}

fn is_false(v: &bool) -> bool {
    !*v
}

fn is_zero_u16(v: &u16) -> bool {
    *v == 0
}

fn is_zero_f32(v: &f32) -> bool {
    *v == 0.0
}

fn is_one_f32(v: &f32) -> bool {
    (*v - 1.0).abs() == 0.0
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NoteExprSpec {
    Pressure,
    Brightness,
    Vibrato,
    Expression,
    Tune,
    Gain,
    Pan,
}

const fn map_note_expr(v: NoteExprSpec) -> ir::NoteExpr {
    match v {
        NoteExprSpec::Pressure => ir::NoteExpr::Pressure,
        NoteExprSpec::Brightness => ir::NoteExpr::Brightness,
        NoteExprSpec::Vibrato => ir::NoteExpr::Vibrato,
        NoteExprSpec::Expression => ir::NoteExpr::Expression,
        NoteExprSpec::Tune => ir::NoteExpr::Tune,
        NoteExprSpec::Gain => ir::NoteExpr::Gain,
        NoteExprSpec::Pan => ir::NoteExpr::Pan,
    }
}

const fn unmap_note_expr(v: ir::NoteExpr) -> NoteExprSpec {
    match v {
        ir::NoteExpr::Pressure => NoteExprSpec::Pressure,
        ir::NoteExpr::Brightness => NoteExprSpec::Brightness,
        ir::NoteExpr::Vibrato => NoteExprSpec::Vibrato,
        ir::NoteExpr::Expression => NoteExprSpec::Expression,
        ir::NoteExpr::Tune => NoteExprSpec::Tune,
        ir::NoteExpr::Gain => NoteExprSpec::Gain,
        ir::NoteExpr::Pan => NoteExprSpec::Pan,
    }
}

/// Complete modulation source enum covering all 23 [`ir::Source`] variants (v1-compatible).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "source", rename_all = "snake_case")]
pub enum SourceSpec {
    Velocity,
    ReleaseVelocity,
    Controller {
        cc: u8,
    },
    ControllerFrom {
        cc: u8,
        start: u8,
    },
    PitchBend,
    Pressure,
    PolyPressure,
    ChannelPressure,
    NoteExpr {
        expr: NoteExprSpec,
    },
    PerNoteCc {
        registered: bool,
        index: u8,
    },
    Key,
    Envelope {
        index: u8,
    },
    Shaped {
        index: u8,
    },
    Lfo {
        index: u8,
    },
    Blend {
        index: u8,
    },
    #[default]
    Constant,
    Script {
        id: u16,
    },
    ScriptBipolar {
        id: u16,
    },
    Macro {
        index: u16,
    },
    HeldTime {
        span_ms: u32,
    },
    Random {
        #[serde(default)]
        bipolar: bool,
    },
    ZoneEnvelope {
        slot: u8,
    },
    EnvelopeFollower {
        index: u8,
    },
    VoiceStep {
        steps: u8,
        #[serde(default)]
        legato: bool,
    },
}

pub(crate) const fn map_source(v: SourceSpec) -> ir::Source {
    match v {
        SourceSpec::Velocity => ir::Source::Velocity,
        SourceSpec::ReleaseVelocity => ir::Source::ReleaseVelocity,
        SourceSpec::Controller { cc } => ir::Source::Controller(cc),
        SourceSpec::ControllerFrom { cc, start } => ir::Source::ControllerFrom { cc, start },
        SourceSpec::PitchBend => ir::Source::PitchBend,
        SourceSpec::Pressure => ir::Source::Pressure,
        SourceSpec::PolyPressure => ir::Source::PolyPressure,
        SourceSpec::ChannelPressure => ir::Source::ChannelPressure,
        SourceSpec::NoteExpr { expr } => ir::Source::NoteExpr(map_note_expr(expr)),
        SourceSpec::PerNoteCc { registered, index } => ir::Source::PerNoteCc { registered, index },
        SourceSpec::Key => ir::Source::Key,
        SourceSpec::Envelope { index } => ir::Source::Envelope(index),
        SourceSpec::Shaped { index } => ir::Source::Shaped(index),
        SourceSpec::Lfo { index } => ir::Source::Lfo(index),
        SourceSpec::Blend { index } => ir::Source::Blend(index),
        SourceSpec::Constant => ir::Source::Constant,
        SourceSpec::Script { id } => ir::Source::Script(id),
        SourceSpec::ScriptBipolar { id } => ir::Source::ScriptBipolar(id),
        SourceSpec::Macro { index } => ir::Source::Macro(index),
        SourceSpec::HeldTime { span_ms } => ir::Source::HeldTime { span_ms },
        SourceSpec::Random { bipolar } => ir::Source::Random { bipolar },
        SourceSpec::ZoneEnvelope { slot } => ir::Source::ZoneEnvelope(slot),
        SourceSpec::EnvelopeFollower { index } => ir::Source::EnvelopeFollower(index),
        SourceSpec::VoiceStep { steps, legato } => ir::Source::VoiceStep { steps, legato },
    }
}

pub(crate) const fn unmap_source(v: ir::Source) -> SourceSpec {
    match v {
        ir::Source::Velocity => SourceSpec::Velocity,
        ir::Source::ReleaseVelocity => SourceSpec::ReleaseVelocity,
        ir::Source::Controller(cc) => SourceSpec::Controller { cc },
        ir::Source::ControllerFrom { cc, start } => SourceSpec::ControllerFrom { cc, start },
        ir::Source::PitchBend => SourceSpec::PitchBend,
        ir::Source::Pressure => SourceSpec::Pressure,
        ir::Source::PolyPressure => SourceSpec::PolyPressure,
        ir::Source::ChannelPressure => SourceSpec::ChannelPressure,
        ir::Source::NoteExpr(expr) => SourceSpec::NoteExpr {
            expr: unmap_note_expr(expr),
        },
        ir::Source::PerNoteCc { registered, index } => SourceSpec::PerNoteCc { registered, index },
        ir::Source::Key => SourceSpec::Key,
        ir::Source::Envelope(index) => SourceSpec::Envelope { index },
        ir::Source::Shaped(index) => SourceSpec::Shaped { index },
        ir::Source::Lfo(index) => SourceSpec::Lfo { index },
        ir::Source::Blend(index) => SourceSpec::Blend { index },
        ir::Source::Constant => SourceSpec::Constant,
        ir::Source::Script(id) => SourceSpec::Script { id },
        ir::Source::ScriptBipolar(id) => SourceSpec::ScriptBipolar { id },
        ir::Source::Macro(index) => SourceSpec::Macro { index },
        ir::Source::HeldTime { span_ms } => SourceSpec::HeldTime { span_ms },
        ir::Source::Random { bipolar } => SourceSpec::Random { bipolar },
        ir::Source::ZoneEnvelope(slot) => SourceSpec::ZoneEnvelope { slot },
        ir::Source::EnvelopeFollower(index) => SourceSpec::EnvelopeFollower { index },
        ir::Source::VoiceStep { steps, legato } => SourceSpec::VoiceStep { steps, legato },
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "curve", rename_all = "snake_case")]
pub enum CurveSpec {
    Decibels { range: f32 },
    Depth { power: u8 },
    Squared,
    Falling,
    Signed,
}

pub(crate) const fn map_curve(v: CurveSpec) -> ir::Curve {
    match v {
        CurveSpec::Decibels { range } => ir::Curve::Decibels(range),
        CurveSpec::Depth { power } => ir::Curve::Depth { power },
        CurveSpec::Squared => ir::Curve::Squared,
        CurveSpec::Falling => ir::Curve::Falling,
        CurveSpec::Signed => ir::Curve::Signed,
    }
}

pub(crate) const fn unmap_curve(v: ir::Curve) -> CurveSpec {
    match v {
        ir::Curve::Decibels(range) => CurveSpec::Decibels { range },
        ir::Curve::Depth { power } => CurveSpec::Depth { power },
        ir::Curve::Squared => CurveSpec::Squared,
        ir::Curve::Falling => CurveSpec::Falling,
        ir::Curve::Signed => CurveSpec::Signed,
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "scale", rename_all = "snake_case")]
pub enum TimeScaleSpec {
    Linear { power: u8 },
    LogKnob { floor_ms: f32, power: u8 },
}

pub(crate) const fn map_time_scale(v: TimeScaleSpec) -> ir::TimeScale {
    match v {
        TimeScaleSpec::Linear { power } => ir::TimeScale::Linear { power },
        TimeScaleSpec::LogKnob { floor_ms, power } => ir::TimeScale::LogKnob { floor_ms, power },
    }
}

pub(crate) const fn unmap_time_scale(v: ir::TimeScale) -> TimeScaleSpec {
    match v {
        ir::TimeScale::Linear { power } => TimeScaleSpec::Linear { power },
        ir::TimeScale::LogKnob { floor_ms, power } => TimeScaleSpec::LogKnob { floor_ms, power },
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EnvStageSpec {
    Attack,
    Hold,
    Decay,
    Sustain,
    Release,
    Decay1,
    Break,
    Decay2,
}

const fn map_env_stage(v: EnvStageSpec) -> ir::EnvStage {
    match v {
        EnvStageSpec::Attack => ir::EnvStage::Attack,
        EnvStageSpec::Hold => ir::EnvStage::Hold,
        EnvStageSpec::Decay => ir::EnvStage::Decay,
        EnvStageSpec::Sustain => ir::EnvStage::Sustain,
        EnvStageSpec::Release => ir::EnvStage::Release,
        EnvStageSpec::Decay1 => ir::EnvStage::Decay1,
        EnvStageSpec::Break => ir::EnvStage::Break,
        EnvStageSpec::Decay2 => ir::EnvStage::Decay2,
    }
}

const fn unmap_env_stage(v: ir::EnvStage) -> EnvStageSpec {
    match v {
        ir::EnvStage::Attack => EnvStageSpec::Attack,
        ir::EnvStage::Hold => EnvStageSpec::Hold,
        ir::EnvStage::Decay => EnvStageSpec::Decay,
        ir::EnvStage::Sustain => EnvStageSpec::Sustain,
        ir::EnvStage::Release => EnvStageSpec::Release,
        ir::EnvStage::Decay1 => EnvStageSpec::Decay1,
        ir::EnvStage::Break => EnvStageSpec::Break,
        ir::EnvStage::Decay2 => EnvStageSpec::Decay2,
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LfoParamSpec {
    Phase,
    Rate,
    Hz,
    Division,
    PulseWidth,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SourceParamSpec {
    FormantShift,
    Overlap,
    GrainSize,
    GrainSpeed,
    PlayDirection,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "table_value", rename_all = "snake_case")]
pub enum TableValueSpec {
    Position,
    Warp { index: u8 },
    Inharmonic,
    ModAmount,
    ModTune,
    Phase,
    PhaseRandom,
}

macro_rules! define_effect_param_spec {
    (
        plain: [$($p:ident),* $(,)?],
        indexed: [$($i:ident),* $(,)?]
    ) => {
        /// Complete declarative enum mirroring all [`ir::EffectParam`] variants.
        #[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
        #[serde(tag = "param", rename_all = "snake_case")]
        pub enum EffectParamSpec {
            $($p,)*
            $($i { index: u8 },)*
        }

        const fn map_effect_param(v: EffectParamSpec) -> ir::EffectParam {
            match v {
                $(EffectParamSpec::$p => ir::EffectParam::$p,)*
                $(EffectParamSpec::$i { index } => ir::EffectParam::$i(index),)*
            }
        }

        const fn unmap_effect_param(v: ir::EffectParam) -> EffectParamSpec {
            match v {
                $(ir::EffectParam::$p => EffectParamSpec::$p,)*
                $(ir::EffectParam::$i(index) => EffectParamSpec::$i { index },)*
            }
        }
    };
}

define_effect_param_spec! {
    plain: [
        FormantTalk, FormantSharp, FormantSize,
        ShaperAmount, ShaperLowpassHz,
        CrushRate, CrushBits,
        CompressorThreshold, CompressorRatio, CompressorAttack, CompressorRelease,
        CompressorMakeup, CompressorMix, CompressorKnee,
        ModRate, ModPhase, PhaserExponent, PhaserFeedback,
        TransientAttack, TransientSustain, TransientGain,
        ReverbSeconds, ReverbDamping, ReverbStereo, ReverbHighCut, ReverbPredelay,
        LimiterInput, LimiterRelease,
        FilterHz, FilterGain, FilterLastDamping,
        CascadeHz, CascadeGain,
        ClockedCutoff, ClockedResonance,
        DelayMs, DelayDampingHz, DelayLowCutHz, DelayShelfHz, DelayShelfDb,
        Output, Dry,
        SecondaryCutoffHz, SecondaryResonance, PrimaryResonance, FilterBandwidth,
        FilterFm, FilterFeedbackType, FilterFeedback,
        EqPassHpHz, EqPassLpHz,
        StereoWidth, StereoPan,
        SurroundX, SurroundY, SurroundDistance, SurroundAzimuth,
        WahPeakHz, SpectralMorphPos, OverdriveDrive,
        OverdriveTone, CrushNoise, CrushNoiseTone, ShaperWarmth, ShaperRolloff,
        ModBeats, SecondaryCutoffOctaves, EqPassHpOctaves, EqPassLpOctaves,
    ],
    indexed: [
        BellOctaves, BellHz, BellQ, BellGain,
        FilterDamping,
        CascadeShift, CascadeQ, CascadeLimit, CascadePeak, CascadeMorph, CascadeWet,
        DelayInput, DelayLoop, SendLevel,
    ]
}

/// Complete modulation target enum covering all 23 [`ir::ParamAddr`] variants.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "addr", rename_all = "snake_case")]
pub enum ParamAddrSpec {
    AmpEnvelope,
    Volume,
    Pitch,
    Pan,
    SampleStart,
    LoopShift {
        length: bool,
    },
    EnvelopeStage {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        envelope: Option<u8>,
        stage: EnvStageSpec,
    },
    LfoParam {
        lfo: u8,
        param: LfoParamSpec,
    },
    FilterCutoff {
        insert: u8,
    },
    FilterResonance {
        insert: u8,
    },
    EqBandGain {
        insert: u8,
        band: u8,
    },
    EffectParam {
        insert: u8,
        param: EffectParamSpec,
    },
    Wavetable {
        value: TableValueSpec,
    },
    ZoneMix {
        zone: u16,
        row: u8,
        side: u8,
    },
    RouteIntensity {
        of: SourceSpec,
    },
    BusSend {
        send: u8,
    },
    SourceParam {
        param: SourceParamSpec,
    },
    StepModStepAmp {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        shaper: Option<u8>,
        step: u8,
    },
    FlexStageLevel {
        envelope: u8,
        stage: u8,
    },
    FlexStageTime {
        envelope: u8,
        stage: u8,
    },
    FlexStageSlope {
        envelope: u8,
        stage: u8,
    },
    LegacyAddIntensity {
        of: SourceSpec,
    },
    SidechainLevel {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        bus: Option<u8>,
    },
}

const fn map_param_addr(v: ParamAddrSpec) -> ir::ParamAddr {
    match v {
        ParamAddrSpec::AmpEnvelope => ir::ParamAddr::AmpEnvelope,
        ParamAddrSpec::Volume => ir::ParamAddr::Volume,
        ParamAddrSpec::Pitch => ir::ParamAddr::Pitch,
        ParamAddrSpec::Pan => ir::ParamAddr::Pan,
        ParamAddrSpec::SampleStart => ir::ParamAddr::SampleStart,
        ParamAddrSpec::LoopShift { length } => ir::ParamAddr::LoopShift { length },
        ParamAddrSpec::EnvelopeStage { envelope, stage } => ir::ParamAddr::EnvelopeStage {
            envelope,
            stage: map_env_stage(stage),
        },
        ParamAddrSpec::LfoParam { lfo, param } => ir::ParamAddr::LfoParam {
            lfo,
            param: match param {
                LfoParamSpec::Phase => ir::LfoParam::Phase,
                LfoParamSpec::Rate => ir::LfoParam::Rate,
                LfoParamSpec::Hz => ir::LfoParam::Hz,
                LfoParamSpec::Division => ir::LfoParam::Division,
                LfoParamSpec::PulseWidth => ir::LfoParam::PulseWidth,
            },
        },
        ParamAddrSpec::FilterCutoff { insert } => ir::ParamAddr::FilterCutoff { insert },
        ParamAddrSpec::FilterResonance { insert } => ir::ParamAddr::FilterResonance { insert },
        ParamAddrSpec::EqBandGain { insert, band } => ir::ParamAddr::EqBandGain { insert, band },
        ParamAddrSpec::EffectParam { insert, param } => ir::ParamAddr::EffectParam {
            insert,
            param: map_effect_param(param),
        },
        ParamAddrSpec::Wavetable { value } => ir::ParamAddr::Wavetable(match value {
            TableValueSpec::Position => ir::TableValue::Position,
            TableValueSpec::Warp { index } => ir::TableValue::Warp(index),
            TableValueSpec::Inharmonic => ir::TableValue::Inharmonic,
            TableValueSpec::ModAmount => ir::TableValue::ModAmount,
            TableValueSpec::ModTune => ir::TableValue::ModTune,
            TableValueSpec::Phase => ir::TableValue::Phase,
            TableValueSpec::PhaseRandom => ir::TableValue::PhaseRandom,
        }),
        ParamAddrSpec::ZoneMix { zone, row, side } => ir::ParamAddr::ZoneMix { zone, row, side },
        ParamAddrSpec::RouteIntensity { of } => {
            ir::ParamAddr::RouteIntensity { of: map_source(of) }
        }
        ParamAddrSpec::BusSend { send } => ir::ParamAddr::BusSend { send },
        ParamAddrSpec::SourceParam { param } => ir::ParamAddr::SourceParam(match param {
            SourceParamSpec::FormantShift => ir::SourceParam::FormantShift,
            SourceParamSpec::Overlap => ir::SourceParam::Overlap,
            SourceParamSpec::GrainSize => ir::SourceParam::GrainSize,
            SourceParamSpec::GrainSpeed => ir::SourceParam::GrainSpeed,
            SourceParamSpec::PlayDirection => ir::SourceParam::PlayDirection,
        }),
        ParamAddrSpec::StepModStepAmp { shaper, step } => {
            ir::ParamAddr::StepModStepAmp { shaper, step }
        }
        ParamAddrSpec::FlexStageLevel { envelope, stage } => {
            ir::ParamAddr::FlexStageLevel { envelope, stage }
        }
        ParamAddrSpec::FlexStageTime { envelope, stage } => {
            ir::ParamAddr::FlexStageTime { envelope, stage }
        }
        ParamAddrSpec::FlexStageSlope { envelope, stage } => {
            ir::ParamAddr::FlexStageSlope { envelope, stage }
        }
        ParamAddrSpec::LegacyAddIntensity { of } => {
            ir::ParamAddr::LegacyAddIntensity { of: map_source(of) }
        }
        ParamAddrSpec::SidechainLevel { bus } => ir::ParamAddr::SidechainLevel { bus },
    }
}

const fn unmap_param_addr(v: ir::ParamAddr) -> ParamAddrSpec {
    match v {
        ir::ParamAddr::AmpEnvelope => ParamAddrSpec::AmpEnvelope,
        ir::ParamAddr::Volume => ParamAddrSpec::Volume,
        ir::ParamAddr::Pitch => ParamAddrSpec::Pitch,
        ir::ParamAddr::Pan => ParamAddrSpec::Pan,
        ir::ParamAddr::SampleStart => ParamAddrSpec::SampleStart,
        ir::ParamAddr::LoopShift { length } => ParamAddrSpec::LoopShift { length },
        ir::ParamAddr::EnvelopeStage { envelope, stage } => ParamAddrSpec::EnvelopeStage {
            envelope,
            stage: unmap_env_stage(stage),
        },
        ir::ParamAddr::LfoParam { lfo, param } => ParamAddrSpec::LfoParam {
            lfo,
            param: match param {
                ir::LfoParam::Phase => LfoParamSpec::Phase,
                ir::LfoParam::Rate => LfoParamSpec::Rate,
                ir::LfoParam::Hz => LfoParamSpec::Hz,
                ir::LfoParam::Division => LfoParamSpec::Division,
                ir::LfoParam::PulseWidth => LfoParamSpec::PulseWidth,
            },
        },
        ir::ParamAddr::FilterCutoff { insert } => ParamAddrSpec::FilterCutoff { insert },
        ir::ParamAddr::FilterResonance { insert } => ParamAddrSpec::FilterResonance { insert },
        ir::ParamAddr::EqBandGain { insert, band } => ParamAddrSpec::EqBandGain { insert, band },
        ir::ParamAddr::EffectParam { insert, param } => ParamAddrSpec::EffectParam {
            insert,
            param: unmap_effect_param(param),
        },
        ir::ParamAddr::Wavetable(value) => ParamAddrSpec::Wavetable {
            value: match value {
                ir::TableValue::Position => TableValueSpec::Position,
                ir::TableValue::Warp(index) => TableValueSpec::Warp { index },
                ir::TableValue::Inharmonic => TableValueSpec::Inharmonic,
                ir::TableValue::ModAmount => TableValueSpec::ModAmount,
                ir::TableValue::ModTune => TableValueSpec::ModTune,
                ir::TableValue::Phase => TableValueSpec::Phase,
                ir::TableValue::PhaseRandom => TableValueSpec::PhaseRandom,
            },
        },
        ir::ParamAddr::ZoneMix { zone, row, side } => ParamAddrSpec::ZoneMix { zone, row, side },
        ir::ParamAddr::RouteIntensity { of } => ParamAddrSpec::RouteIntensity {
            of: unmap_source(of),
        },
        ir::ParamAddr::BusSend { send } => ParamAddrSpec::BusSend { send },
        ir::ParamAddr::SourceParam(param) => ParamAddrSpec::SourceParam {
            param: match param {
                ir::SourceParam::FormantShift => SourceParamSpec::FormantShift,
                ir::SourceParam::Overlap => SourceParamSpec::Overlap,
                ir::SourceParam::GrainSize => SourceParamSpec::GrainSize,
                ir::SourceParam::GrainSpeed => SourceParamSpec::GrainSpeed,
                ir::SourceParam::PlayDirection => SourceParamSpec::PlayDirection,
            },
        },
        ir::ParamAddr::StepModStepAmp { shaper, step } => {
            ParamAddrSpec::StepModStepAmp { shaper, step }
        }
        ir::ParamAddr::FlexStageLevel { envelope, stage } => {
            ParamAddrSpec::FlexStageLevel { envelope, stage }
        }
        ir::ParamAddr::FlexStageTime { envelope, stage } => {
            ParamAddrSpec::FlexStageTime { envelope, stage }
        }
        ir::ParamAddr::FlexStageSlope { envelope, stage } => {
            ParamAddrSpec::FlexStageSlope { envelope, stage }
        }
        ir::ParamAddr::LegacyAddIntensity { of } => ParamAddrSpec::LegacyAddIntensity {
            of: unmap_source(of),
        },
        ir::ParamAddr::SidechainLevel { bus } => ParamAddrSpec::SidechainLevel { bus },
    }
}

/// Complete route transfer law covering all 6 [`ir::RouteLaw`] variants.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(tag = "law", rename_all = "snake_case")]
pub enum RouteLawSpec {
    #[default]
    Linear,
    Unipolar,
    Gain {
        #[serde(flatten)]
        curve: CurveSpec,
    },
    Time {
        #[serde(flatten)]
        scale: TimeScaleSpec,
    },
    Range {
        bounds: [f32; 2],
    },
    Clamp {
        limit: f32,
    },
}

const fn map_route_law(v: RouteLawSpec) -> ir::RouteLaw {
    match v {
        RouteLawSpec::Linear => ir::RouteLaw::Linear,
        RouteLawSpec::Unipolar => ir::RouteLaw::Unipolar,
        RouteLawSpec::Gain { curve } => ir::RouteLaw::Gain(map_curve(curve)),
        RouteLawSpec::Time { scale } => ir::RouteLaw::Time(map_time_scale(scale)),
        RouteLawSpec::Range { bounds } => ir::RouteLaw::Range(bounds),
        RouteLawSpec::Clamp { limit } => ir::RouteLaw::Clamp(limit),
    }
}

const fn unmap_route_law(v: ir::RouteLaw) -> RouteLawSpec {
    match v {
        ir::RouteLaw::Linear => RouteLawSpec::Linear,
        ir::RouteLaw::Unipolar => RouteLawSpec::Unipolar,
        ir::RouteLaw::Gain(curve) => RouteLawSpec::Gain {
            curve: unmap_curve(curve),
        },
        ir::RouteLaw::Time(scale) => RouteLawSpec::Time {
            scale: unmap_time_scale(scale),
        },
        ir::RouteLaw::Range(bounds) => RouteLawSpec::Range { bounds },
        ir::RouteLaw::Clamp(limit) => RouteLawSpec::Clamp { limit },
    }
}

/// Lossless general modulation route ([`ir::ModRoute`]).
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct ModRouteSpec {
    pub source: SourceSpec,
    pub target: ParamAddrSpec,
    #[serde(default = "default_one_f32")]
    pub depth: f32,
    #[serde(default = "default_one_f32", skip_serializing_if = "is_one_f32")]
    pub span: f32,
    #[serde(default)]
    pub law: RouteLawSpec,
    #[serde(default, skip_serializing_if = "is_zero_f32")]
    pub smooth_ms: f32,
}

pub(crate) const fn map_mod_route(r: ModRouteSpec) -> ir::ModRoute {
    ir::ModRoute {
        source: map_source(r.source),
        target: map_param_addr(r.target),
        depth: r.depth,
        span: r.span,
        law: map_route_law(r.law),
        smooth_ms: r.smooth_ms,
    }
}

pub(crate) const fn unmap_mod_route(r: ir::ModRoute) -> ModRouteSpec {
    ModRouteSpec {
        source: unmap_source(r.source),
        target: unmap_param_addr(r.target),
        depth: r.depth,
        span: r.span,
        law: unmap_route_law(r.law),
        smooth_ms: r.smooth_ms,
    }
}

/// Backwards-compatible v1 shorthand modulation variants.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "target", rename_all = "snake_case")]
pub enum ModKindSpec {
    Volume {
        #[serde(flatten)]
        source: SourceSpec,
        #[serde(default = "default_one_f32")]
        intensity: f32,
        #[serde(flatten)]
        curve: CurveSpec,
        #[serde(default, skip_serializing_if = "is_zero_f32")]
        tau_ms: f32,
    },
    Pitch {
        #[serde(flatten)]
        source: SourceSpec,
        semitones: f32,
        #[serde(default = "default_one_f32")]
        depth: f32,
        #[serde(default, skip_serializing_if = "is_zero_f32")]
        tau_ms: f32,
    },
    Pan {
        #[serde(flatten)]
        source: SourceSpec,
        amount: f32,
    },
    SampleStart {
        #[serde(flatten)]
        source: SourceSpec,
        #[serde(default = "default_one_f32")]
        depth: f32,
    },
    Release {
        #[serde(flatten)]
        source: SourceSpec,
        #[serde(default = "default_one_f32")]
        intensity: f32,
        #[serde(flatten)]
        scale: TimeScaleSpec,
    },
}

/// Group modulation entry: supports both lossless v2 [`ModRouteSpec`] and v1 [`ModKindSpec`].
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum ModSpec {
    Route {
        #[serde(default)]
        name: String,
        #[serde(default, skip_serializing_if = "is_zero_u16")]
        slot: u16,
        #[serde(default, skip_serializing_if = "is_zero_u16")]
        route_target: u16,
        #[serde(default, skip_serializing_if = "is_false")]
        bypass: bool,
        route: ModRouteSpec,
    },
    Legacy {
        #[serde(default)]
        name: String,
        #[serde(default, skip_serializing_if = "is_false")]
        bypass: bool,
        #[serde(flatten)]
        kind: ModKindSpec,
    },
}

impl ModSpec {
    /// Returns the modulation route translated into [`ModRouteSpec`].
    #[must_use]
    pub fn as_route(&self) -> ModRouteSpec {
        match self {
            Self::Route { route, .. } => *route,
            Self::Legacy { kind, .. } => unmap_mod_route(map_legacy_mod_kind(kind)),
        }
    }
}

fn map_legacy_mod_kind(kind: &ModKindSpec) -> ir::ModRoute {
    match *kind {
        ModKindSpec::Volume {
            source,
            intensity,
            curve,
            tau_ms,
        } => ir::ModRoute::new(map_source(source), ir::ParamAddr::Volume, intensity)
            .law(ir::RouteLaw::Gain(map_curve(curve)))
            .smooth(tau_ms),
        ModKindSpec::Pitch {
            source,
            semitones,
            depth,
            tau_ms,
        } => ir::ModRoute::new(map_source(source), ir::ParamAddr::Pitch, depth)
            .span(semitones)
            .smooth(tau_ms),
        ModKindSpec::Pan { source, amount } => {
            ir::ModRoute::new(map_source(source), ir::ParamAddr::Pan, amount)
        }
        ModKindSpec::SampleStart { source, depth } => {
            ir::ModRoute::new(map_source(source), ir::ParamAddr::SampleStart, depth)
        }
        ModKindSpec::Release {
            source,
            intensity,
            scale,
        } => ir::ModRoute::new(
            map_source(source),
            ir::ParamAddr::EnvelopeStage {
                envelope: None,
                stage: ir::EnvStage::Release,
            },
            intensity,
        )
        .law(ir::RouteLaw::Time(map_time_scale(scale))),
    }
}

pub(crate) fn map_mod(spec: &ModSpec, fallback_slot: usize) -> ir::Mod {
    match spec {
        ModSpec::Route {
            name,
            slot,
            route_target,
            bypass,
            route,
        } => ir::Mod {
            name: name.clone(),
            slot: *slot,
            target: *route_target,
            bypass: *bypass,
            route: map_mod_route(*route),
        },
        ModSpec::Legacy { name, bypass, kind } => ir::Mod {
            name: name.clone(),
            slot: u16::try_from(fallback_slot).unwrap_or(u16::MAX),
            target: 0,
            bypass: *bypass,
            route: map_legacy_mod_kind(kind),
        },
    }
}

pub(crate) fn unmap_mod(m: &ir::Mod) -> ModSpec {
    ModSpec::Route {
        name: m.name.clone(),
        slot: m.slot,
        route_target: m.target,
        bypass: m.bypass,
        route: unmap_mod_route(m.route),
    }
}

/// Segment interpolation law for an inline MSEG LFO curve ([`ir::MsegMode`]).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MsegModeSpec {
    Linear,
    #[default]
    Smooth,
    #[serde(alias = "scurve")]
    SCurve,
    Hold,
    Step,
}

/// One control point inside an inline MSEG LFO curve ([`ir::MsegKnot`]).
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct MsegKnotSpec {
    pub x: f32,
    pub y: f32,
    #[serde(default, skip_serializing_if = "is_zero_f32")]
    pub tension: f32,
    #[serde(default)]
    pub mode: MsegModeSpec,
}

impl Default for MsegKnotSpec {
    fn default() -> Self {
        Self {
            x: 0.0,
            y: 0.0,
            tension: 0.0,
            mode: MsegModeSpec::Linear,
        }
    }
}

/// Inline, `Copy` lossless TOML representation of [`ir::MsegCurve`].
///
/// Serializes as a compact variable-length array of only the active `len` knots
/// while remaining `Copy` so [`LfoSpec`] and [`OscWaveSpec`] keep zero-alloc copies.
#[derive(Clone, Copy, Debug)]
pub struct MsegCurveSpec {
    pub len: u8,
    pub knots: [MsegKnotSpec; ir::MAX_MSEG_KNOTS],
}

impl MsegCurveSpec {
    #[must_use]
    pub fn as_slice(&self) -> &[MsegKnotSpec] {
        let count = usize::from(self.len).min(ir::MAX_MSEG_KNOTS);
        self.knots.get(..count).unwrap_or(&[])
    }
}

impl PartialEq for MsegCurveSpec {
    fn eq(&self, other: &Self) -> bool {
        self.as_slice() == other.as_slice()
    }
}

impl Serialize for MsegCurveSpec {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        self.as_slice().serialize(serializer)
    }
}

impl<'de> Deserialize<'de> for MsegCurveSpec {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let items = Vec::<MsegKnotSpec>::deserialize(deserializer)?;
        if !(2..=ir::MAX_MSEG_KNOTS).contains(&items.len()) {
            return Err(serde::de::Error::custom(format!(
                "MSEG curve must contain 2..={} knots (got {})",
                ir::MAX_MSEG_KNOTS,
                items.len()
            )));
        }
        let mut knots = [MsegKnotSpec::default(); ir::MAX_MSEG_KNOTS];
        for (dst, src) in knots.iter_mut().zip(items.iter().copied()) {
            *dst = src;
        }
        Ok(Self {
            len: items.len() as u8,
            knots,
        })
    }
}

pub(crate) const fn map_mseg_mode(m: MsegModeSpec) -> ir::MsegMode {
    match m {
        MsegModeSpec::Linear => ir::MsegMode::Linear,
        MsegModeSpec::Smooth => ir::MsegMode::Smooth,
        MsegModeSpec::SCurve => ir::MsegMode::SCurve,
        MsegModeSpec::Hold => ir::MsegMode::Hold,
        MsegModeSpec::Step => ir::MsegMode::Step,
    }
}

pub(crate) const fn unmap_mseg_mode(m: ir::MsegMode) -> MsegModeSpec {
    match m {
        ir::MsegMode::Linear => MsegModeSpec::Linear,
        ir::MsegMode::Smooth => MsegModeSpec::Smooth,
        ir::MsegMode::SCurve => MsegModeSpec::SCurve,
        ir::MsegMode::Hold => MsegModeSpec::Hold,
        ir::MsegMode::Step => MsegModeSpec::Step,
    }
}

pub(crate) fn map_mseg_curve(c: MsegCurveSpec) -> ir::MsegCurve {
    let mut knots = [ir::MsegKnot::default(); ir::MAX_MSEG_KNOTS];
    let len = usize::from(c.len).min(ir::MAX_MSEG_KNOTS);
    for (dst, src) in knots.iter_mut().zip(c.knots.iter().take(len)) {
        *dst = ir::MsegKnot::new(src.x, src.y, src.tension, map_mseg_mode(src.mode));
    }
    ir::MsegCurve {
        len: len as u8,
        knots,
    }
}

pub(crate) fn unmap_mseg_curve(c: ir::MsegCurve) -> MsegCurveSpec {
    let mut knots = [MsegKnotSpec::default(); ir::MAX_MSEG_KNOTS];
    let len = usize::from(c.len).min(ir::MAX_MSEG_KNOTS);
    for (dst, src) in knots.iter_mut().zip(c.knots.iter().take(len)) {
        *dst = MsegKnotSpec {
            x: src.x,
            y: src.y,
            tension: src.tension,
            mode: unmap_mseg_mode(src.mode),
        };
    }
    MsegCurveSpec {
        len: len as u8,
        knots,
    }
}

/// Clock reset/one-shot mode for [`LfoSpec`] ([`ir::Clock`]).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ClockSpec {
    #[default]
    Voice,
    Free,
    VoiceOneShot,
    FreeOneShot,
}

/// Per-voice or free-running LFO ([`ir::Lfo`]).
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct LfoSpec {
    pub wave: OscWaveSpec,
    pub rate: RateSpec,
    #[serde(default, skip_serializing_if = "is_zero_f32")]
    pub phase: f32,
    #[serde(default, skip_serializing_if = "is_zero_f32")]
    pub fade_ms: f32,
    #[serde(default)]
    pub clock: ClockSpec,
}

pub(crate) fn map_lfo(l: LfoSpec) -> ir::Lfo {
    ir::Lfo {
        wave: map_wave(l.wave),
        rate: map_rate(l.rate),
        phase: l.phase,
        fade_ms: l.fade_ms,
        clock: match l.clock {
            ClockSpec::Voice => ir::Clock::Voice,
            ClockSpec::Free => ir::Clock::Free,
            ClockSpec::VoiceOneShot => ir::Clock::VoiceOneShot,
            ClockSpec::FreeOneShot => ir::Clock::FreeOneShot,
        },
    }
}

pub(crate) fn unmap_lfo(l: ir::Lfo) -> LfoSpec {
    LfoSpec {
        wave: unmap_wave(l.wave),
        rate: unmap_rate(l.rate),
        phase: l.phase,
        fade_ms: l.fade_ms,
        clock: match l.clock {
            ir::Clock::Voice => ClockSpec::Voice,
            ir::Clock::Free => ClockSpec::Free,
            ir::Clock::VoiceOneShot => ClockSpec::VoiceOneShot,
            ir::Clock::FreeOneShot => ClockSpec::FreeOneShot,
        },
    }
}

/// Single breakpoint inside a multi-stage envelope ([`ir::Breakpoint`]).
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct BreakpointSpec {
    pub ms: f32,
    pub level: f32,
    #[serde(default, skip_serializing_if = "is_zero_f32")]
    pub curve: f32,
}

/// Multi-stage / MSEG breakpoint envelope ([`ir::Breakpoints`]).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct BreakpointsSpec {
    #[serde(default, skip_serializing_if = "is_zero_f32")]
    pub start: f32,
    #[serde(default)]
    pub points: Vec<BreakpointSpec>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sustain: Option<usize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub loop_from: Option<usize>,
    #[serde(default, skip_serializing_if = "is_false")]
    pub stages: bool,
}

pub(crate) fn map_breakpoints(b: &BreakpointsSpec) -> ir::Breakpoints {
    ir::Breakpoints {
        start: b.start,
        points: b
            .points
            .iter()
            .map(|p| ir::Breakpoint {
                ms: p.ms,
                level: p.level,
                curve: p.curve,
            })
            .collect(),
        sustain: b.sustain,
        loop_from: b.loop_from,
        stages: b.stages,
    }
}

pub(crate) fn unmap_breakpoints(b: &ir::Breakpoints) -> BreakpointsSpec {
    BreakpointsSpec {
        start: b.start,
        points: b
            .points
            .iter()
            .map(|p| BreakpointSpec {
                ms: p.ms,
                level: p.level,
                curve: p.curve,
            })
            .collect(),
        sustain: b.sustain,
        loop_from: b.loop_from,
        stages: b.stages,
    }
}

/// Modulation transfer table / shaper ([`ir::Transfer`]).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct TransferSpec {
    #[serde(default)]
    pub source: SourceSpec,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub table: Vec<f32>,
    #[serde(default, skip_serializing_if = "is_zero_f32")]
    pub smooth_s: f32,
    #[serde(default, skip_serializing_if = "is_false")]
    pub stepped: bool,
}

pub(crate) fn map_transfer(t: &TransferSpec) -> ir::Transfer {
    ir::Transfer {
        source: map_source(t.source),
        table: t.table.clone(),
        smooth_s: t.smooth_s,
        stepped: t.stepped,
    }
}

pub(crate) fn unmap_transfer(t: &ir::Transfer) -> TransferSpec {
    TransferSpec {
        source: unmap_source(t.source),
        table: t.table.clone(),
        smooth_s: t.smooth_s,
        stepped: t.stepped,
    }
}

/// Live multiplier factor inside a [`TermSpec`] ([`ir::Factor`]).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct FactorSpec {
    pub input: TransferSpec,
    pub depth: f32,
}

/// Weighted term inside a [`BlendSpec`] ([`ir::Term`]).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct TermSpec {
    pub input: TransferSpec,
    pub amount: f32,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub factors: Vec<FactorSpec>,
}

/// Sum of live modulation sources ([`ir::Blend`]).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct BlendSpec {
    #[serde(default, skip_serializing_if = "is_zero_f32")]
    pub base: f32,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub terms: Vec<TermSpec>,
}

pub(crate) fn map_blend(b: &BlendSpec) -> ir::Blend {
    ir::Blend {
        base: b.base,
        terms: b
            .terms
            .iter()
            .map(|t| ir::Term {
                input: map_transfer(&t.input),
                amount: t.amount,
                factors: t
                    .factors
                    .iter()
                    .map(|f| ir::Factor {
                        input: map_transfer(&f.input),
                        depth: f.depth,
                    })
                    .collect(),
            })
            .collect(),
    }
}

pub(crate) fn unmap_blend(b: &ir::Blend) -> BlendSpec {
    BlendSpec {
        base: b.base,
        terms: b
            .terms
            .iter()
            .map(|t| TermSpec {
                input: unmap_transfer(&t.input),
                amount: t.amount,
                factors: t
                    .factors
                    .iter()
                    .map(|f| FactorSpec {
                        input: unmap_transfer(&f.input),
                        depth: f.depth,
                    })
                    .collect(),
            })
            .collect(),
    }
}

/// Audio-rate envelope follower ([`ir::EnvelopeFollower`]).
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct EnvelopeFollowerSpec {
    pub attack_ms: f32,
    pub release_ms: f32,
    #[serde(default, skip_serializing_if = "is_zero_f32")]
    pub adaption_ms: f32,
    #[serde(default, skip_serializing_if = "is_zero_f32")]
    pub gain_db: f32,
}

pub(crate) const fn map_follower(f: EnvelopeFollowerSpec) -> ir::EnvelopeFollower {
    ir::EnvelopeFollower {
        attack_ms: f.attack_ms,
        release_ms: f.release_ms,
        adaption_ms: f.adaption_ms,
        gain_db: f.gain_db,
    }
}

pub(crate) const fn unmap_follower(f: ir::EnvelopeFollower) -> EnvelopeFollowerSpec {
    EnvelopeFollowerSpec {
        attack_ms: f.attack_ms,
        release_ms: f.release_ms,
        adaption_ms: f.adaption_ms,
        gain_db: f.gain_db,
    }
}

/// Saved script-addressable modulator route directory ([`ir::Routes`]).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct RoutesSpec {
    pub slot: u16,
    #[serde(default)]
    pub name: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub names: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub depths: Vec<f32>,
}

/// Per-zone sample-position envelope breakpoint ([`ir::ZonePoint`]).
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct ZonePointSpec {
    pub frame: i32,
    pub value: f32,
    #[serde(default, skip_serializing_if = "is_zero_f32")]
    pub curve: f32,
}

/// Per-zone sample-position modulation envelope ([`ir::ZoneEnvelope`]).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ZoneEnvelopeSpec {
    pub slot: u8,
    #[serde(default)]
    pub points: Vec<ZonePointSpec>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub loop_range: Option<[i32; 2]>,
    #[serde(default, skip_serializing_if = "is_false")]
    pub speed_lock: bool,
}
