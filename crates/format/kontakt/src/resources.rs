//! A library's resource files (`Resources/…`): loose folders, `.nkr` archives
//! and `.nicnt` containers in the library root and the folders just under it
//! (Shreddage keeps its archive in `Samples/`).

use std::collections::HashMap;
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

enum Source {
    Loose(PathBuf),
    Nkr(File, Archive, PathBuf),
    Nicnt(File, NIFileContainer, PathBuf),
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
                        let index = Archive::read_index(&mut f).map_err(|e| e.to_string())?;
                        Ok((f, index))
                    });
                    read.map_err(|e| unreadable.push(format!("{}: {e}", p.display())))
                        .ok()
                })
                .map(|(f, index)| Source::Nkr(f, index, p.to_path_buf()))
        };

        // 1. Resolve the instrument's explicit `resource_container_filename`.
        //    Loose `Resources/` directories ALWAYS take precedence over `.nkr`
        //    archives in Kontakt, so preferred directories lead `loose_sources`
        //    and preferred `.nkr` archives lead `archive_sources`.
        let preferred_name = preferred
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(|raw| {
                let norm = kontra_format::paths::normalize_separators(raw);
                if let Some(resolved) = resolve_preferred_container(&path, &root_canon, &norm) {
                    let canon = resolved.canonicalize().unwrap_or_else(|_| resolved.clone());
                    if seen.insert(canon.clone()) {
                        if canon.is_dir() {
                            loose_sources.push(Source::Loose(canon));
                        } else if canon
                            .extension()
                            .is_some_and(|e| e.eq_ignore_ascii_case("nkr"))
                        {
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
                if named(&p, "Resources") && p.is_dir() {
                    if seen.insert(canon) {
                        loose_sources.push(Source::Loose(p));
                    }
                } else if ext.as_deref() == Some("nkr") {
                    if seen.insert(canon) {
                        archive_sources.extend(open_nkr(&p, shared, &mut unreadable));
                    }
                } else if ext.as_deref() == Some("nicnt") && seen.insert(canon) {
                    archive_sources.extend(nicnt_table(&p));
                }
            }
        }

        // If `preferred` wasn't directly resolved by relative path (e.g. stored
        // with a foreign OS prefix), promote the matching `.nkr` ahead of other
        // archives, while keeping loose `Resources/` folders first overall.
        if let Some(want_name) = preferred_name
            && !want_name.is_empty()
            && let Some(pos) = archive_sources.iter().position(|s| match s {
                Source::Nkr(_, _, p) => p
                    .file_name()
                    .is_some_and(|n| n.to_string_lossy().eq_ignore_ascii_case(&want_name)),
                _ => false,
            })
            && pos > 0
        {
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
            Source::Loose(p) | Source::Nkr(_, _, p) | Source::Nicnt(_, _, p) => p,
        };
        path.parent().map(Path::to_path_buf)
    }

    /// `Resources/<name>` (`data/x.nka`), matched without case; `None` if absent.
    pub fn read(&mut self, name: &str) -> Option<Vec<u8>> {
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
                    let file = loose_path(dir, &normalized).and_then(|path| File::open(path).ok());
                    file.and_then(|f| {
                        let mut bytes = Vec::new();
                        f.take(LIMIT).read_to_end(&mut bytes).ok()?;
                        Some(bytes)
                    })
                }
                Source::Nicnt(file, table, _) => table
                    .items
                    .iter()
                    .find(|item| matches(&item.filename))
                    .and_then(|item| table.read_item(&mut *file, item, LIMIT).ok()),
                Source::Nkr(file, archive, _) => {
                    let Some(entry) = archive.members().find(|e| matches(&e.name)).cloned() else {
                        continue;
                    };
                    if entry.size > LIMIT {
                        continue;
                    }
                    if entry.encoded && !self.keyed {
                        self.keyed = true;
                        self.key = crate::access::library_key(&self.instrument).ok();
                    }
                    let found = archive
                        .read_entry_with_key(&mut *file, &entry.name, self.key.as_deref())
                        .ok();
                    // An encrypted archive need not flag its members
                    // (Afflatus, Dolce): a failed read fetches the key once.
                    if found.is_none() && !self.keyed {
                        self.keyed = true;
                        self.key = crate::access::library_key(&self.instrument).ok();
                        archive
                            .read_entry_with_key(&mut *file, &entry.name, self.key.as_deref())
                            .ok()
                    } else {
                        found
                    }
                }
            };
            if found.is_some() {
                return found;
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
                Source::Nkr(file, archive, path) => {
                    let Some(member_name) = archive
                        .members()
                        .find(|entry| matches(&entry.name))
                        .map(|entry| entry.name.clone())
                    else {
                        continue;
                    };
                    let Ok(Some(entry)) = archive.member(&mut *file, &member_name) else {
                        continue;
                    };
                    if !entry.valid {
                        continue;
                    }
                    let keystream = match (entry.encoded, entry.key_index) {
                        (false, _) | (true, 0xff) => None,
                        (true, 0x100) => {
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
                        (true, _) => continue,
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

    /// The files anywhere under `Resources/<folder>/` of every source, by
    /// their path from it (`a/b.nui`).
    pub(crate) fn under(&self, folder: &str) -> Vec<String> {
        let folder_norm = kontra_format::paths::normalize_separators(folder);
        let folder_trimmed = folder_norm.trim_matches('/');
        let want = format!("resources/{}/", folder_trimmed.to_ascii_lowercase());
        let inside = |stored: &str| {
            let stored = stored.replace(['|', '\\'], "/");
            let at = stored.to_ascii_lowercase().find(&want)? + want.len();
            let name = stored.get(at..)?;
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
                Source::Nicnt(_, table, _) => table
                    .items
                    .iter()
                    .filter_map(|i| inside(&i.filename))
                    .collect(),
                Source::Nkr(_, archive, _) => {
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
                Source::Loose(_) => {}
                Source::Nicnt(_, table, _) => {
                    names.extend(table.items.iter().map(|i| i.filename.clone()))
                }
                Source::Nkr(_, archive, _) => {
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
            Source::Nkr(file, index, path) => Some((path.as_path(), file, index)),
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

/// A library root supported by one unambiguous NICNT ancestor.
pub(crate) fn known_root(path: &Path) -> Option<PathBuf> {
    let mut root = None;
    for dir in path.ancestors().skip(1).take(DEPTH) {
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

fn find_root(path: &Path) -> Option<PathBuf> {
    let ancestors: Vec<&Path> = path.ancestors().skip(1).take(DEPTH).collect();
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
        let has_resources = children.iter().any(|p| p.is_dir() && named(p, "Resources"));
        if has_instruments && has_samples && has_resources {
            return Some(dir.to_path_buf());
        }
    }
    // 2. Prefer structural markers anywhere among the ancestors. Only fall
    //    back to an archive or cache marker when no such structure exists.
    let mut archive_root = None;
    for dir in ancestors {
        let children = entries(dir);
        let has_core = children
            .iter()
            .any(|p| p.is_dir() && (named(p, "Samples") || named(p, "Resources")));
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
        if has_core || (has_instruments && has_named_samples) {
            return Some(dir.to_path_buf());
        }
        if archive_root.is_none()
            && children.iter().any(|p| {
                p.is_file()
                    && p.extension().is_some_and(|e| {
                        ["nkr", "nkx", "nkc"]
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
