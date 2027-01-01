//! KONTRA v3: the plugin shell (07-APP.md §3). moose's CLAP and VST3 glue
//! over [`kontra_host::rack`] and the [`kontra_ui`] editor. The shell stamps
//! host events with their frame offset, hands them to the rack, copies the
//! rack's output pairs to the host's ports and keeps the project state.
//! It holds no engine logic of its own.
//!
//! Threads: the host's audio thread owns [`Dsp`] (the rack's audio side);
//! [`Tick`] runs on moose's task pool and owns the rack's control side
//! behind a mutex the audio thread never sees.

mod align;
mod diagnostics_report;
mod editor;
mod folder;
mod follow;
mod frames;
mod host_notes;
mod input;
mod look;
mod macros;
#[cfg(test)]
mod playtest;
mod readout;
mod single;
#[cfg(test)]
mod tests;

use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError, RwLock, TryLockError};
use std::time::Duration;

use kontra_host::rack::{Event, Rack, RackAudio, RenderMode, Store, StoreConfig};
use kontra_host::state::Saved;
use kontra_host::view::Interfaces;
use moose::core::{BusActivation, BusRouting, LosslessEventRef};
use moose::prelude::*;

/// Plugin vendor identity (matches `moose.toml` `[vendor]`).
#[cfg(feature = "compat")]
pub const VENDOR: &str = "DerpcatMusic";
#[cfg(not(feature = "compat"))]
pub const VENDOR: &str = "Matari Audio";

/// Plugin display name (matches `moose.toml` `[[plugin]].name` for each edition).
#[cfg(feature = "compat")]
pub const NAME: &str = "KONTRA";
/// Plugin display name for the zero-DRM open-source edition (`Matari-Audio/kontra-core`).
#[cfg(not(feature = "compat"))]
pub const NAME: &str = "KONTRA Core";

/// Homepage URL for this build edition (`matari` / zero-DRM open-source vs default `compat`).
#[cfg(not(feature = "compat"))]
pub const URL: &str = "https://github.com/Matari-Audio/kontra-core";
/// Homepage URL for this build edition (`matari` / zero-DRM open-source vs default `compat`).
#[cfg(feature = "compat")]
pub const URL: &str = "https://github.com/DerpcatMusic/KONTRA";

/// Human-readable edition label (`Matari Audio Open Source` when built without `compat`).
#[cfg(not(feature = "compat"))]
pub const EDITION: &str = "Matari Audio Open Source";
/// Human-readable edition label (`Compat` when proprietary format adapters are enabled).
#[cfg(feature = "compat")]
pub const EDITION: &str = "Compat";

/// The build as About shows it (stamped by build.rs), with the changelog.
pub const BUILD: kontra_ui::app::Build = kontra_ui::app::Build {
    version: env!("CARGO_PKG_VERSION"),
    revision: env!("KONTRA_REVISION"),
    built: env!("KONTRA_BUILT"),
    target: env!("KONTRA_TARGET"),
    formats: env!("KONTRA_FORMATS"),
    changelog: include_str!("../../CHANGELOG.md"),
};

/// Stereo outputs the plugin offers: one per rack part.
pub const OUTPUTS: usize = kontra_host::rack::OUTPUTS;

/// Default `bus_layouts()` index for the standalone desktop executable:
/// Stereo (`st.1`, 2 channels) so standard stereo audio devices open cleanly
/// without a 32-channel mismatch warning while all mixer channels fold into Master.
pub const STANDALONE_BUS_LAYOUT: usize = 1;

/// The standalone's CPAL/ALSA callback runs on an ordinary thread (TS, nice
/// 19); desktop load can then miss the 11 ms deadline and print
/// `Buffer underrun/overrun occurred`. Raise that audio thread to SCHED_FIFO
/// once when `ulimit -r` permits it (DAW builds leave host scheduling alone).
#[cfg(all(feature = "standalone", target_os = "linux"))]
fn raise_standalone_audio_priority() {
    use std::sync::OnceLock;
    static PRIORITY: OnceLock<Option<i32>> = OnceLock::new();
    // Read the environment once; later audio callbacks only read this cache.
    let Some(prio) = *PRIORITY.get_or_init(|| {
        let raw = std::env::var("KONTRA_STANDALONE_RT_PRIO").ok();
        match raw.as_deref() {
            Some("off" | "0") => None,
            other => Some(
                other
                    .and_then(|v| v.parse::<i32>().ok())
                    .filter(|&p| (1..=98).contains(&p))
                    .unwrap_or(80),
            ),
        }
    }) else {
        return;
    };
    std::thread_local! {
        static RAISED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    }
    if RAISED.replace(true) {
        return;
    }
    // SAFETY: pid 0 and sched_setscheduler only change the calling audio
    // thread; failure is ignored and audio keeps running normally.
    #[allow(unsafe_code)]
    unsafe {
        let param = libc::sched_param {
            sched_priority: prio,
        };
        let _ = libc::sched_setscheduler(0, libc::SCHED_FIFO, &param);
    }
}

#[cfg(not(all(feature = "standalone", target_os = "linux")))]
fn raise_standalone_audio_priority() {}

#[derive(Clone, Copy)]
struct OutputGain {
    start: f32,
    target: f32,
    alpha: f32,
    settled: bool,
}

fn copy_output_channel(
    out: &mut [f32],
    pair: &[[f32; 2]],
    side: usize,
    gain: OutputGain,
    peak: &mut f32,
) -> f32 {
    if gain.settled {
        for (o, frame) in out.iter_mut().zip(pair) {
            let x = frame.get(side).copied().unwrap_or(0.0);
            *o = x * gain.target;
            *peak = peak.max(o.abs());
        }
        gain.target
    } else {
        let mut g = gain.start;
        for (o, frame) in out.iter_mut().zip(pair) {
            g += (gain.target - g) * gain.alpha;
            let x = frame.get(side).copied().unwrap_or(0.0);
            *o = x * g;
            *peak = peak.max(o.abs());
        }
        if (g - gain.target).abs() <= 1e-6 {
            gain.target
        } else {
            g
        }
    }
}

fn active_outputs_mask(routing: &BusRouting, total_channels: usize) -> u16 {
    if routing.output_count() > 0 {
        let mut mask = 1u16;
        for (i, route) in routing.outputs().take(OUTPUTS).enumerate() {
            let active = route.channel_count() >= 2
                && route.channel_start() + 2 <= total_channels
                && route.activation() != BusActivation::Inactive;
            if active {
                mask |= 1u16 << i;
            }
        }
        return mask;
    }
    let pairs = (total_channels / 2).clamp(1, OUTPUTS);
    if pairs >= OUTPUTS {
        u16::MAX
    } else {
        (1u16 << pairs) - 1
    }
}

/// Host events one block takes; more in one block are dropped and counted.
const EVENTS: usize = RackAudio::INPUT_EVENTS;

/// Frames rendered at once, well inside the engine's look-ahead.
const CHUNK: usize = 1024;

#[derive(Params)]
#[params(
    pre_save = "capture",
    post_load = "restore",
    presentation = "macro_presentation",
    presentation_revision = "macro_revision",
    presentation_change = "macro_renamed"
)]
pub struct KontraParams {
    #[param(
        id = 0,
        name = "Volume",
        range = "linear(-60, 6)",
        default = 0.0,
        unit = "dB",
        smooth = "exp(5)"
    )]
    pub volume: FloatParam,
    /// Holds the earlier parts so every part sounds on the beat, and
    /// reports the latest part's attack delay as the plugin's latency.
    #[param(id = 1, name = "Auto-align", default = false)]
    pub align: BoolParam,
    /// Host automation slots, Kontakt's: a script's control takes the slot
    /// its `AUTOMATION_ID` names, and a control the player moves takes a
    /// free one ([`macros`]). Slot n is host id 2 + n, so sessions saved
    /// with the earlier eight macros keep theirs.
    #[param(id = 2, name = "#{i:03}", range = "linear(0, 1)", default = 0.0)]
    pub slots: [FloatParam; 512],
    /// The rack as JSON ([`Saved`]): parts, presets, mix.
    #[persist = "rack"]
    pub saved: RwLock<String>,
    /// The editor's view as JSON ([`kontra_host::state::SavedView`]).
    #[persist = "editor"]
    pub look: RwLock<String>,
    /// Which panel control each macro moves ([`macros::write`]).
    #[persist = "macros"]
    pub macros: RwLock<String>,
    #[skip]
    pub shared: Shared,
    #[meter]
    pub level: MeterSlot,
}

use KontraParamsParamId as P;

/// Maximum time `KontraParams::capture` waits for a short non-load tick before
/// falling back to the revisioned committed snapshot + pending edit journal.
/// Kept strictly under 50 ms so the DAW host thread never stalls while still
/// allowing normal short ticks (~20 ms) to finish cleanly.
const CAPTURE_LOCK_WAIT: Duration = Duration::from_millis(35);

/// Coordinates `KontraParams::capture` with [`Tick`] without spinning or
/// unbounded blocking: `capture` waits briefly on `cv` only during short ticks
/// and returns immediately while a slow load holds the rack.
#[derive(Default)]
struct RackGate {
    state: Mutex<GateState>,
    cv: Condvar,
}

#[derive(Default)]
struct GateState {
    busy: usize,
    holding: bool,
}

struct GateGuard<'a>(&'a RackGate);

impl Drop for GateGuard<'_> {
    fn drop(&mut self) {
        let mut s = lock(&self.0.state);
        s.busy = s.busy.saturating_sub(1);
        if s.busy == 0 {
            s.holding = false;
            self.0.cv.notify_all();
        }
    }
}

impl RackGate {
    fn enter(&self) -> GateGuard<'_> {
        lock(&self.state).busy += 1;
        GateGuard(self)
    }

    fn is_holding(&self) -> bool {
        lock(&self.state).holding
    }

    fn set_holding(&self, holding: bool) {
        let mut s = lock(&self.state);
        if s.holding != holding {
            s.holding = holding;
            self.cv.notify_all();
        }
    }

    /// Waits up to `timeout` while another holder owns `rack` (immediately
    /// waking via `cv` when a `GateGuard` drops, or retrying `try_lock` briefly
    /// if a caller locked `rack` without entering the gate); returns `None` if
    /// a slow load/restore holds the rack or the deadline expires.
    fn acquire_rack_timeout<'a>(
        &self,
        rack: &'a Mutex<Option<Rack>>,
        timeout: Duration,
    ) -> Option<MutexGuard<'a, Option<Rack>>> {
        let deadline = std::time::Instant::now() + timeout;
        loop {
            match rack.try_lock() {
                Ok(guard) => return Some(guard),
                Err(TryLockError::Poisoned(e)) => return Some(e.into_inner()),
                Err(TryLockError::WouldBlock) => {}
            }
            let remaining = deadline.checked_duration_since(std::time::Instant::now())?;
            if remaining.is_zero() {
                return None;
            }
            let s = lock(&self.state);
            if s.holding {
                return None;
            }
            let wait = if s.busy > 0 {
                remaining
            } else {
                remaining.min(Duration::from_millis(2))
            };
            let _ = self
                .cv
                .wait_timeout(s, wait)
                .unwrap_or_else(PoisonError::into_inner);
        }
    }
}

/// Immutable [`editor::Snapshot`] publication slot. Readers (`KontraView::build`)
/// clone the current `Arc` via `try_load` without ever blocking behind `Tick::run`,
/// and `Tick::run` publishes outside the rack lock (dropping the old `Arc` outside
/// this mutex too).
pub(crate) struct SnapshotSlot {
    current: Mutex<Arc<editor::Snapshot>>,
    open_epoch: AtomicU64,
    ready_epoch: AtomicU64,
}

impl Default for SnapshotSlot {
    fn default() -> Self {
        Self {
            current: Mutex::new(Arc::new(editor::Snapshot::default())),
            open_epoch: AtomicU64::new(0),
            ready_epoch: AtomicU64::new(0),
        }
    }
}

impl SnapshotSlot {
    pub(crate) fn open_epoch(&self) -> u64 {
        self.open_epoch.load(Ordering::Acquire)
    }

    pub(crate) fn bump_open_epoch(&self) -> u64 {
        self.open_epoch.fetch_add(1, Ordering::AcqRel) + 1
    }

    #[cfg(test)]
    pub(crate) fn is_ready(&self) -> bool {
        self.ready_epoch.load(Ordering::Acquire) == self.open_epoch.load(Ordering::Acquire)
    }

    pub(crate) fn load(&self) -> Arc<editor::Snapshot> {
        Arc::clone(&lock(&self.current))
    }

    pub(crate) fn try_load(&self) -> Option<Arc<editor::Snapshot>> {
        self.current.try_lock().ok().map(|g| Arc::clone(&*g))
    }

    /// Publishes `next` for `epoch`, advancing `ready_epoch` only if the editor
    /// was not reopened while the snapshot was being prepared.
    pub(crate) fn publish_for(&self, epoch: u64, next: Arc<editor::Snapshot>) {
        let old = {
            let mut slot = lock(&self.current);
            std::mem::replace(&mut *slot, next)
        };
        drop(old);
        if self.open_epoch.load(Ordering::Acquire) == epoch {
            self.ready_epoch.store(epoch, Ordering::Release);
        }
    }

    /// Publishes a report-only snapshot while the editor is closed without
    /// marking any newer opening ready.
    pub(crate) fn publish_report(&self, next: Arc<editor::Snapshot>) {
        let old = {
            let mut slot = lock(&self.current);
            std::mem::replace(&mut *slot, next)
        };
        drop(old);
    }
}

/// Whether this plugin build declares a host MIDI output port (`moose.toml`: `midi_output = false`).
pub(crate) const MIDI_OUTPUT_SUPPORTED: bool = false;

/// Per-slot persisted & live articulation selection/order state keyed by stable keyswitch MIDI note.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct PartArticulationState {
    pub generation: u64,
    pub active: Option<u8>,
    pub default_key: Option<u8>,
    pub order: Vec<u8>,
}

struct QueuedRequest {
    rev: u64,
    req: Request,
}

/// Stable host slot targeted by `req`, when the command operates on a specific part slot.
fn target_slot_of(req: &Request) -> Option<usize> {
    use kontra_ui::app::Action;
    match req {
        Request::Ui(edit) => edit.slot,
        Request::Edit { part, .. }
        | Request::UndoEdit(part)
        | Request::RedoEdit(part)
        | Request::ToggleAb(part)
        | Request::SaveDelta(part) => Some(*part),
        Request::Browse(
            Action::Replace { part, .. }
            | Action::Switch { part, .. }
            | Action::Step { part, .. }
            | Action::Preset { part, .. },
        ) => Some(*part),
        Request::Browse(Action::Load {
            into: Some(part), ..
        }) => Some(*part),
        _ => None,
    }
}

/// Resolves a part's Perform-projected articulations with persisted user order,
/// default keyswitch, and currently active keyswitch. Non-playable (filter-only)
/// derivations are returned verbatim without allowing mutations.
pub(crate) fn resolve_articulations(
    proj: &kontra_host::state::PerformProjection,
    state: Option<&PartArticulationState>,
) -> (Vec<(String, Option<u8>)>, usize, usize) {
    if !proj.articulations_playable {
        return (proj.articulations.clone(), 0, 0);
    }
    let mut ordered: Vec<(String, Option<u8>)> = Vec::with_capacity(proj.articulations.len());
    if let Some(st) = state
        && !st.order.is_empty()
    {
        for &ks in &st.order {
            if let Some(entry) = proj.articulations.iter().find(|(_, k)| *k == Some(ks))
                && !ordered.iter().any(|(_, k)| *k == Some(ks))
            {
                ordered.push(entry.clone());
            }
        }
    }
    for entry in &proj.articulations {
        if !ordered
            .iter()
            .any(|(_, k)| *k == entry.1 && entry.1.is_some())
        {
            ordered.push(entry.clone());
        }
    }
    let default_idx = state
        .and_then(|st| st.default_key)
        .and_then(|ks| ordered.iter().position(|(_, k)| *k == Some(ks)))
        .unwrap_or_else(|| {
            proj.default_articulation
                .min(ordered.len().saturating_sub(1))
        });
    let active_idx = state
        .and_then(|st| st.active)
        .and_then(|ks| ordered.iter().position(|(_, k)| *k == Some(ks)))
        .unwrap_or(default_idx);
    (ordered, active_idx, default_idx)
}

