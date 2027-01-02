//! The one flat vocabulary KONTRA's views are written in.
//!
//! Every function takes its [`Tokens`] and none reads the thread's active look. A [`region`] paints
//! one absolute plane, [`across`] and [`down`] put one seam between neighbours, and
//! everything else stands flush on the region it is in. A border marks a selection, the keyboard
//! focus or a menu, never a region.

use morf::prelude::*;
use morf_kit::plane::{Elevation, Surface, apply, ink_on};
use morf_kit::{Face, ModReach, Tokens, Tone, Type, Value, container, label, plate, rim, rule};
use morf_kit_controls::{ControlFace, bar_slider, knob, value};
use morf_kit_entry::EntryOpts;

use crate::controls::{BoolVal, KNOB_STYLE, KnobSize};
use crate::icons::{Icon, glyph_in};
use crate::layout::{Response, activated};
use crate::tokens::{CONTROL, HAIR, MARK, MUTE, SPACE, TEXT, TIGHT, frame, over_stage};

pub use crate::menus::{EffectKind, PickerState, effect_picker};
pub use crate::tokens::bar_fill;

// ---------------------------------------------------------------------------
// Regions
// ---------------------------------------------------------------------------

/// What a surface is for. Each has one colour, set only by its [`Plane::lift`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Plane {
    /// The window ground, the rack surround, the mixer floor: the deepest.
    Stage,
    /// Inside a panel: a curve, a waveform, a map, code, a meter, a parameter, a line of text.
    Well,
    /// The browser, the structure tree, the inspector, the tabs under a part.
    Sidebar,
    /// A part's header, a module, a rail of numbers, every mixer strip.
    Panel,
    /// A dialog's body, under a [`Plane::Shell`] header.
    Modal,
    /// The window's top bar and foot.
    Shell,
    /// Menus, lists that open, tips.
    Popup,
    /// The selected row or tab, an active switch, a main action.
    Control,
}

impl Plane {
    /// Every plane, the deepest first.
    pub const ALL: [Self; 8] = [
        Self::Stage,
        Self::Well,
        Self::Sidebar,
        Self::Panel,
        Self::Modal,
        Self::Shell,
        Self::Popup,
        Self::Control,
    ];

    /// OKLCH lightness over the stage, toward the ink: lighter on a dark ground, darker on a light
    /// one. The order therefore holds on any background the user picks.
    #[must_use]
    pub const fn lift(self) -> f32 {
        match self {
            Self::Stage => 0.0,
            Self::Well => 0.023,
            Self::Sidebar => 0.048,
            Self::Panel | Self::Modal => 0.091,
            Self::Shell => 0.115,
            Self::Popup => 0.127,
            Self::Control => 0.151,
        }
    }

    /// This plane's colour in `t`, wherever it stands.
    #[must_use]
    pub fn color(self, t: &Tokens) -> Color {
        over_stage(t, self.lift())
    }
}

/// `child` on `plane`. The colour is absolute: a region looks the same at any depth. A kit surface
/// inside that steps from its parent starts again from the page, so it cannot drift either.
///
/// The region is as large as its parent makes it (`.grow`, `.w`); `child` keeps its own height. A
/// popup and a modal float: they alone have a frame and a shadow.
#[must_use]
pub fn region(t: &Tokens, plane: Plane, child: El) -> El {
    let face = surface(plane.color(t), [child]);
    if !matches!(plane, Plane::Popup | Plane::Modal) {
        return face;
    }
    let floating = Surface {
        fill: Some(frame(t)),
        ramp: None,
        edge: None,
        lift: Elevation::Floating,
        radius: 0.0,
        ink: t.tone(Tone::Ink),
        muted: t.tone(Tone::Dim),
        ring: None,
    };
    apply(
        col([face.grow(1.0)]).align(Align::Stretch).pad(HAIR),
        &floating,
    )
}

/// `t` for a kit menu or popover, preserving the audited [`Tokens`] elevation hierarchy
/// (`Well < Canvas < Surface < Raised < Overlay`). Frame it with [`framed`].
#[must_use]
pub fn menu(t: &Tokens) -> Tokens {
    t.clone()
}

/// `t` for the shared shell's dialogs, Settings, About and Diagnostics, preserving the
/// audited [`Tokens`] elevation hierarchy (`Well < Canvas < Surface < Raised < Overlay`).
#[must_use]
pub fn dialog(t: &Tokens) -> Tokens {
    t.clone()
}

/// `t` for a parameter bar (`ParamKind::Bar` / `ParamKind::Level`), preserving the audited
/// [`Tokens`] elevation hierarchy (`Well < Canvas < Surface < Raised < Overlay`, every adjacent
/// step `>= morf_kit::MIN_ELEVATION_STEP`).
#[must_use]
pub fn bar_tokens(t: &Tokens) -> Tokens {
    t.clone()
}

/// `el` with its background replaced by `plane`'s colour in `t`.
#[must_use]
pub fn reface(t: &Tokens, plane: Plane, el: El) -> El {
    let flat = Surface {
        fill: Some(plane.color(t)),
        ramp: None,
        edge: None,
        lift: Elevation::Flat,
        radius: 0.0,
        ink: t.tone(Tone::Ink),
        muted: t.tone(Tone::Dim),
        ring: None,
    };
    apply(el, &flat)
}

/// `el` with the 1 px frame of the picked slot, the keyboard focus or an open menu inside its edge.
#[must_use]
pub fn framed(t: &Tokens, el: El) -> El {
    rim(el, HAIR, frame(t))
}

/// `el` with the frame of an open menu on each kit list in it. A kit menu comes inside a scrim as
/// large as the window, so [`framed`] on the whole of it would frame the window.
#[must_use]
pub fn frame_menu(t: &Tokens, mut el: El) -> El {
    fn walk(t: &Tokens, el: &mut El) {
        if el
            .id
            .as_ref()
            .is_some_and(|i| i.as_str().ends_with(":menu"))
        {
            *el = framed(t, std::mem::replace(el, row([])));
        }
        for child in &mut el.children {
            walk(t, child);
        }
    }
    walk(t, &mut el);
    el
}

fn surface(color: Color, children: impl IntoIterator<Item = El>) -> El {
    plate(color, children).plane(PlaneRole::Page)
}

/// One 1 px vertical hairline seam between side-by-side regions or navigator groups.
#[must_use]
pub fn vseam(t: &Tokens) -> El {
    plate(t.tone(Tone::Hairline), []).w(HAIR).shrink(0)
}

/// A channel or modulation colour indicator, the width of a selected row's mark.
#[must_use]
pub fn color_mark(color: Color) -> El {
    plate(color, []).w(MARK).shrink(0)
}

/// A flat square colour swatch with zero corner radius.
#[must_use]
pub fn flat_swatch(color: Color) -> El {
    plate(color, []).radius(0)
}

/// Separate neighboring controls with a single seam.
fn seamed(items: impl IntoIterator<Item = El>, seam: impl Fn() -> El) -> Vec<El> {
    let mut out = Vec::new();
    for item in items {
        if !out.is_empty() {
            out.push(seam());
        }
        out.push(item);
    }
    out
}

