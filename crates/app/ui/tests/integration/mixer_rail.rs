//! Exercise the Sound rail through the editor's real hit targets and rendered meters.
use kontra_design::Look;
use kontra_protocol::edit::{EditOp, EditScope, EditorEffectSlot, EditorPillar, EditorRack};
use kontra_protocol::mixer::MixerStrip;
use kontra_ui::app::{self, Action, App, Part, PartTab};
use morf::prelude::*;
use morf_kit::testing::{Bench, centre, pixel};

use crate::snapshot;

fn session(size: (f32, f32)) -> (Bench, App) {
    let mut bench = Bench::new(size);
    Look::GRAPHITE.sync(&mut bench.ui);
    let mut app = App::default();
    app.view.browser_hidden = true;
    app.view.keys_hidden = true;
    let mut snap = snapshot::sample_snapshot();
    snap.effects.push(EditorEffectSlot {
        rack: EditorRack::Bus(0),
        slot: 3,
        kind: "Delay".into(),
        empty: false,
        ..EditorEffectSlot::default()
    });
    let mut part = Part {
        name: "Mega Synth".into(),
        open: true,
        output: 2,
        tab: PartTab::Editor,
        editor: Some(snap),
        level: vec![[0.9, 0.9], [0.8, 0.8], [0.5, 0.0]],
        ..Part::default()
    };
    part.mixer.stems = 3;
    part.mixer.strips.push(MixerStrip {
        bus: Some(0),
        meter_bus: Some(1),
        ..MixerStrip::default()
    });
    app.parts.push(part);
    app.view.editor_selection.scope = EditScope::Group { part: 0, group: 0 };
    app.view.editor_selection.pillar = EditorPillar::SignalFlow;
    settle(&mut bench, &mut app);
    (bench, app)
}

fn settle(bench: &mut Bench, app: &mut App) {
    for _ in 0..4 {
        bench.frame(Input::default(), &mut |ui| app::view(ui, app).el);
    }
}

fn gesture(bench: &mut Bench, app: &mut App, id: &str, dx: f32, dy: f32) -> Vec<EditOp> {
    let mut ops = vec![];
    let from = centre(bench.rect(id));
    let to = Vec2::new(from.x + dx, from.y + dy);
    let mut view = |ui: &mut Ui| {
        let r = app::view(ui, app);
        for action in r.changed {
            if let Action::Edit { part: 0, op, .. } = action {
                ops.push(op);
            }
        }
        r.el
    };
    bench.hover(from, &mut view);
    bench.press(from, &mut view);
    if dx != 0.0 || dy != 0.0 {
        bench.move_held(to, false, &mut view);
    }
    bench.release(to, &mut view);
    settle(bench, app);
    ops
}

fn capture(bench: &mut Bench, mode: &str) -> Result<(), Box<dyn std::error::Error>> {
    let Some(dir) = std::env::var_os("KONTRA_MIXER_SHOTS").map(std::path::PathBuf::from) else {
        return Ok(());
    };
    std::fs::create_dir_all(&dir)?;
    let (w, h) = bench.size;
    let file = std::fs::File::create(dir.join(format!("mixer-{mode}-{w}x{h}.png")))?;
    let image = bench.render(2.0);
    let mut png = png::Encoder::new(std::io::BufWriter::new(file), image.width(), image.height());
    png.set_color(png::ColorType::Rgba);
    png.set_depth(png::BitDepth::Eight);
    png.write_header()?.write_image_data(image.data())?;
    Ok(())
}

