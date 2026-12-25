//! UVI's DualDelay onto `ir::Delay`. The laws are UVIWorkstation's DualDelay
//! engine: parameter setters [ref]..[ref] (ids from [ref])
//! and the audio method [ref]. Per block:
//! - the time is `DelayTime` seconds, or synced quarter notes, at most 5 s;
//! - `line = fb·(rotate(Rotation°)·heads + In·input)`, where `In` rotates by
//!   `InputRotation·45°` after an M/S width of `InputWidth`, and `fb` is
//!   Feedback, split by FeedbackRatio (the side it is negative on keeps all);
//! - each line runs a one-pole high-pass at LowCut and a
//!   one-pole low-pass at HighCut ([ref], `e^(−2π·f/rate)`);
//! - `out = √Mix·Out·heads + √(1 − Mix)·input`, where `Out` rotates by
//!   `OutputRotation·45°` and then applies an M/S width of `OutputWidth`.
//!
//! Rotations are `[[cos, −sin], [sin, cos]]` ([ref] over sincos
//! [ref]); the width `R(45°)·diag(1, w)·R(−45°)` ([ref],
//! [ref], constants [ref]/40) is the mid/side matrix below.

use std::f64::consts::FRAC_PI_4;

use kontra_format::Notes;
use kontra_ir as ir;
use kontra_law::common::SQUARE_ROOT;
use roxmltree::Node;

use super::{Attr, DELAY_BASE, DUAL_DELAY_MAX_S, UviModule, eff, ids, num};

/// DualDelay: `[DelayTime, HighCut, LowCut, ModRate, Mix, Feedback, FeedbackRatio,
/// InputWidth, InputRotation, Rotation, OutputWidth, OutputRotation, SyncToHost,
/// PeakFreq, PeakGain, PeakQ, ModDepth, ModChannelOffset, DelayRatio, Interpolation]`.
#[rustfmt::skip]
pub static DUAL_DELAY: UviModule = UviModule {
    id: ids::DUAL_DELAY, tag: "DualDelay", report: dual_delay_report,
    attrs: &[
        Attr::num("DelayTime", 0.5), Attr::num("HighCut", 20_000.0), Attr::num("LowCut", 0.0), Attr::num("ModRate", 1.0),
        Attr::num("Mix", 1.0), Attr::num("Feedback", 0.3), Attr::num("FeedbackRatio", 0.0), Attr::num("InputWidth", 1.0),
        Attr::num("InputRotation", 0.0), Attr::num("Rotation", 0.0), Attr::num("OutputWidth", 1.0), Attr::num("OutputRotation", 0.0),
        Attr::flag("SyncToHost"), Attr::num("PeakFreq", 1000.0), Attr::num("PeakGain", 0.0), Attr::num("PeakQ", 1.0),
        Attr::num("ModDepth", 0.0), Attr::num("ModChannelOffset", 0.0), Attr::num("DelayRatio", 0.0), Attr::num("Interpolation", 1.0),
    ],
    build_effect: |p, current| {
        let [time, high_cut, low_cut, mod_rate, mix, feedback, ratio, in_width, in_rot, rot_deg, out_width, out_rot, synced, peak_freq, peak_gain, peak_q, mod_depth, mod_offset, delay_ratio, _interp] = *p else { return None };
        let rot = |rad: f32| -> ir::Matrix { let (s, c) = rad.sin_cos(); [[c, -s], [s, c]] };
        let wid = |w: f32| -> ir::Matrix { let (a, b) = ((1.0 + w) / 2.0, (1.0 - w) / 2.0); [[a, b], [b, a]] };
        let mul = |a: ir::Matrix, [[b00, b01], [b10, b11]]: ir::Matrix| a.map(|[x, y]| [x * b00 + y * b10, x * b01 + y * b11]);
        let ratio = ratio.clamp(-1.0, 1.0);
        let [fb0, fb1] = if ratio <= 0.0 { [(1.0 + ratio) * feedback, feedback] } else { [feedback, (1.0 - ratio) * feedback] };
        let quarter = FRAC_PI_4 as f32;
        let (input, output, fb_rot) = (mul(rot(in_rot * quarter), wid(in_width)), mul(wid(out_width), rot(out_rot * quarter)), rot(rot_deg.to_radians()));
        let scale = |[top, bottom]: ir::Matrix| [top.map(|x| x * fb0), bottom.map(|x| x * fb1)];
        let (time, mix, dr) = (f64::from(time).max(0.0), mix.clamp(0.0, 1.0), delay_ratio.clamp(-1.0, 1.0));
        // DelayRatio (-1..=1) scales L (<0) or R (>0) relative to `time` (`L = base - spread`, `R = base + spread`).
        let (delay_time, spread_ms) = if synced > 0.5 {
            let beats = time as f32;
            (ir::DelayTime::Beats(beats * (1.0 - 0.5 * dr.abs())), -0.5 * dr * (beats * 500.0))
        } else {
            let base_ms = (time.min(DUAL_DELAY_MAX_S) * 1000.0) as f32;
            (ir::DelayTime::Ms(base_ms * (1.0 - 0.5 * dr.abs())), -0.5 * dr * base_ms)
        };
        let depth_ms = mod_depth.clamp(0.0, 1.0) * 10.0;
        let phase = if mod_depth > 0.0 { mod_offset.clamp(0.0, 1.0) * 0.5 } else { 0.0 };
        let high_shelf = (peak_gain.abs() > 1e-4).then(|| ir::Bell {
            shape: ir::Shape::Peak, hz: peak_freq.clamp(20.0, 20_000.0), q: peak_q.clamp(0.1, 10.0), gain_db: peak_gain.clamp(-24.0, 24.0),
        });
        let delay = ir::Delay {
            time: delay_time, depth_ms, input: scale(input), feedback: scale(fb_rot), output,
            damping_hz: high_cut, low_cut_hz: low_cut.max(0.0), high_shelf, spread_ms,
            rate: ir::Rate::Hz(mod_rate), phase,
            ..DELAY_BASE
        };
        Some(eff(
            ir::EffectKind::Delay(delay),
            current,
            SQUARE_ROOT.eval(mix),
            SQUARE_ROOT.eval(1.0 - mix),
        ))
    },
};

