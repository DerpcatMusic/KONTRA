#![forbid(unsafe_code)]
//! moose glue for MORF 2 plugin editors: [`Params`] binds controls to moose params (name, range,
//! default and value text come from the param), and [`PluginEditor`] is the whole moose `Editor`.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::fmt::Debug;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU32, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex, mpsc};
use std::thread::{JoinHandle, ThreadId};
use std::time::{Duration, Instant};

use moose_core::editor::{Editor, PluginContext, RawWindowHandle, for_test_params};
use moose_core::local_params::LocalParams;
use moose_params::ParamInfo;
use morf::{Ui, host::View};
use morf_os::{
    Backdrop, DockOptions, MAX_PLUGIN_WINDOWS, NativeWindow, OpenedWindow, ParentWindow,
    PluginWindowEvent, UserIntent, WakeHandle, WindowCaps, WindowError, WindowId,
    WindowOpenOptions, WindowRefused, WindowRequest, clamp_size_to_bounds,
};

use moose_params::ParamIndex;

use crate::{GpuComputeHandle, MorfEditor, ParamEdit, TypedBridge};

/// A plugin's param enum: the moose-derived `<Params>ParamId` plus a dense [`ParamIndex`].
pub trait Param: ParamIndex + Into<u32> + Debug {
    /// The control id a param-bound widget uses: the variant name.
    fn id(self) -> String {
        format!("{self:?}")
    }
}
impl<P: ParamIndex + Into<u32> + Debug> Param for P {}

/// Where a [`Params`]' edits go.
enum Sink<P> {
    /// Host automation: gestures queue in the [`TypedBridge`] and reach the host's
    /// `PluginContext` (`None` in headless tests: edits stay in the bridge).
    Host {
        ctx: Option<PluginContext>,
        buf: Vec<ParamEdit<P>>,
    },
    /// Plugin state the host never sees (moose `LocalParams`, `Prefs`): each set writes the store,
    /// each finished gesture runs `commit`.
    Local {
        set: Box<dyn Fn(u32, f64) + Send>,
        commit: Box<dyn Fn() + Send>,
        open: bool,
    },
}

/// Param-bound control state. Reads the store's values and sends each UI change either to the
/// host as a complete `begin → set → end` gesture through the [`TypedBridge`] ([`Params::new`]),
/// or straight into a host-invisible store ([`Params::local`]). Kit bindings work on both.
pub struct Params<P: Param> {
    store: Arc<dyn moose_params::Params>,
    infos: Vec<ParamInfo>,
    bridge: TypedBridge<P>,
    sink: Sink<P>,
    /// Each param's interned [`Param::id`], made on first use.
    ids: Box<[std::sync::OnceLock<morf::Id>]>,
}

impl<P: Param> Debug for Params<P> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Params")
            .field("params", &self.infos.len())
            .field("local", &self.is_local())
            .finish()
    }
}

impl<P: Param> Params<P> {
    /// Host params: every gesture becomes host automation.
    #[must_use]
    pub fn new(
        store: Arc<dyn moose_params::Params>,
        bridge: TypedBridge<P>,
        ctx: Option<PluginContext>,
    ) -> Self {
        Self {
            infos: store.param_infos(),
            store,
            bridge,
            sink: Sink::Host {
                ctx,
                buf: Vec::new(),
            },
            ids: Self::no_ids(),
        }
    }

    /// Plugin-state params (a project's `LocalParams`, or `Prefs::store`): no host gestures; each
    /// change writes `store` (bumping its revision) and `commit` runs once per finished gesture,
    /// e.g. `host.mark_dirty()` or `prefs.save()`. [`Self::bridge`] is a private bridge that
    /// never carries edits.
    #[must_use]
    pub fn local<S: moose_params::Params + 'static>(
        store: &LocalParams<S>,
        commit: impl Fn() + Send + 'static,
    ) -> Self {
        let params: Arc<dyn moose_params::Params> = store.params().clone();
        let writer = store.clone();
        let sink = Sink::Local {
            set: Box::new(move |id, norm| writer.set_normalized(id, norm)),
            commit: Box::new(commit),
            open: false,
        };
        Self {
            infos: params.param_infos(),
            store: params,
            bridge: TypedBridge::new(0),
            sink,
            ids: Self::no_ids(),
        }
    }

    fn no_ids() -> Box<[std::sync::OnceLock<morf::Id>]> {
        (0..P::COUNT).map(|_| std::sync::OnceLock::new()).collect()
    }
    /// `p`'s control id ([`Param::id`]) as an interned [`morf::Id`]: formatted once per param, then a copy.
    #[must_use]
    pub fn id(&self, p: P) -> morf::Id {
        *self.ids[p.index()].get_or_init(|| morf::Id::from(p.id()))
    }
    /// Whether edits go to a local store rather than the host.
    #[must_use]
    pub const fn is_local(&self) -> bool {
        matches!(self.sink, Sink::Local { .. })
    }
    #[must_use]
    pub const fn bridge(&self) -> &TypedBridge<P> {
        &self.bridge
    }
    fn info(&self, p: P) -> Option<&ParamInfo> {
        let id = p.into();
        self.infos.iter().find(|i| i.id == id)
    }
    /// The host's normalized value.
    #[must_use]
    pub fn norm(&self, p: P) -> f64 {
        self.store.get_normalized(p.into()).unwrap_or(0.0)
    }
    /// A bool param's state.
    #[must_use]
    pub fn on(&self, p: P) -> bool {
        self.norm(p) >= 0.5
    }
    /// Discrete positions past the first; 0 for a continuous param.
    #[must_use]
    pub fn step_count(&self, p: P) -> usize {
        self.info(p)
            .and_then(|i| i.range.step_count())
            .map_or(0, |n| n.get() as usize)
    }
    #[must_use]
    pub fn name(&self, p: P) -> &'static str {
        self.info(p).map_or("", |i| i.name)
    }
    /// The default, normalized.
    #[must_use]
    pub fn default_norm(&self, p: P) -> f64 {
        self.info(p)
            .map_or(0.0, |i| i.range.normalize(i.default_plain))
    }
    /// The value as the param formats it, unit included.
    #[must_use]
    pub fn text(&self, p: P) -> String {
        let id = p.into();
        self.store
            .get_plain(id)
            .and_then(|v| self.store.format_value(id, v))
            .unwrap_or_default()
    }

    /// Forwards queued gesture edits to the host, if one is attached.
    pub fn flush(&mut self) {
        let Sink::Host {
            ctx: Some(ctx),
            buf,
        } = &mut self.sink
        else {
            return;
        };
        self.bridge.drain_edits(buf);
        for edit in buf.drain(..) {
            match edit {
                ParamEdit::Begin(p) => ctx.begin_edit(p),
                ParamEdit::Set(p, v) => ctx.set_param(p, f64::from(v)),
                ParamEdit::End(p) => ctx.end_edit(p),
            }
        }
    }

    /// Opens a gesture on `p` (a host `begin_edit`; nothing for local params).
    pub fn begin(&mut self, p: P) {
        match &mut self.sink {
            Sink::Local { open, .. } => *open = true,
            Sink::Host { .. } => {
                self.bridge.begin_edit(p);
                self.flush();
            }
        }
    }

    /// Moves `p` to `norm` inside an open gesture. For host params the bridge first takes the
    /// host's current value, so a move back to the last value sent still reaches the host after
    /// automation moved the param away (the bridge only sends values that differ from its slot).
    pub fn update(&mut self, p: P, norm: f64) {
        match &self.sink {
            Sink::Local { set, .. } => set(p.into(), norm.clamp(0.0, 1.0)),
            Sink::Host { .. } => {
                self.bridge.set_from_host(p, self.norm(p) as f32);
                self.bridge.set_param(p, norm as f32);
                self.flush();
            }
        }
    }

    fn commit_local(&mut self) -> bool {
        let Sink::Local { commit, open, .. } = &mut self.sink else {
            return false;
        };
        if std::mem::take(open) {
            commit();
        }
        true
    }

    /// Closes the gesture on `p` (a host `end_edit`; the commit for local params).
    pub fn end(&mut self, p: P) {
        if !self.commit_local() {
            self.bridge.end_edit(p);
            self.flush();
        }
    }

    /// One whole gesture: begin, set, end.
    pub fn set(&mut self, p: P, norm: f64) {
        self.begin(p);
        self.update(p, norm);
        self.end(p);
    }

    /// Closes every open gesture, e.g. from [`View::cancel`]: host gestures end on the bridge; an
    /// open local gesture commits what it wrote.
    pub fn cancel(&mut self) {
        if !self.commit_local() {
            self.bridge.cancel_active_edits();
            self.flush();
        }
    }
}

/// A host parent handle as the native window takes it; `None` for kinds MORF cannot embed in.
#[must_use]
pub fn parent_window(parent: RawWindowHandle) -> Option<ParentWindow> {
    Some(match parent {
        RawWindowHandle::X11(xid) => ParentWindow::X11(xid as u32), // XIDs are 29-bit.
        RawWindowHandle::Win32(hwnd) => ParentWindow::from_win32_hwnd(hwnd),
        RawWindowHandle::AppKit(view) => ParentWindow::from_ns_view(view),
        RawWindowHandle::WaylandSurface { display, surface } => {
            ParentWindow::from_wl_display_and_surface(display, surface)
        }
        _ => return None,
    })
}

fn pack_size(w: u32, h: u32) -> u64 {
    (u64::from(w) << 32) | u64::from(h)
}
fn unpack_size(v: u64) -> Option<(u32, u32)> {
    (v != 0).then_some(((v >> 32) as u32, (v & 0xFFFF_FFFF) as u32))
}
pub(crate) fn lock_unpoison<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}
fn phys_size(size: (u32, u32), scale: f64) -> (u32, u32) {
    (
        ((f64::from(size.0) * scale).round().max(1.0)) as u32,
        ((f64::from(size.1) * scale).round().max(1.0)) as u32,
    )
}

#[derive(Debug)]
struct DynamicBoundsState {
    base_min: AtomicU64,
    min_override: AtomicU64,
    user_scale_bits: AtomicU32,
    revision: AtomicU32,
}

/// Lock-free handle (`Clone + Default + Send + Sync + 'static`) keeping [`PluginEditor`]'s
/// [`Editor::min_size`] and runtime `user_scale_override` synchronized across audio/UI/host threads.
#[derive(Clone, Debug)]
pub struct EditorBoundsHandle(Arc<DynamicBoundsState>);

impl Default for EditorBoundsHandle {
    fn default() -> Self {
        Self::new()
    }
}

impl EditorBoundsHandle {
    /// Creates a handle with base minimum `(1, 1)` and no scale override.
    #[must_use]
    pub fn new() -> Self {
        Self::with_min_size((1, 1))
    }

    /// Creates a handle initialized with `min` logical points as its `1.0x` base minimum size.
    #[must_use]
    pub fn with_min_size(min: (u32, u32)) -> Self {
        let clamped = (min.0.max(1), min.1.max(1));
        Self(Arc::new(DynamicBoundsState {
            base_min: AtomicU64::new(pack_size(clamped.0, clamped.1)),
            min_override: AtomicU64::new(0),
            user_scale_bits: AtomicU32::new(0),
            revision: AtomicU32::new(1),
        }))
    }

    /// Updates the `1.0x` base minimum logical `(width, height)`.
    pub fn set_base_min_size(&self, min: (u32, u32)) {
        let clamped = (min.0.max(1), min.1.max(1));
        let packed = pack_size(clamped.0, clamped.1);
        if self.0.base_min.swap(packed, Ordering::AcqRel) != packed {
            self.0.revision.fetch_add(1, Ordering::AcqRel);
        }
    }

    /// Current `1.0x` base minimum logical `(width, height)`.
    #[must_use]
    pub fn base_min_size(&self) -> (u32, u32) {
        unpack_size(self.0.base_min.load(Ordering::Acquire)).unwrap_or((1, 1))
    }

    /// Sets or clears an explicit already-scaled minimum logical `(width, height)` override.
    pub fn set_min_size_override(&self, min: Option<(u32, u32)>) {
        let packed = min.map_or(0, |(w, h)| pack_size(w.max(1), h.max(1)));
        if self.0.min_override.swap(packed, Ordering::AcqRel) != packed {
            self.0.revision.fetch_add(1, Ordering::AcqRel);
        }
    }

    /// Current explicit minimum logical `(width, height)` override, if any.
    #[must_use]
    pub fn min_size_override(&self) -> Option<(u32, u32)> {
        unpack_size(self.0.min_override.load(Ordering::Acquire))
    }

    /// Sets or clears (`None` = Auto) the runtime UI scale factor (`[0.25, 4.0]`), atomically
    /// updating [`Self::effective_min_size`] for host `Editor::min_size()` queries.
    pub fn set_user_scale_override(&self, scale: Option<f32>) {
        let bits = scale
            .filter(|s| s.is_finite() && *s > 0.0)
            .map_or(0, |s| s.clamp(0.25, 4.0).to_bits());
        if self.0.user_scale_bits.swap(bits, Ordering::AcqRel) != bits {
            self.0.revision.fetch_add(1, Ordering::AcqRel);
        }
    }

    /// Current runtime UI scale override (`None` = Auto).
    #[must_use]
    pub fn user_scale_override(&self) -> Option<f32> {
        let bits = self.0.user_scale_bits.load(Ordering::Acquire);
        (bits != 0)
            .then(|| f32::from_bits(bits))
            .filter(|s| s.is_finite() && *s > 0.0)
    }

    /// Effective minimum logical `(width, height)` incorporating `min_size_override` or
    /// `ceil(base_min * user_scale_override)`.
    #[must_use]
    pub fn effective_min_size(&self) -> (u32, u32) {
        if let Some(ov) = self.min_size_override() {
            return ov;
        }
        let base = self.base_min_size();
        if let Some(s) = self.user_scale_override() {
            let sf = f64::from(s);
            (
                (f64::from(base.0) * sf).ceil().max(1.0) as u32,
                (f64::from(base.1) * sf).ceil().max(1.0) as u32,
            )
        } else {
            base
        }
    }

    pub(crate) fn revision(&self) -> u32 {
        self.0.revision.load(Ordering::Acquire)
    }
}

pub(crate) struct DynView {
    inner: Box<dyn View>,
    fallback_bounds: Option<morf::HostBounds>,
    suppress_host_bounds: bool,
    host_resize: Option<Box<dyn FnMut(u32, u32)>>,
}

impl DynView {
    fn plain(inner: Box<dyn View>) -> Self {
        Self {
            inner,
            fallback_bounds: None,
            suppress_host_bounds: false,
            host_resize: None,
        }
    }
}

impl View for DynView {
    fn build(&mut self, ui: &mut Ui) -> morf::El {
        self.inner.build(ui)
    }
    fn changed(&mut self) -> bool {
        self.inner.changed()
    }
    fn wants_frame(&self) -> bool {
        self.inner.wants_frame()
    }
    fn after_frame(&mut self, ui: &mut Ui) {
        self.inner.after_frame(ui);
    }
    fn cancel(&mut self, ui: &mut Ui) {
        self.inner.cancel(ui);
    }
    fn zoom(&self, window: morf::Size) -> f64 {
        self.inner.zoom(window)
    }
    fn host_bounds(&self) -> Option<morf::HostBounds> {
        if self.suppress_host_bounds {
            None
        } else {
            self.inner.host_bounds().or(self.fallback_bounds)
        }
    }
    fn resize_policy(&self) -> Option<morf::ResizePolicy> {
        self.inner
            .resize_policy()
            .or_else(|| self.host_bounds().map(|b| b.policy))
    }
    fn base_size(&self) -> Option<morf::Size> {
        self.inner.base_size().or_else(|| {
            self.host_bounds()
                .map(|b| morf::Size::new(b.default.0 as f32, b.default.1 as f32))
        })
    }
    fn user_scale_override(&self) -> Option<f32> {
        self.inner.user_scale_override()
    }
    fn request_resize(&mut self, w: u32, h: u32) -> bool {
        if self.inner.request_resize(w, h) {
            return true;
        }
        if let Some(cb) = self.host_resize.as_mut() {
            cb(w, h);
            return true;
        }
        false
    }
    fn rescaled(&mut self, scale: f64, logical: (u32, u32)) {
        self.inner.rescaled(scale, logical);
    }
    fn viewport_changed(&mut self, viewport: &morf::ViewportState) {
        self.inner.viewport_changed(viewport);
    }
    fn claims_key(&self, key: &morf::Key, mods: morf::Mods) -> bool {
        self.inner.claims_key(key, mods)
    }
    fn still(&self, ui: &Ui) -> bool {
        self.inner.still(ui)
    }
    fn hover_only_on_target_change(&self, ui: &Ui) -> bool {
        self.inner.hover_only_on_target_change(ui)
    }
    fn min_size(&self) -> morf::Size {
        self.inner.min_size()
    }
}