/// Dispatches native UI actions that span rack state and plugin-level shared
/// preferences (`Duplicate`, `Velocity`, `MidiThru`, and keyswitch-backed
/// `Articulation` / `DefaultArticulation` / `MoveArticulation`), delegating
/// all other edits to [`editor::apply`].
pub(crate) fn dispatch_native_ui_action(
    p: &KontraParams,
    rack: &mut Rack,
    edit: editor::Edit,
    report: &mut Vec<String>,
) {
    use kontra_ui::app::Action;
    match &edit.action {
        Action::Duplicate(_) => {
            let Some(slot) = edit.slot else {
                return;
            };
            let src_gen = rack.part_generation(slot);
            match rack.duplicate_part(slot) {
                Ok(dest) => {
                    if let (Some(old_gen), Some(new_gen)) = (src_gen, rack.part_generation(dest)) {
                        let copied_vel = lock(&p.shared.part_velocity)
                            .get(&slot)
                            .copied()
                            .filter(|&(g, _)| g == old_gen)
                            .map(|(_, v)| v);
                        if let Some(vel) = copied_vel {
                            lock(&p.shared.part_velocity).insert(dest, (new_gen, vel));
                        }
                        let copied_art = lock(&p.shared.part_articulations)
                            .get(&slot)
                            .filter(|s| s.generation == old_gen)
                            .cloned();
                        if let Some(mut art) = copied_art {
                            art.generation = new_gen;
                            lock(&p.shared.part_articulations).insert(dest, art);
                        }
                    }
                }
                Err(err) => {
                    report.push(format!("Could not duplicate part {}: {err}", slot + 1));
                }
            }
        }
        Action::Velocity(_, vel) => {
            let Some(slot) = edit.slot else {
                return;
            };
            if let Some(generation) = rack.part_generation(slot) {
                lock(&p.shared.part_velocity).insert(slot, (generation, (*vel).min(127)));
            }
        }
        Action::MidiThru(on) => {
            if !MIDI_OUTPUT_SUPPORTED {
                p.shared.midi_thru.store(false, Ordering::Release);
                if *on {
                    report.push(
                        "MIDI Thru is unavailable: this KONTRA build does not expose a host MIDI output port."
                            .to_string(),
                    );
                }
            } else {
                p.shared.midi_thru.store(*on, Ordering::Release);
            }
        }
        Action::Articulation(_, idx) => {
            let Some(slot) = edit.slot else {
                return;
            };
            let Some(generation) = rack.part_generation(slot) else {
                return;
            };
            let Some(proj) = rack.perform_projection(slot) else {
                return;
            };
            if !proj.articulations_playable {
                return;
            }
            let target_ks = {
                let map = lock(&p.shared.part_articulations);
                let existing = map.get(&slot).filter(|s| s.generation == generation);
                let (items, _, _) = resolve_articulations(&proj, existing);
                items.get(*idx).and_then(|&(_, k)| k)
            };
            if let Some(ks) = target_ks {
                let _ = rack.trigger_articulation(slot, ks);
                let mut map = lock(&p.shared.part_articulations);
                let entry = map.entry(slot).or_default();
                if entry.generation != generation {
                    *entry = PartArticulationState {
                        generation,
                        ..Default::default()
                    };
                }
                entry.active = Some(ks);
            }
        }
        Action::DefaultArticulation(_, idx) => {
            let Some(slot) = edit.slot else {
                return;
            };
            let Some(generation) = rack.part_generation(slot) else {
                return;
            };
            let Some(proj) = rack.perform_projection(slot) else {
                return;
            };
            if !proj.articulations_playable {
                return;
            }
            let mut map = lock(&p.shared.part_articulations);
            let existing = map.get(&slot).filter(|s| s.generation == generation);
            let (items, _, _) = resolve_articulations(&proj, existing);
            if let Some(ks) = items.get(*idx).and_then(|&(_, k)| k) {
                let entry = map.entry(slot).or_default();
                if entry.generation != generation {
                    *entry = PartArticulationState {
                        generation,
                        ..Default::default()
                    };
                }
                entry.default_key = Some(ks);
            }
        }
        Action::MoveArticulation { from, to, .. } => {
            let Some(slot) = edit.slot else {
                return;
            };
            let Some(generation) = rack.part_generation(slot) else {
                return;
            };
            let Some(proj) = rack.perform_projection(slot) else {
                return;
            };
            if !proj.articulations_playable {
                return;
            }
            let mut map = lock(&p.shared.part_articulations);
            let existing = map.get(&slot).filter(|s| s.generation == generation);
            let (items, _, _) = resolve_articulations(&proj, existing);
            let mut keys: Vec<u8> = items.iter().filter_map(|&(_, k)| k).collect();
            if *from < keys.len() && *to < keys.len() && *from != *to {
                let moved = keys.remove(*from);
                keys.insert(*to, moved);
                let entry = map.entry(slot).or_default();
                if entry.generation != generation {
                    *entry = PartArticulationState {
                        generation,
                        ..Default::default()
                    };
                }
                entry.order = keys;
            }
        }
        Action::Remove(_) => {
            if let Some(slot) = edit.slot {
                lock(&p.shared.part_velocity).remove(&slot);
                lock(&p.shared.part_articulations).remove(&slot);
            }
            editor::apply(rack, edit);
        }
        _ => editor::apply(rack, edit),
    }
}

/// Returns `true` when `expected_gen` no longer matches the current occupant of `target_slot`.
fn is_stale_generation(rack: &Rack, req: &Request, expected_gen: Option<u64>) -> bool {
    let (Some(expected), Some(slot)) = (expected_gen, target_slot_of(req)) else {
        return false;
    };
    rack.part_generation(slot) != Some(expected)
}

#[derive(Clone)]
enum OverlayAction {
    Load {
        part: Option<usize>,
        path: std::path::PathBuf,
    },
    Ui {
        slot: Option<usize>,
        action: kontra_ui::app::Action,
        widget_name: String,
    },
    Edit {
        part: usize,
        tx_id: u64,
        op: kontra_protocol::edit::EditOp,
    },
    UndoEdit(usize),
    RedoEdit(usize),
    ToggleAb(usize),
}

struct OverlayEditState {
    undo: Vec<(u64, kontra_protocol::edit::EditOp)>,
    redo: Vec<(u64, kontra_protocol::edit::EditOp)>,
    ab_original: bool,
}

struct PendingOverlay {
    rev: u64,
    op: OverlayAction,
}

/// Revisioned state journal paired with `Shared::requests` so non-blocking
/// `KontraParams::capture()` during an in-flight load or restore returns in
/// bounded time AND preserves every pending edit/load in causal order.
struct StateJournal {
    rev: u64,
    base: Saved,
    /// True once `base` has been populated from `rack.save()`, `restore()`, or `build_rack()`.
    committed: bool,
    /// True when `base` diverged from `KontraParams::saved` (e.g. updated by `Tick::run()`).
    base_dirty: bool,
    restore_pending: bool,
    pending: Vec<PendingOverlay>,
}

impl Default for StateJournal {
    fn default() -> Self {
        Self {
            rev: 0,
            base: Saved::new(Vec::new()),
            committed: false,
            base_dirty: false,
            restore_pending: false,
            pending: Vec::new(),
        }
    }
}

impl StateJournal {
    fn next_rev(&mut self) -> u64 {
        self.rev = self.rev.wrapping_add(1).max(1);
        self.rev
    }

    fn record(&mut self, op: OverlayAction) -> u64 {
        let rev = self.next_rev();
        self.pending.push(PendingOverlay { rev, op });
        rev
    }

    fn merged(&self) -> Saved {
        let mut out = self.base.clone();
        let mut edits = Vec::new();
        for entry in &self.pending {
            apply_overlay(&mut out, &entry.op, &mut edits);
        }
        out
    }

    fn prune_applied(&mut self, applied_revs: &[u64]) {
        if !applied_revs.is_empty() {
            self.pending.retain(|op| !applied_revs.contains(&op.rev));
        }
    }
}

fn ensure_saved_part(saved: &mut Saved, slot: usize) -> Option<&mut kontra_host::state::SavedPart> {
    if slot >= kontra_protocol::MAX_PARTS {
        return None;
    }
    saved.parts.iter_mut().find(|p| p.part == slot)
}

fn ensure_console_channel(
    saved: &mut Saved,
    ch: u8,
) -> Option<&mut kontra_host::state::SavedConsoleChannel> {
    if usize::from(ch) >= kontra_protocol::MIXER_CHANNELS {
        return None;
    }
    if let Some(idx) = saved.console_channels.iter().position(|c| c.index == ch) {
        return saved.console_channels.get_mut(idx);
    }
    saved
        .console_channels
        .push(kontra_host::state::SavedConsoleChannel {
            index: ch,
            name: format!("Ch {}", u16::from(ch) + 1),
            visible: false,
            volume_db: 0.0,
            pan: 0.0,
            mute: false,
            solo: false,
            route: kontra_protocol::mixer::ChannelRoute::default(),
            mode: kontra_protocol::mixer::ChannelMode::default(),
            slots: Vec::new(),
        });
    saved.console_channels.last_mut()
}

fn console_target_mut(
    saved: &mut Saved,
    target: kontra_protocol::mixer::ConsoleTarget,
) -> Option<&mut kontra_host::state::SavedConsoleChannel> {
    match target {
        kontra_protocol::mixer::ConsoleTarget::Channel(ch) => ensure_console_channel(saved, ch),
        kontra_protocol::mixer::ConsoleTarget::Master => {
            Some(saved.master_channel.get_or_insert_with(|| {
                kontra_host::state::SavedConsoleChannel {
                    index: 0,
                    name: "Master".into(),
                    visible: true,
                    volume_db: 0.0,
                    pan: 0.0,
                    mute: false,
                    solo: false,
                    route: kontra_protocol::mixer::ChannelRoute::default(),
                    mode: kontra_protocol::mixer::ChannelMode::default(),
                    slots: Vec::new(),
                }
            }))
        }
    }
}

fn overlay_edit_state_mut<'a>(
    saved: &Saved,
    edits: &'a mut Vec<(usize, OverlayEditState)>,
    part: usize,
) -> Option<&'a mut OverlayEditState> {
    if let Some(idx) = edits.iter().position(|(p, _)| *p == part) {
        return edits.get_mut(idx).map(|(_, s)| s);
    }
    let saved_part = saved.parts.iter().find(|p| p.part == part)?;
    let undo = saved_part
        .editor_ops
        .iter()
        .cloned()
        .map(|op| (0, op))
        .collect();
    edits.push((
        part,
        OverlayEditState {
            undo,
            redo: Vec::new(),
            ab_original: false,
        },
    ));
    edits.last_mut().map(|(_, s)| s)
}

fn sync_overlay_editor_ops(saved: &mut Saved, part: usize, state: &OverlayEditState) {
    if let Some(p) = ensure_saved_part(saved, part) {
        // Never wipe committed `editor_ops` when A/B is toggled to Original.
        p.editor_ops = state.undo.iter().map(|(_, op)| op.clone()).collect();
    }
}

fn apply_overlay(
    saved: &mut Saved,
    op: &OverlayAction,
    edits: &mut Vec<(usize, OverlayEditState)>,
) {
    use kontra_ui::app::Action;
    match op {
        OverlayAction::Load { part, path } => {
            let slot = match *part {
                Some(s) if s < kontra_protocol::MAX_PARTS => s,
                Some(_) => return,
                None => {
                    let Some(free) = (0..kontra_protocol::MAX_PARTS)
                        .find(|s| !saved.parts.iter().any(|p| p.part == *s))
                    else {
                        return;
                    };
                    free
                }
            };
            edits.retain(|(p, _)| *p != slot);
            let mix = saved.parts.iter().find(|p| p.part == slot).map_or(
                kontra_host::rack::Mix::DEFAULT,
                |p| kontra_host::rack::Mix {
                    channel: p.channel,
                    output: p.output,
                    gain: p.gain,
                    pan: p.pan,
                    silent: false,
                },
            );
            saved.parts.retain(|p| p.part != slot);
            saved
                .parts
                .push(kontra_host::state::SavedPart::new(slot, path.clone(), mix));
        }
        OverlayAction::Edit { part, tx_id, op } => {
            if let Some(state) = overlay_edit_state_mut(saved, edits, *part) {
                state.ab_original = false;
                state.redo.clear();
                if *tx_id != 0
                    && let Some(top) = state.undo.last_mut()
                    && top.0 == *tx_id
                {
                    top.1 = op.clone();
                } else {
                    state.undo.push((*tx_id, op.clone()));
                }
                sync_overlay_editor_ops(saved, *part, state);
                if let Some(p) = ensure_saved_part(saved, *part) {
                    p.modified = true;
                }
            }
        }
        OverlayAction::UndoEdit(part) => {
            if let Some(state) = overlay_edit_state_mut(saved, edits, *part)
                && let Some(tx) = state.undo.pop()
            {
                state.redo.push(tx);
                state.ab_original = false;
                sync_overlay_editor_ops(saved, *part, state);
            }
        }
        OverlayAction::RedoEdit(part) => {
            if let Some(state) = overlay_edit_state_mut(saved, edits, *part)
                && let Some(tx) = state.redo.pop()
            {
                state.undo.push(tx);
                state.ab_original = false;
                sync_overlay_editor_ops(saved, *part, state);
            }
        }
        OverlayAction::ToggleAb(part) => {
            if let Some(state) = overlay_edit_state_mut(saved, edits, *part) {
                state.ab_original = !state.ab_original;
                sync_overlay_editor_ops(saved, *part, state);
            }
        }
        OverlayAction::Ui {
            slot,
            action,
            widget_name,
        } => match action {
            Action::ConsoleAddChannel => {
                if let Some(idx) = (0..kontra_protocol::MIXER_CHANNELS as u8).find(|&i| {
                    saved
                        .console_channels
                        .iter()
                        .all(|c| c.index != i || !c.visible)
                }) && let Some(ch) = ensure_console_channel(saved, idx)
                {
                    ch.visible = true;
                }
            }
            Action::ConsoleRemoveChannel(idx) => {
                if let Some(ch) = saved.console_channels.iter_mut().find(|c| c.index == *idx) {
                    ch.visible = false;
                }
            }
            Action::ConsoleVolume { channel, db } => {
                if let Some(ch) = ensure_console_channel(saved, *channel) {
                    ch.volume_db = (*db as f32).clamp(-60.0, 12.0);
                }
            }
            Action::ConsolePan { channel, pan } => {
                if let Some(ch) = ensure_console_channel(saved, *channel) {
                    ch.pan = (*pan as f32).clamp(-1.0, 1.0);
                }
            }
            Action::ConsoleMute { channel, mute } => {
                if let Some(ch) = ensure_console_channel(saved, *channel) {
                    ch.mute = *mute;
                }
            }
            Action::ConsoleSolo { channel, solo } => {
                if let Some(ch) = ensure_console_channel(saved, *channel) {
                    ch.solo = *solo;
                }
            }
            Action::ConsoleRoute { channel, route } => {
                if let Some(ch) = ensure_console_channel(saved, *channel) {
                    ch.route = *route;
                }
            }
            Action::ConsoleMode { channel, mode } => {
                if let Some(ch) = ensure_console_channel(saved, *channel) {
                    ch.mode = *mode;
                }
            }
            Action::ConsoleFxSwap { target, slot, ty } => {
                if let Some(ch) = console_target_mut(saved, *target) {
                    ch.slots.retain(|s| s.slot != *slot);
                    if let Some(ty) = ty
                        && let Some(kind) = kontra_host::kinds::all().get(usize::from(*ty))
                    {
                        ch.visible = true;
                        ch.slots.push(kontra_host::state::SavedConsoleSlot {
                            slot: *slot,
                            kind: kind.name.to_owned(),
                            bypassed: false,
                            params: Vec::new(),
                        });
                    }
                }
            }
            Action::ConsoleFxBypass {
                target,
                slot,
                bypassed,
            } => {
                if let Some(ch) = console_target_mut(saved, *target)
                    && let Some(fx) = ch.slots.iter_mut().find(|s| s.slot == *slot)
                {
                    fx.bypassed = *bypassed;
                }
            }
            Action::ConsoleFxParam {
                target,
                slot,
                param,
                norm,
            } => {
                if let Some(ch) = console_target_mut(saved, *target)
                    && let Some(fx) = ch.slots.iter_mut().find(|s| s.slot == *slot)
                {
                    if let Some(entry) = fx.params.iter_mut().find(|(id, _)| id == param) {
                        entry.1 = norm.clamp(0.0, 1.0);
                    } else {
                        fx.params.push((*param, norm.clamp(0.0, 1.0)));
                    }
                }
            }
            _ => {
                let Some(slot) = *slot else { return };
                match action {
                    Action::Remove(_) => {
                        edits.retain(|(p, _)| *p != slot);
                        saved.parts.retain(|p| p.part != slot);
                    }
                    Action::CcClearAll(_) => saved.cc_bindings.retain(|b| b.part != slot),
                    Action::Volume(_, db) => {
                        if let Some(p) = ensure_saved_part(saved, slot) {
                            p.gain = db_to_linear(*db as f32).clamp(0.0, 16.0);
                        }
                    }
                    Action::Pan(_, pan) => {
                        if let Some(p) = ensure_saved_part(saved, slot) {
                            p.pan = (*pan as f32).clamp(-1.0, 1.0);
                        }
                    }
                    Action::Tune(_, semi) => {
                        if let Some(p) = ensure_saved_part(saved, slot) {
                            p.tune = (*semi as f32).clamp(-36.0, 36.0);
                        }
                    }
                    Action::Channel(_, c) => {
                        if let Some(p) = ensure_saved_part(saved, slot) {
                            p.channel = (*c).min(64);
                        }
                    }
                    Action::Output(_, o) => {
                        if let Some(p) = ensure_saved_part(saved, slot) {
                            p.output = o.saturating_sub(1).min(OUTPUTS as u8 - 1);
                        }
                    }
                    Action::Solo(_, on) => {
                        if let Some(p) = ensure_saved_part(saved, slot) {
                            p.solo = *on;
                        }
                    }
                    Action::Mute(_, on) => {
                        if let Some(p) = ensure_saved_part(saved, slot) {
                            p.mute = *on;
                        }
                    }
                    Action::NoteLength(_, on) => {
                        if let Some(p) = ensure_saved_part(saved, slot) {
                            p.note_length = *on;
                        }
                    }
                    Action::Control {
                        widget,
                        cell: None,
                        value,
                        ..
                    } if value.is_finite() => {
                        if let Some(p) = ensure_saved_part(saved, slot) {
                            p.direct_controls.retain(|c| {
                                if !widget_name.is_empty() && !c.widget.is_empty() {
                                    c.widget != *widget_name
                                } else {
                                    c.index != *widget
                                }
                            });
                            p.direct_controls
                                .push(kontra_host::state::SavedDirectControl {
                                    widget: widget_name.clone(),
                                    index: *widget,
                                    value: *value,
                                });
                            p.modified = true;
                        }
                    }
                    Action::Sound {
                        group,
                        param,
                        value,
                        ..
                    } if value.is_finite() => {
                        if let Some(p) = ensure_saved_part(saved, slot) {
                            let param = editor::param_of(*param);
                            p.sound_edits
                                .retain(|e| !(e.group == *group && e.param == param));
                            p.sound_edits.push(kontra_host::state::SavedSoundEdit {
                                group: *group,
                                param,
                                value: *value,
                            });
                            p.modified = true;
                        }
                    }
                    _ => {}
                }
            }
        },
    }
}

