//! Where the player's libraries are, what they are called and what they
//! hold: the browser's data, found by naming a folder and nothing else.

pub mod discover;
pub mod index;
#[cfg(feature = "compat")]
pub mod kontakt;
pub mod presets;
pub mod selector;

mod cache;
mod folder;
mod name;
mod prefs;

use std::collections::{BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Mutex, MutexGuard, PoisonError};

pub use cache::Cache;
pub use folder::{Folder, natural};
pub use index::{identity, stale};
pub use kontra_format::{ProtectionStatus, ProtectionSystem};
pub use name::{clean_name, product};
pub use prefs::{Prefs, normalize_roots};

/// A folder or `.ufs` bank the player added.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Root {
    pub path: PathBuf,
    /// The folder is one library, rather than holding libraries.
    #[serde(default)]
    pub single: bool,
    /// Found by [`discover`], not added by the player; never saved.
    #[serde(skip)]
    pub auto: bool,
}

impl Root {
    /// Returns `true` when library directory `dir` falls within this root's scope.
    ///
    /// Single-library roots match only the exact root path; folder roots match
    /// component-wise descendants. Checks lexically normalized components first
    /// (preserving offline/missing paths and symlinked children without per-entry
    /// syscalls) and falls back to the root's canonical identity for symlinked roots.
    #[must_use]
    pub fn contains_path(&self, dir: &Path) -> bool {
        index::root_contains_library(self, dir)
    }
}

/// Which format family a discovered library belongs to.
#[non_exhaustive]
#[derive(
    Clone,
    Copy,
    Debug,
    Default,
    PartialEq,
    Eq,
    PartialOrd,
    Ord,
    Hash,
    serde::Serialize,
    serde::Deserialize,
)]
pub enum Format {
    /// KONTRA native `.kontra` instruments.
    Kontra,
    /// Open SFZ (`.sfz`) instrument libraries.
    Sfz,
    /// Open SoundFont 2/3 (`.sf2`, `.sf3`, `.sf2p`) banks and instruments.
    Sf2,
    /// Open Decent Sampler (`.dspreset`) libraries.
    DecentSampler,
    /// Open Hydrogen (`drumkit.xml`, `.h2drumkit`) drum kits.
    Hydrogen,
    /// Audio sample folders (WAV/FLAC/AIFF/OGG one-shots, loops, stems).
    Samples,
    /// Third-party compatibility: Kontakt (`.nki`/`.nkm`/`.nkb`/`.nksn`, `.nicnt`).
    #[default]
    Kontakt,
    /// Third-party compatibility: UVI (`.ufs`, `.uvip`/`.uvim`/`.m5p`).
    Uvi,
    /// Third-party compatibility: Superior Drummer / EZdrummer (SDX folders, `.s20`/`.sd3p`).
    Toontrack,
    /// Third-party compatibility: Ample Sound (`*_DBConfig.cf`, `.ascf`, `.acpf`).
    Ample,
}

impl Format {
    /// Short lowercase identifier for logs, caches, and filters.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Kontra => "kontra",
            Self::Sfz => "sfz",
            Self::Sf2 => "sf2",
            Self::DecentSampler => "decentsampler",
            Self::Hydrogen => "hydrogen",
            Self::Samples => "samples",
            Self::Kontakt => "kontakt",
            Self::Uvi => "uvi",
            Self::Toontrack => "toontrack",
            Self::Ample => "ample",
        }
    }

    /// Concise human-readable label for browser tabs, banners, and badges.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Kontra => "KONTRA",
            Self::Sfz => "SFZ",
            Self::Sf2 => "SoundFont",
            Self::DecentSampler => "Decent Sampler",
            Self::Hydrogen => "Hydrogen",
            Self::Samples => "Samples",
            Self::Kontakt => "Kontakt",
            Self::Uvi => "UVI",
            Self::Toontrack => "Toontrack",
            Self::Ample => "Ample",
        }
    }

    /// Human-readable label for browser tabs and badges.
    #[must_use]
    pub const fn display_name(self) -> &'static str {
        match self {
            Self::Kontra => "KONTRA",
            Self::Sfz => "SFZ",
            Self::Sf2 => "SoundFont 2",
            Self::DecentSampler => "Decent Sampler",
            Self::Hydrogen => "Hydrogen",
            Self::Samples => "Samples",
            Self::Kontakt => "Kontakt",
            Self::Uvi => "UVI",
            Self::Toontrack => "Toontrack",
            Self::Ample => "Ample",
        }
    }

    /// True when this format belongs to KONTRA's open/native core (not proprietary compat).
    #[must_use]
    pub const fn is_core(self) -> bool {
        matches!(
            self,
            Self::Kontra
                | Self::Sfz
                | Self::Sf2
                | Self::DecentSampler
                | Self::Hydrogen
                | Self::Samples
        )
    }
}

/// One library found.
#[derive(Clone, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct Library {
    /// Who it is, whatever folder it sits in ([`identity`]).
    pub id: String,
    /// Why it is not where the index last saw it; its presets stay listed.
    pub offline: Option<String>,
    /// Folders it was found in before, oldest first.
    pub moved_from: Vec<PathBuf>,
    /// Stamped folders (or bank file) with mtime: unchanged skips re-walking.
    pub stamps: Vec<(PathBuf, u128)>,
    /// Its folder, or the bank file for a loose `.ufs`.
    pub dir: PathBuf,
    /// Its name, unique among the catalog's libraries.
    pub name: String,
    pub vendor: String,
    pub format: Format,
    /// It has a `.nicnt`; otherwise it was recognised from its folders.
    pub registered: bool,
    /// Whether this library is open or guarded by DRM (e.g., PACE/iLok-locked UFS).
    pub protection: ProtectionStatus,
    /// Its instruments and snapshots, sorted naturally by path.
    pub presets: Vec<PathBuf>,
    /// How many multis (`.nkm`) it holds, among `presets`.
    pub multis: usize,
    /// Banner candidates, best first. Decoding and sizing are the viewer's.
    pub art: Vec<PathBuf>,
}

impl Library {
    /// Its instrument tree, with counts.
    #[must_use]
    pub fn tree(&self) -> Folder {
        Folder::tree(&self.dir, self.presets.iter().map(PathBuf::as_path))
    }
}

/// Something under a root that could not be read (or is DRM-protected), and why.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Issue {
    pub path: PathBuf,
    pub reason: String,
    pub protection: ProtectionStatus,
    /// The I/O error behind it, when there was one.
    pub kind: Option<std::io::ErrorKind>,
    /// True when the file is a recognized container whose format version or
    /// encoding is not supported (surfaced separately from corrupt parse errors).
    pub unsupported: bool,
}

/// Structured health state of a scanned library root.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum FolderHealth {
    /// Root exists and matched at least one library (or has not finished scanning yet).
    #[default]
    Ok,
    /// Root exists and was scanned, but matched zero libraries.
    Empty,
    /// Root path does not exist on disk.
    Missing,
    /// Root path could not be read due to OS permissions.
    PermissionDenied,
    /// Root scan failed with another I/O or format error.
    Error(String),
}

/// How one root's scan went.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RootStatus {
    pub path: PathBuf,
    pub auto: bool,
    /// Libraries catalogued from it (not counting duplicates).
    pub libraries: usize,
    /// Why the root itself could not be read.
    pub error: Option<Issue>,
    /// Its modification time when scanned ([`stale`]).
    pub stamp: Option<u128>,
    /// Files listed under it this scan.
    pub files: usize,
    /// Presets catalogued from it, by format, largest first.
    pub recognized: Vec<(&'static str, usize)>,
    /// Per-format `(format, libraries, patches)` breakdown for libraries under this root.
    pub format_counts: Vec<(Format, usize, usize)>,
    /// What was passed over, by reason.
    pub skipped: Vec<(&'static str, usize)>,
}

impl RootStatus {
    /// Structured health classification for UI badges without parsing prose.
    #[must_use]
    pub fn health(&self) -> FolderHealth {
        use std::io::ErrorKind;
        match &self.error {
            Some(e) => match e.kind {
                Some(ErrorKind::NotFound) => FolderHealth::Missing,
                Some(ErrorKind::PermissionDenied) => FolderHealth::PermissionDenied,
                _ => FolderHealth::Error(e.reason.clone()),
            },
            None if self.libraries == 0 => FolderHealth::Empty,
            None => FolderHealth::Ok,
        }
    }

    /// Total catalogued patches across all formats under this root.
    #[must_use]
    pub fn patches(&self) -> usize {
        self.format_counts.iter().map(|(_, _, p)| *p).sum()
    }

    /// One-line summary of the root's scan result.
    #[must_use]
    pub fn summary(&self) -> String {
        use std::io::ErrorKind;
        let head = match &self.error {
            Some(e) => {
                return match e.kind {
                    Some(ErrorKind::PermissionDenied) => "can't read: permission denied".into(),
                    Some(ErrorKind::NotFound) => "not found".into(),
                    _ => format!("can't read: {}", e.reason),
                };
            }
            None if self.libraries == 0 => "0 libraries \u{2014} nothing matched".to_owned(),
            None if self.libraries == 1 => "1 library found".to_owned(),
            None => format!("{} libraries found", self.libraries),
        };
        let list = |counts: &[(&str, usize)]| {
            counts
                .iter()
                .map(|(k, n)| format!("{k} {n}"))
                .collect::<Vec<_>>()
                .join(", ")
        };
        let mut parts = vec![head];
        let presets: usize = self.recognized.iter().map(|(_, n)| n).sum();
        if presets > 0 {
            parts.push(format!("presets {presets} ({})", list(&self.recognized)));
        }
        if self.files > 0 {
            parts.push(format!("files listed {}", self.files));
        }
        if !self.skipped.is_empty() {
            parts.push(format!("skipped: {}", list(&self.skipped)));
        }
        parts.join(" \u{b7} ")
    }

    /// Actionable hint for an unreadable root (Flatpak override or mount hint).
    #[must_use]
    pub fn hint(&self, flatpak: Option<&str>) -> Option<String> {
        use std::io::ErrorKind;
        let kind = self.error.as_ref()?.kind?;
        if !matches!(kind, ErrorKind::PermissionDenied | ErrorKind::NotFound) {
            return None;
        }
        if let Some(app) = flatpak {
            return Some(discover::flatpak_hint(&self.path, app));
        }
        (kind == ErrorKind::PermissionDenied).then(|| {
            "Check the folder's permissions; an NTFS/exFAT drive needs mounting with \
             uid=<you> (or the permissions option)."
                .into()
        })
    }
}

/// Every library a scan found, sorted by name.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Catalog {
    pub libraries: Vec<Library>,
    pub issues: Vec<Issue>,
    /// Each root scanned, in order, and how it went.
    pub roots: Vec<RootStatus>,
}

