//! An IR instrument prepared into a plan plays what the IR describes.
#![cfg(test)]

use std::io;
use std::sync::Arc;

use kontra_engine::{Engine, Event, HostNote, SampleTime, Timed};
use kontra_ir as ir;
use kontra_prepare::{prepare, wake_unpurged};
use kontra_stream::{Encoding, MemSource, SampleFmt, Source, Store, StoreConfig};

const RATE: u32 = 48_000;
const FMT: SampleFmt = SampleFmt {
    encoding: Encoding::F32,
    channels: 1,
};

/// Each sample's `offset` is its constant level in thousandths.
fn open(sample: &ir::Sample) -> io::Result<(Arc<dyn Source>, SampleFmt)> {
    if sample.name == "missing" {
        return Err(io::ErrorKind::NotFound.into());
    }
    let level = sample.offset as f32 / 1000.0;
    // "morph": a silent cycle, then one of a sine; "duo": harmonics 1 and 2 (½).
    let at = |i: u64| match sample.name.as_str() {
        "duo" => {
            let w = std::f32::consts::TAU * i as f32 / 2048.0;
            w.sin() + 0.5 * (2.0 * w).sin()
        }
        "morph" if i >= 2048 => (std::f32::consts::TAU * (i - 2048) as f32 / 2048.0).sin(),
        "morph" => 0.0,
        _ => level,
    };
    let bytes = (0..sample.frames)
        .flat_map(|i| at(i).to_le_bytes())
        .collect();
    Ok((Arc::new(MemSource::new(FMT, bytes)), FMT))
}

fn sample(name: &str, level_milli: u64) -> ir::Sample {
    ir::Sample {
        name: name.into(),
        file: "mem".into(),
        offset: level_milli,
        len: None,
        channels: 1,
        frames: 48_000,
        rate: RATE,
        keystream: None,
        raw: None,
    }
}

fn zone(sample: usize) -> ir::Zone {
    ir::Zone {
        id: 0,
        mix: Vec::new(),
        sample,
        keys: 0..=127,
        velocities: 1..=127,
        velocity_fade: (0, 0),
        key_fade: (0, 0),
        crossfades: Vec::new(),
        root: 60,
        tune: 0.0,
        volume_db: 0.0,
        pan: 0.0,
        start: 0,
        end: 48_000,
        start_mod: 0,
        loops: Default::default(),
        one_shot: false,
        reverse: false,
        slot: 0,
        envelopes: Vec::new(),
    }
}

fn group(key: u8, zones: Vec<ir::Zone>) -> ir::Group {
    ir::Group {
        start: vec![(ir::Join::And, ir::StartRule::Keyswitch { range: key..=key })],
        zones,
        ..ir::Group::DEFAULT
    }
}

fn on(key: u8) -> Timed<Event> {
    struck(key, 1.0)
}

fn struck(key: u8, velocity: f64) -> Timed<Event> {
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
            velocity,
            tune: 0.0,
        },
    }
}

#[test]
fn batched_wake_maps_repeated_zones_and_generator_samples_to_the_right_audio() {
    let mut a0 = zone(0);
    a0.id = 10;
    let mut a1 = zone(0);
    a1.id = 11;
    let mut b = zone(1);
    b.id = 12;
    let mut gran = zone(0);
    gran.id = 13;
    gran.end = 0;
    let instrument = ir::Instrument {
        samples: vec![sample("a", 100), sample("b", 200)],
        groups: vec![
            ir::Group {
                purged: true,
                zones: vec![a0, a1, b],
                ..ir::Group::DEFAULT
            },
            ir::Group {
                purged: true,
                generator: Some(ir::Generator::Granular {
                    sample: 0,
                    grain_ms: 50.0,
                    density: 1.0,
                    position: 0.0,
                    pitch_semitones: 0.0,
                    spread: 0.0,
                }),
                zones: vec![gran],
                ..ir::Group::DEFAULT
            },
        ],
        ..ir::Instrument::DEFAULT
    };
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    let (mut plan, _) = prepare(&instrument, RATE, &mut store, &open);
    assert_eq!(plan.dormant.len(), 2);
    for group in &mut plan.groups {
        group.purged = false;
    }
    let (woken, diagnostics, loaded) =
        wake_unpurged(&plan, &mut store, &|sample| open(sample)).expect("wake dormant groups");
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
    assert_eq!(loaded, 2);
    assert!(woken.dormant.is_empty(), "{:?}", woken.dormant);
    assert_eq!(woken.zones.len(), 4);
    assert!(
        !Arc::ptr_eq(&woken.zones[0].region.sample, &woken.zones[2].region.sample),
        "second sample zone must use B, not repeated A"
    );
    assert!(
        Arc::ptr_eq(&woken.zones[2].region.sample, &woken.zones[3].region.sample),
        "granular generator sample must be remapped to B in the combined table"
    );
}

