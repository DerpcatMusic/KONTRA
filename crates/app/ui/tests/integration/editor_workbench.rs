//! Headless MORF `Bench` interaction, EditOp emission, and layout tests for
//! the rebuilt MORF 2 Mega-Patcher Editor Workbench (`PartTab::Editor`).

use std::path::PathBuf;

use kontra_protocol::edit::{
    EditOp, EditScope, EditorBandShape, EditorParam, EditorPillar, EditorRack, EditorShape,
    LoopMode,
};
use kontra_ui::app::{self, Action, App, Part, PartTab};
use morf::prelude::*;
use morf_kit::testing::{Bench, centre};

use crate::snapshot::sample_snapshot;

fn editor_app() -> App {
    let mut app = App::default();
    app.view.browser_hidden = true;
    app.view.keys_hidden = true;
    app.parts.push(Part {
        name: "Mega Synth".into(),
        open: true,
        tab: PartTab::Editor,
        editor: Some(sample_snapshot()),
        ..Part::default()
    });
    app.view.editor_selection.scope = EditScope::Group { part: 0, group: 0 };
    app.view.editor_selection.pillar = EditorPillar::SignalFlow;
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
    for _ in 0..3 {
        let _ = pump(bench, app, Input::default());
    }
}

fn click_id(bench: &mut Bench, app: &mut App, id: &str) -> Vec<Action> {
    let r = bench.rect(id);
    let at = centre(r);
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
    out
}

#[test]
fn toolbar_undo_redo_ab_save_and_edit_all_groups_warning_banner() {
    let mut bench = Bench::new((1280.0, 800.0));
    let mut app = editor_app();
    settle(&mut bench, &mut app);

    // Undo, Redo, A/B, Save Delta all emit real host actions
    let acts = click_id(&mut bench, &mut app, "ed-0-undo");
    assert!(acts.iter().any(|a| matches!(a, Action::Undo(0))));

    let acts = click_id(&mut bench, &mut app, "ed-0-redo");
    assert!(acts.iter().any(|a| matches!(a, Action::Redo(0))));

    let acts = click_id(&mut bench, &mut app, "ed-0-ab");
    assert!(acts.iter().any(|a| matches!(a, Action::ToggleAB(0))));

    let acts = click_id(&mut bench, &mut app, "ed-0-save-delta");
    assert!(acts.iter().any(|a| matches!(a, Action::SaveDelta(0))));

    // Warning banner is hidden until Edit All Groups is enabled
    assert!(bench.ui.rect("ed-0-edit-all-banner").is_none());
    let _ = click_id(&mut bench, &mut app, "ed-0-edit-all-groups");
    settle(&mut bench, &mut app);
    assert!(app.view.editor_selection.edit_all_groups);
    assert!(bench.ui.rect("ed-0-edit-all-banner").is_some());

    // Clicking Single Group in the banner exits Edit All Groups mode
    let _ = click_id(&mut bench, &mut app, "ed-0-edit-all-banner-exit");
    settle(&mut bench, &mut app);
    assert!(!app.view.editor_selection.edit_all_groups);
    assert!(bench.ui.rect("ed-0-edit-all-banner").is_none());
}

#[test]
fn structure_tree_emits_live_crud_ops_for_groups_buses_and_macros() {
    let mut bench = Bench::new((1280.0, 800.0));
    let mut app = editor_app();
    settle(&mut bench, &mut app);

    let acts = click_id(&mut bench, &mut app, "ed-0-tree-add-grp");
    assert!(acts.iter().any(|a| matches!(
        a,
        Action::Edit {
            part: 0,
            op: EditOp::AddGroup { .. },
            ..
        }
    )));

    let acts = click_id(&mut bench, &mut app, "ed-0-tree-grp-0-del");
    assert!(acts.iter().any(|a| matches!(
        a,
        Action::Edit {
            part: 0,
            op: EditOp::RemoveGroup { group: 0 },
            ..
        }
    )));

    let acts = click_id(&mut bench, &mut app, "ed-0-tree-add-bus");
    assert!(acts.iter().any(|a| matches!(
        a,
        Action::Edit {
            part: 0,
            op: EditOp::AddBus { .. },
            ..
        }
    )));

    // The output and the removal of a bus are in Setup's rows, not in the tree.
    for gone in ["ed-0-tree-bus-0-out", "ed-0-tree-bus-0-del"] {
        assert!(bench.ui.rect(gone).is_none(), "{gone}");
    }

    let acts = click_id(&mut bench, &mut app, "ed-0-tree-bus-0-s");
    assert!(acts.iter().any(|a| matches!(
        a,
        Action::Edit {
            part: 0,
            op: EditOp::SetBusSolo { bus: 0, solo: true },
            ..
        }
    )));

    let acts = click_id(&mut bench, &mut app, "ed-0-tree-grp-0-p");
    assert!(acts.iter().any(|a| matches!(
        a,
        Action::Edit {
            part: 0,
            op: EditOp::SetGroupPurged {
                group: 0,
                purged: true
            },
            ..
        }
    )));
}

