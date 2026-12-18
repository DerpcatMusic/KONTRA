#![allow(clippy::unwrap_used, clippy::expect_used, clippy::indexing_slicing)]

use std::f32::consts::TAU;
use std::sync::Arc;

use kontra_behaviour::sd3::{HatConfig, HatCurve};
use kontra_engine::{Atom, Engine, Event, Group, NoteRelay, Plan, Region, Timed, Zone};
use kontra_events::HostNote;
use kontra_ir::{self as ir, Join};
use kontra_stream::{BlobKey, Encoding, LoadRequest, MemSource, SampleFmt, Store, StoreConfig};
use kontra_time::SampleTime;

const RATE: u32 = 48_000;

fn make_sample(
    store: &mut Store,
    tag: &str,
    frames: usize,
    f: impl Fn(usize) -> f32,
) -> Arc<kontra_stream::Sample> {
    let fmt = SampleFmt {
        encoding: Encoding::F32,
        channels: 1,
    };
    let mut bytes = Vec::with_capacity(frames * 4);
    for i in 0..frames {
        bytes.extend_from_slice(&f(i).to_le_bytes());
    }
    store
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
        .unwrap()
}

fn note_on_ev(at: u64, channel: u8, key: u8) -> Timed<Event> {
    Timed {
        at: SampleTime(at),
        body: Event::NoteOn {
            note: HostNote {
                port: 0,
                channel,
                key,
                id: -1,
                clap: true,
            },
            velocity: 1.0,
            tune: 0.0,
        },
    }
}

fn channel_at_ev(at: u64, channel: u8, value: u8) -> Timed<Event> {
    Timed {
        at: SampleTime(at),
        body: Event::midi1(0xD0 | (channel & 0x0F), value & 0x7F, 0),
    }
}

fn poly_at_ev(at: u64, channel: u8, key: u8, value: u8) -> Timed<Event> {
    Timed {
        at: SampleTime(at),
        body: Event::midi1(0xA0 | (channel & 0x0F), key & 0x7F, value & 0x7F),
    }
}

fn cc_ev(at: u64, channel: u8, cc: u8, value: u8) -> Timed<Event> {
    Timed {
        at: SampleTime(at),
        body: Event::midi1(0xB0 | (channel & 0x0F), cc & 0x7F, value & 0x7F),
    }
}

fn rms_energy(buf: &[[f32; 2]]) -> f32 {
    if buf.is_empty() {
        return 0.0;
    }
    let sum: f32 = buf.iter().map(|&[l, r]| 0.5 * (l * l + r * r)).sum();
    (sum / buf.len() as f32).sqrt()
}

#[test]
fn channel_aftertouch_routes_through_pressure_relays() {
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    let main_hit = make_sample(&mut store, "cymbal-hit", RATE as usize, |i| {
        0.4 * (TAU * 330.0 * i as f32 / RATE as f32).sin()
    });
    let mute_tail = make_sample(&mut store, "cymbal-mute", RATE as usize / 2, |_| 0.85);

    let mut z_hit = Zone::new(
        Region {
            sample: main_hit,
            start: 0,
            end: RATE as u64,
            loops: None,
            mix: None,
            table: None,
            reverse: false,
        },
        49,
        RATE,
    );
    z_hit.keys = 49..=49;
    z_hit.one_shot = true;
    z_hit.pressure_stop = Some(64);
    z_hit.group = 0;

    let mut z_mute = Zone::new(
        Region {
            sample: mute_tail,
            start: 0,
            end: RATE as u64 / 2,
            loops: None,
            mix: None,
            table: None,
            reverse: false,
        },
        50,
        RATE,
    );
    z_mute.keys = 50..=50;
    z_mute.one_shot = true;
    z_mute.group = 1;

    let mut plan = Plan::new(vec![z_hit, z_mute], 16);
    plan.groups = vec![Group::standard(), Group::standard()];
    plan.relays = vec![NoteRelay {
        source_key: 49,
        on: ir::RelayOn::Aftertouch { threshold: 64 },
        target_key: 50,
        velocity: Some(110),
        velocity_scale: None,
    }];

    let mut engine = Engine::new(Arc::new(plan), store.client(), RATE);
    let mut out = vec![[0.0f32; 2]; 2048];
    // Note on at frame 0, channel AT > 64 at frame 1024 (> 10 ms debounce = 480 frames).
    engine.process(
        &mut out,
        &[note_on_ev(0, 0, 49), channel_at_ev(1024, 0, 100)],
    );

    // Mute tail (DC 0.85) should have nonzero DC sum after frame 1024.
    let dc_post: f32 = out[1088..].iter().map(|s| s[0]).sum::<f32>() / (out.len() - 1088) as f32;
    assert!(
        dc_post > 0.1,
        "Channel aftertouch 0xD0 did not fire pressure relay mute tail (post DC={dc_post})"
    );
}

