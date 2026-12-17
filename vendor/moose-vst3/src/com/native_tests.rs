//! Driver-free regressions against the COM objects, with fake host
//! objects and a fake `Vst3Backend` per test (ported from the C++ shim
//! fixtures).

use std::ffi::{CStr, c_char, c_void};
#[cfg(target_os = "linux")]
use std::sync::atomic::AtomicI32;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicUsize, Ordering::SeqCst};

use vst3::Steinberg::Vst::*;
use vst3::Steinberg::*;
use vst3::com_scrape_types::Unknown;
use vst3::{Class, ComPtr, ComRef, ComWrapper};

use super::Registration;
use super::component::{Component, Host};
use crate::backend::{
    ParamDescriptor, ParamPresentation, PluginDescriptor, ProcessArgs, Vst3Backend, Vst3Block,
    Vst3FactoryBackend, Vst3LearnSource, Vst3NativeEvent, Vst3TrackInfo, WakerFn,
};

// ---------------------------------------------------------------------------
// Fake backends
// ---------------------------------------------------------------------------

/// A backend with every trait default.
#[derive(Default)]
struct Fake;

impl Vst3Backend for Fake {}

type MakeFn = fn() -> Box<dyn Vst3Backend>;
type BusFn = fn(u32, bool, u32) -> u32;

/// Builds one backend per instance; `bus` answers `layout_bus_channels`.
struct Factory {
    make: MakeFn,
    bus: BusFn,
}

impl Vst3FactoryBackend for Factory {
    fn create(&self, _host: &moose_core::info::HostIdentity) -> Option<Box<dyn Vst3Backend>> {
        Some((self.make)())
    }

    fn layout_bus_channels(&self, layout: u32, is_output: bool, bus: u32) -> u32 {
        (self.bus)(layout, is_output, bus)
    }
}

fn boxed<B: Vst3Backend + Default>() -> Box<dyn Vst3Backend> {
    Box::new(B::default())
}

fn no_bus(_: u32, _: bool, _: u32) -> u32 {
    0
}

fn descriptor() -> PluginDescriptor {
    PluginDescriptor::default()
}

fn registration_with(
    desc: PluginDescriptor,
    make: MakeFn,
    bus: BusFn,
    params: Vec<ParamDescriptor>,
) -> &'static Registration {
    Box::leak(Box::new(Registration {
        desc,
        factory: Box::new(Factory { make, bus }),
        params,
    }))
}

/// A registration whose instances are `B::default()`.
fn registration<B: Vst3Backend + Default>(
    desc: PluginDescriptor,
    params: Vec<ParamDescriptor>,
) -> &'static Registration {
    registration_with(desc, boxed::<B>, no_bus, params)
}

fn component(reg: &'static Registration) -> ComWrapper<Component> {
    ComWrapper::new(Component {
        host: Host::new(reg, None, None).expect("create"),
    })
}

/// A component the test owns only through one raw `IComponent` reference,
/// as a host does.
fn raw_component(reg: &'static Registration) -> *mut IComponent {
    raw_component_id(reg).0
}

/// A copyable handle to an instance, as editor code holds it.
type Ctx = &'static std::sync::Weak<Host>;

/// Leak a `Weak<Host>` (the allocation header, never the `Host`) into a [`Ctx`].
fn leak(host: std::sync::Weak<Host>) -> Ctx {
    Box::leak(Box::new(host))
}

/// The [`Ctx`] of a component.
fn ctx_of(com: &Component) -> Ctx {
    leak(std::sync::Arc::downgrade(&com.host))
}

/// Identity of a [`Ctx`], for statics.
#[cfg(target_os = "linux")]
fn ctx_key(ctx: Ctx) -> usize {
    std::sync::Weak::as_ptr(ctx) as usize
}

/// [`raw_component`] plus its host handle.
fn raw_component_id(reg: &'static Registration) -> (*mut IComponent, Ctx) {
    let com = component(reg);
    (
        com.to_com_ptr::<IComponent>().unwrap().into_raw(),
        ctx_of(&com),
    )
}
fn create_view(com: *mut IComponent) -> *mut IPlugView {
    // SAFETY: `com` is a live COM object owned by this test and outlives the borrow; `from_raw`
    // maps null to `None`.
    let controller = unsafe { ComRef::from_raw(com) }
        .unwrap()
        .cast::<IEditController>()
        .unwrap();
    // SAFETY: `controller` is a live interface owned by this test; every pointer argument is a
    // local or a test-owned object that outlives the call (or null, which `createView` must reject
    // or accept).
    unsafe { controller.createView(c"editor".as_ptr()) }
}

fn release<I: Unknown>(p: *mut I) -> usize {
    // SAFETY: Test helper: callers pass a live COM pointer that holds a reference they own, and
    // this gives that reference up.
    unsafe { I::release(p) }
}

/// Current reference count of a COM object.
fn refs<I: Unknown>(p: *mut I) -> usize {
    // SAFETY: Test helper: callers pass a live COM pointer. The add-ref/release pair leaves the
    // count unchanged and only reads it.
    unsafe {
        I::add_ref(p);
        I::release(p)
    }
}

#[cfg(target_os = "macos")]
const PLATFORM: &CStr = c"NSView";
#[cfg(target_os = "windows")]
const PLATFORM: &CStr = c"HWND";
#[cfg(not(any(target_os = "macos", target_os = "windows")))]
const PLATFORM: &CStr = c"X11EmbedWindowID";

// ---------------------------------------------------------------------------
// Fake host objects
// ---------------------------------------------------------------------------

/// Shared plug-frame behaviour: count resizes of the expected size.
struct FrameCore {
    expect: (i32, i32),
    resizes: AtomicU32,
    bad: AtomicBool,
    #[cfg(target_os = "linux")]
    threads: Option<std::sync::Arc<threads::State>>,
}

impl FrameCore {
    fn new(w: i32, h: i32) -> Self {
        Self {
            expect: (w, h),
            resizes: AtomicU32::new(0),
            bad: AtomicBool::new(false),
            #[cfg(target_os = "linux")]
            threads: None,
        }
    }

    fn resize(
        &self,
        #[allow(unused_variables)] view: *mut IPlugView,
        rect: *mut ViewRect,
    ) -> tresult {
        #[cfg(target_os = "linux")]
        if let Some(st) = &self.threads {
            st.record('r');
        }
        // SAFETY: The component under test calls `resizeView` with a valid `ViewRect` that lives
        // for the call.
        let r = unsafe { &*rect };
        if (r.right, r.bottom) != self.expect {
            self.bad.store(true, SeqCst);
        }
        self.resizes.fetch_add(1, SeqCst);
        #[cfg(target_os = "linux")]
        if let Some(st) = &self.threads
            && st.emit_on_resize.swap(false, SeqCst)
            // SAFETY: `view` is a live COM object owned by this test and outlives the borrow;
            // `from_raw` maps null to `None`.
            && unsafe { ComRef::from_raw(view).unwrap().onSize(rect) } != kResultOk
        {
            self.bad.store(true, SeqCst);
        }
        kResultOk
    }
}

struct Frame(FrameCore);

impl Class for Frame {
    type Interfaces = (IPlugFrame,);
}

impl IPlugFrameTrait for Frame {
    unsafe fn resizeView(&self, view: *mut IPlugView, rect: *mut ViewRect) -> tresult {
        self.0.resize(view, rect)
    }
}

/// A plug frame that also offers the host run loop.
#[cfg(target_os = "linux")]
struct LoopFrame {
    core: FrameCore,
    handler: std::sync::Mutex<Option<ComPtr<Linux::IEventHandler>>>,
    fd: AtomicI32,
    timers: AtomicI32,
}

#[cfg(target_os = "linux")]
impl LoopFrame {
    fn new(core: FrameCore) -> Self {
        Self {
            core,
            handler: std::sync::Mutex::new(None),
            fd: AtomicI32::new(-1),
            timers: AtomicI32::new(0),
        }
    }

    fn has_handler(&self) -> bool {
        self.handler.lock().unwrap().is_some()
    }

    /// What the host loop does when the fd is readable: call the handler
    /// on its own (this) thread.
    fn pump(&self) {
        let handler = self
            .handler
            .lock()
            .unwrap()
            .clone()
            .expect("event handler registered");
        // SAFETY: `handler` is a retained `IEventHandler`. Calling it on this thread mirrors the
        // host run loop.
        unsafe { Linux::IEventHandlerTrait::onFDIsSet(&handler, self.fd.load(SeqCst)) };
    }
}

#[cfg(target_os = "linux")]
impl Class for LoopFrame {
    type Interfaces = (IPlugFrame, Linux::IRunLoop);
}

#[cfg(target_os = "linux")]
impl IPlugFrameTrait for LoopFrame {
    unsafe fn resizeView(&self, view: *mut IPlugView, rect: *mut ViewRect) -> tresult {
        self.core.resize(view, rect)
    }
}

#[cfg(target_os = "linux")]
impl Linux::IRunLoopTrait for LoopFrame {
    unsafe fn registerEventHandler(
        &self,
        handler: *mut Linux::IEventHandler,
        fd: Linux::FileDescriptor,
    ) -> tresult {
        // SAFETY: The plugin passes `handler` as a live `IEventHandler`; `retain` takes the frame's
        // own reference.
        *self.handler.lock().unwrap() = unsafe { super::retain(handler) };
        self.fd.store(fd, SeqCst);
        kResultOk
    }

    unsafe fn unregisterEventHandler(&self, handler: *mut Linux::IEventHandler) -> tresult {
        let mut slot = self.handler.lock().unwrap();
        assert_eq!(slot.as_ref().map(ComPtr::as_ptr), Some(handler));
        *slot = None;
        self.fd.store(-1, SeqCst);
        kResultOk
    }

    unsafe fn registerTimer(
        &self,
        _: *mut Linux::ITimerHandler,
        _: Linux::TimerInterval,
    ) -> tresult {
        self.timers.fetch_add(1, SeqCst);
        kResultOk
    }

    unsafe fn unregisterTimer(&self, _: *mut Linux::ITimerHandler) -> tresult {
        self.timers.fetch_sub(1, SeqCst);
        kResultOk
    }
}

#[cfg(target_os = "linux")]
fn frame_ptr(frame: &ComWrapper<LoopFrame>) -> *mut IPlugFrame {
    frame.as_com_ref::<IPlugFrame>().unwrap().as_ptr()
}

// ---------------------------------------------------------------------------
// lifecycle
// ---------------------------------------------------------------------------

mod lifecycle {
    use super::*;

    static RESETS: AtomicU32 = AtomicU32::new(0);
    static BAD: AtomicBool = AtomicBool::new(false);
    static PROCESSING_CALLS: AtomicU32 = AtomicU32::new(0);

    #[derive(Default)]
    struct B;

    impl Vst3Backend for B {
        fn reset(&self, rate: f64, frames: u32, mode: i32) {
            if (rate - 44100.0).abs() > f64::EPSILON || frames != 1024 || mode != 0 {
                BAD.store(true, SeqCst);
            }
            RESETS.fetch_add(1, SeqCst);
        }
        fn prepare(&self, rate: f64, frames: u32, mode: i32) -> bool {
            self.reset(rate, frames, mode);
            true
        }
        fn set_processing(&self, on: bool, rate: f64, frames: u32, mode: i32) {
            PROCESSING_CALLS.fetch_add(1, SeqCst);
            if !on {
                self.reset(rate, frames, mode);
            }
        }
    }

    #[test]
    fn lifecycle_resets() {
        let reg = registration::<B>(descriptor(), Vec::new());
        for processing in [false, true] {
            RESETS.store(0, SeqCst);
            PROCESSING_CALLS.store(0, SeqCst);
            let com = component(reg);
            // SAFETY: `com` is a live component owned by this test; `setActive`/`setProcessing`
            // take no pointers.
            unsafe {
                assert_eq!(com.setActive(1), kResultOk);
                assert_eq!(RESETS.load(SeqCst), 1);
                if processing {
                    com.setProcessing(1);
                    assert_eq!(PROCESSING_CALLS.load(SeqCst), 1);
                    assert_eq!(RESETS.load(SeqCst), 1);
                    com.setProcessing(0);
                    assert_eq!(PROCESSING_CALLS.load(SeqCst), 2);
                } else {
                    com.setActive(0);
                }
            }
            assert_eq!(RESETS.load(SeqCst), 2);
        }
        assert!(!BAD.load(SeqCst));
    }
}

// ---------------------------------------------------------------------------
// editor_attach
// ---------------------------------------------------------------------------

mod editor_attach {
    use super::*;

    static OPENS: AtomicU32 = AtomicU32::new(0);
    static CLOSES: AtomicU32 = AtomicU32::new(0);
    static RESTORES: AtomicU32 = AtomicU32::new(0);
    static RESETS: AtomicU32 = AtomicU32::new(0);
    static PARENT: AtomicUsize = AtomicUsize::new(0);
    static WIDTH: AtomicU32 = AtomicU32::new(1180);
    static HEIGHT: AtomicU32 = AtomicU32::new(760);
    static FAIL_OPEN: AtomicBool = AtomicBool::new(false);

    #[derive(Default)]
    struct B;

    impl Vst3Backend for B {
        unsafe fn gui_open(&self, parent: *mut c_void) -> bool {
            if FAIL_OPEN.load(SeqCst) {
                return false;
            }
            OPENS.fetch_add(1, SeqCst);
            PARENT.store(parent as usize, SeqCst);
            true
        }
        fn gui_close(&self) {
            CLOSES.fetch_add(1, SeqCst);
        }
        fn gui_get_size(&self) -> (u32, u32) {
            (WIDTH.load(SeqCst), HEIGHT.load(SeqCst))
        }
        fn gui_set_size(&self, w: u32, h: u32) {
            WIDTH.store(w, SeqCst);
            HEIGHT.store(h, SeqCst);
        }
        fn state_load_stream(&self, read: &mut dyn FnMut(&mut [u8]) -> i64) -> bool {
            let mut byte = [0u8; 1];
            if read(&mut byte) != 1 || read(&mut byte) != 0 {
                return false;
            }
            RESTORES.fetch_add(1, SeqCst);
            true
        }
        fn reset(&self, _: f64, _: u32, _: i32) {
            RESETS.fetch_add(1, SeqCst);
        }
        fn prepare(&self, rate: f64, frames: u32, mode: i32) -> bool {
            self.reset(rate, frames, mode);
            true
        }
        fn gui_has_editor(&self) -> bool {
            true
        }
    }

    /// One state byte, then end of stream.
    struct OneByte(AtomicBool);

    impl Class for OneByte {
        type Interfaces = (IBStream,);
    }

    impl IBStreamTrait for OneByte {
        unsafe fn read(&self, buffer: *mut c_void, _: int32, count: *mut int32) -> tresult {
            let first = !self.0.swap(true, SeqCst);
            // SAFETY: `OneByte` is fed only to `setState`, which passes a writable count and a
            // buffer of at least one byte.
            unsafe {
                *count = i32::from(first);
                if first {
                    *buffer.cast::<u8>() = 0;
                }
            }
            kResultOk
        }
        unsafe fn write(&self, _: *mut c_void, _: int32, _: *mut int32) -> tresult {
            kNotImplemented
        }
        unsafe fn seek(&self, _: int64, _: int32, _: *mut int64) -> tresult {
            kNotImplemented
        }
        unsafe fn tell(&self, _: *mut int64) -> tresult {
            kNotImplemented
        }
    }

    #[test]
    fn editor_attachment() {
        let reg = registration::<B>(descriptor(), Vec::new());
        let com = component(reg);
        // SAFETY: `com` is a live component owned by this test, and `createView` returns null or an
        // owned view reference, which `from_raw` adopts.
        let view = unsafe { ComPtr::from_raw(com.createView(c"editor".as_ptr())) }.expect("view");
        let mut parent_token = 0u8;
        let parent: *mut c_void = (&raw mut parent_token).cast();
        let counts = || (OPENS.load(SeqCst), CLOSES.load(SeqCst));
        // SAFETY: `view` is a live view owned by this test. `parent` is a local token that outlives
        // the editor session, and every kind string is a static C string or null.
        unsafe {
            // Reject native representation mismatches before changing
            // attachment state or forwarding the pointer to the plugin.
            for kind in [c"unsupported", c"HIView", c"UIView", c"nsview"] {
                assert_eq!(view.attached(parent, kind.as_ptr()), kResultFalse);
                assert_eq!(counts(), (0, 0));
            }
            assert_eq!(view.isPlatformTypeSupported(std::ptr::null()), kResultFalse);
            assert_eq!(view.isPlatformTypeSupported(PLATFORM.as_ptr()), kResultOk);
            assert_eq!(
                view.attached(std::ptr::null_mut(), PLATFORM.as_ptr()),
                kResultFalse
            );
            assert_eq!(counts(), (0, 0));
            // An editor that fails to open leaves nothing attached.
            FAIL_OPEN.store(true, SeqCst);
            assert_eq!(view.attached(parent, PLATFORM.as_ptr()), kResultFalse);
            assert_eq!(counts(), (0, 0));
            FAIL_OPEN.store(false, SeqCst);
            assert_eq!(view.removed(), kResultOk);
            assert_eq!(counts(), (0, 0));

            // Fresh inactive instance: no state restore or activation
            // precedes attached; the editor must exist once it succeeds.
            assert_eq!(view.attached(parent, PLATFORM.as_ptr()), kResultOk);
            assert_eq!(counts(), (1, 0));
            assert_eq!(PARENT.load(SeqCst), parent as usize);
            // A failed reattachment keeps the attached editor.
            assert_eq!(view.attached(parent, c"unsupported".as_ptr()), kResultFalse);
            assert_eq!(counts(), (1, 0));

            let mut size = ViewRect {
                left: 0,
                top: 0,
                right: 0,
                bottom: 0,
            };
            assert_eq!(view.getSize(&raw mut size), kResultOk);
            assert_eq!((size.right, size.bottom), (1180, 760));
            let mut size = ViewRect {
                left: 10,
                top: 20,
                right: 1310,
                bottom: 920,
            };
            assert_eq!(view.onSize(&raw mut size), kResultOk);
            assert_eq!((WIDTH.load(SeqCst), HEIGHT.load(SeqCst)), (1300, 900));

            let stream = ComWrapper::new(OneByte(AtomicBool::new(false)));
            let stream = stream.as_com_ref::<IBStream>().unwrap().as_ptr();
            assert_eq!(IComponentTrait::setState(&*com, stream), kResultOk);
            assert_eq!((RESTORES.load(SeqCst), OPENS.load(SeqCst)), (1, 1));
            assert_eq!(com.setActive(1), kResultOk);
            assert_eq!((RESETS.load(SeqCst), OPENS.load(SeqCst)), (1, 1));
            assert_eq!(view.removed(), kResultOk);
            assert_eq!(CLOSES.load(SeqCst), 1);
            assert_eq!(com.setActive(0), kResultOk);
            assert_eq!(OPENS.load(SeqCst), 1);

            // A reopened editor stays independent of processor activation.
            assert_eq!(view.attached(parent, PLATFORM.as_ptr()), kResultOk);
            assert_eq!(OPENS.load(SeqCst), 2);
            assert_eq!(view.removed(), kResultOk);
            assert_eq!(CLOSES.load(SeqCst), 2);
        }
    }
}

// ---------------------------------------------------------------------------
// editor_lifetime
// ---------------------------------------------------------------------------

mod editor_lifetime {
    use super::*;

    static CONTEXT_ALIVE: AtomicBool = AtomicBool::new(false);
    static EDITOR_OPEN: AtomicBool = AtomicBool::new(false);
    static DESTROYS: AtomicU32 = AtomicU32::new(0);
    static OPENS: AtomicU32 = AtomicU32::new(0);
    static CLOSES: AtomicU32 = AtomicU32::new(0);
    static BAD: AtomicBool = AtomicBool::new(false);

    fn require(ok: bool) {
        if !ok {
            BAD.store(true, SeqCst);
        }
    }
    fn alive() -> bool {
        CONTEXT_ALIVE.load(SeqCst)
    }
    static HOST: std::sync::Mutex<Option<Ctx>> = std::sync::Mutex::new(None);

    /// The one live instance's backend.
    struct B;

    fn make() -> Box<dyn Vst3Backend> {
        require(!CONTEXT_ALIVE.swap(true, SeqCst));
        Box::new(B)
    }

    impl Drop for B {
        fn drop(&mut self) {
            require(CONTEXT_ALIVE.swap(false, SeqCst));
            DESTROYS.fetch_add(1, SeqCst);
        }
    }

    impl Vst3Backend for B {
        fn gui_has_editor(&self) -> bool {
            require(alive());
            true
        }
        unsafe fn gui_open(&self, _: *mut c_void) -> bool {
            require(alive());
            EDITOR_OPEN.store(true, SeqCst);
            OPENS.fetch_add(1, SeqCst);
            true
        }
        fn gui_close(&self) {
            require(alive() && EDITOR_OPEN.swap(false, SeqCst));
            CLOSES.fetch_add(1, SeqCst);
        }
        fn gui_get_size(&self) -> (u32, u32) {
            require(alive());
            (1180, 760)
        }
        fn bind_host(
            &self,
            host: std::sync::Weak<Host>,
            _: std::sync::Weak<super::super::HostWakes>,
        ) {
            *HOST.lock().unwrap() = Some(leak(host));
        }
    }

    /// The live instance's host handle.
    fn ctx() -> Ctx {
        HOST.lock().unwrap().expect("bound")
    }

