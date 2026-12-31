//! Behavioral tests for Parity Lane 5: honest diagnostics surfacing, Report tab
//! 1-click Copy/Save Report actions, part warning banner, and multi-slot PerfView tabs.

use crate::common::{click, settle};
use kontra_ui::app::{self, Action, App, Face, Part, PartHealth, PartTab, ScriptIssue, Tab};
use kontra_ui_model::{Interface, Page, Size as ModelSize};
use morf::prelude::{El, ElKind, Input, Size, Ui};

fn collect_texts(el: &El, out: &mut Vec<String>) {
    if let ElKind::Text(s) = &el.kind {
        out.push(s.as_str().to_owned());
    }
    for child in &el.children {
        collect_texts(child, out);
    }
}

fn render_texts(ui: &mut Ui, app: &mut App) -> Vec<String> {
    ui.begin_frame(Input::default(), Size::new(900., 600.), 1. / 60.);
    let r = app::view(ui, app);
    let mut texts = Vec::new();
    collect_texts(&r.el, &mut texts);
    let _ = ui.end_frame(r.el);
    texts
}

#[test]
fn report_tab_renders_copy_and_save_buttons_and_never_hides_script_issues() {
    let mut ui = kontra_ui::ui();
    let mut app = App {
        parts: vec![Part {
            name: "Omnia Choir".into(),
            library: "Audio Imperia".into(),
            script_issues: vec![
                ScriptIssue {
                    slot: 0,
                    name: "Main".into(),
                    dialect: "KSP".into(),
                    status: "compile error".into(),
                    detail: "unexpected '?' token".into(),
                    fault_count: 0,
                    fault_breakdown: Vec::new(),
                },
                ScriptIssue {
                    slot: 1,
                    name: "FX".into(),
                    dialect: "KSP".into(),
                    status: "runtime fault".into(),
                    detail: "index 99 out of range".into(),
                    fault_count: 4,
                    fault_breakdown: vec![("out_of_range".into(), 4)],
                },
            ],
            health_summary: Some(PartHealth {
                format_label: "Kontakt NKI".into(),
                groups: 12,
                zones_translated: 100,
                zones_prepared: 94,
                unprepared_reasons: vec![("missing NCW sample".into(), 6)],
                missing_files: vec!["Choir_C4.ncw".into()],
                perf_slots: Vec::new(),
                active_perf_slot: 0,
                ..PartHealth::default()
            }),
            ..Part::default()
        }],
        ..App::default()
    };
    app.view.tab = Tab::Report;

    settle(&mut ui, &mut app);
    let texts = render_texts(&mut ui, &mut app);
    let joined = texts.join("\n");

    assert!(
        texts.iter().any(|t| t == "Copy Report"),
        "Report tab must render 'Copy Report' button: {texts:?}"
    );
    assert!(
        texts.iter().any(|t| t == "Save Report"),
        "Report tab must render 'Save Report' button: {texts:?}"
    );
    assert!(
        joined.contains("Loaded Instruments & Script Health"),
        "Report tab must show Loaded Instruments & Script Health section:\n{joined}"
    );
    assert!(
        joined.contains("FAILED — unexpected '?' token"),
        "Report tab must show exact script compile error:\n{joined}"
    );
    assert!(
        joined.contains("4 runtime faults"),
        "Report tab must show runtime fault count:\n{joined}"
    );
    assert!(
        joined.contains("94 / 100 zones (6 dropped)"),
        "Report tab must show dropped zones:\n{joined}"
    );
    assert!(
        joined.contains("Choir_C4.ncw"),
        "Report tab must list missing assets:\n{joined}"
    );
    assert!(
        !joined.contains("No known loading issues detected."),
        "Report tab must NEVER say 'No known loading issues detected.' when script issues exist:\n{joined}"
    );

    let copy_actions = click(&mut ui, &mut app, "report-copy");
    assert!(
        copy_actions.contains(&Action::CopyDiagnostics),
        "Clicking Copy Report must emit Action::CopyDiagnostics: {copy_actions:?}"
    );

    let save_actions = click(&mut ui, &mut app, "report-save");
    assert!(
        save_actions.contains(&Action::SaveDiagnostics),
        "Clicking Save Report must emit Action::SaveDiagnostics: {save_actions:?}"
    );

    // A healthy part with no diagnostics or script issues MAY show the clean message.
    let mut clean_ui = kontra_ui::ui();
    let mut clean_app = App {
        parts: vec![Part {
            name: "Clean Piano".into(),
            script_issues: vec![ScriptIssue {
                slot: 0,
                name: "Main".into(),
                dialect: "KSP".into(),
                status: "ok".into(),
                detail: String::new(),
                fault_count: 0,
                fault_breakdown: Vec::new(),
            }],
            health_summary: Some(PartHealth {
                format_label: "Kontakt NKI".into(),
                groups: 2,
                zones_translated: 88,
                zones_prepared: 8,
                zones_dormant: 80,
                ..PartHealth::default()
            }),
            ..Part::default()
        }],
        ..App::default()
    };
    assert!(!clean_app.parts[0].has_health_warning());
    clean_app.view.tab = Tab::Report;
    settle(&mut clean_ui, &mut clean_app);
    let clean_joined = render_texts(&mut clean_ui, &mut clean_app).join("\n");
    assert!(
        clean_joined.contains("No known loading issues detected."),
        "Clean healthy instrument should show clean status:\n{clean_joined}"
    );
}