#[test]
fn a_prepared_instrument_plays_its_keyswitched_groups() {
    let instrument = ir::Instrument {
        samples: vec![
            sample("legato", 300),
            sample("staccato", 600),
            sample("missing", 0),
        ],
        groups: vec![group(24, vec![zone(0), zone(2)]), group(25, vec![zone(1)])],
        ..ir::Instrument::DEFAULT
    };
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    let (plan, diagnostics) = prepare(&instrument, RATE, &mut store, &open);
    assert_eq!(plan.zones.len(), 2, "the missing sample's zone is dropped");
    assert_eq!(diagnostics.len(), 1);
    assert_eq!(diagnostics[0].impact, ir::Impact::Broken);
    assert_eq!(plan.switches, [24..=24, 25..=25]);

    let mut e = Engine::new(Arc::new(plan), store.client(), RATE);
    let mut out = vec![[0.0; 2]; 256];
    e.process(&mut out, &[on(60)]);
    assert!((out[128][0] - 0.3).abs() < 1e-3, "legato: {:?}", out[128]);
    e.process(&mut out, &[on(25), on(62)]);
    // The switch key plays the staccato zone mapped on it too: Kontakt's latch
    // silences no key. Legato 0.3 + two staccato notes.
    assert!(
        (out[128][0] - 1.5).abs() < 1e-3,
        "staccato joins: {:?}",
        out[128]
    );
}

#[test]
fn a_cycling_group_plays_one_slot_per_note_in_turn() {
    let slotted = |sample, slot| ir::Zone {
        slot,
        ..zone(sample)
    };
    let instrument = ir::Instrument {
        samples: vec![sample("a", 100), sample("b", 200), sample("c", 400)],
        groups: vec![ir::Group {
            start: vec![(ir::Join::And, ir::StartRule::Cycle { random: false })],
            zones: vec![slotted(0, 0), slotted(1, 3), slotted(2, 5)],
            ..ir::Group::DEFAULT
        }],
        ..ir::Instrument::DEFAULT
    };
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    let (plan, _) = prepare(&instrument, RATE, &mut store, &open);
    let mut e = Engine::new(Arc::new(plan), store.client(), RATE);
    let mut out = vec![[0.0; 2]; 256];
    // Each note adds one slot's level to the held ones: a, then b, then c, then a.
    for (key, sum) in [(60, 0.1), (62, 0.3), (64, 0.7), (65, 0.8)] {
        e.process(&mut out, &[on(key)]);
        assert!((out[128][0] - sum).abs() < 1e-3, "{key}: {:?}", out[128]);
    }
}

/// A zone `set_zone_par` moves into a wavetable group plays its sample as a
/// table there, built off the audio thread; at load only that group's
/// zones get one.
#[test]
fn a_zone_moved_into_a_wavetable_group_gets_its_table() {
    let wavetable = ir::Wavetable {
        position: 0.0,
        phase: 0.0,
        phase_random: 0.0,
        gain: 1.0,
        inharmonic: ir::Inharmonic::OFF,
        modosc: ir::ModOsc::OFF,
        quality: ir::Quality::High,
        warps: [ir::Warp::OFF; 2],
    };
    let mut bank = zone(1);
    (bank.id, bank.end) = (1, 4096);
    let instrument = ir::Instrument {
        samples: vec![sample("table", 500), sample("bank", 500)],
        groups: vec![
            ir::Group {
                wavetable: Some(wavetable),
                zones: vec![zone(0)],
                ..ir::Group::DEFAULT
            },
            ir::Group {
                zones: vec![bank],
                ..ir::Group::DEFAULT
            },
        ],
        ..ir::Instrument::DEFAULT
    };
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    let (mut plan, _) = prepare(&instrument, RATE, &mut store, &open);
    let client = store.client();
    assert!(kontra_prepare::tables(&plan, &client).is_none());
    assert!(plan.zones[1].region.table.is_none());
    assert!(plan.edit_zone(1, ir::ZonePar::Group, 0));
    let plan = kontra_prepare::tables(&plan, &client).unwrap();
    assert!(plan.zones[1].region.table.is_some());
    assert_eq!(plan.zones[1].root, 69, "a table plays its cycle at A4");
}

