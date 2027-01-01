//! The part header, Setup's bus rows, the foldable structure tree and the Settings plane, driven
//! headless through the whole editor.

use crate::snapshot;

use std::time::{Duration, Instant};

use crate::common::{click, frame_at, settle};
use kontra_design::ui::{self, Plane};
use kontra_design::{CONTROL, Look};
use kontra_protocol::edit::{
    EditOp, EditScope, EditorBus, EditorGroup, EditorRack, EditorSnapshot, EditorZone,
};
use kontra_ui::Pictures;
use kontra_ui::app::{self, Action, App, Library, Part, PartTab, TreeFolds};
use kontra_ui_pictures::Image;
use morf::prelude::*;
use morf_kit::Tone;
use morf_kit::testing::{Bench, centre, pixel};
use morf_kit_shell::ShellModal;

const BUSES: usize = 17;

fn buses() -> Vec<EditorBus> {
    (0..BUSES)
        .map(|index| EditorBus {
            index,
            name: format!("Bus {index}"),
            // No value a slider would land on by itself, to see that it comes back untouched.
            volume_db: -1.37 * index as f32,
            pan: (index as f32 - 8.0) * 0.037,
            output: (index % 16) as u8,
            ..EditorBus::default()
        })
        .collect()
}

fn editor(snap: EditorSnapshot, scope: EditScope) -> App {
    let mut app = App::default();
    app.view.browser_hidden = true;
    app.view.keys_hidden = true;
    app.view.editor_selection.scope = scope;
    app.parts.push(Part {
        name: "Big".into(),
        open: true,
        tab: PartTab::Editor,
        editor: Some(snap),
        ..Part::default()
    });
    app
}

fn pump(bench: &mut Bench, app: &mut App, input: Input) -> Vec<Action> {
    let mut actions = Vec::new();
    bench.frame(input, &mut |ui| {
        let r = app::view(ui, app);
        actions.extend(r.changed);
        r.el
    });
    actions
}

fn rest(bench: &mut Bench, app: &mut App) {
    for _ in 0..4 {
        pump(bench, app, Input::default());
    }
}

/// Presses `id` in its middle, moves by `by` and lets go; what the editor asked for.
fn drag(bench: &mut Bench, app: &mut App, id: &str, by: Vec2) -> Vec<Action> {
    let at = centre(bench.rect(id));
    let to = Vec2::new(at.x + by.x, at.y + by.y);
    let mut actions = Vec::new();
    let mut build = |ui: &mut Ui| {
        let r = app::view(ui, app);
        actions.extend(r.changed);
        r.el
    };
    bench.hover(at, &mut build);
    bench.press(at, &mut build);
    if by != Vec2::ZERO {
        bench.move_held(to, false, &mut build);
    }
    bench.release(to, &mut build);
    actions
}

fn edits(actions: &[Action]) -> Vec<(u64, EditOp)> {
    let edit = |a: &Action| match a {
        Action::Edit { tx_id, op, .. } => Some((*tx_id, op.clone())),
        _ => None,
    };
    actions.iter().filter_map(edit).collect()
}

/// An opaque white wallpaper, as a PNG.
fn wallpaper() -> Option<Vec<u8>> {
    let (w, h) = (640, 100);
    let mut bytes = Vec::new();
    let mut png = png::Encoder::new(&mut bytes, w, h);
    png.set_color(png::ColorType::Rgba);
    png.set_depth(png::BitDepth::Eight);
    let mut out = png.write_header().ok()?;
    out.write_image_data(&vec![255; (w * h * 4) as usize])
        .ok()?;
    out.finish().ok()?;
    Some(bytes)
}

