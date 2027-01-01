//! Large imported pages: a change must reach only the controls around it.

use std::time::Instant;

use kontra_ui_model::{Display, Range, Rect, Value, Widget, WidgetRef, ZOrder};
use morf::prelude::{Input, Size as ViewSize, Vec2};
use morf::{Pixmap, SoftwareRenderer};

use super::*;

const PAGE: (u32, u32) = (1200, 800);
const SECTION: usize = 40;

/// How a format nests its controls: one flat paint order (KSP, `.nckp`) or
/// clipping panels that own their children (UVI and native pages).
#[derive(Clone, Copy, Debug, PartialEq)]
enum Shape {
    Flat,
    Panels,
    Scrolled,
}

fn control(i: usize, at: (usize, usize)) -> Widget {
    let range = Range {
        min: 0.,
        max: 100.,
        default: 0.,
        step: None,
    };
    let display = Display::default();
    let kind = match i % 4 {
        0 => Kind::Knob { range, display },
        1 => Kind::Button { momentary: false },
        2 => Kind::ValueEdit {
            range,
            display,
            arrows: true,
        },
        _ => Kind::Label,
    };
    let mut w = Widget::new(
        format!("c{i}"),
        PageRef(0),
        Rect::new(at.0 as i32, at.1 as i32, 26, 18),
        kind,
    );
    w.text = format!("c{i}");
    w.value = Some(Value::Real((i % 100) as f64));
    w
}

/// `n` mixed controls, in sections of [`SECTION`], with a level meter last.
fn big_page(n: usize, shape: Shape) -> Interface {
    let mut tree = Interface {
        z_order: if shape == Shape::Flat {
            ZOrder::Global
        } else {
            ZOrder::SiblingLocal
        },
        stock_skin: model::StockSkin::Classic,
        ..Default::default()
    };
    tree.pages.push(model::Page {
        size: model::Size {
            width: f64::from(PAGE.0),
            height: f64::from(PAGE.1),
        },
        ..Default::default()
    });
    let across = 8;
    for s in 0..n.div_ceil(SECTION) {
        let (px, py) = ((s % 5) * 238, (s / 5) * 104 % 700);
        let panel = (shape != Shape::Flat).then(|| {
            let mut p = Widget::new(
                format!("panel{s}"),
                PageRef(0),
                Rect::new(px as i32, py as i32, 236, 102),
                Kind::Panel,
            );
            if shape == Shape::Scrolled && s == 0 {
                p.viewport = Some([0, 0]);
            }
            tree.widgets.push(p);
            WidgetRef(tree.widgets.len() - 1)
        });
        for k in 0..SECTION.min(n - s * SECTION) {
            let at = ((k % across) * 29 + 2, (k / across) * 20 + 2);
            let at = if panel.is_some() {
                at
            } else {
                (at.0 + px, at.1 + py)
            };
            let mut w = control(s * SECTION + k, at);
            w.parent = panel;
            tree.widgets.push(w);
        }
    }
    tree.widgets.push(Widget::new(
        "meter",
        PageRef(0),
        Rect::new(1180, 10, 12, 200),
        Kind::LevelMeter {
            orientation: model::Orientation::Vertical,
            channel: Some(0),
            bus: None,
        },
    ));
    assert_eq!(tree.validate(), Ok(()));
    tree
}

struct Editor {
    ui: Ui,
    pics: Pictures,
    index: PageIndex,
    rev: u64,
    input: Input,
    level: f64,
    renderer: SoftwareRenderer,
    /// Repainted frame by frame, only where the renderer saw damage.
    target: Pixmap,
    look: Presentation,
}

#[derive(Default)]
struct Took {
    assemble: f64,
    layout: f64,
}

impl Editor {
    /// Accessibility is on from the start: turning it on later redraws
    /// everything, which would hide a stale drawing.
    fn new(tree: &Interface) -> Self {
        let mut ui = crate::ui();
        ui.set_accessibility(true);
        Self {
            ui,
            pics: Pictures::new(Box::new(|_| None)),
            index: PageIndex::build(0, tree, PageRef(0)),
            rev: 1,
            input: Input::default(),
            level: 0.,
            renderer: SoftwareRenderer::new(PAGE.0, PAGE.1),
            target: Pixmap::new(PAGE.0, PAGE.1),
            look: Presentation::Original,
        }
    }

