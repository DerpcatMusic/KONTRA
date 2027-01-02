//! A library's own controls played with the pointer, headless: a knob drags
//! and resets, the wheel turns it, a switch flips, a menu floats its items
//! and a pick sets the value, a value edit drags its translator's sweep and
//! reports its release, a table sets the cells a drag crosses, a text edit
//! takes typed text.

use kontra_ui::input::{self, Edit, Gesture, Set};
use kontra_ui::{Pictures, view};
use kontra_ui_model::{
    self as model, Interface, Kind, MenuItem, Page, PageRef, Range, Rect, Size, Widget, WidgetRef,
};
use morf::prelude::{
    Button, Buttons, Input, Key, KeyPress, Mods, PointerInput, Size as ViewSize, Ui, Vec2,
};

fn pt(x: f32, y: f32) -> Vec2 {
    Vec2::new(x, y)
}

struct Face {
    ui: Ui,
    tree: Interface,
    pictures: Pictures,
    gesture: Gesture,
    /// Whether the last frame owed another.
    animating: bool,
}

impl Face {
    fn new() -> Self {
        let mut tree = Interface::default();
        tree.pages.push(Page {
            size: Size {
                width: 400.,
                height: 300.,
            },
            ..Page::default()
        });
        let range = Range {
            min: 0.,
            max: 100.,
            default: 25.,
            step: Some(1.),
        };
        let mut knob = Widget::new(
            "$knob",
            PageRef(0),
            Rect::new(10, 10, 85, 52),
            Kind::Knob {
                range,
                display: model::Display::default(),
            },
        );
        knob.value = Some(model::Value::Integer(0));
        let switch = Widget::new(
            "$switch",
            PageRef(0),
            Rect::new(120, 10, 85, 18),
            Kind::Switch,
        );
        let item = |text: &str, value| MenuItem {
            text: text.into(),
            value,
            visible: true,
        };
        let menu = Widget::new(
            "$menu",
            PageRef(0),
            Rect::new(220, 10, 85, 18),
            Kind::Menu {
                items: vec![item("Hall", 0), item("Room", 1), item("Plate", 2)],
            },
        );
        let mut edit = Widget::new(
            "$edit",
            PageRef(0),
            Rect::new(10, 100, 60, 18),
            Kind::ValueEdit {
                range,
                display: model::Display::default(),
                arrows: false,
            },
        );
        edit.value = Some(model::Value::Integer(0));
        edit.drag = Some(model::Drag {
            axis: model::Orientation::Vertical,
            sweep: model::Sweep::Points(400.),
        });
        edit.reports_release = true;
        let mut table = Widget::new(
            "%table",
            PageRef(0),
            Rect::new(10, 150, 80, 40),
            Kind::Table {
                columns: 4,
                range,
                bipolar: false,
                cells: vec![0.; 4],
                steps_shown: None,
            },
        );
        table.value = Some(model::Value::Integers(vec![0; 4]));
        let text = Widget::new(
            "@name",
            PageRef(0),
            Rect::new(120, 100, 80, 18),
            Kind::TextEdit,
        );
        tree.widgets.extend([knob, switch, menu, edit, table, text]);
        Self {
            ui: kontra_ui::ui(),
            tree,
            pictures: Pictures::new(Box::new(|_| None)),
            gesture: Gesture::default(),
            animating: false,
        }
    }

    /// One frame with `input`; the edits it carried.
    fn frame(&mut self, mut input: Input) -> Vec<Edit> {
        let was_down = self.ui.last_buttons().primary;
        if input.pointer.pressed.is_none() && !was_down && input.pointer.down.primary {
            input.pointer.pressed = Some(Button::Primary);
        }
        if input.pointer.released.is_none() && was_down && !input.pointer.down.primary {
            input.pointer.released = Some(Button::Primary);
        }
        self.ui
            .begin_frame(input, ViewSize::new(400., 300.), 1. / 60.);
        let (edits, popup) = input::read(
            &mut self.ui,
            0,
            &self.tree,
            PageRef(0),
            1.,
            &mut self.gesture,
        );
        input::apply(&mut self.tree, &edits);
        let (page, _) = view::page(
            &mut self.ui,
            0,
            &self.tree,
            PageRef(0),
            &mut self.pictures,
            (1., &[]),
        );
        let el = match popup {
            Some(menu) => morf::prelude::stack([page, menu]),
            None => page,
        };
        let frame = self.ui.end_frame(el);
        self.animating = frame.animating;
        edits
    }

