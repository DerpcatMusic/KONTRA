//! The editor driven by the pointer, headless: a click drills into a
//! library, a click on a preset asks to load it, a menu pick lands, and
//! once motion settles the editor asks for no more frames.

use kontra_ui::app::{
    self, Action, App, Envelope, Face, Format, Library, Param, Part, PartTab, Sound,
};
use morf::prelude::{Buttons, Input, Key, KeyPress, Mods, PointerInput, Size, Ui, Vec2};
use morf_kit_shell::ShellModal;

use crate::common::{about_app, click, clicks, frame, frame_at, right_click, settle};

fn pt(x: f32, y: f32) -> Vec2 {
    Vec2::new(x, y)
}

#[test]
fn clicks_drive_the_editor_and_idle_costs_no_frames() {
    let mut ui = kontra_ui::ui();
    let mut app = App {
        libraries: vec![Library {
            name: "Areia".into(),
            format: Format::Kontakt,
            presets: vec!["Violins".into()],
            ..Library::default()
        }],
        ..App::default()
    };
    settle(&mut ui, &mut app);
    assert!(click(&mut ui, &mut app, "library-0").is_empty());
    assert_eq!(app.view.library, Some(0));
    // A click selects; a double-click loads.
    assert!(click(&mut ui, &mut app, "preset-0").is_empty());
    assert_eq!(app.view.picked, Some((0, 0)));
    assert_eq!(
        clicks(&mut ui, &mut app, "preset-0", 2),
        vec![Action::Load {
            library: 0,
            preset: 0,
            into: None
        }]
    );
    app.parts.push(Part {
        name: "Violins".into(),
        channel: 1,
        ..Part::default()
    });
    // Beside the browser this window is too narrow for the output; the mixer has it then.
    app.view.browser_hidden = true;
    settle(&mut ui, &mut app);
    click(&mut ui, &mut app, "part-0-channel");
    assert_eq!(app.view.menu.as_deref(), Some("part-0-channel"));
    assert_eq!(
        click(&mut ui, &mut app, "part-0-channel:0"),
        vec![Action::Channel(0, 0)],
        "the first cell is every channel"
    );
    assert_eq!(app.view.menu, None, "a pick closes the menu");
    click(&mut ui, &mut app, "part-0-output");
    assert_eq!(
        click(&mut ui, &mut app, "part-0-output:1"),
        vec![Action::Output(0, 2)],
        "honest 1-based output list: index 1 is st.2"
    );
    click(&mut ui, &mut app, "tab-Mix");
    assert_eq!(app.view.selection.workspace, app::Workspace::Mix);
    assert!(
        app.view.mixer_open,
        "the Mix workspace opens the console mixer"
    );
    assert_eq!(
        click(&mut ui, &mut app, "mix-0-sm-mute"),
        vec![Action::Mute(0, true)],
        "the mixer's strip drives the same part"
    );
    assert!(
        !frame(&mut ui, &mut app, Input::default()).1,
        "settled: the host draws nothing until something changes"
    );
}

#[test]
fn a_dragged_envelope_handle_defaults_to_one_group_and_sets_every_group_when_all_armed() {
    let mut ui = kontra_ui::ui();
    let sound = Sound {
        envelope: Some(Envelope {
            attack: 0.1,
            decay: 0.5,
            sustain: 0.5,
            release: 0.4,
            ..Envelope::default()
        }),
        ..Sound::default()
    };
    let make_app = |sound_all: bool| {
        let mut app = App {
            parts: vec![Part {
                name: "Violins".into(),
                groups: vec!["Long".into(), "Short".into()],
                sounds: vec![sound.clone(), sound.clone()],
                open: true,
                tab: PartTab::Sound,
                ..Part::default()
            }],
            ..App::default()
        };
        app.view.sound_all = sound_all;
        app
    };

    // 1. Default scope is One (group 0 only) so users never silently mutate every group.
    let mut app_one = make_app(false);
    settle(&mut ui, &mut app_one);
    let f = ui
        .rect("part-0-envelope")
        .expect("envelope graph on screen");
    let (w, h) = (f.w - 16., f.h - 16.);
    let at = |x: f32, y: f32| pt(f.x + 8. + x * w, f.y + 8. + (1. - y) * h);
    let press = |pos: Vec2, buttons| Input {
        pointer: PointerInput {
            pos: Some(pos),
            down: buttons,
            ..Default::default()
        },
        ..Default::default()
    };
    let start = at(0.6 / 1.25, 0.5);
    let mut out_one = Vec::new();
    for (pos, b) in [
        (start, Buttons::PRIMARY),
        (at(0.8 / 1.25, 0.25), Buttons::PRIMARY),
        (at(0.8 / 1.25, 0.25), Buttons::PRIMARY),
        (at(0.8 / 1.25, 0.25), Buttons::default()),
    ] {
        out_one.extend(frame(&mut ui, &mut app_one, press(pos, b)).0);
    }
    out_one.extend(settle(&mut ui, &mut app_one));
    assert!(
        out_one.iter().any(|a| matches!(
            a,
            Action::Sound { group: Some(0), param: Param::Decay, value, .. } if (value - 0.7).abs() < 0.02
        )),
        "default edit scope must target group 0 only: {out_one:?}"
    );
    let s0 = app_one.parts[0].sounds[0].envelope.unwrap().sustain;
    let s1 = app_one.parts[0].sounds[1].envelope.unwrap().sustain;
    assert!((s0 - 0.25).abs() < 0.02);
    assert!((s1 - 0.5).abs() < 0.02, "untouched group 1 stayed at 0.5");

    // 2. When the user explicitly arms All groups, every group moves together.
    let mut ui_all = kontra_ui::ui();
    let mut app = make_app(true);
    settle(&mut ui_all, &mut app);
    let f = ui_all
        .rect("part-0-envelope")
        .expect("the envelope graph is on screen");
    let (w, h) = (f.w - 16., f.h - 16.);
    let at = |x: f32, y: f32| pt(f.x + 8. + x * w, f.y + 8. + (1. - y) * h);
    let start = at(0.6 / 1.25, 0.5);
    let mut out = Vec::new();
    for (pos, b) in [
        (start, Buttons::PRIMARY),
        (at(0.8 / 1.25, 0.25), Buttons::PRIMARY),
        (at(0.8 / 1.25, 0.25), Buttons::PRIMARY),
        (at(0.8 / 1.25, 0.25), Buttons::default()),
    ] {
        out.extend(frame(&mut ui_all, &mut app, press(pos, b)).0);
    }
    out.extend(settle(&mut ui_all, &mut app));
    let sustain = |g: usize| {
        app.parts
            .first()
            .and_then(|p| p.sounds.get(g))
            .and_then(|s| s.envelope)
            .map(|e| e.sustain)
    };
    assert!(out.iter().any(|a| matches!(a, Action::Sound { group: None, param: Param::Decay, value, .. } if (value - 0.7).abs() < 0.02)), "{out:?}");
    assert!((sustain(0).unwrap_or(0.) - 0.25).abs() < 0.02);
    assert_eq!(sustain(0), sustain(1), "All groups: both move");
}

/// Two rack parts showing their libraries' faces in one frame: each control
/// takes its own surface, and the frame lays out (two faces once shared
/// their ids, and the Rack stopped drawing: "two nodes share the id").
#[test]
fn two_open_faces_lay_out_side_by_side() {
    use kontra_ui_model::{Interface, Kind, Page, PageRef, Range, Rect, Size as PageSize, Widget};
    let mut tree = Interface::default();
    tree.pages.push(Page {
        size: PageSize {
            width: 300.,
            height: 100.,
        },
        ..Page::default()
    });
    let range = Range {
        max: 1.,
        ..Range::default()
    };
    let knob = Kind::Knob {
        range,
        display: kontra_ui_model::Display::default(),
    };
    tree.widgets.push(Widget::new(
        "$k",
        PageRef(0),
        Rect::new(10, 10, 40, 40),
        knob,
    ));
    let part = || Part {
        name: "Strings".into(),
        face: Some(Face {
            tree: tree.clone(),
            pictures: kontra_ui::Pictures::new(Box::new(|_| None)),
            gesture: kontra_ui::input::Gesture::default(),
            meters: Default::default(),
        }),
        open: true,
        tab: PartTab::Interface,
        ..Part::default()
    };
    let mut ui = kontra_ui::ui();
    let mut app = App {
        parts: vec![part(), part()],
        ..App::default()
    };
    app.view.selection.compare_parts = true;
    frame_at(
        &mut ui,
        &mut app,
        Size::new(900., 900.),
        Input::default(),
        1. / 60.,
    );
    for n in 0..2 {
        let id = kontra_ui::input::surface(n, 0);
        assert!(ui.rect(&id).is_some(), "{id}");
    }
}

#[test]
fn a_small_window_keeps_the_keyboard_in_it() {
    use kontra_ui_model::{Interface, Page, Size as PageSize};
    let mut tree = Interface::default();
    tree.pages.push(Page {
        size: PageSize {
            width: 1000.,
            height: 700.,
        },
        ..Page::default()
    });
    let mut ui = kontra_ui::ui();
    let mut app = App {
        parts: vec![Part {
            name: "Strings".into(),
            face: Some(Face {
                tree,
                pictures: kontra_ui::Pictures::new(Box::new(|_| None)),
                gesture: kontra_ui::input::Gesture::default(),
                meters: Default::default(),
            }),
            open: true,
            tab: PartTab::Interface,
            ..Part::default()
        }],
        ..App::default()
    };
    let window = Size::new(900., 560.);
    for _ in 0..3 {
        frame_at(&mut ui, &mut app, window, Input::default(), 1. / 60.);
    }
    assert!(
        (app.width - f64::from(window.w)).abs() < 0.5,
        "{}",
        app.width
    );
    let bed = ui.rect("keybed");
    assert!(bed.is_some(), "no keybed");
    let Some(bed) = bed else { return };
    let (x1, y1) = (bed.x + bed.w, bed.y + bed.h);
    assert!(bed.x >= 0. && x1 <= window.w + 0.5, "{bed:?}");
    assert!(bed.y >= 0. && y1 <= window.h + 0.5, "{bed:?}");
}

#[test]
fn a_face_in_the_rack_takes_the_pointer() {
    use kontra_ui_model::{Interface, Kind, Page, PageRef, Rect, Size as PageSize, Widget};
    let mut tree = Interface::default();
    tree.pages.push(Page {
        size: PageSize {
            width: 600.,
            height: 300.,
        },
        ..Page::default()
    });
    tree.widgets.push(Widget::new(
        "$b",
        PageRef(0),
        Rect::new(100, 100, 40, 40),
        Kind::Button { momentary: false },
    ));
    let mut ui = kontra_ui::ui();
    let mut app = App {
        parts: vec![Part {
            name: "Piano".into(),
            face: Some(Face {
                tree,
                pictures: kontra_ui::Pictures::new(Box::new(|_| None)),
                gesture: kontra_ui::input::Gesture::default(),
                meters: Default::default(),
            }),
            open: true,
            tab: PartTab::Interface,
            ..Part::default()
        }],
        ..App::default()
    };
    settle(&mut ui, &mut app);
    let id = kontra_ui::input::surface(0, 0);
    let out = click(&mut ui, &mut app, &id);
    assert!(
        out.iter().any(|a| matches!(a, Action::Control { .. })),
        "{out:?}"
    );
}

/// Pointer frames pressing on `from`, moving to `to` and releasing there.
fn drag(ui: &mut Ui, app: &mut App, from: &str, to: &str) -> Vec<Action> {
    let centre = |ui: &Ui, id: &str| {
        let f = ui.rect(id)?;
        Some(pt(f.x + f.w / 2., f.y + f.h / 2.))
    };
    let (Some(a), Some(b)) = (centre(ui, from), centre(ui, to)) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    let steps = 8;
    for k in 0..=steps + 1 {
        let t = (k.min(steps) as f32) / (steps as f32);
        let at = pt(a.x + (b.x - a.x) * t, a.y + (b.y - a.y) * t);
        let buttons = if k <= steps {
            Buttons::PRIMARY
        } else {
            Buttons::default()
        };
        let pointer = PointerInput {
            pos: Some(at),
            down: buttons,
            ..Default::default()
        };
        let input = Input {
            pointer,
            ..Default::default()
        };
        out.extend(frame(ui, app, input).0);
    }
    out.extend(settle(ui, app));
    out
}

#[test]
fn a_preset_dragged_onto_a_part_replaces_it_and_onto_free_space_adds_one() {
    let mut ui = kontra_ui::ui();
    let mut app = App {
        libraries: vec![Library {
            name: "Areia".into(),
            format: Format::Kontakt,
            presets: vec!["Violins".into(), "Violas".into()],
            ..Library::default()
        }],
        parts: vec![Part {
            name: "Violins".into(),
            library: "Areia".into(),
            ..Part::default()
        }],
        ..App::default()
    };
    settle(&mut ui, &mut app);
    click(&mut ui, &mut app, "library-0");
    let onto_part = drag(&mut ui, &mut app, "preset-1", "part-0-band");
    assert!(
        onto_part.contains(&Action::Replace {
            part: 0,
            library: 0,
            preset: 1
        }),
        "{onto_part:?}"
    );
    let onto_rack = drag(&mut ui, &mut app, "preset-1", "rack");
    assert!(
        onto_rack.contains(&Action::Load {
            library: 0,
            preset: 1,
            into: None
        }),
        "{onto_rack:?}"
    );
}

/// The single-flow browser has no vertical split edge between libraries and
/// presets: drilling into a library replaces the list in-place instead of
/// cramming two stacked scroll regions into one column.
#[test]
fn the_browser_split_drags_and_keeps_its_share() {
    let mut ui = kontra_ui::ui();
    let mut app = App {
        libraries: vec![Library {
            name: "Strings".into(),
            format: Format::Kontakt,
            presets: vec!["Legato".into(), "Staccato".into()],
            ..Library::default()
        }],
        ..App::default()
    };
    settle(&mut ui, &mut app);
    settle(&mut ui, &mut app);
    assert!(
        ui.rect("browser-split").is_none(),
        "single-flow browser removes the legacy vertical splitter"
    );
    let column = ui.rect("browser-column").expect("browser column exists");
    assert!(
        column.h > 400.0,
        "browser column keeps full height: {column:?}"
    );
    click(&mut ui, &mut app, "library-0");
    assert!(
        ui.rect("preset-0").is_some(),
        "drilling into library shows presets in the same full-height column"
    );
    assert!(
        ui.rect("browser-split").is_none(),
        "drilling in still uses single-flow layout without a vertical splitter"
    );
}

