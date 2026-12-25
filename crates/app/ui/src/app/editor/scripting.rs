//! HISE × Falcon 3-Pane Scripting IDE with Explicit `Compile & Apply` Draft Buffer.
//!
//! - **Left Pane (`Callbacks & API`):** Script slot selector (`Slot 1..5` + `+ New Script`),
//!   clickable callback templates (`on_init`, `on_note`, `on_release`, `on_controller`,
//!   `on_ui_control`), and dialect-aware Luau / KSP quick-insert API helpers.
//! - **Center Pane (`Code Editor`):** Multi-line-safe editor with dialect badge
//!   (`Luau Open-Source` / `KSP`), line count, live `Compile & Apply` (`SetScriptSource` +
//!   `RecompileScript`), bypass toggle (`SetScriptBypass`), syntax-tinted numbered lines,
//!   and compilation status bar.
//! - **Right Pane (`Console & Watch`):** Live script status, compilation feedback,
//!   clickable diagnostic line-jumps, and active persistent variables / macros readout.

use kontra_protocol::edit::{EditOp, EditScope, EditorSelection, EditorSnapshot};
use morf::prelude::*;
use morf_kit::container::{bar, card, group, section, strip, strip_nowrap, well};
use morf_kit::{Face, Role, Skin, Tokens, Tone, Type, activated, dot, label};
use morf_kit_controls::{ToggleStyle, Variant, button as kit_button, segmented};
use morf_kit_entry::{EntryOpts, entry};

use super::super::Action;
use super::widgets::{
    WorkbenchUiState, emit_edit, kit_btn_danger, kit_btn_ghost, kit_btn_primary, kit_btn_soft,
    kit_toggle, status_dot,
};

const SLOT_LABELS: [&str; 5] = ["Slot 1", "Slot 2", "Slot 3", "Slot 4", "Slot 5"];
#[cfg(feature = "compat")]
const SCRIPT_LANGUAGES: [&str; 2] = ["KSP", "Luau"];

struct CallbackTemplate {
    name: &'static str,
    luau: &'static str,
    ksp: &'static str,
}

const CALLBACK_TEMPLATES: [CallbackTemplate; 5] = [
    CallbackTemplate {
        name: "on_init",
        luau: "function on_init()\n  local gain = 1.0\n  message(\"Initialized\")\nend",
        ksp: "on init\n  declare $gain := 500000\n  message(\"Initialized\")\nend on",
    },
    CallbackTemplate {
        name: "on_note",
        luau: "function on_note(e)\n  play_note(e.note, e.velocity, 0, -1)\nend",
        ksp: "on note\n  play_note($EVENT_NOTE, $EVENT_VELOCITY, 0, -1)\nend on",
    },
    CallbackTemplate {
        name: "on_release",
        luau: "function on_release(e)\n  fade_out(e.id, 45)\nend",
        ksp: "on release\n  fade_out($EVENT_ID, 45000, 1)\nend on",
    },
    CallbackTemplate {
        name: "on_controller",
        luau: "function on_controller(cc, val)\n  if cc == 1 then set_engine_par(\"cutoff\", val, 0) end\nend",
        ksp: "on controller\n  if ($CC_NUM = 1)\n    set_engine_par($ENGINE_PAR_CUTOFF, %CC[1] * 7874, 0, -1, -1)\n  end if\nend on",
    },
    CallbackTemplate {
        name: "on_ui_control",
        luau: "function on_ui_control(id, val)\n  set_engine_par(id, val, 0)\nend",
        ksp: "on ui_control($ctrl)\n  set_engine_par($ENGINE_PAR_VOLUME, $ctrl, 0, -1, -1)\nend on",
    },
];

struct ApiSnippet {
    label: &'static str,
    luau: &'static str,
    ksp: &'static str,
}

