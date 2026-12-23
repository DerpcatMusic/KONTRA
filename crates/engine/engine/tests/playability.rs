//! Playability end to end: what a live keyboard and a sequencer do to a
//! freshly loaded instrument whose samples are not in memory yet. Dense
//! chords and repeats far past the voice limit, notes at odd frames inside
//! host blocks, data that arrives late. Every note starts on its own frame
//! and keeps its own timeline; late data plays as silence in place, never
//! later; voices are stolen only for the notes past the limit; nothing is
//! dropped.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use kontra_engine::{Engine, Plan, Timed, Zone};
use kontra_events::{Event, HostNote, HostPattern};
use kontra_stream::{BlobKey, Encoding, SampleFmt, Source, Store, StoreConfig};
use kontra_time::SampleTime;
use kontra_voice::Region;

const RATE: u32 = 48_000;
const BLOCK: usize = 512;
const VOICES: usize = 8;
const FRAMES: u64 = 4 * RATE as u64;
const FMT: SampleFmt = SampleFmt {
    encoding: Encoding::F32,
    channels: 1,
};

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

fn host(key: u8) -> HostNote {
    HostNote {
        port: 0,
        channel: 0,
        key,
        id: -1,
        clap: true,
    }
}

fn on(at: u64, key: u8) -> Timed<Event> {
    Timed {
        at: SampleTime(at),
        body: Event::NoteOn {
            note: host(key),
            velocity: 0.8,
            tune: 0.0,
        },
    }
}

fn off(at: u64, key: u8) -> Timed<Event> {
    Timed {
        at: SampleTime(at),
        body: Event::NoteOff(HostPattern {
            port: 0,
            channel: 0,
            key: i32::from(key),
            id: -1,
            clap: true,
        }),
    }
}

/// Renders the blocks from frame `from` up to `to`, each with its events,
/// checking after each that every voice's cursor sits exactly as far past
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