/// What the control threads share. The audio thread reads only `latency` and `shown`.
#[derive(Default)]
pub struct Shared {
    rack: Mutex<Option<Rack>>,
    gate: RackGate,
    /// Each macro's host value as last applied to its control, as f64
    /// bits: the audio thread applies a host's in-block moves too.
    macro_values: macros::PerSlot<AtomicU64>,
    /// When the editor last moved each macro ([`macros::touch`]), in
    /// [`macros::now`] milliseconds.
    macro_touched: macros::PerSlot<AtomicU64>,
    /// What the audio side was last told each macro moves.
    /// Bumped when a macro's host name changes ([`macros::renamed`]), and
    /// the value the host was last asked to read the names at.
    macro_names: AtomicU64,
    macro_names_told: AtomicU64,
    macro_targets: Mutex<macros::PerSlot<Option<kontra_host::rack::MacroTarget>>>,
    /// The editor's keyboard into the rack, without the rack's lock.
    player: Mutex<Option<kontra_host::rack::Player>>,
    /// Bumped whenever `player` is replaced so `KontraView` refreshes its cached clone.
    player_gen: AtomicU64,
    requests: Mutex<Vec<QueuedRequest>>,
    /// Optional validated occupant generation per queued request `rev`.
    /// Stored out-of-band so `QueuedRequest` stays structurally stable.
    request_gens: Mutex<std::collections::HashMap<u64, u64>>,
    /// Always acquired *after* `requests` when taking both locks.
    state_journal: Mutex<StateJournal>,
    /// The editor's edits asked for and carried out, in order: the
    /// editor's copy says how many it shows ([`editor::Snapshot::applied`]).
    ui_sent: AtomicU64,
    ui_applied: AtomicU64,
    /// Opened on the first tick, so a plugin made and dropped by a host
    /// scanning plug-ins never scans libraries.
    browser: Mutex<Option<kontra_host::browser::Browser>>,
    /// The single-library startup load has been requested (or host state won).
    single_seeded: AtomicBool,
    /// Last `Rack::persist_fingerprint()` committed into `state_journal.base`.
    last_persist_fp: AtomicU64,
    /// Monotonic generation bumped whenever `state_journal.base` is published
    /// under `requests -> state_journal`, so a `capture()` that dropped `rack`
    /// before locking `state_journal` never clobbers a newer `Tick::run()` base.
    base_gen: AtomicU64,
    /// The editor's immutable published snapshot of the rack, refreshed outside
    /// the rack lock by [`Tick`].
    view: SnapshotSlot,
    /// Exported temp `.mid` path waiting for the open editor to hand to `ui.drag_files`.
    exported_midi: Mutex<Option<std::path::PathBuf>>,
    /// Per-slot audition velocity override `(generation, velocity)` (`0` = Auto, `1..=127` = fixed).
    pub(crate) part_velocity: Mutex<std::collections::HashMap<usize, (u64, u8)>>,
    /// Per-slot articulation active/default/order state keyed by host slot ID.
    pub(crate) part_articulations: Mutex<std::collections::HashMap<usize, PartArticulationState>>,
    /// Effective MIDI Thru flag (always `false` when `!MIDI_OUTPUT_SUPPORTED`).
    pub(crate) midi_thru: AtomicBool,
    dirty: AtomicBool,
    /// Coalesced wakeup slot for the currently open editor window.
    waker: moose_morf::WakeSlot,
    progress: Arc<kontra_protocol::LoadProgress>,
    /// Loads asked for and loads carried out: the editor shows one loading
    /// while the first is ahead.
    asked: AtomicU64,
    done: AtomicU64,
    /// A host's state is loading (a project opened, an undo): shown as a
    /// load too.
    restoring: AtomicBool,
    /// Loads the rack's loader thread has not finished: shown as a load.
    in_flight: AtomicUsize,
    /// The latency to report, in frames; the audio thread reads it.
    latency: AtomicU32,
    /// Moves when the host loads a state: the editor reads its view again.
    restored: AtomicU32,
    /// True while `Kontra::activate` owns `RackAudio` on the audio thread (`Dsp.audio`);
    /// while `false` (pre-`activate` or post-`deactivate`), `Tick::run` may pump `parked`.
    pub(crate) activated: Arc<AtomicBool>,
    /// Monotonic counter incremented once per rendered `Kontra::process` block so
    /// optimistic UI holds never expire while the host has suspended audio processing.
    pub audio_epoch: AtomicU64,
    /// The audio side a deactivation (or pre-`activate` lazy init) hands back, with
    /// its rate: the next activation at that rate and block size takes it, parts and all.
    parked: Arc<Mutex<Option<(f64, RackAudio)>>>,
    /// The "Add folder" dialog; dropping it closes an open one.
    folder: folder::Dialog,
    /// Task spawner captured from the editor context so UI actions still run
    /// [`Tick`] when the host suspends audio processing (e.g. Bitwig track sleep
    /// or stopped audio engine).
    /// Shared with the rack's loader thread, which wakes the tick when a
    /// load is ready.
    tasks: Arc<Mutex<Option<moose::prelude::TaskSpawner<Tick>>>>,
    /// Lock-free mirror of `tasks.is_some()` for `idle_poll` and `KontraView::build`.
    has_tasks: AtomicBool,
    /// A tick was requested before a task spawner was installed; consumed once
    /// `activate` or `process` has a spawner available.
    pending_tick: AtomicBool,
    /// Whether the library browser has a background scan running.
    scanning: AtomicBool,
    /// The editor is open: the tick keeps its copy of the rack current.
    shown: AtomicBool,
    /// The editor's Report tab is open: enables detailed per-stage audio profiling.
    report_open: AtomicBool,
    /// The editor's Edit tab is open on at least one part: enables `Command::ReadEdit` readbacks.
    edit_open: AtomicBool,
    /// Last `(part generation, view revision)` + macro/restore state at which
    /// `macros::release` / `macros::declare` ran, avoiding 20 Hz heap churn.
    macro_decl_rev: Mutex<Option<MacroDeclKey>>,
    /// What the last editor window left (its faces, pictures and view
    /// state), for the next one to take.
    editor: Mutex<Option<editor::Kept>>,
    /// The audio thread caught a panic in the rack's render: the block went
    /// silent. The tick tells the player, once per fault.
    fault: AtomicBool,
    /// Events refused since the last control-side report.
    dropped_inputs: AtomicU64,
    dropped_moves: AtomicU64,
    /// Piano-roll note names of the loaded single kit, and the host's
    /// notifier for when they change.
    host_names: host_notes::Channel,
    /// Per-instance wrapper identity, even if the host has other editors open.
    diagnostic_host: std::sync::OnceLock<moose::core::HostIdentity>,
    /// Whether the runner is moose-standalone (owns its playback tempo).
    standalone: AtomicBool,
    /// Standalone MIDI-groove BPM, as f32 bits (0 means default 120).
    manual_bpm: AtomicU32,
    /// Last host transport tempo, as f32 bits (0 means default 120).
    host_bpm: AtomicU32,
    /// Rate-limits and threshold-gates `Rack::update_nui_meters` to ~30 Hz max
    /// so decaying silence never spams Lua NUI pages.
    nui_meter_gate: Mutex<NuiMeterGate>,
    /// Tests only: the next render panics, as a bug in it would.
    #[cfg(test)]
    inject_panic: AtomicBool,
    /// Tests only: runs inside `capture()` right after `rack_guard` drops and
    /// before locking `requests -> state_journal`.
    #[cfg(test)]
    capture_gap_hook: Mutex<Option<CaptureGapHook>>,
}

#[cfg(test)]
type CaptureGapHook = Box<dyn FnOnce() + Send>;

impl Shared {
    pub(crate) fn manual_bpm(&self) -> f32 {
        let raw = f32::from_bits(self.manual_bpm.load(Ordering::Relaxed));
        if raw.is_finite() && raw > 0.0 {
            raw
        } else {
            // No manual override yet: follow the runner's transport (`--bpm`).
            self.host_bpm()
        }
    }

    pub(crate) fn set_manual_bpm(&self, bpm: f32) {
        if bpm.is_finite() && bpm > 0.0 {
            self.manual_bpm.store(bpm.to_bits(), Ordering::Relaxed);
        }
    }

    pub(crate) fn host_bpm(&self) -> f32 {
        let raw = f32::from_bits(self.host_bpm.load(Ordering::Relaxed));
        if raw.is_finite() && raw > 0.0 {
            raw
        } else {
            120.0
        }
    }

    fn effective_tempo(&self, host: f32) -> f32 {
        if host.is_finite() && host > 0.0 {
            self.host_bpm.store(host.to_bits(), Ordering::Relaxed);
        }
        if self.standalone.load(Ordering::Relaxed) {
            self.manual_bpm()
        } else if host.is_finite() && host > 0.0 {
            host
        } else {
            self.host_bpm()
        }
    }
}

/// Standalone tempo remembered across launches.
fn manual_bpm_file() -> Option<std::path::PathBuf> {
    Some(dirs::config_dir()?.join("kontra-v3").join("tempo.txt"))
}

fn read_manual_bpm() -> Option<f32> {
    let text = std::fs::read_to_string(manual_bpm_file()?).ok()?;
    let bpm: f32 = text.trim().parse().ok()?;
    (bpm.is_finite() && (30.0..=300.0).contains(&bpm)).then_some(bpm)
}

pub(crate) fn save_manual_bpm(bpm: f32) {
    if cfg!(test) || !bpm.is_finite() {
        return;
    }
    let bpm = bpm.clamp(30.0, 300.0);
    let Some(path) = manual_bpm_file() else {
        return;
    };
    let _ = moose::core::file::write(&path, format!("{bpm:.0}\n"));
}

/// Minimum interval between `Rack::update_nui_meters` runs (~30 Hz cap).
const NUI_METER_INTERVAL: Duration = Duration::from_millis(33);
/// Minimum level change required to push live meters into Lua NUI pages.
const NUI_METER_THRESHOLD: f32 = 5e-3;

struct NuiMeterGate {
    last_run: Option<std::time::Instant>,
    parts: Vec<[f32; 2]>,
    buses: Vec<Vec<[f32; 2]>>,
    active_notes: [u128; 64],
    cc4: [u8; 64],
}

impl Default for NuiMeterGate {
    fn default() -> Self {
        Self {
            last_run: None,
            parts: Vec::new(),
            buses: Vec::new(),
            active_notes: [0; 64],
            cc4: [0; 64],
        }
    }
}

impl NuiMeterGate {
    fn snap(v: f32) -> f32 {
        if !v.is_finite() || v.abs() < NUI_METER_THRESHOLD {
            0.0
        } else {
            v
        }
    }

    fn pair_changed(prev: [f32; 2], cur: [f32; 2]) -> bool {
        let (c0, c1) = (Self::snap(cur[0]), Self::snap(cur[1]));
        let d0 = (prev[0] - c0).abs() >= NUI_METER_THRESHOLD || (c0 == 0.0 && prev[0] != 0.0);
        let d1 = (prev[1] - c1).abs() >= NUI_METER_THRESHOLD || (c1 == 0.0 && prev[1] != 0.0);
        d0 || d1
    }

    fn should_update(
        &mut self,
        meters: &kontra_host::rack::Meters,
        now: std::time::Instant,
    ) -> bool {
        let midi_changed = self.active_notes != meters.active_notes || self.cc4 != meters.cc4;
        if !midi_changed
            && self
                .last_run
                .is_some_and(|prev| now.duration_since(prev) < NUI_METER_INTERVAL)
        {
            return false;
        }
        let parts_changed = self.parts.len() != meters.parts.len()
            || self
                .parts
                .iter()
                .zip(&meters.parts)
                .any(|(&p, &c)| Self::pair_changed(p, c));
        let buses_changed = self.buses.len() != meters.buses.len()
            || self.buses.iter().zip(&meters.buses).any(|(pb, cb)| {
                pb.len() != cb.len() || pb.iter().zip(cb).any(|(&p, &c)| Self::pair_changed(p, c))
            });
        if !midi_changed && !parts_changed && !buses_changed {
            return false;
        }
        self.last_run = Some(now);
        self.active_notes = meters.active_notes;
        self.cc4 = meters.cc4;
        self.parts = meters
            .parts
            .iter()
            .map(|&[l, r]| [Self::snap(l), Self::snap(r)])
            .collect();
        self.buses = meters
            .buses
            .iter()
            .map(|b| {
                b.iter()
                    .map(|&[l, r]| [Self::snap(l), Self::snap(r)])
                    .collect()
            })
            .collect();
        true
    }
}

/// Fingerprint of rack part script/view revisions for gating `macros::declare`.
#[derive(PartialEq, Eq)]
struct MacroDeclKey {
    parts: [Option<(u64, u64)>; kontra_protocol::MAX_PARTS],
    macro_names: u64,
    restored: u32,
}

fn perf_audit_env() -> bool {
    static ENV: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ENV.get_or_init(|| std::env::var_os("KONTRA_PERF_AUDIT").is_some_and(|v| v == "1"))
}

/// Decides whether the audio thread should spawn a coalescing control `Tick`
/// this block and updates `until_tick`.
///
/// - `urgent`: immediate wake (audio returned a look/capture/request or UI queued work).
/// - `shown && (active || was_active)`: 20 Hz housekeeping for smooth level meters & voices.
/// - `shown && !active && !was_active`: 2 Hz (500 ms = `Readout::EVERY`) housekeeping so
///   header `CPU`/`Peak` decay cleanly after notes stop and track live idle load.
/// - `!shown && !urgent`: 0 Hz (no ticks spawned while editor is closed and idle).
#[inline]
fn should_spawn_tick(
    shown: bool,
    active: bool,
    was_active: bool,
    urgent: bool,
    frames: usize,
    rate: f64,
    until_tick: &mut usize,
) -> bool {
    let fast_meter = (active || was_active) && shown;
    let interval = if fast_meter {
        (rate / 20.0) as usize
    } else {
        (rate / 2.0) as usize
    };
    if urgent {
        *until_tick = interval;
        true
    } else if shown {
        if *until_tick <= frames {
            *until_tick = interval;
            true
        } else {
            *until_tick = (*until_tick - frames).min(interval);
            false
        }
    } else {
        false
    }
}

