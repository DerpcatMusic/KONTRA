//! Script editor: syntax-highlighted inline-editable code | collapsible Watch & Console inspector,
//! with callbacks & API snippets cleanly available from the toolbar `Insert ▾` menu.
//!
//! - Renders KSP and Luau/UVIScript lines in recessed `Plane::Well` using the stateful multi-line
//!   lexer in `syntax.rs` mapped onto [`kontra_design::SyntaxPalette`].
//! - Clicking any code line selects it and turns that row itself into the live inline `entry`
//!   editor (Enter commits and advances to the next line, Esc exits inline edit back to full
//!   syntax highlighting).
//! - `+ New` never overwrites an occupied or dirty slot; `Compile` keeps dirty status until the
//!   engine acknowledges the compiled source without errors.

#[path = "syntax.rs"]
mod syntax;

use kontra_design::SyntaxPalette;
use kontra_design::ui::{
    self, Plane, PressTone, SwitchKind, TextSize, TextTone, across, down, framed, head, item,
    item_focused, press, region, switch, text,
};
use kontra_design::{CONTROL, HAIR, SPACE, TIGHT};
use kontra_protocol::edit::{EditOp, EditScope, EditorSelection, EditorSnapshot};
use morf::prelude::*;
use morf_kit::container::strip_nowrap;
use morf_kit::{Face, Tokens, Tone, Type, activated, ink_text, label};
use morf_kit_controls::segmented;
use morf_kit_entry::{EntryOpts, entry};
use morf_kit_overlay::{MenuItem, action_menu, heading, item as menu_item, separator};

use self::syntax::{ScriptLang, Span, tokenize_lines};
use super::super::Action;
use super::widgets::{WorkbenchUiState, emit_edit};

#[derive(Clone, Copy, Debug)]
enum InsertSnippetAction {
    Callback(usize),
    Api(usize),
}

const SLOT_LABELS: [&str; 5] = ["1", "2", "3", "4", "5"];
#[cfg(feature = "compat")]
const SCRIPT_LANGUAGES: [&str; 2] = ["KSP", "Luau"];

#[derive(Default)]
struct ScriptEditorLocal {
    /// Currently inline-edited `(slot, line_index)`, if any.
    editing: Option<(u8, usize)>,
}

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

fn mono_text(t: &Tokens, s: impl Into<String>, tone: Tone) -> El {
    label(t, s)
        .ty(Type::Caption)
        .face(Face::Mono)
        .tone(tone)
        .el()
        .lines(1)
        .min_w(0)
}

fn line_number(t: &Tokens, n: usize, tone: Tone) -> El {
    label(t, n.to_string())
        .ty(Type::Caption)
        .face(Face::Mono)
        .tone(tone)
        .el()
        .lines(1)
        .reserve("0000")
        .text_align(TextAlign::End)
        .shrink(0)
}

fn mono_space(t: &Tokens, ws: &str) -> El {
    let cols: usize = ws.chars().map(|c| if c == '\t' { 2 } else { 1 }).sum();
    let pad = "0".repeat(cols.max(1));
    label(t, "")
        .ty(Type::Caption)
        .face(Face::Mono)
        .tone(Tone::Dim)
        .el()
        .lines(1)
        .reserve(pad)
        .shrink(0)
}

