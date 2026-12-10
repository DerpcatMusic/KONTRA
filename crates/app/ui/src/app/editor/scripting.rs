//! Scripting mode: Multi-slot KSP / Luau / Native script editor with live
//! slot tabs, Bypass toggle, live sync & fault telemetry, editable source
//! buffer, syntax-highlighted preview, diagnostics, and Recompile & Apply.

use std::cell::RefCell;
use std::collections::HashMap;

use kontra_protocol::edit::{EditOp, EditScope, EditorSelection, EditorSnapshot};
use morf::prelude::*;

use super::super::Action;
use crate::kit::{accent_button, button, edges, entry, latch, section, tab};
use crate::kit_editor::{code_view, cpu_bar};
use crate::theme::{
    CONTROL, HAIR, MARK, NOTCH, SPACE, TEXT, TIGHT, hairline, ok, raised, secondary, surface,
    warning, well,
};

const STARTER_KSP: &str = "on init\n  make_perfview\n  message(\"KONTRA Script Active\")\nend on\n\non ui_update\n  message(\"Synced with Edit Tab\")\nend on\n";

struct ScriptDraft {
    snapshot_base: String,
    edited: String,
    editing_open: bool,
}

thread_local! {
    /// Per `(part, slot)` draft buffer so live typing persists across frames
    /// and re-syncs whenever the snapshot changes.
    static DRAFTS: RefCell<HashMap<(usize, u8), ScriptDraft>> = RefCell::new(HashMap::new());
}

fn draft_for(part: usize, slot: u8, snapshot_source: &str) -> (String, bool) {
    DRAFTS.with(|cell| {
        let mut map = cell.borrow_mut();
        let entry = map.entry((part, slot)).or_insert_with(|| ScriptDraft {
            snapshot_base: snapshot_source.to_owned(),
            edited: snapshot_source.to_owned(),
            editing_open: false,
        });
        if entry.snapshot_base != snapshot_source {
            entry.snapshot_base = snapshot_source.to_owned();
            entry.edited.clone_from(&entry.snapshot_base);
        }
        (entry.edited.clone(), entry.editing_open)
    })
}

fn store_draft(part: usize, slot: u8, text: String) {
    DRAFTS.with(|cell| {
        if let Some(entry) = cell.borrow_mut().get_mut(&(part, slot)) {
            entry.edited = text;
        }
    });
}

