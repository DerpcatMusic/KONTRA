//! Layout chrome, typography, tonal planes, containers, sheets, and a11y
//! helpers built purely from MORF 2 kit primitives and KONTRA tokens.

use morf::prelude::*;
use morf_kit::{Emphasis, Face, Role, Skin, Tone, Type, container, ink_text, label, panel};

use crate::controls::icon_button;
use crate::icons::Icon;
use crate::tokens::{
    CONTROL, HAIR, HEADING, INSET, LookSet, NOTCH, RADIUS_NONE, SMALL, SPACE, TEXT, TIGHT,
    WEIGHT_SEMIBOLD, banner_wash_gradient, card_fallback_gradient, card_scrim_gradient, kit,
    kit_hair, kit_scrim, kit_tight, kit_with_ink, palette, resolve_fill,
};

pub use morf_kit::activated;

/// A composite's element and what the user did with it this frame.
#[derive(Debug)]
pub struct Response<T = bool> {
    pub changed: T,
    pub el: El,
}

impl<T> IntoEl for Response<T> {
    fn into_el(self) -> El {
        self.el
    }
}

/// Body-sized primary-ink text (`TEXT`, `Tone::Ink`).
#[must_use]
pub fn txt(s: impl Into<String>) -> El {
    label(&kit(), s).ty(Type::Label).tone(Tone::Ink).el()
}

/// Caption-sized primary-ink text (`SMALL`, `Tone::Ink`).
#[must_use]
pub fn ink_cap(s: impl Into<String>) -> El {
    label(&kit(), s).ty(Type::Caption).tone(Tone::Ink).el()
}

/// Caption-sized primary-ink tabular monospace readout (`SMALL`, `Face::Mono`, `Tone::Ink`).
#[must_use]
pub fn mono_cap(s: impl Into<String>) -> El {
    label(&kit(), s)
        .ty(Type::Caption)
        .face(Face::Mono)
        .tone(Tone::Ink)
        .el()
}

/// Caption-sized secondary/dim tabular monospace readout (`SMALL`, `Face::Mono`, `Tone::Dim`).
#[must_use]
pub fn mono_dim(s: impl Into<String>) -> El {
    label(&kit(), s)
        .ty(Type::Caption)
        .face(Face::Mono)
        .tone(Tone::Dim)
        .el()
}

/// Caption-sized warning tabular monospace readout (`SMALL`, `Face::Mono`, `Tone::Warning`).
#[must_use]
pub fn mono_warn_cap(s: impl Into<String>) -> El {
    label(&kit(), s)
        .ty(Type::Caption)
        .face(Face::Mono)
        .tone(Tone::Warning)
        .el()
}

/// Root surface for a native OS floating popup dialog (overlay plane, no scrim or outer box).
#[must_use]
pub fn dialog_frame(body: El) -> El {
    let t = kit();
    let inner = container::group(&t, [body])
        .pad(t.space.l)
        .w(Len::Pct(100.0))
        .h(Len::Pct(100.0))
        .min_w(0.0)
        .min_h(0.0)
        .align(Align::Stretch)
        .id("shell.dialog");
    Skin::new(Role::Modal).apply(&t, inner)
}

/// Caption-sized secondary/dim text (`SMALL`, `Tone::Dim`).
#[must_use]
pub fn dim(s: impl Into<String>) -> El {
    label(&kit(), s).ty(Type::Caption).tone(Tone::Dim).el()
}

/// Body-sized secondary/dim text (`TEXT`, `Tone::Dim`).
#[must_use]
pub fn dim_body(s: impl Into<String>) -> El {
    label(&kit(), s).ty(Type::Label).tone(Tone::Dim).el()
}

/// Caption-sized warning text (`SMALL`, `Tone::Warning`).
#[must_use]
pub fn warn_cap(s: impl Into<String>) -> El {
    label(&kit(), s).ty(Type::Caption).tone(Tone::Warning).el()
}

/// Caption-sized accent text (`SMALL`, `Tone::Accent`).
#[must_use]
pub fn accent_cap(s: impl Into<String>) -> El {
    label(&kit(), s).ty(Type::Caption).tone(Tone::Accent).el()
}

