//! Recomputing sounding voices after something they read has changed.

#[cfg(feature = "trace")]
use crate::script::Kind;
use crate::{Engine, NoteRef, Slot, Zone, voice_gain};

// A slot joins a group only at start or on a plan edit. Kills can leave
// holes until the next rebuild since refresh always checks is_active.
pub(super) struct GroupSlots {
    heads: Box<[usize]>,
    links: Box<[usize]>,
    valid: bool,
}

impl GroupSlots {
    pub(super) fn new(groups: usize, pool: usize) -> Self {
        Self {
            heads: vec![usize::MAX; groups].into(),
            links: vec![usize::MAX; pool].into(),
            valid: false,
        }
    }

    pub(super) fn invalidate(&mut self) {
        self.valid = false;
    }

    pub(super) fn next(&self, slot: usize) -> usize {
        self.links.get(slot).copied().unwrap_or(usize::MAX)
    }
}

#[allow(clippy::too_many_arguments, reason = "shared voice source-mode helper")]
pub(crate) fn apply_slot_source_mode_with(
    slot: &mut Slot,
    zone: &Zone,
    group: &crate::Group,
    extras: &kontra_behaviour::ScriptExtras,
    tempo: f32,
    rate: u32,
    event_id: Option<i32>,
    prev_phase: Option<f64>,
    live_update: bool,
    mut deltas: kontra_behaviour::source_mode::SourceModDeltas,
) {
    if event_id.is_some_and(|id| extras.is_no_machine_event(id)) {
        return;
    }
    let unit = extras
        .group_speed_unit
        .get(zone.group as usize)
        .copied()
        .unwrap_or(0);
    if unit >= 5 {
        kontra_behaviour::source_mode::apply_speed_unit(
            &mut deltas,
            unit,
            f64::from(tempo),
            zone.region.end.saturating_sub(zone.region.start),
            rate,
        );
    }
    kontra_behaviour::source_mode::attach_group_mode_with_mods(
        &mut slot.voice,
        rate,
        zone.region.start,
        zone.region.end,
        &group.held,
        Some(zone.slot),
        prev_phase,
        f64::from(tempo),
        live_update,
        zone.region.reverse,
        deltas,
    );
}

impl Engine {
    pub(super) fn first_group_slot(&mut self, group: usize) -> usize {
        let index = &mut self.group_slots;
        if !index.valid {
            index.heads.fill(usize::MAX);
            for (i, (s, link)) in self
                .voices
                .iter()
                .zip(&mut index.links)
                .take(self.live_end)
                .enumerate()
                .rev()
            {
                if s.voice.is_active()
                    && let Some(z) = self.plan.zones.get(s.zone)
                    && let Some(head) = index.heads.get_mut(z.group as usize)
                {
                    *link = std::mem::replace(head, i);
                }
            }
            index.valid = true;
        }
        index.heads.get(group).copied().unwrap_or(usize::MAX)
    }

    pub(super) fn refresh_group_voices(&mut self, group: usize) {
        self.behaviour.bump_cc_epoch();
        self.refresh_voices_inner(None, 0, Some(group), None, |_, zone| {
            zone.group as usize == group
        });
    }

    #[inline]
    pub(crate) fn apply_slot_step(
        &self,
        slot: &mut Slot,
        step: f64,
        bend: voice_gain::Bend,
        glide_lag: bool,
        ramp_frames: u32,
    ) {
        let mut at = 0.0;
        for (b, (st, tau_ms)) in slot.bend.iter_mut().zip(bend.lagging) {
            if glide_lag {
                let cur = if b[0] == st {
                    st
                } else {
                    voice_gain::glide(b[0], st, tau_ms, crate::MAX_SPAN as f32, self.rate)
                };
                *b = [cur, st];
                at += cur;
            } else {
                b[1] = st;
                at += b[0];
            }
        }
        let law = self.plan.route_pitch;
        let target = voice_gain::bent(law, step, bend.instant + at);
        if slot.slide.is_some() {
            slot.voice.set_step(target);
            crate::glide::set_pitch_slot(slot, law, self.now.0, step, bend.instant + at);
        } else {
            slot.voice.ramp_step_to(target, ramp_frames);
        }
    }
    /// Recomputes pitch and gain of a note's voices; with `cc`, only the gain
    /// of voices whose zone crossfades on that controller.
    pub(crate) fn refresh_note(&mut self, note: NoteRef, cc: Option<u8>) {
        self.refresh_voices(cc, |slot, _| slot.note == Some(note));
    }

    /// Recomputes every sounding voice of a held note that `pick` accepts,
    /// in one pass over the voices; `cc` as in [`Self::refresh_note`].
    /// Each voice's result reads only its own note, zone and group, so the
    /// order the voices are visited in does not matter.
    pub(crate) fn refresh_voices(&mut self, cc: Option<u8>, pick: impl Fn(&Slot, &Zone) -> bool) {
        self.refresh_voices_inner(cc, 0, None, None, pick);
    }

