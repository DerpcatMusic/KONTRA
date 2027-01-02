//! The note ledger: one table of sounding notes, addressed by generational handles.
//! A note owns its voices; every operation on voices goes through their note.

use kontra_events::{HostNote, HostPattern};
use kontra_time::SampleTime;

use kontra_behaviour::RrDraw;

/// A note handle. Stale handles (the note ended) match nothing.
/// Generations a slot cycles through: 13 bits, so a note's event ID (the
/// generation above bit 16) never sets the sign or `event::BY_MARKS`.
const GENERATIONS: u32 = 0x1FFF;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NoteRef {
    index: u32,
    generation: u32,
}

impl NoteRef {
    /// The note's slot in the ledger, for tables kept beside it.
    pub fn slot(self) -> usize {
        self.index as usize
    }

    /// The script-visible event id: positive, unique among live notes, and
    /// stale once the note ends. Ledgers hold at most 65536 notes.
    pub fn event_id(self) -> i32 {
        (((self.generation & GENERATIONS) << 16) | (self.index & 0xFFFF)) as i32
    }

    /// The handle an event id names; `None` for a non-note id.
    pub fn from_event_id(id: i32) -> Option<Self> {
        let id = u32::try_from(id).ok().filter(|&id| id >> 16 != 0)?;
        Some(Self {
            index: id & 0xFFFF,
            generation: id >> 16,
        })
    }
}

/// Where a note came from and how it ends.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Origin {
    /// A host note: released by its note-off.
    Host,
    /// A script note released with its parent (`play_note` duration -1).
    Child(NoteRef),
    /// A script note released only by the script or its own duration.
    Script,
}

/// What a note's release sounds: its release-trigger zones once released, or,
/// for a note a release callback plays (that release's own sound), with its
/// start when it plays the whole sample and never when it is timed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Releases {
    OnRelease,
    AtStart,
    Never,
}

#[derive(Clone, Copy, Debug)]
pub struct Note {
    pub host: HostNote,
    pub origin: Origin,
    /// The key that sounds (a script may move it before the note starts).
    pub key: u8,
    /// 0..=1.
    pub velocity: f64,
    /// Note-off release velocity, 0..=1 (defaults to 0.5 until a note-off with
    /// velocity arrives).
    pub release_velocity: f32,
    /// MIDI velocity 1..=127, what zones and crossfades select on.
    pub velocity_byte: u8,
    pub at: SampleTime,
    /// The round-robin draw of the attack; release triggers reuse it.
    pub draw: RrDraw,
    /// Initial tuning from the host, semitones.
    pub tune: f64,
    pub expression_tune: f64,
    pub expression_gain: f32,
    pub expression_pan: f32,
    /// Its own pressure, brightness, vibrato, and expression (0..=1) once the
    /// host sent them: they stand for channel pressure, CC 74, CC 1, and CC 11.
    pub expression_pressure: Option<f32>,
    pub expression_brightness: Option<f32>,
    pub expression_vibrato: Option<f32>,
    pub expression_expression: Option<f32>,
    /// MIDI 2.0 per-note controllers: `(key, value)` where `key = ((registered as u16) << 8) | index`.
    /// Fixed-size inline table so updates never allocate on the audio thread.
    pub per_note_cc: [Option<(u16, f32)>; 8],
    /// Key released while the sustain pedal was down.
    pub pedal_held: bool,
    /// Held by the sostenuto pedal (CC 66) pressed while this note was held.
    pub sostenuto_held: bool,
    /// Key released (directly or by the pedal coming up).
    pub released: bool,
    /// Key up, but a release callback ignored it: the voices play on.
    pub key_up: bool,
    /// Voices started (or the note was ignored): later script changes move
    /// sounding voices instead of choosing zones.
    pub started: bool,
    /// Predecessor captured on arrival, until the initial starts are done.
    /// The inner None means no note had been heard yet.
    pub heard_before: Option<Option<u8>>,
    /// A script ignored the event: it starts no voices.
    pub ignored: bool,
    /// What its release sounds.
    pub releases: Releases,
    /// Its player ended it with `note_off` from its own `on release`: only
    /// the slots after hear it.
    pub noted_off: bool,
    /// The last fade a script asked of it (target, frames): its attack
    /// voices yet to start begin with it.
    pub fade: Option<(kontra_voice::FadeTarget, u32, kontra_voice::FadeCurve)>,
    /// Script tuning, millicents.
    pub script_tune: i32,
    /// Script volume, millidecibels.
    pub script_volume: i32,
    /// Script pan, per mille.
    pub script_pan: i32,
    /// Per-slot script contributions so `change_vol/tune/pan` mode 2 replaces
    /// only the calling slot's offset while preserving earlier slots' offsets.
    pub slot_tune: [i32; 5],
    pub slot_volume: [i32; 5],
    pub slot_pan: [i32; 5],
    /// Sample start offset a script asked for, microseconds.
    pub offset: u32,
    /// `EVENT_PAR_0..3`, free for the script.
    pub custom: [i32; 16],
    /// The zone slot the note starts; -1 for any.
    pub zone_slot: i32,
    /// "From script" modulator values, `(index, value)`, ±1 000 000.
    // ponytail: four indices per note; a ring when a library sends more.
    pub mod_values: [Option<(u16, Ramp)>; 4],
    /// Fast O(1) flag set once any per-note script modulator value is written.
    pub has_mod_values: bool,
    /// The first script slot that sees the note: 0 for a host note, one past
    /// the slot that played it.
    pub first: u8,
    /// Script slots whose note callback has let it through.
    pub pass: u8,
    /// Event marks (`set_event_mark`), one bit each.
    pub marks: u32,
    /// The plan bus a script redirected the note to (`redirect_output`).
    pub redirect: Option<u8>,
    /// Redirect output type (`$OUTPUT_TYPE_*`, 0 = default) for `$EVENT_PAR_OUTPUT_TYPE`.
    pub output_type: u8,
    /// Redirect output channel/bus/aux index for `$EVENT_PAR_OUTPUT_INDEX`.
    pub output_index: i32,
    /// Generation counter for scheduled note-off/duration releases so `note_off`
    /// cancels any earlier `play_note` duration timer or delayed `note_off`.
    pub end_epoch: u32,
    /// Seconds the key had been held when the note's zones last started:
    /// the release-trigger counter's input.
    pub held: f32,
    /// Monotonic per-note voice ordinal assigned on admission.
    pub voice_ordinal: u32,
    /// Per-phrase voice ordinal (resets when no note is currently held).
    pub legato_ordinal: u32,
}