    fn at(&self, id: &str) -> Vec2 {
        let f = self
            .ui
            .rect(id)
            .map_or((0., 0., 0., 0.), |r| (r.x, r.y, r.w, r.h));
        pt(f.0 + f.2 / 2., f.1 + f.3 / 2.)
    }

    fn pointer(&mut self, pos: Vec2, down: bool, mods: Mods) -> Vec<Edit> {
        let buttons = if down {
            Buttons::PRIMARY
        } else {
            Buttons::default()
        };
        self.frame(Input {
            pointer: PointerInput {
                pos: Some(pos),
                down: buttons,
                mods,
                ..Default::default()
            },
            ..Default::default()
        })
    }

    /// Down and up on `id`, then a quiet frame: every edit they carried.
    fn click(&mut self, id: &str, mods: Mods) -> Vec<Edit> {
        let p = self.at(id);
        let mut out = self.pointer(p, true, mods);
        out.extend(self.pointer(p, false, mods));
        out.extend(self.frame(Input::default()));
        out
    }

    fn value(&self, n: usize) -> f64 {
        self.tree
            .widgets
            .get(n)
            .map_or(f64::NAN, kontra_ui_model::Widget::number)
    }
}

/// KONTRA #1641. The tab artwork extends downward across a knob, but its
/// authored switch covers only the top row.
#[test]
fn kontakt_overlay_tab_does_not_intercept_the_knob_below() {
    let mut f = Face::new();
    f.tree.widgets.truncate(2);
    f.tree.widgets[0].rect = Rect::new(10, 40, 85, 52);
    let tab = &mut f.tree.widgets[1];
    tab.rect = Rect::new(10, 10, 92, 22);
    let mut strip = model::ImageUse::new(model::AssetRef(0), model::Role::Strip);
    strip.strip_mode = model::StripMode::SixStateKontakt;
    strip.inset = [1., 1.];
    tab.images.push(strip);
    f.tree.assets.push(model::Asset {
        path: "Resources/pictures/tab.png".into(),
        kind: model::AssetKind::Image(model::ImageMeta {
            size: Some(Size {
                width: 89.,
                height: 114.,
            }),
            alpha: false,
            ..Default::default()
        }),
    });
    kontra_ui::layout::resolve(&mut f.tree, 0..2);
    f.frame(Input::default());
    let start = f.at(&input::surface(0, 0));
    let end = pt(start.x, start.y - 20.);
    f.pointer(start, true, Mods::default());
    f.pointer(end, true, Mods::default());
    f.pointer(end, false, Mods::default());
    assert_eq!(f.value(0), 10.);
    assert_eq!(f.value(1), 0.);
    f.click(&input::surface(0, 1), Mods::default());
    assert_eq!(f.value(1), 1.);
}