    fn view_call<R>(view: *mut IPlugView, f: impl FnOnce(&ComRef<'_, IPlugView>) -> R) -> R {
        // SAFETY: `view` is a live COM object owned by this test and outlives the borrow;
        // `from_raw` maps null to `None`.
        f(&unsafe { ComRef::from_raw(view) }.unwrap())
    }

    #[test]
    #[allow(clippy::too_many_lines)]
    fn editor_ownership() {
        let reg = registration_with(descriptor(), make, no_bus, Vec::new());
        let mut parent_token = 0u8;
        let parent: *mut c_void = (&raw mut parent_token).cast();
        // SAFETY: `v` is a live interface owned by this test; every pointer argument is a local or
        // a test-owned object that outlives the call (or null, which `attached` must reject or
        // accept).
        let attach = |v| view_call(v, |v| unsafe { v.attached(parent, PLATFORM.as_ptr()) });
        // SAFETY: `v` is a live interface owned by this test, and `removed` takes no pointers here.
        let remove = |v| view_call(v, |v| unsafe { v.removed() });

        for iteration in 0..100 {
            let com = raw_component(reg);
            // Two outstanding views each keep the shared instance alive.
            let first = create_view(com);
            let current = create_view(com);
            assert!(!first.is_null() && !current.is_null());
            // SAFETY: `current` is a live COM object owned by this test and outlives the borrow;
            // `from_raw` maps null to `None`.
            let scale = unsafe { ComRef::from_raw(current) }
                .unwrap()
                .cast::<IPlugViewContentScaleSupport>()
                .unwrap()
                .into_raw();
            // Host releases its last component interface before its views.
            assert_eq!(release(com), 0);
            assert!(alive() && DESTROYS.load(SeqCst) == iteration);
            assert_eq!(release(first), 0);
            assert!(ctx().upgrade().unwrap().is_current_view(current as usize));
            assert_eq!(attach(current), kResultOk);
            assert_eq!(remove(current), kResultOk);
            assert_eq!(attach(current), kResultOk);
            assert_eq!(remove(current), kResultOk);
            assert_eq!(release(current), 1);
            // The secondary scale interface keeps the same view and owner.
            // SAFETY: `scale` is a live COM object owned by this test and outlives the borrow;
            // `from_raw` maps null to `None`.
            let view = unsafe { ComRef::from_raw(scale) }
                .unwrap()
                .cast::<IPlugView>()
                .unwrap();
            let mut size = ViewRect {
                left: 0,
                top: 0,
                right: 0,
                bottom: 0,
            };
            // SAFETY: `view` is a live interface owned by this test; every pointer argument is a
            // local or a test-owned object that outlives the call (or null, which `getSize` must
            // reject or accept).
            assert_eq!(unsafe { view.getSize(&raw mut size) }, kResultOk);
            assert_eq!(size.right, 1180);
            drop(view);
            assert_eq!(release(scale), 0);
            assert!(!alive() && DESTROYS.load(SeqCst) == iteration + 1);
        }
        assert_eq!((OPENS.load(SeqCst), CLOSES.load(SeqCst)), (200, 200));

        // The common order: view released before component.
        let com = raw_component(reg);
        let view = create_view(com);
        assert!(release(view) == 0 && alive());
        assert!(release(com) == 0 && !alive() && DESTROYS.load(SeqCst) == 101);

        // IPlugFrame is another independent COM owner: kept from setFrame
        // until replacement, clear or teardown.
        let frames = [0; 3].map(|_| ComWrapper::new(Frame(FrameCore::new(1180, 760))));
        let fp = |i: usize| frames[i].as_com_ref::<IPlugFrame>().unwrap().as_ptr();
        // SAFETY: `v` is a live `IPlugView` owned by this test, and callers pass a live
        // `IPlugFrame` pointer from `frames` (or null) that remains valid for the call.
        let set_frame = |v, f| view_call(v, |v| unsafe { v.setFrame(f) });
        let base = refs(fp(0));
        let com = raw_component(reg);
        let view = create_view(com);
        assert!(set_frame(view, fp(0)) == kResultOk && refs(fp(0)) > base);
        assert!(set_frame(view, fp(0)) == kResultOk && refs(fp(0)) > base);
        assert!(super::super::request_resize(ctx(), 1180, 760));
        #[cfg(not(target_os = "macos"))]
        assert_eq!(frames[0].0.resizes.load(SeqCst), 1);
        #[cfg(target_os = "macos")]
        {
            assert_eq!(frames[0].0.resizes.load(SeqCst), 0);
            assert_eq!(ctx().upgrade().unwrap().edit_counts().0, 1);
        }
        assert!(set_frame(view, fp(1)) == kResultOk && refs(fp(0)) == base && refs(fp(1)) > base);
        assert!(set_frame(view, std::ptr::null_mut()) == kResultOk && refs(fp(1)) == base);
        #[cfg(not(target_os = "macos"))]
        assert!(!super::super::request_resize(ctx(), 1180, 760));
        assert!(set_frame(view, fp(2)) == kResultOk && refs(fp(2)) > base);
        assert!(release(view) == 0 && refs(fp(2)) == base && alive());
        assert!(release(com) == 0 && !alive() && DESTROYS.load(SeqCst) == 102);
        assert!(frames.iter().all(|f| !f.0.bad.load(SeqCst)));

        // Only the current view binds the instance's run loop.
        #[cfg(target_os = "linux")]
        {
            let loops = [0; 2].map(|_| ComWrapper::new(LoopFrame::new(FrameCore::new(1180, 760))));
            let (old_frame, current_frame) = (frame_ptr(&loops[0]), frame_ptr(&loops[1]));
            let timers = |i: usize| loops[i].timers.load(SeqCst);
            let base = refs(old_frame);
            let com = raw_component(reg);
            let old = create_view(com);
            assert!(
                set_frame(old, old_frame) == kResultOk && loops[0].has_handler() && timers(0) == 0
            );
            let view = create_view(com);
            assert!(
                set_frame(view, current_frame) == kResultOk
                    && loops[1].has_handler()
                    && timers(1) == 0
            );
            assert!(timers(0) == 0 && !loops[0].has_handler());
            assert!(
                set_frame(old, std::ptr::null_mut()) == kResultOk
                    && loops[1].has_handler()
                    && timers(1) == 0
            );
            assert_eq!(refs(old_frame), base);
            assert!(
                set_frame(old, old_frame) == kResultOk
                    && loops[1].has_handler()
                    && !loops[0].has_handler()
                    && timers(1) == 0
                    && timers(0) == 0
            );
            assert!(
                release(old) == 0
                    && loops[1].has_handler()
                    && timers(1) == 0
                    && refs(current_frame) > base
            );
            assert!(release(view) == 0 && timers(1) == 0 && !loops[1].has_handler());
            assert!(refs(old_frame) == base && refs(current_frame) == base);
            assert!(release(com) == 0 && !alive() && DESTROYS.load(SeqCst) == 103);
        }
        #[cfg(not(target_os = "linux"))]
        {
            // Keep the destroy count in step with the Linux branch.
            let com = raw_component(reg);
            release(com);
        }

        // The view that attached owns the open editor.
        let (opens, closes) = (OPENS.load(SeqCst), CLOSES.load(SeqCst));
        let open = || EDITOR_OPEN.load(SeqCst);
        let com = raw_component(reg);
        let old = create_view(com);
        assert!(attach(old) == kResultOk && open());
        let view = create_view(com);
        // Merely creating a replacement must not disown the attached view.
        assert!(remove(old) == kResultOk && !open() && CLOSES.load(SeqCst) == closes + 1);
        assert!(attach(old) == kResultOk && open());
        assert!(attach(view) == kResultOk && open());
        // A newer attachment supersedes: the old view's removal and release
        // must not close the editor now owned by the new view.
        assert!(remove(old) == kResultOk && open() && CLOSES.load(SeqCst) == closes + 1);
        assert!(release(old) == 0 && open() && CLOSES.load(SeqCst) == closes + 1);
        assert!(remove(view) == kResultOk && !open() && CLOSES.load(SeqCst) == closes + 2);
        assert!(remove(view) == kResultOk && CLOSES.load(SeqCst) == closes + 2);
        assert!(attach(view) == kResultOk && open());
        // The view, not the component interface, keeps the instance.
        assert!(release(com) == 0 && alive());
        assert!(release(view) == 0 && !open() && !alive() && DESTROYS.load(SeqCst) == 104);
        assert_eq!(
            (OPENS.load(SeqCst), CLOSES.load(SeqCst)),
            (opens + 4, closes + 3)
        );
        assert!(!BAD.load(SeqCst));
    }
}

// ---------------------------------------------------------------------------
// parameter_units
// ---------------------------------------------------------------------------

#[test]
fn parameter_units() {
    let mut groups: Vec<String> = (1..=96).map(|i| format!("Oscillator {i}/Unison")).collect();
    let long_prefix = "x".repeat(180);
    groups.push(format!("{long_prefix}A/Leaf"));
    groups.push(format!("{long_prefix}B/Leaf"));
    groups.push(String::new());
    let params: Vec<ParamDescriptor> = (0..5004)
        .map(|index: usize| ParamDescriptor {
            id: 0x0100_0000 + index as u32,
            name: "Voices".into(),
            short_name: "Voices".into(),
            units: String::new(),
            default_normalized: 0.0,
            step_count: 63,
            flags: 1,
            group: groups[if index < 5001 {
                index % 96
            } else {
                96 + (index - 5001)
            }]
            .clone(),
        })
        .collect();
    let ids: Vec<u32> = params.iter().map(|p| p.id).collect();
    let reg = registration::<Fake>(descriptor(), params);
    let com = component(reg);
    // SAFETY: `ParameterInfo` is a plain-old-data SDK struct (integers, arrays and raw pointers),
    // so all-zero is a valid value.
    let zero_info = || -> ParameterInfo { unsafe { std::mem::zeroed() } };
    // SAFETY: `UnitInfo` is a plain-old-data SDK struct (integers, arrays and raw pointers), so
    // all-zero is a valid value.
    let zero_unit = || -> UnitInfo { unsafe { std::mem::zeroed() } };
    // SAFETY: `com` is a live component owned by this test; the only pointer arguments are the
    // `info`/`child`/`parent` locals, which outlive each call.
    unsafe {
        assert_eq!(com.getUnitCount(), 197); // root + 98 parents/children
        // `getUnitInfo` takes an index; units are found by id.
        let units: std::collections::HashMap<i32, UnitInfo> = (0..com.getUnitCount())
            .map(|index| {
                let mut unit = zero_unit();
                assert_eq!(com.getUnitInfo(index, &raw mut unit), kResultOk);
                (unit.id, unit)
            })
            .collect();
        assert_eq!(units.len(), 197, "unit ids are unique");
        for index in [0, 4095, 4096, 5000] {
            let mut info = zero_info();
            assert_eq!(com.getParameterInfo(index, &raw mut info), kResultOk);
            assert_eq!(info.id, ids[index as usize]);
            assert_eq!(info.stepCount, 63);
            assert_ne!(info.unitId, 0);
            let child = &units[&info.unitId];
            let parent = &units[&child.parentUnitId];
            assert_eq!(parent.parentUnitId, 0);
            assert_eq!(child.programListId, -1);
        }
        let (mut a, mut b, mut root) = (zero_info(), zero_info(), zero_info());
        assert_eq!(com.getParameterInfo(5001, &raw mut a), kResultOk);
        assert_eq!(com.getParameterInfo(5002, &raw mut b), kResultOk);
        assert_ne!(a.unitId, b.unitId); // full paths stay distinct past 128 bytes
        assert_eq!(com.getParameterInfo(5003, &raw mut root), kResultOk);
        assert_eq!(root.unitId, 0);
        assert_eq!(com.getParameterInfo(5004, &raw mut root), kInvalidArgument);
        assert_eq!(com.getUnitInfo(197, std::ptr::null_mut()), kInvalidArgument);
    }
}

// ---------------------------------------------------------------------------
// output_silence
// ---------------------------------------------------------------------------

mod output_silence {
    use super::*;

    trait Sample: Copy + Into<f64> {
        const QUARTER: Self;
        const ZERO: Self;
    }
    impl Sample for f32 {
        const QUARTER: Self = 0.25;
        const ZERO: Self = 0.0;
    }
    impl Sample for f64 {
        const QUARTER: Self = 0.25;
        const ZERO: Self = 0.0;
    }

    /// Writes a quarter into every output channel.
    unsafe fn synthesize<S: Sample>(args: &ProcessArgs<'_>) -> bool {
        for &out in args.outputs.iter() {
            let out = out.cast::<S>();
            for i in 0..args.num_frames as usize {
                // SAFETY: `synthesize` requires each output channel to hold `num_frames` writable
                // samples of `S`, so `i` stays in bounds.
                unsafe { *out.add(i) = S::QUARTER };
            }
        }
        true
    }

    #[derive(Default)]
    struct B;

    impl Vst3Backend for B {
        fn audio_block(&self, _: u32, block: &mut dyn FnMut(&mut dyn Vst3Block)) -> bool {
            block(&mut B);
            true
        }
    }

    impl Vst3Block for B {
        unsafe fn process_f32(&mut self, args: &mut ProcessArgs<'_>) -> bool {
            // SAFETY: `process_f32`'s contract (valid channel pointers for `num_frames`) is
            // `synthesize`'s.
            unsafe { synthesize::<f32>(args) }
        }
        unsafe fn process_f64(&mut self, args: &mut ProcessArgs<'_>) -> bool {
            // SAFETY: `process_f64`'s contract (valid channel pointers for `num_frames`) is
            // `synthesize`'s.
            unsafe { synthesize::<f64>(args) }
        }
    }

    fn bus_channels(_: u32, output: bool, bus: u32) -> u32 {
        if output && bus == 0 { 2 } else { 0 }
    }

    fn audible_block<S: Sample>(com: &Component, sample_size: i32) -> bool {
        let mut setup = ProcessSetup {
            processMode: 0,
            symbolicSampleSize: sample_size,
            maxSamplesPerBlock: 16,
            sampleRate: 48000.0,
        };
        // SAFETY: `com` is a live interface owned by this test; every pointer argument is a local
        // or a test-owned object that outlives the call (or null, which `setupProcessing` must
        // reject or accept).
        if unsafe { com.setupProcessing(&raw mut setup) } != kResultOk {
            return false;
        }
        // SAFETY: `com` is a live interface owned by this test.
        if unsafe { com.setActive(1) } != kResultOk {
            return false;
        }
        let rendered = render_block::<S>(com, sample_size);
        // SAFETY: `com` is a live interface owned by this test.
        unsafe { com.setActive(0) };
        rendered
    }

    fn render_block<S: Sample>(com: &Component, sample_size: i32) -> bool {
        let mut samples = [[S::ZERO; 16]; 2];
        let [a, b] = &mut samples;
        let mut channels = [a.as_mut_ptr(), b.as_mut_ptr()];
        // SAFETY: `AudioBusBuffers` is a plain-old-data SDK struct (integers, arrays and raw
        // pointers), so all-zero is a valid value.
        let mut output: AudioBusBuffers = unsafe { std::mem::zeroed() };
        output.numChannels = 2;
        output.__field0.channelBuffers32 = channels.as_mut_ptr().cast();
        // SAFETY: `ProcessData` is a plain-old-data SDK struct (integers, arrays and raw pointers),
        // so all-zero is a valid value.
        let mut data: ProcessData = unsafe { std::mem::zeroed() };
        data.symbolicSampleSize = sample_size;
        data.numSamples = 16;
        data.numOutputs = 1;
        data.outputs = &raw mut output;
        // Hosts may reuse a bus previously marked silent; every render
        // publishes its own silence state.
        for _ in 0..2 {
            output.silenceFlags = 3;
            // SAFETY: `com` is a live interface owned by this test; every pointer argument is a
            // local or a test-owned object that outlives the call (or null, which `process` must
            // reject or accept).
            if unsafe { com.process(&raw mut data) } != kResultOk {
                return false;
            }
            for (ch, buf) in samples.iter().enumerate() {
                let host = if output.silenceFlags & (1 << ch) != 0 {
                    0.0
                } else {
                    buf[0].into()
                };
                if (host - 0.25).abs() > f64::EPSILON {
                    return false;
                }
            }
        }
        true
    }

    #[test]
    fn generated_audio_reaches_hosts_that_honor_silence_flags() {
        let desc = PluginDescriptor {
            num_outputs: 2,
            max_outputs: 2,
            output_bus_kinds: vec![0],
            supports_f64: true,
            ..descriptor()
        };
        let reg = registration_with(desc, boxed::<B>, bus_channels, Vec::new());
        let com = component(reg);
        assert!(
            audible_block::<f32>(&com, SymbolicSampleSizes_::kSample32 as i32),
            "32-bit"
        );
        assert!(
            audible_block::<f64>(&com, SymbolicSampleSizes_::kSample64 as i32),
            "64-bit"
        );
    }
}

mod output_events {
    use super::*;

    static NEXT: AtomicU32 = AtomicU32::new(0);
    static RESULT: AtomicU32 = AtomicU32::new(99);
    #[derive(Default)]
    struct B;

    impl Vst3Backend for B {
        fn audio_block(&self, _: u32, block: &mut dyn FnMut(&mut dyn Vst3Block)) -> bool {
            block(&mut B);
            true
        }
    }

    impl Vst3Block for B {
        fn for_each_output_param(&mut self, f: &mut dyn FnMut(u32, i32, f64) -> bool) {
            f(0, 0, 0.0);
        }
        fn next_output_event(&mut self, event: &mut Vst3NativeEvent) -> u32 {
            if NEXT.fetch_add(1, SeqCst) == 0 {
                event.kind = Event_::EventTypes_::kNoteOnEvent as u32;
                1
            } else {
                0
            }
        }
        fn finish_output_events(&mut self, result: u32) {
            RESULT.store(result, SeqCst);
        }
    }
    struct Events(AtomicU32);
    impl Class for Events {
        type Interfaces = (IEventList,);
    }
    impl IEventListTrait for Events {
        unsafe fn getEventCount(&self) -> i32 {
            0
        }
        unsafe fn getEvent(&self, _: i32, _: *mut Event) -> tresult {
            kResultFalse
        }
        unsafe fn addEvent(&self, event: *mut Event) -> tresult {
            assert_eq!(
                // SAFETY: The component passes `addEvent` a valid `Event` that lives for the call.
                unsafe { (*event).r#type },
                Event_::EventTypes_::kNoteOnEvent as u16
            );
            self.0.fetch_add(1, SeqCst);
            kResultOk
        }
    }
    #[test]
    fn note_is_delivered_without_parameter_output_queue() {
        NEXT.store(0, SeqCst);
        RESULT.store(99, SeqCst);
        let reg = registration::<B>(descriptor(), Vec::new());
        let com = component(reg);
        let events = ComWrapper::new(Events(AtomicU32::new(0)));
        // SAFETY: `ProcessData` is a plain-old-data SDK struct (integers, arrays and raw pointers),
        // so all-zero is a valid value.
        let mut data: ProcessData = unsafe { std::mem::zeroed() };
        data.numSamples = 1;
        data.outputEvents = events.as_com_ref::<IEventList>().unwrap().as_ptr();
        // SAFETY: `com` is a live interface owned by this test.
        assert_eq!(unsafe { com.setActive(1) }, kResultOk);
        // SAFETY: `com` is a live interface owned by this test; every pointer argument is a local
        // or a test-owned object that outlives the call (or null, which `process` must reject or
        // accept).
        assert_eq!(unsafe { com.process(&raw mut data) }, kResultOk);
        assert_eq!(events.0.load(SeqCst), 1);
        assert_eq!(RESULT.load(SeqCst), 2);
    }
}

mod arrangements {
    use super::*;
    fn channels(_: u32, _: bool, _: u32) -> u32 {
        8
    }
    #[test]
    fn rejects_noncanonical_mask_without_changing_current_layout() {
        let reg = registration_with(
            PluginDescriptor {
                output_bus_kinds: vec![0],
                num_outputs: 8,
                max_outputs: 8,
                ..descriptor()
            },
            boxed::<Fake>,
            channels,
            Vec::new(),
        );
        let com = component(reg);
        let mut cine: SpeakerArrangement = 0xff;
        assert_eq!(
            // SAFETY: `com` is a live interface owned by this test; every pointer argument is a
            // local or a test-owned object that outlives the call (or null, which
            // `setBusArrangements` must reject or accept).
            unsafe { com.setBusArrangements(std::ptr::null_mut(), 0, &raw mut cine, 1) },
            kResultFalse
        );
        let mut actual = 0;
        assert_eq!(
            // SAFETY: `com` is a live interface owned by this test; every pointer argument is a
            // local or a test-owned object that outlives the call (or null, which
            // `getBusArrangement` must reject or accept).
            unsafe { com.getBusArrangement(BusDirections_::kOutput as i32, 0, &raw mut actual) },
            kResultOk
        );
        assert_eq!(actual, 0x63f);
        assert_eq!(
            // SAFETY: `com` is a live interface owned by this test; every pointer argument is a
            // local or a test-owned object that outlives the call (or null, which
            // `setBusArrangements` must reject or accept).
            unsafe { com.setBusArrangements(std::ptr::null_mut(), 0, &raw mut actual, 1) },
            kResultOk
        );
    }
}

// ---------------------------------------------------------------------------
// editor_threads (Linux: the host IRunLoop wake)
// ---------------------------------------------------------------------------

#[cfg(target_os = "linux")]
mod threads {
    //! Editor -> host calls made off the host UI thread (a Linux editor's
    //! own X11 thread) reach `IComponentHandler` and `IPlugFrame` only on the
    //! UI thread, in order, woken through the host `IRunLoop`'s event handler.

    use std::sync::{Arc, Mutex};
    use std::thread::ThreadId;

    use super::super::component::{DRAIN_EDITS, EditOp, TRANSITION_EDITS};
    use super::super::{begin_edit, end_edit, perform_edit, request_resize};
    use super::*;

    pub(super) struct State {
        ui: ThreadId,
        calls: Mutex<String>,
        ctx: std::sync::OnceLock<Ctx>,
        flood: AtomicBool,
        burst: AtomicI32,
        worker_on_begin: AtomicBool,
        pub emit_on_resize: AtomicBool,
    }

    impl State {
        pub fn record(&self, c: char) {
            // A host call off the UI thread shows up as '!'.
            let c = if std::thread::current().id() == self.ui {
                c
            } else {
                '!'
            };
            self.calls.lock().unwrap().push(c);
        }
        fn calls(&self) -> String {
            self.calls.lock().unwrap().clone()
        }
        fn clear(&self) {
            self.calls.lock().unwrap().clear();
        }
    }

    #[derive(Clone, Copy, PartialEq)]
    enum Kind {
        Normal,
        Replacement,
        Slow,
        /// Releases `victim` from inside performEdit.
        Drop,
    }

    struct Handler {
        st: Arc<State>,
        kind: Kind,
        victim: AtomicUsize,
    }

    impl Class for Handler {
        type Interfaces = (IComponentHandler,);
    }

    fn handler(st: &Arc<State>, kind: Kind) -> ComWrapper<Handler> {
        ComWrapper::new(Handler {
            st: st.clone(),
            kind,
            victim: AtomicUsize::new(0),
        })
    }

    fn hp(h: &ComWrapper<Handler>) -> *mut IComponentHandler {
        h.as_com_ref::<IComponentHandler>().unwrap().as_ptr()
    }

    fn off_ui(f: impl FnOnce() + Send + 'static) {
        std::thread::spawn(f).join().unwrap();
    }

    impl IComponentHandlerTrait for Handler {
        unsafe fn beginEdit(&self, _: ParamID) -> tresult {
            if self.kind == Kind::Slow {
                TEARDOWN_STAGE.store(1, SeqCst);
                while TEARDOWN_STAGE.load(SeqCst) != 2 {
                    std::thread::yield_now();
                }
                if DESTROYED.load(SeqCst) {
                    BAD.store(true, SeqCst);
                }
                return kResultOk;
            }
            self.st.record(if self.kind == Kind::Replacement {
                'B'
            } else {
                'b'
            });
            if self.st.worker_on_begin.swap(false, SeqCst) {
                let ctx = *self.st.ctx.get().unwrap();
                off_ui(move || end_edit(ctx, 7));
            }
            kResultOk
        }

        unsafe fn performEdit(&self, _: ParamID, value: ParamValue) -> tresult {
            if self.kind == Kind::Drop {
                release(self.victim.load(SeqCst) as *mut IComponent);
                if DESTROYED.load(SeqCst) {
                    BAD.store(true, SeqCst); // our call is still inside it
                }
                return kResultOk;
            }
            let c = match self.kind {
                Kind::Replacement => 'P',
                _ if (value - 0.5).abs() < f64::EPSILON => 'p',
                _ => '?',
            };
            self.st.record(c);
            // A worker that submits again for every edit the host takes.
            let burst = self.st.burst.load(SeqCst);
            if self.st.flood.load(SeqCst) || burst > 0 {
                if burst > 0 {
                    self.st.burst.fetch_sub(1, SeqCst);
                }
                let ctx = *self.st.ctx.get().unwrap();
                off_ui(move || perform_edit(ctx, 7, 0.5));
            }
            kResultOk
        }

        unsafe fn endEdit(&self, _: ParamID) -> tresult {
            self.st.record(if self.kind == Kind::Replacement {
                'E'
            } else {
                'e'
            });
            kResultOk
        }

        unsafe fn restartComponent(&self, _: int32) -> tresult {
            self.st.record('x');
            kResultOk
        }
    }