impl Catalog {
    /// The library known as `id`.
    #[must_use]
    pub fn by_id(&self, id: &str) -> Option<&Library> {
        self.libraries.iter().find(|l| l.id == id)
    }

    /// The library `path` is in: the nearest library folder above it.
    #[must_use]
    pub fn of(&self, path: &Path) -> Option<&Library> {
        path.ancestors()
            .skip(1)
            .find_map(|at| self.libraries.iter().find(|l| l.dir == at))
    }
}

/// How far a scan is, and a way to stop it from another thread.
#[derive(Debug, Default)]
pub struct Progress {
    pub folders: AtomicUsize,
    pub found: AtomicUsize,
    pub cancel: AtomicBool,
    /// Files listed, and of those, files of other types.
    pub files: AtomicUsize,
    pub other: AtomicUsize,
    /// The root being walked now.
    pub root: Mutex<PathBuf>,
    /// Each library as it is catalogued, for incremental browser display.
    pub partial: Mutex<Vec<Library>>,
    /// Held while an instrument loads ([`Progress::pause`]).
    paused: (Mutex<bool>, std::sync::Condvar),
}

impl Progress {
    /// Whether the scan is canceled. While it is paused, waits first.
    fn canceled(&self) -> bool {
        let (paused, resume) = &self.paused;
        let _held = resume
            .wait_while(lock(paused), |p| *p && !self.cancel.load(Ordering::Relaxed))
            .unwrap_or_else(PoisonError::into_inner);
        self.cancel.load(Ordering::Relaxed)
    }

    /// Holds the scan at its next check while `on`, so an instrument load
    /// has the disk to itself.
    pub fn pause(&self, on: bool) {
        *lock(&self.paused.0) = on;
        self.paused.1.notify_all();
    }

    /// Stops the scan at its next check, paused or not.
    pub fn stop(&self) {
        self.cancel.store(true, Ordering::Relaxed);
        self.pause(false);
    }

    /// The libraries catalogued since the last call.
    pub fn take_partial(&self) -> Vec<Library> {
        std::mem::take(&mut lock(&self.partial))
    }

    fn catalogued(&self, library: &Library) {
        lock(&self.partial).push(library.clone());
    }
}

/// Lists a bank's programs as paths inside it, or says why it can't.
pub type Programs<'a> = &'a dyn Fn(&Path) -> Result<Vec<String>, String>;

/// Result of inspecting a bank (`.ufs` or `.sf2`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BankListing {
    pub presets: Vec<String>,
    pub protection: ProtectionStatus,
}

/// Failure inspecting a bank, separating DRM protection and unsupported format
/// versions from corrupt/I/O errors.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BankError {
    pub reason: String,
    pub protection: ProtectionStatus,
    pub unsupported: bool,
}

impl BankError {
    #[must_use]
    pub fn failed(reason: impl Into<String>) -> Self {
        let reason = reason.into();
        let protection = infer_protection(&reason);
        Self {
            reason,
            protection,
            unsupported: false,
        }
    }

    #[must_use]
    pub fn unsupported(reason: impl Into<String>) -> Self {
        Self {
            reason: reason.into(),
            protection: ProtectionStatus::Open,
            unsupported: true,
        }
    }

    #[must_use]
    pub fn protected(status: ProtectionStatus) -> Self {
        Self {
            reason: status.to_string(),
            protection: status,
            unsupported: false,
        }
    }
}

/// Lists a bank's programs with structured [`ProtectionStatus`] reporting.
pub type BankInspector<'a> = &'a dyn Fn(&Path) -> Result<BankListing, BankError>;

pub(crate) const PRESETS: &[&str] = &[
    "nki",
    "nkm",
    "nkb",
    "nksn",
    "uvip",
    "uvim",
    "m5p",
    "sfz",
    "dspreset",
    "h2drumkit",
    "kontra",
    "s20",
    "sd3p",
    "s3p",
    "s3m",
    "ezd",
    "ezp",
    "acpf",
    "aspreset",
    "amp",
];
/// Preset extensions belonging to open/native core formats (no proprietary compat).
pub(crate) const CORE_PRESETS: &[&str] = &["kontra", "sfz", "dspreset", "h2drumkit"];
/// Bank extensions belonging to open/native core formats.
pub(crate) const CORE_BANKS: &[&str] = &["sf2", "sf3"];
/// Open audio extensions scanned for [`Format::Samples`] folders (excludes proprietary `.ncw`).
pub(crate) const CORE_AUDIO: &[&str] = &["wav", "aif", "aiff", "flac", "ogg"];

/// Toontrack preset extensions, among [`PRESETS`].
const TOONTRACK_PRESETS: &[&str] = &["s20", "sd3p", "s3p", "s3m", "ezd", "ezp"];
/// Ample Sound fixed preset extensions, among [`PRESETS`].
const AMPLE_PRESETS: &[&str] = &["acpf", "aspreset", "amp"];

/// True when `ext` (case-insensitive, without leading dot) is an Ample Sound
/// preset extension: `.acpf`, `.aspreset`, `.amp`, or `*.a*state` (`.agmstate`,
/// `.agvcstate`, `.amhstate`, `.ampstate`, `.agfstate`, `.agtstate`,
/// `.agpfstate`, etc.).
#[must_use]
pub fn is_ample_preset_ext(ext: &str) -> bool {
    let lower = ext.to_ascii_lowercase();
    let e = lower.as_str();
    AMPLE_PRESETS.contains(&e)
        || (e.starts_with('a')
            && e.ends_with("state")
            && e.len() >= "astate".len()
            && e.bytes().all(|b| b.is_ascii_alphanumeric()))
}

pub(crate) fn is_preset_ext(ext: &str) -> bool {
    PRESETS.contains(&ext) || is_ample_preset_ext(ext)
}
pub(crate) const BANKS: &[&str] = &["ufs", "sf2", "sf3"];
pub(crate) const MONOLITHS: &[&str] = &["nkx", "nkc", "nkr"];
pub(crate) const AUDIO: &[&str] = &["wav", "ncw", "aif", "aiff", "flac", "ogg"];
const ART: &[&str] = &["png", "jpg", "jpeg", "tga", "webp", "nicnt", "nkr"];
const COMPANIONS: &[&str] = &[
    "png", "jpg", "jpeg", "tga", "webp", "nkr", "nicnt", "nkx", "nkc", "pdf", "txt", "html", "nkp",
];

fn is_dot_artwork(lower_name: &str) -> bool {
    matches!(
        lower_name,
        ".wallpaper.png"
            | ".wallpaper.webp"
            | ".wallpaper.tga"
            | ".wallpaper.jpg"
            | ".wallpaper.jpeg"
            | ".libbrowser.png"
    )
}

/// A folder with this many audio files and no presets holds samples only.
pub(crate) const SAMPLE_ONLY: usize = 64;
/// Threads listing one root (conservative for spinning disks).
const ROOT_THREADS: usize = 2;
/// Folders a library keeps no presets in, never searched for libraries.
const SKIP: &[&str] = &[
    "samples",
    "documentation",
    "documents",
    "docs",
    "resources",
    "data",
];

pub(crate) fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

pub(crate) fn load_json<T: serde::de::DeserializeOwned>(path: &Path) -> Option<T> {
    serde_json::from_slice(&std::fs::read(path).ok()?).ok()
}

pub(crate) fn unescape_xml(s: &str) -> String {
    s.replace("&amp;", "&")
        .replace("&apos;", "'")
        .replace("&quot;", "\"")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
}

/// Lexically normalized path components (stripping trailing separators and
/// redundant `.` segments) without touching the filesystem.
#[must_use]
pub(crate) fn lexical_path(path: &Path) -> PathBuf {
    path.components().collect()
}

/// Canonical path identity for deduplication and containment checks.
///
/// Uses [`Path::canonicalize`] when the path exists on disk and falls back to
/// lexically normalized components (stripping trailing separators and redundant
/// `.` segments) for missing/unmounted paths.
#[must_use]
pub fn path_identity(path: &Path) -> PathBuf {
    path.canonicalize().unwrap_or_else(|_| lexical_path(path))
}

fn is_symlink(path: &Path) -> bool {
    std::fs::symlink_metadata(path).is_ok_and(|m| m.file_type().is_symlink())
}

/// Every library in `roots` and its presets; `None` once canceled.
pub fn scan(
    roots: &[Root],
    progress: &Progress,
    cache: &mut Cache,
    programs: Programs<'_>,
) -> Option<Catalog> {
    let inspect = |bank: &Path| match programs(bank) {
        Ok(presets) => Ok(BankListing {
            presets,
            protection: ProtectionStatus::Open,
        }),
        Err(reason) => Err(BankError::failed(reason)),
    };
    scan_with_inspector(roots, progress, cache, &inspect)
}

/// Like [`scan`], but receives structured [`ProtectionStatus`] per bank.
pub fn scan_with_inspector(
    roots: &[Root],
    progress: &Progress,
    cache: &mut Cache,
    inspect: BankInspector<'_>,
) -> Option<Catalog> {
    scan_incremental(roots, progress, cache, inspect, &[])
}

