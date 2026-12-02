//! Nonlinear colour in physical terms: a waveshaper, a reducer and an
//! overdrive. Each runs on each voice when it sits in a group rack. [`EffectParam`] names the
//! effect controls a route can move.

use std::borrow::Cow;

use crate::{Effect, EffectKind};

macro_rules! copy_struct {
    (
        $(#[$meta:meta])*
        pub struct $name:ident {
            $($ty:ty => [$($field:ident),+ $(,)?];)*
        }
    ) => {
        $(#[$meta])*
        #[derive(Clone, Copy, Debug, PartialEq)]
        pub struct $name {
            $($(pub $field: $ty,)+)*
        }
    };
}

/// A transfer curve and its amount (the engine's `drive::Curve`).
#[derive(Clone, Debug, PartialEq)]
pub enum DriveCurve {
    /// −1..=1: above 0 a soft clip, below 0 a cubic expansion.
    Soft(f32),
    /// 0..=1: a power law on small signals.
    Power(f32),
    /// The drive `d`: `sin(d·x)`.
    Sine(f32),
    /// The drive `d`: `asin(sin(d·x))`, a triangle fold.
    Fold(f32),
    /// The drive `d`: `tanh(d·x)`.
    Tanh(f32),
    /// The drive `d`: `atan(d·x)`.
    Atan(f32),
    /// The drive `d`: `x / √(1 + (d·x)²)` (unity on small signals, ceiling `1/d`).
    Saturate(f32),
    /// Measured odd curve over 0..=1, read at `d·|x|` and scaled by `1 / (d·slope at 0)`.
    Table {
        drive: f32,
        points: Cow<'static, [f32]>,
    },
    /// Two measured odd curves stacked in `rows` (half each), blended by `t` in 0..=1.
    Blend {
        drive: f32,
        rows: Cow<'static, [f32]>,
        t: f32,
    },
    /// Two asymmetric bipolar curves stacked in `rows` over −1..=1, blended by `t`.
    AsymBlend { rows: Cow<'static, [f32]>, t: f32 },
}

impl DriveCurve {
    /// Its amount or drive.
    pub fn amount_mut(&mut self) -> &mut f32 {
        match self {
            Self::Soft(x)
            | Self::Power(x)
            | Self::Sine(x)
            | Self::Fold(x)
            | Self::Tanh(x)
            | Self::Atan(x)
            | Self::Saturate(x)
            | Self::Table { drive: x, .. }
            | Self::Blend { drive: x, .. }
            | Self::AsymBlend { t: x, .. } => x,
        }
    }
}

/// Optional one-pole low-pass, a curve, then optional low-pass/Butterworth high-pass and `sections`.
#[derive(Clone, Debug, PartialEq)]
pub struct Shaper {
    pub pre_lowpass_hz: Option<f32>,
    pub curve: DriveCurve,
    pub lowpass_hz: Option<f32>,
    pub highpass_hz: Option<f32>,
    pub sections: crate::Sections,
}

copy_struct! {
    /// Sample hold, quantizer truncating toward zero, then noise; or a modelled [`Converter`].
    pub struct Crush {
        f32 => [rate, bits, noise, noise_tone];
        Option<Converter> => [converter];
    }
}

copy_struct! {
    /// Low-quality sampler converter pair (2x oversampled up to 48 kHz) with companding, dither and soft saturation.
    pub struct Converter {
        f32 => [
            clock_hz, jitter, pre_hz, post_hz, highpass_hz,
            step, mu, dither, drive_in, drive_out, soft, trim, wet, dry,
        ];
        bool => [midrise];
    }
}

copy_struct! {
    /// Diode ring modulator (the engine's `spatial::RingMod`).
    pub struct RingMod {
        f32 => [hz, spread, bias, quadrature, drive, highpass_hz, feedback, wet, dry];
        bool => [gate];
        RingSource => [source];
    }
}

/// A ring modulator's carrier.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum RingSource {
    /// A quadrature sine at `hz`.
    Oscillator,
    /// Input's own analytic pair (inverted quadrature) blended toward its envelope.
    Sidechain {
        contour: f32,
        attack: f32,
        release: f32,
        bandpass_hz: Option<f32>,
    },
    /// AM radio transmitter/receiver chain with band-pass, rectifier/product demodulation and noise.
    Radio {
        gain: f32,
        tuned_hz: f32,
        damping: f32,
        makeup: f32,
        product: f32,
        noise: f32,
    },
    /// Sine-to-triangle carrier modulated by a parabolic sine/square LFO into a stereo FM delay.
    Modulated {
        edge: f32,
        fm_ms: f32,
        lfo_rate: crate::Rate,
        lfo_depth: f32,
        lfo_square: bool,
    },
}

/// Overdrive pedal: one-pole splits around a 4x-oversampled clipping curve and tone low-pass.
#[derive(Clone, Debug, PartialEq)]
pub struct Overdrive {
    pub split_hz: [f32; 3],
    pub smooth_hz: [f32; 3],
    pub drive: f32,
    pub mix: f32,
    pub level: f32,
    pub curve: Cow<'static, [f32]>,
}

copy_struct! {
    /// Diode clipper circuit solved per frame with coupling high-pass, tone low-pass and DC blocker.
    pub struct Clipper {
        f32 => [drive, limit, tone_hz, coupling_hz, saturation, slope, asymmetry, dc_hz];
    }
}

/// Circuit voicing topology for [`AmpStack`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AmpVoicing {
    CleanCombo,
    BritishHighGain,
    ModernHighGain,
    ClassACombo,
    LeadHighGain,
    HardClipPedal,
    BassTube,
    MidOverdrive(u8),
}

copy_struct! {
    /// Multi-stage guitar/bass amplifier or distortion/overdrive pedal in physical units.
    pub struct AmpStack {
        AmpVoicing => [voicing];
        f32 => [
            preamp_gain, alt_preamp_gain, drive, master,
            bass_db, mid_db, mid_hz, treble_db, presence_db, resonance_db,
            tone_cut_hz, tremolo_hz, tremolo_depth, geq_gain_db,
        ];
        bool => [high_gain, bright, low_boost, high_boost, geq_enabled, mono];
        [f32; 9] => [geq_db];
    }
}

copy_struct! {
    /// Speaker cabinet and room early-reflection simulator in physical units.
    pub struct Cabinet {
        u8 => [model];
        f32 => [size, air, bass_db, treble_db];
    }
}

copy_struct! {
    /// Ten-character harmonic saturator with bass-preserving crossover and 3-band parametric EQ.
    pub struct ColorSat {
        u8 => [character];
        bool => [boost];
        f32 => [
            drive, boost_db, bass_saver, lpf_hz, hpf_hz,
            bass_db, mid_db, mid_hz, mid_q, treble_db, mix,
        ];
    }
}

/// Indexed controls (bands, stages, matrix cells) numbered per index.
pub const INDEXED: u8 = 8;

/// Defines [`EffectParam`] alongside its script-host [`EffectParam::code`] /
/// [`EffectParam::from_code`] numbering from a single source of truth.
macro_rules! define_effect_params {
    (
        plain: [$($p:ident),* $(,)?],
        indexed: [$($i:ident),* $(,)?],
        uncoded: [$($u:ident),* $(,)?]
    ) => {
        /// An effect control a route or a script moves, in the effect's own units.
        #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
        pub enum EffectParam {
            $($p,)*
            $($i(u8),)*
            $($u,)*
        }

        impl EffectParam {
            const PLAIN: &[Self] = &[$(Self::$p),*];

            /// This control's number; `None` for uncoded controls or indices past [`INDEXED`].
            #[must_use]
            pub fn code(self) -> Option<u16> {
                if let Some(n) = Self::PLAIN.iter().position(|&p| p == self) {
                    return u16::try_from(n).ok();
                }
                let mut base = u16::try_from(Self::PLAIN.len()).ok()?;
                $(
                    if let Self::$i(k) = self {
                        return (k < INDEXED).then(|| base + u16::from(k));
                    }
                    base += u16::from(INDEXED);
                )*
                let _ = base;
                None
            }

            /// The control numbered `code` ([`Self::code`]).
            #[must_use]
            pub fn from_code(code: u16) -> Option<Self> {
                if let Some(&p) = Self::PLAIN.get(usize::from(code)) {
                    return Some(p);
                }
                let mut c = code.checked_sub(u16::try_from(Self::PLAIN.len()).ok()?)?;
                $(
                    if c < u16::from(INDEXED) {
                        return u8::try_from(c).ok().map(Self::$i);
                    }
                    c -= u16::from(INDEXED);
                )*
                let _ = c;
                None
            }
        }
    };
}

define_effect_params! {
    plain: [
        FormantTalk, FormantSharp, FormantSize,
        ShaperAmount, ShaperLowpassHz,
        CrushRate, CrushBits,
        CompressorThreshold, CompressorRatio, CompressorAttack, CompressorRelease,
        CompressorMakeup, CompressorMix, CompressorKnee,
        ModRate, ModPhase, PhaserExponent, PhaserFeedback,
        TransientAttack, TransientSustain, TransientGain,
        ReverbSeconds, ReverbDamping, ReverbStereo, ReverbHighCut, ReverbPredelay,
        LimiterInput, LimiterRelease,
        FilterHz, FilterGain, FilterLastDamping,
        CascadeHz, CascadeGain,
        ClockedCutoff, ClockedResonance,
        DelayMs, DelayDampingHz, DelayLowCutHz, DelayShelfHz, DelayShelfDb,
        Output, Dry,
    ],
    indexed: [
        BellOctaves, BellHz, BellQ, BellGain,
        FilterDamping,
        CascadeShift, CascadeQ, CascadeLimit, CascadePeak, CascadeMorph, CascadeWet,
        DelayInput, DelayLoop,
    ],
    uncoded: [ModBeats]
}

fn shaper_field(param: EffectParam, s: &mut Shaper) -> Option<&mut f32> {
    match param {
        EffectParam::ShaperAmount => Some(s.curve.amount_mut()),
        EffectParam::ShaperLowpassHz => s.lowpass_hz.as_mut(),
        _ => None,
    }
}

fn compressor_field(param: EffectParam, c: &mut crate::Compressor) -> Option<&mut f32> {
    Some(match param {
        EffectParam::CompressorThreshold => &mut c.threshold_db,
        EffectParam::CompressorRatio => &mut c.ratio,
        EffectParam::CompressorAttack => &mut c.attack_ms,
        EffectParam::CompressorRelease => &mut c.release_ms,
        EffectParam::CompressorMakeup => &mut c.makeup_db,
        EffectParam::CompressorMix => &mut c.mix,
        EffectParam::CompressorKnee => &mut c.knee_db,
        _ => return None,
    })
}

fn rate_field(param: EffectParam, rate: &mut crate::Rate) -> Option<&mut f32> {
    match (param, rate) {
        (EffectParam::ModRate, crate::Rate::Hz(hz)) => Some(hz),
        (EffectParam::ModBeats, crate::Rate::Beats(b)) => Some(b),
        _ => None,
    }
}

impl EffectParam {
    /// This control of `kind`; `None` when `kind` has none.
    pub fn field_mut(self, kind: &mut EffectKind) -> Option<&mut f32> {
        Some(match kind {
            EffectKind::Formant(f) => match self {
                Self::FormantTalk => &mut f.talk,
                Self::FormantSharp => &mut f.sharp,
                Self::FormantSize => &mut f.size,
                _ => return None,
            },
            EffectKind::Shaper(s) => return shaper_field(self, s),
            EffectKind::Compressor(c) => return compressor_field(self, c),
            EffectKind::Strip(st) => {
                return shaper_field(self, &mut st.shaper)
                    .or_else(|| compressor_field(self, &mut st.compressor));
            }
            EffectKind::Crush(c) => match self {
                Self::CrushRate => &mut c.rate,
                Self::CrushBits => &mut c.bits,
                _ => return None,
            },
            EffectKind::Phaser(p) => match self {
                Self::ModRate | Self::ModBeats => return rate_field(self, &mut p.rate),
                Self::ModPhase => &mut p.phase,
                Self::PhaserExponent => &mut p.exponent,
                Self::PhaserFeedback => &mut p.feedback,
                _ => return None,
            },
            EffectKind::Transient(t) => match self {
                Self::TransientAttack => &mut t.attack,
                Self::TransientSustain => &mut t.sustain,
                Self::TransientGain => &mut t.gain_db,
                _ => return None,
            },
            EffectKind::Eq(b) => match self {
                Self::BellHz(n) => &mut b.get_mut(usize::from(n))?.hz,
                Self::BellQ(n) => &mut b.get_mut(usize::from(n))?.q,
                Self::BellGain(n) => &mut b.get_mut(usize::from(n))?.gain_db,
                _ => return None,
            },
            EffectKind::Reverb(r) => match self {
                Self::ReverbSeconds => &mut r.seconds,
                Self::ReverbDamping => &mut r.damping,
                Self::ReverbStereo => &mut r.stereo,
                Self::ReverbHighCut => &mut r.high_cut_hz,
                Self::ReverbPredelay => &mut r.predelay_ms,
                _ => return None,
            },
            EffectKind::Limiter(l) => match self {
                Self::LimiterInput => &mut l.input_db,
                Self::LimiterRelease => &mut l.release_ms,
                _ => return None,
            },
            EffectKind::Filter(f) => match self {
                Self::FilterHz => &mut f.hz,
                Self::FilterDamping(n) => f.damping.get_mut(usize::from(n))?,
                Self::FilterGain => &mut f.gain,
                Self::FilterLastDamping => {
                    f.damping.get_mut(usize::from(f.stages.checked_sub(1)?))?
                }
                _ => return None,
            },
            EffectKind::Delay(d) => match self {
                Self::ModRate | Self::ModBeats => return rate_field(self, &mut d.rate),
                Self::ModPhase => &mut d.phase,
                Self::DelayMs => match &mut d.time {
                    crate::DelayTime::Ms(ms) => ms,
                    crate::DelayTime::Beats(_) => return None,
                },
                Self::DelayInput(n) => d.input.as_flattened_mut().get_mut(usize::from(n))?,
                Self::DelayLoop(n) => d.feedback.as_flattened_mut().get_mut(usize::from(n))?,
                Self::DelayDampingHz => &mut d.damping_hz,
                Self::DelayLowCutHz => &mut d.low_cut_hz,
                Self::DelayShelfHz => &mut d.high_shelf.as_mut()?.hz,
                Self::DelayShelfDb => &mut d.high_shelf.as_mut()?.gain_db,
                _ => return None,
            },
            EffectKind::Cascade(c) => match self {
                Self::CascadeHz => &mut c.hz,
                Self::CascadeShift(n) => c.shifts.get_mut(usize::from(n))?,
                Self::CascadeGain => &mut c.gain,
                Self::CascadeQ(n) => &mut c.stages.get_mut(usize::from(n))?.q,
                Self::CascadeLimit(n) => &mut c.stages.get_mut(usize::from(n))?.limit,
                Self::CascadePeak(n) => &mut c.stages.get_mut(usize::from(n))?.peak,
                Self::CascadeMorph(n) => &mut c.stages.get_mut(usize::from(n))?.morph,
                Self::CascadeWet(n) => &mut c.stages.get_mut(usize::from(n))?.wet,
                _ => return None,
            },
            EffectKind::Clocked(c) => match self {
                Self::ClockedCutoff => &mut c.cutoff,
                Self::ClockedResonance => &mut c.resonance,
                _ => return None,
            },
            _ => return None,
        })
    }

    fn slot_field_mut(self, effect: &mut Effect) -> Option<&mut f32> {
        match self {
            Self::Output => Some(&mut effect.output),
            Self::Dry => Some(&mut effect.dry),
            _ => self.field_mut(&mut effect.kind),
        }
    }

    /// As [`Self::add`], on the slot's levels too.
    pub fn add_to(self, effect: &mut Effect, delta: f32) -> bool {
        match self {
            Self::Output => effect.output += delta,
            Self::Dry => effect.dry += delta,
            _ => return self.add(&mut effect.kind, delta),
        }
        true
    }

    /// Adds `delta` to this control of `kind`; false when `kind` has none.
    pub fn add(self, kind: &mut EffectKind, delta: f32) -> bool {
        if let (Self::BellOctaves(band), EffectKind::Eq(bells)) = (self, &mut *kind) {
            let Some(b) = bells.get_mut(usize::from(band)) else {
                return false;
            };
            b.hz = (b.hz * delta.exp2()).clamp(20.0, 20_000.0);
            return true;
        }
        let Some(at) = self.field_mut(kind) else {
            return false;
        };
        *at += delta;
        true
    }

    /// This control's value on `effect`, the slot's levels included.
    pub fn value(self, effect: &mut Effect) -> Option<f32> {
        self.slot_field_mut(effect).copied()
    }

    /// Sets this control of `effect` to `value`; false when it has none.
    pub fn set(self, effect: &mut Effect, value: f32) -> bool {
        let Some(at) = self.slot_field_mut(effect) else {
            return false;
        };
        *at = value;
        true
    }
}

/// What a script's 0..=1 knob sets, through its format's law.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum KnobTarget {
    Effect(EffectParam),
    LfoRate,
    LfoSteps,
    LfoWidth,
    LfoPhase,
    LfoWeight(u8),
    Slot(SlotKnob),
    Impulse(crate::ImpulseKnob),
    Speed,
}

