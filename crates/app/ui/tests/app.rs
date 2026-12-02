//! The editor driven by the pointer, headless: a click drills into a
//! library, a click on a preset asks to load it, a menu pick lands, and
//! once motion settles the editor asks for no more frames.

use kontra_ui::app::{
    self, Action, App, Envelope, Face, Format, Library, Param, Part, PartTab, Sound,
};
use morf::prelude::{Buttons, Input, Key, KeyPress, Mods, Point, PointerInput, Size, Ui};

mod common;
use common::{about_app, click, clicks, frame, settle};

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
    settle(&mut ui, &mut app);
    click(&mut ui, &mut app, "part-0-channel");
    assert_eq!(app.view.menu.as_deref(), Some("part-0-channel"));
    assert_eq!(
        click(&mut ui, &mut app, "part-0-channel/list/0"),
        vec![Action::Channel(0, 0)],
        "the first cell is every channel"
    );
    assert_eq!(app.view.menu, None, "a pick closes the menu");
    click(&mut ui, &mut app, "part-0-output");
    assert_eq!(
        click(&mut ui, &mut app, "part-0-output/list/2"),
        vec![Action::Output(0, 2)]
    );
    click(&mut ui, &mut app, "mixer");
    assert!(
        app.view.mixer_open,
        "the header button opens the docked mixer"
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
fn a_dragged_envelope_handle_sets_every_group() {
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
    let mut app = App {
        parts: vec![Part {
            name: "Violins".into(),
            groups: vec!["Long".into(), "Short".into()],
            sounds: vec![sound.clone(), sound],
            open: true,
            tab: PartTab::Sound,
            ..Part::default()
        }],
        ..App::default()
    };
    settle(&mut ui, &mut app);
    let f = ui
        .scene()
        .and_then(|s| s.surface("part-0-envelope"))
        .map(|s| s.frame);
    assert!(f.is_some(), "the envelope graph is on screen");
    let Some(f) = f else { return };
    // The decay handle: 0.6 s of a 1.25 s span, at the sustain; the graph
    // is inset by 8 points.
    let (w, h) = (f.size.width - 16., f.size.height - 16.);
    let at = |x: f64, y: f64| Point::new(f.x + 8. + x * w, f.y + 8. + (1. - y) * h);
    let press = |pos, buttons| Input {
        pointer: PointerInput {
            pos: Some(pos),
            buttons,
            ..Default::default()
        },
        ..Default::default()
    };
    let start = at(0.6 / 1.25, 0.5);
    let mut out = Vec::new();
    for (pos, b) in [
        (start, Buttons::PRIMARY),
        (at(0.8 / 1.25, 0.25), Buttons::PRIMARY),
        (at(0.8 / 1.25, 0.25), Buttons::PRIMARY),
        (at(0.8 / 1.25, 0.25), Buttons::default()),
    ] {
        out.extend(frame(&mut ui, &mut app, press(pos, b)).0);
    }
    out.extend(settle(&mut ui, &mut app));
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
    let r = app::view(&mut ui, &mut app);
    let laid = ui.frame(
        r.el,
        Some(Size::new(900., 900.)),
        Input::default(),
        1. / 60.,
    );
    assert!(laid.is_ok(), "{:?}", laid.err());
    for n in 0..2 {
        let id = kontra_ui::input::surface(n, 0);
        assert!(ui.scene().and_then(|s| s.surface(&id)).is_some(), "{id}");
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
        let r = app::view(&mut ui, &mut app);
        let laid = ui.frame(r.el, Some(window), Input::default(), 1. / 60.);
        assert!(laid.is_ok(), "{:?}", laid.err());
    }
    assert!((app.width - window.width).abs() < 0.5, "{}", app.width);
    let bed = ui.scene().and_then(|s| s.layout.frame("keybed"));
    assert!(bed.is_some(), "no keybed");
    let Some(bed) = bed else { return };
    let (x1, y1) = (bed.x + bed.size.width, bed.y + bed.size.height);
    assert!(bed.x >= 0. && x1 <= window.width + 0.5, "{bed:?}");
    assert!(bed.y >= 0. && y1 <= window.height + 0.5, "{bed:?}");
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
        let f = ui.scene().and_then(|s| s.surface(id)).map(|s| s.frame)?;
        Some(Point::new(
            f.x + f.size.width / 2.,
            f.y + f.size.height / 2.,
        ))
    };
    let (Some(a), Some(b)) = (centre(ui, from), centre(ui, to)) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    let steps = 8;
    for k in 0..=steps + 1 {
        let t = f64::from(k.min(steps)) / f64::from(steps);
        let at = Point::new(a.x + (b.x - a.x) * t, a.y + (b.y - a.y) * t);
        let buttons = if k <= steps {
            Buttons::PRIMARY
        } else {
            Buttons::default()
        };
        let pointer = PointerInput {
            pos: Some(at),
            buttons,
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

/// The edge between the libraries and the presets drags: down gives the
/// libraries more of the browser's height, and the view keeps the share.
#[test]
fn the_browser_split_drags_and_keeps_its_share() {
    let mut ui = kontra_ui::ui();
    let mut app = App::default();
    // The first frame has no column to share out; the second fits it.
    settle(&mut ui, &mut app);
    settle(&mut ui, &mut app);
    let at = (ui.scene())
        .and_then(|s| s.surface("browser-split"))
        .map(|s| s.frame);
    assert!(at.is_some(), "the browser has a split edge");
    let Some(f) = at else { return };
    // At rest the libraries hold only what they need: the drag starts there.
    let column = (ui.scene())
        .and_then(|s| s.surface("browser-column"))
        .map(|s| s.frame);
    let Some(column) = column else { return };
    let start = (f.y - column.y) / column.size.height;
    let (x, y) = (f.x + f.size.width / 2., f.y + f.size.height / 2.);
    for k in 0..=10 {
        let pointer = PointerInput {
            pos: Some(Point::new(x, y + f64::from(k.min(9)) * 10.)),
            buttons: if k < 10 {
                Buttons::PRIMARY
            } else {
                Buttons::default()
            },
            ..Default::default()
        };
        let input = Input {
            pointer,
            ..Default::default()
        };
        frame(&mut ui, &mut app, input);
    }
    let moved = 90. / column.size.height;
    assert!(
        (app.view.split - (start + moved).min(0.7)).abs() < 0.02,
        "dragged down from {start}: {}",
        app.view.split
    );
    assert!(
        app.view.split <= 0.7,
        "held to v2's bound: {}",
        app.view.split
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
    assert_eq!(
        clicks(&mut ui, &mut app, "preset-1", 2),
        vec![load(1, Some(0))]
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
    ui.focus("preset-search");
    key(&mut ui, &mut app, Key::Down);
    key(&mut ui, &mut app, Key::Down);
    assert_eq!(app.view.picked, Some((0, 1)));
    let load = Action::Load {
        library: 0,
        preset: 1,
        into: None,
    };
    assert_eq!(key(&mut ui, &mut app, Key::Enter), vec![load]);
    let text = "stac".to_owned();
    let (_, _) = frame(
        &mut ui,
        &mut app,
        Input {
            text,
            ..Default::default()
        },
    );
    settle(&mut ui, &mut app);
    assert_eq!(app.view.preset_search, "stac");
    key(&mut ui, &mut app, Key::Escape);
    assert_eq!(app.view.preset_search, "");
}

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
            changelog: include_str!("../../../../CHANGELOG.md"),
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
        ("Settings", app::Sheet::Settings),
        ("About", app::Sheet::About),
    ] {
        app.view.sheet = Some(sheet);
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
    app.view.sheet = None;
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
    let card_surface = ui.scene().and_then(|s| s.surface("library-0")).cloned();
    assert!(card_surface.is_some(), "protected library card is rendered");
    let card_frame = card_surface.as_ref().map(|s| s.frame);
    if let Some(f) = card_frame {
        let hover = PointerInput {
            pos: Some(Point::new(
                f.x + f.size.width / 2.,
                f.y + f.size.height / 2.,
            )),
            ..Default::default()
        };
        let mut tip = None;
        for _ in 0..3 {
            let r = app::view(&mut ui, &mut app);
            let res = ui.frame(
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
        ui.scene()
            .and_then(|s| s.surface("library-protection-badge"))
            .is_some(),
        "selected protected library banner should show lock badge"
    );
    assert!(
        ui.scene()
            .and_then(|s| s.surface("library-protection-notice"))
            .is_some(),
        "empty protected library should show protection notice instead of generic empty text"
    );

    // Both Grid and Cards browser layouts pass MORF audit cleanly with protected libraries.
    for tiles in [app::Tiles::Grid, app::Tiles::Cards] {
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
    let scene = ui.scene().expect("resolved scene");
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
    assert!(ui.scene().and_then(|s| s.surface("library-0")).is_some());
    assert!(ui.scene().and_then(|s| s.surface("library-1")).is_some());
    assert!(ui.scene().and_then(|s| s.surface("library-2")).is_some());
    assert!(ui.scene().and_then(|s| s.surface("format-All")).is_some());

    // The format pills stay inside the sidebar, wrapping if they must.
    let scene = ui.scene().expect("scene");
    let edge = kontra_ui::theme::SIDEBAR;
    for id in ["format-All", "format-Kontakt", "format-Falcon / UVI"] {
        let f = scene.surface(id).expect(id).frame;
        assert!(
            f.x >= 0. && f.x + f.size.width <= edge + 1.,
            "{id} {f:?} past {edge}"
        );
    }

    // A format tab separates: only Kontakt libraries remain.
    click(&mut ui, &mut app, "format-Kontakt");
    assert_eq!(app.view.library_view, app::LibraryView::Separated);
    assert!(ui.scene().and_then(|s| s.surface("library-0")).is_some());
    assert!(ui.scene().and_then(|s| s.surface("library-1")).is_none());

    // Switch to Falcon / UVI tab.
    click(&mut ui, &mut app, "format-Falcon / UVI");
    assert_eq!(app.view.format, Format::Uvi);
    assert!(ui.scene().and_then(|s| s.surface("library-0")).is_none());
    assert!(ui.scene().and_then(|s| s.surface("library-1")).is_some());
    assert!(ui.scene().and_then(|s| s.surface("library-2")).is_some());

    // "All" unifies again.
    click(&mut ui, &mut app, "format-All");
    assert_eq!(app.view.library_view, app::LibraryView::Unified);
    assert!(ui.scene().and_then(|s| s.surface("library-0")).is_some());
    assert!(ui.scene().and_then(|s| s.surface("library-1")).is_some());

    // Sort and filter live in one funnel menu: "Sort by" then "Show".
    click(&mut ui, &mut app, "filter");
    click(&mut ui, &mut app, "filter/0/1");
    assert_eq!(app.view.sort, app::LibrarySort::NameDesc);
    // It stays open across picks: the filter section is still there.
    click(&mut ui, &mut app, "filter/1/1");
    assert_eq!(app.view.library_filter, app::LibraryFilter::Playable);
    app.view.sort = app::LibrarySort::NameAsc;
    app.view.menu = None;
    settle(&mut ui, &mut app);
    // Playable excludes locked/empty libraries.
    assert!(ui.scene().and_then(|s| s.surface("library-0")).is_some());
    assert!(ui.scene().and_then(|s| s.surface("library-1")).is_some());
    assert!(ui.scene().and_then(|s| s.surface("library-2")).is_none());

    // Attribute filter: HasSnapshots keeps only libraries with snapshots/recalls.
    app.view.library_filter = app::LibraryFilter::HasSnapshots;
    settle(&mut ui, &mut app);
    assert!(ui.scene().and_then(|s| s.surface("library-0")).is_some());
    assert!(ui.scene().and_then(|s| s.surface("library-1")).is_none());

    // Audit both Unified and Separated views cleanly.
    app.view.library_filter = app::LibraryFilter::All;
    for lv in [app::LibraryView::Unified, app::LibraryView::Separated] {
        app.view.library_view = lv;
        let findings = morf::audit::audit(
            &mut ui,
            [Size::new(900., 600.), Size::new(1180., 780.)],
            |ui| app::view(ui, &mut app).el,
        );
        assert!(
            findings.is_empty(),
            "{lv:?} audit findings:\n{}",
            findings
                .iter()
                .map(ToString::to_string)
                .collect::<Vec<_>>()
                .join("\n")
        );
    }
}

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
        .scene()
        .and_then(|s| s.surface("library-1"))
        .expect("library-1 resting")
        .frame
        .size;

    // Selecting library-1 pops it out slightly larger and casts a drop shadow
    // while keeping the preset header compact (no 88px picture banner).
    click(&mut ui, &mut app, "library-1");
    assert_eq!(app.view.library, Some(1));
    let scene = ui.scene().expect("scene after select");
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
        .scene()
        .and_then(|s| s.surface("library-2"))
        .expect("library-2")
        .frame;
    let hover = PointerInput {
        pos: Some(Point::new(
            target.x + target.size.width / 2.,
            target.y + target.size.height / 2.,
        )),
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
        .scene()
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
    assert!(ui.scene().and_then(|s| s.surface("recent-0")).is_none());
    assert!(ui.scene().and_then(|s| s.surface("recent-1")).is_some());

    // Inline clear button clears the search field and reveals both recent rows.
    click(&mut ui, &mut app, "search-clear");
    assert!(app.view.search.is_empty());
    assert!(ui.scene().and_then(|s| s.surface("recent-0")).is_some());
    assert!(ui.scene().and_then(|s| s.surface("recent-1")).is_some());
}

/// Pointer frames pressing `id` at `from` and releasing at `to`, each a
/// share (0..1, 0..1) of its frame; the actions they carried.
fn sweep(ui: &mut Ui, app: &mut App, id: &str, from: (f64, f64), to: (f64, f64)) -> Vec<Action> {
    // A missing target sweeps nothing, and the asserts after it say so.
    let Some(f) = ui.scene().and_then(|s| s.surface(id)).map(|s| s.frame) else {
        return Vec::new();
    };
    let at = |(x, y): (f64, f64)| Point::new(f.x + f.size.width * x, f.y + f.size.height * y);
    let mut out = Vec::new();
    let steps = 8;
    for k in 0..=steps + 1 {
        let t = f64::from(k.min(steps)) / f64::from(steps);
        let p = (from.0 + (to.0 - from.0) * t, from.1 + (to.1 - from.1) * t);
        let buttons = if k <= steps {
            Buttons::PRIMARY
        } else {
            Buttons::default()
        };
        let pointer = PointerInput {
            pos: Some(at(p)),
            buttons,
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

/// The classic controls are on screen, pass MORF's audit at both sizes, and
/// each drives what it drove: master gain, pan, pitch bend and CC 1.
#[test]
fn the_classic_controls_are_back_and_drive_their_params() {
    let sizes = [Size::new(1180., 780.), Size::new(1475., 975.)];
    let mut ui = kontra_ui::ui();
    let mut app = one_part();
    let findings = morf::audit::audit(&mut ui, sizes, |ui| app::view(ui, &mut app).el);
    assert!(findings.is_empty(), "{findings:?}");
    settle(&mut ui, &mut app);
    let scene = ui.scene().unwrap();
    for id in ["master", "pitch", "modulation", "part-0-pan"] {
        assert!(scene.surface(id).is_some(), "{id} is on screen");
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
        (app.master - kontra_ui::kit::WEDGE_TOP_DB).abs() < 0.05,
        "{}",
        app.master
    );

    // Pan: a drag left pans left.
    let out = sweep(&mut ui, &mut app, "part-0-pan", (0.5, 0.5), (0.1, 0.5));
    assert!(
        out.iter()
            .any(|a| matches!(a, Action::Pan(0, p) if *p < -0.5)),
        "{out:?}"
    );

    // Pitch: up bends up, and the release springs it back to 0.
    let out = sweep(&mut ui, &mut app, "pitch", (0.5, 0.5), (0.5, 0.1));
    assert!(
        out.iter()
            .any(|a| matches!(a, Action::Pitch(p) if *p > 0.5)),
        "{out:?}"
    );
    assert!(
        matches!(out.iter().rev().find(|a| matches!(a, Action::Pitch(_))), Some(Action::Pitch(p)) if *p == 0.)
    );

    // Mod wheel: up raises CC 1, and it stays.
    let out = sweep(&mut ui, &mut app, "modulation", (0.5, 0.9), (0.5, 0.1));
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
    let r = app::view(&mut ui, &mut app);
    let f = ui
        .frame(
            r.el,
            Some(Size::new(900., 600.)),
            Input::default(),
            1. / 60.,
        )
        .expect("the moved controls render");
    assert!(!f.animating, "a moved value animates nothing");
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
    app.master = kontra_ui::kit::wedge_db(0.524);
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
    let f = ui.scene().unwrap().surface("master").unwrap().frame;
    let pos = Some(Point::new(
        f.x + f.size.width * 0.2,
        f.y + f.size.height * 0.5,
    ));
    let press = |down: bool| Input {
        pointer: PointerInput {
            pos,
            buttons: if down {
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
    use kontra_ui::kit::{wedge_at, wedge_db, wedge_text};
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
    assert!(ui.scene().and_then(|s| s.surface("report-0")).is_some());
    assert!(
        ui.scene().and_then(|s| s.surface("report-1")).is_none(),
        "Latent diagnostic must be hidden before Developer toggle is enabled"
    );
    assert!(!app.view.report_developer);

    // Clicking the Developer toggle reveals report-1.
    click(&mut ui, &mut app, "report-developer");
    assert!(app.view.report_developer);
    assert!(ui.scene().and_then(|s| s.surface("report-0")).is_some());
    assert!(
        ui.scene().and_then(|s| s.surface("report-1")).is_some(),
        "Latent diagnostic must appear when Developer toggle is enabled"
    );

    // Passes MORF audit with Developer mode on.
    let findings = morf::audit::audit(&mut ui, [Size::new(1180., 780.)], |ui| {
        app::view(ui, &mut app).el
    });
    assert!(
        findings.is_empty(),
        "Report developer mode audit findings:\n{}",
        findings
            .iter()
            .map(ToString::to_string)
            .collect::<Vec<_>>()
            .join("\n")
    );
}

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
    app.view.sheet = Some(app::Sheet::Settings);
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
            ui.scene()
                .and_then(|s| s.surface(&format!("{id}-popup")))
                .is_some()
                || ui
                    .scene()
                    .and_then(|s| s.surface(&format!("{id}/list")))
                    .is_some(),
            "{id} opened"
        );
        click(&mut ui, &mut app, id);
        settle(&mut ui, &mut app);
    }
    app.view.sheet = Some(app::Sheet::About);
    settle(&mut ui, &mut app);
    for id in [
        "about-version",
        "about-revision",
        "about-built",
        "about-target",
        "about-formats",
        "about-changelog",
    ] {
        assert!(
            ui.scene().and_then(|s| s.surface(id)).is_some(),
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
    app.view.sheet = Some(app::Sheet::Settings);
    let mut ui = kontra_ui::ui();
    settle(&mut ui, &mut app);
    let scene = ui.scene().expect("scene");
    let frame = |id: &str| scene.surface(id).map(|s| s.frame).expect(id);
    let sheet = frame("sheet");
    let view = frame("settings-scroll");
    assert!(
        view.y + view.size.height <= sheet.y + sheet.size.height + 0.5
            && view.x + view.size.width <= sheet.x + sheet.size.width + 0.5,
        "settings {view:?} spills out of the sheet {sheet:?}"
    );
    let rows: Vec<_> = (0..app.folders.len())
        .map(|n| frame(&format!("folder-{n}")))
        .collect();
    for (n, r) in rows.iter().enumerate() {
        assert!(
            r.x >= view.x - 0.5 && r.x + r.size.width <= view.x + view.size.width + 0.5,
            "folder-{n} {r:?} past the sheet's sides {view:?}"
        );
        if let Some(next) = rows.get(n + 1) {
            assert!(
                r.y + r.size.height <= next.y + 0.5,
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
    let scene = ui.scene().expect("scene");
    let grid_top = (0..2)
        .filter_map(|n| scene.surface(&format!("library-{n}")))
        .map(|s| s.frame.y)
        .fold(f64::INFINITY, f64::min);
    for id in ["format-All", "format-Kontakt", "format-Falcon / UVI"] {
        let f = scene.surface(id).expect(id).frame;
        assert!(
            f.y + f.size.height <= grid_top + 0.5,
            "{id} {f:?} runs under the first tile row at y {grid_top}"
        );
    }
    click(&mut ui, &mut app, "format-Falcon / UVI");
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
        ..App::default()
    };
    let mut at = |width: f64| {
        let mut ui = kontra_ui::ui();
        for n in 0..240 {
            let r = app::view(&mut ui, &mut app);
            let f = ui.frame(
                r.el,
                Some(Size::new(width, 780.)),
                Input::default(),
                1. / 60.,
            );
            // The first frame lays out; the next reflows to its width.
            if n > 0 && !f.is_ok_and(|f| f.animating) {
                break;
            }
        }
        let scene = ui.scene().expect("scene");
        let frame = |id: &str| scene.surface(id).map(|s| s.frame).expect(id);
        let per_row = (0..8)
            .take_while(|n| frame(&format!("library-{n}")).y == frame("library-0").y)
            .count();
        (
            frame("tab-Rack").size.height,
            frame("browser-column").size.width,
            per_row,
        )
    };
    let (text, browser, per_row) = at(1180.);
    let (text2, browser2, per_row2) = at(2360.);
    assert!((text - text2).abs() < 0.5, "tab text {text} → {text2}");
    assert!(browser2 > browser + 100., "browser {browser} → {browser2}");
    assert!(per_row2 > per_row, "tiles per row {per_row} → {per_row2}");
}

/// A surface's frame in the last layout, as (x, y, width, height).
fn surface(ui: &Ui, id: &str) -> Option<(f64, f64, f64, f64)> {
    let f = ui.scene()?.surface(id)?.frame;
    Some((f.x, f.y, f.size.width, f.size.height))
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
    assert!(surface(&ui, "preset-0").is_some());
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
    for tag in ["format-All", "format-Kontakt", "format-Falcon / UVI"] {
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
    assert!(surface(&ui, "tab-Rack").is_some());
    assert!(surface(&ui, "tab-Report").is_some());
    assert!(
        surface(&ui, "tab-Mixer").is_none(),
        "Mixer is no longer a tab"
    );
    assert!(
        surface(&ui, "mixer-dock").is_none(),
        "dock starts collapsed"
    );

    // Toggle open from the header.
    click(&mut ui, &mut app, "mixer");
    assert!(app.view.mixer_open);
    let rack = surface(&ui, "rack").expect("rack visible above dock");
    let dock = surface(&ui, "mixer-dock").expect("mixer dock visible");
    let keys = surface(&ui, "keyboard-bar").expect("keyboard visible below dock");
    let browser = surface(&ui, "browser-column").expect("browser column visible");
    assert!(
        rack.1 + rack.3 <= dock.1 + 1.,
        "rack {rack:?} sits above mixer dock {dock:?}"
    );
    assert!(
        dock.1 + dock.3 <= keys.1 + 1.,
        "mixer dock {dock:?} sits above keyboard {keys:?}"
    );
    assert!(
        dock.0 >= browser.0 + browser.2 - 1.,
        "mixer dock {dock:?} sits beside full-height browser {browser:?}"
    );
    let default_h = dock.3;
    assert!(default_h > 0., "content-derived dock height");

    // Master strip sits at the right end of the dock and binds the same master gain.
    let part1_vol = surface(&ui, "mix-1-volume").expect("part 1 fader visible");
    let master = surface(&ui, "mix-master").expect("master strip visible at right of dock");
    let master_vol = surface(&ui, "mix-master-volume").expect("master fader visible");
    assert!(
        master.0 >= part1_vol.0 + part1_vol.2,
        "master strip {master:?} sits to the right of part strips {part1_vol:?}"
    );
    assert!(
        (master_vol.1 - part1_vol.1).abs() < 2.,
        "master fader {master_vol:?} aligns vertically with part fader {part1_vol:?}"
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

    // Drag the top edge up to make the dock taller, then double-click to reset.
    let edge = surface(&ui, "mixer-edge").expect("mixer resize edge visible");
    let (x, y) = (edge.0 + edge.2 / 2., edge.1 + edge.3 / 2.);
    for k in 0..=6 {
        let pointer = PointerInput {
            pos: Some(Point::new(x, y - f64::from(k.min(5)) * 12.)),
            buttons: if k < 6 {
                Buttons::PRIMARY
            } else {
                Buttons::default()
            },
            ..Default::default()
        };
        frame(
            &mut ui,
            &mut app,
            Input {
                pointer,
                ..Default::default()
            },
        );
    }
    settle(&mut ui, &mut app);
    let grown = surface(&ui, "mixer-dock").expect("resized mixer dock");
    assert!(
        grown.3 > default_h + 30.,
        "dragging edge up grows dock: before={default_h} after={}",
        grown.3
    );

    // Double-click resets to content-derived height.
    clicks(&mut ui, &mut app, "mixer-edge", 2);
    assert_eq!(app.view.mixer_height, 0.);
    let reset = surface(&ui, "mixer-dock").expect("reset mixer dock");
    assert!(
        (reset.3 - default_h).abs() < 1.5,
        "double-click restores default height: before={default_h} reset={}",
        reset.3
    );

    // Header button closes the dock again.
    click(&mut ui, &mut app, "mixer");
    assert!(!app.view.mixer_open);
    assert!(surface(&ui, "mixer-dock").is_none());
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
        let y = vol.1 + vol.3 * (0.25 + 0.12 * f64::from(k.min(3)));
        let (actions, _) = frame(
            &mut ui,
            &mut app,
            Input {
                pointer: PointerInput {
                    pos: Some(Point::new(cx, y)),
                    buttons: if k < 4 {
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
    // Effects above a patch fader keep every fader in the dock level.
    let tops: Vec<f64> = [
        "mix-0-volume",
        "mix-0-bus-0-volume",
        "mix-0-bus-1-volume",
        "mix-master-volume",
    ]
    .iter()
    .map(|id| surface(&ui, id).unwrap_or_else(|| panic!("{id} drawn")).1)
    .collect();
    assert!(
        tops.iter().all(|y| (y - tops[0]).abs() < 0.5),
        "faders line up: {tops:?}"
    );
    let fx = "mix-0-bus-1-fx-0";
    let mut pick = |row: &str, item: usize| {
        click(&mut ui, &mut app, row);
        settle(&mut ui, &mut app);
        click(&mut ui, &mut app, &format!("{row}-popup/{item}"))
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
    let first = kinds.iter().find(|k| !k.empty).map(|k| k.ty);
    assert!(
        pick("mix-0-bus-1-fx-add", 0).contains(&swap(1, first)),
        "add"
    );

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
    let f = ui.scene()?.surface(id)?.frame;
    let rest = PointerInput {
        pos: Some(Point::new(
            f.x + f.size.width / 2.,
            f.y + f.size.height / 2.,
        )),
        ..Default::default()
    };
    let mut tip = None;
    for _ in 0..3 {
        let r = app::view(ui, app);
        let Ok(out) = ui.frame(
            r.el,
            Some(Size::new(900., 600.)),
            Input {
                pointer: rest,
                ..Default::default()
            },
            0.5,
        ) else {
            return None;
        };
        tip = out.tip.map(|(t, _)| t);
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
    let picked = click(&mut ui, &mut app, "mix-0-bus-1-output-popup/3");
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
        ui.scene()
            .and_then(|s| s.surface("mix-0-bus-2-output-popup"))
            .is_none(),
        "a read-only strip has no output menu"
    );
}
