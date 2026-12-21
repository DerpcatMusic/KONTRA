//! Tokens, then Kontakt's source-order condition preprocessor.

use std::borrow::Cow;

use crate::{Error, Span};

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Tok<'a> {
    /// Keyword, builtin, function or callback name.
    Word(&'a str),
    /// Variable name with its type prefix (`$ % ~ ? @ !`).
    Var(&'a str),
    /// Integer magnitude; the sign is a separate token.
    Int(u64),
    Real(f64),
    Str(&'a str),
    P(P),
    Eof,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum P {
    LParen,
    RParen,
    LBracket,
    RBracket,
    Comma,
    Assign,
    Plus,
    Minus,
    Star,
    Slash,
    Amp,
    Eq,
    Ne,
    Lt,
    Gt,
    Le,
    Ge,
    BitAnd,
    BitOr,
    BitXor,
    BitNot,
}

#[derive(Clone, Copy, Debug)]
pub struct Token<'a> {
    pub tok: Tok<'a>,
    pub span: Span,
}

fn word_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_'
}

/// Resolves escaped quotes while preserving all other backslash pairs verbatim.
/// Borrowing the common unescaped case keeps plain literals allocation-free here.
#[must_use]
pub(crate) fn unescape(s: &str) -> Cow<'_, str> {
    if !s.contains(r#"\""#) {
        return Cow::Borrowed(s);
    }
    let mut out = String::with_capacity(s.len());
    let mut chars = s.chars();
    while let Some(c) = chars.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        match chars.next() {
            Some('"') => out.push('"'),
            Some(other) => {
                out.push('\\');
                out.push(other);
            }
            None => out.push('\\'),
        }
    }
    Cow::Owned(out)
}

/// Tokenizes `source`. Newlines carry no meaning; `...` continuations are skipped.
pub fn lex(source: &str) -> Result<Vec<Token<'_>>, Error> {
    if u32::try_from(source.len()).is_err() {
        return Err(Error::new(Span::default(), "source exceeds 4 GiB"));
    }
    let s = source.as_bytes();
    let at = |i: usize| s.get(i).copied().unwrap_or(0);
    let text = |a: usize, b: usize| source.get(a..b).unwrap_or_default();
    let mut out = Vec::with_capacity(s.len() / 5);
    let mut i = 0;
    while i < s.len() {
        let start = i;
        let b = at(i);
        let tok = match b {
            _ if b.is_ascii_whitespace() => {
                i += 1;
                continue;
            }
            b'{' => {
                let Some(len) = s.get(i..).and_then(|r| r.iter().position(|&c| c == b'}')) else {
                    return Err(Error::new(Span::new(i, i + 1), "unterminated comment"));
                };
                i += len + 1;
                continue;
            }
            b'.' if s.get(i..).is_some_and(|r| r.starts_with(b"...")) => {
                i += 3;
                continue;
            }
            b'"' => {
                let mut end = i + 1;
                while end < s.len() {
                    match at(end) {
                        b'"' | b'\n' | b'\r' => break,
                        // Pairing backslashes consistently with unescape keeps
                        // even backslash runs from swallowing the closing quote.
                        b'\\' if !matches!(at(end + 1), b'\n' | b'\r' | 0) => end += 2,
                        _ => end += 1,
                    }
                }
                if at(end) != b'"' {
                    return Err(Error::new(
                        Span::new(start, start + 1),
                        "unterminated string",
                    ));
                }
                i = end + 1;
                Tok::Str(text(start + 1, end))
            }
            b'.' => {
                let ops = [
                    ("and.", P::BitAnd),
                    ("or.", P::BitOr),
                    ("xor.", P::BitXor),
                    ("not.", P::BitNot),
                ];
                let rest = s.get(i + 1..).unwrap_or_default();
                let Some(&(word, p)) = ops.iter().find(|(w, _)| rest.starts_with(w.as_bytes()))
                else {
                    return Err(Error::new(Span::new(i, i + 1), "unexpected '.'"));
                };
                i += 1 + word.len();
                Tok::P(p)
            }
            b'0'..=b'9' => {
                while word_byte(at(i)) {
                    i += 1;
                }
                let digits = text(start, i);
                let decimal = digits.bytes().all(|c| c.is_ascii_digit());
                if decimal && at(i) == b'.' && at(i + 1).is_ascii_digit() {
                    i += 1;
                    while at(i).is_ascii_digit() {
                        i += 1;
                    }
                    if matches!(at(i), b'e' | b'E') {
                        i += 1;
                        if matches!(at(i), b'+' | b'-') {
                            i += 1;
                        }
                        while at(i).is_ascii_digit() {
                            i += 1;
                        }
                    }
                    match text(start, i).parse::<f64>() {
                        Ok(n) if n.is_finite() => Tok::Real(n),
                        _ => return Err(Error::new(Span::new(start, i), "invalid real")),
                    }
                } else if let Some(hex) = digits.strip_suffix(['h', 'H']) {
                    // Kontakt's integer lexer accumulates hex digits in 32-bit
                    // arithmetic, so longer literals wrap modulo 2^32 rather
                    // than failing to compile (some scripts write `9000000000h`
                    // for a colour control).
                    let mut n: u32 = 0;
                    for ch in hex.chars() {
                        let Some(d) = ch.to_digit(16) else {
                            return Err(Error::new(Span::new(start, i), "invalid hex"));
                        };
                        n = n.wrapping_mul(16).wrapping_add(d);
                    }
                    Tok::Int(u64::from(n))
                } else {
                    // Kontakt clamps a decimal literal to 2147483647, so `-2147483648`
                    // reads -2147483647 (conformance `lit_int_overflow`, `lit_3e9`,
                    // `lit_u32_over`, `lit_neg_min`); hex literals are 32-bit (`lit_hex_top`).
                    match digits.parse::<u64>() {
                        Ok(n) => Tok::Int(n.min(i32::MAX as u64)),
                        Err(_) => return Err(Error::new(Span::new(start, i), "invalid integer")),
                    }
                }
            }
            b'$' | b'%' | b'@' | b'~' | b'?' | b'!' if word_byte(at(i + 1)) => {
                i += 1;
                while word_byte(at(i)) {
                    i += 1;
                }
                Tok::Var(text(start, i))
            }
            _ if word_byte(b) => {
                while word_byte(at(i)) {
                    i += 1;
                }
                Tok::Word(text(start, i))
            }
            _ => {
                let (p, len) = match (b, at(i + 1)) {
                    (b':', b'=') => (P::Assign, 2),
                    (b'<', b'=') => (P::Le, 2),
                    (b'>', b'=') => (P::Ge, 2),
                    (b'(', _) => (P::LParen, 1),
                    (b')', _) => (P::RParen, 1),
                    (b'[', _) => (P::LBracket, 1),
                    (b']', _) => (P::RBracket, 1),
                    (b',', _) => (P::Comma, 1),
                    (b'+', _) => (P::Plus, 1),
                    (b'-', _) => (P::Minus, 1),
                    (b'*', _) => (P::Star, 1),
                    (b'/', _) => (P::Slash, 1),
                    (b'&', _) => (P::Amp, 1),
                    (b'=', _) => (P::Eq, 1),
                    (b'#', _) => (P::Ne, 1),
                    (b'<', _) => (P::Lt, 1),
                    (b'>', _) => (P::Gt, 1),
                    _ => {
                        let width = source.get(i..).and_then(|r| r.chars().next());
                        let end = i + width.map_or(1, char::len_utf8);
                        return Err(Error::new(Span::new(i, end), "unexpected character"));
                    }
                };
                i += len;
                Tok::P(p)
            }
        };
        out.push(Token {
            tok,
            span: Span::new(start, i),
        });
    }
    out.push(Token {
        tok: Tok::Eof,
        span: Span::new(s.len(), s.len()),
    });
    Ok(out)
}

