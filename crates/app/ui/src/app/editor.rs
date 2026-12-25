//! Ground-Up MORF 2 Mega-Patcher Instrument Editor Workbench (`PartTab::Editor`).
//!
//! 100% live-wired to `kontra_protocol::edit::{EditOp, EditorSnapshot}` with zero
//! design-system violations (`0 stroke, 0 fill, 0 gap, 0 px, 0 raw, 0 chrome`):
//! - One flush panel: a toolbar (tabs, all-groups latch, undo, redo, A/B, save), a warning
//!   line while edits reach every group, then the tree and the active tab, split by hairlines.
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

use kontra_design::{hhair, kit, tally};
use kontra_protocol::edit::{
    EditScope, EditorEffectSlot, EditorGroup, EditorModRoute, EditorRack, EditorScriptSlot,
    EditorSnapshot, EditorZone,
};
use morf::prelude::*;
use morf_kit::container::strip_nowrap;
use morf_kit::{Role, Tokens, Tone, Type, dot, label, rule};
use morf_kit_controls::{ToggleStyle, segmented};
use morf_kit_data::splitter;

use super::{Action, Part, View};
use widgets::{WorkbenchTab, WorkbenchUiState, kit_btn_ghost, kit_btn_primary, kit_toggle};
pub(super) use widgets::{
    cell_grid, columns, kit_bar, kit_bar_tapered, line, plane, stacked, title,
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

#[allow(clippy::too_many_lines)]
pub(super) fn view(ui: &mut Ui, p: &Part, n: usize, v: &mut View, out: &mut Vec<Action>) -> El {
    let t: Tokens = kit();
    let snap = project_snapshot(p, n);
    let part_u8 = u8::try_from(n).unwrap_or(0);
    if matches!(v.editor_selection.scope, EditScope::Part(id) if id != part_u8) {
        v.editor_selection.scope = EditScope::Part(part_u8);
    }

    // Pull per-part workbench UI state out of `ui.local` so `&mut Ui` stays borrowable
    let state_id = Id::from(format!("ed-{n}-wb-state"));
    let mut state = std::mem::take(ui.local::<WorkbenchUiState>(state_id));

    // Sync sub_tab if external code (or tests) updated `v.editor_selection.pillar`
    if !state.initialized || v.editor_selection.pillar != state.last_pillar {
        state.sub_tab = WorkbenchTab::from_pillar(v.editor_selection.pillar);
        state.last_pillar = v.editor_selection.pillar;
        state.initialized = true;
    }

    // --- 1. Top Workbench Toolbar ---
    let mut tab_idx = state.sub_tab.index();
    let tabs_seg = segmented(
        ui,
        &t,
        &format!("ed-{n}-tabs"),
        &mut tab_idx,
        &WorkbenchTab::LABELS,
    )
    .tabs()
    .neutral();
    if tabs_seg.changed() {
        let next = WorkbenchTab::from_index(tab_idx);
        state.sub_tab = next;
        if let Some(pillar) = next.to_pillar() {
            v.editor_selection.pillar = pillar;
            state.last_pillar = pillar;
        }
    }

    let (all_grp_el, all_grp_hit) = kit_toggle(
        ui,
        &t,
        format!("ed-{n}-edit-all-groups"),
        "All groups",
        v.editor_selection.edit_all_groups,
        ToggleStyle::latch(Tone::Warning),
    );
    if all_grp_hit {
        v.editor_selection.edit_all_groups = !v.editor_selection.edit_all_groups;
    }

    let (undo_el, undo_hit) = kit_btn_ghost(ui, &t, format!("ed-{n}-undo"), "Undo");
    if undo_hit && snap.can_undo {
        out.push(Action::Undo(n));
    }
    let (redo_el, redo_hit) = kit_btn_ghost(ui, &t, format!("ed-{n}-redo"), "Redo");
    if redo_hit && snap.can_redo {
        out.push(Action::Redo(n));
    }
    // What each would change shows on hover, so the toolbar never moves.
    let undo_el = undo_el
        .opacity(if snap.can_undo { 1.0 } else { 0.4 })
        .tip(snap.undo_label.clone());
    let redo_el = redo_el
        .opacity(if snap.can_redo { 1.0 } else { 0.4 })
        .tip(snap.redo_label.clone());

    let (ab_el, ab_hit) = kit_toggle(
        ui,
        &t,
        format!("ed-{n}-ab"),
        "A/B",
        snap.ab_original,
        ToggleStyle::latch(Tone::Accent),
    );
    let ab_el = ab_el.tip("Hear the original");
    if ab_hit {
        out.push(Action::ToggleAB(n));
    }

    let (save_el, save_hit) = kit_btn_primary(ui, &t, format!("ed-{n}-save-delta"), "Save");
    if save_hit {
        out.push(Action::SaveDelta(n));
    }

    let edits = if snap.delta_count == 0 {
        spacer()
    } else {
        tally(format!("{} edits", snap.delta_count), "00 edits", Tone::Dim)
    };
    let toolbar = line(
        &t,
        [tabs_seg.el(), all_grp_el],
        [edits, hhair([undo_el, redo_el, ab_el, save_el])],
    );

    let mut shell_items: Vec<El> = vec![toolbar, rule(&t)];

    // --- 2. Prominent Warning Banner when `Edit All Groups` is active ---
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
            line(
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

    // --- 3. Resizable Tree + Active Sub-Tab Body ---
    let body_id = format!("ed-{n}-wb-body");
    let body_w = ui.rect(&body_id).map_or(960.0, |r| r.w.max(320.0));
    // The part's own two header rows, this toolbar and the next part's header stay in view.
    let pane_h = ui.rect("rack").map_or(t.size.control * 20.0, |r| {
        (r.h - t.size.control * 5.5).max(t.size.control * 12.0)
    });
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
        WorkbenchTab::Profiler => profiler::view(ui, &t, p, &snap, n, &mut state),
    };

    let main_pane = main_view
        .grow(1.0)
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
    *ui.local::<WorkbenchUiState>(state_id) = state;

    plane(&t, Role::Group, stacked(shell_items))
}
