//! `set_zone_par`: a script moves a zone to another group, key or velocity
//! range. KSP manual: in `on init` at once (answers -1); elsewhere an async
//! id, the edits of a callback applied together after it, then `on
//! async_complete`. The host applies them to a copy of the plan off the
//! audio thread; [`Engine::swap_plan`] puts it in between blocks.

use std::sync::{Arc, LazyLock};

use kontra_ir::ZonePar;
use kontra_stream::{
    BlobKey, Encoding, LoadRequest, MemSource, Sample, SampleFmt, Store, StoreConfig,
};

use crate::queue::Exit;
use kontra_vm::Text;

use crate::{Engine, Plan};

static EMPTY_SAMPLE: LazyLock<Option<Arc<Sample>>> = LazyLock::new(|| {
    let fmt = SampleFmt {
        encoding: Encoding::F32,
        channels: 1,
    };
    let mut store = Store::new(StoreConfig::DEFAULT).ok()?;
    let req = LoadRequest {
        key: BlobKey {
            file: "<purged>".into(),
            offset: 0,
            fmt,
        },
        source: Arc::new(MemSource::new(fmt, vec![0u8; 4])),
        frames: 1,
        pin: std::iter::once(0..1).collect(),
    };
    store
        .load_many_now(vec![req])
        .into_iter()
        .next()
        .and_then(Result::ok)
});

pub(crate) fn init_empty_sample() {
    let _ = LazyLock::force(&EMPTY_SAMPLE);
}

/// Replaces every zone sample in `group` with the shared empty sentinel (off audio thread),
/// dropping all resident head buffers for that group. Returns the number of zones evicted.
pub fn evict_group_from_plan(plan: &mut Plan, group: u32) -> usize {
    let Some(empty) = EMPTY_SAMPLE.as_ref().map(Arc::clone) else {
        return 0;
    };
    let mut n = 0usize;
    for z in &mut plan.zones {
        if z.group == group && !Arc::ptr_eq(&z.region.sample, &empty) {
            z.region.sample = Arc::clone(&empty);
            n += 1;
        }
    }
    n
}

/// Edits waiting for the host, at most (Conflux sets 297 per selection).
pub(crate) const ZONE_EDITS: usize = 1024;

/// What a waiting zone edit does.
// The path is copied inline: the audio thread queues it and may not allocate.
#[expect(
    clippy::large_enum_variant,
    reason = "queued on the audio thread: no Box"
)]
#[derive(Clone, Copy, Debug)]
pub enum Edit {
    /// `set_zone_par`.
    Par(ZonePar, i32),
    /// `set_sample` on a user zone: the file to load.
    Sample(Text),
    /// `set_loop_par` on a user zone: loop index, parameter, value.
    Loop(i32, i32, i32),
}

/// One `set_zone_par`, `set_sample` or `set_loop_par` waiting for the host.
#[derive(Clone, Copy, Debug)]
pub struct ZoneEdit {
    pub zone: u32,
    pub what: Edit,
    pub script: u8,
    pub id: i32,
}

impl ZoneEdit {
    /// Applies the edit to `plan`; whether it took. A sample's file is read
    /// here (its header), so call it off the audio thread. The user zone's
    /// playing zone is built after, by `kontra_prepare::user_zones`.
    pub fn apply(&self, plan: &mut Plan) -> bool {
        match self.what {
            Edit::Par(par, value) => plan.edit_zone(self.zone, par, value),
            Edit::Loop(index, par, value) => plan.set_user_loop(self.zone, index, par, value),
            Edit::Sample(path) => describe(path.as_str())
                .is_some_and(|s| plan.set_user_sample(self.zone, Arc::new(s))),
        }
    }
}

/// The sample file `path` names, from its header.
pub(crate) fn describe(path: &str) -> Option<crate::ir::Sample> {
    kontra_stream::describe(std::path::Path::new(path)).ok()
}

/// A `purge_group(group, 1)` of a group nothing of is loaded, waiting for the
/// host to load it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Unpurge {
    pub group: u32,
    /// The script and async id waiting on the load; none for one asked for
    /// while the engine was built (a snapshot picking its sounds).
    pub waiter: Option<(u8, i32)>,
}

/// A `purge_group(group, 0)` asking the host to evict the group's sample head
/// buffers off the audio thread so resident memory is released.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Purge {
    pub group: u32,
    pub waiter: Option<(u8, i32)>,
}

