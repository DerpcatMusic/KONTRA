#![allow(clippy::unwrap_used, clippy::expect_used, clippy::indexing_slicing)]

use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;
use std::f32::consts::TAU;
use std::sync::{Arc, Weak};

use kontra_engine::{
    Callbacks, Controls, Engine, EnginePars, Event, Group, LookPars, Plan, Region, ScriptPlan,
    Timed, Zone, evict_group_from_plan,
};
use kontra_events::HostNote;
use kontra_ir as ir;
use kontra_ksp::{CallbackKind, FIRST_UI_ID, SYMBOL_BASE};
use kontra_stream::{
    BlobKey, Encoding, LoadRequest, MemSource, Sample, SampleFmt, Store, StoreConfig,
};
use kontra_time::SampleTime;

const RATE: u32 = 48_000;

struct CountingAlloc;

std::thread_local! {
    static COUNT: Cell<Option<usize>> = const { Cell::new(None) };
}

#[global_allocator]
static ALLOC: CountingAlloc = CountingAlloc;

#[expect(unsafe_code, reason = "isolated test allocator forwards to System")]
unsafe impl GlobalAlloc for CountingAlloc {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        COUNT.with(|c| {
            if let Some(n) = c.get() {
                c.set(Some(n + 1));
            }
        });
        unsafe { System.alloc(layout) }
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        COUNT.with(|c| {
            if let Some(n) = c.get() {
                c.set(Some(n + 1));
            }
        });
        unsafe { System.dealloc(ptr, layout) }
    }
}

