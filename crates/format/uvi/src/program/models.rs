//! Single-encoding UVI effect modules (`ModelId::UVI_BASE + 0..13`).
//!
//! Every script-addressable UVI insert defines ONE pure [`UviModule`] whose
//! `build_effect` function is called both at XML load time AND at runtime when
//! a Lua script invokes `setParameter` (`Action::EffectKnob`). This eliminates
//! the frozen piecewise-linear Lua lookup tables and ensures coupled parameters
//! (such as `ThreeBandShelves` `GainMid`/`GainLow`/`GainHigh`, `SparkVerb`
//! `RoomSize`/`DecayTime`/`Mix`/`MixMode`, `DigitalEq` `GainScale`/`Gain{n}`,
//! `Maximizer` `Threshold`/`Ceiling`, `WaveShaper` `Amount`/`Mix`/`OutputGain`,
//! `DualDelay` `Feedback`/`FeedbackRatio`/`Rotation`/`Mix`, etc.) always stay
//! exact regardless of the order a script moves them.

use std::f64::consts::LOG10_2;

use kontra_format::Notes;
use kontra_ir as ir;
use kontra_law::common::DB_GAIN;
use kontra_law::uvi::WAVESHAPER_DRIVE;
use roxmltree::Node;

use super::{flag, num};

mod creative;
mod delay;
mod drives;
mod dynamics;
mod extra;
mod filters;
mod reverb;
mod shaper;
mod sweep;
mod time;

pub use creative::*;
pub use delay::DUAL_DELAY;
pub use drives::*;
pub use dynamics::*;
pub use extra::{
    ANALOG_CHORUS, AUTO_WAH, BIQUAD_FILTER, BIT_CRUSHER, BUZZ, CHORUS, COMP_EXP, COMPRESSOR,
    DELAY_BBD, REDUX, RING_MODULATOR, ROTARY, SIMPLE_DELAY, WHITE_CHORUS,
};
pub use filters::*;
pub use reverb::SPARK_VERB;
pub use shaper::{DIODE_CLIPPER, WAVE_SHAPER};
pub use sweep::{FLANGER, PHASOR};
pub use time::*;

/// Standard `Knob(0..MAX)` table for [`ir::KnobModel`].
#[rustfmt::skip]
const KNOBS: [ir::SlotKnob; ir::KnobModel::MAX] = [
    ir::SlotKnob::Knob(0), ir::SlotKnob::Knob(1), ir::SlotKnob::Knob(2), ir::SlotKnob::Knob(3),
    ir::SlotKnob::Knob(4), ir::SlotKnob::Knob(5), ir::SlotKnob::Knob(6), ir::SlotKnob::Knob(7),
    ir::SlotKnob::Knob(8), ir::SlotKnob::Knob(9), ir::SlotKnob::Knob(10), ir::SlotKnob::Knob(11),
    ir::SlotKnob::Knob(12), ir::SlotKnob::Knob(13), ir::SlotKnob::Knob(14), ir::SlotKnob::Knob(15),
    ir::SlotKnob::Knob(16), ir::SlotKnob::Knob(17), ir::SlotKnob::Knob(18), ir::SlotKnob::Knob(19),
    ir::SlotKnob::Knob(20), ir::SlotKnob::Knob(21), ir::SlotKnob::Knob(22), ir::SlotKnob::Knob(23),
];

/// One saved attribute of a [`UviModule`]: its XML name, the value it
/// reads when absent, whether it reads as a 0/1 flag, and whether a
/// script may move it.
#[derive(Clone, Copy, Debug)]
pub struct Attr {
    pub name: &'static str,
    pub default: f32,
    pub flag: bool,
    pub scripted: bool,
}

