//! Surround Panner (`0x1d` saved v`0x70`, `$EFFECT_TYPE_SURROUND_PANNER` = 5).
//!
//! Layout (`k-effects-batch-a.md` Pass 9/10): variable speaker/source point lists,
//! LFE/size/divergence, gain mode, layout selector, 3 flags, and 4 position offsets.
//! Currently maps onto [`ir::EffectKind::Stereo`] while exposing all 7 `$ENGINE_PAR_SP_*`
//! live knobs.

use kontra_ir as ir;

use crate::module::{Cursor, KNOBS, MixMode, Module, UNIT_LAW, ids, knob_row};

/// Saved state of Surround Panner (`0x1d` v`0x70`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SurroundPanner {
    pub lfe_volume_db: f32,
    pub size: f32,
    pub divergence: f32,
    pub offset_distance: f32,
    pub offset_azimuth: f32,
    pub offset_x: f32,
    pub offset_y: f32,
    pub gain_mode: i32,
    pub layout: i32,
}

pub const INIT: SurroundPanner = SurroundPanner {
    lfe_volume_db: 0.0,
    size: 0.55,
    divergence: 0.0,
    offset_distance: 0.0,
    offset_azimuth: 0.0,
    offset_x: 0.0,
    offset_y: 0.0,
    gain_mode: 1,
    layout: 0,
};

fn skip_points(cur: &mut Cursor<'_>) -> Option<()> {
    let count = usize::try_from(cur.i32()?).ok()?;
    // Guard against corrupt counts: each entry is 9 bytes (`f32 + f32 + bool`).
    for _ in 0..count {
        let _ = cur.f32()?;
        let _ = cur.f32()?;
        let _ = cur.bool()?;
    }
    Some(())
}

/// Decodes a saved `0x1d` v`0x70` record.
#[must_use]
pub fn saved(version: u16, public: &[u8]) -> Option<SurroundPanner> {
    if version != 0x70 {
        return None;
    }
    let mut cur = Cursor::new(public);
    skip_points(&mut cur)?;
    skip_points(&mut cur)?;
    let _f0 = cur.f32()?;
    let lfe_volume_db = cur.f32()?;
    let size = cur.f32()?;
    let divergence = cur.f32()?;
    let _f4 = cur.f32()?;
    let _f5 = cur.f32()?;
    let gain_mode = cur.i32()?;
    let layout = cur.i32()?;
    let _flags = [cur.bool()?, cur.bool()?, cur.bool()?];
    let offset_distance = cur.f32()?;
    let offset_azimuth = cur.f32()?;
    let offset_x = cur.f32()?;
    let offset_y = cur.f32()?;
    let _trailing = cur.i32()?;
    Some(SurroundPanner {
        lfe_volume_db,
        size,
        divergence,
        offset_distance,
        offset_azimuth,
        offset_x,
        offset_y,
        gain_mode,
        layout,
    })
}

/// Maps `s` onto [`ir::EffectKind::SurroundPanner`].
#[must_use]
pub fn effect(s: SurroundPanner) -> ir::EffectKind {
    ir::EffectKind::SurroundPanner(ir::SurroundPanner {
        offset_x: s.offset_x,
        offset_y: s.offset_y,
        distance: s.offset_distance,
        azimuth: s.offset_azimuth,
        size: s.size,
        divergence: s.divergence,
        lfe_db: s.lfe_volume_db,
        gain: 1.0,
        polar: s.offset_distance.abs() > 1e-6 || s.offset_azimuth.abs() > 1e-6,
    })
}

/// Maps `s` onto stereo width and pan while `ir::EffectKind::SurroundPanner` is unwired.
#[must_use]
pub fn stereo(s: SurroundPanner) -> ir::EffectKind {
    // Pass 10 offsets scale `0.5 * x`, `clamp(az, -1, 1)`, `scale = 1.1 - size`,
    // `exp = 2 * divergence`. Narrow stereo output monotonically with divergence & distance.
    let pan = (0.5 * s.offset_x + 0.5 * s.offset_azimuth).clamp(-1.0, 1.0);
    let width =
        (s.size.clamp(0.1, 1.0) * (1.0 - 0.5 * s.divergence.clamp(0.0, 1.0))).clamp(0.0, 1.0);
    ir::EffectKind::Stereo { width, pan }
}

pub static MODULE: Module = Module {
    id: ids::SURROUND_PANNER,
    module_id: 0x1d,
    versions: (0x70, 0x70),
    name: "Surround Panner",
    script_type: 5,
    mix: MixMode::InPlace,
    knobs: KNOBS.split_at(7).0,
    build: |v| {
        let &[
            lfe_volume_db,
            size,
            divergence,
            offset_distance,
            offset_azimuth,
            offset_x,
            offset_y,
        ] = v
        else {
            return None;
        };
        Some(effect(SurroundPanner {
            lfe_volume_db,
            size,
            divergence,
            offset_distance,
            offset_azimuth,
            offset_x,
            offset_y,
            ..INIT
        }))
    },
};

/// Knob model for a decoded `Surround Panner` state.
#[must_use]
pub fn model(s: SurroundPanner) -> ir::KnobModel {
    MODULE.knob_model(&[
        s.lfe_volume_db,
        s.size,
        s.divergence,
        s.offset_distance,
        s.offset_azimuth,
        s.offset_x,
        s.offset_y,
    ])
}

/// Fresh [`ir::SlotType`] for script loading.
#[must_use]
pub fn slot_type() -> ir::SlotType {
    MODULE.slot_type_model(model(INIT))
}

/// KSP `$ENGINE_PAR_SP_*` knob laws (`fx_other.tsv` + `k-effects-batch-a.md`).
#[must_use]
pub fn rows() -> Vec<(&'static str, ir::KnobTarget, ir::Law)> {
    let lin = |lo, hi| ir::Law::Linear { lo, hi };
    vec![
        knob_row("$ENGINE_PAR_SP_LFE_VOLUME", 0, lin(-36.0, 36.0)),
        knob_row("$ENGINE_PAR_SP_SIZE", 1, lin(0.1, 1.0)),
        knob_row("$ENGINE_PAR_SP_DIVERGENCE", 2, UNIT_LAW),
        knob_row("$ENGINE_PAR_SP_OFFSET_DISTANCE", 3, UNIT_LAW),
        knob_row("$ENGINE_PAR_SP_OFFSET_AZIMUTH", 4, lin(-1.0, 1.0)),
        knob_row("$ENGINE_PAR_SP_OFFSET_X", 5, lin(-1.0, 1.0)),
        knob_row("$ENGINE_PAR_SP_OFFSET_Y", 6, lin(-1.0, 1.0)),
    ]
}
