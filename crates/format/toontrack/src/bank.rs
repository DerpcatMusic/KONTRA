//! A sound bank `Sounds/soundbN.obw`: RIFF form `ttbw` with chunk `oidx` (the
//! index) and chunk `data` (one nested RIFF per take). Decoded from the banks
//! themselves (`docs/specs/toontrack-format.md`, F3, F4b); every bank of
//! SL-Avatar (13), SL-Perc, SL-SD3_Electronic and SL-Dummy parses to the
//! exact end of its index and its entries tile `data` exactly.
//!
//! `oidx` (B4, B5) `[ref]`:
//! - `u8 P`. From 4 up, `u8 version`, then the record size (at least 10),
//!   the group header size (at least 2) and the width of a hit's group
//!   count (at least 1), then `P − 4` pad bytes. Under 4 it is the older
//!   index: `P` pad bytes, 6-byte records without an offset, 2-byte group
//!   headers, 1-byte group counts.
//! - `u8 mics`, then `mics` names (`\0`-ended): the bank's mic channels. A
//!   stereo pair (`Oh` + `OhR` in `soundstats`) is one channel here and one
//!   stereo take in `data`.
//! - Then hits to the end of the chunk (a trailing `\0` pads it): the hit
//!   name without its layer letter (`KD01_01_FK_FH_R`), a `u32` we do not
//!   read, the group count, and per group `u8 mic` (index into the bank's
//!   mics) and `u8 count` (padded to the group header size), then `count`
//!   records of `u32 stored offset` (not in the older index), `u8 layer
//!   letter, u8 round robin (from 1), u32 size`, padded to the record size.
//!
//! Takes are contiguous in index order: take `k` starts where `k - 1` ended,
//! and the last ends at the end of `data`. The stored offset is that start in
//! SL-Avatar; SD3 banks store it masked by a per-bank constant (start XOR the
//! first take's stored value), so positions come from the sizes and the
//! stored values are only checked. Some SD3 banks (8,488 of SL-Perc's 10,200
//! takes, each carrying a `smpl` chunk) undercount the outer RIFF header size
//! by 8 bytes relative to the `data` chunk end and `take.size`, so `Head::riff`
//! takes `max(riff_total, data_end).min(take.size)`.

use std::io;

use kontra_format::io::ReadAt;

/// One recorded take of one mic channel.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Take {
    /// Velocity layer letter (`b'A'`, softest name first).
    pub layer: u8,
    /// Round robin, from 1.
    pub rr: u8,
    /// Byte offset of the take's RIFF in the bank file.
    pub offset: u64,
    /// Bytes the index gives the take.
    pub size: u64,
}

/// A hit's takes on one of the bank's mic channels.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MicTakes {
    /// Index into [`Bank::mics`].
    pub mic: u8,
    pub takes: Vec<Take>,
}

/// One hit (articulation of one drum with one tool) in a bank.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BankHit {
    /// `<drum>_<position>_<tool>_<articulation>`, no layer letter.
    pub name: String,
    pub mics: Vec<MicTakes>,
}

/// A bank's index.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Bank {
    /// The bank's mic channels.
    pub mics: Vec<String>,
    pub hits: Vec<BankHit>,
    /// Takes whose stored offset disagrees with its position under the
    /// bank's mask (0 on every measured bank).
    pub offset_mismatches: usize,
}

/// Reads the index of the bank in `file`.
///
/// # Errors
/// `InvalidData` when the RIFF, the index or the take sizes do not fit.
pub fn read(file: &impl ReadAt) -> io::Result<Bank> {
    let mut head = [0; 12];
    file.read_exact_at(0, &mut head)?;
    if head.get(..4) != Some(b"RIFF") || head.get(8..12) != Some(b"ttbw") {
        return Err(invalid("not a ttbw bank"));
    }
    let mut pos = 12u64;
    let mut index = None;
    loop {
        let mut chunk = [0; 8];
        file.read_exact_at(pos, &mut chunk)?;
        let len = u64::from(le32(&chunk, 4));
        match chunk.get(..4) {
            Some(b"oidx") => {
                let mut body = vec![0; usize::try_from(len).map_err(|_| invalid("oidx size"))?];
                file.read_exact_at(pos + 8, &mut body)?;
                index = Some(body);
            }
            Some(b"data") => {
                let body = index.ok_or_else(|| invalid("bank data before its index"))?;
                return parse_index(&body, pos + 8, len);
            }
            _ => {}
        }
        pos += 8 + len + (len & 1);
    }
}

