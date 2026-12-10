//! `GraphicsV3/KitLayout` parser and kit picture resolver (F10, B18 of
//! `docs/specs/toontrack-format.md`).
//!
//! Coordinates (`Coords`) are offsets in source pixels from the center of
//! `Background.png` (+X right, +Y down). `StandCoords` is relative to the
//! drum's horizontal center and top edge. `Angle` selects the perspective
//! suffix (`1` = `_L45`/`_L`, `2` = `_C`/`_C45`, `3` = `_R45`/`_R`).
//! `EdgeDetection` carries `(alpha_threshold, contour_step)`, defaulting to
//! `(220, 7)` so semi-transparent drop shadows are excluded from click hits.

use std::collections::HashMap;
use std::fs::File;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock, Mutex, PoisonError};
use std::time::SystemTime;

use kontra_format::io::ReadAt;

use crate::config::Unknowns;
use crate::text::{self, Node, TextError};
use crate::ttfs;

/// Default `EdgeDetection` values (`threshold`, `step`) per B18.
pub const DEFAULT_EDGE_THRESHOLD: u8 = 220;
pub const DEFAULT_EDGE_STEP: u8 = 7;

/// Alpha-threshold hit-mask parameters (`EdgeDetection a b`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct EdgeDetection {
    /// Minimum alpha (`0..=255`) considered inside the drum outline.
    pub threshold: u8,
    /// Contour sampling step in pixels.
    pub step: u8,
}

impl Default for EdgeDetection {
    fn default() -> Self {
        Self {
            threshold: DEFAULT_EDGE_THRESHOLD,
            step: DEFAULT_EDGE_STEP,
        }
    }
}

/// One clickable/highlighted articulation inside a [`LayoutDrum`].
#[derive(Clone, Debug, PartialEq)]
pub struct LayoutArt {
    /// Pad name matching `uberconf` / `KitPad::name` (e.g. `"snareR"`, `"ride4BL"`).
    pub pad: String,
    /// Highlight overlay PNG stem, if any (empty or numeric flags mean none).
    pub hilite: Option<String>,
    pub generate_hilite: bool,
    pub generate_hilite_value: i32,
    /// Top-left offset of the highlight overlay inside the drum rect.
    pub hilite_coords: [i32; 2],
    pub hit_area_coords: [i32; 2],
    pub velocity: f32,
}

impl Default for LayoutArt {
    fn default() -> Self {
        Self {
            pad: String::new(),
            hilite: None,
            generate_hilite: false,
            generate_hilite_value: 40,
            hilite_coords: [0, 0],
            hit_area_coords: [0, 0],
            velocity: 1.0,
        }
    }
}

/// One alternative drum entry inside a [`LayoutPosition`].
#[derive(Clone, Debug, PartialEq)]
pub struct LayoutDrum {
    /// Drum code matching `uberconf` (`"1822GMS"`, `"14LBB1"`), or `"None"`.
    pub id: String,
    /// Alternative ordinal (`-1` = unloaded/empty).
    pub alt: i32,
    pub background: Option<String>,
    pub stand: Option<String>,
    pub animations: Vec<String>,
    pub state_animation: Option<String>,
    pub background_z: Option<i32>,
    pub stand_z: Option<i32>,
    pub stand_coords: Option<[i32; 2]>,
    pub animation_coords: [i32; 2],
    pub state_anim_coords: [i32; 2],
    pub prop_butt_coords: [i32; 2],
    pub animation_speed: [i32; 2],
    pub edge_detection: EdgeDetection,
    /// Sorted `[x0, y0, x1, y1]` small preview crop rectangle.
    pub crop_small_image: Option<[i32; 4]>,
    pub arts: Vec<LayoutArt>,
}

impl LayoutDrum {
    /// Whether this entry represents the empty/unloaded slot (`None -1`).
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.alt < 0 || self.id.eq_ignore_ascii_case("None")
    }
}

