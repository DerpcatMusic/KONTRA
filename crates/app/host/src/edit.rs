//! Host-side single `PatchDocument` Editor Mode engine:
//! - Bounded, lossless undo/redo backed by [`moose_core::undo::History`] with
//!   `tx_id` gesture coalescing (`Begin..Commit`) and exact [`BeforeSnapshot`]s
//! - Real A/B Original-vs-Edited compare backed by [`moose_core::compare::Compare`]
//! - Cached waveform peaks of the samples an editor shows
//! - Crash-safe `.kontra.delta` persistence via [`moose_core::file::write`]
//! - Batch filename auto-mapping (`auto_map_filenames`)

use std::collections::{HashMap, HashSet};
use std::fmt;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError, Weak};

use kontra_engine::edit::EditFrame;
use kontra_engine::{Plan, ir};
use kontra_protocol::edit::{DeltaPatch, EditOp, EditScope, EditorMacro, PeakWants};
use moose_core::compare::Compare;
use moose_core::undo::{History, StatePart, Step};

/// Maximum undo steps retained per part in [`EditHistory`].
pub const MAX_UNDO_STEPS: usize = 256;

/// Maximum memory budget per part undo stack (16 MiB) enforced by [`History`].
pub const MAX_UNDO_BYTES: usize = 16 * 1024 * 1024;

/// How closely a [`PeakCache`] reads its samples.
#[derive(Debug, Clone, Copy)]
pub struct PeakDetail {
    /// Parts a sample is divided into.
    pub bins: usize,
    /// Frames read of each part at most, from its start.
    pub probe: usize,
    /// Samples kept.
    pub kept: usize,
}

impl PeakDetail {
    /// For a small picture among many: 2 KiB each, and a file of minutes costs no more than one of
    /// seconds.
    pub const ROW: Self = Self {
        bins: 256,
        probe: 256,
        kept: 4096,
    };
    /// For the one sample that is open: 32 KiB each, and every frame of up to 16 million.
    pub const OPEN: Self = Self {
        bins: 4096,
        probe: 4096,
        kept: 64,
    };
}

/// Frames that a [`PeakCache`] reads in one turn on the control thread, and that it asks the disk
/// for ahead of that.
const PEAK_FRAMES_PER_TURN: u64 = 1 << 19;

/// Saved zone entry captured before a destructive group removal so Undo
/// restores the zone and its metadata losslessly.
#[derive(Clone)]
pub struct SavedZoneSnapshot {
    pub index: usize,
    pub zone: kontra_engine::Zone,
    pub sample_name: String,
    pub purged: Option<(u8, u8)>,
    pub slices: Vec<u32>,
}

/// Exact pre-mutation snapshot captured before executing an [`EditOp`] so every
/// Undo and Redo round-trips 100% losslessly.
#[derive(Clone)]
pub enum BeforeSnapshot {
    /// Pure self-invertible parameter/metadata edit whose inverse is an `EditOp`.
    Op(EditOp),
    GroupMix {
        group: usize,
        level: kontra_engine::Level,
        overridden: bool,
    },
    /// Previous effect slot state (including all params & bypass) plus any
    /// group modulation routes orphaned when an effect was removed.
    EffectSlot {
        at: ir::RackAt,
        slot: u8,
        previous: Option<ir::Effect>,
        orphaned_mods: Vec<(usize, usize, ir::Mod)>,
    },
    /// Previous slot order and group modulation routes before `MoveEffect`.
    MovedEffect {
        at: ir::RackAt,
        from: u8,
        to: u8,
        prev_mods: Vec<(usize, Vec<ir::Mod>)>,
    },
    /// Exact loop array (preserving `count`, `alternating`, `until_release`,
    /// `tune_ratio`, and secondary loops) and `one_shot` flag before `SetZoneLoop`.
    ZoneLoop {
        zone: usize,
        previous: Option<Arc<[kontra_engine::Loop]>>,
        prev_one_shot: bool,
    },
    /// Exact LFO struct (preserving tempo-synced [`ir::Rate`] variants) before `SetGroupLfo`.
    GroupLfo {
        group: usize,
        lfo_index: usize,
        lfo: ir::Lfo,
    },
    /// Exact MPE curve points plus group shapers and mod routes before `SetMpeCurve`.
    MpeCurve {
        prev_curve: [f32; 5],
        prev_groups: Vec<(Vec<ir::Transfer>, Vec<ir::Mod>)>,
    },
    /// Index of a newly appended modulation route before `AddModRoute`.
    AddedModRoute {
        group: usize,
        route_index: usize,
        /// Whether adding the route auto-seeded `Group::envelopes[0]` from `Group::envelope`.
        seeded_env0: bool,
    },
    /// Exact previous modulation route before `SetModRoute`.
    ModRoute {
        group: usize,
        route_index: usize,
        route: ir::Mod,
        /// Whether updating the route auto-seeded `Group::envelopes[0]` from `Group::envelope`.
        seeded_env0: bool,
    },
    /// Exact removed modulation route and its original index before `RemoveModRoute`.
    RemovedModRoute {
        group: usize,
        route_index: usize,
        route: ir::Mod,
    },
    /// Exact compiled script plan & diagnostics before `RecompileScript`.
    ScriptCompile {
        slot: u8,
        prev_scripts: Vec<(usize, kontra_engine::ScriptPlan)>,
        prev_len: usize,
        prev_channels: Vec<(Arc<kontra_lua::RuntimeChannel>, String)>,
        prev_diagnostics: Vec<(u32, String)>,
        prev_bindings: Box<ScriptBindings>,
    },
    /// Zone count and sample names before `AutoMapZones`.
    AutoMappedZones {
        prev_zone_count: usize,
        prev_sample_names: Vec<String>,
    },
    /// Index of a newly appended group before `AddGroup`.
    AddedGroup { group_index: usize },
    /// Removed group, its zones, and mute/solo flags before `RemoveGroup`.
    RemovedGroup {
        group_index: usize,
        group: Box<kontra_engine::Group>,
        level_override: bool,
        mixer_edits: Vec<crate::state::MixerEdit>,
        zones: Vec<SavedZoneSnapshot>,
        mute: bool,
        solo: bool,
    },
    /// Index of a newly appended zone before `AddZone`.
    AddedZone { zone_index: usize },
    /// Removed zone and its metadata before `RemoveZone`.
    RemovedZone {
        zone_index: usize,
        zone: Box<kontra_engine::Zone>,
        sample_name: String,
        purged: Option<(u8, u8)>,
        slices: Vec<u32>,
    },
    /// Index of a newly appended bus before `AddBus`.
    AddedBus { bus_index: usize },
    /// Removed bus, every group's previous bus index, and every bus's previous
    /// outgoing sends before `RemoveBus`.
    RemovedBus {
        bus_index: usize,
        bus: Box<kontra_engine::Bus>,
        mixer_edits: Vec<crate::state::MixerEdit>,
        group_buses: Vec<usize>,
        bus_sends: Vec<Vec<ir::BusSend>>,
    },
    /// Index of a newly appended LFO before `AddLfo`.
    AddedLfo { group: usize, lfo_index: usize },
    /// Removed LFO, its original index, and full prior modulation/shaper tables before `RemoveLfo`.
    RemovedLfo {
        group: usize,
        lfo_index: usize,
        lfo: ir::Lfo,
        prev_mods: Vec<ir::Mod>,
        prev_shapers: Vec<ir::Transfer>,
        prev_oneshot_mask: u32,
    },
    /// Prior modulation envelope count before `AddModEnvelope`.
    AddedModEnvelope { group: usize, prev_len: usize },
    /// Exact prior modulation envelope before `SetModEnvelope`.
    GroupModEnvelope {
        group: usize,
        envelope_index: usize,
        envelope: ir::Breakpoints,
    },
    /// Removed modulation envelope and full prior modulation/shaper tables before `RemoveModEnvelope`.
    RemovedModEnvelope {
        group: usize,
        envelope_index: usize,
        envelope: ir::Breakpoints,
        prev_mods: Vec<ir::Mod>,
        prev_shapers: Vec<ir::Transfer>,
        prev_tempo_sync_mask: u32,
    },
    /// Index of a newly appended macro before `AddMacro`.
    AddedMacro { macro_index: usize },
    /// Removed macro and its original index before `RemoveMacro`.
    RemovedMacro {
        macro_index: usize,
        previous: EditorMacro,
    },
    /// Previous macro state before `BindMacro`.
    MacroState {
        macro_index: usize,
        previous: EditorMacro,
    },
}

