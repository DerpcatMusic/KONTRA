//! Library pictures. Kontakt's: `Resources/pictures/<name>.png` and the
//! `.txt` beside it that says how the image animates and stretches. A UVI
//! script's: a path from its folder inside the program's bank.

use std::borrow::Cow;
#[cfg(feature = "compat")]
use std::collections::BTreeMap;
use std::collections::HashMap;
use std::io::Read as _;
use std::path::{Component, Path, PathBuf};

#[cfg(feature = "compat")]
use kontra_format_kontakt::Resources;
use kontra_ui_model as ui;

/// A library's resource files, read by tree asset path, with a per-library
/// metadata cache so repeated widgets sharing an image never re-read headers.
pub struct Library {
    backing: LibraryBacking,
    #[cfg(feature = "compat")]
    tools: HashMap<String, Option<Resources>>,
    meta_cache: HashMap<String, Option<ui::ImageMeta>>,
}

enum LibraryBacking {
    #[cfg(feature = "compat")]
    Kontakt(Resources),
    #[cfg(feature = "compat")]
    Uvi(Box<kontra_format_uvi::Resources>),
    #[cfg(feature = "compat")]
    Toontrack {
        dir: PathBuf,
        extras: BTreeMap<String, PathBuf>,
    },
    DecentSampler {
        dir: PathBuf,
    },
    #[cfg(not(feature = "compat"))]
    Empty,
}

#[cfg(feature = "compat")]
pub(super) fn tool_name(container: &Path) -> Option<&str> {
    let tool = container.parent()?;
    (container.file_name()?.eq_ignore_ascii_case("Samples")
        && tool.parent()?.file_name()?.eq_ignore_ascii_case("Tools"))
    .then(|| tool.file_name()?.to_str())?
}

#[cfg(feature = "compat")]
fn tool_asset(path: &str) -> Option<(&str, &str)> {
    let (name, file) = path.split_once('/')?;
    if !file.starts_with("native_ui/")
        || path.contains(['\\', ':'])
        || path.split('/').any(|s| matches!(s, "" | "." | ".."))
    {
        return None;
    }
    Some((name, file))
}

