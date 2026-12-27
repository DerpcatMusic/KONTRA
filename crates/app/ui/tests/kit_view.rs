//! Adaptive tests for generic kit-view primitives:
//! - G8 (`HitShape::Alpha`): solid pixels hit, transparent/shadow pixels fall through
//! - G7 (`Binding::Note` + `VelocityFrom`): click position determines MIDI velocity
//! - G6 (`Binding::Rebuild` + `context_menu`): right-click opens swap menu, selection emits Rebuild
//! - Hover/hit highlights: hovering solid pixels changes rendered pixels; hovering shadow does not

#![allow(clippy::unwrap_used, clippy::indexing_slicing)]

use std::collections::HashMap;
use std::sync::Arc;

use kontra_ui::input::{self, Gesture, Set};
use kontra_ui::{Pictures, ui, view};
use kontra_ui_model::{
    self as model, Asset, AssetKind, AssetRef, Binding, HitShape, ImageMeta, ImageUse, Interface,
    Kind, MenuItem, Page, PageRef, Rect, Role, Size, Source, StripMode, Value, VelocityFrom,
    Widget, WidgetRef, ZOrder,
};
use morf::prelude::{Button, Buttons, Input, PointerInput, Vec2 as Point};

fn pointer_for(ui: &morf::prelude::Ui, pos: Option<Point>, down: Buttons) -> PointerInput {
    let was = ui.last_buttons();
    let pressed = if !was.primary && down.primary {
        Some(Button::Primary)
    } else if !was.secondary && down.secondary {
        Some(Button::Secondary)
    } else {
        None
    };
    let released = if was.primary && !down.primary {
        Some(Button::Primary)
    } else if was.secondary && !down.secondary {
        Some(Button::Secondary)
    } else {
        None
    };
    PointerInput {
        pos,
        down,
        pressed,
        released,
        ..Default::default()
    }
}

fn encode_png(w: u32, h: u32, rgba: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    {
        let mut enc = png::Encoder::new(&mut out, w, h);
        enc.set_color(png::ColorType::Rgba);
        enc.set_depth(png::BitDepth::Eight);
        let mut writer = enc.write_header().unwrap();
        writer.write_image_data(rgba).unwrap();
    }
    out
}

/// Generates a square PNG containing a solid inner disc (alpha = 255), a
/// semi-transparent drop shadow ring (alpha = 120), and transparent corners (alpha = 0).
fn disc_png(size: u32, solid_r: f64, shadow_r: f64, rgb: [u8; 3]) -> Vec<u8> {
    let mut rgba = vec![0u8; (size * size * 4) as usize];
    let c = (f64::from(size) - 1.0) / 2.0;
    for y in 0..size {
        for x in 0..size {
            let d = (f64::from(x) - c).hypot(f64::from(y) - c);
            let idx = ((y * size + x) * 4) as usize;
            if d <= solid_r {
                rgba[idx..idx + 4].copy_from_slice(&[rgb[0], rgb[1], rgb[2], 255]);
            } else if d <= shadow_r {
                rgba[idx..idx + 4].copy_from_slice(&[0, 0, 0, 120]);
            }
        }
    }
    encode_png(size, size, &rgba)
}

fn solid_png(size: u32, rgb: [u8; 3], alpha: u8) -> Vec<u8> {
    let mut rgba = Vec::with_capacity((size * size * 4) as usize);
    for _ in 0..(size * size) {
        rgba.extend_from_slice(&[rgb[0], rgb[1], rgb[2], alpha]);
    }
    encode_png(size, size, &rgba)
}

