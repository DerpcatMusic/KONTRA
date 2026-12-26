//! Pluggable sample codec registry and byte-region abstraction.
//!
//! Commodity formats (WAV, RF64, AIFF/AIFC, FLAC, Ogg/Vorbis, TTPW) are built
//! into `kontra-stream`. Proprietary/format-specific codecs (such as NCW) are
//! registered at startup by their format crates via [`register_codec`] so the
//! core engine and stream crate carry zero proprietary format dependencies.

use std::collections::HashMap;
use std::fs::{File, Metadata};
use std::io::{self, Read, Seek, SeekFrom};
use std::path::Path;
use std::sync::{Arc, Mutex, OnceLock, PoisonError, RwLock};

use kontra_ir as ir;

use crate::{SampleFmt, Source};

/// Process-wide cap on cached open sample file descriptors.
///
/// macOS `AUHostingService` launches with a 256-FD soft `RLIMIT_NOFILE`.
/// Keeping streaming handles bounded to 64 across all loaded instruments
/// ensures monolith containers stay cached while loose-WAV libraries (hundreds
/// or thousands of sample files) never exhaust the host's file descriptors.
const MAX_OPEN_FILES: usize = 64;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct FileIdentity {
    #[cfg(unix)]
    dev: u64,
    #[cfg(unix)]
    ino: u64,
    #[cfg(not(unix))]
    len: u64,
    #[cfg(not(unix))]
    modified: Option<std::time::SystemTime>,
}

impl FileIdentity {
    fn from_meta(meta: &Metadata) -> Self {
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            Self {
                dev: meta.dev(),
                ino: meta.ino(),
            }
        }
        #[cfg(not(unix))]
        {
            Self {
                len: meta.len(),
                modified: meta.modified().ok(),
            }
        }
    }
}

struct PoolEntry {
    file: Arc<File>,
    identity: Option<FileIdentity>,
    last_used: u64,
}

#[derive(Default)]
struct PoolState {
    entries: HashMap<Arc<Path>, PoolEntry>,
    clock: u64,
}

impl PoolState {
    fn tick(&mut self) -> u64 {
        self.clock = self.clock.wrapping_add(1);
        self.clock
    }
}

/// Process-wide bounded LRU pool of open sample [`File`] handles.
pub(crate) struct FilePool {
    state: Mutex<PoolState>,
    capacity: usize,
}