/// `items` side by side, flush, one seam between neighbours and none at the ends.
#[must_use]
pub fn across(t: &Tokens, items: impl IntoIterator<Item = El>) -> El {
    row(seamed(items, || vseam(t))).align(Align::Stretch)
}

/// `items` under each other, flush, one seam between neighbours and none at the ends.
#[must_use]
pub fn down(t: &Tokens, items: impl IntoIterator<Item = El>) -> El {
    col(seamed(items, || rule(t).shrink(0))).align(Align::Stretch)
}

/// The header row of a region on `plane`: `start` at the left, `end` at the right, always one
/// control high.
#[must_use]
pub fn head(t: &Tokens, plane: Plane, start: El, end: El) -> El {
    region(t, plane, line(t, start, end)).h(CONTROL).shrink(0)
}

/// A titled block, the one way to build a module: `title` and `end` in a [`head`], a seam, and `body`
/// on the same [`Plane::Panel`]. `body` is usually [`fields`], a [`rail`] or a list.
#[must_use]
pub fn section(t: &Tokens, title: &str, end: El, body: El) -> El {
    let title = text(t, title, TextSize::Body, TextTone::Primary);
    region(
        t,
        Plane::Panel,
        down(t, [head(t, Plane::Panel, title, end), body]),
    )
}

/// Parameter cells on [`Plane::Panel`], with [`TIGHT`] between them and [`SPACE`] around them, so that
/// the panel shows between the wells.
///
/// Each cell is at least `min_col` wide, less only where the whole block is narrower. The cells of a
/// line share its width equally; what does not fit starts the next line.
#[must_use]
pub fn fields(t: &Tokens, min_col: f32, cells: Vec<El>) -> El {
    let cells = cells
        .into_iter()
        .map(|cell| cell.grow(1.0).shrink(1.0).basis(min_col).min_w(0));
    // The kit's `cells` owns the gutter: its `pair` rhythm is TIGHT in KONTRA's tokens.
    region(
        t,
        Plane::Panel,
        container::cells(t, cells).wrap().pad(SPACE),
    )
}

fn line(t: &Tokens, start: El, end: El) -> El {
    // The start has all the room the end leaves; a spacer beside it would take half of that.
    let start = row([start.min_w(0)])
        .align(Align::Center)
        .flex(1.0)
        .min_w(0);
    container::strip_nowrap(t, [start, end.shrink(0)])
        .pad((SPACE, 0.0))
        .h(CONTROL)
}

/// The title of a list that folds, for the start of a [`head`]: an arrow, then `title`. `changed` is a
/// press; the caller keeps whether it is `open`. What else the head holds stands beside it, so
/// pressing that never folds the list.
pub fn fold(
    ui: &mut Ui,
    t: &Tokens,
    id: impl Into<Id>,
    name: &str,
    open: bool,
    title: El,
) -> Response<bool> {
    let id = id.into();
    let changed = activated(ui, id);
    let icon = if open { Icon::Down } else { Icon::Right };
    let arrow = glyph_in(t, icon, TEXT, t.tone(Tone::Dim), false);
    let said = A11y::new(name, "button").value(if open { "open" } else { "folded" });
    let el = container::strip_nowrap(t, [arrow, title])
        .h(CONTROL)
        .flex(1.0)
        .min_w(0)
        .cursor(Cursor::Pointer)
        .control(said)
        .id(id);
    let el = if ui.focus_visible(id) {
        framed(t, el)
    } else {
        el
    };
    Response { changed, el }
}

/// A flush row of a list or tree. `mark` is the 3 px identity colour at its left edge, whose room is
/// kept when there is none.
///
/// The caller reads the press with [`activated`] and names the row with `.control(A11y::new(..))`.
#[must_use]
pub fn item(t: &Tokens, id: &str, selected: bool, mark: Option<Color>, lead: El, end: El) -> El {
    let mark = match mark {
        Some(color) => color_mark(color),
        None => row([]),
    }
    .w(MARK)
    .shrink(0);
    let body = row([mark, line(t, lead, end).flex(1.0).min_w(0)]).align(Align::Stretch);
    let el = if selected {
        region(t, Plane::Control, body)
    } else {
        body
    };
    el.h(CONTROL).shrink(0).cursor(Cursor::Pointer).id(id)
}

/// A flush list or tree row like [`item`], adding a crisp focus frame distinct from hover when
/// keyboard focus lands on `id`.
#[must_use]
pub fn item_focused(
    ui: &Ui,
    t: &Tokens,
    id: &str,
    selected: bool,
    mark: Option<Color>,
    lead: El,
    end: El,
) -> El {
    let el = item(t, id, selected, mark, lead, end);
    if ui.focus_visible(id) {
        framed(t, el)
    } else {
        el
    }
}

/// Quiet empty-slot insertion target (used for empty FX slots and quick-add rows): a faint `+`
/// affordance with subtle hover wash and distinct keyboard focus frame, avoiding heavy blank boxes.
pub fn empty_slot(
    ui: &mut Ui,
    t: &Tokens,
    id: impl Into<Id>,
    name: &str,
    enabled: bool,
) -> Response<bool> {
    let id = id.into();
    let changed = enabled && activated(ui, id);
    let hover = if enabled {
        morf_kit::hover(ui, t, id)
    } else {
        0.0
    };
    let press_w = if enabled {
        morf_kit::press(ui, t, id)
    } else {
        0.0
    };
    let ink = if enabled && hover > 0.01 {
        t.tone(Tone::Ink)
    } else {
        t.tone(Tone::Dim)
    };
    let plus = glyph_in(t, Icon::Plus, TEXT, ink, false);
    let face = if name.is_empty() {
        row([plus]).center()
    } else {
        container::strip_nowrap(t, [plus, word(t, name, ink)]).pad((SPACE, 0.0))
    };
    let wash = morf::theme::wash(hover, press_w);
    let fill = if enabled {
        ink.with_alpha(wash)
    } else {
        Color::TRANSPARENT
    };
    let said = A11y::new(if name.is_empty() { "Add" } else { name }, "button");
    let mut el = plate(fill, [face.grow(1.0)])
        .h(CONTROL)
        .min_w(CONTROL)
        .id(id);
    if enabled {
        el = el.cursor(Cursor::Pointer).control(said);
        if ui.focus_visible(id) {
            el = framed(t, el);
        }
    } else {
        el = el.opacity(DISABLED).a11y(said);
    }
    Response { changed, el }
}

// ---------------------------------------------------------------------------
// Type
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TextSize {
    Caption,
    Body,
    Title,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TextTone {
    Primary,
    Secondary,
    Warning,
    Danger,
}

/// One line of words.
#[must_use]
pub fn text(t: &Tokens, s: impl Into<String>, size: TextSize, tone: TextTone) -> El {
    label(t, s)
        .ty(match size {
            TextSize::Caption => Type::Caption,
            TextSize::Body => Type::Label,
            TextSize::Title => Type::Title,
        })
        .tone(match tone {
            TextTone::Primary => Tone::Ink,
            TextTone::Secondary => Tone::Dim,
            TextTone::Warning => Tone::Warning,
            TextTone::Danger => Tone::Danger,
        })
        .el()
        .lines(1)
        .min_w(0)
}

/// A number, right-aligned in the room `widest` takes, so a change moves nothing.
#[must_use]
pub fn num(t: &Tokens, s: impl Into<String>, widest: &str) -> El {
    label(t, s)
        .ty(Type::Caption)
        .face(Face::Mono)
        .tone(Tone::Ink)
        .el()
        .lines(1)
        .reserve(widest)
        .text_align(TextAlign::End)
        .shrink(0)
}

// ---------------------------------------------------------------------------
// Values
// ---------------------------------------------------------------------------

/// How a [`param`] shows its value, in a well either way.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ParamKind {
    /// A value one would say: a time, a frequency, a pitch, a key. It has no fill.
    Box,
    /// A share of a whole: pan, mix, depth. The fill is the share, from the centre where the range
    /// has two signs.
    Bar,
    /// A level in decibels. It fills from the left edge although its range runs from below zero to
    /// above it: 0 dB is no centre.
    Level,
}

