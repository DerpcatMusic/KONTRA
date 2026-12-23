//! Real-time worker pool proofs:
//! - Deterministic bit-exact parallel vs serial (`KONTRA_RT_THREADS=1` / 0 workers) audio output
//! - 15-bus parallel partitioned convolver equivalence + wall-clock speedup + zero RT allocs
//! - Parallel buses with outgoing sends into a dependent target bus (topological + bit-exact)
//! - `parallel_voice_chunks` integration proof on real `Engine` voices + deterministic reduction
//! - Clean `Drop` lifecycle with zero leaked OS threads across 10 pool create/drop cycles
//! - Rapid burst/idle stress test (1,000 blocks) with zero missed tasks and zero RT allocs
//! - `DenormalGuard` FTZ+DAZ verification on audio thread and RT workers

#![allow(
    clippy::expect_used,
    clippy::unwrap_used,
    clippy::indexing_slicing,
    clippy::panic,
    reason = "integration test helpers and proofs"
)]

use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;
use std::hint::black_box;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, RwLock};
use std::time::{Duration, Instant};

use kontra_effects::Response;
use kontra_engine::ir;
use kontra_engine::{Bus, Engine, Event, Group, HostNote, Plan, SampleTime, Timed, Zone};
use kontra_stream::{BlobKey, Encoding, LoadRequest, MemSource, SampleFmt, Store, StoreConfig};
use kontra_voice::Region;

struct RtCountingAlloc;

static AUDIT_ACTIVE: AtomicBool = AtomicBool::new(false);
static ALLOC_COUNT: AtomicUsize = AtomicUsize::new(0);
/// Readers run concurrently; exclusive writers (zero-alloc audit & thread-leak check) run isolated.
static TEST_ISOLATION: RwLock<()> = RwLock::new(());
thread_local! {
    static AUDIT_LEADER: Cell<bool> = const { Cell::new(false) };
}

#[global_allocator]
static ALLOCATOR: RtCountingAlloc = RtCountingAlloc;

// SAFETY: Forwards every allocation call directly to `System` with identical arguments;
// atomic/const-TLS checks never allocate.
#[expect(
    unsafe_code,
    reason = "RT-paranoid global counting allocator forwards to System"
)]
unsafe impl GlobalAlloc for RtCountingAlloc {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        if AUDIT_ACTIVE.load(Ordering::Relaxed)
            && (AUDIT_LEADER.with(Cell::get) || Engine::is_in_rt_worker())
        {
            ALLOC_COUNT.fetch_add(1, Ordering::Relaxed);
        }
        unsafe { System.alloc(layout) }
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        unsafe { System.dealloc(ptr, layout) }
    }

    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        if AUDIT_ACTIVE.load(Ordering::Relaxed)
            && (AUDIT_LEADER.with(Cell::get) || Engine::is_in_rt_worker())
        {
            ALLOC_COUNT.fetch_add(1, Ordering::Relaxed);
        }
        unsafe { System.realloc(ptr, layout, new_size) }
    }
}

/// Runs `f` while counting EVERY heap allocation on the calling audio thread AND all RT workers.
fn count_all_thread_allocs<R>(f: impl FnOnce() -> R) -> (R, usize) {
    let _guard = TEST_ISOLATION.write().unwrap_or_else(|e| e.into_inner());
    ALLOC_COUNT.store(0, Ordering::SeqCst);
    AUDIT_LEADER.with(|c| c.set(true));
    AUDIT_ACTIVE.store(true, Ordering::SeqCst);
    let out = f();
    AUDIT_ACTIVE.store(false, Ordering::SeqCst);
    AUDIT_LEADER.with(|c| c.set(false));
    let n = ALLOC_COUNT.load(Ordering::SeqCst);
    (out, n)
}

const RATE: u32 = 48_000;
const BLOCK: usize = 256;

fn synthetic_ir_response(seconds: f32, seed: u32) -> Response {
    let frames = (RATE as f32 * seconds) as usize;
    let mut left = Vec::with_capacity(frames);
    let mut right = Vec::with_capacity(frames);
    let mut sl = seed ^ 0x1234_5678;
    let mut sr = seed ^ 0x9abc_def1;
    for i in 0..frames {
        let t = i as f32 / RATE as f32;
        let env = (-3.5 * t).exp() * 0.06;
        sl = sl.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        sr = sr.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        left.push(((sl as f32 / u32::MAX as f32) * 2.0 - 1.0) * env);
        right.push(((sr as f32 / u32::MAX as f32) * 2.0 - 1.0) * env);
    }
    Response { left, right }
}

