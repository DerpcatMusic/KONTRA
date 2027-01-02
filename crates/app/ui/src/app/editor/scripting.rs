//! Script editor: virtualized syntax-highlighted inline-editable code | collapsible Watch &
//! Console inspector, with callbacks & API snippets cleanly available from the toolbar `Insert ▾`
//! menu and cached incremental line search in the code header.
//!
//! - Renders KSP and Luau/UVIScript lines in recessed `Plane::Well` using the stateful multi-line
//!   lexer in `syntax.rs` mapped onto [`kontra_design::SyntaxPalette`].
//! - Maintains a per-slot cached document index (`line_ranges`, per-line cross-line [`LexState`]
//!   checkpoints, and `watch_vars`) so idle, scroll, hover, and single-line edit frames stay
//!   bounded by the visible rows on idle frames instead of splitting, lexing, or building UI nodes for the whole
//!   document.
//! - Clicking any visible code line selects it and turns that row itself into the live inline
//!   `entry` editor (Enter commits and advances to the next line, Esc exits inline edit back to
//!   full syntax highlighting).
//! - `+ New` never overwrites an occupied or dirty slot; `Compile` keeps dirty status until the
//!   engine acknowledges the compiled source without errors.

#[path = "syntax.rs"]
mod syntax;

use std::collections::{HashMap, hash_map::Entry};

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

use self::syntax::{LexState, ScriptLang, advance_lex_state, tokenize_line};
use super::super::Action;
use super::widgets::{WorkbenchUiState, emit_edit};

#[derive(Clone, Copy, Debug)]
enum InsertSnippetAction {
    VelocityControls,
    Callback(usize),
    Api(usize),
}

const SLOT_LABELS: [&str; 5] = ["1", "2", "3", "4", "5"];
#[cfg(feature = "compat")]
const SCRIPT_LANGUAGES: [&str; 2] = ["KSP", "Luau"];

/// Lines rendered above and below the visible viewport to keep wheel scrolling seamless.
const VIEWPORT_OVERSCAN_LINES: usize = 6;
/// Byte ceiling for per-line display syntax highlighting; inline editing always edits the full line.
const MAX_HIGHLIGHT_BYTES: usize = 1024;
/// Upper bound on text/space elements built for one visible line (guards minified data lines).
const MAX_LINE_TOKEN_ELS: usize = 96;
/// Upper bound on monospace columns reserved for a single whitespace run.
const MAX_SPACE_COLS: usize = 64;
/// Upper bound on Console diagnostic rows rendered at once in the inspector sidebar.
const MAX_CONSOLE_DIAGNOSTICS: usize = 64;

const fn gutter_reserve_for(line_count: usize) -> &'static str {
    if line_count < 10_000 {
        "0000"
    } else if line_count < 100_000 {
        "00000"
    } else if line_count < 1_000_000 {
        "000000"
    } else {
        "0000000"
    }
}

fn scan_line_ranges(draft: &str) -> Vec<(usize, usize)> {
    let mut ranges = Vec::new();
    let mut start = 0usize;
    for (i, b) in draft.bytes().enumerate() {
        if b == b'\n' {
            ranges.push((start, i));
            start = i + 1;
        }
    }
    ranges.push((start, draft.len()));
    ranges
}

fn is_watch_decl_line(line: &str) -> bool {
    let trimmed = line.trim();
    trimmed.starts_with("declare ") || trimmed.starts_with("local ")
}

/// Cached per-slot document index enabling O(visible) rendering and incremental line edits.
struct CachedScriptDoc {
    lang_hint: String,
    lang: ScriptLang,
    doc_gen: u64,
    /// Byte `(start, end)` range inside `draft` for each line (`len >= 1`).
    line_ranges: Vec<(usize, usize)>,
    /// Multi-line [`LexState`] at the start of each line (`len == line_ranges.len()`).
    line_states: Vec<LexState>,
    /// Cached declared variable names/initializers for the Watch inspector.
    watch_vars: Vec<(String, String)>,
    gutter_reserve: &'static str,
}

impl CachedScriptDoc {
    fn build(draft: &str, lang_hint: &str, next_gen: u64) -> Self {
        let lang = ScriptLang::detect(lang_hint, draft);
        let line_ranges = scan_line_ranges(draft);
        let mut line_states = Vec::with_capacity(line_ranges.len());
        let mut st = LexState::default();
        for &(s, e) in &line_ranges {
            line_states.push(st);
            let line = draft.get(s..e).unwrap_or("");
            st = advance_lex_state(lang, st, line);
        }
        let gutter_reserve = gutter_reserve_for(line_ranges.len());
        Self {
            lang_hint: lang_hint.to_owned(),
            lang,
            doc_gen: next_gen,
            line_ranges,
            line_states,
            watch_vars: extract_watch_vars(draft),
            gutter_reserve,
        }
    }

    fn rebuild_in_place(&mut self, draft: &str, lang_hint: &str) {
        let next_gen = self.doc_gen.wrapping_add(1);
        *self = Self::build(draft, lang_hint, next_gen);
    }

    fn line_count(&self) -> usize {
        self.line_ranges.len()
    }