#[test]
fn mapping_wave_crud_automap_modal_slices_and_os_file_drop() {
    let mut bench = Bench::new((1280.0, 800.0));
    let mut app = editor_app();
    app.view.editor_selection.pillar = EditorPillar::Components;
    settle(&mut bench, &mut app);

    // + Zone with EMPTY path must NOT invent fake sample_gN_zN.wav — focuses path entry & shows hint!
    let acts = click_id(&mut bench, &mut app, "ed-0-zone-add");
    assert!(
        !acts.iter().any(|a| matches!(
            a,
            Action::Edit {
                op: EditOp::AddZone { .. },
                ..
            }
        )),
        "+ Zone with empty path must not emit fake AddZone"
    );
    settle(&mut bench, &mut app);
    assert!(
        bench.ui.rect("ed-0-zone-add-hint").is_some(),
        "empty + Zone click must surface an inline hint"
    );

    // Typing a real audio path and clicking + Zone emits AddZone with that exact path
    let _ = click_id(&mut bench, &mut app, "ed-0-zone-add-path");
    let _ = pump(
        &mut bench,
        &mut app,
        Input {
            text: "/samples/Violin_D4.wav".into(),
            ..Input::default()
        },
    );
    settle(&mut bench, &mut app);
    let acts = click_id(&mut bench, &mut app, "ed-0-zone-add");
    assert!(acts.iter().any(|a| matches!(
        a,
        Action::Edit {
            part: 0,
            op: EditOp::AddZone { group: 0, path, .. },
            ..
        } if path == "/samples/Violin_D4.wav"
    )));

    // Purge emits SetZonePurged from the contextual tree's inline zone purge switch
    let acts = click_id(&mut bench, &mut app, "ed-0-tree-zone-0-0-p");
    assert!(acts.iter().any(|a| matches!(
        a,
        Action::Edit {
            part: 0,
            op: EditOp::SetZonePurged {
                group: 0,
                zone: 0,
                purged: true
            },
            ..
        }
    )));

    // Auto-Map opens live preview modal and Apply emits AutoMapZones with non-empty paths
    let _ = click_id(&mut bench, &mut app, "ed-0-automap");
    settle(&mut bench, &mut app);
    assert!(bench.ui.rect("ed-0-automap-apply").is_some());
    let acts = click_id(&mut bench, &mut app, "ed-0-automap-apply");
    assert!(acts.iter().any(|a| matches!(
        a,
        Action::Edit {
            part: 0,
            op: EditOp::AutoMapZones { group: 0, paths },
            ..
        } if !paths.is_empty()
    )));

    // Explicitly select Zone 0 in the contextual tree to open its Sample Bed (no silent zone-0 fallback)
    let _ = click_id(&mut bench, &mut app, "ed-0-tree-zone-0-0");
    settle(&mut bench, &mut app);

    // Scroll main workbench pane so the Wave/Loop/Slice toolbar is in view, then test LoopMode + 4 Slices
    if let (Some(sr), Some(btn_r)) = (
        bench.ui.rect("ed-0-main-scroll"),
        bench.ui.rect("ed-0-z-0-slice-4"),
    ) && btn_r.y + btn_r.h > sr.y + sr.h
    {
        let dy = (btn_r.y + btn_r.h) - (sr.y + sr.h) + 32.0;
        bench.ui.set_scroll_y("ed-0-main-scroll", dy);
        settle(&mut bench, &mut app);
    }
    // Click Ping-Pong (index 2) and One-Shot (index 3) on Loop Mode segmented control
    let acts = click_id(&mut bench, &mut app, "ed-0-z-0-loop-mode:2");
    assert!(acts.iter().any(|a| matches!(
        a,
        Action::Edit {
            part: 0,
            op: EditOp::SetZoneLoop {
                group: 0,
                zone: 0,
                mode: LoopMode::PingPong,
                ..
            },
            ..
        }
    )));
    let acts = click_id(&mut bench, &mut app, "ed-0-z-0-loop-mode:3");
    assert!(acts.iter().any(|a| matches!(
        a,
        Action::Edit {
            part: 0,
            op: EditOp::SetZoneLoop {
                group: 0,
                zone: 0,
                mode: LoopMode::OneShot,
                ..
            },
            ..
        }
    )));
    let acts = click_id(&mut bench, &mut app, "ed-0-z-0-slice-4");
    assert!(acts.iter().any(|a| matches!(
        a,
        Action::Edit {
            part: 0,
            op: EditOp::SetZoneSlice {
                group: 0,
                zone: 0,
                slices,
                ..
            },
            ..
        } if slices.len() == 3
    )));

    // Scroll back to top so the Mapping Grid is in view for inbound OS file drop
    bench.ui.set_scroll_y("ed-0-main-scroll", 0.0);
    settle(&mut bench, &mut app);

    // Inbound OS file drop onto mapping grid emits AddZone for single dropped file
    let grid_center = centre(bench.rect("ed-0-map-grid"));
    let drop_input = Input {
        pointer: PointerInput {
            pos: Some(grid_center),
            ..PointerInput::default()
        },
        files: Some(FileDrag::drop(vec![PathBuf::from("/samples/Cello_A2.wav")])),
        ..Input::default()
    };
    let acts = pump(&mut bench, &mut app, drop_input);
    assert!(acts.iter().any(|a| matches!(
        a,
        Action::Edit {
            part: 0,
            op: EditOp::AddZone { group: 0, path, .. },
            ..
        } if path == "/samples/Cello_A2.wav"
    )));
}

