//! Headless MORF `Bench` integration tests for Wave 12 lane W12-3:
//! Vital / Serum 2 / Modulith live-thumbnail Modulator Dock, single Precision Editor,
//! KURV drag-to-modulate with 24 px magnetic Smart Snap, depth badge drag/inspect/remove,
//! and FX parameter modulation targets (`fx:<slot>:<param>`).

use kontra_protocol::edit::{
    EditOp, EditScope, EditorEffectSlot, EditorLfo, EditorModRoute, EditorParam, EditorPillar,
    EditorRack,
};
use kontra_ui::app::{self, Action, App, Part, PartTab};
use morf::prelude::*;
use morf_kit::testing::{Bench, centre};

use crate::snapshot::sample_snapshot;

fn mod_studio_app(lfo_count: usize, routes: &[(&str, &str, f32)]) -> App {
    let mut snap = sample_snapshot();
    const WAVE_NAMES: [&str; 5] = ["Sine", "Triangle", "Saw", "Ramp", "Square"];
    if let Some(group0) = snap.groups.first_mut() {
        group0.lfos = (0..lfo_count)
            .map(|i| EditorLfo {
                index: i,
                wave: (i % 5) as u8,
                wave_name: WAVE_NAMES.get(i % 5).copied().unwrap_or("Sine").into(),
                rate_hz: 0.5 + i as f32 * 0.4,
                fade_ms: if i % 2 == 0 { 0.0 } else { 120.0 },
                phase: (i as f32 * 0.125) % 1.0,
                free_clock: i % 2 == 0,
                synced: false,
                curve: Vec::new(),
            })
            .collect();
    }
    // Ensure Group 0 slot 1 has an Overdrive with a Drive parameter for FX mod target tests.
    snap.effects.push(EditorEffectSlot {
        rack: EditorRack::Group(0),
        slot: 1,
        kind: "Overdrive".into(),
        empty: false,
        bypassed: false,
        params: vec![
            EditorParam {
                id: 0,
                name: "Drive".into(),
                norm: 0.45,
                default_norm: 0.35,
                display: "45%".into(),
                pinned: false,
                ..EditorParam::default()
            },
            EditorParam {
                id: 1,
                name: "Mix".into(),
                norm: 1.0,
                default_norm: 1.0,
                display: "100%".into(),
                pinned: false,
                ..EditorParam::default()
            },
        ],
        ..EditorEffectSlot::default()
    });
    snap.mod_routes = routes
        .iter()
        .enumerate()
        .map(|(index, &(source, target, depth))| EditorModRoute {
            index,
            group: 0,
            source: source.into(),
            target: target.into(),
            depth,
            bypassed: false,
            telemetry_slot: None,
            script_driven: false,
        })
        .collect();

    let mut app = App::default();
    app.view.browser_hidden = true;
    app.view.keys_hidden = true;
    app.parts.push(Part {
        name: "Mod Studio Synth".into(),
        open: true,
        tab: PartTab::Editor,
        editor: Some(snap),
        ..Part::default()
    });
    app.view.editor_selection.scope = EditScope::Group { part: 0, group: 0 };
    app.view.editor_selection.pillar = EditorPillar::Modulation;
    app
}

fn pump(bench: &mut Bench, app: &mut App, input: Input) -> Vec<Action> {
    let mut actions = Vec::new();
    bench.frame(input, &mut |ui| {
        let resp = app::view(ui, app);
        actions.extend(resp.changed);
        resp.el
    });
    actions
}

fn save_shot(bench: &mut Bench, dir: &str, name: &str) {
    let pix = bench.render(2.0);
    let _ = std::fs::create_dir_all(dir);
    if let Ok(file) = std::fs::File::create(format!("{dir}/{name}")) {
        let mut enc = png::Encoder::new(std::io::BufWriter::new(file), pix.width(), pix.height());
        enc.set_color(png::ColorType::Rgba);
        enc.set_depth(png::BitDepth::Eight);
        if let Ok(mut w) = enc.write_header() {
            let _ = w.write_image_data(pix.data());
        }
    }
}

fn settle(bench: &mut Bench, app: &mut App) {
    for _ in 0..3 {
        let _ = pump(bench, app, Input::default());
    }
}

