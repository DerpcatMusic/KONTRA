//! Reverb Delight (module `0x7a`, saved v`0x10`, `$EFFECT_TYPE_REVERBDELIGHT` = 71).
//!
//! Field order (`fx_raum_delight_psyche_vibrato_phasis_replika.tsv:103-117` +
//! native schema): `0: volume, 1: treble, 2: bass, 3: bright, 4: trem_speed,
//! 5: trem_depth, 6: trem_sag, 7: trem_on, 8: verb_type (0|1), 9: verb_volume,
//! 10: verb_on, 11: mono, 12..15: trem_speed_unit_beats, trem_speed_free,
//! trem_sync_unk, trem_sync_flag`.

use kontra_ir as ir;

use crate::module::{
    Cursor, KNOBS, MixMode, Module, RAW_LAW, UNIT_LAW, exp_range, ids, knob_row, unit,
};

/// Saved state of Reverb Delight (`0x7a`, 49 bytes).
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
        1 => ir::DelightType::Plate,
        2 => ir::DelightType::Algorithmic,
        _ => ir::DelightType::Spring,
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
            trem_speed_unit_beats: trem_unit,
            trem_speed_free: trem_speed,
            trem_sync_unk: 0.0,
            trem_sync_flag: trem_unit >= 0.0,
        };
        Some(effect(d))
    },
};

/// Knob model for a decoded `Reverb Delight` state.
#[must_use]
pub fn model(d: ReverbDelight) -> ir::KnobModel {
    let unit_val = if d.trem_sync_flag {
        d.trem_speed_unit_beats
    } else {
        -1.0
    };
    MODULE.knob_model(&[
        d.volume,
        d.treble,
        d.bass,
        f32::from(u8::from(d.bright)),
        d.trem_speed,
        d.trem_depth,
        d.trem_sag,
        f32::from(u8::from(d.trem_on)),
        d.verb_type as f32,
        d.verb_volume,
        f32::from(u8::from(d.verb_on)),
        f32::from(u8::from(d.mono)),
        unit_val,
    ])
}

/// Fresh [`ir::SlotType`] for script loading.
#[must_use]
pub fn slot_type() -> ir::SlotType {
    MODULE.slot_type_model(model(INIT))
}

/// KSP `$ENGINE_PAR_REVERBDELIGHT_*` knob laws covering all 13 Reverb Delight parameters.
#[must_use]
pub fn rows() -> Vec<(&'static str, ir::KnobTarget, ir::Law)> {
    vec![
        knob_row("$ENGINE_PAR_REVERBDELIGHT_VOLUME", 0, UNIT_LAW),
        knob_row("$ENGINE_PAR_REVERBDELIGHT_TREBLE", 1, UNIT_LAW),
        knob_row("$ENGINE_PAR_REVERBDELIGHT_BASS", 2, UNIT_LAW),
        knob_row("$ENGINE_PAR_REVERBDELIGHT_BRIGHT", 3, RAW_LAW),
        knob_row("$ENGINE_PAR_REVERBDELIGHT_TREM_SPEED", 4, UNIT_LAW),
        knob_row("$ENGINE_PAR_REVERBDELIGHT_TREM_DEPTH", 5, UNIT_LAW),
        knob_row("$ENGINE_PAR_REVERBDELIGHT_TREM_SAG", 6, UNIT_LAW),
        knob_row("$ENGINE_PAR_REVERBDELIGHT_TREM_ON", 7, RAW_LAW),
        knob_row("$ENGINE_PAR_REVERBDELIGHT_VERB_TYPE", 8, RAW_LAW),
        knob_row("$ENGINE_PAR_REVERBDELIGHT_VERB_VOLUME", 9, UNIT_LAW),
        knob_row("$ENGINE_PAR_REVERBDELIGHT_VERB_ON", 10, RAW_LAW),
        knob_row("$ENGINE_PAR_REVERBDELIGHT_MONO", 11, RAW_LAW),
        knob_row("$ENGINE_PAR_REVERBDELIGHT_TREM_SPEED_UNIT", 12, RAW_LAW),
    ]
}
