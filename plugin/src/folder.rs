//! The editor's "Add folder": the system's folder picker, so no frame blocks
//! on Linux/Windows and AppKit's main-thread invariant holds on macOS.
//! [`crate::Tick`] takes what was picked and scans or writes it.
//!
//! On Linux the picker uses the desktop portal through `morf-native-dialog`.
//! Closing the editor cancels its request. The dialog service joins its
//! workers at plugin teardown.
//!
//! On macOS `NSOpenPanel`/`NSSavePanel` (`morf-native-dialog`) is dispatched
//! asynchronously onto the next turn of the main queue via `dispatch2` so it
//! runs on AppKit's main thread without blocking `KontraView::build` / `ui_probe`.
//! On Windows the dialog runs on a dedicated worker thread owned by the host's
//! Win32 HWND.

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::Mutex;
#[cfg(target_os = "macos")]
use std::sync::atomic::AtomicBool;
#[cfg(target_os = "linux")]
use std::sync::atomic::AtomicU32;
use std::sync::atomic::{AtomicIsize, AtomicU64, Ordering};

use crate::lock;

/// What a picked path is for.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum Wanted {
    /// One more folder of libraries to scan.
    #[default]
    Libraries,
    /// Atomically replaces library folder slot `n` with the picked folder.
    ReplaceFolder(usize),
    /// Kontakt's user snapshot folder ([`kontra_library::Prefs::kontakt_snapshots`]).
    Snapshots,
    /// Save the formatted diagnostics report to the chosen file.
    ExportReport(String),
    /// The folder offline library `n` of the catalog moved to
    /// ([`kontra_host::browser::Browser::locate`]).
    Locate(usize),
}

impl Wanted {
    fn title(&self) -> &'static str {
        match self {
            Self::Libraries => "A folder of libraries",
            Self::ReplaceFolder(_) => "Choose replacement library folder",
            Self::Snapshots => "Kontakt's user snapshot folder (User Content)",
            Self::ExportReport(_) => "Export KONTRA diagnostics report",
            Self::Locate(_) => "The folder the missing library is in now",
        }
    }

    fn save_file_name(&self) -> Option<&'static str> {
        match self {
            Self::ExportReport(_) => Some("kontra-report.txt"),
            Self::Libraries | Self::ReplaceFolder(_) | Self::Snapshots | Self::Locate(_) => None,
        }
    }
}

#[cfg(target_os = "linux")]
type Job = morf_native_dialog::DialogJob;
#[cfg(windows)]
type Job = std::thread::JoinHandle<Option<PathBuf>>;

enum Picker {
    #[cfg(any(target_os = "linux", windows))]
    Open(Wanted, Job),
    #[cfg(any(target_os = "linux", target_os = "macos", test))]
    Ready(Wanted, PathBuf),
    Failed(String),
}

#[cfg(target_os = "macos")]
fn is_macos_main_thread() -> bool {
    objc2::MainThreadMarker::new().is_some()
}

#[cfg(target_os = "macos")]
fn open_macos(
    title: &'static str,
    save_name: Option<&'static str>,
    from: Option<PathBuf>,
) -> Result<Option<PathBuf>, String> {
    if !is_macos_main_thread() {
        return Err("File picker on macOS must run on the host's main thread".into());
    }
    use morf_native_dialog::{DialogKind, DialogRequest, run_blocking};
    let kind = match save_name {
        Some(file_name) => DialogKind::SaveFile {
            file_name: Some(file_name.into()),
        },
        None => DialogKind::PickFolder { multiple: false },
    };
    let request = DialogRequest {
        parent: None,
        title: title.into(),
        kind,
        directory: from,
        filters: Vec::new(),
    };
    run_blocking(&request).map(|paths| paths.and_then(|paths| paths.into_iter().next()))
}

#[cfg(target_os = "macos")]
struct ResetInFlight(Arc<AtomicBool>);

#[cfg(target_os = "macos")]
impl Drop for ResetInFlight {
    fn drop(&mut self) {
        self.0.store(false, Ordering::Release);
    }
}

