//! A group's source-module `$ENGINE_PAR_*` controls and saved binary source-mode
//! parameter decoder (Tone Machine, Time Machine 1/2/Pro, Beat Machine `ZoneSlices`,
//! S1200, and MP60).
//!
//! Measured on the reference 8.13 (2026-11-25, `disp_sweep.py` `GET`/`AT`
//! on one group per source mode, `tm_sweep.py` for the saved fields):
//! a control the group's mode lacks reads 0 and drops a set; the mode, the
//! switches and the interpolation quality are on every group.

use kontra_ir as ir;
use ni_file::kontakt::objects::{BParSrcMode, GroupParams, SourceValue, ZoneSlices};

/// The `$NI_SOURCE_MODE_*` value of each saved mode: Sampler, Tone Machine,
/// Time Machine 1, DFD, Beat Machine, Time Machine 2, S1200, MP60, Time
/// Machine Pro, Wavetable (saved and read back, sweeps/srcmodes.nki).
const KSP_MODE: [i32; 10] = [0, 1, 3, 4, 5, 6, 7, 8, 9, 2];

/// Internal group-held slot carrying saved source-mode metadata with no KSP key
/// (must match `kontra_behaviour::source_mode::SOURCE_META_SLOT`).
const SOURCE_META_SLOT: i8 = -2;
/// Internal group-held slot carrying Beat Machine slice starts
/// (must match `kontra_behaviour::source_mode::BEAT_SLICE_SLOT`).
const BEAT_SLICE_SLOT: i8 = -3;
/// Internal group-held slot closing one zone's Beat Machine slice run
/// (must match `kontra_behaviour::source_mode::BEAT_SLICE_END_SLOT`).
const BEAT_SLICE_END_SLOT: i8 = -4;
/// Maximum Beat Machine slices forwarded per zone
/// (must match `kontra_voice::MAX_BEAT_SLICES`).
const MAX_ENCODED_BEAT_SLICES: usize = 256;

const META_STANDARD_LAGRANGE: u32 = ir::held_key("SRC_META_STANDARD_LAGRANGE");
const META_SAVED_SPEED: u32 = ir::held_key("SRC_META_SAVED_SPEED");
const META_TM2_GRAIN_MS: u32 = ir::held_key("SRC_META_TM2_GRAIN_MS");
const META_TM2_TRANSIENT_COPY: u32 = ir::held_key("SRC_META_TM2_TRANSIENT_COPY");
const META_TMPRO_HQ: u32 = ir::held_key("SRC_META_TMPRO_HQ");
const META_TONE_DC_FILTER: u32 = ir::held_key("SRC_META_TONE_DC_FILTER");
const META_SLICE_GATE_SYNC: u32 = ir::held_key("SRC_META_SLICE_GATE_SYNC");

/// One decoded Beat Machine slice segment extracted from `ZoneSlices` (`0x35`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct DecodedSlice {
    pub start_frame: u64,
    pub end_frame: u64,
    pub beat_offset: f64,
}

/// Complete decoded source-mode parameters from `BParSrcMode` + optional `ZoneSlices`.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct DecodedSourceMode {
    pub raw_mode: u32,
    pub ksp_mode: i32,
    pub speed_ratio: f32,
    /// Absolute (0), a standard beat division, or an unrepresented sync setting.
    pub speed_unit: Option<i32>,
    pub legato: bool,
    pub smooth: f32,
    pub formant: f32,
    pub grain_ms: f32,
    pub tm2_transient_copy: bool,
    pub tm2_grain_size: f32,
    pub tmpro_hq: bool,
    pub tmpro_keep_formants: bool,
    pub tmpro_formant_shift: f32,
    pub tmpro_envelope_order: f32,
    pub tone_dc_filter: bool,
    pub slice_attack_ms: f32,
    pub slice_release_ms: f32,
    pub slice_gate_sync: bool,
    pub slices: Vec<DecodedSlice>,
    pub s1200_filter_mode: u8,
    pub mp60_mode: bool,
}

fn find_field(record: &BParSrcMode, name: &str) -> Option<SourceValue> {
    record
        .fields
        .iter()
        .find(|f| f.name == name)
        .map(|f| f.value)
}

