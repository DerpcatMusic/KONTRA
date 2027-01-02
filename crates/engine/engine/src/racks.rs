//! Engine rack plumbing: impulse loads, off-thread rack swaps, and audio-graph mixdown.

#[path = "pool.rs"]
pub(crate) mod pool;

use crate::Engine;
pub(crate) use kontra_effects::processors::{Dsp, Responses, convolver, processor};
use kontra_ir as ir;
pub use kontra_racks::bus::PreparedRacks;
pub(crate) use kontra_racks::bus::{
    PreparedGroupRacks, cache_response, find_plan_response, has_audio_stereo,
    independent_active_bus_mask, locate_ir_sample, mark_active_buses, sanitize_stems,
    sanitize_stereo,
};
pub(crate) use kontra_racks::rack::{Live, Rack};
use std::any::Any;
use std::ops::Range;
use std::sync::Arc;

impl Engine {
    /// Atomically swaps off-thread pre-built racks into the live engine (zero RT allocations).
    pub fn swap_racks(&mut self, racks: &mut PreparedRacks) {
        if racks.route.is_some() {
            crate::buses::Reroute::take(
                &mut self.reroute,
                &mut racks.route,
                &mut self.buses,
                self.rate,
            );
        }
        if let Some(prog) = &mut racks.program {
            std::mem::swap(&mut self.rack, prog);
        }
        if let Some(sends) = &mut racks.sends {
            std::mem::swap(&mut self.sends, sends);
        }
        if let Some(taps) = &mut racks.taps {
            std::mem::swap(&mut self.taps, taps);
        }
        if let Some(main) = &mut racks.main {
            std::mem::swap(&mut self.main, main);
        }
        for (b, rack) in &mut racks.buses {
            if let Some(bus) = self.buses.get_mut(*b) {
                std::mem::swap(&mut bus.rack, rack);
            }
        }
        if let Some(g) = &mut racks.groups {
            self.apply_group_racks(g);
        }
        if let Some(knobs) = &mut racks.knobs {
            for (at, slot, pos) in knobs.iter_mut() {
                if !racks.dirty_knobs.contains(at)
                    && let Some((_, _, live)) = self
                        .behaviour
                        .knobs
                        .iter()
                        .find(|(a, s, _)| a == at && s == slot)
                {
                    *pos = *live;
                }
            }
            std::mem::swap(&mut self.behaviour.knobs, knobs);
        }
        self.refresh_fx_meters_flag();
        self.refresh_all(None);
    }

    pub(crate) fn refresh_fx_meters_flag(&mut self) {
        let has_dyn = |slots: &[Option<ir::Effect>]| {
            slots.iter().flatten().any(|e| {
                matches!(
                    e.kind,
                    ir::EffectKind::Compressor(_) | ir::EffectKind::Limiter(_)
                )
            })
        };
        self.has_fx_meters = has_dyn(&self.plan.inserts)
            || has_dyn(&self.plan.main)
            || self.plan.buses.iter().any(|b| has_dyn(&b.inserts))
            || self.groups.iter().any(|g| has_dyn(&g.inserts));
    }