/// Builds a two-drum kit interface where `front` (disc with drop shadow, z = 200)
/// overlaps `back` (solid square, z = 100), plus a swap menu linked to `front`.
fn overlapping_kit() -> (Interface, Pictures) {
    let mut files: HashMap<String, Vec<u8>> = HashMap::new();
    // Front drum: 100x100, solid disc radius 30 (alpha 255), shadow radius 45 (alpha 120), corners alpha 0.
    files.insert(
        "front.png".into(),
        disc_png(100, 30.0, 45.0, [180, 140, 80]),
    );
    // Back drum: 100x100, fully opaque (alpha 255).
    files.insert("back.png".into(), solid_png(100, [60, 90, 160], 255));
    // Highlight overlay for front drum: 40x40 white glow.
    files.insert("front_hi.png".into(), solid_png(40, [255, 255, 255], 200));

    let files = Arc::new(files);
    let read_files = Arc::clone(&files);
    let pictures = Pictures::new(Box::new(move |p: &str| read_files.get(p).cloned()));

    let asset = |path: &str, w: u32, h: u32| Asset {
        path: path.into(),
        kind: AssetKind::Image(ImageMeta {
            frames: 1,
            size: Some(Size {
                width: f64::from(w),
                height: f64::from(h),
            }),
            ..ImageMeta::default()
        }),
    };

    let page = PageRef(0);
    // Widget 0: back drum at (20, 20, 100, 100), z = 100, note 45.
    let mut back = Widget::new(
        "drum_back",
        page,
        Rect::new(20, 20, 100, 100),
        Kind::Button { momentary: true },
    );
    back.z = 100;
    back.hide.background = true;
    back.hide.title = true;
    back.highlight_boost = 48;
    back.images.push(
        ImageUse::new(AssetRef(1), Role::Background)
            .with_hit_shape(HitShape::Alpha { threshold: 220 }),
    );
    back.binding = Binding::Note {
        key: 45,
        velocity: VelocityFrom::Center,
    };

    // Widget 1: front drum at (60, 20, 100, 100), z = 200, note 38.
    // Overlaps `back` horizontally over x in [60, 120).
    // Front's center is at (110, 70); at (68, 70), distance from center is 42 (shadow alpha 120 < 220)
    // and inside `back` ([20, 120) x [20, 120))!
    // At (156, 24), distance from center is ~65 (corner alpha 0) and outside `back`!
    let mut front = Widget::new(
        "drum_front",
        page,
        Rect::new(60, 20, 100, 100),
        Kind::Button { momentary: true },
    );
    front.z = 200;
    front.hide.background = true;
    front.hide.title = true;
    front.images.push(
        ImageUse::new(AssetRef(0), Role::Background)
            .with_hit_shape(HitShape::Alpha { threshold: 220 }),
    );
    front.images.push(ImageUse {
        asset: AssetRef(2),
        role: Role::Highlight,
        frame: Some(0),
        part: 0,
        inset: [30.0, 30.0],
        strip_mode: StripMode::Fixed(0),
        hit_shape: HitShape::Rect,
    });
    front.binding = Binding::Note {
        key: 38,
        velocity: VelocityFrom::Center,
    };
    front.context_menu = Some(WidgetRef(2));

    // Widget 2: swap menu at (20, 140, 120, 24), z = 1000.
    let mut menu = Widget::new(
        "swap_front",
        page,
        Rect::new(20, 140, 120, 24),
        Kind::Menu {
            items: vec![
                MenuItem {
                    text: "Snare One".into(),
                    value: 0,
                    visible: true,
                },
                MenuItem {
                    text: "Snare Two".into(),
                    value: 1,
                    visible: true,
                },
            ],
        },
    );
    menu.z = 1000;
    menu.initial_value = 0.0;
    menu.value = Some(Value::Integer(0));
    menu.binding = Binding::Rebuild {
        option: "drum.Snare".into(),
        value: "S1".into(),
    };
    menu.rebuild_values = vec!["S1".into(), "S2".into()];

    let tree = Interface {
        source: Source::Kit,
        performance: true,
        z_order: ZOrder::Global,
        pages: vec![Page {
            name: "Kit".into(),
            size: Size {
                width: 240.0,
                height: 200.0,
            },
            ..Page::default()
        }],
        widgets: vec![back, front, menu],
        assets: vec![
            asset("front.png", 100, 100),
            asset("back.png", 100, 100),
            asset("front_hi.png", 40, 40),
        ],
        ..Interface::default()
    };
    tree.validate().unwrap();
    (tree, pictures)
}

fn step_frame(
    morf_ui: &mut morf::prelude::Ui,
    tree: &mut Interface,
    pics: &mut Pictures,
    g: &mut Gesture,
    pos: Option<Point>,
    buttons: Buttons,
) -> Vec<input::Edit> {
    pics.poll();
    let input = Input {
        pointer: pointer_for(morf_ui, pos, buttons),
        ..Default::default()
    };
    morf_ui.begin_frame(input, morf::prelude::Size::new(240.0, 200.0), 1.0 / 60.0);
    let (edits, popup) = input::read_with_pictures(
        morf_ui,
        0,
        tree,
        PageRef(0),
        1.0,
        Some(pics),
        g,
        kontra_ui_view::GeometryMode::Snapped,
    );
    input::apply(tree, &edits);
    let flashed = g.active_flash(0.0);
    let (page, _) = view::page_as_flashed(
        morf_ui,
        0,
        tree,
        PageRef(0),
        pics,
        (1.0, &[]),
        model::Presentation::Original,
        flashed,
    );
    let root = match popup {
        Some(m) => morf::prelude::stack![page, m],
        None => page,
    };
    let _ = morf_ui.end_frame(root);
    edits
}

fn decode_all(
    morf_ui: &mut morf::prelude::Ui,
    tree: &mut Interface,
    pics: &mut Pictures,
    g: &mut Gesture,
) {
    for _ in 0..80 {
        step_frame(morf_ui, tree, pics, g, None, Buttons::default());
        if pics.pending() == 0 {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(2));
    }
    assert_eq!(pics.pending(), 0, "all test pictures decoded");
}