#[test]
fn rail_meters_the_assigned_stereo_pair_and_keeps_the_route_in_view()
-> Result<(), Box<dyn std::error::Error>> {
    for size in [(1000.0, 700.0), (1280.0, 820.0)] {
        let (mut bench, mut app) = session(size);
        let rail = bench.rect("ed-0-sf-out");
        let fader = bench.rect("ed-0-sf-out-bus-0-volume");
        let route = bench.rect("ed-0-sf-out-bus-0-output");
        assert!(fader.h > 120.0 && fader.h > fader.w, "{size:?} {fader:?}");
        assert!(
            route.y > fader.y + fader.h && route.y + route.h <= size.1 + 1.0,
            "{size:?} {route:?}"
        );
        assert!(
            rail.x + rail.w <= size.0 + 1.0 && rail.w >= fader.w,
            "{size:?} {rail:?}"
        );
        let sample = |b: &mut Bench| {
            let image = b.render(1.0);
            [0.25, 0.75].map(|x| pixel(&image, fader.x + x * fader.w, fader.y + fader.h * 0.55))
        };
        capture(&mut bench, "channel")?;
        let live = sample(&mut bench);
        for part in &mut app.parts {
            part.mixer.strips.clear();
        }
        settle(&mut bench, &mut app);
        let idle = sample(&mut bench);
        assert_ne!(live[0], idle[0], "left channel should light");
        assert_eq!(live[1], idle[1], "silent right channel should stay dark");
        gesture(&mut bench, &mut app, "ed-0-sf-out-all", 0.0, 0.0);
        capture(&mut bench, "all")?;
    }
    Ok(())
}

#[test]
fn compare_and_edit_channels_without_rerouting_the_group() {
    let (mut bench, mut app) = session((1000.0, 700.0));
    let original = app.view.editor_selection.scope;
    assert!(gesture(&mut bench, &mut app, "ed-0-sf-out-next", 0.0, 0.0).is_empty());
    let solo = gesture(&mut bench, &mut app, "ed-0-sf-out-bus-1-solo", 0.0, 0.0);
    assert!(
        solo.contains(&EditOp::SetBusSolo { bus: 1, solo: true }),
        "{solo:?}"
    );
    let level = gesture(&mut bench, &mut app, "ed-0-sf-out-bus-1-volume", 0.0, 24.0);
    assert!(level.iter().any(|op| matches!(op, EditOp::SetBusMix { bus: 1, volume_db, pan } if *volume_db != -6.0 && *pan == 0.0)), "{level:?}");
    let pan = gesture(&mut bench, &mut app, "ed-0-sf-out-bus-1-pan", 20.0, 0.0);
    assert!(pan.iter().any(|op| matches!(op, EditOp::SetBusMix { bus: 1, volume_db, pan } if *volume_db == -6.0 && *pan != 0.0)), "{pan:?}");
    assert!(gesture(&mut bench, &mut app, "ed-0-sf-out-all", 0.0, 0.0).is_empty());
    let curve = bench.rect("ed-0-sf-lfo-0-0-curve");
    let filter = bench.rect("ed-0-sf-filter:0");
    assert!(
        curve.w >= kontra_design::CONTROL * 4.0 && curve.x + curve.w <= filter.x + 0.5,
        "{curve:?} {filter:?}"
    );
    assert!(bench.ui.rect("ed-0-sf-out-main-strip").is_none());
    let a = bench.rect("ed-0-sf-out-bus-0-volume");
    let b = bench.rect("ed-0-sf-out-bus-1-volume");
    assert!(
        a.x + a.w < b.x && b.x + b.w <= 1000.0 && a.y == b.y && a.h == b.h,
        "{a:?} {b:?}"
    );
    assert!(gesture(&mut bench, &mut app, "ed-0-sf-out-bus-0-title", 0.0, 0.0).is_empty());
    assert!(bench.ui.rect("ed-0-sf-out-bus-1-volume").is_none());
    assert_eq!(app.view.editor_selection.scope, original);
}

#[test]
fn bus_effect_send_and_output_address_the_bus_rack() {
    let (mut bench, mut app) = session((1280.0, 820.0));
    let bypass = gesture(
        &mut bench,
        &mut app,
        "ed-0-sf-out-bus-0-fx-3-bypass",
        0.0,
        0.0,
    );
    assert!(
        bypass.contains(&EditOp::SetEffectBypass {
            scope: EditScope::Rack {
                part: 0,
                rack: EditorRack::Bus(0)
            },
            slot: 3,
            bypassed: true,
        }),
        "{bypass:?}"
    );
    let send = gesture(&mut bench, &mut app, "ed-0-sf-out-bus-0-send-0", 18.0, 0.0);
    assert!(send.iter().any(|op| matches!(op, EditOp::SetBusSend { bus: 0, send: 0, level_db } if *level_db != -12.0)), "{send:?}");
    gesture(&mut bench, &mut app, "ed-0-sf-out-bus-0-output", 0.0, 0.0);
    assert!(bench.ui.rect("ed-0-sf-out-bus-0-output:3").is_none());
    let route = gesture(&mut bench, &mut app, "ed-0-sf-out-bus-0-output:2", 0.0, 0.0);
    assert!(
        route.contains(&EditOp::SetBusOutput { bus: 0, output: 2 }),
        "{route:?}"
    );
}