impl Engine {
    fn is_group_evicted(&self, group: u32) -> bool {
        self.group_evicted
            .get(group as usize)
            .copied()
            .unwrap_or(false)
    }

    fn set_group_evicted(&mut self, group: u32, evicted: bool) {
        if let Some(slot) = self.group_evicted.get_mut(group as usize) {
            *slot = evicted;
        }
    }

    fn is_unpurge_queued(&self, group: u32) -> bool {
        self.unpurge_queued
            .get(group as usize)
            .copied()
            .unwrap_or(false)
    }

    fn set_unpurge_queued(&mut self, group: u32, queued: bool) {
        if let Some(slot) = self.unpurge_queued.get_mut(group as usize) {
            *slot = queued;
        }
    }

    fn is_group_dormant(&self, group: u32) -> bool {
        self.plan.dormant.iter().any(|d| d.group == group) || self.is_group_evicted(group)
    }

    /// Un-purges `group`: at once when it is loaded (KSP `purge_group`);
    /// when it is dormant ([`Plan::dormant`]) or evicted, the host loads it and the
    /// async id completes then, so the first note after it plays the group.
    pub(crate) fn unpurge(&mut self, group: u32) -> i32 {
        let dormant = self.is_group_dormant(group);
        if !dormant || self.building {
            if let Some(g) = self.groups.get_mut(group as usize) {
                g.purged = false;
            }
            if self.building {
                self.purges
                    .retain(|p| p.group != group || p.waiter.is_some());
            }
            // Built from `on init` or a restore (a snapshot picks its
            // sounds there): nothing of a dormant group is loaded yet, so
            // the host still loads it, once; no script waits on that.
            let asked = self.is_unpurge_queued(group);
            if dormant
                && !asked
                && (self.building || self.unpurges.len() < self.unpurges.capacity())
            {
                self.unpurges.push(Unpurge {
                    group,
                    waiter: None,
                });
                self.set_unpurge_queued(group, true);
            }
            return self.start_async(Exit::Done);
        }
        if self.unpurges.len() >= self.unpurges.capacity() {
            return self.start_async(Exit::Failed);
        }
        let id = self.next_async_id();
        let waiter = Some((self.running.slot, id));
        self.unpurges.push(Unpurge { group, waiter });
        self.set_unpurge_queued(group, true);
        id
    }

    /// Un-purges every group (`purge_group($ALL_GROUPS, 1)`), using the pre-allocated
    /// `unpurges` queue with zero audio-thread allocations and one async id for the batch.
    pub(crate) fn unpurge_all(&mut self) -> i32 {
        let mut last_queued: Option<usize> = None;
        let mut overflow = false;
        let slot = self.running.slot;
        for gi in 0..self.groups.len() {
            let Ok(group) = u32::try_from(gi) else {
                break;
            };
            let dormant = self.is_group_dormant(group);
            if !dormant || self.building {
                if let Some(g) = self.groups.get_mut(gi) {
                    g.purged = false;
                }
                if self.building {
                    self.purges
                        .retain(|p| p.group != group || p.waiter.is_some());
                }
                let asked = self.is_unpurge_queued(group);
                if dormant
                    && !asked
                    && (self.building || self.unpurges.len() < self.unpurges.capacity())
                {
                    self.unpurges.push(Unpurge {
                        group,
                        waiter: None,
                    });
                    self.set_unpurge_queued(group, true);
                }
                continue;
            }
            if self.is_unpurge_queued(group) {
                continue;
            }
            if self.unpurges.len() < self.unpurges.capacity() {
                self.unpurges.push(Unpurge {
                    group,
                    waiter: Some((slot, 0)),
                });
                self.set_unpurge_queued(group, true);
                last_queued = Some(self.unpurges.len() - 1);
            } else {
                overflow = true;
            }
        }
        if let Some(idx) = last_queued {
            let id = self.next_async_id();
            if let Some(entry) = self.unpurges.get_mut(idx) {
                entry.waiter = Some((slot, id));
            }
            return id;
        }
        self.start_async(if overflow { Exit::Failed } else { Exit::Done })
    }

