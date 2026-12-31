//! Fast, zero-panic stateful multi-line syntax lexer for KSP (Kontakt Script Processor)
//! and Luau / UVIScript.
//!
//! Every [`tokenize_line`] call preserves exact byte round-trip fidelity: concatenating
//! all emitted [`Span::text`] slices equals the original input line verbatim, for any
//! ASCII or UTF-8 input including unterminated strings and multi-line block comments.

use kontra_design::SyntaxPalette;
use morf::prelude::Color;
use morf_kit::{Tokens, Tone};

/// Script language recognized by the highlighter.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(super) enum ScriptLang {
    Ksp,
    Luau,
}

impl ScriptLang {
    /// Human-readable compact badge text.
    #[must_use]
    pub(super) const fn badge(self) -> &'static str {
        match self {
            Self::Ksp => "KSP",
            Self::Luau => "Luau",
        }
    }

    /// Resolves language from an explicit language/extension hint, falling back to
    /// lightweight content inspection of `source` when the hint is empty or unknown.
    #[must_use]
    pub(super) fn detect(language_hint: &str, source: &str) -> Self {
        let hint = language_hint.trim();
        if hint.eq_ignore_ascii_case("luau")
            || hint.eq_ignore_ascii_case("lua")
            || hint.eq_ignore_ascii_case("uviscript")
            || hint.ends_with(".lua")
            || hint.ends_with(".luau")
        {
            return Self::Luau;
        }
        if hint.eq_ignore_ascii_case("ksp")
            || hint.eq_ignore_ascii_case("kontakt")
            || hint.ends_with(".ksp")
        {
            return Self::Ksp;
        }

        let mut ksp_score = 0i32;
        let mut luau_score = 0i32;
        for raw in source.lines().take(64) {
            let line = raw.trim();
            if line.is_empty() {
                continue;
            }
            if line.starts_with("--") {
                luau_score += 3;
            }
            if line.starts_with('{') {
                ksp_score += 2;
            }
            if line.starts_with("on ") || line == "end on" || line.starts_with("end on ") {
                ksp_score += 4;
            }
            if line.starts_with("declare ")
                || line.contains(":=")
                || line.starts_with("end if")
                || line.starts_with("end while")
                || line.starts_with("end select")
                || line.starts_with("end function")
            {
                ksp_score += 3;
            }
            if line.contains('$') && line.contains('_') {
                ksp_score += 1;
            }
            if line.starts_with("local ")
                || line.starts_with("function ")
                || line == "end"
                || line.starts_with("elseif ")
                || line.starts_with("return ")
                || line.contains(" then")
                || line.contains("defineParameter")
                || line.contains("playNote")
            {
                luau_score += 3;
            }
        }

        match luau_score.cmp(&ksp_score) {
            std::cmp::Ordering::Greater => Self::Luau,
            std::cmp::Ordering::Less => Self::Ksp,
            std::cmp::Ordering::Equal => {
                if cfg!(feature = "compat") {
                    Self::Ksp
                } else {
                    Self::Luau
                }
            }
        }
    }
}

/// Semantic token category mapped directly onto [`SyntaxPalette`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(super) enum TokenKind {
    Callback,
    Keyword,
    Builtin,
    Variable,
    Number,
    String,
    Comment,
    Operator,
    Plain,
}

impl TokenKind {
    /// Resolves the WCAG AA (`>= 4.5:1` on `Plane::Well`) colour for this token kind.
    #[must_use]
    pub(super) fn color(self, t: &Tokens, palette: &SyntaxPalette) -> Color {
        match self {
            Self::Callback => palette.callback,
            Self::Keyword => palette.keyword,
            Self::Builtin => palette.builtin,
            Self::Variable => palette.variable,
            Self::Number => palette.number,
            Self::String => palette.string,
            Self::Comment => palette.comment,
            Self::Operator => t.tone(Tone::Dim),
            Self::Plain => t.tone(Tone::Ink),
        }
    }
}

/// One borrowed slice of a line with its classified [`TokenKind`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Span<'a> {
    pub(super) kind: TokenKind,
    pub(super) text: &'a str,
}

/// Cross-line lexer state for multi-line block comments and long strings.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum LexState {
    #[default]
    Normal,
    /// Inside a KSP `{ ... }` block comment (tracks brace nesting depth >= 1).
    KspBlockComment { depth: u16 },
    /// Inside a Luau `--[=[ ... ]=]` block comment.
    LuauBlockComment { eq_count: u8 },
    /// Inside a Luau `[=[ ... ]=]` long string literal.
    LuauLongString { eq_count: u8 },
}

/// Computes the outgoing cross-line [`LexState`] for `line` without allocating token spans.
///
/// Always agrees with `tokenize_line(lang, state, line).1`, allowing huge scripts to maintain
/// per-line lexer checkpoints in a single allocation-free pass and tokenize only visible rows.
#[must_use]
pub(super) fn advance_lex_state(lang: ScriptLang, state: LexState, line: &str) -> LexState {
    match lang {
        ScriptLang::Ksp => advance_ksp_state(state, line),
        ScriptLang::Luau => advance_luau_state(state, line),
    }
}