impl fmt::Debug for BeforeSnapshot {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::GroupMix {
                group,
                level,
                overridden,
            } => f
                .debug_tuple("GroupMix")
                .field(group)
                .field(level)
                .field(overridden)
                .finish(),
            Self::Op(op) => f.debug_tuple("Op").field(op).finish(),
            Self::EffectSlot {
                at,
                slot,
                previous,
                orphaned_mods,
            } => f
                .debug_struct("EffectSlot")
                .field("at", at)
                .field("slot", slot)
                .field("had_effect", &previous.is_some())
                .field("orphaned_mods", &orphaned_mods.len())
                .finish(),
            Self::MovedEffect { at, from, to, .. } => f
                .debug_struct("MovedEffect")
                .field("at", at)
                .field("from", from)
                .field("to", to)
                .finish(),
            Self::ZoneLoop {
                zone,
                previous,
                prev_one_shot,
            } => f
                .debug_struct("ZoneLoop")
                .field("zone", zone)
                .field("loops", &previous.as_ref().map(|l| l.len()))
                .field("prev_one_shot", prev_one_shot)
                .finish(),
            Self::GroupLfo {
                group, lfo_index, ..
            } => f
                .debug_struct("GroupLfo")
                .field("group", group)
                .field("lfo_index", lfo_index)
                .finish(),
            Self::MpeCurve {
                prev_curve,
                prev_groups,
            } => f
                .debug_struct("MpeCurve")
                .field("prev_curve", prev_curve)
                .field("groups", &prev_groups.len())
                .finish(),
            Self::AddedModRoute {
                group,
                route_index,
                seeded_env0,
            } => f
                .debug_struct("AddedModRoute")
                .field("group", group)
                .field("route_index", route_index)
                .field("seeded_env0", seeded_env0)
                .finish(),
            Self::ModRoute {
                group,
                route_index,
                seeded_env0,
                ..
            } => f
                .debug_struct("ModRoute")
                .field("group", group)
                .field("route_index", route_index)
                .field("seeded_env0", seeded_env0)
                .finish(),
            Self::RemovedModRoute {
                group, route_index, ..
            } => f
                .debug_struct("RemovedModRoute")
                .field("group", group)
                .field("route_index", route_index)
                .finish(),
            Self::ScriptCompile { slot, .. } => {
                f.debug_struct("ScriptCompile").field("slot", slot).finish()
            }
            Self::AutoMappedZones {
                prev_zone_count, ..
            } => f
                .debug_struct("AutoMappedZones")
                .field("prev_zone_count", prev_zone_count)
                .finish(),
            Self::AddedGroup { group_index } => f
                .debug_struct("AddedGroup")
                .field("group_index", group_index)
                .finish(),
            Self::RemovedGroup {
                group_index, zones, ..
            } => f
                .debug_struct("RemovedGroup")
                .field("group_index", group_index)
                .field("zones", &zones.len())
                .finish(),
            Self::AddedZone { zone_index } => f
                .debug_struct("AddedZone")
                .field("zone_index", zone_index)
                .finish(),
            Self::RemovedZone { zone_index, .. } => f
                .debug_struct("RemovedZone")
                .field("zone_index", zone_index)
                .finish(),
            Self::AddedBus { bus_index } => f
                .debug_struct("AddedBus")
                .field("bus_index", bus_index)
                .finish(),
            Self::RemovedBus { bus_index, .. } => f
                .debug_struct("RemovedBus")
                .field("bus_index", bus_index)
                .finish(),
            Self::AddedLfo { group, lfo_index } => f
                .debug_struct("AddedLfo")
                .field("group", group)
                .field("lfo_index", lfo_index)
                .finish(),
            Self::RemovedLfo {
                group,
                lfo_index,
                prev_mods,
                ..
            } => f
                .debug_struct("RemovedLfo")
                .field("group", group)
                .field("lfo_index", lfo_index)
                .field("prev_mods", &prev_mods.len())
                .finish(),
            Self::AddedModEnvelope { group, prev_len } => f
                .debug_struct("AddedModEnvelope")
                .field("group", group)
                .field("prev_len", prev_len)
                .finish(),
            Self::GroupModEnvelope {
                group,
                envelope_index,
                ..
            } => f
                .debug_struct("GroupModEnvelope")
                .field("group", group)
                .field("envelope_index", envelope_index)
                .finish(),
            Self::RemovedModEnvelope {
                group,
                envelope_index,
                prev_mods,
                ..
            } => f
                .debug_struct("RemovedModEnvelope")
                .field("group", group)
                .field("envelope_index", envelope_index)
                .field("prev_mods", &prev_mods.len())
                .finish(),
            Self::AddedMacro { macro_index } => f
                .debug_struct("AddedMacro")
                .field("macro_index", macro_index)
                .finish(),
            Self::RemovedMacro { macro_index, .. } => f
                .debug_struct("RemovedMacro")
                .field("macro_index", macro_index)
                .finish(),
            Self::MacroState { macro_index, .. } => f
                .debug_struct("MacroState")
                .field("macro_index", macro_index)
                .finish(),
        }
    }
}

