//! One loaded sample: pinned pages (the preload law) plus a table of streamed pages.

use std::ops::Range;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, OnceLock};

use crate::cache::tag;
use crate::fmt::{Encoding, Mix, SampleFmt, emit, mixed};
use crate::source::{Packing, Source};
use crate::store::{Request, StreamClient};

/// Frames per page. 1024 frames of 24-bit stereo is 6 KiB, Kontakt's DFD
/// granularity. A sample with frames wider than the store's cache slots
/// allow halves its pages until one fits a slot.
pub const PAGE_FRAMES: u64 = 1024;
const PAGE_SHIFT: u32 = PAGE_FRAMES.trailing_zeros();

/// log2 of the frames per page for frames of `frame_bytes` in slots of
/// `PAGE_FRAMES · max_frame_bytes` bytes.
pub(crate) fn page_shift(frame_bytes: usize, max_frame_bytes: usize) -> u32 {
    let mut shift = PAGE_SHIFT;
    while shift > 0 && (frame_bytes << shift) > (max_frame_bytes << PAGE_SHIFT) {
        shift -= 1;
    }
    shift
}

/// Store-assigned identity of a loaded sample, used in requests.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct SampleId(pub(crate) u32);

// Streamed page table entry states; a resident page stores `slot + RESIDENT`.
pub(crate) const ABSENT: u32 = 0;
pub(crate) const REQUESTED: u32 = 1;
pub(crate) const RESIDENT: u32 = 2;

thread_local! {
    static MISSES: std::cell::Cell<[u64; 4]> = const { std::cell::Cell::new([0; 4]) };
}

#[cold]
fn miss(kind: usize, frames: usize) -> bool {
    MISSES.with(|counts| {
        let mut next = counts.get();
        if let Some(n) = next.get_mut(kind) {
            *n += frames as u64;
        }
        counts.set(next);
    });
    false
}

/// A pinned page: packed PCM, or the codec's blocks as stored, decoded on
/// read (`[count: u32][start: u32; count + 1][blocks]`).
#[derive(Clone)]
pub(crate) enum Page {
    Pcm(Arc<[u8]>),
    Blocks(Arc<[u8]>),
}

impl Page {
    pub(crate) fn bytes(&self) -> &Arc<[u8]> {
        match self {
            Self::Pcm(b) | Self::Blocks(b) => b,
        }
    }

    /// Lays out `blocks` (bytes and starts, one more start for the end) as a
    /// [`Page::Blocks`].
    pub(crate) fn blocks(bytes: &[u8], starts: &[u32]) -> Self {
        let table = 4 * (starts.len() + 1);
        let mut out = Vec::with_capacity(table + bytes.len());
        let count = starts.len().saturating_sub(1) as u32;
        out.extend(count.to_le_bytes());
        out.extend(starts.iter().flat_map(|s| s.to_le_bytes()));
        out.extend_from_slice(bytes);
        Self::Blocks(out.into())
    }
}

/// The last codec block a reader decoded, so the next read inside the same
/// block (a voice moves a few dozen frames a block, a block holds 512) does
/// not decode it again. One per reader; keep it with the voice.
pub struct Decoded {
    sample: u32,
    index: usize,
    frames: usize,
    values: [[i32; ncw::SAMPLES_PER_BLOCK]; 2],
}

impl Decoded {
    /// Empty. Allocate at prepare, not on the audio thread.
    #[must_use]
    pub fn new() -> Box<Self> {
        Box::new(Self {
            sample: u32::MAX,
            index: usize::MAX,
            frames: 0,
            values: [[0; ncw::SAMPLES_PER_BLOCK]; 2],
        })
    }
}

/// Block `n` of a [`Page::Blocks`] page.
#[inline]
fn block(page: &[u8], n: usize) -> Option<&[u8]> {
    let word = |i: usize| {
        let b = page.get(4 * i..4 * i + 4)?;
        Some(u32::from_le_bytes(b.try_into().ok()?) as usize)
    };
    let count = word(0)?;
    if n >= count {
        return None;
    }
    let table = 4 * (count + 2);
    page.get(table + word(1 + n)?..table + word(2 + n)?)
}

