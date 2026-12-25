//! Voice limits: the instrument's and those shared across groups. A full
//! limit gives up a voice by its steal rule, an exclusive set silences the
//! other voice groups in it, and a choke stops the voice groups it names.
//! Each stops voices its own way: a fade, or their release.

use kontra_ir as ir;

use crate::{Engine, NoteRef, Slot};

impl Engine {
    /// The order `rule` gives up voices in, the least first.
    pub(crate) fn steal_order(&self, rule: &ir::VoiceGroup, s: &Slot) -> (bool, i64, u64) {
        let key = || {
            s.note
                .and_then(|n| self.notes.get(n))
                .map_or(0, |n| i64::from(n.key))
        };
        let level = || {
            let peak = s
                .voice
                .current_gain()
                .as_flattened()
                .iter()
                .fold(0.0f32, |a, &b| a.max(b.abs()));
            i64::from(if peak.is_finite() {
                peak.max(0.0).to_bits()
            } else {
                0
            })
        };
        let order = match rule.steal {
            ir::Steal::Oldest => s.started.0 as i64,
            ir::Steal::Newest => -(s.started.0 as i64),
            ir::Steal::Highest => -key(),
            ir::Steal::Lowest => key(),
            ir::Steal::Quietest => level(),
        };
        (
            !(rule.prefer_released && s.voice.is_released()),
            order,
            s.started.0,
        )
    }

    /// Stops voice `index` as `rule` stops voices: through its release, or a
    /// fade over the rule's time (at least 1 ms). Either way it stops counting.
    pub(crate) fn stop_by(&mut self, index: usize, rule: &ir::VoiceGroup) {
        std::hint::cold_path();
        if !rule.release {
            let fade = (rule.fade_ms.max(1.0) * self.rate as f32 / 1000.0).round() as u32;
            self.steal(index, fade);
            return;
        }
        let now = self.now.0;
        let Some(slot) = self.voices.get_mut(index).filter(|s| s.voice.is_active()) else {
            return;
        };
        let stopped = slot.voice.end_by_release(now);
        #[cfg(feature = "trace")]
        if let (true, Some(trace), Some(slot)) = (stopped, &mut self.trace, self.voices.get(index))
        {
            crate::trace::voice(trace, self.now.0, index, slot, crate::VoiceEvent::Steal);
        }
        self.stats.voices_stolen += u64::from(stopped);
    }

    /// Ends through its release each voice of `notes` (or sharing a
    /// [`ir::Group::release_group`] with `key_mask`) past `pressure_stop`,
    /// suppressing chokes within the 10 ms post-note-on debounce window.
    pub(crate) fn pressure_stops(
        &mut self,
        notes: &[NoteRef],
        key_mask: u128,
        channel: Option<u8>,
        value: u8,
    ) {
        let debounce = u64::from((self.rate / 100).max(1));
        let (now, zones, idx) = (self.now.0, &self.plan.zones, &self.zone_index);
        let has_rg = idx.has_release_groups();
        for s in self.voices.iter_mut().take(self.live_end) {
            let Some(z) = zones
                .get(s.zone)
                .filter(|z| z.pressure_stop.is_some_and(|t| value > t))
            else {
                continue;
            };
            if !s.voice.is_active() || s.voice.is_ending() {
                continue;
            }
            if now.saturating_sub(s.started.0) < debounce {
                continue;
            }
            let note_info = s.note.and_then(|n| self.notes.get(n));
            if let Some(n) = note_info
                && self
                    .behaviour
                    .sd3
                    .within_choke_debounce(n.key, now, self.rate)
            {
                continue;
            }
            let direct = s.note.is_some_and(|n| notes.contains(&n));
            let shared = has_rg
                && z.release_group()
                    .is_some_and(|rg| idx.any_key_in_release_group(rg, key_mask))
                && channel.is_none_or(|ch| note_info.is_none_or(|n| n.host.port_channel() == ch));
            if direct || shared {
                s.voice.end_by_release(now);
            }
        }
    }