#[rustfmt::skip]
impl Attr {
    /// A number, `default` when absent.
    #[must_use]
    pub const fn num(name: &'static str, default: f32) -> Self { Self { name, default, flag: false, scripted: true } }
    /// A 0/1 flag, off when absent.
    #[must_use]
    pub const fn flag(name: &'static str) -> Self { Self { name, default: 0.0, flag: true, scripted: true } }
    /// A 0/1 flag, on (`1.0`) when absent.
    #[must_use]
    pub const fn flag_on(name: &'static str) -> Self { Self { name, default: 1.0, flag: true, scripted: true } }
}

/// Declarative single-encoding descriptor for one UVI insert effect.
pub struct UviModule {
    /// Stable serializable [`ir::ModelId`] in the UVI band (`64..128`).
    pub id: ir::ModelId,
    /// XML element tag name (e.g. `"ThreeBandShelves"`).
    pub tag: &'static str,
    /// The saved attributes in knob index order (`0..attrs.len()`).
    /// Empty for dynamically addressed multi-band effects (`DigitalEq`).
    pub attrs: &'static [Attr],
    /// Reports at load what the saved effect sets that the builder does
    /// not carry; scripts moving a knob never reach it.
    pub report: fn(Node, &mut Notes) -> Result<(), String>,
    /// Single pure builder shared by load-time translation and audio-thread
    /// script updates. Must never allocate.
    pub build_effect: fn(&[f32], &ir::Effect) -> Option<ir::Effect>,
}

impl UviModule {
    /// Registers this module (or its shared [`FamilyModel`]) in `kontra-ir`'s
    /// wait-free model table (idempotent).
    #[inline]
    pub fn register(&'static self) {
        if let Some((fam, _)) = family_of(self.tag) {
            ir::register_model(fam.id, fam);
        } else {
            ir::register_model(self.id, self);
        }
    }

    /// The saved values of [`Self::attrs`] at `node`, in knob order.
    ///
    /// # Errors
    /// When a saved number does not parse.
    pub fn saved(&self, node: Node) -> Result<Vec<f32>, String> {
        (self.attrs.iter())
            .map(|a| {
                Ok(if a.flag {
                    f32::from(u8::from(flag(node, a.name)))
                } else {
                    num(node, a.name, f64::from(a.default))? as f32
                })
            })
            .collect()
    }

    /// The effect saved at `node` as its module builds it (bypass off),
    /// its load-only diagnostics in `notes`; `None` for a tag no module
    /// carries or values its builder rejects.
    ///
    /// # Errors
    /// When a saved number does not parse.
    pub fn load(node: Node, notes: &mut Notes) -> Result<Option<ir::Effect>, String> {
        let Some(m) = by_tag(node.tag_name().name()).filter(|m| !m.attrs.is_empty()) else {
            return Ok(None);
        };
        (m.report)(node, notes)?;
        Ok(m.build_fresh(&m.saved(node)?))
    }

    /// Evaluates [`Self::build_effect`] against a clean default effect shell.
    #[inline]
    #[must_use]
    pub fn build_fresh(&self, params: &[f32]) -> Option<ir::Effect> {
        let base = ir::Effect {
            kind: ir::EffectKind::Other,
            bypass: false,
            output: 1.0,
            dry: 0.0,
        };
        (self.build_effect)(params, &base)
    }

    /// Builds a serializable [`ir::KnobModel`] bound to [`Self::id`] with
    /// `knob_count` addressable knobs and `saved` positions.
    #[must_use]
    pub fn knob_model(&'static self, knob_count: usize, saved: &[f32]) -> ir::KnobModel {
        self.register();
        if let Some((_, variant)) = family_of(self.tag) {
            let max_p = ir::KnobModel::MAX - 1;
            let k = knob_count.min(saved.len()).min(max_p);
            let mut buf = Vec::with_capacity(k + 1);
            buf.extend_from_slice(saved.get(..k).unwrap_or_default());
            buf.push(f32::from(variant));
            let knobs = KNOBS.get(..k).unwrap_or_default();
            return ir::KnobModel {
                id: self.id,
                knobs: knobs.into(),
                saved: buf.into(),
            };
        }
        let knobs = KNOBS
            .get(..knob_count.min(ir::KnobModel::MAX))
            .unwrap_or_default();
        ir::KnobModel {
            id: self.id,
            knobs: knobs.into(),
            saved: saved.into(),
        }
    }
}

impl ir::EffectModel for UviModule {
    #[inline]
    fn build(&self, params: &[f32]) -> Option<ir::EffectKind> {
        self.build_fresh(params).map(|e| e.kind)
    }

    #[inline]
    fn build_effect(&self, params: &[f32], current: &ir::Effect) -> Option<ir::Effect> {
        (self.build_effect)(params, current)
    }
}

/// Model IDs for all UVI effect modules (`ModelId::UVI_BASE + 0..64`).
#[rustfmt::skip]
pub mod ids {
    use kontra_ir::ModelId;
    const B: u16 = ModelId::UVI_BASE;
    pub const THREE_BAND_SHELVES: ModelId = ModelId(B);      pub const DIGITAL_EQ: ModelId = ModelId(B + 1);
    pub const SPARK_VERB: ModelId = ModelId(B + 2);          pub const MAXIMIZER: ModelId = ModelId(B + 3);
    pub const WAVE_SHAPER: ModelId = ModelId(B + 4);         pub const FLANGER: ModelId = ModelId(B + 5);
    pub const PHASOR: ModelId = ModelId(B + 6);              pub const DIODE_CLIPPER: ModelId = ModelId(B + 7);
    pub const XPANDER_FILTER: ModelId = ModelId(B + 8);      pub const DRIVE: ModelId = ModelId(B + 9);
    pub const DUAL_DELAY: ModelId = ModelId(B + 10);         pub const CONVOLVER: ModelId = ModelId(B + 11);
    pub const SAMPLED_REVERB: ModelId = ModelId(B + 12);     pub const CHORUS: ModelId = ModelId(B + 13);
    pub const WHITE_CHORUS: ModelId = ModelId(B + 14);       pub const ANALOG_CHORUS: ModelId = ModelId(B + 15);
    pub const SIMPLE_DELAY: ModelId = ModelId(B + 16);       pub const BUZZ: ModelId = ModelId(B + 17);
    pub const DELAY_BBD: ModelId = ModelId(B + 18);          pub const ROTARY: ModelId = ModelId(B + 19);
    pub const REDUX: ModelId = ModelId(B + 20);              pub const BIT_CRUSHER: ModelId = ModelId(B + 21);
    pub const AUTO_WAH: ModelId = ModelId(B + 22);           pub const RING_MODULATOR: ModelId = ModelId(B + 23);
    pub const BIQUAD_FILTER: ModelId = ModelId(B + 24);      pub const TRACK_DELAY: ModelId = ModelId(B + 25);
    pub const GAIN_MATRIX: ModelId = ModelId(B + 26);        pub const ONE_POLE: ModelId = ModelId(B + 27);
    pub const MS20: ModelId = ModelId(B + 28);               pub const COMB_FILTER: ModelId = ModelId(B + 29);
    pub const COMP_EXP: ModelId = ModelId(B + 30);           pub const COMPRESSOR: ModelId = ModelId(B + 31);
    pub const PARAMETRIC_EQ: ModelId = ModelId(B + 32);      pub const THREE_BAND_COMP: ModelId = ModelId(B + 33);
    pub const DUAL_DELAY_X: ModelId = ModelId(B + 34);       pub const ROTARY2: ModelId = ModelId(B + 35);
    pub const HARMONIC_RESONATORS: ModelId = ModelId(B + 36);
    pub const F_LADDER: ModelId = ModelId(B + 37);           pub const F_ANALOG_FILT: ModelId = ModelId(B + 38);
    pub const F_COMPLEX_FILT: ModelId = ModelId(B + 39);     pub const F_LP_HP: ModelId = ModelId(B + 40);
    pub const F_VOWEL: ModelId = ModelId(B + 41);            pub const F_EQ_A: ModelId = ModelId(B + 42);
    pub const F_EQ_B: ModelId = ModelId(B + 43);             pub const F_COMP_A: ModelId = ModelId(B + 44);
    pub const F_COMP_B: ModelId = ModelId(B + 45);           pub const F_LIMITER: ModelId = ModelId(B + 46);
    pub const F_ANALYZER: ModelId = ModelId(B + 47);         pub const F_FUZZ: ModelId = ModelId(B + 48);
    pub const F_AMP: ModelId = ModelId(B + 49);              pub const F_LOFI: ModelId = ModelId(B + 50);
    pub const F_REVERB_A: ModelId = ModelId(B + 51);         pub const F_REVERB_B: ModelId = ModelId(B + 52);
    pub const F_DELAY_A: ModelId = ModelId(B + 53);          pub const F_DELAY_B: ModelId = ModelId(B + 54);
    pub const F_MOD_A: ModelId = ModelId(B + 55);            pub const F_PHASER: ModelId = ModelId(B + 56);
    pub const F_ROTARY_TREM: ModelId = ModelId(B + 57);      pub const F_PITCH: ModelId = ModelId(B + 58);
    pub const F_CREATIVE: ModelId = ModelId(B + 59);
    // Companion sub-slot models for multi-stage live UVI effects (`B + 60..64`).
    pub const SAMPLED_REVERB_DAMP: ModelId = ModelId(B + 60);
    pub const SAMPLED_REVERB_WIDTH: ModelId = ModelId(B + 61);
    pub const GATE_REVERB_GATE: ModelId = ModelId(B + 62);
}

/// Shared family dispatcher for related UVI modules sharing one [`ir::ModelId`].
struct FamilyModel {
    id: ir::ModelId,
    members: &'static [&'static UviModule],
}

impl ir::EffectModel for FamilyModel {
    #[inline]
    fn build(&self, params: &[f32]) -> Option<ir::EffectKind> {
        let (&tag, rest) = params.split_last()?;
        self.members.get(tag.round() as usize)?.build(rest)
    }

    #[inline]
    fn build_effect(&self, params: &[f32], current: &ir::Effect) -> Option<ir::Effect> {
        let (&tag, rest) = params.split_last()?;
        self.members
            .get(tag.round() as usize)?
            .build_effect(rest, current)
    }
}

#[inline]
pub(super) fn p(v: &[f32], i: usize, def: f32) -> f32 {
    v.get(i).copied().unwrap_or(def)
}

#[inline]
pub(super) fn db_lin(db: f32) -> f32 {
    10.0_f32.powf(db / 20.0)
}

#[rustfmt::skip]
pub(super) fn mk_filter(pass: ir::Pass, hz: f32, stages: u8, ladder: Option<ir::Ladder>, damp: f32, gain: f32) -> ir::Filter {
    ir::Filter { pass, hz: hz.clamp(20.0, 20_000.0), stages, ladder, damping: [damp; 3], gain, octaves: FREQ_OCTAVES, q_octaves: 2.0, band_2v1: false }
}

#[rustfmt::skip]
pub(super) fn mk_bell(shape: ir::Shape, hz: f32, q: f32, gain_db: f32) -> ir::Bell {
    ir::Bell { shape, hz: hz.clamp(20.0, 20_000.0), q: q.clamp(0.1, 24.0), gain_db }
}

#[rustfmt::skip]
static ENSEMBLE_VOICES: ir::EnsembleVoices = ir::EnsembleVoices {
    delay: [0.004, 0.006, 0.008, 0.010, 0.012, 0.014, 0.016], rate: [0.9, 1.1, 0.85, 1.15, 0.95, 1.05, 1.0],
    start: [0.0, 0.14, 0.28, 0.42, 0.56, 0.70, 0.85], bend: [0.0; ir::ENSEMBLE_VOICES],
    wobble_rate: [0.0; ir::ENSEMBLE_VOICES], wobble: [0.0; ir::ENSEMBLE_VOICES],
    smooth_hz: [20_000.0; ir::ENSEMBLE_VOICES], filter: [ir::Section::IDENTITY; ir::ENSEMBLE_VOICES],
};

#[rustfmt::skip]
pub(super) fn mk_ensemble(rate_hz: f32, depth: f32, delay_ms: f32, fb: f32, mix: f32, spread: f32, cur: &ir::Effect) -> ir::Effect {
    let m = mix.clamp(0.0, 1.0);
    let ens = ir::Ensemble {
        voices: ir::Shared::borrowed(&ENSEMBLE_VOICES), span: (delay_ms / 1000.0).clamp(0.001, 0.05),
        hz: rate_hz.clamp(0.01, 20.0), sweep: depth.clamp(0.0, 1.0),
        levels: [spread.clamp(0.0, 1.0); ir::ENSEMBLE_VOICES], angles: [-0.8, 0.8, -0.5, 0.5, -0.25, 0.25, 0.0],
        scatter: [0.0; ir::ENSEMBLE_VOICES], feedback: fb.clamp(-0.9, 0.9), polarity: ir::Polarity::Normal,
        input: 1.0, wet: m, direct: 1.0 - m, shelf: ir::Section::IDENTITY,
    };
    eff(ir::EffectKind::Ensemble(ens), cur, 1.0, 0.0)
}

/// Honest report for modules with unmodelled optional modifiers (`KeyTracking` on bus,
/// `Oversampling`). Emits zero diagnostics when unset/default, and an honest `Audible`
/// diagnostic whenever a patch enables an unmodelled modifier.
pub(super) fn report_uvi_modifiers(node: Node, notes: &mut Notes) -> Result<(), String> {
    let tag = node.tag_name().name();
    if flag(node, "KeyTracking") {
        notes.add(ir::Impact::Audible, &format!("{tag} KeyTracking"), "");
    }
    if num(node, "Oversampling", 0.0)? > 0.0 {
        notes.add(ir::Impact::Audible, &format!("{tag} Oversampling"), "");
    }
    Ok(())
}

/// Honest report for unity pass-through metering/analysis modules (`LoudnessMeter`,
/// `PhaseMeter`, `SpectrumAnalyzer`, `SpectrogramAnalyzer`, `Tuner`), which are
/// intentionally transparent to audio.
pub(super) fn report_analyzer(_node: Node, _notes: &mut Notes) -> Result<(), String> {
    Ok(())
}

/// SampledReverb un-normalized wet scaling (−20 dB).
pub(super) const RAW_WET: f32 = 0.1;

/// Octaves of the 20 Hz .. 20 kHz filter frequency range.
const FREQ_OCTAVES: f32 = 9.965_784;
const SPEED_OF_SOUND: f64 = 340.0;
/// The DualDelay engine's longest line, seconds.
const DUAL_DELAY_MAX_S: f64 = 5.0;

/// Builds a standard [`ir::Effect`] carrying `current.bypass`.
#[rustfmt::skip]
pub(super) const fn eff(kind: ir::EffectKind, current: &ir::Effect, output: f32, dry: f32) -> ir::Effect {
    ir::Effect { kind, bypass: current.bypass, output, dry }
}

/// Shared zeroed/identity defaults for `ir::Delay` builders (`DualDelay`, `Flanger`).
#[rustfmt::skip]
pub(super) const DELAY_BASE: ir::Delay = ir::Delay {
    direct: 0.0, time: ir::DelayTime::Ms(0.0), depth_ms: 0.0, second_head: false,
    input: ir::IDENTITY, feedback: ir::IDENTITY, output: ir::IDENTITY,
    damping_hz: f32::INFINITY, low_cut_hz: 0.0, steep_low_cut: false,
    body: std::borrow::Cow::Borrowed(&[]), triangle_s: None, shape: std::borrow::Cow::Borrowed(&[]),
    noise: [0.0; 2], high_shelf: None, spread_ms: 0.0, rate: ir::Rate::Hz(1.0), phase: 0.0,
};

/// ThreeBandShelves: UVI's one biquad ([ref] → [ref]) is the
/// mid gain times a first-order low shelf at FreqLowMid and a first-order
/// high shelf at FreqMidHigh, each by its band's gain over the mid's
/// (bilinear, tan-prewarped, [ref]). A cookbook shelf at slope 0.5 is
/// that first-order shelf exactly.
///
/// Knobs: `[FreqLowMid, FreqMidHigh, GainLow, GainMid, GainHigh]`.
#[rustfmt::skip]
pub static THREE_BAND_SHELVES: UviModule = UviModule {
    id: ids::THREE_BAND_SHELVES, tag: "ThreeBandShelves", report: report_analyzer,
    attrs: &[Attr::num("FreqLowMid", 200.0), Attr::num("FreqMidHigh", 4000.0), Attr::num("GainLow", 0.0), Attr::num("GainMid", 0.0), Attr::num("GainHigh", 0.0)],
    build_effect: |p, current| {
        let [f_low, f_high, g_low, g_mid, g_high] = *p else { return None };
        let bands = [
            ir::Bell { shape: ir::Shape::LowShelf, hz: f_low, q: 0.5, gain_db: g_low - g_mid },
            ir::Bell { shape: ir::Shape::HighShelf, hz: f_high, q: 0.5, gain_db: g_high - g_mid },
            ir::Bell::FLAT, ir::Bell::FLAT,
        ];
        Some(eff(ir::EffectKind::Eq(bands), current, DB_GAIN.eval_unclamped(g_mid), 0.0))
    },
};

fn digital_eq_report(node: Node, notes: &mut Notes) -> Result<(), String> {
    for name in ["StereoMode", "Transpose", "KeyTracking", "OverallGain"] {
        if num(node, name, 0.0)? != 0.0 {
            notes.add(ir::Impact::Audible, &format!("DigitalEq {name}"), "");
        }
    }
    Ok(())
}

/// DigitalEq (one 4-band chunk):
/// `[GainScale, f0, g0, wq0, f1, g1, wq1, f2, g2, wq2, f3, g3, wq3, s0, s1, s2, s3, e0, e1, e2, e3]`
/// where `wq_i` is octave `Bandwidth` for `Peak` (`s_i == 3`) and `Q` for
/// `LowShelf`/`HighShelf`/`LowPass`/`HighPass`,
/// `s_i`: `0 = flat, 1 = LowShelf, 2 = HighShelf, 3 = Peak, 4 = LowPass, 5 = HighPass`,
/// and `e_i`: `> 0.5` enabled (defaults to enabled when `p.len() == 17`).
#[rustfmt::skip]
pub static DIGITAL_EQ: UviModule = UviModule {
    id: ids::DIGITAL_EQ, tag: "DigitalEq", attrs: &[], report: digital_eq_report,
    build_effect: |p, current| {
        if p.len() < 17 { return None; }
        let scale = p.first().copied()?;
        let make = |i: usize| -> ir::Bell {
            if p.get(17 + i).copied().unwrap_or(1.0) <= 0.5 { return ir::Bell::FLAT; }
            let b = 1 + 3 * i;
            let (hz, gain, wq) = (p.get(b).copied().unwrap_or(1000.0), p.get(b + 1).copied().unwrap_or(0.0), p.get(b + 2).copied().unwrap_or(1.0));
            let shape = match p.get(13 + i).copied().unwrap_or(0.0).round() as i32 {
                1 => ir::Shape::LowShelf, 2 => ir::Shape::HighShelf, 3 => ir::Shape::Peak,
                4 => ir::Shape::LowPass, 5 => ir::Shape::HighPass, _ => return ir::Bell::FLAT,
            };
            let q = match shape {
                ir::Shape::Peak => { let w = wq.max(1e-3); 1.0 / ((w / 2.0).exp2() - (-w / 2.0).exp2()) }
                ir::Shape::LowPass | ir::Shape::HighPass => wq.clamp(0.05, 24.0),
                ir::Shape::LowShelf | ir::Shape::HighShelf => (2.0 * wq * wq).clamp(0.01, 1.0),
            };
            ir::Bell { shape, hz: hz.clamp(20.0, 20_000.0), q, gain_db: gain * scale }
        };
        Some(eff(ir::EffectKind::Eq([make(0), make(1), make(2), make(3)]), current, 1.0, 0.0))
    },
};

/// UVI's Maximizer (process [ref], prepare [ref], parameter
/// ids [ref]..2e4). Per block it takes the louder channel in dB,
/// floored at Threshold (or through a quadratic knee `(x−T+k)²/4k` within
/// ±Knee), and turns it into a gain of `Ceiling − level` dB after:
///
/// - a slew limit: the level falls at most `10000/SlewRate` dB/s (prepare
///   `10000/(rate·SlewRate)` per frame, no limit at 0); rises are free;
/// - two one-pole falls blended by ReleaseBlend: one to a
///   third in Release ms (`e^(ln(1/3)/frames)`, ln(1/3) at [ref]),
///   one 100× slower (`e^(−0.010986/frames)`); a rise uses Attack, which
///   CeilingMode 0 (Brickwall, the default) forces to 0;
/// - the largest level over the last `2·⌊Lookahead·rate/2000⌋` frames, applied to the audio delayed by as many frames.
///
/// CeilingMode 2 (Hard) also clamps the output at Ceiling (`10^(C/20)`).
/// Threshold-to-Ceiling is input gain into a limiter at Ceiling.
///
/// Knobs: `[Threshold, Ceiling, SlewRate, CeilingMode, Knee, Attack, Release, ReleaseBlend, Lookahead]`.
#[rustfmt::skip]
pub static MAXIMIZER: UviModule = UviModule {
    id: ids::MAXIMIZER, tag: "Maximizer",
    attrs: &[Attr::num("Threshold", 0.0), Attr::num("Ceiling", -0.1), Attr::num("SlewRate", 0.0), Attr::num("CeilingMode", 0.0), Attr::num("Knee", 0.0), Attr::num("Attack", 0.0), Attr::num("Release", 10.0), Attr::num("ReleaseBlend", 0.0), Attr::num("Lookahead", 0.0)],
    report: |node, notes| {
        if num(node, "TruePeak", 0.0)? != 0.0 { notes.add(ir::Impact::Audible, "maximizer TruePeak", ""); }
        Ok(())
    },
    build_effect: |p, current| {
        let [threshold, ceiling, slew, mode, knee, attack, release, blend, lookahead] = *p else { return None };
        let slew = f64::from(slew);
        let kind = ir::EffectKind::Limiter(ir::Limiter {
            input_db: ceiling - threshold, ceiling_db: ceiling,
            release_ms: if slew > 0.0 { (slew * 20.0 * LOG10_2 / 10.0) as f32 } else { 0.0 },
            knee_db: knee.max(0.0), attack_ms: if mode == 0.0 { 0.0 } else { attack.max(0.0) },
            smooth_ms: release.max(0.0), slow: blend.clamp(0.0, 1.0), lookahead_ms: lookahead.max(0.0),
            clip: (mode - 2.0).abs() < 0.5,
        });
        Some(eff(kind, current, 1.0, 0.0))
    },
};

fn xpander_filter_report(node: Node, notes: &mut Notes) -> Result<(), String> {
    if num(node, "DistortionType", 0.0)? != 0.0 {
        notes.add(ir::Impact::Audible, "XpanderFilter DistortionType", "");
    }
    if num(node, "Oversampling", 0.0)? != 0.0 {
        notes.add(ir::Impact::Audible, "XpanderFilter Oversampling", "");
    }
    Ok(())
}

/// XpanderFilter (bus/keygroup ladder): `[Freq, Q, Drive, Mode, Algorithm, Fat]`.
#[rustfmt::skip]
pub static XPANDER_FILTER: UviModule = UviModule {
    id: ids::XPANDER_FILTER, tag: "XpanderFilter", report: xpander_filter_report,
    attrs: &[Attr::num("Freq", 20_000.0), Attr::num("Q", 0.0), Attr::num("Drive", 0.0), Attr::num("Mode", 0.0), Attr::num("Algorithm", 0.0), Attr::num("Fat", 1.0)],
    build_effect: |p, current| {
        let [hz, q, drive_db, mode, algorithm, fat] = *p else { return None };
        Some(eff(ir::EffectKind::Filter(super::filters::xpander_filter(hz, q, drive_db, mode, algorithm, fat)), current, 1.0, 0.0))
    },
};

/// Drive: `[DriveAmount, Mode]` (`0=Tanh`, `1=Saturate`, `2=Atan`, `3=Fold` — all `Shaper`).
#[rustfmt::skip]
pub static DRIVE: UviModule = UviModule {
    id: ids::DRIVE, tag: "Drive",
    attrs: &[Attr::num("DriveAmount", 0.0), Attr::num("Mode", 0.0)],
    report: |node, notes| {
        let mode = num(node, "Mode", 0.0)?;
        if !(0.0..=3.0).contains(&mode) || mode.fract() != 0.0 { notes.add(ir::Impact::Audible, "Drive mode", ""); }
        Ok(())
    },
    build_effect: |p, current| {
        let [amount, mode] = *p else { return None };
        let amount = amount.clamp(0.0, 1.0);
        let d = WAVESHAPER_DRIVE.eval(amount);
        let (curve, output) = match mode.round().clamp(0.0, 3.0) as u8 {
            0 => (ir::DriveCurve::Tanh(d), 1.0 / d.tanh().max(f32::EPSILON)),
            1 => (ir::DriveCurve::Saturate(d), (1.0 + d * d).sqrt()),
            2 => (ir::DriveCurve::Atan(d * 2.5), 1.0 / (d * 2.5).atan().max(f32::EPSILON)),
            _ => (ir::DriveCurve::Fold(1.0 + amount * 3.0), 1.0 / std::f32::consts::FRAC_PI_2),
        };
        Some(eff(ir::EffectKind::Shaper(ir::Shaper::simple(curve, None, None)), current, output, 0.0))
    },
};

/// Convolver: `[Wet, Dry, NormalizePower]` (optionally `+ InitNormalize` via `decode_model`).
/// Toggling `NormalizePower` live applies `RAW_WET` (−20/+20 dB) level compensation relative to
/// load state (note: `kontra-engine` `ImpulseKnob` only handles `Length`/`PredelayMs`).
#[rustfmt::skip]
pub static CONVOLVER: UviModule = UviModule {
    id: ids::CONVOLVER, tag: "Convolver", report: report_analyzer,
    attrs: &[Attr::num("Wet", 1.0), Attr::num("Dry", 0.0), Attr::flag("NormalizePower")],
    build_effect: |p, current| {
        let (wet, dry, normalized, init_norm) = match *p {
            [w, d, n] => (w, d, n, 0.0), [w, d, n, i] => (w, d, n, i), _ => return None,
        };
        let scale = match (init_norm > 0.5, normalized > 0.5) { (false, true) => RAW_WET, (true, false) => 1.0 / RAW_WET, _ => 1.0 };
        let output = if matches!(current.kind, ir::EffectKind::OtherWet) { 1.0 } else { wet * scale };
        Some(eff(current.kind.clone(), current, output, dry))
    },
};

/// A sampled reverb's `Width` (`-1..=1`) stereo mixing matrix.
#[inline]
#[must_use]
pub(super) fn sampled_reverb_widen(w: f32) -> [[f32; 2]; 2] {
    let w = w.clamp(-1.0, 1.0);
    let (c, d) = (-w, 2.0 + w);
    let n = c.hypot(d).recip();
    let (c, d) = (c * n, d * n);
    [[d, c], [c * d, d + c * c]]
}

/// Live post-convolution damping EQ slot (`DampingLow`, `DampingHigh` in `0..=1`),
/// matching load-time `ImpulseCuts` laws (`20 * 100^lo`, `20000 * 0.025^hi`).
#[must_use]
#[rustfmt::skip]
pub(super) fn sampled_reverb_damp_effect(damp_lo: f32, damp_hi: f32, bypass: bool) -> ir::Effect {
    let (lo, hi) = (damp_lo.clamp(0.0, 1.0), damp_hi.clamp(0.0, 1.0));
    let b0 = if lo > 0.0 { mk_bell(ir::Shape::HighPass, (20.0 * 100.0_f32.powf(lo)).clamp(20.0, 2000.0), std::f32::consts::FRAC_1_SQRT_2, 0.0) } else { ir::Bell::FLAT };
    let b1 = if hi > 0.0 { mk_bell(ir::Shape::LowPass, (20_000.0 * 0.025_f32.powf(hi)).clamp(500.0, 20_000.0), std::f32::consts::FRAC_1_SQRT_2, 0.0) } else { ir::Bell::FLAT };
    ir::Effect { kind: ir::EffectKind::Eq([b0, b1, ir::Bell::FLAT, ir::Bell::FLAT]), bypass, output: 1.0, dry: 0.0 }
}

/// Live post-convolution stereo width slot (`Width` in `-1..=1`).
#[must_use]
pub(super) fn sampled_reverb_width_effect(width: f32, bypass: bool) -> ir::Effect {
    ir::Effect {
        kind: ir::EffectKind::Matrix(sampled_reverb_widen(width)),
        bypass,
        output: 1.0,
        dry: 0.0,
    }
}

/// Companion noise-gate slot for `GateReverb` (`GateTime` in s or beats, `SyncToHost`).
#[must_use]
#[rustfmt::skip]
pub(super) fn gate_reverb_gate_effect(gate_time: f32, sync: f32, bypass: bool) -> ir::Effect {
    let gate_s = if sync > 0.5 { gate_time.clamp(0.0625, 16.0) * 0.5 } else { gate_time.clamp(0.01, 5.0) };
    let hold_ms = (gate_s * 1000.0).clamp(10.0, 5000.0);
    ir::Effect {
        kind: ir::EffectKind::Gate(ir::Gate {
            threshold_db: -30.0, exp_threshold_db: -48.0, ratio: 10.0, range_db: -80.0, hysteresis_db: 3.0,
            attack_ms: 0.5, hold_ms, release_ms: (hold_ms * 0.15).clamp(5.0, 80.0), mix: 1.0,
            sc_hpf_hz: None, sc_lpf_hz: None, link: true, sidechain_bus: None,
        }),
        bypass, output: 1.0, dry: 0.0,
    }
}

struct CompanionModel(fn(&[f32], bool) -> Option<ir::Effect>);
impl ir::EffectModel for CompanionModel {
    fn build(&self, p: &[f32]) -> Option<ir::EffectKind> {
        (self.0)(p, false).map(|e| e.kind)
    }
    fn build_effect(&self, p: &[f32], c: &ir::Effect) -> Option<ir::Effect> {
        (self.0)(p, c.bypass)
    }
}
#[rustfmt::skip]
static SAMPLED_REVERB_DAMP_MODEL: CompanionModel = CompanionModel(|p, b| { let [lo, hi] = *p else { return None }; Some(sampled_reverb_damp_effect(lo, hi, b)) });
#[rustfmt::skip]
static SAMPLED_REVERB_WIDTH_MODEL: CompanionModel = CompanionModel(|p, b| { let [w] = *p else { return None }; Some(sampled_reverb_width_effect(w, b)) });
#[rustfmt::skip]
static GATE_REVERB_GATE_MODEL: CompanionModel = CompanionModel(|p, b| { let [t, s] = *p else { return None }; Some(gate_reverb_gate_effect(t, s, b)) });

fn companion_knob_model(
    id: ir::ModelId,
    model: &'static CompanionModel,
    saved: &[f32],
) -> ir::KnobModel {
    ir::register_model(id, model);
    ir::KnobModel {
        id,
        knobs: KNOBS.get(..saved.len()).unwrap_or_default().into(),
        saved: saved.into(),
    }
}
pub(super) fn sampled_reverb_damp_model(lo: f32, hi: f32) -> ir::KnobModel {
    companion_knob_model(
        ids::SAMPLED_REVERB_DAMP,
        &SAMPLED_REVERB_DAMP_MODEL,
        &[lo, hi],
    )
}
pub(super) fn sampled_reverb_width_model(w: f32) -> ir::KnobModel {
    companion_knob_model(ids::SAMPLED_REVERB_WIDTH, &SAMPLED_REVERB_WIDTH_MODEL, &[w])
}
pub(super) fn gate_reverb_gate_model(t: f32, s: f32) -> ir::KnobModel {
    companion_knob_model(ids::GATE_REVERB_GATE, &GATE_REVERB_GATE_MODEL, &[t, s])
}

/// SampledReverb: `[Wet, Dry, NormalizePower, DampingLow, DampingHigh, Width]`.
/// On bus racks (`routing.rs::routed_sampled_reverb`), `DampingLow`/`DampingHigh` and `Width`
/// route live onto companion `Eq`/`Matrix` slots (`SAMPLED_REVERB_DAMP`, `SAMPLED_REVERB_WIDTH`).
#[rustfmt::skip]
pub static SAMPLED_REVERB: UviModule = UviModule {
    id: ids::SAMPLED_REVERB, tag: "SampledReverb", report: report_analyzer,
    attrs: &[Attr::num("Wet", 1.0), Attr::num("Dry", 0.0), Attr::flag("NormalizePower"), Attr::num("DampingLow", 0.0), Attr::num("DampingHigh", 0.0), Attr::num("Width", 0.0)],
    build_effect: |p, current| {
        let [wet, dry, normalized, ..] = *p else { return None };
        let scale = if normalized > 0.5 { 1.0 } else { RAW_WET };
        let output = if matches!(current.kind, ir::EffectKind::OtherWet) { 1.0 } else { wet * scale };
        Some(eff(current.kind.clone(), current, output, dry))
    },
};

#[rustfmt::skip]
pub static TRACK_DELAY: UviModule = UviModule {
    id: ids::TRACK_DELAY, tag: "TrackDelay",
    attrs: &[Attr::num("DelayTime", 0.0), Attr::flag("SyncToHost")],
    report: |node, notes| {
        if num(node, "DelayTime", 0.0)? < 0.0 { notes.add(ir::Impact::Audible, "TrackDelay negative time", ""); }
        Ok(())
    },
    build_effect: |p, current| {
        let [time_s, sync] = *p else { return None };
        let time = if sync > 0.5 { ir::DelayTime::Beats(time_s.max(0.0)) } else { ir::DelayTime::Ms(time_s.clamp(0.0, 5.0) * 1000.0) };
        Some(eff(ir::EffectKind::Delay(ir::Delay { time, feedback: [[0.0; 2]; 2], direct: 0.0, ..DELAY_BASE }), current, 1.0, 0.0))
    },
};

fn gain_matrix_report(node: Node, notes: &mut Notes) -> Result<(), String> {
    if flag(node, "Bypass") {
        return Ok(());
    }
    for i in 3..=12u8 {
        if num(node, &format!("Gain_{i}_1"), 0.0)? != 0.0
            || num(node, &format!("Gain_{i}_2"), 0.0)? != 0.0
        {
            notes.add(
                ir::Impact::Audible,
                "GainMatrix channel past the second",
                "",
            );
            break;
        }
    }
    Ok(())
}

#[rustfmt::skip]
pub static GAIN_MATRIX: UviModule = UviModule {
    id: ids::GAIN_MATRIX, tag: "GainMatrix", report: gain_matrix_report,
    attrs: &[Attr::num("Gain_1_1", 1.0), Attr::num("Gain_2_1", 0.0), Attr::num("Gain_1_2", 0.0), Attr::num("Gain_2_2", 1.0)],
    build_effect: |p, current| {
        let [ll, lr, rl, rr] = *p else { return None };
        Some(eff(ir::EffectKind::Matrix([[ll, lr], [rl, rr]]), current, 1.0, 0.0))
    },
};

#[rustfmt::skip]
pub static ONE_POLE: UviModule = UviModule {
    id: ids::ONE_POLE, tag: "OnePole", report: report_analyzer,
    attrs: &[Attr::num("Freq", 20_000.0), Attr::num("Mode", 0.0), Attr::flag("KeyTracking")],
    build_effect: |p, current| {
        let [hz, mode, _kt] = *p else { return None };
        let pass = if (mode - 1.0).abs() < 0.5 { ir::Pass::High } else { ir::Pass::Low };
        let mut f = mk_filter(pass, hz, 0, Some(ir::Ladder::OnePole), 2.0, 1.0);
        f.q_octaves = 0.0;
        Some(eff(ir::EffectKind::Filter(f), current, 1.0, 0.0))
    },
};

#[rustfmt::skip]
pub static MS20: UviModule = UviModule {
    id: ids::MS20, tag: "MS20", report: report_analyzer,
    attrs: &[Attr::num("Freq", 20_000.0), Attr::num("Q", 0.0), Attr::num("Morph", 1.0), Attr::num("ReferenceVoltage", 1.0), Attr::num("ResonanceTrim", 0.5), Attr::flag("KeyTracking")],
    build_effect: |p, current| {
        let [hz, q, morph, ref_v, trim, _kt] = *p else { return None };
        let ladder = ir::Ladder::SallenKey { morph: morph.clamp(0.0, 1.0), curve: super::filters::trim_curve(f64::from(trim)) };
        let mut f = mk_filter(ir::Pass::Low, hz, 0, Some(ladder), 2.0 * (1.0 - q.clamp(0.0, 1.0)), ref_v.max(0.01));
        f.q_octaves = 0.0;
        Some(eff(ir::EffectKind::Filter(f), current, 1.0, 0.0))
    },
};

#[rustfmt::skip]
pub static COMB_FILTER: UviModule = UviModule {
    id: ids::COMB_FILTER, tag: "CombFilter",
    attrs: &[Attr::num("Freq", 440.0), Attr::num("Q", 0.0), Attr::num("Mode", 0.0), Attr::num("Algorithm", 0.0), Attr::flag("KeyTracking")],
    report: |node, notes| {
        if !(0..=3).contains(&(num(node, "Mode", 0.0)? as i32)) { notes.add(ir::Impact::Audible, "CombFilter mode", ""); }
        Ok(())
    },
    build_effect: |p, current| {
        let [hz, q, raw_mode, _algo, _kt] = *p else { return None };
        let (mode_i, q) = (raw_mode.round() as i32, q.clamp(-0.999, 0.999));
        let kind = if matches!(current.kind, ir::EffectKind::CombBank(_)) {
            let (mode, polarity) = match mode_i {
                1 => (ir::CombMode::ThruZero, ir::Polarity::Normal),
                2 => (ir::CombMode::Scan, ir::Polarity::Normal),
                3 => (ir::CombMode::Standard, ir::Polarity::Inverted),
                _ => (ir::CombMode::Standard, ir::Polarity::Normal),
            };
            ir::EffectKind::CombBank(ir::CombBank {
                root_hz: hz.max(20.0), ratio: [1.0; 4], detune: [1.0; 4], lowest_hz: 20.0,
                feedback: q, voices: 0.0, damping: 0.0, depth: 0.0, rate: ir::Rate::Hz(0.1), offset: 0.0,
                polarity, mode, scan_depth: if mode == ir::CombMode::Scan { 0.5 } else { 0.0 },
                scan_shape: ir::ScanShape::Triangle, width: 0.0, mix: 1.0,
            })
        } else {
            ir::EffectKind::Comb(ir::Comb { hz: hz.clamp(ir::COMB_LOWEST_HZ, 20_000.0), feedback: if mode_i == 3 { -q } else { q }, forward: mode_i == 1, octaves: FREQ_OCTAVES })
        };
        Some(eff(kind, current, 1.0, 0.0))
    },
};

#[rustfmt::skip]
static FAMILIES: &[FamilyModel] = &[
    FamilyModel { id: ids::F_LADDER, members: &[&MOOG_FILTER, &IIR_LFO_FILTER, &UVI_FILTER, &MOOG_LADDER] },
    FamilyModel { id: ids::F_ANALOG_FILT, members: &[&ARP4023, &MS20_DUAL, &SKF, &SVF] },
    FamilyModel { id: ids::F_COMPLEX_FILT, members: &[&STEINER, &DIGITAL_FILTER, &PHASOR_FILTER] },
    FamilyModel { id: ids::F_LP_HP, members: &[&BRICKWALL_FILTER, &CROSSOVER_FILTER, &HIGHPASS_FILTER_RL, &FX_FILTER, &LOWPASS_GATE_FX] },
    FamilyModel { id: ids::F_VOWEL, members: &[&VOWEL_FILTER, &VOWELS, &FORMANT_CRUSHER, &WAH_WAH] },
    FamilyModel { id: ids::F_EQ_A, members: &[&PULTEC, &TILT, &BIG_MUFF_TONE] },
    FamilyModel { id: ids::F_EQ_B, members: &[&TONE_STACK, &THREE_BAND_EQ, &TWO_BAND_EQ] },
    FamilyModel { id: ids::F_COMP_A, members: &[&LA2A, &FET_COMPRESSOR, &FEEDBACK_COMPRESSOR] },
    FamilyModel { id: ids::F_COMP_B, members: &[&FEEDFORWARD_COMPRESSOR, &GATE] },
    FamilyModel { id: ids::F_LIMITER, members: &[&BRICKWALL_LIMITER, &LIMITER, &THREE_BAND_LIMITER, &UVI_MASTERING] },
    FamilyModel { id: ids::F_ANALYZER, members: &[&LOUDNESS_METER, &PHASE_METER, &SPECTRUM_ANALYZER, &SPECTROGRAM_ANALYZER, &TUNER] },
    FamilyModel { id: ids::F_FUZZ, members: &[&GARAGE_FUZZ, &SMOOTH_OVERDRIVE, &STRAIGHT_FUZZ, &EXCITER] },
    FamilyModel { id: ids::F_AMP, members: &[&JCM_AMP, &TS_DRIVE, &BOX_MODELER, &DOUBLE_DRIVE, &UVI_DRIVE] },
    FamilyModel { id: ids::F_LOFI, members: &[&REDUX2, &RETRO, &VINYL, &WAVEFOLDER_FX] },
    FamilyModel { id: ids::F_REVERB_A, members: &[&BLOOM, &DIFFUSION] },
    FamilyModel { id: ids::F_REVERB_B, members: &[&PLAIN_REVERB, &FILTERED_REVERB, &DELAYED_REVERB, &GATE_REVERB] },
    FamilyModel { id: ids::F_DELAY_A, members: &[&DIFFUSE_DELAY, &DIFFUSE_DELAY_NESTED, &FAT_DELAY] },
    FamilyModel { id: ids::F_DELAY_B, members: &[&FX_DELAY, &PING_PONG_DELAY, &STEREO_DELAY, &TAPE_ECHO] },
    FamilyModel { id: ids::F_MOD_A, members: &[&ANALOG_FLANGER, &CHORUS_BBD, &ENSEMBLE, &WIDENER] },
    FamilyModel { id: ids::F_PHASER, members: &[&CROSS_PHASER, &PHASER, &DISPERSOR] },
    FamilyModel { id: ids::F_ROTARY_TREM, members: &[&ONE_WAY_ROTARY_SPEAKER, &TWO_WAY_ROTARY_SPEAKER, &AUTOPAN, &TREMOLO] },
    FamilyModel { id: ids::F_PITCH, members: &[&FREQ_SHIFTER, &HARMONIZER, &SHIFTER, &GRANULIZER] },
    FamilyModel { id: ids::F_CREATIVE, members: &[&BEAT_REPEAT, &ROBOTIZER, &TALK_BOX, &REZ] },
];

fn family_of(tag: &str) -> Option<(&'static FamilyModel, u8)> {
    for fam in FAMILIES {
        if let Some(pos) = fam.members.iter().position(|m| m.tag == tag) {
            return Some((fam, pos as u8));
        }
    }
    None
}

/// Resolves an attribute name to its knob index for a specific [`ir::KnobModel`].
///
/// For [`FamilyModel`] entries, inspects ONLY the active variant encoded in the
/// trailing discriminator slot (`model.saved.last()`) and guarantees the returned
/// index is strictly `< model.knobs.len()`, preventing discriminator overwrites or
/// cross-variant parameter corruption.
#[must_use]
pub fn attr_index_for(model: &ir::KnobModel, name: &str) -> Option<usize> {
    let idx = if let Some(fam) = FAMILIES.iter().find(|f| f.id == model.id) {
        let variant = model.saved.last()?.round() as usize;
        let member = fam.members.get(variant)?;
        member.attrs.iter().position(|a| a.name == name)?
    } else {
        let m = ALL.iter().find(|m| m.id == model.id)?;
        m.attrs.iter().position(|a| a.name == name)?
    };
    (idx < model.knobs.len()).then_some(idx)
}

/// Resolves an attribute name to its knob index for single-module `id`.
#[must_use]
pub fn attr_index(id: ir::ModelId, name: &str) -> Option<usize> {
    if FAMILIES.iter().any(|f| f.id == id) {
        return None;
    }
    let m = ALL.iter().find(|m| m.id == id)?;
    m.attrs.iter().position(|a| a.name == name)
}

/// All UVI effect modules (122 elements).
#[rustfmt::skip]
pub static ALL: &[&UviModule] = &[
    &THREE_BAND_SHELVES, &DIGITAL_EQ, &SPARK_VERB, &MAXIMIZER, &WAVE_SHAPER, &FLANGER, &PHASOR,
    &DIODE_CLIPPER, &XPANDER_FILTER, &DRIVE, &DUAL_DELAY, &CONVOLVER, &SAMPLED_REVERB, &CHORUS,
    &WHITE_CHORUS, &ANALOG_CHORUS, &SIMPLE_DELAY, &BUZZ, &DELAY_BBD, &ROTARY, &REDUX, &BIT_CRUSHER,
    &AUTO_WAH, &RING_MODULATOR, &BIQUAD_FILTER, &TRACK_DELAY, &GAIN_MATRIX, &ONE_POLE, &MS20,
    &COMB_FILTER, &COMP_EXP, &COMPRESSOR,
    // Filters & EQs (27)
    &PARAMETRIC_EQ, &MOOG_FILTER, &IIR_LFO_FILTER, &UVI_FILTER, &MOOG_LADDER, &ARP4023, &MS20_DUAL,
    &SKF, &SVF, &STEINER, &DIGITAL_FILTER, &PHASOR_FILTER, &BRICKWALL_FILTER, &CROSSOVER_FILTER,
    &HIGHPASS_FILTER_RL, &FX_FILTER, &LOWPASS_GATE_FX, &VOWEL_FILTER, &VOWELS, &FORMANT_CRUSHER,
    &WAH_WAH, &PULTEC, &TILT, &BIG_MUFF_TONE, &TONE_STACK, &THREE_BAND_EQ, &TWO_BAND_EQ,
    // Dynamics, Mastering & Analyzers (15)
    &THREE_BAND_COMP, &LA2A, &FET_COMPRESSOR, &FEEDBACK_COMPRESSOR, &FEEDFORWARD_COMPRESSOR, &GATE,
    &BRICKWALL_LIMITER, &LIMITER, &THREE_BAND_LIMITER, &UVI_MASTERING, &LOUDNESS_METER,
    &PHASE_METER, &SPECTRUM_ANALYZER, &SPECTROGRAM_ANALYZER, &TUNER,
    // Drives, Amps & Lo-Fi (13)
    &GARAGE_FUZZ, &SMOOTH_OVERDRIVE, &STRAIGHT_FUZZ, &EXCITER, &JCM_AMP, &TS_DRIVE, &BOX_MODELER,
    &DOUBLE_DRIVE, &UVI_DRIVE, &REDUX2, &RETRO, &VINYL, &WAVEFOLDER_FX,
    // Delays, Reverbs, Modulation & Spatial (26)
    &DUAL_DELAY_X, &ROTARY2, &BLOOM, &DIFFUSION, &PLAIN_REVERB, &FILTERED_REVERB, &DELAYED_REVERB,
    &GATE_REVERB, &DIFFUSE_DELAY, &DIFFUSE_DELAY_NESTED, &FAT_DELAY, &FX_DELAY, &PING_PONG_DELAY,
    &STEREO_DELAY, &TAPE_ECHO, &ANALOG_FLANGER, &CHORUS_BBD, &ENSEMBLE, &WIDENER, &CROSS_PHASER,
    &PHASER, &DISPERSOR, &ONE_WAY_ROTARY_SPEAKER, &TWO_WAY_ROTARY_SPEAKER, &AUTOPAN, &TREMOLO,
    // Pitch, Resonator & Creative (9)
    &HARMONIC_RESONATORS, &FREQ_SHIFTER, &HARMONIZER, &SHIFTER, &GRANULIZER, &BEAT_REPEAT,
    &ROBOTIZER, &TALK_BOX, &REZ,
];

/// [`UviModule::load`] for a test: the effect at `node`, which must load.
#[cfg(test)]
pub(super) fn load_one(node: Node, notes: &mut Notes) -> Result<ir::Effect, String> {
    UviModule::load(node, notes)?.ok_or_else(|| format!("{node:?} not carried"))
}

/// Looks up a UVI module by its XML tag name.
#[must_use]
pub fn by_tag(tag: &str) -> Option<&'static UviModule> {
    ALL.iter().copied().find(|m| m.tag == tag)
}

/// Registers every UVI effect module in `kontra-ir`'s wait-free model table.
pub fn register_all() {
    for fam in FAMILIES {
        ir::register_model(fam.id, fam);
    }
    for module in ALL {
        module.register();
    }
    ir::register_model(ids::SAMPLED_REVERB_DAMP, &SAMPLED_REVERB_DAMP_MODEL);
    ir::register_model(ids::SAMPLED_REVERB_WIDTH, &SAMPLED_REVERB_WIDTH_MODEL);
    ir::register_model(ids::GATE_REVERB_GATE, &GATE_REVERB_GATE_MODEL);
}

/// Decodes a UVI XML insert node into `(ir::KnobModel, Vec<(String, u8)>)`
/// where each entry in the map links an XML attribute name to its knob index.
///
/// For `DigitalEq` and `ParametricEQ`, `eq_chunk` selects the 4-band EQ slice
/// (`0..4` / `0..2`) and `keep_disabled` retains declared-but-disabled bands so
/// scripts can toggle `Enabled{n}` / `Enable{n}` live.
pub(super) fn decode_model(
    node: Node,
    eq_chunk: usize,
    keep_disabled: bool,
) -> Option<(ir::KnobModel, Vec<(String, u8)>)> {
    let val = |attr: &str, default: f64| num(node, attr, default).unwrap_or(default) as f32;
    if let Some(m) = by_tag(node.tag_name().name()).filter(|m| !m.attrs.is_empty()) {
        let mut saved = m.saved(node).ok()?;
        let knobs = saved.len();
        if node.has_tag_name("Convolver") {
            saved.push(saved.get(2).copied().unwrap_or(0.0));
        }
        let map = (m.attrs.iter().enumerate())
            .filter(|(_, a)| a.scripted)
            .filter_map(|(i, a)| Some((a.name.to_owned(), u8::try_from(i).ok()?)))
            .collect();
        return Some((m.knob_model(knobs, &saved), map));
    }
    match node.tag_name().name() {
        "ParametricEQ" => filters::decode_parametric_eq_model(node, eq_chunk),
        "DigitalEq" => {
            let (mut saved, mut map, mut band, mut chunk_has_bands) =
                ([0.0f32; 21], Vec::new(), 0usize, false);
            saved[0] = val("GainScale", 1.0);
            for n in 1..=16u8 {
                let enabled = flag(node, &format!("Enabled{n}"));
                if !(enabled
                    || (keep_disabled && node.attribute(format!("Enabled{n}").as_str()).is_some()))
                {
                    continue;
                }
                let kind = num(node, &format!("Type{n}"), 6.0).unwrap_or(6.0) as i32;
                let shape_code = match kind {
                    0 => 4.0f32,
                    1 => 5.0,
                    4 => 1.0,
                    5 => 2.0,
                    6 => 3.0,
                    _ => continue,
                };
                const SLOPES: [usize; 8] = [1, 2, 3, 4, 6, 8, 12, 16];
                let slope = num(node, &format!("Slope{n}"), 0.0).unwrap_or(0.0) as usize;
                let stages = (SLOPES
                    .get(slope.min(SLOPES.len() - 1))
                    .copied()
                    .unwrap_or(2)
                    / 2)
                .max(1);
                let stage_gain = if matches!(kind, 0 | 1) {
                    0.0
                } else {
                    val(&format!("Gain{n}"), 0.0) / stages as f32
                };
                for s in 0..stages {
                    if band / 4 == eq_chunk {
                        let (b, base) = (band % 4, 1 + 3 * (band % 4));
                        chunk_has_bands = true;
                        if let Some([sf, sg, swq]) = saved.get_mut(base..base + 3) {
                            *sf = val(&format!("Freq{n}"), 1000.0);
                            *sg = stage_gain;
                            let (bw, qn, q_def) = (
                                format!("Bandwidth{n}"),
                                format!("Q{n}"),
                                f64::from(std::f32::consts::FRAC_1_SQRT_2),
                            );
                            *swq = if kind != 6 {
                                val(&qn, q_def)
                            } else if node.attribute(&*bw).is_some()
                                || node.attribute(&*qn).is_none()
                            {
                                val(&bw, 1.0)
                            } else {
                                (2.0 * (0.5 / val(&qn, q_def).clamp(0.05, 24.0)).asinh()
                                    / std::f32::consts::LN_2)
                                    .max(1e-3)
                            };
                        }
                        if let Some(slot) = saved.get_mut(13 + b) {
                            *slot = shape_code;
                        }
                        if let Some(slot) = saved.get_mut(17 + b) {
                            *slot = f32::from(u8::from(enabled));
                        }
                        if s == 0
                            && let Some(idx) = u8::try_from(base).ok()
                        {
                            let wq_attr = if kind == 6 {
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
                    band += 1;
                }
            }
            if !chunk_has_bands {
                return None;
            }
            map.push(("GainScale".to_owned(), 0));
            Some((DIGITAL_EQ.knob_model(21, &saved), map))
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use super::*;

    #[test]
    fn all_uvi_modules_have_unique_ids_in_uvi_band_and_register() {
        register_all();
        let mut seen_tags = HashSet::new();
        let mut seen_single_ids = HashSet::new();
        let fam_ids: HashSet<ir::ModelId> = FAMILIES.iter().map(|f| f.id).collect();
        for m in ALL {
            assert!(seen_tags.insert(m.tag), "duplicate UVI tag {}", m.tag);
            if family_of(m.tag).is_none() {
                assert!(
                    seen_single_ids.insert(m.id) && !fam_ids.contains(&m.id),
                    "duplicate dedicated UVI ModelId {:?} on {}",
                    m.id,
                    m.tag
                );
            }
            assert!(
                m.id.0 >= ir::ModelId::UVI_BASE && m.id.0 < ir::ModelId::TEST_BASE,
                "UVI module {} ID {:?} outside UVI band",
                m.tag,
                m.id
            );
            assert!(
                ir::model(m.id).is_some(),
                "UVI module {} not registered",
                m.tag
            );
            assert_eq!(by_tag(m.tag).map(|x| x.id), Some(m.id));
            if !m.attrs.is_empty() {
                let defaults: Vec<f32> = m.attrs.iter().map(|a| a.default).collect();
                let built = m
                    .build_fresh(&defaults)
                    .unwrap_or_else(|| panic!("{} failed build_fresh", m.tag));
                let km = m.knob_model(defaults.len(), &defaults);
                let base = ir::Effect {
                    kind: ir::EffectKind::Other,
                    bypass: false,
                    output: 1.0,
                    dry: 0.0,
                };
                assert!(
                    ir::eval_model_effect(km.id, &km.saved, &base).is_some(),
                    "{} failed eval_model_effect roundtrip",
                    m.tag
                );
                if m.tag != "Convolver" && m.tag != "SampledReverb" {
                    assert!(
                        !matches!(built.kind, ir::EffectKind::Other),
                        "{} built EffectKind::Other",
                        m.tag
                    );
                }
            }
        }
        // Verify zero attr_index collisions inside every family.
        for fam in FAMILIES {
            let mut idx_map = std::collections::HashMap::new();
            for m in fam.members {
                for (i, a) in m.attrs.iter().enumerate() {
                    if let Some(&prev) = idx_map.get(a.name) {
                        assert_eq!(
                            prev, i,
                            "attr_index collision on {}.{} ({} vs {})",
                            m.tag, a.name, prev, i
                        );
                    }
                    idx_map.insert(a.name, i);
                }
            }
        }
        assert_eq!(ALL.len(), 122);
    }

    #[test]
    fn sampled_reverb_exposes_live_damping_width_and_normalize_power() {
        let xml = r#"<SampledReverb Wet="0.5" Dry="0.25" NormalizePower="0" DampingLow="0.2" DampingHigh="0.4" Width="0.5"/>"#;
        let doc = roxmltree::Document::parse(xml).unwrap();
        let (model, map) = decode_model(doc.root_element(), 0, true).unwrap();
        let names: Vec<_> = map.iter().map(|(n, _)| n.as_str()).collect();
        assert_eq!(
            names,
            [
                "Wet",
                "Dry",
                "NormalizePower",
                "DampingLow",
                "DampingHigh",
                "Width"
            ]
        );
        assert_eq!(model.saved.get(2), Some(&0.0));
    }
}
