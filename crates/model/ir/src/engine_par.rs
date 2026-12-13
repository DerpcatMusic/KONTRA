//! What a script's engine-parameter names drive: a neutral engine target,
//! the law from the script's 0..=1_000_000 value to it, and the text the
//! script reads back. A format translator supplies the table by name; the
//! engine sees only the targets.

use crate::{KnobTarget, Law, Readout};

/// What an engine parameter changes. Values arrive in 0..=1_000_000.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EnginePar {
    Attack,
    Hold,
    Decay,
    Sustain,
    Release,
    AttackCurve,
    /// A route's intensity knob: depth = x², the route keeps its sign.
    RouteIntensity,
    /// A route's signed depth, bipolar around 500_000: depth = (2x − 1)³.
    RouteDepth,
    /// A modulator's bypass.
    ModBypass,
    /// An LFO's fade-in time.
    LfoFade,
    /// An insert's or send effect's bypass, output level and dry level.
    EffectBypass,
    EffectOutput,
    EffectDry,
    /// A send-levels slot's level to send slot n.
    SendLevel(u8),
    Reverb(crate::ReverbPar),
    /// The reverb's network: n is entry n of the script plan's networks.
    ReverbNetwork,
    GainerGain,
    StereoWidth,
    StereoPan,
    /// The shape a filter slot switches to ([`crate::SlotShape::id`]).
    EffectSubtype,
    /// The effect type identifier a slot holds (switched asynchronously when not in place).
    SlotKind,
    Volume,
    Pan,
    Tune,
    /// Read only: the group plays on release.
    ReleaseTrigger,
    /// The bus a group plays into: bus n is `bus_offset + n` (plan bus n + 1),
    /// −1 the main bus. On a bus, its own output.
    OutputChannel,
    /// Entry n of the script plan's knobs: a 0..=1 knob through its law.
    Knob(u16),
    /// Read only, by zone id: what a zone was saved with.
    Zone(ZonePar),
    /// Whether an LFO restarts with each voice (1) or runs free (0).
    LfoRetrigger,
    /// An LFO's rate unit: the value indexes the script's unit table (free
    /// Hz, or a note value whose count the rate knob then moves).
    LfoUnit,
    /// A wavetable value, 0..=1 linear in the raw 0..=1e6.
    Wavetable(crate::TableValue),
    /// The kind of wavetable form n (0 or 1): the value indexes the
    /// script's form table.
    WarpMode(u8),
    /// Whether a wavetable's partials stretch ([`crate::Inharmonic::on`]):
    /// 0 off, any other value on.
    InharmonicOn,
    /// A wavetable's mod oscillator kind: the value indexes the script's
    /// kind table.
    ModOscKind,
    /// A wavetable's mod oscillator waveform index (`0..=8`).
    TableModWave,
    /// What its tune reads in ([`crate::TuneUnit`]).
    ModOscUnit,
    /// A wavetable's oversampling/resampling quality index ([`crate::Quality`]).
    TableQuality,
    /// An opaque slot-local parameter not backed by a DSP processor, keyed by
    /// [`held_key`]: the slot stores and reads back the raw value without
    /// altering audio.
    Opaque(u32),
    /// A group control keyed by [`held_key`], read from
    /// [`crate::Group::held`] at its index (0 where none is held: a set
    /// there is dropped); `set` says what a set keeps.
    GroupHeld {
        key: u32,
        set: HeldSet,
    },
    /// AHDSR AHD-only one-shot switch (`0` off, nonzero on).
    EnvAhd,
    /// Envelope stage time sync units (`0` ms, `5..=21` note values).
    AttackUnit,
    HoldUnit,
    DecayUnit,
    ReleaseUnit,
    Decay1Unit,
    Decay2Unit,
    /// DBD (Decay-Break-Decay) envelope controls.
    Decay1,
    BreakLevel,
    Decay2,
    DbdEasy,
    /// Flexible breakpoint envelope controls.
    FlexNumStages,
    FlexOneshot,
    FlexLoop,
    FlexLoopStart,
    FlexLoopEnd,
    FlexStageTime,
    FlexStageLevel,
    FlexStageSlope,
    /// Step modulator controls.
    StepSeqNumSteps,
    StepSeqOneshot,
    StepSeqStepValue,
    /// Glide portamento modulator controls.
    GlideCoef,
    GlideCoefUnit,
    /// LFO fade-in / delay sync unit (`0` ms, `5..=21` note values).
    LfoDelayUnit,
    /// Multi-LFO waveform mix normalization switch (`0` off, nonzero on).
    LfoNormalize,
    /// Read-only internal modulator type (`0` none, `1` LFO, `2` Env, `3` StepMod, `4` EnvF, `5` Glide).
    IntModType,
    /// Internal modulator subtype (`Env`: `0` AHDSR / `1` Flex / `2` DBD; `LFO`: `0..=5`; `Glide`: `-1`).
    IntModSubtype,
    /// Audio-rate envelope follower attack time (`5..=2500` ms).
    FollowerAttack,
    /// Audio-rate envelope follower release time (`40..=2500` ms).
    FollowerRelease,
    /// Audio-rate envelope follower input gain boost (`0..=24` dB).
    FollowerGainBoost,
    /// Audio-rate envelope follower adaption threshold (`-54..=-6` dB / adaption time).
    FollowerAdaption,
    /// Group pitch key tracking switch (`0` off, nonzero on).
    KeyTracking,
    /// Live sampler source-mode / Time / Beat / Tone / Vintage DSP parameter.
    Source(SourcePar),
    /// Live group start criteria rule parameter (`slot` 0..4).
    StartCriteria(StartCriteriaPar),
    /// Live group voice-group assignment (`-1` none, `0..` index).
    VoiceGroup,
    /// Live group pre/post-amp insert FX split index (`0..=8`).
    PostFxSlot,
    /// Live per-group (or script-slot when `group < 0`) MIDI channel filter (`-1` omni, `0..64`).
    MidiChannel,
    /// Instrument/bus aux send level (`0..4`).
    AuxLevel(u8),
    /// Group Time/Beat Machine speed tempo-sync unit (`0` free, `5..=21` note values).
    SpeedUnit,
    /// Group velocity-to-volume dynamics depth (`0..=1_000_000`).
    GroupDynamics,
}

