//! Unified sampler format contract, protection diagnostics, and format registry
//! (`06-FORMATS.md`).

use std::borrow::Cow;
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

/// High-level openness/tier classification for a registered sampler format.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum FormatCategory {
    /// KONTRA's own native `.kontra` format.
    Native,
    /// Open or community-specified formats (`SFZ`, `SF2`, `DecentSampler`, `Hydrogen`, custom).
    Open,
    /// Third-party compatibility formats (`Kontakt`, `UVI`, `Toontrack`, `Ample`).
    Compat,
}

/// Stable identifier for a sampler instrument format.
///
/// Built-in formats carry typed variants; dynamically registered open or
/// third-party formats use [`FormatId::Custom`] paired with a [`FormatDescriptor`].
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum FormatId {
    Kontakt,
    Uvi,
    Sfz,
    Sf2,
    DecentSampler,
    Hydrogen,
    Toontrack,
    Ample,
    Native,
    /// Open slot for dynamically registered formats outside the built-in list.
    Custom(u32),
}

impl FormatId {
    /// Derives a deterministic [`FormatId::Custom`] token from an arbitrary format slug.
    #[must_use]
    pub const fn custom_from_slug(slug: &str) -> Self {
        // 32-bit FNV-1a over ASCII lowercase bytes (slice pattern avoids indexing).
        let mut rest = slug.as_bytes();
        let mut h: u32 = 0x811c_9dc5;
        while let [head, tail @ ..] = rest {
            let b = head.to_ascii_lowercase();
            h ^= b as u32;
            h = h.wrapping_mul(0x0100_0193);
            rest = tail;
        }
        Self::Custom(h)
    }

    /// Short lowercase identifier suitable for logs, CLI flags, and caches.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Kontakt => "kontakt",
            Self::Uvi => "uvi",
            Self::Sfz => "sfz",
            Self::Sf2 => "sf2",
            Self::DecentSampler => "decentsampler",
            Self::Hydrogen => "hydrogen",
            Self::Toontrack => "toontrack",
            Self::Ample => "ample",
            Self::Native => "native",
            Self::Custom(_) => "custom",
        }
    }

    /// Human-readable display label for browser tabs and diagnostics.
    #[must_use]
    pub const fn display_name(self) -> &'static str {
        match self {
            Self::Kontakt => "Kontakt",
            Self::Uvi => "UVI",
            Self::Sfz => "SFZ",
            Self::Sf2 => "SoundFont 2",
            Self::DecentSampler => "Decent Sampler",
            Self::Hydrogen => "Hydrogen",
            Self::Toontrack => "Toontrack",
            Self::Ample => "Ample Sound",
            Self::Native => "KONTRA Native",
            Self::Custom(_) => "Custom",
        }
    }

    /// Whether this format is native, open, or third-party compatibility.
    #[must_use]
    pub const fn category(self) -> FormatCategory {
        match self {
            Self::Native => FormatCategory::Native,
            Self::Sfz | Self::Sf2 | Self::DecentSampler | Self::Hydrogen | Self::Custom(_) => {
                FormatCategory::Open
            }
            Self::Kontakt | Self::Uvi | Self::Toontrack | Self::Ample => FormatCategory::Compat,
        }
    }

    /// True when this format belongs to the open/native core (`kontra-core`).
    #[must_use]
    pub const fn is_core(self) -> bool {
        !matches!(self.category(), FormatCategory::Compat)
    }

    /// Default file extensions (lowercase, without leading dot) for built-in formats.
    #[must_use]
    pub const fn default_extensions(self) -> &'static [&'static str] {
        match self {
            Self::Native => &["kontra"],
            Self::Sfz => &["sfz"],
            Self::Sf2 => &["sf2", "sf2p"],
            Self::DecentSampler => &["dspreset", "dslibrary"],
            Self::Hydrogen => &["xml", "h2drumkit"],
            Self::Kontakt => &["nki", "nkm", "nkb", "nksn"],
            Self::Uvi => &["ufs", "uvip", "uvim", "m5p"],
            Self::Toontrack => &["s20", "sd3p"],
            Self::Ample => &["ample"],
            Self::Custom(_) => &[],
        }
    }
}

