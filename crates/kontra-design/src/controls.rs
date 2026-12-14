//! KONTRA control variants and composites matching pre-MORF-2 KONTRA geometry:
//! flat borderless studio chrome, VLC-style master wedge, two-triangle panner,
//! K-knob, hairline-track tick sliders, and integrated stereo dB meter-fader.

use std::ops::RangeInclusive;

use morf::prelude::*;
use morf_kit::{Tone, Value};
use morf_kit_controls::KnobStyle;
use morf_kit_entry::{EntryOpts, EntryState};

use crate::icons::{Icon, glyph};
use crate::layout::{Response, a11y_button, a11y_role, activated, place_at, pointer_local};
use crate::tokens::{
    CONTROL, HAIR, LookSet, MIXER_FX_KNOB_SIZE, NOTCH, RADIUS_NONE, RADIUS_SMALL, SMALL, SPACE,
    TEXT, TIGHT, WEIGHT_SEMIBOLD, accent, color_to_hsv, edges, fade, hairline, hex, hsv_hue_bar,
    hsv_sv_square, hsv_to_srgb, ink, kit, kit_for_nudge, lift, on_color, palette, parse_hex,
    raised, secondary, slider_lit_color, slider_thumb_color, srgb, warning, well,
};

/// Top of KONTRA's wedge fader scale (+6 dB).
pub const WEDGE_TOP_DB: f64 = 6.0;
/// Floor of KONTRA's wedge fader scale (−60 dB, silence).
pub const WEDGE_FLOOR_DB: f64 = -60.0;

/// Normalised wedge position `0..=1` for `db` (0 dB sits at 0.5, matching
/// KONTRA's historical double-slope taper).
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

/// Converts a linear audio peak into a normalised 0..=1 meter level over
/// `[WEDGE_FLOOR_DB, 0 dB]`.
#[must_use]
pub fn peak_norm(linear: f32) -> f32 {
    if linear <= 1e-6 {
        return 0.0;
    }
    let db = morf_kit_data::db(linear);
    ((db - WEDGE_FLOOR_DB as f32) / (-WEDGE_FLOOR_DB as f32)).clamp(0.0, 1.0)
}

/// Standard KONTRA flat borderless action button: a caption as wide as its label,
/// raised when `on`, hover/press lifts, 1 px focus ring only on `focus_visible`.
pub fn button(ui: &mut Ui, id: impl Into<Id>, label: &str, on: bool) -> Response<bool> {
    let id = id.into();
    let changed = activated(ui, id.as_str());
    let hovered = ui.hovered(id.as_str());
    let pressed = ui.active(id.as_str());
    let el = row([body(label.to_owned())
        .text_size(TEXT)
        .fill(if on || hovered { ink() } else { secondary() })
        .lines(1)
        .min_w(0)])
    .align(Align::Center)
    .justify(Justify::Center)
    .pad((SPACE, 0.0))
    .h(CONTROL)
    .when(on, |e| e.fill(raised()))
    .when(!on && pressed, |e| e.fill(lift(2)))
    .when(!on && !pressed && hovered, |e| e.fill(lift(1)))
    .when(ui.focus_visible(id.as_str()), |e| {
        e.stroke(fade(Role::Primary, 0.9), HAIR)
    })
    .focusable()
    .a11y(a11y_button(label))
    .cursor(Cursor::Pointer)
    .shrink(0)
    .id(id);
    Response { changed, el }
}

/// Primary accent-filled button variant (for primary confirmation actions).
pub fn accent_button(ui: &mut Ui, id: impl Into<Id>, label: &str) -> Response<bool> {
    let id = id.into();
    let changed = activated(ui, id.as_str());
    let el = row([caption(label.to_owned())
        .fill(Fill::from(on_color(accent())))
        .lines(1)])
    .align(Align::Center)
    .justify(Justify::Center)
    .pad((SPACE, 0.0))
    .h(CONTROL)
    .fill(Fill::from(accent()))
    .when(ui.focus_visible(id.as_str()), |e| {
        e.stroke(fade(Role::Primary, 0.9), HAIR)
    })
    .focusable()
    .a11y(a11y_button(label))
    .cursor(Cursor::Pointer)
    .shrink(0)
    .id(id);
    Response { changed, el }
}