impl Note {
    pub fn new(host: HostNote, velocity: f64, tune: f64, at: SampleTime, draw: RrDraw) -> Self {
        let velocity = velocity.clamp(0.0, 1.0);
        Self {
            host,
            origin: Origin::Host,
            key: host.key,
            velocity,
            release_velocity: 0.5,
            velocity_byte: (velocity * 127.0).round().max(1.0) as u8,
            at,
            draw,
            tune,
            expression_tune: 0.0,
            expression_gain: 1.0,
            expression_pan: 0.0,
            expression_pressure: None,
            expression_brightness: None,
            expression_vibrato: None,
            expression_expression: None,
            per_note_cc: [None; 8],
            pedal_held: false,
            sostenuto_held: false,
            released: false,
            key_up: false,
            started: false,
            heard_before: None,
            ignored: false,
            releases: Releases::OnRelease,
            noted_off: false,
            fade: None,
            script_tune: 0,
            script_volume: 0,
            script_pan: 0,
            slot_tune: [0; 5],
            slot_volume: [0; 5],
            slot_pan: [0; 5],
            offset: 0,
            custom: [0; 16],
            zone_slot: -1,
            mod_values: [None; 4],
            has_mod_values: false,
            first: 0,
            pass: 0,
            marks: 0,
            redirect: None,
            output_type: 0,
            output_index: 0,
            end_epoch: 0,
            held: 0.0,
            voice_ordinal: 0,
            legato_ordinal: 0,
        }
    }

    /// A script's note another ignored, kept only to hear its release: no
    /// key is down for it.
    pub fn only_awaits_release(&self) -> bool {
        self.ignored && self.origin != Origin::Host
    }

    /// The key went up, whether or not its release was ignored.
    pub fn is_up(&self) -> bool {
        self.released || self.key_up
    }

    /// The value sent this note for "from script" modulator `index`, at `now`.
    pub fn mod_value(&self, index: u16, now: SampleTime) -> Option<i32> {
        ramp_at(&self.mod_values, index, now)
    }

    /// Moves `index` to `value` over `frames` from `now`, starting where it
    /// is (`from` when this note was never sent it).
    pub fn set_mod_value(
        &mut self,
        index: u16,
        value: i32,
        now: SampleTime,
        frames: u64,
        from: i32,
    ) {
        self.has_mod_values = true;
        set_ramp(&mut self.mod_values, index, value, now, frames, from);
    }

