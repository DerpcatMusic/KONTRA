//! Getting work onto the host UI thread.
//!
//! VST3 wants `restartComponent`, edit gestures and `resizeView` on the UI
//! thread, but the audio thread and editor workers produce them. Each OS
//! gets an event-driven wake that runs a host-object callback on that thread
//! without polling:
//! - Linux: the host `IRunLoop` with an `eventfd` handler (falling back to a
//!   run-loop timer only if the host refuses `registerEventHandler`).
//! - macOS: a main-queue libdispatch `DATA_OR` source.
//! - Windows: a message-only window (`HWND_MESSAGE`) woken with `PostMessageW`.
//!
//! Without a wake, pending work drains on the next host UI-thread call
//! (parameter reads, edit gestures).

#![cfg_attr(
    not(any(target_os = "linux", target_os = "macos", target_os = "windows")),
    allow(dead_code)
)]

/// Fallback poll interval on Linux only when a host `IRunLoop` refuses
/// `registerEventHandler`.
#[cfg(target_os = "linux")]
pub(super) const RESTART_TIMER_MS: u32 = 30;

/// Host-thread editor timer interval (`10 ms` = Win32 `USER_TIMER_MINIMUM`) for
/// host `IRunLoop` timers and OS timer fallbacks.
///
/// Strictly below `16 ms` so Win32 `SetTimer` (default `15.625 ms` tick) never
/// quantizes up to 2 ticks (`31.25 ms` ≈ 32 FPS).
#[cfg_attr(
    not(any(target_os = "macos", target_os = "windows", test)),
    allow(dead_code)
)]
pub(super) const EDITOR_TIMER_MS: u64 = moose_core::win32_pacer::FALLBACK_TIMER_MS as u64;

/// The host run loop of a context object (factory context, `initialize`
/// context or plug frame), if it offers one.
///
/// # Safety
///
/// `context` is null or a live COM object for the duration of the call.
#[cfg_attr(
    not(any(target_os = "linux", target_os = "macos", target_os = "windows", test)),
    allow(dead_code)
)]
pub(super) unsafe fn run_loop_of(
    context: *mut vst3::Steinberg::FUnknown,
) -> Option<vst3::ComPtr<vst3::Steinberg::Linux::IRunLoop>> {
    // SAFETY: the caller guarantees `context` is null or live; `from_raw`
    // maps null to `None` and `cast` takes its own reference.
    unsafe { vst3::ComRef::from_raw(context) }?.cast::<vst3::Steinberg::Linux::IRunLoop>()
}

struct EditorTimerHandler {
    host: std::sync::Weak<super::Host>,
}

impl vst3::Class for EditorTimerHandler {
    type Interfaces = (vst3::Steinberg::Linux::ITimerHandler,);
}

impl vst3::Steinberg::Linux::ITimerHandlerTrait for EditorTimerHandler {
    unsafe fn onTimer(&self) {
        if let Some(host) = self.host.upgrade() {
            super::com_guard(&host.com_latch, "editorOnTimer", (), || {
                host.backend().gui_on_timer();
            });
        }
    }
}

/// Host `IRunLoop` timer pumping `gui_on_timer` (~60 Hz) on the host UI thread.
#[cfg_attr(
    not(any(target_os = "macos", target_os = "windows", test)),
    allow(dead_code)
)]
pub(super) struct RunLoopEditorTimer {
    run_loop: vst3::ComPtr<vst3::Steinberg::Linux::IRunLoop>,
    handler: vst3::ComPtr<vst3::Steinberg::Linux::ITimerHandler>,
}

#[cfg_attr(
    not(any(target_os = "macos", target_os = "windows", test)),
    allow(dead_code)
)]
impl RunLoopEditorTimer {
    pub(super) fn bind(
        run_loop: vst3::ComPtr<vst3::Steinberg::Linux::IRunLoop>,
        host: std::sync::Weak<super::Host>,
    ) -> Option<Self> {
        use vst3::Steinberg::Linux::{IRunLoopTrait, ITimerHandler};
        let handler =
            vst3::ComWrapper::new(EditorTimerHandler { host }).to_com_ptr::<ITimerHandler>()?;
        // SAFETY: `run_loop` and `handler` are retained `ComPtr`s; the host run loop takes its own
        // reference to `handler` until `unregisterTimer`.
        if unsafe { run_loop.registerTimer(handler.as_ptr(), EDITOR_TIMER_MS) }
            != vst3::Steinberg::kResultOk
        {
            return None;
        }
        Some(Self { run_loop, handler })
    }
}

impl Drop for RunLoopEditorTimer {
    fn drop(&mut self) {
        use vst3::Steinberg::Linux::IRunLoopTrait;
        // SAFETY: `run_loop` and `handler` are the retained COM pointers registered in `bind`.
        unsafe {
            self.run_loop.unregisterTimer(self.handler.as_ptr());
        }
    }
}

/// Host-thread editor frame timer for macOS & Windows embedded views.
///
/// On Windows, prefers [`moose_core::win32_pacer::Win32EditorPacer`] (DWM
/// `VBlank` at monitor refresh rate with automatic `10 ms` `SetTimer` fallback)
/// over host `IRunLoop` timers because Windows DAWs typically back `IRunLoop`
/// timers with `SetTimer` quantized to ~32 FPS.
/// On macOS, prefers [`moose_core::macos_pacer::MacOsEditorPacer`] (3-tier
/// `CADisplayLink` / `CVDisplayLink` / `10 ms` `CFRunLoopTimer` pacer) over
/// host `IRunLoop` timers, falling back to `IRunLoop` only if OS pacer init
/// fails.
#[cfg(any(target_os = "macos", target_os = "windows", test))]
pub(super) struct EditorTimer(EditorTimerKind);

