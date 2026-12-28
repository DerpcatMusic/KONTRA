//! Ample Sound format reader, `.ascf` (`aswv`) streaming decoder, `*_DBConfig.cf`
//! JUCE-Base64 XML parser, `.a*state` preset loader, and guitar/bass instrument
//! translator into [`ir::Instrument`].

pub mod ascf;
pub mod dbconfig;
pub mod guitar;
pub mod juce_b64;
pub mod preset;
pub mod translate;

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Display;
use std::fs;
use std::path::{Path, PathBuf};

use kontra_format::{
    Confidence, EntryRef, Format, FormatError, FormatId, LoadCx, Notes, ProtectionStatus,
    ScanEntry, ScanSink, scan_dir,
};
use kontra_ir as ir;

use crate::ascf::SAMPLE_RATE_HZ;
use crate::dbconfig::{AttackMap, DbConfig, TuneMap};
use crate::preset::Preset;
use crate::translate::{ConfigLayer, TranslateOptions};

/// Ample Sound format implementation for [`kontra_format::Registry`].
#[derive(Clone, Copy, Debug, Default)]
pub struct Ample;

impl Ample {
    /// Registered Ample Sound format identifier.
    pub const ID: FormatId = FormatId::Ample;
}

/// Errors produced when loading an Ample Sound library, DBConfig, `.ascf`, or preset.
#[derive(Debug, thiserror::Error)]
#[error("{}: {what}: {reason}", path.display())]
pub struct Error {
    pub path: PathBuf,
    pub what: &'static str,
    pub reason: String,
}

impl Error {
    fn new(path: &Path, what: &'static str, reason: impl Display) -> Self {
        Self {
            path: path.to_path_buf(),
            what,
            reason: reason.to_string(),
        }
    }

    fn into_format_error(self) -> FormatError {
        FormatError::malformed(&self.path, self.what, self.reason)
    }
}

/// Loads an Ample Sound library directory, `*_DBConfig.cf`, `.ascf` container, or preset.
///
/// # Errors
/// Returns [`Error`] if the path cannot be opened or parsed.
pub fn load(path: &Path) -> Result<ir::Instrument, Error> {
    let mut notes = Notes::default();
    let opts = TranslateOptions::default();
    let mut inst = load_with_notes(path, &[], &opts, &mut notes)?;
    inst.diagnostics.extend(notes.finish());
    Ok(inst)
}

/// Loads all `*_DBConfig.cf` perspectives inside `library_dir` into one [`ir::Instrument`].
///
/// # Errors
/// Returns [`Error`] if no `*_DBConfig.cf` exists or parsing fails.
pub fn load_library(
    library_dir: &Path,
    opts: &TranslateOptions,
    notes: &mut Notes,
) -> Result<ir::Instrument, Error> {
    load_library_for_preset(library_dir, None, opts, notes)
}

fn load_library_for_preset(
    library_dir: &Path,
    preset_path: Option<&Path>,
    opts: &TranslateOptions,
    notes: &mut Notes,
) -> Result<ir::Instrument, Error> {
    let cf_paths =
        discover_dbconfigs(library_dir).map_err(|e| Error::new(library_dir, "scan", e))?;
    if cf_paths.is_empty() {
        return Err(Error::new(
            library_dir,
            "ample library",
            "no `*_DBConfig.cf` found in directory",
        ));
    }
    let mut layers = Vec::with_capacity(cf_paths.len());
    for cf in &cf_paths {
        let cfg = dbconfig::load_file(cf).map_err(|e| Error::new(cf, "dbconfig", e))?;
        let attacks = AttackMap::load_for_db(library_dir, &cfg.db_name);
        let tunes = TuneMap::load_for_db(library_dir, &cfg.db_name, preset_path);
        layers.push(ConfigLayer {
            dir: library_dir.to_path_buf(),
            config: cfg,
            attacks,
            tunes,
        });
    }
    let name = unified_library_name(library_dir, &layers);
    Ok(translate::translate_layers(
        name,
        Some(library_dir.to_path_buf()),
        Some(library_dir.to_path_buf()),
        &layers,
        opts,
        notes,
    ))
}