/// The value's full name, where its label is only a letter.
fn full_name(v: &impl Value) -> String {
    let full = v.description();
    if full.is_empty() {
        v.label().into_owned()
    } else {
        full.into_owned()
    }
}

/// Pan is displayed and entered in percent. The engine uses -1 to 1.
fn parse_pan(text: &str) -> Option<f64> {
    let s = text.trim();
    if s.eq_ignore_ascii_case("C") {
        return Some(0.0);
    }
    let (sign, amount) = match s.as_bytes().first()? {
        b'L' | b'l' => (-1.0, s.get(1..)?),
        b'R' | b'r' => (1.0, s.get(1..)?),
        _ => (1.0, s),
    };
    let pct = amount
        .trim()
        .trim_end_matches('%')
        .trim()
        .parse::<f64>()
        .ok()?;
    (pct.is_finite() && (amount == s || pct >= 0.0)).then_some(sign * pct / 100.0)
}

pub fn pan_value(id: impl Into<Id>, pan: &mut f64) -> morf_kit::ScalarValue<'_> {
    morf_kit::ScalarValue::new(id, pan, -1.0..=1.0)
        .label("Pan")
        .default(0.0)
        .bipolar(true)
        .format(crate::pan_text)
        .parse(parse_pan)
        .widest_text("L100")
}

pub fn tune_value(id: impl Into<Id>, tune: &mut f64) -> morf_kit::ScalarValue<'_> {
    morf_kit::ScalarValue::new(id, tune, -24.0..=24.0)
        .label("Tune")
        .default(0.0)
        .bipolar(true)
        .unit(" st")
        .format(|v| format!("{v:+.1} st"))
        .widest_text("-24.0 st")
}

#[test]
fn pan_entry_matches_display_and_signed_percentages() {
    for n in -100..=100 {
        let v = f64::from(n) / 100.;
        assert_eq!(parse_pan(&crate::pan_text(v)), Some(v));
    }
    assert_eq!(parse_pan("-25%"), Some(-0.25));
    assert_eq!(parse_pan("r 12.5"), Some(0.125));
    assert_eq!(parse_pan("L-50"), None);
    assert_eq!(parse_pan("NaN"), None);
}

/// The one parameter control: name left, value right, recessed in the panel. It drags, takes Shift for
/// fine, resets on Alt-click and types on a double click.
///
/// Range, taper, unit, parsing and [`Value::widest_text`] belong to `v`, usually a
/// [`morf_kit::ScalarValue`]. A rail labels it `A` and describes it as `Attack`: the description is
/// then its tip and its spoken name. The name is always secondary and the value primary.
///
/// `_reach` paints nothing: a modulated parameter has a depth badge at its right, which the editor's
/// `mod_link::target` adds. The argument stays until every caller has moved there.
pub fn param<V: Value>(
    ui: &mut Ui,
    t: &Tokens,
    kind: ParamKind,
    v: &mut V,
    _reach: Option<ModReach>,
) -> Response<bool> {
    let name = full_name(v);
    let short = v.label() != name;
    let said = A11y::new(name.as_str(), "slider");
    let (changed, el) = match kind {
        ParamKind::Bar | ParamKind::Level => {
            // Preserve the complete audited tonal elevation ladder (`Well < Canvas < Surface < Raised < Overlay`)
            // so `bar_slider` fills cleanly from `Tone::Overlay` without mutating post-audit palette rungs.
            // The kit writes a bar's name in the ink of its value, so the name is written here.
            let label = v.label().into_owned();
            let widest = v.widest_text().map(std::borrow::Cow::into_owned);
            let mut bar = bar_slider(&mut *v)
                .spread()
                .label("")
                .accent(Tone::Dim)
                .auto_reserve();
            if kind == ParamKind::Level {
                bar = bar.bipolar(false);
            }
            let r = bar.show(ui, t);
            let written = bar_name(t, &label, &widest.unwrap_or_else(|| v.text()));
            let bar = r.el.radius(0).control(said.value(v.text()));
            let bar = bar.when(short, |e| e.tip(name.as_str()));
            (r.changed, stack([bar.w(Len::Fill), written]))
        }
        ParamKind::Box => {
            // The kit marks the level with a line this wide, and its caret too: keep only the caret.
            let is_focused = ui.focused(v.hit_id().join("value"));
            let mut build = |box_t: &Tokens| {
                value(&mut *v)
                    .face(ControlFace::Pill)
                    .accent(Tone::Surface)
                    .inline_edit()
                    .auto_reserve()
                    .show(ui, box_t)
            };
            let r = if is_focused {
                build(t)
            } else {
                crate::tokens::with_box_unfocused(t, build)
            };
            let el = r.el.radius(0).control(said.value(v.text()));
            (r.changed, el.when(short, |e| e.tip(name.as_str())))
        }
    };
    let focus_id = match kind {
        ParamKind::Box => v.hit_id().join("value"),
        ParamKind::Bar | ParamKind::Level => v.hit_id(),
    };
    let focused = ui.focus_visible(v.hit_id()) || ui.focus_visible(focus_id);
    let el = if focused { framed(t, el) } else { el };
    Response {
        changed,
        el: el.min_w(0),
    }
}

/// The name of a bar, over it and clear of the room its value keeps.
fn bar_name(t: &Tokens, name: &str, widest: &str) -> El {
    // As large as the kit writes the name of a box.
    let name = morf_kit::ink_text(t, name, Type::Caption, Face::Body, t.tone(Tone::Dim))
        .lines(1)
        .min_w(0);
    let value = morf_kit::ink_text(t, "", Type::Label, Face::Mono, t.tone(Tone::Ink))
        .lines(1)
        .reserve(widest)
        .shrink(0);
    container::cells(
        t,
        [
            row([name]).align(Align::Center).flex(1.0).min_w(0),
            row([value]).align(Align::Center).shrink(0),
        ],
    )
    .align(Align::Center)
    .pad((t.space.s, 0.0))
    .full()
    .pass_through()
}

/// The machined knob, for the few values a view is about. The readout stands above, the name below.
pub fn dial<V: Value>(
    ui: &mut Ui,
    t: &Tokens,
    size: KnobSize,
    v: &mut V,
    reach: Option<ModReach>,
) -> Response<bool> {
    let before = v.norm();
    let widest = v.widest_text();
    let el = {
        let mut knob = knob(ui, t, &mut *v).style(KNOB_STYLE).size(size.px());
        if let Some(widest) = widest {
            knob = knob.reserve_readout(widest);
        }
        if let Some(reach) = reach {
            knob = knob.mod_reach(reach);
        }
        knob.el()
    };
    let tip = format!("{}: {}", full_name(v), v.text());
    Response {
        changed: v.norm() != before,
        el: el.cursor(Cursor::NsResize).tip(tip).shrink(0),
    }
}