#[test]
fn modulation_dual_mode_macros_and_explicit_script_compile() {
    let mut bench = Bench::new((1280.0, 800.0));
    let mut app = editor_app();
    app.view.editor_selection.pillar = EditorPillar::Modulation;
    settle(&mut bench, &mut app);

    // Click source pill then an already-routed target (`Filter Cutoff`) must not duplicate it;
    // clicking an open target (`Filter Resonance`) patches a live AddModRoute.
    let _ = click_id(&mut bench, &mut app, "ed-0-mod-src-pill-0");
    settle(&mut bench, &mut app);
    let dup = click_id(&mut bench, &mut app, "ed-0-mod-tgt-pill-3");
    assert!(
        !dup.iter().any(|a| matches!(
            a,
            Action::Edit {
                op: EditOp::AddModRoute { .. },
                ..
            }
        )),
        "already-routed LFO 1 -> Cutoff must not emit duplicate AddModRoute"
    );
    let acts = click_id(&mut bench, &mut app, "ed-0-mod-tgt-pill-4");
    assert!(acts.iter().any(|a| matches!(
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
        } if source == "LFO 1" && target == "Filter Resonance"
    )));

    // Macros now live inside the unified Mod workspace (same tab: no separate Macros tab)
    let acts = click_id(&mut bench, &mut app, "ed-0-mod-macro-add");
    assert!(acts.iter().any(|a| matches!(
        a,
        Action::Edit {
            part: 0,
            op: EditOp::AddMacro { .. },
            ..
        }
    )));
    // Select Macro 0 in the unified navigator to open its live value + binding editor
    let _ = click_id(&mut bench, &mut app, "ed-0-mod-chip-macro-0");
    settle(&mut bench, &mut app);
    let acts = click_id(&mut bench, &mut app, "ed-0-macro-bind-add");
    assert!(acts.iter().any(|a| matches!(
        a,
        Action::Edit {
            part: 0,
            op: EditOp::BindMacro {
                macro_index: 0,
                target_id,
                ..
            },
            ..
        } if target_id.starts_with("editor:")
    )));

    // Dragging the live macro slider inside Mod MUST emit EditOp::SetMacroValue
    let knob_r = bench.rect("ed-0-mod-macro-val-0");
    let start = centre(knob_r);
    let end = morf::Vec2::new(start.x + 40.0, start.y);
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
    assert!(
        drag_acts.iter().any(|a| matches!(
            a,
            Action::Edit {
                part: 0,
                op: EditOp::SetMacroValue { macro_index: 0, .. },
                ..
            }
        )),
        "dragging live macro control must emit EditOp::SetMacroValue"
    );

    // Switch to Script tab (index 3 in 4-tool ed-0-tabs): multi-line script editing preserves `\n`
    let _ = click_id(&mut bench, &mut app, "ed-0-tabs:3");
    settle(&mut bench, &mut app);
    // Insert a line via + Line and verify Compile & Apply preserves all newlines
    let _ = click_id(&mut bench, &mut app, "ed-0-scr-0-line-add");
    settle(&mut bench, &mut app);
    let acts = click_id(&mut bench, &mut app, "ed-0-scr-0-compile");
    assert!(acts.iter().any(|a| matches!(
        a,
        Action::Edit {
            part: 0,
            op: EditOp::SetScriptSource { slot: 0, source },
            ..
        } if source.contains('\n') && source.split('\n').count() >= 4
    )));
    assert!(acts.iter().any(|a| matches!(
        a,
        Action::Edit {
            part: 0,
            op: EditOp::RecompileScript { slot: 0 },
            ..
        }
    )));

    // Profiler readings are folded into the unified Health tab (`app::Tab::Report`)
    app.view.tab = app::Tab::Report;
    settle(&mut bench, &mut app);
    assert!(bench.ui.rect("health-scope-part-0").is_some());
    let _ = click_id(&mut bench, &mut app, "health-scope-part-0");
    settle(&mut bench, &mut app);
    assert!(bench.ui.rect("health-part-readings-0").is_some());
    let pix = bench.render(1.0);
    assert!(pix.width() > 0 && pix.height() > 0);
}

#[test]
fn signal_flow_lfo_crud_and_edit_all_groups_fanout() {
    let mut bench = Bench::new((1280.0, 900.0));
    let mut app = editor_app();
    app.view.editor_selection.edit_all_groups = true;
    settle(&mut bench, &mut app);

    // Group Mute with Edit All Groups active fans out to both groups 0 and 1
    let acts = click_id(&mut bench, &mut app, "ed-0-sf-grp-0-m");
    let muted_groups: Vec<usize> = acts
        .iter()
        .filter_map(|a| match a {
            Action::Edit {
                part: 0,
                op: EditOp::SetGroupMute { group, muted: true },
                ..
            } => Some(*group),
            _ => None,
        })
        .collect();
    assert_eq!(muted_groups, vec![0, 1]);

    // Scroll to LFO section and click + Add LFO -> fans out AddLfo to both groups
    if let (Some(sr), Some(btn_r)) = (
        bench.ui.rect("ed-0-main-scroll"),
        bench.ui.rect("ed-0-sf-lfo-add-0"),
    ) && btn_r.y + btn_r.h > sr.y + sr.h
    {
        let dy = (btn_r.y + btn_r.h) - (sr.y + sr.h) + 32.0;
        bench.ui.set_scroll_y("ed-0-main-scroll", dy);
        settle(&mut bench, &mut app);
    }
    let acts = click_id(&mut bench, &mut app, "ed-0-sf-lfo-add-0");
    assert!(acts.iter().any(|a| matches!(
        a,
        Action::Edit {
            part: 0,
            op: EditOp::AddLfo { group: 0, .. },
            ..
        }
    )));
    assert!(acts.iter().any(|a| matches!(
        a,
        Action::Edit {
            part: 0,
            op: EditOp::AddLfo { group: 1, .. },
            ..
        }
    )));
}