    static WORKER_ON_RESIZE: AtomicBool = AtomicBool::new(false);
    static WATCH: AtomicUsize = AtomicUsize::new(0);
    static DESTROYED: AtomicBool = AtomicBool::new(false);
    static TEARDOWN_STAGE: AtomicI32 = AtomicI32::new(0);
    static BAD: AtomicBool = AtomicBool::new(false);

    /// Records its host, as `Vst3Instance` does from `bind_host`.
    #[derive(Default)]
    struct B {
        host: std::sync::OnceLock<Ctx>,
    }

    impl Drop for B {
        fn drop(&mut self) {
            if self
                .host
                .get()
                .is_some_and(|&h| ctx_key(h) == WATCH.load(SeqCst))
            {
                DESTROYED.store(true, SeqCst);
            }
        }
    }

    impl Vst3Backend for B {
        fn gui_has_editor(&self) -> bool {
            true
        }
        fn gui_set_size(&self, _: u32, _: u32) {
            let ctx = *self.host.get().unwrap();
            if WORKER_ON_RESIZE.load(SeqCst) {
                off_ui(move || end_edit(ctx, 7));
            } else {
                begin_edit(ctx, 8);
                end_edit(ctx, 8);
            }
        }
        fn bind_host(
            &self,
            host: std::sync::Weak<Host>,
            _: std::sync::Weak<super::super::HostWakes>,
        ) {
            let _ = self.host.set(leak(host));
        }
    }

    /// The eventfd has a pending wake (left pending for the host loop).
    fn readable(fd: i32) -> bool {
        let mut v = 0u64;
        // SAFETY: `fd` is the component's live eventfd, and `v` is an 8-byte local, the size
        // eventfd I/O requires.
        unsafe {
            libc::read(fd, (&raw mut v).cast(), 8) > 0 && {
                libc::write(fd, (&raw const v).cast(), 8);
                true
            }
        }
    }

    #[test]
    #[allow(clippy::too_many_lines)]
    fn editor_calls_off_the_ui_thread() {
        let st = Arc::new(State {
            ui: std::thread::current().id(),
            calls: Mutex::new(String::new()),
            ctx: std::sync::OnceLock::new(),
            flood: AtomicBool::new(false),
            burst: AtomicI32::new(0),
            worker_on_begin: AtomicBool::new(false),
            emit_on_resize: AtomicBool::new(false),
        });
        let reg = registration::<B>(descriptor(), Vec::new());
        let normal = handler(&st, Kind::Normal);
        let next = handler(&st, Kind::Replacement);
        let frame = ComWrapper::new(LoopFrame::new(FrameCore {
            threads: Some(st.clone()),
            ..FrameCore::new(640, 480)
        }));
        let fp = frame_ptr(&frame);

        let com = component(reg);
        let c: &Component = &com;
        let ctx = ctx_of(&com);
        let _ = st.ctx.set(ctx);
        let ctx_u = ctx;
        // SAFETY: `c` is a live `IEditController` owned by this test, and callers pass a live
        // `IComponentHandler` pointer (or null) that remains valid for the call.
        let set_handler = |h: *mut IComponentHandler| unsafe { c.setComponentHandler(h) };
        set_handler(hp(&normal));
        // No wake yet: worker edits wait for the next UI-thread operation.
        off_ui(move || begin_edit(ctx_u, 7));
        assert_eq!(st.calls(), "");
        // SAFETY: `c` is a live interface owned by this test, and `getParamNormalized` takes no
        // pointers here.
        unsafe { c.getParamNormalized(7) };
        assert_eq!(st.calls(), "b");
        end_edit(ctx, 7);
        assert_eq!(st.calls(), "be");
        st.clear();
        // A gesture remains open even with an empty queue during a swap.
        begin_edit(ctx, 7);
        set_handler(hp(&next));
        end_edit(ctx, 7);
        assert_eq!(st.calls(), "beBE");
        set_handler(hp(&normal));
        st.clear();
        // SAFETY: `c` is a live component owned by this test, and `createView` returns null or an
        // owned view reference, which `from_raw` adopts.
        let view = unsafe { ComPtr::from_raw(c.createView(c"editor".as_ptr())) }.unwrap();
        // SAFETY: `view` is a live `IPlugView` owned by this test, and callers pass a live
        // `IPlugFrame` pointer (or null) that remains valid for the call.
        let set_frame = |f: *mut IPlugFrame| unsafe { view.setFrame(f) };
        assert!(
            set_frame(fp) == kResultOk && frame.has_handler() && frame.timers.load(SeqCst) == 0
        );
        let edits = || com.host.edit_counts();
        let fd = || frame.fd.load(SeqCst);
        let resizes = || frame.core.resizes.load(SeqCst);
        let flood = |on: bool| st.flood.store(on, SeqCst);
        let p = |n: usize| "p".repeat(n);

        // A gesture and a resize from the editor's own thread wait for the loop.
        off_ui(move || {
            let ctx = ctx_u;
            begin_edit(ctx, 7);
            perform_edit(ctx, 7, 0.5);
            end_edit(ctx, 7);
            assert!(request_resize(ctx, 640, 480));
        });
        assert!(st.calls().is_empty() && resizes() == 0 && readable(fd()));
        frame.pump();
        assert_eq!((st.calls().as_str(), resizes()), ("bper", 1));

        // A call on the UI thread goes first through whatever is queued.
        st.clear();
        off_ui(move || begin_edit(ctx_u, 7));
        end_edit(ctx, 7);
        assert_eq!(st.calls(), "be");

        // A synchronous resize -> onSize -> editor callback must not jump
        // ahead of the rest of the batch already being delivered.
        st.clear();
        st.emit_on_resize.store(true, SeqCst);
        off_ui(move || {
            let ctx = ctx_u;
            begin_edit(ctx, 7);
            request_resize(ctx, 640, 480);
            perform_edit(ctx, 7, 0.5);
            end_edit(ctx, 7);
        });
        frame.pump();
        assert_eq!(st.calls(), "brpebe");

        // A worker that never stops submitting cannot hold the UI thread:
        // one wake makes a bounded number of calls, then asks for another.
        st.clear();
        flood(true);
        off_ui(move || perform_edit(ctx_u, 7, 0.5));
        frame.pump();
        assert!(st.calls() == p(DRAIN_EDITS) && readable(fd()));
        flood(false);
        frame.pump();
        assert_eq!(st.calls(), p(DRAIN_EDITS + 1));

        // A large backlog is delivered DRAIN_EDITS at a time, in order.
        st.clear();
        off_ui(move || {
            let ctx = ctx_u;
            for _ in 0..3 * DRAIN_EDITS {
                perform_edit(ctx, 7, 0.5);
            }
            end_edit(ctx, 7);
        });
        frame.pump();
        assert!(st.calls() == p(DRAIN_EDITS) && readable(fd()));
        frame.pump();
        frame.pump();
        assert!(st.calls() == p(3 * DRAIN_EDITS) && readable(fd()));
        frame.pump();
        assert!(st.calls() == p(3 * DRAIN_EDITS) + "e" && edits().0 == 0);

        // A backlog far past both budgets with two gestures open: one wake
        // still delivers DRAIN_EDITS, and a handler change delivers its
        // budget, ends both gestures on the old handler and reopens them on
        // the new one, ahead of the rest, in order.
        st.clear();
        let big = 4 * TRANSITION_EDITS;
        off_ui(move || {
            let ctx = ctx_u;
            begin_edit(ctx, 7);
            begin_edit(ctx, 9);
            for _ in 0..big {
                perform_edit(ctx, 7, 0.5);
            }
        });
        frame.pump();
        assert_eq!(st.calls(), "bb".to_owned() + &p(DRAIN_EDITS - 2));
        set_handler(hp(&next));
        let head = "bb".to_owned() + &p(DRAIN_EDITS + TRANSITION_EDITS - 2) + "ee";
        assert_eq!(st.calls(), head);
        while edits().0 != 0 {
            frame.pump();
        }
        end_edit(ctx, 7);
        end_edit(ctx, 9);
        let rest = "P".repeat(big + 2 - DRAIN_EDITS - TRANSITION_EDITS);
        assert_eq!(st.calls(), head + "BB" + &rest + "EE");
        assert_eq!(edits().1, 0);
        set_handler(hp(&normal));

        // Every UI operation stays behind the remainder of a saturated drain.
        for op in ['b', 'p', 'e', 'r'] {
            st.clear();
            flood(true);
            off_ui(move || perform_edit(ctx_u, 7, 0.5));
            match op {
                'b' => begin_edit(ctx, 7),
                'p' => perform_edit(ctx, 7, 0.5),
                'e' => end_edit(ctx, 7),
                _ => assert!(request_resize(ctx, 640, 480)),
            }
            assert!(st.calls() == p(DRAIN_EDITS) && readable(fd()), "{op}");
            flood(false);
            frame.pump();
            assert_eq!(st.calls(), p(DRAIN_EDITS + 1) + &op.to_string());
        }

        // A burst longer than one wake, under way when the handler changes
        // or the editor detaches: all of it still reaches the old handler on
        // the UI thread, and nothing is left queued.
        st.clear();
        st.burst.store(20, SeqCst);
        off_ui(move || perform_edit(ctx_u, 7, 0.5));
        set_handler(hp(&next));
        assert!(st.calls() == p(21) && edits().0 == 0);
        set_handler(hp(&normal));
        st.clear();
        st.burst.store(20, SeqCst);
        off_ui(move || perform_edit(ctx_u, 7, 0.5));
        assert_eq!(set_frame(std::ptr::null_mut()), kResultOk);
        assert!(st.calls() == p(21) && edits().0 == 0);
        assert_eq!(set_frame(fp), kResultOk);

        // A submitter that never stops cannot hold a handler change: past
        // the transition budget its gesture ends on the old handler and goes
        // on in a fresh one on the new handler.
        st.clear();
        flood(true);
        off_ui(move || {
            let ctx = ctx_u;
            begin_edit(ctx, 7);
            perform_edit(ctx, 7, 0.5);
        });
        set_handler(hp(&next));
        flood(false);
        frame.pump();
        end_edit(ctx, 7);
        let calls = st.calls();
        let e = calls.find('e').unwrap();
        assert_eq!(e, TRANSITION_EDITS);
        assert_eq!(
            calls,
            "b".to_owned() + &p(e - 1) + "eB" + &"P".repeat(calls.len() - e - 3) + "E"
        );
        assert_eq!(edits(), (0, 0));
        set_handler(hp(&normal));

        // A detach under the same flood leaves the rest for the next call.
        st.clear();
        flood(true);
        off_ui(move || perform_edit(ctx_u, 7, 0.5));
        assert_eq!(set_frame(std::ptr::null_mut()), kResultOk);
        assert!(st.calls() == p(TRANSITION_EDITS) && edits().0 != 0);
        flood(false);
        end_edit(ctx, 7); // no frame now: delivered in place, after the rest
        assert_eq!(st.calls(), p(TRANSITION_EDITS + 1) + "e");
        assert_eq!(set_frame(fp), kResultOk);

        // A worker holds the last reference when the host lets go, with an
        // edit queued for the still-bound UI thread: teardown runs on the
        // worker, drops the edit and makes no host call there.
        {
            DESTROYED.store(false, SeqCst);
            let (other, other_ctx) = raw_component_id(reg);
            let other_host = other_ctx.upgrade().unwrap();
            WATCH.store(ctx_key(other_ctx), SeqCst);
            // SAFETY: `other` is a live COM object owned by this test and outlives the borrow;
            // `from_raw` maps null to `None`.
            let controller = unsafe { ComRef::from_raw(other) }
                .unwrap()
                .cast::<IEditController>()
                .unwrap();
            // SAFETY: `controller` is a live interface owned by this test; every pointer argument
            // is a local or a test-owned object that outlives the call (or null, which
            // `setComponentHandler` must reject or accept).
            unsafe { controller.setComponentHandler(hp(&normal)) };
            drop(controller);
            let loop2 = ComWrapper::new(LoopFrame::new(FrameCore::new(640, 480)));
            // A bound wake, and no view to unbind it.
            // SAFETY: `loop2` is a live frame wrapper owned by this test.
            unsafe { other_host.update_run_loop_registration(Some(frame_ptr(&loop2).cast())) };
            drop(other_host);
            assert!(loop2.has_handler());
            st.clear();
            let step = Arc::new(AtomicI32::new(0));
            let worker = {
                let step = step.clone();
                std::thread::spawn(move || {
                    let host = other_ctx.upgrade().unwrap();
                    host.submit(EditOp::Perform(7, 0.5));
                    step.store(1, SeqCst);
                    while step.load(SeqCst) != 2 {
                        std::thread::yield_now();
                    }
                })
            };
            while step.load(SeqCst) != 1 {
                std::thread::yield_now();
            }
            release(other);
            assert!(!DESTROYED.load(SeqCst));
            step.store(2, SeqCst);
            worker.join().unwrap();
            assert!(DESTROYED.load(SeqCst) && st.calls().is_empty() && !loop2.has_handler());
        }

        // Enqueue from a worker while the old handler is draining. Its End
        // must finish on that handler, before replacing or clearing it.
        for target in [hp(&next), std::ptr::null_mut()] {
            st.clear();
            st.emit_on_resize.store(true, SeqCst);
            WORKER_ON_RESIZE.store(true, SeqCst);
            off_ui(move || {
                let ctx = ctx_u;
                begin_edit(ctx, 7);
                request_resize(ctx, 640, 480);
                perform_edit(ctx, 7, 0.5);
            });
            set_handler(target);
            assert_eq!(st.calls(), "brpe");
            if !target.is_null() {
                begin_edit(ctx, 8);
                end_edit(ctx, 8);
                assert_eq!(st.calls(), "brpeBE");
            }
            set_handler(hp(&normal));
        }
        WORKER_ON_RESIZE.store(false, SeqCst);

        // A worker enqueue inside the detach drain: the run-loop binding
        // stays live until this batch also finishes.
        st.clear();
        st.worker_on_begin.store(true, SeqCst);
        off_ui(move || {
            let ctx = ctx_u;
            begin_edit(ctx, 7);
            perform_edit(ctx, 7, 0.5);
        });
        assert_eq!(set_frame(std::ptr::null_mut()), kResultOk);
        assert!(st.calls() == "bpe" && !frame.has_handler() && frame.timers.load(SeqCst) == 0);
        assert_eq!(set_frame(fp), kResultOk);

        // Detaching delivers the rest: the host never stays mid-gesture.
        st.clear();
        off_ui(move || {
            let ctx = ctx_u;
            begin_edit(ctx, 7);
            end_edit(ctx, 7);
        });
        assert_eq!(set_frame(std::ptr::null_mut()), kResultOk);
        assert!(st.calls() == "be" && !frame.has_handler() && frame.timers.load(SeqCst) == 0);

        // With no run loop bound, calls go straight through.
        st.clear();
        begin_edit(ctx, 7);
        assert_eq!(st.calls(), "b");
        drop(view);
        drop(com);

        // The UI callback pins its host while another thread releases it.
        {
            DESTROYED.store(false, SeqCst);
            TEARDOWN_STAGE.store(0, SeqCst);
            let slow = handler(&st, Kind::Slow);
            let (other, other_ctx) = raw_component_id(reg);
            WATCH.store(ctx_key(other_ctx), SeqCst);
            // SAFETY: `other` is a live COM object owned by this test and outlives the borrow;
            // `from_raw` maps null to `None`.
            let controller = unsafe { ComRef::from_raw(other) }
                .unwrap()
                .cast::<IEditController>()
                .unwrap();
            // SAFETY: `controller` is a live interface owned by this test; every pointer argument
            // is a local or a test-owned object that outlives the call (or null, which
            // `setComponentHandler` must reject or accept).
            unsafe { controller.setComponentHandler(hp(&slow)) };
            drop(controller);
            let other_u = other as usize;
            let worker = std::thread::spawn(move || {
                while TEARDOWN_STAGE.load(SeqCst) != 1 {
                    std::thread::yield_now();
                }
                release(other_u as *mut IComponent);
                assert!(!DESTROYED.load(SeqCst));
                TEARDOWN_STAGE.store(2, SeqCst);
            });
            begin_edit(other_ctx, 3);
            worker.join().unwrap();
            assert!(DESTROYED.load(SeqCst));
            end_edit(other_ctx, 3);
        }

        // The host drops its last reference from inside performEdit: the
        // instance outlives the callback and goes when the editor call
        // returns.
        {
            DESTROYED.store(false, SeqCst);
            let dropper = handler(&st, Kind::Drop);
            let (victim, victim_ctx) = raw_component_id(reg);
            WATCH.store(ctx_key(victim_ctx), SeqCst);
            dropper.victim.store(victim as usize, SeqCst);
            // SAFETY: `victim` is a live COM object owned by this test and outlives the borrow;
            // `from_raw` maps null to `None`.
            let controller = unsafe { ComRef::from_raw(victim) }
                .unwrap()
                .cast::<IEditController>()
                .unwrap();
            // SAFETY: `controller` is a live interface owned by this test; every pointer argument
            // is a local or a test-owned object that outlives the call (or null, which
            // `setComponentHandler` must reject or accept).
            unsafe { controller.setComponentHandler(hp(&dropper)) };
            drop(controller);
            perform_edit(victim_ctx, 3, 0.5); // no frame: called in place
            assert!(DESTROYED.load(SeqCst));
        }
        assert!(!BAD.load(SeqCst) && !frame.core.bad.load(SeqCst));
    }

    #[test]
    fn factory_loop_delivers_restart_without_a_view() {
        let st = Arc::new(State {
            ui: std::thread::current().id(),
            calls: Mutex::new(String::new()),
            ctx: std::sync::OnceLock::new(),
            flood: AtomicBool::new(false),
            burst: AtomicI32::new(0),
            worker_on_begin: AtomicBool::new(false),
            emit_on_resize: AtomicBool::new(false),
        });
        let frame = ComWrapper::new(LoopFrame::new(FrameCore::new(640, 480)));
        let run_loop = frame.as_com_ref::<Linux::IRunLoop>().unwrap().to_com_ptr();
        let reg = registration::<Fake>(descriptor(), Vec::new());
        let com = ComWrapper::new(Component {
            host: Host::new(reg, Some(run_loop), None).unwrap(),
        });
        let handler = handler(&st, Kind::Normal);
        // SAFETY: `com` is a live interface owned by this test; every pointer argument is a local
        // or a test-owned object that outlives the call (or null, which `setComponentHandler` must
        // reject or accept).
        assert_eq!(unsafe { com.setComponentHandler(hp(&handler)) }, kResultOk);
        let ctx = ctx_of(&com);
        off_ui(move || crate::com::mark_restart(ctx, 4));
        assert_eq!(st.calls(), "");
        frame.pump();
        assert_eq!(st.calls(), "x");
    }
}

// ---------------------------------------------------------------------------
// host_features: runtime catalog, function names, info listener, MIDI learn,
// group edits
// ---------------------------------------------------------------------------

mod host_features {
    use std::sync::Mutex;
    use std::sync::atomic::{AtomicU8, AtomicU64};

    // Only the group-edit tests use it, and they skip macOS.
    #[cfg(not(target_os = "macos"))]
    use moose_core::editor::EditGroup;
    use moose_params::CatalogChange;
    use vst3::Steinberg::Vst::ChannelContext::{
        IInfoListener, IInfoListenerTrait, kChannelColorKey, kChannelNameKey,
    };

    use super::super::component::DynamicSupport;
    use super::*;

    /// A component handler that logs every call it gets.
    #[derive(Default)]
    struct Recorder(Mutex<Vec<String>>);

    impl Recorder {
        fn take(&self) -> Vec<String> {
            std::mem::take(&mut *self.0.lock().unwrap())
        }
        fn log(&self, entry: String) -> tresult {
            self.0.lock().unwrap().push(entry);
            kResultOk
        }
    }

    impl Class for Recorder {
        type Interfaces = (IComponentHandler, IComponentHandler2);
    }

    impl IComponentHandlerTrait for Recorder {
        unsafe fn beginEdit(&self, id: ParamID) -> tresult {
            self.log(format!("begin {id}"))
        }
        unsafe fn performEdit(&self, id: ParamID, _: ParamValue) -> tresult {
            self.log(format!("perform {id}"))
        }
        unsafe fn endEdit(&self, id: ParamID) -> tresult {
            self.log(format!("end {id}"))
        }
        unsafe fn restartComponent(&self, flags: int32) -> tresult {
            self.log(format!("restart {flags}"))
        }
    }

    impl IComponentHandler2Trait for Recorder {
        unsafe fn setDirty(&self, _: TBool) -> tresult {
            self.log("dirty".into())
        }
        unsafe fn requestOpenEditor(&self, _: FIDString) -> tresult {
            kNotImplemented
        }
        unsafe fn startGroupEdit(&self) -> tresult {
            self.log("group".into())
        }
        unsafe fn finishGroupEdit(&self) -> tresult {
            self.log("group end".into())
        }
    }

    fn attach(com: &ComWrapper<Component>) -> ComWrapper<Recorder> {
        let recorder = ComWrapper::new(Recorder::default());
        let handler = recorder.as_com_ref::<IComponentHandler>().unwrap().as_ptr();
        // SAFETY: `com` is a live `IEditController` owned by this test, and `handler` is a live
        // `IComponentHandler` owned by `recorder` that remains valid for the call.
        assert_eq!(unsafe { com.setComponentHandler(handler) }, kResultOk);
        recorder
    }

    fn param(id: u32) -> ParamDescriptor {
        ParamDescriptor {
            id,
            name: "Param".into(),
            short_name: "Param".into(),
            flags: ParameterInfo_::ParameterFlags_::kCanAutomate as i32,
            ..ParamDescriptor::default()
        }
    }

    /// `IHostApplication` that reports a fixed name.
    struct App(&'static str);

    impl Class for App {
        type Interfaces = (IHostApplication,);
    }

    impl IHostApplicationTrait for App {
        unsafe fn getName(&self, name: *mut String128) -> tresult {
            // SAFETY: The component passes `getName` a writable `String128`.
            super::super::utf16_into(unsafe { &mut *name }, self.0);
            kResultOk
        }
        unsafe fn createInstance(
            &self,
            _: *mut TUID,
            _: *mut TUID,
            _: *mut *mut c_void,
        ) -> tresult {
            kNotImplemented
        }
    }

    fn initialize_in(com: &ComWrapper<Component>, host: &'static str) {
        let app = ComWrapper::new(App(host));
        let context = app.as_com_ref::<FUnknown>().unwrap().as_ptr();
        // SAFETY: `com` is a live interface owned by this test; every pointer argument is a local
        // or a test-owned object that outlives the call (or null, which `initialize` must reject or
        // accept).
        assert_eq!(unsafe { com.initialize(context) }, kResultOk);
    }

    #[test]
    fn host_names_pick_the_dynamic_mode() {
        assert_eq!(
            DynamicSupport::for_host("Cubase Pro 14"),
            DynamicSupport::Reload
        );
        assert_eq!(DynamicSupport::for_host("Nuendo"), DynamicSupport::Reload);
        assert_eq!(DynamicSupport::for_host("REAPER"), DynamicSupport::SlotPool);
        let reg = registration::<Fake>(descriptor(), Vec::new());
        let com = component(reg);
        assert_eq!(
            com.host.dynamic_support(),
            DynamicSupport::SlotPool,
            "before initialize"
        );
        initialize_in(&com, "Nuendo 13");
        assert_eq!(com.host.dynamic_support(), DynamicSupport::Reload);
    }

    /// GAP-1: the host name from `setHostContext` reaches instantiation and
    /// the one from `initialize` reaches the backend (for `prepare`).
    #[test]
    fn host_name_reaches_create_and_backend() {
        use std::sync::Mutex;
        static CREATED: Mutex<Vec<moose_core::info::HostIdentity>> = Mutex::new(Vec::new());
        static NAMED: Mutex<Vec<String>> = Mutex::new(Vec::new());

        #[derive(Default)]
        struct NameProbe;
        impl Vst3Backend for NameProbe {
            fn set_host_name(&self, name: &str) {
                NAMED.lock().unwrap().push(name.to_owned());
            }
        }
        struct NamedFactory;
        impl Vst3FactoryBackend for NamedFactory {
            fn create(
                &self,
                host: &moose_core::info::HostIdentity,
            ) -> Option<Box<dyn Vst3Backend>> {
                CREATED.lock().unwrap().push(host.clone());
                Some(Box::new(NameProbe))
            }
        }

        let reg: &'static Registration = Box::leak(Box::new(Registration {
            desc: descriptor(),
            factory: Box::new(NamedFactory),
            params: Vec::new(),
        }));