#[test]
fn library_controls_answer_the_pointer_as_kontakt_plays_them() {
    let mut f = Face::new();
    f.frame(Input::default());
    let knob = input::surface(0, 0);
    // A knob with no drag behaviour sweeps its range in 200 points: up 100 is half.
    let start = f.at(&knob);
    f.pointer(start, true, Mods::default());
    for dy in [20., 60., 100.] {
        f.pointer(pt(start.x, start.y - dy), true, Mods::default());
    }
    f.pointer(pt(start.x, start.y - 100.), false, Mods::default());
    assert_eq!(f.value(0), 50.);
    // Ctrl with a click: the default.
    let ctrl = Mods {
        ctrl: true,
        ..Mods::default()
    };
    let reset = f.click(&knob, ctrl);
    assert_eq!(f.value(0), 25.);
    assert!(reset.contains(&Edit {
        widget: WidgetRef(0),
        to: Set::Value(25.),
        keys: kontra_ui_model::UiModifiers {
            ctrl: true,
            ..Default::default()
        },
    }));
    // The wheel down turns it down.
    f.frame(Input {
        pointer: PointerInput {
            pos: Some(f.at(&knob)),
            ..Default::default()
        },
        wheel: Vec2::new(0., 20.),
        ..Default::default()
    });
    assert!(f.animating, "a wheel turn owes the frame that reads it");
    f.frame(Input::default());
    assert_eq!(f.value(0), 15.);
    // A switch flips on a click.
    f.click(&input::surface(0, 1), Mods::default());
    assert_eq!(f.value(1), 1.);
    // A menu floats its items; a pick sets the value and closes it.
    f.click(&input::surface(0, 2), Mods::default());
    assert_eq!(f.gesture.menu, Some(2));
    f.click(&format!("{}:2", input::surface(0, 2)), Mods::default());
    assert_eq!(f.value(2), 2.);
    assert_eq!(f.gesture.menu, None);
    // A value edit sweeping its 100 units in 400 points: up 20 is 5.
    let edit = input::surface(0, 3);
    let start = f.at(&edit);
    f.pointer(start, true, Mods::default());
    f.pointer(pt(start.x, start.y - 20.), true, Mods::default());
    // The release frame reports the release (MORF 2 reads the let-go in
    // the frame it happens, not the one after).
    let mut released = f.pointer(pt(start.x, start.y - 20.), false, Mods::default());
    released.extend(f.frame(Input::default()));
    assert_eq!(f.value(3), 5.);
    assert_eq!(released.len(), 1, "a moved drag reports its release too");
    // A click that moves nothing still reports its release. A pause first,
    // as a player makes one: MORF 2 counts the drag's press toward a
    // double click.
    for _ in 0..30 {
        f.frame(Input::default());
    }
    let still = f.click(&edit, Mods::default());
    assert_eq!(
        still.iter().map(|e| &e.to).collect::<Vec<_>>(),
        [&Set::Value(5.)]
    );
    // A second click makes a double click: typing replaces the number, Enter sets it.
    f.click(&edit, Mods::default());
    let key = |key| Input {
        keys: vec![KeyPress {
            key,
            mods: Mods::default(),
        }],
        ..Default::default()
    };
    f.frame(Input {
        text: "42".into(),
        ..Default::default()
    });
    f.frame(key(Key::Enter));
    f.frame(Input::default());
    assert_eq!(f.value(3), 42.);
    // A drag across the table at mid height sets every cell it crosses.
    let table = input::surface(0, 4);
    let mid = f.at(&table);
    let mut crossed = f.pointer(pt(mid.x - 35., mid.y), true, Mods::default());
    crossed.extend(f.pointer(pt(mid.x + 35., mid.y), true, Mods::default()));
    crossed.extend(f.pointer(pt(mid.x + 35., mid.y), false, Mods::default()));
    crossed.extend(f.frame(Input::default()));
    assert_eq!(
        crossed.iter().map(|e| e.to.clone()).collect::<Vec<_>>(),
        [0, 1, 2, 3].map(|k| Set::Cell(k, 50.))
    );
    assert_eq!(
        f.tree.widgets[4].value,
        Some(model::Value::Integers(vec![50; 4]))
    );
    // A click on a text edit floats a field; Enter sends what was typed.
    f.click(&input::surface(0, 5), Mods::default());
    f.frame(Input {
        text: "Hi".into(),
        ..Default::default()
    });
    let mut typed = f.frame(key(Key::Enter));
    typed.extend(f.frame(Input::default()));
    assert_eq!(typed.len(), 1);
    assert_eq!(typed[0].to, Set::Text("Hi".into()));
    assert_eq!(f.tree.widgets[5].text, "Hi");
    // Then it rests: no frame while nothing moves.
    for _ in 0..30 {
        f.frame(Input::default());
    }
    assert!(!f.animating, "an untouched face idles");
}

