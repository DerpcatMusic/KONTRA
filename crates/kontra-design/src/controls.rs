//! KONTRA control variants and composites composed directly from MORF 2 kit
//! controls (`morf-kit`, `morf-kit-controls`, `morf-kit-entry`, `morf-kit-data`).

use std::ops::RangeInclusive;

use morf::prelude::*;
use morf_kit::{Emphasis, Role, Skin, Tone, Type, Value, label, swatch};
use morf_kit_controls::KnobStyle;
use morf_kit_entry::{EntryOpts, EntryState};

use crate::icons::{Icon, glyph};
use crate::layout::{
    Response, a11y_button, a11y_role, activated, color_box, dim, focus_ring, hhair, hstrip, htight,
    mono_dim, mono_warn_cap, on_plane, vgroup,
};
use crate::tokens::{
    CONTROL, HAIR, LookSet, MIXER_FX_KNOB_SIZE, SPACE, TEXT, TIGHT, WEIGHT_SEMIBOLD, edges, hex,
    ink, kit, kit_for_nudge, palette, parse_hex, secondary, warning,
};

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
            .focusable()
            .a11y(a11y)
            .cursor(Cursor::Pointer)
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

/// Primary accent-filled button variant (for primary confirmation actions).
pub fn accent_button(ui: &mut Ui, id: impl Into<Id>, label_text: &str) -> Response<bool> {
    let id = id.into();
    let changed = activated(ui, id.as_str());
    let el = row![
        label(&kit(), label_text)
            .ty(Type::Label)
            .tone(Tone::OnAccent)
            .el()
            .lines(1)
    ]
    .align(Align::Center)
    .justify(Justify::Center)
    .pad((SPACE, 0.0))
    .h(CONTROL);
    Response {
        changed,
        el: control_chrome(ui, id, el, Emphasis::Ink, a11y_button(label_text)),
    }
}

/// Square `CONTROL × CONTROL` borderless icon button: delegates standard UI
/// chrome glyphs to `morf_kit_controls::{s2_icon_btn, s2_toggle_btn}` (paired
/// filled/outline Spectrum 2 glyphs where available), keeping KONTRA-specific
/// symbols and amber `Icon::Warning` on vector art.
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
        morf_kit::panel(&t, Tone::Accent, []).pad(0.0).h(HAIR)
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

struct BoolVal<'a> {
    id: String,
    name: &'a str,
    value: &'a mut bool,
    changed: bool,
}

impl Value for BoolVal<'_> {
    fn id(&self) -> String {
        self.id.clone()
    }
    fn name(&self) -> String {
        self.name.to_owned()
    }
    fn norm(&self) -> f64 {
        if *self.value { 1.0 } else { 0.0 }
    }
    fn default_norm(&self) -> f64 {
        0.0
    }
    fn text(&self) -> String {
        if *self.value { "On" } else { "Off" }.to_owned()
    }
    fn begin(&mut self) {}
    fn set(&mut self, norm: f64) {
        let next = norm >= 0.5;
        if next != *self.value {
            *self.value = next;
            self.changed = true;
        }
    }
    fn end(&mut self) {}
}

/// Neutral Studio/Spectrum 2 boolean switch toggle (`CONTROL` = 24 px height)
/// backed directly by `morf_kit_controls::toggle`.
pub fn switch_toggle(
    ui: &mut Ui,
    id: impl Into<Id>,
    label_text: &str,
    name: &str,
    on: bool,
) -> Response<bool> {
    let id = id.into();
    let t = kit();
    let mut state = on;
    let mut v = BoolVal {
        id: id.as_str().to_owned(),
        name,
        value: &mut state,
        changed: false,
    };
    let el = morf_kit_controls::toggle(ui, &t, &mut v)
        .label(label_text)
        .style(morf_kit_controls::ToggleStyle::neutral())
        .w(CONTROL * 2.0)
        .el()
        .tip(name.to_owned())
        .shrink(0);
    Response {
        changed: v.changed,
        el,
    }
}

/// Plain `f64` adapted as a kit [`Value`] (either linear over `range` or wedge dB taper).
struct Num<'a> {
    id: String,
    name: &'a str,
    value: &'a mut f64,
    range: RangeInclusive<f64>,
    default: f64,
    text: String,
    wedge_taper: bool,
    changed: bool,
}

impl<'a> Num<'a> {
    fn new(
        id: impl Into<Id>,
        name: &'a str,
        value: &'a mut f64,
        range: RangeInclusive<f64>,
        (default, text): (f64, &str),
    ) -> Self {
        Self {
            id: id.into().as_str().to_owned(),
            name,
            value,
            range,
            default,
            text: text.to_owned(),
            wedge_taper: false,
            changed: false,
        }
    }

