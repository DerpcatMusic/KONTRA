//! Fixed pool of streamed pages, shared by every sample of a store.
//!
//! The audio thread reads a slot while the I/O thread may be refilling it for
//! another page, so each slot is a seqlock: the reader decodes, then checks that
//! the generation and owner did not change. A torn read is reported as missing
//! (silence), never as wrong audio. Bytes are relaxed atomics, which compile to
//! plain loads, so the race is sound without `unsafe`.

use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering, fence};

use crate::fmt::SampleFmt;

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
        // The frames' bytes onto the stack a chunk of words at a time, then
        // decoded from there.
        const SMALL_WORDS: usize = 66;
        let frame = fmt.bytes_per_frame().max(1);
        let total_bytes = out.len().saturating_mul(frame);
        let start0 = first * frame;
        let w0_first = start0 >> 3;
        let w1_first = (start0 + total_bytes).div_ceil(8);
        if w1_first.saturating_sub(w0_first) <= SMALL_WORDS {
            let skip = start0 & 7;
            let src = words
                .get(w0_first..w1_first.min(words.len()))
                .unwrap_or_default();
            let filled = src.len() * 8;
            let mut small = [[0u8; 8]; SMALL_WORDS];
            for (dst, word) in small.iter_mut().zip(src) {
                *dst = word.load(Ordering::Relaxed).to_le_bytes();
            }
            let bytes = small.as_flattened().get(skip..filled).unwrap_or_default();
            fmt.decode(bytes, 0, out, mix);
        } else {
            let per_chunk = ((CHUNK_WORDS - 1) * 8 / frame).max(1);
            let mut stack = [[0u8; 8]; CHUNK_WORDS];
            for (k, out) in out.chunks_mut(per_chunk).enumerate() {
                let start = (first + k * per_chunk) * frame;
                let (w0, skip) = (start >> 3, start & 7);
                let w1 = (start + out.len() * frame).div_ceil(8);
                let src = words.get(w0..w1.min(words.len())).unwrap_or_default();
                let filled = src.len() * 8;
                for (dst, word) in stack.iter_mut().zip(src) {
                    *dst = word.load(Ordering::Relaxed).to_le_bytes();
                }
                let bytes = stack.as_flattened().get(skip..filled).unwrap_or_default();
                fmt.decode(bytes, 0, out, mix);
            }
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
}
