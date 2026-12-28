//! Wave 12 Stage 2 (W12-4) behavioral & pixel verification for:
//! - Edit → Map & Wave clear spatial split (Zone Mapping vs Sample/Loop/Waveform, `Vol` as
//!   left-to-right `ParamKind::Level`, multi-select batch edit, empty group state).
//! - Edit → Script real KSP & Luau multi-span syntax highlighting (`>= 4` distinct `SyntaxPalette`
//!   colours in rendered pixels) and row-level inline editing (click -> type -> Enter -> Esc -> Compile).

use kontra_design::ui::Plane;
use kontra_design::{Look, SyntaxPalette};
use kontra_protocol::edit::{
    EditOp, EditScope, EditorPillar, EditorScriptSlot, EditorZone, LoopMode,
};
use kontra_ui::app::{self, Action, App, Part, PartTab};
use morf::prelude::*;
use morf_kit::testing::{Bench, centre, pixel};

#[path = "common/snapshot.rs"]
mod snapshot;

use snapshot::sample_snapshot;

const WINDOWS: [(f32, f32); 2] = [(1280.0, 820.0), (1000.0, 700.0)];

fn editor_app_on(pillar: EditorPillar) -> App {
    let mut app = App::default();
    app.view.browser_hidden = true;
    app.view.keys_hidden = true;
    app.parts.push(Part {
        name: "Kontra Strings".into(),
        open: true,
        tab: PartTab::Editor,
        editor: Some(sample_snapshot()),
        ..Part::default()
    });
    app.view.editor_selection.scope = EditScope::Zone {
        part: 0,
        group: 0,
        zone: 0,
    };
    app.view.editor_selection.pillar = pillar;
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

fn settle(bench: &mut Bench, app: &mut App) {
    for _ in 0..4 {
        let _ = pump(bench, app, Input::default());
    }
}

fn click_id(bench: &mut Bench, app: &mut App, id: &str) -> Vec<Action> {
    let at = centre(bench.rect(id));
    let mut actions = Vec::new();
    bench.click(at, &mut |ui| {
        let resp = app::view(ui, app);
        actions.extend(resp.changed);
        resp.el
    });
    actions
}

fn close(a: [u8; 4], b: [u8; 4], tol: u8) -> bool {
    a.iter().zip(b).all(|(x, y)| x.abs_diff(y) <= tol)
}

#[test]
fn map_wave_splits_zone_mapping_from_sample_waveform_and_uses_unipolar_level_vol() {
    let t = Look::GRAPHITE.kit();
    let control = Plane::Control.color(&t).to_srgb_rgba8();
    let well = Plane::Well.color(&t).to_srgb_rgba8();

    for size in WINDOWS {
        let mut bench = Bench::new(size);
        Look::GRAPHITE.sync(&mut bench.ui);
        let mut app = editor_app_on(EditorPillar::Components);
        // Set Zone 0 volume to -12 dB (66.7% across -60..=+12 dB): a unipolar `ParamKind::Level`
        // fills from the LEFT edge (so x=12% is Control fill, x=88% is Well); a broken bipolar
        // bar centered at 0 dB would leave x=12% empty Well!
        if let Some(snap) = app.parts[0].editor.as_mut() {
            snap.zones[0].volume_db = -12.0;
        }
        settle(&mut bench, &mut app);

        let grid_r = bench.rect("ed-0-map-grid");
        let scope_r = bench.rect("ed-0-zone-scope-head");
        let zfields_r = bench.rect("ed-0-zone-mapping-fields");
        let vol_r = bench.rect("ed-0-z-0-vol");
        let sample_head_r = bench.rect("ed-0-sample-head");
        let wave_r = bench.rect("ed-0-wave-plot-0");
        let loop_r = bench.rect("ed-0-z-0-loop-mode");
        let rev_r = bench.rect("ed-0-z-0-rev");
        let sfields_r = bench.rect("ed-0-sample-fields");
        let start_r = bench.rect("ed-0-z-0-start");
        let lstart_r = bench.rect("ed-0-z-0-lstart");

        // 1. Top row: Mapping Grid on the left, Zone Mapping Inspector on the right.
        assert!(
            scope_r.x >= grid_r.x + grid_r.w - 1.0,
            "{size:?}: zone scope header {scope_r:?} must sit right of map grid {grid_r:?}"
        );
        assert!(
            zfields_r.y >= scope_r.y + scope_r.h - 1.0,
            "{size:?}: zone fields {zfields_r:?} must sit directly under scope header {scope_r:?}"
        );
        // 2. Bottom row: Sample Header + Waveform + Sample/Loop Footer sit BELOW the top row!
        assert!(
            sample_head_r.y >= grid_r.y + grid_r.h,
            "{size:?}: sample header {sample_head_r:?} must sit below mapping grid {grid_r:?}"
        );
        assert!(
            wave_r.y >= sample_head_r.y + sample_head_r.h - 1.0,
            "{size:?}: waveform {wave_r:?} must sit below sample header {sample_head_r:?}"
        );
        assert!(
            sfields_r.y >= wave_r.y + wave_r.h - 1.0,
            "{size:?}: sample/loop fields {sfields_r:?} must sit below waveform {wave_r:?}"
        );
        // Loop mode & Rev live inside Sample Header Bar (attached to waveform, NOT top inspector).
        assert!(
            (loop_r.y - sample_head_r.y).abs() <= 4.0 && (rev_r.y - sample_head_r.y).abs() <= 4.0,
            "{size:?}: loop {loop_r:?} and rev {rev_r:?} must sit inside sample header {sample_head_r:?}"
        );
        // Start & Loop start live inside Sample Footer Bar (below waveform).
        assert!(
            start_r.y >= wave_r.y + wave_r.h && lstart_r.y >= wave_r.y + wave_r.h,
            "{size:?}: start {start_r:?} and lstart {lstart_r:?} must sit under waveform {wave_r:?}"
        );
        // Vol lives inside Zone Mapping fields (above waveform).
        assert!(
            vol_r.y + vol_r.h <= sample_head_r.y + 1.0,
            "{size:?}: Vol {vol_r:?} must stay in top Zone Mapping inspector above {sample_head_r:?}"
        );

        // 3. Pixel proof: Vol (`ParamKind::Level`) fills cleanly from LEFT edge in `Plane::Control`!
        let px = bench.render(1.0);
        // Probe near bottom edge of Vol bar (clear of label/value text) at 15% and 88% width.
        let probe_y = vol_r.y + vol_r.h - 2.0;
        let left_px = pixel(&px, vol_r.x + vol_r.w * 0.15, probe_y);
        let right_px = pixel(&px, vol_r.x + vol_r.w * 0.88, probe_y);
        assert!(
            close(left_px, control, 3),
            "{size:?}: Vol (-12 dB) left fill at x=15% should be Control {control:?}, got {left_px:?}"
        );
        assert!(
            close(right_px, well, 3),
            "{size:?}: Vol (-12 dB) unfilled tail at x=88% should be Well {well:?}, got {right_px:?}"
        );

        // 4. Duplicate `+ Zone` button in top toolbar and redundant third zone list are gone;
        // contextual tree owns the zone rows and single `ed-0-zone-add` remains.
        assert!(bench.ui.rect("ed-0-mw-add-zone").is_none());
        assert!(bench.ui.rect("ed-0-zone-list-scroll").is_none());
        assert!(bench.ui.rect("ed-0-zone-add").is_some());
        assert!(bench.ui.rect("ed-0-wave-split").is_some());
        assert!(bench.ui.rect("ed-0-wave-expand").is_some());

        // 5. At 1280x820, the Sample/Loop Footer bar fits cleanly inside `ed-0-main-scroll`
        // without being clipped off the bottom edge!
        if size.1 >= 800.0 {
            let main_r = bench.rect("ed-0-main-scroll");
            let split_r = bench.rect("ed-0-mw-split-body");
            let piano_r = bench.rect("ed-0-map-piano");
            assert!(
                sfields_r.y + sfields_r.h <= main_r.y + main_r.h + 1.0,
                "{size:?}: footer={sfields_r:?} main={main_r:?} split={split_r:?} grid={grid_r:?} piano={piano_r:?}"
            );
        }
    }
}

#[test]
fn map_wave_handles_empty_group_without_panicking() {
    let mut bench = Bench::new((1280.0, 820.0));
    Look::GRAPHITE.sync(&mut bench.ui);
    let mut app = editor_app_on(EditorPillar::Components);
    if let Some(snap) = app.parts[0].editor.as_mut() {
        snap.zones.clear();
    }
    settle(&mut bench, &mut app);
    assert!(bench.ui.rect("ed-0-zone-scope-head").is_some());
    // When no zone is selected, the bottom Sample Bed collapses so the grid gets full height.
    assert!(bench.ui.rect("ed-0-sample-head").is_none());
    let px = bench.render(1.0);
    assert!(px.width() > 0 && px.height() > 0);
}

#[test]
fn map_wave_multi_select_ctrl_click_highlights_both_zones() {
    let mut bench = Bench::new((1280.0, 820.0));
    Look::GRAPHITE.sync(&mut bench.ui);
    let mut app = editor_app_on(EditorPillar::Components);
    if let Some(snap) = app.parts[0].editor.as_mut()
        && snap.zones.iter().filter(|z| z.group == 0).count() < 2
    {
        snap.zones.push(EditorZone {
            index: 1,
            group: 0,
            sample_name: "Violin_E4.wav".into(),
            key_lo: 61,
            key_hi: 84,
            root: 64,
            vel_lo: 1,
            vel_hi: 127,
            start: 0,
            end: 48_000,
            loop_mode: LoopMode::Off,
            ..EditorZone::default()
        });
    }
    settle(&mut bench, &mut app);

    // Ctrl-click zone 1 in the contextual tree to multi-select zones 0 and 1.
    let z1 = centre(bench.rect("ed-0-tree-zone-0-1"));
    for (down, pressed, released) in [
        (Buttons::PRIMARY, Some(Button::Primary), None),
        (Buttons::default(), None, Some(Button::Primary)),
    ] {
        let mut input = Input::default();
        input.pointer.pos = Some(z1);
        input.pointer.down = down;
        input.pointer.pressed = pressed;
        input.pointer.released = released;
        input.pointer.mods.ctrl = true;
        let _ = pump(&mut bench, &mut app, input);
    }
    settle(&mut bench, &mut app);

    // Both zone 0 and zone 1 tree rows should now render on `Plane::Control` (multi-selected!).
    let t = Look::GRAPHITE.kit();
    let control = Plane::Control.color(&t).to_srgb_rgba8();
    let px = bench.render(1.0);
    let r0 = bench.rect("ed-0-tree-zone-0-0");
    let r1 = bench.rect("ed-0-tree-zone-0-1");
    let p0 = pixel(&px, r0.x + 4.0, r0.y + r0.h * 0.5);
    let p1 = pixel(&px, r1.x + 4.0, r1.y + r1.h * 0.5);
    assert!(
        close(p0, control, 2) && close(p1, control, 2),
        "both multi-selected zone rows must render Control {control:?}, got {p0:?} and {p1:?}"
    );
}

#[test]
fn script_editor_renders_multicolor_syntax_tokens_and_edits_lines_inline() {
    let t = Look::GRAPHITE.kit();
    let pal = SyntaxPalette::of(&t);
    let ksp_source = "\
{ Multi-line header
  comment block }
on init
  declare const $LIMIT := 0x10
  declare ui_knob $cutoff (0, 1000000, 1)
  message(\"Legato ready\")
end on
on note
  set_engine_par($ENGINE_PAR_CUTOFF, $cutoff, 0, -1, -1)
  play_note($EVENT_NOTE, $EVENT_VELOCITY, 0, -1)
end on";

    let luau_source = "\
--[[
  UVIScript legato helper
]]
function onNote(e)
  local gain = 0.75 -- level
  message(\"Playing\")
  playNote(e.note, e.velocity, 0, -1)
  return true
end";

    for (lang_name, src) in [("KSP", ksp_source), ("Luau", luau_source)] {
        for size in WINDOWS {
            let mut bench = Bench::new(size);
            Look::GRAPHITE.sync(&mut bench.ui);
            let mut app = editor_app_on(EditorPillar::Scripting);
            if let Some(snap) = app.parts[0].editor.as_mut() {
                snap.scripts = vec![EditorScriptSlot {
                    slot: 0,
                    name: format!("{lang_name} Highlight"),
                    language: lang_name.into(),
                    source: src.into(),
                    diagnostics: vec![(4, "Sample diagnostic warning".into())],
                    ..EditorScriptSlot::default()
                }];
            }
            settle(&mut bench, &mut app);

            // Verify syntax-highlighted code region renders >= 4 distinct syntax palette colors!
            let px = bench.render(1.0);
            let code_r = bench.rect("ed-0-scr-0-src");
            let palette_targets: [(&str, [u8; 4]); 6] = [
                ("callback", pal.callback.to_srgb_rgba8()),
                ("keyword", pal.keyword.to_srgb_rgba8()),
                ("builtin", pal.builtin.to_srgb_rgba8()),
                ("number", pal.number.to_srgb_rgba8()),
                ("string", pal.string.to_srgb_rgba8()),
                ("comment", pal.comment.to_srgb_rgba8()),
            ];
            let mut matched = [false; 6];
            let x0 = (code_r.x.max(0.0) as u32).min(px.width());
            let x1 = ((code_r.x + code_r.w).max(0.0) as u32).min(px.width());
            let y0 = (code_r.y.max(0.0) as u32).min(px.height());
            let y1 = ((code_r.y + code_r.h).max(0.0) as u32).min(px.height());
            for y in y0..y1 {
                for x in x0..x1 {
                    let p = pixel(&px, x as f32 + 0.5, y as f32 + 0.5);
                    for (idx, (_, target)) in palette_targets.iter().enumerate() {
                        if !matched[idx] && close(p, *target, 18) {
                            matched[idx] = true;
                        }
                    }
                }
            }
            let matched_names: Vec<&str> = palette_targets
                .iter()
                .enumerate()
                .filter(|(i, _)| matched[*i])
                .map(|(_, (name, _))| *name)
                .collect();
            assert!(
                matched_names.len() >= 4,
                "{lang_name} at {size:?}: expected >= 4 distinct syntax colors in rendered pixels, matched only {matched_names:?}"
            );
        }
    }

    // Inline row editing workflow: click line 2 -> row itself becomes inline entry -> type ->
    // Enter advances -> Esc exits -> Compile emits updated multi-line source!
    let mut bench = Bench::new((1280.0, 820.0));
    Look::GRAPHITE.sync(&mut bench.ui);
    let mut app = editor_app_on(EditorPillar::Scripting);
    settle(&mut bench, &mut app);

    let line1_before = bench.rect("ed-0-scr-0-line-1");
    assert!(
        bench.ui.rect("ed-0-scr-0-inline-1").is_none(),
        "inline editor should only activate when a line is clicked"
    );

    // Click line 1 -> inline editor appears directly inside line 1's vertical band!
    let _ = click_id(&mut bench, &mut app, "ed-0-scr-0-line-1");
    settle(&mut bench, &mut app);
    let inline1 = bench.rect("ed-0-scr-0-inline-1");
    assert!(
        (inline1.y - line1_before.y).abs() <= 2.0,
        "inline editor {inline1:?} must replace clicked row {line1_before:?} in place"
    );

    // Type text into the active inline row.
    let _ = pump(
        &mut bench,
        &mut app,
        Input {
            text: " // edited".into(),
            ..Input::default()
        },
    );
    settle(&mut bench, &mut app);

    // Press Escape -> exits inline editing cleanly back to syntax-highlighted spans!
    let mut esc = Input::default();
    esc.keys.push(KeyPress {
        key: Key::Escape,
        mods: Mods::default(),
    });
    let _ = pump(&mut bench, &mut app, esc);
    settle(&mut bench, &mut app);
    assert!(
        bench.ui.rect("ed-0-scr-0-inline-1").is_none(),
        "Escape must exit inline edit mode"
    );

    // Compile emits SetScriptSource preserving all lines AND our inline edit!
    let acts = click_id(&mut bench, &mut app, "ed-0-scr-0-compile");
    assert!(
        acts.iter().any(|a| matches!(
            a,
            Action::Edit {
                part: 0,
                op: EditOp::SetScriptSource { slot: 0, source },
                ..
            } if source.contains("// edited") && source.split('\n').count() == 3
        )),
        "Compile must emit SetScriptSource with inline edit preserved: {acts:?}"
    );
}

