//! Reverb Delight (module `0x7a`, saved v`0x10`, `$EFFECT_TYPE_REVERBDELIGHT` = 71).
use crate::module::{
    Cursor, KNOBS, MixMode, Module, bool_f, exp_range, ids, sync_beats, sync_code, unit,
};
use kontra_ir as ir;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ReverbDelight {
    pub volume: f32,
    pub treble: f32,
    pub bass: f32,
    pub bright: bool,
    pub trem_speed: f32,
    pub trem_depth: f32,
    pub trem_sag: f32,
    pub trem_on: bool,
    pub verb_type: i32,
    pub verb_volume: f32,
    pub verb_on: bool,
    pub mono: bool,
    pub trem_speed_unit_beats: f32,
    pub trem_speed_free: f32,
    pub trem_sync_unk: f32,
    pub trem_sync_flag: bool,
}

pub const INIT: ReverbDelight = ReverbDelight {
    volume: 0.5,
    treble: 0.5,
    bass: 0.5,
    bright: false,
    trem_speed: 0.5,
    trem_depth: 0.5,
    trem_sag: 0.5,
    trem_on: false,
    verb_type: 0,
    verb_volume: 0.5,
    verb_on: true,
    mono: false,
    trem_speed_unit_beats: -1.0,
    trem_speed_free: 0.5,
    trem_sync_unk: 0.0,
    trem_sync_flag: false,
};

/// Decodes a saved `0x7a` v`0x10` record (49 bytes).
#[must_use]
pub fn saved(version: u16, public: &[u8]) -> Option<ReverbDelight> {
    if version != 0x10 {
        return None;
    }
    let mut cur = Cursor::new(public);
    Some(ReverbDelight {
        volume: cur.f32()?,
        treble: cur.f32()?,
        bass: cur.f32()?,
        bright: cur.bool()?,
        trem_speed: cur.f32()?,
        trem_depth: cur.f32()?,
        trem_sag: cur.f32()?,
        trem_on: cur.bool()?,
        verb_type: cur.i32()?,
        verb_volume: cur.f32()?,
        verb_on: cur.bool()?,
        mono: cur.bool()?,
        trem_speed_unit_beats: cur.f32()?,
        trem_speed_free: cur.f32()?,
        trem_sync_unk: cur.f32()?,
        trem_sync_flag: cur.bool()?,
    })
}

/// Maps `d` onto [`ir::EffectKind::ReverbDelight`].
#[must_use]
pub fn effect(d: ReverbDelight) -> ir::EffectKind {
    let verb_type = match d.verb_type {
        1 => ir::DelightType::SpringB,
        _ => ir::DelightType::SpringA,
    };
    let trem_rate = if d.trem_sync_flag && d.trem_speed_unit_beats > 0.0 {
        ir::Rate::Beats(d.trem_speed_unit_beats)
    } else {
        ir::Rate::Hz(exp_range(unit(d.trem_speed), 0.5, 12.0))
    };
    ir::EffectKind::ReverbDelight(ir::ReverbDelight {
        verb_on: d.verb_on,
        bright: d.bright,
        trem_on: d.trem_on,
        mono: d.mono,
        verb_type,
        trem_rate,
        verb_volume: unit(d.verb_volume),
        volume: unit(d.volume),
        bass_db: (unit(d.bass) - 0.5) * 16.0,
        treble_db: (unit(d.treble) - 0.5) * 16.0,
        trem_depth: unit(d.trem_depth),
        trem_sag: unit(d.trem_sag),
    })
}

