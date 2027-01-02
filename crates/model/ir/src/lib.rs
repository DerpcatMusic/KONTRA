//! The instrument model: what a format reads from a vendor's files and what
//! engine prepare builds a plan from (06-FORMATS.md). Data only, load time
//! only. Everything a translator could not carry over is a [`Diagnostic`].

use std::ops::RangeInclusive;
use std::path::PathBuf;
use std::sync::Arc;

mod address;
mod bus;
mod drive;
mod effects;
mod engine_par;
mod generator;
mod graph;
mod link;
mod model;
mod mods;
mod output;
mod readout;
mod reverb;
mod validate;
mod wavetable;
pub use address::{EnvStage, LfoParam, ModRoute, ParamAddr, RouteLaw, Scope, SourceParam};
pub use bus::{Bus, BusSend};
pub use drive::{
    AmpStack, AmpVoicing, BigFuzz, Cabinet, Chainsaw, Clipper, ColorSat, Converter, Crush,
    DirtConfig, DirtRouting, DirtStage, DriveCurve, EffectParam, EpPreampModel, EpPreamps, Fuzz,
    KnobModel, KnobTarget, Overdrive, RackAt, RingMod, RingSource, Shaper, SlotKnob, SlotLaw,
    SlotShape, SlotShapes, SlotType, Superfast100, SuperfastChannel,
};
pub use effects::{
    AutoWah, AutoWahMode, COMB_LOWEST_HZ, Cascade, CascadeStage, Clocked, ClockedShape, Comb,
    CombBank, CombMode, CompLinkMode, Compressor, Delay, DelayTime, DelightType, Detector,
    DualDelay, ENSEMBLE_VOICES, Ensemble, EnsembleVoices, Formant, Gate, IDENTITY, ImpulseCuts,
    ImpulseKnob, Limiter, Matrix, MultibandBand, MultibandComp, Notches, Phaser, Polarity,
    ReplikaExt, Reverb, ReverbDelight, ScanShape, Scanner, Shifter, SpectralMorph, StereoDetune,
    Strip, SurroundPanner, Transient, Tremolo, TremoloShape, VowelSet, Wah, WowFlutterExt,
};
pub use engine_par::{
    Drives, EnginePar, HeldSet, ParRole, ScriptPar, SourcePar, StartCriteriaPar, ZonePar, held_key,
    unit_read,
};
pub use generator::Generator;
pub use graph::{AudioGraph, ChannelLayout, EffectId, GraphEdge, GraphNode, GraphNodeKind, NodeId};
pub use kontra_law::{FormulaId, Section, Sections, Stage, common};
pub use link::{CcLink, KnobMod, Linked};
pub use model::{
    EffectModel, ModelId, eval_model, eval_model_effect, model, register_model, register_test_model,
};
pub use mods::{
    Attractor, Blend, EnvelopeFollower, Exp2, Factor, GainCurve, GainCurve as Curve,
    MAX_MSEG_KNOTS, MsegCurve, MsegKnot, MsegMode, MsegPresetEntry, MsegPresetKind, NoteExpr,
    Source, Term, TimeScale, Transfer, Wave,
};
pub use output::{Balance, Output, OutputControllers};
pub use readout::{Form, Readout};
pub use reverb::{
    CombNetwork, HadamardNetwork, Law, NETWORK_LINES, Network, Raum, RaumMode, ReverbControls,
    ReverbNetwork, ReverbPar,
};
pub use validate::validate;
pub use wavetable::{
    FormShaper, Inharmonic, ModOsc, ModOscKind, Quality, Side, TableValue, TuneUnit, Warp,
    WarpShape, Wavetable,
};
// Tempo-synced slicing and rotary units, kept apart from the list above.
pub use effects::{BeatMasher, BeatSlicer, Gater, ReverseGrain, Rotary, TransposeStretch};

#[derive(Clone, Debug, PartialEq)]
pub struct Instrument {
    pub name: String,
    /// Source file, when this instrument was loaded from a path.
    pub source_path: Option<std::path::PathBuf>,
    /// Library root discovered when loading, when known.
    pub library_path: Option<std::path::PathBuf>,
    /// Preferred resource container (e.g. `.nkr` or loose `Resources/` path)
    /// declared by the preset (`FNTableImpl` `0x4b` or `FileNameListPreK51` `0x3d`).
    pub preferred_container: Option<String>,
    pub samples: Vec<Sample>,
    pub groups: Vec<Group>,
    /// Output buses; group `bus` indexes here. Empty means one main bus.
    pub buses: Vec<Bus>,
    pub scripts: Vec<Script>,
    /// Voices the instrument may sound at once.
    pub voices: u16,
    /// Which voice makes room at [`Self::voices`], released ones first when
    /// [`Self::steal_released_first`], fading over [`Self::steal_fade_ms`].
    pub steal: Steal,
    pub steal_released_first: bool,
    pub steal_fade_ms: f32,
    /// The key switch the instrument saved as held at load, before any key
    /// is played; `None` falls back to the lowest switch range.
    pub default_keyswitch: Option<u8>,
    /// Shared voice limits; [`Group::voice_group`] indexes here.
    pub voice_groups: Vec<VoiceGroup>,
    /// Effects on everything the instrument plays, by slot.
    pub inserts: Vec<Option<Effect>>,
    /// Parallel effects fed by [`EffectKind::Sends`], by send slot; their
    /// output joins the inserts' before [`Self::main`].
    pub sends: Vec<Option<Effect>>,
    /// Effects after the inserts and sends, by slot.
    pub main: Vec<Option<Effect>>,
    /// The fader and pan after every effect.
    pub output: Output,
    /// How the pitch routes' semitones become a playback ratio.
    pub route_pitch: Exp2,
    /// Whether a voice stolen at [`Self::voices`] takes its note's other
    /// voices in the same group with it: a group's zones sound as one voice.
    pub steal_whole_groups: bool,
    /// Its scripts' saved values are a preset recalled onto this
    /// instrument after it loaded with its own: a script that keeps its
    /// state across a recall sees them
    /// land again after its first persistence-changed callback, and that
    /// callback runs once more, as it would on a running instrument.
    pub recalled: bool,
    /// Responses [`EffectKind::Convolution`] slots play.
    pub impulses: Vec<Impulse>,
    /// Responses a script may load into a convolution slot by name
    /// (lowercase, without its extension), by index into [`Self::samples`].
    pub responses: Vec<(String, usize)>,
    /// How [`KnobTarget::Slot`] knobs move the effects they address.
    pub slot_laws: Vec<SlotLaw>,
    /// Slots whose knobs [`KnobModel`]s rebuild together.
    pub slot_models: Vec<(RackAt, u8, KnobModel)>,
    /// The filter shapes a script may switch slots to.
    pub slot_shapes: SlotShapes,
    /// Routes that move a (Lua) script's knobs by name.
    pub knob_mods: Vec<KnobMod>,
    /// What [`KnobMod::source`] reads: blends and the free oscillators they
    /// read.
    pub knob_blends: Vec<Blend>,
    pub knob_lfos: Vec<Lfo>,
    /// Optional dynamic multi-channel audio routing DAG (IR vNext Phase 3).
    /// When `None`, the engine runs the standard bus/insert/send/main racks.
    pub graph: Option<AudioGraph>,
    /// Continuous hi-hat pedal curve, transmute, and chick/splash parameters.
    pub hat_control: Option<HatControl>,
    /// Initial MIDI CC `(controller, value)` pairs declared by the format
    /// (e.g. SFZ `<control> set_ccN` / `set_hdccN`), applied before playback.
    pub initial_ccs: Vec<(u8, u8)>,
    pub diagnostics: Vec<Diagnostic>,
}

/// Hi-hat pedal response curve and clamping parameters.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct HatCurve {
    pub lo: u8,
    pub hi: u8,
    pub lim: u8,
    pub gamma: f32,
    pub high_is_closed: bool,
}

impl Default for HatCurve {
    fn default() -> Self {
        Self {
            lo: 0,
            hi: 127,
            lim: 127,
            gamma: 1.0,
            high_is_closed: true,
        }
    }
}

/// Hi-hat pedal synthesis and ringing-voice transmute crossfade parameters.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct HatControl {
    pub cc: u8,
    pub curve: HatCurve,
    pub transmute_enabled: bool,
    pub transmute_crossfade_ms: f32,
    pub transmute_loss_db: f32,
    pub transmute_match_phase: bool,
    pub chick_enabled: bool,
    pub chick_key: u8,
    pub closed_threshold: u8,
    pub splash_enabled: bool,
    pub splash_key: u8,
    pub splash_sensitivity: f32,
    pub held_grab_threshold: u8,
}