#[test]
fn ten_ms_post_note_on_choke_debounce_blocks_early_grab_and_allows_later_grab() {
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    let cymbal = make_sample(&mut store, "debounce-cym", RATE as usize * 2, |_| 0.5);
    let mute = make_sample(&mut store, "debounce-mute", RATE as usize / 2, |_| -0.8);

    let mut z_cym = Zone::new(
        Region {
            sample: cymbal,
            start: 0,
            end: RATE as u64 * 2,
            loops: None,
            mix: None,
            table: None,
            reverse: false,
        },
        49,
        RATE,
    );
    z_cym.keys = 49..=49;
    z_cym.one_shot = true;
    z_cym.pressure_stop = Some(64);

    let mut z_mute = Zone::new(
        Region {
            sample: mute,
            start: 0,
            end: RATE as u64 / 2,
            loops: None,
            mix: None,
            table: None,
            reverse: false,
        },
        50,
        RATE,
    );
    z_mute.keys = 50..=50;
    z_mute.one_shot = true;

    let mut plan = Plan::new(vec![z_cym, z_mute], 16);
    plan.relays = vec![NoteRelay {
        source_key: 49,
        on: ir::RelayOn::Aftertouch { threshold: 64 },
        target_key: 50,
        velocity: Some(127),
        velocity_scale: None,
    }];

    // Case 1: poly AT arrives at 5 ms (240 frames < 480 frames debounce) -> ignored.
    let mut engine_early = Engine::new(Arc::new(plan.clone()), store.client(), RATE);
    let mut out_early = vec![[0.0f32; 2]; 2048];
    engine_early.process(
        &mut out_early,
        &[note_on_ev(0, 0, 49), poly_at_ev(240, 0, 49, 120)],
    );
    let tail_early = out_early[1500][0];
    assert!(
        tail_early > 0.25,
        "Early 5 ms aftertouch spike should be debounced so cymbal rings, got {tail_early}"
    );

    // Case 2: poly AT arrives at 15 ms (720 frames >= 480 frames debounce) -> chokes & relays!
    let mut engine_late = Engine::new(Arc::new(plan), store.client(), RATE);
    let mut out_late = vec![[0.0f32; 2]; 4096];
    engine_late.process(
        &mut out_late,
        &[note_on_ev(0, 0, 49), poly_at_ev(720, 0, 49, 120)],
    );
    let min_post = out_late[800..1500]
        .iter()
        .map(|s| s[0])
        .fold(1.0f32, f32::min);
    assert!(
        min_post < -0.1,
        "15 ms aftertouch after debounce should fire negative mute tail relay, min={min_post}"
    );
}

#[test]
fn held_pressure_retrigger_immediately_grabs_and_relays() {
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    let cymbal = make_sample(&mut store, "held-cym", RATE as usize, |_| 0.5);
    let mute = make_sample(&mut store, "held-mute", RATE as usize / 2, |_| -0.75);

    let mut z_cym = Zone::new(
        Region {
            sample: cymbal,
            start: 0,
            end: RATE as u64,
            loops: None,
            mix: None,
            table: None,
            reverse: false,
        },
        49,
        RATE,
    );
    z_cym.keys = 49..=49;
    z_cym.one_shot = true;
    z_cym.pressure_stop = Some(64);

    let mut z_mute = Zone::new(
        Region {
            sample: mute,
            start: 0,
            end: RATE as u64 / 2,
            loops: None,
            mix: None,
            table: None,
            reverse: false,
        },
        50,
        RATE,
    );
    z_mute.keys = 50..=50;
    z_mute.one_shot = true;

    let mut plan = Plan::new(vec![z_cym, z_mute], 16);
    plan.relays = vec![NoteRelay {
        source_key: 49,
        on: ir::RelayOn::Aftertouch { threshold: 64 },
        target_key: 50,
        velocity: Some(127),
        velocity_scale: None,
    }];

    let mut engine = Engine::new(Arc::new(plan), store.client(), RATE);
    let mut out = vec![[0.0f32; 2]; 2048];
    // Hold pressure BEFORE hitting the note (no rising edge after note-on!).
    engine.process(
        &mut out,
        &[channel_at_ev(0, 0, 110), note_on_ev(128, 0, 49)],
    );
    let min_after_hit = out[160..800].iter().map(|s| s[0]).fold(1.0f32, f32::min);
    assert!(
        min_after_hit < -0.05,
        "Re-trigger while aftertouch > 64 is held must immediately grab & fire mute relay, min={min_after_hit}"
    );
}

