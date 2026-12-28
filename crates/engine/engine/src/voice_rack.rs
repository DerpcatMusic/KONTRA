//! The engine's side of the per-voice racks (kontra-racks): building and
//! tuning each voice's units for its note.

use kontra_ir as ir;

use crate::ledger::Note;
use crate::modulators::Age;
use crate::{Engine, Group, Zone, mod_bits};
pub(crate) use kontra_racks::voice_rack::{
    Kind, MIN_DAMPING, Ramp, Tune, Unit, comb_line, combs, process, start, template, tune_unit,
};

type EqVal = Option<([ir::Bell; 4], Option<(Option<f32>, Option<f32>)>)>;

#[derive(Clone, Copy)]
enum EqSlotCache {
    Unset,
    VoiceDependent,
    Shared(EqVal),
}

/// Epoch-tagged per-group cache for shared voice-EQ tuning (pre-allocated, zero RT alloc).
pub(crate) struct EqSpanCache {
    epoch: u32,
    entries: Box<[(u32, u8, [EqSlotCache; crate::voice_gain::RACK_CACHE_SLOTS])]>,
}

impl EqSpanCache {
    pub(crate) fn new(groups: usize) -> Self {
        let init = (
            0,
            u8::MAX,
            [EqSlotCache::Unset; crate::voice_gain::RACK_CACHE_SLOTS],
        );
        Self {
            epoch: 0,
            entries: vec![init; groups].into(),
        }
    }
    #[inline]
    pub(crate) fn begin(&mut self) {
        self.epoch = self.epoch.wrapping_add(1);
        if self.epoch == 0 {
            self.entries.iter_mut().for_each(|e| e.0 = 0);
            self.epoch = 1;
        }
    }
    #[inline]
    fn get(&self, g: usize, ch: u8, ins: usize) -> Option<EqSlotCache> {
        let e = self.entries.get(g)?;
        (e.0 == self.epoch && e.1 == ch)
            .then(|| e.2.get(ins).copied())
            .flatten()
    }
    #[inline]
    fn set(&mut self, g: usize, ch: u8, ins: usize, val: EqSlotCache) {
        if let Some(e) = self.entries.get_mut(g) {
            if e.0 != self.epoch || e.1 != ch {
                *e = (
                    self.epoch,
                    ch,
                    [EqSlotCache::Unset; crate::voice_gain::RACK_CACHE_SLOTS],
                );
            }
            if let Some(slot) = e.2.get_mut(ins) {
                *slot = val;
            }
        }
    }
}

#[inline]
fn eq_val_to_tune(res: EqVal) -> Option<Tune<'static>> {
    res.map(|(b, p)| p.map_or(Tune::Eq(b), |(hp, lp)| Tune::EqPass(b, hp, lp)))
}

#[inline]
fn opt_hz_close(a: Option<f32>, b: Option<f32>) -> bool {
    a.zip(b).map_or(a.is_none() && b.is_none(), |(x, y)| {
        (x - y).abs() <= 1e-6 * y.max(1.0)
    })
}

#[inline]
fn bells_close(a: &[ir::Bell; 4], b: &[ir::Bell; 4]) -> bool {
    a.iter().zip(b).all(|(x, y)| {
        x.shape == y.shape
            && (x.hz - y.hz).abs() <= 1e-6 * y.hz.max(1.0)
            && (x.q - y.q).abs() <= 1e-6
            && (x.gain_db - y.gain_db).abs() <= 1e-6
    })
}

#[inline]
pub(crate) fn resolve_filter(
    f: ir::Filter,
    offset_hz: f32,
    octaves: f32,
    q: f32,
    resonance: f32,
) -> (f32, [f32; 3]) {
    let hz = if octaves == 0.0 {
        f.hz
    } else {
        f.hz * kontra_dsp::core::math::fast_exp2_f32(f.octaves * octaves)
    };
    let hz = if offset_hz == 0.0 {
        hz
    } else {
        (hz + offset_hz).max(1.0)
    };
    let q_scale = if q == 0.0 {
        1.0
    } else {
        kontra_dsp::core::math::fast_exp2_f32(-f.q_octaves * q)
    };
    (
        hz,
        f.damping
            .map(|k| ((2.0 - (2.0 - k) * resonance) * q_scale).max(MIN_DAMPING)),
    )
}

