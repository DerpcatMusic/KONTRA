//! EQ bands and filters on summed audio. A section with fixed settings is
//! linear and time invariant, so it commutes with each voice's gain matrix:
//! voices whose groups carry the same sections on the same bus share one
//! chain, run once per span instead of once per voice. Bus and instrument
//! racks filter their own sums.
//!
//! A script, UI or editor write after init moves a group's inserts: at the
//! next span the group's own chain follows it in place, and a group on a
//! shared chain moves to its private chain (built at load) and follows there,
//! so groups nothing moves keep sharing. Inserts a route moves, and those up
//! to a group's last drive effect, run on each voice instead (voice_rack.rs).

use std::sync::Arc;

use kontra_ir as ir;

use kontra_effects::summed::{sounds, summed};

use crate::{Engine, MAX_SPAN, group_racks};

use crate::racks::Rack;
pub(crate) use kontra_racks::chain::{Chain, on_bus};

/// The most private chains one instrument builds for its shared groups: a
/// sanity ceiling (about 10 MB) far past the largest library's groups.
const PRIVATE_CHAINS: usize = 4096;

/// Pre-built summed filter chains and per-group routing indices.
pub(crate) struct BuiltChains {
    pub(crate) group_split: Box<[Option<usize>]>,
    pub(crate) chains: Vec<Chain>,
    pub(crate) group_chain: Box<[Option<u16>]>,
    pub(crate) group_private: Box<[Option<u16>]>,
    pub(crate) group_moved: Box<[bool]>,
}

/// Builds the summed filter chains and private spares for `groups` given their
/// pre-built per-voice `voice_units`. Runs off the audio thread.
pub(crate) fn build_chains_for(
    groups: &[crate::Group],
    voice_units: &[Arc<[crate::voice_rack::Unit]>],
    impulses: &[Option<crate::Response>],
    bus_count: usize,
    has_graph: bool,
    rate: u32,
) -> BuiltChains {
    let group_split: Box<[Option<usize>]> = groups
        .iter()
        .zip(voice_units)
        .map(|(g, units)| group_racks::split(g, units))
        .collect();
    let shared: Vec<Vec<(u8, ir::Effect)>> = groups
        .iter()
        .zip(voice_units)
        .zip(&group_split)
        .map(|((g, units), split)| {
            let per_voice = |n: usize| units.iter().any(|u| usize::from(u.insert) == n);
            (g.inserts.iter().enumerate())
                // The group's rack runs those from the split on.
                .take(split.unwrap_or(usize::MAX))
                .filter(|&(n, _)| !per_voice(n))
                .filter_map(|(n, e)| Some((u8::try_from(n).ok()?, e.clone()?)))
                .filter(|(_, e)| summed(e))
                .collect()
        })
        .collect();
    let mut chains: Vec<Chain> = Vec::new();
    let group_chain: Box<[Option<u16>]> = (0..groups.len())
        .map(|g| {
            let sections = shared.get(g)?.clone();
            let split = group_split.get(g).copied().flatten();
            if !sections.iter().any(|(_, e)| sounds(e)) && split.is_none() {
                return None;
            }
            if has_graph {
                // In graph mode every group with inserts owns a dedicated chain
                // feeding `group_mix[g]` (`bus = usize::MAX`), so groups stay
                // isolated before `GroupInput { group: g }` and `effect_mut`
                // updates follow in place.
                let group = split.zip(groups.get(g)).map(|(from, group)| {
                    let slots = group_racks::slots(group, from);
                    (g, Rack::new(&slots, rate, impulses))
                });
                let mut chain = Chain::new(usize::MAX, sections, group, rate);
                chain.graph_group = Some(g);
                chain.to_graph_group = true;
                chains.push(chain);
                return u16::try_from(chains.len() - 1).ok();
            }
            let bus = groups.get(g).map_or(0, |g| g.bus);
            let own = split.map(|_| g);
            let at = chains
                .iter()
                .position(|c| c.bus == bus && c.sections == sections && c.owner() == own)
                .unwrap_or_else(|| {
                    let group = split.zip(groups.get(g)).map(|(from, group)| {
                        let slots = group_racks::slots(group, from);
                        (g, Rack::new(&slots, rate, impulses))
                    });
                    chains.push(Chain::new(bus, sections, group, rate));
                    chains.len() - 1
                });
            u16::try_from(at).ok()
        })
        .collect();
    // A twin of each chain on every other bus, so a script that moves a
    // group (or redirects a note) to another bus allocates nothing on the audio thread.
    for n in 0..chains.len() {
        let Some((sections, own, graph_group)) = chains
            .get(n)
            .map(|c| (c.sections.clone(), c.owner(), c.graph_group))
        else {
            continue;
        };
        for bus in 0..bus_count {
            if !chains
                .iter()
                .any(|c| c.bus == bus && c.sections == sections && c.owner() == own)
            {
                let group = own.and_then(|g| {
                    let from = group_split.get(g).copied().flatten()?;
                    let slots = group_racks::slots(groups.get(g)?, from);
                    Some((g, Rack::new(&slots, rate, impulses)))
                });
                let mut twin = Chain::new(bus, sections.clone(), group, rate);
                twin.graph_group = graph_group;
                chains.push(twin);
            }
        }
    }
    // Each group on a shared chain (or none) gets its private one, up to
    // PRIVATE_CHAINS per instrument (about 2.5 KB each), built here at
    // load so a write after init allocates nothing.
    let mut left = PRIVATE_CHAINS;
    let group_private: Box<[Option<u16>]> = (0..groups.len())
        .map(|g| {
            if has_graph {
                return None;
            }
            let sections = shared.get(g).filter(|s| !s.is_empty())?;
            if group_split.get(g).copied().flatten().is_some() {
                return None;
            }
            left = left.checked_sub(1)?;
            let bus = groups.get(g).map_or(0, |g| g.bus);
            let mut chain = Chain::new(bus, sections.clone(), None, rate);
            chain.private = true;
            chains.push(chain);
            u16::try_from(chains.len() - 1).ok()
        })
        .collect();
    let group_moved = vec![false; groups.len()].into();
    BuiltChains {
        group_split,
        chains,
        group_chain,
        group_private,
        group_moved,
    }
}