/// Loads a `*_DBConfig.cf` as a unified instrument.
///
/// When `cf_path` lives inside a multi-perspective library directory (such as
/// `AGM_Library` with `AGMCm + AGMFg + AGMPk + AGMSt` or `AGVC_Library` with
/// `AGVCBg + AGVCNk`), all sibling perspectives are merged into one unified
/// instrument so playing-mode (`fg|pk|st`) switching and dual-pickup blending
/// work out of the box, and common-only `*Cm_DBConfig.cf` files never load as
/// standalone Sustain-less noise instruments.
///
/// # Errors
/// Returns [`Error`] if reading or parsing fails.
pub fn load_dbconfig(
    cf_path: &Path,
    opts: &TranslateOptions,
    notes: &mut Notes,
) -> Result<ir::Instrument, Error> {
    let dir = cf_path.parent().unwrap_or_else(|| Path::new("."));
    let siblings = discover_dbconfigs(dir).unwrap_or_default();

    // Unify multi-perspective directories into one coherent instrument while
    // honoring the clicked file's playing mode or pickup as default.
    if siblings.len() > 1 {
        let mut unified_opts = opts.clone();
        if let Some(name) = cf_path.file_name().and_then(|n| n.to_str()) {
            let lower = name.to_ascii_lowercase();
            if let Some(stem) = lower.strip_suffix("_dbconfig.cf") {
                if unified_opts.play_mode.is_none() {
                    unified_opts.play_mode = ["fg", "pk", "st"]
                        .into_iter()
                        .find(|suffix| stem.ends_with(suffix))
                        .map(str::to_owned);
                }
                if unified_opts.pickup.is_none() {
                    unified_opts.pickup = guitar::pickup(stem).map(str::to_owned);
                }
            }
        }
        let mut inst = load_library(dir, &unified_opts, notes)?;
        inst.source_path = Some(cf_path.to_path_buf());
        return Ok(inst);
    }

    let primary = dbconfig::load_file(cf_path).map_err(|e| Error::new(cf_path, "dbconfig", e))?;
    let primary_name = dir
        .file_name()
        .and_then(|s| s.to_str())
        .and_then(|s| {
            s.strip_suffix("_Library")
                .or_else(|| s.strip_suffix("_library"))
        })
        .filter(|s| !s.is_empty())
        .map_or_else(|| primary.db_name.clone(), str::to_owned);
    let mut layers = Vec::new();

    if let Some(common_cf) = find_disjoint_common_sibling(dir, cf_path, &primary)
        && let Ok(common_cfg) = dbconfig::load_file(&common_cf)
    {
        let common_attacks = AttackMap::load_for_db(dir, &common_cfg.db_name);
        let common_tunes = TuneMap::load_for_db(dir, &common_cfg.db_name, None);
        layers.push(ConfigLayer {
            dir: dir.to_path_buf(),
            config: common_cfg,
            attacks: common_attacks,
            tunes: common_tunes,
        });
    }

    let attacks = AttackMap::load_for_db(dir, &primary.db_name);
    let tunes = TuneMap::load_for_db(dir, &primary.db_name, None);
    layers.push(ConfigLayer {
        dir: dir.to_path_buf(),
        config: primary,
        attacks,
        tunes,
    });

    Ok(translate::translate_layers(
        primary_name,
        Some(cf_path.to_path_buf()),
        Some(dir.to_path_buf()),
        &layers,
        opts,
        notes,
    ))
}