#[test]
fn fx_chain_bypass_move_remove_and_multi_column_menu_insert() {
    let mut bench = Bench::new((1280.0, 900.0));
    let mut app = editor_app();
    app.view.editor_selection.pillar = EditorPillar::Processing;
    app.view.editor_selection.active_rack = EditorRack::Group(0);
    app.view.editor_selection.rack_fx_slot = 0;
    settle(&mut bench, &mut app);

    // Bypass slot 0
    let acts = click_id(&mut bench, &mut app, "ed-0-fxc-rack-byp-0");
    assert!(acts.iter().any(|a| matches!(
        a,
        Action::Edit {
            part: 0,
            op: EditOp::SetEffectBypass {
                slot: 0,
                bypassed: true,
                ..
            },
            ..
        }
    )));

    // Move slot 0 -> slot 1
    let acts = click_id(&mut bench, &mut app, "ed-0-fxc-rack-mv-r-0");
    assert!(acts.iter().any(|a| matches!(
        a,
        Action::Edit {
            part: 0,
            op: EditOp::MoveEffect { from: 0, to: 1, .. },
            ..
        }
    )));

    // The pick went with the effect, but this snapshot stands still: pick slot 0 again, remove it.
    assert_eq!(app.view.editor_selection.rack_fx_slot, 1);
    let _ = click_id(&mut bench, &mut app, "ed-0-fxc-rack-slot-0");
    settle(&mut bench, &mut app);
    let acts = click_id(&mut bench, &mut app, "ed-0-fxc-rack-rem-0");
    assert!(acts.iter().any(|a| matches!(
        a,
        Action::Edit {
            part: 0,
            op: EditOp::RemoveEffect { slot: 0, .. },
            ..
        }
    )));

    // Open searchable + Add Effect picker and pick row 0 ("LP Filter") into first free slot (slot 1)
    let _ = click_id(&mut bench, &mut app, "ed-0-fxc-rack-add");
    settle(&mut bench, &mut app);
    assert!(
        bench.ui.rect("ed-0-fxc-rack-add-popup-search").is_some(),
        "searchable effect_picker must open"
    );
    let acts = click_id(&mut bench, &mut app, "ed-0-fxc-rack-add-popup-0");
    assert!(acts.iter().any(|a| matches!(
        a,
        Action::Edit {
            part: 0,
            op: EditOp::InsertEffect {
                slot: 1,
                effect_kind,
                ..
            },
            ..
        } if effect_kind == "LP Filter"
    )));
}

/// Two LFOs and the filter of the sample, or `effect` with `params` in its place.
fn studio_app(effect: Option<(&str, &[(&str, &str)])>) -> App {
    let mut app = editor_app();
    for snap in app.parts.iter_mut().filter_map(|p| p.editor.as_mut()) {
        for group in snap.groups.iter_mut().take(1) {
            group.lfos = group.lfos.iter().take(1).cycle().take(2).cloned().collect();
            for (index, lfo) in group.lfos.iter_mut().enumerate() {
                lfo.index = index;
            }
        }
        let Some((kind, params)) = effect else {
            continue;
        };
        for slot in snap.effects.iter_mut().take(1) {
            slot.kind = kind.into();
            let like = slot.params.iter().take(1).cycle().cloned();
            slot.params = like
                .zip(params)
                .zip(0..)
                .map(|((like, (name, display)), id)| EditorParam {
                    id,
                    name: (*name).into(),
                    display: (*display).into(),
                    ..like
                })
                .collect();
        }
    }
    app.view.editor_selection.active_rack = EditorRack::Group(0);
    app.view.editor_selection.rack_fx_slot = 0;
    app
}

#[test]
fn every_canvas_is_wider_than_its_param_rail() {
    for size in [(1000.0, 700.0), (1280.0, 820.0)] {
        let mut bench = Bench::new(size);
        let mut app = studio_app(None);
        settle(&mut bench, &mut app);
        let _ = click_id(&mut bench, &mut app, "ed-0-tabs:2");
        settle(&mut bench, &mut app);
        let wider = |bench: &Bench, canvas: &str, param: &str| {
            let (canvas, param) = (bench.rect(canvas), bench.rect(param));
            assert!(canvas.w > param.w, "{size:?}: {canvas:?} beside {param:?}");
            canvas
        };
        // Two LFO buttons stand side by side above the Amp Env lane inside the unified bottom bank.
        let dock = bench.rect("ed-0-mod-dock-scroll");
        let lfo0_tile = bench.rect("ed-0-mod-tile-lfo-0");
        let lfo1_tile = bench.rect("ed-0-mod-tile-lfo-1");
        let env_tile = bench.rect("ed-0-mod-tile-env");
        assert!(lfo0_tile.x + lfo0_tile.w <= lfo1_tile.x + 0.5);
        assert!(lfo1_tile.y + lfo1_tile.h <= env_tile.y + 0.5);
        assert!(
            env_tile.x + env_tile.w <= dock.x + dock.w + 0.5
                && env_tile.y + env_tile.h <= dock.y + dock.h + 0.5,
            "{size:?}: {env_tile:?} ends outside {dock:?}"
        );
        // Selecting each modulator opens its precision curve wider than its parameter fields.
        for lfo in 0..2 {
            let _ = click_id(&mut bench, &mut app, &format!("ed-0-mod-tile-lfo-{lfo}"));
            settle(&mut bench, &mut app);
            let id = |what: &str| format!("ed-0-mod-lfo-{lfo}-{what}");
            for param in ["freq", "phase", "fade"] {
                wider(&bench, &id("curve"), &id(param));
            }
        }
        let _ = click_id(&mut bench, &mut app, "ed-0-mod-tile-env");
        settle(&mut bench, &mut app);
        wider(&bench, "ed-0-mod-env-curve", "ed-0-mod-env-a");

        // FX rack inspector lives under Processing / Mix scope rather than a redundant Edit tab
        app.view.editor_selection.pillar = EditorPillar::Processing;
        app.view.editor_selection.scope = EditScope::Group { part: 0, group: 0 };
        settle(&mut bench, &mut app);
        let (plot, rail) = (
            bench.rect("ed-0-fxc-rack-plot-0"),
            bench.rect("ed-0-fxc-rack-s-0-p-0"),
        );
        assert!(
            plot.w >= rail.w && plot.y + plot.h <= rail.y,
            "{size:?}: {plot:?} over {rail:?}"
        );
        // Only populated slots render in the vertical stack (no empty 8-slot tab void).
        let stack_scroll = bench.rect("ed-0-fxc-scroll");
        let card0 = bench.rect("ed-0-fxc-rack-card-0");
        assert!(
            card0.x + card0.w <= stack_scroll.x + stack_scroll.w + 0.5,
            "{card0:?} in {stack_scroll:?}"
        );
        assert!(
            bench.ui.rect("ed-0-fxc-rack-card-7").is_none(),
            "empty slot 7 must not render a card"
        );
    }
}

