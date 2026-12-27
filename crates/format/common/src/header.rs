//! Pure-Rust lightweight audio header and loop prober for WAV (RIFF/RF64),
//! FLAC, AIFF/AIFC, OGG/Vorbis, and MP3.
//!
//! Reads only container headers and loop metadata using bounded, seek-based
//! I/O — never decoding audio frames or allocating proportional to file size.

use std::fs::File;
use std::io;
use std::path::Path;

use kontra_ir as ir;

use crate::io::{ReadAt, SliceReader};

/// Metadata extracted from an audio file header without decoding sample data.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AudioHeader {
    pub sample_rate: u32,
    pub channels: u16,
    pub frames: u64,
    pub loops: Vec<AudioLoop>,
}

/// An embedded sample loop point read from a file's metadata (`smpl` or `INST`/`MARK`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AudioLoop {
    pub start: u64,
    pub end: u64,
    pub count: u32,
    pub ping_pong: bool,
}

impl AudioLoop {
    /// Converts this probed loop into an IR [`ir::Loop`].
    #[must_use]
    pub const fn to_ir_loop(self, until_release: bool) -> ir::Loop {
        ir::Loop {
            start: self.start,
            end: self.end,
            crossfade: 0,
            count: if self.count == 0 {
                0
            } else {
                self.count.saturating_add(1)
            },
            alternating: self.ping_pong,
            until_release,
            tune_ratio: 1.0,
        }
    }
}

const MAX_WAV_PRE_DATA_CHUNKS: usize = 8192;
const MAX_METADATA_CHUNKS: usize = 256;
const MAX_INLINE_LOOPS: usize = 8;
const MAX_SCANNED_LOOPS: usize = 16;
const SMPL_PREFIX_BYTES: usize = 36 + 24 * MAX_SCANNED_LOOPS;
const MAX_MARK_BYTES: usize = 65_536;
const OGG_TAIL_SCAN_BYTES: u64 = 65_536;
const MAX_ID3V2_TAGS: usize = 8;
const MAX_MP3_SYNC_SCAN: usize = 16_384;
const MAX_MP3_ESTIMATE_FRAMES: usize = 16;
const MAX_MP3_ESTIMATE_BYTES: usize = 16_384;
/// Matches `kontra-stream`'s `MAX_SAMPLE_FRAMES` (`(1 << 21) * 1024`).
const MAX_MP3_FRAMES: u64 = (1u64 << 21) * 1024;
const MAX_MP3_FRAMES_PER_BYTE: u64 = 8_192;
const MP3_FRAME_SLACK: u64 = 65_536;

macro_rules! ensure_data {
    ($cond:expr, $msg:expr) => {
        if !($cond) {
            return Err(invalid_data($msg));
        }
    };
}

macro_rules! read_int {
    ($($fn:ident($ty:ty, $n:literal, $conv:ident)),+ $(,)?) => {
        $(
            fn $fn(bytes: &[u8], at: usize) -> Option<$ty> {
                let arr: [u8; $n] = bytes.get(at..at + $n)?.try_into().ok()?;
                Some(<$ty>::$conv(arr))
            }
        )+
    };
}

read_int!(
    le16(u16, 2, from_le_bytes),
    le32(u32, 4, from_le_bytes),
    le64(u64, 8, from_le_bytes),
    be16(u16, 2, from_be_bytes),
    be32(u32, 4, from_be_bytes),
);

/// Probes an audio file on disk for sample rate, channel count, frame count, and loops.
pub fn probe_header(path: &Path) -> io::Result<AudioHeader> {
    probe_region(path, 0, None)
}

/// Probes a container at `offset`, with reads bounded to `len` bytes (or EOF).
pub fn probe_region(path: &Path, offset: u64, len: Option<u64>) -> io::Result<AudioHeader> {
    let file = File::open(path)?;
    let available = file
        .metadata()?
        .len()
        .checked_sub(offset)
        .ok_or_else(|| invalid_data("audio slice starts after EOF"))?;
    let len = len.unwrap_or(available);
    ensure_data!(len <= available, "audio slice extends past EOF");
    probe_read_at(&SliceReader::new(file, offset, len), len)
}

/// Probes an in-memory audio byte slice.
pub fn probe_bytes(bytes: &[u8]) -> io::Result<AudioHeader> {
    probe_read_at(&bytes, bytes.len() as u64)
}

/// Probes any positioned [`ReadAt`] source of `file_len` bytes.
pub fn probe_read_at(reader: &dyn ReadAt, file_len: u64) -> io::Result<AudioHeader> {
    let magic = read_arr::<4>(reader, file_len, 0)?;
    match &magic {
        b"RIFF" => probe_wav(reader, file_len, false),
        b"RF64" => probe_wav(reader, file_len, true),
        b"fLaC" => probe_flac(reader, file_len),
        b"FORM" => probe_aiff(reader, file_len),
        b"OggS" => probe_ogg_vorbis(reader, file_len),
        _ if is_mp3_magic(magic) => probe_mp3(reader, file_len),
        _ => Err(invalid_data("unsupported audio container magic")),
    }
}

fn invalid_data(msg: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, msg)
}

fn read_at(reader: &dyn ReadAt, file_len: u64, offset: u64, buf: &mut [u8]) -> io::Result<()> {
    let end = offset
        .checked_add(buf.len() as u64)
        .ok_or_else(|| invalid_data("file offset overflow"))?;
    if end > file_len {
        return Err(io::Error::new(
            io::ErrorKind::UnexpectedEof,
            "truncated audio header",
        ));
    }
    reader.read_exact_at(offset, buf)
}

fn read_arr<const N: usize>(
    reader: &dyn ReadAt,
    file_len: u64,
    offset: u64,
) -> io::Result<[u8; N]> {
    let mut buf = [0u8; N];
    read_at(reader, file_len, offset, &mut buf)?;
    Ok(buf)
}

fn even_chunk_next(body: u64, size: u64, pos: u64, file_len: u64) -> Option<u64> {
    let padded = size.saturating_add(size & 1);
    body.checked_add(padded)
        .filter(|&next| next > pos && next <= file_len)
}

fn optional_smpl_loops(
    reader: &dyn ReadAt,
    file_len: u64,
    smpl_loc: Option<(u64, u32)>,
    frames: u64,
) -> Vec<AudioLoop> {
    smpl_loc.map_or_else(Vec::new, |(at, len)| {
        read_smpl_loops(reader, file_len, at, len, frames)
    })
}