/// Tokenizes a single `line` starting from `state`, returning `(spans, next_state)`.
///
/// Guarantees that `spans.iter().map(|s| s.text).collect::<String>() == line`.
#[must_use]
pub(super) fn tokenize_line<'a>(
    lang: ScriptLang,
    state: LexState,
    line: &'a str,
) -> (Vec<Span<'a>>, LexState) {
    match lang {
        ScriptLang::Ksp => tokenize_ksp_line(state, line),
        ScriptLang::Luau => tokenize_luau_line(state, line),
    }
}

// ---------------------------------------------------------------------------
// KSP lexer
// ---------------------------------------------------------------------------

const KSP_CALLBACK_NAMES: &[&str] = &[
    "init",
    "note",
    "release",
    "controller",
    "ui_control",
    "ui_update",
    "listener",
    "persistence_changed",
    "pgs_changed",
    "async_complete",
    "poly_at",
    "rpn",
    "nrpn",
    "midi_in",
];

const KSP_END_KEYWORDS: &[&str] = &[
    "if", "select", "while", "function", "family", "property", "macro", "for", "taskfunc",
];

const KSP_KEYWORDS: &[&str] = &[
    "declare",
    "const",
    "polyphonic",
    "pers",
    "read",
    "ui_knob",
    "ui_slider",
    "ui_button",
    "ui_switch",
    "ui_menu",
    "ui_label",
    "ui_table",
    "ui_value_edit",
    "ui_xy",
    "ui_panel",
    "ui_file_selector",
    "ui_waveform",
    "ui_level_meter",
    "ui_text_edit",
    "ui_mouse_area",
    "if",
    "else",
    "select",
    "case",
    "while",
    "function",
    "call",
    "and",
    "or",
    "not",
    "mod",
    "sh_left",
    "sh_right",
    "family",
    "property",
    "macro",
    "define",
    "import",
    "as",
    "end",
    "for",
    "to",
    "downto",
    "step",
    "out",
    "ref",
    "return",
    "override",
    "local",
    "global",
    "struct",
    "list",
    "USE_CODE_IF",
    "USE_CODE_IF_NOT",
    "END_USE_CODE",
    "SET_CONDITION",
    "RESET_CONDITION",
];

const KSP_BUILTINS: &[&str] = &[
    "play_note",
    "note_off",
    "set_engine_par",
    "get_engine_par",
    "get_engine_par_disp",
    "set_control_par",
    "set_control_par_str",
    "set_control_par_arr",
    "get_control_par",
    "get_control_par_str",
    "allow_group",
    "disallow_group",
    "change_vol",
    "change_tune",
    "change_pan",
    "change_velo",
    "change_note",
    "wait",
    "wait_ticks",
    "stop_wait",
    "fade_in",
    "fade_out",
    "message",
    "make_persistent",
    "read_persistent_var",
    "move_control",
    "move_control_px",
    "set_controller",
    "ignore_event",
    "ignore_controller",
    "by_marks",
    "set_event_mark",
    "delete_event_mark",
    "get_event_par",
    "set_event_par",
    "set_event_par_arr",
    "find_group",
    "group_name",
    "set_text",
    "set_knob_unit",
    "set_knob_defval",
    "set_knob_label",
    "set_ui_height",
    "set_ui_height_px",
    "make_perfview",
    "set_script_title",
    "hide_part",
    "num_elements",
    "search",
    "sort",
    "random",
    "abs",
    "in_range",
    "inc",
    "dec",
    "ms_to_ticks",
    "ticks_to_ms",
    "int_to_real",
    "real_to_int",
    "round",
    "floor",
    "ceil",
    "sin",
    "cos",
    "sqrt",
    "log",
    "exp",
    "pow",
    "pgs_create_key",
    "pgs_set_key_val",
    "pgs_get_key_val",
    "set_listener",
    "change_listener_par",
    "exit",
    "reset_ksp_timer",
    "set_snapshot_type",
    "load_ir_sample",
    "set_loop_par",
    "get_loop_par",
    "get_sample_length",
    "set_rpn",
    "set_nrpn",
    "set_midi",
    "set_bounds",
];

fn is_ksp_builtin_const(ident: &str) -> bool {
    let body = ident
        .strip_prefix(['$', '%', '~', '?', '@', '!'])
        .unwrap_or(ident);
    if body.starts_with("ENGINE_PAR_")
        || body.starts_with("EVENT_")
        || body.starts_with("CONTROL_PAR_")
        || body.starts_with("NI_")
        || body.starts_with("KSP_")
        || body.starts_with("MARK_")
        || matches!(
            body,
            "CC" | "CC_NUM"
                | "CC_TOUCHED"
                | "CURRENT_EVENT"
                | "ALL_GROUPS"
                | "ALL_EVENTS"
                | "NUM_GROUPS"
                | "NUM_ZONES"
                | "KEY_DOWN"
                | "KEY_DOWN_OCT"
                | "GROUPS_AFFECTED"
                | "NOTE_DURATION"
                | "NOTE_CLASS"
                | "PLAYED_VOICES_INST"
                | "PLAYED_VOICES_TOTAL"
                | "ENGINE_UPTIME"
                | "SIGNATURE_NUM"
                | "SIGNATURE_DENOM"
                | "DURATION_QUARTER"
                | "DISTANCE_BAR_START"
                | "PLAYING_NOTE"
                | "POLY_AT_NOTE"
                | "RPN_ADDRESS"
                | "RPN_VALUE"
        )
    {
        return true;
    }
    let mut upper_count = 0usize;
    for b in body.bytes() {
        if b.is_ascii_lowercase() {
            return false;
        }
        if b.is_ascii_uppercase() {
            upper_count += 1;
        }
    }
    upper_count >= 2
}

