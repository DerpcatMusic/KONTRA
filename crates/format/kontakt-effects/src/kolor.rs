//! Kolor (module `0x79`, saved v`0x10`, `$EFFECT_TYPE_KOLOR` = 70) onto
//! [`ir::ColorSat`].

use kontra_ir as ir;

use crate::module::{MixMode, eq_db, exp_range, ids, unit};

crate::define_effect! {
    struct Kolor,
    init: INIT,
    id: ids::KOLOR,
    module_id: 0x79,
    versions: (0x10, 0x10),
    name: "Kolor",
    script_type: 70,
    mix: MixMode::OwnMix,
    saved: 0x10,
    build: |k| ir::EffectKind::ColorSat(color_sat(k)),
    fields: [
        (mode:        i32  = 0,     "$ENGINE_PAR_KOLOR_MODE"),
        (drive:       f32  = 0.4,   "$ENGINE_PAR_KOLOR_DRIVE"),
        (boost_level: f32  = 0.5,   "$ENGINE_PAR_KOLOR_BOOST_LEVEL"),
        (bass_saver:  f32  = 0.0,   "$ENGINE_PAR_KOLOR_BASS_SAVER"),
        (lpf:         f32  = 1.0,   "$ENGINE_PAR_KOLOR_LPF"),
        (hpf:         f32  = 0.0,   "$ENGINE_PAR_KOLOR_HPF"),
        (bass:        f32  = 0.5,   "$ENGINE_PAR_KOLOR_BASS"),
        (mid:         f32  = 0.5,   "$ENGINE_PAR_KOLOR_MID"),
        (mid_freq:    f32  = 0.5,   "$ENGINE_PAR_KOLOR_MID_FREQ"),
        (mid_q:       f32  = 0.35,  "$ENGINE_PAR_KOLOR_MID_Q"),
        (treble:      f32  = 0.5,   "$ENGINE_PAR_KOLOR_TREBLE"),
        (mix:         f32  = 1.0,   "$ENGINE_PAR_KOLOR_MIX"),
        (boost:       bool = false, "$ENGINE_PAR_KOLOR_BOOST"),
    ]
}

/// Physical IR settings for `k`.
#[must_use]
pub fn color_sat(k: Kolor) -> ir::ColorSat {
    ir::ColorSat {
        character: k.mode.clamp(0, 9) as u8,
        drive: unit(k.drive),
        boost: k.boost,
        boost_db: unit(k.boost_level) * 24.0,
        bass_saver: unit(k.bass_saver),
        lpf_hz: exp_range(k.lpf, 10.0, 20_000.0),
        hpf_hz: exp_range(k.hpf, 10.0, 20_000.0),
        bass_db: eq_db(k.bass, 12.0),
        mid_db: eq_db(k.mid, 12.0),
        mid_hz: exp_range(k.mid_freq, 150.0, 6_000.0),
        mid_q: exp_range(k.mid_q, 0.4, 6.0),
        treble_db: eq_db(k.treble, 12.0),
        mix: unit(k.mix),
    }
}

/// Dirt (`0x67`, v`0x10`, `$EFFECT_TYPE_DIRT` = 53) mapped onto [`ir::ColorSat`].
/// Oracle-verified field layout (`fx_bite_dirt_freak_wowflutter_twindelay.tsv`): `Fx10BBIII`.
pub mod dirt {
    use super::*;

    crate::define_effect! {
        struct Dirt,
        init: INIT,
        id: ids::DIRT,
        module_id: 0x67,
        versions: (0x10, 0x10),
        name: "Dirt",
        script_type: 53,
        mix: MixMode::OwnMix,
        saved: 0x10,
        build: |d| ir::EffectKind::ColorSat(color_sat(d)),
        fields: [
            (drive_a:  f32  = 0.5,   "$ENGINE_PAR_DIRT_DRIVEA"),
            (amount_a: f32  = 0.5,   "$ENGINE_PAR_DIRT_AMOUNTA"),
            (bias_a:   f32  = 0.5,   "$ENGINE_PAR_DIRT_BIASA"),
            (tilt_a:   f32  = 0.5,   "$ENGINE_PAR_DIRT_TILTA"),
            (drive_b:  f32  = 0.5,   "$ENGINE_PAR_DIRT_DRIVEB"),
            (amount_b: f32  = 0.5,   "$ENGINE_PAR_DIRT_AMOUNTB"),
            (bias_b:   f32  = 0.5,   "$ENGINE_PAR_DIRT_BIASB"),
            (tilt_b:   f32  = 0.5,   "$ENGINE_PAR_DIRT_TILTB"),
            (mix:      f32  = 1.0,   "$ENGINE_PAR_DIRT_MIX"),
            (blend:    f32  = 0.5,   "$ENGINE_PAR_DIRT_BLEND"),
            (safety_a: bool = false, "$ENGINE_PAR_DIRT_SAFETYA"),
            (safety_b: bool = false, "$ENGINE_PAR_DIRT_SAFETYB"),
            (mode_a:   i32  = 0,     "$ENGINE_PAR_DIRT_MODEA"),
            (mode_b:   i32  = 0,     "$ENGINE_PAR_DIRT_MODEB"),
            (routing:  i32  = 0,     "$ENGINE_PAR_DIRT_ROUTING"),
        ]
    }

    #[must_use]
    pub fn color_sat(d: Dirt) -> ir::ColorSat {
        let routing = match d.routing.clamp(0, 2) {
            1 => ir::DirtRouting::BToA,
            2 => ir::DirtRouting::Parallel,
            _ => ir::DirtRouting::AToB,
        };
        ir::ColorSat::dirt(ir::DirtConfig {
            a: ir::DirtStage {
                mode: d.mode_a.clamp(0, 2) as u8,
                drive: unit(d.drive_a),
                amount: unit(d.amount_a),
                bias: unit(d.bias_a),
                tilt: unit(d.tilt_a),
                safety: d.safety_a,
            },
            b: ir::DirtStage {
                mode: d.mode_b.clamp(0, 2) as u8,
                drive: unit(d.drive_b),
                amount: unit(d.amount_b),
                bias: unit(d.bias_b),
                tilt: unit(d.tilt_b),
                safety: d.safety_b,
            },
            routing,
            blend: unit(d.blend),
            mix: unit(d.mix),
        })
    }
}
