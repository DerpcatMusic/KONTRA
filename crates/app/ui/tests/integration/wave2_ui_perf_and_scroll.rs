//! Focused regression tests for Wave 2 UI performance, 2D scrolling, virtualized
//! list safety, Edit Tab Pro `.scroll()` + `ui.memo()`, and the SD3 selected-drum inspector.

use kontra_protocol::edit::{
    EditScope, EditorBus, EditorEffectSlot, EditorGroup, EditorModRoute, EditorPillar, EditorRack,
    EditorSnapshot, EditorZone,
};
use kontra_ui::Pictures;
use kontra_ui::app::{
    self, Action, App, Face, Format, Library, LibraryFilter, Loading, Part, PartTab, Protection,
    Shelf, Tab,
};
use kontra_ui_model::{
    Binding, Interface, Kind, MenuItem, Page, PageRef, Rect, Size as ModelSize, Value,
    VelocityFrom, Widget,
};
use morf::prelude::{Button, Buttons, Input, Mods, PointerInput, Size, Ui, Vec2};

const WIN: Size = Size::new(1180., 780.);

fn frame(ui: &mut Ui, app: &mut App, input: Input) -> Vec<Action> {
    ui.begin_frame(input, WIN, 1. / 60.);
    let r = app::view(ui, app);
    let _ = ui.end_frame(r.el);
    r.changed
}

fn settle(ui: &mut Ui, app: &mut App) {
    for _ in 0..4 {
        frame(ui, app, Input::default());
    }
}

fn wheel_at(ui: &mut Ui, app: &mut App, pos: Vec2, wheel: Vec2, mods: Mods) {
    frame(
        ui,
        app,
        Input {
            pointer: PointerInput {
                pos: Some(pos),
                mods,
                ..Default::default()
            },
            ..Default::default()
        },
    );
    frame(
        ui,
        app,
        Input {
            pointer: PointerInput {
                pos: Some(pos),
                mods,
                ..Default::default()
            },
            wheel,
            ..Default::default()
        },
    );
    frame(ui, app, Input::default());
}

fn click_id(ui: &mut Ui, app: &mut App, id: &str) -> Vec<Action> {
    let rect = ui.rect(id);
    assert!(rect.is_some(), "surface {id:?} missing");
    let Some(rect) = rect else {
        return Vec::new();
    };
    let at = Vec2::new(rect.x + rect.w * 0.5, rect.y + rect.h * 0.5);
    let mut actions = Vec::new();
    for (down, pressed, released) in [
        (Buttons::PRIMARY, Some(Button::Primary), None),
        (Buttons::default(), None, Some(Button::Primary)),
    ] {
        actions.extend(frame(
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
        ));
    }
    actions
}

fn many_libraries(n_libs: usize, presets_per_lib: usize) -> App {
    let kinds = ["Bass", "Lead", "Pad", "Keys"];
    let mut app = App::default();
    for i in 0..n_libs {
        let presets: Vec<String> = (0..presets_per_lib)
            .map(|j| {
                let kind = kinds.get(j % kinds.len()).copied().unwrap_or("Bass");
                format!("{kind} {j:03}.nki")
            })
            .collect();
        app.libraries.push(Library {
            name: format!("Library {i:02}"),
            format: Format::Kontakt,
            presets,
            ..Library::default()
        });
    }
    app.view.library = Some(0);
    app
}

#[test]
fn virtual_scroll_clamps_and_resets_scroll_key_on_filter_shrink() {
    let mut ui = kontra_ui::ui();
    let mut app = many_libraries(40, 80);
    // 1. Scroll deep into library-list (top-level single-flow rail).
    app.view.library = None;
    settle(&mut ui, &mut app);
    ui.set_scroll_y("library-list", 1500.0);
    settle(&mut ui, &mut app);
    assert!(ui.scroll_y("library-list") > 100.0);

    // 2. Drill into library 0 and scroll deep into preset-list.
    app.view.library = Some(0);
    settle(&mut ui, &mut app);
    ui.set_scroll_y("preset-list", 1200.0);
    settle(&mut ui, &mut app);
    assert!(ui.scroll_y("preset-list") > 100.0);

    // 3. Unified search shrinks results to 1-2 matches: rows must NOT vanish!
    app.view.search = "Library 01 Bass 000".into();
    settle(&mut ui, &mut app);

    assert!(
        ui.rect("search-hit-1-0").is_some(),
        "filtered search-hit-1-0 must be rendered (not blanked by stale scroll_y)"
    );
    assert!(
        ui.scroll_y("preset-list") < 1.0,
        "scroll_key must reset preset-list scroll to 0 on filter change"
    );
}

