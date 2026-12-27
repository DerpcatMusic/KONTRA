//! The text grammar every Toontrack config shares (`docs/specs/toontrack-format.md`,
//! F1, F2): the library's `uberconf`, `micconf`, `*padconf`, `instrumentgroups`,
//! `kitconf`, `GraphicsV3/KitLayout`, and the `.s20`/`.sd3p` presets.
//!
//! - A line is an entry: words, `"quoted strings"` (no escapes; a `^` in one
//!   stands for an inch mark), then optionally `{`.
//! - `{` opens the entry's block; on a line of its own it opens the block of
//!   the entry on the line before (`name "x"` / `{`). `}` closes it.
//! - `#` at the start of a line comments the line out.
//! - `TEMPLATE name` … `END` records lines; `USE name a b` replays them with
//!   `$1`, `$2` replaced by the arguments; `SET NAME value` makes `$NAME`
//!   stand for `value` in the lines after it.
//! - NUL bytes are blanks (`.sd3p` files end in one).
//!
//! [`parse`] returns the tree; structure faults are errors with their line.

use std::collections::HashMap;
use std::fmt;

/// One word of an entry.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Atom {
    pub text: String,
    /// Written in quotes.
    pub quoted: bool,
}

/// One entry: its words and its block, if it opened one.
#[derive(Clone, Debug, PartialEq)]
pub struct Node {
    /// Line of the entry's first word, from 1.
    pub line: u32,
    pub words: Vec<Atom>,
    pub block: Option<Vec<Node>>,
}

impl Node {
    /// The first word.
    #[must_use]
    pub fn key(&self) -> &str {
        self.words.first().map_or("", |a| a.text.as_str())
    }

    /// The words after the first.
    #[must_use]
    pub fn args(&self) -> &[Atom] {
        self.words.get(1..).unwrap_or_default()
    }

    /// Argument `i` (0 is the word after the key).
    #[must_use]
    pub fn arg(&self, i: usize) -> Option<&str> {
        self.args().get(i).map(|a| a.text.as_str())
    }

    /// Argument `i` as a number.
    #[must_use]
    pub fn num(&self, i: usize) -> Option<f64> {
        self.arg(i).and_then(|s| s.parse().ok())
    }

    /// The entries of its block (none without one).
    #[must_use]
    pub fn children(&self) -> &[Node] {
        self.block.as_deref().unwrap_or_default()
    }

    /// The first child entry whose key is `key`.
    #[must_use]
    pub fn child(&self, key: &str) -> Option<&Node> {
        self.children().iter().find(|n| n.key() == key)
    }
}

/// The first entry of `nodes` whose key is `key`.
#[must_use]
pub fn find<'a>(nodes: &'a [Node], key: &str) -> Option<&'a Node> {
    nodes.iter().find(|n| n.key() == key)
}

/// A fault in a config's structure.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TextError {
    UnterminatedQuote {
        line: u32,
    },
    /// A `}` with no open block.
    UnmatchedClose {
        line: u32,
    },
    /// A block still open at the end; `line` is where it opened.
    Unclosed {
        line: u32,
    },
    /// A `{` with no entry before it to belong to.
    BraceWithoutHead {
        line: u32,
    },
    /// A `TEMPLATE` with no `END`.
    UnterminatedTemplate {
        line: u32,
    },
    /// `USE` nested deeper than [`MAX_USE_DEPTH`] (a template using itself).
    TemplateDepth {
        line: u32,
    },
}

impl fmt::Display for TextError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::UnterminatedQuote { line } => write!(f, "line {line}: unterminated quote"),
            Self::UnmatchedClose { line } => write!(f, "line {line}: `}}` closes no block"),
            Self::Unclosed { line } => write!(f, "line {line}: block never closed"),
            Self::BraceWithoutHead { line } => write!(f, "line {line}: `{{` with no entry"),
            Self::UnterminatedTemplate { line } => {
                write!(f, "line {line}: TEMPLATE without END")
            }
            Self::TemplateDepth { line } => write!(f, "line {line}: USE nested too deep"),
        }
    }
}

impl std::error::Error for TextError {}

/// Deepest chain of `USE` inside templates.
pub const MAX_USE_DEPTH: usize = 8;

#[derive(Clone, Debug, PartialEq, Eq)]
enum Tok {
    Word(String),
    Quoted(String),
    Open,
    Close,
}

#[derive(Clone, Debug)]
struct Line {
    no: u32,
    toks: Vec<Tok>,
}

impl Line {
    fn word(&self, i: usize) -> Option<&str> {
        match self.toks.get(i) {
            Some(Tok::Word(w) | Tok::Quoted(w)) => Some(w),
            _ => None,
        }
    }
}

