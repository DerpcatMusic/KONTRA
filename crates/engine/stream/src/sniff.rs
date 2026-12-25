//! What a sample file holds, read from its header: WAV, AIFF/AIFC, FLAC,
//! Ogg/Vorbis, Toontrack `ttpw`, or an external codec registered via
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
    let read = |pos: u64, out: &mut [u8]| {
        if pos + out.len() as u64 > size {
            return Err(invalid("header past the end of the sample"));
        }
        read(pos, out)
    };
    let mut magic = [0; 12];
    read(0, &mut magic)?;
    match magic.get(..4) {
        Some(b"RIFF") if magic.get(8..12) == Some(b"ttpw") => {
            crate::ttpw::parse(size, read).map(Layout::Ttpw)
        }
        Some(b"RIFF") => wav(size, false, read),
        Some(b"RF64") if magic.get(8..12) == Some(b"WAVE") => wav(size, true, read),
        Some(b"FORM") => aiff(size, magic.get(8..12) == Some(b"AIFC"), read),
        Some(b"fLaC") => Ok(Layout::Flac),
        Some(b"OggS") => Ok(Layout::Ogg),
        _ => {
            let mut head = [0; 120];
            let n = size.min(120) as usize;
            read(0, head.get_mut(..n).unwrap_or_default())?;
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
                if tag == 0xFFFE && n >= 26 {
                    tag = u16le(24);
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
                let mut c = [0; 22];
                read(
                    pos + 8,
                    c.get_mut(..if aifc { 22 } else { 18 }).unwrap_or_default(),
                )?;
                let channels = u16::from_be_bytes(at_n(&c, 0));
                let bits = u16::from_be_bytes(at_n(&c, 6));
                let (float, big_endian) = match c.get(18..22).unwrap_or_default() {
                    _ if !aifc => (false, true),
                    b"NONE" | b"twos" => (false, true),
                    b"sowt" => (false, false),
                    b"fl32" | b"FL32" => (true, true),
                    kind => {
                        let kind = String::from_utf8_lossy(kind);
                        return Err(unsupported(&format!("AIFC {kind}")));
                    }
                };
                comm = Some((channels, bits, float, big_endian, extended(&c)));
            }
            Some(b"SSND") => {
                let (channels, bits, float, big_endian, rate) =
                    comm.ok_or_else(|| invalid("AIFF sound before its format"))?;
                let mut o = [0; 4];
                read(pos + 8, &mut o)?;
                let start = pos + 16 + u64::from(u32::from_be_bytes(o));
                let len = (pos + 8 + len).min(size).saturating_sub(start);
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
        assert_eq!(of(&wav).unwrap(), layout);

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
}