fn load_with_notes(
    path: &Path,
    library_roots: &[PathBuf],
    opts: &TranslateOptions,
    notes: &mut Notes,
) -> Result<ir::Instrument, Error> {
    if path.is_dir() {
        return load_library(path, opts, notes);
    }
    if is_dbconfig_path(path) {
        return load_dbconfig(path, opts, notes);
    }
    if is_ascf_path(path) {
        return load_standalone_ascf(path);
    }
    if is_preset_path(path) {
        return load_preset_with_library(path, library_roots, opts, notes);
    }
    if sniff_dbconfig_head(path) {
        return load_dbconfig(path, opts, notes);
    }
    Err(Error::new(
        path,
        "ample format",
        "unrecognized Ample Sound file type",
    ))
}

fn load_standalone_ascf(path: &Path) -> Result<ir::Instrument, Error> {
    let blocks = ascf::scan_file(path).map_err(|e| Error::new(path, "ascf", e))?;
    let name = path
        .file_stem()
        .map_or_else(String::new, |s| s.to_string_lossy().into_owned());
    let mut inst = ir::Instrument {
        name: name.clone(),
        source_path: Some(path.to_path_buf()),
        library_path: path.parent().map(Path::to_path_buf),
        voices: 64,
        ..ir::Instrument::DEFAULT
    };
    let mut zones = Vec::with_capacity(blocks.len());
    for (idx, block) in blocks.iter().enumerate() {
        let key = u8::try_from(36 + idx).unwrap_or(127).min(127);
        inst.samples.push(ir::Sample {
            name: format!("{name}#{idx}"),
            file: path.to_path_buf(),
            offset: block.offset,
            len: Some(block.total_len()),
            channels: block.channels,
            frames: u64::from(block.frames),
            rate: SAMPLE_RATE_HZ,
            keystream: None,
            raw: None,
        });
        zones.push(ir::Zone {
            id: idx as u32,
            sample: idx,
            keys: key..=key,
            velocities: 1..=127,
            velocity_fade: (0, 0),
            key_fade: (0, 0),
            crossfades: Vec::new(),
            root: key,
            tune: 0.0,
            volume_db: 0.0,
            pan: 0.0,
            start: 0,
            end: u64::from(block.frames),
            start_mod: 0,
            loops: Vec::new(),
            one_shot: false,
            reverse: false,
            mix: Vec::new(),
            slot: 0,
            envelopes: Vec::new(),
        });
    }
    inst.groups.push(ir::Group {
        name,
        zones,
        ..ir::Group::DEFAULT
    });
    Ok(inst)
}

fn load_preset_with_library(
    preset_path: &Path,
    library_roots: &[PathBuf],
    base_opts: &TranslateOptions,
    notes: &mut Notes,
) -> Result<ir::Instrument, Error> {
    let loaded_preset =
        preset::load_file(preset_path).map_err(|e| Error::new(preset_path, "preset", e))?;
    let mut opts = base_opts.clone();
    let preset_name = loaded_preset.name.clone();
    let lib_dir = find_library_for_preset(preset_path, &loaded_preset, library_roots);
    opts.preset = Some(loaded_preset);

    if let Some(lib_dir) = lib_dir {
        let mut inst = load_library_for_preset(&lib_dir, Some(preset_path), &opts, notes)?;
        if !preset_name.is_empty() {
            inst.name = preset_name;
        }
        inst.source_path = Some(preset_path.to_path_buf());
        return Ok(inst);
    }

    let mut inst = ir::Instrument {
        name: preset_name,
        source_path: Some(preset_path.to_path_buf()),
        ..ir::Instrument::DEFAULT
    };
    if let Some(p) = &opts.preset {
        preset::apply_fx(p, &mut inst);
    }
    notes.add(
        ir::Impact::Broken,
        "ample.library_not_found",
        format!(
            "no matching Ample Sound library found for {}",
            preset_path.display()
        ),
    );
    Ok(inst)
}

