//! Toontrack `ttpw`: one sample inside a Superior Drummer / EZdrummer `.obw`
//! bank (RIFF `ttbw`). Layout (`docs/specs/toontrack-format.md`, F4 and the
//! binary findings):
//!
//! - `fmt `: `u16 tag, u16 channels, u32 rate, u16 source bits, u16 n`, then
//!   `u32 frames, u32 words`, then `n` segments `(u32 end frame, u32 word
//!   offset, u32 bits)`. Segment `k` covers frames `end[k-1]..end[k]`.
//! - `data`: little-endian `u32` words, dealt to the channels in turn (word
//!   `i·channels + c` belongs to channel `c`). Each channel's words form its
//!   own bit stream of signed `bits`-wide values, most significant bit first;
//!   segment `k` starts at bit `word offset × 32` of every channel's stream.
//! - Tag 1 stores samples; tag 3 stores differences (`x[n] = x[n−1] + d[n]`
//!   from 0 per channel), so a read starts from a running-sum checkpoint.
//!
//! Values are integers at the source width (full scale `2^(source bits − 1)`,
//! no dither or offset), so they widen to 24-bit exactly.

use std::io;

/// One run of frames stored at one bit width.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Seg {
    /// First frame after the run.
    pub end: u32,
    /// Bit offset of the run's first value in each channel's stream.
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
    /// Tag 3: running sums per channel before every [`CHECKPOINT`]-th frame,
    /// built at open. Empty for tag 1.
    pub checkpoints: Box<[[i32; 2]]>,
}

/// Frames between running-sum checkpoints of a difference-coded sample.
const CHECKPOINT: u32 = 64;

/// Largest `fmt ` chunk read: a long hit has a few hundred segments.
const MAX_FMT: u64 = 1 << 20;

/// Parses the `ttpw` RIFF at the start of a region of `size` bytes. A
/// difference-coded sample (tag 3) is read once here to build its checkpoints.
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
                let (mut ttpw, delta) = format(&f, data)?;
                if delta {
                    let mut bytes = vec![0; data.1 as usize];
                    read(data.0, &mut bytes)?;
                    ttpw.checkpoints = ttpw.sums(&bytes);
                }
                return Ok(ttpw);
            }
            _ => {}
        }
        pos += 8 + len + (len & 1);
    }
    Err(invalid("ttpw without data"))
}