#[test]
fn the_header_artwork_fades_out_over_the_whole_header() {
    let faded = Image::rgba(64, 10, vec![255; 64 * 10 * 4])
        .and_then(|i| kontra_ui::artwork::banner(&i))
        .expect("a banner");
    let last = faded.rgba[(faded.width as usize - 1) * 4 + 3];
    assert_eq!(last, 0, "the last column is clear");

    for width in [1000.0, 1280.0, 2000.0] {
        let mut bench = Bench::new((width, 400.0));
        Look::GRAPHITE.sync(&mut bench.ui);
        let mut app = App {
            libraries: vec![Library {
                name: "Lib".into(),
                art: vec!["wall".into()],
                ..Library::default()
            }],
            banners: Some(Pictures::with_look(
                Box::new(|_| wallpaper()),
                kontra_ui::artwork::banner,
            )),
            parts: vec![Part {
                name: "Piano".into(),
                library: "Lib".into(),
                ..Part::default()
            }],
            ..App::default()
        };
        app.view.browser_hidden = true;
        rest(&mut bench, &mut app);
        let until = Instant::now() + Duration::from_secs(10);
        while app.banners.as_ref().is_some_and(|b| b.pending() > 0) && Instant::now() < until {
            std::thread::sleep(Duration::from_millis(2));
            if let Some(b) = app.banners.as_mut() {
                b.poll();
            }
        }
        rest(&mut bench, &mut app);

        let band = bench.rect("part-0-band");
        let px = bench.render(1.0);
        // Along the top edge of the header, over every control.
        let light = |x: f32| i32::from(pixel(&px, x, band.y + 1.5)[0]);
        let panel = i32::from(Plane::Panel.color(&Look::GRAPHITE.kit()).to_srgb_rgba8()[0]);
        let from = band.x + CONTROL;
        let steps: Vec<i32> = (0..)
            .map(|i| from + i as f32 * 4.0)
            .take_while(|x| *x < band.x + band.w - 2.0)
            .map(light)
            .collect();
        let (first, last) = (steps[0], steps[steps.len() - 1]);
        let peak = steps.iter().copied().max().unwrap_or(panel);
        assert!(first > panel, "{width}: artwork shows at the left: {first}");
        assert!(
            peak > panel + 8,
            "{width}: and clearly so past the wash: {peak}"
        );
        assert!(
            (last - panel).abs() <= 1,
            "{width}: and not at the right: {last}"
        );
        let half = steps[steps.len() / 2];
        assert!(half > panel, "{width}: it reaches past the middle: {half}");
        let jump = steps.windows(2).map(|w| (w[0] - w[1]).abs()).max();
        assert!(jump <= Some(3), "{width}: a hard edge of {jump:?} levels");
    }
}

#[test]
fn the_header_pan_reads_c_l_and_r_within_one_control() {
    for (value, text) in [
        (0.0, "C"),
        (0.004, "C"),
        (-0.3, "L30"),
        (0.3, "R30"),
        (-1.0, "L100"),
        (1.0, "R100"),
    ] {
        assert_eq!(kontra_design::pan_text(value), text);
        let mut bench = Bench::new((200.0, 60.0));
        Look::GRAPHITE.sync(&mut bench.ui);
        let mut now = value;
        for _ in 0..2 {
            bench.frame(Input::default(), &mut |ui| {
                let pan = kontra_design::pan(ui, "pan", &mut now).el.id("cell");
                col![pan].align(Align::Start)
            });
        }
        let (cell, bar) = (bench.rect("cell"), bench.rect("pan"));
        assert!(cell.h <= CONTROL + 0.01, "{text}: {cell:?}");
        assert!(bar.y >= cell.y && bar.y + bar.h <= cell.y + cell.h + 0.01);
        assert!(bar.w > bar.h * 3.0, "a slim bar: {bar:?}");
    }
}

#[test]
fn the_wheel_moves_the_header_tune_by_one_semitone() {
    let mut bench = Bench::new((1280.0, 400.0));
    let mut app = editor(EditorSnapshot::default(), EditScope::Part(0));
    // Perform workspace shows the part header strip (Edit replaces it with the compact tool strip).
    app.parts[0].tab = PartTab::Sound;
    app.parts[0].open = false;
    rest(&mut bench, &mut app);
    let at = centre(bench.rect("part-0-tune"));
    let notch = |dy: f32| Input {
        pointer: PointerInput {
            pos: Some(at),
            ..PointerInput::default()
        },
        wheel: Vec2::new(0.0, dy),
        ..Input::default()
    };
    pump(&mut bench, &mut app, notch(0.0));
    pump(&mut bench, &mut app, notch(-40.0));
    let up = app.parts[0].tune;
    assert!(
        up.abs() > 0.5 && up.abs() < 3.0,
        "a notch is about a semitone: {up}"
    );
    pump(&mut bench, &mut app, notch(40.0));
    assert!(
        app.parts[0].tune.abs() < 0.02,
        "and back: {}",
        app.parts[0].tune
    );
}

