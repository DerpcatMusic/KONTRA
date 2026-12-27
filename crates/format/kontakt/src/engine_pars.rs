//! KSP's `$ENGINE_PAR_*` names as one table: what each drives in the
//! engine, through which law, and the text `get_engine_par_disp` answers.
//!
//! A known name on a target the instrument lacks reads 0, shows "" and
//! drops the set, and the script runs on (Kontakt 8.13.1's getter miss path).

use kontra_ir as ir;

use crate::readouts::readouts;
use crate::script_knobs::script_knobs;

macro_rules! ep_list {
    ($($name:ident),* $(,)?) => {
        [$(concat!("$ENGINE_PAR_", stringify!($name))),*]
    };
}

macro_rules! owners {
    ($($par:ident => $fx:ident),* $(,)?) => {
        &[$((concat!("$ENGINE_PAR_", stringify!($par)), concat!("$EFFECT_TYPE_", stringify!($fx)))),*]
    };
}

macro_rules! accepts {
    ($($par:ident => ($lo:expr, $hi:expr)),* $(,)?) => {
        &[$((concat!("$ENGINE_PAR_", stringify!($par)), $lo, $hi)),*]
    };
}

/// Every `$ENGINE_PAR_*` name KONTRA carries.
pub fn engine_pars() -> Vec<ir::ScriptPar> {
    let mut texts = readouts();
    let mut readout = |name: &str| {
        let at = texts.iter().position(|(n, _)| *n == name)?;
        Some(texts.swap_remove(at).1)
    };
    let fixed = FIXED
        .iter()
        .map(|&(name, par)| (name, ir::Drives::Engine(par)));
    let knobs = script_knobs()
        .into_iter()
        .map(|(name, target, law)| (name, ir::Drives::Knob(target, law)));
    let mut pars: Vec<_> = fixed
        .chain(knobs)
        .map(|(name, drives)| ir::ScriptPar {
            name,
            drives,
            readout: readout(name).or_else(|| mod_readout(name)),
        })
        .collect();
    // A module control KONTRA has no processor for still shows Kontakt's text.
    pars.extend(
        texts
            .into_iter()
            .filter(|(n, _)| held(n))
            .map(|(name, r)| ir::ScriptPar {
                name,
                drives: ir::Drives::Engine(ir::EnginePar::Opaque(ir::held_key(name))),
                readout: Some(r),
            }),
    );
    pars
}

/// The rate kind each `$NI_SYNC_UNIT_*` value picks (ABS 0, WHOLE 5 .. 256TH 21).
#[must_use]
pub fn lfo_units() -> Vec<Option<ir::Rate>> {
    const T: f32 = 2.0 / 3.0;
    #[rustfmt::skip]
    let beats = [0.0, -1.0, -1.0, -1.0, -1.0, 4.0, 4.0 * T, 2.0, 2.0 * T, 1.0, T, -1.0, 0.5, 0.5 * T,
        -1.0, 0.25, 0.25 * T, 0.125, 0.125 * T, 0.0625, 0.0625 * T, 1.0 / 64.0];
    let unit = |b: f32| {
        if b > 0.0 {
            Some(ir::Rate::Steps {
                beats: b,
                count: 1.0,
            })
        } else {
            (b == 0.0).then_some(ir::Rate::Hz(1.0))
        }
    };
    beats.into_iter().map(unit).collect()
}

/// The effect type (`$EFFECT_TYPE_*`) parameter `name` belongs to, for single-owner families.
#[must_use]
pub fn owner(name: &str) -> Option<&'static str> {
    let name = name.to_ascii_uppercase();
    OWNERS
        .iter()
        .find(|(pat, _)| {
            if pat.ends_with('_') {
                name.starts_with(pat)
            } else {
                name == *pat
            }
        })
        .map(|&(_, ty)| ty)
}

/// Whether `name`, a parameter not in [`engine_pars`], is a control of an effect module.
#[must_use]
pub fn held(name: &str) -> bool {
    owner(name).is_some()
        || UNCARRIED_FILTER
            .iter()
            .any(|n| name.eq_ignore_ascii_case(n))
}

/// The accepted integer range for `set_engine_par(name, ...)`, when range-checked.
#[must_use]
pub fn accepts(name: &str) -> Option<(i32, i32)> {
    ACCEPTS
        .iter()
        .find(|(n, ..)| name.eq_ignore_ascii_case(n))
        .map(|&(_, lo, hi)| (lo, hi))
}