impl BeforeSnapshot {
    #[must_use]
    pub fn estimated_bytes(&self) -> usize {
        let base = size_of::<Self>();
        match self {
            Self::Op(_)
            | Self::GroupMix { .. }
            | Self::AddedModRoute { .. }
            | Self::AddedGroup { .. }
            | Self::AddedZone { .. }
            | Self::AddedBus { .. }
            | Self::AddedLfo { .. }
            | Self::AddedModEnvelope { .. }
            | Self::AddedMacro { .. } => base,
            Self::EffectSlot { orphaned_mods, .. } => {
                base + orphaned_mods.len() * size_of::<(usize, usize, ir::Mod)>()
            }
            Self::MovedEffect { prev_mods, .. } => {
                base + prev_mods
                    .iter()
                    .map(|(_, v)| v.len() * size_of::<ir::Mod>())
                    .sum::<usize>()
            }
            Self::ZoneLoop { previous, .. } => {
                base + previous
                    .as_ref()
                    .map_or(0, |l| l.len() * size_of::<kontra_engine::Loop>())
            }
            Self::GroupLfo { .. } | Self::ModRoute { .. } | Self::RemovedModRoute { .. } => {
                base + size_of::<ir::Mod>()
            }
            Self::GroupModEnvelope { envelope, .. } => {
                base + envelope.points.len() * size_of::<ir::Breakpoint>()
            }
            Self::RemovedLfo {
                prev_mods,
                prev_shapers,
                ..
            } => {
                base + size_of::<ir::Lfo>()
                    + prev_mods.len() * size_of::<ir::Mod>()
                    + prev_shapers
                        .iter()
                        .map(|s| size_of::<ir::Transfer>() + s.table.len() * size_of::<f32>())
                        .sum::<usize>()
            }
            Self::RemovedModEnvelope {
                envelope,
                prev_mods,
                prev_shapers,
                ..
            } => {
                base + envelope.points.len() * size_of::<ir::Breakpoint>()
                    + prev_mods.len() * size_of::<ir::Mod>()
                    + prev_shapers
                        .iter()
                        .map(|s| size_of::<ir::Transfer>() + s.table.len() * size_of::<f32>())
                        .sum::<usize>()
            }
            Self::MpeCurve { prev_groups, .. } => {
                base + prev_groups
                    .iter()
                    .map(|(shapers, mods)| {
                        shapers
                            .iter()
                            .map(|s| size_of::<ir::Transfer>() + s.table.len() * size_of::<f32>())
                            .sum::<usize>()
                            + mods.len() * size_of::<ir::Mod>()
                    })
                    .sum::<usize>()
            }
            Self::ScriptCompile {
                prev_diagnostics,
                prev_scripts,
                prev_bindings,
                ..
            } => {
                base + 2048 * prev_scripts.len().max(1)
                    + prev_diagnostics.len() * 64
                    + prev_bindings
                        .symbols
                        .iter()
                        .flatten()
                        .map(|s| s.len())
                        .sum::<usize>()
            }
            Self::AutoMappedZones {
                prev_sample_names, ..
            } => base + prev_sample_names.iter().map(String::len).sum::<usize>(),
            Self::RemovedGroup {
                zones, mixer_edits, ..
            } => {
                base + size_of::<kontra_engine::Group>()
                    + mixer_edits.len() * size_of::<crate::state::MixerEdit>()
                    + zones.len() * (size_of::<kontra_engine::Zone>() + 64)
            }
            Self::RemovedZone {
                sample_name,
                slices,
                ..
            } => {
                base + size_of::<kontra_engine::Zone>()
                    + sample_name.len()
                    + slices.len() * size_of::<u32>()
            }
            Self::RemovedBus {
                group_buses,
                bus_sends,
                mixer_edits,
                ..
            } => {
                base + size_of::<kontra_engine::Bus>()
                    + mixer_edits.len() * size_of::<crate::state::MixerEdit>()
                    + group_buses.len() * size_of::<usize>()
                    + bus_sends
                        .iter()
                        .map(|s| s.len() * size_of::<ir::BusSend>())
                        .sum::<usize>()
            }
            Self::MacroState { previous, .. } | Self::RemovedMacro { previous, .. } => {
                base + previous.name.len() + previous.bindings.len() * 64
            }
        }
    }
}

/// One lossless undoable edit transaction (potentially coalesced across a
/// continuous drag via `tx_id`).
#[derive(Clone, Debug)]
pub struct EditDelta {
    pub tx_id: u64,
    pub label: &'static str,
    pub forward: EditOp,
    pub before: BeforeSnapshot,
}

impl EditDelta {
    #[must_use]
    pub fn estimated_bytes(&self) -> usize {
        size_of::<Self>() + self.before.estimated_bytes()
    }
}

#[derive(Default)]
struct JournalState {
    active: Vec<Arc<Mutex<EditDelta>>>,
    last_swapped: Option<EditDelta>,
}

struct DeltaPart {
    delta: Arc<Mutex<EditDelta>>,
    journal: Arc<Mutex<JournalState>>,
    applied: bool,
}

impl StatePart for DeltaPart {
    fn swap(&mut self) -> bool {
        let mut journal = self.journal.lock().unwrap_or_else(PoisonError::into_inner);
        let snapshot = self
            .delta
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone();
        if self.applied {
            // Undo: pop this step from the active journal.
            if let Some(pos) = journal
                .active
                .iter()
                .rposition(|d| Arc::ptr_eq(d, &self.delta))
            {
                journal.active.remove(pos);
            }
            self.applied = false;
        } else {
            // Redo: push this step back onto the active journal.
            journal.active.push(Arc::clone(&self.delta));
            self.applied = true;
        }
        journal.last_swapped = Some(snapshot);
        true
    }

    fn bytes(&self) -> usize {
        size_of::<Self>()
            + self
                .delta
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .estimated_bytes()
    }
}

/// Bounded, lossless undo/redo history backed by [`moose_core::undo::History`]
/// with `tx_id` gesture coalescing (`Begin..Commit`).
pub struct EditHistory {
    inner: History,
    journal: Arc<Mutex<JournalState>>,
    coalescing_tx: Option<(u64, Arc<Mutex<EditDelta>>)>,
    ab_original: bool,
}

impl fmt::Debug for EditHistory {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("EditHistory")
            .field("undo_len", &self.inner.undo_len())
            .field("can_redo", &self.inner.can_redo())
            .field("ab_original", &self.ab_original)
            .finish()
    }
}

impl Default for EditHistory {
    fn default() -> Self {
        Self::with_limits(MAX_UNDO_STEPS, MAX_UNDO_BYTES)
    }
}

impl EditHistory {
    #[must_use]
    pub fn with_limits(max_steps: usize, max_bytes: usize) -> Self {
        Self {
            inner: History::new(max_steps, max_bytes),
            journal: Arc::new(Mutex::new(JournalState::default())),
            coalescing_tx: None,
            ab_original: false,
        }
    }

    /// Explicitly closes any open drag transaction so the next edit opens a
    /// fresh undo step even if it reuses a `tx_id`.
    pub fn commit_tx(&mut self) {
        self.coalescing_tx = None;
    }

    /// Records an applied lossless edit delta. If `tx_id != 0` matches the
    /// active top drag transaction, `forward` updates in place while preserving
    /// the original `BeforeSnapshot` so a 120-frame knob drag collapses into
    /// one [`Step`].
    pub fn push_delta(&mut self, tx_id: u64, forward: EditOp, before: BeforeSnapshot) {
        self.ab_original = false;
        if tx_id != 0
            && !self.inner.can_redo()
            && let Some((active_tx, cell)) = &self.coalescing_tx
            && *active_tx == tx_id
        {
            let mut d = cell.lock().unwrap_or_else(PoisonError::into_inner);
            d.label = forward.label();
            d.forward = forward;
            return;
        }
        let label = forward.label();
        let delta = Arc::new(Mutex::new(EditDelta {
            tx_id,
            label,
            forward,
            before,
        }));
        {
            let mut journal = self.journal.lock().unwrap_or_else(PoisonError::into_inner);
            journal.active.push(Arc::clone(&delta));
        }
        let mut step = Step::new(label);
        step.part(Box::new(DeltaPart {
            delta: Arc::clone(&delta),
            journal: Arc::clone(&self.journal),
            applied: true,
        }));
        self.inner.push(step);
        // Trim active journal if `History` evicted oldest steps under step/byte limits.
        let keep = self.inner.undo_len();
        {
            let mut journal = self.journal.lock().unwrap_or_else(PoisonError::into_inner);
            if journal.active.len() > keep {
                let excess = journal.active.len() - keep;
                journal.active.drain(0..excess);
            }
        }
        self.coalescing_tx = if tx_id != 0 {
            Some((tx_id, delta))
        } else {
            None
        };
    }

