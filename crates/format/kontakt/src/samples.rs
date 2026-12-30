//! Where a preset's sample names live. Relative lookups stay inside the
//! library root (or explicitly registered secondary library roots), while
//! out-of-library `.nki` presets can resolve verified absolute audio/archive
//! paths without `..` traversal.

use std::collections::HashMap;
use std::fs::File;
use std::path::{Path, PathBuf};
use std::sync::RwLock;

use kontra_format::io::ReadAt;
use kontra_format::paths::{
    DirCache, lexical_clean, normalize_separators, resolve_case_insensitive_bounded,
    resolve_container_path, split_container_path, split_container_reference, strip_foreign_root,
    suffix_match_components,
};
use kontra_ir as ir;
use ni_file::nkr::Archive;

const ARCHIVE_EXTS: &[&str] = &["nkx", "nkr", "nks"];
const AUDIO_EXTS: &[&str] = &["wav", "ncw", "aif", "aiff", "flac", "ogg"];

static SEARCH_ROOTS: RwLock<Vec<PathBuf>> = RwLock::new(Vec::new());

/// Registers secondary library roots searched when a sample or IR is not
/// found inside the instrument's own library (e.g. cross-library IRs or
/// user-saved `.nki` presets stored outside a library folder).
pub fn set_search_roots(roots: &[PathBuf]) {
    let mut guard = SEARCH_ROOTS
        .write()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    guard.clear();
    guard.extend(roots.iter().cloned());
}

/// Returns the currently registered secondary library search roots.
#[must_use]
pub fn search_roots() -> Vec<PathBuf> {
    SEARCH_ROOTS
        .read()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .clone()
}

/// A sample's bytes: a whole file, or a member of a monolith or archive.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Location {
    pub file: PathBuf,
    pub offset: u64,
    /// `None`: to the end of `file`.
    pub size: Option<u64>,
    pub keystream: Option<ir::Keystream>,
}

pub(crate) struct Resolver {
    root: PathBuf,
    /// Canonicalized secondary library roots (from [`search_roots`]) for
    /// cross-library samples/IRs and out-of-library user `.nki` presets.
    extra_roots: Vec<PathBuf>,
    /// The instrument's folder and each folder above it inside the root.
    bases: Vec<PathBuf>,
    /// Lower-case member path to its bytes, when the instrument is a monolith.
    monolith: HashMap<String, Location>,
    /// Each archive opened once, with its member index.
    archives: HashMap<PathBuf, Option<(File, Archive)>>,
    /// Per-directory listing cache for fast case-insensitive lookups on Linux.
    dir_cache: DirCache,
    /// Lower-case basename to files under `root`, built on the first miss.
    loose: Option<HashMap<String, Vec<PathBuf>>>,
    /// Lower-case basename to files under `extra_roots`, built lazily on miss.
    extra_loose: Option<HashMap<String, Vec<PathBuf>>>,
    /// Streams by archive folder; moved archives can belong to another library.
    keys: HashMap<PathBuf, std::sync::Arc<[u8]>>,
    /// Each name resolved once: a large table names the same file many times.
    resolved: HashMap<String, Option<Location>>,
    /// Files checked to be under the root (each canonicalizes it).
    #[cfg(test)]
    inside_checks: std::cell::Cell<usize>,
    /// Archive member headers a lookup read (not checked beforehand).
    #[cfg(test)]
    header_reads: std::cell::Cell<usize>,
    /// Names the warm searched the bases for.
    #[cfg(test)]
    searches: std::cell::Cell<usize>,
}

/// A file read at a position of its own (`pread`), so threads share one
/// open file: what a header check reads it through.
struct At<'a> {
    file: &'a File,
    at: u64,
}

impl std::io::Read for At<'_> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        let n = self.file.read_at(self.at, buf)?;
        self.at += n as u64;
        Ok(n)
    }
}

impl std::io::Seek for At<'_> {
    fn seek(&mut self, to: std::io::SeekFrom) -> std::io::Result<u64> {
        let invalid = || std::io::Error::from(std::io::ErrorKind::InvalidInput);
        self.at = match to {
            std::io::SeekFrom::Start(at) => at,
            std::io::SeekFrom::Current(by) => self.at.checked_add_signed(by).ok_or_else(invalid)?,
            std::io::SeekFrom::End(_) => return Err(std::io::ErrorKind::Unsupported.into()),
        };
        Ok(self.at)
    }
}

impl Resolver {
    /// `monolith`: the instrument file's own table, when it is a monolith.
    pub(crate) fn new(
        instrument: &Path,
        monolith: Option<crate::container::Monolith>,
    ) -> Result<Self, String> {
        // Canonical, so an empty or `./` parent, `..` or a symlink still
        // contains its candidates.
        let instrument = &instrument
            .canonicalize()
            .or_else(|_| std::path::absolute(instrument))
            .map_err(|e| e.to_string())?;
        let parent = instrument.parent().unwrap_or(Path::new("/"));
        let root = crate::resources::root(instrument);
        let root = root.canonicalize().unwrap_or(root);
        let bases = (parent.ancestors())
            .take_while(|a| a.starts_with(&root))
            .map(Path::to_path_buf)
            .collect();
        let mut members = HashMap::new();
        let mut monolith_keystream: Option<std::sync::Arc<[u8]>> = None;
        match monolith {
            Some(crate::container::Monolith::FileContainer(container)) => {
                for item in container.items {
                    let Some(offset) = container
                        .file_section_offset
                        .checked_add(item.file_start_offset)
                    else {
                        continue;
                    };
                    if offset.checked_add(item.file_size).is_none() {
                        continue;
                    }
                    let location = Location {
                        file: instrument.to_path_buf(),
                        offset,
                        size: Some(item.file_size),
                        keystream: None,
                    };
                    members.insert(
                        item.filename.replace(['|', '\\'], "/").to_lowercase(),
                        location,
                    );
                }
            }
            Some(crate::container::Monolith::NksArchive {
                archive,
                archive_offset,
            }) => {
                for entry in archive.members() {
                    if !entry.valid {
                        continue;
                    }
                    let Some(offset) = archive_offset.checked_add(entry.offset) else {
                        continue;
                    };
                    if offset.checked_add(entry.size).is_none() {
                        continue;
                    }
                    let keystream = match (entry.encoded, entry.header_version, entry.key_index) {
                        (false, _, _) | (true, _, 0xff) => None,
                        (true, 0x100, idx) if idx < ni_file::nkr::NKS_V100_KEYS.len() as u32 => {
                            let Some(ks) = crate::access::v100_keystream_at(idx, archive_offset)
                            else {
                                continue;
                            };
                            Some(ks)
                        }
                        (true, _, 0x100) => {
                            let stream = monolith_keystream
                                .get_or_insert_with(|| {
                                    crate::access::keystream(instrument)
                                        .unwrap_or_else(|_| std::sync::Arc::from([]))
                                })
                                .clone();
                            if stream.is_empty() {
                                continue;
                            }
                            Some(crate::access::repeat_keystream(stream, offset))
                        }
                        (true, _, _) => continue,
                    };
                    let location = Location {
                        file: instrument.to_path_buf(),
                        offset,
                        size: Some(entry.size),
                        keystream,
                    };
                    members.insert(
                        entry.name.replace(['|', '\\'], "/").to_lowercase(),
                        location,
                    );
                }
            }
            None => {}
        }
        let extra_roots: Vec<PathBuf> = search_roots()
            .into_iter()
            .filter_map(|r| r.canonicalize().ok())
            .filter(|r| r.is_dir() && r != &root)
            .collect();
        Ok(Self {
            root,
            extra_roots,
            bases,
            monolith: members,
            archives: HashMap::new(),
            dir_cache: DirCache::new(),
            loose: None,
            extra_loose: None,
            keys: HashMap::new(),
            resolved: HashMap::new(),
            #[cfg(test)]
            inside_checks: std::cell::Cell::new(0),
            #[cfg(test)]
            header_reads: std::cell::Cell::new(0),
            #[cfg(test)]
            searches: std::cell::Cell::new(0),
        })
    }