impl Library {
    #[cfg(feature = "compat")]
    fn tool<'a>(&mut self, path: &'a str) -> Option<(&mut Resources, &'a str)> {
        let (name, file) = tool_asset(path)?;
        let resource = self.tools.entry(name.to_owned()).or_insert_with(|| {
            for install in kontra_library::kontakt::candidates() {
                for parent in install.ancestors().skip(1) {
                    let root = parent.join("Content/Tools");
                    let folder = root.join(name).join("Samples");
                    if folder.is_dir()
                        && folder
                            .canonicalize()
                            .ok()?
                            .starts_with(root.canonicalize().ok()?)
                    {
                        return Some(Resources::open(&folder));
                    }
                }
            }
            None
        });
        Some((resource.as_mut()?, file))
    }

    /// The library the instrument at `path` belongs to.
    #[must_use]
    pub fn open(path: &Path) -> Self {
        Self::open_preferring(path, None)
    }

    /// Like [`Self::open`], preferring a named Kontakt `.nkr` container when
    /// multiple containers exist beside the instrument.
    #[must_use]
    pub fn open_preferring(path: &Path, preferred_container: Option<&str>) -> Self {
        #[cfg(not(feature = "compat"))]
        let _ = preferred_container;
        #[cfg(feature = "compat")]
        let backing = if kontra_format_uvi::is_uvi(path) {
            LibraryBacking::Uvi(Box::new(kontra_format_uvi::Resources::open(path)))
        } else if kontra_format_toontrack::format::is_preset(path) {
            let (dir, extras) = kontra_format_toontrack::format::resolve_library_dirs(
                path,
                &kontra_format_toontrack::format::library_roots(),
            )
            .unwrap_or_else(|| {
                let fallback = path
                    .parent()
                    .and_then(Path::parent)
                    .unwrap_or(path)
                    .to_path_buf();
                (fallback, BTreeMap::new())
            });
            LibraryBacking::Toontrack { dir, extras }
        } else if kontra_format_toontrack::library::is_library(path) {
            LibraryBacking::Toontrack {
                dir: path.to_path_buf(),
                extras: BTreeMap::new(),
            }
        } else if path
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|e| e.eq_ignore_ascii_case("dspreset"))
        {
            LibraryBacking::DecentSampler {
                dir: path.parent().unwrap_or(path).to_path_buf(),
            }
        } else {
            LibraryBacking::Kontakt(Resources::open_preferring(path, preferred_container))
        };
        #[cfg(not(feature = "compat"))]
        let backing = if path
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|e| e.eq_ignore_ascii_case("dspreset"))
        {
            LibraryBacking::DecentSampler {
                dir: path.parent().unwrap_or(path).to_path_buf(),
            }
        } else {
            LibraryBacking::Empty
        };
        Self {
            backing,
            #[cfg(feature = "compat")]
            tools: HashMap::new(),
            meta_cache: HashMap::new(),
        }
    }

    /// The bytes of the file at a tree asset path.
    pub fn read(&mut self, path: &str) -> Option<Vec<u8>> {
        #[cfg(feature = "compat")]
        if let Some(path) = path.strip_prefix("@tool/")
            && matches!(self.backing, LibraryBacking::Kontakt(_))
        {
            let (tool, file) = self.tool(path)?;
            return tool.read(file);
        }
        match &mut self.backing {
            #[cfg(feature = "compat")]
            LibraryBacking::Kontakt(r) => r.read(path.strip_prefix("Resources/").unwrap_or(path)),
            #[cfg(feature = "compat")]
            LibraryBacking::Uvi(r) => r.read(path),
            #[cfg(feature = "compat")]
            LibraryBacking::Toontrack { dir, extras } => {
                let rel = Path::new(path);
                if rel.is_absolute()
                    || rel.components().any(|c| {
                        matches!(
                            c,
                            Component::ParentDir | Component::RootDir | Component::Prefix(_)
                        )
                    })
                {
                    return None;
                }
                if let Some(rest) = path.strip_prefix("ext/")
                    && let Some((lib_key, inner)) = rest.split_once('/')
                    && let Some(edir) = extras.get(&lib_key.to_ascii_lowercase())
                {
                    return kontra_format_toontrack::layout::read_asset_bytes(edir, inner);
                }
                kontra_format_toontrack::layout::read_asset_bytes(dir, path)
            }
            LibraryBacking::DecentSampler { dir } => {
                let full = resolve_decentsampler_file(dir, path)?;
                std::fs::read(&full).ok()
            }
            #[cfg(not(feature = "compat"))]
            LibraryBacking::Empty => None,
        }
    }

    /// Reads at most `max_bytes` from the start of `path` (for header probes
    /// without decrypting or allocating multi-megabyte sprite strips).
    pub fn read_prefix(&mut self, path: &str, max_bytes: usize) -> Option<Vec<u8>> {
        #[cfg(feature = "compat")]
        if let Some(path) = path.strip_prefix("@tool/")
            && matches!(self.backing, LibraryBacking::Kontakt(_))
        {
            let (tool, file) = self.tool(path)?;
            return tool.read_prefix(file, max_bytes);
        }
        match &mut self.backing {
            #[cfg(feature = "compat")]
            LibraryBacking::Kontakt(r) => {
                r.read_prefix(path.strip_prefix("Resources/").unwrap_or(path), max_bytes)
            }
            #[cfg(feature = "compat")]
            LibraryBacking::Uvi(r) => r.read_prefix(path, max_bytes),
            LibraryBacking::DecentSampler { dir } => {
                let full = resolve_decentsampler_file(dir, path)?;
                let file = std::fs::File::open(&full).ok()?;
                let mut bytes = Vec::with_capacity(max_bytes.min(4096));
                file.take(max_bytes as u64).read_to_end(&mut bytes).ok()?;
                Some(bytes)
            }
            #[cfg(feature = "compat")]
            LibraryBacking::Toontrack { .. } => {
                let mut bytes = self.read(path)?;
                bytes.truncate(max_bytes);
                Some(bytes)
            }
            #[cfg(not(feature = "compat"))]
            LibraryBacking::Empty => None,
        }
    }

    /// The layout of the picture at `path`: its sidecar, and one frame's
    /// size from the image header; `None` when the library has neither.
    pub fn meta(&mut self, path: &str) -> Option<ui::ImageMeta> {
        if let Some(cached) = self.meta_cache.get(path) {
            return *cached;
        }
        let stem = strip_image_ext(path);
        let txt = self.read(&format!("{stem}.txt"));
        let prefix_limit = header_prefix_limit(path);
        let size = self.read_prefix(path, prefix_limit).map(|prefix| {
            size(&prefix).or_else(|| {
                // JPEGs with large EXIF/ICC metadata blocks before SOF can
                // exceed the 16 KiB header probe; fall back to a full read.
                (prefix.len() >= prefix_limit)
                    .then(|| self.read(path).and_then(|full| size(&full)))
                    .flatten()
            })
        });
        let result = if txt.is_none() && size.is_none() {
            None
        } else {
            let txt_bytes = txt.unwrap_or_default();
            let decoded = decode_sidecar_text(&txt_bytes);
            let mut meta = meta(&decoded);
            meta.size = size.flatten().map(|(w, h)| {
                let frames = f64::from(meta.frames);
                match meta.axis {
                    ui::Orientation::Horizontal => ui::Size {
                        width: (w / frames).floor(),
                        height: h,
                    },
                    ui::Orientation::Vertical => ui::Size {
                        width: w,
                        height: (h / frames).floor(),
                    },
                }
            });
            Some(meta)
        };
        self.meta_cache.insert(path.to_owned(), result);
        result
    }
}

