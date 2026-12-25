//! UVI delay, reverb, modulation, rotary, and spatial modules (26 elements).
//! Every XML tag and attribute name matches UVI Workstation 4.0.9 (`uvi_abi.toml`).

use kontra_format::Notes;
use kontra_ir as ir;
use roxmltree::Node;

use super::{
    Attr, DELAY_BASE, SPEED_OF_SOUND, UviModule, db_lin, eff, flag, ids, mk_ensemble, num, p,
    report_uvi_modifiers,
};

fn dual_delay_x_report(node: Node, notes: &mut Notes) -> Result<(), String> {
    if flag(node, "Crusher")
        || flag(node, "Reflection")
        || num(node, "TapeDrive", 0.0)? > 0.0
        || num(node, "PeakGain", 0.0)?.abs() > 1e-3
    {
        notes.add(
            ir::Impact::Audible,
            "DualDelayX crusher/tape-drive/reflection",
            "",
        );
    }
    Ok(())
}

fn rotary2_report(node: Node, notes: &mut Notes) -> Result<(), String> {
    if num(node, "BoxReverb", 0.0)? > 0.0
        || num(node, "Drive", 0.0)? > 0.0
        || num(node, "ReverbGain", 0.0)? > 0.0
    {
        notes.add(ir::Impact::Audible, "Rotary2 BoxReverb/Drive", "");
    }
    Ok(())
}

fn bloom_report(node: Node, notes: &mut Notes) -> Result<(), String> {
    if flag(node, "SyncToHost") || num(node, "TapAmount", 0.0)? > 0.0 {
        notes.add(ir::Impact::Audible, "Bloom SyncToHost/TapAmount", "");
    }
    Ok(())
}

#[rustfmt::skip]
fn dtime(val: f32, s: bool) -> ir::DelayTime { if s { ir::DelayTime::Beats(val.clamp(0.0625, 16.0)) } else { ir::DelayTime::Ms(val.clamp(0.001, 5.0) * 1000.0) } }
#[rustfmt::skip]
fn rate_of(val: f32, s: bool) -> ir::Rate { if s { ir::Rate::Beats(val.clamp(0.0625, 32.0)) } else { ir::Rate::Hz(val.clamp(0.02, 20.0)) } }
#[rustfmt::skip]
fn rot_rad(rad: f32, k: f32) -> ir::Matrix { let (s, c) = rad.sin_cos(); [[c * k, -s * k], [s * k, c * k]] }