/// Square `CONTROL × CONTROL` borderless icon button with crisp vector glyph.
pub fn icon_button(
    ui: &mut Ui,
    id: impl Into<Id>,
    ic: Icon,
    name: &str,
    on: bool,
) -> Response<bool> {
    let id = id.into();
    let changed = activated(ui, id.as_str());
    let hovered = ui.hovered(id.as_str());
    let pressed = ui.active(id.as_str());
    let fg = if ic == Icon::Warning {
        Fill::from(warning())
    } else if on || hovered {
        ink()
    } else {
        secondary()
    };
    let mut el = stack([glyph(ic, TEXT + TIGHT, fg).centered()])
        .size(CONTROL, CONTROL)
        .when(on, |e| e.fill(raised()))
        .when(!on && pressed, |e| e.fill(lift(2)))
        .when(!on && !pressed && hovered, |e| e.fill(lift(1)))
        .when(ui.focus_visible(id.as_str()), |e| {
            e.stroke(fade(Role::Primary, 0.9), HAIR)
        })
        .focusable()
        .a11y(a11y_button(name))
        .cursor(Cursor::Pointer)
        .shrink(0);
    if !name.is_empty() {
        el = el.tip(name.to_owned());
    }
    Response {
        changed,
        el: el.id(id),
    }
}

/// View/section tab with a thin 1px active bottom accent indicator bar.
pub fn tab(ui: &mut Ui, id: impl Into<Id>, label: &str, current: bool) -> Response<bool> {
    let id = id.into();
    let changed = activated(ui, id.as_str());
    let hovered = ui.hovered(id.as_str());
    let pressed = ui.active(id.as_str());
    let fg = if current || hovered {
        ink()
    } else {
        secondary()
    };
    let bar = row([])
        .h(HAIR)
        .fill(if current {
            Fill::from(accent())
        } else {
            fade(Role::Ink, 0.0)
        })
        .align_self(Align::Stretch)
        .shrink(0);
    let el = col([
        spacer(),
        body(label.to_owned()).text_size(TEXT).fill(fg).lines(1),
        spacer(),
        bar,
    ])
    .align(Align::Center)
    .h(CONTROL + TIGHT)
    .pad((SPACE, 0.0))
    .when(pressed, |e| e.fill(lift(2)))
    .when(!pressed && hovered && !current, |e| e.fill(lift(1)))
    .when(ui.focus_visible(id.as_str()), |e| {
        e.stroke(fade(Role::Primary, 0.9), HAIR)
    })
    .focusable()
    .a11y(a11y_button(label))
    .cursor(Cursor::Pointer)
    .shrink(0)
    .id(id);
    Response { changed, el }
}

/// Compact borderless labelled latch (Solo/Mute/Bypass, page segments):
/// raised while on, recessed well while off.
pub fn latch(ui: &mut Ui, id: impl Into<Id>, label: &str, name: &str, on: bool) -> Response<bool> {
    let id = id.into();
    let changed = activated(ui, id.as_str());
    let hovered = ui.hovered(id.as_str());
    let pressed = ui.active(id.as_str());
    let el = row([caption(label.to_owned())
        .axes(&[("wght", WEIGHT_SEMIBOLD)])
        .fill(if on || hovered { ink() } else { secondary() })
        .lines(1)])
    .align(Align::Center)
    .justify(Justify::Center)
    .pad((TIGHT * 1.5, 0.0))
    .min_w(CONTROL * 0.8)
    .h(CONTROL * 0.8)
    .fill(if on {
        raised()
    } else if pressed {
        lift(2)
    } else if hovered {
        lift(1)
    } else {
        well()
    })
    .when(ui.focus_visible(id.as_str()), |e| {
        e.stroke(fade(Role::Primary, 0.9), HAIR)
    })
    .focusable()
    .a11y(a11y_role(
        name,
        "switch",
        Some(if on { "on" } else { "off" }.into()),
    ))
    .tip(name.to_owned())
    .cursor(Cursor::Pointer)
    .shrink(0)
    .id(id);
    Response { changed, el }
}