    /// Convenience wrapper for pure invertible `EditOp` pairs.
    pub fn push(&mut self, tx_id: u64, forward: EditOp, inverse: EditOp) {
        self.push_delta(tx_id, forward, BeforeSnapshot::Op(inverse));
    }

    /// Undoes the latest step via [`History::undo`] and returns its exact
    /// [`EditDelta`] so the bridge can restore [`BeforeSnapshot`] losslessly.
    pub fn undo_delta(&mut self) -> Option<EditDelta> {
        self.coalescing_tx = None;
        self.inner.undo()?;
        self.ab_original = false;
        self.journal
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .last_swapped
            .take()
    }

    /// Redoes the latest undone step via [`History::redo`] and returns its
    /// exact [`EditDelta`].
    pub fn redo_delta(&mut self) -> Option<EditDelta> {
        self.coalescing_tx = None;
        self.inner.redo()?;
        self.ab_original = false;
        self.journal
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .last_swapped
            .take()
    }

    /// Pops the latest transaction and returns its inverse `EditOp` when the
    /// step is a pure `BeforeSnapshot::Op` (for simple callers/tests).
    pub fn undo(&mut self) -> Option<EditOp> {
        let delta = self.undo_delta()?;
        match delta.before {
            BeforeSnapshot::Op(inv) => Some(inv),
            _ => Some(delta.forward),
        }
    }

    /// Re-applies the latest undone transaction and returns its forward `EditOp`.
    pub fn redo(&mut self) -> Option<EditOp> {
        Some(self.redo_delta()?.forward)
    }

    /// Sets whether the A/B compare view is currently previewing Original.
    pub fn set_ab_original(&mut self, original: bool) {
        self.ab_original = original;
    }

    /// Toggles the A/B flag (callers should prefer `PartEditorState::ab` via
    /// [`moose_core::compare::Compare`] which swaps real snapshots).
    pub fn toggle_ab(&mut self) -> bool {
        self.ab_original = !self.ab_original;
        self.ab_original
    }

    #[must_use]
    pub const fn is_ab_original(&self) -> bool {
        self.ab_original
    }

    #[must_use]
    pub fn can_undo(&self) -> bool {
        self.inner.can_undo()
    }

    #[must_use]
    pub fn can_redo(&self) -> bool {
        self.inner.can_redo()
    }

    #[must_use]
    pub fn undo_label(&self) -> &str {
        self.inner.next_undo().map_or("", Step::label)
    }

    #[must_use]
    pub fn redo_label(&self) -> &str {
        self.inner.next_redo().map_or("", Step::label)
    }

    #[must_use]
    pub fn delta_count(&self) -> usize {
        self.inner.undo_len()
    }

    /// Returns all committed edit ops regardless of A/B preview state so
    /// DAW project save NEVER erases edits when toggled to Original.
    #[must_use]
    pub fn committed_ops(&self) -> Vec<EditOp> {
        let journal = self.journal.lock().unwrap_or_else(PoisonError::into_inner);
        journal
            .active
            .iter()
            .map(|d| {
                d.lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .forward
                    .clone()
            })
            .collect()
    }

    /// Alias for [`Self::committed_ops`]: toggling A/B to Original NEVER wipes
    /// persisted `editor_ops`.
    #[must_use]
    pub fn active_ops(&self) -> Vec<EditOp> {
        self.committed_ops()
    }

    /// Exports the current edit stack as a non-destructive `.kontra.delta` overlay.
    #[must_use]
    pub fn to_delta_patch(
        &self,
        base_path: impl Into<String>,
        base_hash: impl Into<String>,
    ) -> DeltaPatch {
        DeltaPatch::new(base_path, base_hash, self.committed_ops())
    }

    /// Clears all undo/redo steps (for preset recall / fresh load).
    pub fn clear(&mut self) {
        self.inner.clear();
        self.coalescing_tx = None;
        self.ab_original = false;
        let mut journal = self.journal.lock().unwrap_or_else(PoisonError::into_inner);
        journal.active.clear();
        journal.last_swapped = None;
    }
}

/// Immutable inputs of a live Lua machine. Editor drafts may be invalid.
#[derive(Clone, Debug)]
pub(crate) struct ActiveLua {
    pub source: Arc<str>,
    pub inputs: Arc<[String]>,
}

/// Compiled addresses belong to the executable that declared them.
#[derive(Clone)]
pub struct ScriptBindings {
    pub saved: Vec<Vec<String>>,
    pub(crate) active_lua: Vec<Option<ActiveLua>>,
    pub(crate) alternate_values: HashMap<usize, Vec<String>>,
    #[cfg(feature = "compat")]
    pub faces: Vec<Option<crate::ui::Face>>,
    pub vars: Vec<crate::persist::Vars>,
    pub symbols: Vec<Box<[Box<str>]>>,
    pub statuses: Vec<crate::ScriptSlotStatus>,
    #[cfg(feature = "compat")]
    pub(crate) active_ksp: Vec<Option<crate::instrument::ActiveKsp>>,
}

/// Complete patch state swapped by [`moose_core::compare::Compare`] on A/B toggle.
#[derive(Clone)]
pub struct AbSnapshot {
    pub mixer_edits: Vec<crate::state::MixerEdit>,
    pub level_overrides: Vec<bool>,
    pub plan: Arc<Plan>,
    pub script_names: Vec<String>,
    pub script_bindings: ScriptBindings,
    pub script_channels: Vec<(Arc<kontra_lua::RuntimeChannel>, String)>,
    pub script_languages: Vec<String>,
    pub script_diagnostics: Vec<Vec<(u32, String)>>,
    /// `(gain, pan, tune_semitones)`.
    pub instrument_mix: (f32, f32, f32),
    pub group_mutes: Vec<bool>,
    pub group_solos: Vec<bool>,
    pub mpe_curve: [f32; 5],
    pub script_sources: Vec<String>,
    pub script_bypassed: Vec<bool>,
    pub zone_purged: Vec<Option<(u8, u8)>>,
    pub zone_slices: Vec<Vec<u32>>,
    pub zone_sample_names: Vec<String>,
    pub macros: Vec<EditorMacro>,
}

impl fmt::Debug for AbSnapshot {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("AbSnapshot")
            .field("groups", &self.plan.groups.len())
            .field("zones", &self.plan.zones.len())
            .field("buses", &self.plan.buses.len())
            .field("instrument_mix", &self.instrument_mix)
            .finish()
    }
}

/// The least and the greatest value of each part of a sample.
type Peaks = Arc<[[f32; 2]]>;

/// The peaks of one sample, ready or being read.
struct PeakEntry {
    /// Holds the sample's allocation, so its address names this sample and no later one for as long
    /// as the entry exists.
    sample: Weak<kontra_stream::Sample>,
    peaks: PeakState,
}

enum PeakState {
    Ready {
        peaks: Peaks,
        /// [`PeakTable::clock`] when a zone last showed it.
        shown: u64,
    },
    Reading {
        /// `None` until the pages under the bin were in memory.
        bins: Vec<Option<[f32; 2]>>,
        /// Turns in a row in which no bin could be read.
        idle: u32,
    },
}

#[derive(Default)]
struct PeakTable {
    entries: HashMap<usize, PeakEntry>,
    clock: u64,
}

/// The peaks of the samples the editor has shown, at most [`PeakDetail::kept`]: past that the one
/// shown longest ago leaves.
pub struct PeakCache {
    detail: PeakDetail,
    table: Mutex<PeakTable>,
}

