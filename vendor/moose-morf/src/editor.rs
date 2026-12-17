#![forbid(unsafe_code)]
//! End-to-end drop-in plugin editor (`MorfEditor`) and audio<->UI [`Bridge`] / [`TypedBridge`].

use moose_params::ParamIndex;
use std::sync::{
    Arc, Mutex, MutexGuard, PoisonError, TryLockError,
    atomic::{AtomicBool, AtomicU32, Ordering},
};
use std::time::{Duration, Instant};
use std::{cell::RefCell, panic::AssertUnwindSafe, rc::Rc};

use crate::diagnostics;
use crate::gpu_encode::{Fallback, GpuSceneEncoder};
use crate::guard::CallbackGuard;
use morf_hal_native::resilience::{
    CrashSentinel, DriverFingerprint, FileSentinelStore, MemSentinelStore, PresentationPath,
    PresentationPolicy, ProbeError, SentinelStore,
};
use morf_hal_native::{
    AdapterFilter, AtlasFormat, AtlasTextureDesc, AtlasTextureId, AtlasUploadDesc, AtlasUploadRect,
    BlendMode, FfiError, FrameDamage, GpuFrame, GpuPresenter, GpuSubmitError, NativeSurface,
    glyph_curve_uploads, ramp_atlas_uploads,
};
pub use morf_hal_native::{
    ComputeAccess, ComputeBinding, ComputeBindingDesc, ComputeBindingKind, ComputeBufferDesc,
    ComputeBufferId, ComputeBufferUpload, ComputeCapability, ComputeDispatch, ComputeOp,
    ComputePipelineDesc, ComputePipelineId, ComputeReceipt, GpuActiveBackend, GpuSubmitReceipt,
    PresentConfig,
};

use morf::{
    Button, Buttons, Color, Edit, FileDrag, Input, Key, Look, Mods, PointerInput, Size, Ui, Vec2,
    host::{Driver, View},
    renderer::{Pixmap, SoftwareRenderer},
};
use morf_os::dnd::{DragCoordinator, DropData, InboundDropEvent};
use morf_os::{
    Backdrop, UserIntent, clamp_size_to_bounds,
    native_window::{
        NativeEvent, NativeKey, NativeMods, NativeWindow, ParentWindow, RawSurfaceHandle,
        WakeHandle, WindowError, WindowOpenOptions,
    },
};

fn lock_unpoison<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}
fn try_lock_unpoison<T>(m: &Mutex<T>) -> Option<MutexGuard<'_, T>> {
    match m.try_lock() {
        Ok(g) => Some(g),
        Err(TryLockError::Poisoned(e)) => Some(e.into_inner()),
        Err(TryLockError::WouldBlock) => None,
    }
}
fn physical_dim(logical: u32, scale: f64) -> u32 {
    ((logical as f64) * scale).round().max(1.0) as u32
}
fn logical_dim(phys: u32, scale: f64) -> u32 {
    ((phys as f64) / scale).round().max(1.0) as u32
}
fn clamp_scale(scale: f64, fallback: f64) -> f64 {
    if scale.is_finite() && scale > 0.0 {
        scale.clamp(0.25, 8.0)
    } else {
        fallback
    }
}

#[derive(Debug)]
struct BridgeInner {
    params: Box<[AtomicU32]>,
    meters: Box<[AtomicU32]>,
    dirty: AtomicBool,
    wake: Mutex<Option<WakeHandle>>,
}

/// Lock-free `Arc`-backed audio<->UI parameter and meter bridge.
#[derive(Debug, Clone)]
pub struct Bridge(Arc<BridgeInner>);

impl Bridge {
    #[must_use]
    pub fn new(param_count: usize, meter_count: usize) -> Self {
        let zeros = |n| {
            (0..n)
                .map(|_| AtomicU32::new(0))
                .collect::<Vec<_>>()
                .into_boxed_slice()
        };
        Self(Arc::new(BridgeInner {
            params: zeros(param_count),
            meters: zeros(meter_count),
            dirty: AtomicBool::new(false),
            wake: Mutex::new(None),
        }))
    }

    /// Attaches an OS event-loop [`WakeHandle`] signaled whenever a parameter or meter changes.
    pub fn attach_wake(&self, handle: WakeHandle) {
        *lock_unpoison(&self.0.wake) = Some(handle);
        if self.0.dirty.load(Ordering::Acquire) {
            self.signal_wake();
        }
    }

    fn signal_wake(&self) {
        if let Some(guard) = try_lock_unpoison(&self.0.wake)
            && let Some(handle) = guard.as_ref()
        {
            handle.wake();
        }
    }

    fn store_slot(&self, slots: &[AtomicU32], idx: usize, val: f32) -> bool {
        if !val.is_finite() {
            return false;
        }
        let bits = (if val == 0.0 { 0.0 } else { val }).to_bits();
        if let Some(slot) = slots.get(idx)
            && slot.load(Ordering::Relaxed) != bits
            && slot.swap(bits, Ordering::AcqRel) != bits
        {
            self.0.dirty.store(true, Ordering::Release);
            self.signal_wake();
            return true;
        }
        false
    }

    pub fn set_param(&self, idx: usize, val: f32) {
        let _ = self.store_slot(&self.0.params, idx, val);
    }
    fn set_param_if_changed(&self, idx: usize, val: f32) -> bool {
        self.store_slot(&self.0.params, idx, val)
    }
    #[must_use]
    pub fn get_param(&self, idx: usize) -> f32 {
        self.0
            .params
            .get(idx)
            .map_or(0.0, |s| f32::from_bits(s.load(Ordering::Acquire)))
    }
    pub fn push_meter(&self, idx: usize, val: f32) {
        let _ = self.store_slot(&self.0.meters, idx, val);
    }
    #[must_use]
    pub fn read_meter(&self, idx: usize) -> f32 {
        self.0
            .meters
            .get(idx)
            .map_or(0.0, |s| f32::from_bits(s.load(Ordering::Acquire)))
    }
    #[must_use]
    pub fn take_dirty(&self) -> bool {
        self.0.dirty.swap(false, Ordering::AcqRel)
    }
}

/// DAW automation edit bracket emitted from the UI thread to the plugin host.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum ParamEdit<P> {
    Begin(P),
    Set(P, f32),
    End(P),
}

#[derive(Debug)]
struct EditState<P> {
    queue: Vec<ParamEdit<P>>,
    active: Vec<P>,
}

/// Typed, `Clone` + `Send + Sync` audio<->UI bridge with lock-free atomic parameter/meter
/// slots and a mutex-guarded DAW automation edit queue (use [`Self::try_drain_edits`] on
/// real-time audio threads to avoid blocking).
#[derive(Debug)]
pub struct TypedBridge<P: ParamIndex> {
    bridge: Bridge,
    edits: Arc<Mutex<EditState<P>>>,
}

impl<P: ParamIndex> Clone for TypedBridge<P> {
    fn clone(&self) -> Self {
        Self {
            bridge: self.bridge.clone(),
            edits: Arc::clone(&self.edits),
        }
    }
}

impl<P: ParamIndex> TypedBridge<P> {
    #[must_use]
    pub fn new(meter_count: usize) -> Self {
        Self {
            bridge: Bridge::new(P::COUNT, meter_count),
            edits: Arc::new(Mutex::new(EditState {
                queue: Vec::new(),
                active: Vec::new(),
            })),
        }
    }
    pub fn attach_wake(&self, handle: WakeHandle) {
        self.bridge.attach_wake(handle);
    }
    fn lock_edits(&self) -> MutexGuard<'_, EditState<P>> {
        lock_unpoison(&self.edits)
    }

    /// Begins a DAW automation gesture bracket for `param` if not already active.
    pub fn begin_edit(&self, param: P) {
        let mut state = self.lock_edits();
        if !state.active.contains(&param) {
            state.active.push(param);
            state.queue.push(ParamEdit::Begin(param));
        }
    }

    /// Updates the atomic parameter slot from the UI and emits `ParamEdit::Set(param, val)`
    /// only if `val` is finite and changed (with `-0.0` canonicalized to `0.0`).
    pub fn set_param(&self, param: P, val: f32) {
        if !val.is_finite() {
            return;
        }
        let canon = if val == 0.0 { 0.0 } else { val };
        if self.bridge.set_param_if_changed(param.index(), canon) {
            self.lock_edits().queue.push(ParamEdit::Set(param, canon));
        }
    }

    /// Ends an active DAW automation gesture bracket for `param`.
    pub fn end_edit(&self, param: P) {
        let mut state = self.lock_edits();
        if let Some(pos) = state.active.iter().position(|p| *p == param) {
            state.active.swap_remove(pos);
            state.queue.push(ParamEdit::End(param));
        }
    }

    #[must_use]
    pub fn get_param(&self, param: P) -> f32 {
        self.bridge.get_param(param.index())
    }
    /// Updates the atomic parameter slot and dirty flag from the host/audio thread
    /// without echoing back into the UI->host edit queue.
    pub fn set_from_host(&self, param: P, val: f32) {
        self.bridge.set_param(param.index(), val);
    }
    pub fn push_meter(&self, idx: usize, val: f32) {
        self.bridge.push_meter(idx, val);
    }
    #[must_use]
    pub fn read_meter(&self, idx: usize) -> f32 {
        self.bridge.read_meter(idx)
    }
    #[must_use]
    pub fn take_dirty(&self) -> bool {
        self.bridge.take_dirty()
    }
    /// Drains all pending UI->host automation edits into `out` (blocking if contended).
    pub fn drain_edits(&self, out: &mut Vec<ParamEdit<P>>) {
        out.append(&mut self.lock_edits().queue);
    }

    /// Non-blocking variant of [`Self::drain_edits`] for real-time audio thread polling.
    /// Returns `true` if the queue lock was acquired, or `false` if contended.
    pub fn try_drain_edits(&self, out: &mut Vec<ParamEdit<P>>) -> bool {
        try_lock_unpoison(&self.edits).is_some_and(|mut state| {
            out.append(&mut state.queue);
            true
        })
    }

    /// Emits `ParamEdit::End(p)` for every open `Begin(p)` so DAW automation never hangs on close.
    pub fn cancel_active_edits(&self) {
        let mut state = self.lock_edits();
        let EditState { queue, active } = &mut *state;
        queue.extend(active.drain(..).map(ParamEdit::End));
    }
}

/// Frames the GPU did not draw (the CPU pixmap was presented instead), by reason.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct FallbackCounts {
    /// The encoder met a command it cannot draw, indexed by [`Fallback::index`].
    pub encode: [u64; Fallback::ALL.len()],
    /// `submit_frame` returned an error.
    pub submit_failed: u64,
    /// The frame was submitted to a backend with no GPU (the parallel CPU executor).
    pub not_dispatched: u64,
    /// A real OS window failed to attach a GPU swapchain/surface and fell back to CPU presentation.
    pub surface_attach_failed: u64,
    /// A GPU compute dispatch/validation failed and fell back to CPU presentation.
    pub compute_failed: u64,
}

impl FallbackCounts {
    #[must_use]
    pub fn total(&self) -> u64 {
        self.encode.iter().sum::<u64>()
            + self.submit_failed
            + self.not_dispatched
            + self.surface_attach_failed
            + self.compute_failed
    }
}

/// Resolved VRAM shelf-atlas location of a GPU-managed [`morf::Image`] inside [`AtlasTextureId::IMAGES`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ImageAtlasSlot {
    /// Atlas texture holding the image (always [`AtlasTextureId::IMAGES`]).
    pub atlas: AtlasTextureId,
    /// `[x, y]` texel origin of the image inside `atlas`.
    pub origin: [u32; 2],
    /// Full `[width, height]` of the image in texels.
    pub size: [u32; 2],
}

type ImageDispatchBuilder = Box<dyn FnOnce(ImageAtlasSlot) -> Result<ComputeDispatch, String>>;

enum PendingComputeOp {
    Direct(ComputeOp),
    ImageDispatch {
        image_id: u64,
        image_size: [u32; 2],
        build: ImageDispatchBuilder,
    },
}

impl std::fmt::Debug for PendingComputeOp {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Direct(op) => f.debug_tuple("Direct").field(op).finish(),
            Self::ImageDispatch {
                image_id,
                image_size,
                ..
            } => f
                .debug_struct("ImageDispatch")
                .field("image_id", image_id)
                .field("image_size", image_size)
                .finish_non_exhaustive(),
        }
    }
}

impl PendingComputeOp {
    const fn target_image(&self) -> Option<(u64, [u32; 2])> {
        match self {
            Self::Direct(_) => None,
            Self::ImageDispatch {
                image_id,
                image_size,
                ..
            } => Some((*image_id, *image_size)),
        }
    }
}

#[derive(Debug, Default)]
struct GpuComputeState {
    capability: ComputeCapability,
    available: bool,
    atlas_epoch: u64,
    dispatch_count: u64,
    upload_bytes: u64,
    buffer_upload_bytes: std::collections::BTreeMap<ComputeBufferId, u64>,
    failure_count: u64,
    last_receipt: Option<ComputeReceipt>,
    last_error: Option<String>,
    pending: Vec<PendingComputeOp>,
}

/// Editor-thread (`!Send`) handle allowing a [`View`] to query GPU compute availability, register
/// pipelines/buffers, and submit zero-readback VRAM compute passes executed by [`MorfEditor`] before
/// frame submission.
#[derive(Debug, Clone)]
pub struct GpuComputeHandle(Rc<RefCell<GpuComputeState>>);

impl Default for GpuComputeHandle {
    fn default() -> Self {
        Self::new_unavailable()
    }
}

impl GpuComputeHandle {
    /// Creates an unavailable handle (simulates CPU/Metal/D3D12 fallback in headless tests).
    #[must_use]
    pub fn new_unavailable() -> Self {
        Self(Rc::new(RefCell::new(GpuComputeState::default())))
    }

    /// Whether generic zero-readback GPU compute is active on this editor's GPU present target.
    #[must_use]
    pub fn is_available(&self) -> bool {
        self.0.borrow().available
    }

    /// Hardware compute capability reported by the active [`GpuPresenter`].
    #[must_use]
    pub fn capability(&self) -> ComputeCapability {
        self.0.borrow().capability
    }

    /// Monotonic counter incremented whenever `AtlasTextureId::IMAGES` resets (signals VRAM re-fill).
    #[must_use]
    pub fn atlas_epoch(&self) -> u64 {
        self.0.borrow().atlas_epoch
    }

    /// Total number of hardware compute dispatches completed through this handle.
    #[must_use]
    pub fn dispatch_count(&self) -> u64 {
        self.0.borrow().dispatch_count
    }

    /// Total number of bytes uploaded across all compute storage buffers.
    #[must_use]
    pub fn upload_bytes(&self) -> u64 {
        self.0.borrow().upload_bytes
    }

    /// Total number of bytes uploaded to one specific [`ComputeBufferId`].
    #[must_use]
    pub fn buffer_upload_bytes(&self, id: ComputeBufferId) -> u64 {
        self.0
            .borrow()
            .buffer_upload_bytes
            .get(&id)
            .copied()
            .unwrap_or(0)
    }

    /// Total number of hardware compute dispatches that failed (never silently dropped).
    #[must_use]
    pub fn failure_count(&self) -> u64 {
        self.0.borrow().failure_count
    }

    /// Telemetry receipt from the most recent completed hardware compute dispatch.
    #[must_use]
    pub fn last_receipt(&self) -> Option<ComputeReceipt> {
        self.0.borrow().last_receipt
    }

    /// Most recent compute dispatch/validation error message, if any.
    #[must_use]
    pub fn last_error(&self) -> Option<String> {
        self.0.borrow().last_error.clone()
    }

    /// Queues a generic [`ComputeOp`] (pipeline registration, buffer creation, buffer upload, or
    /// off-atlas dispatch) to execute in exact FIFO order inside the next GPU frame command buffer.
    pub fn queue_compute_op(&self, op: ComputeOp) {
        self.0
            .borrow_mut()
            .pending
            .push(PendingComputeOp::Direct(op));
    }

    /// Queues a zero-readback GPU compute dispatch targeting a [`morf::Image`]'s VRAM shelf slot inside
    /// [`AtlasTextureId::IMAGES`].
    ///
    /// [`MorfEditor`] pins the image as GPU-managed, unions its screen rect into `FrameDamage`, resolves
    /// its dynamic shelf-atlas [`ImageAtlasSlot`] after encoding, and invokes `build` to produce the final
    /// [`ComputeDispatch`] with atlas-offset push constants.
    pub fn queue_image_dispatch(
        &self,
        image_id: u64,
        image_size: [u32; 2],
        build: impl FnOnce(ImageAtlasSlot) -> Result<ComputeDispatch, String> + 'static,
    ) {
        self.0
            .borrow_mut()
            .pending
            .push(PendingComputeOp::ImageDispatch {
                image_id,
                image_size,
                build: Box::new(build),
            });
    }

    fn sync_status(&self, capability: ComputeCapability, available: bool, atlas_epoch: u64) {
        let mut s = self.0.borrow_mut();
        s.capability = capability;
        s.available = available;
        s.atlas_epoch = atlas_epoch;
    }

    fn drain_pending(&self) -> Vec<PendingComputeOp> {
        std::mem::take(&mut self.0.borrow_mut().pending)
    }

    fn record_receipt(&self, receipt: ComputeReceipt) {
        let mut s = self.0.borrow_mut();
        s.dispatch_count = s.dispatch_count.wrapping_add(1);
        s.last_receipt = Some(receipt);
        s.last_error = None;
    }

    fn record_upload_bytes(&self, uploads: &[(ComputeBufferId, u64)]) {
        if uploads.is_empty() {
            return;
        }
        let mut s = self.0.borrow_mut();
        for &(id, bytes) in uploads {
            if bytes == 0 {
                continue;
            }
            s.upload_bytes = s.upload_bytes.wrapping_add(bytes);
            let entry = s.buffer_upload_bytes.entry(id).or_insert(0);
            *entry = entry.wrapping_add(bytes);
        }
        s.last_error = None;
    }

    fn record_failure(&self, err: String) {
        let mut s = self.0.borrow_mut();
        s.failure_count = s.failure_count.wrapping_add(1);
        s.last_error = Some(err);
    }
}

/// Why the editor is currently presenting from the CPU pixmap instead of the GPU.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum FallbackCause {
    Encode(Fallback),
    SubmitFailed,
    NotDispatched,
}

/// GPU presentation state machine replacing a bare `gpu_stale: bool` so persistent encode fallbacks
/// or transient submit errors never trigger per-frame GPU re-encode / staging storms.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum GpuState {
    /// Last frame was presented on the GPU; incremental tile damage is valid.
    Active,
    /// Next GPU frame must be full (initial frame, resize recovery, or forced re-present).
    NeedsFull,
    /// Presenting on CPU until the offending scene subset changes (`Encode`) or backoff expires.
    CpuFallback {
        cause: FallbackCause,
        fingerprint: u64,
        retry_in: u32,
        backoff: u32,
    },
}

impl GpuState {
    const fn is_active(self) -> bool {
        matches!(self, Self::Active)
    }
    const fn next_backoff(prev: u32) -> u32 {
        if prev == 0 {
            30
        } else {
            let n = prev.saturating_mul(2);
            if n > 240 { 240 } else { n }
        }
    }
}

const fn mix_u64(h: u64, v: u64) -> u64 {
    (h ^ v).wrapping_mul(0x1000_0000_01b3)
}

fn fallback_fingerprint(scene: &morf::ResolvedScene, why: Fallback) -> u64 {
    let mut h = 0xcbf2_9ce4_8422_2325u64 ^ (why.index() as u64);
    match why {
        Fallback::BlendMode => {
            for cmd in &scene.commands {
                if let morf::PaintCmd::SetBlend(m) = cmd
                    && !m.gpu_supported()
                {
                    h = mix_u64(h, u64::from(*m as u8));
                }
            }
        }
        Fallback::Images => {
            fn hash_img(mut h: u64, image: &morf::Image, nine_slice: bool, tag: u64) -> u64 {
                let t = image.texels();
                let [w, h_px] = t.size();
                h = mix_u64(h, t.id() ^ tag);
                h = mix_u64(h, (u64::from(w) << 32) | u64::from(h_px));
                mix_u64(h, u64::from(nine_slice))
            }
            fn hash_draw(mut h: u64, draw: &morf::geometry::vector::Draw) -> u64 {
                use morf::geometry::vector::Draw;
                match draw {
                    Draw::Image { image, style, .. } => {
                        hash_img(h, image, style.nine_slice.is_some(), 0x9e37_79b9_7f4a_7c15)
                    }
                    Draw::Clip { ops, .. }
                    | Draw::ClipRounded { ops, .. }
                    | Draw::ClipPath { ops, .. } => {
                        for op in ops {
                            h = hash_draw(h, op);
                        }
                        h
                    }
                    _ => h,
                }
            }
            for cmd in &scene.commands {
                match cmd {
                    morf::PaintCmd::Image { image, style, .. } => {
                        h = hash_img(h, image, style.nine_slice.is_some(), 0);
                    }
                    morf::PaintCmd::Shader {
                        shader,
                        image: Some(image),
                        ..
                    } if shader.extended => {
                        h = hash_img(h, image, false, 0x517c_c1b7_2722_0a95);
                    }
                    morf::PaintCmd::Draw(draw) => {
                        h = hash_draw(h, draw);
                    }
                    morf::PaintCmd::Draws { draws, .. } => {
                        for draw in draws.iter() {
                            h = hash_draw(h, draw);
                        }
                    }
                    _ => {}
                }
            }
        }
        Fallback::ShaderData => {
            for cmd in &scene.commands {
                if let morf::PaintCmd::Shader {
                    shader,
                    data: Some(d),
                    ..
                } = cmd
                    && shader.extended
                {
                    let [w, h_px] = d.size();
                    h = mix_u64(h, d.id());
                    h = mix_u64(h, (u64::from(w) << 32) | u64::from(h_px));
                }
            }
        }
        Fallback::Shaders => {
            for cmd in &scene.commands {
                if let morf::PaintCmd::Shader { shader, .. } = cmd {
                    h = mix_u64(h, shader.id);
                }
            }
        }
        Fallback::GlyphCurves => {
            for cmd in &scene.commands {
                if let morf::PaintCmd::Text {
                    text,
                    font: Some(face),
                    weight,
                    axes,
                    ..
                } = cmd
                {
                    h = mix_u64(h, face.content_hash());
                    h = mix_u64(h, u64::from(*weight));
                    for (tag, val) in axes {
                        h = mix_u64(
                            h,
                            (u64::from(u32::from_le_bytes(*tag)) << 32) | u64::from(val.to_bits()),
                        );
                    }
                    for &b in text.as_bytes() {
                        h = mix_u64(h, u64::from(b));
                    }
                }
            }
        }
    }
    h
}

