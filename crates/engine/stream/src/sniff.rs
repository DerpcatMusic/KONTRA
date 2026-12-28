//! What a sample file holds, read from its header: WAV, AIFF/AIFC, FLAC,
//! Ogg/Vorbis, MP3, Toontrack `ttpw`, or an external codec registered via
//! [`crate::SampleCodecRegistry`].
//! Formats only say where the bytes are; the codec is the file's own.

use std::io;

/// A stored PCM layout.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Pcm {
    pub bits: u8,
    pub float: bool,
    pub big_endian: bool,
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Layout {
    /// Interleaved PCM at `offset..offset + len` of the region.
    Pcm {
        offset: u64,
        len: u64,
        channels: u8,
        pcm: Pcm,
        /// Frames per second; 0 when the header does not say.
        rate: u32,
    },
    /// A FLAC stream from the start of the region.
    Flac,
    /// An Ogg/Vorbis stream from the start of the region.
    Ogg,
    /// An MPEG Layer III (MP3) elementary stream at `offset..offset + len`
    /// (with any leading ID3v2 tag(s) and trailing ID3v1 tag stripped).
    Mp3 { offset: u64, len: u64 },
    /// A Toontrack `ttpw` sample (one sound of an `.obw` bank).
    Ttpw(crate::ttpw::Ttpw),
    /// Unrecognized built-in header; dispatch to [`crate::SampleCodecRegistry`].
    Unknown { head: [u8; 120], len: usize },
}

/// Reads the header through `read(pos, out)` over a region of `size` bytes.
pub(crate) fn sniff(
    size: u64,
    read: impl Fn(u64, &mut [u8]) -> io::Result<()>,
) -> io::Result<Layout> {
    // One positional read covers the common PCM chunk headers and codec probe.
    let mut head = [0; 120];
    let n = size.min(120) as usize;
    read(0, head.get_mut(..n).unwrap_or_default())?;
    let read = |pos: u64, out: &mut [u8]| {
        if pos.saturating_add(out.len() as u64) > size {
            return Err(invalid("header past the end of the sample"));
        }
        if let Some(src) = usize::try_from(pos)
            .ok()
            .and_then(|at| head.get(at..))
            .and_then(|tail| tail.get(..out.len()))
        {
            out.copy_from_slice(src);
            return Ok(());
        }
        read(pos, out)
    };
    let mut magic = [0; 12];
    read(0, &mut magic)?;
    match magic.get(..4) {
        Some(b"RIFF") if magic.get(8..12) == Some(b"ttpw") => {
            crate::ttpw::parse(size, read).map(Layout::Ttpw)
        }
        Some(b"RIFF") if magic.get(8..12) == Some(b"WAVE") => wav(size, false, read),
        Some(b"RF64") if magic.get(8..12) == Some(b"WAVE") => wav(size, true, read),
        Some(b"FORM") if matches!(magic.get(8..12), Some(b"AIFF" | b"AIFC")) => {
            aiff(size, magic.get(8..12) == Some(b"AIFC"), read)
        }
        Some(b"fLaC") => Ok(Layout::Flac),
        Some(b"OggS") => Ok(Layout::Ogg),
        _ if magic.get(..3) == Some(b"ID3".as_slice()) => mp3(size, &read),
        _ => {
            if parse_mp3_header(u32::from_be_bytes(at_n(&magic, 0))).is_some()
                && let Ok(layout) = mp3(size, &read)
            {
                return Ok(layout);
            }
            if n >= 32
                && head.get(..18) == Some(b"aswvPleaseDontHack".as_slice())
                && let (Some(&channels), Some(&bytes_per_sample)) = (head.get(18), head.get(19))
            {
                if !(channels == 1 || channels == 2) || bytes_per_sample != 3 {
                    return Err(unsupported(&format!(
                        "aswv {channels}ch, {}-bit",
                        u16::from(bytes_per_sample) * 8
                    )));
                }
                let frames = u32::from_le_bytes(at_n(&head, 20));
                let len = (u64::from(frames) * u64::from(channels) * u64::from(bytes_per_sample))
                    .min(size.saturating_sub(32));
                return pcm((32, len), u16::from(channels), 24, (false, false), 0);
            }
            Ok(Layout::Unknown { head, len: n })
        }
    }
}

