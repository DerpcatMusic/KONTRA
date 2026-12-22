//! Focused regression tests for Wave 2 UI performance, 2D scrolling, virtualized
//! list safety, Edit Tab Pro `.scroll()` + `ui.memo()`, and SD3 `swap_tray` indicators.

use kontra_protocol::edit::{
    EditScope, EditorBus, EditorEffectSlot, EditorGroup, EditorModRoute, EditorPillar, EditorRack,
    EditorSnapshot, EditorZone,
};
use kontra_ui::Pictures;
use kontra_ui::app::{self, Action, App, Face, Format, Library, Part, PartTab, Tab};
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
    settle(&mut ui, &mut app);

    // Scroll deep into both library-list and preset-list.
    ui.set_scroll_y("library-list", 1500.0);
    ui.set_scroll_y("preset-list", 1200.0);
    settle(&mut ui, &mut app);
    assert!(ui.scroll_y("library-list") > 100.0);
    assert!(ui.scroll_y("preset-list") > 100.0);

    // Shrink both lists via search filter to 1–2 matches: rows must NOT vanish!
    app.view.search = "Library 01".into();
    app.view.preset_search = "Bass 000".into();
    settle(&mut ui, &mut app);

    assert!(
        ui.rect("library-1").is_some(),
        "filtered library-1 must be rendered (not blanked by stale scroll_y)"
    );
    assert!(
        ui.rect("preset-0").is_some(),
        "filtered preset-0 must be rendered (not blanked by stale scroll_y)"
    );
    assert!(
        ui.scroll_y("library-list") < 1.0,
        "scroll_key must reset library-list scroll to 0 on filter change"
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
fn sd3_swap_tray_surfaces_mic_bleed_and_preview_audition_controls() {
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

    // Hidden mic_ind_snare, bleed_ind_snare, and preview_snare_center.
    let mut mic = Widget::new(
        "mic_ind_snare",
        PageRef(0),
        Rect::new(0, 0, 1, 1),
        Kind::Label,
    );
    mic.hidden = true;
    mic.value_text = Some("2 close · 3 bleed".into());
    mic.tooltip = "Close mics: Top, Bottom".into();
    tree.widgets.push(mic);

    let mut bleed = Widget::new(
        "bleed_ind_snare",
        PageRef(0),
        Rect::new(0, 0, 1, 1),
        Kind::Label,
    );
    bleed.hidden = true;
    bleed.value = Some(Value::Integer(1));
    bleed.value_text = Some("OH, Amb".into());
    tree.widgets.push(bleed);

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

    assert!(ui.rect("part-0-swaps").is_some(), "swap tray rendered");
    let tray = ui.rect("part-0-swaps").unwrap();
    let mut right = tray.x;
    for index in [0, 4, 5, 6, 7] {
        let trigger = ui.rect(format!("kontra-w-0-{index}")).unwrap();
        assert!(
            trigger.w > 0. && trigger.x >= right - 0.5,
            "{trigger:?} overlaps {right}"
        );
        right = trigger.x + trigger.w;
        assert!(
            right <= tray.x + tray.w + 0.5,
            "{trigger:?} escapes {tray:?}"
        );
    }
    assert!(
        ui.rect("part-0-swap-mic-snare").is_some(),
        "mic indicator chip must be surfaced in swap_tray"
    );
    assert!(
        ui.rect("part-0-swap-bleed-snare").is_some(),
        "bleed indicator chip must be surfaced in swap_tray"
    );
    assert!(
        ui.rect("part-0-swap-prev-snare-0").is_some(),
        "articulation preview button must be surfaced in swap_tray"
    );

    let actions = click_id(&mut ui, &mut app, "part-0-swap-prev-snare-0");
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
        "clicking swap_tray articulation preview must emit Action::PartNote, got {actions:?}"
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

    // 2. FX & Buses pillar: Bus 9 tab (> 8) exists inside scrollable bus bar.
    app.view.editor_selection.pillar = EditorPillar::Processing;
    settle(&mut ui, &mut app);
    assert!(
        ui.rect("ed-0-fxc-scope-bus-9").is_some(),
        "bus 9 scope tab must not be truncated by .take(8)"
    );

    // 3. Components pillar: Zone 23 (> 16) exists inside scrollable zone list.
    app.view.editor_selection.pillar = EditorPillar::Components;
    settle(&mut ui, &mut app);
    assert!(ui.rect("ed-0-zone-list-scroll").is_some());
    assert!(
        ui.rect("ed-0-zone-row-23").is_some(),
        "zone 23 must not be truncated by .take(16)"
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