/// Parses an `oidx` body whose takes live in `data_len` bytes from `data_start`.
///
/// # Errors
/// `InvalidData` when the index is cut short or its takes overrun `data`.
pub fn parse_index(body: &[u8], data_start: u64, data_len: u64) -> io::Result<Bank> {
    let mut r = Cursor { body, at: 0 };
    let layout = Layout::read(&mut r)?;
    let mics = (0..r.u8()?)
        .map(|_| r.cstr())
        .collect::<io::Result<Vec<_>>>()?;
    let mut bank = Bank {
        mics,
        ..Bank::default()
    };
    let (mut next, mut mask) = (0u64, None);
    while r.at < body.len() {
        if body
            .get(r.at..)
            .is_some_and(|rest| rest.iter().all(|&b| b == 0))
        {
            break;
        }
        let name = r.cstr()?;
        r.take(4)?;
        let mut mics = Vec::new();
        let groups = r
            .take(layout.count)?
            .iter()
            .rev()
            .fold(0usize, |n, &b| n << 8 | usize::from(b));
        for _ in 0..groups {
            let mic = r.u8()?;
            let count = r.u8()?;
            r.take(layout.group - 2)?;
            if usize::from(mic) >= bank.mics.len() {
                return Err(invalid("take of an unknown mic"));
            }
            let mut takes = Vec::new();
            for _ in 0..count {
                let stored = if layout.offset {
                    Some(u64::from(r.u32()?))
                } else {
                    None
                };
                let (layer, rr, size) = (r.u8()?, r.u8()?, u64::from(r.u32()?));
                r.take(layout.record - layout.fixed())?;
                if let Some(stored) = stored {
                    let mask = *mask.get_or_insert(stored ^ next);
                    bank.offset_mismatches += usize::from(stored ^ mask != next);
                }
                takes.push(Take {
                    layer,
                    rr,
                    offset: data_start + next,
                    size,
                });
                next += size;
            }
            mics.push(MicTakes { mic, takes });
        }
        bank.hits.push(BankHit { name, mics });
    }
    if next > data_len {
        return Err(invalid("bank takes overrun its data"));
    }
    Ok(bank)
}

/// The strides an `oidx` header gives (B4).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Layout {
    /// Bytes per take record.
    pub record: usize,
    /// Bytes per group header.
    pub group: usize,
    /// Bytes of a hit's group count.
    pub count: usize,
    /// Records start with the stored offset (`P ≥ 4`).
    pub offset: bool,
}

impl Layout {
    /// Every measured SL-Avatar and SD3 bank's.
    pub const MEASURED: Self = Self {
        record: 10,
        group: 2,
        count: 1,
        offset: true,
    };

    /// The older index (`P < 4`).
    pub const OLDER: Self = Self {
        record: 6,
        group: 2,
        count: 1,
        offset: false,
    };

    /// Bytes of a record's known fields.
    #[must_use]
    pub const fn fixed(self) -> usize {
        if self.offset { 10 } else { 6 }
    }

    fn read(r: &mut Cursor<'_>) -> io::Result<Self> {
        let p = usize::from(r.u8()?);
        if p < 4 {
            r.take(p)?;
            return Ok(Self::OLDER);
        }
        let _version = r.u8()?;
        let record = usize::from(r.u8()?).max(10);
        let group = usize::from(r.u8()?).max(2);
        let count = usize::from(r.u8()?).max(1);
        r.take(p - 4)?;
        Ok(Self {
            record,
            group,
            count,
            offset: true,
        })
    }
}

struct Cursor<'a> {
    body: &'a [u8],
    at: usize,
}

