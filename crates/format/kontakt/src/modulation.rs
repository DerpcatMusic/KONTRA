//! Registry of Kontakt 8.13 modulation targets (`modulation-targets.tsv` / `[ref]`).
//!
//! Every target carries its Kontakt compiler ID, polarity (`need_uni == 0` ->
//! signed `-1..=1`, `need_uni == 1` -> unipolar `0..=1`), and IR mapping class:
//! either built-in (`volume`, `pan`, `pitch`, `ahdsr_*`, `wavetable`, etc.),
//! routed directly to an existing `ir::ParamAddr` / `ir::EffectParam`, or typed
//! for Wave 3 IR additions.

use kontra_ir as ir;

/// Classification of a Kontakt modulation target in the translator.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum TargetKind {
    /// Voice- or group-level core target handled in `external.rs` / `timed.rs`.
    Voice,
    /// Wavetable target handled by `crate::wavetable::target`.
    Wavetable,
    /// Modulator-to-modulator or modulator-internal stage target.
    Modulator,
    /// Live filter cutoff (`FilterCutoff`) or resonance (`FilterResonance`) on an insert slot.
    FilterCutoff,
    FilterResonance,
    /// Live legacy or Solid G-EQ band gain on an insert slot.
    EqGain {
        band: u8,
        span_db: f32,
        limit_db: f32,
    },
    /// Live effect parameter on an insert slot via an existing `ir::EffectParam`.
    Effect {
        param: ir::EffectParam,
        scale: f32,
    },
    /// Live `distortionIntensity` unipolar shaper route.
    UnipolarShaper,
    /// Group/bus send level (`sendLevel0..7`) or sidechain level (`scLevelB00..15`, `scLevelPGM`).
    Send {
        index: u8,
        sidechain: bool,
    },
}

/// Static descriptor for one Kontakt modulation target.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct TargetDesc {
    pub id: u16,
    pub param: &'static str,
    pub signed: bool,
    pub kind: TargetKind,
}

macro_rules! targets {
    ($(($id:expr, $param:expr, $signed:expr, $kind:expr)),* $(,)?) => {
        pub(crate) const TARGETS: &[TargetDesc] = &[
            $(
                TargetDesc {
                    id: $id,
                    param: $param,
                    signed: $signed,
                    kind: $kind,
                },
            )*
        ];
    };
}

use TargetKind::*;
use ir::EffectParam as EP;