fn advance_ksp_state(mut state: LexState, line: &str) -> LexState {
    let bytes = line.as_bytes();
    let len = bytes.len();
    let mut i = 0usize;

    while let Some(b) = byte_at(bytes, i) {
        if let LexState::KspBlockComment { mut depth } = state {
            while let Some(cb) = byte_at(bytes, i) {
                match cb {
                    b'{' => {
                        depth = depth.saturating_add(1);
                        i += 1;
                    }
                    b'}' => {
                        depth = depth.saturating_sub(1);
                        i += 1;
                        if depth == 0 {
                            break;
                        }
                    }
                    _ => i += 1,
                }
            }
            state = if depth == 0 {
                LexState::Normal
            } else {
                LexState::KspBlockComment { depth }
            };
            continue;
        }

        match b {
            b'{' => {
                let mut depth = 1u16;
                i += 1;
                while depth > 0
                    && let Some(cb) = byte_at(bytes, i)
                {
                    match cb {
                        b'{' => {
                            depth = depth.saturating_add(1);
                            i += 1;
                        }
                        b'}' => {
                            depth = depth.saturating_sub(1);
                            i += 1;
                        }
                        _ => i += 1,
                    }
                }
                if depth > 0 {
                    state = LexState::KspBlockComment { depth };
                }
            }
            b'/' if byte_at(bytes, i + 1) == Some(b'/') => break,
            b'"' => {
                i += 1;
                while let Some(cb) = byte_at(bytes, i) {
                    if cb == b'\\' && i + 1 < len {
                        i += 1;
                        i += char_len_at(line, i);
                    } else if cb == b'"' {
                        i += 1;
                        break;
                    } else {
                        i += 1;
                    }
                }
            }
            _ => i += 1,
        }
    }

    state
}

fn tokenize_ksp_line<'a>(mut state: LexState, line: &'a str) -> (Vec<Span<'a>>, LexState) {
    let bytes = line.as_bytes();
    let len = bytes.len();
    let mut i = 0usize;
    let mut spans: Vec<Span<'a>> = Vec::new();

    while let Some(b) = byte_at(bytes, i) {
        // Continue open multi-line `{ ... }` block comment.
        if let LexState::KspBlockComment { mut depth } = state {
            let start = i;
            while let Some(cb) = byte_at(bytes, i) {
                match cb {
                    b'{' => {
                        depth = depth.saturating_add(1);
                        i += 1;
                    }
                    b'}' => {
                        depth = depth.saturating_sub(1);
                        i += 1;
                        if depth == 0 {
                            break;
                        }
                    }
                    _ => i += char_len_at(line, i),
                }
            }
            push_slice(&mut spans, TokenKind::Comment, line, start, i);
            state = if depth == 0 {
                LexState::Normal
            } else {
                LexState::KspBlockComment { depth }
            };
            continue;
        }

        // Whitespace
        if b.is_ascii_whitespace() {
            let start = i;
            while byte_at(bytes, i).is_some_and(|c| c.is_ascii_whitespace()) {
                i += 1;
            }
            push_slice(&mut spans, TokenKind::Plain, line, start, i);
            continue;
        }

        // `{ ... }` block comment (may span multiple lines)
        if b == b'{' {
            let start = i;
            let mut depth = 1u16;
            i += 1;
            while depth > 0
                && let Some(cb) = byte_at(bytes, i)
            {
                match cb {
                    b'{' => {
                        depth = depth.saturating_add(1);
                        i += 1;
                    }
                    b'}' => {
                        depth = depth.saturating_sub(1);
                        i += 1;
                    }
                    _ => i += char_len_at(line, i),
                }
            }
            push_slice(&mut spans, TokenKind::Comment, line, start, i);
            if depth > 0 {
                state = LexState::KspBlockComment { depth };
            }
            continue;
        }

        // `//` line comment
        if b == b'/' && byte_at(bytes, i + 1) == Some(b'/') {
            push_slice(&mut spans, TokenKind::Comment, line, i, len);
            break;
        }

        // Double-quoted string literal
        if b == b'"' {
            let start = i;
            i += 1;
            while let Some(cb) = byte_at(bytes, i) {
                if cb == b'\\' && i + 1 < len {
                    i += 1;
                    i += char_len_at(line, i);
                } else if cb == b'"' {
                    i += 1;
                    break;
                } else {
                    i += char_len_at(line, i);
                }
            }
            push_slice(&mut spans, TokenKind::String, line, start, i);
            continue;
        }

        // Sigil variables (`$int`, `%arr`, `~real`, `?real_arr`, `@str`, `!str_arr`)
        if matches!(b, b'$' | b'%' | b'~' | b'?' | b'@' | b'!')
            && byte_at(bytes, i + 1).is_some_and(is_ident_start)
        {
            let start = i;
            i += 1;
            while byte_at(bytes, i).is_some_and(is_ident_continue) {
                i += 1;
            }
            if let Some(tok) = line.get(start..i) {
                let kind = if is_ksp_builtin_const(tok) {
                    TokenKind::Builtin
                } else {
                    TokenKind::Variable
                };
                push_span(&mut spans, kind, tok);
            }
            continue;
        }

        // Numeric literal (hex `0x...`, int, float)
        if b.is_ascii_digit()
            || (b == b'.' && byte_at(bytes, i + 1).is_some_and(|c| c.is_ascii_digit()))
        {
            let end = scan_number(bytes, i);
            push_slice(&mut spans, TokenKind::Number, line, i, end);
            i = end;
            continue;
        }

        // Identifiers, callbacks, compound keywords, builtins
        if is_ident_start(b) {
            let start = i;
            while byte_at(bytes, i).is_some_and(is_ident_continue) {
                i += 1;
            }
            let Some(word) = line.get(start..i) else {
                continue;
            };

            // Multi-word callback: `on <callback_name>`
            if word == "on"
                && let Some((ws_end, next_word, next_end)) = peek_next_word(line, i)
                && KSP_CALLBACK_NAMES.contains(&next_word)
            {
                push_span(&mut spans, TokenKind::Callback, word);
                push_slice(&mut spans, TokenKind::Plain, line, i, ws_end);
                push_span(&mut spans, TokenKind::Callback, next_word);
                i = next_end;
                continue;
            }

            // Multi-word `end on` (callback close) or `end if/while/select/function/...`
            if word == "end"
                && let Some((ws_end, next_word, next_end)) = peek_next_word(line, i)
            {
                if next_word == "on" {
                    push_span(&mut spans, TokenKind::Callback, word);
                    push_slice(&mut spans, TokenKind::Plain, line, i, ws_end);
                    push_span(&mut spans, TokenKind::Callback, next_word);
                    i = next_end;
                    continue;
                }
                if KSP_END_KEYWORDS.contains(&next_word) {
                    push_span(&mut spans, TokenKind::Keyword, word);
                    push_slice(&mut spans, TokenKind::Plain, line, i, ws_end);
                    push_span(&mut spans, TokenKind::Keyword, next_word);
                    i = next_end;
                    continue;
                }
            }

            let kind = if KSP_KEYWORDS.contains(&word) {
                TokenKind::Keyword
            } else if KSP_BUILTINS.contains(&word)
                || is_ksp_builtin_const(word)
                || followed_by_open_paren(bytes, i)
            {
                TokenKind::Builtin
            } else {
                TokenKind::Plain
            };
            push_span(&mut spans, kind, word);
            continue;
        }

        // Operators and punctuation
        if let Some(op_len) = match_ksp_operator(bytes, i) {
            push_slice(&mut spans, TokenKind::Operator, line, i, i + op_len);
            i += op_len;
            continue;
        }

        // Any other single UTF-8 character
        let step = char_len_at(line, i);
        push_slice(&mut spans, TokenKind::Plain, line, i, i + step);
        i += step;
    }

    (spans, state)
}

