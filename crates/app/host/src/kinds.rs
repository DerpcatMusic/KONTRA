//! The effect kinds any mixer slot can become, the same list for every
//! patch whatever its format: one default unit per IR [`ir::EffectKind`] the
//! engine builds, named by [`kontra_engine::edit::effect_kind_name`].
//!
//! The defaults are the reference units the effect-type table holds
//! (`kontra_format_kontakt::slot_types`, each module's initial knobs), and
//! for kinds no table holds, plain starting points of their own ([`own`]).
//! They are read here as IR units only: no slot asks which format a patch
//! came from, and a UVI or SFZ patch gets the same list.

use std::sync::OnceLock;

use kontra_engine::ir;

/// One kind a slot can become: its neutral name and its default unit.
#[derive(Clone, Debug)]
pub struct Kind {
    pub name: &'static str,
    pub effect: ir::Effect,
}

/// Every kind, by name, once each.
#[must_use]
pub fn all() -> &'static [Kind] {
    static ALL: OnceLock<Vec<Kind>> = OnceLock::new();
    ALL.get_or_init(|| {
        let mut out: Vec<Kind> = Vec::new();
        let table = kontra_format_kontakt::slot_types()
            .into_iter()
            .filter_map(|t| t.effect);
        for effect in own().into_iter().chain(table) {
            // A send tap, a response-less convolution and an unknown unit
            // do nothing on their own in a slot.
            if matches!(
                effect.kind,
                ir::EffectKind::Sends(_)
                    | ir::EffectKind::Convolution { .. }
                    | ir::EffectKind::Other
                    | ir::EffectKind::OtherWet
            ) {
                continue;
            }
            let name = kontra_engine::edit::effect_kind_name(&effect.kind);
            if out.iter().any(|k| k.name == name) {
                continue;
            }
            out.push(Kind {
                name,
                effect: ir::Effect {
                    bypass: false,
                    ..effect
                },
            });
        }
        out.sort_by_key(|k| k.name);
        out
    })
}

/// Units for the kinds no effect-type table holds: plain, audible starting
/// points, in place (`dry` 0). A comb is not one: it runs only per voice
/// and passes unchanged on a bus.
fn own() -> Vec<ir::Effect> {
    use ir::EffectKind as K;
    let unit = |kind| ir::Effect {
        kind,
        bypass: false,
        output: 1.0,
        dry: 0.0,
    };
    vec![
        unit(K::Gain(0.5)),
        unit(K::Invert {
            phase: true,
            swap: false,
        }),
        // Left and right swapped.
        unit(K::Matrix([[0.0, 1.0], [1.0, 0.0]])),
        unit(K::EqPass {
            bands: [ir::Bell::FLAT; 4],
            hp_hz: Some(80.0),
            lp_hz: Some(8_000.0),
        }),
        unit(K::Limiter(ir::Limiter {
            input_db: 12.0,
            ceiling_db: -6.0,
            release_ms: 50.0,
            attack_ms: 1.0,
            ..ir::Limiter::PEAK
        })),
        unit(K::Formant(ir::Formant {
            talk: 0.5,
            sharp: 0.5,
            size: 0.5,
            set: ir::VowelSet::First,
        })),
        unit(K::Clipper(ir::Clipper {
            drive: 4.0,
            limit: 1.0,
            tone_hz: 8_000.0,
            coupling_hz: 20.0,
            saturation: 0.5,
            slope: 1.0,
            asymmetry: 0.0,
            dc_hz: 5.0,
            mono: false,
        })),
    ]
}

/// The kind named `name`.
#[must_use]
pub fn named(name: &str) -> Option<&'static Kind> {
    all().iter().find(|k| k.name == name)
}

/// Kind `name`'s unit as slot `slot` of `at` holds it: a send rack's slot
/// carries only the wet signal.
#[must_use]
pub fn unit(name: &str, at: ir::RackAt) -> Option<ir::Effect> {
    let e = named(name)?.effect.clone();
    Some(match at {
        ir::RackAt::Sends => ir::Effect { dry: 0.0, ..e },
        _ => e,
    })
}