struct ChildWindow {
    id: WindowId,
    backdrop: Backdrop,
    editor: Box<MorfEditor<DynView>>,
    last_size: (u32, u32),
}

/// Editor-thread owner of plugin-spawned floating windows (plain `T`, never `Send`).
pub struct PluginWindowManager {
    caps: WindowCaps,
    next_id: u32,
    host_visible: bool,
    windows: Vec<ChildWindow>,
    events: Vec<PluginWindowEvent>,
}

impl Debug for PluginWindowManager {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PluginWindowManager")
            .field("caps", &self.caps)
            .field("count", &self.windows.len())
            .finish()
    }
}

impl PluginWindowManager {
    #[must_use]
    pub const fn new(caps: WindowCaps) -> Self {
        Self {
            caps,
            next_id: 1,
            host_visible: true,
            windows: Vec::new(),
            events: Vec::new(),
        }
    }
    fn find(&self, id: WindowId) -> Option<&ChildWindow> {
        self.windows.iter().find(|w| w.id == id)
    }
    fn find_mut(&mut self, id: WindowId) -> Option<&mut ChildWindow> {
        self.windows.iter_mut().find(|w| w.id == id)
    }
    #[must_use]
    pub const fn caps(&self) -> WindowCaps {
        self.caps
    }
    #[must_use]
    pub fn count(&self) -> usize {
        self.windows.len()
    }
    #[must_use]
    pub fn is_open(&self, id: WindowId) -> bool {
        self.find(id).is_some()
    }
    #[must_use]
    pub fn backdrop(&self, id: WindowId) -> Option<Backdrop> {
        self.find(id).map(|w| w.backdrop)
    }
    #[must_use]
    pub fn window(&self, id: WindowId) -> Option<&NativeWindow> {
        self.find(id).map(|w| w.editor.window())
    }
    #[must_use]
    pub fn window_mut(&mut self, id: WindowId) -> Option<&mut NativeWindow> {
        self.find_mut(id).map(|w| w.editor.window_mut())
    }

    /// Opens a plugin-owned top-level window hosting `view` on the editor thread.
    pub fn open_with_view<V: View + 'static>(
        &mut self,
        owner: &NativeWindow,
        request: WindowRequest,
        intent: UserIntent,
        view: V,
    ) -> Result<OpenedWindow, WindowRefused> {
        if !self.caps.windows {
            return Err(WindowRefused::Unsupported);
        }
        if self.windows.len() >= MAX_PLUGIN_WINDOWS {
            return Err(WindowRefused::Limit);
        }
        let (mut native, granted) = owner
            .open_top_level(&request, &intent)
            .map_err(|_| WindowRefused::Platform)?;
        if !self.host_visible {
            native.set_visible(false);
        }
        let (ns, os) = (native.scale_factor(), owner.scale_factor());
        let scale = if ns.is_finite()
            && ns > 0.0
            && ((ns - 1.0).abs() > f64::EPSILON || !os.is_finite() || os <= 0.0)
        {
            ns
        } else {
            os
        }
        .clamp(0.25, 8.0);
        let (pw, ph) = native.size();
        let lw = ((f64::from(pw) / scale).round().max(1.0)) as u32;
        let lh = ((f64::from(ph) / scale).round().max(1.0)) as u32;
        let mut editor = MorfEditor::from_window(
            native,
            lw,
            lh,
            scale,
            granted,
            DynView::plain(Box::new(view)),
        )
        .map_err(|_| WindowRefused::Platform)?;
        editor.set_declared_min_size(request.min_size);
        let raw = self.next_id;
        self.next_id = self.next_id.checked_add(1).unwrap_or(1);
        let id = WindowId::new(raw).ok_or(WindowRefused::Platform)?;
        self.windows.push(ChildWindow {
            id,
            backdrop: granted,
            editor: Box::new(editor),
            last_size: (lw, lh),
        });
        Ok(OpenedWindow {
            id,
            backdrop: granted,
        })
    }

    pub fn close(&mut self, id: WindowId) {
        self.windows.retain(|w| w.id != id);
    }
    pub fn close_all(&mut self) {
        self.windows.clear();
    }
    pub fn focus(&mut self, id: WindowId, intent: UserIntent) -> bool {
        self.window_mut(id).is_some_and(|w| w.focus(&intent))
    }
    pub fn set_title(&mut self, id: WindowId, title: &str) {
        if let Some(w) = self.window_mut(id) {
            w.set_title(title);
        }
    }
    /// Live-updates a child window's backdrop, returning the platform-granted level if `id` is open.
    pub fn set_backdrop(&mut self, id: WindowId, backdrop: Backdrop) -> Option<Backdrop> {
        let w = self.find_mut(id)?;
        let granted = w.editor.set_backdrop(backdrop);
        w.backdrop = granted;
        Some(granted)
    }

    /// Shows or hides all open plugin windows with the host editor without closing them.
    pub fn set_host_visibility(&mut self, visible: bool) {
        self.host_visible = visible;
        for w in &mut self.windows {
            w.editor.window_mut().set_visible(visible);
        }
    }

    pub fn collect_fds(&self, out: &mut Vec<i32>) {
        for w in &self.windows {
            if let Some(fd) = w.editor.window().event_fd() {
                out.push(fd);
            }
        }
    }

    /// Pumps and ticks all open plugin windows; removes closed windows and queues lifecycle events.
    /// Returns `(any_ticked, wants_active)` so hosts can re-tick the main editor when a child mutated
    /// shared state without spinning once both windows have settled.
    pub(crate) fn tick_all_detailed(&mut self, dt: f64) -> (bool, bool) {
        let mut any_ticked = false;
        let mut active = false;
        let mut closed = Vec::new();
        for w in &mut self.windows {
            match w.editor.tick(dt) {
                Ok(ticked) => {
                    any_ticked |= ticked;
                    if w.editor.close_requested() {
                        closed.push(w.id);
                        continue;
                    }
                }
                Err(_) => {
                    closed.push(w.id);
                    continue;
                }
            }
            let sz = w.editor.logical_size();
            if sz != w.last_size {
                w.last_size = sz;
                self.events
                    .push(PluginWindowEvent::Resized(w.id, sz.0, sz.1));
            }
            if w.editor.driver().ui().is_animating() || w.editor.driver().wants_frame() {
                active = true;
            }
        }
        for id in closed {
            self.close(id);
            self.events.push(PluginWindowEvent::Closed(id));
        }
        (any_ticked, active)
    }

    /// Pumps and ticks all open plugin windows; removes closed windows and queues lifecycle events.
    /// Returns `true` when any child window rendered this tick or wants another frame.
    pub fn tick_all(&mut self, dt: f64) -> bool {
        let (any_ticked, active) = self.tick_all_detailed(dt);
        any_ticked || active
    }

    pub fn drain_events(&mut self) -> Vec<PluginWindowEvent> {
        std::mem::take(&mut self.events)
    }
}

enum WindowOp {
    Open {
        req: WindowRequest,
        intent: UserIntent,
        view: Box<dyn View>,
        reply: Rc<RefCell<Option<Result<OpenedWindow, WindowRefused>>>>,
    },
    Close(WindowId),
    Focus(WindowId, UserIntent),
    SetTitle(WindowId, String),
    SetBackdrop(WindowId, Backdrop),
}

struct EditorWindowsInner {
    caps: WindowCaps,
    intent: Rc<RefCell<Option<UserIntent>>>,
    compute: GpuComputeHandle,
    pending_self_resize: Rc<Cell<Option<(u32, u32)>>>,
    open_ids: Vec<WindowId>,
    ops: Vec<WindowOp>,
    events: Vec<PluginWindowEvent>,
}

/// Editor-thread handle (`!Send`) handed to a [`View`] built with [`PluginEditor::new_with_windows`]
/// or [`PluginEditor::from_bounds_with_windows`].
#[derive(Clone)]
pub struct EditorWindows {
    inner: Rc<RefCell<EditorWindowsInner>>,
    dock: Option<crate::dock::EditorDock>,
}

impl Debug for EditorWindows {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let s = self.inner.borrow();
        f.debug_struct("EditorWindows")
            .field("caps", &s.caps)
            .field("open", &s.open_ids.len())
            .field("has_dock", &self.dock.is_some())
            .finish()
    }
}

impl EditorWindows {
    #[cfg(test)]
    fn new(caps: WindowCaps) -> Self {
        Self::new_with_dock(caps, None)
    }
    pub(crate) fn new_with_dock(caps: WindowCaps, dock: Option<crate::dock::EditorDock>) -> Self {
        Self {
            inner: Rc::new(RefCell::new(EditorWindowsInner {
                caps,
                intent: Rc::new(RefCell::new(None)),
                compute: GpuComputeHandle::new_unavailable(),
                pending_self_resize: Rc::new(Cell::new(None)),
                open_ids: Vec::new(),
                ops: Vec::new(),
                events: Vec::new(),
            })),
            dock,
        }
    }
    /// Opt-in desktop docking controller when [`PluginEditor::with_docking`] is configured.
    #[inline]
    #[must_use]
    pub const fn dock(&self) -> Option<&crate::dock::EditorDock> {
        self.dock.as_ref()
    }
    #[must_use]
    pub fn caps(&self) -> WindowCaps {
        self.inner.borrow().caps
    }
    /// Editor-thread zero-readback GPU compute handle bound to the host [`MorfEditor`]'s [`GpuPresenter`].
    #[must_use]
    pub fn compute(&self) -> GpuComputeHandle {
        self.inner.borrow().compute.clone()
    }
    /// Consumes the single-use [`UserIntent`] from the triggering input event, if any.
    pub fn take_intent(&self) -> Option<UserIntent> {
        self.inner.borrow().intent.borrow_mut().take()
    }
    #[must_use]
    pub fn is_open(&self, id: WindowId) -> bool {
        self.inner.borrow().open_ids.contains(&id)
    }
    pub fn drain_events(&self) -> Vec<PluginWindowEvent> {
        std::mem::take(&mut self.inner.borrow_mut().events)
    }
    pub fn queue_open<V: View + 'static>(
        &self,
        req: WindowRequest,
        intent: UserIntent,
        view: V,
    ) -> Rc<RefCell<Option<Result<OpenedWindow, WindowRefused>>>> {
        let reply = Rc::new(RefCell::new(None));
        self.inner.borrow_mut().ops.push(WindowOp::Open {
            req,
            intent,
            view: Box::new(view),
            reply: Rc::clone(&reply),
        });
        reply
    }
    pub fn close(&self, id: WindowId) {
        self.inner.borrow_mut().ops.push(WindowOp::Close(id));
    }
    pub fn focus(&self, id: WindowId, intent: UserIntent) {
        self.inner
            .borrow_mut()
            .ops
            .push(WindowOp::Focus(id, intent));
    }
    pub fn set_title(&self, id: WindowId, title: impl Into<String>) {
        self.inner
            .borrow_mut()
            .ops
            .push(WindowOp::SetTitle(id, title.into()));
    }
    pub fn set_backdrop(&self, id: WindowId, backdrop: Backdrop) {
        self.inner
            .borrow_mut()
            .ops
            .push(WindowOp::SetBackdrop(id, backdrop));
    }
    fn intent_cell(&self) -> Rc<RefCell<Option<UserIntent>>> {
        Rc::clone(&self.inner.borrow().intent)
    }
    fn self_resize_cell(&self) -> Rc<Cell<Option<(u32, u32)>>> {
        Rc::clone(&self.inner.borrow().pending_self_resize)
    }
    fn take_pending_self_resize(&self) -> Option<(u32, u32)> {
        self.inner.borrow().pending_self_resize.take()
    }
    fn flush_ops(&self, mgr: &mut PluginWindowManager, owner: &NativeWindow) -> bool {
        let ops = std::mem::take(&mut self.inner.borrow_mut().ops);
        let had_ops = !ops.is_empty();
        for op in ops {
            match op {
                WindowOp::Open {
                    req,
                    intent,
                    view,
                    reply,
                } => {
                    *reply.borrow_mut() =
                        Some(mgr.open_with_view(owner, req, intent, DynView::plain(view)));
                }
                WindowOp::Close(id) => mgr.close(id),
                WindowOp::Focus(id, intent) => {
                    let _ = mgr.focus(id, intent);
                }
                WindowOp::SetTitle(id, title) => mgr.set_title(id, &title),
                WindowOp::SetBackdrop(id, backdrop) => {
                    let _ = mgr.set_backdrop(id, backdrop);
                }
            }
        }
        self.sync_events(mgr) || had_ops
    }
    fn sync_events(&self, mgr: &mut PluginWindowManager) -> bool {
        let drained = mgr.drain_events();
        let had_events = !drained.is_empty();
        let mut inner = self.inner.borrow_mut();
        inner.open_ids.clear();
        inner.open_ids.extend(mgr.windows.iter().map(|w| w.id));
        inner.events.extend(drained);
        had_events
    }
}

fn backdrop_to_u8(b: Backdrop) -> u8 {
    match b {
        Backdrop::Opaque => 0,
        Backdrop::Translucent => 1,
        Backdrop::Frosted => 2,
    }
}
fn backdrop_from_u8(v: u8) -> Backdrop {
    match v {
        1 => Backdrop::Translucent,
        2 => Backdrop::Frosted,
        _ => Backdrop::Opaque,
    }
}

#[derive(Default)]
struct ColdCommands {
    title: Option<String>,
    transient: Option<String>,
    activation_token: Option<String>,
    dock_thickness: Option<u32>,
    backdrop: Option<Backdrop>,
    request_close: bool,
}

#[derive(Default)]
pub(crate) struct EditorMailbox {
    stop: AtomicBool,
    pending_size: AtomicU64,
    pending_scale: AtomicU64,
    live_size: AtomicU64,
    live_scale: AtomicU64,
    live_min_size: AtomicU64,
    live_min_rev: AtomicU32,
    applied_bounds_rev: AtomicU32,
    bounds_handle: Option<EditorBoundsHandle>,
    host_visible: AtomicBool,
    visibility_dirty: AtomicBool,
    dock_reserved: AtomicBool,
    granted_backdrop: AtomicU8,
    plugin_window_count: AtomicUsize,
    cold: Mutex<ColdCommands>,
}

impl EditorMailbox {
    #[cfg(any(test, target_os = "macos"))]
    pub(crate) fn new(size: (u32, u32)) -> Self {
        Self::new_with_bounds(size, None)
    }

    fn new_with_bounds(size: (u32, u32), bounds_handle: Option<EditorBoundsHandle>) -> Self {
        let init_rev = bounds_handle
            .as_ref()
            .map_or(0, EditorBoundsHandle::revision);
        Self {
            live_size: AtomicU64::new(pack_size(size.0, size.1)),
            live_min_rev: AtomicU32::new(init_rev),
            applied_bounds_rev: AtomicU32::new(init_rev),
            bounds_handle,
            host_visible: AtomicBool::new(true),
            ..Self::default()
        }
    }