fn click_id(bench: &mut Bench, app: &mut App, id: &str) -> Vec<Action> {
    let at = centre(bench.rect(id));
    let mut out = Vec::new();
    bench.hover(at, &mut |ui| {
        let resp = app::view(ui, app);
        out.extend(resp.changed);
        resp.el
    });
    bench.press(at, &mut |ui| {
        let resp = app::view(ui, app);
        out.extend(resp.changed);
        resp.el
    });
    bench.release(at, &mut |ui| {
        let resp = app::view(ui, app);
        out.extend(resp.changed);
        resp.el
    });
    let _ = pump(bench, app, Input::default());
    out
}

#[test]
fn dock_displays_sixteen_lfos_without_crowding_and_switches_single_precision_editor() {
    for size in [(1000.0, 700.0), (1280.0, 820.0)] {
        let mut bench = Bench::new(size);
        let mut app = mod_studio_app(
            16,
            &[
                ("LFO 1", "Filter Cutoff", 0.45),
                ("LFO 2", "fx:1:drive", -0.35),
                ("Amp Env", "Pitch", 0.20),
            ],
        );
        settle(&mut bench, &mut app);

        let dock = bench.rect("ed-0-mod-dock-scroll");
        assert!(dock.w > 400.0 && dock.h >= 50.0, "{size:?}: {dock:?}");

        // Both rows must be usable without scrolling, including double-digit selectors.
        let mut previous = Vec::<morf::Rect>::new();
        for i in 0..16 {
            let tile = bench.rect(&format!("ed-0-mod-tile-lfo-{i}"));
            assert!(tile.w > 40.0 && tile.h > 0.0, "{size:?} LFO {i}: {tile:?}");
            assert!(
                tile.x >= dock.x
                    && tile.x + tile.w <= dock.x + dock.w + 0.5
                    && tile.y >= dock.y
                    && tile.y + tile.h <= dock.y + dock.h + 0.5,
                "{tile:?} outside {dock:?}"
            );
            assert!(
                previous
                    .iter()
                    .all(|r| tile.x >= r.x + r.w - 0.5 || tile.y >= r.y + r.h - 0.5)
            );
            previous.push(tile);
        }

        // Only the selected modulator (LFO 1 by default) renders its full precision curve editor.
        let lfo0_curve = bench.rect("ed-0-mod-lfo-0-curve");
        assert!(
            lfo0_curve.w > 300.0 && lfo0_curve.h >= 120.0,
            "{size:?} precision LFO 1 curve: {lfo0_curve:?}"
        );
        assert!(bench.ui.rect("ed-0-mod-lfo-3-curve").is_none());

        let _ = click_id(&mut bench, &mut app, "ed-0-mod-tile-lfo-15");
        settle(&mut bench, &mut app);
        assert!(bench.ui.rect("ed-0-mod-lfo-15-curve").is_some());
        assert!(bench.ui.rect("ed-0-mod-lfo-0-curve").is_none());

        // Clicking LFO 4 switches the single precision editor to LFO 4.
        let _ = click_id(&mut bench, &mut app, "ed-0-mod-tile-lfo-3");
        settle(&mut bench, &mut app);
        let lfo3_curve = bench.rect("ed-0-mod-lfo-3-curve");
        assert!(
            lfo3_curve.w > 300.0 && lfo3_curve.h >= 120.0,
            "{size:?} precision LFO 4 curve: {lfo3_curve:?}"
        );
        assert!(bench.ui.rect("ed-0-mod-lfo-0-curve").is_none());

        // Clicking Amp Env tile opens the precision AHDSR editor with all 5 fields on one clean band.
        // Scroll the tile strip right if Amp Env tile is past the right edge of the viewport.
        if let Some(env_tile) = bench.ui.rect("ed-0-mod-tile-env")
            && env_tile.x + env_tile.w > dock.x + dock.w
        {
            bench
                .ui
                .set_scroll_x("ed-0-mod-dock-scroll", env_tile.x - dock.x);
            settle(&mut bench, &mut app);
        }
        let _ = click_id(&mut bench, &mut app, "ed-0-mod-tile-env");
        settle(&mut bench, &mut app);
        let env_curve = bench.rect("ed-0-mod-env-curve");
        assert!(
            env_curve.w > 300.0 && env_curve.h >= 120.0,
            "{size:?} precision Env curve: {env_curve:?}"
        );
        for field in ["a", "h", "d", "s", "r"] {
            let r = bench.rect(&format!("ed-0-mod-env-{field}"));
            assert!(
                r.y >= env_curve.y + env_curve.h - 1.0 && r.w > 40.0,
                "{size:?} env field {field} ({r:?}) must sit cleanly beneath curve ({env_curve:?})"
            );
        }

        // Render pixels to confirm zero layout/paint panics at both viewports.
        let pix = bench.render(1.0);
        assert!(pix.width() > 0 && pix.height() > 0);
        if let Ok(dir) = std::env::var("KONTRA_W12_3_SHOTS") {
            let tag = format!("{}x{}", size.0 as u32, size.1 as u32);
            save_shot(&mut bench, &dir, &format!("w12-3-amp-env-{tag}.png"));
            // Also capture LFO 1 selected with 16 LFOs visible in the dock.
            bench.ui.set_scroll_x("ed-0-mod-dock-scroll", 0.0);
            settle(&mut bench, &mut app);
            let _ = click_id(&mut bench, &mut app, "ed-0-mod-tile-lfo-0");
            settle(&mut bench, &mut app);
            save_shot(&mut bench, &dir, &format!("w12-3-16lfos-{tag}.png"));
            let _ = click_id(&mut bench, &mut app, "ed-0-mod-lfo-0-wave");
            settle(&mut bench, &mut app);
            save_shot(&mut bench, &dir, &format!("shapes-{tag}.png"));
        }
    }
}

