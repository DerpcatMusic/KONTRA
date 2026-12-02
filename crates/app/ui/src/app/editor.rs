//! Unified Falcon/Kontakt-grade Library Editor Mode (`PartTab::Editor`):
//! one shared `EditorSelection` across three orthogonal pillars:
//! - **Components**: Hierarchy tree, mapping grid, wave/loop/purge & auto-map.
//! - **Processing**: AudioGraph / FX rack, modulation matrix, MPE curves.
//! - **Scripting**: Multi-slot KSP / Lua / Native editor, diagnostics, profiler.

mod components;
mod processing;
mod scripting;

use kontra_protocol::edit::{
    EditScope, EditorEffectSlot, EditorGroup, EditorModRoute, EditorPillar, EditorScriptSlot,
    EditorSnapshot, EditorZone,
};
use morf::prelude::*;

use super::{Action, Part, View};
use crate::kit::{button, edges, latch, rule, tab};
use crate::theme::{HAIR, SPACE, TIGHT, hairline, secondary};

fn project_snapshot(p: &Part, part_idx: usize) -> EditorSnapshot {
    if let Some(snap) = &p.editor {
        return snap.clone();
    }
    let groups: Vec<EditorGroup> = p
        .groups
        .iter()
        .enumerate()
        .map(|(i, name)| EditorGroup {
            index: i,
            name: name.clone(),
            zone_count: p.zones.iter().filter(|z| z.group == i).count(),
            muted: false,
            solo: false,
            volume_db: 0.0,
            pan: 0.0,
            tune_semitones: 0.0,
            start_rule_summary: "Always".to_owned(),
            fired_last_note: false,
            ram_bytes: 0,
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
            ..EditorZone::default()
        })
        .collect();
    let mut effects = Vec::new();
    let mut mod_routes = Vec::new();
    for (g_idx, s) in p.sounds.iter().enumerate() {
        if g_idx == 0 {
            for (slot, fx) in s.effects.iter().enumerate() {
                effects.push(EditorEffectSlot {
                    slot: u8::try_from(slot).unwrap_or(u8::MAX),
                    kind: fx.clone(),
                    bypassed: false,
                    params: Vec::new(),
                });
            }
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
            bypassed: false,
            source: String::new(),
            diagnostics: Vec::new(),
            cpu_us: 0.0,
        })
        .collect();
    EditorSnapshot {
        part: u8::try_from(part_idx).unwrap_or(0),
        library_name: p.name.clone(),
        format_tag: String::new(),
        groups,
        zones,
        effects,
        mod_routes,
        scripts,
        ..EditorSnapshot::default()
    }
}

/// Renders the unified Library Editor Mode for part `n`.
pub(super) fn view(ui: &mut Ui, p: &Part, n: usize, v: &mut View, out: &mut Vec<Action>) -> El {
    let snap = project_snapshot(p, n);

    let part_u8 = u8::try_from(n).unwrap_or(0);
    if matches!(v.editor_selection.scope, EditScope::Part(id) if id != part_u8) {
        v.editor_selection.scope = EditScope::Part(part_u8);
    }

    let mut pillars = Vec::new();
    for (pillar, label) in [
        (EditorPillar::Components, "Components"),
        (EditorPillar::Processing, "Processing"),
        (EditorPillar::Scripting, "Scripting"),
    ] {
        let active = v.editor_selection.pillar == pillar;
        let r = tab(ui, format!("ed-{n}-pillar-{label}"), label, active);
        if r.changed {
            v.editor_selection.pillar = pillar;
        }
        pillars.push(r.el);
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
        "{} · {} edits · {} pinned · {:.1} MB RAM",
        if snap.format_tag.is_empty() {
            "Library"
        } else {
            &snap.format_tag
        },
        snap.delta_count,
        snap.override_count,
        (snap.ram_bytes as f64) / (1024.0 * 1024.0),
    ))
    .fill(secondary())
    .lines(1)
    .shrink(0);

    let toolbar = row![
        row(pillars).gap(TIGHT).align(Align::Center),
        spacer(),
        status,
        undo_r.el,
        redo_r.el,
        ab_r.el,
        save_r.el,
    ]
    .gap(SPACE)
    .align(Align::Center)
    .pad(edges(TIGHT, SPACE, TIGHT, SPACE))
    .fill(Role::Raised)
    .stroke(hairline())
    .stroke_width(HAIR)
    .w(Len::Pct(100.));

    let body_el = match v.editor_selection.pillar {
        EditorPillar::Components => components::view(ui, &snap, n, &mut v.editor_selection, out),
        EditorPillar::Processing => processing::view(ui, &snap, n, &mut v.editor_selection, out),
        EditorPillar::Scripting => scripting::view(ui, &snap, n, &mut v.editor_selection, out),
    };

    col![toolbar, rule(), body_el].gap(SPACE).w(Len::Pct(100.))
}