        let factory = super::super::factory::new_test_factory(reg);
        let f3 = factory
            .to_com_ptr::<IPluginFactory3>()
            .expect("IPluginFactory3");
        let app = ComWrapper::new(App("Bitwig Studio"));
        let context = app.as_com_ref::<FUnknown>().unwrap().as_ptr();
        // SAFETY: `f3` is live and `context` points at the local `app`.
        assert_eq!(unsafe { f3.setHostContext(context) }, kResultOk);
        let mut obj: *mut c_void = std::ptr::null_mut();
        let iid = <IComponent as vst3::com_scrape_types::Interface>::IID;
        assert_eq!(
            // SAFETY: `f3` is live; the class and interface ids and `obj` are locals.
            unsafe {
                f3.createInstance(
                    reg.desc.cid.as_ptr().cast(),
                    iid.as_ptr().cast(),
                    &raw mut obj,
                )
            },
            kResultOk
        );
        // SAFETY: `obj` is the owned component `createInstance` just returned.
        drop(unsafe { ComPtr::<IComponent>::from_raw(obj.cast()) });
        let created = CREATED.lock().unwrap().pop().expect("created");
        assert_eq!(created.format, moose_core::info::HostFormat::Vst3);
        assert_eq!(created.name.as_deref(), Some("Bitwig Studio"));

        let com = component(reg);
        initialize_in(&com, "Nuendo 13");
        assert_eq!(
            NAMED.lock().unwrap().last().map(String::as_str),
            Some("Nuendo 13")
        );
    }

    // --- catalog wake ---------------------------------------------------------

    static WAKE: Mutex<Option<std::sync::Arc<WakerFn>>> = Mutex::new(None);
    static CHANGES: AtomicU8 = AtomicU8::new(0);

    #[derive(Default)]
    struct Catalog;

    impl Vst3Backend for Catalog {
        fn set_catalog_waker(&self, wake: Option<WakerFn>) {
            *WAKE.lock().unwrap() = wake.map(std::sync::Arc::new);
        }
        fn take_catalog_changes(&self) -> u8 {
            CHANGES.swap(0, SeqCst)
        }
    }

    /// What a committed `DynamicParams` edit does: set its pending bits and
    /// notify the signal, from a worker thread.
    fn commit(change: CatalogChange) {
        CHANGES.fetch_or(change.bits(), SeqCst);
        let wake = WAKE.lock().unwrap().clone().expect("catalog waker bound");
        std::thread::spawn(move || wake()).join().unwrap();
    }

    #[test]
    fn catalog_wake_sends_restart_flags() {
        use RestartFlags_::*;
        let reg = registration::<Catalog>(descriptor(), Vec::new());
        let com = component(reg);
        let recorder = attach(&com);
        let restart = |flags: u32| vec![format!("restart {flags}")];

        com.host.on_ui_tick();
        assert_eq!(
            recorder.take(),
            Vec::<String>::new(),
            "no wake, nothing to send"
        );
        for (change, flags) in [
            (CatalogChange::VALUES, kParamValuesChanged),
            (CatalogChange::INFO, kParamTitlesChanged),
            (
                CatalogChange::STRUCTURE,
                kParamTitlesChanged | kParamValuesChanged,
            ),
        ] {
            commit(change);
            com.host.on_ui_tick();
            assert_eq!(
                recorder.take(),
                restart(flags as u32),
                "{change:?} in slot-pool mode"
            );
        }
        com.host.set_dynamic_support(DynamicSupport::Reload);
        commit(CatalogChange::STRUCTURE | CatalogChange::VALUES);
        com.host.on_ui_tick();
        assert_eq!(
            recorder.take(),
            restart((kReloadComponent | kParamValuesChanged) as u32)
        );

        drop(com);
        assert!(WAKE.lock().unwrap().is_none(), "teardown unbinds the wake");
    }

    // --- parameter list ---------------------------------------------------------

    /// Slot 11 is free until `BOUND`; `REVISION` follows it.
    static BOUND: AtomicBool = AtomicBool::new(false);
    static REVISION: AtomicU64 = AtomicU64::new(0);

    #[derive(Default)]
    struct Slots;

    impl Vst3Backend for Slots {
        fn param_presentation(&self, id: u32) -> Option<ParamPresentation> {
            (id == 11 && !BOUND.load(SeqCst)).then(|| ParamPresentation {
                name: "Slot 2".into(),
                hidden: true,
                unavailable: true,
                ..ParamPresentation::default()
            })
        }
        fn param_presentation_revision(&self) -> u64 {
            REVISION.load(SeqCst)
        }
        fn param_affects_presentation(&self, id: u32) -> bool {
            id == 10
        }
    }

    fn listed(com: &Component) -> Vec<(u32, i32)> {
        // SAFETY: `com` is a live interface owned by this test, and `getParameterCount` takes no
        // pointers here.
        (0..unsafe { com.getParameterCount() })
            .map(|i| {
                // SAFETY: `ParameterInfo` is a plain-old-data SDK struct (integers, arrays and raw
                // pointers), so all-zero is a valid value.
                let mut info: ParameterInfo = unsafe { std::mem::zeroed() };
                // SAFETY: `com` is a live interface owned by this test; every pointer argument is a
                // local or a test-owned object that outlives the call (or null, which
                // `getParameterInfo` must reject or accept).
                assert_eq!(unsafe { com.getParameterInfo(i, &raw mut info) }, kResultOk);
                (info.id, info.flags)
            })
            .collect()
    }

    #[test]
    fn slot_pool_hides_and_reload_omits_free_slots() {
        use ParameterInfo_::ParameterFlags_::*;
        use RestartFlags_::*;
        let reg = registration::<Slots>(descriptor(), vec![param(10), param(11), param(12)]);
        let automate = kCanAutomate as i32;
        let hidden = (kIsHidden | kIsReadOnly) as i32;

        let pool = component(reg);
        initialize_in(&pool, "REAPER");
        assert_eq!(
            listed(&pool),
            [(10, automate), (11, hidden), (12, automate)]
        );

        let reload = component(reg);
        initialize_in(&reload, "Cubase 14");
        assert_eq!(listed(&reload), [(10, automate), (12, automate)]);
        // SAFETY: `ParameterInfo` is a plain-old-data SDK struct (integers, arrays and raw
        // pointers), so all-zero is a valid value.
        let mut info: ParameterInfo = unsafe { std::mem::zeroed() };
        assert_eq!(
            // SAFETY: `reload` is a live interface owned by this test; every pointer argument is a
            // local or a test-owned object that outlives the call (or null, which
            // `getParameterInfo` must reject or accept).
            unsafe { reload.getParameterInfo(2, &raw mut info) },
            kInvalidArgument
        );
        let recorder = attach(&reload);

        // A revision bump with no event behind it is not polled.
        BOUND.store(true, SeqCst);
        REVISION.store(1, SeqCst);
        reload.host.on_ui_tick();
        assert_eq!(recorder.take(), Vec::<String>::new());
        // A host write to a parameter that renames others is the event.
        // SAFETY: `reload` is a live interface owned by this test, and `setParamNormalized` takes
        // no pointers here.
        assert_eq!(unsafe { reload.setParamNormalized(10, 0.5) }, kResultOk);
        reload.host.on_ui_tick();
        assert_eq!(
            recorder.take(),
            [format!(
                "restart {}",
                (kParamTitlesChanged | kReloadComponent) as u32
            )]
        );
        assert_eq!(
            listed(&reload),
            [(10, automate), (11, automate), (12, automate)]
        );
    }

    // --- function names ---------------------------------------------------------

    #[derive(Default)]
    struct Mix;

    impl Vst3Backend for Mix {
        fn param_function_name(&self, id: u32) -> Option<&'static CStr> {
            // SAFETY: `kDryWetMix` is a static NUL-terminated string from the SDK bindings.
            (id == 11).then(|| unsafe { CStr::from_ptr(FunctionNameType::kDryWetMix) })
        }
    }

    #[test]
    fn function_names_find_their_parameter() {
        let reg = registration::<Mix>(descriptor(), vec![param(10), param(11)]);
        let com = component(reg);
        let finder = com
            .as_com_ref::<IParameterFunctionName>()
            .expect("IParameterFunctionName");
        let mut id = 0;
        // SAFETY: `finder` is a live interface owned by this test; the names are static C strings
        // and `id` is a writable local.
        unsafe {
            assert_eq!(
                finder.getParameterIDFromFunctionName(
                    kRootUnitId,
                    c"DryWetMix".as_ptr(),
                    &raw mut id
                ),
                kResultTrue
            );
            assert_eq!(id, 11);
            assert_eq!(
                finder.getParameterIDFromFunctionName(
                    kRootUnitId,
                    c"Randomize".as_ptr(),
                    &raw mut id
                ),
                kResultFalse
            );
            assert_eq!(id, kNoParamId);
            assert_eq!(
                finder.getParameterIDFromFunctionName(5, c"DryWetMix".as_ptr(), &raw mut id),
                kResultFalse
            );
        }
    }

    #[test]
    fn remap_param_id_forwards_old_cid_and_handles_nulls() {
        #[derive(Default)]
        struct Remap;

        impl Vst3Backend for Remap {
            fn remap_param_id(&self, cid: [u8; 16], old_id: u32) -> Option<u32> {
                (cid == [0xAB; 16] && old_id == 7).then_some(42)
            }
        }
        let reg = registration::<Remap>(descriptor(), vec![param(42)]);
        let com = component(reg);
        let remap = com.as_com_ref::<IRemapParamID>().expect("IRemapParamID");
        let cid_match: TUID = [0xABu8 as std::ffi::c_char; 16];
        let cid_other: TUID = [0x01u8 as std::ffi::c_char; 16];
        let mut new_id = 0;
        // SAFETY: `remap` is a live interface owned by this test; the TUIDs and `new_id` are locals
        // that outlive each call.
        unsafe {
            assert_eq!(
                remap.getCompatibleParamID(&raw const cid_match, 7, &raw mut new_id),
                kResultOk
            );
            assert_eq!(new_id, 42);
            assert_eq!(
                remap.getCompatibleParamID(&raw const cid_other, 7, &raw mut new_id),
                kResultFalse
            );
            assert_eq!(new_id, kNoParamId);
            assert_eq!(
                remap.getCompatibleParamID(std::ptr::null(), 7, &raw mut new_id),
                kInvalidArgument
            );
            assert_eq!(
                remap.getCompatibleParamID(&raw const cid_match, 7, std::ptr::null_mut()),
                kInvalidArgument
            );
        }
    }

    // --- info listener ----------------------------------------------------------

    /// The host's channel attributes: a name and a colour.
    struct Channel;

    impl Class for Channel {
        type Interfaces = (IAttributeList,);
    }

    fn key_is(id: *const c_char, key: *const c_char) -> bool {
        // SAFETY: The component passes attribute ids as NUL-terminated SDK key strings; the keys
        // are static SDK constants.
        unsafe { CStr::from_ptr(id) == CStr::from_ptr(key) }
    }

    impl IAttributeListTrait for Channel {
        unsafe fn setInt(&self, _: IAttributeList_::AttrID, _: int64) -> tresult {
            kNotImplemented
        }
        unsafe fn getInt(&self, id: IAttributeList_::AttrID, value: *mut int64) -> tresult {
            if !key_is(id, kChannelColorKey) {
                return kResultFalse;
            }
            // SAFETY: `getInt` callers pass a writable `int64`.
            unsafe { *value = 0x80FF_2010 };
            kResultOk
        }
        unsafe fn setFloat(&self, _: IAttributeList_::AttrID, _: f64) -> tresult {
            kNotImplemented
        }
        unsafe fn getFloat(&self, _: IAttributeList_::AttrID, _: *mut f64) -> tresult {
            kResultFalse
        }
        unsafe fn setString(&self, _: IAttributeList_::AttrID, _: *const TChar) -> tresult {
            kNotImplemented
        }
        unsafe fn getString(
            &self,
            id: IAttributeList_::AttrID,
            string: *mut TChar,
            bytes: uint32,
        ) -> tresult {
            if !key_is(id, kChannelNameKey) {
                return kResultFalse;
            }
            // SAFETY: `getString` callers pass a writable buffer of `bytes` bytes, i.e. `bytes / 2`
            // `TChar`s.
            let dst = unsafe { std::slice::from_raw_parts_mut(string, bytes as usize / 2) };
            super::super::utf16_into(dst, "Lead \u{b5}");
            kResultOk
        }
        unsafe fn setBinary(
            &self,
            _: IAttributeList_::AttrID,
            _: *const c_void,
            _: uint32,
        ) -> tresult {
            kNotImplemented
        }
        unsafe fn getBinary(
            &self,
            _: IAttributeList_::AttrID,
            _: *mut *const c_void,
            _: *mut uint32,
        ) -> tresult {
            kResultFalse
        }
    }

    static TRACK: Mutex<Option<(Option<String>, Option<u32>)>> = Mutex::new(None);

    #[derive(Default)]
    struct Track;

    impl Vst3Backend for Track {
        fn track_info_changed(&self, info: &Vst3TrackInfo) {
            *TRACK.lock().unwrap() = Some((info.name.clone(), info.color_argb));
        }
    }

    #[test]
    fn info_listener_passes_name_and_colour() {
        let reg = registration::<Track>(descriptor(), Vec::new());
        let com = component(reg);
        let listener = com.as_com_ref::<IInfoListener>().expect("IInfoListener");
        let channel = ComWrapper::new(Channel);
        let list = channel.as_com_ref::<IAttributeList>().unwrap().as_ptr();
        assert_eq!(
            // SAFETY: `listener` is a live `IInfoListener` owned by this test, and `list` is a
            // live `IAttributeList` owned by `channel` that remains valid for the call.
            unsafe { listener.setChannelContextInfos(list) },
            kResultTrue
        );
        assert_eq!(
            *TRACK.lock().unwrap(),
            Some((Some("Lead \u{b5}".to_owned()), Some(0x80FF_2010)))
        );
        assert_eq!(
            // SAFETY: `listener` is a live interface owned by this test; every pointer argument is
            // a local or a test-owned object that outlives the call (or null, which
            // `setChannelContextInfos` must reject or accept).
            unsafe { listener.setChannelContextInfos(std::ptr::null_mut()) },
            kInvalidArgument
        );
    }

    // --- MIDI learn -------------------------------------------------------------

    static LEARNED: Mutex<Vec<(u32, u8, Vst3LearnSource)>> = Mutex::new(Vec::new());

    #[derive(Default)]
    struct Learn;

    impl Vst3Backend for Learn {
        fn midi_learn(&self, bus: u32, channel: u8, source: Vst3LearnSource) -> bool {
            LEARNED.lock().unwrap().push((bus, channel, source));
            !matches!(source, Vst3LearnSource::Midi1(129))
        }
    }

    /// A `Midi2Controller` as a host passes it: the SDK's two bytes land in
    /// the crate's first two fields (see `midi2_source`).
    fn midi2(registered: bool, bank: u8, index: u8) -> Midi2Controller {
        Midi2Controller {
            bank: bank | if registered { 0x80 } else { 0 },
            registered: index,
            index: 0xAA,
            reserved: 0xAA,
        }
    }

    #[test]
    fn midi_learn_reaches_the_plugin() {
        let reg = registration::<Learn>(descriptor(), Vec::new());
        let com = component(reg);
        let learn = com.as_com_ref::<IMidiLearn>().expect("IMidiLearn");
        let learn2 = com.as_com_ref::<IMidiLearn2>().expect("IMidiLearn2");
        // SAFETY: `learn`/`learn2` are live interfaces owned by this test; the calls take only
        // values.
        unsafe {
            assert_eq!(learn.onLiveMIDIControllerInput(0, 3, 74), kResultTrue);
            assert_eq!(
                learn.onLiveMIDIControllerInput(1, 0, ControllerNumbers_::kPitchBend as i16),
                kResultFalse
            );
            assert_eq!(learn.onLiveMIDIControllerInput(0, 16, 1), kInvalidArgument);
            assert_eq!(learn2.onLiveMidi1ControllerInput(2, 15, 7), kResultTrue);
            let rpn = midi2(true, 3, 7);
            assert_eq!(learn2.onLiveMidi2ControllerInput(1, 4, rpn), kResultTrue);
            let nrpn = midi2(false, 127, 127);
            assert_eq!(learn2.onLiveMidi2ControllerInput(0, 15, nrpn), kResultTrue);
            let mut bad = midi2(false, 0, 0);
            bad.registered = 0x80;
            assert_eq!(
                learn2.onLiveMidi2ControllerInput(0, 0, bad),
                kInvalidArgument,
                "index past 7 bits"
            );
            assert_eq!(
                learn2.onLiveMidi2ControllerInput(0, 16, rpn),
                kInvalidArgument
            );
        }
        let midi1 = Vst3LearnSource::Midi1;
        assert_eq!(
            *LEARNED.lock().unwrap(),
            [
                (0, 3, midi1(74)),
                (1, 0, midi1(129)),
                (2, 15, midi1(7)),
                (
                    1,
                    4,
                    Vst3LearnSource::Midi2 {
                        registered: true,
                        bank: 3,
                        index: 7
                    }
                ),
                (
                    0,
                    15,
                    Vst3LearnSource::Midi2 {
                        registered: false,
                        bank: 127,
                        index: 127
                    }
                ),
            ]
        );
    }

    // --- group edits ------------------------------------------------------------

    // macOS: the test thread isn't the main queue, so the calls would queue.
    #[cfg(not(target_os = "macos"))]
    #[test]
    fn group_edits_bracket_the_edits_in_order() {
        let reg = registration::<Fake>(descriptor(), Vec::new());
        let com = component(reg);
        let recorder = attach(&com);
        let ctx = ctx_of(&com);
        crate::com::group_edit(ctx, EditGroup::Begin);
        for id in [1, 2] {
            crate::com::begin_edit(ctx, id);
            crate::com::perform_edit(ctx, id, 0.5);
            crate::com::end_edit(ctx, id);
        }
        crate::com::group_edit(ctx, EditGroup::End);
        let log = recorder.take();
        assert_eq!(
            log,
            [
                "group",
                "begin 1",
                "perform 1",
                "end 1",
                "begin 2",
                "perform 2",
                "end 2",
                "group end"
            ],
        );
    }

    #[cfg(not(target_os = "macos"))]
    #[test]
    fn handler_swap_moves_an_open_group_to_the_new_handler() {
        let reg = registration::<Fake>(descriptor(), Vec::new());
        let com = component(reg);
        let old = attach(&com);
        let ctx = ctx_of(&com);
        crate::com::group_edit(ctx, EditGroup::Begin);
        crate::com::begin_edit(ctx, 1);
        let new = attach(&com);
        crate::com::perform_edit(ctx, 1, 0.5);
        crate::com::end_edit(ctx, 1);
        crate::com::group_edit(ctx, EditGroup::End);
        assert_eq!(old.take(), ["group", "begin 1", "end 1", "group end"]);
        assert_eq!(
            new.take(),
            ["group", "begin 1", "perform 1", "end 1", "group end"]
        );

        // Dropping the handler finishes the group and reopens nothing.
        crate::com::group_edit(ctx, EditGroup::Begin);
        assert_eq!(
            // SAFETY: `com` is a live interface owned by this test; every pointer argument is a
            // local or a test-owned object that outlives the call (or null, which
            // `setComponentHandler` must reject or accept).
            unsafe { com.setComponentHandler(std::ptr::null_mut()) },
            kResultOk
        );
        assert_eq!(new.take(), ["group", "group end"]);
        let last = attach(&com);
        crate::com::begin_edit(ctx, 2);
        assert_eq!(last.take(), ["begin 2"]);
    }
    #[cfg(not(target_os = "macos"))]
    #[test]
    fn nested_group_edits_reach_the_host_once() {
        use EditGroup::{Begin, End};
        let com = component(registration::<Fake>(descriptor(), Vec::new()));
        let old = attach(&com);
        let ctx = ctx_of(&com);
        // A stray extra `End` is ignored, not sent.
        for edge in [Begin, Begin, End, End, End] {
            crate::com::group_edit(ctx, edge);
        }
        assert_eq!(old.take(), ["group", "group end"]);

        // A handler swap mid-nesting closes once and reopens once.
        crate::com::group_edit(ctx, Begin);
        crate::com::group_edit(ctx, Begin);
        let new = attach(&com);
        crate::com::group_edit(ctx, End);
        assert_eq!(new.take(), ["group"], "inner End stays inside the group");
        crate::com::group_edit(ctx, End);
        assert_eq!(old.take(), ["group", "group end"]);
        assert_eq!(new.take(), ["group end"]);
    }
}

// ---------------------------------------------------------------------------
// wayland_embed (Linux: IWaylandHost + IRunLoop)
// ---------------------------------------------------------------------------

#[cfg(target_os = "linux")]
mod wayland_embed {
    //! `WaylandSurfaceID` views: support follows the editor, `attached` opens
    //! on the host connection, the fd handler and 10 ms timer drive the
    //! editor, and teardown runs hooks → editor → connection.

    use std::sync::Mutex;

    use vst3::Steinberg::Linux::{
        FileDescriptor, IEventHandler, IEventHandlerTrait, IRunLoop, IRunLoopTrait, ITimerHandler,
        ITimerHandlerTrait, TimerInterval,
    };
    use vst3::wl_display;

    use super::*;

    /// The editor's fd as the fake plugin reports it.
    const EDITOR_FD: i32 = 42;

    static LOG: Mutex<Vec<String>> = Mutex::new(Vec::new());
    static SUPPORTS: AtomicBool = AtomicBool::new(false);
    static DISPLAY_TOKEN: u8 = 0;
    static SIZE: Mutex<(u32, u32)> = Mutex::new((0, 0));

    fn log(entry: impl Into<String>) {
        LOG.lock().unwrap().push(entry.into());
    }
    fn take_log() -> Vec<String> {
        std::mem::take(&mut *LOG.lock().unwrap())
    }
    fn display() -> *mut c_void {
        (&raw const DISPLAY_TOKEN).cast_mut().cast()
    }

    /// The fake Wayland editor. `reentrant` resizes the view from inside
    /// `gui_open_wayland`; `sync` logs `gui_wayland_set_sync`.
    struct B {
        reentrant: bool,
        sync: bool,
    }

    fn make(reentrant: bool, sync: bool) -> Box<dyn Vst3Backend> {
        Box::new(B { reentrant, sync })
    }

    static REENTRANT_VIEW: AtomicUsize = AtomicUsize::new(0);

