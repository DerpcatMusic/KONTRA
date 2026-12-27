//! Additional single-encoding UVI effect modules (`Chorus`, `WhiteChorus`,
//! `AnalogChorus`, `SimpleDelay`, `Buzz`, `DelayBBD`, `Rotary`, `Redux`,
//! `BitCrusher`, `AutoWah`, `RingModulator`, `BiquadFilter`, `CompExp`, `Compressor`).
//! Every XML tag and attribute name matches UVI Workstation 4.0.9 (`uvi_abi.toml`).

use kontra_format::Notes;
use kontra_ir as ir;
use roxmltree::Node;

use super::{Attr, DELAY_BASE, UviModule, eff, flag, ids, mk_ensemble, mk_filter, num, p};

#[allow(clippy::too_many_arguments)]
fn build_delay(
    time: f32,
    fb: f32,
    hi: f32,
    lo: f32,
    wet: f32,
    dry: f32,
    sp: f32,
    ns: f32,
    sync: bool,
    cur: &ir::Effect,
) -> ir::Effect {
    let fb = fb.clamp(-0.98, 0.98);
    let d = ir::Delay {
        time: if sync {
            ir::DelayTime::Beats(time.max(0.01))
        } else {
            ir::DelayTime::Ms(time.clamp(0.001, 5.0) * 1000.0)
        },
        feedback: [[fb, 0.0], [0.0, fb]],
        damping_hz: hi.clamp(100.0, 20_000.0),
        low_cut_hz: lo.clamp(0.0, 10_000.0),
        noise: [ns.clamp(0.0, 1.0); 2],
        spread_ms: sp.clamp(0.0, 50.0),
        rate: ir::Rate::Hz(0.5),
        ..DELAY_BASE
    };
    eff(ir::EffectKind::Delay(d), cur, wet, dry)
}
fn chorus_report(node: Node, notes: &mut Notes) -> Result<(), String> {
    if flag(node, "SyncToHost") {
        notes.add(ir::Impact::Audible, "Chorus SyncToHost", "");
    }
    Ok(())
}
fn white_chorus_report(node: Node, notes: &mut Notes) -> Result<(), String> {
    if num(node, "Edge", 0.0)? != 0.0
        || num(node, "Mode", 0.0)? != 0.0
        || num(node, "LowGain", 0.0)? != 0.0
    {
        notes.add(ir::Impact::Audible, "WhiteChorus voicing approximation", "");
    }
    Ok(())
}
fn analog_chorus_report(node: Node, notes: &mut Notes) -> Result<(), String> {
    if num(node, "TransientEnhancement", 0.0)? != 0.0 {
        notes.add(ir::Impact::Audible, "AnalogChorus TransientEnhancement", "");
    }
    Ok(())
}
fn simple_delay_report(_node: Node, _notes: &mut Notes) -> Result<(), String> {
    Ok(())
}
fn buzz_report(node: Node, notes: &mut Notes) -> Result<(), String> {
    if num(node, "Trash", 0.0)? > 0.0 || num(node, "DistortionMode", 0.0)? != 0.0 {
        notes.add(
            ir::Impact::Audible,
            "Buzz tape saturation approximation",
            "",
        );
    }
    Ok(())
}
fn delay_bbd_report(node: Node, notes: &mut Notes) -> Result<(), String> {
    if num(node, "Drive", 0.0)? > 0.0
        || num(node, "CompandRatio", 0.0)? != 0.0
        || num(node, "BBDSize", 0.0)? != 0.0
    {
        notes.add(
            ir::Impact::Audible,
            "DelayBBD analog compander/clock approximation",
            "",
        );
    }
    Ok(())
}
fn rotary_report(node: Node, notes: &mut Notes) -> Result<(), String> {
    if num(node, "BoxReverb", 0.0)? != 0.0 || num(node, "Drive", 0.0)? != 0.0 {
        notes.add(
            ir::Impact::Audible,
            "Rotary BoxReverb/Drive approximation",
            "",
        );
    }
    Ok(())
}
fn redux_report(node: Node, notes: &mut Notes) -> Result<(), String> {
    if num(node, "FilterMode", 0.0)? != 0.0 || num(node, "FilterRes", 0.707)? > 0.75 {
        notes.add(
            ir::Impact::Audible,
            "Redux filter mode/resonance approximation",
            "",
        );
    }
    Ok(())
}
fn bit_crusher_report(node: Node, notes: &mut Notes) -> Result<(), String> {
    if num(node, "Drive", 0.0)? != 0.0 || num(node, "Cutoff", 20_000.0)? < 19_999.0 {
        notes.add(
            ir::Impact::Audible,
            "BitCrusher Drive/Cutoff approximation",
            "",
        );
    }
    Ok(())
}
fn auto_wah_report(node: Node, notes: &mut Notes) -> Result<(), String> {
    if num(node, "Drive", 0.0)? != 0.0 {
        notes.add(ir::Impact::Audible, "AutoWah Drive approximation", "");
    }
    Ok(())
}
fn ring_modulator_report(_node: Node, _notes: &mut Notes) -> Result<(), String> {
    Ok(())
}
fn compressor_report(_node: Node, _notes: &mut Notes) -> Result<(), String> {
    Ok(())
}
fn biquad_filter_report(node: Node, notes: &mut Notes) -> Result<(), String> {
    if flag(node, "KeyTracking") {
        notes.add(ir::Impact::Audible, "BiquadFilter KeyTracking on bus", "");
    }
    Ok(())
}
fn comp_exp_report(node: Node, notes: &mut Notes) -> Result<(), String> {
    if num(node, "GateRatio", 1.0)? > 1.0 && num(node, "GateThreshold", -100.0)? > -90.0 {
        notes.add(ir::Impact::Audible, "CompExp downward expander gate", "");
    }
    Ok(())
}