#[test]
fn seventeen_bus_rows_edit_each_bus_on_its_own() {
    for size in [(1280.0, 1000.0), (1000.0, 1000.0), (700.0, 1000.0)] {
        let snap = EditorSnapshot {
            buses: buses(),
            groups: vec![EditorGroup::default()],
            ..EditorSnapshot::default()
        };
        let before = snap.buses[5].clone();
        let mut app = editor(snap, EditScope::Bus { part: 0, bus: 2 });
        let mut bench = Bench::new(size);
        rest(&mut bench, &mut app);

        let first = bench.rect("ed-0-bus-0");
        for n in 0..BUSES {
            let row = bench.rect(&format!("ed-0-bus-{n}"));
            assert_eq!((row.x, row.w), (first.x, first.w));
            assert!(
                (row.h - CONTROL).abs() < 0.01,
                "{size:?}: row {n} is {row:?}"
            );
            let cell = |what: &str| bench.rect(&format!("ed-0-bus-{n}-{what}"));
            let (vol, pan, s, m) = (cell("vol"), cell("pan"), cell("s"), cell("m"));
            assert!(
                vol.w > pan.w && pan.w > CONTROL,
                "{size:?}: {vol:?} {pan:?}"
            );
            assert!(vol.x + vol.w <= pan.x && pan.x + pan.w <= s.x && s.x < m.x);
            assert!(m.x + m.w <= row.x + row.w);
            let removable = bench.ui.rect(format!("ed-0-bus-{n}-rem")).is_some();
            assert_eq!(removable, n > 0, "the main bus stays");
        }

        // Bus 5's level: only that bus, one gesture, and its pan as it was.
        let done = edits(&drag(
            &mut bench,
            &mut app,
            "ed-0-bus-5-vol",
            Vec2::new(20.0, 0.0),
        ));
        assert!(!done.is_empty());
        for (tx, op) in &done {
            let EditOp::SetBusMix {
                bus,
                volume_db,
                pan,
            } = op
            else {
                panic!("{op:?}")
            };
            assert_eq!((*bus, *pan), (5, before.pan));
            assert!(*volume_db > before.volume_db);
            assert_eq!(*tx, done[0].0);
        }
        // And its pan, with its level as it was, in a gesture of its own.
        rest(&mut bench, &mut app);
        let panned = edits(&drag(
            &mut bench,
            &mut app,
            "ed-0-bus-5-pan",
            Vec2::new(10.0, 0.0),
        ));
        assert!(!panned.is_empty());
        for (tx, op) in &panned {
            let EditOp::SetBusMix {
                bus,
                volume_db,
                pan,
            } = op
            else {
                panic!("{op:?}")
            };
            assert_eq!((*bus, *volume_db), (5, before.volume_db));
            assert!(*pan > before.pan);
            assert_ne!(*tx, done[0].0);
        }

        rest(&mut bench, &mut app);
        let solo = edits(&drag(&mut bench, &mut app, "ed-0-bus-5-s", Vec2::ZERO));
        assert_eq!(solo[0].1, EditOp::SetBusSolo { bus: 5, solo: true });
        let gone = edits(&drag(&mut bench, &mut app, "ed-0-bus-5-rem", Vec2::ZERO));
        assert_eq!(gone[0].1, EditOp::RemoveBus { bus: 5 });
        // None of these selected the row they stand in.
        let scope = |app: &App| app.view.editor_selection.scope;
        assert_eq!(scope(&app), EditScope::Bus { part: 0, bus: 2 });
    }
}

#[test]
fn the_selected_bus_opens_under_its_row_and_its_output_is_a_list() {
    let mut snap = snapshot::sample_snapshot();
    snap.buses = buses();
    snap.buses[5].sends = vec![(0, 1, "Hall".into(), -12.0)];
    let mut effect = snap.effects[0].clone();
    effect.rack = EditorRack::Bus(5);
    snap.effects.push(effect);
    let mut app = editor(snap, EditScope::Bus { part: 0, bus: 0 });
    app.parts[0].mixer.stems = 16;
    let mut bench = Bench::new((1280.0, 1000.0));
    rest(&mut bench, &mut app);
    assert!(bench.ui.rect("ed-0-fxc-insp-fx-0").is_none());

    let r = bench.rect("ed-0-bus-5");
    let name = Vec2::new(r.x + CONTROL, r.y + r.h * 0.5);
    bench.click(name, &mut |ui| app::view(ui, &mut app).el);
    rest(&mut bench, &mut app);
    let picked = app.view.editor_selection;
    assert_eq!(picked.scope, EditScope::Bus { part: 0, bus: 5 });
    assert_eq!(picked.active_rack, EditorRack::Bus(5));
    let below = bench.rect("ed-0-bus-6").y;
    for id in ["ed-0-fxc-insp-fx-0", "ed-0-bus-5-send-0"] {
        let r = bench.rect(id);
        assert!(
            r.y > bench.rect("ed-0-bus-5").y && r.y + r.h <= below,
            "{id}: {r:?}"
        );
    }

    drag(&mut bench, &mut app, "ed-0-bus-5-out-sel", Vec2::ZERO);
    rest(&mut bench, &mut app);
    assert!(bench.ui.rect("ed-0-bus-5-out-sel:menu").is_some());
}

