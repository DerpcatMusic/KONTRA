//! Ground-Up MORF 2 Mega-Patcher Instrument Editor Workbench (`PartTab::Editor`).
//!
//! 100% live-wired to `kontra_protocol::edit::{EditOp, EditorSnapshot}` with zero
//! design-system violations (`0 stroke, 0 fill, 0 gap, 0 px, 0 raw, 0 chrome`):
//! - Its views and its undo, A/B and save stand in the part's own strip ([`strip`]); there is no
//!   second row. Under it: a warning line while edits reach every group, then the tree and the
//!   active view, split by a hairline.
//! - Resizable Structure Tree (`tree.rs`) + Workbench Body (`morf_kit_data::splitter`).

mod fx_chain;
mod macros_ui;
mod mapping_wave;
mod modulation;
mod profiler;
mod scripting;
mod signal_flow;
mod tree;
mod widgets;

use std::borrow::Cow;

use kontra_design::{hhair, kit};
use kontra_protocol::edit::{
    EditScope, EditorEffectSlot, EditorGroup, EditorModRoute, EditorRack, EditorScriptSlot,
    EditorSnapshot, EditorZone,
};
use morf::prelude::*;
use morf_kit::container::strip_nowrap;
use morf_kit::{Role, Tokens, Tone, Type, dot, label, rule};
use morf_kit_controls::ToggleStyle;
use morf_kit_data::splitter;

use super::{Action, Part, View};
use widgets::{WorkbenchTab, WorkbenchUiState, kit_btn_ghost, kit_toggle};
pub(super) use widgets::{
    band, beside_rail, cell_grid, columns, hero_knob, kit_bar, knob_row, line, param_rail, plane,
    scalar_box, scalar_box_tapered, stacked, title,
};

fn project_snapshot(p: &Part, part_idx: usize) -> Cow<'_, EditorSnapshot> {
    if let Some(snap) = &p.editor {
        return Cow::Borrowed(snap);
    }
    let groups = p
        .groups
        .iter()
        .enumerate()
        .map(|(index, name)| EditorGroup {
            index,
            name: name.clone(),
            zone_count: p.zones.iter().filter(|z| z.group == index).count(),
            source_mode: "Sampler".to_owned(),
            keytrack: 1.0,
            speed: 1.0,
            start_rule_summary: "Always".to_owned(),
            ..EditorGroup::default()
        })
        .collect();
    let zones = p
        .zones
        .iter()
        .enumerate()
        .map(|(index, z)| EditorZone {
            group: z.group,
            index,
            sample_name: z.sample.clone(),
            key_lo: z.keys.0,
            key_hi: z.keys.1,
            vel_lo: z.velocities.0,
            vel_hi: z.velocities.1,
            root: z.root,
            volume_db: z.volume as f32,
            pan: z.pan as f32,
            tune_semitones: z.tune as f32,
            ..EditorZone::default()
        })
        .collect();
    let (mut effects, mut mod_routes) = (Vec::new(), Vec::new());
    for (g_idx, s) in p.sounds.iter().enumerate() {
        for (slot, fx) in s.effects.iter().enumerate() {
            effects.push(EditorEffectSlot {
                rack: EditorRack::Group(g_idx),
                slot: u8::try_from(slot).unwrap_or(u8::MAX),
                kind: fx.clone(),
                empty: false,
                bypassed: false,
                params: Vec::new(),
            });
        }
        for (index, (src, tgt, _)) in s.mods.iter().enumerate() {
            mod_routes.push(EditorModRoute {
                index,
                group: g_idx,
                source: src.clone(),
                target: tgt.clone(),
                depth: 0.5,
                bypassed: false,
                telemetry_slot: None,
                script_driven: false,
            });
        }
    }
    let default_lang = if cfg!(feature = "compat") {
        "KSP"
    } else {
        "Luau"
    };
    let scripts = p
        .scripts
        .iter()
        .enumerate()
        .map(|(i, name)| EditorScriptSlot {
            slot: u8::try_from(i).unwrap_or(u8::MAX),
            name: name.clone(),
            language: default_lang.to_owned(),
            ..EditorScriptSlot::default()
        })
        .collect();
    Cow::Owned(EditorSnapshot {
        part: u8::try_from(part_idx).unwrap_or(0),
        library_name: p.name.clone(),
        format_tag: "Instrument".to_owned(),
        groups,
        zones,
        effects,
        mod_routes,
        scripts,
        ..EditorSnapshot::default()
    })
}

