//! A library's own controls under the pointer and the keys, one model for
//! every format: continuous drag (`model::Drag`, Shift = fine), wheel & arrow
//! stepping, Ctrl/Cmd default reset, double-click typed entry, momentary/latch
//! buttons, table cells, XY pads, file selectors, and floating menus.

use kontra_design::activated;
use kontra_ui_model::{self as model, Interface, Kind, Orientation, PageRef, Sweep, WidgetRef};
use morf::prelude::*;
use morf_kit_overlay::{MenuItem, action_menu, item, submenu};

use crate::theme::TEXT;
pub use kontra_ui_view::{hovers, surface, takes_input};

/// One control set by the user, and the modifier keys held at the click.
#[derive(Clone, Debug, PartialEq)]
pub struct Edit {
    pub widget: WidgetRef,
    pub to: Set,
    pub keys: model::UiModifiers,
}

/// Phase of a native_ui Lua drag gesture.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DragPhase {
    Start,
    Update,
    Complete,
}

/// What an [`Edit`] sets.
#[derive(Clone, Debug, PartialEq)]
pub enum Set {
    Value(f64),
    Cell(u32, f64),
    /// One `ui_xy` cell moved by a mouse event: 1 button down, 2 button up,
    /// 3 drag (KSP `$NI_MOUSE_EVENT_TYPE`).
    MouseCell(u32, f64, u8),
    Text(String),
    Browse(String, Vec<u32>),
    Drop {
        drop: bool,
        over: bool,
        items: Vec<(u8, String)>,
    },
    Drag {
        phase: DragPhase,
        position: [f64; 2],
        start_position: [f64; 2],
        delta: [f64; 2],
    },
    DoubleTap {
        position: [f64; 2],
    },
    Note {
        key: u8,
        velocity: u8,
        on: bool,
    },
    Rebuild {
        option: String,
        value: String,
    },
    /// User dragged out of a `ui_label` configured with `$CONTROL_PAR_DND_BEHAVIOUR = 1`.
    MidiExportDrag {
        area_idx: i32,
    },
}

/// Whether `w` supports MIDI CC Learn (knobs, sliders, value edits, menus, switches, and XY pads).
#[must_use]
pub fn cc_learnable(w: &model::Widget) -> bool {
    w.automation.allowed
        && matches!(
            w.kind,
            Kind::Knob { .. }
                | Kind::Slider { .. }
                | Kind::ValueEdit { .. }
                | Kind::Menu { .. }
                | Kind::Switch
                | Kind::Xy { .. }
        )
}

/// Files dragged over the window.
#[derive(Clone, Debug, PartialEq)]
pub struct FileDrag {
    pub at: Vec2,
    pub paths: Vec<String>,
    pub dropped: bool,
}

static NEXT_INDEX_EPOCH: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);

#[derive(Clone, Debug)]
struct IndexCache {
    index: Option<std::sync::Arc<kontra_ui_view::PageIndex>>,
    content_rev: u64,
    dirty: bool,
}

impl Default for IndexCache {
    fn default() -> Self {
        // Seed each new Gesture/Face in a disjoint upper-32-bit epoch so
        // snapshot swaps or fresh reloads that reset `Gesture::default()` never
        // collide with the previous snapshot's outer page memo key.
        Self {
            index: None,
            content_rev: NEXT_INDEX_EPOCH.fetch_add(1, std::sync::atomic::Ordering::Relaxed) << 32,
            dirty: false,
        }
    }
}

impl PartialEq for IndexCache {
    fn eq(&self, _other: &Self) -> bool {
        true
    }
}

/// A page's gesture in flight.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Gesture {
    press: Option<Press>,
    tap: Option<(usize, Ident)>,
    nui_drag: Option<NuiDrag>,
    pub menu: Option<usize>,
    /// Active MIDI CC Learn right-click popover `(widget_index, local_xy)` on this face.
    pub learn_menu: Option<(usize, [f64; 2])>,
    learn_menu_of: Option<Ident>,
    entry: Option<Entry>,
    arrow: Option<(usize, f64, f64)>,
    xy: Option<(usize, u32, (f64, f64))>,
    files: Vec<(usize, String, Vec<u32>)>,
    hovered: Vec<[i64; 4]>,
    dragged_over: Option<WidgetRef>,
    menu_of: Option<Ident>,
    note_down: Option<(usize, u8)>,
    midi_drag_sent: Option<usize>,
    hit_flash: Option<(WidgetRef, f64)>,
    pub latest: Option<Vec2>,
    cache: IndexCache,
}

impl Gesture {
    /// Records that the face's [`Interface`] mutated: value/text edits bump
    /// `content_rev` only; structural edits (visibility, parenting, z-order,
    /// geometry, viewport, or widget roles) also schedule a [`PageIndex`] rebuild.
    pub fn note_tree_change(&mut self, structural: bool) {
        self.cache.content_rev = self.cache.content_rev.wrapping_add(1);
        if structural {
            self.cache.dirty = true;
        }
    }

    /// Like [`Self::note_tree_change`] without a structural edit, naming every
    /// widget that changed so the next frame looks at no other.
    pub fn note_widgets_changed(&mut self, widgets: impl IntoIterator<Item = usize>) {
        let from = self.cache.content_rev;
        self.note_tree_change(false);
        if let Some(index) = &self.cache.index {
            index.note_touched(
                from,
                self.cache.content_rev,
                widgets.into_iter().map(WidgetRef),
            );
        }
    }

    /// Records that `edits` were [`apply`]'d to the tree.
    pub fn note_edits(&mut self, edits: &[Edit]) {
        // A radio note also lets its neighbours go.
        if edits
            .iter()
            .any(|e| matches!(e.to, Set::Note { on: true, .. }))
        {
            self.note_tree_change(false);
        } else {
            self.note_widgets_changed(edits.iter().map(|e| e.widget.0));
        }
    }

    /// Current monotonic content revision of the face's [`Interface`].
    #[must_use]
    pub fn content_rev(&self) -> u64 {
        self.cache.content_rev
    }

    /// Ensures the persistent [`kontra_ui_view::PageIndex`] is up to date for
    /// `(face, tree, page)` and returns a cheap `Arc` handle to it.
    pub fn sync_index(
        &mut self,
        face: usize,
        tree: &Interface,
        page: PageRef,
    ) -> std::sync::Arc<kontra_ui_view::PageIndex> {
        if !self.cache.dirty
            && let Some(idx) = self.cache.index.as_ref()
            && !idx.needs_sync(face, tree, page)
        {
            return std::sync::Arc::clone(idx);
        }
        let mut next = self
            .cache
            .index
            .take()
            .and_then(|arc| std::sync::Arc::try_unwrap(arc).ok())
            .unwrap_or_default();
        next.rebuild(face, tree, page);
        self.cache.dirty = false;
        self.cache.content_rev = self.cache.content_rev.wrapping_add(1);
        let arc = std::sync::Arc::new(next);
        self.cache.index = Some(std::sync::Arc::clone(&arc));
        arc
    }
}

type Span = (usize, usize);

#[derive(Clone, Debug, PartialEq)]
struct Entry {
    n: usize,
    of: Ident,
    ui_id: String,
    text: String,
    pending: Option<Span>,
}

#[derive(Clone, Debug, PartialEq)]
struct Press {
    n: usize,
    of: Ident,
    start: f64,
    from: Vec2,
    fine: bool,
}

#[derive(Clone, Debug, PartialEq)]
struct NuiDrag {
    n: usize,
    of: Ident,
    start: [f64; 2],
    last: [f64; 2],
}

#[derive(Clone, Debug, PartialEq)]
enum Ident {
    Control(i32, String),
    Area([i64; 4]),
}

fn ident(tree: &Interface, n: WidgetRef, w: &model::Widget) -> Ident {
    match w.source_id {
        Some(id) => Ident::Control(id, w.name.clone()),
        None => Ident::Area(area(tree.page_rect(n))),
    }
}

fn area(r: model::Rect) -> [i64; 4] {
    [r.x, r.y, r.width, r.height].map(|v| (v * 16.).round() as i64)
}

fn find(tree: &Interface, at: usize, of: &Ident) -> Option<usize> {
    let live = |n: usize| {
        let w = tree.widgets.get(n)?;
        (tree.visible(WidgetRef(n)) && takes_input(w) && ident(tree, WidgetRef(n), w) == *of)
            .then_some(n)
    };
    live(at).or_else(|| (0..tree.widgets.len()).find_map(live))
}

fn plain_edit(widget: WidgetRef, to: Set) -> Edit {
    Edit {
        widget,
        to,
        keys: model::UiModifiers::default(),
    }
}

fn to_ui_mods(m: Mods) -> model::UiModifiers {
    model::UiModifiers {
        shift: m.shift,
        ctrl: m.ctrl,
        alt: m.alt,
        cmd: m.meta,
    }
}

fn focused_keys<'a>(ui: &'a Ui, id: &str) -> &'a [KeyPress] {
    if ui.focused(id) { ui.keys() } else { &[] }
}

fn now_secs() -> f64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0.0, |d| d.as_secs_f64())
}

#[derive(Clone, Copy, Debug, Default)]
struct Hit {
    held: bool,
    pressed: bool,
    released: bool,
    clicked: bool,
    key_activated: bool,
    drag_delta: Vec2,
    drag_total: Vec2,
    press_mods: Mods,
}

fn hit(ui: &mut Ui, id: impl Into<Id>) -> Hit {
    let id = id.into();
    let s = id.as_str();
    let (held, clicked, edit, mods) = (
        ui.active(s) && ui.last_buttons().primary,
        ui.clicked(s),
        ui.edit(s),
        ui.mods(),
    );
    let (pressed, released) = (
        edit == Some(morf::Edit::Begin),
        edit == Some(morf::Edit::End),
    );
    let mem = ui.local::<Mods>(format!("kontra-hit-{s}"));
    if pressed {
        *mem = mods;
    }
    let press_mods = if held || released { *mem } else { mods };
    Hit {
        held,
        pressed,
        released,
        clicked,
        key_activated: activated(ui, s) && !clicked,
        drag_delta: ui.drag_delta_px(s),
        drag_total: ui.drag_travel(s, 1.0),
        press_mods,
    }
}

fn surface_frame(ui: &Ui, id: &str) -> Option<(Vec2, (f64, f64))> {
    let r = ui.rect(id)?;
    Some((Vec2::new(r.x, r.y), (f64::from(r.w), f64::from(r.h))))
}

fn surface_size(ui: &Ui, id: &str) -> Option<(f64, f64)> {
    surface_frame(ui, id).map(|(_, s)| s)
}

fn rect_contains(p: Vec2, origin: Vec2, r: model::Rect, scale: f64) -> bool {
    p.x >= origin.x
        && p.y >= origin.y
        && f64::from(p.x) < f64::from(origin.x) + r.width * scale
        && f64::from(p.y) < f64::from(origin.y) + r.height * scale
}