    pub(crate) fn apply_group_racks(&mut self, g: &mut PreparedGroupRacks) {
        for (idx, inserts) in &mut g.mutated {
            if let Some(group) = self.groups.get_mut(*idx) {
                std::mem::swap(&mut group.inserts, inserts);
            }
        }
        std::mem::swap(&mut self.voice_units, &mut g.voice_units);
        std::mem::swap(&mut self.group_split, &mut g.built.group_split);
        std::mem::swap(&mut self.chains, &mut g.built.chains);
        std::mem::swap(&mut self.group_chain, &mut g.built.group_chain);
        std::mem::swap(&mut self.group_private, &mut g.built.group_private);
        std::mem::swap(&mut self.group_moved, &mut g.built.group_moved);
        std::mem::swap(&mut self.moved_groups, &mut g.built.moved_groups);
        std::mem::swap(&mut self.group_owned_off, &mut g.built.group_owned_off);
        std::mem::swap(
            &mut self.group_owned_chains,
            &mut g.built.group_owned_chains,
        );
        std::mem::swap(&mut self.awake_chains, &mut g.built.awake_chains);
        std::mem::swap(&mut self.chain_awake, &mut g.built.chain_awake);
        self.groups_moved = false;
        for gi in 0..self.groups.len() {
            if !g.mutated.iter().any(|(m, _)| *m == gi)
                && self
                    .groups
                    .get(gi)
                    .zip(self.plan.groups.get(gi))
                    .is_some_and(|(live, planned)| live.inserts != planned.inserts)
            {
                self.group_written(gi);
            }
        }
        for (i, slot) in self.voices.iter_mut().enumerate() {
            if g.most_units > slot.rack.capacity()
                && let Some(buf) = g.voice_racks.get_mut(i)
            {
                buf.clear();
                buf.extend_from_slice(&slot.rack);
                std::mem::swap(&mut slot.rack, buf);
            }
            if g.comb_frames > slot.comb_lines.len()
                && let Some(buf) = g.voice_comb_lines.get_mut(i)
            {
                let n = slot.comb_lines.len().min(buf.len());
                if let (Some(dst), Some(src)) = (buf.get_mut(..n), slot.comb_lines.get(..n)) {
                    dst.copy_from_slice(src);
                }
                std::mem::swap(&mut slot.comb_lines, buf);
            }
        }
        let (plan, live_end) = (Arc::clone(&self.plan), self.live_end.min(self.voices.len()));
        for i in 0..live_end {
            let hit = self
                .voices
                .get(i)
                .filter(|s| s.voice.is_active())
                .and_then(|s| {
                    let grp = plan.zones.get(s.zone)?.group as usize;
                    g.mutated.iter().any(|(m, _)| *m == grp).then_some((
                        s.zone,
                        s.note?,
                        self.slot_timing(s),
                    ))
                });
            if let Some((zi, nr, age)) = hit
                && let (Some(z), Some(n)) = (plan.zones.get(zi), self.notes.get(nr).copied())
            {
                self.start_rack(i, z, &n, age);
            }
        }
        self.refresh_fx_meters_flag();
    }
}

impl Engine {
    /// Loads a library or file impulse response into convolution `(slot, generic)`.
    /// After `on init` (`!init`), both plan responses and external disk IR paths are
    /// dispatched asynchronously via [`crate::EffectRequest`] so the audio thread
    /// never performs filesystem I/O, resampling, or FFT convolver construction.
    pub(crate) fn load_ir_sample(&mut self, name: &str, slot: i32, generic: i32) -> Option<i32> {
        let plan = Arc::clone(&self.plan);
        let init = self.building || self.running.is(crate::script::Kind::Init);
        let (playing, law) = self.playing(slot, generic)?;
        if !init {
            if let Some(fi) = find_plan_response(&plan.responses, name) {
                if playing.map(usize::from) == Some(fi) && !self.pending(slot, generic) {
                    return Some(self.start_async(crate::queue::Exit::Done));
                }
                return self.ask(slot, generic, u16::try_from(fi).ok()?, law);
            }
            let handle = crate::fx_types::stage_disk_ir_name(name)?;
            return self.ask(slot, generic, handle, law);
        }
        let (key, disk, fi) = match locate_ir_sample(&plan.responses, name, self.script()) {
            Ok(fi) if playing.map(usize::from) == Some(fi) && !self.pending(slot, generic) => {
                return Some(0);
            }
            Ok(fi) => (plan.responses.get(fi)?.0.clone(), None, Some(fi)),
            Err(Some(path)) => (path.to_str()?.to_lowercase(), Some(path), None),
            Err(None) => return None,
        };
        let rate = self.rate;
        self.wanted.retain(|p| (p.0, p.1) != (slot, generic));
        let idx = cache_response(
            &mut self.loaded,
            &key,
            law,
            crate::fx_types::REQUESTS,
            || {
                let owned;
                let sample = match (fi, disk.as_deref().and_then(std::path::Path::to_str)) {
                    (Some(i), _) => &plan.responses.get(i)?.1,
                    (_, Some(p)) => {
                        owned = crate::zone_edits::describe(p)?;
                        &owned
                    }
                    _ => return None,
                };
                crate::response(sample, &law, rate).ok()
            },
        )?;
        let impulse = u16::try_from(self.plan.impulses.len() + idx).ok()?;
        let e = self.effect_mut(-1, slot, generic)?;
        e.kind = ir::EffectKind::Convolution { impulse };
        Some(0)
    }