impl Default for HatControl {
    fn default() -> Self {
        Self {
            cc: 4,
            curve: HatCurve::default(),
            transmute_enabled: false,
            transmute_crossfade_ms: 35.0,
            transmute_loss_db: 3.0,
            transmute_match_phase: true,
            chick_enabled: false,
            chick_key: 44,
            closed_threshold: 105,
            splash_enabled: false,
            splash_key: 46,
            splash_sensitivity: 0.65,
            held_grab_threshold: 64,
        }
    }
}

impl Instrument {
    /// Nothing yet.
    pub const DEFAULT: Self = Self {
        name: String::new(),
        source_path: None,
        library_path: None,
        preferred_container: None,
        samples: Vec::new(),
        groups: Vec::new(),
        buses: Vec::new(),
        scripts: Vec::new(),
        voices: 64,
        steal: Steal::Oldest,
        steal_released_first: true,
        steal_fade_ms: 10.0,
        default_keyswitch: None,
        voice_groups: Vec::new(),
        inserts: Vec::new(),
        sends: Vec::new(),
        main: Vec::new(),
        output: Output::UNITY,
        route_pitch: Exp2::Exact,
        steal_whole_groups: false,
        recalled: false,
        impulses: Vec::new(),
        responses: Vec::new(),
        slot_laws: Vec::new(),
        slot_models: Vec::new(),
        slot_shapes: SlotShapes::NONE,
        knob_mods: Vec::new(),
        knob_blends: Vec::new(),
        knob_lfos: Vec::new(),
        graph: None,
        hat_control: None,
        initial_ccs: Vec::new(),
        diagnostics: Vec::new(),
    };
}

/// An impulse response: a sample and how to prepare it, in this order.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Impulse {
    /// Index into [`Instrument::samples`].
    pub sample: usize,
    pub reverse: bool,
    pub normalize: Option<Normalize>,
    /// Silence before the response, truncated to whole frames.
    pub predelay_ms: f32,
    pub cuts: Option<ImpulseCuts>,
    /// Eight knots `[time fraction, dB]`, interpolated in amplitude.
    pub envelope: Option<[[f32; 2]; 8]>,
    /// The new left and right channels as `[from left, from right]`, after
    /// the envelope and before normalizing.
    pub mix: Option<[[f32; 2]; 2]>,
    /// The early and late parts' lengths over their own (1 unchanged),
    /// stretched without changing pitch; they part where [`ImpulseCuts`]'s
    /// crossover does, else where the decay turns diffuse.
    pub size: [f32; 2],
    /// The share of the response kept (1 the whole of it, untouched): below
    /// 1 its first `max(2, length·frames)` frames, faded to silence by the
    /// raised cosine `(1 + cos(π·i/(n + 1)))/2`, before [`Self::mix`].
    pub length: f32,
    /// That window over the whole response too, at `length` 1. One window
    /// either way, chosen from the length the response is prepared at now.
    pub window_whole: bool,
    /// Sample-rate divisor (`>= 1.0`) applied by bandlimiting/resampling the prepared response.
    pub rate_divisor: f32,
    /// Optional normalized (`0.0..=1.0`) boundary separating early reflections from late tail.
    pub er_lr_boundary: Option<f32>,
}

impl Impulse {
    /// A convolution's index before any response is loaded.
    pub const NONE: u16 = u16::MAX;

    /// A response as recorded: what a slot with none loaded prepares the
    /// first one it loads as.
    pub const PLAIN: Self = Self {
        sample: 0,
        reverse: false,
        normalize: None,
        predelay_ms: 0.0,
        cuts: None,
        envelope: None,
        mix: None,
        size: [1.0, 1.0],
        length: 1.0,
        window_whole: false,
        rate_divisor: 1.0,
        er_lr_boundary: None,
    };
}

/// Scales a response's channel energy toward `energy`, by at most `max_gain`;
/// energy at or under `floor` is left alone.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Normalize {
    pub energy: f32,
    pub max_gain: f32,
    pub floor: f32,
    pub channels: EnergyChannels,
    /// Apply after converting the response to the host rate.
    pub after_resample: bool,
}

/// How stereo channel energies are combined when normalizing an impulse.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum EnergyChannels {
    Loudest,
    Mean,
}

/// One sample: where its file's bytes are. The codec is read from the file's
/// own header when the engine opens it; frames, rate and channels are what
/// the instrument declares.
#[derive(Clone, Debug, PartialEq)]
pub struct Sample {
    pub name: String,
    pub file: PathBuf,
    /// Where the sample file starts in `file` (members of monoliths and archives).
    pub offset: u64,
    /// Bytes of the sample file from `offset`, header included; `None` to the
    /// end of `file`.
    pub len: Option<u64>,
    pub channels: u8,
    pub frames: u64,
    pub rate: u32,
    /// Set when the bytes on disk are encrypted.
    pub keystream: Option<Keystream>,
    /// Set when the bytes are bare PCM with no header (a SoundFont's `smpl`):
    /// `len` bytes from `offset` hold `frames` of `channels` at `rate`.
    pub raw: Option<RawPcm>,
}

/// The encoding of a headerless sample ([`Sample::raw`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RawPcm {
    /// Signed 16-bit little-endian, interleaved.
    I16Le,
}

/// In-memory byte transform applied to encrypted sample/container reads
/// (XOR streams, block ciphers, vendor container transforms). Keys live
/// strictly in memory and are never formatted by `Debug` or serialized.
pub trait ByteTransform: Send + Sync {
    /// Decrypts (or encrypts) `bytes` read from file offset `offset`.
    fn apply(&self, offset: u64, bytes: &mut [u8]);
}

/// Keyed transform of bytes a sample file stores encrypted: decrypts (or
/// encrypts) the file's bytes as the engine reads them. Held in memory only;
/// `Debug` never prints the key.
#[derive(Clone)]
pub struct Keystream(Arc<dyn ByteTransform>);

impl Keystream {
    /// Wraps a format-supplied [`ByteTransform`].
    #[must_use]
    pub fn new(transform: Arc<dyn ByteTransform>) -> Self {
        Self(transform)
    }

    /// Decrypts (or encrypts) `bytes` read from file offset `at`.
    pub fn apply(&self, at: u64, bytes: &mut [u8]) {
        self.0.apply(at, bytes);
    }
}

impl PartialEq for Keystream {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}

impl Eq for Keystream {}

