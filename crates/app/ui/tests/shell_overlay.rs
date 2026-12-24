//! What KONTRA puts into the shared shell; `morf-kit-shell` tests the shell itself.

mod common;

use common::{about_app, click, frame, frame_at, settle};
use kontra_ui::app::Action;
use morf::prelude::{Input, Key, KeyPress, Mods, Size};
use morf_kit_shell::ShellModal;

#[test]
fn the_app_menu_opens_each_surface() {
    for (n, modal) in [
        ShellModal::Settings,
        ShellModal::About,
        ShellModal::Diagnostics,
    ]
    .into_iter()
    .enumerate()
    {
        let (mut ui, mut app) = (kontra_ui::ui(), about_app());
        settle(&mut ui, &mut app);
        click(&mut ui, &mut app, "app-menu");
        click(&mut ui, &mut app, &format!("app-menu-popup/{n}"));
        assert_eq!(app.shell.active(), modal);
    }
}

#[test]
fn escape_closes_a_list_in_settings_before_settings() {
    let (mut ui, mut app) = (kontra_ui::ui(), about_app());
    app.shell.open(ShellModal::Settings);
    settle(&mut ui, &mut app);
    click(&mut ui, &mut app, "theme-preset");
    assert_eq!(app.view.menu.as_deref(), Some("theme-preset"));

    for open in [true, false] {
        let key = KeyPress {
            key: Key::Escape,
            mods: Mods::default(),
        };
        let input = Input {
            keys: vec![key],
            ..Input::default()
        };
        frame(&mut ui, &mut app, input);
        settle(&mut ui, &mut app);
        assert_eq!(app.view.menu, None);
        assert_eq!(app.shell.is_open(), open);
    }
}

#[test]
fn copying_the_diagnostics_asks_for_the_full_report() {
    let (mut ui, mut app) = (kontra_ui::ui(), about_app());
    app.shell.open(ShellModal::Diagnostics);
    settle(&mut ui, &mut app);
    let actions = click(&mut ui, &mut app, "diagnostics.panel.copy_sysinfo");
    assert!(actions.contains(&Action::CopyDiagnostics), "{actions:?}");
}

#[test]
fn a_library_folder_can_be_revealed() {
    let (mut ui, mut app) = (kontra_ui::ui(), about_app());
    app.shell.open(ShellModal::Settings);
    app.shell.settings.active_tab = 1;
    settle(&mut ui, &mut app);
    click(&mut ui, &mut app, "folder-actions-0");
    let actions = click(&mut ui, &mut app, "folder-actions-0:0");
    let reveal = Action::RevealPath("/music/libraries".into());
    assert!(actions.contains(&reveal), "{actions:?}");
    assert_eq!(app.view.menu, None);
}

#[test]
fn surfaces_stay_inside_a_small_window() {
    let small = Size::new(420.0, 300.0);
    for (modal, id) in [
        (ShellModal::Settings, "settings"),
        (ShellModal::About, "about"),
        (ShellModal::Diagnostics, "diagnostics"),
    ] {
        let (mut ui, mut app) = (kontra_ui::ui(), about_app());
        app.shell.open(modal);
        for _ in 0..4 {
            frame_at(&mut ui, &mut app, small, Input::default(), 1.0 / 60.0);
        }
        let r = ui.rect(id).unwrap_or_else(|| panic!("{id} is not drawn"));
        assert!(
            r.x >= -0.5 && r.y >= -0.5 && r.x + r.w <= small.w + 0.5 && r.y + r.h <= small.h + 0.5,
            "{id} {r:?} leaves {small:?}"
        );
    }
}