/// What the host or the editor asks of the rack, carried out by [`Tick`].
pub enum Request {
    /// Load `path` into `part`, or into the first free part.
    Load {
        part: Option<usize>,
        path: std::path::PathBuf,
    },
    Restore(Saved),
    /// A message for the player, shown with the load errors.
    Notice(String),
    Ui(editor::Edit),
    /// The browser's own actions: load a preset, star, rescan.
    Browse(kontra_ui::app::Action),
    /// A folder the player dropped, to scan for libraries.
    AddRoot(std::path::PathBuf),
    /// Apply a live Editor Mode operation on `part`.
    Edit {
        part: usize,
        tx_id: u64,
        op: kontra_protocol::edit::EditOp,
    },
    /// Undo the latest Editor Mode transaction on `part`.
    UndoEdit(usize),
    /// Redo the latest undone Editor Mode transaction on `part`.
    RedoEdit(usize),
    /// Toggle A/B original-vs-edited compare on `part`.
    ToggleAb(usize),
    /// Export `part`'s active Editor Mode delta overlay as `.kontra.delta` TOML.
    SaveDelta(usize),
}

impl Shared {
    fn open_editor(&self) {
        self.view.bump_open_epoch();
        self.shown.store(true, Ordering::Release);
        self.wake_tick();
    }

    /// Marks the editor dirty and immediately wakes any open editor window
    /// without waiting for a poll timer.
    pub fn wake_editor(&self) {
        self.dirty.store(true, Ordering::Release);
        self.waker.wake();
    }

    pub fn set_tasks(&self, tasks: Option<moose::prelude::TaskSpawner<Tick>>) {
        let Some(tasks) = tasks else { return };
        {
            *lock(&self.tasks) = Some(tasks.clone());
            self.has_tasks.store(true, Ordering::Release);
        }
        if self.pending_tick.swap(false, Ordering::AcqRel) {
            tasks.spawn_coalescing(Tick);
        }
    }

    /// Installs `tasks` without blocking if another thread holds `self.tasks`.
    pub(crate) fn try_set_tasks(&self, tasks: moose::prelude::TaskSpawner<Tick>) -> bool {
        let Ok(mut slot) = self.tasks.try_lock() else {
            return false;
        };
        *slot = Some(tasks.clone());
        self.has_tasks.store(true, Ordering::Release);
        drop(slot);
        if self.pending_tick.swap(false, Ordering::AcqRel) {
            tasks.spawn_coalescing(Tick);
        }
        true
    }

    pub fn wake_tick(&self) {
        self.pending_tick.store(true, Ordering::Release);
        if let Ok(guard) = self.tasks.try_lock()
            && let Some(tasks) = guard.as_ref().cloned()
        {
            drop(guard);
            self.pending_tick.store(false, Ordering::Release);
            tasks.spawn_coalescing(Tick);
        }
    }

    pub fn has_pending_work(&self) -> bool {
        !lock(&self.requests).is_empty() || self.folder.has_result()
    }

    pub fn request(&self, r: Request) {
        self.request_targeted(r, None);
    }

    /// Queues `r` tagged with an optional validated occupant `generation`; stale
    /// commands whose slot was removed or replaced before execution are rejected.
    pub fn request_targeted(&self, r: Request, generation: Option<u64>) {
        if let Request::Ui(edit) = r {
            self.request_ui_targeted(edit, generation, String::new());
            return;
        }
        if r.loads() {
            if !self.loading() {
                self.progress.begin();
            }
            self.asked.fetch_add(1, Ordering::AcqRel);
        }
        {
            let mut requests = lock(&self.requests);
            let mut journal = lock(&self.state_journal);
            let rev = match &r {
                Request::Load { part, path } => journal.record(OverlayAction::Load {
                    part: *part,
                    path: path.clone(),
                }),
                Request::Edit { part, tx_id, op } => journal.record(OverlayAction::Edit {
                    part: *part,
                    tx_id: *tx_id,
                    op: op.clone(),
                }),
                Request::UndoEdit(part) => journal.record(OverlayAction::UndoEdit(*part)),
                Request::RedoEdit(part) => journal.record(OverlayAction::RedoEdit(*part)),
                Request::ToggleAb(part) => journal.record(OverlayAction::ToggleAb(*part)),
                _ => journal.next_rev(),
            };
            if let Some(expected_gen) = generation {
                lock(&self.request_gens).insert(rev, expected_gen);
            }
            requests.push(QueuedRequest { rev, req: r });
        }
        self.wake_tick();
    }

    /// Asks for the editor's `edit`; its number in order, which the
    /// editor's copy of the rack shows once it is carried out.
    pub fn request_ui(&self, edit: editor::Edit) -> u64 {
        let widget_name = match (&edit.slot, &edit.action) {
            (Some(slot), kontra_ui::app::Action::Control { widget, .. }) => self
                .view
                .try_load()
                .and_then(|snap| {
                    snap.parts
                        .iter()
                        .find(|p| p.slot == *slot)
                        .and_then(|p| p.widget_name(*widget))
                })
                .unwrap_or_default(),
            _ => String::new(),
        };
        self.request_ui_with_widget_name(edit, widget_name)
    }

    pub fn request_ui_with_widget_name(&self, edit: editor::Edit, widget_name: String) -> u64 {
        self.request_ui_targeted(edit, None, widget_name)
    }

    pub fn request_ui_targeted(
        &self,
        mut edit: editor::Edit,
        generation: Option<u64>,
        widget_name: String,
    ) -> u64 {
        let seq = {
            let mut requests = lock(&self.requests);
            let mut journal = lock(&self.state_journal);
            let seq = self.ui_sent.fetch_add(1, Ordering::AcqRel) + 1;
            edit.seq = seq;
            let rev = journal.record(OverlayAction::Ui {
                slot: edit.slot,
                action: edit.action.clone(),
                widget_name,
            });
            if let Some(expected_gen) = generation {
                lock(&self.request_gens).insert(rev, expected_gen);
            }
            requests.push(QueuedRequest {
                rev,
                req: Request::Ui(edit),
            });
            seq
        };
        self.wake_tick();
        seq
    }

    /// Whether a load asked for is not carried out yet.
    fn loading(&self) -> bool {
        self.asked.load(Ordering::Acquire) > self.done.load(Ordering::Acquire)
            || self.restoring.load(Ordering::Acquire)
            || self.in_flight.load(Ordering::Acquire) > 0
    }

    fn set_player(&self, player: kontra_host::rack::Player) {
        *lock(&self.player) = Some(player);
        self.player_gen.fetch_add(1, Ordering::Release);
    }
}

/// Loads on the rack's own thread from now on. A finished load wakes the
/// tick that installs it: nothing else need run (an input event, an audio
/// block) for it to land.
fn load_in_background(shared: &Shared, rack: &mut Rack) {
    let tasks = Arc::clone(&shared.tasks);
    rack.load_in_background(move || wake(&tasks));
}

/// Runs a [`Tick`] soon, if a spawner is known.
fn wake(tasks: &Mutex<Option<moose::prelude::TaskSpawner<Tick>>>) {
    if let Some(tasks) = lock(tasks).as_ref() {
        tasks.spawn_coalescing(Tick);
    }
}

impl Request {
    /// Whether it loads an instrument into a part.
    fn loads(&self) -> bool {
        use kontra_ui::app::Action;
        match self {
            Self::Load { .. } => true,
            Self::Browse(a) => matches!(
                a,
                Action::Load { .. }
                    | Action::Replace { .. }
                    | Action::Switch { .. }
                    | Action::Step { .. }
            ),
            _ => false,
        }
    }
}

impl KontraParams {
    fn write_journal_if_dirty(&self) {
        let requests = lock(&self.shared.requests);
        let journal = lock(&self.shared.state_journal);
        if journal.pending.is_empty() {
            return;
        }
        let merged = journal.merged();
        *self.saved.write().unwrap_or_else(PoisonError::into_inner) = merged.write();
        drop(journal);
        drop(requests);
    }

    fn write_journal_for_fallback(&self) {
        let requests = lock(&self.shared.requests);
        let mut journal = lock(&self.shared.state_journal);
        let restore_waiting = journal.restore_pending
            || requests
                .iter()
                .any(|q| matches!(q.req, Request::Restore(_)));
        if restore_waiting {
            if !journal.pending.is_empty() {
                let merged = journal.merged();
                *self.saved.write().unwrap_or_else(PoisonError::into_inner) = merged.write();
            }
            return;
        }
        if !journal.committed || (journal.pending.is_empty() && !journal.base_dirty) {
            if !journal.pending.is_empty() {
                let merged = journal.merged();
                *self.saved.write().unwrap_or_else(PoisonError::into_inner) = merged.write();
            }
            return;
        }
        let merged = journal.merged();
        journal.base_dirty = false;
        *self.saved.write().unwrap_or_else(PoisonError::into_inner) = merged.write();
        drop(journal);
        drop(requests);
    }

    /// Before the host saves: captures exact revisioned state in bounded time
    /// (<50 ms). NEVER runs `Tick::run` synchronously on the DAW host thread and
    /// NEVER waits unboundedly on the rack mutex; when a load/restore holds the
    /// rack, merges pending edits and queued loads over the committed snapshot.
    fn capture(&self) {
        let restore_waiting = {
            let requests = lock(&self.shared.requests);
            let journal = lock(&self.shared.state_journal);
            journal.restore_pending
                || requests
                    .iter()
                    .any(|q| matches!(q.req, Request::Restore(_)))
        };
        if restore_waiting {
            self.write_journal_if_dirty();
            return;
        }
        let mut rack_guard = match self.shared.rack.try_lock() {
            Ok(rack) => rack,
            Err(TryLockError::Poisoned(e)) => e.into_inner(),
            Err(TryLockError::WouldBlock) => {
                if self.shared.gate.is_holding() {
                    self.write_journal_for_fallback();
                    return;
                }
                let Some(guard) = self
                    .shared
                    .gate
                    .acquire_rack_timeout(&self.shared.rack, CAPTURE_LOCK_WAIT)
                else {
                    self.write_journal_for_fallback();
                    return;
                };
                guard
            }
        };
        if let Some(rack) = rack_guard.as_mut() {
            let (to_apply, applied_revs, has_restore) = {
                let mut requests = lock(&self.shared.requests);
                let journal = lock(&self.shared.state_journal);
                if journal.restore_pending
                    || requests
                        .iter()
                        .any(|q| matches!(q.req, Request::Restore(_)))
                {
                    (Vec::new(), Vec::new(), true)
                } else {
                    let mut to_apply = Vec::new();
                    let mut applied_revs = Vec::new();
                    let mut deferred = Vec::new();
                    let mut blocked = false;
                    let mut req_gens = lock(&self.shared.request_gens);
                    for q in std::mem::take(&mut *requests) {
                        if blocked {
                            deferred.push(q);
                            continue;
                        }
                        match q.req {
                            Request::Load { .. } | Request::Restore(_) | Request::Browse(_) => {
                                blocked = true;
                                deferred.push(q);
                            }
                            Request::Ui(ref edit)
                                if matches!(
                                    edit.action,
                                    kontra_ui::app::Action::Duplicate(_)
                                        | kontra_ui::app::Action::MidiThru(true)
                                ) =>
                            {
                                blocked = true;
                                deferred.push(q);
                            }
                            Request::Ui(_)
                            | Request::Edit { .. }
                            | Request::UndoEdit(_)
                            | Request::RedoEdit(_)
                            | Request::ToggleAb(_) => {
                                applied_revs.push(q.rev);
                                let expected_gen = req_gens.remove(&q.rev);
                                to_apply.push((expected_gen, q.req));
                            }
                            other => deferred.push(QueuedRequest {
                                rev: q.rev,
                                req: other,
                            }),
                        }
                    }
                    *requests = deferred;
                    (to_apply, applied_revs, false)
                }
            };
            if has_restore {
                drop(rack_guard);
                self.write_journal_if_dirty();
                return;
            }
            for (expected_gen, req) in to_apply {
                if is_stale_generation(rack, &req, expected_gen) {
                    continue;
                }
                match req {
                    Request::Ui(edit) => {
                        let seq = edit.seq;
                        let mut ignored = Vec::new();
                        dispatch_native_ui_action(self, rack, edit, &mut ignored);
                        if seq > 0 {
                            self.shared.ui_applied.fetch_max(seq, Ordering::AcqRel);
                        }
                    }
                    Request::Edit { part, tx_id, op } => {
                        let _ = rack.apply_editor_op(part, tx_id, op);
                    }
                    Request::UndoEdit(part) => {
                        let _ = rack.undo_edit(part);
                    }
                    Request::RedoEdit(part) => {
                        let _ = rack.redo_edit(part);
                    }
                    Request::ToggleAb(part) => {
                        let _ = rack.toggle_ab(part);
                    }
                    _ => {}
                }
            }
            rack.drain_captures();
            let base = rack.save();
            let persist_fp = rack.persist_fingerprint();
            let snap_gen = self.shared.base_gen.load(Ordering::Acquire);
            drop(rack_guard);
            #[cfg(test)]
            {
                let hook = lock(&self.shared.capture_gap_hook).take();
                if let Some(hook) = hook {
                    hook();
                }
            }
            let requests = lock(&self.shared.requests);
            let mut journal = lock(&self.shared.state_journal);
            journal.prune_applied(&applied_revs);
            let has_waiting_restore = requests
                .iter()
                .any(|q| matches!(q.req, Request::Restore(_)));
            if journal.restore_pending || has_waiting_restore {
                if !journal.pending.is_empty() {
                    let merged = journal.merged();
                    *self.saved.write().unwrap_or_else(PoisonError::into_inner) = merged.write();
                }
                return;
            }
            if self.shared.base_gen.load(Ordering::Acquire) == snap_gen {
                journal.base = base;
                journal.committed = true;
                self.shared.base_gen.fetch_add(1, Ordering::AcqRel);
                self.shared
                    .last_persist_fp
                    .store(persist_fp, Ordering::Release);
            }
            journal.base_dirty = false;
            let merged = journal.merged();
            *self.saved.write().unwrap_or_else(PoisonError::into_inner) = merged.write();
            drop(journal);
            drop(requests);
        }
    }

    /// Binds an Editor Mode or performance Macro semantic parameter ID
    /// (e.g. `"editor:group.0.volume_db"`, `"editor:fx.inserts.0.param.0"`,
    /// `"macro:0"`) to a DAW host automation slot in [`Self::slots`] (`0..512`).
    /// Returns the claimed Moose host parameter ID, or `None` when all 512 slots
    /// are occupied or the ID does not start with `"editor:"` / `"macro:"`.
    pub fn bind_editor_automation(
        &self,
        part: usize,
        semantic_id: &str,
        label: &str,
        min: f64,
        max: f64,
        initial: f64,
    ) -> Option<u32> {
        if !(semantic_id.starts_with("editor:") || semantic_id.starts_with("macro:"))
            || !min.is_finite()
            || !max.is_finite()
            || (max - min).abs() < f64::EPSILON
        {
            return None;
        }
        let mut table = self.macros.write().unwrap_or_else(PoisonError::into_inner);
        let mut list = macros::read(&table);
        let slot_idx = list
            .iter()
            .position(|m| {
                m.as_ref()
                    .is_some_and(|x| x.part == part && x.widget == semantic_id)
            })
            .or_else(|| list.iter().position(Option::is_none))?;
        let display = if label.is_empty() {
            format!("Part {}: {semantic_id}", part + 1)
        } else {
            label.to_owned()
        };
        let norm = ((initial - min) / (max - min)).clamp(0.0, 1.0);
        if let Some(cell) = list.get_mut(slot_idx) {
            *cell = Some(macros::Macro {
                part,
                widget: semantic_id.to_owned(),
                cell: None,
                min,
                max,
                steps: Vec::new(),
                path: String::new(),
                label: display,
            });
        }
        *table = macros::write(&list);
        drop(table);
        if let Some(param) = self.slots.get(slot_idx) {
            param.set_value(norm);
        }
        if let Some(last) = self.shared.macro_values.get(slot_idx) {
            last.store(norm.to_bits(), Ordering::Relaxed);
        }
        macros::renamed(self);
        Some(macros::id(slot_idx))
    }

    /// Releases a DAW host automation slot previously bound via
    /// [`Self::bind_editor_automation`].
    pub fn unbind_editor_automation(&self, host_param_id: u32) -> bool {
        let Some(slot_idx) = macros::index(host_param_id) else {
            return false;
        };
        let mut table = self.macros.write().unwrap_or_else(PoisonError::into_inner);
        let mut list = macros::read(&table);
        let removed = list.get_mut(slot_idx).and_then(Option::take).is_some();
        if removed {
            *table = macros::write(&list);
            drop(table);
            macros::renamed(self);
        }
        removed
    }

    /// A learnt macro's host name, "Part: Control".
    fn macro_presentation(&self, id: u32) -> Option<moose::params::ParameterPresentation> {
        let n = macros::index(id)?;
        let text = self.macros.read().unwrap_or_else(PoisonError::into_inner);
        let label = macros::read(&text).into_iter().nth(n)??.label;
        (!label.is_empty()).then(|| moose::params::ParameterPresentation {
            name: label,
            ..Default::default()
        })
    }

