//! Auto-align on the audio side: each note held by its own frames.

use kontra_engine::Play;

use super::{Event, HostPattern};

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

/// A part's notes under its hold: what each key waits, which are down.
pub(super) struct Held {
    pub hold: Hold,
    /// By channel and key, the frames its note-on waited.
    keys: [[u32; 128]; 16],
    /// By channel, the keys down.
    down: [u128; 16],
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
            down: [0; 16],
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
        self.down.iter().fold(0u128, |acc, &m| acc | m)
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
        self.down = [0; 16];
    }

    /// When `body`, arriving at sample `at`, is due. A note's release and
    /// expression wait as long as its note-on did.
    pub fn due(&mut self, at: u64, body: &Event) -> u64 {
        let frames = match *body {
            Event::NoteOn { note, velocity, .. } => {
                let legato = self.down.iter().any(|&d| d != 0);
                let velocity = (velocity * 127.0).round().clamp(0.0, 127.0) as u8;
                let frames = self.hold.frames(legato, velocity);
                let (c, k) = (usize::from(note.channel & 15), note.key & 127);
                if let (Some(slot), Some(down)) = (
                    self.keys.get_mut(c).and_then(|c| c.get_mut(usize::from(k))),
                    self.down.get_mut(c),
                ) {
                    *slot = frames;
                    *down |= 1u128 << k;
                }
                frames
            }
            Event::NoteOff(p) | Event::NoteOffVelocity(p, _) | Event::Choke(p) => {
                let frames = self.waited(p);
                for (c, down) in self.down.iter_mut().enumerate() {
                    if p.channel == -1 || usize::try_from(p.channel).is_ok_and(|p| p == c) {
                        *down &= match u8::try_from(p.key) {
                            Ok(k @ 0..=127) => !(1u128 << k),
                            _ => 0,
                        };
                    }
                }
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
    use kontra_engine::HostNote;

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
}