    impl Vst3Backend for B {
        fn gui_has_editor(&self) -> bool {
            true
        }
        fn gui_supports_wayland(&self) -> bool {
            SUPPORTS.load(SeqCst)
        }
        unsafe fn gui_open(&self, _: *mut c_void) -> bool {
            log("native open");
            true
        }
        unsafe fn gui_open_wayland(&self, display: *mut c_void, surface: *mut c_void) -> bool {
            if self.reentrant {
                let ptr = REENTRANT_VIEW.load(SeqCst) as *mut IPlugView;
                if !ptr.is_null() {
                    let mut rect = ViewRect {
                        left: 0,
                        top: 0,
                        right: 512,
                        bottom: 384,
                    };
                    // SAFETY: `REENTRANT_VIEW` is set to `v3`, which the test keeps alive across
                    // this attach. `rect` is a local, and `onSize` is called through the view's own
                    // vtable.
                    unsafe { ((*(*ptr).vtbl).onSize)(ptr, &raw mut rect) };
                }
            } else {
                log(format!("open {display:p} {surface:p}"));
            }
            true
        }
        fn gui_event_fd(&self) -> Option<i32> {
            Some(EDITOR_FD)
        }
        fn gui_close(&self) {
            log("editor close");
        }
        fn gui_on_fd(&self) {
            log("on_fd");
        }
        fn gui_on_timer(&self) {
            log("on_timer");
        }
        fn gui_set_size(&self, w: u32, h: u32) {
            *SIZE.lock().unwrap() = (w, h);
        }
        fn gui_wayland_set_sync(&self, sync: bool) {
            if self.sync {
                log(format!("sync {}", i32::from(sync)));
            }
        }
    }

    struct WaylandHost;

    impl Class for WaylandHost {
        type Interfaces = (IWaylandHost,);
    }

    impl IWaylandHostTrait for WaylandHost {
        unsafe fn openWaylandConnection(&self) -> *mut wl_display {
            log("connection open");
            display().cast()
        }
        unsafe fn closeWaylandConnection(&self, d: *mut wl_display) -> tresult {
            assert_eq!(d.cast(), display());
            log("connection close");
            kResultOk
        }
    }

    /// An `IHostApplication` that is not itself an `IWaylandHost`, so the
    /// view must go through `createInstance`.
    struct App;

    impl Class for App {
        type Interfaces = (IHostApplication,);
    }

    impl IHostApplicationTrait for App {
        unsafe fn getName(&self, _: *mut String128) -> tresult {
            kNotImplemented
        }
        unsafe fn createInstance(
            &self,
            cid: *mut TUID,
            iid: *mut TUID,
            obj: *mut *mut c_void,
        ) -> tresult {
            let want = IWaylandHost_iid;
            // SAFETY: The component calls `createInstance` with valid 16-byte TUIDs.
            if unsafe { *cid != want || *iid != want } {
                return kNoInterface;
            }
            let host = ComWrapper::new(WaylandHost)
                .to_com_ptr::<IWaylandHost>()
                .unwrap();
            // SAFETY: `obj` is the caller's out-slot; the reference from `into_raw` passes to the
            // caller.
            unsafe { *obj = host.into_raw().cast() };
            kResultOk
        }
    }

    /// A plug frame whose run loop names every registration, and keeps the
    /// Wayland ones so the test can fire them.
    #[derive(Default)]
    struct Frame {
        handlers: Mutex<Vec<(usize, String)>>,
        fd_handler: Mutex<Option<ComPtr<IEventHandler>>>,
        timer: Mutex<Option<ComPtr<ITimerHandler>>>,
    }

    impl Frame {
        fn unregister(&self, ptr: usize) {
            let mut handlers = self.handlers.lock().unwrap();
            let at = handlers
                .iter()
                .position(|(p, _)| *p == ptr)
                .expect("registered");
            let (_, name) = handlers.remove(at);
            log(format!("unregister {name}"));
        }
    }

    impl Class for Frame {
        type Interfaces = (IPlugFrame, IRunLoop);
    }

    impl IPlugFrameTrait for Frame {
        unsafe fn resizeView(&self, _: *mut IPlugView, _: *mut ViewRect) -> tresult {
            kResultOk
        }
    }

    impl IRunLoopTrait for Frame {
        unsafe fn registerEventHandler(
            &self,
            handler: *mut IEventHandler,
            fd: FileDescriptor,
        ) -> tresult {
            let name = format!("fd {}", if fd == EDITOR_FD { "editor" } else { "wake" });
            if fd == EDITOR_FD {
                // SAFETY: The plugin passes `handler` as a live `IEventHandler`; `retain` takes the
                // frame's own reference.
                *self.fd_handler.lock().unwrap() = unsafe { super::super::retain(handler) };
                log(format!("register {name}"));
            }
            self.handlers.lock().unwrap().push((handler as usize, name));
            kResultOk
        }
        unsafe fn unregisterEventHandler(&self, handler: *mut IEventHandler) -> tresult {
            self.unregister(handler as usize);
            kResultOk
        }
        unsafe fn registerTimer(&self, handler: *mut ITimerHandler, ms: TimerInterval) -> tresult {
            let name = format!("timer {ms}");
            if ms == 10 {
                // SAFETY: The plugin passes `handler` as a live `ITimerHandler`; `retain` takes the
                // frame's own reference.
                *self.timer.lock().unwrap() = unsafe { super::super::retain(handler) };
                log(format!("register {name}"));
            }
            self.handlers.lock().unwrap().push((handler as usize, name));
            kResultOk
        }
        unsafe fn unregisterTimer(&self, handler: *mut ITimerHandler) -> tresult {
            self.unregister(handler as usize);
            kResultOk
        }
    }

    struct WaylandFrame {
        inner: Frame,
        surface: *mut vst3::wl_surface,
    }
    // SAFETY: `surface` is an opaque token that this test never dereferences; `inner` is `Frame`,
    // whose state sits behind mutexes.
    unsafe impl Send for WaylandFrame {}
    // SAFETY: Same as `Send`: the raw `surface` token is never dereferenced, and `Frame`
    // synchronises its own state.
    unsafe impl Sync for WaylandFrame {}
    impl Class for WaylandFrame {
        type Interfaces = (IPlugFrame, IRunLoop, IWaylandFrame);
    }
    impl IPlugFrameTrait for WaylandFrame {
        unsafe fn resizeView(&self, view: *mut IPlugView, size: *mut ViewRect) -> tresult {
            // SAFETY: Forwards the caller's arguments unchanged under the same contract.
            unsafe { self.inner.resizeView(view, size) }
        }
    }
    impl IRunLoopTrait for WaylandFrame {
        unsafe fn registerEventHandler(
            &self,
            handler: *mut IEventHandler,
            fd: FileDescriptor,
        ) -> tresult {
            // SAFETY: Forwards the caller's arguments unchanged under the same contract.
            unsafe { self.inner.registerEventHandler(handler, fd) }
        }
        unsafe fn unregisterEventHandler(&self, handler: *mut IEventHandler) -> tresult {
            // SAFETY: Forwards the caller's arguments unchanged under the same contract.
            unsafe { self.inner.unregisterEventHandler(handler) }
        }
        unsafe fn registerTimer(&self, handler: *mut ITimerHandler, ms: TimerInterval) -> tresult {
            // SAFETY: Forwards the caller's arguments unchanged under the same contract.
            unsafe { self.inner.registerTimer(handler, ms) }
        }
        unsafe fn unregisterTimer(&self, handler: *mut ITimerHandler) -> tresult {
            // SAFETY: Forwards the caller's arguments unchanged under the same contract.
            unsafe { self.inner.unregisterTimer(handler) }
        }
    }
    impl IWaylandFrameTrait for WaylandFrame {
        unsafe fn getWaylandSurface(&self, d: *mut wl_display) -> *mut vst3::wl_surface {
            assert_eq!(d.cast(), display());
            log("frame getWaylandSurface");
            self.surface
        }
        unsafe fn getParentSurface(
            &self,
            _: *mut ViewRect,
            _: *mut wl_display,
        ) -> *mut vst3::xdg_surface {
            std::ptr::null_mut()
        }
        unsafe fn getParentToplevel(&self, _: *mut wl_display) -> *mut vst3::xdg_toplevel {
            std::ptr::null_mut()
        }
    }

    /// Only the Wayland view's entries: the instance's own edit wake
    /// (`fd wake`, `timer 30`) shares the run loop.
    fn wayland_log() -> Vec<String> {
        take_log()
            .into_iter()
            .filter(|e| !e.ends_with("wake") && !e.ends_with("timer 30"))
            .collect()
    }

    #[test]
    #[allow(clippy::too_many_lines)]
    fn wayland_surface_embedding() {
        let reg = registration_with(descriptor(), || make(false, true), no_bus, Vec::new());
        let com = component(reg);
        let app = ComWrapper::new(App);
        let context = app.as_com_ref::<FUnknown>().unwrap().as_ptr();
        // SAFETY: `com` is a live interface owned by this test; every pointer argument is a local
        // or a test-owned object that outlives the call (or null, which `initialize` must reject or
        // accept).
        assert_eq!(unsafe { com.initialize(context) }, kResultOk);
        let frame = ComWrapper::new(Frame::default());
        let frame_ptr = frame.as_com_ref::<IPlugFrame>().unwrap().as_ptr();
        let mut surface_token = 0u8;
        let surface: *mut c_void = (&raw mut surface_token).cast();
        // SAFETY: `kPlatformTypeWaylandSurfaceID` is a static NUL-terminated string from the SDK
        // bindings.
        let wayland = unsafe { CStr::from_ptr(kPlatformTypeWaylandSurfaceID) };
        let opened = format!("open {:p} {surface:p}", display());
        let teardown = [
            "unregister fd editor",
            "unregister timer 10",
            "editor close",
            "connection close",
        ];

        let new_view = || {
            let view =
                // SAFETY: `com` is a live component owned by this test, and `createView` returns
                // null or an owned view reference, which `from_raw` adopts.
                unsafe { ComPtr::from_raw(com.createView(c"editor".as_ptr())) }.expect("view");
            // SAFETY: `view` is a live interface owned by this test; every pointer argument is a
            // local or a test-owned object that outlives the call (or null, which `setFrame` must
            // reject or accept).
            assert_eq!(unsafe { view.setFrame(frame_ptr) }, kResultOk);
            view
        };
        let view = new_view();
        // SAFETY: `view` is a live view owned by this test. `surface` is a local token that
        // outlives the session, and the kind strings are static C strings.
        unsafe {
            // The editor decides; the native type is unaffected.
            SUPPORTS.store(false, SeqCst);
            assert_eq!(view.isPlatformTypeSupported(wayland.as_ptr()), kResultFalse);
            assert_eq!(view.attached(surface, wayland.as_ptr()), kResultFalse);
            assert_eq!(view.isPlatformTypeSupported(PLATFORM.as_ptr()), kResultOk);
            SUPPORTS.store(true, SeqCst);
            assert_eq!(view.isPlatformTypeSupported(wayland.as_ptr()), kResultOk);
            assert_eq!(
                view.attached(std::ptr::null_mut(), wayland.as_ptr()),
                kResultFalse
            );
            assert_eq!(wayland_log(), Vec::<String>::new());

            assert_eq!(view.attached(surface, wayland.as_ptr()), kResultOk);
            assert_eq!(
                wayland_log(),
                [
                    "connection open",
                    &opened,
                    "register timer 10",
                    "register fd editor"
                ],
            );
            // A second attach keeps the first embedding.
            assert_eq!(view.attached(surface, wayland.as_ptr()), kResultFalse);

            // The host's loop drives the editor through both hooks.
            let fd_handler = frame.fd_handler.lock().unwrap().clone().unwrap();
            fd_handler.onFDIsSet(EDITOR_FD);
            let timer = frame.timer.lock().unwrap().clone().unwrap();
            timer.onTimer();
            assert_eq!(wayland_log(), ["on_fd", "on_timer"]);

            let mut rect = ViewRect {
                left: 0,
                top: 0,
                right: 640,
                bottom: 480,
            };
            take_log();
            assert_eq!(view.onSize(&raw mut rect), kResultOk);
            assert_eq!(*SIZE.lock().unwrap(), (640, 480));
            assert_eq!(wayland_log(), ["sync 1", "on_fd", "sync 0"]);

            // Wayland HiDPI comes from the compositor, not VST3 `setContentScaleFactor`.
            let scale_ext = view
                .cast::<IPlugViewContentScaleSupport>()
                .expect("IPlugViewContentScaleSupport");
            assert_eq!(scale_ext.setContentScaleFactor(2.0), kResultFalse);

            assert_eq!(view.removed(), kResultOk);
            assert_eq!(wayland_log(), teardown);
            assert_eq!(view.removed(), kResultOk);
            assert_eq!(wayland_log(), Vec::<String>::new());
        }
        drop(view);
        take_log();

        // A view released while still attached tears down in the same order.
        let view = new_view();
        assert_eq!(
            // SAFETY: `view` is a live interface owned by this test; every pointer argument is a
            // local or a test-owned object that outlives the call (or null, which `attached` must
            // reject or accept).
            unsafe { view.attached(surface, wayland.as_ptr()) },
            kResultOk
        );
        take_log();
        drop(view);
        assert_eq!(wayland_log(), teardown);
        assert!(frame.handlers.lock().unwrap().is_empty());

        // VST3 3.8 `IWaylandFrame::getWaylandSurface`: attached(nullptr, "WaylandSurfaceID")
        // resolves the parent surface from the plug frame, and two concurrent views on the
        // same host context share one `openWaylandConnection` / `closeWaylandConnection` pair.
        let mut frame_surface_token = 0u8;
        let frame_surface: *mut c_void = (&raw mut frame_surface_token).cast();
        let wframe = ComWrapper::new(WaylandFrame {
            inner: Frame::default(),
            surface: frame_surface.cast(),
        });
        let wframe_ptr = wframe.as_com_ref::<IPlugFrame>().unwrap().as_ptr();
        let opened_from_frame = format!("open {:p} {frame_surface:p}", display());

        let com2 = component(registration_with(
            descriptor(),
            || make(false, false),
            no_bus,
            Vec::new(),
        ));
        // SAFETY: `com2` is a live interface owned by this test; every pointer argument is a local
        // or a test-owned object that outlives the call (or null, which `initialize` must reject or
        // accept).
        assert_eq!(unsafe { com2.initialize(context) }, kResultOk);

        // SAFETY: `com` is a live component owned by this test, and `createView` returns null or an
        // owned view reference, which `from_raw` adopts.
        let v1 = unsafe { ComPtr::from_raw(com.createView(c"editor".as_ptr())) }.expect("v1");
        // SAFETY: `com2` is a live component owned by this test, and `createView` returns null or
        // an owned view reference, which `from_raw` adopts.
        let v2 = unsafe { ComPtr::from_raw(com2.createView(c"editor".as_ptr())) }.expect("v2");
        // SAFETY: `v1` is a live interface owned by this test; every pointer argument is a local or
        // a test-owned object that outlives the call (or null, which `setFrame` must reject or
        // accept).
        assert_eq!(unsafe { v1.setFrame(wframe_ptr) }, kResultOk);
        // SAFETY: `v2` is a live interface owned by this test; every pointer argument is a local or
        // a test-owned object that outlives the call (or null, which `setFrame` must reject or
        // accept).
        assert_eq!(unsafe { v2.setFrame(wframe_ptr) }, kResultOk);
        take_log();

        assert_eq!(
            // SAFETY: `v1` is a live interface owned by this test; every pointer argument is a
            // local or a test-owned object that outlives the call (or null, which `attached` must
            // reject or accept).
            unsafe { v1.attached(std::ptr::null_mut(), wayland.as_ptr()) },
            kResultOk
        );
        assert_eq!(
            wayland_log(),
            [
                "connection open",
                "frame getWaylandSurface",
                &opened_from_frame,
                "register timer 10",
                "register fd editor",
            ]
        );
        // Second view on the same host context reuses the open connection.
        assert_eq!(
            // SAFETY: `v2` is a live interface owned by this test; every pointer argument is a
            // local or a test-owned object that outlives the call (or null, which `attached` must
            // reject or accept).
            unsafe { v2.attached(std::ptr::null_mut(), wayland.as_ptr()) },
            kResultOk
        );
        assert_eq!(
            wayland_log(),
            [
                "frame getWaylandSurface",
                &opened_from_frame,
                "register timer 10",
                "register fd editor",
            ]
        );
        // Closing the first view keeps the shared connection open.
        drop(v1);
        assert_eq!(
            wayland_log(),
            [
                "unregister fd editor",
                "unregister timer 10",
                "editor close"
            ]
        );
        // Closing the last view closes the shared host connection once.
        drop(v2);
        assert_eq!(wayland_log(), teardown);
        assert!(wframe.inner.handlers.lock().unwrap().is_empty());

        // Synchronous `onSize` during `gui_open_wayland` (permitted by VST3 `attached`)
        // must not deadlock on `View::wayland` and still brackets Wayland sync.
        {
            let com3 = component(registration_with(
                descriptor(),
                || make(true, true),
                no_bus,
                Vec::new(),
            ));
            // SAFETY: `com3` is a live interface owned by this test; every pointer argument is a
            // local or a test-owned object that outlives the call (or null, which `initialize` must
            // reject or accept).
            assert_eq!(unsafe { com3.initialize(context) }, kResultOk);
            // SAFETY: `com3` is a live component owned by this test, and `createView` returns null
            // or an owned view reference, which `from_raw` adopts.
            let v3 = unsafe { ComPtr::from_raw(com3.createView(c"editor".as_ptr())) }.expect("v3");
            // SAFETY: `v3` is a live interface owned by this test; every pointer argument is a
            // local or a test-owned object that outlives the call (or null, which `setFrame` must
            // reject or accept).
            assert_eq!(unsafe { v3.setFrame(wframe_ptr) }, kResultOk);
            REENTRANT_VIEW.store(v3.as_ptr() as usize, SeqCst);
            take_log();
            assert_eq!(
                // SAFETY: `v3` is a live interface owned by this test; every pointer argument is a
                // local or a test-owned object that outlives the call (or null, which `attached`
                // must reject or accept).
                unsafe { v3.attached(std::ptr::null_mut(), wayland.as_ptr()) },
                kResultOk
            );
            REENTRANT_VIEW.store(0, SeqCst);
            assert_eq!(*SIZE.lock().unwrap(), (512, 384));
            assert!(wayland_log().contains(&"sync 1".to_string()));
            drop(v3);
            take_log();
        }
    }
}

// ---------------------------------------------------------------------------
// input_merge: notes + parameter queues reach the plugin in offset order
// ---------------------------------------------------------------------------

mod input_merge {
    use super::*;
    use crate::input_events::input_event_typed_limit;
    use crate::instance::Vst3Instance;
    use moose_core::buffer::AudioBuffer;
    use moose_core::config::AudioConfig;
    use moose_core::events::{EventBody, EventList, PushError};
    use moose_core::export::PluginExport;
    use moose_core::info::PluginInfo;
    use moose_core::meters::MeterStore;
    use moose_core::plugin::PluginRuntime;
    use moose_core::process::{ProcessContext, ProcessStatus};
    use moose_core::snapshot::SnapshotSlot;
    use moose_test_fixtures::host_value_fixture::{TestParams, TestPlugin};
    use std::alloc::{GlobalAlloc, Layout, System};
    use std::cell::{Cell, RefCell};
    use std::sync::Arc;

    // -- Allocation counter: counts this thread's heap traffic while armed.