impl Engine {
    /// One chain per distinct (sections, bus) the zones' groups carry, less
    /// the inserts that run per voice.
    pub(crate) fn build_chains(&mut self) {
        self.build_voice_racks();
        let built = build_chains_for(
            &self.groups,
            &self.voice_units,
            &self.plan.impulses,
            self.buses.len(),
            self.graph_groups(),
            self.rate,
        );
        self.group_split = built.group_split;
        self.chains = built.chains;
        self.group_chain = built.group_chain;
        self.group_private = built.group_private;
        self.group_moved = built.group_moved;
    }

    /// Marks group `g`'s inserts as written: the next span's chains follow.
    pub(crate) fn group_written(&mut self, g: usize) {
        if let Some(moved) = self.group_moved.get_mut(g) {
            *moved = true;
            self.groups_moved = true;
        }
    }

    /// The chains of each group written since the last span follow its
    /// inserts: its own chain (and twins) in place; a group on a shared chain
    /// whose inserts no longer match moves to its private chain first.
    fn follow_groups(&mut self) {
        if !std::mem::take(&mut self.groups_moved) {
            return;
        }
        let (rate, graph_groups) = (self.rate, self.graph_groups());
        for (g, moved) in self.group_moved.iter_mut().enumerate() {
            if !std::mem::take(moved) {
                continue;
            }
            let Some(group) = self.groups.get(g) else {
                continue;
            };
            let inserts = &group.inserts[..];
            // Its own racks take the written slots; they run them every span.
            for chain in &mut self.chains {
                if let Some((owner, rack)) = &mut chain.group
                    && *owner == g
                {
                    for (slot, now) in rack.slots.iter_mut().zip(inserts) {
                        if slot.is_some() {
                            slot.clone_from(now);
                        }
                    }
                }
            }
            if self.group_split.get(g).copied().flatten().is_some() || graph_groups {
                for chain in self.chains.iter_mut().filter(|c| c.owner() == Some(g)) {
                    chain.follow(inserts, rate);
                }
                continue;
            }
            let Some(private) = self.group_private.get(g).copied().flatten() else {
                continue;
            };
            let Some(on) = self.group_chain.get_mut(g) else {
                continue;
            };
            let Some(chain) = self.chains.get_mut(usize::from(private)) else {
                continue;
            };
            // Until taken, the private chain holds the shared one's settings.
            if *on != Some(private) && chain.matches(inserts) {
                continue;
            }
            *on = Some(private);
            chain.follow(inserts, rate);
        }
    }