#[test]
fn an_equaliser_says_the_picked_band_under_its_curve() {
    let bands: Vec<(String, &str)> = ["Low", "LoMid", "HiMid", "High"]
        .iter()
        .flat_map(|b| {
            [("Freq", "420 Hz"), ("Gain", "+3.0 dB"), ("Q", "0.71")]
                .map(|(what, says)| (format!("{b} {what}"), says))
        })
        .collect();
    let bands: Vec<(&str, &str)> = bands.iter().map(|(n, d)| (n.as_str(), *d)).collect();
    let mut bench = Bench::new((1000.0, 700.0));
    let mut app = studio_app(Some(("EQ", &bands)));
    if let Some(snap) = app.parts[0].editor.as_mut() {
        snap.effects[0].shape = EditorShape::Eq([EditorBandShape::Bell; 4]);
    }
    app.view.editor_selection.pillar = EditorPillar::Processing;
    app.view.editor_selection.scope = EditScope::Group { part: 0, group: 0 };
    settle(&mut bench, &mut app);
    let plot = bench.rect("ed-0-fxc-rack-plot-0");
    let shown = |bench: &Bench| -> Vec<usize> {
        (0..bands.len())
            .filter(|i| {
                let cell = bench.ui.rect(format!("ed-0-fxc-rack-s-0-p-{i}"));
                cell.is_some_and(|r| r.y >= plot.y + plot.h)
            })
            .collect()
    };
    let first = shown(&bench);
    assert_eq!(first.len(), 3, "one band, not a wall: {first:?}");
    let _ = click_id(&mut bench, &mut app, "ed-0-fxc-rack-s-0-n-band-3");
    settle(&mut bench, &mut app);
    assert_eq!(shown(&bench), [9, 10, 11]);
}

#[test]
fn all_four_tools_render_cleanly_with_contextual_tree_at_compact_and_wide_viewports() {
    for size in [(1280.0, 800.0), (960.0, 640.0)] {
        let mut bench = Bench::new(size);
        let mut app = editor_app();
        settle(&mut bench, &mut app);
        assert!(
            bench.ui.rect("ed-0-tabs:4").is_none(),
            "PR 4 consolidates the Edit workbench into 4 tools (Map, Sound, Mod, Script)"
        );
        for tab_i in 0..4 {
            let tab_id = format!("ed-0-tabs:{tab_i}");
            let _ = click_id(&mut bench, &mut app, &tab_id);
            settle(&mut bench, &mut app);
            assert!(
                bench.ui.rect("ed-0-main-scroll").is_some(),
                "tab {tab_i} at {size:?} must lay out main workbench pane"
            );
            let expects_tree = tab_i <= 1; // Map (0) & Sound (1) show contextual tree; Mod (2) & Script (3) reclaim full width
            assert_eq!(
                bench.ui.rect("ed-0-tree-scroll").is_some(),
                expects_tree,
                "contextual tree visibility mismatch on tab {tab_i} at {size:?}"
            );
            if tab_i == 2 {
                app.view.editor_selection.scope = EditScope::Bus { part: 0, bus: 0 };
                settle(&mut bench, &mut app);
                assert!(bench.ui.rect("ed-0-tree-scroll").is_some());
                let actions = click_id(&mut bench, &mut app, "ed-0-tree-grp-1-name");
                assert!(!actions.iter().any(|a| matches!(a, Action::Edit { .. })));
                settle(&mut bench, &mut app);
                assert!(bench.ui.rect("ed-0-tree-scroll").is_none());
                assert!(bench.ui.rect("ed-0-mod-group-pick").is_some());
                assert_eq!(app.view.editor_selection.pillar, EditorPillar::Modulation);
                assert_eq!(
                    app.view.editor_selection.scope,
                    EditScope::Group { part: 0, group: 1 }
                );
            }
            let pix = bench.render(1.0);
            assert!(pix.width() > 0 && pix.height() > 0);
        }
    }
}

