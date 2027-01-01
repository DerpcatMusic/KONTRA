//! Fixed pool of streamed pages, shared by every sample of a store.
//!
//! The audio thread reads a slot while the I/O thread may be refilling it for
//! another page, so each slot is a seqlock: the reader copies words via relaxed
//! atomic loads, decodes, then checks that the generation and owner did not
//! change. A torn read is reported as missing (silence), never as wrong audio.
//! Bytes are relaxed atomics (plain loads on hardware, race-free under the
//! memory model); staging into a stack `MaybeUninit` prefix uses one local
//! `unsafe` slice view over the initialized elements.

use std::mem::MaybeUninit;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering, fence};

use crate::fmt::{Mix, SampleFmt};

pub(crate) struct Cache {
    slots: Box<[Slot]>,
    /// Every slot's bytes, `slot_bytes` each, little-endian eight to a word
    /// so a read loads a word, not a byte, at a time. Allocated zeroed, so
    /// the pages of slots that never fill are never made resident.
    words: Box<[AtomicU64]>,
    slot_words: usize,
}

/// Words a read copies to the stack at a time (4 KiB).
const CHUNK_WORDS: usize = 512;

#[repr(align(128))]
struct Slot {
    /// Odd while the I/O thread writes the slot.
    generation: AtomicU32,
    /// Which (sample, page) the bytes belong to; see [`tag`].
    owner: AtomicU64,
    /// Set by a read, cleared by the eviction clock: a second chance.
    touched: AtomicBool,
}

/// Owner tag of a page. Never `u64::MAX`, the empty tag.
#[inline(always)]
pub(crate) fn tag(sample: u32, page: u32) -> u64 {
    (u64::from(sample) << 32) | u64::from(page)
}

const EMPTY: u64 = u64::MAX;

impl Cache {
    pub(crate) fn new(slots: usize, slot_bytes: usize) -> Self {
        let slot_words = slot_bytes.div_ceil(8);
        let words = bytemuck::zeroed_slice_box(slots * slot_words);
        let slots = (0..slots)
            .map(|_| Slot {
                generation: AtomicU32::new(0),
                owner: AtomicU64::new(EMPTY),
                touched: AtomicBool::new(false),
            })
            .collect();
        Self {
            slots,
            words,
            slot_words,
        }
    }

    #[inline(always)]
    fn words(&self, slot: usize) -> &[AtomicU64] {
        let per = self.slot_words;
        self.words
            .get(slot * per..(slot + 1) * per)
            .unwrap_or_default()
    }

    /// Bytes of every slot.
    pub(crate) fn size(&self) -> usize {
        self.words.len() * 8
    }

    pub(crate) fn len(&self) -> usize {
        self.slots.len()
    }

    /// Audio thread. Decodes frames of slot `slot` into `out` if it still holds
    /// `owner`; otherwise leaves `out` silent and returns false.
    #[inline]
    pub(crate) fn read(
        &self,
        slot: u32,
        owner: u64,
        fmt: SampleFmt,
        first: usize,
        out: &mut [[f32; 2]],
        mix: Option<&crate::fmt::Mix>,
    ) -> bool {
        let Some(s) = self.slots.get(slot as usize) else {
            std::hint::cold_path();
            return false;
        };
        let before = s.generation.load(Ordering::Acquire);
        if before & 1 == 1 || s.owner.load(Ordering::Relaxed) != owner {
            std::hint::cold_path();
            out.fill([0.0; 2]);
            return false;
        }
        let words = self.words(slot as usize);
        if !out.is_empty() {
            read_buffered(words, fmt, first, out, mix);
        }
        fence(Ordering::Acquire);
        if s.generation.load(Ordering::Relaxed) != before {
            std::hint::cold_path();
            out.fill([0.0; 2]);
            return false;
        }
        // Avoid dirtying the slot's cache line on every read when already touched.
        if !s.touched.load(Ordering::Relaxed) {
            s.touched.store(true, Ordering::Relaxed);
        }
        true
    }

    /// I/O thread. Replaces the slot's bytes and owner.
    pub(crate) fn write(&self, slot: u32, owner: u64, data: &[u8]) {
        let Some(s) = self.slots.get(slot as usize) else {
            return;
        };
        let g = s.generation.load(Ordering::Relaxed);
        s.generation.store(g.wrapping_add(1), Ordering::Relaxed);
        fence(Ordering::Release);
        s.owner.store(owner, Ordering::Relaxed);
        let (full, rem) = data.as_chunks::<8>();
        let cells = self.words(slot as usize);
        for (cell, chunk) in cells.iter().zip(full) {
            cell.store(u64::from_le_bytes(*chunk), Ordering::Relaxed);
        }
        let mut written = full.len();
        if !rem.is_empty()
            && let Some(cell) = cells.get(written)
        {
            let mut word = [0u8; 8];
            word.iter_mut().zip(rem).for_each(|(w, &b)| *w = b);
            cell.store(u64::from_le_bytes(word), Ordering::Relaxed);
            written += 1;
        }
        for cell in cells.get(written..).unwrap_or_default() {
            cell.store(0, Ordering::Relaxed);
        }
        s.touched.store(true, Ordering::Relaxed);
        s.generation.store(g.wrapping_add(2), Ordering::Release);
    }