    /// Renders every voice into its chain or bus mix, then the chains.
    pub(crate) fn render_span(&mut self, len: usize) {
        let timing = self.stage_timing;
        let t_mod = timing.then(std::time::Instant::now);
        if self.now.0.is_multiple_of(MAX_SPAN) {
            self.refresh_timed();
            self.rearm_timers();
        }
        if self.groups_moved {
            self.follow_groups();
        }
        if let Some(t) = t_mod {
            self.stage_ns[1] += u64::try_from(t.elapsed().as_nanos()).unwrap_or(u64::MAX);
        }
        // Clear only buses and groups that held audio in the previous span.
        for b in self.dirty_buses.drain(..) {
            let prev = self.bus_dirty_len.get_mut(b).map_or(0, std::mem::take);
            if prev > 0
                && let Some(mix) = self
                    .buses
                    .get_mut(b)
                    .and_then(|bus| bus.mix.get_mut(..prev))
            {
                mix.fill([0.0; 2]);
            }
        }
        for g in self.dirty_groups.drain(..) {
            let prev = self
                .group_mix_dirty_len
                .get_mut(g)
                .map_or(0, std::mem::take);
            if prev > 0
                && let Some(mix) = self.group_mix.get_mut(g).and_then(|m| m.get_mut(..prev))
            {
                mix.fill([0.0; 2]);
            }
        }
        self.graph_redirected = false;
        let has_graph = self.graph_groups();
        let live_end = self.live_end.min(self.voices.len());
        let can_batch = len > 0 && len <= MAX_SPAN as usize;
        // Bucket 1-stage LP2 (slot 0) and 2-stage LP4 (slot 1) separately so
        // every 4-voice SIMD batch runs homogeneous stage counts.
        let mut lp_batches = [[0usize; 4]; 2];
        let mut lp_lens = [0usize; 2];
        for index in 0..live_end {
            let Some((active, rack_len, zone_idx)) = self
                .voices
                .get(index)
                .map(|s| (s.voice.is_active(), s.rack.len(), s.zone))
            else {
                continue;
            };
            if !active {
                continue;
            }
            let stages = if can_batch && rack_len == 1 {
                self.lp_batch_stages(index, zone_idx)
            } else {
                0
            };
            if let Some(bucket) = usize::from(stages).checked_sub(1)
                && let (Some(batch), Some(count)) =
                    (lp_batches.get_mut(bucket), lp_lens.get_mut(bucket))
            {
                if let Some(slot_idx) = batch.get_mut(*count) {
                    *slot_idx = index;
                    *count += 1;
                }
                if *count == 4 {
                    let full = *batch;
                    *count = 0;
                    self.render_lp2_batch_4(full, len, has_graph);
                }
            } else {
                self.render_voice_scalar(index, len, has_graph);
            }
        }
        for (batch, &count) in lp_batches.iter().zip(&lp_lens) {
            for &index in batch.iter().take(count) {
                self.render_voice_scalar(index, len, has_graph);
            }
        }
        let ended = self
            .voices
            .iter()
            .take(live_end)
            .rposition(|s| s.voice.is_active());
        self.live_end = ended.map_or(0, |i| i + 1);
        let t_chain = timing.then(std::time::Instant::now);
        self.mix_chains(len);
        if let Some(t) = t_chain {
            self.stage_ns[4] += u64::try_from(t.elapsed().as_nanos()).unwrap_or(u64::MAX);
        }
    }

    #[inline]
    fn lp_batch_stages(&self, index: usize, zone_idx: usize) -> u8 {
        let Some(g) = self.plan.zones.get(zone_idx).map(|z| z.group as usize) else {
            return 0;
        };
        if self.has_followers && self.followers.get(g).is_some_and(|fs| !fs.is_empty()) {
            return 0;
        }
        let (Some(slot), Some(group)) = (self.voices.get(index), self.groups.get(g)) else {
            return 0;
        };
        kontra_racks::voice_rack::single_lp_simd_stages(&slot.rack, &group.inserts, group.amp_split)
    }