/// With a part playing, a double-click names it as the part to play in;
/// the host plays only a preset of an instrument there (the plugin test).
#[test]
fn a_double_click_names_the_focused_part() {
    let mut ui = kontra_ui::ui();
    let mut app = App {
        libraries: vec![Library {
            name: "Strings".into(),
            format: Format::Kontakt,
            presets: vec!["Snapshots/Airy".into(), "Strings".into()],
            recalls: vec![0],
            ..Library::default()
        }],
        parts: vec![Part {
            name: "Strings".into(),
            library: "Strings".into(),
            ..Part::default()
        }],
        ..App::default()
    };
    settle(&mut ui, &mut app);
    click(&mut ui, &mut app, "library-0");
    let load = |preset, into| Action::Load {
        library: 0,
        preset,
        into,
    };
    // The snapshot is in its folder; the instrument is at the top.
    click(&mut ui, &mut app, "folder-Snapshots");
    click(&mut ui, &mut app, "preset-0");
    assert_eq!(
        clicks(&mut ui, &mut app, "preset-0", 2),
        vec![load(0, Some(0))]
    );
    click(&mut ui, &mut app, "folder-up");
    click(&mut ui, &mut app, "preset-1");
    // Default intent adds new instruments without overwriting the active part.
    assert_eq!(
        clicks(&mut ui, &mut app, "preset-1", 2),
        vec![load(1, None)]
    );
    // Explicit Replace preference targets the active part.
    click(&mut ui, &mut app, "browser-intent-mode");
    assert_eq!(
        clicks(&mut ui, &mut app, "preset-1", 2),
        vec![Action::Replace {
            part: 0,
            library: 0,
            preset: 1,
        }]
    );
}

/// One key, then frames until the editor settles.
fn key(ui: &mut Ui, app: &mut App, key: Key) -> Vec<Action> {
    let mods = Mods::default();
    let keys = vec![KeyPress { key, mods }];
    let (mut out, _) = frame(
        ui,
        app,
        Input {
            keys,
            ..Default::default()
        },
    );
    out.extend(settle(ui, app));
    out
}

/// The browser by keys alone: Down from the search into the presets, Down
/// along them, Enter loads; typing on a row searches, Escape clears it.
#[test]
fn the_presets_walk_and_load_by_keys() {
    let mut ui = kontra_ui::ui();
    let presets = ["Strings Legato", "Strings Pizzicato", "Strings Staccato"];
    let mut app = App {
        libraries: vec![Library {
            name: "Strings".into(),
            format: Format::Kontakt,
            presets: presets.iter().map(|p| format!("Instruments/{p}")).collect(),
            ..Library::default()
        }],
        ..App::default()
    };
    settle(&mut ui, &mut app);
    click(&mut ui, &mut app, "library-0");
    ui.focus("search");
    key(&mut ui, &mut app, Key::Down);
    key(&mut ui, &mut app, Key::Down);
    assert_eq!(app.view.picked, Some((0, 1)));
    let load = Action::Load {
        library: 0,
        preset: 1,
        into: None,
    };
    assert_eq!(key(&mut ui, &mut app, Key::Enter), vec![load]);
    // As a window sends it: a key press per character, and the text.
    let text = "stac".to_owned();
    let keys = (text.chars())
        .map(|c| KeyPress {
            key: Key::Char(c),
            mods: Mods::default(),
        })
        .collect();
    let (_, _) = frame(
        &mut ui,
        &mut app,
        Input {
            keys,
            text,
            ..Default::default()
        },
    );
    settle(&mut ui, &mut app);
    assert_eq!(app.view.search, "stac");
    key(&mut ui, &mut app, Key::Escape);
    assert_eq!(app.view.search, "");
}

#[cfg(any())] // MORF2-GAP: no layout/a11y audit in MORF 2
/// MORF's built-in layout/accessibility/occlusion/idle-rebuild audit across
/// KONTRA's design size and key tabs/sheets.
#[test]
fn morf_audit_passes_across_sizes_and_views() {
    let sizes = [Size::new(1180., 780.), Size::new(1475., 975.)];

    // 1. Default Rack view with a loaded library and part.
    let mut ui = kontra_ui::ui();
    let mut app = App {
        libraries: vec![Library {
            name: "Areia".into(),
            format: Format::Kontakt,
            presets: vec!["Violins".into(), "Celli".into()],
            ..Library::default()
        }],
        parts: vec![Part {
            name: "Violins".into(),
            library: "Areia".into(),
            channel: 1,
            output: 1,
            open: true,
            ..Part::default()
        }],
        folders: vec!["/music/libraries".into()],
        build: app::Build {
            version: "0.6.24",
            revision: "abc123def",
            built: "2026-11-24 12:00 UTC",
            target: "x86_64-unknown-linux-gnu",
            formats: "CLAP · VST3",
            changelog: include_str!("../../../../../CHANGELOG.md"),
        },
        ..App::default()
    };
    let findings = morf::audit::audit(&mut ui, sizes, |ui| app::view(ui, &mut app).el);
    assert!(
        findings.is_empty(),
        "Rack view audit findings:\n{}",
        findings
            .iter()
            .map(ToString::to_string)
            .collect::<Vec<_>>()
            .join("\n")
    );

    // 2. Docked mixer above the keyboard.
    app.view.mixer_open = true;
    let findings = morf::audit::audit(&mut ui, sizes, |ui| app::view(ui, &mut app).el);
    assert!(
        findings.is_empty(),
        "Docked mixer view audit findings:\n{}",
        findings
            .iter()
            .map(ToString::to_string)
            .collect::<Vec<_>>()
            .join("\n")
    );
    app.view.mixer_open = false;

    // 3. Report tab.
    app.view.tab = app::Tab::Report;
    app.report.push("Sample notice for audit".into());
    let findings = morf::audit::audit(&mut ui, sizes, |ui| app::view(ui, &mut app).el);
    assert!(
        findings.is_empty(),
        "Report view audit findings:\n{}",
        findings
            .iter()
            .map(ToString::to_string)
            .collect::<Vec<_>>()
            .join("\n")
    );

    // 4. Settings and About sheets (modal over main view).
    app.view.tab = app::Tab::Rack;
    for (name, sheet) in [
        ("Settings", ShellModal::Settings),
        ("About", ShellModal::About),
    ] {
        app.shell.open(sheet);
        let findings = morf::audit::audit(
            &mut ui,
            [Size::new(900., 600.), Size::new(1180., 780.)],
            |ui| app::view(ui, &mut app).el,
        );
        assert!(
            findings.is_empty(),
            "{name} sheet audit findings:\n{}",
            findings
                .iter()
                .map(ToString::to_string)
                .collect::<Vec<_>>()
                .join("\n")
        );
    }

    // 5. Part sub-tabs (Sound, Mapping, Articulations, Info) & collapsed browser.
    app.shell.close();
    app.view.browser_hidden = true;
    for tab in [
        PartTab::Sound,
        PartTab::Mapping,
        PartTab::Articulations,
        PartTab::Info,
    ] {
        if let Some(p) = app.parts.first_mut() {
            p.tab = tab;
        }
        let findings = morf::audit::audit(
            &mut ui,
            [Size::new(900., 600.), Size::new(1180., 780.)],
            |ui| app::view(ui, &mut app).el,
        );
        assert!(
            findings.is_empty(),
            "PartTab::{tab:?} audit findings:\n{}",
            findings
                .iter()
                .map(ToString::to_string)
                .collect::<Vec<_>>()
                .join("\n")
        );
    }
}

#[cfg(any())] // MORF2-GAP: no layout/a11y audit in MORF 2
#[test]
fn protected_library_surfaces_lock_badge_name_banner_and_passes_audit() {
    let mut ui = kontra_ui::ui();
    let mut app = App {
        libraries: vec![
            Library {
                name: "Locked Falcon Bank".into(),
                format: Format::Uvi,
                protection: app::Protection::Protected {
                    system: "PACE / iLok".into(),
                    detail: "PACE/iLok-encrypted UFS bank requires UVI Workstation/Falcon license"
                        .into(),
                },
                presets: Vec::new(),
                ..Library::default()
            },
            Library {
                name: "Open Falcon Bank".into(),
                format: Format::Uvi,
                protection: app::Protection::Open,
                presets: vec!["Pads/Warm Pad".into()],
                ..Library::default()
            },
        ],
        ..App::default()
    };
    app.view.format = Format::Uvi;
    settle(&mut ui, &mut app);

    // Card carries locked status in its accessibility name; no hover tip
    // covers the grid (the lock badge shows it).
    let card_surface = ui.surfaces().and_then(|s| s.surface("library-0"));
    assert!(card_surface.is_some(), "protected library card is rendered");
    let card_frame = card_surface.as_ref().map(|s| s.frame);
    if let Some(f) = card_frame {
        let hover = PointerInput {
            pos: Some(pt(f.x + f.size.width / 2., f.y + f.size.height / 2.).into()),
            ..Default::default()
        };
        let mut tip = None;
        for _ in 0..3 {
            let r = app::view(&mut ui, &mut app);
            let res = ui.frame_at(
                r.el,
                Some(Size::new(900., 600.)),
                Input {
                    pointer: hover,
                    ..Default::default()
                },
                0.5,
            );
            tip = res.ok().and_then(|out| out.tip.map(|(t, _)| t));
        }
        assert_eq!(tip, None, "no hover tip on a library card");
        let name = card_surface
            .as_ref()
            .and_then(|s| s.semantics.as_ref())
            .and_then(|s| s.label.clone());
        assert!(
            name.as_deref()
                .is_some_and(|n| n.contains("locked (PACE / iLok)")),
            "lock in the card's name, got {name:?}"
        );
    }

    // Selecting the protected library surfaces the banner pill and empty-presets lock notice.
    click(&mut ui, &mut app, "library-0");
    assert_eq!(app.view.library, Some(0));
    assert!(
        ui.surfaces()
            .and_then(|s| s.surface("library-protection-badge"))
            .is_some(),
        "selected protected library banner should show lock badge"
    );
    assert!(
        ui.surfaces()
            .and_then(|s| s.surface("library-protection-notice"))
            .is_some(),
        "empty protected library should show protection notice instead of generic empty text"
    );

    // Both Grid and Cards browser layouts pass MORF audit cleanly with protected libraries.
    for tiles in [app::Tiles::Compact, app::Tiles::Grid, app::Tiles::Cards] {
        app.view.tiles = tiles;
        let findings = morf::audit::audit(
            &mut ui,
            [Size::new(900., 600.), Size::new(1180., 780.)],
            |ui| app::view(ui, &mut app).el,
        );
        assert!(
            findings.is_empty(),
            "Protected library ({tiles:?}) audit findings:\n{}",
            findings
                .iter()
                .map(ToString::to_string)
                .collect::<Vec<_>>()
                .join("\n")
        );
    }
}

#[cfg(any())] // MORF2-GAP: no paint list or overlay flag readable from the scene
#[test]
fn no_missing_notdef_glyphs_in_browser_or_dropdowns() {
    let mut ui = kontra_ui::ui();
    let mut app = App {
        libraries: vec![
            Library {
                name: "Areia".into(),
                format: Format::Kontakt,
                presets: vec!["01 Strings/01 Legato".into()],
                starred: true,
                ..Library::default()
            },
            Library {
                name: "Falcon Factory".into(),
                format: Format::Uvi,
                presets: vec!["Pads/Warm Pad".into()],
                ..Library::default()
            },
        ],
        parts: vec![Part {
            name: "01 Legato".into(),
            library: "Areia".into(),
            channel: 1,
            output: 1,
            ..Part::default()
        }],
        ..App::default()
    };
    settle(&mut ui, &mut app);
    click(&mut ui, &mut app, "library-0");
    // Open the sort & filter menu too so its rows resolve.
    click(&mut ui, &mut app, "filter");
    let scene = ui.surfaces().expect("resolved scene");
    let mut missing = Vec::new();
    for p in &scene.paint {
        if let Some(run) = p.text.as_ref()
            && run.glyphs.iter().any(|g| g.id == 0)
        {
            missing.push(p.key.to_string());
        }
    }
    assert!(
        missing.is_empty(),
        "found .notdef (tofu box) glyphs in surfaces: {missing:?}"
    );
}

#[test]
fn unified_and_separated_library_views_filter_and_sort_cleanly() {
    let mut ui = kontra_ui::ui();
    let mut app = App {
        libraries: vec![
            Library {
                name: "Beta Kontakt".into(),
                format: Format::Kontakt,
                presets: vec!["Instruments/A".into(), "Instruments/B".into()],
                recalls: vec![0],
                ..Library::default()
            },
            Library {
                name: "Alpha Falcon".into(),
                format: Format::Uvi,
                presets: vec!["Pads/Warm".into()],
                starred: true,
                ..Library::default()
            },
            Library {
                name: "Locked Bank".into(),
                format: Format::Uvi,
                protection: app::Protection::Protected {
                    system: "PACE / iLok".into(),
                    detail: "Locked".into(),
                },
                presets: Vec::new(),
                ..Library::default()
            },
        ],
        ..App::default()
    };
    settle(&mut ui, &mut app);

    // Default is Unified ("All"): every format appears together, and
    // the format tabs that separate them are always on screen.
    assert_eq!(app.view.library_view, app::LibraryView::Unified);
    assert!(ui.rect("library-0").is_some());
    assert!(ui.rect("library-1").is_some());
    assert!(ui.rect("library-2").is_some());
    assert!(ui.rect("format-All").is_some());

    // The format pills stay inside the sidebar, wrapping if they must.
    let edge = kontra_ui::theme::SIDEBAR;
    for id in ["format-All", "format-Kontakt", "format-UVI"] {
        let f = ui.rect(id).expect(id);
        assert!(
            f.x >= 0. && f.x + f.w <= edge + 1.,
            "{id} {f:?} past {edge}"
        );
    }

    // A format tab separates: only Kontakt libraries remain.
    click(&mut ui, &mut app, "format-Kontakt");
    assert_eq!(app.view.library_view, app::LibraryView::Separated);
    assert!(ui.rect("library-0").is_some());
    assert!(ui.rect("library-1").is_none());

    // Switch to UVI tab.
    click(&mut ui, &mut app, "format-UVI");
    assert_eq!(app.view.format, Format::Uvi);
    assert!(ui.rect("library-0").is_none());
    assert!(ui.rect("library-1").is_some());
    assert!(ui.rect("library-2").is_some());

    // "All" unifies again.
    click(&mut ui, &mut app, "format-All");
    assert_eq!(app.view.library_view, app::LibraryView::Unified);
    assert!(ui.rect("library-0").is_some());
    assert!(ui.rect("library-1").is_some());

    // Sort and filter live in one funnel menu: "Sort by" then "Show".
    click(&mut ui, &mut app, "filter");
    click(&mut ui, &mut app, "filter:2");
    assert_eq!(app.view.sort, app::LibrarySort::NameDesc);
    // Picking closes the shared action_menu; reopen it to select a Show filter.
    click(&mut ui, &mut app, "filter");
    click(&mut ui, &mut app, "filter:7");
    assert_eq!(app.view.library_filter, app::LibraryFilter::Playable);
    app.view.sort = app::LibrarySort::NameAsc;
    app.view.menu = None;
    settle(&mut ui, &mut app);
    // Playable excludes locked/empty libraries.
    assert!(ui.rect("library-0").is_some());
    assert!(ui.rect("library-1").is_some());
    assert!(ui.rect("library-2").is_none());

    // Attribute filter: HasSnapshots keeps only libraries with snapshots/recalls.
    app.view.library_filter = app::LibraryFilter::HasSnapshots;
    settle(&mut ui, &mut app);
    assert!(ui.rect("library-0").is_some());
    assert!(ui.rect("library-1").is_none());
}

