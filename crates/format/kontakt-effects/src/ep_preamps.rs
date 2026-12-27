//! EP Preamps (module `0x6c`, saved v`0x10..=0x11`, `$EFFECT_TYPE_EPP` = 58)
//! onto [`ir::AmpStack`].
//!
//! Binary layout (`k-amps-a-epp.md` + native schema): 8 direct `f32` knobs,
//! a 13-byte sync block (`3 * f32, bool`), 1 `bool` (`mono`), 4 `i32` mode enums
//! (`drive_mode 0..=4`, `eq_mode 0..=5`, `tremolo_mode 0..=6`, `tremolo_wave 0..=4`),
//! plus 4 trailing flags in v`0x11`.

use kontra_ir as ir;

use crate::module::{
    Cursor, KNOBS, MixMode, Module, RAW_LAW, UNIT_LAW, eq_db, ids, knob_row, unit,
};

/// Saved state of EP Preamps (`0x6c`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct EpPreamps {
    /// Direct float slots `+0x08..+0x28` (drive, EQ bands, tremolo depth/width).
    pub knobs: [f32; 8],
    /// Nested sync rate beat factor (`< 0` when free-running).
    pub trem_rate_unit_beats: f32,
    /// Free-running tremolo rate (`0..=1`, mapping `0.01..=20.0` Hz).
    pub trem_rate: f32,
    pub trem_sync_unk: f32,
    pub trem_sync_flag: bool,
    pub mono: bool,
    pub drive_mode: i32,
    pub eq_mode: i32,
    pub tremolo_mode: i32,
    pub tremolo_wave: i32,
    pub extra_flags: [bool; 4],
}

pub const INIT: EpPreamps = EpPreamps {
    knobs: [0.5; 8],
    trem_rate_unit_beats: -1.0,
    trem_rate: 0.5,
    trem_sync_unk: 0.0,
    trem_sync_flag: false,
    mono: false,
    drive_mode: 0,
    eq_mode: 0,
    tremolo_mode: 0,
    tremolo_wave: 0,
    extra_flags: [false; 4],
};

/// Decodes a saved `0x6c` record (`v0x10` = 62 bytes, `v0x11` = 66 bytes).
#[must_use]
pub fn saved(version: u16, public: &[u8]) -> Option<EpPreamps> {
    if !matches!(version, 0x10 | 0x11) {
        return None;
    }
    let mut cur = Cursor::new(public);
    let mut knobs = [0.0f32; 8];
    for slot in &mut knobs {
        *slot = cur.f32()?;
    }
    let trem_rate_unit_beats = cur.f32()?;
    let trem_rate = cur.f32()?;
    let trem_sync_unk = cur.f32()?;
    let trem_sync_flag = cur.bool()?;
    let mono = cur.bool()?;
    let drive_mode = cur.i32()?;
    let eq_mode = cur.i32()?;
    let tremolo_mode = cur.i32()?;
    let tremolo_wave = cur.i32()?;
    let extra_flags = if version >= 0x11 {
        [cur.bool()?, cur.bool()?, cur.bool()?, cur.bool()?]
    } else {
        [false; 4]
    };
    Some(EpPreamps {
        knobs,
        trem_rate_unit_beats,
        trem_rate,
        trem_sync_unk,
        trem_sync_flag,
        mono,
        drive_mode,
        eq_mode,
        tremolo_mode,
        tremolo_wave,
        extra_flags,
    })
}

/// Dedicated IR settings for `e`.
#[must_use]
pub fn effect(e: EpPreamps) -> ir::EpPreamps {
    let drive_mode = e.drive_mode.clamp(0, 4);
    let eq_mode = e.eq_mode.clamp(0, 5) as u8;
    let trem_mode = e.tremolo_mode.clamp(0, 6) as u8;
    let trem_wave = e.tremolo_wave.clamp(0, 4) as u8;
    let model = match drive_mode {
        2 => ir::EpPreampModel::Mk1,
        3 => ir::EpPreampModel::Wurli,
        4 => ir::EpPreampModel::Tube,
        _ => ir::EpPreampModel::Suitcase,
    };
    let eq_active = eq_mode != 0;
    let trem_rate = if e.trem_sync_flag && e.trem_rate_unit_beats > 0.0 {
        ir::Rate::Beats(e.trem_rate_unit_beats)
    } else {
        ir::Rate::Hz(0.3 * (15.0f32 / 0.3).powf(unit(e.trem_rate)))
    };
    ir::EpPreamps {
        model,
        trem_rate,
        eq_mode,
        trem_mode,
        trem_wave,
        drive: if drive_mode == 0 {
            0.0
        } else {
            unit(e.knobs[0])
        },
        bass_db: if eq_active {
            eq_db(e.knobs[1], 10.0)
        } else {
            0.0
        },
        mid_db: if eq_active {
            eq_db(e.knobs[2], 10.0)
        } else {
            0.0
        },
        treble_db: if eq_active {
            eq_db(e.knobs[3], 10.0)
        } else {
            0.0
        },
        passive_bass_db: if eq_active {
            eq_db(e.knobs[4], 10.0)
        } else {
            0.0
        },
        brilliant_db: if eq_active {
            eq_db(e.knobs[5], 10.0)
        } else {
            0.0
        },
        trem_depth: if trem_mode != 0 {
            unit(e.knobs[6])
        } else {
            0.0
        },
        trem_width: unit(e.knobs[7]),
        output_db: 0.0,
        stereo_pan: matches!(trem_mode, 2 | 4 | 6),
        mono: e.mono,
    }
}