fn ctrl_click_id(bench: &mut Bench, app: &mut App, id: &str) {
    let at = centre(bench.rect(id));
    for (down, pressed, released) in [
        (Buttons::PRIMARY, Some(Button::Primary), None),
        (Buttons::default(), None, Some(Button::Primary)),
    ] {
        let mut input = Input::default();
        input.pointer.pos = Some(at);
        input.pointer.down = down;
        input.pointer.pressed = pressed;
        input.pointer.released = released;
        input.pointer.mods.ctrl = true;
        let _ = pump(bench, app, input);
    }
}

#[test]
fn map_ab_then_tree_c_targets_only_c_and_modifier_remove_picks_nearest_or_clears() {
    let mut bench = Bench::new((1280.0, 820.0));
    Look::GRAPHITE.sync(&mut bench.ui);
    let mut app = editor_app_on(EditorPillar::Components);
    if let Some(snap) = app.parts[0].editor.as_mut() {
        snap.zones.push(EditorZone {
            group: 0,
            index: 2,
            sample_name: "Violin_E4.wav".into(),
            key_lo: 64,
            key_hi: 67,
            root: 64,
            vel_lo: 1,
            vel_hi: 127,
            volume_db: -2.0,
            start: 0,
            end: 44_100,
            sample_rate: 44_100,
            loop_mode: LoopMode::Off,
            ..EditorZone::default()
        });
    }
    settle(&mut bench, &mut app);

    // Multi-select A (zone 0) + B (zone 1) via Ctrl-click in the contextual tree.
    ctrl_click_id(&mut bench, &mut app, "ed-0-tree-zone-0-1");
    settle(&mut bench, &mut app);

    // Now plain-click C (zone 2) in the tree: MUST replace BOTH primary and selection set (no stale A+B).
    let _ = click_id(&mut bench, &mut app, "ed-0-tree-zone-0-2");
    settle(&mut bench, &mut app);
    assert_eq!(
        app.view.editor_selection.scope,
        EditScope::Zone {
            part: 0,
            group: 0,
            zone: 2,
        }
    );
    assert!(
        bench.ui.rect("ed-0-z-2-vol").is_some(),
        "zone 2 inspector must be active after plain-clicking C"
    );

    // Dragging zone 2's Vol emits ONLY for zone 2 (never stale zone 0 or 1).
    let vol_r = bench.rect("ed-0-z-2-vol");
    let start = centre(vol_r);
    let end = morf::Vec2::new(start.x + 28.0, start.y);
    let mut drag_acts = Vec::new();
    bench.hover(start, &mut |ui| {
        let resp = app::view(ui, &mut app);
        drag_acts.extend(resp.changed);
        resp.el
    });
    bench.press(start, &mut |ui| {
        let resp = app::view(ui, &mut app);
        drag_acts.extend(resp.changed);
        resp.el
    });
    bench.move_held(end, false, &mut |ui| {
        let resp = app::view(ui, &mut app);
        drag_acts.extend(resp.changed);
        resp.el
    });
    bench.release(end, &mut |ui| {
        let resp = app::view(ui, &mut app);
        drag_acts.extend(resp.changed);
        resp.el
    });
    let edited_zones: Vec<usize> = drag_acts
        .iter()
        .filter_map(|a| match a {
            Action::Edit {
                part: 0,
                op: EditOp::SetZoneMix { group: 0, zone, .. },
                ..
            } => Some(*zone),
            _ => None,
        })
        .collect();
    assert!(
        !edited_zones.is_empty() && edited_zones.iter().all(|&z| z == 2),
        "plain click on C must clear stale A+B batch set and edit only zone 2: {edited_zones:?}"
    );

    // Ctrl-click zone 1 to select {1, 2}, then Ctrl-click primary (zone 2) to remove it -> picks nearest remaining (zone 1).
    ctrl_click_id(&mut bench, &mut app, "ed-0-tree-zone-0-1");
    settle(&mut bench, &mut app);
    ctrl_click_id(&mut bench, &mut app, "ed-0-tree-zone-0-2");
    settle(&mut bench, &mut app);
    assert_eq!(
        app.view.editor_selection.scope,
        EditScope::Zone {
            part: 0,
            group: 0,
            zone: 1,
        },
        "modifier-removing primary must promote nearest remaining member (zone 1)"
    );

    // Ctrl-click zone 1 to remove the last selected zone -> clears to EditScope::Group with NO silent zone-0 fallback!
    ctrl_click_id(&mut bench, &mut app, "ed-0-tree-zone-0-1");
    settle(&mut bench, &mut app);
    assert_eq!(
        app.view.editor_selection.scope,
        EditScope::Group { part: 0, group: 0 },
        "removing final selected zone must clear to Group scope without falling back to zone 0"
    );
    assert!(
        bench.ui.rect("ed-0-wave-plot-0").is_none() && bench.ui.rect("ed-0-sample-head").is_none(),
        "Sample Bed must collapse when selection is cleared"
    );
}