const API_SNIPPETS: [ApiSnippet; 5] = [
    ApiSnippet {
        label: "play_note",
        luau: "  play_note(e.note, e.velocity, 0, -1)",
        ksp: "  play_note($EVENT_NOTE, $EVENT_VELOCITY, 0, -1)",
    },
    ApiSnippet {
        label: "fade_out",
        luau: "  fade_out(e.id, 38)",
        ksp: "  fade_out($EVENT_ID, 38000, 1)",
    },
    ApiSnippet {
        label: "set_engine_par",
        luau: "  set_engine_par(\"cutoff\", 0.72, 0)",
        ksp: "  set_engine_par($ENGINE_PAR_CUTOFF, 500000, 0, -1, -1)",
    },
    ApiSnippet {
        label: "change_tune",
        luau: "  change_tune(e.id, 0)",
        ksp: "  change_tune($EVENT_ID, 0, 1)",
    },
    ApiSnippet {
        label: "message",
        luau: "  message(\"Ready\")",
        ksp: "  message(\"Ready\")",
    },
];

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

fn is_luau(language: &str) -> bool {
    language.eq_ignore_ascii_case("Luau") || language.eq_ignore_ascii_case("Lua")
}

fn dialect_badge_text(language: &str) -> &'static str {
    if is_luau(language) {
        "Luau Open-Source"
    } else {
        "KSP"
    }
}

fn line_tone(line: &str, is_luau_lang: bool) -> Tone {
    let trimmed = line.trim();
    if trimmed.is_empty() {
        return Tone::Dim;
    }
    if (is_luau_lang && trimmed.starts_with("--"))
        || (!is_luau_lang && (trimmed.starts_with('{') || trimmed.starts_with("//")))
    {
        return Tone::Dim;
    }
    if trimmed.starts_with("on ")
        || trimmed.starts_with("end")
        || trimmed.starts_with("function ")
        || trimmed.starts_with("if ")
        || trimmed.starts_with("declare ")
        || trimmed.starts_with("local ")
    {
        return Tone::Accent;
    }
    Tone::Ink
}