    /// Recomputes every sounding voice that follows any controller bit in `cc_mask`
    /// in a single coalesced pass.
    pub(crate) fn refresh_voices_cc_mask(&mut self, cc_mask: u128) {
        self.refresh_voices_inner(None, cc_mask, None, None, |_, _| true);
    }

    pub(crate) fn refresh_channel(&mut self, channel: u8, cc: Option<u8>) {
        self.refresh_voices_inner(cc, 0, None, Some(channel), |_, _| true);
    }

    pub(crate) fn refresh_channel_cc_mask(&mut self, channel: u8, cc_mask: u128) {
        if cc_mask == 0 {
            return;
        }
        let (cc, mask) = if cc_mask.count_ones() == 1 {
            (Some(cc_mask.trailing_zeros() as u8), 0)
        } else {
            (None, cc_mask)
        };
        self.refresh_voices_inner(cc, mask, None, Some(channel), |_, _| true);
    }

    pub(crate) fn flush_deferred_channel_refreshes(&mut self) {
        let mut dirty = std::mem::take(&mut self.deferred_ch_dirty);
        while dirty != 0 {
            let ch = dirty.trailing_zeros() as usize;
            dirty &= dirty - 1;
            if let Some(mask) = self.deferred_ch_cc.get_mut(ch).map(std::mem::take)
                && mask != 0
            {
                self.refresh_channel_cc_mask(ch as u8, mask);
            }
        }
    }

    fn refresh_voices_inner(
        &mut self,
        cc: Option<u8>,
        cc_mask: u128,
        group: Option<usize>,
        channel: Option<u8>,
        pick: impl Fn(&Slot, &Zone) -> bool,
    ) {
        let end = self.live_end.min(self.voices.len());
        if end == 0 {
            return;
        }
        let mut next = group.map_or(0, |g| self.first_group_slot(g));
        if next >= end {
            return;
        }
        let tracing = self.is_tracing();
        let mut voices = std::mem::take(&mut self.voices);
        let mut cache = std::mem::take(&mut self.group_span);
        let mut eq_span = std::mem::take(&mut self.eq_span);
        cache.begin();
        eq_span.begin();
        while next < end {
            let i = next;
            next = if group.is_some() {
                self.group_slots.next(i)
            } else {
                i + 1
            };
            let Some(slot) = voices.get_mut(i) else {
                continue;
            };
            let Some(zone) = self.plan.zones.get(slot.zone) else {
                continue;
            };
            if !slot.voice.is_active() || !pick(slot, zone) {
                continue;
            }
            let Some(n) = slot.note.and_then(|note| self.notes.get(note)) else {
                continue;
            };
            if channel.is_some_and(|ch| n.host.port_channel() != ch) {
                continue;
            }
            #[cfg(feature = "trace")]
            let trace_cc = cc.or_else(|| {
                self.running
                    .is(Kind::Controller)
                    .then_some(self.running.controller())
            });
            #[cfg(feature = "trace")]
            if self.trace.is_some()
                && let Some(cc) = trace_cc
            {
                slot.pending_trace_cc
                    .set(slot.pending_trace_cc.get() | (1u128 << cc));
            }
            if cc.is_some_and(|c| !self.follows(zone, c))
                || (cc_mask != 0 && !self.follows_any_cc(zone, cc_mask))
            {
                continue;
            }
            let timing = self.slot_timing(slot);
            let age = crate::modulators::Age {
                warp: &slot.warp,
                lfo_phase: &slot.lfo_phase,
                chaos: &slot.chaos,
                stretch: &slot.stretch,
                followers: &slot.follower_vals,
                ..timing
            };
            #[cfg(feature = "trace")]
            if let (Some(trace), Some(cc)) = (&self.trace, trace_cc) {
                trace.routes.begin(i, slot.zone, cc);
            }
            let group_idx = zone.group as usize;
            let group_ref = self.groups.get(group_idx);
            let mod_idx = group_ref.and_then(|g| self.group_mod_index(group_idx, g));
            let has_memo = !zone.envelopes.is_empty() || mod_idx.is_none_or(|idx| idx.needs_memo());
            if has_memo {
                self.memo.begin();
            }
            let pitch = if let Some(c) = cc {
                self.pitch_follows(zone, c)
            } else if cc_mask != 0 {
                self.pitch_follows_any_cc(zone, cc_mask)
            } else {
                true
            };
            let do_step = pitch || tracing;
            let do_rack = !slot.rack.is_empty();
            let do_read = group_ref.is_some_and(|g| g.wavetable.is_some());
            let do_mix = zone.region.mix.is_some()
                && group_ref.is_some_and(|g| g.has_mod(crate::mod_bits::ZONE_MIX));
            let do_source = group_ref.is_some_and(|g| g.has_mod(crate::mod_bits::SOURCE_PARAM));
            let need_mask = voice_gain::CACHE_GAIN
                | (u8::from(do_step) * voice_gain::CACHE_STEP)
                | (u8::from(do_rack) * voice_gain::CACHE_RACK)
                | (u8::from(do_read) * voice_gain::CACHE_READ);
            let cached = if !tracing && !n.has_mod_values {
                cache.get_or_fill_masked(group_idx, n.host.port_channel(), need_mask, |dst, m| {
                    self.fill_group_mod_cache_masked(dst, m, zone, n, age, 0.0);
                })
            } else {
                None
            };
            let pan = [
                slot.pan[0],
                cached.map_or_else(|| self.group_pan(zone), |c| c.level.pan),
            ];
            let (gain_opt, step_opt) = self.voice_gain_and_step_cached(
                cached,
                true,
                do_step,
                zone,
                n,
                slot.factor,
                age,
                age,
                pan[0],
                Some(&mut slot.base_step_cache),
            );
            let mix = do_mix.then(|| self.voice_mix(zone, n, age)).flatten();
            let read = do_read
                .then(|| self.voice_read_cached(zone, n, age, cached))
                .flatten();
            let source_deltas = do_source
                .then(|| self.source_mod_deltas(zone, n, age))
                .flatten();
            if do_rack {
                self.retune_rack_slot(
                    &mut slot.rack,
                    Some(&mut eq_span),
                    zone,
                    n,
                    age,
                    cached,
                    false,
                );
            }
            if has_memo {
                self.memo.end();
            }
            #[cfg(feature = "trace")]
            if let Some(trace) = &self.trace {
                trace.routes.end();
            }
            slot.pan = pan;
            if let Some((gain, lag)) = gain_opt {
                slot.voice.set_gain(gain);
                slot.voice.set_lag(lag);
            }
            if let Some(mix) = mix {
                slot.voice.set_mix(mix);
            }
            if let Some(read) = read {
                slot.voice.set_read(read);
            }
            let unit = self
                .extras
                .group_speed_unit
                .get(group_idx)
                .copied()
                .unwrap_or(0);
            let unit_dirty = self
                .extras
                .group_speed_unit_dirty
                .get(group_idx)
                .copied()
                .unwrap_or(false);
            if (source_deltas.is_some() || unit >= 5 || unit_dirty)
                && let Some(g) = group_ref
            {
                let mut deltas = source_deltas.unwrap_or_default();
                if unit_dirty {
                    deltas.has_grain_speed = true;
                }
                apply_slot_source_mode_with(
                    slot,
                    zone,
                    g,
                    &self.extras,
                    self.tempo,
                    self.rate,
                    slot.note.map(|nr| nr.event_id()),
                    None,
                    true,
                    deltas,
                );
            }
            if pitch && let Some((step, bend)) = step_opt {
                self.apply_slot_step(slot, step, bend, false, 32);
            }
        }
        self.voices = voices;
        self.group_span = cache;
        self.eq_span = eq_span;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Event, HostNote, Plan, Region, SampleTime, Timed};
    use kontra_stream::{BlobKey, Encoding, MemSource, SampleFmt, Store, StoreConfig};
    use std::sync::Arc;

