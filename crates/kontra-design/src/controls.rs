//! KONTRA control variants and shared `Value` adapters composed directly from
//! MORF 2 kit controls (`morf-kit`, `morf-kit-controls`, `morf-kit-entry`).

use std::borrow::Cow;
use std::ops::RangeInclusive;

use morf::prelude::*;
use morf_kit::{Emphasis, Role, Skin, Tone, Type, Value, label};
use morf_kit_controls::KnobStyle;
use morf_kit_entry::EntryOpts;

use crate::icons::{Icon, glyph};
use crate::layout::{
    Response, a11y_button, a11y_role, activated, dim, focus_ring, hhair, on_plane,
};
use crate::tokens::{
    CONTROL, HAIR, INSET, SPACE, TEXT, TIGHT, WEIGHT_SEMIBOLD, edges, ink, kit, secondary, warning,
};

/// Canonical KONTRA rotary knob style: machined tactile cylinder cap with thick flat-butt
/// outer value ring, tight recessed moat, recessed pointer groove, and readout-above-label captions.
pub const KNOB_STYLE: KnobStyle = KnobStyle::machined();

/// Canonical KONTRA rotary knob face diameters derived from design tokens (`CONTROL`, `TIGHT`,
/// `INSET`, `SPACE`) so callers never specify raw pixel literals.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum KnobSize {
    /// Compact inline dial (`28 px`).
    #[default]
    Compact,
    /// Standard panel dial (`36 px`).
    Regular,
    /// Hero macro/primary dial (`44 px`).
    Hero,
}

impl KnobSize {
    /// Logical face diameter in pixels, derived strictly from KONTRA spacing tokens.
    #[must_use]
    pub const fn px(self) -> f32 {
        match self {
            Self::Compact => CONTROL + TIGHT,
            Self::Regular => CONTROL + INSET,
            Self::Hero => CONTROL + INSET + SPACE,
        }
    }
}

/// Top of KONTRA's wedge fader scale (+6 dB).
pub const WEDGE_TOP_DB: f64 = 6.0;
/// Floor of KONTRA's wedge fader scale (−60 dB, silence).
pub const WEDGE_FLOOR_DB: f64 = -60.0;

/// Normalised wedge position `0..=1` for `db` (0 dB sits at 0.5).
#[must_use]
pub fn wedge_at(db: f64) -> f64 {
    if db <= WEDGE_FLOOR_DB {
        0.0
    } else if db >= WEDGE_TOP_DB {
        1.0
    } else if db <= 0.0 {
        0.5 * (1.0 + db / (-WEDGE_FLOOR_DB))
    } else {
        0.5 + 0.5 * (db / WEDGE_TOP_DB)
    }
}

/// Inverse of [`wedge_at`]: normalised position `0..=1` to dB.
#[must_use]
pub fn wedge_db(t: f64) -> f64 {
    let t = t.clamp(0.0, 1.0);
    if t <= 0.5 {
        WEDGE_FLOOR_DB * (1.0 - t * 2.0)
    } else {
        (t - 0.5) * 2.0 * WEDGE_TOP_DB
    }
}

/// Formats `db` as a VLC-style wedge readout (`100% · 0.0 dB`, `0% · -inf dB`).
#[must_use]
pub fn wedge_text(db: f64) -> String {
    let percent = (wedge_at(db) * 200.0).round();
    if db <= WEDGE_FLOOR_DB {
        format!("{percent:.0}% · -inf dB")
    } else {
        format!("{percent:.0}% · {db:.1} dB")
    }
}

/// Shared boolean [`Value`] adapter for kit toggles and latches across KONTRA.
#[derive(Debug, Clone)]
pub struct BoolVal {
    id: Id,
    name: String,
    pub value: bool,
    pub changed: bool,
}

impl BoolVal {
    #[must_use]
    pub fn new(id: impl Into<Id>, name: impl Into<String>, value: bool) -> Self {
        Self {
            id: id.into(),
            name: name.into(),
            value,
            changed: false,
        }
    }
}

impl Value for BoolVal {
    fn id(&self) -> String {
        self.id.as_str().to_owned()
    }
    fn name(&self) -> String {
        self.name.clone()
    }
    fn hit_id(&self) -> Id {
        self.id
    }
    fn label(&self) -> Cow<'static, str> {
        Cow::Owned(self.name.clone())
    }
    fn norm(&self) -> f64 {
        if self.value { 1.0 } else { 0.0 }
    }
    fn steps(&self) -> usize {
        1
    }
    fn text(&self) -> String {
        if self.value { "On" } else { "Off" }.to_owned()
    }
    fn begin(&mut self) {}
    fn set(&mut self, norm: f64) {
        let next = norm >= 0.5;
        if next != self.value {
            self.value = next;
            self.changed = true;
        }
    }
    fn end(&mut self) {}
}

