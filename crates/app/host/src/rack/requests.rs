//! What the parts' scripts ask the control side to build, off the audio
//! thread: effect units, and plans with their zone edits applied.

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicU8, Ordering};

use kontra_engine::{
    Dormant, Engine, Loop, Prepared, PreparedRacks, Purge, Region, Zone, ZoneEdit, ZoneIndex,
    drain_retired, evict_group_from_plan, group_has_evicted_zones, ir,
};
#[allow(unused_imports)]
use kontra_format::io::{ReadAt, SliceReader, TransformedReader};
#[allow(unused_imports)]
use kontra_lua::{
    EffectOp, EffectTarget, KeygroupParamKind, MAX_INLINE_SLICES, OscParamKind, RuntimeChannel,
    RuntimeReply, RuntimeRequest,
};
use kontra_protocol::Ring;
use kontra_stream::{BlobKey, Files, LoadRequest, Sample, StreamClient};

use super::{Command, Plan, Rack};

#[cfg(feature = "compat")]
use kontra_format_uvi::RuntimeSample;

#[cfg(not(feature = "compat"))]
#[derive(Clone, Debug)]
struct RuntimeSample {
    sample: ir::Sample,
    loops: Vec<ir::Loop>,
}

/// Cached runtime-loaded sample and metadata for one `(file, offset)` member.
#[derive(Clone)]
pub(super) struct CachedSample {
    pub(super) sample: Arc<Sample>,
    pub(super) frames: u64,
    pub(super) rate: u32,
    pub(super) loops: Vec<ir::Loop>,
    pub(super) slices: Vec<(u64, u64)>,
}

/// Preserves pre-mute zone gains across `OscParamKind::{Mute,Bypass}` and
/// `KeygroupParamKind::{Mute,Bypass}` mutations.
#[derive(Default)]
struct ZoneMuteState {
    /// Per-zone `(saved_gain, mute_mask)`: bit 0 = osc mute, bit 1 = osc bypass,
    /// bit 2 = kg mute, bit 3 = kg bypass.
    zones: HashMap<usize, (f32, u8)>,
}

impl ZoneMuteState {
    const OSC_MUTE: u8 = 1 << 0;
    const OSC_BYPASS: u8 = 1 << 1;
    const KG_MUTE: u8 = 1 << 2;
    const KG_BYPASS: u8 = 1 << 3;

    fn clear(&mut self) {
        self.zones.clear();
    }

    fn set_gain(&mut self, zone_idx: usize, zone_gain: &mut f32, new_gain: f32) {
        if let Some((saved, _)) = self.zones.get_mut(&zone_idx) {
            *saved = new_gain;
            *zone_gain = 0.0;
        } else {
            *zone_gain = new_gain;
        }
    }

    fn set_muted(&mut self, zone_idx: usize, zone_gain: &mut f32, bit: u8, muted: bool) {
        if muted {
            let entry = self.zones.entry(zone_idx).or_insert((*zone_gain, 0));
            entry.1 |= bit;
            *zone_gain = 0.0;
        } else if let Some((saved, mask)) = self.zones.get_mut(&zone_idx) {
            *mask &= !bit;
            if *mask == 0 {
                let restored = *saved;
                self.zones.remove(&zone_idx);
                *zone_gain = restored;
            }
        }
    }
}

/// Control-thread runtime swap state for one rack part's UVI Lua scripts.
#[derive(Default)]
pub(super) struct PartLuaRuntime {
    channels: Vec<(Arc<RuntimeChannel>, String)>,
    #[cfg(feature = "compat")]
    library: Option<kontra_format_uvi::RuntimeLibrary>,
    sample_cache: HashMap<(PathBuf, u64), CachedSample>,
    slot_sample: HashMap<(u32, u16), (PathBuf, u64)>,
    mapping_samples: HashMap<(u32, u16), Vec<(PathBuf, u64)>>,
    woken_dormant: HashMap<u32, Dormant>,
    zone_mutes: ZoneMuteState,
    pending_replies: Vec<(usize, RuntimeReply)>,
    midi_flags: Option<Arc<AtomicU8>>,
}

impl PartLuaRuntime {
    pub(super) fn reset(&mut self) {
        self.channels.iter().for_each(|(ch, _)| ch.disconnect());
        self.channels.clear();
        #[cfg(feature = "compat")]
        {
            self.library = None;
        }
        self.sample_cache.clear();
        self.slot_sample.clear();
        self.mapping_samples.clear();
        self.woken_dormant.clear();
        self.zone_mutes.clear();
        self.pending_replies.clear();
        if let Some(flags) = &self.midi_flags {
            flags.store(0, Ordering::Release);
        }
    }

    pub(super) fn refresh_midi_flags(&self) {
        let Some(flags) = &self.midi_flags else {
            return;
        };
        if self.channels.is_empty() {
            flags.store(0, Ordering::Release);
            return;
        }
        let mut combined = 0u8;
        for (ch, _) in &self.channels {
            combined |= ch.midi_flags().encode_active();
        }
        flags.store(combined, Ordering::Release);
    }

    pub(super) fn attach(
        &mut self,
        channels: Vec<(Arc<RuntimeChannel>, String)>,
        slot_samples: HashMap<(u32, u16), (PathBuf, u64)>,
        midi_flags: Arc<AtomicU8>,
    ) {
        self.reset();
        self.slot_sample = slot_samples;
        self.restore_channels(channels, midi_flags);
    }

    pub(super) fn channels(&self) -> &[(Arc<RuntimeChannel>, String)] {
        &self.channels
    }

    pub(super) fn restore_channels(
        &mut self,
        channels: Vec<(Arc<RuntimeChannel>, String)>,
        midi_flags: Arc<AtomicU8>,
    ) {
        for (ch, _) in &self.channels {
            ch.disconnect();
        }
        self.pending_replies.clear();
        self.channels = channels;
        for (ch, _) in &self.channels {
            ch.connect();
        }
        self.route_midi_flags(midi_flags);
    }

    fn route_midi_flags(&mut self, midi_flags: Arc<AtomicU8>) {
        self.midi_flags = Some(Arc::clone(&midi_flags));
        if let [(ch, _)] = self.channels.as_slice() {
            ch.attach_midi_flags_sink(midi_flags);
        } else {
            for (ch, _) in &self.channels {
                ch.detach_midi_flags_sink();
            }
        }
        self.refresh_midi_flags();
    }

    // The loader stores only successful Luau channels, in executable order.
    // Empty slots and bytecode programs have no entry in this dense list.
    fn channel_index(plan: &Plan, slot: usize) -> usize {
        plan.scripts
            .iter()
            .take(slot)
            .filter(|s| s.is_foreign())
            .count()
    }

    pub(super) fn slot_channel(
        &self,
        plan: &Plan,
        slot: usize,
    ) -> Option<&(Arc<RuntimeChannel>, String)> {
        if !plan.scripts.get(slot)?.is_foreign() {
            return None;
        }
        self.channels.get(Self::channel_index(plan, slot))
    }

    pub(super) fn update_slot_channel(
        &mut self,
        previous: &Plan,
        slot: usize,
        next: Option<(Arc<RuntimeChannel>, String)>,
        midi_flags: Arc<AtomicU8>,
    ) {
        let idx = Self::channel_index(previous, slot);
        let remove = self.slot_channel(previous, slot).is_some();
        let insert = next.is_some();
        if !remove && !insert {
            return;
        }
        // Undelivered replies belong to their original machine, even when a
        // neighboring language change shifts their channel index.
        self.pending_replies.retain_mut(|(at, _)| {
            if remove && *at == idx {
                return false;
            }
            if *at >= idx {
                *at = *at + usize::from(insert) - usize::from(remove);
            }
            true
        });
        if remove {
            self.channels.remove(idx).0.disconnect();
        }
        if let Some((channel, dir)) = next {
            channel.connect();
            self.channels.insert(idx, (channel, dir));
        }
        self.route_midi_flags(midi_flags);
    }

    fn script_dir(&self, rt_idx: usize) -> &str {
        self.channels
            .get(rt_idx)
            .map_or("", |(_, dir)| dir.as_str())
    }
}

/// A part's plan with its scripts' zone edits applied, each with whether it
/// took. It comes back from the audio side holding the plan (and zone index)
/// it replaced so every `Arc` drops off the audio thread.
pub struct ZoneSwap {
    pub plan: Arc<Plan>,
    /// Off-thread pre-built zone lookup index for [`Engine::swap_plan_with_index`];
    /// `None` for in-place purge evictions that keep identical zone layouts.
    pub zone_index: Option<Arc<ZoneIndex>>,
    pub edits: Box<[(ZoneEdit, bool)]>,
    /// Optional off-thread pre-built rack/chain replacements swapped in
    /// atomically alongside `plan`.
    pub racks: Option<PreparedRacks>,
    /// Whether `racks` only add a slot: none there was is edited.
    pub grown: bool,
    /// Optional runtime `purge_group(g, 0)` completion to finalize via
    /// [`Engine::complete_purge`].
    pub purge: Option<(Purge, bool)>,
}

