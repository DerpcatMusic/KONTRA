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

mod delay;
mod extra;
mod reverb;
mod shaper;
mod sweep;

pub use delay::DUAL_DELAY;
pub use extra::{
    ANALOG_CHORUS, AUTO_WAH, BIQUAD_FILTER, BIT_CRUSHER, BUZZ, CHORUS, COMP_EXP, COMPRESSOR,
    DELAY_BBD, REDUX, RING_MODULATOR, ROTARY, SIMPLE_DELAY, WHITE_CHORUS,
};
pub use reverb::SPARK_VERB;
pub use shaper::{DIODE_CLIPPER, WAVE_SHAPER};
pub use sweep::{FLANGER, PHASOR};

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

impl Attr {
    /// A number, `default` when absent.
    #[must_use]
    pub const fn num(name: &'static str, default: f32) -> Self {
        Self {
            name,
            default,
            flag: false,
            scripted: true,
        }
    }

    /// A 0/1 flag, off when absent.
    #[must_use]
    pub const fn flag(name: &'static str) -> Self {
        Self {
            name,
            default: 0.0,
            flag: true,
            scripted: true,
        }
    }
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
    /// Registers this module in `kontra-ir`'s wait-free model table (idempotent).
    #[inline]
    pub fn register(&'static self) {
        ir::register_model(self.id, self);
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
pub mod ids {
    use kontra_ir::ModelId;

    const B: u16 = ModelId::UVI_BASE;

    pub const THREE_BAND_SHELVES: ModelId = ModelId(B);
    pub const DIGITAL_EQ: ModelId = ModelId(B + 1);
    pub const SPARK_VERB: ModelId = ModelId(B + 2);
    pub const MAXIMIZER: ModelId = ModelId(B + 3);
    pub const WAVE_SHAPER: ModelId = ModelId(B + 4);
    pub const FLANGER: ModelId = ModelId(B + 5);
    pub const PHASOR: ModelId = ModelId(B + 6);
    pub const DIODE_CLIPPER: ModelId = ModelId(B + 7);
    pub const XPANDER_FILTER: ModelId = ModelId(B + 8);
    pub const DRIVE: ModelId = ModelId(B + 9);
    pub const DUAL_DELAY: ModelId = ModelId(B + 10);
    pub const CONVOLVER: ModelId = ModelId(B + 11);
    pub const SAMPLED_REVERB: ModelId = ModelId(B + 12);
    pub const CHORUS: ModelId = ModelId(B + 13);
    pub const WHITE_CHORUS: ModelId = ModelId(B + 14);
    pub const ANALOG_CHORUS: ModelId = ModelId(B + 15);
    pub const SIMPLE_DELAY: ModelId = ModelId(B + 16);
    pub const BUZZ: ModelId = ModelId(B + 17);
    pub const DELAY_BBD: ModelId = ModelId(B + 18);
    pub const ROTARY: ModelId = ModelId(B + 19);
    pub const REDUX: ModelId = ModelId(B + 20);
    pub const BIT_CRUSHER: ModelId = ModelId(B + 21);
    pub const AUTO_WAH: ModelId = ModelId(B + 22);
    pub const RING_MODULATOR: ModelId = ModelId(B + 23);
    pub const BIQUAD_FILTER: ModelId = ModelId(B + 24);
    pub const TRACK_DELAY: ModelId = ModelId(B + 25);
    pub const GAIN_MATRIX: ModelId = ModelId(B + 26);
    pub const ONE_POLE: ModelId = ModelId(B + 27);
    pub const MS20: ModelId = ModelId(B + 28);
    pub const COMB_FILTER: ModelId = ModelId(B + 29);
    pub const COMP_EXP: ModelId = ModelId(B + 30);
    pub const COMPRESSOR: ModelId = ModelId(B + 31);
}

/// SampledReverb un-normalized wet scaling (−20 dB).
pub(super) const RAW_WET: f32 = 0.1;

/// Octaves of the 20 Hz .. 20 kHz filter frequency range.
const FREQ_OCTAVES: f32 = 9.965_784;
const SPEED_OF_SOUND: f64 = 340.0;
/// The DualDelay engine's longest line, seconds.
const DUAL_DELAY_MAX_S: f64 = 5.0;

/// Builds a standard [`ir::Effect`] carrying `current.bypass`.
pub(super) const fn eff(
    kind: ir::EffectKind,
    current: &ir::Effect,
    output: f32,
    dry: f32,
) -> ir::Effect {
    ir::Effect {
        kind,
        bypass: current.bypass,
        output,
        dry,
    }
}

/// Shared zeroed/identity defaults for `ir::Delay` builders (`DualDelay`, `Flanger`).
pub(super) const DELAY_BASE: ir::Delay = ir::Delay {
    direct: 0.0,
    time: ir::DelayTime::Ms(0.0),
    depth_ms: 0.0,
    second_head: false,
    input: ir::IDENTITY,
    feedback: ir::IDENTITY,
    output: ir::IDENTITY,
    damping_hz: f32::INFINITY,
    low_cut_hz: 0.0,
    steep_low_cut: false,
    body: std::borrow::Cow::Borrowed(&[]),
    triangle_s: None,
    shape: std::borrow::Cow::Borrowed(&[]),
    noise: [0.0; 2],
    high_shelf: None,
    spread_ms: 0.0,
    rate: ir::Rate::Hz(1.0),
    phase: 0.0,
};

/// ThreeBandShelves: UVI's one biquad ([ref] → [ref]) is the
/// mid gain times a first-order low shelf at FreqLowMid and a first-order
/// high shelf at FreqMidHigh, each by its band's gain over the mid's
/// (bilinear, tan-prewarped, [ref]). A cookbook shelf at slope 0.5 is
/// that first-order shelf exactly.
///
/// Knobs: `[FreqLowMid, FreqMidHigh, GainLow, GainMid, GainHigh]`.
fn three_band_shelves_report(_node: Node, _notes: &mut Notes) -> Result<(), String> {
    Ok(())
}

pub static THREE_BAND_SHELVES: UviModule = UviModule {
    id: ids::THREE_BAND_SHELVES,
    tag: "ThreeBandShelves",
    attrs: &[
        Attr::num("FreqLowMid", 200.0),
        Attr::num("FreqMidHigh", 4000.0),
        Attr::num("GainLow", 0.0),
        Attr::num("GainMid", 0.0),
        Attr::num("GainHigh", 0.0),
    ],
    report: three_band_shelves_report,
    build_effect: |p, current| {
        let [f_low, f_high, g_low, g_mid, g_high] = *p else {
            return None;
        };
        let bands = [
            ir::Bell {
                shape: ir::Shape::LowShelf,
                hz: f_low,
                q: 0.5,
                gain_db: g_low - g_mid,
            },
            ir::Bell {
                shape: ir::Shape::HighShelf,
                hz: f_high,
                q: 0.5,
                gain_db: g_high - g_mid,
            },
            ir::Bell::FLAT,
            ir::Bell::FLAT,
        ];
        Some(eff(
            ir::EffectKind::Eq(bands),
            current,
            DB_GAIN.eval_unclamped(g_mid),
            0.0,
        ))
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
/// `[GainScale, f0, g0, bw0, f1, g1, bw1, f2, g2, bw2, f3, g3, bw3, s0, s1, s2, s3, e0, e1, e2, e3]`
/// where `s_i`: `0 = flat, 1 = LowShelf, 2 = HighShelf, 3 = Peak, 4 = LowPass, 5 = HighPass`,
/// and `e_i`: `> 0.5` enabled (defaults to enabled when `p.len() == 17`).
pub static DIGITAL_EQ: UviModule = UviModule {
    id: ids::DIGITAL_EQ,
    tag: "DigitalEq",
    attrs: &[],
    report: digital_eq_report,
    build_effect: |p, current| {
        if p.len() < 17 {
            return None;
        }
        let scale = p.first().copied()?;
        let make = |i: usize| -> ir::Bell {
            if p.get(17 + i).copied().unwrap_or(1.0) <= 0.5 {
                return ir::Bell::FLAT;
            }
            let b = 1 + 3 * i;
            let (hz, gain, bw) = (
                p.get(b).copied().unwrap_or(1000.0),
                p.get(b + 1).copied().unwrap_or(0.0),
                p.get(b + 2).copied().unwrap_or(1.0),
            );
            let shape = match p.get(13 + i).copied().unwrap_or(0.0).round() as i32 {
                1 => ir::Shape::LowShelf,
                2 => ir::Shape::HighShelf,
                3 => ir::Shape::Peak,
                4 => ir::Shape::LowPass,
                5 => ir::Shape::HighPass,
                _ => return ir::Bell::FLAT,
            };
            let q = match shape {
                ir::Shape::Peak => {
                    let w = bw.max(1e-3);
                    1.0 / ((w / 2.0).exp2() - (-w / 2.0).exp2())
                }
                ir::Shape::LowPass | ir::Shape::HighPass => std::f32::consts::FRAC_1_SQRT_2,
                ir::Shape::LowShelf | ir::Shape::HighShelf => 1.0,
            };
            ir::Bell {
                shape,
                hz: hz.clamp(20.0, 20_000.0),
                q,
                gain_db: gain * scale,
            }
        };
        Some(ir::Effect {
            kind: ir::EffectKind::Eq([make(0), make(1), make(2), make(3)]),
            bypass: current.bypass,
            output: 1.0,
            dry: 0.0,
        })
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
pub static MAXIMIZER: UviModule = UviModule {
    id: ids::MAXIMIZER,
    tag: "Maximizer",
    attrs: &[
        Attr::num("Threshold", 0.0),
        Attr::num("Ceiling", -0.1),
        Attr::num("SlewRate", 0.0),
        Attr::num("CeilingMode", 0.0),
        Attr::num("Knee", 0.0),
        Attr::num("Attack", 0.0),
        Attr::num("Release", 10.0),
        Attr::num("ReleaseBlend", 0.0),
        Attr::num("Lookahead", 0.0),
    ],
    report: |node, notes| {
        // ponytail: TruePeak (Off in every corpus program) adds a 6-frame
        // oversampled detector; it is reported, not modelled.
        if num(node, "TruePeak", 0.0)? != 0.0 {
            notes.add(ir::Impact::Audible, "maximizer TruePeak", "");
        }
        Ok(())
    },
    build_effect: |p, current| {
        let [
            threshold,
            ceiling,
            slew,
            mode,
            knee,
            attack,
            release,
            blend,
            lookahead,
        ] = *p
        else {
            return None;
        };
        let slew = f64::from(slew);
        let kind = ir::EffectKind::Limiter(ir::Limiter {
            input_db: ceiling - threshold,
            ceiling_db: ceiling,
            release_ms: if slew > 0.0 {
                (slew * 20.0 * LOG10_2 / 10.0) as f32
            } else {
                0.0
            },
            knee_db: knee.max(0.0),
            attack_ms: if mode == 0.0 { 0.0 } else { attack.max(0.0) },
            smooth_ms: release.max(0.0),
            slow: blend.clamp(0.0, 1.0),
            lookahead_ms: lookahead.max(0.0),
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
pub static XPANDER_FILTER: UviModule = UviModule {
    id: ids::XPANDER_FILTER,
    tag: "XpanderFilter",
    attrs: &[
        Attr::num("Freq", 20_000.0),
        Attr::num("Q", 0.0),
        Attr::num("Drive", 0.0),
        Attr::num("Mode", 0.0),
        Attr::num("Algorithm", 0.0),
        Attr::num("Fat", 1.0),
    ],
    report: xpander_filter_report,
    build_effect: |p, current| {
        let [hz, q, drive_db, mode, algorithm, fat] = *p else {
            return None;
        };
        let q = q.clamp(0.0, 1.0);
        let drive_db = drive_db.clamp(-20.0, 20.0);
        let taps = (mode.round().clamp(0.0, 11.0) as u8) + 1;
        let ladder = if (algorithm - 1.0).abs() < 0.5 {
            ir::Ladder::ZeroDelay(taps)
        } else {
            ir::Ladder::Explicit {
                taps,
                fat: fat.clamp(0.0, 1.0),
            }
        };
        let filter = ir::Filter {
            pass: if (mode - 1.0).abs() < 0.5 {
                ir::Pass::High
            } else {
                ir::Pass::Low
            },
            hz: hz.clamp(20.0, 20_000.0),
            stages: 0,
            ladder: Some(ladder),
            damping: [2.0 * (1.0 - q); 3],
            gain: DB_GAIN.eval_unclamped(drive_db),
            octaves: FREQ_OCTAVES,
            q_octaves: 0.0,
        };
        Some(eff(ir::EffectKind::Filter(filter), current, 1.0, 0.0))
    },
};

/// Drive: `[DriveAmount, Mode]`. ponytail, unverified (no UVI render
/// oracle): it takes the WaveShaper's drive law and `tanh`, normalised to
/// unity at full scale, so a hard drive adds colour, not level; a Mode
/// other than 0 is reported and not carried.
pub static DRIVE: UviModule = UviModule {
    id: ids::DRIVE,
    tag: "Drive",
    attrs: &[Attr::num("DriveAmount", 0.0), Attr::num("Mode", 0.0)],
    report: |node, notes| {
        if num(node, "Mode", 0.0)? != 0.0 {
            notes.add(ir::Impact::Audible, "Drive mode", "");
        }
        Ok(())
    },
    build_effect: |p, current| {
        let [amount, mode] = *p else {
            return None;
        };
        if mode != 0.0 {
            return None;
        }
        let d = WAVESHAPER_DRIVE.eval(amount.clamp(0.0, 1.0));
        let shaper = ir::Shaper {
            pre_lowpass_hz: None,
            curve: ir::DriveCurve::Tanh(d),
            lowpass_hz: None,
            highpass_hz: None,
            sections: ir::Sections::NONE,
        };
        Some(eff(
            ir::EffectKind::Shaper(shaper),
            current,
            1.0 / d.tanh().max(f32::EPSILON),
            0.0,
        ))
    },
};

fn convolver_report(_node: Node, _notes: &mut Notes) -> Result<(), String> {
    Ok(())
}

/// Convolver: `[Wet, Dry, NormalizePower]` (preserves `current.kind` impulse index).
pub static CONVOLVER: UviModule = UviModule {
    id: ids::CONVOLVER,
    tag: "Convolver",
    attrs: &[
        Attr::num("Wet", 1.0),
        Attr::num("Dry", 0.0),
        Attr::flag("NormalizePower"),
    ],
    report: convolver_report,
    build_effect: |p, current| {
        let [wet, dry, _normalized] = *p else {
            return None;
        };
        let output = if matches!(current.kind, ir::EffectKind::OtherWet) {
            1.0
        } else {
            wet
        };
        Some(eff(current.kind.clone(), current, output, dry))
    },
};

fn sampled_reverb_report(_node: Node, _notes: &mut Notes) -> Result<(), String> {
    Ok(())
}

/// SampledReverb: `[Wet, Dry, NormalizePower, DampingLow, DampingHigh, Width]`
/// (preserves `current.kind` impulse index; `Time` and `PreDelay` use `ImpulseKnob`).
pub static SAMPLED_REVERB: UviModule = UviModule {
    id: ids::SAMPLED_REVERB,
    tag: "SampledReverb",
    attrs: &[
        Attr::num("Wet", 1.0),
        Attr::num("Dry", 0.0),
        Attr::flag("NormalizePower"),
        Attr::num("DampingLow", 0.0),
        Attr::num("DampingHigh", 0.0),
        Attr::num("Width", 0.0),
    ],
    report: sampled_reverb_report,
    build_effect: |p, current| {
        let [wet, dry, normalized, _damp_lo, _damp_hi, _width] = *p else {
            return None;
        };
        let scale = if normalized > 0.5 { 1.0 } else { RAW_WET };
        let output = if matches!(current.kind, ir::EffectKind::OtherWet) {
            1.0
        } else {
            wet * scale
        };
        Some(eff(current.kind.clone(), current, output, dry))
    },
};

fn track_delay_report(node: Node, notes: &mut Notes) -> Result<(), String> {
    if num(node, "DelayTime", 0.0)? < 0.0 {
        notes.add(ir::Impact::Audible, "TrackDelay negative time", "");
    }
    Ok(())
}

/// TrackDelay: `[DelayTime, SyncToHost]`. `DelayTime` is in seconds (`0..=5.0`).
pub static TRACK_DELAY: UviModule = UviModule {
    id: ids::TRACK_DELAY,
    tag: "TrackDelay",
    attrs: &[Attr::num("DelayTime", 0.0), Attr::flag("SyncToHost")],
    report: track_delay_report,
    build_effect: |p, current| {
        let [time_s, sync] = *p else { return None };
        let synced = sync > 0.5;
        let delay = ir::Delay {
            time: if synced {
                ir::DelayTime::Beats(time_s.max(0.0))
            } else {
                ir::DelayTime::Ms((time_s.clamp(0.0, 5.0)) * 1000.0)
            },
            feedback: [[0.0, 0.0], [0.0, 0.0]],
            direct: 0.0,
            ..DELAY_BASE
        };
        Some(eff(ir::EffectKind::Delay(delay), current, 1.0, 0.0))
    },
};

fn gain_matrix_report(node: Node, notes: &mut Notes) -> Result<(), String> {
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

/// GainMatrix (2×2 stereo core): `[Gain_1_1, Gain_2_1, Gain_1_2, Gain_2_2]`.
pub static GAIN_MATRIX: UviModule = UviModule {
    id: ids::GAIN_MATRIX,
    tag: "GainMatrix",
    attrs: &[
        Attr::num("Gain_1_1", 1.0),
        Attr::num("Gain_2_1", 0.0),
        Attr::num("Gain_1_2", 0.0),
        Attr::num("Gain_2_2", 1.0),
    ],
    report: gain_matrix_report,
    build_effect: |p, current| {
        let [ll, lr, rl, rr] = *p else { return None };
        Some(eff(
            ir::EffectKind::Matrix([[ll, lr], [rl, rr]]),
            current,
            1.0,
            0.0,
        ))
    },
};

fn one_pole_report(_node: Node, _notes: &mut Notes) -> Result<(), String> {
    Ok(())
}

/// OnePole: `[Freq, Mode, KeyTracking]`.
pub static ONE_POLE: UviModule = UviModule {
    id: ids::ONE_POLE,
    tag: "OnePole",
    attrs: &[
        Attr::num("Freq", 20_000.0),
        Attr::num("Mode", 0.0),
        Attr::flag("KeyTracking"),
    ],
    report: one_pole_report,
    build_effect: |p, current| {
        let [hz, mode, _kt] = *p else { return None };
        let filter = ir::Filter {
            pass: if (mode - 1.0).abs() < 0.5 {
                ir::Pass::High
            } else {
                ir::Pass::Low
            },
            hz: hz.clamp(20.0, 20_000.0),
            stages: 0,
            ladder: Some(ir::Ladder::OnePole),
            damping: [2.0; 3],
            gain: 1.0,
            octaves: FREQ_OCTAVES,
            q_octaves: 0.0,
        };
        Some(eff(ir::EffectKind::Filter(filter), current, 1.0, 0.0))
    },
};

fn ms20_report(_node: Node, _notes: &mut Notes) -> Result<(), String> {
    Ok(())
}

/// MS20: `[Freq, Q, Morph, ReferenceVoltage, ResonanceTrim, KeyTracking]`.
pub static MS20: UviModule = UviModule {
    id: ids::MS20,
    tag: "MS20",
    attrs: &[
        Attr::num("Freq", 20_000.0),
        Attr::num("Q", 0.0),
        Attr::num("Morph", 1.0),
        Attr::num("ReferenceVoltage", 1.0),
        Attr::num("ResonanceTrim", 0.5),
        Attr::flag("KeyTracking"),
    ],
    report: ms20_report,
    build_effect: |p, current| {
        let [hz, q, morph, ref_v, trim, _kt] = *p else {
            return None;
        };
        let q = q.clamp(0.0, 1.0);
        let filter = ir::Filter {
            pass: ir::Pass::Low,
            hz: hz.clamp(20.0, 20_000.0),
            stages: 0,
            ladder: Some(ir::Ladder::SallenKey {
                morph: morph.clamp(0.0, 1.0),
                curve: super::filters::trim_curve(f64::from(trim)),
            }),
            damping: [2.0 * (1.0 - q); 3],
            gain: ref_v.max(0.01),
            octaves: FREQ_OCTAVES,
            q_octaves: 0.0,
        };
        Some(eff(ir::EffectKind::Filter(filter), current, 1.0, 0.0))
    },
};

fn comb_filter_report(node: Node, notes: &mut Notes) -> Result<(), String> {
    let mode = num(node, "Mode", 0.0)? as i32;
    if !(0..=3).contains(&mode) {
        notes.add(ir::Impact::Audible, "CombFilter mode", "");
    }
    Ok(())
}

/// CombFilter: `[Freq, Q, Mode, Algorithm, KeyTracking]`.
pub static COMB_FILTER: UviModule = UviModule {
    id: ids::COMB_FILTER,
    tag: "CombFilter",
    attrs: &[
        Attr::num("Freq", 440.0),
        Attr::num("Q", 0.0),
        Attr::num("Mode", 0.0),
        Attr::num("Algorithm", 0.0),
        Attr::flag("KeyTracking"),
    ],
    report: comb_filter_report,
    build_effect: |p, current| {
        let [hz, q, raw_mode, _algo, _kt] = *p else {
            return None;
        };
        let mode_i = raw_mode.round() as i32;
        if matches!(current.kind, ir::EffectKind::CombBank(_)) {
            let (mode, polarity) = match mode_i {
                1 => (ir::CombMode::ThruZero, ir::Polarity::Normal),
                2 => (ir::CombMode::Scan, ir::Polarity::Normal),
                3 => (ir::CombMode::Standard, ir::Polarity::Inverted),
                _ => (ir::CombMode::Standard, ir::Polarity::Normal),
            };
            let bank = ir::CombBank {
                root_hz: hz.max(20.0),
                ratio: [1.0; 4],
                detune: [1.0; 4],
                lowest_hz: 20.0,
                feedback: q.clamp(-0.999, 0.999),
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
            Some(eff(ir::EffectKind::CombBank(bank), current, 1.0, 0.0))
        } else {
            let q = q.clamp(-0.999, 0.999);
            let feedback = if mode_i == 3 { -q } else { q };
            let comb = ir::Comb {
                hz: hz.clamp(ir::COMB_LOWEST_HZ, 20_000.0),
                feedback,
                forward: mode_i == 1,
                octaves: FREQ_OCTAVES,
            };
            Some(eff(ir::EffectKind::Comb(comb), current, 1.0, 0.0))
        }
    },
};

/// All UVI effect modules.
pub static ALL: &[&UviModule] = &[
    &THREE_BAND_SHELVES,
    &DIGITAL_EQ,
    &SPARK_VERB,
    &MAXIMIZER,
    &WAVE_SHAPER,
    &FLANGER,
    &PHASOR,
    &DIODE_CLIPPER,
    &XPANDER_FILTER,
    &DRIVE,
    &DUAL_DELAY,
    &CONVOLVER,
    &SAMPLED_REVERB,
    &CHORUS,
    &WHITE_CHORUS,
    &ANALOG_CHORUS,
    &SIMPLE_DELAY,
    &BUZZ,
    &DELAY_BBD,
    &ROTARY,
    &REDUX,
    &BIT_CRUSHER,
    &AUTO_WAH,
    &RING_MODULATOR,
    &BIQUAD_FILTER,
    &TRACK_DELAY,
    &GAIN_MATRIX,
    &ONE_POLE,
    &MS20,
    &COMB_FILTER,
    &COMP_EXP,
    &COMPRESSOR,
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
    for module in ALL {
        module.register();
    }
}

/// Decodes a UVI XML insert node into `(ir::KnobModel, Vec<(String, u8)>)`
/// where each entry in the map links an XML attribute name to its knob index.
///
/// For `DigitalEq`, `eq_chunk` selects the 4-band EQ slice (`0..4`) and
/// `keep_disabled` retains declared-but-disabled bands so scripts can toggle
/// `Enabled{n}` live.
pub(super) fn decode_model(
    node: Node,
    eq_chunk: usize,
    keep_disabled: bool,
) -> Option<(ir::KnobModel, Vec<(String, u8)>)> {
    let val = |attr: &str, default: f64| num(node, attr, default).unwrap_or(default) as f32;
    if let Some(m) = by_tag(node.tag_name().name()).filter(|m| !m.attrs.is_empty()) {
        let saved = m.saved(node).ok()?;
        let map = (m.attrs.iter().enumerate())
            .filter(|(_, a)| a.scripted)
            .filter_map(|(i, a)| Some((a.name.to_owned(), u8::try_from(i).ok()?)))
            .collect();
        return Some((m.knob_model(saved.len(), &saved), map));
    }
    match node.tag_name().name() {
        "DigitalEq" => {
            let scale = val("GainScale", 1.0);
            let mut saved = [0.0f32; 21];
            saved[0] = scale;
            let mut map = Vec::new();
            let mut band = 0usize;
            let mut chunk_has_bands = false;
            for n in 1..=16u8 {
                let enabled = flag(node, &format!("Enabled{n}"));
                let declared = enabled
                    || (keep_disabled && node.attribute(format!("Enabled{n}").as_str()).is_some());
                if !declared {
                    continue;
                }
                let kind = num(node, &format!("Type{n}"), 6.0).unwrap_or(6.0) as i32;
                let shape_code = match kind {
                    0 => 4.0f32,
                    1 => 5.0f32,
                    4 => 1.0f32,
                    5 => 2.0f32,
                    6 => 3.0f32,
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
                        let b = band % 4;
                        chunk_has_bands = true;
                        let base = 1 + 3 * b;
                        if let Some(slot) = saved.get_mut(base) {
                            *slot = val(&format!("Freq{n}"), 1000.0);
                        }
                        if let Some(slot) = saved.get_mut(base + 1) {
                            *slot = stage_gain;
                        }
                        if let Some(slot) = saved.get_mut(base + 2) {
                            *slot = val(&format!("Bandwidth{n}"), 1.0);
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
                            map.push((format!("Freq{n}"), idx));
                            map.push((format!("Gain{n}"), idx + 1));
                            if kind == 6 {
                                map.push((format!("Bandwidth{n}"), idx + 2));
                            }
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
        let mut seen = HashSet::new();
        for m in ALL {
            assert!(
                seen.insert(m.id),
                "duplicate UVI ModelId {:?} on {}",
                m.id,
                m.tag
            );
            assert!(
                m.id.0 >= ir::ModelId::UVI_BASE && m.id.0 < 128,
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
        }
        assert_eq!(ALL.len(), 32);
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
