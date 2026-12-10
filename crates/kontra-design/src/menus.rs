//! List rows, hierarchy tree rows, anchored popovers, and borderless dropdown menus
//! built on MORF 2's native `Pin` anchoring and `Ui::dismissed`.

use morf::prelude::*;

use crate::controls::latch;
use crate::icons::{Icon, glyph};
use crate::layout::{Response, a11y_button, activated};
use crate::tokens::{
    CONTROL, HAIR, INSET, MARK, NOTCH, SMALL, SPACE, TEXT, TIGHT, WEIGHT_SEMIBOLD, edges, fade,
    hairline, ink, lift, raised, secondary, surface,
};

/// One item in a sectioned popup menu.
#[derive(Clone, Debug)]
pub struct MenuRow<'a> {
    pub label: &'a str,
    pub detail: Option<&'a str>,
    pub checked: bool,
    pub disabled: bool,
}

impl<'a> MenuRow<'a> {
    #[must_use]
    pub const fn new(label: &'a str) -> Self {
        Self {
            label,
            detail: None,
            checked: false,
            disabled: false,
        }
    }
}

/// Clickable list row used in mapping group lists, browser lists, and preset selectors:
/// 2px full-height left vertical colour mark, 12px regular label, optional detail,
/// and `raised()` selected surface matching pre-MORF-2 KONTRA.
#[allow(clippy::too_many_arguments)]
pub fn list_row(
    ui: &mut Ui,
    id: impl Into<Id>,
    (label, detail): (&str, &str),
    dot: Option<Color>,
    selected: bool,
) -> Response<bool> {
    let id = id.into();
    let hovered = ui.hovered(id.as_str());
    let active = ui.active(id.as_str());
    let changed = activated(ui, id.as_str());
    let fg = if selected || hovered {
        ink()
    } else {
        secondary()
    };
    let edge = block(NOTCH, CONTROL)
        .fill(dot.map_or_else(|| fade(Role::Ink, 0.0), Fill::from))
        .shrink(0);
    let mut items = Vec::with_capacity(3);
    items.push(edge);
    items.push(
        body(label.to_owned())
            .text_size(TEXT)
            .fill(fg)
            .lines(1)
            .min_w(0)
            .grow(1.0),
    );
    if !detail.is_empty() {
        items.push(
            caption(detail.to_owned())
                .text_size(SMALL)
                .fill(secondary())
                .lines(1)
                .shrink(0),
        );
    }
    let el = row(items)
        .gap(SPACE)
        .align(Align::Center)
        .pad(edges(0.0, SPACE, 0.0, 0.0))
        .h(CONTROL)
        .w(Len::Pct(100.0))
        .when(selected, |e| e.fill(raised()))
        .when(!selected && active, |e| e.fill(lift(2)))
        .when(!selected && !active && hovered, |e| e.fill(lift(1)))
        .when(ui.focus_visible(id.as_str()), |e| {
            e.stroke(fade(Role::Primary, 0.9), HAIR)
        })
        .focusable()
        .cursor(Cursor::Pointer)
        .a11y(a11y_button(label))
        .tip(label.to_owned())
        .id(id);
    Response { changed, el }
}

fn menu_item(
    ui: &mut Ui,
    id: String,
    label: &str,
    selected: bool,
    centered: bool,
) -> Response<bool> {
    let hovered = ui.hovered(id.as_str());
    let active = ui.active(id.as_str());
    let changed = activated(ui, id.as_str());
    let fg = if selected || hovered {
        ink()
    } else {
        secondary()
    };
    let face = row([body(label.to_owned())
        .text_size(TEXT)
        .fill(fg)
        .lines(1)
        .min_w(0)])
    .align(Align::Center)
    .h(CONTROL)
    .when(centered, |e| e.justify(Justify::Center))
    .when(!centered, |e| {
        e.pad(edges(0.0, SPACE, 0.0, SPACE)).w(Len::Pct(100.0))
    })
    .when(selected, |e| e.fill(raised()))
    .when(!selected && active, |e| e.fill(lift(2)))
    .when(!selected && !active && hovered, |e| e.fill(lift(1)))
    .when(ui.focus_visible(id.as_str()), |e| {
        e.stroke(fade(Role::Primary, 0.9), HAIR)
    })
    .focusable()
    .cursor(Cursor::Pointer)
    .a11y(a11y_button(label))
    .id(id);
    Response { changed, el: face }
}