targets! {
    // Voice, loop, granular, and wavetable targets
    (2, "volume", false, Voice),
    (3, "pan", true, Voice),
    (6, "pitch", true, Voice),
    (7, "loopStart", true, Voice),
    (8, "loopLength", true, Voice),
    (11, "warpFactor", true, Wavetable),
    (12, "warpFactor2", true, Wavetable),
    (13, "wavetablePosition", true, Wavetable),
    (14, "wavetableInharmonic", true, Wavetable),
    (15, "wavetableModAmount", true, Wavetable),
    (16, "wavetableModFrequency", true, Wavetable),
    (17, "formantShift", true, Voice),
    (18, "overlap", true, Voice),
    (19, "grainSize", true, Voice),
    (21, "grainSpeed", true, Voice),
    (176, "playPos", true, Voice),
    (177, "playDirection", false, Voice),
    (180, "startPhase", false, Voice),
    // Modulators (AHDSR, DBD, FM7, LFO, StepMod)
    (25, "intensity", false, Modulator),
    (26, "frequency", true, Modulator),
    (27, "pulseWidth", true, Modulator),
    (184, "ahdsr_attack", false, Modulator),
    (185, "ahdsr_hold", false, Modulator),
    (186, "ahdsr_decay", false, Modulator),
    (187, "ahdsr_release", false, Modulator),
    (189, "ahdsr_sustain", false, Modulator),
    (191, "dbd_decay1", false, Modulator),
    (192, "dbd_decay2", false, Modulator),
    (194, "dbd_break", true, Modulator),
    (196, "fm7_level1", false, Modulator),
    (197, "fm7_level2", false, Modulator),
    (198, "fm7_level3", false, Modulator),
    (199, "fm7_level4", false, Modulator),
    (200, "fm7_level5", false, Modulator),
    (201, "fm7_level6", false, Modulator),
    (202, "fm7_level7", false, Modulator),
    (203, "fm7_level8", false, Modulator),
    (206, "fm7_time1", false, Modulator),
    (207, "fm7_time2", false, Modulator),
    (208, "fm7_time3", false, Modulator),
    (209, "fm7_time4", false, Modulator),
    (210, "fm7_time5", false, Modulator),
    (211, "fm7_time6", false, Modulator),
    (212, "fm7_time7", false, Modulator),
    (213, "fm7_time8", false, Modulator),
    (216, "fm7_slope1", true, Modulator),
    (217, "fm7_slope2", true, Modulator),
    (218, "fm7_slope3", true, Modulator),
    (219, "fm7_slope4", true, Modulator),
    (220, "fm7_slope5", true, Modulator),
    (221, "fm7_slope6", true, Modulator),
    (222, "fm7_slope7", true, Modulator),
    (223, "fm7_slope8", true, Modulator),
    (141, "arp32step_v1", true, Modulator),
    (142, "arp32step_v2", true, Modulator),
    (143, "arp32step_v3", true, Modulator),
    (144, "arp32step_v4", true, Modulator),
    (145, "arp32step_v5", true, Modulator),
    (146, "arp32step_v6", true, Modulator),
    (147, "arp32step_v7", true, Modulator),
    (148, "arp32step_v8", true, Modulator),
    (149, "arp32step_v9", true, Modulator),
    (150, "arp32step_v10", true, Modulator),
    (151, "arp32step_v11", true, Modulator),
    (152, "arp32step_v12", true, Modulator),
    (153, "arp32step_v13", true, Modulator),
    (154, "arp32step_v14", true, Modulator),
    (155, "arp32step_v15", true, Modulator),
    (156, "arp32step_v16", true, Modulator),
    (157, "arp32step_v17", true, Modulator),
    (158, "arp32step_v18", true, Modulator),
    (159, "arp32step_v19", true, Modulator),
    (160, "arp32step_v20", true, Modulator),
    (161, "arp32step_v21", true, Modulator),
    (162, "arp32step_v22", true, Modulator),
    (163, "arp32step_v23", true, Modulator),
    (164, "arp32step_v24", true, Modulator),
    (165, "arp32step_v25", true, Modulator),
    (166, "arp32step_v26", true, Modulator),
    (167, "arp32step_v27", true, Modulator),
    (168, "arp32step_v28", true, Modulator),
    (169, "arp32step_v29", true, Modulator),
    (170, "arp32step_v30", true, Modulator),
    (171, "arp32step_v31", true, Modulator),
    (244, "legacyAddIntensity", false, Modulator),
    // Filter & Vowel/Formant targets (`filterQ` stays unipolar for existing IR/engine behavior)
    (31, "filterCutoff", true, FilterCutoff),
    (32, "filterQ", false, FilterResonance),
    (33, "filterFM", true, FilterCutoff),
    (34, "filterFeedback", true, FilterResonance),
    (35, "filterBandwidth", true, Effect { param: EP::FilterBandwidth, scale: 1.0 }),
    (36, "formantTalk", true, Effect { param: EP::FormantTalk, scale: 1.0 }),
    (37, "formantSize", true, Effect { param: EP::FormantSize, scale: 1.0 }),
    (38, "formantSharp", true, Effect { param: EP::FormantSharp, scale: 1.0 }),
    (51, "vfShift", false, Effect { param: EP::CascadeShift(1), scale: 1.0 }),
    (52, "vfType", false, Effect { param: EP::CascadeMorph(0), scale: 1.0 }),
    (53, "vfBypass", false, Effect { param: EP::CascadeWet(0), scale: -1.0 }),
    (55, "cutoffLP", true, FilterCutoff),
    (56, "cutoffHP", true, Effect { param: EP::SecondaryCutoffOctaves, scale: 100.0 / 12.0 }),
    (57, "resoLP", true, Effect { param: EP::PrimaryResonance, scale: 1.0 }),
    (58, "resoHP", true, Effect { param: EP::SecondaryResonance, scale: 1.0 }),
    // Legacy 1/2/3-band EQ (`source scale` from compiler table)
    (40, "eqFreq1", true, Effect { param: EP::BellOctaves(0), scale: 0.5 * 9.965_784 }),
    (41, "eqBandWidth1", true, Effect { param: EP::BellQ(0), scale: -0.5 }),
    (42, "eqGain1", true, EqGain { band: 0, span_db: 24.0, limit_db: 36.0 }),
    (43, "eqFreq2", true, Effect { param: EP::BellOctaves(1), scale: 0.5 * 9.965_784 }),
    (44, "eqBandWidth2", true, Effect { param: EP::BellQ(1), scale: -0.5 }),
    (45, "eqGain2", true, EqGain { band: 1, span_db: 24.0, limit_db: 36.0 }),
    (46, "eqFreq3", true, Effect { param: EP::BellOctaves(2), scale: 0.5 * 9.965_784 }),
    (47, "eqBandWidth3", true, Effect { param: EP::BellQ(2), scale: -0.5 }),
    (48, "eqGain3", true, EqGain { band: 2, span_db: 24.0, limit_db: 36.0 }),
    // Solid G-EQ (`sslgeq_*`)
    (75, "sslgeq_lf_gain", true, EqGain { band: 0, span_db: 40.0, limit_db: 20.0 }),
    (76, "sslgeq_lf_freq", true, Effect { param: EP::BellOctaves(0), scale: 4.0 }),
    (77, "sslgeq_lmf_gain", true, EqGain { band: 1, span_db: 40.0, limit_db: 20.0 }),
    (78, "sslgeq_lmf_freq", true, Effect { param: EP::BellOctaves(1), scale: 4.0 }),
    (79, "sslgeq_lmf_q", true, Effect { param: EP::BellQ(1), scale: 3.5 }),
    (80, "sslgeq_hmf_gain", true, EqGain { band: 2, span_db: 40.0, limit_db: 20.0 }),
    (81, "sslgeq_hmf_freq", true, Effect { param: EP::BellOctaves(2), scale: 4.0 }),
    (82, "sslgeq_hmf_q", true, Effect { param: EP::BellQ(2), scale: 3.5 }),
    (83, "sslgeq_hf_gain", true, EqGain { band: 3, span_db: 40.0, limit_db: 20.0 }),
    (84, "sslgeq_hf_freq", true, Effect { param: EP::BellOctaves(3), scale: 4.0 }),
    (85, "sslgeq_hp_freq", true, Effect { param: EP::EqPassHpOctaves, scale: 4.0 }),
    (86, "sslgeq_lp_freq", true, Effect { param: EP::EqPassLpOctaves, scale: 4.0 }),
    // Drive, Lo-Fi, CryWah, DYX, Skreamer, Tape
    (61, "crywahPedal", false, Effect { param: EP::WahPeakHz, scale: 1756.0 }),
    (64, "distortionIntensity", false, UnipolarShaper),
    (67, "dyx_morph", false, Effect { param: EP::SpectralMorphPos, scale: 1.0 }),
    (68, "dyx_dry", false, Effect { param: EP::Dry, scale: 1.0 }),
    (71, "skr_tone", false, Effect { param: EP::OverdriveTone, scale: 3.0 }),
    (72, "skr_drive", false, Effect { param: EP::OverdriveDrive, scale: 1500.0 }),
    (89, "tape_gain", false, Effect { param: EP::ShaperAmount, scale: 2.0 }),
    (90, "tape_warmth", false, Effect { param: EP::ShaperWarmth, scale: 1.0 }),
    (91, "tape_hfrolloff", false, Effect { param: EP::ShaperRolloff, scale: 1.0 }),
    (98, "shaper", true, Effect { param: EP::ShaperAmount, scale: 1.0 }),
    (101, "bitdepth", true, Effect { param: EP::CrushBits, scale: 16.0 }),
    (102, "downsample", true, Effect { param: EP::CrushRate, scale: 1.0 }),
    (103, "noiselevel", false, Effect { param: EP::CrushNoise, scale: 0.075 }),
    (104, "noisecolor", true, Effect { param: EP::CrushNoiseTone, scale: -0.9 }),
    // Spatial & Surround Panner
    (94, "stereoSpreadIntensity", true, Effect { param: EP::StereoWidth, scale: 0.5 }),
    (95, "stereoPan", true, Effect { param: EP::StereoPan, scale: 1.0 }),
    (107, "off_distance", false, Effect { param: EP::SurroundDistance, scale: 1.0 }),
    (108, "off_azimuth", true, Effect { param: EP::SurroundAzimuth, scale: 1.0 }),
    (109, "off_x", true, Effect { param: EP::SurroundX, scale: 1.0 }),
    (110, "off_y", true, Effect { param: EP::SurroundY, scale: 1.0 }),
    // Sends & Sidechain inputs
    (113, "sendLevel0", false, Send { index: 0, sidechain: false }),
    (114, "sendLevel1", false, Send { index: 1, sidechain: false }),
    (115, "sendLevel2", false, Send { index: 2, sidechain: false }),
    (116, "sendLevel3", false, Send { index: 3, sidechain: false }),
    (117, "sendLevel4", false, Send { index: 4, sidechain: false }),
    (118, "sendLevel5", false, Send { index: 5, sidechain: false }),
    (119, "sendLevel6", false, Send { index: 6, sidechain: false }),
    (120, "sendLevel7", false, Send { index: 7, sidechain: false }),
    (121, "scLevelB00", false, Send { index: 0, sidechain: true }),
    (122, "scLevelB01", false, Send { index: 1, sidechain: true }),
    (123, "scLevelB02", false, Send { index: 2, sidechain: true }),
    (124, "scLevelB03", false, Send { index: 3, sidechain: true }),
    (125, "scLevelB04", false, Send { index: 4, sidechain: true }),
    (126, "scLevelB05", false, Send { index: 5, sidechain: true }),
    (127, "scLevelB06", false, Send { index: 6, sidechain: true }),
    (128, "scLevelB07", false, Send { index: 7, sidechain: true }),
    (129, "scLevelB08", false, Send { index: 8, sidechain: true }),
    (130, "scLevelB09", false, Send { index: 9, sidechain: true }),
    (131, "scLevelB10", false, Send { index: 10, sidechain: true }),
    (132, "scLevelB11", false, Send { index: 11, sidechain: true }),
    (133, "scLevelB12", false, Send { index: 12, sidechain: true }),
    (134, "scLevelB13", false, Send { index: 13, sidechain: true }),
    (135, "scLevelB14", false, Send { index: 14, sidechain: true }),
    (136, "scLevelB15", false, Send { index: 15, sidechain: true }),
    (137, "scLevelPGM", false, Send { index: 255, sidechain: true }),
}

