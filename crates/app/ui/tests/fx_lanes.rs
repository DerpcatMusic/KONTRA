//! The FX tab, the effects of the Play page and the lanes of a large group: what their hands do,
//! and their pictures at the two reference sizes. `KONTRA_FX_SHOTS=<dir>` saves the pictures.

use std::path::PathBuf;
use std::sync::Arc;

use kontra_design::Look;
use kontra_protocol::edit::{
    EditOp, EditScope, EditorBus, EditorEffectSlot, EditorGroup, EditorParam, EditorPillar,
    EditorRack, EditorSnapshot, EditorZone, LoopMode,
};
use kontra_protocol::edit::{
    EditorBandShape, EditorFilterShape, EditorPass, EditorShape, EditorTaper,
};
use kontra_protocol::mixer::{FxParam, InsertSlot, MixerModel, MixerRack, MixerStrip};
use kontra_ui::app::{self, Action, App, OpenFx, Part, PartTab, Sound};
use morf::prelude::*;
use morf_kit::testing::{Bench, centre};

const SIZES: [(f32, f32); 2] = [(1280.0, 820.0), (1000.0, 700.0)];

/// Name, unit, range (logarithmic when `log`), value.
type Row = (&'static str, &'static str, (f32, f32), bool, f32);

fn params(rows: &[Row]) -> Vec<EditorParam> {
    rows.iter()
        .zip(0u16..)
        .map(|(&(name, unit, (lo, hi), log, v), id)| {
            let norm = if log {
                (v / lo).ln() / (hi / lo).ln()
            } else {
                (v - lo) / (hi - lo)
            };
            EditorParam {
                id,
                name: name.into(),
                norm,
                default_norm: 0.5,
                display: match unit {
                    "Hz" if v >= 1000.0 => format!("{:.2} kHz", v / 1000.0),
                    "Hz" => format!("{v:.0} Hz"),
                    "dB" => format!("{v:+.1} dB"),
                    "%" => format!("{:.0}%", v * 100.0),
                    "ms" if v >= 1000.0 => format!("{:.2} s", v / 1000.0),
                    "ms" => format!("{v:.0} ms"),
                    ":1" => format!("{v:.1}:1"),
                    _ => format!("{v:.2}"),
                },
                phys: v,
                taper: if log {
                    EditorTaper::Log { lo, hi }
                } else {
                    EditorTaper::Linear { lo, hi }
                },
                ..EditorParam::default()
            }
        })
        .collect()
}

fn slot(rack: EditorRack, slot: u8, kind: &str, rows: &[Row]) -> EditorEffectSlot {
    EditorEffectSlot {
        rack,
        slot,
        kind: kind.into(),
        params: params(rows),
        shape: match kind {
            "EQ" => EditorShape::Eq([
                EditorBandShape::LowShelf,
                EditorBandShape::Bell,
                EditorBandShape::Bell,
                EditorBandShape::HighShelf,
            ]),
            "Filter" => EditorShape::Filter(EditorFilterShape {
                pass: EditorPass::High,
                stages: 2,
                damping: [1.4, 0.5, 1.0],
                band_2v1: false,
            }),
            _ => EditorShape::Plain,
        },
        ..EditorEffectSlot::default()
    }
}

