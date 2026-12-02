//! The engine's side of the per-voice racks (kontra-racks): building and
//! tuning each voice's units for its note.

use kontra_ir as ir;

use crate::ledger::Note;
use crate::modulators::Age;
use crate::{Engine, Group, Zone, mod_bits};
pub(crate) use kontra_racks::voice_rack::{
    Kind, MIN_DAMPING, Ramp, Tune, Unit, comb_line, combs, process, start, template, tune_unit,
};

#[inline]
fn opt_hz_close(a: Option<f32>, b: Option<f32>) -> bool {
    match (a, b) {
        (Some(x), Some(y)) => (x - y).abs() <= 1e-6 * y.max(1.0),
        (None, None) => true,
        _ => false,
    }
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
fn rack_mods(group: &Group) -> impl Iterator<Item = &ir::Mod> {
    let slice: &[ir::Mod] = if group.has_mod(mod_bits::VOICE_RACK) {
        &group.mods
    } else {
        &[]
    };
    slice.iter().filter(|m| !m.bypass)
}

impl Engine {
    #[inline]
    fn group_insert(&self, zone: &Zone, insert: u8) -> Option<(&Group, &ir::Effect)> {
        let group = self.groups.get(zone.group as usize)?;
        let effect = group.inserts.get(usize::from(insert))?.as_ref()?;
        Some((group, effect))
    }

    /// Every group's per-voice units, and room for the largest in each
    /// voice. Not real-time.
    pub(crate) fn build_voice_racks(&mut self) {
        let rate = self.rate;
        self.voice_units = self.groups.iter().map(|g| template(g, rate)).collect();
        let most = self.voice_units.iter().map(|u| u.len()).max().unwrap_or(0);
        let lines = self.voice_units.iter().map(|u| combs(u)).max().unwrap_or(0) * comb_line(rate);
        for slot in &mut self.voices {
            slot.rack = Vec::with_capacity(most);
            slot.comb_lines = vec![[0.0; 2]; lines];
            // A note an init callback started gets its units too; the next
            // refresh tunes them.
            let group = self.plan.zones.get(slot.zone).map(|z| z.group as usize);
            if slot.voice.is_active()
                && let Some(units) = group.and_then(|g| self.voice_units.get(g))
            {
                slot.rack.extend_from_slice(units);
            }
        }
    }

    /// Gives voice `i` its group's units, tuned for this note at `age`.
    pub(crate) fn start_rack(&mut self, i: usize, zone: &Zone, note: &Note, age: Age) {
        let template = self.voice_units.get(zone.group as usize).cloned();
        let seed = self.now.0 as u32 ^ (i as u32).wrapping_mul(0x9e37_79b9);
        if let Some(slot) = self.voices.get_mut(i) {
            slot.rack.clear();
            // Within the capacity reserved at build: no allocation.
            slot.rack
                .extend_from_slice(template.as_deref().unwrap_or_default());
            for u in &mut slot.rack {
                if let Kind::Crush(c) = &mut u.kind {
                    c.reseed(seed);
                }
            }
            start(&mut slot.rack, &mut slot.comb_lines);
        }
        self.retune_rack(i, zone, note, age);
    }

    /// Moves voice `i`'s routed units to this note's settings at `age`;
    /// their state carries on.
    pub(crate) fn retune_rack(&mut self, i: usize, zone: &Zone, note: &Note, age: Age) {
        let rate = self.rate;
        let count = self.voices.get(i).map_or(0, |s| s.rack.len());
        for n in 0..count {
            let Some(u) = self.voices.get(i).and_then(|s| s.rack.get(n)) else {
                continue;
            };
            let mut ramp = None;
            let effect = match u.kind {
                Kind::Filter(_) | Kind::Eq(_) | Kind::Comb(_) | Kind::Clocked(_) | Kind::Matrix => {
                    None
                }
                _ => self.voice_effect(zone, u.insert, note, age),
            };
            let insert = u.insert;
            let tune = match u.kind {
                Kind::Matrix => None,
                Kind::Filter(_) => self
                    .voice_filter(zone, insert, note, age)
                    .map(|(hz, k)| Tune::Filter(hz, k)),
                Kind::Eq(_) => self.voice_eq_tune(zone, insert, note, age),
                Kind::Comb(_) => self
                    .voice_comb(zone, insert, note, age)
                    .map(|(hz, g)| Tune::Comb(hz, g)),
                Kind::Clocked(_) => self
                    .voice_clocked(zone, insert, note, age)
                    .map(Tune::Clocked),
                Kind::Formant(_)
                | Kind::Wah(_)
                | Kind::SpectralMorph(_)
                | Kind::Overdrive(_)
                | Kind::ColorSat(_) => effect.as_ref().map(Tune::Effect),
                Kind::Shaper(_) | Kind::Strip(..) | Kind::Crush(_) => {
                    // The next refresh, on the grid.
                    let len = (crate::MAX_SPAN - self.now.0 % crate::MAX_SPAN) as u32;
                    let dt = len as f32 / rate as f32;
                    let later = Age {
                        held: age.held + dt,
                        now: age.now + dt,
                        ..age
                    };
                    let next = self.voice_effect(zone, insert, note, later);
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
                    effect.as_ref().map(Tune::Effect)
                }
            };
            let filter_template = match &tune {
                Some(Tune::Filter(..)) => {
                    self.group_insert(zone, insert)
                        .and_then(|(_, e)| match e.kind {
                            ir::EffectKind::Filter(f) => Some(f),
                            _ => None,
                        })
                }
                _ => None,
            };
            if let (Some(u), Some(t)) =
                (self.voices.get_mut(i).and_then(|s| s.rack.get_mut(n)), tune)
            {
                // Skip expensive SVF/Ladder/Clocked/Comb/EQ coefficient recalculations
                // (`tanf`/`sinf`/`cosf`) when modulated values changed by <= 1e-6.
                let unchanged = match (&u.tuned, &t) {
                    (Some(ir::EffectKind::Filter(prev)), Tune::Filter(hz, k)) => {
                        (prev.hz - *hz).abs() <= 1e-6 * hz.max(1.0)
                            && prev
                                .damping
                                .iter()
                                .zip(k)
                                .all(|(a, b)| (a - b).abs() <= 1e-6)
                    }
                    (Some(ir::EffectKind::Clocked(prev)), Tune::Clocked([cut, res])) => {
                        (prev.cutoff - *cut).abs() <= 1e-6 && (prev.resonance - *res).abs() <= 1e-6
                    }
                    (Some(ir::EffectKind::Comb(prev)), Tune::Comb(hz, fb)) => {
                        (prev.hz - *hz).abs() <= 1e-6 * hz.max(1.0)
                            && (prev.feedback - *fb).abs() <= 1e-6
                    }
                    (Some(ir::EffectKind::Eq(prev)), Tune::Eq(bells)) => bells_close(prev, bells),
                    (
                        Some(ir::EffectKind::EqPass {
                            bands: prev,
                            hp_hz: ph,
                            lp_hz: pl,
                        }),
                        Tune::EqPass(bells, hp_hz, lp_hz),
                    ) => {
                        bells_close(prev, bells)
                            && opt_hz_close(*ph, *hp_hz)
                            && opt_hz_close(*pl, *lp_hz)
                    }
                    _ => false,
                };
                if unchanged {
                    continue;
                }
                let next_cache = match &t {
                    Tune::Filter(hz, k) => filter_template.map(|mut f| {
                        f.hz = *hz;
                        f.damping = *k;
                        ir::EffectKind::Filter(f)
                    }),
                    Tune::Clocked([cutoff, resonance]) => {
                        Some(ir::EffectKind::Clocked(ir::Clocked {
                            shape: ir::ClockedShape::Allpass,
                            cutoff: *cutoff,
                            resonance: *resonance,
                        }))
                    }
                    Tune::Comb(hz, feedback) => Some(ir::EffectKind::Comb(ir::Comb {
                        hz: *hz,
                        feedback: *feedback,
                        octaves: 0.0,
                        forward: false,
                    })),
                    Tune::Eq(bells) => Some(ir::EffectKind::Eq(*bells)),
                    Tune::EqPass(bells, hp_hz, lp_hz) => Some(ir::EffectKind::EqPass {
                        bands: *bells,
                        hp_hz: *hp_hz,
                        lp_hz: *lp_hz,
                    }),
                    Tune::Effect(_) => None,
                };
                tune_unit(u, t, ramp, rate);
                if let Some(cached) = next_cache {
                    u.tuned = Some(cached);
                }
            }
        }
    }

    /// The cutoff in Hz and damping of the filter in `insert` of `zone`'s
    /// group, moved by its routes for this note at `age`.
    pub(crate) fn voice_filter(
        &self,
        zone: &Zone,
        insert: u8,
        note: &Note,
        age: Age,
    ) -> Option<(f32, [f32; 3])> {
        let (group, effect) = self.group_insert(zone, insert)?;
        let ir::EffectKind::Filter(f) = effect.kind else {
            return None;
        };
        let (mut offset_hz, mut octaves, mut q, mut resonance) = (0.0f32, 0.0f32, 0.0f32, 1.0f32);
        for m in rack_mods(group) {
            let ir::ModRoute {
                source,
                target,
                depth,
                law,
                ..
            } = m.route;
            match (target, law) {
                (ir::ParamAddr::FilterCutoff { insert: i }, ir::RouteLaw::Linear)
                    if i == insert =>
                {
                    let input = self.routed(zone, source, note, age);
                    let value = input.unwrap_or(0.0) * depth;
                    #[cfg(feature = "trace")]
                    self.trace_route(zone, m, input, value, crate::RouteUnit::CutoffDepth);
                    octaves += value;
                }
                (
                    ir::ParamAddr::FilterCutoff { insert: i },
                    ir::RouteLaw::Range([min_hz, max_hz]),
                ) if i == insert => {
                    if let Some(x) = self.unit(zone, source, note, age) {
                        let x = if !source.is_bipolar() && source.script_channel().is_some() {
                            (x + 1.0) * 0.5
                        } else {
                            x
                        };
                        let delta = min_hz + (max_hz - min_hz) * x.clamp(0.0, 1.0);
                        offset_hz += delta * self.scale(zone, source, note, age);
                    }
                }
                (ir::ParamAddr::FilterResonance { insert: i }, _) if i == insert => {
                    if f.ladder.is_some() {
                        let depth = depth * self.scale(zone, source, note, age);
                        let x = self.unit(zone, source, note, age);
                        let value = x.map_or(1.0, |x| ir::Curve::Signed.gain(depth, x));
                        #[cfg(feature = "trace")]
                        self.trace_route(zone, m, x, value, crate::RouteUnit::ResonanceMultiplier);
                        resonance *= value;
                    } else {
                        let input = self.routed(zone, source, note, age);
                        let value = input.unwrap_or(0.0) * depth;
                        #[cfg(feature = "trace")]
                        self.trace_route(zone, m, input, value, crate::RouteUnit::ResonanceDepth);
                        q += value;
                    }
                }
                _ => {}
            }
        }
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
        let damping = f
            .damping
            .map(|k| ((2.0 - (2.0 - k) * resonance) * q_scale).max(MIN_DAMPING));
        Some((hz, damping))
    }

    /// The cutoff and resonance of the clocked filter in `insert` of `zone`'s
    /// group, moved by its routes for this note at `age`.
    pub(crate) fn voice_clocked(
        &self,
        zone: &Zone,
        insert: u8,
        note: &Note,
        age: Age,
    ) -> Option<[f32; 2]> {
        let (group, effect) = self.group_insert(zone, insert)?;
        let ir::EffectKind::Clocked(c) = effect.kind else {
            return None;
        };
        let (mut cut, mut res) = (c.cutoff, c.resonance);
        for m in rack_mods(group) {
            let r = m.route;
            match r.target {
                ir::ParamAddr::FilterCutoff { insert: i } if i == insert => {
                    cut += self.routed(zone, r.source, note, age).unwrap_or(0.0) * r.depth;
                }
                ir::ParamAddr::FilterResonance { insert: i } if i == insert => {
                    res += self.routed(zone, r.source, note, age).unwrap_or(0.0) * r.depth;
                }
                _ => {}
            }
        }
        Some([cut.clamp(0.0, 1.0), res.clamp(0.0, 1.0)])
    }

    /// The pitch in Hz and feedback of the comb in `insert` of `zone`'s group,
    /// its cutoff routes applied for this note at `age`.
    pub(crate) fn voice_comb(
        &self,
        zone: &Zone,
        insert: u8,
        note: &Note,
        age: Age,
    ) -> Option<(f32, f32)> {
        let (group, effect) = self.group_insert(zone, insert)?;
        let ir::EffectKind::Comb(c) = effect.kind else {
            return None;
        };
        let (mut octaves, mut resonance) = (0.0f32, 1.0f32);
        for m in rack_mods(group) {
            let r = m.route;
            match (r.target, r.law) {
                (ir::ParamAddr::FilterCutoff { insert: i }, ir::RouteLaw::Linear)
                    if i == insert =>
                {
                    let input = self.routed(zone, r.source, note, age);
                    let value = input.unwrap_or(0.0) * r.depth;
                    #[cfg(feature = "trace")]
                    self.trace_route(zone, m, input, value, crate::RouteUnit::CutoffDepth);
                    octaves += value;
                }
                // `Q` is the loop gain: scaled as a ladder's resonance is.
                (ir::ParamAddr::FilterResonance { insert: i }, _) if i == insert => {
                    let depth = r.depth * self.scale(zone, r.source, note, age);
                    let x = self.unit(zone, r.source, note, age);
                    resonance *= x.map_or(1.0, |x| ir::Curve::Signed.gain(depth, x));
                }
                _ => {}
            }
        }
        let hz_raw = if octaves == 0.0 {
            c.hz
        } else {
            c.hz * kontra_dsp::core::math::fast_exp2_f32(c.octaves * octaves)
        };
        let hz = hz_raw.clamp(ir::COMB_LOWEST_HZ, 20_000.0);
        Some((hz, (c.feedback * resonance).clamp(0.0, 0.999)))
    }

    /// The effect in `insert` of `zone`'s group, its controls moved by their
    /// routes for this note at `age` (a script's change to its base follows
    /// too).
    pub(crate) fn voice_effect(
        &self,
        zone: &Zone,
        insert: u8,
        note: &Note,
        age: Age,
    ) -> Option<ir::EffectKind> {
        let (group, effect) = self.group_insert(zone, insert)?;
        let mut kind = effect.kind.clone();
        for m in rack_mods(group) {
            let r = m.route;
            if let ir::ParamAddr::EffectParam { insert: i, param } = r.target
                && i == insert
            {
                let input = self.source(zone, r.source, note, age);
                let x = input.unwrap_or(0.0);
                let x = if r.law == ir::RouteLaw::Unipolar && r.source.is_bipolar() {
                    (x + 1.0) * 0.5
                } else {
                    x
                };
                let amount = x * r.depth * self.scale(zone, r.source, note, age);
                #[cfg(feature = "trace")]
                self.trace_route(zone, m, input, amount, crate::RouteUnit::EffectAmount);
                param.add(&mut kind, amount);
            }
        }
        Some(kind)
    }

    /// The bands (and optional console pass filters) of the EQ in `insert` of
    /// `zone`'s group, each gain moved by its routes for this note at `age`.
    pub(crate) fn voice_eq_tune(
        &self,
        zone: &Zone,
        insert: u8,
        note: &Note,
        age: Age,
    ) -> Option<Tune<'static>> {
        let (group, effect) = self.group_insert(zone, insert)?;
        let (mut bells, pass) = match effect.kind {
            ir::EffectKind::Eq(b) => (b, None),
            ir::EffectKind::EqPass {
                bands,
                hp_hz,
                lp_hz,
            } => (bands, Some((hp_hz, lp_hz))),
            _ => return None,
        };
        let (mut shift, mut limit) = ([0.0f32; 4], [f32::INFINITY; 4]);
        let mut has_effect_param = false;
        for m in rack_mods(group) {
            let r = m.route;
            match r.target {
                ir::ParamAddr::EqBandGain { insert: i, band } if i == insert => {
                    let limit_db = match r.law {
                        ir::RouteLaw::Clamp(l) => l,
                        _ => f32::INFINITY,
                    };
                    let input = self.routed(zone, r.source, note, age);
                    let amount = input.unwrap_or(0.0) * r.depth;
                    #[cfg(feature = "trace")]
                    self.trace_route(zone, m, input, amount, crate::RouteUnit::EqDecibels);
                    if let (Some(s), Some(l)) = (
                        shift.get_mut(usize::from(band)),
                        limit.get_mut(usize::from(band)),
                    ) {
                        *s += amount;
                        *l = l.min(limit_db.abs());
                    }
                }
                ir::ParamAddr::EffectParam { insert: i, .. } if i == insert => {
                    has_effect_param = true;
                }
                _ => {}
            }
        }
        for ((b, s), l) in bells.iter_mut().zip(shift).zip(limit) {
            // min/max, not clamp: a NaN limit must not panic on the audio thread.
            b.gain_db = (b.gain_db + s).min(l).max(-l);
        }
        if has_effect_param
            && let Some(ir::EffectKind::Eq(moved) | ir::EffectKind::EqPass { bands: moved, .. }) =
                self.voice_effect(zone, insert, note, age)
        {
            for (b, m) in bells.iter_mut().zip(moved) {
                b.hz = m.hz;
            }
        }
        Some(match pass {
            Some((hp_hz, lp_hz)) => Tune::EqPass(bells, hp_hz, lp_hz),
            None => Tune::Eq(bells),
        })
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

    /// Groups with a filter that runs per voice, and each sounding voice's
    /// first such cutoff.
    pub(crate) fn voice_cutoffs(&self) -> (usize, Vec<f32>) {
        let is_filter = |u: &Unit| matches!(u.kind, Kind::Filter(_));
        let groups = self
            .voice_units
            .iter()
            .filter(|u| u.iter().any(is_filter))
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