    pub(crate) fn rebuild_racks(&mut self) {
        self.prepare_wanted();
        let (rate, plan) = (self.rate, Arc::clone(&self.plan));
        let resp = Responses(&plan.impulses, &self.loaded);
        for rack in std::iter::once(&mut self.rack)
            .chain(&mut self.sends)
            .chain(std::iter::once(&mut self.main))
            .chain(self.buses.iter_mut().map(|b| &mut b.rack))
        {
            rack.rebuild(rate, resp);
        }
        for send in self.sends.iter_mut().take(crate::AUX_CHANNELS) {
            send.ensure_aux_lane(rate, resp);
        }
        self.graph.rebuild(rate, resp);
    }

    /// Routes the span through the audio graph and instrument racks (zero RT allocs).
    pub(crate) fn mix_out_multi(
        &mut self,
        outputs: &mut [&mut [[f32; 2]]],
        from: usize,
        len: usize,
    ) {
        self.apply_sidechain_mods();
        let graph = &mut self.graph;
        const MAX_STEMS: usize = 16;
        let count = outputs.len().min(MAX_STEMS);
        let mut stems: [&mut [[f32; 2]]; MAX_STEMS] = std::array::from_fn(|_| &mut [][..]);
        for (dst, out) in stems.iter_mut().zip(outputs.iter_mut().take(count)) {
            if let Some(slice) = out.get_mut(from..from + len) {
                *dst = slice;
            }
        }
        graph.clear(len);
        let has_group_inputs = graph.has_group_inputs();
        if has_group_inputs {
            for &gi in &self.dirty_groups {
                if let Some(slice) = self.group_mix.get(gi).and_then(|m| m.get(..len)) {
                    graph.add_group_audio(u16::try_from(gi).unwrap_or(u16::MAX), slice);
                }
            }
            if self.graph_redirected {
                for &bi in &self.dirty_buses {
                    if let Some(slice) = self.buses.get(bi).and_then(|b| b.mix.get(..len)) {
                        graph.add_bus_audio(bi, slice);
                    }
                }
            }
        }
        let live = Live {
            behaviour: &self.behaviour,
            scripts: &self.script_mods,
            now: self.now,
            seconds: (self.now.0 as f64 / f64::from(self.rate)) as f32,
            tempo: self.tempo,
        };
        let parallel_mask = if !has_group_inputs && self.buses.len() >= pool::BUS_PARALLEL_THRESHOLD
        {
            pool::with_active_pool(|rt_pool| {
                if rt_pool.workers() == 0 || pool::is_in_rt_worker() {
                    return 0;
                }
                let mask = independent_active_bus_mask(&self.buses, len);
                if mask == 0 {
                    return 0;
                }
                rt_pool.parallel_for_mask_mut(
                    &mut self.buses,
                    mask,
                    pool::BUS_PARALLEL_THRESHOLD,
                    |_bi, bus| {
                        if bus.mono
                            && let Some(mix) = bus.mix.get_mut(..len)
                        {
                            for s in mix.iter_mut() {
                                let m = 0.5 * (s[0] + s[1]);
                                *s = [m, m];
                            }
                        }
                        bus.rack.follow(&live);
                        if let Some(mix) = bus.mix.get_mut(..len) {
                            bus.rack.process(mix, &mut [], live.tempo);
                        }
                        bus.rack_preprocessed = true;
                    },
                );
                mask
            })
        } else {
            0
        };
        let buses = kontra_racks::graph::Buses {
            buses: &mut self.buses,
            live: &live,
            taps: &mut self.taps,
            rate: self.rate,
        };
        if let Some(active) = stems.get_mut(..count) {
            graph.process(len, self.tempo, Some(buses), active);
        }
        if parallel_mask != 0 {
            for_each_mask_bit(parallel_mask, |bi| {
                if let Some(bus) = self.buses.get_mut(bi) {
                    bus.rack_preprocessed = false;
                }
            });
        }
        let all_buses_asleep = mark_active_buses(
            &mut self.buses,
            has_group_inputs,
            &mut self.bus_dirty_len,
            &mut self.dirty_buses,
            len,
        );
        let is_silent = |buf: &[[f32; 2]]| !has_audio_stereo(buf);
        let has_bus_ov = self.bus_outputs.iter().any(Option::is_some);
        if has_bus_ov {
            for (bi, pb) in self.plan.buses.iter().enumerate() {
                let Some(ov) = self.bus_outputs.get(bi).copied().flatten() else {
                    continue;
                };
                let planned_stem = pb
                    .to_main
                    .then_some(pb.output)
                    .filter(|&s| usize::from(s) < MAX_STEMS);
                let live_stem = (!matches!(ov, ir::Bus::BYPASS_INSERTS | ir::Bus::DIRECT_MAIN))
                    .then_some(ov)
                    .filter(|&s| usize::from(s) < MAX_STEMS);
                if planned_stem == live_stem {
                    continue;
                }
                let Some(src) = self.buses.get(bi).and_then(|b| b.mix.get(..len)) else {
                    continue;
                };
                if is_silent(src) {
                    continue;
                }
                if let Some(old_s) = planned_stem
                    && let Some(dst) = stems
                        .get_mut(usize::from(old_s))
                        .and_then(|s| s.get_mut(..len))
                {
                    kontra_dsp::core::simd::mix_scaled_stereo(dst, src, -1.0, -1.0);
                }
                if let Some(new_s) = live_stem
                    && let Some(dst) = stems
                        .get_mut(usize::from(new_s))
                        .and_then(|s| s.get_mut(..len))
                {
                    kontra_dsp::core::simd::mix_scaled_stereo(dst, src, 1.0, 1.0);
                }
            }
        }
        let has_special_bus = has_bus_ov || self.has_plan_special_bus;
        if let Some(main_span) = stems.first_mut() {
            let main_silent = is_silent(main_span);
            let direct_dirty = std::mem::take(&mut self.direct_bypass_dirty).min(len);
            let bus_out = |outs: &[Option<u8>], bi: usize, pb: &kontra_plan::Bus| {
                outs.get(bi).copied().flatten().unwrap_or(pb.output)
            };
            let has_bypass_bus = has_special_bus
                && self.plan.buses.iter().enumerate().any(|(bi, pb)| {
                    bus_out(&self.bus_outputs, bi, pb) == ir::Bus::BYPASS_INSERTS
                        && self
                            .buses
                            .get(bi)
                            .and_then(|b| b.mix.get(..len))
                            .is_some_and(has_audio_stereo)
                });
            let bypass_silent = direct_dirty == 0 && !has_bypass_bus;
            let taps_silent = self
                .sends
                .iter()
                .zip(&self.taps)
                .all(|(s, t)| !s.active() || t.get(..len).is_none_or(is_silent));
            let racks_asleep = main_silent
                && bypass_silent
                && taps_silent
                && self.rack.is_asleep()
                && self.sends.iter().all(Rack::is_asleep)
                && self.main.is_asleep();
            if self.has_fx_meters
                && !(racks_asleep
                    && all_buses_asleep
                    && self.dirty_groups.is_empty()
                    && self.dirty_buses.is_empty()
                    && self.behaviour.meters.is_settled())
            {
                self.update_fx_meters(main_span);
            }
            let tempo = self.tempo;
            let run_rack =
                |r: &mut Rack, io: &mut [[f32; 2]], taps: &mut [Box<[[f32; 2]]>], silent: bool| {
                    if silent && r.is_asleep() {
                        r.tick_asleep(io.len());
                        false
                    } else {
                        r.process(io, taps, tempo);
                        sanitize_stereo(io);
                        true
                    }
                };
            if racks_asleep {
                self.rack.tick_asleep(len);
                self.sends
                    .iter_mut()
                    .filter(|s| s.active())
                    .for_each(|s| s.tick_asleep(len));
                self.main.tick_asleep(len);
            } else {
                if self.rack.active() || self.sends.iter().any(Rack::active) {
                    run_rack(&mut self.rack, main_span, &mut self.taps, main_silent);
                    let mut send_mask = 0u64;
                    for (si, (send, tap)) in self.sends.iter_mut().zip(&mut self.taps).enumerate() {
                        let Some(tap) = tap.get_mut(..len).filter(|_| send.active()) else {
                            continue;
                        };
                        if is_silent(tap) && send.is_asleep() {
                            send.tick_asleep(len);
                        } else if si < 64 {
                            send_mask |= 1u64 << si;
                        } else {
                            send.process(tap, &mut [], tempo);
                            sanitize_stereo(tap);
                            kontra_dsp::core::simd::mix_scaled_stereo(main_span, tap, 1.0, 1.0);
                        }
                    }
                    if send_mask != 0 {
                        pool::with_active_pool(|rt_pool| {
                            rt_pool.parallel_for_mask_mut_zip(
                                &mut self.sends,
                                &mut self.taps,
                                send_mask,
                                2,
                                |_si, send, tap| {
                                    if let Some(tap) = tap.get_mut(..len) {
                                        send.process(tap, &mut [], tempo);
                                        sanitize_stereo(tap);
                                    }
                                },
                            );
                        });
                        for_each_mask_bit(send_mask, |si| {
                            if let Some(tap) = self.taps.get(si).and_then(|t| t.get(..len)) {
                                kontra_dsp::core::simd::mix_scaled_stereo(main_span, tap, 1.0, 1.0);
                            }
                        });
                    }
                }
                if has_special_bus {
                    mix_special_buses(
                        &self.plan.buses,
                        &self.bus_outputs,
                        &self.buses,
                        ir::Bus::BYPASS_INSERTS,
                        main_span,
                        len,
                    );
                }
                if direct_dirty > 0
                    && let Some(src) = self.direct_bypass_mix.get_mut(..direct_dirty)
                {
                    if let Some(dst) = main_span.get_mut(..direct_dirty) {
                        kontra_dsp::core::simd::mix_scaled_stereo(dst, src, 1.0, 1.0);
                    }
                    src.fill([0.0; 2]);
                }
                if self.main.active() {
                    let ms = is_silent(main_span);
                    run_rack(&mut self.main, main_span, &mut [], ms);
                }
            }
            let (gain, pan) = (self.instrument.gain * self.expression, self.instrument.pan);
            self.output
                .process(main_span, gain, self.balance.gains(pan));
            if has_special_bus {
                mix_special_buses(
                    &self.plan.buses,
                    &self.bus_outputs,
                    &self.buses,
                    ir::Bus::DIRECT_MAIN,
                    main_span,
                    len,
                );
            }
        }
        for (stem_idx, dirty_slot) in self.direct_stem_dirty.iter_mut().enumerate() {
            let dirty = std::mem::take(dirty_slot).min(len);
            if dirty == 0 {
                continue;
            }
            if let Some(src) = self
                .direct_stem_mix
                .get_mut(stem_idx)
                .and_then(|b| b.get_mut(..dirty))
            {
                if let Some(dst) = stems.get_mut(1 + stem_idx).and_then(|s| s.get_mut(..dirty)) {
                    kontra_dsp::core::simd::mix_scaled_stereo(dst, src, 1.0, 1.0);
                }
                src.fill([0.0; 2]);
            }
        }
        for aux in 0..crate::AUX_CHANNELS {
            let mut dirty = self.aux_dirty.get_mut(aux).map_or(0, std::mem::take);
            let aux_gain = self.extras.aux_levels.get(aux).copied().unwrap_or(1.0);
            let aux_set = self.extras.aux_level_set.get(aux).copied().unwrap_or(false);
            if aux_set
                && aux_gain > 0.0
                && dirty == 0
                && let Some(main_src) = stems.first().and_then(|m| m.get(..len))
                && has_audio_stereo(main_src)
                && let Some(dst) = self.aux_mix.get_mut(aux).and_then(|b| b.get_mut(..len))
            {
                kontra_dsp::core::simd::mix_scaled_stereo(dst, main_src, 1.0, 1.0);
                dirty = len;
            }
            if let Some(send) = self.sends.get_mut(aux) {
                send.sync_aux_slots();
            }
            let aux_send = self.sends.get_mut(aux).and_then(|s| s.aux.as_deref_mut());
            let has_active_send = aux_send.as_deref().is_some_and(Rack::active);
            let send_awake = aux_send
                .as_deref()
                .is_some_and(|s| s.active() && !s.is_asleep());
            if dirty == 0 && !send_awake {
                if has_active_send && let Some(send) = aux_send {
                    send.tick_asleep(len);
                }
                continue;
            }
            let active_len = if has_active_send { len } else { dirty.min(len) };
            if let Some(src) = self
                .aux_mix
                .get_mut(aux)
                .and_then(|b| b.get_mut(..active_len))
            {
                if (aux_gain - 1.0).abs() > 1e-6 {
                    for frame in src.iter_mut() {
                        frame[0] *= aux_gain;
                        frame[1] *= aux_gain;
                    }
                }
                if let Some(send) = aux_send.filter(|s| s.active()) {
                    send.process(src, &mut [], self.tempo);
                }
                sanitize_stereo(src);
                let mut peak = self.aux_peaks.get(aux).copied().unwrap_or([0.0; 2]);
                for &[l, r] in src.iter() {
                    (peak[0], peak[1]) = (peak[0].max(l.abs()), peak[1].max(r.abs()));
                }
                if let Some(slot) = self.aux_peaks.get_mut(aux) {
                    *slot = peak;
                }
                if let Some(dst) = stems.get_mut(1 + aux).and_then(|s| s.get_mut(..active_len)) {
                    kontra_dsp::core::simd::mix_scaled_stereo(dst, src, 1.0, 1.0);
                }
                src.fill([0.0; 2]);
            }
        }
        if let Some(active) = stems.get_mut(..count) {
            sanitize_stems(active);
        }
    }

