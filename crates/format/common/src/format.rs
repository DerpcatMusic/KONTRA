//! Unified sampler format contract, protection diagnostics, and format registry
//! (`06-FORMATS.md`).

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::fs::File;
use std::io::{self, Read};
use std::path::{Path, PathBuf};

use kontra_ir as ir;
use serde::{Deserialize, Serialize};

use crate::Notes;

const SNIFF_HEAD_BYTES: usize = 64;

/// The sniffed `head` as text, without a leading BOM.
#[must_use]
pub fn head_text(head: &[u8]) -> &str {
    let text = match std::str::from_utf8(head) {
        Ok(text) => text,
        Err(e) if e.error_len().is_none() => head
            .get(..e.valid_up_to())
            .and_then(|valid| std::str::from_utf8(valid).ok())
            .unwrap_or_default(),
        Err(_) => "",
    };
    text.trim_start_matches('\u{feff}')
}

/// Directory names skipped during standard instrument scans (ASCII lowercase).
pub const STANDARD_SKIP_DIRS: &[&str] =
    &["samples", "documentation", "documents", "docs", "resources"];

/// Walks `root` (a single file or directory tree) in deterministic sorted order,
/// invoking `on_file` for each regular file encountered.
pub fn scan_dir(
    root: &Path,
    out: &mut dyn ScanSink,
    mut on_file: impl FnMut(&Path, &mut dyn ScanSink),
) -> Result<(), FormatError> {
    let root_meta = std::fs::metadata(root).map_err(|err| map_root_io_error(root, err))?;
    if root_meta.is_file() {
        on_file(root, out);
        return Ok(());
    }
    if !root_meta.is_dir() {
        return Ok(());
    }
    let root_entries = std::fs::read_dir(root).map_err(|err| map_root_io_error(root, err))?;
    let mut visited = BTreeSet::from([root.canonicalize().unwrap_or_else(|_| root.to_path_buf())]);
    let (mut stack, mut files) = (Vec::new(), BTreeSet::new());
    process_dir_entries(
        root,
        root_entries,
        out,
        &mut on_file,
        &mut stack,
        &mut files,
    );

    while let Some(dir) = stack.pop() {
        if !visited.insert(dir.canonicalize().unwrap_or_else(|_| dir.clone())) {
            continue;
        }
        match std::fs::read_dir(&dir) {
            Ok(entries) => {
                process_dir_entries(&dir, entries, out, &mut on_file, &mut stack, &mut files)
            }
            Err(err) => out.issue(&dir, err.to_string(), ProtectionStatus::Open),
        }
    }
    Ok(())
}

fn map_root_io_error(root: &Path, err: io::Error) -> FormatError {
    if err.kind() == io::ErrorKind::NotFound {
        FormatError::not_found(root, err.to_string())
    } else {
        FormatError::io(root, err)
    }
}

fn process_dir_entries(
    dir: &Path,
    entries: std::fs::ReadDir,
    out: &mut dyn ScanSink,
    on_file: &mut impl FnMut(&Path, &mut dyn ScanSink),
    stack: &mut Vec<PathBuf>,
    files: &mut BTreeSet<(PathBuf, Option<std::ffi::OsString>)>,
) {
    let mut paths = Vec::new();
    for entry in entries {
        match entry {
            Ok(entry) => paths.push(entry.path()),
            Err(err) => out.issue(dir, err.to_string(), ProtectionStatus::Open),
        }
    }
    paths.sort();

    let mut child_dirs = Vec::new();
    for path in paths {
        let name = path
            .file_name()
            .map(|n| n.to_string_lossy().to_ascii_lowercase())
            .unwrap_or_default();
        if name.starts_with('.') {
            continue;
        }
        let meta = match std::fs::metadata(&path) {
            Ok(meta) => meta,
            Err(err) => {
                out.issue(&path, err.to_string(), ProtectionStatus::Open);
                continue;
            }
        };
        if meta.is_dir() {
            if !STANDARD_SKIP_DIRS.contains(&name.as_str()) {
                child_dirs.push(path);
            }
        } else if meta.is_file() {
            let real = path.canonicalize().unwrap_or_else(|_| path.clone());
            let ext = path.extension().map(|e| e.to_ascii_lowercase());
            if files.insert((real, ext)) {
                on_file(&path, out);
            }
        }
    }
    stack.extend(child_dirs.into_iter().rev());
}