/// Like [`scan_with_inspector`], reusing unchanged libraries from `previous`.
pub fn scan_incremental(
    roots: &[Root],
    progress: &Progress,
    cache: &mut Cache,
    inspect: BankInspector<'_>,
    previous: &[Library],
) -> Option<Catalog> {
    if progress.canceled() {
        return None;
    }
    let mut issues = Vec::new();
    let mut libraries = Vec::new();
    let mut seen: HashMap<PathBuf, bool> = HashMap::new();
    let mut statuses = Vec::new();
    let counted = |p: &Progress| {
        (
            p.files.load(Ordering::Relaxed),
            p.other.load(Ordering::Relaxed),
        )
    };
    for root in roots {
        if progress.canceled() {
            return None;
        }
        lock(&progress.root).clone_from(&root.path);
        let before = (issues.len(), libraries.len());
        let (files, other) = counted(progress);
        let mut duplicates = 0;
        let founds = detect(root, progress, &mut issues, previous);
        if progress.canceled() {
            return None;
        }
        let dirs: BTreeSet<PathBuf> = founds.iter().map(|f| path_identity(&f.dir)).collect();
        for found in founds {
            let key = path_identity(&found.dir);
            if let Some(&was_library) = seen.get(&key) {
                if was_library {
                    duplicates += 1;
                }
                continue;
            }
            let same = previous.iter().find(|l| {
                l.dir == found.dir
                    && !l.protection.is_protected()
                    && !l.presets.is_empty()
                    && !l.stamps.is_empty()
                    && index::unchanged(&l.stamps)
            });
            let library = match same {
                Some(same) => Some(Library {
                    offline: None,
                    ..same.clone()
                }),
                None => catalog(found, &dirs, progress, cache, inspect, &mut issues),
            };
            if progress.canceled() {
                return None;
            }
            seen.insert(key, library.is_some());
            if let Some(library) = library {
                progress.catalogued(&library);
                libraries.push(library);
            }
        }
        let mine = issues.get(before.0..).unwrap_or_default();
        let error = mine
            .iter()
            .find(|i| i.path == root.path && i.kind.is_some())
            .cloned();
        let (files_now, other_now) = counted(progress);
        let others = |keep: fn(&Issue) -> bool| {
            mine.iter()
                .filter(|i| Some(*i) != error.as_ref() && keep(i))
                .count()
        };
        let root_libs = libraries.get(before.1..).unwrap_or_default();
        statuses.push(RootStatus {
            path: root.path.clone(),
            auto: root.auto,
            libraries: libraries.len() - before.1,
            stamp: index::mtime(&root.path),
            files: files_now - files,
            recognized: recognized(root_libs),
            format_counts: format_counts(root_libs),
            skipped: [
                ("other file types", other_now - other),
                (
                    "unreadable",
                    others(|i| i.kind.is_some() && !i.protection.is_protected() && !i.unsupported),
                ),
                ("protected", others(|i| i.protection.is_protected())),
                (
                    "unsupported format",
                    others(|i| i.unsupported && !i.protection.is_protected()),
                ),
                (
                    "parse error",
                    others(|i| i.kind.is_none() && !i.protection.is_protected() && !i.unsupported),
                ),
                ("duplicate", duplicates),
            ]
            .into_iter()
            .filter(|(_, n)| *n > 0)
            .collect(),
            error,
        });
    }
    if progress.canceled() {
        return None;
    }
    reconcile_toontrack_combined_presets(&mut libraries);
    cache.forget_unseen();
    Some(Catalog {
        libraries: unique(libraries),
        issues,
        roots: statuses,
    })
}

/// Extracts the lowercase `<LIB_ID>` segment from a Toontrack `CombinedPresets/<LIB_ID>/...` path.
fn combined_preset_lib_id(path: &Path) -> Option<String> {
    let mut saw_combined = false;
    for comp in path.components() {
        let std::path::Component::Normal(seg) = comp else {
            continue;
        };
        let s = seg.to_string_lossy();
        if saw_combined {
            return (!s.is_empty()).then(|| s.to_ascii_lowercase());
        }
        if s.eq_ignore_ascii_case("CombinedPresets") {
            saw_combined = true;
        }
    }
    None
}

/// Collects lowercase library IDs for an installed Toontrack sound library
/// (`Name` file ID plus folder name), returning empty when `dir` is missing
/// sound banks or is the `SL-Dummy` sentinel.
fn installed_toontrack_ids(dir: &Path) -> Vec<String> {
    if !has_toontrack_sounds(dir) {
        return Vec::new();
    }
    let Ok(bytes) = std::fs::read(dir.join("Name")) else {
        return Vec::new();
    };
    let text = String::from_utf8_lossy(&bytes);
    let first = text.lines().next().unwrap_or_default();
    let (title, id) = parse_toontrack_name_line(first);
    if is_toontrack_dummy(dir, &title, id.as_deref()) {
        return Vec::new();
    }
    let mut out = Vec::new();
    if let Some(id) = id {
        out.push(id.to_ascii_lowercase());
    }
    if let Some(folder) = dir.file_name().and_then(|n| n.to_str()) {
        let lower = folder.to_ascii_lowercase();
        if !lower.is_empty() && !out.contains(&lower) {
            out.push(lower);
        }
    }
    out
}

/// Drops `CombinedPresets/<LIB_ID>/*` entries whose `<LIB_ID>` is not among
/// the scanned installed Toontrack libraries, and folds installed ones cleanly
/// into their owning library.
fn reconcile_toontrack_combined_presets(libraries: &mut Vec<Library>) {
    let mut installed: HashMap<String, usize> = HashMap::new();
    for (idx, lib) in libraries.iter().enumerate() {
        if lib.format != Format::Toontrack || lib.dir.is_file() {
            continue;
        }
        for id in installed_toontrack_ids(&lib.dir) {
            installed.entry(id).or_insert(idx);
        }
    }

    #[derive(Default)]
    struct FoldedPresets {
        presets: Vec<PathBuf>,
        stamps: Vec<(PathBuf, u128)>,
    }

    let mut folded: HashMap<usize, FoldedPresets> = HashMap::new();
    for (idx, lib) in libraries.iter_mut().enumerate() {
        if !lib
            .presets
            .iter()
            .any(|p| combined_preset_lib_id(p).is_some())
        {
            continue;
        }
        let stamps = lib.stamps.clone();
        let mut kept = Vec::with_capacity(lib.presets.len());
        for preset in std::mem::take(&mut lib.presets) {
            let Some(lib_id) = combined_preset_lib_id(&preset) else {
                kept.push(preset);
                continue;
            };
            match installed.get(&lib_id).copied() {
                Some(target) if target == idx => kept.push(preset),
                Some(target) => {
                    let entry = folded.entry(target).or_default();
                    if let Some(parent) = preset.parent()
                        && let Some(stamp) = stamps.iter().find(|(p, _)| p == parent)
                        && !entry.stamps.iter().any(|(p, _)| p == &stamp.0)
                    {
                        entry.stamps.push(stamp.clone());
                    }
                    entry.presets.push(preset);
                }
                None => {}
            }
        }
        lib.presets = kept;
    }

    for (target, extra) in folded {
        let Some(lib) = libraries.get_mut(target) else {
            continue;
        };
        let mut seen: BTreeSet<PathBuf> = lib.presets.iter().cloned().collect();
        for p in extra.presets {
            if seen.insert(p.clone()) {
                lib.presets.push(p);
            }
        }
        for (p, t) in extra.stamps {
            if !lib.stamps.iter().any(|(sp, _)| sp == &p) {
                lib.stamps.push((p, t));
            }
        }
        let dir = lib.dir.clone();
        lib.presets.sort_by_cached_key(|p| {
            let inside = p.strip_prefix(&dir).unwrap_or(p);
            (natural(&inside.to_string_lossy()), p.clone())
        });
    }

    libraries.retain(|lib| !lib.presets.is_empty() || lib.protection.is_protected());
}

/// Per-format `(format, libraries, patches)` counts for `libraries`, sorted by
/// most libraries first, then most patches, then format order.
#[must_use]
pub fn format_counts(libraries: &[Library]) -> Vec<(Format, usize, usize)> {
    let mut counts: Vec<(Format, usize, usize)> = Vec::new();
    for lib in libraries {
        let patches = lib.presets.len();
        match counts.iter_mut().find(|(f, _, _)| *f == lib.format) {
            Some((_, libs, ps)) => {
                *libs += 1;
                *ps += patches;
            }
            None => counts.push((lib.format, 1, patches)),
        }
    }
    counts.sort_by(|a, b| b.1.cmp(&a.1).then(b.2.cmp(&a.2)).then(a.0.cmp(&b.0)));
    counts
}

/// The presets of `libraries` by format, largest first.
fn recognized(libraries: &[Library]) -> Vec<(&'static str, usize)> {
    let mut counts: Vec<(&'static str, usize)> = Vec::new();
    for preset in libraries.iter().flat_map(|l| &l.presets) {
        let format = if is_toontrack_preset_path(preset) {
            "Toontrack"
        } else if is_hydrogen_preset_path(preset) {
            "Hydrogen"
        } else if is_ample_preset_path(preset) || is_ample_container_path(preset) {
            "Ample"
        } else {
            match ext(preset).as_str() {
                "nki" | "nkm" | "nkb" | "nksn" => "Kontakt",
                "uvip" | "uvim" | "m5p" => "UVI",
                "sfz" => "SFZ",
                "sf2" | "sf3" | "sf2p" => "SoundFont",
                "dspreset" => "DecentSampler",
                "kontra" => "KONTRA",
                e if CORE_AUDIO.contains(&e) => "Samples",
                _ => "other",
            }
        };
        match counts.iter_mut().find(|(f, _)| *f == format) {
            Some((_, n)) => *n += 1,
            None => counts.push((format, 1)),
        }
    }
    counts.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(b.0)));
    counts
}

/// Infers a structured [`ProtectionStatus`] from a plain string error.
fn infer_protection(reason: &str) -> ProtectionStatus {
    let lower = reason.to_ascii_lowercase();
    let pace = lower
        .rsplit(": ")
        .find(|part| part.starts_with("protected ("))
        .and_then(|part| part.split_once(')').map(|(k, _)| k))
        .is_some_and(|k| {
            matches!(
                k,
                "protected (pace / ilok"
                    | "protected (pace/ilok"
                    | "protected (pace"
                    | "protected (ilok"
            )
        })
        || lower.contains("requires pace/ilok license");
    if pace {
        ProtectionStatus::protected(ProtectionSystem::PaceIlok, reason)
    } else if lower.contains("native access") || lower.contains("no .nicnt access") {
        ProtectionStatus::protected(ProtectionSystem::NativeAccess, reason)
    } else if lower.starts_with("protected (") {
        ProtectionStatus::protected(ProtectionSystem::Unknown("DRM".into()), reason)
    } else {
        ProtectionStatus::Open
    }
}

/// A library folder or loose bank found under a root.
struct Found {
    dir: PathBuf,
    nicnt: Option<PathBuf>,
    vendor: Option<String>,
}

/// What a folder holds, from one listing.
#[derive(Default)]
struct Listing {
    nicnt: Option<PathBuf>,
    /// A `Name` file and a `Sounds` folder: maybe a Toontrack library.
    sdx_hint: (bool, bool),
    /// An Ample Sound `*_DBConfig.cf` perspective config file.
    ample_dbconfig: bool,
    /// An Ample Sound `.ascf` compact sample container file.
    ample_ascf: bool,
    /// An Ample Sound preset bundle (`Configs/*_inst.xml` beside `Presets/`).
    ample_bundle: bool,
    instruments: bool,
    samples: bool,
    monolith: bool,
    presets: usize,
    banks: Vec<PathBuf>,
    audio: usize,
    folders: Vec<PathBuf>,
    files: usize,
    other: usize,
}