fn resolve_decentsampler_file(dir: &Path, path: &str) -> Option<PathBuf> {
    let rel = Path::new(path);
    if path.is_empty()
        || rel.is_absolute()
        || rel.components().any(|c| {
            matches!(
                c,
                Component::ParentDir | Component::RootDir | Component::Prefix(_)
            )
        })
    {
        return None;
    }
    let root = std::fs::canonicalize(dir).ok()?;
    let full = std::fs::canonicalize(dir.join(rel)).ok()?;
    if !full.starts_with(&root) {
        return None;
    }
    if !std::fs::metadata(&full).ok()?.is_file() {
        return None;
    }
    Some(full)
}

fn header_prefix_limit(path: &str) -> usize {
    let ext = Path::new(path)
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("");
    if ext.eq_ignore_ascii_case("png")
        || ext.eq_ignore_ascii_case("tga")
        || ext.eq_ignore_ascii_case("webp")
    {
        64
    } else {
        16_384
    }
}

fn strip_image_ext(path: &str) -> &str {
    const EXTS: [&str; 6] = [".png", ".tga", ".jpg", ".jpeg", ".webp", ".svg"];
    for ext in EXTS {
        if let Some(cut) = path.len().checked_sub(ext.len())
            && cut > 0
            && path
                .get(cut..)
                .is_some_and(|tail| tail.eq_ignore_ascii_case(ext))
            && let Some(stem) = path.get(..cut)
        {
            return stem;
        }
    }
    path
}

/// A picture's size, from its header: a PNG's, WebP's, JPEG's, or TGA's pixels,
/// or an SVG's points (`width`/`height`, else its `viewBox`).
fn size(bytes: &[u8]) -> Option<(f64, f64)> {
    let at = |at: usize, n: usize| {
        Some(
            bytes
                .get(at..at + n)?
                .iter()
                .rev()
                .fold(0, |v, b| v << 8 | u32::from(*b)),
        )
    };
    if bytes.get(..8) == Some(b"\x89PNG\r\n\x1a\n".as_slice())
        && bytes.get(12..16) == Some(b"IHDR".as_slice())
    {
        let be = |at: usize| {
            Some(f64::from(u32::from_be_bytes(
                bytes.get(at..at + 4)?.try_into().ok()?,
            )))
        };
        return Some((be(16)?, be(20)?));
    }
    if bytes.get(..4) == Some(b"RIFF".as_slice()) && bytes.get(8..12) == Some(b"WEBP".as_slice()) {
        let (w, h) = match bytes.get(12..16)? {
            b"VP8X" => (at(24, 3)? + 1, at(27, 3)? + 1),
            b"VP8L" => {
                let bits = at(21, 4)?;
                ((bits & 0x3fff) + 1, (bits >> 14 & 0x3fff) + 1)
            }
            _ => (at(26, 2)? & 0x3fff, at(28, 2)? & 0x3fff),
        };
        return Some((f64::from(w), f64::from(h)));
    }
    if bytes.get(..2) == Some(&[0xFF, 0xD8])
        && let Some(jpeg) = jpeg_size(bytes)
    {
        return Some(jpeg);
    }
    let svg_head = String::from_utf8_lossy(bytes.get(..bytes.len().min(16_384))?);
    if let Some(svg) = svg_size(&svg_head) {
        return Some(svg);
    }
    // Targa (.tga) 18-byte header: color_map_type <= 1, image_type in {1,2,3,9,10,11}, bpp in {8,16,24,32}.
    if let Some(hdr) = bytes.get(..18).and_then(|s| <[u8; 18]>::try_from(s).ok())
        && hdr[1] <= 1
        && matches!(hdr[2], 1 | 2 | 3 | 9 | 10 | 11)
        && matches!(hdr[16], 8 | 16 | 24 | 32)
    {
        let w = u16::from_le_bytes([hdr[12], hdr[13]]);
        let h = u16::from_le_bytes([hdr[14], hdr[15]]);
        if w > 0 && h > 0 {
            return Some((f64::from(w), f64::from(h)));
        }
    }
    None
}