/// A knob whose law the effect in the slot sets.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SlotKnob {
    Cutoff,
    Resonance,
    Attack,
    Release,
    Threshold,
    Ratio,
    Input,
    Makeup,
    Mix,
    ReverbPredelay,
    ReverbSize,
    ReverbColour,
    ReverbStereo,
    ReverbDamping,
    BandHz(u8),
    BandWidth(u8),
    BandGain(u8),
    BandBell(u8),
    DelayTime,
    DelayFeedback,
    DelayPan,
    DelayDamping,
    DelayLowCut,
    DelayHighCut,
    StageShift(u8),
    StageResonance(u8),
    StageMorph(u8),
    StageWet(u8),
    OutputGain,
    Knob(u8),
}

/// The rack a [`SlotLaw`]'s slot is in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RackAt {
    Group(u32),
    Inserts,
    Sends,
    Main,
    /// Plan bus `n + 1`'s inserts (KSP's bus numbering).
    Bus(u8),
    /// Plan bus 0's own inserts, which KSP's bus numbering does not reach;
    /// the mixer edits them like any other bus's.
    MainBus,
}

/// Knob `knob` on slot `slot` of `at` sets the effect's `field` to `law(x)`.
#[derive(Clone, Debug, PartialEq)]
pub struct SlotLaw {
    pub at: RackAt,
    pub slot: u8,
    pub knob: SlotKnob,
    pub field: EffectParam,
    pub law: crate::Law,
}

