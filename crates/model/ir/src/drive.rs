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
    /// As [`Self::Table`], collapsing stereo input to dual-mono before shaping (`$ENGINE_PAR_DS_MONO`).
    MonoTable {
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
            | Self::MonoTable { drive: x, .. }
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
        bool => [mono];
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
    BassInvader,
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

/// Dual-stage distortion routing topology for [`DirtConfig`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DirtRouting {
    AToB,
    BToA,
    Parallel,
}

/// One independent distortion stage (A or B) inside [`DirtConfig`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DirtStage {
    pub mode: u8,
    pub drive: f32,
    pub amount: f32,
    pub bias: f32,
    pub tilt: f32,
    pub safety: bool,
}

/// Dual-stage A/B distortion configuration carried on [`ColorSat`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DirtConfig {
    pub a: DirtStage,
    pub b: DirtStage,
    pub routing: DirtRouting,
    pub blend: f32,
    pub mix: f32,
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

impl ColorSat {
    /// Encodes a dual-stage A/B [`DirtConfig`] cleanly into [`ColorSat`] (`character >= 128`).
    #[must_use]
    pub fn dirt(cfg: DirtConfig) -> Self {
        let r = match cfg.routing {
            DirtRouting::AToB => 0u8,
            DirtRouting::BToA => 1,
            DirtRouting::Parallel => 2,
        };
        let ma = cfg.a.mode.min(2);
        let mb = cfg.b.mode.min(2);
        let sa = u8::from(cfg.a.safety);
        let sb = u8::from(cfg.b.safety);
        Self {
            character: 128 + ((r * 9 + ma * 3 + mb) * 4 + sa * 2 + sb),
            boost: cfg.a.safety || cfg.b.safety,
            drive: cfg.a.drive.clamp(0.0, 1.0),
            boost_db: cfg.a.amount.clamp(0.0, 1.0),
            bass_saver: cfg.a.bias.clamp(0.0, 1.0),
            lpf_hz: cfg.a.tilt.clamp(0.0, 1.0),
            hpf_hz: cfg.b.drive.clamp(0.0, 1.0),
            bass_db: cfg.b.amount.clamp(0.0, 1.0),
            mid_db: cfg.b.bias.clamp(0.0, 1.0),
            mid_hz: cfg.b.tilt.clamp(0.0, 1.0),
            mid_q: cfg.blend.clamp(0.0, 1.0),
            treble_db: 0.0,
            mix: cfg.mix.clamp(0.0, 1.0),
        }
    }

    /// Decodes [`DirtConfig`] when this [`ColorSat`] represents dual-stage distortion.
    #[must_use]
    pub fn as_dirt(&self) -> Option<DirtConfig> {
        let code = self.character.checked_sub(128)?;
        let sb = (code & 1) != 0;
        let sa = ((code >> 1) & 1) != 0;
        let tri = code >> 2;
        let routing = match tri / 9 {
            1 => DirtRouting::BToA,
            2 => DirtRouting::Parallel,
            _ => DirtRouting::AToB,
        };
        let rem = tri % 9;
        Some(DirtConfig {
            a: DirtStage {
                mode: rem / 3,
                drive: self.drive.clamp(0.0, 1.0),
                amount: self.boost_db.clamp(0.0, 1.0),
                bias: self.bass_saver.clamp(0.0, 1.0),
                tilt: self.lpf_hz.clamp(0.0, 1.0),
                safety: sa,
            },
            b: DirtStage {
                mode: rem % 3,
                drive: self.hpf_hz.clamp(0.0, 1.0),
                amount: self.bass_db.clamp(0.0, 1.0),
                bias: self.mid_db.clamp(0.0, 1.0),
                tilt: self.mid_hz.clamp(0.0, 1.0),
                safety: sb,
            },
            routing,
            blend: self.mid_q.clamp(0.0, 1.0),
            mix: self.mix.clamp(0.0, 1.0),
        })
    }
}

/// Channel voicing mode for [`Superfast100`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SuperfastChannel {
    Normal,
    Crunch,
    #[default]
    Overdrive,
}

copy_struct! {
    /// High-gain three-channel tube amplifier in physical units.
    pub struct Superfast100 {
        SuperfastChannel => [channel];
        f32 => [gain, master, bass_db, mid_db, treble_db, presence_db, depth_db, output_db];
        bool => [bright, mono];
    }
}

copy_struct! {
    /// Dual-gyrator high-gain distortion pedal in physical units.
    pub struct Chainsaw {
        f32 => [drive, low, high, level, mix];
        bool => [mono];
    }
}

/// Preamp circuit voicing for [`EpPreamps`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum EpPreampModel {
    #[default]
    Suitcase,
    Mk1,
    Wurli,
    Tube,
}