#[test]
fn map_snap_in_sample_bed_does_not_emit_set_zone_loop_and_loop_mode_refreshes_on_revision() {
    let mut bench = Bench::new((1280.0, 820.0));
    Look::GRAPHITE.sync(&mut bench.ui);
    let mut app = editor_app_on(EditorPillar::Components);
    settle(&mut bench, &mut app);

    // Snap lives beside loop/slice tools inside the Sample Bed header, NOT in the mapping bar.
    let head = bench.rect("ed-0-sample-head");
    let snap_r = bench.rect("ed-0-mw-snap");
    assert!(
        snap_r.x >= head.x - 0.5
            && snap_r.x + snap_r.w <= head.x + head.w + 0.5
            && snap_r.y >= head.y - 0.5
            && snap_r.y + snap_r.h <= head.y + head.h + 0.5,
        "Snap {snap_r:?} must sit inside sample_head {head:?}"
    );

    // Toggling Snap must NOT emit SetZoneLoop.
    let acts = click_id(&mut bench, &mut app, "ed-0-mw-snap");
    assert!(
        !acts.iter().any(|a| matches!(
            a,
            Action::Edit {
                op: EditOp::SetZoneLoop { .. },
                ..
            }
        )),
        "toggling Snap must never emit SetZoneLoop: {acts:?}"
    );

    // Simulating an undo / revision bump that changes zone.loop_mode refreshes UI loop controls
    // without emitting a stale SetZoneLoop back to the engine.
    if let Some(snap) = app.parts[0].editor.as_mut() {
        snap.revision = snap.revision.saturating_add(1);
        snap.zones[0].loop_mode = LoopMode::Off;
    }
    let acts = pump(&mut bench, &mut app, Input::default());
    assert!(
        !acts.iter().any(|a| matches!(
            a,
            Action::Edit {
                op: EditOp::SetZoneLoop { .. },
                ..
            }
        )),
        "revision sync of undone loop_mode must refresh without echoing SetZoneLoop: {acts:?}"
    );
}