macro_rules! define_formats {
    ($($variant:ident => ($slug:literal, $label:literal)),+ $(,)?) => {
        /// Stable identifier for a sampler instrument format.
        #[non_exhaustive]
        #[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
        pub enum FormatId {
            $($variant,)+
        }

        impl FormatId {
            /// Short lowercase identifier suitable for logs, CLI flags, and caches.
            #[must_use]
            pub const fn as_str(self) -> &'static str {
                match self { $(Self::$variant => $slug,)+ }
            }

            /// Human-readable display label for browser tabs and diagnostics.
            #[must_use]
            pub const fn display_name(self) -> &'static str {
                match self { $(Self::$variant => $label,)+ }
            }
        }

        impl fmt::Display for FormatId {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str(self.display_name())
            }
        }
    };
}

define_formats! {
    Kontakt => ("kontakt", "Kontakt"),
    Uvi => ("uvi", "UVI"),
    Sfz => ("sfz", "SFZ"),
    Sf2 => ("sf2", "SoundFont 2"),
    DecentSampler => ("decentsampler", "Decent Sampler"),
    Hydrogen => ("hydrogen", "Hydrogen"),
    Toontrack => ("toontrack", "Toontrack"),
    Ample => ("ample", "Ample Sound"),
    Native => ("native", "KONTRA Native"),
}

/// How strongly a [`Format`] recognizes a given path and header prefix.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Confidence {
    #[default]
    None,
    Extension,
    Header,
    Exact,
}

impl Confidence {
    #[must_use]
    pub const fn is_match(self) -> bool {
        !matches!(self, Self::None)
    }
}

/// Proprietary protection or licensing system guarding a container or preset.
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum ProtectionSystem {
    PaceIlok,
    NativeAccess,
    Unknown(String),
}

impl fmt::Display for ProtectionSystem {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::PaceIlok => f.write_str("PACE / iLok"),
            Self::NativeAccess => f.write_str("Native Access"),
            Self::Unknown(name) => f.write_str(name),
        }
    }
}

/// Whether an instrument, bank, or container can be read openly or is DRM-blocked.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum ProtectionStatus {
    #[default]
    Open,
    Protected {
        system: ProtectionSystem,
        detail: String,
    },
}

impl ProtectionStatus {
    #[must_use]
    pub fn protected(system: ProtectionSystem, detail: impl Into<String>) -> Self {
        Self::Protected {
            system,
            detail: detail.into(),
        }
    }

    #[must_use]
    pub const fn is_open(&self) -> bool {
        matches!(self, Self::Open)
    }

    #[must_use]
    pub const fn is_protected(&self) -> bool {
        matches!(self, Self::Protected { .. })
    }

    #[must_use]
    pub const fn system(&self) -> Option<&ProtectionSystem> {
        match self {
            Self::Open => None,
            Self::Protected { system, .. } => Some(system),
        }
    }

    #[must_use]
    pub fn detail(&self) -> Option<&str> {
        match self {
            Self::Open => None,
            Self::Protected { detail, .. } => Some(detail.as_str()),
        }
    }
}

impl fmt::Display for ProtectionStatus {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Open => f.write_str("open"),
            Self::Protected { system, detail } if detail.is_empty() => {
                write!(f, "protected ({system})")
            }
            Self::Protected { system, detail } => write!(f, "protected ({system}): {detail}"),
        }
    }
}

/// Structured error returned by [`Format`] operations.
#[derive(Debug, thiserror::Error)]
pub enum FormatError {
    #[error("{}: {status}", path.display())]
    Protected {
        path: PathBuf,
        status: ProtectionStatus,
    },
    #[error("{}: {source}", path.display())]
    Io {
        path: PathBuf,
        #[source]
        source: io::Error,
    },
    #[error("{}: not found: {detail}", path.display())]
    NotFound { path: PathBuf, detail: String },
    #[error("{}: unsupported: {detail}", path.display())]
    Unsupported { path: PathBuf, detail: String },
    #[error("{}: {what}: {detail}", path.display())]
    Malformed {
        path: PathBuf,
        what: &'static str,
        detail: String,
    },
}

