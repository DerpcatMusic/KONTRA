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
use crate::tokens::{CONTROL, HAIR, MARK, MUTE, NOTCH, SPACE, TEXT, TIGHT, frame, over_stage};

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
    /// The selected row or tab, an active switch, a main action, the fill of a bar.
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

/// `t` for a kit menu or popover, whose list then stands on [`Plane::Popup`]. Frame it with
/// [`framed`].
#[must_use]
pub fn menu(t: &Tokens) -> Tokens {
    with_overlay(t, Plane::Popup.color(t).0.l)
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

/// `t` whose overlay has the lightness `l`. The kit has no overlay token: it steps from the surface
/// over the raised plane, and by no less than `STEP`.
fn with_overlay(t: &Tokens, l: f32) -> Tokens {
    const STEP: f32 = morf_kit::MIN_ELEVATION_STEP;
    let mut t = t.clone();
    let from = t.color.raised.0.l;
    let toward_ink = if t.color.ink.0.l > from { 1.0 } else { -1.0 };
    let base = t.color.canvas.0.l;
    let at = |lift: f32| over_stage(&t, (l + lift - base) * toward_ink);
    let (raised, surface) = (at(STEP), at(STEP * 2.0));
    (t.color.raised, t.color.surface) = (raised, surface);
    t
}

fn surface(color: Color, children: impl IntoIterator<Item = El>) -> El {
    plate(color, children).plane(PlaneRole::Page)
}

fn vseam(t: &Tokens) -> El {
    plate(t.tone(Tone::Hairline), []).w(HAIR).shrink(0)
}

/// `items` with a `seam` between each two.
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

/// A flush row of a list or tree. `mark` is the 3 px identity colour at its left edge, whose room is
/// kept when there is none.
///
/// The caller reads the press with [`activated`] and names the row with `.control(A11y::new(..))`.
#[must_use]
pub fn item(t: &Tokens, id: &str, selected: bool, mark: Option<Color>, lead: El, end: El) -> El {
    let mark = match mark {
        Some(color) => plate(color, []),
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
    /// A share of a whole: level, pan, mix, depth. The fill is the share.
    Bar,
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

/// The one parameter control: name left, value right, recessed in the panel. It drags, takes Shift for
/// fine, resets on Alt-click and types on a double click.
///
/// Range, taper, unit, parsing and [`Value::widest_text`] belong to `v`, usually a
/// [`morf_kit::ScalarValue`]. A rail labels it `A` and describes it as `Attack`: the description is
/// then its tip and its spoken name. `reach` is modulation, drawn along the foot in its source's
/// colour.
pub fn param<V: Value>(
    ui: &mut Ui,
    t: &Tokens,
    kind: ParamKind,
    v: &mut V,
    reach: Option<ModReach>,
) -> Response<bool> {
    let name = full_name(v);
    let short = v.label() != name;
    let (changed, el) = match kind {
        ParamKind::Bar => {
            // The kit fills a neutral bar a step over its overlay.
            let (fill, well) = (Plane::Control.color(t).0.l, t.color.well.0.l);
            let under = if well < 0.5 { -BAR_STEP } else { BAR_STEP };
            let t = with_overlay(t, fill + under);
            let mut bar = bar_slider(&mut *v)
                .spread()
                .accent(Tone::Dim)
                .auto_reserve();
            if let Some(reach) = reach {
                bar = bar.modulated(reach);
            }
            let r = bar.show(ui, &t);
            (r.changed, r.el)
        }
        ParamKind::Box => {
            // The kit marks the level with a line this wide, and its caret too: keep only the caret.
            let mut t = t.clone();
            if !ui.focused(v.hit_id().join("value")) {
                t.stroke.regular = 0.0;
            }
            let r = value(&mut *v)
                .face(ControlFace::Pill)
                .accent(Tone::Surface)
                .inline_edit()
                .auto_reserve()
                .show(ui, &t);
            (r.changed, r.el)
        }
    };
    let said = A11y::new(name.as_str(), "slider").value(v.text());
    let el = el.radius(0).control(said).when(short, |e| e.tip(name));
    let el = match (kind, reach) {
        (ParamKind::Box, Some(reach)) => with_foot(t, el, reach),
        _ => el,
    };
    Response {
        changed,
        el: el.min_w(0),
    }
}

/// How far over its overlay the kit fills a neutral bar.
const BAR_STEP: f32 = 0.035;

/// `el` with the reach of its modulation along its lower edge.
fn with_foot(t: &Tokens, el: El, reach: ModReach) -> El {
    let Some((lo, hi)) = reach.bounds() else {
        return el;
    };
    let color = reach
        .color
        .unwrap_or_else(|| t.tone(reach.tone.unwrap_or(t.chrome.mod_tone)));
    let share = |n: f32| row([]).flex(n);
    let foot = row([share(lo), plate(color, []).flex(hi - lo), share(1.0 - hi)])
        .align(Align::Stretch)
        .h(NOTCH);
    stack([
        el.w(Len::Fill),
        col([spacer(), foot])
            .align(Align::Stretch)
            .full()
            .pass_through(),
    ])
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
    let r = morf_kit_overlay::select(ui, &menu(t), id, selected, options);
    let shown = options.get(*selected).copied().unwrap_or_default();
    Response {
        changed: r.changed,
        el: frame_menu(t, r.el)
            .radius(0)
            .control(A11y::new(name, "combobox").value(shown)),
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
    let body = row([rows.flex(1.0).min_w(0), vseam(t)])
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
        let seam = t.tone(Tone::Hairline).to_srgb_rgba8();
        assert!(close(pixel(&px, a.x + a.w + 0.5, 75.0), seam));
        assert!(close(pixel(&px, 50.0, top.y + top.h + 0.5), seam));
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
        for kind in [ParamKind::Box, ParamKind::Bar] {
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
            if kind == ParamKind::Bar {
                let fill = Plane::Control.color(&t).to_srgb_rgba8();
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
        let list = bench.rect("wave:menu");
        let px = bench.render(1.0);
        let [edge, face] = [frame(&t), Plane::Popup.color(&t)].map(|c| c.to_srgb_rgba8());
        let middle = list.y + list.h * 0.5;
        let shown = [0.5, 1.5].map(|dx| pixel(&px, list.x + list.w - dx, middle));
        assert!(close(shown[0], edge) && close(shown[1], face), "{shown:?}");
    }
}