    /// Whether `file`, symlinks followed, is still under the (canonical) root
    /// or one of the registered secondary library roots.
    fn inside(&self, file: &Path) -> bool {
        #[cfg(test)]
        self.inside_checks.set(self.inside_checks.get() + 1);
        file.canonicalize().is_ok_and(|f| {
            f.starts_with(&self.root) || self.extra_roots.iter().any(|r| f.starts_with(r))
        })
    }

    /// An archive already opened was checked when it was.
    fn can_open_archive(&self, archive: &Path) -> bool {
        self.archives.contains_key(archive) || self.inside(archive)
    }

    /// The bytes of the sample the preset names `name`, if the library has it.
    pub(crate) fn resolve(&mut self, name: &str) -> Result<Option<Location>, String> {
        if let Some(found) = self.resolved.get(name) {
            return Ok(found.clone());
        }
        let found = self.find(name)?;
        self.resolved.insert(name.to_owned(), found.clone());
        Ok(found)
    }

    fn find(&mut self, name: &str) -> Result<Option<Location>, String> {
        let normalized = normalize_separators(name);
        if let Some(found) = self.member(&normalized)? {
            return Ok(Some(found));
        }

        // Direct moved-folder remapping on absolute or Windows-authored paths
        // (supports both loose files and moved `.nkx`/`.nkr` archives).
        if let Some(found) = self.try_moved(Path::new(&normalized))? {
            return Ok(Some(found));
        }

        // Candidate relative forms to test under each library base:
        // the normalized path itself (with any leading `/` stripped so `join`
        // stays inside the base) plus a stripped foreign-OS prefix (`C:/...`,
        // `/Volumes/...`, `Macintosh HD:...`) if present.
        let mut rels: Vec<String> = Vec::with_capacity(2);
        let stripped_leading = normalized.trim_start_matches('/');
        if !stripped_leading.is_empty() {
            rels.push(stripped_leading.to_owned());
        }
        if let Some(foreign) = strip_foreign_root(&normalized)
            && !foreign.is_empty()
            && !rels.iter().any(|r| r == &foreign)
        {
            rels.push(foreign);
        }

        // Relative to the instrument folder, then each folder above it in the library.
        for at in 0..self.bases.len() {
            let Some(base) = self.bases.get(at).cloned() else {
                break;
            };
            for rel in &rels {
                // `..` is normal in Kontakt's tables, but never past the root.
                let candidate = lexical_clean(&base.join(rel));
                if !candidate.starts_with(&self.root) {
                    continue;
                }
                if let Some(found) = self.try_moved(&candidate)? {
                    return Ok(Some(found));
                }
                if let Some((archive, member)) = self.resolve_archive(&base, &candidate, rel) {
                    if self.can_open_archive(&archive)
                        && let Some(found) = self.archive_entry(&archive, &member)?
                    {
                        return Ok(Some(found));
                    }
                } else if candidate.is_file() && self.inside(&candidate) {
                    return Ok(Some(whole(candidate)));
                } else if let Some(resolved) = resolve_case_insensitive_bounded(
                    &base,
                    &self.root,
                    rel,
                    Some(&mut self.dir_cache),
                ) && resolved.is_file()
                    && self.inside(&resolved)
                {
                    return Ok(Some(whole(resolved)));
                }
            }
        }

        // A moved or relocated archive: find the archive by name, keep the member exact.
        if let Some((prefix, member)) = split_container_reference(&normalized, ARCHIVE_EXTS)
            && let Some(archive) = self.by_name(prefix)?
            && self.can_open_archive(&archive)
        {
            return self.archive_entry(&archive, member);
        }
        if let Some(file) = self.by_name(&normalized)?
            && self.inside(&file)
        {
            return Ok(Some(whole(file)));
        }

        // Cross-library / registered secondary roots (bounded to each root).
        if let Some(found) = self.find_in_extra_roots(&normalized, &rels)? {
            return Ok(Some(found));
        }

        // Out-of-library `.nki` referencing a verified absolute audio or
        // archive path on disk (no `..` traversal permitted).
        self.try_absolute(&normalized)
    }

    /// Resolves an explicit absolute path on disk for out-of-library `.nki`
    /// presets (e.g. a user-saved patch pointing at samples in another folder).
    /// Rejects any `..` traversal component and restricts loose files to known
    /// audio formats.
    fn try_absolute(&mut self, normalized: &str) -> Result<Option<Location>, String> {
        let path = Path::new(normalized);
        if !path.is_absolute()
            || path
                .components()
                .any(|c| matches!(c, std::path::Component::ParentDir))
        {
            return Ok(None);
        }
        if let Some((archive, member)) =
            split_container_path(path, ARCHIVE_EXTS, |p| self.archives.contains_key(p))
            && let Ok(canon) = archive.canonicalize()
            && canon.is_file()
            && let Some(found) = self.archive_entry(&canon, &member)?
        {
            return Ok(Some(found));
        }
        if let Some((prefix, member)) = split_container_reference(normalized, ARCHIVE_EXTS) {
            let prefix_path = Path::new(prefix);
            if prefix_path.is_file()
                && let Ok(canon) = prefix_path.canonicalize()
                && let Some(found) = self.archive_entry(&canon, member)?
            {
                return Ok(Some(found));
            }
        }
        if path.is_file()
            && path
                .extension()
                .is_some_and(|e| AUDIO_EXTS.iter().any(|ext| e.eq_ignore_ascii_case(ext)))
            && let Ok(canon) = path.canonicalize()
            && canon.is_file()
        {
            return Ok(Some(whole(canon)));
        }
        Ok(None)
    }

