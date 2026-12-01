//! Toontrack `ttpw`: one sample inside a Superior Drummer / EZdrummer `.obw`
//! bank (RIFF `ttbw`). Layout measured from the banks themselves
//! (`docs/specs/toontrack-format.md`, F4):
//!
//! - `fmt `: `u16 tag, u16 channels, u32 rate, u16 source bits, u16 n`, then
//!   `u32 frames, u32 words`, then `n` segments `(u32 end frame, u32 word
//!   offset, u32 bits)`. Segment `k` covers frames `end[k-1]..end[k]`.
//! - `data`: little-endian `u32` words. Each value is a signed `bits`-wide
//!   integer, packed most significant bit first across consecutive words.
//!   Frames interleave their channels; a segment starts at bit
//!   `word offset × channels × 32`.
//!
//! Values are integers at the source width (full scale `2^(source bits − 1)`),
//! so they widen to 24-bit exactly.

use std::io;

/// One run of frames stored at one bit width.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Seg {
    /// First frame after the run.
    pub end: u32,
    /// Bit offset of the run's first value from the start of `data`.
    pub bit: u64,
    pub bits: u8,
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Ttpw {
    pub channels: u8,
    pub rate: u32,
    /// Width of the recorded source (20 or 18 measured); values fit in it.
    pub source_bits: u8,
    pub frames: u32,
    /// Byte offset and length of `data` in the region.
    pub data: (u64, u64),
    pub segs: Box<[Seg]>,
}

/// Largest `fmt ` chunk read: a long hit has a few hundred segments.
const MAX_FMT: u64 = 1 << 20;

/// Parses the `ttpw` RIFF at the start of a region of `size` bytes.
pub(crate) fn parse(
    size: u64,
    read: impl Fn(u64, &mut [u8]) -> io::Result<()>,
) -> io::Result<Ttpw> {
    let mut pos = 12;
    let mut fmt = None;
    while pos + 8 <= size {
        let mut head = [0; 8];
        read(pos, &mut head)?;
        let len = u64::from(u32::from_le_bytes(word(&head, 4)));
        match head.get(..4) {
            Some(b"fmt ") => {
                if !(20..=MAX_FMT).contains(&len) {
                    return Err(invalid(&format!("ttpw format of {len} bytes")));
                }
                let mut f = vec![0; len as usize];
                read(pos + 8, &mut f)?;
                fmt = Some(f);
            }
            Some(b"data") => {
                let f = fmt.ok_or_else(|| invalid("ttpw data before its format"))?;
                let data = (pos + 8, len.min(size - pos - 8));
                return format(&f, data);
            }
            _ => {}
        }
        pos += 8 + len + (len & 1);
    }
    Err(invalid("ttpw without data"))
}

fn format(f: &[u8], data: (u64, u64)) -> io::Result<Ttpw> {
    let u16le = |i: usize| u16::from_le_bytes(word(f, i));
    let u32le = |i: usize| u32::from_le_bytes(word(f, i));
    let tag = u16le(0);
    // Tag 1 in SD2-era banks, 3 in SD3 electronic banks; both decode as
    // packed integers (F4 invariants hold on both).
    if tag != 1 && tag != 3 {
        return Err(unsupported(&format!("ttpw format tag {tag}")));
    }
    let channels = u8::try_from(u16le(2))
        .ok()
        .filter(|c| (1..=2).contains(c))
        .ok_or_else(|| unsupported(&format!("ttpw with {} channels", u16le(2))))?;
    let source_bits = u8::try_from(u16le(8))
        .ok()
        .filter(|b| (1..=24).contains(b))
        .ok_or_else(|| unsupported(&format!("ttpw {}-bit source", u16le(8))))?;
    let n = usize::from(u16le(10));
    let (frames, words) = (u32le(12), u32le(16));
    if f.len() < 20 + n * 12 {
        return Err(invalid("ttpw segment table past its format chunk"));
    }
    let ch = u64::from(channels);
    if u64::from(words) * ch * 4 > data.1 {
        return Err(invalid("ttpw data shorter than its words"));
    }
    let mut segs = Vec::with_capacity(n);
    let mut start = 0;
    for k in 0..n {
        let at = 20 + k * 12;
        let (end, offset, bits) = (u32le(at), u32le(at + 4), u32le(at + 8));
        let bits = u8::try_from(bits)
            .ok()
            .filter(|b| (1..=32).contains(b))
            .ok_or_else(|| invalid(&format!("ttpw segment of {bits} bits")))?;
        let bit = u64::from(offset) * ch * 32;
        let last = bit + u64::from(end.saturating_sub(start)) * ch * u64::from(bits);
        if end <= start || last > u64::from(words) * ch * 32 {
            return Err(invalid(&format!(
                "ttpw segment {k} out of order or past data"
            )));
        }
        segs.push(Seg { end, bit, bits });
        start = end;
    }
    if start != frames {
        return Err(invalid(&format!(
            "ttpw segments end at {start}, not {frames}"
        )));
    }
    Ok(Ttpw {
        channels,
        rate: u32le(4),
        source_bits,
        frames,
        data,
        segs: segs.into(),
    })
}