    /// Lays out one frame, returning the widgets built and the time taken.
    fn frame(&mut self, tree: &Interface) -> (usize, Took) {
        let size = ViewSize::new(PAGE.0 as f32, PAGE.1 as f32);
        self.ui.begin_frame(self.input.clone(), size, 1. / 60.);
        let level = [[Shown {
            level: self.level,
            ..Shown::default()
        }; 2]];
        let t = Instant::now();
        let (el, built) = page_as_flashed_exact_indexed(
            &mut self.ui,
            0,
            tree,
            &self.index,
            self.rev,
            &mut self.pics,
            (1., &level),
            self.look,
            None,
        );
        let assemble = t.elapsed().as_secs_f64();
        let t = Instant::now();
        let _ = self.ui.end_frame(el);
        let layout = t.elapsed().as_secs_f64();
        (built, Took { assemble, layout })
    }

    /// The next frame is told that only `widgets` changed.
    fn touch(&mut self, widgets: &[WidgetRef]) {
        (self.index).note_touched(self.rev, self.rev + 1, widgets.iter().copied());
        self.rev += 1;
    }

    fn structural(&mut self, tree: &Interface) {
        self.index.rebuild(0, tree, PageRef(0));
        self.rev += 1;
    }
}

fn median(mut v: Vec<f64>) -> f64 {
    v.sort_by(f64::total_cmp);
    v[v.len() / 2] * 1e6
}

/// Prints what each kind of change costs on a large page (`--release`).
#[test]
#[ignore = "timing; prints a table"]
fn what_a_change_costs_on_a_large_page() {
    const FRAMES: usize = 120;
    println!(
        "| page | change | built | assemble us | layout us | diff us | total us | damage px |"
    );
    println!("|---|---|---|---|---|---|---|---|");
    for (shape, n) in [
        (Shape::Flat, 400),
        (Shape::Flat, 1200),
        (Shape::Panels, 1200),
        (Shape::Scrolled, 1200),
    ] {
        for change in ["idle", "drag", "meter", "hover", "hide/show"] {
            let mut tree = big_page(n, shape);
            let mut ed = Editor::new(&tree);
            ed.ui.set_accessibility(false);
            let moved = nth(&tree, 0, |k| matches!(k, Kind::Knob { .. }));
            let edit = |k| nth(&tree, k, |k| matches!(k, Kind::ValueEdit { .. }));
            let hovers = [edit(0), edit(25)];
            for _ in 0..4 {
                let _ = ed.frame(&tree);
                ed.renderer
                    .prepare_scaled(ed.ui.scene(), 1., PAGE.0, PAGE.1);
            }
            let (mut a, mut l, mut d, mut t) = (vec![], vec![], vec![], vec![]);
            let (mut built, mut area) = (0, 0.);
            for f in 0..FRAMES {
                match change {
                    "drag" => {
                        tree.widgets[moved.0].value = Some(Value::Real((f % 97) as f64));
                        ed.touch(&[moved]);
                    }
                    "meter" => ed.level = (f % 50) as f64 / 50.,
                    "hover" => {
                        let r = tree.page_rect(hovers[f % 2]);
                        ed.input.pointer.pos = Some(Vec2::new(r.x as f32 + 4., r.y as f32 + 4.));
                    }
                    "hide/show" => {
                        tree.widgets[moved.0].hidden = f % 2 == 0;
                        ed.structural(&tree);
                    }
                    _ => {}
                }
                let (b, took) = ed.frame(&tree);
                let s = Instant::now();
                ed.renderer
                    .prepare_scaled(ed.ui.scene(), 1., PAGE.0, PAGE.1);
                let diff = s.elapsed().as_secs_f64();
                built += b;
                area += ed
                    .renderer
                    .last_damage_rects()
                    .iter()
                    .map(|r| f64::from(r.w * r.h))
                    .sum::<f64>();
                a.push(took.assemble);
                l.push(took.layout);
                d.push(diff);
                t.push(took.assemble + took.layout + diff);
            }
            println!(
                "| {shape:?} {n} | {change} | {:.1} | {:.1} | {:.1} | {:.1} | {:.1} | {:.0} |",
                built as f64 / FRAMES as f64,
                median(a),
                median(l),
                median(d),
                median(t),
                area / FRAMES as f64,
            );
        }
    }
}