/// One kit position in `KitLayout`.
#[derive(Clone, Debug, PartialEq)]
pub struct LayoutPosition {
    pub name: String,
    pub index: i32,
    /// Position category (`"Kick"`, `"Snare"`, `"Hihat"`, `"Tom"`, `"Cymbal"`, `"Percussion"`).
    pub kind: String,
    /// Center offset from the center of `Background.png` (`+X` right, `+Y` down).
    pub coords: [i32; 2],
    /// Stand offset relative to the drum's horizontal center and top edge.
    pub stand_coords: [i32; 2],
    /// Perspective variant `1..=3` (`1` left, `2` center, `3` right).
    pub angle: u8,
    pub background_z: i32,
    pub stand_z: i32,
    pub pos_color_correction: [i32; 3],
    pub stand_color_correction: [i32; 3],
    pub brightness: [i32; 2],
    pub opacity: i32,
    pub drums: Vec<LayoutDrum>,
}

impl LayoutPosition {
    /// Finds the layout entry for drum code `code` (case-insensitive).
    #[must_use]
    pub fn drum(&self, code: &str) -> Option<&LayoutDrum> {
        self.drums.iter().find(|d| d.id.eq_ignore_ascii_case(code))
    }
}

/// Parsed `GraphicsV3/KitLayout`.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct KitLayout {
    pub positions: Vec<LayoutPosition>,
    pub ezx_id: Option<String>,
    pub color_correction: [i32; 4],
    pub unknown: Unknowns,
}

fn int_arg(node: &Node, index: usize) -> Option<i32> {
    node.num(index).map(|v| v.round() as i32)
}

fn pair_i32(node: &Node) -> [i32; 2] {
    [int_arg(node, 0).unwrap_or(0), int_arg(node, 1).unwrap_or(0)]
}

fn triple_i32(node: &Node) -> [i32; 3] {
    [
        int_arg(node, 0).unwrap_or(0),
        int_arg(node, 1).unwrap_or(0),
        int_arg(node, 2).unwrap_or(0),
    ]
}

fn non_empty_arg(node: &Node) -> Option<String> {
    node.arg(0)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
}

/// Parses `KitLayout` bytes using the shared Toontrack config tokenizer.
///
/// # Errors
/// Returns [`TextError`] when the block grammar is malformed.
pub fn parse_bytes(bytes: &[u8]) -> Result<KitLayout, TextError> {
    let nodes = text::parse_bytes(bytes)?;
    Ok(parse_nodes(&nodes))
}

/// Parses `KitLayout` text.
///
/// # Errors
/// Returns [`TextError`] when the block grammar is malformed.
pub fn parse(src: &str) -> Result<KitLayout, TextError> {
    parse_bytes(src.as_bytes())
}

/// Builds a [`KitLayout`] from already-tokenized [`Node`]s.
#[must_use]
pub fn parse_nodes(nodes: &[Node]) -> KitLayout {
    let mut layout = KitLayout::default();
    for n in nodes {
        match n.key() {
            "Position" => layout
                .positions
                .push(parse_position(n, &mut layout.unknown)),
            "EZXId" => layout.ezx_id = non_empty_arg(n),
            "ColorCorrection" => {
                layout.color_correction = [
                    int_arg(n, 0).unwrap_or(0),
                    int_arg(n, 1).unwrap_or(0),
                    int_arg(n, 2).unwrap_or(0),
                    int_arg(n, 3).unwrap_or(0),
                ];
            }
            _ => layout
                .unknown
                .0
                .push(("KitLayout".into(), n.key().to_owned(), n.line)),
        }
    }
    layout
}

fn parse_position(n: &Node, unknown: &mut Unknowns) -> LayoutPosition {
    let mut pos = LayoutPosition {
        name: n.arg(0).unwrap_or_default().to_owned(),
        index: int_arg(n, 1).unwrap_or(0),
        kind: String::new(),
        coords: [0, 0],
        stand_coords: [0, 0],
        angle: 2,
        background_z: 0,
        stand_z: -1,
        pos_color_correction: [0, 0, 0],
        stand_color_correction: [0, 0, 0],
        brightness: [0, 0],
        opacity: 100,
        drums: Vec::new(),
    };
    for c in n.children() {
        match c.key() {
            "Type" => pos.kind = c.arg(0).unwrap_or_default().to_owned(),
            "Coords" => pos.coords = pair_i32(c),
            "StandCoords" => pos.stand_coords = pair_i32(c),
            "Angle" => pos.angle = int_arg(c, 0).unwrap_or(2).clamp(1, 3) as u8,
            "BackgroundZ" => pos.background_z = int_arg(c, 0).unwrap_or(0),
            "StandZ" => pos.stand_z = int_arg(c, 0).unwrap_or(-1),
            "PosColorCorrection" => pos.pos_color_correction = triple_i32(c),
            "StandColorCorrection" => pos.stand_color_correction = triple_i32(c),
            "Brightness" => pos.brightness = pair_i32(c),
            "Opacity" => pos.opacity = int_arg(c, 0).unwrap_or(100),
            "Drum" => pos.drums.push(parse_drum(c, &pos.name, unknown)),
            _ => unknown.0.push((
                format!("KitLayout.Position {}", pos.name),
                c.key().to_owned(),
                c.line,
            )),
        }
    }
    pos
}