fn wheel_at(ui: &Ui, id: &str) -> Option<Vec2> {
    let w = ui.wheel_over(id);
    (w.x.abs() > 0.0 || w.y.abs() > 0.0).then_some(w)
}

fn local_uv(ui: &Ui, id: &str) -> (f64, f64) {
    ui.local_pos(id)
        .zip(surface_size(ui, id))
        .filter(|(_, (w, h))| *w > 0. && *h > 0.)
        .map_or((0.5, 0.5), |(p, (w, h))| {
            (f64::from(p.x) / w, f64::from(p.y) / h)
        })
}

fn ratio(d: &model::Display) -> f64 {
    if d.ratio == 0. { 1. } else { d.ratio }
}

fn menu_pick_set(w: &model::Widget, item: &model::MenuItem) -> Set {
    if let model::Binding::Rebuild { option, .. } = &w.binding {
        let value = usize::try_from(item.value)
            .ok()
            .and_then(|i| w.rebuild_values.get(i))
            .cloned()
            .unwrap_or_else(|| item.text.clone());
        Set::Rebuild {
            option: option.clone(),
            value,
        }
    } else {
        Set::Value(f64::from(item.value))
    }
}

fn trigger_note(
    ui: &mut Ui,
    g: &mut Gesture,
    edits: &mut Vec<Edit>,
    (widget, key, velocity): (WidgetRef, u8, &model::VelocityFrom),
    (u, v): (f64, f64),
    keys: model::UiModifiers,
) {
    edits.push(Edit {
        widget,
        to: Set::Note {
            key,
            velocity: velocity.velocity(u, v),
            on: true,
        },
        keys,
    });
    g.note_down = Some((widget.0, key));
    g.hit_flash = Some((widget, now_secs() + HIT_FLASH_SECONDS));
    ui.request_frame();
}

impl Gesture {
    #[must_use]
    pub fn held(&self) -> bool {
        self.press.is_some() || self.nui_drag.is_some() || self.xy.is_some() || self.arrow.is_some()
    }

    pub fn cancel(&mut self) {
        self.press = None;
        self.tap = None;
        self.nui_drag = None;
        self.arrow = None;
        self.xy = None;
        self.dragged_over = None;
        self.note_down = None;
        self.midi_drag_sent = None;
        self.close_learn_menu();
    }

    /// Closes the active MIDI CC Learn popover and clears its widget identity.
    pub fn close_learn_menu(&mut self) {
        self.learn_menu = None;
        self.learn_menu_of = None;
    }

    fn open_learn_menu(
        &mut self,
        tree: &Interface,
        n: WidgetRef,
        w: &model::Widget,
        pos: [f64; 2],
    ) {
        self.learn_menu = Some((n.0, pos));
        self.learn_menu_of = Some(ident(tree, n, w));
    }

    /// Returns the widget currently flashing from a recent hit, clearing it once expired.
    pub fn active_flash(&mut self, now: f64) -> Option<WidgetRef> {
        match self.hit_flash {
            Some((w, until)) if now < until => Some(w),
            _ => {
                self.hit_flash = None;
                None
            }
        }
    }

    fn follow(&mut self, tree: &Interface) {
        self.press = self.press.take().and_then(|mut p| {
            p.n = find(tree, p.n, &p.of)?;
            Some(p)
        });
        self.tap = self
            .tap
            .take()
            .and_then(|(n, of)| Some((find(tree, n, &of)?, of)));
        self.nui_drag = self.nui_drag.take().and_then(|mut d| {
            d.n = find(tree, d.n, &d.of)?;
            Some(d)
        });
        self.entry = self.entry.take().and_then(|mut e| {
            e.n = find(tree, e.n, &e.of)?;
            Some(e)
        });
        if let Some(m) = self.menu {
            let of = self
                .menu_of
                .take()
                .or_else(|| tree.widgets.get(m).map(|w| ident(tree, WidgetRef(m), w)));
            self.menu = of.as_ref().and_then(|of| find(tree, m, of));
            self.menu_of = of.filter(|_| self.menu.is_some());
        } else {
            self.menu_of = None;
        }
        if let Some((lm, pos)) = self.learn_menu {
            let of = self
                .learn_menu_of
                .take()
                .or_else(|| tree.widgets.get(lm).map(|w| ident(tree, WidgetRef(lm), w)));
            self.learn_menu = of
                .as_ref()
                .and_then(|of| find(tree, lm, of))
                .filter(|&idx| tree.widgets.get(idx).is_some_and(cc_learnable))
                .map(|idx| (idx, pos));
            self.learn_menu_of = of.filter(|_| self.learn_menu.is_some());
        } else {
            self.learn_menu_of = None;
        }
    }
}

const REPEAT_DELAY: f64 = 0.4;
const REPEAT_STEP: f64 = 0.15;
const WHEEL_LINE_PX: f64 = 20.0;
const WHEEL_SWEEP_PX: f64 = 200.0;
const WHEEL_MAX_STEP: f64 = 0.10;
const WHEEL_SLIDER_STEP: f64 = 0.0025;
const WHEEL_SCROLLBAR_STEP: f64 = 0.025;
const WHEEL_NOTCH_PX: f64 = 40.0;
const WHEEL_STEP_MIN_PX: f64 = 4.0;
const HIT_FLASH_SECONDS: f64 = 0.14;

const MAPPERS: &[(&str, f64)] = &[
    ("QuinticRoot", 0.2),
    ("QuarticRoot", 0.25),
    ("CubeRoot", 1. / 3.),
    ("SquareRoot", 0.5),
    ("Quadratic", 2.),
    ("Cubic", 3.),
    ("Quartic", 4.),
    ("Quintic", 5.),
];

fn travel(w: &model::Widget, r: model::Rect, scale: f64) -> (bool, f64) {
    let drag = w.drag.unwrap_or(match &w.kind {
        Kind::Slider { orientation, .. } => model::Drag {
            axis: if *orientation == Orientation::Vertical || r.height > r.width {
                Orientation::Vertical
            } else {
                Orientation::Horizontal
            },
            sweep: Sweep::Lengths(1.),
        },
        _ => model::Drag {
            axis: Orientation::Vertical,
            sweep: Sweep::Points(200.),
        },
    });
    let vertical = drag.axis == Orientation::Vertical;
    let length = if vertical { r.height } else { r.width }.max(1.);
    let points = match drag.sweep {
        Sweep::Points(p) => p,
        Sweep::Lengths(k) => length * k,
    };
    (vertical, points.max(1.) * scale)
}

fn range(kind: &Kind) -> Option<model::Range> {
    match kind {
        Kind::Knob { range, .. } | Kind::Slider { range, .. } | Kind::ValueEdit { range, .. } => {
            Some(*range)
        }
        _ => None,
    }
}

fn mapped(mapper: Option<&str>, range: model::Range, x: f64, inverse: bool) -> f64 {
    let (lo, span) = (range.min, range.max - range.min);
    if mapper == Some("Exponential") && lo > 0. && range.max > 0. {
        let ratio = range.max / lo;
        return if inverse {
            (x.clamp(lo, range.max) / lo).ln() / ratio.ln()
        } else {
            lo * ratio.powf(x.clamp(0., 1.))
        };
    }
    let power = mapper
        .and_then(|m| MAPPERS.iter().find(|&&(k, _)| k == m).map(|&(_, p)| p))
        .unwrap_or(1.);
    if span == 0. {
        lo
    } else if inverse {
        ((x - lo) / span).clamp(0., 1.).powf(1. / power)
    } else {
        lo + span * x.clamp(0., 1.).powf(power)
    }
}

fn slide(w: &model::Widget, range: model::Range, from: f64, by: f64) -> f64 {
    match w.mapper.as_deref() {
        None | Some("Linear") => from + by * (range.max - range.min),
        m => mapped(
            m,
            range,
            (mapped(m, range, from, true) + by).clamp(0., 1.),
            false,
        ),
    }
}

fn snap(range: model::Range, v: f64) -> f64 {
    let (lo, hi) = (range.min.min(range.max), range.max.max(range.min));
    let v = v.clamp(lo, hi);
    range.step.filter(|s| *s > 0.).map_or(v, |s| {
        let (first, last) = ((lo / s).ceil(), (hi / s).floor());
        if first > last {
            v
        } else {
            (v / s).round().clamp(first, last) * s
        }
    })
}

fn is_vertical_scrollbar(
    w: &model::Widget,
    rect: model::Rect,
    virtual_list_scrollbar: bool,
) -> bool {
    if !matches!(w.kind, Kind::Slider { .. })
        || rect.width <= 0.0
        || rect.height <= 2.5 * rect.width
    {
        return false;
    }
    virtual_list_scrollbar || w.name.to_ascii_lowercase().contains("scroll")
}

#[cfg(test)]
fn wheel_value(w: &model::Widget, range: model::Range, now: f64, wheel_y: f64, fine: bool) -> f64 {
    let slider_step = if is_vertical_scrollbar(w, w.rect, false) {
        WHEEL_SCROLLBAR_STEP
    } else {
        WHEEL_SLIDER_STEP
    };
    wheel_value_with_step(w, range, now, wheel_y, fine, slider_step)
}

fn wheel_value_with_step(
    w: &model::Widget,
    range: model::Range,
    now: f64,
    wheel_y: f64,
    fine: bool,
    slider_step: f64,
) -> f64 {
    if !wheel_y.is_finite() || wheel_y == 0.0 {
        return now;
    }
    let scale = if fine { 0.1 } else { 1.0 };
    if matches!(w.kind, Kind::ValueEdit { .. }) {
        let unit = notch(&w.kind, range);
        let moved = snap(
            range,
            now + (-wheel_y / WHEEL_LINE_PX).clamp(-1.0, 1.0) * unit * scale,
        );
        return if moved == now && wheel_y.abs() >= WHEEL_STEP_MIN_PX {
            snap(range, now + (-wheel_y).signum() * unit)
        } else {
            moved
        };
    }
    let by = if matches!(w.kind, Kind::Slider { .. }) {
        let step = slider_step * scale;
        (-wheel_y / WHEEL_NOTCH_PX * step).clamp(-step, step)
    } else {
        let max_by = WHEEL_MAX_STEP * scale;
        (-wheel_y / WHEEL_SWEEP_PX * scale).clamp(-max_by, max_by)
    };
    let moved = snap(range, slide(w, range, now, by));
    if moved == now && wheel_y.abs() >= WHEEL_STEP_MIN_PX && range.step.is_some() {
        let min_step = range
            .step
            .filter(|s| *s > 0.0)
            .unwrap_or_else(|| notch(&w.kind, range));
        snap(
            range,
            now + (-wheel_y).signum() * (range.max - range.min).signum() * min_step,
        )
    } else {
        moved
    }
}

fn notch(kind: &Kind, range: model::Range) -> f64 {
    let step = range.step.filter(|s| *s > 0.);
    match kind {
        Kind::ValueEdit { .. } => step.unwrap_or(1.),
        _ => step.unwrap_or(0.).max((range.max - range.min).abs() / 100.),
    }
}

