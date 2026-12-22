//! Unified Kontakt Pro / UVI Falcon-grade Instrument Editor (`PartTab::Editor`).

mod components;
mod fx_chain;
mod modulation;
mod scripting;
mod signal_flow;
mod tree;

use std::borrow::Cow;
use std::hash::{Hash, Hasher};

use kontra_design::kit;
use kontra_protocol::edit::{
    EditOp, EditScope, EditorEffectSlot, EditorGroup, EditorModRoute, EditorPillar, EditorRack,
    EditorScriptSlot, EditorSelection, EditorSnapshot, EditorZone,
};
use morf::prelude::*;

use super::{Action, Part, View};
use crate::kit::{
    Tone, button, container, dim, edges, hstrip, htight, ink_cap, knob, latch, tab, tone_box,
    vgroup, vhair,
};
use crate::theme::{MARK, NOTCH, TIGHT};

pub(super) fn hash_val<T: Hash>(v: &T) -> u64 {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    v.hash(&mut h);
    h.finish()
}

pub(super) fn emit_edit(out: &mut Vec<Action>, part: usize, tx_id: u64, op: EditOp) {
    out.push(Action::Edit { part, tx_id, op });
}

pub(super) fn selected_group(sel: &EditorSelection) -> usize {
    match sel.scope {
        EditScope::Group { group, .. } | EditScope::Zone { group, .. } => group,
        _ => 0,
    }
}

pub(super) fn target_groups(snap: &EditorSnapshot, all: bool, fallback: usize) -> Vec<usize> {
    if all {
        snap.groups.iter().map(|g| g.index).collect()
    } else {
        vec![fallback]
    }
}

pub(super) fn format_pan(pan: f64) -> String {
    let pct = (pan * 100.0).round() as i32;
    if pct.abs() <= 1 {
        "C".to_owned()
    } else if pct < 0 {
        format!("L{}", -pct)
    } else {
        format!("R{pct}")
    }
}

pub(super) fn script_dot(bypassed: bool, faults: u32) -> El {
    let tone = if bypassed {
        Tone::Dim
    } else if faults > 0 {
        Tone::Warning
    } else {
        Tone::Success
    };
    tone_box(MARK * 2.0, MARK * 2.0, tone)
        .radius(MARK)
        .shrink(0)
}

/// Studio rotary knob with parameter label above and live readout below.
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
    let el = vhair([dim(label).lines(1), r.el, ink_cap(readout).lines(1)])
        .align(Align::Center)
        .min_w(kontra_design::EDITOR_KNOB_CELL_MIN_W)
        .pad(edges(NOTCH, TIGHT, NOTCH, TIGHT));
    crate::kit::Response {
        changed: r.changed,
        el,
    }
}

/// Shared Volume / Pan / Tune rotary knob triplet used by Instrument, Group, and Zone editors.
pub(super) fn mix_knobs(
    ui: &mut Ui,
    prefix: &str,
    labels: [&str; 3],
    values: &mut [f64; 3],
) -> (bool, [El; 3]) {
    let readouts = [
        format!("{:+.1} dB", values[0]),
        format_pan(values[1]),
        format!("{:+.1} st", values[2]),
    ];
    let v = studio_knob(
        ui,
        format!("{prefix}-vol"),
        labels[0],
        &readouts[0],
        &mut values[0],
        -60.0..=12.0,
        0.0,
    );
    let p = studio_knob(
        ui,
        format!("{prefix}-pan"),
        labels[1],
        &readouts[1],
        &mut values[1],
        -1.0..=1.0,
        0.0,
    );
    let t = studio_knob(
        ui,
        format!("{prefix}-tune"),
        labels[2],
        &readouts[2],
        &mut values[2],
        -24.0..=24.0,
        0.0,
    );
    (v.changed || p.changed || t.changed, [v.el, p.el, t.el])
}

