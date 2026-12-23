//! Which groups each note may play: one bit row per ledger slot.

/// Which groups each note may play, one bit row per ledger slot.
pub struct GroupMasks {
    words: usize,
    pub groups: usize,
    bits: Box<[u64]>,
}

impl GroupMasks {
    pub fn new(notes: usize, groups: usize) -> Self {
        let words = groups.div_ceil(64).max(1);
        Self {
            words,
            groups,
            bits: vec![u64::MAX; notes * words].into(),
        }
    }

    fn row(&mut self, slot: usize) -> &mut [u64] {
        let start = slot * self.words;
        self.bits
            .get_mut(start..start + self.words)
            .unwrap_or_default()
    }

    pub fn reset(&mut self, slot: usize) {
        self.row(slot).fill(u64::MAX);
    }

    pub fn copy(&mut self, from: usize, to: usize) {
        let (from, to) = (from * self.words, to * self.words);
        if from + self.words <= self.bits.len() && to + self.words <= self.bits.len() {
            self.bits.copy_within(from..from + self.words, to);
        }
    }

    /// Only `$ALL_GROUPS` (`-1`) addresses every group; other negative values
    /// (e.g. `$NI_NOT_FOUND`) and out-of-range indices are a no-op.
    pub fn set(&mut self, slot: usize, group: i32, allowed: bool) {
        if group == kontra_vm::event::ALL_GROUPS {
            self.row(slot).fill(if allowed { u64::MAX } else { 0 });
            return;
        }
        let Ok(g) = usize::try_from(group) else {
            return;
        };
        if g >= self.groups {
            return;
        }
        if let Some(word) = self.row(slot).get_mut(g / 64) {
            let bit = 1u64 << (g % 64);
            if allowed {
                *word |= bit;
            } else {
                *word &= !bit;
            }
        }
    }

    /// Update one contiguous range without changing padding or adjacent notes.
    pub fn set_run(&mut self, slot: usize, first: usize, count: usize, allowed: bool) {
        let end = first.saturating_add(count).min(self.groups);
        if first >= end {
            return;
        }
        let row = self.row(slot);
        for i in first / 64..=(end - 1) / 64 {
            let Some(word) = row.get_mut(i) else { break };
            let low = first.saturating_sub(i * 64);
            let high = (end - i * 64).min(64);
            let mask = (u64::MAX << low) & (u64::MAX >> (64 - high));
            if allowed {
                *word |= mask;
            } else {
                *word &= !mask;
            }
        }
    }

    pub fn allows(&self, slot: usize, group: u32) -> bool {
        let g = group as usize;
        self.bits
            .get(slot * self.words + g / 64)
            .is_none_or(|word| word & (1 << (g % 64)) != 0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kontra_vm::event;

    #[test]
    fn runs_match_individual_writes_across_words_and_rows() {
        for first in [0, 1, 63, 64, 65, 127, 128, 130, 131] {
            for count in [0, 1, 2, 63, 64, 65, 128] {
                let mut a = GroupMasks::new(3, 130);
                let mut b = GroupMasks::new(3, 130);
                for allowed in [false, true] {
                    a.set_run(1, first, count, allowed);
                    for n in first..first + count {
                        b.set(1, n as i32, allowed);
                    }
                    assert_eq!(a.bits, b.bits);
                }
            }
        }
    }

    #[test]
    fn group_masks() {
        let mut m = GroupMasks::new(2, 100);
        assert!(m.allows(0, 99));
        m.set(0, event::ALL_GROUPS, false);
        assert!(!m.allows(0, 3));
        m.set(0, 70, true);
        assert!(m.allows(0, 70) && !m.allows(0, 69));
        m.copy(0, 1);
        assert!(m.allows(1, 70) && !m.allows(1, 3));
        m.reset(1);
        assert!(m.allows(1, 3));
    }
}