fn is_stackpack_file(path: &Path) -> bool {
    path.is_file()
        && path
            .file_name()
            .and_then(|n| n.to_str())
            .is_some_and(|n| n.to_ascii_lowercase().starts_with("stackpack"))
}

fn has_toontrack_sounds(dir: &Path) -> bool {
    let in_sounds = std::fs::read_dir(dir.join("Sounds"))
        .ok()
        .is_some_and(|mut entries| {
            entries.any(|e| {
                e.ok()
                    .is_some_and(|e| ext(&e.path()) == "obw" || is_stackpack_file(&e.path()))
            })
        });
    if in_sounds {
        return true;
    }
    std::fs::read_dir(dir).ok().is_some_and(|mut entries| {
        entries.any(|e| e.ok().is_some_and(|e| is_stackpack_file(&e.path())))
    })
}

fn is_toontrack_compound_file(path: &Path) -> bool {
    if path
        .file_name()
        .and_then(|n| n.to_str())
        .is_some_and(|n| n.eq_ignore_ascii_case("compoundpresetconf"))
    {
        return true;
    }
    path.extension().is_none()
        && path
            .parent()
            .and_then(Path::parent)
            .and_then(Path::file_name)
            .and_then(|n| n.to_str())
            .is_some_and(|n| n.eq_ignore_ascii_case("CombinedPresets"))
}

fn is_toontrack_config_container(path: &Path) -> bool {
    path.file_name()
        .and_then(|n| n.to_str())
        .is_some_and(|n| n.eq_ignore_ascii_case("Configs") || n.eq_ignore_ascii_case("uberconf"))
        && path.parent().is_some_and(|dir| dir.join("Name").is_file())
}

fn is_toontrack_virtual_preset(path: &Path) -> bool {
    path.parent().is_some_and(|parent| {
        is_toontrack_compound_file(parent) || is_toontrack_config_container(parent)
    })
}

fn is_toontrack_preset_path(path: &Path) -> bool {
    TOONTRACK_PRESETS.contains(&ext(path).as_str()) || is_toontrack_virtual_preset(path)
}

fn is_hydrogen_preset_path(path: &Path) -> bool {
    ext(path) == "h2drumkit"
        || path
            .file_name()
            .and_then(|n| n.to_str())
            .is_some_and(|n| n.eq_ignore_ascii_case("drumkit.xml"))
}

pub(crate) fn is_ample_dbconfig_path(path: &Path) -> bool {
    path.file_name()
        .and_then(|n| n.to_str())
        .is_some_and(|n| n.to_ascii_lowercase().ends_with("_dbconfig.cf"))
}

fn is_ample_preset_path(path: &Path) -> bool {
    is_ample_dbconfig_path(path) || is_ample_preset_ext(&ext(path))
}

fn has_ample_inst_config(configs_dir: &Path) -> bool {
    std::fs::read_dir(configs_dir).ok().is_some_and(|entries| {
        entries.flatten().any(|e| {
            e.file_name()
                .to_str()
                .is_some_and(|n| n.to_ascii_lowercase().ends_with("_inst.xml"))
                && e.path().is_file()
        })
    })
}

pub(crate) fn is_ample_container_path(path: &Path) -> bool {
    ext(path) == "ascf"
}

/// Parses block names opened at brace depth 0 (when `inside_block` is `None`,
/// e.g. `compoundpresetconf` / `CombinedPresets`) or at brace depth 1 inside
/// `inside_block` (e.g. `Some("drumsets")` in `uberconf`).
fn parse_toontrack_block_names(bytes: &[u8], inside_block: Option<&str>) -> Vec<String> {
    let text = String::from_utf8_lossy(bytes);
    let mut out = Vec::new();
    let mut depth = 0usize;
    let mut in_target = inside_block.is_none();
    let mut pending_key: Option<String> = None;

    for raw_line in text.lines() {
        let line = raw_line.trim_matches(|c: char| c.is_whitespace() || c == '\0');
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let mut chars = line.chars().peekable();
        let mut line_first_word: Option<String> = None;
        while let Some(&ch) = chars.peek() {
            if ch.is_whitespace() || ch == '\0' {
                let _ = chars.next();
            } else if ch == '"' {
                let _ = chars.next();
                let mut w = String::new();
                for c in chars.by_ref() {
                    if c == '"' {
                        break;
                    }
                    w.push(c);
                }
                if line_first_word.is_none() {
                    line_first_word = Some(w);
                }
            } else if ch == '{' {
                let _ = chars.next();
                let key = line_first_word.take().or_else(|| pending_key.take());
                if depth == 0 {
                    if let Some(target) = inside_block {
                        in_target = key
                            .as_deref()
                            .is_some_and(|k| k.eq_ignore_ascii_case(target));
                    } else if let Some(k) = key
                        && !k.eq_ignore_ascii_case("submenu")
                    {
                        out.push(k);
                    }
                } else if depth == 1
                    && inside_block.is_some()
                    && in_target
                    && let Some(k) = key
                {
                    out.push(k);
                }
                depth = depth.saturating_add(1);
            } else if ch == '}' {
                let _ = chars.next();
                pending_key = None;
                depth = depth.saturating_sub(1);
                if depth == 0 && inside_block.is_some() {
                    in_target = false;
                }
            } else {
                let mut w = String::new();
                while let Some(&c) = chars.peek() {
                    if c.is_whitespace() || c == '\0' || c == '{' || c == '}' || c == '"' {
                        break;
                    }
                    w.push(c);
                    let _ = chars.next();
                }
                if line_first_word.is_none() {
                    line_first_word = Some(w);
                }
            }
        }
        if let Some(word) = line_first_word {
            pending_key = Some(word);
        }
    }
    out
}

/// Reads a named member from a flat `ttfs` archive (`Configs`) in safe Rust.
fn read_ttfs_member<'a>(bytes: &'a [u8], want: &str) -> Option<&'a [u8]> {
    if bytes.get(..4) != Some(b"ttfs") {
        return None;
    }
    let count = u32::from_le_bytes(bytes.get(16..20)?.try_into().ok()?) as usize;
    let mut pos = 20usize;
    for _ in 0..count.min(4096) {
        let offset =
            u32::from_le_bytes(bytes.get(pos..pos.checked_add(4)?)?.try_into().ok()?) as usize;
        let size = u32::from_le_bytes(
            bytes
                .get(pos.checked_add(4)?..pos.checked_add(8)?)?
                .try_into()
                .ok()?,
        ) as usize;
        let name_start = pos.checked_add(8)?;
        let tail = bytes.get(name_start..)?;
        let nul_rel = tail.iter().position(|&b| b == 0)?;
        let name = std::str::from_utf8(tail.get(..nul_rel)?).ok()?;
        pos = name_start.checked_add(nul_rel)?.checked_add(1)?;
        if size > 0 && name.eq_ignore_ascii_case(want) {
            return bytes.get(offset..offset.checked_add(size)?);
        }
    }
    None
}

/// Synthesizes virtual factory kit paths for a presetless Toontrack library
/// (`SL-Perc`, `SL-SD3_Electronic`), matching `kontra_format_toontrack::format::synthesized_library_kits`.
fn synthesized_toontrack_kits(dir: &Path, title: &str) -> Vec<PathBuf> {
    let configs = dir.join("Configs");
    let uber = dir.join("uberconf");
    let (container, comp_names, kit_names) = if configs.is_file() {
        let bytes = std::fs::read(&configs).unwrap_or_default();
        let comp = read_ttfs_member(&bytes, "compoundpresetconf")
            .map(|b| parse_toontrack_block_names(b, None))
            .unwrap_or_default();
        let kits = read_ttfs_member(&bytes, "uberconf")
            .map(|b| parse_toontrack_block_names(b, Some("drumsets")))
            .unwrap_or_default();
        (configs, comp, kits)
    } else if uber.is_file() {
        let bytes = std::fs::read(&uber).unwrap_or_default();
        let kits = parse_toontrack_block_names(&bytes, Some("drumsets"));
        (uber, Vec::new(), kits)
    } else {
        return Vec::new();
    };
    if !comp_names.is_empty() {
        return comp_names.into_iter().map(|n| container.join(n)).collect();
    }
    if !kit_names.is_empty() {
        return kit_names.into_iter().map(|n| container.join(n)).collect();
    }
    let fallback = if title.is_empty() {
        file_name(dir)
    } else {
        title.to_owned()
    };
    vec![container.join(fallback)]
}

fn parse_toontrack_name_line(first: &str) -> (String, Option<String>) {
    let mut parts = first.split('"');
    let _before = parts.next();
    if let Some(quoted) = parts.next() {
        let title = quoted.trim().to_owned();
        let id = parts
            .next()
            .and_then(|rest| rest.split_whitespace().next())
            .filter(|s| !s.is_empty())
            .map(str::to_owned);
        (title, id)
    } else {
        (first.trim().to_owned(), None)
    }
}

fn is_toontrack_dummy(dir: &Path, title: &str, id: Option<&str>) -> bool {
    dir.file_name()
        .and_then(|n| n.to_str())
        .is_some_and(|n| n.eq_ignore_ascii_case("SL-Dummy"))
        || id.is_some_and(|s| s.eq_ignore_ascii_case("SL-Dummy"))
        || title.eq_ignore_ascii_case("Dummy ERROR")
}

/// The title of the Toontrack (SDX / EZX / SD3) library in `dir`: a `Name` file
/// (`"N.Y. - AVATAR" SL-AVATAR`) beside `Sounds/*.obw` or `StackPack*` banks,
/// excluding Toontrack's empty `"Dummy ERROR"` (`SL-Dummy`) sentinel.
#[must_use]
pub fn toontrack_title(dir: &Path) -> Option<String> {
    if !has_toontrack_sounds(dir) {
        return None;
    }
    let text = std::fs::read(dir.join("Name")).ok()?;
    let text = String::from_utf8_lossy(&text);
    let first = text.lines().next().unwrap_or_default();
    let (title, id) = parse_toontrack_name_line(first);
    if is_toontrack_dummy(dir, &title, id.as_deref()) {
        return None;
    }
    Some(title)
}

pub(crate) fn ext(path: &Path) -> String {
    path.extension()
        .map(|e| e.to_string_lossy().to_ascii_lowercase())
        .unwrap_or_default()
}