/// One or more purged groups whose heads were read in a batch.
pub struct Woken {
    pub part: usize,
    pub generation: u64,
    pub unpurges: Vec<kontra_engine::Unpurge>,
}

/// The zone-edit channels between the rack and its audio side.
pub struct ZoneRings {
    /// Zone edits the parts' scripts made: (part, its load, edit).
    pub edits: Ring<(usize, u64, ZoneEdit)>,
    /// Runtime `purge_group(g, 0)` requests waiting for off-thread head eviction.
    pub purges: Ring<(usize, u64, Purge)>,
    /// Swaps done or refused, to free here.
    pub done: Ring<Box<ZoneSwap>>,
}

impl ZoneRings {
    pub fn new(parts: usize) -> Self {
        Self {
            // A callback's edits arrive in one block: an engine queues 1024.
            edits: Ring::new(1024 * parts),
            purges: Ring::new(64 * parts),
            done: Ring::new(64 * parts),
        }
    }
}

/// Drains `(part, generation, item)` tuples from `ring`, grouped by `(part, generation)`.
fn drain_by_part<T, U>(
    ring: &Ring<(usize, u64, T)>,
    mut map: impl FnMut(T) -> U,
) -> Vec<(usize, u64, Vec<U>)> {
    let mut batches: Vec<(usize, u64, Vec<U>)> = Vec::new();
    while let Some((part, generation, item)) = ring.recv() {
        let item = map(item);
        if let Some(b) = batches
            .iter_mut()
            .find(|b| (b.0, b.1) == (part, generation))
        {
            b.2.push(item);
        } else {
            batches.push((part, generation, vec![item]));
        }
    }
    batches
}

#[derive(Clone, Copy)]
struct SampleOpts {
    root: Option<u8>,
    sample_start: Option<u64>,
    reverse: Option<bool>,
    coarse_tune: Option<f32>,
    fine_tune: Option<f32>,
    gain: Option<f32>,
}

impl SampleOpts {
    fn tune(self) -> Option<f64> {
        (self.coarse_tune.is_some() || self.fine_tune.is_some()).then(|| {
            f64::from(self.coarse_tune.unwrap_or(0.0))
                + f64::from(self.fine_tune.unwrap_or(0.0)) * 0.01
        })
    }

    fn matches_zone(self, z: &Zone) -> bool {
        self.root.is_none_or(|r| z.root == r)
            && self
                .sample_start
                .is_none_or(|s| z.region.start == s.min(z.region.end))
            && self.reverse.is_none_or(|rev| z.region.reverse == rev)
            && self.tune().is_none_or(|want| (z.tune - want).abs() <= 1e-4)
            && self
                .gain
                .is_none_or(|g| (z.gain - g.clamp(0.0, 16.0)).abs() <= 1e-4)
    }

    fn apply_to(self, z: &mut Zone) {
        if let Some(r) = self.root {
            z.root = r;
        }
        if let Some(rev) = self.reverse {
            z.region.reverse = rev;
        }
        if let Some(t) = self.tune() {
            z.tune = t;
        }
        if let Some(g) = self.gain {
            z.gain = g.clamp(0.0, 16.0);
        }
    }
}

impl Rack {
    /// Builds what scripts asked for since the last tick and sends it in.
    pub(super) fn script_requests(&mut self) {
        // Reclaim retired audio-thread voice payloads promptly on every control tick.
        drain_retired();
        self.effect_requests();
        self.zone_edits();
        self.purges();
        self.unpurges();
        self.user_zones();
        self.lua_runtime_requests();
    }

    /// Flushes queued Lua runtime replies once all pending audio commands
    /// (including `Command::Zones`) have been accepted into the command ring.
    pub(super) fn flush_lua_replies(&mut self) {
        if !self.pending.is_empty() {
            return;
        }
        for rt in &mut self.lua_runtime {
            if rt.pending_replies.is_empty() {
                continue;
            }
            for (idx, reply) in std::mem::take(&mut rt.pending_replies) {
                let sent = rt
                    .channels
                    .get(idx)
                    .is_some_and(|(ch, _)| ch.push_reply(reply));
                if !sent {
                    rt.pending_replies.push((idx, reply));
                }
            }
        }
    }

    pub(super) fn send_plan_swap(
        &mut self,
        part: usize,
        generation: u64,
        plan: Arc<Plan>,
        edits: Box<[(ZoneEdit, bool)]>,
        racks: Option<PreparedRacks>,
    ) {
        self.send_racks(part, generation, plan, edits, racks, false);
    }

    /// [`Self::send_plan_swap`], whose `racks` may only have `grown` a slot.
    pub(super) fn send_racks(
        &mut self,
        part: usize,
        generation: u64,
        plan: Arc<Plan>,
        edits: Box<[(ZoneEdit, bool)]>,
        racks: Option<PreparedRacks>,
        grown: bool,
    ) {
        let zone_index = Some(Arc::new(ZoneIndex::new(&plan.zones)));
        let swap = Box::new(ZoneSwap {
            plan,
            zone_index,
            edits,
            racks,
            grown,
            purge: None,
        });
        self.send(Command::Zones {
            part,
            generation,
            swap,
        });
    }

    /// Services lock-free UVI Lua runtime swap requests off the audio thread
    /// and atomically swaps the updated `Plan` onto audio.
    fn lua_runtime_requests(&mut self) {
        let part_count = self.parts.len().min(self.lua_runtime.len());
        for part in 0..part_count {
            self.service_lua_part(part);
        }
    }

