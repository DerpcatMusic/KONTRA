//! Ground-Up MORF 2 Mega-Patcher Instrument Editor Workbench (`PartTab::Editor`).
//!
//! 100% live-wired to `kontra_protocol::edit::{EditOp, EditorSnapshot}` on `kontra_design::ui`
//! with zero design-system violations (`0 stroke, 0 fill, 0 gap, 0 px, 0 raw, 0 chrome`):
//! - Editor root on `Plane::Stage` (`#111111`); part/editor strip tabs & actions on
//!   `Plane::Sidebar` (`#1c1c1c`) via `ui::head`.
//! - Resizable Structure Tree (`tree.rs`) on `Plane::Sidebar` + Workbench Body (`splitter`).

mod bus_rows;
pub(super) mod fx_chain;
pub(super) mod fx_stack;
pub(super) mod fx_visual;
pub(super) mod macros_ui;
mod mapping_wave;
pub(super) mod mod_dock;
pub(super) mod mod_link;
mod modulation;
pub(super) mod profiler;
mod scripting;
mod signal_flow;
mod tree;
pub(super) mod widgets;

use std::borrow::Cow;

use kontra_design::ui::{self, Plane, PressTone, SwitchKind, TextSize, TextTone};
use kontra_design::{CONTROL, SPACE};
use kontra_protocol::edit::{
    EditScope, EditorEffectSlot, EditorGroup, EditorModRoute, EditorRack, EditorScriptSlot,
    EditorSnapshot, EditorZone,
};
use morf::prelude::*;
use morf_kit::container::strip_nowrap;
use morf_kit::{ModReach, Tokens, Tone, dot};
use morf_kit_data::splitter;

use super::{Action, Part, View};
pub(in crate::app) use widgets::WorkbenchUiState;
use widgets::{ModSelection, WorkbenchTab, derive_active_rack, selected_group};

/// Equal-width columns separated by crisp 1 px seams (`ui::across`). A child with `grow > 1.0`
/// keeps its flex share.
pub(in crate::app) fn columns(t: &Tokens, items: impl IntoIterator<Item = El>) -> El {
    ui::across(
        t,
        items.into_iter().map(|child| {
            let share = if child.grow > 1.0 { child.grow } else { 1.0 };
            child.flex(share).min_w(0)
        }),
    )
    .shrink(0)
}

/// Equal cells, `across` to a row, separated by crisp 1 px seams (`ui::across` + `ui::down`).
pub(in crate::app) fn grid(t: &Tokens, cells: Vec<El>, across: usize) -> El {
    let across = across.max(1);
    let mut rows = Vec::new();
    let mut cells = cells.into_iter().peekable();
    while cells.peek().is_some() {
        let mut cols: Vec<El> = cells.by_ref().take(across).collect();
        while cols.len() < across {
            cols.push(spacer());
        }
        rows.push(columns(t, cols).min_h(CONTROL));
    }
    ui::down(t, rows).shrink(0)
}

/// `rows` with room at the right for the thumb of their scroll bar.
fn beside_thumb(rows: El) -> El {
    row![rows.flex(1.0).min_w(0), row![].w(SPACE).shrink(0)].align(Align::Stretch)
}

/// Converts a `(depth, color)` modulation pair from `widgets::mod_ring_for_target` at normalized
/// value `at` into a [`ModReach`] for [`ui::param`] or [`ui::dial`].
pub(in crate::app) fn mod_reach(at: f64, modulation: Option<(f32, Color)>) -> Option<ModReach> {
    let (depth, color) = modulation.filter(|(depth, _)| depth.abs() > 1e-4)?;
    let at = at as f32;
    let to = at + depth;
    Some(ModReach::new(at.min(to), at.max(to)).with_color(color))
}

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
                ..EditorEffectSlot::default()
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

/// A visual row can be reused for another instrument with the same script revision.
fn take_state(ui: &mut Ui, p: &Part, n: usize) -> WorkbenchUiState {
    let mut state = std::mem::take(ui.local::<WorkbenchUiState>(state_id(n)));
    let instrument = Some((p.slot, p.generation));
    if state.instrument != instrument {
        state = WorkbenchUiState {
            instrument,
            ..Default::default()
        };
        scripting::clear_local(ui, n);
    }
    state
}

