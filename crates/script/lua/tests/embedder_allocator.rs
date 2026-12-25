//! Verifies that `kontra-lua` (linked with default features) does NOT hijack
//! `#[global_allocator]` — an embedder can install its own counting allocator —
//! and that audio-mode runaway interrupts perform zero heap allocations.

#![allow(unsafe_code, clippy::unwrap_used, clippy::expect_used)]

use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;

use kontra_lua::{Callbacks, compile};
use kontra_vm::{Foreign, HostApi, HostCall, HostValue, Step};

struct CountingAlloc;

thread_local! {
    static COUNTING: Cell<bool> = const { Cell::new(false) };
    static FAIL_ALLOCS: Cell<bool> = const { Cell::new(false) };
    static ALLOCS: Cell<u64> = const { Cell::new(0) };
}

// SAFETY: Delegates directly to `System` with identical layout contracts; returns
// null when `FAIL_ALLOCS` is armed to simulate a completely exhausted RT arena.
unsafe impl GlobalAlloc for CountingAlloc {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        if COUNTING.with(Cell::get) {
            ALLOCS.with(|n| n.set(n.get() + 1));
        }
        if FAIL_ALLOCS.with(Cell::get) {
            return std::ptr::null_mut();
        }
        // SAFETY: forwarded to `System::alloc`.
        unsafe { System.alloc(layout) }
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        // SAFETY: forwarded to `System::dealloc`.
        unsafe { System.dealloc(ptr, layout) }
    }

    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        if COUNTING.with(Cell::get) {
            ALLOCS.with(|n| n.set(n.get() + 1));
        }
        if FAIL_ALLOCS.with(Cell::get) {
            return std::ptr::null_mut();
        }
        // SAFETY: forwarded to `System::alloc_zeroed`.
        unsafe { System.alloc_zeroed(layout) }
    }

    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        if COUNTING.with(Cell::get) {
            ALLOCS.with(|n| n.set(n.get() + 1));
        }
        if FAIL_ALLOCS.with(Cell::get) {
            return std::ptr::null_mut();
        }
        // SAFETY: forwarded to `System::realloc`.
        unsafe { System.realloc(ptr, layout, new_size) }
    }
}

#[global_allocator]
static EMBEDDER_ALLOC: CountingAlloc = CountingAlloc;

struct ArmingHost {
    armed: bool,
}

impl HostApi for ArmingHost {
    fn call(&mut self, call: HostCall<'_>) -> HostValue {
        if call.action == kontra_vm::Action::EngineMs {
            // Arm right after prelude's event-table setup and immediately before
            // the runaway loop: any allocation inside the interrupt or unwind
            // path will both increment `ALLOCS` and hit a null-returning OOM.
            ALLOCS.with(|n| n.set(0));
            COUNTING.with(|c| c.set(true));
            FAIL_ALLOCS.with(|f| f.set(true));
            self.armed = true;
        }
        HostValue::Int(1)
    }
}

#[test]
fn embedder_keeps_global_allocator_and_audio_timeout_does_zero_heap_allocs() {
    let source = "function onNote(e) getTime() local s = 0 while true do s = s + 1 end end";
    let mut machine = compile(source, &[], &[]).unwrap().machine();

    let co = machine.start(Callbacks::NOTE, 0).unwrap();
    let mut host = ArmingHost { armed: false };
    let step = machine.run(co, &mut host);
    FAIL_ALLOCS.with(|f| f.set(false));
    COUNTING.with(|c| c.set(false));

    let heap_allocs = ALLOCS.with(Cell::get);
    assert!(host.armed, "getTime() must arm the zero-alloc/OOM guard");
    assert_eq!(step, Step::Done);
    assert_eq!(machine.faults().bad_code, 1);
    assert_eq!(machine.faults().last_error.as_str(), "script ran too long");
    assert_eq!(
        heap_allocs, 0,
        "audio-mode runaway interrupt must perform zero heap allocations even on exhausted heap, saw {heap_allocs}"
    );
}
