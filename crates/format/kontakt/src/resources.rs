//! A library's resource files (`Resources/…`): loose folders, `.nkr` archives
//! and `.nicnt` containers in the library root and the folders just under it
//! (Shreddage keeps its archive in `Samples/`).

use std::collections::HashMap;
use std::ffi::OsStr;
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use ni_file::file_container::NIFileContainer;
use ni_file::nis::LibraryKey;
use ni_file::nkr::Archive;

/// No resource a script loads is larger.
pub const LIMIT: u64 = 32 << 20;
/// The member table starts at this marker within the first 4 MiB of a `.nicnt`.
const MARKER: &[u8] = b"/\\ NI FC MTD  /\\";
/// The library root is at most this far above an instrument.
pub(crate) const DEPTH: usize = 8;

/// Maximum bytes scanned when searching a legacy `.nicnt` container for an embedded PNG.
const MAX_NICNT_RAW_SCAN_BYTES: usize = 16 << 20;
const PNG_SIG: [u8; 8] = *b"\x89PNG\r\n\x1a\n";
const COVER_FALLBACK_NAMES: [&str; 12] = [
    ".LibBrowser.png",
    "MST_artwork.png",
    "VB_artwork.png",
    "MST_logo.png",
    "OSO_logo.png",
    "wallpaper.png",
    ".wallpaper.png",
    "wallpaper.webp",
    ".wallpaper.webp",
    "wallpaper.tga",
    ".wallpaper.tga",
    "wallpaper.jpg",
];

/// Pre-indexed suffix lookup over an `.nkr` archive's member names in archive
/// order, avoiding repeated sorting and per-entry string allocations on lookups.
struct NkrIndex {
    /// Exact stored entry names in [`Archive::members`] order.
    names: Vec<String>,
    /// `"/a/b/c.png"` -> first matching index in `names` (first-wins matches `.find`).
    by_suffix: HashMap<String, usize>,
}

impl NkrIndex {
    fn build(archive: &Archive) -> Self {
        let members: Vec<&ni_file::nkr::Entry> = archive.members().collect();
        let mut names = Vec::with_capacity(members.len());
        let mut by_suffix = HashMap::with_capacity(members.len().saturating_mul(3));
        for entry in members {
            let idx = names.len();
            names.push(entry.name.clone());
            let norm = format!(
                "/{}",
                entry.name.replace(['|', '\\'], "/").to_ascii_lowercase()
            );
            for (pos, _) in norm.match_indices('/') {
                by_suffix.entry(norm[pos..].to_owned()).or_insert(idx);
            }
        }
        Self { names, by_suffix }
    }

    fn find(&self, want: &str) -> Option<&str> {
        self.by_suffix
            .get(want)
            .and_then(|&idx| self.names.get(idx))
            .map(String::as_str)
    }
}

enum Source {
    Loose(PathBuf),
    Nkr(File, Archive, NkrIndex, PathBuf),
    Nicnt(File, NIFileContainer, PathBuf),
    RawNicnt(PathBuf),
}

pub struct Resources {
    sources: Vec<Source>,
    instrument: PathBuf,
    key: Option<Arc<dyn LibraryKey>>,
    /// The key was looked up, found or not: it is looked up once.
    keyed: bool,
    /// AES keystreams cached per archive folder for [`Self::locate`].
    keystreams: HashMap<PathBuf, Arc<[u8]>>,
    /// The `.nkr` archives present that could not be opened or read, with
    /// why: their resources are missing, and the player is told.
    pub unreadable: Vec<String>,
}

impl Resources {
    /// Every resource source of the library the instrument at `path` belongs to.
    #[must_use]
    pub fn open(path: &Path) -> Self {
        Self::open_sharing_preferring(path, None, &mut |_| None)
    }

    /// Every resource source of the library the instrument at `path` belongs to,
    /// prioritizing `preferred` (from `ProgramPublicParams.resource_container_filename`)
    /// ahead of other `.nkr` containers in the library.
    #[must_use]
    pub fn open_preferring(path: &Path, preferred: Option<&str>) -> Self {
        Self::open_sharing_preferring(path, preferred, &mut |_| None)
    }

    /// [`Resources::open_preferring`], taking an archive already open (`shared`)
    /// rather than opening it and reading its index again.
    pub(crate) fn open_sharing_preferring(
        path: &Path,
        preferred: Option<&str>,
        shared: &mut dyn FnMut(&Path) -> Option<(File, Archive)>,
    ) -> Self {
        Self::open_sharing_with_fallbacks(path, preferred, shared, &kontakt_fallback_dirs())
    }

    fn open_sharing_with_fallbacks(
        path: &Path,
        preferred: Option<&str>,
        shared: &mut dyn FnMut(&Path) -> Option<(File, Archive)>,
        fallbacks: &[PathBuf],
    ) -> Self {
        let instrument = std::path::absolute(path).unwrap_or_else(|_| path.into());
        let path = path
            .canonicalize()
            .or_else(|_| std::path::absolute(path))
            .unwrap_or_else(|_| path.into());
        let root = root(&path);
        let root_canon = root.canonicalize().unwrap_or_else(|_| root.clone());
        let mut loose_sources = Vec::new();
        let mut archive_sources = Vec::new();
        let mut unreadable = Vec::new();
        let mut seen = std::collections::HashSet::new();

        let open_nkr = |p: &Path,
                        shared: &mut dyn FnMut(&Path) -> Option<(File, Archive)>,
                        unreadable: &mut Vec<String>|
         -> Option<Source> {
            shared(p)
                .or_else(|| {
                    let read = File::open(p).map_err(|e| e.to_string()).and_then(|mut f| {
                        let index = crate::samples::open_archive_index(p, &mut f)
                            .map_err(|e| e.to_string())?;
                        Ok((f, index))
                    });
                    read.map_err(|e| unreadable.push(format!("{}: {e}", p.display())))
                        .ok()
                })
                .map(|(f, index)| {
                    let lookup = NkrIndex::build(&index);
                    Source::Nkr(f, index, lookup, p.to_path_buf())
                })
        };

        // 1. Resolve the instrument's explicit `resource_container_filename`.
        //    Loose `Resources/` directories ALWAYS take precedence over `.nkr`
        //    archives in Kontakt, so preferred directories lead `loose_sources`
        //    and preferred `.nkr` archives lead `archive_sources`.
        let preferred_name = preferred
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(|raw| {
                let mut norm = kontra_format::paths::normalize_separators(raw);
                // Some presets name the container's index (`.nkc`) in its place,
                // which may be missing.
                if norm.to_ascii_lowercase().ends_with(".nkc") {
                    norm.truncate(norm.len() - 1);
                    norm.push('r');
                }
                if let Some(resolved) = resolve_preferred_container(&path, &root_canon, &norm) {
                    let canon = resolved.canonicalize().unwrap_or_else(|_| resolved.clone());
                    if seen.insert(canon.clone()) {
                        if canon.is_dir() {
                            loose_sources.push(Source::Loose(canon));
                        } else if canon
                            .extension()
                            .is_some_and(|e| e.eq_ignore_ascii_case("nkr"))
                        {
                            loose_sources.extend(
                                folder_beside(&canon)
                                    .filter(|p| seen.insert(p.clone()))
                                    .map(Source::Loose),
                            );
                            archive_sources.extend(open_nkr(&canon, shared, &mut unreadable));
                        }
                    }
                }
                norm.rsplit('/')
                    .next()
                    .unwrap_or(&norm)
                    .to_ascii_lowercase()
            });

        let mut places = vec![root.clone()];
        places.extend(
            entries(&root)
                .into_iter()
                .filter(|p| p.is_dir() && !named(p, "Instruments") && !named(p, "Resources")),
        );
        for place in places {
            for p in entries(&place) {
                let canon = p.canonicalize().unwrap_or_else(|_| p.clone());
                let ext = p
                    .extension()
                    .and_then(|e| e.to_str())
                    .map(str::to_ascii_lowercase);
                if (named(&p, "Resources") || named(&p, "PAResources") || named(&p, "NI Resources"))
                    && p.is_dir()
                {
                    if seen.insert(canon) {
                        loose_sources.push(Source::Loose(p));
                    }
                } else if ext.as_deref() == Some("nkr") {
                    if seen.insert(canon) {
                        archive_sources.extend(open_nkr(&p, shared, &mut unreadable));
                    }
                } else if ext.as_deref() == Some("nicnt") && seen.insert(canon) {
                    if let Some(src) = nicnt_table(&p) {
                        archive_sources.push(src);
                    } else {
                        archive_sources.push(Source::RawNicnt(p));
                    }
                }
            }
        }
        // A container can also sit in the `Resources` folder itself or
        // beside the preset, deeper than the folders above.
        let within = entries(&root)
            .into_iter()
            .filter(|p| p.is_dir() && named(p, "Resources"));
        for place in within.chain(path.parent().map(Path::to_path_buf)) {
            for p in entries(&place) {
                if p.extension().is_some_and(|e| e.eq_ignore_ascii_case("nkr"))
                    && seen.insert(p.canonicalize().unwrap_or_else(|_| p.clone()))
                {
                    loose_sources.extend(
                        folder_beside(&p)
                            .filter(|p| seen.insert(p.clone()))
                            .map(Source::Loose),
                    );
                    archive_sources.extend(open_nkr(&p, shared, &mut unreadable));
                }
            }
        }

        // If `preferred` wasn't directly resolved by relative path (e.g. stored
        // with a foreign OS prefix), promote the matching `.nkr` ahead of other
        // archives and the folder beside it ahead of other folders, while
        // keeping loose `Resources/` folders first overall.
        if let Some(want_name) = preferred_name
            && !want_name.is_empty()
            && let Some(pos) = archive_sources.iter().position(|s| match s {
                Source::Nkr(_, _, _, p) => p
                    .file_name()
                    .is_some_and(|n| n.to_string_lossy().eq_ignore_ascii_case(&want_name)),
                _ => false,
            })
        {
            if let Some(Source::Nkr(_, _, _, nkr)) = archive_sources.get(pos)
                && let Some(folder) = folder_beside(nkr)
                && let Some(at) = loose_sources.iter().position(|s| {
                    matches!(s, Source::Loose(p) if p.canonicalize().is_ok_and(|p| p == folder))
                })
            {
                let preferred_folder = loose_sources.remove(at);
                loose_sources.insert(0, preferred_folder);
            }
            let preferred_src = archive_sources.remove(pos);
            archive_sources.insert(0, preferred_src);
        }

        let mut sources = loose_sources;
        sources.extend(archive_sources);
        for fallback in fallbacks {
            if fallback.is_dir() {
                let canon = fallback.canonicalize().unwrap_or_else(|_| fallback.clone());
                if seen.insert(canon) {
                    sources.push(Source::Loose(fallback.clone()));
                }
            }
        }

        Self {
            sources,
            instrument,
            key: None,
            keyed: false,
            keystreams: HashMap::new(),
            unreadable,
        }
    }