/// 220 groups with two zones each and one more in the first.
fn big() -> EditorSnapshot {
    let groups = (0..220).map(|index| EditorGroup {
        index,
        name: format!("Group {index}"),
        zone_count: 2,
        ..EditorGroup::default()
    });
    let zones = (0..441).map(|index| EditorZone {
        index,
        group: index / 2 % 220,
        sample_name: format!("Sample_{index:03}.wav"),
        ..EditorZone::default()
    });
    EditorSnapshot {
        library_name: "Big".into(),
        buses: buses(),
        groups: groups.collect(),
        zones: zones.collect(),
        ..EditorSnapshot::default()
    }
}

#[test]
fn the_tree_folds_by_its_heads_and_not_by_what_stands_beside_them() {
    let (mut ui, mut app) = (kontra_ui::ui(), editor(big(), EditScope::Part(0)));
    settle(&mut ui, &mut app);
    let shows = |ui: &Ui, id: &str| ui.rect(id).is_some();
    assert!(shows(&ui, "ed-0-tree-bus-0"));

    click(&mut ui, &mut app, "ed-0-tree-buses-head");
    assert!(!shows(&ui, "ed-0-tree-bus-0") && shows(&ui, "ed-0-tree-grp-0"));
    let folds = |buses, groups| TreeFolds { buses, groups };
    assert_eq!(app.view.tree_folds, folds(true, false));

    let actions = click(&mut ui, &mut app, "ed-0-tree-add-bus");
    assert!(matches!(edits(&actions)[..], [(_, EditOp::AddBus { .. })]));
    click(&mut ui, &mut app, "ed-0-edit-all-groups");
    click(&mut ui, &mut app, "ed-0-tree-add-grp");
    assert_eq!(app.view.tree_folds, folds(true, false));

    click(&mut ui, &mut app, "ed-0-tree-groups-head");
    assert!(
        !shows(&ui, "ed-0-tree-grp-0")
            && shows(&ui, "ed-0-tree-groups-head")
            && shows(&ui, "ed-0-tree-add-grp")
            && shows(&ui, "ed-0-tree-filter")
    );
    // The same folds in a new window on the same view.
    let mut ui = kontra_ui::ui();
    settle(&mut ui, &mut app);
    assert!(!shows(&ui, "ed-0-tree-bus-0") && !shows(&ui, "ed-0-tree-grp-0"));
    click(&mut ui, &mut app, "ed-0-tree-buses-head");
    assert!(shows(&ui, "ed-0-tree-bus-0"));
    assert_eq!(app.view.tree_folds, folds(false, true));
}