    /// A stale page-table lookup can only grant an extra chance to a new owner.
    pub(crate) fn renew(&self, slot: u32) {
        if let Some(s) = self.slots.get(slot as usize)
            && !s.touched.load(Ordering::Relaxed)
        {
            s.touched.store(true, Ordering::Relaxed);
        }
    }

    /// I/O thread. Age a slot before the victim hand reaches it.
    pub(crate) fn age(&self, slot: usize) {
        if let Some(s) = self.slots.get(slot) {
            s.touched.store(false, Ordering::Relaxed);
        }
    }

    /// I/O thread. Clears and returns the touched bit (clock eviction).
    pub(crate) fn take_touched(&self, slot: u32) -> bool {
        self.slots
            .get(slot as usize)
            .is_some_and(|s| s.touched.swap(false, Ordering::Relaxed))
    }
}

/// Copies `words[w0..w1]` via relaxed atomic loads into an uninitialized stack
/// buffer (zero `memset`, hoisted loop trip count) and decodes with `fmt`.
/// Out-of-line so `Sample::read_page` never carries a large stack frame.
#[inline(never)]
fn read_buffered(
    words: &[AtomicU64],
    fmt: SampleFmt,
    first: usize,
    out: &mut [[f32; 2]],
    mix: Option<&Mix>,
) {
    // 256 words (2 KiB) covers up to 341 frames of 24-bit stereo in a single
    // pass (256-frame audio callbacks plus interpolator margin) with zero
    // chunking overhead and well below the 4 KiB stack-probe threshold.
    const FAST_WORDS: usize = 256;
    let frame = fmt.bytes_per_frame().max(1);
    let total_bytes = out.len().saturating_mul(frame);
    let start0 = first.saturating_mul(frame);
    let w0_first = start0 >> 3;
    if w0_first >= words.len() {
        fmt.decode(&[], 0, out, mix);
        return;
    }
    let w1_first = start0.saturating_add(total_bytes).div_ceil(8);
    if w1_first.saturating_sub(w0_first) <= FAST_WORDS {
        copy_words_and_decode::<FAST_WORDS>(words, w0_first, w1_first, start0 & 7, fmt, out, mix);
    } else {
        read_buffered_large(words, fmt, first, out, mix);
    }
}

#[inline(never)]
fn read_buffered_large(
    words: &[AtomicU64],
    fmt: SampleFmt,
    first: usize,
    out: &mut [[f32; 2]],
    mix: Option<&Mix>,
) {
    let frame = fmt.bytes_per_frame().max(1);
    let per_chunk = ((CHUNK_WORDS - 1) * 8 / frame).max(1);
    for (k, out_chunk) in out.chunks_mut(per_chunk).enumerate() {
        let start = first
            .saturating_add(k.saturating_mul(per_chunk))
            .saturating_mul(frame);
        let w0 = start >> 3;
        let w1 = start
            .saturating_add(out_chunk.len().saturating_mul(frame))
            .div_ceil(8);
        copy_words_and_decode::<CHUNK_WORDS>(words, w0, w1, start & 7, fmt, out_chunk, mix);
    }
}