/// A plain `f64` over `range` as a kit [`Value`], read out as `text`.
struct Num<'a> {
    id: String,
    name: &'a str,
    value: &'a mut f64,
    range: RangeInclusive<f64>,
    default: f64,
    text: &'a str,
    changed: bool,
}

impl<'a> Num<'a> {
    fn new(
        id: impl Into<Id>,
        name: &'a str,
        value: &'a mut f64,
        range: RangeInclusive<f64>,
        (default, text): (f64, &'a str),
    ) -> Self {
        Self {
            id: id.into().as_str().to_owned(),
            name,
            value,
            range,
            default,
            text,
            changed: false,
        }
    }

    fn to_norm(&self, v: f64) -> f64 {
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
    fn text(&self) -> String {
        self.text.to_owned()
    }
    fn begin(&mut self) {}
    fn set(&mut self, norm: f64) {
        let (lo, hi) = (*self.range.start(), *self.range.end());
        let next = lo + norm.clamp(0.0, 1.0) * (hi - lo);
        if (next - *self.value).abs() > 1e-12 {
            *self.value = next;
            self.changed = true;
        }
    }
    fn end(&mut self) {}
}

/// A horizontal bar lit from `lo` to `hi` (shares of its width) in `ink`, over the well.
fn span(lo: f32, hi: f32, fill_color: Color) -> El {
    let (lo, hi) = (lo.clamp(0.0, 1.0), hi.clamp(0.0, 1.0));
    let (lo, hi) = (lo.min(hi), lo.max(hi));
    row([
        spacer().basis(0.0).grow(lo),
        spacer().basis(0.0).grow(hi - lo).fill(fill_color),
        spacer().basis(0.0).grow(1.0 - hi),
    ])
    .align(Align::Stretch)
    .fill(well())
    .radius(RADIUS_NONE)
    .pass_through()
}

/// Rotary parameter knob matching pre-MORF-2 `Knob::k()`: closed dark
/// circular disc with subtle 360° hairline rim, active sweep, and crisp radial
/// pointer line.
pub fn knob(
    ui: &mut Ui,
    id: impl Into<Id>,
    (label, readout): (&str, &str),
    value: &mut f64,
    range: RangeInclusive<f64>,
    default: f64,
) -> Response {
    let t = kit();
    let mut v = Num::new(id, label, value, range, (default, readout));
    let el = morf_kit_controls::knob(ui, &t, &mut v)
        .style(KnobStyle {
            arc: Tone::Accent,
            captions: false,
            ..KnobStyle::graphite()
        })
        .el()
        .cursor(Cursor::NsResize)
        .tip(format!("{label}: {readout}"))
        .shrink(0);
    Response {
        changed: v.changed,
        el,
    }
}

/// Compact Studio One-style rotary FX knob with custom category accent sweep,
/// radial pointer, and double-click reset for the Small FX UI.
pub fn fx_knob(
    ui: &mut Ui,
    id: impl Into<Id>,
    (label, readout): (&str, &str),
    value: &mut f64,
    range: RangeInclusive<f64>,
    default: f64,
    accent_color: Color,
) -> Response {
    let mut t = kit();
    t.size.knob = MIXER_FX_KNOB_SIZE;
    t.color.accent = accent_color;
    let mut v = Num::new(id, label, value, range, (default, readout));
    let el = morf_kit_controls::knob(ui, &t, &mut v)
        .style(KnobStyle {
            arc: Tone::Accent,
            captions: false,
            ..KnobStyle::graphite()
        })
        .el()
        .cursor(Cursor::NsResize)
        .tip(format!("{label}: {readout}"))
        .shrink(0);
    Response {
        changed: v.changed,
        el,
    }
}

/// Drives a linear normalized value (`0..=1`) via pointer press/drag, double-click, and arrow keys.
fn drive_linear(
    ui: &mut Ui,
    key: &str,
    t: &mut f64,
    default_t: f64,
    vertical: bool,
    span_px: f32,
) -> bool {
    let before = *t;
    let reset_held = *ui.local::<bool>(format!("{key}-reset-held"));
    if ui.double_click(key) {
        *t = default_t;
        *ui.local::<bool>(format!("{key}-reset-held")) = true;
    } else if !ui.active(key) {
        *ui.local::<bool>(format!("{key}-reset-held")) = false;
    } else if !reset_held
        && (ui.edit(key) == Some(Edit::Begin)
            || (if vertical {
                ui.drag_delta_px(key).y.abs() > 0.0
            } else {
                ui.drag_delta_px(key).x.abs() > 0.0
            }))
        && let Some(local) = pointer_local(ui, key)
    {
        let r = ui.rect(key);
        let len = r
            .map_or(span_px, |r| if vertical { r.h } else { r.w })
            .max(1.0);
        let coord = if vertical { len - local.1 } else { local.0 };
        *t = f64::from((coord / len).clamp(0.0, 1.0));
    }

    if ui.focused(key) {
        let step = 0.05;
        let dir = ui.keys().iter().fold(0i32, |acc, k| match k.key {
            Key::Right | Key::Up => acc + 1,
            Key::Left | Key::Down => acc - 1,
            _ => acc,
        });
        if dir != 0 {
            let next_t = if dir > 0 {
                ((t.div_euclid(step) + 1.0) * step).clamp(0.0, 1.0)
            } else {
                ((*t / step).ceil() - 1.0)
                    .mul_add(step, 0.0)
                    .clamp(0.0, 1.0)
            };
            *t = next_t;
        }
    }
    (*t - before).abs() > 1e-12
}

/// Flat pre-MORF-2 slider (`Pitch`/`Mod` wheels when `h > w`, `Tint` slider when `w >= h`)
/// with thin hairline track, optional bipolar center tick, and crisp rectangular tick thumb.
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
    let id = id.into();
    let key = id.as_str();
    let vertical = h > w;
    let (lo, hi) = (*range.start(), *range.end());
    let span_v = (hi - lo).abs().max(1e-12);
    let mut t = ((*value - lo) / span_v).clamp(0.0, 1.0);
    let default_t = ((default - lo) / span_v).clamp(0.0, 1.0);
    let changed = drive_linear(ui, key, &mut t, default_t, vertical, w.max(h));
    if changed {
        *value = lo + t * (hi - lo);
    }

    let hovered = ui.hovered(key) || ui.active(key);
    let pad = NOTCH;
    let len = (if vertical { h } else { w } - pad * 2.0).max(1.0);
    let mid = if vertical { w } else { h } * 0.5;
    let pos = |u: f32| pad + len * if vertical { 1.0 - u } else { u };
    let from = if (lo + hi).abs() < 1e-9 {
        0.5_f32
    } else {
        0.0_f32
    };
    let t32 = t as f32;
    let lit = slider_lit_color(hovered);
    let thumb = slider_thumb_color();

    let bar = |a: f32, b: f32, half: f32, fill_c: Fill| -> El {
        let (pa, pb) = (pos(a).min(pos(b)), pos(a).max(pos(b)));
        if vertical {
            place_at(
                block((half * 2.0).max(HAIR), (pb - pa).max(HAIR))
                    .fill(fill_c)
                    .pass_through(),
                (mid - half).max(0.0),
                pa.max(0.0),
            )
        } else {
            place_at(
                block((pb - pa).max(HAIR), (half * 2.0).max(HAIR))
                    .fill(fill_c)
                    .pass_through(),
                pa.max(0.0),
                (mid - half).max(0.0),
            )
        }
        .pass_through()
    };

    let mut layers = vec![
        bar(0.0, 1.0, HAIR, lift(3)),
        bar(from.min(t32), from.max(t32), HAIR, Fill::from(lit)),
    ];
    if from > 0.0 {
        let half_tick = 0.5 / len;
        layers.push(bar(0.5 - half_tick, 0.5 + half_tick, TIGHT, lift(4)));
    }
    let p = pos(t32);
    let handle = if vertical {
        place_at(
            block(TIGHT * 2.5, TIGHT).fill(thumb).pass_through(),
            (mid - TIGHT * 1.25).max(0.0),
            (p - NOTCH).max(0.0),
        )
    } else {
        place_at(
            block(TIGHT, TIGHT * 2.5).fill(thumb).pass_through(),
            (p - NOTCH).max(0.0),
            (mid - TIGHT * 1.25).max(0.0),
        )
    }
    .pass_through();
    layers.push(handle);

    let el = stack(layers)
        .w(w)
        .h(h)
        .when(ui.focus_visible(key), |e| {
            e.stroke(fade(Role::Primary, 0.9), HAIR)
        })
        .focusable()
        .cursor(if vertical {
            Cursor::NsResize
        } else {
            Cursor::EwResize
        })
        .a11y(a11y_role(name, "slider", Some(format!("{:.2}", *value))))
        .tip(name.to_owned())
        .shrink(0)
        .id(id);
    Response { changed, el }
}

/// Adapter exposing a dB gain value through KONTRA's wedge taper (`wedge_at`/`wedge_db`) to
/// `morf_kit_controls::wedge`.
struct WedgeVal<'a> {
    id: String,
    name: &'a str,
    value: &'a mut f64,
    changed: bool,
}