#[test]
fn preset_reveal_scrolls_on_switch_from_small_to_large_library() {
    let mut ui = kontra_ui::ui();
    let mut app = App::default();
    app.libraries.push(Library {
        name: "Small Lib".into(),
        format: Format::Kontakt,
        presets: (0..3).map(|i| format!("Small {i}.nki")).collect(),
        ..Library::default()
    });
    app.libraries.push(Library {
        name: "Huge Lib".into(),
        format: Format::Kontakt,
        presets: (0..200).map(|i| format!("Patch {i:03}.nki")).collect(),
        ..Library::default()
    });
    app.view.library = Some(0);
    settle(&mut ui, &mut app);

    // Switch to Huge Lib and ask to reveal preset 120 (must NOT clamp to small lib's max_y = 0).
    app.view.library = Some(1);
    app.view.picked = Some((1, 120));
    app.view.reveal = true;
    settle(&mut ui, &mut app);

    assert!(
        ui.scroll_y("preset-list") > 500.0,
        "switching from small to large library with reveal=true must scroll to preset 120, got {}",
        ui.scroll_y("preset-list")
    );
}

#[test]
fn rack_header_and_browser_cards_cache_across_frames_and_hover_keeps_layout_stable() {
    let mut ui = kontra_ui::ui();
    let mut app = many_libraries(12, 120);
    app.view.library = None;
    app.parts.push(Part {
        name: "Preset 005".into(),
        library: "Library 00".into(),
        preset: Some(5),
        open: true,
        tab: PartTab::Info,
        ..Part::default()
    });
    settle(&mut ui, &mut app);

    // Rack preset dropdown is rendered and stable across repeated frames.
    let preset_rect_0 = ui.rect("part-0-preset").expect("rack preset dropdown");
    let card0_before = ui.rect("library-0").expect("card 0");
    let card1_before = ui.rect("library-1").expect("card 1");

    // Hover over library-0: card-0 and card-1 stay in-place in grid_cells (no structural shift).
    frame(
        &mut ui,
        &mut app,
        Input {
            pointer: PointerInput {
                pos: Some(Vec2::new(
                    card0_before.x + card0_before.w * 0.5,
                    card0_before.y + card0_before.h * 0.5,
                )),
                ..Default::default()
            },
            ..Default::default()
        },
    );
    let card0_after = ui.rect("library-0").expect("card 0 after hover");
    let card1_after = ui.rect("library-1").expect("card 1 after hover");
    assert!(
        (card0_before.x - card0_after.x).abs() < 0.5
            && (card0_before.y - card0_after.y).abs() < 0.5
            && (card0_before.w - card0_after.w).abs() < 0.5,
        "hovering library-0 must not structurally resize/shift card into an overlay"
    );
    assert_eq!(card1_before, card1_after);
    assert_eq!(ui.rect("part-0-preset"), Some(preset_rect_0));
}

