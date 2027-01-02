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

use kontra_format::{Notes, math::bool_to_f32};
use kontra_ir as ir;
use kontra_law::common::DB_GAIN;
use roxmltree::Node;

use super::{flag, index_of, matrix, models, num};

const SLOPES: [usize; 8] = [1, 2, 3, 4, 6, 8, 12, 16];

/// Reports the DigitalEq features the engine does not yet carry.
pub(super) fn report(node: Node, notes: &mut Notes) -> Result<(), String> {
    for name in ["StereoMode", "KeyTracking"] {
        if num(node, name, 0.0)? != 0.0 {
            notes.add(ir::Impact::Audible, &format!("DigitalEq {name}"), "");
        }
    }
    Ok(())
}

struct Stage {
    band_num: u8,
    first: bool,
    enabled: bool,
    kind: i32,
    shape_code: f32,
    shape: ir::Shape,
    hz: f32,
    q: f32,
    wq: f32,
    stage_gain: f32,
}

fn bw_to_q(w: f32) -> f32 {
    let w = w.max(1e-3);
    1.0 / ((w / 2.0).exp2() - (-w / 2.0).exp2())
}

fn q_to_bw(q: f32) -> f32 {
    (2.0 * (0.5 / q.clamp(0.05, 24.0)).asinh() / std::f32::consts::LN_2).max(1e-3)
}

fn parse_stages(
    node: Node,
    keep_disabled: bool,
    mut notes: Option<&mut Notes>,
) -> Result<Vec<Stage>, String> {
    let q_def = f64::from(std::f32::consts::FRAC_1_SQRT_2);
    let mut stages_out = Vec::new();
    for n in 1..=16u8 {
        let at = |name: &str| format!("{name}{n}");
        let enabled = flag(node, &at("Enabled"));
        if !(enabled || (keep_disabled && node.attribute(at("Enabled").as_str()).is_some())) {
            continue;
        }
        if enabled
            && num(node, &at("Channels"), 0.0)? != 0.0
            && let Some(notes) = notes.as_deref_mut()
        {
            notes.add(ir::Impact::Audible, "DigitalEq band on one channel", "");
        }
        let kind = num(node, &at("Type"), 6.0)? as i32;
        let slope = num(node, &at("Slope"), 0.0)? as usize;
        let order = SLOPES
            .get(slope.min(SLOPES.len() - 1))
            .copied()
            .unwrap_or(2);
        let stages = (order / 2).max(1);
        let hz = num(node, &at("Freq"), 1000.0)?.clamp(20.0, 20_000.0) as f32;
        let has_bw = node.attribute(at("Bandwidth").as_str()).is_some();
        let has_q = node.attribute(at("Q").as_str()).is_some();
        let width = num(node, &at("Bandwidth"), 1.0)?.max(1e-3) as f32;
        let q_attr = num(node, &at("Q"), q_def)? as f32;
        let gain = num(node, &at("Gain"), 0.0)? as f32;

        let pair: &[(ir::Shape, f32)] = match kind {
            0 => &[(ir::Shape::LowPass, 4.0)],
            1 => &[(ir::Shape::HighPass, 5.0)],
            2 => &[(ir::Shape::HighPass, 5.0), (ir::Shape::LowPass, 4.0)],
            3 => &[(ir::Shape::Peak, 6.0)],
            4 => &[(ir::Shape::LowShelf, 1.0)],
            5 => &[(ir::Shape::HighShelf, 2.0)],
            6 => &[(ir::Shape::Peak, 3.0)],
            _ => {
                if enabled && let Some(notes) = notes.as_deref_mut() {
                    notes.add(ir::Impact::Audible, "DigitalEq filter band", "");
                }
                continue;
            }
        };
        let (q, wq) = match kind {
            6 if !has_bw && has_q => (q_attr.clamp(0.05, 24.0), q_to_bw(q_attr)),
            6 => (bw_to_q(width), width),
            3 if has_bw && !has_q => {
                let q = bw_to_q(width).clamp(0.5, 24.0);
                (q, q)
            }
            3 => {
                let q = q_attr.clamp(0.5, 24.0);
                (q, q)
            }
            0..=2 => (q_attr.clamp(0.05, 24.0), q_attr),
            // RBJ shelf slope S = 2·Q² (1.0 at Butterworth Q = 1/√2, 0.5 at Q = 0.5).
            _ => ((2.0 * q_attr * q_attr).clamp(0.01, 1.0), q_attr),
        };
        let stage_gain = if matches!(kind, 0..=3) {
            0.0
        } else {
            gain / stages as f32
        };
        for s in 0..stages {
            for (p_idx, &(shape, shape_code)) in pair.iter().enumerate() {
                stages_out.push(Stage {
                    band_num: n,
                    first: s == 0 && p_idx == 0,
                    enabled,
                    kind,
                    shape_code,
                    shape,
                    hz,
                    q,
                    wq,
                    stage_gain,
                });
            }
        }
    }
    Ok(stages_out)
}

