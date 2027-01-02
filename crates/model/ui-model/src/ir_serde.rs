//! Lossless `serde` adapters for [`kontra_ir`] address types embedded in
//! [`crate::ParamBinding`], plus JSON-friendly map serialization for
//! [`crate::Interface::image_fits`].

use std::collections::HashMap;

use kontra_ir as ir;
use serde::{Deserialize, Deserializer, Serialize, Serializer};

use crate::{AssetRef, ImageFit};

#[derive(Serialize, Deserialize)]
enum ScopeRepr {
    Voice,
    Group(u16),
    Bus(u16),
    Instrument,
}

#[derive(Serialize, Deserialize)]
enum EnvStageRepr {
    Attack,
    Hold,
    Decay,
    Sustain,
    Release,
    Decay1,
    Break,
    Decay2,
}

#[derive(Serialize, Deserialize)]
enum SourceParamRepr {
    FormantShift,
    Overlap,
    GrainSize,
    GrainSpeed,
    PlayDirection,
}

#[derive(Serialize, Deserialize)]
enum LfoParamRepr {
    Phase,
    Rate,
    Hz,
    Division,
    PulseWidth,
}

#[derive(Serialize, Deserialize)]
enum TableValueRepr {
    Position,
    Warp(u8),
    Inharmonic,
    ModAmount,
    ModTune,
    Phase,
    PhaseRandom,
}

#[derive(Serialize, Deserialize)]
enum NoteExprRepr {
    Pressure,
    Brightness,
    Vibrato,
    Expression,
    Tune,
    Gain,
    Pan,
}

#[derive(Serialize, Deserialize)]
enum SourceRepr {
    Velocity,
    ReleaseVelocity,
    Controller(u8),
    ControllerFrom { cc: u8, start: u8 },
    PitchBend,
    Pressure,
    PolyPressure,
    ChannelPressure,
    NoteExpr(NoteExprRepr),
    PerNoteCc { registered: bool, index: u8 },
    Key,
    Envelope(u8),
    Shaped(u8),
    Lfo(u8),
    Blend(u8),
    Constant,
    Script(u16),
    ScriptBipolar(u16),
    Macro(u16),
    HeldTime { span_ms: u32 },
    Random { bipolar: bool },
    ZoneEnvelope(u8),
    EnvelopeFollower(u8),
    VoiceStep { steps: u8, legato: bool },
}

#[derive(Serialize, Deserialize)]
enum EffectParamRepr {
    Coded(u16),
    ModBeats,
    SecondaryCutoffOctaves,
    EqPassHpOctaves,
    EqPassLpOctaves,
}

#[derive(Serialize, Deserialize)]
enum ParamAddrRepr {
    AmpEnvelope,
    Volume,
    Pitch,
    Pan,
    SampleStart,
    LoopShift {
        length: bool,
    },
    EnvelopeStage {
        envelope: Option<u8>,
        stage: EnvStageRepr,
    },
    LfoParam {
        lfo: u8,
        param: LfoParamRepr,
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
        param: EffectParamRepr,
    },
    Wavetable(TableValueRepr),
    ZoneMix {
        zone: u16,
        row: u8,
        side: u8,
    },
    RouteIntensity {
        of: SourceRepr,
    },
    BusSend {
        send: u8,
    },
    SourceParam(SourceParamRepr),
    StepModStepAmp {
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
        of: SourceRepr,
    },
    SidechainLevel {
        bus: Option<u8>,
    },
}

impl From<ir::EnvStage> for EnvStageRepr {
    fn from(v: ir::EnvStage) -> Self {
        match v {
            ir::EnvStage::Attack => Self::Attack,
            ir::EnvStage::Hold => Self::Hold,
            ir::EnvStage::Decay => Self::Decay,
            ir::EnvStage::Sustain => Self::Sustain,
            ir::EnvStage::Release => Self::Release,
            ir::EnvStage::Decay1 => Self::Decay1,
            ir::EnvStage::Break => Self::Break,
            ir::EnvStage::Decay2 => Self::Decay2,
        }
    }
}

impl From<EnvStageRepr> for ir::EnvStage {
    fn from(v: EnvStageRepr) -> Self {
        match v {
            EnvStageRepr::Attack => Self::Attack,
            EnvStageRepr::Hold => Self::Hold,
            EnvStageRepr::Decay => Self::Decay,
            EnvStageRepr::Sustain => Self::Sustain,
            EnvStageRepr::Release => Self::Release,
            EnvStageRepr::Decay1 => Self::Decay1,
            EnvStageRepr::Break => Self::Break,
            EnvStageRepr::Decay2 => Self::Decay2,
        }
    }
}