/// The header, and whether the values are differences (tag 3).
fn format(f: &[u8], data: (u64, u64)) -> io::Result<(Ttpw, bool)> {
    let u16le = |i: usize| u16::from_le_bytes(word(f, i));
    let u32le = |i: usize| u32::from_le_bytes(word(f, i));
    let delta = match u16le(0) {
        1 => false,
        3 => true,
        tag => return Err(unsupported(&format!("ttpw format tag {tag}"))),
    };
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
    if u64::from(words) * u64::from(channels) * 4 > data.1 {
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
        let bit = u64::from(offset) * 32;
        let last = bit + u64::from(end.saturating_sub(start)) * u64::from(bits);
        if end <= start || last > u64::from(words) * 32 {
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
    let ttpw = Ttpw {
        channels,
        rate: u32le(4),
        source_bits,
        frames,
        data,
        segs: segs.into(),
        checkpoints: Box::default(),
    };
    Ok((ttpw, delta))
}

impl Ttpw {
    /// Stream bit offset of frame `f` (in `0..frames`), and its width.
    fn locate(&self, f: u32) -> Option<(u64, u8)> {
        let k = self.segs.partition_point(|s| s.end <= f);
        let seg = self.segs.get(k)?;
        let start = k
            .checked_sub(1)
            .and_then(|p| self.segs.get(p))
            .map_or(0, |s| s.end);
        Some((
            seg.bit + u64::from(f - start) * u64::from(seg.bits),
            seg.bits,
        ))
    }

    fn delta(&self) -> bool {
        !self.checkpoints.is_empty()
    }

    /// The first frame a decode of `first..` must start from: a checkpoint
    /// for difference-coded samples.
    fn start(&self, first: u32) -> u32 {
        if self.delta() {
            first / CHECKPOINT * CHECKPOINT
        } else {
            first
        }
    }

    /// Words of `data` (as `u32` indices, end exclusive) that decoding frames
    /// `first..end` reads, one word of slack included for values that straddle.
    pub(crate) fn words_of(&self, first: u32, end: u32) -> Option<(u64, u64)> {
        let (from, _) = self.locate(self.start(first))?;
        let (last, bits) = self.locate(end.checked_sub(1)?)?;
        let ch = u64::from(self.channels);
        let to = (last + u64::from(bits)).div_ceil(32) + 1;
        Some((from / 32 * ch, to * ch))
    }

    /// Running sums per channel before every checkpoint (tag 3), from the
    /// whole of `data`.
    fn sums(&self, data: &[u8]) -> Box<[[i32; 2]]> {
        let mut sums = Vec::with_capacity(self.frames.div_ceil(CHECKPOINT) as usize);
        let mut acc = [0i32; 2];
        let mut f = 0u32;
        self.values(data, 0, 0, self.frames, |c, v| {
            if c == 0 && f.is_multiple_of(CHECKPOINT) {
                sums.push(acc);
            }
            if let Some(a) = acc.get_mut(c) {
                *a = a.wrapping_add(v);
            }
            if c + 1 == usize::from(self.channels) {
                f += 1;
            }
        });
        sums.into()
    }

    /// Calls `put(channel, raw value)` for frames `first..end`, frame-major,
    /// reading `words` (the `data` bytes from `u32` word `word0`).
    fn values(
        &self,
        words: &[u8],
        word0: u64,
        first: u32,
        end: u32,
        mut put: impl FnMut(usize, i32),
    ) {
        let ch = u64::from(self.channels);
        let w32 = |i: u64| -> u64 {
            let at = i.checked_sub(word0).map_or(usize::MAX, |i| i as usize * 4);
            u64::from(u32::from_le_bytes(word(words, at)))
        };
        let mut f = first;
        while f < end {
            let Some((mut bit, bits)) = self.locate(f) else {
                return;
            };
            let k = self.segs.partition_point(|s| s.end <= f);
            let run_end = self.segs.get(k).map_or(end, |s| s.end.min(end));
            let b = u32::from(bits);
            for _ in f..run_end {
                let (j, bi) = (bit / 32, (bit % 32) as u32);
                for c in 0..ch {
                    // Stream word `j` of channel `c` is data word `j·ch + c`.
                    let window = (w32(j * ch + c) << 32) | w32((j + 1) * ch + c);
                    let raw = (window << bi) >> (64 - b);
                    // Sign-extend the `b`-bit value.
                    let v = ((raw << (64 - b)) as i64 >> (64 - b)) as i32;
                    put(c as usize, v);
                }
                bit += u64::from(b);
            }
            f = run_end;
        }
    }

    /// Decodes frames `first..first + count` from `words` (the `data` bytes
    /// from `u32` word `word0`, covering [`Self::words_of`]), calling `put`
    /// with each value (frame-major, channel-minor) widened to 24 bits.
    pub(crate) fn decode(
        &self,
        words: &[u8],
        word0: u64,
        first: u32,
        count: u32,
        mut put: impl FnMut(i32),
    ) {
        let shift = 24 - u32::from(self.source_bits);
        let end = first.saturating_add(count).min(self.frames);
        let start = self.start(first);
        let delta = self.delta();
        let mut acc = self
            .checkpoints
            .get((start / CHECKPOINT) as usize)
            .copied()
            .unwrap_or_default();
        let last = usize::from(self.channels) - 1;
        let mut f = start;
        self.values(words, word0, start, end, |c, v| {
            let x = if delta {
                acc.get_mut(c).map_or(0, |a| {
                    *a = a.wrapping_add(v);
                    *a
                })
            } else {
                v
            };
            if f >= first {
                put(x << shift);
            }
            if c == last {
                f += 1;
            }
        });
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
    /// grouped into 32-bit words.
    #[derive(Default)]
    struct Bits(Vec<bool>);
    impl Bits {
        fn push(&mut self, v: i32, bits: u32) {
            for i in (0..bits).rev() {
                self.0.push((v >> i) & 1 == 1);
            }
        }
        fn pad_to_word(&mut self) {
            while !self.0.len().is_multiple_of(32) {
                self.0.push(false);
            }
        }
        fn words(&self) -> Vec<u32> {
            self.0
                .chunks(32)
                .map(|w| w.iter().fold(0u32, |a, &b| (a << 1) | u32::from(b)) << (32 - w.len()))
                .collect()
        }
    }

    /// Builds a `ttpw` RIFF with format `tag`: `runs` are (bits, frames of
    /// stored values per channel). Each channel gets its own stream; the
    /// streams' words are dealt out in turn.
    fn build(tag: u16, channels: u16, source_bits: u16, runs: &[(u32, Vec<Vec<i32>>)]) -> Vec<u8> {
        let ch = usize::from(channels);
        let mut streams: Vec<Bits> = (0..ch).map(|_| Bits::default()).collect();
        let mut table = Vec::new();
        let mut end = 0u32;
        for (b, frames) in runs {
            streams.iter_mut().for_each(Bits::pad_to_word);
            let offset = (streams[0].0.len() / 32) as u32;
            for frame in frames {
                for (stream, &v) in streams.iter_mut().zip(frame) {
                    stream.push(v, *b);
                }
            }
            end += frames.len() as u32;
            table.push((end, offset, *b));
        }
        streams.iter_mut().for_each(Bits::pad_to_word);
        let words: Vec<Vec<u32>> = streams.iter().map(Bits::words).collect();
        let per = words[0].len();
        let data: Vec<u8> = (0..per)
            .flat_map(|i| words.iter().map(move |w| w[i]))
            .flat_map(u32::to_le_bytes)
            .collect();
        let mut fmt = Vec::new();
        fmt.extend(tag.to_le_bytes());
        fmt.extend(channels.to_le_bytes());
        fmt.extend(44_100u32.to_le_bytes());
        fmt.extend(source_bits.to_le_bytes());
        fmt.extend((table.len() as u16).to_le_bytes());
        fmt.extend(end.to_le_bytes());
        fmt.extend((per as u32).to_le_bytes());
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

    /// Decodes a window the way the stream source does: only its words.
    fn window(t: &Ttpw, riff: &[u8], first: u32, count: u32) -> Vec<i32> {
        let (w0, w1) = t.words_of(first, first + count).unwrap();
        let data = &riff[t.data.0 as usize..][..t.data.1 as usize];
        let words = &data[(w0 as usize * 4).min(data.len())..(w1 as usize * 4).min(data.len())];
        let mut out = Vec::new();
        t.decode(words, w0, first, count, |v| out.push(v));
        out
    }

    /// Every `(first, count)` window equals the matching slice of `want`.
    fn assert_windows(t: &Ttpw, riff: &[u8], want: &[i32]) {
        let ch = usize::from(t.channels);
        assert_eq!(window(t, riff, 0, t.frames), want);
        for first in 0..t.frames {
            for count in 1..=t.frames - first {
                let at = first as usize * ch;
                let got = window(t, riff, first, count);
                assert_eq!(got, want[at..at + count as usize * ch], "{first}+{count}");
            }
        }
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
        let riff = build(1, 2, 20, &runs);
        let t = of(&riff).unwrap();
        assert_eq!((t.channels, t.frames, t.segs.len()), (2, 16, 3));
        let want: Vec<i32> = runs
            .iter()
            .flat_map(|(_, f)| f.iter().flatten().map(|v| v << 4))
            .collect();
        assert_windows(&t, &riff, &want);
    }

    /// Tag 3 stores differences: every window is the running sum, including
    /// windows that start past a checkpoint.
    #[test]
    fn difference_coded_samples_decode_to_their_running_sum_from_any_frame() {
        let frames = CHECKPOINT * 2 + 9;
        let diffs: Vec<Vec<i32>> = (0..frames as i32)
            .map(|i| vec![(i % 7) - 3, 2 - (i % 5)])
            .collect();
        let half = diffs.len() / 2;
        let runs = vec![(6, diffs[..half].to_vec()), (4, diffs[half..].to_vec())];
        let riff = build(3, 2, 18, &runs);
        let t = of(&riff).unwrap();
        let mut sums = [0i32; 2];
        let want: Vec<i32> = diffs
            .iter()
            .flat_map(|d| {
                sums[0] += d[0];
                sums[1] += d[1];
                [sums[0] << 6, sums[1] << 6]
            })
            .collect();
        assert_windows(&t, &riff, &want);
    }

    #[test]
    fn a_table_that_does_not_reach_the_frame_count_is_rejected() {
        let mut riff = build(1, 1, 18, &[(5, vec![vec![1], vec![-2]])]);
        // fmt body starts at 20; frames sit at body offset 12.
        riff[32..36].copy_from_slice(&3u32.to_le_bytes());
        assert!(of(&riff).is_err());
    }
}
