//! Hexagonal edit-command algebra, unified editor snapshot projection,
//! wait-free modulation telemetry, and non-destructive `.kontra.delta`
//! patch persistence.
//!
//! Kept strictly decoupled from `kontra-ir` and `kontra-engine` so `kontra-ui`
//! and `kontra-host` communicate through a single orthogonal contract.

use std::sync::atomic::{AtomicU32, Ordering};

use serde::{Deserialize, Serialize};

/// Current schema version for `.kontra.delta` overlay files.
pub const DELTA_SCHEMA_VERSION: u32 = 1;

/// Number of wait-free modulation telemetry lanes published for UI activity meters.
pub const MOD_TELEMETRY_SLOTS: usize = 64;

/// Which pillar of the unified Editor Mode is active.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum EditorPillar {
    /// Hierarchy tree, interactive mapping grid, wave/loop/slice & purge inspector.
    #[default]
    Components,
    /// AudioGraph / FX rack slots, modulation matrix, MPE expression curves.
    Processing,
    /// Multi-slot script editor, diagnostics, profiler, hot-reload.
    Scripting,
}

/// Target address of an edit or selection across the universal 5-tier hierarchy.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum EditScope {
    Part(u8),
    Group { part: u8, group: usize },
    Zone { part: u8, group: usize, zone: usize },
    Bus { part: u8, bus: usize },
    GraphNode { part: u8, node: u16 },
    Script { part: u8, slot: u8 },
}

/// Shared selection cursor driving Components, Processing, and Scripting in lockstep.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct EditorSelection {
    pub scope: EditScope,
    pub pillar: EditorPillar,
}

impl Default for EditorSelection {
    fn default() -> Self {
        Self {
            scope: EditScope::Part(0),
            pillar: EditorPillar::Components,
        }
    }
}

/// One atomic, invertible mutation across any loaded sample library.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum EditOp {
    // --- Components ---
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
    SetGroupGainPanTune {
        group: usize,
        volume_db: f32,
        pan: f32,
        tune_semitones: f32,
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
    SetZoneLoop {
        group: usize,
        zone: usize,
        start: u32,
        end: u32,
        crossfade: u32,
        zero_crossing_snap: bool,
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

    // --- Processing ---
    SetEffectBypass {
        scope: EditScope,
        slot: u8,
        bypassed: bool,
    },
    SetEffectParam {
        scope: EditScope,
        slot: u8,
        param: u16,
        value: f32,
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

    // --- Scripting ---
    SetScriptSource {
        slot: u8,
        source: String,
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
            Self::SetGroupName { .. } => "Rename Group",
            Self::SetGroupMute { .. } => "Mute Group",
            Self::SetGroupSolo { .. } => "Solo Group",
            Self::SetGroupGainPanTune { .. } => "Group Mix",
            Self::SetZoneKeyRange { .. } => "Zone Key Range",
            Self::SetZoneVelRange { .. } => "Zone Velocity",
            Self::SetZoneLoop { .. } => "Zone Loop",
            Self::SetZoneSampleStart { .. } => "Sample Bounds",
            Self::SetZonePurged { .. } => "Purge Zone",
            Self::AutoMapZones { .. } => "Auto-Map Samples",
            Self::SetEffectBypass { .. } => "Bypass Effect",
            Self::SetEffectParam { .. } => "Effect Parameter",
            Self::InsertEffect { .. } => "Insert Effect",
            Self::RemoveEffect { .. } => "Remove Effect",
            Self::MoveEffect { .. } => "Reorder Effect",
            Self::SetModRouteDepth { .. } => "Modulation Depth",
            Self::SetModRouteBypass { .. } => "Bypass Modulation",
            Self::AddModRoute { .. } => "Add Modulation",
            Self::RemoveModRoute { .. } => "Remove Modulation",
            Self::SetMpeCurve { .. } => "MPE Curve",
            Self::SetScriptSource { .. } => "Edit Script",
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
            Self::SetGroupMute { .. }
                | Self::SetGroupSolo { .. }
                | Self::SetGroupGainPanTune { .. }
                | Self::SetEffectBypass { .. }
                | Self::SetEffectParam { .. }
                | Self::SetModRouteDepth { .. }
                | Self::SetModRouteBypass { .. }
                | Self::SetMpeCurve { .. }
        )
    }
}

/// Group entry in the typed `EditorSnapshot` hierarchy.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct EditorGroup {
    pub index: usize,
    pub name: String,
    pub zone_count: usize,
    pub muted: bool,
    pub solo: bool,
    pub volume_db: f32,
    pub pan: f32,
    pub tune_semitones: f32,
    pub start_rule_summary: String,
    pub fired_last_note: bool,
    pub ram_bytes: u64,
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
    pub start: u32,
    pub end: u32,
    pub loop_start: u32,
    pub loop_end: u32,
    pub loop_crossfade: u32,
    pub purged: bool,
    pub peaks: Vec<f32>,
}

/// Effect slot entry in the typed `EditorSnapshot`.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct EditorEffectSlot {
    pub slot: u8,
    pub kind: String,
    pub bypassed: bool,
    pub params: Vec<(u16, String, f32, bool)>,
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
    pub source: String,
    pub diagnostics: Vec<(u32, String)>,
    pub cpu_us: f32,
}

/// Compact, typed, read-only snapshot projected from the host's canonical IR
/// for the unified Editor Mode UI.
#[derive(Debug, Clone, PartialEq)]
pub struct EditorSnapshot {
    pub part: u8,
    pub library_name: String,
    pub format_tag: String,
    pub groups: Vec<EditorGroup>,
    pub zones: Vec<EditorZone>,
    pub effects: Vec<EditorEffectSlot>,
    pub mod_routes: Vec<EditorModRoute>,
    pub scripts: Vec<EditorScriptSlot>,
    pub mpe_curve: [f32; 5],
    pub can_undo: bool,
    pub can_redo: bool,
    pub undo_label: String,
    pub redo_label: String,
    pub ab_original: bool,
    pub delta_count: usize,
    pub override_count: usize,
    pub ram_bytes: u64,
    pub disk_bytes: u64,
}

impl Default for EditorSnapshot {
    fn default() -> Self {
        Self {
            part: 0,
            library_name: String::new(),
            format_tag: String::new(),
            groups: Vec::new(),
            zones: Vec::new(),
            effects: Vec::new(),
            mod_routes: Vec::new(),
            scripts: Vec::new(),
            mpe_curve: [0.0, 0.25, 0.5, 0.75, 1.0],
            can_undo: false,
            can_redo: false,
            undo_label: String::new(),
            redo_label: String::new(),
            ab_original: false,
            delta_count: 0,
            override_count: 0,
            ram_bytes: 0,
            disk_bytes: 0,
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

/// Non-destructive `.kontra.delta` overlay file replayed onto any commercial or
/// FOSS base library without mutating read-only vendor files.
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
}
