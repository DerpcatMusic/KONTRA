//! List rows, anchored popovers, and borderless dropdown menus built on
//! `morf_kit_overlay::action_menu_at`.

use morf::prelude::*;
use morf_kit::{Type, container, label, plate};
use morf_kit_overlay::{MenuItem, MenuPlace, action_menu_at, heading, item, row_id};

use crate::controls::{control_chrome, control_emph, control_tone, icon_button};
use crate::icons::{Icon, glyph};
use crate::layout::{Response, a11y_button, activated, dim, hstrip, htight, ink_cap};
use crate::tokens::{CONTROL, NOTCH, SMALL, SPACE, TEXT, TIGHT, edges, ink, kit, secondary};

/// Clickable list row with optional left colour mark, label, detail, and tonal selection.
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
        .map_or_else(
            || block(NOTCH, CONTROL),
            |c| plate(c, []).w(NOTCH).h(CONTROL),
        )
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

/// Opens or closes the menu `id` on a `hit` of its trigger.
pub fn toggle_menu(open: &mut Option<String>, id: &str, hit: bool) -> bool {
    if hit {
        *open = (open.as_deref() != Some(id)).then(|| id.to_owned());
    }
    open.as_deref() == Some(id)
}

/// [`toggle_menu`] for a [`popup`], which Escape and a press outside close here.
pub fn toggle_popup(ui: &Ui, open: &mut Option<String>, id: &str, hit: bool) -> bool {
    if !hit && open.as_deref() == Some(id) && ui.dismissed(&[id, &format!("{id}-popup")]) {
        *open = None;
    }
    toggle_menu(open, id, hit)
}

/// Anchors `content` as an overlay popover below `anchor` using MORF 2's `Pin`.
#[must_use]
pub fn popup(anchor: &str, content: El) -> El {
    container::popover(&kit(), [content])
        .pad(TIGHT)
        .pin(Pin::to(anchor).below())
        .id(format!("{anchor}-popup"))
}

fn columns(items: &[&str]) -> usize {
    let short = items.len() > 8 && items.iter().all(|i| i.chars().count() <= 4);
    if short { 4 } else { 1 }
}

fn row_face(ui: &mut Ui, id: Id, name: &str, selected: bool, centered: bool) -> El {
    let tone = control_tone(ui, id.as_str(), selected);
    let face = row![
        label(&kit(), name)
            .ty(Type::Label)
            .tone(tone)
            .el()
            .lines(1)
            .min_w(0)
    ]
    .align(Align::Center)
    .h(CONTROL)
    .when(centered, |e| {
        e.justify(Justify::Center).min_w(TEXT * 3.0 + SPACE * 2.0)
    })
    .when(!centered, |e| {
        e.pad(edges(0.0, SPACE, 0.0, SPACE))
            .min_w(TEXT * 16.0)
            .max_w(TEXT * 32.0)
    });
    control_chrome(ui, id, face, control_emph(selected), a11y_button(name))
}

fn choices(
    ui: &mut Ui,
    anchor: &str,
    items: &[&str],
    selected: Option<usize>,
) -> Vec<MenuItem<usize>> {
    let centered = columns(items) > 1;
    items
        .iter()
        .enumerate()
        .map(|(i, name)| {
            let on = selected == Some(i);
            item(*name, i)
                .selected(on)
                .face(row_face(ui, row_id(anchor, i), name, on, centered))
        })
        .collect()
}

/// The menu of `anchor` while `*open`. Returns the index picked.
pub fn menu(
    ui: &mut Ui,
    open: &mut bool,
    anchor: &str,
    items: &[&str],
    selected: Option<usize>,
) -> Response<Option<usize>> {
    let rows = choices(ui, anchor, items, selected);
    let place = MenuPlace::default()
        .columns(columns(items))
        .max_height(TEXT * 38.0);
    let (el, changed) = action_menu_at(ui, &kit(), anchor, place, open, rows);
    Response { changed, el }
}

/// The [`menu`] of `anchor` while `open` names it.
pub fn named_menu(
    ui: &mut Ui,
    open: &mut Option<String>,
    anchor: &str,
    items: &[&str],
    selected: Option<usize>,
) -> Response<Option<usize>> {
    let mut shown = open.as_deref() == Some(anchor);
    let was = shown;
    let res = menu(ui, &mut shown, anchor, items, selected);
    if was && !shown {
        *open = None;
    }
    res
}

fn wrap_dropdown(
    trigger: El,
    pop: Option<El>,
    changed: Option<usize>,
    fill: bool,
) -> Response<Option<usize>> {
    let el = match pop {
        Some(m) if fill => stack![trigger, m].w(Len::Pct(100.0)).min_w(0),
        Some(m) => stack![trigger, m].shrink(0),
        None => trigger,
    };
    Response { changed, el }
}

/// Trigger button + anchored popup menu. Item ids are `{id}:{idx}`.
pub fn dropdown(
    ui: &mut Ui,
    open: &mut Option<String>,
    id: &str,
    face: (Option<Icon>, &str, &str),
    items: &[&str],
    selected: Option<usize>,
) -> Response<Option<usize>> {
    let (trigger, pop, changed) = trigger_menu_parts(ui, open, id, face, (items, selected), false);
    wrap_dropdown(trigger, pop, changed, false)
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
    wrap_dropdown(trigger, pop, changed, true)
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
    let is_open = toggle_menu(open, id, hit);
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

    if !is_open {
        return (trigger, None, None);
    }
    let menu = named_menu(ui, open, id, items, selected);
    (trigger, Some(menu.el), menu.changed)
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
    let is_open = toggle_menu(open, id, hit);
    let trigger = icon_button(
        ui,
        id,
        ic,
        if is_open { "" } else { tip },
        active || is_open,
    )
    .el;

    if !is_open {
        return Response {
            changed: None,
            el: trigger,
        };
    }
    let mut rows = Vec::new();
    for (section, &(title, items, selected)) in sections.iter().enumerate() {
        if !title.is_empty() {
            rows.push(heading(title));
        }
        for (i, name) in items.iter().enumerate() {
            let on = selected == i;
            let face = row_face(ui, row_id(id, rows.len()), name, on, false);
            rows.push(item(*name, (section, i)).selected(on).face(face));
        }
    }
    let mut shown = true;
    let place = MenuPlace::default().max_height(TEXT * 24.0);
    let (menu, changed) = action_menu_at(ui, &kit(), id, place, &mut shown, rows);
    if !shown {
        *open = None;
    }
    Response {
        changed,
        el: stack![trigger, menu].shrink(0),
    }
}