    /// The folder the library's resource container is saved in (a
    /// `Resources` folder's parent, or the folder of the `.nkr` / `.nicnt`
    /// holding it); `None` when the library has none.
    #[must_use]
    pub fn container_folder(&self) -> Option<PathBuf> {
        let path = match self.sources.first()? {
            Source::Loose(p)
            | Source::Nkr(_, _, _, p)
            | Source::Nicnt(_, _, p)
            | Source::RawNicnt(p) => p,
        };
        path.parent().map(Path::to_path_buf)
    }

    fn read_direct(&mut self, name: &str) -> Option<Vec<u8>> {
        self.read_direct_bounded(name, None)
    }

    /// Reads `Resources/<name>` while distinguishing absence (`Ok(None)`) from
    /// a present resource whose file or archive member failed to read (`Err`).
    pub(crate) fn read_checked(&mut self, name: &str) -> Result<Option<Vec<u8>>, String> {
        self.read_direct_bounded_checked(name, None)
    }

    /// Reads at most `max_bytes` from `Resources/<name>` without decrypting or
    /// allocating the rest of large archive members (e.g. PNG/SVG headers).
    pub fn read_prefix(&mut self, name: &str, max_bytes: usize) -> Option<Vec<u8>> {
        self.read_direct_bounded(name, Some(max_bytes))
    }

    fn read_direct_bounded(&mut self, name: &str, max_bytes: Option<usize>) -> Option<Vec<u8>> {
        self.read_direct_bounded_checked(name, max_bytes)
            .ok()
            .flatten()
    }

    fn read_direct_bounded_checked(
        &mut self,
        name: &str,
        max_bytes: Option<usize>,
    ) -> Result<Option<Vec<u8>>, String> {
        let normalized = kontra_format::paths::normalize_separators(name);
        let want = format!(
            "/{}",
            normalized.trim_start_matches('/').to_ascii_lowercase()
        );
        let matches = |stored: &str| {
            format!("/{}", stored.replace(['|', '\\'], "/").to_ascii_lowercase()).ends_with(&want)
        };
        // Large animated wallpaper strips can exceed the general resource
        // budget. The picture decoder bounds decoded frames separately and can
        // read non-interlaced strips row by row.
        let member_limit = if want.starts_with("/pictures/") && want.ends_with(".png") {
            48 << 20
        } else {
            LIMIT
        };
        let mut first_error: Option<String> = None;
        for i in 0..self.sources.len() {
            let Some(source) = self.sources.get_mut(i) else {
                break;
            };
            match source {
                Source::Loose(dir) => {
                    let Some(path) = loose_file_or_image_leaf(dir, &normalized) else {
                        continue;
                    };
                    match read_loose(&path, max_bytes, member_limit) {
                        Ok(bytes) => return Ok(Some(bytes)),
                        Err(e) => {
                            first_error.get_or_insert(e);
                        }
                    }
                }
                Source::Nicnt(file, table, _) => {
                    let Some(item) = table.items.iter().find(|item| matches(&item.filename)) else {
                        continue;
                    };
                    match table.read_item(&mut *file, item, LIMIT) {
                        Ok(mut bytes) => {
                            if let Some(max) = max_bytes {
                                bytes.truncate(max);
                            }
                            return Ok(Some(bytes));
                        }
                        Err(e) => {
                            first_error
                                .get_or_insert_with(|| format!("container read failed: {e}"));
                        }
                    }
                }
                Source::RawNicnt(_) => {}
                Source::Nkr(file, archive, index, _) => {
                    let Some(entry_name) = index.find(&want).map(str::to_owned) else {
                        continue;
                    };
                    let entry = match archive.member(&mut *file, &entry_name) {
                        Ok(Some(entry)) => entry,
                        Ok(None) => continue,
                        Err(e) => {
                            first_error
                                .get_or_insert_with(|| format!("archive member unreadable: {e}"));
                            continue;
                        }
                    };
                    if max_bytes.is_none() && entry.size > member_limit {
                        first_error.get_or_insert_with(|| {
                            format!("exceeds {member_limit}-byte limit ({} bytes)", entry.size)
                        });
                        continue;
                    }
                    let needs_builtin_v100 = entry.header_version == 0x100
                        && entry.key_index < ni_file::nkr::NKS_V100_KEYS.len() as u32;
                    if entry.encoded && !needs_builtin_v100 && !self.keyed {
                        self.keyed = true;
                        self.key = crate::access::library_key(&self.instrument).ok();
                    }
                    let max_read =
                        max_bytes.map_or(member_limit, |n| (n as u64).min(member_limit)) as usize;
                    match archive.read_entry_prefix_with_key(
                        &mut *file,
                        &entry.name,
                        max_read,
                        self.key.as_deref(),
                    ) {
                        Ok(bytes) => return Ok(Some(bytes)),
                        Err(first_err) => {
                            // An encrypted archive need not flag its members
                            // (Afflatus, Dolce): a failed read fetches the key once.
                            if !self.keyed {
                                self.keyed = true;
                                self.key = crate::access::library_key(&self.instrument).ok();
                                match archive.read_entry_prefix_with_key(
                                    &mut *file,
                                    &entry.name,
                                    max_read,
                                    self.key.as_deref(),
                                ) {
                                    Ok(bytes) => return Ok(Some(bytes)),
                                    Err(retry_err) => {
                                        first_error.get_or_insert_with(|| {
                                            format!("archive read failed: {retry_err}")
                                        });
                                    }
                                }
                            } else {
                                first_error.get_or_insert_with(|| {
                                    format!("archive read failed: {first_err}")
                                });
                            }
                        }
                    }
                }
            }
        }
        let Some(wallpaper) = normalized
            .strip_prefix("pictures/")
            .and_then(|rel| self.wallpaper(rel))
        else {
            return first_error.map_or(Ok(None), Err);
        };
        read_loose(&wallpaper, max_bytes, member_limit).map(Some)
    }

    /// The picture an instrument names by its path from the preset
    /// (`../../Skin.png`), or, for a preset moved from where it was saved,
    /// the nearest one of its name in the folders above (matched
    /// case-insensitively on Linux/macOS).
    fn wallpaper(&self, name: &str) -> Option<PathBuf> {
        if !name.starts_with("../") {
            return None;
        }
        let image = Path::new(name).extension()?.to_str()?;
        if !["png", "tga", "jpg", "jpeg", "webp"]
            .iter()
            .any(|ext| ext.eq_ignore_ascii_case(image))
        {
            return None;
        }
        let parent = self.instrument.parent()?;
        // Resolve the saved relative path (and intermediate directories)
        // case-insensitively, bounded to `DEPTH` ancestors above the instrument.
        let boundary = parent.ancestors().take(DEPTH + 1).last().unwrap_or(parent);
        if let Some(found) =
            kontra_format::paths::resolve_case_insensitive_bounded(parent, boundary, name, None)
            && found.is_file()
        {
            return Some(found);
        }
        let file = Path::new(name).file_name()?;
        self.instrument
            .ancestors()
            .skip(1)
            .take(DEPTH)
            .find_map(|dir| find_file_case_insensitive(dir, file))
    }

    /// `Resources/<name>` (`data/x.nka`), matched without case; `None` if absent.
    /// When `MST_artwork.png` is requested (container cover probe) and not directly
    /// present, falls back through `PAResources` / `NI Resources` / root cover names
    /// and bounded raw v1.0 `.nicnt` embedded PNG extraction.
    pub fn read(&mut self, name: &str) -> Option<Vec<u8>> {
        if let Some(bytes) = self.read_direct(name) {
            return Some(bytes);
        }
        let leaf = name.rsplit(['/', '\\']).next().unwrap_or(name);
        if leaf.eq_ignore_ascii_case("mst_artwork.png") {
            return self.read_cover_fallback();
        }
        None
    }

    fn read_cover_fallback(&mut self) -> Option<Vec<u8>> {
        let lib_root = root(&self.instrument);
        for candidate in COVER_FALLBACK_NAMES {
            if let Some(bytes) = self.read_direct(candidate) {
                return Some(bytes);
            }
            if let Some(file) = find_loose_cover_in_root(&lib_root, candidate)
                && let Ok(f) = File::open(file)
            {
                let mut bytes = Vec::new();
                if f.take(LIMIT).read_to_end(&mut bytes).is_ok() && !bytes.is_empty() {
                    return Some(bytes);
                }
            }
        }
        if self
            .instrument
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("nicnt"))
            && let Some(png) = extract_nicnt_png(&self.instrument)
        {
            return Some(png);
        }
        for src in &self.sources {
            let nicnt_path = match src {
                Source::RawNicnt(p) | Source::Nicnt(_, _, p) => Some(p.as_path()),
                _ => None,
            };
            if let Some(p) = nicnt_path
                && let Some(png) = extract_nicnt_png(p)
            {
                return Some(png);
            }
        }
        None
    }
}