#[test]
fn graph_keeps_the_bank_and_the_channel_in_reach() -> Result<(), Box<dyn std::error::Error>> {
    for size in [(1000., 700.), (1280., 820.)] {
        let (mut bench, mut app) = session(size);
        let selection = EditScope::Zone {
            part: 0,
            group: 0,
            zone: 0,
        };
        for (button, mode) in [("ed-0-sf-graph", "graph"), ("ed-0-sf-out-all", "graph-all")] {
            assert!(gesture(&mut bench, &mut app, button, 0., 0.).is_empty());
            if mode == "graph" {
                gesture(&mut bench, &mut app, "ed-0-sf-sample-next", 0., 0.);
                assert_eq!(
                    app.view.editor_selection.scope,
                    EditScope::Zone {
                        part: 0,
                        group: 0,
                        zone: 0
                    }
                );
                assert!(bench.ui.rect("ed-0-z-0-pan").is_some());
            }
            capture(&mut bench, mode)?;
            assert_eq!(app.view.editor_selection.scope, selection);
            let graph = bench.rect("ed-0-sf-graph-view");
            let source = bench.rect("ed-0-sf-graph-grp-0");
            let dest = bench.rect("ed-0-sf-graph-dest-0");
            let tune = bench.rect("ed-0-sf-grp-0-tune");
            let gain = bench.rect("ed-0-sf-grp-0-vol");
            assert!(
                tune.x + tune.w <= graph.x + graph.w + 0.5 && gain.x >= dest.x + dest.w,
                "{size:?} {mode} {graph:?} {gain:?} {dest:?} {tune:?}"
            );
            assert!(source.x + source.w <= dest.x);
            assert!(bench.ui.rect("ed-0-sf-graph-out-main").is_none());
            gesture(&mut bench, &mut app, "ed-0-sf-graph-routes", 0., 0.);
            let bus = bench.rect("ed-0-sf-graph-bus-0");
            let main = bench.rect("ed-0-sf-graph-out-main");
            assert!(
                source.x + source.w <= bus.x && bus.x + bus.w <= main.x,
                "{source:?} {bus:?} {main:?}"
            );
            let bank = bench.rect("ed-0-sf-bank");
            let strip = bench.rect("ed-0-sf-out-bus-0-strip");
            let stem = bench.rect("ed-0-sf-graph-out-stem-1");
            assert!(main.y + main.h <= stem.y, "{main:?} {stem:?}");
            gesture(&mut bench, &mut app, "ed-0-sf-graph-routes", 0., 0.);
            assert!(graph.w > 0. && bank.w > 0. && bank.y > graph.y);
            assert!(
                bank.x + bank.w <= strip.x + 0.5,
                "{size:?} {mode} {bank:?} {strip:?}"
            );
            assert!(
                (bank.w - graph.w).abs() < kontra_design::CONTROL,
                "{bank:?} {graph:?}"
            );
            assert!(bank.y + bank.h <= size.1 + 0.5, "{size:?} {mode} {bank:?}");
        }
        gesture(&mut bench, &mut app, "ed-0-sf-graph", 0., 0.);
        assert!(bench.ui.rect("ed-0-sf-graph-view").is_none());
        assert!(bench.ui.rect("ed-0-sf-grp-0-vol").is_some());
    }
    Ok(())
}

#[test]
fn protected_outputs_cannot_be_reassigned() {
    let (mut bench, mut app) = session((1000.0, 700.0));
    let id = "ed-0-sf-out-bus-0-output";
    for (output, stems, pair) in [(0xfd, 3, 2), (0xfe, 3, 2), (0, 0, 2), (0, 3, 16)] {
        for part in &mut app.parts {
            part.output = pair;
            part.mixer.stems = stems;
            if let Some(bus) = part.editor.as_mut().and_then(|e| e.buses.first_mut()) {
                bus.output = output;
            }
        }
        settle(&mut bench, &mut app);
        assert!(gesture(&mut bench, &mut app, id, 0.0, 0.0).is_empty());
        assert!(bench.ui.rect(format!("{id}:menu")).is_none());
    }
}

