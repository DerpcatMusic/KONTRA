//! The note table and the voice pool: a full one makes room instead of
//! refusing a note (a burst of short notes must never go silent), and notes
//! that went silent leave it.

use crate::ledger::{Note, NoteRef, Origin};
use crate::{Engine, Slot};
use kontra_voice::{FadeCurve, FadeTarget};

impl Engine {
    pub(crate) fn admit(&mut self, note: Note) -> Option<NoteRef> {
        if let Some(r) = self.notes.insert(note) {
            return Some(r);
        }
        let victim = self
            .notes
            .live()
            .filter(|&(r, _)| !self.notes.parents(r))
            .min_by_key(|&(r, n)| {
                let sounding = self
                    .voices
                    .iter()
                    .any(|s| s.note == Some(r) && s.voice.is_active() && !s.voice.is_ending());
                (
                    sounding || (n.origin == Origin::Host && !n.is_up()),
                    !n.released,
                    n.at,
                )
            })
            .map(|(r, _)| r)?;
        let fade = self.fade_frames();
        self.steal_where(fade, |s| s.note == Some(victim));
        if let Some(n) = self.notes.remove(victim) {
            self.ended.push(n.host);
        }
        self.notes.insert(note)
    }

    #[must_use]
    pub(crate) fn effective_voice_limit(&self) -> usize {
        self.voice_limit_set
            .iter()
            .zip(&self.voice_limits)
            .filter(|&(&a, _)| a)
            .fold(self.plan.voices, |cap, (_, &l)| cap.min(l.max(1) as usize))
            .max(1)
    }

    pub(crate) fn free_slot(&mut self) -> Option<usize> {
        let limit = self.effective_voice_limit();
        while self.playing_voices() >= limit {
            let rule = self.plan.steal;
            let group = |e: &Self, s: &Slot| e.plan.zones.get(s.zone).map(|z| z.group);
            let Some((v, note, of)) = self
                .voices
                .iter()
                .enumerate()
                .filter(|(_, s)| s.voice.is_active() && !s.voice.is_ending())
                .min_by_key(|(_, s)| self.steal_order(&rule, s))
                .map(|(i, s)| (i, s.note, group(self, s)))
            else {
                break;
            };
            self.stop_by(v, &rule);
            if self.plan.steal_whole_groups && note.is_some() {
                for i in 0..self.voices.len() {
                    if self.voices.get(i).is_some_and(|s| {
                        s.note == note && group(self, s) == of && !s.voice.is_ending()
                    }) {
                        self.stop_by(i, &rule);
                    }
                }
            }
        }
        let index = match self.voices.iter().position(|s| !s.voice.is_active()) {
            Some(i) => i,
            None => {
                let (i, _) = self.voices.iter().enumerate().min_by_key(|(_, s)| {
                    let peak = s
                        .voice
                        .current_gain()
                        .as_flattened()
                        .iter()
                        .fold(0.0f32, |a, &b| a.max(b.abs()));
                    let bits = if peak.is_finite() {
                        peak.max(0.0).to_bits()
                    } else {
                        0
                    };
                    (!s.voice.is_ending(), bits, s.started)
                })?;
                self.stats.voices_cut += 1;
                i
            }
        };
        let slot = self.voices.get_mut(index)?;
        #[cfg(feature = "trace")]
        if slot.voice.is_active()
            && let Some(trace) = &mut self.trace
        {
            crate::trace::voice(trace, self.now.0, index, slot, crate::VoiceEvent::Cut);
        }
        slot.voice.kill();
        Some(index)
    }

    pub(crate) fn fade_voice(&mut self, index: usize, fade: u32) -> bool {
        self.voices
            .get_mut(index)
            .filter(|s| s.voice.is_active())
            .is_some_and(|s| {
                s.voice
                    .fade_along(FadeTarget::End, fade, FadeCurve::HalfCosine)
            })
    }

    fn each_voice(&mut self, pick: impl Fn(&Slot) -> bool, mut act: impl FnMut(&mut Self, usize)) {
        for index in 0..self.voices.len() {
            if self.voices.get(index).is_some_and(&pick) {
                act(self, index);
            }
        }
    }

