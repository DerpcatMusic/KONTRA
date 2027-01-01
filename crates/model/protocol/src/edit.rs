//! Hexagonal edit-command algebra, unified editor snapshot projection,
//! wait-free modulation telemetry, and non-destructive `.kontra.delta`
//! patch persistence.
//!
//! Kept strictly decoupled from `kontra-ir` and `kontra-engine` so `kontra-ui`
//! and `kontra-host` communicate through a single orthogonal contract.

use std::sync::Arc;
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};

use serde::{Deserialize, Serialize};

/// Current schema version for `.kontra.delta` overlay files.
pub const DELTA_SCHEMA_VERSION: u32 = 1;

/// Number of wait-free modulation telemetry lanes published for UI activity meters.
pub const MOD_TELEMETRY_SLOTS: usize = 64;

/// Number of wait-free FX gain-reduction telemetry lanes published for UI dynamics meters.
pub const FX_METER_SLOTS: usize = 64;

/// Which mode of the unified Editor Mode is active.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum EditorPillar {
    /// Complete signal-flow studio workbench (default).
    #[default]
    SignalFlow,
    /// Hierarchy tree, interactive mapping grid, wave/loop/slice & zone inspector.
    Components,
    /// Expanded multi-chain FX & Buses console.
    Processing,
    /// Full Modulation Matrix, envelopes, LFOs, and MPE expression curves.
    Modulation,
    /// Multi-slot script editor, live telemetry, diagnostics, and hot-reload.
    Scripting,
}

/// Which effect chain an FX slot belongs to.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum EditorRack {
    /// Inserts owned by `group`. The engine splits per-voice and summed stages.
    Group(usize),
    /// Instrument insert chain on the main mix.
    #[default]
    Inserts,
    /// Instrument send effects (slot `0..8`).
    Sends,
    /// Instrument master/main rack after sends.
    Main,
    /// Bus insert chain (IR bus index `0..N`, where `0` is main bus).
    Bus(usize),
}

/// Target address of an edit or selection across the universal hierarchy.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum EditScope {
    Part(u8),
    Group { part: u8, group: usize },
    Zone { part: u8, group: usize, zone: usize },
    Bus { part: u8, bus: usize },
    Rack { part: u8, rack: EditorRack },
    GraphNode { part: u8, node: u16 },
    Script { part: u8, slot: u8 },
}

/// Shared selection cursor driving all editor views in lockstep.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct EditorSelection {
    pub scope: EditScope,
    pub pillar: EditorPillar,
    /// When enabled, group-scoped edits apply to every group simultaneously.
    pub edit_all_groups: bool,
    /// Currently selected FX rack in the Rack FX module (`Inserts`/`Sends`/`Main`/`Bus`).
    pub active_rack: EditorRack,
    /// Selected slot index inside the Group Insert FX chain (`0..8`).
    pub group_fx_slot: u8,
    /// Selected slot index inside the shared Rack FX chain (`0..8`).
    pub rack_fx_slot: u8,
    /// Selected script slot (`0..5`).
    pub script_slot: u8,
}

impl Default for EditorSelection {
    fn default() -> Self {
        Self {
            scope: EditScope::Part(0),
            pillar: EditorPillar::SignalFlow,
            edit_all_groups: false,
            active_rack: EditorRack::Inserts,
            group_fx_slot: 0,
            rack_fx_slot: 0,
            script_slot: 0,
        }
    }
}

/// Playback loop mode for a sample zone (`EditOp::SetZoneLoop`).
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum LoopMode {
    /// No loop; plays through sample end and stops.
    #[default]
    Off,
    /// Loops forward from `start..end`.
    Forward,
    /// Loops alternating forward and backward (`ping-pong`) between `start..end`.
    PingPong,
    /// One-shot playback (ignores note-off, plays sample to end without looping).
    OneShot,
}

impl LoopMode {
    /// Converts a segmented UI control index (`0..=3`) to a [`LoopMode`].
    #[must_use]
    pub const fn from_index(index: usize) -> Self {
        match index {
            1 => Self::Forward,
            2 => Self::PingPong,
            3 => Self::OneShot,
            _ => Self::Off,
        }
    }

    /// Converts this [`LoopMode`] to a segmented UI control index (`0..=3`).
    #[must_use]
    pub const fn index(self) -> usize {
        match self {
            Self::Off => 0,
            Self::Forward => 1,
            Self::PingPong => 2,
            Self::OneShot => 3,
        }
    }
}