#[test]
fn mixer_scrolls_horizontally_and_wide_face_scrolls_in_2d() {
    let mut ui = kontra_ui::ui();
    let mut app = App::default();
    // 20 wide parts so mixer strips overflow horizontally well beyond WIN.w.
    for i in 0..20 {
        app.parts.push(Part {
            name: format!("Part {i}"),
            open: true,
            ..Part::default()
        });
    }
    app.view.browser_hidden = true;
    app.view.tab = Tab::Rack;
    app.view.mixer_open = true;
    app.view.mixer_wide = true;
    settle(&mut ui, &mut app);

    let strip_rect = ui.rect("mixer-strip-scroll").expect("mixer-strip-scroll");
    let center = Vec2::new(
        strip_rect.x + strip_rect.w * 0.5,
        strip_rect.y + strip_rect.h * 0.5,
    );
    wheel_at(
        &mut ui,
        &mut app,
        center,
        Vec2::new(160.0, 0.0),
        Mods::default(),
    );
    assert!(
        ui.scroll_x("mixer-strip-scroll") > 0.0,
        "mixer-strip-scroll must scroll horizontally on wheel.x"
    );

    // Wide + tall fixed-scale face in Rack tab must scroll in 2D (`part-0-face-y`).
    let mut tree = Interface::default();
    tree.pages.push(Page {
        size: ModelSize {
            width: 1400.0,
            height: 1200.0,
        },
        ..Default::default()
    });
    app.parts.truncate(1);
    if let Some(p0) = app.parts.first_mut() {
        p0.tab = PartTab::Interface;
        p0.face = Some(Face {
            tree,
            pictures: Pictures::new(Box::new(|_| None)),
            gesture: Default::default(),
            meters: Default::default(),
        });
    }
    app.view.mixer_open = false;
    app.view.tab = Tab::Rack;
    app.view.face_scale = 3; // fixed scale 1.5x -> 2100×1800 exceeds WIN!
    settle(&mut ui, &mut app);

    let face_rect = ui.rect("part-0-face-y").expect("2D face scroll container");
    let face_center = Vec2::new(
        face_rect.x + face_rect.w * 0.5,
        face_rect.y + face_rect.h * 0.5,
    );
    wheel_at(
        &mut ui,
        &mut app,
        face_center,
        Vec2::new(120.0, 140.0),
        Mods::default(),
    );
    assert!(
        ui.scroll_x("part-0-face-y") > 0.0 && ui.scroll_y("part-0-face-y") > 0.0,
        "wide+tall fixed-scale face must scroll along both X and Y, got ({}, {})",
        ui.scroll_x("part-0-face-y"),
        ui.scroll_y("part-0-face-y")
    );
}

#[test]
fn the_drum_inspector_shows_one_drum_and_auditions_it() {
    let mut ui = kontra_ui::ui();
    let mut tree = Interface::default();
    tree.pages.push(Page {
        size: ModelSize {
            width: 600.0,
            height: 360.0,
        },
        ..Default::default()
    });

    // Hidden rebuild swap menu for snare.
    let mut swap = Widget::new(
        "swap_snare",
        PageRef(0),
        Rect::new(0, 0, 1, 1),
        Kind::Menu {
            items: vec![
                MenuItem {
                    text: "Ludwig Black Beauty".into(),
                    value: 0,
                    visible: true,
                },
                MenuItem {
                    text: "Gretsch Maple".into(),
                    value: 1,
                    visible: true,
                },
            ],
        },
    );
    swap.hidden = true;
    swap.text = "Snare".into();
    swap.value = Some(Value::Integer(0));
    swap.binding = Binding::Rebuild {
        option: "drum.snare".into(),
        value: "BB".into(),
    };
    tree.widgets.push(swap);

    let mut prev = Widget::new(
        "preview_snare_center",
        PageRef(0),
        Rect::new(0, 0, 1, 1),
        Kind::Button { momentary: true },
    );
    prev.hidden = true;
    prev.text = "Center".into();
    prev.binding = Binding::Note {
        key: 38,
        velocity: VelocityFrom::Fixed(110),
    };
    tree.widgets.push(prev);

    for i in 1..5 {
        let mut other = tree.widgets[0].clone();
        other.name = format!("swap_cymbal_{i}");
        other.text = format!("Cymbal {i}");
        if let Kind::Menu { items } = &mut other.kind {
            items[0].text = "Extra long cymbal description ".repeat(3);
        }
        tree.widgets.push(other);
    }

    let mut app = App::default();
    app.view.browser_hidden = true;
    app.parts.push(Part {
        name: "SD3 Kit".into(),
        open: true,
        tab: PartTab::Interface,
        face: Some(Face {
            tree,
            pictures: Pictures::new(Box::new(|_| None)),
            gesture: Default::default(),
            meters: Default::default(),
        }),
        ..Part::default()
    });
    settle(&mut ui, &mut app);

    // One dock for the selected drum, however many the kit has.
    let dock = ui.rect("part-0-drum-dock").expect("inspector rendered");
    assert!(dock.h < 3. * kontra_design::CONTROL, "one strip: {dock:?}");
    let inside = |id: &str| {
        let r = ui.rect(id);
        let r = r.unwrap_or_else(|| panic!("{id} is in the inspector"));
        assert!(
            r.x >= dock.x && r.x + r.w <= dock.x + dock.w + 0.5 && r.y + r.h <= dock.y + dock.h,
            "{id} {r:?} escapes {dock:?}"
        );
        r
    };
    let piece = inside("part-0-drum-piece");
    let swap = inside("part-0-drum-swap");
    assert!(swap.x >= piece.x + piece.w);
    inside("part-0-drum-solo");
    inside("part-0-drum-art-0");

    let actions = click_id(&mut ui, &mut app, "part-0-drum-art-0");
    assert!(
        actions.iter().any(|a| matches!(
            a,
            Action::PartNote {
                part: 0,
                key: 38,
                velocity: 110,
                on: true,
            }
        )),
        "clicking an articulation must emit Action::PartNote, got {actions:?}"
    );
}

