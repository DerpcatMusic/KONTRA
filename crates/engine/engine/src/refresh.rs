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
        self.refresh_voices_inner(None, 0, Some(group), None, |_, zone| {
            zone.group as usize == group
        });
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
        let plan = self.plan.clone();
        let tracing = self.is_tracing();
        let mut cache = std::mem::take(&mut self.group_span);
        cache.begin();
        self.eq_span.begin();
        while next < end {
            let i = next;
            next = if group.is_some() {
                self.group_slots.next(i)
            } else {
                i + 1
            };
            let Some(slot) = self.voices.get(i) else {
                continue;
            };
            let Some(zone) = plan.zones.get(slot.zone) else {
                continue;
            };
            if !slot.voice.is_active() || !pick(slot, zone) {
                continue;
            }
            let Some(n) = slot.note.and_then(|note| self.notes.get(note).copied()) else {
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
            let timed = self.lend_timed(i);
            let Some(slot) = self.voices.get(i) else {
                continue;
            };
            let age = timed.age(timing);
            #[cfg(feature = "trace")]
            if let (Some(trace), Some(cc)) = (&self.trace, trace_cc) {
                trace.routes.begin(i, slot.zone, cc);
            }
            self.memo.begin();
            let group_idx = zone.group as usize;
            let cached = if !tracing && n.mod_values.iter().all(Option::is_none) {
                cache.get_or_fill(group_idx, n.host.port_channel(), |dst| {
                    self.fill_group_mod_cache(dst, zone, &n, age, 0.0);
                })
            } else {
                None
            };
            let pan = [
                slot.pan[0],
                cached.map_or_else(|| self.group_pan(zone), |c| c.level.pan),
            ];
            let pitch = if let Some(c) = cc {
                self.pitch_follows(zone, c)
            } else if cc_mask != 0 {
                self.pitch_follows_any_cc(zone, cc_mask)
            } else {
                true
            };
            let (gain_opt, step_opt) = self.voice_gain_and_step_cached(
                cached,
                true,
                pitch || tracing,
                zone,
                &n,
                slot.factor,
                age,
                age,
                pan[0],
            );
            let mix = self.voice_mix(zone, &n, age);
            let read = self.voice_read_cached(zone, &n, age, cached);
            let source_deltas = self.source_mod_deltas(zone, &n, age);
            let law = self.plan.route_pitch;
            if !slot.rack.is_empty() {
                self.retune_rack_cached(i, zone, &n, age, cached, false);
            }
            self.memo.end();
            #[cfg(feature = "trace")]
            if let Some(trace) = &self.trace {
                trace.routes.end();
            }
            let rate_now = self.rate;
            let tempo_now = f64::from(self.tempo);
            if let Some(slot) = self.voices.get_mut(i) {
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
                let gi = zone.group as usize;
                let unit = self.extras.group_speed_unit.get(gi).copied().unwrap_or(0);
                let unit_dirty = self
                    .extras
                    .group_speed_unit_dirty
                    .get(gi)
                    .copied()
                    .unwrap_or(false);
                let no_machine = slot
                    .note
                    .is_some_and(|nr| self.extras.is_no_machine_event(nr.event_id()));
                if !no_machine
                    && (source_deltas.is_some() || unit >= 5 || unit_dirty)
                    && let Some(g) = self.groups.get(gi)
                {
                    let mut deltas = source_deltas.unwrap_or_default();
                    if unit_dirty {
                        deltas.has_grain_speed = true;
                    }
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
                if pitch && let Some((step, bend)) = step_opt {
                    for (b, (st, _)) in slot.bend.iter_mut().zip(bend.lagging) {
                        b[1] = st;
                    }
                    let at: f32 = slot.bend.iter().map(|b| b[0]).sum();
                    let target = voice_gain::bent(law, step, bend.instant + at);
                    if slot.slide.is_some() {
                        slot.voice.set_step(target);
                        let semitones = bend.instant + at;
                        self.set_pitch(i, step, semitones);
                    } else {
                        slot.voice.ramp_step_to(target, 32);
                    }
                }
            }
        }
        self.group_span = cache;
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