/// Parses a RIFF or RF64 WAVE container: `ds64`, `fmt `, `fact`, `data`, and `smpl`.
fn probe_wav(reader: &dyn ReadAt, file_len: u64, is_rf64: bool) -> io::Result<AudioHeader> {
    const EXTENSIBLE_TAIL: [u8; 14] = [0, 0, 0, 0, 0x10, 0, 0x80, 0, 0, 0xAA, 0, 0x38, 0x9B, 0x71];
    ensure_data!(
        &read_arr::<4>(reader, file_len, 8)? == b"WAVE",
        "RIFF/RF64 file is not WAVE"
    );

    let mut pos = 12u64;
    let mut chunks_left = MAX_WAV_PRE_DATA_CHUNKS;
    let (mut rf64_data_size, mut rf64_sample_count) = (None, None);
    let mut fmt_info: Option<(u16, u16, u32, u16, u16)> = None;
    let (mut fact_samples, mut data_bytes, mut smpl_loc) = (None, None, None);

    while chunks_left > 0
        && let Ok([id0, id1, id2, id3, s0, s1, s2, s3]) = read_arr::<8>(reader, file_len, pos)
    {
        chunks_left -= 1;
        let id = [id0, id1, id2, id3];
        let raw_size = u32::from_le_bytes([s0, s1, s2, s3]);
        let body = pos.saturating_add(8);

        let chunk_size: u64 = match &id {
            b"ds64" if is_rf64 => {
                if raw_size >= 28
                    && let Ok(ds64) = read_arr::<28>(reader, file_len, body)
                {
                    rf64_data_size = le64(&ds64, 8);
                    rf64_sample_count = le64(&ds64, 16);
                }
                u64::from(raw_size)
            }
            b"fmt " if fmt_info.is_none() => {
                ensure_data!(raw_size >= 16, "WAV fmt chunk too short");
                let fmt = read_arr::<16>(reader, file_len, body)?;
                let mut tag = le16(&fmt, 0).ok_or_else(|| invalid_data("WAV fmt tag"))?;
                if tag == 0xFFFE {
                    ensure_data!(raw_size >= 40, "WAV extensible fmt chunk too short");
                    let [t0, t1, tail @ ..] = read_arr::<16>(reader, file_len, body + 24)?;
                    ensure_data!(tail == EXTENSIBLE_TAIL, "unsupported WAV subformat GUID");
                    tag = u16::from_le_bytes([t0, t1]);
                }
                let channels = le16(&fmt, 2).ok_or_else(|| invalid_data("WAV channels"))?;
                let sample_rate = le32(&fmt, 4).ok_or_else(|| invalid_data("WAV sample rate"))?;
                let block_align = le16(&fmt, 12).ok_or_else(|| invalid_data("WAV block align"))?;
                let bits = le16(&fmt, 14).ok_or_else(|| invalid_data("WAV bits per sample"))?;
                fmt_info = Some((tag, channels, sample_rate, block_align, bits));
                u64::from(raw_size)
            }
            b"fact" if fact_samples.is_none() => {
                if raw_size >= 4
                    && let Ok(fact) = read_arr::<4>(reader, file_len, body)
                {
                    fact_samples = Some(u32::from_le_bytes(fact));
                }
                u64::from(raw_size)
            }
            b"data" if data_bytes.is_none() => {
                let declared = if is_rf64 && raw_size == u32::MAX {
                    rf64_data_size.unwrap_or(0)
                } else {
                    u64::from(raw_size)
                };
                data_bytes = Some(declared.min(file_len.saturating_sub(body)));
                chunks_left = MAX_METADATA_CHUNKS;
                declared
            }
            b"smpl"
                if smpl_loc.is_none() && u64::from(raw_size) <= file_len.saturating_sub(body) =>
            {
                smpl_loc = Some((body, raw_size));
                u64::from(raw_size)
            }
            _ => u64::from(raw_size),
        };

        let Some(next) = even_chunk_next(body, chunk_size, pos, file_len) else {
            break;
        };
        pos = next;
    }

    let (tag, channels, sample_rate, block_align, bits_per_sample) =
        fmt_info.ok_or_else(|| invalid_data("WAV missing fmt chunk"))?;
    ensure_data!(
        channels > 0 && sample_rate > 0,
        "WAV has zero channels or sample rate"
    );
    if !matches!(tag, 1 | 3) {
        return Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "unsupported WAV codec",
        ));
    }

    let frame_bytes = if block_align > 0 {
        u64::from(block_align)
    } else {
        u64::from(channels).saturating_mul(u64::from(bits_per_sample.div_ceil(8)))
    };
    let fallback = rf64_sample_count.or_else(|| fact_samples.map(u64::from));
    let frames = match data_bytes {
        Some(bytes) => bytes
            .checked_div(frame_bytes)
            .or(fallback)
            .ok_or_else(|| invalid_data("WAV has zero block align"))?,
        None => fallback.ok_or_else(|| invalid_data("WAV missing data chunk"))?,
    };

    Ok(AudioHeader {
        sample_rate,
        channels,
        frames,
        loops: optional_smpl_loops(reader, file_len, smpl_loc, frames),
    })
}

fn read_smpl_loops(
    reader: &dyn ReadAt,
    file_len: u64,
    at: u64,
    len: u32,
    frames: u64,
) -> Vec<AudioLoop> {
    let take = (len as usize).min(SMPL_PREFIX_BYTES);
    let mut buf = [0u8; SMPL_PREFIX_BYTES];
    let Some(slice) = buf.get_mut(..take) else {
        return Vec::new();
    };
    if read_at(reader, file_len, at, slice).is_err() {
        return Vec::new();
    }
    parse_smpl_loops(slice, frames)
}

fn parse_smpl_loops(body: &[u8], frames: u64) -> Vec<AudioLoop> {
    let count = le32(body, 28).unwrap_or(0) as usize;
    (0..count.min(MAX_SCANNED_LOOPS))
        .filter_map(|i| {
            let at = 36 + 24 * i;
            let loop_type = le32(body, at + 4)?;
            let start = u64::from(le32(body, at + 8)?);
            let end = u64::from(le32(body, at + 12)?)
                .saturating_add(1)
                .min(frames);
            let repeats = match le32(body, at + 20)? {
                0 => 0,
                1 => return None,
                plays => plays - 1,
            };
            (loop_type <= 1 && start < end).then_some(AudioLoop {
                start,
                end,
                count: repeats,
                ping_pong: loop_type == 1,
            })
        })
        .take(MAX_INLINE_LOOPS)
        .collect()
}

/// Parses a FLAC container: `STREAMINFO` plus optional `APPLICATION` (`riff`) `smpl` loops.
fn probe_flac(reader: &dyn ReadAt, file_len: u64) -> io::Result<AudioHeader> {
    let mut pos = 4u64;
    let (mut stream_info, mut smpl_loc) = (None, None);

    for _ in 0..MAX_METADATA_CHUNKS {
        let Ok([kind, l0, l1, l2]) = read_arr::<4>(reader, file_len, pos) else {
            break;
        };
        let is_last = (kind & 0x80) != 0;
        let block_type = kind & 0x7F;
        let block_len = u32::from_be_bytes([0, l0, l1, l2]);
        let body = pos.saturating_add(4);
        let Some(next) = body
            .checked_add(u64::from(block_len))
            .filter(|&end| end <= file_len)
        else {
            break;
        };

        if block_type == 0 && block_len >= 34 && stream_info.is_none() {
            let word = u64::from_be_bytes(read_arr::<8>(reader, file_len, body + 10)?);
            stream_info = Some((
                (word >> 44) as u32,
                (((word >> 41) & 0x7) + 1) as u16,
                word & ((1u64 << 36) - 1),
            ));
        } else if block_type == 2
            && block_len >= 12
            && smpl_loc.is_none()
            && let Ok(riff) = read_arr::<12>(reader, file_len, body)
            && riff.starts_with(b"riffsmpl")
        {
            let declared = le32(&riff, 8).unwrap_or(0);
            smpl_loc = Some((body + 12, block_len.saturating_sub(12).min(declared)));
        }

        if is_last {
            break;
        }
        pos = next;
    }

    let (sample_rate, channels, frames) =
        stream_info.ok_or_else(|| invalid_data("FLAC missing STREAMINFO block"))?;
    ensure_data!(
        frames > 0,
        "FLAC sample length is unknown (STREAMINFO sample count is zero)"
    );
    ensure_data!(
        sample_rate > 0 && channels > 0,
        "FLAC has zero sample rate or channels"
    );

    Ok(AudioHeader {
        sample_rate,
        channels,
        frames,
        loops: optional_smpl_loops(reader, file_len, smpl_loc, frames),
    })
}