    #[test]
    fn group_links_match_slot_order_after_steals_and_plan_swap() {
        let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
        let fmt = SampleFmt {
            encoding: Encoding::F32,
            channels: 1,
        };
        let key = BlobKey {
            file: "groups".into(),
            offset: 0,
            fmt,
        };
        let sample = store
            .load(
                &key,
                Arc::new(MemSource::new(fmt, vec![0; 4096])),
                1024,
                std::slice::from_ref(&(0..1024)),
            )
            .unwrap();
        let make = |shift: u32| {
            let zones = (0u32..6)
                .map(|i| Zone {
                    group: (i + shift) % 3,
                    ..Zone::new(
                        Region {
                            sample: sample.clone(),
                            start: 0,
                            end: 1024,
                            reverse: false,
                            loops: None,
                            mix: None,
                            table: None,
                        },
                        60,
                        48_000,
                    )
                })
                .collect();
            Arc::new(Plan::new(zones, 8))
        };
        let mut e = Engine::new(make(0), store.client(), 48_000);
        let check = |e: &mut Engine| {
            for g in 0..3 {
                let expected: Vec<_> = e
                    .voices
                    .iter()
                    .enumerate()
                    .filter(|(_, s)| {
                        s.voice.is_active()
                            && e.plan
                                .zones
                                .get(s.zone)
                                .is_some_and(|z| z.group as usize == g)
                    })
                    .map(|(i, _)| i)
                    .collect();
                let mut got = Vec::new();
                let mut i = e.first_group_slot(g);
                while i < e.live_end {
                    got.push(i);
                    i = e.group_slots.next(i);
                    assert!(got.len() <= e.live_end);
                }
                assert_eq!(got, expected);
            }
        };
        check(&mut e);
        for id in 0..5 {
            let note = HostNote {
                port: 0,
                channel: 0,
                key: 60,
                id,
                clap: true,
            };
            e.process(
                &mut [[0.0; 2]; 8],
                &[Timed {
                    at: SampleTime(id as u64 * 8),
                    body: Event::NoteOn {
                        note,
                        velocity: 0.8,
                        tune: 0.0,
                    },
                }],
            );
            check(&mut e);
        }
        assert!(e.stats().voices_stolen > 0);
        e.swap_plan(&mut make(1), &[]);
        check(&mut e);
    }
}
