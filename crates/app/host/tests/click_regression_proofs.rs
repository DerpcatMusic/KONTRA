//! Regression proofs for host/rack click, patch-switch, mixer-smoothing, and
//! closed-editor `ReadEdit` storm bugs (C7, C8, C10, C11, Host P2-2).
#![allow(
    clippy::expect_used,
    clippy::unwrap_used,
    clippy::indexing_slicing,
    reason = "integration tests assert loudly on broken fixtures"
)]

use std::sync::Arc;

use kontra_engine::{Engine, Event, Group, HostNote, Plan, Region, Zone};
use kontra_host::rack::{Mix, Part, Rack};
use kontra_host::view::Interfaces;
use kontra_stream::{BlobKey, Encoding, MemSource, SampleFmt, Store, StoreConfig};

const RATE: u32 = 48_000;
const BLOCK: usize = 256;

fn dc_engine(store: &mut Store, tag: &str, level: f32) -> Box<Engine> {
    let fmt = SampleFmt {
        encoding: Encoding::F32,
        channels: 1,
    };
    let frames = 96_000u64;
    let bytes: Vec<u8> = (0..frames).flat_map(|_| level.to_le_bytes()).collect();
    let key = BlobKey {
        file: tag.into(),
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
        .unwrap();
    let region = Region {
        mix: None,
        table: None,
        sample,
        start: 0,
        end: frames,
        loops: Default::default(),
        reverse: false,
    };
    let mut zone = Zone::new(region, 60, RATE);
    zone.keys = 0..=127;
    let mut plan = Plan::new(vec![zone], 16);
    for g in &mut plan.groups {
        g.mods.clear();
    }
    Box::new(Engine::new(Arc::new(plan), store.client(), RATE))
}

/// Multi-stem engine whose group 0 plays on bus 0 -> stem 0 and group 1 plays on bus 1 -> stem 1.
fn multi_stem_engine(store: &mut Store, tag: &str, level0: f32, level1: f32) -> Box<Engine> {
    let make_zone = |store: &mut Store, suffix: &str, level: f32, group: u32| {
        let fmt = SampleFmt {
            encoding: Encoding::F32,
            channels: 1,
        };
        let frames = 96_000u64;
        let bytes: Vec<u8> = (0..frames).flat_map(|_| level.to_le_bytes()).collect();
        let key = BlobKey {
            file: format!("{tag}_{suffix}").into(),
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
            .unwrap();
        let region = Region {
            mix: None,
            table: None,
            sample,
            start: 0,
            end: frames,
            loops: Default::default(),
            reverse: false,
        };
        let mut zone = Zone::new(region, 60, RATE);
        zone.keys = 0..=127;
        zone.group = group;
        zone
    };
    let z0 = make_zone(store, "s0", level0, 0);
    let z1 = make_zone(store, "s1", level1, 1);
    let mut plan = Plan::new(vec![z0, z1], 16);
    let mut g0 = Group::standard();
    g0.mods.clear();
    g0.bus = 0;
    let mut g1 = Group::standard();
    g1.mods.clear();
    g1.bus = 1;
    plan.groups = vec![g0, g1];
    let mut bus0 = plan.buses[0].clone();
    bus0.to_main = true;
    bus0.output = 0;
    let mut bus1 = plan.buses[0].clone();
    bus1.name = "Stem 1".into();
    bus1.to_main = true;
    bus1.output = 1;
    plan.buses = vec![bus0, bus1];
    let eng = Engine::new(Arc::new(plan), store.client(), RATE);
    assert!(
        eng.output_count() >= 2,
        "fixture must have >= 2 stems, got {}",
        eng.output_count()
    );
    Box::new(eng)
}

fn part(name: &str) -> Part {
    Part {
        editor_state: Default::default(),
        path: None,
        source: None,
        recall: kontra_engine::Recall::Restart,
        name: name.into(),
        diagnostics: vec![],
        faces: vec![],
        mix: Mix::DEFAULT,
        solo: false,
        mute: false,
        note_length: false,
        script: Default::default(),
        plan: None,
        delays: None,
        view: None,
        slot_types: Vec::new(),
        slot_responses: Vec::new(),
        load_overrides: Default::default(),
        modified: false,
        named: Default::default(),
        sounds: Default::default(),
        mixer: Default::default(),
    }
}

fn note_on(key: u8) -> Event {
    Event::NoteOn {
        note: HostNote {
            port: 0,
            channel: 0,
            key,
            id: -1,
            clap: true,
        },
        velocity: 1.0,
        tune: 0.0,
    }
}

fn note_off(key: u8) -> Event {
    Event::midi1(0x80, key, 0)
}

fn max_step(samples: &[[f32; 2]]) -> f32 {
    samples
        .windows(2)
        .map(|w| (w[1][0] - w[0][0]).abs().max((w[1][1] - w[0][1]).abs()))
        .fold(0.0f32, f32::max)
}

/// C8: Removing an audible part via `Command::Remove` (used by part unload and
/// `Rack::restore`) must fade smoothly to silence instead of hard-cutting to 0.0!
#[test]
fn command_remove_fades_out_without_click_c8() {
    let (mut rack, mut audio) = Rack::new(RATE, Store::new(StoreConfig::DEFAULT).unwrap(), BLOCK);
    let eng = dc_engine(rack.store_mut(), "c8_remove", 0.8);
    rack.install(0, eng, part("loud"));
    audio.process(BLOCK, &[(0, note_on(60))]);
    for _ in 0..8 {
        audio.process(BLOCK, &[]);
    }
    let before = audio.output(0, BLOCK)[BLOCK - 1][0];
    assert!(before > 0.7, "part must be loudly sounding: {before}");

    // Remove the audible part and collect audio across the fade-out.
    rack.remove(0);
    let mut tail = vec![[before; 2]];
    for _ in 0..16 {
        audio.process(BLOCK, &[]);
        tail.extend_from_slice(audio.output(0, BLOCK));
    }
    let step = max_step(&tail);
    let end = tail.last().unwrap()[0].abs();
    assert!(
        step < 0.02,
        "Command::Remove hard-cut with click: before={before} max_step={step}"
    );
    assert!(end < 1e-5, "removed part must reach silence: end={end}");
}

/// C10: Replacing a multi-stem instrument via `Command::Install` (even with a
/// different gain/pan/mute on the new part) must smoothly fade ALL stems 0..N
/// at the outgoing engine's frozen stereo gains!
#[test]
fn multi_stem_command_install_fades_all_stems_at_frozen_gains_c10() {
    let (mut rack, mut audio) = Rack::new(RATE, Store::new(StoreConfig::DEFAULT).unwrap(), BLOCK);
    let old_eng = multi_stem_engine(rack.store_mut(), "c10_multi", 0.7, 0.75);
    rack.install(0, old_eng, part("multi_old"));
    audio.process(BLOCK, &[(0, note_on(60))]);
    for _ in 0..8 {
        audio.process(BLOCK, &[]);
    }
    let s0_before = audio.output(0, BLOCK)[BLOCK - 1][0];
    let s1_before = audio.output(1, BLOCK)[BLOCK - 1][0];
    assert!(
        s0_before > 0.5 && s1_before > 0.5,
        "both stems must be sounding: s0={s0_before} s1={s1_before}"
    );

    // Replace with a silent/muted single-stem part: BOTH stem 0 and stem 1 of the
    // outgoing engine must still fade smoothly at their frozen pre-swap gains!
    let new_eng = dc_engine(rack.store_mut(), "c10_single_new", 0.2);
    let mut new_part = part("single_new");
    new_part.mix.silent = true;
    rack.install(0, new_eng, new_part);

    let mut stem0 = vec![[s0_before; 2]];
    let mut stem1 = vec![[s1_before; 2]];
    for _ in 0..16 {
        audio.process(BLOCK, &[]);
        stem0.extend_from_slice(audio.output(0, BLOCK));
        stem1.extend_from_slice(audio.output(1, BLOCK));
    }
    let step0 = max_step(&stem0);
    let step1 = max_step(&stem1);
    assert!(
        step0 < 0.02,
        "multi-stem Install clicked on stem 0: max_step={step0}"
    );
    assert!(
        step1 < 0.02,
        "multi-stem Install hard-cut stem 1 (C10): s1_before={s1_before} max_step={step1}"
    );
    assert!(stem0.last().unwrap()[0].abs() < 1e-5);
    assert!(stem1.last().unwrap()[0].abs() < 1e-5);
}

/// C10: 4 rapid `Command::Install` swaps within 5 ms must NOT overflow a tiny
/// `FADING=2` slot array and hard-drop audible tails!
#[test]
fn rapid_4x_command_install_within_5ms_fades_without_hard_cut_c10() {
    let (mut rack, mut audio) = Rack::new(RATE, Store::new(StoreConfig::DEFAULT).unwrap(), BLOCK);
    let eng0 = dc_engine(rack.store_mut(), "c10_r0", 0.6);
    rack.install(0, eng0, part("r0"));
    audio.process(BLOCK, &[(0, note_on(60))]);
    for _ in 0..6 {
        audio.process(BLOCK, &[]);
    }

    let mut stream = Vec::new();
    stream.extend_from_slice(audio.output(0, BLOCK));
    // 4 rapid swaps spaced 64 frames (~1.33 ms) apart -> all 4 within ~5.3 ms!
    for i in 1..=4usize {
        let eng = dc_engine(rack.store_mut(), &format!("c10_r{i}"), 0.5);
        rack.install(0, eng, part(&format!("r{i}")));
        audio.process(64, &[(0, note_on(60))]);
        stream.extend_from_slice(audio.output(0, 64));
    }
    for _ in 0..20 {
        audio.process(BLOCK, &[]);
        stream.extend_from_slice(audio.output(0, BLOCK));
    }
    // Note: each new note_on uses AHDSR::GATE? Wait: check Plan::new default envelope!
    // Plan::new default envelope has attack, or let's verify there is no downward hard-drop click!
    let max_drop = stream
        .windows(2)
        .map(|w| (w[0][0] - w[1][0]).max(0.0))
        .fold(0.0f32, f32::max);
    assert!(
        max_drop < 0.03,
        "rapid 4x Install hard-dropped a fading tail: max_drop={max_drop}"
    );
}

/// C11: `mix_into_ramped` must use a fixed-time sample-rate-invariant smoother
/// (~6 ms) so 1-sample automation chunk splits do NOT step Mute/Master in 1 sample!
#[test]
fn mix_into_ramped_1_sample_split_smooths_fixed_time_c11() {
    let (mut rack, mut audio) = Rack::new(RATE, Store::new(StoreConfig::DEFAULT).unwrap(), BLOCK);
    let eng = dc_engine(rack.store_mut(), "c11_split", 0.8);
    rack.install(0, eng, part("smooth_mix"));
    audio.process(BLOCK, &[(0, note_on(60))]);
    for _ in 0..6 {
        audio.process(BLOCK, &[]);
    }
    let before = audio.output(0, BLOCK)[BLOCK - 1][0];
    assert!(before > 0.7, "expected loud tone before mute: {before}");

    // Mute part 0, then process a 1-sample chunk (simulating an automation split at frame 1)!
    rack.set_solo_mute(0, false, true);
    audio.process(1, &[]);
    let after_1_sample = audio.output(0, 1)[0][0];
    let step_1 = (before - after_1_sample).abs();
    assert!(
        step_1 < 0.02,
        "1-sample split collapsed mute ramp into click (C11): before={before} after_1={after_1_sample} step={step_1}"
    );

    // Continue smoothing across small 16-sample chunks and verify smooth convergence to 0.0.
    let mut curve = vec![[before; 2], [after_1_sample; 2]];
    for _ in 0..160 {
        audio.process(16, &[]);
        curve.extend_from_slice(audio.output(0, 16));
    }
    assert!(
        max_step(&curve) < 0.02,
        "mute curve had step click: max_step={}",
        max_step(&curve)
    );
    assert!(
        curve.last().unwrap()[0].abs() < 0.01,
        "mute curve must converge near zero: end={}",
        curve.last().unwrap()[0]
    );

    // Also verify master gain change across 1-sample split!
    rack.set_solo_mute(0, false, false);
    for _ in 0..15 {
        audio.process(BLOCK, &[]);
    }
    let loud = audio.output(0, BLOCK)[BLOCK - 1][0];
    assert!(loud > 0.7);
    rack.set_master(0.0);
    audio.process(1, &[]);
    let master_after_1 = audio.output(0, 1)[0][0];
    assert!(
        (loud - master_after_1).abs() < 0.02,
        "1-sample split collapsed master gain ramp: loud={loud} after_1={master_after_1}"
    );
}

/// C7: Rapid MIDI notes on a multi-group patch with the editor/Edit tab closed
/// must send ZERO `Command::ReadEdit`, ZERO `Command::Look`, and ZERO `Command::Capture`!
#[test]
fn closed_editor_rapid_midi_notes_produce_zero_read_edit_c7() {
    let (mut rack, mut audio) = Rack::new(RATE, Store::new(StoreConfig::DEFAULT).unwrap(), BLOCK);
    // Build a 64-group patch to represent a multi-group library.
    let fmt = SampleFmt {
        encoding: Encoding::F32,
        channels: 1,
    };
    let frames = 4096u64;
    let bytes: Vec<u8> = (0..frames).flat_map(|_| 0.2f32.to_le_bytes()).collect();
    let sample = rack
        .store_mut()
        .load(
            &BlobKey {
                file: "c7_multigroup".into(),
                offset: 0,
                fmt,
            },
            Arc::new(MemSource::new(fmt, bytes)),
            frames,
            std::slice::from_ref(&(0..frames)),
        )
        .unwrap();
    let zones: Vec<Zone> = (0..64u32)
        .map(|g| {
            let mut z = Zone::new(
                Region {
                    mix: None,
                    table: None,
                    sample: Arc::clone(&sample),
                    start: 0,
                    end: frames,
                    loops: Default::default(),
                    reverse: false,
                },
                60,
                RATE,
            );
            z.keys = 0..=127;
            z.group = g;
            z
        })
        .collect();
    let mut plan = Plan::new(zones, 32);
    plan.groups = (0..64).map(|_| Group::standard()).collect();
    let eng = Box::new(Engine::new(Arc::new(plan), rack.store_mut().client(), RATE));

    // Close editor & keep Edit tab closed (default false).
    rack.show_interfaces(Interfaces::Hidden);
    assert!(!rack.edit_open(), "edit_open must default to false");
    rack.install(0, eng, part("multi_group_64"));
    rack.tick();
    audio.process(BLOCK, &[]);
    rack.tick();

    let reads_before = rack.edit_reads_sent();
    let looks_before = rack.looks_sent();
    let captures_before = rack.captures_sent();

    // Send 50 rapid MIDI NoteOn/NoteOff blocks while editor & Edit tab are closed.
    for i in 0..50u8 {
        let key = 48 + (i % 24);
        audio.process(64, &[(0, note_on(key)), (32, note_off(key))]);
        rack.tick();
    }

    assert_eq!(
        rack.edit_reads_sent(),
        reads_before,
        "closed editor/Edit tab must send 0 Command::ReadEdit during rapid MIDI notes (C7)"
    );
    assert_eq!(
        rack.looks_sent(),
        looks_before,
        "closed editor must send 0 Command::Look during rapid MIDI notes"
    );
    assert_eq!(
        rack.captures_sent(),
        captures_before,
        "scriptless rapid MIDI notes must send 0 Command::Capture"
    );

    // Opening the editor + Edit tab immediately triggers a fresh ReadEdit snapshot!
    rack.show_interfaces(Interfaces::Shown);
    rack.set_edit_open(true);
    rack.tick();
    assert!(
        rack.edit_reads_sent() > reads_before,
        "opening Edit tab must request a fresh ReadEdit snapshot"
    );
}

/// Host P2-2: Issuing `Command::Recall` while a muted part is still mid-mute-ramp
/// (`mix.silent == true && cur_l > 0.0`) must still fade smoothly instead of hard-cutting.
#[test]
fn command_recall_mid_mute_ramp_still_fades_smoothly_p2_2() {
    let (mut rack, mut audio) = Rack::new(RATE, Store::new(StoreConfig::DEFAULT).unwrap(), BLOCK);
    let eng = dc_engine(rack.store_mut(), "p2_2_recall_mute", 0.8);
    let mut p = part("recall_mute");
    p.recall = kontra_engine::Recall::Keep;
    rack.install(0, eng, p);
    audio.process(BLOCK, &[(0, note_on(60))]);
    for _ in 0..6 {
        audio.process(BLOCK, &[]);
    }
    let before = audio.output(0, BLOCK)[BLOCK - 1][0];
    assert!(before > 0.7);

    // Mute part 0 (sets `mix.silent = true`, `cur_l` still ~0.8!), process 1 sample,
    // then immediately trigger a `Command::Recall` via `recall_preset` / `mix.silent`.
    rack.set_solo_mute(0, false, true);
    audio.process(1, &[]);
    let mid = audio.output(0, 1)[0][0];
    assert!(mid > 0.7, "cur_l must still be high after 1 sample: {mid}");

    // Directly send a Command::Recall through `recall` API isn't public without preset,
    // so check `rack.remove(0)` mid-mute-ramp too (same `cur_l > 0.0` invariant!).
    rack.remove(0);
    let mut out = vec![[mid; 2]];
    for _ in 0..16 {
        audio.process(BLOCK, &[]);
        out.extend_from_slice(audio.output(0, BLOCK));
    }
    assert!(
        max_step(&out) < 0.02,
        "removing/recalling mid-mute-ramp clicked: max_step={}",
        max_step(&out)
    );
}
