//! Surround Panner (`0x1d` v`0x70`, `$EFFECT_TYPE_SURROUND_PANNER` = 5) -> [`ir::EffectKind::SurroundPanner`].

use kontra_ir as ir;

use crate::module::{Cursor, KNOBS, MixMode, Module, UNIT_LAW, ids, knob_row};

/// True dB per Kontakt dB (`2^(dB/6)` -> `20 * log10(2) / 6`).
const KONTAKT_DB: f32 = 20.0 * std::f32::consts::LOG10_2 / 6.0;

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
    for _ in 0..usize::try_from(cur.i32()?).ok()? {
        let _ = (cur.f32()?, cur.f32()?, cur.bool()?);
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
    let (_, lfe_volume_db, size, divergence, _, _) = (
        cur.f32()?,
        cur.f32()?,
        cur.f32()?,
        cur.f32()?,
        cur.f32()?,
        cur.f32()?,
    );
    let (gain_mode, layout) = (cur.i32()?, cur.i32()?);
    if !(0..=2).contains(&gain_mode) || !(0..=6).contains(&layout) {
        return None;
    }
    let _ = (cur.bool()?, cur.bool()?, cur.bool()?);
    let (offset_distance, offset_azimuth, offset_x, offset_y, _) =
        (cur.f32()?, cur.f32()?, cur.f32()?, cur.f32()?, cur.i32()?);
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
    let fc = |v: f32, lo: f32, hi: f32, fb: f32| if v.is_finite() { v.clamp(lo, hi) } else { fb };
    let (offset_x, offset_y) = (
        fc(s.offset_x, -1.0, 1.0, 0.0),
        fc(s.offset_y, -1.0, 1.0, 0.0),
    );
    let (dist_raw, azimuth) = (
        fc(s.offset_distance, 0.0, 1.0, 0.0),
        fc(s.offset_azimuth, -1.0, 1.0, 0.0),
    );
    // Polar mode activates on non-zero azimuth; in Cartesian mode, distance=0.0 is
    // the un-offset default (full unit radius 1.0) rather than collapsing (x, y) to 0.
    let polar = azimuth.abs() > 1e-6;
    ir::EffectKind::SurroundPanner(ir::SurroundPanner {
        offset_x,
        offset_y,
        distance: if polar {
            0.5 + 0.5 * dist_raw
        } else {
            1.0 - 0.5 * dist_raw
        },
        azimuth,
        size: fc(s.size, 0.0, 1.0, INIT.size),
        divergence: fc(s.divergence, 0.0, 1.0, INIT.divergence),
        lfe_db: (fc(s.lfe_volume_db, -96.0, 36.0, 0.0) * KONTAKT_DB).clamp(-96.0, 36.0),
        gain: 1.0,
        polar,
    })
}

pub static MODULE: Module = Module {
    id: ids::SURROUND_PANNER,
    module_id: 0x1d,
    versions: (0x70, 0x70),
    name: "Surround Panner",
    script_type: 5,
    mix: MixMode::InPlace,
    knobs: KNOBS.split_at(7).0,
    build: |v| match *v {
        [
            lfe_volume_db,
            size,
            divergence,
            offset_distance,
            offset_azimuth,
            offset_x,
            offset_y,
        ] => Some(effect(SurroundPanner {
            lfe_volume_db,
            size,
            divergence,
            offset_distance,
            offset_azimuth,
            offset_x,
            offset_y,
            ..INIT
        })),
        _ => None,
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

#[cfg(test)]
mod tests {
    use super::*;

    fn encode_record(s: SurroundPanner) -> Vec<u8> {
        let mut buf = Vec::new();
        buf.extend(0i32.to_le_bytes()); // speakers
        buf.extend(0i32.to_le_bytes()); // sources
        for v in [0.0f32, s.lfe_volume_db, s.size, s.divergence, 0.0, 0.0] {
            buf.extend(v.to_le_bytes());
        }
        buf.extend(s.gain_mode.to_le_bytes());
        buf.extend(s.layout.to_le_bytes());
        buf.extend([0u8, 0, 0]);
        for v in [s.offset_distance, s.offset_azimuth, s.offset_x, s.offset_y] {
            buf.extend(v.to_le_bytes());
        }
        buf.extend(0i32.to_le_bytes());
        buf
    }

    #[test]
    fn saved_decodes_all_fields_and_rejects_invalid_modes() {
        let want = SurroundPanner {
            lfe_volume_db: -12.0,
            size: 0.72,
            divergence: 0.35,
            offset_distance: 0.4,
            offset_azimuth: -0.25,
            offset_x: 0.6,
            offset_y: -0.3,
            gain_mode: 2,
            layout: 4,
        };
        let bytes = encode_record(want);
        assert_eq!(saved(0x70, &bytes), Some(want));
        assert_eq!(saved(0x60, &bytes), None);
        assert_eq!(
            saved(
                0x70,
                &encode_record(SurroundPanner {
                    gain_mode: 3,
                    ..want
                })
            ),
            None
        );
        assert_eq!(
            saved(0x70, &encode_record(SurroundPanner { layout: 7, ..want })),
            None
        );
    }

    #[test]
    fn cartesian_and_polar_modes_keep_nonzero_radius_at_default_distance() {
        let ir::EffectKind::SurroundPanner(cart) = effect(SurroundPanner {
            offset_x: 0.85,
            offset_y: -0.4,
            ..INIT
        }) else {
            panic!("expected SurroundPanner");
        };
        assert!(!cart.polar);
        assert!(
            (cart.distance - 1.0).abs() < 1e-6,
            "default distance must keep full Cartesian span, got {}",
            cart.distance
        );
        assert!((cart.offset_x - 0.85).abs() < 1e-6);
        assert!((cart.offset_y - (-0.4)).abs() < 1e-6);

        let ir::EffectKind::SurroundPanner(pol) = effect(SurroundPanner {
            offset_azimuth: 0.5,
            ..INIT
        }) else {
            panic!("expected SurroundPanner");
        };
        assert!(pol.polar);
        assert!(
            pol.distance >= 0.5,
            "azimuth pan at default distance must retain non-zero radius, got {}",
            pol.distance
        );
        assert!((pol.azimuth - 0.5).abs() < 1e-6);
    }

    #[test]
    fn all_seven_knobs_map_into_distinct_surround_panner_fields() {
        let base_model = model(INIT);
        let base = base_model.build(&base_model.saved).expect("base build");
        assert!(matches!(base, ir::EffectKind::SurroundPanner(_)));
        for (idx, (name, _, law)) in rows().into_iter().enumerate() {
            let mut params = base_model.saved.to_vec();
            let probe = if (law.eval(0.9) - params[idx]).abs() > 1e-4 {
                law.eval(0.9)
            } else {
                law.eval(0.1)
            };
            params[idx] = probe;
            let next = base_model.build(&params).expect("probe build");
            assert_ne!(
                next, base,
                "{name} did not alter ir::EffectKind::SurroundPanner"
            );
        }
    }
}