fn get_float(record: &BParSrcMode, name: &str) -> Option<f32> {
    match find_field(record, name) {
        Some(SourceValue::Float(v)) if v.is_finite() => Some(v),
        _ => None,
    }
}

fn get_flag(record: &BParSrcMode, name: &str) -> Option<bool> {
    match find_field(record, name) {
        Some(SourceValue::Flag(v)) => Some(v),
        _ => None,
    }
}

fn get_int(record: &BParSrcMode, name: &str) -> Option<u32> {
    match find_field(record, name) {
        Some(SourceValue::Integer(v)) => Some(v),
        _ => None,
    }
}

/// Converts a saved `ZoneSlices` (`0x35`) chunk into ordered tempo-synced slice markers.
pub(crate) fn decode_zone_slices(
    slices: &ZoneSlices,
    sample_rate: u32,
    original_bpm: f64,
) -> Vec<DecodedSlice> {
    if slices.markers.len() < 2 {
        return Vec::new();
    }
    let sr = f64::from(sample_rate.max(1));
    let bpm = original_bpm.clamp(20.0, 300.0);
    let mut out = Vec::with_capacity(slices.markers.len() - 1);
    for &[a, b] in slices.markers.array_windows::<2>() {
        let start = u64::from(a.frame);
        let end = u64::from(b.frame).max(start);
        let beat_offset = (start as f64 / sr) * (bpm / 60.0);
        out.push(DecodedSlice {
            start_frame: start,
            end_frame: end,
            beat_offset,
        });
    }
    out
}

/// `$NI_SYNC_UNIT_ZONE`.
const SPEED_UNIT_ZONE: i32 = 22;

/// The tempo a zone's sample was recorded at. The zone saves its time
/// signature and, as a float, how many bars the whole sample lasts (a trimmed
/// zone still saves the whole sample's bars).
pub(crate) fn zone_tempo(private: &[u8], frames: u64, rate: u32) -> Option<f32> {
    let &[beats, division] = private.get(10..12)? else {
        return None;
    };
    let bars = f32::from_le_bytes(private.get(12..16)?.try_into().ok()?);
    if beats == 0 || division == 0 || frames == 0 || rate == 0 || !bars.is_finite() {
        return None;
    }
    let quarters = f64::from(bars) * f64::from(beats) * 4.0 / f64::from(division);
    let tempo = quarters * 60.0 * f64::from(rate) / frames as f64;
    (1.0..=10_000.0).contains(&tempo).then_some(tempo as f32)
}

fn time_machine_unit(record: &BParSrcMode) -> Option<i32> {
    // Zone wins even when a previous division remains.
    if get_flag(record, "common_flag_16") == Some(true) {
        return Some(SPEED_UNIT_ZONE);
    }
    let beats = get_float(record, "timing_value");
    let unit = get_float(record, "timing_unit");
    if beats.is_none_or(|b| b <= 0.0) && unit.unwrap_or_default() == 0.0 {
        return Some(0);
    }
    // Every measured standard division sets +21 to 1. Older records only
    // contain +17. Don't guess a division for conflicting or scaled fields.
    if record.version >= 0x102 && unit != Some(1.0) {
        return None;
    }
    let index = crate::psyche::beats_to_sync_unit(beats);
    (index != 0).then_some(index)
}

fn decode_speed(record: &BParSrcMode) -> (f32, Option<i32>) {
    // Kontakt 8.13 SPEED writes change only the ratio at +7 for Time Machine
    // 1, 2 and Pro. SPEED_UNIT changes +17/+21 or the Zone flag at +16.
    // Zero is a valid speed.
    if matches!(record.mode, 2 | 5 | 8) {
        let speed = get_float(record, "common_float_7")
            .filter(|v| (0.0..=8.0).contains(v))
            .unwrap_or(1.0);
        return (speed, time_machine_unit(record));
    }
    // Keep the existing Tone Machine and Beat Machine timing interpretation.
    let tempo_sync = get_flag(record, "timing_flag").unwrap_or(false);
    let raw = if tempo_sync {
        get_float(record, "timing_value").or_else(|| get_float(record, "timing_free"))
    } else {
        get_float(record, "timing_free").or_else(|| get_float(record, "timing_value"))
    };
    let speed = raw
        .map(|v| {
            // Handle both normalized ratio (0.05..=8.0) and percentage encoding (5..=800).
            if v > 10.0 {
                (v * 0.01).clamp(0.05, 8.0)
            } else if v > 0.0 {
                v.clamp(0.05, 8.0)
            } else {
                1.0
            }
        })
        .unwrap_or(1.0);
    (speed, Some(0))
}