/// Extracts declared persistent/local variable names & initializers from the script draft
/// for the live `Watch` panel.
fn extract_watch_vars(source: &str) -> Vec<(String, String)> {
    let mut vars = Vec::new();
    for raw in source.lines() {
        let line = raw.trim();
        if let Some(rest) = line.strip_prefix("declare ") {
            let cleaned = rest
                .trim_start_matches("ui_knob ")
                .trim_start_matches("ui_slider ")
                .trim_start_matches("ui_button ")
                .trim_start_matches("pers ")
                .trim_start_matches("const ");
            if let Some((lhs, rhs)) = cleaned.split_once(":=") {
                vars.push((lhs.trim().to_owned(), rhs.trim().to_owned()));
            } else if let Some(name) = cleaned.split_whitespace().next() {
                vars.push((name.to_owned(), "declared".to_owned()));
            }
        } else if let Some(rest) = line.strip_prefix("local ") {
            if let Some((lhs, rhs)) = rest.split_once('=') {
                vars.push((lhs.trim().to_owned(), rhs.trim().to_owned()));
            } else if let Some(name) = rest.split_whitespace().next() {
                vars.push((name.to_owned(), "nil".to_owned()));
            }
        }
        if vars.len() >= 8 {
            break;
        }
    }
    vars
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

    let (new_scr_el, new_scr_hit) =
        kit_btn_soft(ui, t, format!("ed-{part}-scr-new"), "+ New Script");
    if new_scr_hit {
        let target_slot = (0u8..5)
            .find(|&s| {
                snap.scripts
                    .iter()
                    .find(|item| item.slot == s)
                    .is_none_or(|item| item.source.trim().is_empty())
            })
            .unwrap_or_else(|| selection.script_slot.min(4));
        selection.script_slot = target_slot;
        selection.scope = EditScope::Script {
            part: part_u8,
            slot: target_slot,
        };
        let starter = if is_luau(default_script_language()) {
            "function on_init()\n  message(\"New Luau script\")\nend\n\nfunction on_note(e)\n  play_note(e.note, e.velocity, 0, -1)\nend"
        } else {
            "on init\n  message(\"New KSP script\")\nend on\n\non note\n  play_note($EVENT_NOTE, $EVENT_VELOCITY, 0, -1)\nend on"
        };
        state.script_drafts.insert(target_slot, starter.to_owned());
        state.script_dirty.insert(target_slot, true);
        state.script_active_line.insert(target_slot, 0);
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
    let luau_mode = is_luau(language);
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

    // Language selector (`KSP` / `Luau` when `compat` is enabled; `Luau Open-Source` badge otherwise)
    #[cfg(feature = "compat")]
    let lang_el = {
        let mut lang_idx = usize::from(luau_mode);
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
    let lang_el = Skin::new(Role::Inset).apply(
        t,
        row![
            label(t, "Luau Open-Source")
                .ty(Type::Caption)
                .face(Face::Mono)
                .tone(Tone::Accent)
                .el()
        ]
        .pad((t.space.xs, t.space.m)),
    );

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

    // --- LEFT PANE: Callbacks & Quick-Insert API Helpers ---
    let mut cb_buttons: Vec<El> = Vec::with_capacity(CALLBACK_TEMPLATES.len());
    for cb in &CALLBACK_TEMPLATES {
        let btn = kit_button(
            ui,
            t,
            format!("ed-{part}-scr-{slot_u8}-cb-{}", cb.name),
            cb.name,
        )
        .label(cb.name)
        .variant(Variant::Soft)
        .tone(Tone::Ink);
        if btn.clicked() {
            let snippet = if luau_mode { cb.luau } else { cb.ksp };
            if lines.len() == 1 && lines.first().is_some_and(|l| l.trim().is_empty()) {
                lines.clear();
            } else {
                lines.push(String::new());
            }
            let start_idx = lines.len();
            lines.extend(snippet.split('\n').map(str::to_owned));
            active_line = start_idx;
            draft_mutated = true;
        }
        cb_buttons.push(btn.el().w(Len::Pct(100.0)));
    }

    let mut api_buttons: Vec<El> = Vec::with_capacity(API_SNIPPETS.len());
    for api in &API_SNIPPETS {
        let btn = kit_button(
            ui,
            t,
            format!("ed-{part}-scr-{slot_u8}-api-{}", api.label),
            api.label,
        )
        .label(api.label)
        .variant(Variant::Ghost)
        .tone(Tone::Ink);
        if btn.clicked() {
            let snippet = if luau_mode { api.luau } else { api.ksp };
            let insert_at = (active_line + 1).min(lines.len());
            lines.insert(insert_at, snippet.to_owned());
            active_line = insert_at;
            draft_mutated = true;
        }
        api_buttons.push(btn.el().w(Len::Pct(100.0)));
    }

    let left_pane = card(
        t,
        [
            bar(
                t,
                [label(t, "Callbacks & API")
                    .ty(Type::Label)
                    .tone(Tone::Ink)
                    .el()],
                [new_scr_el],
            ),
            section(t, "Callbacks", [well(t, cb_buttons)]),
            section(
                t,
                if luau_mode { "Luau API" } else { "KSP API" },
                [well(t, api_buttons)],
            ),
        ],
    )
    .w(t.size.control * 7.2)
    .shrink(0);

    // --- CENTER PANE: Code Editor ---
    let line_placeholder = if luau_mode {
        "Edit selected line (Enter inserts new line) — e.g. function on_note(e)"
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
        let has_diag = active_script
            .is_some_and(|s| s.diagnostics.iter().any(|(ln, _)| *ln as usize == idx + 1));
        let row = strip_nowrap(
            t,
            [
                label(t, format!("{:>4}", idx + 1))
                    .ty(Type::Caption)
                    .face(Face::Mono)
                    .tone(if has_diag {
                        Tone::Warning
                    } else if is_cur {
                        Tone::Accent
                    } else {
                        Tone::Dim
                    })
                    .el()
                    .shrink(0),
                label(t, if line.is_empty() { " " } else { line.as_str() })
                    .ty(Type::Caption)
                    .face(Face::Mono)
                    .tone(line_tone(line, luau_mode))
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

    // --- RIGHT PANE: Console & Watch (clickable diagnostics can jump active_line!) ---
    let mut diag_rows: Vec<El> = Vec::new();
    let diag_count = active_script.map_or(0, |s| s.diagnostics.len());
    if let Some(s) = active_script {
        if !s.last_message.is_empty() {
            diag_rows.push(
                label(t, format!("> {}", s.last_message))
                    .ty(Type::Caption)
                    .face(Face::Mono)
                    .tone(Tone::Ink)
                    .el(),
            );
        }
        for (di, (line_no, msg)) in s.diagnostics.iter().enumerate() {
            let jump_id = format!("ed-{part}-scr-{slot_u8}-diag-{di}");
            if activated(ui, &jump_id) && *line_no > 0 {
                active_line = (*line_no as usize)
                    .saturating_sub(1)
                    .min(lines.len().saturating_sub(1));
            }
            diag_rows.push(
                label(t, format!("L{line_no}: {msg}"))
                    .ty(Type::Caption)
                    .face(Face::Mono)
                    .tone(Tone::Warning)
                    .el()
                    .id(&jump_id)
                    .control(A11y::new(
                        format!("Jump to diagnostic line {line_no}"),
                        "button",
                    )),
            );
        }
    }
    if diag_rows.is_empty() {
        diag_rows.push(
            label(t, "Compiled clean — zero diagnostics.")
                .ty(Type::Caption)
                .tone(Tone::Dim)
                .el(),
        );
    }

    let line_count = lines.len();
    state.script_active_line.insert(slot_u8, active_line);
    if draft_mutated {
        *draft = lines.join("\n");
        state.script_dirty.insert(slot_u8, true);
    }

    let watch_vars = extract_watch_vars(draft);
    let mut watch_rows: Vec<El> = Vec::new();
    for (v_name, v_val) in &watch_vars {
        watch_rows.push(bar(
            t,
            [label(t, v_name.as_str())
                .ty(Type::Caption)
                .face(Face::Mono)
                .tone(Tone::Accent)
                .el()],
            [label(t, v_val.as_str())
                .ty(Type::Caption)
                .face(Face::Mono)
                .tone(Tone::Ink)
                .el()],
        ));
    }
    for m in snap.macros.iter().take(6) {
        watch_rows.push(bar(
            t,
            [label(t, format!("macro.{}", m.name))
                .ty(Type::Caption)
                .face(Face::Mono)
                .tone(Tone::Dim)
                .el()],
            [label(t, format!("{:.0}%", m.value * 100.0))
                .ty(Type::Caption)
                .face(Face::Mono)
                .tone(Tone::Ink)
                .el()],
        ));
    }
    if watch_rows.is_empty() {
        watch_rows.push(
            label(t, "No persistent variables or macros active.")
                .ty(Type::Caption)
                .tone(Tone::Dim)
                .el(),
        );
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
                src_r.el.grow(1.0),
            ],
        )
        .grow(1.0)],
        [add_line_el, del_line_el],
    );

    let code_preview = well(t, code_lines)
        .max_h(t.size.control * 14.0)
        .scroll_y()
        .id(format!("ed-{part}-scr-{slot_u8}-preview"));

    let diag_status = if faults > 0 || diag_count > 0 {
        strip_nowrap(
            t,
            [
                dot(t, Tone::Warning),
                label(
                    t,
                    format!("{diag_count} diagnostics · {faults} runtime faults"),
                )
                .ty(Type::Caption)
                .face(Face::Mono)
                .tone(Tone::Warning)
                .el(),
            ],
        )
    } else if dirty || draft_mutated {
        strip_nowrap(
            t,
            [
                dot(t, Tone::Accent),
                label(t, "Draft modified — click Compile & Apply to update engine")
                    .ty(Type::Caption)
                    .tone(Tone::Accent)
                    .el(),
            ],
        )
    } else {
        strip_nowrap(
            t,
            [
                dot(t, Tone::Success),
                label(t, "Ready · Engine synchronized")
                    .ty(Type::Caption)
                    .face(Face::Mono)
                    .tone(Tone::Dim)
                    .el(),
            ],
        )
    };

    let dialect_pill = Skin::new(Role::Inset).apply(
        t,
        row![
            label(t, dialect_badge_text(language))
                .ty(Type::Caption)
                .face(Face::Mono)
                .tone(Tone::Accent)
                .el()
        ]
        .pad((t.space.xs, t.space.m)),
    );

    let center_pane = card(
        t,
        [
            bar(
                t,
                [strip_nowrap(
                    t,
                    [
                        label(t, format!("Slot {} · {script_name}", slot_u8 + 1))
                            .ty(Type::Label)
                            .tone(Tone::Ink)
                            .el(),
                        dialect_pill,
                    ],
                )],
                [label(t, format!("{line_count} lines"))
                    .ty(Type::Caption)
                    .face(Face::Mono)
                    .tone(Tone::Dim)
                    .el()],
            ),
            line_bar,
            code_preview,
            bar(t, [diag_status], []),
        ],
    )
    .grow(1.0)
    .min_w(0.0);

    let right_pane = card(
        t,
        [
            label(t, "Console & Watch")
                .ty(Type::Label)
                .tone(Tone::Ink)
                .el(),
            strip(
                t,
                [
                    stat_pill(t, "Runs", &runs.to_string()),
                    stat_pill(t, "Faults", &faults.to_string()),
                    stat_pill(t, "CPU", &format!("{cpu_us:.1} µs")),
                ],
            ),
            section(t, "Console & Diagnostics", [well(t, diag_rows)]),
            section(t, "Watch · Vars & Macros", [well(t, watch_rows)]),
        ],
    )
    .w(t.size.control * 9.0)
    .shrink(0);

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
                [strip_nowrap(t, [slot_seg.el(), lang_el])],
                [strip_nowrap(
                    t,
                    [
                        status_dot(t, is_bypassed, faults),
                        label(t, telemetry_text)
                            .ty(Type::Caption)
                            .face(Face::Mono)
                            .tone(Tone::Dim)
                            .el(),
                        byp_el,
                        revert_el,
                        compile_el,
                    ],
                )],
            ),
            strip_nowrap(t, [left_pane, center_pane, right_pane]).align(Align::Stretch),
        ],
    )
}