impl Cursor<'_> {
    fn take(&mut self, n: usize) -> io::Result<&[u8]> {
        let out = self
            .body
            .get(self.at..self.at + n)
            .ok_or_else(|| invalid("bank index cut short"))?;
        self.at += n;
        Ok(out)
    }

    fn u8(&mut self) -> io::Result<u8> {
        self.take(1).map(|b| b.first().copied().unwrap_or(0))
    }

    fn u32(&mut self) -> io::Result<u32> {
        self.take(4).map(|b| le32(b, 0))
    }

    fn cstr(&mut self) -> io::Result<String> {
        let rest = self.body.get(self.at..).unwrap_or_default();
        let len = rest
            .iter()
            .position(|&b| b == 0)
            .ok_or_else(|| invalid("bank name without its end"))?;
        let name = String::from_utf8_lossy(rest.get(..len).unwrap_or_default()).into_owned();
        self.at += len + 1;
        Ok(name)
    }
}

/// What a take's RIFF holds, for [`kontra_ir::Sample`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Head {
    pub channels: u8,
    pub rate: u32,
    pub frames: u64,
    /// Bytes of the take's RIFF, its header included.
    pub riff: u64,
}

/// Reads the head of the take at `offset`: a `ttpw` (F4) or a plain `WAVE`
/// (SL-Dummy stores one).
///
/// # Errors
/// `InvalidData` when there is no RIFF or no usable `fmt `.
pub fn head(file: &impl ReadAt, offset: u64, size: u64) -> io::Result<Head> {
    // A normal take fits RIFF, fmt and the data chunk header in one read.
    // Skip long ancillary chunks by offset without fetching their payload.
    let mut prefix = [0; 128];
    let count = size.min(prefix.len() as u64) as usize;
    let prefix = prefix
        .get_mut(..count)
        .ok_or_else(|| invalid("take prefix size"))?;
    // An index can include padding after the RIFF. Only require bytes
    // actually used by the parser, even if the lookahead reads short.
    let count = match file.read_at(offset, prefix) {
        Err(e) if e.kind() == io::ErrorKind::Interrupted => 0,
        result => result?,
    };
    let read = |at: u64, dst: &mut [u8]| {
        let end = at
            .checked_add(dst.len() as u64)
            .filter(|&end| end <= size)
            .ok_or_else(|| invalid("truncated take header"))?;
        if end <= count as u64
            && let Some(bytes) = prefix.get(at as usize..end as usize)
        {
            dst.copy_from_slice(bytes);
            Ok(())
        } else {
            file.read_exact_at(
                offset
                    .checked_add(at)
                    .ok_or_else(|| invalid("take offset overflow"))?,
                dst,
            )
        }
    };
    let mut riff = [0; 12];
    read(0, &mut riff)?;
    if riff.get(..4) != Some(b"RIFF") {
        return Err(invalid("take is not a RIFF"));
    }
    let total = (u64::from(le32(&riff, 4)) + 8).min(size);
    let form = riff.get(8..12).unwrap_or_default();
    let mut pos = 12;
    let mut fmt = None;
    let mut data_end = 0u64;
    while pos + 8 <= size {
        let mut chunk = [0; 8];
        read(pos, &mut chunk)?;
        let len = u64::from(le32(&chunk, 4));
        match chunk.get(..4) {
            Some(b"fmt ") => {
                let mut f = [0; 20];
                let n = usize::try_from(len.min(20)).unwrap_or(0);
                read(pos + 8, f.get_mut(..n).unwrap_or_default())?;
                fmt = Some(f);
            }
            Some(b"data") => {
                data_end = pos.saturating_add(8).saturating_add(len).min(size);
                if form != b"ttpw" {
                    let f = fmt.ok_or_else(|| invalid("take data before its format"))?;
                    let block = u64::from(u16::from_le_bytes([f[12], f[13]])).max(1);
                    return wave_head(&f, len / block, total.max(data_end).min(size));
                }
                if fmt.is_some() {
                    break;
                }
            }
            _ => {}
        }
        let next = pos
            .saturating_add(8)
            .saturating_add(len)
            .saturating_add(len & 1);
        if next <= pos || next > size {
            break;
        }
        pos = next;
    }
    match (form, fmt) {
        (b"ttpw", Some(f)) => {
            let channels = u8::try_from(u16::from_le_bytes([f[2], f[3]])).unwrap_or(0);
            Ok(Head {
                channels,
                rate: le32(&f, 4),
                frames: u64::from(le32(&f, 12)),
                riff: total.max(data_end).min(size),
            })
        }
        _ => Err(invalid("take without a usable format")),
    }
}

