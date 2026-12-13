//! Unified Kontakt Pro / UVI Falcon-grade Instrument Editor (`PartTab::Editor`).
//!
//! Persistent Falcon-style Structure Tree + five synchronized studio modes
//! sharing one [`EditorSelection`]:
//! - **Signal Flow** (default): Source/Group Mix, Group Insert FX, Amp AHDSR,
//!   Modulation Matrix, Instrument/Bus/Send FX, and Live Script Link.
//! - **Mapping & Wave**: Interactive Key×Velocity map, waveform/loop preview,
//!   and complete Zone parameter inspector.
//! - **FX & Buses**: Master & Bus mixer + expanded multi-chain DSP console.
//! - **Modulation**: AHDSR, LFO bank, full Modulation Matrix, and MPE curve.
//! - **Scripting**: Multi-slot live KSP / Luau / Native editor & compiler.

mod components;
mod fx_chain;
mod modulation;
mod scripting;
mod signal_flow;
mod tree;

use std::borrow::Cow;
use std::hash::{Hash, Hasher};

use kontra_protocol::edit::{
    EditScope, EditorEffectSlot, EditorGroup, EditorModRoute, EditorPillar, EditorRack,
    EditorScriptSlot, EditorSelection, EditorSnapshot, EditorZone,
};
use morf::prelude::*;

use super::{Action, Part, View};
use crate::kit::{button, edges, knob, latch, tab};
use crate::theme::{HAIR, NOTCH, SPACE, TIGHT, hairline, ink, raised, secondary};

/// Studio rotary knob with visible parameter label above and live formatted
/// physical readout below (matching Kontakt Pro / UVI Falcon parameter cells).
#[allow(clippy::too_many_arguments)]
pub(super) fn studio_knob(
    ui: &mut Ui,
    id: impl Into<Id>,
    label: &str,
    readout: &str,
    value: &mut f64,
    range: std::ops::RangeInclusive<f64>,
    default: f64,
) -> crate::kit::Response {
    let r = knob(ui, id, (label, readout), value, range, default);
    let cell = col![
        caption(label.to_owned()).fill(secondary()).lines(1),
        r.el,
        caption(readout.to_owned()).fill(ink()).lines(1),
    ]
    .gap(NOTCH)
    .align(Align::Center)
    .min_w(kontra_design::EDITOR_KNOB_CELL_MIN_W)
    .pad(edges(NOTCH, TIGHT, NOTCH, TIGHT));
    crate::kit::Response {
        changed: r.changed,
        el: cell,
    }
}

/// Deterministic drag-coalescing transaction id for continuous knob/slider drags.
pub(super) fn drag_tx_id(part: usize, kind: u64, a: usize, b: usize) -> u64 {
    ((part as u64 + 1) << 48) | (kind << 32) | (((a as u64) & 0xFFFF) << 16) | ((b as u64) & 0xFFFF)
}

