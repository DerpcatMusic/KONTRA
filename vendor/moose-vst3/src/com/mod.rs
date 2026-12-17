//! VST3 COM objects on the official SDK bindings (`vst3` crate, generated
//! from the MIT `pluginterfaces` headers).
//!
//! The objects here own everything host-facing: interface layout, IIDs,
//! result codes, threading of host calls. Plugin behaviour lives directly
//! behind the typed [`crate::backend::Vst3Backend`] trait.
//!
//! The SDK's enum constants are `u32` on Unix and `i32` on Windows, and
//! its counts and indices are `int32`; the casts between them are
//! deliberate and range-checked where a host value feeds an index.
#![allow(
    clippy::cast_possible_truncation,
    clippy::cast_possible_wrap,
    clippy::cast_sign_loss,
    clippy::cast_precision_loss,
    clippy::unnecessary_cast,
    clippy::wildcard_imports
)]

mod component;
mod factory;
#[cfg(test)]
mod native_tests;
mod view;
mod wake;
#[cfg(target_os = "linux")]
mod wayland;

use std::collections::HashMap;
use std::ffi::{CStr, c_char, c_void};
use std::sync::{OnceLock, Weak};

use vst3::Steinberg::{IBStream, IBStreamTrait, kResultFalse, kResultOk};
use vst3::{ComPtr, ComRef};

use crate::backend::{ParamDescriptor, PluginDescriptor, Vst3FactoryBackend};

pub(crate) use component::{Host, HostWakes};

/// Everything `register` hands over. Each instance derives its live
/// `IUnitInfo` tree from `params` and the plugin's presentation.
pub(crate) struct Registration {
    pub desc: PluginDescriptor,
    pub factory: Box<dyn Vst3FactoryBackend>,
    pub params: Vec<ParamDescriptor>,
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Unit {
    pub id: i32,
    pub parent: i32,
    pub name: String,
}

static REGISTRATION: OnceLock<Registration> = OnceLock::new();

/// Latched failure for one COM object family: set by the first panic
/// [`com_guard`] catches and never cleared. A panic can leave plugin or
/// wrapper state half-mutated (`PluginCell` does not poison), so after it every
/// guarded call returns its fallback instead of running on that state.
#[derive(Default)]
pub(crate) struct ComLatch(std::sync::atomic::AtomicBool);

impl ComLatch {
    pub(crate) const fn new() -> Self {
        Self(std::sync::atomic::AtomicBool::new(false))
    }

    pub(crate) fn is_failed(&self) -> bool {
        self.0.load(std::sync::atomic::Ordering::Acquire)
    }

    fn trip(&self) {
        self.0.store(true, std::sync::atomic::Ordering::Release);
    }
}

/// The factory's latch (`IPluginFactory*`, `IPluginCompatibility`).
pub(crate) static FACTORY_LATCH: ComLatch = ComLatch::new();

/// Run one COM method body: never unwinds into the host. Returns `fallback`
/// without running `body` once `latch` has tripped, and trips it when `body`
/// panics.
pub(crate) fn com_guard<R>(
    latch: &ComLatch,
    what: &str,
    fallback: R,
    body: impl FnOnce() -> R,
) -> R {
    if latch.is_failed() {
        return fallback;
    }
    com_teardown(latch, what, fallback, body)
}

/// [`com_guard`] for teardown and reference-release paths: runs `body` even
/// after `latch` tripped (so host windows and COM references are still let
/// go), but still never unwinds into the host.
pub(crate) fn com_teardown<R>(
    latch: &ComLatch,
    what: &str,
    fallback: R,
    body: impl FnOnce() -> R,
) -> R {
    catch_panic(what, fallback, body, || latch.trip())
}

/// Run `body`, turning a panic into `fallback` after `on_panic`.
pub(crate) fn catch_panic<R>(
    what: &str,
    fallback: R,
    body: impl FnOnce() -> R,
    on_panic: impl FnOnce(),
) -> R {
    match std::panic::catch_unwind(std::panic::AssertUnwindSafe(body)) {
        Ok(r) => r,
        Err(payload) => {
            on_panic();
            let msg = payload
                .downcast_ref::<&str>()
                .copied()
                .or_else(|| payload.downcast_ref::<String>().map(String::as_str))
                .unwrap_or("<non-string panic payload>");
            eprintln!("[moose vst3] panic in {what}: {msg}");
            fallback
        }
    }
}

pub(crate) fn registration() -> Option<&'static Registration> {
    REGISTRATION.get()
}