impl Value for WedgeVal<'_> {
    fn id(&self) -> String {
        self.id.clone()
    }
    fn name(&self) -> String {
        self.name.to_owned()
    }
    fn norm(&self) -> f64 {
        wedge_at(*self.value)
    }
    fn default_norm(&self) -> f64 {
        wedge_at(0.0)
    }
    fn text(&self) -> String {
        wedge_text(*self.value)
    }
    fn begin(&mut self) {}
    fn set(&mut self, norm: f64) {
        let next = wedge_db(norm.clamp(0.0, 1.0));
        if (next - *self.value).abs() > 1e-12 {
            *self.value = next;
            self.changed = true;
        }
    }
    fn end(&mut self) {}
}

/// Horizontal VLC-style triangular wedge volume control
/// (`WEDGE_FLOOR_DB..=WEDGE_TOP_DB`, 0 dB default at 50% width), backed by `morf_kit_controls::wedge`.
pub fn wedge(
    ui: &mut Ui,
    id: impl Into<Id>,
    name: &str,
    value: &mut f64,
    (w, h): (f32, f32),
) -> Response<bool> {
    let id = id.into();
    let t = kit();
    let mut v = WedgeVal {
        id: id.as_str().to_owned(),
        name,
        value,
        changed: false,
    };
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

/// Classic KONTRA opposing dual-triangle stereo panner (`-1.0..=1.0`, centre `0.0`), backed by
/// `morf_kit_controls::pan_wedges`.
pub fn pan_wedges(ui: &mut Ui, id: impl Into<Id>, value: &mut f64) -> Response {
    let readout = if value.abs() < 0.01 {
        "C".to_owned()
    } else if *value < 0.0 {
        format!("L{:.0}", (-*value * 100.0).round())
    } else {
        format!("R{:.0}", (*value * 100.0).round())
    };
    let t = kit();
    let mut v = Num::new(id, "Pan", value, -1.0..=1.0, (0.0, &readout));
    let el = morf_kit_controls::pan_wedges(ui, &t, &mut v)
        .el()
        .w(TEXT * 3.25)
        .h(CONTROL * 0.75)
        .cursor(Cursor::EwResize)
        .tip(format!("Pan {readout} · double-click to centre"))
        .shrink(0);
    Response {
        changed: v.changed,
        el,
    }
}

/// Integrated vertical channel fader riding directly over calibrated stereo L/R dB gradient bars,
/// backed by `morf_kit_controls::fader_meter`.
#[allow(clippy::too_many_arguments)]
pub fn fader_meter(
    ui: &mut Ui,
    id: impl Into<Id>,
    name: &str,
    readout: &str,
    value: &mut f64,
    range: RangeInclusive<f64>,
    default: f64,
    levels: [f32; 2],
    (w, h): (f32, f32),
) -> Response {
    let t = kit();
    let (lo, hi) = (*range.start(), *range.end());
    let span = (hi - lo).max(1.0);
    let norm_db = |v_db: f64| ((v_db - lo) / span).clamp(0.0, 1.0) as f32;
    let peaks = levels.map(|p| {
        if p <= 1e-4 {
            0.0
        } else {
            norm_db(20.0 * f64::from(p).log10())
        }
    });
    let zero_t = norm_db(0.0);
    let ticks = [-48.0, -24.0, -12.0].map(norm_db);

    let mut v = Num::new(id, name, value, range, (default, readout));
    let el = morf_kit_controls::fader_meter(ui, &t, &mut v, peaks)
        .zero_at(zero_t)
        .ticks(&ticks)
        .el()
        .w(w)
        .h(h)
        .cursor(Cursor::NsResize)
        .tip(format!("{name}: {readout}"))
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
    (ic, label): (Icon, &str),
    value: &mut f64,
    range: RangeInclusive<f64>,
    default: f64,
    readout: &str,
) -> Response {
    let t = kit_for_nudge();
    let mut v = Num::new(id, label, value, range, (default, readout));
    let ctrl = morf_kit_controls::drag_value(ui, &t, &mut v)
        .el()
        .h(CONTROL)
        .w(CONTROL * 2.0)
        .cursor(Cursor::NsResize)
        .tip(label.to_owned());
    let el = row([glyph(ic, TEXT, secondary()), ctrl])
        .gap(HAIR)
        .align(Align::Center)
        .shrink(0);
    Response {
        changed: v.changed,
        el,
    }
}

/// Single-line borderless recessed search field with leading `Icon::Search`,
/// muted `SMALL` placeholder overlay when empty, and inline `{id}-clear` button.
pub fn field(ui: &mut Ui, id: impl Into<Id>, hint: &str, value: &mut String) -> Response {
    let id = id.into();
    let clear_id = format!("{}-clear", id.as_str());
    let mut cleared = false;
    if !value.is_empty() && activated(ui, clear_id.as_str()) {
        value.clear();
        cleared = true;
    }
    let empty = value.is_empty();
    let opts = EntryOpts {
        bare: true,
        ..EntryOpts::default()
    };
    let r = morf_kit_entry::entry(ui, &kit(), id.as_str(), value, &opts);
    let mut body_layers = vec![r.el.w(Len::Pct(100.0)).h(CONTROL)];
    if empty {
        body_layers.push(
            row([caption(hint.to_owned())
                .text_size(SMALL)
                .fill(secondary())
                .lines(1)
                .min_w(0)])
            .align(Align::Center)
            .pad((TIGHT * 2.0, 0.0))
            .w(Len::Pct(100.0))
            .h(CONTROL)
            .pass_through(),
        );
    }
    let search_icon = glyph(Icon::Search, TEXT, if empty { secondary() } else { ink() });
    let mut parts = vec![search_icon, stack(body_layers).grow(1.0).min_w(0)];
    if !empty {
        let hovered = ui.hovered(clear_id.as_str());
        let pressed = ui.active(clear_id.as_str());
        let side = CONTROL - TIGHT;
        parts.push(
            stack([glyph(
                Icon::Close,
                SMALL,
                if hovered { ink() } else { secondary() },
            )
            .centered()])
            .size(side, side)
            .when(pressed, |e| e.fill(lift(2)))
            .when(!pressed && hovered, |e| e.fill(lift(1)))
            .focusable()
            .cursor(Cursor::Pointer)
            .a11y(a11y_button("Clear search"))
            .tip("Clear search")
            .shrink(0)
            .id(clear_id),
        );
    }
    let focused = ui.focused(id.as_str());
    let el = row(parts)
        .align(Align::Center)
        .pad(edges(
            0.0,
            if empty { 0.0 } else { TIGHT * 0.5 },
            0.0,
            SPACE,
        ))
        .h(CONTROL)
        .fill(well())
        .when(focused, |e| e.stroke(fade(Role::Primary, 0.9), HAIR))
        .grow(1.0)
        .min_w(CONTROL * 3.0);
    Response {
        changed: r.changed || cleared,
        el,
    }
}

/// A bare single-line text entry (the kit `entry`): [`field`] without its clear button.
pub fn entry(ui: &mut Ui, id: impl Into<Id>, hint: &str, value: &mut String) -> Response {
    let id = id.into();
    let opts = EntryOpts {
        placeholder: hint.to_owned(),
        ..EntryOpts::default()
    };
    let r = morf_kit_entry::entry(ui, &kit(), id.as_str(), value, &opts);
    Response {
        changed: r.changed,
        el: r.el,
    }
}

/// Selects `anchor..caret` (byte offsets) in the entry `id`.
pub fn entry_select(ui: &mut Ui, id: &str, anchor: usize, caret: usize) {
    let st = ui.local::<EntryState>(id);
    (st.anchor, st.caret) = (anchor, caret);
}

/// Whether the [`field`] (or kit `entry`) `id` was submitted (Enter pressed) on this frame.
#[must_use]
pub fn text_submitted(ui: &mut Ui, id: &str) -> bool {
    ui.local::<EntryState>(id).submitted
}

/// Compact horizontal level bar meter in neutral accent on recessed well
/// (linear `0..=1`, matching pre-MORF-2 `morf::widgets::meter`).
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
    row([
        bar,
        caption(format!("{cpu_us:.1} µs"))
            .text_size(SMALL)
            .fill(if hot {
                Fill::from(warning())
            } else {
                secondary()
            })
            .lines(1)
            .shrink(0),
    ])
    .gap(TIGHT)
    .align(Align::Center)
    .tip(format!(
        "Script slot CPU: {cpu_us:.1} µs/block (500 µs budget)"
    ))
}

