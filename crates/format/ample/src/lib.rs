//! Ample Sound format reader, `.ascf` (`aswv`) streaming decoder, `*_DBConfig.cf`
//! JUCE-Base64 XML parser, and guitar/bass instrument translator into [`ir::Instrument`].

pub mod ascf;
pub mod dbconfig;
pub mod guitar;
pub mod juce_b64;
pub mod preset;
pub mod translate;

use std::fmt::Display;
use std::fs;
use std::path::{Path, PathBuf};

use kontra_format::{
    Confidence, EntryRef, Format, FormatError, FormatId, LoadCx, Notes, ProtectionStatus,
    ScanEntry, ScanSink, scan_dir,
};
use kontra_ir as ir;

use crate::ascf::SAMPLE_RATE_HZ;
use crate::dbconfig::{AttackMap, DbConfig};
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
        layers.push(ConfigLayer {
            dir: library_dir.to_path_buf(),
            config: cfg,
            attacks,
        });
    }
    let name = library_dir
        .file_name()
        .map_or_else(|| "Ample".to_owned(), |s| s.to_string_lossy().into_owned());
    Ok(translate::translate_layers(
        name,
        Some(library_dir.to_path_buf()),
        Some(library_dir.to_path_buf()),
        &layers,
        opts,
        notes,
    ))
}

/// Loads a single `*_DBConfig.cf` (automatically merging a sibling `*Cm_DBConfig.cf`
/// shared-articulation table when present and disjoint, as in `AGM_Library`).
///
/// # Errors
/// Returns [`Error`] if reading or parsing fails.
pub fn load_dbconfig(
    cf_path: &Path,
    opts: &TranslateOptions,
    notes: &mut Notes,
) -> Result<ir::Instrument, Error> {
    let dir = cf_path.parent().unwrap_or_else(|| Path::new("."));
    let primary = dbconfig::load_file(cf_path).map_err(|e| Error::new(cf_path, "dbconfig", e))?;
    let primary_name = primary.db_name.clone();
    let mut layers = Vec::new();

    // In multi-mic acoustic libraries (e.g. AGM), `*Cm_DBConfig.cf` holds shared
    // groups (GroupID 0..74) while `*Fg`/`*Pk`/`*St` hold perspective groups (75..103).
    if let Some(common_cf) = find_disjoint_common_sibling(dir, cf_path, &primary)
        && let Ok(common_cfg) = dbconfig::load_file(&common_cf)
    {
        let common_attacks = AttackMap::load_for_db(dir, &common_cfg.db_name);
        layers.push(ConfigLayer {
            dir: dir.to_path_buf(),
            config: common_cfg,
            attacks: common_attacks,
        });
    }

    let attacks = AttackMap::load_for_db(dir, &primary.db_name);
    layers.push(ConfigLayer {
        dir: dir.to_path_buf(),
        config: primary,
        attacks,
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
    let hint = loaded_preset.library_hint.clone();
    let preset_name = loaded_preset.name.clone();
    opts.preset = Some(loaded_preset);

    if let Some(lib_dir) = find_library_for_preset(preset_path, hint.as_deref(), library_roots) {
        let mut inst = load_library(&lib_dir, &opts, notes)?;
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

fn find_library_for_preset(
    preset_path: &Path,
    hint: Option<&str>,
    roots: &[PathBuf],
) -> Option<PathBuf> {
    let candidates = preset_path
        .ancestors()
        .skip(1)
        .take(4)
        .map(Path::to_path_buf)
        .chain(roots.iter().cloned());
    for dir in candidates {
        if let Ok(cfs) = discover_dbconfigs(&dir)
            && !cfs.is_empty()
        {
            if let Some(h) = hint {
                if dir
                    .file_name()
                    .and_then(|n| n.to_str())
                    .is_some_and(|n| n.to_ascii_lowercase().contains(&h.to_ascii_lowercase()))
                    || cfs.iter().any(|c| {
                        c.file_name().and_then(|n| n.to_str()).is_some_and(|n| {
                            n.to_ascii_lowercase().starts_with(&h.to_ascii_lowercase())
                        })
                    })
                {
                    return Some(dir);
                }
            } else {
                return Some(dir);
            }
        }
    }
    None
}

fn find_disjoint_common_sibling(
    dir: &Path,
    primary_path: &Path,
    primary: &DbConfig,
) -> Option<PathBuf> {
    let primary_ids: std::collections::BTreeSet<u32> =
        primary.groups.iter().map(|g| g.group_id).collect();
    let cfs = discover_dbconfigs(dir).ok()?;
    for cf in cfs {
        if cf == primary_path {
            continue;
        }
        let name = cf.file_name().and_then(|n| n.to_str()).unwrap_or_default();
        if !name.contains("Cm_DBConfig") {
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

fn is_ample_preset_ext(path: &Path) -> bool {
    path.extension().is_some_and(|e| {
        e.eq_ignore_ascii_case("aspreset")
            || e.eq_ignore_ascii_case("amp")
            || e.eq_ignore_ascii_case("acpf")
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
        let mut dbconfigs = Vec::new();
        let mut ascf_files = Vec::new();
        let mut presets = Vec::new();

        scan_dir(root, out, |path, _sink| {
            if is_dbconfig_path(path) {
                dbconfigs.push(path.to_path_buf());
            } else if is_ascf_path(path) {
                ascf_files.push(path.to_path_buf());
            } else if is_ample_preset_ext(path) {
                presets.push(path.to_path_buf());
            }
        })?;

        let dbconfig_dirs: std::collections::BTreeSet<PathBuf> = dbconfigs
            .iter()
            .filter_map(|p| p.parent().map(Path::to_path_buf))
            .collect();

        for path in dbconfigs {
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
                .is_some_and(|parent| dbconfig_dirs.contains(parent))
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
