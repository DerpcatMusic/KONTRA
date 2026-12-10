//! Regression tests for confirmed audio click, voice-stealing, and RT-allocation bugs.
//!
//! Each test uses an independent oracle (differential scalar reference, continuity
//! bound against analytical signal derivative, or counting global allocator) and
//! was verified to FAIL before the corresponding fix.

#![allow(
    clippy::expect_used,
    clippy::unwrap_used,
    clippy::indexing_slicing,
    reason = "integration tests assert loudly on broken fixtures"
)]

use std::alloc::{GlobalAlloc, Layout, System};
use std::f64::consts::TAU;
use std::sync::Arc;
// thread-local allocation tracking

use kontra_engine::{
    Engine, Event, Group, HostNote, HostPattern, Plan, SampleTime, Timed, Zone, ir,
};
use kontra_stream::{BlobKey, Encoding, MemSource, SampleFmt, Store, StoreConfig};
use kontra_voice::{Ahdsr, Region};

struct CountingAlloc;

use std::cell::Cell;

thread_local! {
    static TRACKING: Cell<bool> = const { Cell::new(false) };
    static ALLOCS: Cell<usize> = const { Cell::new(0) };
}

#[allow(unsafe_code)]
unsafe impl GlobalAlloc for CountingAlloc {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        if TRACKING.try_with(Cell::get).unwrap_or(false) {
            let _ = ALLOCS.try_with(|c| c.set(c.get() + 1));
        }
        unsafe { System.alloc(layout) }
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        if TRACKING.try_with(Cell::get).unwrap_or(false) {
            let _ = ALLOCS.try_with(|c| c.set(c.get() + 1));
        }
        unsafe { System.dealloc(ptr, layout) }
    }
}

#[global_allocator]
static GLOBAL: CountingAlloc = CountingAlloc;

const RATE: u32 = 48_000;

fn sine_region(store: &mut Store, name: &str, hz: f64, frames: u64) -> Region {
    let fmt = SampleFmt {
        encoding: Encoding::F32,
        channels: 2,
    };
    let mut bytes = Vec::with_capacity(frames as usize * 8);
    for n in 0..frames {
        let s = (TAU * hz * n as f64 / f64::from(RATE)).sin() as f32 * 0.5;
        bytes.extend_from_slice(&s.to_le_bytes());
        bytes.extend_from_slice(&s.to_le_bytes());
    }
    let key = BlobKey {
        file: name.into(),
        offset: 0,
        fmt,
    };
    let sample = store
        .load(
            &key,
            Arc::new(MemSource::new(fmt, bytes)),
            frames,
            std::slice::from_ref(&(0..frames)),
        )
        .expect("load sample");
    Region {
        sample,
        start: 0,
        end: frames,
        loops: None,
        mix: None,
        table: None,
        reverse: false,
    }
}

fn note_on(at: u64, key: u8, velocity: f64) -> Timed<Event> {
    Timed {
        at: SampleTime(at),
        body: Event::NoteOn {
            note: HostNote {
                port: 0,
                channel: 0,
                key,
                id: -1,
                clap: false,
            },
            velocity,
            tune: 0.0,
        },
    }
}

fn note_off(at: u64, key: u8) -> Timed<Event> {
    Timed {
        at: SampleTime(at),
        body: Event::NoteOff(HostPattern {
            port: 0,
            channel: 0,
            key: i32::from(key),
            id: -1,
            clap: false,
        }),
    }
}

fn cc(at: u64, num: u8, val: u8) -> Timed<Event> {
    Timed {
        at: SampleTime(at),
        body: Event::midi1(0xB0, num, val),
    }
}

fn render(engine: &mut Engine, events: &[Timed<Event>], total: usize) -> Vec<[f32; 2]> {
    let mut out = vec![[0.0; 2]; total];
    let block = 256;
    let mut pos = 0;
    while pos < total {
        let len = block.min(total - pos);
        let lo = pos as u64;
        let hi = (pos + len) as u64;
        let evs: Vec<_> = events
            .iter()
            .copied()
            .filter(|e| e.at.0 >= lo && e.at.0 < hi)
            .collect();
        engine.process(&mut out[pos..pos + len], &evs);
        pos += len;
    }
    out
}