#[test]
fn edit_tab_pro_removes_take_caps_and_scrolls_all_items() {
    let mut ui = kontra_ui::ui();
    let snap = EditorSnapshot {
        part: 0,
        library_name: "Big Library".into(),
        format_tag: "Kontakt".into(),
        revision: 1,
        buses: (0..10)
            .map(|i| EditorBus {
                index: i,
                name: format!("Bus {i}"),
                ..Default::default()
            })
            .collect(),
        groups: (0..12)
            .map(|i| EditorGroup {
                index: i,
                name: format!("Group {i}"),
                zone_count: 24,
                ..Default::default()
            })
            .collect(),
        zones: (0..24)
            .map(|i| EditorZone {
                group: 0,
                index: i,
                sample_name: format!("Sample_{i:02}.wav"),
                key_lo: 36 + i as u8,
                key_hi: 36 + i as u8,
                vel_lo: 1,
                vel_hi: 127,
                root: 36 + i as u8,
                ..Default::default()
            })
            .collect(),
        effects: (0..10)
            .map(|i| EditorEffectSlot {
                rack: EditorRack::Group(0),
                slot: i as u8,
                kind: format!("FX{i}"),
                empty: false,
                bypassed: false,
                params: Vec::new(),
                ..EditorEffectSlot::default()
            })
            .collect(),
        mod_routes: (0..12)
            .map(|i| EditorModRoute {
                index: i,
                group: 0,
                source: format!("LFO {i}"),
                target: "Volume".into(),
                depth: 0.25,
                bypassed: false,
                telemetry_slot: None,
                script_driven: false,
            })
            .collect(),
        ..Default::default()
    };

    let mut app = App::default();
    app.view.browser_hidden = true;
    app.parts.push(Part {
        name: "Big Library".into(),
        open: true,
        tab: PartTab::Editor,
        editor: Some(snap),
        ..Part::default()
    });
    app.view.editor_selection.scope = EditScope::Group { part: 0, group: 0 };

    // 1. SignalFlow + Structure Tree: Bus 9 (index 9 > 6) and Group 11 (index 11 > 8) exist,
    //    FX slot 9 (index 9 >= 8) exists, and Mod Route 11 (index 11 >= 6) exists!
    app.view.editor_selection.pillar = EditorPillar::SignalFlow;
    settle(&mut ui, &mut app);
    assert!(ui.rect("ed-0-tree-scroll").is_some());
    assert!(
        ui.rect("ed-0-tree-bus-9").is_some(),
        "bus 9 must not be truncated by .take(6)"
    );
    // The tree builds the rows in its window: scroll down to the last group.
    let tree = ui.rect("ed-0-tree-scroll").expect("the tree");
    for _ in 0..40 {
        let input = Input {
            pointer: PointerInput {
                pos: Some(Vec2::new(tree.x + tree.w / 2., tree.y + tree.h / 2.)),
                ..Default::default()
            },
            wheel: Vec2::new(0., 120.),
            ..Default::default()
        };
        frame(&mut ui, &mut app, input);
    }
    settle(&mut ui, &mut app);
    assert!(
        ui.rect("ed-0-tree-grp-11").is_some(),
        "group 11 must not be truncated by .take(8)"
    );
    assert!(
        ui.rect("ed-0-sf-grpfx-0-slot-9").is_some(),
        "FX slot 9 must not be truncated by MAX_VISIBLE_SLOTS"
    );
    assert!(
        ui.rect("ed-0-sf-mtx-0-r-11-depth").is_some(),
        "mod route 11 must not be truncated by .take(max_rows)"
    );

    // 2. FX rack inspector: bus 9 is selected and rendered directly without a duplicate mixer shelf.
    app.view.editor_selection.active_rack = EditorRack::Bus(9);
    app.view.editor_selection.pillar = EditorPillar::Processing;
    settle(&mut ui, &mut app);
    assert!(
        ui.rect("ed-0-fxc-scroll").is_some(),
        "FX rack inspector renders for bus 9"
    );
    assert!(
        ui.rect("ed-0-fxc-rack").is_some(),
        "FX rack selector exposes bus 9 without truncation"
    );

    // 3. Map pillar: unified Structure Tree exposes picked zone 23 without truncation (no duplicate zone list).
    app.view.editor_selection.scope = EditScope::Zone {
        part: 0,
        group: 0,
        zone: 23,
    };
    app.view.editor_selection.pillar = EditorPillar::Components;
    settle(&mut ui, &mut app);
    assert!(ui.rect("ed-0-tree-scroll").is_some());
    assert!(
        ui.rect("ed-0-tree-zone-0-23").is_some() || ui.rect("ed-0-mw-inspector").is_some(),
        "the picked zone 23 is inspected in Map without truncation"
    );
}