/// A slot whose knobs interact and rebuild the effect via a registered [`crate::EffectModel`].
#[derive(Clone, Debug, PartialEq)]
pub struct KnobModel {
    pub id: crate::ModelId,
    pub knobs: Box<[SlotKnob]>,
    pub saved: Box<[f32]>,
}

impl KnobModel {
    /// The most positions a model holds so moving a knob allocates nothing.
    pub const MAX: usize = 24;

    #[inline]
    #[must_use]
    pub fn build(&self, params: &[f32]) -> Option<crate::EffectKind> {
        crate::eval_model(self.id, params)
    }

    #[inline]
    #[must_use]
    pub fn build_effect(&self, params: &[f32], current: &Effect) -> Option<Effect> {
        crate::eval_model_effect(self.id, params, current)
    }
}

/// Filter shape `id` a script may switch a filter slot to.
#[derive(Clone, Debug, PartialEq)]
pub struct SlotShape {
    pub id: i32,
    pub filter: crate::Filter,
    pub laws: std::sync::Arc<[(SlotKnob, EffectParam, crate::Law)]>,
}

/// Filter shapes, switchable slots, and script-loadable effect types for an instrument.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SlotShapes {
    pub shapes: Vec<SlotShape>,
    pub slots: Vec<(RackAt, u8)>,
    pub types: Vec<SlotType>,
    pub subtypes: Vec<(RackAt, u8, i32)>,
    pub saved_types: Vec<(RackAt, u8, i32)>,
    pub held: Vec<(RackAt, u8, u32, i32)>,
    pub fresh: Vec<(i32, u32, i32)>,
    pub fresh_normalize: Option<crate::Normalize>,
}

