//! Toontrack `ttpw`: one sample inside a Superior Drummer / EZdrummer `.obw`
//! bank (RIFF `ttbw`). Format layout:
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
//! - A segment of width 0 stores nothing: its frames are 0 (a held sum for
//!   tag 3) and the cursor stays put. Both tag 1 (value lands below one LSB)
//!   and tag 3 (when the word under the cursor is 0) match this rule; observed
//!   banks use widths 2..=20.
//! - A tag with bit 0 clear (0, 2) is plain PCM: each channel's stream holds
//!   little-endian signed values of 1 byte (source bits ≤ 8), 2 bytes (≤ 16)
//!   or 3 bytes (wider), one per frame, with no segment widths; full scale is
//!   that container's.
//!
//! Values are integers at the source width (full scale `2^(source bits − 1)`,
//! no dither or offset), so they widen to 24-bit exactly.

use std::io;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};

/// One run of frames stored at one bit width.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Seg {
    /// First frame after the run.
    pub end: u32,
    /// Bit offset of the run's first value in each channel's stream.
    pub bit: u64,
    /// 0 for a silent run that stores nothing.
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
    /// Tag 3: running-sum checkpoints, filled as decodes pass them.
    sums: Option<Sums>,
    /// Plain PCM (tag bit 0 clear): bytes per little-endian value.
    pub plain: Option<u8>,
}

/// Frames between running-sum checkpoints of a difference-coded sample.
const CHECKPOINT: u32 = 64;

/// Largest `fmt ` chunk read: a long hit has a few hundred segments.
const MAX_FMT: u64 = 1 << 20;

/// Running sums of a difference-coded sample: entry `k` holds both
/// channels' sums before frame `k · CHECKPOINT` (channel 0 in the low half),
/// and entries `..known` are filled. Open reads none of `data`; a decode
/// starts from the last filled entry at or before its first frame and fills
/// every entry it passes, so streaming in order extends them for free and a
/// jump past them decodes from the last one once.
///
/// Concurrent decoders write identical values (a pure function of `data`)
/// and publish `known` with `Release` after the entries below it.
#[derive(Debug)]
struct Sums {
    at: Box<[AtomicU64]>,
    known: AtomicUsize,
}

impl Sums {
    fn new(frames: u32) -> Self {
        let n = frames.div_ceil(CHECKPOINT).max(1) as usize;
        Self {
            at: (0..n).map(|_| AtomicU64::new(0)).collect(),
            // Entry 0: every channel starts from 0.
            known: AtomicUsize::new(1),
        }
    }

    /// The last filled entry at or before entry `k`, and its sums.
    fn before(&self, k: usize) -> (usize, [i32; 2]) {
        let k = k.min(self.known.load(Ordering::Acquire).saturating_sub(1));
        let packed = self.at.get(k).map_or(0, |a| a.load(Ordering::Relaxed));
        (k, [packed as u32 as i32, (packed >> 32) as u32 as i32])
    }

    /// Records `acc`, the sums before entry `k`'s frame. A decode fills its
    /// entries in order from a filled one, so `k <= known` here.
    fn fill(&self, k: usize, acc: [i32; 2]) {
        if k < self.known.load(Ordering::Relaxed) {
            return;
        }
        if let Some(a) = self.at.get(k) {
            let [l, r] = acc.map(|s| u64::from(s as u32));
            a.store(l | r << 32, Ordering::Relaxed);
            self.known.fetch_max(k + 1, Ordering::Release);
        }
    }
}

/// A cache of what `data` implies: takes with the same header are equal.
impl PartialEq for Sums {
    fn eq(&self, other: &Self) -> bool {
        self.at.len() == other.at.len()
    }
}

impl Eq for Sums {}

/// Parses the `ttpw` RIFF at the start of a region of `size` bytes, reading
/// its chunk headers and `fmt ` only.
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
                return format(&f, (pos + 8, len.min(size - pos - 8)));
            }
            _ => {}
        }
        pos += 8 + len + (len & 1);
    }
    Err(invalid("ttpw without data"))
}