impl fmt::Debug for PeakCache {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PeakCache")
            .field("entries", &self.table().entries.len())
            .finish()
    }
}

/// The identity of `sample`, good while a [`Weak`] to it is held.
fn peak_key(sample: &Arc<kontra_stream::Sample>) -> usize {
    Arc::as_ptr(sample).addr()
}

impl PeakCache {
    #[must_use]
    pub fn new(detail: PeakDetail) -> Self {
        Self {
            detail,
            table: Mutex::default(),
        }
    }

    fn table(&self) -> std::sync::MutexGuard<'_, PeakTable> {
        self.table.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The peaks of `sample`, if they were read already. Reads nothing.
    #[must_use]
    pub fn get(&self, sample: &Arc<kontra_stream::Sample>) -> Option<Peaks> {
        match &self.table().entries.get(&peak_key(sample))?.peaks {
            PeakState::Ready { peaks, .. } => Some(Arc::clone(peaks)),
            PeakState::Reading { .. } => None,
        }
    }

    /// Reads on at the peaks of `shown`, about [`PEAK_FRAMES_PER_TURN`] of their frames, and returns
    /// whether one was finished.
    ///
    /// A bin counts only when every frame of it was in memory. For the others the pages are asked
    /// for behind all that a voice waits for, and the next turn reads them: silence that is only
    /// missing data never gets into the peaks.
    pub fn advance(
        &self,
        shown: &[Arc<kontra_stream::Sample>],
        client: &kontra_stream::StreamClient,
    ) -> bool {
        let mut table = self.table();
        table.clock += 1;
        let clock = table.clock;
        let wanted: HashSet<usize> = shown.iter().map(peak_key).collect();
        table.entries.retain(|key, entry| {
            matches!(entry.peaks, PeakState::Ready { .. }) || wanted.contains(key)
        });
        let mut budget = PEAK_FRAMES_PER_TURN;
        let mut finished = false;
        for sample in shown {
            let frames = sample.frames();
            if frames == 0 {
                continue;
            }
            let entry = table
                .entries
                .entry(peak_key(sample))
                .or_insert_with(|| PeakEntry {
                    sample: Arc::downgrade(sample),
                    peaks: PeakState::Reading {
                        bins: vec![
                            None;
                            self.detail
                                .bins
                                .min(usize::try_from(frames).unwrap_or(usize::MAX))
                        ],
                        idle: 0,
                    },
                });
            match &mut entry.peaks {
                PeakState::Ready { shown, .. } => *shown = clock,
                PeakState::Reading { bins, idle } => {
                    read_peak_bins(sample, client, self.detail.probe, bins, idle, &mut budget);
                    if let Some(peaks) = bins.iter().copied().collect::<Option<Vec<_>>>() {
                        entry.peaks = PeakState::Ready {
                            peaks: peaks.into(),
                            shown: clock,
                        };
                        finished = true;
                    }
                }
            }
        }
        if table.entries.len() > self.detail.kept {
            table.evict(self.detail.kept);
        }
        finished
    }

    pub fn clear(&self) {
        self.table().entries.clear();
    }
}

impl PeakTable {
    /// Down to `kept`: first the samples that no longer exist, then the ones shown
    /// longest ago.
    fn evict(&mut self, kept: usize) {
        self.entries
            .retain(|_, entry| entry.sample.strong_count() > 0);
        let excess = self.entries.len().saturating_sub(kept);
        let mut oldest: Vec<(u64, usize)> = self
            .entries
            .iter()
            .filter_map(|(&key, entry)| match entry.peaks {
                PeakState::Ready { shown, .. } => Some((shown, key)),
                PeakState::Reading { .. } => None,
            })
            .collect();
        oldest.sort_unstable();
        for (_, key) in oldest.into_iter().take(excess) {
            self.entries.remove(&key);
        }
    }
}

/// Reads the bins still open whose pages are in memory, and asks for the pages of the others.
/// A bin is read from its start, `probe` frames at most.
fn read_peak_bins(
    sample: &kontra_stream::Sample,
    client: &kontra_stream::StreamClient,
    probe: usize,
    bins: &mut [Option<[f32; 2]>],
    idle: &mut u32,
    budget: &mut u64,
) {
    let (frames, count) = (sample.frames(), bins.len() as u64);
    // A page that cannot be read fails again at once: ask for it seldom.
    // Never ask for much at once: a long file would push out of memory what the voices play.
    let mut ask = if idle.is_multiple_of(32) {
        PEAK_FRAMES_PER_TURN
    } else {
        0
    };
    let mut frame = vec![[0.0f32; 2]; probe];
    let (mut moved, mut open) = (false, false);
    for (bin, cell) in (0u64..).zip(bins.iter_mut()) {
        if cell.is_some() {
            continue;
        }
        if *budget == 0 {
            return;
        }
        let start = bin * frames / count;
        let end = ((bin + 1) * frames / count).max(start + 1);
        let span = (end - start).min(probe as u64);
        if !sample.is_resident(start, span) {
            open = true;
            if ask > 0 {
                ask = ask.saturating_sub(span);
                sample.prefetch(client, start, span, u64::MAX, 1.0, false);
            }
            continue;
        }
        let Some(buf) = usize::try_from(span).ok().and_then(|n| frame.get_mut(..n)) else {
            continue;
        };
        *budget = budget.saturating_sub(span);
        // A page may leave the cache between the question and the read.
        if sample.read(client, start, buf).missing == 0 {
            *cell = Some(
                buf.iter()
                    .fold([f32::INFINITY, f32::NEG_INFINITY], |[lo, hi], &[l, r]| {
                        [lo.min(l).min(r), hi.max(l).max(r)]
                    }),
            );
            moved = true;
        } else {
            open = true;
        }
    }
    *idle = if moved || !open {
        0
    } else {
        idle.wrapping_add(1)
    };
}

/// Finds the nearest zero-crossing frame within `±window` of `target` in
/// `sample`, clamped to `lo..=hi`. Reads the file, so what is not in memory is not taken for
/// silence.
#[must_use]
pub fn snap_to_zero_crossing(
    sample: &kontra_stream::Sample,
    target: u64,
    lo: u64,
    hi: u64,
    window: u64,
) -> u64 {
    let clamped = target.clamp(lo, hi);
    let frames = sample.frames();
    if frames < 2 || hi <= lo {
        return clamped;
    }
    let scan_lo = clamped.saturating_sub(window).max(lo);
    let scan_hi = clamped
        .saturating_add(window)
        .min(hi)
        .min(frames.saturating_sub(1));
    if scan_hi <= scan_lo {
        return clamped;
    }
    let count = usize::try_from(scan_hi - scan_lo + 1)
        .unwrap_or(0)
        .min(2048);
    if count < 2 {
        return clamped;
    }
    let mut buf = vec![[0.0f32; 2]; count];
    if sample.read_file(scan_lo, &mut buf).is_err() {
        return clamped;
    }
    let mono = |f: [f32; 2]| 0.5 * (f[0] + f[1]);
    let mut best_crossing: Option<(u64, u64)> = None;
    let mut best_quiet: (f32, u64) = (f32::MAX, clamped);
    for i in 0..count {
        let Some(&cur_f) = buf.get(i) else { break };
        let cur = mono(cur_f);
        let pos = scan_lo + i as u64;
        if cur.abs() < best_quiet.0 {
            best_quiet = (cur.abs(), pos);
        }
        if let Some(&next_f) = buf.get(i + 1) {
            let next = mono(next_f);
            if (cur <= 0.0 && next >= 0.0) || (cur >= 0.0 && next <= 0.0) {
                let pick = if cur.abs() <= next.abs() {
                    pos
                } else {
                    pos + 1
                };
                let dist = pick.abs_diff(clamped);
                if best_crossing.is_none_or(|(d, _)| dist < d) {
                    best_crossing = Some((dist, pick));
                }
            }
        }
    }
    best_crossing.map_or(best_quiet.1, |(_, pos)| pos)
}