    fn line_str<'a>(&self, draft: &'a str, idx: usize) -> &'a str {
        self.line_ranges
            .get(idx)
            .and_then(|&(s, e)| draft.get(s..e))
            .unwrap_or("")
    }

    fn line_state(&self, idx: usize) -> LexState {
        self.line_states.get(idx).copied().unwrap_or_default()
    }

    fn propagate_lex_states(&mut self, draft: &str, from_idx: usize) {
        let mut st = self.line_state(from_idx);
        let total = self.line_ranges.len();
        for i in from_idx..total {
            let line = self.line_str(draft, i);
            let next = advance_lex_state(self.lang, st, line);
            if let Some(next_slot) = self.line_states.get_mut(i + 1) {
                if *next_slot == next {
                    break;
                }
                *next_slot = next;
            }
            st = next;
        }
    }

    fn replace_line(&mut self, draft: &mut String, lang_hint: &str, idx: usize, new_line: &str) {
        let Some(&(start, end)) = self.line_ranges.get(idx) else {
            return;
        };
        if !(start <= end
            && end <= draft.len()
            && draft.is_char_boundary(start)
            && draft.is_char_boundary(end))
        {
            self.rebuild_in_place(draft, lang_hint);
            return;
        }
        let had_watch = is_watch_decl_line(draft.get(start..end).unwrap_or(""));
        let has_watch = is_watch_decl_line(new_line);
        draft.replace_range(start..end, new_line);

        if new_line.contains('\n') {
            self.rebuild_in_place(draft, lang_hint);
            return;
        }

        let old_len = end.saturating_sub(start);
        let new_len = new_line.len();
        if let Some(cell) = self.line_ranges.get_mut(idx) {
            cell.1 = start + new_len;
        }
        if new_len > old_len {
            let diff = new_len - old_len;
            for range in self.line_ranges.iter_mut().skip(idx + 1) {
                range.0 += diff;
                range.1 += diff;
            }
        } else if old_len > new_len {
            let diff = old_len - new_len;
            for range in self.line_ranges.iter_mut().skip(idx + 1) {
                range.0 = range.0.saturating_sub(diff);
                range.1 = range.1.saturating_sub(diff);
            }
        }

        self.propagate_lex_states(draft, idx);
        if had_watch || has_watch {
            self.watch_vars = extract_watch_vars(draft);
        }
        self.gutter_reserve = gutter_reserve_for(self.line_ranges.len());
        self.doc_gen = self.doc_gen.wrapping_add(1);
    }

    fn insert_line(&mut self, draft: &mut String, lang_hint: &str, insert_at: usize, text: &str) {
        let count = self.line_ranges.len();
        let insert_at = insert_at.min(count);
        if text.contains('\n') {
            if insert_at == count {
                draft.push('\n');
                draft.push_str(text);
            } else if let Some(&(at_byte, _)) = self.line_ranges.get(insert_at)
                && at_byte <= draft.len()
                && draft.is_char_boundary(at_byte)
            {
                let mut payload = String::with_capacity(text.len() + 1);
                payload.push_str(text);
                payload.push('\n');
                draft.insert_str(at_byte, &payload);
            }
            self.rebuild_in_place(draft, lang_hint);
            return;
        }

        if insert_at == count {
            let new_start = draft.len() + 1;
            draft.push('\n');
            draft.push_str(text);
            let new_end = draft.len();
            self.line_ranges.push((new_start, new_end));
            let prev_idx = count.saturating_sub(1);
            let prev_st = self.line_state(prev_idx);
            let prev_line = self.line_str(draft, prev_idx);
            let new_st = advance_lex_state(self.lang, prev_st, prev_line);
            self.line_states.push(new_st);
        } else if let Some(&(at_byte, _)) = self.line_ranges.get(insert_at)
            && at_byte <= draft.len()
            && draft.is_char_boundary(at_byte)
        {
            let mut payload = String::with_capacity(text.len() + 1);
            payload.push_str(text);
            payload.push('\n');
            let shift = payload.len();
            draft.insert_str(at_byte, &payload);
            for range in self.line_ranges.iter_mut().skip(insert_at) {
                range.0 += shift;
                range.1 += shift;
            }
            self.line_ranges
                .insert(insert_at, (at_byte, at_byte + text.len()));
            let entry_st = self.line_state(insert_at);
            self.line_states.insert(insert_at, entry_st);
            self.propagate_lex_states(draft, insert_at);
        } else {
            self.rebuild_in_place(draft, lang_hint);
            return;
        }

        if is_watch_decl_line(text) {
            self.watch_vars = extract_watch_vars(draft);
        }
        self.gutter_reserve = gutter_reserve_for(self.line_ranges.len());
        self.doc_gen = self.doc_gen.wrapping_add(1);
    }

    fn remove_line(&mut self, draft: &mut String, lang_hint: &str, idx: usize) {
        let count = self.line_ranges.len();
        if count <= 1 {
            draft.clear();
            self.line_ranges.clear();
            self.line_ranges.push((0, 0));
            self.line_states.clear();
            self.line_states.push(LexState::Normal);
            self.watch_vars.clear();
            self.gutter_reserve = gutter_reserve_for(1);
            self.doc_gen = self.doc_gen.wrapping_add(1);
            return;
        }
        let Some(&(start, end)) = self.line_ranges.get(idx) else {
            return;
        };
        let had_watch = is_watch_decl_line(draft.get(start..end).unwrap_or(""));

        if idx + 1 < count {
            let rm_end = end + 1;
            if !(start <= rm_end
                && rm_end <= draft.len()
                && draft.is_char_boundary(start)
                && draft.is_char_boundary(rm_end))
            {
                self.rebuild_in_place(draft, lang_hint);
                return;
            }
            let shift = rm_end.saturating_sub(start);
            draft.replace_range(start..rm_end, "");
            self.line_ranges.remove(idx);
            for range in self.line_ranges.iter_mut().skip(idx) {
                range.0 = range.0.saturating_sub(shift);
                range.1 = range.1.saturating_sub(shift);
            }
            if idx + 1 < self.line_states.len() {
                self.line_states.remove(idx + 1);
            }
            self.propagate_lex_states(draft, idx);
        } else {
            let rm_start = start.saturating_sub(1);
            if !(rm_start <= end
                && end <= draft.len()
                && draft.is_char_boundary(rm_start)
                && draft.is_char_boundary(end))
            {
                self.rebuild_in_place(draft, lang_hint);
                return;
            }
            draft.replace_range(rm_start..end, "");
            self.line_ranges.pop();
            self.line_states.pop();
        }

        if had_watch {
            self.watch_vars = extract_watch_vars(draft);
        }
        self.gutter_reserve = gutter_reserve_for(self.line_ranges.len());
        self.doc_gen = self.doc_gen.wrapping_add(1);
    }

    fn append_snippet(&mut self, draft: &mut String, lang_hint: &str, snippet: &str) -> usize {
        let start_idx = if self.line_count() == 1 && self.line_str(draft, 0).trim().is_empty() {
            draft.clear();
            draft.push_str(snippet);
            0
        } else {
            let idx = self.line_count() + 1;
            draft.push_str("\n\n");
            draft.push_str(snippet);
            idx
        };
        self.rebuild_in_place(draft, lang_hint);
        start_idx.min(self.line_count().saturating_sub(1))
    }
}

struct CachedDiagnostics {
    slot: u8,
    revision: u64,
    count: usize,
    /// Maps 1-based line number -> first diagnostic index in `EditorScriptSlot::diagnostics`.
    by_line: HashMap<usize, usize>,
}

#[derive(Default)]
struct ScriptSearchState {
    query: String,
    cached_slot: u8,
    cached_gen: u64,
    cached_query: String,
    /// Sorted unique 0-based line indices matching `query`.
    match_lines: Vec<usize>,
    match_cursor: usize,
}

impl ScriptSearchState {
    fn ensure_fresh(&mut self, slot: u8, doc_gen: u64, draft: &str) {
        if self.query.is_empty() {
            self.match_lines.clear();
            self.cached_query.clear();
            self.match_cursor = 0;
            return;
        }
        if self.cached_slot == slot && self.cached_gen == doc_gen && self.cached_query == self.query
        {
            return;
        }
        find_matching_lines(draft, &self.query, &mut self.match_lines);
        self.cached_slot = slot;
        self.cached_gen = doc_gen;
        self.cached_query.clone_from(&self.query);
        if self.match_cursor >= self.match_lines.len() {
            self.match_cursor = 0;
        }
    }

    fn jump_from(&mut self, active_line: usize) -> Option<usize> {
        if self.match_lines.is_empty() {
            return None;
        }
        let pos = match self.match_lines.binary_search(&active_line) {
            Ok(i) => i,
            Err(i) if i < self.match_lines.len() => i,
            Err(_) => 0,
        };
        self.match_cursor = pos;
        self.match_lines.get(pos).copied()
    }

    fn step_next(&mut self) -> Option<usize> {
        let len = self.match_lines.len();
        if len == 0 {
            return None;
        }
        self.match_cursor = (self.match_cursor + 1) % len;
        self.match_lines.get(self.match_cursor).copied()
    }

    fn step_prev(&mut self) -> Option<usize> {
        let len = self.match_lines.len();
        if len == 0 {
            return None;
        }
        self.match_cursor = if self.match_cursor == 0 {
            len - 1
        } else {
            self.match_cursor - 1
        };
        self.match_lines.get(self.match_cursor).copied()
    }

    fn is_match_line(&self, line_idx: usize) -> bool {
        !self.match_lines.is_empty() && self.match_lines.binary_search(&line_idx).is_ok()
    }
}

fn contains_ascii_case_insensitive(haystack: &[u8], needle_lower: &[u8]) -> bool {
    let nlen = needle_lower.len();
    if nlen == 0 {
        return true;
    }
    if haystack.len() < nlen {
        return false;
    }
    let Some(&first) = needle_lower.first() else {
        return true;
    };
    let last_start = haystack.len() - nlen;
    let mut i = 0usize;
    while i <= last_start {
        if let Some(&b) = haystack.get(i)
            && b.to_ascii_lowercase() == first
        {
            let matched = needle_lower.iter().enumerate().skip(1).all(|(k, &nb)| {
                haystack
                    .get(i + k)
                    .is_some_and(|hb| hb.to_ascii_lowercase() == nb)
            });
            if matched {
                return true;
            }
        }
        i += 1;
    }
    false
}

fn find_matching_lines(draft: &str, query: &str, out: &mut Vec<usize>) {
    out.clear();
    if query.is_empty() {
        return;
    }
    if query.is_ascii() {
        let needle_lower: Vec<u8> = query.bytes().map(|b| b.to_ascii_lowercase()).collect();
        for (line_idx, line) in draft.split('\n').enumerate() {
            if contains_ascii_case_insensitive(line.as_bytes(), &needle_lower) {
                out.push(line_idx);
            }
        }
    } else {
        let needle_lower = query.to_lowercase();
        for (line_idx, line) in draft.split('\n').enumerate() {
            if line.to_lowercase().contains(&needle_lower) {
                out.push(line_idx);
            }
        }
    }
}