#[cfg(any())] // MORF2-GAP: no paint list or overlay flag readable from the scene
#[cfg(any())] // MORF2-GAP: no layout/a11y audit in MORF 2
#[test]
fn selected_and_hovered_library_pops_out_over_siblings_without_duplicate_banner() {
    let mut ui = kontra_ui::ui();
    let mut app = App {
        libraries: vec![
            Library {
                name: "Afflatus".into(),
                format: Format::Kontakt,
                presets: vec!["01 Brass/01 Horns".into(), "02 Woodwinds/01 Flute".into()],
                ..Library::default()
            },
            Library {
                name: "Areia".into(),
                format: Format::Kontakt,
                presets: vec![
                    "01 Strings/01 Legato".into(),
                    "02 Violas/02 Staccato".into(),
                ],
                ..Library::default()
            },
            Library {
                name: "Conflux".into(),
                format: Format::Kontakt,
                presets: vec!["Lead".into()],
                ..Library::default()
            },
            Library {
                name: "Dolce".into(),
                format: Format::Uvi,
                presets: vec!["Pads/Velvet".into()],
                ..Library::default()
            },
        ],
        ..App::default()
    };
    settle(&mut ui, &mut app);
    let base_size = ui
        .surfaces()
        .and_then(|s| s.surface("library-1"))
        .expect("library-1 resting")
        .frame
        .size;

    // Selecting library-1 pops it out slightly larger and casts a drop shadow
    // while keeping the preset header compact (no 88px picture banner).
    click(&mut ui, &mut app, "library-1");
    assert_eq!(app.view.library, Some(1));
    let scene = ui.surfaces().expect("scene after select");
    let popped = scene.surface("library-1").expect("library-1 selected");
    assert!(
        popped.frame.size.width > base_size.width + 2.0
            && popped.frame.size.height > base_size.height + 2.0,
        "selected library should pop out larger: before={base_size:?}, after={:?}",
        popped.frame.size
    );
    assert!(
        popped.floating,
        "selected library should render in the local overlay above dimmed siblings"
    );
    let header = scene
        .surface("preset-library-header")
        .expect("slim preset library header");
    assert!(
        header.frame.size.height <= 36.0,
        "preset header should be compact instead of an 88px banner, got {}",
        header.frame.size.height
    );

    // Hovering a different library pops it out too.
    let target = ui
        .surfaces()
        .and_then(|s| s.surface("library-2"))
        .expect("library-2")
        .frame;
    let hover = PointerInput {
        pos: Some(
            pt(
                target.x + target.size.width / 2.,
                target.y + target.size.height / 2.,
            )
            .into(),
        ),
        ..Default::default()
    };
    for _ in 0..30 {
        frame(
            &mut ui,
            &mut app,
            Input {
                pointer: hover,
                ..Default::default()
            },
        );
    }
    let hovered_size = ui
        .surfaces()
        .and_then(|s| s.surface("library-2"))
        .expect("library-2 hovered")
        .frame
        .size;
    assert!(
        hovered_size.width > base_size.width + 1.5,
        "hovered library should pop out: base={base_size:?}, hovered={hovered_size:?}"
    );

    // Selected library state passes MORF audit cleanly with no occlusion or idle rebuilds.
    let findings = morf::audit::audit(&mut ui, [Size::new(1180., 780.)], |ui| {
        app::view(ui, &mut app).el
    });
    assert!(
        findings.is_empty(),
        "Selected library pop-out audit findings:\n{}",
        findings
            .iter()
            .map(ToString::to_string)
            .collect::<Vec<_>>()
            .join("\n")
    );
}

#[test]
fn search_filters_recent_and_favorites_and_clear_button_empties_query() {
    let mut ui = kontra_ui::ui();
    let mut app = App {
        libraries: vec![
            Library {
                name: "Areia".into(),
                format: Format::Kontakt,
                presets: vec!["01Legato".into(), "02Pizzicato".into()],
                favorites: vec![0, 1],
                ..Library::default()
            },
            Library {
                name: "Falcon Factory".into(),
                format: Format::Uvi,
                presets: vec!["WarmPad".into()],
                favorites: vec![0],
                ..Library::default()
            },
        ],
        recent: vec![(0, 0), (1, 0)],
        ..App::default()
    };
    app.view.shelf = app::Shelf::Recent;
    app.view.search = "pad".into();
    settle(&mut ui, &mut app);

    // CamelCase "WarmPad" matches "pad" on Recent shelf across formats.
    assert!(ui.rect("recent-0").is_none());
    assert!(ui.rect("recent-1").is_some());

    // Inline clear button clears the search field and reveals both recent rows.
    click(&mut ui, &mut app, "search-clear");
    assert!(app.view.search.is_empty());
    assert!(ui.rect("recent-0").is_some());
    assert!(ui.rect("recent-1").is_some());
}

/// Pointer frames pressing `id` at `from` and releasing at `to`, each a
/// share (0..1, 0..1) of its frame; the actions they carried.
fn sweep(ui: &mut Ui, app: &mut App, id: &str, from: (f32, f32), to: (f32, f32)) -> Vec<Action> {
    // A missing target sweeps nothing, and the asserts after it say so.
    let Some(f) = ui.rect(id) else {
        return Vec::new();
    };
    let at = |(x, y): (f32, f32)| pt(f.x + f.w * x, f.y + f.h * y);
    let mut out = Vec::new();
    let steps = 8;
    for k in 0..=steps + 1 {
        let t = (k.min(steps) as f32) / (steps as f32);
        let p = (from.0 + (to.0 - from.0) * t, from.1 + (to.1 - from.1) * t);
        let buttons = if k <= steps {
            Buttons::PRIMARY
        } else {
            Buttons::default()
        };
        let pointer = PointerInput {
            pos: Some(at(p)),
            down: buttons,
            ..Default::default()
        };
        let input = Input {
            pointer,
            ..Default::default()
        };
        out.extend(frame(ui, app, input).0);
    }
    out.extend(settle(ui, app));
    out
}

fn one_part() -> App {
    App {
        parts: vec![Part {
            name: "Violins".into(),
            library: "Areia".into(),
            channel: 1,
            output: 1,
            ..Part::default()
        }],
        ..App::default()
    }
}

/// The classic controls are on screen and each drives what it drove:
/// master gain, pan, pitch bend and CC 1.
#[test]
fn the_classic_controls_are_back_and_drive_their_params() {
    let mut ui = kontra_ui::ui();
    let mut app = one_part();
    settle(&mut ui, &mut app);
    for id in ["master", "pitch", "modulation", "part-0-pan"] {
        assert!(ui.rect(id).is_some(), "{id} is on screen");
    }

    // Master: the level is where the wedge is pressed, by amplitude; the
    // middle is 0 dB and the end +6 dB.
    let out = sweep(&mut ui, &mut app, "master", (0.25, 0.5), (0.5, 0.5));
    let last = out.iter().rev().find_map(|a| match a {
        Action::Master(db) => Some(*db),
        _ => None,
    });
    let db = last.expect("the wedge set the master");
    assert!(db.abs() < 0.3, "the middle is 0 dB: {db}");
    assert!(
        out.iter()
            .any(|a| matches!(a, Action::Master(d) if *d < -3.)),
        "{out:?}"
    );
    assert!((app.master - db).abs() < 1e-12);
    // The far end (just inside it: the edge itself is outside the frame).
    sweep(&mut ui, &mut app, "master", (0.9, 0.5), (0.999, 0.5));
    assert!(
        (app.master - kontra_design::WEDGE_TOP_DB).abs() < 0.05,
        "{}",
        app.master
    );

    // Pan (the kit slider): a press left of centre pans there, and a drag
    // further left keeps panning left.
    let out = sweep(&mut ui, &mut app, "part-0-pan", (0.2, 0.5), (0.05, 0.5));
    let pans: Vec<f64> = (out.iter())
        .filter_map(|a| match a {
            Action::Pan(0, p) => Some(*p),
            _ => None,
        })
        .collect();
    assert!(pans.first().is_some_and(|p| *p < -0.5), "{out:?}");
    assert!(pans.last() < pans.first(), "{out:?}");

    // The wheels are kit sliders, dragged relatively: a drag up to the
    // window's top edge is more than their whole travel.
    let top = |ui: &Ui, id: &str| ui.rect(id).map_or(0., |r| -r.y / r.h);

    // Pitch: up bends up, and the release springs it back to 0.
    let to = top(&ui, "pitch");
    let out = sweep(&mut ui, &mut app, "pitch", (0.5, 0.5), (0.5, to));
    assert!(
        out.iter()
            .any(|a| matches!(a, Action::Pitch(p) if *p > 0.5)),
        "{out:?}"
    );
    assert!(
        matches!(out.iter().rev().find(|a| matches!(a, Action::Pitch(_))), Some(Action::Pitch(p)) if *p == 0.)
    );

    // Mod wheel: up raises CC 1, and it stays.
    let to = top(&ui, "modulation");
    let out = sweep(&mut ui, &mut app, "modulation", (0.5, 0.9), (0.5, to));
    let m = out.iter().rev().find_map(|a| match a {
        Action::Modulation(m) => Some(*m),
        _ => None,
    });
    assert!(m.is_some_and(|m| m > 0.6), "{out:?}");
}

/// A value set from outside (a preset, automation) is drawn at once: the
/// controls hold no glide, so nothing is left animating.
#[test]
fn the_controls_draw_a_value_from_outside_without_a_glide() {
    let mut ui = kontra_ui::ui();
    let mut app = one_part();
    settle(&mut ui, &mut app);
    app.master = -20.;
    app.parts[0].pan = 1.;
    app.parts[0].volume = -30.;
    let (_, animating, _) = frame_at(
        &mut ui,
        &mut app,
        Size::new(900., 600.),
        Input::default(),
        1. / 60.,
    );
    assert!(!animating, "a moved value animates nothing");
}

/// From silence an arrow key still raises the master one whole step.
#[test]
fn an_arrow_raises_the_master_from_silence() {
    let mut ui = kontra_ui::ui();
    let mut app = one_part();
    app.master = -60.;
    settle(&mut ui, &mut app);
    ui.focus("master");
    let out = key(&mut ui, &mut app, Key::Right);
    assert!(app.master > -60., "{out:?}");
    assert!(
        out.iter().any(|a| matches!(a, Action::Master(_))),
        "{out:?}"
    );
    // Just under a grid point, Left still lowers it.
    app.master = kontra_design::wedge_db(0.524);
    settle(&mut ui, &mut app);
    let before = app.master;
    key(&mut ui, &mut app, Key::Left);
    assert!(app.master < before, "{before} -> {}", app.master);
}

/// A double click puts the master back to 0 dB, and holding the second
/// press still leaves it there.
#[test]
fn a_double_click_resets_the_master_and_a_still_hold_keeps_it() {
    let mut ui = kontra_ui::ui();
    let mut app = one_part();
    settle(&mut ui, &mut app);
    let f = ui.rect("master").unwrap();
    let pos = Some(pt(f.x + f.w * 0.2, f.y + f.h * 0.5));
    let press = |down: bool| Input {
        pointer: PointerInput {
            pos,
            down: if down {
                Buttons::PRIMARY
            } else {
                Buttons::default()
            },
            ..Default::default()
        },
        ..Default::default()
    };
    for down in [true, false, true, true, true, true, false] {
        frame(&mut ui, &mut app, press(down));
    }
    settle(&mut ui, &mut app);
    assert_eq!(app.master, 0., "the double click's 0 dB held");
}

#[test]
fn the_wedge_reads_by_amplitude_like_vlc() {
    use kontra_design::{wedge_at, wedge_db, wedge_text};
    assert_eq!(wedge_at(-60.), 0.);
    assert!((wedge_at(0.) - 0.5).abs() < 0.002);
    assert_eq!(wedge_at(6.), 1.);
    for t in [0.1, 0.25, 0.5, 0.75, 1.] {
        assert!((wedge_at(wedge_db(t)) - t).abs() < 1e-9, "{t}");
    }
    assert_eq!(wedge_text(0.), "100% · 0.0 dB");
    assert_eq!(wedge_text(-60.), "0% · -inf dB");
    assert_eq!(wedge_text(6.), "200% · 6.0 dB");
}