pub(crate) fn register(
    desc: PluginDescriptor,
    factory: Box<dyn Vst3FactoryBackend>,
    params: Vec<ParamDescriptor>,
) {
    let _ = REGISTRATION.set(Registration {
        desc,
        factory,
        params,
    });
}

/// The `IUnitInfo` tree: one unit per distinct `/`-separated group path,
/// root unit 0, and the unit of every parameter.
#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct UnitTree {
    pub units: Vec<Unit>,
    /// `IUnitInfo` unit id per parameter, in the order the groups came in.
    pub param_unit: Vec<i32>,
}

impl UnitTree {
    /// Unit ids are a 31-bit FNV-1a hash of the full group path (never 0,
    /// the root), probed upward on collision in sorted path order, so the
    /// same set of groups always gets the same ids and a parameter that
    /// moves between groups keeps every other unit's id.
    pub(crate) fn build<'a>(groups: impl Iterator<Item = &'a str> + Clone) -> Self {
        let normalize = |g: &'a str| g.split('/').filter(|s| !s.is_empty()).collect::<Vec<_>>();
        let mut paths = std::collections::BTreeSet::new();
        for group in groups.clone() {
            let segments = normalize(group);
            for end in 1..=segments.len() {
                paths.insert(segments[..end].join("/"));
            }
        }
        let mut units = vec![Unit {
            id: 0,
            parent: -1,
            name: "Root".into(),
        }];
        let mut ids: HashMap<String, i32> = HashMap::new();
        let mut used = std::collections::HashSet::from([0]);
        // Sorted, so a parent path is always assigned before its children.
        for path in paths {
            let mut id = unit_id_hash(&path);
            while !used.insert(id) {
                id = if id == i32::MAX { 1 } else { id + 1 };
            }
            let (parent, name) = match path.rsplit_once('/') {
                Some((parent, name)) => (ids[parent], name.to_owned()),
                None => (0, path.clone()),
            };
            units.push(Unit { id, parent, name });
            ids.insert(path, id);
        }
        let param_unit = groups
            .map(|g| {
                let path = normalize(g).join("/");
                if path.is_empty() { 0 } else { ids[&path] }
            })
            .collect();
        Self { units, param_unit }
    }
}

/// The shared deterministic group ID (same as AU clump IDs), as a VST3 `UnitID`.
fn unit_id_hash(path: &str) -> i32 {
    // `stable_group_id` is in `1..=0x7fff_ffff`, so it always fits.
    moose_params::stable_group_id(path).cast_signed()
}

pub(crate) fn factory() -> *mut c_void {
    factory::new_factory()
}

// ---------------------------------------------------------------------------
// Strings
// ---------------------------------------------------------------------------

/// `&str` from a host C string; empty for null or invalid UTF-8.
pub(crate) unsafe fn cstr<'a>(p: *const c_char) -> &'a str {
    if p.is_null() {
        ""
    } else {
        // SAFETY: `p` is non-null, and the caller guarantees it is a NUL-terminated host string
        // that outlives `'a`.
        unsafe { CStr::from_ptr(p) }.to_str().unwrap_or("")
    }
}

/// UTF-16 copy into a fixed host buffer, NUL-terminated, never splitting a
/// surrogate pair.
pub(crate) fn utf16_into(dst: &mut [u16], s: &str) {
    let Some(max) = dst.len().checked_sub(1) else {
        return;
    };
    let mut n = 0;
    for ch in s.chars() {
        let mut buf = [0u16; 2];
        let units = ch.encode_utf16(&mut buf);
        if n + units.len() > max {
            break;
        }
        dst[n..n + units.len()].copy_from_slice(units);
        n += units.len();
    }
    dst[n] = 0;
}

/// UTF-8 copy into a fixed `char8` buffer, NUL-terminated, cut on a char
/// boundary.
pub(crate) fn c8_into(dst: &mut [c_char], s: &str) {
    let Some(max) = dst.len().checked_sub(1) else {
        return;
    };
    let mut end = s.len().min(max);
    while !s.is_char_boundary(end) {
        end -= 1;
    }
    for (d, b) in dst.iter_mut().zip(&s.as_bytes()[..end]) {
        *d = *b as c_char;
    }
    dst[end] = 0;
}