#[cfg(any(target_os = "macos", target_os = "windows", test))]
#[allow(
    dead_code,
    reason = "variants hold RAII timer guards kept alive until Drop"
)]
enum EditorTimerKind {
    RunLoop(RunLoopEditorTimer),
    #[cfg(target_os = "windows")]
    Win32(windows::Win32EditorTimer),
    #[cfg(target_os = "macos")]
    MacOs(macos::MacOsEditorTimer),
}

#[cfg(any(target_os = "macos", target_os = "windows", test))]
impl EditorTimer {
    pub(super) fn from_run_loop(timer: RunLoopEditorTimer) -> Self {
        Self(EditorTimerKind::RunLoop(timer))
    }

    pub(super) fn start(
        frame: Option<&vst3::ComPtr<vst3::Steinberg::IPlugFrame>>,
        host: std::sync::Weak<super::Host>,
    ) -> Option<Self> {
        #[cfg(any(target_os = "windows", target_os = "macos"))]
        {
            if let Some(pacer) = Self::start_os_fallback(host.clone()) {
                return Some(pacer);
            }
            if let Some(frame) = frame {
                // SAFETY: `frame` is a retained `IPlugFrame` valid for this call.
                if let Some(run_loop) = unsafe { run_loop_of(frame.as_ptr().cast()) }
                    && let Some(timer) = RunLoopEditorTimer::bind(run_loop, host)
                {
                    return Some(Self::from_run_loop(timer));
                }
            }
            None
        }
        #[cfg(not(any(target_os = "windows", target_os = "macos")))]
        {
            if let Some(frame) = frame {
                // SAFETY: `frame` is a retained `IPlugFrame` valid for this call.
                if let Some(run_loop) = unsafe { run_loop_of(frame.as_ptr().cast()) }
                    && let Some(timer) = RunLoopEditorTimer::bind(run_loop, host.clone())
                {
                    return Some(Self::from_run_loop(timer));
                }
            }
            Self::start_os_fallback(host)
        }
    }

    #[cfg_attr(
        not(any(target_os = "windows", target_os = "macos")),
        allow(
            clippy::needless_pass_by_value,
            reason = "owned Weak<Host> is moved into OS fallback timers on Windows and macOS"
        )
    )]
    pub(super) fn start_os_fallback(host: std::sync::Weak<super::Host>) -> Option<Self> {
        #[cfg(target_os = "windows")]
        {
            windows::Win32EditorTimer::new(host).map(|t| Self(EditorTimerKind::Win32(t)))
        }
        #[cfg(target_os = "macos")]
        {
            macos::MacOsEditorTimer::new(host).map(|t| Self(EditorTimerKind::MacOs(t)))
        }
        #[cfg(not(any(target_os = "windows", target_os = "macos")))]
        {
            let _ = host;
            None
        }
    }

    pub(super) const fn is_host_run_loop(&self) -> bool {
        matches!(self.0, EditorTimerKind::RunLoop(_))
    }

    /// Reconcile `slot` with a newly installed `frame` while a native view is
    /// attached. Always unregisters and drops any existing `RunLoop` timer
    /// bound to the old frame (even when `frame` is `None` and OS fallback is
    /// unavailable) so detached frames are never retained past `setFrame`.
    pub(super) fn sync_slot_with_frame(
        slot: &std::sync::Mutex<Option<Self>>,
        attached: &std::sync::atomic::AtomicBool,
        frame: Option<&vst3::ComPtr<vst3::Steinberg::IPlugFrame>>,
        host: &std::sync::Arc<super::Host>,
    ) {
        use std::sync::PoisonError;
        use std::sync::atomic::Ordering;

        if !attached.load(Ordering::Acquire) {
            return;
        }
        let (old_run_loop, has_native_pacer) = {
            let mut guard = slot.lock().unwrap_or_else(PoisonError::into_inner);
            if guard.as_ref().is_some_and(Self::is_host_run_loop) {
                (guard.take(), false)
            } else {
                (None, guard.is_some())
            }
        };
        let had_run_loop = old_run_loop.is_some();
        drop(old_run_loop);

        if !attached.load(Ordering::Acquire) {
            return;
        }

        // On Windows and macOS, keep an active native VSync pacer instead of downgrading it to a
        // host `IRunLoop` timer when `setFrame` arrives later.
        #[cfg(any(target_os = "windows", target_os = "macos"))]
        if !had_run_loop && has_native_pacer {
            return;
        }
        #[cfg(not(any(target_os = "windows", target_os = "macos")))]
        let _ = has_native_pacer;

        let replacement = if had_run_loop {
            Self::start(frame, std::sync::Arc::downgrade(host))
        } else if let Some(f) = frame {
            // SAFETY: `f` is a retained `IPlugFrame` live for this call.
            unsafe { run_loop_of(f.as_ptr().cast()) }
                .and_then(|rl| RunLoopEditorTimer::bind(rl, std::sync::Arc::downgrade(host)))
                .map(Self::from_run_loop)
        } else {
            None
        };

        if let Some(new_timer) = replacement {
            let old = {
                let mut guard = slot.lock().unwrap_or_else(PoisonError::into_inner);
                if attached.load(Ordering::Acquire) {
                    guard.replace(new_timer)
                } else {
                    drop(guard);
                    drop(new_timer);
                    return;
                }
            };
            drop(old);
        }
    }

    /// Drop any host `IRunLoop` timer stored in `slot` (used on latched
    /// `clear_frame` so `setFrame(null)` never retains the host's `IPlugFrame`).
    #[cfg(any(target_os = "macos", target_os = "windows"))]
    pub(super) fn drop_host_run_loop(slot: &std::sync::Mutex<Option<Self>>) {
        use std::sync::PoisonError;
        let old = {
            let mut guard = slot.lock().unwrap_or_else(PoisonError::into_inner);
            if guard.as_ref().is_some_and(Self::is_host_run_loop) {
                guard.take()
            } else {
                None
            }
        };
        drop(old);
    }
}

