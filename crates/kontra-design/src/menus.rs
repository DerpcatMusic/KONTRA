//! List rows, hierarchy tree rows, anchored popovers, and borderless dropdown
//! menus built on MORF 2's native `Pin` anchoring, `Ui::dismissed`, and `Skin`.

use morf::prelude::*;
use morf_kit::{Role, Tone, Type, container, label};

use crate::controls::{control_chrome, control_emph, control_tone, icon_button, latch};
use crate::icons::{Icon, glyph};
use crate::layout::{
    Response, a11y_button, activated, color_box, dim, hstrip, htight, ink_cap, on_plane, on_raised,
};
use crate::tokens::{
    CONTROL, INSET, MARK, NOTCH, SMALL, SPACE, TEXT, TIGHT, WEIGHT_SEMIBOLD, edges, ink, kit,
    secondary,
};

/// Clickable list row with optional left colour mark, label, detail, and tonal selection.
#[allow(clippy::too_many_arguments)]
pub fn list_row(
    ui: &mut Ui,
    id: impl Into<Id>,
    (label_text, detail): (&str, &str),
    dot: Option<Color>,
    selected: bool,
) -> Response<bool> {
    let id = id.into();
    let changed = activated(ui, id.as_str());
    let tone = control_tone(ui, id.as_str(), selected);
    let edge = dot
        .map_or_else(|| block(NOTCH, CONTROL), |c| color_box(NOTCH, CONTROL, c))
        .shrink(0);
    let mut items = vec![
        edge,
        label(&kit(), label_text)
            .ty(Type::Label)
            .tone(tone)
            .el()
            .lines(1)
            .min_w(0)
            .grow(1.0),
    ];
    if !detail.is_empty() {
        items.push(dim(detail.to_owned()).lines(1).shrink(0));
    }
    let body = hstrip(items)
        .pad(edges(0.0, SPACE, 0.0, 0.0))
        .h(CONTROL)
        .w(Len::Pct(100.0))
        .tip(label_text.to_owned());
    Response {
        changed,
        el: control_chrome(
            ui,
            id,
            body,
            control_emph(selected),
            a11y_button(label_text),
        ),
    }
}

fn menu_item(
    ui: &mut Ui,
    id: String,
    label_text: &str,
    selected: bool,
    centered: bool,
) -> Response<bool> {
    let changed = activated(ui, id.as_str());
    let tone = control_tone(ui, id.as_str(), selected);
    let face = row![
        label(&kit(), label_text)
            .ty(Type::Label)
            .tone(tone)
            .el()
            .lines(1)
            .min_w(0)
    ]
    .align(Align::Center)
    .h(CONTROL)
    .when(centered, |e| e.justify(Justify::Center))
    .when(!centered, |e| {
        e.pad(edges(0.0, SPACE, 0.0, SPACE)).w(Len::Pct(100.0))
    });
    Response {
        changed,
        el: control_chrome(
            ui,
            id.into(),
            face,
            control_emph(selected),
            a11y_button(label_text),
        ),
    }
}

/// Indented hierarchy row (`Part -> Group -> Zone`) with optional mute/solo latches.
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
    let mut items = vec![
        color_box(MARK, TEXT, row_accent).shrink(0),
        ink_cap(title_text.to_owned())
            .lines(1)
            .min_w(0)
            .grow(1.0)
            .tip(title_text.to_owned()),
    ];
    if !badge_text.is_empty() {
        items.push(dim(badge_text.to_owned()).lines(1).shrink(0));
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
    let row_el = htight(items)
        .pad(edges(TIGHT, SPACE, TIGHT, SPACE + indent))
        .radius(NOTCH)
        .align_self(Align::Stretch)
        .min_h(CONTROL);
    let surface = if selected {
        on_raised(row_el)
    } else {
        on_plane(Role::Group, row_el)
    };
    (
        control_chrome(
            ui,
            id.into(),
            surface,
            control_emph(selected),
            a11y_button(title_text),
        ),
        clicked,
        mute_out,
        solo_out,
    )
}