    fn publish_live<V: View>(&self, ed: &MorfEditor<V>, win_count: usize) {
        let (w, h) = ed.logical_size();
        self.live_size.store(pack_size(w, h), Ordering::Release);
        self.live_scale
            .store(ed.window_scale().map_or(0, f64::to_bits), Ordering::Release);
        if ed.window().dock_edge().is_none() {
            let (mw, mh) = ed.bounded_min_size();
            self.live_min_size
                .store(pack_size(mw, mh), Ordering::Release);
            if let Some(bh) = &self.bounds_handle {
                self.live_min_rev.store(bh.revision(), Ordering::Release);
            }
        }
        self.granted_backdrop
            .store(backdrop_to_u8(ed.backdrop()), Ordering::Release);
        self.plugin_window_count.store(win_count, Ordering::Release);
    }

    fn apply_to<V: View>(&self, ed: &mut MorfEditor<V>, mgr: &mut PluginWindowManager) {
        if let Some(bh) = &self.bounds_handle {
            let rev = bh.revision();
            if self.applied_bounds_rev.swap(rev, Ordering::AcqRel) != rev {
                if ed.window().dock_edge().is_none() {
                    ed.set_declared_min_size(bh.effective_min_size());
                }
                ed.set_user_scale_override(bh.user_scale_override());
            }
        }
        let raw_size = self.pending_size.swap(0, Ordering::AcqRel);
        let raw_scale = self.pending_scale.swap(0, Ordering::AcqRel);
        let new_scale = (raw_scale != 0)
            .then(|| f64::from_bits(raw_scale))
            .filter(|s| s.is_finite() && *s > 0.0);
        match (unpack_size(raw_size), new_scale) {
            (Some((w, h)), Some(s)) => {
                ed.set_host_scale_override(Some(s));
                ed.resize(w, h, s);
            }
            (Some((w, h)), None) => ed.resize(w, h, ed.scale()),
            (None, Some(s)) => {
                ed.set_host_scale_override(Some(s));
            }
            (None, None) => {}
        }
        if self.visibility_dirty.swap(false, Ordering::AcqRel) {
            mgr.set_host_visibility(self.host_visible.load(Ordering::Acquire));
        }
        let cold = {
            let mut g = lock_unpoison(&self.cold);
            (
                g.title.take(),
                g.transient.take(),
                g.activation_token.take(),
                g.dock_thickness.take(),
                g.backdrop.take(),
                std::mem::take(&mut g.request_close),
            )
        };
        if let Some(title) = cold.0 {
            ed.window_mut().set_title(&title);
        }
        if let Some(handle) = cold.1 {
            let _ = ed.window_mut().set_wayland_transient(&handle);
        }
        if let Some(token) = cold.2 {
            let _ = ed.window_mut().set_wayland_activation_token(&token);
        }
        if let Some(thickness) = cold.3 {
            ed.window_mut().set_dock_thickness(thickness);
        }
        if let Some(backdrop) = cold.4 {
            self.granted_backdrop
                .store(backdrop_to_u8(ed.set_backdrop(backdrop)), Ordering::Release);
        }
        if cold.5 {
            let _ = ed.handle_event(morf_os::NativeEvent::CloseRequested);
        }
    }
}

pub(crate) fn step_windows<V: View>(
    ed: &mut MorfEditor<V>,
    mgr: &mut PluginWindowManager,
    win_handle: &EditorWindows,
    mailbox: &EditorMailbox,
    dt: f64,
    fds: Option<&mut Vec<i32>>,
) -> bool {
    let mut self_resized = false;
    if let Some((rw, rh)) = win_handle.take_pending_self_resize() {
        ed.resize(rw, rh, ed.scale());
        self_resized = true;
    }
    let opened_before = mgr.count();
    let _ = win_handle.flush_ops(mgr, ed.window());
    let (child_ticked, mut active) = mgr.tick_all_detailed(dt);
    active |= self_resized;
    let had_events = win_handle.sync_events(mgr);
    if self_resized || child_ticked || had_events || mgr.count() != opened_before {
        if let Ok(main_ticked) = ed.tick(0.0)
            && main_ticked
        {
            let _ = ed.take_user_intent();
            if win_handle.flush_ops(mgr, ed.window()) {
                let (child_ticked_after, child_active_after) = mgr.tick_all_detailed(0.0);
                let had_events_after = win_handle.sync_events(mgr);
                active |= child_ticked_after || child_active_after || had_events_after;
            }
        }
        if ed.resize_owed() {
            active = true;
        }
    }
    if let Some(fds) = fds {
        mgr.collect_fds(fds);
    }
    mailbox.publish_live(ed, mgr.count());
    active
}

pub(crate) type BuiltEditorState = (
    Box<MorfEditor<DynView>>,
    PluginWindowManager,
    EditorWindows,
    (u32, u32),
);

#[expect(
    clippy::too_many_arguments,
    reason = "internal helper plumbing editor open options, HostBounds, and docking state into MorfEditor"
)]
pub(crate) fn build_editor_state_full(
    win: NativeWindow,
    size: (u32, u32),
    min: (u32, u32),
    max: Option<(u32, u32)>,
    scale: f64,
    host_scale_override: Option<f64>,
    resize_policy: Option<morf::ResizePolicy>,
    host_bounds: Option<morf::HostBounds>,
    bounds_handle: Option<&EditorBoundsHandle>,
    dock: Option<crate::dock::EditorDock>,
    is_top_level: bool,
    embedded_dock_stub: bool,
    context: PluginContext,
    build: &BuildView,
) -> Result<BuiltEditorState, WindowError> {
    let is_docked = win.dock_edge().is_some();
    let caps = win.window_caps();
    let eff_scale = host_scale_override.unwrap_or(scale);
    let eff_min = bounds_handle.map_or(min, |bh| {
        let dyn_min = bh.effective_min_size();
        (min.0.max(dyn_min.0), min.1.max(dyn_min.1))
    });
    let eff_max = max.map(|(mw, mh)| (mw.max(eff_min.0), mh.max(eff_min.1)));
    let wa = win
        .work_area_for_scale(eff_scale)
        .map(|(_, _, w, h)| (w, h));
    let init_size = if is_docked {
        size
    } else {
        clamp_size_to_bounds(size, eff_min, eff_max, wa)
    };
    let win_handle = EditorWindows::new_with_dock(caps, dock.clone());
    let granted = win.granted_backdrop();
    let wh_for_build = win_handle.clone();
    let host_for_xkb = context.clone();
    let host_for_scale = context.clone();
    let host_for_resize = context.clone();
    let self_resize_cell = win_handle.self_resize_cell();
    let user_scale = bounds_handle.and_then(EditorBoundsHandle::user_scale_override);
    let mut ed = Box::new(MorfEditor::from_window_with_compute_and_host_scale(
        win,
        init_size.0,
        init_size.1,
        eff_scale,
        host_scale_override,
        granted,
        win_handle.compute(),
        move |_| {
            let built = build(context, wh_for_build);
            let wrapped = match (embedded_dock_stub, dock) {
                (true, Some(d)) => crate::dock::wrap_embedded_view(built, d),
                _ => built,
            };
            let host_resize: Option<Box<dyn FnMut(u32, u32)>> = if is_docked {
                None
            } else if is_top_level {
                Some(Box::new(move |w, h| {
                    self_resize_cell.set(Some((w, h)));
                }))
            } else {
                Some(Box::new(move |w, h| {
                    let _ = host_for_resize.request_resize(w, h);
                }))
            };
            DynView {
                inner: wrapped,
                fallback_bounds: host_bounds,
                suppress_host_bounds: is_docked,
                host_resize,
            }
        },
    )?);
    if let Some(policy) = resize_policy.or_else(|| (!is_docked).then_some(host_bounds?.policy)) {
        ed.set_resize_policy(policy);
    }
    if let Some(us) = user_scale {
        ed.set_user_scale_override(Some(us));
    }
    ed.set_intent_cell(win_handle.intent_cell());
    ed.on_passed_xkb_key(move |[keycode, keysym, mods], pressed| {
        let _ = host_for_xkb.forward_xkb_key(keycode, keysym, mods, pressed);
    });
    if !is_top_level && !is_docked {
        ed.on_unsolicited_scale_changed(move |new_scale, (lw, lh)| {
            host_for_scale.window_rescaled(new_scale);
            let _ = host_for_scale.request_resize(lw, lh);
        });
    }
    ed.set_declared_min_size(if is_docked { (1, 1) } else { eff_min });
    ed.set_max_size(if is_docked { None } else { eff_max });
    Ok((ed, PluginWindowManager::new(caps), win_handle, init_size))
}

struct EmbeddedEditor {
    ed: Box<MorfEditor<DynView>>,
    mgr: PluginWindowManager,
    win_handle: EditorWindows,
    last: Instant,
    on_native_close: Option<Arc<dyn Fn() + Send + Sync>>,
}

impl EmbeddedEditor {
    fn pump(&mut self, mailbox: &EditorMailbox) {
        mailbox.apply_to(&mut self.ed, &mut self.mgr);
        let now = Instant::now();
        let dt = now.duration_since(self.last).as_secs_f64();
        self.last = now;
        let ticked = self.ed.tick(dt).unwrap_or(false);
        let _ = step_windows(
            &mut self.ed,
            &mut self.mgr,
            &self.win_handle,
            mailbox,
            dt,
            None,
        );
        if ticked {
            let _ = self.ed.take_user_intent();
        }
        if self.ed.close_requested()
            && let Some(cb) = self.on_native_close.take()
        {
            cb();
        }
    }
    fn final_size(&self) -> (u32, u32) {
        self.ed.clamp_logical_size(self.ed.logical_size())
    }
    fn close_all(&mut self, mailbox: &EditorMailbox) {
        self.mgr.close_all();
        mailbox.plugin_window_count.store(0, Ordering::Release);
    }
}

#[derive(Default)]
struct OwnerTable {
    windows: HashMap<u64, EmbeddedEditor>,
    retired: Arc<Mutex<Vec<u64>>>,
}
impl OwnerTable {
    fn take_retired(&mut self) -> Vec<EmbeddedEditor> {
        let keys = {
            let mut r = lock_unpoison(&self.retired);
            if r.is_empty() {
                return Vec::new();
            }
            std::mem::take(&mut *r)
        };
        keys.into_iter()
            .filter_map(|k| self.windows.remove(&k))
            .collect()
    }
}

thread_local! { static EMBEDDED_TABLE: RefCell<OwnerTable> = RefCell::default(); }
static NEXT_EMBEDDED_KEY: AtomicU64 = AtomicU64::new(1);

fn edit_table<R>(f: impl FnOnce(&mut OwnerTable) -> R) -> Option<R> {
    let (out, stale) = EMBEDDED_TABLE
        .try_with(|t| {
            let mut t = t.borrow_mut();
            let out = f(&mut t);
            (out, t.take_retired())
        })
        .ok()?;
    drop(stale);
    Some(out)
}

struct EmbeddedSlot {
    key: u64,
    /// The host polls it via `Editor::event_fd`, which exists on unix only.
    #[cfg_attr(not(unix), allow(dead_code))]
    fd: Option<i32>,
    owner: ThreadId,
    retired: Arc<Mutex<Vec<u64>>>,
    mailbox: Arc<EditorMailbox>,
}

impl EmbeddedSlot {
    fn adopt(host: EmbeddedEditor, mailbox: Arc<EditorMailbox>) -> Self {
        let (key, fd, owner) = (
            NEXT_EMBEDDED_KEY.fetch_add(1, Ordering::Relaxed),
            host.ed.window().event_fd(),
            std::thread::current().id(),
        );
        let retired = edit_table(|t| {
            t.windows.insert(key, host);
            Arc::clone(&t.retired)
        })
        .unwrap_or_default();
        Self {
            key,
            fd,
            owner,
            retired,
            mailbox,
        }
    }
    fn with<R>(&self, f: impl FnOnce(&mut EmbeddedEditor) -> R) -> Option<R> {
        let mut host = edit_table(|t| t.windows.remove(&self.key))??;
        let out = f(&mut host);
        let _ = edit_table(|t| {
            t.windows.insert(self.key, host);
        });
        Some(out)
    }
}

impl Drop for EmbeddedSlot {
    fn drop(&mut self) {
        if std::thread::current().id() == self.owner {
            if let Some(Some(mut h)) = edit_table(|t| t.windows.remove(&self.key)) {
                h.close_all(&self.mailbox);
            }
        } else {
            lock_unpoison(&self.retired).push(self.key);
        }
    }
}

struct OpenOpts {
    title: String,
    size: (u32, u32),
    min: (u32, u32),
    max: Option<(u32, u32)>,
    scale: f64,
    host_scale_override: Option<f64>,
    resize_policy: Option<morf::ResizePolicy>,
    host_bounds: Option<morf::HostBounds>,
    bounds_handle: EditorBoundsHandle,
    dock_ctrl: Option<crate::dock::EditorDock>,
    is_top_level: bool,
    embedded_dock_stub: bool,
    dock: Option<DockOptions>,
    backdrop: Backdrop,
    headless_work_area: Option<(i32, i32, u32, u32)>,
    headless_caps: Option<WindowCaps>,
    on_native_close: Option<Arc<dyn Fn() + Send + Sync>>,
}

pub(crate) type BuildView = dyn Fn(PluginContext, EditorWindows) -> Box<dyn View> + Send + Sync;
type WakeHook = dyn Fn(Option<WakeHandle>) + Send + Sync;
type CloseSizeHook = dyn Fn((u32, u32)) + Send + Sync;

#[derive(Clone)]
pub(crate) struct DetachedSpec {
    pub(crate) title: &'static str,
    pub(crate) size: (u32, u32),
    pub(crate) min: (u32, u32),
    pub(crate) max: Option<(u32, u32)>,
    pub(crate) aspect_ratio: Option<(u32, u32)>,
    pub(crate) resize_policy: Option<morf::ResizePolicy>,
    pub(crate) host_bounds: Option<morf::HostBounds>,
    pub(crate) bounds_handle: EditorBoundsHandle,
    pub(crate) backdrop: Backdrop,
    pub(crate) build: Arc<BuildView>,
}

/// Bounded stack size (8 MiB) for background editor threads (Linux X11 / floating Wayland / headless).
const EDITOR_THREAD_STACK_SIZE: usize = 8 * 1024 * 1024;
/// Bounded wait for background editor thread startup so a stuck open never wedges the host UI thread.
const EDITOR_THREAD_STARTUP_TIMEOUT: Duration = Duration::from_secs(5);
/// Bounded wait for background editor thread teardown so close never deadlocks the host UI thread.
const EDITOR_THREAD_SHUTDOWN_TIMEOUT: Duration = Duration::from_secs(2);

struct ThreadExitSignal(Arc<(Mutex<bool>, Condvar)>);

impl Drop for ThreadExitSignal {
    fn drop(&mut self) {
        *lock_unpoison(&self.0.0) = true;
        self.0.1.notify_all();
    }
}

fn wait_thread_done(done: &(Mutex<bool>, Condvar), timeout: Duration) -> bool {
    let deadline = Instant::now() + timeout;
    let mut finished = lock_unpoison(&done.0);
    while !*finished {
        let Some(rem) = deadline.checked_duration_since(Instant::now()) else {
            return false;
        };
        if rem.is_zero() {
            return false;
        }
        let (guard, res) = done
            .1
            .wait_timeout(finished, rem)
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        finished = guard;
        if res.timed_out() {
            return *finished;
        }
    }
    true
}