fn arrow(ui: &Ui, id: &str, w: &model::Widget, scale: f64) -> Option<f64> {
    let Kind::ValueEdit {
        arrows: true,
        display,
        ..
    } = &w.kind
    else {
        return None;
    };
    let (width, height) = surface_size(ui, id)?;
    let at = ui.local_pos(id)?;
    let unit = ratio(display);
    (f64::from(at.x) >= width - 14. * scale).then_some(if f64::from(at.y) < height / 2. {
        unit
    } else {
        -unit
    })
}

#[allow(clippy::too_many_arguments)]
fn read_range(
    ui: &mut Ui,
    face: usize,
    tree: &Interface,
    n: WidgetRef,
    w: &model::Widget,
    range: model::Range,
    id: &str,
    r: &Hit,
    scale: f64,
    (pointer, latest, down): (Option<Vec2>, Option<Vec2>, bool),
    g: &mut Gesture,
    edit: &dyn Fn(Set) -> Edit,
    edits: &mut Vec<Edit>,
    is_scrollbar: bool,
) -> bool {
    let (now, before) = (w.number(), edits.len());
    let mut set = |v: f64| {
        if v != now {
            edits.push(edit(Set::Value(v)));
        }
    };
    let (vertical, points) = travel(w, tree.page_rect(n), scale);
    let along = |d: Vec2| f64::from(if vertical { -d.y } else { d.x });
    let reset = r.press_mods.ctrl || r.press_mods.meta;
    let arrow = r.pressed.then(|| arrow(ui, id, w, scale)).flatten();
    if let Some(unit) = arrow {
        set(snap(range, now + unit));
        g.arrow = Some((n.0, unit, REPEAT_DELAY));
        ui.request_frame();
    } else if let Some((a, unit, rem)) = g.arrow.filter(|&(a, ..)| a == n.0) {
        if r.held {
            let left = rem - 1.0 / 60.0;
            let next = if left <= 1e-6 {
                set(snap(range, now + unit));
                REPEAT_STEP + left
            } else {
                left
            };
            g.arrow = Some((a, unit, next));
            ui.request_frame();
        } else {
            g.arrow = None;
        }
    }
    if r.pressed && arrow.is_none() {
        let start = if reset {
            snap(range, range.default)
        } else {
            now
        };
        g.press = pointer.map(|from| Press {
            n: n.0,
            of: ident(tree, n, w),
            start,
            from,
            fine: r.press_mods.shift,
        });
        if reset {
            set(start);
        }
    }
    if let Some(p) = g.press.as_ref().filter(|p| p.n == n.0 && down)
        && let Some(at) = latest
    {
        let by = along(Vec2::new(at.x - p.from.x, at.y - p.from.y)) / points
            * if p.fine { 0.1 } else { 1. };
        set(snap(range, slide(w, range, p.start, by)));
    }
    let mut wheel_consumed = false;
    if let Some(wheel) = wheel_at(ui, id).filter(|_| !r.held) {
        let slider_step = if is_scrollbar {
            WHEEL_SCROLLBAR_STEP
        } else {
            WHEEL_SLIDER_STEP
        };
        set(wheel_value_with_step(
            w,
            range,
            now,
            f64::from(wheel.y),
            ui.mods().shift,
            slider_step,
        ));
        ui.request_frame();
        wheel_consumed = true;
    }
    let step = focused_keys(ui, id).iter().fold(0., |at, k| match k.key {
        Key::Up | Key::Right => at + 1.,
        Key::Down | Key::Left => at - 1.,
        _ => at,
    });
    if step != 0. {
        set(snap(range, now + step * notch(&w.kind, range)));
    }
    if let Kind::ValueEdit { display, .. } = &w.kind
        && arrow.is_none()
        && ui.double_click(id)
    {
        let shown = (now / ratio(display)).to_string();
        let len = shown.chars().count();
        type_into(ui, g, (face, n), ident(tree, n, w), shown, (0, len));
    }
    if !down && g.press.as_ref().is_some_and(|p| p.n == n.0) {
        g.press = None;
        if w.reports_release && edits.len() == before {
            edits.push(edit(Set::Value(now)));
        }
    }
    wheel_consumed
}

/// This frame's edits to the controls of `page` drawn at `scale`, and any floating popup.
pub fn read(
    ui: &mut Ui,
    face: usize,
    tree: &Interface,
    page: PageRef,
    scale: f64,
    g: &mut Gesture,
) -> (Vec<Edit>, Option<El>) {
    read_with_pictures(
        ui,
        face,
        tree,
        page,
        scale,
        None,
        g,
        kontra_ui_view::GeometryMode::Snapped,
    )
}

fn nui_local_pos(ui: &Ui, id: &str, w: &model::Widget, scale: f64, ptr: Option<Vec2>) -> [f64; 2] {
    let inv = 1.0 / scale.max(1e-6);
    if let (Some(p), Some((origin, _))) = (ptr, surface_frame(ui, id)) {
        [
            f64::from(p.x - origin.x) * inv,
            f64::from(p.y - origin.y) * inv,
        ]
    } else if let Some(p) = ui.local_pos(id) {
        [f64::from(p.x) * inv, f64::from(p.y) * inv]
    } else {
        [w.rect.width * 0.5, w.rect.height * 0.5]
    }
}

/// Native gesture layers share a surface with coincident controls. Walk
/// front to back so each layer sees only the candidates above it.
fn gesture_surfaces(tree: &Interface, order: &[WidgetRef]) -> Vec<WidgetRef> {
    let native = |w: &model::Widget| w.name.starts_with("native_ui ");
    if !order
        .iter()
        .any(|n| tree.widgets.get(n.0).is_some_and(native))
    {
        return Vec::new();
    }
    #[derive(Default)]
    struct Front {
        native: Option<WidgetRef>,
        either: Option<WidgetRef>,
    }
    let mut front = std::collections::HashMap::new();
    let mut surfaces = order.to_vec();
    for (surface, &n) in surfaces.iter_mut().zip(order).rev() {
        let Some(w) = tree.widgets.get(n.0) else {
            continue;
        };
        if !takes_input(w) || kontra_ui_view::has_alpha_hit(w) || !tree.visible(n) {
            continue;
        }
        let r = w.rect;
        let coords = [r.x, r.y, r.width, r.height];
        if coords.iter().any(|x| x.is_nan()) {
            continue;
        }
        let key = (
            w.parent,
            coords.map(|x| if x == 0. { 0 } else { x.to_bits() }),
        );
        let top = front.entry(key).or_insert_with(Front::default);
        if native(w) {
            *surface = top.either.unwrap_or(n);
            top.native.get_or_insert(n);
            top.either.get_or_insert(n);
        } else {
            *surface = top.native.unwrap_or(n);
            if range(&w.kind).is_some() {
                top.either.get_or_insert(n);
            }
        }
    }
    surfaces
}

/// Like [`read_with_pictures`], reusing a persistent [`kontra_ui_view::PageIndex`]
/// so 10k-widget interfaces scan only visible controls and hover watchers.
#[allow(clippy::too_many_arguments)]
pub(crate) fn read_with_index(
    ui: &mut Ui,
    face: usize,
    tree: &Interface,
    index: &kontra_ui_view::PageIndex,
    scale: f64,
    pictures: Option<&crate::Pictures>,
    g: &mut Gesture,
    mode: kontra_ui_view::GeometryMode,
) -> (Vec<Edit>, Option<El>) {
    read_impl(
        ui,
        face,
        tree,
        index.page,
        Some(index),
        scale,
        pictures,
        g,
        mode,
    )
}

/// Like [`read`], using decoded `pictures` for alpha-threshold hit shapes (`HitShape::Alpha`).
#[allow(clippy::too_many_arguments)]
pub fn read_with_pictures(
    ui: &mut Ui,
    face: usize,
    tree: &Interface,
    page: PageRef,
    scale: f64,
    pictures: Option<&crate::Pictures>,
    g: &mut Gesture,
    mode: kontra_ui_view::GeometryMode,
) -> (Vec<Edit>, Option<El>) {
    read_impl(ui, face, tree, page, None, scale, pictures, g, mode)
}

