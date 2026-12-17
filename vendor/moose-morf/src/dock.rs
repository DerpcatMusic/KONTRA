#![forbid(unsafe_code)]
//! Universal opt-in desktop docking & floating detachment protocol for `moose-morf` plugins.
//!
//! Plugins that do not call [`crate::PluginEditor::with_docking`] pay zero threads and zero
//! runtime overhead. Plugins that opt in hold a [`DockSlot`] on their plugin instance state so
//! detached floating or edge-docked windows survive DAW `Editor::close()` and `drop(PluginEditor)`,
//! tearing down deterministically on [`DockSlot::shutdown`] or when the last [`DockSlot`] drops.

use std::fmt;
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, LazyLock, Mutex};
use std::thread::{JoinHandle, ThreadId};
use std::time::{Duration, Instant};

use moose_core::editor::{Editor as _, PluginContext, RawWindowHandle};
use morf::host::View;
use morf::prelude::{
    Align, Color, Cursor, Edit, El, Id, Justify, M, Role, S, Ui, block, body, caption, col, row,
};
use morf_os::shell::{MAX_DOCK_THICKNESS_PX, MIN_DOCK_THICKNESS_PX};
use morf_os::{Backdrop, DockEdge, DockOptions, WakeHandle};
#[cfg(target_os = "macos")]
use morf_os::{
    MainThreadPump, MainThreadStep, MainThreadWaker, NativeWindow, ParentWindow, WindowOpenOptions,
};

use crate::plugin::{DetachedSpec, PluginEditor, lock_unpoison};

/// Default Wayland layer-shell / OS dock namespace used when none is configured.
pub const DEFAULT_DOCK_NAMESPACE: &str = "morf-dock";

/// Default logical dock strip thickness in points.
pub const DEFAULT_DOCK_THICKNESS_PT: u32 = 220;

const MODE_EMBEDDED: u8 = 0;
const MODE_FLOATING: u8 = 1;
const MODE_DOCK_TOP: u8 = 2;
const MODE_DOCK_BOTTOM: u8 = 3;
const MODE_DOCK_LEFT: u8 = 4;
const MODE_DOCK_RIGHT: u8 = 5;

static DOCK_RESIZE_EDGE_ID: LazyLock<Id> = LazyLock::new(|| Id::of("__morf_dock_resize_edge"));
static DOCK_RETURN_TO_HOST_ID: LazyLock<Id> =
    LazyLock::new(|| Id::of("__morf_dock_return_to_host"));

/// Stable [`morf::Id`] of the inner-border resize hit strip built by [`dock_resize_edge`].
#[inline]
#[must_use]
pub fn dock_resize_edge_id() -> Id {
    *DOCK_RESIZE_EDGE_ID
}

/// Stable [`morf::Id`] of the `"Detached — Return to Host"` button inside the embedded stub view.
#[inline]
#[must_use]
pub fn dock_return_to_host_id() -> Id {
    *DOCK_RETURN_TO_HOST_ID
}

/// Hosting placement of a docking-enabled plugin editor.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum EditorMode {
    /// Embedded inside the DAW host's parent window (default).
    #[default]
    Embedded,
    /// Detached into a plugin-owned top-level OS floating window.
    Floating,
    /// Docked to a desktop monitor edge (`Top`, `Bottom`, `Left`, or `Right`).
    Docked(DockEdge),
}

/// Alias for [`EditorMode`].
pub type DockPlacement = EditorMode;

impl EditorMode {
    #[inline]
    #[must_use]
    pub const fn is_embedded(self) -> bool {
        matches!(self, Self::Embedded)
    }

    #[inline]
    #[must_use]
    pub const fn is_floating(self) -> bool {
        matches!(self, Self::Floating)
    }

    #[inline]
    #[must_use]
    pub const fn is_docked(self) -> bool {
        matches!(self, Self::Docked(_))
    }

    #[inline]
    #[must_use]
    pub const fn is_detached(self) -> bool {
        !self.is_embedded()
    }

    #[inline]
    #[must_use]
    pub const fn dock_edge(self) -> Option<DockEdge> {
        match self {
            Self::Docked(edge) => Some(edge),
            Self::Embedded | Self::Floating => None,
        }
    }

    #[inline]
    #[must_use]
    pub const fn is_vertical_strip(self) -> bool {
        matches!(self, Self::Docked(DockEdge::Left | DockEdge::Right))
    }

    #[inline]
    #[must_use]
    pub const fn is_horizontal_strip(self) -> bool {
        matches!(self, Self::Docked(DockEdge::Top | DockEdge::Bottom))
    }

    const fn to_u8(self) -> u8 {
        match self {
            Self::Embedded => MODE_EMBEDDED,
            Self::Floating => MODE_FLOATING,
            Self::Docked(DockEdge::Top) => MODE_DOCK_TOP,
            Self::Docked(DockEdge::Bottom) => MODE_DOCK_BOTTOM,
            Self::Docked(DockEdge::Left) => MODE_DOCK_LEFT,
            Self::Docked(DockEdge::Right) => MODE_DOCK_RIGHT,
        }
    }

    const fn from_u8(v: u8) -> Self {
        match v {
            MODE_FLOATING => Self::Floating,
            MODE_DOCK_TOP => Self::Docked(DockEdge::Top),
            MODE_DOCK_BOTTOM => Self::Docked(DockEdge::Bottom),
            MODE_DOCK_LEFT => Self::Docked(DockEdge::Left),
            MODE_DOCK_RIGHT => Self::Docked(DockEdge::Right),
            _ => Self::Embedded,
        }
    }

    const fn status_label(self) -> &'static str {
        match self {
            Self::Embedded => "Embedded in Host",
            Self::Floating => "Floating Window Active",
            Self::Docked(DockEdge::Top) => "Docked — Top Edge",
            Self::Docked(DockEdge::Bottom) => "Docked — Bottom Edge",
            Self::Docked(DockEdge::Left) => "Docked — Left Edge",
            Self::Docked(DockEdge::Right) => "Docked — Right Edge",
        }
    }
}

/// Snapshot of user-selected docking settings passed to [`DockConfig::with_on_persist`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DockPersistState {
    pub mode: EditorMode,
    pub output: Option<String>,
    pub thickness_pt: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum HostDisplayBackend {
    DefaultOs,
    X11,
    Wayland,
    Headless,
}

impl HostDisplayBackend {
    pub(crate) const fn from_raw_parent(parent: &RawWindowHandle) -> Self {
        match parent {
            RawWindowHandle::WaylandSurface { .. } | RawWindowHandle::WaylandNested { .. } => {
                Self::Wayland
            }
            RawWindowHandle::X11(_) => Self::X11,
            _ => Self::DefaultOs,
        }
    }
}

#[derive(Clone, Copy)]
enum BackendPolicy {
    OsNative,
    Headless {
        work_area: Option<(i32, i32, u32, u32)>,
    },
}

type PersistHook = dyn Fn(&DockPersistState) + Send + Sync;
type OpenChangedHook = dyn Fn(bool) + Send + Sync;

enum WorkerCmd {
    Reconcile { seq: u64 },
    SetThickness(u32),
    SetBackdrop(Backdrop),
    NativeClosed { epoch: u64, seq: u64 },
    SimulateNativeClose { seq: u64 },
    Shutdown,
}

struct WorkerHandle {
    tx: std::sync::mpsc::Sender<WorkerCmd>,
    thread_id: ThreadId,
    join: Option<JoinHandle<()>>,
}

struct ColdDockState {
    initialized: bool,
    output: Option<String>,
    outputs_cache: Option<Arc<[String]>>,
    namespace: String,
    bounds_pt: (u32, u32),
    floating_size: (u32, u32),
    backdrop: Option<Backdrop>,
    backend_policy: BackendPolicy,
    host_backend: HostDisplayBackend,
    host_context: Option<PluginContext>,
    spec: Option<DetachedSpec>,
    on_persist: Option<Arc<PersistHook>>,
    on_any_open_changed: Option<Arc<OpenChangedHook>>,
    worker: Option<WorkerHandle>,
    #[cfg(target_os = "macos")]
    mac_pump: Option<(u64, EditorMode, Option<String>, MainThreadPump)>,
}

impl Default for ColdDockState {
    fn default() -> Self {
        Self {
            initialized: false,
            output: None,
            outputs_cache: None,
            namespace: DEFAULT_DOCK_NAMESPACE.to_owned(),
            bounds_pt: (MIN_DOCK_THICKNESS_PX, MAX_DOCK_THICKNESS_PX),
            floating_size: (800, 500),
            backdrop: None,
            backend_policy: BackendPolicy::OsNative,
            host_backend: HostDisplayBackend::DefaultOs,
            host_context: None,
            spec: None,
            on_persist: None,
            on_any_open_changed: None,
            worker: None,
            #[cfg(target_os = "macos")]
            mac_pump: None,
        }
    }
}

pub(crate) struct DockShared {
    mode: AtomicU8,
    thickness_pt: AtomicU32,
    min_thickness_pt: AtomicU32,
    max_thickness_pt: AtomicU32,
    reserved: AtomicBool,
    embedded_open: AtomicBool,
    detached_open: AtomicBool,
    any_open: AtomicBool,
    shut_down: AtomicBool,
    wake_deferred: AtomicBool,
    #[cfg(target_os = "macos")]
    mac_epoch: AtomicU64,
    #[cfg(target_os = "macos")]
    mac_pending_thickness: AtomicU32,
    #[cfg(target_os = "macos")]
    mac_pending_backdrop: AtomicU8,
    #[cfg(target_os = "macos")]
    mac_simulate_close: AtomicBool,
    embedded_wake: Mutex<Option<WakeHandle>>,
    detached_wake: Mutex<Option<WakeHandle>>,
    #[cfg(target_os = "macos")]
    mac_pump_waker: Mutex<Option<MainThreadWaker>>,
    queued_seq: AtomicU64,
    applied_seq: (Mutex<u64>, Condvar),
    cold: Mutex<ColdDockState>,
}