/// Tight 4-wide `as_chunks` NCW block int-to-f32 converter with hoisted scale factor
/// (zero per-sample encoding branch or `powi`).
#[inline]
fn emit_ncw_fast(
    packing: &Packing,
    channels: usize,
    left: &[i32],
    right: &[i32],
    chunk: &mut [[f32; 2]],
    mix: Option<&Mix>,
) {
    macro_rules! convert_loop {
        ($conv:expr) => {{
            let conv = $conv;
            match (channels, mix) {
                (1, None) => {
                    let (o4, o_rem) = chunk.as_chunks_mut::<4>();
                    let (l4, l_rem) = left.as_chunks::<4>();
                    for (dst, &[a, b, c, d]) in o4.iter_mut().zip(l4) {
                        let (fa, fb, fc, fd) = (conv(a), conv(b), conv(c), conv(d));
                        *dst = [[fa, fa], [fb, fb], [fc, fc], [fd, fd]];
                    }
                    for (o, &l) in o_rem.iter_mut().zip(l_rem) {
                        let f = conv(l);
                        *o = [f, f];
                    }
                }
                (_, None) => {
                    let (o4, o_rem) = chunk.as_chunks_mut::<4>();
                    let (l4, l_rem) = left.as_chunks::<4>();
                    let (r4, r_rem) = right.as_chunks::<4>();
                    for ((dst, &[la, lb, lc, ld]), &[ra, rb, rc, rd]) in
                        o4.iter_mut().zip(l4).zip(r4)
                    {
                        *dst = [
                            [conv(la), conv(ra)],
                            [conv(lb), conv(rb)],
                            [conv(lc), conv(rc)],
                            [conv(ld), conv(rd)],
                        ];
                    }
                    for (o, (&l, &r)) in o_rem.iter_mut().zip(l_rem.iter().zip(r_rem)) {
                        *o = [conv(l), conv(r)];
                    }
                }
                (1, Some(mix)) => {
                    let [ml, mr] = mix[0];
                    for (o, &l) in chunk.iter_mut().zip(left) {
                        let f = conv(l);
                        *o = [f * ml, f * mr];
                    }
                }
                (_, Some(mix)) => {
                    for (o, (&l, &r)) in chunk.iter_mut().zip(left.iter().zip(right)) {
                        *o = mixed([conv(l), conv(r)], mix);
                    }
                }
            }
        }};
    }

    match (packing.encoding, packing.format) {
        (Encoding::I16, _) => convert_loop!(|v: i32| f32::from(v as i16) * (1.0 / 32_768.0)),
        (Encoding::I24, _) => convert_loop!(|v: i32| (v as f32) * (1.0 / 8_388_608.0)),
        (Encoding::F32, ncw::SampleFormat::Float) => {
            convert_loop!(|v: i32| f32::from_bits(v as u32))
        }
        (Encoding::F32, ncw::SampleFormat::Pcm) => {
            let inv = 1.0 / 2f32.powi(i32::from(packing.header.bits_per_sample) - 1);
            convert_loop!(|v: i32| (v as f32) * inv);
        }
    }
}

pub struct Sample {
    pub(crate) id: SampleId,
    pub(crate) fmt: SampleFmt,
    pub(crate) frames: u64,
    /// log2 of this sample's frames per page.
    pub(crate) shift: u32,
    /// True when every page of this sample is pinned in RAM at construction.
    pub(crate) all_pinned: bool,
    /// Cached codec packing descriptor (avoids virtual `dyn Source` dispatch on audio thread).
    pub(crate) packing: Option<Packing>,
    pub(crate) source: Arc<dyn Source>,
    /// Preloaded pages, shared with every other sample of the same blob.
    /// Each page is set once: at load, or later by [`crate::Heads`].
    pub(crate) pinned: Box<[OnceLock<Page>]>,
    pub(crate) streamed: Box<[AtomicU32]>,
    /// Runs of heads a deferred load has yet to read ([`crate::Heads`]).
    pub(crate) heads_due: AtomicU32,
}

/// What one [`Sample::read`] could not deliver.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Read {
    /// Frames inside the sample whose data was not in memory; they play as silence.
    pub missing: u32,
}

impl Sample {
    /// Failed source frames on this thread since the last call, including
    /// speculative reads. Absent, requested, cache race, pinned decode.
    pub fn take_misses() -> [u64; 4] {
        MISSES.with(|counts| counts.take())
    }