#[test]
fn alpha_hit_shape_hits_solid_disc_falls_through_shadow_and_scales_velocity() {
    let (mut tree, mut pics) = overlapping_kit();
    let mut morf_ui = ui();
    let mut g = Gesture::default();
    decode_all(&mut morf_ui, &mut tree, &mut pics, &mut g);

    // 1. Click transparent corner of front drum over empty space (156, 24): misses both.
    let miss = Point::new(156.0, 24.0);
    step_frame(
        &mut morf_ui,
        &mut tree,
        &mut pics,
        &mut g,
        Some(miss),
        Buttons::default(),
    );
    step_frame(
        &mut morf_ui,
        &mut tree,
        &mut pics,
        &mut g,
        Some(miss),
        Buttons::PRIMARY,
    );
    let edits = step_frame(
        &mut morf_ui,
        &mut tree,
        &mut pics,
        &mut g,
        Some(miss),
        Buttons::default(),
    );
    assert!(
        edits
            .iter()
            .all(|e| !matches!(e.to, Set::Note { on: true, .. })),
        "transparent corner outside alpha mask must miss: {edits:?}"
    );

    // 2. Click inside front's drop shadow (alpha 120 < 220) where it overlaps back (68, 70):
    //    falls through front's shadow and hits back (note 45).
    let shadow = Point::new(68.0, 70.0);
    step_frame(
        &mut morf_ui,
        &mut tree,
        &mut pics,
        &mut g,
        Some(shadow),
        Buttons::default(),
    );
    let mut edits = step_frame(
        &mut morf_ui,
        &mut tree,
        &mut pics,
        &mut g,
        Some(shadow),
        Buttons::PRIMARY,
    );
    edits.extend(step_frame(
        &mut morf_ui,
        &mut tree,
        &mut pics,
        &mut g,
        Some(shadow),
        Buttons::PRIMARY,
    ));
    let back_hit = edits.iter().find_map(|e| match e.to {
        Set::Note {
            key,
            velocity,
            on: true,
        } => Some((key, velocity)),
        _ => None,
    });
    assert_eq!(
        back_hit.map(|(k, _)| k),
        Some(45),
        "shadow pixel must fall through to back drum"
    );
    step_frame(
        &mut morf_ui,
        &mut tree,
        &mut pics,
        &mut g,
        Some(shadow),
        Buttons::default(),
    );
    step_frame(
        &mut morf_ui,
        &mut tree,
        &mut pics,
        &mut g,
        Some(shadow),
        Buttons::default(),
    );

    // 3. Click dead center of front drum (110, 70): hits front (note 38) at maximum velocity (127).
    let center = Point::new(110.0, 70.0);
    step_frame(
        &mut morf_ui,
        &mut tree,
        &mut pics,
        &mut g,
        Some(center),
        Buttons::default(),
    );
    let mut edits = step_frame(
        &mut morf_ui,
        &mut tree,
        &mut pics,
        &mut g,
        Some(center),
        Buttons::PRIMARY,
    );
    edits.extend(step_frame(
        &mut morf_ui,
        &mut tree,
        &mut pics,
        &mut g,
        Some(center),
        Buttons::PRIMARY,
    ));
    let (center_key, center_vel) = edits
        .iter()
        .find_map(|e| match e.to {
            Set::Note {
                key,
                velocity,
                on: true,
            } => Some((key, velocity)),
            _ => None,
        })
        .expect("center click must trigger NoteOn");
    assert_eq!(center_key, 38);
    assert_eq!(center_vel, 127);
    step_frame(
        &mut morf_ui,
        &mut tree,
        &mut pics,
        &mut g,
        Some(center),
        Buttons::default(),
    );
    step_frame(
        &mut morf_ui,
        &mut tree,
        &mut pics,
        &mut g,
        Some(center),
        Buttons::default(),
    );

    // 4. Click near the solid rim of front drum (136, 70, radius 26 <= 30):
    //    hits front (note 38) with strictly lower velocity than center.
    let rim = Point::new(136.0, 70.0);
    step_frame(
        &mut morf_ui,
        &mut tree,
        &mut pics,
        &mut g,
        Some(rim),
        Buttons::default(),
    );
    let mut edits = step_frame(
        &mut morf_ui,
        &mut tree,
        &mut pics,
        &mut g,
        Some(rim),
        Buttons::PRIMARY,
    );
    edits.extend(step_frame(
        &mut morf_ui,
        &mut tree,
        &mut pics,
        &mut g,
        Some(rim),
        Buttons::PRIMARY,
    ));
    let (rim_key, rim_vel) = edits
        .iter()
        .find_map(|e| match e.to {
            Set::Note {
                key,
                velocity,
                on: true,
            } => Some((key, velocity)),
            _ => None,
        })
        .expect("solid rim click must trigger NoteOn");
    assert_eq!(rim_key, 38);
    assert!(
        rim_vel < center_vel && rim_vel >= 1,
        "rim velocity ({rim_vel}) must be softer than center ({center_vel})"
    );
}