/// Decodes all saved source-mode parameters from `record`, `params`, and optional
/// `ZoneSlices` (`0x35`).
pub(crate) fn decode_source_mode(
    record: &BParSrcMode,
    _params: &GroupParams,
    zone_slices: Option<&ZoneSlices>,
    sample_rate: u32,
    original_bpm: f64,
) -> DecodedSourceMode {
    let (speed_ratio, speed_unit) = decode_speed(record);
    let ksp_mode = KSP_MODE.get(record.mode as usize).copied().unwrap_or(0);
    let legato = get_flag(record, "common_flag_11").unwrap_or(false);

    let smooth = get_float(record, "machine_float_1")
        .unwrap_or(0.5)
        .clamp(0.0, 1.0);
    let formant = if record.mode == 1 {
        get_float(record, "machine_float_2")
            .unwrap_or(0.0)
            .clamp(-1.0, 1.0)
    } else {
        0.0
    };
    let grain_ms = if record.mode == 2 {
        get_float(record, "machine_float_2")
            .unwrap_or(32.0)
            .clamp(4.0, 200.0)
    } else {
        32.0
    };
    let tone_dc_filter = if record.mode == 1 {
        get_flag(record, "machine_flag").unwrap_or(true)
    } else {
        false
    };

    // Time Machine 2 (mode 5): `dfd_flag` = Transient Copy, `dfd_integer_1` = Grain Size selector.
    let tm2_transient_copy = if record.mode == 5 {
        get_flag(record, "dfd_flag").unwrap_or(true)
    } else {
        false
    };
    let tm2_grain_size = if record.mode == 5 {
        match get_int(record, "dfd_integer_1") {
            Some(0) => 12.0,
            Some(1) => 24.0,
            Some(2) => 42.0,
            Some(n) if n <= 200 => (n as f32).clamp(8.0, 160.0),
            _ => 32.0,
        }
    } else {
        32.0
    };

    // Time Machine Pro (mode 8): HQ, Keep Formants, Formant Shift, Envelope Order.
    let tmpro_hq = if record.mode == 8 {
        get_flag(record, "pro_flag_1").unwrap_or(true)
    } else {
        false
    };
    let tmpro_keep_formants = if record.mode == 8 {
        get_flag(record, "pro_flag_2").unwrap_or(true)
    } else {
        true
    };
    let tmpro_formant_shift = if record.mode == 8 {
        get_float(record, "pro_float_1")
            .unwrap_or(0.0)
            .clamp(-1.0, 1.0)
    } else {
        0.0
    };
    let tmpro_envelope_order = if record.mode == 8 {
        get_float(record, "pro_float_2")
            .unwrap_or(0.5)
            .clamp(0.0, 1.0)
    } else {
        0.5
    };

    // Beat Machine (mode 4): Slice Attack / Release / Gate Sync + ZoneSlices (0x35).
    let slice_attack_ms = if record.mode == 4 {
        get_float(record, "slice_float_1")
            .unwrap_or(0.5)
            .clamp(0.0, 250.0)
    } else {
        0.5
    };
    let slice_release_ms = if record.mode == 4 {
        get_float(record, "slice_float_2")
            .unwrap_or(15.0)
            .clamp(0.0, 500.0)
    } else {
        15.0
    };
    let slice_gate_sync = if record.mode == 4 {
        get_flag(record, "slice_flag_1").unwrap_or(true)
    } else {
        false
    };
    let slices = zone_slices
        .map(|zs| decode_zone_slices(zs, sample_rate, original_bpm))
        .unwrap_or_default();

    let s1200_filter_mode = s1200_filter_mode(record).unwrap_or(1).clamp(1, 5) as u8;
    let mp60_mode = record.mode == 7;

    DecodedSourceMode {
        raw_mode: record.mode,
        ksp_mode,
        speed_ratio,
        speed_unit,
        legato,
        smooth,
        formant,
        grain_ms,
        tm2_transient_copy,
        tm2_grain_size,
        tmpro_hq,
        tmpro_keep_formants,
        tmpro_formant_shift,
        tmpro_envelope_order,
        tone_dc_filter,
        slice_attack_ms,
        slice_release_ms,
        slice_gate_sync,
        slices,
        s1200_filter_mode,
        mp60_mode,
    }
}