/// Extracts `<VALUE name="InstDir" val="..."/>` from sibling `../Configs/*_inst.xml`
/// when a preset lives inside `~/Documents/Ample Sound/<Product>/Presets*/`.
fn read_sibling_inst_xml_dir(preset_path: &Path) -> Option<String> {
    let product_dir = preset_path.parent()?.parent()?;
    let configs_dir = product_dir.join("Configs");
    let entries = fs::read_dir(configs_dir).ok()?;
    for entry in entries.flatten() {
        let path = entry.path();
        let is_inst_xml = path
            .file_name()
            .and_then(|n| n.to_str())
            .is_some_and(|n| n.to_ascii_lowercase().ends_with("_inst.xml"));
        if !is_inst_xml {
            continue;
        }
        let Ok(text) = fs::read_to_string(&path) else {
            continue;
        };
        let Ok(doc) = roxmltree::Document::parse(&text) else {
            continue;
        };
        for node in doc.descendants().filter(roxmltree::Node::is_element) {
            let name_match = node
                .attributes()
                .find(|a| a.name().eq_ignore_ascii_case("name"))
                .is_some_and(|a| a.value().eq_ignore_ascii_case("InstDir"));
            if name_match
                && let Some(val) = node
                    .attributes()
                    .find(|a| {
                        a.name().eq_ignore_ascii_case("val")
                            || a.name().eq_ignore_ascii_case("value")
                    })
                    .map(|a| a.value().trim())
                    .filter(|v| !v.is_empty())
            {
                return Some(val.to_owned());
            }
        }
    }
    None
}

/// Extracts the last path component from either a POSIX or Windows path string.
fn trailing_path_component(raw: &str) -> Option<&str> {
    raw.rsplit(['/', '\\']).find(|seg| !seg.is_empty())
}

/// Extracts product prefix from a `.a*state` extension (e.g. `.agmstate` -> `"agm"`).
fn product_from_state_ext(path: &Path) -> Option<String> {
    let ext = path.extension()?.to_str()?.to_ascii_lowercase();
    let stem = ext.strip_suffix("state")?;
    (stem.starts_with('a') && stem.len() >= 2).then(|| stem.to_owned())
}

/// Maps a Windows/Wine path (e.g. `Z:\mnt\Libraries\Ample\AGM_Library`
/// or `D:\Libraries\Ample\AGVC_Library`) into candidate native filesystem paths
/// on Linux/macOS/Windows, checking direct POSIX mapping, Wine `dosdevices`, and
/// configured or standard local mount/library roots.
fn resolve_windows_or_wine_dirs(raw: &str, roots: &[PathBuf]) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return out;
    }

    let direct = PathBuf::from(trimmed);
    if direct.is_dir() {
        out.push(direct);
    }
    let normalized = trimmed.replace('\\', "/");
    let unix_style = PathBuf::from(&normalized);
    if unix_style.is_dir() && !out.contains(&unix_style) {
        out.push(unix_style);
    }

    // Check `<Drive>:/...` Windows/Wine syntax (e.g. `Z:/mnt/...` or `D:/Libraries/...`).
    let mut chars = normalized.chars();
    if let (Some(d), Some(':'), Some('/')) = (chars.next(), chars.next(), chars.next())
        && d.is_ascii_alphabetic()
    {
        let drive = d.to_ascii_lowercase();
        let rel = normalized.get(3..).unwrap_or("").trim_start_matches('/');

        // 1. Wine Z: drive maps directly to host root `/`.
        if drive == 'z' {
            let host_root = PathBuf::from("/").join(rel);
            if host_root.is_dir() && !out.contains(&host_root) {
                out.push(host_root);
            }
        }

        // 2. Check Wine `dosdevices/<drive>:` symlink if present.
        if let Some(home) = std::env::var_os("HOME") {
            let wine_prefix = std::env::var_os("WINEPREFIX")
                .map(PathBuf::from)
                .unwrap_or_else(|| PathBuf::from(&home).join(".wine"));
            let dos_path = wine_prefix
                .join("dosdevices")
                .join(format!("{drive}:"))
                .join(rel);
            if dos_path.is_dir() && !out.contains(&dos_path) {
                out.push(dos_path);
            }
        }

        // 3. Re-root trailing path suffixes (`Libraries/Ample/AGVC_Library`,
        //    `Ample/AGVC_Library`, `AGVC_Library`) under configured roots and common
        //    local library mount points (`/mnt`, `/media`, `$HOME`, ...).
        let segs: Vec<&str> = rel.split('/').filter(|s| !s.is_empty()).collect();
        let mut suffixes = Vec::<PathBuf>::new();
        for start in 0..segs.len() {
            if segs.len() - start <= 4
                && let Some(tail) = segs.get(start..)
            {
                let mut pb = PathBuf::new();
                for s in tail {
                    pb.push(s);
                }
                suffixes.push(pb);
            }
        }

        let mut base_roots: Vec<PathBuf> = roots.to_vec();
        if let Some(env_dir) = std::env::var_os("KONTRA_AMPLE_DIR") {
            base_roots.push(PathBuf::from(env_dir));
        }
        for std_root in ["/mnt", "/media"] {
            let p = PathBuf::from(std_root);
            if p.is_dir() {
                base_roots.push(p);
            }
        }
        if let Some(home) = std::env::var_os("HOME") {
            let hp = PathBuf::from(home);
            base_roots.push(hp.join("Libraries"));
            base_roots.push(hp.join("Documents").join("Ample Sound"));
            base_roots.push(hp);
        }

        for base in &base_roots {
            for suf in &suffixes {
                let cand = base.join(suf);
                if cand.is_dir() && !out.contains(&cand) {
                    out.push(cand);
                }
            }
        }
    }

    out
}