    /// Sets a MIDI 2.0 per-note controller value (`0..=1`) for this note.
    pub fn set_per_note_cc(&mut self, registered: bool, index: u8, value: f32) {
        let key = (u16::from(registered) << 8) | u16::from(index);
        let clamped = value.clamp(0.0, 1.0);
        for slot in &mut self.per_note_cc {
            if let Some((k, v)) = slot
                && *k == key
            {
                *v = clamped;
                return;
            }
        }
        if let Some(empty) = self.per_note_cc.iter_mut().find(|s| s.is_none()) {
            *empty = Some((key, clamped));
        }
    }

    /// Reads a MIDI 2.0 per-note controller value (`0..=1`) if one arrived for this note.
    #[must_use]
    pub fn per_note_cc(&self, registered: bool, index: u8) -> Option<f32> {
        let key = (u16::from(registered) << 8) | u16::from(index);
        self.per_note_cc
            .iter()
            .flatten()
            .find_map(|&(k, v)| (k == key).then_some(v))
    }
}

/// A script modulation value moving linearly from `from` to `to` over
/// `frames` from `start`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Ramp {
    from: i32,
    to: i32,
    start: u64,
    frames: u64,
}

impl Ramp {
    fn at(self, now: SampleTime) -> i32 {
        let done = now.0.saturating_sub(self.start);
        if done >= self.frames {
            return self.to;
        }
        let t = done as f64 / self.frames as f64;
        (f64::from(self.from) + (f64::from(self.to) - f64::from(self.from)) * t) as i32
    }
}

/// One resting ramp for each "from script" index the plan's routes read, so
/// every index a route reads keeps its value however many a script sends,
/// and [`SPARE_RAMPS`] free ones that keep values only scripts read back.
pub fn script_ramps(plan: &kontra_plan::Plan) -> Box<[Option<(u16, Ramp)>]> {
    use kontra_ir::Source;
    let blends = plan.buses.iter().flat_map(|b| &b.blends);
    let inputs = blends
        .flat_map(|b| &b.terms)
        .flat_map(|t| std::iter::once(&t.input).chain(t.factors.iter().map(|f| &f.input)))
        .map(|t| t.source)
        .chain(
            plan.groups
                .iter()
                .flat_map(|g| &g.shapers)
                .map(|t| t.source),
        );
    let routes = (plan.groups.iter().flat_map(|g| &g.mods).map(|m| &m.route))
        .chain(plan.buses.iter().flat_map(|b| &b.mods));
    let mut indices: Vec<u16> = (routes.filter_map(kontra_ir::ModRoute::driver))
        .chain(inputs)
        .filter_map(Source::script_channel)
        .collect();
    indices.sort_unstable();
    indices.dedup();
    let rest = Ramp {
        from: 0,
        to: 0,
        start: 0,
        frames: 0,
    };
    let spare = std::iter::repeat_n(None, SPARE_RAMPS);
    indices
        .into_iter()
        .map(|i| Some((i, rest)))
        .chain(spare)
        .collect()
}

/// Indices no route reads that keep their all-events value for scripts.
// ponytail: eight; the ninth such index is dropped.
const SPARE_RAMPS: usize = 8;

/// The value of `index` among `ramps` at `now`.
pub fn ramp_at(ramps: &[Option<(u16, Ramp)>], index: u16, now: SampleTime) -> Option<i32> {
    ramps
        .iter()
        .flatten()
        .find(|(i, _)| *i == index)
        .map(|&(_, r)| r.at(now))
}

/// Starts `index` towards `to` over `frames` from where it is at `now`
/// (`from` when absent), in a free slot or the one it holds.
pub fn set_ramp(
    ramps: &mut [Option<(u16, Ramp)>],
    index: u16,
    to: i32,
    now: SampleTime,
    frames: u64,
    from: i32,
) {
    let from = ramp_at(ramps, index, now).unwrap_or(from);
    if let Some(slot) = ramps.iter_mut().find(|m| m.is_none_or(|(i, _)| i == index)) {
        *slot = Some((
            index,
            Ramp {
                from,
                // The caller clamps `$EVENT_PAR_MOD_VALUE_ID`; `_EX_ID` is
                // "unbounded" (script manual, set_event_par_arr()).
                to,
                start: now.0,
                frames,
            },
        ));
    }
}

struct Entry {
    generation: u32,
    note: Option<Note>,
}

/// Fixed capacity. Queries fill a caller's list up to its capacity and never allocate.
pub struct Ledger {
    entries: Vec<Entry>,
    // One bit per occupied slot. Traversal must preserve slot order, as
    // event IDs, child releases and equal-time ties depend on it.
    occupied: Box<[u64]>,
    /// Bumped by every call that may change a note: a cache of a query
    /// over the notes is good while it is the same.
    version: u64,
}