/// Encodes saved source-mode parameters without direct KSP `$ENGINE_PAR_*` keys
/// into internal `SOURCE_META_SLOT` (`-2`) held entries for `kontra-behaviour`.
pub(crate) fn encode_source_meta(decoded: &DecodedSourceMode) -> Vec<(i8, u32, i32)> {
    let mut out = Vec::new();
    match decoded.raw_mode {
        1 => {
            out.push((
                SOURCE_META_SLOT,
                META_TONE_DC_FILTER,
                i32::from(decoded.tone_dc_filter),
            ));
        }
        4 => {
            let speed_micro =
                (f64::from(decoded.speed_ratio.clamp(0.05, 8.0)) * 1_000_000.0).round() as i32;
            out.push((SOURCE_META_SLOT, META_SAVED_SPEED, speed_micro));
            out.push((
                SOURCE_META_SLOT,
                META_SLICE_GATE_SYNC,
                i32::from(decoded.slice_gate_sync),
            ));
        }
        5 => {
            let grain_micro_ms =
                (f64::from(decoded.tm2_grain_size.clamp(4.0, 160.0)) * 1_000.0).round() as i32;
            out.push((SOURCE_META_SLOT, META_TM2_GRAIN_MS, grain_micro_ms));
            out.push((
                SOURCE_META_SLOT,
                META_TM2_TRANSIENT_COPY,
                i32::from(decoded.tm2_transient_copy),
            ));
        }
        8 => {
            out.push((SOURCE_META_SLOT, META_TMPRO_HQ, i32::from(decoded.tmpro_hq)));
        }
        _ => {}
    }
    out
}

/// Encodes decoded Beat Machine slices (`0x35`) into `BEAT_SLICE_SLOT` / `BEAT_SLICE_END_SLOT`
/// held entries, preserving up to 256 slices per zone with zero RT allocation.
pub(crate) fn encode_beat_slices(slices: &[DecodedSlice]) -> Vec<(i8, u32, i32)> {
    let count = slices.len().min(MAX_ENCODED_BEAT_SLICES);
    if count == 0 {
        return Vec::new();
    }
    let mut out = Vec::with_capacity(count + 1);
    let mut last_end = 0u32;
    for s in slices.iter().take(count) {
        let start = u32::try_from(s.start_frame).unwrap_or(u32::MAX);
        let end = u32::try_from(s.end_frame).unwrap_or(u32::MAX).max(start);
        let beat_micro = (s.beat_offset.max(0.0) * 1_000_000.0)
            .round()
            .clamp(0.0, i32::MAX as f64) as i32;
        out.push((BEAT_SLICE_SLOT, start, beat_micro));
        last_end = end;
    }
    out.push((
        BEAT_SLICE_END_SLOT,
        last_end,
        i32::try_from(count).unwrap_or(i32::MAX),
    ));
    out
}

/// Returns `true` if `held` marks this group as Beat Machine (`$NI_SOURCE_MODE_BEATMACHINE = 5`).
pub(crate) fn is_beat_machine_held(held: &[(i8, u32, i32)]) -> bool {
    let key = ir::held_key("$ENGINE_PAR_SOURCE_MODE");
    held.iter()
        .any(|&(slot, k, v)| slot == -1 && k == key && v == 5)
}