/// Text in an explicit colour (data/status/search-hit ink) via `morf_kit::ink_text`.
#[must_use]
pub fn tinted(s: impl Into<String>, ty: Type, color: Color) -> El {
    ink_text(&kit(), s, ty, Face::Body, color)
}

/// Applies KONTRA's emit-time tonal plane (`Role::Canvas` / `Group` / `Inset` / `Control`).
#[must_use]
pub fn on_plane(role: Role, el: El) -> El {
    Skin::new(role).apply(&kit(), el)
}

/// Applies the raised tonal surface (`Emphasis::Tonal`).
#[must_use]
pub fn on_raised(el: El) -> El {
    Skin::control(Emphasis::Tonal).apply(&kit(), el)
}

/// Flat borderless colour strip/block backed by `morf_kit::panel` (zero `.fill()`).
#[must_use]
pub fn color_box(w: impl Into<Len>, h: impl Into<Len>, color: Color) -> El {
    panel(&kit_with_ink(color), Tone::Ink, [])
        .pad(0.0)
        .w(w)
        .h(h)
}

/// Flat borderless tone strip/block backed by `morf_kit::panel`.
#[must_use]
pub fn tone_box(w: impl Into<Len>, h: impl Into<Len>, tone: Tone) -> El {
    panel(&kit(), tone, []).pad(0.0).w(w).h(h)
}

/// Translucent modal scrim backdrop wrapping `content`.
#[must_use]
pub fn scrim_backdrop(content: El) -> El {
    panel(
        &kit_scrim(),
        Tone::Canvas,
        [row![content]
            .center()
            .pad(INSET)
            .w(Len::Pct(100.))
            .h(Len::Pct(100.))],
    )
    .pad(0.0)
    .w(Len::Pct(100.))
    .h(Len::Pct(100.))
}

/// Vertical group spaced by `SPACE` (`morf_kit::container::group`).
#[must_use]
pub fn vgroup(items: impl IntoIterator<Item = El>) -> El {
    container::group(&kit(), items)
}

/// Vertical group spaced by `TIGHT`.
#[must_use]
pub fn vtight(items: impl IntoIterator<Item = El>) -> El {
    container::group(&kit_tight(), items)
}

/// Vertical group spaced by `HAIR`.
#[must_use]
pub fn vhair(items: impl IntoIterator<Item = El>) -> El {
    container::group(&kit_hair(), items)
}

/// Non-wrapping horizontal strip spaced by `SPACE`.
#[must_use]
pub fn hstrip(items: impl IntoIterator<Item = El>) -> El {
    container::strip_nowrap(&kit(), items)
}

/// Non-wrapping horizontal strip spaced by `TIGHT`.
#[must_use]
pub fn htight(items: impl IntoIterator<Item = El>) -> El {
    container::strip_nowrap(&kit_tight(), items)
}

/// Non-wrapping horizontal strip spaced by `HAIR`.
#[must_use]
pub fn hhair(items: impl IntoIterator<Item = El>) -> El {
    container::strip_nowrap(&kit_hair(), items)
}

/// Wrapping horizontal strip spaced by `TIGHT`.
#[must_use]
pub fn htight_wrap(items: impl IntoIterator<Item = El>) -> El {
    container::strip(&kit_tight(), items)
}

/// Horizontal hairline separator.
#[must_use]
pub fn rule() -> El {
    morf_kit::rule(&kit())
}

/// Vertical hairline separator.
#[must_use]
pub fn vrule() -> El {
    panel(&kit(), Tone::Hairline, []).pad(0.0).w(HAIR).shrink(0)
}

/// Small sentence-case section caption label.
#[must_use]
pub fn section(label_text: impl Into<String>) -> El {
    label(&kit(), label_text)
        .ty(Type::Caption)
        .tone(Tone::Dim)
        .weight(WEIGHT_SEMIBOLD)
        .el()
        .text_size(SMALL - HAIR)
        .lines(1)
        .min_w(0)
        .shrink(0)
}