#[test]
fn right_click_opens_context_swap_menu_and_selection_emits_rebuild() {
    let (mut tree, mut pics) = overlapping_kit();
    let mut morf_ui = ui();
    let mut g = Gesture::default();
    decode_all(&mut morf_ui, &mut tree, &mut pics, &mut g);

    // Right-click center of front drum -> opens linked swap menu (widget 2).
    let center = Point::new(110.0, 70.0);
    step_frame(
        &mut morf_ui,
        &mut tree,
        &mut pics,
        &mut g,
        Some(center),
        Buttons::default(),
    );
    step_frame(
        &mut morf_ui,
        &mut tree,
        &mut pics,
        &mut g,
        Some(center),
        Buttons {
            secondary: true,
            ..Buttons::default()
        },
    );
    step_frame(
        &mut morf_ui,
        &mut tree,
        &mut pics,
        &mut g,
        Some(center),
        Buttons::default(),
    );
    assert_eq!(
        g.menu,
        Some(2),
        "right-click must open linked context swap menu"
    );

    // Render popup so item surface exists, then click item 1 ("Snare Two" -> "S2").
    step_frame(
        &mut morf_ui,
        &mut tree,
        &mut pics,
        &mut g,
        Some(center),
        Buttons::default(),
    );
    let item_id = format!("{}:1", view::surface(0, 2));
    let item_center = morf_ui
        .rect(&item_id)
        .map(|r| Point::new(r.x + r.w / 2.0, r.y + r.h / 2.0))
        .expect("swap menu popup item 1 must be laid out");

    step_frame(
        &mut morf_ui,
        &mut tree,
        &mut pics,
        &mut g,
        Some(item_center),
        Buttons::default(),
    );
    step_frame(
        &mut morf_ui,
        &mut tree,
        &mut pics,
        &mut g,
        Some(item_center),
        Buttons::PRIMARY,
    );
    let mut edits = step_frame(
        &mut morf_ui,
        &mut tree,
        &mut pics,
        &mut g,
        Some(item_center),
        Buttons::default(),
    );
    edits.extend(step_frame(
        &mut morf_ui,
        &mut tree,
        &mut pics,
        &mut g,
        Some(item_center),
        Buttons::default(),
    ));

    assert!(
        edits.iter().any(|e| matches!(
            &e.to,
            Set::Rebuild { option, value } if option == "drum.Snare" && value == "S2"
        )),
        "picking item 1 must emit Set::Rebuild(drum.Snare, S2): {edits:?}"
    );
    assert_eq!(tree.widgets[2].value, Some(Value::Integer(1)));
}

#[test]
fn hovering_solid_drum_renders_highlight_overlay() {
    let (mut tree, mut pics) = overlapping_kit();
    let mut morf_ui = ui();
    let mut g = Gesture::default();
    decode_all(&mut morf_ui, &mut tree, &mut pics, &mut g);

    let raster = |u: &morf::prelude::Ui| {
        let mut px = morf::Pixmap::new(240, 200);
        morf::SoftwareRenderer::new(240, 200).render_scene(u.scene(), &mut px);
        px.data().to_vec()
    };

    step_frame(
        &mut morf_ui,
        &mut tree,
        &mut pics,
        &mut g,
        None,
        Buttons::default(),
    );
    let idle = raster(&morf_ui);

    // Hover solid center of front drum -> highlight overlay renders.
    let center = Point::new(110.0, 70.0);
    step_frame(
        &mut morf_ui,
        &mut tree,
        &mut pics,
        &mut g,
        Some(center),
        Buttons::default(),
    );
    decode_all(&mut morf_ui, &mut tree, &mut pics, &mut g);
    step_frame(
        &mut morf_ui,
        &mut tree,
        &mut pics,
        &mut g,
        Some(center),
        Buttons::default(),
    );
    step_frame(
        &mut morf_ui,
        &mut tree,
        &mut pics,
        &mut g,
        Some(center),
        Buttons::default(),
    );
    let hovered = raster(&morf_ui);

    assert_ne!(
        idle, hovered,
        "hovering solid drum must visibly render highlight"
    );
}

/// One frame as a host that sleeps between events runs it: the tree built
/// from the previous input, then this frame's `input`. Returns the edits and
/// when the host owes the next build (`None`: not until the next event).
fn host_frame(
    morf_ui: &mut morf::prelude::Ui,
    tree: &mut Interface,
    pics: &mut Pictures,
    g: &mut Gesture,
    input: (Option<Point>, Buttons),
    dt: f64,
) -> (Vec<input::Edit>, Option<f64>) {
    pics.poll();
    let ev = Input {
        pointer: pointer_for(morf_ui, input.0, input.1),
        ..Default::default()
    };
    morf_ui.begin_frame(ev, morf::prelude::Size::new(240.0, 200.0), dt);
    let (edits, popup) = input::read_with_pictures(
        morf_ui,
        0,
        tree,
        PageRef(0),
        1.0,
        Some(pics),
        g,
        kontra_ui_view::GeometryMode::Snapped,
    );
    input::apply(tree, &edits);
    let flashed = g.active_flash(0.0);
    let (page, _) = view::page_as_flashed(
        morf_ui,
        0,
        tree,
        PageRef(0),
        pics,
        (1.0, &[]),
        model::Presentation::Original,
        flashed,
    );
    let root = match popup {
        Some(m) => morf::prelude::stack![page, m],
        None => page,
    };
    let frame = morf_ui.end_frame(root);
    let owed = if frame.animating {
        Some(0.0)
    } else {
        frame.repaint_after.map(|d| d.as_secs_f64())
    };
    (edits, owed)
}

