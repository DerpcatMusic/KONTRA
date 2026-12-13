//! Engine rack plumbing: impulse loads, off-thread rack swaps, and audio-graph mixdown.

#[path = "pool.rs"]
pub(crate) mod pool;

use crate::{Engine, Plan};
pub(crate) use kontra_effects::processors::{Dsp, Responses, convolver, processor};
use kontra_effects::stem;
use kontra_ir as ir;
pub(crate) use kontra_racks::rack::{Live, Rack};
use std::any::Any;
use std::ops::Range;
use std::sync::Arc;

struct PreparedGroupRacks {
    mutated: Vec<(usize, Vec<Option<ir::Effect>>)>,
    voice_units: Box<[Arc<[crate::voice_rack::Unit]>]>,
    built: crate::filters::BuiltChains,
    voice_racks: Vec<Vec<crate::voice_rack::Unit>>,
    voice_comb_lines: Vec<Vec<[f32; 2]>>,
    most_units: usize,
    comb_frames: usize,
}

/// Off-thread pre-built rack replacements swapped into the live engine with zero RT allocs.
#[derive(Default)]
pub struct PreparedRacks {
    program: Option<Rack>,
    buses: Vec<(usize, Rack)>,
    groups: Option<PreparedGroupRacks>,
    knobs: Option<Vec<(ir::RackAt, u8, kontra_behaviour::Positions)>>,
    dirty_knobs: Vec<ir::RackAt>,
    route: Option<Box<crate::buses::Reroute>>,
}

impl PreparedRacks {
    /// Builds replacement racks and chains from `plan` at `rate` for dirty targets. Not real-time.
    #[must_use]
    pub fn build(
        plan: &Plan,
        rate: u32,
        program: bool,
        dirty_buses: &[usize],
        dirty_groups: &[usize],
    ) -> Self {
        let (rate, impulses) = (rate.max(1), Responses(&plan.impulses, &[]));
        let mut dirty_knobs = Vec::new();
        let prog_rack = program.then(|| {
            dirty_knobs.push(ir::RackAt::Inserts);
            Rack::new(&plan.inserts, rate, &plan.impulses)
        });
        let mut bus_racks = Vec::new();
        for &b in dirty_buses {
            if !bus_racks.iter().any(|(idx, _)| *idx == b)
                && let Some(bus) = plan.buses.get(b)
            {
                match b.checked_sub(1).map(u8::try_from) {
                    None => dirty_knobs.push(ir::RackAt::MainBus),
                    Some(Ok(s)) => dirty_knobs.push(ir::RackAt::Bus(s)),
                    Some(Err(_)) => {}
                }
                bus_racks.push((
                    b,
                    Rack::routed(&bus.inserts, rate, impulses, &bus.mods, &bus.blends)
                        .with_lfos(&bus.lfos),
                ));
            }
        }
        let mut mutated = Vec::new();
        for &g in dirty_groups {
            if !mutated.iter().any(|(idx, _)| *idx == g)
                && let Some(group) = plan.groups.get(g)
            {
                if let Ok(gid) = u32::try_from(g) {
                    dirty_knobs.push(ir::RackAt::Group(gid));
                }
                mutated.push((g, group.inserts.clone()));
            }
        }
        let groups = (!mutated.is_empty()).then(|| {
            let voice_units: Box<[Arc<[crate::voice_rack::Unit]>]> = plan
                .groups
                .iter()
                .map(|g| crate::voice_rack::template(g, rate))
                .collect();
            let has_graph = plan.graph.as_ref().is_some_and(|g| {
                g.nodes
                    .iter()
                    .any(|n| matches!(n.kind, ir::GraphNodeKind::GroupInput { .. }))
            });
            let built = crate::filters::build_chains_for(
                &plan.groups,
                &voice_units,
                &plan.impulses,
                plan.buses.len(),
                has_graph,
                rate,
            );
            let most_units = voice_units.iter().map(|u| u.len()).max().unwrap_or(0);
            let comb_frames = voice_units
                .iter()
                .map(|u| crate::voice_rack::combs(u))
                .max()
                .unwrap_or(0)
                * crate::voice_rack::comb_line(rate);
            let pool = 2 * plan.voices + 1;
            PreparedGroupRacks {
                mutated,
                voice_units,
                built,
                voice_racks: (0..if most_units > 0 { pool } else { 0 })
                    .map(|_| Vec::with_capacity(most_units))
                    .collect(),
                voice_comb_lines: (0..if comb_frames > 0 { pool } else { 0 })
                    .map(|_| vec![[0.0; 2]; comb_frames])
                    .collect(),
                most_units,
                comb_frames,
            }
        });
        let mut knobs = Vec::with_capacity(plan.slot_models.len() + crate::fx_types::REQUESTS * 2);
        knobs.extend(
            plan.slot_models
                .iter()
                .map(|(at, s, m)| (*at, *s, kontra_behaviour::positions(m))),
        );
        Self {
            program: prog_rack,
            buses: bus_racks,
            groups,
            knobs: Some(knobs),
            dirty_knobs,
            route: None,
        }
    }

