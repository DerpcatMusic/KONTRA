//! The note table and the voice pool: a full one makes room instead of
//! refusing a note (a burst of short notes must never go silent), and notes
//! that went silent leave it.

use crate::ledger::{Note, NoteRef, Origin};
use crate::{Engine, Slot};
use kontra_voice::{FadeCurve, FadeTarget};
use std::{cmp::Reverse, collections::BinaryHeap};

type Priority = (bool, i64, u64);
type Queue = BinaryHeap<Reverse<(Priority, usize)>>;

pub(super) struct Queues {
    live: Queue,
    ending: Queue,
}

impl Queues {
    pub(super) fn new(pool: usize) -> Self {
        Self {
            live: Queue::with_capacity(pool),
            ending: Queue::with_capacity(pool),
        }
    }
}

// Only valid between consecutive starts within a single note. The queues
// own storage, this stack token alone authorizes reuse of their contents.
#[derive(Default)]
pub(super) struct Batch {
    playing: Option<usize>,
    cursor: usize,
    scanned: bool,
    indexed: bool,
    full: bool,
}

fn cut_order(slot: &Slot) -> Priority {
    let peak = slot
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
    (!slot.voice.is_ending(), i64::from(bits), slot.started.0)
}

// Heapify in linear time, reusing the backing allocation. Each slot
// contributes at most once to a queue, even when a fade is cut and reused.
fn rebuild(queue: &mut Queue, entries: impl Iterator<Item = Reverse<(Priority, usize)>>) {
    let mut storage = std::mem::take(queue).into_vec();
    storage.clear();
    for entry in entries {
        storage.push(entry);
    }
    *queue = BinaryHeap::from(storage);
}

#[derive(Clone, Copy, Default)]
pub(super) struct Mark {
    epoch: u32,
    playing: bool,
    children: u32,
}

impl Mark {
    #[inline]
    fn get(marks: &[Self], slot: usize, epoch: u32) -> Option<(bool, u32)> {
        let m = marks.get(slot)?;
        Some(if m.epoch == epoch {
            (m.playing, m.children)
        } else {
            (false, 0)
        })
    }
    #[inline]
    fn get_mut(marks: &mut [Self], slot: usize, epoch: u32) -> Option<&mut Self> {
        let m = marks.get_mut(slot)?;
        if m.epoch != epoch {
            *m = Self {
                epoch,
                playing: false,
                children: 0,
            };
        }
        Some(m)
    }
}

// Rebuild only for live generations. During retirement a child can be
// removed before its parent is visited, so a boolean parent bit won't do.
fn mark_notes(
    notes: &crate::Ledger,
    playing: impl Iterator<Item = NoteRef>,
    marks: &mut [Mark],
    epoch: &mut u32,
) -> u32 {
    *epoch = epoch.wrapping_add(1);
    if *epoch == 0 {
        marks.fill(Mark::default());
        *epoch = 1;
    }
    let ep = *epoch;
    for r in playing {
        if notes.get(r).is_some()
            && let Some(m) = Mark::get_mut(marks, r.slot(), ep)
        {
            m.playing = true;
        }
    }
    for (_, n) in notes.live() {
        if let Origin::Child(r) = n.origin
            && notes.get(r).is_some()
            && let Some(m) = Mark::get_mut(marks, r.slot(), ep)
        {
            m.children += 1;
        }
    }
    ep
}

fn victim(
    notes: &crate::Ledger,
    playing: impl Iterator<Item = NoteRef>,
    marks: &mut [Mark],
    epoch: &mut u32,
) -> Option<NoteRef> {
    let ep = mark_notes(notes, playing, marks, epoch);
    notes
        .live()
        .filter_map(|(r, n)| {
            let (is_playing, children) = Mark::get(marks, r.slot(), ep)?;
            let protected = is_playing || (n.origin == Origin::Host && !n.is_up());
            (children == 0).then_some((r, (protected, !n.released, n.at)))
        })
        .min_by_key(|&(_, priority)| priority)
        .map(|(r, _)| r)
}