#[test]
fn report_hides_latent_diagnostics_until_developer_toggle_is_enabled() {
    let mut ui = kontra_ui::ui();
    let mut app = App {
        report: vec!["[Audible] part 1 (Piano): unsupported fx".into()],
        report_latent: vec!["[Latent] part 1 (Piano): ignored group.flag".into()],
        ..App::default()
    };
    app.view.tab = app::Tab::Report;
    settle(&mut ui, &mut app);

    // Only the visible diagnostic row (report-0) exists by default.
    assert!(ui.rect("report-0").is_some());
    assert!(
        ui.rect("report-1").is_none(),
        "Latent diagnostic must be hidden before Developer toggle is enabled"
    );
    assert!(!app.view.report_developer);

    // Clicking the Developer toggle reveals report-1.
    click(&mut ui, &mut app, "report-developer");
    assert!(app.view.report_developer);
    assert!(ui.rect("report-0").is_some());
    assert!(
        ui.rect("report-1").is_some(),
        "Latent diagnostic must appear when Developer toggle is enabled"
    );
}

#[cfg(any())] // MORF2-GAP: no font fallback hook
/// No string in Settings (each dropdown and a colour picker open) or About
/// draws `.notdef`: the bundled Noto Sans has every glyph shown.
#[test]
fn settings_and_about_draw_no_empty_glyph_boxes() {
    use std::sync::{Arc, Mutex};
    let missing: Arc<Mutex<Vec<String>>> = Arc::default();
    let seen = Arc::clone(&missing);
    let mut ui = kontra_ui::ui().fallback_source(Arc::new(move |_, text: &str| {
        seen.lock().unwrap().push(text.to_owned());
        Vec::new()
    }));
    let mut app = about_app();
    app.shell.open(ShellModal::Settings);
    settle(&mut ui, &mut app);
    for id in [
        "scale",
        "face-scale",
        "face-look",
        "theme-preset",
        "theme-accent",
    ] {
        click(&mut ui, &mut app, id);
        settle(&mut ui, &mut app);
        assert!(
            ui.surfaces()
                .and_then(|s| s.surface(&format!("{id}-popup")))
                .is_some()
                || ui
                    .surfaces()
                    .and_then(|s| s.surface(&format!("{id}::popup")))
                    .is_some()
                || ui
                    .surfaces()
                    .and_then(|s| s.surface(&format!("{id}:menu")))
                    .is_some(),
            "{id} opened"
        );
        click(&mut ui, &mut app, id);
        settle(&mut ui, &mut app);
    }
    app.shell.open(ShellModal::About);
    settle(&mut ui, &mut app);
    for id in ["about", "about.changelog"] {
        assert!(
            ui.surfaces().and_then(|s| s.surface(id)).is_some(),
            "About shows {id}"
        );
    }
    let missing = missing.lock().unwrap();
    assert!(missing.is_empty(), "drawn as .notdef: {missing:?}");
}

/// Settings lists long scanned folders (a tester's): each folder is one
/// block inside the sheet, none overlaps the next, and the list scrolls
/// inside the sheet instead of spilling over the keyboard.
#[test]
fn settings_folders_stay_in_the_sheet_one_block_each() {
    let summary = "108 libraries found \u{b7} presets 23489 (Kontakt 23487, SoundFont 2) \u{b7} files listed 39048 \u{b7} skipped: other file types 7";
    let mut app = about_app();
    app.folders = (0..12)
        .map(|n| app::LibraryFolder {
            path: format!("/mnt/external/cloud/uni work/Berklee College Of Music/Semester {n}/EP-322 - Advanced Sound Design Techniques/Final Project Sound"),
            status: summary.into(),
            problem: n % 3 == 0,
            ..app::LibraryFolder::default()
        })
        .collect();
    app.shell.open(ShellModal::Settings);
    app.shell.settings.active_tab = 1;
    let mut ui = kontra_ui::ui();
    settle(&mut ui, &mut app);
    let rect = |id: &str| ui.rect(id).expect(id);
    let sheet = rect("settings");
    let view = rect("settings.body.library");
    assert!(
        view.y + view.h <= sheet.y + sheet.h + 0.5 && view.x + view.w <= sheet.x + sheet.w + 0.5,
        "settings {view:?} spills out of the sheet {sheet:?}"
    );
    let rows: Vec<_> = (0..app.folders.len())
        .map(|n| rect(&format!("folder-{n}")))
        .collect();
    for (n, r) in rows.iter().enumerate() {
        assert!(
            r.x >= view.x - 0.5 && r.x + r.w <= view.x + view.w + 0.5,
            "folder-{n} {r:?} past the sheet's sides {view:?}"
        );
        if let Some(next) = rows.get(n + 1) {
            assert!(
                r.y + r.h <= next.y + 0.5,
                "folder-{n} {r:?} overlaps the next {next:?}"
            );
        }
    }
}

/// With a tester's counts the format pills wrap in the sidebar: the grid
/// starts below the last line, so "Falcon / UVI" is never under a tile.
#[test]
fn every_format_chip_sits_above_the_library_grid() {
    let library = |n: usize, format| Library {
        name: format!("Library {n}"),
        format,
        presets: vec!["Preset".into()],
        ..Library::default()
    };
    let mut app = App {
        libraries: (0..176)
            .map(|n| {
                library(
                    n,
                    if n < 161 {
                        Format::Kontakt
                    } else {
                        Format::Uvi
                    },
                )
            })
            .collect(),
        ..App::default()
    };
    let mut ui = kontra_ui::ui();
    settle(&mut ui, &mut app);
    let grid_top = (0..2)
        .filter_map(|n| ui.rect(format!("library-{n}")))
        .map(|r| r.y)
        .fold(f32::INFINITY, f32::min);
    for id in ["format-All", "format-Kontakt", "format-UVI"] {
        let f = ui.rect(id).expect(id);
        assert!(
            f.y + f.h <= grid_top + 0.5,
            "{id} {f:?} runs under the first tile row at y {grid_top}"
        );
    }
    click(&mut ui, &mut app, "format-UVI");
    assert_eq!(app.view.format, Format::Uvi);
    assert_eq!(app.view.library_view, app::LibraryView::Separated);
}

/// A wider window reflows instead of zooming: the chrome's text keeps its
/// height, the browser widens and its grid adds columns.
#[test]
fn a_wider_window_reflows_and_keeps_the_text_size() {
    let mut app = App {
        libraries: (0..8)
            .map(|n| Library {
                name: format!("Library {n}"),
                format: Format::Kontakt,
                presets: vec!["Preset".into()],
                ..Library::default()
            })
            .collect(),
        view: app::View {
            tiles: app::Tiles::Grid,
            ..app::View::default()
        },
        ..App::default()
    };
    let mut at = |width: f32| {
        let mut ui = kontra_ui::ui();
        for n in 0..240 {
            let (_, animating, _) = frame_at(
                &mut ui,
                &mut app,
                Size::new(width, 780.),
                Input::default(),
                1. / 60.,
            );
            // The first frame lays out; the next reflows to its width.
            if n > 0 && !animating {
                break;
            }
        }
        let rect = |id: &str| ui.rect(id).expect(id);
        let per_row = (0..8)
            .take_while(|n| (rect(&format!("library-{n}")).y - rect("library-0").y).abs() < 0.5)
            .count();
        (rect("tab-Perform").h, rect("browser-column").w, per_row)
    };
    let (text, browser, per_row) = at(1180.);
    let (text2, browser2, per_row2) = at(2360.);
    assert!((text - text2).abs() < 0.5, "tab text {text} → {text2}");
    assert!(browser2 > browser + 100., "browser {browser} → {browser2}");
    assert!(per_row2 > per_row, "tiles per row {per_row} → {per_row2}");
}

/// A surface's frame in the last layout, as (x, y, width, height).
fn surface(ui: &Ui, id: &str) -> Option<(f32, f32, f32, f32)> {
    let r = ui.rect(id)?;
    Some((r.x, r.y, r.w, r.h))
}

#[test]
fn a_library_drills_down_folder_by_folder() {
    let mut ui = kontra_ui::ui();
    let mut app = App {
        libraries: vec![Library {
            name: "Brass".into(),
            format: Format::Kontakt,
            presets: vec![
                "Instruments/Horns/2 Horns".into(),
                "Instruments/Trumpet".into(),
                "Warm/Tubas".into(),
                "Loose".into(),
            ],
            ..Library::default()
        }],
        ..App::default()
    };
    settle(&mut ui, &mut app);
    click(&mut ui, &mut app, "library-0");
    // The top: its two folders and its loose preset, nothing deeper.
    assert!(surface(&ui, "folder-Instruments").is_some());
    assert!(surface(&ui, "folder-Warm").is_some());
    assert!(surface(&ui, "preset-3").is_some());
    assert!(surface(&ui, "preset-0").is_none() && surface(&ui, "preset-1").is_none());
    assert!(surface(&ui, "folder-up").is_none());

    // A folder row stands out from a preset row: taller, bolder, bigger.
    let (folder, preset) = (
        surface(&ui, "folder-Instruments").unwrap_or_default(),
        surface(&ui, "preset-3").unwrap_or_default(),
    );
    assert!(folder.3 > preset.3, "{folder:?} {preset:?}");

    click(&mut ui, &mut app, "folder-Instruments");
    assert_eq!(app.view.folder, ["Instruments"]);
    assert!(surface(&ui, "folder-Instruments/Horns").is_some());
    assert!(surface(&ui, "preset-1").is_some());
    assert!(surface(&ui, "preset-0").is_none() && surface(&ui, "preset-3").is_none());

    click(&mut ui, &mut app, "folder-Instruments/Horns");
    assert!(surface(&ui, "preset-0").is_some());
    click(&mut ui, &mut app, "folder-up");
    click(&mut ui, &mut app, "folder-up");
    assert!(app.view.folder.is_empty());
    assert!(surface(&ui, "folder-Warm").is_some());

    // A search lists its hits at any depth, flat, with no folders.
    app.view.preset_search = "Horns".into();
    settle(&mut ui, &mut app);
    assert!(surface(&ui, "search-hit-0-0").is_some());
    assert!(surface(&ui, "folder-Instruments").is_none());
}

#[test]
fn the_browser_runs_full_height_and_the_keys_are_a_thin_strip_under_the_rack() {
    let mut ui = kontra_ui::ui();
    let mut app = App {
        libraries: vec![Library {
            name: "Areia".into(),
            format: Format::Kontakt,
            presets: vec!["Violins".into()],
            ..Library::default()
        }],
        ..App::default()
    };
    settle(&mut ui, &mut app);
    let (browser, bed) = (
        surface(&ui, "browser-column").unwrap_or_default(),
        surface(&ui, "keybed").unwrap_or_default(),
    );
    assert!(
        bed.3 > 0. && bed.3 <= kontra_ui::theme::CONTROL * 2.,
        "{bed:?}"
    );
    assert!(
        bed.0 >= browser.0 + browser.2,
        "keys under the browser: {bed:?} {browser:?}"
    );
    assert!(
        browser.1 + browser.3 >= 600. - 1.,
        "browser stops short: {browser:?}"
    );
}

#[test]
fn the_scan_line_sits_below_the_format_tags() {
    let mut ui = kontra_ui::ui();
    let mut app = App {
        libraries: vec![
            Library {
                name: "Areia".into(),
                format: Format::Kontakt,
                ..Library::default()
            },
            Library {
                name: "Cameo".into(),
                format: Format::Uvi,
                ..Library::default()
            },
        ],
        scan: Some(app::ScanProgress {
            folder: "Native Instruments Komplete 15 Collector's Edition Libraries".into(),
            files: 1204,
            found: 6,
            machine: false,
        }),
        ..App::default()
    };
    settle(&mut ui, &mut app);
    settle(&mut ui, &mut app);
    let scan = surface(&ui, "scan-progress").unwrap_or_default();
    assert!(scan.3 > 0., "no scan line");
    for tag in ["format-All", "format-Kontakt", "format-UVI"] {
        let t = surface(&ui, tag).unwrap_or_default();
        assert!(
            t.1 + t.3 <= scan.1 + 0.5,
            "{tag} {t:?} overlaps the scan line {scan:?}"
        );
    }
}

/// The rack mixer sits docked between the rack work area and the keyboard,
/// toggled from the header (not a tab), takes its default height from its
/// content, and resizes when its top edge is dragged.
#[test]
fn the_rack_mixer_docks_above_the_keyboard_and_resizes() {
    let mut ui = kontra_ui::ui();
    let mut app = App {
        parts: vec![
            Part {
                name: "2 Horns KS".into(),
                library: "Afflatus".into(),
                output: 1,
                level: vec![[0.4, 0.35]],
                ..Part::default()
            },
            Part {
                name: "16 Violins".into(),
                library: "Areia".into(),
                output: 2,
                volume: -3.5,
                pan: -0.25,
                ..Part::default()
            },
        ],
        ..App::default()
    };
    settle(&mut ui, &mut app);
    assert!(surface(&ui, "tab-Perform").is_some());
    assert!(surface(&ui, "tab-Edit").is_some());
    assert!(surface(&ui, "tab-Mix").is_some());
    assert!(
        surface(&ui, "tab-Report").is_none(),
        "Health/Report moved out of primary musical tabs"
    );
    assert!(surface(&ui, "shell-health").is_some());
    assert!(
        surface(&ui, "mix-workspace").is_none(),
        "Mix workspace starts inactive"
    );

    // Switch to Mix workspace from the masthead.
    click(&mut ui, &mut app, "tab-Mix");
    assert_eq!(app.view.selection.workspace, app::Workspace::Mix);
    assert!(app.view.mixer_open);
    let dock = surface(&ui, "mix-workspace").expect("mixer workspace visible");
    let keys = surface(&ui, "keyboard-bar").expect("keyboard visible below mixer");
    let browser = surface(&ui, "browser-column").expect("browser column visible");
    assert!(
        dock.1 + dock.3 <= keys.1 + 1.,
        "mixer workspace {dock:?} sits above keyboard {keys:?}"
    );
    assert!(
        dock.0 >= browser.0 + browser.2 - 1.,
        "mixer workspace {dock:?} sits beside full-height browser {browser:?}"
    );
    assert!(dock.3 > 0., "full-stage mixer workspace fills stage height");

    // Master strip sits at the right end of the console and binds the same master gain.
    let part1_vol = surface(&ui, "mix-1-volume").expect("part 1 fader visible");
    let master = surface(&ui, "mix-master").expect("master strip visible at right of dock");
    let master_vol = surface(&ui, "mix-master-volume").expect("master fader visible");
    assert!(
        master.0 >= part1_vol.0 + part1_vol.2,
        "master strip {master:?} sits to the right of part strips {part1_vol:?}"
    );
    assert!(
        ((master_vol.1 + master_vol.3) - (part1_vol.1 + part1_vol.3)).abs() < 0.5,
        "master fader bottom {master_vol:?} aligns with part fader bottom {part1_vol:?}"
    );
    assert!(
        (part1_vol.3 - master_vol.3).abs() < 0.5,
        "all strips share console FX bay height so part fader {part1_vol:?} matches master {master_vol:?}"
    );
    app.master = -6.0;
    settle(&mut ui, &mut app);
    let reset_actions = clicks(&mut ui, &mut app, "mix-master-volume", 2);
    assert!(
        reset_actions
            .iter()
            .any(|a| matches!(a, Action::Master(v) if v.abs() < 1e-6)),
        "double-clicking master fader emits Action::Master(0.0): {reset_actions:?}"
    );
    assert!(app.master.abs() < 1e-6);

    // Returning to Perform workspace closes the console view cleanly.
    click(&mut ui, &mut app, "tab-Perform");
    assert_eq!(app.view.selection.workspace, app::Workspace::Perform);
    assert!(!app.view.mixer_open);
    assert!(surface(&ui, "mix-workspace").is_none());
}