#[test]
fn a_value_edit_arrow_steps_one_shown_unit_a_press() {
    let mut f = Face::new();
    if let Some(w) = f.tree.widgets.get_mut(3) {
        w.kind = Kind::ValueEdit {
            range: Range {
                min: 0.,
                max: 100.,
                default: 0.,
                step: Some(1.),
            },
            display: model::Display {
                ratio: 10.,
                ..model::Display::default()
            },
            arrows: true,
        };
        w.value = Some(model::Value::Integer(50));
    }
    f.frame(Input::default());
    let mid = f.at(&input::surface(0, 3));
    // The field is 60x18: its arrows sit in the right 14 points.
    let (up, down) = (pt(mid.x + 26., mid.y - 4.), pt(mid.x + 26., mid.y + 4.));
    let mut press = |p| {
        let mut out = f.pointer(p, true, Mods::default());
        out.extend(f.pointer(p, false, Mods::default()));
        out.extend(f.frame(Input::default()));
        out
    };
    let stepped = press(up);
    assert_eq!(
        stepped.iter().map(|e| &e.to).collect::<Vec<_>>(),
        [&Set::Value(60.)],
        "one callback a step, none on release"
    );
    press(down);
    press(down);
    assert_eq!(f.value(3), 40.);
    // Held, it steps again after 0.4 s, then every 0.15 s: 1.1 s of 60 Hz
    // frames steps at 0, 0.4, 0.55, 0.7, 0.85 and 1 s.
    let mut held = f.pointer(up, true, Mods::default());
    for _ in 0..65 {
        held.extend(f.pointer(up, true, Mods::default()));
    }
    held.extend(f.pointer(up, false, Mods::default()));
    assert_eq!(held.len(), 6, "{held:?}");
    assert_eq!(f.value(3), 100.);
}

/// A native page's tap rebuilt at 0 while held (its press re-renders the
/// page) still reports its release: that runs the page's own tap callback.
#[test]
fn a_momentary_button_rebuilt_while_held_reports_its_release() {
    let mut f = Face::new();
    f.tree.widgets.push(Widget::new(
        "native_ui tap 1 2",
        PageRef(0),
        Rect::new(300, 100, 40, 20),
        Kind::Button { momentary: true },
    ));
    let n = f.tree.widgets.len() - 1;
    f.frame(Input::default());
    let at = f.at(&input::surface(0, n));
    let mut press = f.pointer(at, true, Mods::default());
    press.extend(f.pointer(at, true, Mods::default()));
    assert!(press.iter().any(|e| e.to == Set::Value(1.)), "{press:?}");
    if let Some(w) = f.tree.widgets.get_mut(n) {
        w.value = None;
    }
    let mut release = f.pointer(at, false, Mods::default());
    release.extend(f.frame(Input::default()));
    assert!(
        release.iter().any(|e| e.to == Set::Value(0.)),
        "{release:?}"
    );
}

/// A native page's knob with both a drag and a tap gesture (Conflux's
/// macros, Bend, Mod) lowers to the knob and a tap area right over it: a
/// drag on the area turns the knob, and the area still reports its press
/// and release, which run the page's own callbacks.
#[test]
fn a_knob_under_its_own_tap_area_turns_and_still_taps() {
    let mut f = Face::new();
    let rect = f.tree.widgets.first().map(|w| w.rect).unwrap_or_default();
    f.tree.widgets.insert(
        1,
        Widget::new(
            "native_ui tap 1 2",
            PageRef(0),
            rect,
            Kind::Button { momentary: true },
        ),
    );
    f.frame(Input::default());
    let start = f.at(&input::surface(0, 1));
    let mut edits = f.pointer(start, true, Mods::default());
    for dy in [20., 60., 100.] {
        edits.extend(f.pointer(pt(start.x, start.y - dy), true, Mods::default()));
    }
    edits.extend(f.pointer(pt(start.x, start.y - 100.), false, Mods::default()));
    edits.extend(f.frame(Input::default()));
    assert_eq!(f.value(0), 50.);
    let taps: Vec<_> = (edits.iter())
        .filter(|e| e.widget == WidgetRef(1))
        .map(|e| &e.to)
        .collect();
    assert_eq!(taps, [&Set::Value(1.), &Set::Value(0.)]);
}

#[test]
fn an_xy_pad_drag_reports_down_drag_up_and_both_cells() {
    let mut f = Face::new();
    let mut pad = Widget::new(
        "?pad",
        PageRef(0),
        Rect::new(220, 150, 100, 100),
        Kind::Xy {
            cursors: 1,
            sensitivity: [None; 2],
            mouse_mode: Some(2),
        },
    );
    pad.value = Some(model::Value::Reals(vec![0.5, 0.5]));
    pad.reports_release = true;
    f.tree.widgets.push(pad);
    let n = f.tree.widgets.len() - 1;
    f.frame(Input::default());
    let id = input::surface(0, n);
    let start = f.at(&id);
    let mut events = Vec::new();
    let mut record = |f: &mut Face, p: Vec2, down: bool| {
        for e in f.pointer(p, down, Mods::default()) {
            if let Set::MouseCell(cell, value, event) = e.to {
                events.push((cell, value, event));
            }
        }
    };
    let left = pt(start.x - 30., start.y + 20.);
    record(&mut f, left, true);
    record(&mut f, pt(start.x - 30., start.y), true);
    record(&mut f, pt(start.x - 30., start.y), false);
    assert!(events.iter().any(|&(_, _, e)| e == 1), "down: {events:?}");
    assert!(events.iter().any(|&(_, _, e)| e == 3), "drag: {events:?}");
    assert!(events.iter().any(|&(_, _, e)| e == 2), "up: {events:?}");
    assert!(
        events.iter().any(|&(cell, _, _)| cell == 1),
        "y cell: {events:?}"
    );
}