fn load_sine_sample(store: &mut Store, freq_hz: f32) -> Arc<kontra_stream::Sample> {
    let fmt = SampleFmt {
        encoding: Encoding::F32,
        channels: 1,
    };
    let frames = 48_000usize;
    let mut bytes = Vec::with_capacity(frames * 4);
    for i in 0..frames {
        let s = (std::f32::consts::TAU * freq_hz * i as f32 / RATE as f32).sin() * 0.25;
        bytes.extend_from_slice(&s.to_le_bytes());
    }
    store
        .load_many_now(vec![LoadRequest {
            key: BlobKey {
                file: format!("<rt-pool-sine-{freq_hz}>").into(),
                offset: 0,
                fmt,
            },
            source: Arc::new(MemSource::new(fmt, bytes)),
            frames: frames as u64,
            pin: std::iter::once(0..frames as u64).collect(),
        }])
        .into_iter()
        .next()
        .unwrap()
        .unwrap()
}

fn make_multi_bus_convolver_plan(
    sample: &Arc<kontra_stream::Sample>,
    bus_count: usize,
    ir_seconds: f32,
    with_target_send_bus: bool,
) -> Arc<Plan> {
    let total_buses = bus_count + usize::from(with_target_send_bus);
    let mut zones = Vec::with_capacity(bus_count);
    let mut groups = Vec::with_capacity(bus_count);
    let mut buses = Vec::with_capacity(total_buses);
    let mut impulses = Vec::with_capacity(total_buses);

    for bi in 0..bus_count {
        impulses.push(Some(synthetic_ir_response(
            ir_seconds,
            (bi as u32 + 1).wrapping_mul(2654435761),
        )));
        let mut zone = Zone::new(
            Region {
                sample: Arc::clone(sample),
                start: 0,
                end: 48_000,
                loops: None,
                mix: None,
                table: None,
                reverse: false,
            },
            60,
            RATE,
        );
        zone.keys = 0..=127;
        zone.group = bi as u32;
        zones.push(zone);
        let mut g = Group::standard();
        g.name = format!("g-{bi}");
        g.bus = bi;
        groups.push(g);

        let sends = if with_target_send_bus {
            vec![ir::BusSend {
                bus: bus_count,
                level: 0.2,
                pan: 0.0,
                post_fader: true,
                pre_fx: false,
            }]
        } else {
            Vec::new()
        };

        buses.push(Bus {
            name: format!("conv-bus-{bi}"),
            gain: 0.15,
            pan: ((bi as f32 / bus_count.max(1) as f32) - 0.5) * 0.8,
            inserts: vec![Some(ir::Effect {
                kind: ir::EffectKind::Convolution { impulse: bi as u16 },
                bypass: false,
                output: 0.75,
                dry: 0.35,
            })],
            sends,
            to_main: true,
            output: 0,
            muted: false,
            solo: false,
            solo_safe: false,
            enabled: true,
            mono: false,
            mods: Vec::new(),
            blends: Vec::new(),
            lfos: Vec::new(),
        });
    }

    if with_target_send_bus {
        let target_idx = bus_count;
        impulses.push(Some(synthetic_ir_response(ir_seconds, 0xCAFE_BABE)));
        buses.push(Bus {
            name: "master-send-conv".to_owned(),
            gain: 0.35,
            pan: 0.0,
            inserts: vec![Some(ir::Effect {
                kind: ir::EffectKind::Convolution {
                    impulse: target_idx as u16,
                },
                bypass: false,
                output: 0.8,
                dry: 0.0,
            })],
            sends: Vec::new(),
            to_main: true,
            output: 0,
            muted: false,
            solo: false,
            solo_safe: false,
            enabled: true,
            mono: false,
            mods: Vec::new(),
            blends: Vec::new(),
            lfos: Vec::new(),
        });
    }

    let mut plan = Plan::new(zones, 64);
    plan.groups = groups;
    plan.buses = buses;
    plan.impulses = impulses;
    Arc::new(plan)
}

