//! UVI pitch, resonator, granular, and creative modules (9 elements).
//! Every XML tag and attribute name matches UVI Workstation 4.0.9 (`uvi_abi.toml`).

use kontra_format::Notes;
use kontra_ir as ir;
use roxmltree::Node;

use super::{Attr, UviModule, db_lin, eff, flag, ids, mk_filter, p, report_uvi_modifiers};

fn harmonic_resonators_report(node: Node, notes: &mut Notes) -> Result<(), String> {
    if flag(node, "BandEnable5") || flag(node, "BandEnable6") {
        notes.add(ir::Impact::Audible, "HarmonicResonators bands 5-6", "");
    }
    report_uvi_modifiers(node, notes)
}

#[rustfmt::skip]
fn b_harmonic_resonators(v: &[f32], cur: &ir::Effect) -> Option<ir::Effect> {
    let root = 440.0 * 2.0_f32.powf((p(v, 20, 60.0).clamp(12.0, 108.0) - 69.0) / 12.0);
    let (mut ratio, mut active, mut gain_sum) = ([1.0f32; 4], 0u32, 0.0f32);
    for (i, r) in ratio.iter_mut().enumerate() {
        if p(v, 4 + i, 1.0) > 0.5 {
            active += 1;
            *r = 2.0_f32.powf((p(v, i, 0.0) + p(v, 8 + i, 0.0) * 0.01) / 12.0).clamp(0.25, 8.0);
            gain_sum += p(v, 12 + i, 1.0).clamp(0.0, 2.0);
        }
    }
    let avg_gain = if active > 0 { gain_sum / active as f32 } else { 0.0 };
    let bank = ir::CombBank::tuned(root, ratio, [1.0; 4], 0.2 + p(v, 16, 0.5).clamp(0.0, 1.0) * 0.78, (active.max(1) as f32 / 4.0) * avg_gain.clamp(0.0, 2.0), 1.0 - p(v, 21, 0.5).clamp(0.0, 1.0), p(v, 19, 0.0), p(v, 18, 0.5));
    Some(eff(ir::EffectKind::CombBank(bank), cur, db_lin(p(v, 17, 0.0).clamp(-24.0, 24.0)), 0.0))
}
#[rustfmt::skip]
fn b_freq_shifter(v: &[f32], cur: &ir::Effect) -> Option<ir::Effect> {
    let mix = p(v, 0, 0.5).clamp(0.0, 1.0);
    let hp = if p(v, 7, 0.0) > 0.5 { p(v, 8, 80.0).clamp(20.0, 8000.0) } else if p(v, 3, 0.0) > 0.5 { p(v, 4, 200.0).clamp(20.0, 8000.0) } else { 20.0 };
    let shift = (p(v, 2, 0.0) + p(v, 5, 0.0)).clamp(-5000.0, 5000.0);
    Some(eff(ir::EffectKind::RingMod(ir::RingMod::carrier(shift, p(v, 1, 0.0).clamp(-1.0, 1.0), 1.0, 0.0, hp, mix * db_lin(p(v, 9, 0.0).clamp(-24.0, 12.0)), 1.0 - mix, ir::RingSource::Oscillator)), cur, 1.0, 0.0))
}
#[rustfmt::skip]
fn b_harmonizer(v: &[f32], cur: &ir::Effect) -> Option<ir::Effect> {
    let (mut semi, mut mix) = (0.0f32, 0.0f32);
    for (i, &di) in [0usize, 2, 3, 4, 5].iter().enumerate() {
        if p(v, 6 + i, if i == 0 { 1.0 } else { 0.0 }) > 0.5 { let g = p(v, 11 + i, 0.5).clamp(0.0, 1.0); if g > mix { (mix, semi) = (g, p(v, di, 0.0)); } }
    }
    Some(eff(ir::EffectKind::TransposeStretch(ir::TransposeStretch::pitch(semi, p(v, 1, 0.04) * 1000.0, mix)), cur, 1.0, 0.0))
}
#[rustfmt::skip]
fn b_shifter(v: &[f32], c: &ir::Effect) -> Option<ir::Effect> { let raw = p(v, 3, 0.0) + p(v, 2, 0.0) * 0.01; Some(eff(ir::EffectKind::TransposeStretch(ir::TransposeStretch::pitch(if p(v, 4, 0.0) > 0.5 { raw.round() } else { raw }, p(v, 1, 0.04) * 1000.0, p(v, 0, 0.5))), c, 1.0, 0.0)) }
#[rustfmt::skip]
fn b_granulizer(v: &[f32], c: &ir::Effect) -> Option<ir::Effect> { let s = p(v, 1, 0.0) + p(v, 2, 0.0) * 0.01; Some(eff(ir::EffectKind::ReverseGrain(ir::ReverseGrain::grain(p(v, 5, 1.0), p(v, 11, 0.08) * 1000.0, 2.0_f32.powf(s.clamp(-24.0, 24.0) / 12.0), p(v, 8, 0.0) < 0.0, p(v, 0, 0.5))), c, 1.0, 0.0)) }
#[rustfmt::skip]
fn b_beat_repeat(v: &[f32], c: &ir::Effect) -> Option<ir::Effect> { Some(eff(ir::EffectKind::BeatMasher(ir::BeatMasher::repeat(p(v, 4, 0.5), 1.0 - p(v, 2, 0.05).clamp(0.0, 0.9), p(v, 1, 1.0) > 0.5, p(v, 0, 0.5))), c, 1.0, 0.0)) }
#[rustfmt::skip]
fn b_robotizer(v: &[f32], c: &ir::Effect) -> Option<ir::Effect> {
    let (m, dp) = (p(v, 0, 0.5).clamp(0.0, 1.0), p(v, 3, 0.6).clamp(0.0, 1.0));
    Some(eff(ir::EffectKind::RingMod(ir::RingMod::carrier(p(v, 1, 120.0).clamp(20.0, 4000.0), 0.0, 0.0, 0.2 + p(v, 4, 0.3).clamp(0.0, 1.0) * 2.0, p(v, 2, 80.0).clamp(20.0, 4000.0), m * dp, 1.0 - m, ir::RingSource::Modulated { edge: dp, fm_ms: p(v, 4, 0.3).clamp(0.0, 1.0) * 4.0, lfo_rate: ir::Rate::Hz(2.0), lfo_depth: dp * 0.5, lfo_square: false })), c, 1.0, 0.0))
}
#[rustfmt::skip]
fn b_talk_box(v: &[f32], c: &ir::Effect) -> Option<ir::Effect> { Some(eff(ir::EffectKind::Formant(ir::Formant::physical(p(v, 3, 0.0) / 4.0, p(v, 0, 2.0) / 5.0, (p(v, 1, 1000.0).clamp(20.0, 20_000.0).log2() - 6.0) / 8.0, p(v, 2, 0.0) > 0.5)), c, 1.0, 0.0)) }
#[rustfmt::skip]
fn b_rez(v: &[f32], c: &ir::Effect) -> Option<ir::Effect> { let (pass, k) = (match p(v, 3, 0.0).round() as i32 { 1 => ir::Pass::High, 2 => ir::Pass::Band, 3 => ir::Pass::Notch, _ => ir::Pass::Low }, (1.0 / p(v, 0, 2.0).max(0.2)).clamp(0.04, 2.0)); Some(eff(ir::EffectKind::Filter(mk_filter(pass, p(v, 1, 1000.0), 2, None, k, if pass == ir::Pass::Band { k } else { 1.0 })), c, 1.0, 0.0)) }

