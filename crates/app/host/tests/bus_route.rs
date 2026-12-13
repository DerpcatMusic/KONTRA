//! Gap 4 proof: a bus's output re-routed from the mixer while it plays. The
//! audio moves to the new port and neither port clicks. (That the audio
//! thread allocates nothing for it is `kontra-engine`'s `phase3_rt` proof:
//! this binary links the Lua arena allocator.)
#![allow(
    clippy::panic,
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing
)]

use kontra_host::rack::{Event, HostNote, Rack, RackAudio, Store, StoreConfig, ir};

const RATE: u32 = 48_000;
const BLOCK: usize = 512;
/// The stem the bus moves to.
const TO: u8 = 2;

fn note_on(key: u8) -> (u32, Event) {
    (
        0,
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
        },
    )
}

/// A sine on bus 1 ("Lead"), which plays on the main stem.
fn instrument() -> ir::Instrument {
    let zone = ir::Zone {
        id: 0,
        sample: 0,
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
        end: 0,
        start_mod: 0,
        loops: Vec::new(),
        one_shot: false,
        reverse: false,
        mix: Vec::new(),
        slot: 0,
        envelopes: Vec::new(),
    };
    ir::Instrument {
        name: "Route".into(),
        buses: vec![ir::Bus::new("Main"), ir::Bus::new("Lead")],
        groups: vec![ir::Group {
            name: "Lead".into(),
            bus: 1,
            generator: Some(ir::Generator::Oscillator {
                wave: ir::Wave::Sine,
                tune_semitones: 0.0,
                phase: 0.0,
            }),
            envelope: ir::Envelope::GATE,
            zones: vec![zone],
            ..ir::Group::DEFAULT
        }],
        ..ir::Instrument::DEFAULT
    }
}

/// Left channel of ports 0 and [`TO`] over one block.
fn block(audio: &RackAudio) -> [Vec<f32>; 2] {
    [0, usize::from(TO)].map(|port| audio.output(port, BLOCK).iter().map(|s| s[0]).collect())
}

/// Each 5 ms window's energy of the second difference: a step or a kink in
/// the wave shows as a burst of it, a sine or a smooth fade does not.
fn bursts(wave: &[f32]) -> Vec<f32> {
    let n = (RATE as usize) / 200;
    wave.windows(3)
        .map(|w| (w[2] - 2.0 * w[1] + w[0]).powi(2))
        .collect::<Vec<_>>()
        .chunks_exact(n)
        .map(|c| c.iter().sum())
        .collect()
}

/// What `audio` played on ports 0 and [`TO`] (left channel) over `blocks`
/// blocks, the route sent from the control thread before block `at`.
fn play_and_route(at: usize, blocks: usize) -> ([Vec<f32>; 2], Rack) {
    let store = Store::new(StoreConfig::DEFAULT).unwrap();
    let (mut rack, mut audio) = Rack::new(RATE, store, BLOCK);
    rack.load_ir(0, instrument(), None).unwrap();
    rack.tick();
    audio.process(BLOCK, &[note_on(69)]);
    let mut heard: [Vec<f32>; 2] = [Vec::new(), Vec::new()];
    for n in 0..blocks {
        rack.tick();
        if n == at {
            rack.route_bus(0, 1, TO);
        }
        audio.process(BLOCK, &[]);
        for (h, b) in heard.iter_mut().zip(block(&audio)) {
            h.extend(b);
        }
    }
    (heard, rack)
}

fn peak(wave: &[f32]) -> f32 {
    wave.iter().fold(0.0, |m, s| m.max(s.abs()))
}

/// The most of a click the audit lets through: a 5 ms window of the second
/// difference this far (dB) above the steady tone's, as the playtest's
/// sweep audit counts one (`plugin/src/playtest.rs` `CLICK_DB`).
const CLICK_DB: f32 = 10.0;

#[test]
fn a_bus_rerouted_while_playing_moves_to_the_new_port_without_a_click() {
    let (at, blocks) = (24, 72);
    let (heard, rack) = play_and_route(at, blocks);
    let [main, stem] = &heard;
    let before = ..at * BLOCK;
    let after = (blocks - 16) * BLOCK..;
    let level = peak(&main[before]);
    assert!(
        level > 0.05,
        "the bus plays on the main port first: {level}"
    );
    assert!(
        peak(&stem[before]) < 1e-6,
        "port {TO} is silent before the route"
    );
    assert!(
        peak(&main[after.clone()]) < 1e-6,
        "the main port is silent after"
    );
    let moved = peak(&stem[after.clone()]);
    assert!(
        (moved / level - 1.0).abs() < 0.01,
        "the bus plays on port {TO} at its level: {moved} vs {level}"
    );

    // Neither port has a window whose wave bends harder than the steady
    // tone's by the audit's margin.
    let steady = bursts(&main[at * BLOCK / 2..at * BLOCK])
        .into_iter()
        .fold(0.0_f32, f32::max);
    for (port, wave) in [(0, main), (TO, stem)] {
        let worst = bursts(&wave[..]).into_iter().fold(0.0_f32, f32::max);
        let db = 10.0 * (worst / steady).log10();
        assert!(
            db < CLICK_DB,
            "port {port} clicks: +{db:.1} dB over the steady tone"
        );
        let jump = wave
            .windows(2)
            .map(|w| (w[1] - w[0]).abs())
            .fold(0.0, f32::max);
        assert!(
            jump < kontra_protocol::CLICK_THRESHOLD,
            "port {port} jumps {jump} in one sample"
        );
    }

    // The strip shows the route and the part keeps it.
    let part = rack.parts()[0].as_ref().unwrap();
    let lead = part
        .mixer
        .model()
        .strips
        .iter()
        .find(|s| s.bus == Some(1))
        .unwrap();
    assert_eq!(lead.output, TO);
    let edit = kontra_host::state::MixerEdit::Output { bus: 1, output: TO };
    assert!(part.mixer.edits().contains(&edit));

    // Saved edits round-trip through JSON and re-apply to a fresh plan.
    let json = serde_json::to_string(part.mixer.edits()).unwrap();
    let back: Vec<kontra_host::state::MixerEdit> = serde_json::from_str(&json).unwrap();
    assert!(back.contains(&edit));
    let mut plan = part.plan.as_deref().unwrap().clone();
    plan.buses[1].output = 0;
    kontra_host::mixer::put(&mut plan, &back);
    assert_eq!(plan.buses[1].output, TO);
}