    #[must_use]
    pub fn route(mut self, plan: &Plan, rate: u32, bus: usize) -> Self {
        self.route = Some(crate::buses::Reroute::new(plan, rate, bus));
        self
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.program.is_none()
            && self.buses.is_empty()
            && self.groups.is_none()
            && self.route.is_none()
    }
}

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
        for (b, rack) in &mut racks.buses {
            if let Some(bus) = self.buses.get_mut(*b) {
                std::mem::swap(&mut bus.rack, rack);
            }
        }
        if let Some(g) = &mut racks.groups {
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
        self.refresh_all(None);
    }
}

impl Engine {
    /// Loads a library or file impulse response into convolution `(slot, generic)`.
    pub(crate) fn load_ir_sample(&mut self, name: &str, slot: i32, generic: i32) -> Option<i32> {
        let stem = stem(name);
        let plan = Arc::clone(&self.plan);
        let Some(found) = plan
            .responses
            .iter()
            .position(|(n, _)| n.eq_ignore_ascii_case(stem))
        else {
            return self.load_ir_file(name, slot, generic);
        };
        let (_, sample) = plan.responses.get(found)?;
        let (playing, law) = self.playing(slot, generic)?;
        if playing.map(usize::from) == Some(found) && !self.pending(slot, generic) {
            return Some(0);
        }
        if !self.building && !self.running.is(crate::script::Kind::Init) {
            return self.ask(slot, generic, u16::try_from(found).ok()?, law);
        }
        self.wanted.retain(|p| (p.0, p.1) != (slot, generic));
        self.install_response(stem, sample, (slot, generic), law)
    }

    fn load_ir_file(&mut self, path: &str, slot: i32, generic: i32) -> Option<i32> {
        if (!self.building && !self.running.is(crate::script::Kind::Init))
            || !path.contains(['/', '\\'])
        {
            return None;
        }
        let (sample, (_, law)) = (
            crate::zone_edits::describe(path)?,
            self.playing(slot, generic)?,
        );
        self.wanted.retain(|p| (p.0, p.1) != (slot, generic));
        self.install_response(&path.to_lowercase(), &sample, (slot, generic), law)
    }

