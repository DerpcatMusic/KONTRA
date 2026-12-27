//! Inserts the program's buses and chains run that are not a parallel path
//! and no [`super::super::models::UviModule`] loads: an `XpanderFilter` on
//! the explicit ladder (the keygroup's filter), a `CombFilter`, and the wet
//! share of a `FeedbackMachine` (its chain is laid like an effect rack's;
//! see `Translator::lay`).
//!
//! ponytail, unverified (no UVI render oracle): `CombFilter` is
//! one feedback comb at `Freq` Hz with `Q` as its loop gain (a one-voice
//! [`ir::CombBank`]); a `FeedbackMachine`'s own delay (milliseconds in every
//! corpus program) is dropped, and its loop is reported when `Feedback` is
//! above 0.

use kontra_format::Notes;
use kontra_ir as ir;
use roxmltree::Node;

use super::super::{Library, Translator, filters, num};
use super::effect;

/// The line a comb at the lowest `Freq` needs, Hz.
const COMB_FLOOR_HZ: f32 = 20.0;
/// The most a comb's loop gain reaches.
const COMB_FEEDBACK_MAX: f32 = 0.999;

/// The bus insert at `node` this module carries; `None` for any other.
pub(super) fn bus_effect(node: Node, notes: &mut Notes) -> Result<Option<ir::Effect>, String> {
    Ok(if filters::on_bus(node) {
        Some(filters::effect(node, 0))
    } else if node.has_tag_name("CombFilter") {
        Some(comb(node, notes)?)
    } else {
        None
    })
}

fn comb(node: Node, notes: &mut Notes) -> Result<ir::Effect, String> {
    let raw_mode = num(node, "Mode", 0.0)? as i32;
    let (mode, polarity) = match raw_mode {
        0 => (ir::CombMode::Standard, ir::Polarity::Normal),
        1 => (ir::CombMode::ThruZero, ir::Polarity::Normal),
        2 => (ir::CombMode::Scan, ir::Polarity::Normal),
        3 => (ir::CombMode::Standard, ir::Polarity::Inverted),
        _ => {
            notes.add(ir::Impact::Audible, "CombFilter mode", "");
            (ir::CombMode::Standard, ir::Polarity::Normal)
        }
    };
    if node.attribute("KeyTracking").is_some_and(|k| k != "0") {
        notes.add(ir::Impact::Audible, "CombFilter key tracking", "");
    }
    let root_hz = (num(node, "Freq", 440.0)? as f32).max(COMB_FLOOR_HZ);
    let fb = num(node, "Q", 0.0)? as f32;
    let bank = ir::CombBank {
        root_hz,
        ratio: [1.0; 4],
        detune: [1.0; 4],
        lowest_hz: COMB_FLOOR_HZ,
        feedback: fb.clamp(-COMB_FEEDBACK_MAX, COMB_FEEDBACK_MAX),
        voices: 0.0,
        damping: 0.0,
        depth: 0.0,
        rate: ir::Rate::Hz(0.1),
        offset: 0.0,
        polarity,
        mode,
        scan_depth: if mode == ir::CombMode::Scan { 0.5 } else { 0.0 },
        scan_shape: ir::ScanShape::Triangle,
        width: 0.0,
        mix: 1.0,
    };
    Ok(effect(ir::EffectKind::CombBank(bank), 1.0, 0.0))
}

pub(super) struct FeedbackSpec {
    pub mix: f64,
    pub delay_ms: f32,
    pub feedback: f32,
    pub delay: Option<ir::Effect>,
}

impl<L: Library> Translator<'_, '_, L> {
    /// A FeedbackMachine's wet share (`Mix`), delay in milliseconds (UVI XML
    /// stores `DelayTime` in seconds), feedback gain, and standalone delay effect.
    pub(super) fn feedback_machine(&mut self, node: Node) -> Result<FeedbackSpec, String> {
        let mix = num(node, "Mix", 1.0)?.clamp(0.0, 1.0);
        let delay_s = num(node, "DelayTime", 0.0)?.clamp(0.0, 5.0);
        let delay_ms = (delay_s * 1000.0) as f32;
        let feedback = num(node, "Feedback", 0.0)?.clamp(-0.999, 0.999) as f32;
        let delay = (delay_ms > 0.0 || feedback.abs() > 1e-6).then(|| {
            let mut d = super::super::models::DELAY_BASE;
            d.time = ir::DelayTime::Ms(delay_ms.max(0.1));
            d.feedback = [[feedback, 0.0], [0.0, feedback]];
            effect(ir::EffectKind::Delay(d), 1.0, 0.0)
        });
        Ok(FeedbackSpec {
            mix,
            delay_ms,
            feedback,
            delay,
        })
    }
}
