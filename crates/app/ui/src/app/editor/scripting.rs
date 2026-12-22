//! Scripting mode: Multi-slot KSP / Luau / Native script editor with live
//! slot tabs, Bypass toggle, telemetry, editable buffer, diagnostics, and Recompile.

use std::cell::RefCell;
use std::collections::HashMap;

use kontra_design::kit;
use kontra_protocol::edit::{EditOp, EditScope, EditorSelection, EditorSnapshot};
use morf::prelude::*;

use super::super::Action;
use super::{emit_edit, script_dot};
use crate::kit::{
    Role as SurfaceRole, accent_button, button, container, dim, dim_body, edges, entry, htight,
    htight_wrap, ink_cap, latch, on_plane, section, tab, txt, vgroup, warn_cap,
};
use crate::kit_editor::{code_view, cpu_bar};
use crate::theme::{CONTROL, NOTCH, SPACE, TEXT, TIGHT};

const STARTER_KSP: &str = "on init\n  make_perfview\n  message(\"KONTRA Script Active\")\nend on\n\non ui_update\n  message(\"Synced with Edit Tab\")\nend on\n";

struct ScriptDraft {
    snapshot_base: String,
    edited: String,
    editing_open: bool,
}

thread_local! {
    static DRAFTS: RefCell<HashMap<(usize, u8), ScriptDraft>> = RefCell::new(HashMap::new());
}

fn with_draft<R>(part: usize, slot: u8, f: impl FnOnce(&mut ScriptDraft) -> R) -> Option<R> {
    DRAFTS.with(|cell| cell.borrow_mut().get_mut(&(part, slot)).map(f))
}

fn draft_for(part: usize, slot: u8, snapshot_source: &str) -> (String, bool) {
    DRAFTS.with(|cell| {
        let mut map = cell.borrow_mut();
        let e = map.entry((part, slot)).or_insert_with(|| ScriptDraft {
            snapshot_base: snapshot_source.to_owned(),
            edited: snapshot_source.to_owned(),
            editing_open: false,
        });
        if e.snapshot_base != snapshot_source {
            e.snapshot_base = snapshot_source.to_owned();
            e.edited.clone_from(&e.snapshot_base);
        }
        (e.edited.clone(), e.editing_open)
    })
}