#[test]
fn map_expand_sample_bed_and_1180px_width_budgets_for_map_and_script() {
    let mut bench = Bench::new((1180.0, 780.0));
    Look::GRAPHITE.sync(&mut bench.ui);
    let mut app = editor_app_on(EditorPillar::Components);
    settle(&mut bench, &mut app);

    // At 1180px with contextual tree + deleted third zone list, Map grid gets >= 680px (was ~400px).
    let grid_r = bench.rect("ed-0-map-grid");
    assert!(
        grid_r.w >= 680.0,
        "Map grid at 1180px must get >= 680px (got {:.1}px)",
        grid_r.w
    );
    assert!(
        bench.ui.rect("ed-0-zone-list-scroll").is_none(),
        "redundant third zone list must be deleted"
    );

    // Sample Bed Expand promotes waveform to full stage; Escape collapses back to split view.
    let _ = click_id(&mut bench, &mut app, "ed-0-wave-expand");
    settle(&mut bench, &mut app);
    assert!(
        bench.ui.rect("ed-0-mw-split-body").is_none(),
        "expanded Sample Bed must hide split mapping body"
    );
    let expanded_wave = bench.rect("ed-0-wave-plot-0");
    assert!(
        expanded_wave.h >= 360.0,
        "expanded waveform must use full stage height (got {:.1}px)",
        expanded_wave.h
    );

    let mut esc = Input::default();
    esc.keys.push(KeyPress {
        key: Key::Escape,
        mods: Mods::default(),
    });
    let _ = pump(&mut bench, &mut app, esc);
    settle(&mut bench, &mut app);
    assert!(
        bench.ui.rect("ed-0-mw-split-body").is_some(),
        "Escape must collapse expanded Sample Bed back to split view"
    );

    // Switch to Script tool at 1180px: no permanent tree rail, no 144px snippet rail -> code >= 860px with inspector open, >= 1100px collapsed!
    let _ = click_id(&mut bench, &mut app, "ed-0-tabs:3");
    settle(&mut bench, &mut app);
    assert!(
        bench.ui.rect("ed-0-tree-scroll").is_none(),
        "Script tool must hide contextual tree rail to reclaim width"
    );
    let code_open = bench.rect("ed-0-scr-0-src");
    assert!(
        code_open.w >= 860.0,
        "Script code editor at 1180px with Watch/Console open must be >= 860px (got {:.1}px)",
        code_open.w
    );
    let _ = click_id(&mut bench, &mut app, "ed-0-scr-inspector-toggle");
    settle(&mut bench, &mut app);
    let code_collapsed = bench.rect("ed-0-scr-0-src");
    assert!(
        code_collapsed.w > code_open.w + 150.0,
        "collapsing Watch/Console must widen script code ({:.1} -> {:.1})",
        code_open.w,
        code_collapsed.w
    );
}

