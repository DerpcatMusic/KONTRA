//! A voice's level and pitch step from its zone, its note and the group's
//! modulation; re-read when a controller or expression moves.

use ir::TableValue::{Inharmonic, ModAmount, ModTune, Position, Warp};
use ir::{EnvStage as S, RouteLaw as L};
use kontra_ir as ir;
#[cfg(test)]
pub(crate) use kontra_plan::modulation::CACHE_ALL;
pub(crate) use kontra_plan::modulation::{
    Bend, CACHE_GAIN, CACHE_RACK, CACHE_READ, CACHE_STEP, Dependency, Evaluation, GroupModCache,
    InsertCache, RACK_CACHE_SLOTS, apply_wt_shared, bent, exp2_f64, fast_curve_gain, glide,
    group_cc_masks, lag_into, table_value, time_route, wt_slot,
};
use kontra_stream::Mix;
use kontra_voice::{Ahdsr, Gain, LAGS, Lag, Lags, Read};

use crate::effects::{self, product};
use crate::ledger::Note;
use crate::modulators::{self, Age};
use crate::{Control, Engine, Group, Level, Zone, mod_bits};

pub(crate) const GROUP_PAN_TAU_MS: f32 = 37.5;

#[inline]
fn active_mods(g: &Group, bits: u32) -> impl Iterator<Item = &ir::Mod> {
    (if g.has_mod(bits) { &g.mods[..] } else { &[] })
        .iter()
        .filter(|m| !m.bypass)
}

#[inline]
pub(crate) fn route_shared(
    g: &Group,
    idx: Option<&kontra_plan::modulation::GroupModIndex>,
    mod_idx: usize,
    source: ir::Source,
    free_lfo_mask: u32,
) -> bool {
    match idx {
        Some(idx) => idx.is_route_shared(mod_idx, free_lfo_mask),
        None => kontra_plan::modulation::source_is_group_shared(g, source),
    }
}

#[inline]
fn build_voice_lags(lags: [(f32, f32); LAGS], k: usize, rate: u32) -> Lags {
    if k == 0 {
        return [Lag::NONE; LAGS];
    }
    let rate_ms = rate as f32 * 0.001;
    lags.map(|(gain, tau)| {
        let frames = tau * rate_ms;
        let coef = if frames > 1.0 {
            1.0 - kontra_dsp::core::math::fast_exp_f32(-1.0 / frames)
        } else {
            1.0
        };
        Lag { gain, coef }
    })
}

#[inline]
fn scale_frames(frames: u32, x: f32, intensity: f32, scale: ir::TimeScale, rate: f32) -> u32 {
    (time_route(frames as f32 * 1000.0 / rate, x, intensity, scale) * rate / 1000.0).round() as u32
}

impl Engine {
    #[inline]
    pub(crate) fn is_tracing(&self) -> bool {
        #[cfg(feature = "trace")]
        {
            self.trace.is_some()
        }
        #[cfg(not(feature = "trace"))]
        {
            false
        }
    }

    #[inline]
    fn group(&self, zone: &Zone) -> Option<&Group> {
        self.groups.get(zone.group as usize)
    }

    #[inline(always)]
    pub(crate) fn group_mod_index(
        &self,
        group_idx: usize,
        g: &Group,
    ) -> Option<&kontra_plan::modulation::GroupModIndex> {
        self.mod_index.get(group_idx).filter(|idx| idx.matches(g))
    }

    #[inline]
    pub(crate) fn for_each_bucket_mod(
        &self,
        group_idx: usize,
        g: &Group,
        bits: u32,
        bucket: impl FnOnce(&kontra_plan::modulation::GroupModIndex) -> &[u16],
        f: impl FnMut(usize, &ir::Mod, Option<&kontra_plan::modulation::GroupModIndex>),
    ) {
        self.for_each_buckets(group_idx, g, bits, |idx| [(true, bucket(idx))], f);
    }

    #[inline]
    fn for_each_buckets<const N: usize>(
        &self,
        group_idx: usize,
        g: &Group,
        bits: u32,
        buckets: impl FnOnce(&kontra_plan::modulation::GroupModIndex) -> [(bool, &[u16]); N],
        mut f: impl FnMut(usize, &ir::Mod, Option<&kontra_plan::modulation::GroupModIndex>),
    ) {
        if let Some(idx) = self.group_mod_index(group_idx, g) {
            for (need, slice) in buckets(idx) {
                if !need {
                    continue;
                }
                for &ri in slice {
                    let i = usize::from(ri);
                    if let Some(m) = g.mods.get(i).filter(|m| !m.bypass) {
                        f(i, m, Some(idx));
                    }
                }
            }
        } else if g.has_mod(bits) {
            for (i, m) in g.mods.iter().enumerate() {
                if !m.bypass {
                    f(i, m, None);
                }
            }
        }
    }

    #[inline]
    pub(crate) fn for_each_bucket_mod_exact(
        &self,
        g: &Group,
        mod_idx: Option<&kontra_plan::modulation::GroupModIndex>,
        bucket: impl FnOnce(&kontra_plan::modulation::GroupModIndex) -> (&[u16], bool),
        mut f: impl FnMut(&ir::Mod, bool),
    ) {
        if let Some(idx) = mod_idx {
            let (slice, exact) = bucket(idx);
            for &ri in slice {
                if let Some(m) = g.mods.get(usize::from(ri)).filter(|m| !m.bypass) {
                    f(m, exact);
                }
            }
        } else {
            for m in g.mods.iter().filter(|m| !m.bypass) {
                f(m, false);
            }
        }
    }

    #[allow(clippy::too_many_arguments, reason = "internal vol route helper")]
    #[inline]
    fn eval_vol_route(
        &self,
        g: &Group,
        zone: &Zone,
        note: &Note,
        age: Age,
        source: ir::Source,
        intensity: f32,
        curve: ir::Curve,
    ) -> (Option<f32>, f32) {
        let (intensity, input) = match (curve, source) {
            (ir::Curve::Depth { .. }, ir::Source::Shaped(n)) => {
                let t = g.shapers.get(usize::from(n));
                (
                    intensity * t.map_or(1.0, |t| self.scale(zone, t.source, note, age)),
                    t.and_then(|t| {
                        self.through_indexed(zone, None, t, note, age, self.shaper_key(zone, n, t))
                    }),
                )
            }
            _ => (
                intensity * self.scale(zone, source, note, age),
                self.unit(zone, source, note, age),
            ),
        };
        (
            input,
            input.map_or(1.0, |x| fast_curve_gain(curve, intensity, x)),
        )
    }

    #[inline]
    pub(crate) fn range_cutoff_delta(
        &self,
        zone: &Zone,
        source: ir::Source,
        note: &Note,
        age: Age,
        lo: f32,
        hi: f32,
    ) -> f32 {
        let Some(mut x) = self.unit(zone, source, note, age) else {
            return 0.0;
        };
        if !source.is_bipolar() && source.script_channel().is_some() {
            x = (x + 1.0) * 0.5;
        }
        (lo + (hi - lo) * x.clamp(0.0, 1.0)) * self.scale(zone, source, note, age)
    }

    #[inline]
    pub(crate) fn effect_param_delta(
        &self,
        zone: &Zone,
        source: ir::Source,
        law: ir::RouteLaw,
        depth: f32,
        note: &Note,
        age: Age,
    ) -> (Option<f32>, f32) {
        let raw = self.source(zone, source, note, age);
        let mut x = raw.unwrap_or(0.0);
        if law == ir::RouteLaw::Unipolar && source.is_bipolar() {
            x = (x + 1.0) * 0.5;
        }
        (raw, x * depth * self.scale(zone, source, note, age))
    }

    #[inline]
    fn fold_group_matrices(&self, group_idx: usize, g: &Group) -> (Option<Gain>, Option<Gain>) {
        if g.inserts.is_empty() {
            return (None, None);
        }
        let group_split = self
            .group_split
            .get(group_idx)
            .copied()
            .flatten()
            .unwrap_or(g.inserts.len())
            .min(g.inserts.len());
        let amp_split = g.amp_split_index().min(group_split);
        let units = self
            .voice_units
            .get(group_idx)
            .map_or(&[][..], AsRef::as_ref);
        let fold = |start: usize, end: usize| {
            let m = g
                .inserts
                .get(start..end)
                .unwrap_or_default()
                .iter()
                .enumerate()
                .filter(|&(rel, _)| {
                    !units.iter().any(|u| {
                        usize::from(u.insert) == start + rel
                            && matches!(u.kind, crate::voice_rack::Kind::Matrix)
                    })
                })
                .filter_map(|(_, e)| e.as_ref())
                .filter(|e| !e.bypass && !effects::rack_only(&e.kind))
                .fold(effects::IDENTITY, |acc, e| product(effects::matrix(e), acc));
            (m != effects::IDENTITY).then_some(m)
        };
        (fold(0, amp_split), fold(amp_split, group_split))
    }

    #[inline]
    fn finish_gain(
        &self,
        zone: &Zone,
        note: &Note,
        ch_lvl: (u8, Level, f32),
        g_pan: (f32, f32, f32),
        mats: (Option<Gain>, Option<Gain>),
        lags: ([(f32, f32); LAGS], usize),
    ) -> (Gain, Lags) {
        let ((channel, level, group_pan), (factor, mods, pan), (pre, post), (lags, vol_k)) =
            (ch_lvl, g_pan, mats, lags);
        let out = &self.plan.output;
        let mono = zone.region.mix.is_none() && zone.region.sample.fmt().channels == 1;
        let law = out.mono.filter(|_| mono).unwrap_or(out.balance);
        let [l, r] = gain(
            zone,
            note,
            Level {
                pan: group_pan,
                ..level
            },
            pan,
            law,
        );
        let g_lin = self.zone_crossfade(zone, note, channel) * mods * factor;
        let mut amp = [[l * g_lin, 0.0], [0.0, r * g_lin]];
        if let Some(gr) = self.groups.get(zone.group as usize) {
            if gr.swap_lr {
                amp = [[amp[0][1], amp[0][0]], [amp[1][1], amp[1][0]]];
            }
            if gr.phase_invert {
                amp = amp.map(|row| row.map(|v| -v));
            }
        }
        if let Some(m) = pre {
            amp = product(amp, m);
        }
        if let Some(m) = post {
            amp = product(m, amp);
        }
        (amp, build_voice_lags(lags, vol_k, self.rate))
    }

