#![forbid(unsafe_code)]
//! `moose-morf`: moose (VST3, CLAP, AU, AAX) plugin editors on MORF 2. [`PluginEditor`] is the
//! whole moose `Editor`, [`Params`] binds controls to moose params, [`kit`] holds the shared
//! widgets, [`testing`] the headless harness, and [`MorfEditor`] the window, renderer and GPU path.

#[cfg(all(
    not(target_arch = "wasm32"),
    panic = "abort",
    not(feature = "allow-panic-abort")
))]
compile_error!(
    "moose-morf requires panic=unwind for DAW host callback safety; enable allow-panic-abort to opt out"
);

pub mod diagnostics;
pub mod dock;
pub mod editor;
pub mod gpu_encode;
pub mod guard;
pub mod images;
pub mod kit;
pub mod plugin;
pub mod testing;

pub use diagnostics::{diagnostics_log_dir, gpu_forced_cpu, sentinel_dir};
pub use dock::{
    DEFAULT_DOCK_NAMESPACE, DEFAULT_DOCK_THICKNESS_PT, DockConfig, DockPersistState, DockPlacement,
    DockResizeDrag, DockSlot, EditorDock, EditorMode, dock_resize_edge, dock_resize_edge_id,
    dock_resize_handle, dock_return_to_host_id,
};
#[cfg(feature = "hot-reload")]
pub use editor::ShaderHotReloader;
pub use editor::{
    Bridge, ComputeAccess, ComputeBinding, ComputeBindingDesc, ComputeBindingKind,
    ComputeBufferDesc, ComputeBufferId, ComputeBufferUpload, ComputeCapability, ComputeDispatch,
    ComputeOp, ComputePipelineDesc, ComputePipelineId, ComputeReceipt, FallbackCounts,
    GpuActiveBackend, GpuComputeHandle, ImageAtlasSlot, MorfEditor, ParamEdit, PresentConfig,
    TypedBridge,
};
pub use gpu_encode::{Fallback, GpuSceneEncoder};
pub use morf::{
    HostBounds, WINDOW_RESIZE_EDGE_THICKNESS, WINDOW_RESIZE_GRIP_SIZE, window_resize_grip,
    window_resize_grip_with_edges,
};
pub use morf_os::native_window::{
    NativeCursor, NativeEvent, NativeKey, NativeMods, NativeWindow, ParentWindow, RawSurfaceHandle,
    WakeHandle, WindowError,
};
pub use morf_os::{
    Backdrop, DockEdge, DockOptions, OpenedWindow, Placement, PluginWindowEvent, UserIntent,
    WindowCaps, WindowId, WindowOpenOptions, WindowRefused, WindowRequest,
};
pub use plugin::{
    EditorBoundsHandle, EditorWindows, Param, Params, PluginEditor, PluginWindowManager,
};

use std::sync::{
    Arc,
    atomic::{AtomicU32, Ordering},
};

use morf_os::WakeFlag;

/// Minimum normalized parameter delta required to wake the UI.
const PARAM_EPSILON: f32 = 1e-6;

/// Stable host parameter identifier (VST3 `ParamID`, CLAP `clap_id`, AU `AudioUnitParameterID`).
pub type ParamId = u32;

/// Lock-free normalized `[0.0, 1.0]` parameter cell shared between audio and UI threads.
#[derive(Debug, Clone)]
pub struct AtomicParam {
    id: ParamId,
    bits: Arc<AtomicU32>,
}

impl AtomicParam {
    #[must_use]
    pub fn new(id: ParamId, initial: f32) -> Self {
        Self {
            id,
            bits: Arc::new(AtomicU32::new(sanitize_norm(initial).to_bits())),
        }
    }
    #[must_use]
    pub const fn id(&self) -> ParamId {
        self.id
    }
    /// Wait-free load safe on both real-time audio and UI threads.
    #[must_use]
    pub fn load(&self) -> f32 {
        f32::from_bits(self.bits.load(Ordering::Acquire))
    }

    /// Wait-free audio-thread update. Returns `true` and signals `wake` ONLY if the value moved.
    pub fn store_from_audio(&self, value: f32, wake: &WakeFlag) -> bool {
        if !value.is_finite() {
            return false;
        }
        let next = sanitize_norm(value);
        if (next - self.load()).abs() <= PARAM_EPSILON {
            return false;
        }
        self.bits.store(next.to_bits(), Ordering::Release);
        wake.signal();
        true
    }

    /// Wait-free UI-thread write for direct user gesture manipulation.
    pub fn store_from_ui(&self, value: f32) -> f32 {
        let next = sanitize_norm(value);
        self.bits.store(next.to_bits(), Ordering::Release);
        next
    }
}

fn sanitize_norm(value: f32) -> f32 {
    if value.is_finite() {
        value.clamp(0.0, 1.0)
    } else {
        0.0
    }
}