fn wav(
    size: u64,
    is_rf64: bool,
    read: impl Fn(u64, &mut [u8]) -> io::Result<()>,
) -> io::Result<Layout> {
    let mut pos = 12;
    let mut format = None;
    let mut ds64_data_size: Option<u64> = None;
    while pos + 8 <= size {
        let mut head = [0; 8];
        read(pos, &mut head)?;
        let raw_len = u64::from(u32::from_le_bytes(at_n(&head, 4)));
        let len = match head.get(..4) {
            Some(b"ds64") if is_rf64 => {
                if raw_len < 28 {
                    return Err(invalid("RF64 ds64 chunk shorter than 28 bytes"));
                }
                let mut d = [0; 28];
                read(pos + 8, &mut d)?;
                ds64_data_size = Some(u64::from_le_bytes(at_n(&d, 8)));
                raw_len
            }
            Some(b"fmt ") => {
                let mut f = [0; 40];
                let n = raw_len.min(40) as usize;
                read(pos + 8, f.get_mut(..n).unwrap_or_default())?;
                let u16le = |i: usize| u16::from_le_bytes(at_n(&f, i));
                let mut tag = u16le(0);
                if n < 16 || raw_len == 17 {
                    return Err(invalid("incomplete WAV format"));
                }
                if tag == 0xFFFE {
                    // Match the complete subtype GUID, not just its low word.
                    if n < 40
                        || u16le(16) < 22
                        || u16le(18) > u16le(14)
                        || f.get(26..)
                            != Some(&[0, 0, 0, 0, 16, 0, 128, 0, 0, 170, 0, 56, 155, 113])
                    {
                        return Err(invalid("invalid extensible WAV format"));
                    }
                    tag = u16le(24);
                }
                if u16le(12) != 0 && u16le(2).checked_mul(u16le(14).div_ceil(8)) != Some(u16le(12))
                {
                    return Err(invalid("WAV block alignment disagrees with frame size"));
                }
                let rate = u32::from_le_bytes(at_n(&f, 4));
                format = Some((tag, u16le(2), u16le(14), rate));
                raw_len
            }
            Some(b"data") => {
                let (tag, channels, bits, rate) =
                    format.ok_or_else(|| invalid("WAV data before its format"))?;
                let float = match tag {
                    1 => false,
                    3 => true,
                    _ => return Err(invalid(&format!("WAV format tag {tag}"))),
                };
                let effective_len = if is_rf64 && raw_len == u64::from(u32::MAX) {
                    ds64_data_size.ok_or_else(|| invalid("RF64 data chunk without ds64 size"))?
                } else {
                    raw_len
                };
                let data = (pos + 8, effective_len.min(size - pos - 8));
                return pcm(data, channels, bits, (float, false), rate);
            }
            _ => raw_len,
        };
        let Some(next) = pos
            .checked_add(8)
            .and_then(|p| p.checked_add(len))
            .and_then(|p| p.checked_add(len & 1))
        else {
            break;
        };
        if next <= pos {
            break;
        }
        pos = next;
    }
    Err(invalid("WAV without data"))
}