/// Bug #1: Polyphony crossing 3 -> 4 -> 3 with a PreAmp LP4 SVF filter must NOT
/// produce an integrator scale-mismatch click when voices enter/leave the 4-voice
/// SIMD filter batch.
#[test]
fn polyphony_3_to_4_to_3_svf_transition_has_no_click() {
    let mut store = Store::new(StoreConfig::DEFAULT).expect("store");
    let region = sine_region(&mut store, "svf_trans", 220.0, 48_000);
    let mut grp = Group::standard();
    grp.envelope = Ahdsr {
        attack: 480,
        hold: 0,
        decay: 2_400,
        sustain: 0.8,
        release: 2_400,
        ..Ahdsr::GATE
    };
    grp.inserts = vec![Some(ir::Effect {
        kind: ir::EffectKind::Filter(ir::Filter {
            pass: ir::Pass::Low,
            hz: 800.0,
            stages: 2,
            ladder: None,
            damping: [0.5, 0.5, 0.0],
            gain: 1.0,
            octaves: 4.0,
            q_octaves: 0.0,
        }),
        bypass: false,
        output: 1.0,
        dry: 0.0,
    })];
    // Per-voice modulation (Velocity -> FilterCutoff) keeps this filter per-voice.
    grp.mods = vec![ir::Mod {
        name: "vel_cut".into(),
        slot: 0,
        target: 0,
        bypass: false,
        route: ir::ModRoute::new(
            ir::Source::Velocity,
            ir::ParamAddr::FilterCutoff { insert: 0 },
            0.5,
        ),
    }];
    grp.refresh_mod_mask();

    let mut zone = Zone::new(region, 60, RATE);
    zone.gain = 0.05; // Deliberately low gain so PreAmp vs PostAmp differs by 20x!
    zone.group = 0;

    let mut plan = Plan::new(vec![zone], 16);
    plan.groups = vec![grp];

    let mut engine = Engine::new(Arc::new(plan), store.client(), RATE);
    let events = vec![
        note_on(0, 60, 0.9),
        note_on(0, 64, 0.9),
        note_on(0, 67, 0.9),
        // At frame 1024, 4th voice enters -> crosses 3 -> 4 batch boundary!
        note_on(1024, 72, 0.9),
        // At frame 2048, 4th voice releases -> crosses 4 -> 3 when it finishes!
        note_off(2048, 72),
    ];
    let out = render(&mut engine, &events, 8192);

    // A 220 Hz sine at gain 0.05 × 0.5 × 4 voices has max amplitude ~0.10 and
    // max sample-to-sample delta < 0.005. A PreAmp/PostAmp state mismatch causes
    // a massive spike >> 0.02 at frame 1024!
    let mut max_delta = 0.0f32;
    let mut worst_at = 0usize;
    for i in 1..out.len() {
        let d = (out[i][0] - out[i - 1][0])
            .abs()
            .max((out[i][1] - out[i - 1][1]).abs());
        if d > max_delta {
            max_delta = d;
            worst_at = i;
        }
    }
    assert!(
        max_delta < 0.015,
        "SVF 3->4->3 polyphony transition clicked! max |y[n]-y[n-1]| = {max_delta:.6} at frame {worst_at}"
    );
}