fn wave_head(f: &[u8; 20], frames: u64, riff: u64) -> io::Result<Head> {
    let channels = u8::try_from(u16::from_le_bytes([f[2], f[3]]))
        .map_err(|_| invalid("take channel count"))?;
    Ok(Head {
        channels,
        rate: le32(f, 4),
        frames,
        riff,
    })
}

fn le32(bytes: &[u8], at: usize) -> u32 {
    bytes
        .get(at..at + 4)
        .and_then(|b| b.try_into().ok())
        .map_or(0, u32::from_le_bytes)
}

fn invalid(what: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, what.to_owned())
}

/// Builds banks in the measured layout, for tests and fixtures.
pub mod fixture {
    /// A take to write: layer letter, round robin and its whole RIFF.
    pub struct TakeBytes {
        pub layer: u8,
        pub rr: u8,
        pub riff: Vec<u8>,
    }

    /// A `ttpw` RIFF of `frames` frames, all at one width, holding `value`.
    #[must_use]
    pub fn ttpw(channels: u16, frames: u32, value: i32) -> Vec<u8> {
        ttpw_with(channels, frames, |_, _| value)
    }

    /// A tag-1 `ttpw` RIFF of `frames` 20-bit frames, frame `f` of channel `c`
    /// holding `sample(f, c)`, in one segment. Each channel is its own
    /// MSB-first bit stream and the streams' words are dealt out in turn
    /// (B1).
    #[must_use]
    pub fn ttpw_with(channels: u16, frames: u32, sample: impl Fn(u32, u16) -> i32) -> Vec<u8> {
        let bits = 20u32;
        let words = (frames * bits).div_ceil(32);
        // tag, channels, rate, source bits, one segment covering every frame.
        let mut fmt = Vec::new();
        fmt.extend(1u16.to_le_bytes());
        fmt.extend(channels.to_le_bytes());
        fmt.extend(44_100u32.to_le_bytes());
        fmt.extend(20u16.to_le_bytes());
        fmt.extend(1u16.to_le_bytes());
        for v in [frames, words, frames, 0, bits] {
            fmt.extend(v.to_le_bytes());
        }
        let streams: Vec<Vec<u32>> = (0..channels)
            .map(|c| {
                let mut out = Vec::new();
                let (mut acc, mut have) = (0u64, 0u32);
                for f in 0..frames {
                    let raw = u64::from(sample(f, c).cast_unsigned()) & ((1 << bits) - 1);
                    acc = (acc << bits) | raw;
                    have += bits;
                    while have >= 32 {
                        have -= 32;
                        out.push(u32::try_from((acc >> have) & 0xFFFF_FFFF).unwrap_or(0));
                    }
                }
                if have > 0 {
                    out.push(u32::try_from((acc << (32 - have)) & 0xFFFF_FFFF).unwrap_or(0));
                }
                out.resize(usize::try_from(words).unwrap_or(0), 0);
                out
            })
            .collect();
        let packed: Vec<u8> = (0..usize::try_from(words).unwrap_or(0))
            .flat_map(|i| streams.iter().map(move |s| s.get(i).copied().unwrap_or(0)))
            .flat_map(u32::to_le_bytes)
            .collect();
        riff(b"ttpw", &[(b"fmt ", &fmt), (b"data", &packed)])
    }

    /// A RIFF of form `form` with these chunks.
    #[must_use]
    pub fn riff(form: &[u8; 4], chunks: &[(&[u8; 4], &[u8])]) -> Vec<u8> {
        let mut body = form.to_vec();
        for (id, data) in chunks {
            body.extend(*id);
            body.extend(u32::try_from(data.len()).unwrap_or(0).to_le_bytes());
            body.extend(*data);
            if data.len() % 2 == 1 {
                body.push(0);
            }
        }
        let mut out = b"RIFF".to_vec();
        out.extend(u32::try_from(body.len()).unwrap_or(0).to_le_bytes());
        out.extend(body);
        out
    }