    /// Resolves the destination chain/bus/group mix buffer for voice `zone` / `note`.
    fn resolve_voice_mix(
        &mut self,
        zone_idx: usize,
        note: Option<crate::NoteRef>,
        len: usize,
        has_graph: bool,
    ) -> Option<&mut [[f32; 2]]> {
        let zone = self.plan.zones.get(zone_idx);
        let redirect = (note.and_then(|n| self.notes.get(n)))
            .and_then(|n| n.redirect)
            .map(usize::from)
            .filter(|&b| b < self.buses.len());
        let bus = redirect.unwrap_or_else(|| zone.map_or(0, |z| crate::plan::bus(&self.groups, z)));
        if has_graph {
            if let Some(target_bus) = redirect {
                self.graph_redirected = true;
                let chain = zone
                    .and_then(|z| self.group_chain.get(z.group as usize).copied().flatten())
                    .and_then(|c| on_bus(&self.chains, usize::from(c), target_bus));
                match chain.and_then(|c| self.chains.get_mut(c)) {
                    Some(chain) => {
                        chain.live = true;
                        chain.mix.get_mut(..len)
                    }
                    None => {
                        mark_dirty(
                            &mut self.bus_dirty_len,
                            &mut self.dirty_buses,
                            target_bus,
                            len,
                        );
                        self.buses
                            .get_mut(target_bus)
                            .and_then(|b| b.mix.get_mut(..len))
                    }
                }
            } else if let Some(g) = zone.map(|z| z.group as usize) {
                let chain = self.group_chain.get(g).copied().flatten();
                match chain.and_then(|c| self.chains.get_mut(usize::from(c))) {
                    Some(chain) => {
                        chain.live = true;
                        chain.mix.get_mut(..len)
                    }
                    None => {
                        mark_dirty(
                            &mut self.group_mix_dirty_len,
                            &mut self.dirty_groups,
                            g,
                            len,
                        );
                        self.group_mix.get_mut(g).and_then(|m| m.get_mut(..len))
                    }
                }
            } else {
                None
            }
        } else {
            let chain =
                zone.and_then(|z| self.group_chain.get(z.group as usize).copied().flatten());
            let chain = chain.and_then(|c| on_bus(&self.chains, usize::from(c), bus));
            match chain.and_then(|c| self.chains.get_mut(c)) {
                Some(chain) => {
                    if chain.private {
                        chain.bus = bus;
                    }
                    chain.live = true;
                    chain.mix.get_mut(..len)
                }
                None => {
                    mark_dirty(&mut self.bus_dirty_len, &mut self.dirty_buses, bus, len);
                    self.buses.get_mut(bus).and_then(|b| b.mix.get_mut(..len))
                }
            }
        }
    }