/// A canvas with its numbers: `params` in a panel rail of `width` at the left, `canvas` in the well
/// that takes the rest. In a space too narrow for both the rail gives way, so the canvas is always
/// the wider one.
#[must_use]
pub fn rail(t: &Tokens, width: f32, params: El, canvas: El) -> El {
    across(
        t,
        [
            region(t, Plane::Panel, params)
                .w(clamp_len(0.0, 45.0, width))
                .shrink(0),
            region(t, Plane::Well, canvas.grow(1.0).min_h(0))
                .flex(1.0)
                .min_w(0),
        ],
    )
}

// ---------------------------------------------------------------------------
// Presses, switches, lists and text
// ---------------------------------------------------------------------------

/// A flush square cell that is pressed. Without a `fill` the region shows through, whatever plane it
/// has; the pointer washes either toward `ink`.
fn cell(
    ui: &mut Ui,
    t: &Tokens,
    id: Id,
    (fill, ink): (Option<Color>, Color),
    face: El,
    said: A11y,
) -> El {
    let wash = morf::theme::wash(morf_kit::hover(ui, t, id), morf_kit::press(ui, t, id));
    let fill = fill.map_or_else(|| ink.with_alpha(wash), |c| c.mix(ink, wash));
    let el = square(fill, face).control(said).id(id);
    if ui.focus_visible(id) {
        framed(t, el)
    } else {
        el
    }
}

/// `face` centred on a square one control high, wider when it needs to be.
fn square(fill: Color, face: El) -> El {
    plate(fill, [row([face]).center().grow(1.0)])
        .h(CONTROL)
        .min_w(CONTROL)
        .shrink(0)
}

/// The width of a cell in [`tight`]: a letter or an icon, and no more.
const SLIM: f32 = TEXT * 1.5;

/// One-letter and icon cells at the end of a row, side by side without seams and narrower than high,
/// so the row's name keeps the room.
#[must_use]
pub fn tight(cells: impl IntoIterator<Item = El>) -> El {
    row(cells.into_iter().map(|el| el.min_w(0).w(SLIM)))
        .align(Align::Center)
        .shrink(0)
}

/// What a [`press`] is for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PressTone {
    /// Any action: no fill until the pointer is on it.
    Quiet,
    /// The one main action of a region: raised.
    Primary,
    /// It destroys something. A word is red at rest; an icon, which stands in every row of a list,
    /// is dim until the pointer is on it.
    Danger,
}

/// A flush square button; `changed` is a press. With an `icon` it shows only that, and `name` is its
/// tip and spoken name.
pub fn press(
    ui: &mut Ui,
    t: &Tokens,
    id: impl Into<Id>,
    icon: Option<Icon>,
    name: &str,
    tone: PressTone,
) -> Response<bool> {
    let id = id.into();
    let changed = activated(ui, id);
    let (fill, ink) = match tone {
        PressTone::Quiet => (None, Tone::Ink),
        PressTone::Primary => (Some(Plane::Control), Tone::Ink),
        PressTone::Danger => (None, Tone::Danger),
    };
    let mut ink = t.tone(ink);
    let face = match icon {
        Some(icon) => {
            if tone == PressTone::Danger {
                ink = t.tone(Tone::Dim).mix(ink, morf_kit::hover(ui, t, id));
            }
            glyph_in(t, icon, TEXT + TIGHT, ink, false)
        }
        None => word(t, name, ink),
    };
    let said = A11y::new(name, "button");
    let el = cell(ui, t, id, (fill.map(|p| p.color(t)), ink), face, said);
    Response {
        changed,
        el: el.when(icon.is_some(), |e| e.tip(name)),
    }
}

/// A flush square menu trigger with text and a crisp chevron icon (`Icon::Down` / `Icon::Up`).
pub fn menu_button(
    ui: &mut Ui,
    t: &Tokens,
    id: impl Into<Id>,
    name: &str,
    open: bool,
) -> Response<bool> {
    let id = id.into();
    let changed = activated(ui, id);
    let ink = t.tone(Tone::Ink);
    let chev = glyph_in(
        t,
        if open { Icon::Up } else { Icon::Down },
        TEXT,
        t.tone(Tone::Dim),
        false,
    );
    let face = container::cells(t, [word(t, name, ink), chev])
        .align(Align::Center)
        .pad((TIGHT, 0.0));
    let fill = open.then(|| Plane::Control.color(t));
    let said = A11y::new(name, "button").value(if open { "open" } else { "closed" });
    let el = cell(ui, t, id, (fill, ink), face, said);
    Response { changed, el }
}

fn word(t: &Tokens, s: &str, ink: Color) -> El {
    let word = morf_kit::ink_text(t, s, Type::Label, Face::Body, ink)
        .lines(1)
        .min_w(0);
    if s.chars().nth(1).is_none() {
        return word;
    }
    row([word]).pad((TIGHT, 0.0)).min_w(0)
}

/// What a [`switch`] switches, which fixes its letter and its colour.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SwitchKind {
    /// `S`, amber when on: everything else is silent.
    Solo,
    /// `M`, red when on: this is silent.
    Mute,
    /// Its own name, raised when on.
    Plain,
}

/// A flush square switch; `on` flips on a press. Solo stands left of mute, always. One that cannot be
/// used is drawn dim with `enabled: false`, never left out, so its neighbours stay where they are.
pub fn switch(
    ui: &mut Ui,
    t: &Tokens,
    id: impl Into<Id>,
    kind: SwitchKind,
    name: &str,
    on: &mut bool,
    enabled: bool,
) -> Response<bool> {
    let id = id.into();
    let mut v = BoolVal::new(id, name, *on);
    if enabled {
        morf_kit::flip(ui, &mut v);
        *on = v.value;
    }
    let (letter, lit) = match kind {
        SwitchKind::Solo => ("S", t.tone(Tone::Warning)),
        SwitchKind::Mute => ("M", MUTE),
        SwitchKind::Plain => (name, Plane::Control.color(t)),
    };
    let fill = (*on).then_some(lit);
    let ink = match (*on, kind) {
        (false, _) => t.tone(Tone::Dim),
        (true, SwitchKind::Plain) => t.tone(Tone::Ink),
        (true, _) => ink_on(lit),
    };
    let said = A11y::new(name, "switch").value(if *on { "on" } else { "off" });
    let face = word(t, letter, ink);
    let el = if enabled {
        cell(ui, t, id, (fill, ink), face, said)
    } else {
        square(fill.unwrap_or(Color::TRANSPARENT), face)
            .opacity(DISABLED)
            .a11y(said)
            .id(id)
    };
    Response {
        changed: v.changed,
        el: el.when(kind != SwitchKind::Plain, |e| e.tip(name)),
    }
}

/// How much of a control that cannot be used is left.
const DISABLED: f32 = 0.42;

