//! Sound keeps the bank, one editable source, and its destinations in view.
use kontra_design::ui::{self, Plane, PressTone, TextSize, TextTone};
use kontra_design::{CONTROL, SPACE};
use kontra_protocol::edit::{EditorGroup, EditorPillar, EditorSelection};
use morf::prelude::*;
use morf_kit::Tokens;

use super::super::mod_dock::{self, BankIds, DockCtx, ModDockLocal};
use super::super::mod_link::LinkCx;
use super::super::modulation;
use super::super::widgets::{ModSelection, WorkbenchTab, WorkbenchUiState};
use super::Action;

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
    let bank = mod_dock::source_bank(ui, t, cx, &before, BankIds::Sound, state, out);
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
        .grow(1.0)
        .min_h(0),
    )
    .full();
    stack([body].into_iter().chain(popups))
        .w(Len::Fill)
        .h(CONTROL * 7.5 + SPACE)
}