impl Default for DockShared {
    fn default() -> Self {
        Self {
            mode: AtomicU8::new(MODE_EMBEDDED),
            thickness_pt: AtomicU32::new(DEFAULT_DOCK_THICKNESS_PT),
            min_thickness_pt: AtomicU32::new(MIN_DOCK_THICKNESS_PX),
            max_thickness_pt: AtomicU32::new(MAX_DOCK_THICKNESS_PX),
            reserved: AtomicBool::new(false),
            embedded_open: AtomicBool::new(false),
            detached_open: AtomicBool::new(false),
            any_open: AtomicBool::new(false),
            shut_down: AtomicBool::new(false),
            wake_deferred: AtomicBool::new(false),
            #[cfg(target_os = "macos")]
            mac_epoch: AtomicU64::new(0),
            #[cfg(target_os = "macos")]
            mac_pending_thickness: AtomicU32::new(0),
            #[cfg(target_os = "macos")]
            mac_pending_backdrop: AtomicU8::new(u8::MAX),
            #[cfg(target_os = "macos")]
            mac_simulate_close: AtomicBool::new(false),
            embedded_wake: Mutex::new(None),
            detached_wake: Mutex::new(None),
            #[cfg(target_os = "macos")]
            mac_pump_waker: Mutex::new(None),
            queued_seq: AtomicU64::new(0),
            applied_seq: (Mutex::new(0), Condvar::new()),
            cold: Mutex::new(ColdDockState::default()),
        }
    }
}

impl fmt::Debug for DockShared {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("DockShared")
            .field("mode", &self.mode())
            .field("thickness_pt", &self.thickness_pt())
            .field("any_open", &self.is_any_open())
            .field("reserved", &self.is_reserved())
            .finish()
    }
}

impl DockShared {
    #[inline]
    pub(crate) fn mode(&self) -> EditorMode {
        EditorMode::from_u8(self.mode.load(Ordering::Acquire))
    }

    #[inline]
    pub(crate) fn is_reserved(&self) -> bool {
        self.reserved.load(Ordering::Acquire)
    }

    #[inline]
    pub(crate) fn is_any_open(&self) -> bool {
        self.any_open.load(Ordering::Acquire)
    }

    #[inline]
    pub(crate) fn is_embedded_open(&self) -> bool {
        self.embedded_open.load(Ordering::Acquire)
    }

    #[inline]
    pub(crate) fn is_detached_open(&self) -> bool {
        self.detached_open.load(Ordering::Acquire)
    }

    #[inline]
    pub(crate) fn thickness_bounds_pt(&self) -> (u32, u32) {
        let lo = self
            .min_thickness_pt
            .load(Ordering::Acquire)
            .clamp(MIN_DOCK_THICKNESS_PX, MAX_DOCK_THICKNESS_PX);
        let hi = self
            .max_thickness_pt
            .load(Ordering::Acquire)
            .clamp(lo, MAX_DOCK_THICKNESS_PX);
        (lo, hi)
    }

    #[inline]
    pub(crate) fn clamp_thickness(&self, pt: u32) -> u32 {
        let (lo, hi) = self.thickness_bounds_pt();
        pt.clamp(lo, hi)
    }

    #[inline]
    pub(crate) fn thickness_pt(&self) -> u32 {
        self.clamp_thickness(self.thickness_pt.load(Ordering::Acquire))
    }

    /// Real-time audio-safe composite wakeup: zero heap allocations, atomic fast-path when closed,
    /// `try_lock()` on wake slots with an atomic deferred-wake fallback if a UI swap is in flight.
    pub(crate) fn wake_realtime(&self) {
        if !self.any_open.load(Ordering::Acquire) {
            return;
        }
        if let Ok(g) = self.embedded_wake.try_lock() {
            if let Some(w) = g.as_ref() {
                w.wake();
            }
        } else {
            self.wake_deferred.store(true, Ordering::Release);
        }
        if let Ok(g) = self.detached_wake.try_lock() {
            if let Some(w) = g.as_ref() {
                w.wake();
            }
        } else {
            self.wake_deferred.store(true, Ordering::Release);
        }
        #[cfg(target_os = "macos")]
        if let Ok(g) = self.mac_pump_waker.try_lock() {
            if let Some(w) = g.as_ref() {
                w.wake();
            }
        } else {
            self.wake_deferred.store(true, Ordering::Release);
        }
    }

    fn wake_embedded_blocking(&self) {
        if let Some(w) = lock_unpoison(&self.embedded_wake).as_ref() {
            w.wake();
        }
    }

    fn wake_detached_blocking(&self) {
        if let Some(w) = lock_unpoison(&self.detached_wake).as_ref() {
            w.wake();
        }
        #[cfg(target_os = "macos")]
        if let Some(w) = lock_unpoison(&self.mac_pump_waker).as_ref() {
            w.wake();
        }
    }

    fn flush_deferred_wake(&self) {
        if self.wake_deferred.swap(false, Ordering::AcqRel) {
            self.wake_embedded_blocking();
            self.wake_detached_blocking();
        }
    }

    fn sync_any_open(&self) {
        let next = self.embedded_open.load(Ordering::Acquire)
            || self.detached_open.load(Ordering::Acquire);
        let prev = self.any_open.swap(next, Ordering::AcqRel);
        if prev != next {
            let cb = lock_unpoison(&self.cold).on_any_open_changed.clone();
            if let Some(cb) = cb {
                cb(next);
            }
        }
    }

    fn set_embedded_wake(&self, wake: Option<WakeHandle>) {
        let is_open = wake.is_some();
        *lock_unpoison(&self.embedded_wake) = wake;
        self.embedded_open.store(is_open, Ordering::Release);
        self.sync_any_open();
        self.flush_deferred_wake();
    }

    fn set_detached_wake(&self, wake: Option<WakeHandle>) {
        *lock_unpoison(&self.detached_wake) = wake;
        self.flush_deferred_wake();
    }

    fn mark_applied(&self, seq: u64) {
        let mut g = lock_unpoison(&self.applied_seq.0);
        if seq > *g {
            *g = seq;
        }
        self.applied_seq.1.notify_all();
    }

    pub(crate) fn wait_idle(&self, timeout: Duration) -> bool {
        let target = self.queued_seq.load(Ordering::Acquire);
        {
            let c = lock_unpoison(&self.cold);
            if let Some(w) = &c.worker
                && w.thread_id == std::thread::current().id()
            {
                return false;
            }
        }
        let deadline = Instant::now() + timeout;
        let mut cur = lock_unpoison(&self.applied_seq.0);
        while *cur < target {
            let Some(rem) = deadline.checked_duration_since(Instant::now()) else {
                return false;
            };
            if rem.is_zero() {
                return false;
            }
            let (guard, res) = self
                .applied_seq
                .1
                .wait_timeout(cur, rem)
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            cur = guard;
            if res.timed_out() {
                return *cur >= target;
            }
        }
        true
    }

    fn fire_persist(&self) {
        let (hook, state) = {
            let c = lock_unpoison(&self.cold);
            (
                c.on_persist.clone(),
                DockPersistState {
                    mode: self.mode(),
                    output: c.output.clone(),
                    thickness_pt: self.thickness_pt(),
                },
            )
        };
        if let Some(hook) = hook {
            hook(&state);
        }
    }

    pub(crate) fn configure(self: &Arc<Self>, cfg: &DockConfig, spec: DetachedSpec) {
        self.shut_down.store(false, Ordering::Release);
        let lo = cfg
            .bounds_pt
            .0
            .clamp(MIN_DOCK_THICKNESS_PX, MAX_DOCK_THICKNESS_PX);
        let hi = cfg.bounds_pt.1.clamp(lo, MAX_DOCK_THICKNESS_PX);
        self.min_thickness_pt.store(lo, Ordering::Release);
        self.max_thickness_pt.store(hi, Ordering::Release);

        let mut c = lock_unpoison(&self.cold);
        c.bounds_pt = (lo, hi);
        c.namespace.clone_from(&cfg.namespace);
        c.backend_policy = cfg.backend_policy;
        if let Some(p) = &cfg.on_persist {
            c.on_persist = Some(Arc::clone(p));
        }
        c.floating_size = spec.size;
        if c.backdrop.is_none() {
            c.backdrop = Some(spec.backdrop);
        }
        c.spec = Some(spec);
        if !c.initialized {
            c.initialized = true;
            c.output.clone_from(&cfg.initial_output);
            self.mode.store(cfg.initial_mode.to_u8(), Ordering::Release);
            self.thickness_pt
                .store(cfg.initial_thickness_pt.clamp(lo, hi), Ordering::Release);
        }
    }

    pub(crate) fn update_spec(&self, spec: DetachedSpec) {
        let mut c = lock_unpoison(&self.cold);
        c.backdrop = Some(spec.backdrop);
        c.spec = Some(spec);
    }

    pub(crate) fn note_host_logical_size(&self, size: (u32, u32)) {
        if size.0 > 0 && size.1 > 0 {
            lock_unpoison(&self.cold).floating_size = size;
        }
    }

    pub(crate) fn on_embedded_open(
        self: &Arc<Self>,
        context: &PluginContext,
        backend: HostDisplayBackend,
        host_size: (u32, u32),
        wake: WakeHandle,
    ) {
        {
            let mut c = lock_unpoison(&self.cold);
            c.host_context = Some(context.clone());
            c.host_backend = backend;
            if host_size.0 > 0 && host_size.1 > 0 {
                c.floating_size = host_size;
            }
        }
        self.set_embedded_wake(Some(wake));
        if self.mode() != EditorMode::Embedded {
            self.request_reconcile();
        }
    }