    pub(crate) fn fade_where(&mut self, fade: u32, pick: impl Fn(&Slot) -> bool) {
        self.each_voice(pick, |engine, index| _ = engine.fade_voice(index, fade));
    }

    pub(crate) fn fade_notes(
        &mut self,
        notes: &[NoteRef],
        frames: u32,
        target: FadeTarget,
        curve: FadeCurve,
    ) {
        for &note in notes {
            let mut ends = false;
            if let Some(n) = self.notes.get_mut(note) {
                let ending = matches!(n.fade, Some((FadeTarget::End, ..)));
                n.released |= target == FadeTarget::End && n.started;
                if !matches!(n.fade, Some((FadeTarget::End, left, _)) if target != FadeTarget::End || frames >= left)
                {
                    n.fade = Some((target, frames, curve));
                }
                ends = target == FadeTarget::End && !ending;
            }
            for slot in self.voices.iter_mut().filter(|s| s.note == Some(note)) {
                slot.voice.fade_along(target, frames, curve);
            }
            if ends {
                self.end_children(note);
            }
        }
    }

    pub(crate) fn steal_where(&mut self, fade: u32, pick: impl Fn(&Slot) -> bool) {
        self.each_voice(pick, |engine, index| engine.steal(index, fade));
    }

    pub(crate) fn steal(&mut self, index: usize, fade: u32) {
        let stolen = self.fade_voice(index, fade);
        #[cfg(feature = "trace")]
        if let (true, Some(trace), Some(slot)) = (stolen, &mut self.trace, self.voices.get(index)) {
            crate::trace::voice(trace, self.now.0, index, slot, crate::VoiceEvent::Steal);
        }
        self.stats.voices_stolen += u64::from(stolen);
    }

    pub(crate) fn end_silent_notes(&mut self) {
        let live_end = self.live_end.min(self.voices.len());
        if live_end == 0 && self.notes.live().next().is_none() {
            return;
        }
        // Single O(live_end) pass marking live sounding notes in a stack bitset (0 alloc).
        let (mut bits, mut has_high) = ([0u64; 16], false);
        if let Some(live) = self.voices.get_mut(..live_end) {
            for s in live {
                if !s.voice.is_active() {
                    s.note = None;
                } else if let Some(n) = s.note
                    && self.notes.get(n).is_some()
                {
                    let idx = n.slot();
                    if let Some(w) = bits.get_mut(idx >> 6) {
                        *w |= 1u64 << (idx & 63);
                    } else {
                        has_high = true;
                    }
                }
            }
        }
        let release_triggers = self.release_zones
            || self
                .plan
                .scripts
                .iter()
                .any(|s| s.callbacks.release.is_some());
        let mut hits = std::mem::take(&mut self.hits);
        self.notes.select(&mut hits, |_| true);
        for &note in &hits {
            let idx = note.slot();
            let sounding = match bits.get(idx >> 6) {
                Some(&w) => (w & (1u64 << (idx & 63))) != 0,
                None => {
                    has_high
                        && self
                            .voices
                            .get(..live_end)
                            .unwrap_or_default()
                            .iter()
                            .any(|s| s.note == Some(note) && s.voice.is_active())
                }
            };
            let waiting = release_triggers
                && self.notes.get(note).is_some_and(|n| {
                    n.origin == Origin::Host && (!n.is_up() || n.pedal_held || n.sostenuto_held)
                });
            if !sounding
                && !waiting
                && !self.notes.parents(note)
                && !self.has_callback(note)
                && !self.waits_in_line(note)
                && let Some(n) = self.notes.remove(note)
            {
                self.ended.push(n.host);
            }
        }
        self.hits = hits;
    }

    /// Whether a script callback started for `note` is still running.
    fn has_callback(&self, note: NoteRef) -> bool {
        let id = note.event_id() as u32;
        self.vms
            .iter()
            .flatten()
            .any(|vm| vm.is_running(|context| context as u32 == id))
    }
}