fn parse_drum(n: &Node, pos_name: &str, unknown: &mut Unknowns) -> LayoutDrum {
    let mut drum = LayoutDrum {
        id: n.arg(0).unwrap_or_default().to_owned(),
        alt: int_arg(n, 1).unwrap_or(0),
        background: None,
        stand: None,
        animations: Vec::new(),
        state_animation: None,
        background_z: None,
        stand_z: None,
        stand_coords: None,
        animation_coords: [0, 0],
        state_anim_coords: [0, 0],
        prop_butt_coords: [0, 0],
        animation_speed: [0, 1],
        edge_detection: EdgeDetection::default(),
        crop_small_image: None,
        arts: Vec::new(),
    };
    for c in n.children() {
        match c.key() {
            "Background" => drum.background = non_empty_arg(c),
            "Stand" => drum.stand = non_empty_arg(c),
            "Animation" => {
                if let Some(a) = non_empty_arg(c) {
                    drum.animations.push(a);
                }
            }
            "StateAnimation" => drum.state_animation = non_empty_arg(c),
            "SelectionAnimation" | "AnimationHilite" => {}
            "BackgroundZ" => drum.background_z = int_arg(c, 0),
            "StandZ" => drum.stand_z = int_arg(c, 0),
            "StandCoords" => drum.stand_coords = Some(pair_i32(c)),
            "AnimationCoords" => drum.animation_coords = pair_i32(c),
            "StateAnimCoords" => drum.state_anim_coords = pair_i32(c),
            "PropButtCoords" => drum.prop_butt_coords = pair_i32(c),
            "AnimationSpeed" => drum.animation_speed = pair_i32(c),
            "EdgeDetection" => {
                let threshold = int_arg(c, 0)
                    .unwrap_or(i32::from(DEFAULT_EDGE_THRESHOLD))
                    .clamp(0, 255) as u8;
                let step = int_arg(c, 1)
                    .unwrap_or(i32::from(DEFAULT_EDGE_STEP))
                    .clamp(0, 255) as u8;
                drum.edge_detection = EdgeDetection { threshold, step };
            }
            "CropSmallImage" => {
                let x0 = int_arg(c, 0).unwrap_or(0);
                let y0 = int_arg(c, 1).unwrap_or(0);
                let x1 = int_arg(c, 2).unwrap_or(0);
                let y1 = int_arg(c, 3).unwrap_or(0);
                drum.crop_small_image = Some([x0.min(x1), y0.min(y1), x0.max(x1), y0.max(y1)]);
            }
            "Art" => drum.arts.push(parse_art(c, pos_name, &drum.id, unknown)),
            _ => unknown.0.push((
                format!("KitLayout.Position {pos_name}.Drum {}", drum.id),
                c.key().to_owned(),
                c.line,
            )),
        }
    }
    drum
}

fn parse_art(n: &Node, pos_name: &str, drum_id: &str, unknown: &mut Unknowns) -> LayoutArt {
    let mut art = LayoutArt {
        pad: n.arg(0).unwrap_or_default().to_owned(),
        ..LayoutArt::default()
    };
    for c in n.children() {
        match c.key() {
            "Hilite" => {
                // Some entries write `Hilite 0` / `Hilite 1` / `Hilite ""` instead of a PNG stem.
                art.hilite = non_empty_arg(c).filter(|s| s != "0" && s != "1");
            }
            "GenerateHilite" => art.generate_hilite = int_arg(c, 0).unwrap_or(0) != 0,
            "GenerateHiliteValue" => art.generate_hilite_value = int_arg(c, 0).unwrap_or(40),
            "HiliteCoords" => art.hilite_coords = pair_i32(c),
            "HitAreaCoords" => art.hit_area_coords = pair_i32(c),
            "Velocity" => art.velocity = c.num(0).unwrap_or(1.0) as f32,
            _ => unknown.0.push((
                format!(
                    "KitLayout.Position {pos_name}.Drum {drum_id}.Art {}",
                    art.pad
                ),
                c.key().to_owned(),
                c.line,
            )),
        }
    }
    art
}