copy_struct! {
    /// Electric-piano preamp with 3-band EQ and stereo vibrato/tremolo in physical units.
    pub struct EpPreamps {
        EpPreampModel => [model];
        crate::Rate => [trem_rate];
        u8 => [eq_mode, trem_mode, trem_wave];
        f32 => [drive, bass_db, mid_db, treble_db, passive_bass_db, brilliant_db, trem_depth, trem_width, output_db];
        bool => [stereo_pan, mono];
    }
}

copy_struct! {
    /// Vintage asymmetric transistor fuzz pedal in physical units.
    pub struct Fuzz {
        f32 => [gain, tone, bass_db, treble_db, bias, level, mix];
        bool => [mono];
    }
}

copy_struct! {
    /// Dual-stage diode fuzz pedal with passive mid-scoop tone network in physical units.
    pub struct BigFuzz {
        f32 => [sustain, tone, bass_db, treble_db, level, mix];
        bool => [bass_boost, mono];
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
        SecondaryCutoffHz, SecondaryResonance, PrimaryResonance, FilterBandwidth,
        FilterFm, FilterFeedbackType, FilterFeedback,
        EqPassHpHz, EqPassLpHz,
        StereoWidth, StereoPan,
        SurroundX, SurroundY, SurroundDistance, SurroundAzimuth,
        WahPeakHz, SpectralMorphPos, OverdriveDrive,
        OverdriveTone, CrushNoise, CrushNoiseTone, ShaperWarmth, ShaperRolloff,
    ],
    indexed: [
        BellOctaves, BellHz, BellQ, BellGain,
        FilterDamping,
        CascadeShift, CascadeQ, CascadeLimit, CascadePeak, CascadeMorph, CascadeWet,
        DelayInput, DelayLoop, SendLevel,
    ],
    uncoded: [ModBeats, SecondaryCutoffOctaves, EqPassHpOctaves, EqPassLpOctaves]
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
            EffectKind::Sends(levels) => match self {
                Self::SendLevel(n) => levels.get_mut(usize::from(n))?,
                _ => return None,
            },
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
                Self::CrushNoise => &mut c.noise,
                Self::CrushNoiseTone => &mut c.noise_tone,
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
            EffectKind::EqPass {
                bands,
                hp_hz,
                lp_hz,
            } => match self {
                Self::BellHz(n) => &mut bands.get_mut(usize::from(n))?.hz,
                Self::BellQ(n) => &mut bands.get_mut(usize::from(n))?.q,
                Self::BellGain(n) => &mut bands.get_mut(usize::from(n))?.gain_db,
                Self::EqPassHpHz => hp_hz.as_mut()?,
                Self::EqPassLpHz => lp_hz.as_mut()?,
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
                Self::SecondaryCutoffHz => match f.ladder.as_mut()? {
                    crate::Ladder::SimpleLpHp { hp_hz } | crate::Ladder::DualSkf { hp_hz, .. } => {
                        hp_hz
                    }
                    _ => return None,
                },
                Self::SecondaryResonance => match f.ladder.as_mut()? {
                    crate::Ladder::DualSkf { hp_res, .. } => hp_res,
                    _ => return None,
                },
                Self::PrimaryResonance => match f.ladder.as_mut() {
                    Some(crate::Ladder::DualSkf { lp_res, .. }) => lp_res,
                    _ => f.damping.get_mut(usize::from(f.stages.checked_sub(1)?))?,
                },
                Self::FilterBandwidth => match f.ladder.as_mut() {
                    Some(crate::Ladder::SvDual { bandwidth, .. }) => bandwidth,
                    None => f.damping.get_mut(usize::from(f.stages.checked_sub(1)?))?,
                    _ => return None,
                },
                Self::FilterFm => match f.ladder.as_mut()? {
                    crate::Ladder::Monark { fm, .. } => fm,
                    crate::Ladder::DualSkf { drive, .. } => drive,
                    _ => return None,
                },
                Self::FilterFeedbackType => match f.ladder.as_mut()? {
                    crate::Ladder::Monark { feedback_type, .. } => feedback_type,
                    _ => return None,
                },
                Self::FilterFeedback => match f.ladder.as_mut()? {
                    crate::Ladder::Monark { feedback, .. } => feedback,
                    _ => return None,
                },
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
            EffectKind::CombBank(cb) => match self {
                Self::ModRate | Self::ModBeats => return rate_field(self, &mut cb.rate),
                _ => return None,
            },
            EffectKind::Stereo { width, pan } => match self {
                Self::StereoWidth => width,
                Self::StereoPan => pan,
                _ => return None,
            },
            EffectKind::SurroundPanner(sp) => match self {
                Self::SurroundX => &mut sp.offset_x,
                Self::SurroundY => &mut sp.offset_y,
                Self::SurroundDistance => &mut sp.distance,
                Self::SurroundAzimuth => &mut sp.azimuth,
                _ => return None,
            },
            EffectKind::Wah(w) => match self {
                Self::WahPeakHz => &mut w.peak_hz,
                _ => return None,
            },
            EffectKind::SpectralMorph(sm) => match self {
                Self::SpectralMorphPos => &mut sm.morph,
                _ => return None,
            },
            EffectKind::Overdrive(o) => match self {
                Self::OverdriveDrive => &mut o.drive,
                Self::OverdriveTone => &mut o.smooth_hz[2],
                _ => return None,
            },
            _ => return None,
        })
    }

    pub fn slot_field_mut(self, effect: &mut Effect) -> Option<&mut f32> {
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
        match (self, &mut *kind) {
            (Self::BellOctaves(band), EffectKind::Eq(bells))
            | (Self::BellOctaves(band), EffectKind::EqPass { bands: bells, .. }) => {
                let Some(b) = bells.get_mut(usize::from(band)) else {
                    return false;
                };
                b.hz = (b.hz * delta.exp2()).clamp(20.0, 20_000.0);
                return true;
            }
            (
                Self::SecondaryCutoffOctaves,
                EffectKind::Filter(crate::Filter {
                    ladder:
                        Some(
                            crate::Ladder::SimpleLpHp { hp_hz }
                            | crate::Ladder::DualSkf { hp_hz, .. },
                        ),
                    ..
                }),
            ) => {
                *hp_hz = (*hp_hz * delta.exp2()).clamp(10.0, 20_000.0);
                return true;
            }
            (
                Self::EqPassHpOctaves,
                EffectKind::EqPass {
                    hp_hz: Some(hz), ..
                },
            )
            | (
                Self::EqPassLpOctaves,
                EffectKind::EqPass {
                    lp_hz: Some(hz), ..
                },
            ) => {
                *hz = (*hz * delta.exp2()).clamp(20.0, 20_000.0);
                return true;
            }
            (Self::OverdriveTone, EffectKind::Overdrive(o)) => {
                o.smooth_hz[2] = (o.smooth_hz[2] * delta.exp2()).clamp(200.0, 20_000.0);
                return true;
            }
            (Self::ShaperRolloff, EffectKind::Shaper(s)) => {
                let mut moving = [None; 3];
                let mut changed = false;
                for (dst, (stage, mut sec)) in moving
                    .iter_mut()
                    .zip(s.sections.iter().skip(s.sections.fixed.len()))
                {
                    if stage == crate::Stage::Post {
                        sec.hz = (sec.hz * delta.exp2()).clamp(1_000.0, 22_000.0);
                        changed = true;
                    }
                    *dst = Some((stage, sec));
                }
                if changed {
                    s.sections = crate::Sections::new(s.sections.fixed, moving);
                    return true;
                }
                if let Some(lp) = &mut s.lowpass_hz {
                    *lp = (*lp * delta.exp2()).clamp(500.0, 22_000.0);
                    return true;
                }
                return false;
            }
            (Self::ShaperWarmth, EffectKind::Shaper(s)) => {
                let mut moving = [None; 3];
                let mut changed = false;
                for (dst, (stage, mut sec)) in moving
                    .iter_mut()
                    .zip(s.sections.iter().skip(s.sections.fixed.len()))
                {
                    if stage == crate::Stage::Out && sec.hz <= 100.0 {
                        let gain = 10f32.powf((3.0 * delta) / 20.0);
                        sec.num[0] = (1.0 + (sec.num[0] - 1.0).max(0.1) * gain).clamp(1.0, 80.0);
                        changed = true;
                    }
                    *dst = Some((stage, sec));
                }
                if changed {
                    s.sections = crate::Sections::new(s.sections.fixed, moving);
                    return true;
                }
                return false;
            }
            (Self::CrushNoise, EffectKind::Crush(c)) => {
                c.noise = (c.noise + delta).clamp(0.0, 1.0);
                return true;
            }
            (Self::CrushNoiseTone, EffectKind::Crush(c)) => {
                c.noise_tone = (c.noise_tone + delta).clamp(0.05, 1.0);
                return true;
            }
            _ => {}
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
        (filter.pass, filter.stages, filter.ladder, filter.band_2v1) =
            (to.pass, to.stages, to.ladder, to.band_2v1);
        (filter.octaves, filter.q_octaves) = (to.octaves, to.q_octaves);
        filter.damping = [2.0; 3];
        if let Some((n, k)) = last(filter).zip(resonance)
            && let Some(d) = filter.damping.get_mut(n)
        {
            *d = k;
        }
    }
}

