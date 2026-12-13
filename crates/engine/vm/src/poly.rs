//! KSP polyphonic variables: one set of cells per note event, shared by
//! its note and release callbacks.

/// Note events whose polyphonic cells are kept at once (Kontakt keeps 8192).
pub(crate) const POLY_EVENTS: usize = 8_192;
const BUCKETS: usize = POLY_EVENTS * 2;
const BUCKET_MASK: usize = BUCKETS - 1;
const EMPTY: u16 = u16::MAX;

#[inline]
fn hash_event(event: u32) -> usize {
    // Murmur3 fmix32 finalizer for well-distributed bucket indices.
    let mut x = event;
    x ^= x >> 16;
    x = x.wrapping_mul(0x85eb_ca6b);
    x ^= x >> 13;
    x = x.wrapping_mul(0xc2b2_ae35);
    x ^= x >> 16;
    (x as usize) & BUCKET_MASK
}

/// Flat O(1) polyphonic cell table: one contiguous `Box<[i64]>` allocation,
/// open-addressed power-of-two lookup with backward-shift deletion (zero
/// tombstones, zero RT rehashing), and an O(1) ring eviction cursor.
pub(crate) struct PolyTable {
    stride: usize,
    cells: Box<[i64]>,
    events: Box<[u32]>,
    users: Box<[u16]>,
    used: Box<[u64]>,
    buckets: Box<[u16]>,
    cursor: usize,
}

impl PolyTable {
    pub(crate) fn new(stride: usize) -> Self {
        if stride == 0 {
            return Self {
                stride: 0,
                cells: Box::default(),
                events: Box::default(),
                users: Box::default(),
                used: Box::default(),
                buckets: Box::default(),
                cursor: 0,
            };
        }
        Self {
            stride,
            cells: vec![0; POLY_EVENTS * stride].into(),
            events: vec![0; POLY_EVENTS].into(),
            users: vec![0; POLY_EVENTS].into(),
            used: vec![0; POLY_EVENTS].into(),
            buckets: vec![EMPTY; BUCKETS].into(),
            cursor: 0,
        }
    }

    #[inline]
    pub(crate) fn cells_mut(&mut self, slot: usize) -> &mut [i64] {
        if self.stride == 0 || slot >= POLY_EVENTS {
            return &mut [];
        }
        let start = slot * self.stride;
        self.cells
            .get_mut(start..start + self.stride)
            .unwrap_or(&mut [])
    }

    #[inline]
    fn find(&self, event: u32) -> Option<usize> {
        let mut idx = hash_event(event);
        for _ in 0..BUCKETS {
            let entry = self.buckets.get(idx).copied().unwrap_or(EMPTY);
            if entry == EMPTY {
                return None;
            }
            let slot = usize::from(entry);
            if self.events.get(slot).copied() == Some(event) {
                return Some(slot);
            }
            idx = (idx + 1) & BUCKET_MASK;
        }
        None
    }

    #[inline]
    fn insert(&mut self, event: u32, slot: usize) {
        let Ok(tag) = u16::try_from(slot) else {
            return;
        };
        let mut idx = hash_event(event);
        for _ in 0..BUCKETS {
            if let Some(b) = self.buckets.get_mut(idx)
                && *b == EMPTY
            {
                *b = tag;
                return;
            }
            idx = (idx + 1) & BUCKET_MASK;
        }
    }

    /// Removes `slot` (keyed by `event`) using backward-shift deletion so the
    /// open-addressed table never accumulates tombstones or requires rehashing.
    #[inline]
    fn remove(&mut self, event: u32, slot: usize) {
        let Ok(tag) = u16::try_from(slot) else {
            return;
        };
        let mut idx = hash_event(event);
        let mut found = None;
        for _ in 0..BUCKETS {
            let entry = self.buckets.get(idx).copied().unwrap_or(EMPTY);
            if entry == EMPTY {
                return;
            }
            if entry == tag {
                found = Some(idx);
                break;
            }
            idx = (idx + 1) & BUCKET_MASK;
        }
        let Some(mut hole) = found else {
            return;
        };
        let mut next = (hole + 1) & BUCKET_MASK;
        for _ in 0..BUCKETS {
            let entry = self.buckets.get(next).copied().unwrap_or(EMPTY);
            if entry == EMPTY {
                break;
            }
            let key = self.events.get(usize::from(entry)).copied().unwrap_or(0);
            let home = hash_event(key);
            let dist_next = next.wrapping_sub(home) & BUCKET_MASK;
            let dist_hole = hole.wrapping_sub(home) & BUCKET_MASK;
            if dist_hole < dist_next {
                if let Some(b) = self.buckets.get_mut(hole) {
                    *b = entry;
                }
                hole = next;
            }
            next = (next + 1) & BUCKET_MASK;
        }
        if let Some(b) = self.buckets.get_mut(hole) {
            *b = EMPTY;
        }
    }

    /// The polyphonic cells for a callback of `event`: O(1) lookup, else
    /// ring-evicts the next free slot and initializes it from `defaults`.
    pub(crate) fn take(&mut self, event: u32, starts: &mut u64, defaults: &[i64]) -> usize {
        if self.stride == 0 {
            return usize::MAX;
        }
        *starts += 1;
        if let Some(slot) = self.find(event) {
            if let Some(u) = self.users.get_mut(slot) {
                *u = u.saturating_add(1);
            }
            if let Some(t) = self.used.get_mut(slot) {
                *t = *starts;
            }
            return slot;
        }
        let mut chosen = None;
        for step in 0..POLY_EVENTS {
            let slot = (self.cursor + step) & (POLY_EVENTS - 1);
            if self.users.get(slot).copied() == Some(0) {
                self.cursor = (slot + 1) & (POLY_EVENTS - 1);
                chosen = Some(slot);
                break;
            }
        }
        let Some(slot) = chosen else {
            return usize::MAX;
        };
        if self.used.get(slot).copied().unwrap_or(0) != 0 {
            let old_event = self.events.get(slot).copied().unwrap_or(0);
            self.remove(old_event, slot);
        }
        if let Some(ev) = self.events.get_mut(slot) {
            *ev = event;
        }
        if let Some(u) = self.users.get_mut(slot) {
            *u = 1;
        }
        if let Some(t) = self.used.get_mut(slot) {
            *t = *starts;
        }
        self.insert(event, slot);
        let start = slot * self.stride;
        if let Some(dst) = self.cells.get_mut(start..start + self.stride) {
            if dst.len() == defaults.len() {
                dst.copy_from_slice(defaults);
            } else {
                dst.fill(0);
            }
        }
        slot
    }

    #[inline]
    pub(crate) fn free(&mut self, slot: usize) {
        if let Some(u) = self.users.get_mut(slot) {
            *u = u.saturating_sub(1);
        }
    }
}