/// A pad runs its callback once on the press and once on the release, not
/// once per cell it holds: a press and release that do not move send two
/// edits (Kontakt 8 oracle, probe gate.ksp).
#[test]
fn an_xy_pad_calls_back_on_its_press_and_its_release() {
    let mut f = Face::new();
    let mut pad = Widget::new(
        "?pad",
        PageRef(0),
        Rect::new(220, 150, 100, 100),
        Kind::Xy {
            cursors: 1,
            sensitivity: [None; 2],
            mouse_mode: Some(1),
        },
    );
    pad.value = Some(model::Value::Reals(vec![0.5, 0.5]));
    pad.reports_release = true;
    f.tree.widgets.push(pad);
    let n = f.tree.widgets.len() - 1;
    f.frame(Input::default());
    let edits = f.click(&input::surface(0, n), Mods::default());
    assert_eq!(edits.len(), 2, "{edits:?}");
}

/// A file selector lists its folders then the files its type takes; a
/// click selects a row and opens a folder's column, and a second click on
/// a file (a double-click) picks it (Kontakt 8 oracle, probes fs3/fs4.ksp).
#[test]
fn a_file_selector_selects_on_a_click_and_picks_on_a_double_click() {
    let base = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join("fs-pick");
    std::fs::create_dir_all(base.join("sub")).unwrap();
    for f in ["a.mid", "b.wav", "sub/x.mid"] {
        std::fs::write(base.join(f), b"").unwrap();
    }
    let mut f = Face::new();
    f.tree.widgets.push(Widget::new(
        "$files",
        PageRef(0),
        Rect::new(100, 200, 300, 85),
        Kind::FileSelector {
            base_path: Some(base.to_string_lossy().into_owned()),
            files: model::Files::Any,
            column_width: None,
            tops: Vec::new(),
        },
    ));
    let n = f.tree.widgets.len() - 1;
    f.frame(Input::default());
    let id = input::surface(0, n);
    let (x, y) = f.ui.rect(id.as_str()).map_or((0., 0.), |r| (r.x, r.y));
    let row = |r: f32| pt(x + 40., y + 8. + 17. * r);
    let a = base.join("a.mid").to_string_lossy().into_owned();
    let mut first = f.pointer(row(1.), true, Mods::default());
    first.extend(f.pointer(row(1.), false, Mods::default()));
    first.extend(f.frame(Input::default()));
    assert!(
        first
            .iter()
            .any(|e| e.to == Set::Browse(a.clone(), vec![0])),
        "{first:?}"
    );
    assert!(
        !first.iter().any(|e| matches!(e.to, Set::Text(_))),
        "{first:?}"
    );
    let mut second = f.pointer(row(1.), true, Mods::default());
    second.extend(f.pointer(row(1.), false, Mods::default()));
    second.extend(f.frame(Input::default()));
    assert!(
        second.iter().any(|e| e.to == Set::Text(a.clone())),
        "{second:?}"
    );
    // b.wav is not listed: row 2 is empty, and the folder opens a column.
    let mut sub = f.pointer(row(0.), true, Mods::default());
    sub.extend(f.pointer(row(0.), false, Mods::default()));
    sub.extend(f.frame(Input::default()));
    let folder = base.join("sub").to_string_lossy().into_owned();
    assert!(
        sub.iter()
            .any(|e| e.to == Set::Browse(folder.clone(), vec![0, 0])),
        "{sub:?}"
    );
}