    /// Ends active voices whose [`ir::Group::release_group`] includes `pattern.key`.
    pub(crate) fn release_group_note_off(&mut self, pattern: crate::HostPattern) {
        let Ok(key) = u8::try_from(pattern.key) else {
            return;
        };
        if !self.zone_index.has_release_groups() || key >= 128 {
            return;
        }
        let scope = crate::HostPattern {
            key: -1,
            id: -1,
            ..pattern
        };
        let (now, nl, fade) = (self.now.0, self.note_length, self.note_length_fade_frames());
        for i in 0..self.live_end.min(self.voices.len()) {
            let Some(s) = self.voices.get(i) else {
                continue;
            };
            if !s.voice.is_active() || s.voice.is_ending() || (!nl && s.voice.is_released()) {
                continue;
            }
            let matched = self.plan.zones.get(s.zone).is_some_and(|z| {
                (!z.one_shot || nl)
                    && z.release_group()
                        .is_some_and(|rg| self.zone_index.key_in_release_group(rg, key))
            });
            let held = s.note.and_then(|n| self.notes.get(n)).is_some_and(|n| {
                !scope.matches(n.host)
                    || self.pedal.get(usize::from(n.host.port_channel())) == Some(&true)
                    || n.sostenuto_held
            });
            if matched
                && !held
                && let Some(slot) = self.voices.get_mut(i)
            {
                if nl {
                    slot.voice.fade(kontra_voice::FadeTarget::End, fade);
                } else {
                    slot.voice.end_by_release(now);
                }
            }
        }
    }

    /// The voice group a playing voice belongs to.
    #[inline]
    fn voice_group_of(&self, s: &Slot) -> Option<u32> {
        (s.voice.is_active() && !s.voice.is_ending())
            .then(|| self.zone_voice_group(self.plan.zones.get(s.zone)?))
            .flatten()
    }

    /// Stops, each by its own voice group's rule, the voices that a new
    /// voice of voice group `vg` chokes (`off_by`), except the note's own.
    pub(crate) fn choke_by(&mut self, vg: u32, note: NoteRef) {
        for i in 0..self.live_end.min(self.voices.len()) {
            let Some(s) = self.voices.get(i) else {
                continue;
            };
            if !s.voice.is_active() || s.voice.is_ending() || s.note == Some(note) {
                continue;
            }
            let Some(zone) = self.plan.zones.get(s.zone) else {
                continue;
            };
            let rules = self.plan.groups.get(zone.group as usize).map(|g| &g.zones);
            if !rules.is_some_and(|r| r.off_by.contains(&vg)) {
                continue;
            }
            let rule = self
                .zone_voice_group(zone)
                .and_then(|g| self.voice_groups.get(g as usize).copied())
                .unwrap_or(self.plan.steal);
            self.stop_by(i, &rule);
        }
    }

    /// Makes room for one more voice of `note` in voice group `vg`, before
    /// it starts.
    pub(crate) fn limit_voice_group(&mut self, vg: u32, note: NoteRef) {
        let live_end = self.live_end.min(self.voices.len());
        if live_end == 0 {
            return;
        }
        let Some(&group) = self.voice_groups.get(vg as usize) else {
            return;
        };
        if let Some(set) = group.exclusive {
            for i in 0..live_end {
                let other = (self.voices.get(i))
                    .filter(|s| s.note != Some(note))
                    .and_then(|s| self.voice_group_of(s))
                    .filter(|&o| o != vg)
                    .and_then(|o| self.voice_groups.get(o as usize));
                if other.is_some_and(|o| o.exclusive == Some(set)) {
                    self.stop_by(i, &group);
                }
            }
        }
        if let Some(limit) = group.per_key.filter(|&l| l > 0) {
            self.limit_key(vg, &group, note, limit);
        }
        if group.voices == 0 {
            return;
        }
        // Notes other than this one (its earlier zones are not rivals), or voices.
        let playing = if group.per_note {
            self.note_stamp = self.note_stamp.wrapping_add(1);
            if self.note_stamp == 0 {
                std::hint::cold_path();
                self.note_seen.fill(0);
                self.note_stamp = 1;
            }
            let mut notes = 0;
            for i in 0..live_end {
                let Some(n) = (self.voices.get(i))
                    .filter(|s| self.voice_group_of(s) == Some(vg))
                    .and_then(|s| s.note.filter(|&n| n != note))
                else {
                    continue;
                };
                if let Some(seen) = self.note_seen.get_mut(n.slot())
                    && *seen != self.note_stamp
                {
                    *seen = self.note_stamp;
                    notes += 1;
                }
            }
            notes
        } else {
            self.voices
                .get(..live_end)
                .unwrap_or_default()
                .iter()
                .filter(|s| self.voice_group_of(s) == Some(vg))
                .count()
        };
        if playing < usize::from(group.voices) {
            return;
        }
        std::hint::cold_path();
        // Down to one under the limit: a limit lowered while notes were
        // held (a script switching Poly to mono) gives up all the excess.
        for _ in usize::from(group.voices)..=playing {
            let victim = self
                .voices
                .get(..live_end)
                .unwrap_or_default()
                .iter()
                .enumerate()
                .filter(|(_, s)| self.voice_group_of(s) == Some(vg))
                .filter(|(_, s)| !group.per_note || s.note != Some(note))
                .min_by_key(|(_, s)| self.steal_order(&group, s))
                .map(|(i, s)| (i, s.note));
            let Some((index, owner)) = victim else {
                break;
            };
            // A counted note goes whole: every voice of it in the group.
            if group.per_note {
                for i in 0..live_end {
                    let whole = (self.voices.get(i))
                        .is_some_and(|s| s.note == owner && self.voice_group_of(s) == Some(vg));
                    if i == index || whole {
                        self.stop_by(i, &group);
                    }
                }
            } else {
                self.stop_by(index, &group);
            }
        }
    }