impl std::fmt::Debug for Keystream {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Keystream(..)")
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Group {
    pub name: String,
    pub volume_db: f32,
    /// -1..=1.
    pub pan: f32,
    pub tune: f64,
    /// Pitch follows the key by this much (1 = a semitone per key).
    pub keytrack: f64,
    /// The amplitude envelope.
    pub envelope: Envelope,
    /// Modulation of this group's voices; none: velocity leaves the level alone.
    pub mods: Vec<Mod>,
    pub trigger: Trigger,
    /// Release triggers: dB lost per second the key was held.
    pub release_decay_db: f32,
    /// Ignores note-off and plays to the end.
    pub one_shot: bool,
    /// Its voices end through their release when polyphonic aftertouch on
    /// their key rises above this value (a cymbal grab); `None`: pressure
    /// only modulates.
    pub pressure_stop: Option<u8>,
    /// Shared release group: a note-off (when not `one_shot`) or polyphonic
    /// aftertouch past `pressure_stop` on any key of a group in this release
    /// group ends every sounding voice in the same release group.
    pub release_group: Option<u32>,
    /// Its voices of a key stop when that key is played again (Kontakt's
    /// release-trigger Monophonic).
    pub repeat_cuts: bool,
    /// A script's start offset past a zone's `start_mod` range plays from
    /// the zone's start instead (only that much of a streamed sample is
    /// held ready).
    pub offset_limited: bool,
    /// Start rules as one unparenthesized condition: `And`/`AndNot`
    /// bind tighter than `Or`; empty always starts.
    pub start: Vec<(Join, StartRule)>,
    /// Voices of this group that may sound at once.
    pub polyphony: Option<u16>,
    /// Voices of this group stop when a voice of any of these voice groups
    /// (indices into [`Instrument::voice_groups`]) starts, as their own
    /// voice group stops a voice (hi-hat choke).
    pub off_by: Vec<usize>,
    pub bus: usize,
    /// Saved unloaded: no preload until a script loads it.
    pub purged: bool,
    /// Muted (or silenced because another group is soloed): zones remain
    /// loaded and visible to scripts, but start no voices.
    pub muted: bool,
    /// How much of each zone's sample stays in memory; `None` keeps it whole.
    pub stream: Option<Stream>,
    /// Its zones are wavetables.
    pub wavetable: Option<Wavetable>,
    /// Optional unified generator descriptor (real-time oscillator, granular,
    /// or explicit PCM/wavetable override; IR vNext Phase 3).
    pub generator: Option<Generator>,
    /// Its source stretches time: voices play at this speed (1 as
    /// recorded) at their own pitch. `None`: speed follows pitch.
    pub speed: Option<f32>,
    /// Index into [`Instrument::voice_groups`].
    pub voice_group: Option<usize>,
    /// Saved group controls a script reads back with no processor behind
    /// them ([`crate::EnginePar::GroupHeld`]): index (−1: the whole group),
    /// [`crate::held_key`], raw value.
    pub held: Vec<(i8, u32, i32)>,
    /// Whether it takes its round robin place, when a script may switch that;
    /// `Some(false)` plays on every step. `None`: its rules always hold.
    pub cycling: Option<bool>,
    /// Its notes slide in pitch from the note before (portamento).
    pub glide: Option<Glide>,
    /// Effects on this group's voices, by slot.
    pub inserts: Vec<Option<Effect>>,
    /// First insert slot that runs after the voice's amplitude envelope,
    /// volume and pan (`0..amp_split` are pre-amp; `amp_split..` are
    /// post-amp). Values `>= inserts.len()` place every insert pre-amp.
    pub amp_split: u8,
    /// Shapes [`Source::Envelope`] reads, by index.
    pub envelopes: Vec<Breakpoints>,
    /// Oscillators [`Source::Lfo`] reads, by index.
    pub lfos: Vec<Lfo>,
    /// Transfer tables [`Source::Shaped`] reads, by index.
    pub shapers: Vec<Transfer>,
    /// Sums [`Source::Blend`] reads, by index.
    pub blends: Vec<Blend>,
    /// Audio-rate envelope followers on this group, by index.
    pub followers: Vec<EnvelopeFollower>,
    /// Each modulator's route names, in route order, carried or not: what
    /// scripts find routes by.
    pub routes: Vec<Routes>,
    /// Event-driven note triggers: when an event happens on a key this group
    /// covers, trigger another key with a fixed or inherited velocity.
    pub relays: Vec<Relay>,
    /// The tempo in quarter notes per minute each zone's sample was recorded
    /// at, as (zone id, tempo) sorted by id: what the Zone speed unit
    /// stretches from. A zone without one is given a guess by its length.
    pub zone_tempos: Vec<(u32, f32)>,
    pub zones: Vec<Zone>,
}

/// What event triggers a [`Relay`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum RelayOn {
    /// Note-off on the key.
    NoteOff,
    /// Polyphonic aftertouch on the key rising above `threshold` (`0..=127`).
    Aftertouch { threshold: u8 },
    /// Continuous controller `cc` entering `low..=high` from outside that range.
    ///
    /// `initial` seeds the controller's prior value before the first CC message
    /// (e.g. `<control> set_ccN`), and `group` (`Some(idx)`) restricts the
    /// relayed hit to that group and excludes it from ordinary MIDI note-on.
    Cc {
        cc: u8,
        low: u8,
        high: u8,
        initial: Option<u8>,
        group: Option<u32>,
    },
}

impl RelayOn {
    /// Initial CC `(controller, value)` seeded at engine construction, if any.
    #[must_use]
    pub const fn cc_initial(self) -> Option<(u8, u8)> {
        match self {
            Self::Cc {
                cc,
                initial: Some(v),
                ..
            } => Some((cc, v)),
            _ => None,
        }
    }

    /// When `self` is a CC trigger matching `cc` whose range was entered by
    /// `before -> value`, returns `Some(scope)` where `scope` is
    /// `Some((cc, low, high))` for group-scoped triggers or `None` otherwise.
    #[must_use]
    pub const fn cc_entered(self, cc: u8, before: u8, value: u8) -> Option<Option<(u8, u8, u8)>> {
        match self {
            Self::Cc {
                cc: rcc,
                low,
                high,
                group,
                ..
            } if rcc == cc => {
                let entered = if low == 0 && high == 127 {
                    value != before
                } else {
                    (before < low || before > high) && value >= low && value <= high
                };
                if entered {
                    Some(if group.is_some() {
                        Some((rcc, low, high))
                    } else {
                        None
                    })
                } else {
                    None
                }
            }
            _ => None,
        }
    }

    /// Whether two CC relays belong to the same deduplication bucket.
    #[must_use]
    pub const fn same_cc_bucket(self, other: Self) -> bool {
        matches!(
            (self, other),
            (
                Self::Cc { cc: c1, low: l1, high: h1, group: g1, .. },
                Self::Cc { cc: c2, low: l2, high: h2, group: g2, .. }
            ) if c1 == c2 && l1 == l2 && h1 == h2 && g1.is_some() == g2.is_some()
        )
    }

    /// Whether `group` may start under active CC relay `scope`.
    #[must_use]
    pub fn allows_group(
        scope: Option<(u8, u8, u8)>,
        group: u32,
        mut relays: impl Iterator<Item = Self>,
    ) -> bool {
        match scope {
            Some((cc, low, high)) => relays.any(|on| {
                matches!(
                    on,
                    Self::Cc { cc: c, low: l, high: h, group: Some(g), .. }
                        if c == cc && l == low && h == high && g == group
                )
            }),
            None => !relays.any(|on| matches!(on, Self::Cc { group: Some(g), .. } if g == group)),
        }
    }
}

/// An event-driven note trigger attached to a [`Group`]: when `on` occurs on
/// a key the group covers, trigger `key` with `velocity` (`None`: the
/// triggering note's velocity, or 1 when unknown), optionally scaled by
/// `velocity_scale`.
#[derive(Clone, Copy, Debug, PartialEq, PartialOrd)]
pub struct Relay {
    pub on: RelayOn,
    pub key: u8,
    pub velocity: Option<u8>,
    pub velocity_scale: Option<f32>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Routes {
    /// The modulator's [`Mod::slot`]: one address per group, unique.
    pub slot: u16,
    /// The modulator's name, what scripts find it by.
    pub name: String,
    pub names: Vec<String>,
    /// Each target's signed depth as saved; what a script reads and
    /// writes on a route the engine does not carry.
    pub depths: Vec<f32>,
}

impl Group {
    pub const DEFAULT: Self = Self {
        name: String::new(),
        volume_db: 0.0,
        pan: 0.0,
        tune: 0.0,
        keytrack: 1.0,
        envelope: Envelope::GATE,
        mods: Vec::new(),
        trigger: Trigger::Attack,
        release_decay_db: 0.0,
        one_shot: false,
        start: Vec::new(),
        polyphony: None,
        repeat_cuts: false,
        offset_limited: false,
        pressure_stop: None,
        release_group: None,
        off_by: Vec::new(),
        bus: 0,
        purged: false,
        muted: false,
        stream: None,
        wavetable: None,
        generator: None,
        speed: None,
        voice_group: None,
        held: Vec::new(),
        cycling: None,
        glide: None,
        inserts: Vec::new(),
        amp_split: u8::MAX,
        envelopes: Vec::new(),
        lfos: Vec::new(),
        shapers: Vec::new(),
        blends: Vec::new(),
        followers: Vec::new(),
        routes: Vec::new(),
        relays: Vec::new(),
        zone_tempos: Vec::new(),
        zones: Vec::new(),
    };

    /// Slot index where the amplitude stage sits, clamped to `self.inserts.len()`.
    #[must_use]
    pub fn amp_split_index(&self) -> usize {
        usize::from(self.amp_split).min(self.inserts.len())
    }

    /// The saved tempo of zone `id` ([`Self::zone_tempos`]).
    #[must_use]
    pub fn zone_tempo(&self, id: u32) -> Option<f32> {
        let at = self.zone_tempos.binary_search_by_key(&id, |t| t.0).ok()?;
        self.zone_tempos.get(at).map(|t| t.1)
    }

    /// Effective wavetable descriptor: prefers [`Self::generator`] when it holds
    /// [`Generator::Wavetable`], falling back to the legacy [`Self::wavetable`] field.
    #[must_use]
    pub fn effective_wavetable(&self) -> Option<&Wavetable> {
        match &self.generator {
            Some(Generator::Wavetable(w)) => Some(w),
            _ => self.wavetable.as_ref(),
        }
    }

    fn set_meta(&mut self, slot: i8, key: u32, val: i32) {
        if let Some(entry) = self.held.iter_mut().find(|h| h.0 == slot && h.1 == key) {
            entry.2 = val;
        } else {
            self.held.push((slot, key, val));
        }
    }

    fn meta(&self, slot: i8, key: u32) -> Option<i32> {
        self.held
            .iter()
            .rev()
            .find(|h| h.0 == slot && h.1 == key)
            .map(|h| h.2)
    }

    /// Sets the group's sampler/streaming interpolation quality.
    pub fn set_interpolation(&mut self, quality: Interpolation) {
        self.set_meta(-1, META_INTERP_KEY, quality.as_raw());
    }