/// One atomic, invertible mutation across any loaded instrument.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum EditOp {
    // --- Instrument & Bus ---
    SetInstrumentMix {
        volume_db: f32,
        pan: f32,
        tune_semitones: f32,
    },
    SetBusMix {
        bus: usize,
        volume_db: f32,
        pan: f32,
    },
    SetBusMute {
        bus: usize,
        muted: bool,
    },
    SetBusSolo {
        bus: usize,
        solo: bool,
    },
    SetBusSend {
        bus: usize,
        send: u8,
        level_db: f32,
    },
    AddBus {
        name: String,
    },
    RemoveBus {
        bus: usize,
    },
    SetBusOutput {
        bus: usize,
        /// Output pair index `0..16` (`st.1`..`st.16`).
        output: u8,
    },

    // --- Group & Source ---
    AddGroup {
        name: String,
    },
    RemoveGroup {
        group: usize,
    },
    RenameGroup {
        group: usize,
        name: String,
    },
    SetGroupName {
        group: usize,
        name: String,
    },
    SetGroupMute {
        group: usize,
        muted: bool,
    },
    SetGroupSolo {
        group: usize,
        solo: bool,
    },
    SetGroupPurged {
        group: usize,
        purged: bool,
    },
    SetGroupGainPanTune {
        group: usize,
        volume_db: f32,
        pan: f32,
        tune_semitones: f32,
    },
    SetGroupSource {
        group: usize,
        keytrack: f32,
        speed: f32,
        bus: usize,
    },
    SetGroupEnvelope {
        group: usize,
        attack_ms: f32,
        hold_ms: f32,
        decay_ms: f32,
        sustain: f32,
        release_ms: f32,
    },
    AddModEnvelope {
        group: usize,
        attack_ms: f32,
        hold_ms: f32,
        decay_ms: f32,
        sustain: f32,
        release_ms: f32,
    },
    SetModEnvelope {
        group: usize,
        envelope: usize,
        attack_ms: f32,
        hold_ms: f32,
        decay_ms: f32,
        sustain: f32,
        release_ms: f32,
    },
    RemoveModEnvelope {
        group: usize,
        envelope: usize,
    },
    SetGroupLfo {
        group: usize,
        lfo: usize,
        wave: u8,
        rate_hz: f32,
        fade_ms: f32,
        phase: f32,
        free_clock: bool,
    },
    SetGroupLfoCurve {
        group: usize,
        lfo: usize,
        knots: Vec<EditorCurveKnot>,
    },
    AddLfo {
        group: usize,
        wave: u8,
        rate_hz: f32,
    },
    RemoveLfo {
        group: usize,
        lfo: usize,
    },

    // --- Zones & Mapping ---
    AddZone {
        group: usize,
        path: String,
        key_lo: u8,
        key_hi: u8,
        root: u8,
        vel_lo: u8,
        vel_hi: u8,
    },
    RemoveZone {
        group: usize,
        zone: usize,
    },
    SetZoneCrossfade {
        group: usize,
        zone: usize,
        key_in: u8,
        key_out: u8,
        vel_in: u8,
        vel_out: u8,
    },
    SetZoneSlice {
        group: usize,
        zone: usize,
        slices: Vec<u32>,
        /// Moves each slice that is new to the nearest zero crossing of the sample.
        #[serde(default)]
        zero_crossing_snap: bool,
    },
    SetZoneKeyRange {
        group: usize,
        zone: usize,
        lo: u8,
        hi: u8,
        root: u8,
    },
    SetZoneVelRange {
        group: usize,
        zone: usize,
        lo: u8,
        hi: u8,
    },
    SetZoneMix {
        group: usize,
        zone: usize,
        volume_db: f32,
        pan: f32,
        tune_semitones: f32,
        reverse: bool,
    },
    SetZoneLoop {
        group: usize,
        zone: usize,
        start: u32,
        end: u32,
        crossfade: u32,
        zero_crossing_snap: bool,
        #[serde(default)]
        mode: LoopMode,
    },
    SetZoneSampleStart {
        group: usize,
        zone: usize,
        start: u32,
        end: u32,
    },
    SetZonePurged {
        group: usize,
        zone: usize,
        purged: bool,
    },
    AutoMapZones {
        group: usize,
        paths: Vec<String>,
    },

    // --- Processing (FX Chains) ---
    SetEffectBypass {
        scope: EditScope,
        slot: u8,
        bypassed: bool,
    },
    SetEffectParam {
        scope: EditScope,
        slot: u8,
        param: u16,
        /// Normalized `0.0..=1.0` parameter value.
        value: f32,
    },
    /// Several parameters of one effect moved by one gesture (an EQ node moves its frequency and
    /// its gain), so that one undo step restores them all.
    SetEffectParams {
        scope: EditScope,
        slot: u8,
        /// `(param, normalized value)`.
        values: Vec<(u16, f32)>,
    },
    InsertEffect {
        scope: EditScope,
        slot: u8,
        effect_kind: String,
    },
    RemoveEffect {
        scope: EditScope,
        slot: u8,
    },
    MoveEffect {
        scope: EditScope,
        from: u8,
        to: u8,
    },

    // --- Modulation & MPE ---
    SetModRouteDepth {
        group: usize,
        route: usize,
        depth: f32,
    },
    SetModRouteBypass {
        group: usize,
        route: usize,
        bypassed: bool,
    },
    SetModRoute {
        group: usize,
        route: usize,
        source: String,
        target: String,
    },
    AddModRoute {
        group: usize,
        source: String,
        target: String,
        depth: f32,
    },
    RemoveModRoute {
        group: usize,
        route: usize,
    },
    SetMpeCurve {
        points: [f32; 5],
    },
    AddMacro {
        name: String,
        default_value: f32,
    },
    RemoveMacro {
        macro_index: usize,
    },
    BindMacro {
        macro_index: usize,
        target_id: String,
        min: f32,
        max: f32,
    },
    SetMacroValue {
        macro_index: usize,
        /// Normalized `0.0..=1.0` macro knob position.
        value: f32,
    },

    // --- Scripting ---
    SetScriptSource {
        slot: u8,
        source: String,
    },
    SetScriptLanguage {
        slot: u8,
        language: String,
    },
    SetScriptBypass {
        slot: u8,
        bypassed: bool,
    },
    RecompileScript {
        slot: u8,
    },
    PinOverride {
        scope: EditScope,
        param: u16,
        pinned: bool,
    },
}

