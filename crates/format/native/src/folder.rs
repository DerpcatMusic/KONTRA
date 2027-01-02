//! Unpacked creator folder (`*.kontra.d/`) reader and writer.
//!
//! Layout:
//! - `instrument.toml` — human-readable [`InstrumentSpec`]
//! - `instrument.luau` — optional v3 native declarations
//! - `ui.toml` — optional declarative [`NativeUiSpec`]
//! - `scripts/<slot>_<name>.luau` (or `.ksp`) — externalized script sources
//! - `samples/` — referenced zone/generator audio samples
//! - `impulses/` — referenced convolution impulse responses
//! - `artwork/` — optional instrument artwork
//! - `tuning/` — optional Scala `.scl` / `.kbm` microtonal tuning files

use std::collections::BTreeMap;
use std::fs;
use std::io::Read;
use std::path::{Component, Path, PathBuf};

use kontra_ir as ir;

use crate::schema::{DialectSpec, InstrumentSpec, NativeUiSpec};
use crate::{Error, check_version, to_ir, to_toml};

/// Result of reading an unpacked `*.kontra.d/` creator folder.
#[derive(Clone, Debug)]
pub struct LoadedFolder {
    pub instrument: ir::Instrument,
    pub spec: InstrumentSpec,
    pub ui: Option<NativeUiSpec>,
}

/// Returns `true` when `path` is an unpacked `.kontra.d/` folder or contains
/// `instrument.toml`.
#[must_use]
pub fn is_kontra_folder(path: &Path) -> bool {
    if !path.is_dir() {
        return false;
    }
    let has_ext = path
        .file_name()
        .and_then(|n| n.to_str())
        .is_some_and(|n| n.to_ascii_lowercase().ends_with(".kontra.d"));
    has_ext || path.join("instrument.toml").is_file()
}

/// Validates that `rel` is a safe relative path without parent-directory traversal.
pub(crate) fn safe_relative_path(rel: &str) -> Result<PathBuf, Error> {
    let norm = rel.trim().replace('\\', "/");
    if norm.is_empty() {
        return Err(Error::Bundle("empty relative asset path".into()));
    }
    let p = Path::new(&norm);
    let mut clean = PathBuf::new();
    for comp in p.components() {
        match comp {
            Component::Normal(seg) => clean.push(seg),
            Component::CurDir => {}
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => {
                return Err(Error::Bundle(format!(
                    "unsafe path traversal or absolute path in package: `{rel}`"
                )));
            }
        }
    }
    if clean.as_os_str().is_empty() {
        return Err(Error::Bundle(format!("invalid relative path: `{rel}`")));
    }
    Ok(clean)
}

/// Normalizes a relative asset path to forward slashes without leading `./`.
pub(crate) fn normalize_rel_str(raw: &str) -> String {
    let replaced = raw.trim().replace('\\', "/");
    let mut parts = Vec::new();
    for seg in replaced.split('/') {
        if seg.is_empty() || seg == "." {
            continue;
        }
        parts.push(seg);
    }
    parts.join("/")
}

fn sanitize_filename(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    for ch in raw.chars() {
        if ch.is_ascii_alphanumeric() || ch == '_' || ch == '-' {
            out.push(ch.to_ascii_lowercase());
        } else if ch.is_whitespace() || ch == '.' {
            out.push('_');
        }
    }
    let trimmed = out.trim_matches('_');
    if trimmed.is_empty() {
        "script".into()
    } else {
        trimmed.to_owned()
    }
}