/// Script-visible source controls plus the Standard interpolation law.
/// The law survives live quality changes, including a return to Standard.
pub(crate) fn held(record: &BParSrcMode, params: &GroupParams) -> Vec<(i8, u32, i32)> {
    let float = |name: &str| get_float(record, name);
    let flag = |name: &str| get_flag(record, name).map(i32::from);
    // A bipolar control saved as −1..=1.
    let bipolar = |name: &str| float(name).map(|v| ir::unit_read((v + 1.0) * 0.5));
    // An exponential time saved in its unit: `(ln(y + 2) − c)·k`, the
    // inverse of the readout's `e^(x/k + c) − 2` (Grain, Slice Atk, Slice
    // Rel; [ref]).
    let time = |name: &str, c: f32, k: f32| {
        float(name).map(|y| ir::unit_read((((y + 2.0).ln() - c) * k).clamp(0.0, 1.0)))
    };
    let mut out = vec![
        (
            "$ENGINE_PAR_SOURCE_MODE",
            KSP_MODE.get(record.mode as usize).copied(),
        ),
        (
            "$ENGINE_PAR_HQI_MODE",
            Some(params.interp_quality.clamp(0, 2)),
        ),
        ("$ENGINE_PAR_TM_LEGATO", flag("common_flag_11")),
        // Saved by Time Machine Pro only; any other mode reads its fresh 1.
        (
            "$ENGINE_PAR_TMPRO_KEEP_FORMANTS",
            flag("pro_flag_2").or(Some(1)),
        ),
    ];
    // Tone Machine saves its formant, not its grain; Time Machine 1 the
    // reverse. The control not saved reads its fresh value.
    match record.mode {
        1 | 2 => out.extend([
            (
                "$ENGINE_PAR_SMOOTH",
                float("machine_float_1").map(ir::unit_read),
            ),
            (
                "$ENGINE_PAR_FORMANT",
                if record.mode == 1 {
                    bipolar("machine_float_2")
                } else {
                    Some(500_000)
                },
            ),
            (
                "$ENGINE_PAR_GRAIN_LENGTH",
                if record.mode == 2 {
                    time("machine_float_2", 0.832_909_1, 0.263_708_65)
                } else {
                    Some(328_721)
                },
            ),
        ]),
        4 => out.extend([
            (
                "$ENGINE_PAR_SLICE_ATTACK",
                time("slice_float_1", 0.717_839_8, 0.363_914_76),
            ),
            (
                "$ENGINE_PAR_SLICE_RELEASE",
                time("slice_float_2", 0.916_290_8, 0.297_585_8),
            ),
        ]),
        8 => out.extend([
            (
                "$ENGINE_PAR_ENVELOPE_ORDER",
                float("pro_float_2").map(ir::unit_read),
            ),
            ("$ENGINE_PAR_FORMANT_SHIFT", bipolar("pro_float_1")),
        ]),
        6 => out.extend([("$ENGINE_PAR_S1200_FILTER_MODE", s1200_filter_mode(record))]),
        _ => {}
    }
    out.into_iter()
        .filter_map(|(name, v)| Some((-1, ir::held_key(name), v?)))
        .chain([(SOURCE_META_SLOT, META_STANDARD_LAGRANGE, 1)])
        .collect()
}

