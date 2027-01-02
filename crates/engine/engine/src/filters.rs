//! Summed EQ/filter chains and 4-voice SIMD filter batching.

use crate::{Engine, MAX_SPAN};
use kontra_ir as ir;
use kontra_racks::bus::build_chains_for_with_redirects;
pub(crate) use kontra_racks::chain::{Chain, on_bus};
pub(crate) use kontra_racks::voice_rack::BatchBuckets;
use kontra_racks::voice_rack::{
    BatchMode, BatchSig, MAX_BATCH_STAGES, PushOutcome, StageTag, VoiceBatchPlan,
    apply_drive_out_dry, apply_matrix_buf, classify_rack_units, run_chain_eq_batch_4,
    run_chain_eq_batch_8, split_4_mut, split_8_mut,
};

macro_rules! mix_buf {
    ($e:expr, $kind:expr, $idx:expr, $len:expr) => {
        match $kind {
            0 => $e.chains.get_mut($idx).and_then(|c| {
                c.live = true;
                mark_chain_awake(&mut $e.chain_awake, &mut $e.awake_chains, $idx);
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

#[inline(always)]
fn mix_pre_amp_slot(
    mix: &mut [[f32; 2]],
    src: &[[f32; 2]],
    amp_buf: Option<&[[f32; 2]]>,
    mode: Option<kontra_voice::PreAmpGain>,
    is_pre_amp: bool,
) {
    if !is_pre_amp {
        kontra_dsp::core::simd::mix_scaled_stereo(mix, src, 1.0, 1.0);
        return;
    }
    match mode {
        Some(kontra_voice::PreAmpGain::Const([gl, gr])) if gl != 0.0 || gr != 0.0 => {
            kontra_dsp::core::simd::mix_scaled_stereo(mix, src, gl, gr);
        }
        Some(kontra_voice::PreAmpGain::PerFrame) => {
            if let Some(amp) = amp_buf {
                kontra_dsp::core::simd::mix_amp_stereo(mix, src, amp);
            }
        }
        _ => {}
    }
}

macro_rules! dispatch_batch_stages {
    ($fn_name:ident, $split:ident, $n:expr, $voices:expr, $batch:expr, $bufs:expr, $unit_idx:expr, $sig:expr, $len:expr, $groups:expr, $zones:expr) => {
        if let Some(mut slots) = $split($voices, $batch)
            && let Some(raw) = $bufs
                .get_mut(..$n)
                .and_then(|s| <&mut [[[f32; 2]; MAX_SPAN as usize]; $n]>::try_from(s).ok())
        {
            let slices: [&mut [[f32; 2]]; $n] = raw.each_mut().map(|b| &mut b[..]);
            if slices.iter().all(|b| b.len() >= $len) {
                let io = slices.map(|b| b.split_at_mut($len).0);
                $fn_name(&mut slots, io, $unit_idx, $sig, $len, $groups, $zones);
            }
        }
    };
}

impl Engine {
    pub(crate) fn build_chains(&mut self) {
        self.build_voice_racks();
        let guarded =
            kontra_racks::group_racks::groups_with_zone_pan_guard(&self.groups, &self.plan.zones);
        let b = build_chains_for_with_redirects(
            &guarded,
            &self.voice_units,
            &self.plan.impulses,
            self.buses.len(),
            self.graph_groups(),
            self.plan.redirects_output(),
            self.rate,
        );
        (
            self.group_split,
            self.chains,
            self.group_chain,
            self.group_private,
            self.group_moved,
            self.moved_groups,
            self.group_owned_off,
            self.group_owned_chains,
            self.awake_chains,
            self.chain_awake,
        ) = (
            b.group_split,
            b.chains,
            b.group_chain,
            b.group_private,
            b.group_moved,
            b.moved_groups,
            b.group_owned_off,
            b.group_owned_chains,
            b.awake_chains,
            b.chain_awake,
        );
        self.groups_moved = false;
        let sparse_cap = (self.chains.len() + self.group_mix.len()).min(128);
        self.voice_pool_scratch.ensure_targets(
            self.buses.len().max(1),
            sparse_cap,
            MAX_SPAN as usize,
        );
        self.voice_pool_scratch
            .ensure_sparse_luts(self.chains.len(), self.group_mix.len());
    }

    pub(crate) fn group_written(&mut self, g: usize) {
        self.behaviour.bump_cc_epoch();
        if let Some(moved) = self.group_moved.get_mut(g) {
            if !*moved {
                *moved = true;
                if self.moved_groups.len() < self.moved_groups.capacity() {
                    self.moved_groups.push(g);
                }
            }
            self.groups_moved = true;
        }
    }

    fn follow_groups(&mut self) {
        if !std::mem::take(&mut self.groups_moved) {
            return;
        }
        let (rate, graph_groups) = (self.rate, self.graph_groups());
        let mut idx = 0;
        while idx < self.moved_groups.len() {
            let Some(&g) = self.moved_groups.get(idx) else {
                break;
            };
            idx += 1;
            if let Some(flag) = self.group_moved.get_mut(g) {
                *flag = false;
            }
            let Some(group) = self.groups.get(g) else {
                continue;
            };
            let inserts = &group.inserts[..];
            let has_split = self.group_split.get(g).copied().flatten().is_some();
            if let (Some(&start), Some(&end)) =
                (self.group_owned_off.get(g), self.group_owned_off.get(g + 1))
                && let Some(owned) = self.group_owned_chains.get(start as usize..end as usize)
            {
                for &ci in owned {
                    if let Some(chain) = self.chains.get_mut(usize::from(ci)) {
                        if let Some((owner, rack)) = &mut chain.group
                            && *owner == g
                        {
                            for (slot, now) in rack.slots.iter_mut().zip(inserts) {
                                if slot.is_some() {
                                    slot.clone_from(now);
                                }
                            }
                        }
                        if has_split || graph_groups {
                            chain.follow(inserts, rate);
                        }
                    }
                }
            }
            if has_split || graph_groups {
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
        self.moved_groups.clear();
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
            let mut buckets = std::mem::take(&mut self.batch_buckets);
            buckets.reset();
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
                match plan.map_or(PushOutcome::Overflow, |p| buckets.push(index, p)) {
                    PushOutcome::Queued => {}
                    PushOutcome::Full(v, u, sig) => {
                        self.render_rack_batch(v, sig, len, has_graph, |vs, bufs, g, z| {
                            dispatch_batch_stages!(
                                run_batch_stages_8,
                                split_8_mut,
                                8,
                                vs,
                                v,
                                bufs,
                                &u,
                                sig,
                                len,
                                g,
                                z
                            );
                        });
                    }
                    PushOutcome::Overflow => self.render_voice_scalar(index, len, has_graph),
                }
            }
            buckets.flush(
                self,
                |this, v, u, sig| {
                    this.render_rack_batch(v, sig, len, has_graph, |vs, bufs, g, z| {
                        dispatch_batch_stages!(
                            run_batch_stages_4,
                            split_4_mut,
                            4,
                            vs,
                            v,
                            bufs,
                            &u,
                            sig,
                            len,
                            g,
                            z
                        );
                    });
                },
                |this, index| this.render_voice_scalar(index, len, has_graph),
            );
            self.batch_buckets = buckets;
        }
        let mut new_live_end = 0;
        let mut playing = 0;
        for (i, s) in self.voices.iter_mut().take(live_end).enumerate() {
            if s.voice.is_active() {
                playing += 1;
                new_live_end = i + 1;
            } else {
                s.note = None;
            }
        }
        self.live_end = new_live_end;
        self.stream.set_voice_count(playing);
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
        // An inline pool cannot split voices. Avoid a second walk through
        // the entire slot array on every serial span.
        if !pool::with_active_pool(|p| p.workers() != 0) {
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
                if active_count == VOICE_PARALLEL_THRESHOLD {
                    break;
                }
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
        let active_chunks = pool::with_active_pool(|rt_pool| {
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
            pool::parallel_voice_slices_with_scratch(
                rt_pool,
                &mut self.voice_pool_scratch,
                span_voices,
                MIN_PER_WORKER,
                |_chunk, chunk_voices, ws| render_voice_chunk(chunk_voices, &ctx, ws),
            )
        });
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
            let mix_and_clear = |dst: Option<&mut [[f32; 2]]>, src: &mut [[f32; 2]], n: usize| {
                if let (Some(dst), Some(s)) = (dst, src.get(..n)) {
                    kontra_dsp::core::simd::mix_scaled_stereo(dst, s, 1.0, 1.0);
                }
                src.fill([0.0; 2]);
            };
            for bi in ws.dirty_buses.drain(..) {
                let d = ws.bus_dirty_len.get_mut(bi).map_or(0, std::mem::take);
                let active_len = d.min(len);
                if d > 0
                    && let Some(src) = ws.bus_mix.get_mut(bi).and_then(|b| b.get_mut(..d))
                {
                    let dst = self
                        .buses
                        .get_mut(bi)
                        .and_then(|b| b.mix.get_mut(..active_len));
                    if dst.is_some() {
                        mark_dirty(
                            &mut self.bus_dirty_len,
                            &mut self.dirty_buses,
                            bi,
                            active_len,
                        );
                    }
                    mix_and_clear(dst, src, active_len);
                }
            }
            for (ai, dirty) in ws.aux_dirty.iter_mut().enumerate() {
                let d = std::mem::take(dirty);
                let active_len = d.min(len);
                if d > 0
                    && let Some(src) = ws.aux_mix.get_mut(ai).and_then(|b| b.get_mut(..d))
                {
                    let dst = self
                        .aux_mix
                        .get_mut(ai)
                        .and_then(|b| b.get_mut(..active_len));
                    if dst.is_some()
                        && let Some(ad) = self.aux_dirty.get_mut(ai)
                    {
                        *ad = (*ad).max(active_len);
                    }
                    mix_and_clear(dst, src, active_len);
                }
            }
            for si in 0..std::mem::take(&mut ws.sparse_len) {
                let Some(&(kind, idx, d, private_bus)) = ws.sparse_keys.get(si) else {
                    continue;
                };
                ws.reset_sparse_lut(kind, idx);
                let active_len = d.min(len);
                if d > 0
                    && let Some(src) = ws.sparse_bufs.get_mut(si).and_then(|b| b.get_mut(..d))
                {
                    let dst = if kind == 0 {
                        self.chains.get_mut(idx).and_then(|ch| {
                            ch.live = true;
                            mark_chain_awake(&mut self.chain_awake, &mut self.awake_chains, idx);
                            if private_bus != usize::MAX && ch.private {
                                ch.bus = private_bus;
                            }
                            ch.mix.get_mut(..active_len)
                        })
                    } else {
                        let d = self
                            .group_mix
                            .get_mut(idx)
                            .and_then(|m| m.get_mut(..active_len));
                        if d.is_some() {
                            mark_dirty(
                                &mut self.group_mix_dirty_len,
                                &mut self.dirty_groups,
                                idx,
                                active_len,
                            );
                        }
                        d
                    };
                    mix_and_clear(dst, src, active_len);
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

    #[allow(clippy::too_many_arguments, reason = "shared batch mix helper")]
    fn mix_batch_outputs<const N: usize>(
        &mut self,
        batch: [usize; N],
        bufs: &[[[f32; 2]; MAX_SPAN as usize]],
        amp_bufs: &[[[f32; 2]; MAX_SPAN as usize]],
        amp_modes: [kontra_voice::PreAmpGain; N],
        is_pre_amp: bool,
        len: usize,
        has_graph: bool,
    ) {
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
                mix_pre_amp_slot(
                    mix,
                    src,
                    amp_bufs.get(k).and_then(|b| b.get(..len)),
                    amp_modes.get(k).copied(),
                    is_pre_amp,
                );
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

    fn render_rack_batch<const N: usize>(
        &mut self,
        batch: [usize; N],
        sig: BatchSig,
        len: usize,
        has_graph: bool,
        run_stages: impl FnOnce(
            &mut [crate::Slot],
            &mut [[[f32; 2]; MAX_SPAN as usize]],
            &[crate::Group],
            &[kontra_plan::Zone],
        ),
    ) {
        let (mut bufs, mut amp_bufs) = (
            std::mem::take(&mut self.lp_batch_bufs),
            std::mem::take(&mut self.lp_amp_bufs),
        );
        let is_pre_amp = sig.mode == BatchMode::PreAmpExact;
        let t_render = self.stage_timing.then(std::time::Instant::now);
        let amp_modes = render_batch_voices(
            &mut self.voices,
            batch,
            &mut bufs,
            is_pre_amp.then_some(&mut amp_bufs[..]),
            &mut self.voice_scratch,
            &self.stream,
            self.now.0,
            len,
            &mut self.stats.missing_frames,
            true,
        );
        add_ns(&mut self.stage_ns[2], t_render);
        let t_fx = self.stage_timing.then(std::time::Instant::now);
        run_stages(&mut self.voices, &mut bufs, &self.groups, &self.plan.zones);
        add_ns(&mut self.stage_ns[3], t_fx);
        self.mix_batch_outputs(
            batch, &bufs, &amp_bufs, amp_modes, is_pre_amp, len, has_graph,
        );
        (self.lp_batch_bufs, self.lp_amp_bufs) = (bufs, amp_bufs);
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
        let (mut fx_ns, spare, rate) = (0u64, &mut *self.scratch, self.rate);
        if slot.rack.is_empty() {
            slot.voice
                .render(&mut self.voice_scratch, &self.stream, self.now.0, target);
        } else {
            let (inserts, amp_split) = group
                .and_then(|g| self.groups.get(g))
                .map_or((&[][..], u8::MAX), |g| (&g.inserts[..], g.amp_split));
            render_slot_rack_scalar(
                slot,
                inserts,
                amp_split,
                &mut self.voice_scratch,
                &self.stream,
                self.now.0,
                target,
                spare,
                rate,
                timing,
                &mut fx_ns,
            );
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
        use crate::racks::pool;
        for (tap, send) in self.taps.iter_mut().zip(self.sends.iter()) {
            if send.active()
                && let Some(slice) = tap.get_mut(..len)
            {
                slice.fill([0.0; 2]);
            }
        }
        let (tempo, has_graph) = (self.tempo, self.graph_groups());
        let cc_key = (self.behaviour.cc_epoch(), self.behaviour.channel);
        let mut keep = 0usize;
        let awake_len = self.awake_chains.len();
        let can_parallel = awake_len >= 4
            && self.chains.len() <= 64
            && pool::with_active_pool(|p| p.workers() != 0 && !pool::is_in_rt_worker());
        let mut par_mask = 0u64;
        let mut done_mask = 0u64;
        let mut eq_batch = [0usize; 64];
        let mut eq_count = 0usize;
        for pos in 0..awake_len {
            let Some(&ci) = self.awake_chains.get(pos) else {
                continue;
            };
            let Some(chain) = self.chains.get_mut(ci) else {
                continue;
            };
            if !chain.live
                && !chain.ringing
                && chain.group.as_ref().is_none_or(|(_, r)| r.is_asleep())
            {
                if let Some(flag) = self.chain_awake.get_mut(ci) {
                    *flag = false;
                }
                continue;
            }
            if let Some(dst) = self.awake_chains.get_mut(keep) {
                *dst = ci;
                keep += 1;
            }
            if let Some((owner_g, rack)) = &mut chain.group {
                if chain.synced_cc != cc_key {
                    kontra_racks::group_racks::sync_group_cc_inserts(
                        &self.groups,
                        &self.behaviour,
                        *owner_g,
                        rack,
                    );
                    chain.synced_cc = cc_key;
                }
                if ci < 64
                    && chain.filters.is_empty()
                    && let Some((eq, levels, mat)) = rack.single_bells_fast()
                {
                    if chain
                        .mix
                        .get(..len)
                        .is_none_or(kontra_racks::rack::is_silent_stereo)
                        && eq.is_silent()
                    {
                        levels.idle_matrix(mat, len);
                        chain.live = false;
                        done_mask |= 1u64 << ci;
                    } else if let Some(slot) = eq_batch.get_mut(eq_count) {
                        *slot = ci;
                        eq_count += 1;
                    }
                    continue;
                }
            }
            if can_parallel
                && ci < 64
                && chain
                    .group
                    .as_ref()
                    .is_none_or(|(_, rack)| !rack.has_sends())
            {
                par_mask |= 1u64 << ci;
            }
        }
        self.awake_chains.truncate(keep);
        if eq_count >= 4 {
            if let Some(ids) = eq_batch.get_mut(..eq_count) {
                ids.sort_unstable();
            }
            let mut off = 0usize;
            while off + 8 <= eq_count {
                if let Some(chunk) = eq_batch
                    .get(off..off + 8)
                    .and_then(|s| <[usize; 8]>::try_from(s).ok())
                    && run_chain_eq_batch_8(&mut self.chains, chunk, len)
                {
                    for ci in chunk {
                        done_mask |= 1u64 << ci;
                    }
                }
                off += 8;
            }
            if off + 4 <= eq_count
                && let Some(chunk) = eq_batch
                    .get(off..off + 4)
                    .and_then(|s| <[usize; 4]>::try_from(s).ok())
                && run_chain_eq_batch_4(&mut self.chains, chunk, len)
            {
                for ci in chunk {
                    done_mask |= 1u64 << ci;
                }
            }
        }
        if par_mask.count_ones() >= 4 {
            pool::with_active_pool(|rt_pool| {
                rt_pool.parallel_for_mask_mut(&mut self.chains, par_mask, 4, |_ci, chain| {
                    chain.live = false;
                    chain.run(len);
                    if let Some((_, rack)) = &mut chain.group
                        && let Some(mix) = chain.mix.get_mut(..len)
                    {
                        rack.process(mix, &mut [], tempo);
                    }
                });
            });
            done_mask |= par_mask;
        }
        for pos in 0..keep {
            let Some(&ci) = self.awake_chains.get(pos) else {
                continue;
            };
            let Some(chain) = self.chains.get_mut(ci) else {
                continue;
            };
            let preprocessed = ci < 64 && (done_mask & (1u64 << ci)) != 0;
            if !preprocessed {
                chain.live = false;
                chain.run(len);
            }
            let (owner, to_graph_group, chain_bus) =
                (chain.owner(), chain.to_graph_group, chain.bus);
            let Some(mix) = chain.mix.get_mut(..len) else {
                continue;
            };
            if !preprocessed && let Some((_, rack)) = &mut chain.group {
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
pub(super) fn add_ns(slot: &mut u64, t: Option<std::time::Instant>) {
    if let Some(t) = t {
        *slot += u64::try_from(t.elapsed().as_nanos()).unwrap_or(u64::MAX);
    }
}

/// Records `idx` in `awake_chains` once (zero heap allocations).
#[inline]
fn mark_chain_awake(chain_awake: &mut [bool], awake_chains: &mut Vec<usize>, idx: usize) {
    if let Some(flag) = chain_awake.get_mut(idx)
        && !*flag
    {
        *flag = true;
        if awake_chains.len() < awake_chains.capacity() {
            awake_chains.push(idx);
        }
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

macro_rules! define_run_batch_stages {
    ($fn_name:ident, $n:expr, $lp2:ident, $full:ident, $op:ident, $hv:ident, $zd:ident, $sk:ident, $ar:ident, $eq:ident, $od:ident, $sh:ident, [$($k:tt => $s:ident, $i:ident, $v:ident);+]) => {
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
                let is_drive = matches!(tag, StageTag::Overdrive(_) | StageTag::Shaper(_));
                let effects = if is_drive || matches!(tag, StageTag::Matrix) {
                    std::array::from_fn::<Option<&ir::Effect>, $n, _>(|k| {
                        let slot = slots.get(k)?;
                        let g = zones.get(slot.zone).map(|z| z.group as usize)?;
                        let u = slot.rack.get(*uidxs.get(k)?)?;
                        groups.get(g)?.inserts.get(usize::from(u.insert))?.as_ref()
                    })
                } else {
                    [None; $n]
                };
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
                    StageTag::Lp2
                    | StageTag::Lp4
                    | StageTag::SvfFull1
                    | StageTag::SvfFull2
                    | StageTag::OnePole
                    | StageTag::Huovilainen
                    | StageTag::ZeroDelay
                    | StageTag::SallenKey
                    | StageTag::ArLp => {
                        if let ($(Some(crate::voice_rack::Kind::Filter($v))),+) = ($($s.rack.get_mut(uidxs[$k]).map(|u| &mut u.kind)),+) {
                            let (fs, bufs) = ([$($v),+], [$(&mut **$i),+]);
                            match tag {
                                StageTag::Lp2 | StageTag::Lp4 => kontra_dsp::filter::Svf::$lp2(fs, bufs),
                                StageTag::SvfFull1 | StageTag::SvfFull2 => kontra_dsp::filter::Svf::$full(fs, bufs),
                                StageTag::OnePole => kontra_dsp::filter::Svf::$op(fs, bufs),
                                StageTag::Huovilainen => kontra_dsp::filter::Svf::$hv(fs, bufs),
                                StageTag::ZeroDelay => kontra_dsp::filter::Svf::$zd(fs, bufs),
                                StageTag::SallenKey => kontra_dsp::filter::Svf::$sk(fs, bufs),
                                _ => kontra_dsp::filter::Svf::$ar(fs, bufs),
                            }
                        }
                    }
                    StageTag::Eq => {
                        if let ($(Some(crate::voice_rack::Kind::Eq($v))),+) = ($($s.rack.get_mut(uidxs[$k]).map(|u| &mut u.kind)),+) {
                            kontra_effects::summed::VoiceEq::$eq([$($v),+], [$(&mut **$i),+]);
                        }
                    }
                    StageTag::Overdrive(_) => {
                        if let ($(Some(crate::voice_rack::Kind::Overdrive($v))),+) = ($($s.rack.get_mut(uidxs[$k]).map(|u| &mut u.kind)),+) {
                            kontra_dsp::drive::Overdrive::$od([$($v),+], [$(&mut **$i),+]);
                        }
                    }
                    StageTag::Shaper(_) => {
                        if let ($(Some(crate::voice_rack::Kind::Shaper($v))),+) = ($($s.rack.get_mut(uidxs[$k]).map(|u| &mut u.kind)),+) {
                            kontra_dsp::drive::Core::$sh([$($v),+], [$(&mut **$i),+]);
                        }
                    }
                    StageTag::Matrix => {
                        for (buf, eff) in [$(&mut **$i),+].into_iter().zip(effects) {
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
    process_4_lp2_batch, process_4_full_batch, process_4_one_pole_batch, process_4_huovilainen_batch,
    process_4_zero_delay_batch, process_4_sallen_key_batch, process_4_ar_lp_batch,
    process_4_batch, process_batch_4, process_batch_4,
    [0 => s0, i0, v0; 1 => s1, i1, v1; 2 => s2, i2, v2; 3 => s3, i3, v3]
);

define_run_batch_stages!(
    run_batch_stages_8, 8,
    process_8_lp2_batch, process_8_full_batch, process_8_one_pole_batch, process_8_huovilainen_batch,
    process_8_zero_delay_batch, process_8_sallen_key_batch, process_8_ar_lp_batch,
    process_8_batch, process_batch_8, process_batch_8,
    [0 => s0, i0, v0; 1 => s1, i1, v1; 2 => s2, i2, v2; 3 => s3, i3, v3;
     4 => s4, i4, v4; 5 => s5, i5, v5; 6 => s6, i6, v6; 7 => s7, i7, v7]
);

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
    let (any_post, len, stages, unit_idx) =
        classify_rack_units(&slot.rack, &group.inserts, group.amp_split)?;
    let mode = if any_post {
        BatchMode::PostOrCommuted
    } else {
        if tracing || slot.voice.is_ending() || slot.voice.is_culled() {
            return None;
        }
        let (cur, tgt) = (slot.voice.current_gain(), slot.voice.target_gain());
        let diag = cur[0][1] == 0.0 && cur[1][0] == 0.0 && tgt[0][1] == 0.0 && tgt[1][0] == 0.0;
        let cur_live = cur[0][0].abs() >= 2e-7 || cur[1][1].abs() >= 2e-7;
        let tgt_live = tgt[0][0].abs() >= 2e-7 || tgt[1][1].abs() >= 2e-7;
        if !diag || (!cur_live && tgt_live) {
            return None;
        }
        BatchMode::PreAmpExact
    };
    Some(VoiceBatchPlan {
        sig: BatchSig { mode, len, stages },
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
    let mut buckets = BatchBuckets::new();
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
        match plan.map_or(PushOutcome::Overflow, |p| buckets.push(index, p)) {
            PushOutcome::Queued => {}
            PushOutcome::Full(v, u, sig) => render_batch_in_chunk_8(voices, v, u, sig, ctx, ws),
            PushOutcome::Overflow => render_scalar_in_chunk(voices, index, ctx, ws),
        }
    }
    let mut state = (voices, ws);
    buckets.flush(
        &mut state,
        |(voices, ws), v, u, sig| render_batch_in_chunk_4(voices, v, u, sig, ctx, ws),
        |(voices, ws), index| render_scalar_in_chunk(voices, index, ctx, ws),
    );
}

#[allow(clippy::too_many_arguments, reason = "shared voice batch renderer")]
fn render_batch_voices<const N: usize>(
    voices: &mut [crate::Slot],
    batch: [usize; N],
    bufs: &mut [[[f32; 2]; MAX_SPAN as usize]],
    mut amp_bufs: Option<&mut [[[f32; 2]; MAX_SPAN as usize]]>,
    scratch: &mut kontra_voice::Scratch,
    stream: &kontra_stream::StreamClient,
    now: u64,
    len: usize,
    missing_frames: &mut u64,
    zero_for_render: bool,
) -> [kontra_voice::PreAmpGain; N] {
    let mut amp_modes = [kontra_voice::PreAmpGain::Const([1.0, 1.0]); N];
    for (k, &idx) in batch.iter().enumerate() {
        let (Some(slot), Some(buf)) = (
            voices.get_mut(idx),
            bufs.get_mut(k).and_then(|b| b.get_mut(..len)),
        ) else {
            continue;
        };
        let before = slot.voice.missing_frames();
        if let Some(amp) = amp_bufs
            .as_deref_mut()
            .and_then(|a| a.get_mut(k))
            .and_then(|b| b.get_mut(..len))
        {
            if let Some(m) = amp_modes.get_mut(k) {
                *m = slot.voice.render_pre_amp(scratch, stream, now, buf, amp);
            }
        } else {
            if zero_for_render {
                buf.fill([0.0; 2]);
            }
            slot.voice.render(scratch, stream, now, buf);
        }
        *missing_frames += slot.voice.missing_frames() - before;
    }
    amp_modes
}

fn mix_batch_into_scratch<const N: usize>(
    voices: &[crate::Slot],
    batch: [usize; N],
    ctx: &VoiceRenderCtx<'_>,
    ws: &mut crate::racks::pool::WorkerVoiceScratch,
    is_pre_amp: bool,
    amp_modes: &[kontra_voice::PreAmpGain; N],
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
            let (mix, batch_bufs, batch_amp_bufs) =
                ws.target_and_batch_mut(kind, target_idx, private_bus, len);
            if let (Some(mix), Some(src)) = (mix, batch_bufs.get(k).and_then(|b| b.get(..len))) {
                mix_pre_amp_slot(
                    mix,
                    src,
                    batch_amp_bufs.get(k).and_then(|b| b.get(..len)),
                    amp_modes.get(k).copied(),
                    is_pre_amp,
                );
            }
        }
    }
}

macro_rules! define_render_batch_in_chunk {
    ($fn_name:ident, $stages_fn:ident, $split:ident, $n:tt) => {
        fn $fn_name(
            voices: &mut [crate::Slot],
            batch: [usize; $n],
            unit_idx: [[u8; MAX_BATCH_STAGES]; $n],
            sig: BatchSig,
            ctx: &VoiceRenderCtx<'_>,
            ws: &mut crate::racks::pool::WorkerVoiceScratch,
        ) {
            let is_pre_amp = sig.mode == BatchMode::PreAmpExact;
            let Some(bufs) = ws.batch_bufs.get_mut(..$n) else {
                return;
            };
            let amp_bufs = if is_pre_amp {
                ws.batch_amp_bufs.get_mut(..$n)
            } else {
                None
            };
            let amp_modes = render_batch_voices(
                voices,
                batch,
                bufs,
                amp_bufs,
                &mut ws.scratch,
                ctx.stream,
                ctx.now,
                ctx.len,
                &mut ws.missing_frames,
                true,
            );
            dispatch_batch_stages!(
                $stages_fn,
                $split,
                $n,
                voices,
                batch,
                &mut ws.batch_bufs,
                &unit_idx,
                sig,
                ctx.len,
                ctx.groups,
                &ctx.plan.zones
            );
            mix_batch_into_scratch(voices, batch, ctx, ws, is_pre_amp, &amp_modes);
        }
    };
}

define_render_batch_in_chunk!(render_batch_in_chunk_8, run_batch_stages_8, split_8_mut, 8);
define_render_batch_in_chunk!(render_batch_in_chunk_4, run_batch_stages_4, split_4_mut, 4);

#[allow(
    clippy::too_many_arguments,
    reason = "shared scalar voice rack renderer"
)]
#[inline]
fn render_slot_rack_scalar(
    slot: &mut crate::Slot,
    inserts: &[Option<ir::Effect>],
    amp_split: u8,
    scratch: &mut kontra_voice::Scratch,
    stream: &kontra_stream::StreamClient,
    now: u64,
    target: &mut [[f32; 2]],
    spare: &mut [[f32; 2]],
    rate: u32,
    timing: bool,
    fx_ns: &mut u64,
) {
    let split_at = slot.rack.partition_point(|u| u.insert < amp_split);
    let (pre_rack, post_rack) = slot.rack.split_at_mut(split_at);
    let lines = &mut slot.comb_lines;
    let mut run_fx = |rack: &mut [crate::voice_rack::Unit], io: &mut [[f32; 2]]| {
        let t_fx = timing.then(std::time::Instant::now);
        crate::voice_rack::process(rack, inserts, io, spare, lines, rate);
        add_ns(fx_ns, t_fx);
    };
    if post_rack.is_empty() {
        slot.voice
            .render_through(scratch, stream, now, target, |io| run_fx(pre_rack, io));
    } else {
        slot.voice
            .render_through_stages(scratch, stream, now, target, |stage, io| match stage {
                kontra_voice::VoiceStage::PreAmp if !pre_rack.is_empty() => run_fx(pre_rack, io),
                kontra_voice::VoiceStage::PostAmp => run_fx(post_rack, io),
                _ => {}
            });
    }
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
    let (before, len) = (slot.voice.missing_frames(), ctx.len);
    if slot.rack.is_empty() {
        let (scratch, target) = ws.scratch_and_target_mut(kind, target_idx, private_bus, len);
        if let Some(target) = target {
            slot.voice.render(scratch, ctx.stream, ctx.now, target);
        }
    } else if let Some(target) = ws.scalar_out.get_mut(..len) {
        target.fill([0.0; 2]);
        let (inserts, amp_split) = group
            .and_then(|g| ctx.groups.get(g))
            .map_or((&[][..], u8::MAX), |g| (&g.inserts[..], g.amp_split));
        let mut fx_ns = 0u64;
        render_slot_rack_scalar(
            slot,
            inserts,
            amp_split,
            &mut ws.scratch,
            ctx.stream,
            ctx.now,
            target,
            &mut ws.fx_spare,
            ctx.rate,
            false,
            &mut fx_ns,
        );
        if let (Some(dst), Some(src)) = ws.target_and_scalar_mut(kind, target_idx, private_bus, len)
        {
            kontra_dsp::core::simd::mix_scaled_stereo(dst, src, 1.0, 1.0);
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
