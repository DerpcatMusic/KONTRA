//! UVI filter and equalizer modules (27 elements).
//! Every XML tag and attribute name matches UVI Workstation 4.0.9 (`uvi_abi.toml`).

use kontra_ir as ir;
use roxmltree::Node;

use super::{
    Attr, UviModule, db_lin, eff, flag, ids, mk_bell, mk_filter, num, p, report_analyzer,
    report_uvi_modifiers,
};

/// Per-band default shapes and frequencies (`Freq1..=Freq8`) of UVI's 8-band `ParametricEQ`
/// (`uvi-reference.tsv`: 1=HP, 2=LShelf, 3..6=Peak 1..4, 7=HShelf, 8=LP).
#[rustfmt::skip]
const PEQ_BAND_DEFAULTS: [(ir::Shape, f32); 8] = [
    (ir::Shape::HighPass, 80.0), (ir::Shape::LowShelf, 200.0), (ir::Shape::Peak, 500.0), (ir::Shape::Peak, 1000.0),
    (ir::Shape::Peak, 2000.0), (ir::Shape::Peak, 4000.0), (ir::Shape::HighShelf, 8000.0), (ir::Shape::LowPass, 16_000.0),
];

#[rustfmt::skip]
fn peq_bell(band_idx: usize, enabled: f32, hz: f32, gain_db: f32, q: f32) -> ir::Bell {
    if enabled <= 0.5 { return ir::Bell::FLAT; }
    let shape = PEQ_BAND_DEFAULTS.get(band_idx).map_or(ir::Shape::Peak, |&(s, _)| s);
    let q_c = q.clamp(0.05, 24.0);
    let (bell_q, bell_gain) = match shape {
        ir::Shape::HighPass | ir::Shape::LowPass => (q_c, 0.0),
        ir::Shape::LowShelf | ir::Shape::HighShelf => ((2.0 * q_c * q_c).clamp(0.01, 1.0), gain_db.clamp(-30.0, 30.0)),
        ir::Shape::Peak => (q_c, gain_db.clamp(-30.0, 30.0)),
    };
    ir::Bell { shape, hz: hz.clamp(20.0, 20_000.0), q: bell_q, gain_db: bell_gain }
}

#[rustfmt::skip]
fn pass_from(m: f32) -> ir::Pass { match m.round() as i32 { 1 => ir::Pass::High, 2 => ir::Pass::Band, 3 => ir::Pass::Notch, _ => ir::Pass::Low } }
#[rustfmt::skip]
fn q_damp(q: f32) -> f32 { (1.0 / q.max(0.1)).clamp(0.05, 4.0) }
#[rustfmt::skip]
fn res_damp(q: f32) -> f32 { let r = if q > 1.0 { 1.0 - 1.0 / q } else { q }; (2.0 * (1.0 - r.clamp(0.0, 0.995))).clamp(0.01, 2.0) }

/// Builds one 4-band chunk of UVI's 8-band `ParametricEQ` (`[chunk (0|1), (en, f, g, q) × 4]`).
#[rustfmt::skip]
fn b_parametric_eq(v: &[f32], cur: &ir::Effect) -> Option<ir::Effect> {
    let base = (p(v, 0, 0.0).round() as usize).min(1) * 4;
    let mut bands = [ir::Bell::FLAT; 4];
    for (i, dst) in bands.iter_mut().enumerate() {
        let (o, def_hz) = (1 + i * 4, PEQ_BAND_DEFAULTS.get(base + i).map_or(1000.0, |&(_, hz)| hz));
        *dst = peq_bell(base + i, p(v, o, 0.0), p(v, o + 1, def_hz), p(v, o + 2, 0.0), p(v, o + 3, 1.0));
    }
    Some(eff(ir::EffectKind::Eq(bands), cur, 1.0, 0.0))
}

/// Builds 1 or 2 `EffectKind::Eq` slots for an 8-band `ParametricEQ` XML node.
#[rustfmt::skip]
pub(in crate::program) fn parametric_eq_chunks(node: Node, keep_both: bool) -> Result<Vec<ir::Effect>, String> {
    let (bypass, mut all, mut upper) = (flag(node, "Bypass"), [ir::Bell::FLAT; 8], false);
    for (idx, dst) in all.iter_mut().enumerate() {
        let (n, en) = (idx + 1, flag(node, &format!("Enable{}", idx + 1)));
        upper |= idx >= 4 && en;
        let def_hz = f64::from(PEQ_BAND_DEFAULTS.get(idx).map_or(1000.0, |&(_, hz)| hz));
        *dst = peq_bell(idx, kontra_format::math::bool_to_f32(en), num(node, &format!("Freq{n}"), def_hz)? as f32, num(node, &format!("Gain{n}"), 0.0)? as f32, num(node, &format!("Q{n}"), 1.0)? as f32);
    }
    let mut out = vec![ir::Effect { kind: ir::EffectKind::Eq([all[0], all[1], all[2], all[3]]), bypass, output: 1.0, dry: 0.0 }];
    if upper || keep_both {
        out.push(ir::Effect { kind: ir::EffectKind::Eq([all[4], all[5], all[6], all[7]]), bypass, output: 1.0, dry: 0.0 });
    }
    Ok(out)
}