impl SlotShapes {
    pub const NONE: Self = Self {
        shapes: Vec::new(),
        slots: Vec::new(),
        types: Vec::new(),
        subtypes: Vec::new(),
        saved_types: Vec::new(),
        held: Vec::new(),
        fresh: Vec::new(),
        fresh_normalize: None,
    };

    /// How a script-made convolution ([`crate::Impulse::NONE`]) prepares its first response.
    #[must_use]
    pub fn fresh_impulse(&self) -> crate::Impulse {
        crate::Impulse {
            normalize: self.fresh_normalize,
            ..crate::Impulse::PLAIN
        }
    }
}

/// An effect a script loads into a slot by the format's type `id`.
#[derive(Clone, Debug, PartialEq)]
pub struct SlotType {
    pub id: i32,
    pub subtype: bool,
    pub reads: i32,
    pub kind: i32,
    pub effect: Option<crate::Effect>,
    pub laws: std::sync::Arc<[(SlotKnob, EffectParam, crate::Law)]>,
    pub model: Option<KnobModel>,
}

impl SlotShape {
    /// Switches `filter` to this shape, preserving the last stage's resonance.
    pub fn apply(&self, filter: &mut crate::Filter) {
        let last = |f: &crate::Filter| usize::from(f.stages).checked_sub(1);
        let resonance = last(filter).and_then(|n| filter.damping.get(n).copied());
        let to = &self.filter;
        (filter.pass, filter.stages, filter.ladder) = (to.pass, to.stages, to.ladder);
        (filter.octaves, filter.q_octaves) = (to.octaves, to.q_octaves);
        filter.damping = [2.0; 3];
        if let Some((n, k)) = last(filter).zip(resonance)
            && let Some(d) = filter.damping.get_mut(n)
        {
            *d = k;
        }
    }
}