    struct CountingAlloc;
    thread_local! {
        static ARMED: Cell<bool> = const { Cell::new(false) };
        static HEAP_OPS: Cell<u32> = const { Cell::new(0) };
    }
    fn note_heap_op() {
        let _ = ARMED.try_with(|armed| {
            if armed.get() {
                let _ = HEAP_OPS.try_with(|n| n.set(n.get() + 1));
            }
        });
    }
    // SAFETY: forwards every call to `System` unchanged.
    unsafe impl GlobalAlloc for CountingAlloc {
        unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
            note_heap_op();
            // SAFETY: Forwards `GlobalAlloc::alloc`'s caller contract to `System` unchanged.
            unsafe { System.alloc(layout) }
        }
        unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
            note_heap_op();
            // SAFETY: Forwards `GlobalAlloc::dealloc`'s caller contract to `System`, which
            // allocated `ptr`.
            unsafe { System.dealloc(ptr, layout) }
        }
        unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
            note_heap_op();
            // SAFETY: Forwards `GlobalAlloc::realloc`'s caller contract to `System`, which
            // allocated `ptr`.
            unsafe { System.realloc(ptr, layout, new_size) }
        }
    }
    #[global_allocator]
    static ALLOC: CountingAlloc = CountingAlloc;

    /// Heap allocations + frees made on this thread inside `f`.
    fn heap_ops<R>(f: impl FnOnce() -> R) -> (R, u32) {
        HEAP_OPS.with(|n| n.set(0));
        ARMED.with(|a| a.set(true));
        let r = f();
        ARMED.with(|a| a.set(false));
        (r, HEAP_OPS.with(Cell::get))
    }

    // -- A MIDI-in plugin on the real VST3 callbacks.

    struct Probe {
        inner: TestPlugin,
    }
    impl PluginExport for Probe {
        type Params = TestParams;
        fn create() -> Self {
            Self {
                inner: TestPlugin::create(),
            }
        }
        fn params(&self) -> &TestParams {
            self.inner.params()
        }
        fn params_arc(&self) -> Arc<TestParams> {
            self.inner.params_arc()
        }
        fn meter_store(&self) -> Arc<MeterStore> {
            self.inner.meter_store()
        }
        fn snapshot_slot(&self) -> Arc<SnapshotSlot> {
            self.inner.snapshot_slot()
        }
    }
    impl PluginRuntime for Probe {
        type Sample = f32;
        fn info() -> PluginInfo {
            let mut info = TestPlugin::info();
            info.accepts_midi_in = true;
            info.midi_input_ports = 1;
            info
        }
        fn reset(&mut self, _: &AudioConfig) {}
        fn process(
            &mut self,
            _: &mut AudioBuffer,
            events: &EventList,
            _: &mut ProcessContext,
        ) -> ProcessStatus {
            DELIVERED.with(|seen| {
                let mut seen = seen.borrow_mut();
                seen.clear();
                seen.extend(events.iter().map(|event| event.sample_offset));
            });
            ProcessStatus::Normal
        }
    }

    /// What the plugin's event list held when `process` began, before the
    /// adapter's `ensure_sorted_by_offset`.
    #[derive(Debug, PartialEq)]
    enum Seen {
        Note(u32, u8),
        Param(u32, u32),
    }
    struct Snapshot {
        sorted: bool,
        overflow: Option<PushError>,
        capacity: usize,
        events: Vec<Seen>,
        exact_offsets: Vec<u32>,
    }
    thread_local! {
        static LAST_READ: Cell<i32> = const { Cell::new(-1) };
        static DELIVERED: RefCell<Vec<u32>> = RefCell::new(Vec::with_capacity(1024));
        static SNAPSHOT: RefCell<Snapshot> = RefCell::new(Snapshot {
            sorted: false,
            overflow: None,
            capacity: 0,
            events: Vec::with_capacity(1024),
            exact_offsets: Vec::with_capacity(1024),
        });
    }

    /// The real `Vst3Instance` input path, with a `process` that records
    /// the ingested list without allocating (the snapshot vector is
    /// preallocated), so the heap counter sees only the adapter's work.
    struct SnapshotBackend(Vst3Instance<Probe>);

    impl Vst3Backend for SnapshotBackend {
        fn prepare(&self, rate: f64, frames: u32, mode: i32) -> bool {
            self.0.prepare(rate, frames, mode)
        }
        fn audio_block(&self, frames: u32, block: &mut dyn FnMut(&mut dyn Vst3Block)) -> bool {
            self.0
                .audio_block_impl(frames, |inner| block(&mut SnapshotBlock(inner)))
                .is_some()
        }
        fn param_get_value(&self, id: u32) -> f64 {
            self.0.param_get_value(id)
        }
        fn param_set_value(&self, id: u32, value: f64) {
            self.0.param_set_value(id, value);
        }
        fn param_denormalize(&self, id: u32, normalized: f64) -> f64 {
            self.0.param_denormalize(id, normalized)
        }
    }

    /// The instance's block, recording the ingested list before rendering.
    struct SnapshotBlock<'b, 'a>(&'b mut crate::process::InstanceBlock<'a, Probe>);

    impl Vst3Block for SnapshotBlock<'_, '_> {
        fn push_input_event(&mut self, event: &Vst3NativeEvent, data: Option<&[u8]>) -> u32 {
            self.0.push_input_event(event, data)
        }
        fn push_param_change(
            &mut self,
            id: u32,
            offset: i32,
            plain: f64,
            from_offset: i32,
            from_plain: f64,
        ) -> bool {
            self.0
                .push_param_change(id, offset, plain, from_offset, from_plain)
        }
        unsafe fn process_f32(&mut self, args: &mut ProcessArgs<'_>) -> bool {
            let list = &self.0.audio.event_list;
            SNAPSHOT.with(|s| {
                let mut s = s.borrow_mut();
                s.sorted = list.is_sorted_by_offset();
                s.overflow = list.overflow();
                s.capacity = list.capacity();
                s.exact_offsets.clear();
                s.exact_offsets.extend(
                    list.exact_iter()
                        .map(moose_core::ExactEventRef::sample_offset),
                );
                s.events.clear();
                for event in list.iter() {
                    s.events.push(match event.body {
                        EventBody::NoteOn { note, .. } => Seen::Note(event.sample_offset, note),
                        EventBody::ParamChange { id, .. } => Seen::Param(event.sample_offset, id),
                        ref other => panic!("unexpected event {other:?}"),
                    });
                }
            });
            // SAFETY: Forwards `process_f32`'s caller contract unchanged.
            unsafe { self.0.process_f32(args) }
        }
    }

    fn make() -> Box<dyn Vst3Backend> {
        Box::new(SnapshotBackend(
            Vst3Instance::<Probe>::create(crate::lifecycle::vst3_test_host()).expect("create"),
        ))
    }

    fn plugin_registration() -> &'static Registration {
        let desc = PluginDescriptor {
            midi_input_ports: 1,
            ..descriptor()
        };
        registration_with(desc, make, no_bus, Vec::new())
    }

    // -- Fake host objects.

    struct Events(Vec<Event>);
    impl Class for Events {
        type Interfaces = (IEventList,);
    }
    impl IEventListTrait for Events {
        unsafe fn getEventCount(&self) -> i32 {
            self.0.len() as i32
        }
        unsafe fn getEvent(&self, index: i32, out: *mut Event) -> tresult {
            LAST_READ.with(|last| last.set(index));
            match self.0.get(index as usize) {
                Some(event) => {
                    // SAFETY: The component passes `getEvent` a writable `Event` slot; `write`
                    // never reads it.
                    unsafe { out.write(*event) };
                    kResultOk
                }
                None => kResultFalse,
            }
        }
        unsafe fn addEvent(&self, _: *mut Event) -> tresult {
            kResultFalse
        }
    }

    fn note_on(offset: i32, pitch: i16) -> Event {
        // SAFETY: a plain C struct/union; every field is set below.
        let mut event: Event = unsafe { std::mem::zeroed() };
        event.sampleOffset = offset;
        event.r#type = Event_::EventTypes_::kNoteOnEvent as u16;
        event.__field0.noteOn = NoteOnEvent {
            channel: 0,
            pitch,
            tuning: 0.0,
            velocity: 1.0,
            length: 0,
            noteId: -1,
        };
        event
    }

    struct Queue {
        id: u32,
        points: Vec<(i32, f64)>,
    }
    impl Class for Queue {
        type Interfaces = (IParamValueQueue,);
    }
    impl IParamValueQueueTrait for Queue {
        unsafe fn getParameterId(&self) -> ParamID {
            self.id
        }
        unsafe fn getPointCount(&self) -> i32 {
            self.points.len() as i32
        }
        unsafe fn getPoint(&self, index: i32, offset: *mut i32, value: *mut f64) -> tresult {
            let Some(&(o, v)) = self.points.get(index as usize) else {
                return kResultFalse;
            };
            // SAFETY: The component passes `getPoint` writable `offset`/`value` slots.
            unsafe {
                offset.write(o);
                value.write(v);
            }
            kResultOk
        }
        unsafe fn addPoint(&self, _: i32, _: f64, _: *mut i32) -> tresult {
            kResultFalse
        }
    }

    struct Changes(Vec<ComWrapper<Queue>>);
    impl Class for Changes {
        type Interfaces = (IParameterChanges,);
    }
    impl IParameterChangesTrait for Changes {
        unsafe fn getParameterCount(&self) -> i32 {
            self.0.len() as i32
        }
        unsafe fn getParameterData(&self, index: i32) -> *mut IParamValueQueue {
            self.0
                .get(index as usize)
                .and_then(ComWrapper::as_com_ref::<IParamValueQueue>)
                .map_or(std::ptr::null_mut(), |q| q.as_ptr())
        }
        unsafe fn addParameterData(&self, _: *const ParamID, _: *mut i32) -> *mut IParamValueQueue {
            std::ptr::null_mut()
        }
    }

    fn changes(queues: &[(u32, &[(i32, f64)])]) -> ComWrapper<Changes> {
        ComWrapper::new(Changes(
            queues
                .iter()
                .map(|&(id, points)| {
                    ComWrapper::new(Queue {
                        id,
                        points: points.to_vec(),
                    })
                })
                .collect(),
        ))
    }

    /// Run one block through the COM `process`; returns the snapshot and
    /// the heap operations the adapter performed.
    fn run_block(
        events: Vec<Event>,
        queues: &[(u32, &[(i32, f64)])],
        frames: i32,
    ) -> (Snapshot, u32) {
        let com = component(plugin_registration());
        // SAFETY: `com` is a live interface owned by this test, and `setActive` takes no pointers
        // here.
        assert_eq!(unsafe { com.setActive(1) }, kResultOk);
        let events = ComWrapper::new(Events(events));
        let changes = changes(queues);
        // SAFETY: `ProcessData` is a plain-old-data SDK struct (integers, arrays and raw pointers),
        // so all-zero is a valid value.
        let mut data: ProcessData = unsafe { std::mem::zeroed() };
        data.numSamples = frames;
        data.inputEvents = events.as_com_ref::<IEventList>().unwrap().as_ptr();
        data.inputParameterChanges = changes.as_com_ref::<IParameterChanges>().unwrap().as_ptr();
        // Warm-up block: any lazy first-use initialisation happens here.
        // SAFETY: `com` is a live interface owned by this test; every pointer argument is a local
        // or a test-owned object that outlives the call (or null, which `process` must reject or
        // accept).
        assert_eq!(unsafe { com.process(&raw mut data) }, kResultOk);
        // SAFETY: `com` is a live interface owned by this test; every pointer argument is a local
        // or a test-owned object that outlives the call (or null, which `process` must reject or
        // accept).
        let (result, ops) = heap_ops(|| unsafe { com.process(&raw mut data) });
        assert_eq!(result, kResultOk);
        let snapshot = SNAPSHOT.with(|s| {
            let mut s = s.borrow_mut();
            Snapshot {
                sorted: s.sorted,
                overflow: s.overflow,
                capacity: s.capacity,
                events: std::mem::take(&mut s.events),
                exact_offsets: s.exact_offsets.clone(),
            }
        });
        SNAPSHOT.with(|s| s.borrow_mut().events.reserve(1024));
        (snapshot, ops)
    }

    #[test]
    fn notes_and_queues_interleave_on_the_sorted_fast_path() {
        let notes = vec![
            note_on(0, 60),
            note_on(10, 61),
            note_on(20, 62),
            note_on(40, 63),
            note_on(40, 64),
            note_on(63, 65),
        ];
        let gain: &[(i32, f64)] = &[(5, 0.1), (20, 0.5), (40, 0.9)];
        let slot: &[(i32, f64)] = &[(0, 0.2), (20, 0.3), (63, 0.4)];
        let (seen, heap) = run_block(notes, &[(0, gain), (1, slot)], 64);

        assert!(
            seen.sorted,
            "a merged block must not need EventList's sort pass"
        );
        // Ties: notes first, then queues in host order.
        assert_eq!(
            seen.events,
            vec![
                Seen::Note(0, 60),
                Seen::Param(0, 1),
                Seen::Param(5, 0),
                Seen::Note(10, 61),
                Seen::Note(20, 62),
                Seen::Param(20, 0),
                Seen::Param(20, 1),
                Seen::Note(40, 63),
                Seen::Note(40, 64),
                Seen::Param(40, 0),
                Seen::Note(63, 65),
                Seen::Param(63, 1),
            ]
        );
        assert_eq!(heap, 0, "ingestion must not touch the heap");
    }

    #[test]
    fn note_burst_cannot_starve_automation() {
        // One note per sample, far more than the event list holds.
        let notes: Vec<Event> = (0..400).map(|i| note_on(i, (i % 128) as i16)).collect();
        let gain: &[(i32, f64)] = &[(100, 0.1), (300, 0.5), (450, 0.9)];
        let slot: &[(i32, f64)] = &[(0, 0.2), (250, 0.3), (511, 0.4)];
        let (seen, heap) = run_block(notes, &[(0, gain), (1, slot)], 512);

        let params: Vec<&Seen> = seen
            .events
            .iter()
            .filter(|e| matches!(e, Seen::Param(..)))
            .collect();
        assert_eq!(
            params,
            [
                &Seen::Param(0, 1),
                &Seen::Param(100, 0),
                &Seen::Param(250, 1),
                &Seen::Param(300, 0),
                &Seen::Param(450, 0),
                &Seen::Param(511, 1),
            ],
            "every automation point survives the note burst"
        );
        // Notes stop once the typed lane reaches the input-event limit; the
        // two points before that cutoff (offsets 0 and 100) count toward it.
        let notes = seen.events.len() - params.len();
        assert_eq!(notes + 2, input_event_typed_limit(seen.capacity));
        assert_eq!(
            seen.overflow,
            Some(PushError::EventFull),
            "dropped notes are reported, not silent"
        );
        assert!(seen.sorted);
        assert_eq!(heap, 0, "ingestion must not touch the heap");
    }

    #[test]
    fn reserve_refusal_keeps_later_exact_only_note_offs() {
        let mut notes: Vec<Event> = (0..400).map(|i| note_on(i, 60)).collect();
        notes[0].__field0.noteOn.noteId = 7;
        let mut off = note_on(450, 60);
        off.r#type = Event_::EventTypes_::kNoteOffEvent as u16;
        off.__field0.noteOff = NoteOffEvent {
            channel: 0,
            pitch: 60,
            tuning: 0.0,
            velocity: 1.0,
            noteId: 7,
        };
        notes.push(off);
        let (seen, heap) = run_block(notes, &[], 512);
        assert_eq!(seen.overflow, Some(PushError::EventFull));
        assert_eq!(seen.events.len(), input_event_typed_limit(seen.capacity));
        assert_eq!(seen.exact_offsets.len(), seen.events.len() + 2);
        assert_eq!(seen.exact_offsets.first(), Some(&0));
        assert_eq!(seen.exact_offsets.last(), Some(&450));
        assert!(
            !seen.exact_offsets.contains(&399),
            "refused pairs stay atomic"
        );
        assert_eq!(heap, 0);
    }

    #[test]
    fn exact_exhaustion_stops_the_host_note_prefix() {
        let notes: Vec<Event> = (0..500)
            .map(|i| {
                let mut note = note_on(i, 60);
                note.__field0.noteOn.noteId = i;
                note
            })
            .collect();
        let (seen, heap) = run_block(notes, &[], 512);
        assert_eq!(seen.events, []);
        assert_eq!(seen.exact_offsets.len(), seen.capacity);
        assert_eq!(seen.overflow, Some(PushError::ExactEventFull));
        LAST_READ.with(|last| assert_eq!(last.get() as usize, seen.capacity));
        assert_eq!(heap, 0);
    }

    #[test]
    fn heap_counter_sees_allocations() {
        let (_, ops) = heap_ops(|| std::hint::black_box(Vec::<u8>::with_capacity(64)));
        assert!(
            ops >= 1,
            "the zero-allocation assertions above must be live"
        );
    }

    #[test]
    fn unsorted_host_notes_still_reach_the_plugin_in_order() {
        // A host that breaks the sorted-`IEventList` rule: the merge keeps
        // host order and the adapter's sort pass repairs it.
        let notes = vec![note_on(30, 60), note_on(10, 61)];
        let gain: &[(i32, f64)] = &[(20, 0.5)];
        let (seen, _) = run_block(notes, &[(0, gain)], 64);
        assert!(!seen.sorted);
        assert_eq!(seen.events.len(), 3);
        DELIVERED.with(|events| assert_eq!(*events.borrow(), [10, 20, 30]));
    }
}

/// Regression for the VST3 COM teardown wake hazard: a background thread
/// inside `HostQueue`'s wake must never pin `Arc<Host>`, drop the last `Host`,
/// and re-enter `Host::drop` -> `HostQueue::close()` (which would deadlock
/// waiting for itself).
#[test]
fn host_queue_wake_during_com_teardown_never_deadlocks_or_destroys_off_thread() {
    use moose_core::host_queue::{HostQueue, HostSignal};
    use std::sync::atomic::Ordering;
    use std::sync::{Arc, Barrier, Mutex, OnceLock, Weak};

    use super::HostWakes;

    struct QueueBackend {
        queue: Arc<HostQueue>,
        target: Arc<OnceLock<Weak<HostWakes>>>,
    }

    static ACTIVE_QUEUE: Mutex<Option<Arc<HostQueue>>> = Mutex::new(None);
    static WAKE_ENTERED: Mutex<Option<Arc<Barrier>>> = Mutex::new(None);
    static DESTROY_THREAD: Mutex<Option<std::thread::ThreadId>> = Mutex::new(None);
    static WAKE_COUNT: AtomicUsize = AtomicUsize::new(0);

    fn make() -> Box<dyn Vst3Backend> {
        let target = Arc::new(OnceLock::<Weak<HostWakes>>::new());
        let target_wake = Arc::clone(&target);
        let queue = Arc::new(HostQueue::new(move || {
            if let Some(wakes) = target_wake.get().and_then(Weak::upgrade) {
                let first = WAKE_COUNT.fetch_add(1, Ordering::AcqRel) == 0;
                if first && let Some(barrier) = WAKE_ENTERED.lock().unwrap().clone() {
                    barrier.wait();
                    // Hold the wake open briefly while the main thread drops `Host`.
                    std::thread::sleep(std::time::Duration::from_millis(20));
                }
                wakes.wake_ui();
            }
        }));
        *ACTIVE_QUEUE.lock().unwrap() = Some(Arc::clone(&queue));
        Box::new(QueueBackend { queue, target })
    }

    impl Vst3Backend for QueueBackend {
        fn bind_host(&self, _: Weak<Host>, wakes: Weak<HostWakes>) {
            let _ = self.target.set(wakes);
        }
        fn close_host_queue(&self) {
            self.queue.close();
        }
    }

    impl Drop for QueueBackend {
        fn drop(&mut self) {
            *DESTROY_THREAD.lock().unwrap() = Some(std::thread::current().id());
            self.queue.close();
        }
    }

    let barrier = Arc::new(Barrier::new(2));
    *WAKE_ENTERED.lock().unwrap() = Some(Arc::clone(&barrier));
    *DESTROY_THREAD.lock().unwrap() = None;
    WAKE_COUNT.store(0, Ordering::Release);

    let reg = registration_with(descriptor(), make, no_bus, Vec::new());
    let host = Host::new(reg, None, None).expect("host");
    let queue = ACTIVE_QUEUE
        .lock()
        .unwrap()
        .take()
        .expect("queue registered");

    let worker_queue = Arc::clone(&queue);
    let worker = std::thread::spawn(move || {
        worker_queue.signal(HostSignal::MARK_DIRTY);
        // After teardown completes, further signals on a retained queue must
        // stay harmless no-ops.
        for _ in 0..32 {
            worker_queue.signal(HostSignal::RESTART);
        }
    });

    // Wait until the worker is actively inside the `HostQueue` wake closure,
    // then drop the sole COM `Host` reference on the main thread.
    barrier.wait();
    let main_id = std::thread::current().id();
    drop(host);
    worker.join().expect("worker joined without deadlocking");

    assert!(WAKE_COUNT.load(Ordering::Acquire) >= 1);
    assert!(queue.is_closed());
    assert_eq!(
        *DESTROY_THREAD.lock().unwrap(),
        Some(main_id),
        "the backend must drop on the dropping thread, never inside the worker wake"
    );
}

/// Regression: a `MARK_DIRTY` drained during `Host::new` (before
/// `setComponentHandler` installs a handler) must remain pending and deliver
/// `IComponentHandler2::setDirty(1)` once a handler is attached (and only once).
#[test]
fn construction_time_mark_dirty_delivers_on_set_component_handler() {
    use std::sync::Arc;
    use std::sync::atomic::Ordering;
    use vst3::Steinberg::Vst::{
        IComponentHandler, IComponentHandler2, IComponentHandler2Trait, IComponentHandlerTrait,
        IEditControllerTrait, ParamID, ParamValue,
    };

    struct DirtyHandler {
        dirty_calls: Arc<AtomicUsize>,
    }
    impl Class for DirtyHandler {
        type Interfaces = (IComponentHandler, IComponentHandler2);
    }
    impl IComponentHandlerTrait for DirtyHandler {
        unsafe fn beginEdit(&self, _: ParamID) -> tresult {
            kResultOk
        }
        unsafe fn performEdit(&self, _: ParamID, _: ParamValue) -> tresult {
            kResultOk
        }
        unsafe fn endEdit(&self, _: ParamID) -> tresult {
            kResultOk
        }
        unsafe fn restartComponent(&self, _: int32) -> tresult {
            kResultOk
        }
    }
    impl IComponentHandler2Trait for DirtyHandler {
        unsafe fn setDirty(&self, state: vst3::Steinberg::TBool) -> tresult {
            if state != 0 {
                self.dirty_calls.fetch_add(1, Ordering::AcqRel);
            }
            kResultOk
        }
        unsafe fn requestOpenEditor(&self, _: vst3::Steinberg::FIDString) -> tresult {
            kResultOk
        }
        unsafe fn startGroupEdit(&self) -> tresult {
            kResultOk
        }
        unsafe fn finishGroupEdit(&self) -> tresult {
            kResultOk
        }
    }

    static EMITTED: AtomicBool = AtomicBool::new(false);

    #[derive(Default)]
    struct DrainMarkingDirty {
        host: std::sync::OnceLock<std::sync::Weak<Host>>,
    }

    impl Vst3Backend for DrainMarkingDirty {
        fn bind_host(&self, host: std::sync::Weak<Host>, _: std::sync::Weak<super::HostWakes>) {
            let _ = self.host.set(host);
        }
        fn drain_host_queue(&self) {
            if !EMITTED.swap(true, Ordering::AcqRel) {
                crate::com::mark_dirty(self.host.get().unwrap());
            }
        }
    }

    EMITTED.store(false, Ordering::Release);
    let reg = registration::<DrainMarkingDirty>(descriptor(), Vec::new());
    let com = component(reg);
    let c: &Component = &com;

    // `Host::new` already drained `MARK_DIRTY` with no handler installed.
    assert!(EMITTED.load(Ordering::Acquire));

    let dirty_calls = Arc::new(AtomicUsize::new(0));
    let h = ComWrapper::new(DirtyHandler {
        dirty_calls: Arc::clone(&dirty_calls),
    })
    .to_com_ptr::<IComponentHandler>()
    .unwrap();
    // SAFETY: `c` is a live interface owned by this test; every pointer argument is a local or a
    // test-owned object that outlives the call (or null, which `setComponentHandler` must reject or
    // accept).
    assert_eq!(unsafe { c.setComponentHandler(h.as_ptr()) }, kResultOk);
    assert_eq!(
        dirty_calls.load(Ordering::Acquire),
        1,
        "construction-time MARK_DIRTY must reach setDirty(1) on setComponentHandler"
    );

    // Re-attaching a handler must not replay an already-delivered dirty bit.
    // SAFETY: `c` is a live interface owned by this test; every pointer argument is a local or a
    // test-owned object that outlives the call (or null, which `setComponentHandler` must reject or
    // accept).
    assert_eq!(unsafe { c.setComponentHandler(h.as_ptr()) }, kResultOk);
    assert_eq!(dirty_calls.load(Ordering::Acquire), 1);
}

#[test]
fn parameter_finder_and_audio_presentation_latency_interfaces() {
    use std::sync::Mutex;

    static LATENCY_CALLS: Mutex<Vec<(i32, u32, u32)>> = Mutex::new(Vec::new());

    #[derive(Default)]
    struct B;

    impl Vst3Backend for B {
        fn gui_has_editor(&self) -> bool {
            true
        }
        fn gui_param_at(&self, x: i32, y: i32) -> Option<u32> {
            (x == 120 && y == 80).then_some(42)
        }
        fn set_audio_presentation_latency(&self, is_input: bool, bus_index: u32, latency: u32) {
            LATENCY_CALLS
                .lock()
                .unwrap()
                .push((i32::from(is_input), bus_index, latency));
        }
    }

    LATENCY_CALLS.lock().unwrap().clear();
    let desc = PluginDescriptor {
        input_bus_kinds: vec![0, 0],
        output_bus_kinds: vec![0],
        ..descriptor()
    };
    let reg = registration::<B>(desc, Vec::new());
    let host = Host::new(reg, None, None).expect("host");

    // IAudioPresentationLatency on Component
    let comp = ComWrapper::new(Component { host: host.clone() });
    let pres = comp
        .to_com_ptr::<IAudioPresentationLatency>()
        .expect("Component exposes IAudioPresentationLatency");
    assert_eq!(
        // SAFETY: `pres` is a live interface owned by this test, and
        // `setAudioPresentationLatencySamples` takes no pointers here.
        unsafe { pres.setAudioPresentationLatencySamples(BusDirections_::kOutput as i32, 0, 512) },
        kResultOk
    );
    assert_eq!(
        // SAFETY: `pres` is a live interface owned by this test, and
        // `setAudioPresentationLatencySamples` takes no pointers here.
        unsafe { pres.setAudioPresentationLatencySamples(BusDirections_::kInput as i32, 1, 64) },
        kResultOk
    );
    assert_eq!(
        // SAFETY: `pres` is a live interface owned by this test, and
        // `setAudioPresentationLatencySamples` takes no pointers here.
        unsafe { pres.setAudioPresentationLatencySamples(BusDirections_::kOutput as i32, 1, 128) },
        kInvalidArgument
    );
    assert_eq!(
        // SAFETY: `pres` is a live interface owned by this test, and
        // `setAudioPresentationLatencySamples` takes no pointers here.
        unsafe { pres.setAudioPresentationLatencySamples(BusDirections_::kInput as i32, 2, 128) },
        kInvalidArgument
    );
    assert_eq!(
        // SAFETY: `pres` is a live interface owned by this test, and
        // `setAudioPresentationLatencySamples` takes no pointers here.
        unsafe { pres.setAudioPresentationLatencySamples(99, 0, 128) },
        kInvalidArgument
    );
    assert_eq!(
        // SAFETY: `pres` is a live interface owned by this test, and
        // `setAudioPresentationLatencySamples` takes no pointers here.
        unsafe { pres.setAudioPresentationLatencySamples(BusDirections_::kOutput as i32, -1, 128) },
        kInvalidArgument
    );
    assert_eq!(*LATENCY_CALLS.lock().unwrap(), [(0, 0, 512), (1, 1, 64)]);

    // IParameterFinder on View
    let raw_view = super::view::View::create(&host);
    assert!(!raw_view.is_null());
    // SAFETY: `View::create` returned a non-null owned reference (asserted above), which `from_raw`
    // adopts.
    let view = unsafe { ComPtr::from_raw(raw_view) }.expect("view");
    let finder = view
        .cast::<IParameterFinder>()
        .expect("View exposes IParameterFinder");
    let mut found: ParamID = 0;
    assert_eq!(
        // SAFETY: `finder` is a live interface owned by this test; every pointer argument is a
        // local or a test-owned object that outlives the call (or null, which `findParameter` must
        // reject or accept).
        unsafe { finder.findParameter(120, 80, &raw mut found) },
        kResultOk
    );
    assert_eq!(found, 42);
    assert_eq!(
        // SAFETY: `finder` is a live interface owned by this test; every pointer argument is a
        // local or a test-owned object that outlives the call (or null, which `findParameter` must
        // reject or accept).
        unsafe { finder.findParameter(10, 10, &raw mut found) },
        kResultFalse
    );
    assert_eq!(
        // SAFETY: `finder` is a live interface owned by this test; every pointer argument is a
        // local or a test-owned object that outlives the call (or null, which `findParameter` must
        // reject or accept).
        unsafe { finder.findParameter(120, 80, std::ptr::null_mut()) },
        kInvalidArgument
    );
}