#[test]
fn kurv_drag_smart_snap_and_depth_badge_emit_real_edit_ops() {
    let mut bench = Bench::new((1280.0, 820.0));
    let mut app = mod_studio_app(
        4,
        &[
            ("LFO 1", "Filter Cutoff", 0.45),
            ("LFO 2", "fx:1:drive", 0.35),
        ],
    );
    settle(&mut bench, &mut app);

    // 1. Drag LFO 1's `+` handle (`ed-0-mod-src-pill-0`) to 12 px below Pan (`ed-0-mod-tgt-pill-1`,
    //    within the 24 px magnetic Smart Snap reach) -> emits EditOp::AddModRoute for Pan.
    let from = centre(bench.rect("ed-0-mod-src-pill-0"));
    let pan = bench.rect("ed-0-mod-tgt-pill-1");
    let near_pan = Vec2::new(pan.x + pan.w * 0.5, pan.y + pan.h + 12.0);
    let mut drag_out = Vec::new();
    bench.hover(from, &mut |ui| {
        let r = app::view(ui, &mut app);
        drag_out.extend(r.changed);
        r.el
    });
    bench.press(from, &mut |ui| {
        let r = app::view(ui, &mut app);
        drag_out.extend(r.changed);
        r.el
    });
    for _ in 0..3 {
        bench.move_held(near_pan, false, &mut |ui| {
            let r = app::view(ui, &mut app);
            drag_out.extend(r.changed);
            r.el
        });
    }
    if let Ok(dir) = std::env::var("KONTRA_W12_3_SHOTS") {
        save_shot(&mut bench, &dir, "w12-3-drag-snap-1280x820.png");
    }
    bench.release(near_pan, &mut |ui| {
        let r = app::view(ui, &mut app);
        drag_out.extend(r.changed);
        r.el
    });
    assert!(
        drag_out.iter().any(|a| matches!(
            a,
            Action::Edit {
                part: 0,
                op: EditOp::AddModRoute {
                    group: 0,
                    source,
                    target,
                    ..
                },
                ..
            } if source == "LFO 1" && target == "Pan"
        )),
        "magnetic Smart Snap drop 12 px near Pan must emit AddModRoute(LFO 1 -> Pan): {drag_out:?}"
    );

    // 2. Drag LFO 1's `+` handle directly onto the Group FX Drive quick target (`fx:1:drive`) ->
    //    emits EditOp::AddModRoute targeting `fx:1:drive`.
    let fx_drive = centre(bench.rect("ed-0-mod-tgt-fx-0"));
    let mut fx_out = Vec::new();
    bench.hover(from, &mut |ui| {
        let r = app::view(ui, &mut app);
        fx_out.extend(r.changed);
        r.el
    });
    bench.press(from, &mut |ui| {
        let r = app::view(ui, &mut app);
        fx_out.extend(r.changed);
        r.el
    });
    for _ in 0..3 {
        bench.move_held(fx_drive, false, &mut |ui| {
            let r = app::view(ui, &mut app);
            fx_out.extend(r.changed);
            r.el
        });
    }
    bench.release(fx_drive, &mut |ui| {
        let r = app::view(ui, &mut app);
        fx_out.extend(r.changed);
        r.el
    });
    assert!(
        fx_out.iter().any(|a| matches!(
            a,
            Action::Edit {
                part: 0,
                op: EditOp::AddModRoute {
                    group: 0,
                    source,
                    target,
                    ..
                },
                ..
            } if source == "LFO 1" && target == "fx:1:drive"
        )),
        "dragging LFO 1 onto FX Drive target must emit AddModRoute(fx:1:drive): {fx_out:?}"
    );

    // 3. Vertically dragging the right-edge `mod_depth_badge` on Filter Cutoff (`ed-0-mod-tgt-pill-3-mod-0`)
    //    emits `EditOp::SetModRouteDepth`.
    let badge = centre(bench.rect("ed-0-mod-tgt-pill-3-mod-0"));
    let badge_up = Vec2::new(badge.x, badge.y - 36.0);
    let mut badge_out = Vec::new();
    bench.hover(badge, &mut |ui| {
        let r = app::view(ui, &mut app);
        badge_out.extend(r.changed);
        r.el
    });
    bench.press(badge, &mut |ui| {
        let r = app::view(ui, &mut app);
        badge_out.extend(r.changed);
        r.el
    });
    bench.move_held(badge_up, false, &mut |ui| {
        let r = app::view(ui, &mut app);
        badge_out.extend(r.changed);
        r.el
    });
    bench.release(badge_up, &mut |ui| {
        let r = app::view(ui, &mut app);
        badge_out.extend(r.changed);
        r.el
    });
    assert!(
        badge_out.iter().any(|a| matches!(
            a,
            Action::Edit {
                part: 0,
                op: EditOp::SetModRouteDepth {
                    group: 0,
                    route: 0,
                    depth,
                },
                ..
            } if *depth > 0.45
        )),
        "dragging mod_depth_badge upward must emit SetModRouteDepth > 0.45: {badge_out:?}"
    );
}