pub(crate) fn companion_ufs_patch(bank_path: &Path) -> Option<PathBuf> {
    if ext(bank_path) != "ufs" {
        return None;
    }
    let mut exact_os = bank_path.as_os_str().to_os_string();
    exact_os.push(".patch");
    let exact = PathBuf::from(exact_os);
    if exact.is_file() {
        return Some(exact);
    }
    let parent = bank_path.parent()?;
    let want = format!("{}.patch", bank_path.file_name()?.to_str()?);
    std::fs::read_dir(parent)
        .ok()?
        .flatten()
        .map(|e| e.path())
        .find(|p| {
            p.file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.eq_ignore_ascii_case(&want))
                && p.is_file()
        })
}

pub(crate) fn file_stamp(path: &Path) -> Option<(u64, u128)> {
    let meta = path.metadata().ok()?;
    let mut len = meta.len();
    let mut nanos = meta
        .modified()
        .ok()?
        .duration_since(std::time::UNIX_EPOCH)
        .ok()?
        .as_nanos();
    if let Some(patch) = companion_ufs_patch(path)
        && let Ok(pmeta) = patch.metadata()
    {
        let plen = pmeta.len();
        let pnanos = pmeta
            .modified()
            .ok()
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .map_or(0, |d| d.as_nanos());
        len = len
            .wrapping_mul(0x9e37_79b9_7f4a_7c15)
            .wrapping_add(plen.wrapping_add(1));
        nanos = nanos
            .wrapping_mul(0x9e37_79b9_7f4a_7c15_9e37_79b9_7f4a_7c15)
            .wrapping_add(pnanos)
            .wrapping_add(u128::from(plen) << 64)
            .wrapping_add(1);
    }
    Some((len, nanos))
}

/// Resolves `(is_dir, is_file)` for a directory entry, following symlinks and
/// recording broken symlinks as issues.
fn entry_kind(
    path: &Path,
    kind: std::fs::FileType,
    issues: &mut Vec<Issue>,
) -> Option<(bool, bool)> {
    if !kind.is_symlink() {
        return Some((kind.is_dir(), kind.is_file()));
    }
    match std::fs::metadata(path) {
        Ok(meta) => Some((meta.is_dir(), meta.is_file())),
        Err(e) => {
            issues.push(io_issue(path, &e).prefixed("broken symlink"));
            None
        }
    }
}

// The .pak extension is shared with unrelated software. Check only the
// container signature, never read a multi-gigabyte pack into the scanner.
#[cfg(feature = "compat")]
fn unsupported_pack(path: &Path) -> bool {
    use std::io::Read;
    let mut signature = [0; 6];
    std::fs::File::open(path)
        .and_then(|mut file| file.read_exact(&mut signature))
        .is_ok()
        && &signature == b"IKMPAK"
}

fn list(dir: &Path, issues: &mut Vec<Issue>) -> Listing {
    let mut out = Listing::default();
    let entries = match std::fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(e) => {
            issues.push(io_issue(dir, &e));
            return out;
        }
    };
    let (mut has_configs, mut has_presets_dir) = (false, false);
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().to_lowercase();
        let Ok(kind) = entry.file_type() else {
            continue;
        };
        if name.starts_with('.') {
            continue;
        }
        let path = entry.path();
        let Some((is_dir, is_file)) = entry_kind(&path, kind, issues) else {
            continue;
        };
        if is_dir {
            match name.as_str() {
                "instruments" | "multis" => out.instruments = true,
                "samples" => out.samples = true,
                "sounds" => out.sdx_hint.1 = true,
                "configs" => has_configs = true,
                "presets" => has_presets_dir = true,
                _ => {}
            }
            out.folders.push(path);
            continue;
        }
        if !is_file {
            continue;
        }
        out.files += 1;
        #[cfg(feature = "compat")]
        if name.ends_with(".pak") && unsupported_pack(&path) {
            issues.push(Issue {
                path,
                reason: "Unsupported drum sample pack (.pak)".into(),
                unsupported: true,
                ..Issue::default()
            });
            continue;
        }
        if name == "name" {
            out.sdx_hint.0 = true;
        }
        if name.starts_with("stackpack") {
            out.sdx_hint.1 = true;
        }
        if name == "drumkit.xml" || is_toontrack_compound_file(&path) {
            out.presets += 1;
            continue;
        }
        if is_ample_dbconfig_path(&path) {
            out.ample_dbconfig = true;
            out.presets += 1;
            continue;
        }
        if is_ample_container_path(&path) {
            out.ample_ascf = true;
            continue;
        }
        match ext(&path).as_str() {
            "nicnt" => out.nicnt = out.nicnt.take().or(Some(path)),
            e if MONOLITHS.contains(&e) => out.monolith = true,
            e if BANKS.contains(&e) => {
                out.presets += 1;
                out.banks.push(path);
            }
            e if is_preset_ext(e) => out.presets += 1,
            e if AUDIO.contains(&e) => out.audio += 1,
            e if !COMPANIONS.contains(&e) => out.other += 1,
            _ => {}
        }
    }
    if has_configs && has_presets_dir {
        out.ample_bundle = out.folders.iter().any(|f| {
            f.file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.eq_ignore_ascii_case("configs"))
                && has_ample_inst_config(f)
        });
    }
    out.folders.sort();
    out.banks.sort();
    out
}

fn issue(path: &Path, reason: impl ToString) -> Issue {
    let reason = reason.to_string();
    let protection = infer_protection(&reason);
    Issue {
        path: path.to_path_buf(),
        reason,
        protection,
        kind: None,
        unsupported: false,
    }
}

fn io_issue(path: &Path, e: &std::io::Error) -> Issue {
    Issue {
        kind: Some(e.kind()),
        ..issue(path, e)
    }
}

impl Issue {
    fn prefixed(mut self, what: &str) -> Self {
        self.reason = format!("{what}: {}", self.reason);
        self
    }
}

fn issue_with_protection(
    path: &Path,
    reason: impl ToString,
    protection: ProtectionStatus,
) -> Issue {
    Issue {
        path: path.to_path_buf(),
        reason: reason.to_string(),
        protection,
        kind: None,
        unsupported: false,
    }
}

/// The library folders and loose banks in `root`.
fn detect(
    root: &Root,
    progress: &Progress,
    issues: &mut Vec<Issue>,
    previous: &[Library],
) -> Vec<Found> {
    let dir = root.path.clone();
    match std::fs::metadata(&dir) {
        Err(e) => {
            issues.push(io_issue(&dir, &e));
            Vec::new()
        }
        Ok(m) if m.is_file() && BANKS.contains(&ext(&dir).as_str()) => vec![Found {
            dir,
            nicnt: None,
            vendor: None,
        }],
        Ok(m) if !m.is_dir() => {
            issues.push(issue(&dir, "not a library folder or UFS/SF2 bank"));
            Vec::new()
        }
        Ok(_) if root.single => {
            let nicnt = list(&dir, issues).nicnt;
            vec![Found {
                dir,
                nicnt,
                vendor: None,
            }]
        }
        Ok(_) => search(dir, progress, issues, previous),
    }
}

struct Visit {
    dir: PathBuf,
    depth: usize,
    vendor: Option<String>,
    within: bool,
    through_symlink: bool,
}

#[derive(Default)]
struct Search {
    visited: HashMap<(PathBuf, bool), bool>,
    found: HashMap<PathBuf, ((bool, usize), Found)>,
    issues: Vec<Issue>,
}

impl Search {
    fn found(
        &mut self,
        canonical: PathBuf,
        rank: (bool, usize),
        candidate: Found,
        progress: &Progress,
    ) {
        match self.found.get_mut(&canonical) {
            Some((best, slot)) if rank < *best => {
                *best = rank;
                *slot = candidate;
            }
            Some(_) => {}
            None => {
                progress.found.fetch_add(1, Ordering::Relaxed);
                self.found.insert(canonical, (rank, candidate));
            }
        }
    }
}

/// Every library folder and loose bank under `root`, found in parallel.
fn search(
    root: PathBuf,
    progress: &Progress,
    issues: &mut Vec<Issue>,
    previous: &[Library],
) -> Vec<Found> {
    let shared = Mutex::new(Search::default());
    let start = Visit {
        dir: root,
        depth: 0,
        vendor: None,
        within: false,
        through_symlink: false,
    };
    discover::par_walk(vec![start], ROOT_THREADS, |v: Visit| {
        if progress.canceled() {
            return Vec::new();
        }
        let canonical = path_identity(&v.dir);
        let through_symlink = v.through_symlink || is_symlink(&v.dir);
        {
            let mut s = lock(&shared);
            match s.visited.get_mut(&(canonical.clone(), v.within)) {
                Some(prev) if through_symlink || !*prev => return Vec::new(),
                Some(prev) => *prev = false,
                None => {
                    s.visited
                        .insert((canonical.clone(), v.within), through_symlink);
                }
            }
        }
        if !v.within
            && let Some(known) = unchanged_libraries(&v.dir, previous)
        {
            let mut s = lock(&shared);
            for l in known {
                let rel = l.dir.strip_prefix(&v.dir).unwrap_or(Path::new(""));
                let key = if rel.as_os_str().is_empty() {
                    canonical.clone()
                } else {
                    canonical.join(rel)
                };
                let candidate = Found {
                    dir: l.dir.clone(),
                    nicnt: None,
                    vendor: (l.dir == v.dir).then(|| v.vendor.clone()).flatten(),
                };
                s.found(key, (through_symlink, v.depth), candidate, progress);
            }
            return Vec::new();
        }
        progress.folders.fetch_add(1, Ordering::Relaxed);
        let mut found_issues = Vec::new();
        let l = list(&v.dir, &mut found_issues);
        let non_bank_presets = l.presets.saturating_sub(l.banks.len());
        let sdx = l.sdx_hint == (true, true) && toontrack_title(&v.dir).is_some();
        let strong = sdx
            || l.nicnt.is_some()
            || l.ample_dbconfig
            || l.ample_bundle
            || l.instruments
            || (non_bank_presets > 0 && (l.samples || l.monolith));
        let dir_name = file_name(&v.dir);
        let dir_lower = dir_name.to_lowercase();
        let has_non_skip_subdirs = l
            .folders
            .iter()
            .any(|f| !SKIP.contains(&file_name(f).to_lowercase().as_str()));
        let emit_banks = !v.within
            && !strong
            && !l.banks.is_empty()
            && ((v.depth == 0 && (non_bank_presets == 0 || has_non_skip_subdirs))
                || (non_bank_presets == 0
                    && (l.banks.len() > 1
                        || is_bank_container(&dir_lower)
                        || has_non_skip_subdirs)));
        let library = if v.within {
            l.nicnt.is_some() || sdx || l.ample_dbconfig
        } else if emit_banks {
            false
        } else {
            strong
                || (non_bank_presets > 0
                    && (v.depth > 0 || (!has_non_skip_subdirs && l.banks.is_empty())))
                || (l.ample_ascf && non_bank_presets == 0 && (v.depth > 0 || !has_non_skip_subdirs))
                || (v.depth > 0 && !l.banks.is_empty())
        };
        {
            let mut s = lock(&shared);
            s.issues.append(&mut found_issues);
            if library {
                let candidate = Found {
                    dir: v.dir.clone(),
                    nicnt: l.nicnt.clone(),
                    vendor: v.vendor.clone(),
                };
                s.found(canonical, (through_symlink, v.depth), candidate, progress);
            } else if emit_banks {
                let bank_vendor = if v.depth == 0 {
                    None
                } else {
                    v.vendor.clone().or_else(|| {
                        (!is_bank_container(&dir_lower)).then(|| clean_name(&dir_name).0)
                    })
                };
                for bank in &l.banks {
                    let candidate = Found {
                        dir: bank.clone(),
                        nicnt: None,
                        vendor: bank_vendor.clone(),
                    };
                    s.found(
                        path_identity(bank),
                        (through_symlink || is_symlink(bank), v.depth),
                        candidate,
                        progress,
                    );
                }
            }
        }
        if l.audio >= SAMPLE_ONLY && l.presets == 0 {
            return Vec::new();
        }
        let inside = v.within || library;
        if !inside {
            progress.files.fetch_add(l.files, Ordering::Relaxed);
            progress.other.fetch_add(l.other, Ordering::Relaxed);
        }
        let vendor = (!library).then(|| {
            v.vendor
                .clone()
                .or_else(|| (v.depth > 0).then(|| clean_name(&file_name(&v.dir)).0))
        });
        let vendor = vendor.flatten();
        (l.folders.into_iter().rev())
            .filter(|f| {
                let name = file_name(f).to_lowercase();
                !(if inside {
                    SKIP.contains(&name.as_str())
                } else {
                    name == "samples"
                })
            })
            .map(|dir| Visit {
                dir,
                depth: v.depth + 1,
                vendor: vendor.clone(),
                within: inside,
                through_symlink,
            })
            .collect()
    });
    let mut s = shared.into_inner().unwrap_or_else(PoisonError::into_inner);
    s.issues.sort_by(|a, b| a.path.cmp(&b.path));
    issues.append(&mut s.issues);
    let mut out: Vec<Found> = s.found.into_values().map(|(_, f)| f).collect();
    out.sort_by(|a, b| a.dir.cmp(&b.dir));
    out
}

