//! A steady-state callback neither allocates from the system heap nor waits
//! on a lock another thread holds, while that thread loads other scripts.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use kontra_lua::{Callbacks, alloc, compile, probe};
use kontra_vm::{Foreign, HostApi, HostCall, HostValue, Step};

#[global_allocator]
static ROUTED: alloc::Routed = alloc::Routed;

struct Host;

impl HostApi for Host {
    fn call(&mut self, _: HostCall<'_>) -> HostValue {
        HostValue::Int(1)
    }
}

/// Builds a few thousand tables per load, and frees them as it drops.
const LOADER: &str = "local t = {} for i = 1, 20000 do t[i] = {i, tostring(i)} end";

#[test]
fn callbacks_take_no_system_memory_and_wait_on_no_lock_while_another_script_loads() {
    let source = "function onNote(e) local t = {} for i = 1, 200 do t[i] = {i, e.note} end end";
    let mut machine = compile(source, &[], &[]).unwrap().machine();
    let stop = Arc::new(AtomicBool::new(false));
    let loader = {
        let stop = Arc::clone(&stop);
        std::thread::spawn(move || {
            let mut loads = 0u32;
            while !stop.load(Ordering::Relaxed) || loads < 20 {
                drop(compile(LOADER, &[], &[]));
                loads += 1;
            }
            loads
        })
    };
    // Warm up: the state's first notes size its tables and the arena.
    for _ in 0..50 {
        let co = machine.start(Callbacks::NOTE, 0).unwrap();
        assert_eq!(machine.run(co, &mut Host), Step::Done);
    }
    let spills = alloc::spills();
    let sys_allocs = alloc::audio_system_allocs();
    let _ = probe::take();
    for i in 0..2000 {
        if i % 8 == 0 {
            machine.begin_block();
        }
        let co = machine.start(Callbacks::NOTE, 0).unwrap();
        assert_eq!(machine.run(co, &mut Host), Step::Done);
    }
    let seen = probe::take();
    stop.store(true, Ordering::Relaxed);
    let loads = loader.join().unwrap();
    assert!(loads >= 20, "the loader ran {loads} loads");
    assert!(seen.allocs > 0, "the callbacks allocate in Lua: {seen:?}");
    assert_eq!(
        alloc::spills(),
        spills,
        "audio allocations went to the system heap"
    );
    assert_eq!(
        alloc::audio_system_allocs(),
        sys_allocs,
        "Mode::Audio must never call System.alloc"
    );
    assert_eq!(
        seen.waits, 0,
        "the audio thread waited on another thread: {seen:?}"
    );
}

#[test]
fn many_concurrent_states_use_isolated_arenas_without_contention() {
    let source = "function onNote(e) local t = {} for i = 1, 50 do t[i] = {i, e.note} end end";
    let compiled = compile(source, &[], &[]).unwrap();
    let mut machines: Vec<_> = (0..80).map(|_| compiled.machine()).collect();
    for m in &mut machines {
        let co = m.start(Callbacks::NOTE, 0).unwrap();
        assert_eq!(m.run(co, &mut Host), Step::Done);
    }
    let sys_before = alloc::audio_system_allocs();
    let spills_before = alloc::spills();
    let _ = probe::take();
    for round in 0..10 {
        for m in &mut machines {
            if round % 2 == 0 {
                m.begin_block();
            }
            let co = m.start(Callbacks::NOTE, 0).unwrap();
            assert_eq!(m.run(co, &mut Host), Step::Done);
            assert_eq!(m.faults().bad_code, 0);
        }
    }
    let seen = probe::take();
    assert_eq!(alloc::audio_system_allocs(), sys_before);
    assert_eq!(alloc::spills(), spills_before);
    assert_eq!(seen.waits, 0);
}

#[test]
fn cross_thread_dealloc_never_spins_against_audio_thread() {
    let arena = alloc::Claim::arena();
    arena.reserve(8 << 20);
    let mut batches: Vec<Vec<Vec<u8>>> = Vec::new();
    for _ in 0..64 {
        let _load = arena.load();
        let batch: Vec<Vec<u8>> = (0..64).map(|_| vec![42u8; 4096]).collect();
        batches.push(batch);
    }
    let drop_handle = std::thread::spawn(move || {
        for batch in batches {
            drop(batch);
            std::thread::yield_now();
        }
    });
    let sys_before = alloc::audio_system_allocs();
    let _ = probe::take();
    {
        let _audio = arena.audio();
        for _ in 0..512 {
            let v = vec![7u8; 1024];
            std::hint::black_box(&v);
        }
    }
    let seen = probe::take();
    drop_handle.join().unwrap();
    assert_eq!(alloc::audio_system_allocs(), sys_before);
    assert_eq!(seen.waits, 0);
}

#[test]
fn audio_arena_exhaustion_fails_soft_without_system_alloc() {
    let arena = alloc::Claim::arena();
    arena.reserve(4 << 20);
    let sys_before = alloc::audio_system_allocs();
    let spills_before = alloc::spills();
    {
        let _audio = arena.audio();
        let mut big = Vec::<u8>::new();
        // Exceed 4 MiB granule without `grow`: Routed::alloc must refuse System.alloc
        // and let `try_reserve` return Err rather than touching the OS allocator.
        let err = big.try_reserve_exact(6 << 20);
        assert!(err.is_err(), "expected deterministic audio OOM, got Ok");
    }
    assert_eq!(alloc::audio_system_allocs(), sys_before);
    assert!(
        alloc::spills() > spills_before,
        "spill counter should record refused audio OOM"
    );
}