#[test]
fn add_lfo_button_and_routes_filter_toggle_work() {
    let mut bench = Bench::new((1280.0, 820.0));
    let mut app = mod_studio_app(
        2,
        &[("LFO 1", "Filter Cutoff", 0.5), ("LFO 2", "Pan", -0.3)],
    );
    settle(&mut bench, &mut app);

    // Clicking [+ LFO] emits AddLfo.
    let acts = click_id(&mut bench, &mut app, "ed-0-mod-lfo-add");
    assert!(acts.iter().any(|a| matches!(
        a,
        Action::Edit {
            part: 0,
            op: EditOp::AddLfo { group: 0, .. },
            ..
        }
    )));

    // Both routes are visible in "All" mode; toggling "Selected" filters to the active modulator.
    let _ = click_id(&mut bench, &mut app, "ed-0-mod-tile-lfo-0");
    settle(&mut bench, &mut app);
    assert!(bench.ui.rect("ed-0-mod-r-0-row").is_some());
    assert!(bench.ui.rect("ed-0-mod-r-1-row").is_some());

    let _ = click_id(&mut bench, &mut app, "ed-0-mod-filter:1");
    settle(&mut bench, &mut app);
    assert!(bench.ui.rect("ed-0-mod-r-0-row").is_some());
    assert!(bench.ui.rect("ed-0-mod-r-1-row").is_none());
}

