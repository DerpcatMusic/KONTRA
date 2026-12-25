//! Layout chrome, typography, tonal planes, containers, sheets, and a11y
//! helpers built purely from MORF 2 kit primitives and KONTRA tokens.

use morf::prelude::*;
use morf_kit::{
    Emphasis, Face, Ring, Role, Skin, Space, Tone, Type, apply_ring, container, ink_text, label,
    plate,
};

use crate::controls::icon_button;
use crate::icons::Icon;
use crate::tokens::{
    CONTROL, HAIR, INSET, LookSet, SMALL, SPACE, TEXT, TIGHT, WEIGHT_SEMIBOLD,
    card_fallback_gradient, card_scrim_gradient, kit, linear_alpha, palette,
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

/// `el` framed by one quiet line inside its edge: a picked slot or strip, or a box under the pointer.
/// Never around a whole region; its plane already sets that apart.
#[must_use]
pub fn framed(el: El) -> El {
    morf_kit::rim(
        el,
        HAIR,
        crate::tokens::fade(morf::prelude::Role::Ink, 0.18),
    )
}

/// Translucent modal scrim backdrop wrapping `content`.
#[must_use]
pub fn scrim_backdrop(content: El) -> El {
    let g = palette(LookSet::Kontra).ground;
    plate(
        g.with_alpha(linear_alpha(g, 0.6)),
        [row![content]
            .center()
            .pad(INSET)
            .w(Len::Pct(100.))
            .h(Len::Pct(100.))],
    )
    .w(Len::Pct(100.))
    .h(Len::Pct(100.))
}

fn tokens_hair() -> morf_kit::Tokens {
    let mut t = kit();
    t.space = Space::on(HAIR);
    t
}

/// Vertical group spaced by `SPACE` (`morf_kit::container::group`).
#[must_use]
pub fn vgroup(items: impl IntoIterator<Item = El>) -> El {
    container::group(&kit(), items)
}

/// Vertical group spaced by `TIGHT` (`morf_kit::container::block_of`).
#[must_use]
pub fn vtight(items: impl IntoIterator<Item = El>) -> El {
    container::block_of(&kit(), items).align(Align::Stretch)
}

/// Vertical group spaced by `HAIR`.
#[must_use]
pub fn vhair(items: impl IntoIterator<Item = El>) -> El {
    container::group(&tokens_hair(), items)
}

/// Non-wrapping horizontal strip spaced by `SPACE`.
#[must_use]
pub fn hstrip(items: impl IntoIterator<Item = El>) -> El {
    container::strip_nowrap(&kit(), items)
}

/// Non-wrapping horizontal strip spaced by `TIGHT` (`morf_kit::container::cells`).
#[must_use]
pub fn htight(items: impl IntoIterator<Item = El>) -> El {
    container::cells(&kit(), items).align(Align::Center)
}

/// Non-wrapping horizontal strip spaced by `HAIR`.
#[must_use]
pub fn hhair(items: impl IntoIterator<Item = El>) -> El {
    container::strip_nowrap(&tokens_hair(), items)
}

/// Horizontal hairline separator.
#[must_use]
pub fn rule() -> El {
    morf_kit::rule(&kit())
}

/// Vertical hairline seam filling the height of the strip it stands in.
#[must_use]
pub fn seam() -> El {
    plate(kit().tone(Tone::Hairline), [])
        .w(HAIR)
        .align_self(Align::Stretch)
        .shrink(0)
}

/// Caption-sized tabular number, right-aligned in the room `widest` takes, so
/// digits line up down a column and never move their neighbours.
#[must_use]
pub fn tally(s: impl Into<String>, widest: &str, tone: Tone) -> El {
    label(&kit(), s)
        .ty(Type::Caption)
        .face(Face::Mono)
        .tone(tone)
        .el()
        .lines(1)
        .reserve(widest)
        .text_align(TextAlign::End)
        .shrink(0)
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

/// Applies KONTRA's keyboard focus ring using a zero-blur inset spread shadow
/// so it never overwrites `.stroke()`, shifts layout, or clips inside scroll
/// viewports and zero-gap sibling rows.
#[must_use]
pub(crate) fn focus_ring(el: El, visible: bool) -> El {
    if !visible {
        return el;
    }
    apply_ring(el, &kit(), Ring::Inset)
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

/// Pointer position relative to `id`'s top-left corner.
#[must_use]
pub fn pointer_local(ui: &Ui, id: &str) -> Option<(f32, f32)> {
    let p = ui.local_pos(id)?;
    Some((p.x, p.y))
}

#[cfg(test)]
mod tests {
    use super::*;
    use morf::raw::Focus as _;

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
        let hair_color = Fill::from(palette(LookSet::Kontra).hairline);
        let make = || {
            let b = super::focus_ring(
                block(24.0, 24.0)
                    .stroke(hair_color.clone(), HAIR)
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