    fn update_fx_meters(&mut self, main_span: &[[f32; 2]]) {
        let (rate, len) = (self.rate, main_span.len());
        self.behaviour
            .meters
            .update_slice(-1, 1, &self.plan.inserts, main_span, rate);
        self.behaviour
            .meters
            .update_slice(-1, 0, &self.plan.main, main_span, rate);
        for (bi, bus) in self.buses.iter().enumerate() {
            let generic = if bi == 0 {
                -1
            } else {
                crate::params::BUS_OFFSET + bi as i32 - 1
            };
            if let Some(pb) = self.plan.buses.get(bi) {
                self.behaviour.meters.update_slice(
                    -1,
                    generic,
                    &pb.inserts,
                    bus.mix.get(..len).unwrap_or(main_span),
                    rate,
                );
            }
        }
        for &gi in &self.dirty_groups {
            if let (Some(g), Some(span)) = (
                self.groups.get(gi),
                self.group_mix.get(gi).and_then(|m| m.get(..len)),
            ) {
                self.behaviour
                    .meters
                    .update_slice(gi as i32, -1, &g.inserts, span, rate);
            }
        }
    }

    /// Minimum active rack parts before fanning out multi-part rendering across workers.
    pub const RT_PART_PARALLEL_THRESHOLD: usize = pool::PART_PARALLEL_THRESHOLD;

