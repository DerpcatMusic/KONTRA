//! A UFS bank opened for reading plus a disk-backed library adapter for standalone `.uvip` files.

use std::cell::RefCell;
use std::collections::{HashMap, VecDeque};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, LazyLock, Mutex, OnceLock, PoisonError, Weak};

use anyhow::{Context, Result};
use kontra_format::header::AudioHeader;
use kontra_format::io::{ReadAt, TransformedReader};
pub(crate) use kontra_format::paths::normalize_virtual_path as normalize;
use kontra_format::paths::{
    DirCache, normalize_separators, normalize_virtual_path, resolve_case_insensitive_bounded,
};
use kontra_format::{ProtectionStatus, ProtectionSystem};
use kontra_ir as ir;
use uvi_file::access::Namespaces;
use uvi_file::ufs::{
    Directory, Member, NeedsMetadataNamespace, OverlayCacheStamp, OverlayDirectory, OverlayUfs,
    Protection, Ufs,
};
#[cfg(test)]
use uvi_file::ufs::{STILL, picture_rank};

use crate::Error;
use crate::program::{Library, Sampled};

const BLOCK: u32 = 512;
const AUDIO_EXTS: &[&str] = &["wav", "flac", "aif", "aiff", "ogg"];
const PROGRAM_EXTS: &[&str] = &["uvip", "m5p", "uvim"];

pub(crate) fn is_program_path(path: &str) -> bool {
    path.rsplit_once('.')
        .is_some_and(|(_, ext)| PROGRAM_EXTS.iter().any(|p| ext.eq_ignore_ascii_case(p)))
}

fn is_audio(path: &str) -> bool {
    path.rsplit_once('.')
        .is_some_and(|(_, ext)| AUDIO_EXTS.iter().any(|a| ext.eq_ignore_ascii_case(a)))
}

fn open_directory(path: &Path, ufs: &OverlayUfs) -> std::result::Result<OverlayDirectory, Error> {
    ufs.open_directory(&Namespaces::native().metadata, is_audio)
        .map_err(|e| classify_directory_error(path, e))
}

fn split_ref(reference: &str) -> Option<(bool, String)> {
    let normalized = normalize_separators(reference);
    let (rooted, cleaned) = match normalized
        .strip_prefix("$/")
        .or_else(|| normalized.strip_prefix('$'))
    {
        Some(rest) => (true, rest.trim_start_matches('/')),
        None => (
            normalized.starts_with('/'),
            normalized.trim_start_matches('/'),
        ),
    };
    (!cleaned.is_empty()).then(|| (rooted, cleaned.to_owned()))
}

fn build_sampled(
    name: String,
    file: PathBuf,
    offset: u64,
    len: Option<u64>,
    keystream: Option<ir::Keystream>,
    hdr: AudioHeader,
) -> std::result::Result<Sampled, &'static str> {
    let channels = u8::try_from(hdr.channels).map_err(|_| "channel count exceeds 255")?;
    if hdr.frames == 0 {
        return Err("sample has no frames");
    }
    let loops = hdr.loops.into_iter().map(|l| l.to_ir_loop(false)).collect();
    Ok(Sampled {
        sample: ir::Sample {
            name,
            file,
            offset,
            len,
            channels,
            frames: hdr.frames,
            rate: hdr.sample_rate,
            keystream,
            raw: None,
        },
        loops,
    })
}

struct UfsMemberReader<'a> {
    ufs: &'a Ufs,
    offset: u64,
    size: u64,
}

impl ReadAt for UfsMemberReader<'_> {
    fn read_at(&self, offset: u64, buf: &mut [u8]) -> io::Result<usize> {
        if offset >= self.size || buf.is_empty() {
            return Ok(0);
        }
        let avail = self.size.saturating_sub(offset);
        let take = usize::try_from(avail).map_or(buf.len(), |n| n.min(buf.len()));
        let abs = self
            .offset
            .checked_add(offset)
            .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "UFS offset overflow"))?;
        let Some(dst) = buf.get_mut(..take) else {
            return Ok(0);
        };
        self.ufs
            .read_exact_at(abs, dst)
            .map_err(|e| io::Error::other(format!("{e:#}")))?;
        Ok(take)
    }
}

type BankCacheKey = OverlayCacheStamp;

const BANK_RECENT: usize = 4;

#[derive(Default)]
struct BankCache {
    weak: HashMap<BankCacheKey, Weak<Bank>>,
    recent: VecDeque<(BankCacheKey, Arc<Bank>)>,
}

static BANK_CACHE: LazyLock<Mutex<BankCache>> = LazyLock::new(Mutex::default);
static BANK_OPENS: AtomicUsize = AtomicUsize::new(0);

/// Number of real UFS bank opens (`Ufs::open` + directory decode) executed in this process.
#[must_use]
pub fn bank_open_count() -> usize {
    BANK_OPENS.load(Ordering::Relaxed)
}

fn bank_cache_key(path: &Path) -> Option<BankCacheKey> {
    OverlayUfs::cache_stamp(path)
}

fn dir_with_hint(dir: &Directory, hint: Option<&Member>) -> Directory {
    match hint {
        Some(m) => Directory {
            files: std::iter::once(m.clone())
                .chain(dir.files.iter().filter(|f| f.offset != 0).cloned())
                .collect(),
            directories: Vec::new(),
            records: Vec::new(),
            warnings: Vec::new(),
            metadata_key: dir.metadata_key,
        },
        None => dir.clone(),
    }
}