impl FilePool {
    pub(crate) fn global() -> &'static Self {
        static POOL: OnceLock<FilePool> = OnceLock::new();
        POOL.get_or_init(|| Self::with_capacity(MAX_OPEN_FILES))
    }

    fn with_capacity(capacity: usize) -> Self {
        Self {
            state: Mutex::new(PoolState::default()),
            capacity: capacity.max(1),
        }
    }

    /// Returns a cached handle for `path`, or opens and caches one (evicting
    /// the least-recently-used handle when at capacity).
    pub(crate) fn get(&self, path: &Arc<Path>, random_hint: bool) -> io::Result<Arc<File>> {
        {
            let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
            let tick = state.tick();
            if let Some(entry) = state.entries.get_mut(path) {
                entry.last_used = tick;
                return Ok(Arc::clone(&entry.file));
            }
        }
        self.open_and_insert(path, random_hint, None)
    }

    /// Verifies `path` against current on-disk metadata so replaced files are
    /// never served from a stale unlinked handle, returning `(file, byte_len)`.
    pub(crate) fn open_fresh(
        &self,
        path: &Arc<Path>,
        random_hint: bool,
    ) -> io::Result<(Arc<File>, u64)> {
        let meta = std::fs::metadata(path)?;
        let len = meta.len();
        let current_id = FileIdentity::from_meta(&meta);
        let stale = {
            let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
            let tick = state.tick();
            match state.entries.get_mut(path) {
                Some(entry) if entry.identity == Some(current_id) => {
                    entry.last_used = tick;
                    return Ok((Arc::clone(&entry.file), len));
                }
                Some(_) => state.entries.remove(path).map(|e| e.file),
                None => None,
            }
        };
        drop(stale);
        let file = self.open_and_insert(path, random_hint, Some(current_id))?;
        Ok((file, len))
    }

    fn open_and_insert(
        &self,
        path: &Arc<Path>,
        random_hint: bool,
        expected_id: Option<FileIdentity>,
    ) -> io::Result<Arc<File>> {
        let file = match open_file(path, random_hint) {
            Ok(file) => file,
            Err(err) if is_fd_exhausted(&err) => {
                self.evict_all();
                open_file(path, random_hint)?
            }
            Err(err) => return Err(err),
        };
        let identity =
            expected_id.or_else(|| file.metadata().ok().as_ref().map(FileIdentity::from_meta));
        let file = Arc::new(file);
        let mut evicted = Vec::new();
        let chosen = {
            let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
            let tick = state.tick();
            if let Some(existing) = state.entries.get_mut(path)
                && (expected_id.is_none() || existing.identity == expected_id)
            {
                existing.last_used = tick;
                evicted.push(Arc::clone(&file));
                Arc::clone(&existing.file)
            } else {
                if let Some(old) = state.entries.remove(path) {
                    evicted.push(old.file);
                }
                while state.entries.len() >= self.capacity {
                    let oldest = state
                        .entries
                        .iter()
                        .min_by_key(|(_, entry)| entry.last_used)
                        .map(|(k, _)| Arc::clone(k));
                    let Some(key) = oldest else {
                        break;
                    };
                    if let Some(removed) = state.entries.remove(&key) {
                        evicted.push(removed.file);
                    }
                }
                state.entries.insert(
                    Arc::clone(path),
                    PoolEntry {
                        file: Arc::clone(&file),
                        identity,
                        last_used: tick,
                    },
                );
                file
            }
        };
        // Drop evicted handles outside the mutex so close(2) never holds the lock.
        drop(evicted);
        Ok(chosen)
    }

    fn evict_all(&self) {
        let evicted: Vec<Arc<File>> = {
            let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
            state.entries.drain().map(|(_, entry)| entry.file).collect()
        };
        drop(evicted);
    }

    /// Hint sequential read-ahead on Linux/Android if `path` is still resident.
    pub(crate) fn set_normal_advice(&self, path: &Path) {
        #[cfg(any(target_os = "linux", target_os = "android"))]
        {
            let file = {
                let state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
                state.entries.get(path).map(|entry| Arc::clone(&entry.file))
            };
            if let Some(file) = file {
                let _ = rustix::fs::fadvise(&*file, 0, None, rustix::fs::Advice::Normal);
            }
        }
        #[cfg(not(any(target_os = "linux", target_os = "android")))]
        let _ = path;
    }

    #[cfg(test)]
    fn len(&self) -> usize {
        self.state
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .entries
            .len()
    }
}

fn open_file(path: &Path, random_hint: bool) -> io::Result<File> {
    let file = File::open(path)?;
    // Preloads read short, scattered ranges: no read-ahead until the
    // preload is in ([`ByteRegion::loaded`]). With it the kernel read 7.3 GB
    // from disk to pin 3.0 GB of David And Goliath's heads; without, 3.1 GB.
    #[cfg(any(target_os = "linux", target_os = "android"))]
    if random_hint {
        let _ = rustix::fs::fadvise(&file, 0, None, rustix::fs::Advice::Random);
    }
    #[cfg(not(any(target_os = "linux", target_os = "android")))]
    let _ = random_hint;
    Ok(file)
}

fn is_fd_exhausted(err: &io::Error) -> bool {
    #[cfg(unix)]
    {
        // EMFILE (24) / ENFILE (23) across macOS, Linux and BSDs.
        matches!(err.raw_os_error(), Some(24 | 23))
    }
    #[cfg(not(unix))]
    {
        let _ = err;
        false
    }
}