/// The header.
fn format(f: &[u8], data: (u64, u64)) -> io::Result<Ttpw> {
    let u16le = |i: usize| u16::from_le_bytes(word(f, i));
    let u32le = |i: usize| u32::from_le_bytes(word(f, i));
    let tag = u16le(0);
    let delta = match tag {
        1 => false,
        3 => true,
        0 | 2 => false,
        tag => return Err(unsupported(&format!("ttpw format tag {tag}"))),
    };
    let channels = u8::try_from(u16le(2))
        .ok()
        .filter(|c| (1..=2).contains(c))
        .ok_or_else(|| unsupported(&format!("ttpw with {} channels", u16le(2))))?;
    let (frames, words) = (u32le(12), u32le(16));
    if tag & 1 == 0 {
        // Plain PCM: one value per frame in each channel's stream, byte width
        // chosen from the source bit depth.
        let width = match u16le(8) {
            0..=8 => 1,
            9..=16 => 2,
            _ => 3,
        };
        let bits = u64::from(frames) * u64::from(width) * 8;
        if bits > u64::from(words) * 32 || u64::from(words) * u64::from(channels) * 4 > data.1 {
            return Err(invalid("ttpw plain data shorter than its frames"));
        }
        return Ok(Ttpw {
            channels,
            rate: u32le(4),
            source_bits: width * 8,
            frames,
            data,
            segs: Box::new([Seg {
                end: frames,
                bit: 0,
                bits: width * 8,
            }]),
            sums: None,
            plain: Some(width),
        });
    }
    let source_bits = u8::try_from(u16le(8))
        .ok()
        .filter(|b| (1..=24).contains(b))
        .ok_or_else(|| unsupported(&format!("ttpw {}-bit source", u16le(8))))?;
    let n = usize::from(u16le(10));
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
            .filter(|b| *b <= 32)
            .ok_or_else(|| invalid(&format!("ttpw segment of {bits} bits")))?;
        let bit = u64::from(offset) * 32;
        if segs.last().is_some_and(|prev: &Seg| bit < prev.bit) {
            return Err(invalid("ttpw segment offsets run backwards"));
        }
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
    Ok(Ttpw {
        channels,
        rate: u32le(4),
        source_bits,
        frames,
        data,
        segs: segs.into(),
        sums: delta.then(|| Sums::new(frames)),
        plain: None,
    })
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

    /// The first frame a decode of `first..` must start from: the last
    /// filled checkpoint at or before it for difference-coded samples. Only
    /// moves later as decodes fill checkpoints.
    fn start(&self, first: u32) -> u32 {
        match &self.sums {
            Some(sums) => sums.before((first / CHECKPOINT) as usize).0 as u32 * CHECKPOINT,
            None => first,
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

    /// Whether `words` (from `u32` word `word0`) hold every bit of frames
    /// `start..end`, slack aside.
    fn covers(&self, words: &[u8], word0: u64, start: u32, end: u32) -> bool {
        let ch = u64::from(self.channels);
        let (Some((from, _)), Some((last, bits))) = (
            self.locate(start),
            end.checked_sub(1).and_then(|e| self.locate(e)),
        ) else {
            return false;
        };
        word0 <= from / 32 * ch
            && word0 + words.len() as u64 / 4 >= (last + u64::from(bits)).div_ceil(32) * ch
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
        if let Some(width) = self.plain {
            let w = u64::from(width);
            let byte = |c: u64, i: u64| -> u64 {
                // Stream byte `i` of channel `c`: byte `i % 4` of data word `(i / 4)·ch + c`.
                (w32((i / 4) * ch + c) >> ((i % 4) * 8)) & 0xFF
            };
            for f in first..end {
                for c in 0..ch {
                    let at = u64::from(f) * w;
                    let raw = (0..w).rev().fold(0u64, |v, k| v << 8 | byte(c, at + k));
                    let b = 64 - 8 * w as u32;
                    put(c as usize, ((raw << b) as i64 >> b) as i32);
                }
            }
            return;
        }
        let mut f = first;
        while f < end {
            let Some((mut bit, bits)) = self.locate(f) else {
                return;
            };
            let k = self.segs.partition_point(|s| s.end <= f);
            let run_end = self.segs.get(k).map_or(end, |s| s.end.min(end));
            let b = u32::from(bits);
            if b == 0 {
                // A silent run: zeros, and no bits to step over.
                for _ in f..run_end {
                    (0..ch).for_each(|c| put(c as usize, 0));
                }
                f = run_end;
                continue;
            }
            // Specialize the two channel layouts outside the frame loop.
            // Casting before the right shift sign-extends the top b bits.
            let mut run = |channels: u64| {
                for _ in f..run_end {
                    let j = bit / 32 * channels;
                    let bi = (bit % 32) as u32;
                    for c in 0..channels {
                        let window = (w32(j + c) << 32) | w32(j + channels + c);
                        put(c as usize, ((window << bi) as i64 >> (64 - b)) as i32);
                    }
                    bit += u64::from(b);
                }
            };
            if ch == 1 {
                run(1);
            } else {
                run(2);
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
        let Some(checkpoints) = &self.sums else {
            self.values(words, word0, first, end, |_, v| put(v << shift));
            return;
        };
        // From the last filled checkpoint: never before the one
        // `words_of` saw, as checkpoints only fill in.
        let (k, mut acc) = checkpoints.before((first / CHECKPOINT) as usize);
        let start = k as u32 * CHECKPOINT;
        // Words that miss part of the run would cache wrong sums.
        let sums = self.covers(words, word0, start, end).then_some(checkpoints);
        let last = usize::from(self.channels) - 1;
        let mut f = start;
        self.values(words, word0, start, end, |c, v| {
            if c == 0
                && f.is_multiple_of(CHECKPOINT)
                && let Some(s) = sums
            {
                s.fill((f / CHECKPOINT) as usize, acc);
            }
            let x = acc.get_mut(c).map_or(0, |a| {
                *a = a.wrapping_add(v);
                *a
            });
            if f >= first {
                put(x << shift);
            }
            if c == last {
                f += 1;
            }
        });
        if f == end
            && end.is_multiple_of(CHECKPOINT)
            && let Some(s) = sums
        {
            s.fill((end / CHECKPOINT) as usize, acc);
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

    /// Bit 0 clear is plain PCM (B2): each channel's word stream holds
    /// little-endian values of `⌈source bits / 8⌉` bytes. Oracle: an
    /// independent byte writer per channel, then the words dealt out.
    #[test]
    fn plain_tags_decode_little_endian_values_per_channel_stream() {
        for (tag, channels, source_bits) in [(0u16, 2u16, 24u16), (2, 1, 20), (0, 2, 16)] {
            let width = usize::from(source_bits.div_ceil(8));
            let frames = 23u32;
            let full = 1i64 << (8 * width - 1);
            let value = |f: u32, c: u16| {
                let x = i64::from(f) * (full / 13) - full + i64::from(c) * 977;
                x.clamp(-full, full - 1) as i32
            };
            let streams: Vec<Vec<u8>> = (0..channels)
                .map(|c| {
                    let mut b: Vec<u8> = (0..frames)
                        .flat_map(|f| value(f, c).to_le_bytes().into_iter().take(width))
                        .collect();
                    b.resize(b.len().div_ceil(4) * 4, 0);
                    b
                })
                .collect();
            let words = streams[0].len() / 4;
            let data: Vec<u8> = (0..words)
                .flat_map(|i| {
                    streams
                        .iter()
                        .flat_map(move |s| s[i * 4..i * 4 + 4].to_vec())
                })
                .collect();
            let mut fmt = Vec::new();
            fmt.extend(tag.to_le_bytes());
            fmt.extend(channels.to_le_bytes());
            fmt.extend(44_100u32.to_le_bytes());
            fmt.extend(source_bits.to_le_bytes());
            fmt.extend(0u16.to_le_bytes());
            fmt.extend(frames.to_le_bytes());
            fmt.extend((words as u32).to_le_bytes());
            let mut riff = b"RIFF\0\0\0\0ttpw".to_vec();
            for (id, body) in [(b"fmt ", fmt), (b"data", data)] {
                riff.extend(id);
                riff.extend((body.len() as u32).to_le_bytes());
                riff.extend(body);
            }
            let t = of(&riff).unwrap();
            let shift = 24 - 8 * width as u32;
            let want: Vec<i32> = (0..frames)
                .flat_map(|f| (0..channels).map(move |c| value(f, c) << shift))
                .collect();
            assert_windows(&t, &riff, &want);
        }
    }

    #[test]
    fn a_table_that_does_not_reach_the_frame_count_is_rejected() {
        let mut riff = build(1, 1, 18, &[(5, vec![vec![1], vec![-2]])]);
        // fmt body starts at 20; frames sit at body offset 12.
        riff[32..36].copy_from_slice(&3u32.to_le_bytes());
        assert!(of(&riff).is_err());
    }

    #[test]
    fn backwards_segment_offsets_cannot_invert_a_read_range() {
        let mut riff = build(1, 1, 18, &[(8, vec![vec![1]; 16]), (8, vec![vec![2]; 16])]);
        // Each run takes four words. Reverse their offsets without going out of bounds.
        riff[44..48].copy_from_slice(&4u32.to_le_bytes());
        riff[56..60].copy_from_slice(&0u32.to_le_bytes());
        assert!(of(&riff).is_err());
    }

    /// A zero-width run stores nothing: each of its frames is 0 (a held sum
    /// for tag 3) and the next run starts at the same word.
    #[test]
    fn zero_width_runs_are_silent_and_take_no_bits() {
        for tag in [1u16, 3] {
            let runs = vec![
                (7, (0..5).map(|i| vec![i * 9 - 20, 31 - i * 13]).collect()),
                (0, vec![vec![0, 0]; 70]),
                (
                    9,
                    (0..6).map(|i| vec![200 - i * 77, i * 41 - 256]).collect(),
                ),
                (0, vec![vec![0, 0]; 3]),
            ];
            let riff = build(tag, 2, 20, &runs);
            let t = of(&riff).unwrap();
            assert_eq!((t.frames, t.segs.len()), (84, 4));
            let mut sums = [0i32; 2];
            let want: Vec<i32> = runs
                .iter()
                .flat_map(|(_, f)| f.iter())
                .flat_map(|v| {
                    if tag == 3 {
                        sums = [sums[0] + v[0], sums[1] + v[1]];
                        [sums[0] << 4, sums[1] << 4]
                    } else {
                        [v[0] << 4, v[1] << 4]
                    }
                })
                .collect();
            assert_windows(&t, &riff, &want);
        }
    }

    /// Plain PCM decoding: after the word de-interleave each channel's stream
    /// holds little-endian values of 1 byte (source bits ≤ 8, scaled `2^-7`),
    /// 2 bytes (≤ 16, `2^-15`) or 3 bytes (any wider source, `(v << 8) · 2^-31`);
    /// `data` is `channels · words · 4` bytes.
    /// Oracle: arbitrary stream bytes, turned to floats by that formula,
    /// must equal the decoded 24-bit values `· 2^-23`.
    #[test]
    fn plain_tags_match_the_reference_float_decode() {
        let mut seed = 0x2545_f491_u32;
        let mut byte = move || {
            seed ^= seed << 13;
            seed ^= seed >> 17;
            seed ^= seed << 5;
            (seed >> 24) as u8
        };
        for (tag, channels, source_bits) in [
            (0u16, 1u16, 8u16),
            (2, 2, 12),
            (0, 2, 20),
            (2, 1, 24),
            (0, 2, 32),
        ] {
            let width = match source_bits {
                0..=8 => 1,
                9..=16 => 2,
                _ => 3,
            };
            let frames = 37usize;
            let words = (frames * width).div_ceil(4);
            let streams: Vec<Vec<u8>> = (0..channels)
                .map(|_| (0..words * 4).map(|_| byte()).collect())
                .collect();
            let reference = |s: &[u8], f: usize| -> f64 {
                let v = &s[f * width..][..width];
                match width {
                    1 => f64::from(v[0] as i8) / 128.0,
                    2 => f64::from(i16::from_le_bytes([v[0], v[1]])) / 32_768.0,
                    _ => {
                        let u = u32::from_le_bytes([v[0], v[1], v[2], 0]);
                        f64::from((u << 8) as i32) / 2_147_483_648.0
                    }
                }
            };
            let mut data = Vec::new();
            for i in 0..words {
                for s in &streams {
                    data.extend(&s[i * 4..i * 4 + 4]);
                }
            }
            assert_eq!(data.len(), usize::from(channels) * words * 4);
            let mut fmt = Vec::new();
            fmt.extend(tag.to_le_bytes());
            fmt.extend(channels.to_le_bytes());
            fmt.extend(48_000u32.to_le_bytes());
            fmt.extend(source_bits.to_le_bytes());
            fmt.extend(0u16.to_le_bytes());
            fmt.extend((frames as u32).to_le_bytes());
            fmt.extend((words as u32).to_le_bytes());
            let mut riff = b"RIFF\0\0\0\0ttpw".to_vec();
            for (id, body) in [(b"fmt ", fmt), (b"data", data)] {
                riff.extend(id);
                riff.extend((body.len() as u32).to_le_bytes());
                riff.extend(body);
            }
            let t = of(&riff).unwrap_or_else(|e| panic!("{tag}/{source_bits}: {e}"));
            let got: Vec<f64> = window(&t, &riff, 0, frames as u32)
                .into_iter()
                .map(|v| f64::from(v) / 8_388_608.0)
                .collect();
            let want: Vec<f64> = (0..frames)
                .flat_map(|f| streams.iter().map(move |s| reference(s, f)))
                .collect();
            assert_eq!(got, want, "tag {tag}, {source_bits}-bit");
        }
    }

    /// A long difference-coded take: stereo, runs of several widths.
    fn long_delta(frames: u32) -> (Vec<u8>, Vec<i32>) {
        let diffs: Vec<Vec<i32>> = (0..frames as i32)
            .map(|i| vec![((i * 37) % 23) - 11, 9 - ((i * 11) % 19)])
            .collect();
        let mut runs = Vec::new();
        let mut at = 0;
        for (k, len) in [700usize, 1_300, 64, 2_000].iter().cycle().enumerate() {
            if at >= diffs.len() {
                break;
            }
            let end = (at + len).min(diffs.len());
            runs.push(([6, 5, 8, 7][k % 4], diffs[at..end].to_vec()));
            at = end;
        }
        let riff = build(3, 2, 20, &runs);
        let mut sums = [0i32; 2];
        let want = diffs
            .iter()
            .flat_map(|d| {
                sums = [sums[0] + d[0], sums[1] + d[1]];
                [sums[0] << 4, sums[1] << 4]
            })
            .collect();
        (riff, want)
    }

    /// Opening a difference-coded take reads its header, not its payload.
    #[test]
    fn opening_a_difference_coded_take_reads_only_its_header() {
        let (riff, _) = long_delta(40_000);
        let read = std::cell::Cell::new(0usize);
        let t = parse(riff.len() as u64, |pos, out| {
            read.set(read.get() + out.len());
            let at = pos as usize;
            out.copy_from_slice(&riff[at..at + out.len()]);
            Ok(())
        })
        .unwrap();
        let header = riff.len() - t.data.1 as usize;
        assert!(t.data.1 > 50_000, "payload {}", t.data.1);
        assert!(
            read.get() <= header,
            "read {} of a {header}-byte header",
            read.get()
        );
    }

    /// Reads in any order, from any number of threads, decode the running
    /// sum; streaming in order never re-reads more than a checkpoint.
    #[test]
    fn difference_coded_reads_in_any_order_match_the_sequential_sum() {
        let frames = 9_000;
        let (riff, want) = long_delta(frames);
        let check = |t: &Ttpw, first: u32, count: u32| {
            let count = count.min(frames - first);
            let at = first as usize * 2;
            assert_eq!(
                window(t, &riff, first, count),
                want[at..at + count as usize * 2],
                "{first}+{count}"
            );
        };
        // Far forward first, then back, then scattered.
        let t = of(&riff).unwrap();
        let mut x = 12_345u32;
        for (first, count) in [(8_100, 500), (3, 61), (4_160, 64), (8_999, 1)] {
            check(&t, first, count);
        }
        for _ in 0..300 {
            x = x.wrapping_mul(1_103_515_245).wrapping_add(12_345);
            check(&t, (x >> 8) % frames, 1 + (x >> 4) % 700);
        }
        // Concurrent readers on a fresh take.
        let t = of(&riff).unwrap();
        std::thread::scope(|s| {
            for k in 0..4u32 {
                let (t, check) = (&t, &check);
                s.spawn(move || {
                    let mut x = k * 7_919 + 1;
                    for _ in 0..150 {
                        x = x.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                        check(t, (x >> 8) % frames, 1 + (x >> 3) % 900);
                    }
                });
            }
        });
        // Streaming in order: each page's words span at most one checkpoint
        // of frames before it (widths are at most 8 bits, 2 channels).
        let t = of(&riff).unwrap();
        let page = 509;
        let most = (u64::from(page + CHECKPOINT) * 8).div_ceil(32) * 2 + 6;
        let mut first = 0;
        while first < frames {
            let end = (first + page).min(frames);
            let (w0, w1) = t.words_of(first, end).unwrap();
            assert!(w1 - w0 <= most, "{first}: {w0}..{w1}");
            check(&t, first, end - first);
            first = end;
        }
    }
}