    /// Purges `group` (KSP `purge_group(g, 0)`): stops active voices of `group`,
    /// evicts sample head buffers immediately on `on init`, or queues an off-thread
    /// [`Purge`] eviction on the audio thread (zero audio-thread alloc or drop).
    pub(crate) fn purge(&mut self, group: u32) -> i32 {
        if let Some(g) = self.groups.get_mut(group as usize) {
            g.purged = true;
        }
        let fade = self.fade_frames();
        let live_end = self.live_end.min(self.voices.len());
        for i in 0..live_end {
            let in_group = self.voices.get(i).is_some_and(|s| {
                s.voice.is_active()
                    && self
                        .plan
                        .zones
                        .get(s.zone)
                        .is_some_and(|z| z.group == group)
            });
            if in_group {
                self.steal(i, fade);
            }
        }
        self.unpurges
            .retain(|u| u.group != group || u.waiter.is_some());
        if !self.unpurges.iter().any(|u| u.group == group) {
            self.set_unpurge_queued(group, false);
        }
        if self.building {
            // Scripts that select a kit in `on persistence_changed` commonly
            // purge every group and then unpurge the selected ones. A resident
            // group has no dormant source to reload from, so keep its zones in
            // the plan during the build when this callback purges it; unpurging
            // it in the same build simply clears the flag again. Originally
            // purged groups still record the eviction so the host wakes them.
            let in_dormant = self.plan.dormant.iter().any(|d| d.group == group);
            let selecting = self
                .running
                .context
                .is_some_and(|c| c.kind() == crate::script::Kind::PersistenceChanged);
            if !(selecting && !in_dormant && !self.is_group_evicted(group)) {
                evict_group_from_plan(Arc::make_mut(&mut self.plan), group);
                self.set_group_evicted(group, true);
            }
            return self.start_async(Exit::Done);
        }
        if self.is_group_evicted(group) {
            return self.start_async(Exit::Done);
        }
        if self.purges.len() >= self.purges.capacity() {
            return self.start_async(Exit::Failed);
        }
        let id = self.next_async_id();
        self.purges.push(Purge {
            group,
            waiter: Some((self.running.slot, id)),
        });
        id
    }

    /// Purges every group (`purge_group($ALL_GROUPS, 0)`), stealing active voices
    /// once and batching runtime evictions under a single async id.
    pub(crate) fn purge_all(&mut self) -> i32 {
        for g in &mut self.groups {
            g.purged = true;
        }
        let fade = self.fade_frames();
        let live_end = self.live_end.min(self.voices.len());
        for i in 0..live_end {
            if self.voices.get(i).is_some_and(|s| s.voice.is_active()) {
                self.steal(i, fade);
            }
        }
        self.unpurges.retain(|u| u.waiter.is_some());
        self.unpurge_queued.fill(false);
        for u in &self.unpurges {
            if let Some(slot) = self.unpurge_queued.get_mut(u.group as usize) {
                *slot = true;
            }
        }
        if self.building {
            let selecting = self
                .running
                .context
                .is_some_and(|c| c.kind() == crate::script::Kind::PersistenceChanged);
            for gi in 0..self.groups.len() {
                let Ok(group) = u32::try_from(gi) else {
                    break;
                };
                let in_dormant = self.plan.dormant.iter().any(|d| d.group == group);
                if !(selecting && !in_dormant && !self.is_group_evicted(group)) {
                    evict_group_from_plan(Arc::make_mut(&mut self.plan), group);
                    self.set_group_evicted(group, true);
                }
            }
            return self.start_async(Exit::Done);
        }
        let slot = self.running.slot;
        let mut last_queued: Option<usize> = None;
        let mut overflow = false;
        for gi in 0..self.groups.len() {
            let Ok(group) = u32::try_from(gi) else {
                break;
            };
            if self.is_group_evicted(group) || self.purges.iter().any(|p| p.group == group) {
                continue;
            }
            if self.purges.len() < self.purges.capacity() {
                self.purges.push(Purge {
                    group,
                    waiter: Some((slot, 0)),
                });
                last_queued = Some(self.purges.len() - 1);
            } else {
                overflow = true;
            }
        }
        if let Some(idx) = last_queued {
            let id = self.next_async_id();
            if let Some(entry) = self.purges.get_mut(idx) {
                entry.waiter = Some((slot, id));
            }
            return id;
        }
        self.start_async(if overflow { Exit::Failed } else { Exit::Done })
    }

    /// Returns whether any voice belonging to `group` is still active or fading.
    fn has_active_group_voices(&self, group: u32) -> bool {
        self.voices.iter().take(self.live_end).any(|s| {
            s.voice.is_active()
                && self
                    .plan
                    .zones
                    .get(s.zone)
                    .is_some_and(|z| z.group == group)
        })
    }