#[cfg(any(target_os = "macos", test))]
fn run_generation_guarded_dialog(
    picker: &Arc<Mutex<Option<Picker>>>,
    generation: &AtomicU64,
    request_gen: u64,
    wanted: Wanted,
    open: impl FnOnce() -> Result<Option<PathBuf>, String>,
) -> bool {
    if generation.load(Ordering::Acquire) != request_gen {
        return false;
    }
    let outcome = open();
    if generation.load(Ordering::Acquire) != request_gen {
        return false;
    }
    let next = match outcome {
        Ok(Some(path)) => Some(Picker::Ready(wanted, path)),
        Ok(None) => None,
        Err(err) => Some(Picker::Failed(err)),
    };
    if let Some(next) = next {
        *lock(picker) = Some(next);
    }
    true
}

/// The "Add folder" picker while it is open.
#[derive(Default)]
pub struct Dialog {
    #[cfg(target_os = "linux")]
    service: morf_native_dialog::DialogService,
    picker: Arc<Mutex<Option<Picker>>>,
    /// Bumped when the editor closes so queued or in-flight async macOS
    /// dialogs neither open a zombie panel nor publish stale results / wakes.
    generation: Arc<AtomicU64>,
    /// Prevents re-entrant modal panel launches on macOS while leaving `picker`
    /// unlocked so background `Tick` polls never block behind `runModal`.
    #[cfg(target_os = "macos")]
    in_flight: Arc<AtomicBool>,
    /// The host's Win32 window the editor opened in; 0 when none.
    owner: AtomicIsize,
    /// The editor's X11 window on Linux; 0 when none or running native Wayland.
    #[cfg(target_os = "linux")]
    x11_parent: AtomicU32,
}

impl Dialog {
    /// The host's Win32 window the editor opened in, or `None` as it closes.
    pub fn set_owner(&self, hwnd: Option<isize>) {
        self.owner.store(hwnd.unwrap_or(0), Ordering::Release);
    }

    /// Invalidates queued or in-flight async dialog callbacks for a closed editor
    /// session so closing the editor never opens a zombie macOS panel or writes
    /// a stale result / wake.
    pub fn cancel_for_editor_close(&self) {
        self.generation.fetch_add(1, Ordering::AcqRel);
    }

    /// The editor's X11 window on Linux, or `None` when closed / Wayland.
    #[cfg(target_os = "linux")]
    pub fn set_x11_parent(&self, xid: Option<u32>) {
        self.x11_parent.store(xid.unwrap_or(0), Ordering::Release);
    }

    /// No-op on non-Linux platforms where X11 parent handles are unused.
    #[cfg(not(target_os = "linux"))]
    pub fn set_x11_parent(&self, _xid: Option<u32>) {}

    /// Opens the picker at `from` for a folder or save target `wanted`, unless
    /// one is already open.
    #[cfg(any(target_os = "linux", windows))]
    pub fn ask(&self, wanted: Wanted, from: Option<PathBuf>) {
        let mut picker = lock(&self.picker);
        if matches!(*picker, Some(Picker::Open(..))) {
            return;
        }
        let title = wanted.title();
        let save_name = wanted.save_file_name();
        *picker = match self.open(title, save_name, from.or_else(dirs::home_dir)) {
            Ok(Some(job)) => Some(Picker::Open(wanted, job)),
            Ok(None) => None,
            Err(err) => Some(Picker::Failed(err)),
        };
    }

    #[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
    pub fn ask(&self, _wanted: Wanted, _from: Option<PathBuf>) {
        *lock(&self.picker) = Some(Picker::Failed(
            "Native file dialogs are not supported on this platform".into(),
        ));
    }

    /// Opens the picker at `from` for a folder or save target `wanted`, unless
    /// one is already open, invoking `on_done` once an async platform dialog
    /// completes.
    #[cfg(not(target_os = "macos"))]
    pub fn ask_with_wake(
        &self,
        wanted: Wanted,
        from: Option<PathBuf>,
        _on_done: Option<std::sync::Arc<dyn Fn() + Send + Sync>>,
    ) {
        self.ask(wanted, from);
    }

    /// Dispatches the macOS picker asynchronously onto the next turn of the
    /// AppKit main queue so `KontraView::build` / `ui_probe` return immediately
    /// even when the user keeps the panel open for >5 s. Off the main thread,
    /// records a clean error instead of crashing AppKit or blocking.
    #[cfg(all(target_os = "macos", test))]
    pub fn ask(&self, wanted: Wanted, from: Option<PathBuf>) {
        self.ask_with_wake(wanted, from, None);
    }