impl From<ir::SourceParam> for SourceParamRepr {
    fn from(v: ir::SourceParam) -> Self {
        match v {
            ir::SourceParam::FormantShift => Self::FormantShift,
            ir::SourceParam::Overlap => Self::Overlap,
            ir::SourceParam::GrainSize => Self::GrainSize,
            ir::SourceParam::GrainSpeed => Self::GrainSpeed,
            ir::SourceParam::PlayDirection => Self::PlayDirection,
        }
    }
}

impl From<SourceParamRepr> for ir::SourceParam {
    fn from(v: SourceParamRepr) -> Self {
        match v {
            SourceParamRepr::FormantShift => Self::FormantShift,
            SourceParamRepr::Overlap => Self::Overlap,
            SourceParamRepr::GrainSize => Self::GrainSize,
            SourceParamRepr::GrainSpeed => Self::GrainSpeed,
            SourceParamRepr::PlayDirection => Self::PlayDirection,
        }
    }
}

impl From<ir::LfoParam> for LfoParamRepr {
    fn from(v: ir::LfoParam) -> Self {
        match v {
            ir::LfoParam::Phase => Self::Phase,
            ir::LfoParam::Rate => Self::Rate,
            ir::LfoParam::Hz => Self::Hz,
            ir::LfoParam::Division => Self::Division,
            ir::LfoParam::PulseWidth => Self::PulseWidth,
        }
    }
}

impl From<LfoParamRepr> for ir::LfoParam {
    fn from(v: LfoParamRepr) -> Self {
        match v {
            LfoParamRepr::Phase => Self::Phase,
            LfoParamRepr::Rate => Self::Rate,
            LfoParamRepr::Hz => Self::Hz,
            LfoParamRepr::Division => Self::Division,
            LfoParamRepr::PulseWidth => Self::PulseWidth,
        }
    }
}

impl From<ir::TableValue> for TableValueRepr {
    fn from(v: ir::TableValue) -> Self {
        match v {
            ir::TableValue::Position => Self::Position,
            ir::TableValue::Warp(n) => Self::Warp(n),
            ir::TableValue::Inharmonic => Self::Inharmonic,
            ir::TableValue::ModAmount => Self::ModAmount,
            ir::TableValue::ModTune => Self::ModTune,
            ir::TableValue::Phase => Self::Phase,
            ir::TableValue::PhaseRandom => Self::PhaseRandom,
        }
    }
}

impl From<TableValueRepr> for ir::TableValue {
    fn from(v: TableValueRepr) -> Self {
        match v {
            TableValueRepr::Position => Self::Position,
            TableValueRepr::Warp(n) => Self::Warp(n),
            TableValueRepr::Inharmonic => Self::Inharmonic,
            TableValueRepr::ModAmount => Self::ModAmount,
            TableValueRepr::ModTune => Self::ModTune,
            TableValueRepr::Phase => Self::Phase,
            TableValueRepr::PhaseRandom => Self::PhaseRandom,
        }
    }
}

impl From<ir::NoteExpr> for NoteExprRepr {
    fn from(v: ir::NoteExpr) -> Self {
        match v {
            ir::NoteExpr::Pressure => Self::Pressure,
            ir::NoteExpr::Brightness => Self::Brightness,
            ir::NoteExpr::Vibrato => Self::Vibrato,
            ir::NoteExpr::Expression => Self::Expression,
            ir::NoteExpr::Tune => Self::Tune,
            ir::NoteExpr::Gain => Self::Gain,
            ir::NoteExpr::Pan => Self::Pan,
        }
    }
}

impl From<NoteExprRepr> for ir::NoteExpr {
    fn from(v: NoteExprRepr) -> Self {
        match v {
            NoteExprRepr::Pressure => Self::Pressure,
            NoteExprRepr::Brightness => Self::Brightness,
            NoteExprRepr::Vibrato => Self::Vibrato,
            NoteExprRepr::Expression => Self::Expression,
            NoteExprRepr::Tune => Self::Tune,
            NoteExprRepr::Gain => Self::Gain,
            NoteExprRepr::Pan => Self::Pan,
        }
    }
}

