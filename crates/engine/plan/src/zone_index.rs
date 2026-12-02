//! Which zones a key can start, without reading every cold [`Zone`] record,
//! plus per-release-group key bitmasks for O(1) audio-thread lookup.
//!
//! Uses 8-byte [`ZoneMatch`] records (8 zones per 64-byte cache line) so key,
//! velocity, and trigger filtering stays inside L1/L2 cache before touching
//! cold playback state.

use crate::soa::ZoneMatch;
use crate::{Trigger, Zone};

/// Most (key, zone) pairs a per-key list may hold before the index falls
/// back to scanning the packed [`ZoneMatch`] table (a 32 MB list).
const MAX_LISTED: usize = 8 << 20;

/// Each zone's hot 8-byte match record, per-key zone lists, and per-release-group
/// key bitmasks.
#[derive(Clone)]
pub struct ZoneIndex {
    matches: Vec<ZoneMatch>,
    /// Zone numbers for key `k`: `flat[starts[k]..starts[k + 1]]`, ascending.
    flat: Vec<u32>,
    starts: [u32; 129],
    listed: bool,
    /// Whether any zone starts by how many keys are held (first or legato).
    held: bool,
    /// Bitmask of keys (`0..=127`) belonging to each `release_group` id.
    release_group_keys: Vec<u128>,
}

impl ZoneIndex {
    /// Not real-time.
    #[must_use]
    pub fn new(zones: &[Zone]) -> Self {
        let matches: Vec<ZoneMatch> = zones.iter().map(ZoneMatch::from_zone).collect();
        let mut starts = [0u32; 129];
        let mut total = 0usize;
        for m in &matches {
            for key in m.key_lo..=m.key_hi.min(127) {
                if let Some(n) = starts.get_mut(usize::from(key) + 1) {
                    *n += 1;
                    total += 1;
                }
            }
        }
        let listed = total <= MAX_LISTED;
        let mut flat = Vec::new();
        if listed {
            let mut run = 0;
            for n in &mut starts {
                run += *n;
                *n = run;
            }
            flat = vec![0u32; total];
            let mut fill = starts;
            for (zone, m) in matches.iter().enumerate() {
                for key in m.key_lo..=m.key_hi.min(127) {
                    if let Some(at) = fill.get_mut(usize::from(key)) {
                        if let Some(slot) = flat.get_mut(*at as usize) {
                            *slot = zone as u32;
                        }
                        *at += 1;
                    }
                }
            }
        }
        let mut release_group_keys = Vec::new();
        rebuild_release_groups(zones, &mut release_group_keys);
        Self {
            held: uses_held(zones),
            matches,
            flat,
            starts,
            listed,
            release_group_keys,
        }
    }

    /// Takes the match metadata `zones` now have, in place (no allocation when
    /// no new release groups appear); the per-key lists are then stale, so keys
    /// scan the packed [`ZoneMatch`] slice.
    pub fn refresh(&mut self, zones: &[Zone]) {
        for (entry, zone) in self.matches.iter_mut().zip(zones) {
            *entry = ZoneMatch::from_zone(zone);
        }
        self.listed = false;
        self.held = uses_held(zones);
        self.release_group_keys.fill(0);
        for z in zones {
            let Some(rg) = z.release_group() else {
                continue;
            };
            if let Some(mask) = self.release_group_keys.get_mut(rg as usize) {
                *mask |= key_mask(*z.keys.start(), *z.keys.end());
            }
        }
    }

    /// Whether a note's start needs the count of keys held.
    #[must_use]
    pub fn uses_held(&self) -> bool {
        self.held
    }

    /// Whether any zone in the plan belongs to a shared release group.
    #[inline]
    #[must_use]
    pub fn has_release_groups(&self) -> bool {
        !self.release_group_keys.is_empty()
    }

    /// Whether `key` (`0..=127`) belongs to release group `rg`.
    #[inline]
    #[must_use]
    pub fn key_in_release_group(&self, rg: u32, key: u8) -> bool {
        key < 128
            && self
                .release_group_keys
                .get(rg as usize)
                .is_some_and(|&m| (m & (1u128 << key)) != 0)
    }

    /// Whether any key bit set in `keys` belongs to release group `rg`.
    #[inline]
    #[must_use]
    pub fn any_key_in_release_group(&self, rg: u32, keys: u128) -> bool {
        keys != 0
            && self
                .release_group_keys
                .get(rg as usize)
                .is_some_and(|&m| (m & keys) != 0)
    }

    /// Zone numbers that may start on `key`, ascending, when listed.
    #[must_use]
    pub fn listed(&self, key: u8) -> Option<&[u32]> {
        if !self.listed {
            return None;
        }
        let k = usize::from(key);
        self.flat
            .get(*self.starts.get(k)? as usize..*self.starts.get(k + 1)? as usize)
    }

    /// Fast 8-byte SoA pre-filter on key, velocity, and trigger before reading
    /// the cold [`Zone`] record.
    #[must_use]
    pub fn pre_matches(
        &self,
        index: usize,
        key: u8,
        velocity: u8,
        accept: &impl Fn(Trigger) -> bool,
    ) -> bool {
        self.matches
            .get(index)
            .is_none_or(|m| m.matches(key, velocity, accept))
    }
}

fn key_mask(lo: u8, hi: u8) -> u128 {
    let hi = hi.min(127);
    if lo > hi {
        return 0;
    }
    let width = u32::from(hi - lo) + 1;
    let bits = if width >= 128 {
        u128::MAX
    } else {
        (1u128 << width) - 1
    };
    bits << lo
}

fn rebuild_release_groups(zones: &[Zone], out: &mut Vec<u128>) {
    let max_rg = zones.iter().filter_map(|z| z.release_group()).max();
    let Some(max_rg) = max_rg else {
        return;
    };
    out.resize(max_rg as usize + 1, 0);
    for z in zones {
        if let Some(rg) = z.release_group()
            && let Some(mask) = out.get_mut(rg as usize)
        {
            *mask |= key_mask(*z.keys.start(), *z.keys.end());
        }
    }
}

fn uses_held(zones: &[Zone]) -> bool {
    zones
        .iter()
        .any(|z| matches!(z.trigger, Trigger::First | Trigger::Legato))
}