/// Optional byte-level transform applied to reads from a [`ByteRegion`]
/// (for example, container keystream decryption).
pub trait ByteTransform: Send + Sync {
    /// Transforms `bytes` read starting at absolute file offset `file_offset`.
    fn apply(&self, file_offset: u64, bytes: &mut [u8]);
}

impl ByteTransform for ir::Keystream {
    fn apply(&self, file_offset: u64, bytes: &mut [u8]) {
        ir::Keystream::apply(self, file_offset, bytes);
    }
}

#[derive(Clone)]
enum Backing {
    /// Directly owned open file (used by [`ByteRegion::new`]).
    Pinned(Arc<File>),
    /// Path backed by the process-wide bounded [`FilePool`].
    Pooled(Arc<Path>),
}

impl Backing {
    fn file(&self) -> io::Result<Arc<File>> {
        match self {
            Self::Pinned(file) => Ok(Arc::clone(file)),
            Self::Pooled(path) => FilePool::global().get(path, false),
        }
    }
}

/// A byte range of a shared file, read by position so readers never share a cursor.
#[derive(Clone)]
pub struct ByteRegion {
    backing: Backing,
    base: u64,
    len: u64,
    transform: Option<Arc<dyn ByteTransform>>,
}

impl ByteRegion {
    /// Creates a new positional byte region over `file` at `base..base + len`.
    #[must_use]
    pub fn new(
        file: Arc<File>,
        base: u64,
        len: u64,
        transform: Option<Arc<dyn ByteTransform>>,
    ) -> Self {
        Self {
            backing: Backing::Pinned(file),
            base,
            len,
            transform,
        }
    }

    /// Creates a new positional byte region backed by the bounded process-wide
    /// file descriptor pool.
    #[must_use]
    pub(crate) fn pooled(
        path: Arc<Path>,
        base: u64,
        len: u64,
        transform: Option<Arc<dyn ByteTransform>>,
    ) -> Self {
        Self {
            backing: Backing::Pooled(path),
            base,
            len,
            transform,
        }
    }

    /// Length of this region in bytes.
    #[must_use]
    pub const fn len(&self) -> u64 {
        self.len
    }

    /// Whether this region contains zero bytes.
    #[must_use]
    pub const fn is_empty(&self) -> bool {
        self.len == 0
    }

    /// Returns a sub-region starting `offset` bytes into `self` with length `len`.
    #[must_use]
    pub fn slice(&self, offset: u64, len: u64) -> Self {
        Self {
            backing: self.backing.clone(),
            base: self.base.saturating_add(offset),
            len,
            transform: self.transform.clone(),
        }
    }

    /// Reads from `at` into `out`; bytes past the region are zeroed.
    ///
    /// # Errors
    /// Propagates OS positional read errors.
    pub fn read_at(&self, at: u64, out: &mut [u8]) -> io::Result<()> {
        let available = usize::try_from(self.len.saturating_sub(at)).unwrap_or(usize::MAX);
        let (head, tail) = out.split_at_mut(available.min(out.len()));
        tail.fill(0);
        if !head.is_empty() {
            let file = self.backing.file()?;
            let mut done = 0;
            while let Some(rest) = head.get_mut(done..).filter(|r| !r.is_empty()) {
                let n = read_file_at(&file, rest, self.base + at + done as u64)?;
                if n == 0 {
                    rest.fill(0);
                    break;
                }
                done += n;
            }
            if let Some(transform) = &self.transform {
                transform.apply(self.base + at, head);
            }
        }
        Ok(())
    }

    /// The preload is in: streaming reads in order, so read-ahead helps again.
    pub fn loaded(&self) {
        match &self.backing {
            Backing::Pinned(file) => {
                #[cfg(any(target_os = "linux", target_os = "android"))]
                let _ = rustix::fs::fadvise(&**file, 0, None, rustix::fs::Advice::Normal);
                #[cfg(not(any(target_os = "linux", target_os = "android")))]
                let _ = file;
            }
            Backing::Pooled(path) => FilePool::global().set_normal_advice(path),
        }
    }

