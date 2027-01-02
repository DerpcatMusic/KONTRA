//! One loaded sample: pinned pages (the preload law) plus a table of streamed pages.

use std::ops::Range;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, OnceLock};

use crate::cache::tag;
use crate::fmt::{Encoding, Mix, SampleFmt, emit, mixed};
#[cfg(target_arch = "x86_64")]
use crate::sample_simd as simd_block;
use crate::source::{BLOCK_FRAMES, BlockScale, Packing, Source};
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

/// The last two codec blocks a reader decoded (2-slot LRU), so the next read
/// inside the same block — or across a 512-frame block boundary with
/// interpolator left/right padding — does not decode it again. One per reader;
/// keep it with the voice.
pub struct Decoded {
    sample: [u32; 2],
    index: [usize; 2],
    frames: [usize; 2],
    mru: u8,
    values: [[[i32; BLOCK_FRAMES]; 2]; 2],
}

impl Decoded {
    /// Empty. Allocate at prepare, not on the audio thread.
    #[must_use]
    pub fn new() -> Box<Self> {
        // Compile-time guard: every field of `Decoded` must remain `bytemuck::Zeroable`
        // so `Box::new_zeroed().assume_init()` stays sound if fields are added later.
        const _: () = {
            const fn assert_zeroable<T: bytemuck::Zeroable>(_: &T) {}
            const fn check_all_fields(d: &Decoded) {
                let Decoded {
                    sample,
                    index,
                    frames,
                    mru,
                    values,
                } = d;
                assert_zeroable(sample);
                assert_zeroable(index);
                assert_zeroable(frames);
                assert_zeroable(mru);
                assert_zeroable(values);
            }
            let _ = check_all_fields;
        };
        #[allow(unsafe_code)]
        // SAFETY: Every field of `Decoded` is verified `bytemuck::Zeroable` above.
        let mut b: Box<Self> = unsafe { Box::new_zeroed().assume_init() };
        b.sample = [u32::MAX; 2];
        b.index = [usize::MAX; 2];
        b.mru = 1;
        b
    }

    #[inline]
    fn get_cached(&self, sample: u32, index: usize) -> Option<&[[i32; BLOCK_FRAMES]; 2]> {
        if self.sample[0] == sample && self.index[0] == index {
            return Some(&self.values[0]);
        }
        if self.sample[1] == sample && self.index[1] == index {
            return Some(&self.values[1]);
        }
        None
    }