/// The editor's share of the part's strip: its views, then what acts on every edit, sitting on
/// `Plane::Sidebar` (`#1c1c1c`) via [`ui::head`].
pub(super) fn strip(
    ui: &mut Ui,
    t: &Tokens,
    p: &Part,
    n: usize,
    v: &mut View,
    out: &mut Vec<Action>,
) -> (El, El) {
    let mut state = take_state(ui, p, n);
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
        let mut active = at == i;
        let tab = ui::switch(
            ui,
            t,
            format!("ed-{n}-tabs:{i}"),
            SwitchKind::Plain,
            name,
            &mut active,
            true,
        );
        if tab.changed {
            picked = Some(i);
        }
        tabs.push(tab.el);
    }
    if let Some(i) = picked {
        state.sub_tab = WorkbenchTab::from_index(i);
        let pillar = state.sub_tab.to_pillar();
        v.editor_selection.pillar = pillar;
        state.last_pillar = pillar;
    }
    *ui.local::<WorkbenchUiState>(state_id(n)) = state;

    let snap = p.editor.as_ref();
    let mut step = |what: &str, name: &str, does: Option<&String>, act: Action| {
        let r = ui::press(
            ui,
            t,
            format!("ed-{n}-{what}"),
            None,
            name,
            PressTone::Quiet,
        );
        if r.changed && does.is_some() {
            out.push(act);
        }
        // What it would change shows on hover, so the strip never moves.
        r.el.opacity(if does.is_some() { 1.0 } else { 0.4 })
            .tip(does.cloned().unwrap_or_default())
    };
    let undo = snap.filter(|s| s.can_undo).map(|s| &s.undo_label);
    let redo = snap.filter(|s| s.can_redo).map(|s| &s.redo_label);
    let undo = step("undo", "Undo", undo, Action::Undo(n));
    let redo = step("redo", "Redo", redo, Action::Redo(n));
    let mut ab_on = snap.is_some_and(|s| s.ab_original);
    let ab = ui::switch(
        ui,
        t,
        format!("ed-{n}-ab"),
        SwitchKind::Plain,
        "A/B",
        &mut ab_on,
        true,
    );
    if ab.changed {
        out.push(Action::ToggleAB(n));
    }
    let edits = snap.map_or(0, |s| s.delta_count);
    let save = ui::press(
        ui,
        t,
        format!("ed-{n}-save-delta"),
        None,
        "Save",
        if edits > 0 {
            PressTone::Primary
        } else {
            PressTone::Quiet
        },
    );
    if save.changed {
        out.push(Action::SaveDelta(n));
    }
    let views = ui::head(t, Plane::Sidebar, row(tabs), row([]));
    let end = ui::head(
        t,
        Plane::Sidebar,
        row([]),
        ui::across(
            t,
            [
                undo,
                redo,
                ab.el.tip("Hear the original"),
                save.el.tip(format!("{edits} edits to save")),
            ],
        ),
    );
    (views, end)
}

fn scroll_pane(t: &Tokens, part: usize, view: El, height: f32) -> El {
    view.pad((0.0, t.space.s, 0.0, 0.0))
        .max_h(height)
        .scroll_y()
        .id(format!("ed-{part}-main-scroll"))
}