    #[must_use]
    pub fn frames(&self) -> u64 {
        self.frames
    }

    #[must_use]
    pub fn fmt(&self) -> SampleFmt {
        self.fmt
    }

    /// True when every page of this sample is permanently pinned in RAM
    /// (zero streaming/prefetch work needed on the audio thread).
    #[inline(always)]
    #[must_use]
    pub fn is_all_pinned(&self) -> bool {
        self.all_pinned
    }

    /// Whether frame `frame` is preloaded, so a voice starting there plays at once.
    #[must_use]
    pub fn is_pinned(&self, frame: u64) -> bool {
        (self.pinned.get(page_of(frame, self.shift))).is_some_and(|p| p.get().is_some())
    }

    /// Whether a deferred load still has heads of this sample to read.
    #[must_use]
    pub fn heads_pending(&self) -> bool {
        self.heads_due.load(Ordering::Acquire) > 0
    }

    /// Bytes of this sample's pages pinned in RAM (shared pages counted
    /// once per sample holding them).
    #[must_use]
    pub fn pinned_bytes(&self) -> u64 {
        self.pinned
            .iter()
            .filter_map(OnceLock::get)
            .map(|p| p.bytes().len() as u64)
            .sum()
    }

    /// Whether every page under `first..first + frames` is in memory, pinned
    /// or streamed in, so a read there is whole.
    #[must_use]
    pub fn is_resident(&self, first: u64, frames: u64) -> bool {
        let end = first.saturating_add(frames).min(self.frames);
        if first >= end {
            return true;
        }
        (page_of(first, self.shift)..=page_of(end - 1, self.shift)).all(|page| {
            self.pinned.get(page).is_some_and(|p| p.get().is_some())
                || (self.streamed.get(page)).is_some_and(|e| e.load(Ordering::Acquire) >= RESIDENT)
        })
    }

    /// Frames in each of this sample's pages.
    #[inline(always)]
    pub(crate) fn page_frames(&self) -> u64 {
        1 << self.shift
    }

    /// Audio thread: decodes frames `first..first + out.len()` as stereo. Never
    /// blocks or allocates. Frames past the end are silence; frames not in memory
    /// are silence and counted in [`Read::missing`]. The caller keeps its timeline.
    pub fn read(&self, client: &StreamClient, first: u64, out: &mut [[f32; 2]]) -> Read {
        self.read_mixed(client, first, out, None)
    }

    /// As [`Self::read`], each channel reaching the outputs by its row of
    /// `mix`; `None` plays mono on both sides and two or more channels as
    /// left and right.
    pub fn read_mixed(
        &self,
        client: &StreamClient,
        first: u64,
        out: &mut [[f32; 2]],
        mix: Option<&Mix>,
    ) -> Read {
        self.read_cached(client, first, out, mix, None)
    }

