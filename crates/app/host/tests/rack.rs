//! The rack: parts swap in while audio runs, listen on their channel, sum
//! into their output pair, and stop on panic.
#![cfg(test)]

use std::sync::Arc;

use kontra_engine::{Engine, Event, HostNote, Plan, Region, Zone};
use kontra_host::rack::{Hold, Mix, Part, Rack, RackAudio};
use kontra_stream::{BlobKey, Encoding, MemSource, SampleFmt, Store, StoreConfig};

const RATE: u32 = 48_000;
const BLOCK: usize = 256;

/// An engine whose one zone plays a constant `level` on every key.
fn engine(store: &mut Store, level: f32) -> Box<Engine> {
    let plan = plan_of(store, level);
    Box::new(Engine::new(Arc::new(plan), store.client(), RATE))
}

/// The plan of [`engine`].
fn plan_of(store: &mut Store, level: f32) -> Plan {
    let fmt = SampleFmt {
        encoding: Encoding::F32,
        channels: 1,
    };
    let frames = 96_000;
    let bytes = (0..frames).flat_map(|_| level.to_le_bytes()).collect();
    let key = BlobKey {
        file: format!("dc{level}").into(),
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
    plan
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

fn note(channel: u8) -> Event {
    Event::NoteOn {
        note: HostNote {
            port: 0,
            channel,
            key: 60,
            id: -1,
            clap: true,
        },
        velocity: 1.0,
        tune: 0.0,
    }
}

fn rack() -> (Rack, RackAudio) {
    Rack::new(RATE, Store::new(StoreConfig::DEFAULT).unwrap(), BLOCK)
}

/// The mean of output pair `n`'s left side over its last block.
fn level(audio: &RackAudio, n: usize) -> f32 {
    let o = audio.output(n, BLOCK);
    o.iter().map(|s| s[0]).sum::<f32>() / o.len() as f32
}

/// A few blocks with `input` at the start of the first; the outputs' levels
/// at the end.
fn play(audio: &mut RackAudio, input: &[(u32, Event)]) -> [f32; 2] {
    audio.process(BLOCK, input);
    for _ in 0..40 {
        audio.process(BLOCK, &[]);
    }
    [level(audio, 0), level(audio, 1)]
}

#[test]
fn parts_listen_on_their_channel_and_play_into_their_output() {
    let (mut rack, mut audio) = rack();
    let a = engine(rack.store_mut(), 0.25);
    let b = engine(rack.store_mut(), 0.5);
    rack.install(0, a, part("a"));
    rack.install(1, b, part("b"));
    rack.set_mix(
        0,
        Mix {
            channel: 1,
            output: 0,
            ..Mix::DEFAULT
        },
    );
    rack.set_mix(
        1,
        Mix {
            channel: 2,
            output: 1,
            ..Mix::DEFAULT
        },
    );
    // Channel 2 (index 1) plays part b alone, on output 1.
    let [l0, l1] = play(&mut audio, &[(0, note(1))]);
    assert!(l0.abs() < 1e-4, "part a heard channel 2: {l0}");
    assert!(l1 > 0.1, "part b silent: {l1}");
    // Channel 1 adds part a on output 0.
    let [l0, _] = play(&mut audio, &[(17, note(0))]);
    assert!(l0 > 0.05, "part a silent: {l0}");
}

/// Kontakt's ports A to D: a part on B1 (17) hears channel 1 of port B
/// only, a part on A1 port A's, and the port rides on a controller's packet
/// too.
#[test]
fn parts_listen_on_their_port_and_channel_a1_to_d16() {
    let (mut rack, mut audio) = rack();
    let a = engine(rack.store_mut(), 0.25);
    let b = engine(rack.store_mut(), 0.5);
    rack.install(0, a, part("a"));
    rack.install(1, b, part("b"));
    for (n, channel) in [(0, 1), (1, 17)] {
        let output = n as u8;
        rack.set_mix(
            n,
            Mix {
                channel,
                output,
                ..Mix::DEFAULT
            },
        );
    }
    let on_port = |port: u8| match note(0) {
        Event::NoteOn {
            note,
            velocity,
            tune,
        } => Event::NoteOn {
            note: HostNote { port, ..note },
            velocity,
            tune,
        },
        other => other,
    };
    let [l0, l1] = play(&mut audio, &[(0, on_port(1))]);
    assert!(l0.abs() < 1e-4, "A1 heard port B: {l0}");
    assert!(l1 > 0.1, "B1 silent: {l1}");
    let [l0, _] = play(&mut audio, &[(0, on_port(0))]);
    assert!(l0 > 0.05, "A1 silent on port A: {l0}");
    // Omni listens to every channel of port A, not to ports B-D; otherwise a
    // CLAP host that fans a track's MIDI out to all four note ports triggers
    // the same note four times.
    rack.set_mix(
        0,
        Mix {
            channel: 0,
            output: 0,
            ..Mix::DEFAULT
        },
    );
    let [l0, l1] = play(&mut audio, &[(0, on_port(1))]);
    assert!(l0.abs() < 1e-4, "Omni heard port B: {l0}");
    assert!(l1 > 0.1, "B1 silent on port B: {l1}");
    let cc = Event::midi1(0xB0, 7, 100);
    let Event::Ump([word, extra]) = cc else {
        panic!("a MIDI 1 controller is a UMP: {cc:?}")
    };
    let on_b = Event::Ump([word | 1 << 24, extra]);
    assert_eq!((on_b.port(), on_b.port_channel()), (Some(1), Some(16)));
}

#[test]
fn master_solo_and_panic_reach_the_audio_side() {
    let (mut rack, mut audio) = rack();
    let a = engine(rack.store_mut(), 0.5);
    let b = engine(rack.store_mut(), 0.25);
    rack.install(0, a, part("a"));
    rack.install(1, b, part("b"));
    rack.set_mix(
        1,
        Mix {
            output: 0,
            ..Mix::DEFAULT
        },
    );
    let [both, _] = play(&mut audio, &[(0, note(0))]);
    rack.set_master(0.5);
    let [half, _] = play(&mut audio, &[]);
    assert!((half / both - 0.5).abs() < 0.02, "master: {both} → {half}");
    rack.set_solo_mute(1, true, false);
    let [solo, _] = play(&mut audio, &[]);
    assert!(solo < half * 0.5, "solo b kept a: {half} → {solo}");
    rack.panic();
    let [after, _] = play(&mut audio, &[]);
    // Meters hold the peak since they were last read: the fade-out, then
    // silence.
    assert!(rack.meters().master[0] > 1e-3);
    audio.process(BLOCK, &[]);
    assert!(after.abs() < 1e-4, "panic left sound: {after}");
    let m = rack.meters();
    assert!(m.master[0] < 1e-3);
}

#[test]
fn a_new_part_swaps_in_while_audio_runs_and_the_old_one_is_freed_off_audio() {
    let (mut rack, mut audio) = rack();
    let a = engine(rack.store_mut(), 0.25);
    rack.install(0, a, part("a"));
    let [first, _] = play(&mut audio, &[(0, note(0))]);
    // The replacement is built here, on this (control) thread, while the
    // audio side keeps rendering the old part.
    let b = engine(rack.store_mut(), 0.5);
    audio.process(BLOCK, &[]);
    rack.install(0, b, part("b"));
    let [second, _] = play(&mut audio, &[(0, note(0))]);
    assert!(second > first * 1.5, "{first} → {second}");
    assert_eq!(rack.parts()[0].as_ref().unwrap().name, "b");
    rack.tick();
    rack.remove(0);
    let [gone, _] = play(&mut audio, &[(0, note(0))]);
    assert!(gone.abs() < 1e-4);
    rack.tick();
    assert!(rack.stats().is_some());
}

/// A swap under a held note, as Kontakt loading over a playing
/// instrument: the old voice fades out (never cut dead, never left
/// sounding), the new instrument starts nothing for the key still held,
/// and the key's note-off and next press sound one voice, not two.
#[test]
fn a_swap_under_a_held_note_leaves_no_voice_stuck_dropped_or_doubled() {
    let (mut rack, mut audio) = rack();
    let a = engine(rack.store_mut(), 0.25);
    rack.install(0, a, part("a"));
    let [held, _] = play(&mut audio, &[(0, note(0))]);
    assert!(held > 0.1, "{held}");
    let b = engine(rack.store_mut(), 0.5);
    rack.install(0, b, part("b"));
    audio.process(BLOCK, &[]);
    let fading = level(&audio, 0);
    assert!(
        fading > 0.0 && fading < held,
        "the old voice fades out: {held} → {fading}"
    );
    let [after, _] = play(&mut audio, &[]);
    assert!(after.abs() < 1e-4, "a voice outlived the swap: {after}");
    let off = Event::NoteOff(kontra_engine::HostPattern {
        port: 0,
        channel: 0,
        key: 60,
        id: -1,
        clap: true,
    });
    let [released, _] = play(&mut audio, &[(0, off)]);
    assert!(released.abs() < 1e-4, "{released}");
    let [again, _] = play(&mut audio, &[(0, note(0))]);
    let (mut alone, mut audio_alone) = self::rack();
    let b = engine(alone.store_mut(), 0.5);
    alone.install(0, b, part("b"));
    let [once, _] = play(&mut audio_alone, &[(0, note(0))]);
    assert!(
        (again - once).abs() < 1e-3,
        "{again} is not one voice ({once})"
    );
    let [ended, _] = play(&mut audio, &[(0, off)]);
    assert!(ended.abs() < 1e-4, "the new voice stuck: {ended}");
}

/// Swapping between two instruments 50 times holds no more sample pages
/// than swapping twice.
#[test]
fn fifty_swaps_hold_no_more_than_two() {
    let dir = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join("swap-memory");
    let _ = std::fs::remove_dir_all(&dir);
    sfz_library(&dir, "");
    std::fs::write(dir.join("b.wav"), tone_wav()).unwrap();
    std::fs::write(dir.join("y.sfz"), "<region> sample=b.wav key=60\n").unwrap();
    let (mut rack, mut audio) = rack();
    let mut at = Vec::new();
    for n in 0..50 {
        let file = if n % 2 == 0 { "x.sfz" } else { "y.sfz" };
        rack.load(0, &dir.join(file)).unwrap();
        play(&mut audio, &[(0, note(0))]);
        rack.tick();
        at.push(rack.store().pinned_bytes());
    }
    // Process RSS is not checked: other tests in this binary allocate in parallel, so it
    // measured their noise (a release gate failed on 4.7 MiB "growth").
    // Likewise, `kontra_prepare`'s `HEADS_KEPT=2` cache is process-global, so parallel
    // tests can evict `x.sfz` during early swaps (`at[1]` = 1 instrument instead of 2);
    // verify all 50 swaps stay bounded within `[one, 2 * one]`.
    let one = at[0];
    assert!(one > 0);
    assert!(
        at.iter().all(|&b| b >= one && b <= one * 2),
        "sample pages held exceeded 2 instruments ({one}..={}): {at:?}",
        one * 2
    );
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn the_audio_side_moves_to_the_audio_thread() {
    fn send<T: Send + 'static>(_: &T) {}
    let (rack, audio) = rack();
    send(&audio);
    send(&rack);
    std::thread::spawn(move || drop(audio)).join().unwrap();
}

#[test]
fn a_part_moved_to_another_channel_lets_go_of_the_old_channels_notes() {
    let (mut rack, mut audio) = rack();
    let a = engine(rack.store_mut(), 0.5);
    rack.install(0, a, part("a"));
    rack.set_mix(
        0,
        Mix {
            channel: 1,
            ..Mix::DEFAULT
        },
    );
    let [held, _] = play(&mut audio, &[(0, note(0))]);
    assert!(held > 0.1, "{held}");
    // Its note-off on channel 1 can no longer reach it once it listens on 2.
    rack.set_mix(
        0,
        Mix {
            channel: 2,
            ..Mix::DEFAULT
        },
    );
    let [after, _] = play(&mut audio, &[]);
    assert!(
        after.abs() < 1e-4,
        "the channel-1 note still sounds: {after}"
    );
}

/// The host stopping lets go of what it played, pedal down or not, as v2
/// did: a host that sends no note-off at stop leaves nothing sounding.
#[test]
fn the_host_stopping_lets_go_of_its_notes_and_the_pedal() {
    let (mut rack, mut audio) = rack();
    let a = engine(rack.store_mut(), 0.5);
    rack.install(0, a, part("a"));
    audio.set_transport(true, 0.0, (4, 4));
    let pedal = Event::midi1(0xB0, 64, 127);
    let [held, _] = play(&mut audio, &[(0, pedal), (0, note(0))]);
    assert!(held > 0.1, "{held}");
    audio.set_transport(true, 1.0, (4, 4));
    let [running, _] = play(&mut audio, &[]);
    assert!(running > 0.1, "a running song let go: {running}");
    audio.set_transport(false, 1.0, (4, 4));
    let [stopped, _] = play(&mut audio, &[]);
    assert!(stopped.abs() < 1e-4, "the note still sounds: {stopped}");
}

#[test]
fn played_events_reach_every_part_whatever_its_channel() {
    let (mut rack, mut audio) = rack();
    let a = engine(rack.store_mut(), 0.5);
    rack.install(0, a, part("a"));
    rack.set_mix(
        0,
        Mix {
            channel: 2,
            ..Mix::DEFAULT
        },
    );
    rack.play(note(0));
    let [level, _] = play(&mut audio, &[]);
    assert!(level > 0.1, "{level}");
}

#[test]
fn a_panic_ends_what_was_played_before_it_and_the_player_needs_no_rack() {
    let (mut rack, mut audio) = rack();
    let a = engine(rack.store_mut(), 0.5);
    rack.install(0, a, part("a"));
    let player = rack.player();
    let held = std::thread::spawn(move || {
        player.play(note(0));
        player.panic();
    });
    held.join().unwrap();
    let [level, _] = play(&mut audio, &[]);
    assert!(
        level.abs() < 1e-4,
        "the note played before the panic sounds: {level}"
    );
    rack.panic();
    rack.play(note(0));
    let [level, _] = play(&mut audio, &[]);
    assert!(
        level > 0.1,
        "the note played after the panic is gone: {level}"
    );
}

#[test]
fn a_held_part_sounds_its_hold_later_and_its_notes_still_end() {
    let (mut rack, mut audio) = rack();
    let a = engine(rack.store_mut(), 0.5);
    rack.install(0, a, part("a"));
    rack.set_hold(0, Hold::flat(3 * BLOCK as u32));
    audio.process(BLOCK, &[(0, note(0))]);
    for _ in 0..2 {
        assert!(level(&audio, 0).abs() < 1e-4, "the held note sounds early");
        audio.process(BLOCK, &[]);
    }
    assert!(level(&audio, 0).abs() < 1e-4, "the held note sounds early");
    let [on, _] = play(&mut audio, &[]);
    assert!(on > 0.1, "the held note never sounds: {on}");
    // A shorter hold lets the notes held under the longer one go.
    rack.set_hold(0, Hold::flat(0));
    let [off, _] = play(&mut audio, &[]);
    assert!(off.abs() < 1e-4, "a note outlived its hold change: {off}");
}

#[test]
fn hold_changes_before_one_block_keep_the_latest_release() {
    let (mut rack, mut audio) = rack();
    let a = engine(rack.store_mut(), 0.5);
    rack.install(0, a, part("a"));
    rack.set_hold(0, Hold::flat(8 * BLOCK as u32));
    audio.process(BLOCK, &[(0, note(0))]);
    // The note is due at 8 blocks; both changes land before one block.
    rack.set_hold(0, Hold::flat(0));
    rack.set_hold(0, Hold::flat(1));
    let [off, _] = play(&mut audio, &[]);
    assert!(
        off.abs() < 1e-4,
        "the held note outlived its release: {off}"
    );
}

#[test]
fn a_legato_waits_its_own_hold_and_a_legato_script_keeps_the_order() {
    for mono in [false, true] {
        let (mut rack, mut audio) = rack();
        let a = engine(rack.store_mut(), 0.5);
        rack.install(0, a, part("a"));
        let hold = Hold {
            steps: [(127, 6 * BLOCK as u32, 0); 8],
            mono,
        };
        rack.set_hold(0, hold);
        audio.process(BLOCK, &[(0, note(0))]);
        // Another key is down: a legato, with no hold of its own.
        audio.process(BLOCK, &[(0, note(1))]);
        audio.process(BLOCK, &[]);
        let sounds = level(&audio, 0) > 0.1;
        assert_eq!(sounds, !mono, "a legato's onset, mono {mono}");
    }
}

/// A DC part whose script loads a high-pass into insert 0 in `on init`
/// and empties the slot again from `on note`, as Shreddage loads an EQ.
fn effect_loading(store: &mut Store) -> Box<Engine> {
    let plan = effect_plan(store, 7, 0);
    Box::new(Engine::new(Arc::new(plan), store.client(), RATE))
}

/// A part's plan whose script loads effect type `init` (7, a high-pass;
/// 0 empties) into insert slot 0 in `on init` and `note` on each note.
fn effect_plan(store: &mut Store, init: u16, note: u16) -> Plan {
    use kontra_engine::ir;
    let mut plan = plan_of(store, 0.5);
    plan.inserts = vec![None];
    let high = ir::Filter {
        pass: ir::Pass::High,
        hz: 10_000.0,
        stages: 1,
        ladder: None,
        damping: [2.0; 3],
        gain: 1.0,
        octaves: 0.0,
        q_octaves: 0.0,
        band_2v1: false,
    };
    let ty = |id, effect| ir::SlotType {
        id,
        subtype: false,
        reads: 0,
        kind: id,
        effect,
        laws: Vec::new().into(),
        model: None,
    };
    let effect = ir::Effect {
        kind: ir::EffectKind::Filter(high),
        bypass: false,
        output: 1.0,
        dry: 0.0,
    };
    plan.slot_shapes.types = vec![ty(0, None), ty(7, Some(effect))];
    let script = kontra_ksp::compile(
        &format!(
            "on init
                declare $a
                $a := set_engine_par($ENGINE_PAR_EFFECT_TYPE, {init}, -1, 0, 1)
            end on
            on note
                $a := set_engine_par($ENGINE_PAR_EFFECT_TYPE, {note}, -1, 0, 1)
            end on"
        ),
        &[],
    )
    .unwrap();
    plan.scripts = vec![kontra_host::script::plan(&script, &[], &[])];
    plan
}

/// A preset recalled by restarting the part's engine keeps the effects its
/// script loaded since the part loaded: the restart's plan has them.
#[test]
fn a_restarted_recall_keeps_the_effects_a_script_loaded_after_init() {
    let (mut rack, mut audio) = rack();
    let plan = Arc::new(effect_plan(rack.store_mut(), 0, 7));
    let engine = Box::new(Engine::new(
        Arc::clone(&plan),
        rack.store_mut().client(),
        RATE,
    ));
    let base = Some(std::path::PathBuf::from("dc.nki"));
    let p = Part {
        path: base.clone(),
        source: base,
        plan: Some(plan),
        ..part("a")
    };
    rack.install(0, engine, p);
    play(&mut audio, &[(0, note(0))]);
    rack.tick();
    let high = |rack: &Rack| {
        let p = rack.parts()[0].as_ref().unwrap();
        let slot = p
            .plan
            .as_ref()
            .and_then(|plan| plan.inserts.first().cloned());
        (p.slot_types.clone(), slot.flatten().is_some())
    };
    // Type 7 is the plan's second slot type.
    let loaded = vec![(kontra_engine::ir::RackAt::Inserts, 0, 1)];
    assert_eq!(high(&rack).0, loaded, "the note's load is recorded");
    let preset = kontra_host::instrument::Preset {
        name: "b".into(),
        base: "dc.nki".into(),
        saved: Vec::new(),
        effects: false,
    };
    assert!(rack.recall(0, &preset, None));
    assert_eq!(high(&rack), (loaded, true), "the restart's plan has it");
}

#[test]
fn an_effect_type_a_script_loads_is_built_off_audio_swapped_in_and_saved() {
    let (mut rack, mut audio) = rack();
    let e = effect_loading(rack.store_mut());
    rack.install(
        0,
        e,
        Part {
            path: Some("dc.nki".into()),
            ..part("a")
        },
    );
    // The high-pass from init holds the DC back; the note asks to empty it.
    let [held, _] = play(&mut audio, &[(0, note(0))]);
    assert!(held.abs() < 1e-3, "the init high-pass is not in: {held}");
    rack.tick();
    let [open, _] = play(&mut audio, &[]);
    assert!(
        (open - 0.5).abs() < 1e-3,
        "the emptied slot did not swap in: {open}"
    );
    let p = rack.parts()[0].as_ref().unwrap();
    assert_eq!(p.slot_types, [(kontra_engine::ir::RackAt::Inserts, 0, 0)]);
    // The old unit comes back to be freed here; the save carries the type.
    rack.tick();
    let saved = rack.save();
    let json = saved.write();
    assert_eq!(kontra_host::state::Saved::read(&json), saved);
    assert_eq!(saved.parts[0].slot_types.len(), 1, "{json}");
}

/// A part whose insert convolves with a unit response until its note-on script
/// loads the plan's response "half" from `wav`, written as `name`; returns
/// the rack after that note's block, the convolver still on the unit.
fn loading_response(wav: &[u8], name: &str) -> (Rack, RackAudio) {
    use kontra_engine::{Response, ir};
    let file = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join(name);
    std::fs::write(&file, wav).unwrap();
    let (mut rack, mut audio) = rack();
    let mut plan = plan_of(rack.store_mut(), 0.5);
    plan.inserts = vec![Some(ir::Effect {
        kind: ir::EffectKind::Convolution { impulse: 0 },
        bypass: false,
        output: 1.0,
        dry: 0.0,
    })];
    plan.impulses = vec![Some(Response {
        left: vec![1.0],
        right: vec![1.0],
    })];
    let law = ir::Impulse {
        sample: 0,
        reverse: false,
        normalize: None,
        predelay_ms: 0.0,
        cuts: None,
        envelope: None,
        mix: None,
        size: [1.0, 1.0],
        length: 1.0,
        window_whole: false,
        rate_divisor: 1.0,
        er_lr_boundary: None,
    };
    plan.impulse_laws = vec![("room".into(), law)];
    let sample = ir::Sample {
        name: "Half.wav".into(),
        file,
        offset: 0,
        len: None,
        channels: 0,
        frames: 0,
        rate: 0,
        keystream: None,
        raw: None,
    };
    plan.responses = vec![("half".into(), sample)];
    let script = kontra_ksp::compile(
        "on note
            load_ir_sample(\"Half.ncw\", 0, $NI_INSERT_BUS)
        end on",
        &[],
    )
    .unwrap();
    plan.scripts = vec![kontra_host::script::plan(&script, &[], &[])];
    let plan = Arc::new(plan);
    let e = Box::new(Engine::new(
        Arc::clone(&plan),
        rack.store_mut().client(),
        RATE,
    ));
    let info = Part {
        path: Some("ir.nki".into()),
        plan: Some(plan),
        ..part("a")
    };
    rack.install(0, e, info);
    let [room, _] = play(&mut audio, &[(0, note(0))]);
    assert!((room - 0.5).abs() < 1e-3, "{room}");
    (rack, audio)
}

/// A recall reloads the response a script put into a convolution it made
/// itself (no response yet, `Impulse::NONE`), prepared as a fresh one.
#[test]
fn a_recall_reloads_a_response_into_a_script_made_convolution() {
    use kontra_engine::ir;
    let file = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join("rack-none.wav");
    std::fs::write(&file, half_wav()).unwrap();
    let (mut rack, _audio) = rack();
    let mut plan = plan_of(rack.store_mut(), 0.5);
    plan.inserts = vec![Some(ir::Effect {
        kind: ir::EffectKind::Convolution {
            impulse: ir::Impulse::NONE,
        },
        bypass: false,
        output: 1.0,
        dry: 1.0,
    })];
    plan.responses = vec![(
        "half".into(),
        ir::Sample {
            name: "Half.wav".into(),
            file,
            offset: 0,
            len: None,
            channels: 0,
            frames: 0,
            rate: 0,
            keystream: None,
            raw: None,
        },
    )];
    assert!(plan.load_response(ir::RackAt::Inserts, 0, "Half", RATE));
    let Some(Some(ir::Effect {
        kind: ir::EffectKind::Convolution { impulse },
        ..
    })) = plan.inserts.first()
    else {
        panic!("no convolution");
    };
    assert_eq!(*impulse, 0);
    assert_eq!(plan.impulse_laws[0].1, plan.slot_shapes.fresh_impulse());
}

/// One frame at half scale, 16-bit stereo.
fn half_wav() -> Vec<u8> {
    let half = 16_384i16.to_le_bytes();
    let mut wav = b"RIFF".to_vec();
    wav.extend(40u32.to_le_bytes());
    wav.extend(b"WAVEfmt ");
    wav.extend(16u32.to_le_bytes());
    wav.extend([1, 0, 2, 0]);
    wav.extend(RATE.to_le_bytes());
    wav.extend((RATE * 4).to_le_bytes());
    wav.extend([4, 0, 16, 0]);
    wav.extend(b"data");
    wav.extend(4u32.to_le_bytes());
    wav.extend(half.iter().chain(&half));
    wav
}

#[test]
fn a_response_a_script_loads_later_is_decoded_off_audio_swapped_in_and_saved() {
    use kontra_engine::ir;
    let (mut rack, mut audio) = loading_response(&half_wav(), "rack-half.wav");
    rack.tick();
    let [half, _] = play(&mut audio, &[]);
    assert!(
        (half - 0.25).abs() < 1e-3,
        "the response did not swap in: {half}"
    );
    let p = rack.parts()[0].as_ref().unwrap();
    assert_eq!(p.slot_responses, [(ir::RackAt::Inserts, 0, "half".into())]);
    assert!(p.slot_types.is_empty(), "a response is no type");
    rack.tick();
    let saved = rack.save();
    let json = saved.write();
    assert_eq!(kontra_host::state::Saved::read(&json), saved);
    assert_eq!(saved.parts[0].slot_responses[0].name, "half", "{json}");
    // The file goes bad: a second load fails, the slot and the save keep "half".
    let file = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join("rack-half.wav");
    std::fs::write(file, b"not a wav").unwrap();
    play(&mut audio, &[(0, note(0))]);
    rack.tick();
    // Two held notes through "half"; the unit room would give 1.0.
    let [still, _] = play(&mut audio, &[]);
    assert!((still - 0.5).abs() < 1e-3, "{still}");
    rack.tick();
    assert_eq!(rack.save(), saved);
}

#[test]
fn a_response_that_fails_to_decode_keeps_the_slot_and_is_not_saved() {
    let (mut rack, mut audio) = loading_response(b"not a wav", "rack-bad.wav");
    rack.tick();
    let [out, _] = play(&mut audio, &[]);
    assert!((out - 0.5).abs() < 1e-3, "the slot changed: {out}");
    let p = rack.parts()[0].as_ref().unwrap();
    assert!(p.slot_responses.is_empty() && p.slot_types.is_empty());
    rack.tick();
    assert!(rack.save().parts[0].slot_responses.is_empty());
}

#[test]
fn the_hosts_transport_reaches_every_parts_scripts() {
    let (mut rack, mut audio) = rack();
    let mut plan = plan_of(rack.store_mut(), 0.5);
    let script = kontra_ksp::compile(
        "on note
            if ($NI_TRANSPORT_RUNNING = 0 or $NI_SONG_POSITION < 960 * 4)
                ignore_event($EVENT_ID)
            end if
        end on",
        &[],
    )
    .unwrap();
    plan.scripts = vec![kontra_host::script::plan(&script, &[], &[])];
    let e = Box::new(Engine::new(Arc::new(plan), rack.store_mut().client(), RATE));
    rack.install(0, e, part("a"));
    audio.set_transport(false, 8.0, (4, 4));
    let [stopped, _] = play(&mut audio, &[(0, note(0))]);
    assert!(
        stopped.abs() < 1e-4,
        "played with the transport stopped: {stopped}"
    );
    // Running, at bar 3 of 4/4: the script lets the note through.
    audio.set_transport(true, 8.0, (4, 4));
    let [running, _] = play(&mut audio, &[(0, note(0))]);
    assert!(
        running > 0.1,
        "the running transport did not reach the script: {running}"
    );
}

#[test]
fn a_held_part_hears_the_song_position_where_its_notes_land() {
    let (mut rack, mut audio) = rack();
    let mut plan = plan_of(rack.store_mut(), 0.5);
    let script = kontra_ksp::compile(
        "on note
            if ($NI_SONG_POSITION < 960 * 4)
                ignore_event($EVENT_ID)
            end if
        end on",
        &[],
    )
    .unwrap();
    plan.scripts = vec![kontra_host::script::plan(&script, &[], &[])];
    let e = Box::new(Engine::new(Arc::new(plan), rack.store_mut().client(), RATE));
    rack.install(0, e, part("a"));
    // Half a second at 120 bpm: one quarter.
    rack.set_hold(0, Hold::flat(RATE / 2));
    audio.set_tempo(120.0);
    // The song runs on while the note is held: 120 bpm, two quarters a second.
    let mut after_hold = |at: f64, input: &[(u32, Event)]| {
        audio.set_transport(true, at, (4, 4));
        audio.process(BLOCK, input);
        for block in 1..=(RATE as usize / 2 / BLOCK + 2) {
            let quarters = at + (block * BLOCK) as f64 / f64::from(RATE) * 2.0;
            audio.set_transport(true, quarters, (4, 4));
            audio.process(BLOCK, &[]);
        }
        level(&audio, 0)
    };
    // Played at 3.5, it lands at 4.5 and hears 3.5: the script lets it go.
    let early = after_hold(3.5, &[(0, note(0))]);
    assert!(
        early.abs() < 1e-4,
        "the held part heard the unshifted song: {early}"
    );
    let late = after_hold(4.5, &[(0, note(0))]);
    assert!(late > 0.1, "the held note never sounded: {late}");
}

#[test]
fn a_held_part_hears_the_host_stop_its_hold_later() {
    let (mut rack, mut audio) = rack();
    let mut plan = plan_of(rack.store_mut(), 0.5);
    let script = kontra_ksp::compile(
        "on note
            if ($NI_TRANSPORT_RUNNING = 0)
                ignore_event($EVENT_ID)
            end if
        end on",
        &[],
    )
    .unwrap();
    plan.scripts = vec![kontra_host::script::plan(&script, &[], &[])];
    let e = Box::new(Engine::new(Arc::new(plan), rack.store_mut().client(), RATE));
    rack.install(0, e, part("a"));
    rack.set_hold(0, Hold::flat(RATE / 2));
    // Played while the song runs; the host stops a block later. The held
    // note lands half a second on, when the part has not heard the stop yet.
    audio.set_transport(true, 0.0, (4, 4));
    audio.process(BLOCK, &[(0, note(0))]);
    audio.set_transport(false, 0.0, (4, 4));
    // The stop lets the note go a hold later too, so it sounds a while.
    let mut loudest = 0f32;
    for _ in 0..(RATE as usize / 2 / BLOCK + 2) {
        audio.process(BLOCK, &[]);
        loudest = loudest.max(level(&audio, 0));
    }
    let level = loudest;
    assert!(
        level > 0.1,
        "the held part heard the stop before its note: {level}"
    );
}

#[test]
fn a_sound_tab_decay_edit_is_heard_from_the_next_note() {
    use kontra_host::sound::{Param, Sounds};
    let (mut rack, mut audio) = rack();
    let e = engine(rack.store_mut(), 0.5);
    let sounds = Sounds::new(RATE, e.group_sounds());
    rack.install(
        0,
        e,
        Part {
            sounds,
            ..part("a")
        },
    );
    let [held, _] = play(&mut audio, &[(0, note(0))]);
    assert!(held > 0.4, "the held note is not heard: {held}");
    rack.panic();
    play(&mut audio, &[]);
    rack.set_sound(0, None, Param::Sustain, 0.0);
    rack.set_sound(0, None, Param::Decay, 0.02);
    let p = rack.parts().first().and_then(Option::as_ref).unwrap();
    assert_eq!(
        p.sounds.envelope(0).map(|e| (e[2], e[3])),
        Some((0.02, 0.0))
    );
    let [decayed, _] = play(&mut audio, &[(0, note(0))]);
    assert!(
        decayed.abs() < 1e-3,
        "the decay edit was not heard: {decayed}"
    );
}

/// A Lua script's state comes back on reload even when restoring it waits:
/// `onLoad` here, as UVI's layer loads do, finishes in a task after a
/// `wait`. The save must hold what the task set, not what was there before.
#[test]
fn a_lua_state_restored_after_a_wait_saves_as_restored() {
    use kontra_engine::ir;
    let source = r#"
        local layer = "default"
        function onSave() return {layer = layer} end
        function onLoad(data) run(function() wait(50) layer = data.layer end) end
    "#;
    let instrument = |saved: Vec<String>| ir::Instrument {
        scripts: vec![ir::Script {
            name: "state".into(),
            slot: 0,
            dialect: ir::Dialect::Lua,
            source: source.into(),
            saved,
            data: Vec::new(),
            links: Vec::new(),
            container: None,
            player: false,
            midi_channel: None,
        }],
        ..ir::Instrument::DEFAULT
    };
    let state = |rack: &Rack| {
        let saved = rack.saved_scripts(0);
        saved[0].iter().find(|s| s.starts_with("__state=")).cloned()
    };
    let saved = vec![r#"__state={["layer"]="chosen",}"#.to_owned()];
    let (mut rack, mut audio) = rack();
    rack.load_ir(0, instrument(saved.clone()), None).unwrap();
    // A save asked for every block, over 200 ms: the wait ends inside it.
    for _ in 0..40 {
        rack.tick();
        audio.process(BLOCK, &[]);
    }
    rack.tick();
    assert_eq!(state(&rack), Some(saved[0].clone()));
}

/// A million-cell persistent array is captured a budget of cells a block,
/// never all in one; an idle script is not read again, and what a callback
/// wrote reaches the save once the next capture is read.
#[test]
fn a_big_persistent_array_is_captured_over_blocks_and_saves_what_changed() {
    use kontra_engine::ir;
    let source = "on init
            declare %big[100000]
            make_persistent(%big)
            %big[99999] := 7
        end on
        on note
            %big[99999] := %big[99999] + 1
        end on";
    let instrument = ir::Instrument {
        scripts: vec![ir::Script {
            name: "big".into(),
            slot: 0,
            dialect: ir::Dialect::Ksp,
            source: source.into(),
            saved: Vec::new(),
            data: Vec::new(),
            links: Vec::new(),
            container: None,
            player: false,
            midi_channel: None,
        }],
        ..ir::Instrument::DEFAULT
    };
    let (mut rack, mut audio) = rack();
    rack.load_ir(0, instrument, None).unwrap();
    let last = |rack: &Rack| {
        let saved = rack.saved_scripts(0).concat();
        let big = saved.into_iter().find(|s| s.starts_with("%big "));
        big.and_then(|b| b.rsplit(' ').next().map(str::to_owned))
    };
    // Blocks until a capture is back: 100,000 cells at 128 a frame of a
    // 256-frame block take four.
    let captured = |rack: &mut Rack, audio: &mut RackAudio| {
        rack.tick();
        let before = last(rack);
        (1..=20)
            .find(|_| {
                audio.process(BLOCK, &[]);
                rack.tick();
                last(rack) != before
            })
            .unwrap_or(0)
    };
    assert_eq!(captured(&mut rack, &mut audio), 4);
    assert_eq!(last(&rack).as_deref(), Some("7"));
    // Idle, the next capture reads nothing: back after one block.
    rack.tick();
    audio.process(BLOCK, &[]);
    rack.tick();
    assert_eq!(last(&rack).as_deref(), Some("7"));
    audio.process(BLOCK, &[(0, note(0))]);
    for _ in 0..8 {
        rack.tick();
        audio.process(BLOCK, &[]);
    }
    rack.tick();
    assert_eq!(last(&rack).as_deref(), Some("8"), "the note's write");
}

/// An instrument read from "a.nki" whose one script keeps `$knob` and
/// counts, in `$marker`, init (5) and each persistence-changed (+1); its
/// snapshot type is `kind`, its saved values `saved`. It does not call
/// `read_persistent_var` there: Kontakt rejects it outside on init
/// (conformance `place_read_persistent_var_pc`); the recalled value has landed.
fn snapshot_of(kind: u8, saved: &[&str]) -> kontra_engine::ir::Instrument {
    use kontra_engine::ir;
    let source = format!(
        "on init
            set_snapshot_type({kind})
            declare ui_knob $knob (0, 127, 1)
            make_persistent($knob)
            declare $marker
            make_persistent($marker)
            $marker := 5
        end on
        on persistence_changed
            $marker := $marker + 1
        end on"
    );
    ir::Instrument {
        source_path: Some("a.nki".into()),
        scripts: vec![ir::Script {
            name: "s".into(),
            slot: 0,
            dialect: ir::Dialect::Ksp,
            source,
            saved: saved.iter().map(|&s| s.to_owned()).collect(),
            data: Vec::new(),
            links: Vec::new(),
            container: None,
            player: false,
            midi_channel: None,
        }],
        ..ir::Instrument::DEFAULT
    }
}

/// Part 0's saved script values, as of a capture taken now.
fn saved_now(rack: &mut Rack, audio: &mut RackAudio) -> Vec<String> {
    // A recall lends the engine and takes it back over a round of its own.
    for _ in 0..2 {
        rack.tick();
        audio.process(BLOCK, &[]);
    }
    rack.tick();
    rack.saved_scripts(0).concat()
}

/// KSP manual, `set_snapshot_type`: type 1 recalls without `on init` (the
/// running script keeps its state), type 0 runs `on init` again; both run
/// `on persistence_changed` after the values land, and both stop the part
/// (a new generation). Neither reads or prepares the instrument again.
#[test]
fn a_snapshot_recalls_into_the_loaded_instrument_as_its_type_asks() {
    for (kind, marker, rebuilt) in [(1, "$marker 7", false), (0, "$marker 6", true)] {
        let (mut rack, mut audio) = rack();
        rack.load_ir(0, snapshot_of(kind, &[]), Some("a.nki".into()))
            .unwrap();
        audio.process(BLOCK, &[]);
        let p = rack.parts()[0].as_ref().unwrap();
        let (generation, plan) = (p.script.generation(), p.plan.clone().unwrap());
        let preset = kontra_host::instrument::Preset {
            name: "b".into(),
            base: "a.nki".into(),
            saved: vec![vec!["$knob 42".into()]],
            effects: false,
        };
        assert!(rack.recall(0, &preset, Some(std::path::Path::new("b.nksn"))));
        let saved = saved_now(&mut rack, &mut audio);
        let p = rack.parts()[0].as_ref().unwrap();
        assert!(
            saved.contains(&"$knob 42".to_owned()),
            "type {kind}: {saved:?}"
        );
        assert!(saved.contains(&marker.to_owned()), "type {kind}: {saved:?}");
        assert_eq!(p.path.as_deref(), Some(std::path::Path::new("b.nksn")));
        assert_ne!(p.script.generation(), generation, "type {kind}");
        // The plan is kept or copied, never prepared again from the file.
        let same = Arc::ptr_eq(p.plan.as_ref().unwrap(), &plan);
        assert_eq!(same, !rebuilt, "type {kind}");
        // The next snapshot recalls as well.
        assert!(rack.recall(0, &preset, None), "type {kind}: second recall");
    }
}

/// A native recall (a snapshot with effects) restarts from the base plan:
/// base instrument-persistent values the snapshot does not save must stay
/// (GGD Modern & Massive keeps its page/view state that way; losing it hid
/// the whole drum page after picking a snapshot).
#[test]
fn a_native_recall_keeps_base_instrument_persistent_values() {
    use kontra_engine::ir;
    let fixture = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../../tools/kontakt-reference/scenarios/cutoff_mod.nki"
    );
    let fixture = std::path::Path::new(fixture);
    let source = "on init
            set_snapshot_type(1)
            declare $view := 1
            make_instr_persistent($view)
            declare $knob := 1
            make_persistent($knob)
        end on
        on persistence_changed
        end on";
    let inst = ir::Instrument {
        source_path: Some("a.nki".into()),
        scripts: vec![ir::Script {
            name: "s".into(),
            slot: 0,
            dialect: ir::Dialect::Ksp,
            source: source.into(),
            saved: vec!["$view 3".into(), "$knob 1".into()],
            data: Vec::new(),
            links: Vec::new(),
            container: None,
            player: false,
            midi_channel: None,
        }],
        ..ir::Instrument::DEFAULT
    };
    let (mut rack, mut audio) = self::rack();
    rack.load_ir(0, inst, Some("a.nki".into())).unwrap();
    audio.process(BLOCK, &[]);
    let generation = rack.parts()[0].as_ref().unwrap().script.generation();
    let preset = kontra_host::instrument::Preset {
        name: "b".into(),
        base: "a.nki".into(),
        // The snapshot saves only its own persistent variable; `$view` is
        // instrument-persistent in the base.
        saved: vec![vec!["$knob 42".into()]],
        effects: true,
    };
    assert!(rack.recall(0, &preset, Some(fixture)));
    let mut landed = false;
    for _ in 0..200 {
        rack.tick();
        audio.process(BLOCK, &[]);
        if rack.parts()[0].as_ref().unwrap().script.generation() != generation {
            landed = true;
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    assert!(landed, "native recall installs");
    let saved = saved_now(&mut rack, &mut audio);
    assert!(saved.contains(&"$knob 42".to_owned()), "{saved:?}");
    assert!(
        saved.contains(&"$view 3".to_owned()),
        "base persistent value kept: {saved:?}"
    );
}

/// A snapshot that saves effects is rebuilt off the rack and installed
/// with them (here an instrument in the repo stands in for its file: its
/// effects are what a recall reads), and any later recall supersedes one
/// still being made: the part ends on the later pick.
#[test]
fn a_native_recall_installs_its_effects_and_a_later_recall_supersedes_it() {
    let fixture = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../../tools/kontakt-reference/scenarios/cutoff_mod.nki"
    );
    let fixture = std::path::Path::new(fixture);
    let preset = |knob: &str, effects| kontra_host::instrument::Preset {
        name: "b".into(),
        base: "a.nki".into(),
        saved: vec![vec![format!("$knob {knob}")]],
        effects,
    };
    let inserts = |rack: &Rack| {
        let p = rack.parts()[0].as_ref().unwrap();
        p.plan.as_ref().unwrap().inserts.iter().flatten().count()
    };
    // Waits up to a second of ticks for the part's generation to move.
    let settled = |rack: &mut Rack, audio: &mut RackAudio, from: u64| {
        for _ in 0..200 {
            rack.tick();
            audio.process(BLOCK, &[]);
            if rack.parts()[0].as_ref().unwrap().script.generation() != from {
                return true;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        false
    };
    let (mut rack, mut audio) = self::rack();
    rack.load_ir(0, snapshot_of(1, &[]), Some("a.nki".into()))
        .unwrap();
    audio.process(BLOCK, &[]);
    assert_eq!(inserts(&rack), 0);
    let generation = rack.parts()[0].as_ref().unwrap().script.generation();
    assert!(rack.recall(0, &preset("11", true), Some(fixture)));
    assert!(settled(&mut rack, &mut audio, generation), "it installs");
    assert!(inserts(&rack) > 0, "with the snapshot's effects");
    assert!(saved_now(&mut rack, &mut audio).contains(&"$knob 11".to_owned()));
    // A native recall, then a script-only one before it lands.
    let (mut rack, mut audio) = self::rack();
    rack.load_ir(0, snapshot_of(1, &[]), Some("a.nki".into()))
        .unwrap();
    audio.process(BLOCK, &[]);
    let generation = rack.parts()[0].as_ref().unwrap().script.generation();
    assert!(rack.recall(0, &preset("11", true), Some(fixture)));
    assert!(rack.recall(
        0,
        &preset("42", false),
        Some(std::path::Path::new("c.nksn"))
    ));
    // The script-only recall lands; the first never does.
    assert!(settled(&mut rack, &mut audio, generation));
    for _ in 0..50 {
        rack.tick();
        audio.process(BLOCK, &[]);
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    assert_eq!(inserts(&rack), 0, "the first never lands");
    let p = rack.parts()[0].as_ref().unwrap();
    assert_eq!(p.path.as_deref(), Some(std::path::Path::new("c.nksn")));
    assert!(saved_now(&mut rack, &mut audio).contains(&"$knob 42".to_owned()));
}

/// What a snapshot's effects report reaches the part they are installed
/// in: here a snapshot whose file cannot be read lands its values and says
/// why its effects are the base's.
#[test]
fn a_native_recall_reports_what_its_effects_could_not_carry() {
    let (mut rack, mut audio) = self::rack();
    rack.load_ir(0, snapshot_of(1, &[]), Some("a.nki".into()))
        .unwrap();
    audio.process(BLOCK, &[]);
    let generation = rack.parts()[0].as_ref().unwrap().script.generation();
    let preset = kontra_host::instrument::Preset {
        name: "b".into(),
        base: "a.nki".into(),
        saved: vec![vec!["$knob 9".into()]],
        effects: true,
    };
    assert!(rack.recall(0, &preset, Some(std::path::Path::new("/nowhere/b.nksn"))));
    for _ in 0..200 {
        rack.tick();
        audio.process(BLOCK, &[]);
        if rack.parts()[0].as_ref().unwrap().script.generation() != generation {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    let p = rack.parts()[0].as_ref().unwrap();
    assert_ne!(p.script.generation(), generation, "it installs");
    let unread = p
        .diagnostics
        .iter()
        .any(|d| d.feature == "snapshot effects unread");
    assert!(unread, "{:?}", p.diagnostics);
}

/// A preset the player changed is saved as changed; picking a preset
/// again (a recall) makes it the preset as saved.
#[test]
fn a_changed_preset_saves_as_changed_until_a_preset_is_picked() {
    let (mut rack, mut audio) = rack();
    rack.load_ir(0, snapshot_of(1, &[]), Some("a.nki".into()))
        .unwrap();
    audio.process(BLOCK, &[]);
    assert!(!rack.save().parts[0].modified, "a fresh load is the preset");
    rack.set_modified(0);
    assert!(rack.save().parts[0].modified);
    let preset = kontra_host::instrument::Preset {
        name: "b".into(),
        base: "a.nki".into(),
        saved: vec![vec!["$knob 42".into()]],
        effects: false,
    };
    assert!(rack.recall(0, &preset, Some(std::path::Path::new("b.nksn"))));
    assert!(
        !rack.save().parts[0].modified,
        "a picked preset is unchanged"
    );
}

/// A user preset renamed or deleted moves every part that plays it, by
/// one path: renamed, they keep their changed mark; deleted, they play on
/// as their base instrument, changed.
#[test]
fn a_renamed_or_deleted_user_preset_moves_every_part_playing_it() {
    use std::path::Path;
    let (mut rack, _audio) = rack();
    for part in [0, 1] {
        let instrument = snapshot_of(1, &[]);
        (rack.load_ir(part, instrument, Some("u/Mine.kontra".into()))).unwrap();
    }
    rack.set_modified(1);
    let playing = |rack: &Rack| {
        (rack.parts().iter().flatten())
            .map(|p| (p.path.clone().unwrap(), p.name.clone(), p.modified))
            .collect::<Vec<_>>()
    };
    rack.preset_moved(
        Path::new("u/Mine.kontra"),
        Some(Path::new("u/Yours.kontra")),
    );
    let yours = |modified| ("u/Yours.kontra".into(), "Yours".to_owned(), modified);
    assert_eq!(playing(&rack), [yours(false), yours(true)]);
    rack.preset_moved(Path::new("u/Yours.kontra"), None);
    // They keep the sound, named by their instrument, changed.
    let base = ("a.nki".into(), "a".to_owned(), true);
    assert_eq!(playing(&rack), [base.clone(), base]);
}

/// A folder of this test process alone, removed when dropped (also when
/// an assertion fails).
struct Scratch(std::path::PathBuf);

impl Scratch {
    fn new(name: &str) -> Self {
        let tmp = std::path::Path::new(env!("CARGO_TARGET_TMPDIR"));
        let dir = tmp.join(format!("{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        Self(dir)
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// KSP manual (`save_array_str`, `load_array_str`): after `on init` both run
/// asynchronously, then `on async_complete`; the file holds the array's
/// name and its values, and a file naming another array loads nothing.
/// Saves go to the rack's save folder, never into the library; a save that
/// cannot be written reports 0. Only regular files no larger than a
/// script resource are read.
#[test]
fn an_array_saved_by_path_loads_back_and_a_file_of_another_array_does_not() {
    use kontra_engine::ir;
    let scratch = Scratch::new("array-files");
    let dir = scratch.0.clone();
    std::fs::create_dir_all(dir.join("dir.nka")).unwrap();
    std::fs::write(dir.join("other.nka"), "%other\n7\n7\n7\n").unwrap();
    // Valid values, then (sparse) padding past the ceiling.
    std::fs::write(dir.join("huge.nka"), "%a\n4\n5\n6\n").unwrap();
    let huge = std::fs::OpenOptions::new()
        .write(true)
        .open(dir.join("huge.nka"));
    (huge.unwrap())
        .set_len(kontra_format_kontakt::RESOURCE_LIMIT + 1)
        .unwrap();
    let saves = dir.join("saves");
    let mine = saves.join(dir.strip_prefix("/").unwrap_or(&dir));
    std::fs::create_dir_all(&mine).unwrap();
    // A file where a save needs a folder: that save cannot be written.
    std::fs::write(mine.join("blocked.nka"), "").unwrap();
    let source = format!(
        "on init
            declare %a[3] := (1, 2, 3)
            declare $step
            declare $id
            declare $result
            make_persistent($result)
        end on
        on note
            $id := save_array_str(%a, \"{0}/a.nka\")
        end on
        on async_complete
            select $step
                case 0
                    $result := $NI_ASYNC_EXIT_STATUS
                    %a[0] := 9
                    %a[1] := 9
                    %a[2] := 9
                    $id := load_array_str(%a, \"{0}/a.nka\")
                case 1
                    $result := $result * 1000 + %a[0] * 100 + %a[1] * 10 + %a[2]
                    $id := load_array_str(%a, \"{0}/other.nka\")
                case 2
                    $result := $result * 10 + $NI_ASYNC_EXIT_STATUS + %a[0] - 1
                    $id := save_array_str(%a, \"{0}/blocked.nka/a.nka\")
                case 3
                    $result := $result * 10 + $NI_ASYNC_EXIT_STATUS
                    $id := load_array_str(%a, \"{0}/huge.nka\")
                case 4
                    $result := $result * 10 + $NI_ASYNC_EXIT_STATUS + %a[0] - 1
                    $id := load_array_str(%a, \"{0}/dir.nka\")
                case 5
                    $result := $result * 10 + $NI_ASYNC_EXIT_STATUS
            end select
            inc($step)
        end on",
        dir.display()
    );
    let instrument = ir::Instrument {
        scripts: vec![ir::Script {
            name: "s".into(),
            slot: 0,
            dialect: ir::Dialect::Ksp,
            source,
            saved: Vec::new(),
            data: Vec::new(),
            links: Vec::new(),
            container: None,
            player: false,
            midi_channel: None,
        }],
        ..ir::Instrument::DEFAULT
    };
    let (mut rack, mut audio) = rack();
    rack.set_saves(saves.clone());
    rack.load_ir(0, instrument, None).unwrap();
    audio.process(BLOCK, &[(0, note(0))]);
    for _ in 0..16 {
        rack.tick();
        audio.process(BLOCK, &[]);
    }
    let saved = saved_now(&mut rack, &mut audio);
    let written = std::fs::read_to_string(mine.join("a.nka"));
    assert_eq!(written.unwrap(), "%a\n1\n2\n3\n");
    assert!(
        !dir.join("a.nka").exists(),
        "a save never writes the library"
    );
    // Saved 1; loaded back 123; wrong name 0; unwritable 0; huge 0; dir 0.
    assert!(saved.contains(&"$result 11230000".to_owned()), "{saved:?}");
}

/// KSP manual (`save_midi_file`, `load_midi_file`, `on async_complete`):
/// outside `on init` both run asynchronously and report through
/// `$NI_ASYNC_EXIT_STATUS`. A save writes the MIDI object into the rack's
/// save folder (never the library); `load_midi_file` replaces the object
/// with the file's events.
#[test]
fn a_midi_object_saves_and_a_midi_file_loads_after_init() {
    use kontra_engine::midi_file::{Area, Event, Smf, write};
    let scratch = Scratch::new("midi-files");
    let dir = scratch.0.clone();
    std::fs::create_dir_all(&dir).unwrap();
    let smf = Smf {
        events: vec![Event {
            command: 0x90,
            byte1: 64,
            byte2: 100,
            length: 240,
            ..Event::default()
        }],
        division: 480,
        tracks: 1,
        area: Area::WHOLE,
    };
    std::fs::write(dir.join("in.mid"), write(&smf).unwrap()).unwrap();
    let saves = dir.join("saves");
    let mine = saves.join(dir.strip_prefix("/").unwrap_or(&dir));
    std::fs::create_dir_all(&mine).unwrap();
    let source = format!(
        "on init
            declare $step
            declare $id
            declare $result
            make_persistent($result)
            mf_set_buffer_size(4)
        end on
        on note
            $id := mf_insert_event(0, 0, $MIDI_COMMAND_NOTE_ON, 60, 100)
            $id := save_midi_file(\"{0}/out.mid\")
        end on
        on async_complete
            select $step
                case 0
                    $result := $NI_ASYNC_EXIT_STATUS
                    $id := load_midi_file(\"{0}/in.mid\")
                case 1
                    mf_get_first(-1)
                    $result := $result * 10 + $NI_ASYNC_EXIT_STATUS
                    $result := $result * 1000 + mf_get_byte_one()
            end select
            inc($step)
        end on",
        dir.display()
    );
    let (mut rack, mut audio) = rack();
    rack.set_saves(saves.clone());
    let instrument = scripted(&dir.join("i.nki"), kontra_engine::ir::Dialect::Ksp, &source);
    rack.load_ir(0, instrument, None).unwrap();
    audio.process(BLOCK, &[(0, note(0))]);
    run(&mut rack, &mut audio, 16);
    let saved = saved_now(&mut rack, &mut audio);
    let written = std::fs::read(mine.join("out.mid")).expect("the save lands in the save folder");
    let back = kontra_engine::midi_file::read(&written).expect("a MIDI file");
    assert!(
        back.events
            .iter()
            .any(|e| e.command == 0x90 && e.byte1 == 60)
    );
    assert!(
        !dir.join("out.mid").exists(),
        "a save never writes the library"
    );
    // Saved 1, loaded 1, the loaded file's note 64.
    assert!(saved.contains(&"$result 11064".to_owned()), "{saved:?}");
}

/// Some blocks and ticks, for a script's waits and the control side.
fn run(rack: &mut Rack, audio: &mut RackAudio, blocks: usize) {
    for _ in 0..blocks {
        rack.tick();
        audio.process(BLOCK, &[]);
    }
}

/// An instrument at `source` with one script.
fn scripted(
    source: &std::path::Path,
    dialect: kontra_engine::ir::Dialect,
    code: &str,
) -> kontra_engine::ir::Instrument {
    use kontra_engine::ir;
    ir::Instrument {
        source_path: Some(source.to_owned()),
        scripts: vec![ir::Script {
            name: "s".into(),
            slot: 0,
            dialect,
            source: code.to_owned(),
            saved: Vec::new(),
            data: Vec::new(),
            links: Vec::new(),
            container: None,
            player: false,
            midi_channel: None,
        }],
        ..ir::Instrument::DEFAULT
    }
}

/// `save_array(%a, 0)` and `load_array(%a, 0)` ask for a file: the editor
/// asks the player ([`Rack::pick`]) among the instrument's own saves, and
/// the answer goes on as a save or load by path under them.
#[test]
fn an_array_saved_by_dialog_loads_back_from_the_file_picked() {
    use kontra_engine::ir;
    let scratch = Scratch::new("array-dialog");
    let saves = scratch.0.join("saves");
    let source = scratch.0.join("lib/x.nki");
    let code = "on init
            declare %perf[2] := (4, 5)
            declare $step
            declare $id
            declare $result
            make_persistent($result)
        end on
        on note
            $id := save_array(%perf, 0)
        end on
        on async_complete
            if ($step = 0)
                %perf[0] := 0
                $id := load_array(%perf, 0)
            else
                $result := $NI_ASYNC_EXIT_STATUS * 100 + %perf[0] * 10 + %perf[1]
            end if
            inc($step)
        end on";
    let (mut rack, mut audio) = rack();
    rack.set_saves(saves.clone());
    rack.load_ir(0, scripted(&source, ir::Dialect::Ksp, code), None)
        .unwrap();
    audio.process(BLOCK, &[(0, note(0))]);
    run(&mut rack, &mut audio, 4);
    let pick = rack.pick().expect("the save asks for a file");
    assert!(pick.save && pick.names.is_empty(), "{pick:?}");
    rack.picked(Some("Mine"));
    run(&mut rack, &mut audio, 4);
    let pick = rack.pick().expect("the load asks for a file");
    assert_eq!((pick.save, pick.names), (false, vec!["Mine".to_owned()]));
    rack.picked(Some("Mine"));
    let saved = saved_now(&mut rack, &mut audio);
    let own = saves.join(source.strip_prefix("/").unwrap_or(&source));
    let written = std::fs::read_to_string(own.join("Mine.nka"));
    assert_eq!(written.unwrap(), "%perf\n4\n5\n");
    assert!(saved.contains(&"$result 145".to_owned()), "{saved:?}");
}

/// A UVI script's own presets: `browseForFile` asks the editor, `saveState`
/// is written under the instrument's saves, and a later load of the
/// instrument reads it back as the bank's own file.
#[test]
fn a_script_preset_saved_to_disk_loads_after_a_reload() {
    use kontra_engine::ir;
    let scratch = Scratch::new("script-presets");
    let saves = scratch.0.join("saves");
    let source = scratch.0.join("lib/x.uvip");
    let code = r#"
        local air = Knob('air', 0, 0, 100)
        function onNote(e)
            browseForFile('save', 'Save', '', '*.VHFPreset', function(t)
                air.value = 40
                saveState(t.result)
            end)
        end"#;
    let (mut rack, mut audio) = rack();
    rack.set_saves(saves.clone());
    rack.load_ir(0, scripted(&source, ir::Dialect::Lua, code), None)
        .unwrap();
    audio.process(BLOCK, &[(0, note(0))]);
    run(&mut rack, &mut audio, 4);
    let pick = rack.pick().expect("browseForFile asks for a file");
    assert!(pick.save, "{pick:?}");
    rack.picked(Some("Mine"));
    run(&mut rack, &mut audio, 40);
    let own = saves.join(source.strip_prefix("/").unwrap_or(&source));
    let written = std::fs::read_to_string(own.join("Mine.VHFPreset")).expect("written");
    assert!(written.contains(r#"["air"]=40"#), "{written}");
    // Loaded again, the script opens the preset it saved.
    let reload =
        "local air = Knob('air', 0, 0, 100)\nfunction onInit() loadState('Mine.VHFPreset') end";
    rack.load_ir(0, scripted(&source, ir::Dialect::Lua, reload), None)
        .unwrap();
    let saved = saved_now(&mut rack, &mut audio);
    assert!(saved.iter().any(|e| e == "air=40"), "{saved:?}");
}

/// An install fades out the engine it replaces instead of cutting its
/// sound dead, a second install before that fade ends keeps it fading, and
/// the faded engines are freed off audio.
#[test]
fn an_install_fades_out_the_engine_it_replaces() {
    let (mut rack, mut audio) = rack();
    let a = engine(rack.store_mut(), 0.25);
    rack.install(0, a, part("a"));
    let [before, _] = play(&mut audio, &[(0, note(0))]);
    let silent = engine(rack.store_mut(), 0.0);
    rack.install(0, silent, part("b"));
    let again = engine(rack.store_mut(), 0.0);
    rack.install(0, again, part("c"));
    audio.process(BLOCK, &[]);
    let fading = level(&audio, 0);
    assert!(fading > 0.0 && fading < before, "{before} → {fading}");
    let [after, _] = play(&mut audio, &[]);
    assert!(after.abs() < 1e-6, "{after}");
    rack.tick();
}

/// A rack with no save folder (a test, a tool) writes nothing: a script's
/// save reports 0 and no file appears anywhere.
#[test]
fn a_rack_without_a_save_folder_writes_nothing() {
    use kontra_engine::ir;
    let scratch = Scratch::new("no-saves");
    let at = scratch.0.join("a.nka");
    let source = format!(
        "on init
            declare %a[1] := (4)
            declare $id
            declare $status := 9
            make_persistent($status)
        end on
        on note
            $id := save_array_str(%a, \"{}\")
        end on
        on async_complete
            $status := $NI_ASYNC_EXIT_STATUS
        end on",
        at.display()
    );
    let instrument = ir::Instrument {
        scripts: vec![ir::Script {
            name: "s".into(),
            slot: 0,
            dialect: ir::Dialect::Ksp,
            source,
            saved: Vec::new(),
            data: Vec::new(),
            links: Vec::new(),
            container: None,
            player: false,
            midi_channel: None,
        }],
        ..ir::Instrument::DEFAULT
    };
    let (mut rack, mut audio) = rack();
    rack.load_ir(0, instrument, None).unwrap();
    audio.process(BLOCK, &[(0, note(0))]);
    for _ in 0..4 {
        rack.tick();
        audio.process(BLOCK, &[]);
    }
    let saved = saved_now(&mut rack, &mut audio);
    assert!(saved.contains(&"$status 0".to_owned()), "{saved:?}");
    assert!(!at.exists(), "nothing written next to the path");
}
/// KSP manual (`load_array`): an array loaded in `on init` is implicitly
/// persistent, so it saves; a text array saves each value on a line ended
/// by a newline, as Kontakt writes it.
#[test]
fn an_array_loaded_in_init_saves_one_ended_line_per_value() {
    use kontra_engine::ir;
    let dir = std::path::Path::new(env!("CARGO_TARGET_TMPDIR"));
    std::fs::write(dir.join("init_names.nka"), "!names\nfirst\nsecond\n").unwrap();
    let source = format!(
        "on init
            declare !names[2]
            declare $n
            $n := load_array_str(!names, \"{}/init_names.nka\")
        end on",
        dir.display()
    );
    let instrument = ir::Instrument {
        scripts: vec![ir::Script {
            name: "s".into(),
            slot: 0,
            dialect: ir::Dialect::Ksp,
            source,
            saved: Vec::new(),
            data: Vec::new(),
            links: Vec::new(),
            container: None,
            player: false,
            midi_channel: None,
        }],
        ..ir::Instrument::DEFAULT
    };
    let (mut rack, mut audio) = rack();
    rack.load_ir(0, instrument, None).unwrap();
    audio.process(BLOCK, &[]);
    let saved = saved_now(&mut rack, &mut audio);
    assert!(
        saved.contains(&"!names first\nsecond\n".to_owned()),
        "{saved:?}"
    );
}

/// A callback's `set_zone_par` calls reach the control side as one batch,
/// are applied together to the part's plan off the audio thread, and swap
/// in: the held note's zone left its group and fades, the next note-on plays
/// the zone through its new group (gain 2) at its new key.
#[test]
fn a_callbacks_zone_edits_apply_together_off_audio_and_swap_in() {
    let (mut rack, mut audio) = rack();
    let store = rack.store_mut();
    let mut zones = plan_of(store, 0.5).zones;
    let mut other = zones[0].clone();
    (other.id, other.group, other.keys) = (1, 1, 100..=100);
    zones[0].keys = 60..=60;
    zones.push(other);
    let mut plan = Plan::new(zones, 16);
    for g in &mut plan.groups {
        g.mods.clear();
    }
    plan.groups[1].level.gain = 2.0;
    let script = kontra_ksp::compile(
        "on note
            if ($EVENT_NOTE = 60)
                set_zone_par(0, $ZONE_PAR_GROUP, 1)
                set_zone_par(0, $ZONE_PAR_LOW_KEY, 72)
                set_zone_par(0, $ZONE_PAR_HIGH_KEY, 72)
            end if
        end on",
        &[],
    )
    .unwrap();
    plan.scripts = vec![kontra_host::script::plan(&script, &[], &[])];
    let plan = Arc::new(plan);
    let engine = Box::new(Engine::new(Arc::clone(&plan), store.client(), RATE));
    rack.install(
        0,
        engine,
        Part {
            plan: Some(plan),
            ..part("z")
        },
    );
    let [held, _] = play(&mut audio, &[(0, note(0))]);
    assert!((held - 0.5).abs() < 1e-3, "{held}");
    rack.tick();
    let p = rack.parts()[0].as_ref().unwrap();
    let zone = &p.plan.as_ref().unwrap().zones[0];
    assert_eq!((zone.group, zone.keys.clone()), (1, 72..=72));
    let [gone, _] = play(&mut audio, &[]);
    assert!(gone.abs() < 1e-4, "{gone}");
    let at = |key| match note(0) {
        Event::NoteOn {
            note,
            velocity,
            tune,
        } => Event::NoteOn {
            note: HostNote { key, ..note },
            velocity,
            tune,
        },
        e => e,
    };
    let [moved, _] = play(&mut audio, &[(0, at(72))]);
    assert!((moved - 1.0).abs() < 1e-3, "{moved}");
}

#[test]
fn a_note_played_before_its_heads_load_sounds_from_the_stream_and_survives_their_arrival() {
    let (mut rack, mut audio) = rack();
    rack.store_mut().defer_heads(true);
    let a = engine(rack.store_mut(), 0.5);
    let heads = rack
        .store_mut()
        .take_heads()
        .expect("the heads are deferred");
    rack.install(0, a, part("a"));
    // The note starts with no head in: it is silent until its pages stream in,
    // never dropped.
    audio.process(BLOCK, &[(0, note(0))]);
    let mut sounded = false;
    for _ in 0..400 {
        std::thread::sleep(std::time::Duration::from_millis(5));
        audio.process(BLOCK, &[]);
        if level(&audio, 0) > 0.1 {
            sounded = true;
            break;
        }
    }
    assert!(sounded, "the note never sounded before its heads arrived");
    heads.load(2);
    // The same voice goes on at the same level once the heads are in.
    let [on, _] = play(&mut audio, &[]);
    assert!(
        (on - 0.5).abs() < 0.05,
        "the note changed when its heads arrived: {on}"
    );
}

/// A part whose one zone plays a ramp sample (frame `n` is `0.1 + n / 100_000`).
fn ramp_engine(store: &mut Store) -> Box<Engine> {
    let fmt = SampleFmt {
        encoding: Encoding::F32,
        channels: 1,
    };
    let frames = 96_000u64;
    let bytes = (0..frames)
        .flat_map(|n| (0.1 + n as f32 / 100_000.0).to_le_bytes())
        .collect();
    let key = BlobKey {
        file: "ramp".into(),
        offset: 0,
        fmt,
    };
    let sample = (store.load(
        &key,
        Arc::new(MemSource::new(fmt, bytes)),
        frames,
        std::slice::from_ref(&(0..frames)),
    ))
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

/// The left output of a ramp part played from a note-on, block by block.
fn ramp_output(defer: bool) -> Vec<f32> {
    let (mut rack, mut audio) = rack();
    rack.store_mut().defer_heads(defer);
    let a = ramp_engine(rack.store_mut());
    // Left unread: the page the note needs has to come from the stream.
    let _heads = rack.store_mut().take_heads();
    rack.install(0, a, part("a"));
    audio.process(BLOCK, &[(0, note(0))]);
    let mut out: Vec<f32> = audio.output(0, BLOCK).iter().map(|s| s[0]).collect();
    for _ in 0..40 {
        std::thread::sleep(std::time::Duration::from_millis(2));
        audio.process(BLOCK, &[]);
        out.extend(audio.output(0, BLOCK).iter().map(|s| s[0]));
    }
    out
}

#[test]
fn a_note_before_its_heads_load_stays_in_phase_without_stalling() {
    let loaded = ramp_output(false);
    let waited = ramp_output(true);
    let first = |v: &[f32]| v.iter().position(|x| x.abs() > 1e-4).unwrap();
    let (a, b) = (first(&loaded), first(&waited));
    assert_eq!(a, 0, "preloaded note sounds at frame 0");
    assert!(b > 0, "deferred head starts silent until the page arrives");
    // A voice never stalls for storage (02-ENGINE.md §5): once the page arrives
    // at frame `b`, it applies a ~3 ms (144-frame @ 48 kHz) half-cosine micro-declick
    // fade-in (N3) and joins phase-aligned with any preloaded layer rather than
    // skewing back to frame 0 or snapping 0 -> full-scale in 1 sample.
    let settled = b + 160;
    for (x, y) in loaded[settled..settled + 300]
        .iter()
        .zip(&waited[settled..settled + 300])
    {
        assert!(
            (x - y).abs() < 1e-3,
            "deferred voice must join in phase after micro-declick at frame {settled}: {x} vs {y}"
        );
    }
}

#[test]
fn replacing_a_part_frees_the_old_instruments_samples() {
    let (mut rack, mut audio) = rack();
    let fmt = SampleFmt {
        encoding: Encoding::F32,
        channels: 1,
    };
    let key = BlobKey {
        file: "old".into(),
        offset: 0,
        fmt,
    };
    let sample = rack
        .store_mut()
        .load(
            &key,
            Arc::new(MemSource::new(fmt, vec![0; 4 * 1000])),
            1000,
            std::slice::from_ref(&(0..1000)),
        )
        .unwrap();
    let weak = Arc::downgrade(&sample);
    let region = Region {
        mix: None,
        table: None,
        sample,
        start: 0,
        end: 1000,
        loops: Default::default(),
        reverse: false,
    };
    let mut zone = Zone::new(region, 60, RATE);
    zone.keys = 0..=127;
    let plan = Arc::new(Plan::new(vec![zone], 4));
    let old = Box::new(Engine::new(
        Arc::clone(&plan),
        rack.store_mut().client(),
        RATE,
    ));
    let mut info = part("old");
    info.plan = Some(plan);
    rack.install(0, old, info);
    audio.process(BLOCK, &[(0, note(0))]);
    assert!(weak.upgrade().is_some());
    // The next instrument takes the part; the old one retires and is dropped.
    let next = engine(rack.store_mut(), 0.5);
    rack.install(0, next, part("new"));
    // It fades out first, then retires to the control side, which drops it.
    for _ in 0..400 {
        audio.process(BLOCK, &[]);
        rack.tick();
    }
    assert!(
        weak.upgrade().is_none(),
        "the replaced instrument's sample is still held"
    );
}

#[test]
fn a_damaged_empty_or_foreign_state_loads_an_empty_rack_and_says_why() {
    use kontra_host::state::{Saved, VERSION};
    let good = Saved::new(vec![]).write();
    // A blank state is a new instance: empty, no complaint.
    assert_eq!(Saved::parse(""), Ok(Saved::new(vec![])));
    assert_eq!(Saved::parse("  \n"), Ok(Saved::new(vec![])));
    // Truncated, garbage and mistyped JSON, and other versions: a message.
    for bad in [
        &good[..good.len() / 2],
        "\u{0}\u{1}not json",
        "[1,2,3]",
        "{\"version\":1}",
        &format!("{{\"version\":{},\"parts\":[]}}", VERSION + 1),
        "{\"version\":0,\"parts\":[]}",
    ] {
        let Err(message) = Saved::parse(bad) else {
            panic!("{bad:?} should not parse");
        };
        assert!(message.contains("rack starts empty"), "{message}");
        // `read` never fails: it is the empty rack.
        assert_eq!(Saved::read(bad), Saved::new(vec![]));
    }
}

#[test]
fn a_state_with_hostile_values_is_made_safe() {
    use kontra_host::state::Saved;
    let part = |n: usize, gain: &str, channel: u32| {
        format!(
            "{{\"part\":{n},\"path\":\"/x.nki\",\"channel\":{channel},\"output\":255,\"gain\":{gain},\"pan\":9.0,\"solo\":false,\"mute\":false}}"
        )
    };
    // Past the rack, repeated, an enormous gain and an unknown channel.
    let json = format!(
        "{{\"version\":1,\"parts\":[{},{},{},{}]}}",
        part(0, "1e30", 99),
        part(0, "0.5", 1),
        part(4096, "1.0", 1),
        part(3, "-2.0", 2)
    );
    let saved = Saved::parse(&json).unwrap();
    let parts: Vec<_> = saved
        .parts
        .iter()
        .map(|p| (p.part, p.gain, p.channel, p.output))
        .collect();
    assert_eq!(parts, vec![(0, 16.0, 0, 15), (3, 0.0, 2, 15)]);
    assert!(saved.parts.iter().all(|p| p.pan == 1.0));
}

/// A mono 16-bit WAV of a loud, one-sided tone, for an instrument to play.
fn tone_wav() -> Vec<u8> {
    let data: Vec<u8> = (0..4800)
        .flat_map(|i| (10_000 + (i % 48) as i16 * 100).to_le_bytes())
        .collect();
    let mut wav = Vec::new();
    wav.extend(b"RIFF");
    wav.extend((36 + data.len() as u32).to_le_bytes());
    wav.extend(b"WAVEfmt ");
    wav.extend(16u32.to_le_bytes());
    wav.extend([1, 0, 1, 0]);
    wav.extend(48_000u32.to_le_bytes());
    wav.extend(96_000u32.to_le_bytes());
    wav.extend([2, 0, 16, 0]);
    wav.extend(b"data");
    wav.extend((data.len() as u32).to_le_bytes());
    wav.extend(data);
    wav
}

/// The loudest block mean while a note plays.
fn loudest(audio: &mut RackAudio) -> f32 {
    audio.process(BLOCK, &[(0, note(0))]);
    let mut top = level(audio, 0).abs();
    for _ in 0..8 {
        audio.process(BLOCK, &[]);
        top = top.max(level(audio, 0).abs());
    }
    top
}

#[test]
fn browser_keeps_protected_uvi_banks_without_listable_programs() {
    use kontra_host::browser::Browser;
    use kontra_library::{Format, ProtectionSystem};
    use std::time::{Duration, Instant};

    let root = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join("protected-uvi-browser");
    let _ = std::fs::remove_dir_all(&root);
    let banks = root.join("banks");
    std::fs::create_dir_all(banks.join("Nested")).unwrap();

    // Clear UFS directory metadata with one unlinked protected member.
    let mut bank = vec![0; 320];
    bank[..4].copy_from_slice(b"UFS2");
    bank[4..8].copy_from_slice(&3u32.to_le_bytes());
    let mut record = vec![0; 289];
    record[..4].copy_from_slice(&0x6758_50e4u32.to_le_bytes());
    record[4..14].copy_from_slice(b"Sample.bin");
    record[260..268].copy_from_slice(&16u64.to_le_bytes());
    record[268..276].copy_from_slice(&320u64.to_le_bytes());
    record[276] = 9;
    bank.extend_from_slice(&(record.len() as u64).to_le_bytes());
    bank.extend_from_slice(&record);
    let size = bank.len() as u64;
    bank[32..40].copy_from_slice(&size.to_le_bytes());
    let locked = banks.join("Locked.ufs");
    std::fs::write(&locked, &bank).unwrap();
    std::fs::write(banks.join("Nested/Locked.ufs"), &bank).unwrap();
    bank[320 + 8 + 276] = 0;
    std::fs::write(banks.join("Empty.ufs"), &bank).unwrap();
    assert!(kontra_format_uvi::programs(&locked).unwrap().is_empty());

    let cache_dir = root.join("cache");
    // Seed the old index exactly as the previous browser would have done.
    let mut cache = kontra_library::Cache::default();
    kontra_library::scan(
        &[kontra_library::Root {
            path: banks.clone(),
            single: false,
            auto: false,
        }],
        &kontra_library::Progress::default(),
        &mut cache,
        &|path| kontra_format_uvi::programs(path).map_err(|e| e.to_string()),
    )
    .unwrap();
    let index = cache_dir.join("kontra-v3/library-index.json");
    cache.save(&index).unwrap();
    let mut old: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&index).unwrap()).unwrap();
    old["version"] = 2.into();
    std::fs::write(&index, serde_json::to_vec(&old).unwrap()).unwrap();

    let mut browser = Browser::open(None, Some(&cache_dir));
    browser.add_root(banks);
    let start = Instant::now();
    while browser.scanning() && start.elapsed() < Duration::from_secs(5) {
        browser.poll();
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(!browser.scanning(), "UVI scan did not finish");
    let libraries = &browser.catalog.libraries;
    assert_eq!(libraries.len(), 2, "{libraries:?}");
    for name in ["Locked", "Nested"] {
        let library = libraries.iter().find(|l| l.name == name).unwrap();
        assert_eq!(library.format, Format::Uvi);
        assert!(library.presets.is_empty());
        assert_eq!(
            library.protection.system(),
            Some(&ProtectionSystem::PaceIlok)
        );
    }
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn a_moved_library_is_said_once_offered_found_and_plays_once_taken() {
    let dir = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join("moved-library");
    let _ = std::fs::remove_dir_all(&dir);
    let found = dir.join("found/deep/Lib");
    std::fs::create_dir_all(&found).unwrap();
    std::fs::create_dir_all(dir.join("inst")).unwrap();
    std::fs::write(found.join("a.wav"), tone_wav()).unwrap();
    let sfz = dir.join("inst/x.sfz");
    std::fs::write(&sfz, "<region> sample=Lib/a.wav key=60\n").unwrap();

    let (mut rack, mut audio) = rack();
    let mut browser = kontra_host::browser::Browser::open(Some(&dir.join("config")), None);
    browser.add_root(dir.join("found"));
    rack.know(&browser);
    rack.load(0, &sfz).unwrap();
    // Missing: said once in plain text, and the part plays on without it.
    let said = rack.take_notices();
    assert!(said[0].contains("1 sample not found in "), "{said:?}");
    let offer = said[1].clone();
    assert!(
        offer.contains("found at ") && offer.ends_with(", use it?"),
        "{offer}"
    );
    assert!(rack.take_notices().is_empty());
    assert!(loudest(&mut audio) < 1e-6);
    // Taken: remembered in the settings, and the samples play.
    let o = rack.take_offer(&offer).unwrap();
    browser.relink(o.from, o.to);
    rack.know(&browser);
    rack.load(o.part, &o.path).unwrap();
    assert!(rack.take_notices().is_empty());
    assert_eq!(browser.prefs.moved.len(), 1);
    let d = &rack.parts()[0].as_ref().unwrap().diagnostics;
    assert!(d.is_empty(), "{d:?}");
    assert!(loudest(&mut audio) > 1e-4, "{}", level(&audio, 1));
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn a_relinked_library_folder_is_remembered_by_the_next_session() {
    let dir = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join("relink-prefs");
    let _fresh = std::fs::remove_dir_all(&dir);
    let (config, cache) = (dir.join("config"), dir.join("cache"));
    let (from, to) = (
        std::path::PathBuf::from("/old/Lib"),
        std::path::PathBuf::from("/new/Lib"),
    );
    {
        let mut browser = kontra_host::browser::Browser::open(Some(&config), Some(&cache));
        browser.relink(from.clone(), to.clone());
    }
    let browser = kontra_host::browser::Browser::open(Some(&config), Some(&cache));
    assert_eq!(browser.prefs.moved, [(from, to)]);
    let _clean = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_purged_group_loads_when_a_script_unpurges_it_and_plays_after() {
    // By a control later, and while the instrument loads (Morphology's
    // snapshots pick their sample group in `on persistence_changed`).
    unpurged_plays(Unpurged::ByControl);
    unpurged_plays(Unpurged::AtLoad);
}

/// When the script un-purges the purged group.
#[derive(PartialEq)]
enum Unpurged {
    ByControl,
    AtLoad,
}

fn unpurged_plays(when: Unpurged) {
    use kontra_engine::ir;
    let dir = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join("unpurge");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("a.wav"), tone_wav()).unwrap();
    std::fs::write(dir.join("b.wav"), tone_wav()).unwrap();
    let sfz = dir.join("x.sfz");
    std::fs::write(
        &sfz,
        "<region> sample=a.wav key=60\n<region> sample=b.wav key=62\n",
    )
    .unwrap();
    let mut instrument = kontra_host::instrument::read(&sfz).unwrap();
    // The second group is saved purged, and a button un-purges it.
    let zone = instrument.groups[0].zones.pop().unwrap();
    let mut second = instrument.groups[0].clone();
    second.zones = vec![zone];
    second.purged = true;
    instrument.groups.push(second);
    instrument.scripts = vec![ir::Script {
        name: "s".into(),
        slot: 0,
        dialect: ir::Dialect::Ksp,
        source: if when == Unpurged::ByControl {
            "on init
                declare ui_button $go
            end on
            on ui_control ($go)
                purge_group(1, 1)
            end on"
        } else {
            "on init
            end on
            on persistence_changed
                purge_group(1, 1)
            end on"
        }
        .into(),
        saved: Vec::new(),
        data: Vec::new(),
        links: Vec::new(),
        container: None,
        player: false,
        midi_channel: None,
    }];
    let (mut rack, mut audio) = rack();
    rack.load_ir(0, instrument, Some(sfz)).unwrap();
    let loudest = |audio: &mut RackAudio, key: u8| {
        // The sample's 0.1 s tail of the last note, gone.
        for _ in 0..400 {
            audio.process(BLOCK, &[]);
        }
        let on = Event::NoteOn {
            note: HostNote {
                port: 0,
                channel: 0,
                key,
                id: -1,
                clap: true,
            },
            velocity: 1.0,
            tune: 0.0,
        };
        audio.process(BLOCK, &[(0, on)]);
        let mut top = level(audio, 0).abs();
        for _ in 0..8 {
            audio.process(BLOCK, &[]);
            top = top.max(level(audio, 0).abs());
        }
        top
    };
    assert!(loudest(&mut audio, 60) > 1e-4, "the resident group plays");
    if when == Unpurged::ByControl {
        assert!(loudest(&mut audio, 62) < 1e-6, "a purged group is silent");
        rack.control(0, 0, None, 1.0, Default::default());
    }
    // The group loads off the audio thread; the control side builds, the
    // audio side swaps in, a thread reads heads.
    let mut said = Vec::new();
    for _ in 0..200 {
        rack.tick();
        said.extend(rack.take_notices());
        audio.process(BLOCK, &[]);
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    assert!(
        !said.iter().any(|s| s.contains("loading purged group")),
        "operational unpurge messages must not spam rack notices: {said:?}"
    );
    assert!(loudest(&mut audio, 62) > 1e-4, "the unpurged group plays");
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn batched_unpurges_load_multiple_groups_without_notice_spam() {
    use kontra_engine::ir;
    let dir = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join("unpurge-batched");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    for name in ["a.wav", "b.wav", "c.wav"] {
        std::fs::write(dir.join(name), tone_wav()).unwrap();
    }
    let sfz = dir.join("batch.sfz");
    std::fs::write(
        &sfz,
        "<region> sample=a.wav key=60\n<region> sample=b.wav key=62\n<region> sample=c.wav key=64\n",
    )
    .unwrap();
    let mut instrument = kontra_host::instrument::read(&sfz).unwrap();
    let z2 = instrument.groups[0].zones.pop().unwrap();
    let z1 = instrument.groups[0].zones.pop().unwrap();
    for z in [z1, z2] {
        let mut g = instrument.groups[0].clone();
        g.zones = vec![z];
        g.purged = true;
        instrument.groups.push(g);
    }
    instrument.scripts = vec![ir::Script {
        name: "s".into(),
        slot: 0,
        dialect: ir::Dialect::Ksp,
        source: "on init
            declare ui_button $go
        end on
        on ui_control ($go)
            purge_group(1, 1)
            purge_group(2, 1)
        end on"
            .into(),
        saved: Vec::new(),
        data: Vec::new(),
        links: Vec::new(),
        container: None,
        player: false,
        midi_channel: None,
    }];
    let (mut rack, mut audio) = rack();
    rack.load_ir(0, instrument, Some(sfz)).unwrap();
    rack.control(0, 0, None, 1.0, Default::default());
    let mut notices = Vec::new();
    for _ in 0..200 {
        rack.tick();
        notices.extend(rack.take_notices());
        audio.process(BLOCK, &[]);
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    assert!(
        notices.is_empty(),
        "clean batched unpurge should produce zero notices: {notices:?}"
    );
    for key in [62u8, 64u8] {
        for _ in 0..200 {
            audio.process(BLOCK, &[]);
        }
        let on = Event::NoteOn {
            note: HostNote {
                port: 0,
                channel: 0,
                key,
                id: -1,
                clap: true,
            },
            velocity: 1.0,
            tune: 0.0,
        };
        audio.process(BLOCK, &[(0, on)]);
        let mut top = level(&audio, 0).abs();
        for _ in 0..8 {
            audio.process(BLOCK, &[]);
            top = top.max(level(&audio, 0).abs());
        }
        assert!(top > 1e-4, "unpurged key {key} should sound, peak {top}");
    }
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn resize_max_block_preserves_loaded_parts_and_renders_larger_blocks() {
    let (mut rack, mut audio) = rack();
    assert_eq!(audio.max_block(), BLOCK);
    let a = engine(rack.store_mut(), 0.5);
    rack.install(0, a, part("a"));
    let [before, _] = play(&mut audio, &[(0, note(0))]);
    assert!(before > 0.1, "part sounds before resize: {before}");

    // Grow max_block on the main thread without destroying loaded parts.
    let bigger = BLOCK * 4;
    audio.resize_max_block(bigger);
    assert_eq!(audio.max_block(), bigger);
    audio.process(bigger, &[]);
    let out = audio.output(0, bigger);
    assert_eq!(out.len(), bigger);
    let mean = out.iter().map(|s| s[0]).sum::<f32>() / out.len() as f32;
    assert!(
        mean > 0.1,
        "loaded part keeps sounding across larger block after resize: {mean}"
    );
}

#[test]
fn recall_keep_fades_out_active_audio_without_step_click() {
    use kontra_engine::ir;
    let dir = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join("recall-fade");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    // Constant DC WAV so any abrupt cut shows up as a huge sample-to-sample step.
    let frames = RATE;
    let mut wav = b"RIFF\0\0\0\0WAVEfmt ".to_vec();
    for field in [16u32, 1 | (1 << 16), RATE, RATE * 2, 2 | (16 << 16)] {
        wav.extend(field.to_le_bytes());
    }
    wav.extend(b"data");
    wav.extend((frames * 2).to_le_bytes());
    for _ in 0..frames {
        wav.extend(16_384i16.to_le_bytes());
    }
    let riff = (wav.len() - 8) as u32;
    wav.splice(4..8, riff.to_le_bytes());
    std::fs::write(dir.join("dc.wav"), wav).unwrap();
    let sfz = dir.join("dc.sfz");
    std::fs::write(
        &sfz,
        "<region> sample=dc.wav key=60 ampeg_attack=0.0 ampeg_release=0.5\n",
    )
    .unwrap();
    let mut inst = kontra_host::instrument::read(&sfz).unwrap();
    inst.source_path = Some(std::path::PathBuf::from("dc.nki"));
    inst.scripts = vec![ir::Script {
        name: "s".into(),
        slot: 0,
        dialect: ir::Dialect::Ksp,
        source: "on init
            set_snapshot_type(1)
            declare $knob := 1
            make_persistent($knob)
        end on"
            .into(),
        saved: Vec::new(),
        data: Vec::new(),
        links: Vec::new(),
        container: None,
        player: false,
        midi_channel: None,
    }];

    let (mut rack, mut audio) = rack();
    rack.load_ir(0, inst, Some("dc.nki".into())).unwrap();
    // Trigger note and wait until DC output is steady.
    audio.process(BLOCK, &[(0, note(0))]);
    for _ in 0..8 {
        audio.process(BLOCK, &[]);
    }
    let mut prev = audio.output(0, BLOCK).last().unwrap()[0];
    assert!(prev > 0.2, "note must be actively sounding: {prev}");

    let generation = rack.parts()[0].as_ref().unwrap().script.generation();
    let preset = kontra_host::instrument::Preset {
        name: "b".into(),
        base: "dc.nki".into(),
        saved: vec![vec!["$knob 99".into()]],
        effects: false,
    };
    assert!(rack.recall(0, &preset, Some(std::path::Path::new("b.nksn"))));

    // Render through the fade-out and measure the largest sample-to-sample jump.
    let mut max_step = 0.0f32;
    let mut recalled_done = false;
    for _ in 0..16 {
        audio.process(BLOCK, &[]);
        for sample in audio.output(0, BLOCK) {
            max_step = max_step.max((sample[0] - prev).abs());
            prev = sample[0];
        }
        rack.tick();
        if rack.parts()[0].as_ref().unwrap().script.generation() != generation {
            recalled_done = true;
            break;
        }
    }
    assert!(recalled_done, "recall must complete after fade-out");
    assert!(
        max_step < 0.05,
        "recall fade-out must not click (max sample delta {max_step})"
    );
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn an_install_during_a_recall_fade_carries_on_from_the_faded_level() {
    use kontra_engine::ir;
    let dir = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join("recall-fade-install");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    // Constant DC WAV so any abrupt cut shows up as a huge sample-to-sample step.
    let frames = RATE;
    let mut wav = b"RIFF\0\0\0\0WAVEfmt ".to_vec();
    for field in [16u32, 1 | (1 << 16), RATE, RATE * 2, 2 | (16 << 16)] {
        wav.extend(field.to_le_bytes());
    }
    wav.extend(b"data");
    wav.extend((frames * 2).to_le_bytes());
    for _ in 0..frames {
        wav.extend(16_384i16.to_le_bytes());
    }
    let riff = (wav.len() - 8) as u32;
    wav.splice(4..8, riff.to_le_bytes());
    std::fs::write(dir.join("dc.wav"), wav).unwrap();
    let sfz = dir.join("dc.sfz");
    std::fs::write(
        &sfz,
        "<region> sample=dc.wav key=60 ampeg_attack=0.0 ampeg_release=0.5\n",
    )
    .unwrap();
    let mut inst = kontra_host::instrument::read(&sfz).unwrap();
    inst.source_path = Some(std::path::PathBuf::from("dc.nki"));
    inst.scripts = vec![ir::Script {
        name: "s".into(),
        slot: 0,
        dialect: ir::Dialect::Ksp,
        source: "on init
            set_snapshot_type(1)
            declare $knob := 1
            make_persistent($knob)
        end on"
            .into(),
        saved: Vec::new(),
        data: Vec::new(),
        links: Vec::new(),
        container: None,
        player: false,
        midi_channel: None,
    }];

    let (mut rack, mut audio) = rack();
    rack.load_ir(0, inst, Some("dc.nki".into())).unwrap();
    // Trigger note and wait until DC output is steady.
    audio.process(BLOCK, &[(0, note(0))]);
    for _ in 0..8 {
        audio.process(BLOCK, &[]);
    }
    let mut prev = audio.output(0, BLOCK).last().unwrap()[0];
    assert!(prev > 0.2, "note must be actively sounding: {prev}");

    let preset = kontra_host::instrument::Preset {
        name: "b".into(),
        base: "dc.nki".into(),
        saved: vec![vec!["$knob 99".into()]],
        effects: false,
    };
    assert!(rack.recall(0, &preset, Some(std::path::Path::new("b.nksn"))));

    // Part way down the recall's fade, a new instrument replaces the part.
    for _ in 0..3 {
        audio.process(BLOCK, &[]);
        for sample in audio.output(0, BLOCK) {
            prev = sample[0];
        }
    }
    let silent = engine(rack.store_mut(), 0.0);
    rack.install(0, silent, part("next"));
    let mut max_step = 0.0f32;
    for _ in 0..16 {
        audio.process(BLOCK, &[]);
        for sample in audio.output(0, BLOCK) {
            max_step = max_step.max((sample[0] - prev).abs());
            prev = sample[0];
        }
    }
    assert!(
        max_step < 0.05,
        "the replaced engine fades from the recall's level (max sample delta {max_step})"
    );
    std::fs::remove_dir_all(&dir).unwrap();
}

/// A real multi (`KONTRA_MULTI`) fills a part per slot, and a project
/// saved with it reopens the same parts by path, with no library scan.
#[test]
#[ignore = "reads a Kontakt multi on this machine"]
fn a_multi_fills_a_part_per_slot_and_reopens_from_a_project() {
    let Some(multi) = std::env::var_os("KONTRA_MULTI") else {
        return;
    };
    let multi = std::path::PathBuf::from(multi);
    let (mut first, _audio) = rack();
    first.load(0, &multi).unwrap();
    let paths = |r: &Rack| -> Vec<(Option<std::path::PathBuf>, String)> {
        (r.parts().iter().flatten())
            .map(|p| (p.path.clone(), p.name.clone()))
            .collect()
    };
    let loaded = paths(&first);
    assert!(loaded.len() > 1, "{loaded:?}");
    assert_eq!(loaded[1].0, Some(multi.join("1")));
    let saved = kontra_host::state::Saved::parse(&first.save().write()).unwrap();
    let (mut second, _audio) = rack();
    assert_eq!(second.restore(&saved), Vec::new());
    assert_eq!(paths(&second), loaded);
}

/// A multi script Kontakt 8 saved (native oracle, `probes/multi_script.lua`)
/// moves channel 1 to channel 2 in `on midi_in`: a part on channel 2 then
/// plays what arrives on channel 1, and a project keeps the multi.
#[test]
fn a_multi_script_hears_the_rack_first_and_reroutes_its_channels() {
    let multi = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../format/kontakt/tests/data/multi-script.nkm");
    let (mut rack, mut audio) = rack();
    let b = engine(rack.store_mut(), 0.5);
    rack.install(1, b, part("b"));
    rack.set_mix(
        1,
        Mix {
            channel: 2,
            output: 1,
            ..Mix::DEFAULT
        },
    );
    let [_, alone] = play(&mut audio, &[(0, note(0))]);
    assert!(
        alone.abs() < 1e-4,
        "channel 2 heard channel 1 with no multi script: {alone}"
    );
    rack.set_multi(Some(&multi));
    assert!(rack.take_notices().is_empty());
    let [_, routed] = play(&mut audio, &[(0, note(0))]);
    assert!(
        routed > 0.1,
        "the multi script did not move channel 1 to 2: {routed}"
    );
    assert_eq!(rack.save().multi.as_deref(), Some(multi.as_path()));
}

/// Polls `b` until its scan is in (as the browser tests above do).
fn settle(b: &mut kontra_host::browser::Browser) {
    for _ in 0..20_000 {
        b.poll();
        if !b.scanning() {
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
    panic!("the scan never finished");
}

/// A library folder at `at` with one instrument, `x.sfz`, playing `a.wav`.
fn sfz_library(at: &std::path::Path, extra: &str) {
    std::fs::create_dir_all(at).unwrap();
    std::fs::write(at.join("a.wav"), tone_wav()).unwrap();
    let sfz = format!("<region> sample=a.wav key=60\n{extra}");
    std::fs::write(at.join("x.sfz"), sfz).unwrap();
}

#[test]
fn a_group_volume_a_knob_set_saves_and_reopens() {
    use kontra_engine::ir;
    let dir = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join("group-levels");
    let _ = std::fs::remove_dir_all(&dir);
    sfz_library(&dir, "");
    let sfz = dir.join("x.sfz");
    let mut instrument = kontra_host::instrument::read(&sfz).unwrap();
    instrument.scripts = vec![ir::Script {
        name: "s".into(),
        slot: 0,
        dialect: ir::Dialect::Ksp,
        source: "on init
            declare ui_knob $mic(0, 1000000, 1)
            make_persistent($mic)
            set_engine_par($ENGINE_PAR_VOLUME, 0, 0, -1, -1)
        end on
        on ui_control ($mic)
            set_engine_par($ENGINE_PAR_VOLUME, $mic, 0, -1, -1)
        end on"
            .into(),
        saved: Vec::new(),
        data: Vec::new(),
        links: Vec::new(),
        container: None,
        player: false,
        midi_channel: None,
    }];
    let (mut rack, mut audio) = rack();
    rack.load_ir(0, instrument, Some(sfz)).unwrap();
    let levels = |rack: &mut Rack, audio: &mut RackAudio| {
        for _ in 0..8 {
            rack.tick();
            audio.process(BLOCK, &[]);
        }
        rack.save().parts[0].group_levels.clone().expect("levels")
    };
    let before = levels(&mut rack, &mut audio);
    rack.control(0, 0, None, 250_000.0, Default::default());
    let set = levels(&mut rack, &mut audio);
    assert_eq!(set.len(), before.len());
    assert!(
        (set[0][0] - before[0][0]).abs() > 0.01,
        "{before:?} {set:?}"
    );
    assert_eq!(set[0][1..], before[0][1..], "pan and tune keep");

    // Reopened, the group plays at the level the knob left.
    for gain in [set[0][0], 0.0] {
        let mut saved = rack.save();
        saved.parts[0].group_levels.as_mut().unwrap()[0][0] = gain;
        let saved = kontra_host::state::Saved::parse(&saved.write()).unwrap();
        let (mut again, mut audio) = self::rack();
        assert!(again.restore(&saved).is_empty());
        let back = levels(&mut again, &mut audio);
        assert!((back[0][0] - gain).abs() < 1e-5, "{gain}: {back:?}");
    }
    std::fs::remove_dir_all(&dir).unwrap();
}

/// A button whose script keeps no value of its own switches a round robin:
/// off, the group plays on every step; on, in its turn; and it reopens so.
#[test]
fn a_round_robin_a_button_switched_on_saves_and_reopens() {
    use kontra_engine::ir;
    let dir = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join("group-cycles");
    let _ = std::fs::remove_dir_all(&dir);
    sfz_library(&dir, "");
    let sfz = dir.join("x.sfz");
    let mut instrument = kontra_host::instrument::read(&sfz).unwrap();
    let place = |position| {
        vec![(
            ir::Join::And,
            ir::StartRule::RoundRobin {
                scope: ir::RrScope::Global,
                position,
                length: 2,
                random: false,
                no_repeat: false,
                release_redraws: false,
            },
        )]
    };
    instrument.groups.truncate(1);
    let mut second = instrument.groups[0].clone();
    second.volume_db = -200.0;
    second.start = place(1);
    instrument.groups[0].start = place(0);
    instrument.groups[0].cycling = Some(false);
    instrument.groups.push(second);
    instrument.scripts = vec![ir::Script {
        name: "s".into(),
        slot: 0,
        dialect: ir::Dialect::Ksp,
        source: "on init
            declare ui_button $rr
        end on
        on ui_control ($rr)
            _set_engine_par($ENGINE_PAR_START_CRITERIA_MODE, $rr * 3, 0, 0, -1)
        end on"
            .into(),
        saved: Vec::new(),
        data: Vec::new(),
        links: Vec::new(),
        container: None,
        player: false,
        midi_channel: None,
    }];
    let sounds = |rack: &mut Rack, audio: &mut RackAudio| -> Vec<bool> {
        (0..4)
            .map(|_| {
                rack.tick();
                let heard = loudest(audio) > 1e-3;
                play(
                    audio,
                    &[(
                        0,
                        Event::NoteOff(kontra_engine::HostPattern {
                            port: 0,
                            channel: 0,
                            key: 60,
                            id: -1,
                            clap: true,
                        }),
                    )],
                );
                heard
            })
            .collect()
    };
    let alternates = |s: &[bool]| s.windows(2).all(|w| w[0] != w[1]);
    let (mut rack, mut audio) = rack();
    rack.load_ir(0, instrument.clone(), Some(sfz)).unwrap();
    assert_eq!(sounds(&mut rack, &mut audio), [true; 4]);
    assert_eq!(rack.save().parts[0].group_cycles, None);

    rack.control(0, 0, None, 1.0, Default::default());
    let on_now = sounds(&mut rack, &mut audio);
    assert!(alternates(&on_now), "{on_now:?}");
    let saved = kontra_host::state::Saved::parse(&rack.save().write()).unwrap();
    assert_eq!(saved.parts[0].group_cycles, Some(vec![true, false]));

    rack.control(0, 0, None, 0.0, Default::default());
    assert_eq!(sounds(&mut rack, &mut audio), [true; 4]);
    assert_eq!(rack.save().parts[0].group_cycles, None);
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn a_saved_state_loads_from_a_moved_library() {
    use kontra_host::browser::Browser;
    let dir = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join("relocate-state");
    let _ = std::fs::remove_dir_all(&dir);
    let (old, new) = (dir.join("hdd/Strings"), dir.join("ssd/Vendor/Strings"));
    sfz_library(&old, "");
    std::fs::create_dir_all(dir.join("ssd")).unwrap();
    let config = dir.join("config");
    let json = {
        let (mut rack, _audio) = rack();
        let mut b = Browser::open(Some(&config), None);
        b.add_root(dir.join("hdd"));
        b.add_root(dir.join("ssd"));
        settle(&mut b);
        assert_eq!(b.catalog.libraries.len(), 1);
        rack.know(&b);
        rack.load(0, &old.join("x.sfz")).unwrap();
        let saved = rack.save();
        assert_eq!(saved.ids.len(), 1);
        assert_eq!(saved.ids[0].relative, std::path::Path::new("x.sfz"));
        saved.write()
    };
    // Moved while the project was closed.
    std::fs::create_dir_all(new.parent().unwrap()).unwrap();
    std::fs::rename(&old, &new).unwrap();
    let mut b = Browser::open(Some(&config), None);
    assert_eq!(
        b.catalog.libraries.len(),
        1,
        "the index lists it before any scan"
    );
    let (mut part_rack, mut audio) = rack();
    part_rack.know(&b);
    let saved = kontra_host::state::Saved::parse(&json).unwrap();
    let failed = part_rack.restore(&saved);
    assert_eq!(failed.len(), 1, "not found yet: {failed:?}");
    assert!(failed[0].1.contains("moved or is missing"), "{failed:?}");
    // The scan finds it by identity; the waiting part loads from there.
    settle(&mut b);
    assert_eq!(b.prefs.moved, [(old.clone(), new.clone())]);
    assert_eq!(b.catalog.libraries[0].dir, new);
    part_rack.know(&b);
    assert_eq!(part_rack.save().parts[0].path, new.join("x.sfz"));
    assert!(loudest(&mut audio) > 1e-4, "{}", level(&audio, 1));
    // A fresh rack resolves the old state at once, through the index.
    let (mut again, _audio) = rack();
    again.know(&b);
    assert!(again.restore(&saved).is_empty());
    assert_eq!(again.save().parts[0].path, new.join("x.sfz"));
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn locate_relinks_by_identity_and_refuses_another_library() {
    use kontra_host::browser::Browser;
    let dir = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join("relocate-locate");
    let _ = std::fs::remove_dir_all(&dir);
    let (old, new, other) = (
        dir.join("drive/Lib"),
        dir.join("elsewhere/Lib"),
        dir.join("other/Other"),
    );
    sfz_library(&old, "");
    sfz_library(&other, "<region> sample=a.wav key=61\n");
    let mut b = Browser::open(Some(&dir.join("config")), None);
    b.add_root(dir.join("drive"));
    settle(&mut b);
    // Moved out of every root: offline, still listed.
    std::fs::create_dir_all(new.parent().unwrap()).unwrap();
    std::fs::rename(&old, &new).unwrap();
    b.rescan();
    settle(&mut b);
    assert_eq!(b.catalog.libraries.len(), 1);
    assert_eq!(b.catalog.libraries[0].offline.as_deref(), Some("not found"));
    // Another library: refused, and said.
    b.locate(0, other.clone());
    settle(&mut b);
    let lost = b.catalog.libraries.iter().find(|l| l.offline.is_some());
    assert!(
        lost.is_some_and(|l| l.dir == old),
        "{:?}",
        b.catalog.libraries
    );
    assert!(
        b.notices.iter().any(|n| n.contains("still missing")),
        "{:?}",
        b.notices
    );
    assert!(b.prefs.moved.is_empty());
    // The same library: relinked and remembered.
    let n = (b.catalog.libraries.iter())
        .position(|l| l.offline.is_some())
        .unwrap();
    b.locate(n, new.clone());
    settle(&mut b);
    assert!(b.catalog.libraries.iter().all(|l| l.offline.is_none()));
    assert!((b.catalog.libraries.iter()).any(|l| l.dir == new && l.moved_from == [old.clone()]));
    assert_eq!(b.prefs.moved, [(old, new)]);
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn old_states_without_identity_still_load_and_are_upgraded() {
    use kontra_host::browser::Browser;
    let dir = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join("relocate-old-state");
    let _ = std::fs::remove_dir_all(&dir);
    let lib = dir.join("libs/Lib");
    sfz_library(&lib, "");
    let mut b = Browser::open(Some(&dir.join("config")), None);
    b.add_root(dir.join("libs"));
    settle(&mut b);
    let path = lib.join("x.sfz").display().to_string();
    let json = format!(
        r#"{{"version": 1, "parts": [{{"part": 0, "path": {path:?}, "channel": 0,
        "output": 0, "gain": 1.0, "pan": 0.0, "solo": false, "mute": false}}]}}"#
    );
    let saved = kontra_host::state::Saved::parse(&json).unwrap();
    assert!(saved.ids.is_empty());
    let (mut rack, _audio) = rack();
    rack.know(&b);
    assert!(rack.restore(&saved).is_empty());
    assert_eq!(rack.save().ids.len(), 1, "saved again with identity");
    std::fs::remove_dir_all(&dir).unwrap();
}

/// A load waiting on a slow disk (a FIFO no one writes yet) holds no
/// caller: `load` returns at once, the part is not free, and it saves as
/// what it loads. A later load of the same part is the one that lands.
#[cfg(unix)]
#[test]
fn a_load_blocked_on_the_disk_returns_at_once_and_the_latest_wins() {
    use std::time::{Duration, Instant};
    let dir = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join("slow-load");
    let _ = std::fs::remove_dir_all(&dir);
    sfz_library(&dir, "");
    let slow = dir.join("slow.sfz");
    let made = std::process::Command::new("mkfifo").arg(&slow).status();
    assert!(made.unwrap().success());
    let (mut rack, _audio) = rack();
    rack.load_in_background(|| {});
    let asked = Instant::now();
    rack.load(0, &slow).unwrap();
    assert!(
        asked.elapsed() < Duration::from_millis(500),
        "no wait on the read"
    );
    assert_eq!(rack.in_flight(), 1);
    assert_eq!(rack.free(), Some(1), "a loading part is not free");
    assert_eq!(rack.save().parts[0].path, slow, "it saves as what it loads");
    assert_eq!(rack.finish_loads(), (vec![], vec![]));
    let latest = dir.join("x.sfz");
    rack.load(0, &latest).unwrap();
    // The disk answers: every open of the FIFO reads the instrument. The
    // writer is left waiting for an open that never comes.
    std::thread::spawn(move || {
        for _ in 0..8 {
            let _ = std::fs::write(&slow, "<region> sample=a.wav key=72\n");
        }
    });
    let mut failed = Vec::new();
    let until = Instant::now() + Duration::from_secs(20);
    while rack.in_flight() > 0 && Instant::now() < until {
        failed.extend(rack.finish_loads().1);
        std::thread::yield_now();
    }
    failed.extend(rack.finish_loads().1);
    assert!(failed.is_empty(), "{failed:?}");
    assert_eq!(rack.in_flight(), 0, "both loads ended");
    let part = rack.parts()[0].as_ref().expect("the latest load is in");
    assert_eq!(part.path.as_deref(), Some(latest.as_path()));
}

/// A restore whose instrument waits on a slow disk (a FIFO no one writes
/// yet) returns at once, a save meanwhile keeps the part as the state
/// had it, and its mix, mute and the rest apply once the load lands.
#[cfg(unix)]
#[test]
fn a_restore_blocked_on_the_disk_returns_at_once_and_its_settings_land_after() {
    use kontra_host::state::{Saved, SavedPart};
    use std::time::{Duration, Instant};
    let dir = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join("slow-restore");
    let _ = std::fs::remove_dir_all(&dir);
    sfz_library(&dir, "");
    let slow = dir.join("slow.sfz");
    let made = std::process::Command::new("mkfifo").arg(&slow).status();
    assert!(made.unwrap().success());
    let mut part = SavedPart::new(0, slow.clone(), Mix::DEFAULT);
    (part.channel, part.gain, part.mute) = (3, 0.5, true);
    let (mut rack, _audio) = rack();
    rack.load_in_background(|| {});
    let asked = Instant::now();
    assert!(rack.restore(&Saved::new(vec![part.clone()])).is_empty());
    assert!(
        asked.elapsed() < Duration::from_millis(500),
        "no wait on the read"
    );
    assert_eq!(rack.in_flight(), 1);
    assert_eq!(rack.save().parts, [part.clone()], "a save keeps the part");
    // The disk answers: every open of the FIFO reads the instrument.
    std::thread::spawn(move || {
        for _ in 0..8 {
            let _ = std::fs::write(&slow, "<region> sample=a.wav key=60\n");
        }
    });
    let mut failed = Vec::new();
    let until = Instant::now() + Duration::from_secs(20);
    while rack.in_flight() > 0 && Instant::now() < until {
        failed.extend(rack.finish_loads().1);
        std::thread::yield_now();
    }
    assert!(failed.is_empty(), "{failed:?}");
    let p = rack.parts()[0].as_ref().expect("the restored part is in");
    assert_eq!((p.mix.channel, p.mix.gain, p.mute), (3, 0.5, true));
}

#[test]
fn note_length_switches_live_persists_in_saved_state_and_survives_reinstall() {
    use kontra_engine::NOTE_LENGTH_FADE_SECONDS;
    use kontra_host::state::{Saved, SavedPart};

    let (mut rack, mut audio) = rack();
    let mut plan = plan_of(rack.store_mut(), 0.5);
    plan.zones[0].one_shot = true;
    let plan = Arc::new(plan);
    let e = Box::new(Engine::new(
        Arc::clone(&plan),
        rack.store_mut().client(),
        RATE,
    ));
    rack.install(
        0,
        e,
        Part {
            path: Some("drums.s20".into()),
            plan: Some(Arc::clone(&plan)),
            ..part("drums")
        },
    );

    let nl_fade = (NOTE_LENGTH_FADE_SECONDS * 48_000.0).round() as usize;
    let render_block = |audio: &mut RackAudio, evs: &[(u32, Event)], frames: usize| -> f32 {
        let mut left = frames;
        let mut first = true;
        let mut last = 0.0f32;
        while left > 0 {
            let n = left.min(BLOCK);
            audio.process(n, if first { evs } else { &[] });
            first = false;
            last = audio.output(0, n).last().map_or(0.0, |s| s[0]);
            left -= n;
        }
        last
    };
    let note_off = Event::NoteOff(kontra_engine::HostPattern {
        port: 0,
        channel: 0,
        key: 60,
        id: -1,
        clap: false,
    });

    // Default off: one-shot keeps ringing after note-off.
    assert!(render_block(&mut audio, &[(0, note(0))], 256) > 0.4);
    assert!(
        render_block(&mut audio, &[(0, note_off)], nl_fade * 2) > 0.4,
        "one-shot rings when note_length is off"
    );
    rack.panic();
    render_block(&mut audio, &[], nl_fade * 2);

    // Toggle on live (no reload): sustains while held, stops after note-off.
    rack.set_note_length(0, true);
    assert!(rack.parts()[0].as_ref().unwrap().note_length);
    assert!(render_block(&mut audio, &[(0, note(0))], 256) > 0.4);
    assert!(
        render_block(&mut audio, &[(0, note_off)], nl_fade * 2).abs() < 1e-6,
        "one-shot stops on note-off when note_length is toggled on live"
    );

    // Persists in Saved JSON round-trip.
    let saved = rack.save();
    assert!(saved.parts[0].note_length);
    let json = saved.write();
    let parsed = Saved::parse(&json).unwrap();
    assert!(parsed.parts[0].note_length);
    // Legacy JSON without `note_length` deserializes as `false`.
    let legacy = Saved::new(vec![SavedPart::new(0, "old.nki".into(), Mix::DEFAULT)]);
    assert!(!legacy.write().contains("note_length"));
    assert!(!Saved::parse(&legacy.write()).unwrap().parts[0].note_length);

    // Reinstalling a fresh engine into the same slot (as drum swap does) preserves `note_length`.
    let e2 = Box::new(Engine::new(
        Arc::clone(&plan),
        rack.store_mut().client(),
        RATE,
    ));
    rack.install(
        0,
        e2,
        Part {
            path: Some("drums.s20".into()),
            plan: Some(plan),
            ..part("drums")
        },
    );
    assert!(rack.parts()[0].as_ref().unwrap().note_length);
    assert!(render_block(&mut audio, &[(0, note(0))], 256) > 0.4);
    assert!(
        render_block(&mut audio, &[(0, note_off)], nl_fade * 2).abs() < 1e-6,
        "note_length must survive reinstall/swap"
    );
}

#[test]
fn nkb_bank_program_change_switches_across_programs_0_1_2() {
    use kontra_host::rack::ir;
    let (mut rack, mut audio) = rack();
    let make_prog = |name: &str| ir::Instrument {
        name: name.into(),
        ..ir::Instrument::DEFAULT
    };
    rack.load_bank(
        0,
        vec![
            (0, make_prog("Bank Prog Zero")),
            (1, make_prog("Bank Prog One")),
            (2, make_prog("Bank Prog Two")),
        ],
        0,
        Some(std::path::PathBuf::from("test.nkb")),
    )
    .expect("load_bank");
    assert_eq!(rack.bank(0).map(|b| b.active), Some(0));
    assert_eq!(
        rack.parts()[0].as_ref().map(|p| p.name.as_str()),
        Some("Bank Prog Zero")
    );

    // Send MIDI Program Change 0xC0 -> program 1 on the audio thread.
    let pc = |prog: u8| Event::midi1(0xC0, prog, 0);
    audio.process(64, &[(0, pc(1))]);
    rack.tick();
    assert_eq!(rack.bank(0).map(|b| b.active), Some(1));
    assert_eq!(
        rack.parts()[0].as_ref().map(|p| p.name.as_str()),
        Some("Bank Prog One")
    );

    // Program Change -> program 2.
    audio.process(64, &[(0, pc(2))]);
    rack.tick();
    assert_eq!(rack.bank(0).map(|b| b.active), Some(2));
    assert_eq!(
        rack.parts()[0].as_ref().map(|p| p.name.as_str()),
        Some("Bank Prog Two")
    );

    // Direct UI selector switches back to program 0.
    assert!(rack.select_bank_program(0, 0).expect("select prog 0"));
    assert_eq!(rack.bank(0).map(|b| b.active), Some(0));
    assert_eq!(
        rack.parts()[0].as_ref().map(|p| p.name.as_str()),
        Some("Bank Prog Zero")
    );
}

#[test]
fn nkm_multi_64_parts_and_port_aux_routing() {
    use kontra_host::rack::ir;
    assert_eq!(kontra_protocol::MAX_PARTS, 64);
    let (mut rack, mut audio) = rack();
    assert_eq!(rack.parts().len(), 64);

    // Load an instrument into slot 63 (the 64th part, previously out-of-range at 16).
    rack.load_ir(
        63,
        ir::Instrument {
            name: "Part 64 Brass".into(),
            ..ir::Instrument::DEFAULT
        },
        None,
    )
    .expect("slot 63 must load when MAX_PARTS == 64");
    assert_eq!(
        rack.parts()[63].as_ref().map(|p| p.name.as_str()),
        Some("Part 64 Brass")
    );

    // Wire .nkm output + aux strips and 4-port MIDI channel map.
    let strips = vec![
        kontra_format_kontakt::OutputStrip {
            index: 0,
            name: "st. 1".into(),
            channels: 2,
            routing: -1,
            level: 0.5,
            fx: Vec::new(),
        },
        kontra_format_kontakt::OutputStrip {
            index: 1,
            name: "aux 1".into(),
            channels: 2,
            routing: 0,
            level: 1.0,
            fx: Vec::new(),
        },
    ];
    let mut ports: [Vec<u32>; 4] =
        std::array::from_fn(|p| (0..16).map(|c| (p * 16 + c) as u32).collect());
    // Remap Port A ch 0 -> Port B ch 0 (logical channel 16).
    ports[0][0] = 16;
    rack.set_multi_routing(&strips, Some(ports));
    assert_eq!(rack.multi_outputs().len(), 2);
    assert_eq!(rack.multi_outputs()[1].routing, 0);
    assert!(rack.multi_midi_ports().is_some());

    audio.process(64, &[]);
}

#[test]
fn midi_cc_learn_arm_bind_drive_save_restore_unlearn() {
    use kontra_host::rack::ir;
    use kontra_host::state::Saved;
    let (mut rack, mut audio) = rack();
    let script = r#"
on init
    make_perfview
    declare ui_knob $cutoff (0, 1000, 1)
    declare ui_button $latch_btn
    $cutoff := 100
end on
"#;
    let inst = ir::Instrument {
        name: "Learn Synth".into(),
        scripts: vec![ir::Script {
            name: "s".into(),
            slot: 0,
            dialect: ir::Dialect::Ksp,
            source: script.into(),
            saved: Vec::new(),
            data: Vec::new(),
            links: Vec::new(),
            container: None,
            player: false,
            midi_channel: None,
        }],
        ..ir::Instrument::DEFAULT
    };
    rack.load_ir(0, inst, Some(std::path::PathBuf::from("learn.nki")))
        .expect("load_ir");

    let (knob_idx, btn_idx) = {
        let tree = rack.parts()[0]
            .as_ref()
            .unwrap()
            .view
            .as_ref()
            .unwrap()
            .tree();
        let k = tree
            .widgets
            .iter()
            .position(|w| w.name == "$cutoff")
            .unwrap();
        let b = tree
            .widgets
            .iter()
            .position(|w| w.name == "$latch_btn")
            .unwrap();
        (k, b)
    };

    // Latching ui_button must NOT be armable for MIDI CC Learn.
    assert!(
        !rack.arm_cc_learn(0, btn_idx, None),
        "ui_button must be excluded from MIDI CC Learn"
    );
    assert!(rack.cc_learn_armed().is_none());

    // Arm the knob -> send incoming CC #74 on audio -> poll binds CC #74.
    assert!(rack.arm_cc_learn(0, knob_idx, None));
    assert_eq!(rack.cc_learn_armed(), Some((0, "$cutoff", None)));

    let cc74_mid = Event::midi1(0xB0, 74, 64);
    audio.process(64, &[(0, cc74_mid)]);
    rack.tick();
    assert!(
        rack.cc_learn_armed().is_none(),
        "learning disarms on first CC"
    );
    assert_eq!(rack.cc_binding_for(0, "$cutoff", None), Some(74));

    // Incoming CC #74 at 127 drives $cutoff live to 1000.
    audio.process(64, &[(0, Event::midi1(0xB0, 74, 127))]);
    rack.tick();
    audio.process(64, &[]);
    rack.tick();
    let val = rack.parts()[0]
        .as_ref()
        .unwrap()
        .view
        .as_ref()
        .unwrap()
        .tree()
        .widgets[knob_idx]
        .number();
    assert!(
        (val - 1000.0).abs() < 1.0,
        "expected CC 74=127 -> 1000, got {val}"
    );

    // Save/Restore JSON preserves CC bindings.
    let saved_json = rack.save().write();
    let parsed = Saved::parse(&saved_json).expect("parse saved state");
    assert_eq!(parsed.cc_bindings.len(), 1);
    assert_eq!(parsed.cc_bindings[0].cc, 74);
    assert_eq!(parsed.cc_bindings[0].widget, "$cutoff");

    // Unlearn removes the binding and stops CC #74 from driving the knob.
    assert!(rack.unlearn_cc(0, "$cutoff", None));
    assert_eq!(rack.cc_binding_for(0, "$cutoff", None), None);
    audio.process(64, &[(0, Event::midi1(0xB0, 74, 0))]);
    rack.tick();
    audio.process(64, &[]);
    rack.tick();
    let val_after = rack.parts()[0]
        .as_ref()
        .unwrap()
        .view
        .as_ref()
        .unwrap()
        .tree()
        .widgets[knob_idx]
        .number();
    assert!(
        (val_after - 1000.0).abs() < 1.0,
        "after unlearn, CC 74=0 must not move $cutoff, got {val_after}"
    );
}

#[test]
fn ui_label_midi_drag_out_exports_temp_mid_file() {
    use kontra_host::rack::ir;
    let (mut rack, mut audio) = rack();
    let script = r#"
on init
    make_perfview
    declare ui_label $drag (1, 1)
    set_control_par(get_ui_id($drag), $CONTROL_PAR_DND_BEHAVIOUR, 1)
    set_control_par(get_ui_id($drag), $CONTROL_PAR_MIDI_EXPORT_AREA_IDX, 0)
    mf_insert_event(0, 0, $MIDI_COMMAND_NOTE_ON, 60, 100)
    mf_insert_event(0, 480, $MIDI_COMMAND_NOTE_OFF, 60, 0)
    mf_set_export_area("My Groove", 0, 480, -1, -1)
end on
"#;
    let inst = ir::Instrument {
        name: "Midi Drag".into(),
        scripts: vec![ir::Script {
            name: "s".into(),
            slot: 0,
            dialect: ir::Dialect::Ksp,
            source: script.into(),
            saved: Vec::new(),
            data: Vec::new(),
            links: Vec::new(),
            container: None,
            player: false,
            midi_channel: None,
        }],
        ..ir::Instrument::DEFAULT
    };
    rack.load_ir(0, inst, None).expect("load_ir");
    let tree = rack.parts()[0]
        .as_ref()
        .unwrap()
        .view
        .as_ref()
        .unwrap()
        .tree();
    let label = tree.widgets.iter().find(|w| w.name == "$drag").unwrap();
    assert_eq!(label.active_index, Some(0));

    for iteration in 0..2 {
        assert!(
            rack.request_midi_export(0, 0),
            "iteration {iteration}: request_midi_export"
        );
        audio.process(64, &[]);
        rack.tick();
    }
    let first = rack
        .take_exported_midi()
        .expect("first MIDI drag-out export must produce a temp .mid file");
    let second = rack
        .take_exported_midi()
        .expect("second MIDI drag-out export must produce its own temp .mid file");
    assert_ne!(
        first, second,
        "repeated named exports must not overwrite the same temp file"
    );
    for exported in [&first, &second] {
        assert_eq!(
            exported.file_name().and_then(|n| n.to_str()),
            Some("My Groove.mid"),
            "drag-out file keeps the export-area name"
        );
        let bytes = std::fs::read(exported).expect("read exported .mid");
        assert_eq!(
            bytes.get(..4),
            Some(&b"MThd"[..]),
            "exported {exported:?} has an SMF header"
        );
        if let Some(parent) = exported.parent() {
            let _ = std::fs::remove_dir_all(parent);
        }
    }
}

#[test]
fn midi_cc_learn_routes_menus_with_more_than_16_items() {
    use kontra_host::rack::ir;
    let (mut rack, mut audio) = rack();
    let mut script = String::from("on init\n  make_perfview\n  declare ui_menu $big\n");
    for i in 0..24 {
        script.push_str(&format!("  add_menu_item($big, \"Item {i}\", {i})\n"));
    }
    script.push_str("end on\n");
    let inst = ir::Instrument {
        name: "BigMenuCC".into(),
        scripts: vec![ir::Script {
            name: "s".into(),
            slot: 0,
            dialect: ir::Dialect::Ksp,
            source: script,
            saved: Vec::new(),
            data: Vec::new(),
            links: Vec::new(),
            container: None,
            player: false,
            midi_channel: None,
        }],
        ..ir::Instrument::DEFAULT
    };
    rack.load_ir(0, inst, None).expect("load_ir");
    let w_idx = rack.parts()[0]
        .as_ref()
        .unwrap()
        .view
        .as_ref()
        .unwrap()
        .tree()
        .widgets
        .iter()
        .position(|w| w.name == "$big")
        .expect("find $big menu");

    assert!(rack.arm_cc_learn(0, w_idx, None));
    audio.process(64, &[(0, Event::midi1(0xB0, 21, 127))]);
    rack.tick();
    assert_eq!(rack.cc_bindings().len(), 1);

    // Send CC 21 = 127 after binding: menu must actually move to max item (23) rather than dropping silently.
    audio.process(64, &[(0, Event::midi1(0xB0, 21, 127))]);
    rack.tick();
    audio.process(64, &[]);
    rack.tick();
    let val = rack.parts()[0]
        .as_ref()
        .unwrap()
        .view
        .as_ref()
        .unwrap()
        .tree()
        .widgets[w_idx]
        .number();
    assert!(
        (val - 23.0).abs() < 1e-3,
        "learned >16-item menu must respond to MIDI CC 21=127 -> 23, got {val}"
    );
}