fn stat_pill(t: &Tokens, caption: &str, value: &str) -> El {
    Skin::new(Role::Inset).apply(
        t,
        strip_nowrap(
            t,
            [
                label(t, caption).ty(Type::Caption).tone(Tone::Dim).el(),
                label(t, value)
                    .ty(Type::Caption)
                    .face(Face::Mono)
                    .tone(Tone::Ink)
                    .el(),
            ],
        )
        .pad((t.space.xs, t.space.s)),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn watch_extractor_parses_both_ksp_and_luau_declarations() {
        let ksp =
            "on init\n  declare $gain := 500000\n  declare ui_knob $cutoff (0, 100, 1)\nend on";
        let kv = extract_watch_vars(ksp);
        assert_eq!(kv.len(), 2);
        assert_eq!(kv[0], ("$gain".to_owned(), "500000".to_owned()));
        assert_eq!(kv[1].0, "$cutoff");

        let luau = "function on_init()\n  local depth = 0.42\n  local active\nend";
        let lv = extract_watch_vars(luau);
        assert_eq!(
            lv,
            vec![
                ("depth".to_owned(), "0.42".to_owned()),
                ("active".to_owned(), "nil".to_owned()),
            ]
        );
    }

    #[test]
    fn syntax_line_tones_distinguish_comments_keywords_and_code() {
        assert_eq!(line_tone("-- comment", true), Tone::Dim);
        assert_eq!(line_tone("function on_note(e)", true), Tone::Accent);
        assert_eq!(line_tone("  play_note(60, 100, 0, -1)", true), Tone::Ink);
        assert_eq!(line_tone("{ ksp comment }", false), Tone::Dim);
        assert_eq!(line_tone("on init", false), Tone::Accent);
    }
}