/// Maps a host [`RawWindowHandle`] to host-thread [`ParentWindow`] embedding when the target OS
/// requires host-thread UI ownership (macOS AppKit main thread, Win32 embedded child HWND to avoid
/// cross-thread `WS_CHILD` AB-BA deadlocks, and Wayland shared/nested surfaces).
fn embedded_parent(parent: RawWindowHandle) -> Option<ParentWindow> {
    match parent {
        RawWindowHandle::WaylandSurface { display, surface } => {
            Some(ParentWindow::from_wl_display_and_surface(display, surface))
        }
        RawWindowHandle::WaylandNested { socket, token } => {
            Some(ParentWindow::from_wayland_nested(socket, token))
        }
        RawWindowHandle::AppKit(view) => Some(ParentWindow::from_ns_view(view)),
        RawWindowHandle::Win32(hwnd) if !hwnd.is_null() => {
            Some(ParentWindow::from_win32_hwnd(hwnd))
        }
        _ => None,
    }
}

enum ActiveEditor {
    Threaded {
        mailbox: Arc<EditorMailbox>,
        wake: WakeHandle,
        thread: JoinHandle<()>,
        done: Arc<(Mutex<bool>, Condvar)>,
    },
    Embedded(EmbeddedSlot),
}

impl ActiveEditor {
    fn mailbox(&self) -> &EditorMailbox {
        match self {
            Self::Threaded { mailbox, .. } => mailbox,
            Self::Embedded(slot) => &slot.mailbox,
        }
    }
}

/// A complete resizable moose [`Editor`]: host-thread driven (`Embedded`) on macOS AppKit,
/// embedded Win32 child HWNDs, and embedded Wayland, and threaded (8 MiB stack, 0 Hz sleep) on
/// Linux X11, floating Wayland, and headless tests.
pub struct PluginEditor {
    title: &'static str,
    base_size: (u32, u32),
    size: (u32, u32),
    min: (u32, u32),
    max: Option<(u32, u32)>,
    aspect_ratio: Option<(u32, u32)>,
    scale: f64,
    host_scale_override: Option<f64>,
    resize_policy: Option<morf::ResizePolicy>,
    host_bounds: Option<morf::HostBounds>,
    bounds_handle: EditorBoundsHandle,
    docking: Option<crate::dock::DockAttachment>,
    detached_dock_ctrl: Option<crate::dock::EditorDock>,
    build: Arc<BuildView>,
    on_wake: Option<Arc<WakeHook>>,
    on_close_size: Option<Arc<CloseSizeHook>>,
    backdrop: Backdrop,
    last_transient: Option<String>,
    last_activation_token: Option<String>,
    active: Option<ActiveEditor>,
}

impl Debug for PluginEditor {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PluginEditor")
            .field("title", &self.title)
            .field("size", &self.size)
            .field("can_resize", &self.can_resize())
            .field("open", &self.is_open())
            .finish()
    }
}