impl Shaper {
    /// Builds a basic curve waveshaper with optional post-LP/HP filters.
    #[must_use]
    pub fn simple(curve: DriveCurve, lowpass_hz: Option<f32>, highpass_hz: Option<f32>) -> Self {
        Self {
            pre_lowpass_hz: None,
            curve,
            lowpass_hz,
            highpass_hz,
            sections: crate::Sections::NONE,
        }
    }
}

impl Clipper {
    /// Builds a diode clipper stage in physical units.
    #[must_use]
    pub fn diode(
        drive: f32,
        limit: f32,
        tone_hz: f32,
        coupling_hz: f32,
        saturation: f32,
        slope: f32,
        asymmetry: f32,
    ) -> Self {
        Self {
            drive,
            limit,
            tone_hz,
            coupling_hz,
            saturation,
            slope,
            asymmetry,
            dc_hz: 15.0,
            mono: false,
        }
    }
}

impl Crush {
    /// Builds a 2x-oversampled vintage converter / decimation / quantizer stage.
    #[must_use]
    #[allow(clippy::too_many_arguments)]
    pub fn converter(
        clock_hz: f32,
        bits: f32,
        jitter: f32,
        dither: f32,
        pre_hz: f32,
        post_hz: f32,
        mu: f32,
        midrise: bool,
        drive: f32,
        mix: f32,
    ) -> Self {
        let m = mix.clamp(0.0, 1.0);
        let b = bits.clamp(1.0, 24.0);
        let step = if b >= 23.5 {
            0.0
        } else {
            2.0_f32.powf(1.0 - b)
        };
        let d_in = 1.0 + drive.clamp(0.0, 1.0) * 6.0;
        Self {
            rate: (clock_hz / 48_000.0).clamp(0.001, 1.0),
            bits: b,
            noise: dither.clamp(0.0, 1.0),
            noise_tone: 0.5,
            converter: Some(Converter {
                clock_hz: clock_hz.clamp(100.0, 48_000.0),
                jitter: jitter.clamp(0.0, 1.0),
                pre_hz: pre_hz.clamp(200.0, 22_000.0),
                post_hz: post_hz.clamp(200.0, 22_000.0),
                highpass_hz: 10.0,
                step,
                mu: mu.clamp(0.0, 255.0),
                midrise,
                dither: dither.clamp(0.0, 1.0) * step,
                drive_in: d_in,
                drive_out: 1.0 / d_in.sqrt(),
                soft: if drive > 0.01 { 0.5 } else { 0.0 },
                trim: 1.0,
                wet: m,
                dry: 1.0 - m,
            }),
        }
    }
}