    fn service_lua_part(&mut self, part: usize) {
        let mut drained: Vec<(usize, RuntimeRequest)> = Vec::new();
        if let Some(rt) = self.lua_runtime.get(part) {
            rt.refresh_midi_flags();
            for (rt_idx, (ch, _)) in rt.channels.iter().enumerate() {
                while let Some(req) = ch.pop_request() {
                    drained.push((rt_idx, req));
                }
            }
        }
        if drained.is_empty() {
            return;
        }
        let Some((generation, _source_path, base_plan)) =
            self.parts.get(part).and_then(Option::as_ref).and_then(|p| {
                Some((
                    p.script.generation,
                    p.source.clone().or_else(|| p.path.clone()),
                    p.plan.clone()?,
                ))
            })
        else {
            return;
        };
        let Some(rt) = self.lua_runtime.get_mut(part) else {
            return;
        };
        #[cfg(feature = "compat")]
        if rt.library.is_none()
            && let Some(path) = _source_path.as_deref()
        {
            rt.library = kontra_format_uvi::RuntimeLibrary::open(path);
        }

        // Record explicit async task cancellations in a tick-local set so skipped tasks
        // never mutate the plan or leak unboundedly across ticks.
        let mut cancelled_ids: HashSet<(usize, u32)> = HashSet::new();
        for &(rt_idx, ref req) in &drained {
            if let RuntimeRequest::CancelTask { id } = *req {
                cancelled_ids.insert((rt_idx, id));
                rt.pending_replies
                    .retain(|&(idx, r)| !(idx == rt_idx && r.id == id));
            }
        }

        // Deduplicate repeated LoadSample calls to the same (group, slot) in one tick.
        let mut last_sample_idx: HashMap<(u32, u16), usize> = HashMap::new();
        for (i, (rt_idx, req)) in drained.iter().enumerate() {
            if let RuntimeRequest::LoadSample {
                id, group, slot, ..
            } = *req
                && !cancelled_ids.contains(&(*rt_idx, id))
            {
                last_sample_idx.insert((group, slot), i);
            }
        }

        // Step 1 & 2: Resolve unique winning LoadSample paths and pre-cache missing samples.
        let mut resolved_samples: HashMap<(usize, String), Result<RuntimeSample, String>> =
            HashMap::new();
        let mut to_load: Vec<(PathBuf, u64, ir::Sample, Vec<ir::Loop>)> = Vec::new();
        let mut to_load_seen: HashSet<(PathBuf, u64)> = HashSet::new();
        for (i, (rt_idx, req)) in drained.iter().enumerate() {
            let RuntimeRequest::LoadSample {
                group,
                slot,
                path,
                root,
                sample_start,
                reverse,
                coarse_tune,
                fine_tune,
                gain,
                ..
            } = req
            else {
                continue;
            };
            if last_sample_idx.get(&(*group, *slot)) != Some(&i) {
                continue;
            }
            let key = (*rt_idx, path.as_str().to_owned());
            let dir = rt.script_dir(*rt_idx);
            let res = resolved_samples.entry(key).or_insert_with(|| {
                #[cfg(feature = "compat")]
                {
                    match &rt.library {
                        Some(lib) => lib.sample(dir, path.as_str()),
                        None => resolve_disk_fallback(path.as_str()),
                    }
                }
                #[cfg(not(feature = "compat"))]
                {
                    let _ = dir;
                    resolve_disk_fallback(path.as_str())
                }
            });
            let Ok(rs) = res else {
                continue;
            };
            let sample_key = (rs.sample.file.clone(), rs.sample.offset);
            let opts = SampleOpts {
                root: *root,
                sample_start: *sample_start,
                reverse: *reverse,
                coarse_tune: *coarse_tune,
                fine_tune: *fine_tune,
                gain: *gain,
            };
            if !is_load_sample_noop(
                &base_plan,
                &rt.slot_sample,
                (*group, *slot),
                &sample_key,
                opts,
            ) && !rt.sample_cache.contains_key(&sample_key)
                && to_load_seen.insert(sample_key.clone())
            {
                to_load.push((
                    sample_key.0,
                    sample_key.1,
                    rs.sample.clone(),
                    rs.loops.clone(),
                ));
            }
        }
        if !to_load.is_empty() {
            load_samples_into_cache(&mut self.store, &to_load, &mut rt.sample_cache);
        }

        // Step 3: Apply all requests to a lazily cloned `Plan`.
        let mut edited_plan: Option<Plan> = None;
        let mut start_changed = false;
        let (mut program_dirty, mut dirty_buses, mut dirty_groups) =
            (false, Vec::new(), Vec::new());
        let mut replies: Vec<(usize, RuntimeReply)> = Vec::new();
        let mut superseded: Vec<(usize, u32, u32, u16)> = Vec::new();

        for (i, (rt_idx, req)) in drained.into_iter().enumerate() {
            match req {
                RuntimeRequest::LoadSample {
                    id,
                    group,
                    slot,
                    path,
                    root,
                    sample_start,
                    reverse,
                    coarse_tune,
                    fine_tune,
                    gain,
                } => {
                    if cancelled_ids.contains(&(rt_idx, id)) {
                        continue;
                    }
                    if last_sample_idx.get(&(group, slot)) != Some(&i) {
                        superseded.push((rt_idx, id, group, slot));
                        continue;
                    }
                    let Some(Ok(rs)) = resolved_samples.get(&(rt_idx, path.as_str().to_owned()))
                    else {
                        replies.push((rt_idx, RuntimeReply::simple(id, false, 0, 0, 0)));
                        continue;
                    };
                    let sample_key = (rs.sample.file.clone(), rs.sample.offset);
                    let opts = SampleOpts {
                        root,
                        sample_start,
                        reverse,
                        coarse_tune,
                        fine_tune,
                        gain,
                    };
                    let active_plan = edited_plan.as_ref().unwrap_or(&base_plan);
                    if is_load_sample_noop(
                        active_plan,
                        &rt.slot_sample,
                        (group, slot),
                        &sample_key,
                        opts,
                    ) {
                        let probed;
                        let slices = if let Some(c) = rt.sample_cache.get(&sample_key) {
                            c.slices.as_slice()
                        } else {
                            probed = probe_wav_cues(&rs.sample);
                            probed.as_slice()
                        };
                        replies.push((
                            rt_idx,
                            make_reply(id, true, rs.sample.frames, rs.sample.rate, 1, slices),
                        ));
                        continue;
                    }
                    if !rt.sample_cache.contains_key(&sample_key) {
                        let one = [(
                            sample_key.0.clone(),
                            sample_key.1,
                            rs.sample.clone(),
                            rs.loops.clone(),
                        )];
                        load_samples_into_cache(&mut self.store, &one, &mut rt.sample_cache);
                    }
                    let Some(cached) = rt.sample_cache.get(&sample_key).cloned() else {
                        replies.push((rt_idx, RuntimeReply::simple(id, false, 0, 0, 0)));
                        continue;
                    };
                    let plan = edited_plan.get_or_insert_with(|| (*base_plan).clone());
                    apply_load_sample(plan, group, slot, &cached, opts);
                    start_changed = true;
                    rt.slot_sample.insert((group, slot), sample_key);
                    rt.mapping_samples.remove(&(group, slot));
                    replies.push((
                        rt_idx,
                        make_reply(id, true, cached.frames, cached.rate, 1, &cached.slices),
                    ));
                }
                RuntimeRequest::LoadMapping {
                    id,
                    group,
                    slot,
                    path,
                } => {
                    if cancelled_ids.contains(&(rt_idx, id)) {
                        continue;
                    }
                    let dir = rt.script_dir(rt_idx).to_owned();
                    #[cfg(feature = "compat")]
                    let mapped = resolve_mapping(rt.library.as_ref(), &dir, path.as_str());
                    #[cfg(not(feature = "compat"))]
                    let mapped = resolve_mapping(&dir, path.as_str());
                    let mut missing = Vec::new();
                    let mut seen = HashSet::new();
                    for m in &mapped {
                        let key = (m.sample.sample.file.clone(), m.sample.sample.offset);
                        if !rt.sample_cache.contains_key(&key) && seen.insert(key.clone()) {
                            missing.push((
                                key.0,
                                key.1,
                                m.sample.sample.clone(),
                                m.sample.loops.clone(),
                            ));
                        }
                    }
                    if !missing.is_empty() {
                        load_samples_into_cache(&mut self.store, &missing, &mut rt.sample_cache);
                    }
                    let loaded: Vec<_> = mapped
                        .into_iter()
                        .filter_map(|m| {
                            let key = (m.sample.sample.file.clone(), m.sample.sample.offset);
                            rt.sample_cache.get(&key).cloned().map(|c| (m, c))
                        })
                        .collect();
                    if let Some((_, first)) = loaded.first() {
                        let count = u16::try_from(loaded.len()).unwrap_or(u16::MAX);
                        let (frames, rate) = (first.frames, first.rate);
                        let plan = edited_plan.get_or_insert_with(|| (*base_plan).clone());
                        apply_load_mapping(plan, group, slot, &loaded);
                        start_changed = true;
                        rt.slot_sample.remove(&(group, slot));
                        rt.mapping_samples.insert(
                            (group, slot),
                            loaded
                                .iter()
                                .map(|(m, _)| {
                                    (m.sample.sample.file.clone(), m.sample.sample.offset)
                                })
                                .collect(),
                        );
                        replies.push((rt_idx, RuntimeReply::simple(id, true, frames, rate, count)));
                    } else {
                        replies.push((rt_idx, RuntimeReply::simple(id, false, 0, 0, 0)));
                    }
                }
                RuntimeRequest::OscParam {
                    group,
                    slot,
                    param,
                    value,
                } => {
                    if matches!(
                        param,
                        OscParamKind::SampleStart
                            | OscParamKind::StartOffset
                            | OscParamKind::Reverse
                    ) {
                        start_changed = true;
                    }
                    apply_osc_param(
                        edited_plan.get_or_insert_with(|| (*base_plan).clone()),
                        &mut rt.zone_mutes,
                        group,
                        slot,
                        param,
                        value,
                    );
                }
                RuntimeRequest::KeygroupParam {
                    group,
                    param,
                    value,
                } => apply_keygroup_param(
                    edited_plan.get_or_insert_with(|| (*base_plan).clone()),
                    &mut rt.zone_mutes,
                    group,
                    param,
                    value,
                ),
                RuntimeRequest::PlaybackOptions {
                    id,
                    group,
                    slot,
                    sample_start,
                    loop_start,
                    loop_end,
                    loop_mode,
                    reverse,
                } => {
                    if cancelled_ids.contains(&(rt_idx, id)) {
                        continue;
                    }
                    let plan = edited_plan.get_or_insert_with(|| (*base_plan).clone());
                    let (ok, frames, rate) = apply_playback_options(
                        plan,
                        group,
                        slot,
                        sample_start,
                        loop_start,
                        loop_end,
                        loop_mode,
                        reverse,
                    );
                    if ok && (sample_start.is_some() || reverse.is_some()) {
                        start_changed = true;
                    }
                    replies.push((rt_idx, RuntimeReply::simple(id, ok, frames, rate, 1)));
                }
                RuntimeRequest::EffectChain { target, op } => apply_effect_chain(
                    edited_plan.get_or_insert_with(|| (*base_plan).clone()),
                    target,
                    op,
                    &mut program_dirty,
                    &mut dirty_buses,
                    &mut dirty_groups,
                ),
                RuntimeRequest::EffectParam {
                    target,
                    slot,
                    name,
                    value,
                } => {
                    let plan = edited_plan.get_or_insert_with(|| (*base_plan).clone());
                    if apply_effect_param(plan, target, slot, name.as_str(), value) {
                        mark_effect_target_dirty(
                            target,
                            &mut program_dirty,
                            &mut dirty_buses,
                            &mut dirty_groups,
                        );
                    }
                }
                RuntimeRequest::CancelTask { .. } => {}
            }
        }

        for (rt_idx, id, group, slot) in superseded {
            let (frames, rate) = rt
                .slot_sample
                .get(&(group, slot))
                .and_then(|k| rt.sample_cache.get(k))
                .map_or((0, 0), |c| (c.frames, c.rate));
            replies.push((rt_idx, RuntimeReply::simple(id, true, frames, rate, 1)));
        }
        rt.pending_replies.extend(replies);

        let plan_swapped = edited_plan.is_some();
        // A script's plan edit keeps the player's mixer edits: the racks it
        // rebuilds are built with them, with no translation again.
        if let (Some(plan), Some(Some(p))) = (edited_plan.as_mut(), self.parts.get(part)) {
            crate::mixer::put(plan, p.mixer.edits());
        }
        let next_plan = edited_plan.map(|plan| {
            let racks = (program_dirty || !dirty_buses.is_empty() || !dirty_groups.is_empty())
                .then(|| {
                    PreparedRacks::build(
                        &plan,
                        self.rate,
                        program_dirty,
                        &dirty_buses,
                        &dirty_groups,
                    )
                })
                .filter(|r| !r.is_empty());
            (Arc::new(plan), racks)
        });
        if let Some(Some(p)) = self.parts.get_mut(part)
            && p.script.generation == generation
        {
            if let Some((plan, _)) = &next_plan {
                p.plan = Some(Arc::clone(plan));
                p.mixer.refresh(plan);
            }
            p.script.look_needed = true;
            p.script.capture_needed = true;
        }
        if let Some((plan, racks)) = next_plan {
            self.send_plan_swap(part, generation, plan, Box::default(), racks);
            if start_changed {
                self.invalidate_delays(part);
            }
        }
        if plan_swapped || self.pending.is_empty() {
            self.flush_lua_replies();
        }
    }