impl Ttpw {
    /// Bit offset of frame `f` (in `0..frames`) from the start of `data`, and its width.
    fn locate(&self, f: u32) -> Option<(u64, u8)> {
        let k = self.segs.partition_point(|s| s.end <= f);
        let seg = self.segs.get(k)?;
        let start = k
            .checked_sub(1)
            .and_then(|p| self.segs.get(p))
            .map_or(0, |s| s.end);
        let step = u64::from(self.channels) * u64::from(seg.bits);
        Some((seg.bit + u64::from(f - start) * step, seg.bits))
    }

    /// Bit range of `data` that frames `first..end` occupy.
    pub(crate) fn bits_of(&self, first: u32, end: u32) -> Option<(u64, u64)> {
        let (from, _) = self.locate(first)?;
        let (last, bits) = self.locate(end.checked_sub(1)?)?;
        Some((from, last + u64::from(self.channels) * u64::from(bits)))
    }

    /// Decodes frames `first..` from `words`, the `data` bytes starting at
    /// word `word0`, calling `put` with each value (frame-major,
    /// channel-minor) widened to 24 bits, until `put` has had `count` frames.
    pub(crate) fn decode(
        &self,
        words: &[u8],
        word0: u64,
        first: u32,
        count: u32,
        mut put: impl FnMut(i32),
    ) {
        let w32 = |i: u64| -> u64 {
            let at = i.checked_sub(word0).map_or(usize::MAX, |i| i as usize * 4);
            u64::from(u32::from_le_bytes(word(words, at)))
        };
        let shift = 24 - u32::from(self.source_bits);
        let mut f = first;
        let end = first.saturating_add(count).min(self.frames);
        while f < end {
            let Some((mut bit, bits)) = self.locate(f) else {
                return;
            };
            let k = self.segs.partition_point(|s| s.end <= f);
            let run_end = self.segs.get(k).map_or(end, |s| s.end.min(end));
            let b = u32::from(bits);
            for _ in f..run_end {
                for _ in 0..self.channels {
                    let (wi, bi) = (bit / 32, (bit % 32) as u32);
                    let window = (w32(wi) << 32) | w32(wi + 1);
                    let raw = (window << bi) >> (64 - b);
                    // Sign-extend the `b`-bit value.
                    let v = ((raw << (64 - b)) as i64 >> (64 - b)) as i32;
                    put(v << shift);
                    bit += u64::from(b);
                }
            }
            f = run_end;
        }
    }
}

