//! An open part's view under its tabs: interface, articulations, info, scripts,
//! mapping, sound, and editor.

use kontra_ui_model::PageRef;
use morf::prelude::*;

use super::{Action, FACE_SCALES, Part, PartTab, View};
use crate::keyboard::note_name;
use crate::kit::{self, Icon, glyph, icon_button, interactive, latch, section};
use crate::theme::{CONTROL, MARK, SPACE, TEXT, TIGHT, part_color, secondary};
use crate::{input, view};

/// `room`: the width and height the rack has for a library's view (0 while unknown).
pub(super) fn view(
    ui: &mut Ui,
    p: &mut Part,
    n: usize,
    room: (f64, f64),
    v: &mut View,
    out: &mut Vec<Action>,
) -> El {
    let tab = match p.tab {
        PartTab::Interface if p.face.is_none() => PartTab::Articulations,
        PartTab::Articulations if p.articulations.is_empty() => PartTab::Info,
        t => t,
    };
    let el = match (tab, &mut p.face) {
        (PartTab::Interface, Some(face)) => {
            let size = face
                .tree
                .pages
                .first()
                .map_or((0., 0.), |p| (p.size.width, p.shown_height()));
            let scale = fit(
                FACE_SCALES.get(v.face_scale).copied().unwrap_or(0.),
                room,
                size,
            );
            let look = p.look.unwrap_or(v.face_look);
            face.gesture.latest = v.pointer;
            let (mut edits, popup) = input::read_with_pictures(
                ui,
                n,
                &face.tree,
                PageRef(0),
                scale,
                Some(&face.pictures),
                &mut face.gesture,
            );
            if let Some(drag) = &v.files {
                edits.extend(input::files(
                    ui,
                    n,
                    (&face.tree, PageRef(0)),
                    scale,
                    drag,
                    &mut face.gesture,
                ));
            }
            input::apply(&mut face.tree, &edits);
            let (shown, moving) = face.meters.update(&p.level, ui.time());
            if moving {
                ui.repaint_in(crate::meter::TICK);
            }
            let flashed = face.gesture.active_flash(ui.time());
            let (page, _) = view::page_as_flashed(
                ui,
                n,
                &face.tree,
                PageRef(0),
                &mut face.pictures,
                (scale, shown),
                look,
                flashed,
            );
            let page = match popup {
                Some(menu) => stack![page, menu],
                None => page,
            };
            let el = row![spacer(), page.shrink(0), spacer()]
                .w(Len::Pct(100.))
                .scroll()
                .id(format!("part-{n}-face-x"));
            out.extend(edits.into_iter().filter_map(|e| {
                let (widget, keys) = (e.widget.0, e.keys);
                Some(match e.to {
                    input::Set::Value(value) => Action::Control {
                        part: n,
                        widget,
                        cell: None,
                        value,
                        keys,
                    },
                    input::Set::Cell(k, value) => Action::Control {
                        part: n,
                        widget,
                        cell: Some(k),
                        value,
                        keys,
                    },
                    input::Set::Text(text) => Action::ControlText {
                        part: n,
                        widget,
                        text,
                    },
                    input::Set::Drop { drop, over, items } => Action::ControlDrop {
                        part: n,
                        widget,
                        drop,
                        over,
                        items,
                    },
                    input::Set::Note { key, velocity, on } => Action::PartNote {
                        part: n,
                        key,
                        velocity,
                        on,
                    },
                    input::Set::Rebuild { option, value } => Action::Rebuild {
                        part: n,
                        option,
                        value,
                    },
                    input::Set::Browse(..) => return None,
                })
            }));
            if size.1 * scale > room.1 + 0.5 && room.1 > 0. {
                col![el]
                    .w(Len::Pct(100.))
                    .h(room.1)
                    .scroll()
                    .id(format!("part-{n}-face-y"))
            } else {
                el
            }
        }
        (PartTab::Articulations, _) => articulations(ui, p, n, v, out),
        (PartTab::Info | PartTab::Interface, _) => info(p),
        (PartTab::Scripts, _) => listing("Scripts", &p.scripts, "This instrument runs no scripts."),
        (PartTab::Mapping, _) => super::mapping::view(ui, p, n, v, out),
        (PartTab::Sound, _) => super::sound::view(ui, p, n, v, out),
        (PartTab::Editor, _) => super::editor::view(ui, p, n, v, out),
    };
    el.w(Len::Pct(100.))
        .pad(kit::edges(TIGHT, SPACE, SPACE, SPACE))
}

fn fit(chosen: f64, room: (f64, f64), size: (f64, f64)) -> f64 {
    if chosen > 0. {
        return chosen;
    }
    let width = if room.0 > 0. && size.0 > 0. {
        room.0 / size.0
    } else {
        1.
    };
    let height = if room.1 > 0. && size.1 > 0. {
        room.1 / size.1
    } else {
        width
    };
    let fit = width.min(height);
    if fit >= 1. {
        ((fit * 2.).floor() / 2.).min(3.)
    } else {
        fit
    }
}

fn listing(title: &str, lines: &[String], empty: &str) -> El {
    let mut items = vec![section(title)];
    if lines.is_empty() {
        items.push(body(empty.to_owned()).fill(secondary()));
    }
    items.extend(
        lines
            .iter()
            .map(|l| body(l.clone()).lines(1).min_w(0).tip(l.clone())),
    );
    col(items).gap(SPACE).align(Align::Start).pad(SPACE)
}