impl From<ir::Source> for SourceRepr {
    fn from(v: ir::Source) -> Self {
        match v {
            ir::Source::Velocity => Self::Velocity,
            ir::Source::ReleaseVelocity => Self::ReleaseVelocity,
            ir::Source::Controller(c) => Self::Controller(c),
            ir::Source::ControllerFrom { cc, start } => Self::ControllerFrom { cc, start },
            ir::Source::PitchBend => Self::PitchBend,
            ir::Source::Pressure => Self::Pressure,
            ir::Source::PolyPressure => Self::PolyPressure,
            ir::Source::ChannelPressure => Self::ChannelPressure,
            ir::Source::NoteExpr(e) => Self::NoteExpr(e.into()),
            ir::Source::PerNoteCc { registered, index } => Self::PerNoteCc { registered, index },
            ir::Source::Key => Self::Key,
            ir::Source::Envelope(n) => Self::Envelope(n),
            ir::Source::Shaped(n) => Self::Shaped(n),
            ir::Source::Lfo(n) => Self::Lfo(n),
            ir::Source::Blend(n) => Self::Blend(n),
            ir::Source::Constant => Self::Constant,
            ir::Source::Script(n) => Self::Script(n),
            ir::Source::ScriptBipolar(n) => Self::ScriptBipolar(n),
            ir::Source::Macro(n) => Self::Macro(n),
            ir::Source::HeldTime { span_ms } => Self::HeldTime { span_ms },
            ir::Source::Random { bipolar } => Self::Random { bipolar },
            ir::Source::ZoneEnvelope(n) => Self::ZoneEnvelope(n),
            ir::Source::EnvelopeFollower(n) => Self::EnvelopeFollower(n),
            ir::Source::VoiceStep { steps, legato } => Self::VoiceStep { steps, legato },
        }
    }
}

impl From<SourceRepr> for ir::Source {
    fn from(v: SourceRepr) -> Self {
        match v {
            SourceRepr::Velocity => Self::Velocity,
            SourceRepr::ReleaseVelocity => Self::ReleaseVelocity,
            SourceRepr::Controller(c) => Self::Controller(c),
            SourceRepr::ControllerFrom { cc, start } => Self::ControllerFrom { cc, start },
            SourceRepr::PitchBend => Self::PitchBend,
            SourceRepr::Pressure => Self::Pressure,
            SourceRepr::PolyPressure => Self::PolyPressure,
            SourceRepr::ChannelPressure => Self::ChannelPressure,
            SourceRepr::NoteExpr(e) => Self::NoteExpr(e.into()),
            SourceRepr::PerNoteCc { registered, index } => Self::PerNoteCc { registered, index },
            SourceRepr::Key => Self::Key,
            SourceRepr::Envelope(n) => Self::Envelope(n),
            SourceRepr::Shaped(n) => Self::Shaped(n),
            SourceRepr::Lfo(n) => Self::Lfo(n),
            SourceRepr::Blend(n) => Self::Blend(n),
            SourceRepr::Constant => Self::Constant,
            SourceRepr::Script(n) => Self::Script(n),
            SourceRepr::ScriptBipolar(n) => Self::ScriptBipolar(n),
            SourceRepr::Macro(n) => Self::Macro(n),
            SourceRepr::HeldTime { span_ms } => Self::HeldTime { span_ms },
            SourceRepr::Random { bipolar } => Self::Random { bipolar },
            SourceRepr::ZoneEnvelope(n) => Self::ZoneEnvelope(n),
            SourceRepr::EnvelopeFollower(n) => Self::EnvelopeFollower(n),
            SourceRepr::VoiceStep { steps, legato } => Self::VoiceStep { steps, legato },
        }
    }
}

impl TryFrom<ir::EffectParam> for EffectParamRepr {
    type Error = &'static str;

    fn try_from(v: ir::EffectParam) -> Result<Self, Self::Error> {
        if let Some(code) = v.code() {
            return Ok(Self::Coded(code));
        }
        match v {
            ir::EffectParam::ModBeats => Ok(Self::ModBeats),
            ir::EffectParam::SecondaryCutoffOctaves => Ok(Self::SecondaryCutoffOctaves),
            ir::EffectParam::EqPassHpOctaves => Ok(Self::EqPassHpOctaves),
            ir::EffectParam::EqPassLpOctaves => Ok(Self::EqPassLpOctaves),
            _ => Err("unencodable EffectParam"),
        }
    }
}

