//! Time-varying sources, read from a voice's age: breakpoint envelopes and
//! LFOs. Evaluated in closed form once per span; a voice carries only the
//! cycles live rate routes added to its LFOs ([`Age::warp`]).

use std::cell::Cell;

use kontra_ir as ir;
use kontra_time::SampleTime;

use crate::ledger::Note;
use crate::voice_gain::{self, GROUP_PAN_TAU_MS};
use crate::{Engine, MAX_SPAN, mod_bits};

/// Source values read more than once while one voice refreshes (per route,
/// and again for the next refresh's ramp). Live only between [`Memo::begin`]
/// and [`Memo::end`]: no event or script write lands inside one voice's
/// refresh, so a repeat read at the same age is the same value.
#[derive(Default)]
pub(crate) struct Memo {
    live: Cell<bool>,
    /// Monotonic generation stamped on every cached entry; `begin()` increments
    /// it in O(1) instead of clearing all 48 cells per voice.
    generation: Cell<u32>,
    lfo: [Slot; MEMO],
    envelope: [Slot; MEMO],
    zone_envelope: [Cell<Option<ZoneRead>>; 16],
}

/// A cached zone read for the current voice, including both position clocks.
#[derive(Clone, Copy)]
struct ZoneRead {
    generation: u32,
    source: u8,
    position: [u64; 2],
    value: Option<f32>,
}

/// A source's value remembered at one age; `generation` matches `Memo::generation`.
type Aged = (u32, u64, Option<f32>);

/// Up to two ages (now, and the next refresh) per source.
#[derive(Default)]
struct Slot([Cell<Aged>; 2]);

impl Memo {
    #[inline]
    pub(crate) fn begin(&self) {
        let next = self.generation.get().wrapping_add(1);
        if next == 0 {
            std::hint::cold_path();
            for c in self.lfo.iter().chain(&self.envelope).flat_map(|s| &s.0) {
                c.set((0, 0, None));
            }
            for entry in &self.zone_envelope {
                entry.set(None);
            }
            self.generation.set(1);
        } else {
            self.generation.set(next);
        }
        self.live.set(true);
    }

    #[inline]
    pub(crate) fn end(&self) {
        self.live.set(false);
    }

    #[inline]
    pub(crate) fn lfo(&self, n: u8, age: Age, f: impl FnOnce() -> Option<f32>) -> Option<f32> {
        self.read(self.lfo.get(usize::from(n)), age, f)
    }

    #[inline]
    pub(crate) fn envelope(&self, n: u8, age: Age, f: impl FnOnce() -> Option<f32>) -> Option<f32> {
        self.read(self.envelope.get(usize::from(n)), age, f)
    }

    #[inline]
    pub(crate) fn zone_envelope(
        &self,
        source: u8,
        age: Age,
        f: impl FnOnce() -> Option<f32>,
    ) -> Option<f32> {
        let Some(entry) = self
            .live
            .get()
            .then(|| {
                self.zone_envelope
                    .get(usize::from(source) % self.zone_envelope.len())
            })
            .flatten()
        else {
            return f();
        };
        let generation = self.generation.get();
        let position = [age.sample_pos.to_bits(), age.unpitched_pos.to_bits()];
        if let Some(read) = entry.get()
            && read.generation == generation
            && read.source == source
            && read.position == position
        {
            return read.value;
        }
        let value = f();
        entry.set(Some(ZoneRead {
            generation,
            source,
            position,
            value,
        }));
        value
    }

    #[inline]
    fn read(&self, slot: Option<&Slot>, age: Age, f: impl FnOnce() -> Option<f32>) -> Option<f32> {
        let Some(slot) = slot.filter(|_| self.live.get()) else {
            return f();
        };
        let generation = self.generation.get();
        let key = u64::from(age.held.to_bits()) << 32 | u64::from(age.now.to_bits());
        let [c0, c1] = &slot.0;
        let e0 = c0.get();
        if e0.0 == generation && e0.1 == key {
            return e0.2;
        }
        let e1 = c1.get();
        if e1.0 == generation && e1.1 == key {
            return e1.2;
        }
        let v = f();
        if e0.0 != generation {
            c0.set((generation, key, v));
        } else if e1.0 != generation {
            c1.set((generation, key, v));
        }
        v
    }
}

pub(crate) use kontra_plan::modulation::{
    Age, CHAOS_START, Chaos, EnvScale, chaos_step, lfo, smoothed_shared, stretched,
};

/// How many of a group's LFOs and envelopes [`Memo`] remembers; later
/// ones are read afresh each time.
const MEMO: usize = 8;

