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
    /// Group/bus send level (`sendLevel0..7`).
    Send {
        index: u8,
    },
    /// Sidechain bus or program level (`scLevelB00..15`, `scLevelPGM`).
    Sidechain,
    /// Target whose exact DSP/IR parameter requires a Wave 3 `model/ir` addition.
    NeedsIr(&'static str),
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
    (17, "formantShift", true, NeedsIr("ToneMachine formant shift")),
    (18, "overlap", true, NeedsIr("Time/Tone grain overlap")),
    (19, "grainSize", true, NeedsIr("TimeMachine Pro/Legacy grain size")),
    (21, "grainSpeed", true, NeedsIr("Time/Beat grain speed")),
    (176, "playPos", true, Voice),
    (177, "playDirection", false, NeedsIr("sample playback direction")),
    (180, "startPhase", false, Voice),
    // Modulators (AHDSR, DBD, FM7, LFO, StepMod)
    (25, "intensity", false, Modulator),
    (26, "frequency", true, Modulator),
    (27, "pulseWidth", true, NeedsIr("LFO pulse width modulation")),
    (184, "ahdsr_attack", false, Modulator),
    (185, "ahdsr_hold", false, Modulator),
    (186, "ahdsr_decay", false, Modulator),
    (187, "ahdsr_release", false, Modulator),
    (189, "ahdsr_sustain", false, Modulator),
    (191, "dbd_decay1", false, NeedsIr("DBD envelope decay 1 modulation")),
    (192, "dbd_decay2", false, NeedsIr("DBD envelope decay 2 modulation")),
    (194, "dbd_break", true, NeedsIr("DBD envelope break level modulation")),
    (196, "fm7_level1", false, NeedsIr("Flex/FM7 stage 1 level modulation")),
    (197, "fm7_level2", false, NeedsIr("Flex/FM7 stage 2 level modulation")),
    (198, "fm7_level3", false, NeedsIr("Flex/FM7 stage 3 level modulation")),
    (199, "fm7_level4", false, NeedsIr("Flex/FM7 stage 4 level modulation")),
    (200, "fm7_level5", false, NeedsIr("Flex/FM7 stage 5 level modulation")),
    (201, "fm7_level6", false, NeedsIr("Flex/FM7 stage 6 level modulation")),
    (202, "fm7_level7", false, NeedsIr("Flex/FM7 stage 7 level modulation")),
    (203, "fm7_level8", false, NeedsIr("Flex/FM7 stage 8 level modulation")),
    (206, "fm7_time1", false, NeedsIr("Flex/FM7 stage 1 time modulation")),
    (207, "fm7_time2", false, NeedsIr("Flex/FM7 stage 2 time modulation")),
    (208, "fm7_time3", false, NeedsIr("Flex/FM7 stage 3 time modulation")),
    (209, "fm7_time4", false, NeedsIr("Flex/FM7 stage 4 time modulation")),
    (210, "fm7_time5", false, NeedsIr("Flex/FM7 stage 5 time modulation")),
    (211, "fm7_time6", false, NeedsIr("Flex/FM7 stage 6 time modulation")),
    (212, "fm7_time7", false, NeedsIr("Flex/FM7 stage 7 time modulation")),
    (213, "fm7_time8", false, NeedsIr("Flex/FM7 stage 8 time modulation")),
    (216, "fm7_slope1", true, NeedsIr("Flex/FM7 stage 1 slope modulation")),
    (217, "fm7_slope2", true, NeedsIr("Flex/FM7 stage 2 slope modulation")),
    (218, "fm7_slope3", true, NeedsIr("Flex/FM7 stage 3 slope modulation")),
    (219, "fm7_slope4", true, NeedsIr("Flex/FM7 stage 4 slope modulation")),
    (220, "fm7_slope5", true, NeedsIr("Flex/FM7 stage 5 slope modulation")),
    (221, "fm7_slope6", true, NeedsIr("Flex/FM7 stage 6 slope modulation")),
    (222, "fm7_slope7", true, NeedsIr("Flex/FM7 stage 7 slope modulation")),
    (223, "fm7_slope8", true, NeedsIr("Flex/FM7 stage 8 slope modulation")),
    (141, "arp32step_v1", true, NeedsIr("StepMod step 1 amplitude modulation")),
    (142, "arp32step_v2", true, NeedsIr("StepMod step 2 amplitude modulation")),
    (143, "arp32step_v3", true, NeedsIr("StepMod step 3 amplitude modulation")),
    (144, "arp32step_v4", true, NeedsIr("StepMod step 4 amplitude modulation")),
    (145, "arp32step_v5", true, NeedsIr("StepMod step 5 amplitude modulation")),
    (146, "arp32step_v6", true, NeedsIr("StepMod step 6 amplitude modulation")),
    (147, "arp32step_v7", true, NeedsIr("StepMod step 7 amplitude modulation")),
    (148, "arp32step_v8", true, NeedsIr("StepMod step 8 amplitude modulation")),
    (149, "arp32step_v9", true, NeedsIr("StepMod step 9 amplitude modulation")),
    (150, "arp32step_v10", true, NeedsIr("StepMod step 10 amplitude modulation")),
    (151, "arp32step_v11", true, NeedsIr("StepMod step 11 amplitude modulation")),
    (152, "arp32step_v12", true, NeedsIr("StepMod step 12 amplitude modulation")),
    (153, "arp32step_v13", true, NeedsIr("StepMod step 13 amplitude modulation")),
    (154, "arp32step_v14", true, NeedsIr("StepMod step 14 amplitude modulation")),
    (155, "arp32step_v15", true, NeedsIr("StepMod step 15 amplitude modulation")),
    (156, "arp32step_v16", true, NeedsIr("StepMod step 16 amplitude modulation")),
    (157, "arp32step_v17", true, NeedsIr("StepMod step 17 amplitude modulation")),
    (158, "arp32step_v18", true, NeedsIr("StepMod step 18 amplitude modulation")),
    (159, "arp32step_v19", true, NeedsIr("StepMod step 19 amplitude modulation")),
    (160, "arp32step_v20", true, NeedsIr("StepMod step 20 amplitude modulation")),
    (161, "arp32step_v21", true, NeedsIr("StepMod step 21 amplitude modulation")),
    (162, "arp32step_v22", true, NeedsIr("StepMod step 22 amplitude modulation")),
    (163, "arp32step_v23", true, NeedsIr("StepMod step 23 amplitude modulation")),
    (164, "arp32step_v24", true, NeedsIr("StepMod step 24 amplitude modulation")),
    (165, "arp32step_v25", true, NeedsIr("StepMod step 25 amplitude modulation")),
    (166, "arp32step_v26", true, NeedsIr("StepMod step 26 amplitude modulation")),
    (167, "arp32step_v27", true, NeedsIr("StepMod step 27 amplitude modulation")),
    (168, "arp32step_v28", true, NeedsIr("StepMod step 28 amplitude modulation")),
    (169, "arp32step_v29", true, NeedsIr("StepMod step 29 amplitude modulation")),
    (170, "arp32step_v30", true, NeedsIr("StepMod step 30 amplitude modulation")),
    (171, "arp32step_v31", true, NeedsIr("StepMod step 31 amplitude modulation")),
    (244, "legacyAddIntensity", false, NeedsIr("legacy additive intensity")),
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
    (57, "resoLP", true, FilterResonance),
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
    (113, "sendLevel0", false, Send { index: 0 }),
    (114, "sendLevel1", false, Send { index: 1 }),
    (115, "sendLevel2", false, Send { index: 2 }),
    (116, "sendLevel3", false, Send { index: 3 }),
    (117, "sendLevel4", false, Send { index: 4 }),
    (118, "sendLevel5", false, Send { index: 5 }),
    (119, "sendLevel6", false, Send { index: 6 }),
    (120, "sendLevel7", false, Send { index: 7 }),
    (121, "scLevelB00", false, Sidechain),
    (122, "scLevelB01", false, Sidechain),
    (123, "scLevelB02", false, Sidechain),
    (124, "scLevelB03", false, Sidechain),
    (125, "scLevelB04", false, Sidechain),
    (126, "scLevelB05", false, Sidechain),
    (127, "scLevelB06", false, Sidechain),
    (128, "scLevelB07", false, Sidechain),
    (129, "scLevelB08", false, Sidechain),
    (130, "scLevelB09", false, Sidechain),
    (131, "scLevelB10", false, Sidechain),
    (132, "scLevelB11", false, Sidechain),
    (133, "scLevelB12", false, Sidechain),
    (134, "scLevelB13", false, Sidechain),
    (135, "scLevelB14", false, Sidechain),
    (136, "scLevelB15", false, Sidechain),
    (137, "scLevelPGM", false, Sidechain),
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
        TargetKind::Voice
        | TargetKind::Wavetable
        | TargetKind::Modulator
        | TargetKind::Send { .. }
        | TargetKind::Sidechain
        | TargetKind::NeedsIr(_) => None,
    }
}

/// Routes a slotless target covered by `modulation::TARGETS` (such as `sendLevel0..7`).
pub(crate) fn bus_route(source: ir::Source, param: &str, intensity: f32) -> Option<ir::ModRoute> {
    if matches!(source, ir::Source::HeldTime { .. }) {
        return None;
    }
    match describe(param)?.kind {
        TargetKind::Send { index } => Some(
            ir::ModRoute::new(source, ir::ParamAddr::BusSend { send: index }, intensity)
                .law(ir::RouteLaw::Unipolar),
        ),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;

    #[test]
    fn modulation_targets_cover_the_kontakt_813_snapshot() {
        let tsv = include_str!("../../../../docs/parity/snapshots/modulation-targets.tsv");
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