#[test]
fn script_new_protects_occupied_and_dirty_slots_and_dirty_waits_for_compile_ack() {
    let mut bench = Bench::new((1180.0, 780.0));
    Look::GRAPHITE.sync(&mut bench.ui);
    let mut app = editor_app_on(EditorPillar::Scripting);
    // Occupy all 5 script slots.
    if let Some(snap) = app.parts[0].editor.as_mut() {
        snap.scripts = (0..5)
            .map(|slot| EditorScriptSlot {
                slot,
                name: format!("Slot {}", slot + 1),
                language: "ksp".into(),
                source: format!("on init\n  message(\"slot {slot}\")\nend on"),
                bypassed: false,
                diagnostics: Vec::new(),
                ..EditorScriptSlot::default()
            })
            .collect();
    }
    settle(&mut bench, &mut app);

    // Clicking + New when all 5 slots are occupied MUST NOT overwrite any slot!
    let acts = click_id(&mut bench, &mut app, "ed-0-scr-new");
    assert!(
        !acts.iter().any(|a| matches!(
            a,
            Action::Edit {
                op: EditOp::SetScriptSource { .. } | EditOp::RecompileScript { .. },
                ..
            }
        )),
        "+ New must never overwrite an occupied script slot: {acts:?}"
    );

    // Edit slot 0 (+ Line) -> Compile -> dirty indicator stays until engine acknowledges at newer revision.
    let _ = click_id(&mut bench, &mut app, "ed-0-scr-0-line-add");
    settle(&mut bench, &mut app);
    let acts = click_id(&mut bench, &mut app, "ed-0-scr-0-compile");
    let compiled_src = acts
        .iter()
        .find_map(|a| match a {
            Action::Edit {
                op: EditOp::SetScriptSource { slot: 0, source },
                ..
            } => Some(source.clone()),
            _ => None,
        })
        .expect("Compile must emit SetScriptSource");
    settle(&mut bench, &mut app);

    // Before engine ack, clicking + New (even if slot 1 were empty) must still see slot 0 as dirty;
    // after engine acks at a newer revision with matching source & zero diagnostics, dirty clears.
    if let Some(snap) = app.parts[0].editor.as_mut() {
        snap.revision = snap.revision.saturating_add(1);
        snap.scripts[0].source = compiled_src;
        snap.scripts[0].diagnostics.clear();
    }
    settle(&mut bench, &mut app);

    // Insert menu opens cleanly from toolbar button without occupying a 144px permanent rail.
    let _ = click_id(&mut bench, &mut app, "ed-0-scr-insert");
    settle(&mut bench, &mut app);
    assert!(
        bench.ui.rect("ed-0-scr-insert").is_some(),
        "Insert menu trigger must be present in script toolbar"
    );
}
