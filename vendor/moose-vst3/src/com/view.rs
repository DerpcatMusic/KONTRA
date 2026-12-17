//! `IPlugView` + `IPlugViewContentScaleSupport` + `IParameterFinder`.
//!
//! The view keeps its instance alive (an `Arc<Host>`), like the SDK's
//! `EditorView`, so editor callbacks stay valid after the host drops its
//! component interfaces.

use std::ffi::{CStr, c_void};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use moose_core::{HostKeyEvent, HostKeyModifiers, HostVirtualKey};
use vst3::Steinberg::IPlugViewContentScaleSupport_::ScaleFactor;
use vst3::Steinberg::Vst::{IParameterFinder, IParameterFinderTrait, ParamID};
use vst3::Steinberg::*;
use vst3::{Class, ComPtr, ComWrapper};

use super::component::Host;
use super::{com_guard, com_teardown, retain};

pub(super) struct View {
    host: Arc<Host>,
    /// This view's own interface pointer, for identity and `resizeView`.
    id: AtomicUsize,
    frame: Mutex<Option<ComPtr<IPlugFrame>>>,
    #[cfg(target_os = "linux")]
    wayland: Mutex<WaylandState>,
    #[cfg(target_os = "linux")]
    wayland_attached: AtomicBool,
    #[cfg(any(target_os = "macos", target_os = "windows"))]
    editor_timer: Mutex<Option<super::wake::EditorTimer>>,
    /// Whether this view is currently attached (`attached` succeeded and `removed` has not run).
    attached: AtomicBool,
}

#[cfg(target_os = "linux")]
enum WaylandState {
    Detached,
    Attaching,
    Attached(WaylandEmbed),
}

#[cfg(target_os = "linux")]
struct WaylandEmbed {
    hooks: super::wayland::LoopHooks,
    wayland_frame: Option<ComPtr<IWaylandFrame>>,
    connection: super::wayland::Connection,
}

#[cfg(target_os = "linux")]
impl WaylandEmbed {
    #[allow(dead_code, reason = "used by Wayland popup parenting and unit tests")]
    fn parent_surface(&self) -> Option<*mut c_void> {
        super::wayland::parent_xdg_surface(self.wayland_frame.as_ref(), self.connection.display())
    }

    #[allow(dead_code, reason = "used by Wayland popup parenting and unit tests")]
    fn parent_toplevel(&self) -> Option<*mut c_void> {
        super::wayland::parent_xdg_toplevel(self.wayland_frame.as_ref(), self.connection.display())
    }
}

impl Class for View {
    type Interfaces = (IPlugView, IPlugViewContentScaleSupport, IParameterFinder);
}

fn platform_type() -> Option<&'static CStr> {
    let t = if cfg!(target_os = "macos") {
        kPlatformTypeNSView
    } else if cfg!(target_os = "windows") {
        kPlatformTypeHWND
    } else if cfg!(target_os = "linux") {
        kPlatformTypeX11EmbedWindowID
    } else {
        return None;
    };
    // SAFETY: The `kPlatformType*` constants are static NUL-terminated strings from the SDK
    // bindings.
    Some(unsafe { CStr::from_ptr(t) })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Platform {
    Native,
    #[cfg(target_os = "linux")]
    Wayland,
}

fn platform(kind: FIDString) -> Option<Platform> {
    if kind.is_null() {
        return None;
    }
    // SAFETY: `kind` is non-null (checked above) and, per the VST3 contract, a NUL-terminated
    // `FIDString` live for this call. The borrow does not outlive it.
    let kind = unsafe { CStr::from_ptr(kind) };
    if platform_type().is_some_and(|t| kind == t) {
        return Some(Platform::Native);
    }
    #[cfg(target_os = "linux")]
    // SAFETY: `kPlatformTypeWaylandSurfaceID` is a static NUL-terminated string from the SDK
    // bindings.
    if kind == unsafe { CStr::from_ptr(kPlatformTypeWaylandSurfaceID) } {
        return Some(Platform::Wayland);
    }
    None
}