/// `room`: the height the rack leaves under the part's header, 0 while unknown.
#[allow(clippy::too_many_lines)]
pub(super) fn view(
    ui: &mut Ui,
    t: &Tokens,
    p: &Part,
    n: usize,
    room: f32,
    v: &mut View,
    out: &mut Vec<Action>,
) -> El {
    let snap = project_snapshot(p, n);
    let part_u8 = u8::try_from(n).unwrap_or(0);
    if matches!(v.editor_selection.scope, EditScope::Part(id) if id != part_u8) {
        v.editor_selection.scope = EditScope::Part(part_u8);
    }
    // Out of `ui.local` for the frame, so `ui` stays borrowable.
    let mut state = take_state(ui, p, n);
    if !state.initialized || v.editor_selection.pillar != state.last_pillar {
        state.sub_tab = WorkbenchTab::from_pillar(v.editor_selection.pillar);
        state.last_pillar = v.editor_selection.pillar;
        state.initialized = true;
    }
    if let Some(grp) = selected_group(&v.editor_selection)
        && snap.groups.iter().any(|g| g.index == grp)
    {
        state.last_valid_group = Some(grp);
        state.explicit_root = false;
    }
    if let Some(rack) = derive_active_rack(&snap, &v.editor_selection) {
        v.editor_selection.active_rack = rack;
    }
    let mut shell_items: Vec<El> = Vec::new();

    // Edits reach every group: say so, in every view.
    if v.editor_selection.edit_all_groups {
        let exit_all = ui::press(
            ui,
            t,
            format!("ed-{n}-edit-all-banner-exit"),
            None,
            "Single Group",
            PressTone::Quiet,
        );
        if exit_all.changed {
            v.editor_selection.edit_all_groups = false;
        }
        let warn = strip_nowrap(
            t,
            [
                dot(t, Tone::Warning),
                ui::text(
                    t,
                    format!("Editing all {} groups", snap.groups.len()),
                    TextSize::Body,
                    TextTone::Warning,
                ),
            ],
        );
        shell_items.push(
            ui::head(t, Plane::Panel, warn, exit_all.el).id(format!("ed-{n}-edit-all-banner")),
        );
    }

    let body_id = format!("ed-{n}-wb-body");
    let body_w = ui.rect(&body_id).map_or(960.0, |r| r.w.max(320.0));
    // The banner takes its height out of the panes, not out of the view.
    let banner = ui
        .rect(format!("ed-{n}-edit-all-banner"))
        .filter(|_| v.editor_selection.edit_all_groups)
        .map_or(0.0, |r| r.h + t.stroke.hairline);
    let pane_h = if room > 0.0 {
        (room - banner).max(CONTROL * 12.0)
    } else {
        CONTROL * 20.0
    };
    let show_tree = match state.sub_tab {
        WorkbenchTab::Map => true,
        // The graph is itself a group navigator. Reclaim the tree's width for the signal paths.
        WorkbenchTab::Sound => {
            (!state.setup_graph_open && !*ui.local::<bool>(format!("ed-{n}-sf-max")))
                || widgets::resolve_group(&snap, &v.editor_selection, &state).is_none()
        }
        // The in-dock group picker only exists once a valid group is selected.
        WorkbenchTab::Mod => widgets::resolve_group(&snap, &v.editor_selection, &state).is_none(),
        WorkbenchTab::Script | WorkbenchTab::MixInspector => false,
    };
    let tree_parts = if show_tree {
        let (_, split_handle) = splitter(
            ui,
            t,
            &format!("ed-{n}-tree-split"),
            &mut state.tree_split,
            body_w,
            0.14,
            true,
        );
        state.tree_split = state.tree_split.clamp(0.14, 0.34);
        let tree_pane = ui::region(
            t,
            Plane::Sidebar,
            tree::view(
                ui,
                t,
                p,
                &snap,
                n,
                &mut v.editor_selection,
                &mut v.tree_folds,
                &mut state,
                out,
            ),
        )
        .w(Len::Pct(state.tree_split * 100.0))
        .min_w(CONTROL * 10.0)
        .h(pane_h)
        .shrink(0);
        Some((tree_pane, split_handle))
    } else {
        None
    };

    // Before the views: it settles which parameter a pulled modulator is nearest to this frame.
    mod_link::begin(ui, n, &snap, &mut state.mod_link);
    let pinned_dock = matches!(state.sub_tab, WorkbenchTab::Sound | WorkbenchTab::Mod);
    let main_view = match state.sub_tab {
        WorkbenchTab::Map => mapping_wave::view(
            ui,
            t,
            &snap,
            n,
            pane_h,
            v.playing,
            &mut v.editor_selection,
            &mut state,
            out,
        ),
        WorkbenchTab::Sound => signal_flow::view(
            ui,
            t,
            &snap,
            n,
            &mut v.editor_selection,
            &mut state,
            out,
            p,
            pane_h,
        ),
        WorkbenchTab::MixInspector => {
            fx_chain::view(ui, t, &snap, p, v, n, pane_h, &mut state, out)
        }
        WorkbenchTab::Mod => modulation::view(
            ui,
            t,
            &snap,
            n,
            pane_h,
            &mut v.editor_selection,
            &mut state,
            out,
        ),
        WorkbenchTab::Script => scripting::view(
            ui,
            t,
            &snap,
            n,
            pane_h,
            &mut v.editor_selection,
            &mut state,
            out,
        ),
    };

    let main_pane = if pinned_dock {
        main_view.h(pane_h)
    } else {
        scroll_pane(t, n, main_view, pane_h)
    }
    .flex(1.0)
    .min_w(0);

    if let Some((group, route)) = state.mod_link.take_inspected() {
        state.selected_mod = ModSelection::Route { group, route };
    }

    let mut body_cols: Vec<El> = Vec::with_capacity(3);
    if let Some((tree_pane, split_handle)) = tree_parts {
        body_cols.push(tree_pane);
        body_cols.push(split_handle);
    }
    body_cols.push(main_pane);
    let split_body = row(body_cols)
        .align(Align::Stretch)
        .w(Len::Fill)
        .id(&body_id);
    let cable = mod_link::cable(ui, t, &body_id, &state.mod_link);
    let split_body = stack([split_body, cable]);

    shell_items.push(split_body);

    // Put state back into `ui.local`
    *ui.local::<WorkbenchUiState>(state_id(n)) = state;

    ui::region(t, Plane::Stage, ui::down(t, shell_items))
}