#[test]
fn bus_title_keeps_sound_open_and_effects_select_the_exact_rack() {
    let (mut bench, mut app) = session((1000.0, 700.0));
    let original = app.view.editor_selection.scope;
    gesture(&mut bench, &mut app, "ed-0-sf-out-bus-0-title", 0.0, 0.0);
    assert_eq!(app.view.editor_selection.scope, original);
    assert!(bench.ui.rect("ed-0-sf-bank").is_some());
    gesture(&mut bench, &mut app, "ed-0-sf-out-choose:0", 0.0, 0.0);
    gesture(&mut bench, &mut app, "ed-0-sf-out-bus-0-fx-3", 0.0, 0.0);
    let selection = app.view.editor_selection;
    assert_eq!(selection.pillar, EditorPillar::Processing);
    assert_eq!(selection.active_rack, EditorRack::Bus(0));
    assert_eq!(selection.rack_fx_slot, 3);
    assert!(bench.ui.rect("ed-0-fxc-rack-card-3").is_some());
}

#[test]
fn all_pages_to_the_instrument_and_edits_its_parallel_rack() {
    let (mut bench, mut app) = session((1000.0, 700.0));
    for editor in app.parts.iter_mut().filter_map(|p| p.editor.as_mut()) {
        editor.effects.push(EditorEffectSlot {
            rack: EditorRack::Sends,
            slot: 2,
            kind: "Delay".into(),
            empty: false,
            ..EditorEffectSlot::default()
        });
    }
    for action in ["all", "next"] {
        gesture(
            &mut bench,
            &mut app,
            &format!("ed-0-sf-out-{action}"),
            0.0,
            0.0,
        );
    }
    assert!(bench.ui.rect("ed-0-sf-out-bus-0-strip").is_none());
    for rack in ["ins", "snd", "mst"] {
        assert!(
            bench
                .ui
                .rect(format!("ed-0-sf-out-main-{rack}-add"))
                .is_some()
        );
    }
    let ops = gesture(
        &mut bench,
        &mut app,
        "ed-0-sf-out-main-snd-fx-2-bypass",
        0.0,
        0.0,
    );
    assert!(
        ops.contains(&EditOp::SetEffectBypass {
            scope: EditScope::Rack {
                part: 0,
                rack: EditorRack::Sends
            },
            slot: 2,
            bypassed: true
        }),
        "{ops:?}"
    );
}

#[test]
fn mixer_resizes_collapses_and_restores_without_touching_audio() {
    let (mut bench, mut app) = session((1280., 820.));
    let width = bench.rect("ed-0-sf-out").w;
    assert!(gesture(&mut bench, &mut app, "ed-0-sf-out-edge", -45., 0.).is_empty());
    let wide = bench.rect("ed-0-sf-out").w;
    assert!(wide > width, "{wide} {width}");
    assert!(gesture(&mut bench, &mut app, "ed-0-sf-mixer", 0., 0.).is_empty());
    assert!(bench.ui.rect("ed-0-sf-out").is_none());
    gesture(&mut bench, &mut app, "ed-0-sf-mixer", 0., 0.);
    assert_eq!(bench.rect("ed-0-sf-out").w, wide);
    gesture(&mut bench, &mut app, "ed-0-sf-out-all", 0., 0.);
    assert!(gesture(&mut bench, &mut app, "ed-0-sf-expand", 0., 0.).is_empty());
    assert!(bench.ui.rect("ed-0-sf-bank").is_none());
    assert!(bench.ui.rect("ed-0-sf-out").is_none());
    gesture(&mut bench, &mut app, "ed-0-sf-expand", 0., 0.);
    assert!(bench.ui.rect("ed-0-sf-out-bus-0-empty-0").is_none());
    let a = bench.rect("ed-0-sf-out-bus-0-fx-3");
    let b = bench.rect("ed-0-sf-out-bus-1-empty-3");
    assert_eq!(a.y, b.y);
    assert_eq!(a.h, b.h);
    for size in [(1000., 700.), (1600., 900.), (1280., 820.)] {
        bench.size = size;
        settle(&mut bench, &mut app);
        let rail = bench.rect("ed-0-sf-out");
        let bank = bench.rect("ed-0-sf-bank");
        assert!(
            rail.x + rail.w <= size.0 + 0.5 && bank.x + bank.w <= rail.x && bank.w > 0.,
            "{size:?} {rail:?} {bank:?}"
        );
    }
}