/// Looks up a Kontakt modulation target descriptor by its parameter name.
pub(crate) fn describe(param: &str) -> Option<&'static TargetDesc> {
    TARGETS.iter().find(|t| t.param == param)
}

/// Whether `param` reads its source signed (`-1..=1`). Unknown parameters
/// default to signed to match legacy external modulation handling.
pub(crate) fn is_signed(param: &str) -> bool {
    describe(param).is_none_or(|d| d.signed)
}

/// A Send Levels insert taps the summed group, not an entry in a bus's sends.
/// The target expressions for 113..=120 imply the same unipolar depth law as
/// controller volume. The exact response has not been measured against Kontakt.
/// Limit this path to controllers shared by the entire group.
pub(crate) fn group_send_route(
    source: ir::Source,
    raw: ir::Source,
    insert: u8,
    param: &str,
    intensity: f32,
) -> Option<ir::ModRoute> {
    let TargetKind::Send {
        index,
        sidechain: false,
    } = describe(param)?.kind
    else {
        return None;
    };
    if !matches!(
        raw,
        ir::Source::Controller(_) | ir::Source::ControllerFrom { .. }
    ) {
        return None;
    }
    let target = ir::ParamAddr::EffectParam {
        insert,
        param: EP::SendLevel(index),
    };
    Some(
        ir::ModRoute::new(source, target, intensity)
            .law(ir::RouteLaw::Gain(crate::laws::volume(raw))),
    )
}