fn aiff(
    size: u64,
    aifc: bool,
    read: impl Fn(u64, &mut [u8]) -> io::Result<()>,
) -> io::Result<Layout> {
    let mut pos = 12;
    let mut comm = None;
    while pos + 8 <= size {
        let mut head = [0; 8];
        read(pos, &mut head)?;
        let len = u64::from(u32::from_be_bytes(at_n(&head, 4)));
        match head.get(..4) {
            Some(b"COMM") => {
                if len < if aifc { 22 } else { 18 } {
                    return Err(invalid("incomplete AIFF common chunk"));
                }
                let mut c = [0; 22];
                read(
                    pos + 8,
                    c.get_mut(..if aifc { 22 } else { 18 }).unwrap_or_default(),
                )?;
                let channels = u16::from_be_bytes(at_n(&c, 0));
                let bits = u16::from_be_bytes(at_n(&c, 6));
                let (float, big_endian) = match c.get(18..22).unwrap_or_default() {
                    _ if !aifc => (false, true),
                    b"NONE" | b"none" | b"twos" | b"TWOS" => (false, true),
                    // Eight-bit AIFF is signed even for little-endian AIFC.
                    b"sowt" | b"SOWT" => (false, bits == 8),
                    b"fl32" | b"FL32" if bits == 32 => (true, true),
                    b"fl64" | b"FL64" if bits == 64 => (true, true),
                    kind => {
                        let kind = String::from_utf8_lossy(kind);
                        return Err(unsupported(&format!("AIFC {kind}")));
                    }
                };
                let frames = u64::from(u32::from_be_bytes(at_n(&c, 2)));
                comm = Some((channels, bits, float, big_endian, extended(&c), frames));
            }
            Some(b"SSND") => {
                let (channels, bits, float, big_endian, rate, frames) =
                    comm.ok_or_else(|| invalid("AIFF sound before its format"))?;
                let mut o = [0; 4];
                read(pos + 8, &mut o)?;
                let start = pos + 16 + u64::from(u32::from_be_bytes(o));
                let limit = (pos + 8 + len).min(size);
                let available = limit
                    .checked_sub(start)
                    .ok_or_else(|| invalid("invalid AIFF sound offset"))?;
                // SSND can contain block padding after the last declared frame.
                let len = available.min(frames * u64::from(channels) * u64::from(bits.div_ceil(8)));
                return pcm((start, len), channels, bits, (float, big_endian), rate);
            }
            _ => {}
        }
        pos += 8 + len + (len & 1);
    }
    Err(invalid("AIFF without sound data"))
}

/// The COMM chunk's rate, an 80-bit extended float at byte 8.
fn extended(comm: &[u8]) -> u32 {
    let exponent = i32::from(u16::from_be_bytes(at_n(comm, 8)) & 0x7FFF) - 16_383 - 63;
    let mantissa = u64::from_be_bytes(at_n(comm, 10));
    (mantissa as f64 * 2f64.powi(exponent)) as u32
}

fn pcm(
    (offset, len): (u64, u64),
    channels: u16,
    bits: u16,
    (float, big_endian): (bool, bool),
    rate: u32,
) -> io::Result<Layout> {
    let channels =
        u8::try_from(channels).map_err(|_| unsupported(&format!("{channels} channels")))?;
    let bits = u8::try_from(bits).map_err(|_| unsupported(&format!("{bits}-bit")))?;
    Ok(Layout::Pcm {
        offset,
        len,
        channels,
        rate,
        pcm: Pcm {
            bits,
            float,
            big_endian,
        },
    })
}

/// `N` bytes of `b` from `at`, zero where `b` is short.
fn at_n<const N: usize>(b: &[u8], at: usize) -> [u8; N] {
    b.get(at..at + N)
        .and_then(|s| s.try_into().ok())
        .unwrap_or([0; N])
}

fn invalid(what: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, what)
}