#[rustfmt::skip]
fn b_chorus(v: &[f32], c: &ir::Effect) -> Option<ir::Effect> { Some(mk_ensemble(p(v, 0, 0.5), p(v, 1, 0.5), (p(v, 2, 0.01) * 1000.0).clamp(1.0, 40.0), 0.0, p(v, 3, 0.5), 0.7, c)) }
#[rustfmt::skip]
fn b_white_chorus(v: &[f32], c: &ir::Effect) -> Option<ir::Effect> { Some(mk_ensemble(p(v, 0, 0.7), p(v, 1, 0.5), 8.0, p(v, 8, 0.0) * 0.4, p(v, 2, 0.5), (p(v, 3, 4.0) / 7.0).clamp(0.2, 1.0), c)) }
#[rustfmt::skip]
fn b_analog_chorus(v: &[f32], c: &ir::Effect) -> Option<ir::Effect> { Some(mk_ensemble(p(v, 0, 0.6), p(v, 1, 0.5), 6.0, 0.0, 0.5, p(v, 2, 1.0), c)) }
#[rustfmt::skip]
fn b_simple_delay(v: &[f32], c: &ir::Effect) -> Option<ir::Effect> { let m = p(v, 3, 0.5).clamp(0.0, 1.0); Some(build_delay(p(v, 0, 0.25), p(v, 1, 0.35), p(v, 2, 12_000.0), 0.0, m, 1.0 - m, 0.0, 0.0, p(v, 4, 0.0) > 0.5, c)) }
#[rustfmt::skip]
fn b_buzz(v: &[f32], c: &ir::Effect) -> Option<ir::Effect> { Some(build_delay(p(v, 0, 0.1), p(v, 1, 0.4), (20_000.0 * (1.0 - p(v, 5, 0.0).clamp(0.0, 0.9))).max(400.0), 0.0, p(v, 3, 0.5).clamp(0.0, 2.0), p(v, 2, 1.0).clamp(0.0, 2.0), p(v, 4, 0.0) * 20.0, 0.0, p(v, 8, 0.0) > 0.5, c)) }
#[rustfmt::skip]
fn b_delay_bbd(v: &[f32], c: &ir::Effect) -> Option<ir::Effect> { let m = p(v, 3, 0.5).clamp(0.0, 1.0); Some(build_delay(p(v, 0, 0.25), p(v, 1, 0.4), p(v, 2, 8000.0), 80.0, m, 1.0 - m, 0.0, p(v, 5, 0.0), p(v, 4, 0.0) > 0.5, c)) }
#[rustfmt::skip]
fn b_rotary(v: &[f32], c: &ir::Effect) -> Option<ir::Effect> {
    let (s, h, bal) = (p(v, 1, 0.8), p(v, 2, 6.0), p(v, 4, 0.5) / (p(v, 4, 0.5) + p(v, 5, 0.5)).max(1e-3));
    Some(eff(ir::EffectKind::Rotary(ir::Rotary::physical(p(v, 0, 0.0) > 0.5, h, s, h * 0.85, s * 0.85, 1.0, 1.5, p(v, 3, 800.0), bal, p(v, 6, 0.5), 1.0)), c, 1.0, 0.0))
}
#[rustfmt::skip]
fn b_redux(v: &[f32], c: &ir::Effect) -> Option<ir::Effect> { Some(eff(ir::EffectKind::Crush(ir::Crush::converter(p(v, 0, 48_000.0), p(v, 1, 24.0), p(v, 4, 0.0), p(v, 3, 0.0), 20_000.0, p(v, 6, 20_000.0), p(v, 7, 0.0), p(v, 5, 0.0) > 0.5, 0.0, p(v, 2, 1.0))), c, 1.0, 0.0)) }
#[rustfmt::skip]
fn b_bit_crusher(v: &[f32], c: &ir::Effect) -> Option<ir::Effect> { Some(eff(ir::EffectKind::Crush(ir::Crush::converter(p(v, 0, 48_000.0), p(v, 1, 24.0), 0.0, 0.0, 20_000.0, p(v, 3, 20_000.0), 0.0, false, p(v, 4, 0.0), p(v, 2, 1.0))), c, 1.0, 0.0)) }
#[rustfmt::skip]
fn b_auto_wah(v: &[f32], c: &ir::Effect) -> Option<ir::Effect> {
    let g = p(v, 3, 1.0);
    let db = if g > 0.0 { 20.0 * g.log10() } else { -60.0 };
    Some(eff(ir::EffectKind::AutoWah(ir::AutoWah::envelope(350.0, 0.75 + p(v, 2, 0.0).clamp(0.0, 1.0) * 0.25, p(v, 1, 0.5), 10.0, 120.0, p(v, 0, 2.5) / 10.0, db, ir::AutoWahMode::BandPass)), c, 1.0, 0.0))
}
#[rustfmt::skip]
fn b_ring_mod(v: &[f32], c: &ir::Effect) -> Option<ir::Effect> { let m = p(v, 1, 0.5).clamp(0.0, 1.0); Some(eff(ir::EffectKind::RingMod(ir::RingMod::carrier(p(v, 0, 100.0).clamp(0.1, 10_000.0), 0.0, 0.0, 0.0, 20.0, m, 1.0 - m, ir::RingSource::Oscillator)), c, 1.0, 0.0)) }
#[rustfmt::skip]
fn b_biquad(v: &[f32], c: &ir::Effect) -> Option<ir::Effect> {
    let (pass, k) = (match p(v, 2, 0.0).round() as i32 { 1 => ir::Pass::High, 2 => ir::Pass::Band, 3 => ir::Pass::Notch, _ => ir::Pass::Low }, (1.0 / p(v, 1, 0.707).max(0.1)).clamp(0.05, 4.0));
    Some(eff(ir::EffectKind::Filter(mk_filter(pass, p(v, 0, 1000.0), 1, None, k, if pass == ir::Pass::Band { k } else { 1.0 })), c, 1.0, 0.0))
}
#[rustfmt::skip]
fn b_comp_exp(v: &[f32], c: &ir::Effect) -> Option<ir::Effect> { Some(eff(ir::EffectKind::Compressor(ir::Compressor::physical(p(v, 0, 0.0), p(v, 1, 2.0), 2.0, p(v, 2, 0.01) * 1000.0, p(v, 3, 0.1) * 1000.0, p(v, 4, 0.0), if p(v, 6, 0.0) > 0.5 { 1.0 } else { 0.0 }, p(v, 5, 1.0), ir::CompLinkMode::StereoMax, ir::Detector::Input, None)), c, 1.0, 0.0)) }
#[rustfmt::skip]
fn b_compressor(v: &[f32], c: &ir::Effect) -> Option<ir::Effect> { Some(eff(ir::EffectKind::Compressor(ir::Compressor::physical(p(v, 0, 0.0), p(v, 1, 2.0), 2.0, p(v, 2, 0.01) * 1000.0, p(v, 3, 0.1) * 1000.0, p(v, 4, 0.0), 0.0, p(v, 5, 1.0), ir::CompLinkMode::StereoMax, ir::Detector::Input, None)), c, 1.0, 0.0)) }

