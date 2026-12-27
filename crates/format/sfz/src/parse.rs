//! SFZ text into regions: comments out, `#define` and `#include` expanded,
//! `<curve>` tables parsed, opcodes inherited control/global → master → group → region
//! (sfzformat.com). Nothing here knows the instrument model.

use std::cmp::Reverse;
use std::collections::BTreeMap;
use std::path::{Component, Path, PathBuf};

/// Opcodes by name; the last value of a name wins.
pub(crate) type Opcodes = BTreeMap<String, String>;

/// How deep `#include` may nest.
const MAX_INCLUDE_DEPTH: u8 = 8;
/// How many `#include`s one document may read in all, so a file that
/// includes another many times cannot fan out without bound.
const MAX_INCLUDES: u16 = 256;
/// Maximum iterative passes when expanding nested `#define` macros.
const MAX_DEFINE_DEPTH: u8 = 16;
/// Hard cap on one expanded line's byte length to guard against exponential
/// macro growth (`#define $A $A$A`).
const MAX_EXPANDED_LINE_BYTES: usize = 65_536;
/// First custom `<curve>` index per ARIA SFZ v2 (indices `0..=6` are built-in).
const FIRST_CUSTOM_CURVE_INDEX: u16 = 7;

const SCOPE_HEADERS: [&str; 4] = ["global", "master", "group", "region"];

/// The text as the translator reads it.
pub(crate) struct Document {
    /// The opcodes of `<control>`.
    pub control: Opcodes,
    /// Custom `<curve>` tables (128 points over MIDI `0..=127`), keyed by `curve_index`.
    pub curves: BTreeMap<u16, Vec<f32>>,
    /// One per `<region>`: every opcode it inherits, its own last.
    pub regions: Vec<Opcodes>,
    /// What the text holds that is not read (feature, detail): other headers,
    /// bad includes, stray text.
    pub problems: Vec<(String, String)>,
}

/// Reads a file's text. SFZ files are often Latin-1, so bytes that are not
/// UTF-8 are replaced rather than failing the read. A UTF-8 BOM is dropped.
pub(crate) fn read(path: &Path) -> std::io::Result<String> {
    std::fs::read(path).map(|bytes| {
        let text = bytes.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(&bytes);
        String::from_utf8_lossy(text).into_owned()
    })
}

/// Parses `text`; `include` names resolve from `base`.
pub(crate) fn document(text: &str, base: &Path) -> Document {
    let mut pre = Preprocess {
        root: lexical(base),
        ..Preprocess::default()
    };
    pre.expand(text, base, 0);
    let mut chunks = pre.out.split('<');
    let mut doc = Document {
        control: Opcodes::new(),
        curves: BTreeMap::new(),
        regions: Vec::new(),
        problems: pre.problems,
    };
    if let Some(stray) = chunks.next().filter(|s| !s.trim().is_empty()) {
        doc.problems.push((
            "text outside headers".into(),
            stray.trim().chars().take(60).collect(),
        ));
    }
    // Scopes by level: global, master, group, region. A header replaces its
    // own level and clears every level below it.
    let mut scopes: [Opcodes; 4] = Default::default();
    let mut next_curve_index = FIRST_CUSTOM_CURVE_INDEX;
    for chunk in chunks {
        let (name, body) = chunk.split_once('>').unwrap_or((chunk, ""));
        let ops = opcodes(body);
        let header = name.trim();
        if header == "control" {
            doc.control.extend(ops);
            continue;
        }
        if header == "curve" {
            parse_curve(
                &ops,
                &mut doc.curves,
                &mut next_curve_index,
                &mut doc.problems,
            );
            continue;
        }
        let Some(level) = SCOPE_HEADERS.iter().position(|&h| h == header) else {
            doc.problems
                .push((format!("header <{header}>"), "opcodes not read".into()));
            continue;
        };
        for scope in scopes.iter_mut().skip(level) {
            scope.clear();
        }
        if let Some(scope) = scopes.get_mut(level) {
            *scope = ops;
        }
        if level == 3 {
            doc.regions.push(
                scopes
                    .iter()
                    .flatten()
                    .map(|(k, v)| (k.clone(), v.clone()))
                    .collect(),
            );
        }
    }
    doc
}

