//! The engine lent to `__host` and its native fast-path helpers for one resume.
//!
//! Functions are registered once per state as raw Luau C functions (bypassing
//! mlua's per-call 13-tuple `FromLuaMulti`/`ToLua` marshalling and closure
//! wrappers). A thread-local pointer exposes the active [`Lent`] for the
//! duration of `Machine::run`, avoiding `Arc` + atomic RMWs per resume/call.

// FFI and lifetime-erased lending (09-BUILD.md §1.8): each unsafe block carries its SAFETY note.
#![allow(unsafe_code)]

use std::cell::Cell;
use std::ffi::c_int;
use std::mem::MaybeUninit;
use std::ptr;

use kontra_vm::{Action, Faults, HostApi, HostCall, HostValue, TEXT_CAPACITY, Text};
use mlua::{Function, Lua, Table, ffi};

use crate::MidiFlags;

/// What a resume lends: the host, the running callback's context, the
/// pre-allocated coroutine slot pool + occupancy bitset, reusable text scratch,
/// and live MIDI flags so native C helpers never allocate or re-enter Lua.
pub(crate) struct Lent<'a> {
    pub host: &'a mut dyn HostApi,
    pub slots: &'a mut [crate::Slot],
    pub busy: &'a mut [u64],
    pub faults: &'a mut Faults,
    pub next_cb_id: &'a mut u32,
    pub text_out: &'a mut Text,
    pub midi_flags: &'a mut MidiFlags,
    pub midi_dirty: bool,
    pub has_spawned: bool,
    pub base_context: u64,
    pub context: u64,
    pub ui: bool,
    pub active_cb_id: u32,
}

thread_local! {
    /// Active [`Lent`] for this thread while `Machine::run` executes; null outside [`lend`].
    static CURRENT_LEND: Cell<*mut ()> = const { Cell::new(ptr::null_mut()) };
}

/// Runs `f` with `lent` reachable from [`with`] on this thread.
#[inline]
pub(crate) fn lend<R>(lent: &mut Lent<'_>, f: impl FnOnce() -> R) -> R {
    struct Restore(*mut ());
    impl Drop for Restore {
        fn drop(&mut self) {
            CURRENT_LEND.with(|c| c.set(self.0));
        }
    }
    let prev = CURRENT_LEND.with(|c| c.replace(ptr::from_mut(lent).cast()));
    debug_assert!(prev.is_null(), "a lend inside a lend");
    let _restore = Restore(prev);
    f()
}