fn recover_base_key(path: &Path, ufs: &Ufs, dir: &Directory) -> std::result::Result<u64, Error> {
    let id = crate::keys::file_id(path)
        .map_err(|e| Error::new(path, "bank cache metadata", format!("{e:#}")))?;
    match crate::keys::content_key(path, ufs, dir, id) {
        Ok(key) => Ok(key),
        Err(e) if e.is::<io::Error>() => Err(Error::new(path, "bank", format!("{e:#}"))),
        Err(e) => Err(Error::protected(
            path,
            "bank",
            ProtectionStatus::protected(
                ProtectionSystem::PaceIlok,
                format!("UFS bank content is protected ({e:#})"),
            ),
        )),
    }
}

fn recover_patch_key(
    bank_path: &Path,
    p_ufs: &Ufs,
    p_dir: &Directory,
    base_key: Option<u64>,
) -> std::result::Result<u64, Error> {
    crate::keys::file_id(p_ufs.path())
        .and_then(|id| crate::keys::content_key(p_ufs.path(), p_ufs, p_dir, id))
        .ok()
        .or_else(|| base_key.filter(|&k| uvi_file::access::verify_content_key(p_ufs, p_dir, k)))
        .ok_or_else(|| {
            Error::protected(
                bank_path,
                "bank",
                ProtectionStatus::protected(
                    ProtectionSystem::PaceIlok,
                    "UFS patch content is protected",
                ),
            )
        })
}

pub(crate) struct Bank {
    ufs: OverlayUfs,
    directory: OverlayDirectory,
    content_key: OnceLock<Option<u64>>,
    patch_content_key: OnceLock<Option<u64>>,
}

impl Bank {
    /// Opens `path` using the process-wide `(path, mtime, len, patch_stamp)` cache
    /// so consecutive `load`, `Resources::open`, `RuntimeLibrary::open`, and
    /// `cover` calls decrypt the UFS directory only once.
    pub(crate) fn open_cached(path: &Path) -> std::result::Result<Arc<Self>, Error> {
        let key = bank_cache_key(path);
        if let Some(ref k) = key {
            let mut cache = BANK_CACHE.lock().unwrap_or_else(PoisonError::into_inner);
            if let Some(hit) = cache.weak.get(k).and_then(Weak::upgrade) {
                return Ok(hit);
            }
            cache.weak.retain(|_, v| v.strong_count() > 0);
        }
        let opened = Arc::new(Self::open(path)?);
        if let Some(k) = key {
            let mut cache = BANK_CACHE.lock().unwrap_or_else(PoisonError::into_inner);
            if let Some(hit) = cache.weak.get(&k).and_then(Weak::upgrade) {
                return Ok(hit);
            }
            cache.weak.insert(k.clone(), Arc::downgrade(&opened));
            cache.recent.retain(|(existing, _)| existing != &k);
            if cache.recent.len() >= BANK_RECENT {
                cache.recent.pop_front();
            }
            cache.recent.push_back((k, Arc::clone(&opened)));
        }
        Ok(opened)
    }

    pub(crate) fn open(path: &Path) -> std::result::Result<Self, Error> {
        BANK_OPENS.fetch_add(1, Ordering::Relaxed);
        let ufs = OverlayUfs::open(path).map_err(|e| classify_directory_error(path, e))?;
        let directory = open_directory(path, &ufs)?;
        if let Some(mode) = directory.unknown_mode() {
            return Err(Error::protected(
                path,
                "bank",
                ProtectionStatus::protected(
                    ProtectionSystem::PaceIlok,
                    format!(
                        "PACE/iLok hardware or cloud license required (UFS protection mode {mode} is iLok-bound)"
                    ),
                ),
            ));
        }
        let content_key = OnceLock::new();
        if directory.base_has_content_mode() {
            let k = recover_base_key(path, ufs.base(), &directory.base_directory)?;
            let _ = content_key.set(Some(k));
        }
        let patch_content_key = OnceLock::new();
        if directory.patch_has_content_mode()
            && let (Some(p_ufs), Some(p_dir)) = (ufs.patch(), directory.patch_directory.as_ref())
        {
            let pk = recover_patch_key(path, p_ufs, p_dir, content_key.get().copied().flatten())?;
            let _ = patch_content_key.set(Some(pk));
        }
        Ok(Self {
            ufs,
            directory,
            content_key,
            patch_content_key,
        })
    }

    pub(crate) fn inspect_protection(path: &Path) -> std::result::Result<ProtectionStatus, Error> {
        let ufs = match OverlayUfs::open(path).map_err(|e| classify_directory_error(path, e)) {
            Ok(u) => u,
            Err(err) if err.protection.is_protected() => return Ok(err.protection),
            Err(err) => return Err(err),
        };
        match open_directory(path, &ufs) {
            Ok(dir) => Ok(overlay_protection(path, &ufs, &dir)),
            Err(err) if err.protection.is_protected() => Ok(err.protection),
            Err(err) => Err(err),
        }
    }

    pub(crate) fn program_text(&self, member: &str) -> Result<(String, String)> {
        let found = if member.is_empty() {
            self.programs().into_iter().next()
        } else {
            self.lookup(member)
        };
        let idx = found.context("no such program in this bank")?;
        let member = self.directory.files.get(idx).context("member index")?;
        let bytes = self.read(idx)?;
        let text = uvi_file::crypto::decode_program_bytes(&bytes, &Namespaces::native().program)?;
        Ok((member.path.clone().unwrap_or_default(), text))
    }

    pub(crate) fn program_paths(path: &Path) -> std::result::Result<Vec<String>, Error> {
        Ok(Self::list_programs(path, false)?.0)
    }

    pub(crate) fn has_cached_key(path: &Path) -> bool {
        crate::keys::has_cached_key(path)
            || path
                .canonicalize()
                .ok()
                .filter(|canon| canon.as_path() != path)
                .is_some_and(|canon| crate::keys::has_cached_key(&canon))
    }