/// The `k`th control of the page whose kind is `of`.
fn nth(tree: &Interface, k: usize, of: impl Fn(&Kind) -> bool) -> WidgetRef {
    let at = (tree.widgets.iter().enumerate())
        .filter(|(_, w)| of(&w.kind))
        .nth(k)
        .map(|(i, _)| i);
    WidgetRef(at.expect("the page has one"))
}

/// What the user sees, can press and can have read out.
#[derive(PartialEq)]
struct Seen {
    pixels: Vec<u8>,
    targets: Vec<morf::HitTarget>,
    controls: Vec<(morf::dsl::Id, morf::prelude::Rect, String, bool)>,
}

impl Editor {
    fn seen(&mut self) -> Seen {
        (self.renderer).render_scene_scaled(self.ui.scene(), 1., &mut self.target);
        Seen {
            pixels: self.target.data().to_vec(),
            targets: self.ui.hit_targets(),
            controls: (self.ui.access_nodes().iter())
                .map(|n| (n.id, n.rect, n.a11y.name.to_string(), n.disabled))
                .collect(),
        }
    }

    fn drawings(&self) -> std::collections::HashSet<u64> {
        self.ui.scene().keyed.iter().map(|k| k.drawing).collect()
    }
}

/// After every kind of change, the page kept from frame to frame must equal
/// one drawn from nothing: same pixels, press targets and accessible controls.
#[test]
fn a_kept_page_equals_a_fresh_one_after_every_change() {
    for shape in [Shape::Flat, Shape::Panels, Shape::Scrolled] {
        let mut tree = big_page(200, shape);
        let mut kept = Editor::new(&tree);
        let _ = kept.frame(&tree);
        let knob = |t: &Interface, k| nth(t, k, |k| matches!(k, Kind::Knob { .. }));
        for step in 0..22usize {
            let at = knob(&tree, step * 7 % 40);
            match step % 11 {
                0 => {
                    tree.widgets[at.0].value = Some(Value::Real(77.));
                    kept.touch(&[at]);
                }
                1 => {
                    let label = nth(&tree, step, |k| matches!(k, Kind::Label));
                    tree.widgets[label.0].text = format!("now {step}");
                    kept.touch(&[label]);
                }
                2 => {
                    tree.widgets[at.0].hidden = true;
                    kept.structural(&tree);
                }
                3 => {
                    for w in &mut tree.widgets {
                        w.hidden = false;
                    }
                    kept.structural(&tree);
                }
                4 => {
                    // Everything behind it moves up one number.
                    let n = nth(&tree, 30, |k| matches!(k, Kind::Button { .. }));
                    tree.widgets.remove(n.0);
                    for w in &mut tree.widgets {
                        if let Some(p) = w.parent.as_mut().filter(|p| p.0 > n.0) {
                            p.0 -= 1;
                        }
                    }
                    kept.structural(&tree);
                }
                5 => {
                    let mut w = control(4, (500 + step, 300));
                    w.name = format!("added{step}");
                    tree.widgets.push(w);
                    kept.structural(&tree);
                }
                6 => {
                    // Over its neighbour, and out of its panel.
                    tree.widgets[at.0].rect.x += 9.;
                    tree.widgets[at.0].rect.y -= 30.;
                    tree.widgets[at.0].rect.height += 60.;
                    kept.structural(&tree);
                }
                7 => {
                    // Unannounced: only the revision says something changed.
                    tree.widgets[at.0].opacity = 0.5;
                    tree.widgets[at.0].tooltip = "half".into();
                    kept.rev += 1;
                }
                8 => kept.level = 0.7,
                9 => {
                    let n = nth(&tree, 6, |k| matches!(k, Kind::ValueEdit { .. }));
                    let r = tree.page_rect(n);
                    kept.input.pointer.pos = Some(Vec2::new(r.x as f32 + 4., r.y as f32 + 4.));
                }
                _ => {
                    kept.input.pointer.pos = None;
                    if let Some(v) = tree.widgets.iter_mut().find_map(|w| w.viewport.as_mut()) {
                        v[1] = 5;
                        kept.structural(&tree);
                    }
                }
            }
            // The pointer lights a control the frame after it lands.
            let _ = kept.frame(&tree);
            let _ = kept.frame(&tree);
            let mut fresh = Editor::new(&tree);
            (fresh.input, fresh.level) = (kept.input.clone(), kept.level);
            for _ in 0..3 {
                let _ = fresh.frame(&tree);
            }
            let (kept, fresh) = (kept.seen(), fresh.seen());
            assert!(!kept.controls.is_empty() && !kept.targets.is_empty());
            assert!(kept.pixels == fresh.pixels, "{shape:?} step {step}: pixels");
            assert!(
                kept.targets == fresh.targets,
                "{shape:?} step {step}: targets"
            );
            assert!(
                kept.controls == fresh.controls,
                "{shape:?} step {step}: accessible controls"
            );
        }
    }
}