/// Complete drop-in MORF plugin editor owning window, driver, software renderer, and pixel buffer.
/// The host's XKB key forwarding, as [`MorfEditor::on_passed_xkb_key`] set it.
struct XkbForward(Box<dyn FnMut([u32; 3], bool)>);
impl std::fmt::Debug for XkbForward {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("XkbForward")
    }
}

/// Callback invoked when an unsolicited OS [`NativeEvent::ScaleChanged`] (`host_scale_override.is_none()`)
/// updates the window's scale while keeping logical `(width, height)`.
struct HostScaleChanged(Box<dyn FnMut(f64, (u32, u32))>);
impl std::fmt::Debug for HostScaleChanged {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("HostScaleChanged")
    }
}

#[derive(Debug)]
pub struct MorfEditor<V: View> {
    /// Boxed: `Ui` is ~11 KB, and editors move through `Result`s and thread closures by value.
    window: NativeWindow,
    driver: Box<Driver<V>>,
    renderer: SoftwareRenderer,
    pixmap: Pixmap,
    guard: CallbackGuard,
    gpu: GpuPresenter,
    gpu_encoder: GpuSceneEncoder,
    compute: GpuComputeHandle,
    ramp_staging: Vec<u8>,
    curve_staging: Vec<u8>,
    last_gpu_receipt: Option<GpuSubmitReceipt>,
    fallbacks: FallbackCounts,
    gpu_surface_attached: bool,
    /// True after detaching a live Win32 swapchain for a non-fatal CPU fallback so GPU retry re-attaches it.
    gpu_surface_needs_reattach: bool,
    /// Number of consecutive surface re-attach attempts since the last hardware-dispatched GPU frame.
    gpu_reattach_attempts: u8,
    /// When `true` (`MORF_FORCE_CPU=1`, tripped crash sentinel, or unrecoverable atlas failure),
    /// presentation stays on CPU without attempting GPU dispatches.
    gpu_force_cpu: bool,
    /// A present config without a surface: the offscreen present image is the frame, as a swapchain image is.
    gpu_offscreen: bool,
    /// GPU presentation state (active incremental, needs full frame, or CPU fallback with fingerprint/backoff gate).
    gpu_state: GpuState,
    #[cfg(test)]
    allow_cpu_fallback: bool,
    /// Re-present the whole frame on the GPU (an `Expose` while the swapchain owns the window).
    gpu_force_full: bool,
    /// Whether the last hardware-dispatched GPU frame used effects (layers, backdrops, shaders, or non-SrcOver blend).
    /// Transitions between `false` and `true` switch between direct LDR and RGBA16F targets and need `FrameDamage::Full`.
    last_gpu_had_effects: bool,
    eff_scale: f32,
    events: Vec<NativeEvent>,
    frame_edits: Vec<(morf::Id, Edit)>,
    input: morf::InputState,
    keyboard_focused: bool,
    self_releasing_focus: bool,
    /// The keys the editor keeps, as last published to the window.
    key_claims: morf_os::KeyClaims,
    /// Hands a Wayland key the editor passed to the host's XKB key forwarding: `[keycode, keysym, mods]`, pressed.
    xkb_forward: Option<XkbForward>,
    /// Notifies an embedding DAW host when unsolicited OS DPI changes (`host_scale_override.is_none()`).
    host_scale_changed: Option<HostScaleChanged>,
    last_animating: bool,
    close_requested: bool,
    width: u32,
    height: u32,
    phys_width: u32,
    phys_height: u32,
    declared_min: (u32, u32),
    max_size: Option<(u32, u32)>,
    scale: f64,
    host_scale_override: Option<f64>,
    backdrop: Backdrop,
    pending_intent: Rc<RefCell<Option<UserIntent>>>,
    /// Inbound OS file-drop session state (enter payload and last hover position).
    dnd: DragCoordinator,
    pace: ResizePace,
    diag_session: Option<moose_core::diagnostics::SessionHandle>,
    first_frame_reported: bool,
    #[cfg(feature = "hot-reload")]
    hot_reload: ShaderHotReloader,
}

/// Debug-only on-frame shader file watcher: checks mtimes of `shader!(file = ...)` paths on frames the editor
/// already draws (zero polling threads or extra wake-ups), recompiles with `morf-shade-compiler`, swaps the GPU
/// SPIR-V id/words, and points the CPU route at the IR interpreter. A compile error keeps the last good shader.
#[cfg(feature = "hot-reload")]
#[derive(Debug, Default)]
pub struct ShaderHotReloader {
    entries: Vec<WatchEntry>,
    seen_ids: Vec<u64>,
}

#[cfg(feature = "hot-reload")]
#[derive(Debug)]
struct WatchEntry {
    base_id: u64,
    path: &'static str,
    mtime: Option<std::time::SystemTime>,
    len: u64,
    generation: u64,
    active: Option<CompiledShader>,
    last_error: Option<String>,
}

#[cfg(feature = "hot-reload")]
#[derive(Debug)]
struct CompiledShader {
    id: u64,
    spirv: Vec<u32>,
    msl: String,
    hlsl: String,
    reads_time: bool,
}

#[cfg(feature = "hot-reload")]
impl ShaderHotReloader {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    fn compile_entry(
        shader: &morf::ShaderDesc,
        path: &str,
        generation: u64,
    ) -> Result<(CompiledShader, morf::ShaderCpuOverride), String> {
        let src = std::fs::read_to_string(path).map_err(|e| format!("{path}: {e}"))?;
        let module = morf_shade_compiler::compile(&src).map_err(|e| format!("{path}: {e}"))?;
        let layout_ok = module.params.len() == shader.params.len()
            && module.params.iter().zip(shader.params).all(|(w, r)| {
                w.name == r.name && w.offset == r.offset && w.ty.n() == r.len as usize
            });
        if !layout_ok {
            return Err(format!(
                "{path}: `struct Params` no longer matches the compiled Rust struct"
            ));
        }
        if module.uses_extended_header() != shader.extended {
            return Err("hot-reload changed extended header layout (Pointer/Radii/Resources); recompile required".into());
        }
        let (spirv, msl, hlsl, reads_time) = (
            morf_shade_compiler::spirv(&module),
            morf_shade_compiler::msl(&module),
            morf_shade_compiler::hlsl(&module),
            module.reads_time,
        );
        let mix = shader.id ^ generation.wrapping_mul(0x9e37_79b9_7f4a_7c15);
        let id = if mix == shader.id { mix ^ 1 } else { mix };
        let ir = Arc::new(module);
        let cpu = morf::ShaderCpuOverride::new(move |inp, params| {
            let ext = morf_shade_compiler::ExtendedInputs {
                base: morf_shade_compiler::Inputs {
                    local: inp.local,
                    size: inp.size,
                    uv: inp.uv,
                    sdf: inp.sdf,
                    coverage: inp.coverage,
                    time: inp.time,
                    scale: inp.scale,
                },
                pointer: inp.pointer,
                hovered: inp.hovered,
                radii: inp.radii,
            };
            let res = morf_shade_compiler::SampleResources {
                data: inp.data,
                data_size: inp.data_size,
                image: inp.image,
                image_size: inp.image_size,
                ramp: inp.ramp,
            };
            morf_shade_compiler::interpret_extended(&ir, &ext, &res, params)
        });
        Ok((
            CompiledShader {
                id,
                spirv,
                msl,
                hlsl,
                reads_time,
            },
            cpu,
        ))
    }

    /// Checks file mtimes for every file-backed `PaintCmd::Shader` in `scene` once per drawn frame. Returns `true`
    /// if at least one shader compiled and swapped (caller should force a full GPU frame).
    pub fn poll_scene(
        &mut self,
        scene: &morf::ResolvedScene,
        renderer: &mut SoftwareRenderer,
    ) -> bool {
        self.seen_ids.clear();
        let mut reloaded = false;
        for cmd in &scene.commands {
            let morf::PaintCmd::Shader { shader, .. } = cmd else {
                continue;
            };
            let Some(path) = shader.source_path else {
                continue;
            };
            if self.seen_ids.contains(&shader.id) {
                continue;
            }
            self.seen_ids.push(shader.id);
            let Ok(meta) = std::fs::metadata(path) else {
                continue;
            };
            let stamp = (meta.modified().ok(), meta.len());
            let Some(entry) = self.entries.iter_mut().find(|e| e.base_id == shader.id) else {
                self.entries.push(WatchEntry {
                    base_id: shader.id,
                    path,
                    mtime: stamp.0,
                    len: stamp.1,
                    generation: 0,
                    active: None,
                    last_error: None,
                });
                continue;
            };
            if (entry.mtime, entry.len) == stamp {
                continue;
            }
            (entry.mtime, entry.len) = stamp;
            let next_gen = entry.generation.wrapping_add(1).max(1);
            match Self::compile_entry(shader, entry.path, next_gen) {
                Ok((compiled, cpu)) => {
                    entry.generation = next_gen;
                    renderer.set_shader_override(shader.id, cpu);
                    entry.active = Some(compiled);
                    entry.last_error = None;
                    reloaded = true;
                }
                Err(msg) => {
                    eprintln!("morf hot-reload `{}`: {msg}", shader.name);
                    entry.last_error = Some(msg);
                }
            }
        }
        reloaded
    }

    fn entry(&self, base_id: u64) -> Option<&WatchEntry> {
        self.entries.iter().find(|e| e.base_id == base_id)
    }

    /// Maps a base [`morf_hal_native::GpuShader`] to the hot-reloaded SPIR-V/MSL/HLSL if active.
    #[must_use]
    pub fn resolve_gpu<'a>(
        &'a self,
        base: morf_hal_native::GpuShader<'a>,
    ) -> morf_hal_native::GpuShader<'a> {
        self.entry(base.id)
            .and_then(|e| e.active.as_ref())
            .map_or(base, |a| morf_hal_native::GpuShader {
                id: a.id,
                spirv: &a.spirv,
                msl: &a.msl,
                hlsl: &a.hlsl,
            })
    }

    /// Resolves a whole encoder shader table against active hot-reload overrides.
    #[must_use]
    pub fn resolve_gpu_list<'a>(
        &'a self,
        base: &[morf_hal_native::GpuShader<'a>],
    ) -> Vec<morf_hal_native::GpuShader<'a>> {
        base.iter().map(|&sh| self.resolve_gpu(sh)).collect()
    }

    /// Most recent compile/IO error for `base_id`, cleared once a valid edit compiles.
    #[must_use]
    pub fn last_error(&self, base_id: u64) -> Option<&str> {
        self.entry(base_id).and_then(|e| e.last_error.as_deref())
    }

    /// Number of successful hot reloads applied to `base_id` (0 before the first valid edit).
    #[must_use]
    pub fn generation(&self, base_id: u64) -> u64 {
        self.entry(base_id).map_or(0, |e| e.generation)
    }

    #[must_use]
    fn any_reads_time(&self, scene: &morf::ResolvedScene) -> bool {
        scene.commands.iter().any(|c| matches!(c, morf::PaintCmd::Shader { shader, .. } if self.entry(shader.id).and_then(|e| e.active.as_ref()).is_some_and(|a| a.reads_time)))
    }
}

/// At most one frame per refresh interval for a window whose size moved. The size is applied when it arrives; a
/// resize inside the interval after the last resize frame waits for the interval to close, and that frame draws
/// whatever size the window has by then. Ported from zgui (Apache-2.0, `crates/zgui-runtime/src/window/resize.rs`
/// `ResizePace`).
#[derive(Clone, Copy, Debug, Default)]
struct ResizePace {
    /// Seconds of `tick` time.
    clock: f64,
    /// When the last frame that drew a new size began.
    answered: Option<f64>,
    owed: bool,
    /// `dt` and exposes of the frames a resize deferred, handed to the frame that runs.
    deferred_dt: f64,
    deferred_expose: bool,
}

impl ResizePace {
    fn too_soon(&self, interval: f64) -> bool {
        self.owed
            && self
                .answered
                .is_some_and(|last| self.clock - last < interval - 1e-6)
    }

    /// Records a frame for the current size. A frame within a quarter interval of its deadline is stamped at the
    /// deadline, so the loop's wake latency does not push every later deadline back.
    fn answered(&mut self, interval: f64) {
        if !std::mem::take(&mut self.owed) {
            return;
        }
        let due = self.answered.map(|last| last + interval);
        self.answered = Some(
            due.filter(|&d| self.clock >= d && self.clock - d < interval / 4.0)
                .unwrap_or(self.clock),
        );
    }
}

impl<V: View> Drop for MorfEditor<V> {
    fn drop(&mut self) {
        self.gpu.detach_surface();
        self.driver.cancel();
    }
}

static GPU_PROBE_LOCK: Mutex<()> = Mutex::new(());

/// Epoch suffix baked into the crash-sentinel fingerprint so previously poisoned sentinel files
/// from older buggy builds never permanently brick GPU rendering after an update.
const SENTINEL_FINGERPRINT_EPOCH: &str = "v2";

/// Named Win32 mutex serializing GPU crash-sentinel probes across distinct plugin DLLs inside the
/// same DAW host process (and user session) so concurrent plugins never falsely trip each other.
const GPU_PROBE_OS_MUTEX: &str = "Local\\MatariMorfGpuProbeMutex";
const GPU_PROBE_OS_MUTEX_TIMEOUT_MS: u32 = 10_000;

/// Maximum consecutive surface re-attach attempts after transient `FfiError::Backend(_)` errors
/// before permanently staying on CPU presentation.
const MAX_GPU_REATTACH_ATTEMPTS: u8 = 3;

const FORCE_CPU_FILTER: AdapterFilter = AdapterFilter {
    prefer_discrete: false,
    min_vram_bytes: u64::MAX,
    allow_virtual_gpu: false,
};

fn platform_driver_fingerprint() -> (&'static str, DriverFingerprint) {
    let backend = if cfg!(target_os = "linux") {
        "vulkan"
    } else if cfg!(target_os = "macos") {
        "metal"
    } else if cfg!(target_os = "windows") {
        "d3d11"
    } else {
        "cpu"
    };
    let fp = DriverFingerprint {
        backend: backend.to_owned(),
        vendor_id: 0,
        device_id: 0,
        driver_version: format!(
            "{}-{}-{SENTINEL_FINGERPRINT_EPOCH}",
            std::env::consts::OS,
            std::env::consts::ARCH
        ),
    };
    (backend, fp)
}

fn register_default_atlases(
    gpu: &mut GpuPresenter,
) -> Result<u32, (AtlasTextureId, FfiError)> {
    let images_storage = gpu.supports_compute();
    for side in [crate::images::IMAGE_TEXTURE_SIDE, 4096] {
        let descs = [
            AtlasTextureDesc::images(AtlasTextureId::IMAGES, side)
                .with_storage(images_storage),
            AtlasTextureDesc::glyph_curves(AtlasTextureId::GLYPH_CURVES),
            AtlasTextureDesc::color_ramp(AtlasTextureId::COLOR_RAMP),
            AtlasTextureDesc::shader_data(
                AtlasTextureId::SHADER_DATA,
                crate::images::DATA_TEXTURE_SIDE,
            ),
        ];
        let mut fallback = None;
        for desc in descs {
            let id = desc.id;
            if let Err(err) = gpu.register_atlas(desc) {
                if id == AtlasTextureId::IMAGES && side > 4096 {
                    // Adapters only guaranteed to support 4096 can reject the
                    // 8192 atlas; retry the registry at the hardware limit
                    // instead of dropping the whole editor to CPU rendering.
                    fallback = Some(err);
                    break;
                }
                return Err((id, err));
            }
        }
        if fallback.is_none() {
            return Ok(side);
        }
    }
    Err((
        AtlasTextureId::IMAGES,
        FfiError::Backend("registered atlas exceeds device image limits".into()),
    ))
}

#[inline(never)]
fn record_gpu_probe_result(gpu: &GpuPresenter, fallback_driver_version: &str) {
    let caps = gpu.capabilities();
    let adapter = gpu.adapter_name();
    let driver_version = {
        let reported = gpu.adapter_driver_version();
        if reported.is_empty() {
            fallback_driver_version
        } else {
            reported
        }
    };
    let (vram_mb, shared_mb) = gpu.adapter_memory_mb();
    let (vendor_id, device_id) = gpu.adapter_pci_ids();
    let backend_label = format!("{:?} ({})", caps.backend, caps.device_name);
    moose_core::diagnostics::record_gpu_info(&backend_label, adapter, driver_version);
    moose_core::diagnostics::record_gpu_details(vram_mb, shared_mb, vendor_id, device_id);
    moose_core::diagnostics::record_milestone(
        moose_core::diagnostics::Milestone::GpuDeviceOk,
        &format!("{backend_label}: {adapter}"),
    );
}

fn init_gpu_with_sentinel<S: SentinelStore>(
    sentinel: &mut CrashSentinel<S>,
    force_cpu: bool,
    probe_fn: impl FnOnce() -> GpuPresenter,
) -> (GpuPresenter, bool) {
    let (backend, fp) = platform_driver_fingerprint();
    moose_core::diagnostics::record_milestone(
        moose_core::diagnostics::Milestone::GpuProbeEnter,
        backend,
    );
    if force_cpu {
        diagnostics::log_event(
            "info",
            "gpu.probe_skipped",
            &format!("{backend}: UserForcedSoftware"),
        );
        return (GpuPresenter::probe_with_filter(&FORCE_CPU_FILTER), true);
    }
    // Serialize BOTH `is_tripped` and `probe` across threads AND across sibling plugin DLLs
    // loaded in the same DAW process so concurrent probes never race on `.inflight`.
    let _in_proc_guard = lock_unpoison(&GPU_PROBE_LOCK);
    let _os_guard = morf_os::acquire_named_mutex(GPU_PROBE_OS_MUTEX, GPU_PROBE_OS_MUTEX_TIMEOUT_MS);
    let tripped = sentinel.is_tripped(&fp);
    match PresentationPolicy::select(force_cpu, true, tripped, backend) {
        PresentationPath::SoftwareCpuFallback(reason) => {
            diagnostics::log_event(
                "info",
                "gpu.probe_skipped",
                &format!("{backend}: {reason:?}"),
            );
            (GpuPresenter::probe_with_filter(&FORCE_CPU_FILTER), true)
        }
        PresentationPath::Hardware(_) => {
            let mut probe_opt = Some(probe_fn);
            let mut probed: Option<GpuPresenter> = None;
            match sentinel.probe(&fp, || {
                if let Some(f) = probe_opt.take() {
                    probed = Some(f());
                }
                Ok::<(), ()>(())
            }) {
                Ok(()) => {
                    let gpu = probed
                        .unwrap_or_else(|| GpuPresenter::probe_with_filter(&FORCE_CPU_FILTER));
                    diagnostics::log_event(
                        "info",
                        "gpu.probe_ok",
                        &format!(
                            "{:?} ({}): {}",
                            gpu.capabilities().backend,
                            gpu.capabilities().device_name,
                            gpu.adapter_name()
                        ),
                    );
                    (gpu, false)
                }
                Err(ProbeError::AlreadyTripped) => {
                    let detail = format!("{backend}: already tripped");
                    diagnostics::log_event("warn", "gpu.sentinel_tripped", &detail);
                    moose_core::diagnostics::record_gpu_failure("gpu.sentinel_tripped", &detail);
                    (GpuPresenter::probe_with_filter(&FORCE_CPU_FILTER), true)
                }
                Err(ProbeError::Panicked(msg)) => {
                    let detail = format!("{backend}: {msg}");
                    diagnostics::log_event("error", "gpu.probe_panicked", &detail);
                    moose_core::diagnostics::record_gpu_failure("gpu.probe_panicked", &detail);
                    eprintln!("morf GPU probe panicked ({backend}): {msg}");
                    (GpuPresenter::probe_with_filter(&FORCE_CPU_FILTER), true)
                }
                Err(ProbeError::StoreError(msg)) => {
                    diagnostics::log_event("warn", "gpu.sentinel_store_error", &msg);
                    let gpu = match (probed, probe_opt) {
                        (Some(gpu), _) => gpu,
                        (None, Some(f)) => f(),
                        (None, None) => GpuPresenter::probe_with_filter(&FORCE_CPU_FILTER),
                    };
                    (gpu, false)
                }
                Err(ProbeError::Failed(())) => {
                    (GpuPresenter::probe_with_filter(&FORCE_CPU_FILTER), true)
                }
            }
        }
    }
}