const ACCEPTS: &[(&str, i32, i32)] = accepts! {
    PHASIS_NOTCHES => (2, 12),        FLAIR_PITCH => (0, 96),
    FLAIR_MODE => (0, 2),             FLAIR_SCANMODE => (0, 2),
    FLAIR_CHORD => (0, 23),           RDL_TYPE => (0, 4),
    CHORAL_MODE => (0, 3),            SHAPE_TYPE => (0, 2),
    DISTORTION_TYPE => (0, 1),        SUPERGT_HPF_MODE => (0, 2),
    SUPERGT_SAT_MODE => (0, 2),       SUPERGT_CHAR_MODE => (0, 2),
    SUPERGT_CHANNEL_LINK_MODE => (0, 2), RINGMOD_LFO_WAVE => (0, 1),
    WT_MOD_TYPE => (0, 9),            WT_MOD_WAVE => (0, 12),
    WT_MOD_TUNE_UNIT => (0, 2),       HQI_MODE => (0, 2),
    STEPSEQ_NUM_STEPS => (2, 32),     FLEXENV_LOOP_START => (1, 30),
    FLEXENV_LOOP_END => (2, 31),      FLEXENV_NUM_STAGES => (3, 31),
    BEATMASHER_LENGTH => (0, 8),      BEATSLICER_PATTERN => (0, 4),
    BEATSLICER_STYLE => (0, 4),
};

/// Filter-slot controls with no processor yet.
const UNCARRIED_FILTER: &[&str] = &[];

/// Parameter families (a trailing `_` is a prefix, else exact name) -> effect type.
const OWNERS: &[(&str, &str)] = owners! {
    STEREO => STEREO,               STEREO_PAN => STEREO,           STEREO_PSEUDO => STEREO,
    COMP_ => COMPRESSOR,            LIM_ => LIMITER,                SCOMP_ => BUS_COMP,
    FCOMP_ => FB_COMP,              SEQ_ => SOLID_GEQ,              SK_ => SKREAMER,
    SKDLX_ => SKREAMERDLX,          TP_ => TAPE_SAT,                IRC_ => IRC,
    RV_ => REVERB,                  DL_ => DELAY,                   CH_ => CHORUS,
    FL_ => FLANGER,                 PH_ => PHASER,                  RDL_ => REPLIKA,
    TDL_ => TWINDELAY,              PSYDL_ => PSYCHEDELAY,          RAUM_ => RAUM,
    JMP_ => JUMP,                   EPP_ => EP_PREAMPS,             FREAK_ => FREAK,
    FLAIR_ => FLAIR,                PHASIS_ => PHASIS,              CHORAL_ => CHORAL,
    KOLOR_ => KOLOR,                DIRT_ => DIRT,                  BITE_ => BITE,
    BASSPRO_ => BASSPRO,            BASSINVADER_ => BASSINVADER,    V5_ => VAN51,
    SF100_ => SUPERFAST100,         SUPERGT_ => SUPERGT,            REVERBDELIGHT_ => REVERBDELIGHT,
    WOWFLUTTER_ => WOWFLUTTER,      RINGMOD_ => RINGMOD,            GATER_ => GATER,
    BEATSLICER_ => BEATSLICER,      BEATMASHER_ => BEATMASHER,      BIGFUZZ_ => BIGFUZZ,
    FUZZ_ => FUZZ,                  STEREOTUNE_ => STEREO_TUNE,     VC_ => VIBRATO_CHORUS,
    RT_ => ROTATOR,                 TR_ => TRANS_MASTER,            RV2_ => REVERB2,
    DS_ => DSTORTION,               GN_ => GAINER,                  AC_ => ACBOX,
    HS_ => HOTSOLO,                 CAT_ => CAT,                    CT_ => CAT,
    CW_ => CRYWAH,                  TW_ => TWANG,                   CB_ => CABINET,
    CABINET_TYPE => CABINET,        RG_ => REVGRAIN,                TS_ => TRANS_STRETCH,
    CS_ => CHAINSAW,                NOISELEVEL => LOFI,             NOISECOLOR => LOFI,
    DISTORTION_TYPE => DISTORTION,  SHAPE_TYPE => SHAPER,           TRANSLIM_ => TRANSLIM,
    SP_ => SURROUND_PANNER,         PR_ => PLATEREVERB,             EXP_FILTER_ => AET_FILTER,
    PHASE_INVERT => INVERTER,       LR_SWAP => INVERTER,
};

