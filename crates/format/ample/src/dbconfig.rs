//! Parsers for `*_DBConfig.cf` XML mapping files, `attack-*.dat`
//! transient offset tables, and `Tune_Default.<DBName>` per-sample pitch tables.

use std::collections::HashMap;
use std::fmt;
use std::path::{Path, PathBuf};

use crate::juce_b64;

/// Parsed contents of a single `*_DBConfig.cf` file.
#[derive(Clone, Debug, PartialEq)]
pub struct DbConfig {
    pub db_name: String,
    pub samples: Vec<SampleRecord>,
    pub groups: Vec<GroupRecord>,
    pub cycles: Vec<CycleRecord>,
    pub compact_files: Vec<String>,
}

/// One `<sample .../>` entry from `<SampleConfigs>`.
#[derive(Clone, Debug, PartialEq)]
pub struct SampleRecord {
    pub sample_id: u32,
    pub group_name: String,
    pub root_note: u8,
    pub note_range_left: u8,
    pub note_range_right: u8,
    pub vel_bottom: u8,
    pub vel_top: u8,
    pub vel_layer: u8,
    pub start_sample_pos: u64,
    pub end_sample_pos: u64,
    pub use_loop: bool,
    pub loop_start_pos: u64,
    pub loop_end_pos: u64,
    pub cue_start_pos: u64,
    pub tune: f64,
    pub gain: f32,
    pub use_cue: bool,
    pub cue_offset: u64,
    pub cue_num_frames: u64,
    pub cycle_group_id: u32,
    pub cycle: u32,
    pub doubling_enabled: bool,
    pub tuning_enabled: bool,
    pub compact_file_name: String,
    pub offset: u64,
}

/// One `<group .../>` entry from `<GroupConfigs>`.
#[derive(Clone, Debug, PartialEq)]
pub struct GroupRecord {
    pub group_id: u32,
    pub name: String,
    pub attack: f32,
    pub decay: f32,
    pub sustain_db: f32,
    pub release: f32,
}

/// One `<cycle .../>` entry from `<CycleConfigs>`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CycleRecord {
    pub cycle_group_id: u32,
    pub num_cycles: u32,
    pub owner_group_id: u32,
    pub root_note: u8,
    pub note_range_left: u8,
    pub note_range_right: u8,
    pub vel_bottom: u8,
    pub vel_top: u8,
    pub vel_layer: u8,
}

/// Lookup key `(group_name, root_note, vel_layer_0based, cycle_1based)` into `attack-*.dat`.
pub type AttackKey = (String, u8, u8, u32);

/// Parsed `attack-<DBName>.dat` mapping `(group_name, root_note, vel_layer_0based, cycle)` -> frame.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AttackMap {
    pub entries: HashMap<AttackKey, u64>,
}

impl AttackMap {
    /// Parses plain-text `attack-*.dat` lines `<Group>-<Note>-<VelLayer1>-<Cycle>|<Frame>`.
    #[must_use]
    pub fn parse_text(text: &str) -> Self {
        let mut entries = HashMap::new();
        for raw_line in text.lines() {
            let line = raw_line.trim();
            if line.is_empty() {
                continue;
            }
            let Some((lhs, rhs)) = line.split_once('|') else {
                continue;
            };
            let Ok(frame) = rhs.trim().parse::<u64>() else {
                continue;
            };
            let mut parts = lhs.rsplitn(4, '-');
            let (Some(cyc_s), Some(vl_s), Some(note_s), Some(group)) =
                (parts.next(), parts.next(), parts.next(), parts.next())
            else {
                continue;
            };
            let (Ok(cyc), Ok(vl1), Ok(note)) = (
                cyc_s.parse::<u32>(),
                vl_s.parse::<u8>(),
                note_s.parse::<u8>(),
            ) else {
                continue;
            };
            // `attack-*.dat` encodes velocity layer 1-based; `<sample VelLayer>` is 0-based.
            let vl0 = vl1.saturating_sub(1);
            entries.insert((group.to_owned(), note, vl0, cyc), frame);
        }
        Self { entries }
    }