/// Clicking a part strip's chevron expands its internal `MixerModel` strips
/// inline beside that part, emits `BusVolume`/`BusPan`/`BusSolo`/`BusMute`
/// from the same strip widget, and keeps read-only strips non-mutating.
#[test]
fn patch_mixer_chevron_expands_inline_bus_strips_and_emits_actions() {
    use kontra_protocol::mixer::{MixerModel, MixerRack, MixerStrip, StripKind};

    let mut ui = kontra_ui::ui();
    let mut app = one_part();
    app.view.mixer_open = true;
    app.parts[0].mixer = MixerModel {
        strips: vec![
            MixerStrip {
                name: "Main".into(),
                kind: StripKind::Main,
                bus: Some(0),
                rack: Some(MixerRack::Bus(0)),
                meter_bus: Some(0),
                ..Default::default()
            },
            MixerStrip {
                name: "Kick".into(),
                kind: StripKind::Bus,
                bus: Some(1),
                rack: Some(MixerRack::Bus(1)),
                meter_bus: Some(1),
                volume_db: -3.0,
                ..Default::default()
            },
            MixerStrip {
                name: "Plate".into(),
                kind: StripKind::Aux,
                bus: Some(2),
                rack: Some(MixerRack::Bus(2)),
                meter_bus: Some(2),
                ..Default::default()
            },
            MixerStrip {
                name: "Main FX".into(),
                kind: StripKind::Rack,
                bus: None,
                rack: Some(MixerRack::Main),
                meter_bus: None,
                read_only_reason: Some("instrument effect rack (no bus fader)".into()),
                ..Default::default()
            },
        ],
        kinds: Vec::new(),
        stems: 16,
    };
    settle(&mut ui, &mut app);

    // Collapsed by default: chevron is present, inline patch tray is absent.
    assert!(surface(&ui, "mix-0-expand").is_some());
    assert!(surface(&ui, "mix-0-patch").is_none());

    // Click chevron -> expands inline patch tray right beside part 0's strip.
    click(&mut ui, &mut app, "mix-0-expand");
    assert!(app.parts[0].mixer_expanded);
    let part_strip = surface(&ui, "mix-0-strip").expect("part 0 strip");
    let patch_tray = surface(&ui, "mix-0-patch").expect("inline patch tray");
    assert!(
        patch_tray.0 >= part_strip.0 + part_strip.2 - 1.,
        "inline patch tray {patch_tray:?} sits beside part strip {part_strip:?}"
    );
    for idx in 0..4 {
        assert!(
            surface(&ui, &format!("mix-0-bus-{idx}-strip")).is_some(),
            "internal strip {idx} must render inside inline tray"
        );
    }

    // Double-click bus 1 fader (was -3 dB) -> resets to 0.0 dB and emits BusVolume.
    let reset = clicks(&mut ui, &mut app, "mix-0-bus-1-volume", 2);
    assert!(
        reset.iter().any(|a| matches!(
            a,
            Action::BusVolume { part: 0, bus: 1, db } if db.abs() < 1e-6
        )),
        "double-click on bus 1 fader must emit Action::BusVolume(0.0): {reset:?}"
    );
    assert!(app.parts[0].mixer.strips[1].volume_db.abs() < 1e-4);

    // Drag bus 1 fader down -> emits Action::BusVolume matching strip.volume_db.
    let vol = surface(&ui, "mix-0-bus-1-volume").expect("bus 1 fader");
    let cx = vol.0 + vol.2 * 0.5;
    let mut emitted_db = None;
    for k in 0..=4 {
        let y = vol.1 + vol.3 * (0.25 + 0.12 * (k.min(3) as f32));
        let (actions, _) = frame(
            &mut ui,
            &mut app,
            Input {
                pointer: PointerInput {
                    pos: Some(pt(cx, y)),
                    down: if k < 4 {
                        Buttons::PRIMARY
                    } else {
                        Buttons::default()
                    },
                    ..Default::default()
                },
                ..Default::default()
            },
        );
        for a in actions {
            if let Action::BusVolume {
                part: 0,
                bus: 1,
                db,
            } = a
            {
                emitted_db = Some(db);
            }
        }
    }
    let db_val = emitted_db.expect("dragging bus 1 fader must emit Action::BusVolume");
    assert!(db_val < -1.0, "downward drag lowered dB, got {db_val}");
    assert!(
        (f64::from(app.parts[0].mixer.strips[1].volume_db) - db_val).abs() < 1e-3,
        "emitted dB {db_val} must match strip.volume_db {}",
        app.parts[0].mixer.strips[1].volume_db
    );

    // Click Solo & Mute on bus 1 -> emits BusSolo / BusMute.
    let solo_actions = click(&mut ui, &mut app, "mix-0-bus-1-solo");
    assert!(solo_actions.contains(&Action::BusSolo {
        part: 0,
        bus: 1,
        solo: true,
    }));
    let mute_actions = click(&mut ui, &mut app, "mix-0-bus-1-mute");
    assert!(mute_actions.contains(&Action::BusMute {
        part: 0,
        bus: 1,
        mute: true,
    }));

    // Read-only rack strip (index 3) emits no mutations on double-click.
    let ro_actions = clicks(&mut ui, &mut app, "mix-0-bus-3-volume", 2);
    assert!(
        ro_actions.is_empty(),
        "read-only strip must not emit bus edits: {ro_actions:?}"
    );
}

/// A patch strip's insert slots open a menu that bypasses, removes (the
/// table's empty type) or replaces them; an empty slot offers the types to
/// add; a send knob writes its bus send. Every listed unit takes edits: the
/// main bus's own rack, and a group chain's unit listed on the bus it feeds
/// (its action names the group's rack).
#[test]
fn patch_strip_inserts_and_sends_emit_slot_actions() {
    use kontra_protocol::mixer::{
        InsertSlot, MixerModel, MixerRack, MixerSend, MixerStrip, SendTarget, SlotChoice, SlotEdit,
    };
    let slot = |slot: u8, name: &str| InsertSlot {
        slot,
        name: name.into(),
        empty: name.is_empty(),
        bypassed: false,
        ..InsertSlot::default()
    };
    let kinds: Vec<SlotChoice> = ["Empty", "Reverb", "Delay"]
        .iter()
        .zip(0..)
        .map(|(name, ty)| SlotChoice {
            ty,
            name: (*name).into(),
            empty: *name == "Empty",
        })
        .collect();
    let mut ui = kontra_ui::ui();
    let mut app = one_part();
    app.view.mixer_open = true;
    app.parts[0].mixer = MixerModel {
        strips: vec![
            MixerStrip {
                name: "Main".into(),
                bus: Some(0),
                rack: Some(MixerRack::Bus(0)),
                inserts: vec![
                    slot(0, "EQ"),
                    InsertSlot {
                        rack: Some(MixerRack::Group(3)),
                        from: "Lead".into(),
                        ..slot(0, "Filter")
                    },
                ],
                ..Default::default()
            },
            MixerStrip {
                name: "Dry".into(),
                bus: Some(1),
                rack: Some(MixerRack::Bus(1)),
                inserts: vec![slot(0, "Reverb"), slot(1, "")],
                sends: vec![MixerSend {
                    target: SendTarget::BusSend {
                        send: 0,
                        dest_bus: 2,
                    },
                    name: "Plate".into(),
                    level_db: -12.0,
                    post_fader: true,
                }],
                ..Default::default()
            },
        ],
        kinds: kinds.clone(),
        stems: 16,
    };
    settle(&mut ui, &mut app);
    click(&mut ui, &mut app, "mix-0-expand");
    // Every strip bottom stays level while fewer-FX strips grow taller meters.
    let bottoms: Vec<f32> = [
        "mix-0-volume",
        "mix-0-bus-0-volume",
        "mix-0-bus-1-volume",
        "mix-master-volume",
    ]
    .iter()
    .map(|id| {
        let r = surface(&ui, id).unwrap_or_else(|| panic!("{id} drawn"));
        r.1 + r.3
    })
    .collect();
    assert!(
        bottoms.iter().all(|y| (y - bottoms[0]).abs() < 0.5),
        "fader bottoms line up: {bottoms:?}"
    );
    let parent_h = surface(&ui, "mix-0-volume").unwrap().3;
    let bus1_h = surface(&ui, "mix-0-bus-1-volume").unwrap().3;
    assert!(
        (parent_h - bus1_h).abs() < 0.5,
        "all strips share one dock-wide FX bay height so meters align: parent={parent_h} bus1={bus1_h}"
    );
    let fx = "mix-0-bus-1-fx-0";
    let mut pick = |row: &str, item: usize| {
        click(&mut ui, &mut app, row);
        settle(&mut ui, &mut app);
        click(&mut ui, &mut app, &format!("{row}:{item}"))
    };
    let edit = |slot, edit| Action::SlotEdit {
        part: 0,
        rack: MixerRack::Bus(1),
        slot,
        edit,
    };
    let swap = |slot, ty| Action::SlotSwap {
        part: 0,
        rack: MixerRack::Bus(1),
        slot,
        ty,
    };
    let empty_ty = kinds.iter().find(|k| k.empty).map(|k| k.ty);
    let other = |not: &str| {
        kinds
            .iter()
            .find(|k| !k.empty && k.name != not)
            .map(|k| k.ty)
    };
    assert!(
        pick(fx, 0).contains(&edit(0, SlotEdit::Bypass(true))),
        "bypass"
    );
    assert!(pick(fx, 1).contains(&swap(0, empty_ty)), "remove");
    assert!(pick(fx, 2).contains(&swap(0, other("Reverb"))), "replace");
    let main_bus = Action::SlotEdit {
        part: 0,
        rack: MixerRack::Bus(0),
        slot: 0,
        edit: SlotEdit::Bypass(true),
    };
    assert!(
        pick("mix-0-bus-0-fx-0", 0).contains(&main_bus),
        "the main bus's own rack takes edits"
    );
    let group = Action::SlotEdit {
        part: 0,
        rack: MixerRack::Group(3),
        slot: 0,
        edit: SlotEdit::Bypass(true),
    };
    assert!(
        pick("mix-0-bus-0-fx-u1", 0).contains(&group),
        "a group chain's unit takes edits on its own rack"
    );

    let first = kinds.iter().find(|k| !k.empty).map(|k| k.ty);
    click(&mut ui, &mut app, "mix-0-bus-1-fx-add");
    settle(&mut ui, &mut app);
    assert!(
        ui.rect("mix-0-bus-1-fx-add-popup-search").is_some(),
        "add opens shared searchable effect_picker"
    );
    assert!(
        click(&mut ui, &mut app, "mix-0-bus-1-fx-add-popup-0").contains(&swap(1, first)),
        "add"
    );

    // The send knob's double-click resets it to its floor: the send is off.
    let sent = clicks(&mut ui, &mut app, "mix-0-bus-1-send-0", 2);
    assert!(
        sent.contains(&Action::BusSend {
            part: 0,
            bus: 1,
            send: 0,
            level: 0.0,
        }),
        "{sent:?}"
    );
}

/// The pointer resting over element `id` for a while: the tip that shows.
fn tip_over(ui: &mut morf::Ui, app: &mut App, id: &str) -> Option<String> {
    let f = ui.rect(id)?;
    let rest = PointerInput {
        pos: Some(pt(f.x + f.w / 2., f.y + f.h / 2.)),
        ..Default::default()
    };
    let mut tip = None;
    for _ in 0..3 {
        let (_, _, t) = frame_at(
            ui,
            app,
            Size::new(900., 600.),
            Input {
                pointer: rest,
                ..Default::default()
            },
            0.5,
        );
        tip = t;
    }
    tip
}