#[derive(Default)]
struct ScriptEditorLocal {
    /// Currently inline-edited `(slot, line_index)`, if any.
    editing: Option<(u8, usize)>,
    /// Cached line-index + multi-line lexer state per script slot.
    docs: HashMap<u8, CachedScriptDoc>,
    /// Last rendered visible line window `[start, end)` per slot (bounds click polling).
    last_visible: HashMap<u8, (usize, usize)>,
    /// Cached find query + matching line indices.
    search: ScriptSearchState,
    /// Cached line -> diagnostic index lookup for the active script slot.
    diag_cache: Option<CachedDiagnostics>,
}

impl ScriptEditorLocal {
    fn start_draft(
        &mut self,
        state: &mut WorkbenchUiState,
        selection: &mut EditorSelection,
        part: u8,
        slot: u8,
        starter: &str,
    ) {
        selection.script_slot = slot;
        selection.scope = EditScope::Script { part, slot };
        state.script_drafts.insert(slot, starter.to_owned());
        state.script_dirty.insert(slot, true);
        state.script_pending_compile.remove(&slot);
        state.script_active_line.insert(slot, 0);
        state.script_cursor_line.insert(slot, 0);
        state.script_slot_full_notice = false;
        self.docs.remove(&slot);
        self.search.cached_query.clear();
        self.last_visible.remove(&slot);
        self.editing = None;
    }
}

pub(super) fn clear_local(ui: &mut Ui, part: usize) {
    *ui.local::<ScriptEditorLocal>(Id::from(format!("ed-{part}-scr-local"))) =
        ScriptEditorLocal::default();
}

struct CallbackTemplate {
    name: &'static str,
    luau_label: &'static str,
    luau: &'static str,
    ksp: &'static str,
}

const CALLBACK_TEMPLATES: [CallbackTemplate; 5] = [
    CallbackTemplate {
        name: "on_init",
        luau_label: "onInit",
        luau: "function onInit()\n  print(\"Initialized\")\nend",
        ksp: "on init\n  declare $gain := 500000\n  message(\"Initialized\")\nend on",
    },
    CallbackTemplate {
        name: "on_note",
        luau_label: "onNote",
        luau: "function onNote(e)\n  postEvent(e)\nend",
        ksp: "on note\n  play_note($EVENT_NOTE, $EVENT_VELOCITY, 0, -1)\nend on",
    },
    CallbackTemplate {
        name: "on_release",
        luau_label: "onRelease",
        luau: "function onRelease(e)\n  postEvent(e)\nend",
        ksp: "on release\n  fade_out($EVENT_ID, 45000, 1)\nend on",
    },
    CallbackTemplate {
        name: "on_controller",
        luau_label: "onController",
        luau: "function onController(e)\n  if e.controller == 1 then print(e.value) end\n  postEvent(e)\nend",
        ksp: "on controller\n  if ($CC_NUM = 1)\n    set_engine_par($ENGINE_PAR_CUTOFF, %CC[1] * 7874, 0, -1, -1)\n  end if\nend on",
    },
    CallbackTemplate {
        name: "on_ui_control",
        luau_label: "Knob.changed",
        luau: "local depth = Knob(\"Depth\", 0, 0, 1)\ndepth.changed = function(self)\n  print(self.value)\nend",
        ksp: "on ui_control($ctrl)\n  set_engine_par($ENGINE_PAR_VOLUME, $ctrl, 0, -1, -1)\nend on",
    },
];

struct ApiSnippet {
    label: &'static str,
    luau_label: &'static str,
    luau: &'static str,
    ksp: &'static str,
}