    pub(crate) fn on_embedded_close(&self) {
        self.set_embedded_wake(None);
    }

    fn uses_macos_pump(&self) -> bool {
        #[cfg(target_os = "macos")]
        {
            matches!(
                lock_unpoison(&self.cold).backend_policy,
                BackendPolicy::OsNative
            ) && MainThreadPump::is_supported()
        }
        #[cfg(not(target_os = "macos"))]
        {
            false
        }
    }

    fn ensure_worker_locked(
        self: &Arc<Self>,
        c: &mut ColdDockState,
    ) -> Option<std::sync::mpsc::Sender<WorkerCmd>> {
        if self.shut_down.load(Ordering::Acquire) {
            return None;
        }
        if let Some(w) = &c.worker {
            return Some(w.tx.clone());
        }
        let (tx, rx) = std::sync::mpsc::channel::<WorkerCmd>();
        let (id_tx, id_rx) = std::sync::mpsc::sync_channel::<ThreadId>(1);
        let shared = Arc::clone(self);
        let tx_worker = tx.clone();
        let join = std::thread::Builder::new()
            .name("morf-dock-mgr".to_owned())
            .stack_size(8 * 1024 * 1024)
            .spawn(move || {
                let _ = id_tx.send(std::thread::current().id());
                run_dock_worker(rx, tx_worker, shared);
            })
            .ok()?;
        let thread_id = id_rx.recv().ok()?;
        c.worker = Some(WorkerHandle {
            tx: tx.clone(),
            thread_id,
            join: Some(join),
        });
        Some(tx)
    }

    fn request_reconcile(self: &Arc<Self>) {
        if self.shut_down.load(Ordering::Acquire) {
            return;
        }
        if self.uses_macos_pump() {
            #[cfg(target_os = "macos")]
            {
                let seq = self.queued_seq.fetch_add(1, Ordering::AcqRel) + 1;
                let shared = Arc::clone(self);
                if morf_os::is_macos_main_thread() {
                    // Defer to next main-runloop turn if invoked re-entrantly from inside a pump step;
                    // if no runloop is spinning, fall back to inline execution.
                    if morf_os::dispatch_on_main_thread({
                        let shared = Arc::clone(&shared);
                        move || {
                            reconcile_macos_main(&shared);
                            shared.mark_applied(seq);
                        }
                    })
                    .is_err()
                    {
                        reconcile_macos_main(&shared);
                        shared.mark_applied(seq);
                    }
                } else if morf_os::dispatch_on_main_thread(move || {
                    reconcile_macos_main(&shared);
                    shared.mark_applied(seq);
                })
                .is_err()
                {
                    self.mark_applied(seq);
                }
            }
            return;
        }
        let seq = self.queued_seq.fetch_add(1, Ordering::AcqRel) + 1;
        let tx = {
            let mut c = lock_unpoison(&self.cold);
            if self.mode() == EditorMode::Embedded && c.worker.is_none() {
                drop(c);
                self.mark_applied(seq);
                return;
            }
            self.ensure_worker_locked(&mut c)
        };
        if let Some(tx) = tx {
            if tx.send(WorkerCmd::Reconcile { seq }).is_err() {
                self.mark_applied(seq);
            }
        } else {
            self.mark_applied(seq);
        }
    }

    pub(crate) fn set_mode(self: &Arc<Self>, next: EditorMode) {
        let prev = EditorMode::from_u8(self.mode.swap(next.to_u8(), Ordering::AcqRel));
        if next == EditorMode::Embedded {
            self.reserved.store(false, Ordering::Release);
        }
        if prev != next {
            self.fire_persist();
        }
        self.request_reconcile();
        self.wake_embedded_blocking();
    }

    pub(crate) fn set_output(self: &Arc<Self>, output: Option<String>) {
        let normalized = output.filter(|s| !s.is_empty());
        let changed = {
            let mut c = lock_unpoison(&self.cold);
            if c.output == normalized {
                false
            } else {
                c.output = normalized;
                true
            }
        };
        if changed {
            self.fire_persist();
            if self.mode().is_docked() {
                self.request_reconcile();
            }
            self.wake_embedded_blocking();
            self.wake_detached_blocking();
        }
    }

    pub(crate) fn set_thickness_pt(self: &Arc<Self>, thickness_pt: u32, commit: bool) {
        let clamped = self.clamp_thickness(thickness_pt);
        let prev = self.thickness_pt.swap(clamped, Ordering::AcqRel);
        if prev != clamped && self.mode().is_docked() {
            if self.uses_macos_pump() {
                #[cfg(target_os = "macos")]
                {
                    self.mac_pending_thickness.store(clamped, Ordering::Release);
                    self.wake_detached_blocking();
                }
            } else {
                let tx = lock_unpoison(&self.cold)
                    .worker
                    .as_ref()
                    .map(|w| w.tx.clone());
                if let Some(tx) = tx {
                    let _ = tx.send(WorkerCmd::SetThickness(clamped));
                }
            }
        }
        if commit {
            self.fire_persist();
        }
    }

    pub(crate) fn set_backdrop(self: &Arc<Self>, backdrop: Backdrop) {
        lock_unpoison(&self.cold).backdrop = Some(backdrop);
        if self.mode() != EditorMode::Embedded {
            if self.uses_macos_pump() {
                #[cfg(target_os = "macos")]
                {
                    let code = match backdrop {
                        Backdrop::Opaque => 0,
                        Backdrop::Translucent => 1,
                        Backdrop::Frosted => 2,
                    };
                    self.mac_pending_backdrop.store(code, Ordering::Release);
                    self.wake_detached_blocking();
                }
            } else {
                let tx = lock_unpoison(&self.cold)
                    .worker
                    .as_ref()
                    .map(|w| w.tx.clone());
                if let Some(tx) = tx {
                    let _ = tx.send(WorkerCmd::SetBackdrop(backdrop));
                }
            }
        }
    }

    pub(crate) fn outputs(&self) -> Arc<[String]> {
        {
            let c = lock_unpoison(&self.cold);
            if let Some(cached) = &c.outputs_cache {
                return Arc::clone(cached);
            }
        }
        self.refresh_outputs()
    }

    pub(crate) fn refresh_outputs(&self) -> Arc<[String]> {
        let list: Arc<[String]> = morf_os::dock_outputs().into();
        lock_unpoison(&self.cold).outputs_cache = Some(Arc::clone(&list));
        list
    }

    pub(crate) fn output(&self) -> Option<String> {
        lock_unpoison(&self.cold).output.clone()
    }

    pub(crate) fn simulate_native_close(self: &Arc<Self>) -> bool {
        if !self.is_detached_open() {
            return false;
        }
        if self.uses_macos_pump() {
            #[cfg(target_os = "macos")]
            {
                self.mac_simulate_close.store(true, Ordering::Release);
                self.wake_detached_blocking();
                return true;
            }
        }
        let seq = self.queued_seq.fetch_add(1, Ordering::AcqRel) + 1;
        let tx = lock_unpoison(&self.cold)
            .worker
            .as_ref()
            .map(|w| w.tx.clone());
        if let Some(tx) = tx
            && tx.send(WorkerCmd::SimulateNativeClose { seq }).is_ok()
        {
            self.wake_detached_blocking();
            return true;
        }
        self.mark_applied(seq);
        false
    }

    pub(crate) fn shutdown(&self) {
        if self.shut_down.swap(true, Ordering::AcqRel) {
            return;
        }
        self.reserved.store(false, Ordering::Release);

        #[cfg(target_os = "macos")]
        {
            let pump = lock_unpoison(&self.cold).mac_pump.take();
            if let Some((_, _, _, pump)) = pump {
                pump.close();
            }
            *lock_unpoison(&self.mac_pump_waker) = None;
        }

        let worker = lock_unpoison(&self.cold).worker.take();
        if let Some(mut w) = worker {
            let _ = w.tx.send(WorkerCmd::Shutdown);
            self.wake_detached_blocking();
            if w.thread_id != std::thread::current().id()
                && let Some(join) = w.join.take()
            {
                let _ = join.join();
            }
        }

        self.set_detached_wake(None);
        self.detached_open.store(false, Ordering::Release);
        self.sync_any_open();
        {
            let mut c = lock_unpoison(&self.cold);
            c.spec = None;
            c.host_context = None;
            c.on_persist = None;
            c.on_any_open_changed = None;
        }
    }
}

struct DockOwner {
    shared: Arc<DockShared>,
}

impl Drop for DockOwner {
    fn drop(&mut self) {
        self.shared.shutdown();
    }
}

/// Plugin-instance-owned docking session handle (`Clone + Default + Send + Sync + 'static`).
///
/// Store `DockSlot` on your plugin or shared instance state (NOT inside a transient editor view)
/// so detached floating and edge-docked windows remain live across DAW `Editor::close()` and
/// `drop(PluginEditor)`, and tear down deterministically on [`Self::shutdown`] or final drop.
#[derive(Clone)]
pub struct DockSlot {
    owner: Arc<DockOwner>,
    shared: Arc<DockShared>,
}

impl Default for DockSlot {
    fn default() -> Self {
        Self::new()
    }
}

impl fmt::Debug for DockSlot {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("DockSlot")
            .field("active_mode", &self.active_mode())
            .field("any_open", &self.is_any_open())
            .field("embedded_open", &self.is_embedded_open())
            .field("detached_open", &self.is_detached_open())
            .field("reserved", &self.is_reserved())
            .finish()
    }
}

