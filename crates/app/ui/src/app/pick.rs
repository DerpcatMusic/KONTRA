//! Instrument script file save/load sheet (replaces native OS file dialog).

use kontra_design::ui::{self, Plane, PressTone, TextSize, TextTone};
use kontra_design::{a11y_button, activated};
use morf::prelude::*;

use super::{Action, App, FilePick};
use crate::kit::{scrim_backdrop, vgroup};
use crate::theme::{CONTROL, HAIR};

const ROWS: f32 = 8.;

pub(super) fn sheet(ui: &mut Ui, app: &mut App, pick: FilePick, out: &mut Vec<Action>) -> El {
    let t = app.look.kit();
    if app.view.picking.as_ref() != Some(&pick) {
        app.view.pick_name.clear();
        app.view.picking = Some(pick.clone());
        if pick.save {
            ui.focus("pick-name");
        } else if !pick.names.is_empty() {
            ui.focus("pick-0");
        }
    }
    let mut answer = None;
    let rows: Vec<El> = pick
        .names
        .iter()
        .enumerate()
        .map(|(n, name)| {
            let id = format!("pick-{n}");
            if activated(ui, &id) {
                app.view.pick_name.clone_from(name);
                if !pick.save {
                    answer = Some(Some(name.clone()));
                }
            }
            let selected = app.view.pick_name == *name;
            ui::item(
                &t,
                &id,
                selected,
                None,
                ui::text(&t, name, TextSize::Body, TextTone::Primary),
                row([]),
            )
            .control(a11y_button(name.clone()))
        })
        .collect();
    let list = if rows.is_empty() {
        ui::text(
            &t,
            "Nothing saved for this instrument yet.",
            TextSize::Caption,
            TextTone::Secondary,
        )
    } else {
        ui::region(
            &t,
            Plane::Well,
            ui::down(&t, rows)
                .w(Len::Pct(100.))
                .scroll()
                .id("pick-list")
                .h(ROWS * (CONTROL + HAIR))
                .min_h(0),
        )
    };
    let mut items = vec![list];
    let verb = if pick.save { "Save" } else { "Open" };
    let mut submitted = false;
    if pick.save {
        let field = ui::entry(ui, &t, "pick-name", "Name", &mut app.view.pick_name);
        submitted = field.submitted;
        items.push(field.el);
    }
    let go = ui::press(ui, &t, "pick-go", None, verb, PressTone::Primary);
    let name = app.view.pick_name.trim().to_owned();
    if (go.changed || submitted) && !name.is_empty() {
        answer = Some(Some(name));
    }
    items.push(go.el);
    let title = if pick.save { "Save file" } else { "Open file" };
    let r = super::settings::modal_sheet(ui, &t, "pick", title, vgroup(items).w(Len::Pct(100.)));
    if r.changed {
        answer = Some(None);
    }
    if let Some(answer) = answer {
        out.push(Action::Picked(answer));
        app.pick = None;
        app.view.picking = None;
    }
    scrim_backdrop(r.el)
}

#[cfg(test)]
mod tests {
    use super::*;
    use morf::{Input, Size as ViewSize};

    #[test]
    fn open_mode_does_not_focus_nonexistent_pick_name() {
        let mut ui = crate::ui();
        let mut app = App {
            width: 900.,
            pick: Some(FilePick {
                part: 0,
                save: false,
                names: vec!["Init".into(), "Lead".into()],
            }),
            ..App::default()
        };
        let r = super::super::view(&mut ui, &mut app);
        ui.frame(
            r.el,
            Some(ViewSize::new(900., 600.)),
            Input::default(),
            1. / 60.,
        )
        .expect("frame");
        assert!(
            !ui.focused("pick-name"),
            "Open mode must not focus nonexistent pick-name field"
        );
        assert!(
            ui.focused("pick-0"),
            "Open mode should focus first available row pick-0"
        );
    }
}