#[cfg(target_os = "linux")]
pub(super) mod linux {
    use std::sync::Weak;

    use vst3::Steinberg::Linux::{
        IEventHandler, IEventHandlerTrait, IRunLoop, IRunLoopTrait, ITimerHandler,
        ITimerHandlerTrait,
    };
    use vst3::Steinberg::kResultOk;
    use vst3::{Class, ComPtr, ComWrapper};

    use super::super::Host;

    pub(in super::super) use super::run_loop_of;

    struct FdHandler {
        host: Weak<Host>,
        fd: libc::c_int,
        on_fd: fn(&Host),
    }

    impl Class for FdHandler {
        type Interfaces = (IEventHandler,);
    }

    impl IEventHandlerTrait for FdHandler {
        unsafe fn onFDIsSet(&self, _fd: vst3::Steinberg::Linux::FileDescriptor) {
            let mut value = 0u64;
            loop {
                // SAFETY: `self.fd` is the eventfd this handler owns (closed only in
                // `FdWake::drop`, after unregistering), and `value` is a writable 8-byte local, the
                // size eventfd reads require.
                let r = unsafe { libc::read(self.fd, (&raw mut value).cast(), 8) };
                if r >= 0
                    || std::io::Error::last_os_error().kind() != std::io::ErrorKind::Interrupted
                {
                    break;
                }
            }
            if let Some(host) = self.host.upgrade() {
                super::super::com_guard(&host.com_latch, "onFDIsSet", (), || (self.on_fd)(&host));
            }
        }
    }

    /// An eventfd registered with a host run loop. Any thread may
    /// `notify`; the run loop then calls `on_fd` on the UI thread.
    pub(in super::super) struct FdWake {
        run_loop: ComPtr<IRunLoop>,
        handler: ComPtr<IEventHandler>,
        fd: libc::c_int,
    }

    impl FdWake {
        pub fn bind(
            run_loop: ComPtr<IRunLoop>,
            host: Weak<Host>,
            on_fd: fn(&Host),
        ) -> Option<Self> {
            // SAFETY: `eventfd` takes no pointers; the result is checked before use.
            let fd = unsafe { libc::eventfd(0, libc::EFD_NONBLOCK | libc::EFD_CLOEXEC) };
            if fd < 0 {
                return None;
            }
            let handler =
                ComWrapper::new(FdHandler { host, fd, on_fd }).to_com_ptr::<IEventHandler>()?;
            // SAFETY: `run_loop` and `handler` are retained `ComPtr`s and `fd` is the eventfd just
            // created; the run loop keeps its own reference to the handler.
            if unsafe { run_loop.registerEventHandler(handler.as_ptr(), fd) } != kResultOk {
                // SAFETY: Registration failed, so nothing else refers to `fd`; it is closed exactly
                // once here.
                unsafe { libc::close(fd) };
                return None;
            }
            Some(Self {
                run_loop,
                handler,
                fd,
            })
        }

        /// Wake the UI thread. A full counter (EAGAIN) means a wake is
        /// already pending, which is just as good.
        pub fn notify(&self) {
            Self::notify_fd(self.fd);
        }

        pub fn fd(&self) -> libc::c_int {
            self.fd
        }

        pub fn notify_fd(fd: libc::c_int) {
            let one = 1u64;
            loop {
                // SAFETY: `one` is a readable 8-byte local, as eventfd writes require. A stale or
                // `-1` fd only makes `write` fail with `EBADF`, which ends the loop.
                let r = unsafe { libc::write(fd, (&raw const one).cast(), 8) };
                if r >= 0
                    || std::io::Error::last_os_error().kind() != std::io::ErrorKind::Interrupted
                {
                    break;
                }
            }
        }
    }

    impl Drop for FdWake {
        fn drop(&mut self) {
            // SAFETY: `run_loop` and `handler` are the retained pointers registered in `bind`. The
            // handler is unregistered before `fd` is closed, so the run loop never polls a closed
            // (or reused) fd, and `fd` is closed exactly once.
            unsafe {
                self.run_loop.unregisterEventHandler(self.handler.as_ptr());
                libc::close(self.fd);
            }
        }
    }

    struct TimerHandler {
        host: Weak<Host>,
    }

    impl Class for TimerHandler {
        type Interfaces = (ITimerHandler,);
    }

    impl ITimerHandlerTrait for TimerHandler {
        unsafe fn onTimer(&self) {
            if let Some(host) = self.host.upgrade() {
                super::super::com_guard(&host.com_latch, "onTimer", (), || host.on_ui_tick());
            }
        }
    }

    /// The UI-thread timer, registered while a plug frame is bound.
    pub(in super::super) struct TimerWake {
        run_loop: ComPtr<IRunLoop>,
        handler: ComPtr<ITimerHandler>,
    }

    impl TimerWake {
        pub fn bind(run_loop: ComPtr<IRunLoop>, host: Weak<Host>) -> Option<Self> {
            let handler = ComWrapper::new(TimerHandler { host }).to_com_ptr::<ITimerHandler>()?;
            let ms = u64::from(super::RESTART_TIMER_MS);
            // SAFETY: `run_loop` and `handler` are retained `ComPtr`s; the run loop takes its own
            // reference to the handler.
            if unsafe { run_loop.registerTimer(handler.as_ptr(), ms) } != kResultOk {
                return None;
            }
            Some(Self { run_loop, handler })
        }
    }

    impl Drop for TimerWake {
        fn drop(&mut self) {
            // SAFETY: The same retained run loop and handler registered in `bind`.
            unsafe { self.run_loop.unregisterTimer(self.handler.as_ptr()) };
        }
    }
}

#[cfg(target_os = "macos")]
pub(super) mod macos {
    use std::ffi::{c_int, c_void};

    #[repr(C)]
    struct Opaque([u8; 0]);