/// Bug #2: Rapid CC1 filter cutoff sweep across 4+ voices must smoothly ramp
/// SVF coefficients in the SIMD batch (matching scalar `Svf::process`) instead
/// of stepping instantaneously on 64-sample boundaries.
#[test]
fn batched_4voice_svf_cutoff_sweep_has_no_step_clicks() {
    let mut store = Store::new(StoreConfig::DEFAULT).expect("store");
    let region = sine_region(&mut store, "svf_sweep", 330.0, 48_000);
    let mut grp = Group::standard();
    grp.envelope = Ahdsr {
        attack: 480,
        hold: 0,
        decay: 0,
        sustain: 1.0,
        release: 2400,
        ..Ahdsr::GATE
    };
    grp.inserts = vec![Some(ir::Effect {
        kind: ir::EffectKind::Filter(ir::Filter {
            pass: ir::Pass::Low,
            hz: 300.0,
            stages: 2,
            ladder: None,
            damping: [0.3, 0.3, 0.0],
            gain: 1.0,
            octaves: 5.0,
            q_octaves: 0.0,
        }),
        bypass: false,
        output: 1.0,
        dry: 0.0,
    })];
    // Velocity keeps filter per-voice, CC1 sweeps cutoff aggressively.
    grp.mods = vec![
        ir::Mod {
            name: "vel_cut".into(),
            slot: 0,
            target: 0,
            bypass: false,
            route: ir::ModRoute::new(
                ir::Source::Velocity,
                ir::ParamAddr::FilterCutoff { insert: 0 },
                0.2,
            ),
        },
        ir::Mod {
            name: "cc1_cut".into(),
            slot: 1,
            target: 0,
            bypass: false,
            route: ir::ModRoute::new(
                ir::Source::Controller(1),
                ir::ParamAddr::FilterCutoff { insert: 0 },
                0.9,
            ),
        },
    ];
    grp.refresh_mod_mask();

    let mut zone = Zone::new(region, 60, RATE);
    zone.gain = 0.2;
    zone.group = 0;

    let mut plan = Plan::new(vec![zone], 16);
    plan.groups = vec![grp];

    let mut engine = Engine::new(Arc::new(plan), store.client(), RATE);
    let mut events = vec![
        cc(0, 1, 20),
        note_on(0, 60, 0.8),
        note_on(0, 62, 0.85),
        note_on(0, 64, 0.9),
        note_on(0, 65, 0.95),
    ];
    // Sudden large CC1 jump at frame 1024 (after attack settles).
    events.push(cc(1024, 1, 120));
    events.push(cc(1536, 1, 10));

    let out = render(&mut engine, &events, 3072);
    let mut boundary_max = 0.0f32;
    let mut interior_max = 0.0f32;
    for i in 512..out.len() {
        let d = (out[i][0] - out[i - 1][0]).abs();
        if i % 64 <= 2 || i % 64 >= 62 {
            boundary_max = boundary_max.max(d);
        } else {
            interior_max = interior_max.max(d);
        }
    }
    assert!(
        boundary_max <= interior_max * 2.5 + 0.01,
        "4-voice SIMD SVF cutoff sweep stepped at 64-frame boundary! boundary_max={boundary_max:.6}, interior_max={interior_max:.6}"
    );
}

/// Bug #3: Playing notes on an instrument with a Huovilainen explicit ladder
/// filter must perform ZERO heap allocations on the audio thread.
#[test]
fn huovilainen_ladder_note_on_performs_zero_rt_allocations() {
    let mut store = Store::new(StoreConfig::DEFAULT).expect("store");
    let region = sine_region(&mut store, "ladder_rt", 220.0, 48_000);
    let mut grp = Group::standard();
    grp.envelope = Ahdsr {
        attack: 128,
        hold: 0,
        decay: 0,
        sustain: 1.0,
        release: 512,
        ..Ahdsr::GATE
    };
    grp.inserts = vec![Some(ir::Effect {
        kind: ir::EffectKind::Filter(ir::Filter {
            pass: ir::Pass::Low,
            hz: 1200.0,
            stages: 2,
            ladder: Some(ir::Ladder::Explicit { taps: 4, fat: 0.2 }),
            damping: [0.5, 0.5, 0.0],
            gain: 1.0,
            octaves: 4.0,
            q_octaves: 0.0,
        }),
        bypass: false,
        output: 1.0,
        dry: 0.0,
    })];
    grp.mods = vec![ir::Mod {
        name: "vel_cut".into(),
        slot: 0,
        target: 0,
        bypass: false,
        route: ir::ModRoute::new(
            ir::Source::Velocity,
            ir::ParamAddr::FilterCutoff { insert: 0 },
            0.5,
        ),
    }];
    grp.refresh_mod_mask();

    let mut zone = Zone::new(region, 60, RATE);
    zone.group = 0;

    let mut plan = Plan::new(vec![zone], 8);
    plan.groups = vec![grp];

    let mut engine = Engine::new(Arc::new(plan), store.client(), RATE);
    let mut buf = [[0.0f32; 2]; 256];
    engine.process(&mut buf, &[]);

    ALLOCS.with(|c| c.set(0));
    TRACKING.with(|t| t.set(true));
    for k in 0..8u8 {
        let on = [note_on(u64::from(k) * 256, 60 + k, 0.8)];
        engine.process(&mut buf, &on);
    }
    TRACKING.with(|t| t.set(false));
    let count = ALLOCS.with(Cell::get);
    assert_eq!(
        count, 0,
        "Huovilainen ladder note-on performed {count} heap alloc/dealloc calls on the audio thread!"
    );
}