/// One of a list, in a well; the list opens in a menu.
pub fn pick(
    ui: &mut Ui,
    t: &Tokens,
    id: &str,
    name: &str,
    selected: &mut usize,
    options: &[&str],
) -> Response<bool> {
    let r = morf_kit_overlay::select(ui, t, id, selected, options);
    let shown = options.get(*selected).copied().unwrap_or_default();
    let el = frame_menu(t, r.el)
        .radius(0)
        .control(A11y::new(name, "combobox").value(shown));
    let el = if ui.focus_visible(id) {
        framed(t, el)
    } else {
        el
    };
    Response {
        changed: r.changed,
        el,
    }
}

/// One line of text to type, in a well. `submitted` is Enter.
pub fn entry(
    ui: &mut Ui,
    t: &Tokens,
    id: &str,
    hint: &str,
    value: &mut String,
) -> morf_kit::Response {
    let opts = EntryOpts {
        placeholder: hint.to_owned(),
        bare: true,
        ..EntryOpts::default()
    };
    let mut r = morf_kit_entry::entry(ui, t, id, value, &opts);
    r.el = region(t, Plane::Well, r.el).h(CONTROL);
    if ui.focused(id) {
        r.el = framed(t, r.el);
    }
    r
}

// ---------------------------------------------------------------------------
// The channel strip
// ---------------------------------------------------------------------------

/// A strip's header: its name over what it is.
const STRIP_HEAD: f32 = CONTROL + SPACE;
/// The pan row.
const STRIP_PAN: f32 = TEXT + TIGHT;
/// The `S M` row and the route footer.
const STRIP_ROW: f32 = CONTROL - TIGHT;
/// The least a fader keeps.
const STRIP_FADER_MIN: f32 = CONTROL * 3.0;

/// What a [`strip`] takes besides its effects and its fader: a mixer adds those two for its height.
pub const STRIP_CHROME: f32 = MARK + STRIP_HEAD + STRIP_PAN + STRIP_ROW * 2.0 + HAIR * 5.0;

/// One channel, whatever it is: an instrument, its main, bus, aux and rack outputs, the master, and
/// the channels of the effects page. The caller builds the slots, with its own ids.
#[derive(Debug)]
pub struct StripView<'a> {
    pub id: &'a str,
    /// The header's id, for its press and its menu.
    pub head_id: &'a str,
    pub name: &'a str,
    /// What the channel is, dim under its name: `Bus`, `Aux`, `Rack`.
    pub kind: &'a str,
    /// At the right of the header: the expand arrow, the mono switch.
    pub badge: Option<El>,
    /// The part's colour, the same on an instrument and its children; `None` for master and console.
    pub color: Option<Color>,
    /// `None` where a strip cannot be selected.
    pub selected: Option<bool>,
    /// The effects bay and its height, one for the whole mixer.
    pub effects: (El, f32),
    pub pan: El,
    /// A borderless `fader_meter`, as high as it is let (`.h(Len::Fill)`), with a scale beside it on
    /// the master.
    pub fader: El,
    /// A [`switch`] each, not `enabled` where the channel has none.
    pub solo: El,
    pub mute: El,
    pub route: El,
    /// Whether the strip draws its own right hairline seam. Set `false` on the last strip before an
    /// explicit `across` divider (e.g. beside Master) and on Master itself to prevent doubled seams.
    pub trailing_seam: bool,
}

/// The one channel strip. Every kind has the same panel face and the same rows at the same heights;
/// only the fader takes what is left.
///
/// Lay strips in a plain `row`, not in [`across`]: a strip draws the seam at its right itself, under
/// the colour bar, so the bar runs unbroken over an instrument and its children.
#[must_use]
pub fn strip(t: &Tokens, view: StripView<'_>) -> El {
    let slot = |el: El, h: f32| {
        col([el])
            .align(Align::Stretch)
            .justify(Justify::Center)
            .h(h)
            .shrink(0)
            .clip()
    };
    let title = col([
        text(t, view.name, TextSize::Body, TextTone::Primary),
        text(t, view.kind, TextSize::Caption, TextTone::Secondary),
    ])
    .align(Align::Stretch)
    .flex(1.0)
    .min_w(0);
    let head = row([title])
        .align(Align::Center)
        .pad((TIGHT, 0.0))
        .h(STRIP_HEAD)
        .flex(1.0)
        .min_w(0)
        .tip(view.name)
        .when(view.selected.is_some(), |e| {
            e.control(A11y::new(format!("Select {}", view.name), "button"))
                .cursor(Cursor::Pointer)
        })
        .id(view.head_id);
    let head = row([head].into_iter().chain(view.badge.map(|b| b.shrink(0))))
        .align(Align::Center)
        .h(STRIP_HEAD)
        .shrink(0);
    let (effects, effects_h) = view.effects;
    let fader = row([view.fader])
        .align(Align::Stretch)
        .justify(Justify::Center)
        .flex(1.0)
        .min_h(STRIP_FADER_MIN);
    let half = |el: El| el.h(STRIP_ROW).flex(1.0).min_w(0);
    let rows = down(
        t,
        [
            head,
            slot(effects, effects_h).justify(Justify::Start),
            slot(view.pan, STRIP_PAN),
            fader,
            across(t, [half(view.solo), half(view.mute)]).shrink(0),
            slot(view.route, STRIP_ROW),
        ],
    );
    let bar = plate(view.color.unwrap_or_else(|| t.tone(Tone::Hairline)), [])
        .h(MARK)
        .shrink(0);
    let body = if view.trailing_seam {
        row([rows.flex(1.0).min_w(0), vseam(t)])
    } else {
        row([rows.flex(1.0).min_w(0)])
    }
    .align(Align::Stretch)
    .grow(1.0);
    let face = surface(Plane::Panel.color(t), [bar, body]).full();
    // Over the rows, or a slot's own surface would cover the frame.
    let frame = (view.selected == Some(true)).then(|| framed(t, row([]).full().pass_through()));
    stack([face].into_iter().chain(frame)).shrink(0).id(view.id)
}

#[cfg(test)]
mod tests {
    use morf_kit::testing::{Bench, centre, pixel};
    use morf_kit::{ScalarValue, Taper};
    use morf_kit_controls::fader_meter;

    use super::*;
    use crate::tokens::{Look, part_color};

    fn bench(size: (f32, f32), look: Look) -> Bench {
        let mut bench = Bench::new(size);
        look.sync(&mut bench.ui);
        bench
    }

    fn show(bench: &mut Bench, build: &mut dyn FnMut(&mut Ui) -> El) {
        bench.frame(Input::default(), build);
        bench.frame(Input::default(), build);
    }

    /// The renderer and `Color` both round to 8 bits, so they may differ by one level.
    fn close(a: [u8; 4], b: [u8; 4]) -> bool {
        a.iter().zip(b).all(|(a, b)| a.abs_diff(b) <= 1)
    }

