//! Reader and streaming [`ReadAt`] PCM decoder for Ample Sound `.ascf`
//! (`aswv`) containers.

use std::fmt;
use std::fs::File;
use std::io;
use std::path::Path;

use kontra_format::io::ReadAt;

/// Block magic at offset 0 of every `.ascf` block.
pub const MAGIC: &[u8; 4] = b"aswv";
/// Constant 14-byte marker at offset 4.
pub const SIGNATURE: &[u8; 14] = b"PleaseDontHack";
/// 4-byte tag at offset 28.
pub const TAG_BOOM: &[u8; 4] = b"boom";
/// Size of each `.ascf` block header in bytes.
pub const HEADER_LEN: u64 = 32;
/// Empirically verified sample rate of all Ample Sound `.ascf` blocks (Hz).
pub const SAMPLE_RATE_HZ: u32 = 44_100;

/// Metadata for a single `aswv` block inside an `.ascf` container.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BlockHeader {
    /// Byte offset of the block's `aswv` magic in the `.ascf` file.
    pub offset: u64,
    /// Channel count (`1` mono or `2` stereo).
    pub channels: u8,
    /// Bytes per channel sample (always `3` = 24-bit in observed libraries).
    pub bytes_per_sample: u8,
    /// Sample frames per channel.
    pub frames: u32,
    /// Reserved u32 at offset 24 (`0` in observed libraries).
    pub reserved: u32,
    /// Four-byte tag at offset 28 (`boom` in observed libraries).
    pub tag: [u8; 4],
}

impl BlockHeader {
    /// Byte offset where the raw interleaved PCM payload begins.
    #[must_use]
    pub const fn data_offset(self) -> u64 {
        self.offset + HEADER_LEN
    }

    /// Length of the raw PCM payload in bytes.
    #[must_use]
    pub const fn data_len(self) -> u64 {
        (self.frames as u64) * (self.channels as u64) * (self.bytes_per_sample as u64)
    }

    /// Total block size (header + PCM payload) in bytes.
    #[must_use]
    pub const fn total_len(self) -> u64 {
        HEADER_LEN + self.data_len()
    }

    /// Byte offset of the following block.
    #[must_use]
    pub const fn next_offset(self) -> u64 {
        self.offset + self.total_len()
    }

    /// Bytes per interleaved frame (`channels * bytes_per_sample`).
    #[must_use]
    pub const fn bytes_per_frame(self) -> usize {
        (self.channels as usize) * (self.bytes_per_sample as usize)
    }
}

/// Errors encountered when parsing or streaming an `.ascf` container.
#[derive(Debug)]
pub enum AscfError {
    Io(io::Error),
    InvalidHeader {
        offset: u64,
        reason: &'static str,
    },
    UnsupportedFormat {
        offset: u64,
        channels: u8,
        bytes_per_sample: u8,
    },
    TruncatedBlock {
        offset: u64,
        expected_end: u64,
        file_len: u64,
    },
}

impl fmt::Display for AscfError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(err) => write!(f, "I/O error: {err}"),
            Self::InvalidHeader { offset, reason } => {
                write!(f, "invalid aswv header at offset {offset}: {reason}")
            }
            Self::UnsupportedFormat {
                offset,
                channels,
                bytes_per_sample,
            } => write!(
                f,
                "unsupported PCM format at offset {offset}: {channels}ch, {} bits",
                u16::from(*bytes_per_sample) * 8
            ),
            Self::TruncatedBlock {
                offset,
                expected_end,
                file_len,
            } => write!(
                f,
                "truncated block at {offset}: needs byte {expected_end}, file length is {file_len}"
            ),
        }
    }
}

impl std::error::Error for AscfError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Io(err) => Some(err),
            _ => None,
        }
    }
}

impl From<io::Error> for AscfError {
    fn from(err: io::Error) -> Self {
        Self::Io(err)
    }
}

/// Returns `true` if `head` starts with the 18-byte `aswvPleaseDontHack` magic.
#[must_use]
pub fn has_magic(head: &[u8]) -> bool {
    head.get(..4) == Some(MAGIC.as_slice()) && head.get(4..18) == Some(SIGNATURE.as_slice())
}