impl fmt::Display for FormatId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.display_name())
    }
}

/// Self-describing metadata for a dynamically registered [`Format`].
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct FormatDescriptor {
    pub id: FormatId,
    pub slug: Cow<'static, str>,
    pub display_name: Cow<'static, str>,
    pub extensions: Vec<Cow<'static, str>>,
    pub category: FormatCategory,
    pub supports_scanning: bool,
    pub supports_loading: bool,
}

impl FormatDescriptor {
    /// Builds a descriptor with explicit slug, label, and category.
    #[must_use]
    pub fn new(
        id: FormatId,
        slug: impl Into<Cow<'static, str>>,
        display_name: impl Into<Cow<'static, str>>,
        category: FormatCategory,
    ) -> Self {
        Self {
            id,
            slug: slug.into(),
            display_name: display_name.into(),
            extensions: Vec::new(),
            category,
            supports_scanning: true,
            supports_loading: true,
        }
    }

    /// Builds a descriptor for an open custom format keyed by `slug`.
    #[must_use]
    pub fn custom(
        slug: &'static str,
        display_name: impl Into<Cow<'static, str>>,
        extensions: &[&'static str],
    ) -> Self {
        Self::new(
            FormatId::custom_from_slug(slug),
            slug,
            display_name,
            FormatCategory::Open,
        )
        .with_static_extensions(extensions)
    }

    /// Default descriptor derived from a built-in [`FormatId`].
    #[must_use]
    pub fn for_id(id: FormatId) -> Self {
        Self::new(id, id.as_str(), id.display_name(), id.category())
            .with_static_extensions(id.default_extensions())
    }

    #[must_use]
    pub fn with_static_extensions(mut self, exts: &[&'static str]) -> Self {
        self.extensions = exts.iter().map(|&e| Cow::Borrowed(e)).collect();
        self
    }

    #[must_use]
    pub fn with_extensions<I, S>(mut self, exts: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<Cow<'static, str>>,
    {
        self.extensions = exts.into_iter().map(Into::into).collect();
        self
    }

    #[must_use]
    pub fn matches_extension(&self, ext: &str) -> bool {
        self.extensions
            .iter()
            .any(|candidate| candidate.eq_ignore_ascii_case(ext))
    }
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

#[derive(Clone, Debug)]
enum ProtectionRepr {
    Static(&'static (&'static str, &'static str)),
    Owned(Box<(String, String)>),
}

/// Open identifier for a protection or licensing system guarding a container or preset.
///
/// Core format code treats protection systems as open descriptors rather than a
/// closed enum of proprietary vendors. Compatibility constants for common
/// third-party DRM systems remain available for format-compat translators.
///
/// Compact 16-byte representation keeps [`FormatError`] small on the stack.
#[derive(Clone, Debug)]
pub struct ProtectionSystem(ProtectionRepr);

impl ProtectionSystem {
    /// Compatibility constant for PACE / iLok-protected containers.
    #[allow(non_upper_case_globals)]
    pub const PaceIlok: Self = Self(ProtectionRepr::Static(&("pace-ilok", "PACE / iLok")));

    /// Compatibility constant for Native Access-protected containers.
    #[allow(non_upper_case_globals)]
    pub const NativeAccess: Self =
        Self(ProtectionRepr::Static(&("native-access", "Native Access")));

    /// Creates a protection system descriptor from a static `(id, display_name)` pair.
    #[must_use]
    pub const fn from_static(pair: &'static (&'static str, &'static str)) -> Self {
        Self(ProtectionRepr::Static(pair))
    }

    /// Creates a protection system descriptor with explicit slug and display label.
    #[must_use]
    pub fn new(id: impl Into<String>, display_name: impl Into<String>) -> Self {
        Self(ProtectionRepr::Owned(Box::new((
            id.into(),
            display_name.into(),
        ))))
    }

    /// Creates a protection system descriptor from a human-readable name.
    #[must_use]
    pub fn named(name: impl Into<String>) -> Self {
        let name = name.into();
        let id = name.to_ascii_lowercase().replace(' ', "-");
        Self(ProtectionRepr::Owned(Box::new((id, name))))
    }

    /// Compatibility constructor mirroring the historical `ProtectionSystem::Unknown(name)` variant.
    #[allow(non_snake_case)]
    #[must_use]
    pub fn Unknown(name: String) -> Self {
        Self::named(name)
    }

    /// Canonical lowercase identifier (e.g. `"pace-ilok"`, `"custom-drm"`).
    #[must_use]
    pub fn id(&self) -> &str {
        match &self.0 {
            ProtectionRepr::Static((id, _)) => id,
            ProtectionRepr::Owned(pair) => pair.0.as_str(),
        }
    }

    /// Human-readable label shown in browser diagnostics.
    #[must_use]
    pub fn display_name(&self) -> &str {
        match &self.0 {
            ProtectionRepr::Static((_, name)) => name,
            ProtectionRepr::Owned(pair) => pair.1.as_str(),
        }
    }
}

impl PartialEq for ProtectionSystem {
    fn eq(&self, other: &Self) -> bool {
        self.id() == other.id() && self.display_name() == other.display_name()
    }
}

impl Eq for ProtectionSystem {}

impl PartialOrd for ProtectionSystem {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for ProtectionSystem {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        (self.id(), self.display_name()).cmp(&(other.id(), other.display_name()))
    }
}

impl std::hash::Hash for ProtectionSystem {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        self.id().hash(state);
        self.display_name().hash(state);
    }
}

impl Serialize for ProtectionSystem {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        #[derive(Serialize)]
        struct Wire<'a> {
            id: &'a str,
            display_name: &'a str,
        }
        Wire {
            id: self.id(),
            display_name: self.display_name(),
        }
        .serialize(serializer)
    }
}

impl<'de> Deserialize<'de> for ProtectionSystem {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        #[derive(Deserialize)]
        struct Wire {
            id: String,
            display_name: String,
        }
        let w = Wire::deserialize(deserializer)?;
        Ok(Self::new(w.id, w.display_name))
    }
}

impl fmt::Display for ProtectionSystem {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.display_name())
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

// Guard against `clippy::result_large_err` (128-byte threshold) rippling across
// every format crate if a future variant adds large unboxed fields.
const _: () = assert!(std::mem::size_of::<FormatError>() <= 96);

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
    /// Self-describing metadata used for dynamic discovery, extension lookup,
    /// and open vs. compatibility tier filtering.
    fn descriptor(&self) -> FormatDescriptor {
        FormatDescriptor::for_id(self.id())
    }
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

/// Explicit alias emphasizing dynamic open format registration.
pub type FormatRegistry = Registry;

impl fmt::Debug for Registry {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let slugs: Vec<String> = self
            .formats
            .iter()
            .map(|fmt| fmt.descriptor().slug.into_owned())
            .collect();
        f.debug_struct("Registry").field("formats", &slugs).finish()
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