#[test]
fn mod_unified_navigator_route_badge_sync_and_active_group_macro_binding() {
    use kontra_design::Look as KontraLook;
    use kontra_design::ui::Plane;
    use kontra_protocol::edit::{EditScope, EditorGroup, EditorMacro};
    use morf_kit::testing::pixel;

    let mut bench = Bench::new((1280.0, 820.0));
    KontraLook::GRAPHITE.sync(&mut bench.ui);
    let mut app = mod_studio_app(
        2,
        &[("LFO 1", "Filter Cutoff", 0.5), ("LFO 2", "Pan", -0.3)],
    );
    // Add Group 1 & Group 2, put routes on Group 2, and add a Macro so we test active-group binding!
    if let Some(snap) = app.parts[0].editor.as_mut() {
        snap.groups.push(EditorGroup {
            index: 1,
            name: "Violas".into(),
            ..EditorGroup::default()
        });
        snap.groups.push(EditorGroup {
            index: 2,
            name: "Cellos".into(),
            ..EditorGroup::default()
        });
        snap.mod_routes.push(EditorModRoute {
            index: 0,
            group: 2,
            source: "LFO 1".into(),
            target: "Filter Cutoff".into(),
            depth: 0.45,
            bypassed: false,
            script_driven: false,
            telemetry_slot: None,
        });
        snap.macros.push(EditorMacro {
            index: 0,
            name: "Dynamics".into(),
            value: 0.6,
            default_value: 0.5,
            bindings: Vec::new(),
        });
    }
    app.view.editor_selection.scope = EditScope::Group { part: 0, group: 2 };
    settle(&mut bench, &mut app);

    // 1. Two horizontal source bands merged into ONE unified navigator (`ed-0-mod-played-scroll` gone).
    assert!(bench.ui.rect("ed-0-mod-dock-scroll").is_some());
    assert!(
        bench.ui.rect("ed-0-mod-played-scroll").is_none(),
        "second horizontal played/macro strip must be merged into single navigator"
    );

    // 2. Clicking a matrix row highlights it; clicking another tile clears the stale route highlight!
    let _ = click_id(&mut bench, &mut app, "ed-0-mod-r-0");
    settle(&mut bench, &mut app);
    let t = KontraLook::GRAPHITE.kit();
    let control = Plane::Control.color(&t).to_srgb_rgba8();
    let panel = Plane::Panel.color(&t).to_srgb_rgba8();
    let r0 = bench.rect("ed-0-mod-r-0-row");
    let px_sel = bench.render(1.0);
    // Selected route row highlights on Plane::Control across the row body.
    let row_sel_px = pixel(&px_sel, r0.x + 8.0, r0.y + r0.h * 0.5);
    assert!(
        row_sel_px
            .iter()
            .zip(control)
            .all(|(a, b)| a.abs_diff(b) <= 3),
        "clicked route row must highlight Control {control:?}, got {row_sel_px:?}"
    );

    // Clicking the Amp Env tile must clear the route highlight on route 0 immediately.
    let _ = click_id(&mut bench, &mut app, "ed-0-mod-tile-env");
    settle(&mut bench, &mut app);
    let px_clr = bench.render(1.0);
    let row_clr_px = pixel(&px_clr, r0.x + 8.0, r0.y + r0.h * 0.5);
    assert!(
        row_clr_px
            .iter()
            .zip(panel)
            .all(|(a, b)| a.abs_diff(b) <= 3),
        "clicking tile must clear stale route highlight back to Panel {panel:?}, got {row_clr_px:?}"
    );

    // 3. Selecting Macro 1 in the unified navigator opens the Macro Binding Inspector directly in Mod.
    if let Some(chip) = bench.ui.rect("ed-0-mod-chip-macro-0") {
        let dock = bench.rect("ed-0-mod-dock-scroll");
        if chip.x + chip.w > dock.x + dock.w {
            bench
                .ui
                .set_scroll_x("ed-0-mod-dock-scroll", (chip.x - dock.x).max(0.0));
            settle(&mut bench, &mut app);
        }
    }
    let _ = click_id(&mut bench, &mut app, "ed-0-mod-chip-macro-0");
    settle(&mut bench, &mut app);
    assert!(
        bench.ui.rect("ed-0-macro-bind-add").is_some(),
        "selecting Macro chip in Mod must mount the unified Macro Binding Inspector"
    );
    // Binding from Group 2 scope offers active-group targets without hardcoding group 0.
    let acts = click_id(&mut bench, &mut app, "ed-0-macro-bind-add");
    assert!(
        acts.iter().any(|a| matches!(
            a,
            kontra_ui::app::Action::Edit {
                part: 0,
                op: kontra_protocol::edit::EditOp::BindMacro { macro_index: 0, .. },
                ..
            }
        )),
        "Macro Binding Inspector inside Mod must emit BindMacro: {acts:?}"
    );
}