fn project_snapshot(p: &Part, part_idx: usize) -> Cow<'_, EditorSnapshot> {
    if let Some(snap) = &p.editor {
        return Cow::Borrowed(snap);
    }
    let groups: Vec<EditorGroup> = p
        .groups
        .iter()
        .enumerate()
        .map(|(i, name)| EditorGroup {
            index: i,
            name: name.clone(),
            zone_count: p.zones.iter().filter(|z| z.group == i).count(),
            source_mode: "Sampler".to_owned(),
            keytrack: 1.0,
            speed: 1.0,
            start_rule_summary: "Always".to_owned(),
            ..EditorGroup::default()
        })
        .collect();
    let zones: Vec<EditorZone> = p
        .zones
        .iter()
        .enumerate()
        .map(|(i, z)| EditorZone {
            group: z.group,
            index: i,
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
    let mut effects = Vec::new();
    let mut mod_routes = Vec::new();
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
        for (r_idx, (src, tgt, _)) in s.mods.iter().enumerate() {
            mod_routes.push(EditorModRoute {
                index: r_idx,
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
    let scripts: Vec<EditorScriptSlot> = p
        .scripts
        .iter()
        .enumerate()
        .map(|(i, name)| EditorScriptSlot {
            slot: u8::try_from(i).unwrap_or(u8::MAX),
            name: name.clone(),
            language: "Script".to_owned(),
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

#[derive(Default)]
struct EditorInteractState {
    prev_buttons: bool,
    epoch: u64,
}

fn editor_memo_id(tag: &str, part: usize) -> u64 {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    (0x4B4F_4E54_5241_ED01u64, tag, part).hash(&mut h);
    h.finish()
}

fn selection_key(sel: &EditorSelection) -> u64 {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    sel.scope.hash(&mut h);
    sel.pillar.hash(&mut h);
    sel.active_rack.hash(&mut h);
    sel.group_fx_slot.hash(&mut h);
    sel.rack_fx_slot.hash(&mut h);
    sel.edit_all_groups.hash(&mut h);
    sel.script_slot.hash(&mut h);
    h.finish()
}

fn snapshot_memo_key(p: &Part, snap: &EditorSnapshot) -> u64 {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    (
        p.editor.is_some(),
        snap.part,
        snap.revision,
        snap.library_name.as_str(),
        snap.format_tag.as_str(),
        snap.delta_count,
        snap.ab_original,
    )
        .hash(&mut h);
    (
        snap.buses.len(),
        snap.groups.len(),
        snap.zones.len(),
        snap.effects.len(),
        snap.mod_routes.len(),
        snap.scripts.len(),
    )
        .hash(&mut h);
    h.finish()
}

/// Renders the unified Pro Instrument Editor for part `n`.
pub(super) fn view(ui: &mut Ui, p: &Part, n: usize, v: &mut View, out: &mut Vec<Action>) -> El {
    let snap = project_snapshot(p, n);

    let part_u8 = u8::try_from(n).unwrap_or(0);
    if matches!(v.editor_selection.scope, EditScope::Part(id) if id != part_u8) {
        v.editor_selection.scope = EditScope::Part(part_u8);
    }

    let mut pillars = Vec::new();
    for (pillar, label) in [
        (EditorPillar::SignalFlow, "Signal Flow"),
        (EditorPillar::Components, "Mapping & Wave"),
        (EditorPillar::Processing, "FX & Buses"),
        (EditorPillar::Modulation, "Modulation"),
        (EditorPillar::Scripting, "Scripts"),
    ] {
        let active = v.editor_selection.pillar == pillar;
        let r = tab(ui, format!("ed-{n}-pillar-{label}"), label, active);
        if r.changed {
            v.editor_selection.pillar = pillar;
        }
        pillars.push(r.el);
    }

    let all_grp_r = latch(
        ui,
        format!("ed-{n}-edit-all-groups"),
        "Edit All Groups",
        "Apply group edits to all groups simultaneously",
        v.editor_selection.edit_all_groups,
    );
    if all_grp_r.changed {
        v.editor_selection.edit_all_groups = !v.editor_selection.edit_all_groups;
    }

    let undo_text = if snap.undo_label.is_empty() {
        "Undo".to_owned()
    } else {
        format!("Undo: {}", snap.undo_label)
    };
    let undo_r = button(ui, format!("ed-{n}-undo"), &undo_text, false);
    if undo_r.changed && snap.can_undo {
        out.push(Action::Undo(n));
    }

    let redo_text = if snap.redo_label.is_empty() {
        "Redo".to_owned()
    } else {
        format!("Redo: {}", snap.redo_label)
    };
    let redo_r = button(ui, format!("ed-{n}-redo"), &redo_text, false);
    if redo_r.changed && snap.can_redo {
        out.push(Action::Redo(n));
    }

    let ab_label = if snap.ab_original {
        "A/B: Orig"
    } else {
        "A/B: Edit"
    };
    let ab_r = latch(
        ui,
        format!("ed-{n}-ab"),
        ab_label,
        "Toggle A/B compare",
        snap.ab_original,
    );
    if ab_r.changed {
        out.push(Action::ToggleAB(n));
    }

    let save_r = button(ui, format!("ed-{n}-save-delta"), "Save Delta", false);
    if save_r.changed {
        out.push(Action::SaveDelta(n));
    }

    let status = caption(format!(
        "{} · {}v · {}g · {}z · {} edits",
        if snap.format_tag.is_empty() {
            "Instrument"
        } else {
            &snap.format_tag
        },
        snap.active_voices,
        snap.groups.len(),
        snap.zones.len(),
        snap.delta_count,
    ))
    .fill(secondary())
    .lines(1)
    .shrink(0);

    let toolbar = row![
        row(pillars).gap(TIGHT).align(Align::Center),
        all_grp_r.el,
        spacer(),
        status,
        undo_r.el,
        redo_r.el,
        ab_r.el,
        save_r.el,
    ]
    .gap(SPACE)
    .wrap()
    .align(Align::Center)
    .pad(edges(TIGHT, SPACE, TIGHT, SPACE))
    .fill(raised())
    .stroke(hairline(), HAIR)
    .w(Len::Pct(100.));

    // Memoize Structure Tree and active Pillar workspace keyed on snapshot
    // revision + selection + menu + interaction transitions, isolating live
    // voice badges in `toolbar` outside both memos so passive mouse moves and
    // voice ticks hit `ui.memo` in O(1) while clicks/drags/keys always run.
    let buttons_now = !ui.last_buttons().is_empty();
    let wheel = ui.wheel();
    let wheel_now = wheel.x.abs() > 1e-4 || wheel.y.abs() > 1e-4;
    let other_input = !ui.keys().is_empty() || ui.focus_is_text() || v.menu.is_some() || wheel_now;
    let interact_gen = {
        let st = ui.local::<EditorInteractState>(format!("ed-{n}-interact"));
        let active_input = buttons_now || st.prev_buttons || other_input;
        st.prev_buttons = buttons_now;
        if active_input {
            st.epoch = st.epoch.wrapping_add(1);
        }
        st.epoch
    };
    let snap_key = snapshot_memo_key(p, &snap);
    let tree_voices_key = {
        let mut h = std::collections::hash_map::DefaultHasher::new();
        for g in &snap.groups {
            g.active_voices.hash(&mut h);
        }
        h.finish()
    };
    let sel_key = selection_key(&v.editor_selection);
    let menu_key = {
        let mut h = std::collections::hash_map::DefaultHasher::new();
        v.menu.as_deref().hash(&mut h);
        h.finish()
    };
    let tree_key = {
        let mut h = std::collections::hash_map::DefaultHasher::new();
        (snap_key, tree_voices_key, sel_key, interact_gen).hash(&mut h);
        h.finish()
    };
    let tree_pane = ui.memo(editor_memo_id("tree", n), tree_key, |ui| {
        tree::view(ui, &snap, n, &mut v.editor_selection, out)
    });
    // Re-hash selection after tree clicks so main pane tracks any scope change
    // on the same frame, and include the active mapping canvas rect so open/resize
    // never freezes `mapping_canvas` at its fallback width.
    let sel_key_after = selection_key(&v.editor_selection);
    let map_rect_key = (v.editor_selection.pillar == EditorPillar::Components).then(|| {
        let g_idx = match v.editor_selection.scope {
            EditScope::Group { group, .. } | EditScope::Zone { group, .. } => group,
            _ => 0,
        };
        ui.rect(format!("ed-{n}-map-{g_idx}"))
            .map(|r| (r.w.to_bits(), r.h.to_bits()))
    });
    let main_key = {
        let mut h = std::collections::hash_map::DefaultHasher::new();
        (
            snap_key,
            sel_key_after,
            menu_key,
            interact_gen,
            map_rect_key,
        )
            .hash(&mut h);
        h.finish()
    };
    let main_pane = ui.memo(editor_memo_id("main", n), main_key, |ui| {
        match v.editor_selection.pillar {
            EditorPillar::SignalFlow => {
                signal_flow::view(ui, &mut v.menu, &snap, n, &mut v.editor_selection, out)
            }
            EditorPillar::Components => {
                components::view(ui, &snap, n, &mut v.editor_selection, out)
            }
            EditorPillar::Processing => {
                fx_chain::console_view(ui, &mut v.menu, &snap, n, &mut v.editor_selection, out)
            }
            EditorPillar::Modulation => {
                modulation::view(ui, &mut v.menu, &snap, n, &v.editor_selection, out)
            }
            EditorPillar::Scripting => scripting::view(ui, &snap, n, &mut v.editor_selection, out),
        }
    });

    let workspace = row![tree_pane, main_pane.grow(1.).min_w(0)]
        .gap(SPACE)
        .w(Len::Pct(100.));

    col![toolbar, workspace].gap(SPACE).w(Len::Pct(100.))
}