    /// Creates a `Read + Seek` cursor over this region starting at offset 0.
    #[must_use]
    pub fn reader(&self) -> ByteRegionReader {
        ByteRegionReader {
            region: self.clone(),
            pos: 0,
        }
    }
}

#[cfg(unix)]
fn read_file_at(file: &File, out: &mut [u8], at: u64) -> io::Result<usize> {
    std::os::unix::fs::FileExt::read_at(file, out, at)
}

#[cfg(windows)]
fn read_file_at(file: &File, out: &mut [u8], at: u64) -> io::Result<usize> {
    std::os::windows::fs::FileExt::seek_read(file, out, at)
}

/// `Read + Seek` over a [`ByteRegion`], for decoders that want a stream.
pub struct ByteRegionReader {
    region: ByteRegion,
    pos: u64,
}

impl symphonia::core::io::MediaSource for ByteRegionReader {
    fn is_seekable(&self) -> bool {
        true
    }

    fn byte_len(&self) -> Option<u64> {
        Some(self.region.len)
    }
}

impl Read for ByteRegionReader {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let left = usize::try_from(self.region.len.saturating_sub(self.pos)).unwrap_or(usize::MAX);
        let n = buf.len().min(left);
        if n > 0 {
            self.region
                .read_at(self.pos, buf.get_mut(..n).unwrap_or_default())?;
            self.pos += n as u64;
        }
        Ok(n)
    }
}

impl Seek for ByteRegionReader {
    fn seek(&mut self, from: SeekFrom) -> io::Result<u64> {
        let next = match from {
            SeekFrom::Start(n) => i128::from(n),
            SeekFrom::Current(d) => i128::from(self.pos) + i128::from(d),
            SeekFrom::End(d) => i128::from(self.region.len) + i128::from(d),
        };
        self.pos = u64::try_from(next)
            .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "seek before start"))?;
        Ok(self.pos)
    }
}

/// Result of opening a sample via a registered [`SampleCodec`].
pub struct OpenedSample {
    pub source: Arc<dyn Source>,
    pub fmt: SampleFmt,
    pub rate: u32,
    pub frames: u64,
}

/// Extension point for format-specific sample codecs registered outside `kontra-stream`.
pub trait SampleCodec: Send + Sync + 'static {
    /// Unique identifier (e.g. `"ncw"`), used for idempotent registration.
    fn id(&self) -> &'static str;

    /// Fast header check against the initial bytes of the sample region (up to 120 bytes).
    fn matches(&self, head: &[u8]) -> bool;

    /// Opens the sample from `region`.
    ///
    /// # Errors
    /// Returns an I/O or format error if the header or stream is invalid.
    fn open(&self, region: ByteRegion) -> io::Result<OpenedSample>;
}

/// Process-wide registry of external [`SampleCodec`] implementations.
pub struct SampleCodecRegistry {
    codecs: RwLock<Vec<Arc<dyn SampleCodec>>>,
}

impl SampleCodecRegistry {
    /// Returns the process-wide codec registry.
    #[must_use]
    pub fn global() -> &'static Self {
        static REGISTRY: OnceLock<SampleCodecRegistry> = OnceLock::new();
        REGISTRY.get_or_init(|| Self {
            codecs: RwLock::new(Vec::new()),
        })
    }

    /// Registers `codec` if no codec with the same [`SampleCodec::id`] is already registered.
    pub fn register(&self, codec: Arc<dyn SampleCodec>) {
        let mut guard = self.codecs.write().unwrap_or_else(PoisonError::into_inner);
        if guard.iter().any(|existing| existing.id() == codec.id()) {
            return;
        }
        guard.push(codec);
    }

    /// Attempts to match and open `region` using the first registered codec matching `head`.
    pub(crate) fn open(&self, head: &[u8], region: ByteRegion) -> Option<io::Result<OpenedSample>> {
        let codec = {
            let guard = self.codecs.read().unwrap_or_else(PoisonError::into_inner);
            guard.iter().find(|c| c.matches(head)).cloned()
        }?;
        Some(codec.open(region))
    }
}