#[test]
fn a_big_tree_builds_only_what_its_window_shows() {
    let size = Size::new(1280.0, 820.0);
    let rows = |ui: &Ui| {
        let groups = (0..220).filter(|g| ui.rect(format!("ed-0-tree-grp-{g}")).is_some());
        groups.collect::<Vec<_>>()
    };
    let run = |ui: &mut Ui, app: &mut App, input: Input| frame_at(ui, app, size, input, 1.0 / 60.0);
    let nodes = |snap: EditorSnapshot| {
        let mut app = editor(snap, EditScope::Part(0));
        let mut ui = kontra_ui::ui();
        for _ in 0..10 {
            run(&mut ui, &mut app, Input::default());
        }
        (ui.scene().node_count, ui, app)
    };
    let mut half = big();
    half.groups.truncate(110);
    let (few, ..) = nodes(half);
    let (many, mut ui, mut app) = nodes(big());
    assert_eq!(few, many, "twice the groups are not one node more");

    let tree = ui.rect("ed-0-tree-scroll").expect("the tree");
    let most = (tree.h / CONTROL) as usize + 12;
    let zones_of_0 = big().zones.iter().filter(|z| z.group == 0).count() as f32;
    let mut seen = std::collections::BTreeSet::new();
    let over = Vec2::new(tree.x + tree.w * 0.3, tree.y + tree.h * 0.5);
    for _ in 0..200 {
        let shown = rows(&ui);
        assert!(
            shown.len() <= most,
            "{} rows in a window of {most}",
            shown.len()
        );
        // No gap: each group stands right under the one before; group 0 is open on its zones.
        let y = |g: &usize| ui.rect(format!("ed-0-tree-grp-{g}")).map(|r| r.y);
        let ys: Vec<f32> = shown.iter().filter_map(y).collect();
        for (g, y) in shown.iter().zip(ys.windows(2)) {
            let zones = if *g == 0 { zones_of_0 } else { 0.0 };
            let step = CONTROL * (1.0 + zones);
            assert!((y[1] - y[0] - step).abs() < 0.01, "a gap under group {g}");
        }
        seen.extend(shown);
        let input = Input {
            pointer: PointerInput {
                pos: Some(over),
                ..PointerInput::default()
            },
            wheel: Vec2::new(0.0, 120.0),
            ..Input::default()
        };
        run(&mut ui, &mut app, input);
    }
    for _ in 0..60 {
        run(&mut ui, &mut app, Input::default());
    }
    seen.extend(rows(&ui));
    assert_eq!(seen.len(), 220, "every group comes by");
    assert!(ui.rect("ed-0-tree-grp-219").is_some(), "down to the end");
}

#[test]
fn settings_stand_on_the_modal_plane_and_stay_readable() {
    for (name, look) in Look::PRESETS.iter().copied() {
        let t = look.kit();
        let dialog = ui::dialog(&t);
        assert!(
            dialog.color.audit_wcag().is_ok(),
            "{name}: dialog palette must pass WCAG audit: {:?}",
            dialog.color.audit_wcag()
        );
        let l = |c: Color| c.0.l;
        // What the shell paints its sheet with: audited elevated `Tone::Overlay` strictly above `Raised`.
        let face = dialog.tone(Tone::Overlay);
        assert_eq!(
            face,
            t.tone(Tone::Overlay),
            "{name}: preserves Overlay tone"
        );
        assert!(
            l(face) > l(dialog.tone(Tone::Raised))
                && l(dialog.tone(Tone::Raised)) > l(dialog.tone(Tone::Surface)),
            "{name}: dialog elevation ladder inverted: surface={} raised={} overlay={}",
            l(dialog.tone(Tone::Surface)),
            l(dialog.tone(Tone::Raised)),
            l(face)
        );
        for plane in [face, dialog.tone(Tone::Surface)] {
            for tone in [Tone::Ink, Tone::Dim] {
                let ratio = morf_kit::contrast_ratio(dialog.tone(tone), plane);
                assert!(ratio >= 4.5, "{name}: {tone:?} at {ratio}");
            }
        }
    }

    let mut bench = Bench::new((1280.0, 820.0));
    let mut app = App::default();
    app.shell.open(ShellModal::Settings);
    rest(&mut bench, &mut app);
    for _ in 0..30 {
        pump(&mut bench, &mut app, Input::default());
    }
    let r = bench.rect("settings");
    let px = bench.render(1.0);
    let dialog = ui::dialog(&app.look.kit());
    let modal = dialog.tone(Tone::Overlay).to_srgb_rgba8();
    // Under SettingsSpec::tabs, the entire Settings sheet stands cleanly on Plane::Modal
    // (probe inside the sheet's outer padding, clear of the footer Diagnostics/About links).
    let left_foot = pixel(&px, r.x + 6.0, r.y + r.h - 6.0);
    assert!(
        left_foot[0].abs_diff(modal[0]) <= 1,
        "settings sheet left foot {left_foot:?} is not modal {modal:?}"
    );
    let right_foot = pixel(&px, r.x + r.w - 6.0, r.y + r.h - 6.0);
    assert!(
        right_foot[0].abs_diff(modal[0]) <= 1,
        "settings sheet right foot {right_foot:?} is not modal {modal:?}"
    );
}