impl EditOp {
    /// Short human-readable label for undo/redo menus and the delta inspector.
    #[must_use]
    pub fn label(&self) -> &'static str {
        match self {
            Self::SetInstrumentMix { .. } => "Instrument Mix",
            Self::SetBusMix { .. } => "Bus Mix",
            Self::SetBusMute { .. } => "Bus Mute",
            Self::SetBusSolo { .. } => "Bus Solo",
            Self::SetBusSend { .. } => "Bus Send",
            Self::AddBus { .. } => "Add Bus",
            Self::RemoveBus { .. } => "Remove Bus",
            Self::SetBusOutput { .. } => "Bus Output",
            Self::AddGroup { .. } => "Add Group",
            Self::RemoveGroup { .. } => "Remove Group",
            Self::RenameGroup { .. } | Self::SetGroupName { .. } => "Rename Group",
            Self::SetGroupMute { .. } => "Mute Group",
            Self::SetGroupSolo { .. } => "Solo Group",
            Self::SetGroupPurged { .. } => "Purge Group",
            Self::SetGroupGainPanTune { .. } => "Group Mix",
            Self::SetGroupSource { .. } => "Group Source",
            Self::SetGroupEnvelope { .. } => "Amp Envelope",
            Self::AddModEnvelope { .. } => "Add Mod Envelope",
            Self::SetModEnvelope { .. } => "Mod Envelope",
            Self::RemoveModEnvelope { .. } => "Remove Mod Envelope",
            Self::SetGroupLfo { .. } => "LFO",
            Self::SetGroupLfoCurve { .. } => "LFO Curve",
            Self::AddLfo { .. } => "Add LFO",
            Self::RemoveLfo { .. } => "Remove LFO",
            Self::AddZone { .. } => "Add Zone",
            Self::RemoveZone { .. } => "Remove Zone",
            Self::SetZoneCrossfade { .. } => "Zone Crossfade",
            Self::SetZoneSlice { .. } => "Zone Slices",
            Self::SetZoneKeyRange { .. } => "Zone Key Range",
            Self::SetZoneVelRange { .. } => "Zone Velocity",
            Self::SetZoneMix { .. } => "Zone Mix",
            Self::SetZoneLoop { .. } => "Zone Loop",
            Self::SetZoneSampleStart { .. } => "Sample Bounds",
            Self::SetZonePurged { .. } => "Purge Zone",
            Self::AutoMapZones { .. } => "Auto-Map Samples",
            Self::SetEffectBypass { .. } => "Bypass Effect",
            Self::SetEffectParam { .. } | Self::SetEffectParams { .. } => "Effect Parameter",
            Self::InsertEffect { .. } => "Insert Effect",
            Self::RemoveEffect { .. } => "Remove Effect",
            Self::MoveEffect { .. } => "Reorder Effect",
            Self::SetModRouteDepth { .. } => "Modulation Depth",
            Self::SetModRouteBypass { .. } => "Bypass Modulation",
            Self::SetModRoute { .. } => "Edit Modulation Route",
            Self::AddModRoute { .. } => "Add Modulation",
            Self::RemoveModRoute { .. } => "Remove Modulation",
            Self::SetMpeCurve { .. } => "MPE Curve",
            Self::AddMacro { .. } => "Add Macro",
            Self::RemoveMacro { .. } => "Remove Macro",
            Self::BindMacro { .. } => "Bind Macro",
            Self::SetMacroValue { .. } => "Macro Value",
            Self::SetScriptSource { .. } => "Edit Script",
            Self::SetScriptLanguage { .. } => "Script Language",
            Self::SetScriptBypass { .. } => "Bypass Script",
            Self::RecompileScript { .. } => "Compile Script",
            Self::PinOverride { .. } => "Pin Override",
        }
    }

    /// Whether this edit can execute on the lock-free RT parameter lane without
    /// rebuilding the audio-thread `Plan`.
    #[must_use]
    pub const fn is_rt_param_lane(&self) -> bool {
        matches!(
            self,
            Self::SetInstrumentMix { .. }
                | Self::SetBusMix { .. }
                | Self::SetBusMute { .. }
                | Self::SetBusSolo { .. }
                | Self::SetBusSend { .. }
                | Self::SetGroupMute { .. }
                | Self::SetGroupSolo { .. }
                | Self::SetGroupGainPanTune { .. }
                | Self::SetGroupSource { .. }
                | Self::SetGroupEnvelope { .. }
                | Self::SetGroupLfo { .. }
                | Self::SetGroupLfoCurve { .. }
                | Self::SetEffectBypass { .. }
                | Self::SetEffectParam { .. }
                | Self::SetEffectParams { .. }
                | Self::SetModRouteDepth { .. }
                | Self::SetModRouteBypass { .. }
                | Self::SetMpeCurve { .. }
                | Self::SetMacroValue { .. }
                | Self::SetScriptBypass { .. }
        )
    }
}

/// How a normalized `0..=1` control maps to the physical value the engine runs at. The host fills it
/// from the engine's own table, so a plot has no range of its own to disagree with.
#[derive(Debug, Default, Clone, Copy, PartialEq)]
pub enum EditorTaper {
    /// The normalized value is the physical one.
    #[default]
    Unit,
    Linear {
        lo: f32,
        hi: f32,
    },
    Log {
        lo: f32,
        hi: f32,
    },
}

impl EditorTaper {
    /// The physical value at `norm`.
    #[must_use]
    pub fn phys(self, norm: f32) -> f32 {
        let n = norm.clamp(0.0, 1.0);
        match self {
            Self::Unit => n,
            Self::Linear { lo, hi } => lo + n * (hi - lo),
            Self::Log { lo, hi } => lo * (hi / lo).powf(n),
        }
    }

    /// The normalized value of `phys`, held in `0..=1`.
    #[must_use]
    pub fn norm(self, phys: f32) -> f32 {
        let n = match self {
            Self::Unit => phys,
            Self::Linear { lo, hi } => (phys - lo) / (hi - lo),
            Self::Log { lo, hi } => (phys.max(f32::MIN_POSITIVE) / lo).ln() / (hi / lo).ln(),
        };
        if n.is_finite() {
            n.clamp(0.0, 1.0)
        } else {
            0.0
        }
    }

    /// The taper of parameter `id` of the effect `kind`, for those an editor plots; [`Self::Unit`]
    /// for all others. A reading that comes without its taper (the mixer's) takes it from here; the
    /// host's tests hold this list to the engine's.
    #[must_use]
    pub fn standard(kind: &str, id: u16) -> Self {
        let lin = |lo, hi| Self::Linear { lo, hi };
        let log = |lo, hi| Self::Log { lo, hi };
        let (hz, gain) = (log(20.0, 20_000.0), lin(-24.0, 24.0));
        match (kind, id) {
            ("EQ", 0..=11) => match id % 3 {
                0 => hz,
                1 => gain,
                _ => log(0.3, 12.0),
            },
            ("Console EQ", 0..=7) => {
                if id.is_multiple_of(2) {
                    hz
                } else {
                    gain
                }
            }
            ("Console EQ", 8) => log(20.0, 2_000.0),
            ("Console EQ", 9) => log(1_000.0, 20_000.0),
            ("Filter", 0) => hz,
            ("Filter", 1) => log(0.5, 24.0),
            ("Compressor" | "Channel Strip", 0) => lin(-60.0, 0.0),
            ("Compressor" | "Channel Strip", 1) => log(1.0, 20.0),
            ("Compressor" | "Channel Strip", 4) => lin(0.0, 24.0),
            ("Compressor" | "Channel Strip", 5) => lin(-12.0, 24.0),
            ("Limiter", 0) => lin(0.0, 24.0),
            ("Limiter", 1) => lin(-24.0, 0.0),
            ("Gate", 0 | 1) => lin(-90.0, 0.0),
            ("Transient", 0 | 1) => lin(-1.0, 1.0),
            ("Reverb", 0) => log(100.0, 20_000.0),
            ("Reverb", 2) => lin(0.0, 250.0),
            ("Delay", 0) | ("Dual Delay", 0 | 1) => log(1.0, 2_000.0),
            ("Delay", 1) | ("Dual Delay", 2 | 3) => lin(0.0, 0.98),
            ("Stereo", 0) => lin(0.0, 2.0),
            ("Stereo", 1) => lin(-1.0, 1.0),
            ("Multiband Comp", 0) => log(40.0, 1_000.0),
            ("Multiband Comp", 1) => log(1_000.0, 16_000.0),
            ("Multiband Comp", 2..=4) => lin(-60.0, 0.0),
            ("Multiband Comp", 5..=7) => lin(-18.0, 18.0),
            _ => Self::Unit,
        }
    }