/// Index of all PNG files under a library's `GraphicsV3` folder, for O(1)
/// case-insensitive stem and angle-suffix resolution.
#[derive(Clone, Debug, Default)]
pub struct GraphicsIndex {
    /// Relative folder name under the library (`"GraphicsV3"`).
    prefix: String,
    /// Lowercased relative stem (without `.png`, forward slashes) -> library-relative path.
    by_rel: HashMap<String, String>,
    /// Lowercased basename (without `.png`) -> library-relative paths (sorted).
    by_base: HashMap<String, Vec<String>>,
}

const GRAPHICS_FOLDERS: [&str; 3] = ["GraphicsV3", "GraphicsV2", "Graphics"];

impl GraphicsIndex {
    /// Scans `<lib_dir>/{GraphicsV3,GraphicsV2,Graphics}` (directory or packed
    /// `ttfs` archive) for PNG files.
    #[must_use]
    pub fn scan(lib_dir: &Path) -> Option<Self> {
        for folder in GRAPHICS_FOLDERS {
            let candidate = lib_dir.join(folder);
            if candidate.is_dir() {
                return Some(Self::scan_dir(folder, &candidate));
            }
            if candidate.is_file()
                && let Some(idx) = Self::scan_ttfs(folder, &candidate)
            {
                return Some(idx);
            }
        }
        None
    }

    fn scan_dir(prefix: &str, root: &Path) -> Self {
        let mut index = Self {
            prefix: prefix.to_owned(),
            by_rel: HashMap::new(),
            by_base: HashMap::new(),
        };
        let mut stack = vec![root.to_path_buf()];
        while let Some(dir) = stack.pop() {
            let Ok(entries) = std::fs::read_dir(&dir) else {
                continue;
            };
            let mut paths: Vec<PathBuf> = entries.flatten().map(|e| e.path()).collect();
            paths.sort();
            for p in paths {
                if p.is_dir() {
                    stack.push(p);
                } else if p
                    .extension()
                    .and_then(|e| e.to_str())
                    .is_some_and(|e| e.eq_ignore_ascii_case("png"))
                    && let Ok(rel) = p.strip_prefix(root)
                {
                    let rel_str = rel.to_string_lossy().replace('\\', "/");
                    index.insert_entry(&rel_str);
                }
            }
        }
        index
    }

    fn scan_ttfs(prefix: &str, archive: &Path) -> Option<Self> {
        let f = File::open(archive).ok()?;
        let len = f.metadata().ok()?.len();
        let members = ttfs::index(&f, len).ok()?;
        let mut index = Self {
            prefix: prefix.to_owned(),
            by_rel: HashMap::new(),
            by_base: HashMap::new(),
        };
        for m in members {
            let norm = m.path.replace('\\', "/");
            if norm
                .rsplit('.')
                .next()
                .is_some_and(|ext| ext.eq_ignore_ascii_case("png"))
            {
                index.insert_entry(&norm);
            }
        }
        (!index.by_rel.is_empty()).then_some(index)
    }

    fn insert_entry(&mut self, rel_str: &str) {
        let stem = rel_str
            .strip_suffix(".png")
            .or_else(|| rel_str.strip_suffix(".PNG"))
            .unwrap_or(rel_str);
        let lib_rel = format!("{}/{rel_str}", self.prefix);
        let key = stem.to_ascii_lowercase();
        self.by_rel.insert(key.clone(), lib_rel.clone());
        if let Some(base) = key.rsplit('/').next() {
            self.by_base
                .entry(base.to_owned())
                .or_default()
                .push(lib_rel);
        }
    }