fn match_ksp_operator(bytes: &[u8], i: usize) -> Option<usize> {
    let b = byte_at(bytes, i)?;
    if let Some(next) = byte_at(bytes, i + 1)
        && matches!((b, next), (b':', b'=') | (b'<', b'=') | (b'>', b'='))
    {
        return Some(2);
    }
    if matches!(
        b,
        b'=' | b'<'
            | b'>'
            | b'#'
            | b'+'
            | b'-'
            | b'*'
            | b'/'
            | b'&'
            | b'('
            | b')'
            | b'['
            | b']'
            | b','
            | b':'
            | b'.'
    ) {
        Some(1)
    } else {
        None
    }
}

// ---------------------------------------------------------------------------
// Luau / UVIScript lexer
// ---------------------------------------------------------------------------

const LUAU_KEYWORDS: &[&str] = &[
    "local", "function", "end", "if", "then", "elseif", "else", "for", "in", "do", "while",
    "repeat", "until", "return", "break", "continue", "and", "or", "not", "true", "false", "nil",
    "type", "export",
];

const LUAU_CALLBACKS: &[&str] = &[
    "on_init",
    "on_note",
    "on_release",
    "on_controller",
    "on_ui_control",
    "onNote",
    "onRelease",
    "onController",
    "onInit",
    "onAfterTouch",
    "onPitchBend",
    "onTransport",
    "onLoad",
    "onSave",
    "onIdle",
];

const LUAU_BUILTINS: &[&str] = &[
    "playNote",
    "play_note",
    "releaseVoice",
    "note_off",
    "fade_out",
    "fade_in",
    "set_engine_par",
    "get_engine_par",
    "change_tune",
    "change_vol",
    "change_pan",
    "message",
    "wait",
    "run",
    "spawn",
    "defineParameter",
    "defineSlotLocal",
    "this",
    "math",
    "table",
    "string",
    "ipairs",
    "pairs",
    "print",
    "tonumber",
    "tostring",
    "pcall",
    "xpcall",
    "error",
    "assert",
    "select",
    "next",
    "unpack",
    "setmetatable",
    "getmetatable",
    "bit32",
    "utf8",
    "coroutine",
    "os",
];