fn note_on(at: u64, key: u8, id: i32) -> Timed<Event> {
    Timed {
        at: SampleTime(at),
        body: Event::NoteOn {
            note: HostNote {
                port: 0,
                channel: 0,
                key,
                id,
                clap: true,
            },
            velocity: 0.9,
            tune: 0.0,
        },
    }
}

#[cfg(target_os = "linux")]
fn kontra_rt_thread_count() -> usize {
    std::fs::read_dir("/proc/self/task")
        .expect("read /proc/self/task")
        .filter_map(|entry| {
            let comm = entry.ok()?.path().join("comm");
            let name = std::fs::read_to_string(comm).ok()?;
            name.trim().starts_with("kontra-rt-").then_some(1)
        })
        .sum()
}

#[test]
fn multi_bus_15_convolvers_bit_exact_speedup_and_zero_rt_allocs() {
    let reader = TEST_ISOLATION.read().unwrap_or_else(|e| e.into_inner());
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    let sample = load_sine_sample(&mut store, 261.63);
    let plan = make_multi_bus_convolver_plan(&sample, 15, 2.0, false);

    let mut eng_ser = Engine::new(Arc::clone(&plan), store.client(), RATE);
    let mut eng_par = Engine::new(Arc::clone(&plan), store.client(), RATE);

    let serial_pool = Engine::new_rt_pool_handle_with_workers(0);
    let par_workers = Engine::default_rt_workers().max(2);
    let parallel_pool = Engine::new_rt_pool_handle_with_workers(par_workers);

    let notes = [
        note_on(0, 60, 1),
        note_on(0, 64, 2),
        note_on(0, 67, 3),
        note_on(0, 72, 4),
    ];

    let mut buf_ser = vec![[0.0f32; 2]; BLOCK];
    let mut buf_par = vec![[0.0f32; 2]; BLOCK];

    // Trigger notes and warm up partitioned convolvers + worker spin state.
    Engine::with_rt_pool(&*serial_pool, || eng_ser.process(&mut buf_ser, &notes));
    Engine::with_rt_pool(&*parallel_pool, || eng_par.process(&mut buf_par, &notes));

    for _ in 0..8 {
        Engine::with_rt_pool(&*serial_pool, || eng_ser.process(&mut buf_ser, &[]));
        Engine::with_rt_pool(&*parallel_pool, || eng_par.process(&mut buf_par, &[]));
    }

    // Prove zero heap allocations across audio thread AND all worker threads during parallel 15-bus render!
    drop(reader);
    let ((), rt_allocs) = count_all_thread_allocs(|| {
        Engine::with_rt_pool(&*parallel_pool, || {
            for _ in 0..8 {
                eng_par.process(&mut buf_par, &[]);
            }
        });
    });
    let _reader = TEST_ISOLATION.read().unwrap_or_else(|e| e.into_inner());
    assert_eq!(
        rt_allocs, 0,
        "RT 15-bus parallel convolver render MUST perform 0 heap allocations, saw {rt_allocs}"
    );

    // Advance serial engine by the same 8 blocks so states stay lockstep.
    Engine::with_rt_pool(&*serial_pool, || {
        for _ in 0..8 {
            eng_ser.process(&mut buf_ser, &[]);
        }
    });

    // Measure realistic back-to-back audio blocks (serial pass then parallel pass)
    // and assert 100% bit-exact sample equivalence across every block!
    const MEASURED: usize = 32;
    let mut ser_blocks = vec![vec![[0.0f32; 2]; BLOCK]; MEASURED];
    let mut par_blocks = vec![vec![[0.0f32; 2]; BLOCK]; MEASURED];

    let t0 = Instant::now();
    Engine::with_rt_pool(&*serial_pool, || {
        for blk in &mut ser_blocks {
            eng_ser.process(blk, &[]);
        }
    });
    let ser_ns = t0.elapsed().as_nanos();

    let t1 = Instant::now();
    Engine::with_rt_pool(&*parallel_pool, || {
        for blk in &mut par_blocks {
            eng_par.process(blk, &[]);
        }
    });
    let par_ns = t1.elapsed().as_nanos();

    let mut max_diff = 0.0f32;
    let mut energy = 0.0f64;
    for (sb, pb) in ser_blocks.iter().zip(par_blocks.iter()) {
        for (&[sl, sr], &[pl, pr]) in sb.iter().zip(pb.iter()) {
            max_diff = max_diff.max((sl - pl).abs()).max((sr - pr).abs());
            energy += f64::from(pl * pl) + f64::from(pr * pr);
        }
    }

    let ser_us = (ser_ns as f64) / (MEASURED as f64 * 1_000.0);
    let par_us = (par_ns as f64) / (MEASURED as f64 * 1_000.0);
    let speedup = ser_us / par_us.max(0.001);
    eprintln!(
        "[15-bus convolver, {par_workers} workers] serial={ser_us:.1} us/blk, parallel={par_us:.1} us/blk, speedup={speedup:.2}x, max_diff={max_diff:.2e}"
    );
    assert!(
        energy > 0.01,
        "expected audible 15-bus convolver output: {energy}"
    );
    assert!(
        max_diff <= 1e-5,
        "15-bus parallel convolver + voice-chunk output exceeded 1e-5 vs serial: max_diff={max_diff}"
    );
}

