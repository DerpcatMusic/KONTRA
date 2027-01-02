//! Auto-align on the audio side: each note held by its own frames.

use kontra_engine::{HostNote, Play};

use super::{Event, HostPattern};

/// The most notes a part tells apart while they are down. Past them it knows
/// only which keys are down.
const NOTES: usize = 256;

/// The most velocity ranges a [`Hold`] tells apart.
pub const HOLD_STEPS: usize = 8;

/// Frames a part holds each note so it sounds with the latest part
/// (auto-align): by velocity and by whether another key is held (a legato).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Hold {
    /// By velocity range, rising: its top velocity, then the frames a first
    /// note and a legato wait. A velocity past the last takes the last.
    pub steps: [(u8, u32, u32); HOLD_STEPS],
    /// A legato script plays the part: no note event overtakes an earlier
    /// one, so a legato stays a legato.
    pub mono: bool,
}

impl Hold {
    /// Every note held `frames`.
    #[must_use]
    pub const fn flat(frames: u32) -> Self {
        Self {
            steps: [(127, frames, frames); HOLD_STEPS],
            mono: false,
        }
    }

    fn frames(&self, legato: bool, velocity: u8) -> u32 {
        (self.steps.iter().find(|s| velocity <= s.0))
            .or(self.steps.last())
            .map_or(0, |&(_, first, later)| if legato { later } else { first })
    }

    /// The longest any note waits.
    #[must_use]
    pub fn max(&self) -> u32 {
        (self.steps.iter())
            .map(|&(_, first, legato)| first.max(legato))
            .max()
            .unwrap_or(0)
    }
}

/// When the engine runs an event: its sample, then its place among the events
/// due at it.
type Turn = (u64, u64);

/// A note down, and when it starts.
#[derive(Clone, Copy)]
struct Down {
    note: HostNote,
    start: Turn,
}

/// A part's notes under its hold: what each key waits, which are down.
pub(super) struct Held {
    pub hold: Hold,
    /// By channel and key, the frames its note-on waited.
    keys: [[u32; 128]; 16],
    /// The notes down, each its own: two may share a key. The first `count`
    /// are in use. Inline: a part is made and dropped on the audio thread.
    down: [Down; NOTES],
    count: usize,
    /// By channel (16 per port), the keys down by notes `down` had no place
    /// for, and when the latest of them starts.
    more: [(u128, Turn); 64],
    /// By channel, when the last All Sound Off or All Notes Off runs. The
    /// engine may still refuse it.
    all_off: [Turn; 64],
    /// Events given a [`Turn`] so far.
    turns: u64,
    /// The latest due time of a note event while `mono`.
    last: u64,
    /// Whether `last` holds a scheduled note timestamp yet.
    has_last: bool,
    /// Whether the host's transport runs, as the part hears it, and the
    /// changes it has yet to hear, oldest first, each due its hold after
    /// the host's.
    play: Play,
    next: [(Play, u64); CHANGES],
    pending: usize,
}

/// The most transport changes a part waits to hear at once; past it the
/// latest replaces the last.
const CHANGES: usize = 8;

impl Held {
    pub fn new(hold: Hold) -> Self {
        Self {
            hold,
            keys: [[0; 128]; 16],
            down: [Down {
                note: HostNote {
                    port: 0,
                    channel: 0,
                    key: 0,
                    id: -1,
                    clap: false,
                },
                start: (0, 0),
            }; NOTES],
            count: 0,
            more: [(0, (0, 0)); 64],
            all_off: [(0, 0); 64],
            turns: 0,
            last: 0,
            has_last: false,
            play: Play::Stopped,
            next: [(Play::Stopped, 0); CHANGES],
            pending: 0,
        }
    }

    /// 128-key bitmask of notes currently held down across all MIDI channels.
    #[must_use]
    pub fn active_mask(&self) -> u128 {
        let notes = self.notes().iter();
        let all = notes.fold(0, |all, d| all | 1 << (d.note.key & 127));
        self.more.iter().fold(all, |all, more| all | more.0)
    }

    /// Whether the transport runs for the block of `frames` at sample `now`,
    /// the host's `host`: a start or stop is heard a hold later, in the
    /// block it comes due in, so a note held as long still hears it first.
    pub fn heard(&mut self, host: Play, now: u64, frames: u64) -> Play {
        let waiting = self.next.get(..self.pending).unwrap_or_default();
        if host != waiting.last().map_or(self.play, |n| n.0) {
            let change = (host, now + u64::from(self.hold.max()));
            match self.next.get_mut(self.pending) {
                Some(slot) => {
                    *slot = change;
                    self.pending += 1;
                }
                None => self.next.last_mut().into_iter().for_each(|l| *l = change),
            }
        }
        let end = now + frames.max(1);
        while let Some(&(play, at)) = self.next.get(..self.pending).and_then(<[_]>::first)
            && at < end
        {
            self.play = play;
            self.next.copy_within(1.., 0);
            self.pending -= 1;
        }
        self.play
    }

    /// Every note let go: nothing is down.
    pub fn clear(&mut self) {
        self.count = 0;
        self.more = [(0, (0, 0)); 64];
    }