    /// Searches explicitly registered secondary library roots (`extra_roots`)
    /// with the same strict per-root canonical confinement as `self.root`.
    fn find_in_extra_roots(
        &mut self,
        normalized: &str,
        rels: &[String],
    ) -> Result<Option<Location>, String> {
        if self.extra_roots.is_empty() {
            return Ok(None);
        }
        for i in 0..self.extra_roots.len() {
            let Some(extra) = self.extra_roots.get(i).cloned() else {
                break;
            };
            for rel in rels {
                let candidate = lexical_clean(&extra.join(rel));
                if !candidate.starts_with(&extra) {
                    continue;
                }
                if let Some((archive, member)) =
                    split_container_path(&candidate, ARCHIVE_EXTS, |p| {
                        self.archives.contains_key(p)
                    })
                    .or_else(|| {
                        resolve_container_path(
                            &extra,
                            &extra,
                            rel,
                            ARCHIVE_EXTS,
                            Some(&mut self.dir_cache),
                        )
                    })
                {
                    if archive.canonicalize().is_ok_and(|c| c.starts_with(&extra))
                        && let Some(found) = self.archive_entry(&archive, &member)?
                    {
                        return Ok(Some(found));
                    }
                } else if candidate.is_file()
                    && candidate
                        .canonicalize()
                        .is_ok_and(|c| c.starts_with(&extra))
                {
                    return Ok(Some(whole(candidate)));
                } else if let Some(resolved) =
                    resolve_case_insensitive_bounded(&extra, &extra, rel, Some(&mut self.dir_cache))
                    && resolved.is_file()
                    && resolved.canonicalize().is_ok_and(|c| c.starts_with(&extra))
                {
                    return Ok(Some(whole(resolved)));
                }
            }
        }
        if let Some((prefix, member)) = split_container_reference(normalized, ARCHIVE_EXTS)
            && let Some(archive) = self.by_name_in_extra(prefix)?
            && self.can_open_archive(&archive)
        {
            return self.archive_entry(&archive, member);
        }
        if let Some(file) = self.by_name_in_extra(normalized)?
            && self.inside(&file)
        {
            return Ok(Some(whole(file)));
        }
        Ok(None)
    }

    fn by_name_in_extra(&mut self, name: &str) -> Result<Option<PathBuf>, String> {
        let base = name.rsplit('/').next().unwrap_or(name).to_ascii_lowercase();
        let extra_roots = &self.extra_roots;
        let loose = self.extra_loose.get_or_insert_with(|| {
            let mut index = HashMap::<String, Vec<PathBuf>>::new();
            for root in extra_roots {
                walk(root, &mut |file| {
                    let key = file
                        .file_name()
                        .map(|n| n.to_string_lossy().to_ascii_lowercase());
                    index.entry(key.unwrap_or_default()).or_default().push(file);
                });
            }
            index
        });
        let Some(matches) = loose.get(&base) else {
            return Ok(None);
        };
        if let [only] = matches.as_slice() {
            return Ok(Some(only.clone()));
        }
        let parts: Vec<_> = name
            .split('/')
            .filter(|s| !s.is_empty() && *s != ".." && *s != ".")
            .collect();
        for n in (2..=parts.len()).rev() {
            let Some(suffix) = parts.get(parts.len() - n..) else {
                continue;
            };
            let mut found = matches
                .iter()
                .filter(|p| suffix_match_components(p, suffix));
            if let (Some(only), None) = (found.next(), found.next()) {
                return Ok(Some(only.clone()));
            }
        }
        Ok(None)
    }

    /// Checks whether `candidate` remaps via `kontra_format::moved_with_case`
    /// to an existing loose file or an `.nkx`/`.nkr` archive member, while
    /// ensuring neither `..` traversal nor symlinks can escape the matched
    /// destination root.
    fn try_moved(&mut self, candidate: &Path) -> Result<Option<Location>, String> {
        let Some(cleaned) = clean_no_escape(candidate) else {
            return Ok(None);
        };
        let Some(moved) = kontra_format::moved_with_case(&cleaned, Some(&mut self.dir_cache))
        else {
            return Ok(None);
        };
        if moved == cleaned
            || moved
                .components()
                .any(|c| matches!(c, std::path::Component::ParentDir))
        {
            return Ok(None);
        }
        let Some((moved_root_raw, moved_root)) = moved_destination_root(&cleaned, &moved) else {
            return Ok(None);
        };
        let in_moved_root = |path: &Path| {
            path.canonicalize()
                .is_ok_and(|canon| canon.starts_with(&moved_root))
        };
        if let Some((archive, member)) =
            split_container_path(&moved, ARCHIVE_EXTS, |p| self.archives.contains_key(p))
            && in_moved_root(&archive)
            && let Some(found) = self.archive_entry(&archive, &member)?
        {
            return Ok(Some(found));
        }
        // Handle moved archive whose path differs in case on Linux
        let moved_str = normalize_separators(&moved.to_string_lossy());
        if let Some((prefix, member)) = split_container_reference(&moved_str, ARCHIVE_EXTS) {
            let prefix_path = Path::new(prefix);
            if prefix_path.is_file()
                && in_moved_root(prefix_path)
                && let Some(found) = self.archive_entry(prefix_path, member)?
            {
                return Ok(Some(found));
            }
            if let Some(rel_prefix) = strip_prefix_ascii_case(prefix_path, &moved_root_raw)
                && let Some(rel_str) = rel_prefix.to_str()
                && let Some(found_archive) = resolve_case_insensitive_bounded(
                    &moved_root_raw,
                    &moved_root_raw,
                    rel_str,
                    Some(&mut self.dir_cache),
                )
                && found_archive.is_file()
                && in_moved_root(&found_archive)
                && let Some(found) = self.archive_entry(&found_archive, member)?
            {
                return Ok(Some(found));
            }
        }
        if moved.is_file() && in_moved_root(&moved) {
            return Ok(Some(whole(moved)));
        }
        Ok(None)
    }

    /// Resolves an archive path either directly or case-insensitively on Linux.
    fn resolve_archive(
        &mut self,
        base: &Path,
        candidate: &Path,
        rel: &str,
    ) -> Option<(PathBuf, String)> {
        if let Some(found) =
            split_container_path(candidate, ARCHIVE_EXTS, |p| self.archives.contains_key(p))
        {
            return Some(found);
        }
        resolve_container_path(
            base,
            &self.root,
            rel,
            ARCHIVE_EXTS,
            Some(&mut self.dir_cache),
        )
    }

    /// A monolith member: the exact path, else a unique match of its basename.
    fn member(&self, name: &str) -> Result<Option<Location>, String> {
        if self.monolith.is_empty() {
            return Ok(None);
        }
        let name = name.to_lowercase();
        if let Some(found) = self.monolith.get(&name) {
            return Ok(Some(found.clone()));
        }
        let base = name.rsplit('/').next().unwrap_or(&name);
        let suffix = format!("/{base}");
        let mut hits = self
            .monolith
            .iter()
            .filter(|(path, _)| *path == base || path.ends_with(&suffix));
        match (hits.next(), hits.next()) {
            (Some((_, found)), None) => Ok(Some(found.clone())),
            (Some(_), Some(_)) => Err(format!("several monolith members are named {base}")),
            _ => Ok(None),
        }
    }

    /// The archive at `path` if it is open here: its handle duplicated and
    /// its index, so a second reader neither reopens it nor rereads the index.
    pub(crate) fn opened(&self, path: &Path) -> Option<(File, Archive)> {
        let (file, index) = self.archives.get(&path.canonicalize().ok()?)?.as_ref()?;
        Some((file.try_clone().ok()?, index.clone()))
    }

    /// Takes an archive another reader opened, unless one is open here.
    pub(crate) fn adopt(&mut self, path: &Path, file: &File, index: &Archive) {
        let (Ok(path), Ok(file)) = (path.canonicalize(), file.try_clone()) else {
            return;
        };
        if !path.starts_with(&self.root) && !self.extra_roots.iter().any(|r| path.starts_with(r)) {
            return;
        }
        self.archives
            .entry(path)
            .or_insert_with(|| Some((file, index.clone())));
    }