#[test]
fn wave_editor_pan_zoom_wheel_zooms_and_fit_resets() {
    let mut bench = Bench::new((1280.0, 1100.0));
    let mut app = editor_app();
    app.view.editor_selection.scope = EditScope::Zone {
        part: 0,
        group: 0,
        zone: 0,
    };
    app.view.editor_selection.pillar = EditorPillar::Components;
    settle(&mut bench, &mut app);

    // Scroll main pane until the wave plot is visible in the viewport.
    if let (Some(sr), Some(pr)) = (
        bench.ui.rect("ed-0-main-scroll"),
        bench.ui.rect("ed-0-wave-plot-0"),
    ) && pr.y + pr.h > sr.y + sr.h
    {
        bench
            .ui
            .set_scroll_y("ed-0-main-scroll", (pr.y - sr.y - 40.0).max(0.0));
        settle(&mut bench, &mut app);
    }

    assert!(
        bench.ui.rect("ed-0-wave-fit-0").is_none(),
        "Fit button must stay hidden at 1.0x zoom"
    );

    // Hover first so the plot owns pointer focus, then Ctrl+wheel up zooms in via `PanZoom`.
    let plot_center = centre(bench.rect("ed-0-wave-plot-0"));
    bench.hover(plot_center, &mut |ui| app::view(ui, &mut app).el);
    let mut wheel_in = Input::default();
    wheel_in.pointer.pos = Some(plot_center);
    wheel_in.pointer.mods.ctrl = true;
    wheel_in.wheel = Vec2::new(0.0, -160.0);
    let _ = pump(&mut bench, &mut app, wheel_in);
    settle(&mut bench, &mut app);

    assert!(
        bench.ui.rect("ed-0-wave-fit-0").is_some(),
        "Ctrl+wheel zoom must reveal the Fit reset button (scroll={:?}, plot={:?}, hovered={:?})",
        bench.ui.rect("ed-0-main-scroll"),
        bench.ui.rect("ed-0-wave-plot-0"),
        bench.ui.hovered_id()
    );

    // Clicking Fit resets the horizontal viewport back to 1.0x.
    let _ = click_id(&mut bench, &mut app, "ed-0-wave-fit-0");
    settle(&mut bench, &mut app);
    assert!(
        bench.ui.rect("ed-0-wave-fit-0").is_none(),
        "Fit button must reset zoom back to 1.0x"
    );
}

#[test]
fn lfo_mseg_preset_selection_and_knot_drag_emit_set_group_lfo_curve() {
    let mut bench = Bench::new((1280.0, 900.0));
    let mut app = editor_app();
    app.view.editor_selection.pillar = EditorPillar::Modulation;
    settle(&mut bench, &mut app);

    // Scroll main pane so LFO 1 CurveSurface and its preset picker are in view.
    if let (Some(sr), Some(cr)) = (
        bench.ui.rect("ed-0-main-scroll"),
        bench.ui.rect("ed-0-mod-lfo-0-curve"),
    ) && cr.y + cr.h > sr.y + sr.h
    {
        bench.ui.set_scroll_y(
            "ed-0-main-scroll",
            (cr.y + cr.h - sr.y - sr.h + 32.0).max(0.0),
        );
        settle(&mut bench, &mut app);
    }

    // (a) Selecting a curated preset ("Ducking Pump" = row 14 in categorized 2-column preset menu)
    // emits SetGroupLfoCurve with exact knots.
    let _ = click_id(&mut bench, &mut app, "ed-0-mod-lfo-0-wave");
    settle(&mut bench, &mut app);
    let pick_acts = click_id(&mut bench, &mut app, "ed-0-mod-lfo-0-wave:14");
    let pump_knots = pick_acts
        .iter()
        .find_map(|a| match a {
            Action::Edit {
                part: 0,
                tx_id: 0,
                op:
                    EditOp::SetGroupLfoCurve {
                        group: 0,
                        lfo: 0,
                        knots,
                    },
            } => Some(knots.clone()),
            _ => None,
        })
        .expect("picking Ducking Pump preset must emit EditOp::SetGroupLfoCurve");
    let [k0, k1, k2] = pump_knots.as_slice() else {
        panic!("Ducking Pump must have 3 knots: {pump_knots:?}");
    };
    assert!((k0.x - 0.0).abs() < 1e-4 && (k0.y - 0.0).abs() < 1e-4);
    assert!((k0.tension - (-0.25)).abs() < 1e-4 && k0.mode == 1);
    assert!((k1.x - 0.75).abs() < 1e-4 && (k1.y - 1.0).abs() < 1e-4);
    assert!((k2.x - 1.0).abs() < 1e-4 && (k2.y - 0.0).abs() < 1e-4);

    // Also verify selecting "Trance Gate 8" (row 18) emits all 9 Hold knots.
    let _ = click_id(&mut bench, &mut app, "ed-0-mod-lfo-0-wave");
    settle(&mut bench, &mut app);
    let gate_acts = click_id(&mut bench, &mut app, "ed-0-mod-lfo-0-wave:18");
    let gate_knots = gate_acts
        .iter()
        .find_map(|a| match a {
            Action::Edit {
                part: 0,
                op:
                    EditOp::SetGroupLfoCurve {
                        group: 0,
                        lfo: 0,
                        knots,
                    },
                ..
            } => Some(knots.clone()),
            _ => None,
        })
        .expect("picking Trance Gate 8 preset must emit EditOp::SetGroupLfoCurve");
    assert_eq!(gate_knots.len(), 9);
    assert!(gate_knots.iter().all(|k| k.mode == 3));

    // Switch back to Ducking Pump (row 14; knot 1 at x=0.75, y=1.0) and drag knot 1 down and left.
    let _ = click_id(&mut bench, &mut app, "ed-0-mod-lfo-0-wave");
    settle(&mut bench, &mut app);
    let _ = click_id(&mut bench, &mut app, "ed-0-mod-lfo-0-wave:14");
    settle(&mut bench, &mut app);

    let r = bench.rect("ed-0-mod-lfo-0-curve");
    let knot1 = Vec2::new(r.x + r.w * 0.75, r.y + 1.0);
    let target = Vec2::new(r.x + r.w * 0.50, r.y + r.h * 0.50);
    let mut drag_acts = Vec::new();
    bench.hover(knot1, &mut |ui| {
        let resp = app::view(ui, &mut app);
        drag_acts.extend(resp.changed);
        resp.el
    });
    bench.press(knot1, &mut |ui| {
        let resp = app::view(ui, &mut app);
        drag_acts.extend(resp.changed);
        resp.el
    });
    bench.move_held(target, false, &mut |ui| {
        let resp = app::view(ui, &mut app);
        drag_acts.extend(resp.changed);
        resp.el
    });
    bench.release(target, &mut |ui| {
        let resp = app::view(ui, &mut app);
        drag_acts.extend(resp.changed);
        resp.el
    });

    let dragged = drag_acts
        .iter()
        .rev()
        .find_map(|a| match a {
            Action::Edit {
                part: 0,
                tx_id,
                op:
                    EditOp::SetGroupLfoCurve {
                        group: 0,
                        lfo: 0,
                        knots,
                    },
            } if *tx_id != 0 => Some(knots.clone()),
            _ => None,
        })
        .expect("dragging a knot on CurveSurface must emit coalesced EditOp::SetGroupLfoCurve");
    let k1 = dragged.get(1).expect("dragged curve must keep knot 1");
    assert!(
        (k1.x - 0.50).abs() < 0.08 && (k1.y - 0.50).abs() < 0.12,
        "expected knot 1 near (0.50, 0.50), got {k1:?}"
    );
}