#[allow(clippy::too_many_arguments)]
fn read_impl(
    ui: &mut Ui,
    face: usize,
    tree: &Interface,
    page: PageRef,
    index: Option<&kontra_ui_view::PageIndex>,
    scale: f64,
    pictures: Option<&crate::Pictures>,
    g: &mut Gesture,
    mode: kontra_ui_view::GeometryMode,
) -> (Vec<Edit>, Option<El>) {
    let mut edits = Vec::new();
    let owned_order;
    let owned_surfaces;
    let (order, surfaces, any_alpha): (&[WidgetRef], &[WidgetRef], bool) = match index {
        Some(idx) => (&idx.visible_order, &idx.gesture_surfaces, idx.any_alpha),
        None => {
            owned_order = tree.draw_order(page);
            owned_surfaces = gesture_surfaces(tree, &owned_order);
            let alpha = tree
                .widgets
                .iter()
                .any(|w| w.page == page && kontra_ui_view::has_alpha_hit(w));
            (&owned_order, &owned_surfaces, alpha)
        }
    };
    let pointer = ui.last_pointer();
    let latest = g.latest.take().or(pointer);
    if pointer.is_none()
        && let Some(n) = g.dragged_over.take()
        && hears_drag(tree, n)
    {
        edits.push(left(n));
    }
    let down = ui.last_buttons().primary;
    g.follow(tree);
    if !down {
        g.midi_drag_sent = None;
        if let Some((n, key)) = g.note_down.take() {
            edits.push(plain_edit(
                WidgetRef(n),
                Set::Note {
                    key,
                    velocity: 0,
                    on: false,
                },
            ));
        }
    }
    if let Some(pics) = pictures
        && any_alpha
    {
        let pid = kontra_ui_view::page_surface(face);
        let pr = hit(ui, pid.clone());
        let secondary = ui.clicked_with(&pid, Button::Secondary);
        let hit_res = if pr.pressed || secondary {
            ui.local_pos(&pid).and_then(|local| {
                let hit = match index {
                    Some(idx) => {
                        kontra_ui_view::hit_test_alpha_indexed(tree, idx, scale, pics, local, mode)
                    }
                    None => kontra_ui_view::hit_test_alpha(tree, page, scale, pics, local, mode),
                };
                hit.map(|h| (local, h))
            })
        } else {
            None
        };
        if let Some((local, (hit_w, uv))) = hit_res
            && let Some(w) = tree.widgets.get(hit_w.0)
        {
            let keys = to_ui_mods(pr.press_mods);
            if secondary {
                if let Some(m) = w.context_menu {
                    g.menu = Some(m.0);
                    g.menu_of = tree.widgets.get(m.0).map(|mw| ident(tree, m, mw));
                    g.close_learn_menu();
                } else if cc_learnable(w) {
                    g.open_learn_menu(tree, hit_w, w, [f64::from(local.x), f64::from(local.y)]);
                }
            } else if pr.pressed {
                g.close_learn_menu();
                match &w.binding {
                    model::Binding::Note { key, velocity } => {
                        trigger_note(ui, g, &mut edits, (hit_w, *key, velocity), uv, keys);
                    }
                    model::Binding::Rebuild { option, value } => edits.push(Edit {
                        widget: hit_w,
                        to: Set::Rebuild {
                            option: option.clone(),
                            value: value.clone(),
                        },
                        keys,
                    }),
                    _ => {}
                }
            }
        }
    }
    let mut over = Vec::new();
    // When backed by `PageIndex`, process all hover watchers (visible AND hidden)
    // so newly hidden hover areas still emit `Set::Value(0.)`.
    if let Some(idx) = index {
        for &n in &idx.hover_watchers {
            let Some(w) = tree.widgets.get(n.0) else {
                continue;
            };
            let key = area(tree.page_rect(n));
            let edit = if tree.visible(n) {
                hover(
                    ui,
                    &surface(face, n.0),
                    (n, w, key),
                    scale,
                    pointer,
                    g,
                    &mut over,
                )
            } else {
                g.hovered
                    .contains(&key)
                    .then(|| plain_edit(n, Set::Value(0.)))
            };
            edits.extend(edit);
        }
    }
    let mut wheel_consumed = false;
    let owned_lists;
    let virtual_lists: &[kontra_ui_view::VirtualList] = match index {
        Some(idx) => &idx.virtual_lists,
        None => {
            owned_lists = kontra_ui_view::detect_virtual_lists_for_page(tree, page);
            &owned_lists
        }
    };
    for (i, &n) in order.iter().enumerate() {
        if index.is_none()
            && let Some(w) = tree.widgets.get(n.0).filter(|w| hovers(w))
        {
            let key = area(tree.page_rect(n));
            let edit = if tree.visible(n) {
                hover(
                    ui,
                    &surface(face, n.0),
                    (n, w, key),
                    scale,
                    pointer,
                    g,
                    &mut over,
                )
            } else {
                g.hovered
                    .contains(&key)
                    .then(|| plain_edit(n, Set::Value(0.)))
            };
            edits.extend(edit);
            continue;
        }
        if let Some(w) = tree.widgets.get(n.0)
            && w.viewport.is_some()
            && (index.is_some() || tree.visible(n))
        {
            let vp_id = format!("kontra-v-{face}-{}", n.0);
            if wheel_at(ui, &vp_id).is_some() {
                wheel_consumed = true;
            }
        }
        let Some(w) = tree.widgets.get(n.0).filter(|w| {
            !hovers(w)
                && takes_input(w)
                && (index.is_some() || tree.visible(n))
                && !kontra_ui_view::has_alpha_hit(w)
        }) else {
            continue;
        };
        let grip = surfaces.get(i).unwrap_or(&n).0;
        let id = surface(face, grip);
        if ui.clicked_with(&id, Button::Secondary) {
            if w.context_menu.is_none() && cc_learnable(w) {
                let r = tree.page_rect(n);
                g.open_learn_menu(
                    tree,
                    n,
                    w,
                    [(r.x + r.width * 0.5) * scale, (r.y + r.height) * scale],
                );
                continue;
            }
            g.close_learn_menu();
        }
        let r = hit(ui, id.clone());
        if r.pressed && g.learn_menu.is_some() {
            g.close_learn_menu();
        }
        let keys = match w.kind {
            Kind::Menu { .. } | Kind::ValueEdit { .. } => model::UiModifiers::default(),
            _ => to_ui_mods(r.press_mods),
        };
        let edit = |to| Edit {
            widget: n,
            to,
            keys,
        };
        if let Some(rng) = range(&w.kind) {
            let vl_sb = virtual_lists.iter().any(|vl| vl.scrollbar == n);
            let is_sb = is_vertical_scrollbar(w, tree.page_rect(n), vl_sb);
            if read_range(
                ui,
                face,
                tree,
                n,
                w,
                rng,
                &id,
                &r,
                scale,
                (pointer, latest, down),
                g,
                &edit,
                &mut edits,
                is_sb,
            ) {
                wheel_consumed = true;
            }
            continue;
        }
        if matches!(w.kind, Kind::FileSelector { .. }) && wheel_at(ui, &id).is_some() {
            wheel_consumed = true;
        }
        let now = w.number();
        match &w.kind {
            Kind::Table { .. } if r.held => edits.extend(cells(ui, &id, r.drag_delta, w, &edit)),
            Kind::Xy { .. } => edits.extend(pad(ui, &id, &r, (tree, n), g, &edit)),
            Kind::FileSelector { .. } => {
                edits.extend(browse(ui, &id, &r, (w, n.0), scale, g, &edit))
            }
            Kind::Label => {
                if let Some(area_idx) = w.active_index
                    && r.held
                    && (r.drag_total.x * r.drag_total.x + r.drag_total.y * r.drag_total.y) > 16.0
                    && g.midi_drag_sent != Some(n.0)
                {
                    g.midi_drag_sent = Some(n.0);
                    edits.push(edit(Set::MidiExportDrag { area_idx }));
                }
            }
            Kind::Button { momentary: true } => {
                if w.name.starts_with("native_ui wheel") {
                    if let Some(wheel) = wheel_at(ui, &id) {
                        let pos = nui_local_pos(ui, &id, w, scale, pointer.or(latest));
                        edits.push(edit(Set::Drag {
                            phase: DragPhase::Update,
                            position: pos,
                            start_position: pos,
                            delta: [f64::from(wheel.x), f64::from(wheel.y)],
                        }));
                    }
                } else if w.name.starts_with("native_ui drag") {
                    if r.pressed {
                        let pos = nui_local_pos(ui, &id, w, scale, pointer.or(latest));
                        g.nui_drag = Some(NuiDrag {
                            n: n.0,
                            of: ident(tree, n, w),
                            start: pos,
                            last: pos,
                        });
                        edits.push(edit(Set::Drag {
                            phase: DragPhase::Start,
                            position: pos,
                            start_position: pos,
                            delta: [0.0, 0.0],
                        }));
                    } else if let Some(d) = g.nui_drag.as_mut().filter(|d| d.n == n.0) {
                        let pos = nui_local_pos(ui, &id, w, scale, latest);
                        let delta = [pos[0] - d.last[0], pos[1] - d.last[1]];
                        if down {
                            if delta[0].abs() > 1e-6 || delta[1].abs() > 1e-6 {
                                d.last = pos;
                                edits.push(edit(Set::Drag {
                                    phase: DragPhase::Update,
                                    position: pos,
                                    start_position: d.start,
                                    delta,
                                }));
                            }
                        } else {
                            let start = d.start;
                            g.nui_drag = None;
                            edits.push(edit(Set::Drag {
                                phase: DragPhase::Complete,
                                position: pos,
                                start_position: start,
                                delta,
                            }));
                        }
                    }
                } else if w.name.starts_with("native_ui tap") {
                    let single_tap_active = w
                        .name
                        .strip_prefix("native_ui tap")
                        .unwrap_or("")
                        .split_whitespace()
                        .take(2)
                        .filter_map(|s| s.parse::<u32>().ok())
                        .any(|v| v > 0);
                    if ui.double_click(&id) {
                        g.tap = None;
                        edits.push(edit(Set::DoubleTap {
                            position: nui_local_pos(ui, &id, w, scale, pointer.or(latest)),
                        }));
                    } else if r.pressed && single_tap_active {
                        if now != 1. {
                            edits.push(edit(Set::Value(1.)));
                        }
                        g.tap = Some((n.0, ident(tree, n, w)));
                    } else if !down && g.tap.as_ref().is_some_and(|t| t.0 == n.0) {
                        g.tap = None;
                        edits.push(edit(Set::Value(0.)));
                    }
                } else if r.pressed {
                    match &w.binding {
                        model::Binding::Note { key, velocity } => {
                            let uv = local_uv(ui, &id);
                            trigger_note(ui, g, &mut edits, (n, *key, velocity), uv, keys);
                        }
                        model::Binding::Rebuild { option, value } => {
                            edits.push(edit(Set::Rebuild {
                                option: option.clone(),
                                value: value.clone(),
                            }))
                        }
                        _ => {
                            if now != 1. {
                                edits.push(edit(Set::Value(1.)));
                            }
                            g.tap = Some((n.0, ident(tree, n, w)));
                        }
                    }
                } else if !down && g.tap.as_ref().is_some_and(|t| t.0 == n.0) {
                    g.tap = None;
                    edits.push(edit(Set::Value(0.)));
                }
            }
            Kind::Button { .. } | Kind::Switch => {
                if (if w.activate_on_press {
                    r.pressed
                } else {
                    r.clicked
                }) || r.key_activated
                {
                    match &w.binding {
                        model::Binding::Rebuild { option, value } => {
                            edits.push(edit(Set::Rebuild {
                                option: option.clone(),
                                value: value.clone(),
                            }))
                        }
                        model::Binding::Note { key, velocity } => {
                            let (u, v) = local_uv(ui, &id);
                            edits.push(edit(Set::Note {
                                key: *key,
                                velocity: velocity.velocity(u, v),
                                on: true,
                            }));
                            edits.push(edit(Set::Note {
                                key: *key,
                                velocity: 0,
                                on: false,
                            }));
                        }
                        _ => edits.push(edit(Set::Value(if now != 0. { 0. } else { 1. }))),
                    }
                }
            }
            Kind::Menu { items } if r.clicked || r.key_activated => {
                if w.menu_cycle {
                    let shown: Vec<&model::MenuItem> = items.iter().filter(|i| i.visible).collect();
                    if !shown.is_empty() {
                        let cur = shown
                            .iter()
                            .position(|i| i.value == w.number().round() as i32);
                        let next = cur.map_or(0, |idx| (idx + 1) % shown.len());
                        if let Some(item) = shown.get(next) {
                            edits.push(edit(menu_pick_set(w, item)));
                        }
                    }
                } else {
                    g.menu = (g.menu != Some(n.0)).then_some(n.0);
                    g.menu_of = g.menu.map(|_| ident(tree, n, w));
                }
            }
            Kind::TextEdit if ui.double_click(&id) => {
                let at = ui
                    .local_pos(&id)
                    .zip(surface_size(ui, &id))
                    .map_or(0, |(p, (sw, sh))| {
                        kontra_ui_view::char_at(ui, tree, w, (sw, sh, scale), f64::from(p.x))
                    });
                type_into(
                    ui,
                    g,
                    (face, n),
                    ident(tree, n, w),
                    w.text.clone(),
                    word(&w.text, at),
                );
            }
            Kind::TextEdit if (r.clicked || r.key_activated) && g.entry.is_none() => {
                let end = w.text.chars().count();
                type_into(
                    ui,
                    g,
                    (face, n),
                    ident(tree, n, w),
                    w.text.clone(),
                    (end, end),
                );
            }
            _ => {}
        }
    }
    // KSP virtualized lists (e.g. Analog Strings' 22 preset button rows beside
    // `$browser__scrollbar`): when the pointer hovers over the list rows and no
    // range/viewport widget under the pointer consumed the wheel event, route
    // the wheel delta directly to the adjacent scrollbar slider.
    if !wheel_consumed
        && !virtual_lists.is_empty()
        && let Some(ptr) = pointer
    {
        let wheel = ui.wheel();
        if wheel.y.is_finite() && wheel.y != 0.0 {
            let above = tree
                .pages
                .get(page.0)
                .map_or(0.0, |p| f64::from(p.background.above));
            for vl in virtual_lists {
                let sb = vl.scrollbar;
                let Some(sw) = tree.widgets.get(sb.0) else {
                    continue;
                };
                let Some(rng) = range(&sw.kind) else {
                    continue;
                };
                let sb_id = surface(face, sb.0);
                let Some((sb_origin, _)) = surface_frame(ui, &sb_id) else {
                    continue;
                };
                let sb_page = tree.page_rect(sb);
                let page_origin_x = f64::from(sb_origin.x) - sb_page.x * scale;
                let page_origin_y = f64::from(sb_origin.y) - (sb_page.y + above) * scale;
                let lx = page_origin_x + vl.bbox.x * scale;
                let ly = page_origin_y + (vl.bbox.y + above) * scale;
                let lw = vl.bbox.width * scale;
                let lh = vl.bbox.height * scale;
                if f64::from(ptr.x) >= lx
                    && f64::from(ptr.y) >= ly
                    && f64::from(ptr.x) < lx + lw
                    && f64::from(ptr.y) < ly + lh
                {
                    let now = sw.number();
                    let next = wheel_value_with_step(
                        sw,
                        rng,
                        now,
                        f64::from(wheel.y),
                        ui.mods().shift,
                        WHEEL_SCROLLBAR_STEP,
                    );
                    if next != now {
                        edits.push(Edit {
                            widget: sb,
                            to: Set::Value(next),
                            keys: to_ui_mods(ui.mods()),
                        });
                    }
                    ui.request_frame();
                    break;
                }
            }
        }
    }
    g.hovered = over;
    let popup =
        menu(ui, face, tree, g, &mut edits).or_else(|| entry(ui, face, tree, g, &mut edits));
    (edits, popup)
}