    #[cfg(target_os = "macos")]
    pub fn ask_with_wake(
        &self,
        wanted: Wanted,
        from: Option<PathBuf>,
        on_done: Option<Arc<dyn Fn() + Send + Sync>>,
    ) {
        if morf_os::external::denied() {
            return;
        }
        if self
            .in_flight
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .is_err()
        {
            return;
        }
        if !is_macos_main_thread() {
            *lock(&self.picker) = Some(Picker::Failed(
                "File picker on macOS must run on the host's main thread".into(),
            ));
            self.in_flight.store(false, Ordering::Release);
            if let Some(wake) = on_done {
                wake();
            }
            return;
        }
        let picker = Arc::clone(&self.picker);
        let in_flight = Arc::clone(&self.in_flight);
        let generation = Arc::clone(&self.generation);
        let request_gen = generation.load(Ordering::Acquire);
        let title = wanted.title();
        let save_name = wanted.save_file_name();
        let dir = from.or_else(dirs::home_dir);
        dispatch2::DispatchQueue::main().exec_async(move || {
            let reset = ResetInFlight(in_flight);
            let should_wake = run_generation_guarded_dialog(
                &picker,
                &generation,
                request_gen,
                wanted,
                move || open_macos(title, save_name, dir),
            );
            drop(reset);
            if should_wake && let Some(wake) = on_done {
                wake();
            }
        });
    }

    /// Opens a native Save dialog for exporting a diagnostics report.
    #[cfg(test)]
    #[allow(dead_code)]
    pub fn ask_save_report(&self, contents: String, from: Option<PathBuf>) {
        self.ask(Wanted::ExportReport(contents), from);
    }

    /// Opens a native Save dialog for exporting a diagnostics report and
    /// invokes `on_done` when an async macOS panel closes.
    pub fn ask_save_report_with_wake(
        &self,
        contents: String,
        from: Option<PathBuf>,
        on_done: Option<std::sync::Arc<dyn Fn() + Send + Sync>>,
    ) {
        self.ask_with_wake(Wanted::ExportReport(contents), from, on_done);
    }

    #[cfg(target_os = "linux")]
    fn open(
        &self,
        title: &str,
        save_name: Option<&str>,
        from: Option<PathBuf>,
    ) -> Result<Option<Job>, String> {
        use morf_native_dialog::{DialogKind, DialogRequest, Parent};
        let xid = self.x11_parent.load(Ordering::Acquire);
        let kind = match save_name {
            Some(file_name) => DialogKind::SaveFile {
                file_name: Some(file_name.into()),
            },
            None => DialogKind::PickFolder { multiple: false },
        };
        let request = DialogRequest {
            parent: (xid != 0).then_some(Parent::X11(xid)),
            title: title.into(),
            kind,
            directory: from,
            filters: Vec::new(),
        };
        self.service.spawn(request).map(Some)
    }

    #[cfg(windows)]
    fn open(
        &self,
        title: &'static str,
        save_name: Option<&'static str>,
        from: Option<PathBuf>,
    ) -> Result<Option<Job>, String> {
        if morf_os::external::denied() {
            return Ok(None);
        }
        let owner = self.owner.load(Ordering::Acquire);
        std::thread::Builder::new()
            .name("kontra-folder-dialog".into())
            .spawn(move || {
                let mut d = rfd::FileDialog::new().set_title(title);
                if let Some(from) = from {
                    d = d.set_directory(from);
                }
                if let Some(owner) = std::num::NonZeroIsize::new(owner) {
                    d = d.set_parent(&Owner(owner));
                }
                if let Some(file_name) = save_name {
                    d.set_file_name(file_name).save_file()
                } else {
                    d.pick_folder()
                }
            })
            .map(Some)
            .map_err(|err| err.to_string())
    }

    /// Whether a picker answer or error is waiting for [`Self::picked`].
    pub fn has_result(&self) -> bool {
        match lock(&self.picker).as_ref() {
            #[cfg(any(target_os = "linux", windows))]
            Some(Picker::Open(_, job)) => job.is_finished(),
            #[cfg(any(target_os = "linux", target_os = "macos", test))]
            Some(Picker::Ready(..)) => true,
            Some(Picker::Failed(_)) => true,
            None => false,
        }
    }