impl Engine {
    pub(crate) fn admit(&mut self, mut note: Note) -> Option<NoteRef> {
        let any_held = self.notes.any(|n| !n.is_up() && !n.ignored);
        let next_legato = if any_held {
            self.legato_ordinal.wrapping_add(1)
        } else {
            0
        };
        note.voice_ordinal = self.voice_ordinal;
        note.legato_ordinal = next_legato;
        let inserted = self.notes.insert(note).or_else(|| {
            let live_end = self.live_end.min(self.voices.len());
            let playing = self
                .voices
                .iter()
                .take(live_end)
                .filter(|s| s.voice.is_active() && !s.voice.is_ending())
                .filter_map(|s| s.note);
            let victim = victim(
                &self.notes,
                playing,
                &mut self.admission,
                &mut self.mark_epoch,
            )?;
            let fade = self.fade_frames();
            self.steal_where(fade, |s| s.note == Some(victim));
            if let Some(n) = self.notes.remove(victim) {
                self.ended.push(n.host);
            }
            self.notes.insert(note)
        })?;
        self.voice_ordinal = self.voice_ordinal.wrapping_add(1);
        self.legato_ordinal = next_legato;
        Some(inserted)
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

    pub(super) fn record_start(&mut self, batch: &mut Batch, i: usize) {
        let Some(slot) = self.voices.get(i) else {
            return;
        };
        if slot.voice.is_ending() {
            if batch.full {
                self.slot_queues.ending.push(Reverse((cut_order(slot), i)));
            }
        } else {
            if let Some(count) = &mut batch.playing {
                *count += 1;
            }
            if batch.indexed {
                let key = self.steal_order(&self.plan.steal, slot);
                self.slot_queues.live.push(Reverse((key, i)));
            }
        }
    }

    fn candidates(&self) -> impl Iterator<Item = Reverse<(Priority, usize)>> + '_ {
        self.voices
            .iter()
            .take(self.live_end)
            .enumerate()
            .filter(|(_, s)| s.voice.is_active() && !s.voice.is_ending())
            .map(|(i, s)| Reverse((self.steal_order(&self.plan.steal, s), i)))
    }

    fn next_victim(&mut self, batch: &mut Batch) -> Option<usize> {
        // Keep one-off steals on the scan path. Group steals can retire
        // multiple candidates, so their ordering must always be rebuilt.
        if !batch.scanned || self.plan.steal_whole_groups {
            batch.scanned = true;
            return self.candidates().max().map(|Reverse((_, i))| i);
        }
        if !batch.indexed {
            let mut queue = std::mem::take(&mut self.slot_queues.live);
            rebuild(&mut queue, self.candidates());
            self.slot_queues.live = queue;
            batch.indexed = true;
        }
        self.slot_queues.live.pop().map(|Reverse((_, i))| i)
    }