/// A file drag that leaves the window (or is cancelled) takes the pointer
/// with it: the mouse area it was over hears it leave, and the next drag
/// over it is an enter again.
#[test]
fn a_file_drag_leaving_the_window_leaves_its_mouse_area() {
    let mut f = Face::new();
    f.tree.widgets.push(Widget::new(
        "$area",
        PageRef(0),
        Rect::new(300, 150, 60, 60),
        Kind::MouseArea {
            takes: [1, 0, 0],
            drag: true,
        },
    ));
    let area = WidgetRef(f.tree.widgets.len() - 1);
    f.frame(Input::default());
    let at = f.at(&input::surface(0, area.0));
    let drag = input::FileDrag {
        at,
        paths: vec!["/s/kick.wav".into()],
        dropped: false,
    };
    let over = |edits: &[Edit]| -> Vec<bool> {
        (edits.iter())
            .filter(|e| e.widget == area)
            .filter_map(|e| match e.to {
                Set::Drop { over, .. } => Some(over),
                _ => None,
            })
            .collect()
    };
    let enter = |f: &mut Face| {
        f.pointer(at, false, Mods::default());
        let page = (&f.tree, PageRef(0));
        input::files(&f.ui, 0, page, 1., &drag, &mut f.gesture)
    };
    assert_eq!(over(&enter(&mut f)), [true]);
    let mut gone = f.frame(Input::default());
    gone.extend(f.frame(Input::default()));
    assert_eq!(over(&gone), [false], "it heard the drag leave");
    assert_eq!(over(&enter(&mut f)), [true], "and hears the next one enter");
}

/// A native page's hover area is set while the pointer is over it and let
/// go when it leaves (Conflux shows its macros' assign toggles while the
/// row is hovered); its marker must be a surface the scene keeps.
#[test]
fn a_hover_area_answers_the_pointer_over_it() {
    let mut f = Face::new();
    let mut area = Widget::new(
        "native_ui tap 1 2",
        PageRef(0),
        Rect::new(300, 150, 60, 30),
        Kind::Button { momentary: true },
    );
    area.intercepts_mouse = false;
    f.tree.widgets.push(area);
    let n = WidgetRef(f.tree.widgets.len() - 1);
    f.frame(Input::default());
    let at = f.at(&input::surface(0, n.0));
    let inside = pt(at.x + 20., at.y + 10.);
    let mut edits = f.pointer(inside, false, Mods::default());
    edits.extend(f.pointer(inside, false, Mods::default()));
    edits.extend(f.pointer(pt(5., 5.), false, Mods::default()));
    edits.extend(f.pointer(pt(5., 5.), false, Mods::default()));
    let set: Vec<_> = (edits.iter())
        .filter(|e| e.widget == n)
        .map(|e| &e.to)
        .collect();
    assert_eq!(set, [&Set::Value(1.), &Set::Value(0.)]);
}

/// A page that rebuilds while a control is dragged moves every widget
/// after a changed one (Conflux shows its assign toggles beside the macro
/// being dragged): the drag goes on with the same control, and a held
/// tap still reports its release.
#[test]
fn a_drag_and_a_held_tap_survive_a_rebuild_that_moves_them() {
    let mut f = Face::new();
    if let Some(knob) = f.tree.widgets.first_mut() {
        knob.source_id = Some(32768);
    }
    let rect = Rect::new(250, 150, 40, 40);
    f.tree.widgets.push(Widget::new(
        "native_ui tap 1 2",
        PageRef(0),
        rect,
        Kind::Button { momentary: true },
    ));
    let tap = f.tree.widgets.len() - 1;
    f.frame(Input::default());
    let knob = f.at(&input::surface(0, 0));
    let held = f.at(&input::surface(0, tap));
    // The knob: pressed, then the page puts a label before it.
    f.pointer(knob, true, Mods::default());
    f.pointer(pt(knob.x, knob.y - 20.), true, Mods::default());
    let label = Widget::new("", PageRef(0), Rect::new(0, 280, 10, 10), Kind::Label);
    f.tree.widgets.insert(0, label.clone());
    f.pointer(pt(knob.x, knob.y - 40.), true, Mods::default());
    f.pointer(pt(knob.x, knob.y - 40.), false, Mods::default());
    f.frame(Input::default());
    assert_eq!(
        f.value(1),
        20.,
        "the knob, now widget 1, went on to 40 points up"
    );
    assert!(!f.gesture.held(), "and let go");
    // The tap: held, the page puts another label before it, let go.
    let mut edits = f.pointer(held, true, Mods::default());
    edits.extend(f.pointer(held, true, Mods::default()));
    f.tree.widgets.insert(0, label);
    edits.extend(f.pointer(held, false, Mods::default()));
    edits.extend(f.frame(Input::default()));
    let moved = WidgetRef(tap + 2);
    let set: Vec<_> = (edits.iter())
        .filter(|e| e.widget == WidgetRef(tap + 1) || e.widget == moved)
        .map(|e| (e.widget, &e.to))
        .collect();
    assert_eq!(
        set,
        [
            (WidgetRef(tap + 1), &Set::Value(1.)),
            (moved, &Set::Value(0.))
        ]
    );
}