impl Resources {
    /// Where `Resources/<name>` sits in a loose folder, `.nicnt`, or `.nkr`
    /// archive, for a reader that opens it itself (a convolution response).
    pub(crate) fn locate(&mut self, name: &str) -> Option<crate::samples::Location> {
        let normalized = kontra_format::paths::normalize_separators(name);
        let want = format!(
            "/{}",
            normalized.trim_start_matches('/').to_ascii_lowercase()
        );
        let matches = |stored: &str| {
            format!("/{}", stored.replace(['|', '\\'], "/").to_ascii_lowercase()).ends_with(&want)
        };
        for i in 0..self.sources.len() {
            let found = match self.sources.get_mut(i)? {
                Source::Loose(dir) => {
                    let Some(file) = loose_path(dir, &normalized) else {
                        continue;
                    };
                    // Inside the folder, `..` and symlinks resolved.
                    let real = |p: &Path| p.canonicalize().ok();
                    let inside = real(&file)
                        .zip(real(dir))
                        .is_some_and(|(f, d)| f.starts_with(d));
                    (inside && file.is_file()).then_some(crate::samples::Location {
                        file,
                        offset: 0,
                        size: None,
                        keystream: None,
                    })
                }
                Source::RawNicnt(_) => None,
                Source::Nicnt(_, table, path) => {
                    let Some(item) = table.items.iter().find(|item| matches(&item.filename)) else {
                        continue;
                    };
                    let Some(offset) = table
                        .file_section_offset
                        .checked_add(item.file_start_offset)
                    else {
                        continue;
                    };
                    Some(crate::samples::Location {
                        file: path.clone(),
                        offset,
                        size: Some(item.file_size),
                        keystream: None,
                    })
                }
                Source::Nkr(file, archive, index, path) => {
                    let Some(member_name) = index.find(&want).map(str::to_owned) else {
                        continue;
                    };
                    let Ok(Some(entry)) = archive.member(&mut *file, &member_name) else {
                        continue;
                    };
                    if !entry.valid {
                        continue;
                    }
                    let keystream = match (entry.encoded, entry.header_version, entry.key_index) {
                        (false, _, _) | (true, _, 0xff) => None,
                        (true, 0x100, idx) if idx < ni_file::nkr::NKS_V100_KEYS.len() as u32 => {
                            crate::access::v100_keystream(idx)
                        }
                        (true, _, 0x100) => {
                            let dir = path.parent().unwrap_or(path).to_path_buf();
                            let stream = match self.keystreams.entry(dir) {
                                std::collections::hash_map::Entry::Occupied(k) => k.get().clone(),
                                std::collections::hash_map::Entry::Vacant(slot) => {
                                    let Ok(key) = crate::access::keystream(path) else {
                                        continue;
                                    };
                                    slot.insert(key).clone()
                                }
                            };
                            Some(crate::access::repeat_keystream(stream, entry.offset))
                        }
                        (true, _, _) => continue,
                    };
                    Some(crate::samples::Location {
                        file: path.clone(),
                        offset: entry.offset,
                        size: Some(entry.size),
                        keystream,
                    })
                }
            };
            if found.is_some() {
                return found;
            }
        }
        None
    }

    /// The files anywhere under `Resources/<folder>/` (or leading `<folder>/`)
    /// of every source, by their path from it (`a/b.nui`).
    pub(crate) fn under(&self, folder: &str) -> Vec<String> {
        let folder_norm = kontra_format::paths::normalize_separators(folder);
        let folder_trimmed = folder_norm.trim_matches('/');
        let folder_lower = folder_trimmed.to_ascii_lowercase();
        let want_res = format!("resources/{folder_lower}/");
        let want_lead = format!("{folder_lower}/");
        let inside = |stored: &str| {
            let stored = stored.replace(['|', '\\'], "/");
            let trimmed = stored.trim_start_matches('/');
            let lower = trimmed.to_ascii_lowercase();
            let name = if let Some(pos) = lower.find(&want_res) {
                trimmed.get(pos + want_res.len()..)?
            } else if lower.starts_with(&want_lead) {
                trimmed.get(want_lead.len()..)?
            } else {
                return None;
            };
            (!name.is_empty()).then(|| name.to_string())
        };
        let mut names: Vec<String> = Vec::new();
        for source in &self.sources {
            let found: Vec<String> = match source {
                Source::Loose(dir) => {
                    kontra_format::paths::resolve_case_insensitive(dir, folder_trimmed, None)
                        .map(|sub| walk(&sub, ""))
                        .unwrap_or_default()
                }
                Source::RawNicnt(_) => Vec::new(),
                Source::Nicnt(_, table, _) => table
                    .items
                    .iter()
                    .filter_map(|i| inside(&i.filename))
                    .collect(),
                Source::Nkr(_, archive, _, _) => {
                    archive.members().filter_map(|e| inside(&e.name)).collect()
                }
            };
            for name in found {
                if !names.iter().any(|n| n.eq_ignore_ascii_case(&name)) {
                    names.push(name);
                }
            }
        }
        names
    }

    /// Every stored name of the archives and containers, as they are stored.
    #[must_use]
    pub fn member_names(&self) -> Vec<String> {
        let mut names = Vec::new();
        for source in &self.sources {
            match source {
                Source::Loose(_) | Source::RawNicnt(_) => {}
                Source::Nicnt(_, table, _) => {
                    names.extend(table.items.iter().map(|i| i.filename.clone()))
                }
                Source::Nkr(_, archive, _, _) => {
                    names.extend(archive.members().map(|e| e.name.clone()))
                }
            }
        }
        names
    }

    /// The library's `.nkr` archives.
    pub(crate) fn archives(&self) -> impl Iterator<Item = &Path> {
        self.opened().map(|(path, _, _)| path)
    }

    /// The `.nkr` archives open here, with their handles and indexes.
    pub(crate) fn opened(&self) -> impl Iterator<Item = (&Path, &File, &Archive)> {
        self.sources.iter().filter_map(|s| match s {
            Source::Nkr(file, index, _, path) => Some((path.as_path(), file, index)),
            _ => None,
        })
    }
}

/// The library folder of the instrument at absolute `path`: the nearest
/// ancestor holding `Samples`, a `.nicnt` or `Resources`; else its own folder.
pub(crate) fn root(path: &Path) -> PathBuf {
    find_root(path)
        .or_else(|| path.parent().map(Path::to_path_buf))
        .unwrap_or_else(|| PathBuf::from("."))
}

/// Whether `dir` is a filesystem or drive root (e.g. `/` or `C:\`).
/// A drive root is never a Kontakt library root even if a top-level `Samples`
/// or `Resources` folder exists on that drive.
pub(crate) fn is_drive_root(dir: &Path) -> bool {
    dir.parent().is_none()
}

/// A library root supported by one unambiguous NICNT ancestor.
pub(crate) fn known_root(path: &Path) -> Option<PathBuf> {
    let mut root = None;
    for dir in path
        .ancestors()
        .skip(1)
        .take(DEPTH)
        .filter(|dir| !is_drive_root(dir))
    {
        let count = entries(dir)
            .iter()
            .filter(|p| {
                p.is_file()
                    && p.extension()
                        .is_some_and(|e| e.eq_ignore_ascii_case("nicnt"))
            })
            .count();
        match count {
            0 => {}
            1 if root.is_none() => root = Some(dir.to_path_buf()),
            _ => return None,
        }
    }
    root
}

/// Looks up `file` inside `dir`, matching exact case first and falling back
/// to a deterministic ASCII case-insensitive directory scan for cross-platform presets.
fn find_file_case_insensitive(dir: &Path, file: &OsStr) -> Option<PathBuf> {
    let direct = dir.join(file);
    if direct.is_file() {
        return Some(direct);
    }
    let wanted = file.to_str()?;
    let mut matches: Vec<PathBuf> = std::fs::read_dir(dir)
        .ok()?
        .flatten()
        .filter_map(|entry| {
            let ok = entry
                .file_name()
                .to_str()
                .is_some_and(|name| name.eq_ignore_ascii_case(wanted));
            if !ok {
                return None;
            }
            let path = entry.path();
            path.is_file().then_some(path)
        })
        .collect();
    matches.sort();
    matches.into_iter().next()
}