    fn macro_revision(&self) -> u64 {
        self.shared.macro_names.load(Ordering::Acquire)
    }

    /// A macro's move asks the host to read the names again while one
    /// changed since it last did: a learn's first move, or the next move
    /// after a release. Atomics only: it runs on the audio thread too.
    fn macro_renamed(&self, id: u32) -> bool {
        let now = self.shared.macro_names.load(Ordering::Acquire);
        macros::index(id).is_some()
            && self.shared.macro_names_told.swap(now, Ordering::AcqRel) != now
    }

    /// After the host loads a state: reload its parts on the next tick.
    fn restore(&self) {
        let json = self
            .saved
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .clone();
        self.shared.restored.fetch_add(1, Ordering::Release);
        // The restored macros' names.
        macros::renamed(self);
        {
            let mut requests = lock(&self.shared.requests);
            let mut journal = lock(&self.shared.state_journal);
            requests.retain(|q| !matches!(q.req, Request::Restore(_)));
            // A damaged or foreign state loads an empty rack, and says so.
            let saved = Saved::parse(&json).unwrap_or_else(|message| {
                let notice_rev = journal.next_rev();
                requests.push(QueuedRequest {
                    rev: notice_rev,
                    req: Request::Notice(message),
                });
                Saved::new(Vec::new())
            });
            journal.base = saved.clone();
            journal.committed = true;
            journal.base_dirty = false;
            journal.restore_pending = true;
            journal.pending.clear();
            lock(&self.shared.request_gens).clear();
            self.shared.base_gen.fetch_add(1, Ordering::AcqRel);
            let rev = journal.next_rev();
            requests.push(QueuedRequest {
                rev,
                req: Request::Restore(saved),
            });
        }
        // Wake the control tick so a project load restores libraries even
        // when the editor window is never opened.
        self.shared.wake_tick();
    }
}