    /// Registers a pre-boxed [`Format`] trait object dynamically.
    pub fn register_boxed(&mut self, format: Box<dyn Format>) -> &mut Self {
        self.formats.push(format);
        self
    }

    #[must_use]
    pub fn len(&self) -> usize {
        self.formats.len()
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.formats.is_empty()
    }

    #[must_use]
    pub fn formats(&self) -> &[Box<dyn Format>] {
        &self.formats
    }

    /// Returns descriptors for every registered format in registration order.
    #[must_use]
    pub fn descriptors(&self) -> Vec<FormatDescriptor> {
        self.formats.iter().map(|fmt| fmt.descriptor()).collect()
    }

    #[must_use]
    pub fn by_id(&self, id: FormatId) -> Option<&dyn Format> {
        self.formats
            .iter()
            .find(|fmt| fmt.id() == id)
            .map(Box::as_ref)
    }

    /// Looks up a registered format by its descriptor slug (case-insensitive).
    #[must_use]
    pub fn by_slug(&self, slug: &str) -> Option<&dyn Format> {
        self.formats
            .iter()
            .find(|fmt| fmt.descriptor().slug.eq_ignore_ascii_case(slug))
            .map(Box::as_ref)
    }

    /// Looks up the first registered format advertising `ext` (without leading dot).
    #[must_use]
    pub fn by_extension(&self, ext: &str) -> Option<&dyn Format> {
        self.formats
            .iter()
            .find(|fmt| fmt.descriptor().matches_extension(ext))
            .map(Box::as_ref)
    }