impl FormatError {
    #[must_use]
    pub fn protected(path: impl Into<PathBuf>, status: ProtectionStatus) -> Self {
        Self::Protected {
            path: path.into(),
            status,
        }
    }

    #[must_use]
    pub fn io(path: impl Into<PathBuf>, source: io::Error) -> Self {
        Self::Io {
            path: path.into(),
            source,
        }
    }

    #[must_use]
    pub fn not_found(path: impl Into<PathBuf>, detail: impl Into<String>) -> Self {
        Self::NotFound {
            path: path.into(),
            detail: detail.into(),
        }
    }

    #[must_use]
    pub fn unsupported(path: impl Into<PathBuf>, detail: impl Into<String>) -> Self {
        Self::Unsupported {
            path: path.into(),
            detail: detail.into(),
        }
    }

    #[must_use]
    pub fn malformed(
        path: impl Into<PathBuf>,
        what: &'static str,
        detail: impl Into<String>,
    ) -> Self {
        Self::Malformed {
            path: path.into(),
            what,
            detail: detail.into(),
        }
    }

    #[must_use]
    pub const fn protection(&self) -> Option<&ProtectionStatus> {
        match self {
            Self::Protected { status, .. } => Some(status),
            _ => None,
        }
    }

    #[must_use]
    pub fn path(&self) -> &Path {
        match self {
            Self::Protected { path, .. }
            | Self::Io { path, .. }
            | Self::NotFound { path, .. }
            | Self::Unsupported { path, .. }
            | Self::Malformed { path, .. } => path.as_path(),
        }
    }
}

/// Addresses a loadable instrument file or a member inside a bank/container.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct EntryRef {
    pub path: PathBuf,
    pub member: Option<String>,
}

impl EntryRef {
    #[must_use]
    pub fn new(path: impl Into<PathBuf>) -> Self {
        Self {
            path: path.into(),
            member: None,
        }
    }

    #[must_use]
    pub fn with_member(path: impl Into<PathBuf>, member: impl Into<String>) -> Self {
        Self {
            path: path.into(),
            member: Some(member.into()),
        }
    }

    #[must_use]
    pub fn full_path(&self) -> PathBuf {
        match &self.member {
            Some(member) if !member.is_empty() => self.path.join(member),
            _ => self.path.clone(),
        }
    }
}

impl From<PathBuf> for EntryRef {
    fn from(path: PathBuf) -> Self {
        Self::new(path)
    }
}

impl From<&Path> for EntryRef {
    fn from(path: &Path) -> Self {
        Self::new(path)
    }
}

/// A single instrument or bank entry discovered during [`Format::scan`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ScanEntry {
    pub format: FormatId,
    pub path: PathBuf,
    pub name: String,
    pub protection: ProtectionStatus,
}

/// Sink receiving entries and scan issues produced by [`Format::scan`].
pub trait ScanSink {
    fn entry(&mut self, entry: ScanEntry);
    fn issue(&mut self, path: &Path, reason: String, protection: ProtectionStatus);
}

/// In-memory [`ScanSink`] collecting all discovered entries and issues.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ScanCollector {
    pub entries: Vec<ScanEntry>,
    pub issues: Vec<(PathBuf, String, ProtectionStatus)>,
}

impl ScanSink for ScanCollector {
    fn entry(&mut self, entry: ScanEntry) {
        self.entries.push(entry);
    }

    fn issue(&mut self, path: &Path, reason: String, protection: ProtectionStatus) {
        self.issues.push((path.to_path_buf(), reason, protection));
    }
}

/// Options supplied by callers when loading an instrument via [`Format::load`].
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LoadOptions {
    pub known_instruments: Vec<PathBuf>,
    /// Format-defined load-time options (`option -> value`), e.g. from `Binding::Rebuild`.
    pub overrides: BTreeMap<String, String>,
}

/// Shared load context passed into [`Format::load`].
pub struct LoadCx<'a> {
    pub diag: &'a mut Notes,
    pub options: &'a LoadOptions,
    /// User-registered library search roots (e.g. from Settings) for formats
    /// whose presets reference external sound libraries (such as SDX/EZX).
    pub library_roots: Vec<PathBuf>,
}

