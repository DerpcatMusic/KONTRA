//! Multi-Slot Script Editor with Explicit `Compile & Apply` Draft Buffer.
//!
//! Never floods `EditOp::SetScriptSource` on every keystroke: edits stay in
//! `WorkbenchUiState.script_drafts` until the user explicitly clicks
//! **Compile & Apply** (which emits `SetScriptSource` + `RecompileScript`).

use kontra_protocol::edit::{EditOp, EditScope, EditorSelection, EditorSnapshot};
use morf::prelude::*;
use morf_kit::container::{bar, card, group, section, strip_nowrap, well};
use morf_kit::{Face, Tokens, Tone, Type, label};
use morf_kit_controls::{ToggleStyle, segmented};
use morf_kit_entry::{EntryOpts, entry};

use super::super::Action;
use super::widgets::{
    WorkbenchUiState, emit_edit, kit_btn_ghost, kit_btn_primary, kit_toggle, status_dot,
};

const SLOT_LABELS: [&str; 5] = ["Slot 1", "Slot 2", "Slot 3", "Slot 4", "Slot 5"];

#[allow(clippy::too_many_lines)]
pub(super) fn view(
    ui: &mut Ui,
    t: &Tokens,
    snap: &EditorSnapshot,
    part: usize,
    selection: &mut EditorSelection,
    state: &mut WorkbenchUiState,
    out: &mut Vec<Action>,
) -> El {
    let part_u8 = u8::try_from(part).unwrap_or(0);
    let mut slot_idx = usize::from(selection.script_slot.min(4));
    let slot_seg = segmented(
        ui,
        t,
        &format!("ed-{part}-scr-slots"),
        &mut slot_idx,
        &SLOT_LABELS,
    )
    .tabs()
    .neutral();
    if slot_seg.changed() {
        selection.script_slot = u8::try_from(slot_idx).unwrap_or(0);
        selection.scope = EditScope::Script {
            part: part_u8,
            slot: selection.script_slot,
        };
    }

    let slot_u8 = selection.script_slot.min(4);
    let active_script = snap.scripts.iter().find(|s| s.slot == slot_u8);
    let snap_source = active_script.map_or("", |s| s.source.as_str());
    let is_bypassed = active_script.is_some_and(|s| s.bypassed);
    let runs = active_script.map_or(0, |s| s.runs);
    let faults = active_script.map_or(0, |s| s.faults);
    let cpu_us = active_script.map_or(0.0, |s| s.cpu_us);
    let language = active_script.map_or("KSP", |s| {
        if s.language.is_empty() {
            "KSP"
        } else {
            s.language.as_str()
        }
    });
    let script_name = active_script.map_or("Empty Slot", |s| {
        if s.name.is_empty() {
            "Untitled Script"
        } else {
            s.name.as_str()
        }
    });

    // Sync local draft from snapshot only if not dirty or on first open / snapshot revision change
    let dirty = state.script_dirty.get(&slot_u8).copied().unwrap_or(false);
    let synced_rev = state.script_synced_rev.get(&slot_u8).copied();
    if !dirty && synced_rev != Some(snap.revision) {
        state.script_drafts.insert(slot_u8, snap_source.to_owned());
        state.script_synced_rev.insert(slot_u8, snap.revision);
    }
    let draft = state
        .script_drafts
        .entry(slot_u8)
        .or_insert_with(|| snap_source.to_owned());

    // Toolbar controls
    let (byp_el, byp_hit) = kit_toggle(
        ui,
        t,
        format!("ed-{part}-scr-{slot_u8}-byp"),
        if is_bypassed { "Bypassed" } else { "Active" },
        !is_bypassed,
        ToggleStyle::latch(Tone::Accent),
    );
    if byp_hit {
        emit_edit(
            out,
            part,
            0,
            EditOp::SetScriptBypass {
                slot: slot_u8,
                bypassed: !is_bypassed,
            },
        );
    }

    let (revert_el, revert_hit) =
        kit_btn_ghost(ui, t, format!("ed-{part}-scr-{slot_u8}-revert"), "Revert");
    if revert_hit {
        *draft = snap_source.to_owned();
        state.script_dirty.insert(slot_u8, false);
        state.script_synced_rev.insert(slot_u8, snap.revision);
    }

    let (compile_el, compile_hit) = kit_btn_primary(
        ui,
        t,
        format!("ed-{part}-scr-{slot_u8}-compile"),
        if dirty {
            "Compile & Apply *"
        } else {
            "Compile & Apply"
        },
    );
    if compile_hit {
        emit_edit(
            out,
            part,
            0,
            EditOp::SetScriptSource {
                slot: slot_u8,
                source: draft.clone(),
            },
        );
        emit_edit(out, part, 0, EditOp::RecompileScript { slot: slot_u8 });
        state.script_dirty.insert(slot_u8, false);
    }

    // Source input (draft buffer only — zero per-keystroke EditOp spam!)
    let edit_opts = EntryOpts {
        placeholder: "on init\n  message(\"Ready\")\nend on".to_owned(),
        face: Face::Mono,
        ..EntryOpts::default()
    };
    let src_r = entry(
        ui,
        t,
        &format!("ed-{part}-scr-{slot_u8}-src"),
        draft,
        &edit_opts,
    );
    if src_r.changed {
        state.script_dirty.insert(slot_u8, true);
    }

    // Multi-line read-only numbered preview of the draft
    let mut code_lines: Vec<El> = Vec::new();
    for (idx, line) in draft.lines().enumerate() {
        code_lines.push(strip_nowrap(
            t,
            [
                label(t, format!("{:>4}", idx + 1))
                    .ty(Type::Caption)
                    .face(Face::Mono)
                    .tone(Tone::Dim)
                    .el()
                    .shrink(0),
                label(t, line)
                    .ty(Type::Caption)
                    .face(Face::Mono)
                    .tone(Tone::Ink)
                    .el(),
            ],
        ));
    }
    if code_lines.is_empty() {
        code_lines.push(
            label(
                t,
                "// Empty script slot — edit source above and click Compile & Apply.",
            )
            .ty(Type::Caption)
            .face(Face::Mono)
            .tone(Tone::Dim)
            .el(),
        );
    }
    let code_preview = well(t, code_lines)
        .max_h(t.size.control * 12.0)
        .scroll_y()
        .id(format!("ed-{part}-scr-{slot_u8}-preview"));

    // Live compile / runtime diagnostics
    let mut diag_rows: Vec<El> = Vec::new();
    if let Some(s) = active_script {
        if !s.last_message.is_empty() {
            diag_rows.push(
                label(t, format!("Last message: {}", s.last_message))
                    .ty(Type::Caption)
                    .face(Face::Mono)
                    .tone(Tone::Ink)
                    .el(),
            );
        }
        for (line_no, msg) in &s.diagnostics {
            diag_rows.push(
                label(t, format!("Line {line_no}: {msg}"))
                    .ty(Type::Caption)
                    .face(Face::Mono)
                    .tone(Tone::Warning)
                    .el(),
            );
        }
    }
    if diag_rows.is_empty() {
        diag_rows.push(
            label(t, "No compiler or runtime diagnostics.")
                .ty(Type::Caption)
                .tone(Tone::Dim)
                .el(),
        );
    }

    let telemetry_text = if runs == 0 {
        format!("{language} · {script_name} · idle")
    } else {
        format!("{language} · {script_name} · {runs} runs · {faults} faults · {cpu_us:.1} µs")
    };

    group(
        t,
        [
            bar(
                t,
                [slot_seg.el()],
                [strip_nowrap(
                    t,
                    [
                        status_dot(t, is_bypassed, faults),
                        label(t, telemetry_text)
                            .ty(Type::Caption)
                            .face(Face::Mono)
                            .tone(Tone::Dim)
                            .el(),
                    ],
                )],
            ),
            card(
                t,
                [
                    bar(
                        t,
                        [label(t, format!("Slot {} Source", slot_u8 + 1))
                            .ty(Type::Label)
                            .tone(Tone::Ink)
                            .el()],
                        [byp_el, revert_el, compile_el],
                    ),
                    src_r.el,
                    code_preview,
                ],
            ),
            section(t, "Diagnostics & Console", [well(t, diag_rows)]),
        ],
    )
}