/// Resolves the default disk location for a part's `.kontra.delta` overlay.
#[must_use]
pub fn default_delta_path(part_path: Option<&Path>, part_name: &str) -> PathBuf {
    if let Some(p) = part_path
        && let Some(parent) = p.parent()
        && !parent.as_os_str().is_empty()
        && parent.is_dir()
    {
        let stem = p
            .file_stem()
            .and_then(|s| s.to_str())
            .filter(|s| !s.is_empty())
            .unwrap_or("patch");
        return parent.join(format!("{stem}.kontra.delta"));
    }
    let dir = dirs::data_local_dir()
        .map(|d| d.join("KONTRA").join("deltas"))
        .unwrap_or_else(|| std::env::temp_dir().join("kontra-deltas"));
    let safe = moose_core::slugify(part_name);
    let stem = if safe.is_empty() {
        "patch"
    } else {
        safe.as_str()
    };
    dir.join(format!("{stem}.kontra.delta"))
}

/// Atomically persists a [`DeltaPatch`] to `path` via [`moose_core::file::write`].
///
/// # Errors
/// Returns a human-readable error if TOML serialization or atomic file I/O fails.
pub fn write_delta_patch(path: &Path, patch: &DeltaPatch) -> Result<(), String> {
    let toml = patch.to_toml().map_err(|e| e.to_string())?;
    moose_core::file::write(path, toml.as_bytes()).map_err(|e| e.to_string())
}

/// Loads and parses a `.kontra.delta` overlay from `path`.
///
/// # Errors
/// Returns a human-readable error if reading or parsing fails.
pub fn read_delta_patch(path: &Path) -> Result<DeltaPatch, String> {
    let text = std::fs::read_to_string(path).map_err(|e| e.to_string())?;
    DeltaPatch::from_toml(&text).map_err(|e| e.to_string())
}

/// One auto-mapped zone derived from a sample filename.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AutoMappedZone {
    pub path: String,
    pub root: u8,
    pub key_lo: u8,
    pub key_hi: u8,
    pub vel_lo: u8,
    pub vel_hi: u8,
    pub rr_group: u8,
}

/// Parses pitch (`C#3`, `F2`, `Bb4`), velocity (`v064`, `vel100`), and
/// round-robin (`rr2`) tokens from sample filenames and fills key gaps cleanly.
#[must_use]
pub fn auto_map_filenames(paths: &[String]) -> Vec<AutoMappedZone> {
    let mut zones: Vec<AutoMappedZone> = paths
        .iter()
        .enumerate()
        .map(|(idx, path)| {
            let stem = path
                .rsplit(['/', '\\'])
                .next()
                .unwrap_or(path)
                .rsplit_once('.')
                .map_or(path.as_str(), |(s, _)| s);
            let root = parse_note_token(stem)
                .unwrap_or_else(|| u8::try_from(48 + (idx % 48)).unwrap_or(60));
            let vel = parse_velocity_token(stem);
            let rr = parse_rr_token(stem).unwrap_or(1);
            AutoMappedZone {
                path: path.clone(),
                root,
                key_lo: root,
                key_hi: root,
                vel_lo: vel.map_or(1, |v| v.saturating_sub(15).max(1)),
                vel_hi: vel.unwrap_or(127),
                rr_group: rr,
            }
        })
        .collect();

    // Sort by (rr_group, root) and fill key gaps between adjacent roots in the same RR layer.
    zones.sort_by_key(|z| (z.rr_group, z.root, z.vel_hi));
    let len = zones.len();
    for i in 0..len {
        let Some(cur) = zones.get(i).cloned() else {
            continue;
        };
        if let Some(next) = zones.get(i + 1)
            && next.rr_group == cur.rr_group
            && next.root > cur.root
        {
            let mid = cur.root + (next.root - cur.root) / 2;
            if let Some(c) = zones.get_mut(i) {
                c.key_hi = mid;
            }
            if let Some(n) = zones.get_mut(i + 1) {
                n.key_lo = mid.saturating_add(1).min(n.root);
            }
        }
    }
    zones
}

fn parse_note_token(stem: &str) -> Option<u8> {
    for tok in stem.split(['_', '-', ' ']) {
        let bytes = tok.as_bytes();
        let Some(&letter) = bytes.first() else {
            continue;
        };
        let base: i16 = match letter.to_ascii_uppercase() {
            b'C' => 0,
            b'D' => 2,
            b'E' => 4,
            b'F' => 5,
            b'G' => 7,
            b'A' => 9,
            b'B' => 11,
            _ => continue,
        };
        let (semi, rest) = match bytes.get(1) {
            Some(b'#') | Some(b's') | Some(b'S') => (1i16, bytes.get(2..)?),
            Some(b'b') => (-1i16, bytes.get(2..)?),
            _ => (0i16, bytes.get(1..)?),
        };
        let oct_str = std::str::from_utf8(rest).ok()?;
        let Ok(octave) = oct_str.parse::<i16>() else {
            continue;
        };
        if (-1..=9).contains(&octave) {
            let midi = (octave + 1) * 12 + base + semi;
            if (0..=127).contains(&midi) {
                return u8::try_from(midi).ok();
            }
        }
    }
    None
}

fn parse_velocity_token(stem: &str) -> Option<u8> {
    for tok in stem.split(['_', '-', ' ']) {
        let lower = tok.to_ascii_lowercase();
        let digits = lower
            .strip_prefix("vel")
            .or_else(|| lower.strip_prefix('v'));
        if let Some(d) = digits
            && let Ok(v) = d.parse::<u8>()
            && (1..=127).contains(&v)
        {
            return Some(v);
        }
    }
    None
}

fn parse_rr_token(stem: &str) -> Option<u8> {
    for tok in stem.split(['_', '-', ' ']) {
        let lower = tok.to_ascii_lowercase();
        if let Some(d) = lower.strip_prefix("rr")
            && let Ok(r) = d.parse::<u8>()
            && r > 0
        {
            return Some(r);
        }
    }
    None
}