/// The player's library browser, its prefs in the user's settings; tests
/// keep nothing on disk.
fn browse(shared: &Shared) -> kontra_host::browser::Browser {
    let (config, cache) = if cfg!(test) {
        (None, None)
    } else {
        (dirs::config_dir(), dirs::cache_dir())
    };
    let mut browser = kontra_host::browser::Browser::open(config.as_deref(), cache.as_deref());
    let tasks = Arc::clone(&shared.tasks);
    browser.set_on_ready(move || wake(&tasks));
    if let Some(single) = crate::single::active() {
        // Single-library mode: list only the configured library's snapshots.
        if let Some(library) = &single.library
            && library.is_dir()
        {
            browser.add_root(library.clone());
        }
    }
    // The player's own presets, listed with their libraries' (not in tests).
    if let Some(user) = config.and_then(|_| kontra_host::presets::folder()) {
        browser.set_user(user);
    }
    browser
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The audio thread's state, built by [`Kontra`]'s `activate`.
#[derive(Default)]
pub struct Dsp {
    audio: Option<RackAudio>,
    /// [`Shared::parked`], where `deactivate` leaves `audio`.
    park: Arc<Mutex<Option<(f64, RackAudio)>>>,
    /// [`Shared::activated`], cleared after `deactivate` parks `audio`.
    activated: Arc<AtomicBool>,
    input: Vec<(u32, Event)>,
    /// This chunk's share of `input`.
    chunk: Vec<(u32, Event)>,
    /// This block's host changes that split it: macro moves and transport.
    moves: Vec<(u32, Change)>,
    gain: f32,
    rate: f64,
    until_tick: usize,
    was_active: bool,
    latency: u32,
}

/// A host change inside a block, applied at its frame.
#[derive(Clone, Copy)]
enum Change {
    /// Macro `n` to host value `v`.
    Macro(usize, f64),
    /// Tempo, play state, song position and signature.
    Transport(TransportInfo),
}

/// The control tick: carries out requests, frees what audio retired and
/// refreshes the editor's snapshot. Spawned from `process` about 20 times a
/// second; moose runs one at a time.
pub struct Tick;

/// Whether `widget` on `rack` part `slot` is a continuous control whose
/// consecutive identical-modifier drag moves can safely coalesce to
/// latest-wins (buttons, switches, and `native_ui` tap areas preserve every
/// press/release edge).
fn is_continuous_control(rack: &Rack, slot: usize, widget: usize) -> bool {
    let Some(w) = rack
        .parts()
        .get(slot)
        .and_then(Option::as_ref)
        .and_then(|p| p.view.as_ref())
        .and_then(|v| v.tree().widgets.get(widget))
    else {
        return false;
    };
    if w.name.starts_with("native_ui tap") {
        return false;
    }
    matches!(
        w.kind,
        kontra_ui_model::Kind::Knob { .. }
            | kontra_ui_model::Kind::Slider { .. }
            | kontra_ui_model::Kind::ValueEdit { .. }
            | kontra_ui_model::Kind::Table { .. }
            | kontra_ui_model::Kind::Xy { .. }
    )
}

/// Coalesces consecutive continuous `Request::Ui(Action::Control)` moves for
/// the exact same `(slot, widget, cell, keys)` to latest-wins (preserving the
/// highest `seq` and tracking every coalesced `rev` so `StateJournal` prunes
/// all consumed moves).
pub(crate) fn coalesce_queued_requests(
    requests: Vec<QueuedRequest>,
    rack: &Rack,
) -> Vec<(Vec<u64>, Request)> {
    use kontra_ui::app::Action;
    let mut out: Vec<(Vec<u64>, Request)> = Vec::with_capacity(requests.len());
    for q in requests {
        let same_continuous = match (out.last().map(|(_, r)| r), &q.req) {
            (
                Some(Request::Ui(editor::Edit {
                    slot: Some(s1),
                    action:
                        Action::Control {
                            widget: w1,
                            cell: c1,
                            keys: k1,
                            ..
                        },
                    ..
                })),
                Request::Ui(editor::Edit {
                    slot: Some(s2),
                    action:
                        Action::Control {
                            widget: w2,
                            cell: c2,
                            keys: k2,
                            ..
                        },
                    ..
                }),
            ) => (s1, w1, c1, k1) == (s2, w2, c2, k2) && is_continuous_control(rack, *s2, *w2),
            (
                Some(Request::Ui(editor::Edit {
                    slot: Some(s1),
                    action: Action::BusVolume { bus: b1, .. },
                    ..
                })),
                Request::Ui(editor::Edit {
                    slot: Some(s2),
                    action: Action::BusVolume { bus: b2, .. },
                    ..
                }),
            )
            | (
                Some(Request::Ui(editor::Edit {
                    slot: Some(s1),
                    action: Action::BusPan { bus: b1, .. },
                    ..
                })),
                Request::Ui(editor::Edit {
                    slot: Some(s2),
                    action: Action::BusPan { bus: b2, .. },
                    ..
                }),
            ) => (s1, b1) == (s2, b2),
            (
                Some(Request::Ui(editor::Edit {
                    slot: None,
                    action: Action::ConsoleVolume { channel: c1, .. },
                    ..
                })),
                Request::Ui(editor::Edit {
                    slot: None,
                    action: Action::ConsoleVolume { channel: c2, .. },
                    ..
                }),
            )
            | (
                Some(Request::Ui(editor::Edit {
                    slot: None,
                    action: Action::ConsolePan { channel: c1, .. },
                    ..
                })),
                Request::Ui(editor::Edit {
                    slot: None,
                    action: Action::ConsolePan { channel: c2, .. },
                    ..
                }),
            ) => c1 == c2,
            (
                Some(Request::Ui(editor::Edit {
                    slot: None,
                    action:
                        Action::ConsoleFxParam {
                            target: t1,
                            slot: sl1,
                            param: p1,
                            ..
                        },
                    ..
                })),
                Request::Ui(editor::Edit {
                    slot: None,
                    action:
                        Action::ConsoleFxParam {
                            target: t2,
                            slot: sl2,
                            param: p2,
                            ..
                        },
                    ..
                }),
            ) => (t1, sl1, p1) == (t2, sl2, p2),
            (
                Some(Request::Ui(editor::Edit {
                    slot: Some(s1),
                    action:
                        Action::SlotEdit {
                            rack: r1,
                            slot: sl1,
                            edit: kontra_protocol::mixer::SlotEdit::Param { param: p1, .. },
                            ..
                        },
                    ..
                })),
                Request::Ui(editor::Edit {
                    slot: Some(s2),
                    action:
                        Action::SlotEdit {
                            rack: r2,
                            slot: sl2,
                            edit: kontra_protocol::mixer::SlotEdit::Param { param: p2, .. },
                            ..
                        },
                    ..
                }),
            ) => (s1, r1, sl1, p1) == (s2, r2, sl2, p2),
            _ => false,
        };
        if same_continuous && let Some((revs, last)) = out.last_mut() {
            revs.push(q.rev);
            *last = q.req;
        } else {
            out.push((vec![q.rev], q.req));
        }
    }
    out
}

#[cfg(test)]
#[allow(dead_code)]
pub(crate) fn coalesce_requests(requests: Vec<Request>, rack: &Rack) -> Vec<Request> {
    let queued = requests
        .into_iter()
        .enumerate()
        .map(|(i, req)| QueuedRequest {
            rev: i as u64 + 1,
            req,
        })
        .collect();
    coalesce_queued_requests(queued, rack)
        .into_iter()
        .map(|(_, r)| r)
        .collect()
}

impl BackgroundTask for Tick {
    type Params = KontraParams;
    const SERIALIZED: bool = true;

    fn run(self, p: &KontraParams) {
        let _gate = p.shared.gate.enter();
        let prev_snap = p.shared.view.load();
        let mut guard = lock(&p.shared.rack);
        if guard.is_none()
            && !p.shared.activated.load(Ordering::Acquire)
            && let Some((rack, audio)) = new_rack_pair(p, 48_000.0, CHUNK)
            && let Ok(mut parked_slot) = p.shared.parked.try_lock()
            && !p.shared.activated.load(Ordering::Acquire)
            && parked_slot.is_none()
        {
            p.shared.set_player(rack.player());
            *parked_slot = Some((48_000.0, audio));
            *guard = Some(rack);
        }
        let Some(rack) = guard.as_mut() else {
            return;
        };
        // Capture the opening before taking requests, so a tick that began
        // before reopening cannot mark its older snapshot ready.
        let open_epoch = p
            .shared
            .shown
            .load(Ordering::Acquire)
            .then(|| p.shared.view.open_epoch());
        let interfaces = if open_epoch.is_some() {
            Interfaces::Shown
        } else {
            Interfaces::Hidden
        };
        let want_profiling = perf_audit_env()
            || (open_epoch.is_some() && p.shared.report_open.load(Ordering::Acquire));
        if rack.perf_profiling() != want_profiling {
            rack.set_perf_profiling(want_profiling);
            if want_profiling {
                for slot in 0..rack.parts().len() {
                    rack.request_telemetry_refresh(slot);
                }
            }
        }
        // Clear any deferred wake before draining requests so work queued
        // concurrently after this point still triggers a follow-up tick.
        p.shared.pending_tick.store(false, Ordering::Release);
        let raw_requests = std::mem::take(&mut *lock(&p.shared.requests));
        let restore_has_parts = raw_requests
            .iter()
            .any(|q| matches!(&q.req, Request::Restore(saved) if !saved.parts.is_empty()));
        let changed = !raw_requests.is_empty();
        let had_in_flight = rack.in_flight() > 0;
        let had_pending_restore = rack.has_pending_restore();
        let requests = coalesce_queued_requests(raw_requests, rack);
        let mut report = Vec::new();
        let inputs = p.shared.dropped_inputs.swap(0, Ordering::Relaxed);
        let moves = p.shared.dropped_moves.swap(0, Ordering::Relaxed);
        if inputs != 0 || moves != 0 {
            report.push(format!("Host event queues full. Dropped {inputs} input events and {moves} automation or transport changes."));
        }
        if p.shared.fault.swap(false, Ordering::AcqRel) {
            report.push(
                "the audio engine hit an internal error and a block was silenced; if it repeats, reload the project"
                    .to_string(),
            );
        }
        let mut browser_guard = lock(&p.shared.browser);
        let browser = browser_guard.get_or_insert_with(|| browse(&p.shared));
        browser.poll();
        rack.know(browser);
        // Drain completed async restores before deciding whether to defer edits
        // behind an in-flight restore.
        let (mut placed_all, mut failed_all) = (Vec::new(), Vec::new());
        if had_pending_restore {
            let (placed, failed) = rack.finish_loads();
            placed_all.extend(placed);
            failed_all.extend(failed);
        }
        // What the loads of this tick found missing comes after them.
        let mut notices = Vec::new();
        let mut applied_revs = Vec::new();
        let mut deferred_after_restore = Vec::new();
        let mut defer_rest = rack.has_pending_restore();
        // A state the host restored in this batch is what `saved` holds: a
        // load beside it must not write the rack over it.
        let restores = requests
            .iter()
            .any(|(_, r)| matches!(r, Request::Restore(_)));
        for (revs, r) in requests {
            let expected_gen = {
                let mut req_gens = lock(&p.shared.request_gens);
                let mut found = None;
                for &rev in &revs {
                    if let Some(g) = req_gens.remove(&rev) {
                        found = Some(g);
                    }
                }
                found
            };
            if defer_rest && !matches!(r, Request::Restore(_) | Request::Notice(_)) {
                if let Some((&last_rev, earlier)) = revs.split_last() {
                    // Earlier coalesced moves are strictly superseded by `last_rev`;
                    // prune them so they never leak in `StateJournal::pending` or
                    // overwrite `last_rev` on capture().
                    applied_revs.extend_from_slice(earlier);
                    if let Some(g) = expected_gen {
                        lock(&p.shared.request_gens).insert(last_rev, g);
                    }
                    deferred_after_restore.push(QueuedRequest {
                        rev: last_rev,
                        req: r,
                    });
                }
                continue;
            }
            if is_stale_generation(rack, &r, expected_gen) {
                applied_revs.extend(revs);
                continue;
            }
            let loads = r.loads();
            let holds = loads || matches!(r, Request::Restore(_));
            if holds {
                if loads && !restores && !rack.has_pending_restore() {
                    let saved = rack.save();
                    let persist_fp = rack.persist_fingerprint();
                    let requests_guard = lock(&p.shared.requests);
                    let mut journal = lock(&p.shared.state_journal);
                    journal.prune_applied(&applied_revs);
                    applied_revs.clear();
                    let has_waiting_restore = requests_guard
                        .iter()
                        .any(|q| matches!(q.req, Request::Restore(_)));
                    if !has_waiting_restore && !journal.restore_pending {
                        journal.base = saved;
                        journal.committed = true;
                        journal.base_dirty = false;
                        p.shared.base_gen.fetch_add(1, Ordering::AcqRel);
                        p.shared
                            .last_persist_fp
                            .store(persist_fp, Ordering::Release);
                        let merged = journal.merged();
                        *p.saved.write().unwrap_or_else(PoisonError::into_inner) = merged.write();
                    }
                    drop(journal);
                    drop(requests_guard);
                }
                p.shared.gate.set_holding(true);
            }
            match r {
                Request::Load { part, path } => {
                    let loaded = match (part, rack.free()) {
                        (Some(part), _) => rack.load(part, &path),
                        (None, Some(new)) => rack.load(new, &path).map(|()| {
                            if !rack.place_later(new) {
                                editor::place(rack, browser, new);
                            }
                        }),
                        (None, None) => Err(kontra_host::Error::NoFreePart),
                    };
                    if let Err(e) = loaded {
                        report.push(format!("{}: {e}", path.display()));
                    }
                }
                Request::Restore(saved) => {
                    p.shared.restoring.store(true, Ordering::Release);
                    for (part, e) in rack.restore(&saved) {
                        report.push(format!("part {}: {e}", part + 1));
                    }
                    if rack.has_pending_restore() {
                        defer_rest = true;
                    } else {
                        p.shared.restoring.store(false, Ordering::Release);
                    }
                }
                Request::Notice(message) => report.push(message),
                Request::Ui(edit) => {
                    let seq = edit.seq;
                    dispatch_native_ui_action(p, rack, edit, &mut report);
                    if seq > 0 {
                        p.shared.ui_applied.fetch_max(seq, Ordering::AcqRel);
                    } else {
                        p.shared.ui_applied.fetch_add(1, Ordering::AcqRel);
                    }
                }
                Request::Browse(action) => editor::browse(rack, browser, action, &mut report),
                Request::AddRoot(path) => browser.add_root(path),
                Request::Edit { part, tx_id, op } => {
                    let _ = rack.apply_editor_op(part, tx_id, op);
                }
                Request::UndoEdit(part) => {
                    let _ = rack.undo_edit(part);
                }
                Request::RedoEdit(part) => {
                    let _ = rack.redo_edit(part);
                }
                Request::ToggleAb(part) => {
                    let _ = rack.toggle_ab(part);
                }
                Request::SaveDelta(part) => match rack.save_delta(part, None) {
                    Ok(path) => {
                        report.push(format!("Saved delta overlay to {}", path.display()));
                    }
                    Err(err) => {
                        report.push(format!("Could not save delta overlay: {err}"));
                    }
                },
            }
            applied_revs.extend(revs);
            p.shared.gate.set_holding(false);
            // Counted before `done`, so the load never looks finished.
            p.shared
                .in_flight
                .store(rack.in_flight(), Ordering::Release);
            if loads {
                p.shared.done.fetch_add(1, Ordering::AcqRel);
            }
        }
        let had_deferred = !deferred_after_restore.is_empty();
        if had_deferred {
            let mut reqs = lock(&p.shared.requests);
            deferred_after_restore.append(&mut *reqs);
            *reqs = deferred_after_restore;
        }
        // Single-library mode: a fresh instance loads its configured
        // instrument by itself; host project state with parts wins instead.
        if let Some(error) = crate::single::error() {
            report.push(error.to_owned());
        }
        if restore_has_parts {
            p.shared.single_seeded.store(true, Ordering::Release);
        } else if let Some(single) = crate::single::active()
            && !p.shared.single_seeded.load(Ordering::Acquire)
            && rack.parts().iter().all(Option::is_none)
            && rack.in_flight() == 0
            && !p.shared.loading()
        {
            p.shared.single_seeded.store(true, Ordering::Release);
            if let Err(e) = rack.load(0, &single.instrument) {
                report.push(format!("{}: {e}", single.instrument.display()));
            }
        }
        // The loads that finished on the loader thread go in now.
        let (placed, failed) = rack.finish_loads();
        placed_all.extend(placed);
        failed_all.extend(failed);
        let loads_landed = !placed_all.is_empty() || !failed_all.is_empty();
        for part in placed_all {
            editor::place(rack, browser, part);
        }
        report.extend(failed_all);
        let pending_restore = rack.has_pending_restore();
        p.shared.restoring.store(pending_restore, Ordering::Release);
        p.shared
            .in_flight
            .store(rack.in_flight(), Ordering::Release);
        // A scan reading the same disk waits while a load runs.
        browser.pause(rack.in_flight() > 0);
        notices.extend(rack.take_notices());
        notices.append(&mut browser.notices);
        report.extend(notices);
        let export_to_write = match p.shared.folder.picked() {
            Some(Ok((folder::Wanted::Libraries, path))) => {
                browser.add_root(path);
                None
            }
            Some(Ok((folder::Wanted::ReplaceFolder(n), path))) => {
                browser.replace_root(n, path);
                None
            }
            Some(Ok((folder::Wanted::Snapshots, path))) => {
                browser.set_kontakt(path);
                None
            }
            Some(Ok((folder::Wanted::Locate(n), path))) => {
                browser.locate(n, path);
                None
            }
            Some(Ok((folder::Wanted::ExportReport(contents), path))) => Some((path, contents)),
            Some(Err(err)) => {
                report.push(format!(
                    "Could not open folder picker ({err}). You can also drag and drop a library folder onto KONTRA."
                ));
                None
            }
            None => None,
        };
        let latency = align::update(p.align.value(), rack);
        p.shared.latency.store(latency, Ordering::Relaxed);
        rack.show_interfaces(interfaces);
        let want_edit = open_epoch.is_some() && p.shared.edit_open.load(Ordering::Acquire);
        rack.set_edit_open(want_edit);
        // The host's automation of a macro moves its control, as the
        // player's move does. Only re-scan widgets when a part's generation,
        // view revision, or macro/restore state changed.
        if !p.shared.loading() {
            let mut parts_rev = [None; kontra_protocol::MAX_PARTS];
            for (slot, part) in rack.parts().iter().enumerate() {
                if let (Some(cell), Some(pt)) = (parts_rev.get_mut(slot), part.as_ref()) {
                    *cell = Some((
                        pt.script.generation(),
                        pt.view.as_ref().map_or(0, |v| v.revision),
                    ));
                }
            }
            let decl_key = MacroDeclKey {
                parts: parts_rev,
                macro_names: p.shared.macro_names.load(Ordering::Acquire),
                restored: p.shared.restored.load(Ordering::Acquire),
            };
            let mut last_decl = lock(&p.shared.macro_decl_rev);
            if restores || last_decl.as_ref() != Some(&decl_key) {
                macros::release(p, |n| {
                    let part = rack.parts().get(n).and_then(Option::as_ref);
                    part.map(|p| macros::instrument(p.path.as_deref()))
                });
                // A script's controls with automation ids take their slots.
                macros::declare(
                    p,
                    (rack.parts().iter().enumerate()).filter_map(|(n, part)| {
                        let part = part.as_ref()?;
                        let widgets = part.view.as_ref()?.tree().widgets.as_slice();
                        let path = macros::instrument(part.path.as_deref());
                        Some((n, part.name.as_str(), path, widgets))
                    }),
                );
                *last_decl = Some(MacroDeclKey {
                    macro_names: p.shared.macro_names.load(Ordering::Acquire),
                    ..decl_key
                });
            }
        }
        macros::send_targets(p, rack);
        for (part, name, cell, value) in macros::moved(p) {
            if name.starts_with("editor:") || name.starts_with("macro:") {
                let _ = rack.apply_semantic_param(part, &name, value as f32);
                continue;
            }
            let tree = rack.parts().get(part).and_then(Option::as_ref);
            let tree = tree.and_then(|p| p.view.as_ref()).map(|v| v.tree());
            let widget = tree.and_then(|t| t.widgets.iter().position(|w| w.name == name));
            if let Some(widget) = widget {
                let cell = cell.and_then(|c| u32::try_from(c).ok());
                rack.control(part, widget, cell, value, Default::default());
            }
        }
        // Pre-`activate()` / post-`deactivate()` only (`!activated`): pump a 0-frame
        // block on `parked` before and after `rack.tick()` so loads, state restores,
        // script controls, `LookFrame`s, and `Capture`s complete immediately without
        // ever touching `parked` or `Dsp.audio` once `activated` is true.
        let pump_parked = || {
            if !p.shared.activated.load(Ordering::Acquire)
                && let Ok(mut slot) = p.shared.parked.try_lock()
                && !p.shared.activated.load(Ordering::Acquire)
                && let Some((_, audio)) = slot.as_mut()
            {
                audio.process(0, &[]);
                let _ = audio.take_wake();
                true
            } else {
                false
            }
        };
        let pumped = pump_parked();
        // The looks the scripts sent (a native_ui rebuild among them).
        frames::time("tick", || rack.tick());
        if pumped && pump_parked() {
            frames::time("tick", || rack.tick());
        }
        host_notes::refresh(&p.shared.host_names, rack);
        follow::follow(rack, browser);
        p.shared
            .scanning
            .store(browser.scanning(), Ordering::Release);
        // Commit the rack snapshot into the revisioned StateJournal atomically
        // under `requests -> state_journal` so a concurrent `restore()` is never
        // clobbered, and refresh whenever a script persistent capture drained.
        // Drain any script persistence captures returned by the audio thread
        // before fingerprinting so `journal.base` refreshes when they land.
        rack.drain_captures();
        let persist_fp = rack.persist_fingerprint();
        let persist_changed = persist_fp != p.shared.last_persist_fp.load(Ordering::Acquire);
        let should_commit = !pending_restore
            && (changed || had_in_flight || had_pending_restore || loads_landed || persist_changed);
        let committed = should_commit.then(|| rack.save());
        let wake_for_deferred = {
            let requests_guard = lock(&p.shared.requests);
            let mut journal = lock(&p.shared.state_journal);
            journal.prune_applied(&applied_revs);
            let has_waiting_restore = requests_guard
                .iter()
                .any(|q| matches!(q.req, Request::Restore(_)));
            if !pending_restore && !has_waiting_restore {
                journal.restore_pending = false;
                if let Some(base) = committed {
                    if !journal.committed || journal.base != base {
                        journal.base_dirty = true;
                    }
                    journal.base = base;
                    journal.committed = true;
                    p.shared.base_gen.fetch_add(1, Ordering::AcqRel);
                    p.shared
                        .last_persist_fp
                        .store(persist_fp, Ordering::Release);
                }
            } else {
                journal.restore_pending = true;
            }
            (had_pending_restore || had_deferred) && !pending_restore && !requests_guard.is_empty()
        };
        let exported_midi = rack.take_exported_midi();
        let browser_gen = browser.generation;
        let rack_extract = open_epoch.map(|epoch| {
            let meters = rack.meters();
            if lock(&p.shared.nui_meter_gate).should_update(&meters, std::time::Instant::now()) {
                rack.update_nui_meters(&meters);
            }
            let part_velocity = lock(&p.shared.part_velocity).clone();
            let part_articulations = lock(&p.shared.part_articulations).clone();
            (
                epoch,
                editor::Snapshot::extract(
                    &prev_snap,
                    rack,
                    meters,
                    browser_gen,
                    &part_velocity,
                    &part_articulations,
                ),
            )
        });
        // Release the rack lock BEFORE writing reports, reading browser metadata,
        // computing snapshot hashes, or publishing the immutable Arc<Snapshot>.
        drop(guard);
        if let Some((path, contents)) = export_to_write {
            match editor::write_diagnostics_report(&path, &contents) {
                Ok(()) => report.push(format!("Exported diagnostics report to {}", path.display())),
                Err(err) => report.push(format!(
                    "Could not export diagnostics report to {}: {err}",
                    path.display()
                )),
            }
        }
        let prepared_snapshot = rack_extract.map(|(epoch, mut extract)| {
            editor::Snapshot::resolve_part_libraries(&mut extract, browser);
            let browser_extract = editor::BrowserExtract::from_browser(&prev_snap, browser);
            (epoch, extract, browser_extract)
        });
        drop(browser_guard);
        if let Some(midi) = exported_midi {
            *lock(&p.shared.exported_midi) = Some(midi);
        }
        let mut next = (*prev_snap).clone();
        next.applied = p.shared.ui_applied.load(Ordering::Acquire);
        // A closed editor's copy only keeps the report; it catches up on
        // the first tick after the editor opens.
        let refreshed = match prepared_snapshot {
            Some((epoch, extract, browser_extract)) => {
                let opened = next.ready_epoch != epoch;
                let changed = frames::time("copy", || {
                    next.apply_extract(extract, browser_extract, report)
                });
                next.open_epoch = epoch;
                next.ready_epoch = epoch;
                p.shared.view.publish_for(epoch, Arc::new(next));
                opened || changed
            }
            None => {
                let reported = next.report(report);
                if reported {
                    p.shared.view.publish_report(Arc::new(next));
                }
                reported
            }
        };
        if wake_for_deferred {
            p.shared.wake_tick();
        }
        // What the requests did shows immediately via the coalesced editor
        // waker instead of waiting on a poll timer.
        if refreshed | changed {
            p.shared.wake_editor();
        }
    }
}

pub struct Kontra;

impl Plugin for Kontra {
    type Shared = KontraParams;
    type MainThread = host_notes::Hooks;
    type Processor = Dsp;

    fn bus_layouts() -> Vec<BusLayout> {
        const NAMES: [&str; OUTPUTS] = [
            "st.1", "st.2", "st.3", "st.4", "st.5", "st.6", "st.7", "st.8", "st.9", "st.10",
            "st.11", "st.12", "st.13", "st.14", "st.15", "st.16",
        ];
        let build = |enabled_pairs: usize, label: &'static str| {
            let mut layout = NAMES
                .into_iter()
                .fold(BusLayout::new(), |l, name| {
                    l.with_output(name, ChannelConfig::Stereo)
                })
                .with_name(label);
            for (i, bus) in layout.outputs.iter_mut().enumerate() {
                bus.enabled = i < enabled_pairs;
            }
            layout
        };
        vec![
            build(OUTPUTS, "Multi-Out (16 Stereo)"),
            build(1, "Stereo (st.1)"),
        ]
    }

    fn main_thread(shared: &Arc<KontraParams>) -> host_notes::Hooks {
        host_notes::Hooks::new(shared.shared.host_names.clone())
    }

    /// The audio side at the host's rate (allocates; main thread). The one
    /// the last deactivation parked is kept whenever its sample rate matches
    /// (resizing audio scratch/mix buffers on the main thread if the host's
    /// `max_block_size` grew); otherwise a new rack is built and the previous
    /// parts reload on the next tick.
    fn activate(
        p: &KontraParams,
        c: &AudioConfig,
        cx: &InitContext,
    ) -> Result<Dsp, PreparationError> {
        if let Some(host) = cx.host() {
            p.shared.diagnostic_host.get_or_init(|| host.clone());
        }
        let standalone = cx
            .host()
            .is_some_and(|h| h.format == moose::core::info::HostFormat::Standalone);
        p.shared.standalone.store(standalone, Ordering::Relaxed);
        if standalone
            && p.shared.manual_bpm.load(Ordering::Relaxed) == 0
            && let Some(bpm) = read_manual_bpm()
        {
            p.shared.set_manual_bpm(bpm);
        }
        // The tick runs without an editor or an audio block (a load landing).
        p.shared.set_tasks(cx.tasks::<Tick>());
        p.shared.activated.store(true, Ordering::Release);
        let parked = lock(&p.shared.parked).take();
        let mut audio = match parked {
            Some((rate, mut audio)) if (rate - c.sample_rate).abs() < 0.5 => {
                audio.resize_max_block(c.max_block_size);
                Some(audio)
            }
            other => build_rack(p, c, other),
        };
        if let Some(audio) = audio.as_mut() {
            audio.panic();
        }
        // Wake the control tick when an editor is waiting for its first
        // snapshot or when host state / pending work arrived before activation
        // (including a sample-rate change that queued a rack reload).
        if p.shared.shown.load(Ordering::Acquire)
            || p.shared.has_pending_work()
            || p.shared.pending_tick.load(Ordering::Acquire)
            || (crate::single::active().is_some()
                && !p.shared.single_seeded.load(Ordering::Acquire))
        {
            p.shared.wake_tick();
        }
        Ok(Dsp {
            audio,
            park: Arc::clone(&p.shared.parked),
            activated: Arc::clone(&p.shared.activated),
            input: RackAudio::input_buffer(),
            chunk: Vec::with_capacity(EVENTS),
            moves: Vec::with_capacity(EVENTS),
            gain: db_to_linear(p.volume.value()),
            rate: c.sample_rate,
            until_tick: 0,
            was_active: false,
            latency: p.shared.latency.load(Ordering::Relaxed),
        })
    }

    /// Parks the audio side for the next activation (main thread) before
    /// flipping `activated` back to `false` so idle/post-deactivate editor ticks
    /// can continue pumping commands safely.
    fn deactivate(s: Dsp) {
        if let Some(audio) = s.audio {
            *lock(&s.park) = Some((s.rate, audio));
        }
        s.activated.store(false, Ordering::Release);
    }

    /// May run on the audio thread (CLAP's plain reset, a host restarting
    /// its stream): keeps the loaded parts and only ends their notes.
    fn reset(s: &mut Dsp, _p: &KontraParams) {
        if let Some(audio) = s.audio.as_mut() {
            audio.panic();
        }
    }

    fn process(
        s: &mut Dsp,
        p: &KontraParams,
        b: &mut AudioBuffer,
        events: &EventList,
        cx: &mut ProcessContext,
    ) -> ProcessStatus {
        raise_standalone_audio_priority();
        let frames = b.num_samples();
        let Some(audio) = s.audio.as_mut() else {
            for ch in 0..b.num_output_channels() {
                b.output(ch).fill(0.0);
            }
            return ProcessStatus::Normal;
        };
        s.latency = p.shared.latency.load(Ordering::Relaxed);
        audio.set_active_outputs(active_outputs_mask(
            &cx.bus_routing,
            b.num_output_channels(),
        ));
        s.moves.clear();
        audio.set_render_mode(if cx.process_mode.is_offline() {
            RenderMode::Offline
        } else {
            RenderMode::Live
        });
        // VST3 hosts give the tempo only here; CLAP may also send events.
        // Standalone owns its groove tempo (UI BPM field); DAW hosts stay in sync.
        audio.set_tempo(p.shared.effective_tempo(cx.transport.tempo as f32));
        let t = cx.transport;
        audio.set_transport(
            t.playing,
            t.position_beats,
            (t.time_sig_num, t.time_sig_den),
        );
        let max_off = frames.saturating_sub(1) as u32;
        let mut dropped_moves = 0;
        let dropped_inputs = RackAudio::collect_input(&mut s.input, |push| {
            for e in events.lossless_iter() {
                let e = match e {
                    LosslessEventRef::Typed(e) => e,
                    LosslessEventRef::Exact(x) => {
                        if let Some(event) = input::exact(x) {
                            push(x.sample_offset().min(max_off), event);
                            continue;
                        }
                        // Else its typed form, when the host gave one.
                        let Some(e) = x.fallback() else { continue };
                        e
                    }
                };
                let change = match e.body {
                    EventBody::ParamChange { id, value } => {
                        macros::index(id).map(|n| Change::Macro(n, value))
                    }
                    EventBody::Transport(t) => Some(Change::Transport(t)),
                    _ => None,
                };
                if let Some(change) = change {
                    if s.moves.len() < s.moves.capacity() {
                        s.moves.push((e.sample_offset, change));
                    } else {
                        dropped_moves += 1;
                    }
                } else if let Some(event) = input::event(e) {
                    push(e.sample_offset.min(max_off), event);
                }
            }
        });
        if dropped_inputs != 0 || dropped_moves != 0 {
            p.shared
                .dropped_inputs
                .fetch_add(dropped_inputs, Ordering::Relaxed);
            p.shared
                .dropped_moves
                .fetch_add(dropped_moves, Ordering::Relaxed);
            if let Some(tasks) = cx.tasks::<Tick>() {
                tasks.spawn_coalescing(Tick);
            }
        }
        // Sample-rate-invariant ~6 ms master gain smoother (invariant to DAW block
        // size and macro/transport sub-chunk splits).
        let target = db_to_linear(p.volume.value());
        let gain_alpha = {
            let tau_frames = 0.006 * s.rate.max(1.0);
            if tau_frames > 1.0 {
                (1.0 - (-1.0 / tau_frames).exp()) as f32
            } else {
                1.0
            }
        };
        let mut peak = 0.0f32;
        for ch in 0..b.num_output_channels() {
            b.output(ch).fill(0.0);
        }
        // Rendered in chunks, so a long offline block never reads past what
        // the engine looked ahead for.
        // Host macro moves and transport changes split it too: each
        // applies at its frame.
        let chunk = CHUNK.min(audio.max_block()).max(1);
        let mut moves = s.moves.iter().peekable();
        let mut start = 0;
        while start < frames {
            while let Some(&(_, change)) = moves.next_if(|m| m.0 as usize <= start) {
                match change {
                    // A host's echo of the editor's own move (one from
                    // before the latest) would pull the control back.
                    Change::Macro(n, _) if macros::held(p, n) => {}
                    Change::Macro(n, value) => {
                        if audio.move_macro(n, value)
                            && let Some(last) = p.shared.macro_values.get(n)
                        {
                            last.store(value.to_bits(), Ordering::Relaxed);
                        }
                    }
                    Change::Transport(t) => {
                        audio.set_tempo(p.shared.effective_tempo(t.tempo as f32));
                        let signature = (t.time_sig_num, t.time_sig_den);
                        audio.set_transport(t.playing, t.position_beats, signature);
                    }
                }
            }
            let next = moves.peek().map_or(frames, |m| (m.0 as usize).min(frames));
            let len = chunk.min(frames - start).min(next - start);
            let end = (start + len) as u32;
            s.chunk.clear();
            s.chunk.extend(
                (s.input.iter())
                    .filter(|(at, _)| (start as u32..end).contains(at))
                    .map(|&(at, e)| (at - start as u32, e)),
            );
            // A bounce waits for the disk; a live block never does.
            if cx.process_mode.is_offline() {
                audio.settle();
            }
            // A panic in the render is silence and a message, never an unwind
            // into the host (catching costs nothing while nothing panics).
            let chunk_events = &s.chunk;
            if std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                #[cfg(test)]
                assert!(
                    !p.shared.inject_panic.swap(false, Ordering::AcqRel),
                    "injected render panic"
                );
                audio.process(len, chunk_events);
            }))
            .is_err()
            {
                p.shared.fault.store(true, Ordering::Release);
                if let Some(tasks) = cx.tasks::<Tick>() {
                    tasks.spawn_coalescing(Tick);
                }
                for ch in 0..b.num_output_channels() {
                    b.output(ch).fill(0.0);
                }
                return ProcessStatus::Normal;
            }
            let chunk_gain_start = s.gain;
            let settled = (chunk_gain_start - target).abs() <= 1e-6;
            let mut chunk_gain_end = target;
            let mut copied_any = false;
            if cx.bus_routing.output_count() > 0 {
                let total_ch = b.num_output_channels();
                for (bus_idx, route) in cx.bus_routing.outputs().take(OUTPUTS).enumerate() {
                    if route.channel_count() < 2
                        || route.channel_start() + 2 > total_ch
                        || route.activation() == BusActivation::Inactive
                    {
                        continue;
                    }
                    let pair = audio.output(bus_idx, len);
                    for side in 0..2 {
                        let ch = route.channel_start() + side;
                        let Some(out) = b.output(ch).get_mut(start..start + len) else {
                            continue;
                        };
                        chunk_gain_end = copy_output_channel(
                            out,
                            pair,
                            side,
                            OutputGain {
                                start: chunk_gain_start,
                                target,
                                alpha: gain_alpha,
                                settled,
                            },
                            &mut peak,
                        );
                        copied_any = true;
                    }
                }
            } else {
                for ch in 0..b.num_output_channels() {
                    let pair = audio.output(ch / 2, len);
                    let Some(out) = b.output(ch).get_mut(start..start + len) else {
                        continue;
                    };
                    chunk_gain_end = copy_output_channel(
                        out,
                        pair,
                        ch % 2,
                        OutputGain {
                            start: chunk_gain_start,
                            target,
                            alpha: gain_alpha,
                            settled,
                        },
                        &mut peak,
                    );
                    copied_any = true;
                }
            }
            if !settled {
                s.gain = if !copied_any {
                    let mut g = chunk_gain_start;
                    for _ in 0..len {
                        g += (target - g) * gain_alpha;
                    }
                    if (g - target).abs() <= 1e-6 {
                        target
                    } else {
                        g
                    }
                } else {
                    chunk_gain_end
                };
            } else {
                s.gain = target;
            }
            start += len;
        }
        p.shared.audio_epoch.fetch_add(1, Ordering::Release);
        cx.set_meter(&p.level, peak.min(1.0));
        // Event-driven wake: whenever audio returned a LookFrame/Capture/
        // request or advanced a part's UI/persist epoch, wake `Tick`
        // immediately (≤ 1 block round-trip). While actively producing sound
        // with an open editor, keep a 20 Hz housekeeping tick for meters/stats;
        // while silent with an open editor, keep a lightweight 2 Hz (500 ms)
        // housekeeping tick so CPU/Peak decay cleanly and track live idle load;
        // when the editor is closed and idle, spawn 0 ticks.
        let shown = p.shared.shown.load(Ordering::Relaxed);
        let active = peak > 1e-6 || audio.active_voices() > 0 || audio.has_ringing_fx();
        let urgent = audio.take_wake() || p.shared.pending_tick.load(Ordering::Acquire);
        let spawn = should_spawn_tick(
            shown,
            active,
            s.was_active,
            urgent,
            frames,
            s.rate,
            &mut s.until_tick,
        );
        s.was_active = active;
        if spawn && let Some(tasks) = cx.tasks::<Tick>() {
            if urgent {
                p.shared.pending_tick.store(false, Ordering::Release);
            }
            tasks.spawn_coalescing(Tick);
        }
        ProcessStatus::Normal
    }

    fn latency(s: &Dsp) -> u32 {
        s.latency
    }

    fn editor(params: Arc<KontraParams>) -> Box<dyn Editor> {
        editor::editor(params)
    }
}