    /// User zones whose sample a script set (in `on init`, or by a
    /// `set_sample` already applied): built here, off the audio thread, and
    /// swapped in between blocks.
    fn user_zones(&mut self) {
        for part in 0..self.parts.len() {
            let Some(Some(p)) = self.parts.get_mut(part) else {
                continue;
            };
            let Some(plan) = p.plan.as_deref().filter(|p| !p.user_zones.is_empty()) else {
                continue;
            };
            let Some((grown, diagnostics)) =
                kontra_prepare::user_zones(plan, &mut self.store, &|s| kontra_stream::open(s))
            else {
                continue;
            };
            let name = p.name.clone();
            self.notices.extend(
                diagnostics
                    .iter()
                    .map(|d| format!("part {} ({name}): {}: {}", part + 1, d.feature, d.detail)),
            );
            p.diagnostics.extend(diagnostics);
            let (generation, plan) = (p.script.generation, Arc::new(grown));
            p.plan = Some(Arc::clone(&plan));
            self.send_plan_swap(part, generation, plan, Box::default(), None);
        }
    }

    /// Runtime `purge_group(g, 0)` requests: evict each group's sample head
    /// buffers off the audio thread and swap the evicted plan in via
    /// [`Engine::complete_purge`] so old `Arc<Sample>` handles drop here.
    fn purges(&mut self) {
        while self.channels.zones.done.recv().is_some() {}
        for (part, generation, requests) in drain_by_part(&self.channels.zones.purges, |p| p) {
            let Some(mut plan) = self.parts.get(part).and_then(|slot| {
                let p = slot.as_ref()?;
                p.plan
                    .as_deref()
                    .filter(|_| p.script.generation == generation)
                    .cloned()
            }) else {
                continue;
            };
            let mut swaps = Vec::with_capacity(requests.len());
            for purge in requests {
                evict_group_from_plan(&mut plan, purge.group);
                // Also evict the purged group from `base_plans[part]` so the snapshot
                // recall base never keeps evicted `Arc<Sample>` head buffers pinned in RAM.
                if let Some(Some((_, base_plan))) = self.base_plans.get_mut(part) {
                    evict_group_from_plan(Arc::make_mut(base_plan), purge.group);
                }
                if let Some(rt) = self.lua_runtime.get_mut(part) {
                    let mut evicted_keys: HashSet<(PathBuf, u64)> = HashSet::new();
                    for ((g, _), key) in &rt.slot_sample {
                        if *g == purge.group {
                            evicted_keys.insert(key.clone());
                        }
                    }
                    for ((g, _), keys) in &rt.mapping_samples {
                        if *g == purge.group {
                            evicted_keys.extend(keys.iter().cloned());
                        }
                    }
                    if !evicted_keys.is_empty() {
                        for ((g, _), key) in &rt.slot_sample {
                            if *g != purge.group {
                                evicted_keys.remove(key);
                            }
                        }
                        for ((g, _), keys) in &rt.mapping_samples {
                            if *g != purge.group {
                                for k in keys {
                                    evicted_keys.remove(k);
                                }
                            }
                        }
                        for key in evicted_keys {
                            rt.sample_cache.remove(&key);
                        }
                    }
                }
                let arc = Arc::new(plan.clone());
                swaps.push((
                    Arc::clone(&arc),
                    Box::new(ZoneSwap {
                        plan: arc,
                        zone_index: None,
                        edits: Box::default(),
                        racks: None,
                        grown: false,
                        purge: Some((purge, true)),
                    }),
                ));
            }
            if let Some(Some(p)) = self.parts.get_mut(part) {
                if let Some((last_plan, _)) = swaps.last() {
                    p.plan = Some(Arc::clone(last_plan));
                }
                p.script.capture_needed = true;
            }
            for (_, swap) in swaps {
                self.send(Command::Zones {
                    part,
                    generation,
                    swap,
                });
            }
        }
    }

    /// Reloads sample handles for an evicted UVI/Lua group from its recorded
    /// `mapping_samples` / `slot_sample` paths on disk. Returns `true` if any
    /// zone in `plan` was restored.
    fn reload_evicted_lua_group(&mut self, part: usize, group: u32, plan: &mut Plan) -> bool {
        let Some(rt) = self.lua_runtime.get_mut(part) else {
            return false;
        };
        let mut slot_lists: Vec<(u16, Vec<(PathBuf, u64)>)> = Vec::new();
        for ((g, slot), keys) in &rt.mapping_samples {
            if *g == group {
                slot_lists.push((*slot, keys.clone()));
            }
        }
        for ((g, slot), key) in &rt.slot_sample {
            if *g == group && !slot_lists.iter().any(|(s, _)| s == slot) {
                slot_lists.push((*slot, vec![key.clone()]));
            }
        }
        if slot_lists.is_empty() {
            return false;
        }
        let mut missing = Vec::new();
        let mut seen = HashSet::new();
        for (_, keys) in &slot_lists {
            for key in keys {
                if rt.sample_cache.contains_key(key) || !seen.insert(key.clone()) {
                    continue;
                }
                let path_str = key.0.to_string_lossy();
                let resolved = resolve_disk_fallback(&path_str).ok();
                if let Some(rs) = resolved {
                    missing.push((key.0.clone(), key.1, rs.sample, rs.loops));
                }
            }
        }
        if !missing.is_empty() {
            load_samples_into_cache(&mut self.store, &missing, &mut rt.sample_cache);
        }
        let mut restored = false;
        for (slot, keys) in &slot_lists {
            let zone_indices: Vec<usize> = plan
                .zones
                .iter()
                .enumerate()
                .filter_map(|(i, z)| (z.group == group && z.slot == *slot).then_some(i))
                .collect();
            if keys.len() == 1 {
                if let Some(first_key) = keys.first()
                    && let Some(cached) = rt.sample_cache.get(first_key)
                {
                    for idx in zone_indices {
                        if let Some(z) = plan.zones.get_mut(idx) {
                            z.region.sample = Arc::clone(&cached.sample);
                            restored = true;
                        }
                    }
                }
            } else {
                for (idx, key) in zone_indices.into_iter().zip(keys.iter()) {
                    if let Some(cached) = rt.sample_cache.get(key)
                        && let Some(z) = plan.zones.get_mut(idx)
                    {
                        z.region.sample = Arc::clone(&cached.sample);
                        restored = true;
                    }
                }
            }
        }
        restored
    }