impl PluginEditor {
    /// `view` builds the editor's view on the editor thread from the host context.
    pub fn new<V: View + 'static>(
        title: &'static str,
        size: (u32, u32),
        min: (u32, u32),
        view: impl Fn(PluginContext) -> V + Send + Sync + 'static,
    ) -> Self {
        Self::new_with_windows(title, size, min, move |ctx, _| view(ctx))
    }

    /// Like [`Self::new`], also passing an editor-thread [`EditorWindows`] handle so the view can open
    /// plugin-owned floating windows or control docking from user input events.
    pub fn new_with_windows<V: View + 'static>(
        title: &'static str,
        size: (u32, u32),
        min: (u32, u32),
        view: impl Fn(PluginContext, EditorWindows) -> V + Send + Sync + 'static,
    ) -> Self {
        let min = (min.0.max(1), min.1.max(1));
        let size = (size.0.max(min.0), size.1.max(min.1));
        let build = move |ctx: PluginContext, wins: EditorWindows| -> Box<dyn View> {
            Box::new(view(ctx, wins))
        };
        Self {
            title,
            base_size: size,
            size,
            min,
            max: None,
            aspect_ratio: None,
            scale: 1.0,
            host_scale_override: None,
            resize_policy: None,
            host_bounds: None,
            bounds_handle: EditorBoundsHandle::with_min_size(min),
            docking: None,
            detached_dock_ctrl: None,
            build: Arc::new(build),
            on_wake: None,
            on_close_size: None,
            backdrop: Backdrop::Opaque,
            last_transient: None,
            last_activation_token: None,
            active: None,
        }
    }

    /// Constructs a [`PluginEditor`] directly from a declarative [`morf::HostBounds`] contract
    /// (wiring `min`, `default`, `max`, `policy`, auto-derived `Proportional` aspect ratio,
    /// `can_resize()`, and the built-in MORF window resize grip).
    pub fn from_bounds<V: View + 'static>(
        title: &'static str,
        bounds: morf::HostBounds,
        view: impl Fn(PluginContext) -> V + Send + Sync + 'static,
    ) -> Self {
        Self::from_bounds_with_windows(title, bounds, move |ctx, _| view(ctx))
    }

    /// Like [`Self::from_bounds`], also passing an editor-thread [`EditorWindows`] handle.
    pub fn from_bounds_with_windows<V: View + 'static>(
        title: &'static str,
        bounds: morf::HostBounds,
        view: impl Fn(PluginContext, EditorWindows) -> V + Send + Sync + 'static,
    ) -> Self {
        Self::new_with_windows(title, bounds.default, bounds.min, view).with_bounds(bounds)
    }

    /// Applies a declarative [`morf::HostBounds`] contract (`min`, `default`, `max`, `policy`,
    /// `effective_aspect_ratio()`, and built-in resize grip) to this [`PluginEditor`].
    #[must_use]
    pub fn with_bounds(mut self, bounds: morf::HostBounds) -> Self {
        let min = (bounds.min.0.max(1), bounds.min.1.max(1));
        let max = bounds
            .max
            .filter(|(w, h)| *w > 0 && *h > 0)
            .map(|(w, h)| (w.max(min.0), h.max(min.1)));
        let default_clamped = bounds.clamp_size(bounds.default.0 as f32, bounds.default.1 as f32);
        self.min = min;
        self.base_size = (bounds.default.0.max(1), bounds.default.1.max(1));
        self.size = default_clamped;
        self.max = max;
        self.aspect_ratio = bounds.aspect_ratio.filter(|(w, h)| *w > 0 && *h > 0);
        self.resize_policy = Some(bounds.policy);
        self.host_bounds = Some(bounds);
        self.bounds_handle.set_base_min_size(min);
        self
    }

    /// Returns the configured [`morf::HostBounds`], if any.
    #[inline]
    #[must_use]
    pub const fn bounds(&self) -> Option<morf::HostBounds> {
        self.host_bounds
    }

    /// Binds a shared lock-free [`EditorBoundsHandle`] so runtime UI scale or dynamic `min_size`
    /// updates stay synchronized with [`Editor::min_size`] even across editor re-creations.
    #[must_use]
    pub fn with_bounds_handle(mut self, handle: EditorBoundsHandle) -> Self {
        handle.set_base_min_size(self.min);
        self.bounds_handle = handle;
        self
    }

    /// Returns a clone of this editor's lock-free [`EditorBoundsHandle`].
    #[must_use]
    pub fn bounds_handle(&self) -> EditorBoundsHandle {
        self.bounds_handle.clone()
    }

    /// Live-updates the runtime UI scale override (`None` = Auto), keeping [`Editor::min_size`]
    /// and any open [`MorfEditor`] synchronized lock-free.
    pub fn set_user_scale_override(&mut self, scale: Option<f32>) {
        self.bounds_handle.set_user_scale_override(scale);
        self.notify_mailbox(|_| {});
    }

    /// Current runtime UI scale override (`None` = Auto).
    #[must_use]
    pub fn user_scale_override(&self) -> Option<f32> {
        self.bounds_handle.user_scale_override()
    }

    /// Live-updates the `1.0x` base minimum logical `(width, height)`.
    pub fn set_min_size(&mut self, min: (u32, u32)) {
        let clamped = (min.0.max(1), min.1.max(1));
        self.min = clamped;
        if let Some(b) = &mut self.host_bounds {
            b.min = clamped;
        }
        self.bounds_handle.set_base_min_size(clamped);
        self.notify_mailbox(|_| {});
    }

    /// Opts into universal desktop edge-docking & floating window detachment backed by a
    /// plugin-instance-lifetime [`crate::dock::DockSlot`].
    #[must_use]
    pub fn with_docking(mut self, config: crate::dock::DockConfig) -> Self {
        let spec = self.detached_spec();
        config.shared.configure(&config, spec);
        self.docking = Some(crate::dock::DockAttachment {
            shared: config.shared,
        });
        self
    }

    pub(crate) fn from_detached_spec(
        spec: &DetachedSpec,
        dock: crate::dock::EditorDock,
        mode: crate::dock::EditorMode,
        thickness_pt: u32,
        floating_size: (u32, u32),
    ) -> Self {
        let (init_sz, init_min) =
            crate::dock::detached_initial_geometry(spec, mode, thickness_pt, floating_size);
        let is_docked = mode.is_docked();
        Self {
            title: spec.title,
            base_size: spec.size,
            size: init_sz,
            min: init_min,
            max: if is_docked { None } else { spec.max },
            aspect_ratio: if is_docked { None } else { spec.aspect_ratio },
            scale: 1.0,
            host_scale_override: None,
            resize_policy: if is_docked {
                Some(morf::ResizePolicy::Reflow)
            } else {
                spec.resize_policy
            },
            host_bounds: if is_docked { None } else { spec.host_bounds },
            bounds_handle: spec.bounds_handle.clone(),
            docking: None,
            detached_dock_ctrl: Some(dock),
            build: Arc::clone(&spec.build),
            on_wake: None,
            on_close_size: None,
            backdrop: spec.backdrop,
            last_transient: None,
            last_activation_token: None,
            active: None,
        }
    }

    fn detached_spec(&self) -> DetachedSpec {
        DetachedSpec {
            title: self.title,
            size: self.size,
            min: self.min,
            max: self.max,
            aspect_ratio: self.aspect_ratio,
            resize_policy: self.resize_policy,
            host_bounds: self.host_bounds,
            bounds_handle: self.bounds_handle.clone(),
            backdrop: self.backdrop,
            build: Arc::clone(&self.build),
        }
    }

    fn sync_docking_spec(&self) {
        if let Some(d) = &self.docking {
            d.shared.update_spec(self.detached_spec());
        }
    }

    fn active_dock_controller(&self) -> Option<crate::dock::EditorDock> {
        self.docking
            .as_ref()
            .map(crate::dock::DockAttachment::controller)
            .or_else(|| self.detached_dock_ctrl.clone())
    }

    pub(crate) fn request_active_close(&self) {
        if let Some(ActiveEditor::Embedded(slot)) = &self.active
            && std::thread::current().id() == slot.owner
        {
            let _ = slot.with(|h| {
                let _ = h.ed.handle_event(morf_os::NativeEvent::CloseRequested);
                h.pump(&slot.mailbox);
            });
            return;
        }
        self.notify_mailbox(|mb| {
            lock_unpoison(&mb.cold).request_close = true;
        });
    }

    /// Called on the host thread with the open window's wake handle, and with `None` on close:
    /// attach it to the plugin's bridges and any other thread that must wake the editor.
    #[must_use]
    pub fn on_wake(mut self, hook: impl Fn(Option<WakeHandle>) + Send + Sync + 'static) -> Self {
        self.on_wake = Some(Arc::new(hook));
        self
    }

    /// Called once when an open editor closes, with the final clamped logical `(width, height)`.
    /// Never called per frame or per intermediate host resize.
    #[must_use]
    pub fn on_close_size(mut self, hook: impl Fn((u32, u32)) + Send + Sync + 'static) -> Self {
        self.on_close_size = Some(Arc::new(hook));
        self
    }

    /// Sets an optional maximum logical `(width, height)` for resize clamping.
    #[must_use]
    pub fn max_size_limit(mut self, max: (u32, u32)) -> Self {
        self.max = (max.0 > 0 && max.1 > 0).then_some(max);
        if let Some(b) = &mut self.host_bounds
            && max.0 > 0
            && max.1 > 0
        {
            *b = b.with_max(max);
        }
        self
    }

    /// Locks interactive host resizing to a fixed `(width, height)` aspect ratio.
    #[must_use]
    pub fn with_aspect_ratio(mut self, width: u32, height: u32) -> Self {
        self.aspect_ratio = (width > 0 && height > 0).then_some((width, height));
        if let Some(b) = &mut self.host_bounds {
            *b = b.with_aspect_ratio(width, height);
        }
        self
    }

    /// Configures a declarative [`morf::ResizePolicy`] (e.g. `ResizePolicy::default()` for
    /// 50/50 weighted hybrid diagonal resizing, `Reflow`, or `Proportional`) on the editor.
    #[must_use]
    pub fn with_resize_policy(mut self, policy: morf::ResizePolicy) -> Self {
        self.resize_policy = Some(policy);
        if let Some(b) = &mut self.host_bounds {
            *b = b.with_policy(policy);
        }
        self
    }

    /// Sets the requested OS window backdrop (applied when opening detached or docked windows).
    #[must_use]
    pub fn with_backdrop(mut self, backdrop: Backdrop) -> Self {
        self.backdrop = backdrop;
        self
    }

    /// Live-updates the window backdrop (clamped to platform capabilities).
    pub fn set_backdrop(&mut self, backdrop: Backdrop) {
        self.backdrop = backdrop;
        if let Some(d) = &self.docking {
            d.shared.set_backdrop(backdrop);
        }
        if let Some(ActiveEditor::Embedded(slot)) = &self.active
            && std::thread::current().id() == slot.owner
        {
            let _ = slot.with(|h| {
                slot.mailbox.granted_backdrop.store(
                    backdrop_to_u8(h.ed.set_backdrop(backdrop)),
                    Ordering::Release,
                );
            });
            return;
        }
        self.notify_mailbox(|mb| {
            lock_unpoison(&mb.cold).backdrop = Some(backdrop);
        });
    }

    /// Returns the [`Backdrop`] granted by the platform for the currently open editor window.
    #[must_use]
    pub fn granted_backdrop(&self) -> Backdrop {
        self.mailbox().map_or(Backdrop::Opaque, |mb| {
            backdrop_from_u8(mb.granted_backdrop.load(Ordering::Acquire))
        })
    }

    fn mailbox(&self) -> Option<&EditorMailbox> {
        self.active.as_ref().map(ActiveEditor::mailbox)
    }

    fn notify_mailbox(&self, f: impl FnOnce(&EditorMailbox)) {
        match &self.active {
            Some(ActiveEditor::Threaded { mailbox, wake, .. }) => {
                f(mailbox);
                wake.wake();
            }
            Some(ActiveEditor::Embedded(slot)) => {
                f(&slot.mailbox);
                slot.with(|h| h.pump(&slot.mailbox));
            }
            None => {}
        }
    }

    fn open_opts(&self, title: String) -> OpenOpts {
        OpenOpts {
            title,
            size: self.size,
            min: self.min,
            max: self.max,
            scale: self.scale,
            host_scale_override: self.host_scale_override,
            resize_policy: self.resize_policy,
            host_bounds: self.host_bounds,
            bounds_handle: self.bounds_handle.clone(),
            dock_ctrl: self.active_dock_controller(),
            is_top_level: false,
            embedded_dock_stub: self.docking.is_some(),
            dock: None,
            backdrop: self.backdrop,
            headless_work_area: None,
            headless_caps: None,
            on_native_close: None,
        }
    }

    fn top_level_open_opts(&self, title: String) -> OpenOpts {
        let mut opts = self.open_opts(title);
        // Never leak DAW host_scale_override into top-level floating or docked OS windows:
        // top-level windows adopt their target monitor's native OS DPI.
        if self.host_scale_override.is_some() {
            opts.scale = 1.0;
        }
        opts.host_scale_override = None;
        opts.is_top_level = true;
        opts.embedded_dock_stub = false;
        opts
    }

    /// The host showed (`true`) or hid (`false`) the editor without destroying it.
    /// Plugin floating windows hide and return with it without changing [`Self::plugin_window_count`].
    pub fn host_visibility(&mut self, visible: bool) {
        self.notify_mailbox(|mb| {
            mb.host_visible.store(visible, Ordering::Release);
            mb.visibility_dirty.store(true, Ordering::Release);
        });
    }

    /// Number of plugin-owned floating windows open right now. Always `0` after [`Editor::close`] returns.
    #[must_use]
    pub fn plugin_window_count(&self) -> usize {
        self.mailbox()
            .map_or(0, |mb| mb.plugin_window_count.load(Ordering::Acquire))
    }

    /// Opens a headless threaded editor for integration tests (drives the exact same mailbox and lifecycle).
    pub fn open_headless(&mut self, context: PluginContext) {
        self.open_headless_with(context, None, None);
    }

    /// Opens a headless threaded editor with custom logical work area and [`WindowCaps`].
    pub fn open_headless_with(
        &mut self,
        context: PluginContext,
        work_area: Option<(i32, i32, u32, u32)>,
        caps: Option<WindowCaps>,
    ) {
        self.close();
        self.sync_docking_spec();
        let ctx_for_dock = context.clone();
        let mut opts = self.open_opts(self.title.to_owned());
        (opts.headless_work_area, opts.headless_caps) = (work_area, caps);
        self.open_threaded(ParentWindow::Headless, context, opts);
        if let (Some(dock), Some(ActiveEditor::Threaded { wake, .. })) =
            (&self.docking, &self.active)
        {
            dock.shared.on_embedded_open(
                &ctx_for_dock,
                crate::dock::HostDisplayBackend::Headless,
                self.size,
                wake.clone(),
            );
        }
    }

    fn open_threaded(&mut self, parent: ParentWindow, context: PluginContext, opts: OpenOpts) {
        let mailbox = Arc::new(EditorMailbox::new_with_bounds(
            opts.size,
            Some(opts.bounds_handle.clone()),
        ));
        {
            let mut c = lock_unpoison(&mailbox.cold);
            c.transient = self.last_transient.clone();
            c.activation_token = self.last_activation_token.clone();
        }
        let done = Arc::new((Mutex::new(false), Condvar::new()));
        let (build, mb, done_worker) = (
            Arc::clone(&self.build),
            Arc::clone(&mailbox),
            Arc::clone(&done),
        );
        let (tx, rx) = mpsc::sync_channel::<WakeHandle>(1);
        let thread = std::thread::Builder::new()
            .name(format!("{}-editor", self.title.to_lowercase()))
            .stack_size(EDITOR_THREAD_STACK_SIZE)
            .spawn(move || {
                let _exit = ThreadExitSignal(done_worker);
                let (pw, ph) = phys_size(opts.size, opts.scale);
                let win_opts = WindowOpenOptions {
                    dock: opts.dock.clone(),
                    backdrop: opts.backdrop,
                };
                let open_res =
                    NativeWindow::open_with_options(parent, pw, ph, &opts.title, win_opts)
                        .and_then(|mut win| {
                            if let Some(wa) = opts.headless_work_area {
                                win.set_work_area(Some(wa));
                            }
                            if let Some(c) = opts.headless_caps {
                                win.set_window_caps(c);
                            }
                            mb.dock_reserved
                                .store(win.is_dock_reserved(), Ordering::Release);
                            let (mut ed, mut mgr, win_handle, _) = build_editor_state_full(
                                win,
                                opts.size,
                                opts.min,
                                opts.max,
                                opts.scale,
                                opts.host_scale_override,
                                opts.resize_policy,
                                opts.host_bounds,
                                Some(&opts.bounds_handle),
                                opts.dock_ctrl.clone(),
                                opts.is_top_level,
                                opts.embedded_dock_stub,
                                context,
                                &*build,
                            )?;
                            mb.apply_to(&mut ed, &mut mgr);
                            mb.publish_live(&ed, mgr.count());
                            let _ = tx.send(ed.wake_handle());
                            let res = ed.run_with(&mb.stop, |ed, dt, fds| {
                                mb.apply_to(ed, &mut mgr);
                                step_windows(ed, &mut mgr, &win_handle, &mb, dt, Some(fds))
                            });
                            let final_sz = ed.clamp_logical_size(ed.logical_size());
                            mb.live_size
                                .store(pack_size(final_sz.0, final_sz.1), Ordering::Release);
                            mgr.close_all();
                            mb.plugin_window_count.store(0, Ordering::Release);
                            if ed.close_requested()
                                && let Some(cb) = &opts.on_native_close
                            {
                                cb();
                            }
                            res
                        });
                if let Err(error) = open_res {
                    crate::diagnostics::log_event(
                        "error",
                        "editor.threaded_open_failed",
                        &format!("{}: {error}", opts.title),
                    );
                    eprintln!("{} editor: {error}", opts.title);
                }
            });
        let thread = match thread {
            Ok(t) => t,
            Err(e) => {
                crate::diagnostics::log_event(
                    "error",
                    "editor.thread_spawn_failed",
                    &format!("{}: {e}", self.title),
                );
                return eprintln!("{} editor: {e}", self.title);
            }
        };
        let wake = match rx.recv_timeout(EDITOR_THREAD_STARTUP_TIMEOUT) {
            Ok(wake) => wake,
            Err(err) => {
                mailbox.stop.store(true, Ordering::Release);
                crate::diagnostics::log_event(
                    "error",
                    "editor.thread_startup_failed",
                    &format!("{}: {err}", self.title),
                );
                if wait_thread_done(&done, EDITOR_THREAD_SHUTDOWN_TIMEOUT) {
                    let _ = thread.join();
                }
                return;
            }
        };
        if let Some(hook) = &self.on_wake {
            hook(Some(wake.clone()));
        }
        self.active = Some(ActiveEditor::Threaded {
            mailbox,
            wake,
            thread,
            done,
        });
    }

    #[cfg(test)]
    fn open_embedded_window(
        &mut self,
        win: Result<NativeWindow, WindowError>,
        context: PluginContext,
    ) {
        self.open_embedded_window_full(
            win,
            context,
            false,
            crate::dock::HostDisplayBackend::DefaultOs,
            None,
        );
    }

    fn open_embedded_window_full(
        &mut self,
        win: Result<NativeWindow, WindowError>,
        context: PluginContext,
        is_top_level: bool,
        host_backend: crate::dock::HostDisplayBackend,
        on_native_close: Option<Arc<dyn Fn() + Send + Sync>>,
    ) {
        if !is_top_level {
            self.sync_docking_spec();
        }
        let ctx_for_dock = context.clone();
        let eff_scale = if is_top_level && self.host_scale_override.is_some() {
            1.0
        } else {
            self.scale
        };
        let eff_host_override = if is_top_level {
            None
        } else {
            self.host_scale_override
        };
        let dock_ctrl = self.active_dock_controller();
        let embedded_stub = !is_top_level && self.docking.is_some();
        let state = win.and_then(|w| {
            build_editor_state_full(
                w,
                self.size,
                self.min,
                self.max,
                eff_scale,
                eff_host_override,
                self.resize_policy,
                self.host_bounds,
                Some(&self.bounds_handle),
                dock_ctrl,
                is_top_level,
                embedded_stub,
                context,
                &*self.build,
            )
        });
        let (mut ed, mgr, win_handle, init_size) = match state {
            Ok(s) => s,
            Err(e) => {
                crate::diagnostics::log_event(
                    "error",
                    "editor.embedded_open_failed",
                    &format!("{}: {e}", self.title),
                );
                return eprintln!("{} editor: {e}", self.title);
            }
        };
        let (wake, mailbox) = (
            ed.wake_handle(),
            Arc::new(EditorMailbox::new_with_bounds(
                init_size,
                Some(self.bounds_handle.clone()),
            )),
        );
        mailbox
            .dock_reserved
            .store(ed.window().is_dock_reserved(), Ordering::Release);
        if let Some(h) = &self.last_transient {
            let _ = ed.window_mut().set_wayland_transient(h);
        }
        if let Some(t) = &self.last_activation_token {
            let _ = ed.window_mut().set_wayland_activation_token(t);
        }
        let _ = ed.tick(0.0);
        mailbox.publish_live(&ed, 0);
        let slot = EmbeddedSlot::adopt(
            EmbeddedEditor {
                ed,
                mgr,
                win_handle,
                last: Instant::now(),
                on_native_close,
            },
            mailbox,
        );
        if let Some(hook) = &self.on_wake {
            hook(Some(wake.clone()));
        }
        self.active = Some(ActiveEditor::Embedded(slot));
        if !is_top_level && let Some(dock) = &self.docking {
            dock.shared
                .on_embedded_open(&ctx_for_dock, host_backend, self.size, wake);
        }
    }

    fn open_floating_parent(
        &mut self,
        parent: ParentWindow,
        context: PluginContext,
        title: &str,
        work_area: Option<(i32, i32, u32, u32)>,
        closed: Arc<dyn Fn() + Send + Sync>,
    ) -> bool {
        self.close();
        let mut opts = self.top_level_open_opts(title.to_owned());
        opts.headless_work_area = work_area;
        opts.on_native_close = Some(closed);
        self.open_threaded(parent, context, opts);
        self.is_open()
    }

    /// Opens a top-level floating OS window using the native backend for the current OS
    /// (Wayland with X11 fallback on Linux, Win32 top-level window on Windows, AppKit
    /// `NSPanel` via `ParentWindow::AppKit(0)` on macOS), never leaking DAW `host_scale_override`.
    pub fn open_floating(
        &mut self,
        context: PluginContext,
        title: &str,
        closed: Arc<dyn Fn() + Send + Sync>,
    ) -> bool {
        #[cfg(target_os = "linux")]
        {
            if std::env::var_os("WAYLAND_DISPLAY").is_some_and(|v| !v.is_empty())
                && self.open_floating_wayland(context.clone(), title, Arc::clone(&closed))
            {
                return true;
            }
            self.open_floating_x11(context, title, closed)
        }
        #[cfg(target_os = "windows")]
        {
            self.open_floating_win32(context, title, closed)
        }
        #[cfg(target_os = "macos")]
        {
            self.open_floating_macos(context, title, closed)
        }
        #[cfg(not(any(target_os = "linux", target_os = "windows", target_os = "macos")))]
        {
            self.open_floating_headless(context, title, closed)
        }
    }

    /// Opens a top-level Win32 floating window (`ParentWindow::Win32(0)`).
    pub fn open_floating_win32(
        &mut self,
        context: PluginContext,
        title: &str,
        closed: Arc<dyn Fn() + Send + Sync>,
    ) -> bool {
        self.open_floating_parent(ParentWindow::Win32(0), context, title, None, closed)
    }

    /// Opens a top-level macOS AppKit floating panel (`ParentWindow::AppKit(0)`).
    pub fn open_floating_macos(
        &mut self,
        context: PluginContext,
        title: &str,
        closed: Arc<dyn Fn() + Send + Sync>,
    ) -> bool {
        self.close();
        let win = NativeWindow::open_with_options(
            ParentWindow::AppKit(0),
            self.size.0,
            self.size.1,
            title,
            WindowOpenOptions {
                dock: None,
                backdrop: self.backdrop,
            },
        );
        self.open_embedded_window_full(
            win,
            context,
            true,
            crate::dock::HostDisplayBackend::DefaultOs,
            Some(closed),
        );
        self.is_open()
    }

    /// Opens a headless top-level floating editor (never inheriting DAW `host_scale_override`).
    pub fn open_floating_headless(
        &mut self,
        context: PluginContext,
        title: &str,
        closed: Arc<dyn Fn() + Send + Sync>,
    ) -> bool {
        self.open_floating_headless_with(context, title, None, closed)
    }

    pub(crate) fn open_floating_headless_with(
        &mut self,
        context: PluginContext,
        title: &str,
        work_area: Option<(i32, i32, u32, u32)>,
        closed: Arc<dyn Fn() + Send + Sync>,
    ) -> bool {
        self.open_floating_parent(ParentWindow::Headless, context, title, work_area, closed)
    }

    fn open_docked_parent(
        &mut self,
        parent: ParentWindow,
        context: PluginContext,
        title: &str,
        dock: DockOptions,
        work_area: Option<(i32, i32, u32, u32)>,
        closed: Arc<dyn Fn() + Send + Sync>,
    ) -> bool {
        self.close();
        let mut opts = self.top_level_open_opts(title.to_owned());
        opts.dock = Some(dock);
        opts.headless_work_area = work_area;
        opts.on_native_close = Some(closed);
        self.open_threaded(parent, context, opts);
        self.is_open()
    }

    /// Opens a top-level docked editor strip using the native backend for the current OS.
    /// On Linux, tries Wayland first when `WAYLAND_DISPLAY` is non-empty and falls back to X11.
    pub fn open_docked(
        &mut self,
        context: PluginContext,
        title: &str,
        dock: DockOptions,
        closed: Arc<dyn Fn() + Send + Sync>,
    ) -> bool {
        #[cfg(target_os = "linux")]
        {
            if std::env::var_os("WAYLAND_DISPLAY").is_some_and(|v| !v.is_empty())
                && self.open_docked_wayland(
                    context.clone(),
                    title,
                    dock.clone(),
                    Arc::clone(&closed),
                )
            {
                return true;
            }
            self.open_docked_x11(context, title, dock, closed)
        }
        #[cfg(target_os = "windows")]
        {
            self.open_docked_parent(ParentWindow::Win32(0), context, title, dock, None, closed)
        }
        #[cfg(target_os = "macos")]
        {
            self.close();
            let win = NativeWindow::open_with_options(
                ParentWindow::AppKit(0),
                self.size.0,
                self.size.1,
                title,
                WindowOpenOptions {
                    dock: Some(dock),
                    backdrop: self.backdrop,
                },
            );
            self.open_embedded_window_full(
                win,
                context,
                true,
                crate::dock::HostDisplayBackend::DefaultOs,
                Some(closed),
            );
            self.is_open()
        }
        #[cfg(not(any(target_os = "linux", target_os = "windows", target_os = "macos")))]
        {
            self.open_docked_headless(context, title, dock, None, closed)
        }
    }

    /// Opens a top-level docked editor strip on Wayland (`zwlr_layer_shell_v1` with `xdg_toplevel` fallback).
    pub fn open_docked_wayland(
        &mut self,
        context: PluginContext,
        title: &str,
        dock: DockOptions,
        closed: Arc<dyn Fn() + Send + Sync>,
    ) -> bool {
        self.open_docked_parent(ParentWindow::Wayland(0), context, title, dock, None, closed)
    }

    /// Opens a top-level docked editor strip on X11 (`_NET_WM_WINDOW_TYPE_DOCK` + `_NET_WM_STRUT_PARTIAL`).
    pub fn open_docked_x11(
        &mut self,
        context: PluginContext,
        title: &str,
        dock: DockOptions,
        closed: Arc<dyn Fn() + Send + Sync>,
    ) -> bool {
        self.open_docked_parent(ParentWindow::X11(0), context, title, dock, None, closed)
    }

    /// Opens a headless docked editor strip (for integration testing with optional custom work area).
    pub fn open_docked_headless(
        &mut self,
        context: PluginContext,
        title: &str,
        dock: DockOptions,
        work_area: Option<(i32, i32, u32, u32)>,
        closed: Arc<dyn Fn() + Send + Sync>,
    ) -> bool {
        self.open_docked_parent(
            ParentWindow::Headless,
            context,
            title,
            dock,
            work_area,
            closed,
        )
    }

    /// Live-updates the docked strip thickness (clamped to `MIN_DOCK_THICKNESS_PX..=MAX_DOCK_THICKNESS_PX`).
    pub fn set_dock_thickness(&mut self, thickness_px: u32) {
        if let Some(ActiveEditor::Embedded(slot)) = &self.active
            && std::thread::current().id() == slot.owner
        {
            let _ = slot.with(|h| {
                h.ed.window_mut().set_dock_thickness(thickness_px);
            });
            return;
        }
        self.notify_mailbox(|mb| {
            lock_unpoison(&mb.cold).dock_thickness = Some(thickness_px);
        });
    }

    /// True when the active docked editor succeeded in reserving native OS desktop work area.
    #[must_use]
    pub fn is_dock_reserved(&self) -> bool {
        self.mailbox()
            .is_some_and(|mb| mb.dock_reserved.load(Ordering::Acquire))
    }

    fn fit_size(&self, size: (u32, u32)) -> (u32, u32) {
        let min = self.min_size();
        let max = self.max.map(|(mw, mh)| (mw.max(min.0), mh.max(min.1)));
        if self.aspect_ratio().is_some() {
            moose_core::editor::fit_logical_size(size.0, size.1, self)
        } else {
            clamp_size_to_bounds(size, min, max, None)
        }
    }

    fn send_wayland_prop(
        &self,
        set_cold: impl FnOnce(&mut ColdCommands),
        set_emb: impl FnOnce(&mut EmbeddedEditor) -> bool,
    ) -> bool {
        match &self.active {
            Some(ActiveEditor::Threaded { mailbox, wake, .. }) => {
                set_cold(&mut lock_unpoison(&mailbox.cold));
                wake.wake();
                true
            }
            Some(ActiveEditor::Embedded(slot)) => slot.with(set_emb).unwrap_or(false),
            None => true,
        }
    }
}