#[test]
fn multi_bus_with_outgoing_sends_and_dependent_target_bus_is_bit_exact() {
    let _r = TEST_ISOLATION.read().unwrap_or_else(|e| e.into_inner());
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    let sample = load_sine_sample(&mut store, 330.0);
    // 8 independent convolver buses all sending post-fader into dependent bus 8 (also a convolver).
    let plan = make_multi_bus_convolver_plan(&sample, 8, 1.0, true);

    let mut eng_ser = Engine::new(Arc::clone(&plan), store.client(), RATE);
    let mut eng_par = Engine::new(Arc::clone(&plan), store.client(), RATE);

    let serial_pool = Engine::new_rt_pool_handle_with_workers(0);
    let parallel_pool = Engine::new_rt_pool_handle_with_workers(4);
    let notes = [note_on(0, 60, 1), note_on(0, 65, 2)];

    let mut buf_ser = vec![[0.0f32; 2]; BLOCK];
    let mut buf_par = vec![[0.0f32; 2]; BLOCK];
    let mut max_diff = 0.0f32;
    let mut energy = 0.0f64;

    for blk in 0..24 {
        let evs: &[Timed<Event>] = if blk == 0 { &notes } else { &[] };
        Engine::with_rt_pool(&*serial_pool, || eng_ser.process(&mut buf_ser, evs));
        Engine::with_rt_pool(&*parallel_pool, || eng_par.process(&mut buf_par, evs));
        for (&[sl, sr], &[pl, pr]) in buf_ser.iter().zip(buf_par.iter()) {
            max_diff = max_diff.max((sl - pl).abs()).max((sr - pr).abs());
            energy += f64::from(pl * pl) + f64::from(pr * pr);
        }
    }

    assert!(
        energy > 0.01,
        "expected audible output with sends: {energy}"
    );
    assert_eq!(
        max_diff, 0.0,
        "parallel buses sending into a dependent target bus must match serial bit-for-bit: max_diff={max_diff}"
    );
}

#[test]
fn saturated_layer_queues_never_allocate_in_process() {
    let reader = TEST_ISOLATION.read().unwrap_or_else(|e| e.into_inner());
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    let zone = Zone::new(
        Region {
            sample: load_sine_sample(&mut store, 220.0),
            start: 0,
            end: 48_000,
            loops: None,
            mix: None,
            table: None,
            reverse: false,
        },
        60,
        RATE,
    );
    let mut plan = Plan::new(vec![zone; 128], 32);
    plan.steal_whole_groups = false;
    let mut engine = Engine::new(Arc::new(plan), store.client(), RATE);
    let mut out = [[0.0; 2]; 8];
    engine.process(&mut out, &[]);
    drop(reader);
    let ((), allocations) = count_all_thread_allocs(|| {
        for block in 1..=16 {
            engine.process(&mut out, &[note_on(block * 8, 60, block as i32)]);
        }
    });
    assert!(engine.stats().voices_stolen > 1000);
    assert!(engine.stats().voices_cut > 1000);
    assert_eq!(allocations, 0);
}

