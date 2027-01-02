//! What KONTRA puts into the shared shell; `morf-kit-shell` tests the shell itself.

use crate::common::{about_app, click, frame, frame_at, settle};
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
        click(&mut ui, &mut app, &format!("app-menu:{n}"));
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

#[test]
fn settings_tabs_are_lazy_aligned_and_linked() {
    let (mut ui, mut app) = (kontra_ui::ui(), about_app());
    // Clicking the product wordmark in the header opens About directly.
    settle(&mut ui, &mut app);
    click(&mut ui, &mut app, "about-brand");
    assert_eq!(app.shell.active(), ShellModal::About);
    app.shell.close();

    // Open Settings on General tab (0): Library & MIDI tab bodies must NOT be constructed.
    app.shell.open(ShellModal::Settings);
    settle(&mut ui, &mut app);
    assert!(
        ui.rect("settings-folder-list").is_none(),
        "Library tab must be lazy"
    );
    assert!(
        ui.rect("add-folder").is_none(),
        "Library tab controls must be lazy"
    );
    assert!(
        ui.rect("settings-thru").is_none(),
        "MIDI tab controls must be lazy"
    );

    // General fields share one unified label alignment spine with Interface & Privacy.
    let spine = ui
        .rect("settings.common.diagnostics")
        .expect("diagnostics")
        .x;
    for id in [
        "settings.common.reduced_motion",
        "settings.common.tooltips",
        "scale",
        "face-scale",
        "face-look",
        "theme-ground",
        "theme-accent",
    ] {
        let r = ui.rect(id).unwrap_or_else(|| panic!("missing {id}"));
        assert!(
            (r.x - spine).abs() <= 1.0,
            "{id} starts at {}, expected unified spine {spine}",
            r.x
        );
    }

    // Switching to Library builds Library controls and keeps General & MIDI lazy.
    click(&mut ui, &mut app, "settings.tab.library");
    assert!(ui.rect("settings-folder-list").is_some());
    assert!(ui.rect("add-folder").is_some());
    assert!(ui.rect("settings-thru").is_none());
    assert!(
        ui.rect("theme-preset").is_none(),
        "General tab Appearance controls must be lazy when Library is active"
    );
    assert!(
        ui.rect("scale").is_none(),
        "General tab Interface controls must be lazy when Library is active"
    );

    // Switching to MIDI builds MIDI controls and drops General & Library controls.
    click(&mut ui, &mut app, "settings.tab.midi");
    assert!(ui.rect("settings-thru").is_some());
    assert!(ui.rect("settings-folder-list").is_none());
    assert!(
        ui.rect("theme-preset").is_none(),
        "General tab controls must be lazy when MIDI is active"
    );

    // Footer links (.links()) switch straight to Diagnostics and About.
    click(&mut ui, &mut app, "settings.open_diagnostics");
    assert_eq!(app.shell.active(), ShellModal::Diagnostics);
    app.shell.open(ShellModal::Settings);
    settle(&mut ui, &mut app);
    click(&mut ui, &mut app, "settings.open_about");
    assert_eq!(app.shell.active(), ShellModal::About);
}

