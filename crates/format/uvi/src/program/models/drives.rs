//! UVI drive, amplifier, cabinet, and lo-fi modules (13 elements).
//! Every XML tag and attribute name matches UVI Workstation 4.0.9 (`uvi_abi.toml`).

use kontra_ir as ir;

use super::{Attr, DELAY_BASE, UviModule, db_lin, eff, ids, mk_filter, p, report_uvi_modifiers};

#[rustfmt::skip]
fn b_garage_fuzz(v: &[f32], c: &ir::Effect) -> Option<ir::Effect> { let tr = p(v, 5, 0.2).clamp(0.0, 1.0); Some(eff(ir::EffectKind::Fuzz(ir::Fuzz { gain: (p(v, 3, 0.5) + p(v, 0, 0.0) * 0.05).clamp(0.0, 1.0), tone: 1.0 - tr * 0.5, bass_db: 0.0, treble_db: tr * 4.0, bias: tr, level: db_lin(p(v, 2, 0.0).clamp(-24.0, 24.0)), mix: p(v, 1, 1.0).clamp(0.0, 1.0), mono: false }), c, 1.0, 0.0)) }
#[rustfmt::skip]
fn b_smooth_overdrive(v: &[f32], c: &ir::Effect) -> Option<ir::Effect> {
    let (tr, m, out) = (p(v, 5, 0.2).clamp(0.0, 1.0), p(v, 1, 1.0).clamp(0.0, 1.0), db_lin(p(v, 2, 0.0).clamp(-24.0, 24.0)));
    let d = ((1.0 + p(v, 3, 0.4).clamp(0.0, 1.0) * 14.0) * db_lin(p(v, 0, 0.0).clamp(-24.0, 24.0))).clamp(0.2, 24.0);
    Some(eff(ir::EffectKind::Clipper(ir::Clipper::diode(d, 1.0, 2000.0 + (1.0 - tr) * 10_000.0, 60.0, 0.65, 0.8, tr * 0.4)), c, m * out, (1.0 - m) * out))
}
#[rustfmt::skip]
fn b_straight_fuzz(v: &[f32], c: &ir::Effect) -> Option<ir::Effect> { Some(eff(ir::EffectKind::BigFuzz(ir::BigFuzz { sustain: (p(v, 3, 0.5) + p(v, 0, 0.0) * 0.05).clamp(0.0, 1.0), tone: (1.0 - p(v, 5, 0.2) * 0.6).clamp(0.0, 1.0), bass_db: 0.0, treble_db: 0.0, level: db_lin(p(v, 2, 0.0).clamp(-24.0, 24.0)), mix: p(v, 1, 1.0).clamp(0.0, 1.0), bass_boost: false, mono: false }), c, 1.0, 0.0)) }
#[rustfmt::skip]
fn b_exciter(v: &[f32], c: &ir::Effect) -> Option<ir::Effect> { let amt = p(v, 3, 0.3).clamp(0.0, 1.0); Some(eff(ir::EffectKind::ColorSat(ir::ColorSat::exciter((p(v, 5, 0.0).round() as i32).clamp(0, 9) as u8, amt + p(v, 0, 0.0) * 0.04, amt, p(v, 1, 0.5))), c, db_lin(p(v, 2, 0.0).clamp(-24.0, 24.0)), 0.0)) }
#[rustfmt::skip]
fn b_jcm_amp(v: &[f32], c: &ir::Effect) -> Option<ir::Effect> { Some(eff(ir::EffectKind::AmpStack(ir::AmpStack::head(ir::AmpVoicing::BritishHighGain, p(v, 0, 0.5), p(v, 1, 1.0) * 0.5, db_lin(p(v, 2, 0.0).clamp(-24.0, 24.0)), (p(v, 3, 0.5) - 0.5) * 18.0, (p(v, 4, 0.5) - 0.5) * 18.0, (p(v, 5, 0.5) - 0.5) * 18.0)), c, 1.0, 0.0)) }
#[rustfmt::skip]
fn b_ts_drive(v: &[f32], c: &ir::Effect) -> Option<ir::Effect> { Some(eff(ir::EffectKind::Clipper(ir::Clipper::diode(0.5 + p(v, 0, 0.4).clamp(0.0, 1.0) * 16.0, p(v, 1, 1.0).clamp(0.2, 4.0), p(v, 3, 4500.0).clamp(400.0, 20_000.0), p(v, 4, 300.0).clamp(20.0, 4000.0), 0.7, 1.0, p(v, 5, 0.0).clamp(0.0, 1.0))), c, db_lin(p(v, 2, 0.0).clamp(-24.0, 24.0)), 0.0)) }
#[rustfmt::skip]
fn b_box_modeler(v: &[f32], c: &ir::Effect) -> Option<ir::Effect> { let (mic, m) = (p(v, 0, 0.0).round() as i32, p(v, 1, 1.0).clamp(0.0, 1.0)); Some(eff(ir::EffectKind::Cabinet(ir::Cabinet { model: (p(v, 2, 0.0).round() as i32).clamp(0, 15) as u8, size: p(v, 3, 0.5).clamp(0.0, 1.0), air: p(v, 4, 0.3).clamp(0.0, 1.0), bass_db: if mic == 1 { 2.0 } else { 0.0 }, treble_db: if mic == 2 { 2.5 } else { 0.0 } }), c, m, 1.0 - m)) }
#[rustfmt::skip]
fn b_double_drive(v: &[f32], c: &ir::Effect) -> Option<ir::Effect> {
    let dirt = ir::DirtConfig { a: ir::DirtStage { mode: 0, drive: p(v, 2, 0.4).clamp(0.0, 1.0), amount: 0.8, bias: 0.0, tilt: (p(v, 4, 200.0) / 1000.0).clamp(0.0, 1.0), safety: true }, b: ir::DirtStage { mode: 1, drive: p(v, 0, 0.4).clamp(0.0, 1.0), amount: 0.8, bias: 0.1, tilt: (p(v, 3, 5000.0) / 16_000.0).clamp(0.0, 1.0), safety: true }, routing: ir::DirtRouting::AToB, blend: 0.5, mix: 1.0 };
    Some(eff(ir::EffectKind::ColorSat(ir::ColorSat::dirt(dirt)), c, db_lin(p(v, 1, 0.0).clamp(-24.0, 24.0)), 0.0))
}
#[rustfmt::skip]
fn b_uvi_drive(v: &[f32], c: &ir::Effect) -> Option<ir::Effect> { Some(eff(ir::EffectKind::Shaper(ir::Shaper::simple(ir::DriveCurve::Tanh(1.0 + p(v, 0, 0.3).clamp(0.0, 1.0) * 12.0), Some(p(v, 2, 12_000.0).clamp(100.0, 20_000.0)), Some(20.0))), c, db_lin(p(v, 1, 0.0).clamp(-24.0, 24.0)), 0.0)) }
#[rustfmt::skip]
fn b_redux2(v: &[f32], c: &ir::Effect) -> Option<ir::Effect> { Some(eff(ir::EffectKind::Crush(ir::Crush::converter(p(v, 8, 48_000.0), p(v, 2, 24.0), p(v, 9, 0.0), p(v, 3, 0.0), p(v, 1, 20_000.0), p(v, 4, 20_000.0), p(v, 11, 0.0), p(v, 0, 0.0) > 0.5, 0.0, p(v, 10, 1.0))), c, 1.0, 0.0)) }
#[rustfmt::skip]
fn b_retro(v: &[f32], c: &ir::Effect) -> Option<ir::Effect> { let pass = match p(v, 2, 0.0).round() as i32 { 1 => ir::Pass::High, 2 => ir::Pass::Band, 3 => ir::Pass::Notch, _ => ir::Pass::Low }; Some(eff(ir::EffectKind::Filter(mk_filter(pass, p(v, 0, 2000.0), 0, Some(ir::Ladder::Explicit { taps: 4, fat: 0.4 }), (2.0 * (1.0 - p(v, 3, 0.2).clamp(0.0, 0.98))).clamp(0.04, 2.0), 1.0)), c, 1.0, 0.0)) }
#[rustfmt::skip]
fn b_vinyl(v: &[f32], c: &ir::Effect) -> Option<ir::Effect> {
    let (w, a) = (p(v, 8, 0.2).clamp(0.0, 1.0), ((2000.0 - p(v, 9, 1980.0)).clamp(0.0, 70.0) / 70.0).clamp(0.0, 1.0));
    let mut d = DELAY_BASE;
    d.set_wow_flutter_ext(ir::WowFlutterExt { wow: (w * 0.4 + a * 0.25).clamp(0.0, 1.0), flutter: (w * 0.3 + p(v, 3, 0.05) * 0.3).clamp(0.0, 1.0), scrape: (p(v, 6, 0.0) * p(v, 7, 0.5)).clamp(0.0, 1.0), speed: (p(v, 5, 0.5) * 0.33).clamp(0.0, 1.0), stereo: if p(v, 4, 0.0) > 0.5 { 0.0 } else { 1.0 }, age: (w * 0.6 + a * 0.4).clamp(0.0, 1.0), saturation: (w * 0.5 + a * 0.2).clamp(0.0, 1.0), gate: false });
    d.noise = [(p(v, 0, 0.1) * p(v, 1, 0.2) + p(v, 2, 0.05)).clamp(0.0, 1.0), p(v, 3, 0.05).clamp(0.0, 1.0)];
    Some(eff(ir::EffectKind::Delay(d), c, 1.0, 0.0))
}
#[rustfmt::skip]
fn b_wavefolder_fx(v: &[f32], c: &ir::Effect) -> Option<ir::Effect> { Some(eff(ir::EffectKind::Shaper(ir::Shaper::simple(ir::DriveCurve::Fold((1.0 + p(v, 1, 0.3).clamp(0.0, 1.0) * 8.0 + p(v, 0, 0.0).abs() * 2.0).clamp(0.5, 12.0)), None, Some(20.0))), c, 1.0, 0.0)) }