/// Parses a `<curve>` header (`curve_index=N`, `v000`..`v127`) into a 128-point
/// linearly interpolated table per SFZ v2 / ARIA (`sfzformat.com/headers/curve/`).
fn parse_curve(
    ops: &Opcodes,
    curves: &mut BTreeMap<u16, Vec<f32>>,
    next_auto: &mut u16,
    problems: &mut Vec<(String, String)>,
) {
    let index = if let Some(raw_idx) = ops.get("curve_index") {
        match raw_idx.trim().parse::<u16>() {
            Ok(idx) if idx <= 255 => idx,
            _ => {
                problems.push(("curve_index".into(), raw_idx.clone()));
                return;
            }
        }
    } else {
        while curves.contains_key(next_auto) && *next_auto < 255 {
            *next_auto += 1;
        }
        let assigned = *next_auto;
        *next_auto = next_auto.saturating_add(1);
        assigned
    };

    if index < FIRST_CUSTOM_CURVE_INDEX {
        problems.push((
            "built-in curve_index".into(),
            format!("curve {index} is reserved by ARIA (0..=6)"),
        ));
        return;
    }

    let mut knots: BTreeMap<usize, f32> = BTreeMap::new();
    for (k, v) in ops {
        if k == "curve_index" {
            continue;
        }
        if let Some(rest) = k.strip_prefix('v')
            && !rest.is_empty()
            && rest.len() <= 3
            && rest.bytes().all(|b| b.is_ascii_digit())
            && let Ok(idx) = rest.parse::<usize>()
            && idx <= 127
        {
            match v.trim().parse::<f32>() {
                Ok(val) if val.is_finite() => {
                    knots.insert(idx, val);
                }
                _ => problems.push((format!("curve {k}"), v.clone())),
            }
        } else {
            problems.push((format!("curve {k}"), v.clone()));
        }
    }

    // SFZ v2 default endpoints: v000=0 and v127=1 when unspecified.
    knots.entry(0).or_insert(0.0);
    knots.entry(127).or_insert(1.0);

    let points: Vec<(usize, f32)> = knots.into_iter().collect();
    let mut table = vec![0.0f32; 128];
    for pair in points.windows(2) {
        let [(x0, y0), (x1, y1)] = *pair else {
            continue;
        };
        let span = (x1 - x0) as f32;
        for x in x0..=x1 {
            if let Some(slot) = table.get_mut(x) {
                *slot = if span <= 0.0 {
                    y1
                } else {
                    y0 + (y1 - y0) * ((x - x0) as f32 / span)
                };
            }
        }
    }
    curves.insert(index, table);
}