/// `N` bytes of `b` from `at`, zero where `b` is short.
fn word<const N: usize>(b: &[u8], at: usize) -> [u8; N] {
    b.get(at..at.saturating_add(N))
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

    /// An independent bit writer: values MSB-first into a bit string, then
    /// grouped into 32-bit words stored little-endian.
    struct Bits(Vec<bool>);
    impl Bits {
        fn push(&mut self, v: i32, bits: u32) {
            for i in (0..bits).rev() {
                self.0.push((v >> i) & 1 == 1);
            }
        }
        fn pad_to(&mut self, bits: usize) {
            while !self.0.len().is_multiple_of(bits) {
                self.0.push(false);
            }
        }
        fn words(&self) -> Vec<u8> {
            self.0
                .chunks(32)
                .flat_map(|w| {
                    let v = w.iter().fold(0u32, |a, &b| (a << 1) | u32::from(b));
                    let v = v << (32 - w.len());
                    v.to_le_bytes()
                })
                .collect()
        }
    }

    /// Builds a `ttpw` RIFF: `runs` are (bits, frames of [L, R?] values).
    fn build(channels: u16, source_bits: u16, runs: &[(u32, Vec<Vec<i32>>)]) -> Vec<u8> {
        let mut bits = Bits(Vec::new());
        let mut table = Vec::new();
        let mut end = 0u32;
        for (b, frames) in runs {
            // Runs start on a whole word per channel.
            bits.pad_to(32 * usize::from(channels));
            let offset = (bits.0.len() / 32) as u32 / u32::from(channels);
            for frame in frames {
                for &v in frame {
                    bits.push(v, *b);
                }
            }
            end += frames.len() as u32;
            table.push((end, offset, *b));
        }
        // Whole words per channel, as the banks store them.
        bits.pad_to(32 * usize::from(channels));
        let data = bits.words();
        let words = (data.len() / 4) as u32 / u32::from(channels);
        let mut fmt = Vec::new();
        fmt.extend(1u16.to_le_bytes());
        fmt.extend(channels.to_le_bytes());
        fmt.extend(44_100u32.to_le_bytes());
        fmt.extend(source_bits.to_le_bytes());
        fmt.extend((table.len() as u16).to_le_bytes());
        fmt.extend(end.to_le_bytes());
        fmt.extend(words.to_le_bytes());
        for (e, o, b) in table {
            for x in [e, o, b] {
                fmt.extend(x.to_le_bytes());
            }
        }
        let mut riff = b"RIFF\0\0\0\0ttpw".to_vec();
        for (id, body) in [(b"fmt ", fmt), (b"data", data)] {
            riff.extend(id);
            riff.extend((body.len() as u32).to_le_bytes());
            riff.extend(body);
        }
        riff
    }

    fn of(bytes: &[u8]) -> io::Result<Ttpw> {
        parse(bytes.len() as u64, |pos, out| {
            let at = pos as usize;
            out.copy_from_slice(bytes.get(at..at + out.len()).unwrap_or_default());
            Ok(())
        })
    }

    fn decode_all(t: &Ttpw, riff: &[u8], first: u32, count: u32) -> Vec<i32> {
        let (from, to) = t.bits_of(first, first + count).unwrap();
        let word0 = from / 32;
        let data = &riff[t.data.0 as usize..][..t.data.1 as usize];
        let words = &data[word0 as usize * 4..(to.div_ceil(32) as usize * 4).min(data.len())];
        let mut out = Vec::new();
        t.decode(words, word0, first, count, |v| out.push(v));
        out
    }

    #[test]
    fn stereo_runs_of_shrinking_width_decode_to_the_written_values() {
        // Extremes of each width, words straddled (17 bits), sign bits set.
        let runs = vec![
            (
                17,
                (0..9)
                    .map(|i| vec![-65_536 + i * 7_001, 65_535 - i * 3])
                    .collect(),
            ),
            (
                11,
                (0..5).map(|i| vec![-1_024 + i, 1_023 - i * 200]).collect(),
            ),
            (3, vec![vec![-4, 3], vec![0, -1]]),
        ];
        let riff = build(2, 20, &runs);
        let t = of(&riff).unwrap();
        assert_eq!((t.channels, t.frames, t.segs.len()), (2, 16, 3));
        let want: Vec<i32> = runs
            .iter()
            .flat_map(|(_, f)| f.iter().flatten().map(|v| v << 4))
            .collect();
        assert_eq!(decode_all(&t, &riff, 0, t.frames), want);
        // Any window decodes the same values as the whole (chunking law).
        for first in 0..t.frames {
            for count in 1..=t.frames - first {
                let got = decode_all(&t, &riff, first, count);
                let at = first as usize * 2;
                assert_eq!(got, want[at..at + count as usize * 2], "{first}+{count}");
            }
        }
    }

    #[test]
    fn a_table_that_does_not_reach_the_frame_count_is_rejected() {
        let mut riff = build(1, 18, &[(5, vec![vec![1], vec![-2]])]);
        // fmt body starts at 20; frames sit at body offset 12.
        riff[32..36].copy_from_slice(&3u32.to_le_bytes());
        assert!(of(&riff).is_err());
    }
}