    unsafe extern "C" {
        static _dispatch_source_type_data_or: Opaque;
        static _dispatch_main_q: Opaque;
        fn dispatch_source_create(
            kind: *const Opaque,
            handle: usize,
            mask: usize,
            queue: *const Opaque,
        ) -> *mut c_void;
        fn dispatch_set_context(object: *mut c_void, context: *mut c_void);
        fn dispatch_source_set_event_handler_f(
            source: *mut c_void,
            handler: unsafe extern "C" fn(*mut c_void),
        );
        fn dispatch_source_set_cancel_handler_f(
            source: *mut c_void,
            handler: unsafe extern "C" fn(*mut c_void),
        );
        fn dispatch_resume(object: *mut c_void);
        fn dispatch_source_merge_data(source: *mut c_void, value: usize);
        fn dispatch_source_cancel(source: *mut c_void);
        fn dispatch_release(object: *mut c_void);
        fn pthread_main_np() -> c_int;
    }

    /// A main-queue `DATA_OR` source. `signal` is lock- and allocation-free,
    /// so the audio thread may call it.
    pub(in super::super) struct MainQueueWake(*mut c_void);

    // SAFETY: libdispatch objects are thread-safe.
    unsafe impl Send for MainQueueWake {}
    // SAFETY: Every libdispatch entry point used on the source (`merge_data`, `cancel`, `release`)
    // is documented thread-safe.
    unsafe impl Sync for MainQueueWake {}

    impl MainQueueWake {
        /// `handler(context)` runs on the main queue after each `signal`;
        /// `release(context)` runs once after the source is cancelled and
        /// every `handler` run has returned.
        pub fn new(
            context: *mut c_void,
            handler: unsafe extern "C" fn(*mut c_void),
            release: unsafe extern "C" fn(*mut c_void),
        ) -> Option<Self> {
            // SAFETY: The source is created on the main queue from the exported `DATA_OR` type and
            // checked for null. `context` is stored as an opaque word and only handed back to
            // `handler`, which the caller chose for it. The source is resumed before it is wrapped,
            // so `Drop` may release it.
            unsafe {
                let source = dispatch_source_create(
                    &raw const _dispatch_source_type_data_or,
                    0,
                    0,
                    &raw const _dispatch_main_q,
                );
                if source.is_null() {
                    return None;
                }
                dispatch_set_context(source, context);
                dispatch_source_set_event_handler_f(source, handler);
                dispatch_source_set_cancel_handler_f(source, release);
                dispatch_resume(source);
                Some(Self(source))
            }
        }

        pub fn signal(&self) {
            // SAFETY: `self.0` is the live source created in `new` and released only in `Drop`;
            // `merge_data` is thread-safe and allocation-free.
            unsafe { dispatch_source_merge_data(self.0, 1) };
        }
    }

    impl Drop for MainQueueWake {
        fn drop(&mut self) {
            // A handler already running keeps the source alive; the cancel
            // handler releases the context only after it returns.
            // SAFETY: `self.0` is the resumed source from `new`. It is cancelled, so no new handler
            // runs, then our only reference is released exactly once.
            unsafe {
                dispatch_source_cancel(self.0);
                dispatch_release(self.0);
            }
        }
    }

    pub(in super::super) fn on_main_thread() -> bool {
        // SAFETY: `pthread_main_np` takes no arguments and only reads thread state.
        unsafe { pthread_main_np() != 0 }
    }

    /// macOS 3-tier native `VSync` editor pacer (`CADisplayLink` / `CVDisplayLink` / `10 ms` `CFRunLoopTimer`).
    pub(super) struct MacOsEditorTimer(
        #[allow(dead_code)] moose_core::macos_pacer::MacOsEditorPacer,
    );

    impl MacOsEditorTimer {
        pub(super) fn new(host: std::sync::Weak<super::super::Host>) -> Option<Self> {
            // SAFETY: Called on the host UI/main thread; `ns_view` is `None`.
            let pacer = unsafe {
                moose_core::macos_pacer::MacOsEditorPacer::start(None, move || {
                    if let Some(host) = host.upgrade() {
                        super::super::com_guard(&host.com_latch, "macosEditorTimer", (), || {
                            host.backend().gui_on_timer();
                        });
                    }
                })
            }?;
            Some(Self(pacer))
        }
    }
}

#[cfg(target_os = "windows")]
pub(super) mod windows {
    use std::ffi::c_void;
    use std::sync::OnceLock;
    use std::sync::atomic::{AtomicU8, Ordering};

    const HWND_MESSAGE: *mut c_void = (-3isize) as *mut c_void;
    const WM_CLOSE: u32 = 0x0010;
    const WM_MOOSE_WAKE: u32 = 0x8001; // WM_APP + 1
    const GWLP_USERDATA: i32 = -21;
    const SMTO_ABORTIFHUNG: u32 = 0x0002;
    const DROP_CLOSE_TIMEOUT_MS: u32 = 500;
    const GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS: u32 = 0x0000_0004;

    const WAKE_IDLE: u8 = 0;
    const WAKE_POSTING: u8 = 1;
    const WAKE_RETRY: u8 = 3;

    type WndProc = unsafe extern "system" fn(*mut c_void, u32, usize, isize) -> isize;