/// Runs `f` on the active [`Lent`], or returns `None` outside [`lend`].
#[inline]
pub(crate) fn with<R>(f: impl FnOnce(&mut Lent<'_>) -> R) -> Option<R> {
    let raw = CURRENT_LEND.with(Cell::get).cast::<Lent<'_>>();
    // SAFETY: a non-null pointer was installed by `lend` from a `&mut Lent`
    // that strictly outlives `f` and is restored (even on unwind) before `lend`
    // returns. `lend` makes no other use of `Lent` while `f` runs, and all
    // native callbacks execute synchronously on the same thread; the host
    // never re-enters Lua.
    let lent = unsafe { raw.as_mut()? };
    Some(f(lent))
}

/// Installs the raw Luau C host bridge functions once per state and returns `__host`.
pub(crate) fn register_native_fns(lua: &Lua, globals: &Table) -> Option<Function> {
    // SAFETY: all function pointers are `unsafe extern "C-unwind" fn(*mut lua_State) -> c_int`
    // matching Luau's `lua_CFunction` ABI and never retain pointers past their call.
    let host = unsafe { lua.create_c_function(raw_host) }.ok()?;
    let _ = globals.raw_set("__native_host", &host);
    if let Ok(f) = unsafe { lua.create_c_function(raw_note_info) } {
        let _ = globals.raw_set("__note_info", f);
    }
    if let Ok(f) = unsafe { lua.create_c_function(raw_cc_info) } {
        let _ = globals.raw_set("__cc_info", f);
    }
    if let Ok(f) = unsafe { lua.create_c_function(raw_set_midi_flag) } {
        let _ = globals.raw_set("__set_midi_flag", f);
    }
    if let Ok(f) = unsafe { lua.create_c_function(raw_mark_spawned) } {
        let _ = globals.raw_set("__mark_spawned", f);
    }
    Some(host)
}

#[derive(Clone, Copy)]
enum HostRet {
    Nil,
    Num(f64),
    Text,
}

#[inline]
fn query_or_call(lent: &mut Lent<'_>, action: Action, ints: &[i64]) -> Option<f64> {
    if let Some(v) = lent.host.query(action, ints) {
        return Some(f64::from(v));
    }
    lent.text_out.clear();
    match lent.host.call(HostCall {
        action,
        context: lent.context,
        ints,
        texts: &[],
        cells: &mut [],
        text_cells: &mut [],
        text_out: lent.text_out,
    }) {
        HostValue::Int(i) => Some(f64::from(i)),
        HostValue::Real(r) => Some(r),
        HostValue::Nothing | HostValue::Wait(_) | HostValue::Text => None,
    }
}

#[inline]
fn split_midi_channel(raw: Option<f64>) -> (f64, f64) {
    let ch_across = raw.unwrap_or(0.0).max(0.0);
    ((ch_across % 16.0) + 1.0, (ch_across / 16.0).floor() + 1.0)
}

#[inline]
unsafe fn push_opt_num(state: *mut ffi::lua_State, v: Option<f64>) {
    match v {
        // SAFETY: `state` is a valid Luau thread with stack headroom within `LUA_MINSTACK`.
        Some(n) => unsafe { ffi::lua_pushnumber(state, n) },
        None => unsafe { ffi::lua_pushnil(state) },
    }
}

#[cold]
#[inline(never)]
fn text_from_lossy_bytes(bytes: &[u8]) -> Text {
    Text::from_str_cut(&String::from_utf8_lossy(bytes)).0
}

#[cold]
#[inline(never)]
unsafe fn push_lent_text(state: *mut ffi::lua_State) -> c_int {
    let mut buf = [0u8; TEXT_CAPACITY];
    let len = with(|lent| {
        let src = lent.text_out.as_str().as_bytes();
        let n = src.len().min(buf.len());
        if let (Some(dst), Some(s)) = (buf.get_mut(..n), src.get(..n)) {
            dst.copy_from_slice(s);
        }
        n
    })
    .unwrap_or(0);
    // `&mut Lent` is dropped before calling `lua_pushlstring` (which may unwind on OOM).
    // SAFETY: `buf[..len]` is valid initialized memory and `state` is the active Luau thread.
    unsafe { ffi::lua_pushlstring(state, buf.as_ptr().cast(), len) };
    1
}

/// Raw Luau C implementation of `__host(action, ...)`.
unsafe extern "C-unwind" fn raw_host(state: *mut ffi::lua_State) -> c_int {
    // SAFETY: `state` is a valid Luau thread passed by the VM.
    let mut top = unsafe { ffi::lua_gettop(state) };
    while top > 0 && unsafe { ffi::lua_type(state, top) } == ffi::LUA_TNIL {
        top -= 1;
    }
    if top == 0 {
        unsafe { ffi::lua_pushnil(state) };
        return 1;
    }
    let mut isnum: c_int = 0;
    let id_f = unsafe { ffi::lua_tonumberx(state, 1, &mut isnum) };
    if isnum == 0 {
        unsafe { ffi::lua_pushnil(state) };
        return 1;
    }
    let Some(action) = Action::from_id(id_f as u16) else {
        unsafe { ffi::lua_pushnil(state) };
        return 1;
    };

    let mut ints = [0i64; 12];
    let mut texts = [MaybeUninit::<Text>::uninit(); 4];
    let mut n_int = 0usize;
    let mut n_text = 0usize;

    let mut idx = 2;
    while idx <= top {
        let ty = unsafe { ffi::lua_type(state, idx) };
        if ty == ffi::LUA_TSTRING {
            if let Some(slot) = texts.get_mut(n_text) {
                let mut len = 0usize;
                // SAFETY: `lua_type == LUA_TSTRING`, so `lua_tolstring` does not mutate or allocate.
                let ptr = unsafe { ffi::lua_tolstring(state, idx, &mut len) };
                let bytes = if ptr.is_null() || len == 0 {
                    &[]
                } else {
                    // SAFETY: Luau guarantees `ptr` points to `len` valid bytes while on stack.
                    unsafe { std::slice::from_raw_parts(ptr.cast::<u8>(), len) }
                };
                let t = match std::str::from_utf8(bytes) {
                    Ok(s) => Text::from_str_cut(s).0,
                    Err(_) => text_from_lossy_bytes(bytes),
                };
                slot.write(t);
                n_text += 1;
            }
        } else if let Some(slot) = ints.get_mut(n_int) {
            let as_f64 = match ty {
                ffi::LUA_TNUMBER => unsafe { ffi::lua_tonumber(state, idx) },
                ffi::LUA_TBOOLEAN => {
                    f64::from(u8::from(unsafe { ffi::lua_toboolean(state, idx) } != 0))
                }
                _ => 0.0,
            };
            *slot = if action == Action::EffectKnob && n_int == 4 {
                i64::from((as_f64 as f32).to_bits())
            } else {
                as_f64 as i64
            };
            n_int += 1;
        }
        idx += 1;
    }

    let ints_slice = ints.get(..n_int).unwrap_or_default();
    // SAFETY: `texts[..n_text]` was initialized via `slot.write(...)` above, and `n_text <= 4`.
    let texts_slice = unsafe { std::slice::from_raw_parts(texts.as_ptr().cast::<Text>(), n_text) };

    let ret = with(|lent| {
        if action == Action::CallbackId && lent.active_cb_id != 0 {
            return HostRet::Num(f64::from(lent.active_cb_id));
        }
        if n_text == 0 {
            if action == Action::NumGroups && n_int == 0 {
                let g = lent.host.groups();
                if g >= 0 {
                    return HostRet::Num(g as f64);
                }
            }
            if let Some(v) = lent.host.query(action, ints_slice) {
                return HostRet::Num(f64::from(v));
            }
        }
        lent.text_out.clear();
        match lent.host.call(HostCall {
            action,
            context: lent.context,
            ints: ints_slice,
            texts: texts_slice,
            cells: &mut [],
            text_cells: &mut [],
            text_out: lent.text_out,
        }) {
            HostValue::Nothing | HostValue::Wait(_) => HostRet::Nil,
            HostValue::Int(i) => HostRet::Num(f64::from(i)),
            HostValue::Real(r) => HostRet::Num(r),
            HostValue::Text => HostRet::Text,
        }
    })
    .unwrap_or(HostRet::Nil);

    match ret {
        HostRet::Nil => {
            unsafe { ffi::lua_pushnil(state) };
            1
        }
        HostRet::Num(n) => {
            unsafe { ffi::lua_pushnumber(state, n) };
            1
        }
        HostRet::Text => unsafe { push_lent_text(state) },
    }
}

/// Fused note/release event header query: returns `(id, channel, input, note, velocity)`
/// in a single C crossing, preserving exact `HostApi` call order.
unsafe extern "C-unwind" fn raw_note_info(state: *mut ffi::lua_State) -> c_int {
    // SAFETY: `state` is the active Luau thread.
    let is_release = unsafe { ffi::lua_gettop(state) >= 1 && ffi::lua_toboolean(state, 1) != 0 };
    let res = with(|lent| {
        let id = query_or_call(lent, Action::EventId, &[]);
        let (ch, inp) = split_midi_channel(query_or_call(lent, Action::MidiChannel, &[]));
        let note = query_or_call(lent, Action::EventNote, &[]);
        let vel = if is_release {
            query_or_call(lent, Action::GetEventPar, &[id.unwrap_or(0.0) as i64, 27])
        } else {
            query_or_call(lent, Action::EventVelocity, &[])
        };
        (id, ch, inp, note, vel)
    });
    match res {
        Some((id, ch, inp, note, vel)) => unsafe {
            push_opt_num(state, id);
            ffi::lua_pushnumber(state, ch);
            ffi::lua_pushnumber(state, inp);
            push_opt_num(state, note);
            push_opt_num(state, vel);
        },
        None => unsafe {
            for _ in 0..5 {
                ffi::lua_pushnil(state);
            }
        },
    }
    5
}

/// Fused controller event header query: returns `(cc, channel, input, value, filtered)`
/// in a single C crossing, only querying `Action::Cc` when needed by the active handlers.
unsafe extern "C-unwind" fn raw_cc_info(state: *mut ffi::lua_State) -> c_int {
    // SAFETY: `state` is the active Luau thread.
    let top = unsafe { ffi::lua_gettop(state) };
    let has_cc = top >= 1 && unsafe { ffi::lua_toboolean(state, 1) != 0 };
    let has_pb = top >= 2 && unsafe { ffi::lua_toboolean(state, 2) != 0 };
    let has_at = top >= 3 && unsafe { ffi::lua_toboolean(state, 3) != 0 };
    let has_pc = top >= 4 && unsafe { ffi::lua_toboolean(state, 4) != 0 };

    let res = with(|lent| {
        let cc = query_or_call(lent, Action::CcNum, &[]);
        let (ch, inp) = split_midi_channel(query_or_call(lent, Action::MidiChannel, &[]));
        let cc_i = cc.map(|v| v as i64);
        let (val, filtered) = match cc_i {
            Some(128) => (
                if has_pb {
                    query_or_call(lent, Action::Cc, &[128])
                } else {
                    None
                },
                false,
            ),
            Some(129) => (
                if has_at {
                    query_or_call(lent, Action::Cc, &[129])
                } else {
                    None
                },
                false,
            ),
            Some(130) => (
                if has_pc {
                    query_or_call(lent, Action::Cc, &[130])
                } else {
                    None
                },
                false,
            ),
            Some(6 | 38) if !lent.midi_flags.data_entry_as_cc => (None, true),
            Some(98 | 99) if !lent.midi_flags.nrpn_as_cc => (None, true),
            Some(100 | 101) if !lent.midi_flags.rpn_as_cc => (None, true),
            Some(c) => {
                let v = if has_cc {
                    query_or_call(lent, Action::Cc, &[c])
                } else if c == 64 {
                    query_or_call(lent, Action::Cc, &[64])
                } else {
                    None
                };
                (v, false)
            }
            None => (
                if has_cc {
                    query_or_call(lent, Action::Cc, &[0])
                } else {
                    None
                },
                false,
            ),
        };
        (cc, ch, inp, val, filtered)
    });

    match res {
        Some((cc, ch, inp, val, filtered)) => unsafe {
            push_opt_num(state, cc);
            ffi::lua_pushnumber(state, ch);
            ffi::lua_pushnumber(state, inp);
            push_opt_num(state, val);
            ffi::lua_pushboolean(state, c_int::from(filtered));
        },
        None => unsafe {
            for _ in 0..4 {
                ffi::lua_pushnil(state);
            }
            ffi::lua_pushboolean(state, 0);
        },
    }
    5
}

/// Records an `enable_*_as_cc` mutation directly in [`Lent`] so `Machine::run`
/// skips three Lua table reads per callback unless a flag actually changed.
unsafe extern "C-unwind" fn raw_set_midi_flag(state: *mut ffi::lua_State) -> c_int {
    // SAFETY: `state` is the active Luau thread.
    if unsafe { ffi::lua_gettop(state) } >= 2 {
        let which = unsafe { ffi::lua_tonumber(state, 1) } as i32;
        let enable = unsafe { ffi::lua_toboolean(state, 2) } != 0;
        let _ = with(|lent| {
            let changed = match which {
                0 => {
                    let prev = lent.midi_flags.data_entry_as_cc;
                    lent.midi_flags.data_entry_as_cc = enable;
                    prev != enable
                }
                1 => {
                    let prev = lent.midi_flags.nrpn_as_cc;
                    lent.midi_flags.nrpn_as_cc = enable;
                    prev != enable
                }
                2 => {
                    let prev = lent.midi_flags.rpn_as_cc;
                    lent.midi_flags.rpn_as_cc = enable;
                    prev != enable
                }
                _ => false,
            };
            if changed {
                lent.midi_dirty = true;
            }
        });
    }
    0
}

/// Marks that `__spawned` received an entry during this resume so `Machine::run`
/// skips the `__spawned` Lua table length check on every non-spawning callback.
unsafe extern "C-unwind" fn raw_mark_spawned(_state: *mut ffi::lua_State) -> c_int {
    let _ = with(|lent| {
        lent.has_spawned = true;
    });
    0
}