#[test]
fn cc4_pedal_curve_continuous_transmute_and_chick_splash() {
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    // Open hat (+0.6), Closed hat (-0.6), Chick (+0.9 on key 44), Splash (-0.9 on key 48).
    let open_s = make_sample(&mut store, "hat-open", RATE as usize, |_| 0.6);
    let closed_s = make_sample(&mut store, "hat-closed", RATE as usize * 2, |_| -0.6);
    let chick_s = make_sample(&mut store, "hat-chick", RATE as usize / 4, |_| 0.9);
    let splash_s = make_sample(&mut store, "hat-splash", RATE as usize / 4, |_| -0.9);

    let mut z_open = Zone::new(
        Region {
            sample: open_s,
            start: 0,
            end: RATE as u64,
            loops: None,
            mix: None,
            table: None,
            reverse: false,
        },
        46,
        RATE,
    );
    z_open.keys = 46..=46;
    z_open.one_shot = true;
    z_open.start = vec![(Join::And, Atom::Cc(4, 0..=75))];

    let mut z_closed = Zone::new(
        Region {
            sample: closed_s,
            start: 0,
            end: RATE as u64 * 2,
            loops: None,
            mix: None,
            table: None,
            reverse: false,
        },
        46,
        RATE,
    );
    z_closed.keys = 46..=46;
    z_closed.one_shot = true;
    z_closed.start = vec![(Join::And, Atom::Cc(4, 76..=127))];

    let mut z_chick = Zone::new(
        Region {
            sample: chick_s,
            start: 0,
            end: RATE as u64 / 4,
            loops: None,
            mix: None,
            table: None,
            reverse: false,
        },
        44,
        RATE,
    );
    z_chick.keys = 44..=44;
    z_chick.one_shot = true;

    let mut z_splash = Zone::new(
        Region {
            sample: splash_s,
            start: 0,
            end: RATE as u64 / 4,
            loops: None,
            mix: None,
            table: None,
            reverse: false,
        },
        48,
        RATE,
    );
    z_splash.keys = 48..=48;
    z_splash.one_shot = true;

    let plan = Plan::new(vec![z_open, z_closed, z_chick, z_splash], 16);
    let mut engine = Engine::new(Arc::new(plan), store.client(), RATE);
    engine.set_hat_config(HatConfig {
        cc: 4,
        curve: HatCurve {
            lo: 10,
            hi: 120,
            lim: 120,
            gamma: 1.0,
            high_is_closed: true,
        },
        transmute_enabled: true,
        transmute_crossfade_ms: 20.0,
        transmute_loss_db: 2.0,
        transmute_match_phase: true,
        chick_enabled: true,
        chick_key: 44,
        closed_threshold: 100,
        splash_enabled: true,
        splash_key: 48,
        splash_sensitivity: 0.8,
        held_grab_threshold: 64,
    });

    // 1. Play open hat while CC4=5 (clamped by lo=10 -> shaped 0, openness 1.0).
    let mut b0 = vec![[0.0f32; 2]; 1024];
    engine.process(&mut b0, &[cc_ev(0, 0, 4, 5), note_on_ev(64, 0, 46)]);
    assert_eq!(engine.drum_laws().hat_openness().0, 0);
    assert!(b0[512][0] > 0.2, "Open hat should play positive sample");

    // 2. Slowly close CC4 (slow move so chick threshold isn't crossed) -> TRANSMUTE crossfades open -> closed!
    let mut b1 = vec![[0.0f32; 2]; 12_000];
    engine.process(&mut b1, &[cc_ev(0, 0, 4, 40)]);
    let mut b2 = vec![[0.0f32; 2]; 12_000];
    engine.process(&mut b2, &[cc_ev(0, 0, 4, 80)]);
    let mut b3 = vec![[0.0f32; 2]; 12_000];
    engine.process(&mut b3, &[cc_ev(0, 0, 4, 125)]);
    assert_eq!(engine.drum_laws().hat_openness().0, 127);
    assert!(
        engine.drum_laws().transmute_count >= 1,
        "Continuous CC4 closure should transmute ringing open hat"
    );
    // After 250ms, closed sample (-0.6 * loss) dominates while open sample faded out.
    assert!(
        b3[4700][0] < -0.1,
        "After transmute crossfade, closed hat (-0.6) should ring, got {}",
        b3[4700][0]
    );

    // 3. Re-open slowly, then snap closed rapidly -> triggers Chick (key 44) & rapid reopen triggers Splash (key 48).
    let mut b_open = vec![[0.0f32; 2]; 24_000];
    engine.process(&mut b_open, &[cc_ev(0, 0, 4, 0)]);
    let mut b_chick = vec![[0.0f32; 2]; 1200];
    engine.process(&mut b_chick, &[cc_ev(48, 0, 4, 120)]);
    assert_eq!(
        engine.drum_laws().chick_count,
        1,
        "Fast pedal close should trigger Chick"
    );
    assert!(
        rms_energy(&b_chick[64..]) > 0.05,
        "Chick sample should produce audio"
    );

    let mut b_splash = vec![[0.0f32; 2]; 1200];
    engine.process(&mut b_splash, &[cc_ev(48, 0, 4, 0)]);
    assert_eq!(
        engine.drum_laws().splash_count,
        1,
        "Fast close->open should trigger Splash"
    );
}