impl TryFrom<EffectParamRepr> for ir::EffectParam {
    type Error = &'static str;

    fn try_from(v: EffectParamRepr) -> Result<Self, Self::Error> {
        match v {
            EffectParamRepr::Coded(code) => Self::from_code(code).ok_or("unknown EffectParam code"),
            EffectParamRepr::ModBeats => Ok(Self::ModBeats),
            EffectParamRepr::SecondaryCutoffOctaves => Ok(Self::SecondaryCutoffOctaves),
            EffectParamRepr::EqPassHpOctaves => Ok(Self::EqPassHpOctaves),
            EffectParamRepr::EqPassLpOctaves => Ok(Self::EqPassLpOctaves),
        }
    }
}

pub(crate) mod scope {
    use super::*;

    pub(crate) fn serialize<S: Serializer>(v: &ir::Scope, s: S) -> Result<S::Ok, S::Error> {
        let repr = match *v {
            ir::Scope::Voice => ScopeRepr::Voice,
            ir::Scope::Group(g) => ScopeRepr::Group(g),
            ir::Scope::Bus(b) => ScopeRepr::Bus(b),
            ir::Scope::Instrument => ScopeRepr::Instrument,
        };
        repr.serialize(s)
    }

    pub(crate) fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<ir::Scope, D::Error> {
        let repr = ScopeRepr::deserialize(d)?;
        Ok(match repr {
            ScopeRepr::Voice => ir::Scope::Voice,
            ScopeRepr::Group(g) => ir::Scope::Group(g),
            ScopeRepr::Bus(b) => ir::Scope::Bus(b),
            ScopeRepr::Instrument => ir::Scope::Instrument,
        })
    }
}

pub(crate) mod param_addr {
    use super::*;

    pub(crate) fn serialize<S: Serializer>(v: &ir::ParamAddr, s: S) -> Result<S::Ok, S::Error> {
        let repr = match *v {
            ir::ParamAddr::AmpEnvelope => ParamAddrRepr::AmpEnvelope,
            ir::ParamAddr::Volume => ParamAddrRepr::Volume,
            ir::ParamAddr::Pitch => ParamAddrRepr::Pitch,
            ir::ParamAddr::Pan => ParamAddrRepr::Pan,
            ir::ParamAddr::SampleStart => ParamAddrRepr::SampleStart,
            ir::ParamAddr::LoopShift { length } => ParamAddrRepr::LoopShift { length },
            ir::ParamAddr::EnvelopeStage { envelope, stage } => ParamAddrRepr::EnvelopeStage {
                envelope,
                stage: stage.into(),
            },
            ir::ParamAddr::LfoParam { lfo, param } => ParamAddrRepr::LfoParam {
                lfo,
                param: param.into(),
            },
            ir::ParamAddr::FilterCutoff { insert } => ParamAddrRepr::FilterCutoff { insert },
            ir::ParamAddr::FilterResonance { insert } => ParamAddrRepr::FilterResonance { insert },
            ir::ParamAddr::EqBandGain { insert, band } => {
                ParamAddrRepr::EqBandGain { insert, band }
            }
            ir::ParamAddr::EffectParam { insert, param } => ParamAddrRepr::EffectParam {
                insert,
                param: EffectParamRepr::try_from(param).map_err(serde::ser::Error::custom)?,
            },
            ir::ParamAddr::Wavetable(tv) => ParamAddrRepr::Wavetable(tv.into()),
            ir::ParamAddr::ZoneMix { zone, row, side } => {
                ParamAddrRepr::ZoneMix { zone, row, side }
            }
            ir::ParamAddr::RouteIntensity { of } => ParamAddrRepr::RouteIntensity { of: of.into() },
            ir::ParamAddr::BusSend { send } => ParamAddrRepr::BusSend { send },
            ir::ParamAddr::SourceParam(sp) => ParamAddrRepr::SourceParam(sp.into()),
            ir::ParamAddr::StepModStepAmp { shaper, step } => {
                ParamAddrRepr::StepModStepAmp { shaper, step }
            }
            ir::ParamAddr::FlexStageLevel { envelope, stage } => {
                ParamAddrRepr::FlexStageLevel { envelope, stage }
            }
            ir::ParamAddr::FlexStageTime { envelope, stage } => {
                ParamAddrRepr::FlexStageTime { envelope, stage }
            }
            ir::ParamAddr::FlexStageSlope { envelope, stage } => {
                ParamAddrRepr::FlexStageSlope { envelope, stage }
            }
            ir::ParamAddr::LegacyAddIntensity { of } => {
                ParamAddrRepr::LegacyAddIntensity { of: of.into() }
            }
            ir::ParamAddr::SidechainLevel { bus } => ParamAddrRepr::SidechainLevel { bus },
        };
        repr.serialize(s)
    }