/// A dedicated single-library plugin identity: same engine/editor as
/// [`Kontra`], but its own DAW metadata and profile-specific default config
/// (`~/.config/kontra-v3/<CONFIG>`).
pub trait SingleProfile: 'static {
    const CONFIG: &'static str;
}

pub struct SinglePlugin<P>(std::marker::PhantomData<P>);

impl<P: SingleProfile> Plugin for SinglePlugin<P> {
    type Shared = KontraParams;
    type MainThread = host_notes::Hooks;
    type Processor = Dsp;

    fn bus_layouts() -> Vec<BusLayout> {
        Kontra::bus_layouts()
    }

    fn main_thread(shared: &Arc<KontraParams>) -> host_notes::Hooks {
        single::set_profile(P::CONFIG);
        Kontra::main_thread(shared)
    }

    fn activate(
        p: &KontraParams,
        c: &AudioConfig,
        cx: &InitContext,
    ) -> Result<Dsp, PreparationError> {
        single::set_profile(P::CONFIG);
        Kontra::activate(p, c, cx)
    }

    fn deactivate(s: Dsp) {
        Kontra::deactivate(s);
    }

    fn reset(s: &mut Dsp, p: &KontraParams) {
        Kontra::reset(s, p);
    }

    fn process(
        s: &mut Dsp,
        p: &KontraParams,
        b: &mut AudioBuffer,
        events: &EventList,
        cx: &mut ProcessContext,
    ) -> ProcessStatus {
        Kontra::process(s, p, b, events, cx)
    }

    fn latency(s: &Dsp) -> u32 {
        Kontra::latency(s)
    }

    fn editor(params: Arc<KontraParams>) -> Box<dyn Editor> {
        single::set_profile(P::CONFIG);
        Kontra::editor(params)
    }
}

// The format exports live in this crate's own plugin builds; when another
// plugin crate reuses `Kontra` as a library (default-features = false) this
// macro must not also emit global export symbols.
#[cfg(any(
    feature = "clap",
    feature = "vst3",
    feature = "au",
    feature = "aax",
    feature = "standalone",
    test
))]
moose::plugin! { plugin: Kontra, params: KontraParams, tasks: [Tick] }

/// Build a fresh rack and its audio side for `c` (allocates; main thread);
/// `None` when the sample store can't open.
fn new_rack_pair(
    p: &KontraParams,
    sample_rate: f64,
    max_block: usize,
) -> Option<(Rack, RackAudio)> {
    let rate = sample_rate.round() as u32;
    let mut store = Store::new(StoreConfig::DEFAULT).ok()?;
    // Other instances in this host share this one's pinned pages.
    store.share_pages_in_process();
    store.set_progress(Arc::new(kontra_host::ProtocolProgress(Arc::clone(
        &p.shared.progress,
    ))));
    // A part plays as soon as its plan exists; the sample heads follow.
    store.defer_heads(true);
    let (mut rack, audio) = Rack::new(rate, store, max_block);
    // Reads and sample loads run on the rack's own thread, never on the
    // shared task pool or under the rack lock. Tests load where they ask.
    if !cfg!(test) {
        if let Some(logs) = editor::log_dir() {
            rack.journal_loads(logs.join("loads"));
        }
        load_in_background(&p.shared, &mut rack);
    }
    if let Some(saves) = kontra_host::rack::user_saves() {
        rack.set_saves(saves);
    }
    Some((rack, audio))
}

fn build_rack(
    p: &KontraParams,
    c: &AudioConfig,
    parked: Option<(f64, RackAudio)>,
) -> Option<RackAudio> {
    let (rack, audio) = new_rack_pair(p, c.sample_rate, c.max_block_size)?;
    p.shared.set_player(rack.player());
    let previous = lock(&p.shared.rack).replace(rack).map(|mut r| {
        let _ = r.finish_loads();
        let mut deferred = Vec::new();
        let mut applied_revs = Vec::new();
        let mut blocked_by_load = false;
        let pending = std::mem::take(&mut *lock(&p.shared.requests));
        for q in pending {
            if blocked_by_load {
                deferred.push(q);
                continue;
            }
            let expected_gen = lock(&p.shared.request_gens).remove(&q.rev);
            if is_stale_generation(&r, &q.req, expected_gen) {
                applied_revs.push(q.rev);
                continue;
            }
            match q.req {
                Request::Restore(_) | Request::Load { .. } => {
                    if let Some(g) = expected_gen {
                        lock(&p.shared.request_gens).insert(q.rev, g);
                    }
                    blocked_by_load = true;
                    deferred.push(q);
                }
                Request::Ui(edit) => {
                    let seq = edit.seq;
                    let mut ignored = Vec::new();
                    dispatch_native_ui_action(p, &mut r, edit, &mut ignored);
                    if seq > 0 {
                        p.shared.ui_applied.fetch_max(seq, Ordering::AcqRel);
                    } else {
                        p.shared.ui_applied.fetch_add(1, Ordering::AcqRel);
                    }
                    applied_revs.push(q.rev);
                }
                Request::Edit { part, tx_id, op } => {
                    let _ = r.apply_editor_op(part, tx_id, op);
                    applied_revs.push(q.rev);
                }
                Request::UndoEdit(part) => {
                    let _ = r.undo_edit(part);
                    applied_revs.push(q.rev);
                }
                Request::RedoEdit(part) => {
                    let _ = r.redo_edit(part);
                    applied_revs.push(q.rev);
                }
                Request::ToggleAb(part) => {
                    let _ = r.toggle_ab(part);
                    applied_revs.push(q.rev);
                }
                other => {
                    if let Some(g) = expected_gen {
                        lock(&p.shared.request_gens).insert(q.rev, g);
                    }
                    deferred.push(QueuedRequest {
                        rev: q.rev,
                        req: other,
                    });
                }
            }
        }
        if !deferred.is_empty() {
            let mut reqs = lock(&p.shared.requests);
            deferred.append(&mut *reqs);
            *reqs = deferred;
        }
        if !applied_revs.is_empty() {
            lock(&p.shared.state_journal).prune_applied(&applied_revs);
        }
        if let Some((_, mut old_audio)) = parked {
            for _ in 0..16 {
                old_audio.process(0, &[]);
                r.tick();
                if r.pending_commands() == 0 && !r.has_captures_in_flight() {
                    break;
                }
            }
        }
        r.drain_captures();
        r.save()
    });
    let has_state = |s: &Saved| {
        !s.parts.is_empty()
            || s.multi.is_some()
            || !s.cc_bindings.is_empty()
            || !s.console_channels.is_empty()
            || s.master_channel.is_some()
    };
    if let Some(saved) = previous.filter(has_state) {
        let mut requests = lock(&p.shared.requests);
        let mut journal = lock(&p.shared.state_journal);
        if !requests
            .iter()
            .any(|q| matches!(q.req, Request::Restore(_)))
        {
            journal.base = saved.clone();
            journal.committed = true;
            journal.base_dirty = true;
            journal.restore_pending = true;
            p.shared.base_gen.fetch_add(1, Ordering::AcqRel);
            journal
                .pending
                .retain(|op| requests.iter().any(|q| q.rev == op.rev));
            let rev = journal.next_rev();
            requests.insert(
                0,
                QueuedRequest {
                    rev,
                    req: Request::Restore(saved),
                },
            );
        }
    }
    Some(audio)
}

// Shipped plugin and standalone builds route Luau's allocations through per-state
// TLSF arenas (`kontra_lua::alloc::Routed`). Under `rt-paranoid`, moose installs
// its counting allocator instead (only one `#[global_allocator]` may link).
#[cfg(not(feature = "rt-paranoid"))]
#[global_allocator]
static ROUTED: kontra_lua::alloc::Routed = kontra_lua::alloc::Routed;

moose::enable_rt_paranoid!();

#[cfg(test)]
mod headless_restore_tests {
    use std::sync::atomic::Ordering;
    use std::sync::mpsc;
    use std::time::Duration;

    use kontra_host::state::{Saved, SavedPart};
    use moose::prelude::*;

    use crate::tests::{BLOCK, RATE, block};
    use crate::{Kontra, KontraParams, Tick};

    fn note_on(key: u8) -> moose::prelude::Event {
        moose::prelude::Event::new(
            0,
            EventBody::NoteOn {
                group: 0,
                channel: 0,
                note: key,
                velocity: 100,
            },
        )
    }