/// A group's start criteria, read only, in the order of a saved criterion's fields.
pub(crate) const CRITERIA: [&str; 11] = ep_list![
    START_CRITERIA_MODE,
    START_CRITERIA_NEXT_CRIT,
    START_CRITERIA_KEY_MIN,
    START_CRITERIA_KEY_MAX,
    START_CRITERIA_CONTROLLER,
    START_CRITERIA_CC_MIN,
    START_CRITERIA_CC_MAX,
    START_CRITERIA_CYCLE_CLASS,
    START_CRITERIA_ZONE_IDX,
    START_CRITERIA_SLICE_IDX,
    START_CRITERIA_SEQ_ONLY,
];

/// The names with an engine parameter of their own.
const FIXED: &[(&str, ir::EnginePar)] = {
    use ir::EnginePar as P;
    use ir::ReverbPar as R;
    use ir::SourcePar as SP;
    use ir::StartCriteriaPar as SC;
    use ir::ZonePar as Z;
    macro_rules! fixed {
        (
            engine: [ $($ep:ident => $ev:expr),* $(,)? ]
            zone:   [ $($zp:ident => $zv:ident),* $(,)? ]
        ) => {
            &[
                $((concat!("$ENGINE_PAR_", stringify!($ep)), $ev),)*
                $((concat!("$ZONE_PAR_", stringify!($zp)), P::Zone(Z::$zv)),)*
            ]
        };
    }
    fixed! {
        engine: [
            ATTACK => P::Attack,                    HOLD => P::Hold,
            DECAY => P::Decay,                      SUSTAIN => P::Sustain,
            RELEASE => P::Release,                  ATK_CURVE => P::AttackCurve,
            MOD_TARGET_INTENSITY => P::RouteIntensity,
            EXTMOD_INTENSITY => P::RouteIntensity,
            MOD_TARGET_MP_INTENSITY => P::RouteDepth,
            INTMOD_INTENSITY => P::RouteDepth,      INTMOD_BYPASS => P::ModBypass,
            LFO_DELAY => P::LfoFade,                LFO_DELAY_UNIT => P::LfoDelayUnit,
            LFO_NORMALIZE => P::LfoNormalize,       INTMOD_RETRIGGER => P::LfoRetrigger,
            INTMOD_FREQUENCY_UNIT => P::LfoUnit,    INTMOD_TYPE => P::IntModType,
            INTMOD_SUBTYPE => P::IntModSubtype,     ENV_AHD => P::EnvAhd,
            ATTACK_UNIT => P::AttackUnit,           HOLD_UNIT => P::HoldUnit,
            DECAY_UNIT => P::DecayUnit,             RELEASE_UNIT => P::ReleaseUnit,
            DECAY1 => P::Decay1,                    DECAY1_UNIT => P::Decay1Unit,
            BREAK => P::BreakLevel,                 DECAY2 => P::Decay2,
            DECAY2_UNIT => P::Decay2Unit,           ENV_DBD_EASY => P::DbdEasy,
            FLEXENV_NUM_STAGES => P::FlexNumStages, FLEXENV_ONESHOT => P::FlexOneshot,
            FLEXENV_LOOP => P::FlexLoop,            FLEXENV_LOOP_START => P::FlexLoopStart,
            FLEXENV_LOOP_END => P::FlexLoopEnd,     FLEXENV_STAGE_TIME => P::FlexStageTime,
            FLEXENV_STAGE_LEVEL => P::FlexStageLevel, FLEXENV_STAGE_SLOPE => P::FlexStageSlope,
            STEPSEQ_NUM_STEPS => P::StepSeqNumSteps, STEPSEQ_ONESHOT => P::StepSeqOneshot,
            STEPSEQ_STEP_VALUE => P::StepSeqStepValue,
            GLIDE_COEF => P::GlideCoef,             GLIDE_COEF_UNIT => P::GlideCoefUnit,
            ENVF_ATTACK => P::FollowerAttack,       ENVF_RELEASE => P::FollowerRelease,
            ENVF_GAIN_BOOST => P::FollowerGainBoost, ENVF_ADAPTION => P::FollowerAdaption,
            TRACKING => P::KeyTracking,
            SOURCE_MODE => P::Source(SP::Mode),
            HQI_MODE => P::Source(SP::HqiMode),
            TM_LEGATO => P::Source(SP::TmLegato),
            TMPRO_KEEP_FORMANTS => P::Source(SP::TmProKeepFormants),
            SMOOTH => P::Source(SP::Smooth),
            FORMANT => P::Source(SP::Formant),
            GRAIN_LENGTH => P::Source(SP::GrainLength),
            ENVELOPE_ORDER => P::Source(SP::EnvelopeOrder),
            FORMANT_SHIFT => P::Source(SP::FormantShift),
            SLICE_ATTACK => P::Source(SP::SliceAttack),
            SLICE_RELEASE => P::Source(SP::SliceRelease),
            S1200_FILTER_MODE => P::Source(SP::S1200FilterMode),
            TRANSIENT_SIZE => P::Source(SP::TransientSize),
            START_CRITERIA_MODE => P::StartCriteria(SC::Mode),
            START_CRITERIA_NEXT_CRIT => P::StartCriteria(SC::NextCrit),
            START_CRITERIA_KEY_MIN => P::StartCriteria(SC::KeyMin),
            START_CRITERIA_KEY_MAX => P::StartCriteria(SC::KeyMax),
            START_CRITERIA_CONTROLLER => P::StartCriteria(SC::Controller),
            START_CRITERIA_CC_MIN => P::StartCriteria(SC::CcMin),
            START_CRITERIA_CC_MAX => P::StartCriteria(SC::CcMax),
            START_CRITERIA_CYCLE_CLASS => P::StartCriteria(SC::CycleClass),
            START_CRITERIA_ZONE_IDX => P::StartCriteria(SC::ZoneIdx),
            START_CRITERIA_SLICE_IDX => P::StartCriteria(SC::SliceIdx),
            START_CRITERIA_SEQ_ONLY => P::StartCriteria(SC::SeqOnly),
            VOICE_GROUP => P::VoiceGroup,
            POST_FX_SLOT => P::PostFxSlot,
            MIDI_CHANNEL => P::MidiChannel,
            AUX_LEVEL_0 => P::AuxLevel(0),
            AUX_LEVEL_1 => P::AuxLevel(1),
            AUX_LEVEL_2 => P::AuxLevel(2),
            AUX_LEVEL_3 => P::AuxLevel(3),
            SPEED_UNIT => P::SpeedUnit,
            GROUP_DYNAMICS => P::GroupDynamics,
            WT_POSITION => P::Wavetable(ir::TableValue::Position),
            WT_FORM => P::Wavetable(ir::TableValue::Warp(0)),
            WT_FORM_MODE => P::WarpMode(0),         WT_FORM2_MODE => P::WarpMode(1),
            WT_FORM2 => P::Wavetable(ir::TableValue::Warp(1)),
            WT_MOD_AMOUNT => P::Wavetable(ir::TableValue::ModAmount),
            WT_MOD_TYPE => P::ModOscKind,           WT_MOD_WAVE => P::TableModWave,
            WT_MOD_TUNE_UNIT => P::ModOscUnit,      WT_QUALITY => P::TableQuality,
            WT_PHASE => P::Wavetable(ir::TableValue::Phase),
            WT_PHASE_RAND => P::Wavetable(ir::TableValue::PhaseRandom),
            WT_INHARMONIC => P::Wavetable(ir::TableValue::Inharmonic),
            WT_INHARMONIC_MODE => P::InharmonicOn,
            WT_MOD_TUNE => P::Wavetable(ir::TableValue::ModTune),
            RELEASE_TRIGGER => P::ReleaseTrigger,   OUTPUT_CHANNEL => P::OutputChannel,
            EFFECT_BYPASS => P::EffectBypass,       EFFECT_SUBTYPE => P::EffectSubtype,
            EFFECT_TYPE => P::SlotKind,             SEND_EFFECT_TYPE => P::SlotKind,
            SEND_EFFECT_BYPASS => P::EffectBypass,
            INSERT_EFFECT_OUTPUT_GAIN => P::EffectOutput,
            SEND_EFFECT_OUTPUT_GAIN => P::EffectOutput,
            SEND_EFFECT_DRY_LEVEL => P::EffectDry,
            SENDLEVEL_0 => P::SendLevel(0),         SENDLEVEL_1 => P::SendLevel(1),
            SENDLEVEL_2 => P::SendLevel(2),         SENDLEVEL_3 => P::SendLevel(3),
            SENDLEVEL_4 => P::SendLevel(4),         SENDLEVEL_5 => P::SendLevel(5),
            SENDLEVEL_6 => P::SendLevel(6),         SENDLEVEL_7 => P::SendLevel(7),
            SENDLEVEL_SMOOTHED_0 => P::SendLevel(0), SENDLEVEL_SMOOTHED_1 => P::SendLevel(1),
            SENDLEVEL_SMOOTHED_2 => P::SendLevel(2), SENDLEVEL_SMOOTHED_3 => P::SendLevel(3),
            SENDLEVEL_SMOOTHED_4 => P::SendLevel(4), SENDLEVEL_SMOOTHED_5 => P::SendLevel(5),
            SENDLEVEL_SMOOTHED_6 => P::SendLevel(6), SENDLEVEL_SMOOTHED_7 => P::SendLevel(7),
            RV2_MOD => P::Reverb(R::Modulation),    RV2_TYPE => P::ReverbNetwork,
            RV2_TIME => P::Reverb(R::Seconds),      RV2_SIZE => P::Reverb(R::Size),
            RV2_DAMPING => P::Reverb(R::Damping),   RV2_DIFF => P::Reverb(R::Diffusion),
            RV2_PREDELAY => P::Reverb(R::Predelay), RV2_HIGHCUT => P::Reverb(R::HighCut),
            RV2_LOWSHELF => P::Reverb(R::LowShelf), RV2_STEREO => P::Reverb(R::Stereo),
            GN_GAIN => P::GainerGain,               STEREO => P::StereoWidth,
            STEREO_PAN => P::StereoPan,             VOLUME => P::Volume,
            PAN => P::Pan,                          TUNE => P::Tune,
        ]
        zone: [
            LOW_KEY => LowKey,                      HIGH_KEY => HighKey,
            LOW_VELO => LowVelocity,                HIGH_VELO => HighVelocity,
            ROOT_KEY => RootKey,                    GROUP => Group,
            SAMPLE_START => SampleStart,            SAMPLE_END => SampleEnd,
            SAMPLE_MOD_RANGE => StartRange,         SAMPLE_RATE => SampleRate,
            SELECTED => Selected,                   VOLUME => Volume,
            PAN => Pan,                             TUNE => Tune,
            FADE_LOW_KEY => FadeLowKey,             FADE_HIGH_KEY => FadeHighKey,
            FADE_LOW_VELO => FadeLowVelocity,       FADE_HIGH_VELO => FadeHighVelocity,
            BPM => Bpm,
        ]
    }
};