fn find_root(path: &Path) -> Option<PathBuf> {
    let ancestors: Vec<&Path> = path
        .ancestors()
        .skip(1)
        .take(DEPTH)
        .filter(|dir| !is_drive_root(dir))
        .collect();
    // 1. Walk nearest-first: prefer the nearest `.nicnt` registration file so
    //    libraries with nested `Instruments/Sub/Samples` folders still resolve
    //    their root `.nicnt` and `Resources/`, unless a nearer ancestor is
    //    already a complete unregistered library (having its own Instruments,
    //    Samples and Resources folders) so an enclosing `.nicnt` cannot shadow
    //    the child library's own resources.
    for &dir in &ancestors {
        let children = entries(dir);
        let has_nicnt = children.iter().any(|p| {
            p.is_file()
                && p.extension()
                    .is_some_and(|e| e.eq_ignore_ascii_case("nicnt"))
        });
        if has_nicnt {
            return Some(dir.to_path_buf());
        }
        let has_instruments = children
            .iter()
            .any(|p| p.is_dir() && (named(p, "Instruments") || named(p, "Multis")));
        let has_samples = children.iter().any(|p| {
            p.is_dir()
                && (named(p, "Samples")
                    || p.file_name().is_some_and(|n| {
                        let lower = n.to_string_lossy().to_ascii_lowercase();
                        lower.ends_with(" samples") || lower == "audio"
                    }))
        });
        let has_resources = children.iter().any(|p| {
            p.is_dir()
                && (named(p, "Resources") || named(p, "PAResources") || named(p, "NI Resources"))
        });
        if has_instruments && has_samples && has_resources {
            return Some(dir.to_path_buf());
        }
    }
    // 2. Prefer structural markers anywhere among the ancestors. Only fall
    //    back to an archive or cache marker when no such structure exists.
    let mut archive_root = None;
    for dir in ancestors {
        let children = entries(dir);
        let has_core = children.iter().any(|p| {
            p.is_dir()
                && (named(p, "Samples")
                    || named(p, "Resources")
                    || named(p, "PAResources")
                    || named(p, "NI Resources"))
        });
        let has_instruments = children
            .iter()
            .any(|p| p.is_dir() && (named(p, "Instruments") || named(p, "Multis")));
        let has_named_samples = children.iter().any(|p| {
            p.is_dir()
                && p.file_name().is_some_and(|n| {
                    let lower = n.to_string_lossy().to_ascii_lowercase();
                    lower.ends_with(" samples") || lower == "audio"
                })
        });
        if has_core || (has_instruments && has_named_samples) || split_samples(&children) {
            return Some(dir.to_path_buf());
        }
        if archive_root.is_none()
            && children.iter().any(|p| {
                p.is_file()
                    && p.extension().is_some_and(|e| {
                        ["nkr", "nkx", "nkc", "nks"]
                            .iter()
                            .any(|ext| e.eq_ignore_ascii_case(ext))
                    })
            })
        {
            archive_root = Some(dir.to_path_buf());
        }
    }
    archive_root
}

/// Whether a folder keeps its instruments (`Instruments`, `Kontakt 4
/// instruments`) beside folders that each hold their own `Samples`, one per
/// microphone: `P1 Player/samples`, `P2 Close/samples`.
fn split_samples(children: &[PathBuf]) -> bool {
    let instruments = |p: &Path| {
        p.file_name().is_some_and(|n| {
            let lower = n.to_string_lossy().to_ascii_lowercase();
            lower == "instruments" || lower.ends_with(" instruments")
        })
    };
    children.iter().any(|p| p.is_dir() && instruments(p))
        && children
            .iter()
            .filter(|p| p.is_dir() && !instruments(p))
            .any(|p| entries(p).iter().any(|s| named(s, "Samples") && s.is_dir()))
}

/// The files under `dir`, by their path from it after `prefix`.
fn walk(dir: &Path, prefix: &str) -> Vec<String> {
    let mut out = Vec::new();
    for p in entries(dir) {
        let Some(name) = p.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        let name = format!("{prefix}{name}");
        if p.is_dir() {
            out.extend(walk(&p, &format!("{name}/")));
        } else {
            out.push(name);
        }
    }
    out
}

fn entries(dir: &Path) -> Vec<PathBuf> {
    let mut found: Vec<_> = std::fs::read_dir(dir)
        .map(|read| read.flatten().map(|e| e.path()).collect())
        .unwrap_or_default();
    found.sort();
    found
}

/// The `Resources` folder beside container `nkr`, which Kontakt reads instead
/// of the container for as long as it is there (KSP manual, Resource Container).
fn folder_beside(nkr: &Path) -> Option<PathBuf> {
    entries(nkr.parent()?)
        .into_iter()
        .find(|p| named(p, "Resources") && p.is_dir())
        .map(|p| p.canonicalize().unwrap_or(p))
}

/// A loose file's first `max_bytes`, or all of it. One over `limit` is refused
/// for both: its start must not describe a picture another source then supplies.
fn read_loose(path: &Path, max_bytes: Option<usize>, limit: u64) -> Result<Vec<u8>, String> {
    let file = File::open(path).map_err(|e| format!("open failed: {e}"))?;
    let size = file.metadata().map_or(0, |m| m.len());
    if size > limit {
        return Err(format!("exceeds {limit}-byte limit ({size} bytes)"));
    }
    let mut bytes = Vec::new();
    file.take(max_bytes.map_or(limit, |n| (n as u64).min(limit)))
        .read_to_end(&mut bytes)
        .map_err(|e| format!("read failed: {e}"))?;
    Ok(bytes)
}

/// A loose resource name consists of normal components relative to Resources.
fn resolve_preferred_container(
    instrument_path: &Path,
    root_canon: &Path,
    norm: &str,
) -> Option<PathBuf> {
    let raw = Path::new(norm);
    if raw.is_absolute()
        && !raw
            .components()
            .any(|c| matches!(c, std::path::Component::ParentDir))
        && raw.exists()
    {
        return Some(raw.to_path_buf());
    }
    let parent = instrument_path.parent()?;
    let rels: Vec<&str> = [norm, norm.trim_start_matches('/')]
        .into_iter()
        .filter(|s| !s.is_empty())
        .collect();
    for base in [parent, root_canon] {
        for &rel in &rels {
            let candidate = kontra_format::paths::lexical_clean(&base.join(rel));
            if !candidate.starts_with(root_canon) {
                continue;
            }
            if candidate.exists()
                && candidate
                    .canonicalize()
                    .is_ok_and(|c| c.starts_with(root_canon))
            {
                return Some(candidate);
            }
            if let Some(resolved) =
                kontra_format::paths::resolve_case_insensitive_bounded(base, root_canon, rel, None)
                && resolved.exists()
                && resolved
                    .canonicalize()
                    .is_ok_and(|c| c.starts_with(root_canon))
            {
                return Some(resolved);
            }
        }
    }
    None
}

fn loose_path(root: &Path, normalized: &str) -> Option<PathBuf> {
    Path::new(normalized)
        .components()
        .all(|part| matches!(part, std::path::Component::Normal(_)))
        .then(|| {
            kontra_format::paths::resolve_case_insensitive(root, normalized, None).or_else(|| {
                // When `root` is itself a `pictures` directory (e.g.
                // `Documents/Native Instruments/Kontakt 8/pictures`), also
                // resolve lookups prefixed with `pictures/`.
                let stripped = normalized
                    .strip_prefix("pictures/")
                    .or_else(|| normalized.strip_prefix("Pictures/"))?;
                kontra_format::paths::resolve_case_insensitive(root, stripped, None)
            })
        })
        .flatten()
}

/// Official Kontakt user (`Documents/Native Instruments/Kontakt 8/pictures`)
/// and factory resource fallback directories, searched after library `Resources/`
/// and `.nkr`/`.nicnt` containers.
fn kontakt_fallback_dirs() -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    if let Some(custom) = std::env::var_os("KONTRA_KONTAKT_PICTURES_DIR") {
        let p = PathBuf::from(custom);
        if !p.as_os_str().is_empty() {
            dirs.push(p);
        }
    }
    if let Some(home) = std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .map(PathBuf::from)
    {
        let docs = home.join("Documents").join("Native Instruments");
        for ver in ["Kontakt 8", "Kontakt 7", "Kontakt"] {
            dirs.push(docs.join(ver).join("pictures"));
            dirs.push(docs.join(ver));
        }
    }
    #[cfg(target_os = "macos")]
    {
        let factory = PathBuf::from("/Library/Application Support/Native Instruments");
        for ver in ["Kontakt 8", "Kontakt 7", "Kontakt"] {
            dirs.push(factory.join(ver).join("pictures"));
        }
    }
    #[cfg(target_os = "windows")]
    {
        if let Some(common) = std::env::var_os("CommonProgramFiles") {
            let factory = PathBuf::from(common).join("Native Instruments");
            for ver in ["Kontakt 8", "Kontakt 7", "Kontakt"] {
                dirs.push(factory.join(ver).join("pictures"));
            }
        }
    }
    dirs
}

fn named(path: &Path, name: &str) -> bool {
    path.file_name()
        .is_some_and(|n| n.eq_ignore_ascii_case(name))
}

fn loose_file_or_image_leaf(dir: &Path, normalized: &str) -> Option<PathBuf> {
    if let Some(found) = loose_path(dir, normalized) {
        return Some(found);
    }
    // `PAResources/image/<library>/<leaf>` and `NI Resources/image/<library>/<leaf>`
    // nest artwork one or two folders deep under `image/`.
    if !normalized.contains('/')
        && (named(dir, "PAResources") || named(dir, "NI Resources"))
        && let Some(image_dir) = kontra_format::paths::resolve_case_insensitive(dir, "image", None)
    {
        return find_leaf_bounded(&image_dir, normalized, 3);
    }
    None
}

fn find_loose_cover_in_root(lib_root: &Path, candidate: &str) -> Option<PathBuf> {
    if let Ok(rd) = std::fs::read_dir(lib_root) {
        for entry in rd.flatten() {
            let p = entry.path();
            if p.is_file()
                && p.file_name()
                    .is_some_and(|n| n.to_string_lossy().eq_ignore_ascii_case(candidate))
            {
                return Some(p);
            }
        }
    }
    for res_dir in ["PAResources", "NI Resources"] {
        if let Some(dir) = kontra_format::paths::resolve_case_insensitive(lib_root, res_dir, None)
            && let Some(img) = kontra_format::paths::resolve_case_insensitive(&dir, "image", None)
            && let Some(found) = find_leaf_bounded(&img, candidate, 3)
        {
            return Some(found);
        }
    }
    None
}

fn find_leaf_bounded(dir: &Path, leaf: &str, max_depth: usize) -> Option<PathBuf> {
    if max_depth == 0 {
        return None;
    }
    for p in entries(dir) {
        if p.is_file()
            && p.file_name()
                .is_some_and(|n| n.to_string_lossy().eq_ignore_ascii_case(leaf))
        {
            return Some(p);
        }
        if p.is_dir()
            && let Some(found) = find_leaf_bounded(&p, leaf, max_depth - 1)
        {
            return Some(found);
        }
    }
    None
}