/// A menu floated open closes when the page hides its control, rather than
/// pick for whatever widget takes its place.
#[test]
fn an_open_menu_closes_when_its_control_is_hidden() {
    let mut f = Face::new();
    f.frame(Input::default());
    f.click(&input::surface(0, 2), Mods::default());
    assert_eq!(f.gesture.menu, Some(2));
    if let Some(menu) = f.tree.widgets.get_mut(2) {
        menu.hidden = true;
    }
    f.frame(Input::default());
    assert_eq!(f.gesture.menu, None);
}

/// A hover area hidden while the pointer is over it hears the pointer
/// leave, so the page does not stay hovered.
#[test]
fn a_hover_area_hidden_under_the_pointer_hears_it_leave() {
    let mut f = Face::new();
    let mut area = Widget::new(
        "native_ui tap 1 2",
        PageRef(0),
        Rect::new(300, 150, 60, 30),
        Kind::Button { momentary: true },
    );
    area.intercepts_mouse = false;
    f.tree.widgets.push(area);
    let n = f.tree.widgets.len() - 1;
    f.frame(Input::default());
    let at = f.at(&input::surface(0, n));
    let inside = pt(at.x + 20., at.y + 10.);
    let mut edits = f.pointer(inside, false, Mods::default());
    edits.extend(f.pointer(inside, false, Mods::default()));
    if let Some(w) = f.tree.widgets.get_mut(n) {
        w.hidden = true;
    }
    edits.extend(f.pointer(inside, false, Mods::default()));
    edits.extend(f.pointer(inside, false, Mods::default()));
    let set: Vec<_> = (edits.iter())
        .filter(|e| e.widget == WidgetRef(n))
        .map(|e| &e.to)
        .collect();
    assert_eq!(set, [&Set::Value(1.), &Set::Value(0.)]);
}

#[test]
fn a_replacement_tap_at_the_same_panel_offset_does_not_hear_the_release() {
    let mut f = Face::new();
    let left = f.tree.widgets.len();
    for x in [10, 210] {
        f.tree.widgets.push(Widget::new(
            "",
            PageRef(0),
            Rect::new(x, 200, 150, 80),
            Kind::Panel,
        ));
    }
    let tap = f.tree.widgets.len();
    for parent in [left, left + 1] {
        let mut area = Widget::new(
            "native_ui tap 1 2",
            PageRef(0),
            Rect::new(10, 10, 40, 20),
            Kind::Button { momentary: true },
        );
        area.parent = Some(WidgetRef(parent));
        f.tree.widgets.push(area);
    }
    f.frame(Input::default());
    let at = f.at(&input::surface(0, tap));
    let mut press = f.pointer(at, true, Mods::default());
    press.extend(f.pointer(at, true, Mods::default()));
    assert!(
        press
            .iter()
            .any(|e| e.widget == WidgetRef(tap) && e.to == Set::Value(1.))
    );

    f.tree.widgets.remove(tap);
    let mut release = f.pointer(at, false, Mods::default());
    release.extend(f.frame(Input::default()));
    assert!(release.is_empty(), "{release:?}");
}