    /// One hit's takes per mic: (name, [(mic index, takes)]).
    pub type HitTakes<'a> = (&'a str, Vec<(u8, Vec<TakeBytes>)>);

    /// A whole bank: `hits` are (name, [(mic, takes)]); stored offsets are
    /// masked by `mask` (0 in SD2 banks); each take is padded by `tail`
    /// bytes outside its RIFF.
    #[must_use]
    pub fn bank(mics: &[&str], hits: &[HitTakes<'_>], mask: u32, tail: usize) -> Vec<u8> {
        bank_in(super::Layout::MEASURED, 4, mics, hits, mask, tail)
    }

    /// [`bank`] with the index in `layout`, header byte `p` (`p < 4` for
    /// the older index, else `p − 4` pad bytes follow the sizes).
    #[must_use]
    pub fn bank_in(
        layout: super::Layout,
        p: u8,
        mics: &[&str],
        hits: &[HitTakes<'_>],
        mask: u32,
        tail: usize,
    ) -> Vec<u8> {
        let byte = |n: usize| u8::try_from(n).unwrap_or(u8::MAX);
        let mut oidx = vec![p];
        if p >= 4 {
            oidx.extend([
                1,
                byte(layout.record),
                byte(layout.group),
                byte(layout.count),
            ]);
        }
        let pad = if p >= 4 { p - 4 } else { p };
        oidx.resize(oidx.len() + usize::from(pad), 0);
        oidx.push(byte(mics.len()));
        for m in mics {
            oidx.extend(m.as_bytes());
            oidx.push(0);
        }
        let mut data = Vec::new();
        for (name, groups) in hits {
            oidx.extend(name.as_bytes());
            oidx.push(0);
            oidx.extend(0x7a9u32.to_le_bytes());
            let count = u32::try_from(groups.len()).unwrap_or(0).to_le_bytes();
            oidx.extend((0..layout.count).map(|i| count.get(i).copied().unwrap_or(0)));
            for (mic, takes) in groups {
                oidx.push(*mic);
                oidx.push(byte(takes.len()));
                oidx.resize(oidx.len() + layout.group - 2, 0);
                for t in takes {
                    let size = t.riff.len() + tail;
                    if layout.offset {
                        let at = u32::try_from(data.len()).unwrap_or(0) ^ mask;
                        oidx.extend(at.to_le_bytes());
                    }
                    oidx.push(t.layer);
                    oidx.push(t.rr);
                    oidx.extend(u32::try_from(size).unwrap_or(0).to_le_bytes());
                    oidx.resize(oidx.len() + layout.record - layout.fixed(), 0);
                    data.extend(&t.riff);
                    data.resize(data.len() + tail, 0);
                }
            }
        }
        riff(b"ttbw", &[(b"oidx", &oidx), (b"data", &data)])
    }
}

#[cfg(test)]
mod tests {
    use super::fixture::{TakeBytes, bank_in, ttpw};
    use super::*;

    fn take(layer: u8, rr: u8, channels: u16, frames: u32) -> TakeBytes {
        TakeBytes {
            layer,
            rr,
            riff: ttpw(channels, frames, i32::from(layer) * 100 + i32::from(rr)),
        }
    }

    /// The index locates every take: each offset points at the RIFF it was
    /// written at, whatever the mask, tail and header strides (B4: wider
    /// records, group headers and group counts from `P ≥ 4`, the older
    /// 6-byte records under it). Independent oracle: the fixture's own byte
    /// layout, re-read through `head`.
    #[test]
    fn takes_tile_data_under_any_mask_tail_and_layout() {
        let wide = Layout {
            record: 13,
            group: 3,
            count: 2,
            offset: true,
        };
        let layouts = [
            (Layout::MEASURED, 4),
            (Layout::MEASURED, 7),
            (wide, 6),
            (Layout::OLDER, 0),
            (Layout::OLDER, 3),
        ];
        for ((mask, tail), (layout, p)) in [(0, 0), (0x374, 0), (0x3f4, 8)]
            .into_iter()
            .flat_map(|m| layouts.into_iter().map(move |l| (m, l)))
        {
            let hits = vec![
                (
                    "KD01_01_FK_FH_R",
                    vec![
                        (
                            0,
                            vec![
                                take(b'A', 1, 1, 100),
                                take(b'A', 2, 1, 120),
                                take(b'B', 1, 1, 90),
                            ],
                        ),
                        (
                            1,
                            vec![
                                take(b'A', 1, 2, 300),
                                take(b'A', 2, 2, 310),
                                take(b'B', 1, 2, 280),
                            ],
                        ),
                    ],
                ),
                ("SD01_01_DS_FH_R", vec![(1, vec![take(b'A', 1, 2, 50)])]),
            ];
            let bytes = bank_in(layout, p, &["Kick", "Oh"], &hits, mask, tail);
            let got = read(&bytes).unwrap();
            assert_eq!(got.mics, ["Kick", "Oh"]);
            assert_eq!(got.offset_mismatches, 0);
            let names: Vec<_> = got.hits.iter().map(|h| h.name.as_str()).collect();
            assert_eq!(names, ["KD01_01_FK_FH_R", "SD01_01_DS_FH_R"]);
            for (hit, (_, groups)) in got.hits.iter().zip(&hits) {
                for (mt, (mic, takes)) in hit.mics.iter().zip(groups) {
                    assert_eq!(mt.mic, *mic);
                    for (t, want) in mt.takes.iter().zip(takes) {
                        assert_eq!((t.layer, t.rr), (want.layer, want.rr));
                        let at = usize::try_from(t.offset).unwrap();
                        assert_eq!(&bytes[at..at + want.riff.len()], &want.riff[..]);
                        let h = head(&bytes, t.offset, t.size).unwrap();
                        assert_eq!(h.riff, want.riff.len() as u64);
                        assert_eq!(
                            u16::from(h.channels),
                            u16::from_le_bytes([want.riff[22], want.riff[23]])
                        );
                    }
                }
            }
        }
    }

    /// An older index (`P` 0: 6-byte records, no offset) whose one take
    /// is one byte longer than `data` is refused.
    #[test]
    fn a_take_overrunning_data_is_an_error() {
        let size = 100u32;
        let mut oidx = vec![0, 1];
        oidx.extend(b"Kick\0h\0");
        oidx.extend([0; 4]);
        oidx.extend([1, 0, 1]);
        oidx.extend([b'A', 1]);
        oidx.extend(size.to_le_bytes());
        let size = u64::from(size);
        assert!(parse_index(&oidx, 0, size - 1).is_err());
        assert_eq!(parse_index(&oidx, 0, size).unwrap().hits.len(), 1);
    }

    #[test]
    fn a_plain_wave_take_reads_its_frames() {
        let mut fmt = Vec::new();
        for v in [1u16, 2] {
            fmt.extend(v.to_le_bytes());
        }
        fmt.extend(48_000u32.to_le_bytes());
        fmt.extend((48_000u32 * 4).to_le_bytes());
        fmt.extend(4u16.to_le_bytes());
        fmt.extend(16u16.to_le_bytes());
        let wave = super::fixture::riff(b"WAVE", &[(b"fmt ", &fmt), (b"data", &[0; 40])]);
        let h = head(&wave, 0, wave.len() as u64 + 2).unwrap();
        assert_eq!((h.channels, h.rate, h.frames), (2, 48_000, 10));
    }

    /// Reproduces SD3 `SL-Perc` takes where an intervening `smpl` chunk causes
    /// the outer RIFF header size to undercount `data` end by 8 bytes.
    #[test]
    fn ttpw_take_with_8_byte_short_riff_header_preserves_full_data_end() {
        let mut take = super::fixture::ttpw(1, 64, 1234);
        let full_len = take.len() as u64;
        // Undercount the RIFF payload size by 8 bytes, matching 8,488/10,200 SL-Perc takes.
        let orig_riff_len = u32::from_le_bytes(take[4..8].try_into().unwrap());
        take[4..8].copy_from_slice(&(orig_riff_len - 8).to_le_bytes());

        let h = head(&take, 0, full_len).unwrap();
        assert_eq!(h.channels, 1);
        assert_eq!(h.frames, 64);
        assert_eq!(h.riff, full_len);
    }
}