    /// Purged groups scripts asked for: pending unpurges for each part are
    /// batched into a single `Command::Zones` swap and a single background
    /// head-reading job instead of one-by-one roundtrips.
    fn unpurges(&mut self) {
        for (part, generation, requests) in drain_by_part(&self.channels.unpurges, |u| u) {
            let Some(base_plan) = self.parts.get(part).and_then(|slot| {
                let p = slot.as_ref()?;
                let plan = p
                    .plan
                    .as_ref()
                    .filter(|_| p.script.generation == generation)?;
                Some(Arc::clone(plan))
            }) else {
                continue;
            };
            let mut wanted_groups: Vec<u32> = requests.iter().map(|u| u.group).collect();
            wanted_groups.sort_unstable();
            wanted_groups.dedup();
            let samples: Vec<_> = base_plan
                .dormant
                .iter()
                .filter(|d| wanted_groups.binary_search(&d.group).is_ok())
                .flat_map(|d| d.samples.iter())
                .chain(
                    self.reload_dormant
                        .get(part)
                        .into_iter()
                        .flat_map(|m| m.values())
                        .filter(|d| wanted_groups.binary_search(&d.group).is_ok())
                        .flat_map(|d| d.samples.iter()),
                )
                .collect();
            let files = Files::new(samples.iter().map(|s| s.file.as_path()));

            let (mut grown_plan, mut woken_groups) = (None::<Plan>, Vec::new());
            let (mut pending_woken, mut ready_now, mut failed_now) =
                (Vec::new(), Vec::new(), Vec::new());
            let mut new_diags = Vec::new();
            let mut reloaded_lua = false;
            for u in requests {
                let plan_dormant = grown_plan
                    .as_ref()
                    .unwrap_or(base_plan.as_ref())
                    .dormant
                    .iter()
                    .find(|d| d.group == u.group)
                    .cloned();
                let mut try_wake = plan_dormant;
                if try_wake.is_none() && !woken_groups.contains(&u.group) {
                    let mut candidate = grown_plan.take().unwrap_or_else(|| (*base_plan).clone());
                    if self.reload_evicted_lua_group(part, u.group, &mut candidate)
                        && !group_has_evicted_zones(&candidate, u.group)
                    {
                        grown_plan = Some(candidate);
                        reloaded_lua = true;
                        ready_now.push(u);
                        continue;
                    }
                    let still_evicted = group_has_evicted_zones(&candidate, u.group);
                    if reloaded_lua || !woken_groups.is_empty() {
                        grown_plan = Some(candidate);
                    }
                    if still_evicted {
                        try_wake = self
                            .reload_dormant
                            .get(part)
                            .and_then(|m| m.get(&u.group))
                            .or_else(|| {
                                self.lua_runtime
                                    .get(part)
                                    .and_then(|rt| rt.woken_dormant.get(&u.group))
                            })
                            .cloned();
                        if try_wake.is_none() {
                            new_diags.push(ir::Diagnostic {
                                impact: ir::Impact::Broken,
                                feature: "group reload".into(),
                                detail: format!(
                                    "group {} has no retained source for reloading",
                                    u.group
                                ),
                            });
                            failed_now.push(u);
                            continue;
                        }
                    } else {
                        ready_now.push(u);
                        continue;
                    }
                }
                if let Some(d_src) = try_wake {
                    if let Some(reload) = self.reload_dormant.get_mut(part) {
                        reload.entry(u.group).or_insert_with(|| d_src.clone());
                    }
                    if let Some(rt) = self.lua_runtime.get_mut(part) {
                        rt.woken_dormant
                            .entry(u.group)
                            .or_insert_with(|| d_src.clone());
                    }
                    let mut current_clean =
                        grown_plan.clone().unwrap_or_else(|| (*base_plan).clone());
                    if !current_clean.dormant.iter().any(|d| d.group == u.group) {
                        let mut next = (*current_clean.dormant).clone();
                        next.push(d_src.clone());
                        current_clean.dormant = Arc::new(next);
                    }
                    // Strip any in-place evicted sentinel zones for this group before waking.
                    current_clean.zones.retain(|z| z.group != u.group);
                    let expected = d_src.source.zones.len();
                    let wake =
                        kontra_prepare::wake(&current_clean, u.group, &mut self.store, &|s| {
                            files.open(s)
                        });
                    let grown = wake.map(|(grown, diagnostics, _)| {
                        new_diags.extend(diagnostics.into_iter().map(|mut d| {
                            d.detail = format!("reload group {} — {}", u.group, d.detail);
                            d
                        }));
                        grown
                    });
                    let ready = grown.as_ref().map_or(0, |plan| {
                        plan.zones.iter().filter(|z| z.group == u.group).count()
                    });
                    if ready < expected || grown.is_none() {
                        new_diags.push(ir::Diagnostic {
                            impact: ir::Impact::Broken,
                            feature: "group reload".into(),
                            detail: format!(
                                "group {} prepared {ready}/{expected} requested zones",
                                u.group
                            ),
                        });
                    }
                    if let Some(grown) = grown
                        && !group_has_evicted_zones(&grown, u.group)
                        && (expected == 0 || ready > 0)
                    {
                        grown_plan = Some(grown);
                        woken_groups.push(u.group);
                        pending_woken.push(u);
                    } else {
                        failed_now.push(u);
                    }
                } else if woken_groups.contains(&u.group) {
                    pending_woken.push(u);
                }
            }

            if let Some(Some(p)) = self.parts.get_mut(part) {
                for d in new_diags {
                    if !p.diagnostics.contains(&d) {
                        p.diagnostics.push(d);
                    }
                }
                // A group that loads changes what the part saves: read it again
                // once the load lands (the script that asked has already run).
                p.script.capture_needed = true;
                if let Some(grown) = grown_plan {
                    let grown = Arc::new(grown);
                    p.plan = Some(Arc::clone(&grown));
                    self.send_plan_swap(part, generation, grown, Box::default(), None);
                    if !pending_woken.is_empty() {
                        if let Some(heads) = self.store.take_heads() {
                            let done = self.woken.0.clone();
                            let lanes =
                                std::thread::available_parallelism().map_or(4, |n| n.get() * 3);
                            let fallback = pending_woken.clone();
                            let spawn = std::thread::Builder::new()
                                .name("kontra-unpurge".into())
                                .spawn(move || {
                                    heads.load(lanes);
                                    let _ = done.send(Woken {
                                        part,
                                        generation,
                                        unpurges: pending_woken,
                                    });
                                });
                            if let Err(e) = spawn {
                                if let Some(Some(p)) = self.parts.get_mut(part) {
                                    p.diagnostics.push(ir::Diagnostic {
                                        impact: ir::Impact::Broken,
                                        feature: "group reload".into(),
                                        detail: format!(
                                            "cannot start sample preload worker for {} groups: {e}",
                                            fallback.len()
                                        ),
                                    });
                                }
                                failed_now.extend(fallback);
                            }
                        } else {
                            ready_now.extend(pending_woken);
                        }
                    }
                }
            }
            for unpurge in ready_now {
                self.send(Command::Unpurged {
                    part,
                    generation,
                    unpurge,
                    took: true,
                });
            }
            for unpurge in failed_now {
                self.send(Command::Unpurged {
                    part,
                    generation,
                    unpurge,
                    took: false,
                });
            }
        }
        while let Ok(w) = self.woken.1.try_recv() {
            if let Some(Some(p)) = self.parts.get_mut(w.part) {
                p.script.capture_needed = true;
            }
            for unpurge in w.unpurges {
                self.send(Command::Unpurged {
                    part: w.part,
                    generation: w.generation,
                    unpurge,
                    took: true,
                });
            }
        }
    }

    /// Effect types scripts loaded.
    fn effect_requests(&mut self) {
        while let Some((part, generation, request)) = self.channels.requests.recv() {
            let Some(Some(p)) = self.parts.get_mut(part) else {
                continue;
            };
            if p.script.generation != generation {
                continue;
            }
            let here = (request.at, request.slot);
            let (asked, ty) = (request.response.is_some(), request.ty);
            let group_plan = matches!(request.at, kontra_engine::ir::RackAt::Group(_))
                .then(|| p.plan.as_deref().cloned())
                .flatten()
                .map(|mut pl| {
                    for &(a, s, t) in &p.slot_types {
                        if matches!(a, kontra_engine::ir::RackAt::Group(_)) {
                            pl.load_type(a, s, t);
                        }
                    }
                    crate::mixer::put(&mut pl, p.mixer.edits());
                    pl
                });
            let unit = Prepared::new(
                request,
                group_plan.as_ref().or(p.plan.as_deref()),
                self.rate,
            );
            if let Some(name) = unit.response_name() {
                p.slot_responses.retain(|&(at, slot, _)| (at, slot) != here);
                p.slot_responses.push((here.0, here.1, name.to_owned()));
            } else if let Some(ty) = ty.filter(|_| !asked) {
                p.slot_types.retain(|&(at, slot, _)| (at, slot) != here);
                p.slot_types.push((here.0, here.1, ty));
                p.slot_responses.retain(|&(at, slot, _)| (at, slot) != here);
            }
            self.send(Command::Effect {
                part,
                generation,
                unit: Box::new(Some(unit)),
            });
        }
    }

