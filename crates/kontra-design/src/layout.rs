//! Layout chrome, rules, section headers, sheets, code views, and a11y
//! helpers built purely from MORF 2 layout primitives and KONTRA tokens.

use morf::prelude::*;
use morf_kit::container;

use crate::icons::{Icon, glyph};
use crate::tokens::{
    CONTROL, HAIR, HEADING, INSET, LookSet, NOTCH, RADIUS_NONE, SMALL, SPACE, TEXT, TIGHT,
    WEIGHT_SEMIBOLD, banner_wash_gradient, card_fallback_gradient, card_scrim_gradient, hairline,
    ink, kit, palette, raised, secondary, warning,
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

/// Horizontal hairline separator.
#[must_use]
pub fn rule() -> El {
    morf_kit::rule(&kit())
}

/// Vertical hairline separator: stretches cleanly across a row (including
/// inside `.scroll()`) without inflating height, and vertically centers when
/// given an explicit `.h(...)` inside an `Align::Center` strip.
#[must_use]
pub fn vrule() -> El {
    col([]).w(HAIR).fill(hairline()).shrink(0)
}

/// Small uppercase section caption label.
#[must_use]
pub fn section(label: impl Into<String>) -> El {
    caption(label.into().to_uppercase())
        .text_size(SMALL - HAIR)
        .axes(&[("wght", WEIGHT_SEMIBOLD)])
        .fill(secondary())
        .lines(1)
        .min_w(0)
        .shrink(0)
}

/// A horizontal control strip (used in headers, toolbars, and rack rows).
#[must_use]
pub fn strip(items: Vec<El>) -> El {
    row(items)
        .gap(SPACE)
        .align(Align::Center)
        .pad((SPACE, TIGHT))
        .shrink(0)
}

/// Compact tokenised badge / chip (flat, borderless).
#[must_use]
pub fn badge(label: impl Into<String>, tone: Fill) -> El {
    row([caption(label).text_size(SMALL).fill(tone).lines(1)])
        .pad((TIGHT, NOTCH))
        .fill(raised())
        .radius(RADIUS_NONE)
        .shrink(0)
}

/// Empty-state message block.
#[must_use]
pub fn empty_state(headline: impl Into<String>, detail: impl Into<String>) -> El {
    col([
        body(headline)
            .text_size(HEADING)
            .axes(&[("wght", WEIGHT_SEMIBOLD)])
            .fill(ink()),
        caption(detail).text_size(SMALL).fill(secondary()),
    ])
    .gap(TIGHT)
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

/// Modal sheet card with uppercase section title, close button, and body
/// (the caller wraps it in the modal scrim). `changed` is true when the user
/// clicks outside the sheet, clicks Close, or presses Escape.
pub fn sheet(ui: &mut Ui, id: &str, title_text: &str, content: El) -> Response<bool> {
    let close_id = format!("{id}-close");
    let close_hit = activated(ui, &close_id);
    let close_hovered = ui.hovered(&close_id);
    let dismissed = ui.dismissed(&[id]) || close_hit;

    let t = kit();
    let close_btn = stack([glyph(
        Icon::Close,
        TEXT + TIGHT,
        if close_hovered { ink() } else { secondary() },
    )
    .centered()])
    .size(CONTROL, CONTROL)
    .when(close_hovered, |e| e.fill(raised()))
    .cursor(Cursor::Pointer)
    .focusable()
    .a11y(a11y_button("Close"))
    .tip("Close")
    .id(close_id);

    let header = row([section(title_text), spacer(), close_btn])
        .align(Align::Center)
        .align_self(Align::Stretch)
        .shrink(0);

    let card = container::popover(&t, [header, rule(), content.grow(1.0).min_h(0)])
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
        rows.push(
            body("No script source loaded for this slot.".to_owned())
                .text_size(SMALL)
                .fill(secondary())
                .pad(SPACE),
        );
    } else {
        for (idx, line) in source.lines().enumerate() {
            let line_no = u32::try_from(idx + 1).unwrap_or(u32::MAX);
            let diag = diagnostics.iter().find(|(ln, _)| *ln == line_no);
            let mut cells = vec![
                caption(format!("{line_no:>4}"))
                    .text_size(SMALL)
                    .fill(secondary())
                    .w(TEXT * 3.0)
                    .shrink(0),
                body(line.to_owned())
                    .text_size(SMALL)
                    .fill(ink())
                    .lines(1)
                    .min_w(0)
                    .grow(1.0),
            ];
            if let Some((_, msg)) = diag {
                cells.push(
                    caption(msg.clone())
                        .text_size(SMALL)
                        .fill(warning())
                        .lines(1)
                        .shrink(0),
                );
            }
            let r = row(cells)
                .gap(SPACE)
                .align(Align::Center)
                .pad((TIGHT, HAIR))
                .align_self(Align::Stretch)
                .when(diag.is_some(), |e| e.fill(Fill::from(pal.code_error_bg)));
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
/// MORF's native `nudge` transform (zero wrapper node; supports negative coordinates).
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

/// Pointer position relative to `id`'s top-left corner from the previous frame,
/// if both the pointer and element rect are known.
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