fn hover(
    ui: &Ui,
    id: &str,
    (n, w, key): (WidgetRef, &model::Widget, [i64; 4]),
    scale: f64,
    pointer: Option<Vec2>,
    g: &Gesture,
    over: &mut Vec<[i64; 4]>,
) -> Option<Edit> {
    let inside = pointer
        .zip(surface_frame(ui, id))
        .is_some_and(|(p, (origin, _))| rect_contains(p, origin, w.rect, scale));
    if inside {
        over.push(key);
    }
    (inside != g.hovered.contains(&key))
        .then(|| plain_edit(n, Set::Value(if inside { 1. } else { 0. })))
}

/// A file drag over `page`: the topmost mouse area under it hears drops/drags.
pub fn files(
    ui: &Ui,
    face: usize,
    (tree, page): (&Interface, PageRef),
    scale: f64,
    drag: &FileDrag,
    g: &mut Gesture,
) -> Vec<Edit> {
    let target = tree.draw_order(page).iter().rev().find_map(|&n| {
        let w = tree.widgets.get(n.0).filter(|_| tree.visible(n))?;
        let Kind::MouseArea { takes, drag: hears } = w.kind else {
            return None;
        };
        let (origin, _) = surface_frame(ui, &surface(face, n.0))?;
        let items = taken(&drag.paths, takes);
        (rect_contains(drag.at, origin, w.rect, scale) && !items.is_empty())
            .then_some((n, hears, items))
    });
    let mut edits = Vec::new();
    let now = target.as_ref().map(|t| t.0);
    if g.dragged_over != now || drag.dropped {
        if let Some(n) = g
            .dragged_over
            .filter(|&n| Some(n) != now && hears_drag(tree, n))
        {
            edits.push(left(n));
        }
        if let Some((n, hears, items)) = target
            && (drag.dropped || hears)
        {
            edits.push(plain_edit(
                n,
                Set::Drop {
                    drop: drag.dropped,
                    over: true,
                    items,
                },
            ));
        }
    }
    g.dragged_over = now.filter(|_| !drag.dropped);
    edits
}

fn hears_drag(tree: &Interface, n: WidgetRef) -> bool {
    tree.widgets
        .get(n.0)
        .is_some_and(|w| matches!(w.kind, Kind::MouseArea { drag: true, .. }))
}

fn left(n: WidgetRef) -> Edit {
    plain_edit(
        n,
        Set::Drop {
            drop: false,
            over: false,
            items: Vec::new(),
        },
    )
}

fn taken(paths: &[String], takes: [u16; 3]) -> Vec<(u8, String)> {
    let kind = |p: &str| match AsRef::<std::path::Path>::as_ref(p)
        .extension()?
        .to_str()?
        .to_ascii_lowercase()
        .as_str()
    {
        "wav" | "aif" | "aiff" | "ncw" | "flac" | "ogg" | "mp3" => Some(0u8),
        "mid" | "midi" => Some(1),
        "nka" | "uvip" | "m5p" | "uviws" | "dspreset" | "sfz" | "xml" | "json" => Some(2),
        _ => None,
    };
    let kinds: Vec<(u8, String)> = paths
        .iter()
        .filter_map(|p| Some((kind(p)?, p.clone())))
        .collect();
    kinds
        .iter()
        .filter(|(k, _)| match takes.get(usize::from(*k)) {
            Some(0) | None => false,
            Some(1) => kinds.iter().filter(|(j, _)| *j == *k).count() == 1,
            Some(_) => true,
        })
        .cloned()
        .collect()
}

fn cells(
    ui: &Ui,
    id: &str,
    delta: Vec2,
    w: &model::Widget,
    edit: &dyn Fn(Set) -> Edit,
) -> Vec<Edit> {
    let Kind::Table {
        columns,
        range,
        steps_shown,
        ..
    } = w.kind
    else {
        return Vec::new();
    };
    let shown = steps_shown
        .filter(|&s| s > 0)
        .unwrap_or(columns)
        .min(columns);
    let (Some(pos), Some((sw, sh))) = (ui.local_pos(id), surface_size(ui, id)) else {
        return Vec::new();
    };
    if shown == 0 || sw <= 0. || sh <= 0. {
        return Vec::new();
    }
    let at =
        |x: f32| ((f64::from(x) / sw * f64::from(shown)).floor().max(0.) as u32).min(shown - 1);
    let height = |y: f64| {
        snap(
            range,
            range.max - (y / sh).clamp(0., 1.) * (range.max - range.min),
        )
    };
    let from = Vec2::new(pos.x - delta.x, pos.y - delta.y);
    let (first, last) = (at(from.x), at(pos.x));
    let count = first.abs_diff(last);
    (0..=count)
        .filter_map(|step| {
            let k = if count == 0 {
                1.
            } else {
                f64::from(step) / f64::from(count)
            };
            let c = if last >= first {
                first + step
            } else {
                first - step
            };
            let v = height(f64::from(from.y) + f64::from(pos.y - from.y) * k);
            (w.cell(c) != Some(v)).then(|| edit(Set::Cell(c, v)))
        })
        .collect()
}

fn pad(
    ui: &Ui,
    id: &str,
    r: &Hit,
    (tree, n): (&Interface, model::WidgetRef),
    g: &mut Gesture,
    edit: &dyn Fn(Set) -> Edit,
) -> Vec<Edit> {
    use kontra_ui_view::xy;
    let Some(w) = tree.widgets.get(n.0) else {
        return Vec::new();
    };
    let Kind::Xy {
        cursors,
        sensitivity,
        mouse_mode,
    } = w.kind
    else {
        return Vec::new();
    };
    let (Some(pos), Some((sw, _))) = (ui.local_pos(id), surface_size(ui, id)) else {
        return Vec::new();
    };
    let points = (w.rect.width, w.rect.height);
    if points.0 <= 0. || sw <= 0. {
        return Vec::new();
    }
    let k = sw / points.0;
    let at = (f64::from(pos.x) / k, f64::from(pos.y) / k);
    let art = |i| xy::art_size(tree, w, i);
    let rect = |i| xy::rect(w, i, points, art(i));
    let inside = |i| {
        rect(i).is_some_and(|[x, y, cw, ch]| {
            (x..x + cw).contains(&at.0) && (y..y + ch).contains(&at.1)
        })
    };
    let mode = mouse_mode.unwrap_or(0);
    let active = xy::active(w).min(cursors.saturating_sub(1));
    if r.pressed {
        let cursor = match mode {
            0 => inside(active).then_some(active),
            1 => Some(active),
            _ => Some((0..cursors).rev().find(|&i| inside(i)).unwrap_or(active)),
        };
        g.xy = cursor.and_then(|c| Some((n.0, c, xy::corner(w, c, points, art(c))?)));
        if cursor.is_none() && w.reports_release {
            return w
                .cell(2 * active)
                .map(|v| edit(Set::MouseCell(2 * active, v, 1)))
                .into_iter()
                .collect();
        }
    }
    let Some((_, c, start)) = g.xy.filter(|(p, ..)| *p == n.0) else {
        return Vec::new();
    };
    let event = if r.pressed {
        1
    } else if r.released || !r.held {
        2
    } else {
        3
    };
    let stands = |ev| w.cell(2 * c).map(|v| edit(Set::MouseCell(2 * c, v, ev)));
    let mut out: Vec<Edit> = stands(1)
        .filter(|_| r.pressed && w.reports_release)
        .into_iter()
        .collect();
    if r.released || !r.held {
        g.xy = None;
        out.extend(stands(2).filter(|_| r.released && w.reports_release));
        return out;
    }
    let [_, _, cw, ch] = rect(c).unwrap_or([0., 0., xy::CURSOR, xy::CURSOR]);
    let corner = if mode >= 2 {
        let half = |s: f64| {
            if art(c).is_some() {
                s / 2.
            } else {
                (s - 1.) / 2.
            }
        };
        (at.0 - half(cw), at.1 - half(ch))
    } else {
        let [sx, sy] = sensitivity.map(|s| f64::from(s.unwrap_or(1000)) / 1000.);
        (
            start.0 + f64::from(r.drag_total.x) / k * sx,
            start.1 + f64::from(r.drag_total.y) / k * sy,
        )
    };
    let (x, y) = xy::value(corner, points, art(c));
    out.extend(
        [(2 * c, x), (2 * c + 1, y)]
            .into_iter()
            .filter(|&(cell, v)| w.cell(cell).is_some_and(|now| (now - v).abs() > 1e-9))
            .map(|(cell, v)| edit(Set::MouseCell(cell, v, event))),
    );
    out
}