#[test]
fn scrolled_library_folder_menu_hoists_above_scroll_viewport_and_dismisses_cleanly() {
    use kontra_ui::app::LibraryFolder;
    use morf::prelude::{Button, Buttons, PointerInput, Vec2};

    let (mut ui, mut app) = (kontra_ui::ui(), about_app());
    app.folders = (0..18)
        .map(|i| LibraryFolder {
            path: format!("/music/libraries/Library-{i:02}"),
            status: "4 presets".into(),
            ..LibraryFolder::default()
        })
        .collect();
    app.shell.open(ShellModal::Settings);
    settle(&mut ui, &mut app);
    click(&mut ui, &mut app, "settings.tab.library");
    settle(&mut ui, &mut app);

    let body = ui
        .rect("settings.body.library")
        .expect("settings.body.library");
    let mid = Vec2::new(body.x + body.w * 0.5, body.y + body.h * 0.5);
    for _ in 0..4 {
        frame(
            &mut ui,
            &mut app,
            Input {
                pointer: PointerInput {
                    pos: Some(mid),
                    ..Default::default()
                },
                wheel: Vec2::new(0.0, 80.0),
                ..Input::default()
            },
        );
    }
    settle(&mut ui, &mut app);
    let scrolled = ui.scroll_y("settings.body.library");
    assert!(
        scrolled > 20.0,
        "expected scrolled library body, got {scrolled}"
    );

    // Find a folder action button visible inside the scrolled viewport and open its menu.
    let (idx, anchor) = (0..app.folders.len())
        .find_map(|i| {
            let r = ui.rect(format!("folder-actions-{i}"))?;
            (r.y >= body.y + 8.0 && r.y + r.h <= body.y + body.h - 8.0).then_some((i, r))
        })
        .expect("visible folder action trigger after scrolling");
    let menu_id = format!("folder-actions-{idx}");
    click(&mut ui, &mut app, &menu_id);
    settle(&mut ui, &mut app);
    assert_eq!(app.view.menu.as_deref(), Some(menu_id.as_str()));

    let popup = ui
        .rect(format!("{menu_id}:menu"))
        .expect("hoisted folder action menu");
    // Popup must stay aligned near the scrolled trigger and unclipped inside the window.
    assert!(
        (popup.y - (anchor.y + anchor.h)).abs() < 120.0
            || (anchor.y - (popup.y + popup.h)).abs() < 120.0,
        "popup {popup:?} drifted far from scrolled anchor {anchor:?}"
    );
    assert!(popup.h > 20.0 && popup.y >= 0.0, "popup clipped: {popup:?}");

    // Clicking outside the menu dismisses ONLY the menu, keeping Settings open.
    let outside = Vec2::new(4.0, 4.0);
    for (down, pressed, released) in [
        (Buttons::PRIMARY, Some(Button::Primary), None),
        (Buttons::default(), None, Some(Button::Primary)),
    ] {
        frame(
            &mut ui,
            &mut app,
            Input {
                pointer: PointerInput {
                    pos: Some(outside),
                    down,
                    pressed,
                    released,
                    ..Default::default()
                },
                ..Input::default()
            },
        );
    }
    settle(&mut ui, &mut app);
    assert_eq!(app.view.menu, None, "outside click must close folder menu");
    assert_eq!(
        app.shell.active(),
        ShellModal::Settings,
        "outside click on hoisted menu must not close Settings"
    );
}

#[test]
fn about_modal_links_belong_to_the_build_edition() {
    let (mut ui, mut app) = (kontra_ui::ui(), about_app());
    let mut actions = Vec::new();
    let page = kontra_ui::app::page(&mut ui, &mut app, 0, ShellModal::About, &mut actions);
    let morf_kit_shell::ShellPage::About(about) = page else {
        panic!("expected ShellPage::About");
    };
    let debug = format!("{about:?}");
    if cfg!(feature = "compat") {
        assert!(debug.contains("https://derpcatmusic.github.io/KONTRA/"));
        assert!(debug.contains("https://github.com/DerpcatMusic/KONTRA/issues"));
        assert!(debug.contains("https://github.com/DerpcatMusic/KONTRA/releases/latest"));
        assert!(!debug.to_ascii_lowercase().contains("matari"), "{debug}");
        assert!(!debug.contains("discord.gg"), "{debug}");
    } else {
        assert!(debug.contains("Matari Audio"));
        assert!(debug.contains("https://github.com/Matari-Audio/kontra-core"));
        assert!(!debug.contains("DerpcatMusic"));
    }
    assert!(
        debug.contains("label: \"GitHub\"") && debug.contains("github.com"),
        "expected explicit GitHub link: {debug}"
    );
}

#[test]
fn part_picker_requires_a_choice() {
    let (mut ui, mut app) = (kontra_ui::ui(), about_app());
    app.parts = vec![kontra_ui::app::Part {
        name: "Strings".into(),
        ..Default::default()
    }];
    settle(&mut ui, &mut app);
    assert!(ui.rect("active-part-picker").is_none());
    app.parts.push(kontra_ui::app::Part {
        name: "Brass".into(),
        slot: 1,
        ..Default::default()
    });
    settle(&mut ui, &mut app);
    assert!(ui.rect("active-part-picker").is_some());
}

#[test]
fn update_settings_only_offer_automatic_install_when_supported() {
    let (mut ui, mut app) = (kontra_ui::ui(), about_app());
    app.shell.open(ShellModal::Settings);
    settle(&mut ui, &mut app);
    assert!(ui.rect("settings.tab.updates").is_none());
    app.updates = Some(kontra_ui::app::UpdateInfo {
        status: "Up to date".into(),
        checking: false,
        available: false,
        automatic: None,
    });
    settle(&mut ui, &mut app);
    click(&mut ui, &mut app, "settings.tab.updates");
    settle(&mut ui, &mut app);
    assert!(click(&mut ui, &mut app, "updates-check").contains(&Action::CheckUpdates));
    assert!(ui.rect("updates-auto").is_none());
    assert!(ui.rect("updates-download").is_none());
    app.updates.as_mut().unwrap().available = true;
    app.updates.as_mut().unwrap().automatic = Some(true);
    settle(&mut ui, &mut app);
    assert!(click(&mut ui, &mut app, "updates-download").contains(&Action::DownloadUpdate));
    assert!(click(&mut ui, &mut app, "updates-auto").contains(&Action::AutomaticUpdates(false)));
}