    /// The physical values at `0` and at `1`.
    #[must_use]
    pub fn range(self) -> (f32, f32) {
        (self.phys(0.0), self.phys(1.0))
    }
}

/// The rate a response is drawn at. An engine at another rate differs only near its Nyquist.
pub const RESPONSE_RATE: f64 = 48_000.0;

/// `|b0 + b1 z⁻¹ + b2 z⁻²| / |a0 + a1 z⁻¹ + a2 z⁻²|` in dB at `hz`.
fn section_db(c: [f64; 6], hz: f64) -> f64 {
    let (s1, c1) = (std::f64::consts::TAU * hz / RESPONSE_RATE).sin_cos();
    let (s2, c2) = (2.0 * s1 * c1, c1 * c1 - s1 * s1);
    let power = |a: f64, b: f64, c: f64| {
        let (re, im) = (a + b * c1 + c * c2, b * s1 + c * s2);
        re * re + im * im
    };
    let [b0, b1, b2, a0, a1, a2] = c;
    10.0 * (power(b0, b1, b2).max(1e-24) / power(a0, a1, a2).max(1e-24)).log10()
}

fn held_hz(hz: f32) -> f64 {
    f64::from(hz).clamp(1.0, 0.49 * RESPONSE_RATE)
}

/// What one band of an equalizer does.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub enum EditorBandShape {
    #[default]
    Bell,
    LowShelf,
    HighShelf,
    HighPass,
    LowPass,
}

impl EditorBandShape {
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Bell => "Bell",
            Self::LowShelf => "Low shelf",
            Self::HighShelf => "High shelf",
            Self::HighPass => "High pass",
            Self::LowPass => "Low pass",
        }
    }

    /// Whether the band has a gain: a pass filter has none.
    #[must_use]
    pub const fn has_gain(self) -> bool {
        !matches!(self, Self::HighPass | Self::LowPass)
    }

    /// What a band of this shape at `hz`, `q` and `gain_db` does to a tone at `at`, in dB: the
    /// cookbook sections the engine runs.
    #[must_use]
    pub fn response_db(self, hz: f32, q: f32, gain_db: f32, at: f64) -> f64 {
        let (sin, cos) = (std::f64::consts::TAU * held_hz(hz) / RESPONSE_RATE).sin_cos();
        let q = f64::from(q);
        let a = 10f64.powf(f64::from(gain_db) / 40.0);
        let bell = sin / (2.0 * q.clamp(1e-3, 100.0));
        let c = match self {
            Self::Bell => [
                1.0 + bell * a,
                -2.0 * cos,
                1.0 - bell * a,
                1.0 + bell / a,
                -2.0 * cos,
                1.0 - bell / a,
            ],
            Self::LowPass => {
                let b = (1.0 - cos) / 2.0;
                [b, 2.0 * b, b, 1.0 + bell, -2.0 * cos, 1.0 - bell]
            }
            Self::HighPass => {
                let b = f64::midpoint(1.0, cos);
                [b, -2.0 * b, b, 1.0 + bell, -2.0 * cos, 1.0 - bell]
            }
            Self::LowShelf | Self::HighShelf => {
                // `q` is a shelf's slope.
                let slope = q.clamp(0.01, 1.0);
                let alpha = sin / 2.0 * ((a + 1.0 / a) * (1.0 / slope - 1.0) + 2.0).sqrt();
                // The high shelf is the low one mirrored about a quarter of the rate.
                let m = if self == Self::LowShelf { 1.0 } else { -1.0 };
                let (up, down, r) = (a + 1.0, a - 1.0, 2.0 * a.sqrt() * alpha);
                let k = m * cos;
                [
                    a * (up - down * k + r),
                    m * 2.0 * a * (down - up * k),
                    a * (up - down * k - r),
                    up + down * k + r,
                    m * -2.0 * (down + up * k),
                    up + down * k - r,
                ]
            }
        };
        section_db(c, at)
    }
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub enum EditorPass {
    #[default]
    Low,
    High,
    Band,
    Notch,
}

impl EditorPass {
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Low => "Low pass",
            Self::High => "High pass",
            Self::Band => "Band pass",
            Self::Notch => "Notch",
        }
    }
}

/// The parts of a filter its knobs do not show.
#[derive(Debug, Default, Clone, Copy, PartialEq)]
pub struct EditorFilterShape {
    pub pass: EditorPass,
    /// Two-pole sections in series; 0 is a single pole.
    pub stages: u8,
    /// `1/Q` of each section. The resonance control sets the last and scales the others with it.
    pub damping: [f32; 3],
    /// A band-pass whose level holds over the resonance.
    pub band_2v1: bool,
}

impl EditorFilterShape {
    /// `6 dB` per pole and octave.
    #[must_use]
    pub const fn poles(self) -> u8 {
        if self.stages == 0 { 1 } else { self.stages * 2 }
    }

    /// What the filter at cutoff `hz` and resonance `q` does to a tone at `at`, in dB, without its
    /// output gain.
    #[must_use]
    pub fn response_db(self, hz: f32, q: f32, at: f64) -> f64 {
        let g = (std::f64::consts::PI * held_hz(hz) / RESPONSE_RATE).tan();
        if self.stages == 0 {
            let [b0, b1] = if self.pass == EditorPass::High {
                [1.0, -1.0]
            } else {
                [g, g]
            };
            return section_db([b0, b1, 0.0, 1.0 + g, g - 1.0, 0.0], at);
        }
        let stages = usize::from(self.stages.min(3));
        let last = self.damping.get(stages - 1).copied().unwrap_or(1.0);
        let scale = f64::from(1.0 / q.max(1e-3)) / f64::from(last.max(1e-6));
        let gg = g * g;
        let mut db = 0.0;
        for (i, &k) in self.damping.iter().take(stages).enumerate() {
            let k = (f64::from(k) * scale).clamp(0.02, 2.0);
            let [b2, b1, b0] = match self.pass {
                EditorPass::Low => [0.0, 0.0, 1.0],
                EditorPass::High => [1.0, 0.0, 0.0],
                EditorPass::Band => [0.0, 1.0, 0.0],
                EditorPass::Notch => [1.0, 0.0, 1.0],
            };
            db += section_db(
                [
                    b2 + b1 * g + b0 * gg,
                    2.0 * (b0 * gg - b2),
                    b2 - b1 * g + b0 * gg,
                    1.0 + k * g + gg,
                    2.0 * (gg - 1.0),
                    1.0 - k * g + gg,
                ],
                at,
            );
            if self.pass == EditorPass::Band {
                if self.band_2v1 {
                    db += 20.0 * 2f64.log10();
                } else if i > 0 {
                    db += 20.0 * k.log10();
                }
            }
        }
        db
    }
}