/// One moved, hidden or added control redraws its own group; the rest of the
/// page keeps the drawings the renderer already knows.
#[test]
fn a_change_redraws_only_the_group_around_it() {
    for shape in [Shape::Flat, Shape::Panels, Shape::Scrolled] {
        let mut tree = big_page(1200, shape);
        let mut ed = Editor::new(&tree);
        let _ = ed.frame(&tree);
        let _ = ed.frame(&tree);
        let knob = nth(&tree, 50, |k| matches!(k, Kind::Knob { .. }));
        let redrawn = |ed: &mut Editor, tree: &Interface| {
            let before = ed.drawings();
            let (built, _) = ed.frame(tree);
            let after = ed.drawings();
            assert!(after.len() > 20, "{shape:?}: {} groups", after.len());
            (built, after.difference(&before).count())
        };
        assert_eq!(redrawn(&mut ed, &tree), (0, 0), "{shape:?}: idle");

        tree.widgets[knob.0].value = Some(Value::Real(3.));
        ed.touch(&[knob]);
        assert_eq!(redrawn(&mut ed, &tree), (1, 1), "{shape:?}: turn a knob");

        ed.level = 0.5;
        assert_eq!(redrawn(&mut ed, &tree), (1, 1), "{shape:?}: meter");

        tree.widgets[knob.0].hidden = true;
        ed.structural(&tree);
        let (built, drawn) = redrawn(&mut ed, &tree);
        assert!(built == 0 && drawn <= 3, "{shape:?}: hide {built} {drawn}");

        let mut extra = control(0, (3, 3));
        extra.name = "extra".into();
        tree.widgets.push(extra);
        ed.structural(&tree);
        let (built, drawn) = redrawn(&mut ed, &tree);
        assert!(built == 1 && drawn <= 3, "{shape:?}: add {built} {drawn}");
    }
}

/// A new index never takes another instrument's groups for its own, although
/// both pages hold the same widgets. Groups that do look alike may still share
/// a drawing: MORF compares what the memos built.
#[test]
fn another_instrument_with_the_same_widgets_keeps_no_group() {
    let mut tree = big_page(80, Shape::Flat);
    let mut ed = Editor::new(&tree);
    let keys = |ed: &mut Editor, tree: &Interface| {
        let _ = ed.frame(tree);
        let cache = ed.index.render_cache.lock().expect("one thread");
        cache.group_keys.clone()
    };
    let before = keys(&mut ed, &tree);
    assert_eq!(keys(&mut ed, &tree), before);
    tree.assets.push(model::Asset {
        path: "other.png".into(),
        kind: model::AssetKind::BitmapFont,
    });
    ed.index = PageIndex::build(0, &tree, PageRef(0));
    let after = keys(&mut ed, &tree);
    assert_eq!(after.len(), before.len());
    assert!(after.iter().all(|k| !before.contains(k)));
}