fn menu(
    ui: &mut Ui,
    face: usize,
    tree: &Interface,
    g: &mut Gesture,
    edits: &mut Vec<Edit>,
) -> Option<El> {
    let m = g.menu?;
    let w = tree.widgets.get(m)?;
    let Kind::Menu { items } = &w.kind else {
        return None;
    };
    let id = surface(face, m);
    if let Some(hierarchy) = &w.menu_hierarchy {
        return sub_menu(ui, &id, (m, hierarchy, items), g, edits);
    }
    let shown: Vec<&model::MenuItem> = items.iter().filter(|i| i.visible).collect();
    let labels: Vec<&str> = shown.iter().map(|i| i.text.as_str()).collect();
    let current = shown.iter().position(|i| i.value == w.number() as i32);
    let mut open = true;
    let menu = kontra_design::menu(ui, &mut open, &id, &labels, current);
    if let Some(item) = menu.changed.and_then(|k| shown.get(k)) {
        edits.push(plain_edit(WidgetRef(m), menu_pick_set(w, item)));
    }
    if !open {
        g.menu = None;
        return None;
    }
    Some(menu.el)
}

fn browse(
    ui: &mut Ui,
    id: &str,
    r: &Hit,
    (w, n): (&model::Widget, usize),
    scale: f64,
    g: &mut Gesture,
    edit: &dyn Fn(Set) -> Edit,
) -> Vec<Edit> {
    use kontra_ui_view::files;
    let Kind::FileSelector {
        base_path,
        files: listed,
        column_width,
        ..
    } = &w.kind
    else {
        return Vec::new();
    };
    let (mut path, mut tops) = g.files.iter().find(|(m, ..)| *m == n).map_or_else(
        || (w.text.clone(), Vec::new()),
        |(_, p, t)| (p.clone(), t.clone()),
    );
    let base = base_path.as_deref().unwrap_or("");
    let Some((fw, fh)) = surface_size(ui, id).filter(|_| scale > 0.) else {
        return Vec::new();
    };
    let size = (fw / scale, fh / scale);
    let pos = ui
        .local_pos(id)
        .map(|p| (f64::from(p.x) / scale, f64::from(p.y) / scale));
    let mut cols = files::columns(base, &path, *listed);
    let mut lay = files::Layout::of(&cols, *column_width, size);
    let full = |c: &files::Column, i: usize| {
        c.entries
            .get(i)
            .map(|e| (c.dir.join(&e.name).to_string_lossy().into_owned(), e.folder))
    };
    let (mut picked, mut moved) = (None, false);
    if let Some((p, folder)) = pos
        .and_then(|p| lay.hit(&cols, &tops, p))
        .and_then(|(c, i)| full(cols.get(c)?, i))
        .filter(|_| r.clicked || ui.double_click(id))
    {
        if ui.double_click(id) && !folder {
            picked = Some(p.clone());
        }
        moved = p != path;
        path = p;
    }
    let deepest = cols.iter().rposition(|c| c.picked.is_some());
    for k in focused_keys(ui, id) {
        let col = deepest.and_then(|c| cols.get(c));
        let now = col.and_then(|c| c.picked);
        let to = match k.key {
            Key::Up => now.map(|i| i.saturating_sub(1)),
            Key::Down => now.map(|i| i + 1),
            Key::Enter => {
                picked = col
                    .zip(now)
                    .and_then(|(c, i)| full(c, i))
                    .filter(|(_, folder)| !folder)
                    .map(|(p, _)| p)
                    .or(picked);
                None
            }
            _ => None,
        };
        if let Some((p, _)) = col.zip(to).and_then(|(c, i)| full(c, i)) {
            moved = p != path;
            path = p;
        }
    }
    if moved {
        cols = files::columns(base, &path, *listed);
        lay = files::Layout::of(&cols, *column_width, size);
    }
    tops.resize(cols.len(), 0);
    let wheel = wheel_at(ui, id);
    let under = pos.map(|(x, _)| ((x + lay.shift) / lay.pitch).floor().max(0.) as usize);
    for (c, (col, top)) in cols.iter().zip(tops.iter_mut()).enumerate() {
        let last = lay.last_top(col.entries.len());
        if let Some(wy) = wheel.map(|v| f64::from(v.y)).filter(|_| under == Some(c)) {
            let rows = (wy / files::ROW).round();
            let rows = if rows == 0. { wy.signum() } else { rows };
            *top = (f64::from(*top) + rows).clamp(0., f64::from(last)) as u32;
        }
        if let Some(p) = col
            .picked
            .filter(|_| moved)
            .and_then(|p| u32::try_from(p).ok())
        {
            let rows = u32::try_from(lay.rows.max(1)).unwrap_or(1);
            *top = (*top).min(p).max((p + 1).saturating_sub(rows));
        }
        *top = (*top).min(last);
    }
    match g.files.iter_mut().find(|(m, ..)| *m == n) {
        Some(kept) => *kept = (n, path.clone(), tops.clone()),
        None => g.files.push((n, path.clone(), tops.clone())),
    }
    let mut out = vec![edit(Set::Browse(path, tops))];
    out.extend(picked.map(|p| edit(Set::Text(p))));
    out
}

fn sub_menu(
    ui: &mut Ui,
    id: &str,
    (m, nodes, items): (usize, &[model::MenuNode], &[model::MenuItem]),
    g: &mut Gesture,
    edits: &mut Vec<Edit>,
) -> Option<El> {
    fn rows(nodes: &[model::MenuNode]) -> Vec<MenuItem<Option<usize>>> {
        nodes
            .iter()
            .map(|n| {
                if n.children.is_empty() {
                    item(n.label.as_str(), n.item_index)
                } else {
                    submenu(n.label.as_str(), rows(&n.children))
                }
            })
            .collect()
    }
    let mut open = true;
    let (el, picked) =
        kontra_design::with_kit(|kit| action_menu(ui, kit, id, &mut open, rows(nodes)));
    if let Some(item) = picked.flatten().and_then(|i| items.get(i)) {
        edits.push(plain_edit(WidgetRef(m), Set::Value(f64::from(item.value))));
    }
    if !open {
        g.menu = None;
        return None;
    }
    Some(el)
}

fn type_into(
    ui: &mut Ui,
    g: &mut Gesture,
    (face, n): (usize, WidgetRef),
    of: Ident,
    text: String,
    select: Span,
) {
    let ui_id = surface(face, n.0);
    ui.focus(format!("{ui_id}-entry"));
    g.entry = Some(Entry {
        n: n.0,
        of,
        ui_id,
        text,
        pending: Some(select),
    });
}

fn word(text: &str, i: usize) -> (usize, usize) {
    let chars: Vec<char> = text.chars().collect();
    let i = i.min(chars.len().saturating_sub(1));
    let space = |c: Option<&char>| c.is_some_and(|c| c.is_whitespace());
    let kind = space(chars.get(i));
    let from = (0..i)
        .rev()
        .find(|&j| space(chars.get(j)) != kind)
        .map_or(0, |j| j + 1);
    let to = (i..chars.len())
        .find(|&j| space(chars.get(j)) != kind)
        .unwrap_or(chars.len());
    (from, to)
}

fn entry(
    ui: &mut Ui,
    face: usize,
    tree: &Interface,
    g: &mut Gesture,
    edits: &mut Vec<Edit>,
) -> Option<El> {
    let mut entry = g.entry.take()?;
    let w = tree.widgets.get(entry.n)?;
    let id = surface(face, entry.n);
    let (field, popup) = (
        format!("{}-entry", entry.ui_id),
        format!("{}-popup", entry.ui_id),
    );
    let away = ui.dismissed(&[&id, &popup]);
    if (away && !matches!(w.kind, Kind::TextEdit))
        || focused_keys(ui, &field)
            .iter()
            .any(|k| k.key == Key::Escape)
    {
        return None;
    }
    if !away {
        let typed = kontra_design::entry(ui, field.as_str(), "", &mut entry.text);
        if let Some((from, to)) = entry.pending {
            if ui.focused(&field) {
                let text = &entry.text;
                let byte = |c: usize| text.char_indices().nth(c).map_or(text.len(), |(b, _)| b);
                let st = ui.local::<morf_kit_entry::EntryState>(&field);
                (st.anchor, st.caret) = (byte(from), byte(to));
                entry.pending = None;
            } else {
                ui.focus(&field);
            }
        }
        if !typed.submitted {
            g.entry = Some(entry);
            return Some(kontra_design::popup(&id, row![typed.el.w(TEXT * 6.0)]).id(popup));
        }
    }
    ui.blur();
    match &w.kind {
        Kind::ValueEdit { range, display, .. } => {
            if let Some(v) = entry
                .text
                .trim()
                .parse::<f64>()
                .ok()
                .filter(|v| v.is_finite())
            {
                edits.push(plain_edit(
                    WidgetRef(entry.n),
                    Set::Value(snap(*range, v * ratio(display))),
                ));
            }
        }
        Kind::TextEdit => edits.push(plain_edit(WidgetRef(entry.n), Set::Text(entry.text))),
        _ => {}
    }
    None
}