impl Editor for PluginEditor {
    fn size(&self) -> (u32, u32) {
        self.mailbox()
            .and_then(|mb| unpack_size(mb.live_size.load(Ordering::Acquire)))
            .unwrap_or(self.size)
    }
    fn can_resize(&self) -> bool {
        let min = self.min_size();
        let max = self.max_size();
        min.0 < max.0 || min.1 < max.1
    }
    fn can_maximize(&self) -> bool {
        self.can_resize() && self.max.is_none() && self.aspect_ratio().is_none()
    }
    fn min_size(&self) -> (u32, u32) {
        let dyn_min = self.bounds_handle.effective_min_size();
        let base_eff = (self.min.0.max(dyn_min.0), self.min.1.max(dyn_min.1));
        let cur_rev = self.bounds_handle.revision();
        if let Some(mb) = self.mailbox()
            && !mb.dock_reserved.load(Ordering::Acquire)
            && mb.live_min_rev.load(Ordering::Acquire) == cur_rev
            && let Some((lw, lh)) = unpack_size(mb.live_min_size.load(Ordering::Acquire))
        {
            return (base_eff.0.max(lw), base_eff.1.max(lh));
        }
        base_eff
    }
    fn max_size(&self) -> (u32, u32) {
        let min = self.min_size();
        self.max.map_or((u32::MAX, u32::MAX), |(mw, mh)| {
            (mw.max(min.0), mh.max(min.1))
        })
    }
    fn aspect_ratio(&self) -> Option<(u32, u32)> {
        if let Some((aw, ah)) = self.aspect_ratio
            && aw > 0
            && ah > 0
        {
            return Some((aw, ah));
        }
        if let Some(b) = &self.host_bounds {
            return b.effective_aspect_ratio();
        }
        if matches!(self.resize_policy, Some(morf::ResizePolicy::Proportional))
            && self.base_size.0 > 0
            && self.base_size.1 > 0
        {
            Some(self.base_size)
        } else {
            None
        }
    }

    fn set_size(&mut self, width: u32, height: u32) -> bool {
        if width == 0 || height == 0 {
            return false;
        }
        // Commit-time host size: clamp to [min, max] without re-fitting aspect ratio so
        // host-negotiated sizes (e.g. VST3 checkSizeConstraint 882x313) fill the frame exactly.
        let min = self.min_size();
        let max = self.max.map(|(mw, mh)| (mw.max(min.0), mh.max(min.1)));
        let (w, h) = clamp_size_to_bounds((width, height), min, max, None);
        self.size = (w, h);
        if let Some(d) = &self.docking {
            d.shared.note_host_logical_size((w, h));
        }
        let packed = pack_size(w, h);
        self.notify_mailbox(|mb| {
            mb.live_size.store(packed, Ordering::Release);
            mb.pending_size.store(packed, Ordering::Release);
        });
        true
    }

    fn set_scale_factor(&mut self, factor: f64) {
        if !factor.is_finite() || factor <= 0.0 {
            return;
        }
        let clamped = factor.clamp(0.25, 8.0);
        self.scale = clamped;
        self.host_scale_override = Some(clamped);
        self.notify_mailbox(|mb| mb.pending_scale.store(clamped.to_bits(), Ordering::Release));
    }

    fn window_scale(&self) -> Option<f64> {
        if cfg!(target_os = "macos") || !self.is_open() {
            return None;
        }
        let bits = self
            .mailbox()
            .map_or(0, |mb| mb.live_scale.load(Ordering::Acquire));
        (bits != 0)
            .then(|| f64::from_bits(bits))
            .filter(|s| s.is_finite() && *s > 0.0)
    }

    fn is_open(&self) -> bool {
        match &self.active {
            Some(ActiveEditor::Threaded { thread, .. }) => !thread.is_finished(),
            Some(ActiveEditor::Embedded(_)) => true,
            None => false,
        }
    }

    fn supports_floating_x11(&self) -> bool {
        cfg!(target_os = "linux")
    }
    fn open_floating_x11(
        &mut self,
        context: PluginContext,
        title: &str,
        closed: Arc<dyn Fn() + Send + Sync>,
    ) -> bool {
        self.open_floating_parent(ParentWindow::X11(0), context, title, None, closed)
    }
    fn supports_floating_wayland(&self) -> bool {
        cfg!(target_os = "linux")
    }
    fn open_floating_wayland(
        &mut self,
        context: PluginContext,
        title: &str,
        closed: Arc<dyn Fn() + Send + Sync>,
    ) -> bool {
        self.open_floating_parent(ParentWindow::Wayland(0), context, title, None, closed)
    }
    fn set_floating_title(&mut self, title: &str) {
        if let Some(ActiveEditor::Threaded { mailbox, wake, .. }) = &self.active {
            lock_unpoison(&mailbox.cold).title = Some(title.to_owned());
            wake.wake();
        }
    }

    fn supports_wayland_embedding(&self) -> bool {
        cfg!(target_os = "linux")
    }
    #[cfg(unix)]
    fn event_fd(&self) -> Option<std::os::fd::RawFd> {
        match &self.active {
            Some(ActiveEditor::Embedded(slot)) => slot.fd,
            _ => None,
        }
    }
    fn on_fd(&mut self) {
        if let Some(ActiveEditor::Embedded(slot)) = &self.active {
            slot.with(|h| h.pump(&slot.mailbox));
        }
    }
    fn on_timer(&mut self) {
        self.on_fd();
    }
    fn idle(&mut self) {
        self.on_timer();
    }
    fn on_host_key(&mut self, event: moose_core::HostKeyEvent) -> bool {
        match &self.active {
            Some(ActiveEditor::Embedded(slot)) => slot
                .with(|h| {
                    let consumed = h.ed.handle_host_key(event);
                    if consumed {
                        h.pump(&slot.mailbox);
                    }
                    consumed
                })
                .unwrap_or(false),
            _ => false,
        }
    }
    fn wants_write(&self) -> bool {
        match &self.active {
            Some(ActiveEditor::Embedded(slot)) => {
                slot.with(|h| h.ed.window().wants_write()).unwrap_or(false)
            }
            _ => false,
        }
    }
    fn set_wayland_sync(&mut self, sync: bool) {
        if let Some(ActiveEditor::Embedded(slot)) = &self.active {
            slot.with(|h| h.ed.window_mut().set_wayland_sync(sync));
        }
    }
    fn set_wayland_transient(&mut self, handle: &str) -> bool {
        self.last_transient = Some(handle.to_owned());
        self.send_wayland_prop(
            |c| c.transient = Some(handle.to_owned()),
            |h| h.ed.window_mut().set_wayland_transient(handle),
        )
    }
    fn set_wayland_activation_token(&mut self, token: &str) -> bool {
        self.last_activation_token = Some(token.to_owned());
        self.send_wayland_prop(
            |c| c.activation_token = Some(token.to_owned()),
            |h| h.ed.window_mut().set_wayland_activation_token(token),
        )
    }

    fn open(&mut self, parent: RawWindowHandle, context: PluginContext) {
        self.close();
        self.sync_docking_spec();
        let host_backend = crate::dock::HostDisplayBackend::from_raw_parent(&parent);
        let (pw, ph) = phys_size(self.size, self.scale);
        if let Some(p) = embedded_parent(parent) {
            self.open_embedded_window_full(
                NativeWindow::open(p, pw, ph, self.title),
                context,
                false,
                host_backend,
                None,
            );
            return;
        }
        let Some(parent) = parent_window(parent) else {
            return eprintln!("{}: unsupported parent window handle", self.title);
        };
        let ctx_for_dock = context.clone();
        let opts = self.open_opts(self.title.to_owned());
        self.open_threaded(parent, context, opts);
        if let (Some(dock), Some(ActiveEditor::Threaded { wake, .. })) =
            (&self.docking, &self.active)
        {
            dock.shared
                .on_embedded_open(&ctx_for_dock, host_backend, self.size, wake.clone());
        }
    }

    fn close(&mut self) {
        let Some(active) = self.active.take() else {
            return;
        };
        if let Some(dock) = &self.docking {
            dock.shared.on_embedded_close();
        }
        if let Some(hook) = &self.on_wake {
            hook(None);
        }
        let final_size = match active {
            ActiveEditor::Threaded {
                mailbox,
                wake,
                thread,
                done,
            } => {
                mailbox.stop.store(true, Ordering::Release);
                wake.wake();
                if wait_thread_done(&done, EDITOR_THREAD_SHUTDOWN_TIMEOUT) {
                    let _ = thread.join();
                } else {
                    crate::diagnostics::log_event(
                        "warn",
                        "editor.thread_shutdown_timeout",
                        self.title,
                    );
                }
                mailbox.plugin_window_count.store(0, Ordering::Release);
                unpack_size(mailbox.live_size.load(Ordering::Acquire)).unwrap_or(self.size)
            }
            ActiveEditor::Embedded(slot) => {
                let sz = slot
                    .with(|h| {
                        let s = h.final_size();
                        h.close_all(&slot.mailbox);
                        s
                    })
                    .unwrap_or(self.size);
                drop(slot);
                sz
            }
        };
        let final_size = self.fit_size(final_size);
        self.size = final_size;
        if let Some(hook) = &self.on_close_size {
            hook(final_size);
        }
    }

    /// Renders one frame of the view at the current logical size and scale in a headless window
    /// (what `cargo moose screenshot` and `moose_test::assert_screenshot` capture): RGBA8 at physical size.
    fn screenshot(&mut self, params: Arc<dyn moose_params::Params>) -> Option<(Vec<u8>, u32, u32)> {
        let wins =
            EditorWindows::new_with_dock(WindowCaps::default(), self.active_dock_controller());
        let view = DynView {
            inner: (self.build)(for_test_params(params), wins),
            fallback_bounds: self.host_bounds,
            suppress_host_bounds: false,
            host_resize: None,
        };
        // `cargo moose screenshot --scale` and `*_at_scale` set the override; a headless editor never gets a host scale.
        let scale = moose_core::screenshot::override_scale().unwrap_or(self.scale);
        let mut ed = MorfEditor::open(
            ParentWindow::Headless,
            self.size.0,
            self.size.1,
            scale,
            self.title,
            view,
        )
        .ok()?;
        if let Some(policy) = self
            .resize_policy
            .or_else(|| self.host_bounds.map(|b| b.policy))
        {
            ed.set_resize_policy(policy);
        }
        if let Some(us) = self.bounds_handle.user_scale_override() {
            ed.set_user_scale_override(Some(us));
        }
        ed.set_declared_min_size(self.min_size());
        ed.set_max_size(self.max);
        ed.tick(1.0 / 60.0).ok()?;
        let px = ed.pixmap();
        Some((px.data().to_vec(), px.width(), px.height()))
    }
}

impl Drop for PluginEditor {
    fn drop(&mut self) {
        self.close();
    }
}

#[cfg(test)]
mod child_window_tests {
    use super::*;
    use morf::prelude::{Color, El, Ui, block};
    use morf_os::{NativeEvent, NativeMods, Placement};
    use std::cell::Cell;

    struct MainSettingView {
        setting: Rc<Cell<u32>>,
        seen: u32,
        builds: Rc<Cell<u32>>,
    }
    impl View for MainSettingView {
        fn build(&mut self, _ui: &mut Ui) -> El {
            self.seen = self.setting.get();
            self.builds.set(self.builds.get() + 1);
            let tint = if self.seen > 0 {
                Color::from_rgba8(40, 180, 90, 255)
            } else {
                Color::from_rgba8(20, 20, 25, 255)
            };
            block(200.0, 120.0).fill(tint)
        }
        fn changed(&mut self) -> bool {
            self.seen != self.setting.get()
        }
        fn wants_frame(&self) -> bool {
            false
        }
    }

    struct ChildSettingView {
        setting: Rc<Cell<u32>>,
        builds: Rc<Cell<u32>>,
    }
    impl View for ChildSettingView {
        fn build(&mut self, ui: &mut Ui) -> El {
            self.builds.set(self.builds.get() + 1);
            if ui.clicked("toggle") {
                self.setting.set(self.setting.get() + 1);
            }
            block(120.0, 80.0)
                .fill(Color::from_rgba8(60, 60, 70, 255))
                .id("toggle")
        }
        fn changed(&mut self) -> bool {
            false
        }
        fn wants_frame(&self) -> bool {
            false
        }
    }

    #[test]
    fn child_window_setting_change_immediately_repaints_main_window_and_backdrop_op_updates() {
        let setting = Rc::new(Cell::new(0u32));
        let main_builds = Rc::new(Cell::new(0u32));
        let child_builds = Rc::new(Cell::new(0u32));

        let mut owner =
            NativeWindow::open(ParentWindow::Headless, 200, 120, "Main").expect("open main");
        owner.set_window_caps(WindowCaps {
            windows: true,
            transient: true,
            positioning: true,
            backdrop: Backdrop::Frosted,
        });
        let caps = owner.window_caps();
        let win_handle = EditorWindows::new(caps);
        let mut mgr = PluginWindowManager::new(caps);
        let mailbox = EditorMailbox::new((200, 120));
        let mut ed = MorfEditor::from_window(
            owner,
            200,
            120,
            1.0,
            Backdrop::Opaque,
            MainSettingView {
                setting: Rc::clone(&setting),
                seen: 0,
                builds: Rc::clone(&main_builds),
            },
        )
        .expect("editor");

        // Open child window via EditorWindows
        let req = WindowRequest {
            title: "Settings".to_owned(),
            size: (120, 80),
            min_size: (60, 40),
            resizable: true,
            backdrop: Backdrop::Opaque,
            placement: Placement::Centered,
            focus: false,
        };
        let reply = win_handle.queue_open(
            req,
            UserIntent::from_input(0, 0),
            ChildSettingView {
                setting: Rc::clone(&setting),
                builds: Rc::clone(&child_builds),
            },
        );

        // Initial settle: main builds once, child opens and builds once.
        assert!(ed.tick(1.0 / 60.0).expect("main init tick"));
        let _ = step_windows(&mut ed, &mut mgr, &win_handle, &mailbox, 1.0 / 60.0, None);
        let opened = reply.borrow().expect("open reply").expect("child opened");
        assert_eq!(opened.backdrop, Backdrop::Opaque);
        assert_eq!(main_builds.get(), 1);
        assert!(child_builds.get() >= 1);

        // Both windows are now 0 Hz idle (neither wants_frame nor animating).
        assert!(!ed.tick(1.0 / 60.0).expect("idle main"));
        assert!(!step_windows(
            &mut ed,
            &mut mgr,
            &win_handle,
            &mailbox,
            1.0 / 60.0,
            None
        ));

        // Simulate user clicking the setting button inside the child window.
        let mods = NativeMods::default();
        let child_ed = &mut mgr.find_mut(opened.id).expect("child").editor;
        child_ed
            .handle_event(NativeEvent::PointerMove(40.0, 40.0, mods))
            .expect("move");
        child_ed
            .handle_event(NativeEvent::PointerDown(1, 40.0, 40.0, mods))
            .expect("down");
        child_ed
            .handle_event(NativeEvent::PointerUp(1, 40.0, 40.0, mods))
            .expect("up");

        // Exact run_with / EmbeddedEditor::pump order: main ticks FIRST (returns false), then step_windows runs.
        assert!(!ed.tick(1.0 / 60.0).expect("main before child click"));
        let _ = step_windows(&mut ed, &mut mgr, &win_handle, &mailbox, 1.0 / 60.0, None);

        assert_eq!(
            setting.get(),
            1,
            "child window click must mutate shared setting"
        );
        assert_eq!(
            main_builds.get(),
            2,
            "main window must repaint immediately without sleeping at 0 Hz"
        );
        assert_eq!(
            ed.driver().view().seen,
            1,
            "main view must observe updated setting"
        );

        // Verify direct tick_all also signals true when a child renders a discrete update.
        let child_ed = &mut mgr.find_mut(opened.id).expect("child").editor;
        child_ed
            .handle_event(NativeEvent::PointerDown(1, 40.0, 40.0, mods))
            .expect("down 2");
        child_ed
            .handle_event(NativeEvent::PointerUp(1, 40.0, 40.0, mods))
            .expect("up 2");
        assert!(
            mgr.tick_all(1.0 / 60.0),
            "tick_all must return true when any child window rendered"
        );
        assert_eq!(setting.get(), 2);

        // Verify WindowOp::SetBackdrop live-updates the open child window's backdrop.
        win_handle.set_backdrop(opened.id, Backdrop::Frosted);
        let _ = step_windows(&mut ed, &mut mgr, &win_handle, &mailbox, 1.0 / 60.0, None);
        assert_eq!(mgr.backdrop(opened.id), Some(Backdrop::Frosted));
        assert_eq!(
            mgr.window(opened.id).expect("child win").granted_backdrop(),
            Backdrop::Frosted
        );
    }