    /// Renders 4 eligible single-LP2 voices into zero-alloc stack buffers,
    /// batches their 4 SVF filters through 8-wide AVX2+FMA SIMD, and accumulates
    /// each voice into its destination mix buffer.
    fn render_lp2_batch_4(&mut self, batch: [usize; 4], len: usize, has_graph: bool) {
        let timing = self.stage_timing;
        let mut bufs = std::mem::take(&mut self.lp_batch_bufs);
        let t_render = timing.then(std::time::Instant::now);
        for (k, &idx) in batch.iter().enumerate() {
            let (Some(slot), Some(buf)) = (
                self.voices.get_mut(idx),
                bufs.get_mut(k).and_then(|b| b.get_mut(..len)),
            ) else {
                continue;
            };
            buf.fill([0.0; 2]);
            let before = slot.voice.missing_frames();
            slot.voice
                .render(&mut self.voice_scratch, &self.stream, self.now.0, buf);
            self.stats.missing_frames += slot.voice.missing_frames() - before;
        }
        if let Some(t) = t_render {
            self.stage_ns[2] += u64::try_from(t.elapsed().as_nanos()).unwrap_or(u64::MAX);
        }
        let t_filt = timing.then(std::time::Instant::now);
        if let Some([s0, s1, s2, s3]) = split_4_mut(&mut self.voices, batch) {
            let groups = &self.groups;
            let zones = &self.plan.zones;
            let f0 = zones
                .get(s0.zone)
                .and_then(|z| groups.get(z.group as usize))
                .and_then(|g| {
                    kontra_racks::voice_rack::single_lp2_simd_filter(
                        &mut s0.rack,
                        &g.inserts,
                        g.amp_split,
                    )
                });
            let f1 = zones
                .get(s1.zone)
                .and_then(|z| groups.get(z.group as usize))
                .and_then(|g| {
                    kontra_racks::voice_rack::single_lp2_simd_filter(
                        &mut s1.rack,
                        &g.inserts,
                        g.amp_split,
                    )
                });
            let f2 = zones
                .get(s2.zone)
                .and_then(|z| groups.get(z.group as usize))
                .and_then(|g| {
                    kontra_racks::voice_rack::single_lp2_simd_filter(
                        &mut s2.rack,
                        &g.inserts,
                        g.amp_split,
                    )
                });
            let f3 = zones
                .get(s3.zone)
                .and_then(|z| groups.get(z.group as usize))
                .and_then(|g| {
                    kontra_racks::voice_rack::single_lp2_simd_filter(
                        &mut s3.rack,
                        &g.inserts,
                        g.amp_split,
                    )
                });
            if let (Some(f0), Some(f1), Some(f2), Some(f3)) = (f0, f1, f2, f3)
                && let Some([b0, b1, b2, b3]) = bufs
                    .get_mut(..4)
                    .and_then(|s| <&mut [[[f32; 2]; MAX_SPAN as usize]; 4]>::try_from(s).ok())
                && let (Some(b0), Some(b1), Some(b2), Some(b3)) = (
                    b0.get_mut(..len),
                    b1.get_mut(..len),
                    b2.get_mut(..len),
                    b3.get_mut(..len),
                )
            {
                kontra_dsp::filter::Svf::process_4_lp2_batch([f0, f1, f2, f3], [b0, b1, b2, b3]);
            }
        }
        if let Some(t) = t_filt {
            self.stage_ns[3] += u64::try_from(t.elapsed().as_nanos()).unwrap_or(u64::MAX);
        }
        for (k, &idx) in batch.iter().enumerate() {
            let Some((zone_idx, note)) = self.voices.get(idx).map(|s| (s.zone, s.note)) else {
                continue;
            };
            if let (Some(mix), Some(src)) = (
                self.resolve_voice_mix(zone_idx, note, len, has_graph),
                bufs.get(k).and_then(|b| b.get(..len)),
            ) {
                kontra_dsp::core::simd::mix_scaled_stereo(mix, src, 1.0, 1.0);
            }
            #[cfg(feature = "trace")]
            if let Some(slot) = self.voices.get(idx)
                && !slot.voice.is_active()
                && let Some(trace) = &mut self.trace
            {
                crate::trace::voice(
                    trace,
                    self.now.0 + len as u64,
                    idx,
                    slot,
                    crate::VoiceEvent::End,
                );
            }
        }
        self.lp_batch_bufs = bufs;
    }