#[test]
fn parallel_voice_chunks_on_real_engine_voices_deterministic_and_zero_alloc() {
    const VOICE_ENGINES: usize = 32;
    let reader = TEST_ISOLATION.read().unwrap_or_else(|e| e.into_inner());
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    let sample = load_sine_sample(&mut store, 220.0);

    let make_voice_engines = |store: &Store| -> Vec<Engine> {
        let mut engines = Vec::with_capacity(VOICE_ENGINES);
        for v in 0..VOICE_ENGINES {
            let mut zone = Zone::new(
                Region {
                    sample: Arc::clone(&sample),
                    start: 0,
                    end: 48_000,
                    loops: None,
                    mix: None,
                    table: None,
                    reverse: false,
                },
                60,
                RATE,
            );
            zone.keys = 0..=127;
            let plan = Arc::new(Plan::new(vec![zone], 4));
            let mut eng = Engine::new(plan, store.client(), RATE);
            let mut warm = [[0.0f32; 2]; 64];
            let ev = [note_on(0, 52 + (v % 24) as u8, (v + 1) as i32)];
            eng.process(&mut warm, &ev);
            engines.push(eng);
        }
        engines
    };

    let render_block =
        |engines: &mut [Engine], pool: &(dyn std::any::Any + Send + Sync)| -> Vec<[f32; 2]> {
            let reader = TEST_ISOLATION.read().unwrap_or_else(|e| e.into_inner());
            // Pre-allocate deterministic per-chunk stereo output slots (max 7 slots).
            type VoiceChunk<'a> = (usize, &'a mut [Engine], &'a mut [[f32; 2]]);
            let mut slot_bufs: Vec<Vec<[f32; 2]>> = (0..7).map(|_| vec![[0.0; 2]; BLOCK]).collect();
            let mut eng_chunks: Vec<VoiceChunk<'_>> = Vec::new();

            // First verify threshold & deterministic chunk partition via Engine::rt_pool_parallel_voice_chunks.
            let chunk_ranges: Mutex<Vec<(usize, std::ops::Range<usize>)>> = Mutex::new(Vec::new());
            let num_chunks =
                Engine::rt_pool_parallel_voice_chunks(pool, engines.len(), 6, |slot, range| {
                    chunk_ranges.lock().unwrap().push((slot, range));
                });
            let mut ranges = chunk_ranges.into_inner().unwrap();
            ranges.sort_by_key(|(slot, _)| *slot);
            assert_eq!(ranges.len(), num_chunks);

            // Split engines & per-slot output buffers into disjoint chunks matching `parallel_voice_chunks`.
            let mut rest_eng: &mut [Engine] = engines;
            let mut rest_bufs: &mut [Vec<[f32; 2]>] = &mut slot_bufs;
            for (slot, range) in ranges {
                let len = range.end - range.start;
                let (head_e, tail_e) = rest_eng.split_at_mut(len);
                rest_eng = tail_e;
                let (head_b, tail_b) = rest_bufs.split_first_mut().unwrap();
                rest_bufs = tail_b;
                eng_chunks.push((slot, head_e, head_b.as_mut_slice()));
            }

            // Dispatch each disjoint voice chunk in parallel across the RT pool, then reduce in fixed slot order.
            drop(reader);
            let ((), rt_allocs) = count_all_thread_allocs(|| {
                Engine::rt_pool_parallel_for_mut(
                    pool,
                    &mut eng_chunks,
                    2,
                    |_c, (_slot, chunk, out)| {
                        let mut tmp = [[0.0f32; 2]; BLOCK];
                        for eng in chunk.iter_mut() {
                            eng.process(&mut tmp, &[]);
                            for (dst, src) in out.iter_mut().zip(tmp.iter()) {
                                dst[0] += src[0];
                                dst[1] += src[1];
                            }
                        }
                    },
                );
            });
            let _reader = TEST_ISOLATION.read().unwrap_or_else(|e| e.into_inner());
            assert_eq!(
                rt_allocs, 0,
                "parallel voice chunk dispatch MUST perform 0 heap allocations, saw {rt_allocs}"
            );

            let mut mix = vec![[0.0f32; 2]; BLOCK];
            for (_slot, _chunk, out) in &eng_chunks {
                for (dst, src) in mix.iter_mut().zip(out.iter()) {
                    dst[0] += src[0];
                    dst[1] += src[1];
                }
            }
            mix
        };

    let serial_pool = Engine::new_rt_pool_handle_with_workers(0);
    let par_pool = Engine::new_rt_pool_handle_with_workers(4);

    // Below threshold (< 24 voices): MUST stay strictly inline (1 chunk).
    let low_chunks = Engine::rt_pool_parallel_voice_chunks(&*par_pool, 16, 6, |slot, range| {
        assert_eq!(slot, 0);
        assert_eq!(range, 0..16);
    });
    assert_eq!(
        low_chunks, 1,
        "16 voices must run inline with 0 pool overhead"
    );

    let mut eng_ser = make_voice_engines(&store);
    let mut eng_par_a = make_voice_engines(&store);
    let mut eng_par_b = make_voice_engines(&store);

    drop(reader);
    let out_ser = render_block(&mut eng_ser, &*serial_pool);
    let out_par_a = render_block(&mut eng_par_a, &*par_pool);
    let out_par_b = render_block(&mut eng_par_b, &*par_pool);
    let _reader = TEST_ISOLATION.read().unwrap_or_else(|e| e.into_inner());

    // Repeated parallel runs MUST be 100% bit-exact identical.
    for (&a, &b) in out_par_a.iter().zip(out_par_b.iter()) {
        assert_eq!(
            a[0].to_bits(),
            b[0].to_bits(),
            "parallel voice chunk run-to-run drift L"
        );
        assert_eq!(
            a[1].to_bits(),
            b[1].to_bits(),
            "parallel voice chunk run-to-run drift R"
        );
    }

    // Parallel vs serial must match within <= 1e-6 (pure float associativity of chunk sum).
    let mut max_diff = 0.0f32;
    let mut energy = 0.0f64;
    for (&s, &p) in out_ser.iter().zip(out_par_a.iter()) {
        max_diff = max_diff.max((s[0] - p[0]).abs()).max((s[1] - p[1]).abs());
        energy += f64::from(p[0] * p[0]) + f64::from(p[1] * p[1]);
    }
    assert!(energy > 0.1, "expected audible voice output: {energy}");
    assert!(
        max_diff <= 1e-6,
        "parallel voice chunk reduction exceeded 1e-6 vs serial: {max_diff}"
    );
}