    fn channel(ui: &mut Ui, t: &Tokens, n: usize, kind: &str, fixed: bool, picked: bool) -> El {
        let id = |part: &str| format!("ch-{n}-{part}");
        let mut level = 0.5;
        let mut v = ScalarValue::new(id("fader"), &mut level, 0.0..=1.0);
        let fader = fader_meter(ui, t, &mut v, [0.0, 0.0]).border(false).el();
        let (mut solo, mut mute) = (false, false);
        let strip = strip(
            t,
            StripView {
                id: &id("strip"),
                head_id: &id("head"),
                name: if fixed {
                    "A very long channel name"
                } else {
                    "Kick"
                },
                kind,
                badge: None,
                color: (n < 3).then(|| part_color(0)),
                selected: Some(picked),
                effects: (row([]).id(id("fx")), CONTROL),
                pan: row([]).h(TIGHT).id(id("pan")),
                fader,
                solo: switch(ui, t, id("s"), SwitchKind::Solo, "Solo", &mut solo, !fixed).el,
                mute: switch(ui, t, id("m"), SwitchKind::Mute, "Mute", &mut mute, !fixed).el,
                route: text(t, kind, TextSize::Caption, TextTone::Secondary).id(id("route")),
                trailing_seam: true,
            },
        );
        strip.w(CONTROL * 3.0)
    }

    #[test]
    fn every_strip_kind_shares_one_face_and_one_set_of_rows() {
        let t = Look::GRAPHITE.kit();
        let mut bench = bench((600.0, 320.0), Look::GRAPHITE);
        let kinds = ["Instrument", "Main", "Bus", "Aux", "Rack", "Master"];
        let picked = 2;
        show(&mut bench, &mut |ui| {
            let strips = kinds
                .iter()
                .enumerate()
                .map(|(n, kind)| channel(ui, &t, n, kind, *kind == "Rack", n == picked))
                .collect::<Vec<_>>();
            region(
                &t,
                Plane::Stage,
                row(strips).align(Align::Stretch).grow(1.0),
            )
            .w(600.0)
            .h(320.0)
        });
        let rows = ["strip", "head", "fx", "pan", "fader", "s", "m", "route"];
        for part in rows {
            let first = bench.rect(&format!("ch-0-{part}"));
            for (n, kind) in kinds.iter().enumerate().skip(1) {
                let r = bench.rect(&format!("ch-{n}-{part}"));
                assert_eq!((r.y, r.h), (first.y, first.h), "{part} of {kind}");
            }
        }
        let px = bench.render(1.0);
        let panel = Plane::Panel.color(&t).to_srgb_rgba8();
        let bar = part_color(0).to_srgb_rgba8();
        for (n, kind) in kinds.iter().enumerate() {
            let (strip, s, m) = (
                bench.rect(&format!("ch-{n}-strip")),
                bench.rect(&format!("ch-{n}-s")),
                bench.rect(&format!("ch-{n}-m")),
            );
            assert!(s.x < m.x, "solo stands left of mute");
            // The face beside the pan slot, clear of text and seams.
            let pan = bench.rect(&format!("ch-{n}-pan"));
            let face = pixel(&px, strip.x + TIGHT, pan.y + pan.h + 2.0);
            assert!(close(face, panel), "{kind} face");
            let last = pixel(&px, strip.x + strip.w - 0.5, strip.y + 1.5);
            if n < 2 {
                assert!(close(last, bar), "the colour bar runs on over the seam");
            }
            let edge = pixel(&px, strip.x + 0.5, pan.y + pan.h + 2.0);
            assert_eq!(
                !close(edge, panel),
                n == picked,
                "only the picked strip has a frame"
            );
        }
    }

    #[test]
    fn a_fixed_switch_takes_no_press_and_keeps_its_place() {
        let t = Look::GRAPHITE.kit();
        for enabled in [true, false] {
            let mut bench = bench((100.0, 40.0), Look::GRAPHITE);
            let mut on = false;
            let mut build = |ui: &mut Ui| {
                row([switch(ui, &t, "s", SwitchKind::Solo, "Solo", &mut on, enabled).el])
            };
            show(&mut bench, &mut build);
            let r = bench.rect("s");
            assert_eq!((r.w, r.h), (CONTROL, CONTROL));
            bench.click(centre(r), &mut build);
            assert_eq!(on, enabled);
        }
    }

    #[test]
    fn a_remove_icon_is_dim_until_the_pointer_is_on_it_and_a_word_is_not() {
        let t = Look::GRAPHITE.kit();
        let mut bench = bench((120.0, 40.0), Look::GRAPHITE);
        let mut build = |ui: &mut Ui| {
            let icon = press(ui, &t, "x", Some(Icon::Close), "Remove", PressTone::Danger).el;
            let word = press(ui, &t, "word", None, "Remove", PressTone::Danger).el;
            region(&t, Plane::Sidebar, row([icon, word]))
        };
        show(&mut bench, &mut build);
        let (icon, word) = (bench.rect("x"), bench.rect("word"));
        // How much more red than green there is anywhere in `r`.
        let red = |bench: &mut Bench, r: Rect| {
            let px = bench.render(2.0);
            let steps = |len: f32| (0..(len * 2.0) as usize).map(|i| i as f32 + 0.5);
            steps(r.h)
                .flat_map(|y| steps(r.w).map(move |x| (r.x * 2.0 + x, r.y * 2.0 + y)))
                .map(|(x, y)| pixel(&px, x, y))
                .map(|[r, g, ..]| r.saturating_sub(g))
                .max()
        };
        assert!(red(&mut bench, icon) <= Some(1), "an icon at rest is grey");
        assert!(red(&mut bench, word) > Some(60), "a word is red at rest");
        for _ in 0..30 {
            bench.hover(centre(icon), &mut build);
        }
        assert!(
            red(&mut bench, icon) > Some(60),
            "and red under the pointer"
        );
    }

    #[test]
    fn the_frame_stands_out_from_every_region_it_can_lie_on() {
        let t = Look::GRAPHITE.kit();
        let ink = frame(&t);
        assert!(ink.0.c < 0.01, "a neutral grey");
        for plane in [Plane::Stage, Plane::Well, Plane::Sidebar, Plane::Panel] {
            let ratio = morf_kit::contrast_ratio(ink, plane.color(&t));
            assert!(ratio >= 3.0, "{plane:?}: {ratio}");
        }
    }

    #[test]
    fn a_menu_is_framed_and_the_window_under_its_scrim_is_not() {
        use morf_kit_overlay::{MenuPlace, action_menu_at, item};
        let t = Look::GRAPHITE.kit();
        let mut bench = bench((160.0, 200.0), Look::GRAPHITE);
        let mut build = |ui: &mut Ui| {
            let mut open = true;
            let rows = ["One", "Two"].map(|name| item(name, ()));
            let (el, _) = action_menu_at(ui, &menu(&t), "m", MenuPlace::default(), &mut open, rows);
            let anchor = row([]).w(CONTROL).h(CONTROL).id("m");
            let page = region(&t, Plane::Stage, anchor).full();
            stack([page, frame_menu(&t, el)]).w(160.0).h(200.0)
        };
        show(&mut bench, &mut build);
        let list = bench.rect("m:menu");
        let px = bench.render(1.0);
        // The list may start between two pixels, which softens its frame a little.
        let edge = pixel(&px, list.x + list.w - 0.5, list.y + list.h * 0.5);
        let popup = Plane::Popup.color(&t).to_srgb_rgba8();
        let halfway = frame(&t).to_srgb_rgba8()[0].midpoint(popup[0]);
        assert!(edge[0] > halfway, "{edge:?} in {list:?}");
        let corner = pixel(&px, 159.5, 199.5);
        assert!(close(corner, Plane::Stage.color(&t).to_srgb_rgba8()));
    }

