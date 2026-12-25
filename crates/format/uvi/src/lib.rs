//! UVI programs (`.uvip`, `.m5p`) and multis (`.uvim`), stored in `.ufs`
//! banks or standalone on disk, read into the instrument model.

mod bank;
mod keys;
mod macro_page;
mod multi;
mod program;

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use kontra_format::{
    Confidence, EntryRef, Format, FormatError, FormatId, LoadCx, ProtectionStatus,
    STANDARD_SKIP_DIRS, ScanEntry, ScanSink, head_text,
};
use kontra_ir as ir;

pub use bank::{RuntimeLibrary, RuntimeSample, bank_open_count};
pub use macro_page::{MacroControl, MacroPage, MacroStyle, parse_macro_page};
pub use program::Swap;
pub use uvi_file::mapping::{MappingEntry, parse_mapping_xml};

/// Decodes UVI program or mapping XML bytes (plain UTF-8 or UVI-obfuscated).
#[must_use]
pub fn decode_program_text(bytes: &[u8]) -> Option<String> {
    uvi_file::crypto::decode_program_bytes(bytes, &uvi_file::access::Namespaces::native().program)
        .ok()
        .or_else(|| String::from_utf8(bytes.to_vec()).ok())
}

/// A default [`ir::Effect`] and its [`ir::KnobModel`] for a registered UVI module tag name.
#[must_use]
pub fn build_effect_by_type(effect_type: &str) -> Option<(ir::Effect, Option<ir::KnobModel>)> {
    program::models::register_all();
    let m = program::models::ALL
        .iter()
        .copied()
        .find(|m| m.tag.eq_ignore_ascii_case(effect_type))?;
    if m.attrs.is_empty() {
        if m.tag == "ParametricEQ" {
            let defaults = [
                0.0, 0.0, 80.0, 0.0, 1.0, 0.0, 200.0, 0.0, 1.0, 0.0, 500.0, 0.0, 1.0, 0.0, 1000.0,
                0.0, 1.0,
            ];
            return Some((
                m.build_fresh(&defaults)?,
                Some(m.knob_model(defaults.len(), &defaults)),
            ));
        }
        return m.build_fresh(&[0.0; 17]).map(|e| (e, None));
    }
    let defaults: Vec<f32> = m.attrs.iter().map(|a| a.default).collect();
    Some((
        m.build_fresh(&defaults)?,
        Some(m.knob_model(defaults.len(), &defaults)),
    ))
}

/// The knob index of UVI attribute `name` in `model`'s saved values, honoring
/// family variant discriminators and `model.knobs.len()` bounds.
#[must_use]
pub fn attr_index_for(model: &ir::KnobModel, name: &str) -> Option<usize> {
    program::models::attr_index_for(model, name)
}

/// The knob index of UVI attribute `name` in single-module `id`'s saved values.
#[must_use]
pub fn attr_index(id: ir::ModelId, name: &str) -> Option<usize> {
    program::models::attr_index(id, name)
}

/// UVI format implementation for [`kontra_format::Registry`].
#[derive(Clone, Copy, Debug, Default)]
pub struct Uvi;

impl Uvi {
    pub const ID: FormatId = FormatId::Uvi;
}

/// Why an instrument could not be read at all.
#[derive(Debug, thiserror::Error)]
#[error("{}: {what}: {reason}", path.display())]
pub struct Error {
    pub path: PathBuf,
    pub what: &'static str,
    pub reason: String,
    pub protection: ProtectionStatus,
}

impl Error {
    pub(crate) fn new(path: &Path, what: &'static str, reason: impl std::fmt::Display) -> Self {
        Self::with_status(path, what, reason.to_string(), ProtectionStatus::Open)
    }

    pub(crate) fn unsupported(path: &Path, reason: impl std::fmt::Display) -> Self {
        Self::new(path, "unsupported", reason)
    }

    pub(crate) fn protected(path: &Path, what: &'static str, status: ProtectionStatus) -> Self {
        let reason = status.to_string();
        Self::with_status(path, what, reason, status)
    }

    fn with_status(
        path: &Path,
        what: &'static str,
        reason: String,
        protection: ProtectionStatus,
    ) -> Self {
        Self {
            path: path.to_path_buf(),
            what,
            reason,
            protection,
        }
    }

    #[must_use]
    pub const fn protection(&self) -> Option<&ProtectionStatus> {
        if self.protection.is_protected() {
            Some(&self.protection)
        } else {
            None
        }
    }
}

impl From<Error> for FormatError {
    fn from(err: Error) -> Self {
        if err.protection.is_protected() {
            Self::protected(err.path, err.protection)
        } else if err.what == "unsupported" {
            Self::unsupported(err.path, err.reason)
        } else if err.reason.contains("no such program") {
            Self::not_found(err.path, err.reason)
        } else {
            Self::malformed(err.path, err.what, err.reason)
        }
    }
}

/// Whether `path` addresses a program/multi inside a UFS bank or a standalone
/// `.uvip`/`.m5p`/`.uvim` file.
#[must_use]
pub fn is_uvi(path: &Path) -> bool {
    is_standalone_uvi(path) || split(path).is_some()
}

fn is_standalone_uvi(path: &Path) -> bool {
    path.extension().is_some_and(|e| {
        e.eq_ignore_ascii_case("uvip")
            || e.eq_ignore_ascii_case("m5p")
            || e.eq_ignore_ascii_case("uvim")
    })
}

/// Inspects whether the UFS bank (or program path inside it) is open or DRM-protected.
pub fn inspect_protection(path: &Path) -> Result<ProtectionStatus, Error> {
    if let Some((bank_path, _)) = split(path) {
        return bank::Bank::inspect_protection(&bank_path);
    }
    if is_standalone_uvi(path) {
        return Ok(ProtectionStatus::Open);
    }
    Err(Error::new(
        path,
        "address",
        "no .ufs bank or .uvip file in the path",
    ))
}