impl DockSlot {
    /// Creates an idle [`DockSlot`] with zero threads and zero OS windows allocated.
    #[must_use]
    pub fn new() -> Self {
        let shared = Arc::new(DockShared::default());
        let owner = Arc::new(DockOwner {
            shared: Arc::clone(&shared),
        });
        Self { owner, shared }
    }

    /// True while either the embedded DAW editor or a detached/docked OS window is open.
    #[inline]
    #[must_use]
    pub fn is_any_open(&self) -> bool {
        self.shared.is_any_open()
    }

    /// True while the DAW's embedded editor slot is currently open.
    #[inline]
    #[must_use]
    pub fn is_embedded_open(&self) -> bool {
        self.shared.is_embedded_open()
    }

    /// True while a detached floating or edge-docked OS window is currently open.
    #[inline]
    #[must_use]
    pub fn is_detached_open(&self) -> bool {
        self.shared.is_detached_open()
    }

    /// Current active [`EditorMode`] (`Embedded`, `Floating`, or `Docked(edge)`).
    #[inline]
    #[must_use]
    pub fn active_mode(&self) -> EditorMode {
        self.shared.mode()
    }

    /// True when an active edge-docked window succeeded in reserving OS desktop work area.
    #[inline]
    #[must_use]
    pub fn is_reserved(&self) -> bool {
        self.shared.is_reserved()
    }

    /// Real-time audio-safe composite waker ringing the embedded and/or detached editor loop.
    #[inline]
    pub fn wake(&self) {
        self.shared.wake_realtime();
    }

    /// Installs a callback fired whenever [`Self::is_any_open`] transitions between `false` and `true`
    /// (useful for gating background DSP meter/spectrum analysis to 0% CPU when all UIs are closed).
    pub fn on_any_open_changed(&self, callback: impl Fn(bool) + Send + Sync + 'static) {
        lock_unpoison(&self.shared.cold).on_any_open_changed = Some(Arc::new(callback));
    }

    /// Returns a non-owning [`EditorDock`] controller bound to this slot.
    #[must_use]
    pub fn controller(&self) -> EditorDock {
        let _ = &self.owner;
        EditorDock {
            shared: Arc::clone(&self.shared),
        }
    }

    /// Triggers a native `CloseRequested` on the currently open detached/docked window (if any),
    /// returning `true` when queued. Useful for integration tests verifying native close recovery.
    pub fn simulate_native_close(&self) -> bool {
        self.shared.simulate_native_close()
    }

    /// Blocks up to `timeout` until all queued mode/close transitions have settled on the worker.
    pub fn wait_idle(&self, timeout: Duration) -> bool {
        self.shared.wait_idle(timeout)
    }

    /// Deterministically closes any detached/docked OS window and joins the worker thread (or
    /// closes `MainThreadPump` on macOS) so OS struts / AppBars release before plugin DLL unload.
    pub fn shutdown(&self) {
        self.shared.shutdown();
    }
}

/// Declarative opt-in docking configuration passed to [`PluginEditor::with_docking`].
#[derive(Clone)]
pub struct DockConfig {
    pub(crate) shared: Arc<DockShared>,
    initial_mode: EditorMode,
    initial_output: Option<String>,
    initial_thickness_pt: u32,
    bounds_pt: (u32, u32),
    namespace: String,
    on_persist: Option<Arc<PersistHook>>,
    backend_policy: BackendPolicy,
}

impl fmt::Debug for DockConfig {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("DockConfig")
            .field("initial_mode", &self.initial_mode)
            .field("initial_output", &self.initial_output)
            .field("initial_thickness_pt", &self.initial_thickness_pt)
            .field("bounds_pt", &self.bounds_pt)
            .field("namespace", &self.namespace)
            .finish()
    }
}

impl DockConfig {
    /// Binds a [`PluginEditor`] to the plugin instance's [`DockSlot`] without taking ownership of
    /// [`DockSlot`]'s teardown lifetime (so `drop(PluginEditor)` never kills a detached window).
    #[must_use]
    pub fn new(slot: &DockSlot) -> Self {
        Self {
            shared: Arc::clone(&slot.shared),
            initial_mode: EditorMode::Embedded,
            initial_output: None,
            initial_thickness_pt: DEFAULT_DOCK_THICKNESS_PT,
            bounds_pt: (MIN_DOCK_THICKNESS_PX, MAX_DOCK_THICKNESS_PX),
            namespace: DEFAULT_DOCK_NAMESPACE.to_owned(),
            on_persist: None,
            backend_policy: BackendPolicy::OsNative,
        }
    }

    /// Sets the initial [`EditorMode`] loaded from saved user preferences on first open.
    #[must_use]
    pub fn with_initial_mode(mut self, mode: EditorMode) -> Self {
        self.initial_mode = mode;
        self
    }

    /// Sets the initial target display output identifier loaded from saved user preferences.
    #[must_use]
    pub fn with_initial_output(mut self, output: Option<String>) -> Self {
        self.initial_output = output.filter(|s| !s.is_empty());
        self
    }

    /// Sets the initial logical dock strip thickness in points (`100..=1024`).
    #[must_use]
    pub fn with_initial_thickness_pt(mut self, thickness_pt: u32) -> Self {
        self.initial_thickness_pt =
            thickness_pt.clamp(MIN_DOCK_THICKNESS_PX, MAX_DOCK_THICKNESS_PX);
        self
    }

    /// Restricts interactive and programmatic dock thickness to `[min_pt, max_pt]` (clamped within `100..=1024`).
    #[must_use]
    pub fn with_thickness_bounds_pt(mut self, min_pt: u32, max_pt: u32) -> Self {
        let lo = min_pt.clamp(MIN_DOCK_THICKNESS_PX, MAX_DOCK_THICKNESS_PX);
        let hi = max_pt.clamp(lo, MAX_DOCK_THICKNESS_PX);
        self.bounds_pt = (lo, hi);
        self.initial_thickness_pt = self.initial_thickness_pt.clamp(lo, hi);
        self
    }

    /// Sets the Wayland layer-shell / OS dock namespace (defaults to `"morf-dock"`).
    #[must_use]
    pub fn with_namespace(mut self, namespace: impl Into<String>) -> Self {
        let ns = namespace.into();
        if !ns.is_empty() {
            self.namespace = ns;
        }
        self
    }

    /// Callback invoked whenever `mode`, `output`, or committed `thickness_pt` changes
    /// (including automatic fallback to [`EditorMode::Embedded`] on OS window close).
    #[must_use]
    pub fn with_on_persist(
        mut self,
        hook: impl Fn(&DockPersistState) + Send + Sync + 'static,
    ) -> Self {
        self.on_persist = Some(Arc::new(hook));
        self
    }

    /// Runs detached floating and docked windows against [`morf_os::ParentWindow::Headless`]
    /// with an optional synthetic work area `(x, y, w, h)` for deterministic CI unit testing.
    #[must_use]
    pub fn with_headless(mut self, work_area: Option<(i32, i32, u32, u32)>) -> Self {
        self.backend_policy = BackendPolicy::Headless { work_area };
        self
    }
}

/// View-accessible docking controller exposed via [`crate::EditorWindows::dock`] and [`DockSlot::controller`].
///
/// Holds a non-owning reference to the session state so cloning `EditorDock` into views never
/// prevents deterministic [`DockSlot`] teardown on plugin unload.
#[derive(Clone)]
pub struct EditorDock {
    pub(crate) shared: Arc<DockShared>,
}

impl fmt::Debug for EditorDock {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("EditorDock")
            .field("mode", &self.mode())
            .field("is_reserved", &self.is_reserved())
            .field("thickness_pt", &self.thickness_pt())
            .finish()
    }
}

impl EditorDock {
    /// Current [`EditorMode`] (`Embedded`, `Floating`, or `Docked(edge)`).
    #[inline]
    #[must_use]
    pub fn mode(&self) -> EditorMode {
        self.shared.mode()
    }

    /// True while either the embedded DAW editor or a detached/docked OS window is open.
    #[inline]
    #[must_use]
    pub fn is_any_open(&self) -> bool {
        self.shared.is_any_open()
    }

    /// Real-time audio-safe composite waker ringing the embedded and/or detached editor loop.
    #[inline]
    pub fn wake(&self) {
        self.shared.wake_realtime();
    }

    /// True when the active edge-docked strip reserved exclusive OS desktop work area.
    #[inline]
    #[must_use]
    pub fn is_reserved(&self) -> bool {
        self.shared.is_reserved()
    }

    /// Cached list of active desktop display output names from [`morf_os::dock_outputs`].
    #[must_use]
    pub fn outputs(&self) -> Arc<[String]> {
        self.shared.outputs()
    }

    /// Re-queries [`morf_os::dock_outputs`] and refreshes the cached output list.
    #[must_use]
    pub fn refresh_outputs(&self) -> Arc<[String]> {
        self.shared.refresh_outputs()
    }

    /// Currently selected target display output name (`None` = primary / OS default monitor).
    #[must_use]
    pub fn output(&self) -> Option<String> {
        self.shared.output()
    }

    /// Current logical dock strip thickness in points.
    #[inline]
    #[must_use]
    pub fn thickness_pt(&self) -> u32 {
        self.shared.thickness_pt()
    }

    /// Allowed `(min_pt, max_pt)` logical dock thickness bounds.
    #[inline]
    #[must_use]
    pub fn thickness_bounds_pt(&self) -> (u32, u32) {
        self.shared.thickness_bounds_pt()
    }

    /// Switches to `mode` (`Embedded`, `Floating`, or `Docked(edge)`), persisting immediately.
    pub fn set_mode(&self, mode: EditorMode) {
        self.shared.set_mode(mode);
    }