/// Resolves the library directory holding `*_DBConfig.cf` for `preset_path`.
fn find_library_for_preset(
    preset_path: &Path,
    preset: &Preset,
    roots: &[PathBuf],
) -> Option<PathBuf> {
    let mut hints = Vec::<String>::new();
    let mut direct_inst_dirs = Vec::<PathBuf>::new();

    if let Some(inst_dir_raw) = read_sibling_inst_xml_dir(preset_path) {
        for cand in resolve_windows_or_wine_dirs(&inst_dir_raw, roots) {
            if !direct_inst_dirs.contains(&cand) {
                direct_inst_dirs.push(cand);
            }
        }
        if let Some(base) = trailing_path_component(&inst_dir_raw) {
            hints.push(base.to_ascii_lowercase());
            if let Some(prod) = base
                .strip_suffix("_Library")
                .or_else(|| base.strip_suffix("_library"))
            {
                hints.push(prod.to_ascii_lowercase());
            }
        }
    }

    if let Some(db) = &preset.db_name
        && !db.is_empty()
    {
        hints.push(db.to_ascii_lowercase());
    }
    if let Some(h) = &preset.library_hint
        && !h.is_empty()
    {
        let hl = h.to_ascii_lowercase();
        // Avoid generic playing-mode words (`finger`/`pick`/`strum`/`bridge`/`neck`)
        // matching the wrong guitar library when a stronger product hint exists.
        if !matches!(hl.as_str(), "finger" | "pick" | "strum" | "bridge" | "neck") {
            hints.push(hl);
        }
    }
    if let Some(prod) = product_from_state_ext(preset_path) {
        hints.push(format!("{prod}_library"));
        hints.push(prod);
    }
    // Check grandparent directory name for `.../Ample Sound/<PROD>/Presets*/*.a*state`.
    if let Some(parent_name) = preset_path
        .parent()
        .and_then(|p| p.file_name())
        .and_then(|n| n.to_str())
        && parent_name.to_ascii_lowercase().starts_with("preset")
        && let Some(prod) = preset_path
            .parent()
            .and_then(Path::parent)
            .and_then(|p| p.file_name())
            .and_then(|n| n.to_str())
    {
        let pl = prod.to_ascii_lowercase();
        hints.push(format!("{pl}_library"));
        hints.push(pl);
    }

    // Build deduplicated candidate directories (depth 0..=2 under roots and env dir).
    let mut candidate_dirs = Vec::<PathBuf>::new();
    let mut seen = BTreeSet::<PathBuf>::new();
    let mut push_dir = |d: PathBuf| {
        if d.is_dir() && seen.insert(d.clone()) {
            candidate_dirs.push(d);
        }
    };

    for d in direct_inst_dirs {
        push_dir(d);
    }
    for anc in preset_path.ancestors().skip(1).take(4) {
        push_dir(anc.to_path_buf());
    }
    let mut search_roots: Vec<PathBuf> = roots.to_vec();
    if let Some(env_dir) = std::env::var_os("KONTRA_AMPLE_DIR") {
        search_roots.push(PathBuf::from(env_dir));
    }
    for root in &search_roots {
        push_dir(root.clone());
        if let Ok(entries) = fs::read_dir(root) {
            for e1 in entries.flatten() {
                let p1 = e1.path();
                if !p1.is_dir() {
                    continue;
                }
                push_dir(p1.clone());
                if let Ok(sub) = fs::read_dir(&p1) {
                    for e2 in sub.flatten() {
                        let p2 = e2.path();
                        if p2.is_dir() {
                            push_dir(p2);
                        }
                    }
                }
            }
        }
    }

    let mut best: Option<(u8, PathBuf)> = None;
    for dir in candidate_dirs {
        let Ok(cfs) = discover_dbconfigs(&dir) else {
            continue;
        };
        if cfs.is_empty() {
            continue;
        }
        if hints.is_empty() {
            return Some(dir);
        }
        let dir_lower = dir
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or_default()
            .to_ascii_lowercase();
        let cf_names: Vec<String> = cfs
            .iter()
            .filter_map(|c| c.file_name().and_then(|n| n.to_str()))
            .map(str::to_ascii_lowercase)
            .collect();

        let mut score = 0u8;
        for h in &hints {
            if dir_lower == *h {
                score = score.max(4);
            } else if dir_lower.starts_with(&format!("{h}_")) || dir_lower == format!("{h}_library")
            {
                score = score.max(3);
            } else if cf_names.iter().any(|n| n.starts_with(h)) {
                score = score.max(2);
            } else if dir_lower.contains(h) {
                score = score.max(1);
            }
        }
        if score > 0 && best.as_ref().is_none_or(|(b, _)| score > *b) {
            best = Some((score, dir));
        }
    }
    best.map(|(_, d)| d)
}

