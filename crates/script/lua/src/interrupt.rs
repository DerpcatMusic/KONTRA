//! A strided interrupt. Luau calls its interrupt at every safepoint (loop back
//! edge, call, return), and mlua runs each call through its whole callback
//! wrapper: 14% of AO Strings Pizzicato 2's load. This hook counts safepoints
//! and enters mlua's (and so the runaway check) once every [`STRIDE`].
//!
//! For audio-thread callbacks without a wall-clock deadline (`!ui`), checkpoint
//! counting runs entirely in thread-local `Cell`s without entering mlua's Rust
//! closure or performing any atomic RMWs.

// An FFI module (09-BUILD.md §1.8): each unsafe block carries its SAFETY note.
#![allow(unsafe_code)]

use std::cell::Cell;
use std::ffi::c_int;
use std::sync::OnceLock;

use mlua::{Lua, ffi};

/// Safepoints per call of mlua's interrupt; its callback counts this many.
pub(crate) const STRIDE: u32 = 64;

type Hook = unsafe extern "C-unwind" fn(*mut ffi::lua_State, c_int);

/// mlua's interrupt for the one callback type `state` installs.
static MLUA: OnceLock<Hook> = OnceLock::new();

thread_local! {
    /// Safepoints until the next checkpoint evaluation.
    static LEFT: Cell<u32> = const { Cell::new(STRIDE) };
    static EVERY: Cell<u32> = const { Cell::new(STRIDE) };
    static PAST: Cell<bool> = const { Cell::new(false) };
    /// What the next checkpoint stands for: the countdown that just ran out.
    static STEP: Cell<u32> = const { Cell::new(STRIDE) };
    static CAN_YIELD: Cell<bool> = const { Cell::new(true) };
    /// Audio-mode checkpoint counter and ceiling for zero-alloc timeout unwinding.
    /// `u32::MAX` disables the C-hook fast timeout (load/save/reset paths use
    /// mlua's full stack-trace error formatter).
    static AUDIO_USED: Cell<u32> = const { Cell::new(0) };
    static AUDIO_LIMIT: Cell<u32> = const { Cell::new(u32::MAX) };
    /// True when the active run also enforces a wall-clock slice deadline (`ui`).
    static AUDIO_HAS_DEADLINE: Cell<bool> = const { Cell::new(false) };
    /// Set when an audio-mode callback exceeded its checkpoint budget and was
    /// unwound via zero-alloc `lua_yield` rather than raising a formatted error.
    static AUDIO_TIMED_OUT: Cell<bool> = const { Cell::new(false) };
}

/// Arms zero-alloc audio-mode checkpoint enforcement for the active resume.
pub(crate) fn begin_audio_budget(used: u32, limit: u32, has_deadline: bool) {
    AUDIO_USED.with(|u| u.set(used));
    AUDIO_LIMIT.with(|l| l.set(limit));
    AUDIO_HAS_DEADLINE.with(|d| d.set(has_deadline));
    AUDIO_TIMED_OUT.with(|t| t.set(false));
}

/// Disarms audio-mode checkpoint enforcement after a resume ends.
pub(crate) fn end_audio_budget() {
    AUDIO_LIMIT.with(|l| l.set(u32::MAX));
    AUDIO_HAS_DEADLINE.with(|d| d.set(false));
}

/// Current checkpoint count for the active audio-mode resume.
pub(crate) fn audio_used() -> u32 {
    AUDIO_USED.with(Cell::get)
}

/// Returns whether the active audio-mode resume timed out via zero-alloc yield.
pub(crate) fn is_audio_timed_out() -> bool {
    AUDIO_TIMED_OUT.with(Cell::get)
}

/// Takes and clears the audio-mode timeout flag after a resume ends.
pub(crate) fn take_audio_timeout() -> bool {
    AUDIO_TIMED_OUT.with(Cell::take)
}

/// Safepoints per call where Luau cannot yield and the slice is spent.
const BLIND: u32 = 64;

/// Safepoints per call of mlua's interrupt from now on. A run that must
/// yield checks often at first (one host call can take tens of
/// microseconds), then at every safepoint once its slice is spent: Luau can
/// yield only at some of them (a loop edge, not inside a C call), and a loop
/// with a fixed count of safepoints per turn would otherwise keep landing
/// on the others.
pub(crate) fn set_stride(every: u32) {
    let every = every.max(1);
    EVERY.with(|e| e.set(every));
    LEFT.with(|l| l.set(every));
    STEP.with(|s| s.set(every));
}