/// What an effect does that its parameters alone do not say, for an editor to draw.
#[derive(Debug, Default, Clone, PartialEq)]
pub enum EditorShape {
    #[default]
    Plain,
    Filter(EditorFilterShape),
    /// One shape per band, in the order of the parameters.
    Eq([EditorBandShape; 4]),
    /// Output level over input level, each `0..=1` of full scale, at even steps from silence.
    Transfer(Arc<[f32]>),
}

impl EditorShape {
    /// The shape of a new unit of `kind`, as the effect list makes it. Nothing on the console changes
    /// it afterwards.
    #[must_use]
    pub fn standard(kind: &str) -> Self {
        match kind {
            "EQ" | "Console EQ" => Self::Eq([EditorBandShape::Bell; 4]),
            _ => Self::Plain,
        }
    }
}

/// The zones whose waveform the editor shows now. The host computes the peaks of these and of no
/// other, so an instrument of many thousand zones opens at once.
///
/// Every clone shares one list, and all lists are equal: asking does not change a snapshot.
#[derive(Clone, Default)]
pub struct PeakWants(Arc<std::sync::Mutex<(Vec<usize>, Option<usize>)>>);

impl PeakWants {
    /// Replaces the wanted zones by the ones drawn in this frame. `open` is the one drawn large, whose
    /// peaks are read in full detail.
    pub fn show(&self, zones: impl IntoIterator<Item = usize>, open: Option<usize>) {
        let mut wanted = self
            .0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        wanted.0.clear();
        wanted.0.extend(zones);
        wanted.1 = open;
    }

    /// The zones of the last [`Self::show`], and the open one.
    #[must_use]
    pub fn wanted(&self) -> (Vec<usize>, Option<usize>) {
        self.0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    }
}

impl PartialEq for PeakWants {
    fn eq(&self, _: &Self) -> bool {
        true
    }
}

impl std::fmt::Debug for PeakWants {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_tuple("PeakWants").field(&self.wanted()).finish()
    }
}

/// One live editable parameter on a DSP effect slot.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct EditorParam {
    pub id: u16,
    pub name: String,
    /// Normalized `0.0..=1.0` knob value.
    pub norm: f32,
    /// Normalized default value for double-click reset.
    pub default_norm: f32,
    /// Formatted physical readout (e.g. `"1.24 kHz"`, `"-6.0 dB"`, `"45 ms"`).
    pub display: String,
    pub pinned: bool,
    /// The physical value behind `display`, in its unit (Hz, dB, ms, a share).
    pub phys: f32,
    /// How `norm` maps to `phys`.
    pub taper: EditorTaper,
}

/// Amplitude AHDSR envelope snapshot for a group.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct EditorEnvelope {
    pub attack_ms: f32,
    pub hold_ms: f32,
    pub decay_ms: f32,
    pub sustain: f32,
    pub release_ms: f32,
}

impl Default for EditorEnvelope {
    fn default() -> Self {
        Self {
            attack_ms: 0.0,
            hold_ms: 0.0,
            decay_ms: 250.0,
            sustain: 1.0,
            release_ms: 150.0,
        }
    }
}

/// One MSEG curve control point transferred between UI and host.
///
/// Matches `morf_kit_curve::Knot` coordinates 1:1 (`x` in `0.0..=1.0`,
/// unipolar `y` in `0.0..=1.0`, `tension` in `-1.0..=1.0`, and `mode`:
/// `0 = Linear`, `1 = Smooth`, `2 = SCurve`, `3 = Hold`, `4 = Step`).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct EditorCurveKnot {
    pub x: f32,
    pub y: f32,
    pub tension: f32,
    pub mode: u8,
}

impl Default for EditorCurveKnot {
    fn default() -> Self {
        Self {
            x: 0.0,
            y: 0.5,
            tension: 0.0,
            mode: 1,
        }
    }
}

/// Default Sine preset knots in normalized `0.0..=1.0` editor space.
#[must_use]
pub fn default_sine_curve_knots() -> Vec<EditorCurveKnot> {
    vec![
        EditorCurveKnot {
            x: 0.0,
            y: 0.5,
            tension: 0.0,
            mode: 2,
        },
        EditorCurveKnot {
            x: 0.25,
            y: 1.0,
            tension: 0.0,
            mode: 2,
        },
        EditorCurveKnot {
            x: 0.75,
            y: 0.0,
            tension: 0.0,
            mode: 2,
        },
        EditorCurveKnot {
            x: 1.0,
            y: 0.5,
            tension: 0.0,
            mode: 2,
        },
    ]
}

/// LFO snapshot for a group modulator.
#[derive(Debug, Clone, PartialEq)]
pub struct EditorLfo {
    pub index: usize,
    pub wave: u8,
    pub wave_name: String,
    pub rate_hz: f32,
    pub fade_ms: f32,
    pub phase: f32,
    pub free_clock: bool,
    pub synced: bool,
    pub curve: Vec<EditorCurveKnot>,
}

impl Default for EditorLfo {
    fn default() -> Self {
        Self {
            index: 0,
            wave: 0,
            wave_name: "Sine".to_owned(),
            rate_hz: 2.0,
            fade_ms: 0.0,
            phase: 0.0,
            free_clock: false,
            synced: false,
            curve: default_sine_curve_knots(),
        }
    }
}

/// Bus entry in the typed `EditorSnapshot` hierarchy.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct EditorBus {
    pub index: usize,
    pub name: String,
    pub volume_db: f32,
    pub pan: f32,
    pub muted: bool,
    pub solo: bool,
    /// Multi-out destination pair `0..16` (`st.1`..`st.16`).
    pub output: u8,
    /// Send slot, destination bus index, destination label and level in dB.
    pub sends: Vec<(u8, usize, String, f32)>,
}