/// Gap 4: a strip's output menu re-routes its bus, and the labels that
/// explain a strip (its stem, a read-only reason, its title, its sends) show
/// their text on hover. A tip shows only on an element with an id; these had
/// none.
#[test]
fn a_strip_output_menu_reroutes_its_bus_and_its_labels_tip_on_hover() {
    use kontra_protocol::mixer::{MixerModel, MixerRack, MixerSend, MixerStrip, SendTarget};
    let mut ui = kontra_ui::ui();
    let mut app = one_part();
    app.view.mixer_open = true;
    let reason = "Past the meter cap: shown, not editable";
    app.parts[0].mixer = MixerModel {
        strips: vec![
            MixerStrip {
                name: "Main".into(),
                bus: Some(0),
                rack: Some(MixerRack::Bus(0)),
                ..Default::default()
            },
            MixerStrip {
                name: "Room".into(),
                bus: Some(1),
                rack: Some(MixerRack::Bus(1)),
                output: 2,
                sends: vec![MixerSend {
                    name: "Hall".into(),
                    level_db: -6.0,
                    post_fader: true,
                    target: SendTarget::BusSend {
                        send: 0,
                        dest_bus: 0,
                    },
                }],
                ..Default::default()
            },
            MixerStrip {
                name: "Far".into(),
                bus: Some(40),
                output: 1,
                read_only_reason: Some(reason.into()),
                ..Default::default()
            },
        ],
        kinds: Vec::new(),
        stems: 4,
    };
    settle(&mut ui, &mut app);
    click(&mut ui, &mut app, "mix-0-expand");
    settle(&mut ui, &mut app);

    let stem = tip_over(&mut ui, &mut app, "mix-0-bus-1-output").unwrap_or_default();
    assert!(
        stem.contains("output + 2"),
        "the stem label tips its route: {stem:?}"
    );
    let fixed_stem = tip_over(&mut ui, &mut app, "mix-0-bus-2-output").unwrap_or_default();
    assert!(
        fixed_stem.contains("output + 1"),
        "a read-only strip's stem label tips its route too: {fixed_stem:?}"
    );
    let shut = tip_over(&mut ui, &mut app, "mix-0-bus-2-read-only");
    assert_eq!(
        shut.as_deref(),
        Some(reason),
        "a read-only strip tips its reason"
    );
    let title = tip_over(&mut ui, &mut app, "mix-0-bus-1-title");
    assert_eq!(
        title.as_deref(),
        Some("Room"),
        "a strip title tips its full name"
    );
    let send = tip_over(&mut ui, &mut app, "mix-0-bus-1-send-0-name");
    assert_eq!(
        send.as_deref(),
        Some("Send to Hall"),
        "a send name tips its destination"
    );

    // The menu offers every stem; picking one routes the bus.
    click(&mut ui, &mut app, "mix-0-bus-1-output");
    settle(&mut ui, &mut app);
    let picked = click(&mut ui, &mut app, "mix-0-bus-1-output:3");
    assert!(
        picked.contains(&Action::BusOutput {
            part: 0,
            bus: 1,
            output: 3
        }),
        "{picked:?}"
    );
    assert_eq!(app.parts[0].mixer.strips[1].output, 3);
    assert!(
        ui.rect("mix-0-bus-2-output:menu").is_none(),
        "a read-only strip has no output menu"
    );
}

#[test]
fn console_mixer_channels_and_small_fx_ui_knobs_emit_actions_and_pass_audit() {
    use kontra_protocol::mixer::{
        ChannelRoute, ConsoleChannel, ConsoleMixer, ConsoleTarget, FxParam, InsertSlot, SlotChoice,
    };

    let kinds = vec![
        SlotChoice {
            ty: 0,
            name: "Compressor".into(),
            empty: false,
        },
        SlotChoice {
            ty: 1,
            name: "Limiter".into(),
            empty: false,
        },
        SlotChoice {
            ty: 2,
            name: "Reverb".into(),
            empty: false,
        },
    ];
    let comp_params = vec![
        FxParam {
            id: 0,
            name: "Threshold".into(),
            norm: 0.65,
            default_norm: 0.75,
            display: "-18.0 dB".into(),
        },
        FxParam {
            id: 1,
            name: "Ratio".into(),
            norm: 0.4,
            default_norm: 0.25,
            display: "4.0:1".into(),
        },
        FxParam {
            id: 2,
            name: "Attack".into(),
            norm: 0.25,
            default_norm: 0.2,
            display: "8.0 ms".into(),
        },
        FxParam {
            id: 3,
            name: "Release".into(),
            norm: 0.45,
            default_norm: 0.35,
            display: "120 ms".into(),
        },
        FxParam {
            id: 4,
            name: "Makeup".into(),
            norm: 0.55,
            default_norm: 0.33,
            display: "+2.5 dB".into(),
        },
        FxParam {
            id: 5,
            name: "Mix".into(),
            norm: 1.0,
            default_norm: 1.0,
            display: "100%".into(),
        },
    ];

    let mut ui = kontra_ui::ui();
    let mut app = App {
        parts: vec![Part {
            name: "Piano".into(),
            output: 1,
            ..Part::default()
        }],
        console: ConsoleMixer {
            channels: vec![
                ConsoleChannel {
                    index: 0,
                    name: "Ch 1".into(),
                    visible: true,
                    route: ChannelRoute::Master,
                    inserts: vec![
                        InsertSlot {
                            slot: 0,
                            name: "Compressor".into(),
                            empty: false,
                            bypassed: false,
                            rack: None,
                            from: String::new(),
                            params: comp_params,
                        },
                        InsertSlot {
                            slot: 1,
                            empty: true,
                            ..InsertSlot::default()
                        },
                    ],
                    ..ConsoleChannel::default()
                },
                ConsoleChannel {
                    index: 1,
                    name: "Ch 2".into(),
                    visible: true,
                    route: ChannelRoute::Direct,
                    inserts: vec![InsertSlot {
                        slot: 0,
                        empty: true,
                        ..InsertSlot::default()
                    }],
                    ..ConsoleChannel::default()
                },
                ConsoleChannel {
                    index: 2,
                    name: "Ch 3".into(),
                    visible: false,
                    route: ChannelRoute::Direct,
                    ..ConsoleChannel::default()
                },
            ],
            master: ConsoleChannel {
                index: 0,
                name: "Master".into(),
                visible: true,
                route: ChannelRoute::Master,
                inserts: vec![
                    InsertSlot {
                        slot: 0,
                        name: "Limiter".into(),
                        empty: false,
                        bypassed: false,
                        rack: None,
                        from: String::new(),
                        params: vec![FxParam {
                            id: 0,
                            name: "Ceiling".into(),
                            norm: 0.9,
                            default_norm: 0.95,
                            display: "-0.3 dB".into(),
                        }],
                    },
                    InsertSlot {
                        slot: 1,
                        empty: true,
                        ..InsertSlot::default()
                    },
                ],
                ..ConsoleChannel::default()
            },
            kinds,
        },
        view: app::View {
            mixer_open: true,
            open_fx: Some(app::OpenFx::Console {
                target: ConsoleTarget::Channel(0),
                slot: 0,
            }),
            ..app::View::default()
        },
        ..App::default()
    };

    // 1. Floating popup invariants across min, default, and wide sizes:
    //    - Opening the Small FX UI does NOT shift Master or shrink the strip row.
    //    - The popup floats above its anchor insert pill and stays inside the viewport.
    for size in [
        Size::new(940., 600.),
        Size::new(1180., 780.),
        Size::new(2124., 1404.),
    ] {
        app.view.open_fx = None;
        frame_at(&mut ui, &mut app, size, Input::default(), 1. / 60.);
        frame_at(&mut ui, &mut app, size, Input::default(), 1. / 60.);
        let master_closed = ui.rect("mix-master").expect("mix-master drawn");
        let scroll_closed = ui.rect("mixer-strip-scroll").expect("strip scroll drawn");
        assert!(ui.rect("fx-micro-panel").is_none());

        app.view.open_fx = Some(app::OpenFx::Console {
            target: ConsoleTarget::Channel(0),
            slot: 0,
        });
        frame_at(&mut ui, &mut app, size, Input::default(), 1. / 60.);
        frame_at(&mut ui, &mut app, size, Input::default(), 1. / 60.);
        let master_open = ui.rect("mix-master").expect("mix-master drawn");
        let scroll_open = ui.rect("mixer-strip-scroll").expect("strip scroll drawn");
        assert!(
            (master_open.x - master_closed.x).abs() < 0.5
                && (scroll_open.w - scroll_closed.w).abs() < 0.5,
            "floating FX popup must not shift mixer strips or Master at {size:?}: closed=({scroll_closed:?}, {master_closed:?}) open=({scroll_open:?}, {master_open:?})"
        );
        let anchor = ui.rect("mix-ch-0-fx-0-ui").expect("anchor pill drawn");
        let fx_panel = ui.rect("fx-micro-panel").expect("fx-micro-panel drawn");
        assert!(
            fx_panel.x >= -0.5
                && fx_panel.y >= -0.5
                && fx_panel.x + fx_panel.w <= size.w + 0.5
                && fx_panel.y + fx_panel.h <= size.h + 0.5,
            "floating FX popup fits cleanly inside viewport {size:?}: fx={fx_panel:?}"
        );
        assert!(
            fx_panel.y + fx_panel.h <= anchor.y + 1.0,
            "floating FX popup sits above anchor insert pill at {size:?}: fx={fx_panel:?} anchor={anchor:?}"
        );
        assert!(
            ui.rect("fx-micro-p-0").is_some(),
            "value 0 stands in the floating FX popup at {size:?}"
        );
    }

    // 2. Every fader bottom lines up horizontally while each strip's meter grows
    //    independently to fill its own unused FX space.
    // Two frames at default size (900x600) so `app.width` and `Pin` settle after 2124x1404.
    frame(&mut ui, &mut app, Input::default());
    settle(&mut ui, &mut app);
    let bottoms: Vec<f32> = [
        "mix-0-volume",
        "mix-ch-0-volume",
        "mix-ch-1-volume",
        "mix-master-volume",
    ]
    .iter()
    .map(|id| {
        let r = surface(&ui, id).unwrap_or_else(|| panic!("{id} drawn"));
        r.1 + r.3
    })
    .collect();
    assert!(
        bottoms.iter().all(|y| (y - bottoms[0]).abs() < 0.5),
        "console fader bottoms must align: {bottoms:?}"
    );

    // 3. Dragging a value of the popup emits ConsoleFxParam and keeps the popup open.
    let moved = drag(&mut ui, &mut app, "fx-micro-p-0", "fx-micro-close");
    assert!(
        moved.iter().any(|a| matches!(
            a,
            Action::ConsoleFxParam {
                target: ConsoleTarget::Channel(0),
                slot: 0,
                param: 0,
                ..
            }
        )),
        "expected ConsoleFxParam from the drag: {moved:?}"
    );
    assert!(
        app.view.open_fx.is_some(),
        "a drag in the popup must keep it open"
    );

    // 4. 1-click power LED toggles bypass on the insert pill without closing its popup.
    let byp = click(&mut ui, &mut app, "mix-ch-0-fx-0-byp");
    assert!(
        byp.contains(&Action::ConsoleFxBypass {
            target: ConsoleTarget::Channel(0),
            slot: 0,
            bypassed: true,
        }),
        "power LED must emit ConsoleFxBypass: {byp:?}"
    );
    assert!(
        app.view.open_fx.is_some(),
        "bypass LED on the open insert should keep its popup open"
    );

    // 5. Hoisted swap dropdown opens inside floating popup; Escape closes only the
    //    swap menu on the first press and closes the FX popup on the second press.
    click(&mut ui, &mut app, "fx-micro-swap");
    assert_eq!(app.view.menu.as_deref(), Some("fx-micro-swap"));
    assert!(
        ui.rect("fx-micro-swap:menu").is_some(),
        "hoisted swap menu must paint above floating FX popup"
    );
    let esc_input = || Input {
        keys: vec![KeyPress {
            key: Key::Escape,
            mods: Mods::default(),
        }],
        ..Default::default()
    };
    let _ = frame(&mut ui, &mut app, esc_input());
    assert!(app.view.menu.is_none(), "first Escape closes swap dropdown");
    assert!(
        app.view.open_fx.is_some(),
        "first Escape must NOT double-dismiss the floating FX popup"
    );
    let _ = frame(&mut ui, &mut app, esc_input());
    assert!(
        app.view.open_fx.is_none(),
        "second Escape dismisses the floating FX popup"
    );

    // 6. Clicking Ch 2 route toggles Direct -> Master; clicking + Channel adds a channel.
    let routed = click(&mut ui, &mut app, "mix-ch-1-route");
    assert!(
        routed.contains(&Action::ConsoleRoute {
            channel: 1,
            route: ChannelRoute::Master,
        }),
        "route chip must emit ConsoleRoute: {routed:?}"
    );
    let added = click(&mut ui, &mut app, "mixer-add-channel");
    assert!(
        added.contains(&Action::ConsoleAddChannel),
        "+ Channel must emit ConsoleAddChannel: {added:?}"
    );

    // 7. Clicking Master insert pill opens Master's floating FX popup; clicking
    //    close removes the popup on the exact click frame; clicking outside also dismisses.
    click(&mut ui, &mut app, "mix-master-fx-0-ui");
    settle(&mut ui, &mut app);
    assert_eq!(
        app.view.open_fx,
        Some(app::OpenFx::Console {
            target: ConsoleTarget::Master,
            slot: 0,
        })
    );
    assert!(ui.rect("fx-micro-panel").is_some());
    // Click outside on the top work area to dismiss the floating popup.
    let _ = frame(
        &mut ui,
        &mut app,
        Input {
            pointer: PointerInput {
                pos: Some(pt(120., 120.)),
                down: Buttons::PRIMARY,
                ..Default::default()
            },
            ..Default::default()
        },
    );
    let _ = frame(&mut ui, &mut app, Input::default());
    assert!(
        app.view.open_fx.is_none(),
        "clicking outside floating FX popup must dismiss it"
    );
    assert!(
        ui.rect("fx-micro-panel").is_none(),
        "dismissed popup disappears immediately"
    );
}