fn lex(text: &str) -> Result<Vec<Line>, TextError> {
    let mut lines = Vec::new();
    for (no, raw) in (1u32..).zip(text.split('\n')) {
        let mut toks = Vec::new();
        let mut rest = raw.trim_start_matches(is_blank);
        if rest.starts_with('#') {
            continue;
        }
        while let Some(c) = rest.chars().next() {
            if is_blank(c) {
                rest = rest.trim_start_matches(is_blank);
            } else if c == '{' || c == '}' {
                toks.push(if c == '{' { Tok::Open } else { Tok::Close });
                rest = rest.get(1..).unwrap_or_default();
            } else if c == '"' {
                let body = rest.get(1..).unwrap_or_default();
                let end = body
                    .find('"')
                    .ok_or(TextError::UnterminatedQuote { line: no })?;
                toks.push(Tok::Quoted(body.get(..end).unwrap_or_default().to_owned()));
                rest = body.get(end + 1..).unwrap_or_default();
            } else {
                let end = rest
                    .find(|c: char| is_blank(c) || matches!(c, '{' | '}' | '"'))
                    .unwrap_or(rest.len());
                toks.push(Tok::Word(rest.get(..end).unwrap_or_default().to_owned()));
                rest = rest.get(end..).unwrap_or_default();
            }
        }
        if !toks.is_empty() {
            lines.push(Line { no, toks });
        }
    }
    Ok(lines)
}

fn is_blank(c: char) -> bool {
    matches!(c, ' ' | '\t' | '\r' | '\0')
}

/// Templates and variables, applied as lines are read.
#[derive(Default)]
struct Expander {
    templates: HashMap<String, Vec<Line>>,
    vars: Vec<(String, String)>,
    out: Vec<Line>,
}

impl Expander {
    fn run(&mut self, lines: Vec<Line>) -> Result<(), TextError> {
        let mut it = lines.into_iter();
        while let Some(line) = it.next() {
            if line.word(0) == Some("TEMPLATE") && line.toks.len() >= 2 {
                let name = line.word(1).unwrap_or_default().to_owned();
                let mut body = Vec::new();
                loop {
                    match it.next() {
                        Some(l) if l.word(0) == Some("END") && l.toks.len() == 1 => break,
                        Some(l) => body.push(l),
                        None => return Err(TextError::UnterminatedTemplate { line: line.no }),
                    }
                }
                self.templates.insert(name, body);
            } else {
                self.emit(line, 0)?;
            }
        }
        Ok(())
    }

    fn emit(&mut self, line: Line, depth: usize) -> Result<(), TextError> {
        let line = self.substitute(line, &[]);
        match line.word(0) {
            Some("SET") if line.toks.len() >= 3 => {
                let name = line.word(1).unwrap_or_default().to_owned();
                let value = line.word(2).unwrap_or_default().to_owned();
                // Longest names first, so `$AB` is not read as `$A` + `B`.
                self.vars.retain(|(n, _)| *n != name);
                self.vars.push((name, value));
                self.vars.sort_by_key(|v| std::cmp::Reverse(v.0.len()));
            }
            Some("USE")
                if line
                    .word(1)
                    .is_some_and(|name| self.templates.contains_key(name)) =>
            {
                if depth >= MAX_USE_DEPTH {
                    return Err(TextError::TemplateDepth { line: line.no });
                }
                let args: Vec<String> = (2..line.toks.len())
                    .filter_map(|i| line.word(i).map(str::to_owned))
                    .collect();
                let body = self
                    .templates
                    .get(line.word(1).unwrap_or_default())
                    .cloned()
                    .unwrap_or_default();
                for mut l in body {
                    l.no = line.no;
                    let l = self.substitute(l, &args);
                    self.emit(l, depth + 1)?;
                }
            }
            _ => self.out.push(line),
        }
        Ok(())
    }

    fn substitute(&self, mut line: Line, args: &[String]) -> Line {
        for tok in &mut line.toks {
            if let Tok::Word(s) | Tok::Quoted(s) = tok
                && s.contains('$')
            {
                // Highest argument number first, so `$10` is not `$1` + `0`.
                for (i, a) in args.iter().enumerate().rev() {
                    *s = s.replace(&format!("${}", i + 1), a);
                }
                for (name, value) in &self.vars {
                    *s = s.replace(&format!("${name}"), value);
                }
            }
        }
        line
    }
}

/// Parses a config into its entry tree, templates and variables applied.
///
/// # Errors
/// Any [`TextError`]: unbalanced braces or quotes, an unterminated template.
pub fn parse(text: &str) -> Result<Vec<Node>, TextError> {
    let mut ex = Expander::default();
    ex.run(lex(text)?)?;
    build(ex.out)
}

/// Parses config bytes: Latin-1 when they are not UTF-8.
///
/// # Errors
/// As [`parse`].
pub fn parse_bytes(bytes: &[u8]) -> Result<Vec<Node>, TextError> {
    match std::str::from_utf8(bytes) {
        Ok(text) => parse(text),
        Err(_) => parse(&bytes.iter().map(|&b| char::from(b)).collect::<String>()),
    }
}