#[inline]
pub(crate) fn resolve_comb(c: ir::Comb, octaves: f32, resonance: f32) -> (f32, f32) {
    let hz = if octaves == 0.0 {
        c.hz
    } else {
        c.hz * kontra_dsp::core::math::fast_exp2_f32(c.octaves * octaves)
    };
    (
        hz.clamp(ir::COMB_LOWEST_HZ, 20_000.0),
        (c.feedback * resonance).clamp(0.0, 0.999),
    )
}

impl Engine {
    #[inline]
    fn group_insert(&self, zone: &Zone, insert: u8) -> Option<(&Group, &ir::Effect)> {
        let group = self.groups.get(zone.group as usize)?;
        Some((group, group.inserts.get(usize::from(insert))?.as_ref()?))
    }

    pub(crate) fn build_voice_racks(&mut self) {
        let rate = self.rate;
        self.voice_units = self.groups.iter().map(|g| template(g, rate)).collect();
        let most = self.voice_units.iter().map(|u| u.len()).max().unwrap_or(0);
        let lines = self.voice_units.iter().map(|u| combs(u)).max().unwrap_or(0) * comb_line(rate);
        for slot in &mut self.voices {
            slot.rack = Vec::with_capacity(most);
            // Reserve alone leaves large inline units demand-paged until note-on.
            // Keep the vector empty while committing its backing storage.
            slot.rack
                .spare_capacity_mut()
                .fill_with(std::mem::MaybeUninit::zeroed);
            std::hint::black_box(slot.rack.spare_capacity_mut());
            slot.comb_lines = vec![[0.0; 2]; lines];
            // Commit physical pages off-RT (glibc calloc returns zero-filled demand-paged memory).
            for chunk in slot.comb_lines.chunks_mut(512) {
                if let Some(first) = chunk.first_mut() {
                    *first = [0.0; 2];
                }
            }
            std::hint::black_box(slot.comb_lines.as_mut_slice());
            if slot.voice.is_active()
                && let Some(units) = self
                    .plan
                    .zones
                    .get(slot.zone)
                    .and_then(|z| self.voice_units.get(z.group as usize))
            {
                slot.rack.extend_from_slice(units);
            }
        }
    }

    pub(crate) fn start_rack(&mut self, i: usize, zone: &Zone, note: &Note, age: Age) {
        let template = self
            .voice_units
            .get(zone.group as usize)
            .map_or(&[][..], AsRef::as_ref);
        let seed = self.now.0 as u32 ^ (i as u32).wrapping_mul(0x9e37_79b9);
        if let Some(slot) = self.voices.get_mut(i) {
            slot.rack.clear();
            if template.is_empty() {
                return;
            }
            slot.rack.extend_from_slice(template);
            let mut lines_needed = 0;
            for u in &mut slot.rack {
                match &mut u.kind {
                    Kind::Crush(c) => c.reseed(seed),
                    Kind::Comb(_) => lines_needed += 1,
                    _ => {}
                }
            }
            // Slots reserve space for the largest group. Only clear the
            // contiguous lines assigned to this template on reuse.
            if lines_needed != 0
                && let Some(lines) = slot
                    .comb_lines
                    .get_mut(..lines_needed * comb_line(self.rate))
            {
                start(&mut slot.rack, lines);
            }
        }
        self.retune_rack(i, zone, note, age);
    }

    pub(crate) fn retune_rack(&mut self, i: usize, zone: &Zone, note: &Note, age: Age) {
        self.retune_rack_cached(i, zone, note, age, None, false);
    }