const HZ: (f32, f32) = (20.0, 20_000.0);
const DB: (f32, f32) = (-24.0, 24.0);
const Q: (f32, f32) = (0.3, 12.0);
const OUT: Row = ("Output", "dB", (-36.0, 12.0), false, 0.0);
const EQ: [Row; 13] = [
    ("Low Freq", "Hz", HZ, true, 110.0),
    ("Low Gain", "dB", DB, false, 4.5),
    ("Low Q", "", Q, true, 0.7),
    ("LoMid Freq", "Hz", HZ, true, 420.0),
    ("LoMid Gain", "dB", DB, false, -6.0),
    ("LoMid Q", "", Q, true, 1.2),
    ("HiMid Freq", "Hz", HZ, true, 2800.0),
    ("HiMid Gain", "dB", DB, false, 3.5),
    ("HiMid Q", "", Q, true, 2.5),
    ("High Freq", "Hz", HZ, true, 9000.0),
    ("High Gain", "dB", DB, false, 5.0),
    ("High Q", "", Q, true, 0.7),
    OUT,
];
const FILTER: [Row; 5] = [
    ("Cutoff", "Hz", HZ, true, 240.0),
    ("Resonance", "", (0.5, 24.0), true, 2.0),
    ("Gain", "dB", DB, false, 0.0),
    ("Mix", "%", (0.0, 1.0), false, 1.0),
    OUT,
];
const COMP: [Row; 8] = [
    ("Threshold", "dB", (-60.0, 0.0), false, -24.0),
    ("Ratio", ":1", (1.0, 20.0), true, 4.0),
    ("Attack", "ms", (0.1, 200.0), true, 10.0),
    ("Release", "ms", (5.0, 2000.0), true, 120.0),
    ("Knee", "dB", (0.0, 24.0), false, 6.0),
    ("Makeup", "dB", (-12.0, 24.0), false, 3.0),
    ("Mix", "%", (0.0, 1.0), false, 1.0),
    OUT,
];
const REVERB: [Row; 8] = [
    ("Decay", "ms", (100.0, 20_000.0), true, 2400.0),
    ("Size", "%", (0.0, 1.0), false, 0.6),
    ("Pre-Delay", "ms", (0.0, 250.0), false, 40.0),
    ("Damping", "%", (0.0, 1.0), false, 0.4),
    ("High Cut", "Hz", (500.0, 20_000.0), true, 9000.0),
    ("Stereo", "%", (0.0, 1.0), false, 1.0),
    ("Mix", "%", (0.0, 1.0), false, 0.3),
    OUT,
];

/// Every other effect with a plot of its own.
const OTHERS: [(&str, &[Row]); 9] = [
    (
        "Limiter",
        &[
            ("Input", "dB", (0.0, 24.0), false, 6.0),
            ("Ceiling", "dB", (-24.0, 0.0), false, -3.0),
            ("Release", "ms", (5.0, 2000.0), true, 100.0),
        ],
    ),
    (
        "Gate",
        &[
            ("Threshold", "dB", (-90.0, 0.0), false, -40.0),
            ("Range", "dB", (-90.0, 0.0), false, -30.0),
        ],
    ),
    (
        "Multiband Comp",
        &[
            ("Low Xover", "Hz", (40.0, 1000.0), true, 160.0),
            ("High Xover", "Hz", (1000.0, 16_000.0), true, 4000.0),
            ("Low Thr", "dB", (-60.0, 0.0), false, -24.0),
            ("Mid Thr", "dB", (-60.0, 0.0), false, -18.0),
            ("High Thr", "dB", (-60.0, 0.0), false, -30.0),
            ("Low Gain", "dB", (-18.0, 18.0), false, 3.0),
            ("Mid Gain", "dB", (-18.0, 18.0), false, 0.0),
            ("High Gain", "dB", (-18.0, 18.0), false, -4.0),
        ],
    ),
    (
        "Transient",
        &[
            ("Attack", "%", (-1.0, 1.0), false, 0.5),
            ("Sustain", "%", (-1.0, 1.0), false, -0.3),
        ],
    ),
    (
        "Delay",
        &[
            ("Time", "ms", (1.0, 2000.0), true, 350.0),
            ("Feedback", "%", (0.0, 0.98), false, 0.55),
            ("Mix", "%", (0.0, 1.0), false, 0.3),
        ],
    ),
    (
        "Dual Delay",
        &[
            ("Time L", "ms", (1.0, 2000.0), true, 300.0),
            ("Time R", "ms", (1.0, 2000.0), true, 450.0),
            ("FB L", "%", (0.0, 0.98), false, 0.5),
            ("FB R", "%", (0.0, 0.98), false, 0.4),
        ],
    ),
    (
        "Stereo",
        &[
            ("Width", "%", (0.0, 2.0), false, 1.2),
            ("Pan", "%", (-1.0, 1.0), false, 0.2),
        ],
    ),
    (
        "Chorus",
        &[
            ("Rate", "%", (0.0, 1.0), false, 0.3),
            ("Depth", "%", (0.0, 1.0), false, 0.5),
            ("Mix", "%", (0.0, 1.0), false, 0.5),
        ],
    ),
    ("Saturation", &[("Drive", "%", (0.0, 1.0), false, 0.6)]),
];