pub static MODULE: Module = Module {
    id: ids::REVERB_DELIGHT,
    module_id: 0x7a,
    versions: (0x10, 0x10),
    name: "Reverb Delight",
    script_type: 71,
    mix: MixMode::InPlace,
    knobs: KNOBS.split_at(13).0,
    build: |v| {
        let &[
            volume,
            treble,
            bass,
            bright,
            trem_speed,
            trem_depth,
            trem_sag,
            trem_on,
            verb_type,
            verb_volume,
            verb_on,
            mono,
            trem_unit,
        ] = v
        else {
            return None;
        };
        let synced = sync_beats(trem_unit.round() as i32);
        let d = ReverbDelight {
            volume,
            treble,
            bass,
            bright: bright > 0.5,
            trem_speed,
            trem_depth,
            trem_sag,
            trem_on: trem_on > 0.5,
            verb_type: verb_type.round() as i32,
            verb_volume,
            verb_on: verb_on > 0.5,
            mono: mono > 0.5,
            trem_speed_unit_beats: synced.unwrap_or(-1.0),
            trem_speed_free: trem_speed,
            trem_sync_unk: 0.0,
            trem_sync_flag: synced.is_some(),
        };
        Some(effect(d))
    },
};

#[must_use]
pub fn model(d: ReverbDelight) -> ir::KnobModel {
    MODULE.knob_model(&[
        d.volume,
        d.treble,
        d.bass,
        bool_f(d.bright),
        d.trem_speed,
        d.trem_depth,
        d.trem_sag,
        bool_f(d.trem_on),
        d.verb_type as f32,
        d.verb_volume,
        bool_f(d.verb_on),
        bool_f(d.mono),
        sync_code(d.trem_sync_flag, d.trem_speed_unit_beats),
    ])
}

#[must_use]
pub fn slot_type() -> ir::SlotType {
    MODULE.slot_type_model(model(INIT))
}

#[must_use]
pub fn rows() -> Vec<(&'static str, ir::KnobTarget, ir::Law)> {
    crate::knob_rows!(
        "REVERBDELIGHT_";
        0 => VOLUME: unit,
        1 => TREBLE: unit,
        2 => BASS: unit,
        3 => BRIGHT: raw,
        4 => TREM_SPEED: unit,
        5 => TREM_DEPTH: unit,
        6 => TREM_SAG: unit,
        7 => TREM_ON: raw,
        8 => VERB_TYPE: raw,
        9 => VERB_VOLUME: unit,
        10 => VERB_ON: raw,
        11 => MONO: raw,
        12 => TREM_SPEED_UNIT: raw,
    )
    .into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ksp_sync_unit_decodes_abs_and_musical_divisions() {
        let mut params = model(INIT).saved.to_vec();
        // $NI_SYNC_UNIT_ABS = 0 -> free-running Hz rate.
        params[12] = 0.0;
        let ir::EffectKind::ReverbDelight(free) = MODULE.build_kind(&params).unwrap() else {
            panic!("expected ReverbDelight");
        };
        assert!(matches!(free.trem_rate, ir::Rate::Hz(hz) if hz >= 0.5));

        // $NI_SYNC_UNIT_QUARTER = 9 -> 1.0 beat; $NI_SYNC_UNIT_EIGHTH = 12 -> 0.5 beat.
        params[12] = 9.0;
        let ir::EffectKind::ReverbDelight(qtr) = MODULE.build_kind(&params).unwrap() else {
            panic!("expected ReverbDelight");
        };
        assert_eq!(qtr.trem_rate, ir::Rate::Beats(1.0));

        params[12] = 12.0;
        let ir::EffectKind::ReverbDelight(eighth) = MODULE.build_kind(&params).unwrap() else {
            panic!("expected ReverbDelight");
        };
        assert_eq!(eighth.trem_rate, ir::Rate::Beats(0.5));

        // Saved synced state roundtrips cleanly through `model` -> `MODULE.build`.
        let synced = ReverbDelight {
            trem_sync_flag: true,
            trem_speed_unit_beats: 0.25,
            ..INIT
        };
        let km = model(synced);
        assert_eq!(km.saved[12], 15.0);
        let ir::EffectKind::ReverbDelight(built) = MODULE.build_kind(&km.saved).unwrap() else {
            panic!("expected ReverbDelight");
        };
        assert_eq!(built.trem_rate, ir::Rate::Beats(0.25));
    }
}
