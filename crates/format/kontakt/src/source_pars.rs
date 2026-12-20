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
    pub tempo_sync: bool,
    pub sync_unit: f32,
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
#[allow(dead_code)]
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

/// Decodes saved `Speed` ratio (`0.05..=8.0`) and tempo-sync flag from `BParSrcMode`.
pub(crate) fn decode_speed(record: &BParSrcMode) -> (f32, bool, f32) {
    let tempo_sync = get_flag(record, "timing_flag").unwrap_or(false);
    let sync_unit = get_float(record, "timing_unit")
        .filter(|v| *v > 0.0)
        .unwrap_or(1.0);
    // In Kontakt's `BParSrcMode`, `timing_value` stores the saved Speed multiplier
    // (percentage/100 or linear ratio in 0.05..=8.0) and `timing_free` stores the
    // free-running fallback speed when tempo sync is disabled.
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
    (speed, tempo_sync, sync_unit)
}

/// Decodes all saved source-mode parameters from `record`, `params`, and optional
/// `ZoneSlices` (`0x35`).
#[allow(dead_code)]
pub(crate) fn decode_source_mode(
    record: &BParSrcMode,
    _params: &GroupParams,
    zone_slices: Option<&ZoneSlices>,
    sample_rate: u32,
    original_bpm: f64,
) -> DecodedSourceMode {
    let (speed_ratio, tempo_sync, sync_unit) = decode_speed(record);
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
        tempo_sync,
        sync_unit,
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

/// What a script reads of `group`'s source controls: `(−1, key, value)`.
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
    // Saved quality 0 is the native player's interpolation (Hermite).
    // Writing an explicit HQI_MODE 0 selects the 2-point linear path and
    // audibly dulls the high end of some libraries.
    if params.interp_quality > 0 {
        out.push((
            "$ENGINE_PAR_HQI_MODE",
            Some(params.interp_quality.clamp(0, 2)),
        ));
    }
    out.into_iter()
        .filter_map(|(name, v)| Some((-1, ir::held_key(name), v?)))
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
    fn saved_quality_zero_keeps_the_native_interpolator() {
        let rec = BParSrcMode {
            version: 0x106,
            mode: 0,
            fields: Vec::new(),
            bytes: 0,
        };
        let mut params = dummy_group_params();
        params.interp_quality = 0;
        let entries = held(&rec, &params);
        assert!(
            !entries
                .iter()
                .any(|(_, key, _)| *key == ir::held_key("$ENGINE_PAR_HQI_MODE")),
            "quality 0 must not force the explicit linear HQI path"
        );
        params.interp_quality = 2;
        let entries = held(&rec, &params);
        assert!(entries.iter().any(|(_, key, value)| {
            *key == ir::held_key("$ENGINE_PAR_HQI_MODE") && *value == 2
        }));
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
                    offset: 0,
                    name: "timing_free",
                    value: SourceValue::Float(1.5),
                },
                SourceField {
                    offset: 4,
                    name: "timing_flag",
                    value: SourceValue::Flag(false),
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
    }
}