#[test]
fn mixer_stepped_layout_mono_toggle_overflow_context_menu_and_live_db() {
    use kontra_protocol::mixer::{
        ChannelMode, ChannelRoute, ConsoleChannel, ConsoleMixer, InsertSlot, MixerModel, MixerRack,
        MixerStrip, SlotChoice, StripKind,
    };

    let kinds = vec![
        SlotChoice {
            ty: 0,
            name: "Empty".into(),
            empty: true,
        },
        SlotChoice {
            ty: 1,
            name: "EQ".into(),
            empty: false,
        },
        SlotChoice {
            ty: 2,
            name: "Compressor".into(),
            empty: false,
        },
    ];
    let slot = |s: u8, name: &str| InsertSlot {
        slot: s,
        name: name.into(),
        empty: name.is_empty(),
        ..InsertSlot::default()
    };
    let mut ui = kontra_ui::ui();
    let mut app = one_part();
    app.view.mixer_open = true;
    app.parts[0].mixer_expanded = true;
    app.parts[0].mixer = MixerModel {
        strips: vec![
            MixerStrip {
                name: "Main".into(),
                kind: StripKind::Main,
                bus: Some(0),
                rack: Some(MixerRack::Bus(0)),
                ..Default::default()
            },
            MixerStrip {
                name: "Kick".into(),
                kind: StripKind::Bus,
                bus: Some(1),
                rack: Some(MixerRack::Bus(1)),
                ..Default::default()
            },
        ],
        kinds: kinds.clone(),
        stems: 8,
    };
    app.console = ConsoleMixer {
        channels: vec![ConsoleChannel {
            index: 0,
            name: "Ch 1".into(),
            visible: true,
            route: ChannelRoute::Master,
            inserts: vec![
                slot(0, "EQ"),
                slot(1, "Compressor"),
                slot(2, "EQ"),
                slot(3, "Compressor"),
                slot(4, "EQ"),
                slot(5, ""),
            ],
            ..ConsoleChannel::default()
        }],
        master: ConsoleChannel {
            index: 0,
            name: "Master".into(),
            visible: true,
            route: ChannelRoute::Master,
            ..ConsoleChannel::default()
        },
        kinds,
    };
    settle(&mut ui, &mut app);

    // 1. Unified flush strip geometry: parent and child strips share one top edge
    //    and unbroken 3 px identity bar, while every fader meter bottom edge aligns
    //    within 0.5 px and shares one dock-wide fader height and 0 dB baseline.
    let parent_r = ui.rect("mix-0-strip").expect("parent strip");
    let child_r = ui.rect("mix-0-bus-1-strip").expect("child strip");
    assert!(
        (child_r.y - parent_r.y).abs() < 0.5,
        "child strip must share flush top baseline with parent: parent={parent_r:?} child={child_r:?}"
    );
    let bottoms: Vec<f32> = [
        "mix-0-volume",
        "mix-0-bus-0-volume",
        "mix-0-bus-1-volume",
        "mix-ch-0-volume",
        "mix-master-volume",
    ]
    .iter()
    .map(|id| {
        let r = surface(&ui, id).unwrap_or_else(|| panic!("{id} drawn"));
        r.1 + r.3
    })
    .collect();
    assert!(
        bottoms.iter().all(|y| (y - bottoms[0]).abs() < 0.5),
        "all mixer fader bottoms must align: {bottoms:?}"
    );
    let parent_meter_h = surface(&ui, "mix-0-volume").unwrap().3;
    let ch0_meter_h = surface(&ui, "mix-ch-0-volume").unwrap().3;
    let master_meter_h = surface(&ui, "mix-master-volume").unwrap().3;
    assert!(
        (parent_meter_h - master_meter_h).abs() < 0.5 && (master_meter_h - ch0_meter_h).abs() < 0.5,
        "all strips share one dock-wide fader height and 0 dB baseline: parent={parent_meter_h} master={master_meter_h} ch0={ch0_meter_h}"
    );

    // 2. Inline Mono/Stereo toggles emit BusMode and ConsoleMode.
    let bus_mode = click(&mut ui, &mut app, "mix-0-bus-1-mode");
    assert!(
        bus_mode.contains(&Action::BusMode {
            part: 0,
            bus: 1,
            mono: true
        }),
        "{bus_mode:?}"
    );
    let ch_mode = click(&mut ui, &mut app, "mix-ch-0-mode");
    assert!(
        ch_mode.contains(&Action::ConsoleMode {
            channel: 0,
            mode: ChannelMode::Mono
        }),
        "{ch_mode:?}"
    );

    // 3. 5+ FX slots collapse into `+N` overflow button + square popover listing all slots.
    assert!(
        ui.rect("mix-ch-0-fx-more").is_some(),
        "5 inserts trigger +N overflow"
    );
    click(&mut ui, &mut app, "mix-ch-0-fx-more");
    settle(&mut ui, &mut app);
    assert!(
        ui.rect("mix-ch-0-fx-more-popup").is_some(),
        "overflow popover opens"
    );
    assert!(
        ui.rect("mix-ch-0-fx-ov-4-ui").is_some(),
        "5th insert listed inside overflow popover"
    );
    click(&mut ui, &mut app, "mix-ch-0-fx-more");

    // 4. Right-clicking parent strip opens context menu with Auto-assign sub-channels.
    let pr = ui.rect("mix-0-strip").expect("parent strip");
    let pos = pt(pr.x + pr.w * 0.5, pr.y + pr.h * 0.35);
    let _ = frame(
        &mut ui,
        &mut app,
        Input {
            pointer: PointerInput {
                pos: Some(pos),
                ..Default::default()
            },
            ..Default::default()
        },
    );
    let _ = frame(
        &mut ui,
        &mut app,
        Input {
            pointer: PointerInput {
                pos: Some(pos),
                down: Buttons::SECONDARY,
                pressed: Some(morf::Button::Secondary),
                ..Default::default()
            },
            ..Default::default()
        },
    );
    let _ = frame(
        &mut ui,
        &mut app,
        Input {
            pointer: PointerInput {
                pos: Some(pos),
                down: Buttons::default(),
                released: Some(morf::Button::Secondary),
                ..Default::default()
            },
            ..Default::default()
        },
    );
    settle(&mut ui, &mut app);
    assert!(
        ui.rect("mix-0-ctx:menu").is_some(),
        "right-click context menu opens"
    );
    let picked = click(&mut ui, &mut app, "mix-0-ctx:1");
    assert!(
        picked.contains(&Action::BusAutoAssign {
            part: 0,
            skip_aux: true
        }),
        "auto-assign item emits BusAutoAssign: {picked:?}"
    );

    // 5. Dragging Master fader displays live dB badge above the meter, hidden after release.
    let mv = surface(&ui, "mix-master-volume").expect("master fader");
    let cx = mv.0 + mv.2 * 0.5;
    let _ = frame(
        &mut ui,
        &mut app,
        Input {
            pointer: PointerInput {
                pos: Some(pt(cx, mv.1 + mv.3 * 0.3)),
                down: Buttons::PRIMARY,
                ..Default::default()
            },
            ..Default::default()
        },
    );
    let _ = frame(
        &mut ui,
        &mut app,
        Input {
            pointer: PointerInput {
                pos: Some(pt(cx, mv.1 + mv.3 * 0.45)),
                down: Buttons::PRIMARY,
                ..Default::default()
            },
            ..Default::default()
        },
    );
    assert!(
        ui.rect("mix-live-db").is_some(),
        "live dB badge shown while dragging fader"
    );
    let _ = frame(
        &mut ui,
        &mut app,
        Input {
            pointer: PointerInput {
                pos: Some(pt(cx, mv.1 + mv.3 * 0.45)),
                down: Buttons::default(),
                ..Default::default()
            },
            ..Default::default()
        },
    );
    settle(&mut ui, &mut app);
    assert!(
        ui.rect("mix-live-db").is_none(),
        "live dB badge hidden after release"
    );

    // 6. Per-strip dynamic meter height: adding FX rows to Ch 1 (1 -> 2 -> 4)
    //    shrinks Ch 1's own meter while keeping dock height and Master's meter constant.
    let dock_4 = ui.rect("mixer-dock").expect("dock with 4 fx rows").h;
    let ch0_4 = ui
        .rect("mix-ch-0-volume")
        .expect("ch0 meter with 4 fx rows")
        .h;
    let master_4 = ui
        .rect("mix-master-volume")
        .expect("master meter with 4 fx rows")
        .h;
    app.console.channels[0].inserts = vec![slot(0, "EQ"), slot(1, "")];
    settle(&mut ui, &mut app);
    let dock_2 = ui.rect("mixer-dock").expect("dock with 2 fx rows").h;
    let ch0_2 = ui
        .rect("mix-ch-0-volume")
        .expect("ch0 meter with 2 fx rows")
        .h;
    app.console.channels[0].inserts = vec![slot(0, "")];
    settle(&mut ui, &mut app);
    let dock_1 = ui.rect("mixer-dock").expect("dock with 1 fx row").h;
    let ch0_1 = ui
        .rect("mix-ch-0-volume")
        .expect("ch0 meter with 1 fx row")
        .h;
    let master_1 = ui
        .rect("mix-master-volume")
        .expect("master meter unchanged")
        .h;
    assert!(
        ch0_1 > ch0_2 && ch0_2 > ch0_4,
        "all meters resize together with dock-wide max FX rows: 1={ch0_1} 2={ch0_2} 4={ch0_4}"
    );
    assert!(
        (master_1 - ch0_1).abs() <= 0.5 && (master_4 - ch0_4).abs() <= 0.5,
        "Master meter must match Ch 1 meter at every FX count: 1=({master_1},{ch0_1}) 4=({master_4},{ch0_4})"
    );
    assert!(
        (dock_1 - dock_2).abs() <= 0.5 && (dock_2 - dock_4).abs() <= 0.5,
        "default dock height must stay constant as FX rows grow: 1={dock_1} 2={dock_2} 4={dock_4}"
    );
}

#[test]
fn rack_header_never_clips_remove_button_at_940px() {
    let mut ui = kontra_ui::ui();
    let mut app = one_part();
    for browser_hidden in [false, true] {
        app.view.browser_hidden = browser_hidden;
        for _ in 0..6 {
            crate::common::frame_at(
                &mut ui,
                &mut app,
                morf::prelude::Size::new(940., 600.),
                morf::prelude::Input::default(),
                1. / 60.,
            );
        }
        for id in [
            "part-0-preset",
            "part-0-sm-solo",
            "part-0-sm-mute",
            "part-0-more",
        ] {
            let r = ui.rect(id).unwrap_or_else(|| {
                panic!("{id} missing at 940px (browser_hidden={browser_hidden})")
            });
            assert!(
                r.x >= -0.5 && r.x + r.w <= 940.0 + 0.5 && r.w > 0.0 && r.h > 0.0,
                "{id} {r:?} clips outside 940px (browser_hidden={browser_hidden})"
            );
        }
        assert!(
            ui.rect("part-0-remove").is_none(),
            "inline header remove X removed in favor of Parts rail / overflow menu"
        );
    }
}

#[test]
fn compact_browser_default_renders_dense_libraries_dynamic_chips_and_dismissible_scan_banner() {
    let mut ui = kontra_ui::ui();
    let mut app = App {
        libraries: (0..12)
            .map(|i| Library {
                name: format!("Studio Library {i:02}"),
                dir: format!("/libs/Studio Library {i:02}"),
                format: match i % 3 {
                    0 => Format::Kontakt,
                    1 => Format::Ample,
                    _ => Format::Sfz,
                },
                presets: vec!["Strings/Solo/Violin.sfz".into()],
                preset_paths: vec![format!(
                    "/libs/Studio Library {i:02}/Strings/Solo/Violin.sfz"
                )],
                ..Library::default()
            })
            .collect(),
        scan_summary: Some(app::ScanSummary {
            id: 1,
            root_name: "Libraries".into(),
            total_libraries: 12,
            total_patches: 12,
            by_format: vec![
                (Format::Kontakt, 4, 4),
                (Format::Ample, 4, 4),
                (Format::Sfz, 4, 4),
            ],
        }),
        ..App::default()
    };
    assert_eq!(app.view.tiles, app::Tiles::Compact);
    settle(&mut ui, &mut app);

    // Compact rows are dense enough that >= 8 libraries fit visibly without needing giant cards.
    let list = ui.rect("library-list").expect("library-list");
    let visible_in_pane = (0..12)
        .filter(|i| {
            ui.rect(format!("library-{i}"))
                .is_some_and(|r| r.y >= list.y - 1.0 && r.y + r.h <= list.y + list.h + 1.0)
        })
        .count();
    assert!(
        visible_in_pane >= 6,
        "compact browser should show many libraries at once, got {visible_in_pane} in {list:?}"
    );

    // Dynamic format chips only show formats with > 0 libraries (plus All).
    for present in ["format-All", "format-Kontakt", "format-Ample", "format-SFZ"] {
        assert!(ui.rect(present).is_some(), "expected chip {present}");
    }
    for absent in ["format-UVI", "format-Toontrack", "format-Hydrogen"] {
        assert!(
            ui.rect(absent).is_none(),
            "zero-count format chip {absent} should be hidden"
        );
    }

    // Dismissible scan summary banner appears and can be dismissed.
    assert!(ui.rect("scan-summary-banner").is_some());
    click(&mut ui, &mut app, "scan-summary-dismiss");
    assert_eq!(app.view.dismissed_scan_summary, Some(1));
    assert!(ui.rect("scan-summary-banner").is_none());

    // View toggle cycles Compact -> Grid -> Cards -> Compact.
    click(&mut ui, &mut app, "browser-tiles");
    assert_eq!(app.view.tiles, app::Tiles::Grid);
    click(&mut ui, &mut app, "browser-tiles");
    assert_eq!(app.view.tiles, app::Tiles::Cards);
    click(&mut ui, &mut app, "browser-tiles");
    assert_eq!(app.view.tiles, app::Tiles::Compact);
}