fn copy_asset_into(
    source_base: &Path,
    raw_ref: &str,
    dest_dir: &Path,
    subdir: &str,
    copied: &mut BTreeMap<String, String>,
) -> Result<String, Error> {
    let norm = normalize_rel_str(raw_ref);
    if norm.is_empty() {
        return Ok(String::new());
    }
    if let Some(existing) = copied.get(&norm) {
        return Ok(existing.clone());
    }
    let src_path = if Path::new(&norm).is_absolute() {
        PathBuf::from(&norm)
    } else {
        source_base.join(&norm)
    };
    let target_rel = if norm.starts_with(&format!("{subdir}/")) {
        norm.clone()
    } else {
        let leaf = Path::new(&norm)
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("asset.bin");
        format!("{subdir}/{leaf}")
    };
    let safe_rel = safe_relative_path(&target_rel)?;
    let dst_path = dest_dir.join(&safe_rel);
    if src_path.is_file() {
        if let Some(parent) = dst_path.parent() {
            fs::create_dir_all(parent)?;
        }
        if src_path != dst_path {
            fs::copy(&src_path, &dst_path)?;
        }
    }
    let target_str = safe_rel.to_string_lossy().replace('\\', "/");
    copied.insert(norm, target_str.clone());
    Ok(target_str)
}

/// Writes an [`InstrumentSpec`] (and optional [`NativeUiSpec`]) to an unpacked
/// `*.kontra.d/` creator folder.
///
/// When `source_base` is `Some`, referenced samples, impulses, artwork, and
/// Scala tuning files are copied into `samples/`, `impulses/`, `artwork/`, and
/// `tuning/` with paths rewritten cleanly in `instrument.toml`. Scripts with
/// inline source code are externalized to `scripts/<slot>_<name>.luau` (or `.ksp`).
pub fn write_folder(
    dir: &Path,
    spec: &InstrumentSpec,
    ui: Option<&NativeUiSpec>,
    source_base: Option<&Path>,
) -> Result<(), Error> {
    fs::create_dir_all(dir)?;

    let mut manifest = spec.clone();
    crate::validate_version(&manifest)?;
    manifest.version = manifest.version.max(crate::schema::DATA_VERSION);
    read_builder(&mut manifest, source_base.unwrap_or(dir))?;
    if let Some(crate::BuilderSpec::Source(source)) = &manifest.builder {
        if source.len() > crate::builder::MAX_SOURCE_BYTES {
            return Err(Error::Builder("source exceeds 256 KiB".into()));
        }
        fs::write(dir.join("instrument.luau"), source)?;
        manifest.builder = Some(crate::BuilderSpec::Entry("instrument.luau".into()));
    }

    let effective_ui = ui.cloned().or_else(|| manifest.ui.take());
    if let Some(ui_spec) = &effective_ui {
        let ui_toml = ui_spec.to_toml()?;
        fs::write(dir.join("ui.toml"), ui_toml)?;
    }

    // Externalize script sources into `scripts/`.
    if !manifest.scripts.is_empty() {
        fs::create_dir_all(dir.join("scripts"))?;
        for script in &mut manifest.scripts {
            if !script.source.is_empty() {
                let ext = match script.dialect {
                    DialectSpec::Lua => "luau",
                    DialectSpec::Ksp => "ksp",
                };
                let stem = sanitize_filename(&script.name);
                let rel = format!("scripts/{:02}_{stem}.{ext}", script.slot);
                fs::write(dir.join(&rel), &script.source)?;
                script.source_path = Some(rel);
                script.source.clear();
            }
        }
    }

    // Copy referenced binary/audio/artwork/tuning assets if a source directory is provided.
    if let Some(base) = source_base {
        let mut sample_map = BTreeMap::new();
        for g in &mut manifest.groups {
            if let Some(gen_spec) = g.generator.as_mut()
                && let Some(sample) = gen_spec.sample_path_mut()
                && !sample.is_empty()
            {
                *sample = copy_asset_into(base, sample, dir, "samples", &mut sample_map)?;
            }
            for z in &mut g.zones {
                if !z.sample.is_empty() {
                    z.sample = copy_asset_into(base, &z.sample, dir, "samples", &mut sample_map)?;
                }
            }
        }

        let mut impulse_map = BTreeMap::new();
        for imp in &mut manifest.impulses {
            if !imp.sample.is_empty() {
                imp.sample = copy_asset_into(base, &imp.sample, dir, "impulses", &mut impulse_map)?;
            }
        }
        for resp in &mut manifest.responses {
            if !resp.sample.is_empty() {
                resp.sample =
                    copy_asset_into(base, &resp.sample, dir, "impulses", &mut impulse_map)?;
            }
        }

        if let Some(meta) = manifest.metadata.as_mut() {
            let mut art_map = BTreeMap::new();
            if let Some(art) = meta.artwork_path.as_mut()
                && !art.is_empty()
            {
                *art = copy_asset_into(base, art, dir, "artwork", &mut art_map)?;
            }
            if let Some(tuning) = meta.tuning.as_mut() {
                let mut tune_map = BTreeMap::new();
                if let Some(scl) = tuning.scl_path.as_mut()
                    && !scl.is_empty()
                {
                    *scl = copy_asset_into(base, scl, dir, "tuning", &mut tune_map)?;
                }
                if let Some(kbm) = tuning.kbm_path.as_mut()
                    && !kbm.is_empty()
                {
                    *kbm = copy_asset_into(base, kbm, dir, "tuning", &mut tune_map)?;
                }
            }
        }
    }

    let toml_text = to_toml(&manifest)?;
    fs::write(dir.join("instrument.toml"), toml_text)?;
    Ok(())
}