/// A click on a drum ends its note when the button comes up, even when the
/// host draws only on events and on the frames the UI asks for (as a plugin
/// window does). The note-off must not wait for the next pointer move.
#[test]
fn releasing_a_drum_click_ends_its_note_without_another_event() {
    let (mut tree, mut pics) = overlapping_kit();
    let mut morf_ui = ui();
    let mut g = Gesture::default();
    decode_all(&mut morf_ui, &mut tree, &mut pics, &mut g);
    let at = Point::new(110.0, 70.0);
    let tick = 1.0 / 60.0;
    // Pointer events: arrive over the drum, press, then release after a hold
    // longer than any one-shot wake the press itself asked for.
    let hold = 0.18;
    let events = [
        (0.0, Buttons::default()),
        (tick, Buttons::PRIMARY),
        (tick + hold, Buttons::default()),
    ];
    let (mut now, mut buttons) = (0.0, Buttons::default());
    let mut owed: Option<f64> = None;
    let mut notes = Vec::new();
    let mut next = 0;
    let horizon = tick + hold + 1.0;
    while now < horizon {
        // The host's next frame: the next event, or a wake the UI asked for.
        let event_at = events.get(next).map(|e| e.0);
        let wake_at = owed.map(|o| now + o.max(tick));
        let Some(t) = [event_at, wake_at].into_iter().flatten().reduce(f64::min) else {
            break;
        };
        if event_at == Some(t) {
            buttons = events[next].1;
            next += 1;
        }
        let dt = (t - now).max(0.0);
        now = t;
        let (edits, o) = host_frame(
            &mut morf_ui,
            &mut tree,
            &mut pics,
            &mut g,
            (Some(at), buttons),
            dt,
        );
        owed = o;
        notes.extend(edits.into_iter().filter_map(|e| match e.to {
            Set::Note { on, .. } => Some((now, on)),
            _ => None,
        }));
    }
    let on = notes.iter().find(|n| n.1).map(|n| n.0);
    let off = notes.iter().find(|n| !n.1).map(|n| n.0);
    assert!(on.is_some(), "the press plays the drum: {notes:?}");
    let released = tick + hold;
    let off = off.unwrap_or(f64::INFINITY);
    assert!(
        off >= released && off <= released + 4.0 * tick,
        "the note ends within a few frames of the release at {released:.3} s, not at {off:.3} s: {notes:?}"
    );
}

/// The same click through the whole editor view, as the plugin window runs
/// it: a press and a hold on a drum, then the release. The view must hand the
/// host a note-off for the key it started, within a few frames of the release.
#[test]
fn the_editor_ends_a_drum_click_note_on_release() {
    use kontra_ui::app::{self, Action, App, Face, Part};
    let (tree, pictures) = overlapping_kit();
    let mut app = App {
        parts: vec![Part {
            name: "Kit".into(),
            open: true,
            face: Some(Face {
                tree,
                pictures,
                gesture: Gesture::default(),
                meters: Default::default(),
            }),
            ..Part::default()
        }],
        ..App::default()
    };
    let win = morf::prelude::Size::new(1180., 780.);
    let mut ui = ui();
    let frame = |ui: &mut morf::prelude::Ui,
                 app: &mut App,
                 pos: Option<Point>,
                 buttons: Buttons,
                 dt: f64| {
        if let Some(f) = app.parts[0].face.as_mut() {
            f.pictures.poll();
        }
        let ev = Input {
            pointer: pointer_for(ui, pos, buttons),
            ..Default::default()
        };
        ui.begin_frame(ev, win, dt);
        let r = app::view(ui, app);
        let f = ui.end_frame(r.el);
        let owed = if f.animating {
            Some(0.0)
        } else {
            f.repaint_after.map(|d| d.as_secs_f64())
        };
        (r.changed, owed)
    };
    for _ in 0..200 {
        frame(&mut ui, &mut app, None, Buttons::default(), 1.0 / 60.0);
        let pending = app.parts[0]
            .face
            .as_ref()
            .map_or(0, |f| f.pictures.pending());
        if pending == 0 {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(2));
    }
    for _ in 0..4 {
        frame(&mut ui, &mut app, None, Buttons::default(), 1.0 / 60.0);
    }
    let page = ui
        .rect(view::page_surface(0))
        .expect("the kit page is drawn");
    let page_w = app.parts[0].face.as_ref().unwrap().tree.pages[0].size.width as f32;
    let k = page.w / page_w;
    let at = Point::new(page.x + 110.0 * k, page.y + 70.0 * k);

    let tick = 1.0 / 60.0;
    let hold = 0.18;
    let events = [
        (0.0, Buttons::default()),
        (tick, Buttons::PRIMARY),
        (tick + hold, Buttons::default()),
    ];
    let (mut now, mut buttons, mut owed, mut next) = (0.0, Buttons::default(), None::<f64>, 0);
    let mut notes = Vec::new();
    while now < tick + hold + 1.0 {
        let event_at = events.get(next).map(|e| e.0);
        let wake_at = owed.map(|o| now + o.max(tick));
        let Some(t) = [event_at, wake_at].into_iter().flatten().reduce(f64::min) else {
            break;
        };
        if event_at == Some(t) {
            buttons = events[next].1;
            next += 1;
        }
        let dt = (t - now).max(0.0);
        now = t;
        let (changed, o) = frame(&mut ui, &mut app, Some(at), buttons, dt);
        owed = o;
        notes.extend(changed.into_iter().filter_map(|a| match a {
            Action::PartNote { key, on, .. } => Some((now, key, on)),
            _ => None,
        }));
    }
    let on = notes.iter().find(|n| n.2).copied();
    assert!(on.is_some(), "the press plays the drum: {notes:?}");
    let released = tick + hold;
    let off = notes
        .iter()
        .find(|n| !n.2 && Some(n.1) == on.map(|o| o.1))
        .map_or(f64::INFINITY, |n| n.0);
    assert!(
        off >= released && off <= released + 4.0 * tick,
        "the note ends within a few frames of the release at {released:.3} s, not at {off:.3} s: {notes:?}"
    );
}