fn app() -> App {
    let peaks: Arc<[[f32; 2]]> = (0..256)
        .map(|i| (-(i as f32) / 70.0).exp() * (0.55 + 0.45 * (i as f32 * 0.9).sin().abs()))
        .map(|x: f32| [-0.8 * x, x])
        .collect();
    let zones = (0..441usize).map(|i| {
        let (key, layer) = ((21 + (i / 5) % 88) as u8, (i % 5) as u8);
        EditorZone {
            group: 0,
            index: i,
            sample_name: format!("SteinwayD_Sustain_Close_{key:03}_v{}.ncw", layer + 1),
            key_lo: key,
            key_hi: key,
            vel_lo: 1 + layer * 25,
            vel_hi: if layer == 4 { 127 } else { 25 + layer * 25 },
            root: key,
            end: 220_500,
            loop_start: 60_000,
            loop_end: 180_000,
            loop_mode: LoopMode::Forward,
            peaks: Arc::clone(&peaks),
            sample_rate: 44_100,
            frames: 220_500,
            ..EditorZone::default()
        }
    });
    let group = |index, name: &str, bus| EditorGroup {
        index,
        name: name.into(),
        bus,
        zone_count: if index == 0 { 441 } else { 0 },
        keytrack: 1.0,
        speed: 1.0,
        ..EditorGroup::default()
    };
    let bus = |index, name: &str, volume_db| EditorBus {
        index,
        name: name.into(),
        volume_db,
        ..EditorBus::default()
    };
    let main = |i, kind, rows| slot(EditorRack::Bus(0), i, kind, rows);
    let mut app = App::default();
    app.view.browser_hidden = true;
    app.view.keys_hidden = true;
    app.view.editor_selection.scope = EditScope::Group { part: 0, group: 0 };
    app.parts.push(Part {
        name: "Steinway".into(),
        open: true,
        tab: PartTab::Editor,
        groups: vec!["Sustain".into(), "Release".into()],
        sounds: vec![Sound::default(); 2],
        level: vec![[0.5, 0.4]; 5],
        editor: Some(EditorSnapshot {
            library_name: "Steinway".into(),
            format_tag: "Kontakt".into(),
            groups: vec![group(0, "Sustain", 0), group(1, "Release", 1)],
            buses: vec![
                bus(0, "Close", 0.0),
                bus(1, "Room", -6.0),
                bus(2, "Ambient", -9.0),
                bus(3, "Reverb", -12.0),
            ],
            zones: zones.collect(),
            effects: vec![
                slot(EditorRack::Group(0), 0, "EQ", &EQ),
                slot(EditorRack::Group(0), 1, "Filter", &FILTER),
                main(0, "Compressor", &COMP),
                main(1, "Reverb", &REVERB),
            ],
            available_effects: vec!["EQ".into(), "Filter".into(), "Compressor".into()],
            ..EditorSnapshot::default()
        }),
        ..Part::default()
    });
    app
}

fn settle(bench: &mut Bench, app: &mut App) {
    for _ in 0..5 {
        bench.frame(Input::default(), &mut |ui| app::view(ui, app).el);
    }
}

/// One frame of `input`, and what the hand asked for.
fn step(bench: &mut Bench, app: &mut App, input: Input) -> Vec<Action> {
    let mut asked = Vec::new();
    bench.frame(input, &mut |ui| {
        let r = app::view(ui, app);
        asked.extend(r.changed);
        r.el
    });
    asked
}

/// The left button on `at`: `down`, and the edge if it just moved.
fn hand(at: Vec2, down: bool, edge: bool) -> Input {
    let mut input = Input::default();
    input.pointer.pos = Some(at);
    if down {
        input.pointer.down = Buttons::PRIMARY;
    }
    if edge && down {
        input.pointer.pressed = Some(Button::Primary);
    } else if edge {
        input.pointer.released = Some(Button::Primary);
    }
    input
}

fn click(bench: &mut Bench, app: &mut App, at: Vec2) -> Vec<Action> {
    let mut asked = Vec::new();
    for input in [
        hand(at, false, false),
        hand(at, true, true),
        hand(at, false, true),
    ] {
        asked.extend(step(bench, app, input));
    }
    settle(bench, app);
    asked
}

fn click_id(bench: &mut Bench, app: &mut App, id: &str) -> Vec<Action> {
    let at = centre(bench.rect(id));
    click(bench, app, at)
}

fn open_lanes(bench: &mut Bench, app: &mut App) {
    let mode = bench.rect("ed-0-mw-mode");
    let at = Vec2::new(mode.x + mode.w * 0.75, mode.y + mode.h * 0.5);
    click(bench, app, at);
}