    /// Hands each waiting [`Purge`] to `f` between audio blocks (zero allocation).
    /// Defers draining while any voice in `p.group` is still active/fading so the
    /// 10 ms purge fade finishes click-free before `complete_purge` swaps the plan.
    pub fn drain_purges(&mut self, mut f: impl FnMut(Purge) -> bool) {
        let mut waiting = std::mem::take(&mut self.purges);
        waiting.retain(|&p| {
            if self.has_active_group_voices(p.group) {
                return true;
            }
            if f(p) {
                return false;
            }
            if let Some((script, id)) = p.waiter
                && id > 0
            {
                self.queue_async(script, id, Exit::Failed);
            }
            false
        });
        self.purges = waiting;
    }

    /// Installs `plan` (evicted off the audio thread via [`evict_group_from_plan`])
    /// leaving the previous plan in `plan` so its `Arc<Sample>` head buffers drop off
    /// the audio thread, and completes `p`'s async wait.
    pub fn complete_purge(&mut self, plan: &mut Arc<Plan>, p: Purge, took: bool) {
        if took && plan.zones.len() == self.plan.zones.len() {
            // Kill any voice still holding an evicted sample BEFORE swapping `self.plan`
            // so `self.plan` keeps strong_count >= 2 while voices release their refs.
            for slot in &mut self.voices {
                if slot.voice.is_active()
                    && self
                        .plan
                        .zones
                        .get(slot.zone)
                        .is_some_and(|z| z.group == p.group)
                {
                    slot.voice.kill();
                }
            }
            std::mem::swap(&mut self.plan, plan);
            self.group_slots.invalidate();
            self.set_group_evicted(p.group, true);
            if let Some(g) = self.groups.get_mut(p.group as usize) {
                g.purged = true;
            }
        }
        if let Some((script, id)) = p.waiter
            && id > 0
        {
            self.queue_async(script, id, Exit::from(took));
        }
    }

    /// Hands each waiting un-purge to `f`; any item `f` cannot take yet
    /// (for example because the RT->host ring is temporarily full during a
    /// large `purge_group($ALL_GROUPS, 1)` burst) stays queued and is offered
    /// again on the next block so script waiters complete instead of failing.
    /// Audio thread, between blocks.
    pub fn drain_unpurges(&mut self, mut f: impl FnMut(Unpurge) -> bool) {
        let mut waiting = std::mem::take(&mut self.unpurges);
        waiting.retain(|&u| !f(u));
        self.unpurge_queued.fill(false);
        for u in &waiting {
            if let Some(slot) = self.unpurge_queued.get_mut(u.group as usize) {
                *slot = true;
            }
        }
        self.unpurges = waiting;
    }

    /// The host loaded `group` (or could not): it plays from the next note
    /// and the script's async completes. A load no script waited on leaves
    /// the purge flag as the script last set it.
    pub fn unpurged(&mut self, u: Unpurge, took: bool) {
        if took {
            self.set_group_evicted(u.group, false);
        }
        let Some((script, id)) = u.waiter else {
            return;
        };
        if took && let Some(g) = self.groups.get_mut(u.group as usize) {
            g.purged = false;
        }
        if id > 0 {
            self.queue_async(script, id, Exit::from(took));
        }
    }

    pub(crate) fn set_zone_par(&mut self, zone: u32, par: ZonePar, value: i32) -> i32 {
        // Read-only zone parameters: writes to sample start mod range, sample
        // rate, editor selection, and BPM leave the zone unchanged and return -1.
        let writable = !matches!(
            par,
            ZonePar::StartRange | ZonePar::SampleRate | ZonePar::Selected | ZonePar::Bpm
        );
        if self.building {
            // The engine under construction (`on init`, its first
            // `persistence_changed`) runs on the control thread, before it
            // plays: the edit lands at once. A zone the instrument lacks is
            // the script's no-op, not a gap. Every other run queues, a
            // recall's too (it runs on the audio thread).
            if writable && Arc::make_mut(&mut self.plan).edit_zone(zone, par, value) {
                self.zones_edited = true;
                self.group_slots.invalidate();
            }
            return -1;
        }
        if !writable {
            return self.start_async(Exit::Done);
        }
        self.queue_zone_edit(zone, Edit::Par(par, value))
    }

