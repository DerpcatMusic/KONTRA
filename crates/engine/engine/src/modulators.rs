//! Time-varying sources, read from a voice's age: breakpoint envelopes and
//! LFOs. Evaluated in closed form once per span; a voice carries only the
//! cycles live rate routes added to its LFOs ([`Age::warp`]).

use kontra_ir as ir;
use kontra_time::SampleTime;

use crate::ledger::Note;
use crate::voice_gain::{self, GROUP_PAN_TAU_MS};
use crate::{Engine, MAX_SPAN, mod_bits};

pub(crate) use kontra_plan::modulation::{
    Age, CHAOS_START, Chaos, EnvScale, GroupSpanCache, Memo, MemoKind, chaos_step, lfo,
    smoothed_shared,
};

#[derive(Default)]
pub(crate) struct Timed {
    pub(crate) warp: Box<[f32]>,
    pub(crate) lfo_phase: Box<[f32]>,
    pub(crate) chaos: Box<[Chaos]>,
    pub(crate) stretch: Box<[EnvScale]>,
    pub(crate) follower_vals: Box<[f32]>,
}

impl Timed {
    pub(crate) fn age<'a>(&'a self, timing: Age<'static>) -> Age<'a> {
        Age {
            warp: &self.warp,
            lfo_phase: &self.lfo_phase,
            chaos: &self.chaos,
            stretch: &self.stretch,
            followers: &self.follower_vals,
            ..timing
        }
    }
}

impl Engine {
    pub(crate) fn lend_timed(&mut self, i: usize) -> Timed {
        let Some(s) = self.voices.get_mut(i) else {
            return Timed::default();
        };
        Timed {
            warp: std::mem::take(&mut s.warp),
            lfo_phase: std::mem::take(&mut s.lfo_phase),
            chaos: std::mem::take(&mut s.chaos),
            stretch: std::mem::take(&mut s.stretch),
            follower_vals: std::mem::take(&mut s.follower_vals),
        }
    }