    #[repr(C)]
    struct WndClassExW {
        cb_size: u32,
        style: u32,
        lpfn_wnd_proc: Option<WndProc>,
        cb_cls_extra: i32,
        cb_wnd_extra: i32,
        h_instance: *mut c_void,
        h_icon: *mut c_void,
        h_cursor: *mut c_void,
        hbr_background: *mut c_void,
        lpsz_menu_name: *const u16,
        lpsz_class_name: *const u16,
        h_icon_sm: *mut c_void,
    }

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn FreeLibrary(module: *mut c_void) -> i32;
        fn GetModuleHandleExW(
            flags: u32,
            module_name: *const c_void,
            module: *mut *mut c_void,
        ) -> i32;
    }

    #[link(name = "user32")]
    unsafe extern "system" {
        fn UnregisterClassW(name: *const u16, instance: *mut c_void) -> i32;
        fn RegisterClassExW(wc: *const WndClassExW) -> u16;
        fn CreateWindowExW(
            ex_style: u32,
            class_name: *const u16,
            window_name: *const u16,
            style: u32,
            x: i32,
            y: i32,
            width: i32,
            height: i32,
            parent: *mut c_void,
            menu: *mut c_void,
            instance: *mut c_void,
            param: *mut c_void,
        ) -> *mut c_void;
        fn DestroyWindow(hwnd: *mut c_void) -> i32;
        fn PostMessageW(hwnd: *mut c_void, msg: u32, wparam: usize, lparam: isize) -> i32;
        fn SendMessageTimeoutW(
            hwnd: *mut c_void,
            msg: u32,
            wparam: usize,
            lparam: isize,
            flags: u32,
            timeout: u32,
            result: *mut usize,
        ) -> isize;
        fn DefWindowProcW(hwnd: *mut c_void, msg: u32, wparam: usize, lparam: isize) -> isize;
        fn SetWindowLongPtrW(hwnd: *mut c_void, index: i32, new_long: isize) -> isize;
        fn GetWindowLongPtrW(hwnd: *mut c_void, index: i32) -> isize;
    }

    static CLASS_NAME: [u16; 19] = [
        b'M' as u16,
        b'o' as u16,
        b'o' as u16,
        b's' as u16,
        b'e' as u16,
        b'V' as u16,
        b's' as u16,
        b't' as u16,
        b'3' as u16,
        b'W' as u16,
        b'a' as u16,
        b'k' as u16,
        b'e' as u16,
        b'W' as u16,
        b'i' as u16,
        b'n' as u16,
        b'd' as u16,
        b'w' as u16,
        0,
    ];

    static HANDLER: OnceLock<fn(*mut c_void)> = OnceLock::new();
    static CLASS_USERS: std::sync::Mutex<usize> = std::sync::Mutex::new(0);

    unsafe extern "system" fn wnd_proc(
        hwnd: *mut c_void,
        msg: u32,
        wparam: usize,
        lparam: isize,
    ) -> isize {
        if msg == WM_MOOSE_WAKE {
            // SAFETY: `hwnd` is the window this procedure was called for; reading its user data has
            // no other preconditions.
            let ctx = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } as *mut c_void;
            if !ctx.is_null()
                && let Some(handler) = HANDLER.get()
            {
                handler(ctx);
            }
            return 0;
        }
        if msg == WM_CLOSE {
            // SAFETY: `WM_CLOSE` is delivered on the window's owning thread (via
            // `SendMessageTimeoutW` from `Drop`), the only thread that may destroy it.
            return unsafe { DestroyWindow(hwnd) } as isize;
        }
        // SAFETY: Forwards the unchanged message for the window it was sent to.
        unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
    }

    fn retain_module() -> *mut c_void {
        let mut hmod = std::ptr::null_mut();
        // SAFETY: `wnd_proc` is an address inside this module and `hmod` is a writable local.
        // Without `UNCHANGED_REFCOUNT` the call takes a module reference, released later through
        // `FreeLibrary`.
        unsafe {
            GetModuleHandleExW(
                GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS,
                wnd_proc as *const c_void,
                &raw mut hmod,
            );
        }
        hmod
    }

    fn acquire_class(hinst: *mut c_void) -> bool {
        let mut users = CLASS_USERS
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if *users == 0 {
            let wc = WndClassExW {
                cb_size: u32::try_from(std::mem::size_of::<WndClassExW>()).unwrap_or(0),
                style: 0,
                lpfn_wnd_proc: Some(wnd_proc),
                cb_cls_extra: 0,
                cb_wnd_extra: 0,
                h_instance: hinst,
                h_icon: std::ptr::null_mut(),
                h_cursor: std::ptr::null_mut(),
                hbr_background: std::ptr::null_mut(),
                lpsz_menu_name: std::ptr::null(),
                lpsz_class_name: CLASS_NAME.as_ptr(),
                h_icon_sm: std::ptr::null_mut(),
            };
            // SAFETY: `wc` is a fully initialised `WNDCLASSEXW` with its own size. `CLASS_NAME` is
            // a static NUL-terminated UTF-16 string, and `hinst` is the module holding `wnd_proc`.
            if unsafe { RegisterClassExW(&raw const wc) } == 0 {
                return false;
            }
        }
        *users += 1;
        true
    }

    fn release_class_and_module(hinst: *mut c_void) {
        let mut users = CLASS_USERS
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        *users -= 1;
        // SAFETY: The last user is gone, so no window of this class remains; `CLASS_NAME` and
        // `hinst` match the registration.
        if *users == 0 && unsafe { UnregisterClassW(CLASS_NAME.as_ptr(), hinst) } == 0 {
            // The class still refers to wnd_proc. Pin this registration.
            *users = 1;
            return;
        }
        drop(users);
        // SAFETY: Releases the module reference taken by this user's `retain_module` exactly once,
        // after the class no longer needs `wnd_proc`.
        unsafe { FreeLibrary(hinst) };
    }

    /// Event-driven Win32 message-only window (`HWND_MESSAGE`) wake.
    ///
    /// Replaces periodic `SetTimer` polling: `signal` coalesces bursts via an
    /// atomic flag and posts a single `WM_MOOSE_WAKE` directly to the host UI
    /// thread's message queue (zero polling, allocation-free).
    pub(in super::super) struct MessageWake {
        hwnd: *mut c_void,
        module: *mut c_void,
        pub thread: std::thread::ThreadId,
        state: AtomicU8,
    }

    // SAFETY: `PostMessageW` and `SendMessageTimeoutW` are thread-safe per
    // Win32; `DestroyWindow` runs on the owning thread (directly when dropped
    // on it, or synchronously via `SendMessageTimeoutW(..., WM_CLOSE, ...)`).
    unsafe impl Send for MessageWake {}
    // SAFETY: `signal` is the only `&self` method that touches Win32, through the thread-safe
    // `PostMessageW`; the coalescing state is atomic.
    unsafe impl Sync for MessageWake {}

    impl MessageWake {
        pub fn new(ctx: *mut c_void, handler: fn(*mut c_void)) -> Option<Self> {
            let _ = HANDLER.set(handler);
            let hinst = retain_module();
            if hinst.is_null() {
                return None;
            }
            if !acquire_class(hinst) {
                // SAFETY: Class registration failed, so this releases the module reference
                // `retain_module` just took, exactly once.
                unsafe { FreeLibrary(hinst) };
                return None;
            }
            // SAFETY: The class was registered for `hinst` just above, `CLASS_NAME` is static and
            // NUL-terminated, and every other pointer argument is null as allowed for a
            // message-only (`HWND_MESSAGE`) window.
            let hwnd = unsafe {
                CreateWindowExW(
                    0,
                    CLASS_NAME.as_ptr(),
                    std::ptr::null(),
                    0,
                    0,
                    0,
                    0,
                    0,
                    HWND_MESSAGE,
                    std::ptr::null_mut(),
                    hinst,
                    std::ptr::null_mut(),
                )
            };
            if hwnd.is_null() {
                release_class_and_module(hinst);
                return None;
            }
            // SAFETY: `hwnd` was just created by this thread; the user data word only stores the
            // caller's opaque context.
            unsafe { SetWindowLongPtrW(hwnd, GWLP_USERDATA, ctx as isize) };
            Some(Self {
                hwnd,
                module: hinst,
                thread: std::thread::current().id(),
                state: AtomicU8::new(WAKE_IDLE),
            })
        }

        /// Post a coalesced `WM_MOOSE_WAKE` to the UI thread.
        ///
        /// Returns `true` when `PostMessageW` succeeded or a wake is already in
        /// flight, and `false` if `PostMessageW` failed (e.g. a momentarily
        /// full thread message queue).
        pub fn signal(&self) -> bool {
            loop {
                match self.state.load(Ordering::Acquire) {
                    WAKE_IDLE => {
                        if self
                            .state
                            .compare_exchange(
                                WAKE_IDLE,
                                WAKE_POSTING,
                                Ordering::AcqRel,
                                Ordering::Acquire,
                            )
                            .is_err()
                        {
                            continue;
                        }
                        // SAFETY: `self.hwnd` stays valid until `Drop`, and `PostMessageW` is
                        // callable from any thread. A window already destroyed only makes the post
                        // fail.
                        let posted = unsafe { PostMessageW(self.hwnd, WM_MOOSE_WAKE, 0, 0) } != 0;
                        if posted {
                            // The UI may already have cleared this attempt and started
                            // another. Only the UI may clear a successful post.
                            return true;
                        }
                        // `PostMessageW` failed (queue full / closing): restore
                        // `WAKE_IDLE` so future signals can retry instead of
                        // wedging on `pending=true`.
                        let prev = self.state.swap(WAKE_IDLE, Ordering::AcqRel);
                        if prev != WAKE_RETRY {
                            return false;
                        }
                    }
                    WAKE_POSTING => {
                        if self
                            .state
                            .compare_exchange(
                                WAKE_POSTING,
                                WAKE_RETRY,
                                Ordering::AcqRel,
                                Ordering::Acquire,
                            )
                            .is_err()
                        {
                            continue;
                        }
                        return true;
                    }
                    _ => return true,
                }
            }
        }

        pub fn clear_pending(&self) {
            self.state.store(WAKE_IDLE, Ordering::Release);
        }
    }

    impl Drop for MessageWake {
        fn drop(&mut self) {
            // SAFETY: `self.hwnd` is still live. Clearing the user data first means a wake still
            // queued sees null and skips the handler.
            unsafe { SetWindowLongPtrW(self.hwnd, GWLP_USERDATA, 0) };
            let destroyed = if std::thread::current().id() == self.thread {
                // SAFETY: This is the window's owning thread, so it may destroy it directly.
                unsafe { DestroyWindow(self.hwnd) != 0 }
            } else {
                // Synchronously dispatch `WM_CLOSE` to the owner thread (bounded
                // by `DROP_CLOSE_TIMEOUT_MS`). Check both dispatch and destruction.
                let mut result = 0usize;
                // SAFETY: `SendMessageTimeoutW` is thread-safe and runs `WM_CLOSE` (hence
                // `DestroyWindow`) on the owning thread. `result` is a writable local.
                unsafe {
                    SendMessageTimeoutW(
                        self.hwnd,
                        WM_CLOSE,
                        0,
                        0,
                        SMTO_ABORTIFHUNG,
                        DROP_CLOSE_TIMEOUT_MS,
                        &raw mut result,
                    ) != 0
                        && result != 0
                }
            };
            // On timeout or destruction failure a window may still dispatch
            // wnd_proc. Keep its module reference for the process lifetime.
            if destroyed {
                release_class_and_module(self.module);
            }
        }
    }

    /// Windows DWM `VBlank` editor pacer (with automatic `10 ms` `SetTimer` fallback).
    pub(super) struct Win32EditorTimer(
        #[allow(dead_code)] moose_core::win32_pacer::Win32EditorPacer,
    );

    impl Win32EditorTimer {
        pub(super) fn new(host: std::sync::Weak<super::super::Host>) -> Option<Self> {
            let pacer = moose_core::win32_pacer::Win32EditorPacer::start(move || {
                if let Some(host) = host.upgrade() {
                    super::super::com_guard(&host.com_latch, "win32EditorTimer", (), || {
                        host.backend().gui_on_timer();
                    });
                }
            })?;
            Some(Self(pacer))
        }
    }
}