/// Modulation envelope entry (`Group::envelopes[index]`) in [`EditorGroup`].
#[derive(Debug, Default, Clone, PartialEq)]
pub struct EditorModEnvelope {
    pub index: usize,
    pub envelope: EditorEnvelope,
    /// Whether this envelope is a standard 4-stage AHDSR editable in the Mod tab.
    /// Non-AHDSR envelopes (DBD, multi-stage Flex, looped) are marked `false` so
    /// the UI renders an explicit read-only state instead of flattening them.
    pub editable_ahdsr: bool,
    /// Human-readable kind label (`"AHDSR"`, `"DBD"`, `"Looped"`, `"Flex (N pts)"`).
    pub kind_label: String,
}

/// Group entry in the typed `EditorSnapshot` hierarchy.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct EditorGroup {
    /// Prepared per-voice units in the eight editable insert slots.
    pub voice_inserts: u8,
    /// Slots processed on the group sum, including shared filters.
    pub sum_inserts: u8,
    pub index: usize,
    pub name: String,
    pub zone_count: usize,
    pub active_voices: u16,
    pub bus: usize,
    pub source_mode: String,
    pub keytrack: f32,
    pub speed: f32,
    pub muted: bool,
    pub solo: bool,
    pub purged: bool,
    pub volume_db: f32,
    pub pan: f32,
    pub tune_semitones: f32,
    pub start_rule_summary: String,
    pub fired_last_note: bool,
    pub ram_bytes: u64,
    pub envelope: EditorEnvelope,
    pub mod_envelopes: Vec<EditorModEnvelope>,
    pub lfos: Vec<EditorLfo>,
}

/// Zone entry in the typed `EditorSnapshot`.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct EditorZone {
    pub group: usize,
    pub index: usize,
    pub sample_name: String,
    pub key_lo: u8,
    pub key_hi: u8,
    pub vel_lo: u8,
    pub vel_hi: u8,
    pub root: u8,
    pub volume_db: f32,
    pub pan: f32,
    pub tune_semitones: f32,
    pub reverse: bool,
    pub start: u32,
    pub end: u32,
    pub loop_start: u32,
    pub loop_end: u32,
    pub loop_crossfade: u32,
    pub loop_mode: LoopMode,
    pub purged: bool,
    /// `(key_in, key_out, vel_in, vel_out)` crossfade spans in semitones / velocity units.
    pub crossfade: (u8, u8, u8, u8),
    /// Slice marker frame offsets inside the sample.
    pub slices: Vec<u32>,
    /// The least and the greatest value in each of equal parts of the whole sample; empty until the
    /// zone was shown ([`PeakWants`]) and its sample read.
    pub peaks: Arc<[[f32; 2]]>,
    /// The sample's rate in Hz and its length in frames; 0 where unknown.
    pub sample_rate: u32,
    pub frames: u32,
}

/// One target binding driven by an [`EditorMacro`].
#[derive(Debug, Default, Clone, PartialEq, Serialize, Deserialize)]
pub struct EditorMacroBinding {
    pub target_id: String,
    pub min: f32,
    pub max: f32,
}

/// Authorable performance macro exposed to the editor and DAW automation.
#[derive(Debug, Default, Clone, PartialEq, Serialize, Deserialize)]
pub struct EditorMacro {
    pub index: usize,
    pub name: String,
    pub value: f32,
    pub default_value: f32,
    pub bindings: Vec<EditorMacroBinding>,
}

/// Effect slot entry in the typed `EditorSnapshot`.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct EditorEffectSlot {
    pub rack: EditorRack,
    pub slot: u8,
    pub kind: String,
    pub empty: bool,
    pub bypassed: bool,
    pub params: Vec<EditorParam>,
    pub shape: EditorShape,
}

/// Modulation route entry in the typed `EditorSnapshot`.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct EditorModRoute {
    pub index: usize,
    pub group: usize,
    pub source: String,
    pub target: String,
    pub depth: f32,
    pub bypassed: bool,
    pub telemetry_slot: Option<usize>,
    pub script_driven: bool,
}

/// Script slot entry in the typed `EditorSnapshot`.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct EditorScriptSlot {
    pub slot: u8,
    pub name: String,
    pub language: String,
    pub bypassed: bool,
    pub runs: u32,
    pub faults: u32,
    pub last_message: String,
    pub source: String,
    pub diagnostics: Vec<(u32, String)>,
    pub cpu_us: f32,
}

/// Compact, typed, read-only snapshot projected from the live engine & canonical
/// plan for the unified Editor Mode UI.
#[derive(Debug, Clone, PartialEq)]
pub struct EditorSnapshot {
    pub part: u8,
    pub library_name: String,
    pub format_tag: String,
    pub active_voices: u32,
    pub instrument_volume_db: f32,
    pub instrument_pan: f32,
    pub instrument_tune_semitones: f32,
    pub buses: Vec<EditorBus>,
    pub groups: Vec<EditorGroup>,
    pub zones: Vec<EditorZone>,
    /// Where the editor says which waveforms it shows.
    pub peak_wants: PeakWants,
    pub effects: Vec<EditorEffectSlot>,
    /// All effect kinds available to insert/swap into any slot.
    pub available_effects: Vec<String>,
    pub mod_routes: Vec<EditorModRoute>,
    pub macros: Vec<EditorMacro>,
    pub scripts: Vec<EditorScriptSlot>,
    pub mpe_curve: [f32; 5],
    pub can_undo: bool,
    pub can_redo: bool,
    pub undo_label: String,
    pub redo_label: String,
    pub ab_original: bool,
    pub delta_count: usize,
    /// `true` once the current edit state has been persisted via `SaveDelta`
    /// (cleared automatically on any subsequent edit, undo, or redo).
    pub delta_saved: bool,
    pub override_count: usize,
    pub ram_bytes: u64,
    pub disk_bytes: u64,
    /// Monotonic revision bumped whenever live engine or script state changes.
    pub revision: u64,
}

