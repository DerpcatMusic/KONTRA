//! Instrument script file save/load sheet (replaces native OS file dialog).

use morf::prelude::*;

use super::{Action, App, FilePick};
use crate::kit::{self, button, dim, list_row, vgroup, vhair};
use crate::theme::{CONTROL, HAIR};

const ROWS: f32 = 8.;

pub(super) fn sheet(ui: &mut Ui, app: &mut App, pick: FilePick, out: &mut Vec<Action>) -> El {
    if app.view.picking.as_ref() != Some(&pick) {
        app.view.pick_name.clear();
        app.view.picking = Some(pick.clone());
        ui.focus("pick-name");
    }
    let mut answer = None;
    let rows: Vec<El> = pick
        .names
        .iter()
        .enumerate()
        .map(|(n, name)| {
            let r = list_row(
                ui,
                format!("pick-{n}"),
                (name, ""),
                None,
                app.view.pick_name == *name,
            );
            if r.changed {
                app.view.pick_name.clone_from(name);
                if !pick.save {
                    answer = Some(Some(name.clone()));
                }
            }
            r.el
        })
        .collect();
    let list = if rows.is_empty() {
        dim("Nothing saved for this instrument yet.")
    } else {
        vhair(rows)
            .w(Len::Pct(100.))
            .scroll()
            .id("pick-list")
            .h(ROWS * (CONTROL + HAIR))
            .min_h(0)
    };
    let mut items = vec![list];
    let verb = if pick.save { "Save" } else { "Open" };
    let mut submitted = false;
    if pick.save {
        let field = kit::field(ui, "pick-name", "Name", &mut app.view.pick_name);
        submitted = field.submitted;
        items.push(field.el);
    }
    let go = button(ui, "pick-go", verb, false);
    let name = app.view.pick_name.trim().to_owned();
    if (go.changed || submitted) && !name.is_empty() {
        answer = Some(Some(name));
    }
    items.push(go.el);
    let title = if pick.save { "Save file" } else { "Open file" };
    let r = kit::sheet(ui, "pick", title, vgroup(items).w(Len::Pct(100.)));
    if r.changed {
        answer = Some(None);
    }
    if let Some(answer) = answer {
        out.push(Action::Picked(answer));
        app.pick = None;
        app.view.picking = None;
    }
    r.el
}