/// Registers an external [`SampleCodec`] in [`SampleCodecRegistry::global`].
pub fn register_codec(codec: Arc<dyn SampleCodec>) {
    SampleCodecRegistry::global().register(codec);
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::indexing_slicing)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn temp_dir(label: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("kontra-stream-{label}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn file_pool_bounds_open_handles_and_reopens_evicted_files() {
        let dir = temp_dir("pool-lru");
        let pool = FilePool::with_capacity(4);
        let mut paths = Vec::new();
        for i in 0..16u8 {
            let p = dir.join(format!("sample-{i:02}.bin"));
            std::fs::write(&p, [i; 16]).unwrap();
            paths.push(Arc::<Path>::from(p));
        }

        for (i, path) in paths.iter().enumerate() {
            let file = pool.get(path, false).unwrap();
            assert!(pool.len() <= 4, "pool exceeded capacity: {}", pool.len());
            let mut buf = [0u8; 4];
            let n = read_file_at(&file, &mut buf, 0).unwrap();
            assert_eq!(n, 4);
            assert_eq!(buf, [i as u8; 4]);
        }

        // Reading back an evicted entry transparently re-opens it and stays bounded.
        let first = pool.get(&paths[0], false).unwrap();
        assert_eq!(pool.len(), 4);
        let mut buf = [0u8; 4];
        read_file_at(&first, &mut buf, 0).unwrap();
        assert_eq!(buf, [0u8; 4]);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn file_pool_open_fresh_invalidates_replaced_inode() {
        let dir = temp_dir("pool-fresh");
        let pool = FilePool::with_capacity(4);
        let path: Arc<Path> = Arc::from(dir.join("replaced.bin"));
        std::fs::write(&*path, b"first-version").unwrap();

        let (f1, len1) = pool.open_fresh(&path, false).unwrap();
        assert_eq!(len1, 13);
        let mut buf = [0u8; 13];
        read_file_at(&f1, &mut buf, 0).unwrap();
        assert_eq!(&buf, b"first-version");

        // Replace with a brand-new inode at the same path.
        std::fs::remove_file(&*path).unwrap();
        std::fs::write(&*path, b"second-version-longer").unwrap();

        let (f2, len2) = pool.open_fresh(&path, false).unwrap();
        assert_eq!(len2, 21);
        let mut buf2 = [0u8; 21];
        read_file_at(&f2, &mut buf2, 0).unwrap();
        assert_eq!(&buf2, b"second-version-longer");

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn pooled_regions_stay_bounded_across_many_loose_files() {
        let dir = temp_dir("many-loose");
        let count = MAX_OPEN_FILES + 40;
        let mut regions = Vec::with_capacity(count);
        for i in 0..count {
            let p = dir.join(format!("loose-{i:03}.bin"));
            let payload = [(i & 0xFF) as u8; 32];
            std::fs::write(&p, payload).unwrap();
            let path: Arc<Path> = Arc::from(p);
            let (_, len) = FilePool::global().open_fresh(&path, true).unwrap();
            regions.push(ByteRegion::pooled(path, 0, len, None));
        }

        assert!(
            FilePool::global().len() <= MAX_OPEN_FILES,
            "global pool exceeded cap: {}",
            FilePool::global().len()
        );

        // Verify every region (including earliest evicted ones) still reads accurately.
        for (i, region) in regions.iter().enumerate() {
            let mut out = [0u8; 8];
            region.read_at(0, &mut out).unwrap();
            assert_eq!(out, [(i & 0xFF) as u8; 8]);
        }
        assert!(FilePool::global().len() <= MAX_OPEN_FILES);

        let _ = std::fs::remove_dir_all(&dir);
    }
}