#[test]
fn snapshot_swap_with_fresh_gesture_never_serves_stale_page_memo() {
    let make_tree = |val: f64| {
        let mut tree = Interface {
            stock_skin: kontra_ui_model::StockSkin::Kontakt,
            ..Default::default()
        };
        tree.pages.push(Page {
            size: ModelSize {
                width: 240.,
                height: 120.,
            },
            ..Default::default()
        });
        let mut k = Widget::new(
            "macro_1",
            PageRef(0),
            Rect::new(20, 20, 60, 60),
            Kind::Knob {
                range: kontra_ui_model::Range {
                    min: 0.,
                    max: 100.,
                    default: val,
                    ..Default::default()
                },
                display: Default::default(),
            },
        );
        k.value = Some(Value::Real(val));
        tree.widgets.push(k);
        tree
    };

    let mut ui = Ui::new(morf::Look::StudioDark);
    let mut app = App::default();
    app.view.browser_hidden = true;
    app.parts.push(Part {
        name: "Snap".into(),
        open: true,
        face: Some(Face {
            tree: make_tree(10.),
            pictures: Pictures::new(Box::new(|_| None)),
            gesture: kontra_ui::input::Gesture::default(),
            meters: Default::default(),
        }),
        ..Part::default()
    });
    let before = kontra_ui::view::widgets_built();
    settle(&mut ui, &mut app);
    assert!(
        kontra_ui::view::widgets_built() - before >= 1,
        "initial render must build the face widget"
    );

    // Idle frame after layout settles hits the outer page memo (0 widget rebuilds).
    let before_idle = kontra_ui::view::widgets_built();
    frame(&mut ui, &mut app, Input::default());
    assert_eq!(kontra_ui::view::widgets_built() - before_idle, 0);

    // Swap in a new snapshot with identical widget count/page size and untouched
    // `Pictures`, resetting `Gesture::default()` (as `Snapshot::fill` does).
    let prev_rev = app.parts[0].face.as_ref().unwrap().gesture.content_rev();
    if let Some(f) = app.parts[0].face.as_mut() {
        f.tree = make_tree(90.);
        f.gesture = kontra_ui::input::Gesture::default();
    }
    let next_rev = app.parts[0].face.as_ref().unwrap().gesture.content_rev();
    assert_ne!(
        prev_rev, next_rev,
        "fresh Gesture must carry a distinct content_rev epoch"
    );
    let before_swap = kontra_ui::view::widgets_built();
    frame(&mut ui, &mut app, Input::default());
    let after_swap = kontra_ui::view::widgets_built();
    let f = app.parts[0].face.as_ref().unwrap();
    let after_rev = f.gesture.content_rev();
    assert_eq!(
        after_swap - before_swap,
        1,
        "snapshot swap must invalidate the outer page memo and rebuild the new face (prev_rev={prev_rev:#x}, next_rev={next_rev:#x}, after_rev={after_rev:#x}, pos={}, val={:?}, total_built={after_swap})",
        f.tree.widgets[0].position(),
        f.tree.widgets[0].value,
    );
}