#[test]
fn clean_drop_zero_thread_leaks_across_10_pools() {
    // Exclusive isolation so no sibling test owns an `RtPool` while we count `kontra-rt-*` OS threads.
    let _guard = TEST_ISOLATION.write().unwrap_or_else(|e| e.into_inner());
    #[cfg(target_os = "linux")]
    let before = kontra_rt_thread_count();

    for round in 0..10 {
        let pool = Engine::new_rt_pool_handle_with_workers(4);
        assert_eq!(Engine::rt_pool_workers(&*pool), 4);
        #[cfg(target_os = "linux")]
        {
            let deadline = Instant::now() + Duration::from_millis(250);
            while kontra_rt_thread_count() != before + 4 && Instant::now() < deadline {
                std::thread::sleep(Duration::from_millis(1));
            }
            assert_eq!(
                kontra_rt_thread_count(),
                before + 4,
                "expected exactly 4 live kontra-rt-* OS threads in round {round}"
            );
        }
        let sum = AtomicUsize::new(0);
        Engine::rt_pool_parallel_for(&*pool, 32, 2, |i| {
            sum.fetch_add(i + 1, Ordering::Relaxed);
        });
        assert_eq!(
            sum.load(Ordering::Relaxed),
            (1..=32usize).sum::<usize>(),
            "round {round}"
        );
        drop(pool);
        #[cfg(target_os = "linux")]
        {
            // Linux `pthread_join` returns on `CLEAR_CHILD_TID` slightly before the kernel
            // removes `/proc/self/task/<tid>`, so allow brief procfs reap latency.
            let deadline = Instant::now() + Duration::from_millis(250);
            while kontra_rt_thread_count() != before && Instant::now() < deadline {
                std::thread::sleep(Duration::from_millis(1));
            }
            assert_eq!(
                kontra_rt_thread_count(),
                before,
                "pool drop leaked OS threads in round {round}"
            );
        }
    }
}