/// Manages single-open popup menu state, dismissing on outside click or Escape.
pub fn toggle_menu(ui: &Ui, open: &mut Option<String>, id: &str, hit: bool) -> bool {
    if hit {
        *open = (open.as_deref() != Some(id)).then(|| id.to_owned());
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

#[must_use]
fn popup_with_id(_ui: &Ui, anchor: &str, popup_id: String, content: El) -> El {
    container::popover(&kit(), [content])
        .pad(TIGHT)
        .pin(Pin::to(anchor).below())
        .id(popup_id)
}

/// Anchors `content` as an overlay popover below `anchor` using MORF 2's `Pin`.
#[must_use]
pub fn popup(ui: &Ui, anchor: &str, content: El) -> El {
    popup_with_id(ui, anchor, format!("{anchor}-popup"), content)
}

/// Flat popup menu anchored to `anchor`. Returns the chosen item index.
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
    let rows: Vec<El> = items
        .iter()
        .enumerate()
        .map(|(idx, &lbl)| {
            let r = menu_item(
                ui,
                format!("{prefix}/{idx}"),
                lbl,
                selected == Some(idx),
                centered,
            );
            if r.changed {
                picked = Some(idx);
            }
            r.el
        })
        .collect();
    let longest = items.iter().map(|i| i.chars().count()).max().unwrap_or(0) as f32;
    let wide = if cols <= 1 {
        (longest * TEXT * 0.6 + SPACE * 2.0).clamp(TEXT * 16.0, TEXT * 32.0)
    } else {
        (longest * TEXT * 0.75 + SPACE * 3.0).max(TEXT * 3.0) * (cols as f32)
    };
    let content = if cols > 1 {
        grid(cols, rows)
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

/// Trigger button + anchored popup menu. Item IDs are `{id}/list/{idx}`.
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
        Some(m) => stack![trigger, m].shrink(0),
        None => trigger,
    };
    Response { changed, el }
}

/// Like [`dropdown`], returning trigger and open popup separately for modal hoisting.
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

/// A [`dropdown`] that fills its cell.
pub fn select(
    ui: &mut Ui,
    open: &mut Option<String>,
    id: &str,
    (label_text, tip): (&str, &str),
    items: &[&str],
    selected: Option<usize>,
) -> Response<Option<usize>> {
    let (trigger, pop, changed) = trigger_menu_parts(
        ui,
        open,
        id,
        (None, label_text, tip),
        (items, selected),
        true,
    );
    let el = match pop {
        Some(m) => stack![trigger, m].w(Len::Pct(100.0)).min_w(0),
        None => trigger,
    };
    Response { changed, el }
}

fn trigger_menu_parts(
    ui: &mut Ui,
    open: &mut Option<String>,
    id: &str,
    (leading, label_text, tip): (Option<Icon>, &str, &str),
    (items, selected): (&[&str], Option<usize>),
    fill: bool,
) -> (El, Option<El>, Option<usize>) {
    let hit = activated(ui, id);
    let is_open = toggle_menu(ui, open, id, hit);
    let tint = if is_open || ui.hovered(id) {
        ink()
    } else {
        secondary()
    };

    let mut cells = Vec::with_capacity(3);
    if let Some(ic) = leading {
        cells.push(glyph(ic, TEXT, tint.clone(), false));
    }
    if !label_text.is_empty() {
        let lbl = ink_cap(label_text.to_owned()).lines(1).min_w(0);
        cells.push(if fill { lbl.grow(1.0) } else { lbl });
    }
    cells.push(glyph(
        if is_open { Icon::Up } else { Icon::Down },
        SMALL * 0.9,
        tint,
        false,
    ));

    let face = htight(cells)
        .when(!fill, |e| e.justify(Justify::Center))
        .pad((TIGHT * 1.5, 0.0))
        .h(CONTROL * 0.9)
        .when(!is_open, |e| e.tip(tip.to_owned()));
    let trigger = control_chrome(ui, id.into(), face, control_emph(is_open), a11y_button(tip))
        .when(fill, |e| e.w(Len::Pct(100.0)).min_w(0));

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
pub fn sectioned_menu(
    ui: &mut Ui,
    open: &mut Option<String>,
    id: &str,
    (ic, tip): (Icon, &str),
    sections: &[(&str, &[&str], usize)],
    active: bool,
) -> Response<Option<(usize, usize)>> {
    let hit = activated(ui, id);
    let is_open = toggle_menu(ui, open, id, hit);
    let trigger = icon_button(
        ui,
        id,
        ic,
        if is_open { "" } else { tip },
        active || is_open,
    )
    .el;

    let mut picked = None;
    let el = if is_open {
        let t = kit();
        let mut rows = Vec::new();
        for (s_idx, &(heading, items, selected)) in sections.iter().enumerate() {
            if !heading.is_empty() {
                rows.push(
                    label(&t, heading)
                        .ty(Type::Caption)
                        .tone(Tone::Dim)
                        .weight(WEIGHT_SEMIBOLD)
                        .el()
                        .pad((SPACE, TIGHT)),
                );
            }
            for (i_idx, &lbl) in items.iter().enumerate() {
                let r = menu_item(
                    ui,
                    format!("{id}/{s_idx}/{i_idx}"),
                    lbl,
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
        stack![trigger, popup_with_id(ui, id, format!("{id}-menu"), body)].shrink(0)
    } else {
        trigger
    };
    Response {
        changed: picked,
        el,
    }
}