/// Routes a slot-targeted modulation target (`insert`) into an `ir::ModRoute`
/// when `model/ir` already provides the destination control.
pub(crate) fn slot_route(
    source: ir::Source,
    insert: u8,
    param: &str,
    intensity: f32,
) -> Option<ir::ModRoute> {
    if matches!(source, ir::Source::HeldTime { .. }) {
        return None;
    }
    let desc = describe(param)?;
    match desc.kind {
        TargetKind::FilterCutoff => Some(ir::ModRoute::new(
            source,
            ir::ParamAddr::FilterCutoff { insert },
            intensity,
        )),
        TargetKind::FilterResonance => Some(ir::ModRoute::new(
            source,
            ir::ParamAddr::FilterResonance { insert },
            intensity,
        )),
        TargetKind::EqGain {
            band,
            span_db,
            limit_db,
        } => Some(
            ir::ModRoute::new(
                source,
                ir::ParamAddr::EqBandGain { insert, band },
                intensity * span_db,
            )
            .span(span_db)
            .law(ir::RouteLaw::Clamp(limit_db)),
        ),
        TargetKind::Effect { param: ep, scale } => Some(
            ir::ModRoute::new(
                source,
                ir::ParamAddr::EffectParam { insert, param: ep },
                intensity * scale,
            )
            .span(scale)
            .law(ir::RouteLaw::Linear),
        ),
        TargetKind::UnipolarShaper => Some(
            ir::ModRoute::new(
                source,
                ir::ParamAddr::EffectParam {
                    insert,
                    param: EP::ShaperAmount,
                },
                intensity,
            )
            .span(1.0)
            .law(ir::RouteLaw::Unipolar),
        ),
        TargetKind::Send {
            index,
            sidechain: true,
        } => Some(
            ir::ModRoute::new(
                source,
                ir::ParamAddr::SidechainLevel {
                    bus: (index < 16).then_some(index),
                },
                intensity,
            )
            .law(ir::RouteLaw::Unipolar),
        ),
        TargetKind::Voice
        | TargetKind::Wavetable
        | TargetKind::Modulator
        | TargetKind::Send {
            sidechain: false, ..
        } => None,
    }
}