    /// Keeps `note`'s key under `limit` voices in `vg`, counting other notes'
    /// voices: past it the oldest stop, or with `quieter_only` those no
    /// louder than `note`, quietest first.
    fn limit_key(&mut self, vg: u32, group: &ir::VoiceGroup, note: NoteRef, limit: u16) {
        let live_end = self.live_end.min(self.voices.len());
        if live_end == 0 {
            return;
        }
        let Some((key, velocity)) = self.notes.get(note).map(|n| (n.key, n.velocity)) else {
            return;
        };
        let rival = |e: &Self, s: &Slot| {
            s.voice.is_active()
                && !s.voice.is_ending()
                && s.note
                    .filter(|&n| n != note)
                    .and_then(|n| e.notes.get(n))
                    .is_some_and(|n| n.key == key)
                && e.voice_group_of(s) == Some(vg)
        };
        let mut playing = self
            .voices
            .get(..live_end)
            .unwrap_or_default()
            .iter()
            .filter(|s| rival(self, s))
            .count();
        if playing < usize::from(limit) {
            return;
        }
        std::hint::cold_path();
        while playing >= usize::from(limit) {
            let victim = self
                .voices
                .get(..live_end)
                .unwrap_or_default()
                .iter()
                .enumerate()
                .filter(|(_, s)| rival(self, s))
                .filter_map(|(i, s)| {
                    let v = s.note.and_then(|n| self.notes.get(n))?.velocity;
                    let held = !(group.prefer_released && s.voice.is_released());
                    let order = if group.quieter_only {
                        (v <= velocity).then_some((held, v, s.started.0))?
                    } else {
                        (held, 0.0, s.started.0)
                    };
                    Some((i, order))
                })
                .min_by(|a, b| {
                    a.1.0
                        .cmp(&b.1.0)
                        .then_with(|| a.1.1.total_cmp(&b.1.1))
                        .then(a.1.2.cmp(&b.1.2))
                })
                .map(|(i, _)| i);
            let Some(index) = victim else {
                return;
            };
            self.stop_by(index, group);
            playing -= 1;
        }
    }

    /// Immediately grabs/chokes a newly triggered note (and fires its aftertouch
    /// relays) if poly or channel aftertouch is already held past threshold.
    pub(crate) fn check_held_pressure_grab(&mut self, note: NoteRef, channel: u8, key: u8) {
        let poly_p = self.poly_at.get(usize::from(key)).copied().unwrap_or(0);
        let chan_p = (self.behaviour.pressure(channel) * 127.0).round() as u8;
        let held_p = poly_p.max(chan_p);
        if held_p == 0 {
            return;
        }
        let now = self.now.0;
        let zones = &self.plan.zones;
        let mut stopped = false;
        for s in self.voices.iter_mut().take(self.live_end) {
            if s.note == Some(note)
                && s.voice.is_active()
                && !s.voice.is_ending()
                && zones
                    .get(s.zone)
                    .is_some_and(|z| z.pressure_stop.is_some_and(|t| held_p > t))
            {
                s.voice.end_by_release(now);
                stopped = true;
            }
        }
        if stopped
            || self.plan.relays.iter().any(|r| {
                r.source_key == key
                    && matches!(r.on, ir::RelayOn::Aftertouch { threshold } if held_p > threshold)
            })
        {
            self.relay(
                channel,
                key,
                |on| matches!(on, ir::RelayOn::Aftertouch { threshold } if held_p > threshold),
            );
        }
    }