    /// Configured interpolation quality, when explicitly specified.
    #[must_use]
    pub fn interpolation(&self) -> Option<Interpolation> {
        self.meta(-1, META_INTERP_KEY).map(Interpolation::from_raw)
    }

    /// Overrides sampler quality for all zones sharing this player slot.
    pub fn set_slot_interpolation(&mut self, slot: u16, quality: Interpolation) {
        self.set_meta(SLOT_INTERPOLATION, u32::from(slot), quality.as_raw());
    }

    /// Explicit player override. Missing entries inherit the group quality.
    #[must_use]
    pub fn slot_interpolation(&self, slot: u16) -> Option<Interpolation> {
        self.meta(SLOT_INTERPOLATION, u32::from(slot))
            .map(Interpolation::from_raw)
    }

    /// Restricts this group to a 0-based MIDI channel (`0..=63`), or `None` for omni.
    pub fn set_midi_channel(&mut self, channel: Option<u8>) {
        self.set_meta(-2, META_GROUP_MIDI_CH, channel.map_or(-1, i32::from));
    }

    /// Per-group 0-based MIDI channel filter (`None` = omni).
    #[must_use]
    pub fn midi_channel(&self) -> Option<u8> {
        self.meta(-2, META_GROUP_MIDI_CH)
            .and_then(|v| u8::try_from(v).ok())
    }

    /// Enables or disables group amplifier polarity inversion (`-1.0`).
    pub fn set_phase_invert(&mut self, invert: bool) {
        self.set_meta(-2, META_GROUP_PHASE_INVERT, i32::from(invert));
    }

    /// Whether the group amplifier inverts signal polarity.
    #[must_use]
    pub fn phase_invert(&self) -> bool {
        self.meta(-2, META_GROUP_PHASE_INVERT)
            .is_some_and(|v| v != 0)
    }

    /// Enables or disables group amplifier stereo L/R channel swap.
    pub fn set_swap_lr(&mut self, swap: bool) {
        self.set_meta(-2, META_GROUP_SWAP_LR, i32::from(swap));
    }

    /// Whether the group amplifier swaps left and right stereo channels.
    #[must_use]
    pub fn swap_lr(&self) -> bool {
        self.meta(-2, META_GROUP_SWAP_LR).is_some_and(|v| v != 0)
    }

    /// Routes this group directly to an output stem (`Some(0)` = main bypassing
    /// instrument insert rack; `Some(n)` = direct stem `n`; `None` = normal bus route).
    pub fn set_direct_out(&mut self, stem: Option<u8>) {
        self.set_meta(-2, META_GROUP_DIRECT_OUT, stem.map_or(-1, i32::from));
    }

    /// Direct output stem override, when configured.
    #[must_use]
    pub fn direct_out(&self) -> Option<u8> {
        self.meta(-2, META_GROUP_DIRECT_OUT)
            .and_then(|v| u8::try_from(v).ok())
    }

    /// Restricts this group to trigger only while host transport is playing.
    pub fn set_sequencer_only(&mut self, seq_only: bool) {
        self.set_meta(-2, META_GROUP_SEQ_ONLY, i32::from(seq_only));
    }

    /// Whether this group triggers only while host transport is playing.
    #[must_use]
    pub fn sequencer_only(&self) -> bool {
        self.meta(-2, META_GROUP_SEQ_ONLY).is_some_and(|v| v != 0)
    }

    /// Marks breakpoint envelope `env_index` (`0..32`) as tempo-synced (durations scale with host tempo).
    pub fn set_envelope_tempo_sync(&mut self, env_index: usize, synced: bool) {
        if env_index >= 32 {
            return;
        }
        let mut mask = self.meta(-3, META_ENV_SYNC_MASK).unwrap_or(0) as u32;
        if synced {
            mask |= 1u32 << env_index;
        } else {
            mask &= !(1u32 << env_index);
        }
        self.set_meta(-3, META_ENV_SYNC_MASK, mask as i32);
    }

    /// Bitmask of tempo-synced breakpoint envelopes (bit `i` = `envelopes[i]`).
    #[must_use]
    pub fn envelope_tempo_sync_mask(&self) -> u32 {
        self.meta(-3, META_ENV_SYNC_MASK).unwrap_or(0) as u32
    }

    /// Marks LFO `lfo_index` (`0..32`) as one-shot (clamps after one cycle instead of wrapping).
    pub fn set_lfo_oneshot(&mut self, lfo_index: usize, oneshot: bool) {
        if lfo_index >= 32 {
            return;
        }
        let mut mask = self.meta(-3, META_LFO_ONESHOT_MASK).unwrap_or(0) as u32;
        if oneshot {
            mask |= 1u32 << lfo_index;
        } else {
            mask &= !(1u32 << lfo_index);
        }
        self.set_meta(-3, META_LFO_ONESHOT_MASK, mask as i32);
    }

    /// Bitmask of one-shot LFOs (bit `i` = `lfos[i]`).
    #[must_use]
    pub fn lfo_oneshot_mask(&self) -> u32 {
        self.meta(-3, META_LFO_ONESHOT_MASK).unwrap_or(0) as u32
    }
}

/// Resampling quality for sample playback.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Interpolation {
    /// Fast linear interpolation (2-point).
    #[default]
    Standard,
    /// Cubic Hermite interpolation (4-point).
    High,
    /// Windowed sinc interpolation (8-point).
    Perfect,
}

impl Interpolation {
    #[must_use]
    pub const fn from_raw(raw: i32) -> Self {
        match raw {
            0 => Self::Standard,
            1 => Self::High,
            2 => Self::Perfect,
            _ if raw > 750_000 => Self::Perfect,
            _ if raw > 250_000 => Self::High,
            _ => Self::Standard,
        }
    }

    #[must_use]
    pub const fn as_raw(self) -> i32 {
        match self {
            Self::Standard => 0,
            Self::High => 1,
            Self::Perfect => 2,
        }
    }
}

/// Instrument-wide CC #64 sustain pedal mode.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum SustainMode {
    /// Standard sustain: pedal down holds released notes and allows retriggering.
    #[default]
    Standard,
    /// Sustain without retrigger: pedal holds notes and suppresses retriggering keys already held.
    NoRetrigger,
    /// Latch/hold toggle: pressing the pedal toggles sustain hold on/off.
    Hold,
    /// Controller only: CC #64 drives modulation without holding notes.
    CcOnly,
}

impl SustainMode {
    #[must_use]
    pub const fn from_raw(raw: i32) -> Self {
        match raw {
            1 => Self::NoRetrigger,
            2 => Self::Hold,
            3 => Self::CcOnly,
            _ => Self::Standard,
        }
    }

    #[must_use]
    pub const fn as_raw(self) -> i32 {
        match self {
            Self::Standard => 0,
            Self::NoRetrigger => 1,
            Self::Hold => 2,
            Self::CcOnly => 3,
        }
    }
}

const fn meta_hash(mut parts: &[&[u8]]) -> u32 {
    let mut h = 0x811c_9dc5u32;
    while let Some((&part, rest_parts)) = parts.split_first() {
        let mut bytes = part;
        while let Some((&b, rest)) = bytes.split_first() {
            h ^= b.to_ascii_uppercase() as u32;
            h = h.wrapping_mul(0x0100_0193);
            bytes = rest;
        }
        parts = rest_parts;
    }
    h
}

/// Held metadata namespace keyed by the full unsigned Zone::slot.
/// Separate from source metadata (-2) and beat-slice ranges (-3, -4).
pub const SLOT_INTERPOLATION: i8 = -5;

const META_INTERP_KEY: u32 = meta_hash(&[b"$ENG", b"INE_", b"PAR_HQI_MODE"]);
const META_GROUP_MIDI_CH: u32 = meta_hash(&[b"GROUP_MIDI_CHANNEL"]);
const META_GROUP_PHASE_INVERT: u32 = meta_hash(&[b"GROUP_PHASE_INVERT"]);
const META_GROUP_SWAP_LR: u32 = meta_hash(&[b"GROUP_SWAP_LR"]);
const META_GROUP_DIRECT_OUT: u32 = meta_hash(&[b"GROUP_DIRECT_OUT"]);
const META_GROUP_SEQ_ONLY: u32 = meta_hash(&[b"GROUP_SEQUENCER_ONLY"]);
const META_ENV_SYNC_MASK: u32 = meta_hash(&[b"GROUP_ENV_TEMPO_SYNC_MASK"]);
const META_LFO_ONESHOT_MASK: u32 = meta_hash(&[b"GROUP_LFO_ONESHOT_MASK"]);
const META_INST_SUSTAIN_MODE: u32 = meta_hash(&[b"INST_SUSTAIN_MODE"]);
const META_INST_ALL_NOTES_OFF: u32 = meta_hash(&[b"INST_ACCEPT_ALL_NOTES_OFF"]);