/// Indented hierarchy row (`Part -> Group -> Zone`) with optional mute/solo
/// latches.
#[allow(clippy::too_many_arguments)]
pub fn tree_row(
    ui: &mut Ui,
    id: &str,
    depth: usize,
    title_text: &str,
    badge_text: &str,
    row_accent: Color,
    selected: bool,
    muted: Option<bool>,
    solo: Option<bool>,
) -> (El, bool, Option<bool>, Option<bool>) {
    let clicked = activated(ui, id);
    let mut mute_out = None;
    let mut solo_out = None;

    let indent = INSET * (depth as f32);
    let pip = block(MARK, TEXT).fill(row_accent).shrink(0);
    let label = body(title_text.to_owned())
        .text_size(SMALL)
        .fill(ink())
        .lines(1)
        .min_w(0)
        .grow(1.0)
        .tip(title_text.to_owned());

    let mut items = vec![pip, label];
    if !badge_text.is_empty() {
        items.push(
            caption(badge_text.to_owned())
                .text_size(SMALL)
                .fill(secondary())
                .lines(1)
                .shrink(0),
        );
    }
    if let Some(m) = muted {
        let r = latch(ui, format!("{id}-m"), "M", "Mute group", m);
        if r.changed {
            mute_out = Some(!m);
        }
        items.push(r.el);
    }
    if let Some(s) = solo {
        let r = latch(ui, format!("{id}-s"), "S", "Solo group", s);
        if r.changed {
            solo_out = Some(!s);
        }
        items.push(r.el);
    }

    let bg = if selected { raised() } else { surface() };
    let el = row(items)
        .gap(TIGHT)
        .align(Align::Center)
        .pad(edges(TIGHT, SPACE, TIGHT, SPACE + indent))
        .radius(NOTCH)
        .fill(bg)
        .align_self(Align::Stretch)
        .min_h(CONTROL)
        .focusable()
        .cursor(Cursor::Pointer)
        .a11y(a11y_button(title_text))
        .id(id);
    (el, clicked, mute_out, solo_out)
}

/// Manages single-open popup menu state, automatically dismissing on outside
/// click or Escape via MORF 2's `Ui::dismissed`.
pub fn toggle_menu(ui: &Ui, open: &mut Option<String>, id: &str, hit: bool) -> bool {
    if hit {
        if open.as_deref() == Some(id) {
            *open = None;
        } else {
            *open = Some(id.to_owned());
        }
    } else if open.as_deref() == Some(id) {
        let popup_id = format!("{id}-popup");
        let list_id = format!("{id}/list");
        let menu_id = format!("{id}-menu");
        if ui.dismissed(&[id, &popup_id, &list_id, &menu_id]) {
            *open = None;
        }
    }
    open.as_deref() == Some(id)
}

/// Anchors `content` as an overlay popover below `anchor` using MORF 2's
/// native `Pin`, giving the popover container `popup_id`.
#[must_use]
fn popup_with_id(_ui: &Ui, anchor: &str, popup_id: String, content: El) -> El {
    col([content])
        .align(Align::Stretch)
        .pad(TIGHT)
        .fill(lift(2))
        .stroke(hairline(), HAIR)
        .pin(Pin::to(anchor).below())
        .id(popup_id)
}

/// Anchors `content` as an overlay popover below `anchor` using MORF 2's
/// native `Pin`.
#[must_use]
pub fn popup(ui: &Ui, anchor: &str, content: El) -> El {
    popup_with_id(ui, anchor, format!("{anchor}-popup"), content)
}

/// Anchors `content` right-aligned below `anchor` (for right-edge controls
/// inside sheets such as colour swatches).
#[must_use]
pub fn popup_end(_ui: &Ui, anchor: &str, content: El) -> El {
    col([content])
        .align(Align::Stretch)
        .pad(TIGHT)
        .fill(lift(2))
        .stroke(hairline(), HAIR)
        .pin(Pin::to(anchor).below().align_end())
        .id(format!("{anchor}-popup"))
}

/// Flat popup menu anchored to `anchor`. Returns the chosen item index.
/// Item IDs are `{anchor}-popup/{idx}` and scroll container is `{anchor}-popup/rows`.
pub fn menu(
    ui: &mut Ui,
    anchor: &str,
    items: &[&str],
    cols: usize,
    selected: Option<usize>,
) -> Response<Option<usize>> {
    menu_with_prefix(
        ui,
        anchor,
        &format!("{anchor}-popup"),
        items,
        cols,
        selected,
    )
}