#[test]
fn routes_follow_send_destinations_and_hidden_mixer_keeps_requested_channel() {
    let (mut bench, mut app) = session((1280., 820.));
    for snap in app.parts.iter_mut().filter_map(|p| p.editor.as_mut()) {
        snap.buses.push(kontra_protocol::edit::EditorBus {
            index: 2,
            name: "Echo".into(),
            ..Default::default()
        });
        if let Some(bus) = snap.buses.first_mut() {
            bus.sends = vec![(0, 2, "Echo".into(), -12.)];
        }
    }
    settle(&mut bench, &mut app);
    gesture(&mut bench, &mut app, "ed-0-sf-graph", 0., 0.);
    gesture(&mut bench, &mut app, "ed-0-sf-graph-routes", 0., 0.);
    assert!(bench.ui.rect("ed-0-sf-graph-bus-2").is_some());
    gesture(&mut bench, &mut app, "ed-0-sf-graph-routes", 0., 0.);
    gesture(&mut bench, &mut app, "ed-0-sf-mixer", 0., 0.);
    app.view.editor_selection.scope = EditScope::Group { part: 0, group: 1 };
    settle(&mut bench, &mut app);
    assert!(gesture(&mut bench, &mut app, "ed-0-sf-graph-dest-0", 0., 0.).is_empty());
    assert!(bench.ui.rect("ed-0-sf-out-bus-0-strip").is_some());
    assert_eq!(
        app.view.editor_selection.scope,
        EditScope::Group { part: 0, group: 1 }
    );
}

#[test]
fn narrow_browser_and_tree_leave_a_scrollable_bank() {
    let (mut bench, mut app) = session((1000., 700.));
    app.view.browser_hidden = false;
    settle(&mut bench, &mut app);
    gesture(&mut bench, &mut app, "ed-0-sf-out-all", 0., 0.);
    for size in [(1000., 700.), (820., 640.)] {
        bench.size = size;
        settle(&mut bench, &mut app);
        let rail = bench.rect("ed-0-sf-out");
        let curve = bench.rect("ed-0-sf-lfo-0-0-curve");
        assert!(
            curve.w > 0. && rail.x + rail.w <= size.0 + 0.5,
            "{size:?} {curve:?} {rail:?}"
        );
    }
}

#[test]
fn graph_mix_and_sample_gestures_keep_their_targets() {
    let (mut bench, mut app) = session((1280., 820.));
    assert!(gesture(&mut bench, &mut app, "ed-0-sf-sample-zone-0", 0., 0.).is_empty());
    let scope = EditScope::Zone {
        part: 0,
        group: 0,
        zone: 0,
    };
    assert_eq!(app.view.editor_selection.scope, scope);
    gesture(&mut bench, &mut app, "ed-0-sf-graph", 0., 0.);
    let changes = gesture(&mut bench, &mut app, "ed-0-sf-grp-1-pan", 18., 0.);
    assert!(
        changes
            .iter()
            .any(|op| matches!(op, EditOp::SetGroupGainPanTune { group: 1, .. })),
        "{changes:?}"
    );
    assert_eq!(app.view.editor_selection.scope, scope);
    app.view.editor_selection.edit_all_groups = true;
    settle(&mut bench, &mut app);
    let changes = gesture(&mut bench, &mut app, "ed-0-sf-grp-1-pan", -20., 0.);
    for id in [0, 1] {
        assert!(
            changes
                .iter()
                .any(|op| matches!(op,EditOp::SetGroupGainPanTune{group,..} if *group==id)),
            "{changes:?}"
        );
    }
}