    fn wedge(id: impl Into<Id>, name: &'a str, value: &'a mut f64) -> Self {
        let text = wedge_text(*value);
        Self {
            id: id.into().as_str().to_owned(),
            name,
            value,
            range: WEDGE_FLOOR_DB..=WEDGE_TOP_DB,
            default: 0.0,
            text,
            wedge_taper: true,
            changed: false,
        }
    }

    fn to_norm(&self, v: f64) -> f64 {
        if self.wedge_taper {
            return wedge_at(v);
        }
        let (lo, hi) = (*self.range.start(), *self.range.end());
        if hi > lo {
            ((v - lo) / (hi - lo)).clamp(0.0, 1.0)
        } else {
            0.0
        }
    }
}

impl Value for Num<'_> {
    fn id(&self) -> String {
        self.id.clone()
    }
    fn name(&self) -> String {
        self.name.to_owned()
    }
    fn norm(&self) -> f64 {
        self.to_norm(*self.value)
    }
    fn default_norm(&self) -> f64 {
        self.to_norm(self.default)
    }
    fn bipolar(&self) -> bool {
        !self.wedge_taper && (*self.range.start() + *self.range.end()).abs() < 1e-9
    }
    fn text(&self) -> String {
        if self.wedge_taper {
            wedge_text(*self.value)
        } else {
            self.text.clone()
        }
    }
    fn begin(&mut self) {}
    fn set(&mut self, norm: f64) {
        let next = if self.wedge_taper {
            wedge_db(norm.clamp(0.0, 1.0))
        } else {
            let (lo, hi) = (*self.range.start(), *self.range.end());
            lo + norm.clamp(0.0, 1.0) * (hi - lo)
        };
        if (next - *self.value).abs() > 1e-12 {
            *self.value = next;
            self.changed = true;
        }
    }
    fn end(&mut self) {}
}

/// Horizontal bar lit from `lo` to `hi` in `fill_color`, over a recessed well.
fn span(lo: f32, hi: f32, fill_color: Color) -> El {
    let (lo, hi) = (lo.clamp(0.0, 1.0), hi.clamp(0.0, 1.0));
    let (lo, hi) = (lo.min(hi), lo.max(hi));
    on_plane(
        Role::Inset,
        row![
            spacer().flex(lo),
            color_box(0.0, Len::Fill, fill_color).flex(hi - lo),
            spacer().flex(1.0 - hi),
        ]
        .align(Align::Stretch),
    )
    .pass_through()
}

fn make_knob(
    ui: &mut Ui,
    t: &morf_kit::Tokens,
    id: impl Into<Id>,
    (label_text, readout): (&str, &str),
    value: &mut f64,
    range: RangeInclusive<f64>,
    default: f64,
) -> Response {
    let mut v = Num::new(id, label_text, value, range, (default, readout));
    let el = morf_kit_controls::knob(ui, t, &mut v)
        .style(KnobStyle {
            arc: Tone::Accent,
            captions: false,
            ..KnobStyle::graphite()
        })
        .el()
        .cursor(Cursor::NsResize)
        .tip(format!("{label_text}: {readout}"))
        .shrink(0);
    Response {
        changed: v.changed,
        el,
    }
}

/// Rotary parameter knob backed by `morf_kit_controls::knob`.
pub fn knob(
    ui: &mut Ui,
    id: impl Into<Id>,
    (label_text, readout): (&str, &str),
    value: &mut f64,
    range: RangeInclusive<f64>,
    default: f64,
) -> Response {
    make_knob(ui, &kit(), id, (label_text, readout), value, range, default)
}

/// Compact rotary FX knob with custom category accent sweep.
pub fn fx_knob(
    ui: &mut Ui,
    id: impl Into<Id>,
    (label_text, readout): (&str, &str),
    value: &mut f64,
    range: RangeInclusive<f64>,
    default: f64,
    accent_color: Color,
) -> Response {
    let mut t = kit();
    t.size.knob = MIXER_FX_KNOB_SIZE;
    t.color.accent = accent_color;
    make_knob(ui, &t, id, (label_text, readout), value, range, default)
}