    /// Creates an owned RT worker pool handle sized from `KONTRA_RT_THREADS` (or host cores).
    /// Dropping the returned handle shuts down and joins every worker thread cleanly.
    #[must_use]
    pub fn new_rt_pool_handle() -> Box<dyn Any + Send + Sync> {
        Box::new(pool::RtPool::from_env())
    }

    /// Creates an owned RT worker pool handle with an explicit background worker count
    /// (`0` = deterministic single-threaded inline execution, zero OS threads spawned).
    #[must_use]
    pub fn new_rt_pool_handle_with_workers(workers: usize) -> Box<dyn Any + Send + Sync> {
        Box::new(pool::RtPool::new(workers))
    }

    /// Default background worker count respecting `KONTRA_RT_THREADS` (capped at 6).
    #[must_use]
    pub fn default_rt_workers() -> usize {
        pool::default_worker_count()
    }
    /// Number of background worker threads owned by a handle from [`Self::new_rt_pool_handle`].
    #[must_use]
    pub fn rt_pool_workers(handle: &(dyn Any + Send + Sync)) -> usize {
        handle
            .downcast_ref::<pool::RtPool>()
            .map_or(0, pool::RtPool::workers)
    }

    /// Binds `handle` as the thread-local active RT pool for the duration of `f`.
    pub fn with_rt_pool<R>(handle: &(dyn Any + Send + Sync), f: impl FnOnce() -> R) -> R {
        if let Some(p) = handle.downcast_ref::<pool::RtPool>() {
            pool::with_pool(p, f)
        } else {
            f()
        }
    }