    #[test]
    fn neighbours_share_exactly_one_seam() {
        let t = Look::GRAPHITE.kit();
        let mut bench = bench((201.0, 101.0), Look::GRAPHITE);
        show(&mut bench, &mut |_| {
            let half = |id: &str| row([]).flex(1.0).id(id);
            let lower = across(&t, [half("a"), half("b")]).flex(1.0);
            down(&t, [half("top"), lower]).w(201.0).h(101.0)
        });
        let [top, a, b] = ["top", "a", "b"].map(|id| bench.rect(id));
        assert!((a.y - (top.y + top.h) - HAIR).abs() < 1e-3);
        assert!((b.x - (a.x + a.w) - HAIR).abs() < 1e-3);
        assert_eq!((top.x, top.y, a.x), (0.0, 0.0, 0.0), "none at the ends");
        assert!((b.x + b.w - 201.0).abs() < 1e-3);
        let px = bench.render(1.0);
        let bg = pixel(&px, 10.0, 10.0);
        let seam_v = pixel(&px, a.x + a.w + 0.5, 75.0);
        let seam_h = pixel(&px, 50.0, top.y + top.h + 0.5);
        assert_ne!(seam_v, bg, "vertical hairline seam must be visible");
        assert_ne!(seam_h, bg, "horizontal hairline seam must be visible");
        assert!(
            close(seam_v, seam_h),
            "vertical and horizontal seams must match"
        );
    }

    #[test]
    fn a_canvas_is_wider_than_its_rail_in_any_space() {
        let t = Look::GRAPHITE.kit();
        let wanted = CONTROL * 5.0;
        for space in [160.0, 220.0, 400.0, 1200.0] {
            let mut bench = bench((space, 100.0), Look::GRAPHITE);
            show(&mut bench, &mut |_| {
                let params = row([]).h(CONTROL).id("params");
                rail(&t, wanted, params, row([]).id("canvas"))
                    .w(space)
                    .h(100.0)
            });
            let (params, canvas) = (bench.rect("params"), bench.rect("canvas"));
            assert!(canvas.w > params.w, "{space}: {canvas:?} {params:?}");
            assert!(params.w <= wanted + 1e-3);
            assert!((canvas.x + canvas.w - space).abs() < 1.0);
            assert!(
                (canvas.h - 100.0).abs() < 1e-3,
                "the canvas fills its height"
            );
            if space > wanted * 3.0 {
                assert!((params.w - wanted).abs() < 1e-3, "a rail keeps its width");
            }
        }
    }

    #[test]
    fn a_param_lies_in_a_well_and_moves_through_its_own_taper() {
        let t = Look::GRAPHITE.kit();
        for kind in [ParamKind::Box, ParamKind::Bar, ParamKind::Level] {
            let mut bench = bench((160.0, 40.0), Look::GRAPHITE);
            let mut hz = 632.0;
            let mut edits = 0;
            let mut build = |ui: &mut Ui| {
                let mut v = ScalarValue::new("cut", &mut hz, 20.0..=20_000.0)
                    .label("F")
                    .description("Frequency")
                    .taper(Taper::Log)
                    .unit(" Hz")
                    .widest_text("20000.00 Hz");
                let r = param(ui, &t, kind, &mut v, None);
                edits += usize::from(r.changed);
                region(&t, Plane::Panel, r.el).w(160.0).h(40.0)
            };
            show(&mut bench, &mut build);
            let r = bench.rect("cut");
            let px = bench.render(1.0);
            let well = Plane::Well.color(&t).to_srgb_rgba8();
            let resting = |x: f32| pixel(&px, r.x + r.w * x, r.y + 2.0);
            assert!(close(resting(0.7), well), "{kind:?}");
            if kind != ParamKind::Box {
                let fill = bar_fill(&t).to_srgb_rgba8();
                assert!(close(resting(0.2), fill), "{:?}", resting(0.2));
            }
            let from = centre(r);
            let to = Vec2::new(from.x + 40.0, from.y - 40.0);
            bench.hover(from, &mut build);
            bench.press(from, &mut build);
            bench.move_held(to, false, &mut build);
            bench.release(to, &mut build);
            assert!(edits > 0 && hz > 632.0, "{kind:?} drags: {hz}");
        }
    }

    #[test]
    fn primitives_paint_their_own_tokens_not_the_active_look() {
        let other = Look::PRESETS[1].1;
        assert_ne!(other.ground, crate::tokens::look().ground);
        let t = other.kit();
        let mut bench = bench((80.0, 40.0), other);
        show(&mut bench, &mut |ui| {
            press(ui, &t, "go", Some(Icon::Close), "Close", PressTone::Primary).el
        });
        let r = bench.rect("go");
        let px = bench.render(1.0);
        let raised = Plane::Control.color(&t).to_srgb_rgba8();
        assert!(close(pixel(&px, r.x + 1.0, r.y + 1.0), raised));
    }
    #[test]
    fn an_open_list_stands_framed_on_the_popup_plane() {
        let t = Look::GRAPHITE.kit();
        let mut bench = bench((160.0, 200.0), Look::GRAPHITE);
        let mut at = 0;
        let mut build = |ui: &mut Ui| {
            let r = pick(ui, &t, "wave", "Wave", &mut at, &["Sine", "Saw", "Square"]);
            region(&t, Plane::Panel, r.el).w(160.0).h(200.0)
        };
        show(&mut bench, &mut build);
        let r = bench.rect("wave");
        bench.click(centre(r), &mut build);
        bench.frame(Input::default(), &mut build);
        let menu_t = menu(&t);
        assert!(
            menu_t.color.audit_wcag().is_ok(),
            "menu palette must pass WCAG audit: {:?}",
            menu_t.color.audit_wcag()
        );
        let list = bench.rect("wave:menu");
        let px = bench.render(1.0);
        let [edge, face] = [frame(&t), menu_t.tone(Tone::Overlay)].map(|c| c.to_srgb_rgba8());
        let middle = list.y + list.h * 0.5;
        let shown = [0.5, 1.5].map(|dx| pixel(&px, list.x + list.w - dx, middle));
        assert!(close(shown[0], edge) && close(shown[1], face), "{shown:?}");
    }

    /// A `-60..=+12 dB` bar at `at` dB, `0.9` of the way down where no text stands.
    fn level_bar(kind: ParamKind, at: f64, reach: Option<ModReach>) -> (Bench, Rect) {
        let t = Look::GRAPHITE.kit();
        let mut bench = bench((200.0, 40.0), Look::GRAPHITE);
        let mut db = at;
        show(&mut bench, &mut |ui| {
            let mut v = ScalarValue::new("vol", &mut db, -60.0..=12.0)
                .label("Volume")
                .unit(" dB")
                .widest_text("-60.0 dB");
            let el = param(ui, &t, kind, &mut v, reach).el;
            region(&t, Plane::Stage, el).w(200.0).h(40.0)
        });
        let r = bench.rect("vol");
        (bench, r)
    }