#[test]
fn get_parameter_info_prefers_live_step_count_when_present() {
    use std::sync::atomic::{AtomicI32, Ordering};

    static LIVE_STEPS: AtomicI32 = AtomicI32::new(-1);

    #[derive(Default)]
    struct LiveStep;

    impl Vst3Backend for LiveStep {
        fn param_step_count(&self, id: u32) -> Option<(i32, Option<f64>)> {
            let steps = LIVE_STEPS.load(Ordering::Acquire);
            (id == 7 && steps > 0).then(|| (steps, Some(1.0 / f64::from(steps))))
        }
    }

    LIVE_STEPS.store(-1, Ordering::Release);
    let params = vec![
        ParamDescriptor {
            id: 7,
            name: "Bank".into(),
            short_name: "Bank".into(),
            default_normalized: 0.5,
            step_count: 2,
            ..ParamDescriptor::default()
        },
        ParamDescriptor {
            id: 8,
            name: "Gain".into(),
            short_name: "Gain".into(),
            default_normalized: 0.5,
            ..ParamDescriptor::default()
        },
    ];
    let reg = registration::<LiveStep>(descriptor(), params);
    let host = Host::new(reg, None, None).expect("host");
    let comp = ComWrapper::new(Component { host });
    let ctrl = comp.to_com_ptr::<IEditController>().expect("controller");

    // SAFETY: `ParameterInfo` is a plain-old-data SDK struct (integers, arrays and raw pointers),
    // so all-zero is a valid value.
    let mut info: ParameterInfo = unsafe { std::mem::zeroed() };
    assert_eq!(
        // SAFETY: `ctrl` is a live interface owned by this test; every pointer argument is a local
        // or a test-owned object that outlives the call (or null, which `getParameterInfo` must
        // reject or accept).
        unsafe { ctrl.getParameterInfo(0, &raw mut info) },
        kResultOk
    );
    assert_eq!(info.stepCount, 2, "-1 falls back to static step_count");
    assert!((info.defaultNormalizedValue - 0.5).abs() < 1e-12);

    LIVE_STEPS.store(4, Ordering::Release);
    assert_eq!(
        // SAFETY: `ctrl` is a live interface owned by this test; every pointer argument is a local
        // or a test-owned object that outlives the call (or null, which `getParameterInfo` must
        // reject or accept).
        unsafe { ctrl.getParameterInfo(0, &raw mut info) },
        kResultOk
    );
    assert_eq!(info.stepCount, 4, "live step_count overrides static count");
    assert!(
        (info.defaultNormalizedValue - 0.25).abs() < 1e-12,
        "live defaultNormalizedValue updates alongside live step_count"
    );

    assert_eq!(
        // SAFETY: `ctrl` is a live interface owned by this test; every pointer argument is a local
        // or a test-owned object that outlives the call (or null, which `getParameterInfo` must
        // reject or accept).
        unsafe { ctrl.getParameterInfo(1, &raw mut info) },
        kResultOk
    );
    assert_eq!(info.stepCount, 0, "unrelated param keeps static step_count");
    assert!((info.defaultNormalizedValue - 0.5).abs() < 1e-12);
}

struct MemStream {
    data: std::sync::Mutex<Vec<u8>>,
    pos: std::sync::Mutex<usize>,
}

impl MemStream {
    fn new(bytes: Vec<u8>) -> Self {
        Self {
            data: std::sync::Mutex::new(bytes),
            pos: std::sync::Mutex::new(0),
        }
    }

    fn bytes(&self) -> Vec<u8> {
        self.data.lock().unwrap().clone()
    }
}

impl Class for MemStream {
    type Interfaces = (IBStream,);
}

impl IBStreamTrait for MemStream {
    unsafe fn read(&self, buffer: *mut c_void, num_bytes: int32, num_read: *mut int32) -> tresult {
        if buffer.is_null() || num_bytes < 0 {
            return kInvalidArgument;
        }
        let data = self.data.lock().unwrap();
        let mut pos = self.pos.lock().unwrap();
        let avail = data.len().saturating_sub(*pos);
        let n = (num_bytes as usize).min(avail);
        if n > 0 {
            // SAFETY: `buffer` is non-null and holds at least `num_bytes >= n` bytes. The source
            // has `n` bytes left after `pos`, and a host buffer cannot overlap our `Vec`.
            unsafe {
                std::ptr::copy_nonoverlapping(data[*pos..].as_ptr(), buffer.cast::<u8>(), n);
            }
            *pos += n;
        }
        if !num_read.is_null() {
            // SAFETY: `num_read` is non-null (checked above) and writable per the `IBStream`
            // contract.
            unsafe { *num_read = n as int32 };
        }
        kResultOk
    }

    unsafe fn write(
        &self,
        buffer: *mut c_void,
        num_bytes: int32,
        num_written: *mut int32,
    ) -> tresult {
        if buffer.is_null() || num_bytes < 0 {
            return kInvalidArgument;
        }
        let n = num_bytes as usize;
        // SAFETY: `buffer` is non-null and holds `num_bytes` readable bytes per the `IBStream`
        // contract.
        let slice = unsafe { std::slice::from_raw_parts(buffer.cast::<u8>(), n) };
        self.data.lock().unwrap().extend_from_slice(slice);
        if !num_written.is_null() {
            // SAFETY: `num_written` is non-null (checked above) and writable per the `IBStream`
            // contract.
            unsafe { *num_written = n as int32 };
        }
        kResultOk
    }

    unsafe fn seek(&self, _pos: int64, _mode: int32, _result: *mut int64) -> tresult {
        kNotImplemented
    }

    unsafe fn tell(&self, result: *mut int64) -> tresult {
        if !result.is_null() {
            // SAFETY: `result` is non-null (checked above) and writable per the `IBStream`
            // contract.
            unsafe { *result = *self.pos.lock().unwrap() as int64 };
        }
        kResultOk
    }
}

#[test]
#[allow(clippy::too_many_lines)]
fn physical_ui_keyswitch_program_list_and_compatibility_interfaces_round_trip() {
    static LOADED_PROGRAM: std::sync::Mutex<Vec<u8>> = std::sync::Mutex::new(Vec::new());
    static BANK: std::sync::Mutex<Vec<moose_core::main_thread::ProgramPreset>> =
        std::sync::Mutex::new(Vec::new());

    fn test_programs() -> Vec<moose_core::main_thread::ProgramPreset> {
        BANK.lock().unwrap().clone()
    }

    #[derive(Default)]
    struct Full;

    impl Vst3Backend for Full {
        fn keyswitches(&self, bus: u32, channel: u8) -> Vec<moose_core::main_thread::Keyswitch> {
            if bus == 0 && channel == 0 {
                vec![
                    moose_core::main_thread::Keyswitch {
                        kind: moose_core::main_thread::KeyswitchKind::NoteOn,
                        title: "Legato".into(),
                        short_title: "Leg".into(),
                        min_key: 24,
                        max_key: 24,
                        remapped_key: -1,
                        unit_id: 0,
                    },
                    moose_core::main_thread::Keyswitch {
                        kind: moose_core::main_thread::KeyswitchKind::KeyRange,
                        title: "Staccato".into(),
                        short_title: "Stac".into(),
                        min_key: 25,
                        max_key: 27,
                        remapped_key: 36,
                        unit_id: 0,
                    },
                ]
            } else {
                Vec::new()
            }
        }
        fn program_list(&self) -> Vec<moose_core::main_thread::ProgramPreset> {
            test_programs()
        }
        fn set_program_data(&self, index: usize, data: &[u8]) -> bool {
            let mut bank = BANK.lock().unwrap();
            let Some(slot) = bank.get_mut(index) else {
                return false;
            };
            slot.state = data.to_vec();
            true
        }
        fn state_load_stream(&self, read: &mut dyn FnMut(&mut [u8]) -> i64) -> bool {
            let mut out = Vec::new();
            let mut buf = [0u8; 64];
            loop {
                let n = read(&mut buf);
                if n <= 0 {
                    break;
                }
                out.extend_from_slice(&buf[..n as usize]);
            }
            if out == b"MOOSE_STATE_A" {
                return false;
            }
            *LOADED_PROGRAM.lock().unwrap() = out;
            true
        }
    }

    /// An immutable bank: default `set_program_data`.
    #[derive(Default)]
    struct ReadOnly;

    impl Vst3Backend for ReadOnly {
        fn program_list(&self) -> Vec<moose_core::main_thread::ProgramPreset> {
            test_programs()
        }
    }

    *BANK.lock().unwrap() = vec![
        moose_core::main_thread::ProgramPreset {
            name: "Init Pad".into(),
            category: "Pads".into(),
            state: b"MOOSE_STATE_A".to_vec(),
        },
        moose_core::main_thread::ProgramPreset {
            name: "Bright Lead".into(),
            category: "Leads".into(),
            state: b"MOOSE_STATE_B".to_vec(),
        },
    ];
    LOADED_PROGRAM.lock().unwrap().clear();

    let compat_json = "{\"New\":[{\"ClassID\":\"00112233445566778899AABBCCDDEEFF\"}]}";
    let desc = PluginDescriptor {
        name: "ParityTest".into(),
        vendor: "Matari".into(),
        category: "Audio Module Class".into(),
        subcategories: "Instrument|Synth".into(),
        version: "1.0.0".into(),
        cid: [1; 16],
        midi_input_ports: 1,
        compatibility_json: Some(compat_json.into()),
        ..descriptor()
    };

    let reg = registration::<Full>(desc, vec![]);

    let comp = component(reg);
    let comp_unk = comp.to_com_ptr::<IComponent>().expect("IComponent");

    // 1. INoteExpressionPhysicalUIMapping
    let pui = comp_unk
        .cast::<INoteExpressionPhysicalUIMapping>()
        .expect("INoteExpressionPhysicalUIMapping");
    let mut maps = [
        PhysicalUIMap {
            physicalUITypeID: PhysicalUITypeIDs_::kPUIXMovement as u32,
            noteExpressionTypeID: NoteExpressionTypeIDs_::kInvalidTypeID as u32,
        },
        PhysicalUIMap {
            physicalUITypeID: PhysicalUITypeIDs_::kPUIYMovement as u32,
            noteExpressionTypeID: NoteExpressionTypeIDs_::kInvalidTypeID as u32,
        },
        PhysicalUIMap {
            physicalUITypeID: PhysicalUITypeIDs_::kPUIPressure as u32,
            noteExpressionTypeID: NoteExpressionTypeIDs_::kInvalidTypeID as u32,
        },
        PhysicalUIMap {
            physicalUITypeID: 99,
            noteExpressionTypeID: 0,
        },
    ];
    let mut list = PhysicalUIMapList {
        count: maps.len() as u32,
        map: maps.as_mut_ptr(),
    };
    assert_eq!(
        // SAFETY: `pui` is a live interface owned by this test; every pointer argument is a local
        // or a test-owned object that outlives the call (or null, which `getPhysicalUIMapping` must
        // reject or accept).
        unsafe { pui.getPhysicalUIMapping(0, 0, &raw mut list) },
        kResultOk
    );
    assert_eq!(
        maps[0].noteExpressionTypeID,
        NoteExpressionTypeIDs_::kTuningTypeID as u32
    );
    assert_eq!(
        maps[1].noteExpressionTypeID,
        NoteExpressionTypeIDs_::kBrightnessTypeID as u32
    );
    assert_eq!(
        maps[2].noteExpressionTypeID,
        NoteExpressionTypeIDs_::kExpressionTypeID as u32
    );
    assert_eq!(
        maps[3].noteExpressionTypeID,
        NoteExpressionTypeIDs_::kInvalidTypeID as u32
    );
    assert_eq!(
        // SAFETY: `pui` is a live interface owned by this test; every pointer argument is a local
        // or a test-owned object that outlives the call (or null, which `getPhysicalUIMapping` must
        // reject or accept).
        unsafe { pui.getPhysicalUIMapping(1, 0, &raw mut list) },
        kInvalidArgument
    );
    // A non-empty list without its array is rejected, not dereferenced.
    let mut no_map = PhysicalUIMapList {
        count: 2,
        map: std::ptr::null_mut(),
    };
    assert_eq!(
        // SAFETY: `pui` is a live interface on the component; `no_map` is a
        // local list whose null `map` is exactly the input under test.
        unsafe { pui.getPhysicalUIMapping(0, 0, &raw mut no_map) },
        kInvalidArgument
    );

    // 2. IKeyswitchController
    let ks = comp_unk
        .cast::<IKeyswitchController>()
        .expect("IKeyswitchController");
    // SAFETY: `ks` is a live interface owned by this test, and `getKeyswitchCount` takes no
    // pointers here.
    assert_eq!(unsafe { ks.getKeyswitchCount(0, 0) }, 2);
    // SAFETY: `ks` is a live interface owned by this test, and `getKeyswitchCount` takes no
    // pointers here.
    assert_eq!(unsafe { ks.getKeyswitchCount(0, 1) }, 0);
    // SAFETY: `ks` is a live interface owned by this test, and `getKeyswitchCount` takes no
    // pointers here.
    assert_eq!(unsafe { ks.getKeyswitchCount(1, 0) }, 0);
    // SAFETY: `KeyswitchInfo` is a plain-old-data SDK struct (integers, arrays and raw pointers),
    // so all-zero is a valid value.
    let mut ks_info: KeyswitchInfo = unsafe { std::mem::zeroed() };
    assert_eq!(
        // SAFETY: `ks` is a live interface owned by this test; every pointer argument is a local or
        // a test-owned object that outlives the call (or null, which `getKeyswitchInfo` must reject
        // or accept).
        unsafe { ks.getKeyswitchInfo(0, 0, 1, &raw mut ks_info) },
        kResultOk
    );
    assert_eq!(ks_info.typeId, KeyswitchTypeIDs_::kKeyRangeTypeID as u32);
    assert_eq!(
        // SAFETY: `ks_info` holds a local 128-unit UTF-16 buffer.
        unsafe { super::utf16_from(ks_info.title.as_ptr(), 128) },
        "Staccato"
    );
    assert_eq!(ks_info.keyswitchMin, 25);
    assert_eq!(ks_info.keyswitchMax, 27);
    assert_eq!(ks_info.keyRemapped, 36);
    assert_eq!(
        // SAFETY: `ks` is a live interface owned by this test; every pointer argument is a local or
        // a test-owned object that outlives the call (or null, which `getKeyswitchInfo` must reject
        // or accept).
        unsafe { ks.getKeyswitchInfo(0, 0, 2, &raw mut ks_info) },
        kInvalidArgument
    );

    // 3. IUnitInfo + IProgramListData
    let units = comp_unk.cast::<IUnitInfo>().expect("IUnitInfo");
    // SAFETY: `units` is a live interface owned by this test, and `getProgramListCount` takes no
    // pointers here.
    assert_eq!(unsafe { units.getProgramListCount() }, 1);
    // SAFETY: `UnitInfo` is a plain-old-data SDK struct (integers, arrays and raw pointers), so
    // all-zero is a valid value.
    let mut unit_info: UnitInfo = unsafe { std::mem::zeroed() };
    assert_eq!(
        // SAFETY: `units` is a live interface owned by this test; every pointer argument is a local
        // or a test-owned object that outlives the call (or null, which `getUnitInfo` must reject
        // or accept).
        unsafe { units.getUnitInfo(0, &raw mut unit_info) },
        kResultOk
    );
    assert_eq!(unit_info.programListId, 0);
    // SAFETY: `ProgramListInfo` is a plain-old-data SDK struct (integers, arrays and raw pointers),
    // so all-zero is a valid value.
    let mut pl_info: ProgramListInfo = unsafe { std::mem::zeroed() };
    assert_eq!(
        // SAFETY: `units` is a live interface owned by this test; every pointer argument is a local
        // or a test-owned object that outlives the call (or null, which `getProgramListInfo` must
        // reject or accept).
        unsafe { units.getProgramListInfo(0, &raw mut pl_info) },
        kResultOk
    );
    assert_eq!(pl_info.programCount, 2);
    let mut pname: String128 = [0; 128];
    assert_eq!(
        // SAFETY: `units` is a live interface owned by this test; every pointer argument is a local
        // or a test-owned object that outlives the call (or null, which `getProgramName` must
        // reject or accept).
        unsafe { units.getProgramName(0, 0, &raw mut pname) },
        kResultOk
    );
    assert_eq!(
        // SAFETY: `pname` holds a local 128-unit UTF-16 buffer.
        unsafe { super::utf16_from(pname.as_ptr(), 128) },
        "Init Pad"
    );
    let mut pcat: String128 = [0; 128];
    assert_eq!(
        // SAFETY: `units` is a live interface owned by this test; every pointer argument is a local
        // or a test-owned object that outlives the call (or null, which `getProgramInfo` must
        // reject or accept).
        unsafe { units.getProgramInfo(0, 0, c"Category".as_ptr(), &raw mut pcat) },
        kResultOk
    );
    // SAFETY: `pcat` holds a local 128-unit UTF-16 buffer.
    assert_eq!(unsafe { super::utf16_from(pcat.as_ptr(), 128) }, "Pads");

    // Root unit must also export a `kIsProgramChange` selector parameter.
    let ctrl = comp_unk.cast::<IEditController>().expect("IEditController");
    // SAFETY: `ctrl` is a live interface owned by this test, and `getParameterCount` takes no
    // pointers here.
    assert_eq!(unsafe { ctrl.getParameterCount() }, 1);
    // SAFETY: `ParameterInfo` is a plain-old-data SDK struct (integers, arrays and raw pointers),
    // so all-zero is a valid value.
    let mut pinfo: ParameterInfo = unsafe { std::mem::zeroed() };
    assert_eq!(
        // SAFETY: `ctrl` is a live interface owned by this test; every pointer argument is a local
        // or a test-owned object that outlives the call (or null, which `getParameterInfo` must
        // reject or accept).
        unsafe { ctrl.getParameterInfo(0, &raw mut pinfo) },
        kResultOk
    );
    assert_eq!(pinfo.unitId, 0);
    assert_eq!(pinfo.stepCount, 1);
    assert_ne!(
        pinfo.flags & ParameterInfo_::ParameterFlags_::kIsProgramChange as i32,
        0
    );
    let mut label: String128 = [0; 128];
    assert_eq!(
        // SAFETY: `ctrl` is a live interface owned by this test; every pointer argument is a local
        // or a test-owned object that outlives the call (or null, which `getParamStringByValue`
        // must reject or accept).
        unsafe { ctrl.getParamStringByValue(pinfo.id, 1.0, &raw mut label) },
        kResultOk
    );
    assert_eq!(
        // SAFETY: `label` holds a local 128-unit UTF-16 buffer.
        unsafe { super::utf16_from(label.as_ptr(), 128) },
        "Bright Lead"
    );
    // SAFETY: `ctrl` is a live interface owned by this test, and `setParamNormalized` takes no
    // pointers here.
    assert_eq!(unsafe { ctrl.setParamNormalized(pinfo.id, 1.0) }, kResultOk);
    // SAFETY: `ctrl` is a live interface owned by this test, and `getParamNormalized` takes no
    // pointers here.
    assert!((unsafe { ctrl.getParamNormalized(pinfo.id) } - 1.0).abs() < 1e-12);
    assert_eq!(
        // SAFETY: `ctrl` is a live interface owned by this test, and `setParamNormalized` takes no
        // pointers here.
        unsafe { ctrl.setParamNormalized(pinfo.id, 0.0) },
        kResultFalse
    );
    // SAFETY: `ctrl` is a live interface owned by this test, and `getParamNormalized` takes no
    // pointers here.
    assert!((unsafe { ctrl.getParamNormalized(pinfo.id) } - 1.0).abs() < 1e-12);
    assert_eq!(*LOADED_PROGRAM.lock().unwrap(), b"MOOSE_STATE_B");

    let pdata = comp_unk
        .cast::<IProgramListData>()
        .expect("IProgramListData");
    // SAFETY: `pdata` is a live interface owned by this test, and `programDataSupported` takes no
    // pointers here.
    assert_eq!(unsafe { pdata.programDataSupported(0) }, kResultTrue);
    // SAFETY: `pdata` is a live interface owned by this test, and `programDataSupported` takes no
    // pointers here.
    assert_eq!(unsafe { pdata.programDataSupported(1) }, kResultFalse);
    let out_stream = ComWrapper::new(MemStream::new(Vec::new()));
    let out_ptr = out_stream.to_com_ptr::<IBStream>().expect("IBStream");
    assert_eq!(
        // SAFETY: `pdata` is a live interface owned by this test; every pointer argument is a local
        // or a test-owned object that outlives the call (or null, which `getProgramData` must
        // reject or accept).
        unsafe { pdata.getProgramData(0, 0, out_ptr.as_ptr()) },
        kResultOk
    );
    assert_eq!(out_stream.bytes(), b"MOOSE_STATE_A");

    // `setProgramData` replaces the indexed bank entry without calling instance state load.
    LOADED_PROGRAM.lock().unwrap().clear();
    let in_stream = ComWrapper::new(MemStream::new(b"MOOSE_STATE_B_UPDATED".to_vec()));
    let in_ptr = in_stream.to_com_ptr::<IBStream>().expect("IBStream");
    assert_eq!(
        // SAFETY: `pdata` is a live interface owned by this test; every pointer argument is a local
        // or a test-owned object that outlives the call (or null, which `setProgramData` must
        // reject or accept).
        unsafe { pdata.setProgramData(0, 1, in_ptr.as_ptr()) },
        kResultOk
    );
    assert!(LOADED_PROGRAM.lock().unwrap().is_empty());
    let updated_stream = ComWrapper::new(MemStream::new(Vec::new()));
    let updated_ptr = updated_stream.to_com_ptr::<IBStream>().expect("IBStream");
    assert_eq!(
        // SAFETY: `pdata` is a live interface owned by this test; every pointer argument is a local
        // or a test-owned object that outlives the call (or null, which `getProgramData` must
        // reject or accept).
        unsafe { pdata.getProgramData(0, 1, updated_ptr.as_ptr()) },
        kResultOk
    );
    assert_eq!(updated_stream.bytes(), b"MOOSE_STATE_B_UPDATED");

    // Immutable banks (default `set_program_data` returning false) reject writes.
    let ro_desc = PluginDescriptor {
        name: "ParityTest".into(),
        cid: [2; 16],
        ..descriptor()
    };
    let ro_reg = registration::<ReadOnly>(ro_desc, vec![]);
    let ro_comp = component(ro_reg);
    let ro_pdata = ro_comp
        .to_com_ptr::<IProgramListData>()
        .expect("IProgramListData");
    let ro_in = ComWrapper::new(MemStream::new(b"NEW".to_vec()));
    let ro_in_ptr = ro_in.to_com_ptr::<IBStream>().expect("IBStream");
    assert_eq!(
        // SAFETY: `ro_pdata` is a live interface owned by this test; every pointer argument is a
        // local or a test-owned object that outlives the call (or null, which `setProgramData` must
        // reject or accept).
        unsafe { ro_pdata.setProgramData(0, 0, ro_in_ptr.as_ptr()) },
        kResultFalse
    );

    // 4. IPluginCompatibility via Factory
    let factory = super::factory::new_test_factory(reg);
    let f2 = factory
        .to_com_ptr::<IPluginFactory2>()
        .expect("IPluginFactory2");
    // SAFETY: `f2` is a live interface owned by this test, and `countClasses` takes no pointers
    // here.
    assert_eq!(unsafe { f2.countClasses() }, 2);
    // SAFETY: `PClassInfo2` is a plain-old-data SDK struct (integers, arrays and raw pointers), so
    // all-zero is a valid value.
    let mut cls: PClassInfo2 = unsafe { std::mem::zeroed() };
    // SAFETY: `f2` is a live interface owned by this test; every pointer argument is a local or a
    // test-owned object that outlives the call (or null, which `getClassInfo2` must reject or
    // accept).
    assert_eq!(unsafe { f2.getClassInfo2(1, &raw mut cls) }, kResultOk);
    assert_eq!(
        // SAFETY: `getClassInfo2` filled `category` with `c8_into`, which always NUL-terminates.
        unsafe { super::cstr(cls.category.as_ptr()) },
        "Plugin Compatibility Class"
    );
    let expected_cid = super::factory::compatibility_cid([1; 16]);
    assert_eq!(cls.cid.map(|b| b as u8), expected_cid);

    let mut raw_compat: *mut c_void = std::ptr::null_mut();
    let compat_iid = <IPluginCompatibility as vst3::com_scrape_types::Interface>::IID;
    assert_eq!(
        // SAFETY: `f2` is a live `IPluginFactory2` owned by this test. `expected_cid` and
        // `compat_iid` are local 16-byte identifiers that remain readable for the call, and
        // `&raw mut raw_compat` is a writable output slot.
        unsafe {
            f2.createInstance(
                expected_cid.as_ptr().cast(),
                compat_iid.as_ptr().cast(),
                &raw mut raw_compat,
            )
        },
        kResultOk
    );
    assert!(!raw_compat.is_null());
    // SAFETY: `createInstance` returned a non-null owned `IPluginCompatibility` reference (asserted
    // above), which `from_raw` adopts.
    let compat = unsafe { ComPtr::<IPluginCompatibility>::from_raw(raw_compat.cast()) }
        .expect("IPluginCompatibility");
    let json_stream = ComWrapper::new(MemStream::new(Vec::new()));
    let json_ptr = json_stream.to_com_ptr::<IBStream>().expect("IBStream");
    assert_eq!(
        // SAFETY: `compat` is a live interface owned by this test; every pointer argument is a
        // local or a test-owned object that outlives the call (or null, which
        // `getCompatibilityJSON` must reject or accept).
        unsafe { compat.getCompatibilityJSON(json_ptr.as_ptr()) },
        kResultOk
    );
    assert_eq!(json_stream.bytes(), compat_json.as_bytes());
}