    /// Iterates registered formats matching `category` (`Native`, `Open`, or `Compat`).
    pub fn by_category(&self, category: FormatCategory) -> impl Iterator<Item = &dyn Format> {
        self.formats
            .iter()
            .filter(move |fmt| fmt.descriptor().category == category)
            .map(Box::as_ref)
    }

    /// Iterates registered core formats (`Native` and `Open`), excluding proprietary `Compat`.
    pub fn core_formats(&self) -> impl Iterator<Item = &dyn Format> {
        self.formats
            .iter()
            .filter(|fmt| fmt.descriptor().category != FormatCategory::Compat)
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

    #[test]
    fn open_format_registry_registers_custom_format_without_vendor_list() {
        struct CustomGigFormat;
        impl Format for CustomGigFormat {
            fn id(&self) -> FormatId {
                FormatId::custom_from_slug("gig")
            }

            fn descriptor(&self) -> FormatDescriptor {
                FormatDescriptor::custom("gig", "GigaSampler", &["gig"])
            }

            fn sniff(&self, path: &Path, head: &[u8]) -> Confidence {
                let ext = path
                    .extension()
                    .is_some_and(|e| e.eq_ignore_ascii_case("gig"));
                let magic = head.starts_with(b"RIFF");
                match (ext, magic) {
                    (true, true) => Confidence::Exact,
                    (true, false) => Confidence::Extension,
                    _ => Confidence::None,
                }
            }

            fn scan(&self, _root: &Path, _out: &mut dyn ScanSink) -> Result<(), FormatError> {
                Ok(())
            }

            fn load(
                &self,
                entry: &EntryRef,
                _cx: &mut LoadCx<'_>,
            ) -> Result<ir::Instrument, FormatError> {
                Ok(ir::Instrument {
                    name: "gig-loaded".into(),
                    source_path: Some(entry.full_path()),
                    ..ir::Instrument::DEFAULT
                })
            }
        }

        let mut reg = FormatRegistry::new();
        reg.register(StubFormat {
            id: FormatId::Sfz,
            ext: "sfz",
            magic: b"<region>",
            protected: false,
        });
        reg.register(StubFormat {
            id: FormatId::Kontakt,
            ext: "nki",
            magic: b"KONT",
            protected: false,
        });
        reg.register(CustomGigFormat);

        assert_eq!(reg.len(), 3);
        assert!(reg.by_slug("gig").is_some());
        assert!(reg.by_extension("gig").is_some());
        assert_eq!(reg.core_formats().count(), 2);
        assert_eq!(reg.by_category(FormatCategory::Compat).count(), 1);

        let custom_drm = ProtectionSystem::named("Hardware Key");
        assert_eq!(custom_drm.id(), "hardware-key");
        assert_eq!(custom_drm.to_string(), "Hardware Key");
        assert_eq!(ProtectionSystem::PaceIlok.id(), "pace-ilok");
        assert_eq!(ProtectionSystem::NativeAccess.id(), "native-access");
        assert_eq!(
            ProtectionSystem::new("pace-ilok", "PACE / iLok"),
            ProtectionSystem::PaceIlok
        );
        assert!(std::mem::size_of::<ProtectionSystem>() <= 16);
        assert!(std::mem::size_of::<FormatError>() <= 96);
    }
}