/// `kept` shows what an editor opened on `tree` now would show.
fn assert_like_fresh(kept: &mut Editor, tree: &Interface, what: &str) {
    let mut fresh = Editor::new(tree);
    (fresh.input, fresh.level, fresh.look) = (kept.input.clone(), kept.level, kept.look);
    for e in [&mut *kept, &mut fresh] {
        for _ in 0..3 {
            let _ = e.frame(tree);
        }
    }
    assert!(kept.seen() == fresh.seen(), "{what}");
}

fn redrawn(ed: &mut Editor, tree: &Interface) -> (usize, usize) {
    let before = ed.drawings();
    let (built, _) = ed.frame(tree);
    (built, ed.drawings().difference(&before).count())
}

fn blank() -> Interface {
    let mut tree = big_page(0, Shape::Panels);
    tree.widgets.clear();
    tree
}

fn put(tree: &mut Interface, name: &str, at: [i32; 4], kind: Kind) -> WidgetRef {
    let rect = Rect::new(at[0], at[1], at[2] as u32, at[3] as u32);
    let mut w = Widget::new(name, PageRef(0), rect, kind);
    w.text = name.into();
    tree.widgets.push(w);
    WidgetRef(tree.widgets.len() - 1)
}

fn playing_at(cursor_us: i64) -> model::Waveform {
    model::Waveform {
        zone: 0,
        flags: 0,
        cursor_us,
        table: vec![],
        highlighted: None,
        midi_start_note: 0,
        peaks: vec![],
        length_us: 10,
        xray: false,
        density: vec![],
        frames: vec![],
        frame: 0,
        alpha: [None; 5],
    }
}

/// Each field the drawing reads reaches the signature that guards it.
#[test]
fn every_drawn_field_invalidates_its_widget() {
    let range = Range {
        min: 0.,
        max: 9.,
        default: 0.,
        step: None,
    };
    let table = Kind::Table {
        columns: 4,
        range,
        bipolar: false,
        cells: vec![0.; 4],
        steps_shown: None,
    };
    let edit = Kind::ValueEdit {
        range,
        display: Display::default(),
        arrows: false,
    };
    let slider = Kind::Slider {
        range,
        orientation: model::Orientation::Vertical,
    };
    let xy = Kind::Xy {
        cursors: 1,
        sensitivity: [None; 2],
        mouse_mode: None,
    };
    let wavetable = Kind::Wavetable {
        three_d: false,
        parallax: [0; 2],
    };
    type Change = fn(&mut Widget);
    const INK: model::Rgba = model::Rgba {
        r: 255,
        g: 0,
        b: 255,
        a: 255,
    };
    let cases: [(&str, Kind, Change); 13] = [
        ("cursor", Kind::Waveform, |w| {
            w.waveform = Some(playing_at(5));
        }),
        ("bipolar", table.clone(), |w| {
            if let Kind::Table { bipolar, .. } = &mut w.kind {
                *bipolar = true;
            }
        }),
        ("columns", table.clone(), |w| {
            if let Kind::Table { columns, .. } = &mut w.kind {
                *columns = 8;
            }
        }),
        ("steps", table, |w| {
            if let Kind::Table { steps_shown, .. } = &mut w.kind {
                *steps_shown = Some(2);
            }
        }),
        ("arrows", edit.clone(), |w| {
            if let Kind::ValueEdit { arrows, .. } = &mut w.kind {
                *arrows = true;
            }
        }),
        ("outline", edit.clone(), |w| {
            w.colors.outline = Some(INK);
        }),
        ("arrow", Kind::Menu { items: vec![] }, |w| {
            w.colors.arrow = Some(INK);
        }),
        ("wave cursor", Kind::Waveform, |w| {
            w.colors.wave_cursor = Some(INK);
        }),
        ("unit", edit, |w| {
            if let Kind::ValueEdit { display, .. } = &mut w.kind {
                display.unit = "Hz".into();
            }
        }),
        ("turned", slider.clone(), |w| {
            if let Kind::Slider { orientation, .. } = &mut w.kind {
                *orientation = model::Orientation::Horizontal;
            }
        }),
        ("cursors", xy, |w| {
            if let Kind::Xy { cursors, .. } = &mut w.kind {
                *cursors = 2;
            }
        }),
        ("3d", wavetable, |w| {
            if let Kind::Wavetable { three_d, .. } = &mut w.kind {
                *three_d = true;
            }
        }),
        ("initial", slider, |w| w.initial_value = 6.),
    ];
    for (name, kind, change) in cases {
        for look in [Presentation::Original, Presentation::Kontra] {
            let mut tree = blank();
            let n = put(&mut tree, name, [10, 10, 80, 60], kind.clone());
            tree.widgets[n.0].waveform = Some(playing_at(1));
            let mut ed = Editor::new(&tree);
            ed.look = look;
            let _ = ed.frame(&tree);
            let keys = |ed: &Editor| ed.index.render_cache.lock().unwrap().group_keys.clone();
            let before = keys(&ed);
            change(&mut tree.widgets[n.0]);
            ed.touch(&[n]);
            let _ = ed.frame(&tree);
            assert_ne!(keys(&ed), before, "{name} {look:?}");
            assert_like_fresh(&mut ed, &tree, &format!("{name} {look:?}"));
        }
    }
}