/// Parses a 32-byte `.ascf` block header located at `offset`.
///
/// # Errors
/// Returns [`AscfError::InvalidHeader`] or [`AscfError::UnsupportedFormat`] if the
/// header signature or PCM dimensions are invalid.
pub fn parse_header(bytes: &[u8; 32], offset: u64) -> Result<BlockHeader, AscfError> {
    if bytes.get(0..4) != Some(MAGIC.as_slice()) {
        return Err(AscfError::InvalidHeader {
            offset,
            reason: "missing `aswv` magic",
        });
    }
    if bytes.get(4..18) != Some(SIGNATURE.as_slice()) {
        return Err(AscfError::InvalidHeader {
            offset,
            reason: "missing `PleaseDontHack` signature",
        });
    }
    let channels = bytes[18];
    let bytes_per_sample = bytes[19];
    if !(1..=2).contains(&channels) || !matches!(bytes_per_sample, 2 | 3) {
        return Err(AscfError::UnsupportedFormat {
            offset,
            channels,
            bytes_per_sample,
        });
    }
    let frames = u32::from_le_bytes([bytes[20], bytes[21], bytes[22], bytes[23]]);
    let reserved = u32::from_le_bytes([bytes[24], bytes[25], bytes[26], bytes[27]]);
    let tag = [bytes[28], bytes[29], bytes[30], bytes[31]];
    Ok(BlockHeader {
        offset,
        channels,
        bytes_per_sample,
        frames,
        reserved,
        tag,
    })
}

/// Reads a single block header at `offset` using positioned `ReadAt` I/O.
///
/// # Errors
/// Returns [`AscfError`] on I/O or header failure.
pub fn read_header_at<R: ReadAt + ?Sized>(
    reader: &R,
    offset: u64,
) -> Result<BlockHeader, AscfError> {
    let mut buf = [0u8; 32];
    read_exact_at(reader, offset, &mut buf)?;
    parse_header(&buf, offset)
}

/// Scans all `aswv` blocks in a random-access `.ascf` reader of known `file_len`
/// by reading only the 32-byte block headers (zero PCM allocation).
///
/// # Errors
/// Returns [`AscfError`] on invalid headers or blocks extending past `file_len`.
pub fn scan_blocks<R: ReadAt + ?Sized>(
    reader: &R,
    file_len: u64,
) -> Result<Vec<BlockHeader>, AscfError> {
    let mut blocks = Vec::new();
    let mut offset = 0u64;
    while offset < file_len {
        if file_len - offset < HEADER_LEN {
            return Err(AscfError::TruncatedBlock {
                offset,
                expected_end: offset + HEADER_LEN,
                file_len,
            });
        }
        let header = read_header_at(reader, offset)?;
        let next = header.next_offset();
        if next > file_len {
            return Err(AscfError::TruncatedBlock {
                offset,
                expected_end: next,
                file_len,
            });
        }
        blocks.push(header);
        offset = next;
    }
    Ok(blocks)
}

/// Scans all blocks in an `.ascf` file on disk by reading only headers.
///
/// # Errors
/// Returns [`AscfError`] on I/O failure or malformed block chain.
pub fn scan_file(path: &Path) -> Result<Vec<BlockHeader>, AscfError> {
    let file = File::open(path)?;
    let file_len = file.metadata()?.len();
    scan_blocks(&file, file_len)
}

/// Streaming reader over a single `BlockHeader` backed by any `ReadAt` source.
#[derive(Clone, Copy, Debug)]
pub struct BlockStream<'a, R: ReadAt + ?Sized> {
    reader: &'a R,
    header: BlockHeader,
}

impl<'a, R: ReadAt + ?Sized> BlockStream<'a, R> {
    /// Creates a streaming reader for `header` inside `reader`.
    #[must_use]
    pub const fn new(reader: &'a R, header: BlockHeader) -> Self {
        Self { reader, header }
    }

    /// Block metadata.
    #[must_use]
    pub const fn header(&self) -> BlockHeader {
        self.header
    }

    /// Reads interleaved `f32` stereo frames `[L, R]` (duplicating mono to both channels)
    /// for frame range `first_frame..first_frame + out.len()`.
    /// Frames past the end of the block are zero-filled.
    ///
    /// # Errors
    /// Returns [`AscfError::Io`] if the underlying `ReadAt` call fails.
    pub fn read_stereo_f32(
        &self,
        first_frame: u64,
        out: &mut [[f32; 2]],
    ) -> Result<usize, AscfError> {
        let total_frames = u64::from(self.header.frames);
        if first_frame >= total_frames || out.is_empty() {
            out.fill([0.0, 0.0]);
            return Ok(0);
        }
        let available = (total_frames - first_frame).min(out.len() as u64) as usize;
        let bpf = self.header.bytes_per_frame();
        let byte_offset = self.header.data_offset() + first_frame * (bpf as u64);
        let mut raw = vec![0u8; available * bpf];
        read_exact_at(self.reader, byte_offset, &mut raw)?;

        if let Some(dst) = out.get_mut(..available) {
            decode_interleaved_to_stereo_f32(
                &raw,
                self.header.channels,
                self.header.bytes_per_sample,
                dst,
            );
        }
        if let Some(tail) = out.get_mut(available..) {
            tail.fill([0.0, 0.0]);
        }
        Ok(available)
    }

