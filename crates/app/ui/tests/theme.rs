//! Instance-scoped theme tests: each `App` / `Ui` instance owns its own
//! `Look` with zero process-global mutable state.

mod common;
use common::{about_app, click, settle};
use kontra_ui::app::Action;
use kontra_ui::theme::Look;
use morf::theme::Plane;
use morf_kit_shell::ShellModal;

/// A preset picked in Settings applies on the next frame and asks the host
/// to save its tokens; Reset brings back the neutral default.
#[test]
fn a_theme_preset_applies_at_once_and_is_saved() {
    let mut ui = kontra_ui::ui();
    let mut app = about_app();
    app.shell.open(ShellModal::Settings);
    settle(&mut ui, &mut app);
    click(&mut ui, &mut app, "theme-preset");
    settle(&mut ui, &mut app);
    let mut actions = click(&mut ui, &mut app, "theme-preset:1");
    actions.extend(settle(&mut ui, &mut app));
    let midnight = Look::PRESETS[1].1;
    assert_eq!(app.look, midnight);
    assert_eq!(
        ui.color_tokens().plane(Plane::Page),
        midnight.derived_tokens().plane(Plane::Page)
    );
    assert!(
        actions.contains(&Action::Theme(midnight.tokens())),
        "{actions:?}"
    );
    click(&mut ui, &mut app, "theme-reset");
    settle(&mut ui, &mut app);
    assert_eq!(app.look, Look::GRAPHITE);
    assert_eq!(
        ui.color_tokens().plane(Plane::Page),
        Look::GRAPHITE.derived_tokens().plane(Plane::Page)
    );
}

/// Two editor instances in the same process (e.g., two DAW tracks with KONTRA
/// open simultaneously) maintain completely independent `Look` and `Ui` themes.
#[test]
fn two_instances_never_clobber_each_others_theme() {
    let mut ui_a = Look::GRAPHITE.ui();
    let mut app_a = about_app();
    app_a.look = Look::GRAPHITE;

    let mut ui_b = Look::ORIGINAL.ui();
    let mut app_b = about_app();
    app_b.look = Look::ORIGINAL;

    app_a.shell.open(ShellModal::Settings);
    settle(&mut ui_a, &mut app_a);
    settle(&mut ui_b, &mut app_b);

    // Switch instance A to Midnight while instance B stays on Original.
    click(&mut ui_a, &mut app_a, "theme-preset");
    settle(&mut ui_a, &mut app_a);
    click(&mut ui_a, &mut app_a, "theme-preset:1");
    settle(&mut ui_a, &mut app_a);

    // Render instance B again and verify neither clobbered the other.
    settle(&mut ui_b, &mut app_b);
    let midnight = Look::PRESETS[1].1;
    assert_eq!(app_a.look, midnight);
    assert_eq!(app_b.look, Look::ORIGINAL);
    assert_eq!(
        ui_a.color_tokens().plane(Plane::Page),
        midnight.derived_tokens().plane(Plane::Page)
    );
    assert_eq!(
        ui_b.color_tokens().plane(Plane::Page),
        Look::ORIGINAL.derived_tokens().plane(Plane::Page)
    );
    assert_ne!(
        ui_a.color_tokens().plane(Plane::Page),
        ui_b.color_tokens().plane(Plane::Page)
    );
}