    /// The folder picked (or a portal/spawn error) and what for, once the
    /// picker closed. `None` while still open or if the user cancelled.
    pub fn picked(&self) -> Option<Result<(Wanted, PathBuf), String>> {
        let picker = {
            let mut slot = lock(&self.picker);
            #[cfg(any(target_os = "linux", windows))]
            if matches!(slot.as_ref(), Some(Picker::Open(_, job)) if !job.is_finished()) {
                return None;
            }
            slot.take()?
        };
        match picker {
            #[cfg(any(target_os = "linux", target_os = "macos", test))]
            Picker::Ready(wanted, path) => Some(Ok((wanted, path))),
            Picker::Failed(err) => Some(Err(err)),
            #[cfg(target_os = "linux")]
            Picker::Open(wanted, job) => job
                .try_result()?
                .map(|paths| paths.and_then(|paths| paths.into_iter().next()))
                .map(|path| path.map(|path| (wanted, path)))
                .transpose(),
            #[cfg(windows)]
            Picker::Open(wanted, job) => job
                .join()
                .map_err(|_| "Folder picker worker stopped unexpectedly".into())
                .map(|path| path.map(|path| (wanted, path)))
                .transpose(),
        }
    }

    /// Cancel an in-flight portal request without waiting on the GUI thread.
    /// Any answer or error already queued by the worker is retained so the
    /// background tick still consumes it even if `is_finished()` has not yet
    /// flipped.
    #[cfg(target_os = "linux")]
    pub fn cancel(&self) {
        let mut slot = lock(&self.picker);
        if !matches!(slot.as_ref(), Some(Picker::Open(..))) {
            return;
        }
        let Some(Picker::Open(wanted, job)) = slot.take() else {
            return;
        };
        match job.try_result() {
            Some(Ok(Some(paths))) => {
                if let Some(path) = paths.into_iter().next() {
                    *slot = Some(Picker::Ready(wanted, path));
                }
            }
            Some(Err(err)) => {
                *slot = Some(Picker::Failed(err));
            }
            // User cancelled (`Some(Ok(None))`) or still in-flight (`None`):
            // drop `job` to cancel any active portal request without blocking.
            Some(Ok(None)) | None => {}
        }
    }

    #[cfg(test)]
    pub(crate) fn record_error_for_test(&self, err: impl Into<String>) {
        *lock(&self.picker) = Some(Picker::Failed(err.into()));
    }

    #[cfg(test)]
    pub(crate) fn owner_for_test(&self) -> Option<isize> {
        let hwnd = self.owner.load(Ordering::Acquire);
        (hwnd != 0).then_some(hwnd)
    }