/// Reads `(width, height)` from a JPEG's first `SOF0..=SOF15` marker segment.
fn jpeg_size(bytes: &[u8]) -> Option<(f64, f64)> {
    let mut i = 2usize;
    while i + 1 < bytes.len() {
        while bytes.get(i).is_some_and(|&b| b != 0xFF) {
            i += 1;
        }
        while bytes.get(i) == Some(&0xFF) {
            i += 1;
        }
        let marker = *bytes.get(i)?;
        i += 1;
        // Standalone markers with no payload length.
        if marker == 0x00 || marker == 0x01 || (0xD0..=0xD8).contains(&marker) {
            continue;
        }
        // EOI or SOS (scan data follows; SOF always precedes SOS).
        if marker == 0xD9 || marker == 0xDA {
            return None;
        }
        let seg_len = usize::from(u16::from_be_bytes([*bytes.get(i)?, *bytes.get(i + 1)?]));
        if seg_len < 2 || i + seg_len > bytes.len() {
            return None;
        }
        let is_sof = (0xC0..=0xCF).contains(&marker) && !matches!(marker, 0xC4 | 0xC8 | 0xCC);
        if is_sof && seg_len >= 7 {
            let h = u16::from_be_bytes([*bytes.get(i + 3)?, *bytes.get(i + 4)?]);
            let w = u16::from_be_bytes([*bytes.get(i + 5)?, *bytes.get(i + 6)?]);
            if w > 0 && h > 0 {
                return Some((f64::from(w), f64::from(h)));
            }
            return None;
        }
        i += seg_len;
    }
    None
}

fn svg_size(text: &str) -> Option<(f64, f64)> {
    let lower = text.to_ascii_lowercase();
    let mut search = 0usize;
    let start = loop {
        let rel = lower.get(search..)?.find("<svg")?;
        let at = search + rel;
        let next = lower.as_bytes().get(at + 4).copied();
        if matches!(next, Some(b' ' | b'\t' | b'\n' | b'\r' | b'>' | b'/')) {
            break at;
        }
        search = at + 4;
    };
    let tag_end = text.get(start..)?.find('>')?;
    let tag = text.get(start..start + tag_end)?;
    let attr = |name: &str| -> Option<&str> {
        let bytes = tag.as_bytes();
        let needle = name.as_bytes();
        let mut idx = 1usize;
        while idx + needle.len() < bytes.len() {
            if bytes.get(idx - 1).is_some_and(u8::is_ascii_whitespace)
                && bytes
                    .get(idx..idx + needle.len())
                    .is_some_and(|s| s.eq_ignore_ascii_case(needle))
            {
                let mut j = idx + needle.len();
                while bytes.get(j).is_some_and(u8::is_ascii_whitespace) {
                    j += 1;
                }
                if bytes.get(j) == Some(&b'=') {
                    j += 1;
                    while bytes.get(j).is_some_and(u8::is_ascii_whitespace) {
                        j += 1;
                    }
                    let quote = *bytes.get(j)?;
                    if quote == b'"' || quote == b'\'' {
                        let val_start = j + 1;
                        let val_rest = tag.get(val_start..)?;
                        let end = val_rest.find(quote as char)?;
                        return val_rest.get(..end);
                    }
                }
            }
            idx += 1;
        }
        None
    };
    let px = |v: &str| {
        let trimmed = v.trim();
        let num = trimmed
            .strip_suffix("px")
            .or_else(|| trimmed.strip_suffix("PX"))
            .unwrap_or(trimmed)
            .trim();
        let n = num.parse::<f64>().ok()?;
        (n.is_finite() && n > 0.0).then_some(n)
    };
    if let (Some(w), Some(h)) = (attr("width").and_then(px), attr("height").and_then(px)) {
        return Some((w, h));
    }
    let view: Vec<f64> = attr("viewBox")?
        .split(|c: char| c.is_ascii_whitespace() || c == ',')
        .filter(|s| !s.is_empty())
        .filter_map(|n| n.parse().ok())
        .collect();
    let (w, h) = (*view.get(2)?, *view.get(3)?);
    (w.is_finite() && h.is_finite() && w > 0.0 && h > 0.0).then_some((w, h))
}

/// The sidecar's keys, in the order Kontakt writes them.
const KEYS: [&str; 9] = [
    "Has Alpha Channel",
    "Number of Animations",
    "Horizontal Animation",
    "Horizontal Resizable",
    "Vertical Resizable",
    "Fixed Top",
    "Fixed Bottom",
    "Fixed Left",
    "Fixed Right",
];

