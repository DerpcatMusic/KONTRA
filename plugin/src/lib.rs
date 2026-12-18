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

use kontra_host::rack::{Event, Rack, RackAudio, RenderMode, Store, StoreConfig};
use kontra_host::state::Saved;
use kontra_host::view::Interfaces;
use moose::core::{BusActivation, BusRouting, LosslessEventRef};
use moose::prelude::*;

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
const EVENTS: usize = 4096;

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

/// Coordinates `KontraParams::capture` with [`Tick`] without spinning or
/// sleeping: `capture` blocks on `cv` only during short ticks and returns
/// immediately (keeping pre-load `saved`) while a slow load holds the rack.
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

    /// Waits while a short tick is running; returns `false` if a slow load or
    /// restore is holding the rack (caller should keep the pre-load state).
    fn wait_for_rack(&self) -> bool {
        let mut s = lock(&self.state);
        while s.busy > 0 && !s.holding {
            s = self.cv.wait(s).unwrap_or_else(PoisonError::into_inner);
        }
        !s.holding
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
    requests: Mutex<Vec<Request>>,
    /// The editor's edits asked for and carried out, in order: the
    /// editor's copy says how many it shows ([`editor::Snapshot::applied`]).
    ui_sent: AtomicU64,
    ui_applied: AtomicU64,
    /// Opened on the first tick, so a plugin made and dropped by a host
    /// scanning plug-ins never scans libraries.
    browser: Mutex<Option<kontra_host::browser::Browser>>,
    /// The single-library startup load has been requested (or host state won).
    single_seeded: AtomicBool,
    /// The editor's copy of the rack, refreshed by [`Tick`].
    view: Mutex<editor::Snapshot>,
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
    /// Piano-roll note names of the loaded single kit, and the host's
    /// notifier for when they change.
    host_names: host_notes::Channel,
    /// Whether the runner is moose-standalone (owns its playback tempo).
    standalone: AtomicBool,
    /// Standalone MIDI-groove BPM, as f32 bits (0 means default 120).
    manual_bpm: AtomicU32,
    /// Last host transport tempo, as f32 bits (0 means default 120).
    host_bpm: AtomicU32,
    /// Tests only: the next render panics, as a bug in it would.
    #[cfg(test)]
    inject_panic: AtomicBool,
}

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
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let temp = path.with_extension(format!("{}.tmp", std::process::id()));
    if std::fs::write(&temp, format!("{bpm:.0}\n")).is_ok()
        && std::fs::rename(&temp, &path).is_err()
    {
        let _ = std::fs::remove_file(&temp);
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
        {
            let mut view = lock(&self.view);
            view.open_epoch = view.open_epoch.wrapping_add(1);
            self.shown.store(true, Ordering::Release);
        }
        self.wake_tick();
    }

    /// Marks the editor dirty and immediately wakes any open editor window
    /// without waiting for a poll timer.
    pub fn wake_editor(&self) {
        self.dirty.store(true, Ordering::Release);
        self.waker.wake();
    }

    pub fn set_tasks(&self, tasks: Option<moose::prelude::TaskSpawner<Tick>>) {
        if let Some(tasks) = tasks {
            *lock(&self.tasks) = Some(tasks);
        }
    }

    pub fn wake_tick(&self) {
        if let Some(tasks) = lock(&self.tasks).as_ref() {
            self.pending_tick.store(false, Ordering::Release);
            tasks.spawn_coalescing(Tick);
        } else {
            self.pending_tick.store(true, Ordering::Release);
        }
    }

    pub fn has_pending_work(&self) -> bool {
        !lock(&self.requests).is_empty() || self.folder.has_result()
    }

    pub fn request(&self, r: Request) {
        if let Request::Ui(edit) = r {
            self.request_ui(edit);
            return;
        }
        if r.loads() {
            if !self.loading() {
                self.progress.begin();
            }
            self.asked.fetch_add(1, Ordering::AcqRel);
        }
        lock(&self.requests).push(r);
        self.wake_tick();
    }

    /// Asks for the editor's `edit`; its number in order, which the
    /// editor's copy of the rack shows once it is carried out.
    pub fn request_ui(&self, mut edit: editor::Edit) -> u64 {
        let seq = {
            let mut requests = lock(&self.requests);
            let seq = self.ui_sent.fetch_add(1, Ordering::AcqRel) + 1;
            edit.seq = seq;
            requests.push(Request::Ui(edit));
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
    /// Before the host saves: the rack as it is now. A state still waiting
    /// to load (the host saved before the first block) is kept as it came.
    fn capture(&self) {
        let waiting = lock(&self.shared.requests)
            .iter()
            .any(|r| matches!(r, Request::Restore(_)));
        if waiting {
            return;
        }
        // A drop not loaded yet is saved too — unless a slow load is already
        // holding the rack (never stall the DAW host thread).
        let loading = lock(&self.shared.requests)
            .iter()
            .any(|r| matches!(r, Request::Load { .. }));
        if loading && !self.shared.gate.is_holding() {
            Tick.run(self);
        }
        // A load holds the rack for seconds: the host's thread does not
        // wait for it, and keeps the state the tick saved just before it.
        // Any other tick is over in milliseconds and notifies `gate.cv`.
        let mut rack = loop {
            match self.shared.rack.try_lock() {
                Ok(rack) => break rack,
                Err(TryLockError::Poisoned(e)) => break e.into_inner(),
                Err(TryLockError::WouldBlock) => {
                    if !self.shared.gate.wait_for_rack() {
                        return;
                    }
                }
            }
        };
        if let Some(rack) = rack.as_mut() {
            // Drain any pending non-blocking UI/Editor edits directly into `rack`
            // under the lock without re-entering `Tick::run`, so DAW `getState`
            // never captures stale pre-drag state and never stalls behind a load.
            let mut deferred = Vec::new();
            let pending = std::mem::take(&mut *lock(&self.shared.requests));
            for req in pending {
                match req {
                    Request::Ui(edit) => {
                        let seq = edit.seq;
                        editor::apply(rack, edit);
                        if seq > 0 {
                            self.shared.ui_applied.fetch_max(seq, Ordering::AcqRel);
                        }
                    }
                    Request::Edit { part, tx_id, op } => {
                        let inverse = op.clone();
                        let _ = rack.apply_edit(part, tx_id, op, inverse);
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
                    other => deferred.push(other),
                }
            }
            if !deferred.is_empty() {
                let mut reqs = lock(&self.shared.requests);
                deferred.append(&mut *reqs);
                *reqs = deferred;
            }
            rack.drain_captures();
            *self.saved.write().unwrap_or_else(PoisonError::into_inner) = rack.save().write();
        }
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
            requests.retain(|r| !matches!(r, Request::Restore(_)));
            // A damaged or foreign state loads an empty rack, and says so.
            let saved = Saved::parse(&json).unwrap_or_else(|message| {
                requests.push(Request::Notice(message));
                Saved::new(Vec::new())
            });
            requests.push(Request::Restore(saved));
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
    } else if config.is_some() {
        // Library folders found on their own (not in tests): NI/UVI
        // registrations, default folders, a brief walk of home and the drives.
        browser.discover();
    }
    // The player's own presets, listed with their libraries' (not in tests).
    if let Some(user) = config.and_then(|_| kontra_host::presets::folder()) {
        browser.set_user(user);
    }
    // The saved colours, for every editor in this process.
    kontra_ui::theme::set_look(kontra_ui::theme::Look::from_tokens(&browser.theme()));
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
/// highest `seq`), while keeping press/release edges and inter-control
/// ordering intact.
pub(crate) fn coalesce_requests(requests: Vec<Request>, rack: &Rack) -> Vec<Request> {
    use kontra_ui::app::Action;
    let mut out: Vec<Request> = Vec::with_capacity(requests.len());
    for req in requests {
        let same_continuous = match (out.last(), &req) {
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
        if same_continuous && let Some(last) = out.last_mut() {
            *last = req;
        } else {
            out.push(req);
        }
    }
    out
}

impl BackgroundTask for Tick {
    type Params = KontraParams;
    const SERIALIZED: bool = true;

    fn run(self, p: &KontraParams) {
        let _gate = p.shared.gate.enter();
        let mut guard = lock(&p.shared.rack);
        if guard.is_none()
            && !p.shared.activated.load(Ordering::Acquire)
            && let Some((rack, audio)) = new_rack_pair(p, 48_000.0, CHUNK)
            && let Ok(mut parked_slot) = p.shared.parked.try_lock()
            && !p.shared.activated.load(Ordering::Acquire)
            && parked_slot.is_none()
        {
            *lock(&p.shared.player) = Some(rack.player());
            *parked_slot = Some((48_000.0, audio));
            *guard = Some(rack);
        }
        let Some(rack) = guard.as_mut() else {
            return;
        };
        // Capture the opening before taking requests, so a tick that began
        // before reopening cannot mark its older snapshot ready.
        let open_epoch = {
            let view = lock(&p.shared.view);
            p.shared
                .shown
                .load(Ordering::Acquire)
                .then_some(view.open_epoch)
        };
        let interfaces = if open_epoch.is_some() {
            Interfaces::Shown
        } else {
            Interfaces::Hidden
        };
        let want_profiling = perf_audit_env()
            || (open_epoch.is_some() && p.shared.report_open.load(Ordering::Acquire));
        if rack.perf_profiling() != want_profiling {
            rack.set_perf_profiling(want_profiling);
        }
        // Clear any deferred wake before draining requests so work queued
        // concurrently after this point still triggers a follow-up tick.
        p.shared.pending_tick.store(false, Ordering::Release);
        let raw_requests = std::mem::take(&mut *lock(&p.shared.requests));
        let restore_has_parts = raw_requests
            .iter()
            .any(|r| matches!(r, Request::Restore(saved) if !saved.parts.is_empty()));
        let changed = !raw_requests.is_empty();
        let requests = coalesce_requests(raw_requests, rack);
        let mut report = Vec::new();
        if p.shared.fault.swap(false, Ordering::AcqRel) {
            report.push(
                "the audio engine hit an internal error and a block was silenced; if it repeats, reload the project"
                    .to_string(),
            );
        }
        let mut browser = lock(&p.shared.browser);
        let browser = browser.get_or_insert_with(|| browse(&p.shared));
        browser.poll();
        rack.know(browser);
        // What the loads of this tick found missing comes after them.
        let mut notices = Vec::new();
        // A state the host restored in this batch is what `saved` holds: a
        // load beside it must not write the rack over it.
        let restores = requests.iter().any(|r| matches!(r, Request::Restore(_)));
        for r in requests {
            let loads = r.loads();
            let holds = loads || matches!(r, Request::Restore(_));
            if holds {
                // What a host save during the load writes (`capture`); a
                // state waiting to load is already what `saved` holds.
                if loads && !restores && !requests_restoring(p) {
                    *p.saved.write().unwrap_or_else(PoisonError::into_inner) = rack.save().write();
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
                    p.shared.restoring.store(false, Ordering::Release);
                }
                Request::Notice(message) => report.push(message),
                Request::Ui(edit) => {
                    let seq = edit.seq;
                    editor::apply(rack, edit);
                    if seq > 0 {
                        p.shared.ui_applied.fetch_max(seq, Ordering::AcqRel);
                    } else {
                        p.shared.ui_applied.fetch_add(1, Ordering::AcqRel);
                    }
                }
                Request::Browse(action) => editor::browse(rack, browser, action, &mut report),
                Request::AddRoot(path) => browser.add_root(path),
                Request::Edit { part, tx_id, op } => {
                    let inverse = op.clone();
                    let _ = rack.apply_edit(part, tx_id, op, inverse);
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
                Request::SaveDelta(part) => match rack.save_delta_toml(part) {
                    Some(Ok(toml)) => {
                        let name = rack
                            .parts()
                            .get(part)
                            .and_then(Option::as_ref)
                            .map_or("part", |p| p.name.as_str());
                        report.push(format!(
                            "Saved delta overlay for {name} ({} bytes)",
                            toml.len()
                        ));
                    }
                    Some(Err(err)) => {
                        report.push(format!("Could not save delta overlay: {err}"));
                    }
                    None => {}
                },
            }
            p.shared.gate.set_holding(false);
            // Counted before `done`, so the load never looks finished.
            p.shared
                .in_flight
                .store(rack.in_flight(), Ordering::Release);
            if loads {
                p.shared.done.fetch_add(1, Ordering::AcqRel);
            }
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
        for part in placed {
            editor::place(rack, browser, part);
        }
        report.extend(failed);
        p.shared
            .in_flight
            .store(rack.in_flight(), Ordering::Release);
        // A scan reading the same disk waits while a load runs.
        browser.pause(rack.in_flight() > 0);
        notices.extend(rack.take_notices());
        notices.append(&mut browser.notices);
        report.extend(notices);
        match p.shared.folder.picked() {
            Some(Ok((folder::Wanted::Libraries, path))) => browser.add_root(path),
            Some(Ok((folder::Wanted::Snapshots, path))) => browser.set_kontakt(path),
            Some(Ok((folder::Wanted::Locate(n), path))) => browser.locate(n, path),
            Some(Ok((folder::Wanted::ExportReport(contents), path))) => {
                match editor::write_diagnostics_report(&path, &contents) {
                    Ok(()) => report.push(format!("Exported diagnostics report to {}", path.display())),
                    Err(err) => report.push(format!(
                        "Could not export diagnostics report to {}: {err}",
                        path.display()
                    )),
                }
            }
            Some(Err(err)) => report.push(format!(
                "Could not open folder picker ({err}). You can also drag and drop a library folder onto KONTRA."
            )),
            None => {}
        }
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
        let mut view = lock(&p.shared.view);
        view.applied = p.shared.ui_applied.load(Ordering::Acquire);
        if let Some(exported) = rack.take_exported_midi() {
            view.exported_midi = Some(exported);
        }
        // A closed editor's copy only keeps the report; it catches up on
        // the first tick after the editor opens.
        let refreshed = match open_epoch {
            Some(epoch) if epoch == view.open_epoch => {
                let opened = !view.ready();
                let meters = rack.meters();
                rack.update_nui_meters(&meters);
                let changed = frames::time("copy", || {
                    view.refresh_with_meters(rack, meters, browser, report)
                });
                view.ready_epoch = epoch;
                opened || changed
            }
            _ => view.report(report),
        };
        // What the requests did shows immediately via the coalesced editor
        // waker instead of waiting on a poll timer.
        if refreshed | changed {
            p.shared.wake_editor();
        }
    }
}

/// A host state is waiting to load: what `saved` holds is that state.
fn requests_restoring(p: &KontraParams) -> bool {
    lock(&p.shared.requests)
        .iter()
        .any(|r| matches!(r, Request::Restore(_)))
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
            input: Vec::with_capacity(EVENTS),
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
        s.input.clear();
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
        for e in events.lossless_iter() {
            let e = match e {
                LosslessEventRef::Typed(e) => e,
                LosslessEventRef::Exact(x) => {
                    if let Some(event) = input::exact(x) {
                        if s.input.len() < s.input.capacity() {
                            s.input.push((x.sample_offset().min(max_off), event));
                        }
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
                }
            } else if let Some(event) = input::event(e)
                && s.input.len() < s.input.capacity()
            {
                s.input.push((e.sample_offset.min(max_off), event));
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
    *lock(&p.shared.player) = Some(rack.player());
    let previous = lock(&p.shared.rack).replace(rack).map(|mut r| {
        let _ = r.finish_loads();
        let mut deferred = Vec::new();
        let mut blocked_by_load = false;
        let pending = std::mem::take(&mut *lock(&p.shared.requests));
        for req in pending {
            if blocked_by_load {
                deferred.push(req);
                continue;
            }
            match req {
                Request::Restore(_) | Request::Load { .. } => {
                    blocked_by_load = true;
                    deferred.push(req);
                }
                Request::Ui(edit) => {
                    let seq = edit.seq;
                    editor::apply(&mut r, edit);
                    if seq > 0 {
                        p.shared.ui_applied.fetch_max(seq, Ordering::AcqRel);
                    } else {
                        p.shared.ui_applied.fetch_add(1, Ordering::AcqRel);
                    }
                }
                Request::Edit { part, tx_id, op } => {
                    let inverse = op.clone();
                    let _ = r.apply_edit(part, tx_id, op, inverse);
                }
                Request::UndoEdit(part) => {
                    let _ = r.undo_edit(part);
                }
                Request::RedoEdit(part) => {
                    let _ = r.redo_edit(part);
                }
                Request::ToggleAb(part) => {
                    let _ = r.toggle_ab(part);
                }
                other => deferred.push(other),
            }
        }
        if !deferred.is_empty() {
            let mut reqs = lock(&p.shared.requests);
            deferred.append(&mut *reqs);
            *reqs = deferred;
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
        if !requests.iter().any(|r| matches!(r, Request::Restore(_))) {
            requests.insert(0, Request::Restore(saved));
        }
    }
    Some(audio)
}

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
        crate::lock(&params.shared.requests).push(crate::Request::Ui(crate::editor::Edit {
            slot: Some(0),
            seq: 19,
            action: kontra_ui::app::Action::Control {
                part: 0,
                widget: mode_widget,
                cell: None,
                value: 7.0,
                keys: Default::default(),
            },
        }));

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
                .find_map(|r| match r {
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
}

#[cfg(all(test, feature = "rt-paranoid"))]
mod reset_realtime_tests {
    #[test]
    fn reset_is_realtime_after_prepare() {
        moose_test::assert_reset_realtime::<moose::Lifecycle<super::Kontra>, f32>(
            &super::KontraParams::default(),
            &moose::prelude::AudioConfig::new(48_000.0, 512),
        );
    }
}