fn unsupported(what: &str) -> io::Error {
    io::Error::new(io::ErrorKind::Unsupported, what)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Mp3FrameMeta {
    pub version_bits: u8,
    pub sample_rate: u32,
    pub channels: u8,
    pub samples_per_frame: u64,
    pub frame_bytes: usize,
}

impl Mp3FrameMeta {
    pub(crate) fn matches_stream(self, other: Self) -> bool {
        self.version_bits == other.version_bits
            && self.sample_rate == other.sample_rate
            && self.channels == other.channels
    }
}

/// Parses a 32-bit big-endian MPEG-1/2/2.5 Layer III frame header.
pub(crate) fn parse_mp3_header(word: u32) -> Option<Mp3FrameMeta> {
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
    if layer_bits != 0b01 || version_bits == 0b01 {
        return None;
    }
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
    Some(Mp3FrameMeta {
        version_bits,
        sample_rate,
        channels,
        samples_per_frame,
        frame_bytes,
    })
}

fn mp3(size: u64, read: &impl Fn(u64, &mut [u8]) -> io::Result<()>) -> io::Result<Layout> {
    const MAX_ID3V2_TAGS: usize = 8;
    const MAX_SYNC_SCAN: usize = 16_384;

    let mut pos = 0u64;
    for _ in 0..MAX_ID3V2_TAGS {
        if pos.saturating_add(10) > size {
            break;
        }
        let mut hdr = [0u8; 10];
        read(pos, &mut hdr)?;
        if !hdr.starts_with(b"ID3") {
            break;
        }
        let [_, _, _, ver_maj, ver_min, flags, s0, s1, s2, s3] = hdr;
        if ver_maj == 0xFF || ver_min == 0xFF || (s0 | s1 | s2 | s3) & 0x80 != 0 {
            return Err(invalid("invalid ID3v2 header"));
        }
        let body =
            (u64::from(s0) << 21) | (u64::from(s1) << 14) | (u64::from(s2) << 7) | u64::from(s3);
        let footer = if (flags & 0x10) != 0 { 10u64 } else { 0 };
        let next = pos
            .checked_add(10)
            .and_then(|p| p.checked_add(body))
            .and_then(|p| p.checked_add(footer))
            .ok_or_else(|| invalid("ID3v2 tag size overflow"))?;
        if next > size {
            return Err(invalid("ID3v2 tag extends past end of sample"));
        }
        pos = next;
    }

    let scan_len = size.saturating_sub(pos).min(MAX_SYNC_SCAN as u64) as usize;
    if scan_len < 4 {
        return Err(invalid("truncated MP3 stream"));
    }
    let mut scan = vec![0u8; scan_len];
    read(pos, &mut scan)?;

    for i in 0..=scan_len.saturating_sub(4) {
        if scan.get(i).copied() != Some(0xFF) {
            continue;
        }
        let Some(hdr) = parse_mp3_header(u32::from_be_bytes(at_n(&scan, i))) else {
            continue;
        };
        let frame_pos = pos + i as u64;
        let next_pos = frame_pos.saturating_add(hdr.frame_bytes as u64);
        if next_pos > size {
            continue;
        }
        let id3v1_starts_here = if size.saturating_sub(next_pos) == 128 {
            let mut tag = [0u8; 3];
            read(next_pos, &mut tag).is_ok() && &tag == b"TAG"
        } else {
            false
        };
        if next_pos.saturating_add(4) <= size && !id3v1_starts_here {
            let next_word = if i + hdr.frame_bytes + 4 <= scan_len {
                u32::from_be_bytes(at_n(&scan, i + hdr.frame_bytes))
            } else {
                let mut w = [0u8; 4];
                read(next_pos, &mut w)?;
                u32::from_be_bytes(w)
            };
            let Some(next_hdr) = parse_mp3_header(next_word) else {
                continue;
            };
            if !hdr.matches_stream(next_hdr) {
                continue;
            }
        }
        let mut end = size;
        if size >= 128 && size - 128 >= next_pos {
            let mut tag = [0u8; 3];
            if read(size - 128, &mut tag).is_ok() && &tag == b"TAG" {
                end = size - 128;
            }
        }
        return Ok(Layout::Mp3 {
            offset: frame_pos,
            len: end.saturating_sub(frame_pos),
        });
    }
    Err(invalid("ID3v2 without valid MP3 frame"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn of(bytes: &[u8]) -> io::Result<Layout> {
        sniff(bytes.len() as u64, |pos, out| {
            out.copy_from_slice(&bytes[pos as usize..pos as usize + out.len()]);
            Ok(())
        })
    }

    #[test]
    fn wav_and_aiff_name_their_data_after_other_chunks() {
        let mut wav = b"RIFF\0\0\0\0WAVE".to_vec();
        wav.extend(b"LIST\x03\0\0\0abc\0");
        wav.extend(b"fmt \x10\0\0\0");
        wav.extend(1u16.to_le_bytes());
        wav.extend(2u16.to_le_bytes());
        wav.extend(44_100u32.to_le_bytes());
        wav.extend([0; 6]);
        wav.extend(24u16.to_le_bytes());
        wav.extend(b"data\x0c\0\0\0");
        wav.extend([0; 12]);
        let pcm = Pcm {
            bits: 24,
            float: false,
            big_endian: false,
        };
        let layout = Layout::Pcm {
            offset: 56,
            len: 12,
            channels: 2,
            pcm,
            rate: 44_100,
        };
        let reads = std::cell::Cell::new(0);
        let probed = sniff(wav.len() as u64, |pos, dest| {
            reads.set(reads.get() + 1);
            dest.copy_from_slice(&wav[pos as usize..pos as usize + dest.len()]);
            Ok(())
        });
        assert_eq!(probed.unwrap(), layout);
        assert_eq!(reads.get(), 1);

        let mut aiff = b"FORM\0\0\0\0AIFF".to_vec();
        aiff.extend(b"COMM\0\0\0\x12");
        aiff.extend(1u16.to_be_bytes());
        aiff.extend(2u32.to_be_bytes());
        aiff.extend(16u16.to_be_bytes());
        aiff.extend([0; 10]);
        aiff.extend(b"SSND\0\0\0\x0c");
        aiff.extend([0; 8]);
        aiff.extend([1, 2, 3, 4]);
        let pcm = Pcm {
            bits: 16,
            float: false,
            big_endian: true,
        };
        let layout = Layout::Pcm {
            offset: 54,
            len: 4,
            channels: 1,
            pcm,
            rate: 0,
        };
        assert_eq!(of(&aiff).unwrap(), layout);
    }

    #[test]
    fn rf64_wav_uses_ds64_64bit_data_length() {
        let mut rf64 = b"RF64\xff\xff\xff\xffWAVE".to_vec();
        // ds64 chunk (28 bytes): riff_size, data_size, sample_count, table_len
        rf64.extend(b"ds64");
        rf64.extend(28u32.to_le_bytes());
        rf64.extend(1_000u64.to_le_bytes()); // riff_size
        rf64.extend(16u64.to_le_bytes()); // data_size
        rf64.extend(4u64.to_le_bytes()); // sample_count
        rf64.extend(0u32.to_le_bytes()); // table_len
        // fmt chunk (16 bytes): PCM 16-bit stereo 48kHz
        rf64.extend(b"fmt \x10\0\0\0");
        rf64.extend(1u16.to_le_bytes());
        rf64.extend(2u16.to_le_bytes());
        rf64.extend(48_000u32.to_le_bytes());
        rf64.extend((48_000u32 * 4).to_le_bytes());
        rf64.extend(4u16.to_le_bytes());
        rf64.extend(16u16.to_le_bytes());
        // data chunk with 0xFFFF_FFFF sentinel length -> must resolve via ds64
        rf64.extend(b"data\xff\xff\xff\xff");
        let data_offset = rf64.len() as u64;
        rf64.extend([0u8; 16]);
        // Trailing bytes after data (e.g. smpl/LIST chunk) must NOT be included in data len
        rf64.extend(b"JUNK\x04\0\0\0abcd");

        let layout = of(&rf64).expect("RF64 should sniff as PCM");
        assert_eq!(
            layout,
            Layout::Pcm {
                offset: data_offset,
                len: 16,
                channels: 2,
                pcm: Pcm {
                    bits: 16,
                    float: false,
                    big_endian: false,
                },
                rate: 48_000,
            }
        );
    }

    #[test]
    fn ogg_magic_sniffs_as_ogg() {
        let ogg = std::fs::read(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/tests/data/sine-stereo.ogg"
        ))
        .unwrap();
        assert!(of(&ogg).is_ok(), "OggS stream should sniff cleanly");
    }

    #[test]
    fn mp3_with_id3v2_and_raw_sync_sniffs_and_strips_tags() {
        let mp3 = std::fs::read(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/tests/data/sine-stereo.mp3"
        ))
        .unwrap();
        let Layout::Mp3 { offset, len } = of(&mp3).expect("ID3v2 MP3 should sniff") else {
            panic!("expected Layout::Mp3");
        };
        assert!(offset > 10, "expected ID3v2 header to be skipped");
        assert_eq!(offset + len, mp3.len() as u64);

        // Raw MP3 (no ID3v2) plus trailing ID3v1 TAG should strip the 128-byte trailer.
        let mut raw = mp3[offset as usize..].to_vec();
        let raw_len = raw.len() as u64;
        let mut id3v1 = vec![0u8; 128];
        id3v1[..3].copy_from_slice(b"TAG");
        raw.extend(id3v1);
        assert_eq!(
            of(&raw).expect("raw MP3 + ID3v1 should sniff"),
            Layout::Mp3 {
                offset: 0,
                len: raw_len,
            }
        );

        // ID3v2 followed by non-MP3 junk must fail with InvalidData.
        let mut bad = b"ID3\x03\x00\x00\x00\x00\x00\x0812345678NOT_MP3_DATA".to_vec();
        assert_eq!(of(&bad).unwrap_err().kind(), io::ErrorKind::InvalidData);
        bad.truncate(12);
        assert!(of(&bad).is_err());
    }
}