/// Live sampler source-mode parameter addressed by [`EnginePar::Source`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SourcePar {
    Mode,
    HqiMode,
    TmLegato,
    TmProKeepFormants,
    Smooth,
    Formant,
    GrainLength,
    EnvelopeOrder,
    FormantShift,
    SliceAttack,
    SliceRelease,
    S1200FilterMode,
    TransientSize,
}

/// Live group start-criteria parameter addressed by [`EnginePar::StartCriteria`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StartCriteriaPar {
    Mode,
    NextCrit,
    KeyMin,
    KeyMax,
    Controller,
    CcMin,
    CcMax,
    CycleClass,
    ZoneIdx,
    SliceIdx,
    SeqOnly,
}

/// What a set keeps of a held group control ([`EnginePar::GroupHeld`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HeldSet {
    /// Read only: the set is dropped.
    Drop,
    /// The value as set.
    Keep,
    /// 0 for 0, else 1.
    Switch,
    /// The value clamped to `lo..=hi`.
    Clamp(i32, i32),
    /// Kept as an unclamped 0..=1 `f32` and read back through [`unit_read`].
    Unit,
}

impl HeldSet {
    /// The value a set of `value` keeps; `None` drops it.
    #[must_use]
    pub fn apply(self, value: i32) -> Option<i32> {
        match self {
            Self::Drop => None,
            Self::Keep => Some(value),
            Self::Switch => Some(i32::from(value != 0)),
            Self::Clamp(lo, hi) => Some(value.clamp(lo, hi)),
            Self::Unit => Some(unit_read(value as f32 * 1e-6)),
        }
    }
}

/// What a script reads of a 0..=1 `f32` control: `v·1e6 + 0.5` toward
/// zero, and `i32::MIN` past the `i32` range (the reference 8.13's
/// conversion: a set of −5 reads −4, of 2³¹ − 1 reads −2³¹; measured
/// 2026-11-25).
#[must_use]
pub fn unit_read(v: f32) -> i32 {
    let p = v * 1e6 + 0.5;
    if p > -2_147_483_648.0 && p < 2_147_483_648.0 {
        p as i32
    } else {
        i32::MIN
    }
}

/// Whether an [`EnginePar`] actively drives audio/engine state or is only
/// stored and displayed back to scripts.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ParRole {
    /// Drives DSP, voice, modulation, zone, or routing state.
    Active,
    /// Stored and shown back to scripts, but no audio processor plays it.
    HeldOnly,
}

impl EnginePar {
    /// Compatibility constructor for [`Self::Opaque`].
    #[doc(hidden)]
    #[allow(non_snake_case)]
    #[must_use]
    pub const fn Held(key: u32) -> Self {
        Self::Opaque(key)
    }