fn make_readout(law: ir::Law, form: ir::Form) -> ir::Readout {
    ir::Readout {
        law,
        form,
        ends: [None, None],
        by_subtype: std::sync::Arc::from([]),
    }
}

const fn shifted_exp(lo: f32, hi: f32) -> ir::Law {
    ir::Law::ExpAffine {
        base: (hi + 2.0) / (lo + 2.0),
        offset: 0.0,
        factor: 1.0,
        shift: -2.0 / (lo + 2.0),
        scale: lo + 2.0,
    }
}

/// Verified Kontakt 8.13.1 display laws (`get_engine_par_disp_ext`) for carried modulator params.
const MOD_NUMERIC_READOUTS: &[(&str, ir::Law, ir::Form)] = &[
    (
        "$ENGINE_PAR_DECAY1",
        ir::common::STAGE_25S,
        ir::Form::Padded,
    ),
    (
        "$ENGINE_PAR_DECAY2",
        ir::common::STAGE_25S,
        ir::Form::Padded,
    ),
    (
        "$ENGINE_PAR_BREAK",
        ir::Law::Linear {
            lo: -300.0,
            hi: 300.0,
        },
        ir::Form::Wide,
    ),
    (
        "$ENGINE_PAR_GLIDE_COEF",
        shifted_exp(0.0, 2_500.0),
        ir::Form::Padded,
    ),
    (
        "$ENGINE_PAR_ENVF_ATTACK",
        shifted_exp(5.0, 2_500.0),
        ir::Form::Padded,
    ),
    (
        "$ENGINE_PAR_ENVF_RELEASE",
        shifted_exp(40.0, 2_500.0),
        ir::Form::Padded,
    ),
    (
        "$ENGINE_PAR_ENVF_GAIN_BOOST",
        ir::Law::Linear { lo: 0.0, hi: 24.0 },
        ir::Form::Padded,
    ),
    (
        "$ENGINE_PAR_ENVF_ADAPTION",
        ir::Law::Linear {
            lo: -54.0,
            hi: -6.0,
        },
        ir::Form::Padded,
    ),
    (
        "$ENGINE_PAR_TRANSIENT_SIZE",
        shifted_exp(100.0, 5_000.0),
        ir::Form::Padded,
    ),
];