    #[inline]
    fn zone_crossfade(&self, zone: &Zone, note: &Note, channel: u8) -> f32 {
        if zone.crossfades.is_empty() {
            1.0
        } else {
            zone.crossfades
                .iter()
                .map(|x| {
                    x.gain(
                        self.behaviour
                            .control(x.control, channel, note.velocity_byte, note.key),
                    )
                })
                .product()
        }
    }

    #[inline]
    fn compute_base_step_cached(
        &self,
        zone: &Zone,
        group: Option<&Group>,
        note: &Note,
        tune: f64,
        base_cache: Option<&mut (f64, f64, f64)>,
    ) -> f64 {
        let keytrack = group.map_or(zone.keytrack, |g| g.keytrack);
        let semitones = (f64::from(note.key) - f64::from(zone.root)) * keytrack
            + zone.tune
            + tune
            + note.tune
            + note.expression_tune
            + f64::from(note.script_tune) / 100_000.0;
        let ratio = if zone.sample_rate == self.rate {
            1.0
        } else {
            f64::from(zone.sample_rate) / f64::from(self.rate)
        };
        if let Some(cached) = base_cache.as_deref()
            && cached.0 == semitones
            && cached.1 == ratio
        {
            return cached.2;
        }
        let step = if semitones == 0.0 {
            ratio
        } else {
            exp2_f64(semitones * (1.0 / 12.0)) * ratio
        };
        if let Some(cached) = base_cache {
            *cached = (semitones, ratio, step);
        }
        step
    }

    /// Lazily populates only the missing domain bits (`CACHE_GAIN`, `CACHE_STEP`,
    /// `CACHE_RACK`, `CACHE_READ`) of `dst` for this span.
    pub(crate) fn fill_group_mod_cache_masked(
        &self,
        dst: &mut GroupModCache,
        missing: u8,
        zone: &Zone,
        note: &Note,
        age: Age,
        span: f32,
    ) {
        let (channel, group_idx) = (note.host.port_channel(), zone.group as usize);
        let group = self.groups.get(group_idx);
        let mod_idx = group.and_then(|g| self.group_mod_index(group_idx, g));
        if dst.filled_mask == 0 {
            dst.channel = channel;
            dst.level = self.level(zone);
            dst.voice_bits = 0;
            dst.free_lfo_mask = match (group, mod_idx) {
                (Some(g), Some(idx)) => idx.free_lfo_mask(g),
                _ => 0,
            };
        }
        let free_lfo_mask = dst.free_lfo_mask;
        let rt = |src, d, a| self.routed(zone, src, note, a).unwrap_or(0.0) * d;

        if (missing & CACHE_GAIN) != 0 {
            let (mut pre_matrix, mut post_matrix) = (None, None);
            let (mut vol_shared, mut vol_lags, mut vol_lag_k) =
                (1.0f32, [(1.0f32, 0.0f32); LAGS], 0);
            let (mut has_voice_vol, mut pan_shared, mut has_voice_pan) = (false, 0.0f32, false);
            if let Some(g) = group {
                (pre_matrix, post_matrix) = self.fold_group_matrices(group_idx, g);
                let mut visit_gain = |i: usize, m: &ir::Mod| {
                    let r = m.route;
                    let shared = route_shared(g, mod_idx, i, r.source, free_lfo_mask);
                    match r.target {
                        ir::ParamAddr::Volume => {
                            let L::Gain(curve) = r.law else { return };
                            let gv = if r.depth == 0.0 {
                                Some(1.0)
                            } else if shared {
                                Some(
                                    self.eval_vol_route(
                                        g, zone, note, age, r.source, r.depth, curve,
                                    )
                                    .1,
                                )
                            } else {
                                has_voice_vol = true;
                                None
                            };
                            if let Some(gv) = gv {
                                if r.smooth_ms > 0.0 {
                                    lag_into(
                                        &mut vol_lags,
                                        &mut vol_lag_k,
                                        gv,
                                        r.smooth_ms,
                                        |a, b| a * b,
                                    );
                                } else {
                                    vol_shared *= gv;
                                }
                            }
                        }
                        ir::ParamAddr::Pan if r.depth != 0.0 => {
                            if shared {
                                pan_shared += rt(r.source, r.depth, age);
                            } else {
                                has_voice_pan = true;
                            }
                        }
                        _ => {}
                    }
                };
                self.for_each_buckets(
                    group_idx,
                    g,
                    mod_bits::VOLUME | mod_bits::PAN,
                    |idx| [(true, idx.vol_mods()), (true, idx.pan_mods())],
                    |i, m, _| visit_gain(i, m),
                );
            }
            dst.matrices = (pre_matrix, post_matrix);
            dst.vol_shared = vol_shared;
            dst.vol_lags = (vol_lags, vol_lag_k);
            dst.pan_shared = pan_shared;
            dst.voice_bits =
                (dst.voice_bits & !3) | u8::from(has_voice_vol) | (u8::from(has_voice_pan) << 1);
        }

        if (missing & CACHE_STEP) != 0 {
            let (mut pitch_shared, mut pitch_lag_k, mut has_voice_pitch) = (Bend::NONE, 0, false);
            if let Some(g) = group {
                let end_age = Age {
                    held: age.held + span,
                    now: age.now + span,
                    ..age
                };
                self.for_each_bucket_mod(
                    group_idx,
                    g,
                    mod_bits::PITCH,
                    |idx| idx.pitch_mods(),
                    |i, m, idx| {
                        let r = m.route;
                        if !matches!(r.target, ir::ParamAddr::Pitch) {
                            return;
                        }
                        let shared = route_shared(g, idx, i, r.source, free_lfo_mask);
                        let st = if r.depth == 0.0 || r.span == 0.0 {
                            Some(0.0)
                        } else if matches!(r.source, ir::Source::PitchBend) {
                            // Channel wheel only: `compute_base_step_cached` already applies `expression_tune`.
                            Some(
                                self.behaviour.bend(channel)
                                    * self.scale(zone, r.source, note, end_age)
                                    * r.span
                                    * r.depth,
                            )
                        } else if shared {
                            Some(rt(r.source, r.span * r.depth, end_age))
                        } else {
                            has_voice_pitch = true;
                            None
                        };
                        if let Some(st) = st {
                            if r.smooth_ms > 0.0 {
                                lag_into(
                                    &mut pitch_shared.lagging,
                                    &mut pitch_lag_k,
                                    st,
                                    r.smooth_ms,
                                    |a, b| a + b,
                                );
                            } else {
                                pitch_shared.instant += st;
                            }
                        }
                    },
                );
            }
            dst.pitch_shared = (pitch_shared, pitch_lag_k);
            dst.voice_bits = (dst.voice_bits & !4) | (u8::from(has_voice_pitch) << 2);
        }

        if (missing & CACHE_READ) != 0 {
            let mut wt_shared = [0.0f32; 8];
            let mut wt_has_voice = false;
            let mut has_wt_shared = false;
            if let Some(g) = group
                && g.wavetable.is_some()
            {
                self.for_each_bucket_mod(
                    group_idx,
                    g,
                    mod_bits::WAVETABLE,
                    |idx| idx.wt_mods(),
                    |i, m, idx| {
                        let r = m.route;
                        if let ir::ParamAddr::Wavetable(value) = r.target
                            && r.depth != 0.0
                        {
                            if route_shared(g, idx, i, r.source, free_lfo_mask) {
                                if let Some(slot) =
                                    wt_slot(value).and_then(|s| wt_shared.get_mut(s))
                                {
                                    *slot += rt(r.source, r.depth, age);
                                    has_wt_shared = true;
                                }
                            } else {
                                wt_has_voice = true;
                            }
                        }
                    },
                );
            }
            dst.wt_shared = wt_shared;
            dst.wt_has_voice = wt_has_voice;
            dst.has_wt_shared = has_wt_shared;
        }

        if (missing & CACHE_RACK) != 0 {
            let (mut effect_valid, mut effect_any_route, mut effect_voice_route) = (0u8, 0u8, 0u8);
            let mut inserts = [InsertCache::None; RACK_CACHE_SLOTS];
            if let Some(g) = group
                && !g.inserts.is_empty()
            {
                for (ins, slot_opt) in g.inserts.iter().take(RACK_CACHE_SLOTS).enumerate() {
                    let Some(eff) = slot_opt.as_ref().filter(|e| !e.bypass) else {
                        continue;
                    };
                    if let Some(ic) = inserts.get_mut(ins) {
                        *ic = match eff.kind {
                            ir::EffectKind::Filter(_) => {
                                InsertCache::Filter(false, [0.0, 0.0, 0.0, 1.0], (0.0, [0.0; 3]))
                            }
                            ir::EffectKind::Comb(_) => {
                                InsertCache::Comb(false, [0.0, 1.0], (0.0, 0.0))
                            }
                            ir::EffectKind::Clocked(c) => {
                                InsertCache::Clocked(false, c.cutoff, c.resonance)
                            }
                            _ => InsertCache::None,
                        };
                    }
                    effect_valid |= 1u8 << ins;
                }
                let res_mul = |src, d| {
                    let ds = d * self.scale(zone, src, note, age);
                    self.unit(zone, src, note, age)
                        .map_or(1.0, |x| ir::Curve::Signed.gain(ds, x))
                };
                self.for_each_bucket_mod(
                    group_idx,
                    g,
                    mod_bits::VOICE_RACK,
                    |idx| idx.rack_mods(),
                    |i, m, idx| {
                        let r = m.route;
                        let shared = route_shared(g, idx, i, r.source, free_lfo_mask);
                        match r.target {
                            ir::ParamAddr::FilterCutoff { insert } => {
                                match inserts.get_mut(usize::from(insert)) {
                                    Some(InsertCache::Filter(hv, acc, _)) => match r.law {
                                        L::Linear if r.depth != 0.0 && shared => {
                                            acc[1] += rt(r.source, r.depth, age)
                                        }
                                        L::Linear if r.depth != 0.0 => *hv = true,
                                        L::Range([lo, hi]) if shared => {
                                            acc[0] += self.range_cutoff_delta(
                                                zone, r.source, note, age, lo, hi,
                                            )
                                        }
                                        L::Range(_) => *hv = true,
                                        _ => {}
                                    },
                                    Some(InsertCache::Comb(hv, acc, _))
                                        if r.law == L::Linear && r.depth != 0.0 =>
                                    {
                                        if shared {
                                            acc[0] += rt(r.source, r.depth, age);
                                        } else {
                                            *hv = true;
                                        }
                                    }
                                    Some(InsertCache::Clocked(hv, cut, _)) if r.depth != 0.0 => {
                                        if shared {
                                            *cut += rt(r.source, r.depth, age);
                                        } else {
                                            *hv = true;
                                        }
                                    }
                                    _ => {}
                                }
                            }
                            ir::ParamAddr::FilterResonance { insert } if r.depth != 0.0 => {
                                let ins = usize::from(insert);
                                match inserts.get_mut(ins) {
                                    Some(InsertCache::Filter(hv, _, _)) if !shared => *hv = true,
                                    Some(InsertCache::Filter(_, acc, _)) => {
                                        let ladder = g
                                            .inserts
                                            .get(ins)
                                            .and_then(Option::as_ref)
                                            .is_some_and(|e| {
                                                matches!(
                                                    e.kind,
                                                    ir::EffectKind::Filter(f) if f.ladder.is_some()
                                                )
                                            });
                                        if ladder {
                                            acc[3] *= res_mul(r.source, r.depth);
                                        } else {
                                            acc[2] += rt(r.source, r.depth, age);
                                        }
                                    }
                                    Some(InsertCache::Comb(hv, acc, _)) => {
                                        if shared {
                                            acc[1] *= res_mul(r.source, r.depth);
                                        } else {
                                            *hv = true;
                                        }
                                    }
                                    Some(InsertCache::Clocked(hv, _, res)) => {
                                        if shared {
                                            *res += rt(r.source, r.depth, age);
                                        } else {
                                            *hv = true;
                                        }
                                    }
                                    _ => {}
                                }
                            }
                            ir::ParamAddr::EffectParam { insert, .. } if r.depth != 0.0 => {
                                let ins = usize::from(insert);
                                if ins < RACK_CACHE_SLOTS && (effect_valid & (1u8 << ins)) != 0 {
                                    effect_any_route |= 1u8 << ins;
                                    if !shared {
                                        effect_voice_route |= 1u8 << ins;
                                    }
                                }
                            }
                            _ => {}
                        }
                    },
                );
                for (ins, slot_opt) in g.inserts.iter().take(RACK_CACHE_SLOTS).enumerate() {
                    let Some(eff) = slot_opt.as_ref().filter(|e| !e.bypass) else {
                        continue;
                    };
                    match (&eff.kind, inserts.get_mut(ins)) {
                        (&ir::EffectKind::Filter(f), Some(InsertCache::Filter(false, a, res))) => {
                            *res = crate::voice_rack::resolve_filter(f, a[0], a[1], a[2], a[3]);
                        }
                        (&ir::EffectKind::Comb(c), Some(InsertCache::Comb(false, a, res))) => {
                            *res = crate::voice_rack::resolve_comb(c, a[0], a[1]);
                        }
                        _ => {}
                    }
                }
            }
            dst.effect_valid = effect_valid;
            dst.effect_any_route = effect_any_route;
            dst.effect_voice_route = effect_voice_route;
            dst.inserts = inserts;
        }
    }