/// The FX page of the group's EQ.
fn fx_page() -> (Bench, App) {
    let mut bench = Bench::new(SIZES[0]);
    Look::GRAPHITE.sync(&mut bench.ui);
    let mut app = app();
    app.view.editor_selection.pillar = EditorPillar::Processing;
    app.view.editor_selection.active_rack = EditorRack::Group(0);
    settle(&mut bench, &mut app);
    (bench, app)
}

/// The edits among `asked`, each with its undo step and values.
fn values(asked: Vec<Action>) -> Vec<(u64, Vec<(u16, f32)>)> {
    asked
        .into_iter()
        .filter_map(|a| match a {
            Action::Edit { tx_id, op, .. } => Some((tx_id, op)),
            _ => None,
        })
        .map(|(tx, op)| match op {
            EditOp::SetEffectParams { values, .. } => (tx, values),
            EditOp::SetEffectParam { param, value, .. } => (tx, vec![(param, value)]),
            // Nothing else is a value; the callers check what they got.
            _ => (tx, Vec::new()),
        })
        .collect()
}

fn save(name: &str, bench: &mut Bench) -> Result<(), Box<dyn std::error::Error>> {
    let pix = bench.render(2.0);
    assert!(pix.width() > 0 && pix.height() > 0);
    let Some(dir) = std::env::var_os("KONTRA_FX_SHOTS").map(PathBuf::from) else {
        return Ok(());
    };
    std::fs::create_dir_all(&dir)?;
    let file = std::fs::File::create(dir.join(format!("{name}.png")))?;
    let mut enc = png::Encoder::new(std::io::BufWriter::new(file), pix.width(), pix.height());
    enc.set_color(png::ColorType::Rgba);
    enc.set_depth(png::BitDepth::Eight);
    enc.write_header()?.write_image_data(pix.data())?;
    Ok(())
}

#[test]
fn fx_play_and_lanes_draw_at_both_sizes() -> Result<(), Box<dyn std::error::Error>> {
    for size in SIZES {
        let w = size.0;
        let mut bench = Bench::new(size);
        Look::GRAPHITE.sync(&mut bench.ui);

        let mut a = app();
        a.view.editor_selection.pillar = EditorPillar::Processing;
        a.view.editor_selection.active_rack = EditorRack::Group(0);
        settle(&mut bench, &mut a);
        save(&format!("fx-group-{w}"), &mut bench)?;
        a.view.editor_selection.active_rack = EditorRack::Bus(0);
        settle(&mut bench, &mut a);
        save(&format!("fx-bus-{w}"), &mut bench)?;

        let mut a = app();
        a.parts[0].tab = PartTab::Sound;
        settle(&mut bench, &mut a);
        click_id(&mut bench, &mut a, "part-0-play-fx-grp-0");
        save(&format!("play-{w}"), &mut bench)?;

        let mut a = app();
        a.view.editor_selection.pillar = EditorPillar::Components;
        settle(&mut bench, &mut a);
        save(&format!("mapping-{w}"), &mut bench)?;
        open_lanes(&mut bench, &mut a);
        save(&format!("lanes-{w}"), &mut bench)?;
    }
    Ok(())
}

const NODE: &str = "ed-0-fxc-rack-s-0-n-band-1";
/// The parameters of band 2: frequency, gain, Q.
const BAND: [u16; 3] = [3, 4, 5];

#[test]
fn one_drag_of_a_band_is_one_undo_step_of_both_its_values() {
    let (mut bench, mut app) = fx_page();
    let from = centre(bench.rect(NODE));
    let mut steps = Vec::new();
    for _ in 0..2 {
        step(&mut bench, &mut app, hand(from, false, false));
        let mut asked = step(&mut bench, &mut app, hand(from, true, true));
        for k in 1..=4 {
            let at = Vec2::new(from.x + 12.0 * k as f32, from.y - 6.0 * k as f32);
            asked.extend(step(&mut bench, &mut app, hand(at, true, false)));
        }
        let end = Vec2::new(from.x + 48.0, from.y - 24.0);
        asked.extend(step(&mut bench, &mut app, hand(end, false, true)));
        settle(&mut bench, &mut app);
        let edits = values(asked);
        assert!(edits.len() > 1, "the drag is heard while it moves");
        for (tx, values) in &edits {
            assert_ne!(*tx, 0);
            assert_eq!(*tx, edits[0].0, "one gesture, one undo step");
            assert_eq!(values.iter().map(|v| v.0).collect::<Vec<_>>(), BAND[..2]);
        }
        let before = &app.parts[0].editor.as_ref().expect("editor").effects[0].params;
        let last = &edits[edits.len() - 1].1;
        assert!(last[0].1 > before[3].norm, "right is higher in frequency");
        assert!(last[1].1 > before[4].norm, "up is louder");
        steps.push(edits[0].0);
        // The next one is no double click.
        for _ in 0..60 {
            step(&mut bench, &mut app, Input::default());
        }
    }
    assert_ne!(steps[0], steps[1], "two drags undo one by one");
}