    /// Loads `attack-<db_name>.dat` from `dir` if present; returns empty map if absent.
    #[must_use]
    pub fn load_for_db(dir: &Path, db_name: &str) -> Self {
        let path = dir.join(format!("attack-{db_name}.dat"));
        let Ok(text) = std::fs::read_to_string(path) else {
            return Self::default();
        };
        Self::parse_text(&text)
    }

    /// Returns the transient offset frame for a sample record, if present.
    #[must_use]
    pub fn get(&self, sample: &SampleRecord) -> Option<u64> {
        self.entries
            .get(&(
                sample.group_name.clone(),
                sample.root_note,
                sample.vel_layer,
                sample.cycle,
            ))
            .copied()
    }
}

/// Lookup key `(articulation/group_name, root_note, vel_layer_0based, cycle_0based)`
/// into `Tune_Default.<DBName>`.
pub type TuneKey = (String, u8, u8, u32);

/// Parsed `Tune_Default.<DBName>` per-sample pitch correction table (values in cents).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct TuneMap {
    /// Per-sample pitch correction in cents (`-100..=+100c`).
    pub entries: HashMap<TuneKey, f64>,
}

impl TuneMap {
    /// Parses a `Tune_Default.<DBName>` XML document:
    /// `<Infos><SampleInfo><sample Articulation="Sus1" RootNote="64" VelLayer="0" Cycle="0" Tune="-7" Gain="1"/></SampleInfo></Infos>`.
    #[must_use]
    pub fn parse_xml(xml_text: &str) -> Self {
        let Ok(doc) = roxmltree::Document::parse(xml_text) else {
            return Self::default();
        };
        let mut entries = HashMap::new();
        for node in doc.descendants().filter(|n| n.has_tag_name("sample")) {
            let Some(art) = node.attribute("Articulation") else {
                continue;
            };
            let Some(root_note) = node
                .attribute("RootNote")
                .and_then(|v| v.trim().parse::<i32>().ok())
                .map(|v| v.clamp(0, 127) as u8)
            else {
                continue;
            };
            let vel_layer = node
                .attribute("VelLayer")
                .and_then(|v| v.trim().parse::<u8>().ok())
                .unwrap_or(0);
            let cycle = node
                .attribute("Cycle")
                .and_then(|v| v.trim().parse::<u32>().ok())
                .unwrap_or(0);
            let tune_cents = node
                .attribute("Tune")
                .and_then(|v| v.trim().parse::<f64>().ok())
                .filter(|v| v.is_finite())
                .unwrap_or(0.0);
            entries.insert((art.to_owned(), root_note, vel_layer, cycle), tune_cents);
        }
        Self { entries }
    }

    /// Loads `Tune_Default.<db_name>` from preset sibling `../Tune/`, library directory,
    /// or standard Ample Sound user config folders (`~/Documents/Ample Sound/<PROD>/Tune/`).
    #[must_use]
    pub fn load_for_db(library_dir: &Path, db_name: &str, preset_path: Option<&Path>) -> Self {
        if db_name.is_empty() {
            return Self::default();
        }
        let file_name = format!("Tune_Default.{db_name}");
        let mut candidates = Vec::<PathBuf>::new();

        // 1. Sibling `../Tune/Tune_Default.<DBName>` when loaded from a preset inside `Presets*/`.
        if let Some(pp) = preset_path
            && let Some(prod_dir) = pp.parent().and_then(Path::parent)
        {
            candidates.push(prod_dir.join("Tune").join(&file_name));
        }

        // 2. Inside or alongside the sample library directory itself.
        candidates.push(library_dir.join(&file_name));
        candidates.push(library_dir.join("Tune").join(&file_name));
        if let Some(parent) = library_dir.parent() {
            candidates.push(parent.join("Tune").join(&file_name));
        }

        // 3. Standard Ample Sound user documents directory (`~/Documents/Ample Sound/<PROD>/Tune/`).
        if let Some(home) = std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE")) {
            let ample_docs = PathBuf::from(home).join("Documents").join("Ample Sound");
            if let Some(dir_name) = library_dir.file_name().and_then(|n| n.to_str()) {
                let prod = dir_name
                    .strip_suffix("_Library")
                    .or_else(|| dir_name.strip_suffix("_library"))
                    .unwrap_or(dir_name);
                if !prod.is_empty() {
                    candidates.push(ample_docs.join(prod).join("Tune").join(&file_name));
                }
            }
            // Fallback scan of `~/Documents/Ample Sound/*/Tune/Tune_Default.<DBName>`.
            if let Ok(entries) = std::fs::read_dir(&ample_docs) {
                for entry in entries.flatten() {
                    let p = entry.path().join("Tune").join(&file_name);
                    if p.is_file() {
                        candidates.push(p);
                    }
                }
            }
        }