    pub(crate) fn list_programs(
        path: &Path,
        inspect: bool,
    ) -> std::result::Result<(Vec<String>, ProtectionStatus), Error> {
        let ufs = OverlayUfs::open(path).map_err(|e| classify_directory_error(path, e))?;
        let dir = open_directory(path, &ufs)?;
        let protection = if inspect {
            overlay_protection(path, &ufs, &dir)
        } else {
            ProtectionStatus::Open
        };
        let mut paths: Vec<String> = dir
            .files
            .into_iter()
            .filter_map(|m| m.path.or_else(|| (!m.name.is_empty()).then_some(m.name)))
            .filter(|p| is_program_path(p))
            .collect();
        paths.sort();
        Ok((paths, protection))
    }

    /// Reads a resource (`png`, `svg`, `ttf`, `lua`, etc.) from the bank,
    /// resolving `$/` bank-root paths, relative paths against `script_dir`,
    /// suffix-matched nested folders, and unique filename fallback.
    pub(crate) fn resource_from(&self, script_dir: Option<&str>, path: &str) -> Option<Vec<u8>> {
        self.read(self.directory.resolve_resource_index(script_dir, path)?)
            .ok()
    }

    pub(crate) fn resource_prefix_from(
        &self,
        script_dir: Option<&str>,
        path: &str,
        max_bytes: usize,
    ) -> Option<Vec<u8>> {
        let index = self.directory.resolve_resource_index(script_dir, path)?;
        let (bk, pk) = self.keys_for(index);
        self.ufs
            .read_entry_prefix(&self.directory, index, bk, pk, max_bytes)
            .ok()
    }

    pub(crate) fn cover(&self) -> Option<Vec<u8>> {
        self.ufs.cover(
            &self.directory,
            self.content_key.get().copied().flatten(),
            self.patch_content_key.get().copied().flatten(),
        )
    }

    fn keys_for(&self, index: usize) -> (Option<u64>, Option<u64>) {
        if let Some(m) = self.directory.files.get(index) {
            if self.directory.is_from_patch(index) {
                if self.patch_content_key.get().is_none()
                    && let (Some(p_ufs), Some(p_dir)) =
                        (self.ufs.patch(), self.directory.patch_directory.as_ref())
                    && let Ok(res) = p_ufs.resolve_member(m)
                    && res.mode == Protection::Content
                {
                    let _ = self.patch_content_key.get_or_init(|| {
                        let hinted = dir_with_hint(p_dir, Some(&res));
                        let bk = self.content_key.get().copied().flatten().or_else(|| {
                            recover_base_key(
                                self.ufs.base().path(),
                                self.ufs.base(),
                                &self.directory.base_directory,
                            )
                            .ok()
                        });
                        recover_patch_key(self.ufs.base().path(), p_ufs, &hinted, bk).ok()
                    });
                }
            } else if self.content_key.get().is_none()
                && let Ok(res) = self.ufs.base().resolve_member(m)
                && res.mode == Protection::Content
            {
                let _ = self.content_key.get_or_init(|| {
                    let hinted = dir_with_hint(&self.directory.base_directory, Some(&res));
                    recover_base_key(self.ufs.base().path(), self.ufs.base(), &hinted).ok()
                });
            }
        }
        (
            self.content_key.get().copied().flatten(),
            self.patch_content_key.get().copied().flatten(),
        )
    }

    fn programs(&self) -> Vec<usize> {
        programs(&self.directory.files)
    }

    fn lookup(&self, path: &str) -> Option<usize> {
        self.directory.lookup(path)
    }

    fn read(&self, index: usize) -> Result<Vec<u8>> {
        let (bk, pk) = self.keys_for(index);
        self.ufs.read_entry(&self.directory, index, bk, pk)
    }

    fn resolve(&self, program_dir: &str, reference: &str) -> Option<usize> {
        self.directory
            .resolve_audio_index(program_dir, reference, AUDIO_EXTS)
    }

    fn open_sample(&self, index: usize) -> Result<Sampled> {
        let member = self.directory.files.get(index).context("member index")?;
        let (bk, pk) = self.keys_for(index);
        let (ufs, file_path, offset, size, key) =
            self.ufs.locate_entry(&self.directory, index, bk, pk)?;
        let keystream = key.map(|key| block_keystream(key, offset, BLOCK));
        let reader = TransformedReader::new(
            UfsMemberReader { ufs, offset, size },
            offset,
            keystream.as_ref(),
        );
        let hdr = kontra_format::header::probe_read_at(&reader, size)
            .context("sample format: unsupported or malformed audio header")?;
        let name = member.path.clone().unwrap_or_else(|| member.name.clone());
        build_sampled(
            name,
            file_path.to_path_buf(),
            offset,
            Some(size),
            keystream,
            hdr,
        )
        .map_err(|msg| anyhow::anyhow!("{msg}"))
    }
}

pub(crate) fn map_member_error(path: &Path, what: &'static str, err: anyhow::Error) -> Error {
    if let Some(version) = uvi_file::legacy_encryption_version(&err) {
        Error::unsupported(
            path,
            format!("UFS2 v{version} legacy encryption is not supported"),
        )
    } else {
        Error::new(path, what, format!("{err:#}"))
    }
}

fn classify_directory_error(path: &Path, err: anyhow::Error) -> Error {
    if let Some(version) = uvi_file::legacy_encryption_version(&err) {
        Error::unsupported(
            path,
            format!("UFS2 v{version} legacy encryption is not supported"),
        )
    } else if err.chain().any(|c| c.is::<NeedsMetadataNamespace>()) {
        Error::protected(
            path,
            "bank",
            ProtectionStatus::protected(
                ProtectionSystem::PaceIlok,
                "UFS directory metadata is encrypted",
            ),
        )
    } else {
        Error::new(path, "bank", format!("{err:#}"))
    }
}

