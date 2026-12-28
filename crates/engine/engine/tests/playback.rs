//! Engine playback behaviours: voice admission, block-size invariance, pedals,
//! stealing, chokes, round-robin, keyswitches, crossfades, glide/legato, MIDI CCs,
//! cold-start playability, and SD3 articulation laws.
#![cfg(test)]
#![allow(
    clippy::expect_used,
    clippy::unwrap_used,
    clippy::indexing_slicing,
    clippy::panic,
    reason = "integration tests assert loudly on fixture setup"
)]

mod common;

use std::sync::Arc;

use common::{FMT, RATE, cc, close, engine, level, off, on, region, sine, zone};
use kontra_engine::ir::{self, Join};
use kontra_engine::{
    Atom, Bus, Control, Crossfade, Engine, Plan, RoundRobin, RrCounter, Timed, Trigger, Zone,
};
use kontra_events::Event;
use kontra_stream::{BlobKey, MemSource, Store, StoreConfig};
use kontra_time::SampleTime;
use kontra_voice::Region;

#[test]
fn sequential_round_robin_cycles_and_mic_layers_agree() {
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    // Two RR steps x two mics: close (bus 0) and room (bus 1). Levels name the step.
    let mut zones = Vec::new();
    for (position, level) in [(0u8, 0.1f32), (1, 0.2)] {
        for bus in 0..2 {
            let mut z = zone(&mut store, level + bus as f32 * 0.01);
            z.start = vec![(
                Join::And,
                Atom::RoundRobin(RoundRobin {
                    counter: RrCounter::Key,
                    position,
                    length: 2,
                    random: false,
                    no_repeat: false,
                    release_redraws: false,
                }),
            )];
            z.group = bus as u32;
            z.pan = if bus == 0 { -1.0 } else { 1.0 };
            zones.push(z);
        }
    }
    let mut plan = Plan::new(zones, 16);
    plan.groups[1].bus = 1;
    plan.buses.push(Bus {
        name: "Room".into(),
        gain: 1.0,
        pan: 0.0,
        inserts: Vec::new(),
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
    let mut e = engine(&store, plan);
    let mut steps = Vec::new();
    for _ in 0..4 {
        let [l, r] = level(&mut e, &[on(60, 1.0)]);
        assert!(
            close(r - l, 0.01),
            "close and room play the same step: {l} {r}"
        );
        steps.push(l);
        level(&mut e, &[off(60)]);
    }
    assert!(
        close(steps[0], 0.1)
            && close(steps[1], 0.2)
            && close(steps[2], 0.1)
            && close(steps[3], 0.2),
        "{steps:?}"
    );
}

/// Kontakt steps its round robin on every note-on, before group predicates
/// (KONTAKT_START_CONDITIONS, [ref]): a note that plays no round-robin
/// zone still moves the cycle on.
#[test]
fn the_global_round_robin_steps_on_every_note() {
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    let mut zones = Vec::new();
    for (position, level) in [(0u8, 0.1f32), (1, 0.2)] {
        let mut z = zone(&mut store, level);
        z.keys = 36..=36;
        z.start = vec![(
            Join::And,
            Atom::RoundRobin(RoundRobin {
                counter: RrCounter::Global,
                position,
                length: 2,
                random: false,
                no_repeat: false,
                release_redraws: false,
            }),
        )];
        zones.push(z);
    }
    let mut plain = zone(&mut store, 0.5);
    plain.keys = 60..=60;
    zones.push(plain);
    let mut e = engine(&store, Plan::new(zones, 16));
    let mut play = |key| {
        let l = level(&mut e, &[on(key, 1.0)])[0];
        level(&mut e, &[off(key)]);
        l
    };
    let first = play(36);
    play(60);
    assert!(close(play(36), first), "two note-ons later, the same step");
}

/// A group's cycle steps only on notes whose other start rules hold: a
/// note its controller range turns away leaves the cycle where it was.
/// Oracle: a counter that counts only the notes inside the range.
#[test]
fn a_cycle_does_not_step_on_notes_its_controller_range_turns_away() {
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    let range = 0..=63u8;
    let levels = [0.1f32, 0.2, 0.3];
    let mut zones = Vec::new();
    for (position, &level) in (0u8..).zip(&levels) {
        let mut z = zone(&mut store, level);
        z.start = vec![
            (Join::And, Atom::Cc(4, range.clone())),
            (
                Join::And,
                Atom::RoundRobin(RoundRobin {
                    counter: RrCounter::Group,
                    position,
                    length: levels.len() as u8,
                    random: false,
                    no_repeat: false,
                    release_redraws: false,
                }),
            ),
        ];
        zones.push(z);
    }
    let mut e = engine(&store, Plan::new(zones, 16));
    let mut inside = 0usize;
    // Out-of-range runs whose lengths do not divide the cycle.
    for (cc_value, notes) in [(10u8, 1usize), (100, 2), (20, 2), (127, 4), (0, 3)] {
        level(&mut e, &[cc(4, cc_value)]);
        for _ in 0..notes {
            let l = level(&mut e, &[on(60, 1.0)])[0];
            level(&mut e, &[off(60)]);
            if range.contains(&cc_value) {
                let want = levels[inside % levels.len()];
                assert!(close(l, want), "note {inside} in range: {l}, want {want}");
                inside += 1;
            } else {
                assert!(close(l, 0.0), "turned away: {l}");
            }
        }
    }
}

#[test]
fn random_round_robin_never_repeats_a_step() {
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    let zones = (0..3u8)
        .map(|position| {
            let mut z = zone(&mut store, 0.1 * f32::from(position + 1));
            z.start = vec![(
                Join::And,
                Atom::RoundRobin(RoundRobin {
                    counter: RrCounter::Global,
                    position,
                    length: 3,
                    random: true,
                    no_repeat: true,
                    release_redraws: false,
                }),
            )];
            z
        })
        .collect();
    let mut e = engine(&store, Plan::new(zones, 16));
    let mut last = 0.0;
    for _ in 0..50 {
        let [l, _] = level(&mut e, &[on(60, 1.0)]);
        assert!(l > 0.05, "exactly one step plays");
        assert!(!close(l, last), "repeat {l}");
        last = l;
        level(&mut e, &[off(60)]);
        for _ in 0..4 {
            level(&mut e, &[]);
        }
    }
}

#[test]
fn kt08_cycle_random_allows_repeats_and_redraws_on_release() {
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    let mut zones = Vec::new();
    for position in 0..2u8 {
        let mut atk = zone(&mut store, 0.1 * f32::from(position + 1));
        atk.pan = -1.0;
        atk.start = vec![(
            Join::And,
            Atom::RoundRobin(RoundRobin {
                counter: RrCounter::Global,
                position,
                length: 2,
                random: true,
                no_repeat: false,
                release_redraws: true,
            }),
        )];
        zones.push(atk);

        let mut rel = zone(&mut store, 0.3 + 0.1 * f32::from(position));
        rel.region.end = 600;
        rel.pan = 1.0;
        rel.trigger = Trigger::Release;
        rel.start = vec![(
            Join::And,
            Atom::RoundRobin(RoundRobin {
                counter: RrCounter::Global,
                position,
                length: 2,
                random: true,
                no_repeat: false,
                release_redraws: true,
            }),
        )];
        zones.push(rel);
    }
    let mut e = engine(&store, Plan::new(zones, 16));
    let mut prev_attack = None;
    let mut repeats = 0u32;
    let mut release_differs = 0u32;
    for _ in 0..60 {
        let [atk, _] = level(&mut e, &[on(60, 1.0)]);
        let atk_step = if close(atk, 0.1) {
            0u8
        } else if close(atk, 0.2) {
            1u8
        } else {
            panic!("unexpected attack level {atk}");
        };
        if prev_attack == Some(atk_step) {
            repeats += 1;
        }
        prev_attack = Some(atk_step);
        let [_, rel] = level(&mut e, &[off(60)]);
        let rel_step = if close(rel, 0.3) {
            0u8
        } else if close(rel, 0.4) {
            1u8
        } else {
            panic!("unexpected release level {rel}");
        };
        if rel_step != atk_step {
            release_differs += 1;
        }
        for _ in 0..8 {
            level(&mut e, &[]);
        }
    }
    assert!(
        repeats > 0,
        "KT-08: uniform cycle random must allow consecutive repeats (got 0 in 60 draws)"
    );
    assert!(
        release_differs > 0,
        "KT-08: cycle random release trigger must redraw instead of reusing attack draw"
    );
}

/// Kontakt's key latch: switch keys select the articulation, a key in a gap
/// between switches still plays ordinary zones and clears the latch.
#[test]
fn a_keyswitch_latches_and_a_gap_key_clears_it() {
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    let mut legato = zone(&mut store, 0.3);
    legato.keys = 40..=127;
    legato.start = vec![(Join::And, Atom::Switch(0))];
    let mut staccato = zone(&mut store, 0.6);
    staccato.keys = 40..=127;
    staccato.start = vec![(Join::And, Atom::Switch(1))];
    let mut gap = zone(&mut store, 0.1);
    gap.keys = 30..=30;
    let mut plan = Plan::new(vec![legato, staccato, gap], 8);
    plan.switches = vec![24..=24, 36..=36];
    plan.default_keyswitch = Some(24);
    let mut e = engine(&store, plan);
    let mut play = |key| {
        let l = level(&mut e, &[on(key, 1.0)])[0];
        level(&mut e, &[off(key)]);
        for _ in 0..4 {
            level(&mut e, &[]);
        }
        l
    };
    assert!(close(play(60), 0.3), "the default articulation");
    play(36);
    assert!(close(play(62), 0.6), "switched");
    assert!(close(play(30), 0.1), "a gap key sounds");
    assert_eq!(play(64), 0.0, "and cleared the latch");
}

#[test]
fn a_release_trigger_plays_on_key_up_quieter_the_longer_the_key_was_held() {
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    let attack = zone(&mut store, 0.5);
    let mut tail = zone(&mut store, 0.4);
    tail.group = 1;
    tail.trigger = Trigger::Release;
    tail.release_decay_db = 6.0; // per second held
    let mut plan = Plan::new(vec![attack, tail], 8);
    plan.groups[0].envelope.release = 16;
    let mut e = engine(&store, plan);
    level(&mut e, &[on(60, 1.0)]);
    for _ in 0..(RATE as usize / 256) {
        level(&mut e, &[]);
    }
    let [l, _] = level(&mut e, &[off(60)]);
    // ~1 s held: 0.4 at −6 dB ≈ 0.2 (the attack has faded by frame 128).
    assert!((l - 0.2).abs() < 0.02, "{l}");
}

#[test]
fn a_choke_group_fades_the_open_hat() {
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    let mut open = zone(&mut store, 0.5);
    open.keys = 46..=46;
    open.group = 1;
    open.voice_group = Some(0);
    let mut closed = zone(&mut store, 0.25);
    closed.keys = 42..=42;
    closed.group = 2;
    closed.voice_group = Some(1);
    let mut plan = Plan::new(vec![open, closed], 8);
    plan.groups[1].zones.off_by = vec![1];
    plan.voice_groups = vec![kontra_ir::VoiceGroup::DEFAULT; 2];
    let mut e = engine(&store, plan);
    assert!(close(level(&mut e, &[on(46, 1.0)])[0], 0.5));
    level(&mut e, &[on(42, 1.0)]);
    level(&mut e, &[]);
    assert!(
        close(level(&mut e, &[])[0], 0.25),
        "the open hat faded out (10 ms)"
    );
}

#[test]
fn group_polyphony_keeps_only_the_newest_voice() {
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    let mut mono = zone(&mut store, 0.5);
    mono.group = 7;
    let mut plan = Plan::new(vec![mono], 8);
    plan.polyphony = vec![(7, 1)];
    let mut e = engine(&store, plan);
    level(&mut e, &[on(60, 1.0)]);
    level(&mut e, &[on(64, 1.0)]);
    level(&mut e, &[]);
    assert!(close(level(&mut e, &[])[0], 0.5), "one voice, not two");
    assert_eq!(e.playing_voices(), 1);
}

#[test]
fn a_key_limit_with_self_mask_stops_only_quieter_voices_of_the_key() {
    // SFZ note_polyphony=1 with note_selfmask=on: a louder repeat stops the
    // key's earlier voice, a softer one plays alongside the louder.
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    let mut z = zone(&mut store, 0.5);
    z.voice_group = Some(0);
    let mut plan = Plan::new(vec![z], 8);
    plan.voice_groups = vec![kontra_ir::VoiceGroup {
        per_key: Some(1),
        quieter_only: true,
        ..kontra_ir::VoiceGroup::DEFAULT
    }];
    let mut e = engine(&store, plan);
    level(&mut e, &[on(60, 0.5)]);
    level(&mut e, &[on(60, 1.0)]);
    assert_eq!(e.playing_voices(), 1, "the softer voice gave way");
    level(&mut e, &[on(60, 0.25)]);
    assert_eq!(e.playing_voices(), 2, "the louder voice stays");
    level(&mut e, &[on(62, 1.0)]);
    assert_eq!(e.playing_voices(), 3, "another key is not counted");
}

#[test]
fn velocity_layers_crossfade_linearly() {
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    let mut soft = zone(&mut store, 1.0);
    soft.pan = -1.0;
    soft.crossfades = vec![Crossfade {
        control: Control::Velocity,
        fade_in: None,
        fade_out: Some((40, 80)),
        law: kontra_ir::CrossfadeLaw::Linear,
    }];
    let mut loud = zone(&mut store, 1.0);
    loud.pan = 1.0;
    loud.crossfades = vec![Crossfade {
        control: Control::Velocity,
        fade_in: Some((40, 80)),
        fade_out: None,
        law: kontra_ir::CrossfadeLaw::Linear,
    }];
    let mut e = engine(&store, Plan::new(vec![soft, loud], 8));
    let [l, r] = level(&mut e, &[on(60, 60.0 / 127.0)]);
    assert!(
        close(l + r, 1.0),
        "Kontakt's linear amplitude ramp: {l} {r}"
    );
    assert!(close(l, r), "midpoint: equal parts");
}

#[test]
fn a_cc_crossfade_moves_sounding_voices() {
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    let mut z = zone(&mut store, 1.0);
    z.crossfades = vec![Crossfade {
        control: Control::Cc(1),
        fade_in: Some((0, 127)),
        fade_out: None,
        law: kontra_ir::CrossfadeLaw::Linear,
    }];
    let mut looped = z.region.clone();
    looped.loops = Region::pack_loops([kontra_voice::Loop {
        start: 0,
        end: 48_000,
        crossfade: 0,
        ..Default::default()
    }]);
    z.region = looped;
    let mut e = engine(&store, Plan::new(vec![z], 8));
    let quiet = level(&mut e, &[cc(1, 10), on(60, 1.0)])[0];
    for _ in 0..3 {
        level(&mut e, &[cc(1, 127)]);
    }
    let loud = level(&mut e, &[])[0];
    assert!(quiet < 0.2 && close(loud, 1.0), "{quiet} -> {loud}");
}

#[test]
fn equal_power_cc_crossfade_holds_constant_power_at_midpoint() {
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    let mut soft = zone(&mut store, 1.0);
    soft.pan = -1.0;
    soft.crossfades = vec![Crossfade {
        control: Control::Cc(1),
        fade_in: None,
        fade_out: Some((20, 100)),
        law: kontra_ir::CrossfadeLaw::EqualPower,
    }];
    let mut loud = zone(&mut store, 1.0);
    loud.pan = 1.0;
    loud.crossfades = vec![Crossfade {
        control: Control::Cc(1),
        fade_in: Some((20, 100)),
        fade_out: None,
        law: kontra_ir::CrossfadeLaw::EqualPower,
    }];
    let mut e = engine(&store, Plan::new(vec![soft, loud], 8));
    let [l, r] = level(&mut e, &[cc(1, 60), on(60, 1.0)]);
    assert!(
        close(l * l + r * r, 1.0),
        "equal power at midpoint: l={l}, r={r}, l^2+r^2={}",
        l * l + r * r
    );
    assert!(close(l, r), "equal parts at midpoint: l={l}, r={r}");
}

#[test]
fn a_voice_pans_by_its_instruments_balance_law() {
    // The far (left) side over the near: a quarter right, Kontakt's linear
    // balance keeps 3/4, UVI's cosine 0.854; half right, the cosine half.
    for (balance, pan, want) in [
        (kontra_ir::Balance::Linear, 0.25, 0.75),
        (kontra_ir::Balance::Cosine, 0.25, 0.853_553),
        (kontra_ir::Balance::Cosine, 0.5, 0.5),
    ] {
        let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
        let mut z = zone(&mut store, 1.0);
        z.pan = pan;
        let mut plan = Plan::new(vec![z], 16);
        plan.output.balance = balance;
        let mut e = engine(&store, plan);
        level(&mut e, &[on(60, 1.0)]);
        let [l, r] = (0..8).map(|_| level(&mut e, &[])).last().unwrap();
        assert!((l / r - want).abs() < 1e-3, "{balance:?} {pan}: {l} {r}");
    }
}

#[test]
fn a_mono_sample_pans_by_its_instruments_mono_law() {
    // UVI's default PanLaw: half the mono sample on each side at the centre,
    // `(1 ∓ sin(π/2·pan))/2` off it, against the same voice with no mono law.
    let render = |pan, mono| {
        let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
        let mut z = zone(&mut store, 1.0);
        z.pan = pan;
        let mut plan = Plan::new(vec![z], 16);
        plan.output.balance = kontra_ir::Balance::Cosine;
        plan.output.mono = mono;
        let mut e = engine(&store, plan);
        level(&mut e, &[on(60, 1.0)]);
        (0..8).map(|_| level(&mut e, &[])).last().unwrap()
    };
    let [unity, _] = render(0.0, None);
    for (pan, want) in [
        (0.0, [0.5, 0.5]),
        (0.5, [0.146_447, 0.853_553]),
        (-1.0, [1.0, 0.0]),
    ] {
        let [l, r] = render(pan, Some(kontra_ir::Balance::HalfSine)).map(|side| side / unity);
        assert!(
            (l - want[0]).abs() < 1e-3 && (r - want[1]).abs() < 1e-3,
            "{pan}: {l} {r}"
        );
    }
}

#[test]
fn complementary_random_start_rules_partition_every_note_on() {
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    let mut left = zone(&mut store, 1.0);
    left.pan = -1.0;
    left.start = vec![(kontra_ir::Join::And, Atom::Random { lo: 0, hi: 5000 })];
    let mut right = zone(&mut store, 1.0);
    right.pan = 1.0;
    right.start = vec![(
        kontra_ir::Join::And,
        Atom::Random {
            lo: 5000,
            hi: 10_000,
        },
    )];
    let mut e = engine(&store, Plan::new(vec![left, right], 16));
    let mut left_hits = 0usize;
    let mut right_hits = 0usize;
    for _ in 0..64 {
        let [l, r] = level(&mut e, &[on(60, 1.0)]);
        level(&mut e, &[off(60)]);
        // Advance past short release so notes don't overlap.
        for _ in 0..4 {
            level(&mut e, &[]);
        }
        assert!(
            (l > 0.5) ^ (r > 0.5),
            "every note-on must trigger exactly one side: l={l}, r={r}"
        );
        if l > 0.5 {
            left_hits += 1;
        } else {
            right_hits += 1;
        }
    }
    assert!(
        left_hits > 10 && right_hits > 10,
        "both halves must fire: {left_hits}/{right_hits}"
    );
}

#[test]
fn per_note_cc_and_note_expr_modulate_each_sounding_note_independently() {
    use kontra_engine::{Event, HostNote, HostPattern, NoteExpression};
    use kontra_ir::{Curve, Mod, ModRoute, NoteExpr, ParamAddr, RouteLaw, Source};

    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    let mut left = zone(&mut store, 1.0);
    left.keys = 60..=60;
    left.pan = -1.0;
    let mut right = zone(&mut store, 1.0);
    right.keys = 64..=64;
    right.pan = 1.0;

    let mut plan = Plan::new(vec![left, right], 8);
    plan.groups[0].mods = vec![
        Mod {
            name: "pnc".into(),
            slot: 0,
            target: 0,
            bypass: false,
            route: ModRoute::new(
                Source::PerNoteCc {
                    registered: true,
                    index: 74,
                },
                ParamAddr::Volume,
                1.0,
            )
            .law(RouteLaw::Gain(Curve::Depth { power: 1 })),
        },
        Mod {
            name: "expr".into(),
            slot: 1,
            target: 0,
            bypass: false,
            route: ModRoute::new(
                Source::NoteExpr(NoteExpr::Expression),
                ParamAddr::Volume,
                1.0,
            )
            .law(RouteLaw::Gain(Curve::Depth { power: 1 })),
        },
    ];
    let mut e = Engine::new(Arc::new(plan), store.client(), RATE);

    let note_a = HostNote {
        port: 0,
        channel: 0,
        key: 60,
        id: 101,
        clap: true,
    };
    let note_b = HostNote {
        port: 0,
        channel: 0,
        key: 64,
        id: 202,
        clap: true,
    };
    let pat = |n: HostNote| HostPattern {
        port: i32::from(n.port),
        channel: i32::from(n.channel),
        key: i32::from(n.key),
        id: n.id,
        clap: true,
    };
    let at0 = |body| Timed {
        at: kontra_engine::SampleTime(0),
        body,
    };

    // Start both notes; send high PerNoteCc + Expression only to note A, low to note B.
    level(
        &mut e,
        &[
            at0(Event::NoteOn {
                note: note_a,
                velocity: 1.0,
                tune: 0.0,
            }),
            at0(Event::NoteOn {
                note: note_b,
                velocity: 1.0,
                tune: 0.0,
            }),
            at0(Event::PerNoteCc {
                pattern: pat(note_a),
                registered: true,
                index: 74,
                value: 1.0,
            }),
            at0(Event::Expression(
                pat(note_a),
                NoteExpression::Expression(1.0),
            )),
            at0(Event::PerNoteCc {
                pattern: pat(note_b),
                registered: true,
                index: 74,
                value: 0.5,
            }),
            at0(Event::Expression(
                pat(note_b),
                NoteExpression::Expression(0.5),
            )),
        ],
    );
    // Let the voice gain smoother settle to its per-note targets.
    for _ in 0..3 {
        level(&mut e, &[]);
    }
    let [l, r] = level(&mut e, &[]);
    assert!(close(l, 1.0), "note A should be at unity: {l}");
    assert!(close(r, 0.25), "note B should be at 0.5 * 0.5 = 0.25: {r}");
}

#[test]
fn per_key_round_robin_counters_advance_independently_per_midi_key() {
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    let mut step0 = zone(&mut store, 1.0);
    step0.pan = -1.0;
    step0.start = vec![(
        kontra_ir::Join::And,
        Atom::RoundRobin(RoundRobin {
            counter: RrCounter::Key,
            position: 0,
            length: 2,
            random: false,
            no_repeat: false,
            release_redraws: false,
        }),
    )];
    let mut step1 = zone(&mut store, 1.0);
    step1.pan = 1.0;
    step1.start = vec![(
        kontra_ir::Join::And,
        Atom::RoundRobin(RoundRobin {
            counter: RrCounter::Key,
            position: 1,
            length: 2,
            random: false,
            no_repeat: false,
            release_redraws: false,
        }),
    )];
    let mut e = engine(&store, Plan::new(vec![step0, step1], 8));

    // C4 first hit -> step 0 (left)
    let [l, r] = level(&mut e, &[on(60, 1.0)]);
    assert!(l > 0.5 && r < 0.1, "C4 #1 should be step 0: {l}/{r}");
    level(&mut e, &[off(60)]);
    for _ in 0..4 {
        level(&mut e, &[]);
    }

    // D4 first hit -> ALSO step 0 (left), unaffected by C4!
    let [l, r] = level(&mut e, &[on(62, 1.0)]);
    assert!(l > 0.5 && r < 0.1, "D4 #1 should be step 0: {l}/{r}");
    level(&mut e, &[off(62)]);
    for _ in 0..4 {
        level(&mut e, &[]);
    }

    // C4 second hit -> step 1 (right)
    let [l, r] = level(&mut e, &[on(60, 1.0)]);
    assert!(r > 0.5 && l < 0.1, "C4 #2 should be step 1: {l}/{r}");
}

#[test]
fn a_disabled_mic_bus_starts_no_voices() {
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    let close_mic = zone(&mut store, 0.5);
    let mut room = zone(&mut store, 0.25);
    room.group = 1;
    let mut plan = Plan::new(vec![close_mic, room], 8);
    plan.groups[1].bus = 1;
    plan.buses.push(Bus {
        name: "Room".into(),
        gain: 1.0,
        pan: 0.0,
        inserts: Vec::new(),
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
    let mut e = engine(&store, plan);
    e.set_bus_enabled(1, false);
    assert!(close(level(&mut e, &[on(60, 1.0)])[0], 0.5));
    assert_eq!(e.active_voices(), 1);
}

#[test]
fn a_bus_sends_before_its_fader() {
    use kontra_engine::ir;
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    let mut plan = Plan::new(vec![zone(&mut store, 0.5)], 8);
    plan.groups[0].bus = 1;
    // A silent fader still feeds the aux at a pre-fader send's level, and
    // silences a post-fader one.
    plan.buses.push(Bus {
        name: "Layer".into(),
        gain: 0.0,
        pan: 0.0,
        inserts: Vec::new(),
        sends: vec![
            ir::BusSend {
                bus: 2,
                level: 0.5,
                post_fader: false,
                ..ir::BusSend::DEFAULT
            },
            ir::BusSend {
                bus: 2,
                level: 1.0,
                post_fader: true,
                ..ir::BusSend::DEFAULT
            },
        ],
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
    plan.buses.push(Bus {
        name: "Aux".into(),
        gain: 1.0,
        pan: 0.0,
        inserts: Vec::new(),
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
    let mut e = engine(&store, plan);
    assert!(close(level(&mut e, &[on(60, 1.0)])[0], 0.25));
}

#[test]
fn a_controller_scales_a_send_level_live() {
    use kontra_engine::ir;
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    let mut plan = Plan::new(vec![zone(&mut store, 0.5)], 8);
    plan.groups[0].bus = 1;
    // A silent fader: only the pre-fader send, at 1 − 0.75 + 0.75·CC1, plays.
    let factor = ir::Factor {
        input: ir::Transfer {
            source: ir::Source::Controller(1),
            table: Vec::new(),
            ..Default::default()
        },
        depth: 0.75,
    };
    let blend = ir::Blend {
        base: 0.0,
        terms: vec![ir::Term {
            input: ir::Transfer {
                source: ir::Source::Constant,
                table: Vec::new(),
                ..Default::default()
            },
            amount: 1.0,
            factors: vec![factor],
        }],
    };
    let bus = |sends, mods, blends| Bus {
        name: "Bus".into(),
        gain: 0.0,
        pan: 0.0,
        inserts: Vec::new(),
        sends,
        to_main: true,
        output: 0,
        muted: false,
        solo: false,
        solo_safe: false,
        enabled: true,
        mono: false,
        mods,
        blends,
        lfos: Vec::new(),
    };
    let send = ir::BusSend {
        bus: 2,
        level: 1.0,
        post_fader: false,
        ..ir::BusSend::DEFAULT
    };
    let route = ir::ModRoute::new(
        ir::Source::Blend(0),
        ir::ParamAddr::BusSend { send: 0 },
        1.0,
    );
    plan.buses.push(bus(vec![send], vec![route], vec![blend]));
    plan.buses.push(Bus {
        gain: 1.0,
        ..bus(Vec::new(), Vec::new(), Vec::new())
    });
    let mut e = engine(&store, plan);
    assert!(close(level(&mut e, &[cc(1, 0), on(60, 1.0)])[0], 0.125));
    assert!(close(level(&mut e, &[cc(1, 127)])[0], 0.5));
}

#[test]
fn a_free_lfo_scales_a_send_level_live() {
    use kontra_engine::ir;
    // A square LFO at 1 Hz: high (read 1) the first half cycle, low (0) the
    // second; the send runs at 1 − 0.75 + 0.75·x of the zone's 0.5. One
    // engine runs through the boundary, no new note.
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    let mut plan = Plan::new(vec![zone(&mut store, 0.5)], 8);
    plan.groups[0].bus = 1;
    let factor = ir::Factor {
        input: ir::Transfer {
            source: ir::Source::Lfo(0),
            table: Vec::new(),
            ..Default::default()
        },
        depth: 0.75,
    };
    let blend = ir::Blend {
        base: 0.0,
        terms: vec![ir::Term {
            input: ir::Transfer {
                source: ir::Source::Constant,
                table: Vec::new(),
                ..Default::default()
            },
            amount: 1.0,
            factors: vec![factor],
        }],
    };
    let lfo = ir::Lfo {
        wave: ir::Wave::Square { width: 0.5 },
        rate: ir::Rate::Hz(1.0),
        phase: 0.0,
        fade_ms: 0.0,
        clock: ir::Clock::Free,
    };
    plan.buses.push(Bus {
        name: "Bus".into(),
        gain: 0.0,
        pan: 0.0,
        inserts: Vec::new(),
        sends: vec![ir::BusSend {
            bus: 2,
            level: 1.0,
            post_fader: false,
            ..ir::BusSend::DEFAULT
        }],
        to_main: true,
        output: 0,
        muted: false,
        solo: false,
        solo_safe: false,
        enabled: true,
        mono: false,
        mods: vec![ir::ModRoute::new(
            ir::Source::Blend(0),
            ir::ParamAddr::BusSend { send: 0 },
            1.0,
        )],
        blends: vec![blend],
        lfos: vec![lfo],
    });
    plan.buses.push(Bus {
        name: "Aux".into(),
        gain: 1.0,
        pan: 0.0,
        inserts: Vec::new(),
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
    let mut e = engine(&store, plan);
    assert!(close(level(&mut e, &[on(60, 1.0)])[0], 0.5), "first half");
    // The second half cycle starts at 0.5 s (94 spans); the zone sounds for 1 s.
    let mut seen = Vec::new();
    for _ in 0..150 {
        let l = level(&mut e, &[])[0];
        if seen.last().is_none_or(|p: &f32| (p - l).abs() > 0.01) {
            seen.push(l);
        }
    }
    assert!(seen.iter().any(|l| close(*l, 0.125)), "{seen:?}");
}

#[test]
fn a_comb_insert_runs_on_each_voice_and_rings_at_its_feedback() {
    use kontra_engine::ir;
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    let mut plan = Plan::new(vec![zone(&mut store, 0.25)], 8);
    // A constant 0.25 through a comb with feedback 0.5 settles at 0.25/(1 − 0.5).
    plan.groups[0].inserts = vec![Some(ir::Effect {
        kind: ir::EffectKind::Comb(ir::Comb {
            hz: 480.0,
            feedback: 0.5,
            forward: false,
            octaves: 9.97,
        }),
        bypass: false,
        output: 1.0,
        dry: 0.0,
    })];
    let mut e = engine(&store, plan);
    level(&mut e, &[on(60, 1.0)]);
    let mut last = 0.0;
    for _ in 0..8 {
        last = level(&mut e, &[])[0];
    }
    assert!(close(last, 0.5), "settled at {last}");
}

#[test]
fn a_voice_group_steals_by_its_rule_and_an_exclusive_set_silences_the_others() {
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    let mut keyed = |key: u8, level: f32, vg: u32| {
        let mut z = zone(&mut store, level);
        z.keys = key..=key;
        z.voice_group = Some(vg);
        z
    };
    let zones = vec![
        keyed(60, 0.1, 0),
        keyed(64, 0.2, 0),
        keyed(62, 0.4, 0),
        keyed(70, 0.8, 1),
    ];
    let mut plan = Plan::new(zones, 8);
    let group = |voices, steal| kontra_ir::VoiceGroup {
        voices,
        steal,
        prefer_released: true,
        fade_ms: 1.0,
        exclusive: Some(3),
        per_note: false,
        legato: false,
        returns: false,
        ..kontra_ir::VoiceGroup::DEFAULT
    };
    plan.voice_groups = vec![
        group(2, kontra_ir::Steal::Highest),
        group(4, kontra_ir::Steal::Oldest),
    ];
    let mut e = engine(&store, plan);
    level(&mut e, &[on(60, 1.0), on(64, 1.0)]);
    level(&mut e, &[on(62, 1.0)]);
    assert!(
        close(level(&mut e, &[])[0], 0.5),
        "the highest key (64) gave way"
    );
    level(&mut e, &[on(70, 1.0)]);
    assert!(close(level(&mut e, &[])[0], 0.8), "group 0 was excluded");
}

#[test]
fn a_note_counting_voice_group_steals_every_voice_of_the_note_it_replaces() {
    // A mono layer: key 60 sounds two zones, key 62 one. Counting voices
    // (budget 1 note x 2 zones) would steal one of 60's and keep it sounding.
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    let mut keyed = |key: u8, level: f32| {
        let mut z = zone(&mut store, level);
        z.keys = key..=key;
        z.voice_group = Some(0);
        z
    };
    let zones = vec![keyed(60, 0.1), keyed(60, 0.2), keyed(62, 0.4)];
    let mut plan = Plan::new(zones, 8);
    plan.voice_groups = vec![kontra_ir::VoiceGroup {
        voices: 1,
        steal: kontra_ir::Steal::Oldest,
        prefer_released: false,
        fade_ms: 1.0,
        exclusive: None,
        per_note: true,
        legato: false,
        returns: false,
        ..kontra_ir::VoiceGroup::DEFAULT
    }];
    let mut e = engine(&store, plan);
    level(&mut e, &[on(60, 1.0)]);
    assert!(close(level(&mut e, &[])[0], 0.3), "both of 60's zones");
    level(&mut e, &[on(62, 1.0)]);
    assert!(
        close(level(&mut e, &[])[0], 0.4),
        "only 62 sounds: 60 went whole"
    );
}

#[test]
fn a_one_shot_ignores_key_up() {
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    let mut hit = zone(&mut store, 0.5);
    hit.one_shot = true;
    let mut e = engine(&store, Plan::new(vec![hit], 8));
    level(&mut e, &[on(60, 1.0)]);
    level(&mut e, &[off(60)]);
    assert!(
        close(level(&mut e, &[])[0], 0.5),
        "still sounding at full level"
    );
}

#[test]
fn pitch_bend_moves_sounding_voices_by_its_route() {
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    let mut plan = Plan::new(vec![zone(&mut store, 1.0)], 8);
    plan.groups[0].mods = vec![kontra_engine::ir::Mod {
        name: String::new(),
        slot: 0,
        target: 0,
        bypass: false,
        route: kontra_engine::ir::ModRoute::new(
            kontra_engine::ir::Source::PitchBend,
            kontra_engine::ir::ParamAddr::Pitch,
            1.0,
        )
        .span(2.0),
    }];
    let mut e = Engine::new(Arc::new(plan), store.client(), RATE);
    let bend = |lsb, msb| Timed {
        at: SampleTime(0),
        body: Event::midi1(0xE0, lsb, msb),
    };
    // Source frames one 256-frame block advances.
    let advance = |e: &mut Engine, events: &[Timed<Event>]| {
        let at = |e: &Engine| e.voices().next().map(|(_, p, _)| p).unwrap();
        let from = at(e);
        level(e, events);
        (at(e) - from) / 256.0
    };
    level(&mut e, &[on(60, 1.0)]);
    assert!((advance(&mut e, &[]) - 1.0).abs() < 1e-6);
    level(&mut e, &[bend(0x7F, 0x7F)]);
    let up = advance(&mut e, &[]);
    assert!(
        (up - 2f64.powf(2.0 * 8191.0 / 8192.0 / 12.0)).abs() < 1e-6,
        "{up}"
    );
    level(&mut e, &[bend(0, 0)]);
    let down = advance(&mut e, &[]);
    assert!((down - 2f64.powf(-2.0 / 12.0)).abs() < 1e-6, "{down}");
}

#[test]
fn a_mapped_bend_bends_pitch_by_its_table_as_is() {
    // A UVI mapper emits its table in the route's domain: -1..=2 of 2 st.
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    let mut plan = Plan::new(vec![zone(&mut store, 1.0)], 8);
    plan.groups[0].shapers = vec![ir::Transfer {
        source: ir::Source::PitchBend,
        table: vec![-1.0, 0.0, 1.0, 2.0],
        ..Default::default()
    }];
    plan.groups[0].mods = vec![ir::Mod {
        name: String::new(),
        slot: 0,
        target: 0,
        bypass: false,
        route: ir::ModRoute::new(ir::Source::Shaped(0), ir::ParamAddr::Pitch, 1.0).span(2.0),
    }];
    let mut e = Engine::new(Arc::new(plan), store.client(), RATE);
    let bend = |lsb, msb| Timed {
        at: SampleTime(0),
        body: Event::midi1(0xE0, lsb, msb),
    };
    let semitones = |e: &mut Engine, events: &[Timed<Event>]| {
        let at = |e: &Engine| e.voices().next().map(|(_, p, _)| p).unwrap();
        let from = at(e);
        level(e, events);
        12.0 * ((at(e) - from) / 256.0).log2()
    };
    level(&mut e, &[on(60, 1.0)]);
    level(&mut e, &[bend(0, 0)]);
    let down = semitones(&mut e, &[]);
    assert!((down + 2.0).abs() < 1e-3, "{down}");
    level(&mut e, &[bend(0x7F, 0x7F)]);
    let up = semitones(&mut e, &[]);
    assert!((up - 4.0).abs() < 2e-3, "{up}");
}

#[test]
fn a_sample_start_route_moves_the_start_within_its_range() {
    use kontra_engine::ir::{Mod, ModRoute, ParamAddr, Source};
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    // A ramp: each frame's value is its index / 4096, so the output names the frame.
    let frames = 4096u64;
    let bytes = (0..frames)
        .flat_map(|i| (i as f32 / 4096.0).to_le_bytes())
        .collect();
    let key = BlobKey {
        file: "ramp".into(),
        offset: frames,
        fmt: FMT,
    };
    let sample = store
        .load(
            &key,
            Arc::new(MemSource::new(FMT, bytes)),
            frames,
            std::slice::from_ref(&(0..frames)),
        )
        .unwrap();
    let mut z = Zone::new(
        Region {
            mix: None,
            table: None,
            sample,
            start: 0,
            end: frames,
            loops: Default::default(),
            reverse: false,
        },
        60,
        RATE,
    );
    z.start_mod = 1000;
    let mut plan = Plan::new(vec![z], 8);
    for (depth, start) in [(0.5, 500.0), (3.0, 1000.0)] {
        plan.groups[0].mods = vec![Mod {
            name: String::new(),
            slot: 0,
            target: 0,
            bypass: false,
            route: ModRoute::new(Source::Constant, ParamAddr::SampleStart, depth),
        }];
        let mut e = Engine::new(Arc::new(plan.clone()), store.client(), RATE);
        let frame = level(&mut e, &[on(60, 1.0)])[0] * 4096.0;
        assert!(
            (frame - (start + 128.0)).abs() < 1.0,
            "depth {depth}: {frame}"
        );
    }
}

#[test]
fn a_group_eq_shapes_its_voices() {
    use kontra_engine::ir::{Bell, Effect, EffectKind};
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    let region = sine(&mut store);
    let peak = |gain_db: f32| {
        let mut plan = Plan::new(vec![Zone::new(region.clone(), 60, RATE)], 8);
        plan.groups[0].mods.clear();
        let bell = Bell {
            hz: 1000.0,
            q: 1.0,
            gain_db,
            ..Bell::FLAT
        };
        plan.groups[0].inserts = vec![Some(Effect {
            kind: EffectKind::Eq([bell, Bell::FLAT, Bell::FLAT, Bell::FLAT]),
            bypass: false,
            output: 1.0,
            dry: 0.0,
        })];
        let mut e = Engine::new(Arc::new(plan), store.client(), RATE);
        let mut out = vec![[0.0; 2]; 4800];
        e.process(&mut out, &[on(60, 1.0)]);
        out[2400..].iter().map(|s| s[0].abs()).fold(0.0, f32::max)
    };
    let (flat, boosted) = (peak(0.0), peak(12.0));
    assert!((flat - 0.1).abs() < 0.005, "{flat}");
    assert!(
        (boosted / flat - 10f32.powf(0.6)).abs() < 0.05,
        "{flat} -> {boosted}"
    );
}

#[test]
fn a_shaped_controller_reads_its_start_until_a_message_arrives() {
    use kontra_engine::ir::{Curve, Mod, ModRoute, ParamAddr, RouteLaw, Source, Transfer};
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    let mut plan = Plan::new(vec![zone(&mut store, 1.0)], 8);
    plan.groups[0].shapers = vec![Transfer {
        source: Source::ControllerFrom { cc: 1, start: 127 },
        table: (0..128).map(|k| k as f32 / 254.0).collect(),
        ..Default::default()
    }];
    plan.groups[0].mods = vec![Mod {
        name: String::new(),
        slot: 0,
        target: 0,
        bypass: false,
        route: ModRoute::new(Source::Shaped(0), ParamAddr::Volume, 1.0)
            .law(RouteLaw::Gain(Curve::Depth { power: 1 })),
    }];
    let mut e = Engine::new(Arc::new(plan), store.client(), RATE);
    // No message yet: the wheel reads 127, which the table halves.
    let start = level(&mut e, &[on(60, 1.0)])[0];
    level(&mut e, &[cc(1, 0)]);
    let down = level(&mut e, &[])[0];
    assert!(
        (start - 0.5).abs() < 0.01 && down.abs() < 0.05,
        "{start} {down}"
    );
}

#[test]
fn a_blended_macro_moves_one_cell_of_a_sounding_voices_matrix() {
    use kontra_engine::ir::{Blend, Factor, Mod, ModRoute, ParamAddr, Source, Term, Transfer};
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    let mut z = zone(&mut store, 1.0);
    let mut mix = [[0.0; 2]; 16];
    mix[0] = [1.0, 1.0];
    z.region.mix = Some(std::sync::Arc::new(mix));
    let mut plan = Plan::new(vec![z], 8);
    let through = |source| Transfer {
        source,
        table: Vec::new(),
        ..Default::default()
    };
    // Wheel × CC 2, read straight through: the left cell only.
    plan.groups[0].blends = vec![Blend {
        base: 0.0,
        terms: vec![Term {
            input: through(Source::Controller(1)),
            amount: 1.0,
            factors: vec![Factor {
                input: through(Source::Controller(2)),
                depth: 1.0,
            }],
        }],
    }];
    plan.groups[0].shapers = vec![through(Source::Blend(0))];
    plan.groups[0].mods = vec![Mod {
        name: String::new(),
        slot: 0,
        target: 0,
        bypass: false,
        route: ModRoute::new(
            Source::Shaped(0),
            ParamAddr::ZoneMix {
                zone: 0,
                row: 0,
                side: 0,
            },
            1.0,
        ),
    }];
    let mut e = Engine::new(Arc::new(plan), store.client(), RATE);
    level(&mut e, &[cc(1, 127), cc(2, 127)]);
    let [l, r] = level(&mut e, &[on(60, 1.0)]);
    assert!(r > 0.1 && close(l, r), "{l} {r}");
    level(&mut e, &[cc(2, 0)]);
    let [l, r] = level(&mut e, &[]);
    assert!(l.abs() < 1e-3 && r > 0.1, "{l} {r}");
}

#[test]
fn a_controller_pitch_route_moves_sounding_voices() {
    use kontra_engine::ir::{Mod, ModRoute, ParamAddr, Source};
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    let mut plan = Plan::new(vec![zone(&mut store, 1.0)], 8);
    plan.groups[0].mods = vec![Mod {
        name: String::new(),
        slot: 0,
        target: 0,
        bypass: false,
        route: ModRoute::new(Source::Controller(1), ParamAddr::Pitch, 1.0).span(12.0),
    }];
    let mut e = Engine::new(Arc::new(plan), store.client(), RATE);
    let at = |e: &Engine| e.voices().next().map(|(_, p, _)| p).unwrap();
    level(&mut e, &[on(60, 1.0)]);
    level(&mut e, &[cc(1, 127)]);
    let from = at(&e);
    level(&mut e, &[]);
    assert!(
        (at(&e) - from - 512.0).abs() < 1e-6,
        "an octave up: {}",
        at(&e) - from
    );
}

#[test]
fn an_envelope_pitch_route_rises_holds_and_releases() {
    use kontra_engine::ir::{Breakpoint, Breakpoints, Mod, ModRoute, ParamAddr, Source};
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    let mut plan = Plan::new(vec![zone(&mut store, 1.0)], 8);
    let point = |level| Breakpoint {
        ms: 1.0,
        level,
        curve: 0.0,
    };
    plan.groups[0].envelopes = vec![Breakpoints {
        start: 0.0,
        points: vec![point(1.0), point(0.0)],
        sustain: Some(0),
        loop_from: None,
        stages: false,
    }];
    plan.groups[0].envelope.release = RATE;
    plan.groups[0].mods = vec![Mod {
        name: String::new(),
        slot: 0,
        target: 0,
        bypass: false,
        route: ModRoute::new(Source::Envelope(0), ParamAddr::Pitch, 1.0).span(12.0),
    }];
    let mut e = Engine::new(Arc::new(plan), store.client(), RATE);
    let advance = |e: &mut Engine, events: &[Timed<Event>]| {
        let at = |e: &Engine| e.voices().next().map(|(_, p, _)| p).unwrap();
        let from = at(e);
        level(e, events);
        (at(e) - from) / 256.0
    };
    level(&mut e, &[on(60, 1.0)]);
    assert!((advance(&mut e, &[]) - 2.0).abs() < 1e-6, "held at the top");
    level(&mut e, &[off(60)]);
    let after = advance(&mut e, &[]);
    assert!(
        (after - 1.0).abs() < 1e-6,
        "released to the bottom: {after}"
    );
}

/// Source frames the newest voice moves per output frame over `frames`,
/// rendered in blocks of `block`.
fn advance(e: &mut Engine, frames: usize, block: usize) -> f64 {
    let at = |e: &Engine| e.voices().map(|(_, p, _)| p).fold(f64::MIN, f64::max);
    let from = at(e);
    let mut out = vec![[0.0; 2]; block];
    for _ in 0..frames / block {
        e.process(&mut out, &[]);
    }
    (at(e) - from) / frames as f64
}

fn glide_plan(store: &mut Store, legato: bool) -> Plan {
    let mut z = zone(store, 0.5);
    z.keys = 0..=127;
    let mut plan = Plan::new(vec![z], 8);
    plan.groups[0].glide = Some(ir::Glide {
        scope: 0,
        depth: 1.0,
        range: f32::INFINITY,
        from_heard: false,
        seconds: 0.1,
        per_semitone: false,
        resume: true,
        legato,
        curve: 0.0,
    });
    plan
}

#[test]
fn a_glide_starts_on_the_last_note_and_slides_linearly_in_semitones_to_its_own() {
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    let plan = glide_plan(&mut store, false);
    let mut e = engine(&store, plan);
    level(&mut e, &[on(60, 1.0)]);
    level(&mut e, &[off(60)]);
    advance(&mut e, 4096, 256); // the released note ends
    assert_eq!(e.voices().count(), 0);
    level(&mut e, &[on(72, 1.0)]);
    // 0.1 s = 4800 frames from the note-on block: an octave below at the
    // start, half way (in semitones) at 2400, the note's own from 4800.
    let first = advance(&mut e, 256, 256); // 256..512
    assert!(first > 1.0 && first < 1.1, "{first}");
    advance(&mut e, 1536, 256);
    let middle = advance(&mut e, 768, 256); // 2048..2816, about 2400
    assert!((middle - 2f64.powf(0.5)).abs() < 0.03, "{middle}");
    advance(&mut e, 2048, 256);
    let landed = advance(&mut e, 256, 256);
    assert!((landed - 2.0).abs() < 1e-9, "{landed}");
}

#[test]
fn a_glide_moves_every_frame_the_same_whatever_the_block_size() {
    let run = |block: usize| {
        let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
        let plan = glide_plan(&mut store, true);
        let mut e = engine(&store, plan);
        level(&mut e, &[on(60, 1.0)]);
        level(&mut e, &[on(67, 1.0)]);
        (0..12)
            .map(|_| advance(&mut e, 384, block))
            .collect::<Vec<_>>()
    };
    let (coarse, fine) = (run(384), run(32));
    for (a, b) in coarse.iter().zip(&fine) {
        assert!((a - b).abs() < 1e-9, "{coarse:?} {fine:?}");
    }
    // Rising through the slide, not in 256-frame stairs.
    assert!(coarse.windows(2).all(|w| w[1] >= w[0]), "{coarse:?}");
}

#[test]
fn a_bend_in_a_glides_last_span_keeps_the_rest_of_the_slide() {
    // The slide (60 -> 72, 4800 frames from frame 256) ends in the span
    // 4864..5120; a bend one step off centre inside it refreshes the pitch, which must
    // keep ramping, not jump to 72: a jump is ~5 source frames ahead by the
    // block's end, the one-step bend 0.05.
    let run = |bend: bool| {
        let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
        let mut plan = glide_plan(&mut store, false);
        plan.groups[0].mods = vec![ir::Mod {
            name: String::new(),
            slot: 0,
            target: 0,
            bypass: false,
            route: ir::ModRoute::new(ir::Source::PitchBend, ir::ParamAddr::Pitch, 1.0).span(2.0),
        }];
        let mut e = engine(&store, plan);
        level(&mut e, &[on(60, 1.0)]);
        level(&mut e, &[on(72, 1.0)]);
        advance(&mut e, 4352, 256);
        let events = [Timed {
            at: SampleTime(64),
            body: Event::midi1(0xE0, 1, 0x40),
        }];
        let mut out = vec![[0.0; 2]; 256];
        e.process(&mut out, if bend { &events } else { &[] });
        e.voices().map(|(_, p, _)| p).fold(f64::MIN, f64::max)
    };
    let (still, bent) = (run(false), run(true));
    assert!((still - bent).abs() < 0.5, "{still} {bent}");
}

#[test]
fn a_legato_glide_needs_a_held_key() {
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    let plan = glide_plan(&mut store, true);
    let mut e = engine(&store, plan);
    level(&mut e, &[on(60, 1.0)]);
    level(&mut e, &[off(60)]);
    advance(&mut e, 4096, 256);
    level(&mut e, &[on(72, 1.0)]);
    let detached = advance(&mut e, 256, 256);
    assert!((detached - 2.0).abs() < 1e-9, "no slide: {detached}");
}

fn mono_plan(store: &mut Store, legato: bool) -> Plan {
    let mut z = zone(store, 0.5);
    z.keys = 0..=127;
    z.voice_group = Some(0);
    let mut plan = Plan::new(vec![z], 8);
    plan.voice_groups = vec![kontra_ir::VoiceGroup {
        voices: 1,
        steal: kontra_ir::Steal::Oldest,
        prefer_released: false,
        fade_ms: 10.0,
        exclusive: None,
        per_note: true,
        legato,
        returns: true,
        ..kontra_ir::VoiceGroup::DEFAULT
    }];
    plan
}

/// Sounding voices that are not on their way out.
fn holding(e: &Engine) -> usize {
    e.voices()
        .filter(|(_, _, g)| g.as_flattened().iter().any(|v| *v > 0.0))
        .count()
}

#[test]
fn a_legato_line_keeps_its_voice_moves_it_to_the_new_key_and_back() {
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    let plan = mono_plan(&mut store, true);
    let mut e = engine(&store, plan);
    level(&mut e, &[on(60, 1.0)]);
    let at = e.voices().next().unwrap().1;
    level(&mut e, &[on(67, 1.0)]);
    assert_eq!(e.voices().count(), 1, "no new voice");
    assert!(e.voices().next().unwrap().1 > at, "the same voice plays on");
    let up = advance(&mut e, 256, 256);
    assert!((up - 2f64.powf(7.0 / 12.0)).abs() < 1e-9, "{up}");
    level(&mut e, &[off(67)]);
    assert_eq!(e.voices().count(), 1);
    let back = advance(&mut e, 256, 256);
    assert!((back - 1.0).abs() < 1e-9, "back on 60: {back}");
    level(&mut e, &[off(60)]);
    advance(&mut e, 4096, 256);
    assert_eq!(e.voices().count(), 0);
}

#[test]
fn a_reset_ends_the_keys_a_line_was_waiting_on() {
    // 60 waits in the line under 67; a reset must end both, not keep 60.
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    let plan = mono_plan(&mut store, false);
    let mut e = engine(&store, plan);
    level(&mut e, &[on(60, 1.0)]);
    level(&mut e, &[on(67, 1.0)]);
    e.reset();
    let mut ended = 0;
    for _ in 0..64 {
        level(&mut e, &[]);
        ended += e.ended().len();
    }
    assert_eq!(ended, 2);
}

#[test]
fn a_retriggering_line_restarts_the_older_key_when_the_newer_goes_up() {
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    let plan = mono_plan(&mut store, false);
    let mut e = engine(&store, plan);
    level(&mut e, &[on(60, 1.0)]);
    advance(&mut e, 2048, 256);
    level(&mut e, &[on(67, 1.0)]);
    advance(&mut e, 2048, 256); // 60's voice faded out
    assert_eq!(e.voices().count(), 1);
    level(&mut e, &[off(67)]);
    advance(&mut e, 2048, 256);
    assert_eq!(holding(&e), 1, "60 sounds again");
    let again = advance(&mut e, 256, 256);
    assert!((again - 1.0).abs() < 1e-9, "{again}");
    let start = e.voices().map(|(_, p, _)| p).fold(f64::MAX, f64::min);
    assert!(
        start < 3000.0,
        "a new voice from the sample's start: {start}"
    );
}

fn on_ch(channel: u8, key: u8, velocity: f64) -> Timed<Event> {
    Timed {
        at: SampleTime(0),
        body: Event::NoteOn {
            note: kontra_events::HostNote {
                port: 0,
                channel,
                key,
                id: -1,
                clap: true,
            },
            velocity,
            tune: 0.0,
        },
    }
}

fn cc_ch(channel: u8, controller: u8, value: u8) -> Timed<Event> {
    Timed {
        at: SampleTime(0),
        body: Event::midi1(0xB0 | (channel & 0x0F), controller, value),
    }
}

#[test]
fn saturated_queue_still_releases_held_notes_and_pedals() {
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    for (pedal, release) in [
        (None, off(60)),
        (None, cc_ch(0, 120, 0)),
        (None, cc_ch(0, 123, 0)),
        (Some(64), cc_ch(0, 64, 0)),
        (Some(66), cc_ch(0, 66, 63)),
        (Some(64), cc_ch(0, 121, 0)),
    ] {
        let mut plan = Plan::new(vec![zone(&mut store, 0.5)], 8);
        plan.queue = 2;
        plan.groups[0].envelope.release = 16;
        let mut e = engine(&store, plan);
        level(&mut e, &[on(60, 1.0)]);
        if let Some(pedal) = pedal {
            level(&mut e, &[cc_ch(0, pedal, 127), off(60)]);
        }
        assert_eq!(e.active_voices(), 1);
        let cc = cc_ch(0, 1, 100);
        level(&mut e, &[cc, cc, cc, release]);
        level(&mut e, &[]);
        assert_eq!(e.stats().events_refused, 1, "{release:?}");
        assert_eq!(e.active_voices(), 0, "{release:?}");
    }
}

#[test]
fn midi_cc120_all_sound_off_silences_only_its_channel_bypassing_sustain_and_release() {
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    let mut plan = Plan::new(vec![zone(&mut store, 0.5)], 16);
    plan.groups[0].envelope.release = RATE * 4;
    let mut e = engine(&store, plan);
    level(
        &mut e,
        &[cc_ch(0, 64, 127), on_ch(0, 60, 1.0), on_ch(1, 64, 1.0)],
    );
    assert_eq!(e.active_voices(), 2);
    // CC 120 on channel 0 stops ch 0 in ~2 ms even with sustain down & 4 s release.
    level(&mut e, &[cc_ch(0, 120, 0)]);
    let [after, _] = level(&mut e, &[]);
    assert_eq!(e.active_voices(), 1, "only ch 1 survives");
    assert!(close(after, 0.5), "ch 1 still sounds at 0.5: {after}");
}

#[test]
fn midi_cc123_all_notes_off_releases_channel_notes() {
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    let mut plan = Plan::new(vec![zone(&mut store, 0.5)], 16);
    plan.groups[0].envelope.release = 16;
    let mut e = engine(&store, plan);
    level(&mut e, &[on_ch(0, 60, 1.0), on_ch(1, 64, 1.0)]);
    assert_eq!(e.active_voices(), 2);
    level(&mut e, &[cc_ch(0, 123, 0)]);
    let [after, _] = level(&mut e, &[]);
    assert_eq!(e.active_voices(), 1, "ch 0 released, ch 1 still held");
    assert!(close(after, 0.5), "{after}");
}

#[test]
fn midi_cc123_waits_for_either_pedal_only_on_its_channel() {
    for pedal in [64, 66] {
        let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
        let mut plan = Plan::new(vec![zone(&mut store, 0.5)], 8);
        plan.groups[0].envelope.release = 16;
        let mut e = engine(&store, plan);
        level(
            &mut e,
            &[on_ch(0, 60, 1.0), on_ch(1, 64, 1.0), cc_ch(0, pedal, 127)],
        );
        level(&mut e, &[cc_ch(0, 123, 0)]);
        assert_eq!(e.active_voices(), 2, "CC{pedal} must hold channel 0");
        let [after, _] = level(&mut e, &[cc_ch(0, pedal, 0)]);
        assert_eq!(e.active_voices(), 1);
        assert!(close(after, 0.5), "{after}");
    }
}

#[test]
fn midi_cc121_restores_expression_for_zone_admission() {
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    let mut gated = zone(&mut store, 0.5);
    gated.start = vec![(Join::And, Atom::Cc(11, 127..=127))];
    let mut e = engine(&store, Plan::new(vec![gated], 8));
    assert_eq!(level(&mut e, &[cc(11, 40), on(60, 1.0)])[0], 0.0);
    assert!(close(level(&mut e, &[cc(121, 0), on(64, 1.0)])[0], 0.5));
}

/// Kontakt compiles a group's start options into one unparenthesized KSP
/// condition, so `and` binds tighter than `or`: `CC1 or CC2 and CC3` starts
/// on CC1 alone, where a left fold (`(CC1 or CC2) and CC3`) would not.
#[test]
fn start_conditions_bind_and_tighter_than_or() {
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    let mut gated = zone(&mut store, 0.5);
    let high = || 64..=127;
    gated.start = vec![
        (Join::And, Atom::Cc(1, high())),
        (Join::Or, Atom::Cc(2, high())),
        (Join::And, Atom::Cc(3, high())),
    ];
    let mut e = engine(&store, Plan::new(vec![gated.clone()], 8));
    assert!(close(level(&mut e, &[cc(1, 127), on(60, 1.0)])[0], 0.5));
    let mut e = engine(&store, Plan::new(vec![gated.clone()], 8));
    assert_eq!(level(&mut e, &[cc(2, 127), on(60, 1.0)])[0], 0.0);
    let mut e = engine(&store, Plan::new(vec![gated.clone()], 8));
    assert!(close(
        level(&mut e, &[cc(2, 127), cc(3, 127), on(60, 1.0)])[0],
        0.5
    ));
    // `CC1 or CC2 and not CC3` is `CC1 or (CC2 and not CC3)`.
    gated.start[2].0 = Join::AndNot;
    let mut e = engine(&store, Plan::new(vec![gated], 8));
    assert!(close(
        level(&mut e, &[cc(1, 127), cc(3, 127), on(60, 1.0)])[0],
        0.5
    ));
}

#[test]
fn midi_cc121_reset_all_controllers_resets_mod_bend_pedals_and_preserves_volume_pan_bank() {
    use kontra_engine::ir::{Curve, Mod, ModRoute, ParamAddr, RouteLaw, Source};
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    let mut plan = Plan::new(vec![zone(&mut store, 1.0)], 8);
    plan.groups[0].envelope.release = 16;
    // CC1 scales volume; CC7 and CC10 also read by routes so we verify RP-015 preservation.
    plan.groups[0].mods = vec![
        Mod {
            name: String::new(),
            slot: 0,
            target: 0,
            bypass: false,
            route: ModRoute::new(Source::Controller(1), ParamAddr::Volume, 1.0)
                .law(RouteLaw::Gain(Curve::Depth { power: 1 })),
        },
        Mod {
            name: String::new(),
            slot: 1,
            target: 0,
            bypass: false,
            route: ModRoute::new(Source::PitchBend, ParamAddr::Pitch, 1.0).span(12.0),
        },
    ];
    let mut e = Engine::new(Arc::new(plan), store.client(), RATE);
    let bend = Timed {
        at: SampleTime(0),
        body: Event::midi1(0xE0, 0x7F, 0x7F),
    };
    level(
        &mut e,
        &[
            cc(0, 5),
            cc(32, 9),
            cc(7, 100),
            cc(10, 90),
            cc(1, 127),
            cc(64, 127),
            bend,
            on(60, 1.0),
            on(64, 1.0),
        ],
    );
    // Release key 64 while sustain holds it; keep key 60 held.
    level(&mut e, &[off(64)]);
    assert_eq!(e.active_voices(), 2);
    // CC 121 resets CC1 -> 0, bend -> 0, releases pedal-held key 64, keeps CC0/32/7/10.
    level(&mut e, &[cc(121, 0)]);
    // Allow ~2 ms gain smoother (GAIN_SMOOTH = 0.01) to settle near 0.
    for _ in 0..3 {
        level(&mut e, &[]);
    }
    let [lvl, _] = level(&mut e, &[]);
    assert_eq!(e.active_voices(), 1, "pedal-held key 64 released by CC121");
    assert!(
        lvl.abs() < 1e-3,
        "CC1 reset to 0 silenced volume route: {lvl}"
    );
    // Verify pitch bend returned to unity (step = 1.0).
    let step = advance(&mut e, 256, 256);
    assert!((step - 1.0).abs() < 1e-4, "bend reset to 0: step={step}");
    // Verify CC7/CC10/CC0/CC32 were preserved in engine CC state via a new plan-less check:
    // re-raise CC1 and check that volume route responds cleanly while CC7/10/0/32 remain.
    assert_eq!(e.controller(0), Some(5));
    assert_eq!(e.controller(32), Some(9));
    assert_eq!(e.controller(7), Some(100));
    assert_eq!(e.controller(10), Some(90));
    assert_eq!(e.controller(1), Some(0));
    assert_eq!(e.controller(11), Some(127));
}

#[test]
fn midi_cc66_sostenuto_holds_only_notes_held_at_press_and_interacts_with_cc64() {
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    let mut plan = Plan::new(vec![zone(&mut store, 0.5)], 8);
    plan.groups[0].envelope.release = 16;
    let mut e = engine(&store, plan);

    // Hold key 60, press sostenuto (CC66), then play key 64.
    level(&mut e, &[on(60, 1.0)]);
    level(&mut e, &[cc(66, 127)]);
    level(&mut e, &[on(64, 1.0)]);
    // Release both keys: 60 stays held by sostenuto, 64 finishes its short release.
    level(&mut e, &[off(60), off(64)]);
    let [lvl, _] = level(&mut e, &[]);
    assert_eq!(e.active_voices(), 1, "only key 60 held by sostenuto");
    assert!(close(lvl, 0.5), "{lvl}");

    // Press CC64, then release CC64 while CC66 is still down: 60 stays alive.
    level(&mut e, &[cc(64, 127)]);
    level(&mut e, &[cc(64, 0)]);
    assert_eq!(e.active_voices(), 1, "CC64 up must not drop sostenuto note");

    // Sostenuto hands the released key to sustain if it is now down.
    level(&mut e, &[cc(64, 127), cc(66, 0)]);
    assert_eq!(e.active_voices(), 1, "sustain takes over the hold");
    level(&mut e, &[cc(64, 0)]);
    level(&mut e, &[]);
    assert_eq!(
        e.active_voices(),
        0,
        "CC64 up releases the transferred note"
    );
}

#[test]
fn reset_retires_pedal_held_host_notes_with_release_triggers() {
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    let attack = zone(&mut store, 0.5);
    let mut tail = zone(&mut store, 0.4);
    tail.trigger = Trigger::Release;
    let mut e = engine(&store, Plan::new(vec![attack, tail], 8));
    level(&mut e, &[on(60, 1.0), cc(66, 127), off(60)]);
    assert_eq!(e.active_voices(), 1);
    assert!(e.ended().is_empty());
    e.reset();
    let mut ended = 0;
    for _ in 0..4 {
        level(&mut e, &[]);
        ended += e.ended().len();
    }
    assert_eq!(e.active_voices(), 0);
    assert_eq!(ended, 1, "reset must retire the captured host note");
}

#[test]
fn stealing_honors_prefer_released_and_quietest_and_skips_self_note_exclusive_choke() {
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();

    // 1. prefer_released: true vs false.
    let mut run_prefer = |prefer_released: bool| {
        let mut z1 = zone(&mut store, 0.2);
        z1.keys = 60..=60;
        let mut z2 = zone(&mut store, 0.4);
        z2.keys = 62..=62;
        let mut z3 = zone(&mut store, 0.1);
        z3.keys = 64..=64;
        let mut plan = Plan::new(vec![z1, z2, z3], 2);
        plan.groups[0].envelope.release = RATE * 2;
        plan.steal = kontra_ir::VoiceGroup {
            steal: kontra_ir::Steal::Oldest,
            prefer_released,
            fade_ms: 1.0,
            ..kontra_ir::VoiceGroup::DEFAULT
        };
        let mut e = engine(&store, plan);
        // Key 60 is older and held; key 62 is newer and released.
        level(&mut e, &[on(60, 1.0)]);
        level(&mut e, &[on(62, 1.0)]);
        level(&mut e, &[off(62)]);
        // Key 64 triggers steal: prefer_released=true steals 62 (leaving 60+64 ≈ 0.3),
        // prefer_released=false steals oldest 60 (leaving 62+64 ≈ 0.5).
        level(&mut e, &[on(64, 1.0)]);
        level(&mut e, &[])[0]
    };
    let prefer_true = run_prefer(true);
    let prefer_false = run_prefer(false);
    assert!(
        close(prefer_true, 0.3),
        "prefer_released=true should steal released 62: {prefer_true}"
    );
    assert!(
        prefer_false > 0.45,
        "prefer_released=false should steal oldest held 60: {prefer_false}"
    );

    // 2. Steal::Quietest steals the quietest sounding voice regardless of age.
    let mut loud = zone(&mut store, 1.0);
    loud.gain = 0.6;
    loud.keys = 60..=60;
    let mut quiet = zone(&mut store, 1.0);
    quiet.gain = 0.1;
    quiet.keys = 62..=62;
    let mut fresh = zone(&mut store, 1.0);
    fresh.gain = 0.3;
    fresh.keys = 64..=64;
    let mut plan = Plan::new(vec![loud, quiet, fresh], 2);
    plan.steal = kontra_ir::VoiceGroup {
        steal: kontra_ir::Steal::Quietest,
        prefer_released: false,
        fade_ms: 1.0,
        ..kontra_ir::VoiceGroup::DEFAULT
    };
    let mut e = engine(&store, plan);
    level(&mut e, &[on(60, 1.0)]);
    level(&mut e, &[on(62, 1.0)]);
    level(&mut e, &[on(64, 1.0)]);
    let [lvl, _] = level(&mut e, &[]);
    assert!(
        close(lvl, 0.9),
        "Steal::Quietest should steal 0.1 (leaving 0.6 + 0.3 = 0.9): {lvl}"
    );

    // 3. Exclusive group choke must NOT self-choke two zones triggered by the same note.
    let mut a = zone(&mut store, 0.2);
    a.voice_group = Some(0);
    let mut b = zone(&mut store, 0.3);
    b.voice_group = Some(1);
    let mut plan = Plan::new(vec![a, b], 8);
    let ex = kontra_ir::VoiceGroup {
        voices: 8,
        exclusive: Some(1),
        fade_ms: 1.0,
        ..kontra_ir::VoiceGroup::DEFAULT
    };
    plan.voice_groups = vec![ex, ex];
    let mut e = engine(&store, plan);
    level(&mut e, &[on(60, 1.0)]);
    let [same_note, _] = level(&mut e, &[]);
    assert!(
        close(same_note, 0.5),
        "same note in exclusive groups keeps both voices: {same_note}"
    );
}

#[test]
fn voice_group_steal_priority_honors_prefer_released_and_per_key_limit() {
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();

    // 1. Voice-group limit (`limit_voice_group`): `prefer_released` must steal
    // a releasing voice before any held voice across every kill mode, while
    // `prefer_released = false` steals strictly by the mode and still counts
    // releasing voices toward the group limit (CORE-RUNTIME-009 / voices.md).
    let mut run_vg = |steal: kontra_ir::Steal, prefer_released: bool| {
        let mut keyed = |key: u8, amp: f32| {
            let mut z = zone(&mut store, 1.0);
            z.gain = amp;
            z.keys = key..=key;
            z.voice_group = Some(0);
            z
        };
        // Key 60 (oldest, lowest, quietest = 0.2) stays held;
        // key 64 (newer, highest, loudest = 0.5) is released and still ringing;
        // key 62 (0.1) triggers the 2-voice group limit.
        let mut plan = Plan::new(vec![keyed(60, 0.2), keyed(64, 0.5), keyed(62, 0.1)], 8);
        plan.groups[0].envelope.release = RATE * 2;
        plan.voice_groups = vec![kontra_ir::VoiceGroup {
            voices: 2,
            steal,
            prefer_released,
            fade_ms: 1.0,
            ..kontra_ir::VoiceGroup::DEFAULT
        }];
        let mut e = engine(&store, plan);
        level(&mut e, &[on(60, 1.0)]);
        level(&mut e, &[on(64, 1.0)]);
        level(&mut e, &[off(64)]);
        level(&mut e, &[on(62, 1.0)]);
        level(&mut e, &[])[0]
    };

    for steal in [
        kontra_ir::Steal::Oldest,
        kontra_ir::Steal::Lowest,
        kontra_ir::Steal::Quietest,
    ] {
        // prefer_released = true steals released 64 (0.5), leaving held 60 (0.2) + 62 (0.1) = 0.3.
        let with_prefer = run_vg(steal, true);
        assert!(
            close(with_prefer, 0.3),
            "{steal:?} with prefer_released=true must steal released 64: got {with_prefer}"
        );
        // prefer_released = false steals held 60 (0.2) by mode, leaving releasing 64 (~0.5) + 62 (0.1) > 0.5.
        let without_prefer = run_vg(steal, false);
        assert!(
            without_prefer > 0.5,
            "{steal:?} with prefer_released=false must steal 60 and keep releasing 64: got {without_prefer}"
        );
    }

    // 2. Per-key voice-group limit (`limit_key`): `prefer_released = true` must
    // steal a releasing voice on the same key before an older held voice on
    // that key, while `prefer_released = false` steals the oldest voice.
    let mut run_per_key = |prefer_released: bool| {
        let mut vel_zone = |lo: u8, hi: u8, amp: f32| {
            let mut z = zone(&mut store, 1.0);
            z.keys = 60..=60;
            z.velocities = lo..=hi;
            z.gain = amp;
            z.voice_group = Some(0);
            z
        };
        let mut plan = Plan::new(
            vec![
                vel_zone(1, 40, 0.2),
                vel_zone(41, 100, 0.5),
                vel_zone(101, 127, 0.1),
            ],
            8,
        );
        plan.groups[0].envelope.release = RATE * 2;
        plan.voice_groups = vec![kontra_ir::VoiceGroup {
            voices: 8,
            per_key: Some(2),
            prefer_released,
            fade_ms: 1.0,
            ..kontra_ir::VoiceGroup::DEFAULT
        }];
        let mut e = engine(&store, plan);
        // Distinct host notes on key 60: older n1 (0.2, held), newer n2 (0.5, released),
        // then n3 (0.1) triggers `per_key: Some(2)` stealing.
        let on_id = |id: i32, vel: f64| {
            let mut ev = on(60, vel);
            if let Event::NoteOn { note, .. } = &mut ev.body {
                note.id = id;
            }
            ev
        };
        let mut n2_off = off(60);
        if let Event::NoteOff(pat) = &mut n2_off.body {
            pat.id = 102;
        }
        level(&mut e, &[on_id(101, 0.2)]);
        level(&mut e, &[on_id(102, 0.6)]);
        level(&mut e, &[n2_off]);
        level(&mut e, &[on_id(103, 0.95)]);
        level(&mut e, &[])[0]
    };

    let per_key_prefer = run_per_key(true);
    let per_key_oldest = run_per_key(false);
    // prefer_released=true steals released n2 (0.5), leaving n1 (0.2) + n3 (0.1) = 0.3.
    assert!(
        close(per_key_prefer, 0.3),
        "per_key with prefer_released=true must steal released n2: got {per_key_prefer}"
    );
    // prefer_released=false steals oldest n1 (0.2), leaving releasing n2 (~0.5) + n3 (0.1) > 0.5.
    assert!(
        per_key_oldest > 0.5,
        "per_key with prefer_released=false must steal oldest held n1: got {per_key_oldest}"
    );
}

#[test]
fn reverse_start_offset_and_negative_s_mod_clamp_and_offset_limited() {
    use kontra_engine::ir::{Mod, ModRoute, ParamAddr, Source};
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    let frames = 4096u64;
    let bytes = (0..frames)
        .flat_map(|i| (i as f32 / 4096.0).to_le_bytes())
        .collect();
    let key = BlobKey {
        file: "ramp-rev-smod".into(),
        offset: frames,
        fmt: FMT,
    };
    let sample = store
        .load(
            &key,
            Arc::new(MemSource::new(FMT, bytes)),
            frames,
            std::slice::from_ref(&(0..frames)),
        )
        .unwrap();

    // 1. Reverse zone with positive SampleStart mod shifts region.end inward by 500.
    let mut rev = Zone::new(
        Region {
            mix: None,
            table: None,
            sample: sample.clone(),
            start: 0,
            end: frames,
            loops: Default::default(),
            reverse: true,
        },
        60,
        RATE,
    );
    rev.start_mod = 500;
    let mut plan = Plan::new(vec![rev], 8);
    plan.groups[0].mods = vec![Mod {
        name: String::new(),
        slot: 0,
        target: 0,
        bypass: false,
        route: ModRoute::new(Source::Constant, ParamAddr::SampleStart, 1.0),
    }];
    let mut e = Engine::new(Arc::new(plan), store.client(), RATE);
    // At frame 128 in reverse from end = 4096 - 500 = 3596: plays 3595 - 128 = 3467.
    let frame = level(&mut e, &[on(60, 1.0)])[0] * 4096.0;
    assert!((frame - 3467.0).abs() < 1.0, "reverse start mod: {frame}");

    // 2. Forward zone with negative SampleStart mod clamps at zone.region.start (200),
    // never reading before it.
    let mut fwd = Zone::new(
        Region {
            mix: None,
            table: None,
            sample,
            start: 200,
            end: frames,
            loops: Default::default(),
            reverse: false,
        },
        60,
        RATE,
    );
    fwd.start_mod = 500;
    let mut plan = Plan::new(vec![fwd], 8);
    plan.groups[0].mods = vec![Mod {
        name: String::new(),
        slot: 0,
        target: 0,
        bypass: false,
        route: ModRoute::new(Source::Constant, ParamAddr::SampleStart, -1.0),
    }];
    let mut e = Engine::new(Arc::new(plan), store.client(), RATE);
    // Clamped to 200: at frame 128 reads 328 (NOT 0 + 128).
    let frame = level(&mut e, &[on(60, 1.0)])[0] * 4096.0;
    assert!((frame - 328.0).abs() < 1.0, "negative S.Mod clamp: {frame}");
}

#[test]
fn zone_range_crossfade_at_key_zero_sounds_at_one_over_f_plus_one() {
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    let mut z = zone(&mut store, 1.0);
    z.keys = 0..=127;
    z.root = 0;
    z.fades = [(0, 0), (3, 0)];
    z.range_crossfades();
    assert_eq!(z.crossfades[0].fade_in, Some((-1, 3)));
    let mut e = engine(&store, Plan::new(vec![z], 8));
    let [lvl, _] = level(&mut e, &[on(0, 1.0)]);
    assert!(
        close(lvl, 0.25),
        "key 0 with fade_low_key=3 must sound at 1/(3+1)=0.25, got {lvl}"
    );
}

/// Live `note_length` (forced 0-release): when on, one-shots, long envelope
/// releases, AHD one-shot envelopes, and release-trigger zones all stop at
/// note-off over `NOTE_LENGTH_FADE_SECONDS`, without reloading the plan.
#[test]
fn note_length_forces_zero_release_across_one_shot_long_release_and_ahd_live() {
    use kontra_engine::NOTE_LENGTH_FADE_SECONDS;
    use kontra_voice::Ahdsr;

    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    let fade_frames = (NOTE_LENGTH_FADE_SECONDS * f64::from(RATE)).round() as usize;
    let hold_frames = fade_frames / 2 + 64;
    let tail_frames = fade_frames * 2;
    let long_frames = RATE * 2;

    // Group 0 (key 36): one-shot drum hit.
    let mut one_shot = Zone::new(
        region(&mut store, 0.5, u64::from(long_frames)).unwrap(),
        36,
        RATE,
    );
    one_shot.keys = 36..=36;
    one_shot.group = 0;
    one_shot.one_shot = true;

    // Group 1 (key 60): sustained instrument with a 2-second release.
    let mut long_rel = Zone::new(
        region(&mut store, 0.4, u64::from(long_frames)).unwrap(),
        60,
        RATE,
    );
    long_rel.keys = 60..=60;
    long_rel.group = 1;

    // Group 2 (key 60): release-trigger sample that fires on note-off normally.
    let mut rel_trig = Zone::new(
        region(&mut store, 0.3, u64::from(long_frames)).unwrap(),
        60,
        RATE,
    );
    rel_trig.keys = 60..=60;
    rel_trig.group = 2;
    rel_trig.trigger = Trigger::Release;
    rel_trig.one_shot = true;

    // Group 3 (key 64): AHD envelope (`envelope.one_shot = true`) with 2s decay.
    let mut ahd = Zone::new(
        region(&mut store, 0.6, u64::from(long_frames)).unwrap(),
        64,
        RATE,
    );
    ahd.keys = 64..=64;
    ahd.group = 3;

    let mut plan = Plan::new(vec![one_shot, long_rel, rel_trig, ahd], 16);
    plan.groups[1].envelope = Ahdsr {
        release: long_frames,
        ..Ahdsr::GATE
    };
    plan.groups[3].envelope = Ahdsr {
        decay: long_frames,
        sustain: 0.0,
        one_shot: true,
        ..Ahdsr::GATE
    };
    let mut e = engine(&store, plan);

    let render = |e: &mut Engine, events: &[Timed<Event>], frames: usize| -> Vec<f32> {
        let mut out = vec![[0.0; 2]; frames];
        e.process(&mut out, events);
        out.into_iter().map(|s| s[0]).collect()
    };

    // Default off: one-shot rings on past note-off + 2*fade_frames.
    assert!(!e.note_length());
    let held = render(&mut e, &[on(36, 1.0)], hold_frames);
    assert!(close(*held.last().unwrap(), 0.5));
    let after = render(&mut e, &[off(36)], tail_frames);
    assert!(
        close(*after.last().unwrap(), 0.5),
        "one-shot rings when off"
    );

    // Drain the ringing one-shot cleanly before switching on.
    e.reset();
    let _ = render(&mut e, &[], tail_frames);

    // Switch on live: every voice type sustains while held, then fades cleanly
    // to silence over NOTE_LENGTH_FADE_SECONDS on note-off.
    e.set_note_length(true);
    assert!(e.note_length());
    for (key, expected) in [(36u8, 0.5f32), (60, 0.4), (64, 0.6)] {
        let held = render(&mut e, &[on(key, 1.0)], hold_frames);
        let peak = *held.last().unwrap();
        assert!(
            (peak - expected).abs() < 0.05,
            "key {key} must sustain while held: got {peak}, expected ~{expected}"
        );
        let after = render(&mut e, &[off(key)], tail_frames);
        // Click-free fade: first step does not jump by more than 2/fade_frames of peak.
        let step = (after[0] - peak).abs();
        assert!(
            step <= peak * (4.0 / fade_frames as f32),
            "key {key} clicked at note-off: step {step} vs peak {peak}"
        );
        // Midpoint of linear ramp is around half level.
        let mid = after[fade_frames / 2];
        assert!(
            (mid - peak * 0.5).abs() < 0.08 * peak,
            "key {key} mid-fade {mid} vs half {}",
            peak * 0.5
        );
        // Completely silent past the fade window (no long release, no release trigger).
        assert!(
            after[fade_frames + 2..].iter().all(|x| x.abs() < 1e-6),
            "key {key} did not stop within {fade_frames} frames: max={}",
            after[fade_frames + 2..]
                .iter()
                .fold(0.0f32, |a, b| a.max(b.abs()))
        );
    }

    // Switch off live again: one-shot returns to ringing out.
    e.set_note_length(false);
    let _ = render(&mut e, &[on(36, 1.0)], hold_frames);
    let after = render(&mut e, &[off(36)], tail_frames);
    assert!(
        close(*after.last().unwrap(), 0.5),
        "toggling off restores one-shot behaviour"
    );
}

/// Shared `release_group` (B14 per-pad fade scope): a note-off or polyphonic
/// aftertouch grab on any key mapped to the group fades every sounding hit in
/// that group, without affecting other groups.
#[test]
fn release_group_fades_every_hit_of_a_multi_key_pad_on_note_off_and_aftertouch() {
    use kontra_voice::Ahdsr;

    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    let fade_s = 0.05f64;
    let fade_frames = (fade_s * f64::from(RATE)).round() as usize;
    let long_frames = RATE * 2;

    // Pad A (release_group 0): keys 49 and 55, note-off fade over `fade_s`.
    let mut pad_a1 = Zone::new(
        region(&mut store, 0.4, u64::from(long_frames)).unwrap(),
        49,
        RATE,
    );
    pad_a1.keys = 49..=49;
    pad_a1.group = 0;
    pad_a1.set_release_group(Some(0));
    let mut pad_a2 = Zone::new(
        region(&mut store, 0.4, u64::from(long_frames)).unwrap(),
        55,
        RATE,
    );
    pad_a2.keys = 55..=55;
    pad_a2.group = 0;
    pad_a2.set_release_group(Some(0));

    // Pad B (release_group 1): keys 51 and 53, one-shot + poly-aftertouch grab.
    let mut pad_b1 = Zone::new(
        region(&mut store, 0.3, u64::from(long_frames)).unwrap(),
        51,
        RATE,
    );
    pad_b1.keys = 51..=51;
    pad_b1.group = 1;
    pad_b1.one_shot = true;
    pad_b1.pressure_stop = Some(0);
    pad_b1.set_release_group(Some(1));
    let mut pad_b2 = Zone::new(
        region(&mut store, 0.3, u64::from(long_frames)).unwrap(),
        53,
        RATE,
    );
    pad_b2.keys = 53..=53;
    pad_b2.group = 1;
    pad_b2.one_shot = true;
    pad_b2.pressure_stop = Some(0);
    pad_b2.set_release_group(Some(1));

    // Pad C (release_group 2): key 57, independent pad that must stay ringing.
    let mut pad_c = Zone::new(
        region(&mut store, 0.2, u64::from(long_frames)).unwrap(),
        57,
        RATE,
    );
    pad_c.keys = 57..=57;
    pad_c.group = 2;
    pad_c.one_shot = true;
    pad_c.pressure_stop = Some(0);
    pad_c.set_release_group(Some(2));

    let mut plan = Plan::new(vec![pad_a1, pad_a2, pad_b1, pad_b2, pad_c], 16);
    for g in &mut plan.groups {
        g.envelope = Ahdsr {
            release: fade_frames as u32,
            release_shape: 0.0,
            ..Ahdsr::GATE
        };
    }
    let mut e = engine(&store, plan);

    let render = |e: &mut Engine, events: &[Timed<Event>], frames: usize| -> Vec<f32> {
        let mut out = vec![[0.0; 2]; frames];
        e.process(&mut out, events);
        out.into_iter().map(|s| s[0]).collect()
    };

    // 1. Hit Pad A on key 49 and Pad C on key 57; send note-off on alias key 55.
    // Pad A must fade to silence while Pad C keeps sounding at 0.2.
    let held = render(&mut e, &[on(49, 1.0), on(57, 1.0)], 256);
    assert!(close(*held.last().unwrap(), 0.6), "A (0.4) + C (0.2)");
    let after = render(&mut e, &[off(55)], fade_frames * 2);
    assert!(
        after[fade_frames + 4..]
            .iter()
            .all(|&x| (x - 0.2).abs() < 1e-4),
        "note-off on alias key 55 must fade Pad A (0.4) leaving only Pad C (0.2), got {}",
        after.last().unwrap()
    );

    // 2. Hit Pad B on key 51; note-off leaves it ringing (one_shot);
    // poly-aftertouch on alias key 53 must fade Pad B leaving only Pad C (0.2).
    let held_bc = render(&mut e, &[on(51, 1.0)], 256);
    assert!(close(*held_bc.last().unwrap(), 0.5), "B (0.3) + C (0.2)");
    let still_bc = render(&mut e, &[off(51)], 256);
    assert!(
        close(*still_bc.last().unwrap(), 0.5),
        "Pad B ignores note-off"
    );
    let poly_at = Timed {
        at: SampleTime(0),
        body: Event::midi1(0xA0, 53, 64),
    };
    let after_grab = render(&mut e, &[poly_at], fade_frames * 2);
    assert!(
        after_grab[fade_frames + 4..]
            .iter()
            .all(|&x| (x - 0.2).abs() < 1e-4),
        "poly-AT on alias key 53 must fade Pad B (0.3) leaving only Pad C (0.2), got {}",
        after_grab.last().unwrap()
    );
}

mod core_engine {
    use std::sync::Arc;

    use crate::common::{
        RATE, cc_at as cc, first_sound, host, named_dc_region, off_at as off, on_at,
        render_blocks as render,
    };
    use kontra_engine::{Engine, Event, HostPattern, Plan, SampleTime, Timed, Zone};
    use kontra_stream::{Store, StoreConfig};
    use kontra_voice::Region;

    fn region(store: &mut Store, name: &str, frames: u64) -> std::io::Result<Region> {
        Ok(named_dc_region(store, name, 1.0, frames))
    }

    fn zone(region: Region, pan: f32) -> Zone {
        let mut z = Zone::new(region, 60, RATE);
        z.pan = pan;
        z
    }

    fn plan(zones: Vec<Zone>, voices: usize) -> Arc<Plan> {
        let mut plan = Plan {
            notes: 64,
            queue: 256,
            ..Plan::new(zones, voices)
        };
        for g in &mut plan.groups {
            g.envelope.release = 2_000;
        }
        Arc::new(plan)
    }

    fn on(at: u64, key: u8) -> Timed<Event> {
        on_at(at, key, 0.8)
    }

    #[test]
    fn output_is_identical_at_every_host_block_size() {
        let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
        let plan = plan(
            vec![zone(region(&mut store, "a", 20_000).unwrap(), 0.0)],
            16,
        );
        let events = [
            on(10, 60),
            on(333, 67),
            cc(400, 64, 127),
            off(500, 60),
            on(777, 71),
            off(901, 67),
            cc(1500, 64, 0),
        ];
        let reference = render(
            &mut Engine::new(plan.clone(), store.client(), RATE),
            &events,
            6000,
            128,
        );
        for block in [1, 32, 64, 97, 512, 1024] {
            let out = render(
                &mut Engine::new(plan.clone(), store.client(), RATE),
                &events,
                6000,
                block,
            );
            assert!(out == reference, "block {block} differs");
        }
    }

    #[test]
    fn every_layer_of_a_note_starts_on_the_notes_sample() {
        // Two mic layers, hard left and hard right: both channels must start on frame 77.
        let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
        let zones = vec![
            zone(region(&mut store, "close", 5000).unwrap(), -1.0),
            zone(region(&mut store, "room", 5000).unwrap(), 1.0),
        ];
        let mut engine = Engine::new(plan(zones, 8), store.client(), RATE);
        let out = render(&mut engine, &[on(77, 60)], 512, 64);
        assert_eq!(first_sound(&out, 0), Some(77));
        assert_eq!(first_sound(&out, 1), Some(77));
        assert_eq!(engine.active_voices(), 2);
    }

    #[test]
    fn the_pedal_holds_released_notes_until_it_lifts() {
        let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
        let mut z = zone(region(&mut store, "loop", 1000).unwrap(), 0.0);
        z.region.loops = Region::pack_loops([kontra_voice::Loop {
            start: 0,
            end: 1000,
            crossfade: 0,
            ..Default::default()
        }]);
        let mut engine = Engine::new(plan(vec![z], 8), store.client(), RATE);
        render(
            &mut engine,
            &[cc(0, 64, 127), on(1, 60), off(100, 60)],
            4096,
            128,
        );
        assert_eq!(engine.active_voices(), 1, "held by the pedal");
        render(&mut engine, &[cc(4096, 64, 0)], 8192, 128);
        assert_eq!(engine.active_voices(), 0, "released when the pedal lifts");
    }

    #[test]
    fn a_pedal_holds_only_the_notes_of_its_own_port_and_channel() {
        // Kontakt 8, Omni instrument (oracle, 2026-11-14): a pedal on B1, or
        // on A2, holds no A1 note.
        let pedal = |port: u32, channel: u8| {
            let Event::Ump([word, rest]) = Event::midi1(0xB0 | channel, 64, 127) else {
                panic!("a MIDI 1.0 packet");
            };
            Timed {
                at: SampleTime(0),
                body: Event::Ump([word | port << 24, rest]),
            }
        };
        for (port, channel, held) in [(0, 0, 1), (1, 0, 0), (0, 1, 0)] {
            let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
            let mut z = zone(region(&mut store, "loop", 1000).unwrap(), 0.0);
            z.region.loops = Region::pack_loops([kontra_voice::Loop {
                start: 0,
                end: 1000,
                crossfade: 0,
                ..Default::default()
            }]);
            let mut engine = Engine::new(plan(vec![z], 8), store.client(), RATE);
            render(
                &mut engine,
                &[pedal(port, channel), on(1, 60), off(100, 60)],
                4096,
                128,
            );
            assert_eq!(
                engine.active_voices(),
                held,
                "pedal on port {port} channel {channel}"
            );
        }
    }

    #[test]
    fn a_script_owned_pedal_does_not_hold_released_notes() {
        let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
        let mut z = zone(region(&mut store, "loop", 1000).unwrap(), 0.0);
        z.region.loops = Region::pack_loops([kontra_voice::Loop {
            start: 0,
            end: 1000,
            crossfade: 0,
            ..Default::default()
        }]);
        let mut p = (*plan(vec![z], 8)).clone();
        p.sustain_pedal = kontra_engine::SustainPedal::ToScripts;
        let mut engine = Engine::new(Arc::new(p), store.client(), RATE);
        render(
            &mut engine,
            &[cc(0, 64, 127), on(1, 60), off(100, 60)],
            4096,
            128,
        );
        assert_eq!(engine.active_voices(), 0, "the script owns the pedal");
    }

    #[test]
    fn a_released_note_ends_and_is_reported() {
        let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
        let mut engine = Engine::new(
            plan(vec![zone(region(&mut store, "a", 48_000).unwrap(), 0.0)], 8),
            store.client(),
            RATE,
        );
        render(&mut engine, &[on(0, 60), off(64, 60)], 128, 128);
        let mut ended = Vec::new();
        for _ in 0..200 {
            engine.process(&mut [[0.0; 2]; 128], &[]);
            ended.extend_from_slice(engine.ended());
        }
        assert_eq!(ended, vec![host(60)]);
    }

    #[test]
    fn a_note_off_among_controllers_in_one_block_still_releases_the_note() {
        // Controllers at the note-off's own sample and either side of it, all
        // in the block that carries it: the note must still end.
        let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
        let mut engine = Engine::new(
            plan(
                vec![zone(region(&mut store, "a", 480_000).unwrap(), 0.0)],
                8,
            ),
            store.client(),
            RATE,
        );
        let events = [
            on(0, 60),
            cc(599, 1, 64),
            cc(600, 11, 100),
            off(600, 60),
            cc(600, 7, 90),
            cc(601, 74, 20),
        ];
        render(&mut engine, &events, 1024, 1024);
        let mut ended = Vec::new();
        for _ in 0..400 {
            engine.process(&mut [[0.0; 2]; 128], &[]);
            ended.extend_from_slice(engine.ended());
        }
        assert_eq!(engine.active_voices(), 0);
        assert_eq!(ended, vec![host(60)]);
    }

    #[test]
    fn a_full_pool_fades_the_oldest_voice_and_counts_it() {
        let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
        let mut engine = Engine::new(
            plan(vec![zone(region(&mut store, "a", 48_000).unwrap(), 0.0)], 2),
            store.client(),
            RATE,
        );
        render(&mut engine, &[on(0, 60), on(10, 62), on(20, 64)], 128, 128);
        assert_eq!(engine.playing_voices(), 2);
        assert_eq!(
            engine.active_voices(),
            3,
            "the stolen voice fades out, no click"
        );
        render(&mut engine, &[], 1024, 128);
        assert_eq!(engine.active_voices(), 2);
        assert_eq!(engine.stats().voices_stolen, 1);
    }

    #[test]
    fn a_plan_that_steals_whole_groups_fades_a_notes_every_voice_in_the_group() {
        // A note sounds two zones of one group: the third voice steals both of the
        // oldest note's, not half of it.
        let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
        let a = region(&mut store, "a", 48_000).unwrap();
        let b = region(&mut store, "b", 48_000).unwrap();
        for (whole, stolen, playing) in [(false, 1, 3), (true, 2, 2)] {
            let mut p =
                Arc::unwrap_or_clone(plan(vec![zone(a.clone(), 0.0), zone(b.clone(), 0.0)], 3));
            p.steal_whole_groups = whole;
            let mut engine = Engine::new(Arc::new(p), store.client(), RATE);
            render(&mut engine, &[on(0, 60), on(10, 62)], 128, 128);
            let stats = engine.stats();
            assert_eq!(
                (stats.voices_stolen, engine.playing_voices()),
                (stolen, playing),
                "whole {whole}"
            );
        }
    }

    #[test]
    fn a_zone_outside_the_velocity_range_is_silent() {
        let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
        let mut z = zone(region(&mut store, "soft", 1000).unwrap(), 0.0);
        z.velocities = 1..=40;
        let mut engine = Engine::new(plan(vec![z], 4), store.client(), RATE);
        let out = render(&mut engine, &[on(0, 60)], 256, 128);
        assert_eq!(first_sound(&out, 0), None);
    }

    /// 512 MIDI events in one block at production sizes (128 notes): 256 short
    /// notes over 64 voices. None is refused; only the voice limit steals.
    #[test]
    fn a_burst_of_512_events_in_one_block_loses_no_note() {
        let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
        let mut plan = Plan::new(
            vec![zone(region(&mut store, "a", 48_000).unwrap(), 0.0)],
            64,
        );
        for g in &mut plan.groups {
            g.envelope.release = 200_000;
        }
        let mut engine = Engine::new(Arc::new(plan), store.client(), RATE);
        let events: Vec<_> = (0..256u64)
            .flat_map(|n| {
                [
                    on(2 * n, 36 + (n % 64) as u8),
                    off(2 * n + 1, 36 + (n % 64) as u8),
                ]
            })
            .collect();
        render(&mut engine, &events, 512, 512);
        let stats = engine.stats();
        assert_eq!(
            (stats.notes_refused, stats.events_refused),
            (0, 0),
            "{stats:?}"
        );
        // Only the voice limit steals; a burst stealing more than the limit within
        // one fade ends some fades early (voices_cut), never a note owed a voice.
        assert_eq!(stats.voices_stolen, 256 - 64, "{stats:?}");
        assert_eq!(engine.playing_voices(), 64);
    }

    /// An instrument allowing 512 voices holds 300 keys at once: the note
    /// table grows with the voice limit, so none is refused or stolen.
    #[test]
    fn the_note_table_follows_the_instruments_voice_limit() {
        let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
        let plan = Plan::new(
            vec![zone(region(&mut store, "a", 48_000).unwrap(), 0.0)],
            512,
        );
        let mut engine = Engine::new(Arc::new(plan), store.client(), RATE);
        // 300 held notes over 16 channels; none is released.
        let events: Vec<_> = (0..300u64)
            .map(|n| {
                let mut e = on(n, 30 + (n % 60) as u8);
                if let Event::NoteOn { note, .. } = &mut e.body {
                    note.channel = (n / 60) as u8;
                }
                e
            })
            .collect();
        render(&mut engine, &events, 512, 512);
        let stats = engine.stats();
        assert_eq!(
            (stats.notes_refused, stats.voices_stolen),
            (0, 0),
            "{stats:?}"
        );
        assert_eq!(engine.playing_voices(), 300);
    }

    /// The cost gate, as ratios so any machine can hold it: a settled idle block
    /// (its notes and its effect's tail long gone) costs a fraction of a block
    /// with one voice, and sixteen voices cost no more than sixteen times one.
    /// Something running every block regardless of sound, or per-voice work
    /// growing with the voice count, fails it.
    #[test]
    fn idle_costs_a_fraction_of_a_voice_and_voices_add_up_linearly() {
        use std::time::{Duration, Instant};
        const BLOCK: usize = 512;
        let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
        let diagonal = |g| [[g, 0.0], [0.0, g]];
        let chorus = kontra_engine::ir::Effect {
            kind: kontra_engine::ir::EffectKind::Delay(kontra_engine::ir::Delay {
                direct: 0.0,
                time: kontra_engine::ir::DelayTime::Ms(15.0),
                depth_ms: 5.0,
                second_head: true,
                input: diagonal(1.0),
                feedback: diagonal(0.3),
                output: diagonal(1.0),
                damping_hz: 8_000.0,
                low_cut_hz: 0.0,
                steep_low_cut: false,
                body: std::borrow::Cow::Borrowed(&[]),
                triangle_s: None,
                shape: std::borrow::Cow::Borrowed(&[]),
                noise: [0.0; 2],
                high_shelf: None,
                spread_ms: 1.0,
                rate: kontra_engine::ir::Rate::Hz(0.9),
                phase: 0.25,
            }),
            bypass: false,
            output: 1.0,
            dry: 1.0,
        };
        let frames = 4 * u64::from(RATE);
        let mut plan = Plan {
            notes: 64,
            queue: 256,
            ..Plan::new(
                vec![zone(region(&mut store, "a", frames).unwrap(), 0.0)],
                32,
            )
        };
        plan.main = vec![Some(chorus)];
        let mut e = Engine::new(Arc::new(plan), store.client(), RATE);
        let mut out = vec![[0.0; 2]; BLOCK];
        // The median of `n` blocks, the first with `events` at now.
        let mut median = |e: &mut Engine, events: &[(bool, u8)], n: usize| {
            let at = e.now().0;
            let events: Vec<_> = (events.iter())
                .map(|&(down, key)| if down { on(at, key) } else { off(at, key) })
                .collect();
            e.process(&mut out, &events);
            let mut times: Vec<Duration> = (0..n)
                .map(|_| {
                    let t = Instant::now();
                    e.process(&mut out, &[]);
                    t.elapsed()
                })
                .collect();
            times.sort_unstable();
            times[n / 2]
        };
        let keys: Vec<u8> = (48..64).collect();
        let one = median(&mut e, &[(true, 60)], 80);
        // Released, then six seconds for the release and the chorus to fall silent.
        median(&mut e, &[(false, 60)], 6 * RATE as usize / BLOCK);
        let idle = median(&mut e, &[], 80);
        let downs: Vec<_> = keys.iter().map(|&k| (true, k)).collect();
        let sixteen = median(&mut e, &downs, 80);
        assert_eq!(e.active_voices(), 16);
        eprintln!("idle {idle:?}, one voice {one:?}, sixteen {sixteen:?}");
        assert!(idle * 4 < one, "idle {idle:?} vs one voice {one:?}");
        assert!(sixteen < one * 16, "sixteen {sixteen:?} vs one {one:?}");
    }

    /// A per-note expression reaches its own voice only: of two held notes,
    /// the one tuned up an octave reads its sample twice as fast; the other
    /// keeps its pace. As MPE's member-channel bend and pressure do, by note.
    #[test]
    fn a_note_expression_tunes_only_its_own_voice() {
        use kontra_events::NoteExpression;
        let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
        let frames = 4 * u64::from(RATE);
        let mut zones = Vec::new();
        for (name, key) in [("low", 60u8), ("high", 64u8)] {
            let mut z = zone(region(&mut store, name, frames).unwrap(), 0.0);
            z.keys = key..=key;
            z.root = key;
            zones.push(z);
        }
        let mut engine = Engine::new(plan(zones, 8), store.client(), RATE);
        // Positions per zone after `events` and 0.1 s.
        let step = (RATE / 10) as usize;
        let mut at = 0u64;
        let mut run = |engine: &mut Engine, events: &[Timed<Event>]| {
            let shifted: Vec<_> = events
                .iter()
                .map(|e| Timed {
                    at: SampleTime(at),
                    body: e.body,
                })
                .collect();
            let mut out = vec![[0.0; 2]; step];
            for (i, chunk) in out.chunks_mut(512).enumerate() {
                let input: Vec<_> = shifted.iter().copied().filter(|_| i == 0).collect();
                engine.process(chunk, &input);
            }
            at += step as u64;
            let mut pos = [0.0f64; 2];
            for (zone, position, _) in engine.voices() {
                if let Some(p) = pos.get_mut(zone) {
                    *p = position;
                }
            }
            pos
        };
        let a = run(&mut engine, &[on(0, 60), on(0, 64)]);
        let b = run(&mut engine, &[]);
        let tune = Timed {
            at: SampleTime(0),
            body: Event::Expression(
                HostPattern {
                    port: 0,
                    channel: 0,
                    key: 60,
                    id: -1,
                    clap: true,
                },
                NoteExpression::Tune(12.0),
            ),
        };
        let c = run(&mut engine, &[tune]);
        let d = run(&mut engine, &[]);
        let pace = |x: [f64; 2], y: [f64; 2], n: usize| y[n] - x[n];
        let (low, high) = (pace(c, d, 0) / pace(a, b, 0), pace(c, d, 1) / pace(a, b, 1));
        assert!((low - 2.0).abs() < 0.05, "the tuned note's pace {low}");
        assert!((high - 1.0).abs() < 0.01, "the other note's pace {high}");
    }
}

mod playability {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::time::Duration;

    use crate::common::{FMT, RATE, off_at as off, on_at as on_v};
    use kontra_engine::{Engine, Event, HostPattern, Plan, SampleTime, Timed, Zone};
    use kontra_stream::{BlobKey, Source, Store, StoreConfig};
    use kontra_voice::Region;

    const BLOCK: usize = 512;
    const VOICES: usize = 8;
    const FRAMES: u64 = 4 * RATE as u64;

    fn on(at: u64, key: u8) -> Timed<Event> {
        on_v(at, key, 1.0)
    }

    /// A disk that answers only while its gate is open.
    struct Gated(Arc<AtomicBool>);

    impl Source for Gated {
        fn read(&self, first: u64, out: &mut [u8]) -> std::io::Result<()> {
            while !self.0.load(Ordering::Acquire) {
                std::thread::sleep(Duration::from_millis(1));
            }
            for (n, frame) in out.as_chunks_mut::<4>().0.iter_mut().enumerate() {
                frame.copy_from_slice(&value(first + n as u64).to_le_bytes());
            }
            Ok(())
        }
    }

    /// Opens the gate when dropped, so a failing test never leaves the store's
    /// readers waiting on it.
    struct Opens(Arc<AtomicBool>);

    impl Drop for Opens {
        fn drop(&mut self) {
            self.0.store(true, Ordering::Release);
        }
    }

    /// Every sample's frame `n`: noise-like, never zero.
    fn value(n: u64) -> f32 {
        0.25 + 0.25 * ((n * 7919 % 101) as f32 / 101.0)
    }

    /// A zone on `key` alone, at the engine's rate with its root on the key:
    /// its cursor moves one frame a frame, so it says when its note started.
    fn zone(
        store: &mut Store,
        gate: &Arc<AtomicBool>,
        key: u8,
        pan: f32,
        cold: bool,
    ) -> std::io::Result<Zone> {
        let file = format!("{}{key}", if cold { "cold" } else { "warm" });
        let pin = if cold { 0..0 } else { 0..FRAMES };
        if !cold {
            gate.store(true, Ordering::Release);
        }
        let sample = store.load(
            &BlobKey {
                file: file.into(),
                offset: 0,
                fmt: FMT,
            },
            Arc::new(Gated(Arc::clone(gate))),
            FRAMES,
            std::slice::from_ref(&pin),
        )?;
        gate.store(false, Ordering::Release);
        let region = Region {
            mix: None,
            table: None,
            sample,
            start: 0,
            end: FRAMES,
            loops: Default::default(),
            reverse: false,
        };
        Ok(Zone {
            keys: key..=key,
            pan,
            ..Zone::new(region, key, RATE)
        })
    }

    /// one of its key's note-ons as the block end is.
    fn play(
        engine: &mut Engine,
        events: &[Timed<Event>],
        from: u64,
        to: u64,
        mut after: impl FnMut(&Engine),
    ) -> Vec<[f32; 2]> {
        let mut out = Vec::new();
        let mut block = [[0.0; 2]; BLOCK];
        let mut at = from;
        while at < to {
            let end = at + BLOCK as u64;
            let input: Vec<_> = (events.iter().copied())
                .filter(|e| (at..end).contains(&e.at.0))
                .collect();
            engine.process(&mut block, &input);
            for v in engine.inspect_voices() {
                let key = key(v.zone);
                let started = (events.iter())
                    .filter(|e| matches!(e.body, Event::NoteOn { note, .. } if note.key == key))
                    .any(|e| (end - e.at.0) as f64 == v.position);
                assert!(
                    started,
                    "a voice on key {key} at {} frames by {end}: no note-on that far back",
                    v.position
                );
            }
            after(engine);
            out.extend_from_slice(&block);
            at = end;
        }
        out
    }

    // An unrelated group cap forces the exhaustive path before each layer
    // without changing the selected voices or their policy.
    fn layered(
        store: &Store,
        base: &Zone,
        layers: usize,
        limit: usize,
        steal: kontra_ir::Steal,
        release: bool,
        exhaustive: bool,
    ) -> Engine {
        let zones = (0..layers)
            .map(|i| {
                let mut z = base.clone();
                z.keys = 0..=127;
                z.gain = 0.1 * (1 + i % 5) as f32;
                z
            })
            .collect();
        let mut plan = Plan::new(zones, limit);
        plan.steal.steal = steal;
        plan.steal.release = release;
        plan.steal.prefer_released = true;
        plan.steal_whole_groups = false;
        for group in &mut plan.groups {
            group.envelope.release = 2_000;
        }
        if exhaustive {
            plan.polyphony.push((u32::MAX, 1));
        }
        Engine::new(Arc::new(plan), store.client(), RATE)
    }

    #[test]
    fn layered_steals_match_exhaustive_search_including_fade_cuts() {
        use kontra_ir::Steal::*;
        let gate = Arc::new(AtomicBool::new(true));
        let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
        let _opens = Opens(Arc::clone(&gate));
        let base = zone(&mut store, &gate, 60, 0.0, false).unwrap();
        for policy in [Oldest, Newest, Highest, Lowest, Quietest] {
            for release in [false, true] {
                let make = |slow| layered(&store, &base, 7, 11, policy, release, slow);
                let (mut fast, mut slow) = (make(false), make(true));
                for (block, key) in [60, 40, 61, 60, 90, 50, 41, 72].into_iter().enumerate() {
                    let at = block as u64 * 8;
                    let events = [off(at, 60), on(at, key)];
                    let render = |e: &mut Engine| {
                        let mut out = [[0.0; 2]; 8];
                        e.process(&mut out, &events);
                        let voices = e
                            .inspect_voices()
                            .map(|v| (v.zone, v.id, v.position, v.fading, v.released))
                            .collect::<Vec<_>>();
                        (out, voices, e.stats().voices_stolen, e.stats().voices_cut)
                    };
                    assert_eq!(
                        render(&mut fast),
                        render(&mut slow),
                        "{policy:?} {release} {block}"
                    );
                }
                assert!(fast.stats().voices_cut > 0);
            }
        }
    }

    #[test]
    #[ignore = "release slot allocation benchmark"]
    fn layered_slot_cost() {
        let gate = Arc::new(AtomicBool::new(true));
        let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
        let _opens = Opens(Arc::clone(&gate));
        let base = zone(&mut store, &gate, 60, 0.0, false).unwrap();
        for slow in [true, false, false, true] {
            let mut engine = layered(
                &store,
                &base,
                256,
                512,
                kontra_ir::Steal::Quietest,
                false,
                slow,
            );
            engine.dispatch_ns = Some([0; 5]);
            let mut costs = Vec::new();
            for block in 0..36 {
                engine.process(&mut [[0.0; 2]; 8], &[on(block * 8, 60)]);
                if block >= 4 {
                    costs.push(engine.dispatch_ns.unwrap()[3]);
                }
            }
            costs.sort_unstable();
            assert!(engine.stats().voices_cut > 0);
            eprintln!(
                "exhaustive={slow} median slot ns per 256 layers {}",
                costs.get(16).unwrap()
            );
        }
    }

    /// Zone `n`'s key: 60 warm and cold, 48 cold keys around it, then 90
    /// for the repeats.
    fn key(n: usize) -> u8 {
        match n {
            0 | 1 => 60,
            50.. => 90,
            n => 34 + n as u8 + u8::from(n >= 26),
        }
    }

    #[test]
    fn a_cold_instrument_under_dense_input_starts_every_note_on_its_frame() {
        let gate = Arc::new(AtomicBool::new(false));
        let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
        let _opens = Opens(Arc::clone(&gate));
        // Key 60 twice: hard left in memory, hard right on the slow disk.
        let zones = (0..51)
            .map(|n| {
                zone(
                    &mut store,
                    &gate,
                    key(n),
                    if n == 0 { -1.0 } else { 1.0 },
                    n > 0,
                )
            })
            .collect::<std::io::Result<_>>()
            .unwrap();
        let mut plan = Plan::new(zones, VOICES);
        for g in &mut plan.groups {
            g.mods.clear();
            g.envelope.release = 2_000;
        }
        // Just loaded: the first block already plays, mid-block.
        let mut engine = Engine::new(Arc::new(plan), store.client(), RATE);

        // 1. A note with no data yet, then the disk catches up.
        let first = [on(77, 60), off(20_000, 60)];
        let closed = play(&mut engine, &first, 0, 5 * BLOCK as u64, |_| {});
        let missing = engine.stats().missing_frames;
        assert!(missing > 0, "the cold layer had data at once");
        assert!(closed.iter().all(|f| f[1] == 0.0), "the cold layer sounded");
        assert_eq!(closed.iter().position(|f| f[0] != 0.0), Some(77));
        gate.store(true, Ordering::Release);
        let start = 94 * BLOCK as u64;
        let open = play(&mut engine, &first, 5 * BLOCK as u64, start, |_| {
            assert!(store.client().settle(Duration::from_secs(5)));
        });
        let arrived = open
            .iter()
            .position(|f| f[1] != 0.0)
            .expect("data never came");
        // In place, not late: deferred DFD arrival applies a ~3 ms (144-frame @ 48 kHz)
        // micro-declick fade-in, then matches the warm layer frame-for-frame.
        let fade_done = (arrived + 160).min(open.len());
        let mut prev_ratio = 0.0f32;
        for (n, f) in open.iter().enumerate().take(fade_done).skip(arrived) {
            if f[0].abs() > 1e-3 {
                let ratio = f[1] / f[0];
                assert!(
                    (-1e-4..=1.001).contains(&ratio) && ratio >= prev_ratio - 1e-3,
                    "frame {n}: non-monotonic declick fade-in ratio {ratio} (prev {prev_ratio}, warm={}, late={})",
                    f[0],
                    f[1]
                );
                prev_ratio = ratio.max(prev_ratio);
            }
        }
        for (n, f) in open.iter().enumerate().skip(fade_done) {
            assert!(
                (f[0] - f[1]).abs() < 1e-6,
                "frame {n}: late data played {} where the note is at {}",
                f[1],
                f[0]
            );
        }
        assert_eq!(engine.active_voices(), 0);

        // 2. The disk stalls again: 48 held notes on fresh keys in chords of
        // six, MIDI-staggered at odd frames, then 24 repeats of one key.
        gate.store(false, Ordering::Release);
        let mut dense = Vec::new();
        for chord in 0..8u64 {
            let at = start + chord * 1_537 + chord * 37 % 511;
            for n in 0..6u64 {
                dense.push(on(at + n * 3, key((2 + chord * 6 + n) as usize)));
            }
        }
        for n in 0..24u64 {
            dense.push(on(start + 14_000 + n * 613, 90));
        }
        let end = start + 14_000 + 24 * 613 + 4 * BLOCK as u64;
        let mut peak = 0;
        play(&mut engine, &dense, start, end, |e| {
            peak = peak.max(e.playing_voices());
        });
        gate.store(true, Ordering::Release);
        let stats = engine.stats();
        eprintln!(
            "playability: {} notes at a limit of {VOICES}: peak {peak} playing, {} stolen, {} cut, \
         {} refused, {} events refused, {} frames missing",
            dense.len(),
            stats.voices_stolen,
            stats.voices_cut,
            stats.notes_refused,
            stats.events_refused,
            stats.missing_frames - missing,
        );
        assert_eq!(peak, VOICES);
        assert_eq!(stats.voices_stolen as usize, dense.len() - VOICES);
        // Every stolen voice fades out: none is cut (a click).
        assert_eq!(stats.voices_cut, 0);
        assert_eq!((stats.notes_refused, stats.events_refused), (0, 0));
        assert!(stats.missing_frames > missing);
    }

    /// A chord as wide as the voice limit on a full pool steals every voice at
    /// once; each stolen voice fades out in a spare slot, audible to the end of
    /// its fade, never cut. Only more than the limit fading at once cuts.
    #[test]
    fn a_full_limit_chord_fades_every_stolen_voice() {
        let gate = Arc::new(AtomicBool::new(true));
        let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
        let chord = |base: u8| (base..base + VOICES as u8).collect::<Vec<_>>();
        // Chord one hard left, two hard right, three left again.
        let (one, two, three) = (chord(40), chord(60), chord(80));
        let zones = (one.iter().chain(&two).chain(&three))
            .map(|&k| {
                zone(
                    &mut store,
                    &gate,
                    k,
                    if (60..80).contains(&k) { 1.0 } else { -1.0 },
                    false,
                )
            })
            .collect::<std::io::Result<_>>()
            .unwrap();
        let mut plan = Plan::new(zones, VOICES);
        for g in &mut plan.groups {
            g.mods.clear();
            g.envelope.release = 2_000;
        }
        let plan = Arc::new(plan);
        let mut engine = Engine::new(Arc::clone(&plan), store.client(), RATE);
        let (at_two, at_three) = (1_000u64, 3_000u64);
        let fade = u64::from(RATE) / 100;
        let mut events: Vec<_> = one.iter().map(|&k| on(0, k)).collect();
        events.extend(two.iter().map(|&k| on(at_two, k)));
        let out = render(&mut engine, &events, 0, 2 * BLOCK as u64 + at_two);
        let stats = engine.stats();
        assert_eq!((stats.voices_stolen, stats.voices_cut), (VOICES as u64, 0));
        // The first chord sounds on through its fade, then is gone.
        let left = |n: u64| out[n as usize][0];
        assert!(
            (at_two..at_two + fade - 1).all(|n| left(n) != 0.0),
            "a stolen voice went silent early"
        );
        assert!((at_two + fade + 1..out.len() as u64).all(|n| left(n) == 0.0));
        assert!(out[at_two as usize..].iter().all(|f| f[1] != 0.0));

        // A third full chord inside the first's fade: twice the limit would
        // fade at once. The pool's one extra slot takes the first steal; each
        // later one cuts the oldest fading voice.
        let mut engine = Engine::new(plan, store.client(), RATE);
        events.extend(three.iter().map(|&k| on(at_two + fade / 2, k)));
        render(&mut engine, &events, 0, at_three);
        let stats = engine.stats();
        assert_eq!(stats.voices_stolen, 2 * VOICES as u64);
        assert_eq!(stats.voices_cut, VOICES as u64 - 1);
    }

    /// Chokes and steals fade in the same spare slots: half a full chord
    /// choked while the next chord steals the other half is a full limit of
    /// fades, none cut, the choked voices audible to the end of their fade.
    /// A further full chord inside those fades is past the bound and cuts.
    #[test]
    fn chokes_and_steals_share_the_fade_slots() {
        let gate = Arc::new(AtomicBool::new(true));
        let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
        let chord = |base: u8| (base..base + VOICES as u8).collect::<Vec<_>>();
        let (one, two, three) = (chord(40), chord(60), chord(80));
        let zones = (one.iter().chain(&two).chain(&three))
            .map(|&k| zone(&mut store, &gate, k, if k < 44 { -1.0 } else { 1.0 }, false))
            .collect::<std::io::Result<_>>()
            .unwrap();
        let mut plan = Plan::new(zones, VOICES);
        for g in &mut plan.groups {
            g.mods.clear();
            g.envelope.release = 2_000;
        }
        let plan = Arc::new(plan);
        let at = 1_000u64;
        let fade = u64::from(RATE) / 100;
        let choke = |key: u8| Timed {
            at: SampleTime(at),
            body: Event::Choke(HostPattern {
                port: 0,
                channel: 0,
                key: i32::from(key),
                id: -1,
                clap: true,
            }),
        };
        // Keys 40..44 (hard left) are choked; the rest are stolen.
        let mut events: Vec<_> = one.iter().map(|&k| on(0, k)).collect();
        events.extend(one.iter().take(VOICES / 2).map(|&k| choke(k)));
        events.extend(two.iter().map(|&k| on(at, k)));
        let mut engine = Engine::new(Arc::clone(&plan), store.client(), RATE);
        let out = render(&mut engine, &events, 0, 2 * BLOCK as u64 + at);
        let stats = engine.stats();
        assert_eq!(
            (stats.voices_stolen, stats.voices_cut),
            (VOICES as u64 / 2, 0)
        );
        let left = |n: u64| out[n as usize][0];
        assert!(
            (at..at + fade - 1).all(|n| left(n) != 0.0),
            "a choked voice went silent early"
        );
        assert!((at + fade + 1..out.len() as u64).all(|n| left(n) == 0.0));

        // A third full chord inside those fades: the limit fading already, then
        // as many again. The pool's one extra slot takes the first steal.
        events.extend(three.iter().map(|&k| on(at + fade / 2, k)));
        let mut engine = Engine::new(plan, store.client(), RATE);
        render(&mut engine, &events, 0, 3 * at);
        let stats = engine.stats();
        assert_eq!(stats.voices_stolen, VOICES as u64 / 2 + VOICES as u64);
        assert_eq!(stats.voices_cut, VOICES as u64 - 1);
    }

    /// Renders frames `from..to` in host blocks with the events in each.
    fn render(engine: &mut Engine, events: &[Timed<Event>], from: u64, to: u64) -> Vec<[f32; 2]> {
        let mut out = Vec::new();
        let mut block = [[0.0; 2]; BLOCK];
        let mut at = from;
        while at < to {
            let end = at + BLOCK as u64;
            let input: Vec<_> = (events.iter().copied())
                .filter(|e| (at..end).contains(&e.at.0))
                .collect();
            engine.process(&mut block, &input);
            out.extend_from_slice(&block);
            at = end;
        }
        out
    }
}

mod sd3_laws {
    use std::f32::consts::TAU;
    use std::sync::Arc;

    use crate::common::{
        RATE, cc_ch as cc_ev, channel_at as channel_at_ev, make_sample, on_ch,
        poly_at as poly_at_ev, rms as rms_energy,
    };
    use kontra_behaviour::sd3::{HatConfig, HatCurve};
    use kontra_engine::{
        Atom, Engine, Event, Group, HostNote, NoteRelay, Plan, Region, SampleTime, Timed, Zone,
    };
    use kontra_ir::{self as ir, Join};
    use kontra_stream::{Store, StoreConfig};

    fn note_on_ev(at: u64, channel: u8, key: u8) -> Timed<Event> {
        on_ch(at, channel, key, 1.0)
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
        let dc_post: f32 =
            out[1088..].iter().map(|s| s[0]).sum::<f32>() / (out.len() - 1088) as f32;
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

    #[test]
    fn cc_relay_edge_triggers_honors_initial_and_skips_normal_notes() {
        let mut store = Store::new(StoreConfig::DEFAULT).expect("store");
        let note_sample = make_sample(&mut store, "note", 2400, |_| 0.25);
        let ped_on_1 = make_sample(&mut store, "ped_on_1", 2400, |_| 0.6);
        let ped_on_2 = make_sample(&mut store, "ped_on_2", 2400, |_| 0.9);
        let ped_off = make_sample(&mut store, "ped_off", 2400, |_| -0.5);

        let make_z = |group: u32, sample, one_shot: bool| {
            let mut z = Zone::new(
                Region {
                    sample,
                    start: 0,
                    end: 2400,
                    loops: None,
                    mix: None,
                    table: None,
                    reverse: false,
                },
                60,
                RATE,
            );
            z.group = group;
            z.keys = 60..=60;
            z.one_shot = one_shot;
            z
        };
        let z_note = make_z(0, note_sample, false);
        let mut z_on1 = make_z(1, ped_on_1, true);
        z_on1.start = vec![(
            ir::Join::And,
            Atom::RoundRobin(kontra_engine::RoundRobin {
                counter: kontra_engine::RrCounter::Key,
                position: 0,
                length: 2,
                random: false,
                no_repeat: false,
                release_redraws: false,
            }),
        )];
        let mut z_on2 = make_z(2, ped_on_2, true);
        z_on2.start = vec![(
            ir::Join::And,
            Atom::RoundRobin(kontra_engine::RoundRobin {
                counter: kontra_engine::RrCounter::Key,
                position: 1,
                length: 2,
                random: false,
                no_repeat: false,
                release_redraws: false,
            }),
        )];
        let z_off = make_z(3, ped_off, true);

        let mut plan = Plan::new(vec![z_note, z_on1, z_on2, z_off], 16);
        let base_group = plan.groups[0].clone();
        while plan.groups.len() < 4 {
            plan.groups.push(base_group.clone());
        }
        for g in &mut plan.groups {
            g.mods.clear();
        }
        plan.relays = vec![
            NoteRelay {
                source_key: 60,
                on: ir::RelayOn::Cc {
                    cc: 64,
                    low: 65,
                    high: 127,
                    initial: Some(0),
                    group: Some(1),
                },
                target_key: 60,
                velocity: Some(127),
                velocity_scale: None,
            },
            NoteRelay {
                source_key: 60,
                on: ir::RelayOn::Cc {
                    cc: 64,
                    low: 65,
                    high: 127,
                    initial: Some(0),
                    group: Some(2),
                },
                target_key: 60,
                velocity: Some(127),
                velocity_scale: None,
            },
            NoteRelay {
                source_key: 60,
                on: ir::RelayOn::Cc {
                    cc: 64,
                    low: 0,
                    high: 64,
                    initial: Some(0),
                    group: Some(3),
                },
                target_key: 60,
                velocity: Some(127),
                velocity_scale: None,
            },
        ];

        let cc_ev = |at: u64, cc: u8, val: u8| Timed {
            at: SampleTime(at),
            body: Event::Ump([
                (0x2 << 28) | (0xB0 << 16) | (u32::from(cc) << 8) | u32::from(val),
                0,
            ]),
        };

        let mut eng = Engine::new(Arc::new(plan), store.client(), RATE);

        // 1. Repeated CC64=0 at startup does NOT fire pedal-off (initial=0 is already in 0..=64).
        let mut out = vec![[0.0f32; 2]; 512];
        eng.process(&mut out, &[cc_ev(0, 64, 0)]);
        assert!(
            out.iter().all(|f| f[0].abs() < 1e-6),
            "initial CC64=0 inside 0..=64 must not trigger on repeated 0"
        );

        // 2. Normal note-on on key 60 plays ONLY group 0 (0.25), NOT pedal-on/off groups!
        let mut out_note = vec![[0.0f32; 2]; 512];
        eng.process(&mut out_note, &[note_on_ev(0, 0, 60)]);
        assert!(
            (out_note[256][0] - 0.25).abs() < 0.05,
            "normal note 60 must play only group 0 (~0.25), got {}",
            out_note[256][0]
        );
        // Settle normal note.
        let mut settle = vec![[0.0f32; 2]; 4096];
        eng.process(
            &mut settle,
            &[Timed {
                at: SampleTime(0),
                body: Event::NoteOff(kontra_engine::HostPattern {
                    port: 0,
                    channel: 0,
                    key: 60,
                    id: -1,
                    clap: true,
                }),
            }],
        );

        // 3. CC64=127 enters 65..=127 -> fires ONLY RR group 1 (~0.6, not both RR groups!).
        let mut out_on1 = vec![[0.0f32; 2]; 512];
        eng.process(&mut out_on1, &[cc_ev(0, 64, 127)]);
        assert!(
            (out_on1[256][0] - 0.6).abs() < 0.08,
            "first CC64=127 must play only RR1 (~0.6), got {}",
            out_on1[256][0]
        );
        let mut drain = vec![[0.0f32; 2]; 4096];
        eng.process(&mut drain, &[]);

        // 4. Repeated CC64=127 stays inside 65..=127 -> does NOT re-trigger.
        let mut out_rep = vec![[0.0f32; 2]; 512];
        eng.process(&mut out_rep, &[cc_ev(0, 64, 127)]);
        assert!(
            out_rep.iter().all(|f| f[0].abs() < 1e-6),
            "repeated CC64=127 must not re-trigger"
        );

        // 5. CC64=0 enters 0..=64 -> fires pedal-off (~-0.5).
        let mut out_off = vec![[0.0f32; 2]; 512];
        eng.process(&mut out_off, &[cc_ev(0, 64, 0)]);
        assert!(
            (out_off[256][0] - (-0.5)).abs() < 0.08,
            "CC64=0 must fire pedal-off (~-0.5), got {}",
            out_off[256][0]
        );
        eng.process(&mut drain, &[]);

        // 6. Second CC64=127 steps RR to group 2 (~0.9).
        let mut out_on2 = vec![[0.0f32; 2]; 512];
        eng.process(&mut out_on2, &[cc_ev(0, 64, 127)]);
        assert!(
            (out_on2[256][0] - 0.9).abs() < 0.08,
            "second CC64=127 must step to RR2 (~0.9), got {}",
            out_on2[256][0]
        );
    }
}

mod sustain_and_channel {
    use crate::common::{
        build_prepared_engine as build_engine, cc_ch as cc_ev, dc_sample, mean_channel,
        off_ch as note_off, on_ch as note_on, peak_abs, render_blocks_pos as render_blocks,
        zone_for,
    };
    use kontra_engine::{Event, HostNote, HostPattern, Play, SampleTime, SustainPedal, Timed, ir};

    #[test]
    fn sustain_pedal_modes_standard_no_retrigger_and_hold() {
        let sample = dc_sample(0, 0.25, 0.25, 48_000);
        let make_inst = |mode: ir::SustainMode| {
            let group = ir::Group {
                envelope: ir::Envelope {
                    attack: 0.0,
                    hold: 0.0,
                    decay: 0.0,
                    sustain: 1.0,
                    release: 0.005,
                    ..ir::Envelope::GATE
                },
                zones: vec![zone_for(0, 0..=127, 60, 48_000)],
                ..ir::Group::DEFAULT
            };
            let mut inst = ir::Instrument {
                samples: vec![sample.ir.clone()],
                groups: vec![group],
                ..ir::Instrument::DEFAULT
            };
            inst.set_sustain_mode(mode);
            inst
        };

        // Standard Sustain: CC 64 down holds note-off; re-pressing key 60 retriggers a 2nd voice (2x level).
        {
            let (mut engine, _store) = build_engine(
                &make_inst(ir::SustainMode::Standard),
                std::slice::from_ref(&sample.source),
            );
            let events = [
                cc_ev(0, 0, 64, 127),
                note_on(0, 0, 60, 1.0),
                note_off(512, 0, 60),
                note_on(1024, 0, 60, 1.0),
                note_off(1536, 0, 60),
                cc_ev(2048, 0, 64, 0),
            ];
            let out = render_blocks(&mut engine, 3584, 256, &events);
            let held_lvl = mean_channel(&out[768..1024], 0);
            let retrig_lvl = mean_channel(&out[1280..1536], 0);
            let released_lvl = peak_abs(&out[3072..3584]);
            assert!(held_lvl > 0.20, "Standard should hold note: {held_lvl}");
            assert!(
                retrig_lvl > held_lvl * 1.6,
                "Standard should retrigger 2nd voice: held={held_lvl}, retrig={retrig_lvl}"
            );
            assert!(
                released_lvl < 0.01,
                "Standard should release on pedal up: {released_lvl}"
            );
        }

        // Sustain without Retrigger: re-pressing an already pedal-held key does NOT spawn a 2nd voice.
        {
            let (mut engine, _store) = build_engine(
                &make_inst(ir::SustainMode::NoRetrigger),
                std::slice::from_ref(&sample.source),
            );
            let events = [
                cc_ev(0, 0, 64, 127),
                note_on(0, 0, 60, 1.0),
                note_off(512, 0, 60),
                note_on(1024, 0, 60, 1.0),
                note_off(1536, 0, 60),
                cc_ev(2048, 0, 64, 0),
            ];
            let out = render_blocks(&mut engine, 3584, 256, &events);
            let held_lvl = mean_channel(&out[768..1024], 0);
            let after_repress = mean_channel(&out[1280..1536], 0);
            let released_lvl = peak_abs(&out[3072..3584]);
            assert!(held_lvl > 0.20, "NoRetrigger should hold note: {held_lvl}");
            assert!(
                (after_repress - held_lvl).abs() < 0.03,
                "NoRetrigger must suppress duplicate voice: held={held_lvl}, after_repress={after_repress}"
            );
            assert!(
                released_lvl < 0.01,
                "NoRetrigger should release on pedal up: {released_lvl}"
            );
        }

        // Hold / Toggle mode: first CC 64=127 latches ON (even after CC 64=0!); second CC 64=127 toggles OFF.
        {
            let (mut engine, _store) = build_engine(
                &make_inst(ir::SustainMode::Hold),
                std::slice::from_ref(&sample.source),
            );
            let events = [
                cc_ev(0, 0, 64, 127),
                cc_ev(256, 0, 64, 0),
                note_on(512, 0, 60, 1.0),
                note_off(1024, 0, 60),
                cc_ev(2048, 0, 64, 127),
            ];
            let out = render_blocks(&mut engine, 3584, 256, &events);
            let latched_lvl = mean_channel(&out[1536..2048], 0);
            let after_toggle_off = peak_abs(&out[3072..3584]);
            assert!(
                latched_lvl > 0.20,
                "Hold mode must stay latched after pedal release: {latched_lvl}"
            );
            assert!(
                after_toggle_off < 0.01,
                "Hold mode must release on second pedal press: {after_toggle_off}"
            );
        }

        assert_ne!(SustainPedal::Holds, SustainPedal::SustainNoRetrigger);
        assert_ne!(SustainPedal::SustainNoRetrigger, SustainPedal::Hold);
    }

    #[test]
    fn accept_all_notes_and_sounds_off_toggle() {
        let sample = dc_sample(0, 0.5, 0.5, 48_000);
        let run_case = |accept: bool, cc: u8| {
            let group = ir::Group {
                envelope: ir::Envelope {
                    attack: 0.0,
                    hold: 0.0,
                    decay: 0.0,
                    sustain: 1.0,
                    release: 0.005,
                    ..ir::Envelope::GATE
                },
                zones: vec![zone_for(0, 0..=127, 60, 48_000)],
                ..ir::Group::DEFAULT
            };
            let mut inst = ir::Instrument {
                samples: vec![sample.ir.clone()],
                groups: vec![group],
                ..ir::Instrument::DEFAULT
            };
            inst.set_accept_all_notes_off(accept);
            let (mut engine, _store) = build_engine(&inst, std::slice::from_ref(&sample.source));
            let events = [note_on(0, 0, 60, 1.0), cc_ev(512, 0, cc, 0)];
            let out = render_blocks(&mut engine, 2048, 256, &events);
            peak_abs(&out[1536..2048])
        };

        assert!(
            run_case(true, 120) < 0.01,
            "CC 120 must silence when accepted"
        );
        assert!(
            run_case(false, 120) > 0.40,
            "CC 120 must be ignored when disabled"
        );
        assert!(
            run_case(true, 123) < 0.01,
            "CC 123 must release when accepted"
        );
        assert!(
            run_case(false, 123) > 0.40,
            "CC 123 must be ignored when disabled"
        );
    }

    #[test]
    fn per_group_midi_channel_and_sequencer_only() {
        let s0 = dc_sample(0, 0.6, 0.6, 4096);
        let s1 = dc_sample(1, 0.2, 0.2, 4096);
        let mut g0 = ir::Group {
            zones: vec![zone_for(0, 0..=127, 60, 4096)],
            ..ir::Group::DEFAULT
        };
        g0.set_midi_channel(Some(0));
        let mut g1 = ir::Group {
            zones: vec![zone_for(1, 0..=127, 60, 4096)],
            ..ir::Group::DEFAULT
        };
        g1.set_midi_channel(Some(2));
        let inst = ir::Instrument {
            samples: vec![s0.ir.clone(), s1.ir.clone()],
            groups: vec![g0, g1],
            ..ir::Instrument::DEFAULT
        };

        for (ch, expected) in [(0u8, 0.6f32), (1u8, 0.0f32), (2u8, 0.2f32)] {
            let (mut engine, _store) = build_engine(&inst, &[s0.source.clone(), s1.source.clone()]);
            let out = render_blocks(&mut engine, 1024, 256, &[note_on(0, ch, 60, 1.0)]);
            let lvl = mean_channel(&out[256..768], 0);
            assert!(
                (lvl - expected).abs() < 0.03,
                "channel {ch}: expected {expected}, got {lvl}"
            );
        }

        // Sequencer Only: silent when stopped, audible when running.
        let s_seq = dc_sample(0, 0.5, 0.5, 4096);
        let mut seq_group = ir::Group {
            zones: vec![zone_for(0, 0..=127, 60, 4096)],
            ..ir::Group::DEFAULT
        };
        seq_group.set_sequencer_only(true);
        let seq_inst = ir::Instrument {
            samples: vec![s_seq.ir.clone()],
            groups: vec![seq_group],
            ..ir::Instrument::DEFAULT
        };
        let (mut engine, _store) = build_engine(&seq_inst, std::slice::from_ref(&s_seq.source));
        engine.set_transport(Play::Stopped, 0.0, (4, 4));
        let stopped = render_blocks(&mut engine, 1024, 256, &[note_on(0, 0, 60, 1.0)]);
        assert_eq!(
            peak_abs(&stopped),
            0.0,
            "Sequencer Only group must be silent when transport is stopped"
        );

        engine.set_transport(Play::Running, 0.0, (4, 4));
        let playing = render_blocks(&mut engine, 1024, 256, &[note_on(0, 0, 60, 1.0)]);
        assert!(
            peak_abs(&playing[256..768]) > 0.40,
            "Sequencer Only group must play when transport is running"
        );
    }

    // ============================================================================
    // 3. Separate PolyAftertouch vs MonoAftertouch
    // ============================================================================

    #[test]
    fn sustain_no_retrigger_releases_relatched_clap_per_note_id() {
        let frames = 8192usize;
        let sample = dc_sample(0, 0.5, 0.5, frames);
        let mut inst = ir::Instrument {
            samples: vec![sample.ir],
            groups: vec![ir::Group {
                envelope: ir::Envelope {
                    attack: 0.0,
                    hold: 0.0,
                    decay: 0.0,
                    sustain: 1.0,
                    release: 0.002,
                    ..ir::Envelope::GATE
                },
                zones: vec![zone_for(0, 0..=127, 60, frames as u64)],
                ..ir::Group::DEFAULT
            }],
            ..ir::Instrument::DEFAULT
        };
        inst.set_sustain_mode(ir::SustainMode::NoRetrigger);
        let (mut engine, _store) = build_engine(&inst, &[sample.source]);

        let clap_on = |at: u64, id: i32| Timed {
            at: SampleTime(at),
            body: Event::NoteOn {
                note: HostNote {
                    port: 0,
                    channel: 0,
                    key: 60,
                    id,
                    clap: true,
                },
                velocity: 1.0,
                tune: 0.0,
            },
        };
        let clap_off = |at: u64, id: i32| Timed {
            at: SampleTime(at),
            body: Event::NoteOff(HostPattern {
                port: 0,
                channel: 0,
                key: 60,
                id,
                clap: true,
            }),
        };

        // 1. Note 1 on (id=1), CC 64 down, Note 1 off (pedal holds it).
        // 2. Note 2 on (id=2) re-latches Note 1 without retriggering.
        // 3. CC 64 up, then Note 2 off (id=2) -> must release the re-latched note (no hang!).
        let events = [
            clap_on(0, 1),
            cc_ev(64, 0, 64, 127),
            clap_off(128, 1),
            clap_on(256, 2),
            cc_ev(384, 0, 64, 0),
            clap_off(512, 2),
        ];
        let out = render_blocks(&mut engine, 2048, 256, &events);
        let tail_peak = out[1536..2048]
            .iter()
            .map(|f| f[0].abs())
            .fold(0.0f32, f32::max);
        assert!(
            tail_peak < 1e-3,
            "SustainNoRetrigger re-latched CLAP note must release on Note 2 NoteOff (no hang): tail_peak={tail_peak}"
        );
    }

    /// Regression test for the `Morphology/Alarm Shimmers.nksn` live `+Inf` blowup:
    /// a parallel bus with gain > 0 dB, a stateless insert rack (`is_asleep() == true`),
    /// and positive latency-compensation delay (from a sibling bus with an oversampled
    /// Shaper) must clear its mix after draining its delay tail instead of feeding
    /// uncleared samples back through the >1.0 bus fader until they overflow to `inf`.
    #[test]
    fn parallel_bus_latency_compensation_with_positive_gain_never_blows_up_after_voice_ends() {
        let sample = dc_sample(0, 0.01, 0.01, 2000);
        let group = ir::Group {
            bus: 1,
            envelope: ir::Envelope {
                attack: 0.0,
                hold: 0.0,
                decay: 0.0,
                sustain: 1.0,
                release: 0.005,
                ..ir::Envelope::GATE
            },
            zones: vec![zone_for(0, 0..=127, 60, 2000)],
            ..ir::Group::DEFAULT
        };
        let mut bus_pos_gain = ir::Bus::new("PosGain");
        bus_pos_gain.volume_db = 6.1; // gain ~= 2.018 > 1.0
        bus_pos_gain.inserts = vec![Some(ir::Effect {
            kind: ir::EffectKind::Stereo {
                width: 1.0,
                pan: 0.0,
            },
            bypass: false,
            output: 1.0,
            dry: 0.0,
        })];
        let mut bus_oversampled = ir::Bus::new("Oversampled");
        bus_oversampled.inserts = vec![Some(ir::Effect {
            kind: ir::EffectKind::Shaper(ir::Shaper {
                pre_lowpass_hz: None,
                curve: ir::DriveCurve::Soft(0.5),
                lowpass_hz: None,
                highpass_hz: None,
                sections: ir::Sections::NONE,
            }),
            bypass: false,
            output: 1.0,
            dry: 0.0,
        })];
        let inst = ir::Instrument {
            samples: vec![sample.ir],
            groups: vec![group],
            buses: vec![ir::Bus::new("Main"), bus_pos_gain, bus_oversampled],
            ..ir::Instrument::DEFAULT
        };
        let (mut engine, _store) = build_engine(&inst, &[sample.source]);
        // Short note followed by 4 seconds of silence (3000+ spans of 64 frames).
        let out = render_blocks(
            &mut engine,
            48_000 * 4,
            512,
            &[note_on(0, 0, 60, 1.0), note_off(2000, 0, 60)],
        );
        let non_finite = out
            .iter()
            .filter(|f| !f[0].is_finite() || !f[1].is_finite())
            .count();
        let peak = out
            .iter()
            .fold(0.0f32, |m, f| m.max(f[0].abs()).max(f[1].abs()));
        let late_peak = out[48_000..]
            .iter()
            .fold(0.0f32, |m, f| m.max(f[0].abs()).max(f[1].abs()));
        assert_eq!(non_finite, 0, "must produce zero NaN/Inf samples");
        assert!(
            peak > 0.005 && peak < 1.0,
            "note audio must be finite and audible without blowup: peak={peak}"
        );
        assert!(
            late_peak < 1e-6,
            "output must decay cleanly to silence after note ends: late_peak={late_peak}"
        );
    }

    /// Regression test for the `VWinds Bb Clarinet V2` cubic `t^3` bus-cascade
    /// runaway (`board#530`): when an upstream bus with a decaying tail effect
    /// (`Reverb`) sends through a multi-hop bus cascade (`Bus 0 -> Bus 1 -> Bus 2 -> Main`)
    /// and transitions `is_asleep(): false -> true` on its final sub-`SILENT` tail span,
    /// `BusState::mix_dirty` + `mark_active_buses` must still mark the upstream bus and
    /// every downstream send target dirty so `bus.mix[..64]` is cleared before the next
    /// span instead of re-accumulating cubically forever.
    #[test]
    fn multi_bus_reverb_send_cascade_decays_to_zero_after_upstream_sleeps() {
        let sample = dc_sample(0, 0.2, 0.2, 2000);
        let group = ir::Group {
            bus: 0,
            envelope: ir::Envelope {
                attack: 0.0,
                hold: 0.0,
                decay: 0.0,
                sustain: 1.0,
                release: 0.005,
                ..ir::Envelope::GATE
            },
            zones: vec![zone_for(0, 0..=127, 60, 2000)],
            ..ir::Group::DEFAULT
        };

        let mut bus0 = ir::Bus::new("TailSource");
        bus0.to_main = false;
        bus0.inserts = vec![Some(ir::Effect {
            kind: ir::EffectKind::Reverb(ir::Reverb {
                seconds: 0.15,
                size: 0.4,
                network: None,
                damping: 0.5,
                diffusion: 0.7,
                predelay_ms: 0.0,
                high_cut_hz: 12_000.0,
                low_shelf_db: 0.0,
                stereo: 1.0,
                modulation_ms: 0.0,
                modulation_hz: 0.0,
            }),
            bypass: false,
            output: 0.6,
            dry: 0.4,
        })];
        bus0.sends.push(ir::BusSend {
            bus: 1,
            level: 1.0,
            post_fader: true,
            pre_fx: false,
            pan: 0.0,
        });

        let mut bus1 = ir::Bus::new("Cascade1");
        bus1.to_main = false;
        bus1.sends.push(ir::BusSend {
            bus: 2,
            level: 1.0,
            post_fader: true,
            pre_fx: false,
            pan: 0.0,
        });

        let mut bus2 = ir::Bus::new("Cascade2");
        bus2.to_main = false;
        bus2.sends.push(ir::BusSend {
            bus: 3,
            level: 1.0,
            post_fader: false,
            pre_fx: false,
            pan: 0.0,
        });

        let bus3 = ir::Bus::new("MainOut");

        let inst = ir::Instrument {
            samples: vec![sample.ir],
            groups: vec![group],
            buses: vec![bus0, bus1, bus2, bus3],
            ..ir::Instrument::DEFAULT
        };
        let (mut engine, _store) = build_engine(&inst, &[sample.source]);

        // Short note followed by 6 seconds of silence (4,500 spans of 64 frames).
        let out = render_blocks(
            &mut engine,
            48_000 * 6,
            128,
            &[note_on(0, 0, 60, 1.0), note_off(2000, 0, 60)],
        );
        let non_finite = out
            .iter()
            .filter(|f| !f[0].is_finite() || !f[1].is_finite())
            .count();
        let clipped = out
            .iter()
            .filter(|f| f[0].abs() > 1.0 || f[1].abs() > 1.0)
            .count();
        let window_peak = |sec: usize| {
            out[sec * 48_000..(sec + 1) * 48_000]
                .iter()
                .fold(0.0f32, |m, f| m.max(f[0].abs()).max(f[1].abs()))
        };
        let peaks: Vec<f32> = (0..6).map(window_peak).collect();

        assert_eq!(non_finite, 0, "must produce zero NaN/Inf samples");
        assert_eq!(
            clipped, 0,
            "multi-bus send cascade must not clip: peaks={peaks:?}"
        );
        assert!(
            peaks[0] > 0.05 && peaks[0] < 1.0,
            "note + reverb cascade must be audible and bounded: peaks={peaks:?}"
        );
        for w in peaks.windows(2) {
            assert!(
                w[1] <= w[0] + 1e-7,
                "post-note cascade tail must decay monotonically without cubic regrowth: peaks={peaks:?}"
            );
        }
        assert!(
            peaks[4] == 0.0 && peaks[5] == 0.0,
            "cascade must reach exact 0.0 silence after upstream reverb sleeps: peaks={peaks:?}"
        );
    }

    /// Regression test verifying pre-FX and pre-fader multi-bus send cascades paired
    /// with parallel latency compensation (`StereoDelay`) drain cleanly to exact silence
    /// without leaving residual samples in downstream bus mix buffers.
    #[test]
    fn pre_fx_and_pre_fader_bus_send_cascade_with_latency_comp_decays_to_zero() {
        let sample = dc_sample(0, 0.15, 0.15, 2000);
        let group = ir::Group {
            bus: 0,
            envelope: ir::Envelope {
                attack: 0.0,
                hold: 0.0,
                decay: 0.0,
                sustain: 1.0,
                release: 0.005,
                ..ir::Envelope::GATE
            },
            zones: vec![zone_for(0, 0..=127, 60, 2000)],
            ..ir::Group::DEFAULT
        };

        let mut bus0 = ir::Bus::new("PreFxSource");
        bus0.to_main = false;
        bus0.sends.push(ir::BusSend {
            bus: 1,
            level: 0.8,
            post_fader: false,
            pre_fx: true,
            pan: 0.0,
        });
        bus0.sends.push(ir::BusSend {
            bus: 2,
            level: 0.8,
            post_fader: false,
            pre_fx: false,
            pan: 0.0,
        });

        let mut bus1 = ir::Bus::new("PreFxTarget");
        bus1.to_main = false;
        bus1.sends.push(ir::BusSend {
            bus: 2,
            level: 0.8,
            post_fader: true,
            pre_fx: false,
            pan: 0.0,
        });

        let mut bus2 = ir::Bus::new("CascadeMerge");
        bus2.to_main = false;
        bus2.sends.push(ir::BusSend {
            bus: 3,
            level: 1.0,
            post_fader: true,
            pre_fx: false,
            pan: 0.0,
        });

        let bus3 = ir::Bus::new("MainOut");

        let mut bus4 = ir::Bus::new("OversampledSibling");
        bus4.to_main = false;
        bus4.inserts = vec![Some(ir::Effect {
            kind: ir::EffectKind::Shaper(ir::Shaper {
                pre_lowpass_hz: None,
                curve: ir::DriveCurve::Soft(0.5),
                lowpass_hz: None,
                highpass_hz: None,
                sections: ir::Sections::NONE,
            }),
            bypass: false,
            output: 1.0,
            dry: 0.0,
        })];

        let inst = ir::Instrument {
            samples: vec![sample.ir],
            groups: vec![group],
            buses: vec![bus0, bus1, bus2, bus3, bus4],
            ..ir::Instrument::DEFAULT
        };
        let (mut engine, _store) = build_engine(&inst, &[sample.source]);

        let out = render_blocks(
            &mut engine,
            48_000 * 4,
            128,
            &[note_on(0, 0, 60, 1.0), note_off(2000, 0, 60)],
        );
        let non_finite = out
            .iter()
            .filter(|f| !f[0].is_finite() || !f[1].is_finite())
            .count();
        let clipped = out
            .iter()
            .filter(|f| f[0].abs() > 1.0 || f[1].abs() > 1.0)
            .count();
        let early_peak = out[..48_000]
            .iter()
            .fold(0.0f32, |m, f| m.max(f[0].abs()).max(f[1].abs()));
        let late_peak = out[48_000 * 2..]
            .iter()
            .fold(0.0f32, |m, f| m.max(f[0].abs()).max(f[1].abs()));

        assert_eq!(non_finite, 0, "must produce zero NaN/Inf samples");
        assert_eq!(clipped, 0, "must not clip: early_peak={early_peak}");
        assert!(
            early_peak > 0.05 && early_peak < 1.0,
            "cascade must produce bounded audio: early_peak={early_peak}"
        );
        assert_eq!(
            late_peak, 0.0,
            "pre-FX/pre-fader cascade with latency comp must reach exact 0.0 silence: late_peak={late_peak}"
        );
    }
}