/// Maps source-mode modulation parameter names to [`ir::SourceParam`].
pub(crate) fn source_param(param: &str) -> Option<ir::SourceParam> {
    Some(match param {
        "formantShift" => ir::SourceParam::FormantShift,
        "overlap" => ir::SourceParam::Overlap,
        "grainSize" => ir::SourceParam::GrainSize,
        "grainSpeed" => ir::SourceParam::GrainSpeed,
        "playDirection" => ir::SourceParam::PlayDirection,
        _ => return None,
    })
}

/// Parses `arp32step_v1..32` into 0-based step index `0..32`.
pub(crate) fn step_mod_step(param: &str) -> Option<u8> {
    let n: u8 = param.strip_prefix("arp32step_v")?.parse().ok()?;
    (1..=32).contains(&n).then_some(n - 1)
}

/// Parses `fm7_level1..8`, `fm7_time1..8`, `fm7_slope1..8` into a Flex stage [`ir::ParamAddr`].
pub(crate) fn flex_stage_addr(param: &str, envelope: u8) -> Option<ir::ParamAddr> {
    if let Some(rest) = param.strip_prefix("fm7_level") {
        let n: u8 = rest.parse().ok()?;
        return (1..=8)
            .contains(&n)
            .then_some(ir::ParamAddr::FlexStageLevel {
                envelope,
                stage: n - 1,
            });
    }
    if let Some(rest) = param.strip_prefix("fm7_time") {
        let n: u8 = rest.parse().ok()?;
        return (1..=8)
            .contains(&n)
            .then_some(ir::ParamAddr::FlexStageTime {
                envelope,
                stage: n - 1,
            });
    }
    if let Some(rest) = param.strip_prefix("fm7_slope") {
        let n: u8 = rest.parse().ok()?;
        return (1..=8)
            .contains(&n)
            .then_some(ir::ParamAddr::FlexStageSlope {
                envelope,
                stage: n - 1,
            });
    }
    None
}

/// How a Flex stage route reads its intensity. A level route scales the stage,
/// so a release that ends at zero still does; a slope route adds.
pub(crate) fn flex_law(addr: ir::ParamAddr) -> ir::RouteLaw {
    match addr {
        ir::ParamAddr::FlexStageLevel { .. } => ir::RouteLaw::Gain(ir::Curve::Depth { power: 1 }),
        _ => ir::RouteLaw::Linear,
    }
}

