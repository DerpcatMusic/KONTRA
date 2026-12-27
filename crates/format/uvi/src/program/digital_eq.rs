//! UVI's DigitalEq: sixteen bands, each at `Gain × GainScale` dB, designed by [ref] at the order its Slope index
//! names ({1, 2, 3, 4, 6, 8, 12, 16}, table [ref]). Types: 0 low
//! pass, 1 high pass, 2 band pass, 3 notch, 4 low shelf, 5 high shelf,
//! 6 peak. A first-order peak is RBJ's with `alpha = tan(Δω/2)`,
//! `Δω = ω0·(2^(BW/2) − 2^(−BW/2))`; a second-order shelf has Q 1.
//! Connections on GainScale add to it ([ref]: `value + r·m`), so
//! each moves every band's gain by its own `Gain` dB per unit. `m` is the
//! mapper's output as it is: the additive law has no `(m + 1)/2`, so a
//! bipolar mapper is not [`matrix::centred`] here (VWinds' PitchBend
//! Mapper 51 rests at 0; its CC107 VibratoTimbreMapper runs 1 → −1).

use kontra_format::Notes;
use kontra_ir as ir;
use roxmltree::Node;

use super::{flag, index_of, matrix, num};

/// The EQ's carried bands as EQs of four in series, and each band's
/// `Gain` at GainScale 1, by its EQ and place there.
pub(super) struct Bands {
    pub(super) effects: Vec<ir::Effect>,
    pub(super) gains: Vec<(u8, u8, f32)>,
}

/// The enabled (and when `keep_disabled` is true, also declared-but-disabled)
/// peak and shelf bands, four to an EQ.
pub(super) fn digital_eq(
    node: Node,
    keep_disabled: bool,
    notes: &mut Notes,
) -> Result<Bands, String> {
    for name in ["StereoMode", "Transpose", "KeyTracking", "OverallGain"] {
        if num(node, name, 0.0)? != 0.0 {
            notes.add(ir::Impact::Audible, &format!("DigitalEq {name}"), "");
        }
    }
    let scale = num(node, "GainScale", 1.0)? as f32;
    let mut bells: Vec<ir::Bell> = Vec::new();
    let mut gains = Vec::new();
    for n in 1..=16 {
        let at = |name: &str| format!("{name}{n}");
        let enabled = flag(node, &at("Enabled"));
        let declared =
            enabled || (keep_disabled && node.attribute(at("Enabled").as_str()).is_some());
        if !declared {
            continue;
        }
        if enabled && num(node, &at("Channels"), 0.0)? != 0.0 {
            notes.add(ir::Impact::Audible, "DigitalEq band on one channel", "");
        }
        let (kind, slope) = (num(node, &at("Type"), 6.0)?, num(node, &at("Slope"), 0.0)?);
        let shape = match kind as i32 {
            0 => ir::Shape::LowPass,
            1 => ir::Shape::HighPass,
            4 => ir::Shape::LowShelf,
            5 => ir::Shape::HighShelf,
            6 => ir::Shape::Peak,
            _ => {
                if enabled {
                    notes.add(ir::Impact::Audible, "DigitalEq filter band", "");
                }
                continue;
            }
        };
        let width = num(node, &at("Bandwidth"), 1.0)?.max(1e-3) as f32;
        let q_attr = num(node, &at("Q"), f64::from(std::f32::consts::FRAC_1_SQRT_2))? as f32;
        const SLOPES: [usize; 8] = [1, 2, 3, 4, 6, 8, 12, 16];
        let order = SLOPES
            .get((slope as usize).min(SLOPES.len() - 1))
            .copied()
            .unwrap_or(2);
        let stages = (order / 2).max(1);
        let q = match shape {
            ir::Shape::Peak
                if node.attribute(&*at("Bandwidth")).is_none()
                    && node.attribute(&*at("Q")).is_some() =>
            {
                q_attr.clamp(0.05, 24.0)
            }
            ir::Shape::Peak => 1.0 / ((width / 2.0).exp2() - (-width / 2.0).exp2()),
            ir::Shape::LowPass | ir::Shape::HighPass => q_attr.clamp(0.05, 24.0),
            // RBJ shelf slope S = 2·Q² (1.0 at Butterworth Q = 1/√2, 0.5 at Q = 0.5).
            ir::Shape::LowShelf | ir::Shape::HighShelf => (2.0 * q_attr * q_attr).clamp(0.01, 1.0),
        };
        let gain = num(node, &at("Gain"), 0.0)? as f32;
        let stage_gain = if matches!(shape, ir::Shape::LowPass | ir::Shape::HighPass) {
            0.0
        } else {
            gain / stages as f32
        };
        let hz = num(node, &at("Freq"), 1000.0)?.clamp(20.0, 20_000.0) as f32;
        for _ in 0..stages {
            let slot_idx = bells.len() as u8;
            if enabled {
                if stage_gain != 0.0 {
                    gains.push((slot_idx / 4, slot_idx % 4, stage_gain));
                }
                bells.push(ir::Bell {
                    shape,
                    hz,
                    q,
                    gain_db: stage_gain * scale,
                });
            } else {
                bells.push(ir::Bell::FLAT);
            }
        }
    }
    if bells.is_empty() {
        bells.push(ir::Bell::FLAT);
    }
    let bypass = flag(node, "Bypass");
    let effects = bells
        .chunks(4)
        .map(|chunk| {
            let mut four = [ir::Bell::FLAT; 4];
            for (b, c) in four.iter_mut().zip(chunk) {
                *b = *c;
            }
            ir::Effect {
                kind: ir::EffectKind::Eq(four),
                bypass,
                output: 1.0,
                dry: 0.0,
            }
        })
        .collect();
    Ok(Bands { effects, gains })
}

/// GainScale's connections as routes on `bus`'s EQs from insert `insert`
/// on: one blend of them moving each band by its `Gain`. Returns the
/// connections carried.
pub(super) fn gain_scale<'a, 'i>(
    program: Node<'a, 'i>,
    node: Node<'a, 'i>,
    bands: &Bands,
    insert: u8,
    bus: &mut ir::Bus,
) -> Vec<Node<'a, 'i>> {
    let connections = node
        .children()
        .filter(|c| c.has_tag_name("Connections"))
        .flat_map(|c| c.children())
        .filter(|c| c.has_tag_name("SignalConnection") && !flag(*c, "Bypass"))
        .filter(|c| c.attribute("Destination") == Some("GainScale"));
    let mut blend = ir::Blend {
        base: 0.0,
        terms: Vec::new(),
    };
    let mut carried = Vec::new();
    for c in connections {
        if let Some(term) = matrix::term(program, c, None) {
            blend.terms.push(term);
            // The term carries its ratio's connections too.
            carried.extend(std::iter::once(c).chain(matrix::children(c)));
        }
    }
    if blend.terms.is_empty() || bands.gains.is_empty() {
        return carried;
    }
    let source = ir::Source::Blend(index_of(&mut bus.blends, blend));
    for &(eq, band, gain) in &bands.gains {
        bus.mods.push(ir::ModRoute::new(
            source,
            ir::ParamAddr::EffectParam {
                insert: insert + eq,
                param: ir::EffectParam::BellGain(band),
            },
            gain,
        ));
    }
    carried
}