impl View {
    /// A new view for `host`, or null when the plugin has no editor.
    pub(super) fn create(host: &Arc<Host>) -> *mut IPlugView {
        if !host.backend().gui_has_editor() {
            return std::ptr::null_mut();
        }
        let wrapper = ComWrapper::new(View {
            host: host.clone(),
            id: AtomicUsize::new(0),
            frame: Mutex::new(None),
            #[cfg(target_os = "linux")]
            wayland: Mutex::new(WaylandState::Detached),
            #[cfg(target_os = "linux")]
            wayland_attached: AtomicBool::new(false),
            #[cfg(any(target_os = "macos", target_os = "windows"))]
            editor_timer: Mutex::new(None),
            attached: AtomicBool::new(false),
        });
        let Some(ptr) = wrapper.to_com_ptr::<IPlugView>() else {
            return std::ptr::null_mut();
        };
        wrapper.id.store(ptr.as_ptr() as usize, Ordering::Relaxed);
        host.set_current_view(ptr.as_ptr() as usize, ptr.as_ptr());
        // SAFETY: `None` carries no pointer.
        #[cfg(target_os = "linux")]
        unsafe {
            host.update_run_loop_registration(None);
        }
        ptr.into_raw()
    }

    fn id(&self) -> usize {
        self.id.load(Ordering::Relaxed)
    }

    #[cfg(target_os = "linux")]
    fn supports_wayland(&self) -> bool {
        self.host.backend().gui_supports_wayland()
    }

    #[cfg(target_os = "linux")]
    fn attach_wayland(&self, parent: *mut c_void) -> bool {
        use super::wayland::{Connection, LoopHooks, resolve_parent_surface, wayland_frame_of};

        struct AttachGuard<'a> {
            view: &'a View,
            committed: bool,
        }
        impl Drop for AttachGuard<'_> {
            fn drop(&mut self) {
                if !self.committed {
                    self.view.wayland_attached.store(false, Ordering::Release);
                    let mut state = self
                        .view
                        .wayland
                        .lock()
                        .unwrap_or_else(PoisonError::into_inner);
                    if matches!(*state, WaylandState::Attaching) {
                        *state = WaylandState::Detached;
                    }
                }
            }
        }

        {
            let mut state = self.wayland.lock().unwrap_or_else(PoisonError::into_inner);
            if !matches!(*state, WaylandState::Detached) {
                return false;
            }
            *state = WaylandState::Attaching;
        }
        let mut guard = AttachGuard {
            view: self,
            committed: false,
        };

        if !self.supports_wayland() {
            return false;
        }
        let Some(host_context) = self.host.host_context() else {
            return false;
        };
        let (run_loop, wayland_frame) = {
            let guard = self.frame.lock().unwrap_or_else(PoisonError::into_inner);
            let Some(frame) = guard.as_ref() else {
                return false;
            };
            (
                // SAFETY: `frame` is a retained `IPlugFrame` held by the
                // locked slot, so it is live for this call.
                unsafe { super::wake::linux::run_loop_of(frame.as_ptr().cast()) },
                wayland_frame_of(frame),
            )
        };
        let Some(run_loop) = run_loop else {
            return false;
        };
        if wayland_frame.is_none() && parent.is_null() {
            return false;
        }
        let Some(connection) = Connection::open(&host_context) else {
            return false;
        };
        let Some(surface) =
            resolve_parent_surface(wayland_frame.as_ref(), connection.display(), parent)
        else {
            return false;
        };
        let backend = self.host.backend();
        self.host.attach_view(self.id());
        self.wayland_attached.store(true, Ordering::Release);
        // SAFETY: `connection` keeps the display open and `surface` is the host's parent surface.
        // Both are stored in `WaylandState::Attached` and torn down in `removed` only after
        // `gui_close`, which `gui_open_wayland` requires.
        if !unsafe { backend.gui_open_wayland(connection.display().cast(), surface) } {
            self.host.detach_view(self.id());
            return false;
        }
        let fd = backend.gui_event_fd();
        let Some(hooks) = LoopHooks::register(run_loop, Arc::downgrade(&self.host), fd) else {
            self.host.detach_view(self.id());
            backend.gui_close();
            return false;
        };
        let mut state = self.wayland.lock().unwrap_or_else(PoisonError::into_inner);
        if !matches!(*state, WaylandState::Attaching) {
            drop(state);
            drop(hooks);
            if self.host.detach_view(self.id()) {
                backend.gui_close();
            }
            drop(connection);
            return false;
        }
        *state = WaylandState::Attached(WaylandEmbed {
            hooks,
            wayland_frame,
            connection,
        });
        self.attached.store(true, Ordering::Release);
        guard.committed = true;
        true
    }

    #[cfg(target_os = "linux")]
    fn is_wayland_attached(&self) -> bool {
        self.wayland_attached.load(Ordering::Acquire)
    }

    #[cfg(any(target_os = "macos", target_os = "windows"))]
    fn start_editor_timer(&self) {
        let frame = self
            .frame
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone();
        let timer = super::wake::EditorTimer::start(frame.as_ref(), Arc::downgrade(&self.host));
        let old = {
            let mut slot = self
                .editor_timer
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            if self.attached.load(Ordering::Acquire) {
                std::mem::replace(&mut *slot, timer)
            } else {
                drop(slot);
                drop(timer);
                return;
            }
        };
        drop(old);
    }

    #[cfg(any(target_os = "macos", target_os = "windows"))]
    fn sync_editor_timer_with_frame(&self, frame: Option<&ComPtr<IPlugFrame>>) {
        super::wake::EditorTimer::sync_slot_with_frame(
            &self.editor_timer,
            &self.attached,
            frame,
            &self.host,
        );
    }

    fn set_frame(&self, frame: Option<ComPtr<IPlugFrame>>) {
        let mut slot = self.frame.lock().unwrap_or_else(PoisonError::into_inner);
        if slot.as_ref().map(ComPtr::as_ptr) == frame.as_ref().map(ComPtr::as_ptr) {
            return;
        }
        slot.clone_from(&frame);
        drop(slot);
        #[cfg(any(target_os = "macos", target_os = "windows"))]
        let frame_for_timer = frame.clone();
        if self.host.is_current_view(self.id()) {
            #[cfg(target_os = "linux")]
            let unknown = frame.as_ref().map(|f| f.as_ptr().cast::<FUnknown>());
            self.host.set_current_frame(self.id(), frame);
            // SAFETY: `unknown` points at the frame just stored by
            // `set_current_frame`, which keeps it retained across this call.
            #[cfg(target_os = "linux")]
            unsafe {
                self.host.update_run_loop_registration(unknown);
            }
        }
        #[cfg(any(target_os = "macos", target_os = "windows"))]
        self.sync_editor_timer_with_frame(frame_for_timer.as_ref());
    }
}