        for path in candidates {
            if let Ok(text) = std::fs::read_to_string(&path) {
                let parsed = Self::parse_xml(&text);
                if !parsed.entries.is_empty() {
                    return parsed;
                }
            }
        }
        Self::default()
    }

    /// Returns the per-sample pitch correction in **cents** for `sample`, if present.
    ///
    /// `Tune_Default.*` encodes `Cycle` 0-based (`0, 1, 2, ...`), whereas
    /// `*_DBConfig.cf` encodes `<sample Cycle="...">` 1-based (`1, 2, 3, ...`).
    #[must_use]
    pub fn get_cents(&self, sample: &SampleRecord) -> Option<f64> {
        let cyc0 = sample.cycle.saturating_sub(1);
        self.entries
            .get(&(
                sample.group_name.clone(),
                sample.root_note,
                sample.vel_layer,
                cyc0,
            ))
            .copied()
    }

    /// Number of loaded per-sample tuning entries.
    #[must_use]
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// Returns `true` when no tuning entries were loaded.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }
}

/// Errors returned while decoding or parsing a `*_DBConfig.cf` file.
#[derive(Debug)]
pub enum ParseError {
    Io(std::io::Error),
    Base64(juce_b64::DecodeError),
    Utf8(std::str::Utf8Error),
    Xml(roxmltree::Error),
    MissingRoot,
}

impl fmt::Display for ParseError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(err) => write!(f, "I/O error: {err}"),
            Self::Base64(err) => write!(f, "JUCE base64 decode error: {err}"),
            Self::Utf8(err) => write!(f, "UTF-8 error: {err}"),
            Self::Xml(err) => write!(f, "XML parse error: {err}"),
            Self::MissingRoot => f.write_str("missing `<DBConfigs>` root element"),
        }
    }
}

impl std::error::Error for ParseError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Io(err) => Some(err),
            Self::Base64(err) => Some(err),
            Self::Utf8(err) => Some(err),
            Self::Xml(err) => Some(err),
            Self::MissingRoot => None,
        }
    }
}

impl From<std::io::Error> for ParseError {
    fn from(err: std::io::Error) -> Self {
        Self::Io(err)
    }
}

impl From<juce_b64::DecodeError> for ParseError {
    fn from(err: juce_b64::DecodeError) -> Self {
        Self::Base64(err)
    }
}

impl From<std::str::Utf8Error> for ParseError {
    fn from(err: std::str::Utf8Error) -> Self {
        Self::Utf8(err)
    }
}

impl From<roxmltree::Error> for ParseError {
    fn from(err: roxmltree::Error) -> Self {
        Self::Xml(err)
    }
}

/// Decodes (if JUCE-base64 wrapped) and parses a `*_DBConfig.cf` file from disk.
///
/// # Errors
/// Returns [`ParseError`] if the file cannot be read, decoded, or parsed as `<DBConfigs>` XML.
pub fn load_file(path: &Path) -> Result<DbConfig, ParseError> {
    let raw = std::fs::read(path)?;
    parse_bytes(&raw)
}