/// Extracts the largest valid embedded PNG (`\x89PNG\r\n\x1a\n`..`IEND`) from a raw
/// byte slice (such as a v1.0 `.nicnt` container lacking an `NI FC MTD` member table).
#[must_use]
pub fn extract_embedded_png(bytes: &[u8]) -> Option<Vec<u8>> {
    const MAX_CANDIDATES: usize = 64;
    const MAX_CHUNKS: usize = 4096;

    let haystack = bytes
        .get(..bytes.len().min(MAX_NICNT_RAW_SCAN_BYTES))
        .unwrap_or(bytes);
    let mut best: Option<(u8, u64, usize, usize)> = None;
    let mut search_from = 0usize;
    let mut candidates = 0usize;

    while search_from + PNG_SIG.len() + 25 <= haystack.len() && candidates < MAX_CANDIDATES {
        let Some(tail) = haystack.get(search_from..) else {
            break;
        };
        let Some(rel) = tail.windows(PNG_SIG.len()).position(|w| w == PNG_SIG) else {
            break;
        };
        let start = search_from + rel;
        search_from = start + PNG_SIG.len();
        candidates += 1;

        let mut pos = start + PNG_SIG.len();
        let Some(
            &[
                l0,
                l1,
                l2,
                l3,
                b'I',
                b'H',
                b'D',
                b'R',
                w0,
                w1,
                w2,
                w3,
                h0,
                h1,
                h2,
                h3,
                ..,
            ],
        ) = haystack.get(pos..pos + 21)
        else {
            continue;
        };
        if u32::from_be_bytes([l0, l1, l2, l3]) != 13 {
            continue;
        }
        let width = u32::from_be_bytes([w0, w1, w2, w3]);
        let height = u32::from_be_bytes([h0, h1, h2, h3]);
        if width == 0 || height == 0 || width > 8192 || height > 8192 {
            continue;
        }

        let mut end_pos = None;
        for _ in 0..MAX_CHUNKS {
            let Some(&[c0, c1, c2, c3, t0, t1, t2, t3]) = haystack.get(pos..pos + 8) else {
                break;
            };
            let chunk_len = u32::from_be_bytes([c0, c1, c2, c3]) as usize;
            let chunk_type = [t0, t1, t2, t3];
            let Some(next) = pos.checked_add(12).and_then(|p| p.checked_add(chunk_len)) else {
                break;
            };
            if next > haystack.len() {
                break;
            }
            pos = next;
            if &chunk_type == b"IEND" && chunk_len == 0 {
                end_pos = Some(pos);
                break;
            }
        }

        if let Some(end) = end_pos {
            let cover_tier = u8::from(width >= 48 && height >= 32);
            let area = u64::from(width) * u64::from(height);
            if best.is_none_or(|(t, a, _, _)| (cover_tier, area) > (t, a)) {
                best = Some((cover_tier, area, start, end));
            }
            search_from = end;
        }
    }

    let (_, _, start, end) = best?;
    haystack.get(start..end).map(<[u8]>::to_vec)
}

/// Reads up to 16 MiB from `path` and extracts the largest valid embedded PNG.
#[must_use]
pub fn extract_nicnt_png(path: &Path) -> Option<Vec<u8>> {
    let file = File::open(path).ok()?;
    let mut buf = Vec::new();
    file.take(MAX_NICNT_RAW_SCAN_BYTES as u64)
        .read_to_end(&mut buf)
        .ok()?;
    extract_embedded_png(&buf)
}