    fn render_voice_scalar(&mut self, _index: usize, len: usize, has_graph: bool) {
        let timing = self.stage_timing;
        let t_voice = timing.then(std::time::Instant::now);
        let Some((zone_idx, note)) = self.voices.get(_index).map(|s| (s.zone, s.note)) else {
            return;
        };
        let zone = self.plan.zones.get(zone_idx);
        let group = zone.map(|z| z.group as usize);
        let has_followers = self.has_followers
            && group
                .and_then(|g| self.followers.get(g))
                .is_some_and(|fs| !fs.is_empty());
        // Verify destination exists before rendering; borrow it via disjoint field access below.
        let (target_kind, chain_or_bus) = {
            let redirect = (note.and_then(|n| self.notes.get(n)))
                .and_then(|n| n.redirect)
                .map(usize::from)
                .filter(|&b| b < self.buses.len());
            let bus =
                redirect.unwrap_or_else(|| zone.map_or(0, |z| crate::plan::bus(&self.groups, z)));
            if has_graph {
                if let Some(target_bus) = redirect {
                    self.graph_redirected = true;
                    let chain = group
                        .and_then(|g| self.group_chain.get(g).copied().flatten())
                        .and_then(|c| on_bus(&self.chains, usize::from(c), target_bus));
                    match chain {
                        Some(c) => (0u8, c),
                        None => (1u8, target_bus),
                    }
                } else if let Some(g) = group {
                    match self.group_chain.get(g).copied().flatten() {
                        Some(c) => (0u8, usize::from(c)),
                        None => (2u8, g),
                    }
                } else {
                    return;
                }
            } else {
                let chain = group.and_then(|g| self.group_chain.get(g).copied().flatten());
                let chain = chain.and_then(|c| on_bus(&self.chains, usize::from(c), bus));
                match chain {
                    Some(c) => {
                        if let Some(ch) = self.chains.get_mut(c)
                            && ch.private
                        {
                            ch.bus = bus;
                        }
                        (0u8, c)
                    }
                    None => (1u8, bus),
                }
            }
        };
        let mix = match target_kind {
            0 => match self.chains.get_mut(chain_or_bus) {
                Some(chain) => {
                    chain.live = true;
                    chain.mix.get_mut(..len)
                }
                None => None,
            },
            1 => {
                mark_dirty(
                    &mut self.bus_dirty_len,
                    &mut self.dirty_buses,
                    chain_or_bus,
                    len,
                );
                self.buses
                    .get_mut(chain_or_bus)
                    .and_then(|b| b.mix.get_mut(..len))
            }
            _ => {
                mark_dirty(
                    &mut self.group_mix_dirty_len,
                    &mut self.dirty_groups,
                    chain_or_bus,
                    len,
                );
                self.group_mix
                    .get_mut(chain_or_bus)
                    .and_then(|m| m.get_mut(..len))
            }
        };
        let Some(mix) = mix else {
            return;
        };
        let target: &mut [[f32; 2]] =
            if has_followers && let Some(buf) = self.follower_scratch.get_mut(..len) {
                buf.fill([0.0; 2]);
                buf
            } else {
                mix
            };
        let Some(slot) = self.voices.get_mut(_index) else {
            return;
        };
        let before = slot.voice.missing_frames();
        let mut fx_ns: u64 = 0;
        if slot.rack.is_empty() {
            slot.voice
                .render(&mut self.voice_scratch, &self.stream, self.now.0, target);
        } else {
            let (inserts, amp_split) = group
                .and_then(|g| self.groups.get(g))
                .map_or((&[][..], u8::MAX), |g| (&g.inserts[..], g.amp_split));
            let split_at = slot.rack.partition_point(|u| u.insert < amp_split);
            let (pre_rack, post_rack) = slot.rack.split_at_mut(split_at);
            let (spare, rate) = (&mut *self.scratch, self.rate);
            let lines = &mut slot.comb_lines;
            if post_rack.is_empty() {
                slot.voice.render_through(
                    &mut self.voice_scratch,
                    &self.stream,
                    self.now.0,
                    target,
                    |io| {
                        let t_fx = timing.then(std::time::Instant::now);
                        crate::voice_rack::process(pre_rack, inserts, io, spare, lines, rate);
                        if let Some(t) = t_fx {
                            fx_ns += u64::try_from(t.elapsed().as_nanos()).unwrap_or(u64::MAX);
                        }
                    },
                );
            } else {
                slot.voice.render_through_stages(
                    &mut self.voice_scratch,
                    &self.stream,
                    self.now.0,
                    target,
                    |stage, io| match stage {
                        kontra_voice::VoiceStage::PreAmp if !pre_rack.is_empty() => {
                            let t_fx = timing.then(std::time::Instant::now);
                            crate::voice_rack::process(pre_rack, inserts, io, spare, lines, rate);
                            if let Some(t) = t_fx {
                                fx_ns += u64::try_from(t.elapsed().as_nanos()).unwrap_or(u64::MAX);
                            }
                        }
                        kontra_voice::VoiceStage::PostAmp => {
                            let t_fx = timing.then(std::time::Instant::now);
                            crate::voice_rack::process(post_rack, inserts, io, spare, lines, rate);
                            if let Some(t) = t_fx {
                                fx_ns += u64::try_from(t.elapsed().as_nanos()).unwrap_or(u64::MAX);
                            }
                        }
                        _ => {}
                    },
                );
            }
        }
        if has_followers
            && let Some(g) = group
            && let Some(tap) = self.follower_scratch.get(..len)
        {
            if let Some(fs) = self.followers.get_mut(g) {
                for ef in fs.iter_mut() {
                    ef.process(tap);
                }
            }
            kontra_dsp::core::simd::mix_scaled_stereo(mix, tap, 1.0, 1.0);
        }
        self.stats.missing_frames += slot.voice.missing_frames() - before;
        if let Some(t) = t_voice {
            let total_ns = u64::try_from(t.elapsed().as_nanos()).unwrap_or(u64::MAX);
            self.stage_ns[3] += fx_ns;
            self.stage_ns[2] += total_ns.saturating_sub(fx_ns);
        }
        #[cfg(feature = "trace")]
        if !slot.voice.is_active()
            && let Some(trace) = &mut self.trace
        {
            crate::trace::voice(
                trace,
                self.now.0 + len as u64,
                _index,
                slot,
                crate::VoiceEvent::End,
            );
        }
    }