fn s1200_filter_mode(record: &BParSrcMode) -> Option<i32> {
    let val = record
        .fields
        .iter()
        .find(|f| f.name == "common_enum_12")
        .and_then(|f| match f.value {
            SourceValue::Integer(v) => Some(v as i32),
            _ => None,
        });
    Some(val.map_or(1, |v| if v == 0 { 1 } else { v.clamp(1, 5) }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use ni_file::kontakt::objects::{SliceMarker as NiSliceMarker, SourceField};

    #[test]
    fn a_zones_tempo_comes_from_the_bars_its_whole_sample_lasts() {
        let saved = |beats, division, bars: f32| {
            let mut private = vec![0; 56];
            private[10] = beats;
            private[11] = division;
            private[12..16].copy_from_slice(&bars.to_le_bytes());
            private
        };
        // Two bars of 4/4 in 4 s are 8 quarter notes: 120.
        assert_eq!(zone_tempo(&saved(4, 4, 2.0), 176_400, 44_100), Some(120.0));
        // Two bars of 6/8 are 6 quarter notes.
        assert_eq!(zone_tempo(&saved(6, 8, 2.0), 176_400, 44_100), Some(90.0));
        for private in [
            saved(4, 4, 0.0),
            saved(4, 4, f32::NAN),
            saved(0, 0, 2.0),
            vec![0; 12],
        ] {
            assert_eq!(zone_tempo(&private, 176_400, 44_100), None);
        }
        assert_eq!(zone_tempo(&saved(4, 4, 2.0), 0, 44_100), None);
    }

    #[test]
    fn legacy_time_machine_triplet_needs_no_unit_field() {
        let record = BParSrcMode {
            version: 0x101,
            mode: 2,
            fields: vec![SourceField {
                offset: 17,
                name: "timing_value",
                value: SourceValue::Float(2.666_666_7),
            }],
            bytes: 0,
        };
        assert_eq!(time_machine_unit(&record), Some(6));
    }

    fn dummy_group_params() -> GroupParams {
        GroupParams {
            name: String::new(),
            volume: 1.0,
            pan: 0.0,
            tune: 1.0,
            key_tracking: true,
            reverse: false,
            release_trigger: false,
            release_trigger_note_monophonic: false,
            rls_trig_counter: 0,
            midi_channel: -1,
            voice_group_index: -1,
            fx_idx_amp_split_point: 0,
            muted: false,
            soloed: false,
            interp_quality: 1,
            start_criteria: ni_file::kontakt::objects::StartCriteriaList {
                mask: 0,
                items: Vec::new(),
                unknown_tail: Vec::new(),
            },
            unknown_tail: Vec::new(),
        }
    }

    #[test]
    fn standard_interpolation_law_is_independent_of_the_saved_quality() {
        let mut params = dummy_group_params();
        for mode in [0, 3] {
            let rec = BParSrcMode {
                version: 0x106,
                mode,
                fields: Vec::new(),
                bytes: 0,
            };
            for quality in 0..=2 {
                params.interp_quality = quality;
                let controls = held(&rec, &params);
                assert!(controls.contains(&(-1, ir::held_key("$ENGINE_PAR_HQI_MODE"), quality)));
                assert!(controls.contains(&(SOURCE_META_SLOT, META_STANDARD_LAGRANGE, 1)));
            }
        }
    }

    #[test]
    fn s1200_filter_mode_decodes_saved_enum_instead_of_hardcoding_zero() {
        for (saved, expected) in [(0u32, 1i32), (1, 1), (2, 2), (3, 3), (4, 4), (5, 5)] {
            let rec = BParSrcMode {
                version: 0x106,
                mode: 6,
                fields: vec![SourceField {
                    offset: 12,
                    name: "common_enum_12",
                    value: SourceValue::Integer(saved),
                }],
                bytes: 20,
            };
            assert_eq!(s1200_filter_mode(&rec), Some(expected), "saved={saved}");
        }
    }

    #[test]
    fn decodes_speed_tm2_transient_copy_tone_dc_filter_and_zone_slices() {
        let params = dummy_group_params();

        // Time Machine 2 (mode 5): saved speed=1.5, transient_copy=true, grain selector=2 (42 ms).
        let tm2 = BParSrcMode {
            version: 0x106,
            mode: 5,
            fields: vec![
                SourceField {
                    offset: 7,
                    name: "common_float_7",
                    value: SourceValue::Float(1.5),
                },
                SourceField {
                    offset: 25,
                    name: "timing_free",
                    value: SourceValue::Float(1.0),
                },
                SourceField {
                    offset: 8,
                    name: "dfd_flag",
                    value: SourceValue::Flag(true),
                },
                SourceField {
                    offset: 12,
                    name: "dfd_integer_1",
                    value: SourceValue::Integer(2),
                },
            ],
            bytes: 24,
        };
        let dec = decode_source_mode(&tm2, &params, None, 48_000, 120.0);
        assert_eq!(dec.ksp_mode, 6);
        assert!((dec.speed_ratio - 1.5).abs() < 1e-5);
        assert!(dec.tm2_transient_copy);
        assert!((dec.tm2_grain_size - 42.0).abs() < 1e-5);
        let h = held(&tm2, &params);
        assert!(
            h.iter()
                .any(|(_, k, v)| *k == ir::held_key("$ENGINE_PAR_SOURCE_MODE") && *v == 6)
        );

        // Tone Machine (mode 1): saved DC filter flag = true, formant = +0.5.
        let tone = BParSrcMode {
            version: 0x106,
            mode: 1,
            fields: vec![
                SourceField {
                    offset: 0,
                    name: "machine_float_1",
                    value: SourceValue::Float(0.6),
                },
                SourceField {
                    offset: 4,
                    name: "machine_float_2",
                    value: SourceValue::Float(0.5),
                },
                SourceField {
                    offset: 8,
                    name: "machine_flag",
                    value: SourceValue::Flag(true),
                },
            ],
            bytes: 16,
        };
        let dec_tone = decode_source_mode(&tone, &params, None, 48_000, 120.0);
        assert!(dec_tone.tone_dc_filter);
        assert!((dec_tone.formant - 0.5).abs() < 1e-5);

        // Beat Machine (mode 4) with ZoneSlices (0x35): 4 sixteenth-note slices at 120 BPM.
        let zs = ZoneSlices {
            selected: -1,
            length: Some(24_000),
            markers: [0, 6_000, 12_000, 18_000, 24_000]
                .into_iter()
                .map(|frame| NiSliceMarker {
                    frame,
                    frame_f32: frame as f32,
                    extra: 0,
                })
                .collect(),
        };
        let beat = BParSrcMode {
            version: 0x106,
            mode: 4,
            fields: vec![
                SourceField {
                    offset: 0,
                    name: "slice_float_1",
                    value: SourceValue::Float(2.0),
                },
                SourceField {
                    offset: 4,
                    name: "slice_float_2",
                    value: SourceValue::Float(25.0),
                },
                SourceField {
                    offset: 8,
                    name: "slice_flag_1",
                    value: SourceValue::Flag(true),
                },
            ],
            bytes: 16,
        };
        let dec_beat = decode_source_mode(&beat, &params, Some(&zs), 48_000, 120.0);
        assert_eq!(dec_beat.slices.len(), 4);
        assert_eq!(dec_beat.slices[2].start_frame, 12_000);
        assert!((dec_beat.slices[2].beat_offset - 0.5).abs() < 1e-6);
        assert!((dec_beat.slice_attack_ms - 2.0).abs() < 1e-5);
        assert!((dec_beat.slice_release_ms - 25.0).abs() < 1e-5);

        // Verify metadata & >64-slice Beat Machine encoding.
        let tm2_meta = encode_source_meta(&dec);
        assert!(tm2_meta.contains(&(SOURCE_META_SLOT, META_TM2_GRAIN_MS, 42_000)));
        assert!(tm2_meta.contains(&(SOURCE_META_SLOT, META_TM2_TRANSIENT_COPY, 1)));

        let tone_meta = encode_source_meta(&dec_tone);
        assert!(tone_meta.contains(&(SOURCE_META_SLOT, META_TONE_DC_FILTER, 1)));

        let tmpro = BParSrcMode {
            version: 0x106,
            mode: 8,
            fields: vec![SourceField {
                offset: 0,
                name: "pro_flag_1",
                value: SourceValue::Flag(false),
            }],
            bytes: 8,
        };
        let dec_tmpro = decode_source_mode(&tmpro, &params, None, 48_000, 120.0);
        assert!(!dec_tmpro.tmpro_hq);
        assert!(encode_source_meta(&dec_tmpro).contains(&(SOURCE_META_SLOT, META_TMPRO_HQ, 0)));

        let big_zs = ZoneSlices {
            selected: -1,
            length: Some(96 * 500),
            markers: (0..=96)
                .map(|i| NiSliceMarker {
                    frame: i * 500,
                    frame_f32: (i * 500) as f32,
                    extra: 0,
                })
                .collect(),
        };
        let big_slices = decode_zone_slices(&big_zs, 48_000, 120.0);
        assert_eq!(big_slices.len(), 96);
        let encoded = encode_beat_slices(&big_slices);
        assert_eq!(encoded.len(), 97);
        assert_eq!(encoded.last(), Some(&(BEAT_SLICE_END_SLOT, 96 * 500, 96)));
    }
}