impl Default for EditorSnapshot {
    fn default() -> Self {
        Self {
            part: 0,
            library_name: String::new(),
            format_tag: String::new(),
            active_voices: 0,
            instrument_volume_db: 0.0,
            instrument_pan: 0.0,
            instrument_tune_semitones: 0.0,
            buses: Vec::new(),
            groups: Vec::new(),
            zones: Vec::new(),
            peak_wants: PeakWants::default(),
            effects: Vec::new(),
            available_effects: Vec::new(),
            mod_routes: Vec::new(),
            macros: Vec::new(),
            scripts: Vec::new(),
            mpe_curve: [0.0, 0.25, 0.5, 0.75, 1.0],
            can_undo: false,
            can_redo: false,
            undo_label: String::new(),
            redo_label: String::new(),
            ab_original: false,
            delta_count: 0,
            delta_saved: false,
            override_count: 0,
            ram_bytes: 0,
            disk_bytes: 0,
            revision: 0,
        }
    }
}

/// Wait-free modulation activity telemetry shared between audio and UI threads.
/// UI polls only when `active_voices() > 0` so idle rendering stays at 0 Hz.
pub struct ModTelemetry {
    offsets: [AtomicU32; MOD_TELEMETRY_SLOTS],
    active_voices: AtomicU32,
}

impl Default for ModTelemetry {
    fn default() -> Self {
        Self::new()
    }
}

impl ModTelemetry {
    /// Zero-initialized telemetry bank.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            offsets: [const { AtomicU32::new(0) }; MOD_TELEMETRY_SLOTS],
            active_voices: AtomicU32::new(0),
        }
    }

    /// Audio-thread write of a modulation route's current normalized offset (`-1..=1`).
    pub fn write(&self, slot: usize, value: f32) {
        if let Some(cell) = self.offsets.get(slot) {
            cell.store(value.clamp(-1.0, 1.0).to_bits(), Ordering::Relaxed);
        }
    }

    /// Audio-thread update of active voice count (0 enables 0 Hz idle sleep in UI).
    pub fn set_active_voices(&self, voices: u32) {
        self.active_voices.store(voices, Ordering::Relaxed);
    }

    /// UI-thread wait-free read of a slot's current modulation offset.
    #[must_use]
    pub fn read(&self, slot: usize) -> f32 {
        self.offsets
            .get(slot)
            .map_or(0.0, |c| f32::from_bits(c.load(Ordering::Relaxed)))
    }

    /// UI-thread wait-free read of active voice count.
    #[must_use]
    pub fn active_voices(&self) -> u32 {
        self.active_voices.load(Ordering::Relaxed)
    }
}

/// Live gain-reduction telemetry sample for one FX slot (`<= 0.0 dB`, `0.0` at rest).
#[derive(Debug, Default, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct EffectMeterSample {
    pub rack: EditorRack,
    pub slot: u8,
    /// Peak/broadband gain reduction in dB (`<= 0.0`, `0.0` when idle or non-dynamics).
    #[serde(default)]
    pub gain_reduction_db: f32,
    /// Per-band gain reduction in dB (`[low, mid, high]`, `<= 0.0`) for multiband dynamics.
    #[serde(default)]
    pub band_gr_db: [f32; 3],
    /// True when `band_gr_db` carries live 3-band telemetry (e.g. `MultibandComp`).
    #[serde(default)]
    pub has_bands: bool,
}

/// Wait-free FX gain-reduction telemetry bank shared between audio and UI threads.
///
/// Mirrors [`ModTelemetry`]: audio thread publishes clamped signed dB values
/// (`-96.0..=0.0`) with zero allocations and relaxed atomics; UI reads without locks.
pub struct FxMeterTelemetry {
    gr_db: [AtomicU32; FX_METER_SLOTS],
    band_gr_db: [[AtomicU32; 3]; FX_METER_SLOTS],
    has_bands_mask: AtomicU64,
}

impl Default for FxMeterTelemetry {
    fn default() -> Self {
        Self::new()
    }
}

impl FxMeterTelemetry {
    /// Zero-initialized (`0.0 dB` at rest) FX telemetry bank.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            gr_db: [const { AtomicU32::new(0) }; FX_METER_SLOTS],
            band_gr_db: [const { [AtomicU32::new(0), AtomicU32::new(0), AtomicU32::new(0)] };
                FX_METER_SLOTS],
            has_bands_mask: AtomicU64::new(0),
        }
    }

    #[inline]
    fn sanitize_gr(db: f32) -> f32 {
        if db.is_finite() {
            db.clamp(-96.0, 0.0)
        } else {
            0.0
        }
    }

    /// Audio-thread wait-free write of broadband gain reduction (`<= 0.0 dB`) for `slot`.
    pub fn write(&self, slot: usize, gr_db: f32) {
        if let Some(cell) = self.gr_db.get(slot) {
            cell.store(Self::sanitize_gr(gr_db).to_bits(), Ordering::Relaxed);
            if slot < 64 {
                self.has_bands_mask
                    .fetch_and(!(1u64 << slot), Ordering::Relaxed);
            }
        }
    }

    /// Audio-thread wait-free write of broadband + 3-band gain reduction (`<= 0.0 dB`) for `slot`.
    pub fn write_bands(&self, slot: usize, gr_db: f32, bands_db: [f32; 3]) {
        if let (Some(cell), Some(bcells)) = (self.gr_db.get(slot), self.band_gr_db.get(slot)) {
            cell.store(Self::sanitize_gr(gr_db).to_bits(), Ordering::Relaxed);
            for (dst, &val) in bcells.iter().zip(bands_db.iter()) {
                dst.store(Self::sanitize_gr(val).to_bits(), Ordering::Relaxed);
            }
            if slot < 64 {
                self.has_bands_mask
                    .fetch_or(1u64 << slot, Ordering::Relaxed);
            }
        }
    }

    /// UI-thread wait-free read of broadband gain reduction in dB (`<= 0.0`).
    #[must_use]
    pub fn read(&self, slot: usize) -> f32 {
        self.gr_db
            .get(slot)
            .map_or(0.0, |c| f32::from_bits(c.load(Ordering::Relaxed)))
    }

    /// UI-thread wait-free read of 3-band gain reduction in dB (`[low, mid, high]`, `<= 0.0`).
    #[must_use]
    pub fn read_bands(&self, slot: usize) -> [f32; 3] {
        self.band_gr_db.get(slot).map_or([0.0; 3], |b| {
            [
                f32::from_bits(b[0].load(Ordering::Relaxed)),
                f32::from_bits(b[1].load(Ordering::Relaxed)),
                f32::from_bits(b[2].load(Ordering::Relaxed)),
            ]
        })
    }

    /// True if `slot` was last written with 3-band telemetry via [`Self::write_bands`].
    #[must_use]
    pub fn has_bands(&self, slot: usize) -> bool {
        slot < 64 && (self.has_bands_mask.load(Ordering::Relaxed) & (1u64 << slot)) != 0
    }
}