    /// Selects the target display output (`None` = primary monitor), moving any open docked strip.
    pub fn set_output(&self, output: Option<String>) {
        self.shared.set_output(output);
    }

    /// Updates logical dock strip thickness in points; invokes `on_persist` when `commit` is `true`.
    pub fn set_thickness_pt(&self, thickness_pt: u32, commit: bool) {
        self.shared.set_thickness_pt(thickness_pt, commit);
    }

    /// Live-updates the detached/docked OS window backdrop.
    pub fn set_backdrop(&self, backdrop: Backdrop) {
        self.shared.set_backdrop(backdrop);
    }

    /// Closes any detached/docked OS window and returns the UI to the embedded DAW host window.
    pub fn return_to_host(&self) {
        self.set_mode(EditorMode::Embedded);
    }

    /// Blocks up to `timeout` until queued transitions have settled on the worker.
    pub fn wait_idle(&self, timeout: Duration) -> bool {
        self.shared.wait_idle(timeout)
    }
}

#[derive(Clone)]
pub(crate) struct DockAttachment {
    pub(crate) shared: Arc<DockShared>,
}

impl DockAttachment {
    pub(crate) fn controller(&self) -> EditorDock {
        EditorDock {
            shared: Arc::clone(&self.shared),
        }
    }
}

/// Embedded wrapper view that delegates 100% to `inner` when `mode == EditorMode::Embedded`
/// and automatically renders a lightweight 0 Hz-idle `"Detached — Return to Host"` stub
/// whenever a floating or edge-docked OS window owns the UI.
struct EmbeddedDockStubView {
    inner: Box<dyn View>,
    dock: EditorDock,
    last_mode: EditorMode,
}

impl View for EmbeddedDockStubView {
    fn build(&mut self, ui: &mut Ui) -> El {
        let mode = self.dock.mode();
        self.last_mode = mode;
        if mode == EditorMode::Embedded {
            return self.inner.build(ui);
        }
        let return_id = dock_return_to_host_id();
        if ui.clicked(return_id) {
            self.dock.return_to_host();
        }
        let hovered = ui.hovered(return_id);
        let active = ui.active(return_id);
        let btn_role = if active || hovered {
            Role::Accent
        } else {
            Role::Raised
        };
        let btn = row([body("Detached — Return to Host")])
            .pad(S)
            .radius(6.0)
            .fill(btn_role)
            .cursor(Cursor::Pointer)
            .id(return_id);
        col([caption(mode.status_label()), btn])
            .gap(S)
            .pad(M)
            .align(Align::Center)
            .justify(Justify::Center)
            .full()
            .fill(Role::Surface)
    }

    fn changed(&mut self) -> bool {
        let mode = self.dock.mode();
        if mode != self.last_mode {
            return true;
        }
        if mode == EditorMode::Embedded {
            self.inner.changed()
        } else {
            false
        }
    }

    fn wants_frame(&self) -> bool {
        if self.dock.mode() == EditorMode::Embedded {
            self.inner.wants_frame()
        } else {
            false
        }
    }

    fn after_frame(&mut self, ui: &mut Ui) {
        if self.last_mode == EditorMode::Embedded {
            self.inner.after_frame(ui);
        }
    }

    fn cancel(&mut self, ui: &mut Ui) {
        self.inner.cancel(ui);
    }

    fn zoom(&self, window: morf::Size) -> f64 {
        if self.dock.mode() == EditorMode::Embedded {
            self.inner.zoom(window)
        } else {
            1.0
        }
    }

    fn host_bounds(&self) -> Option<morf::HostBounds> {
        self.inner.host_bounds()
    }

    fn resize_policy(&self) -> Option<morf::ResizePolicy> {
        if self.dock.mode() == EditorMode::Embedded {
            self.inner.resize_policy()
        } else {
            Some(morf::ResizePolicy::Reflow)
        }
    }

    fn base_size(&self) -> Option<morf::Size> {
        self.inner.base_size()
    }

    fn user_scale_override(&self) -> Option<f32> {
        if self.dock.mode() == EditorMode::Embedded {
            self.inner.user_scale_override()
        } else {
            None
        }
    }

    fn request_resize(&mut self, width: u32, height: u32) -> bool {
        if self.dock.mode() == EditorMode::Embedded {
            self.inner.request_resize(width, height)
        } else {
            false
        }
    }

    fn rescaled(&mut self, scale: f64, logical: (u32, u32)) {
        self.inner.rescaled(scale, logical);
    }

    fn viewport_changed(&mut self, viewport: &morf::ViewportState) {
        self.inner.viewport_changed(viewport);
    }

    fn claims_key(&self, key: &morf::Key, mods: morf::Mods) -> bool {
        if self.dock.mode() == EditorMode::Embedded {
            self.inner.claims_key(key, mods)
        } else {
            false
        }
    }

    fn still(&self, ui: &Ui) -> bool {
        if self.dock.mode() == EditorMode::Embedded {
            self.inner.still(ui)
        } else {
            false
        }
    }

    fn hover_only_on_target_change(&self, ui: &Ui) -> bool {
        if self.dock.mode() == EditorMode::Embedded {
            self.inner.hover_only_on_target_change(ui)
        } else {
            true
        }
    }

    fn min_size(&self) -> morf::Size {
        if self.dock.mode() == EditorMode::Embedded {
            self.inner.min_size()
        } else {
            morf::Size::new(0.0, 0.0)
        }
    }
}

pub(crate) fn wrap_embedded_view(inner: Box<dyn View>, dock: EditorDock) -> Box<dyn View> {
    let last_mode = dock.mode();
    Box::new(EmbeddedDockStubView {
        inner,
        dock,
        last_mode,
    })
}

fn format_detached_title(base: &str, mode: EditorMode) -> String {
    match mode {
        EditorMode::Embedded | EditorMode::Floating => base.to_owned(),
        EditorMode::Docked(DockEdge::Top) => format!("{base} — Dock Top"),
        EditorMode::Docked(DockEdge::Bottom) => format!("{base} — Dock Bottom"),
        EditorMode::Docked(DockEdge::Left) => format!("{base} — Dock Left"),
        EditorMode::Docked(DockEdge::Right) => format!("{base} — Dock Right"),
    }
}

pub(crate) fn detached_initial_geometry(
    spec: &DetachedSpec,
    mode: EditorMode,
    thickness_pt: u32,
    floating_size: (u32, u32),
) -> ((u32, u32), (u32, u32)) {
    match mode {
        EditorMode::Docked(DockEdge::Top | DockEdge::Bottom) => (
            (floating_size.0.max(spec.size.0).max(480), thickness_pt),
            (MIN_DOCK_THICKNESS_PX, MIN_DOCK_THICKNESS_PX),
        ),
        EditorMode::Docked(DockEdge::Left | DockEdge::Right) => (
            (thickness_pt, floating_size.1.max(spec.size.1).max(320)),
            (MIN_DOCK_THICKNESS_PX, MIN_DOCK_THICKNESS_PX),
        ),
        EditorMode::Floating | EditorMode::Embedded => {
            let min = (spec.min.0.max(1), spec.min.1.max(1));
            let sz = (floating_size.0.max(min.0), floating_size.1.max(min.1));
            (sz, min)
        }
    }
}

struct DetachedOpenParams<'a> {
    policy: BackendPolicy,
    host_backend: HostDisplayBackend,
    mode: EditorMode,
    thickness_pt: u32,
    output: Option<String>,
    namespace: &'a str,
    title: &'a str,
}

fn open_detached_on_worker(
    ed: &mut PluginEditor,
    p: DetachedOpenParams<'_>,
    context: PluginContext,
    on_closed: Arc<dyn Fn() + Send + Sync>,
) -> bool {
    match (p.policy, p.mode) {
        (_, EditorMode::Embedded) => false,
        (BackendPolicy::Headless { work_area }, EditorMode::Floating) => {
            ed.open_floating_headless_with(context, p.title, work_area, on_closed)
        }
        (BackendPolicy::Headless { work_area }, EditorMode::Docked(edge)) => {
            let dock = DockOptions::new(edge, p.thickness_pt, p.output).with_namespace(p.namespace);
            ed.open_docked_headless(context, p.title, dock, work_area, on_closed)
        }
        (BackendPolicy::OsNative, EditorMode::Docked(edge)) => {
            let dock = DockOptions::new(edge, p.thickness_pt, p.output).with_namespace(p.namespace);
            if p.host_backend == HostDisplayBackend::Headless {
                ed.open_docked_headless(context, p.title, dock, None, on_closed)
            } else {
                ed.open_docked(context, p.title, dock, on_closed)
            }
        }
        (BackendPolicy::OsNative, EditorMode::Floating) => match p.host_backend {
            HostDisplayBackend::Headless => {
                ed.open_floating_headless_with(context, p.title, None, on_closed)
            }
            HostDisplayBackend::Wayland => {
                (ed.supports_floating_wayland()
                    && ed.open_floating_wayland(context.clone(), p.title, Arc::clone(&on_closed)))
                    || ed.open_floating(context, p.title, on_closed)
            }
            HostDisplayBackend::X11 => {
                (ed.supports_floating_x11()
                    && ed.open_floating_x11(context.clone(), p.title, Arc::clone(&on_closed)))
                    || ed.open_floating(context, p.title, on_closed)
            }
            HostDisplayBackend::DefaultOs => ed.open_floating(context, p.title, on_closed),
        },
    }
}

