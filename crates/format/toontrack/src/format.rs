//! [`Toontrack`]: the [`Format`] that loads `.s20` projects and `.sd3p`
//! presets with the library they name.

use std::collections::{BTreeMap, HashMap};
use std::fs::File;
use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock, Mutex, PoisonError};
use std::time::SystemTime;

use kontra_format::{
    Confidence, EntryRef, Format, FormatError, FormatId, LoadCx, Notes, ProtectionStatus,
    ScanEntry, ScanSink, scan_dir,
};
use kontra_ir as ir;

use crate::config::{self, Unknowns};
use crate::kit::{self, LibraryConf};
use crate::layout::{self, KitLayout};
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

/// Whether `path` has a Toontrack preset extension (`.s20` or `.sd3p`).
#[must_use]
pub fn is_preset(path: &Path) -> bool {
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

/// Parsed preset + resolved library directory.
fn read_preset(
    path: &Path,
    roots: &[PathBuf],
    overrides: &BTreeMap<String, String>,
) -> Result<(config::Preset, Unknowns, PathBuf), FormatError> {
    let bytes = std::fs::read(path).map_err(|e| io_error(path, e))?;
    let nodes = text::parse_bytes(&bytes)
        .map_err(|e| FormatError::malformed(path, "toontrack preset", e.to_string()))?;
    let mut unknown = Unknowns::default();
    let mut preset = config::preset(&nodes, &mut unknown);
    if preset.soundlib.is_empty() {
        return Err(FormatError::malformed(
            path,
            "toontrack preset",
            "names no soundlib",
        ));
    }
    kit::apply_overrides(&mut preset, overrides);
    let dir = find_library(path, &preset.soundlib, roots).ok_or_else(|| {
        FormatError::not_found(
            path,
            format!("Toontrack library {} is not installed", preset.soundlib),
        )
    })?;
    Ok((preset, unknown, dir))
}

/// Cached immutable library configs, bank indexes, and take headers, so
/// swapping a drum re-translates only the changed kit without re-scanning
/// `soundstats` or every `.obw` `oidx` table.
struct CachedLibrary {
    stamp: (Option<SystemTime>, u64, usize),
    conf: LibraryConf,
    sound: Sound,
    heads: Mutex<HashMap<(usize, u64, u64), bank::Head>>,
}

static LIBRARY_CACHE: LazyLock<Mutex<HashMap<PathBuf, Arc<CachedLibrary>>>> =
    LazyLock::new(Mutex::default);

fn library_stamp(dir: &Path) -> (Option<SystemTime>, u64, usize) {
    let meta = std::fs::metadata(dir.join("Sounds/soundstats")).ok();
    let bank_count = library::banks(dir).len();
    (
        meta.as_ref().and_then(|m| m.modified().ok()),
        meta.map_or(0, |m| m.len()),
        bank_count,
    )
}

fn open_cached_library(dir: &Path) -> Result<Arc<CachedLibrary>, FormatError> {
    let stamp = library_stamp(dir);
    {
        let guard = LIBRARY_CACHE.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(hit) = guard.get(dir)
            && hit.stamp == stamp
        {
            return Ok(Arc::clone(hit));
        }
    }
    let lib = Library::open(dir).map_err(|e| io_error(dir, e))?;
    let conf = LibraryConf::read(&lib)
        .map_err(|e| FormatError::malformed(dir, "toontrack library config", e))?;
    let stats_path = dir.join("Sounds/soundstats");
    let stats_text = std::fs::read(&stats_path).map_err(|e| io_error(&stats_path, e))?;
    let stats = stats::parse(&String::from_utf8_lossy(&stats_text))
        .map_err(|e| FormatError::malformed(&stats_path, "soundstats", e.to_string()))?;
    let mut banks = Vec::new();
    for p in library::banks(dir) {
        let f = File::open(&p).map_err(|e| io_error(&p, e))?;
        let b = bank::read(&f)
            .map_err(|e| FormatError::malformed(&p, "toontrack bank", e.to_string()))?;
        banks.push((p, b));
    }
    let cached = Arc::new(CachedLibrary {
        stamp,
        conf,
        sound: Sound { stats, banks },
        heads: Mutex::new(HashMap::new()),
    });
    let mut guard = LIBRARY_CACHE.lock().unwrap_or_else(PoisonError::into_inner);
    if guard.len() >= 4 {
        guard.clear();
    }
    guard.insert(dir.to_path_buf(), Arc::clone(&cached));
    Ok(cached)
}

/// Everything a UI frontend needs to draw and edit a preset's kit view.
#[derive(Clone, Debug)]
pub struct KitView {
    pub library_dir: PathBuf,
    pub conf: LibraryConf,
    pub kit: kit::Kit,
    pub layout: Option<KitLayout>,
}

/// Reads the kit structure and `KitLayout` for `path` (with optional load-time
/// overrides), without touching `.obw` sound banks.
///
/// # Errors
/// When the preset or library configs cannot be read.
pub fn inspect_kit(
    path: &Path,
    roots: &[PathBuf],
    overrides: &BTreeMap<String, String>,
) -> Result<KitView, FormatError> {
    let (preset, unknown, dir) = read_preset(path, roots, overrides)?;
    let lib = Library::open(&dir).map_err(|e| io_error(&dir, e))?;
    let conf = LibraryConf::read(&lib)
        .map_err(|e| FormatError::malformed(&dir, "toontrack library config", e))?;
    let mut kit = kit::build(&conf, &preset);
    kit.unknown.0.extend(unknown.0);
    let layout = layout::read_layout(&dir);
    Ok(KitView {
        library_dir: dir,
        conf,
        kit,
        layout,
    })
}

/// Reads and translates the preset at `path`, its library found among
/// `roots` (see [`find_library`]); notes land in the instrument's diagnostics.
///
/// # Errors
/// The preset is unreadable or malformed, or its library is missing (the
/// error names the library).
pub fn load(path: &Path, roots: &[PathBuf]) -> Result<ir::Instrument, FormatError> {
    load_with_options(path, roots, &BTreeMap::new())
}

/// Like [`load`], applying load-time option `overrides` (`"drum.<Position>" -> "<code|>"`).
///
/// # Errors
/// Same as [`load`].
pub fn load_with_options(
    path: &Path,
    roots: &[PathBuf],
    overrides: &BTreeMap<String, String>,
) -> Result<ir::Instrument, FormatError> {
    let (preset, unknown, dir) = read_preset(path, roots, overrides)?;
    let cached = open_cached_library(&dir)?;
    let mut files: Vec<Option<File>> = (0..cached.sound.banks.len()).map(|_| None).collect();
    let mut kit = kit::build(&cached.conf, &preset);
    kit.unknown.0.extend(unknown.0);
    let mut notes = Notes::default();
    for (p, b) in &cached.sound.banks {
        if b.offset_mismatches > 0 {
            notes.add(
                ir::Impact::Latent,
                "bank offsets disagree with sizes",
                format!("{}: {}", p.display(), b.offset_mismatches),
            );
        }
    }
    let mut head = |i: usize, t: &bank::Take| {
        let key = (i, t.offset, t.size);
        {
            let guard = cached.heads.lock().unwrap_or_else(PoisonError::into_inner);
            if let Some(&h) = guard.get(&key) {
                return Ok(h);
            }
        }
        let slot = files
            .get_mut(i)
            .ok_or_else(|| std::io::Error::other("no such bank"))?;
        let file = match slot {
            Some(f) => f,
            None => {
                let p = &cached
                    .sound
                    .banks
                    .get(i)
                    .ok_or_else(|| std::io::Error::other("no such bank"))?
                    .0;
                slot.insert(File::open(p)?)
            }
        };
        let h = bank::head(file, t.offset, t.size)?;
        cached
            .heads
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(key, h);
        Ok(h)
    };
    let mut inst = translate::translate(&kit, &cached.sound, &mut head, &mut notes);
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
        let inst = load_with_options(&entry.full_path(), &library_roots(), &cx.options.overrides)?;
        cx.diag.record_diagnostics(&inst.diagnostics);
        Ok(inst)
    }
}