/// A picture sidecar's fields (`Number of Animations: 31`, …).
///
/// Kontakt reads its own sidecars loosely: a field can run straight into the
/// next one with no line break — XPERIMENTA Harpsichord's `micsfader` carries
/// `Number of Animations: 127Horizontal Animation:  no` — so a value ends
/// where the next key starts, not at the end of its line. Read line by line,
/// that strip's 127 frames came out as one, and every fader showing it drew
/// the whole sprite sheet over the page instead of the one frame its position
/// names: five different mic levels, five identical drawings.
fn fields(txt: &str) -> Vec<(&'static str, &str)> {
    let lower = txt.to_ascii_lowercase();
    let mut at: Vec<(usize, &'static str)> = Vec::new();
    for &key in &KEYS {
        let needle = key.to_ascii_lowercase();
        for (i, _) in lower.match_indices(&needle) {
            at.push((i, key));
        }
    }
    at.sort_unstable_by_key(|&(i, _)| i);
    let mut fields = Vec::with_capacity(at.len());
    for (n, &(start, key)) in at.iter().enumerate() {
        let end = at.get(n + 1).map_or(txt.len(), |&(next, _)| next);
        // The colon must belong to *this* key. Searching the rest of the sidecar
        // for the first one took the colon out of the value of a key that has
        // none: `Fixed Right` followed by `Height: 9` set the right margin to 9.
        // Kontakt writes `Key: value` either on one line or with the next key
        // running straight into the value, so the colon is the first thing after
        // the key and any spaces or tabs — never past a line break.
        let after = start + key.len();
        let rest = txt.get(after..end).unwrap_or_default();
        let Some(value) = rest.trim_start_matches([' ', '\t']).strip_prefix(':') else {
            continue;
        };
        fields.push((key, value.trim()));
    }
    fields
}

/// A field's number: its leading digits. Kontakt reads `127Horizontal
/// Animation:  no` as 127 frames, and `0` before any run of digits as none.
fn number(value: &str) -> u32 {
    let digits: String = value
        .trim_start()
        .chars()
        .take_while(char::is_ascii_digit)
        .collect();
    digits.parse().unwrap_or(0)
}

/// Decodes a picture `.txt` sidecar, handling UTF-16LE (`FF FE`), UTF-16BE
/// (`FE FF`), and UTF-8 (with optional `EF BB BF` BOM) encodings.
fn decode_sidecar_text(bytes: &[u8]) -> Cow<'_, str> {
    if let Some(rest) = bytes.strip_prefix(&[0xFF, 0xFE]) {
        let units = rest
            .as_chunks::<2>()
            .0
            .iter()
            .copied()
            .map(u16::from_le_bytes);
        return Cow::Owned(
            char::decode_utf16(units)
                .map(|r| r.unwrap_or(char::REPLACEMENT_CHARACTER))
                .collect(),
        );
    }
    if let Some(rest) = bytes.strip_prefix(&[0xFE, 0xFF]) {
        let units = rest
            .as_chunks::<2>()
            .0
            .iter()
            .copied()
            .map(u16::from_be_bytes);
        return Cow::Owned(
            char::decode_utf16(units)
                .map(|r| r.unwrap_or(char::REPLACEMENT_CHARACTER))
                .collect(),
        );
    }
    let rest = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(bytes);
    String::from_utf8_lossy(rest)
}

/// A picture sidecar's lines (`Number of Animations: 31`, …).
#[must_use]
pub fn meta(txt: &str) -> ui::ImageMeta {
    let mut meta = ui::ImageMeta::default();
    for (key, value) in fields(txt) {
        // A flag is yes when it starts with yes: Kontakt reads its own
        // sidecars loosely, and one ships the typo `Horizontal Resizable:
        // yesm` (Electric Mint's `dropdown_topright`). Read as no, that
        // picture does not stretch, and `layout` then gives its control the
        // picture's 32 px width instead of the 171 the script asked for --
        // which puts the preset menu's arrow under the field beside it.
        let yes = value.to_ascii_lowercase().starts_with("yes");
        let n = number(value);
        match key {
            "Has Alpha Channel" => meta.alpha = yes,
            "Number of Animations" => meta.frames = n.max(1),
            "Horizontal Animation" if yes => meta.axis = ui::Orientation::Horizontal,
            "Horizontal Resizable" => meta.stretch[0] = yes,
            "Vertical Resizable" => meta.stretch[1] = yes,
            "Fixed Top" => meta.margins.top = n,
            "Fixed Bottom" => meta.margins.bottom = n,
            "Fixed Left" => meta.margins.left = n,
            "Fixed Right" => meta.margins.right = n,
            _ => {}
        }
    }
    meta
}