/// A voice's timed state ([`crate::Slot::warp`], `lfo_phase`, `chaos`, `stretch`),
/// lent out of its slot while the engine reads it and changes the voice.
#[derive(Default)]
pub(crate) struct Timed {
    pub(crate) warp: Box<[f32]>,
    pub(crate) lfo_phase: Box<[f32]>,
    pub(crate) chaos: Box<[Chaos]>,
    pub(crate) stretch: Box<[EnvScale]>,
}

impl Timed {
    /// `timing` reading this state.
    pub(crate) fn age<'a>(&'a self, timing: Age<'static>) -> Age<'a> {
        Age {
            warp: &self.warp,
            lfo_phase: &self.lfo_phase,
            chaos: &self.chaos,
            stretch: &self.stretch,
            ..timing
        }
    }
}

impl Engine {
    /// Voice `i`'s timed state, taken out of its slot (no allocation): give
    /// it back by assigning the slot's fields.
    pub(crate) fn lend_timed(&mut self, i: usize) -> Timed {
        let Some(s) = self.voices.get_mut(i) else {
            return Timed::default();
        };
        Timed {
            warp: std::mem::take(&mut s.warp),
            lfo_phase: std::mem::take(&mut s.lfo_phase),
            chaos: std::mem::take(&mut s.chaos),
            stretch: std::mem::take(&mut s.stretch),
        }
    }