pub static MODULE: Module = Module {
    id: ids::EP_PREAMPS,
    module_id: 0x6c,
    versions: (0x10, 0x11),
    name: "EP Preamps",
    script_type: 58,
    mix: MixMode::InPlace,
    knobs: KNOBS.split_at(15).0,
    build: |v| {
        let &[
            k0,
            k1,
            k2,
            k3,
            k4,
            k5,
            k6,
            k7,
            trem_rate,
            trem_unit,
            mono,
            drive_mode,
            eq_mode,
            trem_mode,
            trem_wave,
        ] = v
        else {
            return None;
        };
        let s = EpPreamps {
            knobs: [k0, k1, k2, k3, k4, k5, k6, k7],
            trem_rate_unit_beats: if trem_unit >= 0.0 { trem_unit } else { -1.0 },
            trem_rate,
            trem_sync_unk: 0.0,
            trem_sync_flag: trem_unit >= 0.0,
            mono: mono > 0.5,
            drive_mode: drive_mode.round() as i32,
            eq_mode: eq_mode.round() as i32,
            tremolo_mode: trem_mode.round() as i32,
            tremolo_wave: trem_wave.round() as i32,
            extra_flags: [false; 4],
        };
        Some(ir::EffectKind::EpPreamps(effect(s)))
    },
};

/// Knob model for a decoded `EP Preamps` state.
#[must_use]
pub fn model(s: EpPreamps) -> ir::KnobModel {
    let [k0, k1, k2, k3, k4, k5, k6, k7] = s.knobs;
    let unit_val = if s.trem_sync_flag {
        s.trem_rate_unit_beats
    } else {
        -1.0
    };
    MODULE.knob_model(&[
        k0,
        k1,
        k2,
        k3,
        k4,
        k5,
        k6,
        k7,
        s.trem_rate,
        unit_val,
        f32::from(u8::from(s.mono)),
        s.drive_mode as f32,
        s.eq_mode as f32,
        s.tremolo_mode as f32,
        s.tremolo_wave as f32,
    ])
}

/// Fresh [`ir::SlotType`] for script loading.
#[must_use]
pub fn slot_type() -> ir::SlotType {
    MODULE.slot_type_model(model(INIT))
}

/// KSP `$ENGINE_PAR_EPP_*` knob laws covering all 18 EP Preamps parameters.
#[must_use]
pub fn rows() -> Vec<(&'static str, ir::KnobTarget, ir::Law)> {
    vec![
        knob_row("$ENGINE_PAR_EPP_DRIVE", 0, UNIT_LAW),
        knob_row("$ENGINE_PAR_EPP_EQ_BASS", 1, UNIT_LAW),
        knob_row("$ENGINE_PAR_EPP_EQ_MID", 2, UNIT_LAW),
        knob_row("$ENGINE_PAR_EPP_EQ_TREBLE", 3, UNIT_LAW),
        knob_row("$ENGINE_PAR_EPP_PASSIVE_BASS", 4, UNIT_LAW),
        // Electric-C switches share the EQ knob bank in hardware mode `ELECTRIC_C`.
        knob_row("$ENGINE_PAR_EPP_ELECTRIC_C_SOFT", 1, UNIT_LAW),
        knob_row("$ENGINE_PAR_EPP_ELECTRIC_C_MEDIUM", 2, UNIT_LAW),
        knob_row("$ENGINE_PAR_EPP_ELECTRIC_C_TREBLE", 3, UNIT_LAW),
        knob_row("$ENGINE_PAR_EPP_ELECTRIC_C_BRILLIANT", 5, UNIT_LAW),
        knob_row("$ENGINE_PAR_EPP_TREMOLO_AMOUNT", 6, UNIT_LAW),
        knob_row("$ENGINE_PAR_EPP_TREMOLO_WIDTH", 7, UNIT_LAW),
        knob_row("$ENGINE_PAR_EPP_TREMOLO_RATE", 8, UNIT_LAW),
        knob_row("$ENGINE_PAR_EPP_TREMOLO_RATE_UNIT", 9, RAW_LAW),
        knob_row("$ENGINE_PAR_EPP_MONO", 10, RAW_LAW),
        knob_row("$ENGINE_PAR_EPP_DRIVE_MODE", 11, RAW_LAW),
        knob_row("$ENGINE_PAR_EPP_EQ_MODE", 12, RAW_LAW),
        knob_row("$ENGINE_PAR_EPP_TREMOLO_MODE", 13, RAW_LAW),
        knob_row("$ENGINE_PAR_EPP_TREMOLO_WAVE", 14, RAW_LAW),
    ]
}