fn load_tone(store: &mut Store, tag: &str) -> (Arc<Sample>, Weak<Sample>) {
    let fmt = SampleFmt {
        encoding: Encoding::F32,
        channels: 1,
    };
    let frames = 2048usize;
    let mut bytes = Vec::with_capacity(frames * 4);
    for i in 0..frames {
        let s = 0.5 * (TAU * 440.0 * i as f32 / RATE as f32).sin();
        bytes.extend_from_slice(&s.to_le_bytes());
    }
    let sample = store
        .load_many_now(vec![LoadRequest {
            key: BlobKey {
                file: tag.into(),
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
        .unwrap();
    let weak = Arc::downgrade(&sample);
    (sample, weak)
}

fn zone_for(sample: Arc<Sample>, group: u32, key: u8) -> Zone {
    let end = sample.frames();
    let mut z = Zone::new(
        Region {
            sample,
            start: 0,
            end,
            loops: None,
            mix: None,
            table: None,
            reverse: false,
        },
        key,
        RATE,
    );
    z.keys = key..=key;
    z.group = group;
    z
}

fn make_script(src: &str) -> ScriptPlan {
    let script = kontra_ksp::compile(src, &[]).unwrap();
    let entry = |kind| script.callback(kind, None);
    ScriptPlan {
        program: script.program.clone(),
        callbacks: Callbacks {
            init: entry(CallbackKind::Init),
            note: entry(CallbackKind::Note),
            release: entry(CallbackKind::Release),
            controller: entry(CallbackKind::Controller),
            rpn: entry(CallbackKind::Rpn),
            nrpn: entry(CallbackKind::Nrpn),
            poly_at: entry(CallbackKind::PolyAt),
            note_controller: entry(CallbackKind::NoteController),
            midi_in: entry(CallbackKind::MidiIn),
            persistence_changed: entry(CallbackKind::PersistenceChanged),
            listener: entry(CallbackKind::Listener),
            pgs_changed: entry(CallbackKind::PgsChanged),
            ui_controls: entry(CallbackKind::UiControls),
            ui_update: entry(CallbackKind::UiUpdate),
            async_complete: entry(CallbackKind::AsyncComplete),
            ui_control: vec![],
            widget: None,
        },
        coroutines: 64,
        hears_own_releases: true,
        held_release_ends_children: true,
        controls: Controls {
            first: FIRST_UI_ID,
            look: LookPars::default(),
            ..Controls::default()
        },
        module_pars: EnginePars {
            first: SYMBOL_BASE,
            by_id: vec![None; script.symbols.len()].into(),
            readouts: vec![None; script.symbols.len()].into(),
            owners: vec![None; script.symbols.len()].into(),
            accepts: vec![None; script.symbols.len()].into(),
        },
        view: None,
        links: vec![],
        reverb_laws: ir::ReverbControls::from_fn(|_| ir::Law::Linear { lo: 0.0, hi: 1.0 }),
        reverb_networks: vec![],
        lfo_units: vec![],
        warp_modes: vec![],
        mod_kinds: vec![],
        knobs: vec![],
        foreign: None,
        files: None,
        arrays: vec![],
        data: vec![],
        text_data: vec![],
        source_folder: None,
        library_folder: None,
        rc_folder: None,
        factory_folder: None,
        restore: vec![],
        restore_texts: vec![],
        midi_channel: None,
    }
}

fn note_on(key: u8) -> Timed<Event> {
    Timed {
        at: SampleTime(0),
        body: Event::NoteOn {
            note: HostNote {
                port: 0,
                channel: 0,
                key,
                id: -1,
                clap: true,
            },
            velocity: 1.0,
            tune: 0.0,
        },
    }
}

#[test]
fn purge_group_in_init_genuinely_releases_group_sample_ram() {
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    let (s0, w0) = load_tone(&mut store, "<purge-init-g0>");
    let (s1, w1) = load_tone(&mut store, "<purge-init-g1>");

    let mut plan = Plan::new(vec![zone_for(s0, 0, 60), zone_for(s1, 1, 62)], 8);
    plan.groups = vec![Group::standard(), Group::standard()];
    plan.scripts = vec![make_script("on init\n  purge_group(0, 0)\nend on")];
    let engine = Engine::new(Arc::new(plan), store.client(), RATE);

    // Group 0 sample was evicted and dropped during init; Group 1 remains resident.
    assert_eq!(
        w0.strong_count(),
        0,
        "group 0 sample Arc must be released on purge"
    );
    assert_eq!(
        w1.strong_count(),
        1,
        "group 1 sample Arc must remain resident"
    );
    drop(engine);
}

#[test]
fn purge_group_on_audio_thread_evicts_and_unpurge_reloads_with_zero_rt_alloc_or_drop() {
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    let (s0, w0) = load_tone(&mut store, "<purge-rt-g0>");
    let mut plan = Plan::new(vec![zone_for(s0.clone(), 0, 60)], 8);
    plan.groups = vec![Group::standard()];
    plan.scripts = vec![make_script(
        "on controller\n  if ($CC_NUM = 1)\n    if (%CC[1] = 0)\n      purge_group(0, 0)\n    else\n      purge_group(0, 1)\n    end if\n  end if\nend on\non async_complete\n  message(\"done\")\nend on",
    )];
    let mut engine = Engine::new(Arc::new(plan.clone()), store.client(), RATE);
    // Drop test-local handles to `s0` & `plan` so only Engine owns `s0`.
    drop(s0);
    drop(plan);
    assert_eq!(w0.strong_count(), 1);

    // Play a note on group 0 so an active voice also holds an Arc<Sample>.
    let mut out = [[0.0f32; 2]; 64];
    engine.process(&mut out, &[note_on(60)]);
    let peak_before = out.iter().map(|f| f[0].abs()).fold(0.0f32, f32::max);
    assert!(peak_before > 0.1, "note must play before purge");
    assert!(
        w0.strong_count() >= 2,
        "engine plan + active voice hold sample"
    );

    // Trigger purge_group(0, 0) via CC1=0 on the audio thread: zero allocs and zero deallocs!
    // While the group's active voice is still completing its 10 ms fade, drain_purges defers
    // eviction so the voice never hard-cuts mid-fade (C4).
    let cc0 = Timed {
        at: SampleTime(0),
        body: Event::Ump([(0x20u32 << 24) | (0xB0u32 << 16) | (1 << 8), 0]),
    };
    COUNT.with(|c| c.set(Some(0)));
    engine.process(&mut out, &[cc0]);
    let mut deferred = None;
    engine.drain_purges(|p| {
        deferred = Some(p);
        true
    });
    assert!(
        deferred.is_none(),
        "drain_purges must defer while group 0 voice is still fading out"
    );
    let mut first_purge = None;
    for _ in 0..16 {
        engine.process(&mut out, &[]);
        engine.drain_purges(|p| {
            first_purge = Some(p);
            true
        });
        if first_purge.is_some() {
            break;
        }
    }
    let rt_ops = COUNT.with(|c| c.replace(None)).unwrap();
    assert_eq!(
        rt_ops, 0,
        "audio-thread purge + fade + drain must not allocate or free"
    );
    let p = first_purge.expect("purge_group(0, 0) must drain once fade completes");

    // Off audio thread: build evicted plan, complete purge, and drop the old plan off-thread!
    let mut evicted_plan = (**engine.plan()).clone();
    let evicted = evict_group_from_plan(&mut evicted_plan, p.group);
    assert_eq!(evicted, 1);
    let mut swap = Arc::new(evicted_plan);

    COUNT.with(|c| c.set(Some(0)));
    engine.complete_purge(&mut swap, p, true);
    let swap_rt_ops = COUNT.with(|c| c.replace(None)).unwrap();
    assert_eq!(
        swap_rt_ops, 0,
        "complete_purge must neither allocate nor drop Arc<Sample>"
    );

    // Dropping the old plan off-thread drops the final Arc<Sample> ref -> RAM freed!
    drop(swap);
    assert_eq!(w0.strong_count(), 0, "group 0 RAM must be completely freed");

    // Process block so async_complete fires and verify group 0 does not sound while purged.
    engine.process(&mut out, &[note_on(60)]);
    let peak_purged = out.iter().map(|f| f[0].abs()).fold(0.0f32, f32::max);
    assert!(
        peak_purged < 1e-6,
        "purged group must stay silent: {peak_purged}"
    );
    assert_eq!(engine.last_message(), "done");

    // Trigger purge_group(0, 1) via CC1=127 -> must enqueue Unpurge because group was evicted!
    let cc127 = Timed {
        at: SampleTime(0),
        body: Event::Ump([(0x20u32 << 24) | (0xB0u32 << 16) | (1 << 8) | 127, 0]),
    };
    engine.process(&mut out, &[cc127]);
    let mut unpurge = None;
    engine.drain_unpurges(|u| {
        unpurge = Some(u);
        true
    });
    let u = unpurge.expect("purge_group(0, 1) on evicted group must enqueue Unpurge");

    // Reload group 0 off-thread, swap plan in, mark unpurged, and verify playback resumes!
    let (s0_reloaded, _w0_new) = load_tone(&mut store, "<purge-rt-g0-reloaded>");
    let mut restored_plan = (**engine.plan()).clone();
    restored_plan.zones[0].region.sample = s0_reloaded;
    let mut restored_arc = Arc::new(restored_plan);
    engine.swap_plan(&mut restored_arc, &[]);
    engine.unpurged(u, true);

    engine.process(&mut out, &[note_on(60)]);
    let peak_reloaded = out.iter().map(|f| f[0].abs()).fold(0.0f32, f32::max);
    assert!(
        peak_reloaded > 0.1,
        "unpurged group must play again: {peak_reloaded}"
    );
}