#[test]
fn audio_callbacks_step_gc_within_block_budget_without_oom() {
    let source =
        "function onNote(e) local t = {} for i = 1, 150 do t[i] = {i, tostring(i)} end end";
    let mut machine = compile(source, &[], &[]).unwrap().machine();
    let sys_before = alloc::audio_system_allocs();
    let spills_before = alloc::spills();
    for _ in 0..400 {
        machine.begin_block();
        let co = machine.start(Callbacks::NOTE, 0).unwrap();
        assert_eq!(machine.run(co, &mut Host), Step::Done);
        assert_eq!(machine.faults().bad_code, 0);
    }
    assert_eq!(alloc::audio_system_allocs(), sys_before);
    assert_eq!(alloc::spills(), spills_before);
}

#[test]
fn audio_mode_timeout_does_not_allocate_spill_or_abort() {
    struct ArmingHost {
        armed: bool,
        spills_at_loop: u64,
        sys_at_loop: u64,
    }
    impl HostApi for ArmingHost {
        fn call(&mut self, call: HostCall<'_>) -> HostValue {
            if call.action == kontra_vm::Action::EngineMs {
                let _ = probe::take();
                self.spills_at_loop = alloc::spills();
                self.sys_at_loop = alloc::audio_system_allocs();
                self.armed = true;
            }
            HostValue::Int(1)
        }
    }

    let source = "function onNote(e) getTime() local x = 0 while true do x = x + 1 end end";
    let mut machine = compile(source, &[], &[]).unwrap().machine();
    let mut host = ArmingHost {
        armed: false,
        spills_at_loop: 0,
        sys_at_loop: 0,
    };
    let co = machine.start(Callbacks::NOTE, 0).unwrap();
    let step = machine.run(co, &mut host);
    let seen = probe::take();
    assert!(
        host.armed,
        "getTime() must reset probe right before runaway loop"
    );
    assert_eq!(step, Step::Done);
    assert_eq!(machine.faults().bad_code, 1);
    assert_eq!(machine.faults().last_error.as_str(), "script ran too long");
    assert_eq!(
        seen.allocs, 0,
        "audio-mode timeout interrupt/unwind must allocate zero bytes on the audio thread: {seen:?}"
    );
    assert_eq!(seen.bytes, 0);
    assert_eq!(alloc::spills(), host.spills_at_loop);
    assert_eq!(alloc::audio_system_allocs(), host.sys_at_loop);
}

#[test]
fn audio_callback_runaway_alloc_hits_soft_memory_limit_without_abort() {
    let source = "function onNote(e) local t = {} local i = 1 while true do t[i] = {i, 'payload'} i = i + 1 end end";
    let mut machine = compile(source, &[], &[]).unwrap().machine();
    let sys_before = alloc::audio_system_allocs();
    let spills_before = alloc::spills();
    machine.begin_block();
    let co = machine.start(Callbacks::NOTE, 0).unwrap();
    let step = machine.run(co, &mut Host);
    assert_eq!(step, Step::Done);
    assert!(
        machine.faults().bad_code >= 1,
        "runaway Luau allocation must fail cleanly via catchable MemoryError"
    );
    assert_eq!(
        alloc::audio_system_allocs(),
        sys_before,
        "runaway Luau allocation must never fall back to System.alloc"
    );
    assert_eq!(
        alloc::spills(),
        spills_before,
        "soft memory_limit must fire before TLSF arena exhaustion/spill"
    );
}

/// What the routing global allocator adds to an allocation outside any Lua
/// scope (the rest of the plugin), against the system heap direct.
/// `cargo test --release -p kontra-lua --test realtime -- --ignored --nocapture`
#[test]
#[ignore = "a timing, not a check"]
fn routed_pass_through_cost() {
    use std::alloc::{GlobalAlloc, Layout, System};
    use std::hint::black_box;
    use std::time::Instant;
    // Live states, as a rack holds: KONTRA_STATES (default 2).
    let states: usize = std::env::var("KONTRA_STATES")
        .ok()
        .and_then(|n| n.parse().ok())
        .unwrap_or(2);
    let _states: Vec<_> = (0..states)
        .map(|_| compile("x = {1, 2, 3}", &[], &[]).unwrap())
        .collect();
    let layout = Layout::from_size_align(64, 8).unwrap();
    let time = |f: &dyn Fn()| {
        let t = Instant::now();
        for _ in 0..10_000_000 {
            f();
        }
        t.elapsed().as_nanos() as f64 / 1e7
    };
    // SAFETY: each block is freed with the layout it was allocated with.
    #[expect(unsafe_code, reason = "calls the allocators directly")]
    let (routed, system) = unsafe {
        (
            time(&|| std::alloc::dealloc(black_box(std::alloc::alloc(layout)), layout)),
            time(&|| System.dealloc(black_box(System.alloc(layout)), layout)),
        )
    };
    println!("{states} states, alloc+free of 64 B: routed {routed:.1} ns, system {system:.1} ns");
}