fn build(lines: Vec<Line>) -> Result<Vec<Node>, TextError> {
    // `stack` holds the open blocks' entries, each with the line it opened on.
    let mut root: Vec<Node> = Vec::new();
    let mut stack: Vec<(Node, u32)> = Vec::new();
    for line in lines {
        let mut current: Option<Node> = None;
        for tok in line.toks {
            match tok {
                Tok::Word(text) => push_word(&mut current, line.no, text, false),
                Tok::Quoted(text) => push_word(&mut current, line.no, text, true),
                Tok::Open => {
                    let mut head = match current.take() {
                        Some(node) => node,
                        None => {
                            let siblings = match stack.last_mut() {
                                Some((node, _)) => node.block.get_or_insert_with(Vec::new),
                                None => &mut root,
                            };
                            match siblings.pop() {
                                Some(prev) if prev.block.is_none() => prev,
                                Some(prev) => {
                                    siblings.push(prev);
                                    return Err(TextError::BraceWithoutHead { line: line.no });
                                }
                                None => return Err(TextError::BraceWithoutHead { line: line.no }),
                            }
                        }
                    };
                    head.block = Some(Vec::new());
                    stack.push((head, line.no));
                }
                Tok::Close => {
                    if let Some(node) = current.take() {
                        attach(&mut stack, &mut root, node);
                    }
                    let (done, _) = stack
                        .pop()
                        .ok_or(TextError::UnmatchedClose { line: line.no })?;
                    attach(&mut stack, &mut root, done);
                }
            }
        }
        if let Some(node) = current {
            attach(&mut stack, &mut root, node);
        }
    }
    match stack.first() {
        Some((_, opened)) => Err(TextError::Unclosed { line: *opened }),
        None => Ok(root),
    }
}

fn push_word(current: &mut Option<Node>, line: u32, text: String, quoted: bool) {
    current
        .get_or_insert_with(|| Node {
            line,
            words: Vec::new(),
            block: None,
        })
        .words
        .push(Atom { text, quoted });
}

fn attach(stack: &mut [(Node, u32)], root: &mut Vec<Node>, node: Node) {
    match stack.last_mut() {
        Some((parent, _)) => parent.block.get_or_insert_with(Vec::new).push(node),
        None => root.push(node),
    }
}

/// A quoted display name with its `^` inch marks restored.
#[must_use]
pub fn display(text: &str) -> String {
    text.replace('^', "\"")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn keys(nodes: &[Node]) -> Vec<&str> {
        nodes.iter().map(Node::key).collect()
    }

    #[test]
    fn blocks_open_on_the_line_or_the_line_after() {
        let doc = parse("name \"Hi-Hat\"\n{\nprio 0\n}\npad Kick {\nmaxpoly 4\n}\n").unwrap();
        assert_eq!(keys(&doc), ["name", "pad"]);
        assert_eq!(doc[0].arg(0), Some("Hi-Hat"));
        assert!(doc[0].words[1].quoted);
        assert_eq!(keys(doc[0].children()), ["prio"]);
        assert_eq!(doc[1].child("maxpoly").and_then(|n| n.num(0)), Some(4.0));
    }

    #[test]
    fn templates_replay_with_arguments_and_variables() {
        let text = "SET FADE 0.02\nTEMPLATE Std\npads {\nride$1 RD_R Bow\n}\nfade $FADE\nEND\n\
                    Ride1 ANY {\nUSE Std 4\n}\n";
        let doc = parse(text).unwrap();
        assert_eq!(keys(&doc), ["Ride1"]);
        let ride = &doc[0];
        assert_eq!(keys(ride.children()), ["pads", "fade"]);
        assert_eq!(ride.children()[0].children()[0].key(), "ride4");
        assert_eq!(ride.children()[1].arg(0), Some("0.02"));
    }

    #[test]
    fn comments_nul_and_quotes() {
        let doc = parse("#V 2.0\nsoundlib \"SL-A B\"\x00\n x \"14^ Sabian\"\n").unwrap();
        assert_eq!(keys(&doc), ["soundlib", "x"]);
        assert_eq!(doc[0].arg(0), Some("SL-A B"));
        assert_eq!(display(doc[1].arg(0).unwrap()), "14\" Sabian");
    }

    #[test]
    fn structure_faults_name_their_line() {
        assert_eq!(parse("a {\nb\n"), Err(TextError::Unclosed { line: 1 }));
        assert_eq!(parse("a\n}\n"), Err(TextError::UnmatchedClose { line: 2 }));
        assert_eq!(parse("{\n}"), Err(TextError::BraceWithoutHead { line: 1 }));
        assert_eq!(
            parse("a \"b\n"),
            Err(TextError::UnterminatedQuote { line: 1 })
        );
        assert_eq!(
            parse("TEMPLATE t\na\n"),
            Err(TextError::UnterminatedTemplate { line: 1 })
        );
        assert_eq!(
            parse("TEMPLATE t\nUSE t\nEND\nUSE t\n"),
            Err(TextError::TemplateDepth { line: 4 })
        );
    }

    /// Chunking law: the tree does not depend on where a block opens.
    #[test]
    fn brace_placement_does_not_change_the_tree() {
        let a = parse("p x {\nk 1\nq {\nz\n}\n}\n").unwrap();
        let b = parse("p x\n{\nk 1\nq\n{\nz\n}\n}\n").unwrap();
        let strip = |n: &[Node]| format!("{:?}", n).replace(|c: char| c.is_ascii_digit(), "");
        assert_eq!(strip(&a), strip(&b));
    }
}