/// Compact bipolar modulation depth bar with live activity readout.
#[must_use]
pub fn bipolar_bar(_ui: &mut Ui, id: impl Into<Id>, depth: f32, live_offset: f32) -> El {
    let pal = palette(LookSet::Kontra);
    let pct = (depth.clamp(-1.0, 1.0) * 100.0).round() as i32;
    let live_pct = (live_offset.clamp(-1.0, 1.0) * 100.0).round() as i32;
    let active = live_offset.abs() > 0.005;
    let summary = if active {
        format!("{pct:+}% (live {live_pct:+}%)")
    } else {
        format!("{pct:+}%")
    };
    let norm = ((depth.clamp(-1.0, 1.0) + 1.0) * 0.5).clamp(0.0, 1.0);
    let bar = span(0.5, norm, if active { pal.accent } else { pal.secondary })
        .size(CONTROL * 2.0, TIGHT * 2.0)
        .shrink(0)
        .id(id);
    row([
        bar,
        caption(summary)
            .text_size(SMALL)
            .fill(secondary())
            .lines(1)
            .shrink(0),
    ])
    .gap(TIGHT)
    .align(Align::Center)
    .pad(edges(NOTCH, TIGHT, NOTCH, TIGHT))
    .stroke(hairline(), HAIR)
    .shrink(0)
}