    /// Regression: opening a DAW project without ever opening the KONTRA editor
    /// must still wake `Tick` and restore saved parts in both host callback orders
    /// (`restore` before `activate`, `activate` before `restore`), and across a
    /// sample-rate change that rebuilds the rack.
    #[test]
    fn project_load_restores_parts_without_opening_editor() {
        moose::core::tasks::warm_pool();
        let dir = std::env::temp_dir().join(format!(
            "kontra-headless-restore-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let sfz = dir.join("tone.sfz");
        std::fs::write(&sfz, "<region> sample=*sine key=60\n").unwrap();

        let saved = Saved::new(vec![SavedPart::new(
            0,
            sfz,
            kontra_host::rack::Mix::DEFAULT,
        )])
        .write();

        // Case 1: Host calls load_state (`restore`) BEFORE `activate`, editor never opened.
        {
            let (tx, rx) = mpsc::channel();
            let spawner: moose::prelude::TaskSpawner<Tick> =
                moose::prelude::TaskSpawner::new(move |_| {
                    let _ = tx.send(());
                });
            let any_tasks = moose::core::tasks::AnyTaskSpawner::new(&spawner);
            let init_cx = moose::prelude::InitContext::new(Some(any_tasks));

            let params = KontraParams::new();
            assert!(!params.shared.shown.load(Ordering::Acquire));
            *params.saved.write().unwrap() = saved.clone();
            params.restore();

            let mut dsp =
                <Kontra as Plugin>::activate(&params, &AudioConfig::new(RATE, BLOCK), &init_cx)
                    .expect("activate succeeds");
            assert!(
                rx.recv_timeout(Duration::from_millis(500)).is_ok(),
                "activate must wake Tick for pending restore even when editor is closed"
            );
            Tick.run(&params);
            assert!(
                crate::lock(&params.shared.rack).as_ref().unwrap().parts()[0].is_some(),
                "part must be loaded without opening editor (restore -> activate)"
            );
            let audio = block(&params, &mut dsp, &[note_on(60)]);
            assert!(
                audio.iter().any(|&s| s.abs() > 1e-4),
                "headless restored part must produce audio"
            );
        }

        // Case 2: Host calls `activate` BEFORE load_state (`restore`), editor never opened.
        {
            let (tx, rx) = mpsc::channel();
            let spawner: moose::prelude::TaskSpawner<Tick> =
                moose::prelude::TaskSpawner::new(move |_| {
                    let _ = tx.send(());
                });
            let any_tasks = moose::core::tasks::AnyTaskSpawner::new(&spawner);
            let init_cx = moose::prelude::InitContext::new(Some(any_tasks));

            let params = KontraParams::new();
            let dsp =
                <Kontra as Plugin>::activate(&params, &AudioConfig::new(RATE, BLOCK), &init_cx)
                    .expect("activate succeeds");
            // Empty fresh instance with closed editor should not wake Tick needlessly.
            assert!(
                rx.try_recv().is_err(),
                "fresh empty headless instance must not spuriously wake Tick"
            );

            *params.saved.write().unwrap() = saved;
            params.restore();
            assert!(
                rx.recv_timeout(Duration::from_millis(500)).is_ok(),
                "restore must wake Tick immediately even when editor is closed"
            );
            Tick.run(&params);
            assert!(
                crate::lock(&params.shared.rack).as_ref().unwrap().parts()[0].is_some(),
                "part must be loaded without opening editor (activate -> restore)"
            );

            // Case 3: Sample-rate change rebuilds the rack while editor stays closed.
            while rx.try_recv().is_ok() {}
            <Kontra as Plugin>::deactivate(dsp);
            let mut dsp2 =
                <Kontra as Plugin>::activate(&params, &AudioConfig::new(44_100.0, BLOCK), &init_cx)
                    .expect("reactivate at new rate succeeds");
            assert!(
                rx.recv_timeout(Duration::from_millis(500)).is_ok(),
                "sample-rate change must wake Tick to reload previous parts when editor is closed"
            );
            Tick.run(&params);
            assert!(
                crate::lock(&params.shared.rack).as_ref().unwrap().parts()[0].is_some(),
                "part must reload after sample-rate change without opening editor"
            );
            let audio = block(&params, &mut dsp2, &[note_on(60)]);
            assert!(
                audio.iter().any(|&s| s.abs() > 1e-4),
                "headless reloaded part must produce audio after sample-rate change"
            );
        }

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn housekeeping_tick_runs_at_2hz_when_editor_open_and_idle_and_20hz_when_active() {
        use crate::should_spawn_tick;
        let rate = 48_000.0;
        let block = 256usize;
        let blocks_per_sec = (rate / block as f64).round() as usize; // 188 blocks ≈ 1.003 s

        // 1. Editor closed + idle: 0 ticks over 2 seconds.
        let mut until = 0usize;
        let mut closed_ticks = 0usize;
        for _ in 0..(blocks_per_sec * 2) {
            if should_spawn_tick(false, false, false, false, block, rate, &mut until) {
                closed_ticks += 1;
            }
        }
        assert_eq!(closed_ticks, 0, "closed idle editor must spawn 0 ticks");

        // 2. Editor open + idle: ~2 Hz housekeeping ticks (4 ticks in 2 seconds).
        let mut until = (rate / 2.0) as usize;
        let mut idle_ticks = 0usize;
        for _ in 0..(blocks_per_sec * 2) {
            if should_spawn_tick(true, false, false, false, block, rate, &mut until) {
                idle_ticks += 1;
            }
        }
        assert!(
            (3..=5).contains(&idle_ticks),
            "open idle editor must spawn ~2 Hz ticks (4 in 2 s), got {idle_ticks}"
        );

        // 3. Transition from idle (500 ms remaining) to active must clamp to <= 50 ms (20 Hz).
        let mut until = (rate / 2.0) as usize;
        let mut blocks_to_first_active_tick = 0usize;
        for _ in 0..blocks_per_sec {
            blocks_to_first_active_tick += 1;
            if should_spawn_tick(true, true, false, false, block, rate, &mut until) {
                break;
            }
        }
        assert!(
            blocks_to_first_active_tick <= 12,
            "idle->active transition must wake within ~50 ms (<=12 blocks), took {blocks_to_first_active_tick}"
        );
    }

    #[test]
    fn saturated_host_queues_count_drops_and_release_a_sustained_note() {
        let dir = std::env::temp_dir().join(format!("kontra-overflow-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let sfz = dir.join("tone.sfz");
        std::fs::write(&sfz, "<region> sample=*sine key=60 ampeg_release=0.01").unwrap();
        let params = KontraParams::default();
        let mut dsp = <Kontra as Plugin>::activate(
            &params,
            &AudioConfig::new(RATE, BLOCK),
            &InitContext::new(None),
        )
        .unwrap();
        *params.saved.write().unwrap() = Saved::new(vec![SavedPart::new(
            0,
            sfz,
            kontra_host::rack::Mix::DEFAULT,
        )])
        .write();
        params.restore();
        Tick.run(&params);
        let cc = |at, cc, value| {
            Event::new(
                at,
                EventBody::ControlChange {
                    group: 0,
                    channel: 0,
                    cc,
                    value,
                },
            )
        };
        let loud = block(&params, &mut dsp, &[cc(0, 64, 127), note_on(60)]);
        assert!(loud.iter().any(|x| x.abs() > 0.05));

        let mut events = EventList::with_capacity(2 * crate::EVENTS + 3);
        for i in 0..crate::EVENTS {
            events.try_push(cc(0, 1, (i % 128) as u8)).unwrap();
        }
        for _ in 0..=crate::EVENTS {
            events
                .try_push(Event::new(
                    32,
                    EventBody::ParamChange {
                        id: crate::macros::FIRST,
                        value: 0.25,
                    },
                ))
                .unwrap();
        }
        events
            .try_push(Event::new(
                48,
                EventBody::NoteOff {
                    group: 0,
                    channel: 0,
                    note: 60,
                    velocity: 0,
                },
            ))
            .unwrap();
        events.try_push(cc(64, 64, 0)).unwrap();
        let mut left = [0.0; BLOCK];
        let mut right = [0.0; BLOCK];
        let mut outs: [&mut [f32]; 2] = [&mut left, &mut right];
        let mut buf = AudioBuffer::from_slices_checked(&[], &mut outs, BLOCK);
        let transport = TransportInfo::default();
        let mut out = EventList::with_capacity(4);
        let mut cx = ProcessContext::new(&transport, RATE, BLOCK, &mut out);
        <Kontra as Plugin>::process(&mut dsp, &params, &mut buf, &events, &mut cx);
        assert_eq!(params.shared.dropped_inputs.load(Ordering::Relaxed), 2);
        assert_eq!(params.shared.dropped_moves.load(Ordering::Relaxed), 1);
        assert!(matches!(
            dsp.input[crate::EVENTS - 2],
            (48, crate::Event::NoteOff(_))
        ));
        assert_eq!(
            dsp.input.last(),
            Some(&(64, crate::Event::midi1(0xb0, 64, 0)))
        );
        for _ in 0..16 {
            block(&params, &mut dsp, &[]);
        }
        assert!(block(&params, &mut dsp, &[]).iter().all(|x| x.abs() < 1e-4));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn process_clamps_boundary_sample_offset_and_smooths_master_gain_p2_3_c11() {
        let dir = std::env::temp_dir().join(format!(
            "kontra-p2-3-c11-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let sfz = dir.join("tone.sfz");
        std::fs::write(&sfz, "<region> sample=*sine key=60 ampeg_release=0.01\n").unwrap();
        let saved = Saved::new(vec![SavedPart::new(
            0,
            sfz,
            kontra_host::rack::Mix::DEFAULT,
        )])
        .write();

        let params = KontraParams::default();
        let init_cx = InitContext::new(None);
        let mut dsp =
            <Kontra as Plugin>::activate(&params, &AudioConfig::new(RATE, BLOCK), &init_cx)
                .expect("activate");
        *params.saved.write().unwrap() = saved;
        params.restore();
        Tick.run(&params);

        // Start note 60 and let it sound.
        let loud = block(&params, &mut dsp, &[note_on(60)]);
        assert!(loud.iter().any(|&s| s.abs() > 0.05), "note must sound");

        // C11: drop master volume by -40 dB and render a tiny 32-sample block;
        // gain must still be smoothing smoothly (NOT snapped to 0.01 in 32 samples!).
        params.volume.set_value(-40.0);
        let mut out_l = vec![0.0f32; 32];
        let mut out_r = vec![0.0f32; 32];
        let mut outs: [&mut [f32]; 2] = [&mut out_l, &mut out_r];
        let mut buf = AudioBuffer::from_slices_checked(&[], &mut outs, 32);
        let evs = EventList::with_capacity(4);
        let transport = TransportInfo::default();
        let mut out_evs = EventList::with_capacity(4);
        let mut cx = ProcessContext::new(&transport, RATE, 32, &mut out_evs);
        let _ = <Kontra as Plugin>::process(&mut dsp, &params, &mut buf, &evs, &mut cx);
        assert!(
            dsp.gain > 0.5,
            "master gain must smooth over ~6 ms across 32-sample block, got {}",
            dsp.gain
        );

        // Restore volume and verify Host P2-3: NoteOff at sample_offset == BLOCK (out-of-range!)
        // is clamped to BLOCK - 1 instead of dropped!
        params.volume.set_value(0.0);
        for _ in 0..8 {
            let _ = block(&params, &mut dsp, &[]);
        }
        let boundary_off = moose::prelude::Event::new(
            BLOCK as u32,
            EventBody::NoteOff {
                group: 0,
                channel: 0,
                note: 60,
                velocity: 0,
            },
        );
        let _ = block(&params, &mut dsp, &[boundary_off]);
        let mut tail = Vec::new();
        for _ in 0..16 {
            tail = block(&params, &mut dsp, &[]);
        }
        let tail_peak = tail.iter().map(|s| s.abs()).fold(0.0f32, f32::max);
        assert!(
            tail_peak < 1e-3,
            "boundary NoteOff at sample_offset==frames was dropped (Host P2-3): tail_peak={tail_peak}"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn pre_activate_48k_to_96k_drains_parked_audio_and_ui_requests_before_save() {
        use kontra_host::rack::ir;

        let dir = std::env::temp_dir().join(format!(
            "kontra-48k-96k-parked-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let sfz = dir.join("tone.sfz");
        std::fs::write(&sfz, "<region> sample=*sine key=60\n").unwrap();

        let params = KontraParams::default();
        params.shared.open_editor();
        Tick.run(&params);

        let mut inst = ir::Instrument {
            name: "ParkedRateMismatch".into(),
            source_path: Some(sfz.clone()),
            ..ir::Instrument::DEFAULT
        };
        inst.scripts.push(ir::Script {
            name: "main".into(),
            slot: 0,
            dialect: ir::Dialect::Ksp,
            source: "on init\n make_perfview\n declare ui_knob $mode (0, 10, 1)\n make_persistent($mode)\nend on".into(),
            saved: Vec::new(),
            data: Vec::new(),
            links: Vec::new(),
            container: None,
            player: false,
            midi_channel: None,
        });
        {
            let mut guard = crate::lock(&params.shared.rack);
            guard
                .as_mut()
                .unwrap()
                .load_ir(0, inst, Some(sfz.clone()))
                .unwrap();
        }
        for _ in 0..3 {
            Tick.run(&params);
        }
        let mode_widget = {
            let guard = crate::lock(&params.shared.rack);
            let widgets = &guard.as_ref().unwrap().parts()[0]
                .as_ref()
                .unwrap()
                .view
                .as_ref()
                .unwrap()
                .tree()
                .widgets;
            widgets.iter().position(|w| w.name == "$mode").unwrap()
        };

        // Queue a UI knob mutation right before `activate(96_000.0)` WITHOUT running `Tick` first.
        crate::lock(&params.shared.requests).push(crate::QueuedRequest {
            rev: 0,
            req: crate::Request::Ui(crate::editor::Edit {
                slot: Some(0),
                seq: 19,
                action: kontra_ui::app::Action::Control {
                    part: 0,
                    widget: mode_widget,
                    cell: None,
                    value: 7.0,
                    keys: Default::default(),
                },
            }),
        });

        let init_cx = InitContext::new(None);
        let mut dsp =
            <Kontra as Plugin>::activate(&params, &AudioConfig::new(96_000.0, BLOCK), &init_cx)
                .expect("activate at 96 kHz");

        assert_eq!(
            params.shared.ui_applied.load(Ordering::Acquire),
            19,
            "build_rack must apply trailing pre-activate UI edits before saving 48k rack"
        );
        {
            let reqs = crate::lock(&params.shared.requests);
            let restored = reqs
                .iter()
                .find_map(|q| match &q.req {
                    crate::Request::Restore(s) => Some(s),
                    _ => None,
                })
                .expect("sample-rate rebuild must queue Request::Restore");
            assert_eq!(
                restored.parts[0].scripts,
                vec![vec!["$mode 7".to_owned()]],
                "parked 48k audio must flush persistent KSP state into SavedPart before 96k rebuild"
            );
        }

        Tick.run(&params);
        let audio = block(&params, &mut dsp, &[note_on(60)]);
        assert!(
            audio.iter().any(|&s| s.abs() > 1e-4),
            "reloaded 96 kHz part must render audio"
        );
        <Kontra as Plugin>::deactivate(dsp);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn bind_editor_automation_claims_presents_and_releases_host_slot() {
        let params = KontraParams::default();
        assert_eq!(
            params.bind_editor_automation(0, "invalid:foo", "Bad", 0.0, 1.0, 0.5),
            None
        );
        let host_id = params
            .bind_editor_automation(0, "editor:group.0.volume_db", "Lead Vol", -48.0, 12.0, -6.0)
            .expect("bind editor semantic param");
        let pres = params
            .macro_presentation(host_id)
            .expect("host presentation");
        assert_eq!(pres.name, "Lead Vol");
        // Re-binding same semantic ID reuses the same slot.
        let host_id2 = params
            .bind_editor_automation(0, "editor:group.0.volume_db", "Lead Gain", -48.0, 12.0, 0.0)
            .expect("rebind editor semantic param");
        assert_eq!(host_id, host_id2);
        assert_eq!(
            params
                .macro_presentation(host_id)
                .expect("updated label")
                .name,
            "Lead Gain"
        );
        assert!(params.unbind_editor_automation(host_id));
        assert!(params.macro_presentation(host_id).is_none());
    }
}

#[cfg(test)]
mod reset_realtime_tests {
    #[test]
    fn reset_is_realtime_after_prepare() {
        let params = super::KontraParams::default();
        let config = moose::prelude::AudioConfig::new(48_000.0, 512);
        #[cfg(feature = "rt-paranoid")]
        moose_test::assert_reset_realtime::<moose::Lifecycle<super::Kontra>, f32>(&params, &config);
        #[cfg(not(feature = "rt-paranoid"))]
        {
            use moose::prelude::{InitContext, Plugin as _};

            // Prove the Routed global allocator audit hook is live (non-vacuous).
            let (_, probe_ops) = kontra_lua::alloc::audit(|| {
                let b = std::hint::black_box(Box::new([0u8; 64]));
                drop(b);
            });
            assert!(
                probe_ops >= 2,
                "Routed alloc audit hook must observe alloc + dealloc (got {probe_ops})"
            );

            let mut dsp = super::Kontra::activate(&params, &config, &InitContext::new(None))
                .expect("activate failed");
            let ((), violations) = kontra_lua::alloc::audit(|| {
                super::Kontra::reset(&mut dsp, &params);
            });
            assert_eq!(
                violations, 0,
                "reset allocated or freed {violations} time(s) after activate at {config:?}; size buffers in activate"
            );
        }
    }
}