    /// Queues `what` for the host: its async id. Every carried edit queues,
    /// unchanged ones too: the plan here lags the edits awaiting a swap, so
    /// comparing with it could drop the later of two edits that undo each
    /// other.
    pub(crate) fn queue_zone_edit(&mut self, zone: u32, what: Edit) -> i32 {
        let script = self.running.slot;
        if self.zone_edits.len() >= ZONE_EDITS {
            self.refuse_zone_edit(script);
            return self.start_async(Exit::Failed);
        }
        let id = self.next_async_id();
        self.zone_edits.push(ZoneEdit {
            zone,
            what,
            script,
            id,
        });
        id
    }

    /// Hands each queued edit to `f`; one it cannot take fails its async.
    /// Audio thread, between blocks.
    pub fn drain_zone_edits(&mut self, mut f: impl FnMut(ZoneEdit) -> bool) {
        let mut n = 0;
        while let Some(&e) = self.zone_edits.get(n) {
            if !f(e) {
                self.refuse_zone_edit(e.script);
                self.queue_async(e.script, e.id, Exit::Failed);
            }
            n += 1;
        }
        self.zone_edits.clear();
    }

    /// Swaps `plan` in (leaving the old one in `plan`) and completes `edits`'s async ids.
    /// Supports zone edits, additions, and deletions; never allocates or calls `Arc::make_mut`.
    pub fn swap_plan(&mut self, plan: &mut Arc<Plan>, edits: &[(ZoneEdit, bool)]) {
        self.apply_plan_swap(plan, None, edits);
    }

    /// Atomically swaps `plan` and an off-thread `zone_index`, returning the old `Arc`s in place.
    pub fn swap_plan_with_index(
        &mut self,
        plan: &mut Arc<Plan>,
        zone_index: &mut Arc<crate::plan::ZoneIndex>,
        edits: &[(ZoneEdit, bool)],
    ) {
        self.apply_plan_swap(plan, Some(zone_index), edits);
    }

    fn apply_plan_swap(
        &mut self,
        plan: &mut Arc<Plan>,
        zone_index: Option<&mut Arc<crate::plan::ZoneIndex>>,
        edits: &[(ZoneEdit, bool)],
    ) {
        let fade = self.fade_frames();
        let place = |p: &Plan, z: usize| {
            p.zones
                .get(z)
                .map(|z| (z.group, Arc::as_ptr(&z.region.sample)))
        };
        for i in 0..self.voices.len() {
            if self.voices.get(i).is_some_and(|s| {
                s.voice.is_active() && place(&self.plan, s.zone) != place(plan, s.zone)
            }) {
                self.steal(i, fade);
            }
        }
        std::mem::swap(&mut self.plan, plan);
        self.group_slots.invalidate();
        if let Some(next_index) = zone_index {
            std::mem::swap(&mut self.zone_index, next_index);
        } else if let Some(index) = Arc::get_mut(&mut self.zone_index) {
            index.refresh_rt(&self.plan.zones);
        }
        self.release_zones = self
            .plan
            .zones
            .iter()
            .any(|z| z.trigger == crate::Trigger::Release);
        for &(e, took) in edits {
            self.queue_async(e.script, e.id, Exit::from(took));
        }
    }

    /// Indexes the zones again after edits landed at once, while the
    /// engine was built or recalled: notes start from the zones as the
    /// scripts left them (Conflux snapshots move a bank zone into the
    /// playing group in `on init`; read from the index built before it, no
    /// voice started). Not real-time.
    pub(crate) fn zones_moved(&mut self) {
        if std::mem::take(&mut self.zones_edited) {
            self.zone_index = Arc::new(crate::plan::ZoneIndex::new(&self.plan.zones));
            self.release_zones =
                (self.plan.zones.iter()).any(|z| z.trigger == crate::Trigger::Release);
        }
    }

    /// The plan the engine plays: the host's, with any `on init` zone edits.
    #[must_use]
    pub fn plan(&self) -> &Arc<Plan> {
        &self.plan
    }

    /// Per script slot, the zone edits refused because the queue was full.
    #[must_use]
    pub fn zone_edits_refused(&self) -> &[u32] {
        &self.zone_refused
    }