impl<'a> LoadCx<'a> {
    #[must_use]
    pub fn new(diag: &'a mut Notes, options: &'a LoadOptions) -> Self {
        Self {
            diag,
            options,
            library_roots: Vec::new(),
        }
    }

    /// Attaches user-configured library search roots to this load context.
    #[must_use]
    pub fn with_library_roots(mut self, roots: Vec<PathBuf>) -> Self {
        self.library_roots = roots;
        self
    }

    /// Returns the user-configured library search roots.
    #[must_use]
    pub fn library_roots(&self) -> &[PathBuf] {
        &self.library_roots
    }
}

/// Uniform contract implemented by each sampler format translator crate.
pub trait Format: Send + Sync + 'static {
    fn id(&self) -> FormatId;
    fn sniff(&self, path: &Path, head: &[u8]) -> Confidence;
    fn protection(&self, _path: &Path) -> Result<ProtectionStatus, FormatError> {
        Ok(ProtectionStatus::Open)
    }
    fn scan(&self, root: &Path, out: &mut dyn ScanSink) -> Result<(), FormatError>;
    fn load(&self, entry: &EntryRef, cx: &mut LoadCx<'_>) -> Result<ir::Instrument, FormatError>;
}

/// Runtime registry of [`Format`] implementations for sniffing, scanning, and loading.
#[derive(Default)]
pub struct Registry {
    formats: Vec<Box<dyn Format>>,
}

impl fmt::Debug for Registry {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let ids: Vec<FormatId> = self.formats.iter().map(|fmt| fmt.id()).collect();
        f.debug_struct("Registry").field("formats", &ids).finish()
    }
}

impl Registry {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    pub fn register<F: Format>(&mut self, format: F) -> &mut Self {
        self.formats.push(Box::new(format));
        self
    }

    #[must_use]
    pub fn formats(&self) -> &[Box<dyn Format>] {
        &self.formats
    }

    #[must_use]
    pub fn by_id(&self, id: FormatId) -> Option<&dyn Format> {
        self.formats
            .iter()
            .find(|fmt| fmt.id() == id)
            .map(Box::as_ref)
    }

    /// Finds the highest-confidence format matching `path` and leading bytes `head`.
    #[must_use]
    pub fn sniff(&self, path: &Path, head: &[u8]) -> Option<(&dyn Format, Confidence)> {
        let mut best: Option<(&dyn Format, Confidence)> = None;
        for fmt in &self.formats {
            let confidence = fmt.sniff(path, head);
            if confidence.is_match() && best.is_none_or(|(_, cur)| confidence > cur) {
                best = Some((fmt.as_ref(), confidence));
            }
        }
        best
    }

    /// Reads up to 64 leading bytes from `path` (or its backing container) and sniffs.
    pub fn sniff_file(&self, path: &Path) -> io::Result<Option<(&dyn Format, Confidence)>> {
        let mut buf = [0u8; SNIFF_HEAD_BYTES];
        let head = if path.is_file() {
            read_head(path, &mut buf)?
        } else if let Some(container) = path.ancestors().skip(1).find(|p| p.is_file()) {
            read_head(container, &mut buf)?
        } else {
            &[]
        };
        Ok(self.sniff(path, head))
    }

    fn resolve_format(&self, path: &Path) -> Result<&dyn Format, FormatError> {
        self.sniff_file(path)
            .map_err(|e| FormatError::io(path, e))?
            .map(|(fmt, _)| fmt)
            .ok_or_else(|| {
                FormatError::unsupported(path, "no registered format recognizes this file")
            })
    }

    pub fn probe_protection(&self, path: &Path) -> Result<ProtectionStatus, FormatError> {
        self.resolve_format(path)?.protection(path)
    }

    pub fn scan(&self, root: &Path, out: &mut dyn ScanSink) -> Result<(), FormatError> {
        for fmt in &self.formats {
            fmt.scan(root, out)?;
        }
        Ok(())
    }

    pub fn load(&self, path: &Path, cx: &mut LoadCx<'_>) -> Result<ir::Instrument, FormatError> {
        self.resolve_format(path)?.load(&EntryRef::new(path), cx)
    }
}