impl Instrument {
    /// Sets the instrument's CC #64 sustain pedal mode (persisted in metadata).
    pub fn set_sustain_mode(&mut self, mode: SustainMode) {
        if let Some(g) = self.groups.first_mut() {
            g.set_meta(-2, META_INST_SUSTAIN_MODE, mode.as_raw());
        }
    }

    /// Configured CC #64 sustain pedal mode (defaults to [`SustainMode::Standard`]).
    #[must_use]
    pub fn sustain_mode(&self) -> SustainMode {
        self.groups
            .first()
            .and_then(|g| g.meta(-2, META_INST_SUSTAIN_MODE))
            .map_or(SustainMode::Standard, SustainMode::from_raw)
    }

    /// Sets whether CC #120 (All Sounds Off) and CC #123 (All Notes Off) are honored.
    pub fn set_accept_all_notes_off(&mut self, accept: bool) {
        if let Some(g) = self.groups.first_mut() {
            g.set_meta(-2, META_INST_ALL_NOTES_OFF, i32::from(accept));
        }
    }

    /// Whether CC #120 / CC #123 are honored (defaults to `true`).
    #[must_use]
    pub fn accept_all_notes_off(&self) -> bool {
        self.groups
            .first()
            .and_then(|g| g.meta(-2, META_INST_ALL_NOTES_OFF))
            .is_none_or(|v| v != 0)
    }
}

const _: () = {
    const fn assert_partial_eq<T: PartialEq>() {}
    assert_partial_eq::<Instrument>();
};

/// A per-voice envelope of free breakpoints, 0..=1. It starts at `start`,
/// moves through `points` in order and holds at `sustain` while the key is
/// down; key-up goes on from the level it has to the points after `sustain`.
#[derive(Clone, Debug, PartialEq)]
pub struct Breakpoints {
    pub start: f32,
    pub points: Vec<Breakpoint>,
    pub sustain: Option<usize>,
    /// Instead of holding at `sustain`, cycle back through the points from
    /// this one to `sustain` while the key is down.
    pub loop_from: Option<usize>,
    /// Its four points are attack, hold, decay to `sustain` and release, so
    /// scripts may set them by stage.
    pub stages: bool,
}

/// A segment to `level` over `ms`. It covers `(e^(k·t) − 1)/(e^k − 1)` of
/// the way at fraction `t`, `k` = `curve`; 0 is a straight line.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Breakpoint {
    pub ms: f32,
    pub level: f32,
    pub curve: f32,
}

/// A per-voice (or free-running) oscillator, −1..=1.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Lfo {
    pub wave: Wave,
    pub rate: Rate,
    /// Start phase, cycles.
    pub phase: f32,
    /// Ramps the output in from 0 over this long after the voice starts.
    pub fade_ms: f32,
    pub clock: Clock,
}

/// Where an [`Lfo`]'s time starts.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Clock {
    /// Restarts at each voice.
    Voice,
    /// Runs from the engine's start, shared by every voice.
    Free,
    /// Restarts at each voice and holds its final value after one cycle.
    VoiceOneShot,
    /// Runs from the engine's start and holds its final value after one cycle.
    FreeOneShot,
}

impl Clock {
    #[must_use]
    pub const fn is_free(self) -> bool {
        matches!(self, Self::Free | Self::FreeOneShot)
    }

    #[must_use]
    pub const fn is_oneshot(self) -> bool {
        matches!(self, Self::VoiceOneShot | Self::FreeOneShot)
    }
}

/// Beats per cycle of a tempo-synced rate knob's 30 places, slowest first
/// (a format's note values: 32 bars down to a 32nd triplet).
pub const NOTE_LADDER: [f32; 30] = [
    128.0,
    64.0,
    32.0,
    28.0,
    24.0,
    20.0,
    16.0,
    12.0,
    8.0,
    6.0,
    4.0,
    3.0,
    8.0 / 3.0,
    2.0,
    1.5,
    4.0 / 3.0,
    1.0,
    0.75,
    2.0 / 3.0,
    0.5,
    0.375,
    1.0 / 3.0,
    0.25,
    0.1875,
    1.0 / 6.0,
    0.125,
    0.093_75,
    1.0 / 12.0,
    0.0625,
    1.0 / 24.0,
];

/// `beats` moved `shift` places along [`NOTE_LADDER`] from its nearest place,
/// held on the ladder.
#[must_use]
pub fn ladder_beats(beats: f32, shift: f32) -> f32 {
    let near = |b: f32| (b / beats.max(1e-6)).ln().abs();
    let at = NOTE_LADDER
        .iter()
        .enumerate()
        .min_by(|a, b| near(*a.1).total_cmp(&near(*b.1)))
        .map_or(0, |(i, _)| i);
    let to = (at as f32 + shift).round().clamp(0.0, 29.0) as usize;
    NOTE_LADDER.get(to).copied().unwrap_or(beats)
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Rate {
    Hz(f32),
    /// Quarter-note beats per cycle, at the host's tempo.
    Beats(f32),
    /// `count` steps of `beats` quarter-note beats per cycle: a note value
    /// and how many of it. A knob moves the count, whole and at least 1.
    Steps {
        beats: f32,
        count: f32,
    },
}

/// Times in seconds; decay and release to fall about 60 dB; sustain 0..=1.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Envelope {
    pub attack: f32,
    pub hold: f32,
    pub decay: f32,
    pub sustain: f32,
    pub release: f32,
    /// Attack shape k of `expm1(k·t)/expm1(k)`: 0 is linear, positive starts slowly.
    pub attack_shape: f32,
    /// Decay shape k of `expm1(k·t)/expm1(k)`.
    pub decay_shape: f32,
    /// Release shape k of `expm1(k·t)/expm1(k)`.
    pub release_shape: f32,
    /// Seconds an attack stays silent before its curve runs in the rest of
    /// the attack time; none without an attack.
    pub lag: f32,
    /// Silent time before the attack, independent of its duration.
    pub delay: f32,
    /// Seconds held after release trigger before the release fade begins.
    pub release_delay: f32,
    /// The voice gain is `floor + depth·level`: a volume route's intensity
    /// below full either scales the envelope or keeps a floor under it.
    pub floor: f32,
    pub depth: f32,
    /// AHD-only one-shot mode: ignores note-off, decays to 0, and ends after decay.
    pub one_shot: bool,
}

impl Envelope {
    /// Full level while held, a short release.
    pub const GATE: Self = Self {
        attack: 0.0,
        hold: 0.0,
        decay: 0.0,
        sustain: 1.0,
        release: 0.001_3,
        attack_shape: 0.0,
        decay_shape: 0.0,
        release_shape: 0.0,
        lag: 0.0,
        delay: 0.0,
        release_delay: 0.0,
        floor: 0.0,
        depth: 1.0,
        one_shot: false,
    };
}

/// One modulation of a group. Scripts find it by `name` and address it by
/// `slot`, the number the format gives it (Kontakt: its modulator slot).
#[derive(Clone, Debug, PartialEq)]
pub struct Mod {
    pub name: String,
    pub slot: u16,
    /// Which of its modulator's routes this is: scripts address a route by
    /// modulator slot and target.
    pub target: u16,
    /// Its modulator is switched off (scripts may switch it on).
    pub bypass: bool,
    pub route: ModRoute,
}

/// A streamed zone's resident head: `bytes_per_channel` of stored audio
/// from the start, plus twice the start-offset range, rounded up to `grain`
/// bytes. The rest is read from disk while the voice plays.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Stream {
    pub bytes_per_channel: u32,
    pub grain: u32,
}

/// A voice limit shared by the groups that name it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct VoiceGroup {
    /// The limit; 0 none (a line a script may make mono later).
    pub voices: u16,
    pub steal: Steal,
    /// Steal released voices before held ones.
    pub prefer_released: bool,
    /// Fade of a stolen or excluded voice.
    pub fade_ms: f32,
    /// Starting a voice fades every voice of the other voice groups in this set.
    pub exclusive: Option<u8>,
    /// `voices` counts notes: a note past it takes every voice of the note
    /// it steals, however many zones each sounds.
    pub per_note: bool,
    /// One note at a time (`voices` 1, `per_note`): a new note while the
    /// group's note is held takes over its voices, which keep playing and
    /// move to the new pitch (sliding with the group's glide), instead of
    /// starting its own.
    pub legato: bool,
    /// Last-note priority: releasing the group's note while an older key of
    /// it is still down brings that note back (its voices taken back when
    /// `legato`, started again otherwise).
    pub returns: bool,
    /// Voices of one key the group may sound: a new one past it stops the
    /// key's earlier voices, oldest first, or with `quieter_only` only those
    /// started no louder than it, quietest first.
    pub per_key: Option<u16>,
    pub quieter_only: bool,
    /// A voice it stops (stolen, excluded or choked) plays its release
    /// instead of fading over `fade_ms`.
    pub release: bool,
}