    /// The archive's handle and index, opened on first use (using a sibling
    /// `.nkc` catalog when the archive lacks an in-file root directory).
    fn open(&mut self, archive: &Path) -> &Option<(File, Archive)> {
        if !self.archives.contains_key(archive) {
            let index = File::open(archive).ok().and_then(|mut f| {
                let index = open_archive_index(archive, &mut f).ok()?;
                Some((f, index))
            });
            self.archives.insert(archive.to_path_buf(), index);
        }
        self.archives.get(archive).unwrap_or(&None)
    }

    /// [`Resolver::warm`] for the samples the zones of `zones` name.
    pub(crate) fn warm_zones(
        &mut self,
        zones: &ni_file::kontakt::objects::ZoneList,
        table: &HashMap<u32, String>,
    ) {
        let used: std::collections::BTreeSet<u32> = zones
            .zones()
            .iter()
            // Only the common sample reference is needed for prefetch.
            // Translation still validates every field and reports errors.
            .filter_map(|zone| u32::try_from(zone.filename_id().ok()?).ok())
            .collect();
        self.warm(
            used.iter()
                .filter_map(|id| table.get(id).map(String::as_str)),
        );
    }

    /// Reads and checks the member headers of `names` in parallel (on a
    /// cold disk each is a random read, and one at a time they dominate the
    /// load), and resolves each name it found in an archive, so the lookups
    /// that follow are found already.
    fn warm<'a>(&mut self, names: impl Iterator<Item = &'a str>) {
        let phase = kontra_format::timing::span("warm: names");
        let mut named: Vec<(&str, PathBuf, String)> = Vec::new();
        // Each archive checked once (whether it may be opened): a library's
        // thousands of samples sit in a few archives, and each check stats
        // and canonicalizes it.
        let mut checked: HashMap<PathBuf, bool> = HashMap::new();
        // The archive (or none) each container prefix (`../Samples/a.nkx`)
        // found: it depends on the prefix alone, so the names after the
        // first in an archive skip the search.
        let mut by_prefix: HashMap<String, Option<PathBuf>> = HashMap::new();
        for name in names {
            let normalized = normalize_separators(name);
            let rel = normalized.trim_start_matches('/');
            // Only a plain member (no `.`/`..`/empty part, no archive in it)
            // reads the same however its path is cleaned.
            let plain = split_container_reference(rel, ARCHIVE_EXTS).filter(|(_, member)| {
                member
                    .split('/')
                    .all(|p| !p.is_empty() && p != "." && p != "..")
                    && split_container_reference(&format!("{member}/x"), ARCHIVE_EXTS).is_none()
            });
            if let Some((prefix, member)) = plain
                && let Some(archive) = by_prefix.get(prefix)
            {
                named.extend(archive.clone().map(|a| (name, a, member.to_owned())));
                continue;
            }
            #[cfg(test)]
            self.searches.set(self.searches.get() + 1);
            let mut found = None;
            for at in 0..self.bases.len() {
                let Some(base) = self.bases.get(at).cloned() else {
                    break;
                };
                let candidate = lexical_clean(&base.join(rel));
                if !candidate.starts_with(&self.root) {
                    continue;
                }
                let known = split_container_path(&candidate, ARCHIVE_EXTS, |p| {
                    checked.contains_key(p) || self.archives.contains_key(p)
                });
                let Some((archive, member)) =
                    known.or_else(|| self.resolve_archive(&base, &candidate, rel))
                else {
                    continue;
                };
                let open = match checked.get(&archive) {
                    Some(&open) => open,
                    None => *checked
                        .entry(archive.clone())
                        .or_insert(self.can_open_archive(&archive)),
                };
                if open {
                    found = Some((name, archive, member));
                    break;
                }
            }
            if let Some((prefix, member)) = plain
                && found
                    .as_ref()
                    .is_none_or(|f: &(&str, PathBuf, String)| f.2 == member)
            {
                by_prefix.insert(prefix.to_owned(), found.as_ref().map(|f| f.1.clone()));
            }
            named.extend(found);
        }
        drop(phase);
        let phase = kontra_format::timing::span("warm: archive indexes");
        // Open the archives (each reads its directory) side by side.
        let mut missing: Vec<&PathBuf> = named
            .iter()
            .map(|(_, archive, _)| archive)
            .filter(|a| !self.archives.contains_key(*a))
            .collect();
        missing.sort();
        missing.dedup();
        let opened: Vec<(PathBuf, Option<(File, Archive)>)> = std::thread::scope(|scope| {
            let handles: Vec<_> = missing
                .iter()
                .map(|archive| {
                    scope.spawn(move || {
                        let index = File::open(archive).ok().and_then(|mut f| {
                            let index = open_archive_index(archive, &mut f).ok()?;
                            Some((f, index))
                        });
                        ((*archive).clone(), index)
                    })
                })
                .collect();
            handles.into_iter().filter_map(|h| h.join().ok()).collect()
        });
        self.archives.extend(opened);
        drop(phase);
        let _phase = kontra_format::timing::span("warm: headers");
        // Each member's header is checked here, side by side, and kept in
        // its index: the lookups that follow read nothing more.
        let mut wanted: Vec<(u64, &PathBuf, &str)> = (named.iter())
            .filter_map(|(_, archive, member)| {
                let (_, index) = self.archives.get(archive)?.as_ref()?;
                let entry = index.find(member).filter(|e| !e.checked)?;
                Some((entry.header_offset, archive, member.as_str()))
            })
            .collect();
        wanted.sort_unstable();
        let archives = &self.archives;
        let lanes = 16;
        let checked: Vec<(PathBuf, ni_file::nkr::Entry)> = std::thread::scope(|scope| {
            let handles: Vec<_> = (0..lanes)
                .map(|lane| {
                    let wanted = &wanted;
                    scope.spawn(move || {
                        let mut checked = Vec::new();
                        for &(_, archive, member) in wanted.iter().skip(lane).step_by(lanes) {
                            if let Some(Some((file, index))) = archives.get(archive)
                                // A failed read leaves it to its lookup.
                                && let Ok(Some(entry)) = index.member(At { file, at: 0 }, member)
                            {
                                checked.push((archive.clone(), entry));
                            }
                        }
                        checked
                    })
                })
                .collect();
            (handles.into_iter())
                .filter_map(|h| h.join().ok())
                .flatten()
                .collect()
        });
        for (archive, entry) in checked {
            if let Some(Some((_, index))) = self.archives.get_mut(&archive) {
                index.keep(entry);
            }
        }
        // What [`Resolver::find`] would answer, found here: its first base
        // whose archive opens and holds the member. Only when nothing comes
        // before an archive there (a monolith's own members, a moved
        // folder); a name not found, or found damaged, is left to it.
        if !self.monolith.is_empty() || kontra_format::any_moved() {
            return;
        }
        for (name, archive, member) in named {
            if !self.resolved.contains_key(name)
                && let Ok(Some(at)) = self.archive_entry(&archive, &member)
            {
                self.resolved.insert(name.to_owned(), Some(at));
            }
        }
    }

    fn archive_entry(&mut self, archive: &Path, member: &str) -> Result<Option<Location>, String> {
        #[cfg(test)]
        if let Some(Some((_, index))) = self.archives.get(archive)
            && index.find(member).is_some_and(|e| !e.checked)
        {
            self.header_reads.set(self.header_reads.get() + 1);
        }
        let index = self.open(archive);
        let Some((file, index)) = index else {
            return Ok(None);
        };
        let Some(entry) = index.member(file, member).map_err(|e| e.to_string())? else {
            return Ok(None);
        };
        if !entry.valid {
            return Err(format!("damaged archive member {member}"));
        }
        let keystream = match (entry.encoded, entry.header_version, entry.key_index) {
            (false, _, _) | (true, _, 0xff) => None,
            (true, 0x100, idx) if idx < ni_file::nkr::NKS_V100_KEYS.len() as u32 => {
                crate::access::v100_keystream(idx)
            }
            (true, _, 0x100) => {
                let stream = match self
                    .keys
                    .entry(archive.parent().unwrap_or(archive).to_path_buf())
                {
                    std::collections::hash_map::Entry::Occupied(key) => key.get().clone(),
                    std::collections::hash_map::Entry::Vacant(slot) => {
                        let key = crate::access::keystream(archive)
                            .map_err(|e| format!("protected archive (Native Access): {e}"))?;
                        slot.insert(key).clone()
                    }
                };
                Some(crate::access::repeat_keystream(stream, entry.offset))
            }
            (true, _, other) => {
                return Err(format!(
                    "protected archive (Native Access): unsupported archive cipher {other:#x}"
                ));
            }
        };
        Ok(Some(Location {
            file: archive.to_path_buf(),
            offset: entry.offset,
            size: Some(entry.size),
            keystream,
        }))
    }

    /// A file under the root with this name: the only one, else the one whose
    /// folders match the most trailing components of `name` (respecting
    /// path-component boundaries).
    fn by_name(&mut self, name: &str) -> Result<Option<PathBuf>, String> {
        let base = name.rsplit('/').next().unwrap_or(name).to_ascii_lowercase();
        let root = &self.root;
        let loose = self.loose.get_or_insert_with(|| {
            let mut index = HashMap::<String, Vec<PathBuf>>::new();
            // Never recursively index an entire drive/filesystem root on a
            // missing sample lookup (e.g. an instrument directly under `/` or `C:\`).
            if crate::resources::is_drive_root(root) {
                return index;
            }
            walk(root, &mut |file| {
                let key = file
                    .file_name()
                    .map(|n| n.to_string_lossy().to_ascii_lowercase());
                index.entry(key.unwrap_or_default()).or_default().push(file);
            });
            index
        });
        let Some(matches) = loose.get(&base) else {
            return Ok(None);
        };
        if let [only] = matches.as_slice() {
            return Ok(Some(only.clone()));
        }
        let parts: Vec<_> = name
            .split('/')
            .filter(|s| !s.is_empty() && *s != ".." && *s != ".")
            .collect();
        for n in (2..=parts.len()).rev() {
            let Some(suffix) = parts.get(parts.len() - n..) else {
                continue;
            };
            let mut found = matches
                .iter()
                .filter(|p| suffix_match_components(p, suffix));
            if let (Some(only), None) = (found.next(), found.next()) {
                return Ok(Some(only.clone()));
            }
        }
        Err(format!("{} files are named {base}", matches.len()))
    }
}