fn toggle_editing(part: usize, slot: u8) {
    DRAFTS.with(|cell| {
        if let Some(entry) = cell.borrow_mut().get_mut(&(part, slot)) {
            entry.editing_open = !entry.editing_open;
        }
    });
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
            out.push(Action::Edit {
                part,
                tx_id: 0,
                op: EditOp::SetScriptSource {
                    slot: 0,
                    source: STARTER_KSP.to_owned(),
                },
            });
            out.push(Action::Edit {
                part,
                tx_id: 0,
                op: EditOp::RecompileScript { slot: 0 },
            });
        }
        return col![
            section("Script Processor Slots (0 / 5)"),
            body("This instrument has no scripts loaded. Attach a live script to modulate notes, DSP parameters, and UI controls.")
                .fill(secondary()),
            row![add_r.el],
        ]
        .gap(SPACE)
        .pad(SPACE)
        .fill(surface())
        .stroke(hairline(), HAIR)
        .w(Len::Pct(100.));
    }

    let mut slot_tabs = Vec::new();
    for s in &snap.scripts {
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
        slot_tabs.push(r.el);
    }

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
        toggle_editing(part, script.slot);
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
        out.push(Action::Edit {
            part,
            tx_id: 0,
            op: EditOp::SetScriptBypass {
                slot: script.slot,
                bypassed: !script.bypassed,
            },
        });
    }

    let compile_r = button(
        ui,
        format!("ed-{part}-scr-{}-compile", script.slot),
        "Recompile & Apply",
        false,
    );
    if compile_r.changed {
        if source != script.source {
            out.push(Action::Edit {
                part,
                tx_id: 0,
                op: EditOp::SetScriptSource {
                    slot: script.slot,
                    source: source.clone(),
                },
            });
        }
        out.push(Action::Edit {
            part,
            tx_id: 0,
            op: EditOp::RecompileScript { slot: script.slot },
        });
    }

    let sync_dot = if script.bypassed {
        secondary()
    } else if script.faults > 0 {
        Fill::from(warning())
    } else {
        ok()
    };
    let telemetry = format!(
        "{} · {} runs · {} faults",
        script.language, script.runs, script.faults
    );

    let header = row![
        row(slot_tabs).gap(TIGHT).wrap(),
        spacer(),
        El::empty()
            .w(MARK * 2.0)
            .h(MARK * 2.0)
            .radius(MARK)
            .fill(sync_dot)
            .shrink(0),
        caption(telemetry).fill(secondary()).lines(1).shrink(0),
        cpu_bar(
            ui,
            format!("ed-{part}-scr-{}-cpu", script.slot),
            script.cpu_us
        ),
        edit_toggle.el,
        byp_r.el,
        compile_r.el,
    ]
    .gap(SPACE)
    .align(Align::Center)
    .pad(edges(TIGHT, SPACE, TIGHT, SPACE))
    .fill(raised())
    .stroke(hairline(), HAIR)
    .w(Len::Pct(100.));

    let mut rows = vec![header];
    if !script.last_message.is_empty() {
        rows.push(
            row![
                caption("MSG").fill(secondary()).shrink(0),
                caption(script.last_message.clone())
                    .lines(1)
                    .grow(1.)
                    .min_w(0),
            ]
            .gap(TIGHT)
            .pad(edges(NOTCH, SPACE, NOTCH, SPACE))
            .fill(well())
            .stroke(hairline(), HAIR)
            .w(Len::Pct(100.)),
        );
    }

    if editing_open {
        let edit_id = format!("ed-{part}-scr-{}-edit", script.slot);
        let edit_r = entry(
            ui,
            &edit_id,
            "Edit script source and click Recompile & Apply...",
            &mut source,
        );
        if edit_r.changed {
            store_draft(part, script.slot, source.clone());
            out.push(Action::Edit {
                part,
                tx_id: 0,
                op: EditOp::SetScriptSource {
                    slot: script.slot,
                    source: source.clone(),
                },
            });
        }
        let editable = edit_r
            .el
            .w(Len::Pct(100.))
            .min_h(CONTROL * 4.)
            .h(CONTROL * 5.0)
            .pad(SPACE)
            .radius(TIGHT)
            .fill(well())
            .stroke(hairline(), HAIR);
        rows.push(editable);
    }

    let preview = code_view(
        &format!("ed-{part}-scr-{}-code", script.slot),
        &source,
        &script.diagnostics,
    );

    let mut diag_rows = vec![section(format!(
        "Diagnostics ({})",
        script.diagnostics.len()
    ))];
    if script.diagnostics.is_empty() {
        diag_rows.push(
            caption("No compiler diagnostics — live script synced with engine.").fill(secondary()),
        );
    } else {
        for (line_no, msg) in &script.diagnostics {
            diag_rows.push(
                row![
                    caption(format!("L{line_no}"))
                        .fill(warning())
                        .w(TEXT * 3.)
                        .shrink(0),
                    body(msg.clone())
                        .lines(1)
                        .min_w(0)
                        .grow(1.)
                        .tip(msg.clone()),
                ]
                .gap(TIGHT)
                .align(Align::Center)
                .pad(edges(NOTCH, SPACE, NOTCH, SPACE))
                .w(Len::Pct(100.)),
            );
        }
    }
    let diag_panel = col(diag_rows)
        .gap(NOTCH)
        .pad(SPACE)
        .fill(surface())
        .stroke(hairline(), HAIR)
        .w(Len::Pct(100.));

    rows.push(preview);
    rows.push(diag_panel);
    col(rows).gap(SPACE).w(Len::Pct(100.))
}