#[test]
fn map_grid_zone_drag_and_waveform_loop_sample_handle_drag_emit_edits() {
    let mut bench = Bench::new((1280.0, 960.0));
    let mut app = editor_app();
    app.view.editor_selection.scope = EditScope::Zone {
        part: 0,
        group: 0,
        zone: 0,
    };
    app.view.editor_selection.pillar = EditorPillar::Components;
    settle(&mut bench, &mut app);

    // 1. Drag Zone 0's body on the Mapping Grid -> emits coalesced SetZoneKeyRange.
    // Zone 0 is key 36..=60 in Fit range 36..=95 (60 keys across), vel 1..=127.
    let grid_r = bench.rect("ed-0-map-grid");
    let zone0_body = Vec2::new(
        grid_r.x + grid_r.w * (12.0 / 60.0),
        grid_r.y + grid_r.h * 0.5,
    );
    let zone0_body_to = Vec2::new(zone0_body.x + grid_r.w * (4.0 / 60.0), zone0_body.y);
    let mut grid_acts = Vec::new();
    bench.hover(zone0_body, &mut |ui| {
        let resp = app::view(ui, &mut app);
        grid_acts.extend(resp.changed);
        resp.el
    });
    bench.press(zone0_body, &mut |ui| {
        let resp = app::view(ui, &mut app);
        grid_acts.extend(resp.changed);
        resp.el
    });
    bench.move_held(zone0_body_to, false, &mut |ui| {
        let resp = app::view(ui, &mut app);
        grid_acts.extend(resp.changed);
        resp.el
    });
    bench.release(zone0_body_to, &mut |ui| {
        let resp = app::view(ui, &mut app);
        grid_acts.extend(resp.changed);
        resp.el
    });
    assert!(
        grid_acts.iter().any(|a| matches!(
            a,
            Action::Edit {
                part: 0,
                tx_id,
                op: EditOp::SetZoneKeyRange {
                    group: 0,
                    zone: 0,
                    lo,
                    hi,
                    ..
                },
            } if *tx_id != 0 && *lo > 36 && *hi > 60
        )),
        "dragging zone body on map grid must emit SetZoneKeyRange: {grid_acts:?}"
    );

    // 2. Drag Zone 0's top velocity boundary (vel_hi=127) downward -> emits SetZoneVelRange.
    let vel_top = Vec2::new(grid_r.x + grid_r.w * (12.0 / 60.0), grid_r.y + 2.0);
    let vel_top_to = Vec2::new(vel_top.x, grid_r.y + grid_r.h * 0.25);
    let mut vel_acts = Vec::new();
    bench.hover(vel_top, &mut |ui| {
        let resp = app::view(ui, &mut app);
        vel_acts.extend(resp.changed);
        resp.el
    });
    bench.press(vel_top, &mut |ui| {
        let resp = app::view(ui, &mut app);
        vel_acts.extend(resp.changed);
        resp.el
    });
    bench.move_held(vel_top_to, false, &mut |ui| {
        let resp = app::view(ui, &mut app);
        vel_acts.extend(resp.changed);
        resp.el
    });
    bench.release(vel_top_to, &mut |ui| {
        let resp = app::view(ui, &mut app);
        vel_acts.extend(resp.changed);
        resp.el
    });
    assert!(
        vel_acts.iter().any(|a| matches!(
            a,
            Action::Edit {
                part: 0,
                tx_id,
                op: EditOp::SetZoneVelRange {
                    group: 0,
                    zone: 0,
                    lo: 1,
                    hi,
                },
            } if *tx_id != 0 && *hi < 127
        )),
        "dragging zone top velocity edge must emit SetZoneVelRange: {vel_acts:?}"
    );

    // 3. Drag Loop Start (12_000 / 48_000 = 0.25) on the Waveform SignalPlot -> emits SetZoneLoop.
    let wave_r = bench.rect("ed-0-wave-plot-0");
    let ls_pt = Vec2::new(wave_r.x + wave_r.w * 0.25, wave_r.y + wave_r.h * 0.5);
    let ls_to = Vec2::new(wave_r.x + wave_r.w * 0.40, ls_pt.y);
    let mut loop_acts = Vec::new();
    bench.hover(ls_pt, &mut |ui| {
        let resp = app::view(ui, &mut app);
        loop_acts.extend(resp.changed);
        resp.el
    });
    bench.press(ls_pt, &mut |ui| {
        let resp = app::view(ui, &mut app);
        loop_acts.extend(resp.changed);
        resp.el
    });
    bench.move_held(ls_to, false, &mut |ui| {
        let resp = app::view(ui, &mut app);
        loop_acts.extend(resp.changed);
        resp.el
    });
    bench.release(ls_to, &mut |ui| {
        let resp = app::view(ui, &mut app);
        loop_acts.extend(resp.changed);
        resp.el
    });
    assert!(
        loop_acts.iter().any(|a| matches!(
            a,
            Action::Edit {
                part: 0,
                tx_id,
                op: EditOp::SetZoneLoop {
                    group: 0,
                    zone: 0,
                    start,
                    end: 36_000,
                    ..
                },
            } if *tx_id != 0 && *start > 12_000 && *start < 36_000
        )),
        "dragging waveform Loop Start rail must emit SetZoneLoop: {loop_acts:?}"
    );

    // 4. Drag Sample Start (0 / 48_000 = 0.0) right on the Waveform SignalPlot -> emits SetZoneSampleStart.
    let ss_pt = Vec2::new(wave_r.x + 1.0, wave_r.y + wave_r.h * 0.5);
    let ss_to = Vec2::new(wave_r.x + wave_r.w * 0.12, ss_pt.y);
    let mut sample_acts = Vec::new();
    bench.hover(ss_pt, &mut |ui| {
        let resp = app::view(ui, &mut app);
        sample_acts.extend(resp.changed);
        resp.el
    });
    bench.press(ss_pt, &mut |ui| {
        let resp = app::view(ui, &mut app);
        sample_acts.extend(resp.changed);
        resp.el
    });
    bench.move_held(ss_to, false, &mut |ui| {
        let resp = app::view(ui, &mut app);
        sample_acts.extend(resp.changed);
        resp.el
    });
    bench.release(ss_to, &mut |ui| {
        let resp = app::view(ui, &mut app);
        sample_acts.extend(resp.changed);
        resp.el
    });
    assert!(
        sample_acts.iter().any(|a| matches!(
            a,
            Action::Edit {
                part: 0,
                tx_id,
                op: EditOp::SetZoneSampleStart {
                    group: 0,
                    zone: 0,
                    start,
                    end: 48_000,
                },
            } if *tx_id != 0 && *start > 0 && *start < 48_000
        )),
        "dragging waveform Sample Start rail must emit SetZoneSampleStart: {sample_acts:?}"
    );
}

