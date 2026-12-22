//! Real `morf::Ui` integration proofs for KONTRA's unified `morf-kit-shell`
//! overlay (`PluginShellOverlay`, `ShellModal::{Settings, About, Diagnostics}`),
//! mandatory anonymous diagnostics opt-out row (`KONTRA-36`), `file_path_menu`
//! folder actions, Escape/scrim dismissal, and `clamped_modal_bounds`.

mod common;

use common::{about_app, click, frame, frame_at, settle};
use kontra_ui::app::{Action, App, FilePick, Sheet};
use morf::MotionPolicy;
use morf::prelude::{Button, Buttons, Input, Key, KeyPress, Mods, PointerInput, Size, Ui, Vec2};
use morf_kit_shell::{OVERLAY_SCRIM_ID, ShellModal};

fn press_escape(ui: &mut Ui, app: &mut App) -> Vec<Action> {
    let (mut out, _) = frame(
        ui,
        app,
        Input {
            keys: vec![KeyPress {
                key: Key::Escape,
                mods: Mods::default(),
            }],
            ..Input::default()
        },
    );
    out.extend(settle(ui, app));
    out
}

fn click_point(ui: &mut Ui, app: &mut App, at: Vec2) -> Vec<Action> {
    let mut out = Vec::new();
    for (down, pressed, released) in [
        (Buttons::PRIMARY, Some(Button::Primary), None),
        (Buttons::default(), None, Some(Button::Primary)),
    ] {
        out.extend(
            frame(
                ui,
                app,
                Input {
                    pointer: PointerInput {
                        pos: Some(at),
                        down,
                        pressed,
                        released,
                        ..Default::default()
                    },
                    ..Default::default()
                },
            )
            .0,
        );
    }
    out.extend(settle(ui, app));
    out
}

#[test]
fn settings_diagnostics_opt_out_toggles_cleanly_via_plugin_shell_overlay() {
    let mut ui = kontra_ui::ui();
    let mut app = about_app();
    assert!(
        app.settings_state.common.diagnostics_opt_in,
        "anonymous diagnostics must default ON (opt-out)"
    );
    assert_eq!(app.view.shell.active(), ShellModal::None);

    // Open Settings via app menu.
    settle(&mut ui, &mut app);
    click(&mut ui, &mut app, "app-menu");
    assert_eq!(app.view.menu.as_deref(), Some("app-menu"));
    assert!(
        ui.rect("app-menu-popup/0").is_some(),
        "app-menu-popup/0 must exist"
    );
    click(&mut ui, &mut app, "app-menu-popup/0");
    assert_eq!(app.view.sheet, Some(Sheet::Settings));
    assert_eq!(app.view.shell.active(), ShellModal::Settings);
    assert!(ui.rect(OVERLAY_SCRIM_ID).is_some());

    // Switch to Privacy tab and toggle anonymous diagnostics OFF -> emits Action::DiagnosticsEnabled(false).
    click(&mut ui, &mut app, "settings.tab.privacy");
    assert!(ui.rect("settings.body.privacy").is_some());
    let actions = click(&mut ui, &mut app, "settings-diagnostics-opt-out");
    assert!(!app.settings_state.common.diagnostics_opt_in);
    assert!(
        actions.contains(&Action::DiagnosticsEnabled(false)),
        "expected Action::DiagnosticsEnabled(false), got {actions:?}"
    );

    // Subsequent idle frame emits no duplicate diagnostics event.
    let idle = settle(&mut ui, &mut app);
    assert!(
        !idle
            .iter()
            .any(|a| matches!(a, Action::DiagnosticsEnabled(_))),
        "idle frame must not re-emit DiagnosticsEnabled: {idle:?}"
    );

    // Toggle back ON -> emits Action::DiagnosticsEnabled(true).
    let actions = click(&mut ui, &mut app, "settings-diagnostics-opt-out");
    assert!(app.settings_state.common.diagnostics_opt_in);
    assert!(
        actions.contains(&Action::DiagnosticsEnabled(true)),
        "expected Action::DiagnosticsEnabled(true), got {actions:?}"
    );

    // Close via Settings backdrop scrim click.
    click_point(&mut ui, &mut app, Vec2::new(8.0, 8.0));
    assert_eq!(app.view.sheet, None);
    assert_eq!(app.view.shell.active(), ShellModal::None);
}