    /// Each part's zone edits since the last tick, applied together to a
    /// copy of its plan (KSP manual: a callback's `set_zone_par` calls run
    /// together after it), which becomes the part's plan.
    fn zone_edits(&mut self) {
        while self.channels.zones.done.recv().is_some() {}
        for (part, generation, mut edits) in
            drain_by_part(&self.channels.zones.edits, |e| (e, false))
        {
            let Some(Some(p)) = self.parts.get_mut(part) else {
                continue;
            };
            let Some(mut plan) = p
                .plan
                .as_deref()
                .filter(|_| p.script.generation == generation)
                .cloned()
            else {
                continue;
            };
            let mut start_changed = false;
            for (e, took) in &mut edits {
                *took = e.apply(&mut plan);
                if *took
                    && matches!(
                        e.what,
                        kontra_engine::Edit::Par(
                            ir::ZonePar::SampleStart | ir::ZonePar::StartRange,
                            _
                        ) | kontra_engine::Edit::Sample(_)
                    )
                {
                    start_changed = true;
                }
            }
            if let Some((grown, diagnostics)) =
                kontra_prepare::user_zones(&plan, &mut self.store, &|s| kontra_stream::open(s))
            {
                plan = grown;
                p.diagnostics.extend(diagnostics);
                start_changed = true;
            }
            let plan =
                Arc::new(kontra_prepare::tables(&plan, &self.store.client()).unwrap_or(plan));
            p.plan = Some(Arc::clone(&plan));
            self.send_plan_swap(part, generation, plan, edits.into(), None);
            if start_changed {
                self.invalidate_delays(part);
            }
        }
    }
}

/// Gives the zones `on init` moved into a wavetable group their tables,
/// before the engine plays.
pub(super) fn init_tables(engine: &mut Engine, client: &StreamClient) {
    if let Some(plan) = kontra_prepare::tables(engine.plan(), client) {
        engine.swap_plan(&mut Arc::new(plan), &[]);
    }
}

struct MappingZoneSpec {
    sample: RuntimeSample,
    keys: (u8, u8),
    velocities: (u8, u8),
    root: u8,
    tune: f64,
    gain: f32,
    start: u64,
    reverse: bool,
}

fn ir_loops_to_voice(loops: &[ir::Loop]) -> Arc<[Loop]> {
    loops
        .iter()
        .map(|l| Loop {
            start: l.start,
            end: l.end,
            crossfade: l.crossfade,
            count: l.count,
            alternating: l.alternating,
            until_release: l.until_release,
            tune_ratio: l.tune_ratio,
        })
        .collect::<Vec<_>>()
        .into()
}

fn make_reply(
    id: u32,
    ok: bool,
    frames: u64,
    sample_rate: u32,
    num_zones: u16,
    slices: &[(u64, u64)],
) -> RuntimeReply {
    let mut slice_starts = [0u32; MAX_INLINE_SLICES];
    let count = slices.len().min(MAX_INLINE_SLICES);
    for (dst, &(start, _)) in slice_starts.iter_mut().zip(slices.iter()).take(count) {
        *dst = u32::try_from(start).unwrap_or(u32::MAX);
    }
    RuntimeReply {
        id,
        ok,
        frames,
        sample_rate,
        num_zones,
        num_slices: u16::try_from(count).unwrap_or(0),
        slice_starts,
    }
}

fn resolve_disk_fallback(reference: &str) -> Result<RuntimeSample, String> {
    let path = PathBuf::from(reference);
    if !path.is_file() {
        return Err(format!("{reference}: file not found"));
    }
    let hdr =
        kontra_format::header::probe_header(&path).map_err(|e| format!("{reference}: {e}"))?;
    let channels = u8::try_from(hdr.channels)
        .map_err(|_| format!("{reference}: channel count exceeds 255"))?;
    if hdr.frames == 0 {
        return Err(format!("{reference}: sample has no frames"));
    }
    let loops = hdr.loops.into_iter().map(|l| l.to_ir_loop(false)).collect();
    Ok(RuntimeSample {
        sample: ir::Sample {
            name: reference.to_owned(),
            file: path,
            offset: 0,
            len: None,
            channels,
            frames: hdr.frames,
            rate: hdr.sample_rate,
            keystream: None,
            raw: None,
        },
        loops,
    })
}

fn resolve_mapping(
    #[cfg(feature = "compat")] lib: Option<&kontra_format_uvi::RuntimeLibrary>,
    script_dir: &str,
    reference: &str,
) -> Vec<MappingZoneSpec> {
    let is_audio = reference.rsplit_once('.').is_some_and(|(_, ext)| {
        matches!(
            ext.to_ascii_lowercase().as_str(),
            "wav" | "flac" | "aif" | "aiff" | "ogg"
        )
    });
    let plain = |sample| MappingZoneSpec {
        sample,
        keys: (0, 127),
        velocities: (1, 127),
        root: 60,
        tune: 0.0,
        gain: 1.0,
        start: 0,
        reverse: false,
    };
    if is_audio {
        #[cfg(feature = "compat")]
        let res = lib.map_or_else(
            || resolve_disk_fallback(reference),
            |l| l.sample(script_dir, reference),
        );
        #[cfg(not(feature = "compat"))]
        let res = {
            let _ = script_dir;
            resolve_disk_fallback(reference)
        };
        return res.into_iter().map(plain).collect();
    }
    #[cfg(feature = "compat")]
    {
        let member = match lib {
            Some(l) => l.read_member(script_dir, reference),
            None => {
                let p = PathBuf::from(reference);
                std::fs::read(&p).ok().map(|b| {
                    let dir = p
                        .parent()
                        .map(|d| d.to_string_lossy().into_owned())
                        .unwrap_or_default();
                    (dir, b)
                })
            }
        };
        if let Some((base_dir, bytes)) = member
            && let Some(text) = kontra_format_uvi::decode_program_text(&bytes)
        {
            let zones: Vec<MappingZoneSpec> = kontra_format_uvi::parse_mapping_xml(&text)
                .into_iter()
                .filter_map(|e| {
                    let sample = match lib {
                        Some(l) => l
                            .sample(&base_dir, &e.sample_path)
                            .or_else(|_| l.sample(script_dir, &e.sample_path))
                            .or_else(|_| l.sample("", &e.sample_path))
                            .ok()?,
                        None => {
                            let joined = if base_dir.is_empty() {
                                e.sample_path.clone()
                            } else {
                                format!("{base_dir}/{}", e.sample_path)
                            };
                            resolve_disk_fallback(&joined)
                                .or_else(|_| resolve_disk_fallback(&e.sample_path))
                                .ok()?
                        }
                    };
                    let start = e.start.min(sample.sample.frames);
                    Some(MappingZoneSpec {
                        sample,
                        keys: (e.low_key, e.high_key),
                        velocities: (e.low_velocity, e.high_velocity),
                        root: e.base_note,
                        tune: e.tune,
                        gain: e.gain,
                        start,
                        reverse: e.reverse,
                    })
                })
                .collect();
            if !zones.is_empty() {
                return zones;
            }
        }
        if let Some(l) = lib {
            let mut files = l.audio_under(script_dir, reference);
            files.sort();
            return files
                .into_iter()
                .filter_map(|p| Some(plain(l.sample("", &p).ok()?)))
                .collect();
        }
    }
    Vec::new()
}

fn load_samples_into_cache(
    store: &mut kontra_stream::Store,
    items: &[(PathBuf, u64, ir::Sample, Vec<ir::Loop>)],
    cache: &mut HashMap<(PathBuf, u64), CachedSample>,
) {
    let files = Files::new(items.iter().map(|(_, _, s, _)| s.file.as_path()));
    let mut load_reqs = Vec::with_capacity(items.len());
    let mut meta = Vec::with_capacity(items.len());
    for (file, offset, ir_sample, loops) in items {
        let Ok((source, fmt)) = files.open(ir_sample) else {
            continue;
        };
        let key = BlobKey {
            file: Arc::from(ir_sample.file.to_string_lossy()),
            offset: ir_sample.offset,
            fmt,
        };
        let pin_end = ir_sample.frames.min(32_768);
        load_reqs.push(LoadRequest {
            key,
            source,
            frames: ir_sample.frames,
            pin: (pin_end > 0).then_some(0..pin_end).into_iter().collect(),
        });
        meta.push((
            file.clone(),
            *offset,
            ir_sample.frames,
            ir_sample.rate,
            loops.clone(),
            probe_wav_cues(ir_sample),
        ));
    }
    if load_reqs.is_empty() {
        return;
    }
    let loaded = store.load_many(load_reqs);
    if let Some(heads) = store.take_heads() {
        let lanes = std::thread::available_parallelism().map_or(4, |n| n.get() * 3);
        heads.load(lanes);
    }
    for ((file, offset, frames, rate, loops, slices), res) in meta.into_iter().zip(loaded) {
        if let Ok(sample) = res {
            cache.insert(
                (file, offset),
                CachedSample {
                    sample,
                    frames,
                    rate,
                    loops,
                    slices,
                },
            );
        }
    }
}