const MOD_BLANK_READOUTS: &[&str] = &ep_list![
    ATTACK_UNIT,
    HOLD_UNIT,
    DECAY_UNIT,
    RELEASE_UNIT,
    DECAY1_UNIT,
    DECAY2_UNIT,
    ENV_AHD,
    ENV_DBD_EASY,
    FLEXENV_NUM_STAGES,
    FLEXENV_ONESHOT,
    FLEXENV_LOOP,
    FLEXENV_LOOP_START,
    FLEXENV_LOOP_END,
    FLEXENV_STAGE_TIME,
    FLEXENV_STAGE_LEVEL,
    FLEXENV_STAGE_SLOPE,
    STEPSEQ_NUM_STEPS,
    STEPSEQ_ONESHOT,
    STEPSEQ_STEP_VALUE,
    GLIDE_COEF_UNIT,
    LFO_DELAY_UNIT,
    LFO_NORMALIZE,
    INTMOD_TYPE,
    INTMOD_SUBTYPE,
];

/// Active display laws are in `MOD_NUMERIC_READOUTS` and `readouts.rs`.
fn mod_readout(name: &str) -> Option<ir::Readout> {
    if let Some((_, law, form)) = MOD_NUMERIC_READOUTS.iter().find(|(n, ..)| *n == name) {
        return Some(make_readout(law.clone(), *form));
    }
    MOD_BLANK_READOUTS
        .contains(&name)
        .then(|| make_readout(ir::Law::Linear { lo: 0.0, hi: 1.0 }, ir::Form::Blank))
}