    fn notes(&self) -> &[Down] {
        self.down.get(..self.count).unwrap_or_default()
    }

    fn retain(&mut self, keep: impl Fn(&Down) -> bool) {
        let mut n = 0;
        while let Some(d) = self.notes().get(n) {
            if keep(d) {
                n += 1;
            } else {
                self.count -= 1;
                self.down.swap(n, self.count);
            }
        }
    }

    fn turn(&mut self, due: u64) -> Turn {
        self.turns += 1;
        (due, self.turns)
    }

    /// The engine gets an All Sound Off or All Notes Off on `channel` (16 per
    /// port) at sample `due`.
    pub fn ending(&mut self, channel: u8, due: u64) {
        let turn = self.turn(due);
        if let Some(all_off) = self.all_off.get_mut(usize::from(channel)) {
            *all_off = turn;
        }
    }

    /// The engine ended the notes of `channels`, one bit each
    /// ([`kontra_engine::Engine::take_notes_ended`]): those that started
    /// before the message.
    pub fn ended(&mut self, channels: u64) {
        if channels == 0 {
            return;
        }
        let all_off = self.all_off;
        let ends = |channel: usize, start: Turn| {
            channels >> channel & 1 == 1 && all_off.get(channel).is_some_and(|&at| start < at)
        };
        self.retain(|d| !ends(usize::from(d.note.port_channel()), d.start));
        for (channel, more) in self.more.iter_mut().enumerate() {
            if ends(channel, more.1) {
                more.0 = 0;
            }
        }
    }

    /// `note` is down, and starts at sample `due`.
    fn press(&mut self, note: HostNote, due: u64) {
        let start = self.turn(due);
        self.retain(|d| d.note != note);
        if let Some(slot) = self.down.get_mut(self.count) {
            *slot = Down { note, start };
            self.count += 1;
        } else if let Some(more) = self.more.get_mut(usize::from(note.port_channel())) {
            *more = (more.0 | 1 << (note.key & 127), start.max(more.1));
        }
    }

    /// The notes `p` names are let go.
    fn let_go(&mut self, p: HostPattern) {
        self.retain(|d| !p.matches(d.note));
        let names = |axis: i32, n: usize| axis == -1 || usize::try_from(axis).is_ok_and(|a| a == n);
        for (n, more) in self.more.iter_mut().enumerate() {
            if names(p.port.min(3), n / 16) && names(p.channel, n % 16) {
                more.0 &= match u8::try_from(p.key) {
                    Ok(k @ 0..=127) => !(1u128 << k),
                    _ => 0,
                };
            }
        }
    }

    /// When `body`, arriving at sample `at`, is due. A note's release and
    /// expression wait as long as its note-on did.
    pub fn due(&mut self, at: u64, body: &Event) -> u64 {
        let frames = match *body {
            Event::NoteOn { note, velocity, .. } => {
                let legato = self.active_mask() != 0;
                let velocity = (velocity * 127.0).round().clamp(0.0, 127.0) as u8;
                let frames = self.hold.frames(legato, velocity);
                let (c, k) = (usize::from(note.channel & 15), note.key & 127);
                if let Some(slot) = self.keys.get_mut(c).and_then(|c| c.get_mut(usize::from(k))) {
                    *slot = frames;
                }
                frames
            }
            Event::NoteOff(p) | Event::NoteOffVelocity(p, _) | Event::Choke(p) => {
                let frames = self.waited(p);
                self.let_go(p);
                frames
            }
            Event::Expression(p, _) | Event::PerNoteCc { pattern: p, .. } => self.waited(p),
            Event::Ump(_) => self.hold.max(),
        };
        let mut due = at + u64::from(frames);
        // Only notes keep their order: a controller stream would hold every
        // legato back by the longest hold.
        let note = !matches!(
            body,
            Event::Expression(..) | Event::PerNoteCc { .. } | Event::Ump(_)
        );
        if self.hold.mono && note {
            if self.has_last {
                due = due.max(self.last.saturating_add(1));
            }
            self.last = due;
            self.has_last = true;
        }
        if let Event::NoteOn { note, .. } = *body {
            self.press(note, due);
        }
        due
    }

    /// What the note `p` names waited; the longest for a wildcard.
    fn waited(&self, p: HostPattern) -> u32 {
        let (Ok(c), Ok(k)) = (usize::try_from(p.channel), usize::try_from(p.key)) else {
            return self.hold.max();
        };
        (self.keys.get(c).and_then(|c| c.get(k)).copied()).unwrap_or_else(|| self.hold.max())
    }
}

impl super::Rack {
    /// Records `part`'s measured attack delay (auto-align), saved with it.
    pub fn set_delays(&mut self, part: usize, delays: super::Delays) {
        if let Some(Some(p)) = self.parts.get_mut(part) {
            p.delays = Some(delays);
        }
    }

    /// Clears stale auto-align attack delays and resets any active note hold
    /// on `part` when its effective sample-start offset changes live (#1308).
    pub fn invalidate_delays(&mut self, part: usize) {
        if let Some(Some(p)) = self.parts.get_mut(part) {
            p.delays = None;
        }
        self.set_hold(part, Hold::flat(0));
    }