impl View {
    /// Close the editor and tear down any Wayland embedding. Runs even when
    /// the instance latched, so the plugin never outlives the host's parent
    /// window.
    fn detach(&self) {
        self.attached.store(false, Ordering::Release);
        #[cfg(any(target_os = "macos", target_os = "windows"))]
        let editor_timer = self
            .editor_timer
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take();
        #[cfg(any(target_os = "macos", target_os = "windows"))]
        drop(editor_timer);
        #[cfg(target_os = "linux")]
        let (hooks, connection) = {
            self.wayland_attached.store(false, Ordering::Release);
            let prev = std::mem::replace(
                &mut *self.wayland.lock().unwrap_or_else(PoisonError::into_inner),
                WaylandState::Detached,
            );
            match prev {
                WaylandState::Attached(e) => (Some(e.hooks), Some(e.connection)),
                WaylandState::Detached | WaylandState::Attaching => (None, None),
            }
        };
        #[cfg(target_os = "linux")]
        drop(hooks);
        if self.host.detach_view(self.id()) {
            self.host.backend().gui_close();
        }
        #[cfg(target_os = "linux")]
        drop(connection);
    }

    /// Let go of the frame. Latched: no edit drain into the host.
    fn clear_frame(&self) {
        if self.host.com_latch.is_failed() {
            #[cfg(any(target_os = "macos", target_os = "windows"))]
            super::wake::EditorTimer::drop_host_run_loop(&self.editor_timer);
            let old = self
                .frame
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .take();
            self.host.drop_frame_latched(self.id());
            drop(old);
        } else {
            self.set_frame(None);
        }
    }
}

impl Drop for View {
    fn drop(&mut self) {
        com_teardown(&self.host.com_latch, "~View", (), || {
            self.detach();
            self.clear_frame();
            self.host.forget_view(self.id());
        });
    }
}