impl RingMod {
    /// Builds a ring modulator or quadrature single-sideband frequency shifter.
    #[must_use]
    #[allow(clippy::too_many_arguments)]
    pub fn carrier(
        hz: f32,
        spread: f32,
        quadrature: f32,
        drive: f32,
        highpass_hz: f32,
        wet: f32,
        dry: f32,
        source: RingSource,
    ) -> Self {
        Self {
            hz,
            spread,
            bias: 0.0,
            quadrature,
            drive,
            highpass_hz,
            feedback: 0.0,
            wet,
            dry,
            gate: false,
            source,
        }
    }
}

impl AmpStack {
    /// Builds a guitar amplifier head with 3-band tone stack.
    #[must_use]
    pub fn head(
        voicing: AmpVoicing,
        preamp_gain: f32,
        drive: f32,
        master: f32,
        bass_db: f32,
        mid_db: f32,
        treble_db: f32,
    ) -> Self {
        Self {
            voicing,
            preamp_gain: preamp_gain.clamp(0.0, 1.0),
            alt_preamp_gain: 0.5,
            drive: drive.clamp(0.0, 1.0),
            master: master.clamp(0.0, 2.0),
            bass_db,
            mid_db,
            mid_hz: 650.0,
            treble_db,
            presence_db: 0.0,
            resonance_db: 0.0,
            tone_cut_hz: 8000.0,
            tremolo_hz: 0.0,
            tremolo_depth: 0.0,
            geq_gain_db: 0.0,
            high_gain: preamp_gain > 0.5,
            bright: false,
            low_boost: false,
            high_boost: false,
            geq_enabled: false,
            mono: false,
            geq_db: [0.0; 9],
        }
    }
}

impl ColorSat {
    /// Builds a high-frequency harmonic exciter with bass preservation.
    #[must_use]
    pub fn exciter(character: u8, drive: f32, amount: f32, mix: f32) -> Self {
        Self {
            character: character.min(9),
            boost: amount > 0.5,
            drive: drive.clamp(0.0, 1.0),
            boost_db: 6.0,
            bass_saver: 1.0,
            lpf_hz: 18_000.0,
            hpf_hz: 2400.0,
            bass_db: 0.0,
            mid_db: 0.0,
            mid_hz: 1000.0,
            mid_q: 1.0,
            treble_db: amount.clamp(0.0, 1.0) * 6.0,
            mix: mix.clamp(0.0, 1.0),
        }
    }
}
