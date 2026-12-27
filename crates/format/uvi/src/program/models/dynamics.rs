//! UVI dynamics, mastering, and metering analyzer modules (15 elements).
//! Every XML tag and attribute name matches UVI Workstation 4.0.9 (`uvi_abi.toml`).

use kontra_format::Notes;
use kontra_ir as ir;
use roxmltree::Node;

use super::{Attr, UviModule, eff, flag, ids, num, p, report_analyzer, report_uvi_modifiers};

fn three_band_comp_report(node: Node, notes: &mut Notes) -> Result<(), String> {
    if flag(node, "Solo0")
        || flag(node, "Solo1")
        || flag(node, "Solo2")
        || (num(node, "Mix0", 1.0)? - 1.0).abs() > 1e-3
        || (num(node, "Mix1", 1.0)? - 1.0).abs() > 1e-3
        || (num(node, "Mix2", 1.0)? - 1.0).abs() > 1e-3
    {
        notes.add(ir::Impact::Audible, "ThreeBandComp per-band solo/mix", "");
    }
    Ok(())
}

#[rustfmt::skip]
fn b_three_band_comp(v: &[f32], cur: &ir::Effect) -> Option<ir::Effect> {
    let gain_in = p(v, 3, 0.0).clamp(-24.0, 24.0);
    let b = |i: usize| ir::MultibandBand::physical(
        p(v, 17 + i, -12.0) - gain_in,
        p(v, 11 + i, 2.0),
        3.0,
        p(v, i, 0.01) * 1000.0,
        p(v, 14 + i, 0.1) * 1000.0,
        p(v, 7 + i, 0.0) + if p(v, 20 + i, 0.0) > 0.5 { 3.0 } else { 0.0 },
        0.0,
        false,
    );
    Some(eff(ir::EffectKind::MultibandComp(ir::MultibandComp::three_band(p(v, 6, 250.0), p(v, 10, 3500.0), p(v, 4, 0.0) + gain_in, p(v, 5, 1.0), [b(0), b(1), b(2)])), cur, 1.0, 0.0))
}
#[rustfmt::skip]
fn b_la2a(v: &[f32], cur: &ir::Effect) -> Option<ir::Effect> {
    let (comp, resp, opto) = (p(v, 3, 0.3).clamp(0.0, 1.0), p(v, 10, 0.5).clamp(0.0, 1.0), p(v, 8, 0.0).round() as i32);
    let link = match p(v, 6, 1.0).round() as i32 { 0 => ir::CompLinkMode::Unlinked, 2 => ir::CompLinkMode::StereoSum, _ => ir::CompLinkMode::StereoMax };
    let sc = 20.0 + p(v, 11, 0.0).clamp(0.0, 1.0) * 400.0 + p(v, 9, 0.0).clamp(0.0, 1.0) * 200.0;
    let c = ir::Compressor::physical(-42.0 * comp - p(v, 0, 0.0).clamp(-24.0, 24.0) * 0.5, if p(v, 5, 0.0) > 0.5 { 12.0 } else { 3.5 }, 8.0, 12.0 - resp * 6.0 + if opto > 0 { 4.0 } else { 0.0 }, 500.0 - resp * 350.0 + if opto > 0 { 250.0 } else { 0.0 }, p(v, 1, 0.0) * 24.0, 0.0, p(v, 2, 1.0), link, ir::Detector::Bus { auto_release: true }, (sc > 25.0).then_some(sc));
    let drv = (0.35 + p(v, 12, 0.3).clamp(0.0, 1.0) * 1.4 + p(v, 7, 0.0).clamp(0.0, 1.0) * 0.8).clamp(0.1, 4.0);
    Some(eff(ir::EffectKind::Strip(ir::Strip { compressor: c, shaper: ir::Shaper::simple(ir::DriveCurve::Tanh(drv), None, None) }), cur, 1.0, 0.0))
}
#[rustfmt::skip]
fn b_fet_comp(v: &[f32], cur: &ir::Effect) -> Option<ir::Effect> {
    let c = ir::Compressor::physical(-18.0 - p(v, 0, 0.0).clamp(-24.0, 24.0), p(v, 5, 4.0), 2.0, p(v, 3, 0.0005) * 1000.0, p(v, 6, 0.15) * 1000.0, p(v, 4, 0.0), 0.0, p(v, 2, 1.0), ir::CompLinkMode::StereoMax, ir::Detector::Output, None);
    Some(eff(ir::EffectKind::Strip(ir::Strip { compressor: c, shaper: ir::Shaper::simple(ir::DriveCurve::Atan((0.4 + p(v, 1, 0.2).clamp(0.0, 1.0) * 3.0).clamp(0.1, 6.0)), None, None) }), cur, 1.0, 0.0))
}
#[rustfmt::skip]
fn b_feedback_comp(v: &[f32], cur: &ir::Effect) -> Option<ir::Effect> { Some(eff(ir::EffectKind::Compressor(ir::Compressor::physical(p(v, 9, -12.0) - p(v, 0, 0.0) * 0.5, p(v, 5, 3.0), p(v, 8, 3.0), p(v, 3, 0.01) * 1000.0, p(v, 6, 0.1) * 1000.0, p(v, 1, 0.0) + p(v, 4, 0.0), 0.0, p(v, 2, 1.0), ir::CompLinkMode::StereoMax, ir::Detector::Output, None)), cur, 1.0, 0.0)) }
#[rustfmt::skip]
fn b_feedforward_comp(v: &[f32], cur: &ir::Effect) -> Option<ir::Effect> {
    let det = if p(v, 4, 0.0) > 0.5 { ir::Detector::Enhanced } else { ir::Detector::Input };
    let ratio = if p(v, 6, 1.0) > 0.5 { p(v, 7, 2.0) } else { 1.0 };
    let mk = if p(v, 10, 0.0) > 0.5 { (p(v, 11, 1.0) - 1.0).clamp(0.0, 12.0) } else { 0.0 };
    Some(eff(ir::EffectKind::Compressor(ir::Compressor::physical(p(v, 8, -12.0), ratio, p(v, 5, 2.0), p(v, 0, 0.01) * 1000.0, p(v, 2, 0.1) * 1000.0, mk, if p(v, 3, 0.0) > 0.5 { 1.0 } else { 0.0 }, p(v, 1, 1.0), ir::CompLinkMode::StereoMax, det, None)), cur, 1.0, 0.0))
}
#[rustfmt::skip]
fn b_gate(v: &[f32], cur: &ir::Effect) -> Option<ir::Effect> { Some(eff(ir::EffectKind::Gate(ir::Gate::simple(p(v, 3, -40.0), p(v, 0, 0.002) * 1000.0, p(v, 2, 0.1) * 1000.0, p(v, 1, 1.0))), cur, 1.0, 0.0)) }
#[rustfmt::skip]
fn b_brickwall_limiter(v: &[f32], cur: &ir::Effect) -> Option<ir::Effect> { let m = p(v, 0, 1.0).clamp(0.0, 1.0); Some(eff(ir::EffectKind::Limiter(ir::Limiter::brickwall(-p(v, 2, 0.0), p(v, 3, -0.3), p(v, 1, 0.1) * 1000.0, 2.0)), cur, m, 1.0 - m)) }
#[rustfmt::skip]
fn b_limiter(v: &[f32], cur: &ir::Effect) -> Option<ir::Effect> { let m = p(v, 0, 1.0).clamp(0.0, 1.0); Some(eff(ir::EffectKind::Limiter(ir::Limiter::brickwall(p(v, 4, 0.0) - p(v, 2, 0.0), p(v, 3, -0.1), p(v, 1, 0.1) * 1000.0, 1.5)), cur, m, 1.0 - m)) }
#[rustfmt::skip]
fn b_three_band_limiter(v: &[f32], cur: &ir::Effect) -> Option<ir::Effect> {
    let b = |i: usize| ir::MultibandBand::physical(p(v, 11 + i, -3.0), 100.0, 0.5, 0.2, p(v, 8 + i, 0.08) * 1000.0, (-p(v, 11 + i, -3.0) * 0.5).clamp(0.0, 18.0), p(v, 2 + i, 0.0), false);
    Some(eff(ir::EffectKind::MultibandComp(ir::MultibandComp::three_band(p(v, 0, 250.0), p(v, 1, 3500.0), 0.0, (p(v, 5, 1.0) + p(v, 6, 1.0) + p(v, 7, 1.0)) / 3.0, [b(0), b(1), b(2)])), cur, 1.0, 0.0))
}
#[rustfmt::skip]
fn b_uvi_mastering(v: &[f32], cur: &ir::Effect) -> Option<ir::Effect> {
    let (thr, atk, tube) = (p(v, 3, -12.0).min(p(v, 5, -1.0)), p(v, 2, 0.01) * 1000.0, p(v, 8, 0.0).clamp(0.0, 1.0) * 3.0);
    let mk = |vol: f32| ir::MultibandBand::physical(thr, 4.0, 4.0, atk, 120.0, tube, vol, false);
    Some(eff(ir::EffectKind::MultibandComp(ir::MultibandComp::three_band(p(v, 0, 250.0), p(v, 1, 3500.0), 0.0, 1.0, [mk(p(v, 6, 0.0)), mk(p(v, 7, 0.0)), mk(p(v, 4, 0.0))])), cur, 1.0, 0.0))
}
#[rustfmt::skip]
fn b_analyzer(_v: &[f32], cur: &ir::Effect) -> Option<ir::Effect> { Some(eff(ir::EffectKind::Gain(1.0), cur, 1.0, 0.0)) }