    /// Reads the raw packed PCM bytes for `first_frame..` into `out` (zero-padding past EOF).
    ///
    /// # Errors
    /// Returns [`AscfError::Io`] if the underlying `ReadAt` call fails.
    pub fn read_raw_frames(&self, first_frame: u64, out: &mut [u8]) -> Result<(), AscfError> {
        let bpf = self.header.bytes_per_frame();
        if bpf == 0 || out.is_empty() {
            return Ok(());
        }
        let total_frames = u64::from(self.header.frames);
        if first_frame >= total_frames {
            out.fill(0);
            return Ok(());
        }
        let req_frames = out.len() / bpf;
        let take_frames = (total_frames - first_frame).min(req_frames as u64) as usize;
        let byte_len = take_frames * bpf;
        let byte_offset = self.header.data_offset() + first_frame * (bpf as u64);
        if let Some(head) = out.get_mut(..byte_len) {
            read_exact_at(self.reader, byte_offset, head)?;
        }
        if let Some(tail) = out.get_mut(byte_len..) {
            tail.fill(0);
        }
        Ok(())
    }
}

/// Decodes interleaved little-endian 16-bit or 24-bit signed PCM into stereo `f32` frames.
pub fn decode_interleaved_to_stereo_f32(
    raw: &[u8],
    channels: u8,
    bytes_per_sample: u8,
    out: &mut [[f32; 2]],
) {
    const INV_I24: f32 = 1.0 / 8_388_608.0;
    const INV_I16: f32 = 1.0 / 32_768.0;

    match (channels, bytes_per_sample) {
        (1, 3) => {
            for (dst, &[b0, b1, b2]) in out.iter_mut().zip(raw.as_chunks::<3>().0) {
                let v = decode_i24_le(b0, b1, b2) as f32 * INV_I24;
                *dst = [v, v];
            }
        }
        (2, 3) => {
            for (dst, &[b0, b1, b2, b3, b4, b5]) in out.iter_mut().zip(raw.as_chunks::<6>().0) {
                let l = decode_i24_le(b0, b1, b2) as f32 * INV_I24;
                let r = decode_i24_le(b3, b4, b5) as f32 * INV_I24;
                *dst = [l, r];
            }
        }
        (1, 2) => {
            for (dst, &[b0, b1]) in out.iter_mut().zip(raw.as_chunks::<2>().0) {
                let v = f32::from(i16::from_le_bytes([b0, b1])) * INV_I16;
                *dst = [v, v];
            }
        }
        (2, 2) => {
            for (dst, &[b0, b1, b2, b3]) in out.iter_mut().zip(raw.as_chunks::<4>().0) {
                let l = f32::from(i16::from_le_bytes([b0, b1])) * INV_I16;
                let r = f32::from(i16::from_le_bytes([b2, b3])) * INV_I16;
                *dst = [l, r];
            }
        }
        _ => out.fill([0.0, 0.0]),
    }
}

#[inline]
const fn decode_i24_le(b0: u8, b1: u8, b2: u8) -> i32 {
    let raw = (b0 as i32) | ((b1 as i32) << 8) | ((b2 as i32) << 16);
    // Sign-extend from 24 bits to 32 bits.
    (raw << 8) >> 8
}

fn read_exact_at<R: ReadAt + ?Sized>(
    reader: &R,
    mut offset: u64,
    mut buf: &mut [u8],
) -> io::Result<()> {
    while !buf.is_empty() {
        let n = reader.read_at(offset, buf)?;
        if n == 0 {
            return Err(io::Error::new(
                io::ErrorKind::UnexpectedEof,
                "unexpected EOF reading aswv block",
            ));
        }
        offset += n as u64;
        let (_, rest) = buf.split_at_mut(n);
        buf = rest;
    }
    Ok(())
}