/// Parses an AIFF or AIFC container: `COMM` plus optional `MARK` and `INST` sustain loops.
fn probe_aiff(reader: &dyn ReadAt, file_len: u64) -> io::Result<AudioHeader> {
    let form_type = read_arr::<4>(reader, file_len, 8)?;
    ensure_data!(
        &form_type == b"AIFF" || &form_type == b"AIFC",
        "FORM container is not AIFF/AIFC"
    );
    let aifc = &form_type == b"AIFC";
    let form_size = u32::from_be_bytes(read_arr::<4>(reader, file_len, 4)?);
    let file_len = file_len.min(8 + u64::from(form_size));

    let mut pos = 12u64;
    let mut chunks_left = MAX_WAV_PRE_DATA_CHUNKS;
    let (mut comm, mut sound_bytes, mut sustain_loop) = (None, None, None);
    let mut markers: Vec<(u16, u64)> = Vec::new();

    while chunks_left > 0
        && let Ok([id0, id1, id2, id3, s0, s1, s2, s3]) = read_arr::<8>(reader, file_len, pos)
    {
        chunks_left -= 1;
        let id = [id0, id1, id2, id3];
        let raw_size = u32::from_be_bytes([s0, s1, s2, s3]);
        let body = pos.saturating_add(8);

        match &id {
            b"COMM" if comm.is_none() => {
                ensure_data!(raw_size >= 18, "AIFF COMM chunk too short");
                if aifc {
                    ensure_data!(raw_size >= 22, "AIFC COMM chunk lacks a codec");
                    let codec = read_arr::<4>(reader, file_len, body + 18)?;
                    if !matches!(&codec, b"NONE" | b"twos" | b"sowt" | b"fl32" | b"FL32") {
                        return Err(io::Error::new(
                            io::ErrorKind::Unsupported,
                            "unsupported AIFC codec",
                        ));
                    }
                }
                let buf = read_arr::<18>(reader, file_len, body)?;
                let channels = be16(&buf, 0).ok_or_else(|| invalid_data("AIFF channels"))?;
                let frames = u64::from(be32(&buf, 2).ok_or_else(|| invalid_data("AIFF frames"))?);
                let rate_bytes: [u8; 10] = buf
                    .get(8..18)
                    .and_then(|s| s.try_into().ok())
                    .ok_or_else(|| invalid_data("AIFF sample rate bytes"))?;
                let sample_rate = parse_ieee_extended(rate_bytes)?;
                let bits = be16(&buf, 6).ok_or_else(|| invalid_data("AIFF sample size"))?;
                let frame_bytes = u64::from(channels) * u64::from(bits.div_ceil(8));
                comm = Some((channels, sample_rate, frames, frame_bytes));
            }
            b"MARK" if markers.is_empty() && raw_size >= 2 => {
                let take = (raw_size as usize).min(MAX_MARK_BYTES);
                if body.saturating_add(take as u64) <= file_len {
                    let mut buf = vec![0u8; take];
                    if read_at(reader, file_len, body, &mut buf).is_ok() {
                        markers = parse_aiff_markers(&buf);
                    }
                }
            }
            b"INST" if sustain_loop.is_none() && raw_size >= 20 => {
                if let Ok(buf) = read_arr::<20>(reader, file_len, body)
                    && let (Some(play_mode), Some(begin_id), Some(end_id)) =
                        (be16(&buf, 8), be16(&buf, 10), be16(&buf, 12))
                    && (play_mode == 1 || play_mode == 2)
                {
                    sustain_loop = Some((play_mode, begin_id, end_id));
                }
            }
            b"SSND" if sound_bytes.is_none() => {
                ensure_data!(raw_size >= 8, "AIFF SSND chunk too short");
                let prefix = read_arr::<8>(reader, file_len, body)?;
                let offset =
                    u64::from(be32(&prefix, 0).ok_or_else(|| invalid_data("AIFF sound offset"))?);
                let payload = u64::from(raw_size).min(file_len - body) - 8;
                sound_bytes = Some(
                    payload
                        .checked_sub(offset)
                        .ok_or_else(|| invalid_data("AIFF sound offset exceeds SSND payload"))?,
                );
                chunks_left = chunks_left.min(MAX_METADATA_CHUNKS);
            }
            _ => {}
        }

        let Some(next) = even_chunk_next(body, u64::from(raw_size), pos, file_len) else {
            break;
        };
        pos = next;
    }

    let (channels, sample_rate, frames, frame_bytes) =
        comm.ok_or_else(|| invalid_data("AIFF missing COMM chunk"))?;
    ensure_data!(
        channels > 0 && sample_rate > 0,
        "AIFF has zero channels or sample rate"
    );
    ensure_data!(
        frame_bytes > 0 && frames * frame_bytes <= sound_bytes.unwrap_or(0),
        "AIFF declared frames exceed available sound data"
    );

    let mut loops = Vec::new();
    if let Some((play_mode, begin_id, end_id)) = sustain_loop {
        let find_marker = |want| {
            markers
                .iter()
                .find_map(|&(id, p)| (id == want).then_some(p))
        };
        if let (Some(start), Some(end)) = (find_marker(begin_id), find_marker(end_id)) {
            let clamped_end = end.min(frames);
            if start < clamped_end {
                loops.push(AudioLoop {
                    start,
                    end: clamped_end,
                    count: 0,
                    ping_pong: play_mode == 2,
                });
            }
        }
    }

    Ok(AudioHeader {
        sample_rate,
        channels,
        frames,
        loops,
    })
}

fn parse_ieee_extended(bytes: [u8; 10]) -> io::Result<u32> {
    let [b0, b1, m0, m1, m2, m3, m4, m5, m6, m7] = bytes;
    let negative = (b0 & 0x80) != 0;
    let exponent = (u16::from(b0 & 0x7F) << 8) | u16::from(b1);
    let mantissa = u64::from_be_bytes([m0, m1, m2, m3, m4, m5, m6, m7]);
    ensure_data!(
        !negative && exponent != 0x7FFF && (exponent != 0 || mantissa != 0),
        "invalid AIFF extended sample rate"
    );
    let value = (mantissa as f64) * 2.0_f64.powi(i32::from(exponent) - 16383 - 63);
    ensure_data!(
        value.is_finite() && (1.0..=f64::from(u32::MAX)).contains(&value),
        "out-of-range AIFF sample rate"
    );
    Ok(value.round() as u32)
}

fn parse_aiff_markers(buf: &[u8]) -> Vec<(u16, u64)> {
    let Some(num_markers) = be16(buf, 0) else {
        return Vec::new();
    };
    let mut out = Vec::with_capacity(usize::from(num_markers).min(64));
    let mut at = 2usize;
    for _ in 0..num_markers {
        let (Some(id), Some(position), Some(&name_len)) =
            (be16(buf, at), be32(buf, at + 2), buf.get(at + 6))
        else {
            break;
        };
        let name_len = usize::from(name_len);
        let pad = usize::from(name_len.is_multiple_of(2));
        let Some(next) = at
            .checked_add(7)
            .and_then(|v| v.checked_add(name_len))
            .and_then(|v| v.checked_add(pad))
            .filter(|&n| n <= buf.len())
        else {
            break;
        };
        out.push((id, u64::from(position)));
        at = next;
    }
    out
}