pub(super) fn drag_tx_id(part: usize, kind: u64, a: usize, b: usize) -> u64 {
    ((part as u64 + 1) << 48) | (kind << 32) | (((a as u64) & 0xFFFF) << 16) | ((b as u64) & 0xFFFF)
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
    let scripts = p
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

fn selection_key(sel: &EditorSelection) -> u64 {
    hash_val(&(
        &sel.scope,
        sel.pillar,
        sel.active_rack,
        sel.group_fx_slot,
        sel.rack_fx_slot,
        sel.edit_all_groups,
        sel.script_slot,
    ))
}

pub(super) fn view(ui: &mut Ui, p: &Part, n: usize, v: &mut View, out: &mut Vec<Action>) -> El {
    let snap = project_snapshot(p, n);
    let part_u8 = u8::try_from(n).unwrap_or(0);
    if matches!(v.editor_selection.scope, EditScope::Part(id) if id != part_u8) {
        v.editor_selection.scope = EditScope::Part(part_u8);
    }

    let pillars: Vec<El> = [
        (EditorPillar::SignalFlow, "Signal Flow"),
        (EditorPillar::Components, "Mapping & Wave"),
        (EditorPillar::Processing, "FX & Buses"),
        (EditorPillar::Modulation, "Modulation"),
        (EditorPillar::Scripting, "Scripts"),
    ]
    .into_iter()
    .map(|(pillar, label)| {
        let r = tab(
            ui,
            format!("ed-{n}-pillar-{label}"),
            label,
            v.editor_selection.pillar == pillar,
        );
        if r.changed {
            v.editor_selection.pillar = pillar;
        }
        r.el
    })
    .collect();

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

    let lbl = |base: &str, detail: &str| {
        if detail.is_empty() {
            base.to_owned()
        } else {
            format!("{base}: {detail}")
        }
    };
    let undo_r = button(
        ui,
        format!("ed-{n}-undo"),
        &lbl("Undo", &snap.undo_label),
        false,
    );
    if undo_r.changed && snap.can_undo {
        out.push(Action::Undo(n));
    }
    let redo_r = button(
        ui,
        format!("ed-{n}-redo"),
        &lbl("Redo", &snap.redo_label),
        false,
    );
    if redo_r.changed && snap.can_redo {
        out.push(Action::Redo(n));
    }
    let ab_r = latch(
        ui,
        format!("ed-{n}-ab"),
        if snap.ab_original {
            "A/B: Orig"
        } else {
            "A/B: Edit"
        },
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

    let status = dim(format!(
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
    .lines(1)
    .shrink(0);

    let toolbar = container::bar(
        &kit(),
        [htight(pillars), all_grp_r.el],
        [status, undo_r.el, redo_r.el, ab_r.el, save_r.el],
    );

    let buttons_now = !ui.last_buttons().is_empty();
    let wheel = ui.wheel();
    let other_input = !ui.keys().is_empty()
        || ui.focus_is_text()
        || v.menu.is_some()
        || wheel.x.abs() > 1e-4
        || wheel.y.abs() > 1e-4;
    let interact_gen = {
        let st = ui.local::<EditorInteractState>(format!("ed-{n}-interact"));
        let active = buttons_now || st.prev_buttons || other_input;
        st.prev_buttons = buttons_now;
        if active {
            st.epoch = st.epoch.wrapping_add(1);
        }
        st.epoch
    };
    let snap_key = hash_val(&(
        (
            p.editor.is_some(),
            snap.part,
            snap.revision,
            snap.library_name.as_str(),
            snap.format_tag.as_str(),
            snap.delta_count,
            snap.ab_original,
        ),
        (
            snap.buses.len(),
            snap.groups.len(),
            snap.zones.len(),
            snap.effects.len(),
            snap.mod_routes.len(),
            snap.scripts.len(),
        ),
    ));
    let voices_key = {
        let mut h = std::collections::hash_map::DefaultHasher::new();
        for g in &snap.groups {
            g.active_voices.hash(&mut h);
        }
        h.finish()
    };
    let tree_key = hash_val(&(
        snap_key,
        voices_key,
        selection_key(&v.editor_selection),
        interact_gen,
    ));
    let tree_pane = ui.memo(
        hash_val(&(0x4B4F_4E54_5241_ED01u64, "tree", n)),
        tree_key,
        |ui| tree::view(ui, &snap, n, &mut v.editor_selection, out),
    );
    let main_key = hash_val(&(
        snap_key,
        selection_key(&v.editor_selection),
        v.menu.as_deref(),
        interact_gen,
    ));
    let main_pane = ui.memo(
        hash_val(&(0x4B4F_4E54_5241_ED01u64, "main", n)),
        main_key,
        |ui| match v.editor_selection.pillar {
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
        },
    );

    vgroup([
        toolbar,
        hstrip([tree_pane, main_pane.grow(1.).min_w(0)]).align(Align::Start),
    ])
}