/// Parses raw `*_DBConfig.cf` bytes (either JUCE-base64 encoded or raw UTF-8 XML).
///
/// # Errors
/// Returns [`ParseError`] if decoding or XML parsing fails.
pub fn parse_bytes(raw: &[u8]) -> Result<DbConfig, ParseError> {
    let decoded;
    let xml_bytes = if raw.lstrip_xml_bom().starts_with(b"<") {
        raw
    } else {
        decoded = juce_b64::decode(raw)?;
        decoded.as_slice()
    };
    let xml_text = std::str::from_utf8(xml_bytes)?;
    parse_xml(xml_text)
}

trait StripBom {
    fn lstrip_xml_bom(&self) -> &[u8];
}

impl StripBom for [u8] {
    fn lstrip_xml_bom(&self) -> &[u8] {
        let mut s = self;
        if let Some(rest) = s.strip_prefix(&[0xEF, 0xBB, 0xBF]) {
            s = rest;
        }
        while let Some((&first, rest)) = s.split_first() {
            if first.is_ascii_whitespace() {
                s = rest;
            } else {
                break;
            }
        }
        s
    }
}

/// Parses decoded `<DBConfigs>` XML text into [`DbConfig`].
///
/// # Errors
/// Returns [`ParseError`] if XML parsing fails or `<DBConfigs>` is absent.
pub fn parse_xml(xml_text: &str) -> Result<DbConfig, ParseError> {
    let doc = roxmltree::Document::parse(xml_text)?;
    let root = doc.root_element();
    if !root.has_tag_name("DBConfigs") {
        return Err(ParseError::MissingRoot);
    }

    let db_name = root.attribute("DBName").unwrap_or_default().to_owned();
    let mut samples = Vec::new();
    let mut groups = Vec::new();
    let mut cycles = Vec::new();
    let mut compact_files = Vec::new();

    for section in root.children().filter(roxmltree::Node::is_element) {
        match section.tag_name().name() {
            "SampleConfigs" => {
                for node in section.children().filter(|n| n.has_tag_name("sample")) {
                    samples.push(parse_sample(node));
                }
            }
            "GroupConfigs" => {
                for node in section.children().filter(|n| n.has_tag_name("group")) {
                    groups.push(parse_group(node));
                }
            }
            "CycleConfigs" => {
                for node in section.children().filter(|n| n.has_tag_name("cycle")) {
                    cycles.push(parse_cycle(node));
                }
            }
            "CompactConfigs" => {
                let mut numbered: Vec<(usize, String)> = section
                    .attributes()
                    .filter_map(|attr| {
                        let idx = attr
                            .name()
                            .strip_prefix("CompactFileName")?
                            .parse::<usize>()
                            .ok()?;
                        Some((idx, attr.value().to_owned()))
                    })
                    .collect();
                numbered.sort_by_key(|(idx, _)| *idx);
                compact_files = numbered.into_iter().map(|(_, name)| name).collect();
            }
            _ => {}
        }
    }

    Ok(DbConfig {
        db_name,
        samples,
        groups,
        cycles,
        compact_files,
    })
}

fn attr_u32(node: roxmltree::Node<'_, '_>, name: &str, default: u32) -> u32 {
    node.attribute(name)
        .and_then(|v| v.parse::<u32>().ok())
        .unwrap_or(default)
}

fn attr_u64(node: roxmltree::Node<'_, '_>, name: &str, default: u64) -> u64 {
    node.attribute(name)
        .and_then(|v| v.parse::<u64>().ok())
        .unwrap_or(default)
}

fn attr_u8(node: roxmltree::Node<'_, '_>, name: &str, default: u8) -> u8 {
    node.attribute(name)
        .and_then(|v| v.parse::<i32>().ok())
        .map_or(default, |v| v.clamp(0, 127) as u8)
}