/// Matches `[===...[` starting at `i`; returns `(eq_count, total_opener_bytes)`.
fn match_luau_long_open(bytes: &[u8], i: usize) -> Option<(u8, usize)> {
    if byte_at(bytes, i) != Some(b'[') {
        return None;
    }
    let mut j = i + 1;
    let mut eq = 0usize;
    while byte_at(bytes, j) == Some(b'=') {
        eq += 1;
        j += 1;
    }
    if byte_at(bytes, j) == Some(b'[') {
        u8::try_from(eq).ok().map(|n| (n, j + 1 - i))
    } else {
        None
    }
}

/// Finds the end byte index (exclusive) of `]===...]` with `eq_count` equals signs,
/// searching from `start` inside `bytes`.
fn find_luau_long_close(bytes: &[u8], start: usize, eq_count: u8) -> Option<usize> {
    let eq = usize::from(eq_count);
    let mut j = start;
    while let Some(b) = byte_at(bytes, j) {
        if b == b']' {
            let mut k = j + 1;
            let mut count = 0usize;
            while count < eq && byte_at(bytes, k) == Some(b'=') {
                count += 1;
                k += 1;
            }
            if count == eq && byte_at(bytes, k) == Some(b']') {
                return Some(k + 1);
            }
        }
        j += 1;
    }
    None
}

fn advance_luau_state(mut state: LexState, line: &str) -> LexState {
    let bytes = line.as_bytes();
    let len = bytes.len();
    let mut i = 0usize;

    while let Some(b) = byte_at(bytes, i) {
        if let LexState::LuauBlockComment { eq_count } = state {
            if let Some(close_end) = find_luau_long_close(bytes, i, eq_count) {
                i = close_end;
                state = LexState::Normal;
                continue;
            }
            break;
        }
        if let LexState::LuauLongString { eq_count } = state {
            if let Some(close_end) = find_luau_long_close(bytes, i, eq_count) {
                i = close_end;
                state = LexState::Normal;
                continue;
            }
            break;
        }

        match b {
            b'-' if byte_at(bytes, i + 1) == Some(b'-') => {
                if let Some((eq_count, open_len)) = match_luau_long_open(bytes, i + 2) {
                    let body_start = i + 2 + open_len;
                    if let Some(close_end) = find_luau_long_close(bytes, body_start, eq_count) {
                        i = close_end;
                        continue;
                    }
                    state = LexState::LuauBlockComment { eq_count };
                }
                break;
            }
            b'[' => {
                if let Some((eq_count, open_len)) = match_luau_long_open(bytes, i) {
                    let body_start = i + open_len;
                    if let Some(close_end) = find_luau_long_close(bytes, body_start, eq_count) {
                        i = close_end;
                        continue;
                    }
                    state = LexState::LuauLongString { eq_count };
                    break;
                }
                i += 1;
            }
            b'"' | b'\'' => {
                let quote = b;
                i += 1;
                while let Some(cb) = byte_at(bytes, i) {
                    if cb == b'\\' && i + 1 < len {
                        i += 1;
                        i += char_len_at(line, i);
                    } else if cb == quote {
                        i += 1;
                        break;
                    } else {
                        i += 1;
                    }
                }
            }
            _ => i += 1,
        }
    }

    state
}