#[test]
fn part_warning_banner_shows_counts_and_triggers_view_and_copy_report() {
    let mut ui = kontra_ui::ui();
    let mut app = App {
        parts: vec![Part {
            name: "Playbox".into(),
            library: "NI Playbox".into(),
            open: true,
            script_issues: vec![
                ScriptIssue {
                    slot: 0,
                    name: "Main".into(),
                    dialect: "KSP".into(),
                    status: "compile error".into(),
                    detail: "syntax error".into(),
                    fault_count: 0,
                    fault_breakdown: Vec::new(),
                },
                ScriptIssue {
                    slot: 1,
                    name: "Arp".into(),
                    dialect: "KSP".into(),
                    status: "runtime fault".into(),
                    detail: "div by zero".into(),
                    fault_count: 3,
                    fault_breakdown: vec![("divide_by_zero".into(), 3)],
                },
            ],
            health_summary: Some(PartHealth {
                format_label: "Kontakt NKI".into(),
                groups: 4,
                zones_translated: 40,
                zones_prepared: 40,
                missing_files: vec!["bg.png".into(), "knob.png".into()],
                ..PartHealth::default()
            }),
            ..Part::default()
        }],
        ..App::default()
    };
    app.view.tab = Tab::Rack;
    settle(&mut ui, &mut app);

    assert!(
        ui.rect("part-0-warning-banner").is_some(),
        "Warning banner must appear when script issues or missing assets exist"
    );
    let texts = render_texts(&mut ui, &mut app).join("\n");
    assert!(
        texts.contains("1 script failed to compile"),
        "Banner must state compile error count:\n{texts}"
    );
    assert!(
        texts.contains("3 runtime faults"),
        "Banner must state runtime fault count:\n{texts}"
    );
    assert!(
        texts.contains("2 missing assets"),
        "Banner must state missing asset count:\n{texts}"
    );

    let copy_actions = click(&mut ui, &mut app, "part-0-copy-report");
    assert!(
        copy_actions.contains(&Action::CopyDiagnostics),
        "Banner Copy Report must emit Action::CopyDiagnostics: {copy_actions:?}"
    );

    click(&mut ui, &mut app, "part-0-view-report");
    assert_eq!(
        app.view.tab,
        Tab::Report,
        "Banner View Report must switch directly to Tab::Report"
    );
}