/// Non-linear `Interpolation` modes (other than 1) are reported when set.
fn dual_delay_report(node: Node, notes: &mut Notes) -> Result<(), String> {
    if num(node, "Interpolation", 1.0)? != 1.0 {
        notes.add(ir::Impact::Audible, "dual delay Interpolation", "");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::super::load_one;
    use super::*;

    fn delay(attributes: &str) -> (ir::Effect, ir::Delay) {
        let xml = format!("<DualDelay {attributes}/>");
        let doc = roxmltree::Document::parse(&xml).unwrap();
        let e = load_one(doc.root_element(), &mut Notes::default()).unwrap();
        let ir::EffectKind::Delay(d) = e.kind.clone() else {
            panic!("{:?}", e.kind)
        };
        (e, d)
    }

    fn near(a: ir::Matrix, b: ir::Matrix) -> bool {
        a.iter()
            .flatten()
            .zip(b.iter().flatten())
            .all(|(x, y)| (x - y).abs() < 1e-6)
    }

    #[test]
    fn the_corpus_setting_ping_pongs_a_centred_source_from_the_right() {
        // Augmented Orchestra's most common DualDelay (248 programs).
        let (e, d) = delay(
            r#"SyncToHost="1" DelayTime="0.5" LowCut="27.361252" HighCut="2630"
               Feedback="0.41065004" Mix="1" Rotation="90" InputWidth="1" OutputWidth="1"
               InputRotation="1" OutputRotation="0""#,
        );
        assert_eq!(d.time, ir::DelayTime::Beats(0.5));
        assert_eq!((e.output, e.dry), (1.0, 0.0));
        assert_eq!((d.damping_hz, d.low_cut_hz), (2630.0, 27.361252));
        let (g, h) = (0.41065004, 0.41065004 * std::f32::consts::FRAC_1_SQRT_2);
        // A mono input (L = R) enters only the right line, at fb·√2.
        assert!(near(d.input, [[h, -h], [h, h]]), "{:?}", d.input);
        // The right head returns, negated, into the left line, and the left
        // one into the right.
        assert!(near(d.feedback, [[0.0, -g], [g, 0.0]]), "{:?}", d.feedback);
        assert!(near(d.output, ir::IDENTITY));
    }

    #[test]
    fn widths_scale_the_side_and_the_feedback_ratio_trims_one_line() {
        let (e, d) = delay(
            r#"DelayTime="0.25" Feedback="0.5" FeedbackRatio="0.5" Mix="0.25"
               InputWidth="0.5" OutputWidth="0" Rotation="0" InputRotation="0""#,
        );
        assert_eq!(d.time, ir::DelayTime::Ms(250.0));
        assert_eq!((e.output, e.dry), (0.5, 0.75f32.sqrt()));
        assert!(
            near(d.input, [[0.375, 0.125], [0.0625, 0.1875]]),
            "{:?}",
            d.input
        );
        assert!(near(d.feedback, [[0.5, 0.0], [0.0, 0.25]]));
        assert!(near(d.output, [[0.5, 0.5], [0.5, 0.5]]));
    }

    #[test]
    fn corpus_dual_delay_attrs_are_consumed_and_mod_offset_sets_phase_when_modulated() {
        let xml = r#"<DualDelay SyncToHost="1" DelayTime="0.5" LowCut="27.361252" HighCut="2630"
            PeakFreq="1000" PeakGain="0" PeakQ="1" Feedback="0.41065004" Mix="1" Rotation="90"
            InputWidth="1" OutputWidth="1" DelayRatio="0" FeedbackRatio="0" InputRotation="1"
            OutputRotation="0" ModDepth="0" ModRate="1" ModChannelOffset="1" Interpolation="1"/>"#;
        let doc = roxmltree::Document::parse(xml).unwrap();
        let mut notes = Notes::default();
        let e = load_one(doc.root_element(), &mut notes).unwrap();
        assert!(notes.finish().is_empty());
        let ir::EffectKind::Delay(d) = e.kind else {
            panic!("{e:?}")
        };
        assert_eq!(d.phase, 0.0);

        let mod_xml = r#"<DualDelay DelayTime="0.25" ModDepth="0.5" ModRate="2" ModChannelOffset="1" Interpolation="0"/>"#;
        let mod_doc = roxmltree::Document::parse(mod_xml).unwrap();
        let mut mod_notes = Notes::default();
        let mod_e = load_one(mod_doc.root_element(), &mut mod_notes).unwrap();
        let ir::EffectKind::Delay(mod_d) = mod_e.kind else {
            panic!("{mod_e:?}")
        };
        assert!((mod_d.phase - 0.5).abs() < 1e-6, "{}", mod_d.phase);
        assert!((mod_d.depth_ms - 5.0).abs() < 1e-6, "{}", mod_d.depth_ms);
        let diags = mod_notes.finish();
        assert!(!diags.iter().any(|d| d.feature == "dual delay ModDepth"));
        assert!(
            diags
                .iter()
                .any(|d| d.feature == "dual delay Interpolation")
        );
    }
}