fn overlay_protection(path: &Path, ufs: &OverlayUfs, dir: &OverlayDirectory) -> ProtectionStatus {
    if let Some(mode) = dir.unknown_mode() {
        return ProtectionStatus::protected(
            ProtectionSystem::PaceIlok,
            format!(
                "PACE/iLok hardware or cloud license required (UFS protection mode {mode} is iLok-bound)"
            ),
        );
    }
    if dir.base_has_content_mode() {
        let status = directory_protection(path, ufs.base(), &dir.base_directory.files);
        if status.is_protected() {
            return status;
        }
    }
    if dir.patch_has_content_mode()
        && let (Some(p_ufs), Some(p_dir)) = (ufs.patch(), dir.patch_directory.as_ref())
    {
        let status = directory_protection(p_ufs.path(), p_ufs, &p_dir.files);
        if status.is_protected() {
            let base_ok = crate::keys::file_id(path)
                .ok()
                .and_then(|id| {
                    dirs::cache_dir()
                        .map(|d| d.join("kontra").join("uvi-keys"))
                        .and_then(|d| crate::keys::load(&d, &id.0, id.1))
                })
                .is_some_and(|k| uvi_file::access::verify_content_key(p_ufs, p_dir, k));
            if !base_ok {
                return status;
            }
        }
    }
    ProtectionStatus::Open
}

fn directory_protection(path: &Path, ufs: &Ufs, files: &[Member]) -> ProtectionStatus {
    if let Some(Protection::Unknown(mode)) = files
        .iter()
        .map(|m| m.mode)
        .find(|m| matches!(m, Protection::Unknown(_)))
    {
        return ProtectionStatus::protected(
            ProtectionSystem::PaceIlok,
            format!(
                "PACE/iLok hardware or cloud license required (UFS protection mode {mode} is iLok-bound)"
            ),
        );
    }
    if !files.iter().any(|m| m.mode == Protection::Content) || Bank::has_cached_key(path) {
        return ProtectionStatus::Open;
    }
    if uvi_file::access::has_verifiable_content_in(ufs, files) {
        ProtectionStatus::Open
    } else {
        ProtectionStatus::protected(
            ProtectionSystem::PaceIlok,
            "PACE/iLok-protected UFS bank (encrypted content without verifiable header)",
        )
    }
}

impl Library for Bank {
    fn modules(&self) -> Vec<(String, Vec<u8>)> {
        self.directory
            .files
            .iter()
            .enumerate()
            .filter_map(|(i, m)| Some((m.path.clone()?, i)))
            .filter(|(path, _)| path.to_ascii_lowercase().ends_with(".lua"))
            .filter_map(|(path, i)| Some((path, self.read(i).ok()?)))
            .collect()
    }

    fn data(&self) -> Vec<(String, Option<Vec<u8>>)> {
        use crate::program::files::{FILE_LIMIT, TOTAL_LIMIT, may_be_data};
        let mut out = Vec::new();
        let mut left = TOTAL_LIMIT;
        for (i, m) in self.directory.files.iter().enumerate() {
            let size = usize::try_from(m.size).unwrap_or(usize::MAX);
            let Some(path) = m
                .path
                .as_ref()
                .filter(|p| size <= FILE_LIMIT && may_be_data(p))
            else {
                continue;
            };
            let bytes = (size <= left)
                .then(|| self.read(i).ok())
                .flatten()
                .filter(|b| b.len() <= FILE_LIMIT.min(left));
            left -= bytes.as_ref().map_or(0, Vec::len);
            out.push((path.clone(), bytes));
        }
        out
    }

    fn sample(&self, program_dir: &str, reference: &str) -> std::result::Result<Sampled, String> {
        let index = self
            .resolve(program_dir, reference)
            .ok_or_else(|| format!("{reference}: not in this bank"))?;
        self.open_sample(index)
            .map_err(|e| format!("{reference}: {e:#}"))
    }

    fn path_of(&self, program_dir: &str, reference: &str) -> Option<String> {
        self.directory
            .files
            .get(self.resolve(program_dir, reference)?)?
            .path
            .clone()
    }

    fn audio_under(&self, folder: &str) -> Vec<String> {
        let norm = normalize_virtual_path(folder).to_ascii_lowercase();
        let prefix = (!norm.is_empty()).then(|| format!("{norm}/"));
        self.directory
            .files
            .iter()
            .filter_map(|m| m.path.clone())
            .filter(|p| {
                is_audio(p)
                    && prefix
                        .as_deref()
                        .is_none_or(|pre| p.to_ascii_lowercase().starts_with(pre))
            })
            .collect()
    }

    fn processor_file(&self, program_dir: &str, path: &str) -> Option<Vec<u8>> {
        use crate::program::files::FILE_LIMIT;
        let (rooted, path) = split_ref(path)?;
        let dir = (!rooted).then_some(program_dir);
        self.resource_prefix_from(dir, &path, FILE_LIMIT + 1)
            .filter(|data| data.len() <= FILE_LIMIT)
    }

    fn text_resource(&self, program_dir: &str, reference: &str) -> Option<String> {
        let bytes =
            self.resource_from((!program_dir.is_empty()).then_some(program_dir), reference)?;
        String::from_utf8(bytes).ok()
    }
}

/// Thread-safe disk resource resolver for standalone `.uvip`/`.m5p`/`.uvim` files.
pub(crate) struct DiskResources {
    root: PathBuf,
    program_dir: PathBuf,
    dir_cache: Mutex<DirCache>,
}

impl DiskResources {
    pub(crate) fn new(uvip_path: &Path) -> Self {
        let abs = std::path::absolute(uvip_path).unwrap_or_else(|_| uvip_path.to_path_buf());
        let program_dir = abs
            .parent()
            .map_or_else(|| PathBuf::from("."), Path::to_path_buf);
        let root = find_disk_root(&program_dir);
        Self {
            root,
            program_dir,
            dir_cache: Mutex::new(DirCache::new()),
        }
    }