fn read_head<'a>(path: &Path, buf: &'a mut [u8]) -> io::Result<&'a [u8]> {
    let mut file = File::open(path)?;
    let mut filled = 0;
    while filled < buf.len() {
        let Some(dst) = buf.get_mut(filled..) else {
            break;
        };
        match file.read(dst) {
            Ok(0) => break,
            Ok(n) => filled += n,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(e),
        }
    }
    Ok(buf.get(..filled).unwrap_or_default())
}

#[cfg(test)]
mod tests {
    use super::*;

    struct StubFormat {
        id: FormatId,
        ext: &'static str,
        magic: &'static [u8],
        protected: bool,
    }

    impl Format for StubFormat {
        fn id(&self) -> FormatId {
            self.id
        }

        fn sniff(&self, path: &Path, head: &[u8]) -> Confidence {
            let ext_match = path
                .extension()
                .is_some_and(|e| e.eq_ignore_ascii_case(self.ext));
            let magic_match = !self.magic.is_empty() && head.starts_with(self.magic);
            match (ext_match, magic_match) {
                (true, true) => Confidence::Exact,
                (false, true) => Confidence::Header,
                (true, false) => Confidence::Extension,
                (false, false) => Confidence::None,
            }
        }

        fn protection(&self, _path: &Path) -> Result<ProtectionStatus, FormatError> {
            if self.protected {
                Ok(ProtectionStatus::protected(
                    ProtectionSystem::PaceIlok,
                    "requires PACE/iLok license",
                ))
            } else {
                Ok(ProtectionStatus::Open)
            }
        }

        fn scan(&self, root: &Path, out: &mut dyn ScanSink) -> Result<(), FormatError> {
            let status = self.protection(root)?;
            if status.is_protected() {
                out.issue(root, status.to_string(), status);
            } else {
                out.entry(ScanEntry {
                    format: self.id,
                    path: root.join(format!("patch.{}", self.ext)),
                    name: "patch".into(),
                    protection: status,
                });
            }
            Ok(())
        }

        fn load(
            &self,
            entry: &EntryRef,
            _cx: &mut LoadCx<'_>,
        ) -> Result<ir::Instrument, FormatError> {
            if self.protected {
                return Err(FormatError::protected(
                    entry.full_path(),
                    ProtectionStatus::protected(
                        ProtectionSystem::PaceIlok,
                        "requires PACE/iLok license",
                    ),
                ));
            }
            Ok(ir::Instrument {
                name: format!("loaded-{}", self.id.as_str()),
                source_path: Some(entry.full_path()),
                ..ir::Instrument::DEFAULT
            })
        }
    }

    #[test]
    fn registry_prefers_highest_confidence_match() {
        let mut reg = Registry::new();
        reg.register(StubFormat {
            id: FormatId::Kontakt,
            ext: "nki",
            magic: b"KONT",
            protected: false,
        });
        reg.register(StubFormat {
            id: FormatId::Uvi,
            ext: "ufs",
            magic: b"UFS2",
            protected: true,
        });

        let (fmt, conf) = reg.sniff(Path::new("misnamed.nki"), b"UFS2rest").unwrap();
        assert_eq!(fmt.id(), FormatId::Uvi);
        assert_eq!(conf, Confidence::Header);

        let (fmt, conf) = reg.sniff(Path::new("bank.ufs"), b"UFS2rest").unwrap();
        assert_eq!(fmt.id(), FormatId::Uvi);
        assert_eq!(conf, Confidence::Exact);

        assert!(reg.sniff(Path::new("readme.txt"), b"hello").is_none());
    }

    #[test]
    fn protected_format_reports_structured_error_and_scan_issue() {
        let mut reg = Registry::new();
        reg.register(StubFormat {
            id: FormatId::Uvi,
            ext: "ufs",
            magic: b"UFS2",
            protected: true,
        });

        let mut collector = ScanCollector::default();
        reg.scan(Path::new("/libs/locked.ufs"), &mut collector)
            .unwrap();
        assert!(collector.entries.is_empty());
        assert_eq!(collector.issues.len(), 1);
        assert!(collector.issues[0].2.is_protected());
        assert_eq!(
            collector.issues[0].2.system(),
            Some(&ProtectionSystem::PaceIlok)
        );

        let mut notes = Notes::default();
        let opts = LoadOptions::default();
        let mut cx = LoadCx::new(&mut notes, &opts);
        let err = reg
            .load(Path::new("/libs/locked.ufs"), &mut cx)
            .unwrap_err();
        assert!(err.protection().is_some_and(ProtectionStatus::is_protected));
        assert!(err.to_string().contains("PACE / iLok"));
    }