/// Shows `edits` in `tree` at once, before the host's next refresh.
pub fn apply(tree: &mut Interface, edits: &[Edit]) {
    let is_radio_note = |w: &model::Widget| {
        matches!(w.kind, Kind::Button { momentary: false })
            && matches!(w.binding, model::Binding::Note { .. })
    };
    for e in edits {
        if let Set::Note { on: true, .. } = &e.to
            && let Some(page) = tree
                .widgets
                .get(e.widget.0)
                .filter(|w| is_radio_note(w))
                .map(|w| w.page)
        {
            for (idx, other) in tree.widgets.iter_mut().enumerate() {
                if other.page == page && is_radio_note(other) {
                    let active = idx == e.widget.0;
                    other.initial_value = if active { 1.0 } else { 0.0 };
                    other.value = Some(model::Value::Integer(i32::from(active)));
                }
            }
            continue;
        }
        let Some(w) = tree.widgets.get_mut(e.widget.0) else {
            continue;
        };
        match (&e.to, &mut w.value) {
            (Set::Text(text), _) => w.text.clone_from(text),
            (
                Set::Drop { .. }
                | Set::Drag { .. }
                | Set::DoubleTap { .. }
                | Set::Note { .. }
                | Set::MidiExportDrag { .. },
                _,
            ) => {}
            (Set::Rebuild { value, .. }, _) => {
                if let Some(idx) = w.rebuild_values.iter().position(|v| v == value) {
                    w.value = Some(model::Value::Integer(idx as i32));
                }
            }
            (Set::Browse(path, shown), _) => {
                w.text.clone_from(path);
                if let Kind::FileSelector { tops, .. } = &mut w.kind {
                    tops.clone_from(shown);
                }
            }
            (&Set::Cell(k, v) | &Set::MouseCell(k, v, _), Some(model::Value::Integers(cells))) => {
                if let Some(c) = cells.get_mut(k as usize) {
                    *c = v.round() as i32;
                }
            }
            (&Set::Cell(k, v) | &Set::MouseCell(k, v, _), Some(model::Value::Reals(cells))) => {
                if let Some(c) = cells.get_mut(k as usize) {
                    *c = v;
                }
            }
            (Set::Cell(..) | Set::MouseCell(..), _) => {}
            (&Set::Value(v), Some(model::Value::Real(_))) => w.value = Some(model::Value::Real(v)),
            (&Set::Value(v), None) if matches!(w.binding, model::Binding::Param(_)) => {
                w.value = Some(model::Value::Real(v));
            }
            (&Set::Value(v), _) => w.value = Some(model::Value::Integer(v.round() as i32)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A knob dragged up half its 200-point sweep moves in the frame that
    /// answers the move, not the one after it: the edit that frame sends,
    /// and the value it draws, are already the new one.
    #[test]
    fn a_drag_follows_the_pointer_of_the_frame_it_answers() {
        let mut tree = Interface::default();
        tree.pages.push(kontra_ui_model::Page {
            size: model::Size {
                width: 200.,
                height: 200.,
            },
            ..Default::default()
        });
        let range = model::Range {
            min: 0.,
            max: 100.,
            default: 0.,
            step: Some(1.),
        };
        let display = model::Display::default();
        let rect = model::Rect::new(10, 10, 50, 50);
        let mut knob = model::Widget::new("$k", PageRef(0), rect, Kind::Knob { range, display });
        knob.value = Some(model::Value::Integer(0));
        tree.widgets.push(knob);
        let (mut ui, mut g) = (crate::ui(), Gesture::default());
        let mut pictures = crate::Pictures::new(Box::new(|_| None));
        let mut frame = |at: Vec2, down: bool, tree: &mut Interface| {
            let was_down = ui.last_buttons().primary;
            let pressed = (!was_down && down).then_some(Button::Primary);
            let released = (was_down && !down).then_some(Button::Primary);
            let buttons = if down {
                Buttons::PRIMARY
            } else {
                Buttons::default()
            };
            let input = Input {
                pointer: PointerInput {
                    pos: Some(at),
                    down: buttons,
                    pressed,
                    released,
                    ..Default::default()
                },
                ..Default::default()
            };
            ui.begin_frame(input, Size::new(200., 200.), 1. / 60.);
            g.latest = Some(at);
            let (edits, _) = read(&mut ui, 0, tree, PageRef(0), 1., &mut g);
            apply(tree, &edits);
            let (page, _) =
                crate::view::page(&mut ui, 0, tree, PageRef(0), &mut pictures, (1., &[]));
            let _ = ui.end_frame(page);
            edits
        };
        let on = Vec2::new(35., 35.);
        frame(on, false, &mut tree);
        frame(on, true, &mut tree);
        frame(on, true, &mut tree);
        let moved = frame(Vec2::new(35., -65.), true, &mut tree);
        assert_eq!(
            moved.iter().map(|e| e.to.clone()).collect::<Vec<_>>(),
            [Set::Value(50.)],
            "the move's own frame sends it"
        );
        assert_eq!(tree.widgets[0].number(), 50.);
    }

    /// The reference's own example: an exponential [1; 10000] puts 0, 25,
    /// 50, 75 and 100 % at 1, 10, 100, 1000 and 10000.
    #[test]
    fn mappers_follow_the_reference_formulas() {
        let r = model::Range {
            min: 1.,
            max: 10_000.,
            default: 1.,
            step: None,
        };
        for (pos, v) in [
            (0., 1.),
            (0.25, 10.),
            (0.5, 100.),
            (0.75, 1000.),
            (1., 10_000.),
        ] {
            assert!((mapped(Some("Exponential"), r, pos, false) - v).abs() < 1e-6 * v);
            assert!((mapped(Some("Exponential"), r, v, true) - pos).abs() < 1e-9);
        }
        let r = model::Range {
            min: 0.,
            max: 8.,
            default: 0.,
            step: None,
        };
        assert_eq!(mapped(Some("Cubic"), r, 0.5, false), 1.);
        assert_eq!(mapped(Some("CubeRoot"), r, 0.125, false), 4.);
        assert!((mapped(Some("Quadratic"), r, 2., true) - 0.5).abs() < 1e-12);
    }

    #[test]
    fn wheel_step_is_decoupled_from_notch_lines_and_drag_travel() {
        let range = model::Range {
            min: 0.,
            max: 100.,
            default: 25.,
            step: Some(1.),
        };
        let knob = model::Widget::new(
            "$knob",
            PageRef(0),
            model::Rect::new(0, 0, 40, 40),
            Kind::Knob {
                range,
                display: model::Display::default(),
            },
        );
        // 1 reference line (20 px) moves 10% (25 -> 15).
        assert_eq!(wheel_value(&knob, range, 25., 20., false), 15.);
        // A high-NOTCH_LINES host event (e.g. 10 * 20 = 200 px or 500 px) is
        // capped to the same 10% per notch rather than pegging the control.
        assert_eq!(wheel_value(&knob, range, 50., 200., false), 40.);
        assert_eq!(wheel_value(&knob, range, 50., -500., false), 60.);
        // Shift gives 10x finer wheel resolution (1% per notch).
        assert_eq!(wheel_value(&knob, range, 50., 20., true), 49.);
        assert_eq!(wheel_value(&knob, range, 50., 200., true), 49.);
        // Small trackpad deltas stay smooth and proportional.
        assert_eq!(wheel_value(&knob, range, 50., 4., false), 48.);
        // Zero and non-finite deltas are no-ops.
        assert_eq!(wheel_value(&knob, range, 50., 0., false), 50.);
        assert_eq!(wheel_value(&knob, range, 50., f64::NAN, false), 50.);
        // A slider wheel notch moves 0.25% of its range, not 10%.
        let slider_range = model::Range {
            min: 0.,
            max: 1000. * 100.,
            default: 50_000.,
            step: Some(1.),
        };
        let slider = model::Widget::new(
            "$slider",
            PageRef(0),
            model::Rect::new(0, 0, 36, 198),
            Kind::Slider {
                range: slider_range,
                orientation: model::Orientation::Vertical,
            },
        );
        assert_eq!(
            wheel_value(&slider, slider_range, 50_000., 40., false),
            49_750.
        );
        assert_eq!(
            wheel_value(&slider, slider_range, 50_000., 20., false),
            49_875.
        );
        assert_eq!(
            wheel_value(&slider, slider_range, 50_000., -200., false),
            50_250.
        );
        assert_eq!(
            wheel_value(&slider, slider_range, 50_000., 40., true),
            49_975.
        );

        // Coarse stepped knob (0..=4, step 1) never stalls on a wheel notch.
        let stepped = model::Range {
            min: 0.,
            max: 4.,
            default: 0.,
            step: Some(1.),
        };
        assert_eq!(wheel_value(&knob, stepped, 2., -20., false), 3.);
        // A descending range moves one way for small and large deltas alike.
        let desc = model::Range {
            min: 10.,
            max: 0.,
            default: 5.,
            step: Some(1.),
        };
        let small = wheel_value(&knob, desc, 5., -4., false);
        let large = wheel_value(&knob, desc, 5., -20., false);
        assert!(small < 5. && large < 5., "small={small} large={large}");
        assert_eq!(wheel_value(&knob, stepped, 2., 20., false), 1.);

        // ValueEdit steps by its discrete unit notch regardless of NOTCH_LINES.
        let edit_range = model::Range {
            min: 0.,
            max: 127.,
            default: 64.,
            step: Some(1.),
        };
        let edit = model::Widget::new(
            "$edit",
            PageRef(0),
            model::Rect::new(0, 0, 60, 18),
            Kind::ValueEdit {
                range: edit_range,
                display: model::Display::default(),
                arrows: true,
            },
        );
        assert_eq!(wheel_value(&edit, edit_range, 64., -20., false), 65.);
        assert_eq!(wheel_value(&edit, edit_range, 64., -200., false), 65.);
        assert_eq!(wheel_value(&edit, edit_range, 64., 200., false), 63.);
    }

    #[test]
    fn non_momentary_note_keyswitches_emit_note_pulse_and_radio_exclusivity() {
        let mut tree = Interface::default();
        tree.pages.push(kontra_ui_model::Page {
            size: model::Size {
                width: 240.,
                height: 60.,
            },
            ..Default::default()
        });
        for (idx, (key, active)) in [(24u8, true), (26u8, false)].into_iter().enumerate() {
            let mut btn = model::Widget::new(
                format!("ample_ks_{idx}"),
                PageRef(0),
                model::Rect::new((idx as i32) * 100, 0, 90, 40),
                Kind::Button { momentary: false },
            );
            btn.binding = model::Binding::Note {
                key,
                velocity: model::VelocityFrom::Fixed(100),
            };
            btn.initial_value = if active { 1.0 } else { 0.0 };
            btn.value = Some(model::Value::Integer(i32::from(active)));
            tree.widgets.push(btn);
        }

        let (mut ui, mut g) = (crate::ui(), Gesture::default());
        let mut pictures = crate::Pictures::new(Box::new(|_| None));
        let mut frame = |at: Vec2, down: bool, tree: &mut Interface| {
            let was_down = ui.last_buttons().primary;
            let pressed = (!was_down && down).then_some(Button::Primary);
            let released = (was_down && !down).then_some(Button::Primary);
            let buttons = if down {
                Buttons::PRIMARY
            } else {
                Buttons::default()
            };
            let input = Input {
                pointer: PointerInput {
                    pos: Some(at),
                    down: buttons,
                    pressed,
                    released,
                    ..Default::default()
                },
                ..Default::default()
            };
            ui.begin_frame(input, Size::new(240., 60.), 1. / 60.);
            g.latest = Some(at);
            let (edits, _) = read(&mut ui, 0, tree, PageRef(0), 1., &mut g);
            apply(tree, &edits);
            let (page, _) =
                crate::view::page(&mut ui, 0, tree, PageRef(0), &mut pictures, (1., &[]));
            let _ = ui.end_frame(page);
            edits
        };

        let click_at = Vec2::new(140., 20.);
        frame(click_at, false, &mut tree);
        frame(click_at, true, &mut tree);
        let edits = frame(click_at, false, &mut tree);

        assert_eq!(
            edits.iter().map(|e| &e.to).collect::<Vec<_>>(),
            vec![
                &Set::Note {
                    key: 26,
                    velocity: 100,
                    on: true,
                },
                &Set::Note {
                    key: 26,
                    velocity: 0,
                    on: false,
                },
            ]
        );
        assert_eq!(tree.widgets[0].value, Some(model::Value::Integer(0)));
        assert_eq!(tree.widgets[1].value, Some(model::Value::Integer(1)));
    }

    #[test]
    fn menu_cycle_steps_to_next_visible_item_and_wraps_modulo_len() {
        let mut tree = Interface::default();
        tree.pages.push(kontra_ui_model::Page {
            size: model::Size {
                width: 120.,
                height: 40.,
            },
            ..Default::default()
        });
        let mut btn = model::Widget::new(
            "mode_cycle",
            PageRef(0),
            model::Rect::new(0, 0, 100, 32),
            Kind::Menu {
                items: vec![
                    model::MenuItem {
                        text: "A".into(),
                        value: 1,
                        visible: true,
                    },
                    model::MenuItem {
                        text: "Hidden".into(),
                        value: 2,
                        visible: false,
                    },
                    model::MenuItem {
                        text: "B".into(),
                        value: 3,
                        visible: true,
                    },
                ],
            },
        );
        btn.menu_cycle = true;
        btn.initial_value = 1.0;
        btn.value = Some(model::Value::Integer(1));
        tree.widgets.push(btn);

        let (mut ui, mut g) = (crate::ui(), Gesture::default());
        let mut pictures = crate::Pictures::new(Box::new(|_| None));
        let pos = Vec2::new(50., 16.);

        let mut click = |tree: &mut Interface| -> Vec<Edit> {
            let mut step = |down: bool, tree: &mut Interface| {
                let was_down = ui.last_buttons().primary;
                let pressed = (!was_down && down).then_some(Button::Primary);
                let released = (was_down && !down).then_some(Button::Primary);
                let buttons = if down {
                    Buttons::PRIMARY
                } else {
                    Buttons::default()
                };
                let input = Input {
                    pointer: PointerInput {
                        pos: Some(pos),
                        down: buttons,
                        pressed,
                        released,
                        ..Default::default()
                    },
                    ..Default::default()
                };
                ui.begin_frame(input, Size::new(120., 40.), 1. / 60.);
                g.latest = Some(pos);
                let (edits, _) = read(&mut ui, 0, tree, PageRef(0), 1., &mut g);
                apply(tree, &edits);
                let (page, _) =
                    crate::view::page(&mut ui, 0, tree, PageRef(0), &mut pictures, (1., &[]));
                let _ = ui.end_frame(page);
                edits
            };
            step(false, tree);
            step(true, tree);
            let edits = step(false, tree);
            assert_eq!(
                g.menu, None,
                "menu_cycle must step directly without opening popup"
            );
            edits
        };

        let first = click(&mut tree);
        assert_eq!(
            first[0].to,
            Set::Value(3.0),
            "skips hidden item 2 -> selects 3"
        );
        let second = click(&mut tree);
        assert_eq!(second[0].to, Set::Value(1.0), "wraps around to item 1");
    }

    #[test]
    fn dnd_taken_accepts_audio_midi_and_preset_files_when_takes_populated() {
        let paths = vec![
            "/lib/kick.flac".to_owned(),
            "/lib/groove.mid".to_owned(),
            "/lib/patch.uvip".to_owned(),
        ];
        assert!(taken(&paths, [0, 0, 0]).is_empty());
        let accepted = taken(&paths, [2, 2, 2]);
        assert_eq!(accepted.len(), 3);
        assert_eq!(accepted[0].0, 0);
        assert_eq!(accepted[1].0, 1);
        assert_eq!(accepted[2].0, 2);
    }

    #[test]
    fn ksp_virtualized_list_wheel_routes_to_adjacent_scrollbar_slider() {
        let mut tree = Interface::default();
        tree.pages.push(model::Page {
            size: model::Size {
                width: 400.0,
                height: 460.0,
            },
            ..Default::default()
        });
        // Analog Strings pattern: 22 uniform-height button rows at x=20..220, y=20..416
        // adjacent horizontally to a tall vertical scrollbar slider at x=228..240, y=20..416.
        for row in 0..22 {
            tree.widgets.push(model::Widget::new(
                format!("$browser__list_item{row}"),
                PageRef(0),
                model::Rect::new(20, 20 + row * 18, 200, 18),
                Kind::Button { momentary: false },
            ));
        }
        let sb_range = model::Range {
            min: 0.0,
            max: 1_000_000.0,
            default: 500_000.0,
            step: Some(1.0),
        };
        let mut sb = model::Widget::new(
            "$browser__scrollbar",
            PageRef(0),
            model::Rect::new(228, 20, 12, 396),
            Kind::Slider {
                range: sb_range,
                orientation: Orientation::Vertical,
            },
        );
        sb.value = Some(model::Value::Real(500_000.0));
        let sb_ref = WidgetRef(tree.widgets.len());
        tree.widgets.push(sb);

        let index = kontra_ui_view::PageIndex::build(0, &tree, PageRef(0));
        assert_eq!(index.virtual_lists.len(), 1);
        assert_eq!(index.virtual_lists[0].scrollbar, sb_ref);
        assert_eq!(index.virtual_lists[0].visible_rows, 22);

        let mut ui = crate::ui();
        let mut pics = crate::Pictures::new(Box::new(|_| None));
        let mut g = Gesture::default();

        // Prime layout rects on frame 1 so `surface_frame` knows scrollbar screen origin.
        ui.begin_frame(Input::default(), Size::new(400.0, 460.0), 1.0 / 60.0);
        let (page, _) = kontra_ui_view::page_as_flashed_exact_indexed(
            &mut ui,
            0,
            &tree,
            &index,
            1,
            &mut pics,
            (1.0, &[]),
            model::Presentation::Original,
            None,
        );
        let _ = ui.end_frame(page);

        // Frame 2: wheel down over row 10 (`x = 120, y = 205`) -> must scroll `$browser__scrollbar`
        // by ~2.5% (`WHEEL_SCROLLBAR_STEP = 0.025` -> 25_000 out of 1_000_000).
        ui.begin_frame(
            Input {
                pointer: PointerInput {
                    pos: Some(Vec2::new(120.0, 205.0)),
                    ..Default::default()
                },
                wheel: Vec2::new(0.0, 40.0),
                ..Default::default()
            },
            Size::new(400.0, 460.0),
            1.0 / 60.0,
        );
        let (edits, _) = read_with_index(
            &mut ui,
            0,
            &tree,
            &index,
            1.0,
            Some(&pics),
            &mut g,
            kontra_ui_view::GeometryMode::Exact,
        );
        let (page, _) = kontra_ui_view::page_as_flashed_exact_indexed(
            &mut ui,
            0,
            &tree,
            &index,
            1,
            &mut pics,
            (1.0, &[]),
            model::Presentation::Original,
            None,
        );
        let _ = ui.end_frame(page);
        assert_eq!(edits.len(), 1, "wheel over list row must scroll scrollbar");
        assert_eq!(edits[0].widget, sb_ref);
        assert_eq!(edits[0].to, Set::Value(475_000.0));

        // Frame 3: Shift + wheel over row 10 -> fine 0.25% (`2_500`).
        ui.begin_frame(
            Input {
                pointer: PointerInput {
                    pos: Some(Vec2::new(120.0, 205.0)),
                    mods: Mods {
                        shift: true,
                        ..Default::default()
                    },
                    ..Default::default()
                },
                wheel: Vec2::new(0.0, 40.0),
                ..Default::default()
            },
            Size::new(400.0, 460.0),
            1.0 / 60.0,
        );
        let (fine_edits, _) = read_with_index(
            &mut ui,
            0,
            &tree,
            &index,
            1.0,
            Some(&pics),
            &mut g,
            kontra_ui_view::GeometryMode::Exact,
        );
        let (page, _) = kontra_ui_view::page_as_flashed_exact_indexed(
            &mut ui,
            0,
            &tree,
            &index,
            1,
            &mut pics,
            (1.0, &[]),
            model::Presentation::Original,
            None,
        );
        let _ = ui.end_frame(page);
        assert_eq!(fine_edits.len(), 1);
        assert_eq!(fine_edits[0].widget, sb_ref);
        assert_eq!(fine_edits[0].to, Set::Value(497_500.0));

        // Frame 4: Direct wheel on the scrollbar itself also uses the responsive 2.5% step.
        ui.begin_frame(
            Input {
                pointer: PointerInput {
                    pos: Some(Vec2::new(234.0, 200.0)),
                    ..Default::default()
                },
                wheel: Vec2::new(0.0, 40.0),
                ..Default::default()
            },
            Size::new(400.0, 460.0),
            1.0 / 60.0,
        );
        let (direct_edits, _) = read_with_index(
            &mut ui,
            0,
            &tree,
            &index,
            1.0,
            Some(&pics),
            &mut g,
            kontra_ui_view::GeometryMode::Exact,
        );
        let (page, _) = kontra_ui_view::page_as_flashed_exact_indexed(
            &mut ui,
            0,
            &tree,
            &index,
            1,
            &mut pics,
            (1.0, &[]),
            model::Presentation::Original,
            None,
        );
        let _ = ui.end_frame(page);
        assert_eq!(direct_edits.len(), 1);
        assert_eq!(direct_edits[0].widget, sb_ref);
        assert_eq!(direct_edits[0].to, Set::Value(475_000.0));
    }

    /// Notes from the page say what changed: one control for a value, every
    /// radio button for a note that lets its neighbours go.
    #[test]
    fn edits_redraw_every_control_they_change_and_no_other() {
        let mut tree = Interface {
            stock_skin: model::StockSkin::Classic,
            ..Default::default()
        };
        tree.pages.push(model::Page {
            size: model::Size {
                width: 300.,
                height: 300.,
            },
            ..Default::default()
        });
        for i in 0..6 {
            let at = model::Rect::new(10, 10 + i * 40, 80, 30);
            let kind = Kind::Button { momentary: false };
            let mut w = model::Widget::new(format!("b{i}"), PageRef(0), at, kind);
            w.text = format!("b{i}");
            w.value = Some(model::Value::Integer(i32::from(i == 0)));
            if i < 3 {
                w.binding = model::Binding::Note {
                    key: 60 + i as u8,
                    velocity: model::VelocityFrom::Center,
                };
            }
            tree.widgets.push(w);
        }
        let (mut ui, mut g) = (crate::ui(), Gesture::default());
        let mut pics = crate::Pictures::new(Box::new(|_| None));
        let mut frame = |tree: &Interface, g: &mut Gesture| {
            let index = g.sync_index(0, tree, PageRef(0));
            ui.begin_frame(Input::default(), Size::new(300., 300.), 1. / 60.);
            let (page, built) = kontra_ui_view::page_as_flashed_exact_indexed(
                &mut ui,
                0,
                tree,
                &index,
                g.content_rev(),
                &mut pics,
                (1., &[]),
                model::Presentation::Original,
                None,
            );
            let _ = ui.end_frame(page);
            built
        };
        assert_eq!(frame(&tree, &mut g), 6);
        let edit = |n, to| Edit {
            widget: WidgetRef(n),
            to,
            keys: Default::default(),
        };
        for (edits, built) in [
            (vec![edit(4, Set::Value(1.))], 1),
            (
                vec![edit(
                    1,
                    Set::Note {
                        key: 61,
                        velocity: 100,
                        on: true,
                    },
                )],
                2,
            ),
        ] {
            apply(&mut tree, &edits);
            g.note_edits(&edits);
            assert_eq!(frame(&tree, &mut g), built, "{edits:?}");
            assert_eq!(frame(&tree, &mut g), 0);
        }
    }
}