#[test]
fn escape_gives_a_dragged_band_back() {
    let (mut bench, mut app) = fx_page();
    let from = centre(bench.rect(NODE));
    let to = Vec2::new(from.x + 50.0, from.y + 20.0);
    step(&mut bench, &mut app, hand(from, false, false));
    step(&mut bench, &mut app, hand(from, true, true));
    let moved = values(step(&mut bench, &mut app, hand(to, true, false)));
    assert!(!moved.is_empty());
    let mut esc = hand(to, true, false);
    esc.keys = vec![KeyPress {
        key: Key::Escape,
        mods: Mods::default(),
    }];
    let back = values(step(&mut bench, &mut app, esc));
    let before = app.parts[0].editor.as_ref().expect("editor").effects[0]
        .params
        .clone();
    let (tx, last) = back.last().expect("Escape sends the old values");
    assert_eq!(*tx, moved[0].0, "in the step it takes back");
    for &(id, norm) in last {
        assert!((norm - before[usize::from(id)].norm).abs() < 1e-3, "{id}");
    }
}

#[test]
fn a_band_turns_its_q_by_the_wheel_and_loses_its_gain_by_a_double_click() {
    let (mut bench, mut app) = fx_page();
    let at = centre(bench.rect(NODE));
    let page = bench.ui.scroll_y("ed-0-fxc-scroll");
    step(&mut bench, &mut app, hand(at, false, false));
    let mut wheel = hand(at, false, false);
    wheel.wheel = Vec2::new(0.0, 20.0);
    let mut asked = step(&mut bench, &mut app, wheel);
    asked.extend(step(&mut bench, &mut app, hand(at, false, false)));
    let turned = values(asked);
    assert!(
        turned
            .iter()
            .all(|(_, v)| v.len() == 1 && v[0].0 == BAND[2])
            && !turned.is_empty(),
        "the wheel is the Q: {turned:?}"
    );
    assert_eq!(bench.ui.scroll_y("ed-0-fxc-scroll"), page, "the page stays");

    let mut asked = Vec::new();
    for _ in 0..2 {
        asked.extend(step(&mut bench, &mut app, hand(at, true, true)));
        asked.extend(step(&mut bench, &mut app, hand(at, false, true)));
    }
    let reset = values(asked);
    let gain = reset
        .last()
        .and_then(|(_, v)| v.iter().find(|v| v.0 == BAND[1]));
    assert!(
        gain.is_some_and(|g| (g.1 - 0.5).abs() < 1e-6),
        "0 dB: {reset:?}"
    );
}

#[test]
fn the_buses_stand_in_one_mixer_at_a_time() {
    let (mut bench, mut app) = fx_page();
    let strip = |name: &str, bus: u16| MixerStrip {
        name: name.into(),
        bus: Some(bus),
        ..MixerStrip::default()
    };
    app.parts[0].mixer = MixerModel {
        strips: vec![strip("Close", 0), strip("Room", 1)],
        ..MixerModel::default()
    };
    for (open, expanded) in [(false, false), (true, false), (false, true), (true, true)] {
        app.view.mixer_open = open;
        app.parts[0].mixer_expanded = expanded;
        settle(&mut bench, &mut app);
        // Duplicate conditional bus shelf in `fx_chain.rs` is eliminated — mixer owns bus faders.
        assert!(
            bench.ui.rect("ed-0-fxc-shelf").is_none(),
            "duplicate fx_chain bus shelf must never appear (open={open}, expanded={expanded})"
        );
        let dock = bench.ui.rect("mix-0-bus-1-strip").is_some();
        assert_eq!(dock, open && expanded);
    }
    // A bus picked in the dock syncs both editor scope and active FX rack cleanly.
    click_id(&mut bench, &mut app, "mix-0-bus-1-title");
    assert_eq!(app.view.editor_selection.active_rack, EditorRack::Bus(1));
    assert_eq!(
        app.view.editor_selection.scope,
        EditScope::Bus { part: 0, bus: 1 }
    );
}