impl VoiceGroup {
    /// No limit to speak of: oldest first, released first, a 10 ms fade.
    pub const DEFAULT: Self = Self {
        voices: u16::MAX,
        steal: Steal::Oldest,
        prefer_released: true,
        fade_ms: 10.0,
        exclusive: None,
        per_note: false,
        legato: false,
        returns: false,
        per_key: None,
        quieter_only: false,
        release: false,
    };
}

/// Portamento: a new note's voices start at the pitch the previous note of
/// their `scope` sounded and slide to their own, in semitones along `curve`.
/// A script's tuning (`change_tune` loops) adds on top. docs/engine/voices.md.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Glide {
    /// Groups with the same scope share the previous note (a layer, or the
    /// whole instrument).
    pub scope: u16,
    /// The share of the interval the slide starts from: 1 the whole of it,
    /// negative from beyond the note (overshooting into it).
    pub depth: f32,
    /// The most semitones of interval a slide covers before `depth`; a
    /// wider jump slides this far and starts from there.
    pub range: f32,
    /// The previous note is the last one the instrument heard (a played
    /// key, one a script ignored or replaced too), not the last that
    /// sounded in the scope.
    pub from_heard: bool,
    /// How long the slide takes, or with `per_semitone` how long it takes
    /// for each semitone of the interval (a constant rate).
    pub seconds: f32,
    pub per_semitone: bool,
    /// Only while another note of the scope is held; otherwise from the
    /// last note played, held or not.
    pub legato: bool,
    /// A slide cut short by the next note hands on the pitch it had reached;
    /// otherwise the next starts from the previous note's own pitch.
    pub resume: bool,
    /// -1..=1, 0 straight: the share of the interval covered half way
    /// through is `(1 - curve)/2`, along an exponential segment, so a
    /// positive curve leaves the old pitch slowly and arrives fast.
    pub curve: f32,
}

impl Glide {
    /// The share of the interval covered at phase `p` (0..=1): with `k` the
    /// share at half time and `r = (1 - k)/k`, `(r^(2p) - 1)/(r^2 - 1)`.
    #[must_use]
    pub fn covered(self, p: f32) -> f32 {
        let p = p.clamp(0.0, 1.0);
        let k = (0.5 * (1.0 - self.curve)).clamp(1e-4, 0.9999);
        let r = (1.0 - k) / k;
        if (r - 1.0).abs() < 1e-6 {
            p
        } else {
            (r.powf(2.0 * p) - 1.0) / (r * r - 1.0)
        }
    }

    /// How long a slide over `semitones` takes, seconds.
    #[must_use]
    pub fn duration(self, semitones: f32) -> f32 {
        if self.per_semitone {
            self.seconds * semitones.abs()
        } else {
            self.seconds
        }
    }
}

/// Which voice a full voice group gives up.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Steal {
    Oldest,
    Newest,
    Highest,
    Lowest,
    Quietest,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Trigger {
    #[default]
    Attack,
    Release,
    First,
    Legato,
}

/// How a start rule joins the rules before it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Join {
    #[default]
    And,
    AndNot,
    Or,
}

/// Which counter a [`StartRule::RoundRobin`] steps.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum RrScope {
    /// One counter for the whole instrument (Kontakt default).
    #[default]
    Global,
    /// One independent counter per MIDI key (SFZ / per-note round robin).
    Key,
    /// One counter per group.
    Group,
}

/// A condition on which a group starts.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum StartRule {
    /// A latch over every switch range of the instrument: a key inside their
    /// span sets the ranges that contain it and clears the rest; a key outside
    /// the span keeps them. No key is silenced by it.
    Keyswitch { range: RangeInclusive<u8> },
    /// The controller's value is in range.
    Controller { cc: u8, range: RangeInclusive<u8> },
    /// Step `position` of a cycle of `length`, counted per [`RrScope`].
    RoundRobin {
        scope: RrScope,
        position: u8,
        length: u8,
        random: bool,
        /// When `random`, exclude the previous winner so consecutive hits do not repeat.
        no_repeat: bool,
        /// When `random`, draw a fresh value on release triggers instead of reusing the attack's.
        release_redraws: bool,
    },
    /// One zone slot of the group per note, in turn or at random (no repeat), per group.
    Cycle { random: bool },
    /// Random probability window on `[0, 10_000)` (`lorand`/`hirand` × 10,000);
    /// matches when `lo <= draw < hi`.
    Random { lo: u16, hi: u16 },
    /// Group `group` (an index into [`Instrument::groups`]) started a voice
    /// less than `ms` milliseconds before this note (a fast repeat).
    Recent { group: usize, ms: u32 },
}

/// Gain curve of a [`Crossfade`] across its ramp.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum CrossfadeLaw {
    /// Linear amplitude ramp: `t` fading in, `1 − t` fading out (Kontakt's measured law).
    #[default]
    Linear,
    /// Equal-power sine/cosine ramp: `sin(π/2 · t)` fading in, `cos(π/2 · t)` fading out.
    EqualPower,
}

/// What a [`Crossfade`] reads.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum CrossfadeControl {
    Velocity,
    Key,
    /// A MIDI CC (0..=127), evaluated live on sounding voices.
    Cc(u8),
}

/// A crossfade over 0..=127 values of `control`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Crossfade {
    pub control: CrossfadeControl,
    /// Silent at or below `.0`, full at or above `.1`.
    pub fade_in: Option<(i16, i16)>,
    /// Full at or below `.0`, silent at or above `.1`.
    pub fade_out: Option<(i16, i16)>,
    pub law: CrossfadeLaw,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Zone {
    /// The id scripts address it by: its place in the format's zone list.
    pub id: u32,
    /// Index into [`Instrument::samples`].
    pub sample: usize,
    pub keys: RangeInclusive<u8>,
    pub velocities: RangeInclusive<u8>,
    /// Velocity steps over which the zone fades in above its low edge and out
    /// below its high edge (a linear amplitude ramp, Kontakt's measured law).
    pub velocity_fade: (u8, u8),
    /// The same over keys.
    pub key_fade: (u8, u8),
    /// Explicit crossfades (equal-power velocity/key fades or live MIDI CC crossfades).
    /// When present for `Velocity` or `Key`, overrides [`Self::velocity_fade`] or
    /// [`Self::key_fade`] at prepare time.
    pub crossfades: Vec<Crossfade>,
    pub root: u8,
    pub tune: f64,
    pub volume_db: f32,
    pub pan: f32,
    /// Played frames of the sample.
    pub start: u64,
    pub end: u64,
    /// Frames a start offset may move the start (Kontakt's S.Mod).
    pub start_mod: u64,
    /// Loops in play order. Each is entered when the playhead reaches its end.
    pub loops: Vec<Loop>,
    /// Per-zone one-shot playback (Kontakt loop mode 3): ignores note-off without
    /// forcing sibling zones in the same group into one-shot mode.
    pub one_shot: bool,
    pub reverse: bool,
    /// Each sample channel's left and right gain; empty plays mono on both
    /// sides and the first two channels as left and right.
    pub mix: Vec<[f32; 2]>,
    /// The zone's place among the zones of its group that share its keys; a
    /// note that names a slot starts only the zones in it.
    pub slot: u16,
    /// Per-zone sample-position envelopes read by [`Source::ZoneEnvelope`].
    pub envelopes: Vec<ZoneEnvelope>,
}

/// A per-zone modulation envelope indexed by sample frames, bipolar −1..=1.
/// Matches [`Source::ZoneEnvelope`] routes with the same `slot`.
#[derive(Clone, Debug, PartialEq)]
pub struct ZoneEnvelope {
    pub slot: u8,
    pub points: Vec<ZonePoint>,
    /// Optional loop `(start, length)` in sample frames (`length > 0`).
    pub loop_range: Option<(i32, i32)>,
    /// When true, advances with the voice's sample playback cursor (pitch-locked);
    /// when false, advances at one frame per output sample from the voice's start.
    pub speed_lock: bool,
}

/// One breakpoint of a [`ZoneEnvelope`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ZonePoint {
    /// Position in sample frames.
    pub frame: i32,
    /// Bipolar level, −1..=1.
    pub value: f32,
    /// Exponential curvature `k` of the segment starting here:
    /// `(e^(k·t) − 1)/(e^k − 1)` (0 is linear).
    pub curve: f32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Loop {
    pub start: u64,
    pub end: u64,
    /// Frames before `end` that fade linearly into the frames before `start`.
    pub crossfade: u64,
    /// Total passes through the loop; 0 repeats forever (or until release),
    /// 1 plays once without wrapping.
    pub count: u32,
    /// Each repeat plays the loop backwards, then forwards again.
    pub alternating: bool,
    /// Repeats until the note is released, then plays on past `end`.
    pub until_release: bool,
    /// Linear playback-rate multiplier applied on loop repeats (1.0 untuned).
    pub tune_ratio: f32,
}