/// `IHostApplication::getName` of a host context, if it answers.
///
/// # Safety
/// `context` is null or a live `FUnknown`.
pub(crate) unsafe fn host_app_name(context: *mut vst3::Steinberg::FUnknown) -> Option<String> {
    use vst3::Steinberg::Vst::{IHostApplication, IHostApplicationTrait, String128};
    // SAFETY: caller contract: `context` is null (-> `None`) or a live
    // `FUnknown` borrowed for this call; `ComRef` takes no reference.
    let context = unsafe { vst3::ComRef::from_raw(context) }?;
    // `cast` is `queryInterface`: the returned `ComPtr` owns the reference
    // the host added and releases it on drop.
    let app = context.cast::<IHostApplication>()?;
    let mut name: String128 = [0; 128];
    // SAFETY: `app` is a live `IHostApplication`; `getName` writes at most
    // 128 UTF-16 units into this initialized local buffer.
    let ok = unsafe { app.getName(&raw mut name) } == vst3::Steinberg::kResultOk;
    // SAFETY: `name` is initialized and the read is bounded to its 128
    // units even when the host omitted the terminator.
    ok.then(|| unsafe { utf16_from(name.as_ptr(), name.len()) })
}

/// Host UTF-16 text (NUL-terminated) to a `String`.
pub(crate) unsafe fn utf16_from(p: *const u16, max: usize) -> String {
    if p.is_null() {
        return String::new();
    }
    let mut len = 0;
    // SAFETY: `len < max`, and the caller guarantees `p` is readable up to its NUL or `max` units,
    // whichever comes first.
    while len < max && unsafe { *p.add(len) } != 0 {
        len += 1;
    }
    // SAFETY: The loop stopped at the NUL or at `max`, so all `len` units were just read and are in
    // bounds.
    String::from_utf16_lossy(unsafe { std::slice::from_raw_parts(p, len) })
}

// ---------------------------------------------------------------------------
// Host state streams
// ---------------------------------------------------------------------------

/// One bounded read from a host `IBStream` straight into the Rust parser.
/// Returns the byte count, or -1 on an error or an impossible count.
pub(crate) fn read_state_chunk(stream: ComRef<'_, IBStream>, dst: &mut [u8]) -> i64 {
    let Ok(requested) = u32::try_from(dst.len()) else {
        return -1;
    };
    if requested == 0 || requested > 8192 {
        return -1;
    }
    let mut count = 0;
    // SAFETY: `stream` is a live host `IBStream`; `dst` is writable for `requested` bytes and
    // `count` is a local out slot.
    let result = unsafe { stream.read(dst.as_mut_ptr().cast(), requested as i32, &raw mut count) };
    if count < 0 || count as u32 > requested || (result != kResultOk && result != kResultFalse) {
        return -1;
    }
    i64::from(count)
}

/// One bounded write to a host `IBStream`. Returns the byte count, or -1.
pub(crate) fn write_state_chunk(stream: ComRef<'_, IBStream>, src: &[u8]) -> i64 {
    let Ok(requested) = u32::try_from(src.len()) else {
        return -1;
    };
    if requested == 0 || requested > 8192 {
        return -1;
    }
    let mut count = 0;
    // SAFETY: `stream` is a live host `IBStream`; `src` is readable for `requested` bytes (the SDK
    // signature takes `*mut` but `write` only reads) and `count` is a local out slot.
    let result = unsafe {
        stream.write(
            src.as_ptr().cast_mut().cast(),
            requested as i32,
            &raw mut count,
        )
    };
    if count <= 0 || count as u32 > requested || result != kResultOk {
        return -1;
    }
    i64::from(count)
}

// ---------------------------------------------------------------------------
// Host notifications from Vst3Instance / Vst3Host
// ---------------------------------------------------------------------------
//
// The instance holds a `Weak<Host>` bound once in `Host::new`; each call
// pins the host for its own duration. No registry and no lock: a call after
// teardown finds nothing to upgrade.

pub(crate) fn begin_edit(host: &Weak<Host>, id: u32) {
    if let Some(host) = host.upgrade() {
        host.submit(component::EditOp::Begin(id));
    }
}