#[rustfmt::skip]
pub static CHORUS: UviModule = UviModule { id: ids::CHORUS, tag: "Chorus", report: chorus_report, build_effect: b_chorus,
    attrs: &[Attr::num("Speed", 0.5), Attr::num("Depth", 0.5), Attr::num("DelayTime", 0.01), Attr::num("Mix", 0.5), Attr::flag("SyncToHost")],
};
#[rustfmt::skip]
pub static WHITE_CHORUS: UviModule = UviModule { id: ids::WHITE_CHORUS, tag: "WhiteChorus", report: white_chorus_report, build_effect: b_white_chorus,
    attrs: &[Attr::num("Speed", 0.7), Attr::num("Depth", 0.5), Attr::num("Mix", 0.5), Attr::num("NumVoices", 4.0), Attr::num("Tone", 0.5), Attr::num("Trim", 0.0), Attr::num("LowGain", 0.0), Attr::num("Crossover", 200.0), Attr::num("Edge", 0.0), Attr::num("Mode", 0.0)],
};
#[rustfmt::skip]
pub static ANALOG_CHORUS: UviModule = UviModule { id: ids::ANALOG_CHORUS, tag: "AnalogChorus", report: analog_chorus_report, build_effect: b_analog_chorus,
    attrs: &[Attr::num("Speed", 0.6), Attr::num("Intensity", 0.5), Attr::num("Width", 1.0), Attr::num("TransientEnhancement", 0.0)],
};
#[rustfmt::skip]
pub static SIMPLE_DELAY: UviModule = UviModule { id: ids::SIMPLE_DELAY, tag: "SimpleDelay", report: simple_delay_report, build_effect: b_simple_delay,
    attrs: &[Attr::num("DelayTime", 0.25), Attr::num("Feedback", 0.35), Attr::num("Cutoff", 12000.0), Attr::num("Mix", 0.5), Attr::flag("SyncToHost")],
};
#[rustfmt::skip]
pub static BUZZ: UviModule = UviModule { id: ids::BUZZ, tag: "Buzz", report: buzz_report, build_effect: b_buzz,
    attrs: &[Attr::num("Delay", 0.1), Attr::num("Feedback", 0.4), Attr::num("Dry", 1.0), Attr::num("Wet", 0.5), Attr::num("Spread", 0.0), Attr::num("Trash", 0.0), Attr::num("DistortionMode", 0.0), Attr::num("InterpolationTime", 0.01), Attr::flag("SyncToHost")],
};
#[rustfmt::skip]
pub static DELAY_BBD: UviModule = UviModule { id: ids::DELAY_BBD, tag: "DelayBBD", report: delay_bbd_report, build_effect: b_delay_bbd,
    attrs: &[Attr::num("Delay", 0.25), Attr::num("Feedback", 0.4), Attr::num("FilterCutoff", 8000.0), Attr::num("Mix", 0.5), Attr::flag("SyncToHost"), Attr::num("Noise", 0.0), Attr::num("Drive", 0.0), Attr::num("Blend", 0.5), Attr::num("Q", 0.707)],
};
#[rustfmt::skip]
pub static ROTARY: UviModule = UviModule { id: ids::ROTARY, tag: "Rotary", report: rotary_report, build_effect: b_rotary,
    attrs: &[Attr::num("SpeedMode", 0.0), Attr::num("ChoraleSpeed", 0.8), Attr::num("TremoloSpeed", 6.0), Attr::num("DrumCrossover", 800.0), Attr::num("HornVolume", 0.5), Attr::num("DrumVolume", 0.5), Attr::num("MicDistance", 0.5)],
};
#[rustfmt::skip]
pub static REDUX: UviModule = UviModule { id: ids::REDUX, tag: "Redux", report: redux_report, build_effect: b_redux,
    attrs: &[Attr::num("Frequency", 48000.0), Attr::num("Bits", 24.0), Attr::num("Mix", 1.0), Attr::num("Dither", 0.0), Attr::num("Jitter", 0.0), Attr::flag("Antialiasing"), Attr::num("FilterFreq", 20000.0), Attr::num("QuantizeLaw", 0.0)],
};
#[rustfmt::skip]
pub static BIT_CRUSHER: UviModule = UviModule { id: ids::BIT_CRUSHER, tag: "BitCrusher", report: bit_crusher_report, build_effect: b_bit_crusher,
    attrs: &[Attr::num("EffectiveSampleRate", 48000.0), Attr::num("BitSize", 24.0), Attr::num("Mix", 1.0), Attr::num("Cutoff", 20000.0), Attr::num("Drive", 0.0)],
};
#[rustfmt::skip]
pub static AUTO_WAH: UviModule = UviModule { id: ids::AUTO_WAH, tag: "AutoWah", report: auto_wah_report, build_effect: b_auto_wah,
    attrs: &[Attr::num("Q", 2.5), Attr::num("Sensitivity", 0.5), Attr::num("Drive", 0.0), Attr::num("Gain", 1.0)],
};
#[rustfmt::skip]
pub static RING_MODULATOR: UviModule = UviModule { id: ids::RING_MODULATOR, tag: "RingModulator", report: ring_modulator_report, build_effect: b_ring_mod,
    attrs: &[Attr::num("Freq", 100.0), Attr::num("Mix", 0.5)],
};
#[rustfmt::skip]
pub static BIQUAD_FILTER: UviModule = UviModule { id: ids::BIQUAD_FILTER, tag: "BiquadFilter", report: biquad_filter_report, build_effect: b_biquad,
    attrs: &[Attr::num("Freq", 1000.0), Attr::num("Q", 0.707), Attr::num("Mode", 0.0), Attr::flag("KeyTracking")],
};
#[rustfmt::skip]
pub static COMP_EXP: UviModule = UviModule { id: ids::COMP_EXP, tag: "CompExp", report: comp_exp_report, build_effect: b_comp_exp,
    attrs: &[Attr::num("CompThreshold", 0.0), Attr::num("CompRatio", 2.0), Attr::num("CompAttack", 0.01), Attr::num("CompRelease", 0.1), Attr::num("MakeUpGain", 0.0), Attr::num("Mix", 1.0), Attr::flag("AutoMakeUp")],
};
#[rustfmt::skip]
pub static COMPRESSOR: UviModule = UviModule { id: ids::COMPRESSOR, tag: "Compressor", report: compressor_report, build_effect: b_compressor,
    attrs: &[Attr::num("Threshold", 0.0), Attr::num("Ratio", 2.0), Attr::num("Attack", 0.01), Attr::num("Release", 0.1), Attr::num("MakeUp", 0.0), Attr::num("Mix", 1.0)],
};
