//! [`Toontrack`]: the [`Format`] that loads `.s20` projects and `.sd3p`
//! presets with the library they name.

use std::fs::File;
use std::path::{Path, PathBuf};

use kontra_format::{
    Confidence, EntryRef, Format, FormatError, FormatId, LoadCx, Notes, ProtectionStatus,
    ScanEntry, ScanSink, scan_dir,
};
use kontra_ir as ir;

use crate::config::{self, Unknowns};
use crate::kit::{self, LibraryConf};
use crate::library::{self, Library};
use crate::translate::{self, Sound};
use crate::{bank, stats, text};

/// Superior Drummer / EZdrummer presets, for [`kontra_format::Registry`].
#[derive(Clone, Copy, Debug, Default)]
pub struct Toontrack;

impl Toontrack {
    pub const ID: FormatId = FormatId::Toontrack;
}

/// Preset extensions: SD2 projects and SD3 presets.
pub const EXTENSIONS: &[&str] = &["s20", "sd3p"];

fn is_preset(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| EXTENSIONS.iter().any(|x| e.eq_ignore_ascii_case(x)))
}

/// Where libraries are looked for beside a preset's own folders: each
/// root, its children and grandchildren (`…/Toontrack/Superior Drummer 3/SL-X`).
/// `KONTRA_TOONTRACK_PATH` (path list) comes first.
#[must_use]
pub fn library_roots() -> Vec<PathBuf> {
    let mut roots: Vec<PathBuf> = std::env::var_os("KONTRA_TOONTRACK_PATH")
        .map(|v| std::env::split_paths(&v).collect())
        .unwrap_or_default();
    roots.push(PathBuf::from(r"C:\ProgramData\Toontrack"));
    roots.push(PathBuf::from("/Library/Application Support/Toontrack"));
    if let Some(home) = std::env::var_os("HOME").map(PathBuf::from) {
        roots.push(home.join(".wine/drive_c/ProgramData/Toontrack"));
    }
    roots
}

fn children(dir: &Path) -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.is_dir())
        .collect();
    out.sort();
    out
}

fn names_library(dir: &Path, id: &str) -> bool {
    library::is_library(dir) && Library::open(dir).is_ok_and(|l| l.name.id.eq_ignore_ascii_case(id))
}

/// The folder of the library `id` (`SL-AVATAR`): a library among the
/// preset's ancestors (a project in the library's `SampleProjs`), their
/// children, or under [`library_roots`].
#[must_use]
pub fn find_library(preset: &Path, id: &str, roots: &[PathBuf]) -> Option<PathBuf> {
    for a in preset.ancestors().skip(1).take(4) {
        if names_library(a, id) {
            return Some(a.to_path_buf());
        }
        if let Some(c) = children(a).into_iter().find(|c| names_library(c, id)) {
            return Some(c);
        }
    }
    for root in roots {
        for dir in std::iter::once(root.clone()).chain(children(root)) {
            if names_library(&dir, id) {
                return Some(dir);
            }
            if let Some(c) = children(&dir).into_iter().find(|c| names_library(c, id)) {
                return Some(c);
            }
        }
    }
    None
}

/// Reads and translates the preset at `path`, its library found among
/// `roots` (see [`find_library`]); notes land in the instrument's diagnostics.
///
/// # Errors
/// The preset is unreadable or malformed, or its library is missing (the
/// error names the library).
pub fn load(path: &Path, roots: &[PathBuf]) -> Result<ir::Instrument, FormatError> {
    let bytes = std::fs::read(path).map_err(|e| io_error(path, e))?;
    let nodes = text::parse_bytes(&bytes)
        .map_err(|e| FormatError::malformed(path, "toontrack preset", e.to_string()))?;
    let mut unknown = Unknowns::default();
    let preset = config::preset(&nodes, &mut unknown);
    if preset.soundlib.is_empty() {
        return Err(FormatError::malformed(
            path,
            "toontrack preset",
            "names no soundlib",
        ));
    }
    let dir = find_library(path, &preset.soundlib, roots).ok_or_else(|| {
        FormatError::not_found(
            path,
            format!("Toontrack library {} is not installed", preset.soundlib),
        )
    })?;
    let lib = Library::open(&dir).map_err(|e| io_error(&dir, e))?;
    let conf = LibraryConf::read(&lib)
        .map_err(|e| FormatError::malformed(&dir, "toontrack library config", e))?;
    let stats_path = dir.join("Sounds/soundstats");
    let stats_text = std::fs::read(&stats_path).map_err(|e| io_error(&stats_path, e))?;
    let stats = stats::parse(&String::from_utf8_lossy(&stats_text))
        .map_err(|e| FormatError::malformed(&stats_path, "soundstats", e.to_string()))?;
    let mut files = Vec::new();
    let mut banks = Vec::new();
    for p in library::banks(&dir) {
        let f = File::open(&p).map_err(|e| io_error(&p, e))?;
        let b = bank::read(&f)
            .map_err(|e| FormatError::malformed(&p, "toontrack bank", e.to_string()))?;
        files.push(f);
        banks.push((p, b));
    }
    let sound = Sound { stats, banks };
    let mut kit = kit::build(&conf, &preset);
    kit.unknown.0.extend(unknown.0);
    let mut notes = Notes::default();
    for (p, b) in &sound.banks {
        if b.offset_mismatches > 0 {
            notes.add(
                ir::Impact::Latent,
                "bank offsets disagree with sizes",
                format!("{}: {}", p.display(), b.offset_mismatches),
            );
        }
    }
    let mut head = |i: usize, t: &bank::Take| match files.get(i) {
        Some(f) => bank::head(f, t.offset, t.size),
        None => Err(std::io::Error::other("no such bank")),
    };
    let mut inst = translate::translate(&kit, &sound, &mut head, &mut notes);
    inst.name = path
        .file_stem()
        .map_or_else(String::new, |s| s.to_string_lossy().into_owned());
    inst.source_path = Some(path.to_path_buf());
    inst.library_path = Some(dir);
    inst.diagnostics = notes.finish();
    Ok(inst)
}

fn io_error(path: &Path, e: std::io::Error) -> FormatError {
    if e.kind() == std::io::ErrorKind::NotFound {
        FormatError::not_found(path, e.to_string())
    } else {
        FormatError::io(path, e)
    }
}

impl Format for Toontrack {
    fn id(&self) -> FormatId {
        Self::ID
    }

    fn sniff(&self, path: &Path, head: &[u8]) -> Confidence {
        let text = kontra_format::head_text(head).trim_start();
        let looks = text.starts_with("#V ") || text.starts_with("SAMPLER {");
        match (is_preset(path), looks) {
            (true, true) => Confidence::Exact,
            (true, false) => Confidence::Extension,
            // The text is too plain to claim a file by content alone.
            (false, _) => Confidence::None,
        }
    }

    fn scan(&self, root: &Path, out: &mut dyn ScanSink) -> Result<(), FormatError> {
        scan_dir(root, out, |path, sink| {
            if is_preset(path) {
                sink.entry(ScanEntry {
                    format: Self::ID,
                    path: path.to_path_buf(),
                    name: path
                        .file_stem()
                        .map_or_else(String::new, |s| s.to_string_lossy().into_owned()),
                    protection: ProtectionStatus::Open,
                });
            }
        })
    }

    fn load(&self, entry: &EntryRef, cx: &mut LoadCx<'_>) -> Result<ir::Instrument, FormatError> {
        let inst = load(&entry.full_path(), &library_roots())?;
        cx.diag.record_diagnostics(&inst.diagnostics);
        Ok(inst)
    }
}