/// On a page whose top rows lie above 0, a control that moves into a panel
/// at the page's corner stands in the panel, not on the page.
#[test]
fn a_control_moved_into_a_panel_is_placed_in_it() {
    let mut tree = blank();
    tree.pages[0].background.above = 68;
    let panel = put(&mut tree, "panel", [0, 0, 300, 200], Kind::Panel);
    let button = Kind::Button { momentary: false };
    let n = put(&mut tree, "b", [10, 20, 40, 20], button);
    let mut ed = Editor::new(&tree);
    let _ = ed.frame(&tree);
    for parent in [Some(panel), None] {
        tree.widgets[n.0].parent = parent;
        ed.structural(&tree);
        assert_like_fresh(&mut ed, &tree, &format!("parent {parent:?}"));
    }
}

/// Scrolling moves the view and leaves its rows' drawings alone; content that
/// grows is reachable to its new end.
#[test]
fn a_scroll_view_moves_and_grows_without_redrawing_its_rows() {
    let mut tree = blank();
    let view = put(&mut tree, "view", [20, 20, 200, 200], Kind::Panel);
    tree.widgets[view.0].viewport = Some([0, 0]);
    for i in 0..200 {
        let n = put(
            &mut tree,
            &format!("row{i}"),
            [0, i * 20, 180, 18],
            Kind::Label,
        );
        tree.widgets[n.0].parent = Some(view);
    }
    let mut ed = Editor::new(&tree);
    for _ in 0..3 {
        let _ = ed.frame(&tree);
    }
    tree.widgets[view.0].viewport = Some([0, 60]);
    ed.structural(&tree);
    let (built, _) = redrawn(&mut ed, &tree);
    assert!(built <= 1, "scrolling built {built}");
    assert_like_fresh(&mut ed, &tree, "scrolled");

    let n = put(&mut tree, "last", [0, 6000, 180, 18], Kind::Label);
    tree.widgets[n.0].parent = Some(view);
    ed.structural(&tree);
    assert_like_fresh(&mut ed, &tree, "grown");
    tree.widgets[view.0].rect.height = 320.;
    ed.structural(&tree);
    assert_like_fresh(&mut ed, &tree, "resized");
}