#[derive(Clone, Default)]
struct PickerState {
    hsv: Option<([f32; 3], [u8; 4])>,
    hex_buf: Option<String>,
}

/// Full 2D HSV colour picker (saturation/value square, rainbow hue bar,
/// preview swatch, and `#rrggbb` hex field), matching pre-MORF-2 `color_picker`.
pub fn color_picker(ui: &mut Ui, id: &str, color: &mut Color) -> Response<bool> {
    let sv_id = format!("{id}-sv");
    let hue_id = format!("{id}-hue");
    let hex_id = format!("{id}-hex");

    let cur_rgba = color.to_srgb_rgba8();
    let mut hsv = {
        let st = ui.local::<PickerState>(id);
        match st.hsv {
            Some((saved, was)) if was == cur_rgba => saved,
            _ => color_to_hsv(*color),
        }
    };
    let before = hsv;

    // 2D SV square drag
    if ui.active(sv_id.as_str())
        && let (Some(local), Some(r)) = (pointer_local(ui, &sv_id), ui.rect(sv_id.as_str()))
        && r.w > 0.0
        && r.h > 0.0
    {
        hsv[1] = (local.0 / r.w).clamp(0.0, 1.0);
        hsv[2] = (1.0 - local.1 / r.h).clamp(0.0, 1.0);
    }

    // Hue bar drag + arrow key step
    if ui.active(hue_id.as_str())
        && let (Some(local), Some(r)) = (pointer_local(ui, &hue_id), ui.rect(hue_id.as_str()))
        && r.w > 0.0
    {
        hsv[0] = ((local.0 / r.w).clamp(0.0, 1.0)) * 360.0;
    }
    if ui.focused(hue_id.as_str()) {
        let dir = ui.keys().iter().fold(0i32, |acc, k| match k.key {
            Key::Right | Key::Up => acc + 1,
            Key::Left | Key::Down => acc - 1,
            _ => acc,
        });
        if dir != 0 {
            hsv[0] = (hsv[0] + dir as f32 * 5.0).clamp(0.0, 360.0);
        }
    }

    let mut changed = (hsv[0] - before[0]).abs() > 1e-4
        || (hsv[1] - before[1]).abs() > 1e-4
        || (hsv[2] - before[2]).abs() > 1e-4;
    if changed {
        let [r, g, b] = hsv_to_srgb(hsv);
        *color = srgb(r, g, b);
    }

    let hex_focused = ui.focused(hex_id.as_str());
    let mut hex_text = {
        let st = ui.local::<PickerState>(id);
        match &st.hex_buf {
            Some(buf) if hex_focused => buf.clone(),
            _ => hex(*color),
        }
    };
    let hex_resp = entry(ui, &hex_id, "#rrggbb", &mut hex_text);
    if hex_resp.changed
        && let Some(parsed) = parse_hex(&hex_text)
    {
        *color = parsed;
        hsv = color_to_hsv(parsed);
        changed = true;
    }

    let still_focused = ui.focused(hex_id.as_str());
    {
        let st = ui.local::<PickerState>(id);
        st.hsv = Some((hsv, color.to_srgb_rgba8()));
        st.hex_buf = still_focused.then_some(hex_text);
    }

    let w = CONTROL * 8.0;
    let sh = w * 0.7;
    let bar_h = CONTROL * 0.75;
    let swatch_side = CONTROL;

    let sv_el = stack([hsv_sv_square(hsv[0], hsv[1], hsv[2])
        .size(w, sh)
        .pass_through()])
    .size(w, sh)
    .cursor(Cursor::Crosshair)
    .focusable()
    .a11y(a11y_role("Saturation and brightness", "slider", None))
    .id(sv_id);

    let hue_el = stack([hsv_hue_bar(hsv[0]).size(w, bar_h).pass_through()])
        .size(w, bar_h)
        .cursor(Cursor::EwResize)
        .focusable()
        .a11y(a11y_role("Hue", "slider", Some(format!("{:.0}°", hsv[0]))))
        .id(hue_id);

    let swatch = block(swatch_side, swatch_side)
        .radius(RADIUS_SMALL)
        .fill(*color)
        .stroke(fade(Role::Ink, 0.3), HAIR)
        .shrink(0);

    let foot = row([swatch, hex_resp.el.h(swatch_side).grow(1.0).min_w(0)])
        .gap(SPACE)
        .align(Align::Center)
        .w(w);

    Response {
        changed,
        el: col([sv_el, hue_el, foot])
            .gap(SPACE)
            .w(w)
            .id(format!("{id}-picker")),
    }
}

/// OKLCH lightness/chroma/hue sliders for editing a theme colour token.
pub fn oklch_sliders(ui: &mut Ui, id: &str, color: &mut Color) -> Response<bool> {
    color_picker(ui, id, color)
}