fn find_disjoint_common_sibling(
    dir: &Path,
    primary_path: &Path,
    primary: &DbConfig,
) -> Option<PathBuf> {
    let primary_ids: BTreeSet<u32> = primary.groups.iter().map(|g| g.group_id).collect();
    let cfs = discover_dbconfigs(dir).ok()?;
    for cf in cfs {
        if cf == primary_path || !is_common_only_dbconfig(&cf) {
            continue;
        }
        if let Ok(sib) = dbconfig::load_file(&cf)
            && sib
                .groups
                .iter()
                .all(|g| !primary_ids.contains(&g.group_id))
        {
            return Some(cf);
        }
    }
    None
}

fn unified_library_name(library_dir: &Path, layers: &[ConfigLayer]) -> String {
    if let Some(dir_name) = library_dir.file_name().and_then(|s| s.to_str()) {
        if let Some(stripped) = dir_name
            .strip_suffix("_Library")
            .or_else(|| dir_name.strip_suffix("_library"))
            && !stripped.is_empty()
        {
            return stripped.to_owned();
        }
        if !dir_name.is_empty() {
            return dir_name.to_owned();
        }
    }
    layers
        .first()
        .map_or_else(|| "Ample".to_owned(), |l| l.config.db_name.clone())
}

fn is_common_only_dbconfig(path: &Path) -> bool {
    path.file_name()
        .and_then(|n| n.to_str())
        .is_some_and(|n| n.to_ascii_lowercase().ends_with("cm_dbconfig.cf"))
}