/// Hiding the first of many nameless controls renames none of the others.
#[test]
fn nameless_controls_keep_their_drawings_when_one_hides() {
    let mut tree = blank();
    for i in 0..300 {
        let n = put(
            &mut tree,
            "",
            [(i % 20) * 50, (i / 20) * 24, 40, 20],
            Kind::Label,
        );
        tree.widgets[n.0].text = "x".into();
    }
    let mut ed = Editor::new(&tree);
    let _ = ed.frame(&tree);
    let _ = ed.frame(&tree);
    for hidden in [true, false] {
        tree.widgets[0].hidden = hidden;
        ed.structural(&tree);
        let (built, drawn) = redrawn(&mut ed, &tree);
        assert!(built == 0 && drawn <= 3, "hidden {hidden}: {built} {drawn}");
        assert_like_fresh(&mut ed, &tree, "nameless");
    }
}

/// A mixer's meters move without redrawing the strips they sit in.
#[test]
fn meters_redraw_alone() {
    let mut tree = blank();
    for i in 0..24 {
        let strip = put(
            &mut tree,
            &format!("s{i}"),
            [i * 48, 0, 46, 400],
            Kind::Panel,
        );
        for k in 0..6 {
            let n = put(
                &mut tree,
                &format!("s{i}l{k}"),
                [2, k * 20, 30, 18],
                Kind::Label,
            );
            tree.widgets[n.0].parent = Some(strip);
        }
        let meter = Kind::LevelMeter {
            orientation: model::Orientation::Vertical,
            channel: Some(0),
            bus: None,
        };
        let n = put(&mut tree, &format!("s{i}m"), [36, 150, 8, 200], meter);
        tree.widgets[n.0].parent = Some(strip);
    }
    let mut ed = Editor::new(&tree);
    let _ = ed.frame(&tree);
    let _ = ed.frame(&tree);
    ed.level = 0.6;
    assert_eq!(redrawn(&mut ed, &tree), (24, 24));
    assert_eq!(redrawn(&mut ed, &tree), (0, 0));
    for g in &ed.index.groups {
        let meters = (g.covers.iter())
            .filter(|s| ed.index.meter_slots.contains(s))
            .count();
        assert!(meters == 0 || meters == g.covers.len());
    }
    assert_like_fresh(&mut ed, &tree, "meters");
}

/// In KONTRA's look a picture stands for a menu: a new choice changes the
/// picture's words, and only them.
#[test]
fn words_spelled_for_a_menu_follow_its_choice() {
    let mut tree = big_page(400, Shape::Flat);
    let item = |value: i32, text: &str| model::MenuItem {
        text: text.into(),
        value,
        visible: true,
    };
    let items = vec![item(0, "Hall"), item(1, "Plate")];
    let menu = put(&mut tree, "menu", [700, 500, 90, 20], Kind::Menu { items });
    tree.widgets[menu.0].value = Some(Value::Integer(0));
    let word = put(&mut tree, "word", [700, 540, 90, 20], Kind::Label);
    tree.widgets[word.0].shows = Some(menu);
    tree.widgets[word.0].spells = Some(menu);
    let mut ed = Editor::new(&tree);
    ed.look = Presentation::Kontra;
    let _ = ed.frame(&tree);
    let _ = ed.frame(&tree);
    tree.widgets[menu.0].value = Some(Value::Integer(1));
    ed.touch(&[menu]);
    let (built, drawn) = redrawn(&mut ed, &tree);
    assert!(built == 2 && drawn <= 2, "{built} {drawn}");
    assert_like_fresh(&mut ed, &tree, "spelled");
}

/// A menu drawn from a plain strip has hover and pressed frames too.
#[test]
fn a_pictured_menu_reacts_to_the_pointer() {
    let mut tree = blank();
    tree.assets.push(model::Asset {
        path: "menu.png".into(),
        kind: model::AssetKind::Image(model::ImageMeta {
            frames: 6,
            ..Default::default()
        }),
    });
    let n = put(&mut tree, "m", [9, 9, 50, 20], Kind::Menu { items: vec![] });
    (tree.widgets[n.0].images).push(model::ImageUse::new(model::AssetRef(0), Role::Strip));
    assert!(index::is_pointer_reactive(&tree.widgets[n.0]));
}