#[cfg(test)]
mod tests {
    #[cfg(feature = "compat")]
    #[test]
    fn tool_assets_stay_within_the_native_page() {
        assert_eq!(
            super::tool_asset("Keys/native_ui/art/key.svg"),
            Some(("Keys", "native_ui/art/key.svg"))
        );
        for path in [
            "../native_ui/a",
            "Keys/native_ui/../a",
            "Keys/native_ui/..\\a",
            "Keys/data/a",
            "/native_ui/a",
            "C:/native_ui/a",
        ] {
            assert_eq!(super::tool_asset(path), None);
        }
    }

    #[test]
    fn a_sidecar_says_frames_axis_and_stretch_and_the_header_sizes_one_frame() {
        let m = super::meta(
            "Has Alpha Channel: no\nNumber of Animations: 31\nHorizontal Animation: yes\nVertical Resizable: yes\nFixed Top: 4\n",
        );
        assert_eq!(
            (m.frames, m.axis, m.alpha, m.stretch, m.margins.top),
            (
                31,
                super::ui::Orientation::Horizontal,
                false,
                [false, true],
                4
            )
        );
        let mut png = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR".to_vec();
        png.extend(62u32.to_be_bytes());
        png.extend(31u32.to_be_bytes());
        assert_eq!(super::size(&png), Some((62., 31.)));
    }

    /// Electric Mint's `dropdown_topright` sidecar says `yesm`, and Kontakt
    /// stretches that picture: its menu keeps the script's 171 px width and
    /// the arrow sits at the field's right end.
    #[test]
    fn a_sidecar_flag_with_trailing_junk_is_still_yes() {
        let m = super::meta(
            "Horizontal Resizable: yesm\r\nVertical Resizable: no\r\nHorizontal Animation: yesm\r\n",
        );
        assert_eq!(m.stretch, [true, false], "yesm stretches, no does not");
        assert_eq!(m.axis, super::ui::Orientation::Horizontal);
        let m = super::meta("Has Alpha Channel: yesm\nHorizontal Resizable: no\n");
        assert_eq!((m.alpha, m.stretch), (true, [false, false]));
    }

    /// XPERIMENTA Harpsichord's `micsfader` sidecar runs its animation count
    /// into the next key: `Number of Animations: 127Horizontal Animation:
    /// no`. Read line by line that is not a number, so the 127-frame fader
    /// strip became one frame, its control took the whole 111×6096 sprite as
    /// its size, and five different mic levels drew the identical sheet.
    /// Kontakt reads the leading digits, and `Horizontal Animation: no`
    /// means frames stacked down — 6096/127 = 48 px each.
    #[test]
    fn a_sidecar_field_that_runs_into_the_next_one_keeps_its_number() {
        let m = super::meta(
            "Has Alpha Channel: yes \nNumber of Animations: 127Horizontal Animation:  no\nVertical Resizable: no\nHorizontal Resizable: no\nFixed Top: 0\nFixed Bottom: 0\nFixed Left: 0\nFixed Right:  0\n",
        );
        assert_eq!(m.frames, 127, "127 frames, not one");
        assert_eq!(m.axis, super::ui::Orientation::Vertical);
        assert_eq!((m.alpha, m.stretch), (true, [false, false]));
        assert_eq!(m.margins.right, 0, "a field ends where the next key starts");
    }

    /// A key with no colon at all must not borrow the colon from the line
    /// below: `Fixed Right` followed by `Height: 9` used to set the right
    /// margin to 9, because the search for the field's colon ran past the end
    /// of the key's own text.
    #[test]
    fn a_key_without_a_colon_takes_no_value_from_the_next_line() {
        let m = super::meta("Fixed Right\nHeight: 9\nFixed Top: 3\n");
        assert_eq!(m.margins.right, 0, "the colon belongs to `Height`");
        assert_eq!(m.margins.top, 3, "the well-formed field still reads");
        // A colon with only spaces before it still counts: Kontakt's writer
        // puts the value after `Key:` and a sidecar may pad the colon.
        let m = super::meta("Fixed Left : 7\n");
        assert_eq!(m.margins.left, 7);
    }

    /// A field still ends at the next key, so a line that is not one of
    /// Kontakt's (`Height: 1` after `Fixed Right: 0`) cannot be read as that
    /// field's number.
    #[test]
    fn a_field_reads_its_own_number_and_not_the_next_line_s() {
        let m = super::meta(
            "Number of Animations: 100\nVertical Resizable: no\nFixed Right:  0\nHeight: 1\n",
        );
        assert_eq!((m.frames, m.margins.right), (100, 0));
        assert_eq!(super::number("025"), 25, "a padded count keeps its value");
    }