    /// Holds each note into `part` by its `hold` from the next block on,
    /// so it sounds in time with a later part (auto-align).
    pub fn set_hold(&mut self, part: usize, hold: Hold) {
        let Some(generation) = self.part_generation(part) else {
            return;
        };
        self.send(super::Command::Hold {
            part,
            generation,
            hold,
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mono_hold_enforces_strictly_monotonic_note_timestamps_without_bumping_first() {
        let hold = Hold {
            steps: [(127, 200, 50); HOLD_STEPS],
            mono: true,
        };
        let mut held = Held::new(hold);
        let on = |key| Event::NoteOn {
            note: HostNote {
                port: 0,
                channel: 0,
                key,
                id: -1,
                clap: false,
            },
            velocity: 0.8,
            tune: 0.0,
        };
        let off = |key| {
            Event::NoteOff(HostPattern {
                port: 0,
                channel: 0,
                key,
                id: -1,
                clap: false,
            })
        };

        // First note at frame 0 with 0 hold stays at 0.
        let mut zero_held = Held::new(Hold {
            steps: [(127, 0, 0); HOLD_STEPS],
            mono: true,
        });
        assert_eq!(zero_held.due(0, &on(60)), 0);
        assert_eq!(zero_held.due(0, &on(64)), 1);
        assert_eq!(zero_held.due(0, &off(60)), 2);

        // Legato note with shorter hold (50) than first note (200) must clamp to > t1, not == t1.
        let t1 = held.due(100, &on(60));
        let t2 = held.due(120, &on(64));
        let t3 = held.due(120, &off(60));
        assert_eq!(t1, 300);
        assert!(t2 > t1, "legato due ({t2}) must be strictly > first ({t1})");
        assert!(
            t3 > t2,
            "clamped release due ({t3}) must be strictly > legato ({t2})"
        );
    }

    #[test]
    fn a_key_stays_down_until_its_last_note_ends() {
        let note = |channel, id| HostNote {
            port: 0,
            channel,
            key: 60,
            id,
            clap: true,
        };
        let on = |note| Event::NoteOn {
            note,
            velocity: 0.8,
            tune: 0.0,
        };
        let off = |id| {
            Event::NoteOff(HostPattern {
                port: 0,
                channel: 0,
                key: 60,
                id,
                clap: true,
            })
        };
        let key = 1u128 << 60;
        let mut held = Held::new(Hold::default());
        for n in [note(0, 1), note(0, 2), note(0, 3), note(1, 4)] {
            held.due(0, &on(n));
        }
        held.due(0, &off(1));
        assert_eq!(held.active_mask(), key);
        // No id names every note on its channel and key, as it ends them all.
        held.due(0, &off(-1));
        assert_eq!(held.active_mask(), key, "channel 2 still holds it");
        held.due(
            0,
            &Event::NoteOff(HostPattern {
                port: 0,
                channel: 1,
                key: 60,
                id: 4,
                clap: true,
            }),
        );
        assert_eq!(held.active_mask(), 0);
    }

    fn on(port: u8, key: u8, id: i32) -> Event {
        Event::NoteOn {
            note: HostNote {
                port,
                channel: 0,
                key,
                id,
                clap: true,
            },
            velocity: 0.8,
            tune: 0.0,
        }
    }

    /// What is down after an All Notes Off on port A at sample 10, which the
    /// engine takes: a note of port A from before it goes, one that starts
    /// after it and one of port B stay, in whichever order they arrived, and
    /// also past the notes it tells apart.
    #[test]
    fn all_notes_off_ends_its_ports_notes_that_started_before_it() {
        for full in [false, true] {
            for first in [false, true] {
                let mut held = Held::new(Hold::default());
                for id in 0..if full { NOTES as i32 } else { 0 } {
                    held.due(0, &on(2, 70, 100 + id));
                }
                if first {
                    held.ending(0, 10);
                }
                held.due(5, &on(0, 60, 1));
                held.due(10, &on(1, 62, 2));
                if !first {
                    held.ending(0, 10);
                }
                let others = 1u128 << 62 | if full { 1 << 70 } else { 0 };
                held.ended(0);
                assert_eq!(held.active_mask(), others | 1 << 60, "not taken yet");
                held.ended(1);
                assert_eq!(held.active_mask(), others);
                held.due(11, &on(0, 64, 3));
                held.ended(1);
                assert_eq!(held.active_mask(), others | 1 << 64, "it starts after");
            }
        }
    }

    #[test]
    fn more_notes_than_it_tells_apart_still_hold_their_keys() {
        let mut held = Held::new(Hold::default());
        for id in 0..NOTES as i32 {
            held.due(0, &on(0, 60, id));
        }
        held.due(0, &on(0, 61, 9999));
        let off = |key, id| {
            Event::NoteOff(HostPattern {
                port: 0,
                channel: 0,
                key,
                id,
                clap: true,
            })
        };
        held.due(0, &off(60, -1));
        assert_eq!(held.active_mask(), 1 << 61);
        held.due(0, &off(61, 9999));
        assert_eq!(held.active_mask(), 0);
    }
}