/// Parses `dbd_decay1`, `dbd_decay2`, `dbd_break` into a DBD [`ir::EnvStage`].
pub(crate) fn dbd_stage(param: &str) -> Option<ir::EnvStage> {
    Some(match param {
        "dbd_decay1" => ir::EnvStage::Decay1,
        "dbd_decay2" => ir::EnvStage::Decay2,
        "dbd_break" => ir::EnvStage::Break,
        _ => return None,
    })
}

/// Routes a slotless target covered by `modulation::TARGETS` (sends, sidechain,
/// source-mode params, and direct modulator targets).
pub(crate) fn bus_route(source: ir::Source, param: &str, intensity: f32) -> Option<ir::ModRoute> {
    if matches!(source, ir::Source::HeldTime { .. }) {
        return None;
    }
    if let Some(sp) = source_param(param) {
        let law = if sp == ir::SourceParam::PlayDirection {
            ir::RouteLaw::Unipolar
        } else {
            ir::RouteLaw::Linear
        };
        return Some(ir::ModRoute::new(source, ir::ParamAddr::SourceParam(sp), intensity).law(law));
    }
    if let Some(step) = step_mod_step(param) {
        return Some(ir::ModRoute::new(
            source,
            ir::ParamAddr::StepModStepAmp { shaper: None, step },
            intensity,
        ));
    }
    match describe(param)?.kind {
        TargetKind::Send {
            index,
            sidechain: false,
        } => Some(
            ir::ModRoute::new(source, ir::ParamAddr::BusSend { send: index }, intensity)
                .law(ir::RouteLaw::Unipolar),
        ),
        TargetKind::Send {
            index,
            sidechain: true,
        } => Some(
            ir::ModRoute::new(
                source,
                ir::ParamAddr::SidechainLevel {
                    bus: (index < 16).then_some(index),
                },
                intensity,
            )
            .law(ir::RouteLaw::Unipolar),
        ),
        _ => None,
    }
}