/// Non-destructive `.kontra.delta` overlay file replayed onto any base library
/// without mutating read-only files.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DeltaPatch {
    pub schema_version: u32,
    pub base_path: String,
    pub base_hash: String,
    pub ops: Vec<EditOp>,
}

impl DeltaPatch {
    /// Creates a new delta patch at the current schema version.
    #[must_use]
    pub fn new(
        base_path: impl Into<String>,
        base_hash: impl Into<String>,
        ops: Vec<EditOp>,
    ) -> Self {
        Self {
            schema_version: DELTA_SCHEMA_VERSION,
            base_path: base_path.into(),
            base_hash: base_hash.into(),
            ops,
        }
    }

    /// Serializes the delta overlay to human-readable TOML.
    ///
    /// # Errors
    /// Returns a TOML serialization error if encoding fails.
    pub fn to_toml(&self) -> Result<String, toml::ser::Error> {
        toml::to_string_pretty(self)
    }

    /// Parses a `.kontra.delta` TOML overlay.
    ///
    /// # Errors
    /// Returns a TOML deserialization error if parsing fails.
    pub fn from_toml(text: &str) -> Result<Self, toml::de::Error> {
        toml::from_str(text)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn delta_patch_toml_roundtrip_preserves_all_pillars() {
        let patch = DeltaPatch::new(
            "libraries/strings/violin.nki",
            "sha256:abc123",
            vec![
                EditOp::SetZoneKeyRange {
                    group: 0,
                    zone: 2,
                    lo: 48,
                    hi: 72,
                    root: 60,
                },
                EditOp::SetModRouteDepth {
                    group: 0,
                    route: 1,
                    depth: 0.65,
                },
                EditOp::SetScriptBypass {
                    slot: 0,
                    bypassed: true,
                },
            ],
        );
        let text = patch.to_toml().expect("serialize delta");
        let parsed = DeltaPatch::from_toml(&text).expect("parse delta");
        assert_eq!(parsed, patch);
        assert!(parsed.ops.get(1).is_some_and(EditOp::is_rt_param_lane));
        assert!(!parsed.ops.first().is_some_and(EditOp::is_rt_param_lane));
    }

    #[test]
    fn modulation_envelope_route_and_macro_ops_roundtrip_through_delta_toml() {
        let patch = DeltaPatch::new(
            "/libs/synth.nki",
            "hash-mod",
            vec![
                EditOp::AddModEnvelope {
                    group: 0,
                    attack_ms: 12.0,
                    hold_ms: 5.0,
                    decay_ms: 280.0,
                    sustain: 0.25,
                    release_ms: 190.0,
                },
                EditOp::SetModEnvelope {
                    group: 0,
                    envelope: 1,
                    attack_ms: 20.0,
                    hold_ms: 0.0,
                    decay_ms: 400.0,
                    sustain: 0.5,
                    release_ms: 250.0,
                },
                EditOp::SetModRoute {
                    group: 0,
                    route: 0,
                    source: "Envelope 2".to_owned(),
                    target: "Filter Cutoff".to_owned(),
                },
                EditOp::RemoveModEnvelope {
                    group: 0,
                    envelope: 1,
                },
                EditOp::RemoveMacro { macro_index: 0 },
            ],
        );
        let text = patch.to_toml().expect("serialize mod delta");
        let parsed = DeltaPatch::from_toml(&text).expect("parse mod delta");
        assert_eq!(parsed, patch);
        assert!(parsed.ops.iter().all(|op| !op.is_rt_param_lane()));
        assert_eq!(parsed.ops[0].label(), "Add Mod Envelope");
        assert_eq!(parsed.ops[1].label(), "Mod Envelope");
        assert_eq!(parsed.ops[2].label(), "Edit Modulation Route");
        assert_eq!(parsed.ops[3].label(), "Remove Mod Envelope");
        assert_eq!(parsed.ops[4].label(), "Remove Macro");
    }

    #[test]
    fn mod_telemetry_clamps_and_stays_lock_free() {
        let tel = ModTelemetry::new();
        assert_eq!(tel.active_voices(), 0);
        tel.set_active_voices(12);
        tel.write(3, 1.8);
        tel.write(4, -0.4);
        assert_eq!(tel.active_voices(), 12);
        assert!((tel.read(3) - 1.0).abs() < 1e-6);
        assert!((tel.read(4) + 0.4).abs() < 1e-6);
        assert_eq!(tel.read(MOD_TELEMETRY_SLOTS + 5), 0.0);
    }

    #[test]
    fn fx_meter_telemetry_clamps_tracks_bands_and_serde_defaults_compatibly() {
        let tel = FxMeterTelemetry::new();
        assert_eq!(tel.read(0), 0.0);
        assert!(!tel.has_bands(0));

        tel.write(2, -12.5);
        assert!((tel.read(2) + 12.5).abs() < 1e-6);
        assert!(!tel.has_bands(2));

        // Positive or NaN values clamp cleanly to 0.0 dB; deep values clamp to -96.0 dB.
        tel.write(3, 4.0);
        assert_eq!(tel.read(3), 0.0);
        tel.write(4, f32::NAN);
        assert_eq!(tel.read(4), 0.0);
        tel.write(5, -240.0);
        assert!((tel.read(5) + 96.0).abs() < 1e-6);

        tel.write_bands(6, -9.0, [-3.0, -9.0, -1.5]);
        assert!(tel.has_bands(6));
        assert!((tel.read(6) + 9.0).abs() < 1e-6);
        assert_eq!(tel.read_bands(6), [-3.0, -9.0, -1.5]);
        assert_eq!(tel.read(FX_METER_SLOTS + 1), 0.0);

        // Minimal EffectMeterSample deserializes with 0.0 dB / has_bands = false defaults.
        let minimal = "rack = \"Inserts\"\nslot = 1\n";
        let sample: EffectMeterSample = toml::from_str(minimal).expect("parse minimal sample");
        assert_eq!(sample.rack, EditorRack::Inserts);
        assert_eq!(sample.slot, 1);
        assert_eq!(sample.gain_reduction_db, 0.0);
        assert_eq!(sample.band_gr_db, [0.0; 3]);
        assert!(!sample.has_bands);
    }
}