#[cfg(test)]
mod editor_timer_tests {
    use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
    use std::sync::{Arc, Mutex};

    use vst3::Steinberg::Linux::{
        FileDescriptor, IEventHandler, IRunLoop, IRunLoopTrait, ITimerHandler, ITimerHandlerTrait,
        TimerInterval,
    };
    use vst3::Steinberg::{kResultFalse, kResultOk, tresult};
    use vst3::{Class, ComWrapper};

    use super::{EDITOR_TIMER_MS, RunLoopEditorTimer};
    use crate::backend::{PluginDescriptor, Vst3Backend, Vst3FactoryBackend};
    use crate::com::Registration;
    use crate::com::component::Host;

    struct TimerCountingBackend {
        ticks: Arc<AtomicUsize>,
    }

    impl Vst3Backend for TimerCountingBackend {
        fn gui_on_timer(&self) {
            self.ticks.fetch_add(1, Ordering::SeqCst);
        }
    }

    struct TestFactory {
        ticks: Arc<AtomicUsize>,
    }

    impl Vst3FactoryBackend for TestFactory {
        fn create(&self, _host: &moose_core::info::HostIdentity) -> Option<Box<dyn Vst3Backend>> {
            Some(Box::new(TimerCountingBackend {
                ticks: Arc::clone(&self.ticks),
            }))
        }