/// Per-part authoritative `PatchDocument` session state: `moose_core::undo::History`,
/// `moose_core::compare::Compare<AbSnapshot>`, group/zone authoring metadata,
/// cached waveform peak envelopes, script source/diagnostic buffers, and
/// `.kontra.delta` serialization.
#[derive(Debug)]
pub struct PartEditorState {
    pub base_path: String,
    pub base_hash: String,
    pub format_tag: String,
    pub history: EditHistory,
    /// Real A/B Original-vs-Edited compare state (`second() == true` => Original live).
    pub ab: Compare<AbSnapshot>,
    /// Unmodified baseline captured at load (before the first user edit).
    pub baseline: Option<AbSnapshot>,
    /// Authoritative instrument mix `(gain, pan, tune_semitones)` kept in lockstep with Engine.
    pub instrument_mix: (f32, f32, f32),
    /// Pinned user overrides (for `EditOp::PinOverride`).
    pub pinned_overrides: HashSet<(EditScope, u16)>,
    pub group_mutes: Vec<bool>,
    pub group_solos: Vec<bool>,
    pub mpe_curve: [f32; 5],
    /// Real sample display names indexed by zone index.
    pub zone_sample_names: Vec<String>,
    /// Saved `(vel_lo, vel_hi)` for each purged zone (`None` = active, `Some` = purged).
    pub zone_purged: Vec<Option<(u8, u8)>>,
    /// Slice marker frame offsets indexed by zone index.
    pub zone_slices: Vec<Vec<u32>>,
    /// Authorable performance macros on this part.
    pub macros: Vec<EditorMacro>,
    /// The peaks of every zone the editor has shown, and those of the ones it had open.
    pub peak_cache: PeakCache,
    pub open_peaks: PeakCache,
    /// The zones whose waveform the editor shows; every snapshot carries a clone.
    pub peak_wants: PeakWants,
    pub(crate) script_contexts: Vec<crate::instrument::ScriptContext>,
    pub(crate) direct_fallback: Option<Box<kontra_ui_model::Interface>>,
    #[cfg(feature = "compat")]
    pub(crate) detached_waves: crate::ui::Waves,
    pub(crate) rebuild_script_view: bool,
    pub(crate) active_lua: Vec<Option<ActiveLua>>,
    pub(crate) alternate_values: HashMap<usize, Vec<String>>,
    #[cfg(feature = "compat")]
    pub(crate) base_pedal: kontra_engine::SustainPedal,
    #[cfg(feature = "compat")]
    pub(crate) active_ksp: Vec<Option<crate::instrument::ActiveKsp>>,
    pub script_names: Vec<String>,
    pub script_languages: Vec<String>,
    pub script_sources: Vec<String>,
    pub script_bypassed: Vec<bool>,
    pub script_diagnostics: Vec<Vec<(u32, String)>>,
    pub revision: u64,
    /// Latest live engine readback frame returned from the audio thread.
    pub edit_frame: Option<Box<EditFrame>>,
    /// Spare pre-allocated readback frame waiting to be sent to audio thread.
    pub edit_spare: Option<Box<EditFrame>>,
    /// Highest audio `ui_epoch` captured in `edit_frame`.
    pub edit_epoch_seen: u64,
    /// Set when an edit landed and a fresh readback should be requested.
    pub edit_dirty: bool,
    /// `true` once the current edit state has been persisted via `SaveDelta`
    /// (cleared on any subsequent edit, undo, or redo).
    pub delta_saved: bool,
    /// Sound-tab envelope & filter/EQ edits recorded for session persistence.
    pub sound_edits: Vec<crate::state::SavedSoundEdit>,
    /// Touched direct-bound face controls (`Binding::Param` / `Cc` / `Macro`) for session persistence.
    pub direct_controls: Vec<crate::state::SavedDirectControl>,
}

impl Default for PartEditorState {
    fn default() -> Self {
        Self {
            base_path: String::new(),
            base_hash: String::new(),
            format_tag: String::new(),
            history: EditHistory::default(),
            ab: Compare::default(),
            baseline: None,
            instrument_mix: (1.0, 0.0, 0.0),
            pinned_overrides: HashSet::new(),
            group_mutes: Vec::new(),
            group_solos: Vec::new(),
            mpe_curve: [0.0, 0.25, 0.5, 0.75, 1.0],
            zone_sample_names: Vec::new(),
            zone_purged: Vec::new(),
            zone_slices: Vec::new(),
            macros: Vec::new(),
            peak_cache: PeakCache::new(PeakDetail::ROW),
            open_peaks: PeakCache::new(PeakDetail::OPEN),
            peak_wants: PeakWants::default(),
            script_contexts: Vec::new(),
            direct_fallback: None,
            #[cfg(feature = "compat")]
            detached_waves: crate::ui::Waves::default(),
            rebuild_script_view: false,
            active_lua: Vec::new(),
            alternate_values: HashMap::new(),
            #[cfg(feature = "compat")]
            base_pedal: kontra_engine::SustainPedal::default(),
            #[cfg(feature = "compat")]
            active_ksp: Vec::new(),
            script_names: Vec::new(),
            script_languages: Vec::new(),
            script_sources: Vec::new(),
            script_bypassed: Vec::new(),
            script_diagnostics: Vec::new(),
            revision: 0,
            edit_frame: None,
            edit_spare: None,
            edit_epoch_seen: 0,
            edit_dirty: false,
            delta_saved: false,
            sound_edits: Vec::new(),
            direct_controls: Vec::new(),
        }
    }
}

impl PartEditorState {
    /// Records and coalesces a Sound-tab edit by `(group, param)`, always
    /// moving the newest edit to the back so mixed `Some(g)` / `None` replay
    /// preserves exact chronological precedence.
    pub fn record_sound_edit(
        &mut self,
        group: Option<usize>,
        param: crate::sound::Param,
        value: f64,
    ) {
        if !value.is_finite() {
            return;
        }
        self.sound_edits
            .retain(|e| !(e.param == param && (group.is_none() || e.group == group)));
        self.sound_edits.push(crate::state::SavedSoundEdit {
            group,
            param,
            value,
        });
    }

    /// Removes earlier Sound-tab envelope edits superseded by an Editor Mode
    /// `SetGroupEnvelope` on `group`.
    pub fn clear_group_envelope_sound_edits(&mut self, group: usize) {
        use crate::sound::Param as P;
        self.sound_edits.retain(|e| {
            let is_env = matches!(
                e.param,
                P::Attack | P::Hold | P::Decay | P::Sustain | P::Release
            );
            !(is_env && e.group == Some(group))
        });
    }

    /// Clears persisted per-part edits when a preset recall/restart replaces the part.
    pub fn clear_for_recall(&mut self) {
        self.sound_edits.clear();
        self.direct_controls.clear();
        self.history.clear();
        self.ab = Compare::default();
        self.baseline = None;
        self.zone_purged.clear();
        self.zone_slices.clear();
        self.macros.clear();
        self.pinned_overrides.clear();
        self.delta_saved = false;
    }

    /// Records and coalesces a direct-bound face widget edit (`Binding::Param` / `Cc` / `Macro`).
    pub fn record_direct_control(&mut self, widget: String, index: usize, value: f64) {
        if !value.is_finite() {
            return;
        }
        if !widget.is_empty() {
            self.direct_controls.retain(|c| c.widget != widget);
        } else {
            self.direct_controls
                .retain(|c| !(c.widget.is_empty() && c.index == index));
        }
        self.direct_controls.push(crate::state::SavedDirectControl {
            widget,
            index,
            value,
        });
    }

    /// Initializes group/script metadata when a part loads.
    pub fn init_for_load(
        &mut self,
        format_tag: String,
        group_count: usize,
        scripts: Vec<(String, String, String)>,
    ) {
        self.format_tag = format_tag;
        self.group_mutes = vec![false; group_count];
        self.group_solos = vec![false; group_count];
        self.script_contexts.clear();
        self.script_names.clear();
        self.script_languages.clear();
        self.script_sources.clear();
        self.script_bypassed.clear();
        self.script_diagnostics.clear();
        for (name, lang, src) in scripts {
            self.script_names.push(name);
            self.script_languages.push(lang);
            self.script_sources.push(src);
            self.script_bypassed.push(false);
            self.script_diagnostics.push(Vec::new());
        }
        self.revision = self.revision.wrapping_add(1);
    }