/// Flat studio slider (`Pitch`/`Mod` wheels when `h > w`, horizontal sliders when `w >= h`)
/// backed directly by `morf_kit_controls::{slider, vslider}`.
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
    let readout = format!("{:.2}", *value);
    let t = kit();
    let mut v = Num::new(id, name, value, range, (default, &readout));
    let ctrl = if vertical {
        morf_kit_controls::vslider(ui, &t, &mut v).el()
    } else {
        morf_kit_controls::slider(ui, &t, &mut v).el()
    };
    let el = ctrl
        .size(w, h)
        .cursor(if vertical {
            Cursor::NsResize
        } else {
            Cursor::EwResize
        })
        .tip(name.to_owned())
        .shrink(0);
    Response {
        changed: v.changed,
        el,
    }
}

/// Horizontal VLC-style triangular wedge volume control backed by `morf_kit_controls::wedge`.
pub fn wedge(
    ui: &mut Ui,
    id: impl Into<Id>,
    name: &str,
    value: &mut f64,
    (w, h): (f32, f32),
) -> Response<bool> {
    let t = kit();
    let mut v = Num::wedge(id, name, value);
    let el = morf_kit_controls::wedge(ui, &t, &mut v)
        .split(0.5)
        .el()
        .size(w, h)
        .cursor(Cursor::EwResize)
        .tip(format!("{name}: {}", wedge_text(*v.value)))
        .shrink(0);
    Response {
        changed: v.changed,
        el,
    }
}

fn pan_control(
    ui: &mut Ui,
    id: impl Into<Id>,
    value: &mut f64,
    (w, h): (f32, f32),
    wedges: bool,
) -> Response {
    let readout = if value.abs() < 0.01 {
        "C".to_owned()
    } else if *value < 0.0 {
        format!("L{:.0}", (-*value * 100.0).round())
    } else {
        format!("R{:.0}", (*value * 100.0).round())
    };
    let t = kit();
    let mut v = Num::new(id, "Pan", value, -1.0..=1.0, (0.0, &readout));
    let el = if wedges {
        morf_kit_controls::pan_wedges(ui, &t, &mut v).el()
    } else {
        morf_kit_controls::pan_bar(ui, &t, &mut v).el()
    }
    .size(w, h)
    .cursor(Cursor::EwResize)
    .tip(format!("Pan {readout} · double-click to centre"))
    .shrink(0);
    Response {
        changed: v.changed,
        el,
    }
}

/// Classic KONTRA opposing dual-triangle stereo panner backed by `morf_kit_controls::pan_wedges`.
pub fn pan_wedges(ui: &mut Ui, id: impl Into<Id>, value: &mut f64) -> Response {
    pan_control(ui, id, value, (TEXT * 3.25, CONTROL * 0.75), true)
}

/// Flat square horizontal bipolar pan bar backed by `morf_kit_controls::pan_bar`.
pub fn pan_bar(ui: &mut Ui, id: impl Into<Id>, value: &mut f64, size: (f32, f32)) -> Response {
    pan_control(ui, id, value, size, false)
}

/// Flat square horizontal send level fill bar backed by `morf_kit_controls::send_bar`.
#[allow(clippy::too_many_arguments)]
pub fn send_bar(
    ui: &mut Ui,
    id: impl Into<Id>,
    name: &str,
    readout: &str,
    value: &mut f64,
    range: RangeInclusive<f64>,
    default: f64,
    (w, h): (f32, f32),
) -> Response {
    let t = kit();
    let mut v = Num::new(id, name, value, range, (default, readout));
    let el = morf_kit_controls::send_bar(ui, &t, &mut v)
        .el()
        .size(w, h)
        .cursor(Cursor::EwResize)
        .tip(format!("Send to {name}: {readout} · double-click to reset"))
        .shrink(0);
    Response {
        changed: v.changed,
        el,
    }
}

/// Centered bottom-to-top vertical label along a rail.
#[must_use]
pub fn vertical_label_centered(text: &str, dim_tone: bool) -> El {
    morf_kit::vertical_label_centered(
        &kit(),
        text,
        morf_kit::Face::Body,
        if dim_tone { Tone::Dim } else { Tone::Ink },
    )
}