/// Clicking the per-part Note Length toggle on an open part header flips
/// `Part::note_length` and emits `Action::NoteLength(0, true/false)`, with a
/// named surface id and tooltip.
#[test]
fn part_header_note_length_toggle_emits_action_and_has_tooltip() {
    use kontra_ui::app::{self, Action, App, Face, Part};

    let (tree, pictures) = overlapping_kit();
    let mut app = App {
        parts: vec![Part {
            name: "Kit".into(),
            open: true,
            face: Some(Face {
                tree,
                pictures,
                gesture: Gesture::default(),
                meters: Default::default(),
            }),
            ..Part::default()
        }],
        ..App::default()
    };
    let win = morf::prelude::Size::new(1180., 780.);
    let mut ui = ui();
    let step = |ui: &mut morf::prelude::Ui, app: &mut App, pos: Option<Point>, buttons: Buttons| {
        let r = app::view(ui, app);
        ui.frame(
            r.el,
            Some(win),
            Input {
                pointer: pointer_for(ui, pos, buttons),
                ..Default::default()
            },
            1.0 / 60.0,
        )
        .unwrap();
        r.changed
    };
    fn tip_of(el: &morf::prelude::El, id: &str) -> Option<String> {
        if el.id.as_deref() == Some(id) {
            return el.tip.clone();
        }
        el.children.iter().find_map(|c| tip_of(c, id))
    }
    for _ in 0..3 {
        step(&mut ui, &mut app, None, Buttons::default());
    }
    let frame = ui
        .rect("part-0-note-length")
        .expect("part-0-note-length toggle must have a named id");
    let tip = tip_of(&app::view(&mut ui, &mut app).el, "part-0-note-length");
    assert!(
        tip.is_some_and(|t| !t.is_empty()),
        "part-0-note-length toggle must carry a tooltip"
    );
    let center = Point::new(frame.x + frame.w * 0.5, frame.y + frame.h * 0.5);

    // Click to turn on.
    step(&mut ui, &mut app, Some(center), Buttons::PRIMARY);
    let on_actions = step(&mut ui, &mut app, Some(center), Buttons::default());
    let on_actions2 = step(&mut ui, &mut app, Some(center), Buttons::default());
    let combined: Vec<_> = on_actions.into_iter().chain(on_actions2).collect();
    assert!(
        combined.contains(&Action::NoteLength(0, true)),
        "expected Action::NoteLength(0, true), got {combined:?}"
    );
    assert!(app.parts[0].note_length);

    // Click again to turn off.
    step(&mut ui, &mut app, Some(center), Buttons::PRIMARY);
    let off_actions = step(&mut ui, &mut app, Some(center), Buttons::default());
    let off_actions2 = step(&mut ui, &mut app, Some(center), Buttons::default());
    let combined: Vec<_> = off_actions.into_iter().chain(off_actions2).collect();
    assert!(
        combined.contains(&Action::NoteLength(0, false)),
        "expected Action::NoteLength(0, false), got {combined:?}"
    );
    assert!(!app.parts[0].note_length);
}

/// The whole editor over [`overlapping_kit`], built as the translator builds
/// a kit: hidden swap menus, an empty second position, the front drum's
/// articulation, close mics, tools and adjustments.
struct Editor {
    ui: morf::prelude::Ui,
    app: kontra_ui::app::App,
}

const WINDOW: morf::prelude::Size = morf::prelude::Size::new(1180., 780.);
/// The mics of the front drum, and one that is not its own.
const STRIPS: [&str; 3] = ["Top", "Bottom", "Overhead"];

impl Editor {
    fn new() -> Self {
        use kontra_protocol::mixer::MixerStrip;
        use kontra_ui::app::{App, Face, Part};
        use kontra_ui_model::{Orientation, Range};
        let (mut tree, pictures) = overlapping_kit();
        tree.widgets[2].hidden = true;
        tree.widgets[2].text = "Snare".into();
        let hidden = |name: &str, kind: Kind, text: &str, binding: Binding| {
            let mut w = Widget::new(name, PageRef(0), Rect::new(0, 0, 1, 1), kind);
            w.hidden = true;
            w.text = text.into();
            w.binding = binding;
            w
        };
        let items = |names: &[&str]| Kind::Menu {
            items: names
                .iter()
                .zip(0..)
                .map(|(text, value)| MenuItem {
                    text: (*text).into(),
                    value,
                    visible: true,
                })
                .collect(),
        };
        let rebuild = |option: &str| Binding::Rebuild {
            option: option.into(),
            value: String::new(),
        };
        let mut tom = hidden(
            "swap_back",
            items(&["Tom One", "— Empty —"]),
            "Tom",
            rebuild("drum.Tom"),
        );
        tom.rebuild_values = vec!["T1".into(), String::new()];
        tom.value = Some(Value::Integer(0));
        tree.widgets.push(tom);
        tree.widgets[0].context_menu = Some(WidgetRef(3));
        tree.widgets.push(hidden(
            "preview_front_edge",
            Kind::Button { momentary: true },
            "Edge",
            Binding::Note {
                key: 40,
                velocity: VelocityFrom::Fixed(90),
            },
        ));
        tree.widgets.push(hidden(
            "mic_ind_front",
            items(&STRIPS[..2]),
            "Snare",
            Binding::None,
        ));
        for (name, option, value, (min, max, default)) in [
            ("adjust_tune_front", "tune.Snare", 3.0, (-24.0, 24.0, 0.0)),
            ("adjust_bleed_front", "bleed.Snare", 1.0, (0.0, 1.0, 1.0)),
            ("adjust_bleed_all", "bleed.global", 1.0, (0.0, 1.0, 1.0)),
        ] {
            let range = Range {
                min,
                max,
                default,
                step: None,
            };
            let orientation = Orientation::Horizontal;
            let kind = Kind::Slider { range, orientation };
            let mut w = hidden(name, kind, "Amount", rebuild(option));
            w.value = Some(Value::Real(value));
            tree.widgets.push(w);
        }
        tree.validate().unwrap();
        let mut part = Part {
            name: "Kit".into(),
            open: true,
            face: Some(Face {
                tree,
                pictures,
                gesture: Gesture::default(),
                meters: Default::default(),
            }),
            ..Part::default()
        };
        part.mixer.strips = STRIPS
            .iter()
            .zip(0..)
            .map(|(name, bus)| MixerStrip {
                name: (*name).into(),
                bus: Some(bus),
                ..MixerStrip::default()
            })
            .collect();
        let mut editor = Self {
            ui: ui(),
            app: App {
                parts: vec![part],
                ..App::default()
            },
        };
        editor.settle();
        editor
    }