/// The programs in the bank at `bank`, as paths inside it, sorted.
pub fn programs(bank: &Path) -> Result<Vec<String>, Error> {
    bank::Bank::program_paths(bank)
}

/// Lists program paths and inspects the protection state from the same UFS directory.
pub fn inspect_programs(bank: &Path) -> Result<(Vec<String>, ProtectionStatus), Error> {
    bank::Bank::list_programs(bank, true)
}

/// Fast read-only check for whether a verified content key is already cached for `bank`.
#[must_use]
pub fn has_cached_key(bank: &Path) -> bool {
    bank::Bank::has_cached_key(bank)
}

/// Reads the program at `path`.
pub fn load(path: &Path) -> Result<ir::Instrument, Error> {
    load_with(path, &|_| Vec::new())
}

/// [`load`], with `swaps` running each script's load and returning oscillator sample swaps.
pub fn load_with(
    path: &Path,
    swaps: &dyn Fn(&ir::Script) -> Vec<Swap>,
) -> Result<ir::Instrument, Error> {
    load_with_read_error(path, swaps, |path, err| Error::new(path, "program", err))
}

fn load_with_read_error<E: From<Error>>(
    path: &Path,
    swaps: &dyn Fn(&ir::Script) -> Vec<Swap>,
    read_error: impl FnOnce(&Path, std::io::Error) -> E,
) -> Result<ir::Instrument, E> {
    if let Some((bank_path, member)) = split(path) {
        let bank = bank::Bank::open_cached(&bank_path)?;
        let (in_bank, text) = bank
            .program_text(&member)
            .map_err(|e| bank::map_member_error(path, "program", e))?;
        let folder = in_bank.rsplit_once('/').map_or("", |(folder, _)| folder);
        return Ok(translate_program(
            path,
            &text,
            folder,
            bank.as_ref(),
            swaps,
            &|ref_path| {
                let (m_path, m_text) = bank
                    .program_text(ref_path)
                    .map_err(|e| bank::map_member_error(path, "multi part", e))?;
                let m_dir = m_path.rsplit_once('/').map_or("", |(d, _)| d).to_owned();
                Ok((m_dir, m_text))
            },
        )?);
    }
    if is_standalone_uvi(path) {
        let bytes = std::fs::read(path).map_err(|err| read_error(path, err))?;
        let text = uvi_file::crypto::decode_program_bytes(
            &bytes,
            &uvi_file::access::Namespaces::native().program,
        )
        .or_else(|e| {
            String::from_utf8(bytes.clone())
                .ok()
                .filter(|s| s.trim_start().starts_with('<'))
                .ok_or(e)
        })
        .map_err(|e| Error::new(path, "program", format!("{e:#}")))?;
        let disk = bank::DiskLibrary::new(path);
        let base_dir = path.parent().unwrap_or_else(|| Path::new("."));
        return Ok(translate_program(
            path,
            &text,
            "",
            &disk,
            swaps,
            &|ref_path| {
                let cleaned = ref_path
                    .trim_start_matches("$/")
                    .trim_start_matches('$')
                    .trim_start_matches('/');
                let candidate = base_dir.join(cleaned);
                let raw = std::fs::read(&candidate)
                    .map_err(|e| Error::new(&candidate, "multi part", e))?;
                let decoded = uvi_file::crypto::decode_program_bytes(
                    &raw,
                    &uvi_file::access::Namespaces::native().program,
                )
                .map_err(|e| Error::new(&candidate, "multi part", format!("{e:#}")))?;
                Ok((String::new(), decoded))
            },
        )?);
    }
    Err(Error::new(
        path,
        "address",
        "no .ufs bank or .uvip/.m5p/.uvim file in the path",
    )
    .into())
}

fn translate_program<L: program::Library>(
    path: &Path,
    text: &str,
    folder: &str,
    library: &L,
    swaps: &dyn Fn(&ir::Script) -> Vec<Swap>,
    resolve_program: &multi::ProgramResolver<'_>,
) -> Result<ir::Instrument, Error> {
    let doc = uvi_file::parse_program_xml(text)
        .map_err(|e| Error::new(path, "program XML", format!("{e:#}")))?;
    let root = doc.root_element();
    let engine_node = if root.has_tag_name("Engine") {
        Some(root)
    } else {
        root.children().find(|n| n.has_tag_name("Engine"))
    };
    let search_root = engine_node.unwrap_or(root);
    let mut inst = if let Some(multi_node) = if search_root.has_tag_name("Multi") {
        Some(search_root)
    } else {
        search_root
            .children()
            .find(|n| n.has_tag_name("Multi"))
            .or_else(|| root.children().find(|n| n.has_tag_name("Multi")))
    } {
        multi::translate_multi(path, multi_node, folder, library, swaps, resolve_program)?
    } else {
        let prog = if search_root.has_tag_name("Program") {
            search_root
        } else {
            search_root
                .children()
                .find(|n| n.has_tag_name("Program"))
                .or_else(|| root.children().find(|n| n.has_tag_name("Program")))
                .ok_or_else(|| Error::new(path, "program XML", "no Program or Multi element"))?
        };
        let unfinished = program::unfinished(prog, folder, library)
            .map_err(|e| Error::new(path, "program", e))?;
        ir::Instrument {
            source_path: std::path::absolute(path).ok(),
            ..unfinished.finish(swaps)
        }
    };
    if let Some(eng) = engine_node {
        apply_engine_attrs(eng, &mut inst);
    }
    drop(doc);
    Ok(inst)
}