fn is_load_sample_noop(
    plan: &Plan,
    slot_sample: &HashMap<(u32, u16), (PathBuf, u64)>,
    target: (u32, u16),
    sample_key: &(PathBuf, u64),
    opts: SampleOpts,
) -> bool {
    if slot_sample.get(&target) != Some(sample_key) {
        return false;
    }
    let mut matched = false;
    for z in plan
        .zones
        .iter()
        .filter(|z| z.group == target.0 && z.slot == target.1)
    {
        matched = true;
        if !opts.matches_zone(z) {
            return false;
        }
    }
    matched
}

fn apply_load_sample(
    plan: &mut Plan,
    group: u32,
    slot: u16,
    cached: &CachedSample,
    opts: SampleOpts,
) {
    let loops = (!cached.loops.is_empty()).then(|| ir_loops_to_voice(&cached.loops));
    let start = opts.sample_start.unwrap_or(0).min(cached.frames);
    let patch = |z: &mut Zone| {
        z.region.sample = Arc::clone(&cached.sample);
        z.sample_rate = cached.rate;
        z.region.start = start;
        z.region.end = cached.frames;
        z.region.loops = loops.clone();
        opts.apply_to(z);
    };
    let mut updated = false;
    for z in plan
        .zones
        .iter_mut()
        .filter(|z| z.group == group && z.slot == slot)
    {
        updated = true;
        patch(z);
    }
    if !updated {
        let mut zone = plan
            .zones
            .iter()
            .find(|z| z.group == group)
            .cloned()
            .unwrap_or_else(|| {
                let region = Region {
                    sample: Arc::clone(&cached.sample),
                    start,
                    end: cached.frames,
                    loops: None,
                    mix: None,
                    table: None,
                    reverse: opts.reverse.unwrap_or(false),
                };
                Zone::new(region, opts.root.unwrap_or(60), cached.rate)
            });
        zone.group = group;
        zone.slot = slot;
        patch(&mut zone);
        plan.zones.push(zone);
    }
}

fn apply_load_mapping(
    plan: &mut Plan,
    group: u32,
    slot: u16,
    entries: &[(MappingZoneSpec, CachedSample)],
) {
    let existing: Vec<usize> = plan
        .zones
        .iter()
        .enumerate()
        .filter_map(|(i, z)| (z.group == group && z.slot == slot).then_some(i))
        .collect();
    let template = existing
        .first()
        .and_then(|&i| plan.zones.get(i))
        .or_else(|| plan.zones.iter().find(|z| z.group == group))
        .cloned();
    let apply_one = |z: &mut Zone, spec: &MappingZoneSpec, cached: &CachedSample| {
        z.group = group;
        z.slot = slot;
        z.keys = spec.keys.0..=spec.keys.1;
        z.velocities = spec.velocities.0..=spec.velocities.1;
        z.root = spec.root;
        z.tune = spec.tune;
        z.gain = spec.gain;
        z.sample_rate = cached.rate;
        z.region.sample = Arc::clone(&cached.sample);
        z.region.start = spec.start.min(cached.frames);
        z.region.end = cached.frames;
        z.region.reverse = spec.reverse;
        z.region.loops = (!cached.loops.is_empty()).then(|| ir_loops_to_voice(&cached.loops));
        z.range_crossfades();
    };
    for (idx, (spec, cached)) in entries.iter().enumerate() {
        if let Some(&zone_idx) = existing.get(idx)
            && let Some(z) = plan.zones.get_mut(zone_idx)
        {
            apply_one(z, spec, cached);
        } else {
            let mut z = template.clone().unwrap_or_else(|| {
                let region = Region {
                    sample: Arc::clone(&cached.sample),
                    start: 0,
                    end: cached.frames,
                    loops: None,
                    mix: None,
                    table: None,
                    reverse: false,
                };
                Zone::new(region, spec.root, cached.rate)
            });
            apply_one(&mut z, spec, cached);
            plan.zones.push(z);
        }
    }
    // Keep `plan.zones.len() >= old_len` (Engine::swap_plan invariant).
    for &zone_idx in existing.iter().skip(entries.len()) {
        if let Some(z) = plan.zones.get_mut(zone_idx) {
            z.keys = std::ops::RangeInclusive::new(1, 0);
            z.velocities = std::ops::RangeInclusive::new(1, 0);
        }
    }
}

fn set_loop_bound(z: &mut Zone, value: f64, is_start: bool) {
    let bound = (value.max(0.0) as u64).min(z.region.end);
    let mut loops: Vec<Loop> = z
        .region
        .loops
        .as_deref()
        .map(<[Loop]>::to_vec)
        .unwrap_or_default();
    if let Some(first) = loops.first_mut() {
        if is_start {
            first.start = bound.min(first.end);
        } else {
            first.end = bound.max(first.start);
        }
    } else if (is_start && bound < z.region.end) || (!is_start && bound > 0) {
        let (start, end) = if is_start {
            (bound, z.region.end)
        } else {
            (0, bound)
        };
        loops.push(Loop {
            start,
            end,
            ..Loop::default()
        });
    }
    z.region.loops = (!loops.is_empty()).then(|| loops.into());
}

fn apply_osc_param(
    plan: &mut Plan,
    mutes: &mut ZoneMuteState,
    group: u32,
    slot: u16,
    param: OscParamKind,
    value: f64,
) {
    for (idx, z) in plan
        .zones
        .iter_mut()
        .enumerate()
        .filter(|(_, z)| z.group == group && z.slot == slot)
    {
        match param {
            OscParamKind::BaseNote => z.root = value.round().clamp(0.0, 127.0) as u8,
            OscParamKind::CoarseTune | OscParamKind::Pitch => {
                let fine = z.tune - z.tune.round();
                z.tune = (value.clamp(-96.0, 96.0) + fine).clamp(-96.0, 96.0);
            }
            OscParamKind::FineTune => {
                let coarse = z.tune.round();
                z.tune = (coarse + (value * 0.01).clamp(-12.0, 12.0)).clamp(-96.0, 96.0);
            }
            OscParamKind::Gain => mutes.set_gain(idx, &mut z.gain, (value as f32).clamp(0.0, 16.0)),
            OscParamKind::Pan => z.pan = (value as f32).clamp(-1.0, 1.0),
            OscParamKind::Reverse => z.region.reverse = value != 0.0,
            OscParamKind::SampleStart | OscParamKind::StartOffset => {
                z.region.start = (value.max(0.0) as u64).min(z.region.end);
            }
            OscParamKind::SampleEnd => {
                z.region.end = (value.max(0.0) as u64).max(z.region.start);
            }
            OscParamKind::LoopStart => set_loop_bound(z, value, true),
            OscParamKind::LoopEnd => set_loop_bound(z, value, false),
            OscParamKind::Bypass => {
                mutes.set_muted(idx, &mut z.gain, ZoneMuteState::OSC_BYPASS, value != 0.0);
            }
            OscParamKind::Mute => {
                mutes.set_muted(idx, &mut z.gain, ZoneMuteState::OSC_MUTE, value != 0.0);
            }
            OscParamKind::LoopCrossfade | OscParamKind::NoteTracking | OscParamKind::LoopMode => {}
        }
    }
}