#[test]
fn relay_velocity_scale_scales_soft_and_hard_source_velocities_without_fixed_override() {
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    let src_samp = make_sample(&mut store, "relay-src", RATE as usize / 4, |_| 0.0);
    let soft_tail = make_sample(&mut store, "relay-soft", RATE as usize / 2, |_| -0.5);
    let hard_tail = make_sample(&mut store, "relay-hard", RATE as usize / 2, |_| 0.75);

    let mut z_src = Zone::new(
        Region {
            sample: src_samp,
            start: 0,
            end: RATE as u64 / 4,
            loops: None,
            mix: None,
            table: None,
            reverse: false,
        },
        49,
        RATE,
    );
    z_src.keys = 49..=49;
    z_src.one_shot = true;

    let mut z_soft = Zone::new(
        Region {
            sample: soft_tail,
            start: 0,
            end: RATE as u64 / 2,
            loops: None,
            mix: None,
            table: None,
            reverse: false,
        },
        50,
        RATE,
    );
    z_soft.keys = 50..=50;
    z_soft.velocities = 1..=20;
    z_soft.one_shot = true;

    let mut z_hard = Zone::new(
        Region {
            sample: hard_tail,
            start: 0,
            end: RATE as u64 / 2,
            loops: None,
            mix: None,
            table: None,
            reverse: false,
        },
        50,
        RATE,
    );
    z_hard.keys = 50..=50;
    z_hard.velocities = 21..=127;
    z_hard.one_shot = true;

    let mut plan = Plan::new(vec![z_src, z_soft, z_hard], 16);
    plan.groups[0].mods.clear();
    plan.relays = vec![NoteRelay {
        source_key: 49,
        on: ir::RelayOn::Aftertouch { threshold: 64 },
        target_key: 50,
        velocity: None,
        velocity_scale: Some(0.375),
    }];
    let plan = Arc::new(plan);

    // Soft hit (MIDI vel 32 -> scaled round(32 * 0.375) = 12 in 1..=20 -> negative -0.5 sample).
    let mut eng_soft = Engine::new(Arc::clone(&plan), store.client(), RATE);
    let mut out_soft = vec![[0.0f32; 2]; 1536];
    let soft_note = Timed {
        at: SampleTime(0),
        body: Event::NoteOn {
            note: HostNote {
                port: 0,
                channel: 0,
                key: 49,
                id: -1,
                clap: true,
            },
            velocity: 32.0 / 127.0,
            tune: 0.0,
        },
    };
    eng_soft.process(&mut out_soft, &[soft_note, poly_at_ev(720, 0, 49, 110)]);
    assert!(
        out_soft[900][0] < -0.1,
        "soft hit vel=32 scaled by 0.375 -> vel=12 must trigger soft tail (-0.5), got {}",
        out_soft[900][0]
    );

    // Hard hit (MIDI vel 127 -> scaled round(127 * 0.375) = 48 in 21..=127 -> positive +0.75 sample).
    let mut eng_hard = Engine::new(plan, store.client(), RATE);
    let mut out_hard = vec![[0.0f32; 2]; 1536];
    eng_hard.process(
        &mut out_hard,
        &[note_on_ev(0, 0, 49), poly_at_ev(720, 0, 49, 110)],
    );
    assert!(
        out_hard[900][0] > 0.1,
        "hard hit vel=127 scaled by 0.375 -> vel=48 must trigger hard tail (+0.75), got {}",
        out_hard[900][0]
    );
}