fn info(p: &Part) -> El {
    if p.info.is_empty() {
        return listing("Info", &[], "Nothing known about this instrument yet.");
    }
    let rows: Vec<El> = p
        .info
        .iter()
        .map(|(label, value)| {
            row![
                caption(label.clone())
                    .fill(secondary())
                    .w(TEXT * 8.)
                    .shrink(0),
                body(value.clone()).lines(1).min_w(0).tip(value.clone()),
            ]
            .gap(SPACE)
            .align(Align::Center)
        })
        .collect();
    col(rows).gap(TIGHT).align(Align::Start).pad(SPACE)
}

fn articulations(ui: &mut Ui, p: &mut Part, n: usize, v: &mut View, out: &mut Vec<Action>) -> El {
    let keys = latch(
        ui,
        format!("part-{n}-keys"),
        "Keys",
        "Show the keys",
        !v.keys_hidden,
    );
    if keys.changed {
        v.keys_hidden = !v.keys_hidden;
    }
    let mut rows = vec![
        row![
            caption(p.articulations.len().to_string()).fill(secondary()),
            spacer(),
            keys.el
        ]
        .align(Align::Center)
        .pad((TIGHT, 0.)),
    ];
    let (mut picked, mut moved) = (None, None);
    for a in 0..p.articulations.len() {
        let Some((name, key)) = p.articulations.get(a) else {
            continue;
        };
        let id = format!("part-{n}-art-{a}");
        let selected = a == p.articulation;
        if ui.get(id.clone()).activated() {
            picked = Some(a);
        }
        let grip = format!("part-{n}-grip-{name}");
        let drag = ui.get(grip.clone());
        if drag.held {
            let from = match &v.grip {
                Some((g, start)) if *g == grip => *start,
                _ => a,
            };
            v.grip = Some((grip.clone(), from));
            let step = (drag.drag_total.y / CONTROL).round() as i64;
            let to = (from as i64 + step).clamp(0, p.articulations.len() as i64 - 1) as usize;
            if to != a {
                moved = Some((a, to));
            }
        } else if v.grip.as_ref().is_some_and(|(g, _)| *g == grip) {
            v.grip = None;
        }
        let more_id = format!("{id}-more");
        let open = v.menu.as_deref() == Some(more_id.as_str());
        let more = icon_button(
            ui,
            more_id.clone(),
            Icon::More,
            if open { "" } else { "More" },
            false,
        );
        let mut cells = vec![
            interactive(stack![glyph(Icon::Grip, TEXT, secondary()).centered()])
                .square(CONTROL)
                .cursor(Cursor::Grab)
                .tip("Drag to reorder")
                .id(grip),
            block(MARK, TEXT).fill(Fill::from(part_color(a))).shrink(0),
            body(name.clone())
                .text_size(TEXT)
                .fill(if selected {
                    Fill::from(Role::Ink)
                } else {
                    secondary()
                })
                .lines(1)
                .min_w(0)
                .grow(1)
                .tip(name.clone()),
        ];
        if a == p.default_articulation {
            cells.push(caption("default").fill(secondary()));
        }
        if !v.keys_hidden {
            cells.push(
                caption(key.map(note_name).unwrap_or_default())
                    .reserve("C#-2")
                    .shrink(0),
            );
        }
        cells.push(more.el);
        if kit::toggle(ui, &mut v.menu, &more_id, more.changed) {
            let m = kit::menu(ui, &more_id, &["Make default"], 1, None);
            if m.changed.is_some() {
                p.default_articulation = a;
                out.push(Action::DefaultArticulation(n, a));
                v.menu = None;
            }
            cells.push(m.el);
        }
        rows.push(interactive(
            row(cells)
                .gap(TIGHT)
                .align(Align::Center)
                .h(CONTROL)
                .w(Len::Pct(100.))
                .when(selected, |e| e.fill(Role::Raised))
                .focusable()
                .a11y(A11y::Button)
                .named(name.clone())
                .id(id),
        ));
    }
    if let Some(a) = picked {
        p.articulation = a;
        out.push(Action::Articulation(n, a));
    }
    if let Some((from, to)) = moved {
        let item = p.articulations.remove(from);
        p.articulations.insert(to, item);
        for i in [&mut p.articulation, &mut p.default_articulation] {
            if *i == from {
                *i = to;
            } else if from < *i && *i <= to {
                *i -= 1;
            } else if to <= *i && *i < from {
                *i += 1;
            }
        }
        out.push(Action::MoveArticulation { part: n, from, to });
    }
    col(rows).w(Len::Pct(100.))
}

#[cfg(test)]
mod tests {
    use super::fit;

    #[test]
    fn a_library_view_fits_the_rack_or_keeps_its_chosen_scale() {
        assert!((fit(0., (900., 500.), (730., 700.)) - 500. / 700.).abs() < 1e-9);
        // Above 1:1 it snaps down to a half step: 900 / 730 is 1.23, so 1.
        assert_eq!(fit(0., (900., 1000.), (730., 700.)), 1.);
        assert_eq!(fit(0., (1500., 1500.), (730., 700.)), 2.);
        assert_eq!(fit(0., (5000., 5000.), (730., 700.)), 3.);
        assert!((fit(0., (200., 500.), (730., 700.)) - 200. / 730.).abs() < 1e-9);
        assert_eq!(fit(0., (0., 0.), (730., 700.)), 1.);
        assert_eq!(fit(1.5, (900., 500.), (730., 700.)), 1.5);
    }
}