    /// [`Self::read_mixed`] reusing `decoded`, the last codec block this
    /// reader decoded: the same samples, less decoding.
    /// Audio thread: fuses pinned-page decode + diagonal stereo gain `(gl, gr)`
    /// directly into `out` (`out[i] += [l * gl, r * gr]`) without an intermediate
    /// scratch buffer. Handles multi-page pinned PCM seamlessly so output is
    /// bit-identical across all host block sizes (`1..=1024`). Returns `Some(Read)`
    /// when handled on the fast path, or `None` to fall back to [`Self::read_cached`].
    #[inline]
    pub fn mix_scaled_cached(
        &self,
        first: u64,
        out: &mut [[f32; 2]],
        gl: f32,
        gr: f32,
        decoded: &mut Decoded,
    ) -> Option<Read> {
        let total = out.len() as u64;
        if total == 0 {
            return Some(Read::default());
        }
        if first.saturating_add(total) > self.frames {
            return None;
        }
        let size = self.page_frames();
        let mask = size - 1;
        // Pre-verify every touched page is pinned (and same kind) before mutating `out`.
        let p0 = page_of(first, self.shift);
        let p1 = page_of(first + total - 1, self.shift);
        let first_page = self.pinned.get(p0)?.get()?;
        match first_page {
            Page::Pcm(_) => {
                if !matches!(
                    (self.fmt.encoding, self.fmt.channels),
                    (Encoding::I16 | Encoding::I24 | Encoding::F32, 1 | 2)
                ) {
                    return None;
                }
                for p in (p0 + 1)..=p1 {
                    if !matches!(
                        self.pinned.get(p).and_then(OnceLock::get),
                        Some(Page::Pcm(_))
                    ) {
                        return None;
                    }
                }
                let fb = self.fmt.bytes_per_frame();
                let mut pos = first;
                let mut rest = out;
                while !rest.is_empty() {
                    let page = page_of(pos, self.shift);
                    let offset = (pos & mask) as usize;
                    let take = ((size - (offset as u64)).min(rest.len() as u64)) as usize;
                    let (chunk, tail) = rest.split_at_mut(take);
                    let Some(Page::Pcm(bytes)) = self.pinned.get(page).and_then(OnceLock::get)
                    else {
                        return None;
                    };
                    let src = bytes.get(offset * fb..(offset + take) * fb)?;
                    match (self.fmt.encoding, self.fmt.channels) {
                        (Encoding::I16, 2) => {
                            let (c, _) = src.as_chunks::<4>();
                            for (dst, &[a, b, c0, d]) in chunk.iter_mut().zip(c) {
                                let l = f32::from(i16::from_le_bytes([a, b])) * (1.0 / 32_768.0);
                                let r = f32::from(i16::from_le_bytes([c0, d])) * (1.0 / 32_768.0);
                                dst[0] += l * gl;
                                dst[1] += r * gr;
                            }
                        }
                        (Encoding::I16, 1) => {
                            let (c, _) = src.as_chunks::<2>();
                            for (dst, &b) in chunk.iter_mut().zip(c) {
                                let v = f32::from(i16::from_le_bytes(b)) * (1.0 / 32_768.0);
                                dst[0] += v * gl;
                                dst[1] += v * gr;
                            }
                        }
                        (Encoding::I24, 2) => {
                            let (c, _) = src.as_chunks::<6>();
                            for (dst, &[a0, b0, c0, a1, b1, c1]) in chunk.iter_mut().zip(c) {
                                let l = (i32::from_le_bytes([0, a0, b0, c0]) >> 8) as f32
                                    * (1.0 / 8_388_608.0);
                                let r = (i32::from_le_bytes([0, a1, b1, c1]) >> 8) as f32
                                    * (1.0 / 8_388_608.0);
                                dst[0] += l * gl;
                                dst[1] += r * gr;
                            }
                        }
                        (Encoding::I24, 1) => {
                            let (c, _) = src.as_chunks::<3>();
                            for (dst, &[a, b, c0]) in chunk.iter_mut().zip(c) {
                                let v = (i32::from_le_bytes([0, a, b, c0]) >> 8) as f32
                                    * (1.0 / 8_388_608.0);
                                dst[0] += v * gl;
                                dst[1] += v * gr;
                            }
                        }
                        (Encoding::F32, 2) => {
                            let (c, _) = src.as_chunks::<8>();
                            for (dst, &[a0, b0, c0, d0, a1, b1, c1, d1]) in chunk.iter_mut().zip(c)
                            {
                                let l = f32::from_le_bytes([a0, b0, c0, d0]);
                                let r = f32::from_le_bytes([a1, b1, c1, d1]);
                                dst[0] += l * gl;
                                dst[1] += r * gr;
                            }
                        }
                        (Encoding::F32, 1) => {
                            let (c, _) = src.as_chunks::<4>();
                            for (dst, &b) in chunk.iter_mut().zip(c) {
                                let v = f32::from_le_bytes(b);
                                dst[0] += v * gl;
                                dst[1] += v * gr;
                            }
                        }
                        _ => return None,
                    }
                    rest = tail;
                    pos += take as u64;
                }
                Some(Read::default())
            }
            Page::Blocks(bytes) => {
                if p0 != p1 {
                    return None;
                }
                const BLOCK: usize = ncw::SAMPLES_PER_BLOCK;
                const BLOCK_SHIFT: u32 = BLOCK.trailing_zeros();
                let offset = (first & mask) as usize;
                let skip = offset & (BLOCK - 1);
                if skip + out.len() > BLOCK {
                    return None;
                }
                let packing = self.packing.as_ref()?;
                let channels = usize::from(self.fmt.channels);
                if !(1..=2).contains(&channels) {
                    return None;
                }
                let index = (first >> BLOCK_SHIFT) as usize;
                if decoded.sample != self.id.0 || decoded.index != index {
                    decoded.sample = u32::MAX;
                    let group = block(bytes, offset >> BLOCK_SHIFT)?;
                    let frames = ncw::decode_group_fixed(
                        group,
                        &packing.header,
                        packing.format,
                        index,
                        &mut decoded.values,
                    )
                    .ok()?;
                    (decoded.sample, decoded.index, decoded.frames) = (self.id.0, index, frames);
                }
                if skip + out.len() > decoded.frames {
                    return None;
                }
                let [left, right] = &decoded.values;
                let left = left.get(skip..skip + out.len())?;
                let right = right.get(skip..skip + out.len())?;
                let scale = match (packing.encoding, packing.format) {
                    (Encoding::I16, _) => 1.0 / 32_768.0,
                    (Encoding::I24, _) => 1.0 / 8_388_608.0,
                    (Encoding::F32, ncw::SampleFormat::Pcm) => {
                        1.0 / 2f32.powi(i32::from(packing.header.bits_per_sample) - 1)
                    }
                    (Encoding::F32, ncw::SampleFormat::Float) => return None,
                };
                // Each channel by its own gain. Scale first, then gain: the
                // same rounding as the decode-then-mix path.
                if channels == 1 {
                    for (dst, &v) in out.iter_mut().zip(left) {
                        let f = (v as f32) * scale;
                        dst[0] += f * gl;
                        dst[1] += f * gr;
                    }
                } else {
                    for (dst, (&l, &r)) in out.iter_mut().zip(left.iter().zip(right)) {
                        dst[0] += ((l as f32) * scale) * gl;
                        dst[1] += ((r as f32) * scale) * gr;
                    }
                }
                Some(Read::default())
            }
        }
    }