#[test]
fn browser_500_libraries_2000_presets_search_virtualizes_with_removable_scope_chip() {
    let mut ui = kontra_ui::ui();
    let mut app = App {
        width: 1180.,
        ..App::default()
    };
    app.libraries = (0..500)
        .map(|i| {
            let presets = if i == 0 {
                (0..2000)
                    .map(|p| format!("Strings/Sus Patch {p:04}.nki"))
                    .collect()
            } else {
                vec![format!("Brass/Sus Horn {i:03}.nki")]
            };
            Library {
                name: format!("Library {i:04}"),
                format: Format::Kontakt,
                presets,
                ..Library::default()
            }
        })
        .collect();
    app.view.search = "Sus".into();
    settle(&mut ui, &mut app);

    // Single search bar, no duplicate preset-search, no vertical splitter.
    assert!(ui.rect("search").is_some());
    assert!(ui.rect("preset-search").is_none());
    assert!(ui.rect("browser-split").is_none());
    assert!(ui.rect("search-results-summary").is_some());
    assert!(ui.rect("search-group-0").is_some());
    assert!(ui.rect("search-hit-0-0").is_some());
    // Virtualized: node count stays bounded well below O(2,500).
    let nodes = ui.scene().node_count;
    assert!(
        nodes < 1200,
        "500-lib/2000-preset global search must stay virtualized, got {nodes} nodes"
    );

    // Clicking group header pins an explicit removable scope chip (`In Library 0000 ×`).
    click_id(&mut ui, &mut app, "search-group-0");
    settle(&mut ui, &mut app);
    assert!(ui.rect("browser-scope-chip").is_some());
    assert!(ui.rect("search-hit-0-0").is_some());
    assert!(ui.rect("search-group-1").is_none());

    // Clicking the scope chip removes the scope cleanly.
    click_id(&mut ui, &mut app, "browser-scope-chip");
    settle(&mut ui, &mut app);
    assert!(ui.rect("browser-scope-chip").is_none());
}

#[test]
fn browser_offline_is_never_playable_and_issues_filter_surfaces_problems_honestly() {
    let mut ui = kontra_ui::ui();
    let mut app = App {
        width: 1180.,
        libraries: vec![
            Library {
                name: "Online Strings".into(),
                format: Format::Kontakt,
                presets: vec!["Sus Soft.nki".into()],
                favorites: vec![0],
                ..Library::default()
            },
            Library {
                name: "Offline Brass".into(),
                format: Format::Kontakt,
                presets: vec!["Horn Solo.nki".into()],
                favorites: vec![0],
                offline: Some("External drive unplugged".into()),
                ..Library::default()
            },
            Library {
                name: "Locked Pack".into(),
                format: Format::Uvi,
                presets: vec!["Encrypted.uvip".into()],
                protection: Protection::Protected {
                    system: "UVI DRM".into(),
                    detail: "Requires authorization".into(),
                },
                ..Library::default()
            },
        ],
        recent: vec![(0, 0), (1, 0)],
        scan_issues: vec!["Could not read /mnt/missing/broken.nki".into()],
        ..App::default()
    };

    // Playable filter must exclude offline AND protected libraries.
    app.view.library_filter = LibraryFilter::Playable;
    settle(&mut ui, &mut app);
    assert!(ui.rect("library-0").is_some());
    assert!(
        ui.rect("library-1").is_none(),
        "offline library must NOT pass Playable filter"
    );
    assert!(ui.rect("library-2").is_none());

    // Recent and Favorites must consistently obey Playable filter.
    app.view.shelf = Shelf::Recent;
    settle(&mut ui, &mut app);
    assert!(ui.rect("recent-0").is_some());
    assert!(
        ui.rect("recent-1").is_none(),
        "offline recent item must be excluded under Playable filter"
    );

    app.view.shelf = Shelf::Favorites;
    settle(&mut ui, &mut app);
    assert!(ui.rect("favorite-0-0").is_some());
    assert!(
        ui.rect("favorite-1-0").is_none(),
        "offline favorite item must be excluded under Playable filter"
    );

    // Explicit Issues filter chip surfaces offline (with Locate…), locked, and scan issues.
    app.view.library_filter = LibraryFilter::All;
    app.view.shelf = Shelf::All;
    settle(&mut ui, &mut app);
    click_id(&mut ui, &mut app, "filter-issues");
    settle(&mut ui, &mut app);
    assert!(ui.rect("issue-library-1").is_some());
    assert!(ui.rect("issue-locate-1").is_some());
    assert!(ui.rect("issue-library-2").is_some());
    assert!(ui.rect("scan-issue-0").is_some());
    assert!(ui.rect("issue-library-0").is_none());

    let locate_actions = click_id(&mut ui, &mut app, "issue-locate-1");
    assert!(locate_actions.contains(&Action::Locate(1)));
}