#[rustfmt::skip]
fn b_dual_delay_x(v: &[f32], cur: &ir::Effect) -> Option<ir::Effect> {
    let (sync, fb, mix) = (p(v, 21, 0.0) > 0.5, p(v, 10, 0.4).clamp(-0.98, 0.98), p(v, 14, 0.5).clamp(0.0, 1.0));
    let mut d = ir::Delay {
        time: dtime(p(v, 1, 0.25), sync),
        input: rot_rad(p(v, 12, 0.0) * std::f32::consts::FRAC_PI_4, 1.0),
        feedback: rot_rad(p(v, 20, 0.0).to_radians(), fb),
        output: rot_rad(p(v, 19, 0.0) * std::f32::consts::FRAC_PI_4, 1.0),
        damping_hz: p(v, 11, 12_000.0).clamp(100.0, 20_000.0),
        low_cut_hz: p(v, 13, 20.0).clamp(0.0, 10_000.0),
        rate: ir::Rate::Hz(p(v, 17, 0.5).clamp(0.02, 10.0)),
        depth_ms: if p(v, 18, 0.0) > 0.5 { p(v, 16, 0.1).clamp(0.0, 1.0) * 8.0 } else { 0.0 },
        phase: p(v, 15, 0.0).clamp(0.0, 1.0),
        spread_ms: ((p(v, 0, 1.0) - 1.0).abs() * 30.0).clamp(0.0, 50.0),
        noise: [p(v, 22, 0.0).clamp(0.0, 1.0) * 0.05; 2],
        ..DELAY_BASE
    };
    let (diff, duck) = (p(v, 2, 0.0) > 0.5 || p(v, 5, 0.0) > 0.5, p(v, 7, 1.0) < 0.5);
    if diff || duck { d.set_replika_ext(ir::ReplikaExt::duck_diffuse(if duck { p(v, 6, 0.0) } else { 0.0 }, -p(v, 9, -24.0) / 60.0, p(v, 8, 0.2), diff, p(v, 4, 0.5), p(v, 3, 0.5), p(v, 5, 0.0) > 0.5)); }
    Some(eff(ir::EffectKind::Delay(d), cur, mix, 1.0 - mix))
}
#[rustfmt::skip]
fn b_rotary2(v: &[f32], cur: &ir::Effect) -> Option<ir::Effect> {
    let (s, h, bal) = (p(v, 0, 0.8), p(v, 10, 6.0), p(v, 6, 0.5) / (p(v, 6, 0.5) + p(v, 3, 0.5)).max(1e-3));
    let rot = ir::Rotary::physical(p(v, 9, 0.0) > 0.5, h, s, h * 0.85, s * 0.85, p(v, 5, 1.0), p(v, 1, 1.5), if p(v, 4, 1.0) > 0.5 { p(v, 2, 800.0).clamp(100.0, 8000.0) } else { 20_000.0 }, bal, p(v, 7, 0.5), 1.0);
    Some(eff(ir::EffectKind::Rotary(rot), cur, db_lin(p(v, 8, 0.0).clamp(-24.0, 24.0)), 0.0))
}
#[rustfmt::skip]
fn b_bloom(v: &[f32], cur: &ir::Effect) -> Option<ir::Effect> {
    let (room, mix) = (f64::from(p(v, 14, 25.0)).max(2.0), p(v, 1, 0.5).clamp(0.0, 1.0));
    let crossing = room / SPEED_OF_SOUND;
    let hz = f64::from(p(v, 9, 0.8)).max(0.0) / 16.0 / crossing;
    let swing_ms = if hz > 0.0 {
        let ratio = f64::from(p(v, 8, 1.0)).max(0.0) * std::f64::consts::LN_2 / 1200.0;
        (1000.0 * ratio / (std::f64::consts::TAU * hz)).clamp(0.0, 12.0)
    } else {
        0.0
    };
    let net = ir::HadamardNetwork { lines: 16, shape: p(v, 15, 0.0), diffusers: true, diffuser_ms: (5.0 + p(v, 12, 0.2) * 30.0).clamp(0.5, 80.0), decay_low: p(v, 3, 1.0).clamp(0.05, 4.0), decay_high: p(v, 2, 0.8).clamp(0.05, 4.0), low_hz: p(v, 7, 250.0).clamp(20.0, 4000.0), high_hz: p(v, 6, 8000.0).clamp(500.0, 20_000.0), low_cut: false, high_cut: false, freeze: p(v, 5, 0.0) > 0.5 };
    let rev = ir::Reverb { seconds: (p(v, 4, 2.0) * (room as f32 / 10.0)).clamp(0.05, 60.0), size: crossing as f32, network: Some(ir::Network::Hadamard(net)), damping: 0.0, diffusion: p(v, 0, 0.7).clamp(0.0, 1.0), predelay_ms: p(v, 10, 0.0).clamp(0.0, 500.0), high_cut_hz: p(v, 13, 16_000.0).clamp(200.0, 20_000.0), low_shelf_db: 0.0, stereo: p(v, 20, 1.0).clamp(0.0, 1.0), modulation_ms: swing_ms as f32, modulation_hz: hz as f32 };
    Some(eff(ir::EffectKind::Reverb(rev), cur, mix * p(v, 11, 1.0).clamp(0.0, 2.0), 1.0 - mix))
}
#[rustfmt::skip]
fn b_diffusion(v: &[f32], cur: &ir::Effect) -> Option<ir::Effect> {
    let mix = p(v, 1, 0.5).clamp(0.0, 1.0);
    let net = ir::HadamardNetwork { lines: 4, shape: 0.0, diffusers: true, diffuser_ms: p(v, 2, 5.0).clamp(0.2, 80.0), decay_low: 1.0, decay_high: 1.0, low_hz: 200.0, high_hz: 12_000.0, low_cut: false, high_cut: false, freeze: false };
    let rev = ir::Reverb { seconds: 0.15, size: 0.02, network: Some(ir::Network::Hadamard(net)), damping: 0.0, diffusion: p(v, 0, 0.618).clamp(0.0, 1.0), predelay_ms: 0.0, high_cut_hz: 20_000.0, low_shelf_db: 0.0, stereo: 1.0, modulation_ms: 0.0, modulation_hz: 0.0 };
    Some(eff(ir::EffectKind::Reverb(rev), cur, mix, 1.0 - mix))
}
#[rustfmt::skip]
fn b_plain_reverb(v: &[f32], c: &ir::Effect) -> Option<ir::Effect> { let m = p(v, 2, 0.4).clamp(0.0, 1.0); Some(eff(ir::EffectKind::Reverb(ir::Reverb::basic(p(v, 0, 1.5), p(v, 1, 0.3), 0.0, 18_000.0)), c, m, 1.0 - m)) }
#[rustfmt::skip]
fn b_filtered_reverb(v: &[f32], c: &ir::Effect) -> Option<ir::Effect> { let m = p(v, 2, 0.4).clamp(0.0, 1.0); Some(eff(ir::EffectKind::Reverb(ir::Reverb::basic(p(v, 0, 1.5), p(v, 1, 0.3), 0.0, p(v, 3, 8000.0))), c, m, 1.0 - m)) }
#[rustfmt::skip]
fn b_delayed_reverb(v: &[f32], c: &ir::Effect) -> Option<ir::Effect> { let m = p(v, 2, 0.4).clamp(0.0, 1.0); Some(eff(ir::EffectKind::Reverb(ir::Reverb::basic(p(v, 0, 1.5), p(v, 1, 0.3), p(v, 3, 0.03) * 1000.0, 18_000.0)), c, m, 1.0 - m)) }
#[rustfmt::skip]
fn b_gate_reverb(v: &[f32], c: &ir::Effect) -> Option<ir::Effect> {
    let m = p(v, 2, 0.4).clamp(0.0, 1.0);
    let sync = p(v, 4, 0.0) > 0.5;
    let pre_s = if sync { p(v, 3, 0.0).clamp(0.0, 4.0) * 0.5 } else { p(v, 3, 0.0).clamp(0.0, 2.0) };
    Some(eff(ir::EffectKind::Reverb(ir::Reverb::basic(p(v, 0, 1.5).clamp(0.05, 20.0), p(v, 1, 0.3), pre_s * 1000.0, 18_000.0)), c, m, 1.0 - m))
}
#[rustfmt::skip]
fn b_diffuse_delay(v: &[f32], c: &ir::Effect) -> Option<ir::Effect> {
    let (fb, xt, m) = (p(v, 2, 0.4).clamp(-0.98, 0.98), p(v, 6, 0.0).clamp(0.0, 1.0), p(v, 3, 0.5).clamp(0.0, 1.0));
    let mut d = ir::Delay { time: dtime(p(v, 0, 0.3), p(v, 4, 0.0) > 0.5), feedback: [[fb * (1.0 - xt), fb * xt], [fb * xt, fb * (1.0 - xt)]], spread_ms: p(v, 5, 0.0).clamp(0.0, 1.0) * 40.0, rate: ir::Rate::Hz(p(v, 9, 0.5).clamp(0.02, 10.0)), depth_ms: p(v, 8, 0.1).clamp(0.0, 1.0) * 8.0, ..DELAY_BASE };
    d.set_replika_ext(ir::ReplikaExt::duck_diffuse(0.0, 0.0, 0.0, true, 0.3 + p(v, 5, 0.2) * 0.7, p(v, 1, 0.6), p(v, 7, 0.3) > 0.5));
    Some(eff(ir::EffectKind::Delay(d), c, m, 1.0 - m))
}
#[rustfmt::skip]
fn b_diffuse_delay_nested(v: &[f32], c: &ir::Effect) -> Option<ir::Effect> {
    let m = p(v, 3, 0.5).clamp(0.0, 1.0);
    let mut d = ir::Delay { time: dtime(p(v, 0, 0.3), p(v, 4, 0.0) > 0.5), feedback: [[0.45, 0.15], [0.15, 0.45]], spread_ms: p(v, 5, 0.2).clamp(0.0, 1.0) * 40.0, ..DELAY_BASE };
    d.set_replika_ext(ir::ReplikaExt::duck_diffuse(0.0, 0.0, 0.0, true, 0.4 + p(v, 6, 0.3) * 0.6, p(v, 1, 0.7), true));
    Some(eff(ir::EffectKind::Delay(d), c, m, 1.0 - m))
}
#[rustfmt::skip]
fn b_fat_delay(v: &[f32], c: &ir::Effect) -> Option<ir::Effect> {
    let (fb, m) = (p(v, 2, 0.4).clamp(-0.98, 0.98), p(v, 3, 0.5).clamp(0.0, 1.0));
    let mut d = ir::Delay { time: dtime(p(v, 0, 0.3), p(v, 4, 0.0) > 0.5), feedback: [[fb, 0.0], [0.0, fb]], damping_hz: p(v, 5, 10_000.0).clamp(100.0, 20_000.0), ..DELAY_BASE };
    if p(v, 1, 0.3) > 0.01 { d.set_replika_ext(ir::ReplikaExt::duck_diffuse(0.0, 0.0, 0.0, true, 0.5, p(v, 1, 0.3), false)); }
    Some(eff(ir::EffectKind::Delay(d), c, m, 1.0 - m))
}
#[rustfmt::skip]
fn b_fx_delay(v: &[f32], c: &ir::Effect) -> Option<ir::Effect> {
    let (fb, m) = (p(v, 2, 0.4).clamp(-0.98, 0.98), p(v, 3, 0.5).clamp(0.0, 1.0));
    let d = ir::Delay { time: dtime(p(v, 1, 0.25), p(v, 5, 0.0) > 0.5), feedback: [[fb, 0.0], [0.0, fb]], damping_hz: p(v, 0, 10_000.0).clamp(100.0, 20_000.0), rate: ir::Rate::Hz(p(v, 4, 0.5).clamp(0.05, 10.0)), depth_ms: if p(v, 6, 0.0) > 0.5 { 0.5 } else { 2.5 }, ..DELAY_BASE };
    Some(eff(ir::EffectKind::Delay(d), c, m, 1.0 - m))
}
#[rustfmt::skip]
fn b_ping_pong_delay(v: &[f32], c: &ir::Effect) -> Option<ir::Effect> {
    let (fb, m) = (p(v, 2, 0.4).clamp(-0.98, 0.98), p(v, 3, 0.5).clamp(0.0, 1.0));
    let d = ir::Delay { time: dtime(p(v, 1, 0.3), p(v, 5, 0.0) > 0.5), feedback: [[0.0, fb], [fb, 0.0]], damping_hz: p(v, 0, 12_000.0).clamp(100.0, 20_000.0), spread_ms: p(v, 4, 0.5).clamp(0.0, 1.0) * 20.0, ..DELAY_BASE };
    Some(eff(ir::EffectKind::Delay(d), c, m, 1.0 - m))
}
#[rustfmt::skip]
fn b_stereo_delay(v: &[f32], c: &ir::Effect) -> Option<ir::Effect> { let (s, m) = (p(v, 5, 0.0) > 0.5, p(v, 3, 0.5).clamp(0.0, 1.0)); Some(eff(ir::EffectKind::DualDelay(ir::DualDelay::stereo(dtime(p(v, 1, 0.25), s), dtime(p(v, 4, 0.375), s), p(v, 2, 0.4))), c, m, 1.0 - m)) }
#[rustfmt::skip]
fn b_tape_echo(v: &[f32], c: &ir::Effect) -> Option<ir::Effect> {
    let (fb, m) = (p(v, 2, 0.45).clamp(-0.98, 0.98), p(v, 3, 0.4).clamp(0.0, 1.0));
    let d = ir::Delay { time: dtime((p(v, 1, 0.25) / p(v, 4, 1.0).clamp(0.25, 4.0)).clamp(0.01, 4.0), p(v, 5, 0.0) > 0.5), second_head: p(v, 6, 0.0) > 0.01 || p(v, 7, 0.0) > 0.01, feedback: [[fb, 0.0], [0.0, fb]], low_cut_hz: 20.0 + (1.0 - p(v, 0, 0.5).clamp(0.0, 1.0)) * 400.0, damping_hz: 1500.0 + p(v, 12, 0.5).clamp(0.0, 1.0) * 14_000.0, noise: [p(v, 9, 0.02).clamp(0.0, 1.0); 2], depth_ms: if p(v, 11, 0.0) > 0.5 { 8.0 } else { 0.8 }, rate: ir::Rate::Hz(0.6), ..DELAY_BASE };
    Some(eff(ir::EffectKind::Delay(d), c, m, 1.0 - m))
}
#[rustfmt::skip]
fn b_analog_flanger(v: &[f32], c: &ir::Effect) -> Option<ir::Effect> {
    let i = p(v, 2, 0.5).clamp(0.0, 1.0);
    let d = ir::Delay { time: ir::DelayTime::Ms(3.5), depth_ms: 0.5 + i * 3.0, rate: ir::Rate::Hz(p(v, 0, 0.4).clamp(0.02, 10.0)), feedback: [[i * 0.7, 0.0], [0.0, i * 0.7]], phase: p(v, 1, 0.5).clamp(0.0, 1.0) * 0.5, ..DELAY_BASE };
    Some(eff(ir::EffectKind::Delay(d), c, 0.5 + i * 0.4, 0.7))
}
#[rustfmt::skip]
fn b_chorus_bbd(v: &[f32], c: &ir::Effect) -> Option<ir::Effect> { Some(mk_ensemble(p(v, 0, 0.6), p(v, 5, 0.5), (p(v, 2, 0.008) * 1000.0).clamp(1.0, 40.0), p(v, 4, 0.0), p(v, 1, 0.5), 0.7, c)) }
#[rustfmt::skip]
fn b_ensemble(v: &[f32], c: &ir::Effect) -> Option<ir::Effect> { let (r, dp, ms) = match p(v, 0, 0.0).round() as i32 { 1 => (0.55, 0.65, 10.0), 2 => (1.1, 0.85, 14.0), _ => (0.75, 0.5, 8.0) }; Some(mk_ensemble(r, dp, ms, 0.0, p(v, 1, 0.5), 0.8, c)) }
#[rustfmt::skip]
fn b_widener(v: &[f32], c: &ir::Effect) -> Option<ir::Effect> {
    let (w, ms) = (p(v, 1, 0.5).clamp(0.0, 1.0), (p(v, 2, 0.0) * 1000.0).clamp(0.0, 40.0));
    if ms > 0.1 { Some(eff(ir::EffectKind::Delay(ir::Delay { time: ir::DelayTime::Ms(ms), spread_ms: ms, high_shelf: Some(ir::Bell { shape: ir::Shape::HighShelf, hz: p(v, 3, 2000.0).clamp(200.0, 18_000.0), q: 0.7, gain_db: p(v, 0, 0.0).clamp(-18.0, 18.0) }), ..DELAY_BASE }), c, w, 1.0)) } else { Some(eff(ir::EffectKind::Stereo { width: w, pan: 0.0 }, c, 1.0, 0.0)) }
}
#[rustfmt::skip]
fn b_cross_phaser(v: &[f32], c: &ir::Effect) -> Option<ir::Effect> { Some(eff(ir::EffectKind::Notches(ir::Notches::simple(6, p(v, 3, 200.0), p(v, 2, 3000.0), p(v, 1, 0.4), p(v, 0, 0.7), 0.5, rate_of(p(v, 4, 0.5), p(v, 5, 0.0) > 0.5))), c, 1.0, 0.0)) }
#[rustfmt::skip]
fn b_phaser(v: &[f32], c: &ir::Effect) -> Option<ir::Effect> {
    let (lo, d) = (p(v, 3, 200.0).clamp(20.0, 10_000.0), p(v, 0, 0.7).clamp(0.0, 1.0));
    let hi = p(v, 2, 3000.0).max(lo * 1.1).clamp(40.0, 20_000.0);
    Some(eff(ir::EffectKind::Phaser(ir::Phaser { stages: 8, triangle: true, hz: lo, spread_hz: (hi - lo).max(10.0), exponent: 1.0, feedback: p(v, 1, 0.4).clamp(-0.95, 0.95), phase: 0.25, rate: rate_of(p(v, 4, 0.5), p(v, 5, 0.0) > 0.5) }), c, d, 1.0 - d * 0.5))
}
#[rustfmt::skip]
fn b_dispersor(v: &[f32], c: &ir::Effect) -> Option<ir::Effect> {
    let hz = p(v, 0, 400.0).clamp(20.0, 16_000.0);
    Some(eff(ir::EffectKind::Phaser(ir::Phaser { stages: ((p(v, 3, 8.0).round() as i32) * (p(v, 1, 1.0).round() as i32).max(1)).clamp(2, 24) as u8, triangle: false, hz, spread_hz: (hz * p(v, 2, 0.5).clamp(0.0, 4.0)).clamp(1.0, 18_000.0), exponent: 1.0, feedback: 0.0, phase: 0.0, rate: ir::Rate::Hz(0.0) }), c, 1.0, 0.0))
}
#[rustfmt::skip]
fn b_one_way_rotary(v: &[f32], c: &ir::Effect) -> Option<ir::Effect> { let s = p(v, 2, 1.5); Some(eff(ir::EffectKind::Rotary(ir::Rotary::physical(false, s, s, s, s, 1.0, 1.0, 20_000.0, p(v, 0, 0.7), p(v, 1, 0.5), p(v, 3, 1.0))), c, 1.0, 0.0)) }
#[rustfmt::skip]
fn b_two_way_rotary(v: &[f32], c: &ir::Effect) -> Option<ir::Effect> { let (h, l) = (p(v, 3, 6.0), p(v, 4, 1.0)); Some(eff(ir::EffectKind::Rotary(ir::Rotary::physical(false, h, h, l, l, 1.0, 1.5, p(v, 2, 800.0), 0.5, p(v, 1, 0.5), p(v, 0, 0.8))), c, 1.0, 0.0)) }
#[rustfmt::skip]
fn b_autopan(v: &[f32], c: &ir::Effect) -> Option<ir::Effect> { let shape = match p(v, 3, 0.0).round() as i32 { 1 => ir::TremoloShape::Triangle, 2 => ir::TremoloShape::Square, 3 => ir::TremoloShape::Saw, _ => ir::TremoloShape::Sine }; Some(eff(ir::EffectKind::Tremolo(ir::Tremolo { shape, rate: rate_of(p(v, 2, 2.0), p(v, 1, 0.0) > 0.5), depth: p(v, 0, 0.5).clamp(0.0, 1.0), stereo_phase_deg: 180.0, smooth: 0.1, gain: 1.0 }), c, 1.0, 0.0)) }
#[rustfmt::skip]
fn b_tremolo(v: &[f32], c: &ir::Effect) -> Option<ir::Effect> { Some(eff(ir::EffectKind::Tremolo(ir::Tremolo { shape: ir::TremoloShape::Sine, rate: rate_of(p(v, 2, 4.0), p(v, 1, 0.0) > 0.5), depth: p(v, 0, 0.5).clamp(0.0, 1.0), stereo_phase_deg: 0.0, smooth: 0.1, gain: 1.0 }), c, 1.0, 0.0)) }

