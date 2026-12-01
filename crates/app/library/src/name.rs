//! What a library is called: its `.nicnt` product, else its folder's name.

use std::io::Read;
use std::path::Path;

/// The product's name and company from a `.nicnt`'s product XML (first 64 KiB).
#[must_use]
pub fn product(nicnt: &Path) -> Option<(String, String)> {
    let mut bytes = Vec::new();
    std::fs::File::open(nicnt)
        .ok()?
        .take(64 * 1024)
        .read_to_end(&mut bytes)
        .ok()?;
    let text = String::from_utf8_lossy(&bytes);
    let field = |tag: &str| -> Option<String> {
        let open = format!("<{tag}>");
        let rest = text.get(text.find(&open)? + open.len()..)?;
        let value = crate::unescape_xml(rest.get(..rest.find('<')?)?);
        let value = value.trim();
        (!value.is_empty() && value.len() < 120).then(|| value.to_owned())
    };
    Some((field("Name")?, field("Company").unwrap_or_default()))
}

/// A folder name cleaned of versions/noise, plus any bracketed vendor name.
#[must_use]
pub fn clean_name(folder: &str) -> (String, String) {
    let (mut vendor, mut kept, mut inner) = (String::new(), String::new(), String::new());
    let (mut depth, mut square) = (0usize, false);
    for c in folder.chars() {
        match c {
            '[' | '(' | '{' => {
                if depth == 0 {
                    inner.clear();
                    square = c == '[';
                }
                depth += 1;
                kept.push(' ');
            }
            ']' | ')' | '}' if depth > 0 => {
                depth -= 1;
                let w = words(&inner);
                if depth == 0 && square && !w.is_empty() {
                    vendor = w.join(" ");
                }
            }
            _ if depth > 0 => inner.push(c),
            _ => kept.push(c),
        }
    }
    let name = words(&kept).join(" ");
    let name = name.trim_matches(['-', ' ']);
    if name.is_empty() {
        (folder.trim().to_owned(), vendor)
    } else {
        (name.to_owned(), vendor)
    }
}

fn words(text: &str) -> Vec<&str> {
    const NOISE: &[&str] = &[
        "kontakt", "library", "nki", "full", "win", "mac", "osx", "pc", "update",
    ];
    let version = |w: &str| {
        let w = w.strip_prefix(['v', 'V']).unwrap_or(w);
        !w.is_empty()
            && w.starts_with(|c: char| c.is_ascii_digit())
            && (w.contains('.') || w.len() < 3 && text.contains(['v', 'V']))
            && w.chars()
                .all(|c| c.is_ascii_digit() || c == '.' || c.is_ascii_lowercase() && c < 'g')
    };
    text.split(|c: char| c.is_whitespace() || c == '_')
        .filter(|w| !w.is_empty() && !version(w) && !NOISE.contains(&w.to_lowercase().as_str()))
        .collect()
}
