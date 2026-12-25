//! Anchored popovers and the menus of a library's own page, built on
//! `morf_kit_overlay::action_menu_at`.

use morf::prelude::*;
use morf_kit::{Type, container, label};
use morf_kit_overlay::{MenuItem, MenuPlace, action_menu_at, item, row_id};

use crate::controls::{control_chrome, control_emph, control_tone};
use crate::layout::{Response, a11y_button};
use crate::tokens::{CONTROL, SPACE, TEXT, TIGHT, edges, kit};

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