#[rustfmt::skip]
pub static GARAGE_FUZZ: UviModule = UviModule { id: ids::F_FUZZ, tag: "GarageFuzz", report: report_uvi_modifiers, build_effect: b_garage_fuzz,
    attrs: &[Attr::num("InputGain", 0.0), Attr::num("Mix", 1.0), Attr::num("OutputGain", 0.0), Attr::num("Overdrive", 0.5), Attr::num("Oversampling", 1.0), Attr::num("Trash", 0.2)],
};
#[rustfmt::skip]
pub static SMOOTH_OVERDRIVE: UviModule = UviModule { id: ids::F_FUZZ, tag: "SmoothOverdrive", report: report_uvi_modifiers, build_effect: b_smooth_overdrive,
    attrs: &[Attr::num("InputGain", 0.0), Attr::num("Mix", 1.0), Attr::num("OutputGain", 0.0), Attr::num("Overdrive", 0.4), Attr::num("Oversampling", 1.0), Attr::num("Trash", 0.2)],
};
#[rustfmt::skip]
pub static STRAIGHT_FUZZ: UviModule = UviModule { id: ids::F_FUZZ, tag: "StraightFuzz", report: report_uvi_modifiers, build_effect: b_straight_fuzz,
    attrs: &[Attr::num("InputGain", 0.0), Attr::num("Mix", 1.0), Attr::num("OutputGain", 0.0), Attr::num("Overdrive", 0.5), Attr::num("Oversampling", 1.0), Attr::num("Trash", 0.2)],
};
#[rustfmt::skip]
pub static EXCITER: UviModule = UviModule { id: ids::F_FUZZ, tag: "Exciter", report: report_uvi_modifiers, build_effect: b_exciter,
    attrs: &[Attr::num("InputGain", 0.0), Attr::num("Mix", 0.5), Attr::num("OutputGain", 0.0), Attr::num("Amount", 0.3), Attr::num("Oversampling", 1.0), Attr::num("Mode", 0.0)],
};
#[rustfmt::skip]
pub static JCM_AMP: UviModule = UviModule { id: ids::F_AMP, tag: "JCMAmp", report: report_uvi_modifiers, build_effect: b_jcm_amp,
    attrs: &[Attr::num("Drive", 0.5), Attr::num("InputVoltage", 1.0), Attr::num("OutputGain", 0.0), Attr::num("Bass", 0.5), Attr::num("Middle", 0.5), Attr::num("Treble", 0.5)],
};
#[rustfmt::skip]
pub static TS_DRIVE: UviModule = UviModule { id: ids::F_AMP, tag: "TSDrive", report: report_uvi_modifiers, build_effect: b_ts_drive,
    attrs: &[Attr::num("Drive", 0.4), Attr::num("InputVoltage", 1.0), Attr::num("OutputGain", 0.0), Attr::num("HighFreq", 4500.0), Attr::num("LowFreq", 300.0), Attr::num("Asymmetry", 0.0)],
};
#[rustfmt::skip]
pub static BOX_MODELER: UviModule = UviModule { id: ids::F_AMP, tag: "BoxModeler", report: report_uvi_modifiers, build_effect: b_box_modeler,
    attrs: &[Attr::num("MicType", 0.0), Attr::num("Mix", 1.0), Attr::num("Model", 0.0), Attr::num("Separation", 0.5), Attr::num("Spread", 0.3)],
};
#[rustfmt::skip]
pub static DOUBLE_DRIVE: UviModule = UviModule { id: ids::F_AMP, tag: "DoubleDrive", report: report_uvi_modifiers, build_effect: b_double_drive,
    attrs: &[Attr::num("PostDrive", 0.4), Attr::num("Gain", 0.0), Attr::num("PreDrive", 0.4), Attr::num("HighFreq", 5000.0), Attr::num("LowFreq", 200.0)],
};
#[rustfmt::skip]
pub static UVI_DRIVE: UviModule = UviModule { id: ids::F_AMP, tag: "UviDrive", report: report_uvi_modifiers, build_effect: b_uvi_drive,
    attrs: &[Attr::num("Drive", 0.3), Attr::num("Gain", 0.0), Attr::num("Cutoff", 12000.0), Attr::num("Q", 0.707)],
};
#[rustfmt::skip]
pub static REDUX2: UviModule = UviModule { id: ids::F_LOFI, tag: "Redux2", report: report_uvi_modifiers, build_effect: b_redux2,
    attrs: &[Attr::flag("Antialiasing"), Attr::num("BandLimitFreq", 20000.0), Attr::num("Bits", 24.0), Attr::num("Dither", 0.0), Attr::num("FilterFreq", 20000.0), Attr::num("FilterMode", 0.0), Attr::num("FilterPosition", 0.0), Attr::num("FilterRes", 0.707), Attr::num("Frequency", 48000.0), Attr::num("Jitter", 0.0), Attr::num("Mix", 1.0), Attr::num("QuantizeLaw", 0.0)],
};
#[rustfmt::skip]
pub static RETRO: UviModule = UviModule { id: ids::F_LOFI, tag: "Retro", report: report_uvi_modifiers, build_effect: b_retro,
    attrs: &[Attr::num("Freq", 2000.0), Attr::flag("KeyTracking"), Attr::num("Mode", 0.0), Attr::num("Q", 0.2)],
};
#[rustfmt::skip]
pub static VINYL: UviModule = UviModule { id: ids::F_LOFI, tag: "Vinyl", report: report_uvi_modifiers, build_effect: b_vinyl,
    attrs: &[Attr::num("DustAmount", 0.1), Attr::num("DustGain", 0.2), Attr::num("ElectricalNoiseGain", 0.05), Attr::num("MechanicalNoiseGain", 0.05), Attr::flag("MixToMono"), Attr::num("RPMType", 1.0), Attr::num("ScratchAmount", 0.0), Attr::num("ScratchGain", 0.5), Attr::num("Wear", 0.2), Attr::num("Year", 1980.0)],
};
#[rustfmt::skip]
pub static WAVEFOLDER_FX: UviModule = UviModule { id: ids::F_LOFI, tag: "WavefolderFX", report: report_uvi_modifiers, build_effect: b_wavefolder_fx,
    attrs: &[Attr::num("Symmetry", 0.0), Attr::num("Timbre", 0.3)],
};