fn select_primary_dbconfig(mut pitched: Vec<PathBuf>) -> Option<PathBuf> {
    pitched.sort();
    for suffix in ["pk_dbconfig.cf", "fg_dbconfig.cf", "bg_dbconfig.cf"] {
        if let Some(found) = pitched.iter().find(|p| {
            p.file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.to_ascii_lowercase().ends_with(suffix))
        }) {
            return Some(found.clone());
        }
    }
    pitched.into_iter().next()
}

fn discover_dbconfigs(dir: &Path) -> std::io::Result<Vec<PathBuf>> {
    let mut out = Vec::new();
    for entry in fs::read_dir(dir)? {
        let path = entry?.path();
        if path.is_file() && is_dbconfig_path(&path) {
            out.push(path);
        }
    }
    out.sort();
    Ok(out)
}

fn is_ascf_path(path: &Path) -> bool {
    path.extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("ascf"))
}

fn is_dbconfig_path(path: &Path) -> bool {
    let is_cf = path
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("cf"));
    let name_match = path
        .file_name()
        .and_then(|n| n.to_str())
        .is_some_and(|n| n.to_ascii_lowercase().ends_with("_dbconfig.cf"));
    name_match || is_cf
}

/// Returns `true` when `path` carries a dedicated Ample Sound preset extension
/// (`.agmstate`, `.agvcstate`, `.amhstate`, `*.a*state`, `.aspreset`, `.amp`, `.acpf`).
#[must_use]
pub fn is_ample_preset_ext(path: &Path) -> bool {
    path.extension().and_then(|e| e.to_str()).is_some_and(|e| {
        let lower = e.to_ascii_lowercase();
        lower == "aspreset"
            || lower == "amp"
            || lower == "acpf"
            || (lower.starts_with('a') && lower.ends_with("state") && lower.len() >= 7)
    })
}

fn is_preset_path(path: &Path) -> bool {
    is_ample_preset_ext(path)
        || path
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("xml"))
}

fn sniff_dbconfig_head(path: &Path) -> bool {
    let Ok(mut f) = fs::File::open(path) else {
        return false;
    };
    use std::io::Read;
    let mut buf = [0u8; 128];
    let Ok(n) = f.read(&mut buf) else {
        return false;
    };
    has_dbconfig_header(buf.get(..n).unwrap_or_default(), false)
}

fn has_dbconfig_header(head: &[u8], with_ext: bool) -> bool {
    if let Some(dec) = juce_b64::decode_prefix(head, 96) {
        let text = kontra_format::head_text(&dec);
        if text.contains("<DBConfigs") {
            return true;
        }
        // `Registry::sniff_file` supplies 64 bytes; for `<len>.<juce_b64>` that
        // decodes ~39-44 bytes (`<?xml version="1.0" encoding="UTF-8"?>...`).
        return with_ext && text.trim_start().starts_with("<?xml");
    }
    kontra_format::head_text(head).contains("<DBConfigs")
}

impl Format for Ample {
    fn id(&self) -> FormatId {
        Self::ID
    }

    fn sniff(&self, path: &Path, head: &[u8]) -> Confidence {
        if is_ascf_path(path) {
            return if ascf::has_magic(head) {
                Confidence::Exact
            } else {
                Confidence::Extension
            };
        }
        if ascf::has_magic(head) {
            return Confidence::Header;
        }
        if is_dbconfig_path(path) {
            return if has_dbconfig_header(head, true) {
                Confidence::Exact
            } else {
                Confidence::Extension
            };
        }
        if has_dbconfig_header(head, false) {
            return Confidence::Header;
        }
        if is_preset_path(path) {
            let dedicated_ext = is_ample_preset_ext(path);
            return if preset::looks_like_preset_header(head, dedicated_ext) {
                Confidence::Exact
            } else if dedicated_ext {
                Confidence::Extension
            } else {
                Confidence::None
            };
        }
        if preset::looks_like_preset(head) {
            return Confidence::Header;
        }
        Confidence::None
    }