    /// [`Self::read_mixed`] reusing `decoded`, the last codec block this
    /// reader decoded: the same samples, less decoding.
    /// Audio thread: fuses single-page decode + diagonal stereo gain `(gl, gr)`
    /// directly into `out` (`out[i] += [l * gl, r * gr]`) without an intermediate
    /// scratch buffer. Returns `Some(Read)` when handled on the fast path, or
    /// [`Self::read_mixed`] reusing `decoded`, the last codec block this
    /// reader decoded: the same samples, less decoding.
    #[inline]
    pub fn read_cached(
        &self,
        client: &StreamClient,
        first: u64,
        out: &mut [[f32; 2]],
        mix: Option<&Mix>,
        mut decoded: Option<&mut Decoded>,
    ) -> Read {
        let size = self.page_frames();
        let mask = size - 1;
        let offset0 = first & mask;
        let n = out.len() as u64;
        if n > 0 && first.saturating_add(n) <= self.frames && offset0 + n <= size {
            let page = page_of(first, self.shift);
            return if self.read_page(client, page, offset0 as usize, out, mix, decoded) {
                Read::default()
            } else {
                std::hint::cold_path();
                Read {
                    missing: out.len() as u32,
                }
            };
        }
        let mut read = Read::default();
        let mut pos = first;
        let mut rest = out;
        while !rest.is_empty() {
            if pos >= self.frames {
                std::hint::cold_path();
                rest.fill([0.0; 2]);
                break;
            }
            let page = page_of(pos, self.shift);
            let offset_u64 = pos & mask;
            let len = (size - offset_u64)
                .min(self.frames - pos)
                .min(rest.len() as u64) as usize;
            let (chunk, tail) = rest.split_at_mut(len);
            if !self.read_page(
                client,
                page,
                offset_u64 as usize,
                chunk,
                mix,
                decoded.as_deref_mut(),
            ) {
                std::hint::cold_path();
                read.missing += len as u32;
            }
            rest = tail;
            pos += len as u64;
        }
        read
    }