    /// Computes effective mute for group `g` (`muted || (any_solo && !solo)`).
    #[must_use]
    pub fn effective_group_mute(&self, g: usize) -> bool {
        let any_solo = self.group_solos.iter().any(|&s| s);
        let muted = self.group_mutes.get(g).copied().unwrap_or(false);
        let solo = self.group_solos.get(g).copied().unwrap_or(false);
        muted || (any_solo && !solo)
    }

    /// Sets or clears a pinned parameter override.
    pub fn set_override_pinned(&mut self, scope: EditScope, param: u16, pinned: bool) {
        if pinned {
            self.pinned_overrides.insert((scope, param));
        } else {
            self.pinned_overrides.remove(&(scope, param));
        }
    }

    #[must_use]
    pub fn is_override_pinned(&self, scope: EditScope, param: u16) -> bool {
        self.pinned_overrides.contains(&(scope, param))
    }

    #[must_use]
    pub fn override_count(&self) -> usize {
        self.pinned_overrides.len()
    }

    #[must_use]
    pub fn is_zone_purged(&self, zone: usize) -> bool {
        self.zone_purged.get(zone).is_some_and(Option::is_some)
    }

    /// Records an edit delta into the `moose_core::undo::History`-backed log
    /// and returns `(is_rt_lane, swap_revision)`.
    pub fn record_delta(
        &mut self,
        tx_id: u64,
        forward: EditOp,
        before: BeforeSnapshot,
    ) -> (bool, Option<u64>) {
        if let EditOp::PinOverride {
            scope,
            param,
            pinned,
        } = forward
        {
            self.set_override_pinned(scope, param, pinned);
        }
        let rt = forward.is_rt_param_lane();
        self.history.push_delta(tx_id, forward, before);
        self.delta_saved = false;
        self.revision = self.revision.wrapping_add(1);
        let rev = (!rt).then_some(self.revision);
        (rt, rev)
    }

    /// Marks the current edit state as persisted via `SaveDelta` and bumps the
    /// snapshot revision so standalone dirty checks clear immediately.
    pub fn mark_delta_saved(&mut self) {
        self.delta_saved = true;
        self.revision = self.revision.wrapping_add(1);
    }

    /// Applies an edit operation with a pure `EditOp` inverse.
    pub fn apply(&mut self, tx_id: u64, forward: EditOp, inverse: EditOp) -> (bool, Option<u64>) {
        self.record_delta(tx_id, forward, BeforeSnapshot::Op(inverse))
    }

    /// Exports the current session as a `.kontra.delta` TOML string.
    ///
    /// # Errors
    /// Returns a TOML serialization error if encoding fails.
    pub fn save_delta_toml(&self) -> Result<String, String> {
        self.history
            .to_delta_patch(&self.base_path, &self.base_hash)
            .to_toml()
            .map_err(|e| e.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn edit_history_uses_moose_undo_coalesces_drags_and_preserves_ops_across_ab() {
        let mut h = EditHistory::default();
        let inv = EditOp::SetModRouteDepth {
            group: 0,
            route: 0,
            depth: 0.2,
        };
        h.push(
            42,
            EditOp::SetModRouteDepth {
                group: 0,
                route: 0,
                depth: 0.5,
            },
            inv.clone(),
        );
        h.push(
            42,
            EditOp::SetModRouteDepth {
                group: 0,
                route: 0,
                depth: 0.85,
            },
            EditOp::SetModRouteDepth {
                group: 0,
                route: 0,
                depth: 0.5,
            },
        );
        assert_eq!(h.delta_count(), 1);
        assert_eq!(h.undo_label(), "Modulation Depth");
        assert!(!h.is_ab_original());
        assert!(h.toggle_ab());
        // Toggling to Original MUST NEVER erase committed_ops / active_ops!
        assert_eq!(h.committed_ops().len(), 1);
        assert_eq!(h.active_ops().len(), 1);
        assert!(!h.toggle_ab());
        assert_eq!(h.active_ops().len(), 1);

        let undone = h.undo().expect("undo op");
        assert_eq!(undone, inv);
        assert!(h.can_redo());
        assert_eq!(h.redo_label(), "Modulation Depth");
        let redone = h.redo().expect("redo op");
        assert_eq!(
            redone,
            EditOp::SetModRouteDepth {
                group: 0,
                route: 0,
                depth: 0.85
            }
        );
    }

    #[test]
    fn edit_history_enforces_step_bound() {
        let mut h = EditHistory::with_limits(3, MAX_UNDO_BYTES);
        for i in 0..5u8 {
            h.push(
                0,
                EditOp::SetGroupMute {
                    group: usize::from(i),
                    muted: true,
                },
                EditOp::SetGroupMute {
                    group: usize::from(i),
                    muted: false,
                },
            );
        }
        assert_eq!(h.delta_count(), 3);
        assert_eq!(h.committed_ops().len(), 3);
    }

    #[test]
    fn auto_map_parses_notes_velocity_rr_and_fills_gaps() {
        let files = vec![
            "violin_C3_v064_rr1.wav".to_owned(),
            "violin_G3_v100_rr1.wav".to_owned(),
            "violin_C3_v064_rr2.wav".to_owned(),
        ];
        let mapped = auto_map_filenames(&files);
        assert_eq!(mapped.len(), 3);
        let first = mapped.first().expect("first");
        let second = mapped.get(1).expect("second");
        let third = mapped.get(2).expect("third");
        assert_eq!(first.root, 48); // C3
        assert_eq!(second.root, 55); // G3
        assert_eq!(first.key_hi, 51); // midpoint gap fill
        assert_eq!(second.key_lo, 52);
        assert_eq!(third.rr_group, 2);
    }

    #[test]
    fn delta_patch_atomic_write_and_read_roundtrips() {
        let dir = std::env::temp_dir().join(format!(
            "kontra_delta_io_{}_{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        let path = dir.join("test.kontra.delta");
        let patch = DeltaPatch::new(
            "strings.nki",
            "sha256:0011",
            vec![EditOp::SetInstrumentMix {
                volume_db: -3.5,
                pan: 0.2,
                tune_semitones: 1.0,
            }],
        );
        write_delta_patch(&path, &patch).expect("atomic write delta");
        let loaded = read_delta_patch(&path).expect("read delta");
        assert_eq!(loaded, patch);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn part_editor_state_coordinates_lanes_pins_and_delta() {
        let mut st = PartEditorState {
            base_path: "strings.nki".to_owned(),
            base_hash: "sha256:0011".to_owned(),
            ..PartEditorState::default()
        };
        let scope = EditScope::Group { part: 0, group: 0 };
        let (rt1, rev1) = st.apply(
            1,
            EditOp::SetModRouteDepth {
                group: 0,
                route: 0,
                depth: 0.75,
            },
            EditOp::SetModRouteDepth {
                group: 0,
                route: 0,
                depth: 0.25,
            },
        );
        assert!(rt1 && rev1.is_none());
        let (rt2, rev2) = st.apply(
            0,
            EditOp::PinOverride {
                scope,
                param: 3,
                pinned: true,
            },
            EditOp::PinOverride {
                scope,
                param: 3,
                pinned: false,
            },
        );
        assert!(!rt2 && rev2.is_some());
        assert!(st.is_override_pinned(scope, 3));
        assert_eq!(st.override_count(), 1);
        let toml = st.save_delta_toml().expect("delta toml");
        let parsed = DeltaPatch::from_toml(&toml).expect("parse delta");
        assert_eq!(parsed.ops.len(), 2);
    }
}