fn run_dock_worker(
    rx: std::sync::mpsc::Receiver<WorkerCmd>,
    tx: std::sync::mpsc::Sender<WorkerCmd>,
    shared: Arc<DockShared>,
) {
    struct ActiveDetached {
        epoch: u64,
        mode: EditorMode,
        output: Option<String>,
        editor: PluginEditor,
    }

    let mut active: Option<ActiveDetached> = None;
    let mut epoch: u64 = 0;

    let close_active = |active: &mut Option<ActiveDetached>, shared: &DockShared| {
        if let Some(mut cur) = active.take() {
            cur.editor.close();
        }
        shared.reserved.store(false, Ordering::Release);
        shared.set_detached_wake(None);
        shared.detached_open.store(false, Ordering::Release);
        shared.sync_any_open();
    };

    while let Ok(cmd) = rx.recv() {
        match cmd {
            WorkerCmd::SetThickness(pt) => {
                if let Some(cur) = &mut active
                    && cur.mode.is_docked()
                {
                    cur.editor.set_dock_thickness(pt);
                }
            }
            WorkerCmd::SetBackdrop(backdrop) => {
                if let Some(cur) = &mut active {
                    cur.editor.set_backdrop(backdrop);
                }
            }
            WorkerCmd::SimulateNativeClose { seq } => {
                if let Some(cur) = &active {
                    cur.editor.request_active_close();
                }
                shared.mark_applied(seq);
            }
            WorkerCmd::NativeClosed {
                epoch: closed_epoch,
                seq,
            } => {
                if active.as_ref().is_some_and(|a| a.epoch == closed_epoch) {
                    close_active(&mut active, &shared);
                    shared.mode.store(MODE_EMBEDDED, Ordering::Release);
                    shared.fire_persist();
                    shared.wake_embedded_blocking();
                }
                shared.mark_applied(seq);
            }
            WorkerCmd::Reconcile { seq } => {
                if shared.shut_down.load(Ordering::Acquire) {
                    close_active(&mut active, &shared);
                    shared.mark_applied(seq);
                    break;
                }
                let target = shared.mode();
                if target == EditorMode::Embedded {
                    close_active(&mut active, &shared);
                    shared.wake_embedded_blocking();
                    shared.mark_applied(seq);
                    continue;
                }
                let (spec, ctx, host_backend, policy, output, namespace, floating_size, backdrop) = {
                    let c = lock_unpoison(&shared.cold);
                    (
                        c.spec.clone(),
                        c.host_context.clone(),
                        c.host_backend,
                        c.backend_policy,
                        c.output.clone(),
                        c.namespace.clone(),
                        c.floating_size,
                        c.backdrop,
                    )
                };
                if let Some(cur) = &active
                    && cur.mode == target
                    && (!target.is_docked() || cur.output == output)
                    && cur.editor.is_open()
                {
                    shared.mark_applied(seq);
                    continue;
                }
                close_active(&mut active, &shared);

                let (Some(mut spec), Some(ctx)) = (spec, ctx) else {
                    shared.mark_applied(seq);
                    continue;
                };
                if let Some(b) = backdrop {
                    spec.backdrop = b;
                }
                let thickness_pt = shared.thickness_pt();
                let dock_ctrl = EditorDock {
                    shared: Arc::clone(&shared),
                };
                let shared_for_wake = Arc::clone(&shared);
                let mut ed = PluginEditor::from_detached_spec(
                    &spec,
                    dock_ctrl,
                    target,
                    thickness_pt,
                    floating_size,
                )
                .on_wake(move |w| {
                    shared_for_wake.set_detached_wake(w);
                });

                epoch = epoch.wrapping_add(1);
                let my_epoch = epoch;
                let tx_close = tx.clone();
                let shared_for_close = Arc::clone(&shared);
                let on_closed: Arc<dyn Fn() + Send + Sync> = Arc::new(move || {
                    let close_seq = shared_for_close.queued_seq.fetch_add(1, Ordering::AcqRel) + 1;
                    if tx_close
                        .send(WorkerCmd::NativeClosed {
                            epoch: my_epoch,
                            seq: close_seq,
                        })
                        .is_err()
                    {
                        shared_for_close.mark_applied(close_seq);
                    }
                });

                let title = format_detached_title(spec.title, target);
                if open_detached_on_worker(
                    &mut ed,
                    DetachedOpenParams {
                        policy,
                        host_backend,
                        mode: target,
                        thickness_pt,
                        output: output.clone(),
                        namespace: &namespace,
                        title: &title,
                    },
                    ctx,
                    on_closed,
                ) {
                    let reserved = target.is_docked() && ed.is_dock_reserved();
                    shared.reserved.store(reserved, Ordering::Release);
                    shared.detached_open.store(true, Ordering::Release);
                    shared.sync_any_open();
                    active = Some(ActiveDetached {
                        epoch: my_epoch,
                        mode: target,
                        output,
                        editor: ed,
                    });
                } else {
                    shared.mode.store(MODE_EMBEDDED, Ordering::Release);
                    shared.reserved.store(false, Ordering::Release);
                    shared.fire_persist();
                }
                shared.wake_embedded_blocking();
                shared.mark_applied(seq);
            }
            WorkerCmd::Shutdown => {
                close_active(&mut active, &shared);
                break;
            }
        }
    }
}

#[cfg(target_os = "macos")]
fn reconcile_macos_main(shared: &Arc<DockShared>) {
    if shared.shut_down.load(Ordering::Acquire) {
        return;
    }
    let target = shared.mode();
    let (spec, ctx, output, namespace, floating_size, backdrop) = {
        let mut c = lock_unpoison(&shared.cold);
        if target == EditorMode::Embedded {
            let old = c.mac_pump.take();
            drop(c);
            if let Some((_, _, _, pump)) = old {
                pump.close();
            }
            *lock_unpoison(&shared.mac_pump_waker) = None;
            shared.set_detached_wake(None);
            shared.reserved.store(false, Ordering::Release);
            shared.detached_open.store(false, Ordering::Release);
            shared.sync_any_open();
            shared.wake_embedded_blocking();
            return;
        }
        if let Some((_, cur_mode, cur_out, pump)) = &c.mac_pump
            && *cur_mode == target
            && (!target.is_docked() || *cur_out == output_from(&c))
            && pump.is_active()
        {
            return;
        }
        let out = c.output.clone();
        let tup = (
            c.spec.clone(),
            c.host_context.clone(),
            out,
            c.namespace.clone(),
            c.floating_size,
            c.backdrop,
        );
        if let Some((_, _, _, old_pump)) = c.mac_pump.take() {
            old_pump.close();
        }
        tup
    };
    *lock_unpoison(&shared.mac_pump_waker) = None;
    shared.set_detached_wake(None);

    let (Some(mut spec), Some(ctx)) = (spec, ctx) else {
        return;
    };
    if let Some(b) = backdrop {
        spec.backdrop = b;
    }
    let thickness_pt = shared.thickness_pt();
    let (init_sz, init_min) = detached_initial_geometry(&spec, target, thickness_pt, floating_size);
    let dock_opts = target
        .dock_edge()
        .map(|edge| DockOptions::new(edge, thickness_pt, output.clone()).with_namespace(namespace));
    let title = format_detached_title(spec.title, target);
    let my_epoch = shared.mac_epoch.fetch_add(1, Ordering::AcqRel) + 1;
    shared.mac_simulate_close.store(false, Ordering::Release);
    shared.mac_pending_thickness.store(0, Ordering::Release);
    shared
        .mac_pending_backdrop
        .store(u8::MAX, Ordering::Release);

    struct ActiveMacPump {
        ed: Box<crate::MorfEditor<crate::plugin::DynView>>,
        mgr: crate::PluginWindowManager,
        win_handle: crate::EditorWindows,
        mailbox: crate::plugin::EditorMailbox,
        last: Instant,
    }

    struct MacPumpState {
        epoch: u64,
        state: Option<ActiveMacPump>,
    }

    let shared_init = Arc::clone(shared);
    let shared_step = Arc::clone(shared);
    let pump_res = MainThreadPump::spawn(
        move |waker| {
            let win_res = NativeWindow::open_with_options(
                ParentWindow::AppKit(0),
                init_sz.0,
                init_sz.1,
                &title,
                WindowOpenOptions {
                    dock: dock_opts,
                    backdrop: spec.backdrop,
                },
            );
            let built = win_res.and_then(|mut win| {
                win.set_main_thread_waker(Some(waker.clone()));
                let reserved = target.is_docked() && win.is_dock_reserved();
                shared_init.reserved.store(reserved, Ordering::Release);
                let dock_ctrl = EditorDock {
                    shared: Arc::clone(&shared_init),
                };
                crate::plugin::build_editor_state_full(
                    win,
                    init_sz,
                    init_min,
                    if target.is_docked() { None } else { spec.max },
                    1.0,
                    None,
                    spec.resize_policy,
                    if target.is_docked() {
                        None
                    } else {
                        spec.host_bounds
                    },
                    Some(&spec.bounds_handle),
                    Some(dock_ctrl),
                    true,
                    false,
                    ctx,
                    &*spec.build,
                )
            });
            match built {
                Ok((ed, mgr, win_handle, actual_sz)) => {
                    *lock_unpoison(&shared_init.mac_pump_waker) = Some(waker);
                    shared_init.set_detached_wake(Some(ed.wake_handle()));
                    shared_init.detached_open.store(true, Ordering::Release);
                    shared_init.sync_any_open();
                    shared_init.wake_embedded_blocking();
                    let mailbox = crate::plugin::EditorMailbox::new(actual_sz);
                    MacPumpState {
                        epoch: my_epoch,
                        state: Some(ActiveMacPump {
                            ed,
                            mgr,
                            win_handle,
                            mailbox,
                            last: Instant::now(),
                        }),
                    }
                }
                Err(_) => {
                    shared_init.mode.store(MODE_EMBEDDED, Ordering::Release);
                    shared_init.reserved.store(false, Ordering::Release);
                    shared_init.fire_persist();
                    shared_init.wake_embedded_blocking();
                    MacPumpState {
                        epoch: my_epoch,
                        state: None,
                    }
                }
            }
        },
        move |st: &mut MacPumpState| {
            if shared_step.shut_down.load(Ordering::Acquire)
                || shared_step.mac_epoch.load(Ordering::Acquire) != st.epoch
            {
                st.state = None;
                return MainThreadStep::Close;
            }
            let Some(active) = &mut st.state else {
                return MainThreadStep::Close;
            };
            let pending_pt = shared_step.mac_pending_thickness.swap(0, Ordering::AcqRel);
            if pending_pt > 0 {
                active.ed.window_mut().set_dock_thickness(pending_pt);
            }
            let pending_bd = shared_step
                .mac_pending_backdrop
                .swap(u8::MAX, Ordering::AcqRel);
            if pending_bd != u8::MAX {
                let b = match pending_bd {
                    1 => Backdrop::Translucent,
                    2 => Backdrop::Frosted,
                    _ => Backdrop::Opaque,
                };
                let _ = active.ed.set_backdrop(b);
            }
            if shared_step.mac_simulate_close.swap(false, Ordering::AcqRel) {
                let _ = active.ed.handle_event(morf_os::NativeEvent::CloseRequested);
            }
            let now = Instant::now();
            let dt = now.duration_since(active.last).as_secs_f64();
            active.last = now;
            let mut ticked = active.ed.tick(dt).unwrap_or(false);
            let child_active = crate::plugin::step_windows(
                &mut active.ed,
                &mut active.mgr,
                &active.win_handle,
                &active.mailbox,
                dt,
                None,
            );
            if !ticked && child_active {
                ticked = active.ed.tick(0.0).unwrap_or(false);
            }
            if ticked {
                let _ = active.ed.take_user_intent();
            }
            if active.ed.close_requested() {
                active.mgr.close_all();
                st.state = None;
                if shared_step.mac_epoch.load(Ordering::Acquire) == st.epoch {
                    *lock_unpoison(&shared_step.mac_pump_waker) = None;
                    shared_step.set_detached_wake(None);
                    shared_step.reserved.store(false, Ordering::Release);
                    shared_step.detached_open.store(false, Ordering::Release);
                    shared_step.sync_any_open();
                    shared_step.mode.store(MODE_EMBEDDED, Ordering::Release);
                    shared_step.fire_persist();
                    shared_step.wake_embedded_blocking();
                }
                return MainThreadStep::Close;
            }
            if child_active || active.ed.wants_frame() {
                let hz = active.ed.window().refresh_hz();
                let interval_s = 1.0 / if hz.is_finite() && hz > 0.0 { hz } else { 60.0 };
                MainThreadStep::After(Duration::from_secs_f64(interval_s))
            } else if let Some(blink_s) = active.ed.driver().blink_wait_s() {
                MainThreadStep::After(Duration::from_secs_f64(blink_s.clamp(0.001, 1.0)))
            } else {
                MainThreadStep::Idle
            }
        },
    );

    if let Ok(pump) = pump_res {
        lock_unpoison(&shared.cold).mac_pump = Some((my_epoch, target, output, pump));
    } else {
        shared.mode.store(MODE_EMBEDDED, Ordering::Release);
        shared.reserved.store(false, Ordering::Release);
        shared.fire_persist();
        shared.wake_embedded_blocking();
    }
}