    #[cfg(all(target_os = "linux", test))]
    pub(crate) fn x11_parent_for_test(&self) -> Option<u32> {
        let xid = self.x11_parent.load(Ordering::Acquire);
        (xid != 0).then_some(xid)
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;

    #[test]
    fn ready_and_failed_results_roundtrip_on_all_platforms() {
        let dialog = Dialog::default();
        assert!(!dialog.has_result());
        let ready_path = std::env::temp_dir().join("kontra-lib-picked");
        *lock(&dialog.picker) = Some(Picker::Ready(Wanted::Libraries, ready_path.clone()));
        assert!(dialog.has_result());
        assert_eq!(dialog.picked(), Some(Ok((Wanted::Libraries, ready_path))));
        assert!(!dialog.has_result());

        dialog.record_error_for_test("dialog error");
        assert!(dialog.has_result());
        assert_eq!(dialog.picked(), Some(Err("dialog error".into())));
        assert!(!dialog.has_result());
    }

    #[test]
    fn editor_close_cancels_queued_and_stale_in_flight_async_dialog() {
        let dialog = Dialog::default();
        let path = std::env::temp_dir().join("kontra-stale-picked");

        // 1. Pre-open cancellation: closing before the async closure runs skips
        // opening the panel completely and skips wake/publish.
        let gen_before_close = dialog.generation.load(Ordering::Acquire);
        dialog.cancel_for_editor_close();
        let mut opened = false;
        let should_wake = run_generation_guarded_dialog(
            &dialog.picker,
            &dialog.generation,
            gen_before_close,
            Wanted::Libraries,
            || {
                opened = true;
                Ok(Some(path.clone()))
            },
        );
        assert!(!opened, "closed editor must skip opening a zombie dialog");
        assert!(!should_wake, "closed editor must not invoke wake()");
        assert!(
            !dialog.has_result(),
            "closed editor must not store a result"
        );

        // 2. Post-open stale-generation rejection: closing while the modal
        // picker is open discards the picked path and suppresses wake().
        let gen_while_open = dialog.generation.load(Ordering::Acquire);
        let mut opened = false;
        let should_wake = run_generation_guarded_dialog(
            &dialog.picker,
            &dialog.generation,
            gen_while_open,
            Wanted::Libraries,
            || {
                opened = true;
                dialog.cancel_for_editor_close();
                Ok(Some(path.clone()))
            },
        );
        assert!(opened);
        assert!(
            !should_wake,
            "stale picker completion must not invoke wake()"
        );
        assert!(
            !dialog.has_result(),
            "stale picker completion must be discarded"
        );

        // 3. Current-generation completion publishes the result and wakes.
        let gen_current = dialog.generation.load(Ordering::Acquire);
        let should_wake = run_generation_guarded_dialog(
            &dialog.picker,
            &dialog.generation,
            gen_current,
            Wanted::Libraries,
            || Ok(Some(path.clone())),
        );
        assert!(should_wake);
        assert!(dialog.has_result());
        assert_eq!(dialog.picked(), Some(Ok((Wanted::Libraries, path))));
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn macos_off_main_thread_returns_clean_error_without_appkit_crash() {
        let dialog = Dialog::default();
        let worker = std::thread::spawn(move || {
            dialog.ask(Wanted::Libraries, None);
            dialog.picked()
        });
        let res = worker.join().expect("worker joined without panic");
        assert!(
            matches!(res, Some(Err(ref msg)) if msg.contains("main thread")),
            "expected main-thread guard error, got {res:?}"
        );
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn portal_readiness_preserves_the_result() -> Result<(), String> {
        use morf_native_dialog::{DialogKind, DialogRequest, Parent};
        use std::time::{Duration, Instant};

        let dialog = Dialog::default();
        let job = dialog.service.spawn(DialogRequest {
            // Invalid before contacting D-Bus, so this needs no desktop session.
            parent: Some(Parent::X11(0)),
            title: "Pick a folder".into(),
            kind: DialogKind::PickFolder { multiple: false },
            directory: None,
            filters: Vec::new(),
        })?;
        *lock(&dialog.picker) = Some(Picker::Open(Wanted::Libraries, job));
        let deadline = Instant::now() + Duration::from_secs(5);
        while !dialog.has_result() && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(1));
        }
        assert!(dialog.has_result());
        assert_eq!(
            dialog.picked(),
            Some(Err("File picker parent has no X11 window".into()))
        );
        assert!(!dialog.has_result());
        Ok(())
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn cancel_preserves_ready_and_failed_results() {
        let dialog = Dialog::default();
        let ready_path = std::env::temp_dir().join("kontra-lib");
        *lock(&dialog.picker) = Some(Picker::Ready(Wanted::Libraries, ready_path.clone()));
        dialog.cancel();
        assert!(dialog.has_result());
        assert_eq!(dialog.picked(), Some(Ok((Wanted::Libraries, ready_path))));

        dialog.record_error_for_test("portal error");
        dialog.cancel();
        assert!(dialog.has_result());
        assert_eq!(dialog.picked(), Some(Err("portal error".into())));
    }
}

/// The host's window as the picker's owner (Windows).
#[cfg(windows)]
struct Owner(std::num::NonZeroIsize);

#[cfg(windows)]
impl raw_window_handle::HasWindowHandle for Owner {
    fn window_handle(
        &self,
    ) -> Result<raw_window_handle::WindowHandle<'_>, raw_window_handle::HandleError> {
        let raw = raw_window_handle::Win32WindowHandle::new(self.0);
        // SAFETY: the HWND is the host's editor parent, set on open and
        // cleared on close; the host keeps it alive while the editor is open,
        // and the picker is modal to it.
        #[allow(
            unsafe_code,
            reason = "a raw HWND the host owns, borrowed for the picker's call"
        )]
        Ok(unsafe { raw_window_handle::WindowHandle::borrow_raw(raw.into()) })
    }
}

#[cfg(windows)]
impl raw_window_handle::HasDisplayHandle for Owner {
    fn display_handle(
        &self,
    ) -> Result<raw_window_handle::DisplayHandle<'_>, raw_window_handle::HandleError> {
        Ok(raw_window_handle::DisplayHandle::windows())
    }
}