impl IPlugViewTrait for View {
    unsafe fn isPlatformTypeSupported(&self, kind: FIDString) -> tresult {
        com_guard(
            &self.host.com_latch,
            "isPlatformTypeSupported",
            kInternalError,
            || {
                let ok = match platform(kind) {
                    Some(Platform::Native) => true,
                    #[cfg(target_os = "linux")]
                    Some(Platform::Wayland) => self.supports_wayland(),
                    None => false,
                };
                if ok { kResultOk } else { kResultFalse }
            },
        )
    }

    unsafe fn attached(&self, parent: *mut c_void, kind: FIDString) -> tresult {
        com_guard(&self.host.com_latch, "attached", kInternalError, || {
            let Some(platform) = platform(kind) else {
                return kResultFalse;
            };
            match platform {
                Platform::Native => {
                    if parent.is_null() {
                        return kResultFalse;
                    }
                }
                #[cfg(target_os = "linux")]
                Platform::Wayland => {
                    return if self.attach_wayland(parent) {
                        kResultOk
                    } else {
                        kResultFalse
                    };
                }
            }
            self.host.attach_view(self.id());
            // SAFETY: `parent` is non-null and is the host's native window for this platform, which the
            // host keeps alive until `removed`, i.e. for the editor session `gui_open` requires.
            if !unsafe { self.host.backend().gui_open(parent) } {
                self.host.detach_view(self.id());
                return kResultFalse;
            }
            self.attached.store(true, Ordering::Release);
            #[cfg(any(target_os = "macos", target_os = "windows"))]
            self.start_editor_timer();
            kResultOk
        })
    }

    unsafe fn removed(&self) -> tresult {
        com_teardown(&self.host.com_latch, "removed", kInternalError, || {
            self.detach();
            kResultOk
        })
    }

    unsafe fn onWheel(&self, _distance: f32) -> tresult {
        com_guard(&self.host.com_latch, "onWheel", kInternalError, || {
            kResultFalse
        })
    }

    unsafe fn onKeyDown(&self, key: char16, code: int16, modifiers: int16) -> tresult {
        com_guard(&self.host.com_latch, "onKeyDown", kInternalError, || {
            self.dispatch_host_key(key, code, modifiers, true)
        })
    }

    unsafe fn onKeyUp(&self, key: char16, code: int16, modifiers: int16) -> tresult {
        com_guard(&self.host.com_latch, "onKeyUp", kInternalError, || {
            self.dispatch_host_key(key, code, modifiers, false)
        })
    }

    unsafe fn getSize(&self, size: *mut ViewRect) -> tresult {
        com_guard(&self.host.com_latch, "getSize", kInternalError, || {
            // SAFETY: The host passes `size` as null or a writable `ViewRect`; `as_mut` maps null to
            // `None`.
            let Some(r) = (unsafe { size.as_mut() }) else {
                return kResultFalse;
            };
            let (w, h) = self.host.backend().gui_get_size();
            *r = ViewRect {
                left: 0,
                top: 0,
                right: w as i32,
                bottom: h as i32,
            };
            kResultOk
        })
    }

    unsafe fn onSize(&self, size: *mut ViewRect) -> tresult {
        com_guard(&self.host.com_latch, "onSize", kInternalError, || {
            // SAFETY: The host passes `size` as null or a readable `ViewRect`; `as_ref` maps null to
            // `None`.
            if let Some(r) = unsafe { size.as_ref() } {
                let (w, h) = (r.right - r.left, r.bottom - r.top);
                if w > 0 && h > 0 {
                    let backend = self.host.backend();
                    #[cfg(target_os = "linux")]
                    let wayland = self.is_wayland_attached();
                    #[cfg(not(target_os = "linux"))]
                    let wayland = false;
                    if wayland {
                        backend.gui_wayland_set_sync(true);
                    }
                    backend.gui_set_size(w as u32, h as u32);
                    if wayland {
                        backend.gui_on_fd();
                        backend.gui_wayland_set_sync(false);
                    }
                }
            }
            kResultOk
        })
    }

    unsafe fn onFocus(&self, _state: TBool) -> tresult {
        com_guard(&self.host.com_latch, "onFocus", kInternalError, || {
            kResultOk
        })
    }

    unsafe fn setFrame(&self, frame: *mut IPlugFrame) -> tresult {
        if frame.is_null() {
            // Clearing always runs, latched or not, so the frame reference
            // (and the cycle through it) is let go.
            return com_teardown(&self.host.com_latch, "setFrame", kInternalError, || {
                self.clear_frame();
                kResultOk
            });
        }
        com_guard(&self.host.com_latch, "setFrame", kInternalError, || {
            // SAFETY: The host passes `frame` as a live `IPlugFrame`; `retain` takes our own
            // reference.
            self.set_frame(unsafe { retain(frame) });
            kResultOk
        })
    }

