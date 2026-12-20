//! Summed EQ/filter chains and 4-voice SIMD filter batching.

use crate::{Engine, MAX_SPAN};
use kontra_ir as ir;
use kontra_racks::bus::build_chains_for;
pub(crate) use kontra_racks::chain::{Chain, on_bus};

const MAX_BATCH_STAGES: usize = 4;
const MAX_BATCH_BUCKETS: usize = 16;

/// One homogeneous stage inside a multi-unit per-voice SIMD batch.
#[derive(Clone, Copy, PartialEq, Eq)]
enum StageTag {
    Lp2,
    Lp4,
    SvfFull1,
    SvfFull2,
    SallenKey,
    ArLp,
    Eq,
    Overdrive(usize),
    Shaper(u8),
    Matrix,
}

/// Whether the batch applies the voice's amp/envelope before FX (`PostOrCommuted`
/// for post-amp chains or pre-amp strictly linear chains) or captures exact
/// pre-amp audio + exact per-sample amp gain (`PreAmpExact` for pre-amp
/// nonlinear/matrix chains).
#[derive(Clone, Copy, PartialEq, Eq)]
enum BatchMode {
    PostOrCommuted,
    PreAmpExact,
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct BatchSig {
    mode: BatchMode,
    len: u8,
    stages: [StageTag; MAX_BATCH_STAGES],
}

#[derive(Clone, Copy)]
struct VoiceBatchPlan {
    sig: BatchSig,
    /// Indices into `slot.rack` for each active stage in `0..sig.len`.
    unit_idx: [u8; MAX_BATCH_STAGES],
}

#[derive(Clone, Copy)]
struct BatchBucket {
    sig: BatchSig,
    voices: [usize; 8],
    unit_idx: [[u8; MAX_BATCH_STAGES]; 8],
    count: usize,
}

impl BatchBucket {
    const EMPTY: Self = Self {
        sig: BatchSig {
            mode: BatchMode::PostOrCommuted,
            len: 0,
            stages: [StageTag::Lp2; MAX_BATCH_STAGES],
        },
        voices: [0; 8],
        unit_idx: [[0; MAX_BATCH_STAGES]; 8],
        count: 0,
    };
}

macro_rules! mix_buf {
    ($e:expr, $kind:expr, $idx:expr, $len:expr) => {
        match $kind {
            0 => $e.chains.get_mut($idx).and_then(|c| {
                c.live = true;
                c.mix.get_mut(..$len)
            }),
            1 => {
                mark_dirty(&mut $e.bus_dirty_len, &mut $e.dirty_buses, $idx, $len);
                $e.buses.get_mut($idx).and_then(|b| b.mix.get_mut(..$len))
            }
            3 => {
                if let Some(d) = $e.aux_dirty.get_mut($idx) {
                    *d = (*d).max($len);
                }
                $e.aux_mix.get_mut($idx).and_then(|b| b.get_mut(..$len))
            }
            4 => {
                $e.direct_bypass_dirty = $e.direct_bypass_dirty.max($len);
                $e.direct_bypass_mix.get_mut(..$len)
            }
            5 => {
                if let Some(d) = $e.direct_stem_dirty.get_mut($idx) {
                    *d = (*d).max($len);
                }
                $e.direct_stem_mix
                    .get_mut($idx)
                    .and_then(|b| b.get_mut(..$len))
            }
            _ => {
                mark_dirty(
                    &mut $e.group_mix_dirty_len,
                    &mut $e.dirty_groups,
                    $idx,
                    $len,
                );
                $e.group_mix.get_mut($idx).and_then(|m| m.get_mut(..$len))
            }
        }
    };
}

impl Engine {
    pub(crate) fn build_chains(&mut self) {
        self.build_voice_racks();
        let b = build_chains_for(
            &self.groups,
            &self.voice_units,
            &self.plan.impulses,
            self.buses.len(),
            self.graph_groups(),
            self.rate,
        );
        (
            self.group_split,
            self.chains,
            self.group_chain,
            self.group_private,
            self.group_moved,
        ) = (
            b.group_split,
            b.chains,
            b.group_chain,
            b.group_private,
            b.group_moved,
        );
        let sparse_cap = (self.chains.len() + self.group_mix.len()).min(512);
        self.voice_pool_scratch.ensure_targets(
            self.buses.len().max(1),
            sparse_cap,
            MAX_SPAN as usize,
        );
    }