fn render_highlighted_spans(t: &Tokens, palette: &SyntaxPalette, spans: &[Span<'_>]) -> El {
    if spans.is_empty() {
        return mono_space(t, " ");
    }
    let mut children: Vec<El> = Vec::with_capacity(spans.len());
    for span in spans {
        let text_str = span.text;
        let trimmed_start = text_str.trim_start_matches([' ', '\t']);
        let lead_len = text_str.len() - trimmed_start.len();
        if lead_len > 0
            && let Some(lead) = text_str.get(..lead_len)
        {
            children.push(mono_space(t, lead));
        }
        if trimmed_start.is_empty() {
            continue;
        }
        let core = trimmed_start.trim_end_matches([' ', '\t']);
        let trail_len = trimmed_start.len() - core.len();
        if !core.is_empty() {
            let color = span.kind.color(t, palette);
            children.push(
                ink_text(t, core, Type::Caption, Face::Mono, color)
                    .lines(1)
                    .shrink(0),
            );
        }
        if trail_len > 0
            && let Some(trail) = trimmed_start.get(core.len()..)
        {
            children.push(mono_space(t, trail));
        }
    }
    if children.is_empty() {
        children.push(mono_space(t, " "));
    }
    row(children).align(Align::Center).min_w(0)
}

fn diagnostic_tone(msg: &str) -> Tone {
    if msg.to_ascii_lowercase().contains("warn") {
        Tone::Warning
    } else {
        Tone::Danger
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
    let local_id = Id::from(format!("ed-{part}-scr-local"));
    let mut local = std::mem::take(ui.local::<ScriptEditorLocal>(local_id));

    let mut slot_idx = usize::from(selection.script_slot.min(4));
    let slot_seg = segmented(
        ui,
        t,
        &format!("ed-{part}-scr-slots"),
        &mut slot_idx,
        &SLOT_LABELS,
    )
    .neutral();
    if slot_seg.changed() {
        selection.script_slot = u8::try_from(slot_idx).unwrap_or(0);
        selection.scope = EditScope::Script {
            part: part_u8,
            slot: selection.script_slot,
        };
        local.editing = None;
    }

    let slot_occupied = |s: u8| -> bool {
        let in_snap = snap
            .scripts
            .iter()
            .find(|item| item.slot == s)
            .is_some_and(|item| !item.source.trim().is_empty());
        let is_dirty = state.script_dirty.get(&s).copied().unwrap_or(false);
        let has_draft = state
            .script_drafts
            .get(&s)
            .is_some_and(|draft| !draft.trim().is_empty());
        in_snap || is_dirty || has_draft
    };
    let first_empty_slot = (0u8..5).find(|&s| !slot_occupied(s));
    if first_empty_slot.is_some() {
        state.script_slot_full_notice = false;
    }

    let new_scr = press(
        ui,
        t,
        format!("ed-{part}-scr-new"),
        None,
        "+ New",
        PressTone::Quiet,
    );
    if new_scr.changed {
        if let Some(target_slot) = first_empty_slot {
            selection.script_slot = target_slot;
            selection.scope = EditScope::Script {
                part: part_u8,
                slot: target_slot,
            };
            let default_lang = ScriptLang::detect(default_script_language(), "");
            let starter = match default_lang {
                ScriptLang::Luau => {
                    "function on_init()\n  message(\"New Luau script\")\nend\n\nfunction on_note(e)\n  play_note(e.note, e.velocity, 0, -1)\nend"
                }
                ScriptLang::Ksp => {
                    "on init\n  message(\"New KSP script\")\nend on\n\non note\n  play_note($EVENT_NOTE, $EVENT_VELOCITY, 0, -1)\nend on"
                }
            };
            state.script_drafts.insert(target_slot, starter.to_owned());
            state.script_dirty.insert(target_slot, true);
            state.script_pending_compile.remove(&target_slot);
            state.script_active_line.insert(target_slot, 0);
            state.script_cursor_line.insert(target_slot, 0);
            state.script_slot_full_notice = false;
            local.editing = None;
        } else {
            state.script_slot_full_notice = true;
        }
    }
    let new_scr_el = if first_empty_slot.is_some() {
        new_scr.el.tip("Create a new script in the next empty slot")
    } else {
        new_scr
            .el
            .opacity(0.4)
            .tip("All 5 script slots are occupied")
    };

    let slot_u8 = selection.script_slot.min(4);
    let active_script = snap.scripts.iter().find(|s| s.slot == slot_u8);
    let snap_source = active_script.map_or("", |s| s.source.as_str());
    let is_bypassed = active_script.is_some_and(|s| s.bypassed);
    let runs = active_script.map_or(0, |s| s.runs);
    let faults = active_script.map_or(0, |s| s.faults);
    let cpu_us = active_script.map_or(0.0, |s| s.cpu_us);
    let lang_hint = active_script.map_or("", |s| s.language.as_str());
    let script_name = active_script.map_or("Empty", |s| {
        if s.name.is_empty() {
            "Untitled"
        } else {
            s.name.as_str()
        }
    });

    // Clear dirty ONLY once the engine acknowledges the compiled source at a newer revision
    // without diagnostics.
    if let Some((sent_rev, sent_source)) = state.script_pending_compile.get(&slot_u8).cloned()
        && snap.revision != sent_rev
        && snap_source == sent_source.as_str()
    {
        state.script_pending_compile.remove(&slot_u8);
        let has_errors = active_script.is_some_and(|s| !s.diagnostics.is_empty());
        if !has_errors {
            state.script_dirty.insert(slot_u8, false);
            state.script_synced_rev.insert(slot_u8, snap.revision);
        }
    }

    // Sync local draft from snapshot only if not dirty or on first open / snapshot revision change.
    let dirty = state.script_dirty.get(&slot_u8).copied().unwrap_or(false);
    let pending_compile = state.script_pending_compile.contains_key(&slot_u8);
    let synced_rev = state.script_synced_rev.get(&slot_u8).copied();
    if !dirty && !pending_compile && synced_rev != Some(snap.revision) {
        state.script_drafts.insert(slot_u8, snap_source.to_owned());
        state.script_synced_rev.insert(slot_u8, snap.revision);
    }
    let draft = state
        .script_drafts
        .entry(slot_u8)
        .or_insert_with(|| snap_source.to_owned());

    let detected_lang = ScriptLang::detect(lang_hint, draft);
    let luau_mode = detected_lang == ScriptLang::Luau;

    // Toolbar controls
    let mut enabled = !is_bypassed;
    let byp = switch(
        ui,
        t,
        format!("ed-{part}-scr-{slot_u8}-byp"),
        SwitchKind::Plain,
        "On",
        &mut enabled,
        true,
    );
    if byp.changed {
        emit_edit(
            out,
            part,
            0,
            EditOp::SetScriptBypass {
                slot: slot_u8,
                bypassed: !enabled,
            },
        );
    }

    let revert = press(
        ui,
        t,
        format!("ed-{part}-scr-{slot_u8}-revert"),
        None,
        "Revert",
        PressTone::Quiet,
    );
    if revert.changed {
        *draft = snap_source.to_owned();
        state.script_dirty.insert(slot_u8, false);
        state.script_pending_compile.remove(&slot_u8);
        state.script_synced_rev.insert(slot_u8, snap.revision);
        local.editing = None;
    }

    // Lit while the draft has unacknowledged edits.
    let compile = press(
        ui,
        t,
        format!("ed-{part}-scr-{slot_u8}-compile"),
        None,
        "Compile",
        if dirty {
            PressTone::Primary
        } else {
            PressTone::Quiet
        },
    );
    if compile.changed {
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
        // Keep dirty = true until the engine snapshot acknowledges the compiled source.
        state
            .script_pending_compile
            .insert(slot_u8, (snap.revision, draft.clone()));
        state.script_dirty.insert(slot_u8, true);
        local.editing = None;
    }

    // Toolbar `Insert ▾` popup menu (replaces the permanent 144px left snippet rail).
    let insert_anchor = format!("ed-{part}-scr-insert");
    let insert_btn = press(ui, t, &insert_anchor, None, "Insert ▾", PressTone::Quiet);
    if insert_btn.changed {
        state.script_insert_open = !state.script_insert_open;
    }
    let mut insert_items: Vec<MenuItem<InsertSnippetAction>> =
        Vec::with_capacity(CALLBACK_TEMPLATES.len() + API_SNIPPETS.len() + 3);
    insert_items.push(heading("Callbacks"));
    for (i, cb) in CALLBACK_TEMPLATES.iter().enumerate() {
        insert_items.push(menu_item(cb.name, InsertSnippetAction::Callback(i)));
    }
    insert_items.push(separator());
    insert_items.push(heading("API"));
    for (i, api) in API_SNIPPETS.iter().enumerate() {
        insert_items.push(menu_item(api.label, InsertSnippetAction::Api(i)));
    }
    let menu_t = ui::menu(t);
    let (insert_menu_raw, picked_snippet) = action_menu(
        ui,
        &menu_t,
        &insert_anchor,
        &mut state.script_insert_open,
        insert_items,
    );
    let insert_menu_opt = state
        .script_insert_open
        .then(|| ui::frame_menu(t, insert_menu_raw));

    // Collapsible Watch / Console inspector toggle.
    let insp_toggle = switch(
        ui,
        t,
        format!("ed-{part}-scr-inspector-toggle"),
        SwitchKind::Plain,
        "Watch",
        &mut state.script_inspector_open,
        true,
    );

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
    let lang_el = text(
        t,
        detected_lang.badge(),
        TextSize::Caption,
        TextTone::Secondary,
    );

    // Split draft into lines while preserving exact `\n` structure.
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

    // Clear inline editing if it belongs to a different slot or an out-of-range line, or on Escape.
    let mut editing_line = local
        .editing
        .and_then(|(s, l)| (s == slot_u8 && l < lines.len()).then_some(l));
    if editing_line.is_some() && ui.keys().iter().any(|k| k.key == Key::Escape) {
        editing_line = None;
    }

    // Apply snippet chosen from the toolbar `Insert ▾` menu.
    if let Some(action) = picked_snippet {
        match action {
            InsertSnippetAction::Callback(idx) => {
                if let Some(cb) = CALLBACK_TEMPLATES.get(idx) {
                    let snippet = if luau_mode { cb.luau } else { cb.ksp };
                    if lines.len() == 1 && lines.first().is_some_and(|l| l.trim().is_empty()) {
                        lines.clear();
                    } else {
                        lines.push(String::new());
                    }
                    let start_idx = lines.len();
                    lines.extend(snippet.split('\n').map(str::to_owned));
                    active_line = start_idx;
                    editing_line = None;
                    draft_mutated = true;
                }
            }
            InsertSnippetAction::Api(idx) => {
                if let Some(api) = API_SNIPPETS.get(idx) {
                    let snippet = if luau_mode { api.luau } else { api.ksp };
                    let insert_at = (active_line + 1).min(lines.len());
                    lines.insert(insert_at, snippet.to_owned());
                    active_line = insert_at;
                    editing_line = None;
                    draft_mutated = true;
                }
            }
        }
    }

    // Compact code status bar actions (+ Line / Del — no clunky separate top edit box!).
    let add_line = press(
        ui,
        t,
        format!("ed-{part}-scr-{slot_u8}-line-add"),
        None,
        "+ Line",
        PressTone::Quiet,
    );
    let del_line = press(
        ui,
        t,
        format!("ed-{part}-scr-{slot_u8}-line-del"),
        None,
        "Del",
        PressTone::Danger,
    );
    if add_line.changed {
        let insert_at = (active_line + 1).min(lines.len());
        lines.insert(insert_at, String::new());
        active_line = insert_at;
        editing_line = Some(insert_at);
        ui.focus(format!("ed-{part}-scr-{slot_u8}-inline-{insert_at}"));
        draft_mutated = true;
    } else if del_line.changed {
        if lines.len() > 1 {
            lines.remove(active_line);
            active_line = active_line.min(lines.len().saturating_sub(1));
        } else if let Some(first) = lines.first_mut() {
            first.clear();
        }
        editing_line = None;
        draft_mutated = true;
    }

    // Check line clicks BEFORE building rows so clicking a line turns THAT row into the live
    // inline editor immediately on the same frame!
    for idx in 0..lines.len() {
        if editing_line == Some(idx) {
            continue;
        }
        let line_id = format!("ed-{part}-scr-{slot_u8}-line-{idx}");
        if activated(ui, &line_id) {
            active_line = idx;
            editing_line = Some(idx);
            ui.focus(format!("ed-{part}-scr-{slot_u8}-inline-{idx}"));
            break;
        }
    }

    // Diagnostic jump clicks in the Console panel.
    let mut diag_rows: Vec<El> = Vec::new();
    if let Some(s) = active_script {
        if !s.last_message.is_empty() {
            diag_rows.push(console_line(t, &s.last_message, Tone::Ink));
        }
        for (di, (line_no, msg)) in s.diagnostics.iter().enumerate() {
            let jump_id = format!("ed-{part}-scr-{slot_u8}-diag-{di}");
            if activated(ui, &jump_id) && *line_no > 0 {
                let target = (*line_no as usize)
                    .saturating_sub(1)
                    .min(lines.len().saturating_sub(1));
                active_line = target;
                editing_line = None;
            }
            let tone = diagnostic_tone(msg);
            let is_active_diag =
                *line_no > 0 && (*line_no as usize).saturating_sub(1) == active_line;
            diag_rows.push(
                item(
                    t,
                    &jump_id,
                    is_active_diag || ui.hovered(&jump_id),
                    Some(t.tone(tone)),
                    mono_text(t, format!("L{line_no}: {msg}"), tone),
                    row![],
                )
                .control(A11y::new(
                    format!("Jump to diagnostic line {line_no}"),
                    "button",
                )),
            );
        }
    }

    // Drive inline editor for the currently edited row (if any) BEFORE tokenizing display rows.
    let mut inline_widget: Option<(usize, El)> = None;
    if let Some(edit_idx) = editing_line
        && edit_idx < lines.len()
    {
        let inline_id = format!("ed-{part}-scr-{slot_u8}-inline-{edit_idx}");
        let edit_opts = EntryOpts {
            face: Face::Mono,
            bare: true,
            ..EntryOpts::default()
        };
        let mut line_buf = lines.get(edit_idx).cloned().unwrap_or_default();
        let r = entry(ui, t, &inline_id, &mut line_buf, &edit_opts);
        if r.changed {
            if let Some(cell) = lines.get_mut(edit_idx) {
                *cell = line_buf;
            }
            draft_mutated = true;
        }
        if r.submitted {
            // Pressing Enter commits and moves to the next line (inserting a new line at EOF).
            let next_idx = if edit_idx + 1 < lines.len() {
                edit_idx + 1
            } else {
                lines.push(String::new());
                draft_mutated = true;
                lines.len() - 1
            };
            active_line = next_idx;
            editing_line = Some(next_idx);
            ui.focus(format!("ed-{part}-scr-{slot_u8}-inline-{next_idx}"));
        } else {
            let edit_surface = region(t, Plane::Control, r.el).h(CONTROL);
            let field = if ui.focused(&inline_id) {
                framed(t, edit_surface)
            } else {
                edit_surface
            };
            inline_widget = Some((edit_idx, field));
        }
    }

    // Tokenize all lines with stateful multi-line lexer + WCAG-verified `SyntaxPalette`.
    let syntax_palette = SyntaxPalette::of(t);
    let tokenized = tokenize_lines(detected_lang, &lines);

    // Build clickable syntax-highlighted code lines (with inline editor swapped directly into the
    // active editing row).
    let mut code_lines: Vec<El> = Vec::with_capacity(lines.len());
    for (idx, spans) in tokenized.iter().enumerate() {
        let line_id = format!("ed-{part}-scr-{slot_u8}-line-{idx}");
        let is_cur = idx == active_line;
        let diag_for_line = active_script.and_then(|s| {
            s.diagnostics
                .iter()
                .find(|(ln, _)| *ln as usize == idx + 1)
                .map(|(_, msg)| msg.as_str())
        });
        let diag_tone_opt = diag_for_line.map(diagnostic_tone);
        let mark = diag_tone_opt.map(|tone| t.tone(tone));
        let num_tone = if let Some(dt) = diag_tone_opt {
            dt
        } else if is_cur {
            Tone::Ink
        } else {
            Tone::Dim
        };

        if let Some((edit_idx, field)) = inline_widget.take_if(|(ei, _)| *ei == idx) {
            let _ = edit_idx;
            let lead = strip_nowrap(t, [line_number(t, idx + 1, num_tone), field.flex(1.0)])
                .align(Align::Center)
                .flex(1.0)
                .min_w(0);
            let mut row_el = item(t, &line_id, true, mark, lead, row![]);
            if let Some(msg) = diag_for_line {
                row_el = row_el.tip(msg.to_owned());
            }
            code_lines.push(row_el);
            continue;
        }

        let highlighted = render_highlighted_spans(t, &syntax_palette, spans);
        let lead =
            strip_nowrap(t, [line_number(t, idx + 1, num_tone), highlighted]).align(Align::Center);
        let mut styled_row = item_focused(ui, t, &line_id, is_cur, mark, lead, row![])
            .control(A11y::new(format!("Edit script line {}", idx + 1), "button"));
        if let Some(msg) = diag_for_line {
            styled_row = styled_row.tip(msg.to_owned());
        }
        code_lines.push(styled_row);
    }

    // Persist cursor, inline edit state, and mutated draft.
    state.script_active_line.insert(slot_u8, active_line);
    state.script_cursor_line.insert(slot_u8, active_line);
    local.editing = editing_line.map(|l| (slot_u8, l));
    *ui.local::<ScriptEditorLocal>(local_id) = local;
    if draft_mutated {
        *draft = lines.join("\n");
        state.script_dirty.insert(slot_u8, true);
        state.script_pending_compile.remove(&slot_u8);
    }

    let watch_vars = extract_watch_vars(draft);
    let mut watch_rows: Vec<El> = Vec::new();
    for (v_name, v_val) in &watch_vars {
        watch_rows.push(watch_row(t, v_name, v_val));
    }
    for m in &snap.macros {
        let value = format!("{:.0}%", m.value * 100.0);
        watch_rows.push(watch_row(t, &m.name, &value));
    }

    // Compact code status bar (single language indicator stays in toolbar — no duplicate badge).
    let col_pos = lines
        .get(active_line)
        .map_or(1, |l| l.chars().count().saturating_add(1));
    let mut status_items: Vec<El> = vec![mono_text(
        t,
        format!(
            "Ln {}, Col {} · {} lines",
            active_line + 1,
            col_pos,
            lines.len()
        ),
        Tone::Dim,
    )];
    if dirty {
        let status_lbl = if pending_compile {
            "Compiling…"
        } else {
            "Modified"
        };
        status_items.push(text(t, status_lbl, TextSize::Caption, TextTone::Warning));
    }
    if state.script_slot_full_notice {
        status_items.push(text(
            t,
            "All 5 script slots are occupied",
            TextSize::Caption,
            TextTone::Danger,
        ));
    }
    let code_head = head(
        t,
        Plane::Panel,
        strip_nowrap(t, status_items).align(Align::Center),
        strip_nowrap(t, [add_line.el, del_line.el]).align(Align::Center),
    );

    let body_h = ui
        .rect(format!("ed-{part}-main-scroll"))
        .map_or(CONTROL * 22.0, |r| r.h)
        - CONTROL
        - HAIR;
    let code_h = (body_h - CONTROL - HAIR).max(CONTROL * 6.0);
    // Top/bottom `TIGHT` padding inside `Plane::Well` keeps the recessed well edge crisp and
    // ensures corner plane probes on `ed-{part}-scr-{slot}-src` read pure `Plane::Well`.
    let center_pane = down(
        t,
        [
            code_head,
            region(
                t,
                Plane::Well,
                col(code_lines).align(Align::Stretch).pad((0.0, TIGHT)),
            )
            .h(code_h)
            .scroll_y()
            .id(format!("ed-{part}-scr-{slot_u8}-src")),
        ],
    )
    .grow(1.0)
    .min_w(0);

    let mut panes: Vec<El> = vec![center_pane];
    if state.script_inspector_open {
        let fault_tone = if faults > 0 { Tone::Danger } else { Tone::Ink };
        let mut right = vec![
            across(
                t,
                [
                    stat(t, "Runs", runs.to_string(), Tone::Ink).flex(1.0),
                    stat(t, "Faults", faults.to_string(), fault_tone).flex(1.0),
                ],
            ),
            stat(t, "CPU", format!("{cpu_us:.1} µs"), Tone::Ink),
            head(
                t,
                Plane::Sidebar,
                text(t, "Console", TextSize::Caption, TextTone::Secondary),
                row![],
            ),
        ];
        if !diag_rows.is_empty() {
            right.push(col(diag_rows).align(Align::Stretch));
        }
        right.push(head(
            t,
            Plane::Sidebar,
            text(t, "Watch", TextSize::Caption, TextTone::Secondary),
            row![],
        ));
        if !watch_rows.is_empty() {
            right.push(down(t, watch_rows));
        }
        let right_pane = region(t, Plane::Sidebar, down(t, right))
            .w(CONTROL * 11.0)
            .shrink(0)
            .id(format!("ed-{part}-scr-inspector"));
        panes.push(right_pane);
    }

    let toolbar = head(
        t,
        Plane::Panel,
        strip_nowrap(
            t,
            [
                slot_seg.el(),
                text(t, script_name, TextSize::Body, TextTone::Primary)
                    .tip(detected_lang.badge().to_owned()),
                new_scr_el,
                insert_btn.el.tip("Insert callback or API snippet"),
            ],
        )
        .align(Align::Center),
        strip_nowrap(
            t,
            [
                lang_el,
                insp_toggle.el.tip("Show or hide Watch & Console inspector"),
                byp.el.tip("Run this script"),
                revert.el,
                compile.el,
            ],
        )
        .align(Align::Center),
    );

    let base = region(
        t,
        Plane::Stage,
        down(t, [toolbar, across(t, panes).min_h(body_h)]),
    );
    if let Some(menu_el) = insert_menu_opt {
        stack([base, menu_el])
    } else {
        base
    }
}

fn console_line(t: &Tokens, message: &str, tone: Tone) -> El {
    row![mono_text(t, message, tone)]
        .pad((SPACE, TIGHT))
        .shrink(0)
}

fn watch_row(t: &Tokens, name: &str, value: &str) -> El {
    strip_nowrap(
        t,
        [
            mono_text(t, name, Tone::Dim),
            spacer(),
            mono_text(t, value, Tone::Ink),
        ],
    )
    .align(Align::Center)
    .pad((SPACE, 0.0))
    .h(CONTROL)
}

fn stat(t: &Tokens, name: &str, value: String, tone: Tone) -> El {
    strip_nowrap(
        t,
        [
            text(t, name, TextSize::Caption, TextTone::Secondary),
            spacer(),
            mono_text(t, value, tone),
        ],
    )
    .align(Align::Center)
    .pad((SPACE, 0.0))
    .h(CONTROL)
}

#[cfg(test)]
mod tests {
    use kontra_design::Look;
    use kontra_protocol::edit::EditorScriptSlot;
    use morf_kit::testing::{Bench, pixel};

    use super::*;

    fn close(a: [u8; 4], b: [u8; 4]) -> bool {
        a.iter().zip(b).all(|(x, y)| x.abs_diff(y) <= 2)
    }

    #[test]
    fn script_editor_paints_well_code_and_control_selected_line_over_sidebar_flanks() {
        let t = Look::GRAPHITE.kit();
        let snap = EditorSnapshot {
            scripts: vec![EditorScriptSlot {
                slot: 0,
                name: "Legato Engine".into(),
                language: "Luau".into(),
                source: "function on_init()\n  local gain = 1.0\nend".into(),
                ..EditorScriptSlot::default()
            }],
            ..EditorSnapshot::default()
        };
        let mut sel = EditorSelection::default();
        let mut state = WorkbenchUiState::default();
        let mut out = Vec::new();
        for size in [(1280.0, 820.0), (1000.0, 700.0)] {
            let mut bench = Bench::new(size);
            Look::GRAPHITE.sync(&mut bench.ui);
            let mut build = |ui: &mut Ui| {
                view(ui, &t, &snap, 0, &mut sel, &mut state, &mut out)
                    .w(size.0)
                    .h(size.1)
            };
            bench.frame(Input::default(), &mut build);
            bench.frame(Input::default(), &mut build);
            let px = bench.render(1.0);
            let line0 = bench.rect("ed-0-scr-0-line-0");
            let line1 = bench.rect("ed-0-scr-0-line-1");
            let insp = bench.rect("ed-0-scr-inspector");
            let sel_px = pixel(&px, line0.x + 1.0, line0.y + line0.h * 0.5);
            let unsel_px = pixel(&px, line1.x + 1.0, line1.y + line1.h * 0.5);
            let side_px = pixel(&px, insp.x + 1.0, insp.y + insp.h - 4.0);
            let control = Plane::Control.color(&t).to_srgb_rgba8();
            let well = Plane::Well.color(&t).to_srgb_rgba8();
            let sidebar = Plane::Sidebar.color(&t).to_srgb_rgba8();
            assert!(
                close(sel_px, control),
                "active code line {sel_px:?} != Control {control:?} at {size:?}"
            );
            assert!(
                close(unsel_px, well),
                "inactive code line {unsel_px:?} != Well {well:?} at {size:?}"
            );
            assert!(
                close(side_px, sidebar),
                "watch/console inspector {side_px:?} != Sidebar {sidebar:?} at {size:?}"
            );
        }
    }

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
}