/// A horizontal control strip (used in headers, toolbars, and rack rows).
#[must_use]
pub fn strip(items: Vec<El>) -> El {
    hstrip(items).pad((SPACE, TIGHT)).shrink(0)
}

/// Compact tokenised badge / chip (flat, borderless).
#[must_use]
pub fn badge(text: impl Into<String>, tone: Fill) -> El {
    on_raised(
        row![tinted(text, Type::Caption, resolve_fill(&tone)).lines(1)]
            .pad((TIGHT, NOTCH))
            .radius(RADIUS_NONE),
    )
    .shrink(0)
}

/// Empty-state message block.
#[must_use]
pub fn empty_state(headline: impl Into<String>, detail: impl Into<String>) -> El {
    vtight([
        label(&kit(), headline)
            .ty(Type::Body)
            .tone(Tone::Ink)
            .weight(WEIGHT_SEMIBOLD)
            .el()
            .text_size(HEADING),
        dim(detail),
    ])
    .align(Align::Center)
    .justify(Justify::Center)
    .pad(INSET)
    .grow(1.0)
    .align_self(Align::Stretch)
}

/// Applies KONTRA's keyboard focus ring using a zero-blur inset spread shadow
/// so it never overwrites `.stroke()`, shifts layout, or clips inside scroll
/// viewports and zero-gap sibling rows.
#[must_use]
pub fn focus_ring(el: El, visible: bool) -> El {
    if !visible {
        return el;
    }
    let t = kit();
    el.inset_shadow(
        0.0,
        0.0,
        0.0,
        t.chrome.focus_width,
        t.tone(t.chrome.focus_ring),
    )
}

/// Smooth 135° dark moody fallback gradient for a library card without artwork.
#[must_use]
pub fn card_fallback(name: &str) -> El {
    block(Len::Fill, Len::Fill).fill_gradient(card_fallback_gradient(name))
}

/// Smooth 180° vertical dark scrim gradient rising from a library card's foot.
#[must_use]
pub fn card_scrim(foot: f32) -> El {
    block(Len::Fill, Len::Fill).fill_gradient(card_scrim_gradient(foot))
}

/// Smooth 90° horizontal fade-out wash over a part header's library banner artwork.
#[must_use]
pub fn banner_wash() -> El {
    block(Len::Fill, Len::Fill).fill_gradient(banner_wash_gradient())
}

/// Modal sheet card with section title, close button, and body.
pub fn sheet(ui: &mut Ui, id: &str, title_text: &str, content: El) -> Response<bool> {
    let close_btn = icon_button(ui, format!("{id}-close"), Icon::Close, "Close", false);
    let dismissed = ui.dismissed(&[id]) || close_btn.changed;
    let header = row![section(title_text), spacer(), close_btn.el]
        .align(Align::Center)
        .align_self(Align::Stretch)
        .shrink(0);
    let card = container::popover(&kit(), [header, rule(), content.grow(1.0).min_h(0)])
        .pad(INSET * 1.5)
        .w(TEXT * 36.0)
        .max_w(CONTROL * 26.0)
        .max_h(CONTROL * 24.0)
        .clip()
        .id(id);
    Response {
        changed: dismissed,
        el: card,
    }
}

/// Line-numbered scrollable script view with inline diagnostics.
#[must_use]
pub fn code_view(id: &str, source: &str, diagnostics: &[(u32, String)]) -> El {
    let pal = palette(LookSet::Kontra);
    let mut rows = Vec::new();
    if source.is_empty() {
        rows.push(dim("No script source loaded for this slot.").pad(SPACE));
    } else {
        for (idx, line) in source.lines().enumerate() {
            let line_no = u32::try_from(idx + 1).unwrap_or(u32::MAX);
            let diag = diagnostics.iter().find(|(ln, _)| *ln == line_no);
            let mut cells = vec![
                mono_dim(format!("{line_no:>4}")).w(TEXT * 3.0).shrink(0),
                mono_cap(line.to_owned()).lines(1).min_w(0).grow(1.0),
            ];
            if let Some((_, msg)) = diag {
                cells.push(warn_cap(msg.clone()).lines(1).shrink(0));
            }
            let r = hstrip(cells).pad((TIGHT, HAIR)).align_self(Align::Stretch);
            let r = if diag.is_some() {
                panel(&kit_with_ink(pal.code_error_bg), Tone::Ink, [r])
                    .pad(0.0)
                    .align_self(Align::Stretch)
            } else {
                r
            };
            rows.push(r);
        }
    }
    container::well(&kit(), rows)
        .align_self(Align::Stretch)
        .grow(1.0)
        .min_h(CONTROL * 4.0)
        .scroll()
        .id(id)
}

