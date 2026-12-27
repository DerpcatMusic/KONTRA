//! Where sample bytes come from. Format crates implement [`Source`] (WAV, NCW,
//! monoliths, UFS); the store never knows which format it reads.

use std::io;
use std::ops::Range;
use std::sync::Arc;

use crate::fmt::SampleFmt;

/// Frames per compressed block stored in [`crate::sample::Page::Blocks`].
pub const BLOCK_FRAMES: usize = 512;

/// How decoded `i32` block samples scale to normalized `f32`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum BlockScale {
    /// 16-bit signed PCM (`i16` in low bits, scaled by `2^-15`).
    I16,
    /// 24-bit signed PCM (`i32`, scaled by `2^-23`).
    I24,
    /// Raw IEEE-754 `f32` bit pattern stored in `i32`.
    F32Bits,
    /// Integer PCM scaled by an explicit reciprocal (`v as f32 * scale`).
    Scaled(f32),
}

impl BlockScale {
    /// Converts one decoded `i32` sample to normalized `f32`.
    #[inline]
    #[must_use]
    pub fn value(self, v: i32) -> f32 {
        match self {
            Self::I16 => f32::from(v as i16) * (1.0 / 32_768.0),
            Self::I24 => (v as f32) * (1.0 / 8_388_608.0),
            Self::F32Bits => f32::from_bits(v as u32),
            Self::Scaled(inv) => (v as f32) * inv,
        }
    }
}

/// Decodes one stored compressed block of up to [`BLOCK_FRAMES`] stereo/mono frames
/// into pre-allocated `[[i32; BLOCK_FRAMES]; 2]` buffers on the audio thread (zero alloc).
pub trait BlockDecoder: Send + Sync {
    /// Decodes block `block_index` from `encoded` into `out[0]` (left) and `out[1]` (right),
    /// returning the number of valid frames decoded (at most [`BLOCK_FRAMES`]).
    fn decode_block(
        &self,
        encoded: &[u8],
        block_index: usize,
        out: &mut [[i32; BLOCK_FRAMES]; 2],
    ) -> Option<usize>;
}

/// How a codec's blocks decode, for pages kept in memory as stored:
/// blocks of [`BLOCK_FRAMES`] frames, one or two channels.
#[derive(Clone)]
pub struct Packing {
    pub decoder: Arc<dyn BlockDecoder>,
    pub scale: BlockScale,
}

impl std::fmt::Debug for Packing {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Packing")
            .field("scale", &self.scale)
            .finish_non_exhaustive()
    }
}

impl Packing {
    /// A decoded value as the PCM path would play it.
    #[inline]
    pub(crate) fn value(&self, v: i32) -> f32 {
        self.scale.value(v)
    }
}

/// A readable sample in its stored encoding. Called on loader and I/O threads only.
pub trait Source: Send + Sync {
    /// Fills `out` with frames `first..` in the sample's [`SampleFmt`], packed.
    /// `out.len()` is a whole number of frames; a short sample leaves the tail zeroed.
    fn read(&self, first: u64, out: &mut [u8]) -> io::Result<()>;

    /// How its stored blocks decode, when pinned pages may keep them as
    /// stored (05-STREAM.md §1: heads below Kontakt's footprint).
    fn packing(&self) -> Option<&Packing> {
        None
    }

    /// Number of encoded bytes in these blocks, when known without reading them.
    fn block_bytes(&self, _blocks: Range<usize>) -> Option<u64> {
        None
    }

    /// Its preload is in memory: later reads stream through it in order.
    fn loaded(&self) {}

    /// The stored bytes of blocks `blocks`, and where each block starts in
    /// them (one more entry: the end).
    ///
    /// # Errors
    /// When it has no [`Source::packing`] or the read fails.
    fn read_blocks(&self, blocks: Range<usize>) -> io::Result<(Vec<u8>, Vec<u32>)> {
        let _ = blocks;
        Err(io::ErrorKind::Unsupported.into())
    }
}

/// A sample held in memory, already packed. For tests and synthetic fixtures.
pub struct MemSource {
    bytes: Vec<u8>,
    frame_bytes: usize,
}

impl MemSource {
    #[must_use]
    pub fn new(fmt: SampleFmt, bytes: Vec<u8>) -> Self {
        Self {
            bytes,
            frame_bytes: fmt.bytes_per_frame(),
        }
    }
}

impl Source for MemSource {
    fn read(&self, first: u64, out: &mut [u8]) -> io::Result<()> {
        let start = usize::try_from(first)
            .unwrap_or(usize::MAX)
            .saturating_mul(self.frame_bytes);
        let src = self.bytes.get(start..).unwrap_or_default();
        let n = src.len().min(out.len());
        let (head, tail) = out.split_at_mut(n);
        head.copy_from_slice(src.get(..n).unwrap_or_default());
        tail.fill(0);
        Ok(())
    }
}