    #[test]
    fn plugin_editor_exposes_aspect_ratio_and_fits_bounds() {
        struct EmptyView;
        impl View for EmptyView {
            fn build(&mut self, _ui: &mut morf::Ui) -> morf::El {
                morf::prelude::block(0.0, 0.0)
            }
        }
        let plain = PluginEditor::new("Plain", (440, 156), (330, 117), |_| EmptyView);
        assert_eq!(plain.aspect_ratio(), None);

        let zero = PluginEditor::new("Zero", (440, 156), (330, 117), |_| EmptyView)
            .with_aspect_ratio(0, 39);
        assert_eq!(zero.aspect_ratio(), None);

        let closed = Arc::new(Mutex::new(None));
        let closed_slot = Arc::clone(&closed);
        let mut locked = PluginEditor::new("Locked", (616, 218), (440, 156), |_| EmptyView)
            .max_size_limit((1760, 624))
            .with_aspect_ratio(110, 39)
            .on_close_size(move |sz| {
                *closed_slot.lock().unwrap() = Some(sz);
            });
        assert_eq!(locked.aspect_ratio(), Some((110, 39)));
        assert_eq!(
            moose_core::editor::fit_logical_size(880, 600, &locked),
            (880, 312)
        );
        assert_eq!(
            moose_core::editor::fit_logical_size(1200, 312, &locked),
            (880, 312)
        );

        // Commit-time set_size preserves host-negotiated sizes within [min, max] (no 1px shrink).
        assert!(locked.set_size(882, 313));
        assert_eq!(locked.size(), (882, 313));

        // Closing after an off-ratio native resize fits both retained self.size and on_close_size.
        let mailbox = Arc::new(EditorMailbox::new((1000, 312)));
        let headless =
            NativeWindow::open(ParentWindow::Headless, 440, 156, "Locked").expect("headless");
        let wake = headless.wake_handle();
        let done = Arc::new((Mutex::new(true), Condvar::new()));
        let thread = std::thread::spawn(|| {});
        locked.active = Some(ActiveEditor::Threaded {
            mailbox,
            wake,
            thread,
            done,
        });
        locked.close();
        assert_eq!(locked.size(), (880, 312));
        assert_eq!(*closed.lock().unwrap(), Some((880, 312)));
    }

    #[test]
    fn embedded_parent_routes_appkit_win32_and_wayland_but_keeps_x11_and_null_win32_threaded() {
        let non_null = std::ptr::dangling_mut::<std::ffi::c_void>();
        assert_eq!(
            embedded_parent(RawWindowHandle::AppKit(non_null)),
            Some(ParentWindow::AppKit(non_null as usize))
        );
        assert_eq!(
            embedded_parent(RawWindowHandle::AppKit(std::ptr::null_mut())),
            Some(ParentWindow::AppKit(0))
        );
        assert_eq!(
            embedded_parent(RawWindowHandle::Win32(non_null)),
            Some(ParentWindow::Win32(non_null as usize))
        );
        assert_eq!(
            embedded_parent(RawWindowHandle::Win32(std::ptr::null_mut())),
            None,
            "null Win32 handle is top-level standalone and must stay threaded"
        );
        assert_eq!(
            embedded_parent(RawWindowHandle::X11(0x1234)),
            None,
            "Linux X11 embedding must stay threaded"
        );
        assert_eq!(
            embedded_parent(RawWindowHandle::WaylandSurface {
                display: non_null,
                surface: non_null
            }),
            Some(ParentWindow::WaylandOnDisplay {
                display: non_null as usize,
                surface: non_null as usize
            })
        );
    }

    #[test]
    fn embedded_host_thread_lifecycle_pumps_via_timer_and_idle_resizes_and_closes_cleanly() {
        struct CounterView {
            builds: Arc<std::sync::atomic::AtomicUsize>,
            dirty: Arc<AtomicBool>,
        }
        impl View for CounterView {
            fn build(&mut self, _ui: &mut morf::Ui) -> morf::El {
                self.builds.fetch_add(1, Ordering::SeqCst);
                morf::prelude::block(64.0, 32.0).fill(morf::Color::oklch(0.6, 0.1, 180.0))
            }
            fn changed(&mut self) -> bool {
                self.dirty.swap(false, Ordering::AcqRel)
            }
        }
        let builds = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let builds_clone = Arc::clone(&builds);
        let dirty = Arc::new(AtomicBool::new(false));
        let dirty_clone = Arc::clone(&dirty);
        let closed_size = Arc::new(Mutex::new(None));
        let closed_slot = Arc::clone(&closed_size);

        let mut editor =
            PluginEditor::new("EmbeddedHostThread", (400, 200), (200, 100), move |_| {
                CounterView {
                    builds: Arc::clone(&builds_clone),
                    dirty: Arc::clone(&dirty_clone),
                }
            })
            .max_size_limit((1200, 600))
            .with_aspect_ratio(2, 1)
            .on_close_size(move |sz| {
                *closed_slot.lock().unwrap() = Some(sz);
            });

        let win = NativeWindow::open(ParentWindow::Headless, 400, 200, "EmbeddedHostThread");
        editor.open_embedded_window(
            win,
            moose_core::editor::for_test_params(Arc::new(moose_params::DynamicParams::<0>::new())),
        );
        assert!(
            editor.is_open(),
            "embedded editor must open synchronously on host thread"
        );
        assert!(matches!(editor.active, Some(ActiveEditor::Embedded(_))));

        // Helper to advance the embedded frame clock past one 60 Hz refresh interval without sleeping.
        let advance_frame = |ed: &PluginEditor| {
            if let Some(ActiveEditor::Embedded(slot)) = &ed.active {
                slot.with(|h| {
                    h.last = h
                        .last
                        .checked_sub(Duration::from_millis(25))
                        .unwrap_or(h.last);
                });
            }
        };

        // Pump via host timer (VST3/CLAP/AU) and idle (AAX/standalone).
        advance_frame(&editor);
        editor.on_timer();
        assert_eq!(
            builds.load(Ordering::SeqCst),
            1,
            "on_timer must render initial frame on the host thread"
        );

        // Resize, scale change, dirty view update, and idle() pump while embedded.
        // Note: `set_size` / `set_scale_factor` invoke `notify_mailbox` -> `pump`, which may
        // legitimately render if >1 refresh interval elapsed under parallel test load; snapshot
        // `builds` immediately before setting `dirty` so `idle()` is asserted deterministically.
        assert!(editor.set_size(600, 300));
        assert_eq!(editor.size(), (600, 300));
        editor.set_scale_factor(2.0);
        let builds_before_idle = builds.load(Ordering::SeqCst);
        dirty.store(true, Ordering::Release);
        advance_frame(&editor);
        editor.idle();
        assert_eq!(
            builds.load(Ordering::SeqCst),
            builds_before_idle + 1,
            "idle() must pump Embedded editors on the host thread"
        );
        assert_eq!(
            editor.window_scale(),
            Some(2.0),
            "scale factor must propagate on host-thread pump"
        );

        editor.host_visibility(false);
        editor.on_timer();
        editor.host_visibility(true);
        editor.set_backdrop(Backdrop::Frosted);
        let builds_before_timer = builds.load(Ordering::SeqCst);
        dirty.store(true, Ordering::Release);
        advance_frame(&editor);
        editor.on_timer();
        assert_eq!(
            builds.load(Ordering::SeqCst),
            builds_before_timer + 1,
            "on_timer must continue pumping after visibility/backdrop updates"
        );

        // Close synchronously on host thread and persist final logical size.
        editor.close();
        assert!(!editor.is_open());
        assert_eq!(*closed_size.lock().unwrap(), Some((600, 300)));
    }

    #[test]
    fn wait_thread_done_respects_signal_and_bounded_timeout() {
        let signaled = Arc::new((Mutex::new(true), Condvar::new()));
        assert!(wait_thread_done(&signaled, Duration::from_millis(50)));

        let stuck = Arc::new((Mutex::new(false), Condvar::new()));
        let start = Instant::now();
        assert!(!wait_thread_done(&stuck, Duration::from_millis(25)));
        assert!(
            start.elapsed() < Duration::from_millis(500),
            "wait_thread_done must not block indefinitely"
        );
    }

    #[test]
    fn embedded_on_host_key_claims_view_shortcuts_and_declines_unclaimed_keys() {
        use moose_core::{HostKeyEvent, HostKeyModifiers, HostVirtualKey};
        use morf::{Key, Mods};
        struct ShortcutView {
            spaces: Arc<AtomicUsize>,
            ctrl_a: Arc<AtomicUsize>,
        }
        impl View for ShortcutView {
            fn build(&mut self, ui: &mut Ui) -> morf::El {
                for press in ui.keys() {
                    if press.key == Key::Space {
                        self.spaces.fetch_add(1, Ordering::SeqCst);
                    }
                    if press.key == Key::Char('a') && press.mods.ctrl {
                        self.ctrl_a.fetch_add(1, Ordering::SeqCst);
                    }
                }
                morf::prelude::spacer()
            }
            fn claims_key(&self, key: &Key, mods: Mods) -> bool {
                *key == Key::Space || (*key == Key::Char('a') && mods.ctrl)
            }
        }

        let spaces = Arc::new(AtomicUsize::new(0));
        let ctrl_a = Arc::new(AtomicUsize::new(0));
        let (s_clone, a_clone) = (Arc::clone(&spaces), Arc::clone(&ctrl_a));
        let mut editor = PluginEditor::new("HostKeyTest", (400, 200), (200, 100), move |_| {
            ShortcutView {
                spaces: Arc::clone(&s_clone),
                ctrl_a: Arc::clone(&a_clone),
            }
        });
        let win = NativeWindow::open(ParentWindow::Headless, 400, 200, "HostKeyTest");
        editor.open_embedded_window(
            win,
            moose_core::editor::for_test_params(Arc::new(moose_params::DynamicParams::<0>::new())),
        );

        let space_down = HostKeyEvent {
            character: Some(' '),
            virtual_key: Some(HostVirtualKey::Space),
            modifiers: HostKeyModifiers::default(),
            pressed: true,
        };
        assert!(
            editor.on_host_key(space_down),
            "claimed Space must return true"
        );
        assert_eq!(spaces.load(Ordering::SeqCst), 1);

        let ctrl_a_down = HostKeyEvent {
            character: Some('a'),
            virtual_key: None,
            modifiers: HostKeyModifiers {
                ctrl: true,
                ..HostKeyModifiers::default()
            },
            pressed: true,
        };
        assert!(
            editor.on_host_key(ctrl_a_down),
            "claimed Ctrl+A must return true"
        );
        assert_eq!(ctrl_a.load(Ordering::SeqCst), 1);

        let ctrl_a_ascii_ctrl = HostKeyEvent {
            character: Some('\u{0001}'),
            virtual_key: None,
            modifiers: HostKeyModifiers {
                ctrl: true,
                ..HostKeyModifiers::default()
            },
            pressed: true,
        };
        assert!(
            editor.on_host_key(ctrl_a_ascii_ctrl),
            "Win32 Ctrl+A ASCII 0x01 must map to Ctrl+a"
        );
        assert_eq!(ctrl_a.load(Ordering::SeqCst), 2);

        let unclaimed = HostKeyEvent {
            character: Some('x'),
            virtual_key: None,
            modifiers: HostKeyModifiers::default(),
            pressed: true,
        };
        assert!(
            !editor.on_host_key(unclaimed),
            "unclaimed key must return false"
        );
        editor.close();
    }

    #[derive(Default)]
    struct RecordingHost {
        rescaled: Mutex<Vec<f64>>,
        resizes: Mutex<Vec<(u32, u32)>>,
    }

    impl moose_core::editor::EditorBridge for RecordingHost {
        fn begin_edit(&self, _id: u32) {}
        fn set_param(&self, _id: u32, _normalized: f64) {}
        fn end_edit(&self, _id: u32) {}
        fn request_resize(&self, w: u32, h: u32) -> bool {
            lock_unpoison(&self.resizes).push((w, h));
            true
        }
        fn get_param(&self, _id: u32) -> f64 {
            0.0
        }
        fn get_param_plain(&self, _id: u32) -> f64 {
            0.0
        }
        fn format_param(&self, _id: u32) -> String {
            String::new()
        }
        fn get_meter(&self, _id: u32) -> f32 {
            0.0
        }
        fn get_state(&self) -> Vec<u8> {
            Vec::new()
        }
        fn set_state(&self, _data: Vec<u8>) {}
        fn transport(&self) -> Option<moose_core::TransportInfo> {
            None
        }
    }

    impl moose_core::editor::HostContext for RecordingHost {
        fn window_rescaled(&self, scale: f64) {
            lock_unpoison(&self.rescaled).push(scale);
        }
    }

    fn recording_context() -> (Arc<RecordingHost>, PluginContext) {
        let host = Arc::new(RecordingHost::default());
        let params: Arc<dyn moose_params::Params> =
            Arc::new(moose_params::DynamicParams::<0>::new());
        let ctx = PluginContext::from_host(
            Arc::clone(&host) as Arc<dyn moose_core::editor::HostContext>,
            params,
        );
        (host, ctx)
    }