    pub(crate) fn resource_from(&self, script_dir: Option<&str>, path: &str) -> Option<Vec<u8>> {
        self.resource_prefix_from(script_dir, path, usize::MAX)
    }

    pub(crate) fn resource_prefix_from(
        &self,
        script_dir: Option<&str>,
        path: &str,
        max_bytes: usize,
    ) -> Option<Vec<u8>> {
        let (rooted, cleaned) = split_ref(path)?;
        let dir = script_dir
            .map(str::trim)
            .filter(|d| !d.is_empty() && *d != ".");
        let joined = if !rooted && let Some(dir) = dir {
            normalize_virtual_path(&format!("{dir}/{cleaned}"))
        } else {
            normalize_virtual_path(&cleaned)
        };
        let plain = normalize_virtual_path(&cleaned);
        let root = self.root.canonicalize().ok()?;
        let mut cache = self
            .dir_cache
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        let candidates: [(&Path, &str); 4] = if rooted {
            [
                (&self.root, joined.as_str()),
                (&self.root, plain.as_str()),
                (&self.program_dir, joined.as_str()),
                (&self.program_dir, plain.as_str()),
            ]
        } else {
            [
                (&self.program_dir, joined.as_str()),
                (&self.root, joined.as_str()),
                (&self.program_dir, plain.as_str()),
                (&self.root, plain.as_str()),
            ]
        };
        let target = candidates.iter().find_map(|(base, rel)| {
            let p = resolve_case_insensitive_bounded(base, &self.root, rel, Some(&mut cache))?;
            let canon = p.canonicalize().ok()?;
            (canon.starts_with(&root) && canon.is_file()).then_some(canon)
        })?;
        let file = std::fs::File::open(target).ok()?;
        let mut bytes = Vec::new();
        std::io::Read::read_to_end(&mut std::io::Read::take(file, max_bytes as u64), &mut bytes)
            .ok()?;
        Some(bytes)
    }
}

/// Disk-backed [`Library`] for standalone unpacked `.uvip` files.
pub(crate) struct DiskLibrary {
    root: PathBuf,
    program_dir: PathBuf,
    dir_cache: RefCell<DirCache>,
}

impl DiskLibrary {
    pub(crate) fn new(uvip_path: &Path) -> Self {
        let abs = std::path::absolute(uvip_path).unwrap_or_else(|_| uvip_path.to_path_buf());
        let program_dir = abs
            .parent()
            .map_or_else(|| PathBuf::from("."), Path::to_path_buf);
        let root = find_disk_root(&program_dir);
        Self {
            root,
            program_dir,
            dir_cache: RefCell::new(DirCache::new()),
        }
    }

    fn resolve_file(&self, reference: &str) -> Option<PathBuf> {
        let (rooted, cleaned) = split_ref(reference)?;
        let mut cache = self.dir_cache.borrow_mut();
        let root = self.root.canonicalize().ok()?;
        let candidates = if rooted {
            [
                (&self.root, cleaned.clone()),
                (&self.root, format!("Samples/{cleaned}")),
                (&self.program_dir, cleaned),
            ]
        } else {
            [
                (&self.program_dir, cleaned.clone()),
                (&self.root, cleaned.clone()),
                (&self.root, format!("Samples/{cleaned}")),
            ]
        };
        let contained_file = |path: PathBuf| {
            let target = path.canonicalize().ok()?;
            (target.starts_with(&root) && target.is_file()).then_some(target)
        };
        let mut resolve = |base: &Path, rel: &str| {
            let source = kontra_format::paths::lexical_clean(&base.join(rel));
            if source.starts_with(&self.root)
                && let Some(moved) = kontra_format::moved_with_case(&source, Some(&mut cache))
                && moved != source
                && let Ok(target) = moved.canonicalize()
                && target.is_file()
            {
                return Some(target);
            }
            resolve_case_insensitive_bounded(base, &self.root, rel, Some(&mut cache))
                .and_then(contained_file)
        };
        candidates
            .iter()
            .find_map(|(b, r)| resolve(b, r))
            .or_else(|| {
                candidates.iter().find_map(|(base, rel)| {
                    let (stem, _) = rel.rsplit_once('.')?;
                    AUDIO_EXTS
                        .iter()
                        .find_map(|ext| resolve(base, &format!("{stem}.{ext}")))
                })
            })
    }
}

fn find_disk_root(start: &Path) -> PathBuf {
    start
        .ancestors()
        .take(5)
        .find(|dir| {
            std::fs::read_dir(dir)
                .into_iter()
                .flatten()
                .flatten()
                .any(|e| {
                    e.file_name()
                        .to_string_lossy()
                        .eq_ignore_ascii_case("samples")
                })
        })
        .map_or_else(|| start.to_path_buf(), Path::to_path_buf)
}

impl Library for DiskLibrary {
    fn modules(&self) -> Vec<(String, Vec<u8>)> {
        let mut out = Vec::new();
        walk_disk(&self.root, &self.root, &mut |rel, path| {
            if rel.to_ascii_lowercase().ends_with(".lua")
                && let Ok(bytes) = std::fs::read(path)
            {
                out.push((rel, bytes));
            }
        });
        out
    }

    fn sample(&self, _program_dir: &str, reference: &str) -> std::result::Result<Sampled, String> {
        let file = self
            .resolve_file(reference)
            .ok_or_else(|| format!("{reference}: not found on disk"))?;
        let hdr =
            kontra_format::header::probe_header(&file).map_err(|e| format!("{reference}: {e}"))?;
        build_sampled(reference.to_owned(), file, 0, None, None, hdr)
            .map_err(|msg| format!("{reference}: {msg}"))
    }