#[cfg(test)]
mod tests {
    /// A text law joins its parameter by name; a renamed or dropped row
    /// must not silently lose its text.
    #[test]
    fn every_readout_names_a_parameter() {
        let rows = super::engine_pars();
        let orphans: Vec<_> = super::readouts()
            .into_iter()
            .filter(|(name, _)| !rows.iter().any(|r| r.name == *name && r.readout.is_some()))
            .map(|(name, _)| name)
            .collect();
        assert!(orphans.is_empty(), "{orphans:?}");
    }

    #[test]
    fn commercial_engine_pars_are_registered_and_active() {
        let rows = super::engine_pars();
        let find = |name: &str| {
            rows.iter()
                .find(|r| r.name == name)
                .unwrap_or_else(|| panic!("missing {name}"))
        };
        for name in [
            "$ENGINE_PAR_GAIN",
            "$ENGINE_PAR_BANDWIDTH",
            "$ENGINE_PAR_SCOMP_LINK",
            "$ENGINE_PAR_DL_TIME_UNIT",
            "$ENGINE_PAR_DISTORTION_TYPE",
            "$ENGINE_PAR_SUPERGT_CHANNEL_LINK_MODE",
            "$ENGINE_PAR_DS_MONO",
            "$ENGINE_PAR_TR_SMOOTH",
            "$ENGINE_PAR_SENDLEVEL_SMOOTHED_0",
            "$ENGINE_PAR_SENDLEVEL_SMOOTHED_1",
            "$ENGINE_PAR_SENDLEVEL_SMOOTHED_2",
            "$ENGINE_PAR_SENDLEVEL_SMOOTHED_3",
            "$ENGINE_PAR_SENDLEVEL_SMOOTHED_4",
            "$ENGINE_PAR_SENDLEVEL_SMOOTHED_5",
            "$ENGINE_PAR_SENDLEVEL_SMOOTHED_6",
            "$ENGINE_PAR_SENDLEVEL_SMOOTHED_7",
        ] {
            let par = find(name);
            assert!(
                matches!(
                    par.drives,
                    kontra_ir::Drives::Knob(_, _) | kontra_ir::Drives::Engine(_)
                ),
                "{name} must be wired"
            );
            assert!(
                !matches!(
                    par.drives,
                    kontra_ir::Drives::Engine(kontra_ir::EnginePar::Opaque(_))
                ),
                "{name} must not be Opaque"
            );
        }
        // MIDI_CHANNEL is registered and routes via set_special_par.
        let _ = find("$ENGINE_PAR_MIDI_CHANNEL");
        // All 11 START_CRITERIA_* are promoted to active `EnginePar::StartCriteria(_)`.
        for name in super::CRITERIA {
            let par = find(name);
            assert!(
                matches!(
                    par.drives,
                    kontra_ir::Drives::Engine(kontra_ir::EnginePar::StartCriteria(_))
                ),
                "{name} must be active EnginePar::StartCriteria"
            );
            assert_eq!(par.drives.role(), kontra_ir::ParRole::Active);
        }
    }
}