#[cfg(target_os = "macos")]
fn output_from(c: &ColdDockState) -> Option<String> {
    c.output.clone()
}

/// Interactive drag accumulator for [`dock_resize_edge`] and [`dock_resize_handle`].
#[derive(Debug, Clone, Copy, Default)]
pub struct DockResizeDrag {
    edge: Option<DockEdge>,
    start_pt: f32,
    accum_pt: f32,
    last_pt: u32,
    was_active: bool,
}

impl DockResizeDrag {
    /// Creates an idle [`DockResizeDrag`] state.
    #[inline]
    #[must_use]
    pub const fn new() -> Self {
        Self {
            edge: None,
            start_pt: 0.0,
            accum_pt: 0.0,
            last_pt: 0,
            was_active: false,
        }
    }

    /// Clears any in-progress drag gesture state.
    #[inline]
    pub fn reset(&mut self) {
        *self = Self::new();
    }

    /// True while a drag gesture is actively held on the dock resize strip.
    #[inline]
    #[must_use]
    pub const fn is_active(&self) -> bool {
        self.was_active
    }
}

/// Builds an interactive zero-allocation inner-border resize overlay for an edge-docked strip.
///
/// - Uses cumulative `start + accum` math on fixed-origin edges (`DockEdge::Left`, `DockEdge::Top`)
///   for zero-drift 1:1 cursor tracking even when `effective_zoom` adapts mid-drag.
/// - Uses sub-pixel remainder incremental stepping on shifting-origin edges (`DockEdge::Right`,
///   `DockEdge::Bottom`) so OS window-origin shifts as thickness grows/shrinks never oscillate.
/// - Scales layout-space `ui.drag_delta_px` by `ui.viewport().effective_zoom()`.
///
/// Returns `(overlay_el, Some((new_thickness_pt, commit)))` when thickness changes (`commit = false`)
/// or when the drag gesture finishes (`commit = true`).
#[must_use]
pub fn dock_resize_edge(
    ui: &mut Ui,
    drag: &mut DockResizeDrag,
    edge: DockEdge,
    thickness_pt: u32,
    min_max_pt: (u32, u32),
    accent: Color,
) -> (El, Option<(u32, bool)>) {
    let lo = min_max_pt
        .0
        .clamp(MIN_DOCK_THICKNESS_PX, MAX_DOCK_THICKNESS_PX);
    let hi = min_max_pt.1.clamp(lo, MAX_DOCK_THICKNESS_PX);
    let cur = thickness_pt.clamp(lo, hi);
    let (horizontal, sign, shifting_origin) = match edge {
        DockEdge::Left => (true, 1.0_f32, false),
        DockEdge::Right => (true, -1.0_f32, true),
        DockEdge::Top => (false, 1.0_f32, false),
        DockEdge::Bottom => (false, -1.0_f32, true),
    };

    let id = dock_resize_edge_id();
    let edit = ui.edit(id);
    let held = ui.active(id);
    let hovered = ui.hovered(id);
    let mut update: Option<(u32, bool)> = None;

    if edit == Some(Edit::Begin) || (held && (!drag.was_active || drag.edge != Some(edge))) {
        drag.edge = Some(edge);
        drag.start_pt = cur as f32;
        drag.accum_pt = 0.0;
        drag.last_pt = cur;
        drag.was_active = true;
    }

    if held && drag.was_active {
        let raw_zoom = ui.viewport().effective_zoom();
        let zoom = if raw_zoom.is_finite() && raw_zoom > 1e-4 {
            raw_zoom
        } else {
            1.0
        };
        let delta = ui.drag_delta_px(id);
        let raw_axis = if horizontal { delta.x } else { delta.y };
        let step = if raw_axis.is_finite() {
            raw_axis * sign * zoom
        } else {
            0.0
        };
        if shifting_origin {
            drag.accum_pt += step;
            if drag.accum_pt.abs() >= 0.5 {
                let whole = drag.accum_pt.round();
                drag.accum_pt -= whole;
                let cand = ((drag.last_pt as f32) + whole)
                    .round()
                    .clamp(lo as f32, hi as f32) as u32;
                if cand != drag.last_pt {
                    drag.last_pt = cand;
                    update = Some((cand, false));
                }
            }
        } else {
            drag.accum_pt += step;
            let cand = (drag.start_pt + drag.accum_pt)
                .round()
                .clamp(lo as f32, hi as f32) as u32;
            if cand != drag.last_pt {
                drag.last_pt = cand;
                update = Some((cand, false));
            }
        }
    }

    if edit == Some(Edit::End) || (!held && drag.was_active) {
        let committed = drag.last_pt.clamp(lo, hi);
        drag.reset();
        update = Some((committed, true));
    } else if !held {
        drag.reset();
    }

    let vis = ui.viewport().layout_size();
    let et = morf::WINDOW_RESIZE_EDGE_THICKNESS;
    let cursor = if horizontal {
        Cursor::EwResize
    } else {
        Cursor::NsResize
    };
    let alpha = if held {
        0.85
    } else if hovered {
        0.55
    } else {
        0.0
    };
    let mut lin = accent.to_linear_rgba();
    lin.a = (lin.a * alpha).clamp(0.0, 1.0);
    let tint = Color::from_linear_rgba(lin);

    let strip = match edge {
        DockEdge::Left => block(et, vis.h.max(0.0))
            .fill(tint)
            .id(id)
            .cursor(cursor)
            .overlay_at((vis.w - et).max(0.0), 0.0),
        DockEdge::Right => block(et, vis.h.max(0.0))
            .fill(tint)
            .id(id)
            .cursor(cursor)
            .overlay_at(0.0, 0.0),
        DockEdge::Top => block(vis.w.max(0.0), et)
            .fill(tint)
            .id(id)
            .cursor(cursor)
            .overlay_at(0.0, (vis.h - et).max(0.0)),
        DockEdge::Bottom => block(vis.w.max(0.0), et)
            .fill(tint)
            .id(id)
            .cursor(cursor)
            .overlay_at(0.0, 0.0),
    };
    (strip, update)
}