#[inline(always)]
#[allow(unsafe_code)]
fn copy_words_and_decode<const N: usize>(
    words: &[AtomicU64],
    w0: usize,
    w1: usize,
    skip: usize,
    fmt: SampleFmt,
    out: &mut [[f32; 2]],
    mix: Option<&Mix>,
) {
    let src = words.get(w0..w1.min(words.len())).unwrap_or_default();
    let len = src.len().min(N);
    let mut buf = [MaybeUninit::<[u8; 8]>::uninit(); N];
    let mut init = 0usize;
    if let (Some(dst_slice), Some(src_slice)) = (buf.get_mut(..len), src.get(..len)) {
        for (dst, word) in dst_slice.iter_mut().zip(src_slice) {
            dst.write(word.load(Ordering::Relaxed).to_le_bytes());
            init += 1;
        }
    }
    // SAFETY: `init` counts the exact contiguous prefix `buf[..init]` written
    // via `dst.write` above, and `dst_slice.len() <= N` guarantees `init <= N`.
    let init_words = unsafe { std::slice::from_raw_parts(buf.as_ptr().cast::<[u8; 8]>(), init) };
    let bytes = init_words.as_flattened().get(skip..).unwrap_or_default();
    fmt.decode(bytes, 0, out, mix);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fmt::Encoding;

    const FMT: SampleFmt = SampleFmt {
        encoding: Encoding::I16,
        channels: 1,
    };

    #[test]
    fn a_slot_reads_only_for_its_owner() {
        let cache = Cache::new(1, 4);
        cache.write(0, tag(1, 0), &[0x00, 0x40, 0x00, 0xC0]);
        let mut out = [[1.0; 2]; 2];
        assert!(cache.read(0, tag(1, 0), FMT, 0, &mut out, None));
        assert_eq!(out, [[0.5, 0.5], [-0.5, -0.5]]);
        assert!(!cache.read(0, tag(2, 0), FMT, 0, &mut out, None));
        assert_eq!(out, [[0.0; 2]; 2]);
    }

    #[test]
    fn concurrent_rewrites_never_yield_a_mixed_page() {
        // Each owner's page holds one constant value; a torn read would mix two.
        let cache = std::sync::Arc::new(Cache::new(1, 2048));
        let writer = {
            let cache = cache.clone();
            std::thread::spawn(move || {
                for round in 0..2_000u32 {
                    let byte = if round % 2 == 0 { 0x10 } else { 0x20 };
                    cache.write(0, tag(round % 2, 0), &[byte; 2048]);
                }
            })
        };
        let mut out = [[0.0; 2]; 1024];
        let mut good = 0;
        while !writer.is_finished() {
            for owner in 0..2 {
                if cache.read(0, tag(owner, 0), FMT, 0, &mut out, None) {
                    let first = out[0];
                    assert!(out.iter().all(|f| *f == first), "torn page");
                    good += 1;
                }
            }
        }
        writer.join().unwrap();
        assert!(good > 0 || cache.read(0, tag(1, 0), FMT, 0, &mut out, None));
    }

    /// The audio thread sets `touched` on one slot while the I/O thread
    /// rewrites a neighbour: no two slots may share a coherence unit (128 B:
    /// Apple's line, and x86's adjacent-line prefetch pair).
    #[test]
    fn no_two_slots_share_a_cache_line_pair() {
        assert!(std::mem::align_of::<Slot>() >= 128);
        let cache = Cache::new(4, 8);
        let a = std::ptr::from_ref(&cache.slots[0]) as usize;
        let b = std::ptr::from_ref(&cache.slots[1]) as usize;
        assert_eq!(a % 128, 0);
        assert!(b - a >= 128, "slots {} bytes apart", b - a);
    }

    #[test]
    #[allow(clippy::indexing_slicing)]
    fn cache_read_matches_fmt_decode_bit_exact_across_alignments_and_lengths() {
        use crate::fmt::MAX_CHANNELS;

        let mut mix = [[0.0f32; 2]; MAX_CHANNELS];
        mix[0] = [0.75, -0.25];
        mix[1] = [0.5, 0.875];

        let mut seed = 0xfeed_face_caf0_1234u64;
        let mut next_u8 = || -> u8 {
            seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1);
            (seed >> 56) as u8
        };

        let page_frames = 1024usize;
        for fmt in [
            SampleFmt {
                encoding: Encoding::I24,
                channels: 2,
            },
            SampleFmt {
                encoding: Encoding::I16,
                channels: 2,
            },
            SampleFmt {
                encoding: Encoding::I24,
                channels: 1,
            },
            SampleFmt {
                encoding: Encoding::I16,
                channels: 1,
            },
            SampleFmt {
                encoding: Encoding::F32,
                channels: 2,
            },
        ] {
            let slot_bytes = page_frames * fmt.bytes_per_frame();
            let data: Vec<u8> = (0..slot_bytes).map(|_| next_u8()).collect();
            let cache = Cache::new(1, slot_bytes);
            cache.write(0, tag(7, 3), &data);

            // Include cross-page reads, empty tails and offsets past the buffer.
            for first in [
                0usize,
                1,
                2,
                3,
                4,
                5,
                6,
                7,
                13,
                990,
                1015,
                1016,
                1020,
                1023,
                1024,
                usize::MAX,
            ] {
                for len in [
                    0usize, 1, 3, 4, 7, 8, 9, 15, 16, 17, 25, 65, 280, 512, 700, 1000, 1024,
                ] {
                    for mx in [None, Some(&mix)] {
                        let mut got = vec![[9.0f32; 2]; len];
                        let mut want = got.clone();
                        assert!(cache.read(0, tag(7, 3), fmt, first, &mut got, mx));
                        fmt.decode(&data, first.min(page_frames), &mut want, mx);
                        // Arbitrary F32 bytes include NaNs. Require equal payloads and signed zeros.
                        for (i, (actual, expected)) in got.iter().zip(&want).enumerate() {
                            assert_eq!(
                                actual.map(f32::to_bits),
                                expected.map(f32::to_bits),
                                "{fmt:?} first={first} len={len} mix={} frame={i}",
                                mx.is_some()
                            );
                        }
                    }
                }
            }
        }
    }
}