    #[test]
    fn size_parses_jpeg_sof0_and_sof2_headers() {
        // Minimal JPEG: SOI + APP0 (16 bytes) + SOF0 (640x480) + EOI.
        let mut sof0 = vec![0xFF, 0xD8, 0xFF, 0xE0, 0x00, 0x06, 0, 0, 0, 0];
        sof0.extend_from_slice(&[
            0xFF, 0xC0, 0x00, 0x0B, 8, 0x01, 0xE0, 0x02, 0x80, 3, 1, 1, 0,
        ]);
        sof0.extend_from_slice(&[0xFF, 0xD9]);
        assert_eq!(super::size(&sof0), Some((640.0, 480.0)));

        // Progressive JPEG (SOF2) with padding 0xFF bytes and restart marker before SOF2 (1024x512).
        let mut sof2 = vec![0xFF, 0xD8, 0xFF, 0xFF, 0xD0, 0xFF, 0xC2, 0x00, 0x0B, 8];
        sof2.extend_from_slice(&512u16.to_be_bytes());
        sof2.extend_from_slice(&1024u16.to_be_bytes());
        sof2.extend_from_slice(&[3, 1, 1, 0, 0xFF, 0xD9]);
        assert_eq!(super::size(&sof2), Some((1024.0, 512.0)));
    }

    #[test]
    fn size_parses_tga_headers_and_robust_svg_variants() {
        // 16-bit and 32-bit TGA headers (types 2, 10, 1).
        for (img_type, bpp, w, h) in [
            (2u8, 32u8, 128u16, 64u16),
            (10, 16, 300, 150),
            (1, 8, 32, 48),
        ] {
            let mut tga = [0u8; 18];
            tga[1] = u8::from(img_type == 1);
            tga[2] = img_type;
            tga[12..14].copy_from_slice(&w.to_le_bytes());
            tga[14..16].copy_from_slice(&h.to_le_bytes());
            tga[16] = bpp;
            assert_eq!(super::size(&tga), Some((f64::from(w), f64::from(h))));
        }

        // SVG with >1 KiB XML comment prolog, single quotes, newlines, percentage width, comma viewBox.
        let comment = "x".repeat(1400);
        let svg = format!(
            "<?xml version='1.0'?><!-- {comment} -->\n<svg\n  width='100%'\n  height = '100%'\n  viewBox='0, 0, 240, 96'>\n</svg>"
        );
        assert_eq!(super::size(svg.as_bytes()), Some((240.0, 96.0)));

        // SVG with explicit px dimensions and single quotes.
        let svg_px = "<svg width='88px' height='44px'></svg>";
        assert_eq!(super::size(svg_px.as_bytes()), Some((88.0, 44.0)));
    }