/// The libraries of `previous` in `dir`, when `dir` is one and none changed.
fn unchanged_libraries<'a>(dir: &Path, previous: &'a [Library]) -> Option<Vec<&'a Library>> {
    let inside: Vec<&Library> = previous.iter().filter(|l| l.dir.starts_with(dir)).collect();
    let known = inside.iter().any(|l| l.dir == dir)
        && inside.iter().all(|l| {
            !l.protection.is_protected()
                && !l.presets.is_empty()
                && !l.stamps.is_empty()
                && index::unchanged(&l.stamps)
        });
    known.then_some(inside)
}

fn is_bank_container(lower: &str) -> bool {
    matches!(
        lower,
        "uvisoundbanks"
            | "uvi soundbanks"
            | "uvi"
            | "soundbanks"
            | "soundbank"
            | "soundfonts"
            | "soundfont"
    )
}

fn file_name(path: &Path) -> String {
    path.file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned()
}

/// What a library folder holds: its presets and banner candidates.
fn catalog(
    found: Found,
    nested: &BTreeSet<PathBuf>,
    progress: &Progress,
    cache: &mut Cache,
    inspect: BankInspector<'_>,
    issues: &mut Vec<Issue>,
) -> Option<Library> {
    let mut presets = Vec::new();
    let mut art = Vec::new();
    let mut protection = ProtectionStatus::Open;
    let mut stamps = Vec::new();
    let bank = found.dir.is_file();
    if bank {
        bank_presets(
            &found.dir,
            cache,
            inspect,
            issues,
            &mut presets,
            &mut protection,
        );
        art.extend(
            ["png", "jpg", "jpeg", "tga", "webp"]
                .iter()
                .map(|e| found.dir.with_extension(e))
                .filter(|p| p.is_file()),
        );
        if ext(&found.dir) == "ufs" {
            art.push(found.dir.clone());
        }
        stamps.extend(index::mtime(&found.dir).map(|t| (found.dir.clone(), t)));
    } else {
        let mut state = Walk {
            nested,
            progress,
            cache,
            inspect,
            issues,
            protection: &mut protection,
            stamps: &mut stamps,
        };
        walk(&found.dir, &mut state, &mut presets, &mut art);
        art.sort_by_cached_key(|p| (art_rank(p), p.clone()));
    }
    let sdx = if bank {
        None
    } else {
        toontrack_title(&found.dir)
    };
    if presets.is_empty()
        && let Some(ref title) = sdx
    {
        for cfg_name in ["Configs", "uberconf"] {
            let p = found.dir.join(cfg_name);
            if let Some(t) = index::mtime(&p) {
                stamps.push((p, t));
            }
        }
        presets.extend(synthesized_toontrack_kits(&found.dir, title));
    }
    let multis = presets
        .iter()
        .filter(|p| matches!(ext(p).as_str(), "nkm" | "uvim"))
        .count();
    let sample_folder = presets.is_empty() && !bank && !protection.is_protected();
    if sample_folder {
        let mut samples = collect_sample_files(&found.dir);
        if !samples.is_empty() {
            samples.sort_by_cached_key(|p| {
                let inside = p.strip_prefix(&found.dir).unwrap_or(p);
                (natural(&inside.to_string_lossy()), p.clone())
            });
            let stem = file_name(&found.dir);
            let (folder_name, bracket) = clean_name(&stem);
            let vendor = [bracket, found.vendor.unwrap_or_default()]
                .into_iter()
                .find(|v| !v.is_empty())
                .unwrap_or_default();
            let id = identity(&found.dir, None, &samples);
            return Some(Library {
                id,
                offline: None,
                moved_from: Vec::new(),
                stamps,
                name: folder_name,
                vendor,
                format: Format::Samples,
                registered: false,
                protection: ProtectionStatus::Open,
                multis: 0,
                presets: samples,
                art,
                dir: found.dir,
            });
        }
    }
    if presets.is_empty() && !protection.is_protected() {
        return None;
    }
    presets.sort_by_cached_key(|p| {
        let inside = p.strip_prefix(&found.dir).unwrap_or(p);
        (natural(&inside.to_string_lossy()), p.clone())
    });
    let stem = if bank {
        found
            .dir
            .file_stem()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned()
    } else {
        file_name(&found.dir)
    };
    let (folder_name, bracket) = clean_name(&stem);
    let (name, company) = found
        .nicnt
        .as_deref()
        .and_then(|p| cache.product(p))
        .unwrap_or_default();
    let product = (!name.is_empty()).then(|| format!("{name}|{company}"));
    let sdx_vendor = if sdx.is_some() {
        "Toontrack".to_owned()
    } else {
        String::new()
    };
    let vendor = [
        company,
        bracket,
        sdx_vendor,
        found.vendor.unwrap_or_default(),
    ]
    .into_iter()
    .find(|v| !v.is_empty())
    .unwrap_or_default();
    let uvi_bank = (bank && ext(&found.dir) == "ufs")
        || (presets.is_empty() && art.iter().any(|p| ext(p) == "ufs"));
    let sf2_bank = bank && matches!(ext(&found.dir).as_str(), "sf2" | "sf3");
    let format = classify_library_format(&presets, uvi_bank, sf2_bank, found.nicnt.is_some());
    let id = identity(&found.dir, product.as_deref(), &presets);
    Some(Library {
        id,
        offline: None,
        moved_from: Vec::new(),
        stamps,
        name: match (name.is_empty(), sdx.filter(|t| !t.is_empty())) {
            (false, _) => name,
            (true, Some(title)) => title,
            (true, None) => folder_name,
        },
        vendor,
        format,
        registered: found.nicnt.is_some(),
        protection,
        multis,
        presets,
        art,
        dir: found.dir,
    })
}

/// Scans an audio sample folder (`WAV`/`FLAC`/`AIFF`/`OGG`) into a [`Format::Samples`] library.
#[must_use]
pub fn scan_sample_folder(dir: &Path) -> Option<Library> {
    if !dir.is_dir() {
        return None;
    }
    let mut samples = collect_sample_files(dir);
    if samples.is_empty() {
        return None;
    }
    samples.sort_by_cached_key(|p| {
        let inside = p.strip_prefix(dir).unwrap_or(p);
        (natural(&inside.to_string_lossy()), p.clone())
    });
    let (name, vendor) = clean_name(&file_name(dir));
    let stamps = index::mtime(dir)
        .map(|t| vec![(dir.to_path_buf(), t)])
        .unwrap_or_default();
    let id = identity(dir, None, &samples);
    Some(Library {
        id,
        offline: None,
        moved_from: Vec::new(),
        stamps,
        dir: dir.to_path_buf(),
        name,
        vendor,
        format: Format::Samples,
        registered: false,
        protection: ProtectionStatus::Open,
        presets: samples,
        multis: 0,
        art: Vec::new(),
    })
}

fn collect_sample_files(dir: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let mut visited = BTreeSet::new();
    let mut stack = vec![dir.to_path_buf()];
    while let Some(cur) = stack.pop() {
        if !visited.insert(path_identity(&cur)) {
            continue;
        }
        let Ok(entries) = std::fs::read_dir(&cur) else {
            continue;
        };
        let mut subdirs = Vec::new();
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().to_lowercase();
            if name.starts_with('.') {
                continue;
            }
            let path = entry.path();
            let Ok(meta) = std::fs::metadata(&path) else {
                continue;
            };
            if meta.is_dir() {
                subdirs.push(path);
            } else if meta.is_file() && CORE_AUDIO.contains(&ext(&path).as_str()) {
                out.push(path);
            }
        }
        subdirs.sort();
        stack.extend(subdirs.into_iter().rev());
    }
    out
}