/// A zone `set_zone_par` moves to another group takes what the loader gives
/// that group's own zones: start rules, trigger, choke, key tracking.
#[test]
fn a_zone_moved_to_another_group_takes_that_groups_rules() {
    let mut moved = zone(0);
    moved.id = 7;
    let mut released = group(25, vec![zone(0)]);
    (released.trigger, released.keytrack, released.one_shot) = (ir::Trigger::Release, 0.0, true);
    released.off_by = vec![0];
    let instrument = ir::Instrument {
        samples: vec![sample("a", 500)],
        groups: vec![group(24, vec![moved]), released],
        ..ir::Instrument::DEFAULT
    };
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    let (mut plan, _) = prepare(&instrument, RATE, &mut store, &open);
    assert!(plan.edit_zone(7, ir::ZonePar::Group, 1));
    let (z, own) = (&plan.zones[0], &plan.zones[1]);
    assert_eq!(
        (&z.start, z.trigger, z.group, z.keytrack, z.one_shot),
        (
            &own.start,
            own.trigger,
            own.group,
            own.keytrack,
            own.one_shot
        )
    );
    // The choke comes from the group it now names.
    assert_eq!(plan.groups[z.group as usize].zones.off_by, [0]);
    assert_eq!(z.member, u16::MAX, "no mix route of its new group names it");
}

/// A zone's table reads as its current group says (Codex r4547464027): moved
/// between wavetable groups it keeps its levels and takes the destination's
/// read; moved to a group without one it plays its sample at its own root.
#[test]
fn a_moved_zones_table_follows_its_group() {
    let read = |position| ir::Wavetable {
        position,
        phase: 0.0,
        phase_random: 0.0,
        gain: 1.0,
        inharmonic: ir::Inharmonic::OFF,
        modosc: ir::ModOsc::OFF,
        quality: ir::Quality::High,
        warps: [ir::Warp::OFF; 2],
    };
    let instrument = ir::Instrument {
        samples: vec![sample("table", 500)],
        groups: vec![
            ir::Group {
                wavetable: Some(read(0.0)),
                zones: vec![zone(0)],
                ..ir::Group::DEFAULT
            },
            ir::Group {
                wavetable: Some(read(0.75)),
                ..ir::Group::DEFAULT
            },
            ir::Group::DEFAULT,
        ],
        ..ir::Instrument::DEFAULT
    };
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    let (mut plan, _) = prepare(&instrument, RATE, &mut store, &open);
    let levels = plan.zones[0].region.table.as_ref().unwrap().data.clone();
    assert!(plan.edit_zone(0, ir::ZonePar::Group, 1));
    let table = plan.zones[0].region.table.as_ref().unwrap();
    assert_eq!(table.read.position, 0.75, "the destination's read");
    assert!(Arc::ptr_eq(&table.data, &levels), "its levels reused");
    assert!(plan.edit_zone(0, ir::ZonePar::Group, 2));
    assert!(plan.zones[0].region.table.is_none());
    assert_eq!(plan.zones[0].root, 60, "its own root again");
}

/// A zone's fades keep their lengths when a script moves its key range
/// (Codex r4549008557): a high-key fade at 60..=70 moved to 80..=90 fades
/// at 90, as the loader's own zone there does, and sounds across 80..=85.
#[test]
fn a_moved_zones_fades_follow_its_range() {
    let faded = |keys| ir::Zone {
        keys,
        key_fade: (0, 5),
        ..zone(0)
    };
    let mut moved = faded(60..=70);
    moved.id = 7;
    let instrument = ir::Instrument {
        samples: vec![sample("a", 500)],
        groups: vec![group(24, vec![moved, faded(80..=90)])],
        ..ir::Instrument::DEFAULT
    };
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    let (mut plan, _) = prepare(&instrument, RATE, &mut store, &open);
    assert!(plan.edit_zone(7, ir::ZonePar::HighKey, 90));
    assert!(plan.edit_zone(7, ir::ZonePar::LowKey, 80));
    let (z, own) = (&plan.zones[0], &plan.zones[1]);
    assert_eq!((&z.keys, &z.crossfades), (&own.keys, &own.crossfades));
    assert_eq!(z.crossfades[0].gain(85), 1.0);
}