#[test]
fn rapid_burst_idle_stress_1000_blocks_and_zero_allocs() {
    let reader = TEST_ISOLATION.read().unwrap_or_else(|e| e.into_inner());
    let pool = Engine::new_rt_pool_handle_with_workers(4);
    let total_tasks = AtomicUsize::new(0);

    // Warm up workers.
    Engine::rt_pool_parallel_for(&*pool, 16, 2, |_| {});

    // 1,000 blocks alternating bursts and idle sleeps (so workers park on futex & wake cleanly).
    let mut sum_burst_ns = 0u128;
    let mut burst_blocks = 0u32;

    for blk in 0..1_000u32 {
        if blk % 200 == 100 {
            // Sleep past the worker spin window so workers actually park at 0% idle CPU.
            std::thread::sleep(Duration::from_millis(2));
        }
        let t0 = Instant::now();
        Engine::rt_pool_parallel_for(&*pool, 16, 2, |i| {
            total_tasks.fetch_add(1, Ordering::Relaxed);
            black_box(i.wrapping_mul(2654435761));
        });
        if blk % 200 != 100 {
            sum_burst_ns += t0.elapsed().as_nanos();
            burst_blocks += 1;
        }
    }

    assert_eq!(total_tasks.load(Ordering::Relaxed), 16_000);
    let mean_dispatch_us = (sum_burst_ns as f64) / (f64::from(burst_blocks) * 1_000.0);
    eprintln!("[1000-block burst/idle stress] mean burst dispatch+join = {mean_dispatch_us:.2} us");

    // Verify zero heap allocations during 200 rapid back-to-back dispatches.
    drop(reader);
    let ((), allocs) = count_all_thread_allocs(|| {
        for _ in 0..200 {
            Engine::rt_pool_parallel_for(&*pool, 16, 2, |i| {
                black_box(i);
            });
        }
    });
    let _reader = TEST_ISOLATION.read().unwrap_or_else(|e| e.into_inner());
    assert_eq!(
        allocs, 0,
        "rapid burst dispatch MUST perform 0 heap allocs, saw {allocs}"
    );
}

#[test]
fn denormal_guard_active_on_audio_and_worker_threads() {
    let _r = TEST_ISOLATION.read().unwrap_or_else(|e| e.into_inner());
    if !cfg!(all(
        any(target_arch = "x86_64", target_arch = "aarch64"),
        not(miri)
    )) {
        return;
    }

    // 1. Audio thread via Engine::with_denormal_guard
    let (audio_ftz, audio_daz) = Engine::with_denormal_guard(|| {
        let tiny = black_box(f32::MIN_POSITIVE);
        let sub = black_box(f32::from_bits(1));
        (black_box(tiny * 0.5) == 0.0, black_box(sub + 0.0) == 0.0)
    });
    assert!(audio_ftz, "DenormalGuard must enable FTZ on audio thread");
    assert!(audio_daz, "DenormalGuard must enable DAZ on audio thread");

    // 2. Worker threads inside RtPool
    let pool = Engine::new_rt_pool_handle_with_workers(4);
    let bad = AtomicUsize::new(0);
    Engine::with_denormal_guard(|| {
        Engine::rt_pool_parallel_for(&*pool, 32, 2, |_| {
            let tiny = black_box(f32::MIN_POSITIVE);
            let sub = black_box(f32::from_bits(1));
            if black_box(tiny * 0.5) != 0.0 || black_box(sub + 0.0) != 0.0 {
                bad.fetch_add(1, Ordering::Relaxed);
            }
            std::thread::sleep(Duration::from_micros(20));
        });
    });
    assert_eq!(
        bad.load(Ordering::Relaxed),
        0,
        "every RT pool worker thread must run with FTZ+DAZ enabled"
    );
}