/// The most notes a ledger holds: an event id keeps 16 bits of the slot.
pub const MAX_NOTES: usize = 1 << 16;
/// How far up a chain of scripts' notes a walk goes.
const MAX_DEPTH: usize = 32;

impl Ledger {
    /// Room for `capacity` notes, at most [`MAX_NOTES`] (more would share
    /// event ids). Not real-time.
    pub fn new(capacity: usize) -> Self {
        Self {
            occupied: vec![0; capacity.min(MAX_NOTES).div_ceil(64)].into_boxed_slice(),
            version: 0,
            entries: (0..capacity.min(MAX_NOTES))
                .map(|_| Entry {
                    generation: 0,
                    note: None,
                })
                .collect(),
        }
    }

    /// Changes whenever a note may have changed.
    #[must_use]
    pub fn version(&self) -> u64 {
        self.version
    }

    /// How many notes it holds at most.
    pub fn capacity(&self) -> usize {
        self.entries.len()
    }

    /// Stores `note` in a free slot; `None` when every slot is taken.
    pub fn insert(&mut self, note: Note) -> Option<NoteRef> {
        self.version += 1;
        let (word, mask) = self
            .occupied
            .iter_mut()
            .enumerate()
            .find(|(_, w)| **w != u64::MAX)?;
        let bit = mask.trailing_ones();
        let index = word * 64 + bit as usize;
        let entry = self.entries.get_mut(index)?;
        *mask |= 1 << bit;
        // event_id carries 13 bits and 0 is invalid: stay in 1..=GENERATIONS.
        entry.generation = entry.generation % GENERATIONS + 1;
        entry.note = Some(note);
        Some(NoteRef {
            index: index as u32,
            generation: entry.generation,
        })
    }

    /// The most recently started live note on `key`, if any.
    pub fn newest(&self, key: u8) -> Option<&Note> {
        self.live()
            .map(|(_, n)| n)
            .filter(|n| n.key == key)
            .max_by_key(|n| n.at.0)
    }

    /// The note `r` names; `None` once it ended.
    pub fn get(&self, r: NoteRef) -> Option<&Note> {
        self.entries
            .get(r.index as usize)
            .filter(|e| e.generation == r.generation)?
            .note
            .as_ref()
    }

    /// Whether the release of `r` is still to come: its key's, its own
    /// scheduled end or its parent's. For a note a script ignored, a parent
    /// with no set end counts while it `sounds`: a silent one stays only for
    /// its children.
    pub fn awaits_release(&self, r: NoteRef, sounds: impl Fn(NoteRef) -> bool) -> bool {
        let held = |n: &Note| !n.is_up() || n.pedal_held || n.sostenuto_held;
        let mut at = r;
        for _ in 0..MAX_DEPTH {
            let Some(n) = self.get(at) else { return false };
            let parent = match n.origin {
                Origin::Host => return held(n),
                _ if n.is_up() => return false,
                Origin::Child(p) => Some(p),
                Origin::Script => None,
            };
            if at == r && !n.ignored {
                return parent.and_then(|p| self.get(p)).is_some_and(held);
            }
            if n.end_epoch != 0 {
                return true;
            }
            let Some(p) = parent else { return false };
            if sounds(p) && self.get(p).is_some_and(|n| !n.is_up()) {
                return true;
            }
            at = p;
        }
        false
    }

    /// As [`Self::get`], to change it.
    pub fn get_mut(&mut self, r: NoteRef) -> Option<&mut Note> {
        self.version += 1;
        self.entries
            .get_mut(r.index as usize)
            .filter(|e| e.generation == r.generation)?
            .note
            .as_mut()
    }

    /// Ends the note `r` names and gives it back; `None` once it ended.
    pub fn remove(&mut self, r: NoteRef) -> Option<Note> {
        self.version += 1;
        let mask = self.occupied.get_mut(r.slot() / 64)?;
        let note = self
            .entries
            .get_mut(r.index as usize)
            .filter(|e| e.generation == r.generation)?
            .note
            .take()?;
        *mask &= !(1 << (r.slot() % 64));
        Some(note)
    }

    /// Whether a live note is released with `parent`.
    pub fn parents(&self, parent: NoteRef) -> bool {
        let child = Origin::Child(parent);
        self.live().any(|(_, n)| n.origin == child)
    }