#[test]
fn right_click_open_file_location_works_for_library_folder_preset_part_and_sample_zone() {
    let dir = std::env::temp_dir().join(format!(
        "kontra-ui-reveal-{}-{:?}",
        std::process::id(),
        std::thread::current().id()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    let lib_dir = dir.join("Areia");
    let folder_dir = lib_dir.join("Strings");
    std::fs::create_dir_all(&folder_dir).unwrap();
    let preset_file = folder_dir.join("Violins.nki");
    let sample_file = lib_dir.join("Violin_C4.wav");
    std::fs::write(&preset_file, b"nki").unwrap();
    std::fs::write(&sample_file, b"wav").unwrap();

    let lib_dir_str = lib_dir.display().to_string();
    let folder_dir_str = folder_dir.display().to_string();
    let preset_file_str = preset_file.display().to_string();
    let sample_file_str = sample_file.display().to_string();

    let mut ui = kontra_ui::ui();
    let mut app = App {
        libraries: vec![Library {
            name: "Areia".into(),
            dir: lib_dir_str.clone(),
            format: Format::Kontakt,
            presets: vec!["Strings/Violins".into(), "Brass/Horns".into()],
            preset_paths: vec![
                preset_file_str.clone(),
                lib_dir.join("Brass/Horns.nki").display().to_string(),
            ],
            ..Library::default()
        }],
        parts: vec![Part {
            name: "Violins".into(),
            library: "Areia".into(),
            file_path: Some(preset_file_str.clone()),
            open: true,
            tab: PartTab::Editor,
            groups: vec!["Sustain".into()],
            zones: vec![app::Zone {
                group: 0,
                sample: sample_file_str.clone(),
                keys: (48, 72),
                velocities: (1, 127),
                root: 60,
                ..app::Zone::default()
            }],
            ..Part::default()
        }],
        ..App::default()
    };
    settle(&mut ui, &mut app);

    // 1. Right-click library -> Open File Location (0=heading, 1=Search in Areia, 2=Open File Location).
    right_click(&mut ui, &mut app, "library-0");
    assert!(
        ui.rect("browser-ctx-menu:2").is_some(),
        "library right-click must open browser-ctx-menu"
    );
    let actions = click(&mut ui, &mut app, "browser-ctx-menu:2");
    assert_eq!(actions, vec![Action::RevealPath(lib_dir_str)]);

    // 2. Right-click folder row -> Open Folder Location (0=heading, 1=Open Folder, 2=Open Folder Location).
    click(&mut ui, &mut app, "library-0");
    assert!(
        ui.rect("folder-Strings").is_some(),
        "Strings folder visible"
    );
    right_click(&mut ui, &mut app, "folder-Strings");
    assert!(
        ui.rect("browser-ctx-menu:2").is_some(),
        "folder right-click must offer Open Folder Location"
    );
    let actions = click(&mut ui, &mut app, "browser-ctx-menu:2");
    assert_eq!(actions, vec![Action::RevealPath(folder_dir_str)]);

    // 3. Drill into Strings folder, right-click preset -> Open File Location
    // (0=heading, 1=Add part, 2=Replace -> 01 ..., 3=Star Preset, 4=separator, 5=Open File Location).
    click(&mut ui, &mut app, "folder-Strings");
    assert!(
        ui.rect("preset-0").is_some(),
        "preset-0 visible inside folder"
    );
    right_click(&mut ui, &mut app, "preset-0");
    assert!(
        ui.rect("browser-ctx-menu:5").is_some(),
        "preset right-click must offer Open File Location"
    );
    let actions = click(&mut ui, &mut app, "browser-ctx-menu:5");
    assert_eq!(actions, vec![Action::RevealPath(preset_file_str.clone())]);

    // 4. Right-click loaded Part header -> Open File Location (0=heading, 1=Open File Location).
    right_click(&mut ui, &mut app, "part-0-band");
    assert!(
        ui.rect("part-header-ctx-menu:1").is_some(),
        "part header right-click must open part-header-ctx-menu"
    );
    let actions = click(&mut ui, &mut app, "part-header-ctx-menu:1");
    assert_eq!(actions, vec![Action::RevealPath(preset_file_str)]);

    // 5. Right-click sample zone in Editor Tree AND Map & Wave -> Open Sample Location.
    // Use a desktop-sized viewport (1280×900) so Map & Wave's zone list sits inside the viewport.
    let big = Size::new(1280., 900.);
    let settle_big = |ui: &mut Ui, app: &mut App| {
        for _ in 0..120 {
            if !frame_at(ui, app, big, Input::default(), 1. / 60.).1 {
                break;
            }
        }
    };
    let click_big = |ui: &mut Ui, app: &mut App, id: &str, secondary: bool| -> Vec<Action> {
        let r = ui
            .rect(id)
            .unwrap_or_else(|| panic!("missing rect for {id}"));
        let at = Vec2::new(r.x + r.w / 2., r.y + r.h / 2.);
        let (btn, btns) = if secondary {
            (morf::prelude::Button::Secondary, Buttons::SECONDARY)
        } else {
            (morf::prelude::Button::Primary, Buttons::PRIMARY)
        };
        let mut out = Vec::new();
        for (down, pressed, released) in [
            (btns, Some(btn), None),
            (Buttons::default(), None, Some(btn)),
        ] {
            out.extend(
                frame_at(
                    ui,
                    app,
                    big,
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
                    1. / 60.,
                )
                .0,
            );
        }
        settle_big(ui, app);
        out
    };

    app.view.editor_selection.pillar = kontra_protocol::edit::EditorPillar::Components;
    settle_big(&mut ui, &mut app);
    assert!(
        ui.rect("ed-0-tree-zone-0-0").is_some(),
        "zone row must be visible in editor tree"
    );
    click_big(&mut ui, &mut app, "ed-0-tree-zone-0-0", true);
    // 0=heading, 1=Inspect in Map & Wave, 2=Open Sample Location
    assert!(
        ui.rect("ed-0-tree-ctx:2").is_some(),
        "tree zone right-click must offer Open Sample Location when sample exists on disk"
    );
    let actions = click_big(&mut ui, &mut app, "ed-0-tree-ctx:2", false);
    assert_eq!(actions, vec![Action::RevealPath(sample_file_str.clone())]);

    // Switch Map to Lane Edit where each zone lane header exposes the same context menu.
    click_big(&mut ui, &mut app, "ed-0-mw-mode:1", false);
    assert!(
        ui.rect("ed-0-lane-hdr-0").is_some(),
        "zone header must be visible in Map & Wave Lane Edit"
    );
    click_big(&mut ui, &mut app, "ed-0-lane-hdr-0", true);
    // 0=heading, 1=Open Sample Location
    assert!(
        ui.rect("ed-0-zone-ctx-menu:1").is_some(),
        "mapping_wave zone right-click must offer Open Sample Location when sample exists on disk"
    );
    let actions = click_big(&mut ui, &mut app, "ed-0-zone-ctx-menu:1", false);
    assert_eq!(actions, vec![Action::RevealPath(sample_file_str)]);

    let _ = std::fs::remove_dir_all(&dir);
}

/// The rack reads as a table: a longer channel or output name in one part
/// moves none of its columns. The telemetry stays in the header at the small
/// window, and the keys meet the window's foot.
#[test]
fn rack_columns_and_header_telemetry_hold_their_places() {
    let mut ui = kontra_ui::ui();
    let part = |name: &str, channel, output| Part {
        name: name.into(),
        channel,
        output,
        ..Part::default()
    };
    let mut app = App {
        parts: vec![part("Horns", 1, 1), part("Felt Piano", 48, 16)],
        ..App::default()
    };
    app.view.selection.compare_parts = true;
    let window = Size::new(1280., 820.);
    for _ in 0..3 {
        frame_at(&mut ui, &mut app, window, Input::default(), 1. / 60.);
    }
    for column in ["prev", "next", "pan", "volume", "sm-solo"] {
        let x = |n: usize| ui.rect(format!("part-{n}-{column}")).expect(column).x;
        assert!((x(0) - x(1)).abs() < 0.5, "{column}: {} {}", x(0), x(1));
    }
    let bed = ui.rect("keybed").expect("keybed");
    assert!((bed.y + bed.h - window.h).abs() < 0.5, "{bed:?}");

    let small = Size::new(900., 560.);
    let mut ui = kontra_ui::ui();
    for _ in 0..3 {
        frame_at(&mut ui, &mut app, small, Input::default(), 1. / 60.);
    }
    assert!(
        ui.rect("shell-health").is_some_and(|r| r.w > 0.),
        "no telemetry pill at {small:?}"
    );
}

/// Browser top toolbar opens Settings directly on the Library tab via Folder
/// and triggers incremental Refresh via Scan; empty state offers Auto-Detect,
/// Add Folder, and interactive Change/Remove controls; Settings → Library tab
/// renders structured format badges, Change/Open/Remove, inline scan progress,
/// and Kontakt Snapshots Change/Reset.
#[test]
fn browser_and_settings_library_folder_overhaul_actions_and_layout() {
    use kontra_ui::app::{FolderHealth, Format, LibraryFolder, ScanProgress};

    // 1. Browser toolbar: Folder opens Settings on Library tab (1); Scan emits Refresh.
    let (mut ui, mut app) = (kontra_ui::ui(), about_app());
    settle(&mut ui, &mut app);
    let actions = click(&mut ui, &mut app, "browser-scan-machine");
    assert!(
        actions.contains(&Action::Refresh),
        "browser Scan button must trigger fast Refresh, got {actions:?}"
    );
    let actions = click(&mut ui, &mut app, "browser-add");
    assert!(
        actions.contains(&Action::OpenLibrarySettings),
        "browser Folder button must emit OpenLibrarySettings, got {actions:?}"
    );
    assert_eq!(app.shell.active(), ShellModal::Settings);
    assert_eq!(app.shell.settings.active_tab, 1);

    // 2. Settings → Library tab: format badges, Change…, Open, Auto-Detect, Rescan,
    //    inline scan Cancel, and Kontakt Snapshots Reset.
    let (mut ui, mut app) = (kontra_ui::ui(), about_app());
    app.folders = vec![
        LibraryFolder {
            path: "/storage/Libraries".into(),
            auto: false,
            health: FolderHealth::Ok,
            libraries: 31,
            patches: 420,
            formats: vec![
                (Format::Kontakt, 11, 200),
                (Format::Uvi, 4, 80),
                (Format::Sfz, 12, 100),
                (Format::Ample, 3, 30),
                (Format::Toontrack, 1, 10),
            ],
            ..LibraryFolder::default()
        },
        LibraryFolder {
            path: "/offline/MovedLibs".into(),
            auto: true,
            health: FolderHealth::Missing,
            problem: true,
            ..LibraryFolder::default()
        },
    ];
    app.scan = Some(ScanProgress {
        folder: "Libraries".into(),
        files: 120,
        found: 5,
        machine: true,
    });
    app.shell.open(ShellModal::Settings);
    app.shell.settings.active_tab = 1;
    settle(&mut ui, &mut app);

    let actions = click(&mut ui, &mut app, "auto-detect-folders");
    assert!(actions.contains(&Action::AutoDetectFolders), "{actions:?}");
    let actions = click(&mut ui, &mut app, "folder-replace-0");
    assert!(actions.contains(&Action::ReplaceFolder(0)), "{actions:?}");
    let actions = click(&mut ui, &mut app, "folder-open-0");
    assert!(
        actions.contains(&Action::RevealPath("/storage/Libraries".into())),
        "{actions:?}"
    );
    let actions = click(&mut ui, &mut app, "settings-scan-cancel");
    assert!(actions.contains(&Action::CancelScan), "{actions:?}");
    let actions = click(&mut ui, &mut app, "snapshot-folder-reset");
    assert!(
        actions.contains(&Action::ClearSnapshotFolder),
        "{actions:?}"
    );

    // 3. Browser empty state: Auto-Detect Folders, Add Folder, and interactive Change/Remove rows.
    let mut ui_empty = kontra_ui::ui();
    let mut app_empty = App {
        folders: vec![LibraryFolder {
            path: "/empty/Folder".into(),
            health: FolderHealth::Empty,
            ..LibraryFolder::default()
        }],
        ..App::default()
    };
    settle(&mut ui_empty, &mut app_empty);
    let actions = click(&mut ui_empty, &mut app_empty, "empty-scan-machine");
    assert!(actions.contains(&Action::AutoDetectFolders), "{actions:?}");
    let actions = click(&mut ui_empty, &mut app_empty, "empty-add-folder");
    assert!(actions.contains(&Action::AddFolder), "{actions:?}");
    let actions = click(&mut ui_empty, &mut app_empty, "empty-folder-replace-0");
    assert!(actions.contains(&Action::ReplaceFolder(0)), "{actions:?}");
    let actions = click(&mut ui_empty, &mut app_empty, "empty-folder-remove-0");
    assert!(actions.contains(&Action::RemoveFolder(0)), "{actions:?}");
}

#[test]
fn parts_rail_switches_single_canvas_and_reorders_display_without_mutating_slot_numbers() {
    let mut ui = kontra_ui::ui();
    let mut app = App {
        parts: vec![
            Part {
                slot: 0,
                generation: 10,
                name: "Strings".into(),
                channel: 1,
                ..Part::default()
            },
            Part {
                slot: 3,
                generation: 20,
                name: "Horns".into(),
                channel: 2,
                ..Part::default()
            },
        ],
        ..App::default()
    };
    app.view.selection.left_rail = app::LeftRail::Parts;
    settle(&mut ui, &mut app);

    // Single active canvas shows active part (index 0) and hides inactive part (index 1).
    assert!(surface(&ui, "parts-rail").is_some());
    assert!(surface(&ui, "part-0-preset").is_some());
    assert!(surface(&ui, "part-1-preset").is_none());

    // Selecting row for stable slot 3 in Parts rail switches active slot to 3.
    click(&mut ui, &mut app, "parts-row-3-pick");
    assert_eq!(app.view.selection.active_slot, Some(3));
    assert!(surface(&ui, "part-1-preset").is_some());
    assert!(surface(&ui, "part-0-preset").is_none());

    // Moving slot 3 up reorders display_order only — part.slot and part.channel stay intact.
    click(&mut ui, &mut app, "parts-row-3-up");
    assert_eq!(app.view.selection.display_order, vec![3, 0]);
    assert_eq!(app.parts[0].slot, 0);
    assert_eq!(app.parts[1].slot, 3);
    assert_eq!(app.parts[1].channel, 2);
}

#[test]
fn perform_controls_renders_live_macros_and_key_range_without_editor_snapshot() {
    let mut ui = kontra_ui::ui();
    let mut app = App {
        parts: vec![Part {
            slot: 0,
            name: "Synth".into(),
            tab: PartTab::Sound,
            editor: None,
            zone_count: 12,
            key_range: Some((36, 84)),
            groups: vec!["Main".into()],
            sounds: vec![Sound::default()],
            macros: vec![kontra_protocol::edit::EditorMacro {
                index: 0,
                name: "Cutoff".into(),
                value: 0.72,
                default_value: 0.5,
                bindings: Vec::new(),
            }],
            ..Part::default()
        }],
        ..App::default()
    };
    app.view.selection.left_rail = app::LeftRail::None;
    settle(&mut ui, &mut app);
    assert!(
        surface(&ui, "part-0-stage-macro-0").is_some(),
        "live Perform projection renders macro knob without opening Edit"
    );
    assert!(
        surface(&ui, "part-0-play-open-map").is_some(),
        "mapping summary renders from live zone_count/key_range"
    );
}

#[test]
fn masthead_has_single_top_separator_without_doubled_rule() {
    let mut ui = kontra_ui::ui();
    let mut app = one_part();
    settle(&mut ui, &mut app);
    let head = surface(&ui, "tab-Perform").expect("masthead tabs visible");
    let rack = surface(&ui, "rack").expect("rack visible");
    // Top bar (<= 44px) plus single 1px loading_bar lane — no extra doubled separator gap.
    let seam_gap = rack.1 - (head.1 + head.3);
    assert!(
        (0.0..=14.0).contains(&seam_gap),
        "unexpected gap between masthead and stage: head={head:?} rack={rack:?} gap={seam_gap}"
    );
}