        fn layout_bus_channels(&self, _layout: u32, _is_output: bool, _bus: u32) -> u32 {
            0
        }
    }

    struct FakeRunLoop {
        allow_register: AtomicBool,
        registered_ms: AtomicU64,
        handler: Mutex<Option<usize>>,
        unregistered: AtomicUsize,
    }

    impl FakeRunLoop {
        fn new(allow_register: bool) -> Self {
            Self {
                allow_register: AtomicBool::new(allow_register),
                registered_ms: AtomicU64::new(0),
                handler: Mutex::new(None),
                unregistered: AtomicUsize::new(0),
            }
        }

        fn fire(&self) {
            let ptr = *self.handler.lock().unwrap();
            if let Some(addr) = ptr {
                // SAFETY: The handler stays registered (and alive inside `RunLoopEditorTimer`)
                // while stored in `self.handler`.
                unsafe {
                    if let Some(handler) = vst3::ComRef::from_raw(addr as *mut ITimerHandler) {
                        handler.onTimer();
                    }
                }
            }
        }
    }

    impl Class for FakeRunLoop {
        type Interfaces = (IRunLoop,);
    }

    impl IRunLoopTrait for FakeRunLoop {
        unsafe fn registerEventHandler(
            &self,
            _handler: *mut IEventHandler,
            _fd: FileDescriptor,
        ) -> tresult {
            kResultFalse
        }

        unsafe fn unregisterEventHandler(&self, _handler: *mut IEventHandler) -> tresult {
            kResultFalse
        }

        unsafe fn registerTimer(
            &self,
            handler: *mut ITimerHandler,
            milliseconds: TimerInterval,
        ) -> tresult {
            if !self.allow_register.load(Ordering::SeqCst) || handler.is_null() {
                return kResultFalse;
            }
            self.registered_ms.store(milliseconds, Ordering::SeqCst);
            *self.handler.lock().unwrap() = Some(handler as usize);
            kResultOk
        }

        unsafe fn unregisterTimer(&self, handler: *mut ITimerHandler) -> tresult {
            let mut slot = self.handler.lock().unwrap();
            if *slot == Some(handler as usize) {
                *slot = None;
                self.unregistered.fetch_add(1, Ordering::SeqCst);
                kResultOk
            } else {
                kResultFalse
            }
        }
    }