    /// Fills `out` with the live notes `keep` accepts, oldest slot first.
    /// Adds the live notes `keep` accepts to `out`, up to `out`'s capacity:
    /// it never grows `out`, so a list with no room gets none.
    pub fn select(&self, out: &mut Vec<NoteRef>, keep: impl Fn(&Note) -> bool) {
        out.clear();
        for (r, note) in self.live() {
            if out.len() == out.capacity() {
                break;
            }
            if keep(note) {
                out.push(r);
            }
        }
    }

    /// The first child of `parent` from slot `from` on, not yet released:
    /// walked a slot at a time, so the walk may release and insert notes.
    pub fn next_child(&self, parent: NoteRef, from: usize) -> Option<NoteRef> {
        self.live_from(from)
            .find_map(|(r, n)| (n.origin == Origin::Child(parent) && !n.released).then_some(r))
    }

    /// Marks every live note released: a pending end of one then starts no
    /// release zones and runs no release callback. Clears pedal holds.
    pub fn release_all(&mut self) {
        self.version += 1;
        let notes = self.entries.iter_mut().filter_map(|e| e.note.as_mut());
        notes.for_each(|n| {
            n.released = true;
            n.pedal_held = false;
            n.sostenuto_held = false;
        });
    }

    /// Every live note with its reference.
    pub fn live(&self) -> impl Iterator<Item = (NoteRef, &Note)> {
        self.live_from(0)
    }

    fn live_from(&self, from: usize) -> impl Iterator<Item = (NoteRef, &Note)> {
        self.occupied
            .iter()
            .enumerate()
            .skip(from / 64)
            .flat_map(move |(i, &word)| {
                let mut bits = if i == from / 64 {
                    word & (u64::MAX << (from % 64))
                } else {
                    word
                };
                std::iter::from_fn(move || {
                    if bits == 0 {
                        return None;
                    }
                    let index = i * 64 + bits.trailing_zeros() as usize;
                    bits &= bits - 1;
                    Some(index)
                })
            })
            .filter_map(|index| {
                let e = self.entries.get(index)?;
                let r = NoteRef {
                    index: index as u32,
                    generation: e.generation,
                };
                e.note.as_ref().map(|n| (r, n))
            })
    }

    /// How many live notes `keep` accepts.
    pub fn count(&self, keep: impl Fn(&Note) -> bool) -> usize {
        self.live().filter(|(_, n)| keep(n)).count()
    }

    /// Whether any live note `keep` accepts exists; stops at the first.
    pub fn any(&self, keep: impl Fn(&Note) -> bool) -> bool {
        self.live().any(|(_, n)| keep(n))
    }

    /// Host notes the pattern addresses; script notes answer only to the script.
    pub fn matching(&self, pattern: HostPattern, out: &mut Vec<NoteRef>) {
        self.select(out, |n| n.origin == Origin::Host && pattern.matches(n.host));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn live_words_match_linear_order_and_reject_stale_removals() {
        let host = HostNote {
            port: 0,
            channel: 0,
            key: 60,
            id: -1,
            clap: true,
        };
        let mut note = Note::new(host, 1.0, 0.0, SampleTime(0), RrDraw::default());
        for size in [0, 1, 63, 64, 65, 129, 1025] {
            let mut ledger = Ledger::new(size);
            note.origin = Origin::Host;
            let original: Vec<_> = (0..size).filter_map(|_| ledger.insert(note)).collect();
            assert_eq!(original.len(), size);
            assert!(ledger.insert(note).is_none());
            let Some(&parent) = original.first() else {
                continue;
            };
            for &r in original.iter().skip(1).step_by(3) {
                assert!(ledger.remove(r).is_some());
            }
            note.origin = Origin::Child(parent);
            for &r in original.iter().skip(1).step_by(6) {
                assert!(ledger.insert(note).is_some());
                assert!(ledger.remove(r).is_none());
            }
            let expected: Vec<_> = ledger
                .entries
                .iter()
                .enumerate()
                .filter_map(|(i, entry)| {
                    entry.note.map(|_| NoteRef {
                        index: i as u32,
                        generation: entry.generation,
                    })
                })
                .collect();
            assert_eq!(ledger.live().map(|(r, _)| r).collect::<Vec<_>>(), expected);
            for from in [0, 1, 63, 64, 65, 1024, usize::MAX] {
                let child = expected.iter().copied().find(|r| {
                    r.slot() >= from
                        && ledger
                            .get(*r)
                            .is_some_and(|n| n.origin == Origin::Child(parent))
                });
                assert_eq!(ledger.next_child(parent, from), child);
            }
        }
    }
}