impl Default for Loop {
    fn default() -> Self {
        Self {
            start: 0,
            end: 0,
            crossfade: 0,
            count: 0,
            alternating: false,
            until_release: false,
            tune_ratio: 1.0,
        }
    }
}

/// Static table data or a heap-allocated owned copy (for dynamic or
/// deserialized presets). Cloning never allocates, and `size_of::<Shared<T>>()`
/// stays 16 bytes regardless of `size_of::<T>()`.
#[derive(Clone)]
pub enum Shared<T: 'static> {
    Borrowed(&'static T),
    Owned(Arc<T>),
}

impl<T: 'static> Shared<T> {
    /// Wraps a static table with zero allocation.
    #[must_use]
    pub const fn borrowed(value: &'static T) -> Self {
        Self::Borrowed(value)
    }

    /// Wraps dynamically constructed or deserialized data.
    #[must_use]
    pub fn owned(value: T) -> Self {
        Self::Owned(Arc::new(value))
    }
}

impl<T: 'static> std::ops::Deref for Shared<T> {
    type Target = T;

    fn deref(&self) -> &T {
        match self {
            Self::Borrowed(v) => v,
            Self::Owned(v) => v,
        }
    }
}

impl<T: PartialEq + 'static> PartialEq for Shared<T> {
    fn eq(&self, other: &Self) -> bool {
        **self == **other
    }
}

impl<T: Eq + 'static> Eq for Shared<T> {}

impl<T: std::fmt::Debug + 'static> std::fmt::Debug for Shared<T> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        std::fmt::Debug::fmt(&**self, f)
    }
}

/// An effect slot.
#[derive(Clone, Debug, PartialEq)]
pub struct Effect {
    pub kind: EffectKind,
    pub bypass: bool,
    /// Linear gain on the slot's output.
    pub output: f32,
    /// Linear level of the unprocessed signal mixed back in.
    pub dry: f32,
}

#[derive(Clone, Debug, PartialEq)]
pub enum EffectKind {
    /// Linear gain.
    Gain(f32),
    /// Polarity flip, then left and right swapped.
    Invert { phase: bool, swap: bool },
    /// Width 0..=1 (0 mono, 0.5 unchanged, 1 doubled side), then a -1..=1 balance.
    Stereo { width: f32, pan: f32 },
    /// Each output side from both inputs, `[[ll, lr], [rl, rr]]`: left out
    /// is `ll·left + lr·right`.
    Matrix([[f32; 2]; 2]),
    /// Bands in series; a 0 dB band is flat.
    Eq([Bell; 4]),
    /// Four EQ bands plus console pass-filter bank (18 dB/oct HP, 12 dB/oct LP).
    EqPass {
        bands: [Bell; 4],
        hp_hz: Option<f32>,
        lp_hz: Option<f32>,
    },
    /// A state-variable filter.
    Filter(Filter),
    /// A vowel formant filter.
    Formant(Formant),
    /// Three morphing filter stages in series.
    Cascade(Cascade),
    /// A filter on a control clock.
    Clocked(Clocked),
    /// A waveshaper.
    Shaper(Shaper),
    /// A sample-rate and bit-depth reducer.
    Crush(Crush),
    /// An overdrive pedal.
    Overdrive(Overdrive),
    /// A diode clipper circuit (the wet path; `dry` mixes the input back).
    Clipper(Clipper),
    /// A ring modulator or frequency shifter, its own dry mixed in.
    RingMod(RingMod),
    /// Copies its input to send slot n at `levels[n]` (linear), passing it on.
    Sends([f32; 8]),
    /// The input convolved with [`Instrument::impulses`] at this index (wet);
    /// [`Impulse::NONE`] before a response is loaded (silent).
    Convolution { impulse: u16 },
    /// An algorithmic reverb (the wet path; `dry` mixes the input back).
    Reverb(Reverb),
    /// A compressor, in place.
    Compressor(Compressor),
    /// A compressor into a waveshaper, in place.
    Strip(Strip),
    /// A peak limiter, in place.
    Limiter(Limiter),
    /// An echo, chorus or flanger (the wet path; `dry` mixes the input back).
    Delay(Delay),
    /// A scanner vibrato, its own input mixed in.
    Scanner(Scanner),
    /// A pitch-shifting or reversing echo (the wet path; `dry` mixes the
    /// input back).
    Shifter(Shifter),
    /// A phaser (the wet path; `dry` mixes the input back).
    Phaser(Phaser),
    /// A phaser of second-order allpasses, its input mixed in (`dry` 0).
    Notches(Notches),
    /// A chorus ensemble, its input mixed in (`dry` 0).
    Ensemble(Ensemble),
    /// A bank of tuned combs, its input mixed in (`dry` 0).
    CombBank(CombBank),
    /// A feedback comb run on each voice (`dry` mixes the input back).
    Comb(Comb),
    /// A transient shaper, in place.
    Transient(Transient),
    /// A two-rotor rotary speaker, its input mixed in by `mix`.
    Rotary(Rotary),
    /// A rhythmic amplitude gater.
    Gater(Gater),
    /// A beat-locked loop/stutter masher.
    BeatMasher(BeatMasher),
    /// A beat capture that replays reordered slices.
    BeatSlicer(BeatSlicer),
    /// A reverse granular delay.
    ReverseGrain(ReverseGrain),
    /// An overlap-add pitch shifter and time stretcher.
    TransposeStretch(TransposeStretch),
    /// A dual independent stereo delay (the wet path; `dry` mixes the input back).
    DualDelay(DualDelay),
    /// A stereo pitch-detuning widener, its own dry mixed in.
    StereoDetune(StereoDetune),
    /// A resonant multi-stage wah filter, in place.
    Wah(Wah),
    /// A multi-stage amplifier or distortion/overdrive pedal, in place.
    AmpStack(AmpStack),
    /// A speaker cabinet and room early-reflection simulator, in place.
    Cabinet(Cabinet),
    /// A ten-character harmonic saturator with bass crossover and 3-band EQ.
    ColorSat(ColorSat),
    /// A dynamic four-band spectral/formant morphing filter, in place.
    SpectralMorph(SpectralMorph),
    /// A frequency-selective noise gate and downward expander, in place.
    Gate(Gate),
    /// An envelope-follower and LFO-modulated resonant auto-wah, in place.
    AutoWah(AutoWah),
    /// A stereo amplitude tremolo and auto-panner, in place.
    Tremolo(Tremolo),
    /// A three-band crossover dynamics compressor, in place.
    MultibandComp(MultibandComp),
    /// A combo reverb tank, tone stack, and bias tremolo, in place.
    ReverbDelight(ReverbDelight),
    /// A 2D surround panner downmixed to stereo, in place.
    SurroundPanner(SurroundPanner),
    /// A high-gain three-channel tube amplifier, in place.
    Superfast100(Superfast100),
    /// A dual-gyrator high-gain distortion pedal, in place.
    Chainsaw(Chainsaw),
    /// An electric-piano preamp with EQ and stereo tremolo, in place.
    EpPreamps(EpPreamps),
    /// A vintage asymmetric transistor fuzz pedal, in place.
    Fuzz(Fuzz),
    /// A dual-stage diode fuzz pedal with mid-scoop tone stack, in place.
    BigFuzz(BigFuzz),
    /// Not carried, an insert: audio passes unchanged (its output gain trims
    /// processing that does not run); the translator reports it.
    Other,
    /// Not carried, a parallel path (a reverb, a delay): only the dry level
    /// passes. The translator reports it.
    OtherWet,
}

/// `stages` two-pole state-variable stages in series at `hz` (none: one
/// pole), each with its damping `k` (`1/Q`), then `gain`. A band stage is the
/// raw band tap `s/(s² + ks + 1)`, peaking at `1/k`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Filter {
    pub pass: Pass,
    pub hz: f32,
    pub stages: u8,
    /// An alternative kernel; for a resonant ladder the last damping `k`
    /// sets its resonance `1 − k/2`.
    pub ladder: Option<Ladder>,
    pub damping: [f32; 3],
    pub gain: f32,
    /// Whether cascaded band-pass stages use `(2·v₁)^N` scaling (`SV_BP2`/`SV_BP4`/`SV_BP6`).
    pub band_2v1: bool,
    /// Octaves a [`ParamAddr::FilterCutoff`] depth of 1 moves the cutoff (the range
    /// of the format's cutoff control).
    pub octaves: f32,
    /// Octaves of Q a [`ParamAddr::FilterResonance`] depth of 1 moves the damping
    /// (the range of the format's resonance control); 0 when it has none.
    pub q_octaves: f32,
}