    pub(crate) fn group_written(&mut self, g: usize) {
        if let Some(moved) = self.group_moved.get_mut(g) {
            *moved = true;
            self.groups_moved = true;
        }
    }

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
                self.chains
                    .iter_mut()
                    .filter(|c| c.owner() == Some(g))
                    .for_each(|c| c.follow(inserts, rate));
                continue;
            }
            let (Some(private), Some(on)) = (
                self.group_private.get(g).copied().flatten(),
                self.group_chain.get_mut(g),
            ) else {
                continue;
            };
            let Some(chain) = self.chains.get_mut(usize::from(private)) else {
                continue;
            };
            if *on != Some(private) && chain.matches(inserts) {
                continue;
            }
            *on = Some(private);
            chain.follow(inserts, rate);
        }
    }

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
        add_ns(&mut self.stage_ns[1], t_mod);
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
        let (has_graph, live_end) = (self.graph_groups(), self.live_end.min(self.voices.len()));
        let can_batch = len > 0 && len <= MAX_SPAN as usize;
        let ran_parallel = self.try_render_voices_parallel(len, live_end, has_graph, can_batch);
        if !ran_parallel {
            let mut buckets = [BatchBucket::EMPTY; MAX_BATCH_BUCKETS];
            let mut num_buckets = 0usize;
            for index in 0..live_end {
                let Some((true, rack_len, zone_idx)) = self
                    .voices
                    .get(index)
                    .map(|s| (s.voice.is_active(), s.rack.len(), s.zone))
                else {
                    continue;
                };
                let plan = (can_batch && rack_len > 0)
                    .then(|| self.classify_voice_batch(index, zone_idx))
                    .flatten();
                if let Some(plan) = plan {
                    let mut found = None;
                    for (bi, b) in buckets.iter().take(num_buckets).enumerate() {
                        if b.sig == plan.sig {
                            found = Some(bi);
                            break;
                        }
                    }
                    let bi = match found {
                        Some(bi) => Some(bi),
                        None if num_buckets < MAX_BATCH_BUCKETS => {
                            let bi = num_buckets;
                            if let Some(b) = buckets.get_mut(bi) {
                                b.sig = plan.sig;
                                b.count = 0;
                                num_buckets += 1;
                                Some(bi)
                            } else {
                                None
                            }
                        }
                        None => None,
                    };
                    if let Some(bi) = bi
                        && let Some(b) = buckets.get_mut(bi)
                    {
                        let c = b.count;
                        if let (Some(vs), Some(us)) = (b.voices.get_mut(c), b.unit_idx.get_mut(c)) {
                            *vs = index;
                            *us = plan.unit_idx;
                            b.count = c + 1;
                        }
                        if b.count == 8 {
                            let full_voices = b.voices;
                            let full_units = b.unit_idx;
                            let sig = b.sig;
                            b.count = 0;
                            self.render_rack_batch_8(full_voices, full_units, sig, len, has_graph);
                        }
                    } else {
                        self.render_voice_scalar(index, len, has_graph);
                    }
                } else {
                    self.render_voice_scalar(index, len, has_graph);
                }
            }
            for b in buckets.iter().take(num_buckets) {
                let mut off = 0usize;
                if b.count >= 4
                    && let (Some([v0, v1, v2, v3]), Some([u0, u1, u2, u3])) =
                        (b.voices.first_chunk::<4>(), b.unit_idx.first_chunk::<4>())
                {
                    self.render_rack_batch_4(
                        [*v0, *v1, *v2, *v3],
                        [*u0, *u1, *u2, *u3],
                        b.sig,
                        len,
                        has_graph,
                    );
                    off = 4;
                }
                for &index in b.voices.iter().take(b.count).skip(off) {
                    self.render_voice_scalar(index, len, has_graph);
                }
            }
        }
        let mut new_live_end = 0;
        for (i, s) in self.voices.iter_mut().take(live_end).enumerate() {
            if s.voice.is_active() {
                new_live_end = i + 1;
            } else {
                s.note = None;
            }
        }
        self.live_end = new_live_end;
        let t_chain = timing.then(std::time::Instant::now);
        self.mix_chains(len);
        add_ns(&mut self.stage_ns[4], t_chain);
    }

    /// Dispatches disjoint voice chunks across `RtPool` preserving full 8v/4v SIMD batching
    /// inside each chunk, then reduces chunks in strict ascending `0..active_chunks` order.
    fn try_render_voices_parallel(
        &mut self,
        len: usize,
        live_end: usize,
        has_graph: bool,
        can_batch: bool,
    ) -> bool {
        use crate::racks::pool::{self, VOICE_PARALLEL_THRESHOLD};
        if !can_batch
            || self.has_followers
            || self.has_direct_out
            || live_end < VOICE_PARALLEL_THRESHOLD
        {
            return false;
        }
        #[cfg(feature = "trace")]
        if self.trace.is_some() {
            return false;
        }
        let mut first_active = live_end;
        let mut active_count = 0usize;
        for (i, slot) in self.voices.iter().take(live_end).enumerate() {
            if slot.voice.is_active() {
                if first_active == live_end {
                    first_active = i;
                }
                active_count += 1;
            }
        }
        if active_count < VOICE_PARALLEL_THRESHOLD {
            return false;
        }
        let timing = self.stage_timing;
        let t_par = timing.then(std::time::Instant::now);
        let (plan, stream, groups, notes, chains, group_chain, buses_len, now, rate) = (
            &self.plan,
            &self.stream,
            &self.groups,
            &self.notes,
            &self.chains,
            &self.group_chain,
            self.buses.len(),
            self.now.0,
            self.rate,
        );
        let sparse_cap = self.voice_pool_scratch.sparse_cap();
        let need_sparse = !chains.is_empty() || has_graph;
        let sparse_total = chains.len() + self.group_mix.len();
        let Some(span_voices) = self.voices.get_mut(first_active..live_end) else {
            return false;
        };
        let Some(active_chunks) = pool::with_prepared_pool(|rt_pool| {
            const MIN_PER_WORKER: usize = 8;
            let num_chunks = pool::voice_chunk_count(
                rt_pool,
                self.voice_pool_scratch.slots_mut().len(),
                span_voices.len(),
                MIN_PER_WORKER,
            );
            if num_chunks < 2 {
                return 0;
            }
            if need_sparse {
                let max_chunk = span_voices.len().div_ceil(num_chunks);
                if sparse_total > sparse_cap && max_chunk > sparse_cap {
                    return 0;
                }
            }
            // Balance chunks by active voices rather than slot index: released
            // voice slots leave holes, and an index-balanced split can put most
            // of the sounding voices on one worker.
            let mut bounds = [0usize; pool::MAX_SLOTS + 1];
            let mut seen = 0usize;
            let mut next_chunk = 1usize;
            let mut target = (active_count * next_chunk).div_ceil(num_chunks);
            for (i, slot) in span_voices.iter().enumerate() {
                if slot.voice.is_active() {
                    seen += 1;
                }
                while next_chunk < num_chunks && seen >= target {
                    if let Some(b) = bounds.get_mut(next_chunk) {
                        *b = i + 1;
                    }
                    next_chunk += 1;
                    target = (active_count * next_chunk).div_ceil(num_chunks);
                }
            }
            while next_chunk <= num_chunks {
                if let Some(b) = bounds.get_mut(next_chunk) {
                    *b = span_voices.len();
                }
                next_chunk += 1;
            }
            let ctx = VoiceRenderCtx {
                plan,
                stream,
                groups,
                notes,
                chains,
                group_chain,
                buses_len,
                now,
                rate,
                len,
                has_graph,
                can_batch,
            };
            pool::parallel_voice_slices_bounds_with_scratch(
                rt_pool,
                &mut self.voice_pool_scratch,
                span_voices,
                num_chunks,
                &bounds,
                |_chunk, chunk_voices, ws| render_voice_chunk(chunk_voices, &ctx, ws),
            )
        }) else {
            return false;
        };
        if active_chunks == 0 {
            return false;
        }
        // Strict ascending chunk order `0, 1, 2, ...` guarantees 100% deterministic audio.
        for ws in self
            .voice_pool_scratch
            .slots_mut()
            .iter_mut()
            .take(active_chunks)
        {
            self.stats.missing_frames += ws.missing_frames;
            self.graph_redirected |= ws.graph_redirected;
            for bi in ws.dirty_buses.drain(..) {
                let d = ws.bus_dirty_len.get_mut(bi).map_or(0, std::mem::take);
                if d == 0 {
                    continue;
                }
                let active_len = d.min(len);
                if let Some(src) = ws.bus_mix.get_mut(bi).and_then(|b| b.get_mut(..d)) {
                    if let (Some(dst), Some(src_mix)) = (
                        self.buses
                            .get_mut(bi)
                            .and_then(|b| b.mix.get_mut(..active_len)),
                        src.get(..active_len),
                    ) {
                        mark_dirty(
                            &mut self.bus_dirty_len,
                            &mut self.dirty_buses,
                            bi,
                            active_len,
                        );
                        kontra_dsp::core::simd::mix_scaled_stereo(dst, src_mix, 1.0, 1.0);
                    }
                    src.fill([0.0; 2]);
                }
            }
            for (ai, dirty) in ws.aux_dirty.iter_mut().enumerate() {
                let d = std::mem::take(dirty);
                if d == 0 {
                    continue;
                }
                let active_len = d.min(len);
                if let Some(src) = ws.aux_mix.get_mut(ai).and_then(|b| b.get_mut(..d)) {
                    if let (Some(dst), Some(src_mix)) = (
                        self.aux_mix
                            .get_mut(ai)
                            .and_then(|b| b.get_mut(..active_len)),
                        src.get(..active_len),
                    ) {
                        if let Some(ad) = self.aux_dirty.get_mut(ai) {
                            *ad = (*ad).max(active_len);
                        }
                        kontra_dsp::core::simd::mix_scaled_stereo(dst, src_mix, 1.0, 1.0);
                    }
                    src.fill([0.0; 2]);
                }
            }
            let sparse_n = std::mem::take(&mut ws.sparse_len);
            for si in 0..sparse_n {
                let Some(&(kind, idx, d, private_bus)) = ws.sparse_keys.get(si) else {
                    continue;
                };
                if d == 0 {
                    continue;
                }
                let active_len = d.min(len);
                if let Some(src) = ws.sparse_bufs.get_mut(si).and_then(|b| b.get_mut(..d)) {
                    if let Some(src_mix) = src.get(..active_len) {
                        if kind == 0 {
                            if let Some(ch) = self.chains.get_mut(idx) {
                                ch.live = true;
                                if private_bus != usize::MAX && ch.private {
                                    ch.bus = private_bus;
                                }
                                if let Some(dst) = ch.mix.get_mut(..active_len) {
                                    kontra_dsp::core::simd::mix_scaled_stereo(
                                        dst, src_mix, 1.0, 1.0,
                                    );
                                }
                            }
                        } else if let Some(dst) = self
                            .group_mix
                            .get_mut(idx)
                            .and_then(|m| m.get_mut(..active_len))
                        {
                            mark_dirty(
                                &mut self.group_mix_dirty_len,
                                &mut self.dirty_groups,
                                idx,
                                active_len,
                            );
                            kontra_dsp::core::simd::mix_scaled_stereo(dst, src_mix, 1.0, 1.0);
                        }
                    }
                    src.fill([0.0; 2]);
                }
            }
        }
        add_ns(&mut self.stage_ns[2], t_par);
        true
    }

    /// Classifies voice `index`'s active non-bypassed, non-ramping per-voice
    /// insert chain (1..=4 units) into a homogeneous SIMD batch signature.
    #[inline]
    fn classify_voice_batch(&self, index: usize, zone_idx: usize) -> Option<VoiceBatchPlan> {
        let g = self.plan.zones.get(zone_idx).map(|z| z.group as usize)?;
        if self.has_followers
            && self
                .groups
                .get(g)
                .is_some_and(|gr| !gr.followers.is_empty())
        {
            return None;
        }
        #[cfg(feature = "trace")]
        let tracing = self.trace.is_some();
        #[cfg(not(feature = "trace"))]
        let tracing = false;
        classify_voice_batch_slot(self.voices.get(index)?, self.groups.get(g)?, tracing)
    }

    /// Resolves destination `(kind, index)` (`0`=chain, `1`=bus, `2`=group, `3`=aux).
    #[inline]
    fn voice_mix_target(
        &mut self,
        zone_idx: usize,
        note: Option<crate::NoteRef>,
        has_graph: bool,
    ) -> Option<(u8, usize)> {
        let (kind, idx, private_bus, redirected) = resolve_voice_target(
            &self.plan,
            &self.groups,
            &self.notes,
            &self.chains,
            &self.group_chain,
            self.buses.len(),
            zone_idx,
            note,
            has_graph,
        )?;
        if redirected {
            self.graph_redirected = true;
        }
        if kind == 0
            && private_bus != usize::MAX
            && let Some(ch) = self.chains.get_mut(idx)
            && ch.private
        {
            ch.bus = private_bus;
        }
        Some((kind, idx))
    }

    fn render_rack_batch_4(
        &mut self,
        batch: [usize; 4],
        unit_idx: [[u8; MAX_BATCH_STAGES]; 4],
        sig: BatchSig,
        len: usize,
        has_graph: bool,
    ) {
        let timing = self.stage_timing;
        let mut bufs = std::mem::take(&mut self.lp_batch_bufs);
        let mut amp_bufs = if sig.mode == BatchMode::PreAmpExact {
            Some([[[0.0f32; 2]; MAX_SPAN as usize]; 4])
        } else {
            None
        };
        let t_render = timing.then(std::time::Instant::now);
        for (k, &idx) in batch.iter().enumerate() {
            let (Some(slot), Some(buf)) = (
                self.voices.get_mut(idx),
                bufs.get_mut(k).and_then(|b| b.get_mut(..len)),
            ) else {
                continue;
            };
            let before = slot.voice.missing_frames();
            if let Some(amp) = amp_bufs
                .as_mut()
                .and_then(|a| a.get_mut(k))
                .and_then(|b| b.get_mut(..len))
            {
                let mut captured = 0usize;
                slot.voice.render_through(
                    &mut self.voice_scratch,
                    &self.stream,
                    self.now.0,
                    amp,
                    |raw| {
                        let take = raw.len().min(len.saturating_sub(captured));
                        if let (Some(dst), Some(src)) =
                            (buf.get_mut(captured..captured + take), raw.get(..take))
                        {
                            dst.copy_from_slice(src);
                            captured += take;
                        }
                        raw.fill([1.0, 1.0]);
                    },
                );
                if let Some(tail) = buf.get_mut(captured..len) {
                    tail.fill([0.0; 2]);
                }
            } else {
                buf.fill([0.0; 2]);
                slot.voice
                    .render(&mut self.voice_scratch, &self.stream, self.now.0, buf);
            }
            self.stats.missing_frames += slot.voice.missing_frames() - before;
        }
        add_ns(&mut self.stage_ns[2], t_render);

        let t_fx = timing.then(std::time::Instant::now);
        if let Some(mut slots) = split_4_mut(&mut self.voices, batch)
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
            run_batch_stages_4(
                &mut slots,
                [b0, b1, b2, b3],
                &unit_idx,
                sig,
                len,
                &self.groups,
                &self.plan.zones,
            );
        }
        add_ns(&mut self.stage_ns[3], t_fx);

        for (k, &idx) in batch.iter().enumerate() {
            let Some((zone_idx, note)) = self.voices.get(idx).map(|s| (s.zone, s.note)) else {
                continue;
            };
            if let Some((kind, target_idx)) = self.voice_mix_target(zone_idx, note, has_graph)
                && let (Some(mix), Some(src)) = (
                    mix_buf!(self, kind, target_idx, len),
                    bufs.get(k).and_then(|b| b.get(..len)),
                )
            {
                if let Some(amp) = amp_bufs
                    .as_ref()
                    .and_then(|a| a.get(k))
                    .and_then(|b| b.get(..len))
                {
                    mix_amp_stereo(mix, src, amp);
                } else {
                    kontra_dsp::core::simd::mix_scaled_stereo(mix, src, 1.0, 1.0);
                }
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

    fn render_rack_batch_8(
        &mut self,
        batch: [usize; 8],
        unit_idx: [[u8; MAX_BATCH_STAGES]; 8],
        sig: BatchSig,
        len: usize,
        has_graph: bool,
    ) {
        let timing = self.stage_timing;
        let mut bufs = [[[0.0f32; 2]; MAX_SPAN as usize]; 8];
        let mut amp_bufs = if sig.mode == BatchMode::PreAmpExact {
            Some([[[0.0f32; 2]; MAX_SPAN as usize]; 8])
        } else {
            None
        };
        let t_render = timing.then(std::time::Instant::now);
        for (k, &idx) in batch.iter().enumerate() {
            let (Some(slot), Some(buf)) = (
                self.voices.get_mut(idx),
                bufs.get_mut(k).and_then(|b| b.get_mut(..len)),
            ) else {
                continue;
            };
            let before = slot.voice.missing_frames();
            if let Some(amp) = amp_bufs
                .as_mut()
                .and_then(|a| a.get_mut(k))
                .and_then(|b| b.get_mut(..len))
            {
                let mut captured = 0usize;
                slot.voice.render_through(
                    &mut self.voice_scratch,
                    &self.stream,
                    self.now.0,
                    amp,
                    |raw| {
                        let take = raw.len().min(len.saturating_sub(captured));
                        if let (Some(dst), Some(src)) =
                            (buf.get_mut(captured..captured + take), raw.get(..take))
                        {
                            dst.copy_from_slice(src);
                            captured += take;
                        }
                        raw.fill([1.0, 1.0]);
                    },
                );
                if let Some(tail) = buf.get_mut(captured..len) {
                    tail.fill([0.0; 2]);
                }
            } else {
                slot.voice
                    .render(&mut self.voice_scratch, &self.stream, self.now.0, buf);
            }
            self.stats.missing_frames += slot.voice.missing_frames() - before;
        }
        add_ns(&mut self.stage_ns[2], t_render);

        let t_fx = timing.then(std::time::Instant::now);
        if let Some(mut slots) = split_8_mut(&mut self.voices, batch) {
            let [b0, b1, b2, b3, b4, b5, b6, b7] = &mut bufs;
            if let (
                Some(b0),
                Some(b1),
                Some(b2),
                Some(b3),
                Some(b4),
                Some(b5),
                Some(b6),
                Some(b7),
            ) = (
                b0.get_mut(..len),
                b1.get_mut(..len),
                b2.get_mut(..len),
                b3.get_mut(..len),
                b4.get_mut(..len),
                b5.get_mut(..len),
                b6.get_mut(..len),
                b7.get_mut(..len),
            ) {
                run_batch_stages_8(
                    &mut slots,
                    [b0, b1, b2, b3, b4, b5, b6, b7],
                    &unit_idx,
                    sig,
                    len,
                    &self.groups,
                    &self.plan.zones,
                );
            }
        }
        add_ns(&mut self.stage_ns[3], t_fx);

        for (k, &idx) in batch.iter().enumerate() {
            let Some((zone_idx, note)) = self.voices.get(idx).map(|s| (s.zone, s.note)) else {
                continue;
            };
            if let Some((kind, target_idx)) = self.voice_mix_target(zone_idx, note, has_graph)
                && let (Some(mix), Some(src)) = (
                    mix_buf!(self, kind, target_idx, len),
                    bufs.get(k).and_then(|b| b.get(..len)),
                )
            {
                if let Some(amp) = amp_bufs
                    .as_ref()
                    .and_then(|a| a.get(k))
                    .and_then(|b| b.get(..len))
                {
                    mix_amp_stereo(mix, src, amp);
                } else {
                    kontra_dsp::core::simd::mix_scaled_stereo(mix, src, 1.0, 1.0);
                }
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
    }

    fn render_voice_scalar(&mut self, _index: usize, len: usize, has_graph: bool) {
        let timing = self.stage_timing;
        let t_voice = timing.then(std::time::Instant::now);
        let Some((zone_idx, note)) = self.voices.get(_index).map(|s| (s.zone, s.note)) else {
            return;
        };
        let group = self.plan.zones.get(zone_idx).map(|z| z.group as usize);
        let has_followers = self.has_followers
            && group
                .and_then(|g| self.groups.get(g))
                .is_some_and(|gr| !gr.followers.is_empty());
        let Some((target_kind, chain_or_bus)) = self.voice_mix_target(zone_idx, note, has_graph)
        else {
            return;
        };
        let Some(mix) = mix_buf!(self, target_kind, chain_or_bus, len) else {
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
            let mut run_fx = |rack: &mut [crate::voice_rack::Unit], io: &mut [[f32; 2]]| {
                let t_fx = timing.then(std::time::Instant::now);
                crate::voice_rack::process(rack, inserts, io, spare, lines, rate);
                if let Some(t) = t_fx {
                    fx_ns += u64::try_from(t.elapsed().as_nanos()).unwrap_or(u64::MAX);
                }
            };
            if post_rack.is_empty() {
                slot.voice.render_through(
                    &mut self.voice_scratch,
                    &self.stream,
                    self.now.0,
                    target,
                    |io| run_fx(pre_rack, io),
                );
            } else {
                slot.voice.render_through_stages(
                    &mut self.voice_scratch,
                    &self.stream,
                    self.now.0,
                    target,
                    |stage, io| match stage {
                        kontra_voice::VoiceStage::PreAmp if !pre_rack.is_empty() => {
                            run_fx(pre_rack, io)
                        }
                        kontra_voice::VoiceStage::PostAmp => run_fx(post_rack, io),
                        _ => {}
                    },
                );
            }
        }
        if has_followers
            && let Some(g) = group
            && let Some(n_ef) = self.groups.get(g).map(|gr| gr.followers.len())
            && let Some(tap) = self.follower_scratch.get(..len)
        {
            for (ef, val) in slot
                .followers
                .iter_mut()
                .zip(slot.follower_vals.iter_mut())
                .take(n_ef)
            {
                ef.process(tap);
                *val = ef.value();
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

    pub(crate) fn mix_chains(&mut self, len: usize) {
        for (tap, send) in self.taps.iter_mut().zip(self.sends.iter()) {
            if send.active()
                && let Some(slice) = tap.get_mut(..len)
            {
                slice.fill([0.0; 2]);
            }
        }
        let (tempo, has_graph) = (self.tempo, self.graph_groups());
        let taps_needed = self.chains.iter().any(|c| {
            c.group
                .as_ref()
                .is_some_and(|(_, rack)| rack.touches_taps())
        });
        if !taps_needed
            && crate::racks::pool::with_prepared_pool(|rt_pool| {
                rt_pool.parallel_for_mut(&mut self.chains, 4, |_i, chain| {
                    chain.ran = false;
                    if !chain.live && !chain.ringing {
                        match &mut chain.group {
                            None => return,
                            Some((_, rack)) if rack.is_asleep() => {
                                rack.tick_asleep(len);
                                return;
                            }
                            Some(_) => {}
                        }
                    }
                    chain.live = false;
                    chain.run(len);
                    let Chain { mix, group, .. } = chain;
                    if let Some((_, rack)) = group.as_mut()
                        && let Some(io) = mix.get_mut(..len)
                    {
                        rack.process(io, &mut [], tempo);
                    }
                    chain.ran = true;
                });
            })
            .is_some()
        {
            // Group chains are independent until their finished sums are
            // folded into the mixer buses/groups. Run the filters and group
            // racks across the prepared RT pool, then mix deterministically in
            // chain order; no group rack writes a shared send tap here.
            for chain in &mut self.chains {
                if !chain.ran {
                    continue;
                }
                chain.ran = false;
                let (owner, to_graph_group, chain_bus, direct_out) = (
                    chain.owner(),
                    chain.to_graph_group,
                    chain.bus,
                    chain.direct_out,
                );
                let Some(mix) = chain.mix.get_mut(..len) else {
                    continue;
                };
                if let Some(direct) = direct_out {
                    if direct > 0
                        && let Some(stem) = usize::from(direct - 1).checked_sub(0)
                        && let Some(out) = self
                            .direct_stem_mix
                            .get_mut(stem)
                            .and_then(|b| b.get_mut(..len))
                    {
                        if let Some(d) = self.direct_stem_dirty.get_mut(stem) {
                            *d = (*d).max(len);
                        }
                        kontra_dsp::core::simd::mix_scaled_stereo(out, mix, 1.0, 1.0);
                    } else if let Some(out) = self.direct_bypass_mix.get_mut(..len) {
                        self.direct_bypass_dirty = self.direct_bypass_dirty.max(len);
                        kontra_dsp::core::simd::mix_scaled_stereo(out, mix, 1.0, 1.0);
                    }
                } else if has_graph && to_graph_group {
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
            return;
        }
        // A group rack carrying a send tap needs the shared tap slice; keep
        // the serial path for that case.
        for chain in &mut self.chains {
            chain.ran = false;
            if !chain.live && !chain.ringing {
                match &mut chain.group {
                    None => continue,
                    Some((_, rack)) if rack.is_asleep() => {
                        rack.tick_asleep(len);
                        continue;
                    }
                    Some(_) => {}
                }
            }
            chain.live = false;
            chain.run(len);
            let (owner, to_graph_group, chain_bus) =
                (chain.owner(), chain.to_graph_group, chain.bus);
            let Some(mix) = chain.mix.get_mut(..len) else {
                continue;
            };
            if let Some((_, rack)) = &mut chain.group {
                rack.process(mix, &mut self.taps, tempo);
            }
            if let Some(direct) = chain.direct_out {
                if direct > 0
                    && let Some(stem) = usize::from(direct - 1).checked_sub(0)
                    && let Some(out) = self
                        .direct_stem_mix
                        .get_mut(stem)
                        .and_then(|b| b.get_mut(..len))
                {
                    if let Some(d) = self.direct_stem_dirty.get_mut(stem) {
                        *d = (*d).max(len);
                    }
                    kontra_dsp::core::simd::mix_scaled_stereo(out, mix, 1.0, 1.0);
                } else if let Some(out) = self.direct_bypass_mix.get_mut(..len) {
                    self.direct_bypass_dirty = self.direct_bypass_dirty.max(len);
                    kontra_dsp::core::simd::mix_scaled_stereo(out, mix, 1.0, 1.0);
                }
            } else if has_graph && to_graph_group {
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

    pub(crate) fn graph_groups(&self) -> bool {
        self.graph.has_group_inputs()
    }
}

#[inline]
fn add_ns(slot: &mut u64, t: Option<std::time::Instant>) {
    if let Some(t) = t {
        *slot += u64::try_from(t.elapsed().as_nanos()).unwrap_or(u64::MAX);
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

/// Safely borrows 8 strictly increasing indices (`i0 < ... < i7`) mutably from `slice`.
#[inline]
fn split_8_mut<T>(
    slice: &mut [T],
    [i0, i1, i2, i3, i4, i5, i6, i7]: [usize; 8],
) -> Option<[&mut T; 8]> {
    let (_, r0) = slice.split_at_mut_checked(i0)?;
    let (v0, r1) = r0.split_first_mut()?;
    let (_, r1) = r1.split_at_mut_checked(i1.checked_sub(i0 + 1)?)?;
    let (v1, r2) = r1.split_first_mut()?;
    let (_, r2) = r2.split_at_mut_checked(i2.checked_sub(i1 + 1)?)?;
    let (v2, r3) = r2.split_first_mut()?;
    let (_, r3) = r3.split_at_mut_checked(i3.checked_sub(i2 + 1)?)?;
    let (v3, r4) = r3.split_first_mut()?;
    let (_, r4) = r4.split_at_mut_checked(i4.checked_sub(i3 + 1)?)?;
    let (v4, r5) = r4.split_first_mut()?;
    let (_, r5) = r5.split_at_mut_checked(i5.checked_sub(i4 + 1)?)?;
    let (v5, r6) = r5.split_first_mut()?;
    let (_, r6) = r6.split_at_mut_checked(i6.checked_sub(i5 + 1)?)?;
    let (v6, r7) = r6.split_first_mut()?;
    let (_, r7) = r7.split_at_mut_checked(i7.checked_sub(i6 + 1)?)?;
    let (v7, _) = r7.split_first_mut()?;
    Some([v0, v1, v2, v3, v4, v5, v6, v7])
}

macro_rules! define_run_batch_stages {
    ($fn_name:ident, $n:expr, $lp2:ident, $full:ident, $sk:ident, $ar:ident, $eq:ident, $od:ident, $sh:ident, [$($k:tt => $s:ident, $i:ident, $v:ident);+]) => {
        #[inline]
        fn $fn_name(
            slots: &mut [&mut crate::Slot; $n],
            mut io: [&mut [[f32; 2]]; $n],
            unit_idx: &[[u8; MAX_BATCH_STAGES]; $n],
            sig: BatchSig,
            len: usize,
            groups: &[crate::Group],
            zones: &[crate::plan::Zone],
        ) {
            for s in 0..usize::from(sig.len) {
                let Some(&tag) = sig.stages.get(s) else { break };
                let uidxs = std::array::from_fn::<usize, $n, _>(|k| {
                    usize::from(unit_idx.get(k).and_then(|u| u.get(s)).copied().unwrap_or(0))
                });
                let effects = std::array::from_fn::<Option<&ir::Effect>, $n, _>(|k| {
                    let slot = slots.get(k)?;
                    let g = zones.get(slot.zone).map(|z| z.group as usize)?;
                    let u = slot.rack.get(*uidxs.get(k)?)?;
                    groups.get(g)?.inserts.get(usize::from(u.insert))?.as_ref()
                });
                let is_drive = matches!(tag, StageTag::Overdrive(_) | StageTag::Shaper(_));
                let mut dry_bufs = (is_drive && effects.iter().any(|e| e.is_some_and(|ef| ef.dry != 0.0)))
                    .then(|| [[[0.0f32; 2]; MAX_SPAN as usize]; $n]);
                if let Some(drys) = dry_bufs.as_mut() {
                    for ((eff, src), dry) in effects.iter().zip(io.iter()).zip(drys.iter_mut()) {
                        if let (Some(e), Some(dst)) = (eff, dry.get_mut(..len)) && e.dry != 0.0 {
                            dst.copy_from_slice(src);
                        }
                    }
                }
                let [$($s),+] = slots;
                let [$($i),+] = &mut io;
                match tag {
                    StageTag::Lp2 | StageTag::Lp4 => {
                        if let ($(Some(crate::voice_rack::Kind::Filter($v))),+) = ($($s.rack.get_mut(uidxs[$k]).map(|u| &mut u.kind)),+) {
                            kontra_dsp::filter::Svf::$lp2([$($v),+], [$(&mut *$i),+]);
                        }
                    }
                    StageTag::SvfFull1 | StageTag::SvfFull2 => {
                        if let ($(Some(crate::voice_rack::Kind::Filter($v))),+) = ($($s.rack.get_mut(uidxs[$k]).map(|u| &mut u.kind)),+) {
                            kontra_dsp::filter::Svf::$full([$($v),+], [$(&mut *$i),+]);
                        }
                    }
                    StageTag::SallenKey => {
                        if let ($(Some(crate::voice_rack::Kind::Filter($v))),+) = ($($s.rack.get_mut(uidxs[$k]).map(|u| &mut u.kind)),+) {
                            kontra_dsp::filter::Svf::$sk([$($v),+], [$(&mut *$i),+]);
                        }
                    }
                    StageTag::ArLp => {
                        if let ($(Some(crate::voice_rack::Kind::Filter($v))),+) = ($($s.rack.get_mut(uidxs[$k]).map(|u| &mut u.kind)),+) {
                            kontra_dsp::filter::Svf::$ar([$($v),+], [$(&mut *$i),+]);
                        }
                    }
                    StageTag::Eq => {
                        if let ($(Some(crate::voice_rack::Kind::Eq($v))),+) = ($($s.rack.get_mut(uidxs[$k]).map(|u| &mut u.kind)),+) {
                            kontra_racks::voice_rack::FastVoiceEq::$eq([$($v),+], [$(&mut *$i),+]);
                        }
                    }
                    StageTag::Overdrive(_) => {
                        if let ($(Some(crate::voice_rack::Kind::Overdrive($v))),+) = ($($s.rack.get_mut(uidxs[$k]).map(|u| &mut u.kind)),+) {
                            kontra_dsp::drive::Overdrive::$od([$($v),+], [$(&mut *$i),+]);
                        }
                    }
                    StageTag::Shaper(_) => {
                        if let ($(Some(crate::voice_rack::Kind::Shaper($v))),+) = ($($s.rack.get_mut(uidxs[$k]).map(|u| &mut u.kind)),+) {
                            kontra_dsp::drive::Core::$sh([$($v),+], [$(&mut *$i),+]);
                        }
                    }
                    StageTag::Matrix => {
                        for (buf, eff) in [$($i),+].into_iter().zip(effects) {
                            if let Some(e) = eff { apply_matrix_buf(buf, e); }
                        }
                    }
                }
                if is_drive {
                    for (k, (buf, eff)) in io.iter_mut().zip(effects).enumerate() {
                        if let Some(e) = eff {
                            let dry = dry_bufs
                                .as_ref()
                                .and_then(|d| d.get(k))
                                .and_then(|b| b.get(..len))
                                .unwrap_or_default();
                            apply_drive_out_dry(buf, e, dry);
                        }
                    }
                }
            }
        }
    };
}

define_run_batch_stages!(
    run_batch_stages_4, 4,
    process_4_lp2_batch, process_4_full_batch, process_4_sallen_key_batch, process_4_ar_lp_batch,
    process_4_batch, process_batch_4, process_batch_4,
    [0 => s0, i0, v0; 1 => s1, i1, v1; 2 => s2, i2, v2; 3 => s3, i3, v3]
);

define_run_batch_stages!(
    run_batch_stages_8, 8,
    process_8_lp2_batch, process_8_full_batch, process_8_sallen_key_batch, process_8_ar_lp_batch,
    process_8_batch, process_batch_8, process_batch_8,
    [0 => s0, i0, v0; 1 => s1, i1, v1; 2 => s2, i2, v2; 3 => s3, i3, v3;
     4 => s4, i4, v4; 5 => s5, i5, v5; 6 => s6, i6, v6; 7 => s7, i7, v7]
);

#[inline]
fn apply_matrix_buf(io: &mut [[f32; 2]], e: &ir::Effect) {
    let [[ll, lr], [rl, rr]] = kontra_effects::matrix::matrix(e);
    if lr == 0.0 && rl == 0.0 {
        if ll == 1.0 && rr == 1.0 {
            return;
        }
        let (chunks, rem) = io.as_chunks_mut::<4>();
        for blk in chunks {
            for f in blk {
                f[0] = f[0].algebraic_mul(ll);
                f[1] = f[1].algebraic_mul(rr);
            }
        }
        for f in rem {
            f[0] = f[0].algebraic_mul(ll);
            f[1] = f[1].algebraic_mul(rr);
        }
    } else {
        for [l, r] in io.iter_mut() {
            let (in_l, in_r) = (*l, *r);
            *l = ll.algebraic_mul(in_l).algebraic_add(lr.algebraic_mul(in_r));
            *r = rl.algebraic_mul(in_l).algebraic_add(rr.algebraic_mul(in_r));
        }
    }
}

#[inline]
fn apply_drive_out_dry(io: &mut [[f32; 2]], e: &ir::Effect, dry: &[[f32; 2]]) {
    if e.output != 1.0 {
        let out_g = e.output;
        let (chunks, rem) = io.as_flattened_mut().as_chunks_mut::<8>();
        for c in chunks {
            for x in c {
                *x = x.algebraic_mul(out_g);
            }
        }
        for x in rem {
            *x = x.algebraic_mul(out_g);
        }
    }
    if e.dry != 0.0 && !dry.is_empty() {
        kontra_dsp::core::simd::mix_scaled_stereo(io, dry, e.dry, e.dry);
    }
}

#[inline]
fn mix_amp_stereo(dst: &mut [[f32; 2]], src: &[[f32; 2]], amp: &[[f32; 2]]) {
    let (d_chunks, d_rem) = dst.as_chunks_mut::<4>();
    let (s_chunks, s_rem) = src.as_chunks::<4>();
    let (a_chunks, a_rem) = amp.as_chunks::<4>();
    for ((dc, sc), ac) in d_chunks.iter_mut().zip(s_chunks).zip(a_chunks) {
        for ((d, s), a) in dc.iter_mut().zip(sc).zip(ac) {
            d[0] = d[0].algebraic_add(s[0].algebraic_mul(a[0]));
            d[1] = d[1].algebraic_add(s[1].algebraic_mul(a[1]));
        }
    }
    for ((d, s), a) in d_rem.iter_mut().zip(s_rem).zip(a_rem) {
        d[0] = d[0].algebraic_add(s[0].algebraic_mul(a[0]));
        d[1] = d[1].algebraic_add(s[1].algebraic_mul(a[1]));
    }
}

struct VoiceRenderCtx<'a> {
    plan: &'a crate::Plan,
    stream: &'a kontra_stream::StreamClient,
    groups: &'a [crate::Group],
    notes: &'a crate::Ledger,
    chains: &'a [Chain],
    group_chain: &'a [Option<u16>],
    buses_len: usize,
    now: u64,
    rate: u32,
    len: usize,
    has_graph: bool,
    can_batch: bool,
}

#[inline]
fn classify_voice_batch_slot(
    slot: &crate::Slot,
    group: &crate::Group,
    tracing: bool,
) -> Option<VoiceBatchPlan> {
    let mut stages = [StageTag::Lp2; MAX_BATCH_STAGES];
    let mut unit_idx = [0u8; MAX_BATCH_STAGES];
    let mut count = 0usize;
    let mut any_pre = false;
    let mut any_post = false;

    for (idx, u) in slot.rack.iter().enumerate() {
        let Some(e) = group
            .inserts
            .get(usize::from(u.insert))
            .and_then(Option::as_ref)
        else {
            continue;
        };
        if e.bypass {
            continue;
        }
        if u.ramp.as_ref().is_some_and(|r| r.at < r.len) {
            return None;
        }
        if count >= MAX_BATCH_STAGES {
            return None;
        }
        let is_post = u.insert >= group.amp_split;
        any_post |= is_post;
        any_pre |= !is_post;
        if any_pre && any_post {
            return None;
        }
        let tag = match &u.kind {
            crate::voice_rack::Kind::Filter(svf) => match svf.lp_simd_stages() {
                1 => StageTag::Lp2,
                2 => StageTag::Lp4,
                _ => match svf.full_simd_stages() {
                    1 => StageTag::SvfFull1,
                    2 => StageTag::SvfFull2,
                    _ if svf.is_sallen_key_simd_eligible() => StageTag::SallenKey,
                    _ if svf.is_ar_lp_simd_eligible() => StageTag::ArLp,
                    _ => return None,
                },
            },
            crate::voice_rack::Kind::Eq(_) => StageTag::Eq,
            crate::voice_rack::Kind::Overdrive(od) => {
                if !od.is_batch_ready() {
                    return None;
                }
                let cid = od.curve_id();
                if cid == 0 {
                    return None;
                }
                StageTag::Overdrive(cid)
            }
            crate::voice_rack::Kind::Shaper(core) => {
                if !u.outer.is_empty()
                    || matches!(
                        e.kind,
                        ir::EffectKind::Shaper(ir::Shaper {
                            curve: ir::DriveCurve::MonoTable { .. },
                            ..
                        })
                    )
                {
                    return None;
                }
                let btag = core.simd_batch_tag();
                if btag == 0 {
                    return None;
                }
                StageTag::Shaper(btag)
            }
            crate::voice_rack::Kind::Matrix => StageTag::Matrix,
            _ => return None,
        };
        if let (Some(st), Some(ui)) = (stages.get_mut(count), unit_idx.get_mut(count)) {
            *st = tag;
            *ui = u8::try_from(idx).ok()?;
            count += 1;
        }
    }
    if count == 0 {
        return None;
    }
    let mode = if any_post {
        BatchMode::PostOrCommuted
    } else {
        if tracing || slot.voice.is_ending() || slot.voice.is_culled() {
            return None;
        }
        let cur = slot.voice.current_gain();
        let tgt = slot.voice.target_gain();
        let diag = cur[0][1] == 0.0 && cur[1][0] == 0.0 && tgt[0][1] == 0.0 && tgt[1][0] == 0.0;
        let cur_live = cur[0][0].abs() >= 2e-7 || cur[1][1].abs() >= 2e-7;
        let tgt_live = tgt[0][0].abs() >= 2e-7 || tgt[1][1].abs() >= 2e-7;
        if !diag || (!cur_live && tgt_live) {
            return None;
        }
        BatchMode::PreAmpExact
    };
    Some(VoiceBatchPlan {
        sig: BatchSig {
            mode,
            len: u8::try_from(count).ok()?,
            stages,
        },
        unit_idx,
    })
}

/// Pure read-only routing resolver returning `(kind, target_idx, private_bus_or_max, graph_redirected)`.
#[inline]
#[allow(clippy::too_many_arguments)]
fn resolve_voice_target(
    plan: &crate::Plan,
    groups: &[crate::Group],
    notes: &crate::Ledger,
    chains: &[Chain],
    group_chain: &[Option<u16>],
    buses_len: usize,
    zone_idx: usize,
    note: Option<crate::NoteRef>,
    has_graph: bool,
) -> Option<(u8, usize, usize, bool)> {
    let zone = plan.zones.get(zone_idx);
    let group = zone.map(|z| z.group as usize);
    let raw_redirect = note.and_then(|n| notes.get(n)).and_then(|n| n.redirect);
    if let Some(r) = raw_redirect
        && r & crate::AUX_REDIRECT_BIT != 0
    {
        return Some((
            3,
            usize::from(r & !crate::AUX_REDIRECT_BIT),
            usize::MAX,
            false,
        ));
    }
    let redirect = raw_redirect.map(usize::from).filter(|&b| b < buses_len);
    let grp_chain = group.and_then(|g| group_chain.get(g).copied().flatten());
    if redirect.is_none()
        && let Some(direct) = group.and_then(|g| groups.get(g)).and_then(|g| g.direct_out)
    {
        if let Some(c) = grp_chain
            && chains
                .get(usize::from(c))
                .is_some_and(|ch| ch.direct_out == Some(direct))
        {
            return Some((0, usize::from(c), usize::MAX, false));
        }
        if direct == 0 || usize::from(direct - 1) >= usize::from(crate::Plan::STEMS) {
            return Some((4, 0, usize::MAX, false));
        }
        return Some((5, usize::from(direct - 1), usize::MAX, false));
    }
    let bus = redirect.unwrap_or_else(|| zone.map_or(0, |z| crate::plan::bus(groups, z)));
    if has_graph {
        if let Some(target_bus) = redirect {
            match grp_chain.and_then(|c| on_bus(chains, usize::from(c), target_bus)) {
                Some(c) => Some((0, c, usize::MAX, true)),
                None => Some((1, target_bus, usize::MAX, true)),
            }
        } else {
            let g = group?;
            match grp_chain {
                Some(c) => Some((0, usize::from(c), usize::MAX, false)),
                None => Some((2, g, usize::MAX, false)),
            }
        }
    } else {
        match grp_chain.and_then(|c| on_bus(chains, usize::from(c), bus)) {
            Some(c) => {
                let private_bus = if chains.get(c).is_some_and(|ch| ch.private) {
                    bus
                } else {
                    usize::MAX
                };
                Some((0, c, private_bus, false))
            }
            None => Some((1, bus, usize::MAX, false)),
        }
    }
}

fn render_voice_chunk(
    voices: &mut [crate::Slot],
    ctx: &VoiceRenderCtx<'_>,
    ws: &mut crate::racks::pool::WorkerVoiceScratch,
) {
    ws.missing_frames = 0;
    ws.graph_redirected = false;
    let mut buckets = [BatchBucket::EMPTY; MAX_BATCH_BUCKETS];
    let mut num_buckets = 0usize;
    for index in 0..voices.len() {
        let Some((true, rack_len, zone_idx)) = voices
            .get(index)
            .map(|s| (s.voice.is_active(), s.rack.len(), s.zone))
        else {
            continue;
        };
        let plan = (ctx.can_batch && rack_len > 0)
            .then(|| {
                let g = ctx.plan.zones.get(zone_idx).map(|z| z.group as usize)?;
                classify_voice_batch_slot(voices.get(index)?, ctx.groups.get(g)?, false)
            })
            .flatten();
        if let Some(plan) = plan {
            let mut found = None;
            for (bi, b) in buckets.iter().take(num_buckets).enumerate() {
                if b.sig == plan.sig {
                    found = Some(bi);
                    break;
                }
            }
            let bi = match found {
                Some(bi) => Some(bi),
                None if num_buckets < MAX_BATCH_BUCKETS => {
                    let bi = num_buckets;
                    if let Some(b) = buckets.get_mut(bi) {
                        b.sig = plan.sig;
                        b.count = 0;
                        num_buckets += 1;
                        Some(bi)
                    } else {
                        None
                    }
                }
                None => None,
            };
            if let Some(bi) = bi
                && let Some(b) = buckets.get_mut(bi)
            {
                let c = b.count;
                if let (Some(vs), Some(us)) = (b.voices.get_mut(c), b.unit_idx.get_mut(c)) {
                    *vs = index;
                    *us = plan.unit_idx;
                    b.count = c + 1;
                }
                if b.count == 8 {
                    let full_voices = b.voices;
                    let full_units = b.unit_idx;
                    let sig = b.sig;
                    b.count = 0;
                    render_batch_in_chunk_8(voices, full_voices, full_units, sig, ctx, ws);
                }
            } else {
                render_scalar_in_chunk(voices, index, ctx, ws);
            }
        } else {
            render_scalar_in_chunk(voices, index, ctx, ws);
        }
    }
    for b in buckets.iter().take(num_buckets) {
        let mut off = 0usize;
        if b.count >= 4
            && let (Some([v0, v1, v2, v3]), Some([u0, u1, u2, u3])) =
                (b.voices.first_chunk::<4>(), b.unit_idx.first_chunk::<4>())
        {
            render_batch_in_chunk_4(
                voices,
                [*v0, *v1, *v2, *v3],
                [*u0, *u1, *u2, *u3],
                b.sig,
                ctx,
                ws,
            );
            off = 4;
        }
        for &index in b.voices.iter().take(b.count).skip(off) {
            render_scalar_in_chunk(voices, index, ctx, ws);
        }
    }
}

fn render_batch_voices_in_chunk<const N: usize>(
    voices: &mut [crate::Slot],
    batch: [usize; N],
    sig: BatchSig,
    ctx: &VoiceRenderCtx<'_>,
    ws: &mut crate::racks::pool::WorkerVoiceScratch,
    bufs: &mut [[[f32; 2]; MAX_SPAN as usize]; N],
    amp_bufs: &mut Option<[[[f32; 2]; MAX_SPAN as usize]; N]>,
) {
    let len = ctx.len;
    for (k, &idx) in batch.iter().enumerate() {
        let (Some(slot), Some(buf)) = (
            voices.get_mut(idx),
            bufs.get_mut(k).and_then(|b| b.get_mut(..len)),
        ) else {
            continue;
        };
        let before = slot.voice.missing_frames();
        if let Some(amp) = amp_bufs
            .as_mut()
            .and_then(|a| a.get_mut(k))
            .and_then(|b| b.get_mut(..len))
        {
            let mut captured = 0usize;
            slot.voice
                .render_through(&mut ws.scratch, ctx.stream, ctx.now, amp, |raw| {
                    let take = raw.len().min(len.saturating_sub(captured));
                    if let (Some(dst), Some(src)) =
                        (buf.get_mut(captured..captured + take), raw.get(..take))
                    {
                        dst.copy_from_slice(src);
                        captured += take;
                    }
                    raw.fill([1.0, 1.0]);
                });
            if let Some(tail) = buf.get_mut(captured..len) {
                tail.fill([0.0; 2]);
            }
        } else {
            slot.voice.render(&mut ws.scratch, ctx.stream, ctx.now, buf);
        }
        ws.missing_frames += slot.voice.missing_frames() - before;
    }
    let _ = sig;
}

fn mix_batch_into_scratch<const N: usize>(
    voices: &[crate::Slot],
    batch: [usize; N],
    ctx: &VoiceRenderCtx<'_>,
    ws: &mut crate::racks::pool::WorkerVoiceScratch,
    bufs: &[[[f32; 2]; MAX_SPAN as usize]; N],
    amp_bufs: &Option<[[[f32; 2]; MAX_SPAN as usize]; N]>,
) {
    let len = ctx.len;
    for (k, &idx) in batch.iter().enumerate() {
        let Some((zone_idx, note)) = voices.get(idx).map(|s| (s.zone, s.note)) else {
            continue;
        };
        if let Some((kind, target_idx, private_bus, redirected)) = resolve_voice_target(
            ctx.plan,
            ctx.groups,
            ctx.notes,
            ctx.chains,
            ctx.group_chain,
            ctx.buses_len,
            zone_idx,
            note,
            ctx.has_graph,
        ) {
            ws.graph_redirected |= redirected;
            if let (Some(mix), Some(src)) = (
                ws.target_mut(kind, target_idx, private_bus, len),
                bufs.get(k).and_then(|b| b.get(..len)),
            ) {
                if let Some(amp) = amp_bufs
                    .as_ref()
                    .and_then(|a| a.get(k))
                    .and_then(|b| b.get(..len))
                {
                    mix_amp_stereo(mix, src, amp);
                } else {
                    kontra_dsp::core::simd::mix_scaled_stereo(mix, src, 1.0, 1.0);
                }
            }
        }
    }
}

fn render_batch_in_chunk_8(
    voices: &mut [crate::Slot],
    batch: [usize; 8],
    unit_idx: [[u8; MAX_BATCH_STAGES]; 8],
    sig: BatchSig,
    ctx: &VoiceRenderCtx<'_>,
    ws: &mut crate::racks::pool::WorkerVoiceScratch,
) {
    let len = ctx.len;
    let mut bufs = [[[0.0f32; 2]; MAX_SPAN as usize]; 8];
    let mut amp_bufs = if sig.mode == BatchMode::PreAmpExact {
        Some([[[0.0f32; 2]; MAX_SPAN as usize]; 8])
    } else {
        None
    };
    render_batch_voices_in_chunk(voices, batch, sig, ctx, ws, &mut bufs, &mut amp_bufs);
    if let Some(mut slots) = split_8_mut(voices, batch) {
        let [b0, b1, b2, b3, b4, b5, b6, b7] = &mut bufs;
        if let (Some(b0), Some(b1), Some(b2), Some(b3), Some(b4), Some(b5), Some(b6), Some(b7)) = (
            b0.get_mut(..len),
            b1.get_mut(..len),
            b2.get_mut(..len),
            b3.get_mut(..len),
            b4.get_mut(..len),
            b5.get_mut(..len),
            b6.get_mut(..len),
            b7.get_mut(..len),
        ) {
            run_batch_stages_8(
                &mut slots,
                [b0, b1, b2, b3, b4, b5, b6, b7],
                &unit_idx,
                sig,
                len,
                ctx.groups,
                &ctx.plan.zones,
            );
        }
    }
    mix_batch_into_scratch(voices, batch, ctx, ws, &bufs, &amp_bufs);
}

fn render_batch_in_chunk_4(
    voices: &mut [crate::Slot],
    batch: [usize; 4],
    unit_idx: [[u8; MAX_BATCH_STAGES]; 4],
    sig: BatchSig,
    ctx: &VoiceRenderCtx<'_>,
    ws: &mut crate::racks::pool::WorkerVoiceScratch,
) {
    let len = ctx.len;
    let mut bufs = [[[0.0f32; 2]; MAX_SPAN as usize]; 4];
    let mut amp_bufs = if sig.mode == BatchMode::PreAmpExact {
        Some([[[0.0f32; 2]; MAX_SPAN as usize]; 4])
    } else {
        None
    };
    render_batch_voices_in_chunk(voices, batch, sig, ctx, ws, &mut bufs, &mut amp_bufs);
    if let Some(mut slots) = split_4_mut(voices, batch) {
        let [b0, b1, b2, b3] = &mut bufs;
        if let (Some(b0), Some(b1), Some(b2), Some(b3)) = (
            b0.get_mut(..len),
            b1.get_mut(..len),
            b2.get_mut(..len),
            b3.get_mut(..len),
        ) {
            run_batch_stages_4(
                &mut slots,
                [b0, b1, b2, b3],
                &unit_idx,
                sig,
                len,
                ctx.groups,
                &ctx.plan.zones,
            );
        }
    }
    mix_batch_into_scratch(voices, batch, ctx, ws, &bufs, &amp_bufs);
}

fn render_scalar_in_chunk(
    voices: &mut [crate::Slot],
    index: usize,
    ctx: &VoiceRenderCtx<'_>,
    ws: &mut crate::racks::pool::WorkerVoiceScratch,
) {
    let Some((zone_idx, note)) = voices.get(index).map(|s| (s.zone, s.note)) else {
        return;
    };
    let group = ctx.plan.zones.get(zone_idx).map(|z| z.group as usize);
    let Some((kind, target_idx, private_bus, redirected)) = resolve_voice_target(
        ctx.plan,
        ctx.groups,
        ctx.notes,
        ctx.chains,
        ctx.group_chain,
        ctx.buses_len,
        zone_idx,
        note,
        ctx.has_graph,
    ) else {
        return;
    };
    ws.graph_redirected |= redirected;
    let Some(slot) = voices.get_mut(index) else {
        return;
    };
    let before = slot.voice.missing_frames();
    let len = ctx.len;
    if slot.rack.is_empty() {
        let (scratch, target) = ws.scratch_and_target_mut(kind, target_idx, private_bus, len);
        if let Some(target) = target {
            slot.voice.render(scratch, ctx.stream, ctx.now, target);
        }
    } else {
        let (inserts, amp_split) = group
            .and_then(|g| ctx.groups.get(g))
            .map_or((&[][..], u8::MAX), |g| (&g.inserts[..], g.amp_split));
        let split_at = slot.rack.partition_point(|u| u.insert < amp_split);
        let (pre_rack, post_rack) = slot.rack.split_at_mut(split_at);
        let lines = &mut slot.comb_lines;
        let rate = ctx.rate;
        let mut out_buf = [[0.0f32; 2]; MAX_SPAN as usize];
        if let Some(target) = out_buf.get_mut(..len) {
            let spare = &mut *ws.fx_spare;
            if post_rack.is_empty() {
                slot.voice
                    .render_through(&mut ws.scratch, ctx.stream, ctx.now, target, |io| {
                        crate::voice_rack::process(pre_rack, inserts, io, spare, lines, rate);
                    });
            } else {
                slot.voice.render_through_stages(
                    &mut ws.scratch,
                    ctx.stream,
                    ctx.now,
                    target,
                    |stage, io| match stage {
                        kontra_voice::VoiceStage::PreAmp if !pre_rack.is_empty() => {
                            crate::voice_rack::process(pre_rack, inserts, io, spare, lines, rate);
                        }
                        kontra_voice::VoiceStage::PostAmp => {
                            crate::voice_rack::process(post_rack, inserts, io, spare, lines, rate);
                        }
                        _ => {}
                    },
                );
            }
            if let Some(dst) = ws.target_mut(kind, target_idx, private_bus, len) {
                kontra_dsp::core::simd::mix_scaled_stereo(dst, target, 1.0, 1.0);
            }
        }
    }
    ws.missing_frames += slot.voice.missing_frames() - before;
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::indexing_slicing)]
mod tests {
    use super::*;
    use crate::Plan;
    use crate::regression_common::{RATE, on, zone};
    use kontra_stream::{Store, StoreConfig};
    use std::borrow::Cow;
    use std::sync::Arc;

    fn render_batched_vs_scalar(inserts: [Option<ir::Effect>; 8], name: &str) {
        let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
        let mut plan = Plan::new(vec![zone(&mut store, 0.35)], 32);
        plan.groups[0].inserts = inserts.into();
        let plan = Arc::new(plan);

        // 1. Batched: 12 simultaneous notes -> triggers 8v AVX-512 + 4v AVX2 batch paths!
        let mut batched = Engine::new(Arc::clone(&plan), store.client(), RATE);
        let events: Vec<_> = (0..12).map(|k| on(48 + k, 0.85)).collect();
        let mut b_warm = vec![[0.0f32; 2]; 1024];
        batched.process(&mut b_warm, &events);
        let mut b_out = vec![[0.0f32; 2]; 256];
        batched.process(&mut b_out, &[]);

        // 2. Scalar oracle: render each of the 12 notes alone (1 active voice -> scalar) and sum.
        let mut ref_out = vec![[0.0f32; 2]; 256];
        for k in 0..12u8 {
            let mut single = Engine::new(Arc::clone(&plan), store.client(), RATE);
            let mut s_warm = vec![[0.0f32; 2]; 1024];
            single.process(&mut s_warm, &[on(48 + k, 0.85)]);
            let mut s_out = vec![[0.0f32; 2]; 256];
            single.process(&mut s_out, &[]);
            for (dst, src) in ref_out.iter_mut().zip(&s_out) {
                dst[0] += src[0];
                dst[1] += src[1];
            }
        }

        let peak = ref_out
            .iter()
            .flat_map(|f| [f[0].abs(), f[1].abs()])
            .fold(0.0f32, f32::max);
        assert!(peak > 1e-3, "{name}: rendered silence (peak={peak})");
        let max_err = b_out
            .iter()
            .zip(&ref_out)
            .map(|(a, b)| (a[0] - b[0]).abs().max((a[1] - b[1]).abs()))
            .fold(0.0f32, f32::max);
        assert!(
            max_err < 1e-4,
            "{name}: batched 12v differed from scalar sum by {max_err:e} (peak={peak:e})"
        );
    }

    #[test]
    fn multi_unit_homogeneous_batch_matches_scalar_oracle() {
        static OD_CURVE: std::sync::LazyLock<[f32; 256]> = std::sync::LazyLock::new(|| {
            std::array::from_fn(|i| ((i as f32 - 128.0) / 36.0).tanh() * 0.72)
        });
        let eff = |kind: ir::EffectKind, output: f32| {
            Some(ir::Effect {
                kind,
                output,
                dry: 0.0,
                bypass: false,
            })
        };

        // Chain 1: [Eq, Matrix(Stereo), Overdrive]
        let eq = ir::EffectKind::Eq([
            ir::Bell {
                hz: 180.0,
                q: 0.9,
                gain_db: 4.0,
                shape: ir::Shape::Peak,
            },
            ir::Bell {
                hz: 1000.0,
                q: 1.0,
                gain_db: 0.0,
                shape: ir::Shape::Peak,
            },
            ir::Bell {
                hz: 3200.0,
                q: 1.2,
                gain_db: -3.5,
                shape: ir::Shape::Peak,
            },
            ir::Bell {
                hz: 8000.0,
                q: 0.7,
                gain_db: 2.0,
                shape: ir::Shape::HighShelf,
            },
        ]);
        let stereo = ir::EffectKind::Stereo {
            width: 0.6,
            pan: 0.15,
        };
        let od = ir::EffectKind::Overdrive(ir::Overdrive {
            split_hz: [240.0, 20.6, 4.6],
            smooth_hz: [8.0, 1200.0, 3500.0],
            drive: 4.5,
            mix: 0.35,
            level: 0.447,
            curve: Cow::Borrowed(OD_CURVE.as_slice()),
        });
        render_batched_vs_scalar(
            [
                eff(eq, 1.0),
                eff(stereo, 1.2),
                eff(od, 0.7),
                None,
                None,
                None,
                None,
                None,
            ],
            "Eq+Stereo+Overdrive",
        );

        // Chain 2: [Filter(Notch 2-stage), Shaper(Soft)]
        let notch = ir::EffectKind::Filter(ir::Filter {
            pass: ir::Pass::Notch,
            hz: 1400.0,
            stages: 2,
            ladder: None,
            damping: [0.8, 0.8, 2.0],
            gain: 1.0,
            octaves: 0.0,
            q_octaves: 0.0,
            band_2v1: false,
        });
        let shaper = ir::EffectKind::Shaper(ir::Shaper {
            pre_lowpass_hz: None,
            curve: ir::DriveCurve::Soft(0.28),
            lowpass_hz: None,
            highpass_hz: None,
            sections: ir::Sections::NONE,
        });
        render_batched_vs_scalar(
            [
                eff(notch, 1.0),
                eff(shaper.clone(), 0.9),
                None,
                None,
                None,
                None,
                None,
                None,
            ],
            "Notch2+ShaperSoft",
        );

        // Chain 3: [Filter(AR LP 2-stage), Shaper(Soft)]
        let ar_lp = ir::EffectKind::Filter(ir::Filter {
            pass: ir::Pass::Low,
            hz: 1600.0,
            stages: 2,
            ladder: Some(ir::Ladder::Ar {
                mode: ir::ArMode::Low,
                pole_morph: 1.0,
                curve: [2.065_561, 1.749_079],
            }),
            damping: [1.1, 1.1, 2.0],
            gain: 1.0,
            octaves: 0.0,
            q_octaves: 0.0,
            band_2v1: false,
        });
        render_batched_vs_scalar(
            [
                eff(ar_lp, 1.0),
                eff(shaper, 0.95),
                None,
                None,
                None,
                None,
                None,
                None,
            ],
            "ArLp2+ShaperSoft",
        );
    }
}