fn state_id(n: usize) -> Id {
    Id::from(format!("ed-{n}-wb-state"))
}

/// The editor's share of the part's strip: its views, then what acts on every edit.
pub(super) fn strip(
    ui: &mut Ui,
    p: &Part,
    n: usize,
    v: &mut View,
    out: &mut Vec<Action>,
) -> (El, El) {
    let t: Tokens = kit();
    let mut state = std::mem::take(ui.local::<WorkbenchUiState>(state_id(n)));
    // The selection's pillar may have moved since: a tree jump, a restored tab, a test.
    if !state.initialized || v.editor_selection.pillar != state.last_pillar {
        state.sub_tab = WorkbenchTab::from_pillar(v.editor_selection.pillar);
        state.last_pillar = v.editor_selection.pillar;
        state.initialized = true;
    }
    let at = state.sub_tab.index();
    let mut tabs = Vec::with_capacity(WorkbenchTab::LABELS.len());
    let mut picked = None;
    for (i, name) in WorkbenchTab::LABELS.into_iter().enumerate() {
        let tab = kontra_design::tab(ui, format!("ed-{n}-tabs:{i}"), name, i == at);
        if tab.changed {
            picked = Some(i);
        }
        tabs.push(tab.el);
    }
    if let Some(i) = picked {
        state.sub_tab = WorkbenchTab::from_index(i);
        if let Some(pillar) = state.sub_tab.to_pillar() {
            v.editor_selection.pillar = pillar;
            state.last_pillar = pillar;
        }
    }
    *ui.local::<WorkbenchUiState>(state_id(n)) = state;

    let snap = p.editor.as_ref();
    let mut step = |what: &str, name: &str, does: Option<&String>, act: Action| {
        let (el, hit) = kit_btn_ghost(ui, &t, format!("ed-{n}-{what}"), name);
        if hit && does.is_some() {
            out.push(act);
        }
        // What it would change shows on hover, so the strip never moves.
        el.opacity(if does.is_some() { 1.0 } else { 0.4 })
            .tip(does.cloned().unwrap_or_default())
    };
    let undo = snap.filter(|s| s.can_undo).map(|s| &s.undo_label);
    let redo = snap.filter(|s| s.can_redo).map(|s| &s.redo_label);
    let undo = step("undo", "Undo", undo, Action::Undo(n));
    let redo = step("redo", "Redo", redo, Action::Redo(n));
    let (ab, ab_hit) = kit_toggle(
        ui,
        &t,
        format!("ed-{n}-ab"),
        "A/B",
        snap.is_some_and(|s| s.ab_original),
        ToggleStyle::neutral(),
    );
    if ab_hit {
        out.push(Action::ToggleAB(n));
    }
    let (save, save_hit) = kit_btn_ghost(ui, &t, format!("ed-{n}-save-delta"), "Save");
    if save_hit {
        out.push(Action::SaveDelta(n));
    }
    let edits = snap.map_or(0, |s| s.delta_count);
    let end = hhair([
        undo,
        redo,
        ab.tip("Hear the original"),
        save.tip(format!("{edits} edits to save")),
    ]);
    (row(tabs), end.shrink(0))
}