pub(crate) fn perform_edit(host: &Weak<Host>, id: u32, normalized: f64) {
    if let Some(host) = host.upgrade() {
        host.submit(component::EditOp::Perform(id, normalized));
    }
}

pub(crate) fn end_edit(host: &Weak<Host>, id: u32) {
    if let Some(host) = host.upgrade() {
        host.submit(component::EditOp::End(id));
    }
}

pub(crate) fn request_resize(host: &Weak<Host>, w: u32, h: u32) -> bool {
    host.upgrade()
        .is_some_and(|host| host.submit(component::EditOp::Resize(w, h)) != 0)
}

pub(crate) fn mark_dirty(host: &Weak<Host>) {
    if let Some(host) = host.upgrade() {
        host.submit(component::EditOp::Dirty);
    }
}

pub(crate) fn group_edit(host: &Weak<Host>, edge: moose_core::editor::EditGroup) {
    if let Some(host) = host.upgrade() {
        host.submit(component::EditOp::Group(edge));
    }
}

pub(crate) fn mark_restart(host: &Weak<Host>, flags: i32) {
    component::mark_restart(host, flags);
}

pub(crate) fn flush_host_queue(host: &Weak<Host>) {
    component::flush_host_queue(host);
}

pub(crate) fn check_presentation(host: &Weak<Host>) {
    if let Some(host) = host.upgrade() {
        host.check_presentation();
    }
}

pub(crate) fn has_context_menu(host: &Weak<Host>) -> bool {
    host.upgrade().is_some_and(|host| host.has_context_menu())
}

pub(crate) fn popup_context_menu(
    host: &Weak<Host>,
    target: moose_core::main_thread::MenuTarget,
    x: i32,
    y: i32,
    items: &[moose_core::main_thread::MenuItem],
) {
    if let Some(host) = host.upgrade() {
        host.popup_context_menu(target, x, y, items);
    }
}

/// `ComPtr` from an incoming interface pointer, adding a reference.
pub(crate) unsafe fn retain<I: vst3::Interface>(p: *mut I) -> Option<ComPtr<I>> {
    // SAFETY: The caller guarantees `p` is null or a live interface pointer for the duration of
    // this call; `to_com_ptr` adds the reference we keep.
    unsafe { ComRef::from_raw(p) }.map(|r| r.to_com_ptr())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn utf16_decodes_and_never_splits_a_pair() {
        let mut b = [0u16; 8];
        utf16_into(&mut b, "\u{b5}");
        assert_eq!(&b[..2], &[0xB5, 0]);
        utf16_into(&mut b, "\u{1F600}");
        assert_eq!(&b[..3], &[0xD83D, 0xDE00, 0]);
        let mut small = [0u16; 2];
        utf16_into(&mut small, "\u{1F600}");
        assert_eq!(small, [0, 0]);
    }

    #[test]
    fn c8_cuts_on_a_char_boundary() {
        let mut b = [0 as c_char; 3];
        c8_into(&mut b, "a\u{b5}");
        assert_eq!(b, [b'a' as c_char, 0, 0]);
    }

    #[test]
    fn units_follow_group_paths() {
        let build = |groups: &[&str]| {
            let tree = UnitTree::build(groups.iter().copied());
            (tree.units, tree.param_unit)
        };
        let (units, map) = build(&["", "Osc/A", "Osc", "/Osc//A/"]);
        assert_eq!(units.len(), 3);
        let osc = units.iter().find(|u| u.name == "Osc").unwrap();
        let a = units.iter().find(|u| u.name == "A").unwrap();
        assert_eq!(map, vec![0, a.id, osc.id, a.id]);
        assert_eq!((osc.parent, a.parent), (0, osc.id));
        assert!(units.iter().skip(1).all(|u| u.id > 0));
        // Same groups, same ids, whatever order they arrive in.
        let (again, _) = build(&["Osc/A", "Osc"]);
        assert_eq!(again, units);
    }

    #[test]
    fn unit_ids_are_unique_and_positive() {
        let groups: Vec<String> = (0..2000).map(|i| format!("G{i}")).collect();
        let tree = UnitTree::build(groups.iter().map(String::as_str));
        let ids: std::collections::HashSet<i32> = tree.units.iter().map(|u| u.id).collect();
        assert_eq!(ids.len(), tree.units.len());
        assert!(tree.units.iter().skip(1).all(|u| u.id > 0));
    }
}