/// A velocity route moves each voice's own wavetable position: two held
/// notes, struck at 1 and ¼, read the sine cycle fully and a quarter of the
/// way from the silent one (positions 1 and ¼, a linear morph).
#[test]
fn a_velocity_route_moves_each_voices_table_position() {
    let mut table = sample("morph", 0);
    table.frames = 4096;
    let mut z = zone(0);
    z.end = 4096;
    let instrument = ir::Instrument {
        samples: vec![table],
        groups: vec![ir::Group {
            wavetable: Some(ir::Wavetable {
                position: 0.0,
                phase: 0.0,
                phase_random: 0.0,
                gain: 1.0,
                inharmonic: ir::Inharmonic::OFF,
                modosc: ir::ModOsc::OFF,
                quality: ir::Quality::High,
                warps: [ir::Warp::OFF; 2],
            }),
            mods: vec![ir::Mod {
                name: "VEL -> WT POS".into(),
                slot: 0,
                target: 0,
                bypass: false,
                route: ir::ModRoute::new(
                    ir::Source::Velocity,
                    ir::ParamAddr::Wavetable(ir::TableValue::Position),
                    1.0,
                ),
            }],
            zones: vec![z],
            ..ir::Group::DEFAULT
        }],
        ..ir::Instrument::DEFAULT
    };
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    let (plan, _) = prepare(&instrument, RATE, &mut store, &open);
    let mut e = Engine::new(Arc::new(plan), store.client(), RATE);
    let mut out = vec![[0.0; 2]; 4800];
    e.process(&mut out, &[struck(69, 1.0), struck(81, 0.25)]);
    e.process(&mut out, &[]);
    // A4 and A5 (a table plays its cycle at A4), over 4800 frames: whole cycles of both.
    let ratio = level(&out, 880.0) / level(&out, 440.0);
    assert!((ratio - 0.25).abs() < 0.01, "{ratio}");
}

/// `out`'s level at `hz`, over its whole length.
fn level(out: &[[f32; 2]], hz: f32) -> f32 {
    let (mut c, mut s) = (0.0f32, 0.0f32);
    for (i, f) in out.iter().enumerate() {
        let w = std::f32::consts::TAU * hz * i as f32 / RATE as f32;
        (c, s) = (c + f[0] * w.cos(), s + f[0] * w.sin());
    }
    2.0 * c.hypot(s) / out.len() as f32
}

/// A stretched read moves partial n to f·(1 + (n − 1)·stretch) at its own
/// level, as Kontakt's Inharm does: a cycle of harmonics 1 and 2 (½) at
/// stretch 2 (the top of ½..=2) plays A4 and 1320 Hz, ½ as loud, and nothing at 880 Hz.
#[test]
fn a_stretched_table_moves_its_partials() {
    let mut table = sample("duo", 0);
    table.frames = 2048;
    let mut z = zone(0);
    z.end = 2048;
    let instrument = ir::Instrument {
        samples: vec![table],
        groups: vec![ir::Group {
            wavetable: Some(ir::Wavetable {
                position: 0.0,
                phase: 0.0,
                phase_random: 0.0,
                gain: 1.0,
                modosc: ir::ModOsc::OFF,
                quality: ir::Quality::High,
                inharmonic: ir::Inharmonic {
                    on: true,
                    amount: 1.0,
                    range: (0.5, 2.0),
                },
                warps: [ir::Warp::OFF; 2],
            }),
            zones: vec![z],
            ..ir::Group::DEFAULT
        }],
        ..ir::Instrument::DEFAULT
    };
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    let (plan, _) = prepare(&instrument, RATE, &mut store, &open);
    let mut e = Engine::new(Arc::new(plan), store.client(), RATE);
    let mut out = vec![[0.0; 2]; 4800];
    e.process(&mut out, &[struck(69, 1.0)]);
    e.process(&mut out, &[]);
    let (first, octave, third) = (level(&out, 440.0), level(&out, 880.0), level(&out, 1320.0));
    assert!((third / first - 0.5).abs() < 0.01, "{third} / {first}");
    assert!(octave < 0.01 * first, "{octave}");
}