fn menu_with_prefix(
    ui: &mut Ui,
    anchor: &str,
    prefix: &str,
    items: &[&str],
    cols: usize,
    selected: Option<usize>,
) -> Response<Option<usize>> {
    let mut picked = None;
    let centered = cols > 1;
    let mut rows = Vec::with_capacity(items.len());
    for (idx, &label) in items.iter().enumerate() {
        let r = menu_item(
            ui,
            format!("{prefix}/{idx}"),
            label,
            selected == Some(idx),
            centered,
        );
        if r.changed {
            picked = Some(idx);
        }
        rows.push(r.el);
    }
    let longest = items.iter().map(|i| i.chars().count()).max().unwrap_or(0) as f32;
    let wide = if cols <= 1 {
        (longest * TEXT * 0.6 + SPACE * 2.0).clamp(TEXT * 16.0, TEXT * 32.0)
    } else {
        (longest * TEXT * 0.75 + SPACE * 3.0).max(TEXT * 3.0) * (cols as f32)
    };
    let content = if cols > 1 {
        grid(cols, rows).gap(HAIR)
    } else {
        col(rows).align(Align::Stretch)
    };
    let body = content
        .w(wide)
        .max_h(TEXT * 38.0)
        .scroll()
        .id(format!("{prefix}/rows"));
    Response {
        changed: picked,
        el: popup_with_id(ui, anchor, prefix.to_owned(), body),
    }
}

/// Trigger button + anchored popup menu (borderless at rest; 4-column grid when many short items).
/// Item IDs are `{id}/list/{idx}`.
pub fn dropdown(
    ui: &mut Ui,
    open: &mut Option<String>,
    id: &str,
    face: (Option<Icon>, &str, &str),
    items: &[&str],
    selected: Option<usize>,
) -> Response<Option<usize>> {
    let (trigger, pop, changed) = trigger_menu_parts(ui, open, id, face, (items, selected), false);
    let el = match pop {
        Some(m) => stack([trigger, m]).shrink(0),
        None => trigger,
    };
    Response { changed, el }
}

/// Like [`dropdown`], returning the trigger and any open popup separately so a
/// modal sheet can hoist the popup above its clipped scroll viewport.
pub fn dropdown_floating(
    ui: &mut Ui,
    open: &mut Option<String>,
    id: &str,
    face: (Option<Icon>, &str, &str),
    items: &[&str],
    selected: Option<usize>,
) -> (El, Option<El>, Option<usize>) {
    trigger_menu_parts(ui, open, id, face, (items, selected), false)
}

/// A [`dropdown`] that fills its cell: `label` ellipsizes when the cell is
/// narrow and `tip` (the full text) shows on hover.
pub fn select(
    ui: &mut Ui,
    open: &mut Option<String>,
    id: &str,
    (label, tip): (&str, &str),
    items: &[&str],
    selected: Option<usize>,
) -> Response<Option<usize>> {
    let (trigger, pop, changed) =
        trigger_menu_parts(ui, open, id, (None, label, tip), (items, selected), true);
    let el = match pop {
        Some(m) => stack([trigger, m]).w(Len::Pct(100.0)).min_w(0),
        None => trigger,
    };
    Response { changed, el }
}