fn tokenize_luau_line<'a>(mut state: LexState, line: &'a str) -> (Vec<Span<'a>>, LexState) {
    let bytes = line.as_bytes();
    let len = bytes.len();
    let mut i = 0usize;
    let mut spans: Vec<Span<'a>> = Vec::new();

    while let Some(b) = byte_at(bytes, i) {
        // Continue open multi-line `--[=[ ... ]=]` block comment.
        if let LexState::LuauBlockComment { eq_count } = state {
            if let Some(close_end) = find_luau_long_close(bytes, i, eq_count) {
                push_slice(&mut spans, TokenKind::Comment, line, i, close_end);
                i = close_end;
                state = LexState::Normal;
                continue;
            }
            push_slice(&mut spans, TokenKind::Comment, line, i, len);
            break;
        }

        // Continue open multi-line `[=[ ... ]=]` long string.
        if let LexState::LuauLongString { eq_count } = state {
            if let Some(close_end) = find_luau_long_close(bytes, i, eq_count) {
                push_slice(&mut spans, TokenKind::String, line, i, close_end);
                i = close_end;
                state = LexState::Normal;
                continue;
            }
            push_slice(&mut spans, TokenKind::String, line, i, len);
            break;
        }

        // Whitespace
        if b.is_ascii_whitespace() {
            let start = i;
            while byte_at(bytes, i).is_some_and(|c| c.is_ascii_whitespace()) {
                i += 1;
            }
            push_slice(&mut spans, TokenKind::Plain, line, start, i);
            continue;
        }

        // `--` line comment or `--[=[ ... ]=]` block comment
        if b == b'-' && byte_at(bytes, i + 1) == Some(b'-') {
            if let Some((eq_count, open_len)) = match_luau_long_open(bytes, i + 2) {
                let body_start = i + 2 + open_len;
                if let Some(close_end) = find_luau_long_close(bytes, body_start, eq_count) {
                    push_slice(&mut spans, TokenKind::Comment, line, i, close_end);
                    i = close_end;
                    continue;
                }
                push_slice(&mut spans, TokenKind::Comment, line, i, len);
                state = LexState::LuauBlockComment { eq_count };
                break;
            }
            push_slice(&mut spans, TokenKind::Comment, line, i, len);
            break;
        }

        // Long string literal `[=[ ... ]=]`
        if b == b'['
            && let Some((eq_count, open_len)) = match_luau_long_open(bytes, i)
        {
            let body_start = i + open_len;
            if let Some(close_end) = find_luau_long_close(bytes, body_start, eq_count) {
                push_slice(&mut spans, TokenKind::String, line, i, close_end);
                i = close_end;
                continue;
            }
            push_slice(&mut spans, TokenKind::String, line, i, len);
            state = LexState::LuauLongString { eq_count };
            break;
        }

        // Quoted string literal `"..."` or `'...'`
        if b == b'"' || b == b'\'' {
            let quote = b;
            let start = i;
            i += 1;
            while let Some(cb) = byte_at(bytes, i) {
                if cb == b'\\' && i + 1 < len {
                    i += 1;
                    i += char_len_at(line, i);
                } else if cb == quote {
                    i += 1;
                    break;
                } else {
                    i += char_len_at(line, i);
                }
            }
            push_slice(&mut spans, TokenKind::String, line, start, i);
            continue;
        }

        // Numeric literal
        if b.is_ascii_digit()
            || (b == b'.' && byte_at(bytes, i + 1).is_some_and(|c| c.is_ascii_digit()))
        {
            let end = scan_number(bytes, i);
            push_slice(&mut spans, TokenKind::Number, line, i, end);
            i = end;
            continue;
        }

        // Identifiers, keywords, callbacks, builtins
        if is_ident_start(b) {
            let start = i;
            while byte_at(bytes, i).is_some_and(is_ident_continue) {
                i += 1;
            }
            let Some(word) = line.get(start..i) else {
                continue;
            };
            let kind = if LUAU_KEYWORDS.contains(&word) {
                TokenKind::Keyword
            } else if LUAU_CALLBACKS.contains(&word) {
                TokenKind::Callback
            } else if LUAU_BUILTINS.contains(&word) || followed_by_open_paren(bytes, i) {
                TokenKind::Builtin
            } else {
                TokenKind::Variable
            };
            push_span(&mut spans, kind, word);
            continue;
        }

        // Operators and punctuation
        if let Some(op_len) = match_luau_operator(bytes, i) {
            push_slice(&mut spans, TokenKind::Operator, line, i, i + op_len);
            i += op_len;
            continue;
        }

        // Fallback single UTF-8 character
        let step = char_len_at(line, i);
        push_slice(&mut spans, TokenKind::Plain, line, i, i + step);
        i += step;
    }

    (spans, state)
}

fn match_luau_operator(bytes: &[u8], i: usize) -> Option<usize> {
    let b = byte_at(bytes, i)?;
    if b == b'.' && byte_at(bytes, i + 1) == Some(b'.') && byte_at(bytes, i + 2) == Some(b'.') {
        return Some(3);
    }
    if let Some(next) = byte_at(bytes, i + 1)
        && matches!(
            (b, next),
            (b'=', b'=')
                | (b'~', b'=')
                | (b'<', b'=')
                | (b'>', b'=')
                | (b'.', b'.')
                | (b':', b':')
                | (b'-', b'>')
                | (b'+', b'=')
                | (b'-', b'=')
                | (b'*', b'=')
                | (b'/', b'=')
        )
    {
        return Some(2);
    }
    if matches!(
        b,
        b'=' | b'<'
            | b'>'
            | b'+'
            | b'-'
            | b'*'
            | b'/'
            | b'%'
            | b'^'
            | b'#'
            | b'('
            | b')'
            | b'{'
            | b'}'
            | b'['
            | b']'
            | b','
            | b';'
            | b':'
            | b'.'
    ) {
        Some(1)
    } else {
        None
    }
}

// ---------------------------------------------------------------------------
// Shared scanning helpers
// ---------------------------------------------------------------------------

#[inline]
fn byte_at(bytes: &[u8], idx: usize) -> Option<u8> {
    bytes.get(idx).copied()
}

fn push_span<'a>(spans: &mut Vec<Span<'a>>, kind: TokenKind, text: &'a str) {
    if !text.is_empty() {
        spans.push(Span { kind, text });
    }
}

fn push_slice<'a>(
    spans: &mut Vec<Span<'a>>,
    kind: TokenKind,
    line: &'a str,
    start: usize,
    end: usize,
) {
    if let Some(text) = line.get(start..end) {
        push_span(spans, kind, text);
    }
}

fn char_len_at(s: &str, byte_idx: usize) -> usize {
    s.get(byte_idx..)
        .and_then(|tail| tail.chars().next())
        .map_or(1, char::len_utf8)
}

const fn is_ident_start(b: u8) -> bool {
    b.is_ascii_alphabetic() || b == b'_'
}

const fn is_ident_continue(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_'
}