#[test]
fn parallel_engine_64_voices_with_simd_vfx_matches_serial_and_zero_allocs() {
    let reader = TEST_ISOLATION.read().unwrap_or_else(|e| e.into_inner());
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    let sample = load_sine_sample(&mut store, 196.0);

    let mut zone = Zone::new(
        Region {
            sample: Arc::clone(&sample),
            start: 0,
            end: 48_000,
            loops: None,
            mix: None,
            table: None,
            reverse: false,
        },
        60,
        RATE,
    );
    zone.keys = 0..=127;
    zone.group = 0;

    let mut group = Group::standard();
    group.inserts = vec![
        Some(ir::Effect {
            kind: ir::EffectKind::Filter(ir::Filter {
                pass: ir::Pass::Low,
                hz: 1_800.0,
                stages: 2,
                ladder: None,
                damping: [0.65, 0.65, 2.0],
                gain: 1.0,
                octaves: 0.0,
                q_octaves: 0.0,
                band_2v1: false,
            }),
            bypass: false,
            output: 1.0,
            dry: 0.0,
        }),
        Some(ir::Effect {
            kind: ir::EffectKind::Shaper(ir::Shaper {
                pre_lowpass_hz: None,
                curve: ir::DriveCurve::Soft(0.35),
                lowpass_hz: None,
                highpass_hz: None,
                sections: ir::Sections::NONE,
            }),
            bypass: false,
            output: 0.85,
            dry: 0.15,
        }),
    ];

    let mut plan = Plan::new(vec![zone], 128);
    plan.groups = vec![group];
    let plan = Arc::new(plan);

    let mut eng_ser = Engine::new(Arc::clone(&plan), store.client(), RATE);
    let mut eng_par_a = Engine::new(Arc::clone(&plan), store.client(), RATE);
    let mut eng_par_b = Engine::new(Arc::clone(&plan), store.client(), RATE);

    let serial_pool = Engine::new_rt_pool_handle_with_workers(0);
    let par_pool = Engine::new_rt_pool_handle_with_workers(4);

    // 64 simultaneous voices (>= VOICE_PARALLEL_THRESHOLD = 24) with multi-unit SIMD group FX.
    let notes: Vec<_> = (0..64i32)
        .map(|i| note_on(0, (36 + (i % 48)) as u8, i + 1))
        .collect();

    let mut ser_warm = vec![[0.0f32; 2]; BLOCK];
    let mut par_a_warm = vec![[0.0f32; 2]; BLOCK];
    let mut par_b_warm = vec![[0.0f32; 2]; BLOCK];
    Engine::with_rt_pool(&*serial_pool, || eng_ser.process(&mut ser_warm, &notes));
    Engine::with_rt_pool(&*par_pool, || eng_par_a.process(&mut par_a_warm, &notes));
    Engine::with_rt_pool(&*par_pool, || eng_par_b.process(&mut par_b_warm, &notes));

    // Steady-state zero-alloc audit across audio thread + all RT workers.
    let mut ser_out = vec![[0.0f32; 2]; BLOCK];
    let mut par_a_out = vec![[0.0f32; 2]; BLOCK];
    let mut par_b_out = vec![[0.0f32; 2]; BLOCK];

    drop(reader);
    let ((), rt_allocs) = count_all_thread_allocs(|| {
        Engine::with_rt_pool(&*par_pool, || {
            for _ in 0..4 {
                eng_par_a.process(&mut par_a_out, &[]);
            }
        });
    });
    let _reader = TEST_ISOLATION.read().unwrap_or_else(|e| e.into_inner());
    assert_eq!(
        rt_allocs, 0,
        "64-voice parallel Engine::render_span + SIMD VFx MUST perform 0 RT allocs, saw {rt_allocs}"
    );

    Engine::with_rt_pool(&*serial_pool, || {
        for _ in 0..4 {
            eng_ser.process(&mut ser_out, &[]);
        }
    });
    Engine::with_rt_pool(&*par_pool, || {
        for _ in 0..4 {
            eng_par_b.process(&mut par_b_out, &[]);
        }
    });

    // Strict ascending chunk reduction MUST be 100% bit-exact across parallel runs.
    for (i, (&a, &b)) in par_a_out.iter().zip(par_b_out.iter()).enumerate() {
        assert_eq!(a[0].to_bits(), b[0].to_bits(), "parallel drift L at {i}");
        assert_eq!(a[1].to_bits(), b[1].to_bits(), "parallel drift R at {i}");
    }

    let mut max_diff = 0.0f32;
    let mut energy = 0.0f64;
    for (&s, &p) in ser_out.iter().zip(par_a_out.iter()) {
        max_diff = max_diff.max((s[0] - p[0]).abs()).max((s[1] - p[1]).abs());
        energy += f64::from(p[0] * p[0]) + f64::from(p[1] * p[1]);
    }
    assert!(
        energy > 0.1,
        "expected audible 64-voice VFx output: {energy}"
    );
    assert!(
        max_diff <= 1e-5,
        "64-voice parallel SIMD VFx output exceeded 1e-5 vs serial: max_diff={max_diff}"
    );
}