fn whole(file: PathBuf) -> Location {
    Location {
        file,
        offset: 0,
        size: None,
        keystream: None,
    }
}

/// Finds a sibling `.nkc` catalog beside `archive` (matching case-insensitively
/// on case-sensitive filesystems).
pub(crate) fn sibling_nkc(archive: &Path) -> Option<PathBuf> {
    let direct = archive.with_extension("nkc");
    if direct.is_file() {
        return Some(direct);
    }
    let stem = archive.file_stem()?.to_str()?;
    let dir = archive.parent()?;
    std::fs::read_dir(dir).ok()?.flatten().find_map(|entry| {
        let p = entry.path();
        (p.is_file()
            && p.extension().is_some_and(|e| e.eq_ignore_ascii_case("nkc"))
            && p.file_stem()
                .and_then(|s| s.to_str())
                .is_some_and(|s| s.eq_ignore_ascii_case(stem)))
        .then_some(p)
    })
}

/// Indexes `archive`, using a sibling `.nkc` catalog whenever the volume lacks
/// an in-file `0x5e70ac54` root directory (e.g. continuation parts of a
/// multi-part `.nkx`/`.nks` set) or when in-archive directory indexing fails.
pub(crate) fn open_archive_index(
    archive: &Path,
    file: &mut File,
) -> Result<Archive, ni_file::Error> {
    use std::io::{Read, Seek, SeekFrom};

    let mut head = [0u8; 4];
    let has_dir_magic = file.seek(SeekFrom::Start(0)).is_ok()
        && file.read_exact(&mut head).is_ok()
        && u32::from_le_bytes(head) == 0x5e70_ac54;

    let try_catalog = |file: &mut File| -> Option<Archive> {
        let nkc_path = sibling_nkc(archive)?;
        let nkc_file = File::open(&nkc_path).ok()?;
        let catalog = ni_file::nkc::Catalog::read(nkc_file).ok()?;
        let index = Archive::read_index_with_catalog(&mut *file, &catalog).ok()?;
        (!index.entries.is_empty()).then_some(index)
    };

    if !has_dir_magic && let Some(index) = try_catalog(file) {
        return Ok(index);
    }

    match Archive::read_index(&mut *file) {
        Ok(index) if !index.entries.is_empty() => Ok(index),
        primary_result => {
            if let Some(index) = try_catalog(file) {
                return Ok(index);
            }
            primary_result
        }
    }
}

/// Cleans `.` and `..` components without allowing `..` to escape past the
/// root, Windows drive prefix, or relative start.
fn clean_no_escape(path: &Path) -> Option<PathBuf> {
    use std::path::Component;
    let mut out = PathBuf::new();
    let mut depth: usize = 0;
    let mut first_normal = true;
    for part in path.components() {
        match part {
            Component::CurDir => {}
            Component::Prefix(_) | Component::RootDir => {
                out.push(part);
                first_normal = false;
            }
            Component::Normal(seg) => {
                // Treat a leading Windows drive component (`C:`) on Unix as an
                // anchor that `..` must never pop past.
                let is_drive = first_normal
                    && seg.to_str().is_some_and(
                        |s| matches!(s.as_bytes(), [c, b':'] if c.is_ascii_alphabetic()),
                    );
                first_normal = false;
                out.push(seg);
                if !is_drive {
                    depth += 1;
                }
            }
            Component::ParentDir => {
                if depth == 0 {
                    return None;
                }
                out.pop();
                depth -= 1;
            }
        }
    }
    Some(out)
}