    /// A voice's age now, from when it started and when its key went up.
    #[inline]
    pub(crate) fn age(&self, started: SampleTime, released: Option<SampleTime>) -> Age<'static> {
        let inv_rate = 1.0 / self.rate as f32;
        let seconds = |t: SampleTime| t.0 as f32 * inv_rate;
        Age {
            held: seconds(SampleTime(self.now.0.saturating_sub(started.0))),
            released: released.map(|r| seconds(SampleTime(r.0.saturating_sub(started.0)))),
            now: seconds(self.now),
            ..Age::START
        }
    }

    /// The full modulation age of an active voice slot, including its
    /// sample-position coordinates for per-zone envelopes.
    pub(crate) fn slot_age<'a>(&self, slot: &'a crate::Slot) -> Age<'a> {
        Age {
            warp: &slot.warp,
            lfo_phase: &slot.lfo_phase,
            chaos: &slot.chaos,
            stretch: &slot.stretch,
            ..self.slot_timing(slot)
        }
    }

    /// [`Self::slot_age`] without the slot's timed state, for a caller that
    /// lends that out ([`Self::lend_timed`]) while it changes the engine.
    pub(crate) fn slot_timing(&self, slot: &crate::Slot) -> Age<'static> {
        let elapsed = self.now.0.saturating_sub(slot.started.0) as f64;
        Age {
            start_frame: slot.start_frame,
            sample_pos: slot.start_frame + slot.voice.position(),
            unpitched_pos: slot.start_frame + elapsed,
            ..self.age(slot.started, slot.voice.released_at().map(SampleTime))
        }
    }

    /// Re-reads envelopes and LFOs for voices whose group actually has active
    /// time-varying routes, gliding voices' lagging pitch and group pan, and
    /// script-mod ramps; skips static sustained voices in O(1) once per
    /// [`MAX_SPAN`] grid step.
    pub(crate) fn refresh_timed(&mut self) {
        let end = self.live_end.min(self.voices.len());
        if end == 0 {
            return;
        }
        // Lazily cloned only if at least one voice needs a timed refresh, avoiding
        // atomic Arc refcount churn on static sustained spans.
        let mut plan_ref: Option<std::sync::Arc<crate::Plan>> = None;
        let ramping = self.now.0 < self.ramping_until;
        let rate = self.rate;
        let span = (MAX_SPAN - self.now.0 % MAX_SPAN) as f32 / rate as f32;
        let law = self.plan.route_pitch;
        // Per-group caches (zero allocation on stack):
        // - `group_bits_cache`: `timed_target_bits` once per group (`u32::MAX` = uncomputed).
        // - `group_mod_cache`: shared CC/Free-LFO/EnvelopeFollower Volume/Pan/Pitch routes
        //   and pre-folded insert matrices once per active group.
        let mut group_bits_cache = [u32::MAX; 256];
        let mut group_mod_cache: [Option<voice_gain::GroupModCache>; 256] = [None; 256];
        #[cfg(feature = "trace")]
        let tracing = self.trace.is_some();
        #[cfg(not(feature = "trace"))]
        let tracing = false;
        for i in 0..end {
            let Some(slot) = self.voices.get(i) else {
                continue;
            };
            #[cfg(feature = "trace")]
            let pending = slot.pending_trace_cc.replace(0);
            if !slot.voice.is_active() {
                continue;
            }
            let Some(n) = slot.note.and_then(|n| self.notes.get(n).copied()) else {
                continue;
            };
            let zone_idx = slot.zone;
            let Some(zone_peek) = self.plan.zones.get(zone_idx) else {
                continue;
            };
            let bend_gliding = slot.bend.iter().any(|b| b[0] != b[1]);
            let pan_gliding = slot.pan[0] != slot.pan[1];
            let sliding = slot.slide.is_some();
            let group_idx = zone_peek.group as usize;
            let has_zone_env = !zone_peek.envelopes.is_empty();
            let group = self.groups.get(group_idx);
            let target_bits = match group {
                None => 0,
                Some(g) => {
                    if !ramping
                        && !has_zone_env
                        && g.envelopes.is_empty()
                        && g.lfos.is_empty()
                        && g.followers.is_empty()
                    {
                        0
                    } else if let Some(cached) = group_bits_cache.get_mut(group_idx) {
                        if *cached == u32::MAX {
                            *cached = timed_target_bits(g, ramping, true);
                        }
                        *cached
                    } else {
                        timed_target_bits(g, ramping, has_zone_env)
                    }
                }
            };
            #[cfg(feature = "trace")]
            let trace_pending = pending != 0;
            #[cfg(not(feature = "trace"))]
            let trace_pending = false;
            let do_warp =
                !slot.warp.is_empty() && group.is_some_and(|g| g.has_mod(mod_bits::LFO_PARAM));
            if !bend_gliding
                && !pan_gliding
                && !sliding
                && !do_warp
                && target_bits == 0
                && !trace_pending
            {
                continue;
            }
            let has_memo = has_zone_env
                || group.is_some_and(|g| !g.lfos.is_empty() || !g.envelopes.is_empty());
            let plan = plan_ref.get_or_insert_with(|| std::sync::Arc::clone(&self.plan));
            let Some(zone) = plan.zones.get(zone_idx) else {
                continue;
            };
            let do_gain = pan_gliding
                || trace_pending
                || (target_bits & (mod_bits::VOLUME | mod_bits::PAN)) != 0;
            let do_mix = (target_bits & mod_bits::ZONE_MIX) != 0;
            let do_read = (target_bits & mod_bits::WAVETABLE) != 0
                && group.is_some_and(|g| g.wavetable.is_some());
            let do_step =
                bend_gliding || sliding || trace_pending || (target_bits & mod_bits::PITCH) != 0;
            let do_rack = !slot.rack.is_empty()
                && (trace_pending || (target_bits & mod_bits::VOICE_RACK) != 0);
            let do_chaos = !slot.chaos.is_empty();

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
            if do_chaos {
                self.chaos(zone, &mut timed.chaos, span);
            }
            let age = timed.age(self.slot_timing(slot));
            if do_warp {
                self.warp(zone, &n, age, span, &mut next);
            }
            let (gain_update, step_update) = if !tracing
                && (do_gain || do_step)
                && let Some(entry) = group_mod_cache.get_mut(group_idx)
            {
                let channel = n.host.port_channel();
                let cached = match *entry {
                    Some(c) if c.channel == channel => Some(c),
                    None => {
                        let c = self.build_group_mod_cache(zone, &n, age);
                        *entry = Some(c);
                        Some(c)
                    }
                    Some(_) => None,
                };
                if let Some(c) = cached {
                    let to = c.level.pan;
                    let pan = if slot.pan[0] == to {
                        to
                    } else {
                        voice_gain::glide(slot.pan[0], to, GROUP_PAN_TAU_MS, MAX_SPAN as f32, rate)
                    };
                    let (g_res, s_res) = self.voice_gain_and_step_cached(
                        &c,
                        do_gain,
                        do_step,
                        zone,
                        &n,
                        slot.factor,
                        age,
                        pan,
                    );
                    (g_res.map(|(gain, lag)| (gain, lag, pan, to)), s_res)
                } else {
                    let gu = do_gain.then(|| {
                        let to = self.group_pan(zone);
                        let pan = if slot.pan[0] == to {
                            to
                        } else {
                            voice_gain::glide(
                                slot.pan[0],
                                to,
                                GROUP_PAN_TAU_MS,
                                MAX_SPAN as f32,
                                rate,
                            )
                        };
                        let (gain, lag) = self.voice_gain(zone, &n, slot.factor, age, pan);
                        (gain, lag, pan, to)
                    });
                    let su = do_step.then(|| self.step(zone, &n, age));
                    (gu, su)
                }
            } else {
                let gu = do_gain.then(|| {
                    let to = self.group_pan(zone);
                    let pan = if slot.pan[0] == to {
                        to
                    } else {
                        voice_gain::glide(slot.pan[0], to, GROUP_PAN_TAU_MS, MAX_SPAN as f32, rate)
                    };
                    let (gain, lag) = self.voice_gain(zone, &n, slot.factor, age, pan);
                    (gain, lag, pan, to)
                });
                let su = do_step.then(|| self.step(zone, &n, age));
                (gu, su)
            };
            let mix = if do_mix {
                self.voice_mix(zone, &n, age)
            } else {
                None
            };
            let read = if do_read {
                self.voice_read(zone, &n, age)
            } else {
                None
            };
            if do_rack {
                self.retune_rack(i, zone, &n, age);
            }
            if has_memo {
                self.memo.end();
            }
            #[cfg(feature = "trace")]
            if let Some(trace) = &self.trace {
                trace.routes.end();
            }
            if let Some(slot) = self.voices.get_mut(i) {
                if let Some((gain, lag, pan, to)) = gain_update {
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
                if do_warp {
                    self.warp_scratch = std::mem::replace(&mut timed.warp, next);
                }
                (slot.warp, slot.lfo_phase, slot.chaos, slot.stretch) =
                    (timed.warp, timed.lfo_phase, timed.chaos, timed.stretch);
                if let Some((step, bend)) = step_update {
                    let mut at = 0.0;
                    for (b, (st, tau_ms)) in slot.bend.iter_mut().zip(bend.lagging) {
                        let cur = if b[0] == st {
                            st
                        } else {
                            voice_gain::glide(b[0], st, tau_ms, MAX_SPAN as f32, rate)
                        };
                        *b = [cur, st];
                        at += cur;
                    }
                    slot.voice
                        .set_step(voice_gain::bent(law, step, bend.instant + at));
                    if slot.slide.is_some() {
                        self.set_pitch(i, step, bend.instant + at);
                    }
                }
            }
        }
    }

    /// `age`'s warps `span` seconds on, into `out` (one per LFO): each
    /// LFO's live rate routes, read now, held over the span (the rate steps,
    /// the phase stays continuous).
    fn warp(&self, zone: &crate::Zone, note: &Note, age: Age, span: f32, out: &mut [f32]) {
        for (w, &was) in out.iter_mut().zip(age.warp) {
            *w = was;
        }
        let Some(g) = self.groups.get(zone.group as usize) else {
            return;
        };
        if !g.has_mod(mod_bits::LFO_PARAM) {
            return;
        }
        let onset = Age::at_start(age.start_frame);
        for (n, (w, lfo)) in out.iter_mut().zip(&g.lfos).enumerate() {
            let (mut hz, mut range, mut places) = (0.0, None, 0.0f32);
            let nominal = kontra_plan::modulation::hz(lfo, self.tempo);
            let mut rated = [nominal; 2];
            for m in g.mods.iter().filter(|m| !m.bypass) {
                let ir::ModRoute {
                    source,
                    target: ir::ParamAddr::LfoParam { lfo: of, param },
                    depth,
                    law,
                    ..
                } = m.route
                else {
                    continue;
                };
                if usize::from(of) != n {
                    continue;
                }
                match (param, law) {
                    (ir::LfoParam::Division, _) => {
                        places +=
                            self.source(zone, source, note, age).unwrap_or(0.0) * depth * 29.0;
                    }
                    // An LFO source here would recurse.
                    (ir::LfoParam::Rate, ir::RouteLaw::Range([lo, hi]))
                        if !matches!(source, ir::Source::Lfo(_)) =>
                    {
                        let octaves = m.route.span;
                        let fixed = source.fixed_for_note();
                        for (live, (r, at)) in [false, true]
                            .into_iter()
                            .zip(rated.iter_mut().zip([onset, age]))
                        {
                            if !(live || fixed) {
                                continue;
                            }
                            let x = self.source(zone, source, note, at).unwrap_or(0.0);
                            let e = x * depth * octaves;
                            if e != 0.0 {
                                *r *= kontra_dsp::core::math::fast_exp2_f32(e);
                            }
                            if let ir::Rate::Hz(_) = lfo.rate {
                                *r = r.clamp(lo, hi.max(lo));
                            }
                        }
                    }
                    (ir::LfoParam::Hz, ir::RouteLaw::Range([lo, hi])) => {
                        let input = self.source(zone, source, note, age);
                        let value = input.unwrap_or(0.0) * depth * (hi - lo);
                        #[cfg(feature = "trace")]
                        self.trace_route(zone, m, input, value, crate::RouteUnit::LfoHertz);
                        hz += value;
                        range = Some([lo, hi.max(lo)]);
                    }
                    _ => {}
                }
            }
            *w = (*w + (rated[1] - rated[0]) * span).rem_euclid(1.0);
            if let (Some([lo, hi]), ir::Rate::Hz(f)) = (range, lfo.rate) {
                *w = (*w + ((f + hz).clamp(lo, hi) - f) * span).rem_euclid(1.0);
            }
            if places != 0.0
                && let ir::Rate::Beats(b) = lfo.rate
            {
                let moved = ir::Lfo {
                    rate: ir::Rate::Beats(ir::ladder_beats(b, places)),
                    ..*lfo
                };
                let extra = kontra_plan::modulation::hz(&moved, self.tempo)
                    - kontra_plan::modulation::hz(lfo, self.tempo);
                *w = (*w + extra * span).rem_euclid(1.0);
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

/// Target bits in [`mod_bits`] that [`Engine::refresh_timed`] updates.
const LIVE_TARGETS: u32 = mod_bits::VOLUME
    | mod_bits::PITCH
    | mod_bits::PAN
    | mod_bits::VOICE_RACK
    | mod_bits::WAVETABLE
    | mod_bits::ZONE_MIX
    | mod_bits::LFO_PARAM;

#[inline]
fn target_bit(target: ir::ParamAddr) -> u32 {
    match target {
        ir::ParamAddr::Volume => mod_bits::VOLUME,
        ir::ParamAddr::Pitch => mod_bits::PITCH,
        ir::ParamAddr::Pan => mod_bits::PAN,
        ir::ParamAddr::FilterCutoff { .. }
        | ir::ParamAddr::FilterResonance { .. }
        | ir::ParamAddr::EqBandGain { .. }
        | ir::ParamAddr::EffectParam { .. } => mod_bits::VOICE_RACK,
        ir::ParamAddr::Wavetable(_) => mod_bits::WAVETABLE,
        ir::ParamAddr::ZoneMix { .. } => mod_bits::ZONE_MIX,
        ir::ParamAddr::LfoParam { .. } => mod_bits::LFO_PARAM,
        _ => 0,
    }
}

#[inline]
fn source_is_timed_leaf(source: ir::Source, ramping: bool) -> bool {
    match source {
        ir::Source::Envelope(_)
        | ir::Source::Lfo(_)
        | ir::Source::EnvelopeFollower(_)
        | ir::Source::ZoneEnvelope(_) => true,
        ir::Source::Script(_) | ir::Source::ScriptBipolar(_) | ir::Source::Macro(_) => ramping,
        _ => false,
    }
}

#[inline]
fn source_is_timed_inner(g: &crate::Group, source: ir::Source, ramping: bool) -> bool {
    match source {
        ir::Source::Blend(n) => g.blends.get(usize::from(n)).is_some_and(|b| {
            b.terms.iter().any(|t| {
                source_is_timed_leaf(t.input.source, ramping)
                    || t.factors
                        .iter()
                        .any(|f| source_is_timed_leaf(f.input.source, ramping))
            })
        }),
        s => source_is_timed_leaf(s, ramping),
    }
}

#[inline]
fn source_is_timed(g: &crate::Group, source: ir::Source, ramping: bool) -> bool {
    match source {
        ir::Source::Shaped(n) => g
            .shapers
            .get(usize::from(n))
            .is_some_and(|t| source_is_timed_inner(g, t.source, ramping)),
        s => source_is_timed_inner(g, s, ramping),
    }
}

/// Returns the bitmask of [`LIVE_TARGETS`] on `g` that have at least one
/// non-bypassed modulation route driven by a time-varying source (or an active
/// script ramp). Returns `0` in O(1) when `g` has no live-target routes or no
/// timed sources at all.
#[inline]
fn timed_target_bits(g: &crate::Group, ramping: bool, has_zone_envelopes: bool) -> u32 {
    if !g.has_mod(LIVE_TARGETS) {
        return 0;
    }
    if !ramping
        && !has_zone_envelopes
        && g.envelopes.is_empty()
        && g.lfos.is_empty()
        && g.followers.is_empty()
    {
        return 0;
    }
    let mut bits = 0u32;
    for m in &g.mods {
        if m.bypass {
            continue;
        }
        let bit = target_bit(m.route.target);
        if bit != 0 && source_is_timed(g, m.route.source, ramping) {
            bits |= bit;
        }
    }
    bits
}

#[cfg(test)]
mod tests {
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
}
