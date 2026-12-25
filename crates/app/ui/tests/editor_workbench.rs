//! Headless MORF `Bench` interaction, EditOp emission, and layout tests for
//! the rebuilt MORF 2 Mega-Patcher Editor Workbench (`PartTab::Editor`).

use std::path::PathBuf;
use std::sync::Arc;

use kontra_protocol::edit::{
    EditOp, EditScope, EditorBus, EditorEffectSlot, EditorEnvelope, EditorGroup, EditorLfo,
    EditorMacro, EditorMacroBinding, EditorModRoute, EditorParam, EditorPillar, EditorRack,
    EditorScriptSlot, EditorSnapshot, EditorZone, LoopMode,
};
use kontra_ui::app::{self, Action, App, Part, PartTab};
use morf::prelude::*;
use morf_kit::testing::{Bench, centre};

fn sample_snapshot() -> EditorSnapshot {
    let peaks: Arc<[f32]> = Arc::from(
        (0..128)
            .map(|i| (i as f32 * 0.25).sin() * 0.85)
            .collect::<Vec<_>>(),
    );
    EditorSnapshot {
        part: 0,
        library_name: "Mega Synth".into(),
        format_tag: "Kontakt".into(),
        active_voices: 6,
        instrument_volume_db: -3.0,
        instrument_pan: 0.0,
        instrument_tune_semitones: 0.0,
        buses: vec![
            EditorBus {
                index: 0,
                name: "Main Bus".into(),
                volume_db: 0.0,
                pan: 0.0,
                muted: false,
                solo: false,
                output: 0,
                sends: vec![(0, "Hall".into(), -12.0)],
            },
            EditorBus {
                index: 1,
                name: "Sub Bus".into(),
                volume_db: -6.0,
                pan: 0.0,
                muted: false,
                solo: false,
                output: 1,
                sends: Vec::new(),
            },
        ],
        groups: vec![
            EditorGroup {
                index: 0,
                name: "Strings Legato".into(),
                zone_count: 2,
                active_voices: 4,
                bus: 0,
                source_mode: "DFD".into(),
                keytrack: 1.0,
                speed: 1.0,
                muted: false,
                solo: false,
                purged: false,
                volume_db: 0.0,
                pan: 0.0,
                tune_semitones: 0.0,
                start_rule_summary: "Always".into(),
                fired_last_note: true,
                ram_bytes: 12 * 1024 * 1024,
                envelope: EditorEnvelope {
                    attack_ms: 25.0,
                    hold_ms: 10.0,
                    decay_ms: 300.0,
                    sustain: 0.8,
                    release_ms: 400.0,
                },
                lfos: vec![EditorLfo {
                    index: 0,
                    wave: 0,
                    wave_name: "Sine".into(),
                    rate_hz: 3.5,
                    fade_ms: 120.0,
                    phase: 0.0,
                    free_clock: false,
                    synced: true,
                    ..Default::default()
                }],
            },
            EditorGroup {
                index: 1,
                name: "Strings Spiccato".into(),
                zone_count: 1,
                active_voices: 2,
                bus: 1,
                source_mode: "Sampler".into(),
                keytrack: 1.0,
                speed: 1.0,
                muted: false,
                solo: false,
                purged: false,
                volume_db: -2.0,
                pan: 0.1,
                tune_semitones: 0.0,
                start_rule_summary: "RR 1/2".into(),
                fired_last_note: false,
                ram_bytes: 4 * 1024 * 1024,
                envelope: EditorEnvelope::default(),
                lfos: Vec::new(),
            },
        ],
        zones: vec![
            EditorZone {
                group: 0,
                index: 0,
                sample_name: "Violin_C3_v100.wav".into(),
                key_lo: 36,
                key_hi: 60,
                vel_lo: 1,
                vel_hi: 127,
                root: 48,
                volume_db: 0.0,
                pan: 0.0,
                tune_semitones: 0.0,
                reverse: false,
                start: 0,
                end: 48_000,
                loop_start: 12_000,
                loop_end: 36_000,
                loop_crossfade: 512,
                loop_mode: LoopMode::Forward,
                purged: false,
                crossfade: (2, 2, 10, 10),
                slices: vec![12_000, 24_000],
                peaks: Arc::clone(&peaks),
            },
            EditorZone {
                group: 0,
                index: 1,
                sample_name: "Violin_C5_v100.wav".into(),
                key_lo: 61,
                key_hi: 84,
                vel_lo: 1,
                vel_hi: 127,
                root: 72,
                volume_db: 0.0,
                pan: 0.0,
                tune_semitones: 0.0,
                reverse: false,
                start: 0,
                end: 44_100,
                loop_start: 0,
                loop_end: 0,
                loop_crossfade: 0,
                loop_mode: LoopMode::Off,
                purged: true,
                crossfade: (0, 0, 0, 0),
                slices: Vec::new(),
                peaks,
            },
        ],
        effects: vec![EditorEffectSlot {
            rack: EditorRack::Group(0),
            slot: 0,
            kind: "LP Filter".into(),
            empty: false,
            bypassed: false,
            params: vec![EditorParam {
                id: 0,
                name: "Cutoff".into(),
                norm: 0.65,
                default_norm: 0.5,
                display: "4.2 kHz".into(),
                pinned: false,
            }],
        }],
        available_effects: vec![
            "LP Filter".into(),
            "Compressor".into(),
            "Delay".into(),
            "Reverb".into(),
        ],
        mod_routes: vec![EditorModRoute {
            index: 0,
            group: 0,
            source: "LFO 1".into(),
            target: "Cutoff".into(),
            depth: 0.35,
            bypassed: false,
            telemetry_slot: Some(0),
            script_driven: false,
        }],
        macros: vec![EditorMacro {
            index: 0,
            name: "Brightness".into(),
            value: 0.6,
            default_value: 0.5,
            bindings: vec![EditorMacroBinding {
                target_id: "editor:fx.group.0.0.param.0".into(),
                min: 0.2,
                max: 0.9,
            }],
        }],
        scripts: vec![EditorScriptSlot {
            slot: 0,
            name: "Legato Engine".into(),
            language: "KSP".into(),
            bypassed: false,
            runs: 42,
            faults: 0,
            last_message: "Legato ready".into(),
            source: "on init\n  message(\"Legato ready\")\nend on".into(),
            diagnostics: Vec::new(),
            cpu_us: 14.5,
        }],
        mpe_curve: [0.0, 0.25, 0.5, 0.75, 1.0],
        can_undo: true,
        can_redo: true,
        undo_label: "Group Mix".into(),
        redo_label: "Add Zone".into(),
        ab_original: false,
        delta_count: 3,
        delta_saved: false,
        override_count: 1,
        ram_bytes: 16 * 1024 * 1024,
        disk_bytes: 256 * 1024 * 1024,
        revision: 7,
    }
}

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

    let acts = click_id(&mut bench, &mut app, "ed-0-tree-bus-0-out");
    assert!(acts.iter().any(|a| matches!(
        a,
        Action::Edit {
            part: 0,
            op: EditOp::SetBusOutput { bus: 0, output: 1 },
            ..
        }
    )));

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

    // Purge emits SetZonePurged
    let acts = click_id(&mut bench, &mut app, "ed-0-zone-0-purge");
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
                slices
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

    // Click source pill then target pill patches a live AddModRoute
    let _ = click_id(&mut bench, &mut app, "ed-0-mod-src-pill-0");
    settle(&mut bench, &mut app);
    let acts = click_id(&mut bench, &mut app, "ed-0-mod-tgt-pill-3");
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
        } if source == "LFO 1" && target == "Filter Cutoff"
    )));

    // Switch to Macros & UI tab (index 4 in ed-0-tabs)
    let _ = click_id(&mut bench, &mut app, "ed-0-tabs:4");
    settle(&mut bench, &mut app);
    let acts = click_id(&mut bench, &mut app, "ed-0-macro-add");
    assert!(acts.iter().any(|a| matches!(
        a,
        Action::Edit {
            part: 0,
            op: EditOp::AddMacro { .. },
            ..
        }
    )));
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

    // Dragging the live macro knob MUST emit EditOp::SetMacroValue (not only local UI state!)
    let knob_r = bench.rect("ed-0-macro-live-0");
    let start = centre(knob_r);
    let end = morf::Vec2::new(start.x, start.y - 40.0);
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
        "dragging live macro knob must emit EditOp::SetMacroValue"
    );

    // Switch to Scripts tab (index 5): multi-line script editing preserves `\n` on Compile & Apply!
    let _ = click_id(&mut bench, &mut app, "ed-0-tabs:5");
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

    // Switch to Profiler tab (index 6) and verify real pixel render at two viewport sizes
    let _ = click_id(&mut bench, &mut app, "ed-0-tabs:6");
    settle(&mut bench, &mut app);
    assert!(bench.ui.rect("ed-0-prof-copy").is_some());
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

    // Remove slot 0
    let acts = click_id(&mut bench, &mut app, "ed-0-fxc-rack-rem-0");
    assert!(acts.iter().any(|a| matches!(
        a,
        Action::Edit {
            part: 0,
            op: EditOp::RemoveEffect { slot: 0, .. },
            ..
        }
    )));

    // Open multi-column action_menu on slot 1 and pick row 1 ("LP Filter", after heading row 0)
    let _ = click_id(&mut bench, &mut app, "ed-0-fxc-rack-pick-1");
    settle(&mut bench, &mut app);
    let acts = click_id(&mut bench, &mut app, "ed-0-fxc-rack-pick-1:1");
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

#[test]
fn all_seven_tabs_render_cleanly_at_compact_and_wide_viewports() {
    for size in [(1280.0, 800.0), (960.0, 640.0)] {
        let mut bench = Bench::new(size);
        let mut app = editor_app();
        settle(&mut bench, &mut app);
        for tab_i in 0..7 {
            let tab_id = format!("ed-0-tabs:{tab_i}");
            let _ = click_id(&mut bench, &mut app, &tab_id);
            settle(&mut bench, &mut app);
            assert!(
                bench.ui.rect("ed-0-main-scroll").is_some(),
                "tab {tab_i} at {size:?} must lay out main workbench pane"
            );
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