pub(crate) fn read_builder(spec: &mut InstrumentSpec, dir: &Path) -> Result<(), Error> {
    if let Some(crate::BuilderSpec::Entry(name)) = &spec.builder {
        if name != "instrument.luau" {
            return Err(Error::Builder("expected entry = instrument.luau".into()));
        }
        let path = dir.join(name);
        if !path.symlink_metadata()?.is_file() {
            return Err(Error::Builder(
                "entry must be a regular project file".into(),
            ));
        }
        let mut source = Vec::new();
        fs::File::open(path)?
            .take(crate::builder::MAX_SOURCE_BYTES as u64 + 1)
            .read_to_end(&mut source)?;
        if source.len() > crate::builder::MAX_SOURCE_BYTES {
            return Err(Error::Builder("source exceeds 256 KiB".into()));
        }
        let source =
            String::from_utf8(source).map_err(|_| Error::Builder("entry must be UTF-8".into()))?;
        spec.builder = Some(crate::BuilderSpec::Source(source));
    }

    Ok(())
}

pub(crate) fn read_scripts(spec: &mut InstrumentSpec, dir: &Path) -> Result<(), Error> {
    for script in &mut spec.scripts {
        if script.source.is_empty()
            && let Some(rel) = &script.source_path
        {
            script.source =
                fs::read_to_string(dir.join(safe_relative_path(rel)?)).map_err(|e| {
                    Error::Io(std::io::Error::new(
                        e.kind(),
                        format!(
                            "script slot {} `{}` from `{rel}`: {e}",
                            script.slot, script.name
                        ),
                    ))
                })?;
        }
    }
    Ok(())
}

pub(crate) fn read_manifest(dir: &Path) -> Result<(InstrumentSpec, Option<NativeUiSpec>), Error> {
    let manifest_path = dir.join("instrument.toml");
    let raw = fs::read_to_string(&manifest_path)?;
    let mut spec: InstrumentSpec = check_version(toml::from_str(&raw)?)?;

    read_builder(&mut spec, dir)?;

    read_scripts(&mut spec, dir)?;

    let ui_path = dir.join("ui.toml");
    let ui = if ui_path.is_file() {
        let ui_raw = fs::read_to_string(&ui_path)?;
        Some(NativeUiSpec::from_toml(&ui_raw)?)
    } else {
        spec.ui.clone()
    };

    Ok((spec, ui))
}

/// Reads an unpacked `*.kontra.d/` creator folder, resolving external script
/// sources, optional `ui.toml`, and all referenced samples/impulses into an
/// [`ir::Instrument`].
pub fn read_folder(dir: &Path) -> Result<LoadedFolder, Error> {
    let (spec, ui) = read_manifest(dir)?;
    let mut instrument = to_ir(&spec, dir)?;
    if instrument.name.is_empty()
        && let Some(stem) = dir.file_name()
    {
        let s = stem.to_string_lossy();
        instrument.name = s.strip_suffix(".kontra.d").unwrap_or(&s).to_owned();
    }
    instrument.source_path = Some(dir.to_path_buf());
    instrument.library_path = Some(dir.to_path_buf());

    Ok(LoadedFolder {
        instrument,
        spec,
        ui,
    })
}