    /// Fused single-pass voice gain + pitch step, reusing [`GroupModCache`] when present.
    #[allow(
        clippy::type_complexity,
        clippy::too_many_arguments,
        reason = "fused gain+step evaluator"
    )]
    pub(crate) fn voice_gain_and_step_cached(
        &self,
        cache: Option<&GroupModCache>,
        do_gain: bool,
        do_step: bool,
        zone: &Zone,
        note: &Note,
        factor: f32,
        age: Age,
        end_age: Age,
        group_pan: f32,
        base_cache: Option<&mut (f64, f64, f64)>,
    ) -> (Option<(Gain, Lags)>, Option<(f64, Bend)>) {
        let group_idx = zone.group as usize;
        let group = self.groups.get(group_idx);
        let (mut mods, (mut lags, mut vol_k), mut pan, (mut bend, mut pitch_k), vbits) = match cache
        {
            Some(c) => (
                c.vol_shared,
                c.vol_lags,
                c.pan_shared,
                c.pitch_shared,
                c.voice_bits,
            ),
            None => (
                1.0f32,
                ([(1.0f32, 0.0f32); LAGS], 0),
                0.0f32,
                (Bend::NONE, 0),
                7,
            ),
        };
        let (need_vol, need_pan, need_pitch) = (
            do_gain && (vbits & 1) != 0,
            do_gain && (vbits & 2) != 0,
            do_step && (vbits & 4) != 0,
        );
        if (need_vol || need_pan || need_pitch)
            && let Some(g) = group
        {
            let (use_cache, free_lfo_mask) =
                (cache.is_some(), cache.map_or(0, |c| c.free_lfo_mask));
            let eval_one =
                |i: usize, m: &ir::Mod, idx: Option<&kontra_plan::modulation::GroupModIndex>| {
                    let r = m.route;
                    if use_cache
                        && (r.depth == 0.0 || route_shared(g, idx, i, r.source, free_lfo_mask))
                    {
                        return;
                    }
                    match r.target {
                        ir::ParamAddr::Volume if need_vol => {
                            if let L::Gain(curve) = r.law {
                                let (input, gv) = self
                                    .eval_vol_route(g, zone, note, age, r.source, r.depth, curve);
                                #[cfg(feature = "trace")]
                                if !use_cache {
                                    self.trace_route(
                                        zone,
                                        m,
                                        input,
                                        gv,
                                        crate::RouteUnit::GainMultiplier,
                                    );
                                }
                                #[cfg(not(feature = "trace"))]
                                let _ = input;
                                if r.smooth_ms > 0.0 {
                                    lag_into(&mut lags, &mut vol_k, gv, r.smooth_ms, |a, b| a * b);
                                } else {
                                    mods *= gv;
                                }
                            }
                        }
                        ir::ParamAddr::Pan if need_pan => {
                            if let Some(input) = self.routed(zone, r.source, note, age) {
                                let v = input * r.depth;
                                #[cfg(feature = "trace")]
                                if !use_cache {
                                    self.trace_route(
                                        zone,
                                        m,
                                        Some(input),
                                        v,
                                        crate::RouteUnit::Pan,
                                    );
                                }
                                pan += v;
                            }
                        }
                        ir::ParamAddr::Pitch
                            if need_pitch
                                && (!use_cache
                                    || (r.span != 0.0
                                        && !matches!(r.source, ir::Source::PitchBend))) =>
                        {
                            let input = match r.source {
                                // Channel wheel only: `compute_base_step` already applies `expression_tune`.
                                ir::Source::PitchBend => Some(
                                    self.behaviour.bend(note.host.port_channel())
                                        * self.scale(zone, r.source, note, end_age),
                                ),
                                _ => self.routed(zone, r.source, note, end_age),
                            };
                            let st = input.unwrap_or(0.0) * r.span * r.depth;
                            #[cfg(feature = "trace")]
                            if !use_cache {
                                self.trace_route(zone, m, input, st, crate::RouteUnit::Semitones);
                            }
                            if r.smooth_ms > 0.0 {
                                lag_into(
                                    &mut bend.lagging,
                                    &mut pitch_k,
                                    st,
                                    r.smooth_ms,
                                    |a, b| a + b,
                                );
                            } else {
                                bend.instant += st;
                            }
                        }
                        _ => {}
                    }
                };
            let bits = (if need_vol { mod_bits::VOLUME } else { 0 })
                | (if need_pan { mod_bits::PAN } else { 0 })
                | (if need_pitch { mod_bits::PITCH } else { 0 });
            self.for_each_buckets(
                group_idx,
                g,
                bits,
                |idx| {
                    [
                        (need_vol, idx.vol_mods()),
                        (need_pan, idx.pan_mods()),
                        (need_pitch, idx.pitch_mods()),
                    ]
                },
                eval_one,
            );
        }
        let level = cache.map_or_else(|| self.level(zone), |c| c.level);
        let gain_res = do_gain.then(|| {
            let dyn_scale = self
                .extras
                .group_dynamics
                .get(group_idx)
                .copied()
                .flatten()
                .map_or(1.0, |d| (1.0 - d) + d * (note.velocity as f32));
            let (ch, mats) = match cache {
                Some(c) => (c.channel, c.matrices),
                None => (
                    note.host.port_channel(),
                    group.map_or((None, None), |g| self.fold_group_matrices(group_idx, g)),
                ),
            };
            self.finish_gain(
                zone,
                note,
                (ch, level, group_pan),
                (factor * dyn_scale, mods, pan),
                mats,
                (lags, vol_k),
            )
        });
        let step_res = do_step.then(|| {
            (
                self.compute_base_step_cached(zone, group, note, level.tune, base_cache),
                bend,
            )
        });
        (gain_res, step_res)
    }

    pub(crate) fn voice_mix(&self, zone: &Zone, note: &Note, age: Age) -> Option<Mix> {
        let group_idx = zone.group as usize;
        let g = self.groups.get(group_idx)?;
        let mut mix = *zone.region.mix.as_deref()?;
        let mut moved = false;
        self.for_each_bucket_mod(
            group_idx,
            g,
            mod_bits::ZONE_MIX,
            |idx| idx.zone_mix_mods(),
            |_, m, _| {
                let r = m.route;
                if let ir::ParamAddr::ZoneMix { zone: z, row, side } = r.target
                    && z == zone.member
                    && let Some(cell) = mix
                        .get_mut(usize::from(row))
                        .and_then(|r| r.get_mut(usize::from(side)))
                {
                    let input = self.source(zone, r.source, note, age);
                    let value = input.unwrap_or(1.0);
                    #[cfg(feature = "trace")]
                    self.trace_route(zone, m, input, value, crate::RouteUnit::MixMultiplier);
                    *cell *= value;
                    moved = true;
                }
            },
        );
        moved.then_some(mix)
    }

    pub(crate) fn voice_read_cached(
        &self,
        zone: &Zone,
        note: &Note,
        age: Age,
        cache: Option<&GroupModCache>,
    ) -> Option<Read> {
        let group_idx = zone.group as usize;
        let g = self.groups.get(group_idx)?;
        let mut read = g.wavetable?;
        read.phase = (read.phase + note.draw.unit() * read.phase_random).fract();
        read.rate = self.rate as f32;
        if let Some(c) = cache
            && c.has_wt_shared
        {
            apply_wt_shared(&mut read, &c.wt_shared);
        }
        let use_cache = cache.is_some();
        if !use_cache || cache.is_some_and(|c| c.wt_has_voice) {
            let free = cache.map_or(0, |c| c.free_lfo_mask);
            self.for_each_bucket_mod(
                group_idx,
                g,
                mod_bits::WAVETABLE,
                |idx| idx.wt_mods(),
                |i, m, idx| {
                    let r = m.route;
                    if use_cache && (r.depth == 0.0 || route_shared(g, idx, i, r.source, free)) {
                        return;
                    }
                    if let ir::ParamAddr::Wavetable(value) = r.target {
                        let input = self.routed(zone, r.source, note, age);
                        let moved = input.unwrap_or(0.0) * r.depth;
                        #[cfg(feature = "trace")]
                        if !use_cache {
                            self.trace_route(
                                zone,
                                m,
                                input,
                                moved,
                                crate::RouteUnit::TableFraction,
                            );
                        }
                        if let Some(v) = table_value(&mut read, value) {
                            *v += moved;
                        }
                    }
                },
            );
        }
        for v in [Position, Warp(0), Warp(1), Inharmonic, ModAmount, ModTune] {
            if let Some(v) = table_value(&mut read, v) {
                *v = v.clamp(0.0, 1.0);
            }
        }
        Some(read)
    }

    pub(crate) fn group_pan(&self, zone: &Zone) -> f32 {
        self.level(zone).pan
    }

    fn level(&self, zone: &Zone) -> Level {
        let group = self.group(zone).map_or(Level::UNITY, |g| g.level);
        Level {
            tune: group.tune + self.instrument.tune,
            ..group
        }
    }

    fn lfo_value(&self, zone: &Zone, n: u8, note: &Note, age: Age) -> Option<f32> {
        let lfo = self.moved_lfo(zone, n, note, age)?;
        if let ir::Wave::Chaos { .. } = lfo.wave {
            return age.chaos.get(usize::from(n)).map(|c| c[3]);
        }
        let seed = match lfo.clock {
            ir::Clock::Voice | ir::Clock::VoiceOneShot => note.draw.seed(),
            ir::Clock::Free | ir::Clock::FreeOneShot => {
                zone.group.wrapping_mul(32).wrapping_add(u32::from(n))
            }
        };
        Some(modulators::lfo(&lfo, age, seed, self.tempo))
    }

    pub(crate) fn lfo_phase_offsets(&self, zone: &Zone, note: &Note, onset: Age, out: &mut [f32]) {
        out.fill(0.0);
        let group_idx = zone.group as usize;
        let Some(g) = self.groups.get(group_idx) else {
            return;
        };
        if !g.has_mod(mod_bits::LFO_PARAM) {
            return;
        }
        let mod_idx = self.group_mod_index(group_idx, g);
        if mod_idx.is_some_and(|idx| !idx.has_lfo_phase()) {
            return;
        }
        for (n, offset) in (0u8..=u8::MAX).zip(out.iter_mut()).take(g.lfos.len()) {
            if mod_idx.is_some_and(|idx| !idx.lfo_needs_phase(n)) {
                continue;
            }
            let Some(_active) = self.evaluation.enter(Dependency::LfoMotion, n) else {
                continue;
            };
            self.for_each_bucket_mod_exact(
                g,
                mod_idx,
                |idx| idx.lfo_param_mods(n),
                |m, _| {
                    let r = m.route;
                    if r.target
                        == (ir::ParamAddr::LfoParam {
                            lfo: n,
                            param: ir::LfoParam::Phase,
                        })
                    {
                        let input = self.source(zone, r.source, note, onset);
                        let value = input.unwrap_or(0.0) * r.depth;
                        #[cfg(feature = "trace")]
                        self.trace_route(zone, m, input, value, crate::RouteUnit::PhaseCycles);
                        *offset += value;
                    }
                },
            );
        }
    }

    fn moved_lfo(&self, zone: &Zone, n: u8, note: &Note, age: Age) -> Option<ir::Lfo> {
        let group_idx = zone.group as usize;
        let g = self.groups.get(group_idx)?;
        let mut lfo = *g.lfos.get(usize::from(n))?;
        if usize::from(n) < 32 && (g.lfo_oneshot_mask & (1u32 << n)) != 0 {
            lfo.clock = match lfo.clock {
                ir::Clock::Voice | ir::Clock::VoiceOneShot => ir::Clock::VoiceOneShot,
                ir::Clock::Free | ir::Clock::FreeOneShot => ir::Clock::FreeOneShot,
            };
        }
        let idx = self.group_mod_index(group_idx, g);
        if g.has_mod(mod_bits::LFO_PARAM) && idx.is_none_or(|i| i.lfo_needs_read_routes(n)) {
            let _active = self.evaluation.enter(Dependency::LfoMotion, n)?;
            let onset = Age::at_start(age.start_frame);
            self.for_each_bucket_mod_exact(
                g,
                idx,
                |i| i.lfo_param_mods(n),
                |m, _| {
                    let r = m.route;
                    let ir::ParamAddr::LfoParam { lfo: l, param } = r.target else {
                        return;
                    };
                    if l != n {
                        return;
                    }
                    match (param, r.law) {
                        (ir::LfoParam::Rate, L::Range([lo, hi])) if r.source.fixed_for_note() => {
                            let input = self.source(zone, r.source, note, onset);
                            let e = input.unwrap_or(0.0) * r.depth * r.span;
                            let f = if e == 0.0 {
                                1.0
                            } else {
                                kontra_dsp::core::math::fast_exp2_f32(e)
                            };
                            #[cfg(feature = "trace")]
                            self.trace_route(zone, m, input, f, crate::RouteUnit::RateMultiplier);
                            lfo.rate = match lfo.rate {
                                ir::Rate::Hz(hz) => ir::Rate::Hz((hz * f).clamp(lo, hi.max(lo))),
                                ir::Rate::Beats(b) => ir::Rate::Beats(b / f),
                                ir::Rate::Steps { beats, count } => {
                                    ir::Rate::Beats(beats * count / f)
                                }
                            };
                        }
                        (ir::LfoParam::PulseWidth, _) => {
                            let delta =
                                self.source(zone, r.source, note, age).unwrap_or(0.0) * r.depth;
                            if delta != 0.0 {
                                match &mut lfo.wave {
                                    ir::Wave::Square { width } | ir::Wave::Multi { width, .. } => {
                                        *width = (*width + delta).clamp(0.01, 0.99);
                                    }
                                    _ => {}
                                }
                            }
                        }
                        _ => {}
                    }
                },
            );
        } else if self.evaluation.depth.get() != 0 {
            // Preserve recursion and work budgets even for leaf nodes.
            let _active = self.evaluation.enter(Dependency::LfoMotion, n)?;
        }
        lfo.phase += age.lfo_phase.get(usize::from(n)).copied().unwrap_or(0.0);
        lfo.phase += age.warp.get(usize::from(n)).copied().unwrap_or(0.0);
        Some(lfo)
    }

    fn envelope_value(&self, zone: &Zone, n: u8, note: &Note, age: Age) -> Option<f32> {
        let group_idx = zone.group as usize;
        let g = self.groups.get(group_idx)?;
        let e = g.envelopes.get(usize::from(n))?;
        let stretch = age
            .stretch
            .get(usize::from(n))
            .copied()
            .unwrap_or(modulators::EnvScale::UNITY);
        let tempo_sync = usize::from(n) < 32 && (g.env_tempo_sync_mask & (1u32 << n)) != 0;
        let mut flex = kontra_plan::modulation::FlexMod::IDENTITY;
        if g.has_mod(mod_bits::ENV_STAGE) {
            let mod_idx = self.group_mod_index(group_idx, g);
            if mod_idx.is_none_or(|idx| idx.has_env_stage()) {
                self.for_each_bucket_mod_exact(
                    g,
                    mod_idx,
                    |idx| idx.env_stage_mods(n),
                    |m, exact| {
                        let ok = exact
                            || matches!(
                                m.route.target,
                                ir::ParamAddr::FlexStageLevel { envelope, .. }
                                    | ir::ParamAddr::FlexStageTime { envelope, .. }
                                    | ir::ParamAddr::FlexStageSlope { envelope, .. }
                                    if envelope == n
                            );
                        if ok {
                            flex.apply_route(
                                m.route,
                                |s| self.unit(zone, s, note, age),
                                |s| self.source(zone, s, note, age),
                                time_route,
                            );
                        }
                    },
                );
            }
        }
        Some(kontra_plan::modulation::breakpoints_scaled_tempo_flex(
            e, age, stretch, &flex, tempo_sync, self.tempo,
        ))
    }

    pub(crate) fn source(
        &self,
        zone: &Zone,
        source: ir::Source,
        note: &Note,
        age: Age,
    ) -> Option<f32> {
        let channel = note.host.port_channel();
        let cc = |num: u8| f32::from(self.behaviour.cc(channel, num)) * (1.0 / 127.0);
        let top = self.evaluation.depth.get() == 0 && !self.is_tracing();
        match source {
            ir::Source::Shaped(n) => {
                let eval = || {
                    let t = self.group(zone)?.shapers.get(usize::from(n))?;
                    self.through_indexed(zone, Some(n), t, note, age, self.shaper_key(zone, n, t))
                };
                if top {
                    self.memo.cached(modulators::MemoKind::Shaped, n, age, eval)
                } else {
                    eval()
                }
            }
            ir::Source::Blend(n) => {
                let eval = || {
                    let g = self.group(zone)?;
                    let bank = self
                        .group_mod_index(zone.group as usize, g)
                        .map(|idx| &idx.blend_keys);
                    kontra_plan::modulation::BlendKeys::evaluate(bank, &g.blends, n, |t, key| {
                        self.through_indexed(zone, None, t, note, age, key)
                    })
                };
                if top {
                    self.memo.cached(modulators::MemoKind::Blend, n, age, eval)
                } else {
                    eval()
                }
            }
            ir::Source::Envelope(n) => {
                self.memo
                    .cached(modulators::MemoKind::Envelope, n, age, || {
                        self.envelope_value(zone, n, note, age)
                    })
            }
            ir::Source::Lfo(n) if self.evaluation.depth.get() != 0 => {
                self.lfo_value(zone, n, note, age)
            }
            ir::Source::Lfo(n) => self.memo.cached(modulators::MemoKind::Lfo, n, age, || {
                self.lfo_value(zone, n, note, age)
            }),
            ir::Source::Velocity => Some(note.velocity as f32),
            ir::Source::ReleaseVelocity => Some(note.release_velocity),
            ir::Source::Controller(num) => Some(cc(num)),
            ir::Source::ControllerFrom { cc: num, start } => {
                Some(if self.behaviour.cc_arrived(channel, num) {
                    cc(num)
                } else {
                    f32::from(start) / 127.0
                })
            }
            ir::Source::PitchBend => Some(self.bend(note, channel)),
            ir::Source::Pressure => Some(
                note.expression_pressure
                    .unwrap_or_else(|| self.behaviour.pressure(channel)),
            ),
            ir::Source::PolyPressure => Some(note.expression_pressure.unwrap_or(0.0)),
            ir::Source::ChannelPressure => Some(self.behaviour.pressure(channel)),
            ir::Source::NoteExpr(expr) => Some(match expr {
                ir::NoteExpr::Pressure => note
                    .expression_pressure
                    .unwrap_or_else(|| self.behaviour.pressure(channel)),
                ir::NoteExpr::Brightness => note.expression_brightness.unwrap_or_else(|| cc(74)),
                ir::NoteExpr::Vibrato => note.expression_vibrato.unwrap_or_else(|| cc(1)),
                ir::NoteExpr::Expression => note.expression_expression.unwrap_or_else(|| cc(11)),
                ir::NoteExpr::Tune => ((note.expression_tune as f32) / 12.0).clamp(-1.0, 1.0),
                ir::NoteExpr::Gain => note.expression_gain,
                ir::NoteExpr::Pan => note.expression_pan,
            }),
            ir::Source::PerNoteCc { registered, index } => {
                Some(note.per_note_cc(registered, index).unwrap_or(0.0))
            }
            ir::Source::Key => Some(f32::from(note.key) / 127.0),
            ir::Source::Constant => Some(1.0),
            ir::Source::Script(_) | ir::Source::ScriptBipolar(_) | ir::Source::Macro(_) => {
                let index = source.script_channel()?;
                Some(
                    note.mod_value(index, self.now)
                        .unwrap_or_else(|| self.script_mod(index)) as f32
                        / 1_000_000.0,
                )
            }
            ir::Source::HeldTime { span_ms } => Some(kontra_plan::held_time(span_ms, note.held)),
            ir::Source::Random { bipolar } => {
                let u = note.draw.unit();
                Some(if bipolar { 2.0 * u - 1.0 } else { u })
            }
            ir::Source::ZoneEnvelope(slot) => self.memo.zone_envelope(slot, age, || {
                let env = zone.envelopes.iter().find(|e| e.slot == slot)?;
                Some(kontra_plan::modulation::zone_envelope(
                    env,
                    if env.speed_lock {
                        age.sample_pos
                    } else {
                        age.unpitched_pos
                    },
                ))
            }),
            ir::Source::EnvelopeFollower(idx) => {
                Some(age.followers.get(usize::from(idx)).copied().unwrap_or(0.0))
            }
            ir::Source::VoiceStep { steps, legato } => {
                let n = u32::from(steps.max(1));
                let ord = if legato {
                    note.legato_ordinal
                } else {
                    note.voice_ordinal
                };
                Some((ord % n + 1) as f32 / n as f32)
            }
        }
    }

    /// `note`'s pitch bend, −1..=1: its channel's wheel, and its own bend
    /// (per-note MIDI 2.0 or MPE, a host's tune expression) as a wheel of
    /// [`PER_NOTE_BEND_SEMITONES`](kontra_events::PER_NOTE_BEND_SEMITONES).
    fn bend(&self, note: &Note, channel: u8) -> f32 {
        let own = note.expression_tune / kontra_events::PER_NOTE_BEND_SEMITONES;
        (self.behaviour.bend(channel) + own as f32).clamp(-1.0, 1.0)
    }

    #[inline]
    fn shaper_key(&self, zone: &Zone, n: u8, t: &ir::Transfer) -> Option<u64> {
        if t.stepped || t.smooth_s <= 0.0 {
            return None;
        }
        self.group_mod_index(zone.group as usize, self.group(zone)?)?
            .shaper_key(n)
    }

    /// `t`'s source through its table. A shaper may read a blend; a blend's
    /// inputs read neither (`None`: no recursion).
    fn through_indexed(
        &self,
        zone: &Zone,
        shaper_idx: Option<u8>,
        t: &ir::Transfer,
        note: &Note,
        age: Age,
        key: Option<u64>,
    ) -> Option<f32> {
        let shaper = shaper_idx.is_some();
        if t.smooth_s > 0.0
            && let ir::Source::Lfo(n) = t.source
        {
            let scale = if shaper {
                self.intensity_scale(zone, t.source, note, age)?
            } else {
                1.0
            };
            let smoothed = |back| {
                let past = Age {
                    held: age.held - back,
                    now: age.now - back,
                    ..age
                };
                let x = self.lfo_value(zone, n, note, past)? * scale;
                Some(t.apply((x + 1.0) / 2.0))
            };
            return match self.moved_lfo(zone, n, note, age) {
                Some(lfo) => {
                    // Pulse width can itself read a time-dependent source. Such
                    // windows are not a pure function of the current oscillator.
                    let g = self.group(zone)?;
                    if self.is_tracing()
                        || (g.has_mod(mod_bits::LFO_PARAM)
                            && self
                                .group_mod_index(zone.group as usize, g)
                                .is_none_or(|idx| idx.has_pulse_route(n)))
                        || matches!(lfo.wave, ir::Wave::Chaos { .. })
                    {
                        return t.smoothed(smoothed);
                    }
                    modulators::smoothed_shared(
                        t,
                        key,
                        &lfo,
                        age,
                        self.tempo,
                        scale.to_bits(),
                        || {
                            // A nested hit reuses a resolved window. On a miss
                            // keep the original dependency and work-budget checks.
                            if self.evaluation.depth.get() != 0 {
                                return t.smoothed(smoothed);
                            }
                            let (at, seed) = match lfo.clock {
                                ir::Clock::Voice | ir::Clock::VoiceOneShot => {
                                    (age.held, note.draw.seed())
                                }
                                ir::Clock::Free | ir::Clock::FreeOneShot => (
                                    age.now,
                                    zone.group.wrapping_mul(32).wrapping_add(u32::from(n)),
                                ),
                            };
                            let hz = kontra_plan::modulation::hz(&lfo, self.tempo);
                            t.smoothed(|back| {
                                let x = kontra_plan::modulation::lfo_at(
                                    &lfo,
                                    at - back,
                                    age.held - back,
                                    seed,
                                    hz,
                                );
                                Some(t.apply((x * scale + 1.0) / 2.0))
                            })
                        },
                    )
                }
                None => t.smoothed(smoothed),
            };
        }
        let x = match t.source {
            ir::Source::Shaped(_) => return None,
            ir::Source::Blend(_) if !shaper => return None,
            s if shaper => {
                self.source(zone, s, note, age)? * self.intensity_scale(zone, s, note, age)?
            }
            s => self.source(zone, s, note, age)?,
        };
        let normalize = t.source.is_bipolar()
            && (!t.table.is_empty() || matches!(t.source, ir::Source::Lfo(_)));
        let x = if normalize { (x + 1.0) * 0.5 } else { x };
        let mut val = t.apply(x);
        if t.stepped
            && let Some(g) = self.group(zone)
            && g.has_mod(mod_bits::STEP_MOD)
        {
            let delta = kontra_plan::modulation::fold_step_mod_amp(
                &g.mods,
                shaper_idx,
                x,
                t.table.len(),
                |s| self.source(zone, s, note, age),
            );
            if delta != 0.0 {
                val = (val + delta).clamp(-1.0, 1.0);
            }
        }
        Some(val)
    }

    /// A route's source scaled by the [`ir::ParamAddr::RouteIntensity`] routes on it.
    pub(crate) fn routed(
        &self,
        zone: &Zone,
        source: ir::Source,
        note: &Note,
        age: Age,
    ) -> Option<f32> {
        Some(self.source(zone, source, note, age)? * self.scale(zone, source, note, age))
    }

    /// `s` on 0..=1: a bipolar source read as `(x + 1)/2`.
    pub(crate) fn unit(&self, zone: &Zone, s: ir::Source, note: &Note, age: Age) -> Option<f32> {
        let x = self.source(zone, s, note, age)?;
        Some(if s.is_bipolar() { (x + 1.0) * 0.5 } else { x })
    }

    /// The product of the [`ir::ParamAddr::RouteIntensity`] routes on the timed source `of`.
    pub(crate) fn scale(&self, zone: &Zone, of: ir::Source, note: &Note, age: Age) -> f32 {
        self.intensity_scale(zone, of, note, age).unwrap_or(1.0)
    }

    fn intensity_scale(&self, zone: &Zone, of: ir::Source, note: &Note, age: Age) -> Option<f32> {
        let (dependency, index, kind, is_lfo) = match of {
            ir::Source::Lfo(n) => (
                Dependency::LfoIntensity,
                n,
                modulators::MemoKind::LfoScale,
                true,
            ),
            ir::Source::Envelope(n) => (
                Dependency::EnvelopeIntensity,
                n,
                modulators::MemoKind::EnvScale,
                false,
            ),
            _ => return Some(1.0),
        };
        let group_idx = zone.group as usize;
        let Some(group) = self.groups.get(group_idx) else {
            return Some(1.0);
        };
        if !group.has_mod(mod_bits::ROUTE_INTENSITY) {
            return Some(1.0);
        }
        let mod_idx = self.group_mod_index(group_idx, group);
        if let Some(idx) = mod_idx {
            if !idx.has_intensity() {
                return Some(1.0);
            }
            let (bucket, _) = if is_lfo {
                idx.intensity_lfo_mods(index)
            } else {
                idx.intensity_env_mods(index)
            };
            if bucket.is_empty() {
                return Some(1.0);
            }
        }
        let eval = || {
            let _active = self.evaluation.enter(dependency, index)?;
            let tracing = self.is_tracing();
            let (mut prod, mut add) = (1.0f32, 0.0f32);
            self.for_each_bucket_mod_exact(
                group,
                mod_idx,
                |idx| {
                    if is_lfo {
                        idx.intensity_lfo_mods(index)
                    } else {
                        idx.intensity_env_mods(index)
                    }
                },
                |m, exact| {
                    let r = m.route;
                    let is_add = match r.target {
                        ir::ParamAddr::RouteIntensity { of: t } if exact || t == of => false,
                        ir::ParamAddr::LegacyAddIntensity { of: t } if exact || t == of => true,
                        _ => return,
                    };
                    if !tracing && r.depth == 0.0 {
                        return;
                    }
                    let Some(input) = self.unit(zone, r.source, note, age) else {
                        return;
                    };
                    let val = if is_add {
                        let d = input.clamp(0.0, 1.0) * r.depth;
                        add += d;
                        d
                    } else {
                        let x = if r.depth < 0.0 { 1.0 - input } else { input };
                        let v = (1.0 - (1.0 - x.clamp(0.0, 1.0)) * r.depth.abs()).max(0.0);
                        prod *= v;
                        v
                    };
                    #[cfg(feature = "trace")]
                    self.trace_route(
                        zone,
                        m,
                        Some(input),
                        val,
                        crate::RouteUnit::IntensityMultiplier,
                    );
                    #[cfg(not(feature = "trace"))]
                    let _ = val;
                },
            );
            Some((prod + add).max(0.0))
        };
        if self.evaluation.depth.get() == 0 && !self.is_tracing() {
            self.memo.cached(kind, index, age, eval)
        } else {
            eval()
        }
    }

    pub(crate) fn loop_shift(&self, zone: &Zone, note: &Note, age: Age) -> [f32; 2] {
        let mut shift = [0.0; 2];
        let Some(g) = self.group(zone) else {
            return shift;
        };
        self.for_each_bucket_mod(
            zone.group as usize,
            g,
            mod_bits::LOOP_SHIFT,
            |idx| idx.loop_shift_mods(),
            |_, m, _| {
                let r = m.route;
                if let ir::ParamAddr::LoopShift { length } = r.target
                    && let Some(x) = self.source(zone, r.source, note, age)
                    && let Some(s) = shift.get_mut(usize::from(length))
                {
                    let value = x * r.depth;
                    #[cfg(feature = "trace")]
                    self.trace_route(zone, m, Some(x), value, crate::RouteUnit::LoopFraction);
                    *s += value;
                }
            },
        );
        shift
    }

    pub(crate) fn start_offset(&self, zone: &Zone, note: &Note, age: Age) -> i64 {
        let Some(g) = self.group(zone) else { return 0 };
        let mut x = 0.0f32;
        self.for_each_bucket_mod(
            zone.group as usize,
            g,
            mod_bits::SAMPLE_START,
            |idx| idx.sample_start_mods(),
            |_, m, _| {
                let r = m.route;
                if r.target == ir::ParamAddr::SampleStart
                    && let Some(v) = self.source(zone, r.source, note, age)
                {
                    let value = v * r.depth;
                    #[cfg(feature = "trace")]
                    self.trace_route(
                        zone,
                        m,
                        Some(v),
                        value,
                        crate::RouteUnit::SampleStartFraction,
                    );
                    x += value;
                }
            },
        );
        let range = zone.start_mod as f64;
        (f64::from(x) * range).round().clamp(-range, range) as i64
    }

    pub(crate) fn stretches(
        &self,
        zone: &Zone,
        note: &Note,
        age: Age,
        out: &mut [modulators::EnvScale],
    ) {
        out.fill(modulators::EnvScale::UNITY);
        self.apply_env_stretches(zone, note, age, out, false);
    }

    pub(crate) fn release_stretches(
        &self,
        zone: &Zone,
        note: &Note,
        age: Age,
        out: &mut [modulators::EnvScale],
    ) -> bool {
        self.apply_env_stretches(zone, note, age, out, true)
    }

    fn apply_env_stretches(
        &self,
        zone: &Zone,
        note: &Note,
        age: Age,
        out: &mut [modulators::EnvScale],
        release_only: bool,
    ) -> bool {
        let group_idx = zone.group as usize;
        let Some(g) = self.groups.get(group_idx) else {
            return false;
        };
        if !g.has_mod(mod_bits::ENV_STAGE) {
            return false;
        }
        let mod_idx = self.group_mod_index(group_idx, g);
        if mod_idx.is_some_and(|idx| !idx.has_env_stage()) {
            return false;
        }
        let mut any = false;
        for ((n, scale), e) in (0u8..=u8::MAX).zip(out).zip(&g.envelopes) {
            let drawn = |i: usize| e.points.get(i).map_or(0.0, |p| p.ms.max(0.0));
            let is_dbd = !e.stages && e.sustain.is_none() && e.points.len() == 2;
            let base = [
                drawn(0),
                if e.stages { drawn(1) } else { 0.0 },
                if e.stages { drawn(2) } else { 0.0 },
                drawn(e.sustain.map_or(usize::MAX, |s| s + 1)),
            ];
            let base_dbd = [
                if is_dbd { drawn(0) } else { 0.0 },
                if is_dbd { drawn(1) } else { 0.0 },
            ];
            if release_only && base[3] <= 0.0 {
                continue;
            }
            let (mut ms, mut dbd_ms, mut sustain, mut break_offset, mut rel_hit) =
                (base, base_dbd, 1.0f32, 0.0f32, false);
            self.for_each_bucket_mod_exact(
                g,
                mod_idx,
                |idx| idx.env_stage_mods(n),
                |m, _| {
                    let r = m.route;
                    let ir::ParamAddr::EnvelopeStage {
                        envelope: Some(env_i),
                        stage,
                    } = r.target
                    else {
                        return;
                    };
                    if env_i != n || (release_only && stage != S::Release) {
                        return;
                    }
                    let Some(x) = self.unit(zone, r.source, note, age) else {
                        return;
                    };
                    match (stage, r.law) {
                        (S::Sustain, L::Gain(curve)) if e.stages => {
                            sustain *= fast_curve_gain(curve, r.depth, x)
                        }
                        (S::Break, _) if is_dbd => {
                            let signed_x = self.source(zone, r.source, note, age).unwrap_or(x);
                            break_offset += signed_x * r.depth;
                        }
                        (S::Decay1 | S::Decay2, law) if is_dbd => {
                            let (b, d) = if stage == S::Decay2 {
                                (base_dbd[1], &mut dbd_ms[1])
                            } else {
                                (base_dbd[0], &mut dbd_ms[0])
                            };
                            if b > 0.0 {
                                *d = match law {
                                    L::Time(ts) => time_route(*d, x, r.depth, ts),
                                    _ => (*d * (1.0 + x * r.depth).max(0.05)).max(0.0),
                                };
                            }
                        }
                        (_, L::Time(ts)) => {
                            let (m, b, is_rel) = match stage {
                                S::Attack => (&mut ms[0], base[0], false),
                                S::Hold => (&mut ms[1], base[1], false),
                                S::Decay => (&mut ms[2], base[2], false),
                                S::Release => (&mut ms[3], base[3], true),
                                S::Sustain | S::Decay1 | S::Break | S::Decay2 => return,
                            };
                            if b > 0.0 {
                                *m = time_route(*m, x, r.depth, ts);
                                rel_hit |= is_rel;
                            }
                        }
                        _ => {}
                    }
                },
            );
            if release_only {
                if rel_hit {
                    scale.release = ms[3] / base[3];
                    any = true;
                }
            } else {
                let dst = [
                    &mut scale.attack,
                    &mut scale.hold,
                    &mut scale.decay,
                    &mut scale.release,
                ];
                for ((d, &b), &m) in dst.into_iter().zip(&base).zip(&ms) {
                    if b > 0.0 {
                        *d = m / b;
                    }
                }
                scale.sustain = sustain;
                if base_dbd[0] > 0.0 {
                    scale.decay1 = dbd_ms[0] / base_dbd[0];
                }
                if base_dbd[1] > 0.0 {
                    scale.decay2 = dbd_ms[1] / base_dbd[1];
                }
                scale.break_offset = break_offset;
            }
        }
        any
    }

    fn amp_envelope_bypassed(g: &Group) -> bool {
        g.has_mod(mod_bits::AMP_ENV)
            && g.mods
                .iter()
                .any(|m| m.route.target == ir::ParamAddr::AmpEnvelope)
            && g.mods
                .iter()
                .filter(|m| m.route.target == ir::ParamAddr::AmpEnvelope)
                .all(|m| m.bypass)
    }

    pub(crate) fn envelope(&self, zone: &Zone, note: &Note, age: Age) -> Ahdsr {
        let Some(g) = self.group(zone).filter(|g| !Self::amp_envelope_bypassed(g)) else {
            return Ahdsr::GATE;
        };
        let (mut e, rate) = (g.envelope, self.rate as f32);
        for m in active_mods(g, mod_bits::ENV_STAGE) {
            let r = m.route;
            let ir::ParamAddr::EnvelopeStage {
                envelope: None,
                stage,
            } = r.target
            else {
                continue;
            };
            let Some(x) = self.unit(zone, r.source, note, age) else {
                continue;
            };
            match (stage, r.law) {
                (S::Sustain, L::Gain(curve)) => {
                    e.sustain = (e.sustain * fast_curve_gain(curve, r.depth, x)).clamp(0.0, 1.0)
                }
                (_, L::Time(scale)) => {
                    let frames = match stage {
                        S::Attack => &mut e.attack,
                        S::Hold => &mut e.hold,
                        S::Decay | S::Decay1 | S::Decay2 => &mut e.decay,
                        S::Release => &mut e.release,
                        S::Sustain | S::Break => continue,
                    };
                    *frames = scale_frames(*frames, x, r.depth, scale, rate);
                    #[cfg(feature = "trace")]
                    self.trace_route(
                        zone,
                        m,
                        Some(x),
                        *frames as f32,
                        crate::RouteUnit::EnvelopeFrames,
                    );
                }
                _ => {}
            }
        }
        e
    }

    pub(crate) fn release_frames(
        &self,
        zone: &Zone,
        note: &Note,
        age: Age,
        release_base: u32,
    ) -> Option<u32> {
        let g = self
            .group(zone)
            .filter(|g| !Self::amp_envelope_bypassed(g))?;
        let (rate, mut frames, mut hit) = (self.rate as f32, release_base, false);
        for m in active_mods(g, mod_bits::ENV_STAGE) {
            let r = m.route;
            if r.target
                == (ir::ParamAddr::EnvelopeStage {
                    envelope: None,
                    stage: S::Release,
                })
                && let L::Time(scale) = r.law
                && let Some(x) = self.unit(zone, r.source, note, age)
            {
                frames = scale_frames(frames, x, r.depth, scale, rate);
                hit = true;
            }
        }
        hit.then_some(frames)
    }

    pub(crate) fn follows(&self, zone: &Zone, cc: u8) -> bool {
        if cc < 128 {
            return self.follows_any_cc(zone, 1u128 << cc);
        }
        zone.crossfades.iter().any(|x| x.control == Control::Cc(cc))
    }

    fn zone_cc_masks(&self, zone: &Zone) -> (u128, u128) {
        let gi = zone.group as usize;
        let Some(g) = self.groups.get(gi) else {
            return (0, 0);
        };
        match self.group_mod_index(gi, g) {
            Some(idx) => (idx.cc_follows, idx.cc_pitch_follows),
            None => group_cc_masks(g),
        }
    }

    pub(crate) fn follows_any_cc(&self, zone: &Zone, cc_mask: u128) -> bool {
        zone.crossfades.iter().any(|x| match x.control {
            Control::Cc(cc) if cc < 128 => (cc_mask >> cc) & 1 != 0,
            _ => false,
        }) || (self.zone_cc_masks(zone).0 & cc_mask) != 0
    }

    pub(crate) fn pitch_follows(&self, zone: &Zone, cc: u8) -> bool {
        cc < 128 && self.pitch_follows_any_cc(zone, 1u128 << cc)
    }

    pub(crate) fn pitch_follows_any_cc(&self, zone: &Zone, cc_mask: u128) -> bool {
        (self.zone_cc_masks(zone).1 & cc_mask) != 0
    }

    pub(crate) fn source_mod_deltas(
        &self,
        zone: &Zone,
        note: &Note,
        age: Age,
    ) -> Option<kontra_behaviour::source_mode::SourceModDeltas> {
        let g = self
            .group(zone)
            .filter(|g| g.has_mod(mod_bits::SOURCE_PARAM))?;
        kontra_behaviour::source_mode::fold_source_mod_deltas(&g.mods, |s| {
            self.routed(zone, s, note, age)
        })
    }

    pub(crate) fn apply_sidechain_mods(&mut self) {
        if !self.has_sidechain_mods {
            return;
        }
        let (mut bus_gains, mut pgm_gain) = ([1.0f32; 16], 1.0f32);
        let now_s = (self.now.0 as f64 / f64::from(self.rate.max(1))) as f32;
        let def_note = Note::new(
            crate::HostNote {
                port: 0,
                channel: 0,
                key: 60,
                id: 0,
                clap: false,
            },
            1.0,
            0.0,
            self.now,
            kontra_behaviour::RrDraw::default(),
        );
        let def_age = Age {
            now: now_s,
            ..Age::START
        };
        let end = self.live_end.min(self.voices.len());
        for (gi, g) in self.groups.iter().enumerate() {
            if !g.has_mod(mod_bits::SIDECHAIN) {
                continue;
            }
            let slot = (0..end).filter_map(|i| self.voices.get(i)).find(|s| {
                s.voice.is_active()
                    && self
                        .plan
                        .zones
                        .get(s.zone)
                        .is_some_and(|z| z.group as usize == gi)
            });
            let Some((zone, note, age)) = slot
                .and_then(|s| {
                    Some((
                        self.plan.zones.get(s.zone)?,
                        *self.notes.get(s.note?)?,
                        self.slot_age(s),
                    ))
                })
                .or_else(|| {
                    self.plan
                        .zones
                        .iter()
                        .find(|z| z.group as usize == gi)
                        .map(|z| (z, def_note, def_age))
                })
            else {
                continue;
            };
            kontra_behaviour::source_mode::fold_sidechain_mods(
                &g.mods,
                &mut bus_gains,
                &mut pgm_gain,
                |s| self.source(zone, s, &note, age),
            );
        }
        for b in &mut self.buses {
            b.rack.set_sidechain_gains(bus_gains, pgm_gain);
        }
        self.rack.set_sidechain_gains(bus_gains, pgm_gain);
        self.main.set_sidechain_gains(bus_gains, pgm_gain);
    }
}