    fn scan(&self, root: &Path, out: &mut dyn ScanSink) -> Result<(), FormatError> {
        let mut dbconfigs_by_dir: BTreeMap<PathBuf, Vec<PathBuf>> = BTreeMap::new();
        let mut ascf_files = Vec::new();
        let mut presets = Vec::new();

        scan_dir(root, out, |path, _sink| {
            if is_dbconfig_path(path) {
                let parent = path.parent().map_or_else(PathBuf::new, Path::to_path_buf);
                dbconfigs_by_dir
                    .entry(parent)
                    .or_default()
                    .push(path.to_path_buf());
            } else if is_ascf_path(path) {
                ascf_files.push(path.to_path_buf());
            } else if is_ample_preset_ext(path) {
                presets.push(path.to_path_buf());
            }
        })?;

        // Emit one unified instrument entry per library directory, suppressing
        // raw noise-only `*Cm_DBConfig.cf` companions whenever pitched siblings exist.
        for (dir, paths) in &dbconfigs_by_dir {
            let pitched: Vec<PathBuf> = paths
                .iter()
                .filter(|p| !is_common_only_dbconfig(p))
                .cloned()
                .collect();
            let chosen = if !pitched.is_empty() {
                select_primary_dbconfig(pitched)
            } else {
                paths.first().cloned()
            };
            if let Some(primary_path) = chosen {
                let dir_lib_name = dir
                    .file_name()
                    .and_then(|s| s.to_str())
                    .and_then(|s| {
                        s.strip_suffix("_Library")
                            .or_else(|| s.strip_suffix("_library"))
                    })
                    .filter(|s| !s.is_empty())
                    .map(str::to_owned);
                let name = if let Some(lib_name) = dir_lib_name {
                    lib_name
                } else if paths.len() > 1 {
                    dir.file_name()
                        .and_then(|s| s.to_str())
                        .filter(|s| !s.is_empty())
                        .map_or_else(
                            || {
                                primary_path
                                    .file_stem()
                                    .map_or_else(String::new, |s| s.to_string_lossy().into_owned())
                            },
                            str::to_owned,
                        )
                } else {
                    primary_path
                        .file_stem()
                        .map_or_else(String::new, |s| s.to_string_lossy().into_owned())
                };
                out.entry(ScanEntry {
                    format: Self::ID,
                    path: primary_path,
                    name,
                    protection: ProtectionStatus::Open,
                });
            }
        }

        presets.sort();
        for path in presets {
            let name = path
                .file_stem()
                .map_or_else(String::new, |s| s.to_string_lossy().into_owned());
            out.entry(ScanEntry {
                format: Self::ID,
                path,
                name,
                protection: ProtectionStatus::Open,
            });
        }
        // Only surface raw `.ascf` files when they do not belong to a DBConfig library folder.
        for path in ascf_files {
            if path
                .parent()
                .is_some_and(|parent| dbconfigs_by_dir.contains_key(parent))
            {
                continue;
            }
            let name = path
                .file_stem()
                .map_or_else(String::new, |s| s.to_string_lossy().into_owned());
            out.entry(ScanEntry {
                format: Self::ID,
                path,
                name,
                protection: ProtectionStatus::Open,
            });
        }

        Ok(())
    }

    fn load(&self, entry: &EntryRef, cx: &mut LoadCx<'_>) -> Result<ir::Instrument, FormatError> {
        let path = entry.full_path();
        if !path.exists() {
            return Err(FormatError::not_found(&path, "path does not exist"));
        }
        let opts = TranslateOptions::from_overrides(&cx.options.overrides);
        let roots = cx.library_roots().to_vec();
        let inst =
            load_with_notes(&path, &roots, &opts, cx.diag).map_err(Error::into_format_error)?;
        cx.diag.record_diagnostics(&inst.diagnostics);
        Ok(inst)
    }
}