fn classify_library_format(
    presets: &[PathBuf],
    uvi_bank: bool,
    sf2_bank: bool,
    has_nicnt: bool,
) -> Format {
    if uvi_bank {
        return Format::Uvi;
    }
    if sf2_bank {
        return Format::Sf2;
    }
    if presets.is_empty() {
        return Format::Kontakt;
    }
    let mut counts = [
        (Format::Kontra, 0usize),
        (Format::Sfz, 0usize),
        (Format::Sf2, 0usize),
        (Format::DecentSampler, 0usize),
        (Format::Hydrogen, 0usize),
        (Format::Toontrack, 0usize),
        (Format::Ample, 0usize),
        (Format::Uvi, 0usize),
        (Format::Kontakt, 0usize),
        (Format::Samples, 0usize),
    ];
    for p in presets {
        let fmt = if is_toontrack_preset_path(p) {
            Format::Toontrack
        } else if is_hydrogen_preset_path(p) {
            Format::Hydrogen
        } else if is_ample_preset_path(p) || is_ample_container_path(p) {
            Format::Ample
        } else {
            match ext(p).as_str() {
                "kontra" => Format::Kontra,
                "sfz" => Format::Sfz,
                "sf2" | "sf3" | "sf2p" => Format::Sf2,
                "dspreset" => Format::DecentSampler,
                "uvip" | "uvim" | "m5p" => Format::Uvi,
                "nki" | "nkm" | "nkb" | "nksn" => Format::Kontakt,
                e if CORE_AUDIO.contains(&e) => Format::Samples,
                _ => Format::Kontakt,
            }
        };
        if let Some((_, n)) = counts.iter_mut().find(|(f, _)| *f == fmt) {
            *n += 1;
        }
    }
    if let Some((best, count)) = counts
        .into_iter()
        .max_by_key(|&(fmt, n)| (n, usize::from(fmt == Format::Kontakt && has_nicnt)))
        && count > 0
    {
        return best;
    }
    Format::Kontakt
}

struct Walk<'a> {
    nested: &'a BTreeSet<PathBuf>,
    progress: &'a Progress,
    cache: &'a mut Cache,
    inspect: BankInspector<'a>,
    issues: &'a mut Vec<Issue>,
    protection: &'a mut ProtectionStatus,
    stamps: &'a mut Vec<(PathBuf, u128)>,
}

/// Inserts `path` keyed by canonical identity, preferring real paths over symlink aliases.
fn record_best(map: &mut HashMap<PathBuf, (bool, PathBuf)>, path: PathBuf, alias: bool) {
    let id = path_identity(&path);
    match map.get_mut(&id) {
        Some((was_alias, stored)) if *was_alias && !alias => {
            *stored = path;
            *was_alias = false;
        }
        Some(_) => {}
        None => {
            map.insert(id, (alias, path));
        }
    }
}

/// Walks a library folder for presets and banner candidates, skipping samples
/// and nested libraries with canonical-path cycle tracking.
fn walk(dir: &Path, state: &mut Walk<'_>, presets: &mut Vec<PathBuf>, art: &mut Vec<PathBuf>) {
    let mut visited: HashMap<PathBuf, bool> = HashMap::new();
    let mut files: HashMap<PathBuf, (bool, PathBuf)> = HashMap::new();
    let mut compound_files: HashMap<PathBuf, (bool, PathBuf)> = HashMap::new();
    let mut ample_containers: HashMap<PathBuf, (bool, PathBuf)> = HashMap::new();
    let mut artwork: HashMap<PathBuf, (bool, PathBuf)> = HashMap::new();
    let mut stack = vec![(dir.to_path_buf(), false)];
    while let Some((dir, through_symlink)) = stack.pop() {
        if state.progress.canceled() {
            return;
        }
        let canonical = path_identity(&dir);
        if visited
            .get(&canonical)
            .is_some_and(|&was_symlink| !was_symlink || through_symlink)
        {
            continue;
        }
        visited.insert(canonical, through_symlink);
        state
            .stamps
            .extend(index::mtime(&dir).map(|t| (dir.clone(), t)));
        state.progress.folders.fetch_add(1, Ordering::Relaxed);
        let entries = match std::fs::read_dir(&dir) {
            Ok(entries) => entries,
            Err(e) => {
                state.issues.push(io_issue(&dir, &e));
                continue;
            }
        };
        let mut dir_entries: Vec<_> = entries.flatten().collect();
        dir_entries.sort_by_key(std::fs::DirEntry::path);
        for entry in dir_entries {
            let Ok(kind) = entry.file_type() else {
                continue;
            };
            let name = entry.file_name().to_string_lossy().to_lowercase();
            if name.starts_with('.') && !is_dot_artwork(&name) {
                continue;
            }
            let path = entry.path();
            let alias = through_symlink || kind.is_symlink();
            let Some((is_dir, is_file)) = entry_kind(&path, kind, state.issues) else {
                continue;
            };
            if is_dir {
                if name == "samples" {
                    if let Ok(sample_entries) = std::fs::read_dir(&path) {
                        for sub in sample_entries.flatten() {
                            let sub_path = sub.path();
                            if ext(&sub_path) == "nkr" && sub_path.is_file() {
                                record_best(&mut artwork, sub_path, alias);
                            }
                        }
                    }
                } else if !state.nested.contains(&path_identity(&path)) {
                    stack.push((path, alias));
                }
                continue;
            }
            if !is_file {
                continue;
            }
            state.progress.files.fetch_add(1, Ordering::Relaxed);
            if name == "drumkit.xml" || is_ample_dbconfig_path(&path) {
                record_best(&mut files, path, alias);
                continue;
            }
            if is_ample_container_path(&path) {
                record_best(&mut ample_containers, path, alias);
                continue;
            }
            if is_toontrack_compound_file(&path) {
                record_best(&mut compound_files, path, alias);
                continue;
            }
            match ext(&path).as_str() {
                e if is_preset_ext(e) || BANKS.contains(&e) => {
                    record_best(&mut files, path, alias);
                }
                // Already reported by the directory listing.
                #[cfg(feature = "compat")]
                "pak" if unsupported_pack(&path) => {}
                e if ART.contains(&e) => record_best(&mut artwork, path, alias),
                e if AUDIO.contains(&e) => {}
                e if !COMPANIONS.contains(&e) => {
                    state.progress.other.fetch_add(1, Ordering::Relaxed);
                }
                _ => {}
            }
        }
    }
    art.extend(artwork.into_values().map(|(_, path)| path));
    let mut compounds: Vec<PathBuf> = compound_files.into_values().map(|(_, path)| path).collect();
    compounds.sort();
    for comp_path in compounds {
        state
            .stamps
            .extend(index::mtime(&comp_path).map(|t| (comp_path.clone(), t)));
        if let Ok(bytes) = std::fs::read(&comp_path) {
            for entry_name in parse_toontrack_block_names(&bytes, None) {
                presets.push(comp_path.join(entry_name));
            }
        }
    }
    let mut files: Vec<PathBuf> = files.into_values().map(|(_, path)| path).collect();
    files.sort();
    let mut banks = Vec::new();
    for path in files {
        let e = ext(&path);
        if BANKS.contains(&e.as_str()) {
            banks.push((path, e == "ufs"));
        } else {
            presets.push(path);
        }
    }
    for (path, is_ufs) in banks {
        if state.progress.canceled() {
            return;
        }
        bank_presets(
            &path,
            state.cache,
            state.inspect,
            state.issues,
            presets,
            state.protection,
        );
        if is_ufs {
            state
                .stamps
                .extend(index::mtime(&path).map(|t| (path.clone(), t)));
            art.push(path);
        }
    }
    if presets.is_empty() && !ample_containers.is_empty() {
        let mut containers: Vec<PathBuf> = ample_containers
            .into_values()
            .map(|(_, path)| path)
            .collect();
        containers.sort();
        presets.extend(containers);
    }
}

fn bank_presets(
    bank: &Path,
    cache: &mut Cache,
    inspect: BankInspector<'_>,
    issues: &mut Vec<Issue>,
    presets: &mut Vec<PathBuf>,
    library_protection: &mut ProtectionStatus,
) {
    let record = |prot: &ProtectionStatus,
                  reason: String,
                  unsupported: bool,
                  issues: &mut Vec<Issue>,
                  dst: &mut ProtectionStatus| {
        if prot.is_protected() && dst.is_open() {
            *dst = prot.clone();
        }
        let mut issue = issue_with_protection(bank, reason, prot.clone());
        issue.unsupported = unsupported;
        issues.push(issue);
    };
    match cache.bank_listing(bank, inspect) {
        Ok(listing) => {
            presets.extend(listing.presets.iter().map(|m| {
                m.split(['/', '\\'])
                    .filter(|s| !s.is_empty())
                    .fold(bank.to_path_buf(), |acc, seg| acc.join(seg))
            }));
            if listing.protection.is_protected() {
                let reason = listing.protection.to_string();
                record(
                    &listing.protection,
                    reason,
                    false,
                    issues,
                    library_protection,
                );
            }
        }
        Err(err) => record(
            &err.protection,
            err.reason,
            err.unsupported,
            issues,
            library_protection,
        ),
    }
}

/// Where a picture stands among a library's banner candidates; lower first.
fn art_rank(path: &Path) -> usize {
    let name = file_name(path).to_ascii_lowercase();
    let clean = name.trim_start_matches('.');
    let in_pa_or_ni_image = {
        let mut prev_res = false;
        path.components().any(|c| {
            let s = c.as_os_str().to_str().unwrap_or("");
            let hit = prev_res && s.eq_ignore_ascii_case("image");
            prev_res =
                s.eq_ignore_ascii_case("paresources") || s.eq_ignore_ascii_case("ni resources");
            hit
        })
    };
    let in_pictures = path.components().any(|c| {
        c.as_os_str()
            .to_str()
            .is_some_and(|s| s.eq_ignore_ascii_case("pictures"))
    });
    match ext(path).as_str() {
        _ if matches!(
            clean,
            "wallpaper.png"
                | "wallpaper.webp"
                | "wallpaper.tga"
                | "wallpaper.jpg"
                | "wallpaper.jpeg"
        ) =>
        {
            0
        }
        _ if clean.contains("libbrowser")
            || matches!(
                clean,
                "mst_artwork.png"
                    | "mst_artwork.webp"
                    | "mst_artwork.tga"
                    | "vb_artwork.png"
                    | "vb_artwork.webp"
                    | "vb_artwork.tga"
                    | "mst_logo.png"
                    | "oso_logo.png"
            )
            || (in_pa_or_ni_image && !in_pictures) =>
        {
            1
        }
        "nicnt" => 2,
        "nkr" => 3,
        "ufs" => 10,
        _ => {
            let base = 5 + ["cover", "artwork", "banner", "logo", "background"]
                .iter()
                .position(|word| clean.contains(word))
                .unwrap_or(6);
            if in_pictures { base + 3 } else { base }
        }
    }
}