/// The `name=value` pairs of a header body. A value runs to the next `name=`
/// (so it may hold spaces) or the end of the body.
fn opcodes(body: &str) -> Opcodes {
    let mut starts = Vec::new();
    let mut at_word = true;
    for (i, c) in body.char_indices() {
        if at_word {
            let rest = body.get(i..).unwrap_or_default();
            let len = rest
                .find(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
                .unwrap_or(rest.len());
            if len > 0 && rest.get(len..).is_some_and(|tail| tail.starts_with('=')) {
                starts.push((i, i + len, i + len + 1));
            }
        }
        at_word = c.is_whitespace();
    }
    starts
        .iter()
        .enumerate()
        .map(|(n, &(start, name_end, value_start))| {
            let end = starts.get(n + 1).map_or(body.len(), |next| next.0);
            let name = body.get(start..name_end).unwrap_or_default();
            let value = body.get(value_start..end).unwrap_or_default().trim();
            (name.into(), value.into())
        })
        .collect()
}

/// Comments, `#define` and `#include`, applied in file order. Defines are
/// global, as in SFZ, so an include sees the defines before it.
#[derive(Default)]
struct Preprocess {
    out: String,
    /// `$NAME` to its value, longest name first so `$A` never eats `$AB`.
    defines: Vec<(String, String)>,
    problems: Vec<(String, String)>,
    /// The document's folder: includes may not leave it.
    root: PathBuf,
    includes: u16,
}

impl Preprocess {
    fn expand(&mut self, text: &str, dir: &Path, depth: u8) {
        for line in strip_comments(text).lines() {
            let trimmed = line.trim_start();
            if let Some(rest) = trimmed.strip_prefix("#define") {
                match rest.trim().split_once(char::is_whitespace) {
                    Some((name, value))
                        if name.starts_with('$')
                            && name.len() > 1
                            && name
                                .bytes()
                                .skip(1)
                                .all(|b| b.is_ascii_alphanumeric() || b == b'_') =>
                    {
                        self.set_define(name, value.trim());
                    }
                    _ => self.problems.push(("#define".into(), trimmed.into())),
                }
            } else if let Some(rest) = trimmed.strip_prefix("#include") {
                let expanded_inc = self.substitute(rest.trim());
                let target = expanded_inc.trim().trim_matches('"');
                self.include(target, dir, depth);
            } else {
                let expanded = self.substitute(line);
                self.out.push_str(&expanded);
                self.out.push('\n');
            }
        }
    }

    fn set_define(&mut self, name: &str, value: &str) {
        if let Some(existing) = self.defines.iter_mut().find(|(k, _)| k == name) {
            existing.1 = value.to_owned();
        } else {
            self.defines.push((name.to_owned(), value.to_owned()));
            self.defines.sort_by_key(|(k, _)| Reverse(k.len()));
        }
    }

    /// Expands `#define` macros iteratively with bounded depth and output size
    /// to prevent cycles (`$A -> $B -> $A`) or exponential blowup (`$A -> $A$A`).
    fn substitute(&mut self, line: &str) -> String {
        if self.defines.is_empty() || !line.contains('$') {
            return line.to_owned();
        }
        let mut current = line.to_owned();
        for pass in 0..=MAX_DEFINE_DEPTH {
            if !current.contains('$') {
                return current;
            }
            let mut next = String::with_capacity(current.len());
            let mut pos = 0usize;
            let mut changed = false;
            let bytes = current.as_bytes();
            while pos < bytes.len() {
                if bytes.get(pos) == Some(&b'$') {
                    let tail = current.get(pos..).unwrap_or_default();
                    if let Some((k, v)) = self
                        .defines
                        .iter()
                        .find(|(k, _)| tail.starts_with(k.as_str()))
                    {
                        if next.len().saturating_add(v.len()) > MAX_EXPANDED_LINE_BYTES {
                            self.problems
                                .push(("#define expansion limit".into(), k.clone()));
                            return current;
                        }
                        next.push_str(v);
                        pos += k.len();
                        changed = true;
                        continue;
                    }
                }
                if let Some(ch) = current.get(pos..).and_then(|s| s.chars().next()) {
                    next.push(ch);
                    pos += ch.len_utf8();
                } else {
                    break;
                }
            }
            if !changed {
                return next;
            }
            current = next;
            if pass == MAX_DEFINE_DEPTH {
                self.problems
                    .push(("#define depth".into(), current.chars().take(60).collect()));
                return current;
            }
        }
        current
    }

    fn include(&mut self, name: &str, dir: &Path, depth: u8) {
        let name = name.replace('\\', "/");
        let path = lexical(&dir.join(&name));
        if Path::new(&name).has_root() || !path.starts_with(&self.root) {
            self.problems
                .push(("#include outside the folder".into(), name));
            return;
        }
        if depth >= MAX_INCLUDE_DEPTH || self.includes >= MAX_INCLUDES {
            self.problems
                .push(("#include depth".into(), path.display().to_string()));
            return;
        }
        self.includes += 1;
        match read(&path) {
            Ok(text) => self.expand(&text, path.parent().unwrap_or(dir), depth + 1),
            Err(e) => self
                .problems
                .push(("#include".into(), format!("{}: {e}", path.display()))),
        }
    }
}

/// `path` with `.` dropped and each `..` taking off the name before it.
fn lexical(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for part in path.components() {
        match part {
            Component::CurDir => {}
            Component::ParentDir => {
                let _ = out.pop();
            }
            other => out.push(other),
        }
    }
    out
}

/// Removes `//` and `/* */` comments. An unterminated block comment runs to the end.
///
/// Matching ARIA/sfizz, `//` starts a line comment only at start-of-line or when
/// preceded by ASCII whitespace so double slashes inside `sample=` paths (such as
/// `sample=Kick//909 BD GQ 05.flac`) are preserved.
fn strip_comments(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find('/') {
        out.push_str(rest.get(..at).unwrap_or_default());
        let tail = rest.get(at..).unwrap_or_default();
        if tail.starts_with("//") && out.as_bytes().last().is_none_or(u8::is_ascii_whitespace) {
            rest = tail
                .find('\n')
                .map_or("", |n| tail.get(n..).unwrap_or_default());
        } else if tail.starts_with("/*") {
            rest = tail
                .find("*/")
                .map_or("", |n| tail.get(n + 2..).unwrap_or_default());
        } else {
            out.push('/');
            rest = tail.get(1..).unwrap_or_default();
        }
    }
    out.push_str(rest);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strip_comments_preserves_double_slash_in_sample_paths_and_strips_comments() {
        let sfz = "\
// full line comment at start of file
<group> group=1 off_by=1
  // indented comment
<region> sample=Kick//909 BD GQ 05.flac key=35 hivel=64 // inline kick comment
<region> sample=Kick///909 BD GQ 06.flac /* block comment */ key=35 lovel=65
//C1
<region> sample=Snare/909.flac key=38
";
        let doc = document(sfz, Path::new("."));
        assert_eq!(doc.regions.len(), 3, "regions: {:?}", doc.regions);
        assert_eq!(
            doc.regions[0].get("sample").map(String::as_str),
            Some("Kick//909 BD GQ 05.flac")
        );
        assert_eq!(doc.regions[0].get("key").map(String::as_str), Some("35"));
        assert_eq!(doc.regions[0].get("hivel").map(String::as_str), Some("64"));
        assert_eq!(
            doc.regions[1].get("sample").map(String::as_str),
            Some("Kick///909 BD GQ 06.flac")
        );
        assert_eq!(doc.regions[1].get("key").map(String::as_str), Some("35"));
        assert_eq!(doc.regions[1].get("lovel").map(String::as_str), Some("65"));
        assert_eq!(
            doc.regions[2].get("sample").map(String::as_str),
            Some("Snare/909.flac")
        );
        assert_eq!(doc.regions[2].get("key").map(String::as_str), Some("38"));
    }
}