/// Applies root `<Engine>` settings (`GlobalTune`, `Bypass`, `Tempo`, meter,
/// transport flags) onto a translated instrument.
fn apply_engine_attrs(eng: roxmltree::Node<'_, '_>, inst: &mut ir::Instrument) {
    let parse_f64 = |attr: &str| {
        eng.attribute(attr)
            .and_then(|v| v.trim().parse::<f64>().ok())
            .filter(|v| v.is_finite())
    };
    if let Some(tune_hz) = parse_f64("GlobalTune")
        && tune_hz > 0.0
        && (tune_hz - 440.0).abs() > 1e-4
    {
        let shift_st = 12.0 * (tune_hz / 440.0).log2();
        for g in &mut inst.groups {
            for z in &mut g.zones {
                z.tune += shift_st;
            }
        }
    }
    if eng.attribute("Bypass").is_some_and(|v| v.trim() == "1") {
        inst.output.volume_db = f32::NEG_INFINITY;
    }
}

enum ResourceBacking {
    Bank(Arc<bank::Bank>),
    Disk(bank::DiskResources),
}

/// The files of the bank (or disk folder for standalone `.uvip`/`.m5p`) a
/// program lies in, for its script's pictures, SVGs, and fonts.
pub struct Resources(Option<ResourceBacking>);

impl Resources {
    #[must_use]
    pub fn open(path: &Path) -> Self {
        if let Some((bank, _)) = split(path) {
            Self(
                bank::Bank::open_cached(&bank)
                    .ok()
                    .map(ResourceBacking::Bank),
            )
        } else if is_standalone_uvi(path) {
            Self(Some(ResourceBacking::Disk(bank::DiskResources::new(path))))
        } else {
            Self(None)
        }
    }

    #[must_use]
    pub fn read(&self, path: &str) -> Option<Vec<u8>> {
        self.read_from(None, path)
    }

    /// Reads at most `max_bytes` from the start of a resource (for image header probes).
    #[must_use]
    pub fn read_prefix(&self, path: &str, max_bytes: usize) -> Option<Vec<u8>> {
        self.read_prefix_from(None, path, max_bytes)
    }

    /// Reads a resource relative to `script_dir` when `path` is not bank-rooted (`$/...`).
    #[must_use]
    pub fn read_from(&self, script_dir: Option<&str>, path: &str) -> Option<Vec<u8>> {
        match self.0.as_ref()? {
            ResourceBacking::Bank(b) => b.resource_from(script_dir, path),
            ResourceBacking::Disk(d) => d.resource_from(script_dir, path),
        }
    }

    /// Reads at most `max_bytes` of a resource relative to `script_dir`.
    #[must_use]
    pub fn read_prefix_from(
        &self,
        script_dir: Option<&str>,
        path: &str,
        max_bytes: usize,
    ) -> Option<Vec<u8>> {
        match self.0.as_ref()? {
            ResourceBacking::Bank(b) => b.resource_prefix_from(script_dir, path, max_bytes),
            ResourceBacking::Disk(d) => d.resource_prefix_from(script_dir, path, max_bytes),
        }
    }
}

/// Loads and parses a Falcon XML Info/Macro page from a `.ufs` bank member or
/// standalone `.uvip`/`.m5p` file, if present.
#[must_use]
pub fn load_macro_page(path: &Path) -> Option<MacroPage> {
    let text = if let Some((bank_path, member)) = split(path) {
        let bank = bank::Bank::open_cached(&bank_path).ok()?;
        bank.program_text(&member).ok()?.1
    } else if is_standalone_uvi(path) {
        let bytes = std::fs::read(path).ok()?;
        decode_program_text(&bytes)?
    } else {
        return None;
    };
    parse_macro_page(&text)
}

/// Cover or splash picture for the bank at `path`.
#[must_use]
pub fn cover(path: &Path) -> Option<Vec<u8>> {
    bank::Bank::open_cached(path).ok()?.cover()
}

/// Splits a virtual bank-member path into `(bank_path, member)`.
/// Handles both native separators and Windows `\\?\` verbatim paths with mixed
/// slashes so bank-member paths resolve reliably across all platforms.
fn split(path: &Path) -> Option<(PathBuf, String)> {
    if is_standalone_uvi(path) && path.is_file() {
        return None;
    }
    if let Some(bank) = path
        .ancestors()
        .find(|p| p.extension().is_some_and(|e| e.eq_ignore_ascii_case("ufs")) && !p.is_dir())
    {
        let member = path
            .strip_prefix(bank)
            .ok()?
            .to_string_lossy()
            .replace('\\', "/");
        return Some((bank.to_path_buf(), member));
    }
    let raw = path.to_str()?;
    let lower = raw.to_ascii_lowercase();
    let mut search = 0;
    while let Some(rel) = lower.get(search..)?.find(".ufs") {
        let end = search + rel + 4;
        let tail = raw.get(end..).unwrap_or_default();
        if tail.is_empty() || tail.starts_with(['/', '\\']) {
            let bank = Path::new(raw.get(..end)?);
            if !bank.is_dir() {
                let member = tail.trim_start_matches(['/', '\\']).replace('\\', "/");
                return Some((bank.to_path_buf(), member));
            }
        }
        search = end;
    }
    None
}

impl Format for Uvi {
    fn id(&self) -> FormatId {
        Self::ID
    }

    fn sniff(&self, path: &Path, head: &[u8]) -> Confidence {
        if let Some((_, member)) = split(path) {
            return if head.starts_with(b"UFS2")
                || head.starts_with(b"UviFS")
                || head.starts_with(b"UVI S")
                || !member.is_empty()
            {
                Confidence::Exact
            } else {
                Confidence::Extension
            };
        }
        if is_standalone_uvi(path) {
            if head.starts_with(b"PK\x03\x04") || head.starts_with(b"UVI4") {
                return Confidence::Exact;
            }
            let trimmed = head_text(head).trim_start();
            return if ["<?xml", "<UVI4", "<Engine", "<Program", "<Multi"]
                .iter()
                .any(|p| trimmed.starts_with(p))
            {
                Confidence::Exact
            } else {
                Confidence::Extension
            };
        }
        Confidence::None
    }