    fn path_of(&self, _program_dir: &str, reference: &str) -> Option<String> {
        let file = self.resolve_file(reference)?;
        let root = self.root.canonicalize().ok()?;
        let rel = file.strip_prefix(&root).unwrap_or(&file);
        Some(rel.to_string_lossy().replace('\\', "/"))
    }

    fn audio_under(&self, folder: &str) -> Vec<String> {
        let Ok(root) = self.root.canonicalize() else {
            return Vec::new();
        };
        let mut cache = self.dir_cache.borrow_mut();
        let Some(resolved) =
            resolve_case_insensitive_bounded(&self.root, &self.root, folder, Some(&mut cache))
        else {
            return Vec::new();
        };
        let Ok(dir) = resolved.canonicalize() else {
            return Vec::new();
        };
        if !dir.starts_with(&root) || !dir.is_dir() {
            return Vec::new();
        }
        let mut out = Vec::new();
        walk_disk(&root, &dir, &mut |rel, _| {
            if is_audio(&rel) {
                out.push(rel);
            }
        });
        out
    }

    fn processor_file(&self, _program_dir: &str, path: &str) -> Option<Vec<u8>> {
        use crate::program::files::FILE_LIMIT;
        use std::io::Read;
        let file = self.resolve_file(path)?;
        match file.extension()?.to_str()?.to_ascii_lowercase().as_str() {
            "mid" | "midi" | "scl" | "arp" => (),
            _ => return None,
        }
        let mut bytes = Vec::new();
        std::fs::File::open(file)
            .ok()?
            .take(FILE_LIMIT as u64 + 1)
            .read_to_end(&mut bytes)
            .ok()?;
        (bytes.len() <= FILE_LIMIT).then_some(bytes)
    }

    fn text_resource(&self, program_dir: &str, reference: &str) -> Option<String> {
        let joined = join_script_ref(program_dir, reference);
        let file = self.resolve_file(&joined)?;
        std::fs::read_to_string(file).ok()
    }
}

fn walk_disk(root: &Path, dir: &Path, visit: &mut impl FnMut(String, &Path)) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    let mut entries: Vec<_> = entries.flatten().collect();
    entries.sort_by_cached_key(std::fs::DirEntry::file_name);
    for entry in entries {
        let Ok(kind) = entry.file_type() else {
            continue;
        };
        let path = entry.path();
        if kind.is_dir() {
            walk_disk(root, &path, visit);
        } else if kind.is_file()
            && let Ok(rel) = path.strip_prefix(root)
        {
            visit(rel.to_string_lossy().replace('\\', "/"), &path);
        }
    }
}

fn programs(files: &[Member]) -> Vec<usize> {
    let mut found: Vec<(&str, usize)> = files
        .iter()
        .enumerate()
        .filter_map(|(i, m)| {
            let p = m
                .path
                .as_deref()
                .or((!m.name.is_empty()).then_some(m.name.as_str()))?;
            Some((p, i))
        })
        .filter(|(p, _)| is_program_path(p))
        .collect();
    found.sort();
    found.into_iter().map(|(_, i)| i).collect()
}

/// A sample resolved at runtime for a Lua `loadSample` or `loadMapping` swap.
#[derive(Clone, Debug)]
pub struct RuntimeSample {
    pub sample: ir::Sample,
    pub loops: Vec<ir::Loop>,
}

enum RuntimeSource {
    Bank(Arc<Bank>),
    Disk(DiskLibrary),
}

impl RuntimeSource {
    fn as_library(&self) -> &dyn Library {
        match self {
            Self::Bank(b) => b.as_ref(),
            Self::Disk(d) => d,
        }
    }
}

/// Open UVI bank or disk library kept on the control thread for off-audio runtime swaps.
pub struct RuntimeLibrary {
    source: RuntimeSource,
    program_dir: String,
}

impl RuntimeLibrary {
    #[must_use]
    pub fn open(path: &Path) -> Option<Self> {
        if let Some((bank_path, member)) = crate::split(path) {
            let bank = Bank::open_cached(&bank_path).ok()?;
            let in_bank = if member.is_empty() {
                bank.programs()
                    .first()
                    .and_then(|&i| bank.directory.files.get(i)?.path.clone())
                    .unwrap_or_default()
            } else {
                member
            };
            let program_dir = in_bank.rsplit_once('/').map_or("", |(d, _)| d).to_owned();
            return Some(Self {
                source: RuntimeSource::Bank(bank),
                program_dir,
            });
        }
        let disk_path = if path.is_dir() {
            path.join("program.uvip")
        } else {
            path.to_path_buf()
        };
        Some(Self {
            source: RuntimeSource::Disk(DiskLibrary::new(&disk_path)),
            program_dir: String::new(),
        })
    }

    pub fn sample(
        &self,
        script_dir: &str,
        reference: &str,
    ) -> std::result::Result<RuntimeSample, String> {
        let joined = join_script_ref(script_dir, reference);
        let Sampled { sample, loops } = self
            .source
            .as_library()
            .sample(&self.program_dir, &joined)?;
        Ok(RuntimeSample { sample, loops })
    }

    #[must_use]
    pub fn read_member(&self, script_dir: &str, reference: &str) -> Option<(String, Vec<u8>)> {
        let joined = join_script_ref(script_dir, reference);
        match &self.source {
            RuntimeSource::Bank(b) => {
                let idx = b.resolve(&self.program_dir, &joined)?;
                let m = b.directory.files.get(idx)?;
                let dir = m
                    .path
                    .as_deref()
                    .and_then(|p| p.rsplit_once('/'))
                    .map_or("", |(d, _)| d);
                Some((dir.to_owned(), b.read(idx).ok()?))
            }
            RuntimeSource::Disk(d) => {
                let file = d.resolve_file(&joined)?;
                let dir = file
                    .parent()
                    .and_then(|p| p.strip_prefix(&d.root).ok())
                    .map_or_else(String::new, |p| p.to_string_lossy().replace('\\', "/"));
                Some((dir, std::fs::read(&file).ok()?))
            }
        }
    }