#[rustfmt::skip]
pub static DUAL_DELAY_X: UviModule = UviModule { id: ids::DUAL_DELAY_X, tag: "DualDelayX", report: dual_delay_x_report, build_effect: b_dual_delay_x,
    attrs: &[Attr::num("DelayRatio", 1.0), Attr::num("DelayTime", 0.25), Attr::flag("Diffusion"), Attr::num("DiffusionAmount", 0.5), Attr::num("DiffusionSpread", 0.5), Attr::flag("Dispersion"), Attr::num("DuckerAttenuation", 0.0), Attr::flag_on("DuckerBypass"), Attr::num("DuckerDecay", 0.2), Attr::num("DuckerThreshold", -24.0), Attr::num("Feedback", 0.4), Attr::num("HighCut", 12000.0), Attr::num("InputRotation", 0.0), Attr::num("LowCut", 20.0), Attr::num("Mix", 0.5), Attr::num("ModChannelOffset", 0.0), Attr::num("ModDepth", 0.1), Attr::num("ModRate", 0.5), Attr::flag("Modulation"), Attr::num("OutputRotation", 0.0), Attr::num("Rotation", 0.0), Attr::flag("SyncToHost"), Attr::num("TapeSaturation", 0.0)],
};
#[rustfmt::skip]
pub static ROTARY2: UviModule = UviModule { id: ids::ROTARY2, tag: "Rotary2", report: rotary2_report, build_effect: b_rotary2,
    attrs: &[Attr::num("ChoraleSpeed", 0.8), Attr::num("DrumAccelerationTime", 1.5), Attr::num("DrumFilter", 800.0), Attr::num("DrumVolume", 0.5), Attr::flag_on("EnableCrossover"), Attr::num("HornAccelerationTime", 1.0), Attr::num("HornVolume", 0.5), Attr::num("MicDistance", 0.5), Attr::num("OutputGain", 0.0), Attr::num("SpeedMode", 0.0), Attr::num("TremoloSpeed", 6.0)],
};
#[rustfmt::skip]
pub static BLOOM: UviModule = UviModule { id: ids::F_REVERB_A, tag: "Bloom", report: bloom_report, build_effect: b_bloom,
    attrs: &[Attr::num("Diffusion", 0.7), Attr::num("Mix", 0.5), Attr::num("DecayHigh", 0.8), Attr::num("DecayLow", 1.0), Attr::num("DecayTime", 2.0), Attr::flag("Freeze"), Attr::num("FreqHigh", 8000.0), Attr::num("FreqLow", 250.0), Attr::num("ModDepth", 1.0), Attr::num("ModRate", 0.8), Attr::num("PreDelay", 0.0), Attr::num("ReverbGain", 1.0), Attr::num("Rise", 0.2), Attr::num("Rolloff", 16000.0), Attr::num("RoomSize", 25.0), Attr::num("Shape", 0.0), Attr::num("StructuralMode", 0.0), Attr::flag("SyncToHost"), Attr::num("TapAmount", 0.0), Attr::num("TapoutMode", 0.0), Attr::num("Width", 1.0)],
};
#[rustfmt::skip]
pub static DIFFUSION: UviModule = UviModule { id: ids::F_REVERB_A, tag: "Diffusion", report: report_uvi_modifiers, build_effect: b_diffusion,
    attrs: &[Attr::num("Diffusion", 0.618), Attr::num("Mix", 0.5), Attr::num("DiffusionStart", 5.0)],
};
#[rustfmt::skip]
pub static PLAIN_REVERB: UviModule = UviModule { id: ids::F_REVERB_B, tag: "PlainReverb", report: report_uvi_modifiers, build_effect: b_plain_reverb,
    attrs: &[Attr::num("DecayTime", 1.5), Attr::num("HighDamp", 0.3), Attr::num("Mix", 0.4)],
};
#[rustfmt::skip]
pub static FILTERED_REVERB: UviModule = UviModule { id: ids::F_REVERB_B, tag: "FilteredReverb", report: report_uvi_modifiers, build_effect: b_filtered_reverb,
    attrs: &[Attr::num("DecayTime", 1.5), Attr::num("HighDamp", 0.3), Attr::num("Mix", 0.4), Attr::num("Cutoff", 8000.0)],
};
#[rustfmt::skip]
pub static DELAYED_REVERB: UviModule = UviModule { id: ids::F_REVERB_B, tag: "DelayedReverb", report: report_uvi_modifiers, build_effect: b_delayed_reverb,
    attrs: &[Attr::num("DecayTime", 1.5), Attr::num("HighDamp", 0.3), Attr::num("Mix", 0.4), Attr::num("PreDelay", 0.03), Attr::flag("SyncToHost")],
};
#[rustfmt::skip]
pub static GATE_REVERB: UviModule = UviModule { id: ids::F_REVERB_B, tag: "GateReverb", report: report_uvi_modifiers, build_effect: b_gate_reverb,
    attrs: &[Attr::num("DecayTime", 1.5), Attr::num("HighDamp", 0.3), Attr::num("Mix", 0.4), Attr::num("PreDelay", 0.0), Attr::flag("SyncToHost"), Attr::num("GateTime", 0.3)],
};
#[rustfmt::skip]
pub static DIFFUSE_DELAY: UviModule = UviModule { id: ids::F_DELAY_A, tag: "DiffuseDelay", report: report_uvi_modifiers, build_effect: b_diffuse_delay,
    attrs: &[Attr::num("DelayTime", 0.3), Attr::num("Diffusion", 0.6), Attr::num("Feedback", 0.4), Attr::num("Mix", 0.5), Attr::flag("SyncToHost"), Attr::num("TimeSpread", 0.2), Attr::num("CrossTalk", 0.0), Attr::num("Damp", 0.3), Attr::num("ModDepth", 0.1), Attr::num("ModRate", 0.5), Attr::num("Randomness", 0.0)],
};
#[rustfmt::skip]
pub static DIFFUSE_DELAY_NESTED: UviModule = UviModule { id: ids::F_DELAY_A, tag: "DiffuseDelayNested", report: report_uvi_modifiers, build_effect: b_diffuse_delay_nested,
    attrs: &[Attr::num("DelayTime", 0.3), Attr::num("Diffusion", 0.7), Attr::num("Seed", 0.0), Attr::num("Mix", 0.5), Attr::flag("SyncToHost"), Attr::num("TimeSpread", 0.2), Attr::num("Shape", 0.3), Attr::num("ShapeCurve", 0.5)],
};
#[rustfmt::skip]
pub static FAT_DELAY: UviModule = UviModule { id: ids::F_DELAY_A, tag: "FatDelay", report: report_uvi_modifiers, build_effect: b_fat_delay,
    attrs: &[Attr::num("DelayTime", 0.3), Attr::num("Diffusion", 0.3), Attr::num("Feedback", 0.4), Attr::num("Mix", 0.5), Attr::flag("SyncToHost"), Attr::num("Cutoff", 10000.0)],
};
#[rustfmt::skip]
pub static FX_DELAY: UviModule = UviModule { id: ids::F_DELAY_B, tag: "FxDelay", report: report_uvi_modifiers, build_effect: b_fx_delay,
    attrs: &[Attr::num("Cutoff", 10000.0), Attr::num("DelayTime", 0.25), Attr::num("Feedback", 0.4), Attr::num("Mix", 0.5), Attr::num("Speed", 0.5), Attr::flag("SyncToHost"), Attr::flag("BypassDrive")],
};
#[rustfmt::skip]
pub static PING_PONG_DELAY: UviModule = UviModule { id: ids::F_DELAY_B, tag: "PingPongDelay", report: report_uvi_modifiers, build_effect: b_ping_pong_delay,
    attrs: &[Attr::num("Cutoff", 12000.0), Attr::num("DelayTime", 0.3), Attr::num("Feedback", 0.4), Attr::num("Mix", 0.5), Attr::num("Spread", 0.5), Attr::flag("SyncToHost")],
};
#[rustfmt::skip]
pub static STEREO_DELAY: UviModule = UviModule { id: ids::F_DELAY_B, tag: "StereoDelay", report: report_uvi_modifiers, build_effect: b_stereo_delay,
    attrs: &[Attr::num("Cutoff", 12000.0), Attr::num("LeftDelayTime", 0.25), Attr::num("Feedback", 0.4), Attr::num("Mix", 0.5), Attr::num("RightDelayTime", 0.375), Attr::flag("SyncToHost")],
};
#[rustfmt::skip]
pub static TAPE_ECHO: UviModule = UviModule { id: ids::F_DELAY_B, tag: "TapeEcho", report: report_uvi_modifiers, build_effect: b_tape_echo,
    attrs: &[Attr::num("Bass", 0.5), Attr::num("Delay1", 0.25), Attr::num("Feedback", 0.45), Attr::num("Mix", 0.4), Attr::num("Speed", 1.0), Attr::flag("SyncToHost"), Attr::num("Delay2", 0.0), Attr::num("Delay3", 0.0), Attr::num("Mode", 0.0), Attr::num("NoiseLevel", 0.02), Attr::num("ReverbGain", 0.0), Attr::flag("TapeStop"), Attr::num("Treble", 0.5)],
};
#[rustfmt::skip]
pub static ANALOG_FLANGER: UviModule = UviModule { id: ids::F_MOD_A, tag: "AnalogFlanger", report: report_uvi_modifiers, build_effect: b_analog_flanger,
    attrs: &[Attr::num("Speed", 0.4), Attr::num("Width", 0.5), Attr::num("Intensity", 0.5), Attr::num("TransientEnhancement", 0.0)],
};
#[rustfmt::skip]
pub static CHORUS_BBD: UviModule = UviModule { id: ids::F_MOD_A, tag: "ChorusBBD", report: report_uvi_modifiers, build_effect: b_chorus_bbd,
    attrs: &[Attr::num("Speed", 0.6), Attr::num("Mix", 0.5), Attr::num("Delay", 0.008), Attr::num("CompandRatio", 0.5), Attr::num("Cross", 0.0), Attr::num("Depth", 0.5), Attr::num("Emphasis", 0.0), Attr::num("Noise", 0.0), Attr::num("Quality", 1.0), Attr::num("Reactivity", 0.5), Attr::num("Rejection", 0.5)],
};
#[rustfmt::skip]
pub static ENSEMBLE: UviModule = UviModule { id: ids::F_MOD_A, tag: "Ensemble", report: report_uvi_modifiers, build_effect: b_ensemble,
    attrs: &[Attr::num("Mode", 0.0), Attr::num("Mix", 0.5), Attr::num("Tone", 0.5)],
};
#[rustfmt::skip]
pub static WIDENER: UviModule = UviModule { id: ids::F_MOD_A, tag: "Widener", report: report_uvi_modifiers, build_effect: b_widener,
    attrs: &[Attr::num("HighSelfGainSide", 0.0), Attr::num("Width", 0.5), Attr::num("Delay", 0.0), Attr::num("HighShelfFreqSide", 2000.0)],
};
#[rustfmt::skip]
pub static CROSS_PHASER: UviModule = UviModule { id: ids::F_PHASER, tag: "CrossPhaser", report: report_uvi_modifiers, build_effect: b_cross_phaser,
    attrs: &[Attr::num("Depth", 0.7), Attr::num("Feedback", 0.4), Attr::num("MaxFreq", 3000.0), Attr::num("MinFreq", 200.0), Attr::num("Speed", 0.5), Attr::flag("SyncToHost")],
};
#[rustfmt::skip]
pub static PHASER: UviModule = UviModule { id: ids::F_PHASER, tag: "Phaser", report: report_uvi_modifiers, build_effect: b_phaser,
    attrs: &[Attr::num("Depth", 0.7), Attr::num("Feedback", 0.4), Attr::num("MaxFreq", 3000.0), Attr::num("MinFreq", 200.0), Attr::num("Speed", 0.5), Attr::flag("SyncToHost")],
};
#[rustfmt::skip]
pub static DISPERSOR: UviModule = UviModule { id: ids::F_PHASER, tag: "Dispersor", report: report_uvi_modifiers, build_effect: b_dispersor,
    attrs: &[Attr::num("Freq", 400.0), Attr::num("Order", 1.0), Attr::num("Spread", 0.5), Attr::num("Stages", 8.0)],
};
#[rustfmt::skip]
pub static ONE_WAY_ROTARY_SPEAKER: UviModule = UviModule { id: ids::F_ROTARY_TREM, tag: "OneWayRotarySpeaker", report: report_uvi_modifiers, build_effect: b_one_way_rotary,
    attrs: &[Attr::num("Depth", 0.7), Attr::num("MicDistance", 0.5), Attr::num("Speed", 1.5), Attr::num("Mix", 1.0)],
};
#[rustfmt::skip]
pub static TWO_WAY_ROTARY_SPEAKER: UviModule = UviModule { id: ids::F_ROTARY_TREM, tag: "TwoWayRotarySpeaker", report: report_uvi_modifiers, build_effect: b_two_way_rotary,
    attrs: &[Attr::num("Depth", 0.8), Attr::num("MicDistance", 0.5), Attr::num("CrossFrequency", 800.0), Attr::num("HighSpeed", 6.0), Attr::num("LowSpeed", 1.0)],
};
#[rustfmt::skip]
pub static AUTOPAN: UviModule = UviModule { id: ids::F_ROTARY_TREM, tag: "Autopan", report: report_uvi_modifiers, build_effect: b_autopan,
    attrs: &[Attr::num("Depth", 0.5), Attr::flag("SyncToHost"), Attr::num("Speed", 2.0), Attr::num("Mode", 0.0)],
};
#[rustfmt::skip]
pub static TREMOLO: UviModule = UviModule { id: ids::F_ROTARY_TREM, tag: "Tremolo", report: report_uvi_modifiers, build_effect: b_tremolo,
    attrs: &[Attr::num("Depth", 0.5), Attr::flag("SyncToHost"), Attr::num("Freq", 4.0)],
};