fn peek_next_word(line: &str, from: usize) -> Option<(usize, &str, usize)> {
    let bytes = line.as_bytes();
    let mut ws = from;
    while byte_at(bytes, ws).is_some_and(|c| c.is_ascii_whitespace()) {
        ws += 1;
    }
    if ws == from || !byte_at(bytes, ws).is_some_and(is_ident_start) {
        return None;
    }
    let mut end = ws;
    while byte_at(bytes, end).is_some_and(is_ident_continue) {
        end += 1;
    }
    Some((ws, line.get(ws..end)?, end))
}

fn followed_by_open_paren(bytes: &[u8], from: usize) -> bool {
    let mut j = from;
    while matches!(byte_at(bytes, j), Some(b' ' | b'\t')) {
        j += 1;
    }
    byte_at(bytes, j) == Some(b'(')
}

fn scan_number(bytes: &[u8], start: usize) -> usize {
    let mut i = start;
    if byte_at(bytes, i) == Some(b'0')
        && let Some(prefix) = byte_at(bytes, i + 1)
    {
        match prefix {
            b'x' | b'X' => {
                i += 2;
                while byte_at(bytes, i).is_some_and(|c| c.is_ascii_hexdigit() || c == b'_') {
                    i += 1;
                }
                return i;
            }
            b'b' | b'B' => {
                i += 2;
                while matches!(byte_at(bytes, i), Some(b'0' | b'1' | b'_')) {
                    i += 1;
                }
                return i;
            }
            _ => {}
        }
    }
    let mut seen_dot = byte_at(bytes, i) == Some(b'.');
    i += 1;
    while let Some(b) = byte_at(bytes, i) {
        if b.is_ascii_digit() || b == b'_' {
            i += 1;
        } else if b == b'.'
            && !seen_dot
            && byte_at(bytes, i + 1).is_some_and(|c| c.is_ascii_digit())
        {
            seen_dot = true;
            i += 1;
        } else if matches!(b, b'e' | b'E') {
            let mut k = i + 1;
            if matches!(byte_at(bytes, k), Some(b'+' | b'-')) {
                k += 1;
            }
            if byte_at(bytes, k).is_some_and(|c| c.is_ascii_digit()) {
                i = k + 1;
                while byte_at(bytes, i).is_some_and(|c| c.is_ascii_digit() || c == b'_') {
                    i += 1;
                }
            }
            break;
        } else {
            break;
        }
    }
    i
}

#[cfg(test)]
mod tests {
    use super::*;

    fn round_trip_check(lang: ScriptLang, src: &str) -> Vec<Vec<Span<'_>>> {
        let mut st = LexState::default();
        src.split('\n')
            .map(|line| {
                let (spans, next) = tokenize_line(lang, st, line);
                let joined: String = spans.iter().map(|s| s.text).collect();
                assert_eq!(joined, line, "byte round-trip failed for {line:?}");
                st = next;
                spans
            })
            .collect()
    }

    #[test]
    fn ksp_multiline_block_comments_callbacks_builtins_sigils_and_round_trip() {
        let src = "\
{ Multi-line header
  with { nested } braces
  closing here }
on init
  declare const $OFFSET := 0x10
  declare ui_knob $cutoff (0, 1000000, 1)
  message(\"Ready!\") // trailing comment
end on
on note
  set_engine_par($ENGINE_PAR_CUTOFF, $cutoff, 0, -1, -1)
  play_note($EVENT_NOTE, $EVENT_VELOCITY, 0, -1)
end on";

        let rows = round_trip_check(ScriptLang::Ksp, src);
        // Lines 0..=2 are all inside the multi-line `{ ... }` comment.
        for (r, row) in rows.iter().enumerate().take(3) {
            assert!(
                row.iter().all(|s| s.kind == TokenKind::Comment),
                "line {r} should be all Comment: {row:?}"
            );
        }
        // Line 3: `on init` -> Callback
        assert!(
            rows[3]
                .iter()
                .any(|s| s.text == "on" && s.kind == TokenKind::Callback)
        );
        assert!(
            rows[3]
                .iter()
                .any(|s| s.text == "init" && s.kind == TokenKind::Callback)
        );
        // Line 4: `declare`, `const` -> Keyword; `$OFFSET` -> Builtin (ALL_CAPS); `0x10` -> Number
        assert!(
            rows[4]
                .iter()
                .any(|s| s.text == "declare" && s.kind == TokenKind::Keyword)
        );
        assert!(
            rows[4]
                .iter()
                .any(|s| s.text == ":=" && s.kind == TokenKind::Operator)
        );
        assert!(
            rows[4]
                .iter()
                .any(|s| s.text == "0x10" && s.kind == TokenKind::Number)
        );
        // Line 5: `ui_knob` -> Keyword; `$cutoff` -> Variable
        assert!(
            rows[5]
                .iter()
                .any(|s| s.text == "ui_knob" && s.kind == TokenKind::Keyword)
        );
        assert!(
            rows[5]
                .iter()
                .any(|s| s.text == "$cutoff" && s.kind == TokenKind::Variable)
        );
        // Line 6: `message` -> Builtin; `"Ready!"` -> String; `// trailing comment` -> Comment
        assert!(
            rows[6]
                .iter()
                .any(|s| s.text == "message" && s.kind == TokenKind::Builtin)
        );
        assert!(
            rows[6]
                .iter()
                .any(|s| s.text == "\"Ready!\"" && s.kind == TokenKind::String)
        );
        assert!(
            rows[6]
                .iter()
                .any(|s| s.text == "// trailing comment" && s.kind == TokenKind::Comment)
        );
        // Line 7: `end on` -> Callback
        assert!(
            rows[7]
                .iter()
                .any(|s| s.text == "end" && s.kind == TokenKind::Callback)
        );
        assert!(
            rows[7]
                .iter()
                .any(|s| s.text == "on" && s.kind == TokenKind::Callback)
        );
        // Line 9: `$ENGINE_PAR_CUTOFF` -> Builtin, `set_engine_par` -> Builtin
        assert!(
            rows[9]
                .iter()
                .any(|s| s.text == "set_engine_par" && s.kind == TokenKind::Builtin)
        );
        assert!(
            rows[9]
                .iter()
                .any(|s| s.text == "$ENGINE_PAR_CUTOFF" && s.kind == TokenKind::Builtin)
        );
    }

    #[test]
    fn luau_multiline_comments_long_strings_keywords_and_round_trip() {
        let src = "\
--[[
  Multi-line UVIScript comment
]]
function onNote(e)
  local gain = 0.75 -- line comment
  local msg = [[hello
world]]
  playNote(e.note, e.velocity, 0, -1)
  return true