    pub(crate) fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<ir::ParamAddr, D::Error> {
        let repr = ParamAddrRepr::deserialize(d)?;
        Ok(match repr {
            ParamAddrRepr::AmpEnvelope => ir::ParamAddr::AmpEnvelope,
            ParamAddrRepr::Volume => ir::ParamAddr::Volume,
            ParamAddrRepr::Pitch => ir::ParamAddr::Pitch,
            ParamAddrRepr::Pan => ir::ParamAddr::Pan,
            ParamAddrRepr::SampleStart => ir::ParamAddr::SampleStart,
            ParamAddrRepr::LoopShift { length } => ir::ParamAddr::LoopShift { length },
            ParamAddrRepr::EnvelopeStage { envelope, stage } => ir::ParamAddr::EnvelopeStage {
                envelope,
                stage: stage.into(),
            },
            ParamAddrRepr::LfoParam { lfo, param } => ir::ParamAddr::LfoParam {
                lfo,
                param: param.into(),
            },
            ParamAddrRepr::FilterCutoff { insert } => ir::ParamAddr::FilterCutoff { insert },
            ParamAddrRepr::FilterResonance { insert } => ir::ParamAddr::FilterResonance { insert },
            ParamAddrRepr::EqBandGain { insert, band } => {
                ir::ParamAddr::EqBandGain { insert, band }
            }
            ParamAddrRepr::EffectParam { insert, param } => ir::ParamAddr::EffectParam {
                insert,
                param: ir::EffectParam::try_from(param).map_err(serde::de::Error::custom)?,
            },
            ParamAddrRepr::Wavetable(tv) => ir::ParamAddr::Wavetable(tv.into()),
            ParamAddrRepr::ZoneMix { zone, row, side } => {
                ir::ParamAddr::ZoneMix { zone, row, side }
            }
            ParamAddrRepr::RouteIntensity { of } => ir::ParamAddr::RouteIntensity { of: of.into() },
            ParamAddrRepr::BusSend { send } => ir::ParamAddr::BusSend { send },
            ParamAddrRepr::SourceParam(sp) => ir::ParamAddr::SourceParam(sp.into()),
            ParamAddrRepr::StepModStepAmp { shaper, step } => {
                ir::ParamAddr::StepModStepAmp { shaper, step }
            }
            ParamAddrRepr::FlexStageLevel { envelope, stage } => {
                ir::ParamAddr::FlexStageLevel { envelope, stage }
            }
            ParamAddrRepr::FlexStageTime { envelope, stage } => {
                ir::ParamAddr::FlexStageTime { envelope, stage }
            }
            ParamAddrRepr::FlexStageSlope { envelope, stage } => {
                ir::ParamAddr::FlexStageSlope { envelope, stage }
            }
            ParamAddrRepr::LegacyAddIntensity { of } => {
                ir::ParamAddr::LegacyAddIntensity { of: of.into() }
            }
            ParamAddrRepr::SidechainLevel { bus } => ir::ParamAddr::SidechainLevel { bus },
        })
    }
}

pub(crate) mod image_fits {
    use super::*;

    pub(crate) fn serialize<S: Serializer>(
        map: &HashMap<AssetRef, ImageFit>,
        s: S,
    ) -> Result<S::Ok, S::Error> {
        let mut entries: Vec<(usize, ImageFit)> = map.iter().map(|(k, v)| (k.0, *v)).collect();
        entries.sort_by_key(|(k, _)| *k);
        entries.serialize(s)
    }

    pub(crate) fn deserialize<'de, D: Deserializer<'de>>(
        d: D,
    ) -> Result<HashMap<AssetRef, ImageFit>, D::Error> {
        let entries: Vec<(usize, ImageFit)> = Vec::deserialize(d)?;
        Ok(entries.into_iter().map(|(k, v)| (AssetRef(k), v)).collect())
    }
}