    /// Executes `f(index)` in parallel on `handle` when `num_tasks >= min_tasks`.
    pub fn rt_pool_parallel_for<F: Fn(usize) + Sync>(
        handle: &(dyn Any + Send + Sync),
        num_tasks: usize,
        min_tasks: usize,
        f: F,
    ) {
        if let Some(p) = handle.downcast_ref::<pool::RtPool>() {
            p.parallel_for(num_tasks, min_tasks, f);
        } else {
            (0..num_tasks).for_each(f);
        }
    }

    /// Executes `f(index, &mut items[index])` across disjoint slice elements on `handle`.
    pub fn rt_pool_parallel_for_mut<T: Send, F: Fn(usize, &mut T) + Sync>(
        handle: &(dyn Any + Send + Sync),
        items: &mut [T],
        min_items: usize,
        f: F,
    ) {
        if let Some(p) = handle.downcast_ref::<pool::RtPool>() {
            p.parallel_for_mut(items, min_items, f);
        } else {
            items.iter_mut().enumerate().for_each(|(i, x)| f(i, x));
        }
    }

    /// Executes `f(index, &mut items[index])` for every set bit in `mask` on `handle`.
    pub fn rt_pool_parallel_for_mask_mut<T: Send, F: Fn(usize, &mut T) + Sync>(
        handle: &(dyn Any + Send + Sync),
        items: &mut [T],
        mask: u64,
        min_items: usize,
        f: F,
    ) {
        if let Some(p) = handle.downcast_ref::<pool::RtPool>() {
            p.parallel_for_mask_mut(items, mask, min_items, f);
        } else {
            for_each_mask_bit(mask, |idx| {
                if let Some(item) = items.get_mut(idx) {
                    f(idx, item);
                }
            });
        }
    }