/// Discovers the destination root `(raw, canonical)` of the moved-folder rule
/// that remapped `cleaned` to `moved`.
fn moved_destination_root(cleaned: &Path, moved: &Path) -> Option<(PathBuf, PathBuf)> {
    let mut root = None;
    for ancestor in cleaned.ancestors() {
        let Some(mapped) = kontra_format::moved_with_case(ancestor, None) else {
            break;
        };
        if strip_prefix_ascii_case(moved, &mapped).is_some() {
            root = Some(mapped);
        } else {
            break;
        }
    }
    let raw = root?;
    let canon = raw.canonicalize().ok()?;
    Some((raw, canon))
}

fn strip_prefix_ascii_case(path: &Path, prefix: &Path) -> Option<PathBuf> {
    let mut parts = path.components();
    for expected in prefix.components() {
        if !parts
            .next()?
            .as_os_str()
            .eq_ignore_ascii_case(expected.as_os_str())
        {
            return None;
        }
    }
    Some(parts.collect())
}

fn walk(dir: &Path, found: &mut impl FnMut(PathBuf)) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        match entry.file_type() {
            Ok(kind) if kind.is_dir() => walk(&entry.path(), found),
            Ok(kind) if kind.is_file() => found(entry.path()),
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An archive of `n` plain members `0.ncw`..: a directory, then each
    /// member's 22-byte header and 4 bytes.
    fn archive(n: u32) -> Vec<u8> {
        let names: Vec<Vec<u8>> = (0..n)
            .map(|m| {
                format!("{m}.ncw")
                    .encode_utf16()
                    .chain([0])
                    .flat_map(u16::to_le_bytes)
                    .collect()
            })
            .collect();
        let directory = 22 + names.iter().map(|b| 8 + b.len()).sum::<usize>();
        let mut bytes = 0x5e70_ac54u32.to_le_bytes().to_vec();
        bytes.extend(0x110u16.to_le_bytes());
        bytes.extend([0; 8]);
        bytes.extend(n.to_le_bytes());
        bytes.extend([0; 4]);
        for (m, name) in (0u32..).zip(&names) {
            let at = directory as u32 + m * 26;
            bytes.extend((8 + name.len() as u16).to_le_bytes());
            bytes.extend(at.to_le_bytes());
            bytes.extend(0u16.to_le_bytes());
            bytes.extend(name);
        }
        for _ in 0..n {
            bytes.extend(0x2ae9_05fau32.to_le_bytes());
            bytes.extend(0x110u16.to_le_bytes());
            bytes.extend([0; 4]);
            bytes.extend(0xffu32.to_le_bytes());
            bytes.extend(4u32.to_le_bytes());
            bytes.extend([0; 4]);
            bytes.extend([1, 2, 3, 4]);
        }
        bytes
    }

    /// Held by the tests that set or rely on the process's moved folders.
    static MOVED: std::sync::Mutex<()> = std::sync::Mutex::new(());

    /// The headers a warm checked stay checked and its names resolved:
    /// resolving every sample then reads no member header again.
    #[test]
    fn a_warmed_archive_resolves_its_samples_without_reading_headers() {
        let _moved = MOVED
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let dir = std::env::temp_dir().join(format!("kontra-headers-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("Samples")).unwrap();
        std::fs::write(dir.join("Samples/pack.nkx"), archive(200)).unwrap();
        let instrument = dir.join("x.nki");
        std::fs::write(&instrument, b"").unwrap();
        let mut resolver = Resolver::new(&instrument, None).unwrap();
        let names: Vec<String> = (0..200)
            .map(|n| format!("Samples/pack.nkx/{n}.ncw"))
            .collect();
        resolver.warm(names.iter().map(String::as_str));
        assert_eq!(resolver.resolved.len(), 200, "every name found by the warm");
        assert_eq!(resolver.searches.get(), 1, "one search for the archive");
        for name in &names {
            let at = resolver.resolve(name).unwrap().expect(name);
            assert_eq!(at.size, Some(4), "{name}");
        }
        assert_eq!(resolver.header_reads.get(), 0);
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// A library's samples sit in a few archives: warming thousands of
    /// names checks each archive once, not once per name.
    #[test]
    fn warming_many_names_checks_their_archive_once() {
        let dir = std::env::temp_dir().join(format!("kontra-warm-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("Samples")).unwrap();
        std::fs::write(dir.join("Samples/pack.nkx"), b"").unwrap();
        let instrument = dir.join("x.nki");
        std::fs::write(&instrument, b"").unwrap();
        let mut resolver = Resolver::new(&instrument, None).unwrap();
        let names: Vec<String> = (0..1000)
            .map(|n| format!("Samples/pack.nkx/{n}.ncw"))
            .collect();
        resolver.warm(names.iter().map(String::as_str));
        assert_eq!(resolver.inside_checks.get(), 1);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn resolves_case_insensitive_windows_and_foreign_paths_on_linux() {
        let root =
            std::env::temp_dir().join(format!("kontra-samples-linux-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("Instruments")).unwrap();
        std::fs::create_dir_all(root.join("Samples/Close")).unwrap();
        std::fs::create_dir_all(root.join("Samples/NotClose")).unwrap();
        let inst = root.join("Instruments/Patch.nki");
        std::fs::write(&inst, b"").unwrap();
        let close_wav = root.join("Samples/Close/C4.WAV");
        let not_close_wav = root.join("Samples/NotClose/C4.WAV");
        std::fs::write(&close_wav, b"riff").unwrap();
        std::fs::write(&not_close_wav, b"riff").unwrap();

        let mut resolver = Resolver::new(&inst, None).unwrap();

        // Case-insensitive relative Windows path with backslashes
        let found = resolver
            .resolve(r"..\samples\close\c4.wav")
            .unwrap()
            .unwrap();
        assert_eq!(found.file, close_wav.canonicalize().unwrap());

        // Windows drive-letter absolute path falling back to component-boundary suffix
        let found = resolver
            .resolve(r"D:\OldDrive\MyLib\Samples\Close\c4.wav")
            .unwrap()
            .unwrap();
        assert_eq!(found.file, close_wav.canonicalize().unwrap());

        // Component boundary check: `Close/c4.wav` must NOT falsely match `NotClose/C4.WAV`
        let found = resolver.resolve("Close/c4.wav").unwrap().unwrap();
        assert_eq!(found.file, close_wav.canonicalize().unwrap());

        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn resolves_samples_in_non_standard_samples_folder_name() {
        let root =
            std::env::temp_dir().join(format!("kontra-samples-altroot-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("Instruments")).unwrap();
        std::fs::create_dir_all(root.join("Morphology Samples/Drones")).unwrap();
        let inst = root.join("Instruments/Patch.nki");
        std::fs::write(&inst, b"").unwrap();
        let wav = root.join("Morphology Samples/Drones/Pad.WAV");
        std::fs::write(&wav, b"riff").unwrap();

        let mut resolver = Resolver::new(&inst, None).unwrap();
        let found = resolver
            .resolve(r"..\morphology samples\drones\pad.wav")
            .unwrap()
            .unwrap();
        assert_eq!(found.file, wav.canonicalize().unwrap());

        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn try_moved_blocks_path_traversal_and_symlink_escapes() {
        let base =
            std::env::temp_dir().join(format!("kontra-samples-traversal-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let lib = base.join("Lib");
        let moved_dest = base.join("MovedDest");
        let outside = base.join("Outside");
        let other_moved = base.join("OtherMoved");
        std::fs::create_dir_all(lib.join("Instruments")).unwrap();
        std::fs::create_dir_all(lib.join("Samples")).unwrap();
        std::fs::create_dir_all(moved_dest.join("Samples")).unwrap();
        std::fs::create_dir_all(&outside).unwrap();
        std::fs::create_dir_all(&other_moved).unwrap();

        let inst = lib.join("Instruments/Patch.nki");
        std::fs::write(&inst, b"").unwrap();
        let legit = moved_dest.join("Samples/C4.WAV");
        std::fs::write(&legit, b"riff").unwrap();
        let secret = outside.join("secret.wav");
        std::fs::write(&secret, b"secret").unwrap();
        let other_secret = other_moved.join("other.wav");
        std::fs::write(&other_secret, b"other").unwrap();

        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(&secret, moved_dest.join("Samples/escape.wav")).unwrap();
        }

        let old_prefix = base.join("OldLocation/MyLib");
        let other_old = base.join("OtherLib");
        let _moved = MOVED
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        kontra_format::set_moved(&[
            (old_prefix.clone(), moved_dest.clone()),
            (PathBuf::from("C:/OldLib"), moved_dest.clone()),
            (other_old, other_moved),
        ]);

        let mut resolver = Resolver::new(&inst, None).unwrap();

        // An archive member is not a filesystem path, so only its ancestor is case-corrected.
        let archive = moved_dest.join("Samples/Library.NKX");
        std::fs::write(&archive, b"not an archive").unwrap();
        let requested = old_prefix.join("samples/library.nkx/member.wav");
        let mapped = kontra_format::moved_with_case(&requested, None).unwrap();
        let (raw_root, canonical_root) = moved_destination_root(&requested, &mapped).unwrap();
        assert_eq!(raw_root, moved_dest);
        assert_eq!(canonical_root, moved_dest.canonicalize().unwrap());
        let archive_prefix = mapped.parent().unwrap();
        let relative = strip_prefix_ascii_case(archive_prefix, &raw_root).unwrap();
        let resolved = resolve_case_insensitive_bounded(
            &raw_root,
            &raw_root,
            relative.to_str().unwrap(),
            None,
        )
        .unwrap();
        assert_eq!(resolved, archive);

        // Legitimate moved sample resolves cleanly (including case-insensitive lookup).
        let ok = resolver
            .resolve(&format!("{}/samples/c4.wav", old_prefix.display()))
            .unwrap();
        assert_eq!(ok.map(|l| l.file), Some(legit.clone()));

        // Legitimate internal `..` that stays within the moved prefix resolves cleanly.
        let ok_internal = resolver
            .resolve(&format!(
                "{}/Instruments/../Samples/C4.WAV",
                old_prefix.display()
            ))
            .unwrap();
        assert_eq!(ok_internal.map(|l| l.file), Some(legit));

        // Traversal via `..` escaping the moved destination root is rejected.
        let escaped_posix = resolver
            .resolve(&format!(
                "{}/../../Outside/secret.wav",
                old_prefix.display()
            ))
            .unwrap();
        assert_eq!(escaped_posix, None);

        // Windows-style drive prefix traversal escaping the moved root is rejected.
        let escaped_win = resolver
            .resolve(r"C:\OldLib\..\..\Outside\secret.wav")
            .unwrap();
        assert_eq!(escaped_win, None);

        // Relative `..` escaping the library root cannot trigger another library's moved rule.
        let escaped_rel = resolver.resolve("../../OtherLib/other.wav").unwrap();
        assert_eq!(escaped_rel, None);

        // Symlink inside moved destination pointing outside the moved root is rejected.
        #[cfg(unix)]
        {
            let escaped_symlink = resolver
                .resolve(&format!("{}/Samples/escape.wav", old_prefix.display()))
                .unwrap();
            assert_eq!(escaped_symlink, None);
        }

        kontra_format::set_moved(&[]);
        std::fs::remove_dir_all(&base).unwrap();
    }

    #[test]
    fn out_of_library_nki_resolves_verified_absolute_sample_and_blocks_traversal() {
        let base =
            std::env::temp_dir().join(format!("kontra-samples-outoflib-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let user_dir = base.join("UserPatches");
        let lib_a = base.join("LibA");
        let secret_dir = base.join("Secret");
        std::fs::create_dir_all(&user_dir).unwrap();
        std::fs::create_dir_all(lib_a.join("Samples")).unwrap();
        std::fs::create_dir_all(&secret_dir).unwrap();

        let inst = user_dir.join("MyPatch.nki");
        std::fs::write(&inst, b"").unwrap();
        let wav = lib_a.join("Samples/Piano.wav");
        std::fs::write(&wav, b"riff").unwrap();
        let nkx = lib_a.join("Samples/pack.nkx");
        std::fs::write(&nkx, archive(2)).unwrap();
        let non_audio = lib_a.join("Samples/notes.txt");
        std::fs::write(&non_audio, b"secret").unwrap();
        let secret_wav = secret_dir.join("evil.wav");
        std::fs::write(&secret_wav, b"evil").unwrap();

        let mut resolver = Resolver::new(&inst, None).unwrap();

        // Out-of-library `.nki` resolves verified absolute audio file.
        let found = resolver
            .resolve(&wav.to_string_lossy())
            .unwrap()
            .expect("absolute wav must resolve");
        assert_eq!(found.file, wav.canonicalize().unwrap());

        // Out-of-library `.nki` resolves verified absolute archive member.
        let member_path = format!("{}/0.ncw", nkx.display());
        let found_member = resolver
            .resolve(&member_path)
            .unwrap()
            .expect("absolute nkx member must resolve");
        assert_eq!(found_member.file, nkx.canonicalize().unwrap());
        assert_eq!(found_member.size, Some(4));

        // Non-audio absolute files are rejected.
        assert_eq!(
            resolver.resolve(&non_audio.to_string_lossy()).unwrap(),
            None
        );

        // Absolute paths containing `..` traversal are rejected.
        let traversal = format!("{}/Samples/../../Secret/evil.wav", lib_a.display());
        assert_eq!(resolver.resolve(&traversal).unwrap(), None);

        std::fs::remove_dir_all(&base).unwrap();
    }

    #[test]
    fn cross_library_search_roots_resolve_samples_and_ir_subfolders() {
        let _moved = MOVED
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let base =
            std::env::temp_dir().join(format!("kontra-samples-crosslib-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let lib_a = base.join("LibA");
        let lib_b = base.join("LibB");
        let outside = base.join("Outside");
        std::fs::create_dir_all(lib_a.join("Instruments")).unwrap();
        std::fs::create_dir_all(lib_b.join("Resources/ir_samples/Halls")).unwrap();
        std::fs::create_dir_all(lib_b.join("Samples")).unwrap();
        std::fs::create_dir_all(&outside).unwrap();

        let inst = lib_a.join("Instruments/Patch.nki");
        std::fs::write(&inst, b"").unwrap();
        let ir = lib_b.join("Resources/ir_samples/Halls/Large.wav");
        std::fs::write(&ir, b"riff").unwrap();
        let shared_nkx = lib_b.join("Samples/Shared.nkx");
        std::fs::write(&shared_nkx, archive(1)).unwrap();
        let secret = outside.join("secret.wav");
        std::fs::write(&secret, b"secret").unwrap();
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(&secret, lib_b.join("Samples/escape.wav")).unwrap();
        }

        set_search_roots(std::slice::from_ref(&lib_b));
        let mut resolver = Resolver::new(&inst, None).unwrap();

        let found_ir = resolver
            .resolve("Resources/ir_samples/Halls/Large.wav")
            .unwrap()
            .expect("cross-library IR subfolder must resolve");
        assert_eq!(
            found_ir.file.canonicalize().unwrap(),
            ir.canonicalize().unwrap()
        );

        let found_nkx = resolver
            .resolve("Samples/Shared.nkx/0.ncw")
            .unwrap()
            .expect("cross-library nkx must resolve");
        assert_eq!(
            found_nkx.file.canonicalize().unwrap(),
            shared_nkx.canonicalize().unwrap()
        );
        assert_eq!(found_nkx.size, Some(4));

        // Symlink inside secondary search root escaping outside is rejected.
        #[cfg(unix)]
        {
            assert_eq!(resolver.resolve("Samples/escape.wav").unwrap(), None);
        }

        set_search_roots(&[]);
        std::fs::remove_dir_all(&base).unwrap();
    }

    #[test]
    fn resolver_opens_multipart_nkx_via_sibling_nkc_and_nks_v100_stream() {
        let base =
            std::env::temp_dir().join(format!("kontra-samples-nkc-v100-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let samples_dir = base.join("Samples");
        std::fs::create_dir_all(&samples_dir).unwrap();
        let inst = base.join("Test.nki");
        std::fs::write(&inst, b"").unwrap();

        // 1. Headerless multi-part Lib_002.nkx paired with Lib_002.nkc
        let payload = b"RIFF\x24\x00\x00\x00WAVEfmt ";
        let mut vol = Vec::new();
        vol.extend_from_slice(&0x4916_e63cu32.to_le_bytes());
        vol.extend_from_slice(&0x0110u16.to_le_bytes());
        vol.extend_from_slice(&0u32.to_le_bytes());
        vol.extend_from_slice(&0xffu32.to_le_bytes());
        vol.extend_from_slice(&[0u8; 5]);
        vol.extend_from_slice(&(payload.len() as u64).to_le_bytes());
        vol.extend_from_slice(payload);
        let nkx_path = samples_dir.join("Lib_002.nkx");
        std::fs::write(&nkx_path, &vol).unwrap();

        let mut nkc = Vec::new();
        nkc.extend_from_slice(&ni_file::nkc::MAGIC.to_le_bytes());
        nkc.extend_from_slice(&0x0110u16.to_le_bytes());
        nkc.extend_from_slice(&[0u8; 22]);
        nkc.extend_from_slice(&0u32.to_le_bytes());
        nkc.extend_from_slice(&0u32.to_le_bytes());
        nkc.extend_from_slice(&0u32.to_le_bytes());
        let name_u16: Vec<u16> = "violin.wav".encode_utf16().collect();
        nkc.extend_from_slice(&0u32.to_le_bytes()); // offset 0
        nkc.extend_from_slice(&(payload.len() as u32).to_le_bytes());
        nkc.extend_from_slice(&2u16.to_le_bytes()); // file
        nkc.extend_from_slice(&0u16.to_le_bytes());
        nkc.extend_from_slice(&0u32.to_le_bytes());
        nkc.extend_from_slice(&0u32.to_le_bytes());
        nkc.extend_from_slice(&(name_u16.len() as u32).to_le_bytes());
        for u in name_u16 {
            nkc.extend_from_slice(&u.to_le_bytes());
        }
        std::fs::write(samples_dir.join("Lib_002.nkc"), &nkc).unwrap();

        // 2. Classic .nks v0x0100 archive encrypted with built-in key #7
        let v100_plain = b"RIFF\x24\x00\x00\x00WAVEfmt \x10\x00\x00\x00\x01\x00\x02\x00";
        let member_off = 22 + 135;
        let payload_off = member_off + 31;
        let mut enc = v100_plain.to_vec();
        assert!(ni_file::nkr::apply_v100_key(
            7,
            payload_off as u64,
            &mut enc
        ));
        let mut nks = Vec::new();
        nks.extend_from_slice(&0x5e70_ac54u32.to_le_bytes());
        nks.extend_from_slice(&0x0100u16.to_le_bytes());
        nks.extend_from_slice(&0u32.to_le_bytes());
        nks.extend_from_slice(&0u32.to_le_bytes());
        nks.extend_from_slice(&1u32.to_le_bytes());
        nks.extend_from_slice(&0u32.to_le_bytes());
        let mut ent = [0u8; 135];
        ent[..9].copy_from_slice(b"brass.wav");
        ent[129..133].copy_from_slice(&(member_off as u32).to_le_bytes());
        ent[133..135].copy_from_slice(&2u16.to_le_bytes());
        nks.extend_from_slice(&ent);
        nks.extend_from_slice(&0x16cc_f80au32.to_le_bytes());
        nks.extend_from_slice(&0x0100u16.to_le_bytes());
        nks.extend_from_slice(&0u32.to_le_bytes());
        nks.extend_from_slice(&7u32.to_le_bytes()); // key_index 7
        nks.extend_from_slice(&[0u8; 5]);
        nks.extend_from_slice(&(enc.len() as u64).to_le_bytes());
        nks.extend_from_slice(&[0u8; 4]);
        nks.extend_from_slice(&enc);
        let nks_path = samples_dir.join("Colossus.nks");
        std::fs::write(&nks_path, &nks).unwrap();

        let mut resolver = Resolver::new(&inst, None).unwrap();
        let loc_nkx = resolver
            .resolve("Samples/Lib_002.nkx/violin.wav")
            .unwrap()
            .expect("sibling .nkc must index continuation .nkx");
        assert_eq!(loc_nkx.offset, 27);
        assert_eq!(loc_nkx.size, Some(payload.len() as u64));

        let loc_nks = resolver
            .resolve("Samples/Colossus.nks/brass.wav")
            .unwrap()
            .expect(".nks v0x0100 sample must resolve");
        assert_eq!(loc_nks.offset, payload_off as u64);
        assert_eq!(loc_nks.size, Some(v100_plain.len() as u64));
        let ks = loc_nks
            .keystream
            .expect("v0x0100 encrypted member must carry streaming ByteTransform");
        let mut raw = enc.clone();
        ks.apply(loc_nks.offset, &mut raw);
        assert_eq!(&raw, v100_plain);

        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn by_name_never_walks_filesystem_root() {
        let fs_root = PathBuf::from(std::path::MAIN_SEPARATOR_STR);
        let inst = fs_root.join("kontra_nonexistent_patch_1644.nki");
        let mut resolver = Resolver::new(&inst, None).unwrap();
        assert_eq!(resolver.root, fs_root);
        let found = resolver
            .by_name("definitely_missing_kontra_sample_1644.wav")
            .unwrap();
        assert_eq!(found, None);
        assert!(
            resolver.loose.as_ref().is_some_and(HashMap::is_empty),
            "by_name must refuse to index a drive/filesystem root"
        );
    }
}