/// Flush borderless mixer strip fader/meter with mono/stereo mode.
#[allow(clippy::too_many_arguments)]
pub fn fader_meter_strip(
    ui: &mut Ui,
    id: impl Into<Id>,
    name: &str,
    readout: &str,
    value: &mut f64,
    range: RangeInclusive<f64>,
    default: f64,
    levels: [f32; 2],
    mono: bool,
    (w, h): (f32, f32),
) -> Response {
    let t = kit();
    let (lo, hi) = (*range.start(), *range.end());
    let span_db = (hi - lo).max(1.0);
    let norm_db = |v_db: f64| ((v_db - lo) / span_db).clamp(0.0, 1.0) as f32;
    let to_norm = |p: f32| {
        if p <= 1e-4 {
            0.0
        } else {
            norm_db(20.0 * f64::from(p).log10())
        }
    };
    let peaks = if mono {
        let n = to_norm(levels[0].max(levels[1]));
        [n, n]
    } else {
        levels.map(to_norm)
    };
    let clip = if mono {
        let c = levels[0].max(levels[1]) > 1.0;
        [c, c]
    } else {
        [levels[0] > 1.0, levels[1] > 1.0]
    };
    let ticks = [-48.0, -24.0, -12.0].map(norm_db);
    let mut v = Num::new(id, name, value, range, (default, readout));
    let el = morf_kit_controls::fader_meter(ui, &t, &mut v, peaks)
        .zero_at(norm_db(0.0))
        .ticks(&ticks)
        .mono(mono)
        .cap_flush(true)
        .border(false)
        .clip(clip)
        .el()
        .size(w, h)
        .cursor(Cursor::NsResize)
        .tip(format!("{name}: {readout} · double-click to reset"))
        .shrink(0);
    Response {
        changed: v.changed,
        el,
    }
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
    let t = kit_for_nudge();
    let mut v = Num::new(id, label_text, value, range, (default, readout));
    let ctrl = morf_kit_controls::drag_value(ui, &t, &mut v)
        .el()
        .size(CONTROL * 2.0, CONTROL)
        .cursor(Cursor::NsResize)
        .tip(label_text.to_owned());
    Response {
        changed: v.changed,
        el: hhair([glyph(ic, TEXT, secondary(), false), ctrl]).shrink(0),
    }
}

/// Single-line borderless recessed search field with leading search icon and inline clear button.
pub fn field(ui: &mut Ui, id: impl Into<Id>, hint: &str, value: &mut String) -> morf_kit::Response {
    let id = id.into();
    let clear_id = format!("{}-clear", id.as_str());
    let mut cleared = false;
    let empty_before = value.is_empty();
    let clear_btn = (!empty_before).then(|| {
        let b = icon_button(ui, &clear_id, Icon::Close, "Clear search", false);
        if b.changed {
            value.clear();
            cleared = true;
        }
        b.el
    });
    let empty = value.is_empty();
    let opts = EntryOpts {
        bare: true,
        ..EntryOpts::default()
    };
    let r = morf_kit_entry::entry(ui, &kit(), id.as_str(), value, &opts);
    let mut body_layers = vec![r.el.w(Len::Pct(100.0)).h(CONTROL)];
    if empty {
        body_layers.push(
            row![dim(hint.to_owned()).lines(1).min_w(0)]
                .align(Align::Center)
                .pad((TIGHT * 2.0, 0.0))
                .w(Len::Pct(100.0))
                .h(CONTROL)
                .pass_through(),
        );
    }
    let search_icon = glyph(
        Icon::Search,
        TEXT,
        if empty { secondary() } else { ink() },
        false,
    );
    let mut parts = vec![search_icon, stack(body_layers).grow(1.0).min_w(0)];
    if !empty && let Some(btn) = clear_btn {
        parts.push(btn);
    }
    let focused = ui.focused(id.as_str());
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
        changed: r.changed || cleared,
        submitted: r.submitted,
        el: focus_ring(el, focused),
    }
}

/// Bare single-line text entry backed by `morf_kit_entry::entry`.
pub fn entry(ui: &mut Ui, id: impl Into<Id>, hint: &str, value: &mut String) -> morf_kit::Response {
    let id = id.into();
    let opts = EntryOpts {
        placeholder: hint.to_owned(),
        ..EntryOpts::default()
    };
    morf_kit_entry::entry(ui, &kit(), id.as_str(), value, &opts)
}

/// Selects `anchor..caret` (byte offsets) in entry `id`.
pub fn entry_select(ui: &mut Ui, id: &str, anchor: usize, caret: usize) {
    let st = ui.local::<EntryState>(id);
    (st.anchor, st.caret) = (anchor, caret);
}

/// Compact horizontal level bar meter in neutral accent on recessed well.
#[must_use]
pub fn bar_meter(_ui: &mut Ui, id: impl Into<Id>, level: f32, width: f32, height: f32) -> El {
    let pal = palette(LookSet::Kontra);
    let norm = level.clamp(0.0, 1.0);
    span(0.0, norm, if norm > 0.99 { pal.danger } else { pal.accent })
        .size(width, height)
        .shrink(0)
        .id(id)
}