impl Default for Filter {
    fn default() -> Self {
        Self {
            pass: Pass::Low,
            hz: 1000.0,
            stages: 1,
            ladder: None,
            damping: [std::f32::consts::SQRT_2; 3],
            gain: 1.0,
            band_2v1: false,
            octaves: 8.0,
            q_octaves: 0.0,
        }
    }
}

/// Pass topology for [`Ladder::Ar`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ArMode {
    #[default]
    Low,
    Band,
    High,
}

/// Tap mode for [`Ladder::Monark`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum MonarkMode {
    Lp1,
    Lp2,
    #[default]
    Lp4,
    Bp,
}

/// Dual routing mode for [`Ladder::SvDual`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SvDualMode {
    #[default]
    ParLpHp,
    ParBpBp,
    SerLpHp,
}

/// Alternative filter kernels. Ladder taps 1..=12 select low 1..4 poles,
/// high 1..4, band 2 and 4, then peak and notch, or notch 2 and 4.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Ladder {
    /// A first-order exponential low/high-pass, with no Nyquist zero in its low-pass.
    OnePole,
    /// Zero-delay (trapezoidal) poles, saturating in the loop.
    ZeroDelay(u8),
    /// Explicit poles with the feedback a sample late and one saturator on
    /// the input; `fat` lifts the input with the resonance (1 holds the
    /// passband). Its input gain is the filter's gain, made up after.
    Explicit { taps: u8, fat: f32 },
    /// A two-pole Sallen-Key, low (`morph` 1) to high (0), its feedback curve `[a, b]`.
    SallenKey { morph: f32, curve: [f32; 2] },
    /// Nonlinear 4-pole transistor ladder filter with FM and Type A/B feedback.
    Monark {
        mode: MonarkMode,
        fm: f32,
        /// `0` = Off, `1` = Type A, `2` = Type B.
        feedback_type: f32,
        feedback: f32,
    },
    /// Nonlinear 2/4-pole morphing Sallen-Key AR filter.
    Ar {
        mode: ArMode,
        pole_morph: f32,
        curve: [f32; 2],
    },
    /// Nonlinear 2-pole resonant filter.
    Daft,
    /// Series 1- or 2-pole TPT high-pass (`hp_hz`) and low-pass (`Filter::hz`).
    SimpleLpHp { hp_hz: f32 },
    /// Dual nonlinear Sallen-Key filter (HP + LP in series or parallel).
    DualSkf {
        hp_hz: f32,
        hp_res: f32,
        lp_res: f32,
        drive: f32,
        parallel: bool,
    },
    /// Dual ZDF state-variable filter (`ParLpHp`, `ParBpBp`, `SerLpHp`).
    SvDual {
        mode: SvDualMode,
        bandwidth: f32,
        morph: f32,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pass {
    Low,
    High,
    Band,
    Notch,
}

/// A peaking band: `gain_db` at `hz`, width by `q` (the cookbook bell).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Bell {
    pub shape: Shape,
    pub hz: f32,
    /// Q of a peak; a shelf's slope (1 the steepest knee without overshoot).
    pub q: f32,
    pub gain_db: f32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Shape {
    Peak,
    LowShelf,
    HighShelf,
    /// A 12 dB/octave high-pass (low cut) at `hz` with resonance `q`; no gain.
    HighPass,
    /// A 12 dB/octave low-pass (high cut) at `hz` with resonance `q`; no gain.
    LowPass,
}

impl Bell {
    /// Whether the band changes the sound: a pass filter always does, a
    /// bell or shelf only while it cuts or boosts.
    #[must_use]
    pub fn sounds(&self) -> bool {
        matches!(self.shape, Shape::HighPass | Shape::LowPass) || self.gain_db != 0.0
    }

    pub const FLAT: Self = Self {
        shape: Shape::Peak,
        hz: 1000.0,
        q: 1.0,
        gain_db: 0.0,
    };
}

#[derive(Clone, Debug, PartialEq)]
pub struct Script {
    pub name: String,
    /// Its place among the instrument's script slots, empty slots counted:
    /// presets save their values by this place.
    pub slot: usize,
    pub dialect: Dialect,
    pub source: String,
    /// Saved persistent values in the dialect's own form (Lua: `widget=value`).
    pub saved: Vec<String>,
    /// Library data files the script loads (Kontakt `load_array(%x, 2)`:
    /// `data/x.nka`), by lowercase array name without its sigil. Lua: the
    /// modules `require` may load, by their path in the library.
    pub data: Vec<(String, Vec<u8>)>,
    /// MIDI controllers that move this script's controls.
    pub links: Vec<CcLink>,
    /// The folder of the resource container this script came with (the
    /// folder its `get_folder` resource-container kind reads), when the
    /// translator knows it: a multi's MIDI player keeps its own when folded
    /// into the synth.
    pub container: Option<std::path::PathBuf>,
    /// Folded in from a multi's MIDI player part: it runs in front of the
    /// instrument's own scripts, but its page belongs to that player's part,
    /// not to this instrument's performance view.
    pub player: bool,
    /// Optional 0-based MIDI channel filter when folded from a multi part (`None` = omni).
    pub midi_channel: Option<u8>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Dialect {
    Ksp,
    Lua,
}

/// Something the translator could not carry over, and how much it matters.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Diagnostic {
    pub impact: Impact,
    /// The feature, stable across files, for ranking gaps corpus-wide.
    pub feature: String,
    pub detail: String,
}

/// Stable support categories shared by the host, inspector and parity checks.
/// Match producer IDs exactly so "missing script file" cannot imply a compile failure.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DiagnosticKind {
    Sample,
    ScriptCompile,
    Asset,
    Other,
}

impl Diagnostic {
    #[must_use]
    pub fn kind(&self) -> DiagnosticKind {
        match self.feature.as_str() {
            "samples not found"
            | "sample file"
            | "sample-open"
            | "sample-load"
            | "missing sample"
            | "missing sample table entry"
            | "xml_missing_sample"
            | "xml_sample_error"
            | "ir.zone.sample_out_of_bounds"
            | "zone skipped (unresolved sample)"
            | "sample.missing"
            | "group reload" => DiagnosticKind::Sample,
            "script compile" | "script.compile" => DiagnosticKind::ScriptCompile,
            "missing script file"
            | "script linked file missing"
            | "script linked file unreadable"
            | "missing impulse response"
            | "impulse-open"
            | "missing impulse response table entry"
            | "missing picture"
            | "missing asset"
            | "missing file" => DiagnosticKind::Asset,
            _ => DiagnosticKind::Other,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Impact {
    /// Nothing audible.
    Cosmetic,
    /// Audible once a script opens what load leaves closed (an aux no send reaches).
    Latent,
    /// Sound differs (a missing effect, a wrong curve).
    Audible,
    /// Notes are missing or wrong.
    Broken,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_synced_rate_moves_along_the_note_ladder_and_stays_on_it() {
        // 2/3 of a beat is place 18; four places on is 1/4 (place 22).
        assert!((ladder_beats(0.666_666_7, 4.0) - 0.25).abs() < 1e-6);
        assert_eq!(ladder_beats(2.0, -40.0), 128.0);
        assert!((ladder_beats(1.0, 0.0) - 1.0).abs() < 1e-6);
    }

    #[test]
    fn keystream_delegates_to_custom_transform_and_redacts_debug() {
        struct OffsetXor(u8);
        impl ByteTransform for OffsetXor {
            fn apply(&self, offset: u64, bytes: &mut [u8]) {
                for (i, b) in bytes.iter_mut().enumerate() {
                    *b ^= self.0.wrapping_add((offset + i as u64) as u8);
                }
            }
        }

        let key = Keystream::new(Arc::new(OffsetXor(0x5a)));
        assert_eq!(format!("{key:?}"), "Keystream(..)");
        assert_eq!(key, key.clone());
        assert_ne!(key, Keystream::new(Arc::new(OffsetXor(0x5a))));

        let plain: Vec<u8> = (0..64u8).collect();
        let mut buf = plain.clone();
        key.apply(100, &mut buf);
        assert_ne!(buf, plain);
        key.apply(100, &mut buf);
        assert_eq!(buf, plain);
    }

    /// An effect travels by value through racks and commands: an effect kind
    /// that grows past this bound states its shared fields once instead.
    /// [`Strip`] (a compressor and a waveshaper, one slot) sets it: 24 bytes
    /// more per slot, against a second slot and its routing.
    #[test]
    fn an_effect_stays_small() {
        let size = std::mem::size_of::<Effect>();
        assert!(size <= 232, "ir::Effect is {size} bytes");
    }
}