end";

        let rows = round_trip_check(ScriptLang::Luau, src);
        for (r, row) in rows.iter().enumerate().take(3) {
            assert!(
                row.iter().all(|s| s.kind == TokenKind::Comment),
                "line {r} should be Comment: {row:?}"
            );
        }
        assert!(
            rows[3]
                .iter()
                .any(|s| s.text == "function" && s.kind == TokenKind::Keyword)
        );
        assert!(
            rows[3]
                .iter()
                .any(|s| s.text == "onNote" && s.kind == TokenKind::Callback)
        );
        assert!(
            rows[4]
                .iter()
                .any(|s| s.text == "local" && s.kind == TokenKind::Keyword)
        );
        assert!(
            rows[4]
                .iter()
                .any(|s| s.text == "0.75" && s.kind == TokenKind::Number)
        );
        assert!(
            rows[4]
                .iter()
                .any(|s| s.text == "-- line comment" && s.kind == TokenKind::Comment)
        );
        assert!(
            rows[5]
                .iter()
                .any(|s| s.text == "[[hello" && s.kind == TokenKind::String)
        );
        assert!(
            rows[6]
                .iter()
                .any(|s| s.text == "world]]" && s.kind == TokenKind::String)
        );
        assert!(
            rows[7]
                .iter()
                .any(|s| s.text == "playNote" && s.kind == TokenKind::Builtin)
        );
        assert!(
            rows[8]
                .iter()
                .any(|s| s.text == "return" && s.kind == TokenKind::Keyword)
        );
        assert!(
            rows[8]
                .iter()
                .any(|s| s.text == "true" && s.kind == TokenKind::Keyword)
        );
    }

    #[test]
    fn language_auto_detection_and_utf8_safety() {
        assert_eq!(ScriptLang::detect("KSP", "local x = 1"), ScriptLang::Ksp);
        assert_eq!(
            ScriptLang::detect("Luau", "on init\nend on"),
            ScriptLang::Luau
        );
        assert_eq!(
            ScriptLang::detect("", "on init\n  declare $x := 1\nend on"),
            ScriptLang::Ksp
        );
        assert_eq!(
            ScriptLang::detect("", "local x = 1\nfunction onNote(e)\nend"),
            ScriptLang::Luau
        );
        // UTF-8, unclosed strings, and unclosed comments must never panic and must round-trip.
        let weird = "message(\"日本語 🎵 unclosed\n{ unclosed comment — 🎹";
        let _ = round_trip_check(ScriptLang::Ksp, weird);
        let weird_lua = "local s = 'café unclosed\n--[[ unclosed — 🎻";
        let _ = round_trip_check(ScriptLang::Luau, weird_lua);
    }

    #[test]
    fn advance_lex_state_matches_full_tokenizer_across_ksp_and_luau_constructs() {
        let ksp = "\
{ outer { nested
  still nested } still outer
} on init // { not a block comment
  message(\"brace { and \\\"quote\\\" inside string\")
  { inline } { multi
  日本語 🎵 } declare $x := 1
  { unclosed";
        let mut st = LexState::default();
        for line in ksp.split('\n') {
            let (_, full_next) = tokenize_line(ScriptLang::Ksp, st, line);
            let fast_next = advance_lex_state(ScriptLang::Ksp, st, line);
            assert_eq!(fast_next, full_next, "KSP state mismatch on {line:?}");
            st = full_next;
        }

        let luau = "\
--[=[ multi-line comment
  with ]] fake close and UTF-8 🎻
]=] local a = \"[=[not long\" -- [[not comment
local b = [==[ long string
  with ]=] fake close
]==]
local c = 'escaped \\' quote' --[[ unclosed";
        let mut st = LexState::default();
        for line in luau.split('\n') {
            let (_, full_next) = tokenize_line(ScriptLang::Luau, st, line);
            let fast_next = advance_lex_state(ScriptLang::Luau, st, line);
            assert_eq!(fast_next, full_next, "Luau state mismatch on {line:?}");
            st = full_next;
        }
    }
}