const fn to_native_surface(h: RawSurfaceHandle) -> NativeSurface {
    match h {
        RawSurfaceHandle::Xlib { display, window } => NativeSurface::Xlib { display, window },
        RawSurfaceHandle::Wayland { display, surface } => {
            NativeSurface::Wayland { display, surface }
        }
        RawSurfaceHandle::Metal { ns_view } => NativeSurface::Metal { ns_view },
        RawSurfaceHandle::Win32 { hinstance, hwnd } => NativeSurface::Win32 { hinstance, hwnd },
    }
}

/// Pure decision helper for the Wayland `wl_shm` protocol guard: returns `true` ONLY when a live
/// Wayland surface is still attached to a non-CPU GPU swapchain. Windows, macOS, X11, headless,
/// detached surfaces, and `ParallelCpu` backends must never suppress `present_cpu()`.
const fn should_skip_cpu_present_for_wayland(
    gpu_surface_attached: bool,
    backend: GpuActiveBackend,
    surface: Option<RawSurfaceHandle>,
) -> bool {
    gpu_surface_attached
        && !matches!(backend, GpuActiveBackend::ParallelCpu)
        && matches!(surface, Some(RawSurfaceHandle::Wayland { .. }))
}

impl<V: View> MorfEditor<V> {
    pub fn open(
        parent: ParentWindow,
        width: u32,
        height: u32,
        scale: f64,
        title: &str,
        view: V,
    ) -> Result<Self, WindowError> {
        Self::open_with_options(
            parent,
            width,
            height,
            scale,
            title,
            Backdrop::Opaque,
            WindowOpenOptions::default(),
            view,
        )
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "mirrors MorfEditor::open plus backdrop and WindowOpenOptions"
    )]
    pub fn open_with_options(
        parent: ParentWindow,
        width: u32,
        height: u32,
        scale: f64,
        title: &str,
        backdrop: Backdrop,
        mut options: WindowOpenOptions,
        view: V,
    ) -> Result<Self, WindowError> {
        if width == 0 || height == 0 {
            return Err(WindowError::InvalidDimensions);
        }
        if options.backdrop == Backdrop::Opaque && backdrop != Backdrop::Opaque {
            options.backdrop = backdrop;
        }
        let req_scale = clamp_scale(scale, 1.0);
        moose_core::diagnostics::record_milestone(
            moose_core::diagnostics::Milestone::WindowCreateEnter,
            &format!("{width}x{height}"),
        );
        let window = NativeWindow::open_with_options(
            parent,
            physical_dim(width, req_scale),
            physical_dim(height, req_scale),
            title,
            options,
        )?;
        let granted = window.granted_backdrop();
        moose_core::diagnostics::record_milestone(
            moose_core::diagnostics::Milestone::WindowCreateOk,
            &format!("{granted:?}"),
        );
        Self::from_window(window, width, height, scale, granted, view)
    }

    /// Wraps an already-opened [`NativeWindow`] (such as a nested Wayland or plugin top-level window).
    pub fn from_window(
        window: NativeWindow,
        width: u32,
        height: u32,
        scale: f64,
        backdrop: Backdrop,
        view: V,
    ) -> Result<Self, WindowError> {
        Self::from_window_with_compute(
            window,
            width,
            height,
            scale,
            backdrop,
            GpuComputeHandle::new_unavailable(),
            move |_| view,
        )
    }

    /// Wraps an already-opened [`NativeWindow`], syncing `compute` with the probed GPU backend BEFORE
    /// `build_view` executes so views inspecting `compute.is_available()` during construction see live status.
    pub fn from_window_with_compute(
        window: NativeWindow,
        width: u32,
        height: u32,
        scale: f64,
        backdrop: Backdrop,
        compute: GpuComputeHandle,
        build_view: impl FnOnce(&GpuComputeHandle) -> V,
    ) -> Result<Self, WindowError> {
        let host_override = window.host_scale_override();
        Self::from_window_with_compute_and_host_scale(
            window,
            width,
            height,
            scale,
            host_override,
            backdrop,
            compute,
            build_view,
        )
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "internal constructor forwarding optional host_scale_override alongside compute handle"
    )]
    pub(crate) fn from_window_with_compute_and_host_scale(
        window: NativeWindow,
        width: u32,
        height: u32,
        scale: f64,
        host_scale_override: Option<f64>,
        backdrop: Backdrop,
        compute: GpuComputeHandle,
        build_view: impl FnOnce(&GpuComputeHandle) -> V,
    ) -> Result<Self, WindowError> {
        let force_cpu = diagnostics::gpu_forced_cpu();
        if window.raw_surface_handle().is_some() {
            let mut sentinel =
                CrashSentinel::new(FileSentinelStore::new(diagnostics::sentinel_dir()));
            Self::from_window_with_sentinel(
                window,
                width,
                height,
                scale,
                host_scale_override,
                backdrop,
                compute,
                force_cpu,
                &mut sentinel,
                GpuPresenter::probe,
                build_view,
            )
        } else {
            let mut sentinel = CrashSentinel::new(MemSentinelStore::new());
            Self::from_window_with_sentinel(
                window,
                width,
                height,
                scale,
                host_scale_override,
                backdrop,
                compute,
                force_cpu,
                &mut sentinel,
                GpuPresenter::probe,
                build_view,
            )
        }
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "internal constructor injecting sentinel store and probe for deterministic tests"
    )]
    fn from_window_with_sentinel<S: SentinelStore>(
        mut window: NativeWindow,
        width: u32,
        height: u32,
        scale: f64,
        host_scale_override: Option<f64>,
        backdrop: Backdrop,
        compute: GpuComputeHandle,
        force_cpu: bool,
        sentinel: &mut CrashSentinel<S>,
        probe_fn: impl FnOnce() -> GpuPresenter,
        build_view: impl FnOnce(&GpuComputeHandle) -> V,
    ) -> Result<Self, WindowError> {
        if width == 0 || height == 0 {
            return Err(WindowError::InvalidDimensions);
        }
        let host_override = host_scale_override
            .or_else(|| window.host_scale_override())
            .filter(|s| s.is_finite() && *s > 0.0)
            .map(|s| s.clamp(0.25, 8.0));
        let req_scale = host_override.unwrap_or_else(|| clamp_scale(scale, 1.0));
        let (req_phys_w, req_phys_h) = (
            physical_dim(width, req_scale),
            physical_dim(height, req_scale),
        );
        let (aw, ah) = window.size();
        let (mut phys_width, mut phys_height) = if aw > 0 && ah > 0 {
            (aw, ah)
        } else {
            (req_phys_w, req_phys_h)
        };
        let win_scale = clamp_scale(window.scale_factor(), req_scale);
        let explicit_scale = host_override.is_some()
            || (scale.is_finite() && scale > 0.0 && (scale - 1.0).abs() > f64::EPSILON);
        let adopt_window_scale = !explicit_scale && (win_scale - 1.0).abs() > f64::EPSILON;
        let scale = if let Some(h) = host_override {
            h
        } else if adopt_window_scale {
            win_scale
        } else {
            req_scale
        };
        if let Some(h) = host_override {
            window.set_host_scale_override(Some(h));
        } else {
            window.set_scale(scale);
        }
        let (width, height) = if (phys_width, phys_height) == (req_phys_w, req_phys_h)
            && window.dock_edge().is_none()
        {
            if (scale - req_scale).abs() > f64::EPSILON {
                let (new_pw, new_ph) = (physical_dim(width, scale), physical_dim(height, scale));
                window.resize(new_pw, new_ph);
                (phys_width, phys_height) = (new_pw, new_ph);
            }
            (width, height)
        } else {
            (
                logical_dim(phys_width, scale),
                logical_dim(phys_height, scale),
            )
        };
        let (mut gpu, mut gpu_force_cpu) = init_gpu_with_sentinel(sentinel, force_cpu, probe_fn);
        record_gpu_probe_result(
            &gpu,
            &format!("{}-{}", std::env::consts::OS, std::env::consts::ARCH),
        );
        let mut fallbacks = FallbackCounts::default();
        let mut image_atlas_side = crate::images::IMAGE_TEXTURE_SIDE;
        if !gpu_force_cpu {
            match register_default_atlases(&mut gpu) {
                Ok(side) => image_atlas_side = side,
                Err((atlas_id, err)) => {
                    fallbacks.surface_attach_failed += 1;
                    let detail = format!(
                        "atlas {:?} ({:?}): {err}",
                        atlas_id,
                        gpu.capabilities().backend
                    );
                    diagnostics::log_event("error", "gpu.atlas_register_failed", &detail);
                    moose_core::diagnostics::record_gpu_failure("gpu.atlas_register_failed", &detail);
                    eprintln!("morf GPU atlas registration failed ({detail})");
                    if morf_hal_native::gpu_required() {
                        return Err(WindowError::PresentFailed);
                    }
                    gpu_force_cpu = true;
                }
            }
        }
        let has_native_surface = window.raw_surface_handle().is_some();
        let display_hz = window.refresh_hz().round().clamp(0.0, f64::from(u32::MAX)) as u32;
        let display_scale_pct = (scale * 100.0).round().clamp(0.0, f64::from(u32::MAX)) as u32;
        let gpu_surface_attached = if gpu_force_cpu
            || gpu.capabilities().backend == GpuActiveBackend::ParallelCpu
        {
            false
        } else {
            match window.raw_surface_handle() {
                Some(raw) => {
                    moose_core::diagnostics::record_milestone(
                        moose_core::diagnostics::Milestone::SwapchainAttachEnter,
                        &format!("{phys_width}x{phys_height}"),
                    );
                    match gpu.attach_surface_with_alpha(
                        to_native_surface(raw),
                        phys_width,
                        phys_height,
                        backdrop >= Backdrop::Translucent,
                    ) {
                        Ok(()) => {
                            let mode_name = gpu.swapchain_mode_name();
                            moose_core::diagnostics::record_display_info(
                                mode_name,
                                display_hz,
                                display_scale_pct,
                            );
                            moose_core::diagnostics::record_milestone(
                                moose_core::diagnostics::Milestone::SwapchainAttachOk,
                                &format!(
                                    "{:?} ({mode_name} {phys_width}x{phys_height} @ {display_hz}Hz {display_scale_pct}%)",
                                    gpu.capabilities().backend
                                ),
                            );
                            true
                        }
                        Err(e) => {
                            fallbacks.surface_attach_failed += 1;
                            let detail = format!("{:?}: {e}", gpu.capabilities().backend);
                            diagnostics::log_event("error", "gpu.surface_attach_failed", &detail);
                            moose_core::diagnostics::record_gpu_failure(
                                "gpu.surface_attach_failed",
                                &detail,
                            );
                            eprintln!("morf GPU surface attach failed ({detail})");
                            if morf_hal_native::gpu_required() {
                                return Err(WindowError::PresentFailed);
                            }
                            false
                        }
                    }
                }
                None => false,
            }
        };
        if has_native_surface
            && (!gpu_surface_attached || gpu_force_cpu || gpu.is_software_rasterizer())
        {
            let mode_name = if gpu_surface_attached {
                gpu.swapchain_mode_name()
            } else {
                "Software"
            };
            moose_core::diagnostics::record_display_info(mode_name, display_hz, display_scale_pct);
            if !force_cpu {
                let reason = if gpu.capabilities().device_name.contains("WARP")
                    || gpu.adapter_name().contains("WARP")
                {
                    "probe.warp_rasterizer"
                } else if gpu_force_cpu {
                    "init.gpu_forced_software"
                } else if gpu.capabilities().backend == GpuActiveBackend::ParallelCpu {
                    "probe.parallel_cpu"
                } else {
                    "init.surface_attach_failed"
                };
                let detail = format!(
                    "backend={:?} ({}) adapter={} swapchain={} {}x{} @ {}Hz {}%",
                    gpu.capabilities().backend,
                    gpu.capabilities().device_name,
                    gpu.adapter_name(),
                    mode_name,
                    phys_width,
                    phys_height,
                    display_hz,
                    display_scale_pct,
                );
                moose_core::diagnostics::record_software_render(reason, &detail);
            }
        }
        let mut gpu_encoder = GpuSceneEncoder::new();
        gpu_encoder.set_image_side(image_atlas_side);
        gpu_encoder.set_persistent_records(
            !gpu_force_cpu && gpu.capabilities().backend != GpuActiveBackend::ParallelCpu,
        );
        let cap = gpu.compute_capability();
        compute.sync_status(
            cap,
            !gpu_force_cpu && cap.supported && gpu_surface_attached,
            gpu_encoder.images().reset_count(),
        );
        let view = build_view(&compute);
        let mut driver = Box::new(Driver::new(
            view,
            Ui::new(Look::StudioDark),
            Size::new(width as f32, height as f32),
            scale,
        ));
        let initial_os_dpi = if host_override.is_some() {
            win_scale
        } else {
            scale
        };
        driver.set_os_dpi(initial_os_dpi);
        driver.set_host_scale_override(host_override);
        let mut renderer = SoftwareRenderer::new(phys_width, phys_height);
        renderer.set_scale(driver.ui_scale() as f32);
        if backdrop >= Backdrop::Translucent {
            renderer.set_clear_color(Color::oklcha(0.0, 0.0, 0.0, 0.0));
        }
        Ok(Self {
            window,
            driver,
            renderer,
            pixmap: Pixmap::new(phys_width, phys_height),
            guard: CallbackGuard::new(),
            gpu,
            gpu_encoder,
            compute,
            ramp_staging: Vec::new(),
            curve_staging: Vec::new(),
            last_gpu_receipt: None,
            fallbacks,
            gpu_surface_attached,
            gpu_surface_needs_reattach: false,
            gpu_reattach_attempts: 0,
            gpu_force_cpu,
            gpu_offscreen: false,
            gpu_state: GpuState::NeedsFull,
            #[cfg(test)]
            allow_cpu_fallback: false,
            gpu_force_full: false,
            last_gpu_had_effects: false,
            eff_scale: scale as f32,
            events: Vec::new(),
            frame_edits: Vec::new(),
            input: morf::InputState::default(),
            keyboard_focused: false,
            self_releasing_focus: false,
            key_claims: morf_os::KeyClaims::default(),
            xkb_forward: None,
            host_scale_changed: None,
            last_animating: false,
            close_requested: false,
            width,
            height,
            phys_width,
            phys_height,
            declared_min: (1, 1),
            max_size: None,
            scale,
            host_scale_override: host_override,
            backdrop,
            pending_intent: Rc::new(RefCell::new(None)),
            dnd: DragCoordinator::new(),
            pace: ResizePace::default(),
            diag_session: moose_core::diagnostics::current_session(),
            first_frame_reported: false,
            #[cfg(feature = "hot-reload")]
            hot_reload: ShaderHotReloader::new(),
        })
    }

    /// Opens the editor and attaches `window.wake_handle()` to `bridge` for true 0 Hz audio wake.
    pub fn open_with_bridge(
        parent: ParentWindow,
        width: u32,
        height: u32,
        scale: f64,
        title: &str,
        view: V,
        bridge: &Bridge,
    ) -> Result<Self, WindowError> {
        let editor = Self::open(parent, width, height, scale, title, view)?;
        bridge.attach_wake(editor.window.wake_handle());
        Ok(editor)
    }

    pub fn open_with_view(
        parent: ParentWindow,
        size: (u32, u32),
        scale: f64,
        title: &str,
        view: V,
    ) -> Result<Self, WindowError> {
        Self::open(parent, size.0, size.1, scale, title, view)
    }

    /// Attaches this editor's OS event-loop [`WakeHandle`] to `bridge`.
    pub fn attach_bridge(&self, bridge: &Bridge) {
        bridge.attach_wake(self.window.wake_handle());
    }
    /// Attaches this editor's OS event-loop [`WakeHandle`] to a [`TypedBridge`].
    pub fn attach_typed_bridge<P: ParamIndex>(&self, bridge: &TypedBridge<P>) {
        bridge.attach_wake(self.window.wake_handle());
    }
    #[must_use]
    pub fn wake_handle(&self) -> WakeHandle {
        self.window.wake_handle()
    }

    /// Physical -> unzoomed logical position. Divides by the DPI scale only: [`Driver::advance`] applies the
    /// view zoom it recomputes for the frame, so dividing by `ui_scale()` here zoomed twice (and with a stale
    /// zoom right after a host resize).
    fn to_logical_pos(&self, x: f32, y: f32) -> Vec2 {
        let s = if self.scale.is_finite() && self.scale > 0.0 {
            self.scale
        } else {
            1.0
        };
        Vec2::new((f64::from(x) / s) as f32, (f64::from(y) / s) as f32)
    }

    /// Feeds every queued inbound OS file-drop event into the driver as pointer-positioned [`FileDrag`] input.
    fn pump_file_drops(&mut self) {
        let mut drops = Vec::new();
        self.window.poll_file_drops(&mut drops);
        let to_paths = |d: &DropData| match d {
            DropData::Files(ps) => ps.iter().map(std::path::PathBuf::from).collect(),
            _ => Vec::new(),
        };
        for ev in drops {
            let pos = match &ev {
                InboundDropEvent::Hover { x, y } => Some(self.to_logical_pos(*x, *y)),
                _ => self
                    .dnd
                    .inbound_position()
                    .map(|(x, y)| self.to_logical_pos(x, y)),
            };
            let files = match &ev {
                InboundDropEvent::Enter(d) => Some(FileDrag {
                    paths: to_paths(d),
                    dropped: false,
                }),
                InboundDropEvent::Hover { .. } => self.dnd.inbound_active().map(|d| FileDrag {
                    paths: to_paths(d),
                    dropped: false,
                }),
                InboundDropEvent::Leave => Some(FileDrag::default()),
                InboundDropEvent::Drop(d) => Some(FileDrag {
                    paths: to_paths(d),
                    dropped: true,
                }),
            };
            self.dnd.handle_inbound(ev);
            self.driver.push_input(Input {
                pointer: PointerInput {
                    pos,
                    ..PointerInput::default()
                },
                files,
                ..Input::default()
            });
        }
    }

    /// Applies the frame's resolved cursor shape and hands any `Ui::drag_files` request to the OS drag source.
    fn sync_frame_os(&mut self) {
        self.window.set_cursor(self.driver.ui().cursor());
        if let Some((paths, preview)) = self.driver.ui_mut().take_frame_file_drag()
            && let Err(e) = self.window.start_file_drag(paths, preview)
        {
            self.driver
                .push_input(self.input.outbound_drag(morf::OutboundDragEvent::Finished(
                    morf::OutboundDragOutcome::Failed(e),
                )));
        }
    }

    /// Hands keyboard focus back to the host parent window.
    pub fn release_focus_to_parent(&mut self) {
        if self.keyboard_focused {
            self.self_releasing_focus = true;
        }
        self.window.set_keyboard_focus(false);
        self.keyboard_focused = false;
    }

    /// Forward Wayland keys the editor passes to the host (CLAP `gui-xkb-key-forwarding`).
    pub fn on_passed_xkb_key(&mut self, forward: impl FnMut([u32; 3], bool) + 'static) {
        self.xkb_forward = Some(XkbForward(Box::new(forward)));
    }

    /// Registers a host notification callback invoked whenever an unsolicited OS
    /// [`NativeEvent::ScaleChanged`] (`host_scale_override.is_none()`) updates the window's scale
    /// while preserving logical `(width, height)`.
    pub fn on_unsolicited_scale_changed(
        &mut self,
        callback: impl FnMut(f64, (u32, u32)) + 'static,
    ) {
        self.host_scale_changed = Some(HostScaleChanged(Box::new(callback)));
    }

    /// Publishes the keys the editor keeps, so the window gives every other key to the host as it arrives.
    fn sync_key_claims(&mut self) {
        let claims = self.driver.key_claims();
        if claims != self.key_claims {
            self.window.set_key_claims(&claims);
            self.key_claims = claims;
        }
    }

    /// A key went to the host: without a text field focused, the host gets the keyboard back.
    fn key_passed(&mut self) {
        if !self.keyboard_focused || self.driver.ui().focus_is_text() {
            return;
        }
        if self.driver.ui().has_visible_focus() {
            self.driver.ui_mut().blur();
        }
        self.release_focus_to_parent();
    }

    fn sync_keyboard_focus(&mut self) {
        let must_kb = self.driver.ui().focus_is_text() || self.driver.ui().has_visible_focus();
        let keep_kb = must_kb || (self.keyboard_focused && self.driver.view_claims_any_key());
        if must_kb && !self.keyboard_focused {
            self.self_releasing_focus = false;
            self.keyboard_focused = self.window.set_keyboard_focus(true);
        } else if !keep_kb && self.keyboard_focused && self.input.buttons.is_empty() {
            self.release_focus_to_parent();
        }
    }

    fn record_intent(&mut self) {
        let (serial, time_ms) = self.window.last_input_stamp();
        *self.pending_intent.borrow_mut() = Some(UserIntent::from_input(serial, time_ms));
    }

    pub(crate) fn handle_event(&mut self, ev: NativeEvent) -> Result<bool, WindowError> {
        match ev {
            NativeEvent::Resize(w, h) if w > 0 && h > 0 => {
                self.window.sync_configured_size(w, h);
                self.apply_resize(
                    logical_dim(w, self.scale),
                    logical_dim(h, self.scale),
                    w,
                    h,
                    self.scale,
                );
            }
            NativeEvent::Resize(_, _) => {}
            NativeEvent::ScaleChanged(s) if s.is_finite() && s > 0.0 => {
                let ns = s.clamp(0.25, 8.0);
                self.driver.set_os_dpi(ns);
                if self.host_scale_override.is_none() {
                    let scale_changed = (ns - self.scale).abs() > f64::EPSILON;
                    self.window.set_scale(ns);
                    self.sync_window_min_size(ns);
                    let (pw, ph) = (physical_dim(self.width, ns), physical_dim(self.height, ns));
                    self.window.resize(pw, ph);
                    self.apply_resize(self.width, self.height, pw, ph, ns);
                    if scale_changed && let Some(on_scale) = self.host_scale_changed.as_mut() {
                        (on_scale.0)(ns, (self.width, self.height));
                    }
                }
            }
            NativeEvent::ScaleChanged(_) => {}
            NativeEvent::PointerMove(x, y, mods) => {
                let pos = self.to_logical_pos(x, y);
                self.driver
                    .push_input(self.input.moved(pos, map_mods(mods)));
            }
            NativeEvent::PointerDown(btn, x, y, mods) | NativeEvent::PointerUp(btn, x, y, mods) => {
                let down = matches!(ev, NativeEvent::PointerDown(..));
                if down && !self.keyboard_focused && self.driver.view_claims_any_key() {
                    self.self_releasing_focus = false;
                    self.keyboard_focused = self.window.set_keyboard_focus(true);
                }
                self.record_intent();
                let pos = self.to_logical_pos(x, y);
                self.driver.push_input(self.input.button(
                    map_button(btn),
                    down,
                    pos,
                    map_mods(mods),
                ));
            }
            NativeEvent::PointerEnter => self.driver.push_input(self.input.entered()),
            NativeEvent::PointerLeave => self.driver.push_input(self.input.left()),
            NativeEvent::Wheel(dx, dy, mods) => self.driver.push_input(
                self.input
                    .wheel(Vec2::new(dx * 40.0, -dy * 40.0), map_mods(mods)),
            ),
            NativeEvent::KeyDown { key, text, mods } => {
                self.record_intent();
                let m = map_mods(mods);
                let paste_clip = if (m.ctrl || m.meta) && matches!(key, NativeKey::Char('v' | 'V'))
                {
                    self.window.clipboard_get()
                } else {
                    None
                };
                let mapped_key = map_key(key);
                // The window already gave unclaimed keys to the host; one arrives here only from a backend
                // without a gate, or when the claims changed after the window kept it. It never reaches the UI.
                if mapped_key.is_some_and(|k| !self.driver.claims_key(&k, m)) {
                    self.input.mods = m;
                    if self.keyboard_focused {
                        self.window.forward_key_to_parent(key, mods, true);
                    }
                    self.key_passed();
                } else {
                    self.driver
                        .push_input(self.input.key(mapped_key, text, m, paste_clip));
                }
            }
            NativeEvent::KeyUp { key, mods } => {
                let (m, mapped) = (map_mods(mods), map_key(key));
                if let Some(k) = mapped
                    && !self.driver.claims_key(&k, m)
                    && !self.keyboard_focused
                {
                    self.window.forward_key_to_parent(key, mods, false);
                }
                if mapped.is_some() {
                    self.driver.push_input(self.input.key_up(mapped, m));
                } else {
                    self.input.mods = m;
                }
            }
            NativeEvent::KeyPassed {
                key,
                mods,
                pressed,
                xkb,
            } => {
                self.input.mods = map_mods(mods);
                if let (Some(raw), Some(forward)) = (xkb, self.xkb_forward.as_mut()) {
                    (forward.0)(raw, pressed);
                }
                if pressed && !is_modifier_native_key(key) {
                    self.key_passed();
                }
            }
            NativeEvent::OutboundDrag(ev) => self.driver.push_input(
                self.input
                    .outbound_drag(morf::runtime::map_os_outbound_drag(ev)),
            ),
            NativeEvent::FocusChanged(true) => {
                (self.keyboard_focused, self.self_releasing_focus) = (true, false)
            }
            NativeEvent::FocusChanged(false) if std::mem::take(&mut self.self_releasing_focus) => {
                self.keyboard_focused = false
            }
            NativeEvent::FocusChanged(false) => {
                (self.keyboard_focused, self.input.buttons, self.input.mods) =
                    (false, Buttons::default(), Mods::default());
                self.driver.cancel();
            }
            NativeEvent::Expose => {
                self.present_expose()?;
                return Ok(true);
            }
            NativeEvent::CloseRequested => self.close_requested = true,
        }
        Ok(false)
    }

    /// Handles a host-dispatched keyboard event (such as VST3 `IPlugView::onKeyDown` / `onKeyUp`)
    /// directly without forwarding unclaimed keys back to the parent HWND (preventing host loops).
    /// Returns `true` iff the editor consumed the key.
    pub fn handle_host_key(&mut self, event: moose_core::HostKeyEvent) -> bool {
        use moose_core::HostVirtualKey as V;
        let mods = Mods {
            shift: event.modifiers.shift,
            ctrl: event.modifiers.ctrl,
            alt: event.modifiers.alt,
            meta: event.modifiers.command,
        };
        let mapped_key = match event.virtual_key {
            Some(V::Backspace) => Some(Key::Backspace),
            Some(V::Tab) => Some(Key::Tab),
            Some(V::Return | V::Enter) => Some(Key::Enter),
            Some(V::Escape) => Some(Key::Escape),
            Some(V::Space) => Some(Key::Space),
            Some(V::End) => Some(Key::End),
            Some(V::Home) => Some(Key::Home),
            Some(V::Left) => Some(Key::Left),
            Some(V::Up) => Some(Key::Up),
            Some(V::Right) => Some(Key::Right),
            Some(V::Down) => Some(Key::Down),
            Some(V::Delete) => Some(Key::Delete),
            Some(_) => None,
            None => match event.character {
                Some(' ') => Some(Key::Space),
                Some(ch) if mods.ctrl && ('\u{0001}'..='\u{001A}').contains(&ch) => {
                    Some(Key::Char(((ch as u8 - 1) + b'a') as char))
                }
                Some(ch) if !ch.is_control() => Some(Key::Char(ch.to_ascii_lowercase())),
                _ => None,
            },
        };
        let text = match event.character {
            Some(ch) if event.pressed && !ch.is_control() && !mods.ctrl && !mods.meta => {
                ch.to_string()
            }
            None if event.pressed && mapped_key == Some(Key::Space) && !mods.ctrl && !mods.meta => {
                String::from(" ")
            }
            _ => String::new(),
        };
        if event.pressed {
            let claimed = mapped_key.is_some_and(|k| self.driver.claims_key(&k, mods))
                || (mapped_key.is_none() && self.driver.ui().focus_is_text() && !text.is_empty());
            if !claimed {
                return false;
            }
            self.record_intent();
            let paste_clip =
                if (mods.ctrl || mods.meta) && matches!(mapped_key, Some(Key::Char('v' | 'V'))) {
                    self.window.clipboard_get()
                } else {
                    None
                };
            self.driver
                .push_input(self.input.key(mapped_key, text, mods, paste_clip));
            true
        } else {
            let claimed = mapped_key
                .is_some_and(|k| self.driver.ui().key_held(k) || self.driver.claims_key(&k, mods));
            if !claimed {
                return false;
            }
            self.driver.push_input(self.input.key_up(mapped_key, mods));
            true
        }
    }

    /// Handles every queued window event without rendering; returns whether an `Expose` arrived.
    fn pump(&mut self) -> Result<bool, WindowError> {
        self.events.clear();
        self.window.poll_events(&mut self.events);
        let mut needs_expose = false;
        let drained = std::mem::take(&mut self.events);
        for ev in drained {
            if matches!(ev, NativeEvent::Expose) {
                needs_expose = true;
            } else {
                let _ = self.handle_event(ev)?;
            }
        }
        self.pump_file_drops();
        Ok(needs_expose)
    }

    pub fn tick(&mut self, dt: f64) -> Result<bool, WindowError> {
        let needs_expose = self.pump()?;
        self.pace.clock += if dt.is_finite() { dt.max(0.0) } else { 0.0 };
        let interval = self.refresh_interval();
        if self.pace.too_soon(interval) {
            self.pace.deferred_dt += dt;
            self.pace.deferred_expose |= needs_expose;
            return Ok(false);
        }
        self.pace.answered(interval);
        let dt = dt + std::mem::take(&mut self.pace.deferred_dt);
        let needs_expose = needs_expose || std::mem::take(&mut self.pace.deferred_expose);
        // With a swapchain the GPU draws and the CPU pass only diffs for damage. After a CPU-presented frame the
        // pixmap stays current with incremental renders, so a scene that keeps falling back never repaints in full.
        let gpu_draws = !self.gpu_force_cpu && self.gpu_target() && self.gpu_state.is_active();
        if !gpu_draws {
            self.ensure_pixmap();
        }
        let (pw, ph) = (self.phys_width, self.phys_height);
        let (driver, renderer, pixmap, frame_edits) = (
            &mut self.driver,
            &mut self.renderer,
            &mut self.pixmap,
            &mut self.frame_edits,
        );
        #[cfg(feature = "hot-reload")]
        let hot_reload = &mut self.hot_reload;
        #[cfg(feature = "hot-reload")]
        let mut shader_reloaded = false;
        #[cfg(feature = "hot-reload")]
        let shader_reloaded_ref = &mut shader_reloaded;
        let advanced = self.guard.run_or(
            "driver_advance",
            None,
            AssertUnwindSafe(move || {
                let frame = driver.advance(dt)?;
                if !frame.edits.is_empty() {
                    frame_edits.extend(frame.edits.iter().cloned());
                }
                #[allow(unused_mut)]
                let (mut animating, clipboard) = (frame.animating, frame.clipboard);
                #[cfg(feature = "hot-reload")]
                {
                    if hot_reload.poll_scene(driver.ui().scene(), renderer) {
                        *shader_reloaded_ref = true;
                    }
                    animating |= hot_reload.any_reads_time(driver.ui().scene());
                }
                let eff = driver.ui_scale();
                let eff_f32 = if eff.is_finite() && eff > 0.0 {
                    eff as f32
                } else {
                    1.0
                };
                if gpu_draws {
                    renderer.prepare_scaled(driver.ui().scene(), eff_f32, pw, ph);
                } else {
                    renderer.render_scene_scaled(driver.ui().scene(), eff_f32, pixmap);
                }
                Some((animating, clipboard, eff_f32))
            }),
        );
        #[cfg(feature = "hot-reload")]
        if shader_reloaded {
            self.gpu_state = GpuState::NeedsFull;
            self.gpu_force_full = true;
        }
        if let Some((animating, clipboard, eff_scale)) = advanced {
            if let Some((min_w, min_h)) = self.sync_window_min_size(self.scale)
                && (self.width < min_w || self.height < min_h)
            {
                let (nw, nh) =
                    self.clamp_logical_size((self.width.max(min_w), self.height.max(min_h)));
                if (nw, nh) != (self.width, self.height) {
                    self.resize(nw, nh, self.scale);
                }
            }
            self.last_animating = animating;
            if let Some(clip) = &clipboard {
                let _ = self.window.clipboard_set(clip);
            }
            self.sync_key_claims();
            self.sync_keyboard_focus();
            self.sync_frame_os();
            self.eff_scale = eff_scale;
            // No swapchain and no offscreen present image: nothing would show a GPU frame, so none is drawn, and
            // the first GPU frame after a target appears is a full one.
            let want_gpu = !self.gpu_force_cpu
                && (self.gpu_target() || self.window.raw_surface_handle().is_some());
            let gpu_presented = if !self.gpu_force_cpu
                && (self.gpu_target() || self.gpu_surface_needs_reattach)
            {
                if self.should_try_gpu() {
                    if !self.gpu_target() && self.gpu_surface_needs_reattach {
                        self.try_reattach_gpu_surface();
                    }
                    self.gpu_target() && self.sync_gpu_frame(eff_scale)
                } else {
                    false
                }
            } else {
                if !self.gpu_force_cpu && !matches!(self.gpu_state, GpuState::CpuFallback { .. }) {
                    self.gpu_state = GpuState::NeedsFull;
                }
                if want_gpu {
                    self.fallbacks.not_dispatched += 1;
                }
                false
            };
            if !gpu_presented {
                #[cfg(test)]
                let require_gpu = morf_hal_native::gpu_required()
                    && !self.gpu_force_cpu
                    && !self.allow_cpu_fallback;
                #[cfg(not(test))]
                let require_gpu = morf_hal_native::gpu_required() && !self.gpu_force_cpu;
                if want_gpu && require_gpu {
                    return Err(WindowError::PresentFailed);
                }
                if self.has_live_wayland_gpu_surface() {
                    // Never attach a CPU `wl_shm` buffer onto a live Wayland surface still owned
                    // by a Vulkan swapchain: doing so triggers a compositor protocol disconnect.
                    // Never set `gpu_force_full = true` here so `should_try_gpu()` backoff stays intact.
                    return Ok(false);
                }
                self.detach_win32_gpu_surface_for_cpu_fallback();
                self.present_cpu()?;
            }
            if !self.first_frame_reported {
                self.first_frame_reported = true;
                if let Some(session) = &self.diag_session {
                    session.record_milestone(
                        moose_core::diagnostics::Milestone::FirstFramePresentOk,
                        if gpu_presented { "gpu" } else { "cpu" },
                    );
                }
            }
            return Ok(true);
        }
        self.last_animating = false;
        self.sync_keyboard_focus();
        if needs_expose {
            self.present_expose()?;
            return Ok(true);
        }
        Ok(false)
    }

    /// Rasterizes the scene on the CPU if the last pass only diffed it, then blits the pixmap.
    fn present_cpu(&mut self) -> Result<(), WindowError> {
        self.ensure_pixmap();
        self.renderer.render_scene_scaled(
            self.driver.ui().scene(),
            self.eff_scale,
            &mut self.pixmap,
        );
        self.window
            .present_rgba8(self.phys_width, self.phys_height, self.pixmap.data())
    }

    /// True ONLY when a live Wayland `wl_surface` is still attached to a hardware GPU swapchain.
    /// Windows, macOS, X11, and detached/lost surfaces can always present via `present_cpu()`.
    fn has_live_wayland_gpu_surface(&self) -> bool {
        should_skip_cpu_present_for_wayland(
            self.gpu_surface_attached,
            self.gpu.capabilities().backend,
            self.window.raw_surface_handle(),
        )
    }

    fn record_gpu_failure(&self, stage: &str, detail: &str) {
        if let Some(session) = &self.diag_session {
            session.record_gpu_failure(stage, detail);
        } else {
            moose_core::diagnostics::record_gpu_failure(stage, detail);
        }
    }

    fn record_software_render(&self, reason: &str, detail: &str) {
        if let Some(session) = &self.diag_session {
            session.record_software_render(reason, detail);
        } else {
            moose_core::diagnostics::record_software_render(reason, detail);
        }
    }

    /// Detaches any attached GPU swapchain surface on fatal GPU failure / device-lost so CPU
    /// presentation can take over cleanly without leaving `gpu_surface_attached` latched.
    fn detach_gpu_surface(&mut self, reason: &str) {
        if self.gpu_surface_attached {
            self.gpu.detach_surface();
            self.gpu_surface_attached = false;
            diagnostics::log_event("warn", "gpu.surface_detached", reason);
            self.record_gpu_failure("gpu.surface_detached", reason);
            if self.window.raw_surface_handle().is_some() {
                let hz = self
                    .window
                    .refresh_hz()
                    .round()
                    .clamp(0.0, f64::from(u32::MAX)) as u32;
                let scale_pct = (self.scale * 100.0).round().clamp(0.0, f64::from(u32::MAX)) as u32;
                if let Some(session) = &self.diag_session {
                    session.record_display_info("Software", hz, scale_pct);
                } else {
                    moose_core::diagnostics::record_display_info("Software", hz, scale_pct);
                }
                self.record_software_render("runtime.surface_detached", reason);
            }
            self.sync_compute_handle();
        }
    }

    /// On Windows, GDI `StretchDIBits` is occluded behind a live DXGI Flip/DirectComposition surface.
    /// Detach the swapchain before CPU presentation and mark it for clean re-attachment if GPU resumes.
    fn detach_win32_gpu_surface_for_cpu_fallback(&mut self) {
        if self.gpu_surface_attached
            && matches!(
                self.window.raw_surface_handle(),
                Some(RawSurfaceHandle::Win32 { .. })
            )
        {
            self.detach_gpu_surface("win32_cpu_fallback");
            self.gpu_surface_needs_reattach = true;
        }
    }

    /// Re-attaches a previously detached Win32 swapchain when GPU presentation resumes after a non-fatal CPU fallback.
    fn try_reattach_gpu_surface(&mut self) {
        if self.gpu_surface_attached
            || self.gpu_force_cpu
            || self.gpu.capabilities().backend == GpuActiveBackend::ParallelCpu
        {
            self.gpu_surface_needs_reattach = false;
            return;
        }
        let Some(raw) = self.window.raw_surface_handle() else {
            self.gpu_surface_needs_reattach = false;
            return;
        };
        if self.phys_width == 0 || self.phys_height == 0 {
            return;
        }
        if self.gpu_reattach_attempts >= MAX_GPU_REATTACH_ATTEMPTS {
            self.gpu_surface_needs_reattach = false;
            return;
        }
        self.gpu_reattach_attempts = self.gpu_reattach_attempts.saturating_add(1);
        match self.gpu.attach_surface_with_alpha(
            to_native_surface(raw),
            self.phys_width,
            self.phys_height,
            self.backdrop >= Backdrop::Translucent,
        ) {
            Ok(()) => {
                self.gpu_surface_attached = true;
                self.gpu_surface_needs_reattach = false;
                self.gpu_state = GpuState::NeedsFull;
                self.gpu_force_full = true;
                let hz = self
                    .window
                    .refresh_hz()
                    .round()
                    .clamp(0.0, f64::from(u32::MAX)) as u32;
                let scale_pct = (self.scale * 100.0).round().clamp(0.0, f64::from(u32::MAX)) as u32;
                let mode_name = self.gpu.swapchain_mode_name();
                if let Some(session) = &self.diag_session {
                    session.record_display_info(mode_name, hz, scale_pct);
                } else {
                    moose_core::diagnostics::record_display_info(mode_name, hz, scale_pct);
                }
                self.sync_compute_handle();
            }
            Err(e) => {
                if self.gpu_reattach_attempts >= MAX_GPU_REATTACH_ATTEMPTS {
                    self.gpu_surface_needs_reattach = false;
                }
                self.fallbacks.surface_attach_failed += 1;
                let detail = format!(
                    "{:?}: {e} (attempt {}/{MAX_GPU_REATTACH_ATTEMPTS})",
                    self.gpu.capabilities().backend,
                    self.gpu_reattach_attempts
                );
                diagnostics::log_event("error", "gpu.surface_attach_failed", &detail);
                self.record_gpu_failure("gpu.surface_attach_failed", &detail);
                eprintln!("morf GPU surface re-attach failed ({detail})");
                self.enter_cpu_fallback(
                    FallbackCause::SubmitFailed,
                    0,
                    &format!("surface re-attach failed: {e}"),
                );
            }
        }
    }

    /// Redraws a window region the system lost: a full GPU frame when the swapchain owns the window, else the pixmap.
    fn present_expose(&mut self) -> Result<(), WindowError> {
        if !self.gpu_force_cpu
            && !self.gpu_target()
            && self.gpu_surface_needs_reattach
            && matches!(self.gpu_state, GpuState::Active | GpuState::NeedsFull)
        {
            self.try_reattach_gpu_surface();
        }
        if !self.gpu_force_cpu
            && self.gpu_target()
            && matches!(self.gpu_state, GpuState::Active | GpuState::NeedsFull)
        {
            self.gpu_force_full = true;
            if self.sync_gpu_frame(self.eff_scale) {
                return Ok(());
            }
        }
        if self.has_live_wayland_gpu_surface() {
            // Never attach a CPU `wl_shm` buffer onto a live Wayland surface still owned by a
            // Vulkan swapchain (including while in `CpuFallback`), or the compositor disconnects us.
            return Ok(());
        }
        self.detach_win32_gpu_surface_for_cpu_fallback();
        self.present_cpu()
    }

    /// A GPU-owned editor reallocates the CPU pixmap only when a CPU frame needs it (23 MB at 3200x1824).
    fn ensure_pixmap(&mut self) {
        if (self.pixmap.width(), self.pixmap.height()) != (self.phys_width, self.phys_height) {
            self.pixmap = Pixmap::new(self.phys_width, self.phys_height);
        }
    }

    fn min_size_u32(&self) -> (u32, u32) {
        let m = self.driver.min_size();
        let (mut mw, mut mh) = self.driver.viewport().min_host_size_for_floor(m);
        if let Some(b) = self.driver.host_bounds() {
            let scale_ov = self
                .driver
                .viewport()
                .user_scale_override
                .filter(|s| s.is_finite() && *s > 0.0);
            let (bw, bh) = if let Some(s) = scale_ov {
                let sf = f64::from(s);
                (
                    (f64::from(b.min.0.max(1)) * sf).ceil().max(1.0) as u32,
                    (f64::from(b.min.1.max(1)) * sf).ceil().max(1.0) as u32,
                )
            } else {
                (b.min.0.max(1), b.min.1.max(1))
            };
            mw = mw.max(bw);
            mh = mh.max(bh);
        }
        (mw.max(1), mh.max(1))
    }

    /// Logical monitor work area `(w, h)` for this editor's current scale, if known.
    #[must_use]
    pub fn work_area_logical(&self) -> Option<(u32, u32)> {
        self.window
            .work_area_for_scale(self.scale)
            .map(|(_, _, w, h)| (w, h))
    }

    /// Effective minimum logical size: layout floor raised to `declared_min` and bounded above by `work_area` / `max_size`.
    #[must_use]
    pub fn bounded_min_size(&self) -> (u32, u32) {
        let (lw, lh) = self.min_size_u32();
        let floor = (lw.max(self.declared_min.0), lh.max(self.declared_min.1));
        clamp_size_to_bounds(
            floor,
            self.declared_min,
            self.max_size,
            self.work_area_logical(),
        )
    }

    /// Clamps logical `size` into `[declared_min, min(work_area, max_size)]` (`declared_min` wins on tiny screens).
    #[must_use]
    pub fn clamp_logical_size(&self, size: (u32, u32)) -> (u32, u32) {
        clamp_size_to_bounds(
            size,
            self.declared_min,
            self.max_size,
            self.work_area_logical(),
        )
    }

    fn sync_window_min_size(&mut self, scale: f64) -> Option<(u32, u32)> {
        let m = self.driver.min_size();
        let has_layout = m.w.is_finite() && m.h.is_finite() && m.w > 0.0 && m.h > 0.0;
        if !has_layout && self.declared_min.0 <= 1 && self.declared_min.1 <= 1 {
            return None;
        }
        let (min_w, min_h) = self.bounded_min_size();
        self.window.set_min_size(Some((
            physical_dim(min_w, scale),
            physical_dim(min_h, scale),
        )));
        Some((min_w, min_h))
    }

    fn apply_resize(
        &mut self,
        logical_w: u32,
        logical_h: u32,
        phys_w: u32,
        phys_h: u32,
        scale: f64,
    ) {
        if logical_w == 0 || logical_h == 0 || phys_w == 0 || phys_h == 0 {
            return;
        }
        let scale = clamp_scale(scale, self.scale);
        let phys_changed = phys_w != self.phys_width || phys_h != self.phys_height;
        self.pace.owed |= (logical_w, logical_h, phys_w, phys_h)
            != (self.width, self.height, self.phys_width, self.phys_height)
            || scale != self.scale;
        (
            self.width,
            self.height,
            self.phys_width,
            self.phys_height,
            self.scale,
        ) = (logical_w, logical_h, phys_w, phys_h, scale);
        self.driver
            .resize(logical_w as f32, logical_h as f32, scale);
        if phys_changed {
            if self.window.dock_edge().is_some() {
                self.gpu_force_full = true;
            }
            if matches!(
                self.gpu_state,
                GpuState::CpuFallback {
                    cause: FallbackCause::SubmitFailed | FallbackCause::NotDispatched,
                    ..
                }
            ) {
                self.gpu_state = GpuState::NeedsFull;
            }
            self.renderer.resize(phys_w, phys_h);
            if !self.gpu_target() {
                self.pixmap = Pixmap::new(phys_w, phys_h);
            }
        }
        self.renderer.set_scale(self.driver.ui_scale() as f32);
    }

    pub fn wait_and_tick(&mut self, timeout_ms: Option<u32>, dt: f64) -> Result<bool, WindowError> {
        let _woke = self.window.wait_events_timeout(timeout_ms);
        self.tick(dt)
    }

    /// Waits up to `max_wait_ms` (`None` = true 0 Hz OS sleep) and runs one frame tick.
    /// Returns `false` once `CloseRequested` has been received.
    pub fn run_once(&mut self, max_wait_ms: Option<u32>, dt: f64) -> bool {
        if self.close_requested {
            return false;
        }
        let _ = self.window.wait_events_timeout(max_wait_ms);
        if self.tick(dt).is_err() {
            self.close_requested = true;
            return false;
        }
        !self.close_requested
    }

    /// Runs the editor until `stop` is set or the window asks to close, calling `on_step` after each tick
    /// and polling any extra OS fds populated by `on_step` in the same 0 Hz wait.
    pub fn run_with<S>(&mut self, stop: &AtomicBool, mut on_step: S) -> Result<(), WindowError>
    where
        S: FnMut(&mut Self, f64, &mut Vec<i32>) -> bool,
    {
        let period = Duration::from_secs_f64(self.refresh_interval());
        let mut last = Instant::now();
        let mut last_frame_at: Option<Instant> = None;
        let mut fds = Vec::new();
        while !stop.load(Ordering::Acquire) && !self.close_requested {
            let now = Instant::now();
            let dt = now.duration_since(last).as_secs_f64();
            fds.clear();
            let mut ticked = self.tick(dt)?;
            let extra_active = on_step(self, dt, &mut fds);
            if !ticked && extra_active {
                ticked = self.tick(0.0)?;
            }
            if ticked {
                let _ = self.take_user_intent();
                last_frame_at = Some(now);
            }
            last = now;
            if stop.load(Ordering::Acquire) || self.close_requested {
                break;
            }
            if !(extra_active
                || self.last_animating
                || self.pace.owed
                || self.driver.ui().is_animating()
                || self.driver.wants_frame())
            {
                // Coalesce high-polling-rate pointer moves to one frame per display refresh while preserving
                // 0 ms wake latency on discrete clicks/keys and true 0 Hz OS sleep once input settles.
                if let Some(frame_at) = last_frame_at {
                    let deadline = frame_at + period;
                    while let Some(left) = deadline
                        .checked_duration_since(Instant::now())
                        .filter(|d| !d.is_zero())
                    {
                        if stop.load(Ordering::Acquire) || self.close_requested {
                            break;
                        }
                        let woke = self
                            .window
                            .wait_many_timeout(&fds, Some(left.as_micros().div_ceil(1000) as u32));
                        if self.pump()? {
                            self.present_expose()?;
                        }
                        if self.driver.has_discrete_input() || self.pace.owed || !woke {
                            break;
                        }
                    }
                    if self.driver.wants_frame() {
                        continue;
                    }
                }
                last_frame_at = None;
                let blink = self
                    .driver
                    .blink_wait_s()
                    .map(|s| (s * 1000.0).ceil().clamp(1.0, 1000.0) as u32);
                self.window.wait_many_timeout(&fds, blink);
                continue;
            }
            let deadline = now + period;
            while let Some(left) = deadline
                .checked_duration_since(Instant::now())
                .filter(|d| !d.is_zero())
            {
                if stop.load(Ordering::Acquire) || self.close_requested {
                    break;
                }
                self.window
                    .wait_many_timeout(&fds, Some(left.as_micros().div_ceil(1000) as u32));
                if self.pump()? {
                    self.present_expose()?;
                }
            }
        }
        Ok(())
    }

    /// Seconds per refresh of the window's output (60 Hz when unknown).
    fn refresh_interval(&self) -> f64 {
        let hz = self.window.refresh_hz();
        1.0 / if hz.is_finite() && hz > 0.0 { hz } else { 60.0 }
    }

    /// Whether a resize is waiting for the refresh interval after the last resize frame to close.
    #[must_use]
    pub const fn resize_owed(&self) -> bool {
        self.pace.owed
    }

    /// True when the editor wants a VSync-paced frame (active animation, deferred resize, or dirty/input frame).
    #[inline]
    #[must_use]
    pub fn wants_frame(&self) -> bool {
        self.last_animating
            || self.pace.owed
            || self.driver.ui().is_animating()
            || self.driver.wants_frame()
    }

    /// Runs the editor until `stop` is set or the window asks to close.
    pub fn run(&mut self, stop: &AtomicBool) -> Result<(), WindowError> {
        self.run_with(stop, |_, _, _| false)
    }

    pub fn resize(&mut self, width: u32, height: u32, scale: f64) {
        if width == 0 || height == 0 {
            return;
        }
        let scale = clamp_scale(scale, self.scale);
        self.window.set_scale(scale);
        self.sync_window_min_size(scale);
        let (phys_w, phys_h) = (physical_dim(width, scale), physical_dim(height, scale));
        self.window.resize(phys_w, phys_h);
        self.apply_resize(width, height, phys_w, phys_h, scale);
    }

    pub fn set_declared_min_size(&mut self, min: (u32, u32)) {
        self.declared_min = (min.0.max(1), min.1.max(1));
    }
    #[must_use]
    pub const fn declared_min_size(&self) -> (u32, u32) {
        self.declared_min
    }
    #[must_use]
    pub const fn logical_size(&self) -> (u32, u32) {
        (self.width, self.height)
    }
    #[must_use]
    pub const fn scale(&self) -> f64 {
        self.scale
    }
    /// Read-only reference to the centralized [`morf::ViewportState`].
    #[must_use]
    pub fn viewport(&self) -> &morf::ViewportState {
        self.driver.viewport()
    }
    /// Configures the declarative [`morf::ResizePolicy`] on the underlying [`morf::host::Driver`].
    pub fn set_resize_policy(&mut self, policy: morf::ResizePolicy) {
        self.driver.set_resize_policy(policy);
    }
    /// Sets an explicit Settings UI scale override (`None` = Auto / follow `ResizePolicy`).
    pub fn set_user_scale_override(&mut self, scale: Option<f32>) {
        self.driver.set_user_scale_override(scale);
    }
    /// Returns the explicit host DPI scale override, if any (`Some(1.0)` is distinct from `None`).
    #[must_use]
    pub const fn host_scale_override(&self) -> Option<f64> {
        self.host_scale_override
    }
    /// Sets or clears an explicit host DPI scale override, updating the native window and resizing
    /// physical buffers atomically without letting OS DPI events clobber it.
    pub fn set_host_scale_override(&mut self, scale: Option<f64>) {
        let clamped = scale
            .filter(|s| s.is_finite() && *s > 0.0)
            .map(|s| s.clamp(0.25, 8.0));
        self.host_scale_override = clamped;
        self.driver.set_host_scale_override(clamped);
        self.window.set_host_scale_override(clamped);
        let eff_dpi = clamped.unwrap_or(self.driver.viewport().os_dpi);
        self.resize(self.width, self.height, eff_dpi);
    }
    #[must_use]
    pub const fn backdrop(&self) -> Backdrop {
        self.backdrop
    }
    /// Live-updates the window and renderer backdrop, returning the platform-granted level.
    pub fn set_backdrop(&mut self, backdrop: Backdrop) -> Backdrop {
        let granted = self.window.set_backdrop(backdrop);
        self.backdrop = granted;
        let transparent = granted >= Backdrop::Translucent;
        let clear = if transparent {
            Color::oklcha(0.0, 0.0, 0.0, 0.0)
        } else {
            Color::from_linear_rgba(morf::theme::LinearRgba::new(0.02, 0.022, 0.028, 1.0))
        };
        self.renderer.set_clear_color(clear);
        self.gpu.set_surface_transparent(transparent);
        self.gpu_force_full = true;
        self.driver.mark_dirty();
        granted
    }
    /// The scale this open window renders at on physical-pixel platforms, or `None` on macOS.
    #[must_use]
    pub fn window_scale(&self) -> Option<f64> {
        (!cfg!(target_os = "macos") && self.scale.is_finite() && self.scale > 0.0)
            .then_some(self.scale)
    }
    /// Consumes the single-use [`UserIntent`] minted during the most recent pointer-press/release or key-down event.
    pub fn take_user_intent(&mut self) -> Option<UserIntent> {
        self.pending_intent.borrow_mut().take()
    }
    pub(crate) fn set_intent_cell(&mut self, cell: Rc<RefCell<Option<UserIntent>>>) {
        self.pending_intent = cell;
    }

    pub fn drain_frame_edits(&mut self) -> Vec<(morf::Id, Edit)> {
        std::mem::take(&mut self.frame_edits)
    }
    #[must_use]
    pub fn min_size(&self) -> Size {
        self.driver.min_size()
    }
    pub fn set_max_size(&mut self, max: Option<(u32, u32)>) {
        self.max_size = max.filter(|&(w, h)| w > 0 && h > 0);
    }
    #[must_use]
    pub const fn max_size(&self) -> Option<(u32, u32)> {
        self.max_size
    }

    /// Clamps `(w, h)` to `[min_size, max_size]` for VST3 `checkSizeConstraint`.
    #[must_use]
    pub fn check_size_constraint(&self, w: u32, h: u32) -> (u32, u32) {
        let (min_w, min_h) = self.min_size_u32();
        let (mut cw, mut ch) = (w.max(min_w), h.max(min_h));
        if let Some((max_w, max_h)) = self.max_size {
            (cw, ch) = (cw.min(max_w.max(min_w)), ch.min(max_h.max(min_h)));
        }
        (cw, ch)
    }

    /// Adjusts `(w, h)` for CLAP resize hints consistently with [`Self::check_size_constraint`].
    #[must_use]
    pub fn adjust_size(&self, w: u32, h: u32) -> (u32, u32) {
        self.check_size_constraint(w, h)
    }
    #[must_use]
    pub const fn window(&self) -> &NativeWindow {
        &self.window
    }
    #[must_use]
    pub const fn window_mut(&mut self) -> &mut NativeWindow {
        &mut self.window
    }
    #[must_use]
    pub fn driver(&self) -> &Driver<V> {
        &self.driver
    }
    #[must_use]
    pub fn driver_mut(&mut self) -> &mut Driver<V> {
        &mut self.driver
    }
    fn encoder_has_effects(&self) -> bool {
        !self.gpu_encoder.effects().is_empty()
            || !self.gpu_encoder.shaders().is_empty()
            || self
                .gpu_encoder
                .prims()
                .iter()
                .any(|p| p.blend() != BlendMode::SrcOver)
    }

    fn log_fallback(&self, msg: &str) {
        let backend = self.gpu.capabilities().backend;
        diagnostics::log_event("warn", "gpu.fallback", &format!("{backend:?}: {msg}"));
        if backend != GpuActiveBackend::ParallelCpu {
            eprintln!("morf GPU fallback ({backend:?}): {msg}");
        }
    }

    fn should_try_gpu(&mut self) -> bool {
        if self.gpu_force_cpu {
            return false;
        }
        match &mut self.gpu_state {
            GpuState::Active | GpuState::NeedsFull => true,
            GpuState::CpuFallback {
                cause: FallbackCause::Encode(why),
                fingerprint,
                ..
            } => fallback_fingerprint(self.driver.ui().scene(), *why) != *fingerprint,
            GpuState::CpuFallback {
                cause: FallbackCause::SubmitFailed | FallbackCause::NotDispatched,
                retry_in,
                ..
            } => {
                if *retry_in > 0 {
                    *retry_in -= 1;
                    false
                } else {
                    true
                }
            }
        }
    }

    fn enter_cpu_fallback(&mut self, cause: FallbackCause, fingerprint: u64, msg: &str) {
        let prev = self.gpu_state;
        let same_cause = matches!(prev, GpuState::CpuFallback { cause: c, .. } if c == cause);
        let backoff = match cause {
            FallbackCause::Encode(_) => 0,
            FallbackCause::SubmitFailed | FallbackCause::NotDispatched => {
                let prev_backoff = match prev {
                    GpuState::CpuFallback { backoff, .. } => backoff,
                    _ => 0,
                };
                GpuState::next_backoff(prev_backoff)
            }
        };
        if !same_cause {
            self.log_fallback(msg);
            if matches!(
                cause,
                FallbackCause::SubmitFailed | FallbackCause::NotDispatched
            ) && self.window.raw_surface_handle().is_some()
            {
                let reason = match cause {
                    FallbackCause::SubmitFailed => "runtime.submit_failed",
                    FallbackCause::NotDispatched => "runtime.not_dispatched",
                    FallbackCause::Encode(_) => "runtime.encode",
                };
                self.record_software_render(reason, msg);
            }
        }
        self.gpu_state = GpuState::CpuFallback {
            cause,
            fingerprint,
            retry_in: backoff,
            backoff,
        };
    }

    fn encode_gpu(
        &mut self,
        eff_scale: f32,
        vp: [u32; 2],
        prepend_clear: Option<[f32; 4]>,
    ) -> bool {
        self.gpu_encoder
            .encode(self.driver.ui().scene(), eff_scale, vp, prepend_clear);
        if let Some(why) = self.gpu_encoder.fallback() {
            self.fallbacks.encode[why.index()] += 1;
            let fp = fallback_fingerprint(self.driver.ui().scene(), why);
            self.enter_cpu_fallback(FallbackCause::Encode(why), fp, &format!("encode: {why:?}"));
            return false;
        }
        true
    }

    fn sync_gpu_frame(&mut self, eff_scale: f32) -> bool {
        // Always drain pending compute ops up front so CPU fallbacks never leak queued staging buffers.
        let compute_ops = self.compute.drain_pending();
        let (pw, ph) = (self.phys_width, self.phys_height);
        if pw == 0 || ph == 0 {
            self.gpu_encoder.images_mut().clear_pending_gpu_pins();
            return false;
        }
        let has_target_compute = compute_ops.iter().any(|p| p.target_image().is_some());
        if has_target_compute {
            self.gpu_encoder.images_mut().set_pending_gpu_managed(
                compute_ops
                    .iter()
                    .filter_map(|p| p.target_image().map(|(id, _)| id)),
            );
        }
        let dmg_rects = self.renderer.last_damage_rects();
        // A target the device reallocates for this viewport holds none of the last frame: draw all of it.
        let kept = self.gpu.keeps_target([pw, ph]);
        let active = self.gpu_state.is_active();
        let base_damage = if std::mem::take(&mut self.gpu_force_full) || !kept || !active {
            FrameDamage::Full
        } else if dmg_rects.is_empty() {
            FrameDamage::None
        } else if (self.backdrop >= Backdrop::Translucent
            && matches!(
                self.gpu.capabilities().backend,
                GpuActiveBackend::Metal | GpuActiveBackend::D3d11
            ))
            || (dmg_rects.len() == 1
                && dmg_rects[0].x <= 0.0
                && dmg_rects[0].y <= 0.0
                && dmg_rects[0].w >= pw as f32
                && dmg_rects[0].h >= ph as f32)
        {
            FrameDamage::Full
        } else if dmg_rects.len() <= FrameDamage::MAX_TILES {
            let (mut tiles, mut len) = ([[0u32; 4]; FrameDamage::MAX_TILES], 0usize);
            for (t, r) in tiles.iter_mut().zip(self.renderer.damage_px(pw, ph)) {
                (*t, len) = (r, len + 1);
            }
            if len == 0 {
                FrameDamage::None
            } else {
                FrameDamage::Tiles { rects: tiles, len }
            }
        } else {
            FrameDamage::Full
        };
        // Whenever any compute op writes to a displayed target image, ALWAYS union that image's
        // screen rect into FrameDamage — even when `dmg_rects` was non-empty (e.g., moving playhead
        // or scrollbar tiles) — so pixels outside the playhead never stay frozen on an older render.
        let damage = if has_target_compute {
            union_compute_target_damage(
                &base_damage,
                compute_ops
                    .iter()
                    .filter_map(|p| p.target_image().map(|(id, _)| id)),
                |image_id| self.gpu_encoder.image_screen_rect(image_id),
            )
        } else {
            base_damage
        };
        let prepend_clear =
            matches!(damage, FrameDamage::Tiles { .. }).then_some(self.renderer.clear_color());
        if !matches!(damage, FrameDamage::None) {
            if let FrameDamage::Tiles { rects, len } = &damage {
                let mut cull = [[0.0f32; 4]; FrameDamage::MAX_TILES];
                for (dst, src) in cull.iter_mut().zip(&rects[..*len]) {
                    *dst = src.map(|v| v as f32);
                }
                self.gpu_encoder.set_cull_rects(&cull[..*len]);
            } else {
                self.gpu_encoder.set_cull(None);
            }
            if !self.encode_gpu(eff_scale, [pw, ph], prepend_clear) {
                self.gpu_encoder.images_mut().clear_pending_gpu_pins();
                return false;
            }
        }
        let damage =
            if matches!(damage, FrameDamage::Tiles { .. }) && self.gpu_encoder.atlas_reset() {
                FrameDamage::Full
            } else {
                damage
            };
        let damage = if let Some(merged) = damage.merged_bbox()
            && self.gpu_encoder.effects().merges_tiles()
        {
            self.gpu_encoder.set_cull(Some(merged.map(|v| v as f32)));
            if !self.encode_gpu(eff_scale, [pw, ph], prepend_clear) {
                self.gpu_encoder.images_mut().clear_pending_gpu_pins();
                return false;
            }
            if self.gpu_encoder.atlas_reset() {
                FrameDamage::Full
            } else {
                FrameDamage::from_tiles(&[merged]).unwrap_or(FrameDamage::Full)
            }
        } else {
            damage
        };
        let effects_toggled = !matches!(damage, FrameDamage::None)
            && self.encoder_has_effects() != self.last_gpu_had_effects;
        let damage = if let FrameDamage::Tiles { .. } = damage
            && (effects_toggled
                || self.gpu.needs_full_frame_effects(
                    &GpuFrame {
                        damage,
                        prims: self.gpu_encoder.prims(),
                        styles: self.gpu_encoder.styles(),
                        atlas_uploads: &[],
                        viewport: [pw, ph],
                        clear_color: None,
                        shaders: self.gpu_encoder.shaders(),
                    },
                    &self.gpu_encoder.effects(),
                )) {
            self.gpu_encoder.set_cull(None);
            if !self.encode_gpu(eff_scale, [pw, ph], None) {
                self.gpu_encoder.images_mut().clear_pending_gpu_pins();
                return false;
            }
            FrameDamage::Full
        } else {
            damage
        };
        let damage = if has_target_compute
            && matches!(damage, FrameDamage::Tiles { .. })
            && compute_ops
                .iter()
                .filter_map(PendingComputeOp::target_image)
                .any(|(id, sz)| self.gpu_encoder.images().slot_origin(id, sz).is_none())
        {
            self.gpu_encoder.set_cull(None);
            if !self.encode_gpu(eff_scale, [pw, ph], None) {
                self.gpu_encoder.images_mut().clear_pending_gpu_pins();
                return false;
            }
            FrameDamage::Full
        } else {
            damage
        };
        self.gpu_encoder.images_mut().clear_pending_gpu_pins();
        self.gpu.clear_queued_compute();
        let mut pending_receipts = Vec::with_capacity(compute_ops.len());
        let mut pending_uploads: Vec<(ComputeBufferId, u64)> = Vec::new();
        let fail_compute = |ed: &mut Self, msg: String| {
            eprintln!("morf GPU compute failed: {msg}");
            ed.fallbacks.compute_failed += 1;
            ed.compute.record_failure(msg);
            ed.gpu.clear_queued_compute();
            ed.gpu_state = GpuState::NeedsFull;
            ed.sync_compute_handle();
        };
        for pending in compute_ops {
            let (op, receipt, upload) = match pending {
                PendingComputeOp::Direct(op) => {
                    let receipt = match &op {
                        ComputeOp::Dispatch(d) => Some(ComputeReceipt {
                            pipeline: d.pipeline,
                            workgroups: d.workgroups,
                            gpu_ns: None,
                        }),
                        _ => None,
                    };
                    let upload = match &op {
                        ComputeOp::UploadBuffer(up) if !up.data.is_empty() => {
                            Some((up.buffer, up.data.len() as u64))
                        }
                        _ => None,
                    };
                    (op, receipt, upload)
                }
                PendingComputeOp::ImageDispatch {
                    image_id,
                    image_size,
                    build,
                } => {
                    let Some(origin) = self.gpu_encoder.images().slot_origin(image_id, image_size)
                    else {
                        fail_compute(
                            self,
                            format!(
                                "compute image {image_id} ({image_size:?}) missing from IMAGES atlas"
                            ),
                        );
                        return false;
                    };
                    let slot = ImageAtlasSlot {
                        atlas: AtlasTextureId::IMAGES,
                        origin,
                        size: image_size,
                    };
                    let dispatch = match build(slot) {
                        Ok(d) => d,
                        Err(msg) => {
                            fail_compute(self, msg);
                            return false;
                        }
                    };
                    let r = ComputeReceipt {
                        pipeline: dispatch.pipeline,
                        workgroups: dispatch.workgroups,
                        gpu_ns: None,
                    };
                    (ComputeOp::Dispatch(dispatch), Some(r), None)
                }
            };
            if let Err(e) = self.gpu.queue_compute_op(op) {
                fail_compute(self, format!("queue_compute_op failed: {e}"));
                return false;
            }
            if let Some(r) = receipt {
                pending_receipts.push(r);
            }
            if let Some(u) = upload {
                pending_uploads.push(u);
            }
        }
        let has_queued_compute = !pending_receipts.is_empty() || !pending_uploads.is_empty();
        self.sync_compute_handle();
        let mut damage = damage;
        let mut image_uploads = self.gpu_encoder.images().pending_bytes() > 0;
        let mut data_uploads = self.gpu_encoder.data().pending_bytes() > 0;
        let mut has_records = self.gpu_encoder.record_arena().has_pending();
        let submit_res = {
            let mut uploads: Vec<_> = glyph_curve_uploads(
                self.gpu_encoder.glyph_curves_mut(),
                AtlasTextureId::GLYPH_CURVES,
                &mut self.curve_staging,
            )
            .into_iter()
            .collect();
            uploads.extend(ramp_atlas_uploads(
                self.gpu_encoder.ramp_atlas_mut(),
                AtlasTextureId::COLOR_RAMP,
                &mut self.ramp_staging,
            ));
            uploads.extend(self.gpu_encoder.images().uploads(AtlasTextureId::IMAGES));
            uploads.extend(self.gpu_encoder.data().uploads(AtlasTextureId::SHADER_DATA));
            // Nothing changed: an attached swapchain already shows the last frame, so the CPU blit must not draw over it.
            if matches!(damage, FrameDamage::None)
                && uploads.is_empty()
                && !has_records
                && !has_queued_compute
            {
                return self.gpu_target();
            }
            let (prims, styles) = if matches!(damage, FrameDamage::None) {
                (&[][..], &[][..])
            } else {
                (self.gpu_encoder.prims(), self.gpu_encoder.styles())
            };
            let clear_color = matches!(damage, FrameDamage::Full).then(|| {
                self.gpu_encoder
                    .cover()
                    .unwrap_or(self.renderer.clear_color())
            });
            #[cfg(feature = "hot-reload")]
            let resolved_shaders = self.hot_reload.resolve_gpu_list(self.gpu_encoder.shaders());
            #[cfg(feature = "hot-reload")]
            let shaders = resolved_shaders.as_slice();
            #[cfg(not(feature = "hot-reload"))]
            let shaders = self.gpu_encoder.shaders();
            let rec_uploads: Vec<_> = if has_records {
                self.gpu_encoder.record_arena().pending_uploads().collect()
            } else {
                Vec::new()
            };
            let fx = self.gpu_encoder.effects();
            match self.gpu.submit_frame_full(
                &GpuFrame {
                    damage,
                    prims,
                    styles,
                    atlas_uploads: &uploads,
                    viewport: [pw, ph],
                    clear_color,
                    shaders,
                },
                &rec_uploads,
                &fx,
            ) {
                Err(GpuSubmitError::Ffi(FfiError::NeedsFullFrame))
                    if !matches!(damage, FrameDamage::Full) =>
                {
                    // Preserve any already-drained glyph/ramp uploads before re-encoding in full.
                    let saved: Vec<(AtlasTextureId, AtlasFormat, AtlasUploadRect, u32, Vec<u8>)> =
                        uploads
                            .iter()
                            .filter(|u| {
                                matches!(
                                    u.texture,
                                    AtlasTextureId::GLYPH_CURVES | AtlasTextureId::COLOR_RAMP
                                )
                            })
                            .map(|u| {
                                (
                                    u.texture,
                                    u.format,
                                    u.rect,
                                    u.bytes_per_row,
                                    u.bytes.to_vec(),
                                )
                            })
                            .collect();
                    drop((rec_uploads, uploads));
                    self.gpu_encoder.set_cull(None);
                    if !self.encode_gpu(eff_scale, [pw, ph], None) {
                        self.gpu.clear_queued_compute();
                        if has_queued_compute {
                            self.fallbacks.compute_failed += 1;
                            self.compute.record_failure(
                                "full-frame retry encode failed with queued compute".to_owned(),
                            );
                        }
                        return false;
                    }
                    damage = FrameDamage::Full;
                    image_uploads = self.gpu_encoder.images().pending_bytes() > 0;
                    data_uploads = self.gpu_encoder.data().pending_bytes() > 0;
                    has_records = self.gpu_encoder.record_arena().has_pending();
                    let mut retry_uploads: Vec<AtlasUploadDesc<'_>> = saved
                        .iter()
                        .map(
                            |(texture, format, rect, bytes_per_row, bytes)| AtlasUploadDesc {
                                texture: *texture,
                                format: *format,
                                rect: *rect,
                                bytes_per_row: *bytes_per_row,
                                bytes: bytes.as_slice(),
                            },
                        )
                        .collect();
                    retry_uploads.extend(glyph_curve_uploads(
                        self.gpu_encoder.glyph_curves_mut(),
                        AtlasTextureId::GLYPH_CURVES,
                        &mut self.curve_staging,
                    ));
                    retry_uploads.extend(ramp_atlas_uploads(
                        self.gpu_encoder.ramp_atlas_mut(),
                        AtlasTextureId::COLOR_RAMP,
                        &mut self.ramp_staging,
                    ));
                    retry_uploads.extend(self.gpu_encoder.images().uploads(AtlasTextureId::IMAGES));
                    retry_uploads
                        .extend(self.gpu_encoder.data().uploads(AtlasTextureId::SHADER_DATA));
                    let clear_color = Some(
                        self.gpu_encoder
                            .cover()
                            .unwrap_or(self.renderer.clear_color()),
                    );
                    #[cfg(feature = "hot-reload")]
                    let resolved_shaders =
                        self.hot_reload.resolve_gpu_list(self.gpu_encoder.shaders());
                    #[cfg(feature = "hot-reload")]
                    let shaders = resolved_shaders.as_slice();
                    #[cfg(not(feature = "hot-reload"))]
                    let shaders = self.gpu_encoder.shaders();
                    let rec_uploads: Vec<_> = if has_records {
                        self.gpu_encoder.record_arena().pending_uploads().collect()
                    } else {
                        Vec::new()
                    };
                    let fx = self.gpu_encoder.effects();
                    self.gpu.submit_frame_full(
                        &GpuFrame {
                            damage,
                            prims: self.gpu_encoder.prims(),
                            styles: self.gpu_encoder.styles(),
                            atlas_uploads: &retry_uploads,
                            viewport: [pw, ph],
                            clear_color,
                            shaders,
                        },
                        &rec_uploads,
                        &fx,
                    )
                }
                res => res,
            }
        };
        match submit_res {
            Ok(receipt) => {
                self.last_gpu_receipt = Some(receipt);
                if receipt.hardware_dispatched {
                    self.gpu_state = GpuState::Active;
                    self.gpu_reattach_attempts = 0;
                    if !matches!(damage, FrameDamage::None) {
                        self.last_gpu_had_effects = self.encoder_has_effects();
                    }
                    self.compute.record_upload_bytes(&pending_uploads);
                    for r in pending_receipts {
                        self.compute.record_receipt(r);
                    }
                    if image_uploads {
                        self.gpu_encoder.images_mut().sent();
                    }
                    if data_uploads {
                        self.gpu_encoder.data_mut().sent();
                    }
                    if has_records {
                        self.gpu_encoder.records_sent();
                    }
                } else {
                    if has_queued_compute {
                        self.gpu.clear_queued_compute();
                        self.fallbacks.compute_failed += 1;
                        self.compute.record_failure(
                            "frame fell back from hardware GPU before compute ran".to_owned(),
                        );
                    }
                    if self.gpu.capabilities().backend == GpuActiveBackend::ParallelCpu {
                        self.detach_gpu_surface("backend degraded to ParallelCpu");
                    }
                    self.fallbacks.not_dispatched += 1;
                    self.record_gpu_failure(
                        "gpu.submit_not_dispatched",
                        &format!(
                            "{:?}: frame not hardware-dispatched",
                            self.gpu.capabilities().backend
                        ),
                    );
                    self.enter_cpu_fallback(
                        FallbackCause::NotDispatched,
                        0,
                        "frame not hardware-dispatched",
                    );
                }
                receipt.hardware_dispatched
            }
            Err(e) => {
                self.gpu.clear_queued_compute();
                if has_queued_compute {
                    self.fallbacks.compute_failed += 1;
                    self.compute
                        .record_failure(format!("submit_frame failed with queued compute: {e}"));
                }
                let backend_is_cpu =
                    self.gpu.capabilities().backend == GpuActiveBackend::ParallelCpu;
                let hard_fatal = backend_is_cpu
                    || matches!(
                        e,
                        GpuSubmitError::Ffi(
                            FfiError::Vulkan { .. } | FfiError::NoHardwareAdapter(_)
                        )
                    );
                let transient_backend =
                    !hard_fatal && matches!(e, GpuSubmitError::Ffi(FfiError::Backend(_)));
                if hard_fatal {
                    self.gpu_surface_needs_reattach = false;
                    self.detach_gpu_surface(&format!("fatal submit error: {e}"));
                } else if transient_backend {
                    if self.gpu_reattach_attempts < MAX_GPU_REATTACH_ATTEMPTS {
                        if matches!(
                            self.window.raw_surface_handle(),
                            Some(RawSurfaceHandle::Win32 { .. })
                        ) {
                            self.detach_win32_gpu_surface_for_cpu_fallback();
                        } else {
                            self.detach_gpu_surface(&format!(
                                "transient backend submit error: {e}"
                            ));
                            self.gpu_surface_needs_reattach = true;
                        }
                    } else {
                        self.gpu_surface_needs_reattach = false;
                        self.detach_gpu_surface(&format!("backend submit retries exhausted: {e}"));
                    }
                }
                self.fallbacks.submit_failed += 1;
                let detail = format!(
                    "{:?}: submit_frame failed: {e}",
                    self.gpu.capabilities().backend
                );
                self.record_gpu_failure("gpu.submit_failed", &detail);
                self.enter_cpu_fallback(
                    FallbackCause::SubmitFailed,
                    0,
                    &format!("submit_frame failed: {e}"),
                );
                false
            }
        }
    }

    /// Frames presented from the CPU pixmap because the GPU did not draw them, by reason.
    #[must_use]
    pub const fn fallback_counts(&self) -> FallbackCounts {
        self.fallbacks
    }

    #[must_use]
    pub const fn close_requested(&self) -> bool {
        self.close_requested
    }
    #[must_use]
    pub const fn gpu_backend(&self) -> GpuActiveBackend {
        self.gpu.capabilities().backend
    }
    #[must_use]
    pub const fn gpu_surface_attached(&self) -> bool {
        self.gpu_surface_attached
    }
    /// Whether CPU presentation was forced (`MORF_FORCE_CPU=1`, tripped crash sentinel, or atlas registration failure).
    #[must_use]
    pub const fn gpu_forced_cpu_mode(&self) -> bool {
        self.gpu_force_cpu
    }
    /// Sets the HDR present pass. Without a surface, a config makes the offscreen present image the frame: the
    /// CPU then only diffs for damage, exactly as with a swapchain (benchmarks, GPU screenshots).
    pub fn set_present_config(&mut self, config: Option<PresentConfig>) {
        self.gpu_offscreen = config.is_some() && !self.gpu_surface_attached && !self.gpu_force_cpu;
        // The offscreen image has never shown a frame of this scene: the next tick draws a full GPU frame, even
        // when nothing in the scene changed.
        if self.gpu_offscreen {
            self.gpu_state = GpuState::NeedsFull;
            self.gpu_force_full = true;
            self.driver.mark_dirty();
        }
        self.gpu.set_present_config(config);
        self.sync_compute_handle();
    }
    fn sync_compute_handle(&mut self) {
        let cap = self.gpu.compute_capability();
        let avail = !self.gpu_force_cpu && cap.supported && self.gpu_target();
        self.compute
            .sync_status(cap, avail, self.gpu_encoder.images().reset_count());
    }
    /// Editor-thread handle for submitting generic zero-readback GPU compute passes into `AtlasTextureId::IMAGES`.
    #[must_use]
    pub fn compute_handle(&self) -> GpuComputeHandle {
        self.compute.clone()
    }
    /// Hardware compute capability of the active native GPU backend.
    #[must_use]
    pub fn compute_capability(&mut self) -> ComputeCapability {
        self.gpu.compute_capability()
    }
    /// Whether generic zero-readback GPU compute dispatch is supported by this editor's GPU backend.
    #[must_use]
    pub fn supports_compute(&mut self) -> bool {
        self.gpu.supports_compute()
    }
    /// Registers a GPU atlas texture on the active [`GpuPresenter`] (e.g. `AtlasTextureId::COMPUTE_TARGET`).
    pub fn register_atlas(&mut self, desc: AtlasTextureDesc) -> Result<(), FfiError> {
        let id = desc.id;
        let res = self.gpu.register_atlas(desc);
        if let Err(err) = &res {
            let detail = format!("atlas {id:?}: {err}");
            diagnostics::log_event("error", "gpu.atlas_register_failed", &detail);
            self.record_gpu_failure("gpu.atlas_register_failed", &detail);
        }
        res
    }
    /// Whether a GPU image (swapchain or offscreen present) is the frame the editor shows.
    const fn gpu_target(&self) -> bool {
        self.gpu_surface_attached || self.gpu_offscreen
    }
    #[must_use]
    pub const fn last_gpu_receipt(&self) -> Option<GpuSubmitReceipt> {
        self.last_gpu_receipt
    }
    #[must_use]
    pub const fn gpu_presenter(&self) -> &GpuPresenter {
        &self.gpu
    }
    #[must_use]
    pub const fn gpu_presenter_mut(&mut self) -> &mut GpuPresenter {
        &mut self.gpu
    }
    #[must_use]
    pub const fn gpu_encoder(&self) -> &GpuSceneEncoder {
        &self.gpu_encoder
    }
    /// The CPU pixmap: the frame on CPU-presented and offscreen frames (stale while the swapchain draws).
    #[must_use]
    pub const fn pixmap(&self) -> &Pixmap {
        &self.pixmap
    }
    #[must_use]
    pub const fn callback_guard(&self) -> &CallbackGuard {
        &self.guard
    }
    pub fn close(self) {}
}

