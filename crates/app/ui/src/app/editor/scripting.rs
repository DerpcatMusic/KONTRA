//! Multi-Slot Script Editor with Explicit `Compile & Apply` Draft Buffer.
//!
//! Never floods `EditOp::SetScriptSource` on every keystroke: edits stay in
//! `WorkbenchUiState.script_drafts` until the user explicitly clicks
//! **Compile & Apply** (which emits `SetScriptSource` + `RecompileScript`).

use kontra_protocol::edit::{EditOp, EditScope, EditorSelection, EditorSnapshot};
use morf::prelude::*;
use morf_kit::container::{bar, card, group, section, strip_nowrap, well};
use morf_kit::{Face, Role, Skin, Tokens, Tone, Type, activated, label};
use morf_kit_controls::{ToggleStyle, segmented};
use morf_kit_entry::{EntryOpts, entry};

use super::super::Action;
use super::widgets::{
    WorkbenchUiState, emit_edit, kit_btn_danger, kit_btn_ghost, kit_btn_primary, kit_btn_soft,
    kit_toggle, status_dot,
};

const SLOT_LABELS: [&str; 5] = ["Slot 1", "Slot 2", "Slot 3", "Slot 4", "Slot 5"];
#[cfg(feature = "compat")]
const SCRIPT_LANGUAGES: [&str; 2] = ["KSP", "Luau"];

const fn default_script_language() -> &'static str {
    #[cfg(feature = "compat")]
    {
        "KSP"
    }
    #[cfg(not(feature = "compat"))]
    {
        "Luau"
    }
}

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
    let default_lang = default_script_language();
    let language = active_script.map_or(default_lang, |s| {
        if s.language.is_empty() {
            default_lang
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

    // Language selector (`KSP` / `Luau` when `compat` is enabled; `Luau` badge otherwise)
    #[cfg(feature = "compat")]
    let lang_el = {
        let mut lang_idx = usize::from(
            language.eq_ignore_ascii_case("Luau") || language.eq_ignore_ascii_case("Lua"),
        );
        let lang_seg = segmented(
            ui,
            t,
            &format!("ed-{part}-scr-{slot_u8}-lang"),
            &mut lang_idx,
            &SCRIPT_LANGUAGES,
        )
        .neutral();
        if lang_seg.changed() {
            let next_lang = SCRIPT_LANGUAGES.get(lang_idx).copied().unwrap_or("KSP");
            emit_edit(
                out,
                part,
                0,
                EditOp::SetScriptLanguage {
                    slot: slot_u8,
                    language: next_lang.to_owned(),
                },
            );
        }
        lang_seg.el()
    };
    #[cfg(not(feature = "compat"))]
    let lang_el = label(t, "Luau")
        .ty(Type::Caption)
        .face(Face::Mono)
        .tone(Tone::Accent)
        .el();

    // Multi-line-safe line-list editor: single-line `morf_kit_entry::entry` edits ONLY
    // the currently selected line so newlines in `draft` are NEVER dropped or flattened!
    let mut lines: Vec<String> = if draft.is_empty() {
        vec![String::new()]
    } else {
        draft.split('\n').map(str::to_owned).collect()
    };
    let active_line_entry = state.script_active_line.entry(slot_u8).or_insert(0);
    if *active_line_entry >= lines.len() {
        *active_line_entry = lines.len().saturating_sub(1);
    }
    let mut active_line = *active_line_entry;
    let mut draft_mutated = false;

    let line_placeholder =
        if language.eq_ignore_ascii_case("Luau") || language.eq_ignore_ascii_case("Lua") {
            "Edit selected line (Enter inserts new line) — e.g. function onNote(e)"
        } else {
            "Edit selected line (Enter inserts new line) — e.g. on init"
        };
    let edit_opts = EntryOpts {
        placeholder: line_placeholder.to_owned(),
        face: Face::Mono,
        ..EntryOpts::default()
    };
    let mut active_text = lines.get(active_line).cloned().unwrap_or_default();
    let src_r = entry(
        ui,
        t,
        &format!("ed-{part}-scr-{slot_u8}-src"),
        &mut active_text,
        &edit_opts,
    );
    if src_r.changed {
        if let Some(cell) = lines.get_mut(active_line) {
            *cell = active_text;
        }
        draft_mutated = true;
    }

    let (add_line_el, add_line_hit) =
        kit_btn_soft(ui, t, format!("ed-{part}-scr-{slot_u8}-line-add"), "+ Line");
    let (del_line_el, del_line_hit) = kit_btn_danger(
        ui,
        t,
        format!("ed-{part}-scr-{slot_u8}-line-del"),
        "Del Line",
    );
    if add_line_hit || src_r.submitted {
        let insert_at = (active_line + 1).min(lines.len());
        lines.insert(insert_at, String::new());
        active_line = insert_at;
        draft_mutated = true;
    } else if del_line_hit {
        if lines.len() > 1 {
            lines.remove(active_line);
            active_line = active_line.min(lines.len().saturating_sub(1));
        } else if let Some(first) = lines.first_mut() {
            first.clear();
        }
        draft_mutated = true;
    }

    // Clickable multi-line numbered code view
    let mut code_lines: Vec<El> = Vec::with_capacity(lines.len());
    for (idx, line) in lines.iter().enumerate() {
        let line_id = format!("ed-{part}-scr-{slot_u8}-line-{idx}");
        if activated(ui, &line_id) {
            active_line = idx;
        }
        let is_cur = idx == active_line;
        let row = strip_nowrap(
            t,
            [
                label(t, format!("{:>4}", idx + 1))
                    .ty(Type::Caption)
                    .face(Face::Mono)
                    .tone(if is_cur { Tone::Accent } else { Tone::Dim })
                    .el()
                    .shrink(0),
                label(t, if line.is_empty() { " " } else { line.as_str() })
                    .ty(Type::Caption)
                    .face(Face::Mono)
                    .tone(Tone::Ink)
                    .el(),
            ],
        );
        let styled_row = if is_cur {
            Skin::new(Role::Control).apply(t, row)
        } else {
            row
        }
        .id(&line_id)
        .control(A11y::new(
            format!("Select script line {}", idx + 1),
            "button",
        ));
        code_lines.push(styled_row);
    }

    state.script_active_line.insert(slot_u8, active_line);
    if draft_mutated {
        *draft = lines.join("\n");
        state.script_dirty.insert(slot_u8, true);
    }

    let line_bar = bar(
        t,
        [strip_nowrap(
            t,
            [
                label(t, format!("L{}", active_line + 1))
                    .ty(Type::Caption)
                    .face(Face::Mono)
                    .tone(Tone::Accent)
                    .el()
                    .shrink(0),
                src_r.el,
            ],
        )],
        [add_line_el, del_line_el],
    );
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
                        [strip_nowrap(
                            t,
                            [
                                label(t, format!("Slot {} Source", slot_u8 + 1))
                                    .ty(Type::Label)
                                    .tone(Tone::Ink)
                                    .el(),
                                lang_el,
                            ],
                        )],
                        [byp_el, revert_el, compile_el],
                    ),
                    line_bar,
                    code_preview,
                ],
            ),
            section(t, "Diagnostics & Console", [well(t, diag_rows)]),
        ],
    )
}