/// Shared scalar [`Value`] adapter (linear, bipolar, stepped, or wedge dB taper)
/// for kit knobs, sliders, faders, wedges, pan bars, and drag values across KONTRA.
#[derive(Debug, Clone)]
pub struct ScalarVal {
    id: Id,
    name: String,
    pub value: f64,
    lo: f64,
    hi: f64,
    default: f64,
    bipolar: bool,
    steps: usize,
    wedge_taper: bool,
    text: String,
    pub changed: bool,
}

impl ScalarVal {
    #[must_use]
    pub fn new(
        id: impl Into<Id>,
        name: impl Into<String>,
        value: f64,
        lo: f64,
        hi: f64,
        default: f64,
        text: impl Into<String>,
    ) -> Self {
        let bipolar = lo < 0.0 && hi > 0.0 && (lo + hi).abs() < 1e-6;
        let (min, max) = if lo <= hi { (lo, hi) } else { (hi, lo) };
        Self {
            id: id.into(),
            name: name.into(),
            value: value.clamp(min, max),
            lo,
            hi,
            default: default.clamp(min, max),
            bipolar,
            steps: 0,
            wedge_taper: false,
            text: text.into(),
            changed: false,
        }
    }

    #[must_use]
    pub fn wedge(id: impl Into<Id>, name: impl Into<String>, value: f64) -> Self {
        let mut v = Self::new(
            id,
            name,
            value,
            WEDGE_FLOOR_DB,
            WEDGE_TOP_DB,
            0.0,
            wedge_text(value),
        );
        v.bipolar = false;
        v.wedge_taper = true;
        v
    }

    #[must_use]
    pub const fn bipolar(mut self, bipolar: bool) -> Self {
        self.bipolar = bipolar;
        self
    }

    #[must_use]
    pub const fn steps(mut self, steps: usize) -> Self {
        self.steps = steps;
        self
    }

    fn to_norm(&self, plain: f64) -> f64 {
        if self.wedge_taper {
            return wedge_at(plain);
        }
        let span = self.hi - self.lo;
        if span.abs() < f64::EPSILON {
            0.0
        } else {
            ((plain - self.lo) / span).clamp(0.0, 1.0)
        }
    }
}

impl Value for ScalarVal {
    fn id(&self) -> String {
        self.id.as_str().to_owned()
    }
    fn name(&self) -> String {
        self.name.clone()
    }
    fn hit_id(&self) -> Id {
        self.id
    }
    fn label(&self) -> Cow<'static, str> {
        Cow::Owned(self.name.clone())
    }
    fn norm(&self) -> f64 {
        self.to_norm(self.value)
    }
    fn default_norm(&self) -> f64 {
        self.to_norm(self.default)
    }
    fn bipolar(&self) -> bool {
        self.bipolar
    }
    fn steps(&self) -> usize {
        self.steps
    }
    fn text(&self) -> String {
        if self.wedge_taper {
            wedge_text(self.value)
        } else {
            self.text.clone()
        }
    }
    fn parse(&self, text: &str) -> Option<f64> {
        let token = text
            .split_whitespace()
            .next()
            .unwrap_or(text)
            .trim_end_matches(|c: char| !c.is_ascii_digit() && c != '.' && c != '-' && c != '+');
        let plain: f64 = token.parse().ok()?;
        Some(self.to_norm(plain.clamp(self.lo, self.hi)))
    }
    fn begin(&mut self) {}
    fn set(&mut self, norm: f64) {
        let n = norm.clamp(0.0, 1.0);
        let next = if self.wedge_taper {
            wedge_db(n)
        } else {
            self.lo + n * (self.hi - self.lo)
        };
        if (next - self.value).abs() > 1e-9 {
            self.value = next;
            self.changed = true;
        }
    }
    fn end(&mut self) {}
}

pub(crate) fn control_tone(ui: &Ui, id: &str, active: bool) -> Tone {
    if active || ui.hovered(id) {
        Tone::Ink
    } else {
        Tone::Dim
    }
}

pub(crate) fn control_emph(active: bool) -> Emphasis {
    if active {
        Emphasis::Tonal
    } else {
        Emphasis::Quiet
    }
}