    unsafe fn canResize(&self) -> tresult {
        com_guard(&self.host.com_latch, "canResize", kInternalError, || {
            if self.host.backend().gui_can_resize() {
                kResultOk
            } else {
                kResultFalse
            }
        })
    }

    unsafe fn checkSizeConstraint(&self, rect: *mut ViewRect) -> tresult {
        com_guard(
            &self.host.com_latch,
            "checkSizeConstraint",
            kInternalError,
            || {
                // SAFETY: The host passes `rect` as null or a read-write `ViewRect`; `as_mut` maps null to
                // `None`.
                if let Some(r) = unsafe { rect.as_mut() } {
                    let (w, h) = (r.right - r.left, r.bottom - r.top);
                    if w > 0 && h > 0 {
                        let (w, h) = self
                            .host
                            .backend()
                            .gui_check_size_constraint(w as u32, h as u32);
                        r.right = r.left + w as i32;
                        r.bottom = r.top + h as i32;
                    }
                }
                kResultOk
            },
        )
    }
}

impl IPlugViewContentScaleSupportTrait for View {
    unsafe fn setContentScaleFactor(&self, factor: ScaleFactor) -> tresult {
        com_guard(
            &self.host.com_latch,
            "setContentScaleFactor",
            kInternalError,
            || {
                if cfg!(target_os = "macos") {
                    return kResultFalse;
                }
                #[cfg(target_os = "linux")]
                if self.is_wayland_attached() {
                    return kResultFalse;
                }
                let factor = f64::from(factor);
                if !factor.is_finite() || factor <= 0.0 {
                    return kInvalidArgument;
                }
                self.host.backend().gui_set_content_scale(factor);
                kResultOk
            },
        )
    }
}

impl IParameterFinderTrait for View {
    unsafe fn findParameter(
        &self,
        x_pos: int32,
        y_pos: int32,
        result_tag: *mut ParamID,
    ) -> tresult {
        com_guard(
            &self.host.com_latch,
            "findParameter",
            kInternalError,
            || {
                // SAFETY: The host passes `result_tag` as null or a writable `ParamID`; `as_mut` maps null
                // to `None`.
                let Some(out) = (unsafe { result_tag.as_mut() }) else {
                    return kInvalidArgument;
                };
                if let Some(id) = self.host.backend().gui_param_at(x_pos, y_pos) {
                    *out = id;
                    kResultOk
                } else {
                    kResultFalse
                }
            },
        )
    }
}

impl View {
    fn dispatch_host_key(
        &self,
        key: char16,
        code: int16,
        modifiers: int16,
        pressed: bool,
    ) -> tresult {
        if !self.attached.load(Ordering::Acquire) || !self.host.is_current_view(self.id()) {
            return kResultFalse;
        }
        let event = vst3_key_to_host_event(key, code, modifiers, pressed);
        if self.host.backend().gui_on_key(event) {
            kResultOk
        } else {
            kResultFalse
        }
    }
}

fn vst3_key_to_host_event(
    key: char16,
    code: int16,
    modifiers: int16,
    pressed: bool,
) -> HostKeyEvent {
    let character = char::from_u32(u32::from(key)).filter(|&c| c != '\0');
    let virtual_key = vst3_virtual_key(code).or(match character {
        Some(' ') => Some(HostVirtualKey::Space),
        Some('\r' | '\n') => Some(HostVirtualKey::Return),
        Some('\t') => Some(HostVirtualKey::Tab),
        Some('\u{0008}') => Some(HostVirtualKey::Backspace),
        Some('\u{001B}') => Some(HostVirtualKey::Escape),
        Some('\u{007F}') => Some(HostVirtualKey::Delete),
        _ => None,
    });
    let mods = i32::from(modifiers);
    let modifiers = HostKeyModifiers {
        shift: (mods & (KeyModifier_::kShiftKey as i32)) != 0,
        alt: (mods & (KeyModifier_::kAlternateKey as i32)) != 0,
        ctrl: (mods & (KeyModifier_::kControlKey as i32)) != 0,
        command: (mods & (KeyModifier_::kCommandKey as i32)) != 0,
    };
    HostKeyEvent {
        character,
        virtual_key,
        modifiers,
        pressed,
    }
}