    #[inline]
    fn get_or_decode(
        &mut self,
        sample: u32,
        index: usize,
        decode: impl FnOnce(&mut [[i32; BLOCK_FRAMES]; 2]) -> Option<usize>,
    ) -> Option<(usize, &[[i32; BLOCK_FRAMES]; 2])> {
        let [s0, s1] = &mut self.sample;
        let [i0, i1] = &mut self.index;
        let [f0, f1] = &mut self.frames;
        let [v0, v1] = &mut self.values;
        if *s0 == sample && *i0 == index {
            self.mru = 0;
            return Some((*f0, v0));
        }
        if *s1 == sample && *i1 == index {
            self.mru = 1;
            return Some((*f1, v1));
        }
        std::hint::cold_path();
        let (s_slot, i_slot, f_slot, v_slot, slot_id) = if self.mru == 0 {
            (s1, i1, f1, v1, 1u8)
        } else {
            (s0, i0, f0, v0, 0u8)
        };
        *s_slot = u32::MAX;
        let frames = decode(v_slot)?;
        *s_slot = sample;
        *i_slot = index;
        *f_slot = frames;
        self.mru = slot_id;
        Some((frames, v_slot))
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

/// Emits `chunk.len()` frames starting at `skip` from a decoded block `values`
/// (with `frames` valid frames), falling back to zero-padded `emit` on short/wide blocks.
#[inline(always)]
fn emit_decoded_chunk(
    packing: &Packing,
    channels: usize,
    frames: usize,
    values: &[[i32; BLOCK_FRAMES]; 2],
    skip: usize,
    chunk: &mut [[f32; 2]],
    mix: Option<&Mix>,
) {
    let n = chunk.len();
    let [left, right] = values;
    if skip + n <= frames
        && (1..=2).contains(&channels)
        && let (Some(left), Some(right)) = (left.get(skip..skip + n), right.get(skip..skip + n))
    {
        emit_block_fast(packing, channels, left, right, chunk, mix);
        return;
    }
    let value = |f: usize, c: usize| {
        let v = values.get(c).and_then(|ch| ch.get(skip + f)).copied();
        if skip + f < frames {
            v.map_or(0.0, |v| packing.value(v))
        } else {
            0.0
        }
    };
    emit(channels, value, chunk, mix);
}

/// Converts decoded planar block `i32` samples to interleaved stereo `f32`,
/// dispatching to AVX-512 / AVX2 on `x86_64` for all `BlockScale` variants.
#[inline]
fn emit_block_fast(
    packing: &Packing,
    channels: usize,
    left: &[i32],
    right: &[i32],
    chunk: &mut [[f32; 2]],
    mix: Option<&Mix>,
) {
    #[cfg(target_arch = "x86_64")]
    if mix.is_none() && simd_block::emit_block(packing.scale, channels, left, right, chunk) {
        return;
    }
    emit_block_scalar(packing.scale, channels, left, right, chunk, mix);
}

#[cfg_attr(target_arch = "x86_64", inline(never))]
fn emit_block_scalar(
    scale: BlockScale,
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

    match scale {
        BlockScale::I16 => convert_loop!(|v: i32| f32::from(v as i16) * (1.0 / 32_768.0)),
        BlockScale::I24 => convert_loop!(|v: i32| (v as f32) * (1.0 / 8_388_608.0)),
        BlockScale::F32Bits => convert_loop!(|v: i32| f32::from_bits(v as u32)),
        BlockScale::Scaled(inv) => convert_loop!(|v: i32| (v as f32) * inv),
    }
}

/// Decodes and accumulates interleaved mono/stereo PCM frames directly into
/// `chunk` (`chunk[i] += [l * gl, r * gr]`), dispatching to SIMD when available.
#[inline]
fn mix_pcm_slice(fmt: SampleFmt, src: &[u8], chunk: &mut [[f32; 2]], gl: f32, gr: f32) -> bool {
    match (fmt.encoding, fmt.channels) {
        (Encoding::I16, 2) => {
            #[cfg(target_arch = "x86_64")]
            if simd_block::mix_pcm_i16_stereo(src, chunk, gl, gr) {
                return true;
            }
            let (c, _) = src.as_chunks::<4>();
            for (dst, &[a, b, c0, d]) in chunk.iter_mut().zip(c) {
                let l = f32::from(i16::from_le_bytes([a, b])) * (1.0 / 32_768.0);
                let r = f32::from(i16::from_le_bytes([c0, d])) * (1.0 / 32_768.0);
                dst[0] += l * gl;
                dst[1] += r * gr;
            }
        }
        (Encoding::I16, 1) => {
            #[cfg(target_arch = "x86_64")]
            if simd_block::mix_pcm_i16_mono(src, chunk, gl, gr) {
                return true;
            }
            let (c, _) = src.as_chunks::<2>();
            for (dst, &b) in chunk.iter_mut().zip(c) {
                let v = f32::from(i16::from_le_bytes(b)) * (1.0 / 32_768.0);
                dst[0] += v * gl;
                dst[1] += v * gr;
            }
        }
        (Encoding::I24, 2) => {
            #[cfg(target_arch = "x86_64")]
            if simd_block::mix_pcm_i24_stereo(src, chunk, gl, gr) {
                return true;
            }
            let (c, _) = src.as_chunks::<6>();
            for (dst, &[a0, b0, c0, a1, b1, c1]) in chunk.iter_mut().zip(c) {
                let l = (i32::from_le_bytes([0, a0, b0, c0]) >> 8) as f32 * (1.0 / 8_388_608.0);
                let r = (i32::from_le_bytes([0, a1, b1, c1]) >> 8) as f32 * (1.0 / 8_388_608.0);
                dst[0] += l * gl;
                dst[1] += r * gr;
            }
        }
        (Encoding::I24, 1) => {
            #[cfg(target_arch = "x86_64")]
            if simd_block::mix_pcm_i24_mono(src, chunk, gl, gr) {
                return true;
            }
            let (c, _) = src.as_chunks::<3>();
            for (dst, &[a, b, c0]) in chunk.iter_mut().zip(c) {
                let v = (i32::from_le_bytes([0, a, b, c0]) >> 8) as f32 * (1.0 / 8_388_608.0);
                dst[0] += v * gl;
                dst[1] += v * gr;
            }
        }
        (Encoding::F32, 2) => {
            #[cfg(target_arch = "x86_64")]
            if simd_block::mix_pcm_f32_stereo(src, chunk, gl, gr) {
                return true;
            }
            let (c, _) = src.as_chunks::<8>();
            for (dst, &[a0, b0, c0, d0, a1, b1, c1, d1]) in chunk.iter_mut().zip(c) {
                let l = f32::from_le_bytes([a0, b0, c0, d0]);
                let r = f32::from_le_bytes([a1, b1, c1, d1]);
                dst[0] += l * gl;
                dst[1] += r * gr;
            }
        }
        (Encoding::F32, 1) => {
            #[cfg(target_arch = "x86_64")]
            if simd_block::mix_pcm_f32_mono(src, chunk, gl, gr) {
                return true;
            }
            let (c, _) = src.as_chunks::<4>();
            for (dst, &b) in chunk.iter_mut().zip(c) {
                let v = f32::from_le_bytes(b);
                dst[0] += v * gl;
                dst[1] += v * gr;
            }
        }
        _ => return false,
    }
    true
}

/// Accumulates planar decoded block samples into stereo `out` with diagonal gains `(gl, gr)`.
#[inline]
fn mix_block_slice(
    scale: BlockScale,
    channels: usize,
    left: &[i32],
    right: &[i32],
    out: &mut [[f32; 2]],
    gl: f32,
    gr: f32,
) {
    #[cfg(target_arch = "x86_64")]
    if simd_block::mix_block(scale, channels, left, right, out, gl, gr) {
        return;
    }
    mix_block_scalar(scale, channels, left, right, out, gl, gr);
}

#[cfg_attr(target_arch = "x86_64", inline(never))]
fn mix_block_scalar(
    scale: BlockScale,
    channels: usize,
    left: &[i32],
    right: &[i32],
    out: &mut [[f32; 2]],
    gl: f32,
    gr: f32,
) {
    macro_rules! mix_loop {
        ($conv:expr) => {{
            let conv = $conv;
            if channels == 1 {
                for (dst, &v) in out.iter_mut().zip(left) {
                    let f = conv(v);
                    dst[0] += f * gl;
                    dst[1] += f * gr;
                }
            } else {
                for (dst, (&l, &r)) in out.iter_mut().zip(left.iter().zip(right)) {
                    dst[0] += conv(l) * gl;
                    dst[1] += conv(r) * gr;
                }
            }
        }};
    }
    match scale {
        BlockScale::I16 => mix_loop!(|v: i32| f32::from(v as i16) * (1.0 / 32_768.0)),
        BlockScale::I24 => mix_loop!(|v: i32| (v as f32) * (1.0 / 8_388_608.0)),
        BlockScale::F32Bits => mix_loop!(|v: i32| f32::from_bits(v as u32)),
        BlockScale::Scaled(inv) => mix_loop!(|v: i32| (v as f32) * inv),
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

    /// Reads frames `first..first + out.len()` as stereo from the file itself, past the pages in memory.
    /// Waits for the disk and allocates: never on the audio thread. Frames past the end are silence.
    ///
    /// # Errors
    /// When the file cannot be read.
    pub fn read_file(&self, first: u64, out: &mut [[f32; 2]]) -> std::io::Result<()> {
        out.fill([0.0; 2]);
        let here = usize::try_from(self.frames.saturating_sub(first)).unwrap_or(usize::MAX);
        let count = here.min(out.len());
        let Some(out) = out.get_mut(..count).filter(|out| !out.is_empty()) else {
            return Ok(());
        };
        let mut bytes = vec![0; count * self.fmt.bytes_per_frame()];
        self.source.read(first, &mut bytes)?;
        self.fmt.decode(&bytes, 0, out, None);
        Ok(())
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

    /// Audio thread: fuses pinned-page decode + diagonal stereo gain `(gl, gr)`
    /// directly into `out` (`out[i] += [l * gl, r * gr]`) without an intermediate
    /// scratch buffer. Handles multi-page pinned PCM and single/two-block pinned
    /// block streams (including cross-512-frame and cross-page boundaries and
    /// `BlockScale::F32Bits`). Returns `Some(Read)` when handled on the fast
    /// path, or `None` to fall back to [`Self::read_cached`].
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
        let p0 = page_of(first, self.shift);
        let p1 = page_of(first + total - 1, self.shift);
        let first_page = self.pinned.get(p0)?.get()?;
        match first_page {
            Page::Pcm(first_bytes) => {
                if !matches!(
                    (self.fmt.encoding, self.fmt.channels),
                    (Encoding::I16 | Encoding::I24 | Encoding::F32, 1 | 2)
                ) {
                    return None;
                }
                let fb = self.fmt.bytes_per_frame();
                if p0 == p1 {
                    let offset = (first & mask) as usize;
                    let src = first_bytes.get(offset * fb..(offset + out.len()) * fb)?;
                    return mix_pcm_slice(self.fmt, src, out, gl, gr).then(Read::default);
                }
                for p in (p0 + 1)..=p1 {
                    if !matches!(
                        self.pinned.get(p).and_then(OnceLock::get),
                        Some(Page::Pcm(_))
                    ) {
                        return None;
                    }
                }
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
                    if !mix_pcm_slice(self.fmt, src, chunk, gl, gr) {
                        return None;
                    }
                    rest = tail;
                    pos += take as u64;
                }
                Some(Read::default())
            }
            Page::Blocks(bytes0) => {
                const BLOCK: usize = BLOCK_FRAMES;
                const BLOCK_SHIFT: u32 = BLOCK.trailing_zeros();
                if out.len() > BLOCK {
                    return None;
                }
                let packing = self.packing.as_ref()?;
                let channels = usize::from(self.fmt.channels);
                if !(1..=2).contains(&channels) {
                    return None;
                }
                let offset0 = (first & mask) as usize;
                let skip0 = offset0 & (BLOCK - 1);
                let idx0 = (first >> BLOCK_SHIFT) as usize;
                if skip0 + out.len() <= BLOCK {
                    let (frames, values) = decoded.get_or_decode(self.id.0, idx0, |out_vals| {
                        let group = block(bytes0, offset0 >> BLOCK_SHIFT)?;
                        packing.decoder.decode_block(group, idx0, out_vals)
                    })?;
                    if skip0 + out.len() > frames {
                        return None;
                    }
                    let [left, right] = values;
                    let left = left.get(skip0..skip0 + out.len())?;
                    let right = right.get(skip0..skip0 + out.len())?;
                    mix_block_slice(packing.scale, channels, left, right, out, gl, gr);
                    return Some(Read::default());
                }
                // Crosses one 512-frame block boundary (and possibly a page boundary):
                // decode and validate both blocks into the 2-slot LRU before mutating `out`.
                let n0 = BLOCK - skip0;
                let n1 = out.len() - n0;
                let bytes1: &[u8] = if p1 == p0 {
                    bytes0
                } else {
                    match self.pinned.get(p1)?.get()? {
                        Page::Blocks(b) => b,
                        Page::Pcm(_) => return None,
                    }
                };
                let (f0, _) = decoded.get_or_decode(self.id.0, idx0, |out_vals| {
                    let group = block(bytes0, offset0 >> BLOCK_SHIFT)?;
                    packing.decoder.decode_block(group, idx0, out_vals)
                })?;
                if skip0 + n0 > f0 {
                    return None;
                }
                let idx1 = idx0 + 1;
                let offset1 = ((first + n0 as u64) & mask) as usize;
                let (f1, _) = decoded.get_or_decode(self.id.0, idx1, |out_vals| {
                    let group = block(bytes1, offset1 >> BLOCK_SHIFT)?;
                    packing.decoder.decode_block(group, idx1, out_vals)
                })?;
                if n1 > f1 {
                    return None;
                }
                let [l0, r0] = decoded.get_cached(self.id.0, idx0)?;
                let [l1, r1] = decoded.get_cached(self.id.0, idx1)?;
                let (chunk0, chunk1) = out.split_at_mut(n0);
                mix_block_slice(
                    packing.scale,
                    channels,
                    l0.get(skip0..skip0 + n0)?,
                    r0.get(skip0..skip0 + n0)?,
                    chunk0,
                    gl,
                    gr,
                );
                mix_block_slice(
                    packing.scale,
                    channels,
                    l1.get(..n1)?,
                    r1.get(..n1)?,
                    chunk1,
                    gl,
                    gr,
                );
                Some(Read::default())
            }
        }
    }

    /// [`Self::read_mixed`] reusing `decoded`, the last codec blocks this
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
        const BLOCK: usize = BLOCK_FRAMES;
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
            let skip = at & BLOCK_MASK;
            let n = (BLOCK - skip).min(out.len() - done);
            let Some(chunk) = out.get_mut(done..done + n) else {
                break;
            };
            let index = ((page_first + at as u64) >> BLOCK_SHIFT) as usize;
            let Some((frames, values)) = d.get_or_decode(self.id.0, index, |out_vals| {
                let group = block(bytes, at >> BLOCK_SHIFT)?;
                packing.decoder.decode_block(group, index, out_vals)
            }) else {
                std::hint::cold_path();
                chunk.fill([0.0; 2]);
                return false;
            };
            emit_decoded_chunk(packing, channels, frames, values, skip, chunk, mix);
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
        const BLOCK: usize = BLOCK_FRAMES;
        const BLOCK_MASK: usize = BLOCK - 1;
        const BLOCK_SHIFT: u32 = BLOCK.trailing_zeros();
        let Some(packing) = self.packing.as_ref() else {
            out.fill([0.0; 2]);
            return false;
        };
        let page_first = (page as u64) << self.shift;
        let channels = usize::from(self.fmt.channels);
        let mut values = [[0i32; BLOCK_FRAMES]; 2];
        let mut done = 0;
        while done < out.len() {
            let at = offset + done;
            let skip = at & BLOCK_MASK;
            let n = (BLOCK - skip).min(out.len() - done);
            let Some(chunk) = out.get_mut(done..done + n) else {
                break;
            };
            let index = ((page_first + at as u64) >> BLOCK_SHIFT) as usize;
            let Some(frames) = block(bytes, at >> BLOCK_SHIFT)
                .and_then(|group| packing.decoder.decode_block(group, index, &mut values))
            else {
                chunk.fill([0.0; 2]);
                return false;
            };
            emit_decoded_chunk(packing, channels, frames, &values, skip, chunk, mix);
            done += n;
        }
        true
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
        let mut inv_step: Option<f64> = None;
        let mut pushed_any = false;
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
            let inv = *inv_step.get_or_insert_with(|| 1.0 / step.max(1e-3));
            let page_due_at = page_due_inv(page, self.shift, first..end, due, inv, descending);
            if client.push_no_wake(Request {
                sample: self.id,
                page: page as u32,
                due: page_due_at,
            }) {
                pushed_any = true;
            } else {
                entry.store(ABSENT, Ordering::Relaxed);
            }
        }
        if pushed_any {
            client.wake();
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

impl Sample {
    /// Constant-step 2-point linear stereo resampler (`HqiMode::Standard`) using
    /// AVX2+FMA 4-frame unrolling with scalar fallback.
    #[inline]
    pub fn resample_linear_const_stereo(
        window: &[[f32; 2]],
        raw: &mut [[f32; 2]],
        base: f64,
        lo: i64,
        start_frame: u64,
        first_step: f64,
    ) -> usize {
        if raw.is_empty() {
            return 0;
        }
        let p0 = first_step.mul_add(start_frame as f64, base) - lo as f64;
        let p1 =
            first_step.mul_add((start_frame + (raw.len() - 1) as u64) as f64, base) - lo as f64;
        let (p_min, p_max) = (p0.min(p1), p0.max(p1));
        #[cfg(target_arch = "x86_64")]
        if window.len() >= 2
            && start_frame.saturating_add(raw.len() as u64) <= (1u64 << 53)
            && p_min.is_finite()
            && p_max.is_finite()
            && p_min >= 0.0
            && p_max < (i32::MAX - 2) as f64
            && (p_max.floor() as usize).saturating_add(2) <= window.len()
            && simd_block::resample_linear_const_stereo(
                window,
                raw,
                base,
                lo,
                start_frame,
                first_step,
            )
        {
            return raw.len();
        }
        let mut filled = 0;
        for (i, frame) in raw.iter_mut().enumerate() {
            let x = (base + first_step * (start_frame + i as u64) as f64) - lo as f64;
            if !x.is_finite() || x < 0.0 {
                break;
            }
            let b = x.floor() as usize;
            let Some(&[a, b1]) = window.get(b..b + 2) else {
                break;
            };
            let t = (x - b as f64) as f32;
            *frame = [
                (b1[0] - a[0]).mul_add(t, a[0]),
                (b1[1] - a[1]).mul_add(t, a[1]),
            ];
            filled += 1;
        }
        filled
    }

    /// Ramped 2-point linear stereo resampler (`HqiMode::Standard`).
    #[inline]
    pub fn resample_linear_ramp_stereo(
        window: &[[f32; 2]],
        raw_buf: &mut [[f32; 2]],
        (lo, n, base, frames): (i64, usize, f64, u64),
        (first_step, per_frame, ramp_frames): (f64, f64, u64),
    ) -> usize {
        let mut filled = 0;
        for (i, dst) in raw_buf
            .get_mut(..n.min(raw_buf.len()))
            .unwrap_or_default()
            .iter_mut()
            .enumerate()
        {
            let k = frames + i as u64;
            let travel = if per_frame == 0.0 {
                first_step * k as f64
            } else {
                let m = k.min(ramp_frames);
                let m_f = m as f64;
                let ramped = first_step * m_f + 0.5 * per_frame * m_f * (m_f - 1.0);
                if k <= ramp_frames {
                    ramped
                } else {
                    let end_step = first_step + per_frame * ramp_frames as f64;
                    ramped + end_step * (k - ramp_frames) as f64
                }
            };
            let x = base + travel - lo as f64;
            if !x.is_finite() || x < 0.0 {
                break;
            }
            let b = x.floor() as usize;
            let Some(&[a, b1]) = window.get(b..b + 2) else {
                break;
            };
            let t = (x - b as f64) as f32;
            *dst = [
                (b1[0] - a[0]).mul_add(t, a[0]),
                (b1[1] - a[1]).mul_add(t, a[1]),
            ];
            filled = i + 1;
        }
        filled
    }

    /// Fills pre-amp stereo gain slots while smoothing diagonal gains toward target.
    #[inline]
    pub fn fill_smooth_diag_amp(
        dst: &mut [[f32; 2]],
        [mut gl, mut gr]: [f32; 2],
        [tl, tr]: [f32; 2],
        coef: f32,
        level: f32,
    ) -> (f32, f32) {
        for slot in dst.iter_mut() {
            gl += (tl - gl) * coef;
            gr += (tr - gr) * coef;
            *slot = [gl * level, gr * level];
        }
        (gl, gr)
    }

    /// Mixes `src` into `dst` while smoothing diagonal gains toward target.
    #[inline]
    pub fn mix_smooth_diag_stereo(
        dst: &mut [[f32; 2]],
        src: &[[f32; 2]],
        [mut gl, mut gr]: [f32; 2],
        [tl, tr]: [f32; 2],
        coef: f32,
        level: f32,
    ) -> (f32, f32) {
        for (frame, &[sl, sr]) in dst.iter_mut().zip(src.iter()) {
            gl += (tl - gl) * coef;
            gr += (tr - gr) * coef;
            frame[0] = frame[0].algebraic_add(sl.algebraic_mul(gl.algebraic_mul(level)));
            frame[1] = frame[1].algebraic_add(sr.algebraic_mul(gr.algebraic_mul(level)));
        }
        (gl, gr)
    }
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

    #[cfg(target_arch = "x86_64")]
    #[allow(clippy::indexing_slicing)]
    #[test]
    fn simd_block_and_pcm_mix_match_scalar() {
        use super::simd_block;
        use crate::source::BlockScale;
        for len in [0usize, 1, 3, 4, 7, 8, 9, 15, 16, 17, 24, 31, 64, 131] {
            let left: Vec<i32> = (0..len)
                .map(|i| ((i as i32 * 997) - 32_768) ^ 0x1_0000)
                .collect();
            let right: Vec<i32> = (0..len).map(|i| 32_767 - (i as i32 * 521)).collect();

            // BlockScale::I16, I24, Scaled, F32Bits mono & stereo parity across scalar, AVX2, and AVX-512
            for scale in [
                BlockScale::I16,
                BlockScale::I24,
                BlockScale::Scaled(1.0 / 65_536.0),
                BlockScale::F32Bits,
            ] {
                for channels in [1usize, 2] {
                    let mut want_scalar = vec![[0.0f32; 2]; len];
                    super::emit_block_scalar(
                        scale,
                        channels,
                        &left,
                        &right,
                        &mut want_scalar,
                        None,
                    );
                    for (i, &g) in want_scalar.iter().enumerate() {
                        let fl = scale.value(left[i]);
                        let fr = if channels == 1 {
                            fl
                        } else {
                            scale.value(right[i])
                        };
                        assert_eq!(
                            [g[0].to_bits(), g[1].to_bits()],
                            [fl.to_bits(), fr.to_bits()],
                            "scalar block mismatch scale={scale:?} ch={channels} len={len} i={i}"
                        );
                    }
                    let mut got = vec![[0.0f32; 2]; len];
                    if simd_block::emit_block(scale, channels, &left, &right, &mut got) {
                        for (i, (&g, &w)) in got.iter().zip(&want_scalar).enumerate() {
                            assert_eq!(
                                [g[0].to_bits(), g[1].to_bits()],
                                [w[0].to_bits(), w[1].to_bits()],
                                "dispatch block mismatch scale={scale:?} ch={channels} len={len} i={i}"
                            );
                        }
                        let (a2, a512) =
                            simd_block::test_all_tiers_emit_block(scale, channels, &left, &right);
                        for i in 0..len {
                            assert_eq!(
                                [a2[i][0].to_bits(), a2[i][1].to_bits()],
                                [want_scalar[i][0].to_bits(), want_scalar[i][1].to_bits()],
                                "AVX2 block mismatch scale={scale:?} ch={channels} len={len} i={i}"
                            );
                            assert_eq!(
                                [a512[i][0].to_bits(), a512[i][1].to_bits()],
                                [want_scalar[i][0].to_bits(), want_scalar[i][1].to_bits()],
                                "AVX512 block mismatch scale={scale:?} ch={channels} len={len} i={i}"
                            );
                        }
                    }
                }
            }

            // Stereo PCM I16 mix parity
            let init: Vec<[f32; 2]> = (0..len)
                .map(|i| [0.125 * (i as f32), -0.25 * (i as f32)])
                .collect();
            let (gl, gr) = (0.73f32, -0.41f32);
            let mut bytes_s = Vec::with_capacity(len * 4);
            for i in 0..len {
                bytes_s.extend_from_slice(&(left[i] as i16).to_le_bytes());
                bytes_s.extend_from_slice(&(right[i] as i16).to_le_bytes());
            }
            let mut got_mix_s = init.clone();
            if simd_block::mix_pcm_i16_stereo(&bytes_s, &mut got_mix_s, gl, gr) {
                for i in 0..len {
                    let l = f32::from(left[i] as i16) * (1.0 / 32_768.0);
                    let r = f32::from(right[i] as i16) * (1.0 / 32_768.0);
                    let want = [init[i][0] + l * gl, init[i][1] + r * gr];
                    assert!((got_mix_s[i][0] - want[0]).abs() < 1e-5);
                    assert!((got_mix_s[i][1] - want[1]).abs() < 1e-5);
                }
            }

            // Mono PCM I16 mix parity
            let mut bytes_m = Vec::with_capacity(len * 2);
            for &sample in left.iter().take(len) {
                bytes_m.extend_from_slice(&(sample as i16).to_le_bytes());
            }
            let mut got_mix_m = init.clone();
            if simd_block::mix_pcm_i16_mono(&bytes_m, &mut got_mix_m, gl, gr) {
                for i in 0..len {
                    let v = f32::from(left[i] as i16) * (1.0 / 32_768.0);
                    let want = [init[i][0] + v * gl, init[i][1] + v * gr];
                    assert!((got_mix_m[i][0] - want[0]).abs() < 1e-5);
                    assert!((got_mix_m[i][1] - want[1]).abs() < 1e-5);
                }
            }

            // Stereo & mono PCM I24 mix parity
            let mut bytes_24s = Vec::with_capacity(len * 6);
            let mut bytes_24m = Vec::with_capacity(len * 3);
            for i in 0..len {
                let lb = left[i].to_le_bytes();
                let rb = right[i].to_le_bytes();
                bytes_24s.extend_from_slice(&lb[..3]);
                bytes_24s.extend_from_slice(&rb[..3]);
                bytes_24m.extend_from_slice(&lb[..3]);
            }
            let mut got_24s = init.clone();
            if simd_block::mix_pcm_i24_stereo(&bytes_24s, &mut got_24s, gl, gr) {
                for i in 0..len {
                    let l = (i32::from_le_bytes([
                        0,
                        bytes_24s[i * 6],
                        bytes_24s[i * 6 + 1],
                        bytes_24s[i * 6 + 2],
                    ]) >> 8) as f32
                        * (1.0 / 8_388_608.0);
                    let r = (i32::from_le_bytes([
                        0,
                        bytes_24s[i * 6 + 3],
                        bytes_24s[i * 6 + 4],
                        bytes_24s[i * 6 + 5],
                    ]) >> 8) as f32
                        * (1.0 / 8_388_608.0);
                    let want = [init[i][0] + l * gl, init[i][1] + r * gr];
                    assert!((got_24s[i][0] - want[0]).abs() < 1e-5);
                    assert!((got_24s[i][1] - want[1]).abs() < 1e-5);
                }
            }
            let mut got_24m = init.clone();
            if simd_block::mix_pcm_i24_mono(&bytes_24m, &mut got_24m, gl, gr) {
                for i in 0..len {
                    let v = (i32::from_le_bytes([
                        0,
                        bytes_24m[i * 3],
                        bytes_24m[i * 3 + 1],
                        bytes_24m[i * 3 + 2],
                    ]) >> 8) as f32
                        * (1.0 / 8_388_608.0);
                    let want = [init[i][0] + v * gl, init[i][1] + v * gr];
                    assert!((got_24m[i][0] - want[0]).abs() < 1e-5);
                    assert!((got_24m[i][1] - want[1]).abs() < 1e-5);
                }
            }

            // Stereo & mono PCM F32 mix parity
            let mut bytes_32s = Vec::with_capacity(len * 8);
            let mut bytes_32m = Vec::with_capacity(len * 4);
            for i in 0..len {
                let lf = (left[i] as f32) * (1.0 / 8_388_608.0);
                let rf = (right[i] as f32) * (1.0 / 8_388_608.0);
                bytes_32s.extend_from_slice(&lf.to_le_bytes());
                bytes_32s.extend_from_slice(&rf.to_le_bytes());
                bytes_32m.extend_from_slice(&lf.to_le_bytes());
            }
            let mut got_32s = init.clone();
            if simd_block::mix_pcm_f32_stereo(&bytes_32s, &mut got_32s, gl, gr) {
                for i in 0..len {
                    let lf = (left[i] as f32) * (1.0 / 8_388_608.0);
                    let rf = (right[i] as f32) * (1.0 / 8_388_608.0);
                    let want = [init[i][0] + lf * gl, init[i][1] + rf * gr];
                    assert!((got_32s[i][0] - want[0]).abs() < 1e-5);
                    assert!((got_32s[i][1] - want[1]).abs() < 1e-5);
                }
            }
            let mut got_32m = init.clone();
            if simd_block::mix_pcm_f32_mono(&bytes_32m, &mut got_32m, gl, gr) {
                for i in 0..len {
                    let vf = (left[i] as f32) * (1.0 / 8_388_608.0);
                    let want = [init[i][0] + vf * gl, init[i][1] + vf * gr];
                    assert!((got_32m[i][0] - want[0]).abs() < 1e-5);
                    assert!((got_32m[i][1] - want[1]).abs() < 1e-5);
                }
            }

            // Block mix bit-exact parity across AVX2, AVX-512, and scalar
            for scale in [
                BlockScale::I16,
                BlockScale::I24,
                BlockScale::Scaled(1.0 / 65_536.0),
                BlockScale::F32Bits,
            ] {
                for channels in [1usize, 2] {
                    let mut want_mix = init.clone();
                    super::mix_block_scalar(scale, channels, &left, &right, &mut want_mix, gl, gr);
                    let (m2, m512) = simd_block::test_all_tiers_mix_block(
                        scale, channels, &left, &right, &init, gl, gr,
                    );
                    for i in 0..len {
                        assert_eq!(
                            [m2[i][0].to_bits(), m2[i][1].to_bits()],
                            [want_mix[i][0].to_bits(), want_mix[i][1].to_bits()],
                            "AVX2 mix_block mismatch scale={scale:?} ch={channels} len={len} i={i}"
                        );
                        assert_eq!(
                            [m512[i][0].to_bits(), m512[i][1].to_bits()],
                            [want_mix[i][0].to_bits(), want_mix[i][1].to_bits()],
                            "AVX512 mix_block mismatch scale={scale:?} ch={channels} len={len} i={i}"
                        );
                    }
                }
            }
        }
    }

    #[test]
    #[allow(clippy::indexing_slicing, clippy::unwrap_used)]
    fn decoded_lru_avoids_boundary_redecodes_and_mix_wraps_i16() {
        use std::sync::Arc;
        use std::sync::atomic::{AtomicUsize, Ordering};

        use crate::fmt::{Encoding, MAX_CHANNELS, SampleFmt};
        use crate::source::{BLOCK_FRAMES, BlockDecoder, BlockScale, Packing, Source};
        use crate::store::{BlobKey, Store, StoreConfig};

        struct CountingI16Decoder {
            calls: AtomicUsize,
            fail_block: Option<usize>,
        }
        impl BlockDecoder for CountingI16Decoder {
            fn decode_block(
                &self,
                _encoded: &[u8],
                block_index: usize,
                out: &mut [[i32; BLOCK_FRAMES]; 2],
            ) -> Option<usize> {
                self.calls.fetch_add(1, Ordering::Relaxed);
                if self.fail_block == Some(block_index) {
                    return None;
                }
                for i in 0..BLOCK_FRAMES {
                    // Values > i16::MAX exercise wrapping 16-bit mid/side sums (R5).
                    out[0][i] = 40_000 + (block_index as i32) * 100 + i as i32;
                    out[1][i] = -40_000 - (block_index as i32) * 100 - i as i32;
                }
                Some(BLOCK_FRAMES)
            }
        }
        struct BlockSource {
            packing: Packing,
            blocks: usize,
        }
        impl Source for BlockSource {
            fn read(&self, _first: u64, out: &mut [u8]) -> std::io::Result<()> {
                out.fill(0);
                Ok(())
            }
            fn packing(&self) -> Option<&Packing> {
                Some(&self.packing)
            }
            fn read_blocks(
                &self,
                blocks: std::ops::Range<usize>,
            ) -> std::io::Result<(Vec<u8>, Vec<u32>)> {
                let n = blocks.len().min(self.blocks);
                let bytes = vec![1u8; n * 4];
                let starts: Vec<u32> = (0..=n).map(|i| (i * 4) as u32).collect();
                Ok((bytes, starts))
            }
        }

        let fmt = SampleFmt {
            encoding: Encoding::I16,
            channels: 2,
        };
        let dec = Arc::new(CountingI16Decoder {
            calls: AtomicUsize::new(0),
            fail_block: Some(2),
        });
        let src = Arc::new(BlockSource {
            packing: Packing {
                decoder: dec.clone(),
                scale: BlockScale::I16,
            },
            blocks: 4,
        });
        let cfg = StoreConfig {
            cache_bytes: 128 * 1024,
            ..StoreConfig::DEFAULT
        };
        let mut store = Store::new(cfg).unwrap();
        let client = store.client();
        let frames = 4 * BLOCK_FRAMES as u64;
        let sample = store
            .load(
                &BlobKey {
                    file: "lru-i16".into(),
                    offset: 0,
                    fmt,
                },
                src,
                frames,
                std::slice::from_ref(&(0..frames)),
            )
            .unwrap();

        let mut decoded = super::Decoded::new();
        let mut out = vec![[0.0f32; 2]; 128];

        // Alternate across the 512-frame boundary between blocks 0 and 1: only 2 decodes total.
        for _ in 0..8 {
            assert_eq!(
                sample
                    .read_cached(&client, 450, &mut out, None, Some(&mut decoded))
                    .missing,
                0
            );
            assert_eq!(
                sample
                    .read_cached(&client, 500, &mut out, None, Some(&mut decoded))
                    .missing,
                0
            );
        }
        assert_eq!(dec.calls.load(Ordering::Relaxed), 2);

        // Failed decode on block 2 must not corrupt the MRU sibling slot (block 1).
        let mut bad = vec![[1.0f32; 2]; 16];
        assert_eq!(
            sample
                .read_cached(&client, 1024, &mut bad, None, Some(&mut decoded))
                .missing,
            16
        );
        assert_eq!(bad, vec![[0.0f32; 2]; 16]);
        let before = dec.calls.load(Ordering::Relaxed);
        assert_eq!(
            sample
                .read_cached(&client, 520, &mut out, None, Some(&mut decoded))
                .missing,
            0
        );
        assert_eq!(dec.calls.load(Ordering::Relaxed), before);

        // `mix_scaled_cached` must wrap `BlockScale::I16` identically to `read_cached`
        // (including values outside i16::MIN..=i16::MAX).
        let (gl, gr) = (0.75f32, -0.5f32);
        let mut ref_buf = vec![[0.0f32; 2]; 64];
        assert_eq!(
            sample
                .read_cached(&client, 10, &mut ref_buf, None, Some(&mut decoded))
                .missing,
            0
        );
        let mut mix_out = vec![[0.25f32, -0.125f32]; 64];
        let mut want = mix_out.clone();
        for (w, &r) in want.iter_mut().zip(&ref_buf) {
            w[0] += r[0] * gl;
            w[1] += r[1] * gr;
        }
        assert!(
            sample
                .mix_scaled_cached(10, &mut mix_out, gl, gr, &mut decoded)
                .is_some()
        );
        assert_eq!(mix_out, want);

        // Cross-512-frame block boundary `mix_scaled_cached` must also take the fast path
        // and stay bit-identical to `read_cached` + mix.
        let mut cross_ref = vec![[0.0f32; 2]; 128];
        assert_eq!(
            sample
                .read_cached(&client, 450, &mut cross_ref, None, Some(&mut decoded))
                .missing,
            0
        );
        let mut cross_mix = vec![[0.25f32, -0.125f32]; 128];
        let mut cross_want = cross_mix.clone();
        for (w, &r) in cross_want.iter_mut().zip(&cross_ref) {
            w[0] += r[0] * gl;
            w[1] += r[1] * gr;
        }
        assert!(
            sample
                .mix_scaled_cached(450, &mut cross_mix, gl, gr, &mut decoded)
                .is_some()
        );
        assert_eq!(cross_mix, cross_want);

        // Also exercise `mix.is_some()` on `emit_block_scalar` path.
        let mut mix = [[0.0f32; 2]; MAX_CHANNELS];
        mix[0] = [0.5, 0.25];
        mix[1] = [-0.75, 1.0];
        let mut mixed_out = vec![[0.0f32; 2]; 64];
        assert_eq!(
            sample
                .read_cached(&client, 10, &mut mixed_out, Some(&mix), Some(&mut decoded))
                .missing,
            0
        );
        for (got, &r) in mixed_out.iter().zip(&ref_buf) {
            let expected = [
                r[0] * mix[0][0] + r[1] * mix[1][0],
                r[0] * mix[0][1] + r[1] * mix[1][1],
            ];
            assert_eq!(*got, expected);
        }
    }
}