/// The EQ's carried bands as EQs of four in series, and each band's
/// `Gain` at GainScale 1, by its EQ and place there.
pub(super) struct Bands {
    pub(super) effects: Vec<ir::Effect>,
    pub(super) gains: Vec<(u8, u8, f32)>,
}

/// The enabled (and when `keep_disabled` is true, also declared-but-disabled)
/// bands, four to an EQ.
pub(super) fn digital_eq(
    node: Node,
    keep_disabled: bool,
    notes: &mut Notes,
) -> Result<Bands, String> {
    report(node, notes)?;
    let scale = num(node, "GainScale", 1.0)? as f32;
    let overall_gain = num(node, "OverallGain", 0.0)? as f32;
    let transpose = num(node, "Transpose", 0.0)? as f32;
    let freq_scale = (transpose / 12.0).exp2();
    let stages = parse_stages(node, keep_disabled, Some(notes))?;
    let mut bells: Vec<ir::Bell> = Vec::with_capacity(stages.len().max(1));
    let mut gains = Vec::new();
    for st in stages {
        let slot_idx = bells.len() as u8;
        if st.enabled {
            let hz = (st.hz * freq_scale).clamp(20.0, 20_000.0);
            if st.kind == 3 {
                bells.push(ir::Bell {
                    shape: ir::Shape::Peak,
                    hz,
                    q: st.q,
                    gain_db: -36.0,
                });
            } else {
                if st.stage_gain != 0.0 {
                    gains.push((slot_idx / 4, slot_idx % 4, st.stage_gain));
                }
                bells.push(ir::Bell {
                    shape: st.shape,
                    hz,
                    q: st.q,
                    gain_db: st.stage_gain * scale,
                });
            }
        } else {
            bells.push(ir::Bell::FLAT);
        }
    }
    if bells.is_empty() {
        bells.push(ir::Bell::FLAT);
    }
    let bypass = flag(node, "Bypass");
    let first_output = DB_GAIN.eval_unclamped(overall_gain);
    let effects = bells
        .chunks(4)
        .enumerate()
        .map(|(chunk_idx, chunk)| {
            let mut four = [ir::Bell::FLAT; 4];
            for (b, c) in four.iter_mut().zip(chunk) {
                *b = *c;
            }
            ir::Effect {
                kind: ir::EffectKind::Eq(four),
                bypass,
                output: if chunk_idx == 0 { first_output } else { 1.0 },
                dry: 0.0,
            }
        })
        .collect();
    Ok(Bands { effects, gains })
}

/// Decodes one 4-band `DigitalEq` chunk into a live [`ir::KnobModel`] and
/// XML-attribute-to-knob map.
pub(super) fn decode_model(
    node: Node,
    eq_chunk: usize,
    keep_disabled: bool,
) -> Option<(ir::KnobModel, Vec<(String, u8)>)> {
    let stages = parse_stages(node, keep_disabled, None).ok()?;
    let (mut saved, mut map, mut chunk_has_bands) = ([0.0f32; 23], Vec::new(), false);
    saved[0] = num(node, "GainScale", 1.0).unwrap_or(1.0) as f32;
    saved[21] = if eq_chunk == 0 {
        num(node, "OverallGain", 0.0).unwrap_or(0.0) as f32
    } else {
        0.0
    };
    saved[22] = num(node, "Transpose", 0.0).unwrap_or(0.0) as f32;
    for (band, st) in stages.into_iter().enumerate() {
        if band / 4 != eq_chunk {
            continue;
        }
        let (b, base) = (band % 4, 1 + 3 * (band % 4));
        chunk_has_bands = true;
        if let Some([sf, sg, swq]) = saved.get_mut(base..base + 3) {
            *sf = st.hz;
            *sg = st.stage_gain;
            *swq = st.wq;
        }
        if let Some(slot) = saved.get_mut(13 + b) {
            *slot = st.shape_code;
        }
        if let Some(slot) = saved.get_mut(17 + b) {
            *slot = bool_to_f32(st.enabled);
        }
        if st.first
            && let Ok(idx) = u8::try_from(base)
        {
            let n = st.band_num;
            let wq_attr = if st.kind == 6 {
                format!("Bandwidth{n}")
            } else {
                format!("Q{n}")
            };
            map.extend([
                (format!("Freq{n}"), idx),
                (format!("Gain{n}"), idx + 1),
                (wq_attr, idx + 2),
            ]);
            if let Ok(en_idx) = u8::try_from(17 + b) {
                map.push((format!("Enabled{n}"), en_idx));
            }
        }
    }
    if !chunk_has_bands {
        return None;
    }
    map.push(("GainScale".to_owned(), 0));
    if eq_chunk == 0 {
        map.push(("OverallGain".to_owned(), 21));
    }
    map.push(("Transpose".to_owned(), 22));
    Some((models::DIGITAL_EQ.knob_model(23, &saved), map))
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