/// Applies `SET_CONDITION`, `RESET_CONDITION`, `USE_CODE_IF(_NOT)` and
/// `END_USE_CODE` in source order (they ignore callback structure), starting
/// from `conditions`. Returns the final condition set.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Directive {
    Set,
    Reset,
    If,
    IfNot,
    End,
}

fn directive_of(word: &str) -> Option<Directive> {
    if word.eq_ignore_ascii_case("SET_CONDITION") {
        Some(Directive::Set)
    } else if word.eq_ignore_ascii_case("RESET_CONDITION") {
        Some(Directive::Reset)
    } else if word.eq_ignore_ascii_case("USE_CODE_IF") {
        Some(Directive::If)
    } else if word.eq_ignore_ascii_case("USE_CODE_IF_NOT") {
        Some(Directive::IfNot)
    } else if word.eq_ignore_ascii_case("END_USE_CODE") {
        Some(Directive::End)
    } else {
        None
    }
}

pub fn preprocess(tokens: &mut Vec<Token<'_>>, conditions: &mut Vec<String>) -> Result<(), Error> {
    let mut regions: Vec<bool> = Vec::new();
    let mut kept = Vec::with_capacity(tokens.len());
    let mut i = 0;
    while let Some(&token) = tokens.get(i) {
        let active = regions.last().copied().unwrap_or(true);
        let (name, dir) = match token.tok {
            Tok::Word(w) if let Some(d) = directive_of(w) => (w, d),
            _ => {
                if active || token.tok == Tok::Eof {
                    kept.push(token);
                }
                i += 1;
                continue;
            }
        };
        if dir == Directive::End {
            if regions.pop().is_none() {
                return Err(Error::new(token.span, "END_USE_CODE without USE_CODE_IF"));
            }
            i += 1;
            continue;
        }
        let symbol = match tokens.get(i + 1..i + 4) {
            Some(
                [
                    Token {
                        tok: Tok::P(P::LParen),
                        ..
                    },
                    Token {
                        tok: Tok::Word(symbol),
                        ..
                    },
                    Token {
                        tok: Tok::P(P::RParen),
                        ..
                    },
                ],
            ) => *symbol,
            _ => return Err(Error::new(token.span, format!("{name} needs (SYMBOL)"))),
        };
        let set = conditions.iter().any(|c| c.eq_ignore_ascii_case(symbol));
        match dir {
            Directive::Set if active && !set => conditions.push(symbol.to_owned()),
            Directive::Reset if active => {
                conditions.retain(|c| !c.eq_ignore_ascii_case(symbol));
            }
            Directive::If => regions.push(active && set),
            Directive::IfNot => regions.push(active && !set),
            _ => {}
        }
        i += 4;
    }
    if !regions.is_empty() {
        return Err(Error::new(
            Span::default(),
            "USE_CODE_IF without END_USE_CODE",
        ));
    }
    *tokens = kept;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn toks(source: &str) -> Vec<Tok<'_>> {
        lex(source).unwrap().into_iter().map(|t| t.tok).collect()
    }

    #[test]
    fn literals_operators_comments_and_continuations() {
        let t = toks("if ($a<=0FFh .and. 1.5e2) { c\n }...\n\"x y\" !s # 7");
        assert_eq!(t[3], Tok::P(P::Le));
        assert_eq!(t[4], Tok::Int(255));
        assert_eq!(t[5], Tok::P(P::BitAnd));
        assert_eq!(t[6], Tok::Real(150.0));
        assert_eq!(t[8], Tok::Str("x y"));
        assert_eq!(t[9], Tok::Var("!s"));
        assert_eq!(t[10], Tok::P(P::Ne));
        assert_eq!(t[11], Tok::Int(7));
        assert!(lex("\"open").is_err());
        assert!(lex("{ open").is_err());
        // Kontakt accumulates hex literals in 32 bits, wrapping long ones.
        for (input, expected) in [
            ("1FFFFFFFFh", 0xFFFF_FFFF),
            ("100000000h", 0),
            ("9000000000h", 0),
        ] {
            assert_eq!(toks(input)[0], Tok::Int(expected), "input {input}");
        }
        assert!(lex("1 != 2").is_err());
    }

    #[test]
    fn quoted_strings_preserve_paths_and_backslash_pairing() {
        for raw in [
            r#"talk about \"manuals\" here"#,
            r"C:\new\thing\q.wav",
            r#"π \"音\""#,
            r"two\\",
            "",
        ] {
            let source = format!("\"{raw}\" next");
            let tokens = lex(&source).unwrap();
            assert_eq!(tokens[0].tok, Tok::Str(raw), "source {source:?}");
            assert_eq!(
                tokens[0].span,
                Span::new(0, raw.len() + 2),
                "source {source:?}"
            );
            assert_eq!(tokens[1].tok, Tok::Word("next"), "source {source:?}");
        }
        for (raw, decoded) in [
            (r#"a \"b\""#, r#"a "b""#),
            (r"C:\new\thing\q.wav", r"C:\new\thing\q.wav"),
            (r#"a \\"#, r#"a \\"#),
            (r#"a \\\"b"#, r#"a \\"b"#),
        ] {
            assert_eq!(unescape(raw), decoded, "raw {raw:?}");
        }
        assert!(matches!(unescape("plain"), Cow::Borrowed("plain")));
        assert!(matches!(unescape(r"C:\new"), Cow::Borrowed(_)));
    }

    #[test]
    fn escaped_quotes_cannot_hide_missing_delimiters_or_newlines() {
        for source in [
            "\"open",
            "\"a\\\"",
            "\"a\\",
            "\"a\nb\"",
            "\"a\\\nb\"",
            "\"a\rb\"",
            "\"a\\\r\nb\"",
        ] {
            let error = lex(source).unwrap_err();
            assert_eq!(error.message, "unterminated string", "source {source:?}");
            assert_eq!(error.span, Span::new(0, 1), "source {source:?}");
        }
    }

    #[test]
    fn conditions_apply_in_source_order() {
        let source = "SET_CONDITION(A) USE_CODE_IF(A) x END_USE_CODE USE_CODE_IF_NOT(A) y \
                      END_USE_CODE RESET_CONDITION(A) USE_CODE_IF(A) z END_USE_CODE";
        let mut tokens = lex(source).unwrap();
        let mut conditions = Vec::new();
        preprocess(&mut tokens, &mut conditions).unwrap();
        let words: Vec<_> = tokens.iter().map(|t| t.tok).collect();
        assert_eq!(words, [Tok::Word("x"), Tok::Eof]);
        assert!(conditions.is_empty());
    }

    #[test]
    fn preprocessor_directives_and_symbols_are_case_insensitive() {
        let source = "set_condition(no_sys_script_pedal) use_code_if(NO_SYS_SCRIPT_PEDAL) kept                       end_use_code use_code_if_not(No_Sys_Script_Pedal) dropped end_use_code                       reset_condition(NO_SYS_SCRIPT_PEDAL) use_code_if(no_sys_script_pedal) gone                       end_use_code";
        let mut tokens = lex(source).unwrap();
        let mut conditions = Vec::new();
        preprocess(&mut tokens, &mut conditions).unwrap();
        let words: Vec<_> = tokens.iter().map(|t| t.tok).collect();
        assert_eq!(words, [Tok::Word("kept"), Tok::Eof]);
        assert!(conditions.is_empty());
    }
}