    /// A full queue fails the edit's async and counts it, with the refused
    /// events and per script ([`Self::zone_edits_refused`]).
    fn refuse_zone_edit(&mut self, script: u8) {
        self.stats.events_refused += 1;
        if let Some(n) = self.zone_refused.get_mut(usize::from(script)) {
            *n = n.saturating_add(1);
        }
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use std::sync::Arc;

    use kontra_stream::{BlobKey, Encoding, MemSource, SampleFmt, Store, StoreConfig};
    use kontra_voice::Region;

    use crate::{Engine, Event, HostNote, Plan, SampleTime, Timed, Zone};

    fn make_zone(store: &mut Store, tag: &str, key: u8) -> Zone {
        let fmt = SampleFmt {
            encoding: Encoding::F32,
            channels: 1,
        };
        let pcm: Vec<u8> = (0..4096).flat_map(|_| 0.5f32.to_le_bytes()).collect();
        let blob = BlobKey {
            file: tag.into(),
            offset: 0,
            fmt,
        };
        let sample = store
            .load(
                &blob,
                Arc::new(MemSource::new(fmt, pcm)),
                4096,
                std::slice::from_ref(&(0..4096)),
            )
            .expect("loaded");
        let region = Region {
            sample,
            start: 0,
            end: 4096,
            loops: None,
            mix: None,
            table: None,
            reverse: false,
        };
        let mut zone = Zone::new(region, key, 48_000);
        zone.keys = key..=key;
        zone
    }

    fn note_on(key: u8) -> Timed<Event> {
        Timed {
            at: SampleTime(0),
            body: Event::NoteOn {
                note: HostNote {
                    port: 0,
                    channel: 0,
                    key,
                    id: -1,
                    clap: true,
                },
                velocity: 1.0,
                tune: 0.0,
            },
        }
    }

    #[test]
    fn swap_plan_allows_zone_deletion_and_keeps_zone_index_listed() {
        let mut store = Store::new(StoreConfig::DEFAULT).expect("store");
        let z0 = make_zone(&mut store, "del-z0", 60);
        let z1 = make_zone(&mut store, "del-z1", 62);
        let plan = Arc::new(Plan::new(vec![z0.clone(), z1], 16));
        let mut engine = Engine::new(plan, store.client(), 48_000);
        let mut out = vec![[0.0; 2]; 128];

        // Trigger voice on zone 1 (key 62), then delete zone 1 via swap_plan.
        engine.process(&mut out, &[note_on(62)]);
        assert_eq!(engine.active_voices(), 1);

        let mut shrunk = Arc::new(Plan::new(vec![z0], 16));
        engine.swap_plan(&mut shrunk, &[]);
        assert_eq!(engine.plan().zones.len(), 1);
        assert!(
            engine.zone_index.is_listed(),
            "zone deletion must preserve listed == true"
        );
        // Active voice on deleted zone fades out cleanly without panicking.
        for _ in 0..8 {
            engine.process(&mut out, &[]);
        }
        // Key 62 no longer starts a voice; key 60 still matches via O(1) listed lookup.
        engine.process(&mut out, &[note_on(62)]);
        assert_eq!(engine.active_voices(), 0);
        engine.process(&mut out, &[note_on(60)]);
        assert_eq!(engine.active_voices(), 1);
    }

    #[test]
    fn swap_plan_with_index_swaps_atomically_without_dropping_old_index() {
        let mut store = Store::new(StoreConfig::DEFAULT).expect("store");
        let z0 = make_zone(&mut store, "swi-z0", 60);
        let z1 = make_zone(&mut store, "swi-z1", 64);
        let plan0 = Arc::new(Plan::new(vec![z0.clone()], 16));
        let mut engine = Engine::new(plan0, store.client(), 48_000);
        let old_idx_ptr = Arc::as_ptr(&engine.zone_index);

        let mut plan1 = Arc::new(Plan::new(vec![z0, z1], 16));
        let mut idx1 = Arc::new(crate::plan::ZoneIndex::new(&plan1.zones));
        let new_idx_ptr = Arc::as_ptr(&idx1);
        engine.swap_plan_with_index(&mut plan1, &mut idx1, &[]);

        // Engine now holds the pre-built index; caller received the old Arc<ZoneIndex> for off-thread drop.
        assert_eq!(Arc::as_ptr(&engine.zone_index), new_idx_ptr);
        assert_eq!(Arc::as_ptr(&idx1), old_idx_ptr);
        assert!(engine.zone_index.is_listed());
        let mut out = vec![[0.0; 2]; 64];
        engine.process(&mut out, &[note_on(64)]);
        assert_eq!(engine.active_voices(), 1);
    }
}