#[test]
fn multi_slot_perfview_selector_emits_select_perf_slot() {
    let mut tree = Interface::default();
    tree.pages.push(Page {
        name: "Perf".into(),
        size: ModelSize {
            width: 640.,
            height: 240.,
        },
        ..Page::default()
    });

    let mut ui = kontra_ui::ui();
    let mut app = App {
        parts: vec![Part {
            name: "Multi Script Synth".into(),
            open: true,
            tab: PartTab::Interface,
            face: Some(Face {
                tree: tree.clone(),
                pictures: kontra_ui::Pictures::new(Box::new(|_| None)),
                gesture: kontra_ui::input::Gesture::default(),
                meters: Default::default(),
            }),
            health_summary: Some(PartHealth {
                format_label: "Kontakt NKI".into(),
                groups: 2,
                zones_translated: 16,
                zones_prepared: 16,
                perf_slots: vec![(0, "Main".into()), (1, "Mixer".into()), (2, "FX".into())],
                active_perf_slot: 0,
                ..PartHealth::default()
            }),
            ..Part::default()
        }],
        ..App::default()
    };
    app.view.tab = Tab::Rack;
    settle(&mut ui, &mut app);

    assert!(
        ui.rect("part-0-perf-slots").is_some(),
        "Multi-slot PerfView strip must render when perf_slots.len() > 1"
    );
    assert!(ui.rect("part-0-perf-slot-0").is_some());
    assert!(ui.rect("part-0-perf-slot-1").is_some());
    assert!(ui.rect("part-0-perf-slot-2").is_some());

    let actions = click(&mut ui, &mut app, "part-0-perf-slot-1");
    assert!(
        actions.contains(&Action::SelectPerfSlot(0, 1)),
        "Clicking slot 1 tab must emit Action::SelectPerfSlot(0, 1): {actions:?}"
    );
    assert_eq!(
        app.parts[0]
            .health_summary
            .as_ref()
            .map(|h| h.active_perf_slot),
        Some(1)
    );

    let actions2 = click(&mut ui, &mut app, "part-0-perf-slot-2");
    assert!(
        actions2.contains(&Action::SelectPerfSlot(0, 2)),
        "Clicking slot 2 tab must emit Action::SelectPerfSlot(0, 2): {actions2:?}"
    );
    assert_eq!(
        app.parts[0]
            .health_summary
            .as_ref()
            .map(|h| h.active_perf_slot),
        Some(2)
    );

    // Single-slot PerfView must NOT render the tab strip.
    app.parts[0].health_summary.as_mut().unwrap().perf_slots = vec![(0, "Main".into())];
    settle(&mut ui, &mut app);
    assert!(
        ui.rect("part-0-perf-slots").is_none(),
        "Single-slot PerfView must not render a tab strip"
    );
}

#[test]
fn unified_health_view_folds_part_and_group_profiler_readings() {
    use kontra_protocol::edit::{EditorGroup, EditorSnapshot, EditorZone};

    let mut ui = kontra_ui::ui();
    let mut app = App::default();
    let part = Part {
        name: "Chamber Strings".into(),
        editor: Some(EditorSnapshot {
            library_name: "Chamber Strings".into(),
            active_voices: 14,
            ram_bytes: 256 * 1024 * 1024,
            groups: vec![EditorGroup {
                index: 0,
                name: "1st Violins".into(),
                active_voices: 8,
                zone_count: 12,
                ram_bytes: 128 * 1024 * 1024,
                ..EditorGroup::default()
            }],
            zones: vec![EditorZone {
                index: 0,
                group: 0,
                sample_name: "Vln_C4.wav".into(),
                ..EditorZone::default()
            }],
            ..EditorSnapshot::default()
        }),
        ..Part::default()
    };
    app.parts.push(part);
    app.view.tab = Tab::Report;
    settle(&mut ui, &mut app);

    assert!(ui.rect("health-scope-bar").is_some());
    assert!(ui.rect("health-scope-all").is_some());
    assert!(ui.rect("health-scope-part-0").is_some());
    assert!(ui.rect("health-part-readings-0").is_none());

    // Selecting Part 0 in the unified Health scope bar folds in the part/group profiler readings.
    let _ = click(&mut ui, &mut app, "health-scope-part-0");
    settle(&mut ui, &mut app);
    assert!(
        ui.rect("health-part-readings-0").is_some(),
        "selecting Part 0 scope must mount folded part/group profiler readings"
    );
    assert!(ui.rect("ed-0-prof-copy").is_some());
    let texts = render_texts(&mut ui, &mut app);
    assert!(
        texts.iter().any(|t| t.contains("1st Violins")),
        "folded Health view must list per-group telemetry: {texts:?}"
    );
}