fn attr_f32(node: roxmltree::Node<'_, '_>, name: &str, default: f32) -> f32 {
    node.attribute(name)
        .and_then(|v| v.parse::<f32>().ok())
        .filter(|v| v.is_finite())
        .unwrap_or(default)
}

fn attr_f64(node: roxmltree::Node<'_, '_>, name: &str, default: f64) -> f64 {
    node.attribute(name)
        .and_then(|v| v.parse::<f64>().ok())
        .filter(|v| v.is_finite())
        .unwrap_or(default)
}

fn attr_bool(node: roxmltree::Node<'_, '_>, name: &str) -> bool {
    node.attribute(name)
        .is_some_and(|v| v == "1" || v.eq_ignore_ascii_case("true"))
}

fn parse_sample(node: roxmltree::Node<'_, '_>) -> SampleRecord {
    // Vendor schema spells the attribute `IsDounblingEnabled`; accept both spellings.
    let doubling_enabled =
        attr_bool(node, "IsDounblingEnabled") || attr_bool(node, "IsDoublingEnabled");
    SampleRecord {
        sample_id: attr_u32(node, "SampleID", 0),
        group_name: node.attribute("GroupName").unwrap_or_default().to_owned(),
        root_note: attr_u8(node, "RootNote", 0),
        note_range_left: attr_u8(node, "NoteRangeLeft", 0),
        note_range_right: attr_u8(node, "NoteRangeRight", 127),
        vel_bottom: attr_u8(node, "VelBottom", 1).max(1),
        vel_top: attr_u8(node, "VelTop", 127),
        vel_layer: attr_u8(node, "VelLayer", 0),
        start_sample_pos: attr_u64(node, "StartSamplePos", 0),
        end_sample_pos: attr_u64(node, "EndSamplePos", 0),
        use_loop: attr_bool(node, "UseLoop"),
        loop_start_pos: attr_u64(node, "LoopStartPos", 0),
        loop_end_pos: attr_u64(node, "LoopEndPos", 0),
        cue_start_pos: attr_u64(node, "CueStartPos", 0),
        tune: attr_f64(node, "Tune", 0.0),
        gain: attr_f32(node, "Gain", 1.0),
        use_cue: attr_bool(node, "UseCue"),
        cue_offset: attr_u64(node, "CueOffset", 0),
        cue_num_frames: attr_u64(node, "CueNumFrames", 0),
        cycle_group_id: attr_u32(node, "CycleGroupID", 0),
        cycle: attr_u32(node, "Cycle", 1).max(1),
        doubling_enabled,
        tuning_enabled: attr_bool(node, "IsTuningEnabled"),
        compact_file_name: node
            .attribute("CompactFileName")
            .unwrap_or_default()
            .to_owned(),
        offset: attr_u64(node, "Offset", 0),
    }
}

fn parse_group(node: roxmltree::Node<'_, '_>) -> GroupRecord {
    GroupRecord {
        group_id: attr_u32(node, "GroupID", 0),
        name: node.attribute("Name").unwrap_or_default().to_owned(),
        attack: attr_f32(node, "Attack", 0.005),
        decay: attr_f32(node, "Decay", 0.5),
        sustain_db: attr_f32(node, "Sustain", 0.0),
        release: attr_f32(node, "Release", 0.05),
    }
}

fn parse_cycle(node: roxmltree::Node<'_, '_>) -> CycleRecord {
    CycleRecord {
        cycle_group_id: attr_u32(node, "CycleGroupID", 0),
        num_cycles: attr_u32(node, "NumCycles", 1).max(1),
        owner_group_id: attr_u32(node, "OwnerGroupID", 0),
        root_note: attr_u8(node, "RootNote", 0),
        note_range_left: attr_u8(node, "NoteRangeL", 0),
        note_range_right: attr_u8(node, "NoteRangeR", 127),
        vel_bottom: attr_u8(node, "VelBottom", 1).max(1),
        vel_top: attr_u8(node, "VelTop", 127),
        vel_layer: attr_u8(node, "VelLayer", 0),
    }
}