const fn map_button(btn: u8) -> Button {
    match btn {
        2 => Button::Middle,
        3 => Button::Secondary,
        _ => Button::Primary,
    }
}
const fn map_mods(m: NativeMods) -> Mods {
    Mods {
        shift: m.shift,
        ctrl: m.ctrl,
        alt: m.alt,
        meta: m.meta,
    }
}

const fn map_key(key: NativeKey) -> Option<Key> {
    Some(match key {
        NativeKey::Char(c) => Key::Char(c),
        NativeKey::Enter => Key::Enter,
        NativeKey::Escape => Key::Escape,
        NativeKey::Backspace => Key::Backspace,
        NativeKey::Delete => Key::Delete,
        NativeKey::Tab => Key::Tab,
        NativeKey::Left => Key::Left,
        NativeKey::Right => Key::Right,
        NativeKey::Up => Key::Up,
        NativeKey::Down => Key::Down,
        NativeKey::Home => Key::Home,
        NativeKey::End => Key::End,
        NativeKey::Space => Key::Space,
        NativeKey::PageUp | NativeKey::PageDown | NativeKey::Unknown(_) => return None,
    })
}

/// True iff `key` represents a pure modifier virtual key (Win32 VKs or XKB modifier keysyms)
/// that must never evict keyboard focus when reported in `NativeEvent::KeyPassed`.
const fn is_modifier_native_key(key: NativeKey) -> bool {
    matches!(
        key,
        NativeKey::Unknown(0x10..=0x12 | 0x5B | 0x5C | 0xA0..=0xA5 | 0xFFE1..=0xFFEE)
    )
}