#[test]
fn browser_separates_picked_loaded_loading_and_enforces_explicit_load_intent() {
    let mut ui = kontra_ui::ui();
    let mut app = App {
        width: 1180.,
        libraries: vec![
            Library {
                name: "Strings".into(),
                format: Format::Kontakt,
                presets: vec![
                    "Sus Soft.nki".into(),
                    "Sus Wide.nki".into(),
                    "Airy.nksn".into(),
                ],
                recalls: vec![2],
                ..Library::default()
            },
            Library {
                name: "Brass".into(),
                format: Format::Kontakt,
                presets: vec!["Warm.nksn".into()],
                recalls: vec![0],
                ..Library::default()
            },
        ],
        parts: vec![Part {
            name: "Sus Wide.nki".into(),
            library: "Strings".into(),
            preset: Some(1),
            open: true,
            ..Part::default()
        }],
        ..App::default()
    };
    app.view.library = Some(0);
    settle(&mut ui, &mut app);

    // Pick preset 0 while preset 1 is loaded -> distinct loaded badge on preset 1.
    click_id(&mut ui, &mut app, "preset-0");
    settle(&mut ui, &mut app);
    assert_eq!(app.view.picked, Some((0, 0)));
    assert!(ui.rect("preset-1-loaded").is_some());
    assert!(ui.rect("preset-0-loaded").is_none());

    // Honest preview control never mutates rack or emits load actions.
    let preview_actions = click_id(&mut ui, &mut app, "browser-preview");
    assert!(preview_actions.is_empty());

    // Default instrument action is Add part (into: None), NEVER accidental overwrite.
    let add_actions = click_id(&mut ui, &mut app, "browser-load-action");
    assert_eq!(
        add_actions,
        vec![Action::Load {
            library: 0,
            preset: 0,
            into: None
        }]
    );

    // While host is loading preset 0, picking preset 1 must NOT move loading badge off preset 0!
    app.loading = Some(Loading::New);
    app.load_progress.percent = 60;
    click_id(&mut ui, &mut app, "preset-1");
    settle(&mut ui, &mut app);
    assert_eq!(app.view.picked, Some((0, 1)));
    assert!(
        ui.rect("preset-0-loading").is_some(),
        "loading indicator must stay pinned to requested preset 0"
    );
    assert!(
        ui.rect("preset-1-loading").is_none(),
        "picking preset 1 must not hijack loading indicator"
    );
    app.loading = None;
    settle(&mut ui, &mut app);

    // Explicit Replace mode toggle switches primary action to Action::Replace.
    click_id(&mut ui, &mut app, "browser-intent-mode");
    settle(&mut ui, &mut app);
    let replace_actions = click_id(&mut ui, &mut app, "browser-load-action");
    assert_eq!(
        replace_actions,
        vec![Action::Replace {
            part: 0,
            library: 0,
            preset: 1
        }]
    );

    // Compatible snapshot (Strings/Airy.nksn) recalls into Part 0 explicitly.
    click_id(&mut ui, &mut app, "preset-2");
    settle(&mut ui, &mut app);
    let recall_actions = click_id(&mut ui, &mut app, "browser-load-action");
    assert_eq!(
        recall_actions,
        vec![Action::Load {
            library: 0,
            preset: 2,
            into: Some(0)
        }]
    );

    // Incompatible snapshot (Brass/Warm.nksn with only a Strings part open) refuses to overwrite!
    app.view.library = Some(1);
    app.view.picked = Some((1, 0));
    settle(&mut ui, &mut app);
    let actions = click_id(&mut ui, &mut app, "browser-load-action");
    assert_eq!(
        actions,
        [Action::Load {
            library: 1,
            preset: 0,
            into: None
        }],
        "load the snapshot in a fresh part while leaving Strings alone"
    );
}