/// A group's saved quality reaches its voices' read; nothing is swapped for the default.
#[test]
fn a_wavetables_quality_reaches_the_read() {
    use kontra_voice::Quality as V;
    let read = |quality| {
        kontra_prepare::read(ir::Wavetable {
            position: 0.0,
            phase: 0.0,
            phase_random: 0.0,
            gain: 1.0,
            inharmonic: ir::Inharmonic::OFF,
            modosc: ir::ModOsc::OFF,
            quality,
            warps: [ir::Warp::OFF; 2],
        })
        .quality
    };
    assert_eq!(read(ir::Quality::Lofi), V::Lofi);
    assert_eq!(read(ir::Quality::Medium), V::Medium);
    assert_eq!(read(ir::Quality::High), V::High);
    assert_eq!(read(ir::Quality::Best), V::Best);
}

#[test]
fn oscillator_facts_and_cycle_positions_survive_purge_and_wake() {
    let mut inst = ir::Instrument {
        groups: vec![ir::Group {
            generator: Some(ir::Generator::Oscillator {
                wave: ir::Wave::Saw,
                tune_semitones: 0.0,
                phase: 0.0,
            }),
            zones: vec![
                zone(0),
                ir::Zone {
                    id: 9,
                    slot: 7,
                    ..zone(0)
                },
            ],
            start: vec![(ir::Join::And, ir::StartRule::Cycle { random: false })],
            ..ir::Group::DEFAULT
        }],
        ..ir::Instrument::DEFAULT
    };
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    for purged in [false, true] {
        inst.groups[0].purged = purged;
        let (plan, diagnostics) = prepare(&inst, RATE, &mut store, &open);
        assert!(diagnostics.is_empty());
        assert_eq!(plan.zone_table.len(), 2);
        assert_eq!(plan.zone_table.ids[1], 9);
        assert!(plan.zone_sample(9).is_none());
        let plan = if purged {
            assert!(plan.zones.is_empty());
            let (plan, diagnostics, loaded) =
                kontra_prepare::wake(&plan, 0, &mut store, &open).unwrap();
            assert!(diagnostics.is_empty());
            assert_eq!(loaded, 0);
            assert!(plan.dormant.is_empty());
            plan
        } else {
            plan
        };
        assert_eq!(plan.zones.len(), 2);
        for (pos, z) in plan.zones.iter().enumerate() {
            assert!(
                matches!(&z.start[..], [(_, kontra_engine::Atom::RoundRobin(rr))] if usize::from(rr.position)==pos && rr.length==2)
            );
        }
    }
}

/// `StartRule::Recent`: a group answers a note that comes less than the
/// window after another group's last start, never the note that started
/// that group, and not a later one.
#[test]
fn a_recent_rule_answers_only_fast_repeats() {
    const WINDOW_MS: u32 = 100;
    let (a, b) = (0.1f32, 0.2f32);
    let level = |l: f32| (l * 1000.0).round() as u64;
    let instrument = ir::Instrument {
        samples: vec![sample("a", level(a)), sample("b", level(b))],
        groups: vec![
            ir::Group {
                zones: vec![zone(0)],
                ..ir::Group::DEFAULT
            },
            ir::Group {
                start: vec![(
                    ir::Join::And,
                    ir::StartRule::Recent {
                        group: 0,
                        ms: WINDOW_MS,
                    },
                )],
                zones: vec![zone(1)],
                ..ir::Group::DEFAULT
            },
        ],
        ..ir::Instrument::DEFAULT
    };
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    let (plan, _) = prepare(&instrument, RATE, &mut store, &open);
    let mut e = Engine::new(Arc::new(plan), store.client(), RATE);
    e.set_render_mode(kontra_engine::RenderMode::Offline);
    let mut out = vec![[0.0; 2]; 64];
    let window = u64::from(WINDOW_MS) * u64::from(RATE) / 1000;
    let mut now = 0u64;
    let mut last = 0.0f32;
    // (frames since the previous note, the level the new note adds).
    for (gap, adds) in [(0, a), (window / 2, a + b), (window * 2, a)] {
        let mut ahead = gap;
        while ahead > 0 {
            let n = ahead.min(out.len() as u64);
            e.process(&mut out[..n as usize], &[]);
            (now, ahead) = (now + n, ahead - n);
        }
        let mut note = on(60);
        note.at = SampleTime(now);
        e.process(&mut out, &[note]);
        now += out.len() as u64;
        let level = out[out.len() - 1][0];
        assert!(
            (level - last - adds).abs() < 1e-3,
            "after {gap} frames: {last} → {level}, expected +{adds}"
        );
        last = level;
    }
}