#[rustfmt::skip]
pub static THREE_BAND_COMP: UviModule = UviModule { id: ids::THREE_BAND_COMP, tag: "ThreeBandComp", report: three_band_comp_report, build_effect: b_three_band_comp,
    attrs: &[Attr::num("Attack0", 0.01), Attr::num("Attack1", 0.01), Attr::num("Attack2", 0.01), Attr::num("GainIn", 0.0), Attr::num("GainOut", 0.0), Attr::num("GlobalMix", 1.0), Attr::num("LowMidFreq", 250.0), Attr::num("Makeup0", 0.0), Attr::num("Makeup1", 0.0), Attr::num("Makeup2", 0.0), Attr::num("MidHighFreq", 3500.0), Attr::num("Ratio0", 2.0), Attr::num("Ratio1", 2.0), Attr::num("Ratio2", 2.0), Attr::num("Release0", 0.1), Attr::num("Release1", 0.1), Attr::num("Release2", 0.1), Attr::num("Threshold0", -12.0), Attr::num("Threshold1", -12.0), Attr::num("Threshold2", -12.0), Attr::flag("AutoMakeup0"), Attr::flag("AutoMakeup1"), Attr::flag("AutoMakeup2")],
};
#[rustfmt::skip]
pub static LA2A: UviModule = UviModule { id: ids::F_COMP_A, tag: "LA2A", report: report_uvi_modifiers, build_effect: b_la2a,
    attrs: &[Attr::num("InputGain", 0.0), Attr::num("Makeup", 0.0), Attr::num("Mix", 1.0), Attr::num("Compression", 0.3), Attr::flag("External"), Attr::flag("Limiter"), Attr::num("LinkMode", 1.0), Attr::num("MakeupDrive", 0.0), Attr::num("OptoType", 0.0), Attr::num("Presence", 0.0), Attr::num("Responsiveness", 0.5), Attr::num("Treble", 0.0), Attr::num("Tube", 0.3), Attr::num("VU", 0.0)],
};
#[rustfmt::skip]
pub static FET_COMPRESSOR: UviModule = UviModule { id: ids::F_COMP_A, tag: "FETCompressor", report: report_uvi_modifiers, build_effect: b_fet_comp,
    attrs: &[Attr::num("InputGain", 0.0), Attr::num("Drive", 0.2), Attr::num("Mix", 1.0), Attr::num("Attack", 0.0005), Attr::num("OutputGain", 0.0), Attr::num("Ratio", 4.0), Attr::num("Release", 0.15)],
};
#[rustfmt::skip]
pub static FEEDBACK_COMPRESSOR: UviModule = UviModule { id: ids::F_COMP_A, tag: "FeedbackCompressor", report: report_uvi_modifiers, build_effect: b_feedback_comp,
    attrs: &[Attr::num("InputGain", 0.0), Attr::num("Makeup", 0.0), Attr::num("Mix", 1.0), Attr::num("Attack", 0.01), Attr::num("OutputGain", 0.0), Attr::num("Ratio", 3.0), Attr::num("Release", 0.1), Attr::num("DynamicRange", 60.0), Attr::num("Knee", 3.0), Attr::num("Threshold", -12.0)],
};
#[rustfmt::skip]
pub static FEEDFORWARD_COMPRESSOR: UviModule = UviModule { id: ids::F_COMP_B, tag: "FeedforwardCompressor", report: report_uvi_modifiers, build_effect: b_feedforward_comp,
    attrs: &[Attr::num("Attack", 0.01), Attr::num("Mix", 1.0), Attr::num("Release", 0.1), Attr::flag("AutoMakeup"), Attr::num("DetectionMode", 0.0), Attr::num("DownwardKnee", 2.0), Attr::flag_on("DownwardMode"), Attr::num("DownwardRatio", 2.0), Attr::num("DownwardThreshold", -12.0), Attr::num("UpwardKnee", 2.0), Attr::flag("UpwardMode"), Attr::num("UpwardRatio", 1.0), Attr::num("UpwardThreshold", -40.0)],
};
#[rustfmt::skip]
pub static GATE: UviModule = UviModule { id: ids::F_COMP_B, tag: "Gate", report: report_uvi_modifiers, build_effect: b_gate,
    attrs: &[Attr::num("Attack", 0.002), Attr::num("Mix", 1.0), Attr::num("Release", 0.1), Attr::num("Threshold", -40.0)],
};
#[rustfmt::skip]
pub static BRICKWALL_LIMITER: UviModule = UviModule { id: ids::F_LIMITER, tag: "BrickwallLimiter", report: report_uvi_modifiers, build_effect: b_brickwall_limiter,
    attrs: &[Attr::num("Mix", 1.0), Attr::num("Release", 0.1), Attr::num("Threshold", 0.0), Attr::num("Margin", -0.3)],
};
#[rustfmt::skip]
pub static LIMITER: UviModule = UviModule { id: ids::F_LIMITER, tag: "Limiter", report: report_uvi_modifiers, build_effect: b_limiter,
    attrs: &[Attr::num("Mix", 1.0), Attr::num("Release", 0.1), Attr::num("Threshold", 0.0), Attr::num("Ceiling", -0.1), Attr::num("Gain", 0.0)],
};
#[rustfmt::skip]
pub static THREE_BAND_LIMITER: UviModule = UviModule { id: ids::F_LIMITER, tag: "ThreeBandLimiter", report: report_uvi_modifiers, build_effect: b_three_band_limiter,
    attrs: &[Attr::num("LowMidFreq", 250.0), Attr::num("MidHighFreq", 3500.0), Attr::num("Margin0", 0.0), Attr::num("Margin1", 0.0), Attr::num("Margin2", 0.0), Attr::num("Mix0", 1.0), Attr::num("Mix1", 1.0), Attr::num("Mix2", 1.0), Attr::num("Release0", 0.08), Attr::num("Release1", 0.08), Attr::num("Release2", 0.08), Attr::num("Threshold0", -3.0), Attr::num("Threshold1", -3.0), Attr::num("Threshold2", -3.0)],
};
#[rustfmt::skip]
pub static UVI_MASTERING: UviModule = UviModule { id: ids::F_LIMITER, tag: "UVIMastering", report: report_uvi_modifiers, build_effect: b_uvi_mastering,
    attrs: &[Attr::num("LowMidFreq", 250.0), Attr::num("MidHighFreq", 3500.0), Attr::num("CompAttack", 0.01), Attr::num("CompThres", -12.0), Attr::num("HighVolume", 0.0), Attr::num("LimiterThres", -1.0), Attr::num("LowVolume", 0.0), Attr::num("MediumVolume", 0.0), Attr::num("TubeAmount", 0.0)],
};
#[rustfmt::skip]
pub static LOUDNESS_METER: UviModule = UviModule { id: ids::F_ANALYZER, tag: "LoudnessMeter", report: report_analyzer, build_effect: b_analyzer,
    attrs: &[Attr::flag("Bypass")],
};
#[rustfmt::skip]
pub static PHASE_METER: UviModule = UviModule { id: ids::F_ANALYZER, tag: "PhaseMeter", report: report_analyzer, build_effect: b_analyzer,
    attrs: &[Attr::num("RefreshRate", 30.0), Attr::num("AmpMode", 0.0), Attr::num("Decay", 0.5)],
};
#[rustfmt::skip]
pub static SPECTRUM_ANALYZER: UviModule = UviModule { id: ids::F_ANALYZER, tag: "SpectrumAnalyzer", report: report_analyzer, build_effect: b_analyzer,
    attrs: &[Attr::num("RefreshRate", 30.0), Attr::num("LogFFTSize", 11.0), Attr::num("MaxDecibels", 0.0), Attr::num("RangeDecibels", 96.0), Attr::num("WindowType", 0.0), Attr::num("GraphType", 0.0), Attr::num("XScaleType", 0.0)],
};
#[rustfmt::skip]
pub static SPECTROGRAM_ANALYZER: UviModule = UviModule { id: ids::F_ANALYZER, tag: "SpectrogramAnalyzer", report: report_analyzer, build_effect: b_analyzer,
    attrs: &[Attr::num("RefreshRate", 30.0), Attr::num("LogFFTSize", 11.0), Attr::num("MaxDecibels", 0.0), Attr::num("RangeDecibels", 96.0), Attr::num("WindowType", 0.0), Attr::num("ColorMap", 0.0), Attr::num("Duration", 4.0), Attr::flag("Freeze")],
};
#[rustfmt::skip]
pub static TUNER: UviModule = UviModule { id: ids::F_ANALYZER, tag: "Tuner", report: report_analyzer, build_effect: b_analyzer,
    attrs: &[Attr::num("RefreshRate", 30.0), Attr::num("FreqMax", 4000.0), Attr::num("FreqMin", 40.0)],
};