#[test]
fn settings_escape_closes_floating_dropdown_before_closing_overlay() {
    let mut ui = kontra_ui::ui();
    let mut app = about_app();
    app.view.sheet = Some(Sheet::Settings);
    settle(&mut ui, &mut app);

    // Switch to Interface & Theme tab and open floating dropdown inside Settings.
    click(&mut ui, &mut app, "settings.tab.interface");
    assert!(ui.rect("settings.body.interface").is_some());
    click(&mut ui, &mut app, "theme-preset");
    assert_eq!(app.view.menu.as_deref(), Some("theme-preset"));
    assert_eq!(app.view.shell.active(), ShellModal::Settings);

    // First Escape closes only the dropdown; Settings stays open.
    press_escape(&mut ui, &mut app);
    assert_eq!(app.view.menu, None);
    assert_eq!(app.view.sheet, Some(Sheet::Settings));
    assert_eq!(app.view.shell.active(), ShellModal::Settings);

    // Second Escape closes the Settings overlay.
    press_escape(&mut ui, &mut app);
    assert_eq!(app.view.sheet, None);
    assert_eq!(app.view.shell.active(), ShellModal::None);
}

#[test]
fn shell_switches_between_settings_about_and_diagnostics_and_emits_actions() {
    let mut ui = kontra_ui::ui();
    let mut app = about_app();
    app.report = vec!["[Audible] part 1: missing FX".into()];
    app.perf.total_cpu_pct = 14.5;
    app.perf.voices = 8;
    app.perf.blocks = 4;
    app.view.sheet = None;
    settle(&mut ui, &mut app);
    assert_eq!(app.view.shell.active(), ShellModal::None);

    // App menu -> About.
    click(&mut ui, &mut app, "app-menu");
    assert!(ui.rect("app-menu-popup/1").is_some());
    click(&mut ui, &mut app, "app-menu-popup/1");
    assert_eq!(app.view.sheet, Some(Sheet::About));
    assert_eq!(app.view.shell.active(), ShellModal::About);
    assert!(ui.rect("about").is_some());
    let open_link = click(&mut ui, &mut app, "about.link.0");
    assert!(
        open_link.iter().any(
            |a| matches!(a, Action::OpenUrl(u) if u == "https://github.com/DerpcatMusic/KONTRA")
        ),
        "expected Action::OpenUrl from About link, got {open_link:?}"
    );
    click(&mut ui, &mut app, "about.close");
    assert_eq!(app.view.sheet, None);
    assert_eq!(app.view.shell.active(), ShellModal::None);

    // App menu -> Diagnostics.
    click(&mut ui, &mut app, "app-menu");
    assert!(ui.rect("app-menu-popup/2").is_some());
    click(&mut ui, &mut app, "app-menu-popup/2");
    assert_eq!(app.view.sheet, Some(Sheet::Diagnostics));
    assert_eq!(app.view.shell.active(), ShellModal::Diagnostics);
    assert!(ui.rect("diagnostics").is_some());
    assert!(ui.rect("diagnostics.panel").is_some());

    let copy_actions = click(&mut ui, &mut app, "diagnostics.panel.copy_sysinfo");
    assert!(
        copy_actions.contains(&Action::CopyDiagnostics),
        "expected Action::CopyDiagnostics, got {copy_actions:?}"
    );
    assert!(app.diagnostics_state.is_copied());

    let issue_actions = click(&mut ui, &mut app, "diagnostics.panel.report");
    assert!(
        issue_actions.iter().any(|a| matches!(
            a,
            Action::OpenUrl(u) if u == "https://github.com/DerpcatMusic/KONTRA/issues/new"
        )),
        "expected Action::OpenUrl for GitHub issue, got {issue_actions:?}"
    );

    click(&mut ui, &mut app, "diagnostics.close");
    assert_eq!(app.view.sheet, None);
    assert_eq!(app.view.shell.active(), ShellModal::None);
}

#[test]
fn settings_folder_file_path_menu_emits_reveal_action() {
    let mut ui = kontra_ui::ui();
    let mut app = about_app();
    app.view.sheet = Some(Sheet::Settings);
    settle(&mut ui, &mut app);

    click(&mut ui, &mut app, "folder-actions-0");
    assert_eq!(app.view.menu.as_deref(), Some("folder-actions-0"));
    assert!(ui.rect("folder-actions-0:0").is_some());

    // First entry is platform-native Reveal in File Manager / Finder / Explorer.
    let actions = click(&mut ui, &mut app, "folder-actions-0:0");
    assert!(
        actions.contains(&Action::RevealPath("/music/libraries".into())),
        "expected Action::RevealPath, got {actions:?}"
    );
    assert_eq!(app.view.menu, None);
}