#[cfg(test)]
mod tests {
    use kontra_design::Look;
    use kontra_protocol::edit::{
        EditScope, EditorBus, EditorEnvelope, EditorGroup, EditorLfo, EditorPillar, EditorSnapshot,
    };
    use morf_kit::testing::{Bench, pixel};

    use super::*;

    fn close(a: [u8; 4], b: [u8; 4]) -> bool {
        a.iter().zip(b).all(|(a, b)| a.abs_diff(b) <= 1)
    }

    #[test]
    fn tree_and_setup_enforce_solo_left_of_mute_rail_ratio_and_planes() {
        let t = Look::GRAPHITE.kit();
        let mut bench = Bench::new((1280.0, 820.0));
        Look::GRAPHITE.sync(&mut bench.ui);
        let snap = EditorSnapshot {
            part: 0,
            library_name: "Test".into(),
            buses: vec![EditorBus {
                index: 0,
                name: "Main".into(),
                ..EditorBus::default()
            }],
            groups: vec![EditorGroup {
                index: 0,
                name: "Violins".into(),
                envelope: EditorEnvelope {
                    attack_ms: 20.0,
                    hold_ms: 10.0,
                    decay_ms: 250.0,
                    sustain: 0.75,
                    release_ms: 300.0,
                },
                lfos: vec![EditorLfo {
                    index: 0,
                    wave: 0,
                    rate_hz: 2.0,
                    ..EditorLfo::default()
                }],
                ..EditorGroup::default()
            }],
            ..EditorSnapshot::default()
        };
        let p = Part {
            name: "Test".into(),
            open: true,
            editor: Some(snap),
            ..Part::default()
        };
        let mut v = View::default();
        v.editor_selection.scope = EditScope::Group { part: 0, group: 0 };
        v.editor_selection.pillar = EditorPillar::SignalFlow;
        let mut out = Vec::new();
        for _ in 0..2 {
            bench.frame(Input::default(), &mut |ui| {
                view(ui, &t, &p, 0, 760.0, &mut v, &mut out)
                    .w(1280.0)
                    .h(760.0)
            });
        }

        // Solo stands left of Mute on tree bus, tree group, and Setup Amplifier.
        for (s_id, m_id) in [
            ("ed-0-tree-bus-0-s", "ed-0-tree-bus-0-m"),
            ("ed-0-tree-grp-0-s", "ed-0-tree-grp-0-m"),
            ("ed-0-sf-grp-0-s", "ed-0-sf-grp-0-m"),
        ] {
            let (s, m) = (bench.rect(s_id), bench.rect(m_id));
            assert!(
                s.x < m.x,
                "{s_id} ({s:?}) must stand left of {m_id} ({m:?})"
            );
        }

        // Envelope canvas is strictly wider than its vertical A H D S R rail.
        let rail_box = bench.rect("ed-0-sf-env-0-a");
        let curve = bench.rect("ed-0-sf-env-curve-0");
        assert!(
            curve.w > rail_box.w,
            "envelope canvas ({curve:?}) must be wider than its param rail ({rail_box:?})"
        );

        // Tree sits on Plane::Sidebar and filter input sits in Plane::Well.
        let px = bench.render(1.0);
        let tree = bench.rect("ed-0-tree-scroll");
        let filter = bench.rect("ed-0-tree-filter");
        let sidebar = Plane::Sidebar.color(&t).to_srgb_rgba8();
        let well = Plane::Well.color(&t).to_srgb_rgba8();
        assert!(
            close(pixel(&px, tree.x + 6.0, tree.y + tree.h - 6.0), sidebar),
            "tree background must be Plane::Sidebar"
        );
        assert!(
            close(pixel(&px, filter.x + filter.w - 6.0, filter.y + 4.0), well),
            "tree filter entry must sit in Plane::Well"
        );
    }
}