    #[must_use]
    pub fn audio_under(&self, script_dir: &str, folder: &str) -> Vec<String> {
        let folder = normalize_virtual_path(&join_script_ref(script_dir, folder));
        self.source.as_library().audio_under(&folder)
    }
}

fn join_script_ref(script_dir: &str, reference: &str) -> String {
    if script_dir.is_empty() || reference.starts_with(['$', '/', '\\']) {
        reference.to_owned()
    } else {
        format!("{script_dir}/{reference}")
    }
}

#[cfg(test)]
mod tests {
    use super::{DiskLibrary, STILL, picture_rank};

    /// On installed banks, listing by folder links gives the programs and the
    /// protection that decoding the whole directory gives.
    #[test]
    fn listing_by_links_matches_the_whole_directory_on_installed_banks() {
        use uvi_file::{access::Namespaces, ufs::Ufs};
        let mut paths = Vec::new();
        if let Some(uvi_dir) = std::env::var_os("KONTRA_UVI_DIR").map(std::path::PathBuf::from) {
            paths.push(uvi_dir.join("VWinds - Flutes/VWinds-C_Flute.ufs"));
        }
        if let Some(extra) = std::env::var_os("KONTRA_UVI_TEST_BANK").map(std::path::PathBuf::from)
        {
            paths.push(extra);
        }
        let home = dirs::home_dir().unwrap_or_default();
        paths.push(home.join(".wine/drive_c/Program Files/UVISoundBanks/UVI Starter.ufs"));
        for bank in paths.into_iter().filter(|p| p.is_file()) {
            let (listed, protection) = super::Bank::list_programs(&bank, true).unwrap();
            let ufs = Ufs::open(&bank).unwrap();
            let whole = ufs
                .decode_directory(&Namespaces::native().metadata)
                .unwrap();
            let programs: Vec<String> = super::programs(&whole.files)
                .into_iter()
                .filter_map(|i| whole.files[i].path.clone())
                .collect();
            assert_eq!(listed, programs, "{}", bank.display());
            assert_eq!(
                protection,
                super::directory_protection(&bank, &ufs, &whole.files),
                "{}",
                bank.display()
            );
        }
    }
    use crate::program::Library;
    use kontra_format::paths::normalize_virtual_path;