#[test]
fn an_entry_keeps_its_focus_and_target_if_the_tree_changes_just_after_opening() {
    let mut f = Face::new();
    let a = f.tree.widgets.len() - 1;
    f.tree.widgets[a].text = "first".into();
    f.tree.widgets[a].source_id = Some(1);
    let b = a + 1;
    let mut second = Widget::new(
        "@second",
        PageRef(0),
        Rect::new(230, 100, 80, 18),
        Kind::TextEdit,
    );
    second.text = "second".into();
    second.source_id = Some(2);
    f.tree.widgets.push(second);
    f.frame(Input::default());
    f.click(&input::surface(0, b), Mods::default());
    let focus =
        f.ui.focus_key()
            .expect("the open entry is focused")
            .to_owned();

    // The next read sees A at B's old index, before it has revisited the open entry.
    f.tree.widgets.insert(
        a,
        Widget::new("", PageRef(0), Rect::new(0, 280, 10, 10), Kind::Label),
    );
    f.frame(Input {
        text: "!".into(),
        ..Input::default()
    });
    assert_eq!(f.ui.focus_key(), Some(focus.as_str()));
    let mut edits = f.frame(Input {
        keys: vec![KeyPress {
            key: Key::Enter,
            mods: Mods::default(),
        }],
        ..Input::default()
    });
    edits.extend(f.frame(Input::default()));
    assert_eq!(
        edits.iter().map(|e| (e.widget, &e.to)).collect::<Vec<_>>(),
        [(WidgetRef(b + 1), &Set::Text("second!".into()))]
    );
    assert_eq!(f.tree.widgets[b].text, "first");
}

#[test]
fn a_hidden_hover_area_in_another_panel_does_not_hear_the_other_hovered() {
    let mut f = Face::new();
    let left = f.tree.widgets.len();
    for x in [10, 210] {
        f.tree.widgets.push(Widget::new(
            "",
            PageRef(0),
            Rect::new(x, 200, 150, 80),
            Kind::Panel,
        ));
    }
    let first = f.tree.widgets.len();
    for (i, parent) in [left, left + 1].into_iter().enumerate() {
        let mut area = Widget::new(
            "native_ui hover",
            PageRef(0),
            Rect::new(10, 10, 40, 20),
            Kind::Button { momentary: true },
        );
        area.parent = Some(WidgetRef(parent));
        area.intercepts_mouse = false;
        area.hidden = i == 1;
        f.tree.widgets.push(area);
    }
    let hidden = first + 1;
    f.frame(Input::default());
    let at = f.at(&input::surface(0, first));
    let inside = pt(at.x + 10., at.y + 10.);
    let mut edits = f.pointer(inside, false, Mods::default());
    edits.extend(f.pointer(inside, false, Mods::default()));
    assert!(
        edits
            .iter()
            .any(|e| e.widget == WidgetRef(first) && e.to == Set::Value(1.))
    );
    assert!(
        edits.iter().all(|e| e.widget != WidgetRef(hidden)),
        "hidden sibling in another panel got hover edits: {edits:?}"
    );
}

#[test]
fn binding_param_knob_drag_preserves_fractional_real_value() {
    let mut f = Face::new();
    let mut knob = Widget::new(
        "cutoff",
        PageRef(0),
        Rect::new(260, 10, 40, 40),
        Kind::Knob {
            range: Range {
                min: 0.0,
                max: 1.0,
                default: 0.5,
                step: None,
            },
            display: model::Display::default(),
        },
    );
    knob.binding = model::Binding::Param(model::ParamBinding::with_map(
        model::ir::Scope::Group(0),
        model::ir::ParamAddr::FilterCutoff { insert: 0 },
        model::ParamMap::Exponential {
            min: 20.0,
            max: 20_000.0,
        },
    ));
    let n = f.tree.widgets.len();
    f.tree.widgets.push(knob);
    f.frame(Input::default());
    let start = f.at(&input::surface(0, n));
    let mut edits = f.pointer(start, true, Mods::default());
    edits.extend(f.pointer(pt(start.x, start.y - 30.0), true, Mods::default()));
    edits.extend(f.pointer(pt(start.x, start.y - 30.0), false, Mods::default()));
    edits.extend(f.frame(Input::default()));
    let moved = edits
        .iter()
        .find_map(|e| match (e.widget == WidgetRef(n), &e.to) {
            (true, Set::Value(v)) => Some(*v),
            _ => None,
        });
    assert!(
        moved.is_some_and(|v| v > 0.0 && v < 1.0),
        "expected fractional value in (0, 1), got {edits:?}"
    );
    assert!(
        matches!(
            f.tree.widgets.get(n).and_then(|w| w.value.as_ref()),
            Some(model::Value::Real(v)) if *v > 0.0 && *v < 1.0
        ),
        "Binding::Param widget must keep Value::Real without rounding to integer"
    );
}