/// Places `el` at `(x, y)` from its parent stack's top-left corner using
/// MORF's native `nudge` transform.
#[must_use]
pub fn place_at(el: El, x: f32, y: f32) -> El {
    if x == 0.0 && y == 0.0 {
        return el;
    }
    el.nudge(x, y)
}

/// Builds a standard button [`A11y`] descriptor.
#[must_use]
pub fn a11y_button(name: impl Into<String>) -> A11y {
    A11y::new(name, "button")
}

/// Builds a named [`A11y`] descriptor with an explicit role and optional value.
#[must_use]
pub fn a11y_role(name: impl Into<String>, role: &str, value: Option<String>) -> A11y {
    let mut a = A11y::new(name, role);
    a.value = value;
    a
}

/// Pointer position relative to `id`'s top-left corner from the previous frame.
#[must_use]
pub fn pointer_local(ui: &Ui, id: &str) -> Option<(f32, f32)> {
    let p = ui.local_pos(id)?;
    Some((p.x, p.y))
}

#[cfg(test)]
mod tests {
    use super::place_at;
    use morf::prelude::*;

    #[test]
    fn place_at_supports_negative_coordinates_via_nudge() {
        let mut ui = crate::ui();
        let tree = stack([
            place_at(block(20.0, 10.0).id("neg"), -12.0, -5.0),
            place_at(block(30.0, 15.0).id("pos"), 14.0, 7.0),
        ])
        .w(100.0)
        .h(100.0);
        ui.frame(
            tree,
            Some(Size::new(100.0, 100.0)),
            Input::default(),
            1.0 / 60.0,
        )
        .unwrap();
        let neg = ui.rect("neg").expect("neg rect");
        assert!((neg.x - (-12.0)).abs() < 1e-3, "neg.x={}", neg.x);
        assert!((neg.y - (-5.0)).abs() < 1e-3, "neg.y={}", neg.y);
        assert!((neg.w - 20.0).abs() < 1e-3);
        assert!((neg.h - 10.0).abs() < 1e-3);
        let pos = ui.rect("pos").expect("pos rect");
        assert!((pos.x - 14.0).abs() < 1e-3, "pos.x={}", pos.x);
        assert!((pos.y - 7.0).abs() < 1e-3, "pos.y={}", pos.y);
    }

    #[test]
    fn activated_guards_mods_and_focus_ring_preserves_stroke() {
        let mut ui = crate::ui();
        let make = || {
            let b = super::focus_ring(
                block(24.0, 24.0)
                    .stroke(crate::tokens::hairline(), crate::tokens::HAIR)
                    .focusable()
                    .id("btn"),
                true,
            );
            assert!(b.style.extra.as_ref().is_some_and(|e| e.stroke.is_some()));
            assert!(b.style.extra.as_ref().is_some_and(|e| e.shadows.is_some()));
            b
        };
        ui.frame(
            make(),
            Some(Size::new(40.0, 40.0)),
            Input::default(),
            1.0 / 60.0,
        )
        .unwrap();
        ui.focus("btn");
        let mut ctrl_enter = Input::default();
        ctrl_enter.keys.push(KeyPress {
            key: Key::Enter,
            mods: Mods {
                ctrl: true,
                ..Mods::default()
            },
        });
        ui.frame(make(), Some(Size::new(40.0, 40.0)), ctrl_enter, 1.0 / 60.0)
            .unwrap();
        assert!(
            !super::activated(&ui, "btn"),
            "Ctrl+Enter must not activate a button"
        );
    }
}