    #[test]
    fn a_level_fills_from_the_left_edge_up_to_its_value() {
        let t = Look::GRAPHITE.kit();
        let [fill, well] = [bar_fill(&t), Plane::Well.color(&t)].map(|c| c.to_srgb_rgba8());
        for db in [-42.0, -24.0, 0.0, 6.0] {
            let (mut bench, r) = level_bar(ParamKind::Level, db, None);
            let px = bench.render(1.0);
            let norm = ((db + 60.0) / 72.0) as f32;
            let at = |x: f32| pixel(&px, r.x + r.w * x, r.y + 1.5);
            for x in [0.02, norm * 0.5, norm - 0.03] {
                assert!(close(at(x), fill), "{db} dB at {x}: {:?}", at(x));
            }
            assert!(close(at(norm + 0.03), well), "{db} dB ends at its value");
        }
    }

    #[test]
    fn bar_tokens_preserve_complete_elevation_ladder_and_wcag() {
        const LADDER: [Tone; 5] = [
            Tone::Well,
            Tone::Canvas,
            Tone::Surface,
            Tone::Raised,
            Tone::Overlay,
        ];
        let mut looks: Vec<Look> = Look::PRESETS.iter().map(|&(_, l)| l).collect();
        looks.push(Look::ORIGINAL);
        looks.push(Look {
            ground: Color::oklch(0.95, 0.0, 0.0),
            accent: Color::oklch(0.45, 0.14, 240.0),
            secondary: Color::oklch(0.42, 0.0, 0.0),
            warning: Color::oklch(0.62, 0.16, 75.0),
        });
        for look in looks {
            let base = look.kit();
            let hc = Tokens {
                color: look.color_theme_high_contrast().resolve().palette,
                ..base.clone()
            };
            for tokens in [&base, &hc] {
                let bar = bar_tokens(tokens);
                assert!(
                    bar.color.audit_wcag().is_ok(),
                    "bar_tokens WCAG audit failed for {look:?}: {:?}",
                    bar.color.audit_wcag()
                );
                let l_of = |tone: Tone| morf_kit::tokens::srgb8_lightness(bar.tone(tone));
                let toward_ink = if l_of(Tone::Overlay) < l_of(Tone::Well) {
                    -1.0
                } else {
                    1.0
                };
                for (&lower, &upper) in LADDER.iter().zip(LADDER.iter().skip(1)) {
                    let step = (l_of(upper) - l_of(lower)) * toward_ink;
                    assert!(
                        step >= morf_kit::MIN_ELEVATION_STEP,
                        "bar_tokens step {lower:?}->{upper:?} = {step:.4} < {} for {look:?}",
                        morf_kit::MIN_ELEVATION_STEP
                    );
                }
            }
        }
    }

    #[test]
    fn a_modulated_param_paints_no_strip_along_its_foot() {
        let reach = ModReach::new(0.1, 0.9).with_color(part_color(0));
        for kind in [ParamKind::Bar, ParamKind::Level, ParamKind::Box] {
            let (mut plain, _) = level_bar(kind, -12.0, None);
            let (mut modulated, r) = level_bar(kind, -12.0, Some(reach));
            let (a, b) = (plain.render(1.0), modulated.render(1.0));
            for x in 0..r.w as usize {
                let foot = |px| pixel(px, r.x + x as f32, r.y + r.h - 1.0);
                assert_eq!(foot(&a), foot(&b), "{kind:?} at {x}");
            }
        }
    }

    #[test]
    fn a_bar_and_a_box_name_themselves_in_the_same_secondary_tone() {
        let t = Look::GRAPHITE.kit();
        // The lightest pixel left of the value: the core of the name's strokes.
        let name_ink = |kind| {
            let (mut bench, r) = level_bar(kind, -60.0, None);
            let px = bench.render(4.0);
            let lightest = |x0: f32, x1: f32| {
                let steps = |a: f32, b: f32| (a as usize..b as usize).map(|i| i as f32);
                steps((r.y + 2.0) * 4.0, (r.y + r.h - 2.0) * 4.0)
                    .flat_map(|y| steps(x0 * 4.0, x1 * 4.0).map(move |x| (x, y)))
                    .map(|(x, y)| pixel(&px, x, y)[0])
                    .max()
                    .unwrap_or_default()
            };
            (
                lightest(r.x, r.x + 60.0),
                lightest(r.x + r.w - 60.0, r.x + r.w),
            )
        };
        let dim = t.tone(Tone::Dim).to_srgb_rgba8()[0];
        for kind in [ParamKind::Bar, ParamKind::Level, ParamKind::Box] {
            let (name, value) = name_ink(kind);
            assert!(name.abs_diff(dim) <= 4, "{kind:?}: {name} is not {dim}");
            assert!(
                value > name + 20,
                "{kind:?}: the value {value} leads {name}"
            );
        }
    }

    #[test]
    fn fields_keep_tight_gutters_and_a_space_around_and_wrap_by_their_least_width() {
        let t = Look::GRAPHITE.kit();
        let (count, least) = (5, CONTROL * 5.0);
        for width in [160.0, 300.0, 420.0, 900.0] {
            let mut bench = bench((width, 300.0), Look::GRAPHITE);
            show(&mut bench, &mut |_| {
                let cells = (0..count)
                    .map(|i| region(&t, Plane::Well, row([]).h(CONTROL)).id(format!("c{i}")))
                    .collect();
                col([fields(&t, least, cells).w(width).id("fields")])
            });
            let outer = bench.rect("fields");
            let cells: Vec<_> = (0..count).map(|i| bench.rect(&format!("c{i}"))).collect();
            assert_eq!((cells[0].x, cells[0].y), (outer.x + SPACE, outer.y + SPACE));
            let last = cells[count - 1];
            assert!((last.y + last.h + SPACE - outer.y - outer.h).abs() < 0.01);
            for pair in cells.windows(2) {
                let (a, b) = (pair[0], pair[1]);
                if a.y == b.y {
                    assert!(
                        (b.x - a.x - a.w - TIGHT).abs() < 0.01,
                        "{width}: {a:?} {b:?}"
                    );
                } else {
                    assert!(
                        (b.y - a.y - a.h - TIGHT).abs() < 0.01,
                        "{width}: {a:?} {b:?}"
                    );
                    let right = outer.x + outer.w - SPACE;
                    assert!(
                        (a.x + a.w - right).abs() < 0.01,
                        "a full line fills the panel"
                    );
                }
            }
            let room = width - SPACE * 2.0;
            for c in &cells {
                assert!(c.w >= least.min(room) - 0.01, "{width}: {c:?}");
            }
        }
    }

    #[test]
    fn a_section_is_a_head_a_seam_and_its_body() {
        let t = Look::GRAPHITE.kit();
        let mut bench = bench((200.0, 100.0), Look::GRAPHITE);
        show(&mut bench, &mut |_| {
            let body = row([]).h(CONTROL).id("body");
            section(&t, "Amplifier", row([]).w(TEXT).id("end"), body).w(200.0)
        });
        let (body, end) = (bench.rect("body"), bench.rect("end"));
        assert!((body.y - CONTROL - HAIR).abs() < 1e-3, "{body:?}");
        assert!((end.x + end.w - (200.0 - SPACE)).abs() < 1e-3, "{end:?}");
    }
}