/// Unions every compute `target_image` screen rect into `damage`, merging overlapping tiles into
/// pairwise-disjoint rects so neither translucent double-blending nor stale pixels outside partial
/// UI damage (e.g. a moving playhead) can occur. Escalates to [`FrameDamage::Full`] if any target
/// image's screen rect is unknown or if the union would exceed [`FrameDamage::MAX_TILES`].
fn union_compute_target_damage(
    damage: &FrameDamage,
    target_ids: impl IntoIterator<Item = u64>,
    screen_rect: impl Fn(u64) -> Option<[u32; 4]>,
) -> FrameDamage {
    let (mut tiles, mut len) = match *damage {
        FrameDamage::Full => return FrameDamage::Full,
        FrameDamage::None => ([[0u32; 4]; FrameDamage::MAX_TILES], 0usize),
        FrameDamage::Tiles { rects, len } => (rects, len.min(FrameDamage::MAX_TILES)),
    };
    let mut seen_ids = [0u64; FrameDamage::MAX_TILES];
    let mut seen_len = 0usize;
    let overlaps = |a: [u32; 4], b: [u32; 4]| {
        let (ax1, ay1) = (a[0].saturating_add(a[2]), a[1].saturating_add(a[3]));
        let (bx1, by1) = (b[0].saturating_add(b[2]), b[1].saturating_add(b[3]));
        a[0] < bx1 && b[0] < ax1 && a[1] < by1 && b[1] < ay1
    };
    let merge = |a: [u32; 4], b: [u32; 4]| {
        let x0 = a[0].min(b[0]);
        let y0 = a[1].min(b[1]);
        let x1 = a[0].saturating_add(a[2]).max(b[0].saturating_add(b[2]));
        let y1 = a[1].saturating_add(a[3]).max(b[1].saturating_add(b[3]));
        [x0, y0, x1 - x0, y1 - y0]
    };
    for image_id in target_ids {
        if seen_ids[..seen_len].contains(&image_id) {
            continue;
        }
        if seen_len >= seen_ids.len() {
            return FrameDamage::Full;
        }
        seen_ids[seen_len] = image_id;
        seen_len += 1;
        let Some(mut r) = screen_rect(image_id) else {
            return FrameDamage::Full;
        };
        if r[2] == 0 || r[3] == 0 {
            return FrameDamage::Full;
        }
        // Merge with any overlapping existing tile to guarantee disjoint scissors & save slots.
        loop {
            let mut merged_any = false;
            let mut i = 0;
            while i < len {
                if overlaps(tiles[i], r) {
                    r = merge(tiles[i], r);
                    len -= 1;
                    tiles[i] = tiles[len];
                    merged_any = true;
                } else {
                    i += 1;
                }
            }
            if !merged_any {
                break;
            }
        }
        if len >= FrameDamage::MAX_TILES {
            return FrameDamage::Full;
        }
        tiles[len] = r;
        len += 1;
    }
    if len == 0 {
        FrameDamage::Full
    } else {
        FrameDamage::Tiles { rects: tiles, len }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::probe;
    use morf::prelude::{block, col, row, spacer, text};

    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    enum TestParam {
        Gain,
        Mix,
    }
    impl ParamIndex for TestParam {
        const COUNT: usize = 2;
        fn index(self) -> usize {
            match self {
                Self::Gain => 0,
                Self::Mix => 1,
            }
        }
    }

    struct DemoView {
        bridge: Bridge,
        drive: f32,
    }
    impl View for DemoView {
        fn build(&mut self, ui: &mut Ui) -> morf::El {
            self.drive = self.bridge.get_param(0);
            let (k, changed) = probe::drag(ui, "drive", &mut self.drive, (52.0, 60.0));
            if changed {
                self.bridge.set_param(0, self.drive);
            }
            row([text("DEMO"), k]).pad(8.0)
        }
        fn changed(&mut self) -> bool {
            self.bridge.take_dirty()
        }
    }

    #[derive(Default)]
    struct HiDpiRightButtonView {
        clicks: usize,
    }
    impl View for HiDpiRightButtonView {
        fn build(&mut self, ui: &mut Ui) -> morf::El {
            if ui.clicked("right_btn") {
                self.clicks += 1;
            }
            col([
                spacer().h(64.0),
                row([
                    spacer().w(220.0),
                    block(200.0, 80.0)
                        .fill(morf::Color::from_rgb8(200, 200, 200))
                        .focusable()
                        .id("right_btn"),
                ]),
            ])
        }
    }

    #[derive(Default)]
    struct TextEditView {
        value: String,
    }
    impl View for TextEditView {
        fn build(&mut self, ui: &mut Ui) -> morf::El {
            row([probe::text(
                ui,
                "preset_name",
                &mut self.value,
                (200.0, 32.0),
            )])
            .pad(8.0)
        }
    }

    struct PanickingView;
    impl View for PanickingView {
        fn build(&mut self, _ui: &mut Ui) -> morf::El {
            panic!("simulated plugin ui panic");
        }
    }

    struct MinSizedView;
    impl View for MinSizedView {
        fn build(&mut self, _ui: &mut Ui) -> morf::El {
            row([text("MIN")]).min_w(200.0).min_h(120.0)
        }
    }

    fn max_rgb_diff(a: [u8; 4], b: [u8; 4]) -> u8 {
        a[0].abs_diff(b[0])
            .max(a[1].abs_diff(b[1]))
            .max(a[2].abs_diff(b[2]))
    }
    fn open_ed<V: View>(w: u32, h: u32, scale: f64, view: V) -> MorfEditor<V> {
        let mut ed =
            MorfEditor::open(ParentWindow::Headless, w, h, scale, "T", view).expect("open");
        assert!(ed.tick(1.0 / 60.0).expect("init"));
        ed
    }
    fn click<V: View>(ed: &mut MorfEditor<V>, x: f32, y: f32) -> bool {
        let m = NativeMods::default();
        ed.handle_event(NativeEvent::PointerDown(1, x, y, m))
            .expect("down");
        ed.handle_event(NativeEvent::PointerUp(1, x, y, m))
            .expect("up");
        ed.tick(1.0 / 60.0).expect("click tick")
    }
    fn key_down<V: View>(ed: &mut MorfEditor<V>, key: NativeKey, text: &str, mods: NativeMods) {
        ed.handle_event(NativeEvent::KeyDown {
            key,
            text: text.into(),
            mods,
        })
        .expect("key");
    }

    #[test]
    fn hidpi_2x_editor_renders_full_880x312_pixmap_and_clicks_align() {
        let mut ed = open_ed(440, 156, 2.0, HiDpiRightButtonView::default());
        assert_eq!((ed.pixmap.width(), ed.pixmap.height()), (880, 312));
        let bg = ed.pixmap.pixel(0, 0);
        let non_bg_far: usize = (201..312)
            .flat_map(|y| (501..880).map(move |x| (x, y)))
            .filter(|&(x, y)| max_rgb_diff(ed.pixmap.pixel(x, y), bg) > 8)
            .count();
        assert!(
            non_bg_far > 100,
            "expected rendered pixels past x > 500, y > 200 (got {non_bg_far})"
        );
        let m = NativeMods::default();
        ed.handle_event(NativeEvent::PointerDown(1, 600.0, 220.0, m))
            .expect("down");
        assert!(ed.tick(1.0 / 60.0).expect("down tick"));
        ed.handle_event(NativeEvent::PointerUp(1, 600.0, 220.0, m))
            .expect("up");
        assert!(ed.tick(1.0 / 60.0).expect("up tick"));
        assert_eq!(
            ed.driver().view().clicks,
            1,
            "physical (600, 220) at 2x must click right-side button"
        );
        ed.handle_event(NativeEvent::ScaleChanged(1.5))
            .expect("scale change");
        assert!(ed.tick(1.0 / 60.0).expect("scale tick"));
        assert_eq!((ed.pixmap.width(), ed.pixmap.height()), (660, 234));
        assert!(ed.min_size().w >= 0.0 && ed.min_size().h >= 0.0);
        ed.close();
    }

    #[test]
    fn keyboard_typing_clipboard_paste_and_copy_roundtrip() {
        let mut ed = open_ed(320, 96, 1.0, TextEditView::default());
        let r = ed
            .driver()
            .ui()
            .rect("preset_name")
            .expect("text_input rect");
        let no_mods = NativeMods::default();
        assert!(click(&mut ed, r.x + r.w * 0.5, r.y + r.h * 0.5));
        for ch in ['H', 'i', ' '] {
            let key = if ch == ' ' {
                NativeKey::Space
            } else {
                NativeKey::Char(ch)
            };
            key_down(&mut ed, key, &ch.to_string(), no_mods);
            ed.handle_event(NativeEvent::KeyUp { key, mods: no_mods })
                .expect("key up");
        }
        assert!(ed.tick(1.0 / 60.0).expect("type tick") && ed.driver().view().value == "Hi ");
        ed.window_mut().clipboard_set("MORF");
        let ctrl = NativeMods {
            ctrl: true,
            ..NativeMods::default()
        };
        key_down(&mut ed, NativeKey::Char('v'), "v", ctrl);
        assert!(ed.tick(1.0 / 60.0).expect("paste tick") && ed.driver().view().value == "Hi MORF");
        ed.window_mut().clipboard_set("");
        key_down(&mut ed, NativeKey::Char('a'), "a", ctrl);
        key_down(&mut ed, NativeKey::Char('c'), "c", ctrl);
        assert!(
            ed.tick(1.0 / 60.0).expect("copy tick")
                && ed.window().clipboard_get().as_deref() == Some("Hi MORF")
        );
        ed.handle_event(NativeEvent::PointerLeave).expect("leave");
        assert!(ed.input.pos.is_none());
        ed.handle_event(NativeEvent::FocusChanged(false))
            .expect("blur");
        assert!(ed.input.buttons.is_empty());
        ed.close();
    }

    #[test]
    fn typed_bridge_edit_brackets_host_sync_and_cancel_active() {
        fn assert_send_sync<T: Send + Sync>() {}
        assert_send_sync::<TypedBridge<TestParam>>();
        let (bridge, mut edits) = (TypedBridge::<TestParam>::new(2), Vec::new());
        let ui = bridge.clone();
        ui.end_edit(TestParam::Gain);
        ui.begin_edit(TestParam::Gain);
        ui.begin_edit(TestParam::Gain);
        for v in [f32::NAN, -0.0, 0.75, 0.75] {
            ui.set_param(TestParam::Gain, v);
        }
        ui.end_edit(TestParam::Gain);
        ui.end_edit(TestParam::Gain);
        assert!(
            (bridge.get_param(TestParam::Gain) - 0.75).abs() < 1e-6
                && bridge.take_dirty()
                && !bridge.take_dirty()
        );
        assert!(bridge.try_drain_edits(&mut edits));
        assert_eq!(
            edits,
            vec![
                ParamEdit::Begin(TestParam::Gain),
                ParamEdit::Set(TestParam::Gain, 0.75),
                ParamEdit::End(TestParam::Gain)
            ]
        );
        edits.clear();
        {
            let _guard = bridge.edits.lock().expect("lock");
            assert!(!bridge.try_drain_edits(&mut edits));
        }
        bridge.set_from_host(TestParam::Mix, 0.5);
        assert!((ui.get_param(TestParam::Mix) - 0.5).abs() < 1e-6 && ui.take_dirty());
        bridge.drain_edits(&mut edits);
        assert!(
            edits.is_empty(),
            "set_from_host must not echo edits back to host"
        );
        bridge.push_meter(1, 0.42);
        assert!((ui.read_meter(1) - 0.42).abs() < 1e-6);
        ui.begin_edit(TestParam::Mix);
        bridge.drain_edits(&mut edits);
        assert_eq!(edits, vec![ParamEdit::Begin(TestParam::Mix)]);
        edits.clear();
        ui.cancel_active_edits();
        bridge.drain_edits(&mut edits);
        assert_eq!(edits, vec![ParamEdit::End(TestParam::Mix)]);
        edits.clear();
        ui.cancel_active_edits();
        bridge.drain_edits(&mut edits);
        assert!(edits.is_empty());
    }

    #[test]
    fn editor_drag_wheel_scale_and_expose_behavior() {
        let audio = Bridge::new(1, 1);
        audio.set_param(0, f32::NAN);
        audio.set_param(0, -0.0);
        assert_eq!(audio.get_param(0).to_bits(), 0.0f32.to_bits());
        let mut ed = open_ed(
            200,
            100,
            2.0,
            DemoView {
                bridge: audio.clone(),
                drive: 0.0,
            },
        );
        assert_eq!(
            ed.window().headless_pixels().expect("pixels").len(),
            400 * 200 * 4
        );
        let r = ed.driver().ui().rect("drive").expect("knob");
        let (cx, cy, m) = (
            (r.x + r.w * 0.5) * 2.0,
            (r.y + r.h * 0.5) * 2.0,
            NativeMods::default(),
        );
        for ev in [
            NativeEvent::PointerDown(1, cx, cy, m),
            NativeEvent::PointerMove(cx, cy - 96.0, m),
            NativeEvent::PointerUp(1, cx, cy - 96.0, m),
        ] {
            ed.handle_event(ev).expect("event");
            assert!(ed.tick(0.016).expect("tick"));
        }
        assert!(
            ed.driver().view().drive > 0.1
                && audio.get_param(0) > 0.1
                && ed.input.buttons.is_empty()
        );
        let frame_edits = ed.drain_frame_edits();
        assert!(
            frame_edits
                .iter()
                .any(|(id, e)| id == "drive" && *e == Edit::Begin)
                && frame_edits
                    .iter()
                    .any(|(id, e)| id == "drive" && *e == Edit::End)
        );
        ed.handle_event(NativeEvent::Wheel(0.0, 1.0, m))
            .expect("wheel");
        assert!(ed.input.buttons.is_empty() && ed.tick(0.016).expect("wheel tick"));
        assert!(
            ed.handle_event(NativeEvent::Expose).expect("expose")
                && ed.window().headless_pixels() == Some(ed.pixmap.data())
        );
        ed.handle_event(NativeEvent::CloseRequested)
            .expect("close req");
        assert!(ed.close_requested());
        ed.close();
    }

    #[test]
    fn focus_changed_true_hands_back_focus_on_non_text_click_and_unhandled_space() {
        let mut ed = open_ed(320, 120, 1.0, TextEditView::default());
        assert!(!ed.keyboard_focused);
        ed.handle_event(NativeEvent::FocusChanged(true))
            .expect("focus gain");
        assert!(ed.keyboard_focused);
        let _ = click(&mut ed, 300.0, 100.0);
        assert!(
            !ed.keyboard_focused,
            "clicking non-text widget must hand keyboard focus back"
        );
        ed.handle_event(NativeEvent::FocusChanged(true))
            .expect("focus gain 2");
        assert!(ed.keyboard_focused);
        key_down(&mut ed, NativeKey::Space, " ", NativeMods::default());
        assert!(
            !ed.keyboard_focused,
            "unhandled Spacebar must hand keyboard focus back"
        );
        let r = ed
            .driver()
            .ui()
            .rect("preset_name")
            .expect("text_input rect");
        assert!(click(&mut ed, r.x + r.w * 0.5, r.y + r.h * 0.5) && ed.keyboard_focused);
        assert!(click(&mut ed, 300.0, 100.0) && !ed.keyboard_focused);
        ed.close();
    }

    #[test]
    fn callback_guard_catches_panicking_view_and_exposes_gpu_backend_and_refresh_hz() {
        let mut ed = MorfEditor::open(ParentWindow::Headless, 160, 96, 1.0, "Guard", PanickingView)
            .expect("open");
        assert_eq!(ed.gpu_backend(), ed.gpu.capabilities().backend);
        assert!(matches!(
            ed.gpu_backend(),
            GpuActiveBackend::ParallelCpu
                | GpuActiveBackend::Vulkan
                | GpuActiveBackend::Metal
                | GpuActiveBackend::D3d11
        ));
        assert!((ed.window().refresh_hz() - 60.0).abs() < f64::EPSILON);
        assert!(
            !ed.tick(1.0 / 60.0)
                .expect("panicking tick must not crash host")
                && ed.callback_guard().panic_count == 1
        );
        assert!(
            ed.callback_guard()
                .last_panic
                .as_ref()
                .is_some_and(|p| p.message.contains("simulated plugin ui panic"))
        );
        ed.handle_event(NativeEvent::CloseRequested)
            .expect("close req");
        ed.run(&AtomicBool::new(false))
            .expect("run returns once close is requested");
        ed.close();
    }

    #[test]
    fn below_min_size_resize_crops_pixmap_without_shrinking_layout() {
        let mut ed = open_ed(320, 160, 1.0, MinSizedView);
        let (min_w, min_h) = ed.min_size_u32();
        assert!(min_w >= 200 && min_h >= 120);
        ed.handle_event(NativeEvent::Resize(60, 20))
            .expect("below-min resize");
        // Immediately after NativeEvent::Resize, logical and physical remain 1:1 synced (no silent logical-only inflation).
        assert_eq!(
            ((ed.width, ed.height), (ed.phys_width, ed.phys_height)),
            ((60, 20), (60, 20))
        );
        // On tick, grow-to-minimum resizes logical, physical, window, and pixmap atomically in lockstep.
        assert!(ed.tick(1.0 / 60.0).expect("tick after resize"));
        assert_eq!(
            (
                (ed.width, ed.height),
                (ed.pixmap.width(), ed.pixmap.height())
            ),
            ((min_w, min_h), (min_w, min_h))
        );
        assert_eq!(
            ed.window().headless_pixels().expect("pixels").len(),
            (min_w * min_h * 4) as usize
        );
        ed.close();
    }

    #[test]
    fn escape_and_release_focus_to_parent_hand_back_keyboard_focus() {
        let mut ed = open_ed(320, 120, 1.0, TextEditView::default());
        ed.handle_event(NativeEvent::FocusChanged(true))
            .expect("focus");
        assert!(ed.keyboard_focused);
        key_down(&mut ed, NativeKey::Escape, "", NativeMods::default());
        assert!(
            !ed.keyboard_focused,
            "Esc must hand keyboard focus back to parent"
        );
        ed.handle_event(NativeEvent::FocusChanged(true))
            .expect("focus 2");
        assert!(ed.keyboard_focused);
        ed.release_focus_to_parent();
        assert!(!ed.keyboard_focused);
        ed.close();
    }

    #[test]
    fn focus_release_defers_during_drag_and_ignores_self_blur() {
        let mut ed = open_ed(320, 120, 1.0, TextEditView::default());
        let (r, m) = (
            ed.driver().ui().rect("preset_name").expect("rect"),
            NativeMods::default(),
        );
        assert!(click(&mut ed, r.x + 8.0, r.y + 8.0) && ed.keyboard_focused);
        ed.handle_event(NativeEvent::PointerDown(1, 300.0, 100.0, m))
            .expect("outside down");
        let _ = ed.tick(1.0 / 60.0).expect("drag tick");
        assert!(
            ed.keyboard_focused && !ed.input.buttons.is_empty(),
            "must defer focus release while pointer button is down"
        );
        ed.handle_event(NativeEvent::PointerUp(1, 300.0, 100.0, m))
            .expect("outside up");
        let _ = ed.tick(1.0 / 60.0).expect("release tick");
        assert!(!ed.keyboard_focused && ed.self_releasing_focus);
        ed.handle_event(NativeEvent::PointerDown(1, 300.0, 100.0, m))
            .expect("redown");
        ed.handle_event(NativeEvent::FocusChanged(false))
            .expect("self blur");
        assert!(
            !ed.input.buttons.is_empty(),
            "self-triggered FocusChanged(false) must not clear buttons"
        );
        ed.handle_event(NativeEvent::FocusChanged(false))
            .expect("ext blur");
        assert!(
            ed.input.buttons.is_empty(),
            "external FocusChanged(false) must clear buttons"
        );
        ed.close();
    }

    #[test]
    fn resize_and_scale_changed_update_min_size_clamp_scale_and_keep_window_pixmap_in_sync() {
        let mut ed = open_ed(320, 160, 1.0, MinSizedView);
        let (min_w, min_h) = ed.min_size_u32();
        ed.resize(60, 20, 2.0);
        assert_eq!(
            ed.window().min_size(),
            Some((physical_dim(min_w, 2.0), physical_dim(min_h, 2.0)))
        );
        assert_eq!(
            (
                ed.window().size(),
                (ed.pixmap.width(), ed.pixmap.height()),
                (ed.width, ed.height)
            ),
            ((120, 40), (120, 40), (60, 20))
        );
        for (req, expected) in [(20.0, 8.0), (0.05, 0.25)] {
            ed.handle_event(NativeEvent::ScaleChanged(req))
                .expect("scale");
            assert!(
                (ed.scale - expected).abs() < f64::EPSILON
                    && ed.window().min_size()
                        == Some((physical_dim(min_w, expected), physical_dim(min_h, expected)))
                    && ed.window().size() == (ed.pixmap.width(), ed.pixmap.height())
            );
        }
        ed.close();
    }

    #[test]
    fn bounded_min_size_is_zoom_aware_and_host_scale_override_blocks_os_dpi_clobber() {
        let mut ed = open_ed(400, 300, 1.0, MinSizedView);
        ed.set_resize_policy(morf::ResizePolicy::default());
        ed.set_user_scale_override(Some(1.5));
        assert!(ed.tick(1.0 / 60.0).expect("tick with 1.5x user scale"));
        // MinSizedView has 200x120 layout floor -> at 1.5x zoom, bounded_min_size is 300x180.
        let (bmw, bmh) = ed.bounded_min_size();
        assert!(
            bmw >= 300 && bmh >= 180,
            "expected >= (300, 180), got ({bmw}, {bmh})"
        );

        // Explicit host_scale_override = Some(1.0) must not be clobbered by OS ScaleChanged(2.0).
        ed.set_host_scale_override(Some(1.0));
        assert_eq!(ed.host_scale_override(), Some(1.0));
        ed.handle_event(NativeEvent::ScaleChanged(2.0))
            .expect("os dpi change");
        assert!((ed.scale() - 1.0).abs() < f64::EPSILON);
        assert!((ed.viewport().os_dpi - 2.0).abs() < f64::EPSILON);
        assert_eq!(ed.viewport().host_override, Some(1.0));
        ed.close();
    }

    #[test]
    fn union_compute_target_damage_always_includes_image_even_with_partial_playhead_tiles() {
        // Non-empty partial damage (playhead inside spectrogram + disjoint scrollbar below).
        let playhead = [240, 0, 16, 160];
        let scrollbar = [0, 180, 320, 12];
        let spec_rect = [0, 0, 320, 160];
        let base = FrameDamage::from_tiles(&[playhead, scrollbar]).expect("base tiles");
        let combined =
            union_compute_target_damage(&base, [42u64], |id| (id == 42).then_some(spec_rect));
        let FrameDamage::Tiles { rects, len } = combined else {
            panic!("expected FrameDamage::Tiles, got {combined:?}");
        };
        assert_eq!(
            len, 2,
            "playhead tile must merge into spec_rect while keeping disjoint scrollbar"
        );
        assert!(rects[..len].contains(&spec_rect));
        assert!(rects[..len].contains(&scrollbar));

        // Unknown compute target escalates safely to FrameDamage::Full.
        assert_eq!(
            union_compute_target_damage(&base, [99u64], |_| None),
            FrameDamage::Full
        );

        // Overflowing MAX_TILES with disjoint tiles escalates cleanly to FrameDamage::Full.
        let full_tiles: Vec<[u32; 4]> = (0..FrameDamage::MAX_TILES as u32)
            .map(|i| [i * 20, 200, 10, 10])
            .collect();
        let maxed = FrameDamage::from_tiles(&full_tiles).expect("maxed tiles");
        assert_eq!(
            union_compute_target_damage(&maxed, [42u64], |_| Some(spec_rect)),
            FrameDamage::Full
        );
    }

    #[test]
    fn cpu_fallback_breaks_encode_storm_and_resumes_gpu_when_cause_clears() {
        struct FallbackStormView {
            bridge: Bridge,
            unfit: morf::Image,
        }
        impl View for FallbackStormView {
            fn build(&mut self, _ui: &mut Ui) -> morf::El {
                let tick = self.bridge.get_param(0);
                let bad = self.bridge.get_param(1) > 0.5;
                let meter = block(16.0 + tick * 40.0, 12.0).fill(Color::oklch(0.65, 0.14, 150.0));
                if bad {
                    // An oversized nine-slice image cannot tile and triggers Fallback::Images in 1 pass.
                    let img = morf::prelude::image(self.unfit.clone())
                        .nine_slice([4.0; 4])
                        .size(80.0, 24.0);
                    col([meter, img]).pad(4.0)
                } else {
                    col([
                        meter,
                        block(80.0, 24.0).fill(Color::oklch(0.35, 0.04, 240.0)),
                    ])
                    .pad(4.0)
                }
            }
            fn changed(&mut self) -> bool {
                self.bridge.take_dirty()
            }
        }
        let bridge = Bridge::new(2, 0);
        bridge.set_param(1, 1.0);
        let side = crate::images::IMAGE_TEXTURE_SIDE + 32;
        let unfit = morf::Image::from_rgba(side, 16, vec![200u8; (side as usize) * 16 * 4])
            .expect("unfit image");
        let mut ed = MorfEditor::open(
            ParentWindow::Headless,
            200,
            96,
            1.0,
            "FallbackBreaker",
            FallbackStormView {
                bridge: bridge.clone(),
                unfit,
            },
        )
        .expect("open");
        ed.allow_cpu_fallback = true;
        ed.set_present_config(Some(PresentConfig::default()));

        // Frame 0 hits Fallback::Images once and enters CpuFallback.
        assert!(ed.tick(1.0 / 60.0).expect("frame 0"));
        assert_eq!(ed.gpu_encoder().encode_passes(), 1);
        assert_eq!(ed.fallback_counts().encode[Fallback::Images.index()], 1);

        // Next 10 animated frames mutate the meter while the unfit image stays in the scene:
        // GpuState must skip GPU encode completely (0 retries, 0 fallback count bumps).
        for k in 1..=10 {
            bridge.set_param(0, k as f32 / 10.0);
            assert!(ed.tick(1.0 / 60.0).expect("animated fallback tick"));
        }
        assert_eq!(
            ed.gpu_encoder().encode_passes(),
            1,
            "animated frames during persistent fallback must not re-run GPU encode"
        );
        assert_eq!(
            ed.fallback_counts().encode[Fallback::Images.index()],
            1,
            "fallback count must not storm across animated frames"
        );

        // Removing the offending image changes the fallback fingerprint -> GPU encode resumes immediately on the next tick.
        bridge.set_param(1, 0.0);
        assert!(ed.tick(1.0 / 60.0).expect("recovery tick"));
        assert_eq!(
            ed.gpu_encoder().encode_passes(),
            2,
            "clearing the fallback cause must immediately resume GPU encoding"
        );
        assert!(
            ed.gpu_encoder().is_complete(),
            "recovered frame must encode completely for GPU"
        );
        ed.close();
    }

    #[test]
    fn gpu_fallback_never_latches_blank_and_recovers_with_bounded_backoff() {
        struct SimpleView {
            bridge: Bridge,
        }
        impl View for SimpleView {
            fn build(&mut self, _ui: &mut Ui) -> morf::El {
                let v = self.bridge.get_param(0);
                block(40.0 + v * 40.0, 24.0).fill(Color::oklch(0.62, 0.12, 200.0))
            }
            fn changed(&mut self) -> bool {
                self.bridge.take_dirty()
            }
        }
        let bridge = Bridge::new(1, 0);
        let mut ed = MorfEditor::open(
            ParentWindow::Headless,
            160,
            80,
            1.0,
            "BlankTrapRegression",
            SimpleView {
                bridge: bridge.clone(),
            },
        )
        .expect("open");
        ed.allow_cpu_fallback = true;
        ed.gpu_offscreen = false;

        // Simulate a non-Wayland surface that encounters a fatal submit failure.
        ed.gpu_surface_attached = true;
        assert!(
            !ed.has_live_wayland_gpu_surface(),
            "headless / Windows / macOS / X11 surfaces must never trigger the Wayland wl_shm guard"
        );
        ed.enter_cpu_fallback(FallbackCause::SubmitFailed, 0, "simulated submit failure");
        assert!(
            !ed.gpu_force_full,
            "entering CpuFallback must NOT set gpu_force_full=true (which bypassed retry backoff)"
        );

        // Verify bounded exponential backoff schedule: 30 -> 60 -> 120 -> 240 -> 240.
        // With `retry_in = N`, `should_try_gpu()` skips `N` frames (`retry_in: N -> 0`) and retries on frame `N + 1`.
        for expected_interval in [30u32, 60, 120, 240, 240] {
            for _ in 0..expected_interval {
                assert!(
                    !ed.should_try_gpu(),
                    "must not retry before backoff interval {expected_interval}"
                );
            }
            assert!(
                ed.should_try_gpu(),
                "must retry after backoff interval {expected_interval}"
            );
            // Simulate retry still failing -> doubles interval up to cap 240.
            ed.enter_cpu_fallback(FallbackCause::SubmitFailed, 0, "still failing");
        }

        // Fatal detach clears gpu_surface_attached and allows clean CPU presentation.
        ed.detach_gpu_surface("simulated fatal device loss");
        assert!(
            !ed.gpu_surface_attached(),
            "fatal detach must clear gpu_surface_attached"
        );
        bridge.set_param(0, 0.5);
        assert!(ed.tick(1.0 / 60.0).expect("cpu fallback tick after detach"));
        assert!(
            ed.pixmap().data().iter().any(|&b| b != 0),
            "CPU fallback frame must present non-blank pixels after GPU surface detach"
        );
        ed.close();
    }

    #[test]
    fn force_cpu_skips_hardware_probe_and_renders_via_cpu() {
        use std::sync::atomic::{AtomicUsize, Ordering as AtomicOrdering};
        let mut sentinel = CrashSentinel::new(MemSentinelStore::new());
        let probe_calls = AtomicUsize::new(0);
        let (gpu, forced_cpu) = init_gpu_with_sentinel(&mut sentinel, true, || {
            probe_calls.fetch_add(1, AtomicOrdering::SeqCst);
            GpuPresenter::probe()
        });
        assert_eq!(
            probe_calls.load(AtomicOrdering::SeqCst),
            0,
            "MORF_FORCE_CPU=1 must skip hardware GPU probe"
        );
        assert!(forced_cpu, "force_cpu must report forced_cpu=true");
        assert_eq!(gpu.capabilities().backend, GpuActiveBackend::ParallelCpu);

        // Verify env parser accepts truthy values and rejects falsy/empty values.
        use std::ffi::OsStr;
        assert!(diagnostics::parse_truthy_env(Some(OsStr::new("1"))));
        assert!(diagnostics::parse_truthy_env(Some(OsStr::new("true"))));
        assert!(diagnostics::parse_truthy_env(Some(OsStr::new("YES"))));
        assert!(!diagnostics::parse_truthy_env(Some(OsStr::new("0"))));
        assert!(!diagnostics::parse_truthy_env(Some(OsStr::new("false"))));
        assert!(!diagnostics::parse_truthy_env(None));
    }

    #[test]
    fn crash_sentinel_trips_on_probe_panic_and_persists_across_restarts() {
        use std::sync::atomic::{AtomicUsize, Ordering as AtomicOrdering};
        let dir = std::env::temp_dir().join(format!("morf-sentinel-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);

        // First startup: hardware probe panics -> CrashSentinel catches it, leaves tripped marker
        // on disk, and falls back cleanly to ParallelCpu.
        let mut first_sentinel = CrashSentinel::new(FileSentinelStore::new(&dir));
        let (gpu1, forced1) = init_gpu_with_sentinel(&mut first_sentinel, false, || {
            panic!("simulated driver crash during GPU probe");
        });
        assert!(forced1, "panicked probe must fall back to forced CPU mode");
        assert_eq!(gpu1.capabilities().backend, GpuActiveBackend::ParallelCpu);

        // Second startup in the same sentinel directory: tripped marker must short-circuit BEFORE
        // calling the hardware probe closure at all!
        let mut second_sentinel = CrashSentinel::new(FileSentinelStore::new(&dir));
        let second_probe_calls = AtomicUsize::new(0);
        let (gpu2, forced2) = init_gpu_with_sentinel(&mut second_sentinel, false, || {
            second_probe_calls.fetch_add(1, AtomicOrdering::SeqCst);
            GpuPresenter::probe()
        });
        assert_eq!(
            second_probe_calls.load(AtomicOrdering::SeqCst),
            0,
            "tripped CrashSentinel must skip probe on restart"
        );
        assert!(forced2);
        assert_eq!(gpu2.capabilities().backend, GpuActiveBackend::ParallelCpu);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn register_atlas_propagates_invalid_dimensions_error() {
        struct EmptyView;
        impl View for EmptyView {
            fn build(&mut self, _ui: &mut Ui) -> morf::El {
                block(32.0, 32.0)
            }
        }
        let mut ed = MorfEditor::open(ParentWindow::Headless, 128, 64, 1.0, "AtlasErr", EmptyView)
            .expect("open");
        let bad_desc = AtlasTextureDesc::storage_rgba8(AtlasTextureId(99), 0, 0);
        let err = ed
            .register_atlas(bad_desc)
            .expect_err("zero-dimension atlas must fail explicitly");
        assert_eq!(
            err,
            FfiError::InvalidDimensions {
                width: 0,
                height: 0
            }
        );
        ed.close();
    }

    #[test]
    fn present_expose_during_cpu_fallback_guards_wayland_only_and_presents_elsewhere() {
        // Guard matrix: strictly live Wayland + hardware backend.
        let wl = Some(RawSurfaceHandle::Wayland {
            display: 1,
            surface: 2,
        });
        let x11 = Some(RawSurfaceHandle::Xlib {
            display: 1,
            window: 2,
        });
        let win32 = Some(RawSurfaceHandle::Win32 {
            hinstance: 1,
            hwnd: 2,
        });
        let metal = Some(RawSurfaceHandle::Metal { ns_view: 1 });
        assert!(should_skip_cpu_present_for_wayland(
            true,
            GpuActiveBackend::Vulkan,
            wl
        ));
        assert!(!should_skip_cpu_present_for_wayland(
            false,
            GpuActiveBackend::Vulkan,
            wl
        ));
        assert!(!should_skip_cpu_present_for_wayland(
            true,
            GpuActiveBackend::ParallelCpu,
            wl
        ));
        assert!(!should_skip_cpu_present_for_wayland(
            true,
            GpuActiveBackend::Vulkan,
            x11
        ));
        assert!(!should_skip_cpu_present_for_wayland(
            true,
            GpuActiveBackend::D3d11,
            win32
        ));
        assert!(!should_skip_cpu_present_for_wayland(
            true,
            GpuActiveBackend::Metal,
            metal
        ));
        assert!(!should_skip_cpu_present_for_wayland(
            true,
            GpuActiveBackend::Vulkan,
            None
        ));

        // On a non-Wayland surface in CpuFallback, Expose must NOT latch gpu_force_full and MUST
        // present non-blank CPU pixels.
        struct SolidView;
        impl View for SolidView {
            fn build(&mut self, _ui: &mut Ui) -> morf::El {
                block(80.0, 40.0).fill(Color::oklch(0.65, 0.14, 210.0))
            }
        }
        let mut ed = MorfEditor::open(
            ParentWindow::Headless,
            120,
            60,
            1.0,
            "ExposeFallback",
            SolidView,
        )
        .expect("open");
        ed.allow_cpu_fallback = true;
        ed.set_present_config(Some(PresentConfig::default()));
        // Initial GPU-backed tick runs `prepare_scaled` (marking CPU pixels stale while leaving pixmap 1x1).
        assert!(ed.tick(1.0 / 60.0).expect("initial tick"));
        ed.enter_cpu_fallback(FallbackCause::SubmitFailed, 0, "transient submit error");
        assert!(!ed.gpu_force_full);
        ed.present_expose()
            .expect("present_expose during CpuFallback must succeed");
        assert!(
            !ed.gpu_force_full,
            "present_expose during CpuFallback must not latch gpu_force_full"
        );
        assert_eq!(
            ed.window().headless_pixels(),
            Some(ed.pixmap.data()),
            "present_expose during CpuFallback on non-Wayland must blit the CPU pixmap"
        );
        assert!(
            ed.pixmap().data().iter().any(|&b| b != 0),
            "present_expose during CpuFallback on non-Wayland must render non-blank CPU pixels"
        );
        ed.close();
    }

    #[test]
    fn from_window_preserves_logical_size_when_unscaled_hwnd_opens_on_hidpi_monitor() {
        struct EmptyView;
        impl View for EmptyView {
            fn build(&mut self, _ui: &mut Ui) -> morf::El {
                block(800.0, 500.0)
            }
        }
        // Pre-DPI 1.0x open on a 2.0x Retina / Win32 GetDpiForWindow monitor:
        // `window.size()` starts at (800, 500) while `window.scale_factor()` reports 2.0.
        // Must adopt 2.0x (never clobbering `window.scale_factor()` to 1.0), preserve logical
        // (800, 500) (avoiding 0.5x double-division to 400x250), and resize the native window
        // to (1600, 1000) physical pixels.
        let mut win_unscaled =
            NativeWindow::open(ParentWindow::Headless, 800, 500, "HidpiOpen").expect("open");
        win_unscaled.set_scale(2.0);
        let ed = MorfEditor::from_window(win_unscaled, 800, 500, 1.0, Backdrop::Opaque, EmptyView)
            .expect("from_window");
        assert_eq!(ed.logical_size(), (800, 500));
        assert_eq!((ed.phys_width, ed.phys_height), (1600, 1000));
        assert_eq!(ed.window().size(), (1600, 1000));
        assert!((ed.scale() - 2.0).abs() < 1e-6);
        assert!((ed.window().scale_factor() - 2.0).abs() < 1e-6);
        assert!((ed.viewport().os_dpi - 2.0).abs() < 1e-6);
        if !cfg!(target_os = "macos") {
            assert_eq!(ed.window_scale(), Some(2.0));
        }
        ed.close();

        // Pre-scaled 2.0x window scenario: window physical size is ALREADY 1600x1000 at 2.0x.
        // Caller passes scale=1.0; must adopt window's 2.0x scale and keep logical 800x500
        // without 2x inflation to 3200x2000.
        let mut win_retina =
            NativeWindow::open(ParentWindow::Headless, 1600, 1000, "Retina").expect("open");
        win_retina.set_scale(2.0);
        let ed_retina =
            MorfEditor::from_window(win_retina, 800, 500, 1.0, Backdrop::Opaque, EmptyView)
                .expect("from_window");
        assert_eq!(ed_retina.logical_size(), (800, 500));
        assert_eq!((ed_retina.phys_width, ed_retina.phys_height), (1600, 1000));
        assert_eq!(ed_retina.window().size(), (1600, 1000));
        assert!((ed_retina.scale() - 2.0).abs() < 1e-6);
        assert!((ed_retina.window().scale_factor() - 2.0).abs() < 1e-6);
        ed_retina.close();

        // Explicit host_scale_override = Some(1.0) on a 2.0x monitor must keep 1.0x physical (800, 500)
        // while preserving viewport.os_dpi == 2.0.
        let mut win_hosted =
            NativeWindow::open(ParentWindow::Headless, 800, 500, "Host1x").expect("open");
        win_hosted.set_scale(2.0);
        let ed_hosted = MorfEditor::from_window_with_compute_and_host_scale(
            win_hosted,
            800,
            500,
            1.0,
            Some(1.0),
            Backdrop::Opaque,
            GpuComputeHandle::new_unavailable(),
            |_| EmptyView,
        )
        .expect("from_window hosted");
        assert_eq!(ed_hosted.logical_size(), (800, 500));
        assert_eq!((ed_hosted.phys_width, ed_hosted.phys_height), (800, 500));
        assert!((ed_hosted.scale() - 1.0).abs() < 1e-6);
        assert_eq!(ed_hosted.host_scale_override(), Some(1.0));
        assert!((ed_hosted.viewport().os_dpi - 2.0).abs() < 1e-6);
        ed_hosted.close();
    }

    #[test]
    fn unsolicited_scale_changed_invokes_host_callback_and_preserves_host_committed_resize() {
        struct EmptyView;
        impl View for EmptyView {
            fn build(&mut self, _ui: &mut Ui) -> morf::El {
                block(640.0, 360.0)
            }
        }
        let mut ed = open_ed(640, 360, 1.0, EmptyView);
        let recorded = Rc::new(RefCell::new(Vec::<(f64, (u32, u32))>::new()));
        let rec_cb = Rc::clone(&recorded);
        ed.on_unsolicited_scale_changed(move |ns, sz| {
            rec_cb.borrow_mut().push((ns, sz));
        });

        // Unsolicited ScaleChanged(2.0) when host_scale_override is None notifies host callback.
        ed.handle_event(NativeEvent::ScaleChanged(2.0))
            .expect("scale 2.0");
        assert_eq!(recorded.borrow().as_slice(), &[(2.0, (640, 360))]);
        assert_eq!(ed.window().size(), (1280, 720));

        // Duplicate ScaleChanged(2.0) does not spam duplicate host callbacks.
        ed.handle_event(NativeEvent::ScaleChanged(2.0))
            .expect("dup scale 2.0");
        assert_eq!(recorded.borrow().len(), 1);

        // Host-committed resize preserves native window.resize(phys_w, phys_h).
        ed.resize(800, 450, 2.0);
        assert_eq!(ed.logical_size(), (800, 450));
        assert_eq!(ed.window().size(), (1600, 900));

        // When host_scale_override is Some(_), OS ScaleChanged updates os_dpi only and does NOT fire host callback.
        ed.set_host_scale_override(Some(1.5));
        ed.handle_event(NativeEvent::ScaleChanged(2.5))
            .expect("blocked scale 2.5");
        assert_eq!(recorded.borrow().len(), 1);
        assert!((ed.scale() - 1.5).abs() < 1e-6);
        assert!((ed.viewport().os_dpi - 2.5).abs() < 1e-6);
        assert_eq!(ed.window().size(), (1200, 675));
        ed.close();
    }

    #[test]
    fn modifier_key_passed_never_evicts_keyboard_focus() {
        struct SpaceShortcutView;
        impl View for SpaceShortcutView {
            fn build(&mut self, _ui: &mut Ui) -> morf::El {
                block(200.0, 120.0)
            }
            fn claims_key(&self, key: &Key, _mods: Mods) -> bool {
                matches!(key, Key::Space | Key::Char('a' | 'z'))
            }
        }
        let mut ed = open_ed(200, 120, 1.0, SpaceShortcutView);
        let _ = ed.tick(0.016);
        // Click to acquire focus on a view that claims shortcuts.
        let _ = ed.handle_event(NativeEvent::PointerDown(
            1,
            50.0,
            50.0,
            NativeMods::default(),
        ));
        let _ = ed.handle_event(NativeEvent::PointerUp(1, 50.0, 50.0, NativeMods::default()));
        assert!(
            ed.keyboard_focused,
            "clicking a shortcut-claiming view must hold keyboard focus"
        );

        // Pressing Ctrl / Shift / Alt / LControl must NEVER call key_passed() or evict focus.
        for vk in [0x10u32, 0x11, 0x12, 0x5B, 0x5C, 0xA0, 0xA2, 0xA4, 0xFFE3] {
            let mods = NativeMods {
                ctrl: true,
                ..NativeMods::default()
            };
            let _ = ed.handle_event(NativeEvent::KeyPassed {
                key: NativeKey::Unknown(vk),
                mods,
                pressed: true,
                xkb: None,
            });
            assert!(
                ed.keyboard_focused,
                "modifier KeyPassed (0x{vk:X}) must NOT evict keyboard focus"
            );
            assert!(
                ed.input.mods.ctrl,
                "modifier KeyPassed must still update live modifier state"
            );
        }

        // An actual unclaimed non-modifier key (e.g. Ctrl+S) still releases focus back to host.
        let _ = ed.handle_event(NativeEvent::KeyPassed {
            key: NativeKey::Char('s'),
            mods: NativeMods {
                ctrl: true,
                ..NativeMods::default()
            },
            pressed: true,
            xkb: None,
        });
        assert!(
            !ed.keyboard_focused,
            "genuine unclaimed non-modifier KeyPassed must release focus"
        );
        ed.close();
    }

    #[test]
    fn sentinel_fingerprint_uses_v2_epoch_to_unpoison_legacy_markers() {
        let (backend, fp) = platform_driver_fingerprint();
        assert!(
            fp.driver_version.ends_with("-v2"),
            "fingerprint must carry v2 epoch: {}",
            fp.driver_version
        );
        let legacy = DriverFingerprint {
            backend: backend.to_owned(),
            vendor_id: 0,
            device_id: 0,
            driver_version: format!("{}-{}", std::env::consts::OS, std::env::consts::ARCH),
        };
        assert_ne!(
            fp.key(),
            legacy.key(),
            "v2 fingerprint key must differ from legacy un-epoched key so old poisoned sentinels do not block GPU"
        );
    }

    #[test]
    fn bounded_reattach_budget_clears_needs_reattach_only_after_max_attempts() {
        struct EmptyView;
        impl View for EmptyView {
            fn build(&mut self, _ui: &mut Ui) -> morf::El {
                block(120.0, 60.0)
            }
        }
        let mut ed = open_ed(120, 60, 1.0, EmptyView);
        assert_eq!(ed.gpu_reattach_attempts, 0);
        // Simulate exhausted reattach attempts: try_reattach_gpu_surface must clear needs_reattach.
        ed.gpu_surface_needs_reattach = true;
        ed.gpu_reattach_attempts = MAX_GPU_REATTACH_ATTEMPTS;
        ed.try_reattach_gpu_surface();
        assert!(!ed.gpu_surface_needs_reattach);
        ed.close();
    }
}