    #[test]
    fn initial_hidpi_open_and_unsolicited_scale_changed_negotiate_with_host_context() {
        struct BoxView;
        impl View for BoxView {
            fn build(&mut self, _ui: &mut Ui) -> morf::El {
                block(800.0, 500.0)
            }
        }

        let (host, ctx) = recording_context();
        let mut editor = PluginEditor::new("HidpiNegotiation", (800, 500), (400, 250), |_| BoxView);

        // Pre-DPI 1.0x open on a 2.0x Retina / Win32 monitor:
        // NativeWindow initially opens at 800x500 pixels while reporting scale_factor() == 2.0.
        let mut win =
            NativeWindow::open(ParentWindow::Headless, 800, 500, "HidpiNegotiation").expect("open");
        win.set_scale(2.0);
        editor.open_embedded_window(Ok(win), ctx.clone());

        assert_eq!(
            editor.size(),
            (800, 500),
            "logical size must stay 800x500 (no 0.5x double-division)"
        );
        if !cfg!(target_os = "macos") {
            assert_eq!(
                editor.window_scale(),
                Some(2.0),
                "window_scale must report 2.0x for note_window_first_dpi"
            );
        }
        if let Some(ActiveEditor::Embedded(slot)) = &editor.active {
            let snap = slot
                .with(|h| (h.ed.window().size(), h.ed.window().scale_factor()))
                .expect("embedded slot");
            assert_eq!(snap.0, (1600, 1000));
            assert!((snap.1 - 2.0).abs() < 1e-6);

            // Simulate unsolicited OS monitor move to 1.5x DPI (host_scale_override is None).
            slot.with(|h| {
                h.ed.handle_event(NativeEvent::ScaleChanged(1.5))
                    .expect("scale 1.5");
                h.pump(&slot.mailbox);
            });
        } else {
            panic!("expected Embedded active editor");
        }

        assert_eq!(lock_unpoison(&host.rescaled).as_slice(), &[1.5]);
        assert_eq!(lock_unpoison(&host.resizes).as_slice(), &[(800, 500)]);

        // Host commits set_size(900, 600): native window physical size updates to 1350x900 @ 1.5x.
        assert!(editor.set_size(900, 600));
        if let Some(ActiveEditor::Embedded(slot)) = &editor.active {
            let phys = slot.with(|h| h.ed.window().size()).expect("slot");
            assert_eq!(phys, (1350, 900));
        }
        editor.close();

        // Top-level floating/docked windows must NEVER inherit DAW host_scale_override.
        editor.set_scale_factor(1.75);
        assert!(editor.open_floating_headless(ctx, "TopFloating", Arc::new(|| {})));
        if !cfg!(target_os = "macos") {
            assert_eq!(
                editor.window_scale(),
                Some(1.0),
                "top-level floating window must not inherit DAW host_scale_override 1.75"
            );
        }
        editor.close();
    }

    #[test]
    fn host_bounds_fixed_vs_proportional_and_dynamic_scale_sync_editor_constraints() {
        struct PlainView;
        impl View for PlainView {
            fn build(&mut self, _ui: &mut Ui) -> morf::El {
                block(100.0, 100.0)
            }
        }

        // Fixed HostBounds -> can_resize() == false, min == default == max.
        let fixed =
            PluginEditor::from_bounds("FixedEditor", morf::HostBounds::fixed((720, 440)), |_| {
                PlainView
            });
        assert!(
            !fixed.can_resize(),
            "HostBounds::fixed must report can_resize() == false"
        );
        assert!(!fixed.can_maximize());
        assert_eq!(fixed.size(), (720, 440));
        assert_eq!(fixed.min_size(), (720, 440));
        assert_eq!(fixed.max_size(), (720, 440));
        assert_eq!(fixed.aspect_ratio(), None);

        // Proportional HostBounds -> can_resize() == true, aspect_ratio() auto-derived from default.
        let prop = PluginEditor::from_bounds(
            "PropEditor",
            morf::HostBounds::new((960, 600), (480, 300))
                .with_policy(morf::ResizePolicy::Proportional),
            |_| PlainView,
        );
        assert!(prop.can_resize());
        assert_eq!(prop.aspect_ratio(), Some((960, 600)));

        // Explicit aspect_ratio overrides Proportional default aspect ratio.
        let prop_override =
            PluginEditor::new("OverrideEditor", (960, 600), (480, 300), |_| PlainView).with_bounds(
                morf::HostBounds::new((960, 600), (480, 300))
                    .with_policy(morf::ResizePolicy::Proportional)
                    .with_aspect_ratio(16, 9),
            );
        assert_eq!(prop_override.aspect_ratio(), Some((16, 9)));

        // Lock-free EditorBoundsHandle keeps Editor::min_size() synced across 1.0x -> 1.5x -> 1.0x.
        let bounds_handle = EditorBoundsHandle::new();
        let mut scaled = PluginEditor::from_bounds(
            "ScaledEditor",
            morf::HostBounds::new((800, 500), (600, 400)),
            |_| PlainView,
        )
        .with_bounds_handle(bounds_handle.clone());
        assert_eq!(scaled.min_size(), (600, 400));

        let (_, ctx) = recording_context();
        scaled.open_headless(ctx);
        bounds_handle.set_user_scale_override(Some(1.5));
        assert_eq!(
            scaled.min_size(),
            (900, 600),
            "1.5x user_scale_override must immediately raise Editor::min_size()"
        );
        // Host requests 700x450 while at 1.5x -> clamped up to (900, 600).
        assert!(scaled.set_size(700, 450));
        assert_eq!(scaled.size(), (900, 600));

        // Shrinking user_scale_override back to None (1.0x) immediately lowers min_size() to (600, 400).
        bounds_handle.set_user_scale_override(None);
        assert_eq!(scaled.min_size(), (600, 400));
        assert!(scaled.set_size(700, 450));
        assert_eq!(scaled.size(), (700, 450));
        scaled.close();
    }

    #[test]
    fn dock_slot_survives_editor_close_and_drop_wakes_both_and_recovers_on_native_close() {
        use crate::dock::{
            DockConfig, DockPersistState, DockSlot, EditorDock, EditorMode, dock_return_to_host_id,
        };

        struct DockTestView {
            renders: Arc<AtomicUsize>,
            wake_flag: Arc<AtomicBool>,
        }

        impl View for DockTestView {
            fn build(&mut self, _ui: &mut Ui) -> morf::El {
                self.renders.fetch_add(1, Ordering::SeqCst);
                block(320.0, 180.0).fill(Color::from_rgba8(30, 120, 200, 255))
            }
            fn changed(&mut self) -> bool {
                self.wake_flag.swap(false, Ordering::AcqRel)
            }
        }

        let slot = DockSlot::new();
        assert!(!slot.is_any_open());
        assert_eq!(slot.active_mode(), EditorMode::Embedded);

        let open_transitions = Arc::new(Mutex::new(Vec::<bool>::new()));
        let open_transitions_cb = Arc::clone(&open_transitions);
        slot.on_any_open_changed(move |open| {
            lock_unpoison(&open_transitions_cb).push(open);
        });

        let persisted = Arc::new(Mutex::new(Vec::<DockPersistState>::new()));
        let persisted_cb = Arc::clone(&persisted);

        let renders = Arc::new(AtomicUsize::new(0));
        let seen_dock = Arc::new(Mutex::new(None::<EditorDock>));
        let wake_flag = Arc::new(AtomicBool::new(false));
        let emb_wakes = Arc::new(Mutex::new(0usize));

        let make_editor = || {
            let r = Arc::clone(&renders);
            let sd = Arc::clone(&seen_dock);
            let wf = Arc::clone(&wake_flag);
            let p_cb = Arc::clone(&persisted_cb);
            let ew = Arc::clone(&emb_wakes);
            PluginEditor::from_bounds_with_windows(
                "UniversalDockTest",
                morf::HostBounds::new((800, 500), (480, 300)),
                move |_ctx, wins| {
                    *lock_unpoison(&sd) = wins.dock().cloned();
                    DockTestView {
                        renders: Arc::clone(&r),
                        wake_flag: Arc::clone(&wf),
                    }
                },
            )
            .with_docking(
                DockConfig::new(&slot)
                    .with_headless(Some((0, 0, 1920, 1080)))
                    .with_initial_thickness_pt(240)
                    .with_on_persist(move |st| {
                        lock_unpoison(&p_cb).push(st.clone());
                    }),
            )
            .on_wake(move |h| {
                if h.is_some() {
                    *lock_unpoison(&ew) += 1;
                }
            })
        };

        let (_, ctx) = recording_context();
        let mut editor = make_editor();
        let win =
            NativeWindow::open(ParentWindow::Headless, 800, 500, "UniversalDockTest").expect("win");
        editor.open_embedded_window(Ok(win), ctx.clone());
        assert!(slot.is_any_open());
        assert!(slot.is_embedded_open());
        assert!(!slot.is_detached_open());
        assert_eq!(*lock_unpoison(&emb_wakes), 1);

        let dock_ctrl = lock_unpoison(&seen_dock)
            .clone()
            .expect("EditorWindows::dock() must be Some when with_docking is configured");
        assert_eq!(dock_ctrl.mode(), EditorMode::Embedded);
        assert_eq!(dock_ctrl.thickness_pt(), 240);

        // Detach to Docked(DockEdge::Top): detached headless docked editor opens & reserves work area,
        // while embedded DAW editor switches to the 0 Hz "Detached — Return to Host" stub.
        dock_ctrl.set_mode(EditorMode::Docked(morf_os::DockEdge::Top));
        assert!(slot.wait_idle(Duration::from_secs(2)));
        assert_eq!(
            slot.active_mode(),
            EditorMode::Docked(morf_os::DockEdge::Top)
        );
        assert!(slot.is_detached_open());
        assert!(slot.is_reserved());

        // Pump embedded DAW editor once: verify it renders the "Detached — Return to Host" button
        // and then rests at 0 Hz idle (wants_frame == false).
        if let Some(ActiveEditor::Embedded(emb_slot)) = &editor.active {
            emb_slot.with(|h| {
                h.last = h
                    .last
                    .checked_sub(Duration::from_millis(30))
                    .unwrap_or(h.last);
                h.pump(&emb_slot.mailbox);
                assert!(
                    h.ed.driver().ui().rect(dock_return_to_host_id()).is_some(),
                    "embedded editor must render Detached — Return to Host stub while docked"
                );
                assert!(
                    !h.ed.driver().wants_frame(),
                    "embedded stub must be 0 Hz idle"
                );
            });
        }

        // Composite real-time wake rings BOTH embedded and detached editors.
        let before_renders = renders.load(Ordering::SeqCst);
        wake_flag.store(true, Ordering::Release);
        slot.wake();
        let deadline = Instant::now() + Duration::from_secs(2);
        while renders.load(Ordering::SeqCst) <= before_renders && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(
            renders.load(Ordering::SeqCst) > before_renders,
            "DockSlot::wake() must wake the detached editor"
        );

        // Live thickness update without commit does NOT persist; commit = true persists.
        let persist_count_before = lock_unpoison(&persisted).len();
        dock_ctrl.set_thickness_pt(300, false);
        assert_eq!(dock_ctrl.thickness_pt(), 300);
        assert_eq!(lock_unpoison(&persisted).len(), persist_count_before);
        dock_ctrl.set_thickness_pt(310, true);
        assert_eq!(dock_ctrl.thickness_pt(), 310);
        assert_eq!(lock_unpoison(&persisted).len(), persist_count_before + 1);

        // DAW closes and drops PluginEditor: DockSlot MUST keep detached window open and live!
        editor.close();
        drop(editor);
        assert!(!slot.is_embedded_open());
        assert!(
            slot.is_detached_open() && slot.is_any_open(),
            "DockSlot must survive Editor::close() and drop(PluginEditor)"
        );

        // Re-open embedded DAW editor while still docked, then simulate native OS CloseRequested on
        // the detached window: must atomically revert to Embedded, persist Embedded, and wake embedded UI!
        let mut editor2 = make_editor();
        let win2 = NativeWindow::open(ParentWindow::Headless, 800, 500, "UniversalDockTest2")
            .expect("win2");
        editor2.open_embedded_window(Ok(win2), ctx);
        assert!(slot.is_embedded_open() && slot.is_detached_open());

        assert!(slot.simulate_native_close());
        let close_deadline = Instant::now() + Duration::from_secs(2);
        while slot.is_detached_open() && Instant::now() < close_deadline {
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(!slot.is_detached_open());
        assert_eq!(slot.active_mode(), EditorMode::Embedded);
        assert_eq!(
            lock_unpoison(&persisted).last().map(|s| s.mode),
            Some(EditorMode::Embedded),
            "native close on detached window must persist EditorMode::Embedded"
        );

        // Pump embedded DAW editor: stub button must disappear as real view returns to host!
        if let Some(ActiveEditor::Embedded(emb_slot)) = &editor2.active {
            emb_slot.with(|h| {
                h.last = h
                    .last
                    .checked_sub(Duration::from_millis(30))
                    .unwrap_or(h.last);
                h.pump(&emb_slot.mailbox);
                assert!(
                    h.ed.driver().ui().rect(dock_return_to_host_id()).is_none(),
                    "embedded editor must restore main plugin UI after detached native close"
                );
            });
        }

        editor2.close();
        drop(editor2);
        let _ = make_editor;
        drop(persisted_cb);
        assert!(!slot.is_any_open());
        assert!(!dock_ctrl.is_any_open());
        dock_ctrl.wake();
        slot.shutdown();
        // Verify all captured cold closures (on_persist, on_any_open_changed, build/spec) dropped on shutdown().
        assert_eq!(
            Arc::strong_count(&persisted),
            1,
            "DockSlot::shutdown() must release captured on_persist closure"
        );
        assert_eq!(
            Arc::strong_count(&open_transitions),
            1,
            "DockSlot::shutdown() must release captured on_any_open_changed closure"
        );
        assert_eq!(
            lock_unpoison(&open_transitions).as_slice(),
            &[true, false],
            "is_any_open must stay true across intermediate Editor::close() while detached and only turn false when both close"
        );
    }

    #[test]
    fn proportional_and_weighted_editors_resized_to_2x_shrink_straight_back_to_host_bounds_min() {
        struct FloorView;
        impl View for FloorView {
            fn build(&mut self, _ui: &mut Ui) -> morf::El {
                block(480.0, 300.0).min_w(480.0).min_h(300.0)
            }
        }

        for policy in [
            morf::ResizePolicy::Proportional,
            morf::ResizePolicy::Weighted { exponent: 0.5 },
        ] {
            let bounds = morf::HostBounds::new((800, 500), (480, 300)).with_policy(policy);
            let mut editor = PluginEditor::from_bounds("Shrink2xTest", bounds, |_| FloorView);
            let (_, ctx) = recording_context();
            let win =
                NativeWindow::open(ParentWindow::Headless, 800, 500, "Shrink2xTest").expect("open");
            editor.open_embedded_window(Ok(win), ctx);

            // Resize up to 2x (1600x1000) and pump frame so live_min_size is published at 2x zoom.
            assert!(editor.set_size(1600, 1000));
            if let Some(ActiveEditor::Embedded(slot)) = &editor.active {
                slot.with(|h| {
                    h.last = h
                        .last
                        .checked_sub(Duration::from_millis(30))
                        .unwrap_or(h.last);
                    h.pump(&slot.mailbox);
                    assert_eq!(
                        h.ed.bounded_min_size(),
                        (480, 300),
                        "2x resize under {policy:?} must never raise bounded_min_size above HostBounds.min"
                    );
                });
            }
            assert_eq!(
                editor.min_size(),
                (480, 300),
                "Editor::min_size() at 2x under {policy:?} must stay at HostBounds.min (480, 300)"
            );

            // Shrink straight back to HostBounds.min (480, 300) in a single set_size!
            assert!(editor.set_size(480, 300));
            assert_eq!(editor.size(), (480, 300));
            if let Some(ActiveEditor::Embedded(slot)) = &editor.active {
                slot.with(|h| {
                    h.last = h
                        .last
                        .checked_sub(Duration::from_millis(30))
                        .unwrap_or(h.last);
                    h.pump(&slot.mailbox);
                    assert_eq!(
                        h.ed.logical_size(),
                        (480, 300),
                        "subsequent tick under {policy:?} must not grow window back up from HostBounds.min"
                    );
                });
            }
            assert_eq!(editor.size(), (480, 300));
            editor.close();
        }
    }
}
