//! EP Preamps (module `0x6c`, saved v`0x10..=0x11`, `$EFFECT_TYPE_EPP` = 58)
//! onto [`ir::AmpStack`].
//!
//! Binary layout (`k-amps-a-epp.md` + native schema): 8 direct `f32` knobs,
//! a 13-byte sync block (`3 * f32, bool`), 1 `bool` (`mono`), 4 `i32` mode enums
//! (`drive_mode 0..=4`, `eq_mode 0..=5`, `tremolo_mode 0..=6`, `tremolo_wave 0..=4`),
//! plus 4 trailing flags in v`0x11`.

use kontra_ir as ir;

use crate::module::{
    Cursor, KNOBS, MixMode, Module, bool_f, eq_db, ids, sync_beats, sync_code, unit,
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
    let knobs = cur.f32_array()?;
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
        let synced = sync_beats(trem_unit.round() as i32);
        let s = EpPreamps {
            knobs: [k0, k1, k2, k3, k4, k5, k6, k7],
            trem_rate_unit_beats: synced.unwrap_or(-1.0),
            trem_rate,
            trem_sync_unk: 0.0,
            trem_sync_flag: synced.is_some(),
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
        sync_code(s.trem_sync_flag, s.trem_rate_unit_beats),
        bool_f(s.mono),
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
    crate::knob_rows!(
        "EPP_";
        0 => DRIVE: unit,
        1 => EQ_BASS: unit,
        2 => EQ_MID: unit,
        3 => EQ_TREBLE: unit,
        4 => PASSIVE_BASS: unit,
        // Electric-C switches share the EQ knob bank in hardware mode `ELECTRIC_C`.
        1 => ELECTRIC_C_SOFT: unit,
        2 => ELECTRIC_C_MEDIUM: unit,
        3 => ELECTRIC_C_TREBLE: unit,
        5 => ELECTRIC_C_BRILLIANT: unit,
        6 => TREMOLO_AMOUNT: unit,
        7 => TREMOLO_WIDTH: unit,
        8 => TREMOLO_RATE: unit,
        9 => TREMOLO_RATE_UNIT: raw,
        10 => MONO: raw,
        11 => DRIVE_MODE: raw,
        12 => EQ_MODE: raw,
        13 => TREMOLO_MODE: raw,
        14 => TREMOLO_WAVE: raw,
    )
    .into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ksp_sync_unit_decodes_abs_and_musical_divisions() {
        let mut params = model(INIT).saved.to_vec();
        // $NI_SYNC_UNIT_ABS = 0 -> free-running Hz rate (never Beats(0.0)).
        params[9] = 0.0;
        let ir::EffectKind::EpPreamps(free) = MODULE.build_kind(&params).unwrap() else {
            panic!("expected EpPreamps");
        };
        assert!(matches!(free.trem_rate, ir::Rate::Hz(hz) if hz > 0.3));

        // $NI_SYNC_UNIT_QUARTER = 9 -> 1.0 beat; $NI_SYNC_UNIT_EIGHTH = 12 -> 0.5 beat.
        params[9] = 9.0;
        let ir::EffectKind::EpPreamps(qtr) = MODULE.build_kind(&params).unwrap() else {
            panic!("expected EpPreamps");
        };
        assert_eq!(qtr.trem_rate, ir::Rate::Beats(1.0));

        params[9] = 12.0;
        let ir::EffectKind::EpPreamps(eighth) = MODULE.build_kind(&params).unwrap() else {
            panic!("expected EpPreamps");
        };
        assert_eq!(eighth.trem_rate, ir::Rate::Beats(0.5));

        // Saved synced state roundtrips cleanly through `model` -> `MODULE.build`.
        let synced = EpPreamps {
            trem_sync_flag: true,
            trem_rate_unit_beats: 0.5,
            ..INIT
        };
        let km = model(synced);
        assert_eq!(km.saved[9], 12.0);
        let ir::EffectKind::EpPreamps(built) = MODULE.build_kind(&km.saved).unwrap() else {
            panic!("expected EpPreamps");
        };
        assert_eq!(built.trem_rate, ir::Rate::Beats(0.5));
    }
}