    pub(crate) fn retune_rack_cached(
        &mut self,
        i: usize,
        zone: &Zone,
        note: &Note,
        age: Age,
        cache: Option<&crate::voice_gain::GroupModCache>,
        timed_only: bool,
    ) {
        let (rate, count) = (self.rate, self.voices.get(i).map_or(0, |s| s.rack.len()));
        for n in 0..count {
            let Some(u) = self.voices.get(i).and_then(|s| s.rack.get(n)) else {
                continue;
            };
            let insert = u.insert;
            let Some((_, base_eff)) = self.group_insert(zone, insert) else {
                continue;
            };
            if base_eff.bypass {
                continue;
            }
            let filter_template = match base_eff.kind {
                ir::EffectKind::Filter(f) => Some(f),
                _ => None,
            };
            let mut ramp = None;
            let bit = if usize::from(insert) < crate::voice_gain::RACK_CACHE_SLOTS {
                1u8 << insert
            } else {
                0
            };
            let ec_no_route = cache.is_some_and(|c| {
                bit != 0 && (c.effect_valid & bit) != 0 && (c.effect_any_route & bit) == 0
            });
            let effect = match u.kind {
                Kind::Filter(_) | Kind::Eq(_) | Kind::Comb(_) | Kind::Clocked(_) | Kind::Matrix => {
                    None
                }
                _ => {
                    if ec_no_route {
                        if timed_only {
                            continue;
                        }
                        Some(base_eff.kind.clone())
                    } else {
                        self.voice_effect(zone, insert, note, age)
                    }
                }
            };
            let tune = match u.kind {
                Kind::Matrix => None,
                Kind::Filter(_) => self
                    .voice_filter_cached(zone, insert, note, age, cache)
                    .map(|(hz, k)| Tune::Filter(hz, k)),
                Kind::Eq(_) => self.voice_eq_tune_cached(zone, insert, note, age, cache),
                Kind::Comb(_) => self
                    .voice_comb_cached(zone, insert, note, age, cache)
                    .map(|(hz, g)| Tune::Comb(hz, g)),
                Kind::Clocked(_) => self
                    .voice_clocked_cached(zone, insert, note, age, cache)
                    .map(Tune::Clocked),
                Kind::Shaper(_) | Kind::Strip(..) | Kind::Crush(_) => {
                    if !ec_no_route {
                        let len = (crate::MAX_SPAN - self.now.0 % crate::MAX_SPAN) as u32;
                        let dt = len as f32 / rate as f32;
                        let next = self.voice_effect(
                            zone,
                            insert,
                            note,
                            Age {
                                held: age.held + dt,
                                now: age.now + dt,
                                ..age
                            },
                        );
                        if let (Some(from), Some(to)) = (&effect, next)
                            && *from != to
                        {
                            ramp = Some(Ramp {
                                from: from.clone(),
                                to,
                                at: 0,
                                len,
                            });
                        }
                    }
                    effect.as_ref().map(Tune::Effect)
                }
                _ => effect.as_ref().map(Tune::Effect),
            };
            let Some((u, t)) = self
                .voices
                .get_mut(i)
                .and_then(|s| s.rack.get_mut(n))
                .zip(tune)
            else {
                continue;
            };
            let unchanged = match (&u.tuned, &t) {
                (Some(ir::EffectKind::Filter(p)), Tune::Filter(hz, k)) => {
                    (p.hz - *hz).abs() <= 1e-6 * hz.max(1.0)
                        && p.damping.iter().zip(k).all(|(a, b)| (a - b).abs() <= 1e-6)
                }
                (Some(ir::EffectKind::Clocked(p)), Tune::Clocked([cutoff, resonance])) => {
                    (p.cutoff - *cutoff).abs() <= 1e-6 && (p.resonance - *resonance).abs() <= 1e-6
                }
                (Some(ir::EffectKind::Comb(p)), Tune::Comb(hz, feedback)) => {
                    (p.hz - *hz).abs() <= 1e-6 * hz.max(1.0)
                        && (p.feedback - *feedback).abs() <= 1e-6
                }
                (Some(ir::EffectKind::Eq(p)), Tune::Eq(q)) => bells_close(p, q),
                (
                    Some(ir::EffectKind::EqPass {
                        bands: p,
                        hp_hz: ph,
                        lp_hz: pl,
                    }),
                    Tune::EqPass(q, qh, ql),
                ) => bells_close(p, q) && opt_hz_close(*ph, *qh) && opt_hz_close(*pl, *ql),
                _ => false,
            };
            if unchanged {
                continue;
            }
            let update_tuned = |tuned: &mut Option<ir::EffectKind>, t: &Tune<'_>| match (tuned, t) {
                (Some(ir::EffectKind::Filter(p)), Tune::Filter(hz, k)) => {
                    (p.hz, p.damping) = (*hz, *k);
                }
                (Some(ir::EffectKind::Clocked(p)), Tune::Clocked([c, r])) => {
                    (p.cutoff, p.resonance) = (*c, *r);
                }
                (Some(ir::EffectKind::Comb(p)), Tune::Comb(hz, fb)) => {
                    (p.hz, p.feedback) = (*hz, *fb);
                }
                (Some(ir::EffectKind::Eq(p)), Tune::Eq(b)) => *p = *b,
                (
                    Some(ir::EffectKind::EqPass {
                        bands: p,
                        hp_hz: ph,
                        lp_hz: pl,
                    }),
                    Tune::EqPass(b, hp, lp),
                ) => (*p, *ph, *pl) = (*b, *hp, *lp),
                (slot, Tune::Filter(hz, k)) => {
                    if let Some(mut f) = filter_template {
                        (f.hz, f.damping) = (*hz, *k);
                        *slot = Some(ir::EffectKind::Filter(f));
                    }
                }
                (slot, Tune::Clocked([cutoff, resonance])) => {
                    *slot = Some(ir::EffectKind::Clocked(ir::Clocked {
                        shape: ir::ClockedShape::Allpass,
                        cutoff: *cutoff,
                        resonance: *resonance,
                    }));
                }
                (slot, Tune::Comb(hz, feedback)) => {
                    *slot = Some(ir::EffectKind::Comb(ir::Comb {
                        hz: *hz,
                        feedback: *feedback,
                        octaves: 0.0,
                        forward: false,
                    }));
                }
                (slot, Tune::Eq(b)) => *slot = Some(ir::EffectKind::Eq(*b)),
                (slot, Tune::EqPass(b, hp_hz, lp_hz)) => {
                    *slot = Some(ir::EffectKind::EqPass {
                        bands: *b,
                        hp_hz: *hp_hz,
                        lp_hz: *lp_hz,
                    });
                }
                (_, Tune::Effect(_)) => {}
            };
            update_tuned(&mut u.tuned, &t);
            tune_unit(u, t, ramp, rate);
        }
    }

    pub(crate) fn voice_filter_cached(
        &self,
        zone: &Zone,
        insert: u8,
        note: &Note,
        age: Age,
        cache: Option<&crate::voice_gain::GroupModCache>,
    ) -> Option<(f32, [f32; 3])> {
        let cached = cache.and_then(|c| match c.inserts.get(usize::from(insert)) {
            Some(&crate::voice_gain::InsertCache::Filter(hv, acc, res)) => Some((hv, acc, res)),
            _ => None,
        });
        if let Some((false, _, res)) = cached {
            return Some(res);
        }
        let (group, effect) = self.group_insert(zone, insert)?;
        let ir::EffectKind::Filter(f) = effect.kind else {
            return None;
        };
        let (use_cache, [mut offset_hz, mut octaves, mut q, mut resonance]) = match cached {
            Some((_, acc, _)) => (true, acc),
            None => (false, [0.0, 0.0, 0.0, 1.0]),
        };
        let free = cache.map_or(0, |c| c.free_lfo_mask);
        let tracing = !use_cache && self.is_tracing();
        self.for_each_bucket_mod(
            zone.group as usize,
            group,
            mod_bits::VOICE_RACK,
            |idx| idx.rack_insert_mods(insert),
            |idx_m, m, mod_idx| {
                let r = m.route;
                let skip = use_cache
                    && crate::voice_gain::route_shared(group, mod_idx, idx_m, r.source, free);
                match (r.target, r.law) {
                    (ir::ParamAddr::FilterCutoff { insert: i }, ir::RouteLaw::Linear)
                        if i == insert && !skip && (tracing || r.depth != 0.0) =>
                    {
                        let input = self.routed(zone, r.source, note, age);
                        let v = input.unwrap_or(0.0) * r.depth;
                        #[cfg(feature = "trace")]
                        if !use_cache {
                            self.trace_route(zone, m, input, v, crate::RouteUnit::CutoffDepth);
                        }
                        octaves += v;
                    }
                    (ir::ParamAddr::FilterCutoff { insert: i }, ir::RouteLaw::Range([lo, hi]))
                        if i == insert && !skip =>
                    {
                        offset_hz += self.range_cutoff_delta(zone, r.source, note, age, lo, hi);
                    }
                    (ir::ParamAddr::FilterResonance { insert: i }, _)
                        if i == insert && !skip && (tracing || r.depth != 0.0) =>
                    {
                        if f.ladder.is_some() {
                            let d = r.depth * self.scale(zone, r.source, note, age);
                            let x = self.unit(zone, r.source, note, age);
                            let v = x.map_or(1.0, |x| ir::Curve::Signed.gain(d, x));
                            #[cfg(feature = "trace")]
                            if !use_cache {
                                self.trace_route(
                                    zone,
                                    m,
                                    x,
                                    v,
                                    crate::RouteUnit::ResonanceMultiplier,
                                );
                            }
                            resonance *= v;
                        } else {
                            let input = self.routed(zone, r.source, note, age);
                            let v = input.unwrap_or(0.0) * r.depth;
                            #[cfg(feature = "trace")]
                            if !use_cache {
                                self.trace_route(
                                    zone,
                                    m,
                                    input,
                                    v,
                                    crate::RouteUnit::ResonanceDepth,
                                );
                            }
                            q += v;
                        }
                    }
                    _ => {}
                }
            },
        );
        Some(resolve_filter(f, offset_hz, octaves, q, resonance))
    }

    pub(crate) fn voice_filter(
        &self,
        zone: &Zone,
        insert: u8,
        note: &Note,
        age: Age,
    ) -> Option<(f32, [f32; 3])> {
        self.voice_filter_cached(zone, insert, note, age, None)
    }

    pub(crate) fn voice_clocked_cached(
        &self,
        zone: &Zone,
        insert: u8,
        note: &Note,
        age: Age,
        cache: Option<&crate::voice_gain::GroupModCache>,
    ) -> Option<[f32; 2]> {
        let cached = cache.and_then(|c| match c.inserts.get(usize::from(insert)) {
            Some(&crate::voice_gain::InsertCache::Clocked(hv, cut, res)) => Some((hv, cut, res)),
            _ => None,
        });
        if let Some((false, cut, res)) = cached {
            return Some([cut.clamp(0.0, 1.0), res.clamp(0.0, 1.0)]);
        }
        let (group, effect) = self.group_insert(zone, insert)?;
        let (use_cache, mut cut, mut res) = match cached {
            Some((_, cut, res)) => (true, cut, res),
            None => match effect.kind {
                ir::EffectKind::Clocked(c) => (false, c.cutoff, c.resonance),
                _ => return None,
            },
        };
        let free = cache.map_or(0, |c| c.free_lfo_mask);
        self.for_each_bucket_mod(
            zone.group as usize,
            group,
            mod_bits::VOICE_RACK,
            |idx| idx.rack_insert_mods(insert),
            |idx_m, m, mod_idx| {
                let r = m.route;
                if r.depth == 0.0
                    || (use_cache
                        && crate::voice_gain::route_shared(group, mod_idx, idx_m, r.source, free))
                {
                    return;
                }
                match r.target {
                    ir::ParamAddr::FilterCutoff { insert: i } if i == insert => {
                        cut += self.routed(zone, r.source, note, age).unwrap_or(0.0) * r.depth;
                    }
                    ir::ParamAddr::FilterResonance { insert: i } if i == insert => {
                        res += self.routed(zone, r.source, note, age).unwrap_or(0.0) * r.depth;
                    }
                    _ => {}
                }
            },
        );
        Some([cut.clamp(0.0, 1.0), res.clamp(0.0, 1.0)])
    }

    pub(crate) fn voice_comb_cached(
        &self,
        zone: &Zone,
        insert: u8,
        note: &Note,
        age: Age,
        cache: Option<&crate::voice_gain::GroupModCache>,
    ) -> Option<(f32, f32)> {
        let cached = cache.and_then(|c| match c.inserts.get(usize::from(insert)) {
            Some(&crate::voice_gain::InsertCache::Comb(hv, acc, res)) => Some((hv, acc, res)),
            _ => None,
        });
        if let Some((false, _, res)) = cached {
            return Some(res);
        }
        let (group, effect) = self.group_insert(zone, insert)?;
        let ir::EffectKind::Comb(c) = effect.kind else {
            return None;
        };
        let (use_cache, [mut octaves, mut resonance]) = match cached {
            Some((_, acc, _)) => (true, acc),
            None => (false, [0.0, 1.0]),
        };
        let free = cache.map_or(0, |c| c.free_lfo_mask);
        let tracing = !use_cache && self.is_tracing();
        self.for_each_bucket_mod(
            zone.group as usize,
            group,
            mod_bits::VOICE_RACK,
            |idx| idx.rack_insert_mods(insert),
            |idx_m, m, mod_idx| {
                let r = m.route;
                if (!tracing && r.depth == 0.0)
                    || (use_cache
                        && crate::voice_gain::route_shared(group, mod_idx, idx_m, r.source, free))
                {
                    return;
                }
                match (r.target, r.law) {
                    (ir::ParamAddr::FilterCutoff { insert: i }, ir::RouteLaw::Linear)
                        if i == insert =>
                    {
                        let input = self.routed(zone, r.source, note, age);
                        let v = input.unwrap_or(0.0) * r.depth;
                        #[cfg(feature = "trace")]
                        if !use_cache {
                            self.trace_route(zone, m, input, v, crate::RouteUnit::CutoffDepth);
                        }
                        octaves += v;
                    }
                    (ir::ParamAddr::FilterResonance { insert: i }, _) if i == insert => {
                        let d = r.depth * self.scale(zone, r.source, note, age);
                        let x = self.unit(zone, r.source, note, age);
                        resonance *= x.map_or(1.0, |x| ir::Curve::Signed.gain(d, x));
                    }
                    _ => {}
                }
            },
        );
        Some(resolve_comb(c, octaves, resonance))
    }

    /// The effect in `insert` of `zone`'s group, its controls moved by their
    /// routes for this note at `age`.
    pub(crate) fn voice_effect(
        &self,
        zone: &Zone,
        insert: u8,
        note: &Note,
        age: Age,
    ) -> Option<ir::EffectKind> {
        let (group, effect) = self.group_insert(zone, insert)?;
        let mut kind = effect.kind.clone();
        let tracing = self.is_tracing();
        self.for_each_bucket_mod(
            zone.group as usize,
            group,
            mod_bits::VOICE_RACK,
            |idx| idx.rack_insert_mods(insert),
            |_, m, _| {
                let r = m.route;
                if let ir::ParamAddr::EffectParam { insert: i, param } = r.target
                    && i == insert
                    && (tracing || r.depth != 0.0)
                {
                    let (input, amount) =
                        self.effect_param_delta(zone, r.source, r.law, r.depth, note, age);
                    #[cfg(feature = "trace")]
                    self.trace_route(zone, m, input, amount, crate::RouteUnit::EffectAmount);
                    #[cfg(not(feature = "trace"))]
                    let _ = input;
                    param.add(&mut kind, amount);
                }
            },
        );
        Some(kind)
    }

    pub(crate) fn voice_eq_tune_cached(
        &mut self,
        zone: &Zone,
        insert: u8,
        note: &Note,
        age: Age,
        cache: Option<&crate::voice_gain::GroupModCache>,
    ) -> Option<Tune<'static>> {
        let (g, ins, ch) = (
            zone.group as usize,
            usize::from(insert),
            note.host.port_channel(),
        );
        if let Some(c) = cache
            && ins < crate::voice_gain::RACK_CACHE_SLOTS
        {
            return match self.eq_span.get(g, ch, ins) {
                Some(EqSlotCache::Shared(res)) => eq_val_to_tune(res),
                Some(EqSlotCache::VoiceDependent) => self.voice_eq_tune(zone, insert, note, age),
                Some(EqSlotCache::Unset) | None => {
                    let (res, shared) =
                        self.voice_eq_tune_inner(zone, insert, note, age, Some(c.free_lfo_mask));
                    let entry = if shared {
                        EqSlotCache::Shared(res)
                    } else {
                        EqSlotCache::VoiceDependent
                    };
                    self.eq_span.set(g, ch, ins, entry);
                    eq_val_to_tune(res)
                }
            };
        }
        self.voice_eq_tune(zone, insert, note, age)
    }

    pub(crate) fn voice_eq_tune(
        &self,
        zone: &Zone,
        insert: u8,
        note: &Note,
        age: Age,
    ) -> Option<Tune<'static>> {
        eq_val_to_tune(self.voice_eq_tune_inner(zone, insert, note, age, None).0)
    }

    fn voice_eq_tune_inner(
        &self,
        zone: &Zone,
        insert: u8,
        note: &Note,
        age: Age,
        free_lfo_mask: Option<u32>,
    ) -> (EqVal, bool) {
        let Some((group, effect)) = self.group_insert(zone, insert) else {
            return (None, true);
        };
        let (mut bells, pass) = match effect.kind {
            ir::EffectKind::Eq(b) => (b, None),
            ir::EffectKind::EqPass {
                bands,
                hp_hz,
                lp_hz,
            } => (bands, Some((hp_hz, lp_hz))),
            _ => return (None, true),
        };
        let (mut shift, mut limit, mut has_ep, mut all_shared) =
            ([0.0f32; 4], [f32::INFINITY; 4], false, true);
        self.for_each_bucket_mod(
            zone.group as usize,
            group,
            mod_bits::VOICE_RACK,
            |idx| idx.rack_insert_mods(insert),
            |i, m, idx| {
                let r = m.route;
                let check_shared = |all_shared: &mut bool| {
                    if let Some(mask) = free_lfo_mask
                        && r.depth != 0.0
                        && !crate::voice_gain::route_shared(group, idx, i, r.source, mask)
                    {
                        *all_shared = false;
                    }
                };
                match r.target {
                    ir::ParamAddr::EqBandGain { insert: ins, band } if ins == insert => {
                        check_shared(&mut all_shared);
                        let lim = match r.law {
                            ir::RouteLaw::Clamp(l) => l.abs(),
                            _ => f32::INFINITY,
                        };
                        let input = self.routed(zone, r.source, note, age);
                        let amount = input.unwrap_or(0.0) * r.depth;
                        #[cfg(feature = "trace")]
                        if free_lfo_mask.is_none() {
                            self.trace_route(zone, m, input, amount, crate::RouteUnit::EqDecibels);
                        }
                        if let (Some(s), Some(l)) = (
                            shift.get_mut(usize::from(band)),
                            limit.get_mut(usize::from(band)),
                        ) {
                            (*s, *l) = (*s + amount, l.min(lim));
                        }
                    }
                    ir::ParamAddr::EffectParam { insert: ins, .. } if ins == insert => {
                        check_shared(&mut all_shared);
                        has_ep = true;
                    }
                    _ => {}
                }
            },
        );
        for ((b, s), l) in bells.iter_mut().zip(shift).zip(limit) {
            b.gain_db = (b.gain_db + s).min(l).max(-l);
        }
        if has_ep
            && let Some(ir::EffectKind::Eq(moved) | ir::EffectKind::EqPass { bands: moved, .. }) =
                self.voice_effect(zone, insert, note, age)
        {
            bells.iter_mut().zip(moved).for_each(|(b, m)| b.hz = m.hz);
        }
        (Some((bells, pass)), all_shared)
    }

    pub(crate) fn voice_bells(
        &self,
        zone: &Zone,
        insert: u8,
        note: &Note,
        age: Age,
    ) -> Option<[ir::Bell; 4]> {
        match self.voice_eq_tune(zone, insert, note, age)? {
            Tune::Eq(b) | Tune::EqPass(b, _, _) => Some(b),
            _ => None,
        }
    }

    pub(crate) fn voice_cutoffs(&self) -> (usize, Vec<f32>) {
        let groups = self
            .voice_units
            .iter()
            .filter(|u| u.iter().any(|u| matches!(u.kind, Kind::Filter(_))))
            .count();
        let cutoffs = self
            .voices
            .iter()
            .filter(|s| s.voice.is_active())
            .filter_map(|s| {
                s.rack.iter().find_map(|u| match &u.kind {
                    Kind::Filter(f) => Some(f.cutoff()),
                    _ => None,
                })
            })
            .collect();
        (groups, cutoffs)
    }
}