    fn install_response(
        &mut self,
        key: &str,
        sample: &ir::Sample,
        (slot, generic): (i32, i32),
        law: ir::Impulse,
    ) -> Option<i32> {
        let index = match self
            .loaded
            .iter()
            .position(|(n, l, _)| n.eq_ignore_ascii_case(key) && *l == law)
        {
            Some(j) => j,
            None => {
                let r = crate::response(sample, &law, self.rate).ok()?;
                self.loaded.push((key.to_lowercase(), law, r));
                self.loaded.reserve(crate::fx_types::REQUESTS);
                self.loaded.len() - 1
            }
        };
        let index = u16::try_from(self.plan.impulses.len() + index).ok()?;
        if let Some(e) = self.effect_mut(-1, slot, generic) {
            e.kind = ir::EffectKind::Convolution { impulse: index };
        }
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
            independent_active_bus_mask(&self.buses, len)
        } else {
            0
        };
        if parallel_mask != 0 {
            let mut saved_slots: [(usize, Box<[Option<ir::Effect>]>); 64] =
                std::array::from_fn(|_| (0, Box::default()));
            let mut saved_count = 0usize;
            let ran_parallel = pool::with_active_pool(|rt_pool| {
                if rt_pool.workers() == 0 || pool::is_in_rt_worker() {
                    return false;
                }
                rt_pool.parallel_for_mask_mut(
                    &mut self.buses,
                    parallel_mask,
                    pool::BUS_PARALLEL_THRESHOLD,
                    |_bi, bus| {
                        bus.rack.follow(&live);
                        if let Some(mix) = bus.mix.get_mut(..len) {
                            bus.rack.process(mix, &mut [], live.tempo);
                        }
                    },
                );
                true
            });
            if ran_parallel {
                let mut bits = parallel_mask;
                while bits != 0 {
                    let bi = bits.trailing_zeros() as usize;
                    bits &= bits - 1;
                    if let (Some(bus), Some(entry)) =
                        (self.buses.get_mut(bi), saved_slots.get_mut(saved_count))
                    {
                        *entry = (bi, std::mem::take(&mut bus.rack.slots));
                        saved_count += 1;
                    }
                }
            }
            let buses = kontra_racks::graph::Buses {
                buses: &mut self.buses,
                live: &live,
                taps: &mut self.taps,
                rate: self.rate,
            };
            if let Some(active) = stems.get_mut(..count) {
                graph.process(len, self.tempo, Some(buses), active);
            }
            for (bi, slots) in saved_slots.iter_mut().take(saved_count) {
                if let Some(bus) = self.buses.get_mut(*bi) {
                    bus.rack.slots = std::mem::take(slots);
                }
            }
        } else {
            let buses = kontra_racks::graph::Buses {
                buses: &mut self.buses,
                live: &live,
                taps: &mut self.taps,
                rate: self.rate,
            };
            if let Some(active) = stems.get_mut(..count) {
                graph.process(len, self.tempo, Some(buses), active);
            }
        }
        let mut all_buses_asleep = true;
        if !has_group_inputs {
            let (dl, db) = (&mut self.bus_dirty_len, &mut self.dirty_buses);
            for (bi, bus) in self.buses.iter().enumerate() {
                let asleep = bus.rack.is_asleep();
                all_buses_asleep &= asleep;
                if bus.rack.active() && !asleep {
                    crate::filters::mark_dirty(dl, db, bi, len);
                }
                if !asleep || dl.get(bi).copied().unwrap_or(0) > 0 {
                    for s in bus.sends.iter().filter(|s| s.bus > bi) {
                        crate::filters::mark_dirty(dl, db, s.bus, len);
                    }
                }
            }
        } else {
            all_buses_asleep = self.buses.iter().all(|b| b.rack.is_asleep());
        }
        if let Some(main_span) = stems.first_mut() {
            let is_silent = |buf: &[[f32; 2]]| buf.iter().all(|&f| f == [0.0; 2]);
            let main_silent = is_silent(main_span);
            let direct_dirty = std::mem::take(&mut self.direct_bypass_dirty).min(len);
            let has_bypass_bus = self.plan.buses.iter().enumerate().any(|(bi, pb)| {
                pb.output == ir::Bus::BYPASS_INSERTS
                    && self
                        .buses
                        .get(bi)
                        .and_then(|b| b.mix.get(..len))
                        .is_some_and(|m| !is_silent(m))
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
            if !(racks_asleep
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
                    for (send, tap) in self.sends.iter_mut().zip(&mut self.taps) {
                        if let Some(tap) = tap.get_mut(..len).filter(|_| send.active()) {
                            let s = is_silent(tap);
                            if run_rack(send, tap, &mut [], s) {
                                kontra_dsp::core::simd::mix_scaled_stereo(main_span, tap, 1.0, 1.0);
                            }
                        }
                    }
                }
                // Buses routed to BYPASS_INSERTS (-2) and direct-out groups skip Instrument Insert FX
                // and join the main mix directly before Main FX and the Instrument Output fader.
                for (bi, pb) in self.plan.buses.iter().enumerate() {
                    if pb.output == ir::Bus::BYPASS_INSERTS
                        && let Some(src) = self.buses.get(bi).and_then(|b| b.mix.get(..len))
                    {
                        kontra_dsp::core::simd::mix_scaled_stereo(main_span, src, 1.0, 1.0);
                    }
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
                && !main_src.iter().all(|&f| f == [0.0; 2])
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
        if let Some(rt_pool) = handle.downcast_ref::<pool::RtPool>() {
            pool::with_pool(rt_pool, f)
        } else {
            f()
        }
    }

    /// Executes `f(index)` in parallel on `handle` when `num_tasks >= min_tasks`.
    pub fn rt_pool_parallel_for<F>(
        handle: &(dyn Any + Send + Sync),
        num_tasks: usize,
        min_tasks: usize,
        f: F,
    ) where
        F: Fn(usize) + Sync,
    {
        if let Some(rt_pool) = handle.downcast_ref::<pool::RtPool>() {
            rt_pool.parallel_for(num_tasks, min_tasks, f);
        } else {
            for idx in 0..num_tasks {
                f(idx);
            }
        }
    }

    /// Executes `f(index, &mut items[index])` across disjoint slice elements on `handle`.
    pub fn rt_pool_parallel_for_mut<T: Send, F>(
        handle: &(dyn Any + Send + Sync),
        items: &mut [T],
        min_items: usize,
        f: F,
    ) where
        F: Fn(usize, &mut T) + Sync,
    {
        if let Some(rt_pool) = handle.downcast_ref::<pool::RtPool>() {
            rt_pool.parallel_for_mut(items, min_items, f);
        } else {
            for (idx, item) in items.iter_mut().enumerate() {
                f(idx, item);
            }
        }
    }

    /// Executes `f(index, &mut items[index])` for every set bit in `mask` on `handle`.
    pub fn rt_pool_parallel_for_mask_mut<T: Send, F>(
        handle: &(dyn Any + Send + Sync),
        items: &mut [T],
        mask: u64,
        min_items: usize,
        f: F,
    ) where
        F: Fn(usize, &mut T) + Sync,
    {
        if let Some(rt_pool) = handle.downcast_ref::<pool::RtPool>() {
            rt_pool.parallel_for_mask_mut(items, mask, min_items, f);
        } else {
            let mut bits = mask;
            while bits != 0 {
                let idx = bits.trailing_zeros() as usize;
                bits &= bits - 1;
                if let Some(item) = items.get_mut(idx) {
                    f(idx, item);
                }
            }
        }
    }

    /// Executes `f(index, &mut a[index], &mut b[index])` for every set bit in `mask` on `handle`.
    pub fn rt_pool_parallel_for_mask_mut_zip<A: Send, B: Send, F>(
        handle: &(dyn Any + Send + Sync),
        a: &mut [A],
        b: &mut [B],
        mask: u64,
        min_items: usize,
        f: F,
    ) where
        F: Fn(usize, &mut A, &mut B) + Sync,
    {
        if let Some(rt_pool) = handle.downcast_ref::<pool::RtPool>() {
            rt_pool.parallel_for_mask_mut_zip(a, b, mask, min_items, f);
        } else {
            let mut bits = mask;
            while bits != 0 {
                let idx = bits.trailing_zeros() as usize;
                bits &= bits - 1;
                if let (Some(ia), Some(ib)) = (a.get_mut(idx), b.get_mut(idx)) {
                    f(idx, ia, ib);
                }
            }
        }
    }

    /// Partitions `0..count` into deterministic contiguous chunks on `handle`, returning
    /// the number of chunks executed (`1..=7`) for fixed-order reduction.
    pub fn rt_pool_parallel_voice_chunks<F>(
        handle: &(dyn Any + Send + Sync),
        count: usize,
        min_per_worker: usize,
        f: F,
    ) -> usize
    where
        F: Fn(usize, Range<usize>) + Sync,
    {
        if let Some(rt_pool) = handle.downcast_ref::<pool::RtPool>() {
            pool::parallel_voice_chunks(rt_pool, count, min_per_worker, f)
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

/// Returns a bitmask of buses (`0..64`) whose racks are active (non-asleep or receiving audio)
/// and completely independent of earlier buses / shared instrument send taps.
/// Returns `0` when fewer than [`pool::BUS_PARALLEL_THRESHOLD`] buses qualify.
fn independent_active_bus_mask(buses: &[crate::BusState], len: usize) -> u64 {
    let limit = buses.len().min(64);
    let mut receives_send_mask = 0u64;
    for (bi, bus) in buses.iter().enumerate().take(limit) {
        for s in &bus.sends {
            if s.bus > bi && s.bus < limit {
                receives_send_mask |= 1u64 << s.bus;
            }
        }
    }

    let mut eligible_mask = 0u64;
    for (bi, bus) in buses.iter().enumerate().take(limit) {
        if (receives_send_mask & (1u64 << bi)) != 0 {
            continue;
        }
        if !bus.rack.active() {
            continue;
        }
        if bus.sends.iter().any(|s| s.pre_fx) {
            continue;
        }
        let has_audio = bus
            .mix
            .get(..len)
            .is_some_and(|m| m.iter().any(|&f| f != [0.0; 2]));
        if !has_audio && bus.rack.is_asleep() {
            continue;
        }
        if !rack_is_parallel_safe(&bus.rack) {
            continue;
        }
        eligible_mask |= 1u64 << bi;
    }

    if (eligible_mask.count_ones() as usize) >= pool::BUS_PARALLEL_THRESHOLD {
        eligible_mask
    } else {
        0
    }
}

/// Returns `true` if `rack` has no active slots writing shared instrument send taps
/// or reading earlier-bus external sidechain keys.
fn rack_is_parallel_safe(rack: &Rack) -> bool {
    for slot in &rack.slots {
        let Some(effect) = slot.as_ref() else {
            continue;
        };
        if effect.bypass {
            continue;
        }
        match &effect.kind {
            ir::EffectKind::Sends(_) => return false,
            ir::EffectKind::Compressor(c) if c.sidechain_bus.is_some() => return false,
            ir::EffectKind::Gate(g) if g.sidechain_bus.is_some() => return false,
            ir::EffectKind::MultibandComp(m) if m.sidechain_bus.is_some() => return false,
            _ => {}
        }
    }
    true
}