/// The run's slice is spent: from now on only the safepoints Luau can yield
/// at reach mlua's interrupt. The pattern matcher (`string.find`, `gmatch`)
/// fires the interrupt at every step, inside a C call that cannot yield; a
/// long match is hundreds of thousands of refused requests, and each one that
/// ran the callback cost more than the match itself.
pub(crate) fn set_past(past: bool) {
    PAST.with(|p| p.set(past));
    if past {
        LEFT.with(|l| l.set(1));
        STEP.with(|s| s.set(1));
    }
}

/// What each call of mlua's interrupt stands for now.
pub(crate) fn stride() -> u32 {
    STEP.with(Cell::get)
}

unsafe extern "C-unwind" fn strided(state: *mut ffi::lua_State, gc: c_int) {
    if gc >= 0 {
        crate::probe::gc_edge();
    }
    // The pattern matcher fires this at every step: the common case is one
    // counter, down by one.
    let left = LEFT.with(Cell::get);
    if left > 1 {
        LEFT.with(|l| l.set(left - 1));
        return;
    }
    // Zero-alloc audio-mode runaway guard: handle budget accounting directly
    // in thread-locals without entering mlua's lock/closure when no wall-clock
    // deadline is active (`!ui`).
    let audio_limit = AUDIO_LIMIT.with(Cell::get);
    if audio_limit != u32::MAX {
        let already = AUDIO_TIMED_OUT.with(Cell::get);
        let used = AUDIO_USED.with(|u| {
            let next = u.get().saturating_add(STEP.with(Cell::get));
            u.set(next);
            next
        });
        if !already && used <= audio_limit {
            if !AUDIO_HAS_DEADLINE.with(Cell::get) {
                let every = EVERY.with(Cell::get);
                LEFT.with(|l| l.set(every));
                STEP.with(|s| s.set(every));
                return;
            }
        } else {
            AUDIO_TIMED_OUT.with(|t| t.set(true));
            // SAFETY: `state` is the running thread, as Luau passes it.
            let yieldable = unsafe { ffi::lua_isyieldable(state) } != 0;
            CAN_YIELD.with(|y| y.set(yieldable));
            if yieldable {
                // SAFETY: `lua_isyieldable(state) != 0` was just verified above.
                unsafe { ffi::lua_yield(state, 0) };
                return;
            }
        }
    }
    // SAFETY: `state` is the running thread, as Luau passes it.
    let yieldable = unsafe { ffi::lua_isyieldable(state) } != 0;
    CAN_YIELD.with(|y| y.set(yieldable));
    if let Some(hook) = MLUA.get() {
        // SAFETY: mlua's own interrupt, called as Luau would call it. It
        // counts the safepoints since the last call (`stride`) toward the
        // runaway limit at every one, and asks to yield only where
        // `can_yield` says Luau can.
        unsafe { hook(state, gc) };
    }
    // Past the slice, a safepoint Luau can yield at reaches the callback at
    // once; the rest (inside a C call: a sort comparator, a pattern match)
    // are counted in strides, so a runaway there still ends.
    let next = match (PAST.with(Cell::get), can_yield()) {
        (true, true) => 1,
        (true, false) => BLIND,
        (false, _) => EVERY.with(Cell::get),
    };
    LEFT.with(|l| l.set(next));
    STEP.with(|s| s.set(next));
}

/// Whether Luau can yield at the safepoint that called the interrupt.
pub(crate) fn can_yield() -> bool {
    CAN_YIELD.with(Cell::get)
}

/// Puts [`strided`] in front of the interrupt `set_interrupt` installed. A
/// hook other than the first one seen is left as it is.
pub(crate) fn install(lua: &Lua) -> mlua::Result<()> {
    // SAFETY: `lua_callbacks` is the state's own callback table, read and
    // written on the thread that owns the state while mlua holds its lock.
    unsafe {
        lua.exec_raw::<()>((), |state| {
            let callbacks = ffi::lua_callbacks(state);
            if let Some(hook) = (*callbacks).interrupt
                && *MLUA.get_or_init(|| hook) as usize == hook as usize
            {
                (*callbacks).interrupt = Some(strided);
            }
        })
    }
}