fn trigger_menu_parts(
    ui: &mut Ui,
    open: &mut Option<String>,
    id: &str,
    (leading, label, tip): (Option<Icon>, &str, &str),
    (items, selected): (&[&str], Option<usize>),
    fill: bool,
) -> (El, Option<El>, Option<usize>) {
    let hit = activated(ui, id);
    let hovered = ui.hovered(id);
    let active = ui.active(id);
    let is_open = toggle_menu(ui, open, id, hit);
    let tint = if is_open || hovered {
        ink()
    } else {
        secondary()
    };

    let mut cells = Vec::with_capacity(3);
    if let Some(ic) = leading {
        cells.push(glyph(ic, TEXT, tint.clone()));
    }
    if !label.is_empty() {
        let mut lbl = caption(label.to_owned())
            .text_size(SMALL)
            .fill(ink())
            .lines(1)
            .min_w(0);
        if fill {
            lbl = lbl.grow(1.0);
        }
        cells.push(lbl);
    }
    cells.push(glyph(
        if is_open { Icon::Up } else { Icon::Down },
        SMALL * 0.9,
        tint,
    ));

    let trigger = row(cells)
        .gap(TIGHT)
        .align(Align::Center)
        .when(!fill, |e| e.justify(Justify::Center))
        .pad((TIGHT * 1.5, 0.0))
        .h(CONTROL * 0.9)
        .when(active, |e| e.fill(lift(2)))
        .when(!active && (is_open || hovered), |e| e.fill(lift(1)))
        .when(is_open, |e| e.stroke(hairline(), HAIR))
        .when(!is_open && ui.focus_visible(id), |e| {
            e.stroke(fade(Role::Primary, 0.9), HAIR)
        })
        .focusable()
        .cursor(Cursor::Pointer)
        .a11y(a11y_button(tip))
        .when(!is_open, |e| e.tip(tip.to_owned()));
    let trigger = if fill {
        trigger.w(Len::Pct(100.0)).min_w(0)
    } else {
        trigger.shrink(0)
    }
    .id(id);

    let cols = if items.len() > 8 && items.iter().all(|i| i.chars().count() <= 4) {
        4
    } else {
        1
    };

    let mut changed = None;
    let pop = if is_open {
        let m = menu_with_prefix(ui, id, &format!("{id}/list"), items, cols, selected);
        if m.changed.is_some() {
            changed = m.changed;
            *open = None;
        }
        Some(m.el)
    } else {
        None
    };
    (trigger, pop, changed)
}

/// Trigger icon button + sectioned popup menu with headings and active indicator.
/// Stays open across picks so the user can adjust both sort and filter in one visit.
pub fn sectioned_menu(
    ui: &mut Ui,
    open: &mut Option<String>,
    id: &str,
    (ic, tip): (Icon, &str),
    sections: &[(&str, &[&str], usize)],
    active: bool,
) -> Response<Option<(usize, usize)>> {
    let hit = activated(ui, id);
    let hovered = ui.hovered(id);
    let pressed = ui.active(id);
    let is_open = toggle_menu(ui, open, id, hit);
    let fg = if active || is_open || hovered {
        ink()
    } else {
        secondary()
    };
    let trigger = stack([glyph(ic, TEXT + TIGHT, fg).centered()])
        .size(CONTROL, CONTROL)
        .when(active || is_open, |e| e.fill(raised()))
        .when(!(active || is_open) && pressed, |e| e.fill(lift(2)))
        .when(!(active || is_open) && !pressed && hovered, |e| {
            e.fill(lift(1))
        })
        .when(ui.focus_visible(id), |e| {
            e.stroke(fade(Role::Primary, 0.9), HAIR)
        })
        .focusable()
        .cursor(Cursor::Pointer)
        .a11y(a11y_button(tip))
        .when(!is_open, |e| e.tip(tip.to_owned()))
        .shrink(0)
        .id(id);

    let mut picked = None;
    let el = if is_open {
        let mut rows = Vec::new();
        for (s_idx, &(heading, items, selected)) in sections.iter().enumerate() {
            if !heading.is_empty() {
                rows.push(
                    caption(heading.to_owned())
                        .text_size(SMALL)
                        .axes(&[("wght", WEIGHT_SEMIBOLD)])
                        .fill(secondary())
                        .pad((SPACE, TIGHT)),
                );
            }
            for (i_idx, &label) in items.iter().enumerate() {
                let r = menu_item(
                    ui,
                    format!("{id}/{s_idx}/{i_idx}"),
                    label,
                    selected == i_idx,
                    false,
                );
                if r.changed {
                    picked = Some((s_idx, i_idx));
                }
                rows.push(r.el);
            }
        }
        let longest = sections
            .iter()
            .flat_map(|s| s.1)
            .map(|i| i.chars().count())
            .max()
            .unwrap_or(0) as f32;
        let width = (longest * TEXT * 0.6 + SPACE * 4.0).max(TEXT * 14.0);
        let body = col(rows)
            .align(Align::Stretch)
            .w(width)
            .max_h(TEXT * 24.0)
            .scroll()
            .id(format!("{id}-smenu-scroll"));
        stack([trigger, popup_with_id(ui, id, format!("{id}-menu"), body)]).shrink(0)
    } else {
        trigger
    };
    Response {
        changed: picked,
        el,
    }
}