/// Convenience wrapper around [`dock_resize_edge`] bound directly to an [`EditorDock`]:
/// returns an empty pass-through element when not docked, or renders the inner-border resize strip
/// and automatically forwards live/committed thickness updates to `dock.set_thickness_pt(...)`.
#[must_use]
pub fn dock_resize_handle(
    ui: &mut Ui,
    drag: &mut DockResizeDrag,
    dock: &EditorDock,
    accent: Color,
) -> El {
    let Some(edge) = dock.mode().dock_edge() else {
        drag.reset();
        return El::empty().size(0.0, 0.0).pass_through();
    };
    let (el, update) = dock_resize_edge(
        ui,
        drag,
        edge,
        dock.thickness_pt(),
        dock.thickness_bounds_pt(),
        accent,
    );
    if let Some((pt, commit)) = update {
        dock.set_thickness_pt(pt, commit);
    }
    el
}

#[cfg(test)]
mod tests {
    use super::*;
    use morf::host::Driver;
    use morf::{Button, Buttons, Input, Look, PointerInput, ResizePolicy, Size, Vec2};

    struct DockEdgeHarnessView {
        edge: DockEdge,
        thickness_pt: u32,
        bounds: (u32, u32),
        drag: DockResizeDrag,
        zoom_policy: ResizePolicy,
        base: Size,
        updates: Vec<(u32, bool)>,
    }

    impl View for DockEdgeHarnessView {
        fn build(&mut self, ui: &mut Ui) -> El {
            let (strip, upd) = dock_resize_edge(
                ui,
                &mut self.drag,
                self.edge,
                self.thickness_pt,
                self.bounds,
                Color::oklch(0.7, 0.14, 220.0),
            );
            if let Some((pt, commit)) = upd {
                self.thickness_pt = pt;
                self.updates.push((pt, commit));
            }
            col([strip]).full()
        }

        fn resize_policy(&self) -> Option<ResizePolicy> {
            Some(self.zoom_policy)
        }

        fn base_size(&self) -> Option<Size> {
            Some(self.base)
        }
    }

    fn pointer_frame<V: View>(
        drv: &mut Driver<V>,
        pos: Vec2,
        pressed: Option<Button>,
        down: bool,
        released: Option<Button>,
    ) {
        let buttons = Buttons::default().set(Button::Primary, down);
        drv.push_input(Input::from(PointerInput {
            pos: Some(pos),
            down: buttons,
            pressed,
            released,
            ..PointerInput::default()
        }));
        let _ = drv.advance(1.0 / 60.0);
    }

    #[test]
    fn dock_resize_edge_cumulative_left_top_and_subpixel_right_bottom_with_zoom() {
        // 1. Fixed-origin DockEdge::Top at 2.0x effective zoom (window 1600x400 vs base 800x200 Proportional):
        // Layout viewport is 800x200; inner bottom edge strip is at y in [194..200] layout -> [388..400] host-logical.
        let mut top_drv = Driver::new(
            DockEdgeHarnessView {
                edge: DockEdge::Top,
                thickness_pt: 200,
                bounds: (120, 600),
                drag: DockResizeDrag::new(),
                zoom_policy: ResizePolicy::Proportional,
                base: Size::new(800.0, 200.0),
                updates: Vec::new(),
            },
            Ui::new(Look::StudioDark),
            Size::new(1600.0, 400.0),
            1.0,
        );
        let _ = top_drv.advance(1.0 / 60.0);
        let top_rect = top_drv
            .ui()
            .rect(dock_resize_edge_id())
            .expect("top dock resize rect");
        // Click at center of strip in host-logical coordinates (zoom = 2.0 -> multiply layout rect by 2.0).
        let start_x = (top_rect.x + top_rect.w * 0.5) * 2.0;
        let start_y = (top_rect.y + top_rect.h * 0.5) * 2.0;
        pointer_frame(
            &mut top_drv,
            Vec2::new(start_x, start_y),
            Some(Button::Primary),
            true,
            None,
        );
        // Drag +45.0 host-logical points downward -> thickness must become 200 + 45 = 245 (commit = false).
        pointer_frame(
            &mut top_drv,
            Vec2::new(start_x, start_y + 45.0),
            None,
            true,
            None,
        );
        assert_eq!(top_drv.view().thickness_pt, 245);
        assert_eq!(top_drv.view().updates.last().copied(), Some((245, false)));
        // Release commits final thickness (245, true).
        pointer_frame(
            &mut top_drv,
            Vec2::new(start_x, start_y + 45.0),
            None,
            false,
            Some(Button::Primary),
        );
        assert_eq!(top_drv.view().updates.last().copied(), Some((245, true)));

        // 2. Fixed-origin DockEdge::Left at 1.0x zoom: dragging right (+60) grows, dragging past max clamps cleanly.
        let mut left_drv = Driver::new(
            DockEdgeHarnessView {
                edge: DockEdge::Left,
                thickness_pt: 180,
                bounds: (100, 300),
                drag: DockResizeDrag::new(),
                zoom_policy: ResizePolicy::Reflow,
                base: Size::new(180.0, 800.0),
                updates: Vec::new(),
            },
            Ui::new(Look::StudioDark),
            Size::new(180.0, 800.0),
            1.0,
        );
        let _ = left_drv.advance(1.0 / 60.0);
        let left_rect = left_drv
            .ui()
            .rect(dock_resize_edge_id())
            .expect("left dock resize rect");
        let lx = left_rect.x + left_rect.w * 0.5;
        let ly = left_rect.y + left_rect.h * 0.5;
        pointer_frame(
            &mut left_drv,
            Vec2::new(lx, ly),
            Some(Button::Primary),
            true,
            None,
        );
        pointer_frame(&mut left_drv, Vec2::new(lx + 60.0, ly), None, true, None);
        assert_eq!(left_drv.view().thickness_pt, 240);
        pointer_frame(&mut left_drv, Vec2::new(lx + 400.0, ly), None, true, None);
        assert_eq!(left_drv.view().thickness_pt, 300);
        pointer_frame(
            &mut left_drv,
            Vec2::new(lx + 400.0, ly),
            None,
            false,
            Some(Button::Primary),
        );
        assert_eq!(left_drv.view().updates.last().copied(), Some((300, true)));

        // 3. Shifting-origin DockEdge::Right: sub-pixel steps (-0.35, -0.35, -0.35 = -1.05 left -> +1 pt inward)
        // accumulate smoothly without oscillation or losing fractional remainder.
        let mut right_drv = Driver::new(
            DockEdgeHarnessView {
                edge: DockEdge::Right,
                thickness_pt: 200,
                bounds: (100, 500),
                drag: DockResizeDrag::new(),
                zoom_policy: ResizePolicy::Reflow,
                base: Size::new(200.0, 800.0),
                updates: Vec::new(),
            },
            Ui::new(Look::StudioDark),
            Size::new(200.0, 800.0),
            1.0,
        );
        let _ = right_drv.advance(1.0 / 60.0);
        let right_rect = right_drv
            .ui()
            .rect(dock_resize_edge_id())
            .expect("right dock resize rect");
        let mut rx = right_rect.x + right_rect.w * 0.5;
        let ry = right_rect.y + right_rect.h * 0.5;
        pointer_frame(
            &mut right_drv,
            Vec2::new(rx, ry),
            Some(Button::Primary),
            true,
            None,
        );
        // Step 1: -0.35 (< 0.5 threshold -> stays 200, remainder +0.35 kept)
        rx -= 0.35;
        pointer_frame(&mut right_drv, Vec2::new(rx, ry), None, true, None);
        assert_eq!(right_drv.view().thickness_pt, 200);
        // Step 2: -0.35 (accum = +0.70 >= 0.5 -> steps +1 to 201, remainder -0.30 kept)
        rx -= 0.35;
        pointer_frame(&mut right_drv, Vec2::new(rx, ry), None, true, None);
        assert_eq!(right_drv.view().thickness_pt, 201);
        // Step 3: -25.0 leftward -> grows by 25 to 226
        rx -= 25.0;
        pointer_frame(&mut right_drv, Vec2::new(rx, ry), None, true, None);
        assert_eq!(right_drv.view().thickness_pt, 226);
        pointer_frame(
            &mut right_drv,
            Vec2::new(rx, ry),
            None,
            false,
            Some(Button::Primary),
        );
        assert_eq!(right_drv.view().updates.last().copied(), Some((226, true)));

        // 4. Shifting-origin DockEdge::Bottom: dragging upward (-30.0 y) increases thickness by +30.
        let mut bottom_drv = Driver::new(
            DockEdgeHarnessView {
                edge: DockEdge::Bottom,
                thickness_pt: 220,
                bounds: (100, 500),
                drag: DockResizeDrag::new(),
                zoom_policy: ResizePolicy::Reflow,
                base: Size::new(1200.0, 220.0),
                updates: Vec::new(),
            },
            Ui::new(Look::StudioDark),
            Size::new(1200.0, 220.0),
            1.0,
        );
        let _ = bottom_drv.advance(1.0 / 60.0);
        let bottom_rect = bottom_drv
            .ui()
            .rect(dock_resize_edge_id())
            .expect("bottom dock resize rect");
        let bx = bottom_rect.x + bottom_rect.w * 0.5;
        let by = bottom_rect.y + bottom_rect.h * 0.5;
        pointer_frame(
            &mut bottom_drv,
            Vec2::new(bx, by),
            Some(Button::Primary),
            true,
            None,
        );
        pointer_frame(&mut bottom_drv, Vec2::new(bx, by - 30.0), None, true, None);
        assert_eq!(bottom_drv.view().thickness_pt, 250);
        pointer_frame(
            &mut bottom_drv,
            Vec2::new(bx, by - 30.0),
            None,
            false,
            Some(Button::Primary),
        );
        assert_eq!(bottom_drv.view().updates.last().copied(), Some((250, true)));
    }
}