    pub(super) fn free_slot(&mut self, batch: &mut Batch) -> Option<usize> {
        let limit = self.effective_voice_limit();
        // Below the high-water bound no voice count is needed.
        if self.live_end >= limit {
            let mut playing = batch.playing.unwrap_or_else(|| self.playing_voices());
            while playing >= limit {
                let rule = self.plan.steal;
                let v = self.next_victim(batch)?;
                self.stop_by(v, &rule);
                playing -= 1;
                if self.plan.steal_whole_groups {
                    let group = |s: &Slot| self.plan.zones.get(s.zone).map(|z| z.group);
                    let slot = self.voices.get(v)?;
                    if let Some(note) = slot.note {
                        let of = group(slot);
                        let live_end = self.live_end.min(self.voices.len());
                        for i in 0..live_end {
                            if self.voices.get(i).is_some_and(|s| {
                                s.note == Some(note)
                                    && self.plan.zones.get(s.zone).map(|z| z.group) == of
                                    && !s.voice.is_ending()
                            }) {
                                self.stop_by(i, &rule);
                            }
                        }
                        playing = self.playing_voices();
                    }
                } else if batch.full {
                    self.slot_queues
                        .ending
                        .push(Reverse((cut_order(self.voices.get(v)?), v)));
                }
            }
            batch.playing = Some(playing);
        }
        let free = self
            .voices
            .get(batch.cursor..)?
            .iter()
            .position(|s| !s.voice.is_active());
        let index = if let Some(offset) = free {
            let i = batch.cursor + offset;
            batch.cursor = i + 1;
            i
        } else {
            batch.cursor = self.voices.len();
            self.stats.voices_cut += 1;
            if self.plan.steal_whole_groups || !batch.scanned {
                self.voices
                    .iter()
                    .enumerate()
                    .min_by_key(|(_, s)| cut_order(s))?
                    .0
            } else {
                // The pool is larger than the playing cap. At capacity an
                // ending voice always wins over every still-playing voice.
                if !batch.full {
                    rebuild(
                        &mut self.slot_queues.ending,
                        self.voices
                            .iter()
                            .enumerate()
                            .filter(|(_, s)| s.voice.is_ending())
                            .map(|(i, s)| Reverse((cut_order(s), i))),
                    );
                    batch.full = true;
                }
                let Reverse((_, i)) = self.slot_queues.ending.pop()?;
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
        let live_end = self.live_end.min(self.voices.len());
        for index in 0..live_end {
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
        let live_end = self.live_end.min(self.voices.len());
        for &note in notes {
            // Stopping fades end voices only; physical key state and children stay live until release.
            if let Some(n) = self.notes.get_mut(note)
                && !matches!(n.fade, Some((FadeTarget::End, left, _)) if target != FadeTarget::End || frames >= left)
            {
                n.fade = Some((target, frames, curve));
            }
            for slot in self
                .voices
                .iter_mut()
                .take(live_end)
                .filter(|s| s.note == Some(note))
            {
                slot.voice.fade_along(target, frames, curve);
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
        let sounding = self.voices.iter_mut().take(live_end).filter_map(|s| {
            if !s.voice.is_active() {
                s.note = None;
            }
            s.note
        });
        let ep = mark_notes(
            &self.notes,
            sounding,
            &mut self.admission,
            &mut self.mark_epoch,
        );
        let has_scripts = !self.plan.scripts.is_empty();
        let keep_held = self.release_zones || has_scripts;
        let mut hits = std::mem::take(&mut self.hits);
        hits.clear();
        for (r, _) in self.notes.live() {
            if Mark::get(&self.admission, r.slot(), ep).is_some_and(|(playing, _)| !playing)
                && hits.len() < hits.capacity()
            {
                hits.push(r);
            }
        }
        for &note in &hits {
            let Some((playing, children)) = Mark::get(&self.admission, note.slot(), ep) else {
                continue;
            };
            if playing || children != 0 {
                continue;
            }
            let held = |n: &crate::ledger::Note| !n.is_up() || n.pedal_held || n.sostenuto_held;
            let waiting = self.notes.get(note).is_some_and(|n| match n.origin {
                Origin::Host => keep_held && held(n),
                Origin::Child(p) => {
                    has_scripts && !n.is_up() && !n.ignored && self.notes.get(p).is_some_and(held)
                }
                Origin::Script => false,
            });
            if !waiting
                && !self.has_callback(note)
                && !self.waits_in_line(note)
                && let Some(n) = self.notes.remove(note)
            {
                if let Origin::Child(parent) = n.origin
                    && self.notes.get(parent).is_some()
                    && let Some(m) = Mark::get_mut(&mut self.admission, parent.slot(), ep)
                {
                    m.children = m.children.saturating_sub(1);
                }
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn admission_matches_nested_scan_after_slot_reuse() {
        let mut notes = crate::Ledger::new(4);
        let host = crate::HostNote {
            port: 0,
            channel: 0,
            key: 60,
            id: -1,
            clap: true,
        };
        let mut n = Note::new(host, 1.0, 0.0, crate::SampleTime(0), Default::default());
        n.origin = Origin::Script;
        let stale = notes.insert(n).unwrap();
        notes.remove(stale);
        let a = notes.insert(n).unwrap();
        n.origin = Origin::Child(stale);
        let b = notes.insert(n).unwrap();
        n.origin = Origin::Child(b);
        let c = notes.insert(n).unwrap();
        n.origin = Origin::Host;
        let d = notes.insert(n).unwrap();
        let mut marks = [Mark::default(); 4];
        let mut epoch = 0u32;
        for mask in 0..256 {
            let mut playing = vec![stale];
            for (i, r) in [a, b, c, d].into_iter().enumerate() {
                if mask & (1 << i) != 0 {
                    playing.push(r);
                }
                notes.get_mut(r).unwrap().released = mask & (16 << i) != 0;
            }
            let expected = notes
                .live()
                .filter(|&(r, _)| !notes.parents(r))
                .min_by_key(|&(r, n)| {
                    (
                        playing.contains(&r) || (n.origin == Origin::Host && !n.is_up()),
                        !n.released,
                        n.at,
                    )
                })
                .map(|(r, _)| r);
            assert_eq!(
                victim(&notes, playing.into_iter(), &mut marks, &mut epoch),
                expected
            );
        }
    }

    #[test]
    fn voice_step_ordinals_do_not_advance_on_refused_admission()
    -> Result<(), Box<dyn std::error::Error>> {
        use std::sync::Arc;

        let store = kontra_stream::Store::new(kontra_stream::StoreConfig::DEFAULT)?;
        let mut plan = crate::Plan::new(Vec::new(), 4);
        plan.notes = 0;
        let mut zero_cap = Engine::new(Arc::new(plan), store.client(), 48_000);
        let host = crate::HostNote {
            port: 0,
            channel: 0,
            key: 60,
            id: -1,
            clap: true,
        };
        let note = Note::new(host, 1.0, 0.0, crate::SampleTime(0), Default::default());
        assert!(zero_cap.admit(note).is_none());
        assert_eq!((zero_cap.voice_ordinal, zero_cap.legato_ordinal), (0, 0));

        let mut plan2 = crate::Plan::new(Vec::new(), 4);
        plan2.notes = 2;
        let mut eng = Engine::new(Arc::new(plan2), store.client(), 48_000);
        let r0 = eng.admit(note).expect("first note admitted");
        assert_eq!(eng.notes.get(r0).unwrap().voice_ordinal, 0);
        assert_eq!(eng.notes.get(r0).unwrap().legato_ordinal, 0);
        assert_eq!((eng.voice_ordinal, eng.legato_ordinal), (1, 0));

        let r1 = eng.admit(note).expect("second note admitted");
        assert_eq!(eng.notes.get(r1).unwrap().voice_ordinal, 1);
        assert_eq!(eng.notes.get(r1).unwrap().legato_ordinal, 1);
        assert_eq!((eng.voice_ordinal, eng.legato_ordinal), (2, 1));

        // Mutually-parented live notes make `victim()` return None, refusing admission.
        eng.notes.get_mut(r0).unwrap().origin = Origin::Child(r1);
        eng.notes.get_mut(r1).unwrap().origin = Origin::Child(r0);
        assert!(
            eng.admit(note).is_none(),
            "full non-stealable table must refuse"
        );
        assert_eq!(
            (eng.voice_ordinal, eng.legato_ordinal),
            (2, 1),
            "refused admission must not advance VoiceStep ordinals"
        );

        // Once replacement can succeed, the newly admitted note takes the unconsumed step.
        eng.notes.get_mut(r1).unwrap().origin = Origin::Host;
        let r2 = eng.admit(note).expect("replacement admission succeeds");
        assert_eq!(eng.notes.get(r2).unwrap().voice_ordinal, 2);
        assert_eq!(eng.notes.get(r2).unwrap().legato_ordinal, 2);
        assert_eq!((eng.voice_ordinal, eng.legato_ordinal), (3, 2));
        Ok(())
    }
}
