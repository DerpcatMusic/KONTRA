//! Start voices for the zones selected by a note.
use kontra_behaviour::Step;

use crate::*;

impl Engine {
    pub(crate) fn start_zones(
        &mut self,
        note: NoteRef,
        attack: bool,
        accept: impl Fn(Trigger) -> bool,
    ) {
        let Some(mut n) = self.notes.get(note).copied() else {
            std::hint::cold_path();
            return;
        };
        if !self.extras.microtuning.is_key_mapped(n.key) {
            return;
        }
        let micro_semi = self.extras.microtuning.semitone_offset(n.key)
            + self.extras.leap.active_pitch_semitones();
        if attack && self.only_voice_group.is_none() && micro_semi != 0.0 {
            n.tune += micro_semi;
            if let Some(live) = self.notes.get_mut(note) {
                live.tune = n.tune;
            }
        }
        let plan = self.plan.clone();
        let key = usize::from(n.key);
        // Kontakt's system script restarts the key's release-trigger counter
        // with every ordinary note; a script that plays its releases does not.
        let restarts = attack && self.plan.release_zones == ReleaseZones::AtRelease;
        if restarts && let Some(r) = self.behaviour.rls_reset.get_mut(key) {
            *r = self.now.0;
        }
        let step = if attack {
            Step::Advance
        } else {
            Step::Reuse {
                release_random: self.behaviour.random(),
            }
        };
        let since = self.behaviour.rls_reset.get(key).map_or(n.at.0, |&r| r);
        let held_seconds = if n.key_up {
            n.held
        } else {
            self.now.0.saturating_sub(since) as f32 / self.rate as f32
        };
        // Every route reads the counter through the note, shaped or not.
        n.held = held_seconds;
        if let Some(live) = self.notes.get_mut(note) {
            live.held = held_seconds;
        }
        // A key's zones are a few of thousands: walk the key's list, or the
        // packed key ranges when the plan's zones moved, never every zone.
        let index_of = Arc::clone(&self.zone_index);
        let listed = index_of.listed(n.key);
        let count = listed.map_or(plan.zones.len(), <[u32]>::len);
        if count == 0 {
            return;
        }
        let now_secs = self.now.0 as f32 / self.rate as f32;
        let timing = self.dispatch_ns.is_some();
        let zone_start = timing.then(std::time::Instant::now);
        let now_us = self.now.0 * 1_000_000 / u64::from(self.rate.max(1));
        let mut batch = admit::Batch::default();
        // Start criteria cannot change during a zone walk. Computing this
        // for every candidate multiplied the group scan by the layer count.
        let mut rr_length = None;
        let mut started_any = false;
        for at in 0..count {
            let index = match listed.and_then(|l| l.get(at)) {
                Some(&zone) => zone as usize,
                None => at,
            };
            if !index_of.pre_matches(index, n.key, n.velocity_byte, &accept) {
                continue;
            }
            let Some(zone) = plan.zones.get(index) else {
                continue;
            };
            if !plan.relays.is_empty()
                && !ir::RelayOn::allows_group(
                    self.relay_cc,
                    zone.group,
                    plan.relays.iter().map(|r| r.on),
                )
            {
                continue;
            }
            let vg = self.zone_voice_group(zone);
            // Zones with exact-zero static gain (e.g. bypassed UVI oscillators at
            // `SILENT_OSC_DB = -1000 dB`) are skipped at note-on, matching Falcon
            // `Bypass` (unmuting takes effect on subsequent notes rather than
            // spawning silent streaming voices for every bypassed oscillator).
            let selected = zone.gain != 0.0
                && accept(zone.trigger)
                && self.masks.allows(note.slot(), zone.group)
                && self.groups.get(zone.group as usize).is_none_or(|g| {
                    !g.purged
                        && !g.muted
                        && g.midi_channel.is_none_or(|ch| {
                            if ch < 16 {
                                (n.host.port_channel() & 0x0f) == ch
                            } else {
                                n.host.port_channel() == ch
                            }
                        })
                })
                && zone.keys.contains(&n.key)
                && zone.velocities.contains(&n.velocity_byte)
                && (n.zone_slot < 0 || n.zone_slot == i32::from(zone.slot))
                && (self.only_voice_group).is_none_or(|v| vg == Some(v))
                && self
                    .buses
                    .get(plan::bus(&self.groups, zone))
                    .is_some_and(|b| b.enabled);
            let every_step = self
                .groups
                .get(zone.group as usize)
                .is_some_and(|g| g.cycling == Some(false));
            let starts_ok = if every_step || self.plan.group_start != GroupStart::System {
                true
            } else if let Some((criteria, true)) =
                self.extras.group_start_criteria.get(zone.group as usize)
            {
                let rr_length = *rr_length.get_or_insert_with(|| self.extras.max_rr_length());
                kontra_behaviour::start_criteria::eval_group_criteria(
                    &mut self.behaviour,
                    criteria,
                    zone.group,
                    index,
                    self.plan.zone_num_slices(zone.id),
                    rr_length,
                    (n.host.port_channel(), n.key, now_us),
                    n.draw,
                    step,
                    |lo, hi| {
                        self.notes.live().any(|(_, ln)| {
                            !ln.released && !ln.only_awaits_release() && (lo..=hi).contains(&ln.key)
                        })
                    },
                )
            } else {
                self.behaviour
                    .starts(zone, (n.host.port_channel(), n.key, now_us), n.draw, step)
            };
            if !selected || !starts_ok {
                continue;
            }
            // Before the limits steal the note it may slide from.
            let limits = timing.then(std::time::Instant::now);
            // Mono retargeting, chokes and group caps can alter other slots.
            if vg.is_some() || !plan.polyphony.is_empty() {
                batch = admit::Batch::default();
            }
            let slide = self.slide_for(zone.group, note, n.key);
            if let Some(vg) = vg
                && self.mono_line(vg, note, slide)
            {
                if let Some(times) = &mut self.dispatch_ns {
                    filters::add_ns(&mut times[2], limits);
                }
                continue;
            }
            if let Some(vg) = vg {
                self.choke_by(vg, note);
            }
            self.limit_group(zone.group);
            if let Some(vg) = vg {
                self.limit_voice_group(vg, note);
            }
            if let Some(times) = &mut self.dispatch_ns {
                filters::add_ns(&mut times[2], limits);
            }
            let factor = if zone.trigger == Trigger::Release {
                crate::ir::common::DB_GAIN.eval_unclamped(-zone.release_decay_db * held_seconds)
            } else {
                1.0
            };
            #[cfg(feature = "trace")]
            if let Some(trace) = &self.trace {
                trace.routes.begin_onset(index);
            }
            let mut region = zone.region.clone();
            let span = region.end.saturating_sub(region.start);
            let script = if n.offset == 0 {
                0
            } else {
                let raw = u64::from(n.offset) * u64::from(zone.sample_rate) / 1_000_000;
                if zone.offset_limited {
                    if raw > zone.start_mod { 0 } else { raw }
                } else {
                    raw.min(span)
                }
            };
            let pre_age = modulators::Age {
                now: now_secs,
                ..modulators::Age::START
            };
            let group_idx = zone.group as usize;
            let (
                has_lfo_phase,
                has_env_stage,
                has_start_mod,
                has_loop_shift,
                has_zone_mix,
                has_wavetable,
            ) = if let Some(g) = self.groups.get(group_idx) {
                let mod_idx = self.group_mod_index(group_idx, g);
                (
                    g.has_mod(mod_bits::LFO_PARAM) && mod_idx.is_none_or(|idx| idx.has_lfo_phase()),
                    g.has_mod(mod_bits::ENV_STAGE) && mod_idx.is_none_or(|idx| idx.has_env_stage()),
                    g.has_mod(mod_bits::SAMPLE_START),
                    g.has_mod(mod_bits::LOOP_SHIFT),
                    g.has_mod(mod_bits::ZONE_MIX),
                    g.wavetable.is_some(),
                )
            } else {
                (false, false, false, false, false, false)
            };
            let mut lfo_phase = has_lfo_phase.then(|| {
                let mut lp = std::mem::take(&mut self.lfo_phase_scratch);
                self.lfo_phase_offsets(zone, &n, pre_age, &mut lp);
                lp
            });
            let pre_onset = modulators::Age {
                lfo_phase: lfo_phase.as_deref().unwrap_or(&[]),
                ..pre_age
            };
            let frames = if zone.start_mod != 0 && has_start_mod {
                self.start_offset(zone, &n, pre_onset)
            } else {
                0
            };
            if region.reverse {
                // Reverse offset subtracts from end.
                region.end = region
                    .end
                    .saturating_sub(script)
                    .saturating_add_signed(frames.saturating_neg())
                    .clamp(region.start, zone.region.end);
            } else {
                region.start = region
                    .start
                    .saturating_add(script)
                    .saturating_add_signed(frames)
                    .clamp(zone.region.start, region.end);
            }
            // A reversed region shifts its mirrored loops the other way.
            let loop_shift = if has_loop_shift {
                match self.loop_shift(zone, &n, pre_onset) {
                    [s, l] if region.reverse => [-s, -l],
                    shift => shift,
                }
            } else {
                [0.0; 2]
            };
            let start_frame = if region.reverse {
                zone.region.end.saturating_sub(region.end) as f64
            } else {
                region.start as f64
            };
            let timing_age = modulators::Age {
                now: now_secs,
                ..modulators::Age::at_start(start_frame)
            };
            // Read first: onset targets see stretched envelopes and note-on LFO phase offsets.
            let stretch = has_env_stage.then(|| {
                let mut st = std::mem::take(&mut self.stretch_scratch);
                let age = modulators::Age {
                    lfo_phase: lfo_phase.as_deref().unwrap_or(&[]),
                    ..timing_age
                };
                self.stretches(zone, &n, age, &mut st);
                st
            });
            let onset_base = modulators::Age {
                stretch: stretch.as_deref().unwrap_or(&[]),
                ..timing_age
            };
            if let Some(lp) = lfo_phase.as_deref_mut() {
                self.lfo_phase_offsets(zone, &n, onset_base, lp);
            }
            let onset = modulators::Age {
                lfo_phase: lfo_phase.as_deref().unwrap_or(&[]),
                ..onset_base
            };
            let mix = (zone.region.mix.is_some() && has_zone_mix)
                .then(|| self.voice_mix(zone, &n, onset))
                .flatten();
            let read = has_wavetable
                .then(|| self.voice_read_cached(zone, &n, onset, None))
                .flatten();
            let pan = self.group_pan(zone);
            let mut base_step_cache = (f64::NAN, 0.0, 1.0);
            let (gain_opt, step_opt) = self.voice_gain_and_step_cached(
                None,
                true,
                true,
                zone,
                &n,
                factor,
                onset,
                onset,
                pan,
                Some(&mut base_step_cache),
            );
            let (gain, lag) = gain_opt.unwrap_or((
                effects::IDENTITY,
                [kontra_voice::Lag::NONE; kontra_voice::LAGS],
            ));
            let (step, bend) = step_opt.unwrap_or((1.0, voice_gain::Bend::NONE));
            let (release_base, oscillator, granular, speed) = match self.groups.get(group_idx) {
                Some(g) => (
                    g.envelope.release,
                    g.oscillator,
                    g.granular,
                    g.speed.map_or(1.0, f64::from),
                ),
                None => (0, None, None, 1.0),
            };
            let start = VoiceStart {
                region,
                loop_shift,
                mix,
                read,
                oscillator,
                granular,
                step: voice_gain::bent(
                    self.plan.route_pitch,
                    step,
                    bend.instant + bend.lagged() + slide.map_or(0.0, |s| s.offset(self.now.0)),
                ),
                gain,
                lag,
                envelope: self.envelope(zone, &n, onset),
                fade: n.fade.filter(|_| attack),
                speed,
            };
            let now = self.now;
            let slot_start = timing.then(std::time::Instant::now);
            let slot_index = self.free_slot(&mut batch);
            if let Some(times) = &mut self.dispatch_ns {
                filters::add_ns(&mut times[3], slot_start);
            }
            let Some(i) = slot_index
                .filter(|&i| i < self.voices.len())
                .inspect(|&i| self.live_end = self.live_end.max(i + 1))
            else {
                std::hint::cold_path();
                #[cfg(feature = "trace")]
                if let Some(trace) = &self.trace {
                    trace.routes.finish_onset(None);
                }
                if let Some(lp) = lfo_phase {
                    self.lfo_phase_scratch = lp;
                }
                if let Some(st) = stretch {
                    self.stretch_scratch = st;
                }
                continue;
            };
            #[cfg(feature = "trace")]
            if let Some(trace) = &self.trace {
                trace.routes.finish_onset(Some(i));
            }
            #[cfg(feature = "trace")]
            if self.trace.is_some()
                && let Some(group) = self.groups.get(zone.group as usize)
            {
                use ir::{EnvStage as S, LfoParam as L, ParamAddr as A};
                for m in group.mods.iter().filter(|m| !m.bypass) {
                    let route = m.route;
                    let (onset_timed, lfo_start) = match route.target {
                        A::EnvelopeStage {
                            stage: S::Attack | S::Release,
                            ..
                        } => (true, false),
                        A::LfoParam {
                            param: L::Phase | L::Rate,
                            ..
                        } => (true, true),
                        A::SampleStart | A::LoopShift { .. } | A::EnvelopeStage { .. } => {
                            (false, false)
                        }
                        _ => continue,
                    };
                    let source = route.driver().and_then(|s| match s {
                        ir::Source::Lfo(_) if lfo_start => None,
                        _ if onset_timed => self.source(zone, s, &n, onset),
                        _ => self.source(zone, s, &n, onset),
                    });
                    if let Some(trace) = &mut self.trace {
                        trace.push(TraceEvent::RouteOnset {
                            frame: now.0,
                            voice_slot: i,
                            zone: index,
                            mod_slot: m.slot,
                            target: m.target,
                            route,
                            source,
                        });
                    }
                }
            }
            self.behaviour.started(zone.group, now_us);
            let legato = self.groups.get(zone.group as usize).is_some_and(|g| {
                g.held.iter().any(|&(slot, key, value)| {
                    slot == -1 && key == kontra_behaviour::source_mode::KEY_TM_LEGATO && value != 0
                })
            });
            let prev_ph = self
                .voices
                .iter()
                .take(if legato { self.live_end } else { 0 })
                .find(|s| {
                    s.voice.is_active()
                        && self
                            .plan
                            .zones
                            .get(s.zone)
                            .is_some_and(|z| z.group == zone.group)
                })
                .map(|s| kontra_behaviour::source_mode::voice_phase(&s.voice));
            let source_deltas = self
                .groups
                .get(group_idx)
                .is_some_and(|g| g.has_mod(mod_bits::SOURCE_PARAM))
                .then(|| self.source_mod_deltas(zone, &n, onset))
                .flatten()
                .unwrap_or_default();
            let Some(slot) = self.voices.get_mut(i) else {
                continue;
            };
            #[cfg(feature = "trace")]
            if let Some(trace) = &mut self.trace {
                trace.push(TraceEvent::Voice {
                    frame: now.0,
                    slot: i,
                    zone: index,
                    event: VoiceEvent::Start,
                    position: start.region.start as f64,
                    step: start.step,
                    gain: start.gain.map(|row| {
                        let lagged: f32 = start.lag.iter().map(|l| l.gain).product();
                        row.map(|v| v * lagged)
                    }),
                });
            }
            slot.voice.start(start);
            slot.voice.set_rate_ratio(if zone.sample_rate == self.rate {
                1.0
            } else {
                f64::from(zone.sample_rate) / f64::from(self.rate)
            });
            let (g_lfos, g_envs, g_has_chaos) = if let Some(g) = self.groups.get(group_idx) {
                crate::refresh::apply_slot_source_mode_with(
                    slot,
                    zone,
                    g,
                    &self.extras,
                    self.tempo,
                    self.rate,
                    Some(note.event_id()),
                    prev_ph,
                    false,
                    source_deltas,
                );
                if !g.followers.is_empty() {
                    for (ef, spec) in slot.followers.iter_mut().zip(&g.followers) {
                        *ef = kontra_dsp::dynamics::EnvelopeFollower::new(
                            kontra_dsp::dynamics::EnvelopeFollowerSettings {
                                attack_ms: spec.attack_ms,
                                release_ms: spec.release_ms,
                                adaption_ms: spec.adaption_ms,
                                gain_db: spec.gain_db,
                            },
                            self.rate.max(1),
                        );
                    }
                    if let Some(fv) = slot.follower_vals.get_mut(..g.followers.len()) {
                        fv.fill(0.0);
                    }
                }
                (
                    g.lfos.len(),
                    g.envelopes.len(),
                    g.lfos
                        .iter()
                        .any(|l| matches!(l.wave, ir::Wave::Chaos { .. })),
                )
            } else {
                (0, 0, false)
            };
            slot.note = Some(note);
            slot.zone = index;
            started_any = true;
            slot.started = now;
            slot.factor = factor;
            slot.bend = bend.lagging.map(|(st, _)| [st; 2]);
            slot.pan = [pan; 2];
            slot.base_step_cache = base_step_cache;
            if let Some(w) = slot.warp.get_mut(..g_lfos) {
                w.fill(0.0);
            }
            if g_has_chaos && let Some(c) = slot.chaos.get_mut(..g_lfos) {
                c.fill(modulators::CHAOS_START);
            }
            slot.release_base = release_base;
            slot.slide = slide;
            slot.start_frame = start_frame;
            #[cfg(feature = "trace")]
            slot.pending_trace_cc.set(0);
            if slide.is_some() {
                self.set_pitch(i, step, bend.instant + bend.lagged());
            }
            #[cfg(feature = "trace")]
            if let Some(trace) = &self.trace {
                trace.routes.begin_onset(index);
            }
            let rack = timing.then(std::time::Instant::now);
            self.start_rack(i, zone, &n, onset);
            if let Some(times) = &mut self.dispatch_ns {
                filters::add_ns(&mut times[4], rack);
            }
            if let Some(slot) = self.voices.get_mut(i) {
                if let Some(mut lp) = lfo_phase {
                    std::mem::swap(&mut slot.lfo_phase, &mut lp);
                    self.lfo_phase_scratch = lp;
                } else if let Some(lp) = slot.lfo_phase.get_mut(..g_lfos) {
                    lp.fill(0.0);
                }
                if let Some(mut st) = stretch {
                    std::mem::swap(&mut slot.stretch, &mut st);
                    self.stretch_scratch = st;
                } else if let Some(st) = slot.stretch.get_mut(..g_envs) {
                    st.fill(modulators::EnvScale::UNITY);
                }
            } else {
                if let Some(lp) = lfo_phase {
                    self.lfo_phase_scratch = lp;
                }
                if let Some(st) = stretch {
                    self.stretch_scratch = st;
                }
            }
            self.record_start(&mut batch, i);
            #[cfg(feature = "trace")]
            if let Some(trace) = &self.trace {
                trace.routes.finish_onset(Some(i));
            }
        }
        if started_any {
            self.group_slots.invalidate();
        }
        if let Some(times) = &mut self.dispatch_ns {
            filters::add_ns(&mut times[1], zone_start);
        }
    }
}