    #[cfg(feature = "compat")]
    #[test]
    fn toontrack_library_reads_packed_ttfs_and_cross_library_ext_assets() {
        let dir = std::env::temp_dir().join(format!("kontra-pic-ttfs-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let main_lib = dir.join("SL-MAIN");
        let ext_lib = dir.join("SL-EXT");
        std::fs::create_dir_all(main_lib.join("Sounds")).unwrap();
        std::fs::create_dir_all(ext_lib.join("Sounds")).unwrap();
        std::fs::write(main_lib.join("Name"), "\"Main\" SL-MAIN\n").unwrap();
        std::fs::write(ext_lib.join("Name"), "\"Ext\" SL-EXT\n").unwrap();
        std::fs::write(main_lib.join("Sounds/soundb0.obw"), b"").unwrap();
        std::fs::write(ext_lib.join("Sounds/soundb0.obw"), b"").unwrap();

        let main_png = b"\x89PNG\r\n\x1a\nMAIN";
        let ext_png = b"\x89PNG\r\n\x1a\nEXT!";
        let main_ttfs = kontra_format_toontrack::ttfs::write(&[("Background.png", main_png)]);
        let ext_ttfs = kontra_format_toontrack::ttfs::write(&[("Snare/Ext.png", ext_png)]);
        std::fs::write(main_lib.join("GraphicsV3"), main_ttfs).unwrap();
        std::fs::write(ext_lib.join("GraphicsV2"), ext_ttfs).unwrap();

        let mut lib = super::Library {
            backing: super::LibraryBacking::Toontrack {
                dir: main_lib,
                extras: std::collections::BTreeMap::from([("sl-ext".to_owned(), ext_lib)]),
            },
            tools: std::collections::HashMap::new(),
            meta_cache: std::collections::HashMap::new(),
        };
        assert_eq!(
            lib.read("GraphicsV3/Background.png").as_deref(),
            Some(main_png.as_slice())
        );
        assert_eq!(
            lib.read("ext/sl-ext/GraphicsV2/Snare/Ext.png").as_deref(),
            Some(ext_png.as_slice())
        );
        // Path traversal is always rejected.
        assert_eq!(lib.read("../Name"), None);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn size_parses_svg_even_when_16k_prefix_cuts_a_multibyte_utf8_char() {
        let mut svg = b"<svg viewBox=\"0 0 64 32\"><!-- ".to_vec();
        // Pad to 16_383 bytes, then append a 3-byte UTF-8 sequence ("—") straddling byte 16_384.
        svg.resize(16_383, b'a');
        svg.extend_from_slice("—".as_bytes());
        svg.extend_from_slice(b" --></svg>");
        assert_eq!(super::size(&svg), Some((64., 32.)));
    }

    #[test]
    fn meta_falls_back_to_full_read_when_jpeg_exif_exceeds_16k_prefix() {
        let dir = std::env::temp_dir().join(format!(
            "kontra-picture-jpeg-fallback-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        // Build a synthetic JPEG with a 20 KiB APP1 segment before SOF0.
        let mut jpg = vec![0xFF, 0xD8, 0xFF, 0xE1];
        let app1_len: u16 = 20_000;
        jpg.extend_from_slice(&app1_len.to_be_bytes());
        jpg.resize(jpg.len() + usize::from(app1_len) - 2, 0x42);
        // SOF0 marker: len=11, precision=8, height=120, width=240.
        jpg.extend_from_slice(&[
            0xFF, 0xC0, 0x00, 0x0B, 0x08, 0x00, 0x78, 0x00, 0xF0, 0x01, 0, 0, 0,
        ]);
        let img_path = dir.join("big_exif.jpg");
        std::fs::write(&img_path, &jpg).unwrap();
        let preset_path = dir.join("test.dspreset");
        std::fs::write(&preset_path, b"<DecentSampler/>").unwrap();

        let mut lib = super::Library::open(&preset_path);
        let m = lib.meta("big_exif.jpg").expect("JPEG meta must resolve");
        assert_eq!(
            m.size,
            Some(super::ui::Size {
                width: 240.,
                height: 120.
            })
        );
        // Second call must hit the in-memory cache even after deleting the file.
        std::fs::remove_file(&img_path).unwrap();
        let cached = lib.meta("big_exif.jpg").expect("cached meta");
        assert_eq!(cached.size, m.size);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn utf16le_and_utf16be_bom_sidecars_decode_animation_frames_and_flags() {
        let src = "Has Alpha Channel: yes\r\nNumber of Animations: 128\r\nHorizontal Animation: no\r\nVertical Resizable: no\r\nHorizontal Resizable: no\r\nFixed Top: 2\r\n";

        let mut le = vec![0xFF, 0xFE];
        for unit in src.encode_utf16() {
            le.extend_from_slice(&unit.to_le_bytes());
        }
        let m_le = super::meta(&super::decode_sidecar_text(&le));
        assert_eq!(m_le.frames, 128, "UTF-16LE sidecar must parse 128 frames");
        assert_eq!(m_le.axis, super::ui::Orientation::Vertical);
        assert!(m_le.alpha);
        assert_eq!(m_le.margins.top, 2);

        let mut be = vec![0xFE, 0xFF];
        for unit in src.encode_utf16() {
            be.extend_from_slice(&unit.to_be_bytes());
        }
        let m_be = super::meta(&super::decode_sidecar_text(&be));
        assert_eq!(m_be.frames, 128, "UTF-16BE sidecar must parse 128 frames");
        assert_eq!(m_be.axis, super::ui::Orientation::Vertical);
        assert!(m_be.alpha);
        assert_eq!(m_be.margins.top, 2);

        // End-to-end through `Library::open_preferring` + `Library::meta`.
        let dir = std::env::temp_dir().join(format!("kontra-picture-utf16-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let mut png = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR".to_vec();
        png.extend(32u32.to_be_bytes());
        png.extend((32u32 * 128).to_be_bytes());
        std::fs::write(dir.join("knob.png"), &png).unwrap();
        std::fs::write(dir.join("knob.txt"), &le).unwrap();
        let preset_path = dir.join("test.dspreset");
        std::fs::write(&preset_path, b"<DecentSampler/>").unwrap();

        let mut lib = super::Library::open_preferring(&preset_path, Some("preferred.nkr"));
        let got = lib.meta("knob.png").expect("UTF-16LE sidecar meta");
        assert_eq!(got.frames, 128);
        assert_eq!(
            got.size,
            Some(super::ui::Size {
                width: 32.,
                height: 32.,
            })
        );
        let _ = std::fs::remove_dir_all(&dir);
    }
}