pub(super) fn view(
    ui: &mut Ui,
    snap: &EditorSnapshot,
    part: usize,
    selection: &mut EditorSelection,
    out: &mut Vec<Action>,
) -> El {
    let part_u8 = u8::try_from(part).unwrap_or(0);
    let active_slot = match selection.scope {
        EditScope::Script { slot, .. } => slot,
        _ => selection.script_slot,
    };

    if snap.scripts.is_empty() {
        let add_r = accent_button(ui, format!("ed-{part}-scr-create"), "+ Add Script Slot 1");
        if add_r.changed {
            emit_edit(
                out,
                part,
                0,
                EditOp::SetScriptSource {
                    slot: 0,
                    source: STARTER_KSP.to_owned(),
                },
            );
            emit_edit(out, part, 0, EditOp::RecompileScript { slot: 0 });
        }
        return container::card(
            &kit(),
            [
                section("Script Processor Slots (0 / 5)"),
                dim_body(
                    "This instrument has no scripts loaded. Attach a live script to modulate notes, DSP parameters, and UI controls.",
                ),
                row![add_r.el],
            ],
        );
    }

    let slot_tabs: Vec<El> = snap
        .scripts
        .iter()
        .map(|s| {
            let label = if s.diagnostics.is_empty() {
                format!("{}: {}", s.slot + 1, s.name)
            } else {
                format!("{}: {} ({})", s.slot + 1, s.name, s.diagnostics.len())
            };
            let r = tab(
                ui,
                format!("ed-{part}-scr-slot-{}", s.slot),
                &label,
                s.slot == active_slot,
            );
            if r.changed {
                selection.script_slot = s.slot;
                selection.scope = EditScope::Script {
                    part: part_u8,
                    slot: s.slot,
                };
            }
            r.el
        })
        .collect();

    let Some(script) = snap
        .scripts
        .iter()
        .find(|s| s.slot == active_slot)
        .or_else(|| snap.scripts.first())
    else {
        return col![].w(Len::Pct(100.));
    };

    let (mut source, editing_open) = draft_for(part, script.slot, &script.source);
    let edit_toggle = latch(
        ui,
        format!("ed-{part}-scr-{}-toggle-edit", script.slot),
        "Edit",
        "Toggle inline source editor",
        editing_open,
    );
    if edit_toggle.changed {
        with_draft(part, script.slot, |d| d.editing_open = !d.editing_open);
    }

    let byp_r = latch(
        ui,
        format!("ed-{part}-scr-{}-byp", script.slot),
        if script.bypassed {
            "Bypassed"
        } else {
            "Active"
        },
        "Bypass script slot on the audio engine",
        !script.bypassed,
    );
    if byp_r.changed {
        emit_edit(
            out,
            part,
            0,
            EditOp::SetScriptBypass {
                slot: script.slot,
                bypassed: !script.bypassed,
            },
        );
    }

    let compile_r = button(
        ui,
        format!("ed-{part}-scr-{}-compile", script.slot),
        "Recompile & Apply",
        false,
    );
    if compile_r.changed {
        if source != script.source {
            emit_edit(
                out,
                part,
                0,
                EditOp::SetScriptSource {
                    slot: script.slot,
                    source: source.clone(),
                },
            );
        }
        emit_edit(out, part, 0, EditOp::RecompileScript { slot: script.slot });
    }

    let t = kit();
    let header = container::bar(
        &t,
        [htight_wrap(slot_tabs)],
        [
            script_dot(script.bypassed, script.faults),
            dim(format!(
                "{} · {} runs · {} faults",
                script.language, script.runs, script.faults
            ))
            .lines(1)
            .shrink(0),
            cpu_bar(
                ui,
                format!("ed-{part}-scr-{}-cpu", script.slot),
                script.cpu_us,
            ),
            edit_toggle.el,
            byp_r.el,
            compile_r.el,
        ],
    );

    let mut rows = vec![header];
    if !script.last_message.is_empty() {
        rows.push(container::well(
            &t,
            [htight([
                dim("MSG").shrink(0),
                ink_cap(script.last_message.clone())
                    .lines(1)
                    .grow(1.)
                    .min_w(0),
            ])],
        ));
    }
    if editing_open {
        let edit_r = entry(
            ui,
            format!("ed-{part}-scr-{}-edit", script.slot),
            "Edit script source and click Recompile & Apply...",
            &mut source,
        );
        if edit_r.changed {
            with_draft(part, script.slot, |d| d.edited = source.clone());
            emit_edit(
                out,
                part,
                0,
                EditOp::SetScriptSource {
                    slot: script.slot,
                    source: source.clone(),
                },
            );
        }
        rows.push(on_plane(
            SurfaceRole::Inset,
            edit_r
                .el
                .w(Len::Pct(100.))
                .min_h(CONTROL * 4.)
                .h(CONTROL * 5.0)
                .pad(SPACE)
                .radius(TIGHT),
        ));
    }

    rows.push(code_view(
        &format!("ed-{part}-scr-{}-code", script.slot),
        &source,
        &script.diagnostics,
    ));
    let mut diag_rows = vec![section(format!(
        "Diagnostics ({})",
        script.diagnostics.len()
    ))];
    if script.diagnostics.is_empty() {
        diag_rows.push(dim(
            "No compiler diagnostics — live script synced with engine.",
        ));
    } else {
        for (line_no, msg) in &script.diagnostics {
            diag_rows.push(
                htight([
                    warn_cap(format!("L{line_no}")).w(TEXT * 3.).shrink(0),
                    txt(msg.clone()).lines(1).min_w(0).grow(1.).tip(msg.clone()),
                ])
                .pad(edges(NOTCH, SPACE, NOTCH, SPACE))
                .w(Len::Pct(100.)),
            );
        }
    }
    rows.push(container::card(&t, diag_rows));
    vgroup(rows).w(Len::Pct(100.))
}