/// Resolves any Kontakt 8.13 modulation target name (`modulation-targets.tsv`)
/// into a concrete [`ir::ModRoute`] for `source`, optional target `slot` (insert
/// or modulator index `0..`), and `intensity`.
#[must_use]
pub fn target_route(
    source: ir::Source,
    param: &str,
    slot: Option<u8>,
    intensity: f32,
) -> Option<ir::ModRoute> {
    if let Some(insert) = slot
        && param.starts_with("sendLevel")
    {
        return group_send_route(source, source, insert, param, intensity);
    }
    if let Some(ins) = slot
        && let Some(r) = slot_route(source, ins, param, intensity)
    {
        return Some(r);
    }
    if let Some(r) = bus_route(source, param, intensity) {
        return Some(r);
    }
    let idx = slot.unwrap_or(0);
    if let Some(addr) = flex_stage_addr(param, idx) {
        return Some(ir::ModRoute::new(source, addr, intensity).law(flex_law(addr)));
    }
    if let Some(stage) = dbd_stage(param) {
        return Some(ir::ModRoute::new(
            source,
            ir::ParamAddr::EnvelopeStage {
                envelope: Some(idx),
                stage,
            },
            intensity,
        ));
    }
    match param {
        "ahdsr_attack" | "ahdsr_hold" | "ahdsr_decay" | "ahdsr_release" => {
            let stage = match param {
                "ahdsr_attack" => ir::EnvStage::Attack,
                "ahdsr_hold" => ir::EnvStage::Hold,
                "ahdsr_decay" => ir::EnvStage::Decay,
                _ => ir::EnvStage::Release,
            };
            let scale = crate::laws::time_scale(source, true);
            Some(
                ir::ModRoute::new(
                    source,
                    ir::ParamAddr::EnvelopeStage {
                        envelope: slot,
                        stage,
                    },
                    intensity,
                )
                .law(ir::RouteLaw::Time(scale)),
            )
        }
        "ahdsr_sustain" => Some(
            ir::ModRoute::new(
                source,
                ir::ParamAddr::EnvelopeStage {
                    envelope: slot,
                    stage: ir::EnvStage::Sustain,
                },
                intensity,
            )
            .law(ir::RouteLaw::Gain(ir::Curve::Depth { power: 3 })),
        ),
        "frequency" => Some(crate::laws::lfo_rate(source, idx, intensity)),
        "startPhase" => Some(ir::ModRoute::new(
            source,
            ir::ParamAddr::LfoParam {
                lfo: idx,
                param: ir::LfoParam::Phase,
            },
            intensity,
        )),
        "pulseWidth" => Some(ir::ModRoute::new(
            source,
            ir::ParamAddr::LfoParam {
                lfo: idx,
                param: ir::LfoParam::PulseWidth,
            },
            intensity,
        )),
        "legacyAddIntensity" => Some(ir::ModRoute::new(
            source,
            ir::ParamAddr::LegacyAddIntensity {
                of: ir::Source::Lfo(idx),
            },
            intensity,
        )),
        "intensity" => Some(ir::ModRoute::new(
            source,
            ir::ParamAddr::RouteIntensity {
                of: ir::Source::Lfo(idx),
            },
            intensity,
        )),
        "loopStart" => Some(ir::ModRoute::new(
            source,
            ir::ParamAddr::LoopShift { length: false },
            intensity,
        )),
        "loopLength" => Some(ir::ModRoute::new(
            source,
            ir::ParamAddr::LoopShift { length: true },
            intensity,
        )),
        "playPos" => Some(ir::ModRoute::new(
            source,
            ir::ParamAddr::SampleStart,
            intensity,
        )),
        _ => crate::wavetable::target(param)
            .map(|value| ir::ModRoute::new(source, ir::ParamAddr::Wavetable(value), intensity)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;

    #[test]
    fn modulation_targets_cover_the_kontakt_813_snapshot() {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../../docs/parity/snapshots/modulation-targets.tsv");
        // anti-slop:allow-silent-return optional local parity snapshot (absent in public mirror)
        let Ok(tsv) = std::fs::read_to_string(&path) else {
            return;
        };
        let by_param: std::collections::HashMap<&str, &TargetDesc> =
            TARGETS.iter().map(|d| (d.param, d)).collect();
        let mut seen = BTreeSet::new();
        for line in tsv.lines().skip(1) {
            let mut cols = line.split('\t');
            let Some(id_raw) = cols.next() else {
                continue;
            };
            let Some(param) = cols.next() else {
                continue;
            };
            if param == "UNREGISTERED" || id_raw == "OTHER" {
                continue;
            }
            let Ok(id) = id_raw.parse::<u16>() else {
                continue;
            };
            let notes = cols.nth(1).unwrap_or("");
            assert!(seen.insert(id), "duplicate target id {id}");
            let desc = by_param.get(param).copied();
            assert!(desc.is_some(), "missing target {id} ({param})");
            if let Some(desc) = desc {
                assert_eq!(desc.id, id, "id mismatch for {param}");
                let expected_signed = if param == "filterQ" {
                    false
                } else {
                    notes.contains("need_uni=0")
                };
                assert_eq!(
                    desc.signed, expected_signed,
                    "polarity mismatch for {param}"
                );
            }
        }
        assert_eq!(seen.len(), TARGETS.len(), "extra entries outside snapshot");
    }

    #[test]
    fn new_slot_and_send_targets_produce_expected_ir_routes() {
        let eq = slot_route(ir::Source::Velocity, 2, "sslgeq_lmf_gain", 0.5);
        assert!(eq.is_some());
        if let Some(eq) = eq {
            assert_eq!(eq.target, ir::ParamAddr::EqBandGain { insert: 2, band: 1 });
            assert_eq!(eq.depth, 20.0);
            assert_eq!(eq.law, ir::RouteLaw::Clamp(20.0));
        }

        let bw = slot_route(ir::Source::Constant, 0, "eqBandWidth2", 0.5);
        assert_eq!(
            bw.map(|r| r.target),
            Some(ir::ParamAddr::EffectParam {
                insert: 0,
                param: ir::EffectParam::BellQ(1)
            })
        );

        let fb = slot_route(ir::Source::Lfo(0), 1, "filterFeedback", 0.25);
        assert_eq!(
            fb.map(|r| r.target),
            Some(ir::ParamAddr::FilterResonance { insert: 1 })
        );

        let send = bus_route(ir::Source::Velocity, "sendLevel3", 0.8);
        assert_eq!(
            send.map(|r| (r.target, r.law)),
            Some((ir::ParamAddr::BusSend { send: 3 }, ir::RouteLaw::Unipolar))
        );
    }
}
