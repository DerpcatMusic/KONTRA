//! Pluggable sample codec registry and byte-region abstraction.
//!
//! Commodity formats (WAV, RF64, AIFF/AIFC, FLAC, Ogg/Vorbis, TTPW) are built
//! into `kontra-stream`. Proprietary/format-specific codecs (such as NCW) are
//! registered at startup by their format crates via [`register_codec`] so the
//! core engine and stream crate carry zero proprietary format dependencies.

use std::fs::File;
use std::io::{self, Read, Seek, SeekFrom};
use std::sync::{Arc, OnceLock, PoisonError, RwLock};

use kontra_ir as ir;

use crate::{SampleFmt, Source};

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

/// A byte range of a shared file, read by position so readers never share a cursor.
#[derive(Clone)]
pub struct ByteRegion {
    file: Arc<File>,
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
            file,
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
            file: Arc::clone(&self.file),
            base: self.base.saturating_add(offset),
            len: len.min(self.len.saturating_sub(offset)),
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
        if head.is_empty() {
            return Ok(());
        }
        let start = self
            .base
            .checked_add(at)
            .filter(|&start| start.checked_add(head.len() as u64).is_some())
            .ok_or(io::ErrorKind::InvalidInput)?;
        let mut done = 0;
        while let Some(rest) = head.get_mut(done..).filter(|r| !r.is_empty()) {
            let n = read_file_at(&self.file, rest, start + done as u64)?;
            if n == 0 {
                // Zero padding is only valid outside the logical sample.
                // Transforming fabricated bytes here would produce noise.
                return Err(io::ErrorKind::UnexpectedEof.into());
            }
            done += n;
        }
        if let Some(transform) = &self.transform {
            transform.apply(start, head);
        }
        Ok(())
    }

    /// The preload is in: streaming reads in order, so read-ahead helps again.
    pub fn loaded(&self) {
        #[cfg(any(target_os = "linux", target_os = "android"))]
        let _ = rustix::fs::fadvise(&*self.file, 0, None, rustix::fs::Advice::Normal);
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
