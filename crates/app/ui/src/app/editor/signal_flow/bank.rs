//! Sound keeps the bank, one editable source, and its destinations in view.
use kontra_design::a11y_button;
use kontra_design::ui::{self, Plane, PressTone, SwitchKind, TextSize, TextTone};
use kontra_design::{CONTROL, Icon, NOTCH, SPACE, TIGHT};
use kontra_protocol::edit::{EditorGroup, EditorPillar, EditorSelection};
use morf::prelude::*;
use morf_kit::{Tokens, activated};

use super::super::mod_dock::{self, DockCtx, ModDockLocal};
use super::super::mod_link::{self, LinkCx, MAX_MOD_ENVELOPES, MAX_MOD_LFOS, SourceFace};
use super::super::modulation::{self, MOD_SOURCES};
use super::super::widgets::{ModSelection, WorkbenchTab, WorkbenchUiState, source_color};
use super::Action;

const COLUMNS: usize = 8;

#[derive(Default)]
struct Bank {
    editor: ModDockLocal,
    all_routes: bool,
}

pub(super) fn modulators_band(
    ui: &mut Ui,
    t: &Tokens,
    link: LinkCx<'_>,
    g: &EditorGroup,
    selection: &mut EditorSelection,
    state: &mut WorkbenchUiState,
    out: &mut Vec<Action>,
) -> El {
    let part = link.part;
    let routes: Vec<_> = link
        .snap
        .mod_routes
        .iter()
        .filter(|r| r.group == g.index)
        .collect();
    let cx = DockCtx {
        compact: true,
        part,
        grp: g.index,
        targets: link.groups,
        routes: &routes,
        lfos: &g.lfos,
        mod_envelopes: &g.mod_envelopes,
        snap: link.snap,
    };
    let key = format!("ed-{part}-sf-bank-state");
    let mut local = std::mem::take(ui.local::<Bank>(&key));
    let before = mod_dock::active_source_name(cx, state);
    let bank = sources(ui, t, cx, &before, state, out);
    let active = mod_dock::active_source_name(cx, state);
    if active != before {
        local.all_routes = false;
        local.editor.lfo_preset_menu = None;
        ui.request_frame();
    }
    let mut popups = Vec::new();
    let previous_pane = state.mod_link.pane;
    state.mod_link.pane = Id::of(&format!("ed-{part}-sf-bank"));
    let editor = mod_dock::selected_editor(
        ui,
        t,
        cx,
        &g.envelope,
        state,
        &mut local.editor,
        &mut popups,
        out,
    );
    state.mod_link.pane = previous_pane;
    let open = ui::press(
        ui,
        t,
        format!("ed-{part}-sf-open-mod"),
        None,
        "Mod",
        PressTone::Quiet,
    );
    if open.changed {
        selection.pillar = EditorPillar::Modulation;
        state.sub_tab = WorkbenchTab::Mod;
        state.last_pillar = EditorPillar::Modulation;
    }
    let focus_count = routes
        .iter()
        .filter(|r| r.source.eq_ignore_ascii_case(&active))
        .count();
    // Imported patches can have routes with no corresponding editable source.
    let all = focus_count == 0 && matches!(state.selected_mod, ModSelection::None);
    let mut filter = usize::from(local.all_routes || all);
    let (tabs, changed) = modulation::choice(
        ui,
        t,
        &format!("ed-{part}-sf-filter"),
        &mut filter,
        &[
            &format!("Focus {focus_count}"),
            &format!("All {}", routes.len()),
        ],
    );
    if changed {
        local.all_routes = filter == 1;
        if filter == 0 {
            state.selected_mod = ModSelection::Source(active.clone());
        }
    }
    let mut rows = Vec::new();
    for r in &routes {
        if filter == 0 && !r.source.eq_ignore_ascii_case(&active) {
            continue;
        }
        let picked = state.selected_mod.selected_route_in(cx.grp) == Some(r.index);
        rows.push(modulation::route_row(ui, t, cx, r, picked, state, out));
    }
    if rows.is_empty() {
        let hint = if active.starts_with("Macro ") {
            "Edit bindings in Mod"
        } else {
            "Drag a source to a control"
        };
        rows.push(ui::text(t, hint, TextSize::Caption, TextTone::Secondary).pad(SPACE));
    }
    let routes = ui::down(
        t,
        [
            row![tabs.flex(1.0).min_w(0), open.el].h(CONTROL),
            col(rows)
                .align(Align::Stretch)
                .scroll_y()
                .id(format!("ed-{part}-sf-routes"))
                .flex(1.0)
                .min_h(0),
        ],
    );
    *ui.local::<Bank>(&key) = local;
    let body = ui::region(
        t,
        Plane::Panel,
        ui::across(
            t,
            [
                bank.w(clamp_len(CONTROL * 7.75, 28.0, CONTROL * 13.5))
                    .shrink(0),
                editor.flex(1.0).min_w(0),
                routes
                    .w(clamp_len(CONTROL * 5.5, 22.0, CONTROL * 11.5))
                    .shrink(0),
            ],
        )
        .full(),
    )
    .full();
    stack([body].into_iter().chain(popups))
        .w(Len::Fill)
        .h(CONTROL * 7.0 + SPACE)
}