#[test]
fn shell_modals_clamp_inside_small_viewport() {
    let small = Size::new(420.0, 300.0);
    for (sheet, id) in [
        (Sheet::Settings, "settings"),
        (Sheet::About, "about"),
        (Sheet::Diagnostics, "diagnostics"),
    ] {
        let mut ui = kontra_ui::ui();
        let mut app = about_app();
        app.view.sheet = Some(sheet);
        for _ in 0..4 {
            frame_at(&mut ui, &mut app, small, Input::default(), 1.0 / 60.0);
        }
        let r = ui
            .rect(id)
            .unwrap_or_else(|| panic!("{id} must be laid out at {small:?}"));
        assert!(
            r.x >= -0.5 && r.y >= -0.5 && r.x + r.w <= small.w + 0.5 && r.y + r.h <= small.h + 0.5,
            "{id} rect {r:?} exceeds small viewport {small:?}"
        );
        if id == "diagnostics" {
            let inner = ui
                .rect("diagnostics.panel")
                .expect("diagnostics.panel must have its own distinct rect");
            assert!(
                r.h > inner.h,
                "outer modal_card {r:?} must wrap distinct inner diagnostics.panel {inner:?}"
            );
            assert!(
                inner.x >= r.x - 0.5
                    && inner.y >= r.y - 0.5
                    && inner.x + inner.w <= r.x + r.w + 0.5
                    && inner.y + inner.h <= r.y + r.h + 0.5,
                "diagnostics.panel {inner:?} exceeds outer card {r:?}"
            );
            assert!(
                inner.x >= -0.5
                    && inner.y >= -0.5
                    && inner.x + inner.w <= small.w + 0.5
                    && inner.y + inner.h <= small.h + 0.5,
                "diagnostics.panel {inner:?} exceeds small viewport {small:?}"
            );
        }
    }
}

fn click_without_settle(ui: &mut Ui, app: &mut App, id: &str) -> bool {
    let Some(r) = ui.rect(id) else {
        return false;
    };
    let at = Vec2::new(r.x + r.w / 2., r.y + r.h / 2.);
    for (down, pressed, released) in [
        (Buttons::PRIMARY, Some(Button::Primary), None),
        (Buttons::default(), None, Some(Button::Primary)),
    ] {
        let _ = frame(
            ui,
            app,
            Input {
                pointer: PointerInput {
                    pos: Some(at),
                    down,
                    pressed,
                    released,
                    ..Default::default()
                },
                ..Default::default()
            },
        );
    }
    true
}

#[test]
fn app_menu_switches_to_about_and_diagnostics_on_same_frame_with_motion_off() {
    for (menu_item, want_sheet, want_modal, want_rect) in [
        ("app-menu-popup/1", Sheet::About, ShellModal::About, "about"),
        (
            "app-menu-popup/2",
            Sheet::Diagnostics,
            ShellModal::Diagnostics,
            "diagnostics",
        ),
    ] {
        let mut ui = kontra_ui::ui();
        ui.set_motion_policy(MotionPolicy::Off);
        let mut app = about_app();
        // Prime layout once (no animation settle loop needed under MotionPolicy::Off).
        let _ = frame(&mut ui, &mut app, Input::default());
        assert!(click_without_settle(&mut ui, &mut app, "app-menu"));

        // Exact click-release frame must render the target modal immediately without settle().
        assert!(
            click_without_settle(&mut ui, &mut app, menu_item),
            "{menu_item} must be laid out before click"
        );
        assert_eq!(app.view.sheet, Some(want_sheet));
        assert_eq!(app.view.shell.active(), want_modal);
        assert!(
            ui.rect(want_rect).is_some(),
            "{want_rect} must render on the exact click-release frame under MotionPolicy::Off"
        );
    }
}

#[test]
fn file_pick_interrupting_settings_resets_shell_overlay_memory() {
    let mut ui = kontra_ui::ui();
    let mut app = about_app();
    app.view.sheet = Some(Sheet::Settings);
    settle(&mut ui, &mut app);
    // Switch to Interface & Theme and open a floating dropdown so overlay memory records had_floating = true.
    click(&mut ui, &mut app, "settings.tab.interface");
    click(&mut ui, &mut app, "theme-preset");
    assert_eq!(app.view.menu.as_deref(), Some("theme-preset"));

    // Interrupt with FilePick while Settings had an open floating popup.
    app.pick = Some(FilePick {
        part: 0,
        save: false,
        names: vec!["One".into()],
    });
    settle(&mut ui, &mut app);
    assert_eq!(app.view.shell.active(), ShellModal::None);

    // Dismiss FilePick and clear stale menu; Settings scrim click must immediately dismiss
    // (proving overlay memory had_floating was reset rather than stuck true).
    app.pick = None;
    app.view.menu = None;
    settle(&mut ui, &mut app);
    assert_eq!(app.view.shell.active(), ShellModal::Settings);
    click_point(&mut ui, &mut app, Vec2::new(8.0, 8.0));
    assert_eq!(app.view.sheet, None);
    assert_eq!(app.view.shell.active(), ShellModal::None);
}