#[test]
fn fx_scope_derives_active_rack_without_stale_drift() {
    let (mut bench, mut app) = fx_page();
    // Inject a stale `active_rack` pointing to a nonexistent Bus(99) while scope is Group(0).
    app.view.editor_selection.scope = EditScope::Group { part: 0, group: 0 };
    app.view.editor_selection.active_rack = EditorRack::Bus(99);
    settle(&mut bench, &mut app);
    assert_eq!(
        app.view.editor_selection.active_rack,
        EditorRack::Group(0),
        "stale active_rack must be cleanly derived from current EditScope"
    );
    assert!(bench.ui.rect("ed-0-fxc-shelf").is_none());
}

/// The lanes that were built.
fn lanes(bench: &Bench, count: usize) -> Vec<usize> {
    (0..count)
        .filter(|z| bench.ui.rect(format!("ed-0-lane-hdr-{z}")).is_some())
        .collect()
}

#[test]
fn lanes_build_a_screenful_of_a_group_however_large() {
    for size in SIZES {
        let mut built = Vec::new();
        for times in [1, 8] {
            let mut bench = Bench::new(size);
            Look::GRAPHITE.sync(&mut bench.ui);
            let mut a = app();
            let mut count = 0;
            if let Some(snap) = a.parts[0].editor.as_mut() {
                let one = snap.zones.clone();
                snap.zones = one
                    .iter()
                    .cycle()
                    .take(one.len() * times)
                    .cloned()
                    .collect();
                for (i, z) in snap.zones.iter_mut().enumerate() {
                    z.index = i;
                }
                count = snap.zones.len();
            }
            a.view.editor_selection.pillar = EditorPillar::Components;
            a.view.editor_selection.scope = EditScope::Zone {
                part: 0,
                group: 0,
                zone: 0,
            };
            settle(&mut bench, &mut a);
            // Redundant third zone list is deleted; tree rail owns the zone rows in Map mode.
            let rows = (0..count)
                .filter(|z| bench.ui.rect(format!("ed-0-tree-z-0-{z}")).is_some())
                .count();
            open_lanes(&mut bench, &mut a);
            let list = bench.rect("ed-0-lanes-scroll");
            let shown = lanes(&bench, count);
            assert!(shown.len() > 5, "{shown:?}");
            let row = bench.rect(&format!("ed-0-lane-hdr-{}", shown[1])).h;
            assert!(
                shown.len() <= (list.h / row).ceil() as usize + 6,
                "{} lanes in {list:?}",
                shown.len()
            );
            // The lanes are the list: no second one beside them, and one ruler.
            assert!(bench.ui.rect("ed-0-zone-list-scroll").is_none());
            // Waveforms are asked for the lanes in view and no others.
            let snap = a.parts[0].editor.as_ref().expect("editor");
            let (mut wanted, large) = snap.peak_wants.wanted();
            wanted.sort_unstable();
            assert_eq!(wanted, shown);
            // Only the picked one stands open.
            let open = (0..count)
                .filter(|z| bench.ui.rect(format!("ed-0-wave-plot-{z}")).is_some())
                .count();
            assert_eq!(open, 1);
            let large = large.expect("the open one");
            assert!(bench.ui.rect(format!("ed-0-wave-plot-{large}")).is_some());
            built.push((rows, shown.len()));
            // The fields of the sample stay on the page.
            let fields = bench.rect("ed-0-sample-fields");
            let page = bench.rect("ed-0-main-scroll");
            assert!(
                fields.y + fields.h <= page.y + page.h + 0.5,
                "{fields:?} below {page:?}"
            );

            // The last lane is a scroll away, and a picked one comes by itself.
            a.view.editor_selection.scope = EditScope::Zone {
                part: 0,
                group: 0,
                zone: count - 1,
            };
            settle(&mut bench, &mut a);
            let open = bench.rect(&format!("ed-0-wave-plot-{}", count - 1));
            let list = bench.rect("ed-0-lanes-scroll");
            assert!(
                open.y >= list.y - 0.5 && open.y + open.h <= list.y + list.h + 0.5,
                "{open:?} in {list:?}"
            );
        }
        assert_eq!(built[0], built[1], "eight times the zones, the same rows");
    }
}