fn vst3_virtual_key(code: int16) -> Option<HostVirtualKey> {
    if code <= 0 {
        return None;
    }
    #[allow(
        clippy::cast_lossless,
        clippy::cast_sign_loss,
        reason = "Steinberg::VirtualKeyCodes is i32 on MSVC and u32 on Unix; `code > 0` checked above"
    )]
    let code = code as VirtualKeyCodes;
    Some(match code {
        VirtualKeyCodes_::KEY_BACK => HostVirtualKey::Backspace,
        VirtualKeyCodes_::KEY_TAB => HostVirtualKey::Tab,
        VirtualKeyCodes_::KEY_CLEAR => HostVirtualKey::Clear,
        VirtualKeyCodes_::KEY_RETURN => HostVirtualKey::Return,
        VirtualKeyCodes_::KEY_PAUSE => HostVirtualKey::Pause,
        VirtualKeyCodes_::KEY_ESCAPE => HostVirtualKey::Escape,
        VirtualKeyCodes_::KEY_SPACE => HostVirtualKey::Space,
        VirtualKeyCodes_::KEY_END => HostVirtualKey::End,
        VirtualKeyCodes_::KEY_HOME => HostVirtualKey::Home,
        VirtualKeyCodes_::KEY_LEFT => HostVirtualKey::Left,
        VirtualKeyCodes_::KEY_UP => HostVirtualKey::Up,
        VirtualKeyCodes_::KEY_RIGHT => HostVirtualKey::Right,
        VirtualKeyCodes_::KEY_DOWN => HostVirtualKey::Down,
        VirtualKeyCodes_::KEY_PAGEUP => HostVirtualKey::PageUp,
        VirtualKeyCodes_::KEY_PAGEDOWN => HostVirtualKey::PageDown,
        VirtualKeyCodes_::KEY_ENTER => HostVirtualKey::Enter,
        VirtualKeyCodes_::KEY_INSERT => HostVirtualKey::Insert,
        VirtualKeyCodes_::KEY_DELETE => HostVirtualKey::Delete,
        VirtualKeyCodes_::KEY_F1 => HostVirtualKey::F1,
        VirtualKeyCodes_::KEY_F2 => HostVirtualKey::F2,
        VirtualKeyCodes_::KEY_F3 => HostVirtualKey::F3,
        VirtualKeyCodes_::KEY_F4 => HostVirtualKey::F4,
        VirtualKeyCodes_::KEY_F5 => HostVirtualKey::F5,
        VirtualKeyCodes_::KEY_F6 => HostVirtualKey::F6,
        VirtualKeyCodes_::KEY_F7 => HostVirtualKey::F7,
        VirtualKeyCodes_::KEY_F8 => HostVirtualKey::F8,
        VirtualKeyCodes_::KEY_F9 => HostVirtualKey::F9,
        VirtualKeyCodes_::KEY_F10 => HostVirtualKey::F10,
        VirtualKeyCodes_::KEY_F11 => HostVirtualKey::F11,
        VirtualKeyCodes_::KEY_F12 => HostVirtualKey::F12,
        _ => return None,
    })
}

#[cfg(test)]
mod key_tests {
    use std::sync::atomic::AtomicBool;
    use std::sync::{Arc, Mutex};

    use vst3::Steinberg::IPlugViewTrait;

    use super::*;
    use crate::backend::{PluginDescriptor, Vst3Backend, Vst3FactoryBackend};
    use crate::com::Registration;

    struct KeyRecordingBackend {
        consume: Arc<AtomicBool>,
        seen: Arc<Mutex<Vec<HostKeyEvent>>>,
    }

    impl Vst3Backend for KeyRecordingBackend {
        fn gui_has_editor(&self) -> bool {
            true
        }

        fn gui_on_key(&self, event: HostKeyEvent) -> bool {
            self.seen.lock().unwrap().push(event);
            self.consume.load(Ordering::SeqCst)
        }
    }

    struct KeyTestFactory {
        consume: Arc<AtomicBool>,
        seen: Arc<Mutex<Vec<HostKeyEvent>>>,
    }