/// Parses an OGG/Vorbis container: identification header (`\x01vorbis`) and bounded tail scan.
fn probe_ogg_vorbis(reader: &dyn ReadAt, file_len: u64) -> io::Result<AudioHeader> {
    let page_hdr = read_arr::<27>(reader, file_len, 0)?;
    ensure_data!(
        page_hdr.get(4).copied() == Some(0),
        "unsupported Ogg page version"
    );
    let serial = le32(&page_hdr, 14).ok_or_else(|| invalid_data("Ogg serial"))?;
    let n_segments = usize::from(page_hdr.get(26).copied().unwrap_or(0));
    ensure_data!(n_segments > 0, "Ogg BOS page has no segments");

    let mut seg_table = [0u8; 255];
    let seg_slice = seg_table
        .get_mut(..n_segments)
        .ok_or_else(|| invalid_data("Ogg segment table overflow"))?;
    read_at(reader, file_len, 27, seg_slice)?;
    let payload_len: usize = seg_slice.iter().map(|&b| usize::from(b)).sum();
    ensure_data!(
        payload_len >= 30,
        "Ogg Vorbis identification header too short"
    );

    let id_hdr = read_arr::<30>(reader, file_len, 27 + n_segments as u64)?;
    ensure_data!(
        id_hdr.starts_with(b"\x01vorbis"),
        "Ogg stream is not Vorbis"
    );
    ensure_data!(le32(&id_hdr, 7) == Some(0), "unsupported Vorbis version");
    let channels = u16::from(id_hdr.get(11).copied().unwrap_or(0));
    let sample_rate = le32(&id_hdr, 12).ok_or_else(|| invalid_data("Vorbis sample rate"))?;
    ensure_data!(
        channels > 0 && sample_rate > 0,
        "Vorbis has zero channels or sample rate"
    );

    let tail_start = file_len.saturating_sub(OGG_TAIL_SCAN_BYTES);
    let tail_len = (file_len - tail_start) as usize;
    let mut tail = vec![0u8; tail_len];
    read_at(reader, file_len, tail_start, &mut tail)?;

    let frames = (0..=tail_len.saturating_sub(27))
        .rev()
        .filter_map(|pos| tail.get(pos..pos + 27))
        .find_map(|hdr| {
            let ok = hdr.starts_with(b"OggS")
                && hdr.get(4).copied() == Some(0)
                && le32(hdr, 14) == Some(serial);
            let granule = ok.then(|| le64(hdr, 6))?? as i64;
            (granule >= 0).then_some(granule as u64)
        })
        .unwrap_or(0);

    Ok(AudioHeader {
        sample_rate,
        channels,
        frames,
        loops: Vec::new(),
    })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Mp3FrameHeader {
    mpeg1: bool,
    version_bits: u8,
    sample_rate: u32,
    channels: u16,
    samples_per_frame: u64,
    frame_bytes: usize,
    has_crc: bool,
}

impl Mp3FrameHeader {
    fn side_info_len(self) -> usize {
        match (self.mpeg1, self.channels) {
            (true, 1) => 17,
            (true, _) => 32,
            (false, 1) => 9,
            (false, _) => 17,
        }
    }

    fn matches_stream(self, other: Self) -> bool {
        self.version_bits == other.version_bits
            && self.sample_rate == other.sample_rate
            && self.channels == other.channels
    }
}

fn is_mp3_magic(magic: [u8; 4]) -> bool {
    magic.starts_with(b"ID3") || parse_mp3_frame_header(u32::from_be_bytes(magic)).is_some()
}

/// Parses a 32-bit big-endian MPEG-1/2/2.5 Layer III frame header.
fn parse_mp3_frame_header(word: u32) -> Option<Mp3FrameHeader> {
    const BITRATES_MPEG1_L3: [u32; 16] = [
        0, 32, 40, 48, 56, 64, 80, 96, 112, 128, 160, 192, 224, 256, 320, 0,
    ];
    const BITRATES_MPEG2_L3: [u32; 16] = [
        0, 8, 16, 24, 32, 40, 48, 56, 64, 80, 96, 112, 128, 144, 160, 0,
    ];
    const RATES_MPEG1: [u32; 3] = [44_100, 48_000, 32_000];
    const RATES_MPEG2: [u32; 3] = [22_050, 24_000, 16_000];
    const RATES_MPEG25: [u32; 3] = [11_025, 12_000, 8_000];

    if (word >> 21) != 0x7FF {
        return None;
    }
    let version_bits = ((word >> 19) & 0x3) as u8;
    let layer_bits = (word >> 17) & 0x3;
    // Layer III only (matches `symphonia` `mp3` feature).
    if layer_bits != 0b01 || version_bits == 0b01 {
        return None;
    }
    let has_crc = ((word >> 16) & 0x1) == 0;
    let bitrate_idx = ((word >> 12) & 0xF) as usize;
    let rate_idx = ((word >> 10) & 0x3) as usize;
    let padding = ((word >> 9) & 0x1) as usize;
    let channel_mode = (word >> 6) & 0x3;

    let mpeg1 = version_bits == 0b11;
    let bitrate_kbps = if mpeg1 {
        *BITRATES_MPEG1_L3.get(bitrate_idx)?
    } else {
        *BITRATES_MPEG2_L3.get(bitrate_idx)?
    };
    if bitrate_kbps == 0 {
        return None;
    }
    let sample_rate = match version_bits {
        0b11 => *RATES_MPEG1.get(rate_idx)?,
        0b10 => *RATES_MPEG2.get(rate_idx)?,
        0b00 => *RATES_MPEG25.get(rate_idx)?,
        _ => return None,
    };
    let channels = if channel_mode == 0b11 { 1 } else { 2 };
    let (samples_per_frame, factor) = if mpeg1 {
        (1152u64, 144u64)
    } else {
        (576u64, 72u64)
    };
    let frame_bytes =
        ((factor * u64::from(bitrate_kbps) * 1000) / u64::from(sample_rate)) as usize + padding;
    if frame_bytes < 4 {
        return None;
    }
    Some(Mp3FrameHeader {
        mpeg1,
        version_bits,
        sample_rate,
        channels,
        samples_per_frame,
        frame_bytes,
        has_crc,
    })
}

fn skip_id3v2_tags(reader: &dyn ReadAt, file_len: u64) -> io::Result<u64> {
    let mut pos = 0u64;
    for _ in 0..MAX_ID3V2_TAGS {
        if pos.saturating_add(10) > file_len {
            break;
        }
        let hdr = read_arr::<10>(reader, file_len, pos)?;
        if !hdr.starts_with(b"ID3") {
            break;
        }
        let [_, _, _, ver_maj, ver_min, flags, s0, s1, s2, s3] = hdr;
        ensure_data!(
            ver_maj < 0xFF && ver_min < 0xFF && (s0 | s1 | s2 | s3) & 0x80 == 0,
            "invalid ID3v2 header"
        );
        let body =
            (u64::from(s0) << 21) | (u64::from(s1) << 14) | (u64::from(s2) << 7) | u64::from(s3);
        let footer = if (flags & 0x10) != 0 { 10u64 } else { 0 };
        let next = pos
            .checked_add(10)
            .and_then(|p| p.checked_add(body))
            .and_then(|p| p.checked_add(footer))
            .ok_or_else(|| invalid_data("ID3v2 tag size overflow"))?;
        ensure_data!(next <= file_len, "ID3v2 tag extends past EOF");
        pos = next;
    }
    Ok(pos)
}

fn has_id3v1_trailer(reader: &dyn ReadAt, file_len: u64, min_end: u64) -> bool {
    if file_len < 128 || file_len - 128 < min_end {
        return false;
    }
    read_arr::<3>(reader, file_len, file_len - 128).is_ok_and(|tag| &tag == b"TAG")
}

fn parse_mp3_xing_frames(frame: &[u8], hdr: Mp3FrameHeader) -> Option<u32> {
    let base = 4 + hdr.side_info_len();
    let offsets = if hdr.has_crc {
        [base, base + 2]
    } else {
        [base, base]
    };
    for off in offsets {
        let Some(tag) = frame.get(off..off + 4) else {
            continue;
        };
        if tag != b"Xing" && tag != b"Info" {
            continue;
        }
        let flags = be32(frame, off + 4)?;
        if (flags & 0x1) != 0 {
            return be32(frame, off + 8);
        }
    }
    None
}

fn parse_mp3_vbri_frames(frame: &[u8]) -> Option<u32> {
    if frame.get(36..40) != Some(b"VBRI".as_slice()) {
        return None;
    }
    be32(frame, 50)
}

/// Parses an MP3 stream (optional ID3v2 prefix, MPEG Layer III sync, Xing/Info/VBRI or CBR estimate).
fn probe_mp3(reader: &dyn ReadAt, file_len: u64) -> io::Result<AudioHeader> {
    let start = skip_id3v2_tags(reader, file_len)?;
    let scan_len = file_len.saturating_sub(start).min(MAX_MP3_SYNC_SCAN as u64) as usize;
    ensure_data!(scan_len >= 4, "truncated MP3 stream");
    let mut scan = vec![0u8; scan_len];
    read_at(reader, file_len, start, &mut scan)?;

    let mut found: Option<(u64, Mp3FrameHeader)> = None;
    for i in 0..=scan_len.saturating_sub(4) {
        if scan.get(i).copied() != Some(0xFF) {
            continue;
        }
        let Some(word) = be32(&scan, i) else {
            continue;
        };
        let Some(hdr) = parse_mp3_frame_header(word) else {
            continue;
        };
        let frame_pos = start + i as u64;
        let next_pos = frame_pos.saturating_add(hdr.frame_bytes as u64);
        if next_pos > file_len {
            continue;
        }
        // Strict sync validation: when bytes follow the first frame (and are not an ID3v1 trailer),
        // require a matching MPEG Layer III header immediately after frame 1.
        let id3v1_starts_here = file_len.saturating_sub(next_pos) == 128
            && read_arr::<3>(reader, file_len, next_pos).is_ok_and(|t| &t == b"TAG");
        if next_pos.saturating_add(4) <= file_len && !id3v1_starts_here {
            let next_word = if let Some(w) = be32(&scan, i + hdr.frame_bytes) {
                w
            } else {
                u32::from_be_bytes(read_arr::<4>(reader, file_len, next_pos)?)
            };
            let Some(next_hdr) = parse_mp3_frame_header(next_word) else {
                continue;
            };
            if !hdr.matches_stream(next_hdr) {
                continue;
            }
        }
        found = Some((frame_pos, hdr));
        break;
    }

    let (first_pos, first_hdr) =
        found.ok_or_else(|| invalid_data("no valid MP3 frame header found"))?;
    let mut first_frame = vec![0u8; first_hdr.frame_bytes];
    read_at(reader, file_len, first_pos, &mut first_frame)?;

    let tag_mpeg_frames = parse_mp3_xing_frames(&first_frame, first_hdr)
        .or_else(|| parse_mp3_vbri_frames(&first_frame));

    let frames = if let Some(mpeg_frames) = tag_mpeg_frames {
        ensure_data!(mpeg_frames > 0, "MP3 VBR header declares zero frames");
        u64::from(mpeg_frames)
            .checked_mul(first_hdr.samples_per_frame)
            .ok_or_else(|| invalid_data("MP3 frame count overflow"))?
    } else {
        let min_end = first_pos.saturating_add(first_hdr.frame_bytes as u64);
        let audio_end = if has_id3v1_trailer(reader, file_len, min_end) {
            file_len - 128
        } else {
            file_len
        };
        let audio_bytes = audio_end.saturating_sub(first_pos);
        let mut cursor = first_pos;
        let mut counted_frames = 0u64;
        let mut counted_bytes = 0u64;
        while counted_frames < MAX_MP3_ESTIMATE_FRAMES as u64
            && counted_bytes < MAX_MP3_ESTIMATE_BYTES as u64
            && cursor.saturating_add(4) <= audio_end
        {
            let word = u32::from_be_bytes(read_arr::<4>(reader, file_len, cursor)?);
            let Some(hdr) = parse_mp3_frame_header(word) else {
                break;
            };
            if !first_hdr.matches_stream(hdr)
                || cursor.saturating_add(hdr.frame_bytes as u64) > audio_end
            {
                break;
            }
            counted_frames += 1;
            counted_bytes += hdr.frame_bytes as u64;
            cursor += hdr.frame_bytes as u64;
        }
        let est_mpeg_frames = if cursor >= audio_end {
            counted_frames
        } else if counted_bytes > 0 {
            ((u128::from(audio_bytes) * u128::from(counted_frames)) / u128::from(counted_bytes))
                as u64
        } else {
            1
        };
        est_mpeg_frames
            .max(1)
            .checked_mul(first_hdr.samples_per_frame)
            .ok_or_else(|| invalid_data("MP3 frame count overflow"))?
    };

    ensure_data!(
        frames > 0 && frames <= MAX_MP3_FRAMES,
        "MP3 frame count out of bounds"
    );
    let max_plausible = file_len
        .saturating_mul(MAX_MP3_FRAMES_PER_BYTE)
        .saturating_add(MP3_FRAME_SLACK);
    ensure_data!(
        frames <= max_plausible,
        "MP3 declared frames exceed plausible compression ratio"
    );

    Ok(AudioHeader {
        sample_rate: first_hdr.sample_rate,
        channels: first_hdr.channels,
        frames,
        loops: Vec::new(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn build_wav(
        channels: u16,
        sample_rate: u32,
        frames: u32,
        loops: &[(u32, u32, u32, u32)],
    ) -> Vec<u8> {
        let block_align = channels * 2;
        let data_len = frames * u32::from(block_align);
        let mut wav = b"RIFF\0\0\0\0WAVEfmt ".to_vec();
        wav.extend(16u32.to_le_bytes());
        wav.extend(1u16.to_le_bytes()); // PCM
        wav.extend(channels.to_le_bytes());
        wav.extend(sample_rate.to_le_bytes());
        wav.extend((sample_rate * u32::from(block_align)).to_le_bytes());
        wav.extend(block_align.to_le_bytes());
        wav.extend(16u16.to_le_bytes());
        wav.extend(b"data");
        wav.extend(data_len.to_le_bytes());
        wav.resize(wav.len() + data_len as usize, 0);

        if !loops.is_empty() {
            let mut body = vec![0u8; 36];
            body[28..32].copy_from_slice(&(loops.len() as u32).to_le_bytes());
            for (i, &(loop_type, start, end, play_count)) in loops.iter().enumerate() {
                for word in [i as u32, loop_type, start, end, 0, play_count] {
                    body.extend(word.to_le_bytes());
                }
            }
            wav.extend(b"smpl");
            wav.extend((body.len() as u32).to_le_bytes());
            wav.extend(body);
        }

        let riff_size = (wav.len() - 8) as u32;
        wav[4..8].copy_from_slice(&riff_size.to_le_bytes());
        wav
    }

    fn build_flac(channels: u16, sample_rate: u32, frames: u64, with_smpl: bool) -> Vec<u8> {
        let packed: u64 = (u64::from(sample_rate) << 44)
            | (u64::from(channels - 1) << 41)
            | (15u64 << 36)
            | (frames & ((1u64 << 36) - 1));
        let mut flac = b"fLaC".to_vec();
        flac.push(if with_smpl { 0x00 } else { 0x80 }); // STREAMINFO
        flac.extend([0, 0, 34]);
        flac.extend([0u8; 10]);
        flac.extend(packed.to_be_bytes());
        flac.extend([0u8; 16]);

        if with_smpl {
            let mut smpl = vec![0u8; 36];
            smpl[28..32].copy_from_slice(&1u32.to_le_bytes());
            for word in [0u32, 0, 100, 499, 0, 0] {
                smpl.extend(word.to_le_bytes());
            }
            let mut app = b"riffsmpl".to_vec();
            app.extend((smpl.len() as u32).to_le_bytes());
            app.extend(smpl);
            flac.push(0x82); // last block, APPLICATION
            let len_bytes = (app.len() as u32).to_be_bytes();
            flac.extend(&len_bytes[1..]);
            flac.extend(app);
        }
        flac
    }

    fn encode_ieee_extended_44100() -> [u8; 10] {
        // 44100 = 0xAC44, exponent = 16383 + 15 = 0x400E, mantissa = 0xAC44 << 48
        [0x40, 0x0E, 0xAC, 0x44, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00]
    }

    fn build_aiff(channels: u16, frames: u32, with_loop: bool) -> Vec<u8> {
        let mut body = b"AIFF".to_vec();
        // COMM chunk
        body.extend(b"COMM");
        body.extend(18u32.to_be_bytes());
        body.extend(channels.to_be_bytes());
        body.extend(frames.to_be_bytes());
        body.extend(16u16.to_be_bytes());
        body.extend(encode_ieee_extended_44100());

        if with_loop {
            // MARK chunk with 2 markers (ids 1 and 2)
            let mut mark = Vec::new();
            mark.extend(2u16.to_be_bytes());
            // marker 1 at frame 200, name "start" (len 5, odd -> 0 pad)
            mark.extend(1u16.to_be_bytes());
            mark.extend(200u32.to_be_bytes());
            mark.push(5);
            mark.extend(b"start");
            // marker 2 at frame 800, name "end!" (len 4, even -> 1 pad)
            mark.extend(2u16.to_be_bytes());
            mark.extend(800u32.to_be_bytes());
            mark.push(4);
            mark.extend(b"end!");
            mark.push(0);

            body.extend(b"MARK");
            body.extend((mark.len() as u32).to_be_bytes());
            body.extend(&mark);
            if mark.len() % 2 == 1 {
                body.push(0);
            }

            // INST chunk (20 bytes): ping-pong sustain loop from marker 1 to marker 2
            let mut inst = [0u8; 20];
            inst[8..10].copy_from_slice(&2u16.to_be_bytes()); // ping-pong
            inst[10..12].copy_from_slice(&1u16.to_be_bytes());
            inst[12..14].copy_from_slice(&2u16.to_be_bytes());
            body.extend(b"INST");
            body.extend(20u32.to_be_bytes());
            body.extend(inst);
        }

        let data_bytes = frames * u32::from(channels) * 2;
        body.extend(b"SSND");
        body.extend((8 + data_bytes).to_be_bytes());
        body.resize(body.len() + 8 + data_bytes as usize, 0);

        let mut aiff = b"FORM".to_vec();
        aiff.extend((body.len() as u32).to_be_bytes());
        aiff.extend(body);
        aiff
    }

    fn build_ogg_vorbis(channels: u8, sample_rate: u32, total_frames: u64) -> Vec<u8> {
        let serial = 0x1234_5678u32;
        let mut ogg = Vec::new();
        // Page 0: BOS with Vorbis identification header
        ogg.extend(b"OggS");
        ogg.push(0); // version
        ogg.push(0x02); // BOS
        ogg.extend(0i64.to_le_bytes()); // granule
        ogg.extend(serial.to_le_bytes());
        ogg.extend(0u32.to_le_bytes()); // seq
        ogg.extend(0u32.to_le_bytes()); // crc
        ogg.push(1); // 1 segment
        ogg.push(30); // 30-byte payload
        // Vorbis ID header
        ogg.extend(b"\x01vorbis");
        ogg.extend(0u32.to_le_bytes()); // vorbis version 0
        ogg.push(channels);
        ogg.extend(sample_rate.to_le_bytes());
        ogg.extend([0u8; 14]); // bitrates + blocksize + framing

        // Page 1: EOS with granule position = total_frames
        ogg.extend(b"OggS");
        ogg.push(0);
        ogg.push(0x04); // EOS
        ogg.extend((total_frames as i64).to_le_bytes());
        ogg.extend(serial.to_le_bytes());
        ogg.extend(1u32.to_le_bytes());
        ogg.extend(0u32.to_le_bytes());
        ogg.push(1);
        ogg.push(4);
        ogg.extend([0u8; 4]);
        ogg
    }

    #[test]
    fn sample_pool_probes_and_caches_the_registered_region() {
        use crate::{Notes, builder::SamplePool};

        let first = build_wav(1, 44_100, 100, &[]);
        let second = build_wav(2, 48_000, 900, &[]);
        let file = std::env::temp_dir().join(format!("kontra-regions-{}.wav", std::process::id()));
        std::fs::write(&file, [&first[..], &second[..]].concat()).unwrap();

        let mut pool = SamplePool::new();
        let mut notes = Notes::default();
        let (whole, header) = pool.add("whole", &file, &mut notes);
        assert_eq!(header.unwrap().frames, 100);
        let offset = first.len() as u64;
        let len = Some(second.len() as u64);
        let (slice, header) = pool.add_slice("second", &file, offset, len, &mut notes);
        assert_eq!(header.unwrap().frames, 900);
        assert_ne!(slice, whole);
        assert_eq!(pool.samples()[slice].frames, 900);
        assert_eq!(pool.samples()[slice].rate, 48_000);
        assert_eq!(
            pool.add_slice("again", &file, offset, len, &mut notes).0,
            slice
        );
        assert!(
            pool.add_slice("truncated", &file, offset, Some(12), &mut notes)
                .1
                .is_none()
        );
        std::fs::remove_file(file).unwrap();
    }

    #[test]
    fn rejects_block_compressed_wav_even_with_a_fact_count() {
        let mut wav = build_wav(1, 44_100, 16, &[]);
        wav[20..22].copy_from_slice(&0x11u16.to_le_bytes()); // IMA ADPCM
        wav[32..34].copy_from_slice(&16u16.to_le_bytes());
        wav.splice(36..36, b"fact\x04\0\0\0\xE8\x03\0\0".iter().copied());
        let size = (wav.len() - 8) as u32;
        wav[4..8].copy_from_slice(&size.to_le_bytes());
        assert_eq!(
            probe_bytes(&wav).unwrap_err().kind(),
            io::ErrorKind::Unsupported
        );
    }

    #[test]
    fn flac_with_unknown_length_reports_an_error() {
        let err = probe_bytes(&build_flac(1, 44_100, 0, false)).unwrap_err();
        assert!(err.to_string().contains("FLAC sample length is unknown"));
    }

    #[test]
    fn probes_wav_with_smpl_loops() {
        let wav = build_wav(2, 48_000, 2_000, &[(0, 100, 499, 0), (1, 600, 999, 3)]);
        let hdr = probe_bytes(&wav).unwrap();
        assert_eq!(hdr.sample_rate, 48_000);
        assert_eq!(hdr.channels, 2);
        assert_eq!(hdr.frames, 2_000);
        assert_eq!(
            hdr.loops,
            vec![
                AudioLoop {
                    start: 100,
                    end: 500,
                    count: 0,
                    ping_pong: false,
                },
                AudioLoop {
                    start: 600,
                    end: 1000,
                    count: 2,
                    ping_pong: true,
                },
            ]
        );
    }

    #[test]
    fn probes_rf64_wav() {
        let mut wav = b"RF64\xFF\xFF\xFF\xFFWAVE".to_vec();
        // ds64 chunk: riff_size=0, data_size=4000, sample_count=1000
        wav.extend(b"ds64");
        wav.extend(28u32.to_le_bytes());
        wav.extend(0u64.to_le_bytes());
        wav.extend(4000u64.to_le_bytes());
        wav.extend(1000u64.to_le_bytes());
        wav.extend(0u32.to_le_bytes());
        // fmt chunk: stereo 44100 16-bit
        wav.extend(b"fmt ");
        wav.extend(16u32.to_le_bytes());
        wav.extend(1u16.to_le_bytes());
        wav.extend(2u16.to_le_bytes());
        wav.extend(44_100u32.to_le_bytes());
        wav.extend(176_400u32.to_le_bytes());
        wav.extend(4u16.to_le_bytes());
        wav.extend(16u16.to_le_bytes());
        // data chunk with 0xFFFFFFFF size marker
        wav.extend(b"data");
        wav.extend(u32::MAX.to_le_bytes());
        wav.resize(wav.len() + 4000, 0);

        let hdr = probe_bytes(&wav).unwrap();
        assert_eq!(hdr.sample_rate, 44_100);
        assert_eq!(hdr.channels, 2);
        assert_eq!(hdr.frames, 1000);
    }

    #[test]
    fn probes_flac_and_embedded_riff_smpl() {
        let flac = build_flac(2, 96_000, 48_000, true);
        let hdr = probe_bytes(&flac).unwrap();
        assert_eq!(hdr.sample_rate, 96_000);
        assert_eq!(hdr.channels, 2);
        assert_eq!(hdr.frames, 48_000);
        assert_eq!(
            hdr.loops,
            vec![AudioLoop {
                start: 100,
                end: 500,
                count: 0,
                ping_pong: false,
            }]
        );
    }

    #[test]
    fn rejects_aiff_frames_not_backed_by_sound_data() {
        let mut aiff = build_aiff(2, 4, false);
        let ssnd_offset = 12 + 8 + 18 + 8;
        aiff[ssnd_offset..ssnd_offset + 4].copy_from_slice(&4u32.to_be_bytes());
        // The leading four bytes are offset padding, leaving exactly three frames.
        let err = probe_bytes(&aiff).unwrap_err();
        assert!(err.to_string().contains("declared frames exceed"));
        aiff[22..26].copy_from_slice(&3u32.to_be_bytes());
        assert_eq!(probe_bytes(&aiff).unwrap().frames, 3);
        let err = probe_bytes(&aiff[..aiff.len() - 1]).unwrap_err();
        assert!(err.to_string().contains("declared frames exceed"));
    }

    #[test]
    fn probes_aiff_with_ieee_extended_rate_and_inst_mark_loop() {
        let aiff = build_aiff(2, 4_096, true);
        let hdr = probe_bytes(&aiff).unwrap();
        assert_eq!(hdr.sample_rate, 44_100);
        assert_eq!(hdr.channels, 2);
        assert_eq!(hdr.frames, 4_096);
        assert_eq!(
            hdr.loops,
            vec![AudioLoop {
                start: 200,
                end: 800,
                count: 0,
                ping_pong: true,
            }]
        );
    }

    #[test]
    fn probes_ogg_vorbis_and_tail_granule() {
        let ogg = build_ogg_vorbis(2, 48_000, 123_456);
        let hdr = probe_bytes(&ogg).unwrap();
        assert_eq!(hdr.sample_rate, 48_000);
        assert_eq!(hdr.channels, 2);
        assert_eq!(hdr.frames, 123_456);
        assert!(hdr.loops.is_empty());
    }

    #[test]
    fn rejects_truncated_and_invalid_headers() {
        assert!(probe_bytes(b"").is_err());
        assert!(probe_bytes(b"NOPE12345678").is_err());
        assert!(probe_bytes(b"RIFF\x04\x00\x00\x00AVI ").is_err());
        assert!(probe_bytes(b"fLaC\x80\x00\x00\x04\x00\x00\x00\x00").is_err());
        assert!(probe_bytes(b"FORM\x00\x00\x00\x04AIFF").is_err());
        assert!(probe_bytes(b"OggS\x00\x02").is_err());
    }

    #[test]
    fn to_ir_loop_converts_repeats_to_total_passes() {
        let inf = AudioLoop {
            start: 10,
            end: 20,
            count: 0,
            ping_pong: false,
        }
        .to_ir_loop(false);
        assert_eq!(inf.count, 0);

        let finite = AudioLoop {
            start: 10,
            end: 20,
            count: 2,
            ping_pong: true,
        }
        .to_ir_loop(true);
        assert_eq!(finite.count, 3);
        assert!(finite.alternating);
        assert!(finite.until_release);
    }

    #[test]
    fn probe_read_at_skips_flac_padding_and_wav_audio_payload() {
        use std::cell::Cell;

        struct CheckedSlice<'a> {
            bytes: &'a [u8],
            forbid: std::ops::Range<u64>,
            reads: Cell<usize>,
        }

        impl ReadAt for CheckedSlice<'_> {
            fn read_at(&self, offset: u64, buf: &mut [u8]) -> io::Result<usize> {
                self.reads.set(self.reads.get() + 1);
                let end = offset + buf.len() as u64;
                assert!(
                    end <= self.forbid.start || offset >= self.forbid.end,
                    "read overlapped forbidden range {offset}..{end} vs {:?}",
                    self.forbid
                );
                self.bytes.read_at(offset, buf)
            }
        }

        // FLAC with 65 KiB padding before riff/smpl block
        let mut flac = build_flac(2, 48_000, 12_345, false);
        flac[4] = 0x00; // STREAMINFO is no longer last
        let padding: u32 = 65_536;
        flac.push(1); // PADDING
        flac.extend(&padding.to_be_bytes()[1..]);
        let pad_start = flac.len() as u64;
        let pad_end = pad_start + u64::from(padding);
        flac.resize(pad_end as usize, 0);
        let mut smpl = vec![0u8; 36];
        smpl[28..32].copy_from_slice(&1u32.to_le_bytes());
        for word in [0u32, 0, 100, 199, 0, 0] {
            smpl.extend(word.to_le_bytes());
        }
        let mut app = b"riffsmpl".to_vec();
        app.extend((smpl.len() as u32).to_le_bytes());
        app.extend(smpl);
        flac.push(0x82);
        flac.extend(&(app.len() as u32).to_be_bytes()[1..]);
        flac.extend(app);

        let reader = CheckedSlice {
            bytes: &flac,
            forbid: pad_start..pad_end,
            reads: Cell::new(0),
        };
        let hdr = probe_read_at(&reader, flac.len() as u64).unwrap();
        assert_eq!(
            (hdr.channels, hdr.sample_rate, hdr.frames),
            (2, 48_000, 12_345)
        );
        assert_eq!(hdr.loops.len(), 1);
        assert_eq!(
            (hdr.loops[0].start, hdr.loops[0].end, hdr.loops[0].count),
            (100, 200, 0)
        );

        // WAV with 80 KiB audio data skipped before smpl chunk
        let wav = build_wav(
            2,
            48_000,
            20_000,
            &[(0, 100, 199, 1), (0, 200, 299, 2), (0, 300, 399, 0)],
        );
        let audio_start = 44u64;
        let audio_end = audio_start + 80_000;
        let reader = CheckedSlice {
            bytes: &wav,
            forbid: audio_start..audio_end,
            reads: Cell::new(0),
        };
        let hdr = probe_read_at(&reader, wav.len() as u64).unwrap();
        assert_eq!(hdr.frames, 20_000);
        let ir_counts: Vec<_> = hdr
            .loops
            .iter()
            .map(|l| (l.start, l.to_ir_loop(false).count))
            .collect();
        assert_eq!(ir_counts, [(200, 2), (300, 0)]);
    }

    #[test]
    fn probe_read_at_caps_metadata_chunk_reads() {
        use std::cell::Cell;

        struct CountingSlice<'a>(&'a [u8], Cell<usize>);
        impl ReadAt for CountingSlice<'_> {
            fn read_at(&self, offset: u64, buf: &mut [u8]) -> io::Result<usize> {
                self.1.set(self.1.get() + 1);
                self.0.read_at(offset, buf)
            }
        }

        let mut flac = build_flac(2, 48_000, 12_345, false);
        flac[4] = 0x00;
        flac.extend(b"\x01\x00\x00\x00".repeat(1024));
        flac.extend(b"\x81\x00\x00\x00");
        let counter = CountingSlice(&flac, Cell::new(0));
        let hdr = probe_read_at(&counter, flac.len() as u64).unwrap();
        assert_eq!(hdr.frames, 12_345);
        assert!(counter.1.get() <= 260, "made {} reads", counter.1.get());
    }

    fn build_mp3_frame(
        version_bits: u8,
        bitrate_idx: u8,
        rate_idx: u8,
        padding: bool,
        channel_mode: u8,
        has_crc: bool,
    ) -> Vec<u8> {
        let word: u32 = (0x7FF << 21)
            | (u32::from(version_bits) << 19)
            | (0b01 << 17) // Layer III
            | (u32::from(!has_crc) << 16)
            | (u32::from(bitrate_idx) << 12)
            | (u32::from(rate_idx) << 10)
            | (u32::from(padding) << 9)
            | (u32::from(channel_mode) << 6);
        let parsed = parse_mp3_frame_header(word).expect("valid synthetic MP3 header");
        let mut frame = vec![0u8; parsed.frame_bytes];
        frame[..4].copy_from_slice(&word.to_be_bytes());
        frame
    }

    fn build_id3v2(payload_len: usize, with_footer: bool) -> Vec<u8> {
        let flags = if with_footer { 0x10 } else { 0x00 };
        let version = if with_footer { 4u8 } else { 3u8 };
        let mut tag = Vec::with_capacity(10 + payload_len + if with_footer { 10 } else { 0 });
        tag.extend(b"ID3");
        tag.push(version);
        tag.push(0);
        tag.push(flags);
        tag.push(((payload_len >> 21) & 0x7F) as u8);
        tag.push(((payload_len >> 14) & 0x7F) as u8);
        tag.push(((payload_len >> 7) & 0x7F) as u8);
        tag.push((payload_len & 0x7F) as u8);
        tag.resize(10 + payload_len, 0x20);
        if with_footer {
            tag.extend(b"3DI");
            tag.extend(&tag[3..10].to_vec());
        }
        tag
    }

    #[test]
    fn probes_mp3_id3v2_cbr_and_id3v1_trailer() {
        // Matches Gong 2/*.mp3 structure: ID3v2.3 + MPEG-1 Layer III 320 kbps 44.1 kHz Joint Stereo + ID3v1.
        let mut mp3 = build_id3v2(4248, false);
        for _ in 0..4 {
            mp3.extend(build_mp3_frame(0b11, 14, 0, false, 0b01, false));
        }
        let mut id3v1 = vec![0u8; 128];
        id3v1[..3].copy_from_slice(b"TAG");
        mp3.extend(id3v1);

        let hdr = probe_bytes(&mp3).unwrap();
        assert_eq!(hdr.sample_rate, 44_100);
        assert_eq!(hdr.channels, 2);
        assert_eq!(hdr.frames, 4 * 1152);
        assert!(hdr.loops.is_empty());
    }

    #[test]
    fn probes_mp3_vbr_xing_and_vbri_and_mpeg2_mono() {
        // ID3v2.4 with footer + Xing header declaring 25 MPEG-1 frames (28,800 samples).
        let mut xing_mp3 = build_id3v2(64, true);
        let mut xing_frame = build_mp3_frame(0b11, 9, 1, false, 0b00, false); // 48 kHz stereo
        let off = 4 + 32;
        xing_frame[off..off + 4].copy_from_slice(b"Xing");
        xing_frame[off + 4..off + 8].copy_from_slice(&1u32.to_be_bytes());
        xing_frame[off + 8..off + 12].copy_from_slice(&25u32.to_be_bytes());
        xing_mp3.extend(&xing_frame);
        xing_mp3.extend(build_mp3_frame(0b11, 9, 1, false, 0b00, false));
        let hdr = probe_bytes(&xing_mp3).unwrap();
        assert_eq!(
            (hdr.sample_rate, hdr.channels, hdr.frames),
            (48_000, 2, 25 * 1152)
        );

        // Raw MPEG-1 stereo with VBRI tag declaring 12 frames.
        let mut vbri_frame = build_mp3_frame(0b11, 9, 0, false, 0b00, false);
        vbri_frame[36..40].copy_from_slice(b"VBRI");
        vbri_frame[50..54].copy_from_slice(&12u32.to_be_bytes());
        let mut vbri_mp3 = vbri_frame;
        vbri_mp3.extend(build_mp3_frame(0b11, 9, 0, false, 0b00, false));
        let hdr = probe_bytes(&vbri_mp3).unwrap();
        assert_eq!(
            (hdr.sample_rate, hdr.channels, hdr.frames),
            (44_100, 2, 12 * 1152)
        );

        // Raw MPEG-2 Layer III mono (22,050 Hz, 576 samples/frame), no ID3v2.
        let mut mpeg2 = Vec::new();
        for _ in 0..3 {
            mpeg2.extend(build_mp3_frame(0b10, 8, 0, false, 0b11, false));
        }
        let hdr = probe_bytes(&mpeg2).unwrap();
        assert_eq!(
            (hdr.sample_rate, hdr.channels, hdr.frames),
            (22_050, 1, 3 * 576)
        );
    }

    #[test]
    fn rejects_hostile_and_corrupt_mp3_headers() {
        // Hostile Xing header claiming u32::MAX frames (~4.9 trillion samples) in a tiny file.
        let mut hostile = build_mp3_frame(0b11, 9, 0, false, 0b00, false);
        let off = 4 + 32;
        hostile[off..off + 4].copy_from_slice(b"Xing");
        hostile[off + 4..off + 8].copy_from_slice(&1u32.to_be_bytes());
        hostile[off + 8..off + 12].copy_from_slice(&u32::MAX.to_be_bytes());
        hostile.extend(build_mp3_frame(0b11, 9, 0, false, 0b00, false));
        assert_eq!(
            probe_bytes(&hostile).unwrap_err().kind(),
            io::ErrorKind::InvalidData
        );

        // Zero frames declared in Xing header.
        let mut zero_xing = build_mp3_frame(0b11, 9, 0, false, 0b00, false);
        zero_xing[off..off + 4].copy_from_slice(b"Info");
        zero_xing[off + 4..off + 8].copy_from_slice(&1u32.to_be_bytes());
        zero_xing[off + 8..off + 12].copy_from_slice(&0u32.to_be_bytes());
        assert_eq!(
            probe_bytes(&zero_xing).unwrap_err().kind(),
            io::ErrorKind::InvalidData
        );

        // ID3v2 followed by non-MP3 junk.
        let mut id3_junk = build_id3v2(32, false);
        id3_junk.extend(b"NOT_AN_MP3_STREAM_AT_ALL_1234567890");
        assert!(probe_bytes(&id3_junk).is_err());

        // Invalid synchsafe ID3v2 size byte (MSB set).
        assert!(probe_bytes(b"ID3\x03\x00\x00\x80\x00\x00\x00\xff\xfb\x90\x00").is_err());

        // Reserved MPEG version (0b01), reserved sample rate (0b11), free bitrate (0), Layer II.
        assert!(parse_mp3_frame_header(0xFFEB_9000).is_none()); // version=01
        assert!(parse_mp3_frame_header(0xFFFB_9C00).is_none()); // rate=11
        assert!(parse_mp3_frame_header(0xFFFB_0000).is_none()); // bitrate=0
        assert!(parse_mp3_frame_header(0xFFFD_9000).is_none()); // Layer II

        // False sync bytes followed by random garbage (fails strict 2nd-frame sync check).
        let mut false_sync = build_mp3_frame(0b11, 9, 0, false, 0b00, false);
        false_sync.extend([0x12, 0x34, 0x56, 0x78, 0x9A, 0xBC]);
        assert!(probe_bytes(&false_sync).is_err());
    }

    #[test]
    fn probe_mp3_does_not_read_middle_of_large_cbr_file() {
        use std::cell::Cell;
        use std::ops::Range;

        struct CheckedSlice<'a> {
            bytes: &'a [u8],
            forbid: Range<u64>,
            reads: Cell<usize>,
        }
        impl ReadAt for CheckedSlice<'_> {
            fn read_at(&self, offset: u64, buf: &mut [u8]) -> io::Result<usize> {
                self.reads.set(self.reads.get() + 1);
                let end = offset + buf.len() as u64;
                assert!(
                    end <= self.forbid.start || offset >= self.forbid.end,
                    "read {offset}..{end} touched forbidden middle {:?}",
                    self.forbid
                );
                self.bytes.read_at(offset, buf)
            }
        }

        let mut mp3 = build_id3v2(256, false);
        let frame = build_mp3_frame(0b11, 14, 0, false, 0b01, false); // 1044 bytes
        for _ in 0..100 {
            mp3.extend(&frame);
        }
        let forbid = 30_000u64..80_000u64;
        let reader = CheckedSlice {
            bytes: &mp3,
            forbid,
            reads: Cell::new(0),
        };
        let hdr = probe_read_at(&reader, mp3.len() as u64).unwrap();
        assert_eq!(
            (hdr.sample_rate, hdr.channels, hdr.frames),
            (44_100, 2, 100 * 1152)
        );
    }
}