#[test]
fn a_key_and_the_search_narrow_the_lanes() {
    let mut bench = Bench::new(SIZES[0]);
    Look::GRAPHITE.sync(&mut bench.ui);
    let mut a = app();
    a.view.editor_selection.pillar = EditorPillar::Components;
    settle(&mut bench, &mut a);
    open_lanes(&mut bench, &mut a);
    let on = |a: &App, key: u8| -> Vec<usize> {
        let snap = a.parts[0].editor.as_ref().expect("editor");
        let zones = snap
            .zones
            .iter()
            .filter(|z| (z.key_lo..=z.key_hi).contains(&key));
        zones.map(|z| z.index).collect()
    };
    // A note played on the part's keyboard.
    a.view.playing = Some(60);
    settle(&mut bench, &mut a);
    a.view.playing = None;
    settle(&mut bench, &mut a);
    assert_eq!(
        lanes(&bench, 441),
        on(&a, 60),
        "the key stays after the note"
    );
    click_id(&mut bench, &mut a, "ed-0-lanes-key");
    assert!(
        lanes(&bench, 441).len() > on(&a, 60).len(),
        "every key again"
    );
}

#[test]
fn effects_draw_what_is_known_of_them_and_no_more() -> Result<(), Box<dyn std::error::Error>> {
    for (page, others) in OTHERS.chunks(5).enumerate() {
        // Tall enough for a whole rack.
        let mut bench = Bench::new((1000.0, 2000.0));
        Look::GRAPHITE.sync(&mut bench.ui);
        let mut a = app();
        a.view.editor_selection.pillar = EditorPillar::Processing;
        a.view.editor_selection.scope = EditScope::Rack {
            part: 0,
            rack: EditorRack::Inserts,
        };
        a.view.editor_selection.active_rack = EditorRack::Inserts;
        if let Some(snap) = a.parts[0].editor.as_mut() {
            snap.effects = (0u8..)
                .zip(others)
                .map(|(i, &(kind, rows))| slot(EditorRack::Inserts, i, kind, rows))
                .collect();
            for fx in &mut snap.effects {
                if fx.kind == "Saturation" {
                    let curve = (0..=64).map(|i| (3.0 * i as f32 / 64.0).tanh());
                    fx.shape = EditorShape::Transfer(curve.collect());
                }
            }
        }
        settle(&mut bench, &mut a);
        for (i, (kind, rows)) in others.iter().enumerate() {
            let plot = bench.ui.rect(format!("ed-0-fxc-rack-plot-{i}"));
            assert_eq!(plot.is_some(), *kind != "Chorus", "{kind}");
            let values = (0..rows.len())
                .filter(|p| {
                    bench
                        .ui
                        .rect(format!("ed-0-fxc-rack-s-{i}-p-{p}"))
                        .is_some()
                })
                .count();
            assert!((1..=4).contains(&values), "{kind} shows {values} values");
        }
        save(&format!("others-{page}"), &mut bench)?;
    }
    Ok(())
}

#[test]
fn the_mixer_popup_draws_the_editor_of_the_page() -> Result<(), Box<dyn std::error::Error>> {
    let (mut bench, mut app) = fx_page();
    let known = app.parts[0].editor.as_ref().expect("editor").effects[2].clone();
    let params = known.params.iter().map(|p| FxParam {
        id: p.id,
        name: p.name.clone(),
        norm: p.norm,
        default_norm: p.default_norm,
        display: p.display.clone(),
    });
    app.parts[0].mixer = MixerModel {
        strips: vec![MixerStrip {
            name: "Close".into(),
            bus: Some(0),
            rack: Some(MixerRack::Bus(0)),
            meter_bus: Some(0),
            inserts: vec![InsertSlot {
                name: known.kind.clone(),
                params: params.collect(),
                ..InsertSlot::default()
            }],
            ..MixerStrip::default()
        }],
        ..MixerModel::default()
    };
    app.view.mixer_open = true;
    app.parts[0].mixer_expanded = true;
    app.view.open_fx = Some(OpenFx::Patch {
        part: 0,
        rack: MixerRack::Bus(0),
        slot: 0,
    });
    settle(&mut bench, &mut app);
    assert!(bench.ui.rect("fx-micro-plot").is_some());
    assert!(bench.ui.rect("fx-micro-n-thr").is_some());
    save("popup-1280", &mut bench)
}