#[rustfmt::skip]
pub static HARMONIC_RESONATORS: UviModule = UviModule { id: ids::HARMONIC_RESONATORS, tag: "HarmonicResonators", report: harmonic_resonators_report, build_effect: b_harmonic_resonators,
    attrs: &[Attr::num("BandCoarse1", 0.0), Attr::num("BandCoarse2", 7.0), Attr::num("BandCoarse3", 12.0), Attr::num("BandCoarse4", 19.0), Attr::flag_on("BandEnable1"), Attr::flag_on("BandEnable2"), Attr::flag_on("BandEnable3"), Attr::flag_on("BandEnable4"), Attr::num("BandFine1", 0.0), Attr::num("BandFine2", 0.0), Attr::num("BandFine3", 0.0), Attr::num("BandFine4", 0.0), Attr::num("BandGain1", 1.0), Attr::num("BandGain2", 0.8), Attr::num("BandGain3", 0.6), Attr::num("BandGain4", 0.5), Attr::num("Decay", 0.5), Attr::num("Gain", 0.0), Attr::num("Mix", 0.5), Attr::num("ModDepth", 0.0), Attr::num("Note", 60.0), Attr::num("Tone", 0.5)],
};
#[rustfmt::skip]
pub static FREQ_SHIFTER: UviModule = UviModule { id: ids::F_PITCH, tag: "FreqShifter", report: report_uvi_modifiers, build_effect: b_freq_shifter,
    attrs: &[Attr::num("Mix", 0.5), Attr::num("ChannelSpread", 0.0), Attr::num("CoarseFreq", 0.0), Attr::flag("CrossoverEnabled"), Attr::num("CrossoverFreq", 200.0), Attr::num("FineFreq", 0.0), Attr::flag("Mirror"), Attr::flag("PreHighPassEnabled"), Attr::num("PreHighPassFreq", 80.0), Attr::num("WetGain", 0.0)],
};
#[rustfmt::skip]
pub static HARMONIZER: UviModule = UviModule { id: ids::F_PITCH, tag: "Harmonizer", report: report_uvi_modifiers, build_effect: b_harmonizer,
    attrs: &[Attr::num("Detune0", 0.0), Attr::num("GrainSize", 0.04), Attr::num("Detune1", 4.0), Attr::num("Detune2", 7.0), Attr::num("Detune3", 12.0), Attr::num("Detune4", -12.0), Attr::flag_on("Enabled0"), Attr::flag("Enabled1"), Attr::flag("Enabled2"), Attr::flag("Enabled3"), Attr::flag("Enabled4"), Attr::num("Gain0", 0.5), Attr::num("Gain1", 0.5), Attr::num("Gain2", 0.5), Attr::num("Gain3", 0.5), Attr::num("Gain4", 0.5)],
};
#[rustfmt::skip]
pub static SHIFTER: UviModule = UviModule { id: ids::F_PITCH, tag: "Shifter", report: report_uvi_modifiers, build_effect: b_shifter,
    attrs: &[Attr::num("Mix", 0.5), Attr::num("GrainSize", 0.04), Attr::num("FineTune", 0.0), Attr::num("Detune", 0.0), Attr::flag("QuantizeTune")],
};
#[rustfmt::skip]
pub static GRANULIZER: UviModule = UviModule { id: ids::F_PITCH, tag: "Granulizer", report: report_uvi_modifiers, build_effect: b_granulizer,
    attrs: &[Attr::num("Mix", 0.5), Attr::num("CoarseTune", 0.0), Attr::num("FineTune", 0.0), Attr::num("Delay", 0.1), Attr::num("DelaySpread", 0.0), Attr::num("Density", 1.0), Attr::flag("DensityCompensation"), Attr::num("DetuneSpread", 0.0), Attr::num("Direction", 1.0), Attr::num("Feedback", 0.0), Attr::num("Jitter", 0.0), Attr::num("Period", 0.08)],
};
#[rustfmt::skip]
pub static BEAT_REPEAT: UviModule = UviModule { id: ids::F_CREATIVE, tag: "BeatRepeat", report: report_uvi_modifiers, build_effect: b_beat_repeat,
    attrs: &[Attr::num("Mix", 0.5), Attr::flag_on("Active"), Attr::num("FadeTime", 0.05), Attr::flag("SyncToHost"), Attr::num("Time", 0.5)],
};
#[rustfmt::skip]
pub static ROBOTIZER: UviModule = UviModule { id: ids::F_CREATIVE, tag: "Robotizer", report: report_uvi_modifiers, build_effect: b_robotizer,
    attrs: &[Attr::num("Mix", 0.5), Attr::num("Freq", 120.0), Attr::num("Cutoff", 80.0), Attr::num("Depth", 0.6), Attr::num("FM", 0.3)],
};
#[rustfmt::skip]
pub static TALK_BOX: UviModule = UviModule { id: ids::F_CREATIVE, tag: "TalkBox", report: report_uvi_modifiers, build_effect: b_talk_box,
    attrs: &[Attr::num("Q", 2.0), Attr::num("Freq", 1000.0), Attr::num("FilterMode", 0.0), Attr::num("VowelMode", 0.0)],
};
#[rustfmt::skip]
pub static REZ: UviModule = UviModule { id: ids::F_CREATIVE, tag: "Rez", report: report_uvi_modifiers, build_effect: b_rez,
    attrs: &[Attr::num("Q", 2.0), Attr::num("Freq", 1000.0), Attr::flag("KeyTracking"), Attr::num("Mode", 0.0)],
};