fn nicnt_table(path: &Path) -> Option<Source> {
    let mut file = File::open(path).ok()?;
    let mut head = Vec::new();
    (&mut file).take(4 << 20).read_to_end(&mut head).ok()?;
    let at = head
        .windows(MARKER.len())
        .enumerate()
        .skip(1)
        .find_map(|(at, bytes)| (bytes == MARKER).then_some(at))?;
    file.seek(SeekFrom::Start(at as u64)).ok()?;
    let (table, _) = NIFileContainer::read_table(&mut file).ok()?;
    Some(Source::Nicnt(file, table, path.to_path_buf()))
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    struct Scratch(PathBuf);
    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[cfg(unix)]
    #[test]
    fn resource_key_lookup_keeps_the_caller_alias() {
        let base =
            std::env::temp_dir().join(format!("kontra-resource-key-alias-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let real = base.join("real/Instruments/Patch.nki");
        let alias = base.join("alias/Patch.nki");
        std::fs::create_dir_all(real.parent().unwrap()).unwrap();
        std::fs::create_dir_all(alias.parent().unwrap()).unwrap();
        std::fs::write(&real, b"").unwrap();
        std::fs::write(
            base.join("alias/Library.nicnt"),
            format!("<JDX>{}</JDX><HU>{}</HU>", "aa".repeat(32), "bb".repeat(16)),
        )
        .unwrap();
        std::os::unix::fs::symlink(&real, &alias).unwrap();
        let resources = super::Resources::open(&alias);
        assert_eq!(resources.instrument, alias);
        assert!(crate::access::library_key(&resources.instrument).is_ok());
        assert!(crate::access::library_key(&real).is_err());
        std::fs::remove_dir_all(base).unwrap();
    }

    #[test]
    fn library_root_requires_one_unambiguous_nicnt() {
        // Not the crate dir (the test's cwd): writing there touches the source
        // tree, which reruns kontra-plugin's build script and relinks it.
        let base = std::env::temp_dir().join(format!(".library-root-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base); // a killed run with a reused pid leaves files
        let scratch = Scratch(base.clone());
        let instrument_dir = base.join("Instruments");
        std::fs::create_dir_all(instrument_dir.join("Resources")).unwrap();
        std::fs::write(base.join("Library.nicnt"), []).unwrap();
        let instrument = instrument_dir.join("Patch.nki");
        assert_eq!(super::known_root(&instrument), Some(base.clone()));
        std::fs::write(base.join("Other.nicnt"), []).unwrap();
        assert_eq!(super::known_root(&instrument), None);
        std::fs::remove_file(base.join("Library.nicnt")).unwrap();
        std::fs::remove_file(base.join("Other.nicnt")).unwrap();
        assert_eq!(super::known_root(&instrument), None);
        drop(scratch);
    }
}

#[cfg(test)]
#[test]
fn structural_library_roots_outrank_a_nearer_archive_cache() {
    let dir = std::env::temp_dir().join(format!("kontra-kontakt-root-{}", std::process::id()));
    let instruments = dir.join("Instruments");
    let samples = dir.join("Samples");
    std::fs::create_dir_all(&instruments).unwrap();
    std::fs::create_dir_all(&samples).unwrap();
    std::fs::write(instruments.join("Cache.nkc"), b"").unwrap();
    let preset = instruments.join("Patch.nki");
    assert_eq!(find_root(&preset), Some(dir.clone()));
    std::fs::remove_dir(&samples).unwrap();
    assert_eq!(find_root(&preset), Some(instruments));
    std::fs::remove_dir_all(dir).unwrap();
}

#[cfg(test)]
#[test]
fn samples_split_by_microphone_outrank_an_archive_beside_the_preset() {
    let dir = std::env::temp_dir().join(format!("kontra-kontakt-split-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let main = dir.join("Instruments/Main Instruments");
    std::fs::create_dir_all(&main).unwrap();
    std::fs::write(main.join("Grand.nkr"), b"").unwrap();
    let preset = main.join("Grand.nki");
    assert_eq!(find_root(&preset), Some(main));
    std::fs::create_dir_all(dir.join("P1 Player/samples")).unwrap();
    assert_eq!(find_root(&preset), Some(dir.clone()));
    std::fs::remove_dir_all(dir).unwrap();
}

/// A library still worked on, or unpacked, keeps its files in the `Resources`
/// folder beside a container with nothing but folders in it.
#[cfg(test)]
#[test]
fn the_resources_folder_beside_a_container_is_read_wherever_the_container_is() {
    let dir = std::env::temp_dir().join(format!("kontra-kontakt-beside-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let instruments = dir.join("Instruments");
    let pictures = dir.join("Samples/Resources/Resources/pictures");
    for d in [&instruments, &pictures] {
        std::fs::create_dir_all(d).unwrap();
    }
    let nkr = make_plain_nkr_nested(&["Resources", "pictures", "Old.png"], b"old");
    std::fs::write(dir.join("Samples/Resources/Pack.nkr"), nkr).unwrap();
    std::fs::write(pictures.join("Dial.png"), b"dial").unwrap();
    std::fs::write(pictures.join("Old.png"), b"new").unwrap();
    let preset = instruments.join("Patch.nki");
    // A preset may name the container by its index file, here or not.
    for (named, index) in [("Pack.nkr", false), ("Pack.nkc", false), ("Pack.nkc", true)] {
        if index {
            std::fs::write(dir.join("Samples/Resources/Pack.nkc"), b"").unwrap();
        }
        let named = format!("../Samples/Resources/{named}");
        let mut res = Resources::open_preferring(&preset, Some(&named));
        let mut read = |name: &str| res.read(name);
        assert_eq!(read("pictures/dial.png").as_deref(), Some(&b"dial"[..]));
        // The folder comes before the container.
        assert_eq!(read("pictures/Old.png").as_deref(), Some(&b"new"[..]));
    }

    // The same for a container beside the preset, in a folder of its own.
    let deep = instruments.join("Main");
    std::fs::create_dir_all(deep.join("resources/pictures")).unwrap();
    std::fs::write(deep.join("resources/pictures/Knob.png"), b"knob").unwrap();
    let nkr = make_plain_nkr_nested(&["Resources", "pictures", "Other.png"], b"other");
    std::fs::write(deep.join("Beside.nkr"), nkr).unwrap();
    // The library's root is above, so its own folders do not hold this one.
    std::fs::write(dir.join("Library.nicnt"), []).unwrap();
    let mut res = Resources::open(&deep.join("Patch.nki"));
    assert_eq!(res.read("pictures/Knob.png").as_deref(), Some(&b"knob"[..]));
    std::fs::remove_dir_all(dir).unwrap();
}

/// The container a preset names comes first, and so does the folder beside it,
/// also when only the name is left of a path from another computer.
#[cfg(test)]
#[test]
fn a_container_named_by_a_foreign_path_leads_with_the_folder_beside_it() {
    let dir = std::env::temp_dir().join(format!("kontra-kontakt-foreign-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let deep = dir.join("Instruments/Main");
    for (place, name) in [(dir.join("Resources"), "Alpha"), (deep.clone(), "Zeta")] {
        let pictures = place.join("Resources/pictures");
        std::fs::create_dir_all(&pictures).unwrap();
        std::fs::write(pictures.join("Dial.png"), name).unwrap();
        let nkr = make_plain_nkr_nested(&["Resources", "pictures", "Old.png"], name.as_bytes());
        std::fs::write(place.join(format!("{name}.nkr")), nkr).unwrap();
    }
    std::fs::write(dir.join("Library.nicnt"), []).unwrap();
    for named in ["Zeta.nkc", r"F:\Lib\Zeta.nkc", r"F:\Lib\Zeta.nkr"] {
        let mut res = Resources::open_preferring(&deep.join("Patch.nki"), Some(named));
        for picture in ["pictures/Dial.png", "pictures/Old.png"] {
            let bytes = res.read(picture);
            assert_eq!(bytes.as_deref(), Some(&b"Zeta"[..]), "{named}: {picture}");
        }
    }
    std::fs::remove_dir_all(dir).unwrap();
}

#[cfg(test)]
#[test]
fn containers_and_wallpapers_are_found_where_the_preset_names_them() {
    let dir = std::env::temp_dir().join(format!("kontra-kontakt-near-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let deep = dir.join("Instruments/Main");
    for d in [&deep, &dir.join("Samples"), &dir.join("Resources")] {
        std::fs::create_dir_all(d).unwrap();
    }
    let nkr = |name| make_plain_nkr_nested(&["Resources", "pictures", name], b"pic");
    std::fs::write(dir.join("Resources/Pack.nkr"), nkr("Fader.PNG")).unwrap();
    std::fs::write(deep.join("Beside.nkr"), nkr("lock.PNG")).unwrap();
    std::fs::write(dir.join("Skin.png"), b"skin").unwrap();
    let mut res = Resources::open(&deep.join("Patch.nki"));
    let mut read = |name: &str| res.read(name);
    assert_eq!(read("pictures/Fader.png").as_deref(), Some(&b"pic"[..]));
    assert_eq!(read("pictures/lock.png").as_deref(), Some(&b"pic"[..]));
    // By its path, then from where the preset no longer is.
    for name in ["../../Skin.png", "../../../../Skin.png"] {
        let bytes = read(&format!("pictures/{name}"));
        assert_eq!(bytes.as_deref(), Some(&b"skin"[..]), "{name}");
    }
    // Only a wallpaper's path leaves the library's resources.
    assert_eq!(read("pictures/Skin.png"), None);
    assert_eq!(read("pictures/../../Skin.txt"), None);
    std::fs::remove_dir_all(dir).unwrap();
}

#[cfg(test)]
#[test]
fn complete_unregistered_nested_library_is_not_shadowed_by_enclosing_nicnt() {
    let dir =
        std::env::temp_dir().join(format!("kontra-kontakt-nested-root-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);

    // Enclosing bundle with its own `.nicnt` and `Resources/`.
    std::fs::create_dir_all(dir.join("Resources")).unwrap();
    std::fs::write(dir.join("Outer.nicnt"), b"").unwrap();
    std::fs::write(dir.join("Resources/script.txt"), b"outer").unwrap();

    // Complete unregistered nested library with its own Instruments/Samples/Resources.
    let child = dir.join("ChildLib");
    std::fs::create_dir_all(child.join("Instruments")).unwrap();
    std::fs::create_dir_all(child.join("Samples")).unwrap();
    std::fs::create_dir_all(child.join("Resources")).unwrap();
    std::fs::write(child.join("Resources/script.txt"), b"child").unwrap();
    let child_preset = child.join("Instruments/Patch.nki");
    std::fs::write(&child_preset, b"").unwrap();

    assert_eq!(find_root(&child_preset), Some(child.clone()));
    let mut child_res = Resources::open(&child_preset);
    assert_eq!(child_res.read("script.txt").as_deref(), Some(&b"child"[..]));

    // Incomplete nested subfolder (like Evolve R2's `Instruments/Sub/Samples`)
    // still resolves up to the enclosing `.nicnt` root.
    let sub = dir.join("Instruments/4 Tonality");
    std::fs::create_dir_all(sub.join("Samples")).unwrap();
    let sub_preset = sub.join("Tone.nki");
    std::fs::write(&sub_preset, b"").unwrap();
    assert_eq!(find_root(&sub_preset), Some(dir.clone()));

    std::fs::remove_dir_all(&dir).unwrap();
}

#[cfg(test)]
fn make_plain_nkr_nested(segments: &[&str], payload: &[u8]) -> Vec<u8> {
    assert!(!segments.is_empty());
    let mut out = Vec::new();
    let enc = |s: &str| -> Vec<u8> {
        s.encode_utf16()
            .chain([0])
            .flat_map(u16::to_le_bytes)
            .collect()
    };
    let mut dir_offsets = Vec::with_capacity(segments.len());
    let mut cur = 0u32;
    for seg in segments {
        dir_offsets.push(cur);
        cur += 22 + 8 + enc(seg).len() as u32;
    }
    let member_offset = cur;
    for (i, seg) in segments.iter().enumerate() {
        let name = enc(seg);
        let is_file = i + 1 == segments.len();
        let (reference, kind): (u32, u16) = if is_file {
            (member_offset, 0)
        } else {
            (dir_offsets[i + 1], 1)
        };
        out.extend(0x5e70_ac54u32.to_le_bytes());
        out.extend(0x110u16.to_le_bytes());
        out.extend([0; 8]);
        out.extend(1u32.to_le_bytes());
        out.extend([0; 4]);
        out.extend((8 + name.len() as u16).to_le_bytes());
        out.extend(reference.to_le_bytes());
        out.extend(kind.to_le_bytes());
        out.extend(name);
    }
    out.extend(0x2ae9_05fau32.to_le_bytes());
    out.extend(0x110u16.to_le_bytes());
    out.extend([0; 4]);
    out.extend(0xffu32.to_le_bytes());
    out.extend((payload.len() as u32).to_le_bytes());
    out.extend([0; 4]);
    out.extend(payload);
    out
}

#[cfg(test)]
#[test]
fn archived_picture_png_has_a_separate_bounded_read_budget() {
    let dir = std::env::temp_dir().join(format!("kontra-picture-budget-{}", std::process::id()));
    std::fs::create_dir_all(dir.join("Samples")).unwrap();
    let instrument = dir.join("Patch.nki");
    std::fs::write(&instrument, []).unwrap();
    for (name, size, allowed) in [
        ("picture.png", LIMIT + 1, true),
        ("oversized.png", (48 << 20) + 1, false),
        ("control.txt", LIMIT + 1, false),
    ] {
        let marker = b"fixture";
        let mut bytes = make_plain_nkr_nested(&["Resources", "pictures", name], marker);
        let size_offset = bytes.len() - marker.len() - 8;
        bytes[size_offset..size_offset + 4].copy_from_slice(&(size as u32).to_le_bytes());
        let archive = dir.join(format!("{name}.nkr"));
        std::fs::write(&archive, &bytes).unwrap();
        File::options()
            .write(true)
            .open(&archive)
            .unwrap()
            .set_len(bytes.len() as u64 - marker.len() as u64 + size)
            .unwrap();
        let mut resources = Resources::open(&instrument);
        let path = format!("pictures/{name}");
        assert_eq!(
            resources.read_prefix(&path, marker.len()).as_deref(),
            Some(marker.as_slice())
        );
        let full = resources.read_checked(&path);
        if allowed {
            assert_eq!(full.unwrap().unwrap().len() as u64, size);
        } else {
            assert!(full.unwrap_err().contains("exceeds"), "{name}");
        }
    }
    std::fs::remove_dir_all(dir).unwrap();
}

/// A loose file is read whole, under the archive's budgets, or left to the
/// archive: never cut short.
#[cfg(test)]
#[test]
fn a_loose_file_is_read_whole_or_left_to_the_archive() {
    let dir = std::env::temp_dir().join(format!("kontra-loose-budget-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let pictures = dir.join("Resources/pictures");
    std::fs::create_dir_all(&pictures).unwrap();
    std::fs::create_dir_all(dir.join("Samples")).unwrap();
    let instrument = dir.join("Patch.nki");
    std::fs::write(&instrument, []).unwrap();
    for (name, size, whole) in [
        ("strip.png", LIMIT + 1, true),
        ("oversized.png", (48 << 20) + 1, false),
        ("control.txt", LIMIT + 1, false),
    ] {
        let loose = File::create(pictures.join(name)).unwrap();
        loose.set_len(size).unwrap();
        let packed = make_plain_nkr_nested(&["Resources", "pictures", name], b"packed");
        std::fs::write(dir.join(format!("Samples/{name}.nkr")), packed).unwrap();
        let mut res = Resources::open(&instrument);
        let path = format!("pictures/{name}");
        // The start comes from the same file as the whole.
        let start: &[u8] = if whole { &[0; 4] } else { b"pack" };
        assert_eq!(res.read_prefix(&path, 4).as_deref(), Some(start), "{name}");
        let bytes = res.read_checked(&path).unwrap().unwrap();
        if whole {
            assert_eq!(bytes.len() as u64, size, "{name}");
        } else {
            assert!(bytes == b"packed", "{name}: {} bytes", bytes.len());
        }
    }
    std::fs::remove_dir_all(dir).unwrap();
}

/// A preset from another computer names its container by a path that is not
/// here, and maybe by its index file: the container of that name still leads.
#[cfg(test)]
#[test]
fn a_container_named_by_a_foreign_index_path_leads_the_others() {
    let dir = std::env::temp_dir().join(format!("kontra-foreign-nkc-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("Instruments")).unwrap();
    std::fs::create_dir_all(dir.join("Samples")).unwrap();
    for (name, bytes) in [("Another", b"another"), ("Pack", b"the one")] {
        let nkr = make_plain_nkr_nested(&["Resources", "pictures", "Dial.png"], bytes);
        std::fs::write(dir.join(format!("Samples/{name}.nkr")), nkr).unwrap();
    }
    let preset = dir.join("Instruments/Patch.nki");
    for named in ["F:\\Lib\\Pack.nkr", "F:\\Lib\\Pack.NKC"] {
        let mut res = Resources::open_preferring(&preset, Some(named));
        let dial = res.read("pictures/Dial.png");
        assert_eq!(dial.as_deref(), Some(&b"the one"[..]), "{named}");
    }
    std::fs::remove_dir_all(dir).unwrap();
}

#[cfg(test)]
#[test]
fn preferred_nkr_is_selected_ahead_of_alphabetically_earlier_nkr() {
    let dir = std::env::temp_dir().join(format!("kontra-preferred-nkr-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("Instruments")).unwrap();
    std::fs::create_dir_all(dir.join("Samples")).unwrap();
    let inst = dir.join("Instruments/Patch.nki");
    std::fs::write(&inst, b"").unwrap();

    std::fs::write(
        dir.join("Samples/Alpha.nkr"),
        make_plain_nkr_nested(&["Resources", "scripts", "main.txt"], b"FROM_ALPHA"),
    )
    .unwrap();
    std::fs::write(
        dir.join("Samples/Zeta.nkr"),
        make_plain_nkr_nested(&["Resources", "scripts", "main.txt"], b"FROM_ZETA"),
    )
    .unwrap();

    let mut default_res = Resources::open(&inst);
    assert!(
        default_res.unreadable.is_empty(),
        "{:?}",
        default_res.unreadable
    );
    assert_eq!(
        default_res.read("scripts/main.txt").as_deref(),
        Some(&b"FROM_ALPHA"[..])
    );

    let mut preferred_rel = Resources::open_preferring(&inst, Some("../Samples/Zeta.nkr"));
    assert_eq!(
        preferred_rel.read("scripts/main.txt").as_deref(),
        Some(&b"FROM_ZETA"[..])
    );

    let mut preferred_foreign =
        Resources::open_preferring(&inst, Some(r"C:\Foreign\Samples\Zeta.nkr"));
    assert_eq!(
        preferred_foreign.read("scripts/main.txt").as_deref(),
        Some(&b"FROM_ZETA"[..])
    );

    std::fs::remove_dir_all(&dir).unwrap();
}

#[cfg(test)]
#[test]
fn locate_resolves_source_nkr_members_directly() {
    let dir = std::env::temp_dir().join(format!("kontra-locate-nkr-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("Instruments")).unwrap();
    std::fs::create_dir_all(dir.join("Samples")).unwrap();
    let inst = dir.join("Instruments/Patch.nki");
    std::fs::write(&inst, b"").unwrap();

    let ir_payload = b"RIFF\x04\x00\x00\x00WAVE";
    let nkr_path = dir.join("Samples/Pack.nkr");
    std::fs::write(
        &nkr_path,
        make_plain_nkr_nested(
            &["Resources", "ir_samples", "Halls", "Large.wav"],
            ir_payload,
        ),
    )
    .unwrap();

    let mut res = Resources::open(&inst);
    let loc = res
        .locate("ir_samples/Halls/Large.wav")
        .expect("Source::Nkr must locate archive member");
    assert_eq!(
        loc.file.canonicalize().unwrap(),
        nkr_path.canonicalize().unwrap()
    );
    assert!(loc.offset > 0);
    assert_eq!(loc.size, Some(ir_payload.len() as u64));
    assert!(loc.keystream.is_none());

    let mut f = File::open(&loc.file).unwrap();
    f.seek(SeekFrom::Start(loc.offset)).unwrap();
    let mut got = vec![0u8; loc.size.unwrap() as usize];
    f.read_exact(&mut got).unwrap();
    assert_eq!(got, ir_payload);

    std::fs::remove_dir_all(&dir).unwrap();
}

#[cfg(test)]
#[test]
fn loose_resources_folder_outranks_nkr_archive_even_when_preferred() {
    let dir = std::env::temp_dir().join(format!("kontra-loose-beats-nkr-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("Instruments")).unwrap();
    std::fs::create_dir_all(dir.join("Resources/scripts")).unwrap();
    let inst = dir.join("Instruments/Patch.nki");
    std::fs::write(&inst, b"").unwrap();
    std::fs::write(
        dir.join("Resources/scripts/main.txt"),
        b"FROM_LOOSE_RESOURCES",
    )
    .unwrap();
    std::fs::write(
        dir.join("Library.nkr"),
        make_plain_nkr_nested(&["Resources", "scripts", "main.txt"], b"FROM_NKR_ARCHIVE"),
    )
    .unwrap();

    // Even when `preferred` explicitly names `Library.nkr`, loose `Resources/` wins.
    let mut res = Resources::open_preferring(&inst, Some("Library.nkr"));
    assert_eq!(
        res.read("scripts/main.txt").as_deref(),
        Some(&b"FROM_LOOSE_RESOURCES"[..])
    );

    // Same for foreign-path preferred filename promotion.
    let mut res_foreign = Resources::open_preferring(&inst, Some(r"C:\Studio\Pack\Library.nkr"));
    assert_eq!(
        res_foreign.read("scripts/main.txt").as_deref(),
        Some(&b"FROM_LOOSE_RESOURCES"[..])
    );

    std::fs::remove_dir_all(&dir).unwrap();
}

#[cfg(test)]
#[test]
fn documents_fallback_resolves_pictures_after_library_sources() {
    let base = std::env::temp_dir().join(format!("kontra-docs-fallback-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    let lib = base.join("MyLib");
    let docs_pics = base.join("Kontakt8Pics");
    std::fs::create_dir_all(lib.join("Instruments")).unwrap();
    std::fs::create_dir_all(lib.join("Resources/pictures")).unwrap();
    std::fs::create_dir_all(&docs_pics).unwrap();
    let inst = lib.join("Instruments/Patch.nki");
    std::fs::write(&inst, b"").unwrap();
    std::fs::write(lib.join("Resources/pictures/local.png"), b"LOCAL_PIC").unwrap();
    std::fs::write(docs_pics.join("local.png"), b"FALLBACK_SHADOWED").unwrap();
    std::fs::write(docs_pics.join("shared_skin.png"), b"FROM_DOCS_FALLBACK").unwrap();

    let mut res = Resources::open_sharing_with_fallbacks(
        &inst,
        None,
        &mut |_| None,
        std::slice::from_ref(&docs_pics),
    );
    assert_eq!(
        res.read("pictures/local.png").as_deref(),
        Some(&b"LOCAL_PIC"[..]),
        "library loose Resources/ must win over Documents fallback"
    );
    assert_eq!(
        res.read("pictures/shared_skin.png").as_deref(),
        Some(&b"FROM_DOCS_FALLBACK"[..]),
        "Documents/Factory fallback must resolve missing pictures"
    );

    let _ = std::fs::remove_dir_all(&base);
}

#[cfg(test)]
fn make_minimal_png(w: u32, h: u32) -> Vec<u8> {
    fn chunk(tag: &[u8; 4], data: &[u8]) -> Vec<u8> {
        let mut out = Vec::with_capacity(12 + data.len());
        out.extend_from_slice(&(data.len() as u32).to_be_bytes());
        out.extend_from_slice(tag);
        out.extend_from_slice(data);
        out.extend_from_slice(&0u32.to_be_bytes());
        out
    }
    let mut ihdr = Vec::with_capacity(13);
    ihdr.extend_from_slice(&w.to_be_bytes());
    ihdr.extend_from_slice(&h.to_be_bytes());
    ihdr.extend_from_slice(&[8, 6, 0, 0, 0]);
    let mut png = PNG_SIG.to_vec();
    png.extend(chunk(b"IHDR", &ihdr));
    png.extend(chunk(
        b"IDAT",
        &[0x78, 0x9c, 0x63, 0x00, 0x00, 0x00, 0x02, 0x00, 0x01],
    ));
    png.extend(chunk(b"IEND", &[]));
    png
}

#[cfg(test)]
#[test]
fn cover_fallback_resolves_paresources_vb_artwork_and_raw_v1_nicnt_embedded_png() {
    let base = std::env::temp_dir().join(format!("kontra-cover-fallback-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);

    // 1. PAResources/image/<lib>/VB_artwork.png resolved via MST_artwork.png cover probe.
    let pa_lib = base.join("StudioDrummer");
    std::fs::create_dir_all(pa_lib.join("Instruments")).unwrap();
    std::fs::create_dir_all(pa_lib.join("PAResources/image/Studio Drummer")).unwrap();
    let inst = pa_lib.join("Instruments/Kit.nki");
    std::fs::write(&inst, b"").unwrap();
    let vb_png = make_minimal_png(134, 66);
    std::fs::write(
        pa_lib.join("PAResources/image/Studio Drummer/VB_artwork.png"),
        &vb_png,
    )
    .unwrap();
    let mut res_pa = Resources::open_sharing_with_fallbacks(&inst, None, &mut |_| None, &[]);
    assert_eq!(res_pa.read("MST_artwork.png"), Some(vb_png));

    // 2. Legacy v1.0 .nicnt with no `NI FC MTD` table but embedded raw PNGs (tiny icon + cover).
    let raw_lib = base.join("PhoenixLib");
    std::fs::create_dir_all(raw_lib.join("Instruments")).unwrap();
    let nicnt_path = raw_lib.join("Phoenix.nicnt");
    let tiny_icon = make_minimal_png(16, 16);
    let cover_png = make_minimal_png(240, 96);
    let mut raw_blob = b"/\\ NI FC TOC  /\\legacy-header\0".to_vec();
    raw_blob.extend_from_slice(&tiny_icon);
    raw_blob.extend_from_slice(b"<ProductHints><Name>Phoenix</Name></ProductHints>");
    raw_blob.extend_from_slice(&cover_png);
    raw_blob.extend_from_slice(b"trailing-footer");
    std::fs::write(&nicnt_path, &raw_blob).unwrap();

    // Append a trailing corrupt PNG header with overflowing chunk length (0xFFFF_FFF8):
    // `extract_embedded_png` must break safely and preserve `best` (`cover_png`).
    let mut corrupt_tail_blob = raw_blob.clone();
    corrupt_tail_blob.extend_from_slice(&[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A]);
    corrupt_tail_blob.extend_from_slice(&0xFFFF_FFF8u32.to_be_bytes());
    corrupt_tail_blob.extend_from_slice(b"IHDR");
    corrupt_tail_blob.extend_from_slice(&[0u8; 16]);
    assert_eq!(
        extract_embedded_png(&corrupt_tail_blob),
        Some(cover_png.clone()),
        "corrupt trailing PNG chunk overflow must not discard earlier valid cover PNG"
    );

    assert_eq!(extract_embedded_png(&raw_blob), Some(cover_png.clone()));
    let mut res_nicnt =
        Resources::open_sharing_with_fallbacks(&nicnt_path, None, &mut |_| None, &[]);
    assert_eq!(res_nicnt.read("MST_artwork.png"), Some(cover_png));

    let _ = std::fs::remove_dir_all(&base);
}

#[test]
fn resources_under_matches_both_resources_prefixed_and_leading_folder() {
    let base = std::env::temp_dir().join(format!("kontra-resources-under-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    std::fs::create_dir_all(&base).unwrap();

    // Build an .nkr containing one "Resources/native_ui/a.nui" and one leading "native_ui/b.nui".
    let names = ["Resources/native_ui/a.nui", "native_ui/b.nui"];
    let payload = b"NUI";
    // Root dir: 2 files directly named with paths via subdirs.
    // Simpler: use nested directory records for "Resources" -> "native_ui" -> "a.nui"
    // and root -> "native_ui" -> "b.nui".
    fn utf16_bytes(s: &str) -> Vec<u8> {
        s.encode_utf16().flat_map(u16::to_le_bytes).collect()
    }
    fn dir_header(count: u32) -> Vec<u8> {
        let mut h = Vec::with_capacity(22);
        h.extend_from_slice(&0x5e70_ac54u32.to_le_bytes());
        h.extend_from_slice(&0x0110u16.to_le_bytes());
        h.extend_from_slice(&0u32.to_le_bytes());
        h.extend_from_slice(&0u32.to_le_bytes());
        h.extend_from_slice(&count.to_le_bytes());
        h.extend_from_slice(&0u32.to_le_bytes());
        h
    }
    fn dirent(name: &str, target: u32, kind: u16) -> Vec<u8> {
        let nb = utf16_bytes(name);
        let mut e = Vec::new();
        e.extend_from_slice(&((8 + nb.len()) as u16).to_le_bytes());
        e.extend_from_slice(&target.to_le_bytes());
        e.extend_from_slice(&kind.to_le_bytes());
        e.extend_from_slice(&nb);
        e
    }
    fn member_hdr(len: u64) -> Vec<u8> {
        let mut h = Vec::with_capacity(27);
        h.extend_from_slice(&0x4916_e63cu32.to_le_bytes());
        h.extend_from_slice(&0x0110u16.to_le_bytes());
        h.extend_from_slice(&0u32.to_le_bytes());
        h.extend_from_slice(&0xffu32.to_le_bytes());
        h.extend_from_slice(&[0u8; 5]);
        h.extend_from_slice(&len.to_le_bytes());
        h
    }

    let _ = names;
    let e_res_len = dirent("Resources", 0, 1).len();
    let e_nui_len = dirent("native_ui", 0, 1).len();
    let e_a_len = dirent("a.nui", 0, 2).len();
    let e_b_len = dirent("b.nui", 0, 2).len();

    let dir_res_off = 22 + e_res_len + e_nui_len;
    let dir_res_nui_off = dir_res_off + 22 + e_nui_len;
    let dir_lead_nui_off = dir_res_nui_off + 22 + e_a_len;
    let mem_a_off = dir_lead_nui_off + 22 + e_b_len;
    let mem_b_off = mem_a_off + 27 + payload.len();

    let mut nkr = Vec::new();
    // Root
    nkr.extend_from_slice(&dir_header(2));
    nkr.extend_from_slice(&dirent("Resources", dir_res_off as u32, 1));
    nkr.extend_from_slice(&dirent("native_ui", dir_lead_nui_off as u32, 1));
    assert_eq!(nkr.len(), dir_res_off);
    // Resources
    nkr.extend_from_slice(&dir_header(1));
    nkr.extend_from_slice(&dirent("native_ui", dir_res_nui_off as u32, 1));
    assert_eq!(nkr.len(), dir_res_nui_off);
    // Resources/native_ui
    nkr.extend_from_slice(&dir_header(1));
    nkr.extend_from_slice(&dirent("a.nui", (mem_a_off as u32) ^ 0x1f4e_0c8d, 2));
    assert_eq!(nkr.len(), dir_lead_nui_off);
    // native_ui
    nkr.extend_from_slice(&dir_header(1));
    nkr.extend_from_slice(&dirent("b.nui", (mem_b_off as u32) ^ 0x1f4e_0c8d, 2));
    assert_eq!(nkr.len(), mem_a_off);
    // Members
    nkr.extend_from_slice(&member_hdr(payload.len() as u64));
    nkr.extend_from_slice(payload);
    assert_eq!(nkr.len(), mem_b_off);
    nkr.extend_from_slice(&member_hdr(payload.len() as u64));
    nkr.extend_from_slice(payload);

    std::fs::write(base.join("Lib.nkr"), &nkr).unwrap();
    let nki = base.join("Patch.nki");
    std::fs::write(&nki, b"").unwrap();

    let res = Resources::open_sharing_with_fallbacks(&nki, None, &mut |_| None, &[]);
    let under = res.under("native_ui");
    assert!(under.iter().any(|p| p == "a.nui"), "got {under:?}");
    assert!(under.iter().any(|p| p == "b.nui"), "got {under:?}");

    let _ = std::fs::remove_dir_all(&base);
}

#[test]
fn wallpaper_resolves_k4_relative_and_mixed_case_paths() {
    let base = std::env::temp_dir().join(format!(
        "kontra_k4_wallpaper_test_{}_{:?}",
        std::process::id(),
        std::thread::current().id()
    ));
    let _ = std::fs::remove_dir_all(&base);
    let inst_dir = base.join("Instruments");
    let gfx_dir = base.join("graphics");
    std::fs::create_dir_all(&inst_dir).unwrap();
    std::fs::create_dir_all(&gfx_dir).unwrap();

    let payload_tga = b"FAKE_TGA_WALLPAPER";
    let payload_png = b"FAKE_PNG_WALLPAPER";
    std::fs::write(base.join("alicia_skin.tga"), payload_tga).unwrap();
    std::fs::write(gfx_dir.join("panel_bg.png"), payload_png).unwrap();
    let nki = inst_dir.join("Alicia's Keys.nki");
    std::fs::write(&nki, b"").unwrap();

    let mut res = Resources::open_sharing_with_fallbacks(&nki, None, &mut |_| None, &[]);
    // Relative K4 parent path with mismatched uppercase filename on Linux
    assert_eq!(
        res.read("pictures/../ALICIA_SKIN.TGA").as_deref(),
        Some(payload_tga.as_slice())
    );
    // Relative intermediate folder with mismatched case
    assert_eq!(
        res.read("pictures/../Graphics/Panel_Bg.PNG").as_deref(),
        Some(payload_png.as_slice())
    );
    // Moved preset with deeper relative path still finds ancestor wallpaper case-insensitively
    assert_eq!(
        res.read("pictures/../../../ALICIA_SKIN.TGA").as_deref(),
        Some(payload_tga.as_slice())
    );
    // Bare resource-relative name does not escape Resources/
    assert_eq!(res.read("pictures/alicia_skin.tga"), None);

    let _ = std::fs::remove_dir_all(&base);
}

#[test]
fn drive_root_is_never_treated_as_library_root() {
    let fs_root = Path::new(std::path::MAIN_SEPARATOR_STR);
    assert!(is_drive_root(fs_root));
    assert!(!is_drive_root(&fs_root.join("kontra_not_a_root")));
    // Even if a top-level `Samples` or `Resources` folder existed at the
    // filesystem root, an instrument inside a direct child folder must never
    // resolve the drive root as its Kontakt library root.
    let preset = fs_root
        .join("kontra_nonexistent_library_1644")
        .join("Patch.nki");
    assert_ne!(find_root(&preset).as_deref(), Some(fs_root));
    assert_ne!(known_root(&preset).as_deref(), Some(fs_root));
}