/// Applies shared KONTRA interactive control chrome via `morf_kit::Skin::control`.
pub(crate) fn control_chrome(ui: &mut Ui, id: Id, el: El, emphasis: Emphasis, a11y: A11y) -> El {
    let t = kit();
    let (h, p, focused) = (
        morf_kit::hover(ui, &t, id),
        morf_kit::press(ui, &t, id),
        ui.focus_visible(id.as_str()),
    );
    let state = if focused {
        morf_kit::plane::State::FOCUS_VISIBLE
    } else {
        morf_kit::plane::State::NONE
    };
    focus_ring(
        Skin::control(emphasis)
            .state(state)
            .hover(h)
            .press(p)
            .apply(&t, el)
            .control(a11y)
            .shrink(0)
            .id(id),
        focused,
    )
}

/// Standard KONTRA flat borderless action button.
pub fn button(ui: &mut Ui, id: impl Into<Id>, label_text: &str, on: bool) -> Response<bool> {
    let id = id.into();
    let changed = activated(ui, id.as_str());
    let tone = control_tone(ui, id.as_str(), on);
    let el = row![
        label(&kit(), label_text)
            .ty(Type::Label)
            .tone(tone)
            .el()
            .lines(1)
            .min_w(0)
    ]
    .align(Align::Center)
    .justify(Justify::Center)
    .pad((SPACE, 0.0))
    .h(CONTROL);
    Response {
        changed,
        el: control_chrome(ui, id, el, control_emph(on), a11y_button(label_text)),
    }
}

/// Square `CONTROL × CONTROL` borderless icon button (Spectrum 2 font glyphs with vector fallback).
pub fn icon_button(
    ui: &mut Ui,
    id: impl Into<Id>,
    ic: Icon,
    name: &str,
    on: bool,
) -> Response<bool> {
    let id = id.into();
    if ic != Icon::Warning
        && let Some(s2) = ic.to_s2(on)
    {
        let t = kit();
        let (el, changed) = if on {
            morf_kit_controls::s2_toggle_btn(ui, &t, id, s2, name, true)
        } else {
            morf_kit_controls::s2_icon_btn(ui, &t, id, s2, name)
        };
        return Response {
            changed,
            el: el.shrink(0),
        };
    }
    let changed = activated(ui, id.as_str());
    let fg = if ic == Icon::Warning {
        Fill::from(warning())
    } else if on || ui.hovered(id.as_str()) {
        ink()
    } else {
        secondary()
    };
    let el = stack![glyph(ic, TEXT + TIGHT, fg, on).centered()]
        .size(CONTROL, CONTROL)
        .when(!name.is_empty(), |e| e.tip(name.to_owned()));
    Response {
        changed,
        el: control_chrome(ui, id, el, control_emph(on), a11y_button(name)),
    }
}

/// View/section tab with a thin 1px active bottom accent indicator bar.
pub fn tab(ui: &mut Ui, id: impl Into<Id>, label_text: &str, current: bool) -> Response<bool> {
    let id = id.into();
    let changed = activated(ui, id.as_str());
    let t = kit();
    let tone = control_tone(ui, id.as_str(), current);
    let bar = if current {
        morf_kit::plate(t.tone(Tone::Accent), []).h(HAIR)
    } else {
        row![].h(HAIR)
    }
    .align_self(Align::Stretch)
    .shrink(0);
    let el = col![
        spacer(),
        label(&t, label_text)
            .ty(Type::Label)
            .tone(tone)
            .el()
            .lines(1),
        spacer(),
        bar
    ]
    .align(Align::Center)
    .h(CONTROL + TIGHT)
    .pad((SPACE, 0.0));
    Response {
        changed,
        el: control_chrome(ui, id, el, Emphasis::Quiet, a11y_button(label_text)),
    }
}

/// Compact borderless labelled latch (Solo/Mute/Bypass, page segments).
pub fn latch(
    ui: &mut Ui,
    id: impl Into<Id>,
    label_text: &str,
    name: &str,
    on: bool,
) -> Response<bool> {
    let id = id.into();
    let changed = activated(ui, id.as_str());
    let tone = control_tone(ui, id.as_str(), on);
    let inner = row![
        label(&kit(), label_text)
            .ty(Type::Caption)
            .tone(tone)
            .weight(WEIGHT_SEMIBOLD)
            .el()
            .lines(1)
    ]
    .align(Align::Center)
    .justify(Justify::Center)
    .pad((TIGHT * 1.5, 0.0))
    .min_w(CONTROL)
    .h(CONTROL)
    .tip(name.to_owned());
    let el = if on {
        inner
    } else {
        on_plane(Role::Inset, inner)
    };
    let a11y = a11y_role(name, "switch", Some(if on { "on" } else { "off" }.into()));
    Response {
        changed,
        el: control_chrome(ui, id, el, control_emph(on), a11y),
    }
}