    /// Builds an index directly from a list of library-relative PNG paths
    /// (for synthetic tests without touching disk).
    #[must_use]
    pub fn from_paths<'a>(prefix: &str, paths: impl IntoIterator<Item = &'a str>) -> Self {
        let mut index = Self {
            prefix: prefix.to_owned(),
            by_rel: HashMap::new(),
            by_base: HashMap::new(),
        };
        let pfx = format!("{prefix}/");
        for p in paths {
            let norm = p.replace('\\', "/");
            let rel = norm.strip_prefix(&pfx).unwrap_or(&norm);
            let stem = rel
                .strip_suffix(".png")
                .or_else(|| rel.strip_suffix(".PNG"))
                .unwrap_or(rel);
            let key = stem.to_ascii_lowercase();
            index.by_rel.insert(key.clone(), norm.clone());
            if let Some(base) = key.rsplit('/').next() {
                index.by_base.entry(base.to_owned()).or_default().push(norm);
            }
        }
        index
    }

    /// Resolves `Background.png` if present.
    #[must_use]
    pub fn background(&self) -> Option<&str> {
        self.by_rel.get("background").map(String::as_str)
    }

    /// Resolves a `KitLayout` picture name (`"1822GMS-Clear_Background"`,
    /// `"Sabian/CrashM_Animation"`, `"SnareStand"`) for `angle` (`1..=3`)
    /// and optional category subfolder hint (`"Kick"`, `"Snare"`, `"Cymbal"`, …).
    #[must_use]
    pub fn resolve(&self, name: &str, angle: u8, hint: Option<&str>) -> Option<&str> {
        let clean = name.trim().replace('\\', "/");
        if clean.is_empty() {
            return None;
        }
        let suffixes: &[&str] = match angle {
            1 => &["_L45", "_L", "", "_C"],
            3 => &["_R45", "_R", "", "_C"],
            _ => &["_C", "_C45", ""],
        };
        let hint_lower = hint.map(str::to_ascii_lowercase);
        for sfx in suffixes {
            let cand = format!("{clean}{sfx}").to_ascii_lowercase();
            if let Some(p) = self.by_rel.get(&cand) {
                return Some(p.as_str());
            }
            if let Some(h) = &hint_lower {
                let hinted = format!("{h}/{cand}");
                if let Some(p) = self.by_rel.get(&hinted) {
                    return Some(p.as_str());
                }
            }
            if cand.contains('/') {
                let tail = format!("/{cand}");
                if let Some((_, p)) = self.by_rel.iter().find(|(k, _)| k.ends_with(&tail)) {
                    return Some(p.as_str());
                }
            } else if let Some(matches) = self.by_base.get(&cand) {
                if let Some(h) = &hint_lower {
                    let needle = format!("/{h}/");
                    if let Some(p) = matches
                        .iter()
                        .find(|p| p.to_ascii_lowercase().contains(&needle))
                    {
                        return Some(p.as_str());
                    }
                }
                if let Some(p) = matches.first() {
                    return Some(p.as_str());
                }
            }
        }
        None
    }

    /// Resolves a stand picture for `name` at `angle`, falling back to
    /// position-named stands (`<pos_name>-Stativ`, `<pos_name>Stand`) when an
    /// authored stand stem is absent from disk (e.g. `SL-Avatar` Cowbell's
    /// `PercussionStand_C` -> `Stand/Cowbell-Stativ.png`).
    #[must_use]
    pub fn resolve_stand(&self, name: &str, angle: u8, pos_name: &str) -> Option<&str> {
        if let Some(hit) = self.resolve(name, angle, Some("Stand")) {
            return Some(hit);
        }
        let pos = pos_name.trim();
        if name.trim().is_empty() || pos.is_empty() {
            return None;
        }
        for fallback in [format!("{pos}-Stativ"), format!("{pos}Stand")] {
            if let Some(hit) = self.resolve(&fallback, angle, Some("Stand")) {
                return Some(hit);
            }
        }
        None
    }
}

type TtfsEntryMap = HashMap<String, (u64, u64)>;

struct CachedTtfsIndex {
    stamp: (Option<SystemTime>, u64),
    entries: Arc<TtfsEntryMap>,
}

static TTFS_INDEX_CACHE: LazyLock<Mutex<HashMap<PathBuf, CachedTtfsIndex>>> =
    LazyLock::new(Mutex::default);