    fn protection(&self, path: &Path) -> Result<ProtectionStatus, FormatError> {
        inspect_protection(path).map_err(FormatError::from)
    }

    fn scan(&self, root: &Path, out: &mut dyn ScanSink) -> Result<(), FormatError> {
        if root.is_file() {
            scan_file(root, out);
            return Ok(());
        }
        let mut visited = BTreeSet::new();
        let mut stack = vec![root.to_path_buf()];
        while let Some(dir) = stack.pop() {
            if !visited.insert(dir.canonicalize().unwrap_or_else(|_| dir.clone())) {
                continue;
            }
            let entries = match std::fs::read_dir(&dir) {
                Ok(entries) => entries,
                Err(e) => {
                    out.issue(&dir, e.to_string(), ProtectionStatus::Open);
                    continue;
                }
            };
            let mut paths: Vec<PathBuf> = entries.flatten().map(|e| e.path()).collect();
            paths.sort();
            for path in paths {
                let name = path
                    .file_name()
                    .map(|n| n.to_string_lossy().to_ascii_lowercase())
                    .unwrap_or_default();
                if name.starts_with('.') {
                    continue;
                }
                let Ok(meta) = std::fs::metadata(&path) else {
                    continue;
                };
                if meta.is_dir() && !STANDARD_SKIP_DIRS.contains(&name.as_str()) {
                    stack.push(path);
                } else if meta.is_file() {
                    scan_file(&path, out);
                }
            }
        }
        Ok(())
    }

    fn load(&self, entry: &EntryRef, _cx: &mut LoadCx<'_>) -> Result<ir::Instrument, FormatError> {
        load_with_read_error(&entry.full_path(), &|_| Vec::new(), |path, err| {
            if err.kind() == std::io::ErrorKind::NotFound {
                FormatError::not_found(path, err.to_string())
            } else {
                FormatError::io(path, err)
            }
        })
    }
}