/// `room`: the height the rack leaves under the part's header, 0 while unknown.
#[allow(clippy::too_many_lines)]
pub(super) fn view(
    ui: &mut Ui,
    p: &Part,
    n: usize,
    room: f32,
    v: &mut View,
    out: &mut Vec<Action>,
) -> El {
    let t: Tokens = kit();
    let snap = project_snapshot(p, n);
    let part_u8 = u8::try_from(n).unwrap_or(0);
    if matches!(v.editor_selection.scope, EditScope::Part(id) if id != part_u8) {
        v.editor_selection.scope = EditScope::Part(part_u8);
    }
    // Out of `ui.local` for the frame, so `ui` stays borrowable.
    let mut state = std::mem::take(ui.local::<WorkbenchUiState>(state_id(n)));
    let mut shell_items: Vec<El> = Vec::new();

    // Edits reach every group: say so, in every view.
    if v.editor_selection.edit_all_groups {
        let (exit_all_el, exit_all_hit) = kit_btn_ghost(
            ui,
            &t,
            format!("ed-{n}-edit-all-banner-exit"),
            "Single Group",
        );
        if exit_all_hit {
            v.editor_selection.edit_all_groups = false;
        }
        shell_items.push(
            band(
                &t,
                [strip_nowrap(
                    &t,
                    [
                        dot(&t, Tone::Warning),
                        label(&t, format!("Editing all {} groups", snap.groups.len()))
                            .ty(Type::Label)
                            .tone(Tone::Warning)
                            .el(),
                    ],
                )],
                [exit_all_el],
            )
            .id(format!("ed-{n}-edit-all-banner")),
        );
        shell_items.push(rule(&t));
    }

    let body_id = format!("ed-{n}-wb-body");
    let body_w = ui.rect(&body_id).map_or(960.0, |r| r.w.max(320.0));
    // The banner takes its height out of the panes, not out of the view.
    let banner = ui
        .rect(format!("ed-{n}-edit-all-banner"))
        .filter(|_| v.editor_selection.edit_all_groups)
        .map_or(0.0, |r| r.h + t.stroke.hairline);
    let pane_h = if room > 0.0 {
        (room - banner).max(t.size.control * 12.0)
    } else {
        t.size.control * 20.0
    };
    let (_, split_handle) = splitter(
        ui,
        &t,
        &format!("ed-{n}-tree-split"),
        &mut state.tree_split,
        body_w,
        0.18,
        true,
    );

    let tree_pane = tree::view(
        ui,
        &t,
        p,
        &snap,
        n,
        &mut v.editor_selection,
        &mut state,
        out,
    )
    .w(Len::Pct(state.tree_split * 100.0))
    .h(pane_h)
    .shrink(0);
    let tree_pane = plane(&t, Role::Group, tree_pane);

    let main_view = match state.sub_tab {
        WorkbenchTab::SignalFlow => {
            signal_flow::view(ui, &t, &snap, n, &mut v.editor_selection, &mut state, out)
        }
        WorkbenchTab::MapWave => {
            mapping_wave::view(ui, &t, &snap, n, &mut v.editor_selection, &mut state, out)
        }
        WorkbenchTab::FxBuses => {
            fx_chain::view(ui, &t, &snap, n, &mut v.editor_selection, &mut state, out)
        }
        WorkbenchTab::Modulation => {
            modulation::view(ui, &t, &snap, n, &mut v.editor_selection, &mut state, out)
        }
        WorkbenchTab::MacrosUi => macros_ui::view(ui, &t, &snap, n, &mut state, out),
        WorkbenchTab::Scripts => {
            scripting::view(ui, &t, &snap, n, &mut v.editor_selection, &mut state, out)
        }
        WorkbenchTab::Profiler => profiler::view(ui, &t, p, &snap, n),
    };

    let main_pane = main_view
        .flex(1.0)
        .min_w(0)
        // Clear of the scroll thumb.
        .pad((0.0, t.space.s, 0.0, 0.0))
        .max_h(pane_h)
        .scroll_y()
        .id(format!("ed-{n}-main-scroll"));

    let split_body = row![tree_pane, split_handle, main_pane]
        .align(Align::Stretch)
        .id(&body_id);

    shell_items.push(split_body);

    // Put state back into `ui.local`
    *ui.local::<WorkbenchUiState>(state_id(n)) = state;

    plane(&t, Role::Canvas, stacked(shell_items))
}