/// Per-slot CPU load meter bar (`cpu_us` against a 500 µs budget).
#[must_use]
pub fn cpu_bar(_ui: &mut Ui, id: impl Into<Id>, cpu_us: f32) -> El {
    let pal = palette(LookSet::Kontra);
    let frac = (cpu_us / 500.0).clamp(0.0, 1.0);
    let hot = cpu_us >= 250.0;
    let bar = span(0.0, frac, if hot { pal.warning } else { pal.accent })
        .size(CONTROL * 3.0, TIGHT * 2.0)
        .shrink(0)
        .id(id);
    let readout = if hot {
        mono_warn_cap(format!("{cpu_us:.1} µs"))
    } else {
        mono_dim(format!("{cpu_us:.1} µs"))
    };
    htight([bar, readout.lines(1).shrink(0)]).tip(format!(
        "Script slot CPU: {cpu_us:.1} µs/block (500 µs budget)"
    ))
}

/// Full 2D HSV colour picker backed by `morf_kit_entry::color_picker`, paired
/// with a preview swatch and `#rrggbb` hex field.
pub fn color_picker(ui: &mut Ui, id: &str, color: &mut Color) -> Response<bool> {
    let hsv_id = format!("{id}-hsv");
    let hex_id = format!("{id}-hex");
    let hex_focused = ui.focused(hex_id.as_str());
    let cached_hex = ui.local::<Option<String>>(id).clone();

    let run_hex = |ui: &mut Ui, color: &mut Color, initial: String| {
        let mut hex_text = initial;
        let resp = entry(ui, &hex_id, "#rrggbb", &mut hex_text);
        let mut edited = false;
        if resp.changed
            && let Some(parsed) = parse_hex(&hex_text)
        {
            *color = parsed;
            edited = true;
        }
        *ui.local::<Option<String>>(id) = ui.focused(hex_id.as_str()).then_some(hex_text);
        (resp, edited)
    };
    let (picker_el, hex_resp, changed) = if hex_focused {
        let (hex_resp, hex_changed) = run_hex(ui, color, cached_hex.unwrap_or_else(|| hex(*color)));
        let (picker_el, hsv_changed) = morf_kit_entry::color_picker(ui, &kit(), &hsv_id, color);
        (picker_el, hex_resp, hex_changed || hsv_changed)
    } else {
        let (picker_el, hsv_changed) = morf_kit_entry::color_picker(ui, &kit(), &hsv_id, color);
        let (hex_resp, hex_changed) = run_hex(ui, color, hex(*color));
        (picker_el, hex_resp, hsv_changed || hex_changed)
    };

    let w = CONTROL * 8.0;
    let preview = swatch(&kit(), *color).shrink(0);
    let foot = hstrip([preview, hex_resp.el.h(CONTROL).grow(1.0).min_w(0)]).w(w);
    Response {
        changed,
        el: vgroup([picker_el, foot]).w(w).id(format!("{id}-picker")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn has_id(el: &El, target: &str) -> bool {
        el.id.is_some_and(|id| id.as_str() == target)
            || el.children.iter().any(|c| has_id(c, target))
    }

    #[test]
    fn color_picker_avoids_anchor_collision_and_syncs_hex_same_frame() {
        let mut ui = crate::ui();
        let mut color = Color::from_rgba8(0, 128, 255, 255);
        let r1 = color_picker(&mut ui, "theme-accent", &mut color);
        assert!(
            !has_id(&r1.el, "theme-accent"),
            "color_picker must not stamp bare anchor id inside popover"
        );
        assert!(
            has_id(&r1.el, "theme-accent-hsv"),
            "color_picker must namespace kit picker under {{id}}-hsv"
        );
        ui.frame(
            r1.el,
            Some(Size::new(260.0, 220.0)),
            Input::default(),
            1.0 / 60.0,
        )
        .unwrap();

        ui.focus("theme-accent-hex");
        let tree = color_picker(&mut ui, "theme-accent", &mut color).el;
        let mut type_hex = Input::default();
        type_hex.keys.push(KeyPress {
            key: Key::Char('a'),
            mods: Mods {
                ctrl: true,
                ..Mods::default()
            },
        });
        type_hex.text = "#00ff00".to_owned();
        ui.frame(tree, Some(Size::new(260.0, 220.0)), type_hex, 1.0 / 60.0)
            .unwrap();

        let r2 = color_picker(&mut ui, "theme-accent", &mut color);
        assert!(r2.changed, "hex edit must report changed on the same frame");
        assert_eq!(color.to_srgb_rgba8(), [0, 255, 0, 255]);
        ui.blur();
        let mut check = color;
        let r3 = color_picker(&mut ui, "theme-accent", &mut check);
        assert!(!r3.changed);
        assert_eq!(check.to_srgb_rgba8(), [0, 255, 0, 255]);
    }
}
