//! The engine's side of the per-voice racks (kontra-racks): building and
//! tuning each voice's units for its note.

use kontra_ir as ir;

use crate::ledger::Note;
use crate::modulators::Age;
use crate::{Engine, Group, Zone, mod_bits};
pub(crate) use kontra_plan::modulation::{EqSlotCache, EqSpanCache, EqVal};
pub(crate) use kontra_racks::voice_rack::{
    Kind, Ramp, Tune, Unit, comb_line, combs, process, start, template, tune_unit,
};

#[inline]
fn eq_val_to_tune(res: EqVal) -> Option<Tune<'static>> {
    res.map(|(b, p)| p.map_or(Tune::Eq(b), |(hp, lp)| Tune::EqPass(b, hp, lp)))
}

pub(crate) use kontra_racks::voice_rack::{resolve_comb, resolve_filter};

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
        let Some(slot) = self.voices.get_mut(i) else {
            return;
        };
        let mut rack = std::mem::take(&mut slot.rack);
        self.retune_rack_slot(&mut rack, None, zone, note, age, None, false);
        if let Some(slot) = self.voices.get_mut(i) {
            slot.rack = rack;
        }
    }

    #[allow(clippy::too_many_arguments, reason = "borrowed slot rack retuner")]
    pub(crate) fn retune_rack_slot(
        &self,
        rack: &mut [Unit],
        mut eq_span: Option<&mut EqSpanCache>,
        zone: &Zone,
        note: &Note,
        age: Age,
        cache: Option<&crate::voice_gain::GroupModCache>,
        timed_only: bool,
    ) {
        let rate = self.rate;
        for u in rack.iter_mut() {
            let insert = u.insert;
            let Some((_, base_eff)) = self.group_insert(zone, insert) else {
                continue;
            };
            if base_eff.bypass {
                continue;
            }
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
                Kind::Eq(_) => self.voice_eq_tune_cached(
                    eq_span.as_deref_mut(),
                    zone,
                    insert,
                    note,
                    age,
                    cache,
                ),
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
            let Some(t) = tune else {
                continue;
            };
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
        &self,
        eq_span: Option<&mut EqSpanCache>,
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
        if let (Some(eq_span), Some(c)) = (eq_span, cache)
            && ins < crate::voice_gain::RACK_CACHE_SLOTS
        {
            return match eq_span.get(g, ch, ins) {
                Some(EqSlotCache::Shared(res)) => eq_val_to_tune(res),
                Some(EqSlotCache::VoiceDependent) => {
                    eq_val_to_tune(self.voice_eq_tune_inner(zone, insert, note, age, None).0)
                }
                Some(EqSlotCache::Unset) | None => {
                    let (res, shared) =
                        self.voice_eq_tune_inner(zone, insert, note, age, Some(c.free_lfo_mask));
                    let entry = if shared {
                        EqSlotCache::Shared(res)
                    } else {
                        EqSlotCache::VoiceDependent
                    };
                    eq_span.set(g, ch, ins, entry);
                    eq_val_to_tune(res)
                }
            };
        }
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
        self.voice_eq_tune_inner(zone, insert, note, age, None)
            .0
            .map(|(b, _)| b)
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