#[inline]
fn gain(zone: &Zone, note: &Note, level: Level, modulated: f32, law: ir::Balance) -> [f32; 2] {
    let script = if note.script_volume == 0 {
        1.0
    } else {
        kontra_dsp::core::math::db_to_gain_f32(note.script_volume as f32 * 0.001)
    };
    let g = zone.gain * level.gain * note.expression_gain * script;
    let pan =
        (zone.pan + level.pan + modulated + note.expression_pan + note.script_pan as f32 * 0.001)
            .clamp(-1.0, 1.0);
    law.gains(pan).map(|side| g * side)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn modulation_dependencies_are_scoped_to_an_active_evaluation() {
        let evaluation = Evaluation::default();
        let motion = evaluation.enter(Dependency::LfoMotion, 255).unwrap();
        let intensity = evaluation.enter(Dependency::LfoIntensity, 255).unwrap();
        assert!(evaluation.enter(Dependency::LfoMotion, 255).is_none());
        assert!(
            evaluation
                .enter(Dependency::EnvelopeIntensity, 255)
                .is_some()
        );
        drop(intensity);
        drop(motion);
        assert!(evaluation.enter(Dependency::LfoMotion, 255).is_some());
        assert_eq!(evaluation.depth.get(), 0);
    }

    #[test]
    fn sibling_reads_under_one_root_share_a_work_budget() {
        let evaluation = Evaluation::default();
        let root = evaluation.enter(Dependency::LfoMotion, 0).unwrap();
        // Siblings enter and leave at depth 1: without a budget, unbounded.
        let entered = (0..5000)
            .filter(|_| evaluation.enter(Dependency::LfoMotion, 1).is_some())
            .count();
        assert!(entered < 1024, "{entered}");
        drop(root);
        // The next root read starts a fresh budget.
        assert!(evaluation.enter(Dependency::LfoMotion, 0).is_some());
    }

    #[test]
    fn kt01_ahdsr_time_route_and_sustain_match_binary_fcubic_values() {
        // Binary [ref]: 1000 ms attack at x = 0.5, i = 1.0:
        // - types 7..=13 (power 3): 2 * 501^(0.5^3) - 2 = 2.35023 ms
        // - types 1..=5  (power 1): 2 * 501^0.5 - 2     = 42.76606 ms
        let cubed = time_route(
            1000.0,
            0.5,
            1.0,
            ir::TimeScale::LogKnob {
                floor_ms: 2.0,
                power: 3,
            },
        );
        let expected_cubed = 2.0 * 501.0f32.powf(0.125) - 2.0;
        assert!(
            (cubed - expected_cubed).abs() < 1e-4,
            "got {cubed}, want {expected_cubed}"
        );
        let plain = time_route(
            1000.0,
            0.5,
            1.0,
            ir::TimeScale::LogKnob {
                floor_ms: 2.0,
                power: 1,
            },
        );
        let expected_plain = 2.0 * 501.0f32.sqrt() - 2.0;
        assert!(
            (plain - expected_plain).abs() < 1e-3,
            "got {plain}, want {expected_plain}"
        );

        // Sustain with cubed source: S' = (u * m^3)^3 = S * m^9 (0.5^9 = 1/512).
        let sustain_cubed = ir::Curve::Depth { power: 9 }.gain(1.0, 0.5);
        assert!(
            (sustain_cubed - (1.0 / 512.0)).abs() < 1e-6,
            "got {sustain_cubed}, want {}",
            1.0 / 512.0
        );
        let sustain_plain = ir::Curve::Depth { power: 3 }.gain(1.0, 0.5);
        assert!(
            (sustain_plain - 0.125).abs() < 1e-6,
            "got {sustain_plain}, want 0.125"
        );
    }

    #[test]
    fn kt04_bipolar_script_source_normalizes_through_shaper_and_unit() {
        use kontra_stream::{BlobKey, Encoding, MemSource, SampleFmt, Store, StoreConfig};
        use std::sync::Arc;

        let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
        let fmt = SampleFmt {
            encoding: Encoding::F32,
            channels: 1,
        };
        let key = BlobKey {
            file: "kt04".into(),
            offset: 0,
            fmt,
        };
        let sample = store
            .load(
                &key,
                Arc::new(MemSource::new(fmt, vec![0u8; 4 * 64])),
                64,
                std::slice::from_ref(&(0..64)),
            )
            .unwrap();
        let region = kontra_voice::Region {
            mix: None,
            table: None,
            sample,
            start: 0,
            end: 64,
            loops: Default::default(),
            reverse: false,
        };
        let zone = Zone::new(region, 60, 48_000);
        let mut plan = crate::Plan::new(vec![zone.clone()], 8);
        let shaper = ir::Transfer {
            source: ir::Source::ScriptBipolar(0),
            table: vec![-1.0, 0.0, 1.0],
            smooth_s: 0.0,
            stepped: false,
        };
        plan.groups[0].shapers.push(shaper.clone());
        let engine = Engine::new(Arc::new(plan), store.client(), 48_000);
        let mut note = Note::new(
            kontra_events::HostNote {
                port: 0,
                channel: 0,
                key: 60,
                id: 1,
                clap: false,
            },
            1.0,
            0.0,
            kontra_time::SampleTime(0),
            kontra_behaviour::RrDraw::default(),
        );

        // At rest (0), bipolar script maps to midpoint 0.5 in unit() and 0.0 through [-1, 0, 1].
        let u_zero = engine
            .unit(&zone, shaper.source, &note, Age::START)
            .unwrap();
        let t_zero = engine
            .through_indexed(&zone, None, &shaper, &note, Age::START, None)
            .unwrap();
        assert!(
            (u_zero - 0.5).abs() < 1e-6,
            "unit(0): got {u_zero}, want 0.5"
        );
        assert!(t_zero.abs() < 1e-6, "through(0): got {t_zero}, want 0.0");

        // Negative script value (-500_000 -> -0.5) must not clamp to 0.0.
        note.set_mod_value(0, -500_000, kontra_time::SampleTime(0), 0, 0);
        let u_neg = engine
            .unit(&zone, shaper.source, &note, Age::START)
            .unwrap();
        let t_neg = engine
            .through_indexed(&zone, None, &shaper, &note, Age::START, None)
            .unwrap();
        assert!(
            (u_neg - 0.25).abs() < 1e-6,
            "unit(-0.5): got {u_neg}, want 0.25"
        );
        assert!(
            (t_neg - -0.5).abs() < 1e-6,
            "through(-0.5): got {t_neg}, want -0.5"
        );

        // Unipolar Script(0) stays 0..=1 so volume routes keep 250_000 -> 0.25.
        note.set_mod_value(0, 250_000, kontra_time::SampleTime(0), 0, 0);
        let u_uni = engine
            .unit(&zone, ir::Source::Script(0), &note, Age::START)
            .unwrap();
        assert!(
            (u_uni - 0.25).abs() < 1e-6,
            "unipolar unit(0.25): got {u_uni}, want 0.25"
        );
    }

    #[test]
    fn shaped_lfo_volume_at_zero_route_intensity_is_unity_and_unipolar_effect_normalizes_all_bipolar_sources()
     {
        use kontra_stream::{BlobKey, Encoding, MemSource, SampleFmt, Store, StoreConfig};
        use std::sync::Arc;

        let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
        let fmt = SampleFmt {
            encoding: Encoding::F32,
            channels: 1,
        };
        let key = BlobKey {
            file: "mod_fixes".into(),
            offset: 0,
            fmt,
        };
        let sample = store
            .load(
                &key,
                Arc::new(MemSource::new(fmt, vec![0u8; 4 * 64])),
                64,
                std::slice::from_ref(&(0..64)),
            )
            .unwrap();
        let region = kontra_voice::Region {
            mix: None,
            table: None,
            sample,
            start: 0,
            end: 64,
            loops: Default::default(),
            reverse: false,
        };
        let zone = Zone::new(region, 60, 48_000);
        let mut plan = crate::Plan::new(vec![zone.clone()], 8);
        plan.groups[0].lfos.push(ir::Lfo {
            wave: ir::Wave::Sine,
            rate: ir::Rate::Hz(1.0),
            phase: 0.0,
            fade_ms: 0.0,
            clock: ir::Clock::Voice,
        });
        plan.groups[0].shapers.push(ir::Transfer {
            source: ir::Source::Lfo(0),
            table: vec![0.0, 0.5, 1.0],
            smooth_s: 0.0,
            stepped: false,
        });
        plan.groups[0].inserts = vec![Some(ir::Effect {
            kind: ir::EffectKind::Formant(ir::Formant {
                talk: 0.0,
                sharp: 0.0,
                size: 0.5,
                set: ir::VowelSet::First,
            }),
            bypass: false,
            output: 1.0,
            dry: 0.0,
        })];
        plan.groups[0].mods = vec![
            // CC 1 = 0 -> RouteIntensity on Lfo(0) is 0.0.
            ir::Mod {
                name: String::new(),
                slot: 0,
                target: 0,
                bypass: false,
                route: ir::ModRoute::new(
                    ir::Source::Controller(1),
                    ir::ParamAddr::RouteIntensity {
                        of: ir::Source::Lfo(0),
                    },
                    1.0,
                ),
            },
            // Shaped LFO -> Volume with Depth { power: 3 }: at RouteIntensity = 0 must be unity (1.0),
            // not 0.5^3 = 0.125 (-18 dB).
            ir::Mod {
                name: String::new(),
                slot: 1,
                target: 0,
                bypass: false,
                route: ir::ModRoute::new(ir::Source::Shaped(0), ir::ParamAddr::Volume, 1.0)
                    .law(ir::RouteLaw::Gain(ir::Curve::Depth { power: 3 })),
            },
            // Bipolar sources under RouteLaw::Unipolar on EffectParam must normalize (-1..=1 -> 0..=1).
            ir::Mod {
                name: String::new(),
                slot: 2,
                target: 0,
                bypass: false,
                route: ir::ModRoute::new(
                    ir::Source::ScriptBipolar(0),
                    ir::ParamAddr::EffectParam {
                        insert: 0,
                        param: ir::EffectParam::FormantTalk,
                    },
                    1.0,
                )
                .law(ir::RouteLaw::Unipolar),
            },
        ];
        let engine = Engine::new(Arc::new(plan), store.client(), 48_000);
        let mut note = Note::new(
            kontra_events::HostNote {
                port: 0,
                channel: 0,
                key: 60,
                id: 1,
                clap: false,
            },
            1.0,
            0.0,
            kontra_time::SampleTime(0),
            kontra_behaviour::RrDraw::default(),
        );
        let (gain, _) = engine
            .voice_gain_and_step_cached(
                None,
                true,
                false,
                &zone,
                &note,
                1.0,
                Age::START,
                Age::START,
                0.0,
                None,
            )
            .0
            .unwrap();
        assert!(
            (gain[0][0] - 1.0).abs() < 1e-6,
            "shaped LFO + RouteIntensity=0 on Volume must be unity 1.0, got {}",
            gain[0][0]
        );

        // ScriptBipolar(0) at rest (0.0) under RouteLaw::Unipolar maps to (0 + 1)/2 = 0.5.
        let Some(ir::EffectKind::Formant(f0)) = engine.voice_effect(&zone, 0, &note, Age::START)
        else {
            panic!("formant effect");
        };
        assert!(
            (f0.talk - 0.5).abs() < 1e-6,
            "ScriptBipolar(0) at 0 under Unipolar should be 0.5, got {}",
            f0.talk
        );
        // Negative ScriptBipolar (-1_000_000 -> -1.0) maps to 0.0, not -1.0.
        note.set_mod_value(0, -1_000_000, kontra_time::SampleTime(0), 0, 0);
        let Some(ir::EffectKind::Formant(f_neg)) = engine.voice_effect(&zone, 0, &note, Age::START)
        else {
            panic!("formant effect");
        };
        assert!(
            f_neg.talk.abs() < 1e-6,
            "ScriptBipolar(0) at -1 under Unipolar should be 0.0, got {}",
            f_neg.talk
        );
    }
}