#[test]
fn mod_studio_env_creation_route_editing_group_picker_and_macro_removal() {
    use kontra_protocol::edit::{EditorEnvelope, EditorGroup, EditorMacro, EditorModEnvelope};

    let mut bench = Bench::new((1280.0, 820.0));
    let mut app = mod_studio_app(
        1,
        &[
            ("LFO 1", "Volume", 0.5),
            ("Envelope 2", "Filter Cutoff", 0.3),
        ],
    );
    if let Some(snap) = app.parts[0].editor.as_mut() {
        snap.groups[0].mod_envelopes = vec![
            EditorModEnvelope {
                index: 0,
                envelope: snap.groups[0].envelope,
                editable_ahdsr: true,
                kind_label: "AHDSR".into(),
            },
            EditorModEnvelope {
                index: 1,
                envelope: EditorEnvelope {
                    attack_ms: 10.0,
                    hold_ms: 0.0,
                    decay_ms: 250.0,
                    sustain: 0.25,
                    release_ms: 180.0,
                },
                editable_ahdsr: true,
                kind_label: "AHDSR".into(),
            },
        ];
        snap.groups.push(EditorGroup {
            index: 1,
            name: "Brass".into(),
            ..EditorGroup::default()
        });
        snap.macros.push(EditorMacro {
            index: 0,
            name: "Tone".into(),
            value: 0.5,
            default_value: 0.5,
            bindings: Vec::new(),
        });
    }
    settle(&mut bench, &mut app);

    // Group switcher mounts on Mod tab when multiple groups exist.
    assert!(bench.ui.rect("ed-0-mod-group-pick").is_some());

    // [+ Env] emits AddModEnvelope.
    let acts = click_id(&mut bench, &mut app, "ed-0-mod-env-add");
    assert!(acts.iter().any(|a| matches!(
        a,
        Action::Edit {
            part: 0,
            op: EditOp::AddModEnvelope { group: 0, .. },
            ..
        }
    )));

    // Envelope 2 tile exists, opens its own AHDSR editor, and Remove emits RemoveModEnvelope.
    let _ = click_id(&mut bench, &mut app, "ed-0-mod-tile-modenv-1");
    settle(&mut bench, &mut app);
    assert!(bench.ui.rect("ed-0-mod-modenv-1-curve").is_some());
    assert!(bench.ui.rect("ed-0-mod-modenv-1-d").is_some());
    let acts = click_id(&mut bench, &mut app, "ed-0-mod-modenv-1-del");
    assert!(acts.iter().any(|a| matches!(
        a,
        Action::Edit {
            part: 0,
            op: EditOp::RemoveModEnvelope {
                group: 0,
                envelope: 1,
            },
            ..
        }
    )));

    // Clicking [+ Route] for an already-existing LFO 1 -> Volume selects it without duplicating.
    let _ = click_id(&mut bench, &mut app, "ed-0-mod-tile-lfo-0");
    settle(&mut bench, &mut app);
    let dup_acts = click_id(&mut bench, &mut app, "ed-0-mod-add-commit");
    assert!(
        !dup_acts.iter().any(|a| matches!(
            a,
            Action::Edit {
                op: EditOp::AddModRoute { .. },
                ..
            }
        )),
        "quick-add must not duplicate existing LFO 1 -> Volume route: {dup_acts:?}"
    );
    assert!(bench.ui.rect("ed-0-mod-edit-bar").is_some());

    // Selecting Macro 1 and clicking Remove emits EditOp::RemoveMacro.
    if let Some(chip) = bench.ui.rect("ed-0-mod-chip-macro-0") {
        let dock = bench.rect("ed-0-mod-dock-scroll");
        if chip.x + chip.w > dock.x + dock.w {
            bench
                .ui
                .set_scroll_x("ed-0-mod-dock-scroll", (chip.x - dock.x).max(0.0));
            settle(&mut bench, &mut app);
        }
    }
    let _ = click_id(&mut bench, &mut app, "ed-0-mod-chip-macro-0");
    settle(&mut bench, &mut app);
    let acts = click_id(&mut bench, &mut app, "ed-0-mod-macro-del-0");
    assert!(acts.iter().any(|a| matches!(
        a,
        Action::Edit {
            part: 0,
            op: EditOp::RemoveMacro { macro_index: 0 },
            ..
        }
    )));
}