    #[test]
    fn disk_discovery_keeps_nested_audio_and_regular_lua_modules() {
        let root =
            std::env::temp_dir().join(format!("kontra-uvi-discovery-{}", std::process::id()));
        std::fs::create_dir_all(root.join("Responses/Nested")).unwrap();
        std::fs::write(root.join("Responses/Nested/Hall.WAV"), []).unwrap();
        std::fs::write(root.join("Responses/Nested/other.txt"), []).unwrap();
        std::fs::write(root.join("Responses/load.lua"), b"return {}").unwrap();
        #[cfg(unix)]
        std::os::unix::fs::symlink("Responses", root.join("Alias")).unwrap();

        let disk = DiskLibrary::new(&root.join("Patch.uvip"));
        assert_eq!(disk.audio_under("Responses"), ["Responses/Nested/Hall.WAV"]);
        assert_eq!(
            disk.modules(),
            [("Responses/load.lua".into(), b"return {}".to_vec())]
        );
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn disk_resolution_tries_moved_alternate_audio_after_exact_names() {
        let scratch = std::env::temp_dir().join(format!("kontra-uvi-moved-{}", std::process::id()));
        let root = scratch.join("Library");
        let moved = scratch.join("Relocated");
        std::fs::create_dir_all(root.join("Samples")).unwrap();
        std::fs::create_dir_all(&moved).unwrap();
        let alternate = moved.join("Hit.FLAC");
        let exact = moved.join("Hit.wav");
        std::fs::write(&alternate, []).unwrap();
        let disk = DiskLibrary::new(&root.join("Patch.uvip"));
        kontra_format::set_moved(&[(root.join("Samples"), moved)]);
        let fallback = disk.resolve_file("Samples/Hit.wav");
        std::fs::write(&exact, []).unwrap();
        let preferred = disk.resolve_file("Samples/Hit.wav");
        kontra_format::set_moved(&[]);
        assert_eq!(fallback.unwrap(), alternate.canonicalize().unwrap());
        assert_eq!(preferred.unwrap(), exact.canonicalize().unwrap());
        std::fs::remove_dir_all(scratch).unwrap();
    }

    #[test]
    fn a_cover_comes_before_the_interface_background_and_strips_are_unnamed() {
        assert_eq!(picture_rank("Artwork/ao_cover@2x.png"), Some(0));
        assert_eq!(picture_rank("Artwork/ao_cover.png"), Some(1));
        assert_eq!(picture_rank("artwork/back@2x.png"), Some(2));
        assert_eq!(picture_rank("artwork/back.png"), Some(3));
        assert_eq!(picture_rank("artwork/knob_50x50x129@2x.png"), Some(STILL));
        assert_eq!(picture_rank("Programs/a.lua"), None);
    }

    #[test]
    fn bank_paths_collapse_without_climbing_above_the_root() {
        assert_eq!(
            normalize_virtual_path("Presets/./../Samples/x.flac"),
            "Samples/x.flac"
        );
        assert_eq!(normalize_virtual_path("../../a/b"), "a/b");
    }

    #[test]
    fn cached_content_key_re_evaluates_protected_bank_as_open() {
        let root =
            std::env::temp_dir().join(format!("kontra-uvi-unlock-recheck-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let bank_path = root.join("Unlockable.ufs");

        // Minimal UFS2 bank with Protection::Content (mode 2) and no verifiable PNG.
        let mut bytes = vec![0u8; 320];
        bytes[..4].copy_from_slice(b"UFS2");
        bytes[4..8].copy_from_slice(&3u32.to_le_bytes());
        bytes[8..24].fill(9);
        bytes[48..58].copy_from_slice(b"Unlockable");
        bytes[304] = 0;

        let mut payload = vec![0u8; 289];
        payload[..4].copy_from_slice(&0x6758_50e4u32.to_le_bytes());
        payload[4..14].copy_from_slice(b"patch.uvip");
        payload[260..268].copy_from_slice(&16u64.to_le_bytes());
        payload[268..276].copy_from_slice(&320u64.to_le_bytes());
        payload[276] = 2; // Protection::Content
        bytes.extend_from_slice(&(payload.len() as u64).to_le_bytes());
        bytes.extend_from_slice(&payload);
        let size = bytes.len() as u64;
        bytes[32..40].copy_from_slice(&size.to_le_bytes());
        std::fs::write(&bank_path, &bytes).unwrap();

        let (_, status_before) = super::Bank::list_programs(&bank_path, true).unwrap();
        assert!(status_before.is_protected());
        assert!(
            super::Bank::inspect_protection(&bank_path)
                .unwrap()
                .is_protected()
        );
        assert!(!super::Bank::has_cached_key(&bank_path));

        // Simulate a content key being cached on disk for this exact bank stamp.
        let (id_path, stamp) = crate::keys::file_id(&bank_path).unwrap();
        let key_dir = dirs::cache_dir().unwrap().join("kontra").join("uvi-keys");
        crate::keys::save(&key_dir, &id_path, stamp, 0x1122_3344_5566_7788).unwrap();

        assert!(super::Bank::has_cached_key(&bank_path));
        assert!(
            super::Bank::inspect_protection(&bank_path)
                .unwrap()
                .is_open()
        );
        let (_, status_after) = super::Bank::list_programs(&bank_path, true).unwrap();
        assert!(status_after.is_open());

        // Clean up the test key cache file so it doesn't pollute the user's cache.
        let mut h = std::hash::DefaultHasher::new();
        std::hash::Hash::hash(&id_path, &mut h);
        let key_file = key_dir.join(format!("{:016x}", std::hash::Hasher::finish(&h)));
        let _ = std::fs::remove_file(key_file);
        std::fs::remove_dir_all(&root).unwrap();
    }
}

/// UVI block-restarted word-stream XOR cipher. Each `block` bytes from `origin`
/// are XORed with a 32-bit little-endian word stream seeded by `key` and the
/// block's file offset, so random reads decrypt independently. Deliberately not `Debug`.
struct UfsBlockXor {
    key: u64,
    origin: u64,
    block: u32,
}

impl ir::ByteTransform for UfsBlockXor {
    fn apply(&self, offset: u64, bytes: &mut [u8]) {
        uvi_file::crypto::transform_range(
            bytes,
            self.key,
            self.origin,
            u64::from(self.block),
            offset,
        );
    }
}

fn block_keystream(key: u64, origin: u64, block: u32) -> ir::Keystream {
    ir::Keystream::new(Arc::new(UfsBlockXor { key, origin, block }))
}

#[cfg(test)]
mod keystream_tests {
    use super::block_keystream;

    #[test]
    fn block_keystream_reads_in_any_piece_and_undoes_itself() {
        let plain: Vec<u8> = (0..1500u32).map(|i| (i * 7 + 3) as u8).collect();
        let key = block_keystream(0x1234_5678_9abc_def0, 4096, 512);
        let mut whole = plain.clone();
        key.apply(4096, &mut whole);
        assert_ne!(whole, plain);
        let mut piece = whole[300..1100].to_vec();
        key.apply(4096 + 300, &mut piece);
        assert_eq!(piece, plain[300..1100]);
        key.apply(4096, &mut whole);
        assert_eq!(whole, plain);
    }

    #[test]
    fn engine_keystream_undoes_the_vendor_block_transform() {
        let plain: Vec<u8> = (0..1300u32).map(|i| (i * 31 + 5) as u8).collect();
        let (offset, key) = (4096u64, 0xfeed_beef_1234_5678u64);
        let mut cipher = plain.clone();
        uvi_file::crypto::transform_blocks(&mut cipher, key, offset);
        assert_ne!(cipher, plain);
        let stream = block_keystream(key, offset, 512);
        for (from, to) in [(0, 1300), (100, 700), (511, 513), (1000, 1300)] {
            let mut piece = cipher[from..to].to_vec();
            stream.apply(offset + from as u64, &mut piece);
            assert_eq!(piece, plain[from..to], "piece {from}..{to}");
        }
    }
}

#[cfg(test)]
#[test]
fn standalone_samples_honor_root_marker_for_exact_and_alternate_extensions() {
    let root = std::env::temp_dir().join(format!("kontra-uvi-root-marker-{}", std::process::id()));
    let presets = root.join("Presets");
    std::fs::create_dir_all(&presets).unwrap();
    std::fs::create_dir_all(root.join("Samples")).unwrap();
    for base in [&root, &presets] {
        std::fs::write(base.join("Hit.wav"), b"").unwrap();
    }
    let disk = DiskLibrary::new(&presets.join("Program.uvip"));
    for ext in ["wav", "aiff"] {
        assert_eq!(
            disk.resolve_file(&format!("$/Hit.{ext}")),
            Some(root.join("Hit.wav").canonicalize().unwrap())
        );
        assert_eq!(
            disk.resolve_file(&format!("Hit.{ext}")),
            Some(presets.join("Hit.wav").canonicalize().unwrap())
        );
    }
    std::fs::remove_dir_all(root).unwrap();
}