fn cached_ttfs_index(archive: &Path) -> Option<Arc<TtfsEntryMap>> {
    let meta = std::fs::metadata(archive).ok()?;
    if !meta.is_file() {
        return None;
    }
    let stamp = (meta.modified().ok(), meta.len());
    {
        let guard = TTFS_INDEX_CACHE
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        if let Some(hit) = guard.get(archive)
            && hit.stamp == stamp
        {
            return Some(Arc::clone(&hit.entries));
        }
    }
    let f = File::open(archive).ok()?;
    let members = ttfs::index(&f, stamp.1).ok()?;
    let mut map = HashMap::with_capacity(members.len());
    for m in members {
        let key = m.path.replace('\\', "/").to_ascii_lowercase();
        map.insert(key, (m.offset, m.size));
    }
    let entries = Arc::new(map);
    let mut guard = TTFS_INDEX_CACHE
        .lock()
        .unwrap_or_else(PoisonError::into_inner);
    if guard.len() >= 16 {
        guard.clear();
    }
    guard.insert(
        archive.to_path_buf(),
        CachedTtfsIndex {
            stamp,
            entries: Arc::clone(&entries),
        },
    );
    Some(entries)
}

/// Reads and parses `<lib_dir>/{GraphicsV3,GraphicsV2,Graphics}/KitLayout`
/// (loose directory file or packed inside a `ttfs` graphics archive).
#[must_use]
pub fn read_layout(lib_dir: &Path) -> Option<KitLayout> {
    for folder in GRAPHICS_FOLDERS {
        let loose = lib_dir.join(folder).join("KitLayout");
        if loose.is_file()
            && let Ok(bytes) = std::fs::read(loose)
            && let Ok(layout) = parse_bytes(&bytes)
        {
            return Some(layout);
        }
        if let Some(bytes) = read_ttfs_slice(&lib_dir.join(folder), "KitLayout", None)
            && let Ok(layout) = parse_bytes(&bytes)
        {
            return Some(layout);
        }
    }
    None
}

/// Reads bytes of a library-relative graphics asset (`"GraphicsV3/..."`, etc.),
/// supporting both unpacked files and packed `ttfs` graphics archives.
#[must_use]
pub fn read_asset_bytes(lib_dir: &Path, lib_rel: &str) -> Option<Vec<u8>> {
    let direct = lib_dir.join(lib_rel);
    if direct.is_file() {
        return std::fs::read(direct).ok();
    }
    let norm = lib_rel.replace('\\', "/");
    let (folder, inner) = norm.split_once('/')?;
    read_ttfs_slice(&lib_dir.join(folder), inner, None)
}

/// Reads at most `max_bytes` from the start of a library-relative graphics
/// asset (loose file or packed `ttfs` archive) without reading the full file.
#[must_use]
pub fn read_asset_prefix(lib_dir: &Path, lib_rel: &str, max_bytes: usize) -> Option<Vec<u8>> {
    let direct = lib_dir.join(lib_rel);
    if direct.is_file() {
        let f = File::open(direct).ok()?;
        let mut buf = Vec::with_capacity(max_bytes.min(4096));
        f.take(max_bytes as u64).read_to_end(&mut buf).ok()?;
        return Some(buf);
    }
    let norm = lib_rel.replace('\\', "/");
    let (folder, inner) = norm.split_once('/')?;
    read_ttfs_slice(&lib_dir.join(folder), inner, Some(max_bytes))
}

fn read_ttfs_slice(archive: &Path, member_path: &str, limit: Option<usize>) -> Option<Vec<u8>> {
    let entries = cached_ttfs_index(archive)?;
    let key = member_path.replace('\\', "/").to_ascii_lowercase();
    let &(offset, raw_size) = entries.get(&key)?;
    let full = usize::try_from(raw_size).ok()?;
    let size = limit.map_or(full, |max| full.min(max));
    let f = File::open(archive).ok()?;
    let mut buf = vec![0u8; size];
    f.read_exact_at(offset, &mut buf).ok()?;
    Some(buf)
}