    /// Crossfade-transmutes ringing hi-hat voices whose `Atom::Cc(hat_cc, range)`
    /// no longer covers `shaped_cc`, optionally spawning a phase-matched closed hit.
    pub(crate) fn apply_hat_transmute(&mut self, channel: u8, shaped_cc: u8, delta_closed: f32) {
        let hat = self.behaviour.sd3.hat;
        let xfade_frames = ((hat.transmute_crossfade_ms * self.rate as f32 / 1000.0)
            .round()
            .max(8.0)) as u32;
        let live_end = self.live_end.min(self.voices.len());
        let mut spawn_targets: [Option<(u8, u64, f64)>; 4] = [None; 4];
        let mut spawn_len = 0usize;
        let mut transmuted = 0u64;

        for s in self.voices.iter_mut().take(live_end) {
            if !s.voice.is_active() || s.voice.is_ending() {
                continue;
            }
            let Some(note_ref) = s.note else {
                continue;
            };
            let Some(n) = self.notes.get(note_ref) else {
                continue;
            };
            if n.host.port_channel() != channel {
                continue;
            }
            let Some(z) = self.plan.zones.get(s.zone) else {
                continue;
            };
            let exits_cc = z.start.iter().any(|(_, atom)| {
                matches!(atom, crate::Atom::Cc(cc, range) if *cc == hat.cc && !range.contains(&shaped_cc))
            });
            if !exits_cc {
                continue;
            }
            s.voice.fade(kontra_voice::FadeTarget::End, xfade_frames);
            transmuted += 1;
            if hat.transmute_match_phase && delta_closed >= 0.12 && spawn_len < spawn_targets.len()
            {
                let elapsed_frames = self.now.0.saturating_sub(s.started.0);
                let elapsed_us = elapsed_frames * 1_000_000 / u64::from(self.rate.max(1));
                let loss =
                    f64::from(ir::common::DB_GAIN.eval_unclamped(-hat.transmute_loss_db.max(0.0)));
                let vel = (n.velocity * loss).clamp(0.05, 1.0);
                let already = spawn_targets
                    .iter()
                    .take(spawn_len)
                    .flatten()
                    .any(|&(k, _, _)| k == n.key);
                if !already && let Some(target_slot) = spawn_targets.get_mut(spawn_len) {
                    *target_slot = Some((n.key, elapsed_us, vel));
                    spawn_len += 1;
                }
            }
        }
        self.behaviour.sd3.transmute_count += transmuted;
        if spawn_len == 0 || self.in_relay {
            return;
        }
        self.in_relay = true;
        let (port, ch) = (channel / 16, channel % 16);
        for &(key, elapsed_us, vel) in spawn_targets.iter().take(spawn_len).flatten() {
            let host = crate::HostNote {
                port,
                channel: ch,
                key,
                id: Self::RELAY_NOTE_ID,
                clap: false,
            };
            let mut note_data =
                crate::Note::new(host, vel, 0.0, self.now, self.behaviour.draw(key));
            note_data.offset = u32::try_from(elapsed_us).unwrap_or(u32::MAX);
            note_data.fade = Some((
                kontra_voice::FadeTarget::In,
                xfade_frames,
                kontra_voice::FadeCurve::Linear,
            ));
            if let Some(nr) = self.admit(note_data) {
                self.masks.reset(nr.slot());
                self.hear(nr, key);
                self.pass_note(nr);
                self.start_pending();
            }
            self.note_off(
                crate::HostPattern {
                    port: port.into(),
                    channel: ch.into(),
                    key: key.into(),
                    id: Self::RELAY_NOTE_ID,
                    clap: false,
                },
                None,
            );
        }
        self.in_relay = false;
    }

    /// Triggers a single hi-hat pedal chick or splash hit on `channel` for `key`.
    pub(crate) fn trigger_pedal_hit(&mut self, channel: u8, key: u8, velocity: u8) {
        if self.in_relay {
            return;
        }
        self.in_relay = true;
        let (port, ch, id) = (channel / 16, channel % 16, Self::RELAY_NOTE_ID);
        self.note_on(
            crate::HostNote {
                port,
                channel: ch,
                key,
                id,
                clap: false,
            },
            f64::from(velocity.clamp(1, 127)) / 127.0,
            0.0,
        );
        self.note_off(
            crate::HostPattern {
                port: port.into(),
                channel: ch.into(),
                key: key.into(),
                id,
                clap: false,
            },
            None,
        );
        self.in_relay = false;
    }
}