/// Promoted group-shared CC1 linear filter sweeps smoothly with zero clicks
/// across multiple polyphonic voices and responds identically to CC1 changes.
#[test]
fn group_shared_cc1_filter_sweep_is_click_free() {
    let mut store = Store::new(StoreConfig::DEFAULT).expect("store");
    let region = sine_region(&mut store, "shared_cc1", 220.0, 48_000);
    let mut grp = Group::standard();
    grp.inserts = vec![Some(ir::Effect {
        kind: ir::EffectKind::Filter(ir::Filter {
            pass: ir::Pass::Low,
            hz: 60.0,
            stages: 2,
            ladder: None,
            damping: [0.7, 0.7, 0.0],
            gain: 1.0,
            octaves: 5.0,
            q_octaves: 0.0,
        }),
        bypass: false,
        output: 1.0,
        dry: 0.0,
    })];
    grp.mods = vec![ir::Mod {
        name: "cc1_cut".into(),
        slot: 0,
        target: 0,
        bypass: false,
        route: ir::ModRoute::new(
            ir::Source::Controller(1),
            ir::ParamAddr::FilterCutoff { insert: 0 },
            1.0,
        ),
    }];
    grp.refresh_mod_mask();

    let mut zone = Zone::new(region, 60, RATE);
    zone.gain = 0.25;
    zone.group = 0;
    let mut plan = Plan::new(vec![zone], 16);
    plan.groups = vec![grp];

    let mut engine = Engine::new(Arc::new(plan), store.client(), RATE);
    let mut events = vec![
        note_on(0, 60, 0.9),
        note_on(0, 64, 0.9),
        note_on(0, 67, 0.9),
        note_on(0, 72, 0.9),
    ];
    for step in 0..32u64 {
        let val = ((step * 4).min(127)) as u8;
        events.push(cc(256 + step * 128, 1, val));
    }
    let out = render(&mut engine, &events, 8192);
    let max_delta = out
        .windows(2)
        .map(|w| (w[1][0] - w[0][0]).abs().max((w[1][1] - w[0][1]).abs()))
        .fold(0.0f32, f32::max);
    let max_d2 = out
        .windows(3)
        .map(|w| {
            (w[2][0] - 2.0 * w[1][0] + w[0][0])
                .abs()
                .max((w[2][1] - 2.0 * w[1][1] + w[0][1]).abs())
        })
        .fold(0.0f32, f32::max);
    let peak = out
        .iter()
        .map(|f| f[0].abs().max(f[1].abs()))
        .fold(0.0f32, f32::max);
    let rms = |sl: &[[f32; 2]]| {
        (sl.iter().map(|f| f[0] * f[0] + f[1] * f[1]).sum::<f32>() / (2.0 * sl.len() as f32)).sqrt()
    };
    let early_rms = rms(&out[64..256]);
    let late_rms = rms(&out[out.len() - 1024..]);
    assert!(peak > 0.1, "expected audible filtered signal, peak={peak}");
    assert!(
        late_rms > early_rms * 3.0,
        "expected CC1 filter sweep to open cutoff (60 Hz -> 1920 Hz): early_rms={early_rms} late_rms={late_rms}"
    );
    // Analytical max slope of 4 in-phase sines (220/277/330/440 Hz @ 0.25) is 0.0415;
    // analytical max 2nd-difference is 0.0019 (any step click jumps d2 by >= step size).
    assert!(
        max_delta < 0.046 && max_d2 < 0.004,
        "group-shared CC1 filter sweep clicked: max_delta={max_delta} max_d2={max_d2} peak={peak}"
    );
}