    /// Executes `f(index, &mut a[index], &mut b[index])` for every set bit in `mask` on `handle`.
    pub fn rt_pool_parallel_for_mask_mut_zip<
        A: Send,
        B: Send,
        F: Fn(usize, &mut A, &mut B) + Sync,
    >(
        handle: &(dyn Any + Send + Sync),
        a: &mut [A],
        b: &mut [B],
        mask: u64,
        min_items: usize,
        f: F,
    ) {
        if let Some(p) = handle.downcast_ref::<pool::RtPool>() {
            p.parallel_for_mask_mut_zip(a, b, mask, min_items, f);
        } else {
            for_each_mask_bit(mask, |idx| {
                if let (Some(ia), Some(ib)) = (a.get_mut(idx), b.get_mut(idx)) {
                    f(idx, ia, ib);
                }
            });
        }
    }

    /// Partitions `0..count` into deterministic contiguous chunks on `handle`, returning
    /// the number of chunks executed (`1..=7`) for fixed-order reduction.
    pub fn rt_pool_parallel_voice_chunks<F: Fn(usize, Range<usize>) + Sync>(
        handle: &(dyn Any + Send + Sync),
        count: usize,
        min_per_worker: usize,
        f: F,
    ) -> usize {
        if let Some(p) = handle.downcast_ref::<pool::RtPool>() {
            pool::parallel_voice_chunks(p, count, min_per_worker, f)
        } else if count == 0 {
            0
        } else {
            f(0, 0..count);
            1
        }
    }

    /// Activates hardware FTZ+DAZ (`DenormalGuard`) on the calling thread for the duration of `f`.
    #[inline]
    pub fn with_denormal_guard<R>(f: impl FnOnce() -> R) -> R {
        let _guard = pool::DenormalGuard::new();
        f()
    }

    /// Returns `true` when executing inside an active RT pool parallel region (worker or leader).
    #[must_use]
    #[inline]
    pub fn is_in_rt_worker() -> bool {
        pool::is_in_rt_worker()
    }
}

#[inline]
fn for_each_mask_bit(mut bits: u64, mut f: impl FnMut(usize)) {
    while bits != 0 {
        f(bits.trailing_zeros() as usize);
        bits &= bits - 1;
    }
}

#[inline]
fn mix_special_buses(
    plan_buses: &[kontra_plan::Bus],
    bus_outputs: &[Option<u8>],
    buses: &[crate::buses::BusState],
    target: u8,
    dst: &mut [[f32; 2]],
    len: usize,
) {
    for (bi, pb) in plan_buses.iter().enumerate() {
        if bus_outputs.get(bi).copied().flatten().unwrap_or(pb.output) == target
            && let Some(src) = buses.get(bi).and_then(|b| b.mix.get(..len))
        {
            kontra_dsp::core::simd::mix_scaled_stereo(dst, src, 1.0, 1.0);
        }
    }
}