const API_SNIPPETS: [ApiSnippet; 5] = [
    ApiSnippet {
        label: "play_note",
        luau_label: "playNote",
        luau: "  playNote(e.note, e.velocity, 250)",
        ksp: "  play_note($EVENT_NOTE, $EVENT_VELOCITY, 0, -1)",
    },
    ApiSnippet {
        label: "fade_out",
        luau_label: "fadeout",
        luau: "  fadeout(e.id, 38, true)",
        ksp: "  fade_out($EVENT_ID, 38000, 1)",
    },
    ApiSnippet {
        label: "set_engine_par",
        luau_label: "postEvent",
        luau: "  postEvent(e)",
        ksp: "  set_engine_par($ENGINE_PAR_CUTOFF, 500000, 0, -1, -1)",
    },
    ApiSnippet {
        label: "change_tune",
        luau_label: "changeTune",
        luau: "  changeTune(e.id, 0)",
        ksp: "  change_tune($EVENT_ID, 0, 1)",
    },
    ApiSnippet {
        label: "message",
        luau_label: "print",
        luau: "  print(\"Ready\")",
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

fn floor_utf8_boundary(s: &str, max_bytes: usize) -> usize {
    if max_bytes >= s.len() {
        return s.len();
    }
    let mut end = max_bytes;
    while end > 0 && !s.is_char_boundary(end) {
        end -= 1;
    }
    end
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

fn line_number(t: &Tokens, n: usize, tone: Tone, reserve: &'static str) -> El {
    label(t, n.to_string())
        .ty(Type::Caption)
        .face(Face::Mono)
        .tone(tone)
        .el()
        .lines(1)
        .reserve(reserve)
        .text_align(TextAlign::End)
        .shrink(0)
}

fn mono_space(t: &Tokens, ws: &str) -> El {
    let cols: usize = ws
        .chars()
        .map(|c| if c == '\t' { 2 } else { 1 })
        .sum::<usize>()
        .clamp(1, MAX_SPACE_COLS);
    let pad = "0".repeat(cols);
    label(t, "")
        .ty(Type::Caption)
        .face(Face::Mono)
        .tone(Tone::Dim)
        .el()
        .lines(1)
        .reserve(pad)
        .shrink(0)
}

fn render_highlighted_line(
    t: &Tokens,
    palette: &SyntaxPalette,
    lang: ScriptLang,
    start_state: LexState,
    raw_line: &str,
) -> El {
    let cutoff = floor_utf8_boundary(raw_line, MAX_HIGHLIGHT_BYTES);
    let display_slice = raw_line.get(..cutoff).unwrap_or("");
    let truncated_chars = if cutoff < raw_line.len() {
        raw_line
            .get(cutoff..)
            .map_or(0, |tail| tail.chars().count())
    } else {
        0
    };
    let (spans, _) = tokenize_line(lang, start_state, display_slice);
    if spans.is_empty() && truncated_chars == 0 {
        return mono_space(t, " ");
    }

    let mut children: Vec<El> = Vec::with_capacity(spans.len().min(MAX_LINE_TOKEN_ELS) + 2);
    let mut emitted_bytes = 0usize;
    let mut hit_span_cap = false;

    for span in &spans {
        if children.len() >= MAX_LINE_TOKEN_ELS {
            hit_span_cap = true;
            break;
        }
        let text_str = span.text;
        let trimmed_start = text_str.trim_start_matches([' ', '\t']);
        let lead_len = text_str.len() - trimmed_start.len();
        if lead_len > 0
            && let Some(lead) = text_str.get(..lead_len)
        {
            children.push(mono_space(t, lead));
        }
        if !trimmed_start.is_empty() {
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
        emitted_bytes += text_str.len();
    }

    if hit_span_cap
        && let Some(rest) = display_slice.get(emitted_bytes..)
        && !rest.is_empty()
    {
        children.push(
            ink_text(t, rest, Type::Caption, Face::Mono, t.tone(Tone::Ink))
                .lines(1)
                .shrink(0),
        );
    }
    if truncated_chars > 0 {
        children.push(mono_text(t, format!(" … (+{truncated_chars} chars)"), Tone::Dim).shrink(0));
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

fn visible_line_range(
    line_count: usize,
    scroll_y: f32,
    view_h: f32,
    row_h: f32,
    overscan: usize,
) -> (usize, usize) {
    if line_count == 0 || row_h <= 0.0 {
        return (0, 0);
    }
    let first_in_view =
        ((f64::from(scroll_y) - f64::from(TIGHT)).max(0.0) / f64::from(row_h)).floor() as usize;
    let visible_count = (f64::from(view_h) / f64::from(row_h)).ceil().max(1.0) as usize + 1;
    let start = first_in_view.saturating_sub(overscan).min(line_count);
    let end = first_in_view
        .saturating_add(visible_count)
        .saturating_add(overscan)
        .min(line_count);
    (start, end)
}

fn scroll_line_into_view(
    ui: &mut Ui,
    src_id: &str,
    line_idx: usize,
    view_h: f32,
    row_h: f32,
    current_scroll: f32,
    max_scroll: f32,
) -> f32 {
    let line_top = (f64::from(TIGHT) + (line_idx as f64) * f64::from(row_h)) as f32;
    let line_bot = line_top + row_h;
    let next = if line_top < current_scroll {
        (line_top - row_h).max(0.0)
    } else if line_bot > current_scroll + view_h {
        (line_bot - view_h + row_h).max(0.0)
    } else {
        return current_scroll;
    }
    .min(max_scroll);
    ui.set_scroll_y(src_id, next);
    next
}

#[allow(clippy::too_many_arguments, clippy::too_many_lines)]
pub(super) fn view(
    ui: &mut Ui,
    t: &Tokens,
    snap: &EditorSnapshot,
    part: usize,
    pane_h: f32,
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
            .is_some_and(|item| item.source.bytes().any(|b| !b.is_ascii_whitespace()));
        let is_dirty = state.script_dirty.get(&s).copied().unwrap_or(false);
        let has_draft = state
            .script_drafts
            .get(&s)
            .is_some_and(|draft| draft.bytes().any(|b| !b.is_ascii_whitespace()));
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
            let default_lang = ScriptLang::detect(default_script_language(), "");
            let starter = match default_lang {
                ScriptLang::Luau => {
                    "function onInit()\n  print(\"New Luau script\")\nend\n\nfunction onNote(e)\n  postEvent(e)\nend"
                }
                ScriptLang::Ksp => {
                    "on init\n  message(\"New KSP script\")\nend on\n\non note\n  play_note($EVENT_NOTE, $EVENT_VELOCITY, 0, -1)\nend on"
                }
            };
            local.start_draft(state, selection, part_u8, target_slot, starter);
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
    // without diagnostics (compare by reference — never clone the full source per frame).
    let compile_acked =
        state
            .script_pending_compile
            .get(&slot_u8)
            .is_some_and(|(sent_rev, sent_source)| {
                snap.revision != *sent_rev && snap_source == sent_source.as_str()
            });
    if compile_acked {
        state.script_pending_compile.remove(&slot_u8);
        let has_errors = active_script.is_some_and(|s| !s.diagnostics.is_empty());
        if !has_errors
            && state
                .script_drafts
                .get(&slot_u8)
                .is_some_and(|draft| draft == snap_source)
        {
            state.script_dirty.insert(slot_u8, false);
            state.script_synced_rev.insert(slot_u8, snap.revision);
        }
    }

    // A revision covers the whole editor. Preserve the index and search results
    // when the host changes unrelated parameters or reports new diagnostics.
    let dirty = state.script_dirty.get(&slot_u8).copied().unwrap_or(false);
    let pending_compile = state.script_pending_compile.contains_key(&slot_u8);
    let sync =
        !dirty && !pending_compile && state.script_synced_rev.get(&slot_u8) != Some(&snap.revision);
    if sync {
        state.script_synced_rev.insert(slot_u8, snap.revision);
    }
    let draft = state.script_drafts.entry(slot_u8);
    let source_changed = match &draft {
        Entry::Vacant(_) => true,
        Entry::Occupied(entry) => sync && entry.get() != snap_source,
    };
    let draft = draft.or_default();
    if source_changed {
        local.editing = None;
        snap_source.clone_into(draft);
    }
    let doc = local
        .docs
        .entry(slot_u8)
        .and_modify(|doc| {
            if source_changed || doc.lang_hint != lang_hint {
                doc.rebuild_in_place(draft, lang_hint);
            }
        })
        .or_insert_with(|| CachedScriptDoc::build(draft, lang_hint, 1));
    let detected_lang = doc.lang;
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

    let mut scroll_to_active = false;
    let revert = press(
        ui,
        t,
        format!("ed-{part}-scr-{slot_u8}-revert"),
        None,
        "Revert",
        PressTone::Quiet,
    );
    if revert.changed {
        if draft != snap_source {
            snap_source.clone_into(draft);
            doc.rebuild_in_place(draft, lang_hint);
        }
        state.script_dirty.insert(slot_u8, false);
        state.script_pending_compile.remove(&slot_u8);
        state.script_synced_rev.insert(slot_u8, snap.revision);
        local.editing = None;
        scroll_to_active = true;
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

    // Toolbar `Insert` popup menu (replaces the permanent 144px left snippet rail).
    let insert_anchor = format!("ed-{part}-scr-insert");
    let insert_btn = ui::menu_button(ui, t, &insert_anchor, "Insert", state.script_insert_open);
    if insert_btn.changed {
        state.script_insert_open = !state.script_insert_open;
    }
    let mut insert_items: Vec<MenuItem<InsertSnippetAction>> =
        Vec::with_capacity(CALLBACK_TEMPLATES.len() + API_SNIPPETS.len() + 5);
    insert_items.push(menu_item(
        "Velocity controls · new Luau slot",
        InsertSnippetAction::VelocityControls,
    ));
    insert_items.push(separator());
    insert_items.push(heading("Callbacks"));
    for (i, cb) in CALLBACK_TEMPLATES.iter().enumerate() {
        insert_items.push(menu_item(
            if luau_mode { cb.luau_label } else { cb.name },
            InsertSnippetAction::Callback(i),
        ));
    }
    insert_items.push(separator());
    insert_items.push(heading("API"));
    for (i, api) in API_SNIPPETS.iter().enumerate() {
        insert_items.push(menu_item(
            if luau_mode { api.luau_label } else { api.label },
            InsertSnippetAction::Api(i),
        ));
    }
    let (insert_menu_raw, picked_snippet) = action_menu(
        ui,
        t,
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

    let initial_line_count = doc.line_count();
    let active_line_entry = state.script_active_line.entry(slot_u8).or_insert(0);
    if *active_line_entry >= initial_line_count {
        *active_line_entry = initial_line_count.saturating_sub(1);
    }
    let mut active_line = *active_line_entry;
    let mut draft_mutated = false;

    // Clear inline editing if it belongs to a different slot or an out-of-range line, or on Escape.
    let mut editing_line = local
        .editing
        .and_then(|(s, l)| (s == slot_u8 && l < initial_line_count).then_some(l));
    if editing_line.is_some() && ui.keys().iter().any(|k| k.key == Key::Escape) {
        editing_line = None;
    }

    // Apply snippet chosen from the toolbar `Insert ▾` menu.
    let mut new_controls = false;
    if let Some(action) = picked_snippet {
        match action {
            // A new slot needs the current draft borrow to end first.
            InsertSnippetAction::VelocityControls => new_controls = true,
            InsertSnippetAction::Callback(idx) => {
                if let Some(cb) = CALLBACK_TEMPLATES.get(idx) {
                    let snippet = if luau_mode { cb.luau } else { cb.ksp };
                    active_line = doc.append_snippet(draft, lang_hint, snippet);
                    editing_line = None;
                    draft_mutated = true;
                    scroll_to_active = true;
                }
            }
            InsertSnippetAction::Api(idx) => {
                if let Some(api) = API_SNIPPETS.get(idx) {
                    let snippet = if luau_mode { api.luau } else { api.ksp };
                    let insert_at = (active_line + 1).min(doc.line_count());
                    doc.insert_line(draft, lang_hint, insert_at, snippet);
                    active_line = insert_at;
                    editing_line = None;
                    draft_mutated = true;
                    scroll_to_active = true;
                }
            }
        }
    }

    // Compact cached Find control in the code header (`Ctrl/Cmd+F` focuses it; Enter / Shift+Enter
    // steps through matches; zero per-frame scanning when query & document are unchanged).
    let find_id = format!("ed-{part}-scr-{slot_u8}-find");
    if ui
        .keys()
        .iter()
        .any(|k| matches!(k.key, Key::Char('f' | 'F')) && k.mods.command())
    {
        ui.focus(&find_id);
    }
    let find_resp = ui::entry(ui, t, &find_id, "Find…", &mut local.search.query);
    local.search.ensure_fresh(slot_u8, doc.doc_gen, draft);
    if find_resp.changed
        && let Some(target) = local.search.jump_from(active_line)
    {
        active_line = target;
        editing_line = None;
        scroll_to_active = true;
    }

    let mut find_nav_els: Vec<El> = Vec::new();
    if !local.search.query.is_empty() {
        let find_prev = press(
            ui,
            t,
            format!("ed-{part}-scr-{slot_u8}-find-prev"),
            None,
            "‹",
            PressTone::Quiet,
        );
        let find_next = press(
            ui,
            t,
            format!("ed-{part}-scr-{slot_u8}-find-next"),
            None,
            "›",
            PressTone::Quiet,
        );
        let shift_submit = find_resp.submitted
            && ui
                .keys()
                .iter()
                .any(|k| k.key == Key::Enter && k.mods.shift);
        if find_prev.changed || shift_submit {
            if let Some(target) = local.search.step_prev() {
                active_line = target;
                editing_line = None;
                scroll_to_active = true;
            }
        } else if (find_next.changed || find_resp.submitted)
            && let Some(target) = local.search.step_next()
        {
            active_line = target;
            editing_line = None;
            scroll_to_active = true;
        }
        let total_hits = local.search.match_lines.len();
        let count_text = if total_hits == 0 {
            "0/0".to_owned()
        } else {
            format!("{}/{}", local.search.match_cursor + 1, total_hits)
        };
        let count_tone = if total_hits == 0 {
            Tone::Warning
        } else {
            Tone::Dim
        };
        find_nav_els.push(mono_text(t, count_text, count_tone).shrink(0));
        find_nav_els.push(find_prev.el.tip("Previous match"));
        find_nav_els.push(find_next.el.tip("Next match"));
    }

    // Compact code status bar actions (+ Line / Del — no separate top edit box).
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
        let insert_at = (active_line + 1).min(doc.line_count());
        doc.insert_line(draft, lang_hint, insert_at, "");
        active_line = insert_at;
        editing_line = Some(insert_at);
        ui.focus(format!("ed-{part}-scr-{slot_u8}-inline-{insert_at}"));
        draft_mutated = true;
        scroll_to_active = true;
    } else if del_line.changed {
        doc.remove_line(draft, lang_hint, active_line);
        active_line = active_line.min(doc.line_count().saturating_sub(1));
        editing_line = None;
        draft_mutated = true;
        scroll_to_active = true;
    }

    let body_h = pane_h - CONTROL - HAIR;
    let code_h = (body_h - CONTROL - HAIR).max(CONTROL * 6.0);
    let src_id = format!("ed-{part}-scr-{slot_u8}-src");
    let row_h = CONTROL;
    let view_h = ui.rect(&src_id).map_or(code_h, |r| r.h).max(row_h);

    // Poll line clicks ONLY over the previously rendered visible window so huge scripts never
    // poll or intern IDs for off-screen lines.
    let line_count_before_poll = doc.line_count();
    let (prev_vis_start, prev_vis_end) =
        local
            .last_visible
            .get(&slot_u8)
            .copied()
            .unwrap_or_else(|| {
                let approx = (f64::from(view_h) / f64::from(row_h)).ceil().max(1.0) as usize
                    + VIEWPORT_OVERSCAN_LINES
                    + 2;
                (0, approx)
            });
    let poll_start = prev_vis_start.min(line_count_before_poll);
    let poll_end = prev_vis_end.min(line_count_before_poll);
    for idx in poll_start..poll_end {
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

    // Refresh cached O(1) line -> diagnostic lookup when active diagnostics change.
    if let Some(s) = active_script
        && !s.diagnostics.is_empty()
    {
        let cache_valid = local.diag_cache.as_ref().is_some_and(|dc| {
            dc.slot == slot_u8 && dc.revision == snap.revision && dc.count == s.diagnostics.len()
        });
        if !cache_valid {
            let mut by_line = HashMap::with_capacity(s.diagnostics.len().min(256));
            for (di, (ln, _)) in s.diagnostics.iter().enumerate() {
                if *ln > 0 {
                    by_line.entry(*ln as usize).or_insert(di);
                }
            }
            local.diag_cache = Some(CachedDiagnostics {
                slot: slot_u8,
                revision: snap.revision,
                count: s.diagnostics.len(),
                by_line,
            });
        }
    } else {
        local.diag_cache = None;
    }

    // Build Console diagnostic jump rows ONLY when the Watch/Console inspector is open,
    // capped so noisy scripts cannot flood layout.
    let mut diag_rows: Vec<El> = Vec::new();
    if state.script_inspector_open
        && let Some(s) = active_script
    {
        if !s.last_message.is_empty() {
            diag_rows.push(console_line(t, &s.last_message, Tone::Ink));
        }
        let max_line = line_count_before_poll.saturating_sub(1);
        for (di, (line_no, msg)) in s
            .diagnostics
            .iter()
            .take(MAX_CONSOLE_DIAGNOSTICS)
            .enumerate()
        {
            let jump_id = format!("ed-{part}-scr-{slot_u8}-diag-{di}");
            if activated(ui, &jump_id) && *line_no > 0 {
                let target = (*line_no as usize).saturating_sub(1).min(max_line);
                active_line = target;
                editing_line = None;
                scroll_to_active = true;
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
        if s.diagnostics.len() > MAX_CONSOLE_DIAGNOSTICS {
            let extra = s.diagnostics.len() - MAX_CONSOLE_DIAGNOSTICS;
            diag_rows.push(console_line(
                t,
                &format!("+{extra} more diagnostics"),
                Tone::Dim,
            ));
        }
    }

    // Drive inline editor for the currently edited row (if any) BEFORE tokenizing visible rows.
    let mut inline_widget: Option<(usize, El)> = None;
    if let Some(edit_idx) = editing_line
        && edit_idx < doc.line_count()
    {
        let inline_id = format!("ed-{part}-scr-{slot_u8}-inline-{edit_idx}");
        let edit_opts = EntryOpts {
            face: Face::Mono,
            bare: true,
            ..EntryOpts::default()
        };
        let mut line_buf = doc.line_str(draft, edit_idx).to_owned();
        let r = entry(ui, t, &inline_id, &mut line_buf, &edit_opts);
        if r.changed {
            doc.replace_line(draft, lang_hint, edit_idx, &line_buf);
            draft_mutated = true;
            scroll_to_active = true;
        }
        if r.submitted {
            // Pressing Enter commits and moves to the next line (inserting a new line at EOF).
            let next_idx = if edit_idx + 1 < doc.line_count() {
                edit_idx + 1
            } else {
                let end_at = doc.line_count();
                doc.insert_line(draft, lang_hint, end_at, "");
                draft_mutated = true;
                doc.line_count().saturating_sub(1)
            };
            active_line = next_idx;
            editing_line = Some(next_idx);
            scroll_to_active = true;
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

    // Keep cached search results aligned if an inline edit or +Line/Del mutated the draft.
    if draft_mutated {
        local.search.ensure_fresh(slot_u8, doc.doc_gen, draft);
    }

    // Compute exact scroll position & virtualized visible window `[vis_start..vis_end]`.
    let line_count = doc.line_count();
    active_line = active_line.min(line_count.saturating_sub(1));
    let total_content_h = ((line_count as f64) * f64::from(row_h) + f64::from(TIGHT) * 2.0) as f32;
    let max_scroll = (total_content_h - view_h).max(0.0);
    let raw_scroll = ui.scroll_y(&src_id).max(0.0);
    let mut effective_scroll = raw_scroll.min(max_scroll);
    if raw_scroll > max_scroll + 0.5 {
        ui.set_scroll_y(&src_id, effective_scroll);
    }
    if scroll_to_active {
        effective_scroll = scroll_line_into_view(
            ui,
            &src_id,
            active_line,
            view_h,
            row_h,
            effective_scroll,
            max_scroll,
        );
    }
    let (vis_start, vis_end) = visible_line_range(
        line_count,
        effective_scroll,
        view_h,
        row_h,
        VIEWPORT_OVERSCAN_LINES,
    );
    local.last_visible.insert(slot_u8, (vis_start, vis_end));

    // Tokenize and build UI elements ONLY for the visible window `[vis_start..vis_end]`, flanked
    // by exact height spacers so scrollbar geometry stays continuous across huge scripts.
    let syntax_palette = SyntaxPalette::of(t);
    let mut code_lines: Vec<El> =
        Vec::with_capacity(vis_end.saturating_sub(vis_start).saturating_add(2));
    let top_pad = ((vis_start as f64) * f64::from(row_h)) as f32;
    if top_pad > 0.5 {
        code_lines.push(block(HAIR, top_pad).shrink(0));
    }

    let gutter_reserve = doc.gutter_reserve;
    for idx in vis_start..vis_end {
        let line_id = format!("ed-{part}-scr-{slot_u8}-line-{idx}");
        let is_cur = idx == active_line;
        let diag_for_line = active_script.and_then(|s| {
            local
                .diag_cache
                .as_ref()
                .and_then(|dc| dc.by_line.get(&(idx + 1)).copied())
                .and_then(|di| s.diagnostics.get(di))
                .map(|(_, msg)| msg.as_str())
        });
        let diag_tone_opt = diag_for_line.map(diagnostic_tone);
        let is_search_hit = local.search.is_match_line(idx);
        let mark = diag_tone_opt
            .map(|tone| t.tone(tone))
            .or_else(|| is_search_hit.then(|| t.tone(Tone::Accent)));
        let num_tone = if let Some(dt) = diag_tone_opt {
            dt
        } else if is_cur {
            Tone::Ink
        } else {
            Tone::Dim
        };

        if let Some((_, field)) = inline_widget.take_if(|(ei, _)| *ei == idx) {
            let lead = strip_nowrap(
                t,
                [
                    line_number(t, idx + 1, num_tone, gutter_reserve),
                    field.flex(1.0),
                ],
            )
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

        let raw_line = doc.line_str(draft, idx);
        let start_state = doc.line_state(idx);
        let highlighted =
            render_highlighted_line(t, &syntax_palette, doc.lang, start_state, raw_line);
        let lead = strip_nowrap(
            t,
            [
                line_number(t, idx + 1, num_tone, gutter_reserve),
                highlighted,
            ],
        )
        .align(Align::Center);
        let mut styled_row = item_focused(ui, t, &line_id, is_cur, mark, lead, row![])
            .control(A11y::new(format!("Edit script line {}", idx + 1), "button"));
        if let Some(msg) = diag_for_line {
            styled_row = styled_row.tip(msg.to_owned());
        }
        code_lines.push(styled_row);
    }

    let bot_pad = ((line_count.saturating_sub(vis_end) as f64) * f64::from(row_h)) as f32;
    if bot_pad > 0.5 {
        code_lines.push(block(HAIR, bot_pad).shrink(0));
    }

    // Read status bar & Watch rows from cached doc before returning `local` to `ui.local`.
    let col_pos = doc.line_str(draft, active_line).chars().count() + 1;
    let mut watch_rows: Vec<El> = Vec::new();
    if state.script_inspector_open {
        for (v_name, v_val) in &doc.watch_vars {
            watch_rows.push(watch_row(t, v_name, v_val));
        }
        for m in &snap.macros {
            let value = format!("{:.0}%", m.value * 100.0);
            watch_rows.push(watch_row(t, &m.name, &value));
        }
    }

    // Persist cursor, inline edit state, and dirty status (`draft` was updated in place).
    state.script_active_line.insert(slot_u8, active_line);
    state.script_cursor_line.insert(slot_u8, active_line);
    local.editing = editing_line.map(|l| (slot_u8, l));
    if new_controls {
        if let Some(slot) = first_empty_slot {
            let source = include_str!("../../../../../../assets/scripts/velocity.luau");
            local.start_draft(state, selection, part_u8, slot, source);
            emit_edit(
                out,
                part,
                0,
                EditOp::SetScriptLanguage {
                    slot,
                    language: "Luau".into(),
                },
            );
        } else {
            state.script_slot_full_notice = true;
        }
    }
    *ui.local::<ScriptEditorLocal>(local_id) = local;
    if draft_mutated {
        state.script_dirty.insert(slot_u8, true);
        state.script_pending_compile.remove(&slot_u8);
    }

    // Compact code status bar (single language indicator stays in toolbar — no duplicate badge).
    let mut status_items: Vec<El> = vec![mono_text(
        t,
        format!(
            "Ln {}, Col {} · {} lines",
            active_line + 1,
            col_pos,
            line_count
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
    let mut code_head_end: Vec<El> = Vec::with_capacity(find_nav_els.len() + 3);
    code_head_end.push(find_resp.el.w(CONTROL * 6.0).shrink(0));
    code_head_end.extend(find_nav_els);
    code_head_end.push(add_line.el);
    code_head_end.push(del_line.el);

    let code_head = head(
        t,
        Plane::Panel,
        strip_nowrap(t, status_items).align(Align::Center),
        strip_nowrap(t, code_head_end).align(Align::Center),
    );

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
            .id(src_id),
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
                Plane::Panel,
                text(t, "Console", TextSize::Caption, TextTone::Primary),
                row![],
            ),
        ];
        if !diag_rows.is_empty() {
            right.push(col(diag_rows).align(Align::Stretch));
        }
        right.push(head(
            t,
            Plane::Panel,
            text(t, "Watch", TextSize::Caption, TextTone::Primary),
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
    use std::fmt::Write as _;
    use std::time::Instant;

    use kontra_design::Look;
    use kontra_protocol::edit::EditorScriptSlot;
    use morf_kit::testing::{Bench, centre, pixel};

    use super::*;

    fn close(a: [u8; 4], b: [u8; 4]) -> bool {
        a.iter().zip(b).all(|(x, y)| x.abs_diff(y) <= 2)
    }

    fn close_tol(a: [u8; 4], b: [u8; 4], tol: u8) -> bool {
        a.iter().zip(b).all(|(x, y)| x.abs_diff(y) <= tol)
    }

    /// Generates a realistic Analog-Strings-scale KSP script with `target_lines` lines,
    /// including a deep multi-line block comment around `comment_line`, a searchable marker on
    /// `marker_line`, and one ultra-long generated lookup table line.
    fn make_large_ksp_script(
        target_lines: usize,
        marker_line: usize,
        comment_line: usize,
    ) -> String {
        let mut out = String::with_capacity(target_lines * 54);
        out.push_str("{ Analog Strings KSP stress fixture }\n");
        out.push_str("on init\n");
        out.push_str("  declare ui_knob $cutoff (0, 1000000, 1)\n");
        out.push_str("  declare $gain := 500000\n");
        for idx in 4..target_lines {
            if idx == marker_line {
                out.push_str("  message(\"ANALOG_STRINGS_TARGET_MARKER\")\n");
            } else if idx == comment_line.saturating_sub(1) {
                out.push_str("  { Deep multi-line comment opens here\n");
            } else if idx == comment_line {
                out.push_str("    inside deep block comment line with $cutoff 12345\n");
            } else if idx == comment_line + 1 {
                out.push_str("  closing deep block comment }\n");
            } else if idx == 12 {
                out.push_str("  declare %lookup[256] := (");
                for k in 0..300 {
                    let _ = write!(out, "{k}, ");
                }
                out.push_str("0)\n");
            } else if idx + 1 == target_lines {
                out.push_str("end on");
            } else {
                let _ = writeln!(
                    out,
                    "  set_engine_par($ENGINE_PAR_CUTOFF, $cutoff + {}, 0, -1, -1) // row {idx}",
                    idx % 1024
                );
            }
        }
        out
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
                view(
                    ui,
                    &t,
                    &snap,
                    0,
                    CONTROL * 22.0,
                    &mut sel,
                    &mut state,
                    &mut out,
                )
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
        assert_eq!(kv.first(), Some(&("$gain".to_owned(), "500000".to_owned())));
        assert_eq!(kv.get(1).map(|(n, _)| n.as_str()), Some("$cutoff"));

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
    fn cached_script_doc_incremental_edits_match_full_rebuild() {
        let initial = "\
on init
  declare $gain := 500000
  { open comment
    inside comment
  }
  play_note($EVENT_NOTE, $EVENT_VELOCITY, 0, -1)
end on";
        let mut draft = initial.to_owned();
        let mut doc = CachedScriptDoc::build(&draft, "KSP", 1);

        let assert_matches_rebuild = |doc: &CachedScriptDoc, draft: &str, step: &str| {
            let fresh = CachedScriptDoc::build(draft, "KSP", doc.doc_gen);
            assert_eq!(
                doc.line_ranges, fresh.line_ranges,
                "line_ranges diverged after {step}"
            );
            assert_eq!(
                doc.line_states, fresh.line_states,
                "line_states diverged after {step}"
            );
            assert_eq!(
                doc.watch_vars, fresh.watch_vars,
                "watch_vars diverged after {step}"
            );
        };

        // Replace middle line with shorter/longer text and open a new multi-line block comment.
        doc.replace_line(&mut draft, "KSP", 1, "  declare $gain := 750000 { opens");
        assert_matches_rebuild(&doc, &draft, "open block comment replace");

        // Close that comment again.
        doc.replace_line(&mut draft, "KSP", 1, "  declare $gain := 1");
        assert_matches_rebuild(&doc, &draft, "shorten & close comment replace");

        // Insert at start, middle, and EOF.
        doc.insert_line(&mut draft, "KSP", 0, "{ header");
        assert_matches_rebuild(&doc, &draft, "insert at 0");
        doc.insert_line(&mut draft, "KSP", 3, "  declare $extra := 42");
        assert_matches_rebuild(&doc, &draft, "insert at middle");
        let eof = doc.line_count();
        doc.insert_line(&mut draft, "KSP", eof, "// trailing eof");
        assert_matches_rebuild(&doc, &draft, "insert at EOF");

        // Multi-line paste via replace_line falls back cleanly.
        doc.replace_line(&mut draft, "KSP", 2, "  line_a\n  line_b");
        assert_matches_rebuild(&doc, &draft, "multi-line paste");

        // Remove at start, middle, and EOF.
        doc.remove_line(&mut draft, "KSP", 0);
        assert_matches_rebuild(&doc, &draft, "remove at 0");
        doc.remove_line(&mut draft, "KSP", 3);
        assert_matches_rebuild(&doc, &draft, "remove at middle");
        let last = doc.line_count().saturating_sub(1);
        doc.remove_line(&mut draft, "KSP", last);
        assert_matches_rebuild(&doc, &draft, "remove at EOF");
    }

    #[test]
    fn large_ksp_script_virtualizes_nodes_and_preserves_deep_multiline_highlighting() {
        let t = Look::GRAPHITE.kit();
        let pal = SyntaxPalette::of(&t);
        let size = (1280.0, 820.0);

        let measure_small = || -> usize {
            let snap = EditorSnapshot {
                scripts: vec![EditorScriptSlot {
                    slot: 0,
                    name: "Small KSP".into(),
                    language: "KSP".into(),
                    source: make_large_ksp_script(40, 20, 30),
                    ..EditorScriptSlot::default()
                }],
                ..EditorSnapshot::default()
            };
            let mut sel = EditorSelection::default();
            let mut state = WorkbenchUiState::default();
            let mut out = Vec::new();
            let mut bench = Bench::new(size);
            Look::GRAPHITE.sync(&mut bench.ui);
            let mut build = |ui: &mut Ui| {
                view(
                    ui,
                    &t,
                    &snap,
                    0,
                    CONTROL * 22.0,
                    &mut sel,
                    &mut state,
                    &mut out,
                )
                .w(size.0)
                .h(size.1)
            };
            bench.frame(Input::default(), &mut build);
            bench.frame(Input::default(), &mut build);
            bench.ui.scene().node_count
        };

        let small_nodes = measure_small();

        // 20,000-line (~1.2 MB) Analog-Strings-scale KSP script with deep multi-line block comment.
        let deep_comment_line = 15_002usize;
        let huge_src = make_large_ksp_script(20_000, 14_500, deep_comment_line);
        let mut snap = EditorSnapshot {
            scripts: vec![EditorScriptSlot {
                slot: 0,
                name: "Analog Strings Main".into(),
                language: "KSP".into(),
                source: huge_src,
                ..EditorScriptSlot::default()
            }],
            ..EditorSnapshot::default()
        };
        let mut sel = EditorSelection::default();
        let mut state = WorkbenchUiState::default();
        let mut out = Vec::new();
        let mut bench = Bench::new(size);
        Look::GRAPHITE.sync(&mut bench.ui);
        // Start empty so the first source update advances the cached generation.
        let empty = EditorSnapshot::default();
        bench.frame(Input::default(), &mut |ui| {
            view(
                ui,
                &t,
                &empty,
                0,
                CONTROL * 22.0,
                &mut sel,
                &mut state,
                &mut out,
            )
        });
        let mut build = |ui: &mut Ui| {
            // Simulate unrelated workbench edits during scrolling.
            snap.revision += 1;
            view(
                ui,
                &t,
                &snap,
                0,
                CONTROL * 22.0,
                &mut sel,
                &mut state,
                &mut out,
            )
            .w(size.0)
            .h(size.1)
        };

        // Cold open + settle.
        bench.frame(Input::default(), &mut build);
        bench.frame(Input::default(), &mut build);
        let huge_top_nodes = bench.ui.scene().node_count;
        assert!(
            huge_top_nodes < small_nodes + 180,
            "20k-line script must keep O(visible) scene nodes: huge={huge_top_nodes} vs small={small_nodes}"
        );
        let gen_after_open = bench
            .ui
            .local::<ScriptEditorLocal>(Id::from("ed-0-scr-local"))
            .docs
            .get(&0)
            .map(|d| d.doc_gen);

        assert_eq!(gen_after_open, Some(2));
        // Steady-state scroll + idle frames must not rebuild the cached doc and must stay fast.
        let t0 = Instant::now();
        for step in 1..=20 {
            let target_line = step * 750;
            bench
                .ui
                .set_scroll_y("ed-0-scr-0-src", (target_line as f32) * CONTROL);
            bench.frame(Input::default(), &mut build);
        }
        let elapsed = t0.elapsed();
        println!(
            "20k-line script, 20 scroll frames: {elapsed:?}, {small_nodes} nodes in small script, {} at depth",
            bench.ui.scene().node_count
        );
        let gen_after_scroll = bench
            .ui
            .local::<ScriptEditorLocal>(Id::from("ed-0-scr-local"))
            .docs
            .get(&0)
            .map(|d| d.doc_gen);
        assert_eq!(
            gen_after_open, gen_after_scroll,
            "scrolling 20k-line script must never rebuild cached document index"
        );
        assert!(
            elapsed.as_secs_f64() < 2.0,
            "20 scroll frames on 20k-line KSP took too long: {elapsed:?}"
        );

        // At line ~15,000, line 15_002 is materialized, line 0 is culled, and node count stays O(visible).
        let huge_deep_nodes = bench.ui.scene().node_count;
        assert!(
            huge_deep_nodes < small_nodes + 180,
            "scrolled 20k-line script must stay O(visible): deep={huge_deep_nodes} vs small={small_nodes}"
        );
        assert!(
            bench.ui.rect("ed-0-scr-0-line-0").is_none(),
            "off-screen line 0 must be virtualized out at scroll depth 15000"
        );
        let deep_rect = bench.rect("ed-0-scr-0-line-15002");

        // Pixel proof: line 15,002 inside the multi-line `{ ... }` block comment paints with
        // SyntaxPalette::comment (cached LexState checkpoints preserve cross-line state).
        let px = bench.render(1.0);
        let comment_rgba = pal.comment.to_srgb_rgba8();
        let x0 = (deep_rect.x.max(0.0) as u32).min(px.width());
        let x1 = ((deep_rect.x + deep_rect.w).max(0.0) as u32).min(px.width());
        let y0 = (deep_rect.y.max(0.0) as u32).min(px.height());
        let y1 = ((deep_rect.y + deep_rect.h).max(0.0) as u32).min(px.height());
        let mut saw_comment_px = false;
        for y in y0..y1 {
            for x in x0..x1 {
                if close_tol(pixel(&px, x as f32 + 0.5, y as f32 + 0.5), comment_rgba, 18) {
                    saw_comment_px = true;
                    break;
                }
            }
            if saw_comment_px {
                break;
            }
        }
        assert!(
            saw_comment_px,
            "deep line 15002 inside multi-line block comment must render in comment color {comment_rgba:?}"
        );

        // An unrelated revision retains the active search and edit session.
        let id = Id::from("ed-0-scr-local");
        bench.ui.local::<ScriptEditorLocal>(id).search.query = "declare".into();
        bench.frame(Input::default(), &mut build);
        let local = bench.ui.local::<ScriptEditorLocal>(id);
        local.search.match_cursor = 1;
        local.editing = Some((0, 1));
        let matches = local.search.match_lines.clone();
        let generation = local.search.cached_gen;
        assert!(matches.len() > 1);
        bench.frame(Input::default(), &mut build);
        let local = bench.ui.local::<ScriptEditorLocal>(id);
        assert_eq!(local.search.match_lines, matches);
        assert_eq!(local.search.match_cursor, 1);
        assert_eq!(local.search.cached_gen, generation);
        assert_eq!(local.editing, Some((0, 1)));

        // A real source change still refreshes the line index and scroll range.
        snap.revision += 1;
        snap.scripts[0].source = "on init\nend on".into();
        bench.frame(Input::default(), &mut |ui| {
            view(
                ui,
                &t,
                &snap,
                0,
                CONTROL * 22.0,
                &mut sel,
                &mut state,
                &mut out,
            )
        });
        let local = bench
            .ui
            .local::<ScriptEditorLocal>(Id::from("ed-0-scr-local"));
        assert_eq!(local.docs[&0].line_count(), 2);
        assert_eq!(local.editing, None);
        assert!(local.search.match_lines.is_empty());
        assert_eq!(local.search.match_cursor, 0);
        assert_ne!(local.search.cached_gen, generation);
        assert_eq!(bench.ui.scroll_y("ed-0-scr-0-src"), 0.0);

        // Recover a missing draft even when revision and dirty flags outlive it.
        state.script_drafts.remove(&0);
        state.script_dirty.insert(0, true);
        bench.frame(Input::default(), &mut |ui| {
            view(
                ui,
                &t,
                &snap,
                0,
                CONTROL * 22.0,
                &mut sel,
                &mut state,
                &mut out,
            )
        });
        assert_eq!(state.script_drafts[&0], snap.scripts[0].source);
    }

    #[test]
    fn velocity_template_skips_existing_scripts_and_unsaved_drafts() {
        let t = Look::GRAPHITE.kit();
        let size = (1280.0, 820.0);
        let snap = EditorSnapshot {
            scripts: vec![EditorScriptSlot {
                slot: 0,
                language: "KSP".into(),
                source: "on init\nend on".into(),
                ..EditorScriptSlot::default()
            }],
            ..EditorSnapshot::default()
        };
        let mut sel = EditorSelection::default();
        let mut state = WorkbenchUiState::default();
        state.script_drafts.insert(1, "unfinished".into());
        state.script_dirty.insert(1, true);
        let mut out = Vec::new();
        let mut bench = Bench::new(size);
        Look::GRAPHITE.sync(&mut bench.ui);
        {
            let mut build = |ui: &mut Ui| {
                view(
                    ui,
                    &t,
                    &snap,
                    0,
                    CONTROL * 22.0,
                    &mut sel,
                    &mut state,
                    &mut out,
                )
                .w(size.0)
                .h(size.1)
            };
            bench.frame(Input::default(), &mut build);
            for id in ["ed-0-scr-insert", "ed-0-scr-insert:0", "ed-0-scr-2-compile"] {
                bench.frame(Input::default(), &mut build);
                let pos = centre(bench.rect(id));
                bench.click(pos, &mut build);
            }
        }
        assert_eq!(sel.script_slot, 2);
        assert_eq!(state.script_drafts[&1], "unfinished");
        assert!(out.iter().any(|a| matches!(a, Action::Edit {
            op: EditOp::SetScriptLanguage { slot: 2, language }, ..
        } if language == "Luau")));
        assert!(out.iter().any(|a| matches!(a, Action::Edit {
            op: EditOp::SetScriptSource { slot: 2, source }, ..
        } if source.contains("Kontra.knob") && source.contains("function onNote"))));
    }

    #[test]
    fn large_ksp_script_search_inline_edit_and_compile_preserve_document() {
        let t = Look::GRAPHITE.kit();
        let size = (1280.0, 820.0);
        let total_lines = 12_000usize;
        let marker_line = 9_876usize;
        let snap = EditorSnapshot {
            scripts: vec![EditorScriptSlot {
                slot: 0,
                name: "Analog Strings Search".into(),
                language: "KSP".into(),
                source: make_large_ksp_script(total_lines, marker_line, 10_500),
                ..EditorScriptSlot::default()
            }],
            ..EditorSnapshot::default()
        };
        let mut sel = EditorSelection::default();
        let mut state = WorkbenchUiState::default();
        let mut out = Vec::new();
        let mut bench = Bench::new(size);
        Look::GRAPHITE.sync(&mut bench.ui);
        let mut build = |ui: &mut Ui| {
            view(
                ui,
                &t,
                &snap,
                0,
                CONTROL * 22.0,
                &mut sel,
                &mut state,
                &mut out,
            )
            .w(size.0)
            .h(size.1)
        };
        bench.frame(Input::default(), &mut build);
        bench.frame(Input::default(), &mut build);

        // Click the Find input and type a lowercase query matching line 9,876.
        let find_pos = centre(bench.rect("ed-0-scr-0-find"));
        bench.click(find_pos, &mut build);
        bench.frame(
            Input {
                text: "analog_strings_target_marker".into(),
                ..Input::default()
            },
            &mut build,
        );
        bench.frame(Input::default(), &mut build);

        assert_eq!(
            state.script_active_line.get(&0).copied(),
            Some(marker_line),
            "case-insensitive search must jump active line to marker_line"
        );
        let mut build = |ui: &mut Ui| {
            view(
                ui,
                &t,
                &snap,
                0,
                CONTROL * 22.0,
                &mut sel,
                &mut state,
                &mut out,
            )
        };
        let marker_id = format!("ed-0-scr-0-line-{marker_line}");
        let marker_rect = bench.rect(&marker_id);
        assert!(
            bench.ui.scroll_y("ed-0-scr-0-src") > 100_000.0,
            "search jump must scroll viewport down to line {marker_line}"
        );

        // Click the jumped row -> live inline editor activates in place at line 9,876.
        bench.click(centre(marker_rect), &mut build);
        bench.frame(Input::default(), &mut build);
        let inline_id = format!("ed-0-scr-0-inline-{marker_line}");
        assert!(
            bench.ui.rect(&inline_id).is_some(),
            "clicking scrolled line {marker_line} must open inline editor in place"
        );

        // Append text inline, press Escape, then Compile and verify intact 12,000-line output.
        bench.frame(
            Input {
                text: " // tuned".into(),
                ..Input::default()
            },
            &mut build,
        );
        let mut esc = Input::default();
        esc.keys.push(KeyPress {
            key: Key::Escape,
            mods: Mods::default(),
        });
        bench.frame(esc, &mut build);
        bench.frame(Input::default(), &mut build);
        assert!(
            bench.ui.rect(&inline_id).is_none(),
            "Escape must exit inline edit mode on scrolled row"
        );

        let compile_pos = centre(bench.rect("ed-0-scr-0-compile"));
        bench.click(compile_pos, &mut build);

        let compiled = out.iter().find_map(|a| match a {
            Action::Edit {
                part: 0,
                op: EditOp::SetScriptSource { slot: 0, source },
                ..
            } => Some(source.as_str()),
            _ => None,
        });
        let compiled_src = compiled.expect("Compile must emit the edited 12k-line document");
        assert_eq!(
            compiled_src.split('\n').count(),
            total_lines,
            "compiled source must preserve exact line count"
        );
        assert_eq!(
            compiled_src.split('\n').nth(marker_line),
            Some("  message(\"ANALOG_STRINGS_TARGET_MARKER\") // tuned"),
            "inline edit at scrolled line {marker_line} must persist into compiled source"
        );
        assert_eq!(
            compiled_src.split('\n').next(),
            Some("{ Analog Strings KSP stress fixture }"),
            "line 0 must remain intact"
        );
        assert_eq!(
            compiled_src.split('\n').next_back(),
            Some("end on"),
            "final line must remain intact"
        );
        assert!(
            out.iter().any(|a| matches!(
                a,
                Action::Edit {
                    part: 0,
                    op: EditOp::RecompileScript { slot: 0 },
                    ..
                }
            )),
            "Compile must emit RecompileScript"
        );
    }
}