/// Decodes one 4-band chunk (`eq_chunk` 0 = bands 1..=4, 1 = bands 5..=8) of `ParametricEQ`.
#[rustfmt::skip]
pub(super) fn decode_parametric_eq_model(node: Node, eq_chunk: usize) -> Option<(ir::KnobModel, Vec<(String, u8)>)> {
    if eq_chunk >= 2 { return None; }
    let (mut saved, mut map) = ([0.0f32; 17], Vec::with_capacity(16));
    saved[0] = eq_chunk as f32;
    for i in 0..4usize {
        let (bi, o) = (eq_chunk * 4 + i, 1 + i * 4);
        let (n, def_hz) = (bi + 1, f64::from(PEQ_BAND_DEFAULTS.get(bi).map_or(1000.0, |&(_, hz)| hz)));
        if let Some([en, hz, gain, q]) = saved.get_mut(o..o + 4) {
            *en = kontra_format::math::bool_to_f32(flag(node, &format!("Enable{n}")));
            *hz = num(node, &format!("Freq{n}"), def_hz).unwrap_or(def_hz) as f32;
            *gain = num(node, &format!("Gain{n}"), 0.0).unwrap_or(0.0) as f32;
            *q = num(node, &format!("Q{n}"), 1.0).unwrap_or(1.0) as f32;
        }
        let base = u8::try_from(o).ok()?;
        map.extend([(format!("Enable{n}"), base), (format!("Freq{n}"), base + 1), (format!("Gain{n}"), base + 2), (format!("Q{n}"), base + 3)]);
    }
    Some((PARAMETRIC_EQ.knob_model(17, &saved), map))
}
#[rustfmt::skip]
fn b_moog_filter(v: &[f32], c: &ir::Effect) -> Option<ir::Effect> { Some(eff(ir::EffectKind::Filter(mk_filter(ir::Pass::Low, p(v, 0, 1000.0), 0, Some(ir::Ladder::ZeroDelay(4)), res_damp(p(v, 2, 0.0)), 1.0)), c, 1.0, 0.0)) }
#[rustfmt::skip]
fn b_iir_lfo_filter(v: &[f32], c: &ir::Effect) -> Option<ir::Effect> { Some(eff(ir::EffectKind::Filter(mk_filter(ir::Pass::Low, p(v, 0, 1000.0), 1, None, q_damp(p(v, 2, 0.707)), 1.0)), c, 1.0, 0.0)) }
#[rustfmt::skip]
fn b_uvi_filter(v: &[f32], c: &ir::Effect) -> Option<ir::Effect> {
    let raw = p(v, 0, 1000.0);
    let hz = if p(v, 1, 0.0) > 0.5 && raw <= 1.0 { 20.0 * 1000.0_f32.powf(raw.clamp(0.0, 1.0)) } else { raw };
    Some(eff(ir::EffectKind::Filter(mk_filter(ir::Pass::Low, hz, 0, Some(ir::Ladder::Explicit { taps: 4, fat: 0.5 }), res_damp(p(v, 2, 0.0)), 1.0)), c, 1.0, 0.0))
}
#[rustfmt::skip]
fn b_moog_ladder(v: &[f32], c: &ir::Effect) -> Option<ir::Effect> {
    let mode = match p(v, 3, 0.0).round() as i32 { 1 => ir::MonarkMode::Lp2, 2 => ir::MonarkMode::Lp1, 3 => ir::MonarkMode::Bp, _ => ir::MonarkMode::Lp4 };
    let (res, fb) = ((p(v, 2, 0.0) * p(v, 7, 1.0).clamp(0.1, 2.0)).clamp(0.0, 0.995), (p(v, 8, 1.0) * 0.25).clamp(0.0, 1.0));
    let lad = ir::Ladder::Monark { mode, fm: 0.0, feedback_type: if fb > 0.05 { 1.0 } else { 0.0 }, feedback: fb };
    Some(eff(ir::EffectKind::Filter(mk_filter(ir::Pass::Low, p(v, 0, 1000.0), 0, Some(lad), res_damp(res), if p(v, 4, 0.0) > 0.5 { 1.0 + res * 0.5 } else { 1.0 })), c, 1.0, 0.0))
}
#[rustfmt::skip]
fn b_arp4023(v: &[f32], c: &ir::Effect) -> Option<ir::Effect> {
    let lad = ir::Ladder::DualSkf { hp_hz: p(v, 4, 20.0).clamp(10.0, 18_000.0), hp_res: 0.1, lp_res: p(v, 2, 0.2).clamp(0.0, 0.99), drive: (p(v, 5, 0.2) + p(v, 6, 0.2) + p(v, 8, 1.0) * 0.25).clamp(0.0, 1.0), parallel: p(v, 3, 0.0) > 0.5 };
    Some(eff(ir::EffectKind::Filter(mk_filter(ir::Pass::Low, p(v, 0, 1000.0), 0, Some(lad), res_damp(p(v, 2, 0.2)), 1.0)), c, 1.0, 0.0))
}
#[rustfmt::skip]
fn b_ms20_dual(v: &[f32], c: &ir::Effect) -> Option<ir::Effect> {
    let lad = ir::Ladder::DualSkf { hp_hz: p(v, 3, 20.0).clamp(10.0, 18_000.0), hp_res: p(v, 4, 0.0).clamp(0.0, 0.99), lp_res: (p(v, 2, 0.2) * p(v, 6, 1.0).clamp(0.1, 2.0)).clamp(0.0, 0.99), drive: (p(v, 5, 1.0) * 0.4).clamp(0.0, 1.0), parallel: false };
    Some(eff(ir::EffectKind::Filter(mk_filter(ir::Pass::Low, p(v, 0, 1000.0), 0, Some(lad), res_damp(p(v, 2, 0.2)), 1.0)), c, 1.0, 0.0))
}
#[rustfmt::skip]
fn b_skf(v: &[f32], c: &ir::Effect) -> Option<ir::Effect> {
    let mode = match p(v, 3, 0.0).round() as i32 { 1 => ir::ArMode::Band, 2 => ir::ArMode::High, _ => ir::ArMode::Low };
    let lad = ir::Ladder::Ar { mode, pole_morph: p(v, 4, 0.0).clamp(0.0, 1.0), curve: [2.065_561, (1.749_079 + p(v, 5, 0.0) * 0.5).clamp(0.5, 4.0)] };
    Some(eff(ir::EffectKind::Filter(mk_filter(ir::Pass::Low, p(v, 0, 1000.0), 0, Some(lad), res_damp(p(v, 2, 0.2)), 1.0)), c, 1.0, 0.0))
}
#[rustfmt::skip]
fn b_svf(v: &[f32], c: &ir::Effect) -> Option<ir::Effect> {
    let (pass, k) = (pass_from(p(v, 4, 0.0)), q_damp(p(v, 2, 0.707)));
    let lad = (p(v, 3, 0.0) > 0.5 && pass == ir::Pass::Low).then_some(ir::Ladder::Daft);
    Some(eff(ir::EffectKind::Filter(mk_filter(pass, p(v, 0, 1000.0), u8::from(lad.is_none()), lad, k, if pass == ir::Pass::Band { k } else { 1.0 })), c, 1.0, 0.0))
}
#[rustfmt::skip]
fn b_steiner(v: &[f32], c: &ir::Effect) -> Option<ir::Effect> {
    let mode = match p(v, 5, 0.0).round() as i32 { 1 => ir::SvDualMode::ParBpBp, 2 => ir::SvDualMode::SerLpHp, _ => ir::SvDualMode::ParLpHp };
    let morph = (p(v, 7, 0.0) + p(v, 9, 0.0) * 0.5 + p(v, 8, 0.0) * 0.25 - p(v, 10, 0.0) * 0.25).clamp(0.0, 1.0);
    let lad = ir::Ladder::SvDual { mode, bandwidth: (p(v, 4, 0.5) + p(v, 11, 0.0).abs()).clamp(0.05, 1.0), morph };
    Some(eff(ir::EffectKind::Filter(mk_filter(ir::Pass::Low, p(v, 0, 1000.0), 0, Some(lad), q_damp(p(v, 3, 0.707)), db_lin(p(v, 1, 0.0).clamp(-24.0, 24.0)))), c, 1.0, 0.0))
}
#[rustfmt::skip]
fn b_digital_filter(v: &[f32], c: &ir::Effect) -> Option<ir::Effect> {
    let hz = (p(v, 0, 1000.0) * 2.0_f32.powf(p(v, 4, 0.0).clamp(-2.0, 2.0) * 0.5)).clamp(20.0, 20_000.0);
    Some(eff(ir::EffectKind::Filter(mk_filter(ir::Pass::Low, hz, (p(v, 6, 1.0).round() as i32).clamp(1, 3) as u8, None, q_damp((p(v, 3, 0.707) / p(v, 5, 1.0).max(0.1)).clamp(0.1, 20.0)), db_lin(p(v, 1, 0.0).clamp(-24.0, 24.0)))), c, 1.0, 0.0))
}
#[rustfmt::skip]
fn b_phasor_filter(v: &[f32], c: &ir::Effect) -> Option<ir::Effect> {
    let (hz, d) = (p(v, 0, 1000.0).clamp(20.0, 18_000.0), p(v, 3, 1.0).clamp(0.0, 1.0));
    let ph = ir::Phaser { stages: ((p(v, 6, 4.0).round() as i32) * 2).clamp(2, 24) as u8, triangle: true, hz, spread_hz: (hz * p(v, 4, 0.5).clamp(0.0, 4.0)).clamp(1.0, 18_000.0), exponent: 1.0, feedback: p(v, 5, 0.3).clamp(-0.95, 0.95), phase: if p(v, 1, 0.0) > 0.5 { 0.25 } else { 0.0 }, rate: ir::Rate::Hz(0.0) };
    Some(eff(ir::EffectKind::Phaser(ph), c, d, 1.0 - d))
}
#[rustfmt::skip]
fn b_brickwall_filter(v: &[f32], c: &ir::Effect) -> Option<ir::Effect> {
    let mut f = mk_filter(if p(v, 1, 0.0) < 0.0 { ir::Pass::High } else { ir::Pass::Low }, p(v, 0, 8000.0), 3, None, 1.414, 1.0);
    f.damping = [0.517_638, std::f32::consts::SQRT_2, 1.931_852];
    let wet = if p(v, 2, 0.0) > 0.5 { 0.0 } else { 1.0 };
    Some(eff(ir::EffectKind::Filter(f), c, wet, 1.0 - wet))
}
#[rustfmt::skip]
fn b_crossover_filter(v: &[f32], c: &ir::Effect) -> Option<ir::Effect> {
    let hi = p(v, 0, 8000.0).clamp(20.0, 20_000.0);
    Some(eff(ir::EffectKind::Filter(mk_filter(ir::Pass::Low, hi, 2, Some(ir::Ladder::SimpleLpHp { hp_hz: p(v, 1, 200.0).clamp(20.0, hi.min(18_000.0)) }), 1.414, 1.0)), c, 1.0, 0.0))
}
#[rustfmt::skip]
fn b_highpass_rl(v: &[f32], c: &ir::Effect) -> Option<ir::Effect> {
    Some(eff(ir::EffectKind::Clipper(ir::Clipper::diode((p(v, 0, 0.2) * p(v, 3, 1.0)).clamp(0.05, 8.0), 1.0, if p(v, 4, 0.0) > 0.5 { 14_000.0 } else { 20_000.0 }, p(v, 1, 80.0).clamp(10.0, 12_000.0), 0.4, 1.0, p(v, 2, 0.1).clamp(0.0, 1.0))), c, p(v, 5, 1.0).clamp(0.0, 4.0), 0.0))
}
#[rustfmt::skip]
fn b_fx_filter(v: &[f32], c: &ir::Effect) -> Option<ir::Effect> { Some(eff(ir::EffectKind::Eq([mk_bell(ir::Shape::HighPass, p(v, 2, 20.0), p(v, 3, 0.707), 0.0), mk_bell(ir::Shape::LowPass, p(v, 0, 20_000.0), p(v, 1, 0.707), 0.0), ir::Bell::FLAT, ir::Bell::FLAT]), c, 1.0, 0.0)) }
#[rustfmt::skip]
fn b_lowpass_gate(v: &[f32], c: &ir::Effect) -> Option<ir::Effect> { Some(eff(ir::EffectKind::AutoWah(ir::AutoWah::envelope(80.0 + p(v, 2, 0.5).clamp(0.0, 1.0) * 4000.0, 0.4 + p(v, 0, 0.5).clamp(0.0, 1.0) * 0.6, p(v, 4, 0.5) + p(v, 5, 0.0) * 0.5, 4.0, 140.0, p(v, 3, 0.3), 0.0, if p(v, 1, 0.0) > 0.5 { ir::AutoWahMode::BandPass } else { ir::AutoWahMode::LowPass })), c, 1.0, 0.0)) }
#[rustfmt::skip]
fn b_vowel_filter(v: &[f32], c: &ir::Effect) -> Option<ir::Effect> {
    let (a, b, m) = ((p(v, 0, 0.0) / 4.0).clamp(0.0, 1.0), (p(v, 1, 1.0) / 4.0).clamp(0.0, 1.0), p(v, 5, 0.0).clamp(0.0, 1.0));
    Some(eff(ir::EffectKind::Formant(ir::Formant::physical(a + (b - a) * m, p(v, 6, 1.0) / 4.0, p(v, 2, 0.5), p(v, 3, 0.0) > 0.5 || p(v, 4, 3.0) > 3.5)), c, 1.0, 0.0))
}
#[rustfmt::skip]
fn b_vowels(v: &[f32], c: &ir::Effect) -> Option<ir::Effect> { Some(eff(ir::EffectKind::Formant(ir::Formant::physical(p(v, 0, 0.5), p(v, 1, 0.5), p(v, 2, 0.5), p(v, 3, 0.0) > 0.5 || p(v, 4, 3.0) > 3.5)), c, 1.0, 0.0)) }
#[rustfmt::skip]
fn b_formant_crusher(v: &[f32], c: &ir::Effect) -> Option<ir::Effect> {
    let (a, b, m, mix) = ((p(v, 0, 0.0) / 4.0).clamp(0.0, 1.0), (p(v, 1, 1.0) / 4.0).clamp(0.0, 1.0), p(v, 5, 0.0).clamp(0.0, 1.0), p(v, 4, 1.0).clamp(0.0, 1.0));
    Some(eff(ir::EffectKind::Formant(ir::Formant::physical(a + (b - a) * m, p(v, 6, 1.0) / 4.0 + p(v, 3, 0.2) * 0.5, p(v, 2, 0.5), false)), c, mix, 1.0 - mix))
}
#[rustfmt::skip]
fn b_wah_wah(v: &[f32], c: &ir::Effect) -> Option<ir::Effect> {
    let (lo, hi, q): (f32, f32, f32) = match p(v, 2, 0.0).round() as i32 { 1 => (260.0, 2100.0, 5.5), 2 => (420.0, 2800.0, 7.0), _ => (350.0, 2400.0, 4.5) };
    Some(eff(ir::EffectKind::Wah(ir::Wah::pedal(lo * (hi / lo).powf(p(v, 3, 0.5).clamp(0.0, 1.0)), q, 1.5 + p(v, 0, 0.2).clamp(0.0, 1.0) * 6.0)), c, p(v, 1, 1.0).clamp(0.0, 4.0), 0.0))
}
#[rustfmt::skip]
fn b_pultec(v: &[f32], c: &ir::Effect) -> Option<ir::Effect> {
    let lo = p(v, 7, 60.0).clamp(20.0, 400.0);
    let bands = [mk_bell(ir::Shape::LowShelf, lo, 0.7, p(v, 1, 0.0).clamp(0.0, 18.0)), mk_bell(ir::Shape::Peak, (lo * 1.45).min(600.0), 0.9, -p(v, 3, 0.0).clamp(0.0, 18.0)), mk_bell(ir::Shape::Peak, p(v, 4, 8000.0).clamp(1000.0, 16_000.0), (0.5 + p(v, 5, 0.5) * 4.0).clamp(0.3, 6.0), p(v, 0, 0.0).clamp(0.0, 18.0)), mk_bell(ir::Shape::HighShelf, p(v, 6, 10_000.0).clamp(2000.0, 20_000.0), 0.7, -p(v, 2, 0.0).clamp(0.0, 18.0))];
    Some(eff(ir::EffectKind::Eq(bands), c, 1.0, 0.0))
}
#[rustfmt::skip]
fn b_tilt(v: &[f32], c: &ir::Effect) -> Option<ir::Effect> { let (hz, t) = (p(v, 0, 1000.0).clamp(80.0, 12_000.0), p(v, 1, 0.0).clamp(-18.0, 18.0)); Some(eff(ir::EffectKind::Eq([mk_bell(ir::Shape::LowShelf, hz, 0.5, -t), mk_bell(ir::Shape::HighShelf, hz, 0.5, t), ir::Bell::FLAT, ir::Bell::FLAT]), c, 1.0, 0.0)) }
#[rustfmt::skip]
fn b_big_muff_tone(v: &[f32], c: &ir::Effect) -> Option<ir::Effect> { let t = (p(v, 1, 0.5).clamp(0.0, 1.0) - 0.5) * 14.0; Some(eff(ir::EffectKind::Eq([mk_bell(ir::Shape::LowShelf, 450.0, 0.7, -t), mk_bell(ir::Shape::Peak, 950.0, 1.1, -6.0), mk_bell(ir::Shape::HighShelf, 1800.0, 0.7, t), ir::Bell::FLAT]), c, db_lin(p(v, 0, 0.0).clamp(-24.0, 24.0)), 0.0)) }
#[rustfmt::skip]
fn b_tone_stack(v: &[f32], c: &ir::Effect) -> Option<ir::Effect> {
    let (lo, mid, hi) = match p(v, 3, 0.0).round() as i32 { 1 => (140.0, 650.0, 3200.0), 2 => (180.0, 800.0, 2600.0), _ => (120.0, 500.0, 2400.0) };
    Some(eff(ir::EffectKind::Eq([mk_bell(ir::Shape::LowShelf, lo, 0.7, (p(v, 0, 0.5) - 0.5) * 20.0), mk_bell(ir::Shape::Peak, mid, 1.0, (p(v, 2, 0.5) - 0.5) * 20.0), mk_bell(ir::Shape::HighShelf, hi, 0.7, (p(v, 4, 0.5) - 0.5) * 20.0), ir::Bell::FLAT]), c, db_lin(p(v, 1, 0.0).clamp(-24.0, 24.0)), 0.0))
}
#[rustfmt::skip]
fn b_three_band_eq(v: &[f32], c: &ir::Effect) -> Option<ir::Effect> { Some(eff(ir::EffectKind::Eq([mk_bell(ir::Shape::LowShelf, 200.0, 0.7, p(v, 1, 0.0).clamp(-24.0, 24.0)), mk_bell(ir::Shape::Peak, p(v, 2, 1000.0), p(v, 4, 1.0), p(v, 3, 0.0).clamp(-24.0, 24.0)), mk_bell(ir::Shape::HighShelf, 4000.0, 0.7, p(v, 0, 0.0).clamp(-24.0, 24.0)), ir::Bell::FLAT]), c, 1.0, 0.0)) }
#[rustfmt::skip]
fn b_two_band_eq(v: &[f32], c: &ir::Effect) -> Option<ir::Effect> { Some(eff(ir::EffectKind::Eq([mk_bell(ir::Shape::LowShelf, p(v, 3, 200.0), 0.7, p(v, 1, 0.0).clamp(-24.0, 24.0)), mk_bell(ir::Shape::HighShelf, p(v, 2, 4000.0), 0.7, p(v, 0, 0.0).clamp(-24.0, 24.0)), ir::Bell::FLAT, ir::Bell::FLAT]), c, 1.0, 0.0)) }

