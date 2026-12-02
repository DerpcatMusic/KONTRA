//! Scripting pillar: Multi-slot KSP / UVI Lua / Native script editor with
//! interactive slot tabs, live editable source buffer, per-slot CPU profiler
//! bar, inline diagnostics list, bypass, and hot-reload trigger.

use std::cell::RefCell;
use std::collections::HashMap;

use kontra_protocol::edit::{EditOp, EditScope, EditorSelection, EditorSnapshot};
use morf::prelude::*;

use super::super::Action;
use crate::kit::{button, edges, latch, section, tab};
use crate::kit_editor::{code_view, cpu_bar};
use crate::theme::{CONTROL, HAIR, NOTCH, SPACE, TEXT, TIGHT, hairline, secondary};

thread_local! {
    /// Per `(part, slot)` draft buffer `(snapshot_base, edited_text)` so live
    /// typing persists across frames and re-syncs whenever the snapshot changes.
    static DRAFTS: RefCell<HashMap<(usize, u8), (String, String)>> = RefCell::new(HashMap::new());
}

fn draft_for(part: usize, slot: u8, snapshot_source: &str) -> String {
    DRAFTS.with(|cell| {
        let mut map = cell.borrow_mut();
        let entry = map
            .entry((part, slot))
            .or_insert_with(|| (snapshot_source.to_owned(), snapshot_source.to_owned()));
        if entry.0 != snapshot_source {
            entry.0.clone_from(&snapshot_source.to_owned());
            entry.1.clone_from(&entry.0);
        }
        entry.1.clone()
    })
}

fn store_draft(part: usize, slot: u8, text: String) {
    DRAFTS.with(|cell| {
        if let Some(entry) = cell.borrow_mut().get_mut(&(part, slot)) {
            entry.1 = text;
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
        _ => snap.scripts.first().map_or(0, |s| s.slot),
    };

    if snap.scripts.is_empty() {
        return col![
            section("Scripting"),
            body("This instrument has no script slots loaded.".to_owned()).fill(secondary()),
        ]
        .gap(SPACE)
        .pad(SPACE)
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

    let mut source = draft_for(part, script.slot, &script.source);
    let edit_r = text_edit(
        ui,
        format!("ed-{part}-scr-{}-edit", script.slot),
        &mut source,
        TextOpts {
            newline: morf::widgets::Newline::Enter,
            rows: 8,
            ..TextOpts::default()
        },
    );
    if edit_r.changed.changed {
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

    let byp_r = latch(
        ui,
        format!("ed-{part}-scr-{}-byp", script.slot),
        if script.bypassed {
            "Bypassed"
        } else {
            "Active"
        },
        "Toggle script bypass",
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
        "Compile & Hot-Reload",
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

    let header = row![
        row(slot_tabs).gap(TIGHT).wrap(),
        spacer(),
        caption(script.language.clone())
            .fill(secondary())
            .lines(1)
            .shrink(0),
        cpu_bar(script.cpu_us),
        byp_r.el,
        compile_r.el,
    ]
    .gap(SPACE)
    .align(Align::Center)
    .pad(edges(TIGHT, SPACE, TIGHT, SPACE))
    .fill(Role::Raised)
    .stroke(hairline())
    .stroke_width(HAIR)
    .w(Len::Pct(100.));

    let editable = edit_r
        .el
        .w(Len::Pct(100.))
        .min_h(CONTROL * 5.)
        .pad(SPACE)
        .radius(TIGHT)
        .fill(Role::Field)
        .stroke(hairline())
        .stroke_width(HAIR)
        .named(format!("{} script source", script.name));

    let preview = code_view(
        &format!("ed-{part}-scr-{}-code", script.slot),
        &source,
        &script.diagnostics,
    );

    let mut diag_rows = vec![section(&format!(
        "Diagnostics ({})",
        script.diagnostics.len()
    ))];
    if script.diagnostics.is_empty() {
        diag_rows.push(caption("No compiler diagnostics.").fill(secondary()));
    } else {
        for (line_no, msg) in &script.diagnostics {
            diag_rows.push(
                row![
                    caption(format!("L{line_no}"))
                        .fill(Role::Warning)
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
        .fill(Role::Surface)
        .stroke(hairline())
        .stroke_width(HAIR)
        .w(Len::Pct(100.));

    col![header, editable, preview, diag_panel]
        .gap(SPACE)
        .w(Len::Pct(100.))
}
