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
        let mut index = Self {
            matches: Vec::new(),
            flat: Vec::new(),
            starts: [0u32; 129],
            listed: false,
            held: false,
            release_group_keys: Vec::new(),
        };
        index.refresh(zones);
        index
    }

    /// Rebuilds the zone index in place for `zones` (grown, unchanged, or shrunk),
    /// reusing existing `Vec` capacity and preserving [`Self::is_listed`] (`true`
    /// whenever the total `(key, zone)` count fits within `MAX_LISTED`).
    ///
    /// Prefer building a fresh `Arc<ZoneIndex>` off-thread and swapping it via
    /// `Engine::swap_plan_with_index` when zones grow; call [`Self::refresh_rt`]
    /// on audio-thread paths where allocations are forbidden.
    pub fn refresh(&mut self, zones: &[Zone]) {
        self.matches.clear();
        self.matches.extend(zones.iter().map(ZoneMatch::from_zone));
        let mut starts = [0u32; 129];
        let mut total = 0usize;
        for m in &self.matches {
            for key in m.key_lo..=m.key_hi.min(127) {
                if let Some(n) = starts.get_mut(usize::from(key) + 1) {
                    *n += 1;
                    total += 1;
                }
            }
        }
        self.listed = total <= MAX_LISTED;
        self.flat.clear();
        if self.listed {
            let mut run = 0;
            for n in &mut starts {
                run += *n;
                *n = run;
            }
            self.flat.resize(total, 0);
            let mut fill = starts;
            for (zone, m) in self.matches.iter().enumerate() {
                for key in m.key_lo..=m.key_hi.min(127) {
                    if let Some(at) = fill.get_mut(usize::from(key)) {
                        if let Some(slot) = self.flat.get_mut(*at as usize) {
                            *slot = zone as u32;
                        }
                        *at += 1;
                    }
                }
            }
        }
        self.starts = starts;
        self.held = uses_held(zones);
        rebuild_release_groups(zones, &mut self.release_group_keys);
    }

    /// Zero-allocation audio-thread refresh for `zones`.
    ///
    /// Rebuilds the per-key lists (`listed == true`) in place whenever the
    /// pre-allocated capacities of `matches`, `flat`, and `release_group_keys`
    /// suffice (always true for zone deletions and same-footprint edits). If
    /// `zones` grew beyond pre-allocated capacity, updates existing slots
    /// without allocating and returns `false` (falling back to table scan for
    /// overflow zones until an off-thread `ZoneIndex` is swapped in).
    pub fn refresh_rt(&mut self, zones: &[Zone]) -> bool {
        let mut starts = [0u32; 129];
        let mut total = 0usize;
        let mut max_rg: Option<usize> = None;
        for z in zones {
            let m = ZoneMatch::from_zone(z);
            for key in m.key_lo..=m.key_hi.min(127) {
                if let Some(n) = starts.get_mut(usize::from(key) + 1) {
                    *n += 1;
                    total += 1;
                }
            }
            if let Some(rg) = z.release_group() {
                let idx = rg as usize;
                max_rg = Some(max_rg.map_or(idx, |cur| cur.max(idx)));
            }
        }
        let rg_needed = max_rg.map_or(0, |m| m + 1);
        let fits_matches = zones.len() <= self.matches.capacity();
        let fits_flat = total <= MAX_LISTED && total <= self.flat.capacity();
        let fits_rg = rg_needed <= self.release_group_keys.capacity();

        if fits_matches {
            self.matches.clear();
            self.matches.extend(zones.iter().map(ZoneMatch::from_zone));
        } else {
            // Zero-alloc fallback: refresh existing entries up to capacity;
            // `pre_matches` returns `true` for indices past `self.matches.len()`.
            let keep = self.matches.capacity();
            self.matches.clear();
            self.matches
                .extend(zones.iter().take(keep).map(ZoneMatch::from_zone));
        }

        self.held = uses_held(zones);
        self.release_group_keys.clear();
        let rg_len = rg_needed.min(self.release_group_keys.capacity());
        self.release_group_keys.resize(rg_len, 0);
        for z in zones {
            if let Some(rg) = z.release_group()
                && let Some(mask) = self.release_group_keys.get_mut(rg as usize)
            {
                *mask |= key_mask(*z.keys.start(), *z.keys.end());
            }
        }

        if fits_matches && fits_flat {
            let mut run = 0;
            for n in &mut starts {
                run += *n;
                *n = run;
            }
            self.flat.clear();
            self.flat.resize(total, 0);
            let mut fill = starts;
            for (zone, m) in self.matches.iter().enumerate() {
                for key in m.key_lo..=m.key_hi.min(127) {
                    if let Some(at) = fill.get_mut(usize::from(key)) {
                        if let Some(slot) = self.flat.get_mut(*at as usize) {
                            *slot = zone as u32;
                        }
                        *at += 1;
                    }
                }
            }
            self.starts = starts;
            self.listed = true;
            fits_rg
        } else {
            self.starts = [0u32; 129];
            self.listed = false;
            false
        }
    }

    /// Whether per-key O(1) lookup lists are active (`true` unless the total
    /// `(key, zone)` pairs exceeded `MAX_LISTED` or an RT refresh overflowed).
    #[must_use]
    pub const fn is_listed(&self) -> bool {
        self.listed
    }

    /// Number of zones indexed in `matches`.
    #[must_use]
    pub fn len(&self) -> usize {
        self.matches.len()
    }

    /// Whether no zones are indexed.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.matches.is_empty()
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
    out.clear();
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

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use std::sync::Arc;

    use kontra_stream::{BlobKey, Encoding, MemSource, SampleFmt, Store, StoreConfig};
    use kontra_voice::Region;

    use super::ZoneIndex;
    use crate::{Trigger, Zone};

    fn make_zone(group: u32, lo: u8, hi: u8) -> Zone {
        let fmt = SampleFmt {
            encoding: Encoding::F32,
            channels: 1,
        };
        let mut store = Store::new(StoreConfig::DEFAULT).expect("store");
        let key = BlobKey {
            file: format!("zi-{group}-{lo}-{hi}").into(),
            offset: 0,
            fmt,
        };
        let sample = store
            .load(
                &key,
                Arc::new(MemSource::new(fmt, vec![0u8; 16])),
                4,
                std::slice::from_ref(&(0..4)),
            )
            .expect("loaded");
        let region = Region {
            sample,
            start: 0,
            end: 4,
            loops: None,
            mix: None,
            table: None,
            reverse: false,
        };
        let mut z = Zone::new(region, lo, 48_000);
        z.keys = lo..=hi;
        z.group = group;
        z
    }

    #[test]
    fn refresh_preserves_listed_across_zone_additions_and_deletions() {
        let mut zones = vec![make_zone(0, 60, 64), make_zone(0, 62, 67)];
        let mut idx = ZoneIndex::new(&zones);
        assert!(idx.is_listed());
        assert_eq!(idx.listed(60), Some(&[0][..]));
        assert_eq!(idx.listed(63), Some(&[0, 1][..]));
        assert_eq!(idx.listed(68), Some(&[][..]));

        // Add a third zone on keys 66..=72: refresh must keep listed == true and include zone 2.
        zones.push(make_zone(1, 66, 72));
        idx.refresh(&zones);
        assert!(
            idx.is_listed(),
            "ZoneIndex::refresh must preserve listed == true after zone addition"
        );
        assert_eq!(idx.len(), 3);
        assert_eq!(idx.listed(66), Some(&[1, 2][..]));
        assert_eq!(idx.listed(70), Some(&[2][..]));
        assert!(idx.pre_matches(2, 70, 100, &|t| t == Trigger::Attack));

        // Delete zone 1 (middle): remaining zones are [60..=64, 66..=72] at indices 0 and 1.
        zones.remove(1);
        idx.refresh(&zones);
        assert!(
            idx.is_listed(),
            "ZoneIndex::refresh must preserve listed == true after zone deletion"
        );
        assert_eq!(idx.len(), 2);
        assert_eq!(idx.listed(63), Some(&[0][..]));
        assert_eq!(idx.listed(65), Some(&[][..]));
        assert_eq!(idx.listed(70), Some(&[1][..]));

        // Zero-alloc RT refresh on further deletion must stay listed without reallocating.
        let flat_ptr = idx.flat.as_ptr();
        let flat_cap = idx.flat.capacity();
        zones.pop();
        assert!(idx.refresh_rt(&zones));
        assert!(idx.is_listed());
        assert_eq!(idx.flat.as_ptr(), flat_ptr);
        assert_eq!(idx.flat.capacity(), flat_cap);
        assert_eq!(idx.listed(60), Some(&[0][..]));
        assert_eq!(idx.listed(70), Some(&[][..]));
    }
}