    #[test]
    fn run_loop_editor_timer_registers_pumps_and_unregisters_cleanly() {
        let ticks = Arc::new(AtomicUsize::new(0));
        let reg: &'static Registration = Box::leak(Box::new(Registration {
            desc: PluginDescriptor::default(),
            factory: Box::new(TestFactory {
                ticks: Arc::clone(&ticks),
            }),
            params: Vec::new(),
        }));
        let host = Host::new(reg, None, None).expect("host");

        // Refusing host run loop returns None without leaking.
        let refusing = ComWrapper::new(FakeRunLoop::new(false));
        let refusing_ptr = refusing.to_com_ptr::<IRunLoop>().expect("com ptr");
        assert!(RunLoopEditorTimer::bind(refusing_ptr, Arc::downgrade(&host)).is_none());

        // Accepting host run loop registers at 10 ms, pumps gui_on_timer, and unregisters on Drop.
        let run_loop = ComWrapper::new(FakeRunLoop::new(true));
        let rl_ptr = run_loop.to_com_ptr::<IRunLoop>().expect("com ptr");
        let timer =
            RunLoopEditorTimer::bind(rl_ptr, Arc::downgrade(&host)).expect("bind should succeed");
        assert_eq!(
            run_loop.registered_ms.load(Ordering::SeqCst),
            EDITOR_TIMER_MS
        );
        assert_eq!(EDITOR_TIMER_MS, 10);

        run_loop.fire();
        run_loop.fire();
        assert_eq!(
            ticks.load(Ordering::SeqCst),
            2,
            "IRunLoop timer must pump gui_on_timer"
        );

        drop(timer);
        assert_eq!(
            run_loop.unregistered.load(Ordering::SeqCst),
            1,
            "dropping RunLoopEditorTimer must unregister from IRunLoop"
        );
        run_loop.fire();
        assert_eq!(
            ticks.load(Ordering::SeqCst),
            2,
            "ticks must stop after drop"
        );
    }

    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    struct FakePlugFrame {
        run_loop: FakeRunLoop,
    }

    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    impl FakePlugFrame {
        fn with_run_loop() -> Self {
            Self {
                run_loop: FakeRunLoop::new(true),
            }
        }
    }

    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    impl Class for FakePlugFrame {
        type Interfaces = (vst3::Steinberg::IPlugFrame, IRunLoop);
    }

    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    impl vst3::Steinberg::IPlugFrameTrait for FakePlugFrame {
        unsafe fn resizeView(
            &self,
            _view: *mut vst3::Steinberg::IPlugView,
            _new_size: *mut vst3::Steinberg::ViewRect,
        ) -> tresult {
            kResultOk
        }
    }

    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    impl IRunLoopTrait for FakePlugFrame {
        unsafe fn registerEventHandler(
            &self,
            handler: *mut IEventHandler,
            fd: FileDescriptor,
        ) -> tresult {
            // SAFETY: Forwards to the inner test `FakeRunLoop`.
            unsafe { self.run_loop.registerEventHandler(handler, fd) }
        }

        unsafe fn unregisterEventHandler(&self, handler: *mut IEventHandler) -> tresult {
            // SAFETY: Forwards to the inner test `FakeRunLoop`.
            unsafe { self.run_loop.unregisterEventHandler(handler) }
        }

        unsafe fn registerTimer(
            &self,
            handler: *mut ITimerHandler,
            milliseconds: TimerInterval,
        ) -> tresult {
            // SAFETY: Forwards to the inner test `FakeRunLoop`.
            unsafe { self.run_loop.registerTimer(handler, milliseconds) }
        }

        unsafe fn unregisterTimer(&self, handler: *mut ITimerHandler) -> tresult {
            // SAFETY: Forwards to the inner test `FakeRunLoop`.
            unsafe { self.run_loop.unregisterTimer(handler) }
        }
    }

    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    struct PlainPlugFrame;

    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    impl Class for PlainPlugFrame {
        type Interfaces = (vst3::Steinberg::IPlugFrame,);
    }

    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    impl vst3::Steinberg::IPlugFrameTrait for PlainPlugFrame {
        unsafe fn resizeView(
            &self,
            _view: *mut vst3::Steinberg::IPlugView,
            _new_size: *mut vst3::Steinberg::ViewRect,
        ) -> tresult {
            kResultOk
        }
    }

    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    #[test]
    fn sync_slot_with_frame_rebinds_across_frame_swap_and_releases_on_none() {
        use super::EditorTimer;
        use vst3::Steinberg::IPlugFrame;

        let ticks = Arc::new(AtomicUsize::new(0));
        let reg: &'static Registration = Box::leak(Box::new(Registration {
            desc: PluginDescriptor::default(),
            factory: Box::new(TestFactory {
                ticks: Arc::clone(&ticks),
            }),
            params: Vec::new(),
        }));
        let host = Host::new(reg, None, None).expect("host");
        let attached = AtomicBool::new(true);

        let frame_a = ComWrapper::new(FakePlugFrame::with_run_loop());
        let frame_b = ComWrapper::new(FakePlugFrame::with_run_loop());
        let frame_plain = ComWrapper::new(PlainPlugFrame);

        let ptr_a = frame_a.to_com_ptr::<IPlugFrame>().expect("frame_a");
        let ptr_b = frame_b.to_com_ptr::<IPlugFrame>().expect("frame_b");
        let ptr_plain = frame_plain.to_com_ptr::<IPlugFrame>().expect("frame_plain");

        // Initial bind on frame_a.
        let slot = Mutex::new(EditorTimer::start(Some(&ptr_a), Arc::downgrade(&host)));
        assert!(
            slot.lock()
                .unwrap()
                .as_ref()
                .is_some_and(EditorTimer::is_host_run_loop)
        );
        frame_a.run_loop.fire();
        assert_eq!(ticks.load(Ordering::SeqCst), 1);

        // Swapping frame_a -> frame_b must unregister frame_a and bind frame_b.
        EditorTimer::sync_slot_with_frame(&slot, &attached, Some(&ptr_b), &host);
        assert_eq!(
            frame_a.run_loop.unregistered.load(Ordering::SeqCst),
            1,
            "old frame_a IRunLoop must be unregistered on frame swap"
        );
        assert!(
            slot.lock()
                .unwrap()
                .as_ref()
                .is_some_and(EditorTimer::is_host_run_loop)
        );
        frame_a.run_loop.fire();
        assert_eq!(
            ticks.load(Ordering::SeqCst),
            1,
            "detached frame_a must no longer pump"
        );
        frame_b.run_loop.fire();
        assert_eq!(
            ticks.load(Ordering::SeqCst),
            2,
            "new frame_b must pump gui_on_timer"
        );

        // Swapping frame_b -> frame without IRunLoop must unregister frame_b cleanly.
        EditorTimer::sync_slot_with_frame(&slot, &attached, Some(&ptr_plain), &host);
        assert_eq!(
            frame_b.run_loop.unregistered.load(Ordering::SeqCst),
            1,
            "frame_b IRunLoop must be unregistered when replaced by a frame without IRunLoop"
        );

        // Upgrading back from plain frame -> frame_a rebinds frame_a.
        EditorTimer::sync_slot_with_frame(&slot, &attached, Some(&ptr_a), &host);
        assert!(
            slot.lock()
                .unwrap()
                .as_ref()
                .is_some_and(EditorTimer::is_host_run_loop)
        );
        frame_a.run_loop.fire();
        assert_eq!(ticks.load(Ordering::SeqCst), 3);

        // setFrame(None) must ALWAYS unregister & drop the IRunLoop timer even when OS fallback
        // returns None (preventing stale retained ComPtr<IRunLoop>).
        EditorTimer::sync_slot_with_frame(&slot, &attached, None, &host);
        assert_eq!(
            frame_a.run_loop.unregistered.load(Ordering::SeqCst),
            2,
            "setFrame(None) must unregister frame_a IRunLoop"
        );
        #[cfg(not(any(target_os = "macos", target_os = "windows")))]
        assert!(
            slot.lock().unwrap().is_none(),
            "slot must be cleared when setFrame(None) has no OS fallback"
        );
    }
}