fn finish_scalar(v: &ScalarVal, value: &mut f64, el: El) -> Response {
    if v.changed {
        *value = v.value;
    }
    Response {
        changed: v.changed,
        el,
    }
}

/// Rotary parameter knob backed by `morf_kit_controls::knob` using KONTRA's machined style
/// at the default inline header diameter (`kit().size.knob`).
pub fn knob(
    ui: &mut Ui,
    id: impl Into<Id>,
    (label_text, readout): (&str, &str),
    value: &mut f64,
    range: RangeInclusive<f64>,
    default: f64,
) -> Response {
    let mut v = ScalarVal::new(
        id,
        label_text,
        *value,
        *range.start(),
        *range.end(),
        default,
        readout,
    );
    let el = morf_kit_controls::knob(ui, &kit(), &mut v)
        .style(KnobStyle {
            captions: false,
            ..KNOB_STYLE
        })
        .el()
        .cursor(Cursor::NsResize)
        .tip(format!("{label_text}: {readout}"))
        .shrink(0);
    finish_scalar(&v, value, el)
}

/// Rotary parameter knob with explicit [`KnobSize`] (`Compact`, `Regular`, `Hero`) and optional
/// readout-above-label captions.
#[allow(clippy::too_many_arguments)]
pub fn knob_sized(
    ui: &mut Ui,
    id: impl Into<Id>,
    (label_text, readout): (&str, &str),
    value: &mut f64,
    range: RangeInclusive<f64>,
    default: f64,
    size: KnobSize,
    captions: bool,
) -> Response {
    let mut t = kit();
    t.size.knob = size.px();
    let mut v = ScalarVal::new(
        id,
        label_text,
        *value,
        *range.start(),
        *range.end(),
        default,
        readout,
    );
    let el = morf_kit_controls::knob(ui, &t, &mut v)
        .style(KnobStyle {
            captions,
            ..KNOB_STYLE
        })
        .el()
        .cursor(Cursor::NsResize)
        .tip(format!("{label_text}: {readout}"))
        .shrink(0);
    finish_scalar(&v, value, el)
}

/// Flat studio slider backed directly by `morf_kit_controls::{slider, vslider}`.
#[allow(clippy::too_many_arguments)]
pub fn slider(
    ui: &mut Ui,
    id: impl Into<Id>,
    name: &str,
    value: &mut f64,
    range: RangeInclusive<f64>,
    default: f64,
    (w, h): (f32, f32),
) -> Response {
    let vertical = h > w;
    let t = kit();
    let mut v = ScalarVal::new(
        id,
        name,
        *value,
        *range.start(),
        *range.end(),
        default,
        format!("{:.2}", *value),
    );
    let ctrl = if vertical {
        morf_kit_controls::vslider(ui, &t, &mut v).el()
    } else {
        morf_kit_controls::slider(ui, &t, &mut v).el()
    };
    finish_scalar(
        &v,
        value,
        ctrl.size(w, h)
            .cursor(if vertical {
                Cursor::NsResize
            } else {
                Cursor::EwResize
            })
            .tip(name.to_owned())
            .shrink(0),
    )
}

/// Horizontal VLC-style triangular wedge volume control backed by `morf_kit_controls::wedge`.
pub fn wedge(
    ui: &mut Ui,
    id: impl Into<Id>,
    name: &str,
    value: &mut f64,
    (w, h): (f32, f32),
) -> Response<bool> {
    let mut v = ScalarVal::wedge(id, name, *value);
    let el = morf_kit_controls::wedge(ui, &kit(), &mut v)
        .split(0.5)
        .el()
        .size(w, h)
        .cursor(Cursor::EwResize)
        .tip(format!("{name}: {}", wedge_text(v.value)))
        .shrink(0);
    finish_scalar(&v, value, el)
}