    /// Exhaustive classification of whether this parameter drives the engine
    /// ([`ParRole::Active`]) or is only held for readback ([`ParRole::HeldOnly`]).
    #[must_use]
    pub const fn role(self) -> ParRole {
        match self {
            Self::Opaque(_) | Self::GroupHeld { .. } => ParRole::HeldOnly,
            Self::Attack
            | Self::Hold
            | Self::Decay
            | Self::Sustain
            | Self::Release
            | Self::AttackCurve
            | Self::RouteIntensity
            | Self::RouteDepth
            | Self::ModBypass
            | Self::LfoFade
            | Self::EffectBypass
            | Self::EffectOutput
            | Self::EffectDry
            | Self::SendLevel(_)
            | Self::Reverb(_)
            | Self::ReverbNetwork
            | Self::GainerGain
            | Self::StereoWidth
            | Self::StereoPan
            | Self::EffectSubtype
            | Self::SlotKind
            | Self::Volume
            | Self::Pan
            | Self::Tune
            | Self::ReleaseTrigger
            | Self::OutputChannel
            | Self::Knob(_)
            | Self::Zone(_)
            | Self::LfoRetrigger
            | Self::LfoUnit
            | Self::Wavetable(_)
            | Self::WarpMode(_)
            | Self::InharmonicOn
            | Self::ModOscKind
            | Self::TableModWave
            | Self::ModOscUnit
            | Self::TableQuality
            | Self::EnvAhd
            | Self::AttackUnit
            | Self::HoldUnit
            | Self::DecayUnit
            | Self::ReleaseUnit
            | Self::Decay1Unit
            | Self::Decay2Unit
            | Self::Decay1
            | Self::BreakLevel
            | Self::Decay2
            | Self::DbdEasy
            | Self::FlexNumStages
            | Self::FlexOneshot
            | Self::FlexLoop
            | Self::FlexLoopStart
            | Self::FlexLoopEnd
            | Self::FlexStageTime
            | Self::FlexStageLevel
            | Self::FlexStageSlope
            | Self::StepSeqNumSteps
            | Self::StepSeqOneshot
            | Self::StepSeqStepValue
            | Self::GlideCoef
            | Self::GlideCoefUnit
            | Self::LfoDelayUnit
            | Self::LfoNormalize
            | Self::IntModType
            | Self::IntModSubtype
            | Self::FollowerAttack
            | Self::FollowerRelease
            | Self::FollowerGainBoost
            | Self::FollowerAdaption
            | Self::KeyTracking
            | Self::Source(_)
            | Self::StartCriteria(_)
            | Self::VoiceGroup
            | Self::PostFxSlot
            | Self::MidiChannel
            | Self::AuxLevel(_)
            | Self::SpeedUnit
            | Self::GroupDynamics => ParRole::Active,
        }
    }

    /// Stage sync-unit index `0..4` (`Attack/Decay1` -> 0, `Hold` -> 1,
    /// `Decay/Decay2` -> 2, `Release` -> 3).
    #[must_use]
    pub const fn env_unit_index(self) -> Option<usize> {
        Some(match self {
            Self::AttackUnit | Self::Decay1Unit => 0,
            Self::HoldUnit => 1,
            Self::DecayUnit | Self::Decay2Unit => 2,
            Self::ReleaseUnit => 3,
            _ => return None,
        })
    }
}

/// What a script reads of a zone (`get_zone_par`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ZonePar {
    LowKey,
    HighKey,
    LowVelocity,
    HighVelocity,
    RootKey,
    /// Its group's index.
    Group,
    /// Frames of the sample it plays, and how far a start offset may move.
    SampleStart,
    SampleEnd,
    StartRange,
    SampleRate,
    /// Whether it is selected in an editor (KONTRA has none: never).
    Selected,
    Volume,
    Pan,
    Tune,
    /// Fade lengths in keys / velocity steps at each edge of the range.
    FadeLowKey,
    FadeHighKey,
    FadeLowVelocity,
    FadeHighVelocity,
    /// The sample's tempo times 1000.
    Bpm,
}

/// What one script parameter name drives.
#[derive(Clone, Debug, PartialEq)]
pub enum Drives {
    /// An engine parameter with its own law.
    Engine(EnginePar),
    /// A control the knob's `law` moves (value ÷ 1e6 is the knob x).
    Knob(KnobTarget, Law),
}

impl Drives {
    /// Whether this binding actively drives audio/engine state or is held only.
    #[must_use]
    pub const fn role(&self) -> ParRole {
        match self {
            Self::Engine(par) => par.role(),
            Self::Knob(_, _) => ParRole::Active,
        }
    }
}

/// A script parameter: its name, what it drives and the text it shows.
#[derive(Clone, Debug, PartialEq)]
pub struct ScriptPar {
    pub name: &'static str,
    pub drives: Drives,
    pub readout: Option<Readout>,
}

/// The key a held control is known by in every script of an instrument:
/// FNV-1a of its name without case.
#[must_use]
pub const fn held_key(name: &str) -> u32 {
    let (mut h, mut rest) = (0x811c_9dc5_u32, name.as_bytes());
    while let [b, tail @ ..] = rest {
        h = (h ^ b.to_ascii_uppercase() as u32).wrapping_mul(0x0100_0193);
        rest = tail;
    }
    h
}