fn apply_keygroup_param(
    plan: &mut Plan,
    mutes: &mut ZoneMuteState,
    group: u32,
    param: KeygroupParamKind,
    value: f64,
) {
    let key = value.round().clamp(0.0, 127.0) as u8;
    for (idx, z) in plan
        .zones
        .iter_mut()
        .enumerate()
        .filter(|(_, z)| z.group == group)
    {
        match param {
            KeygroupParamKind::LowKey => {
                z.keys = key..=(*z.keys.end()).max(key);
                z.range_crossfades();
            }
            KeygroupParamKind::HighKey => {
                z.keys = (*z.keys.start()).min(key)..=key;
                z.range_crossfades();
            }
            KeygroupParamKind::LowVelocity => {
                let lo = key.max(1);
                z.velocities = lo..=(*z.velocities.end()).max(lo);
                z.range_crossfades();
            }
            KeygroupParamKind::HighVelocity => {
                let hi = key.max(1);
                z.velocities = (*z.velocities.start()).min(hi)..=hi;
                z.range_crossfades();
            }
            KeygroupParamKind::Tune => z.tune = value.clamp(-96.0, 96.0),
            KeygroupParamKind::CoarseTune => {
                let fine = z.tune - z.tune.round();
                z.tune = (value.clamp(-96.0, 96.0) + fine).clamp(-96.0, 96.0);
            }
            KeygroupParamKind::FineTune => {
                let coarse = z.tune.round();
                z.tune = (coarse + (value * 0.01).clamp(-12.0, 12.0)).clamp(-96.0, 96.0);
            }
            KeygroupParamKind::Gain => {
                mutes.set_gain(idx, &mut z.gain, (value as f32).clamp(0.0, 16.0));
            }
            KeygroupParamKind::Pan => z.pan = (value as f32).clamp(-1.0, 1.0),
            KeygroupParamKind::Mute => {
                mutes.set_muted(idx, &mut z.gain, ZoneMuteState::KG_MUTE, value != 0.0);
            }
            KeygroupParamKind::Bypass => {
                mutes.set_muted(idx, &mut z.gain, ZoneMuteState::KG_BYPASS, value != 0.0);
            }
            KeygroupParamKind::Polyphony
            | KeygroupParamKind::ExclusiveGroup
            | KeygroupParamKind::TriggerRule
            | KeygroupParamKind::Mode
            | KeygroupParamKind::Drive
            | KeygroupParamKind::Morph
            | KeygroupParamKind::Freq
            | KeygroupParamKind::DelayTime
            | KeygroupParamKind::Width
            | KeygroupParamKind::DampingLow
            | KeygroupParamKind::DampingHigh
            | KeygroupParamKind::NormalizePower
            | KeygroupParamKind::Gain11
            | KeygroupParamKind::Gain12
            | KeygroupParamKind::Gain21
            | KeygroupParamKind::Gain22 => {}
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn apply_playback_options(
    plan: &mut Plan,
    group: u32,
    slot: u16,
    sample_start: Option<u64>,
    loop_start: Option<u64>,
    loop_end: Option<u64>,
    loop_mode: Option<u8>,
    reverse: Option<bool>,
) -> (bool, u64, u32) {
    let (mut ok, mut frames, mut rate) = (false, 0u64, 0u32);
    for z in plan
        .zones
        .iter_mut()
        .filter(|z| z.group == group && z.slot == slot)
    {
        (ok, frames, rate) = (true, z.region.end, z.sample_rate);
        if let Some(s) = sample_start {
            z.region.start = s.min(z.region.end);
        }
        if let Some(rev) = reverse {
            z.region.reverse = rev;
        }
        if loop_mode == Some(0) {
            z.region.loops = None;
        } else if loop_mode.is_some() || loop_start.is_some() || loop_end.is_some() {
            let prev = z.region.loops.as_deref().and_then(|l| l.first()).copied();
            let mut lp = match loop_mode {
                Some(mode) => Loop {
                    alternating: mode == 2,
                    until_release: mode == 3,
                    ..Loop::default()
                },
                None => prev.unwrap_or_default(),
            };
            let def_start = if loop_mode.is_some() {
                0
            } else {
                prev.map_or(0, |l| l.start)
            };
            let def_end = if loop_mode.is_some() {
                z.region.end
            } else {
                prev.map_or(z.region.end, |l| l.end)
            };
            lp.start = loop_start.unwrap_or(def_start).min(z.region.end);
            lp.end = loop_end.unwrap_or(def_end).min(z.region.end);
            if lp.end > lp.start {
                z.region.loops = Some(vec![lp].into());
            }
        }
    }
    (ok, frames, rate)
}

mod fx;
use fx::{apply_effect_chain, apply_effect_param, mark_effect_target_dirty, probe_wav_cues};

#[cfg(test)]
mod tests {
    use super::*;
    use kontra_stream::{BlobKey, Encoding, MemSource, SampleFmt, Store, StoreConfig};

    fn test_plan() -> Plan {
        let mut store = Store::new(StoreConfig::DEFAULT).expect("store");
        let fmt = SampleFmt {
            encoding: Encoding::F32,
            channels: 1,
        };
        let bytes = vec![0u8; 64 * 4];
        let sample = store
            .load(
                &BlobKey {
                    file: "tune_test".into(),
                    offset: 0,
                    fmt,
                },
                Arc::new(MemSource::new(fmt, bytes)),
                64,
                std::slice::from_ref(&(0..64)),
            )
            .expect("load test sample");
        let region = Region {
            mix: None,
            table: None,
            sample,
            start: 0,
            end: 64,
            loops: Default::default(),
            reverse: false,
        };
        let mut z = Zone::new(region, 60, 48_000);
        z.group = 0;
        z.slot = 0;
        Plan::new(vec![z], 16)
    }

    #[test]
    fn osc_coarse_tune_preserves_fine_tune_and_vice_versa() {
        let mut plan = test_plan();
        let mut mutes = ZoneMuteState::default();
        apply_osc_param(&mut plan, &mut mutes, 0, 0, OscParamKind::FineTune, 25.0);
        assert!((plan.zones[0].tune - 0.25).abs() < 1e-9);

        apply_osc_param(&mut plan, &mut mutes, 0, 0, OscParamKind::CoarseTune, 5.0);
        assert!(
            (plan.zones[0].tune - 5.25).abs() < 1e-9,
            "CoarseTune=5 must preserve FineTune=+25c, got {}",
            plan.zones[0].tune
        );

        apply_osc_param(&mut plan, &mut mutes, 0, 0, OscParamKind::FineTune, -15.0);
        assert!(
            (plan.zones[0].tune - 4.85).abs() < 1e-9,
            "FineTune=-15c must preserve CoarseTune=5, got {}",
            plan.zones[0].tune
        );

        apply_osc_param(&mut plan, &mut mutes, 0, 0, OscParamKind::CoarseTune, -3.0);
        assert!(
            (plan.zones[0].tune - (-3.15)).abs() < 1e-9,
            "CoarseTune=-3 must preserve FineTune=-15c, got {}",
            plan.zones[0].tune
        );
    }

    #[test]
    fn keygroup_coarse_tune_preserves_fine_tune_and_vice_versa() {
        let mut plan = test_plan();
        let mut mutes = ZoneMuteState::default();
        apply_keygroup_param(&mut plan, &mut mutes, 0, KeygroupParamKind::FineTune, -20.0);
        assert!((plan.zones[0].tune - (-0.20)).abs() < 1e-9);

        apply_keygroup_param(&mut plan, &mut mutes, 0, KeygroupParamKind::CoarseTune, 7.0);
        assert!(
            (plan.zones[0].tune - 6.80).abs() < 1e-9,
            "Keygroup CoarseTune=7 must preserve FineTune=-20c, got {}",
            plan.zones[0].tune
        );
    }

    #[test]
    fn osc_and_keygroup_mute_bypass_preserve_non_unity_gain() {
        let mut plan = test_plan();
        let mut mutes = ZoneMuteState::default();
        plan.zones[0].gain = 0.35;

        // Osc Mute -> Unmute restores 0.35 instead of clobbering to 1.0.
        apply_osc_param(&mut plan, &mut mutes, 0, 0, OscParamKind::Mute, 1.0);
        assert_eq!(plan.zones[0].gain, 0.0);
        apply_osc_param(&mut plan, &mut mutes, 0, 0, OscParamKind::Mute, 0.0);
        assert!((plan.zones[0].gain - 0.35).abs() < 1e-6);

        // Composed Osc Bypass + Keygroup Mute + Gain update while muted.
        apply_osc_param(&mut plan, &mut mutes, 0, 0, OscParamKind::Bypass, 1.0);
        apply_keygroup_param(&mut plan, &mut mutes, 0, KeygroupParamKind::Mute, 1.0);
        apply_keygroup_param(&mut plan, &mut mutes, 0, KeygroupParamKind::Gain, 0.62);
        assert_eq!(plan.zones[0].gain, 0.0);

        // Clearing only Osc Bypass keeps zone silent while Keygroup Mute is active.
        apply_osc_param(&mut plan, &mut mutes, 0, 0, OscParamKind::Bypass, 0.0);
        assert_eq!(plan.zones[0].gain, 0.0);

        // Clearing Keygroup Mute restores the updated 0.62 gain.
        apply_keygroup_param(&mut plan, &mut mutes, 0, KeygroupParamKind::Mute, 0.0);
        assert!((plan.zones[0].gain - 0.62).abs() < 1e-6);
    }
}