    #[inline]
    fn read_page(
        &self,
        client: &StreamClient,
        page: usize,
        offset: usize,
        out: &mut [[f32; 2]],
        mix: Option<&Mix>,
        decoded: Option<&mut Decoded>,
    ) -> bool {
        match self.pinned.get(page).and_then(OnceLock::get) {
            Some(Page::Pcm(bytes)) => {
                self.fmt.decode(bytes, offset, out, mix);
                return true;
            }
            Some(Page::Blocks(bytes)) => {
                return self.read_blocks(bytes, page, offset, out, mix, decoded)
                    || miss(3, out.len());
            }
            _ => {}
        }
        let entry = self
            .streamed
            .get(page)
            .map_or(ABSENT, |e| e.load(Ordering::Acquire));
        if entry >= RESIDENT {
            return client.cache().read(
                entry - RESIDENT,
                tag(self.id.0, page as u32),
                self.fmt,
                offset,
                out,
                mix,
            ) || miss(2, out.len());
        }
        std::hint::cold_path();
        out.fill([0.0; 2]);
        miss(usize::from(entry == REQUESTED), out.len())
    }

    /// [`Self::read_page`] from a page of stored blocks. When `decoded` is
    /// provided (always on the voice audio thread), avoids zero-initializing
    /// a 4 KiB stack scratch buffer on every call.
    #[inline]
    fn read_blocks(
        &self,
        bytes: &[u8],
        page: usize,
        offset: usize,
        out: &mut [[f32; 2]],
        mix: Option<&Mix>,
        decoded: Option<&mut Decoded>,
    ) -> bool {
        match decoded {
            Some(d) => self.read_blocks_cached(bytes, page, offset, out, mix, d),
            None => {
                std::hint::cold_path();
                self.read_blocks_uncached(bytes, page, offset, out, mix)
            }
        }
    }

    fn read_blocks_cached(
        &self,
        bytes: &[u8],
        page: usize,
        offset: usize,
        out: &mut [[f32; 2]],
        mix: Option<&Mix>,
        d: &mut Decoded,
    ) -> bool {
        const BLOCK: usize = ncw::SAMPLES_PER_BLOCK;
        const BLOCK_MASK: usize = BLOCK - 1;
        const BLOCK_SHIFT: u32 = BLOCK.trailing_zeros();
        let Some(packing) = self.packing.as_ref() else {
            std::hint::cold_path();
            out.fill([0.0; 2]);
            return false;
        };
        let page_first = (page as u64) << self.shift;
        let channels = usize::from(self.fmt.channels);
        let mut done = 0;
        while done < out.len() {
            let at = offset + done;
            let index = ((page_first + at as u64) >> BLOCK_SHIFT) as usize;
            if d.sample != self.id.0 || d.index != index {
                d.sample = u32::MAX;
                let group = block(bytes, at >> BLOCK_SHIFT);
                let ok = group.and_then(|group| {
                    ncw::decode_group_fixed(
                        group,
                        &packing.header,
                        packing.format,
                        index,
                        &mut d.values,
                    )
                    .ok()
                });
                if let Some(frames) = ok {
                    (d.sample, d.index, d.frames) = (self.id.0, index, frames);
                }
            }
            let skip = at & BLOCK_MASK;
            let n = (BLOCK - skip).min(out.len() - done);
            let Some(chunk) = out.get_mut(done..done + n) else {
                break;
            };
            if d.sample != self.id.0 {
                std::hint::cold_path();
                chunk.fill([0.0; 2]);
                return false;
            }
            let frames = d.frames;
            let [left, right] = &d.values;
            if skip + n <= frames
                && (1..=2).contains(&channels)
                && let (Some(left), Some(right)) =
                    (left.get(skip..skip + n), right.get(skip..skip + n))
            {
                emit_ncw_fast(packing, channels, left, right, chunk, mix);
                done += n;
                continue;
            }
            let values = &d.values;
            let value = |f: usize, c: usize| {
                let v = values.get(c).and_then(|ch| ch.get(skip + f)).copied();
                if skip + f < frames {
                    v.map_or(0.0, |v| packing.value(v))
                } else {
                    0.0
                }
            };
            emit(channels, value, chunk, mix);
            done += n;
        }
        true
    }

    #[cold]
    fn read_blocks_uncached(
        &self,
        bytes: &[u8],
        page: usize,
        offset: usize,
        out: &mut [[f32; 2]],
        mix: Option<&Mix>,
    ) -> bool {
        let mut scratch = Decoded {
            sample: u32::MAX,
            index: usize::MAX,
            frames: 0,
            values: [[0i32; ncw::SAMPLES_PER_BLOCK]; 2],
        };
        self.read_blocks_cached(bytes, page, offset, out, mix, &mut scratch)
    }