/// The waves `actions` give to group LFO shapes.
fn waves(actions: &[Action]) -> Vec<u8> {
    actions
        .iter()
        .filter_map(|a| match a {
            Action::Edit {
                op: EditOp::SetGroupLfo { wave, .. },
                ..
            } => Some(*wave),
            _ => None,
        })
        .collect()
}

#[test]
fn a_rate_edit_in_setup_leaves_the_lfos_wave_alone() {
    // 8 is a drawn curve and 9 the smooth random walk: neither is one of the plain shapes.
    for wave in [0, 5, 6, 8, 9] {
        let mut bench = Bench::new((1280.0, 1400.0));
        let mut app = editor_app();
        let group = &mut app.parts[0].editor.as_mut().expect("a snapshot").groups[0];
        group.lfos[0].wave = wave;
        let id = format!("ed-0-sf-lfo-{}-{}-rate", group.index, group.lfos[0].index);
        settle(&mut bench, &mut app);

        let from = centre(bench.rect(&id));
        let up = Vec2::new(from.x, from.y - 20.0);
        let mut acts = Vec::new();
        let mut view = |ui: &mut Ui| {
            let resp = app::view(ui, &mut app);
            acts.extend(resp.changed);
            resp.el
        };
        bench.hover(from, &mut view);
        bench.press(from, &mut view);
        bench.move_held(up, false, &mut view);
        bench.release(up, &mut view);

        let sent = waves(&acts);
        assert!(!sent.is_empty(), "wave {wave}: the drag must edit the rate");
        assert!(
            sent.iter().all(|&w| w == wave),
            "wave {wave} became {sent:?}"
        );
    }
}

#[test]
fn smooth_random_is_picked_by_name_and_offers_no_curve() {
    let mut bench = Bench::new((1280.0, 1400.0));
    let mut app = editor_app();
    app.view.editor_selection.pillar = EditorPillar::Modulation;
    settle(&mut bench, &mut app);

    let _ = click_id(&mut bench, &mut app, "ed-0-mod-lfo-0-wave");
    settle(&mut bench, &mut app);
    // The two random walks close the menu, Smooth Rnd last.
    let last = (0..40)
        .map(|i| format!("ed-0-mod-lfo-0-wave:{i}"))
        .filter(|id| bench.ui.rect(id.as_str()).is_some())
        .last()
        .expect("the menu is open");
    assert_eq!(waves(&click_id(&mut bench, &mut app, &last)), [9]);

    let group = &mut app.parts[0].editor.as_mut().expect("a snapshot").groups[0];
    group.lfos[0].wave = 9;
    settle(&mut bench, &mut app);
    assert!(bench.ui.rect("ed-0-mod-lfo-0-curve").is_none());
}