    #[test]
    fn protection_status_accessors_and_display() {
        let open = ProtectionStatus::Open;
        let locked = ProtectionStatus::protected(
            ProtectionSystem::NativeAccess,
            "missing .nicnt access keys",
        );
        assert!(open.is_open());
        assert!(!open.is_protected());
        assert!(locked.is_protected());
        assert_eq!(locked.system(), Some(&ProtectionSystem::NativeAccess));
        assert_eq!(locked.detail(), Some("missing .nicnt access keys"));
        assert!(locked.to_string().contains("Native Access"));
    }

    #[test]
    fn scan_dir_propagates_root_not_found_and_walks_deterministically() {
        let root = std::env::temp_dir().join(format!("kontra-scan-dir-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);

        let mut collector = ScanCollector::default();
        let err = scan_dir(&root.join("missing"), &mut collector, |_, _| {}).unwrap_err();
        assert!(matches!(err, FormatError::NotFound { .. }), "got {err:?}");

        std::fs::create_dir_all(root.join("B_Dir")).unwrap();
        std::fs::create_dir_all(root.join("A_Dir")).unwrap();
        std::fs::create_dir_all(root.join("Samples")).unwrap();
        std::fs::create_dir_all(root.join("Docs")).unwrap();
        std::fs::create_dir_all(root.join(".hidden")).unwrap();
        std::fs::write(root.join("z.sfz"), b"").unwrap();
        std::fs::write(root.join("a.sfz"), b"").unwrap();
        std::fs::write(root.join(".dot.sfz"), b"").unwrap();
        std::fs::write(root.join(".hidden/secret.sfz"), b"").unwrap();
        std::fs::write(root.join("Samples/skip.sfz"), b"").unwrap();
        std::fs::write(root.join("Docs/skip.sfz"), b"").unwrap();
        std::fs::write(root.join("A_Dir/first.sfz"), b"").unwrap();
        std::fs::write(root.join("B_Dir/second.sfz"), b"").unwrap();

        #[cfg(unix)]
        std::os::unix::fs::symlink(&root, root.join("A_Dir/cycle")).unwrap();

        let mut seen = Vec::new();
        scan_dir(&root, &mut collector, |path, _| {
            seen.push(path.strip_prefix(&root).unwrap().to_path_buf());
        })
        .unwrap();
        assert_eq!(
            seen,
            vec![
                PathBuf::from("a.sfz"),
                PathBuf::from("z.sfz"),
                PathBuf::from("A_Dir/first.sfz"),
                PathBuf::from("B_Dir/second.sfz"),
            ]
        );

        // Single-file root visits that file directly.
        let mut single = Vec::new();
        scan_dir(&root.join("a.sfz"), &mut collector, |path, _| {
            single.push(path.to_path_buf());
        })
        .unwrap();
        assert_eq!(single, vec![root.join("a.sfz")]);

        std::fs::remove_dir_all(&root).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn scan_dir_visits_a_symlinked_file_once() {
        let root = std::env::temp_dir().join(format!("kontra-scan-alias-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(root.join("patch.sfz"), b"").unwrap();
        std::fs::write(root.join("other.sfz"), b"").unwrap();
        std::os::unix::fs::symlink(root.join("patch.sfz"), root.join("alias.sfz")).unwrap();
        // Sorts first but has another extension: must not hide `other.sfz`'s target.
        std::os::unix::fs::symlink(root.join("other.sfz"), root.join("a.txt")).unwrap();

        let mut seen = Vec::new();
        scan_dir(&root, &mut ScanCollector::default(), |path, _| {
            seen.push(path.strip_prefix(&root).unwrap().to_path_buf());
        })
        .unwrap();
        assert_eq!(
            seen,
            vec![
                PathBuf::from("a.txt"),
                PathBuf::from("alias.sfz"),
                PathBuf::from("other.sfz")
            ]
        );

        std::fs::remove_dir_all(&root).unwrap();
    }
}