/// Number of vertical frames in an animation strip PNG.
///
/// Static backgrounds/stands return `1`. For vertical animation strips
/// (`height > width * 2`), checks the position type's standard frame count
/// first (`Cymbal`: 21, `Hihat`: 9, `Kick`: 10), then falls back to the
/// divisor whose frame aspect ratio is closest to a drum/cymbal frame.
#[must_use]
pub fn animation_frames(kind: &str, width: u32, height: u32) -> u32 {
    if width == 0 || height <= width.saturating_mul(2) {
        return 1;
    }
    let preferred: &[u32] = match kind.to_ascii_lowercase().as_str() {
        "cymbal" => &[21],
        "hihat" => &[9, 5],
        "kick" => &[10],
        _ => &[21, 10, 9],
    };
    for &n in preferred {
        if n > 1 && height.is_multiple_of(n) {
            return n;
        }
    }
    let mut best = (f64::INFINITY, 1u32);
    for n in 2..=32u32 {
        if !height.is_multiple_of(n) {
            continue;
        }
        let fh = f64::from(height / n);
        let aspect = f64::from(width) / fh;
        let err = (aspect - 1.5).abs();
        if err < best.0 {
            best = (err, n);
        }
    }
    best.1
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_kit_layout_defaults_and_sorted_crop() {
        let src = r#"
Position "Snare" 1 {
    Type Snare
    Coords -105 18
    StandCoords 0 -40
    Angle 3
    BackgroundZ 150
    StandZ 140
    Drum 14LBB1 0 {
        Background "BlackBeauty-bg"
        Stand "SnareStand"
        CropSmallImage 250 135 65 0
        Art snareR {
            Hilite "highlight-black"
            GenerateHilite 0
            GenerateHiliteValue 40
            HiliteCoords 115 10
            HitAreaCoords 0 0
            Velocity 1
        }
    }
    Drum None -1 {
        Background "Snare-Unloaded"
        EdgeDetection 120 8
    }
}
EZXId SL-TEST
"#;
        let layout = parse(src).unwrap();
        assert!(layout.unknown.0.is_empty(), "{:?}", layout.unknown);
        assert_eq!(layout.ezx_id.as_deref(), Some("SL-TEST"));
        assert_eq!(layout.positions.len(), 1);
        let snare = &layout.positions[0];
        assert_eq!(snare.name, "Snare");
        assert_eq!(snare.coords, [-105, 18]);
        assert_eq!(snare.stand_coords, [0, -40]);
        assert_eq!(snare.angle, 3);
        let d = snare.drum("14lbb1").unwrap();
        assert_eq!(d.edge_detection, EdgeDetection::default());
        assert_eq!(d.crop_small_image, Some([65, 0, 250, 135]));
        assert_eq!(d.arts[0].pad, "snareR");
        assert_eq!(d.arts[0].hilite.as_deref(), Some("highlight-black"));
        assert_eq!(d.arts[0].hilite_coords, [115, 10]);
        let empty = snare.drum("None").unwrap();
        assert!(empty.is_empty());
        assert_eq!(
            empty.edge_detection,
            EdgeDetection {
                threshold: 120,
                step: 8
            }
        );
    }

    #[test]
    fn angle_resolution_picks_matching_perspective_suffix() {
        let index = GraphicsIndex::from_paths(
            "GraphicsV3",
            [
                "GraphicsV3/Background.png",
                "GraphicsV3/Cymbal/Sabian/CrashM_Animation_L45.png",
                "GraphicsV3/Cymbal/Sabian/CrashM_Animation_C.png",
                "GraphicsV3/Cymbal/Sabian/CrashM_Animation_R45.png",
                "GraphicsV3/Kick/1822GMS-Clear_Background_L.png",
                "GraphicsV3/Kick/1822GMS-Clear_Background_C.png",
                "GraphicsV3/Kick/1822GMS-Clear_Background_R.png",
                "GraphicsV3/Snare/BlackBeauty-bg.png",
            ],
        );
        assert_eq!(index.background(), Some("GraphicsV3/Background.png"));
        assert_eq!(
            index.resolve("Sabian/CrashM_Animation", 1, Some("Cymbal")),
            Some("GraphicsV3/Cymbal/Sabian/CrashM_Animation_L45.png")
        );
        assert_eq!(
            index.resolve("Sabian/CrashM_Animation", 2, Some("Cymbal")),
            Some("GraphicsV3/Cymbal/Sabian/CrashM_Animation_C.png")
        );
        assert_eq!(
            index.resolve("Sabian/CrashM_Animation", 3, Some("Cymbal")),
            Some("GraphicsV3/Cymbal/Sabian/CrashM_Animation_R45.png")
        );
        assert_eq!(
            index.resolve("1822GMS-Clear_Background", 3, Some("Kick")),
            Some("GraphicsV3/Kick/1822GMS-Clear_Background_R.png")
        );
        assert_eq!(
            index.resolve("BlackBeauty-bg", 3, Some("Snare")),
            Some("GraphicsV3/Snare/BlackBeauty-bg.png")
        );
    }

    #[test]
    fn stand_fallback_resolves_missing_percussion_stand_without_hijacking_valid_stands() {
        let index = GraphicsIndex::from_paths(
            "GraphicsV3",
            [
                "GraphicsV3/Stand/SnareStand.png",
                "GraphicsV3/Stand/Cowbell-Stativ.png",
                "GraphicsV3/Stand/Cowbell-Stativ_L.png",
            ],
        );
        // Exact match wins untouched.
        assert_eq!(
            index.resolve_stand("SnareStand", 3, "Snare"),
            Some("GraphicsV3/Stand/SnareStand.png")
        );
        // Missing `PercussionStand_C` falls back to `Cowbell-Stativ.png` for Cowbell.
        assert_eq!(
            index.resolve_stand("PercussionStand_C", 2, "Cowbell"),
            Some("GraphicsV3/Stand/Cowbell-Stativ.png")
        );
        // Empty stand name never invents a stand.
        assert_eq!(index.resolve_stand("", 2, "Cowbell"), None);
    }

    #[test]
    fn packed_ttfs_graphics_read_prefix_and_full_bytes_via_cached_index() {
        let mut png = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR".to_vec();
        png.extend(488u32.to_be_bytes());
        png.extend(402u32.to_be_bytes());
        png.extend([8, 6, 0, 0, 0]);
        png.extend(vec![0xAA; 128]);
        let members: [(&str, &[u8]); 2] = [
            ("KitLayout", b"EZXId SL-TTFS-TEST\n"),
            ("Kick/1822GMS_R.png", &png),
        ];
        let dir = std::env::temp_dir().join(format!("kontra-layout-ttfs-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("GraphicsV3"), ttfs::write(&members)).unwrap();

        let gfx = GraphicsIndex::scan(&dir).expect("packed GraphicsV3 scans");
        assert_eq!(
            gfx.resolve("1822GMS", 3, Some("Kick")),
            Some("GraphicsV3/Kick/1822GMS_R.png")
        );
        assert_eq!(
            read_layout(&dir).and_then(|l| l.ezx_id),
            Some("SL-TTFS-TEST".to_owned())
        );
        let prefix = read_asset_prefix(&dir, "GraphicsV3/Kick/1822GMS_R.png", 24).unwrap();
        assert_eq!(prefix.len(), 24);
        assert_eq!(&prefix[..24], &png[..24]);
        let full = read_asset_bytes(&dir, "GraphicsV3/Kick/1822GMS_R.png").unwrap();
        assert_eq!(full, png);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn parses_real_avatar_kit_layout_when_installed() {
        let Some(dir) = crate::format::installed_library("SL-Avatar") else {
            // silent-skip-ok: installed SL-Avatar SDX library is not in CI
            return;
        };
        let dir = dir.as_path();
        let layout = read_layout(dir).expect("Avatar KitLayout parses");
        assert!(layout.unknown.0.is_empty(), "{:?}", layout.unknown);
        assert!(!layout.positions.is_empty());
        let gfx = GraphicsIndex::scan(dir).expect("GraphicsV3 exists");
        assert!(gfx.background().is_some());
        for pos in &layout.positions {
            assert!((1..=3).contains(&pos.angle), "{} angle", pos.name);
            let loaded_drums: Vec<_> = pos.drums.iter().filter(|d| !d.is_empty()).collect();
            assert!(!loaded_drums.is_empty(), "{} has no drums", pos.name);
            for d in loaded_drums {
                let pic = d
                    .background
                    .as_deref()
                    .or_else(|| d.animations.first().map(String::as_str));
                if let Some(stem) = pic {
                    assert!(
                        gfx.resolve(stem, pos.angle, Some(&pos.kind)).is_some(),
                        "{} {} missing picture {stem} (angle {})",
                        pos.name,
                        d.id,
                        pos.angle
                    );
                }
            }
        }
    }
}