    /// Filters each chain that sounded or still rings, into its bus (or group mix in graph mode).
    pub(crate) fn mix_chains(&mut self, len: usize) {
        let tempo = self.tempo;
        let has_graph = self.graph_groups();
        for chain in &mut self.chains {
            // A group rack may ring on (a reverb's tail): it always runs.
            if !chain.live && chain.group.is_none() && !chain.ringing {
                continue;
            }
            chain.live = false;
            chain.run(len);
            let owner = chain.owner();
            let to_graph_group = chain.to_graph_group;
            let chain_bus = chain.bus;
            let Some(mix) = chain.mix.get_mut(..len) else {
                continue;
            };
            if let Some((_, rack)) = &mut chain.group {
                // A script's writes reached its slots in `follow_groups`.
                rack.process(mix, &mut [], tempo);
            }
            if has_graph && to_graph_group {
                if let Some(g) = owner
                    && let Some(out) = self.group_mix.get_mut(g).and_then(|m| m.get_mut(..len))
                {
                    mark_dirty(
                        &mut self.group_mix_dirty_len,
                        &mut self.dirty_groups,
                        g,
                        len,
                    );
                    kontra_dsp::core::simd::mix_scaled_stereo(out, mix, 1.0, 1.0);
                }
            } else if let Some(out) = self
                .buses
                .get_mut(chain_bus)
                .and_then(|b| b.mix.get_mut(..len))
            {
                if has_graph {
                    self.graph_redirected = true;
                }
                mark_dirty(
                    &mut self.bus_dirty_len,
                    &mut self.dirty_buses,
                    chain_bus,
                    len,
                );
                kontra_dsp::core::simd::mix_scaled_stereo(out, mix, 1.0, 1.0);
            }
            mix.fill([0.0; 2]);
        }
    }
}

impl Engine {
    /// Whether groups enter the audio graph through their own inputs (a
    /// `.kontra` graph) rather than through the instrument buses.
    pub(crate) fn graph_groups(&self) -> bool {
        self.graph.has_group_inputs()
    }
}

/// Records `idx` as dirty up to `len` frames with zero heap allocations.
#[inline]
pub(crate) fn mark_dirty(
    dirty_len: &mut [usize],
    dirty_list: &mut Vec<usize>,
    idx: usize,
    len: usize,
) {
    if let Some(d) = dirty_len.get_mut(idx) {
        if *d == 0 && dirty_list.len() < dirty_list.capacity() {
            dirty_list.push(idx);
        }
        *d = (*d).max(len);
    }
}

/// Safely borrows 4 strictly increasing indices (`i0 < i1 < i2 < i3`) mutably from `slice`.
#[inline]
fn split_4_mut<T>(slice: &mut [T], [i0, i1, i2, i3]: [usize; 4]) -> Option<[&mut T; 4]> {
    let (_, r0) = slice.split_at_mut_checked(i0)?;
    let (v0, r1) = r0.split_first_mut()?;
    let (_, r1) = r1.split_at_mut_checked(i1.checked_sub(i0 + 1)?)?;
    let (v1, r2) = r1.split_first_mut()?;
    let (_, r2) = r2.split_at_mut_checked(i2.checked_sub(i1 + 1)?)?;
    let (v2, r3) = r2.split_first_mut()?;
    let (_, r3) = r3.split_at_mut_checked(i3.checked_sub(i2 + 1)?)?;
    let (v3, _) = r3.split_first_mut()?;
    Some([v0, v1, v2, v3])
}