/// Classic KONTRA opposing dual-triangle stereo panner backed by `morf_kit_controls::pan_wedges`.
pub fn pan_wedges(ui: &mut Ui, id: impl Into<Id>, value: &mut f64) -> Response {
    let readout = if value.abs() < 0.01 {
        "C".to_owned()
    } else if *value < 0.0 {
        format!("L{:.0}", (-*value * 100.0).round())
    } else {
        format!("R{:.0}", (*value * 100.0).round())
    };
    let mut v = ScalarVal::new(id, "Pan", *value, -1.0, 1.0, 0.0, &readout);
    // The resting wedges must read on a panel without outshining the value.
    let mut t = kit();
    t.color.raised = t.color.raised.mix(t.color.ink, 0.2);
    let el = morf_kit_controls::pan_wedges(ui, &t, &mut v)
        .el()
        .size(TEXT * 3.25, CONTROL * 0.75)
        .cursor(Cursor::EwResize)
        .tip(format!("Pan {readout} · double-click to centre"))
        .shrink(0);
    finish_scalar(&v, value, el)
}

/// Compact drag-value control with leading vector icon and flat borderless readout.
#[allow(clippy::too_many_arguments)]
pub fn nudge(
    ui: &mut Ui,
    id: impl Into<Id>,
    (ic, label_text): (Icon, &str),
    value: &mut f64,
    range: RangeInclusive<f64>,
    default: f64,
    readout: &str,
) -> Response {
    let mut t = kit();
    t.chrome.field.fill = Tone::Surface;
    t.chrome.field.hover_fill = Tone::Raised;
    let mut v = ScalarVal::new(
        id,
        label_text,
        *value,
        *range.start(),
        *range.end(),
        default,
        readout,
    );
    let ctrl = morf_kit_controls::drag_value(ui, &t, &mut v)
        .el()
        .size(CONTROL * 2.0, CONTROL)
        .cursor(Cursor::NsResize)
        .tip(label_text.to_owned());
    finish_scalar(
        &v,
        value,
        hhair([glyph(ic, TEXT, secondary(), false), ctrl]).shrink(0),
    )
}

/// Single-line borderless recessed search field with leading search icon and inline clear button.
pub fn field(ui: &mut Ui, id: impl Into<Id>, hint: &str, value: &mut String) -> morf_kit::Response {
    let id = id.into();
    let clear_btn = (!value.is_empty()).then(|| {
        let btn = icon_button(
            ui,
            format!("{}-clear", id.as_str()),
            Icon::Close,
            "Clear search",
            false,
        );
        if btn.changed {
            value.clear();
        }
        btn
    });
    let cleared = clear_btn.as_ref().is_some_and(|b| b.changed);
    let empty = value.is_empty();
    // The well is the field's one surface; the entry inside draws none.
    let opts = EntryOpts {
        bare: true,
        ..EntryOpts::default()
    };
    let mut r = morf_kit_entry::entry(ui, &kit(), id.as_str(), value, &opts);
    r.changed |= cleared;
    let mut body_layers = vec![r.el.h(CONTROL).w(Len::Pct(100.0)).min_w(0)];
    if empty && !hint.is_empty() {
        body_layers.push(
            row![dim(hint).lines(1).min_w(0)]
                .align(Align::Center)
                .pad((TIGHT, 0.0))
                .w(Len::Pct(100.0))
                .h(CONTROL)
                .pass_through(),
        );
    }
    let mut parts = vec![
        glyph(
            Icon::Search,
            TEXT,
            if empty { secondary() } else { ink() },
            false,
        ),
        stack(body_layers).grow(1.0).min_w(0),
    ];
    if !empty && let Some(btn) = clear_btn {
        parts.push(btn.el);
    }
    let el = on_plane(
        Role::Inset,
        row(parts)
            .align(Align::Center)
            .pad(edges(
                0.0,
                if empty { 0.0 } else { TIGHT * 0.5 },
                0.0,
                SPACE,
            ))
            .h(CONTROL),
    )
    .grow(1.0)
    .min_w(CONTROL * 3.0);
    morf_kit::Response {
        changed: r.changed,
        submitted: r.submitted,
        el: focus_ring(el, ui.focused(id.as_str())),
    }
}

/// Bare single-line text entry backed by `morf_kit_entry::entry`.
pub fn entry(ui: &mut Ui, id: impl Into<Id>, hint: &str, value: &mut String) -> morf_kit::Response {
    let opts = EntryOpts {
        placeholder: hint.to_owned(),
        ..EntryOpts::default()
    };
    morf_kit_entry::entry(ui, &kit(), id.into().as_str(), value, &opts)
}