/// `libraries` sorted by name, each name made unique: vendor in brackets, then number.
pub(crate) fn unique(mut libraries: Vec<Library>) -> Vec<Library> {
    libraries.sort_by_cached_key(|l| (natural(&l.name), l.dir.clone()));
    let mut taken = BTreeSet::new();
    for library in &mut libraries {
        let mut name = library.name.clone();
        if taken.contains(&name) && !library.vendor.is_empty() {
            name = format!("{} ({})", library.name, library.vendor);
        }
        let mut n = 2;
        while taken.contains(&name) {
            name = format!("{} {n}", library.name);
            n += 1;
        }
        taken.insert(name.clone());
        library.name = name;
    }
    libraries
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dot_wallpapers_paresources_and_samples_nkr_rank_ahead_of_skin_pictures() {
        assert!(is_dot_artwork(".wallpaper.png"));
        assert!(is_dot_artwork(".wallpaper.webp"));
        assert!(is_dot_artwork(".wallpaper.tga"));
        assert!(is_dot_artwork(".libbrowser.png"));
        assert!(!is_dot_artwork(".ds_store"));
        assert!(!is_dot_artwork(".git"));

        let r_dot_wp = art_rank(Path::new("/lib/.wallpaper.png"));
        let r_tga_wp = art_rank(Path::new("/lib/wallpaper.tga"));
        let r_webp_wp = art_rank(Path::new("/lib/.wallpaper.webp"));
        let r_pa_img = art_rank(Path::new("/lib/PAResources/image/Studio/VB_artwork.png"));
        let r_mst_logo = art_rank(Path::new("/lib/NI Resources/image/MST_logo.png"));
        let r_nicnt = art_rank(Path::new("/lib/Areia.nicnt"));
        let r_nkr = art_rank(Path::new("/lib/Samples/Studio Drummer.nkr"));
        let r_skin_logo = art_rank(Path::new("/lib/Resources/pictures/logo.png"));

        assert_eq!((r_dot_wp, r_tga_wp, r_webp_wp), (0, 0, 0));
        assert_eq!((r_pa_img, r_mst_logo), (1, 1));
        assert_eq!(r_nicnt, 2);
        assert_eq!(r_nkr, 3);
        assert!(
            r_skin_logo > r_nkr,
            "UI skin sprites in Resources/pictures/ ({r_skin_logo}) must rank after containers ({r_nkr})"
        );
    }

    #[cfg(feature = "compat")]
    #[test]
    fn unsupported_packs_are_counted_once_and_never_catalogued() {
        let dir = std::env::temp_dir().join(format!("kontra-pack-scan-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        for file in ["one.pak", "two.PAK", "three.pak"] {
            std::fs::write(dir.join(file), b"IKMPAK").unwrap();
        }
        std::fs::write(dir.join("other.pak"), b"other file").unwrap();
        let catalog = scan(
            &[Root {
                path: dir.clone(),
                single: false,
                auto: false,
            }],
            &Progress::default(),
            &mut Cache::default(),
            &|_| Ok(Vec::new()),
        )
        .unwrap();
        assert!(catalog.libraries.is_empty());
        assert_eq!(catalog.issues.len(), 3);
        assert!(catalog.issues.iter().all(|issue| issue.unsupported));
        assert_eq!(
            catalog.roots[0].skipped,
            [("other file types", 1), ("unsupported format", 3)]
        );
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn ample_state_presets_are_recognized_and_scanned_as_ample_libraries() {
        for ext in [
            "agmstate",
            "agvcstate",
            "amhstate",
            "ampstate",
            "agfstate",
            "agtstate",
            "agpfstate",
            "ACPF",
            "aspreset",
            "amp",
        ] {
            assert!(is_ample_preset_ext(ext), "expected Ample preset ext: {ext}");
        }
        for bad in ["state", "nki", "xml", "bstate", "agm_state", "sfz"] {
            assert!(!is_ample_preset_ext(bad), "unexpected Ample ext: {bad}");
        }

        let dir = std::env::temp_dir().join(format!(
            "kontra-ample-state-scan-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        let agvc = dir.join("AGVC");
        std::fs::create_dir_all(agvc.join("Configs")).unwrap();
        std::fs::create_dir_all(agvc.join("Presets")).unwrap();
        std::fs::write(
            agvc.join("Configs/AGVC_inst.xml"),
            r#"<PROPERTIES><VALUE name="InstDir" val="D:\Libraries\Ample\AGVC_Library"/></PROPERTIES>"#,
        )
        .unwrap();
        std::fs::write(agvc.join("Presets/Default.agvcstate"), "<Preset/>").unwrap();
        std::fs::write(agvc.join("Presets/Highway.agvcstate"), "<Preset/>").unwrap();

        let mut cache = Cache::default();
        let progress = Progress::default();
        let catalog = scan(
            &[Root {
                path: dir.clone(),
                single: false,
                auto: false,
            }],
            &progress,
            &mut cache,
            &|_| Ok(Vec::new()),
        )
        .expect("scan completed");
        assert_eq!(catalog.libraries.len(), 1);
        assert_eq!(catalog.libraries[0].name, "AGVC");
        assert_eq!(catalog.libraries[0].format, Format::Ample);
        assert_eq!(catalog.libraries[0].presets.len(), 2);
        assert_eq!(catalog.roots[0].health(), FolderHealth::Ok);
        assert_eq!(catalog.roots[0].patches(), 2);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn root_status_health_maps_errors_and_empty_cleanly() {
        let ok = RootStatus {
            libraries: 2,
            format_counts: vec![(Format::Kontakt, 2, 15)],
            ..RootStatus::default()
        };
        assert_eq!(ok.health(), FolderHealth::Ok);
        assert_eq!(ok.patches(), 15);

        let empty = RootStatus::default();
        assert_eq!(empty.health(), FolderHealth::Empty);

        let missing = RootStatus {
            error: Some(Issue {
                kind: Some(std::io::ErrorKind::NotFound),
                reason: "not found".into(),
                ..Issue::default()
            }),
            ..RootStatus::default()
        };
        assert_eq!(missing.health(), FolderHealth::Missing);

        let denied = RootStatus {
            error: Some(Issue {
                kind: Some(std::io::ErrorKind::PermissionDenied),
                reason: "permission denied".into(),
                ..Issue::default()
            }),
            ..RootStatus::default()
        };
        assert_eq!(denied.health(), FolderHealth::PermissionDenied);

        let other = RootStatus {
            error: Some(Issue {
                kind: Some(std::io::ErrorKind::Other),
                reason: "i/o fault".into(),
                ..Issue::default()
            }),
            ..RootStatus::default()
        };
        assert_eq!(other.health(), FolderHealth::Error("i/o fault".into()));
    }

    #[test]
    fn toontrack_scan_filters_dummy_and_uninstalled_combined_presets_and_folds_installed() {
        let root =
            std::env::temp_dir().join(format!("kontra-lib-tt-combined-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);

        // Root A: Wine ProgramData/Toontrack with SL-Dummy + CombinedPresets (1 installed, 2 uninstalled)
        let root_a = root.join("ProgramData/Toontrack");
        let dummy = root_a.join("Superior Drummer 3/SL-Dummy");
        std::fs::create_dir_all(dummy.join("Sounds")).unwrap();
        std::fs::write(dummy.join("Name"), b"\"Dummy ERROR\" SL-Dummy\n").unwrap();
        std::fs::write(dummy.join("Sounds/soundb0.obw"), b"RIFF").unwrap();
        std::fs::write(dummy.join("Configs"), b"").unwrap();
        assert_eq!(toontrack_title(&dummy), None);

        let cp = root_a.join("Superior2/CombinedPresets");
        for (lib_id, pack, preset_name) in [
            ("SL-Avatar", "Joe Sturgis Avatar Pack", "Re-Rock"),
            ("SL-Allaire", "Allaire Pack", "Fake Allaire Kit"),
            ("EZPOPROCK", "PopRock Pack", "Fake PopRock Kit"),
        ] {
            let dir = cp.join(lib_id);
            std::fs::create_dir_all(&dir).unwrap();
            std::fs::write(
                dir.join(pack),
                format!("\"{preset_name}\" {{\nHQ {{ soundlib {lib_id} }}\n}}\n"),
            )
            .unwrap();
        }

        // Root B: Installed SL-Avatar library in a separate nested folder
        let root_b = root.join("Libraries");
        let avatar = root_b.join("Superior Drummer/EZDrummer/SL-Avatar");
        std::fs::create_dir_all(avatar.join("Sounds")).unwrap();
        std::fs::write(avatar.join("Name"), b"\"N.Y. - AVATAR\" SL-AVATAR\n").unwrap();
        std::fs::write(avatar.join("Sounds/soundb0.obw"), b"RIFF").unwrap();
        std::fs::write(
            avatar.join("compoundpresetconf"),
            "\"Avatar Default\" {\nHQ { soundlib SL-AVATAR }\n}\n",
        )
        .unwrap();

        let mut cache = Cache::default();
        let progress = Progress::default();
        let catalog = scan(
            &[
                Root {
                    path: root_a,
                    single: false,
                    auto: false,
                },
                Root {
                    path: root_b,
                    single: false,
                    auto: false,
                },
            ],
            &progress,
            &mut cache,
            &|_| Ok(Vec::new()),
        )
        .expect("scan completed");

        // Only SL-Avatar should survive: SL-Dummy, SL-Allaire, and EZPOPROCK are filtered out.
        assert_eq!(
            catalog.libraries.len(),
            1,
            "got: {:?}",
            catalog
                .libraries
                .iter()
                .map(|l| &l.name)
                .collect::<Vec<_>>()
        );
        let lib = &catalog.libraries[0];
        assert_eq!(lib.name, "N.Y. - AVATAR");
        assert_eq!(lib.format, Format::Toontrack);
        let names: Vec<String> = lib
            .presets
            .iter()
            .map(|p| p.file_name().unwrap().to_string_lossy().into_owned())
            .collect();
        assert!(names.contains(&"Avatar Default".to_owned()), "{names:?}");
        assert!(names.contains(&"Re-Rock".to_owned()), "{names:?}");
        assert!(!names.contains(&"Fake Allaire Kit".to_owned()), "{names:?}");
        assert!(!names.contains(&"Fake PopRock Kit".to_owned()), "{names:?}");

        let _ = std::fs::remove_dir_all(&root);
    }
}