fn scan_file(path: &Path, out: &mut dyn ScanSink) {
    let stem = |p: &Path| {
        p.file_stem()
            .map_or_else(String::new, |s| s.to_string_lossy().into_owned())
    };
    if path
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("ufs"))
    {
        match inspect_programs(path) {
            Ok((list, protection)) => {
                for member in list {
                    let name = stem(Path::new(&member));
                    let joined = member
                        .split(['/', '\\'])
                        .filter(|s| !s.is_empty())
                        .fold(path.to_path_buf(), |acc, seg| acc.join(seg));
                    out.entry(ScanEntry {
                        format: FormatId::Uvi,
                        path: joined,
                        name,
                        protection: protection.clone(),
                    });
                }
                if protection.is_protected() {
                    out.issue(path, protection.to_string(), protection);
                }
            }
            Err(err) => out.issue(path, err.to_string(), err.protection),
        }
    } else if is_standalone_uvi(path) {
        out.entry(ScanEntry {
            format: FormatId::Uvi,
            path: path.to_path_buf(),
            name: stem(path),
            protection: ProtectionStatus::Open,
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kontra_format::{ProtectionSystem, Registry, ScanCollector};

    #[test]
    fn a_program_is_addressed_inside_its_bank() {
        let (bank, member) = split(Path::new("/lib/VWinds.ufs/Presets/Bb.uvip")).unwrap();
        assert_eq!(bank, Path::new("/lib/VWinds.ufs"));
        assert_eq!(member, "Presets/Bb.uvip");
        assert_eq!(split(Path::new("/lib/VWinds.ufs")).unwrap().1, "");
        assert!(is_uvi(Path::new("/lib/Patch.uvip")));
        assert!(!is_uvi(Path::new("/lib/Piano.nki")));
    }

    #[test]
    fn uvi_format_sniffs_banks_members_and_standalone_uvip() {
        let mut reg = Registry::new();
        reg.register(Uvi);

        let (fmt, conf) = reg
            .sniff(Path::new("Bank.ufs"), b"UFS2\x03\x00\x00\x00")
            .unwrap();
        assert_eq!(fmt.id(), FormatId::Uvi);
        assert_eq!(conf, Confidence::Exact);

        let (fmt, conf) = reg
            .sniff(Path::new("Bank.ufs/Presets/Lead.uvip"), b"")
            .unwrap();
        assert_eq!(fmt.id(), FormatId::Uvi);
        assert_eq!(conf, Confidence::Exact);

        let (fmt, conf) = reg
            .sniff(Path::new("Loose.uvip"), b"<?xml version=\"1.0\"?><UVI4>")
            .unwrap();
        assert_eq!(fmt.id(), FormatId::Uvi);
        assert_eq!(conf, Confidence::Exact);

        assert!(reg.sniff(Path::new("Piano.nki"), b"not-uvi").is_none());
        let extensionless = Path::new("Bank");
        assert!(reg.sniff(extensionless, b"UFS2").is_none());
        assert!(!is_uvi(extensionless));
    }

    #[test]
    fn standalone_uvip_loads_from_disk_with_case_insensitive_samples() {
        let root = std::env::temp_dir().join(format!("kontra-uvi-disk-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("Samples/Strings")).unwrap();
        std::fs::create_dir_all(root.join("Presets.ufs")).unwrap();

        let mut wav = b"RIFF\0\0\0\0WAVEfmt ".to_vec();
        wav.extend(16u32.to_le_bytes());
        wav.extend(1u16.to_le_bytes());
        wav.extend(2u16.to_le_bytes());
        wav.extend(48_000u32.to_le_bytes());
        wav.extend(192_000u32.to_le_bytes());
        wav.extend(4u16.to_le_bytes());
        wav.extend(16u16.to_le_bytes());
        wav.extend(b"data");
        wav.extend(400u32.to_le_bytes());
        wav.resize(wav.len() + 400, 0);
        let riff_len = (wav.len() - 8) as u32;
        wav[4..8].copy_from_slice(&riff_len.to_le_bytes());
        std::fs::write(root.join("Samples/Strings/Violin_C4.WAV"), &wav).unwrap();

        let uvip = root.join("Presets.ufs/Solo.uvip");
        let xml = r#"<UVI4><Program Name="Solo Violin"><Layers><Layer Name="L1"><Keygroups><Keygroup Name="KG1" LowKey="48" HighKey="72"><Oscillators><SamplePlayer SamplePath="..\samples\strings\violin_c4.wav" BaseNote="60"/></Oscillators></Keygroup></Keygroups></Layer></Layers></Program></UVI4>"#;
        std::fs::write(&uvip, xml).unwrap();

        let inst = load(&uvip).unwrap();
        assert_eq!(inst.name, "Solo Violin");
        assert_eq!(inst.samples.len(), 1);
        assert_eq!(inst.samples[0].frames, 100);
        assert_eq!(inst.samples[0].rate, 48_000);
        assert!(
            inst.diagnostics
                .iter()
                .all(|d| d.impact != ir::Impact::Broken)
        );

        let mut collector = ScanCollector::default();
        Uvi.scan(&root, &mut collector).unwrap();
        assert_eq!(collector.entries.len(), 1);
        assert_eq!(collector.entries[0].protection, ProtectionStatus::Open);
        assert_eq!(collector.entries[0].path, uvip);

        let mut registry = Registry::new();
        registry.register(Uvi);
        assert_eq!(
            registry.probe_protection(&uvip).unwrap(),
            ProtectionStatus::Open
        );
        let mut notes = kontra_format::Notes::default();
        let options = kontra_format::LoadOptions::default();
        let mut cx = LoadCx::new(&mut notes, &options);
        assert_eq!(registry.load(&uvip, &mut cx).unwrap().name, "Solo Violin");
        std::fs::create_dir_all(root.join("Responses/Nested")).unwrap();
        std::fs::write(root.join("Responses/Room.wav"), &wav).unwrap();
        std::fs::write(root.join("Responses/Nested/Hall.WAV"), &wav).unwrap();
        std::fs::write(
            &uvip,
            r#"<Program><Scripts><ScriptProcessor Bypass="0"><script><![CDATA[-- loadImpulse]]></script></ScriptProcessor></Scripts><Auxs><AuxEffect Name="Aux0" Bypass="0" Gain="1"><Inserts><Convolver Bypass="0" Dry="0" Wet="1" SamplePath="$/Responses/Room.wav"/></Inserts></AuxEffect></Auxs></Program>"#,
        )
        .unwrap();
        let scripted = registry.load(&uvip, &mut cx).unwrap();
        assert!(scripted.responses.iter().any(|(name, _)| name == "hall"));

        std::fs::remove_file(&uvip).unwrap();
        assert!(matches!(
            registry.load(&uvip, &mut cx),
            Err(FormatError::NotFound { .. })
        ));
        std::fs::write(&uvip, "<NotAProgram/>").unwrap();
        assert!(matches!(
            registry.load(&uvip, &mut cx),
            Err(FormatError::Malformed { .. })
        ));

        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn locked_ufs_bank_without_verifiable_content_reports_pace_ilok_protection() {
        let root = std::env::temp_dir().join(format!("kontra-uvi-locked-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let bank_path = root.join("Locked.ufs");

        let mut bytes = vec![0u8; 320];
        bytes[..4].copy_from_slice(b"UFS2");
        bytes[4..8].copy_from_slice(&3u32.to_le_bytes());
        bytes[8..24].fill(7);
        bytes[48..54].copy_from_slice(b"Locked");
        bytes[304] = 0;

        let mut payload = vec![0u8; 289];
        payload[..4].copy_from_slice(&0x6758_50e4u32.to_le_bytes());
        payload[4..14].copy_from_slice(b"patch.uvip");
        payload[260..268].copy_from_slice(&16u64.to_le_bytes());
        payload[268..276].copy_from_slice(&320u64.to_le_bytes());
        payload[276] = 9; // Protection::Unknown(9)
        bytes.extend_from_slice(&(payload.len() as u64).to_le_bytes());
        bytes.extend_from_slice(&payload);
        let size = bytes.len() as u64;
        bytes[32..40].copy_from_slice(&size.to_le_bytes());
        std::fs::write(&bank_path, &bytes).unwrap();

        let status = inspect_protection(&bank_path).unwrap();
        assert!(status.is_protected());
        assert_eq!(status.system(), Some(&ProtectionSystem::PaceIlok));

        let err = load(&bank_path).unwrap_err();
        assert!(err.protection().is_some_and(ProtectionStatus::is_protected));
        let fmt_err = FormatError::from(err);
        assert!(
            fmt_err
                .protection()
                .is_some_and(ProtectionStatus::is_protected)
        );

        #[cfg(unix)]
        {
            // Switch to the supported content mode so opening reaches the
            // cache stamp instead of rejecting an unknown protection mode.
            let path = root.join("OldTimestamp.ufs");
            bytes[320 + 8 + 276] = 2;
            std::fs::write(&path, &bytes).unwrap();
            std::fs::File::options()
                .write(true)
                .open(&path)
                .unwrap()
                .set_modified(std::time::UNIX_EPOCH - std::time::Duration::from_secs(1))
                .unwrap();
            let error = load(&path).unwrap_err();
            assert!(error.protection().is_none());
            assert_eq!(error.what, "bank cache metadata");
        }

        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn real_uvi_bank_loads_via_consolidated_header_prober_when_installed() {
        let Some(bank) = std::env::var_os("KONTRA_UVI_DIR")
            .map(PathBuf::from)
            .map(|d| d.join("VWinds - Flutes/VWinds-C_Flute.ufs"))
        else {
            return;
        };
        if !bank.is_file() {
            return;
        }
        assert_eq!(inspect_protection(&bank).unwrap(), ProtectionStatus::Open);
        let inst = load(&bank).unwrap();
        assert!(!inst.samples.is_empty());
        assert!(!inst.groups.is_empty());
        assert!(
            inst.diagnostics
                .iter()
                .all(|d| d.impact != ir::Impact::Broken),
            "unexpected broken diagnostics: {:?}",
            inst.diagnostics
        );
    }

    #[test]
    fn standalone_m5p_and_uvim_multi_load_all_parts_with_transforms() {
        let root = std::env::temp_dir().join(format!("kontra-uvi-multi-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("Samples")).unwrap();

        // Minimal 16-bit mono PCM WAV (16 frames).
        let mut wav = Vec::new();
        let data_bytes = 32u32;
        wav.extend_from_slice(b"RIFF");
        wav.extend_from_slice(&(36 + data_bytes).to_le_bytes());
        wav.extend_from_slice(b"WAVEfmt ");
        wav.extend_from_slice(&16u32.to_le_bytes());
        wav.extend_from_slice(&1u16.to_le_bytes());
        wav.extend_from_slice(&1u16.to_le_bytes());
        wav.extend_from_slice(&48_000u32.to_le_bytes());
        wav.extend_from_slice(&96_000u32.to_le_bytes());
        wav.extend_from_slice(&2u16.to_le_bytes());
        wav.extend_from_slice(&16u16.to_le_bytes());
        wav.extend_from_slice(b"data");
        wav.extend_from_slice(&data_bytes.to_le_bytes());
        wav.resize(wav.len() + data_bytes as usize, 0);
        std::fs::write(root.join("Samples/tone.wav"), &wav).unwrap();

        // 1. Standalone .m5p program.
        let m5p = root.join("MachFive.m5p");
        std::fs::write(
            &m5p,
            r#"<UVI4><Program Name="MachFive Patch"><Layers><Layer><Keygroups><Keygroup LowKey="0" HighKey="127">
              <Oscillators><SamplePlayer Bypass="0" SamplePath="$/Samples/tone.wav"/></Oscillators>
            </Keygroup></Keygroups></Layer></Layers></Program></UVI4>"#,
        )
        .unwrap();
        assert!(is_uvi(&m5p));
        let inst_m5p = load(&m5p).unwrap();
        assert_eq!(inst_m5p.name, "MachFive Patch");
        assert_eq!(inst_m5p.groups.len(), 1);
        assert_eq!(inst_m5p.samples.len(), 1);

        // 2. Standalone .uvim multi with 2 inline parts + 1 ProgramPath part.
        let uvim = root.join("Split.uvim");
        std::fs::write(
            &uvim,
            r#"<UVI4><Multi Name="Orch Split"><Parts>
              <Part Name="Bass" LowKey="0" HighKey="59" Gain="0.5" Pan="-0.5">
                <Program Name="BassProg">
                  <Inserts><Gain Bypass="0" Volume="2"/></Inserts>
                  <Layers><Layer><Keygroups><Keygroup LowKey="0" HighKey="127">
                    <Oscillators><SamplePlayer Bypass="0" SamplePath="$/Samples/tone.wav"/></Oscillators>
                  </Keygroup></Keygroups></Layer></Layers>
                </Program>
              </Part>
              <Part Name="Lead" LowKey="60" HighKey="127" TransposeSemiTones="12" Pan="0.5">
                <Program Name="LeadProg">
                  <Layers><Layer><Keygroups><Keygroup LowKey="0" HighKey="127">
                    <Oscillators><SamplePlayer Bypass="0" SamplePath="$/Samples/tone.wav"/></Oscillators>
                  </Keygroup></Keygroups></Layer></Layers>
                </Program>
              </Part>
              <Part Name="External" ProgramPath="MachFive.m5p" Mute="1"/>
            </Parts></Multi></UVI4>"#,
        )
        .unwrap();
        assert!(is_uvi(&uvim));
        let mut collector = ScanCollector::default();
        Uvi.scan(&root, &mut collector).unwrap();
        assert_eq!(collector.entries.len(), 2);

        let inst_multi = load(&uvim).unwrap();
        assert_eq!(inst_multi.name, "Orch Split");
        assert_eq!(inst_multi.groups.len(), 3);
        assert_eq!(inst_multi.groups[0].zones[0].keys, 0..=59);
        assert_eq!(inst_multi.groups[1].zones[0].keys, 60..=127);
        assert_eq!(inst_multi.groups[1].tune, 12.0);
        // Muted part 3 stays in IR silenced.
        assert_eq!(inst_multi.groups[2].volume_db, -200.0);
        assert!(inst_multi.groups[2].muted);
        // Part 1's program insert was isolated onto a dedicated bus so it doesn't bleed into Part 2.
        assert!(inst_multi.inserts.is_empty());
        assert!(
            inst_multi
                .diagnostics
                .iter()
                .all(|d| d.impact != ir::Impact::Broken),
            "unexpected broken diagnostics: {:?}",
            inst_multi.diagnostics
        );

        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    #[ignore = "requires KONTRA_UVI_CORPUS_DIR pointing to local UVI soundbanks"]
    fn installed_uvi_corpus_opens_fast_and_loads_cleanly() {
        let Some(root) = std::env::var_os("KONTRA_UVI_CORPUS_DIR") else {
            return;
        };
        let mut banks = Vec::new();
        let mut stack = vec![PathBuf::from(root)];
        while let Some(dir) = stack.pop() {
            for entry in std::fs::read_dir(&dir).into_iter().flatten().flatten() {
                let p = entry.path();
                if p.is_dir() {
                    stack.push(p);
                } else if p.extension().is_some_and(|e| e.eq_ignore_ascii_case("ufs")) {
                    banks.push(p);
                }
            }
        }
        banks.sort();
        assert!(!banks.is_empty(), "no .ufs banks found");
        let ns = uvi_file::access::Namespaces::native();
        let mut total_programs = 0usize;
        let mut total_members = 0usize;
        let mut ao_open_ms = None;
        for bank_path in &banks {
            let name = bank_path
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default();
            let t0 = std::time::Instant::now();
            let ufs = uvi_file::ufs::Ufs::open(bank_path).unwrap();
            let dir = ufs
                .decode_directory_tree_lazy(&ns.metadata, |n| {
                    n.rsplit_once('.').is_some_and(|(_, ext)| {
                        ["wav", "flac", "aif", "aiff", "ogg"]
                            .iter()
                            .any(|a| ext.eq_ignore_ascii_case(a))
                    })
                })
                .unwrap();
            let tree_ms = t0.elapsed().as_secs_f64() * 1000.0;

            let t1 = std::time::Instant::now();
            let bank = bank::Bank::open(bank_path).unwrap();
            let open_ms = t1.elapsed().as_secs_f64() * 1000.0;
            if name.contains("Augmented Orchestra") {
                ao_open_ms = Some((tree_ms, open_ms));
            }
            let (progs, prot) = inspect_programs(bank_path).unwrap();
            assert_eq!(prot, ProtectionStatus::Open, "{name} expected Open");
            assert!(!progs.is_empty(), "{name} has no programs");
            total_programs += progs.len();
            total_members += dir.files.len();

            // Load first program from each bank to prove end-to-end decoding + translation.
            let t2 = std::time::Instant::now();
            let first = bank_path.join(&progs[0]);
            let inst = load(&first).unwrap();
            let load_ms = t2.elapsed().as_secs_f64() * 1000.0;
            assert!(!inst.groups.is_empty(), "{name}: no groups in {}", progs[0]);
            let broken: Vec<_> = inst
                .diagnostics
                .iter()
                .filter(|d| d.impact == ir::Impact::Broken)
                .collect();
            assert!(broken.is_empty(), "{name}: broken diagnostics: {broken:?}");
            drop(bank);
            println!(
                "ok\t{name}\tmembers={}\tprograms={}\ttree_ms={tree_ms:.1}\topen_ms={open_ms:.1}\tload_ms={load_ms:.1}",
                dir.files.len(),
                progs.len()
            );
        }
        println!(
            "SUMMARY: banks={} members={} programs={} ao={ao_open_ms:?}",
            banks.len(),
            total_members,
            total_programs
        );
        if let Some((tree_ms, open_ms)) = ao_open_ms {
            assert!(
                tree_ms < 2000.0 && open_ms < 2000.0,
                "Augmented Orchestra open exceeded 2s budget: tree={tree_ms:.1}ms open={open_ms:.1}ms"
            );
        }
    }

    #[test]
    fn standalone_uvip_resources_reads_disk_images_and_external_script_path() {
        let root =
            std::env::temp_dir().join(format!("kontra-uvi-standalone-res-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("Samples")).unwrap();
        std::fs::create_dir_all(root.join("Scripts")).unwrap();
        std::fs::create_dir_all(root.join("Images")).unwrap();

        let png_stub = b"\x89PNG\r\n\x1a\nFAKEPNGDATA";
        std::fs::write(root.join("Images/bg.png"), png_stub).unwrap();
        std::fs::write(
            root.join("Scripts/ui.lua"),
            r#"makePerformanceView(); setSize(640, 400); setBackground("../Images/bg.png")"#,
        )
        .unwrap();
        let uvip = root.join("Synth.uvip");
        let xml = r#"<UVI4><Program Name="Synth"><EventProcessors><ScriptProcessor Name="Main" Bypass="0"><Properties ScriptPath="$/Scripts/ui.lua"/></ScriptProcessor></EventProcessors></Program></UVI4>"#;
        std::fs::write(&uvip, xml).unwrap();

        let inst = load(&uvip).unwrap();
        assert_eq!(inst.scripts.len(), 1);
        assert!(
            inst.scripts[0].source.contains("makePerformanceView"),
            "external ScriptPath script was not loaded: {:?}",
            inst.scripts[0].source
        );
        let dir_mod = inst.scripts[0]
            .data
            .iter()
            .find(|(n, _)| n == "__dir.lua")
            .map(|(_, b)| String::from_utf8_lossy(b).into_owned());
        assert_eq!(dir_mod.as_deref(), Some(r#"return "Scripts""#));

        let res = Resources::open(&uvip);
        assert_eq!(
            res.read_from(Some("Scripts"), "../Images/bg.png")
                .as_deref(),
            Some(png_stub.as_slice())
        );
        assert_eq!(
            res.read("$/Images/bg.png").as_deref(),
            Some(png_stub.as_slice())
        );

        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn parse_macro_page_extracts_authored_and_auto_grid_falcon_macros() {
        let xml = r##"<UVI4>
            <Program Name="Pad" DisplayName="Warm Pad">
                <Properties CustomImage="$/Art/bg.png" BackgroundColour="#101820" PanelWidth="800" PanelHeight="500"/>
                <ControlSignalSources>
                    <ConstantModulation Name="Macro 1" DisplayName="Cutoff" Public="1" Value="0.6" X="30" Y="40" Width="64" Height="64" Style="Knob" Unit="Hertz"/>
                    <ConstantModulation Name="Macro 2" DisplayName="Drive" Public="1" Bipolar="1" Value="-0.25" Style="Slider"/>
                    <ConstantModulation Name="Macro 3" DisplayName="Hidden" Visible="0" Value="0.5"/>
                </ControlSignalSources>
                <InfoPage>
                    <Label Name="Title" Text="Warm Pad" X="20" Y="8" Width="200" Height="24"/>
                </InfoPage>
            </Program>
        </UVI4>"##;
        let page = parse_macro_page(xml).expect("macro page");
        assert_eq!(page.name, "Warm Pad");
        assert_eq!(page.width, 800.0);
        assert!(page.height >= 500.0);
        assert_eq!(page.background.as_deref(), Some("$/Art/bg.png"));
        assert_eq!(page.colour.as_deref(), Some("#101820"));
        assert_eq!(page.controls.len(), 3, "hidden macro excluded");
        assert_eq!(page.controls[0].rect, [30.0, 40.0, 64.0, 64.0]);
        assert_eq!(page.controls[0].style, MacroStyle::Knob);
        assert_eq!(page.controls[1].style, MacroStyle::Slider);
        assert!(page.controls[1].bipolar);
        assert_eq!((page.controls[1].min, page.controls[1].max), (-1.0, 1.0));
        assert!(page.controls[1].rect[0] > 0.0 && page.controls[1].rect[2] > 0.0);
        assert_eq!(page.controls[2].style, MacroStyle::Label);
    }

    #[test]
    fn parse_macro_page_resolves_infopage_nested_containers_layer_macros_and_deduplicates() {
        let xml = r##"<UVI4>
            <Program Name="Synth">
                <ControlSignalSources>
                    <ConstantModulation Name="Macro 1" DisplayName="Cutoff" Public="1" Value="0.6" Unit="Hertz"/>
                    <ConstantModulation Name="Internal" DisplayName="Unexposed" Public="0" Value="0.2" X="10" Y="10"/>
                </ControlSignalSources>
                <Modulators>
                    <ConstantModulation Name="Macro 2" DisplayName="Reso" Public="1" Value="0.3"/>
                </Modulators>
                <Layers>
                    <Layer Name="Layer 1">
                        <ControlSignalSources>
                            <ConstantModulation Name="LayerTone" DisplayName="Tone" Public="1" Value="0.8"/>
                        </ControlSignalSources>
                    </Layer>
                </Layers>
                <InfoPage Width="640" Height="400">
                    <Group X="20" Y="30">
                        <Panel X="10" Y="5">
                            <Knob Name="CutoffKnob" Connection="Macro 1" X="12" Y="14" Width="64" Height="64"
                                CustomImage="$/Art/knob_strip.png" NumFrames="32" RectanglePlacement="768"/>
                        </Panel>
                        <Tab X="100" Y="0">
                            <Slider Name="LayerSlider" Target="LayerTone" X="8" Y="10" Width="28" Height="100"/>
                        </Tab>
                    </Group>
                </InfoPage>
            </Program>
        </UVI4>"##;

        let page = parse_macro_page(xml).expect("macro page");
        // Non-Public "Internal" macro must NOT be exposed on scriptless program.
        assert!(
            !page.controls.iter().any(|c| c.name == "Internal"),
            "non-Public macro on scriptless program must not be exposed"
        );
        // "Macro 1" is bound by InfoPage CutoffKnob, so auto-grid Macro 1 must be deduplicated.
        assert_eq!(
            page.controls.iter().filter(|c| c.index == 0).count(),
            1,
            "Macro 1 must not be duplicated between ConstantModulation and InfoPage"
        );
        // "Macro 2" lives in <Modulators> after 2 elements in <ControlSignalSources>, so slot_idx = 2 (NOT reset to 0).
        let macro2 = page
            .controls
            .iter()
            .find(|c| c.name == "Macro 2")
            .expect("Macro 2");
        assert_eq!(
            macro2.index, 2,
            "slot_idx must not reset across ControlSignalSources/Modulators"
        );

        // Nested InfoPage CutoffKnob gets live macro ID 0, accumulated offsets, frames=32, placement=768.
        let cutoff = page
            .controls
            .iter()
            .find(|c| c.name == "CutoffKnob")
            .expect("nested CutoffKnob");
        assert_eq!(cutoff.index, 0);
        assert_eq!(cutoff.rect, [42.0, 49.0, 64.0, 64.0]);
        assert_eq!(cutoff.frames, 32);
        assert_eq!(cutoff.placement, Some(768));
        assert!(
            (cutoff.value - 0.6).abs() < 1e-6,
            "inherits value from Macro 1"
        );

        // Nested Tab LayerSlider resolves layer 0 slot 0 -> macro ID 128*(1+0)+0 = 128, deduplicated!
        let layer_ctrl: Vec<_> = page.controls.iter().filter(|c| c.index == 128).collect();
        assert_eq!(layer_ctrl.len(), 1, "layer macro must be deduplicated");
        assert_eq!(layer_ctrl[0].name, "LayerSlider");
        assert_eq!(layer_ctrl[0].rect, [128.0, 40.0, 28.0, 100.0]);
    }

    #[test]
    fn bank_open_cached_deduplicates_opens_for_same_ufs() {
        let Some(bank_path) = std::env::var_os("KONTRA_UVI_DIR")
            .map(PathBuf::from)
            .map(|d| d.join("VWinds - Flutes/VWinds-C_Flute.ufs"))
        else {
            return;
        };
        if !bank_path.is_file() {
            return;
        }
        let _r1 = Resources::open(&bank_path.join("dummy.uvip"));
        let after_first = bank_open_count();
        let _r2 = Resources::open(&bank_path.join("dummy.uvip"));
        let _r3 = RuntimeLibrary::open(&bank_path.join("dummy.uvip"));
        assert_eq!(
            bank_open_count(),
            after_first,
            "subsequent opens of unchanged UFS bank must hit process cache"
        );
    }
}