    fn frame(
        &mut self,
        pos: Option<Point>,
        down: Buttons,
        shift: bool,
    ) -> Vec<kontra_ui::app::Action> {
        if let Some(f) = self.app.parts[0].face.as_mut() {
            f.pictures.poll();
        }
        let mut pointer = pointer_for(&self.ui, pos, down);
        pointer.mods.shift = shift;
        let input = Input {
            pointer,
            ..Default::default()
        };
        // Long enough between frames that resting on a row opens its submenu.
        self.ui.begin_frame(input, WINDOW, 0.2);
        let r = kontra_ui::app::view(&mut self.ui, &mut self.app);
        let _ = self.ui.end_frame(r.el);
        r.changed
    }

    fn settle(&mut self) {
        for _ in 0..200 {
            self.frame(None, Buttons::default(), false);
            let face = self.app.parts[0].face.as_ref().unwrap();
            if face.pictures.pending() == 0 {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
        for _ in 0..4 {
            self.frame(None, Buttons::default(), false);
        }
    }

    fn press(&mut self, at: Point, button: Buttons, shift: bool) -> Vec<kontra_ui::app::Action> {
        let none = Buttons::default();
        [none, button, none, none, none]
            .into_iter()
            .flat_map(|down| self.frame(Some(at), down, shift))
            .collect()
    }

    /// `(x, y)` of the kit's page in the window.
    fn on_page(&self, x: f32, y: f32) -> Point {
        let page = self.ui.rect(view::page_surface(0)).unwrap();
        let tree = &self.app.parts[0].face.as_ref().unwrap().tree;
        let k = page.w / tree.pages[0].size.width as f32;
        Point::new(page.x + x * k, page.y + y * k)
    }

    fn middle(&self, id: &str) -> Point {
        let r = self.ui.rect(id).unwrap();
        Point::new(r.x + r.w / 2., r.y + r.h / 2.)
    }

    fn click(&mut self, id: &str) -> Vec<kontra_ui::app::Action> {
        self.press(self.middle(id), Buttons::PRIMARY, false)
    }
}

/// The middle of the front drum on its page.
const FRONT: (f32, f32) = (110., 70.);

#[test]
fn a_right_click_opens_the_drums_menu_at_the_pointer_and_a_pick_swaps_it() {
    use kontra_ui::app::Action;
    let mut ed = Editor::new();
    let at = ed.on_page(FRONT.0, FRONT.1);
    let opened = ed.press(at, Buttons::SECONDARY, false);
    assert!(
        opened.is_empty(),
        "opening plays and changes nothing: {opened:?}"
    );
    let menu = ed
        .ui
        .rect("part-0-drum-menu:menu")
        .expect("the menu is open");
    let gap = (menu.x - at.x).abs().max((menu.y - at.y).abs());
    assert!(gap <= kontra_design::CONTROL, "{menu:?} opens at {at:?}");

    ed.click("part-0-drum-menu:1");
    let actions = ed.click("part-0-drum-menu:1:1");
    let swap = Action::Rebuild {
        part: 0,
        option: "drum.Snare".into(),
        value: "S2".into(),
    };
    assert_eq!(actions, [swap], "one pick, one rebuild");
    assert!(
        ed.ui.rect("part-0-drum-menu:menu").is_none(),
        "and it closes"
    );
    let tree = &ed.app.parts[0].face.as_ref().unwrap().tree;
    assert_eq!(tree.widgets[2].value, Some(Value::Integer(1)));
}

#[test]
fn a_press_selects_the_drum_it_plays_and_shift_plays_it_softly() {
    use kontra_ui::app::Action;
    let mut ed = Editor::new();
    let hit = |actions: &[Action]| {
        actions.iter().find_map(|a| match a {
            Action::PartNote {
                key,
                velocity,
                on: true,
                ..
            } => Some((*key, *velocity)),
            _ => None,
        })
    };
    // The back drum shows left of the front one; its position has no articulations.
    let back = ed.on_page(40., 70.);
    let played = ed.press(back, Buttons::PRIMARY, false);
    assert_eq!(hit(&played).map(|h| h.0), Some(45));
    assert!(ed.ui.rect("part-0-drum-art-0").is_none());
    let front = ed.on_page(FRONT.0, FRONT.1);
    let loud = hit(&ed.press(front, Buttons::PRIMARY, false)).unwrap();
    assert!(
        ed.ui.rect("part-0-drum-art-0").is_some(),
        "now the front one"
    );
    let soft = hit(&ed.press(front, Buttons::PRIMARY, true)).unwrap();
    assert_eq!(soft.0, loud.0);
    assert!(
        soft.1 >= 1 && soft.1 * 2 < loud.1,
        "{soft:?} against {loud:?}"
    );
    let chip = hit(&ed.click("part-0-drum-art-0"));
    assert_eq!(chip, Some((40, 90)));
}

#[test]
fn the_inspector_solos_the_drums_own_mics_and_resets_only_what_was_changed() {
    use kontra_ui::app::Action;
    let mut ed = Editor::new();
    let own: Vec<_> = (0..2)
        .map(|bus| Action::BusSolo {
            part: 0,
            bus,
            solo: true,
        })
        .collect();
    assert_eq!(ed.click("part-0-drum-solo"), own);
    let solo: Vec<bool> = ed.app.parts[0]
        .mixer
        .strips
        .iter()
        .map(|s| s.solo)
        .collect();
    assert_eq!(solo, [true, true, false]);

    // Only the tune is off its default; an empty value is the kit's own.
    let rebuild = |option: &str, value: &str| Action::Rebuild {
        part: 0,
        option: option.into(),
        value: value.into(),
    };
    assert_eq!(ed.click("part-0-drum-reset"), [rebuild("tune.Snare", "")]);
    let off = ed.click("part-0-drum-kit-bleed");
    assert!(matches!(
        &off[..],
        [Action::Rebuild { option, value, .. }]
            if option == "bleed.global" && value.parse() == Ok(0.0)
    ));
}

/// Dragging a number moves it at once; the kit is translated again only when
/// the hand lets go.
#[test]
fn dragging_an_adjustment_rebuilds_the_kit_once_on_release() {
    use kontra_ui::app::Action;
    // The first number of the row and a later one: they share one draft.
    for (option, range) in [("tune.Snare", -24.0..3.0), ("bleed.Snare", 0.0..1.0)] {
        let mut ed = Editor::new();
        let from = ed.middle(&format!("part-0-{option}"));
        let none = Buttons::default();
        ed.frame(Some(from), none, false);
        let mut held = ed.frame(Some(from), Buttons::PRIMARY, false);
        for step in 1..=6 {
            let at = Point::new(from.x - 6. * step as f32, from.y + 6. * step as f32);
            held.extend(ed.frame(Some(at), Buttons::PRIMARY, false));
        }
        // A hand that rests before it lets go changes nothing in its last frames.
        let to = Point::new(from.x - 36., from.y + 36.);
        held.extend(ed.frame(Some(to), Buttons::PRIMARY, false));
        assert!(
            held.is_empty(),
            "nothing is rebuilt under the hand: {held:?}"
        );
        let mut let_go = ed.frame(Some(to), none, false);
        let_go.extend(ed.frame(Some(to), none, false));
        let [
            Action::Rebuild {
                option: of, value, ..
            },
        ] = &let_go[..]
        else {
            panic!("one rebuild of {option}, not {let_go:?}");
        };
        assert_eq!(of, option);
        let value: f64 = value.parse().unwrap();
        assert!(range.contains(&value), "{option} {value}");
    }
}

/// A lone instrument's face fills the rack; its margins must not push it past
/// the bottom, with a kit's inspector under it or without.
#[test]
fn a_lone_face_and_its_inspector_stay_inside_the_rack() {
    for kit in [true, false] {
        let mut ed = Editor::new();
        ed.app.single = true;
        let tree = &mut ed.app.parts[0].face.as_mut().unwrap().tree;
        // Taller than the rack is wide for it, so its height decides the scale.
        tree.pages[0].size.height = 400.;
        if !kit {
            tree.widgets.truncate(2);
            tree.widgets[0].context_menu = None;
            tree.widgets[1].context_menu = None;
        }
        ed.app.parts[0]
            .face
            .as_mut()
            .unwrap()
            .note_tree_change(true);
        ed.settle();
        let rack = ed.ui.rect("rack").unwrap();
        let page = ed.ui.rect(view::page_surface(0)).unwrap();
        let dock = ed.ui.rect("part-0-drum-dock");
        assert_eq!(dock.is_some(), kit);
        let foot = dock.map_or(page.y + page.h, |d| {
            assert!(page.y + page.h <= d.y + 0.5, "{page:?} under {d:?}");
            d.y + d.h
        });
        assert!(foot <= rack.y + rack.h + 0.5, "{foot} is past {rack:?}");
        assert!(ed.ui.rect("part-0-face-y").is_none(), "nothing scrolls");
    }
}