    #[inline]
    pub(crate) fn age(&self, started: SampleTime, released: Option<SampleTime>) -> Age<'static> {
        let inv = 1.0 / self.rate as f32;
        Age {
            held: self.now.0.saturating_sub(started.0) as f32 * inv,
            released: released.map(|r| r.0.saturating_sub(started.0) as f32 * inv),
            now: self.now.0 as f32 * inv,
            ..Age::START
        }
    }

    pub(crate) fn slot_age<'a>(&self, slot: &'a crate::Slot) -> Age<'a> {
        Age {
            warp: &slot.warp,
            lfo_phase: &slot.lfo_phase,
            chaos: &slot.chaos,
            stretch: &slot.stretch,
            followers: &slot.follower_vals,
            ..self.slot_timing(slot)
        }
    }

    pub(crate) fn slot_timing(&self, slot: &crate::Slot) -> Age<'static> {
        let elapsed = self.now.0.saturating_sub(slot.started.0) as f64;
        Age {
            start_frame: slot.start_frame,
            sample_pos: slot.start_frame + slot.voice.position(),
            unpitched_pos: slot.start_frame + elapsed,
            ..self.age(slot.started, slot.voice.released_at().map(SampleTime))
        }
    }

    pub(crate) fn refresh_timed(&mut self) {
        let end = self.live_end.min(self.voices.len());
        if end == 0 {
            return;
        }
        let mut plan_ref: Option<std::sync::Arc<crate::Plan>> = None;
        let (ramping, rate, law) = (
            self.now.0 < self.ramping_until,
            self.rate,
            self.plan.route_pitch,
        );
        let span = (MAX_SPAN - self.now.0 % MAX_SPAN) as f32 / rate as f32;
        let mut cache = std::mem::take(&mut self.group_span);
        cache.begin();
        self.eq_span.begin();
        let tracing = self.is_tracing();
        let glide_step = |cur: f32, to: f32, tau: f32| {
            if cur == to {
                to
            } else {
                voice_gain::glide(cur, to, tau, MAX_SPAN as f32, rate)
            }
        };
        for i in 0..end {
            let Some(slot) = self.voices.get(i).filter(|s| s.voice.is_active()) else {
                continue;
            };
            #[cfg(feature = "trace")]
            let pending = slot.pending_trace_cc.replace(0);
            let zone_idx = slot.zone;
            let Some(zone_peek) = self.plan.zones.get(zone_idx) else {
                continue;
            };
            let (bend_gliding, pan_gliding, sliding) = (
                slot.bend.iter().any(|b| b[0] != b[1]),
                slot.pan[0] != slot.pan[1],
                slot.slide.is_some(),
            );
            let (group_idx, has_zone_env) =
                (zone_peek.group as usize, !zone_peek.envelopes.is_empty());
            let group = self.groups.get(group_idx);
            let target_bits = match group {
                Some(g)
                    if ramping
                        || has_zone_env
                        || !g.envelopes.is_empty()
                        || !g.lfos.is_empty()
                        || !g.followers.is_empty() =>
                {
                    let mod_idx = self.group_mod_index(group_idx, g);
                    cache
                        .bits(group_idx, || match mod_idx {
                            Some(idx) => idx.timed_target_bits(g, ramping, true),
                            None => kontra_plan::modulation::timed_target_bits(g, ramping, true),
                        })
                        .unwrap_or_else(|| match mod_idx {
                            Some(idx) => idx.timed_target_bits(g, ramping, has_zone_env),
                            None => {
                                kontra_plan::modulation::timed_target_bits(g, ramping, has_zone_env)
                            }
                        })
                }
                _ => 0,
            };
            #[cfg(feature = "trace")]
            let trace_pending = pending != 0;
            #[cfg(not(feature = "trace"))]
            let trace_pending = false;
            let do_warp =
                !slot.warp.is_empty() && group.is_some_and(|g| g.has_mod(mod_bits::LFO_PARAM));
            if !(bend_gliding
                || pan_gliding
                || sliding
                || do_warp
                || target_bits != 0
                || trace_pending)
            {
                continue;
            }
            let Some(n) = slot.note.and_then(|n| self.notes.get(n).copied()) else {
                continue;
            };
            let has_memo = has_zone_env
                || group.is_some_and(|g| {
                    !g.lfos.is_empty()
                        || !g.envelopes.is_empty()
                        || !g.shapers.is_empty()
                        || !g.blends.is_empty()
                });
            let plan = plan_ref.get_or_insert_with(|| std::sync::Arc::clone(&self.plan));
            let Some(zone) = plan.zones.get(zone_idx) else {
                continue;
            };
            let real_gain = pan_gliding || (target_bits & (mod_bits::VOLUME | mod_bits::PAN)) != 0;
            let real_step = bend_gliding || sliding || (target_bits & mod_bits::PITCH) != 0;
            let (do_gain, do_step) = (real_gain || trace_pending, real_step || trace_pending);
            let do_read = (target_bits & mod_bits::WAVETABLE) != 0
                && group.is_some_and(|g| g.wavetable.is_some());
            let do_rack = !slot.rack.is_empty()
                && (trace_pending || (target_bits & mod_bits::VOICE_RACK) != 0);
            let mut next = if do_warp {
                std::mem::take(&mut self.warp_scratch)
            } else {
                Box::default()
            };
            let mut timed = self.lend_timed(i);
            let Some(slot) = self.voices.get(i) else {
                continue;
            };
            #[cfg(feature = "trace")]
            if pending != 0
                && let Some(trace) = &self.trace
            {
                trace.routes.begin_mask(i, slot.zone, pending);
            }
            if has_memo {
                self.memo.begin();
            }
            if !timed.chaos.is_empty() {
                self.chaos(zone, &mut timed.chaos, span);
            }
            let age = timed.age(self.slot_timing(slot));
            if do_warp {
                self.warp(zone, &n, age, span, &mut next);
            }
            let cached = if !tracing
                && n.mod_values.iter().all(Option::is_none)
                && (do_gain || do_step || do_rack || do_read)
            {
                cache.get_or_fill(group_idx, n.host.port_channel(), |dst| {
                    self.fill_group_mod_cache(dst, zone, &n, age, span);
                })
            } else {
                None
            };
            let end_age = Age {
                held: age.held + span,
                released: age.released.map(|r| r + span),
                now: age.now + span,
                sample_pos: age.sample_pos + slot.voice.base_step() * MAX_SPAN as f64,
                unpitched_pos: age.unpitched_pos + MAX_SPAN as f64,
                ..age
            };
            let to = cached.map_or_else(|| self.group_pan(zone), |c| c.level.pan);
            let pan = if do_gain {
                glide_step(slot.pan[0], to, GROUP_PAN_TAU_MS)
            } else {
                slot.pan[0]
            };
            let (g, step_update) = self.voice_gain_and_step_cached(
                cached,
                do_gain,
                do_step,
                zone,
                &n,
                slot.factor,
                age,
                end_age,
                pan,
            );
            let gain_update = g.map(|(gain, lag)| (gain, lag, pan, to));
            let mix = ((target_bits & mod_bits::ZONE_MIX) != 0)
                .then(|| self.voice_mix(zone, &n, age))
                .flatten();
            let read = do_read
                .then(|| self.voice_read_cached(zone, &n, age, cached))
                .flatten();
            let source_deltas = ((target_bits & mod_bits::SOURCE_PARAM) != 0)
                .then(|| self.source_mod_deltas(zone, &n, age))
                .flatten();
            if do_rack {
                self.retune_rack_cached(i, zone, &n, age, cached, true);
            }
            if has_memo {
                self.memo.end();
            }
            #[cfg(feature = "trace")]
            if let Some(trace) = &self.trace {
                trace.routes.end();
            }
            let rate_now = self.rate;
            let tempo_now = f64::from(self.tempo);
            if let Some(slot) = self.voices.get_mut(i) {
                if real_gain && let Some((gain, lag, pan, to)) = gain_update {
                    slot.voice.set_gain(gain);
                    slot.voice.set_lag(lag);
                    slot.pan = [pan, to];
                }
                if let Some(mix) = mix {
                    slot.voice.set_mix(mix);
                }
                if let Some(read) = read {
                    slot.voice.set_read(read);
                }
                if let Some(mut deltas) = source_deltas
                    && !slot
                        .note
                        .is_some_and(|nr| self.extras.is_no_machine_event(nr.event_id()))
                    && let Some(g) = self.groups.get(zone.group as usize)
                {
                    let unit = self
                        .extras
                        .group_speed_unit
                        .get(zone.group as usize)
                        .copied()
                        .unwrap_or(0);
                    kontra_behaviour::source_mode::apply_speed_unit(
                        &mut deltas,
                        unit,
                        tempo_now,
                        zone.region.end.saturating_sub(zone.region.start),
                        rate_now,
                    );
                    kontra_behaviour::source_mode::attach_group_mode_with_mods(
                        &mut slot.voice,
                        rate_now,
                        zone.region.start,
                        zone.region.end,
                        &g.held,
                        Some(zone.slot),
                        None,
                        tempo_now,
                        true,
                        zone.region.reverse,
                        deltas,
                    );
                }
                if do_warp {
                    self.warp_scratch = std::mem::replace(&mut timed.warp, next);
                }
                (
                    slot.warp,
                    slot.lfo_phase,
                    slot.chaos,
                    slot.stretch,
                    slot.follower_vals,
                ) = (
                    timed.warp,
                    timed.lfo_phase,
                    timed.chaos,
                    timed.stretch,
                    timed.follower_vals,
                );
                if real_step && let Some((step, bend)) = step_update {
                    let mut at = 0.0;
                    for (b, (st, tau_ms)) in slot.bend.iter_mut().zip(bend.lagging) {
                        let cur = glide_step(b[0], st, tau_ms);
                        *b = [cur, st];
                        at += cur;
                    }
                    let target = voice_gain::bent(law, step, bend.instant + at);
                    if slot.slide.is_some() {
                        slot.voice.set_step(target);
                        self.set_pitch(i, step, bend.instant + at);
                    } else {
                        slot.voice.ramp_step_to(target, crate::MAX_SPAN as u32);
                    }
                }
            }
        }
        self.group_span = cache;
    }

    fn warp(&self, zone: &crate::Zone, note: &Note, age: Age, span: f32, out: &mut [f32]) {
        out.iter_mut().zip(age.warp).for_each(|(w, &was)| *w = was);
        let group_idx = zone.group as usize;
        let Some(g) = self
            .groups
            .get(group_idx)
            .filter(|g| g.has_mod(mod_bits::LFO_PARAM))
        else {
            return;
        };
        let mod_idx = self.group_mod_index(group_idx, g);
        let onset = Age::at_start(age.start_frame);
        for (n, (w, lfo)) in out.iter_mut().zip(&g.lfos).enumerate() {
            let Some(_active) = u8::try_from(n).ok().and_then(|idx| {
                self.evaluation
                    .enter(crate::voice_gain::Dependency::LfoMotion, idx)
            }) else {
                continue;
            };
            let (mut hz, mut range, mut places) = (0.0, None, 0.0f32);
            let mut rated = [kontra_plan::modulation::hz(lfo, self.tempo); 2];
            let mut step_mod = |m: &ir::Mod| {
                let r = m.route;
                let ir::ParamAddr::LfoParam { lfo: of, param } = r.target else {
                    return;
                };
                if usize::from(of) != n {
                    return;
                }
                match (param, r.law) {
                    (ir::LfoParam::Division, _) => {
                        places +=
                            self.source(zone, r.source, note, age).unwrap_or(0.0) * r.depth * 29.0;
                    }
                    (ir::LfoParam::Rate, ir::RouteLaw::Range([lo, hi])) => {
                        let fixed = r.source.fixed_for_note();
                        for (live, (rv, at)) in [false, true]
                            .into_iter()
                            .zip(rated.iter_mut().zip([onset, age]))
                        {
                            if !(live || fixed) {
                                continue;
                            }
                            let e = self.source(zone, r.source, note, at).unwrap_or(0.0)
                                * r.depth
                                * r.span;
                            if e != 0.0 {
                                *rv *= kontra_dsp::core::math::fast_exp2_f32(e);
                            }
                            if let ir::Rate::Hz(_) = lfo.rate {
                                *rv = rv.clamp(lo, hi.max(lo));
                            }
                        }
                    }
                    (ir::LfoParam::Hz, ir::RouteLaw::Range([lo, hi])) => {
                        let input = self.source(zone, r.source, note, age);
                        let value = input.unwrap_or(0.0) * r.depth * (hi - lo);
                        #[cfg(feature = "trace")]
                        self.trace_route(zone, m, input, value, crate::RouteUnit::LfoHertz);
                        hz += value;
                        range = Some([lo, hi.max(lo)]);
                    }
                    _ => {}
                }
            };
            if let Some(idx) = mod_idx
                && let Ok(n_u8) = u8::try_from(n)
            {
                let (bucket, _) = idx.lfo_param_mods(n_u8);
                for &ri in bucket {
                    if let Some(m) = g.mods.get(usize::from(ri)).filter(|m| !m.bypass) {
                        step_mod(m);
                    }
                }
            } else {
                for m in g.mods.iter().filter(|m| !m.bypass) {
                    step_mod(m);
                }
            }
            let wrap = |v: f32| {
                if lfo.clock.is_oneshot() {
                    v.clamp(-1.0, 1.0)
                } else {
                    v.rem_euclid(1.0)
                }
            };
            *w = wrap(*w + (rated[1] - rated[0]) * span);
            if let (Some([lo, hi]), ir::Rate::Hz(f)) = (range, lfo.rate) {
                *w = wrap(*w + ((f + hz).clamp(lo, hi) - f) * span);
            }
            if places != 0.0
                && let Some(rate) = match lfo.rate {
                    ir::Rate::Beats(b) => Some(ir::Rate::Beats(ir::ladder_beats(b, places))),
                    ir::Rate::Steps { beats, count } => Some(ir::Rate::Steps {
                        beats: ir::ladder_beats(beats, places),
                        count,
                    }),
                    ir::Rate::Hz(_) => None,
                }
            {
                let extra = kontra_plan::modulation::hz(&ir::Lfo { rate, ..*lfo }, self.tempo)
                    - kontra_plan::modulation::hz(lfo, self.tempo);
                *w = wrap(*w + extra * span);
            }
        }
    }

    /// A voice's chaotic LFOs `span` seconds on: each attractor's state
    /// (x, y, z) one Euler step further, and its level last.
    pub(crate) fn chaos(&self, zone: &crate::Zone, states: &mut [Chaos], span: f32) {
        let Some(g) = self.groups.get(zone.group as usize) else {
            return;
        };
        for (state, l) in states.iter_mut().zip(&g.lfos) {
            *state = chaos_step(l, *state, span, self.tempo);
        }
    }
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;

    use super::*;
    use kontra_plan::modulation::envelope;

    #[test]
    fn a_lorenz_lfo_wanders_both_lobes_within_its_scale() {
        let l = ir::Lfo {
            wave: ir::Wave::Chaos {
                attractor: ir::Attractor::Lorenz {
                    sigma: 10.0,
                    rho: 28.0,
                    beta: 8.0 / 3.0,
                },
                step: 1.0,
                scale: 0.05,
            },
            rate: ir::Rate::Hz(4.5),
            phase: 0.0,
            fade_ms: 0.0,
            clock: ir::Clock::Voice,
        };
        let span = MAX_SPAN as f32 / 48_000.0;
        let mut state = CHAOS_START;
        let (mut lo, mut hi) = (0f32, 0f32);
        for _ in 0..3 * 1500 {
            state = chaos_step(&l, state, span, 120.0);
            (lo, hi) = (lo.min(state[3]), hi.max(state[3]));
        }
        // x swings about ±20 between the two lobes: ±1 at this scale.
        assert!(lo < -0.6 && hi > 0.6 && lo > -1.2 && hi < 1.2, "{lo} {hi}");
    }

    #[test]
    fn zone_envelope_memo_distinguishes_positions_sources_and_voices() {
        let memo = Memo::default();
        let onset = Age::at_start(128.0);
        let later = Age {
            sample_pos: 256.0,
            ..onset
        };
        let reread = Cell::new(0);
        let read = || {
            reread.set(reread.get() + 1);
            Some(0.25)
        };

        memo.begin();
        assert_eq!(memo.zone_envelope(1, onset, read), Some(0.25));
        assert_eq!(memo.zone_envelope(1, onset, read), Some(0.25));
        assert_eq!(reread.get(), 1);
        assert_eq!(memo.zone_envelope(1, later, || Some(0.5)), Some(0.5));
        assert_eq!(memo.zone_envelope(17, later, || None), None);
        assert_eq!(memo.zone_envelope(17, later, read), None);
        assert_eq!(reread.get(), 1);
        memo.end();

        assert_eq!(memo.zone_envelope(17, later, read), Some(0.25));
        memo.begin();
        assert_eq!(memo.zone_envelope(17, later, || Some(1.0)), Some(1.0));
        memo.end();
    }

    fn at(held: f32, released: Option<f32>) -> Age<'static> {
        Age {
            held,
            released,
            now: held,
            ..Age::START
        }
    }

    #[test]
    fn an_envelope_holds_at_sustain_and_releases_from_where_it_is() {
        let point = |ms, level| ir::Breakpoint {
            ms,
            level,
            curve: 0.0,
        };
        let e = ir::Breakpoints {
            start: 0.0,
            points: vec![point(100.0, 1.0), point(100.0, 0.5), point(200.0, 0.0)],
            sustain: Some(1),
            loop_from: None,
            stages: false,
        };
        assert!((envelope(&e, at(0.05, None)) - 0.5).abs() < 1e-5);
        assert!((envelope(&e, at(0.15, None)) - 0.75).abs() < 1e-5);
        assert!((envelope(&e, at(5.0, None)) - 0.5).abs() < 1e-5);
        // Key-up mid attack: release falls from 0.5 over the last 200 ms.
        assert!((envelope(&e, at(0.15, Some(0.05))) - 0.25).abs() < 1e-5);
        assert!(envelope(&e, at(1.0, Some(0.05))).abs() < 1e-6);
    }

    #[test]
    fn a_looped_envelope_cycles_while_held() {
        let point = |ms, level| ir::Breakpoint {
            ms,
            level,
            curve: 0.0,
        };
        let e = ir::Breakpoints {
            start: 0.0,
            points: vec![point(100.0, 1.0), point(100.0, 0.0), point(100.0, 1.0)],
            sustain: Some(2),
            loop_from: Some(1),
            stages: false,
        };
        assert!((envelope(&e, at(0.25, None)) - 0.5).abs() < 1e-5);
        assert!(
            (envelope(&e, at(0.35, None)) - 0.5).abs() < 1e-5,
            "back down"
        );
        assert!((envelope(&e, at(0.45, None)) - 0.5).abs() < 1e-5, "and up");
        assert!((envelope(&e, at(0.40, None)) - 0.0).abs() < 1e-5);
    }

    #[test]
    fn an_lfo_cycles_at_its_rate() {
        let l = ir::Lfo {
            wave: ir::Wave::Sine,
            rate: ir::Rate::Hz(5.0),
            phase: 0.0,
            fade_ms: 0.0,
            clock: ir::Clock::Voice,
        };
        assert!((lfo(&l, at(0.05, None), 0, 120.0) - 1.0).abs() < 1e-4);
        assert!(lfo(&l, at(0.2, None), 0, 120.0).abs() < 1e-4);
        // A Multi's sine enters inverted; two full weights normalise to half each.
        let multi = |weights, normalize| ir::Lfo {
            wave: ir::Wave::Multi {
                weights,
                width: 0.5,
                normalize,
            },
            ..l
        };
        let sine = multi([1.0, 0.0, 0.0, 0.0, 0.0, 0.0], false);
        assert!((lfo(&sine, at(0.05, None), 0, 120.0) + 1.0).abs() < 1e-4);
        let both = multi([1.0, 0.0, 1.0, 0.0, 0.0, 0.0], true);
        // At a quarter cycle: (−1 + 0) / 2.
        assert!((lfo(&both, at(0.05, None), 0, 120.0) + 0.5).abs() < 1e-4);
    }

    #[test]
    fn a_multi_mixes_sine_triangle_ramp_and_pulse_by_sign() {
        // `s·sin + t·tri + w·(1 − 2p) + q·pulse`, the triangle from +1, as
        // weights `[−s, 0, −t, −q, 0, w]`.
        let (s, t, w, q, width) = (0.5, 0.25, 0.75, 0.2, 0.3);
        let l = ir::Lfo {
            wave: ir::Wave::Multi {
                weights: [-s, 0.0, -t, -q, 0.0, w],
                width,
                normalize: false,
            },
            rate: ir::Rate::Hz(1.0),
            phase: 0.0,
            fade_ms: 0.0,
            clock: ir::Clock::Voice,
        };
        for p in [0.0f32, 0.1, 0.29, 0.31, 0.5, 0.7, 0.95] {
            let tri = if p < 0.5 {
                1.0 - 4.0 * p
            } else {
                4.0 * p - 3.0
            };
            let pulse = if p < width { 1.0 } else { -1.0 };
            let want =
                s * (std::f32::consts::TAU * p).sin() + t * tri + w * (1.0 - 2.0 * p) + q * pulse;
            let got = lfo(&l, at(p, None), 0, 120.0);
            assert!((got - want).abs() < 1e-3, "{p}: {got} {want}");
        }
    }

    #[test]
    fn group_span_cache_invalidates_by_epoch_and_handles_wrap_and_many_groups() {
        let mut cache = GroupSpanCache::new(300);
        cache.begin();
        let mut calls = 0u32;
        let first = cache.bits(299, || {
            calls += 1;
            0xA5
        });
        let second = cache.bits(299, || {
            calls += 1;
            0xFF
        });
        assert_eq!(first, Some(0xA5));
        assert_eq!(second, Some(0xA5));
        assert_eq!(calls, 1, "same span must reuse cached bits");
        assert!(cache.bits(300, || 1).is_none());

        // Next span invalidates without clearing untouched entries.
        cache.begin();
        let next = cache.bits(299, || {
            calls += 1;
            0x5A
        });
        assert_eq!(next, Some(0x5A));
        assert_eq!(calls, 2);

        // Epoch wrap-around (u32::MAX -> 0 -> 1) must not alias an old tag.
        cache.epoch = u32::MAX;
        cache.begin();
        assert_eq!(cache.epoch, 1);
        let after_wrap = cache.bits(299, || {
            calls += 1;
            0x33
        });
        assert_eq!(after_wrap, Some(0x33));
        assert_eq!(calls, 3);
    }

    #[test]
    fn group_mod_cache_and_memo_match_uncached_evaluation_across_all_targets() {
        use kontra_stream::{BlobKey, Encoding, MemSource, SampleFmt, Store, StoreConfig};
        use std::sync::Arc;

        let mut store = Store::new(StoreConfig::DEFAULT).expect("store");
        let fmt = SampleFmt {
            encoding: Encoding::F32,
            channels: 1,
        };
        let key = BlobKey {
            file: "group_mod_cache_test".into(),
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
            .expect("sample");
        let region = kontra_voice::Region {
            mix: None,
            table: None,
            sample,
            start: 0,
            end: 64,
            loops: Default::default(),
            reverse: false,
        };
        let zone = crate::Zone::new(region, 60, 48_000);
        let mut plan = crate::Plan::new(vec![zone.clone()], 16);
        let group = &mut plan.groups[0];
        group.lfos = vec![
            // Free LFO (group-shared)
            ir::Lfo {
                wave: ir::Wave::Sine,
                rate: ir::Rate::Hz(2.5),
                phase: 0.1,
                fade_ms: 0.0,
                clock: ir::Clock::Free,
            },
            // Voice LFO (per-voice)
            ir::Lfo {
                wave: ir::Wave::Triangle,
                rate: ir::Rate::Hz(4.0),
                phase: 0.0,
                fade_ms: 0.0,
                clock: ir::Clock::Voice,
            },
        ];
        group.shapers = vec![
            ir::Transfer {
                source: ir::Source::Lfo(0),
                table: Vec::new(),
                smooth_s: 0.01,
                stepped: false,
            },
            ir::Transfer {
                source: ir::Source::Lfo(1),
                table: Vec::new(),
                smooth_s: 0.0,
                stepped: false,
            },
        ];
        group.inserts = vec![
            // Bypassed insert (skipped in retune_rack)
            Some(ir::Effect {
                kind: ir::EffectKind::Formant(ir::Formant {
                    talk: 0.2,
                    sharp: 0.3,
                    size: 0.5,
                    set: ir::VowelSet::First,
                }),
                bypass: true,
                output: 1.0,
                dry: 0.0,
            }),
            // Active filter insert (shared + per-voice + zero-depth routes)
            Some(ir::Effect {
                kind: ir::EffectKind::Filter(ir::Filter {
                    pass: ir::Pass::Low,
                    hz: 1000.0,
                    stages: 1,
                    ladder: None,
                    damping: [1.2, 1.2, 1.2],
                    gain: 1.0,
                    octaves: 4.0,
                    q_octaves: 1.0,
                    band_2v1: false,
                }),
                bypass: false,
                output: 1.0,
                dry: 0.0,
            }),
            // Active comb insert (fully group-shared)
            Some(ir::Effect {
                kind: ir::EffectKind::Comb(ir::Comb {
                    hz: 440.0,
                    feedback: 0.5,
                    octaves: 2.0,
                    forward: false,
                }),
                bypass: false,
                output: 1.0,
                dry: 0.0,
            }),
        ];
        let mk_mod = |slot: u16, route: ir::ModRoute| ir::Mod {
            name: String::new(),
            slot,
            target: 0,
            route,
            bypass: false,
        };
        group.mods = vec![
            // Group-shared smoothed Free LFO -> Volume
            mk_mod(
                0,
                ir::ModRoute::new(ir::Source::Shaped(0), ir::ParamAddr::Volume, 0.4)
                    .law(ir::RouteLaw::Gain(ir::Curve::Depth { power: 1 })),
            ),
            // Zero-depth route -> Volume (fast-skipped identically)
            mk_mod(
                1,
                ir::ModRoute::new(ir::Source::Lfo(1), ir::ParamAddr::Volume, 0.0)
                    .law(ir::RouteLaw::Gain(ir::Curve::Depth { power: 1 })),
            ),
            // Shared CC -> Pan
            mk_mod(
                2,
                ir::ModRoute::new(ir::Source::Controller(1), ir::ParamAddr::Pan, 0.35),
            ),
            // Shared Free LFO + per-voice LFO -> Pitch
            mk_mod(
                3,
                ir::ModRoute::new(ir::Source::Lfo(0), ir::ParamAddr::Pitch, 0.25).span(2.0),
            ),
            mk_mod(
                4,
                ir::ModRoute::new(ir::Source::Shaped(1), ir::ParamAddr::Pitch, 0.15).span(1.0),
            ),
            // Shared + per-voice routes on Filter (insert 1)
            mk_mod(
                5,
                ir::ModRoute::new(
                    ir::Source::Shaped(0),
                    ir::ParamAddr::FilterCutoff { insert: 1 },
                    0.3,
                ),
            ),
            mk_mod(
                6,
                ir::ModRoute::new(
                    ir::Source::Lfo(1),
                    ir::ParamAddr::FilterCutoff { insert: 1 },
                    0.2,
                ),
            ),
            // RouteIntensity scaling on Lfo(0)
            mk_mod(
                7,
                ir::ModRoute::new(
                    ir::Source::Controller(1),
                    ir::ParamAddr::RouteIntensity {
                        of: ir::Source::Lfo(0),
                    },
                    0.5,
                ),
            ),
            // Fully shared route on Comb (insert 2)
            mk_mod(
                8,
                ir::ModRoute::new(
                    ir::Source::Lfo(0),
                    ir::ParamAddr::FilterCutoff { insert: 2 },
                    0.4,
                ),
            ),
        ];
        let mut engine = Engine::new(Arc::new(plan), store.client(), 48_000);
        // Set CC1 = 96 so shared CC & intensity scaling are non-trivial.
        let mut buf = [[0.0f32; 2]; 64];
        engine.process(
            &mut buf,
            &[crate::Timed {
                at: SampleTime(0),
                body: kontra_events::Event::midi1(0xB0, 1, 96),
            }],
        );

        let zone_ref = engine.plan.zones[0].clone();
        let note = Note::new(
            kontra_events::HostNote {
                port: 0,
                channel: 0,
                key: 64,
                id: 1,
                clap: false,
            },
            0.8,
            0.0,
            SampleTime(0),
            kontra_behaviour::RrDraw::default(),
        );
        let span = MAX_SPAN as f32 / 48_000.0;
        let age = Age {
            held: 0.17,
            released: None,
            now: 0.42,
            start_frame: 0.0,
            sample_pos: 0.0,
            unpitched_pos: 0.0,
            warp: &[],
            lfo_phase: &[],
            chaos: &[],
            stretch: &[],
            followers: &[],
        };
        let end_age = Age {
            held: age.held + span,
            now: age.now + span,
            ..age
        };

        // Uncached reference (memo off)
        let (ref_gain, _) = engine.voice_gain(&zone_ref, &note, 1.0, age, 0.0);
        let (ref_step, ref_bend) = engine.step(&zone_ref, &note, end_age);
        let ref_flt = engine.voice_filter(&zone_ref, 1, &note, age).expect("flt");
        let ref_comb = engine
            .voice_comb_cached(&zone_ref, 2, &note, age, None)
            .expect("comb");

        // Cached + Memo evaluation
        engine.memo.begin();
        let mut cache = voice_gain::GroupModCache::default();
        engine.fill_group_mod_cache(&mut cache, &zone_ref, &note, age, span);
        let (got_gain_opt, got_step_opt) = engine.voice_gain_and_step_cached(
            Some(&cache),
            true,
            true,
            &zone_ref,
            &note,
            1.0,
            age,
            end_age,
            0.0,
        );
        let got_flt = engine
            .voice_filter_cached(&zone_ref, 1, &note, age, Some(&cache))
            .expect("cached flt");
        let got_comb = engine
            .voice_comb_cached(&zone_ref, 2, &note, age, Some(&cache))
            .expect("cached comb");
        engine.memo.end();

        let (got_gain, _) = got_gain_opt.expect("gain");
        let (got_step, got_bend) = got_step_opt.expect("step");
        for r in 0..2 {
            for c in 0..2 {
                assert!(
                    (got_gain[r][c] - ref_gain[r][c]).abs() < 1e-6,
                    "gain[{r}][{c}] mismatch: got={} ref={}",
                    got_gain[r][c],
                    ref_gain[r][c]
                );
            }
        }
        assert!((got_step - ref_step).abs() < 1e-9);
        assert!(
            (got_bend.instant - ref_bend.instant).abs() < 1e-6,
            "bend mismatch: got={} ref={}",
            got_bend.instant,
            ref_bend.instant
        );
        assert!(
            (got_flt.0 - ref_flt.0).abs() < 1e-4,
            "filter hz mismatch: got={} ref={}",
            got_flt.0,
            ref_flt.0
        );
        assert!(
            (got_comb.0 - ref_comb.0).abs() < 1e-4 && (got_comb.1 - ref_comb.1).abs() < 1e-6,
            "comb mismatch: got={got_comb:?} ref={ref_comb:?}"
        );
    }
}