    /// Audio thread: asks the store for the streamed pages covering
    /// `first..first + frames`. The voice reaches the run's start (its end
    /// when `descending`) at sample time `due` and moves `step` source frames
    /// per output frame, so each page is due when the voice gets to it: the
    /// store reads the most urgent first. Pages already pinned, resident or
    /// requested skip the queue. A full request ring is counted and the
    /// page is asked for again on the next call.
    #[inline]
    pub fn prefetch(
        &self,
        client: &StreamClient,
        first: u64,
        frames: u64,
        due: u64,
        step: f64,
        descending: bool,
    ) {
        if self.all_pinned {
            return;
        }
        let end = first.saturating_add(frames).min(self.frames);
        if first >= end {
            return;
        }
        let p0 = page_of(first, self.shift);
        let p1 = page_of(end - 1, self.shift);
        for page in p0..=p1 {
            if self.pinned.get(page).is_some_and(|p| p.get().is_some()) {
                continue;
            }
            let Some(entry) = self.streamed.get(page) else {
                continue;
            };
            // Fast read-only check avoids atomic RMW cache-line bouncing on
            // already-resident or already-requested pages.
            let state = entry.load(Ordering::Relaxed);
            if state != ABSENT {
                // Give imminent reads a second chance, without retaining
                // the entire speculative tail of every retriggered voice.
                let distance = if descending { p1 - page } else { page - p0 };
                if state >= RESIDENT && distance <= 1 {
                    client.cache().renew(state - RESIDENT);
                }
                continue;
            }
            std::hint::cold_path();
            if entry
                .compare_exchange(ABSENT, REQUESTED, Ordering::Relaxed, Ordering::Relaxed)
                .is_err()
            {
                continue;
            }
            let inv_step = 1.0 / step.max(1e-3);
            let page_due_at = page_due_inv(page, self.shift, first..end, due, inv_step, descending);
            if !client.push(Request {
                sample: self.id,
                page: page as u32,
                due: page_due_at,
            }) {
                entry.store(ABSENT, Ordering::Relaxed);
            }
        }
    }
}

#[inline]
fn page_due_inv(
    page: usize,
    shift: u32,
    run: Range<u64>,
    due: u64,
    inv_step: f64,
    descending: bool,
) -> u64 {
    let lo = ((page as u64) << shift).max(run.start);
    let hi = (((page as u64 + 1) << shift) - 1).min(run.end.saturating_sub(1));
    let lead = if descending {
        run.end.saturating_sub(1).saturating_sub(hi)
    } else {
        lo.saturating_sub(run.start)
    };
    due.saturating_add((lead as f64 * inv_step) as u64)
}

/// When a voice reading `run` (from its start, or its end when
/// `descending`, at sample time `due`, `step` source frames per output frame)
/// first needs `page`.
#[cfg(test)]
fn page_due(
    page: usize,
    shift: u32,
    run: Range<u64>,
    due: u64,
    step: f64,
    descending: bool,
) -> u64 {
    page_due_inv(page, shift, run, due, 1.0 / step.max(1e-3), descending)
}

#[inline(always)]
pub(crate) fn page_of(frame: u64, shift: u32) -> usize {
    (frame >> shift) as usize
}

pub(crate) fn page_count(frames: u64, shift: u32) -> usize {
    frames.div_ceil(1 << shift) as usize
}

#[cfg(test)]
mod tests {
    use super::page_due;

    #[test]
    fn a_page_is_due_when_the_voice_reaches_it() {
        // 1024-frame pages; a run over frames 1000..5000 reached at time 100.
        let due = |page, step, descending| page_due(page, 10, 1000..5000, 100, step, descending);
        assert_eq!(due(0, 1.0, false), 100);
        assert_eq!(due(1, 1.0, false), 100 + 24);
        assert_eq!(due(4, 1.0, false), 100 + 3096);
        // Twice the pitch: there twice as soon.
        assert_eq!(due(4, 2.0, false), 100 + 1548);
        // Backwards from frame 4999: the last page first.
        assert_eq!(due(4, 1.0, true), 100);
        assert_eq!(due(3, 1.0, true), 100 + 904);
        assert_eq!(due(0, 1.0, true), 100 + 3976);
    }
}