    impl Vst3FactoryBackend for KeyTestFactory {
        fn create(&self, _host: &moose_core::info::HostIdentity) -> Option<Box<dyn Vst3Backend>> {
            Some(Box::new(KeyRecordingBackend {
                consume: Arc::clone(&self.consume),
                seen: Arc::clone(&self.seen),
            }))
        }

        fn layout_bus_channels(&self, _layout: u32, _is_output: bool, _bus: u32) -> u32 {
            0
        }
    }

    #[test]
    fn on_key_down_and_up_forward_to_attached_view_and_map_return_status() {
        let consume = Arc::new(AtomicBool::new(true));
        let seen = Arc::new(Mutex::new(Vec::new()));
        let reg: &'static Registration = Box::leak(Box::new(Registration {
            desc: PluginDescriptor::default(),
            factory: Box::new(KeyTestFactory {
                consume: Arc::clone(&consume),
                seen: Arc::clone(&seen),
            }),
            params: Vec::new(),
        }));
        let host = Host::new(reg, None, None).expect("host");
        let raw_view = View::create(&host);
        assert!(!raw_view.is_null());
        // SAFETY: `View::create` returns a live `ComPtr<IPlugView>` with refcount 1.
        let view = unsafe { ComPtr::from_raw(raw_view).expect("com ptr") };

        // Detached view must decline keys without forwarding.
        assert_eq!(
            // SAFETY: `view` is a live COM object.
            unsafe { view.onKeyDown(u16::from(b' '), VirtualKeyCodes_::KEY_SPACE as i16, 0) },
            kResultFalse
        );
        assert!(seen.lock().unwrap().is_empty());

        // Attach with native platform handle.
        let mut fake_parent: u8 = 0;
        let plat = platform_type().expect("platform");
        assert_eq!(
            // SAFETY: `fake_parent` is non-null and `plat` is a static NUL-terminated FIDString.
            unsafe { view.attached((&raw mut fake_parent).cast(), plat.as_ptr()) },
            kResultOk
        );

        let mods = (KeyModifier_::kShiftKey | KeyModifier_::kControlKey) as i16;
        assert_eq!(
            // SAFETY: `view` is attached and live.
            unsafe { view.onKeyDown(u16::from(b' '), VirtualKeyCodes_::KEY_SPACE as i16, mods) },
            kResultOk
        );
        assert_eq!(
            // SAFETY: `view` is attached and live.
            unsafe { view.onKeyUp(u16::from(b' '), VirtualKeyCodes_::KEY_SPACE as i16, mods) },
            kResultOk
        );

        // Declined keys must return `kResultFalse` so the host keeps them.
        consume.store(false, Ordering::SeqCst);
        assert_eq!(
            // SAFETY: `view` is attached and live.
            unsafe { view.onKeyDown(u16::from(b'a'), 0, KeyModifier_::kAlternateKey as i16) },
            kResultFalse
        );

        assert_eq!(
            // SAFETY: Detach cleanly before dropping view.
            unsafe { view.removed() },
            kResultOk
        );

        let events = seen.lock().unwrap();
        assert_eq!(events.len(), 3);
        assert_eq!(
            events[0],
            HostKeyEvent {
                character: Some(' '),
                virtual_key: Some(HostVirtualKey::Space),
                modifiers: HostKeyModifiers {
                    shift: true,
                    alt: false,
                    ctrl: true,
                    command: false,
                },
                pressed: true,
            }
        );
        assert_eq!(
            events[1],
            HostKeyEvent {
                character: Some(' '),
                virtual_key: Some(HostVirtualKey::Space),
                modifiers: HostKeyModifiers {
                    shift: true,
                    alt: false,
                    ctrl: true,
                    command: false,
                },
                pressed: false,
            }
        );
        assert_eq!(
            events[2],
            HostKeyEvent {
                character: Some('a'),
                virtual_key: None,
                modifiers: HostKeyModifiers {
                    shift: false,
                    alt: true,
                    ctrl: false,
                    command: false,
                },
                pressed: true,
            }
        );
    }

    #[test]
    fn ascii_space_with_zero_vkey_maps_to_virtual_space() {
        let ev = vst3_key_to_host_event(u16::from(b' '), 0, 0, true);
        assert_eq!(ev.character, Some(' '));
        assert_eq!(ev.virtual_key, Some(HostVirtualKey::Space));
    }
}