// ---------------------------------------------------------------------------
// Wave 4A: IMidiMapping2 (12-byte C++ ABI) + IStreamAttributes StateContext
// ---------------------------------------------------------------------------

mod wave4a {
    use super::*;
    use moose_core::main_thread::{
        BusDirection, Midi2Controller as CoreMidi2, Midi2ControllerAssignment, Midi2ControllerKind,
    };
    use moose_core::state::StateContext;
    use vst3::Steinberg::Vst::IAttributeList_::AttrID;

    #[repr(C, align(4))]
    struct AlignedBuf([u8; 36]);

    impl AlignedBuf {
        fn filled(byte: u8) -> Self {
            Self([byte; 36])
        }

        fn as_map_ptr(&mut self) -> *mut Midi2ControllerParamIDAssignment {
            std::ptr::from_mut(self).cast::<Midi2ControllerParamIDAssignment>()
        }
    }

    #[derive(Default)]
    struct Midi2Backend;

    impl Vst3Backend for Midi2Backend {
        fn midi2_controller_assignments(
            &self,
            direction: BusDirection,
        ) -> Vec<Midi2ControllerAssignment> {
            match direction {
                BusDirection::Input => vec![
                    Midi2ControllerAssignment {
                        param_id: 100,
                        bus_index: 1,
                        channel: 4,
                        controller: CoreMidi2 {
                            kind: Midi2ControllerKind::Registered,
                            bank: 3,
                            index: 7,
                        },
                    },
                    // Invalid entries must be filtered out of both count and map.
                    Midi2ControllerAssignment {
                        param_id: 999,
                        bus_index: -1,
                        channel: 0,
                        controller: CoreMidi2 {
                            kind: Midi2ControllerKind::Registered,
                            bank: 0,
                            index: 0,
                        },
                    },
                    Midi2ControllerAssignment {
                        param_id: 998,
                        bus_index: 0,
                        channel: 16,
                        controller: CoreMidi2 {
                            kind: Midi2ControllerKind::Assignable,
                            bank: 0,
                            index: 0,
                        },
                    },
                    Midi2ControllerAssignment {
                        param_id: 997,
                        bus_index: 0,
                        channel: 0,
                        controller: CoreMidi2 {
                            kind: Midi2ControllerKind::Assignable,
                            bank: 128,
                            index: 0,
                        },
                    },
                    Midi2ControllerAssignment {
                        param_id: 996,
                        bus_index: 0,
                        channel: 0,
                        controller: CoreMidi2 {
                            kind: Midi2ControllerKind::Assignable,
                            bank: 0,
                            index: 128,
                        },
                    },
                    Midi2ControllerAssignment {
                        param_id: 200,
                        bus_index: 0,
                        channel: 15,
                        controller: CoreMidi2 {
                            kind: Midi2ControllerKind::Assignable,
                            bank: 127,
                            index: 42,
                        },
                    },
                ],
                BusDirection::Output => vec![Midi2ControllerAssignment {
                    param_id: 300,
                    bus_index: 2,
                    channel: 1,
                    controller: CoreMidi2 {
                        kind: Midi2ControllerKind::Registered,
                        bank: 12,
                        index: 34,
                    },
                }],
            }
        }
    }

    #[test]
    fn midi2_mapping_writes_exact_12_byte_cpp_abi_and_validates() {
        let reg = registration::<Midi2Backend>(descriptor(), Vec::new());
        let com = component(reg);
        let map2 = com.as_com_ref::<IMidiMapping2>().expect("IMidiMapping2");

        // SAFETY: `map2` is a live interface on `com`, and every list passed is a local.
        unsafe {
            assert_eq!(
                map2.getNumMidi2ControllerAssignments(BusDirections_::kInput as BusDirections),
                2
            );
            assert_eq!(
                map2.getNumMidi2ControllerAssignments(BusDirections_::kOutput as BusDirections),
                1
            );
            assert_eq!(map2.getNumMidi2ControllerAssignments(99), 0);

            assert_eq!(
                map2.getMidi2ControllerAssignments(
                    BusDirections_::kInput as BusDirections,
                    std::ptr::null()
                ),
                kInvalidArgument
            );
            let null_map_nonzero = Midi2ControllerParamIDAssignmentList {
                count: 2,
                map: std::ptr::null_mut(),
            };
            assert_eq!(
                map2.getMidi2ControllerAssignments(
                    BusDirections_::kInput as BusDirections,
                    &raw const null_map_nonzero
                ),
                kInvalidArgument
            );
            let null_map_zero = Midi2ControllerParamIDAssignmentList {
                count: 0,
                map: std::ptr::null_mut(),
            };
            assert_eq!(
                map2.getMidi2ControllerAssignments(
                    BusDirections_::kInput as BusDirections,
                    &raw const null_map_zero
                ),
                kResultOk
            );
            assert_eq!(
                map2.getMidi2ControllerAssignments(99, &raw const null_map_zero),
                kResultFalse
            );

            // Exact 12-byte C++ ABI layout (2 records = 24 bytes) + canary tail.
            let mut raw = AlignedBuf::filled(0xEE);
            let list = Midi2ControllerParamIDAssignmentList {
                count: 2,
                map: raw.as_map_ptr(),
            };
            assert_eq!(
                map2.getMidi2ControllerAssignments(
                    BusDirections_::kInput as BusDirections,
                    &raw const list
                ),
                kResultOk
            );
            assert_eq!(u32::from_ne_bytes(raw.0[0..4].try_into().unwrap()), 100);
            assert_eq!(i32::from_ne_bytes(raw.0[4..8].try_into().unwrap()), 1);
            assert_eq!(&raw.0[8..12], &[4, 0x80 | 0x03, 7, 0]);
            assert_eq!(u32::from_ne_bytes(raw.0[12..16].try_into().unwrap()), 200);
            assert_eq!(i32::from_ne_bytes(raw.0[16..20].try_into().unwrap()), 0);
            assert_eq!(&raw.0[20..24], &[15, 127, 42, 0]);
            assert!(raw.0[24..36].iter().all(|&b| b == 0xEE));

            // Bounded truncation when host allocates count = 1.
            let mut small = AlignedBuf::filled(0xCC);
            let small_list = Midi2ControllerParamIDAssignmentList {
                count: 1,
                map: small.as_map_ptr(),
            };
            assert_eq!(
                map2.getMidi2ControllerAssignments(
                    BusDirections_::kInput as BusDirections,
                    &raw const small_list
                ),
                kResultOk
            );
            assert_eq!(u32::from_ne_bytes(small.0[0..4].try_into().unwrap()), 100);
            assert!(small.0[12..36].iter().all(|&b| b == 0xCC));

            // Output direction works independently.
            let mut out_buf = AlignedBuf::filled(0xDD);
            let out_list = Midi2ControllerParamIDAssignmentList {
                count: 1,
                map: out_buf.as_map_ptr(),
            };
            assert_eq!(
                map2.getMidi2ControllerAssignments(
                    BusDirections_::kOutput as BusDirections,
                    &raw const out_list
                ),
                kResultOk
            );
            assert_eq!(u32::from_ne_bytes(out_buf.0[0..4].try_into().unwrap()), 300);
            assert_eq!(i32::from_ne_bytes(out_buf.0[4..8].try_into().unwrap()), 2);
            assert_eq!(&out_buf.0[8..12], &[1, 0x80 | 0x0C, 34, 0]);
            assert!(out_buf.0[12..36].iter().all(|&b| b == 0xDD));

            // Requesting more records than available returns kResultFalse so
            // hosts never interpret unwritten tail slots as valid mappings.
            let mut oversized = AlignedBuf::filled(0xAA);
            let oversized_list = Midi2ControllerParamIDAssignmentList {
                count: 3,
                map: oversized.as_map_ptr(),
            };
            assert_eq!(
                map2.getMidi2ControllerAssignments(
                    BusDirections_::kInput as BusDirections,
                    &raw const oversized_list
                ),
                kResultFalse
            );
            assert_eq!(
                u32::from_ne_bytes(oversized.0[0..4].try_into().unwrap()),
                100
            );
            assert_eq!(
                u32::from_ne_bytes(oversized.0[12..16].try_into().unwrap()),
                200
            );
            assert!(oversized.0[24..36].iter().all(|&b| b == 0xAA));
        }
    }

    struct StateAttrList {
        state_type: Option<String>,
    }

    impl Class for StateAttrList {
        type Interfaces = (IAttributeList,);
    }

    impl IAttributeListTrait for StateAttrList {
        unsafe fn setInt(&self, _: AttrID, _: int64) -> tresult {
            kNotImplemented
        }
        unsafe fn getInt(&self, _: AttrID, _: *mut int64) -> tresult {
            kResultFalse
        }
        unsafe fn setFloat(&self, _: AttrID, _: f64) -> tresult {
            kNotImplemented
        }
        unsafe fn getFloat(&self, _: AttrID, _: *mut f64) -> tresult {
            kResultFalse
        }
        unsafe fn setString(&self, _: AttrID, _: *const TChar) -> tresult {
            kNotImplemented
        }
        unsafe fn getString(
            &self,
            id: AttrID,
            string: *mut TChar,
            size_in_bytes: uint32,
        ) -> tresult {
            if id.is_null() || string.is_null() || size_in_bytes < 2 {
                return kInvalidArgument;
            }
            // SAFETY: `id` was null-checked above and is a NUL-terminated attribute id from the caller.
            let key = unsafe { CStr::from_ptr(id) };
            // SAFETY: `kStateType` is a static NUL-terminated C string.
            let want = unsafe { CStr::from_ptr(PresetAttributes::kStateType) };
            if key != want {
                return kResultFalse;
            }
            let Some(val) = &self.state_type else {
                return kResultFalse;
            };
            let max_chars = (size_in_bytes as usize) / size_of::<TChar>();
            // SAFETY: `string` was null-checked and the caller gives `size_in_bytes` writable bytes.
            let slice = unsafe { std::slice::from_raw_parts_mut(string, max_chars) };
            super::super::utf16_into(slice, val);
            kResultOk
        }
        unsafe fn setBinary(&self, _: AttrID, _: *const c_void, _: uint32) -> tresult {
            kNotImplemented
        }
        unsafe fn getBinary(&self, _: AttrID, _: *mut *const c_void, _: *mut uint32) -> tresult {
            kResultFalse
        }
    }

    struct AttrStream {
        mem: MemStream,
        attrs: Option<ComWrapper<StateAttrList>>,
    }

    impl AttrStream {
        fn new(bytes: Vec<u8>, state_type: Option<&str>) -> Self {
            Self {
                mem: MemStream::new(bytes),
                attrs: Some(ComWrapper::new(StateAttrList {
                    state_type: state_type.map(str::to_owned),
                })),
            }
        }
    }

    impl Class for AttrStream {
        type Interfaces = (IBStream, IStreamAttributes);
    }

    impl IBStreamTrait for AttrStream {
        unsafe fn read(
            &self,
            buffer: *mut c_void,
            num_bytes: int32,
            num_read: *mut int32,
        ) -> tresult {
            // SAFETY: Forwards the caller's `read` contract to the in-memory stream.
            unsafe { self.mem.read(buffer, num_bytes, num_read) }
        }
        unsafe fn write(
            &self,
            buffer: *mut c_void,
            num_bytes: int32,
            num_written: *mut int32,
        ) -> tresult {
            // SAFETY: Forwards the caller's `write` contract to the in-memory stream.
            unsafe { self.mem.write(buffer, num_bytes, num_written) }
        }
        unsafe fn seek(&self, pos: int64, mode: int32, result: *mut int64) -> tresult {
            // SAFETY: Forwards the caller's `seek` contract to the in-memory stream.
            unsafe { self.mem.seek(pos, mode, result) }
        }
        unsafe fn tell(&self, pos: *mut int64) -> tresult {
            // SAFETY: Forwards the caller's `tell` contract to the in-memory stream.
            unsafe { self.mem.tell(pos) }
        }
    }

    impl IStreamAttributesTrait for AttrStream {
        unsafe fn getFileName(&self, _: *mut String128) -> tresult {
            kResultFalse
        }
        unsafe fn getAttributes(&self) -> *mut IAttributeList {
            self.attrs
                .as_ref()
                .and_then(ComWrapper::as_com_ref::<IAttributeList>)
                .map_or(std::ptr::null_mut(), |r| r.as_ptr())
        }
    }

    static RECORDED: std::sync::Mutex<Vec<(&'static str, StateContext)>> =
        std::sync::Mutex::new(Vec::new());

    #[derive(Default)]
    struct ContextBackend;

    impl Vst3Backend for ContextBackend {
        fn state_save_stream_with_context(
            &self,
            context: StateContext,
            write: &mut dyn FnMut(&[u8]) -> i64,
        ) -> bool {
            RECORDED.lock().unwrap().push(("save", context));
            write(b"ok") == 2
        }

        fn state_load_stream_with_context(
            &self,
            context: StateContext,
            read: &mut dyn FnMut(&mut [u8]) -> i64,
        ) -> bool {
            let mut buf = [0u8; 4];
            let _ = read(&mut buf);
            RECORDED.lock().unwrap().push(("load", context));
            true
        }
    }

    #[test]
    fn stream_attributes_map_vst3_state_type_to_state_context() {
        RECORDED.lock().unwrap().clear();
        let reg = registration::<ContextBackend>(descriptor(), Vec::new());
        let com = component(reg);

        let cases: &[(Option<&str>, StateContext)] = &[
            (Some("Project"), StateContext::Project),
            (Some("Default"), StateContext::Default),
            (Some("TrackPreset"), StateContext::Preset),
            (Some("Preset"), StateContext::Preset),
            (Some("CustomHostMode"), StateContext::Unknown),
            (None, StateContext::Unknown),
        ];

        // SAFETY: `com` is a live component and every stream passed is a local `ComWrapper`.
        unsafe {
            for &(attr, expected) in cases {
                let save_stream = ComWrapper::new(AttrStream::new(Vec::new(), attr));
                let save_ptr = save_stream.as_com_ref::<IBStream>().unwrap().as_ptr();
                assert_eq!(IComponentTrait::getState(&*com, save_ptr), kResultOk);
                assert_eq!(save_stream.mem.bytes(), b"ok");

                let load_stream = ComWrapper::new(AttrStream::new(b"ok".to_vec(), attr));
                let load_ptr = load_stream.as_com_ref::<IBStream>().unwrap().as_ptr();
                assert_eq!(IComponentTrait::setState(&*com, load_ptr), kResultOk);

                let log = RECORDED.lock().unwrap();
                let n = log.len();
                assert_eq!(log[n - 2], ("save", expected), "attr={attr:?}");
                assert_eq!(log[n - 1], ("load", expected), "attr={attr:?}");
            }

            let plain_save = ComWrapper::new(MemStream::new(Vec::new()));
            assert_eq!(
                IComponentTrait::getState(
                    &*com,
                    plain_save.as_com_ref::<IBStream>().unwrap().as_ptr()
                ),
                kResultOk
            );
            let plain_load = ComWrapper::new(MemStream::new(b"ok".to_vec()));
            assert_eq!(
                IComponentTrait::setState(
                    &*com,
                    plain_load.as_com_ref::<IBStream>().unwrap().as_ptr()
                ),
                kResultOk
            );
            let log = RECORDED.lock().unwrap();
            let n = log.len();
            assert_eq!(log[n - 2], ("save", StateContext::Unknown));
            assert_eq!(log[n - 1], ("load", StateContext::Unknown));
        }
    }
}

// ---------------------------------------------------------------------------
// set_size_supersedes_deferred_scale_resize
// ---------------------------------------------------------------------------

#[cfg(not(target_os = "macos"))]
mod deferred_scale_resize {
    use super::*;
    use crate::host_value_fixture::TestPlugin;
    use crate::instance::Vst3Instance;
    use moose_core::editor::{Editor, PluginContext, RawWindowHandle};

    struct Fixed((u32, u32));
    impl Editor for Fixed {
        fn size(&self) -> (u32, u32) {
            self.0
        }
        fn can_resize(&self) -> bool {
            true
        }
        fn set_size(&mut self, w: u32, h: u32) -> bool {
            self.0 = (w, h);
            true
        }
        fn open(&mut self, _: RawWindowHandle, _: PluginContext) {}
        fn close(&mut self) {}
        fn is_open(&self) -> bool {
            true
        }
    }

    /// The real instance; the host reports its scale while the editor is busy,
    /// so the scale stays pending until the next GUI call.
    struct B(Vst3Instance<TestPlugin>);
    impl Vst3Backend for B {
        fn gui_has_editor(&self) -> bool {
            true
        }
        fn gui_get_size(&self) -> (u32, u32) {
            self.0.gui_get_size_impl()
        }
        fn gui_set_size(&self, w: u32, h: u32) {
            self.0.gui_set_size_impl(w, h);
        }
        fn gui_set_content_scale(&self, scale: f64) {
            let busy = self.0.gui.enter();
            self.0.gui_set_content_scale_impl(scale);
            drop(busy);
        }
        fn bind_host(
            &self,
            host: std::sync::Weak<Host>,
            wakes: std::sync::Weak<super::super::HostWakes>,
        ) {
            self.0.bind_host(host, wakes);
        }
        fn close_host_queue(&self) {
            self.0.close_host_queue();
        }
    }

    fn make() -> Box<dyn Vst3Backend> {
        let inst =
            Vst3Instance::<TestPlugin>::create(crate::lifecycle::vst3_test_host()).expect("create");
        inst.gui.enter().editor = Some(Box::new(Fixed((400, 300))));
        Box::new(B(inst))
    }

    #[test]
    fn host_set_size_drops_superseded_deferred_scale_resize() {
        let reg = registration_with(descriptor(), make, no_bus, Vec::new());
        let com = component(reg);
        // SAFETY: `com` is live; the returned view pointer is owned by `ComPtr`.
        let view = unsafe { ComPtr::from_raw(com.createView(c"editor".as_ptr())) }.expect("view");
        let frame = ComWrapper::new(Frame(FrameCore::new(1000, 700)));
        let fp = frame.as_com_ref::<IPlugFrame>().unwrap().as_ptr();
        // SAFETY: `view` is live and `fp` points at the local frame, which outlives the view.
        assert_eq!(unsafe { view.setFrame(fp) }, kResultOk);
        let scale = view
            .cast::<IPlugViewContentScaleSupport>()
            .expect("content scale");
        // SAFETY: `scale` is a live interface on `view`.
        assert_eq!(unsafe { scale.setContentScaleFactor(2.0) }, kResultOk);

        let mut rect = ViewRect {
            left: 0,
            top: 0,
            right: 1000,
            bottom: 700,
        };
        // SAFETY: `view` is live and `rect` is a local.
        assert_eq!(unsafe { view.onSize(&raw mut rect) }, kResultOk);
        assert_eq!(
            frame.0.resizes.load(SeqCst),
            0,
            "the host's onSize supersedes the pending scale resize"
        );
        let mut got = ViewRect {
            left: 0,
            top: 0,
            right: 0,
            bottom: 0,
        };
        // SAFETY: `view` is live and `got` is a local.
        assert_eq!(unsafe { view.getSize(&raw mut got) }, kResultOk);
        assert_eq!((got.right, got.bottom), (1000, 700));
        // SAFETY: `view` is live; a null frame detaches it.
        assert_eq!(unsafe { view.setFrame(std::ptr::null_mut()) }, kResultOk);
    }
}

#[path = "hostile_tests.rs"]
mod hostile;