fn sources(
    ui: &mut Ui,
    t: &Tokens,
    cx: DockCtx<'_>,
    active: &str,
    state: &mut WorkbenchUiState,
    out: &mut Vec<Action>,
) -> El {
    let (part, group) = (cx.part, cx.grp);
    let mut rows = Vec::new();
    let mut lane = |label: &str, columns, buttons: Vec<El>| {
        let label = row![ui::text(t, label, TextSize::Caption, TextTone::Secondary)]
            .align(Align::Center)
            .h(CONTROL)
            .w(CONTROL * 1.25);
        let cells = grid(columns, buttons).flex(1.0).min_w(0);
        rows.push(row![label, cells].align(Align::Start).shrink(0));
    };
    for (label, key, count, limit) in [
        ("LFO", "lfo", cx.lfos.len(), MAX_MOD_LFOS),
        (
            "Env",
            "env",
            cx.mod_envelopes.len().max(1),
            MAX_MOD_ENVELOPES,
        ),
        ("Mac", "macro", cx.snap.macros.len(), usize::MAX),
    ] {
        let mut buttons = Vec::new();
        for at in 0..count {
            let number = (at + 1).to_string();
            let name = match key {
                "env" if at == 0 => MOD_SOURCES[2].to_owned(),
                "env" => format!("Envelope {number}"),
                "macro" => format!("Macro {number}"),
                _ => format!("LFO {number}"),
            };
            let id = format!("ed-{part}-sf-{key}-{group}-{at}-select");
            let mut selected = active.eq_ignore_ascii_case(&name);
            let face = if key == "env" && at == 0 {
                "A"
            } else {
                &number
            };
            let button = ui::switch(ui, t, &id, SwitchKind::Plain, face, &mut selected, true);
            if button.changed {
                state.selected_mod = ModSelection::Source(name.clone());
                if key == "macro" {
                    state.macro_selected = at;
                }
            }
            if key != "macro" {
                mod_link::drag_source(ui, part, &id, &name);
            }
            let (tip, routed) = if key == "macro" {
                let Some(item) = cx.snap.macros.get(at) else {
                    continue;
                };
                (format!("{name} · {}", item.name), !item.bindings.is_empty())
            } else {
                let count = cx
                    .routes
                    .iter()
                    .filter(|r| r.source.eq_ignore_ascii_case(&name))
                    .count();
                (
                    format!("{name} · {count} routes · Drag to connect"),
                    count != 0,
                )
            };
            let number = button
                .el
                .min_w(0)
                .tip(tip)
                .control(a11y_button(format!("Edit {name}")));
            buttons.push(if routed {
                let mark = ui::color_mark(source_color(t, &name))
                    .w(Len::Pct(60.0))
                    .h(NOTCH)
                    .anchor_xy(Align::Center, Align::End)
                    .pass_through();
                stack![number.full(), mark].h(CONTROL)
            } else {
                number
            });
        }
        if count < limit {
            let id = format!("ed-{part}-sf-{key}-add-{group}");
            let add = ui::press(
                ui,
                t,
                id,
                Some(Icon::Plus),
                &format!("Add {label} {}", count + 1),
                PressTone::Quiet,
            );
            if add.changed {
                let next = count + 1;
                match key {
                    "lfo" => {
                        mod_dock::add_lfo(cx, 0, out);
                        state.selected_mod = ModSelection::Source(format!("LFO {next}"));
                    }
                    "env" => {
                        mod_dock::add_mod_env(cx, out);
                        state.selected_mod = ModSelection::Source(format!("Envelope {next}"));
                    }
                    _ => mod_dock::create_macro(cx, state, out),
                }
            }
            buttons.push(add.el.min_w(0));
        }
        // An edit appends to the group. Only the next free position can create a source.
        let positions = if key == "macro" { COLUMNS } else { limit };
        for n in buttons.len() + 1..=positions {
            let label = ui::text(t, n.to_string(), TextSize::Caption, TextTone::Secondary);
            buttons.push(row![label].center().h(CONTROL).opacity(0.5).pass_through());
        }
        lane(label, COLUMNS, buttons);
    }
    let mut played = Vec::new();
    for (idx, (name, short)) in [
        (MOD_SOURCES[3], "Vel"),
        (MOD_SOURCES[4], "Whl"),
        (MOD_SOURCES[5], "AT"),
        (MOD_SOURCES[6], "Key"),
        (MOD_SOURCES[9], "Bend"),
        (MOD_SOURCES[8], "Rnd"),
        (MOD_SOURCES[7], "MPE"),
        ("Release Vel", "Rel"),
    ]
    .into_iter()
    .enumerate()
    {
        let id = format!("ed-{part}-sf-modsrc-{group}-{}", idx + 1);
        if activated(ui, &id) {
            state.selected_mod = ModSelection::Source(name.to_owned());
        }
        played.push(
            mod_link::source(ui, t, cx.link_cx(), (&id, name), SourceFace::Compact(short))
                .h(CONTROL),
        );
    }
    lane("Play", COLUMNS / 2, played);
    rows.swap(2, 3);
    col(rows)
        .align(Align::Stretch)
        .justify(Justify::SpaceEvenly)
        .pad((TIGHT, 0.0))
        .scroll_y()
        .id(format!("ed-{part}-sf-sources"))
}