#[rustfmt::skip]
pub static PARAMETRIC_EQ: UviModule = UviModule { id: ids::PARAMETRIC_EQ, tag: "ParametricEQ", report: report_analyzer, build_effect: b_parametric_eq,
    attrs: &[],
};
#[rustfmt::skip]
pub static MOOG_FILTER: UviModule = UviModule { id: ids::F_LADDER, tag: "MoogFilter", report: report_uvi_modifiers, build_effect: b_moog_filter,
    attrs: &[Attr::num("Freq", 1000.0), Attr::flag("KeyTracking"), Attr::num("Q", 0.2)],
};
#[rustfmt::skip]
pub static IIR_LFO_FILTER: UviModule = UviModule { id: ids::F_LADDER, tag: "IIRLFOFilter", report: report_uvi_modifiers, build_effect: b_iir_lfo_filter,
    attrs: &[Attr::num("Freq", 1000.0), Attr::flag("KeyTracking"), Attr::num("Q", 0.707)],
};
#[rustfmt::skip]
pub static UVI_FILTER: UviModule = UviModule { id: ids::F_LADDER, tag: "UviFilter", report: report_uvi_modifiers, build_effect: b_uvi_filter,
    attrs: &[Attr::num("Cutoff", 1000.0), Attr::num("MappingMode", 0.0), Attr::num("Q", 0.2)],
};
#[rustfmt::skip]
pub static MOOG_LADDER: UviModule = UviModule { id: ids::F_LADDER, tag: "MoogLadder", report: report_uvi_modifiers, build_effect: b_moog_ladder,
    attrs: &[Attr::num("Freq", 1000.0), Attr::flag("KeyTracking"), Attr::num("Q", 0.2), Attr::num("Algorithm", 0.0), Attr::flag("GainCompensation"), Attr::num("Oversampling", 1.0), Attr::num("OversamplingType", 0.0), Attr::num("ResonanceTrim", 1.0), Attr::num("VoltageRef", 1.0)],
};
#[rustfmt::skip]
pub static ARP4023: UviModule = UviModule { id: ids::F_ANALOG_FILT, tag: "ARP4023", report: report_uvi_modifiers, build_effect: b_arp4023,
    attrs: &[Attr::num("Freq", 1000.0), Attr::flag("KeyTracking"), Attr::num("Q", 0.2), Attr::flag("AltOutput"), Attr::num("HighPassCutoff", 20.0), Attr::num("OPA_Saturation", 0.2), Attr::num("OTA_Saturation", 0.2), Attr::num("Oversampling", 1.0), Attr::num("VoltageReference", 1.0)],
};
#[rustfmt::skip]
pub static MS20_DUAL: UviModule = UviModule { id: ids::F_ANALOG_FILT, tag: "MS20Dual", report: report_uvi_modifiers, build_effect: b_ms20_dual,
    attrs: &[Attr::num("Freq", 1000.0), Attr::flag("KeyTracking"), Attr::num("Q", 0.2), Attr::num("FreqHP", 20.0), Attr::num("Q_HP", 0.0), Attr::num("ReferenceVoltage", 1.0), Attr::num("ResonanceTrim", 1.0)],
};
#[rustfmt::skip]
pub static SKF: UviModule = UviModule { id: ids::F_ANALOG_FILT, tag: "SKF", report: report_uvi_modifiers, build_effect: b_skf,
    attrs: &[Attr::num("Freq", 1000.0), Attr::flag("KeyTracking"), Attr::num("Q", 0.2), Attr::num("Output", 0.0), Attr::num("SaturationBias", 0.0), Attr::num("SaturationRange", 0.5)],
};
#[rustfmt::skip]
pub static SVF: UviModule = UviModule { id: ids::F_ANALOG_FILT, tag: "SVF", report: report_uvi_modifiers, build_effect: b_svf,
    attrs: &[Attr::num("Freq", 1000.0), Attr::flag("KeyTracking"), Attr::num("Q", 0.707), Attr::num("DriveMode", 0.0), Attr::num("FilterMode", 0.0)],
};
#[rustfmt::skip]
pub static STEINER: UviModule = UviModule { id: ids::F_COMPLEX_FILT, tag: "Steiner", report: report_uvi_modifiers, build_effect: b_steiner,
    attrs: &[Attr::num("Freq", 1000.0), Attr::num("Gain", 0.0), Attr::flag("KeyTracking"), Attr::num("Q", 0.707), Attr::num("Coupling", 0.5), Attr::num("Mode", 0.0), Attr::num("Model", 0.0), Attr::num("Morph", 0.0), Attr::num("MorphBP", 0.0), Attr::num("MorphHP", 0.0), Attr::num("MorphLP", 1.0), Attr::num("NotchOffset", 0.0), Attr::num("SaturationBias", 0.0), Attr::num("SaturationRange", 0.5), Attr::num("Solver", 0.0)],
};
#[rustfmt::skip]
pub static DIGITAL_FILTER: UviModule = UviModule { id: ids::F_COMPLEX_FILT, tag: "DigitalFilter", report: report_uvi_modifiers, build_effect: b_digital_filter,
    attrs: &[Attr::num("Freq", 1000.0), Attr::num("Gain", 0.0), Attr::flag("KeyTracking"), Attr::num("Q", 0.707), Attr::num("Spread", 0.0), Attr::num("Bandwidth", 1.0), Attr::num("Slope", 1.0)],
};
#[rustfmt::skip]
pub static PHASOR_FILTER: UviModule = UviModule { id: ids::F_COMPLEX_FILT, tag: "PhasorFilter", report: report_uvi_modifiers, build_effect: b_phasor_filter,
    attrs: &[Attr::num("Freq", 1000.0), Attr::num("CutoffMode", 0.0), Attr::flag("KeyTracking"), Attr::num("Depth", 1.0), Attr::num("Spread", 0.5), Attr::num("Feedback", 0.3), Attr::num("Order", 4.0)],
};
#[rustfmt::skip]
pub static BRICKWALL_FILTER: UviModule = UviModule { id: ids::F_LP_HP, tag: "BrickwallFilter", report: report_uvi_modifiers, build_effect: b_brickwall_filter,
    attrs: &[Attr::num("Freq", 8000.0), Attr::num("Slope", 1.0), Attr::flag("SoftBypass")],
};
#[rustfmt::skip]
pub static CROSSOVER_FILTER: UviModule = UviModule { id: ids::F_LP_HP, tag: "CrossOverFilter", report: report_uvi_modifiers, build_effect: b_crossover_filter,
    attrs: &[Attr::num("HighFrequency", 8000.0), Attr::num("LowFrequency", 200.0)],
};
#[rustfmt::skip]
pub static HIGHPASS_FILTER_RL: UviModule = UviModule { id: ids::F_LP_HP, tag: "HighpassFilterRL", report: report_uvi_modifiers, build_effect: b_highpass_rl,
    attrs: &[Attr::num("Drive", 0.2), Attr::num("HighPass", 80.0), Attr::num("Inductor", 0.1), Attr::num("InputGain", 1.0), Attr::num("Model", 0.0), Attr::num("OutputGain", 1.0)],
};
#[rustfmt::skip]
pub static FX_FILTER: UviModule = UviModule { id: ids::F_LP_HP, tag: "FxFilter", report: report_uvi_modifiers, build_effect: b_fx_filter,
    attrs: &[Attr::num("HighFreq", 20000.0), Attr::num("HighQ", 0.707), Attr::num("LowFreq", 20.0), Attr::num("LowQ", 0.707)],
};
#[rustfmt::skip]
pub static LOWPASS_GATE_FX: UviModule = UviModule { id: ids::F_LP_HP, tag: "LowpassGateFX", report: report_uvi_modifiers, build_effect: b_lowpass_gate,
    attrs: &[Attr::num("AutoGate", 0.5), Attr::num("FilterMode", 0.0), Attr::num("Gate", 0.5), Attr::num("Resonance", 0.3), Attr::num("Sensitivity", 0.5), Attr::num("VelocityToGate", 0.0)],
};
#[rustfmt::skip]
pub static VOWEL_FILTER: UviModule = UviModule { id: ids::F_VOWEL, tag: "VowelFilter", report: report_uvi_modifiers, build_effect: b_vowel_filter,
    attrs: &[Attr::num("FilterA", 0.0), Attr::num("FilterB", 1.0), Attr::num("Formant", 0.5), Attr::num("Mode", 0.0), Attr::num("NumFormants", 3.0), Attr::num("Morph", 0.0), Attr::num("Q", 1.5)],
};
#[rustfmt::skip]
pub static VOWELS: UviModule = UviModule { id: ids::F_VOWEL, tag: "Vowels", report: report_uvi_modifiers, build_effect: b_vowels,
    attrs: &[Attr::num("MorphX", 0.5), Attr::num("MorphY", 0.5), Attr::num("Formant", 0.5), Attr::num("Mode", 0.0), Attr::num("NumFormants", 3.0)],
};
#[rustfmt::skip]
pub static FORMANT_CRUSHER: UviModule = UviModule { id: ids::F_VOWEL, tag: "FormantCrusher", report: report_uvi_modifiers, build_effect: b_formant_crusher,
    attrs: &[Attr::num("FilterA", 0.0), Attr::num("FilterB", 1.0), Attr::num("Formant", 0.5), Attr::num("Bite", 0.2), Attr::num("Mix", 1.0), Attr::num("Morph", 0.0), Attr::num("Q", 1.5)],
};
#[rustfmt::skip]
pub static WAH_WAH: UviModule = UviModule { id: ids::F_VOWEL, tag: "WahWah", report: report_uvi_modifiers, build_effect: b_wah_wah,
    attrs: &[Attr::num("Drive", 0.2), Attr::num("Master", 1.0), Attr::num("Model", 0.0), Attr::num("Wah", 0.5)],
};
#[rustfmt::skip]
pub static PULTEC: UviModule = UviModule { id: ids::F_EQ_A, tag: "Pultec", report: report_uvi_modifiers, build_effect: b_pultec,
    attrs: &[Attr::num("BoostHi", 0.0), Attr::num("BoostLow", 0.0), Attr::num("CutHi", 0.0), Attr::num("CutLow", 0.0), Attr::num("HiBoostFreq", 8000.0), Attr::num("HiBoostQ", 0.5), Attr::num("HiCutFreq", 10000.0), Attr::num("LowFreq", 60.0)],
};
#[rustfmt::skip]
pub static TILT: UviModule = UviModule { id: ids::F_EQ_A, tag: "Tilt", report: report_uvi_modifiers, build_effect: b_tilt,
    attrs: &[Attr::num("Freq", 1000.0), Attr::num("Tilt", 0.0)],
};
#[rustfmt::skip]
pub static BIG_MUFF_TONE: UviModule = UviModule { id: ids::F_EQ_A, tag: "BigMuffTone", report: report_uvi_modifiers, build_effect: b_big_muff_tone,
    attrs: &[Attr::num("Gain", 0.0), Attr::num("Tone", 0.5)],
};
#[rustfmt::skip]
pub static TONE_STACK: UviModule = UviModule { id: ids::F_EQ_B, tag: "ToneStack", report: report_uvi_modifiers, build_effect: b_tone_stack,
    attrs: &[Attr::num("Bass", 0.5), Attr::num("Gain", 0.0), Attr::num("Mid", 0.5), Attr::num("Model", 0.0), Attr::num("Treble", 0.5)],
};
#[rustfmt::skip]
pub static THREE_BAND_EQ: UviModule = UviModule { id: ids::F_EQ_B, tag: "ThreeBandEq", report: report_uvi_modifiers, build_effect: b_three_band_eq,
    attrs: &[Attr::num("HighGain", 0.0), Attr::num("LowGain", 0.0), Attr::num("MidFreq", 1000.0), Attr::num("MidGain", 0.0), Attr::num("MidQ", 1.0)],
};
#[rustfmt::skip]
pub static TWO_BAND_EQ: UviModule = UviModule { id: ids::F_EQ_B, tag: "TwoBandEq", report: report_uvi_modifiers, build_effect: b_two_band_eq,
    attrs: &[Attr::num("HighGain", 0.0), Attr::num("LowGain", 0.0), Attr::num("HighFreq", 4000.0), Attr::num("LowFreq", 200.0)],
};
