//! Live behaviour state: articulation switch, controller values, round-robin
//! counters. Deterministic: the same input gives the same voices, every run.

pub mod detect;
pub mod engine_pars;
pub mod k8_tools;
pub mod meters;
pub mod microtuning;
pub mod mir;
pub mod mod_pars;
pub mod nks_nav;
pub mod pool;
pub mod script_state;
pub mod sd3;
pub mod source_mode;
pub mod start_criteria;
pub use k8_tools::{
    ArpDirection, ArpStep, ArpTool, ChordMode, ChordsTool, LeapFxKey, LeapLoopSlot, LeapPerfFx,
    LeapRuntime, MidiToolKind, ToolEmitBuf, ToolMidiEvent, ToolSlot, ToolsChain,
};
pub use microtuning::{MicrotuningTable, ScalaError, ScalaMapping, ScalaScale};
pub use nks_nav::{MAX_NKS_PAGES, MAX_NKS_SLOTS, NksNavPage, NksNavSlot, NksNavState};
pub use script_state::ScriptExtras;
pub use source_mode::{HqiMode, SourceConfig, SourceMode, VintageFilter};
pub use start_criteria::StartCriterion;

use kontra_ir::Join;
use kontra_plan::{Atom, Control, Plan, RoundRobin, RrCounter, Zone};

/// What a zone's start does to its round-robin counter.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    /// An attack: the counter steps once after the note-on.
    Advance,
    /// A release trigger: re-reads the attack's draw, or uses `release_random`
    /// when a random round-robin rule sets `release_redraws`. A per-group counter
    /// reads its current count less one, so a note on the same group between
    /// the attack and the release moves it.
    // ponytail: the group count is not kept per note; store it in `RrDraw`
    // if a library's release samples must follow interleaved notes.
    Reuse { release_random: u32 },
}

/// Slots that may hold a loaded effect type at once.
pub const LOADED: usize = 256;

/// Round-robin state of one counter.
#[derive(Clone, Copy, Default)]
struct Counter {
    count: u32,
    last_random: Option<u8>,
    /// The random step this note-on chose; becomes `last_random` when it ends.
    pending: Option<u8>,
    /// Set by a note-on that read this counter; it steps once afterwards.
    used: bool,
}

/// The round-robin values one note-on read, kept so its release triggers
/// pick the same step as its attack; also the note's random modulation value.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct RrDraw {
    global: u32,
    key: u32,
    random: u32,
}

impl RrDraw {
    /// Per-note deterministic seed derived from this draw.
    #[must_use]
    pub fn seed(self) -> u32 {
        self.random
    }

    /// The note's random modulation value, 0..=1: the draw through the
    /// splitmix64 finalizer, so it does not follow the round-robin choice
    /// and the generator's sequence stays as it was.
    #[must_use]
    pub fn unit(self) -> f32 {
        let z = moose_dsp::rng::splitmix64(u64::from(self.random));
        (z >> 40) as f32 / (1u64 << 24) as f32
    }
}

/// Held module controls an instrument's scripts may set beyond the saved
/// ones (Conflux sets ~120 across its eight FX slots), reserved on top of
/// the saved seeds.
const HELD: usize = 512;

/// Channels controller state is kept by: Kontakt's 16 on each of ports A
/// to D (`HostNote::port_channel`). An Omni instrument keeps them apart:
/// a sustain pedal on B1, or on A2, holds no A1 note (oracle, Kontakt 8,
/// 2026-11-14).
pub const CHANNELS: usize = 64;

pub struct Behaviour {
    /// The last key pressed inside a switch range.
    pub keyswitch: Option<u8>,
    /// One latch per [`Plan::switches`] range.
    switches: Vec<bool>,
    cc: [[u8; 128]; CHANNELS],
    /// Per channel, the controllers a message has set (bit `cc`).
    cc_set: [u128; CHANNELS],
    /// Monotonic epoch bumped whenever any CC/pressure/group-mod state changes.
    cc_epoch: u64,
    /// Pitch bend per channel, −1..=1.
    bend: [f32; CHANNELS],
    /// Channel pressure per channel, 0..=127: an MPE member channel's is
    /// its one note's.
    pressure: [u8; CHANNELS],
    /// The channel the latest note, controller or bend came on: what routes
    /// no note owns read (the engine plays every channel).
    pub channel: u8,
    global: Counter,
    keys: [Counter; 128],
    /// Dense group IDs index counters directly, including groups with no zones yet.
    groups: Vec<Counter>,
    /// Pre-allocated dirty lists for O(touched) `advance()` on every note-on.
    dirty_keys: Vec<u8>,
    dirty_groups: Vec<u32>,
    /// Per group, the microseconds its last two distinct starts came at
    /// (latest first; `u64::MAX`: none), for [`Atom::Recent`].
    started: Vec<[u64; 2]>,
    rng: u64,
    /// Per key, the sample its release-trigger counter last restarted: every
    /// attack, and `reset_rls_trig_counter` (Kontakt's system script runs it
    /// on each note-on that is not a release trigger).
    pub rls_reset: [u64; 128],
    /// Per [`ir::SlotShapes::slots`] entry, the shape index it
    /// last switched to.
    pub shapes: Vec<Option<u16>>,
    /// Slots and the [`ir::SlotShapes::types`] entry each was last loaded with.
    pub loaded: Vec<(kontra_ir::RackAt, u8, u16)>,
    /// Each slot with a [`kontra_ir::KnobModel`] and its knobs' positions
    /// as last set: the saved slots', then those of types a script loaded.
    pub knobs: Vec<(kontra_ir::RackAt, u8, Positions)>,
    /// The values of controls of modules KONTRA has no processor for
    /// ([`kontra_ir::EnginePar::Held`]): slot, [`kontra_ir::held_key`], raw
    /// value; the saved ones, then as scripts set them. Fixed capacity: a
    /// set beyond it is dropped.
    pub held: Vec<(kontra_ir::RackAt, u8, u32, i32)>,
    /// Live FX gain-reduction and RMS/peak meters updated per audio span.
    pub meters: meters::FxMeters,
    /// Drum playback law state (10 ms choke debounce, hi-hat pedal curve/transmute).
    pub sd3: sd3::DrumLaws,
    /// Whether the host transport is currently playing (for [`Atom::SequencerOnly`]).
    pub transport_playing: bool,
}

/// A [`kontra_ir::KnobModel`]'s live positions.
pub type Positions = [f32; kontra_ir::KnobModel::MAX];

/// `model`'s saved positions, as live ones.
#[must_use]
pub fn positions(model: &kontra_ir::KnobModel) -> Positions {
    let mut out = [0.0; kontra_ir::KnobModel::MAX];
    out.iter_mut().zip(&model.saved).for_each(|(o, s)| *o = *s);
    out
}

impl Behaviour {
    pub fn new(plan: &Plan) -> Self {
        // A counter for every group: `set_zone_par` may move a cycling zone
        // into a group that had none.
        let count = (plan.zones.iter().map(|z| z.group + 1).max().unwrap_or(0))
            .max(u32::try_from(plan.groups.len()).unwrap_or(u32::MAX));
        let groups = vec![Counter::default(); count as usize];
        // Every controller reads 0 until a message sets it, as in a fresh
        // Kontakt 8 (measured: %CC 1, 2, 7, 10, 11, 21, 64, 100 all 0); a
        // source that starts elsewhere says so (`Source::ControllerFrom`).
        let cc = [[0u8; 128]; CHANNELS];
        let started = vec![[u64::MAX; 2]; groups.len()];
        let mut behaviour = Self {
            keyswitch: None,
            switches: vec![false; plan.switches.len()],
            cc,
            cc_set: [0; CHANNELS],
            cc_epoch: 0,
            bend: [0.0; CHANNELS],
            pressure: [0; CHANNELS],
            channel: 0,
            global: Counter::default(),
            keys: [Counter::default(); 128],
            dirty_keys: Vec::with_capacity(128),
            dirty_groups: Vec::with_capacity(groups.len()),
            groups,
            started,
            rng: 0x9E37_79B9_7F4A_7C15,
            rls_reset: [0; 128],
            shapes: vec![None; plan.slot_shapes.slots.len()],
            loaded: Vec::with_capacity(LOADED.max(plan.loaded.len())),
            knobs: Vec::with_capacity(LOADED + plan.slot_models.len() + plan.loaded.len()),
            held: Vec::with_capacity(HELD + plan.slot_shapes.held.len()),
            meters: meters::FxMeters::new(),
            sd3: sd3::DrumLaws::new(),
            transport_playing: false,
        };
        behaviour.held.extend_from_slice(&plan.slot_shapes.held);
        if let Some(hat) = plan.hat_control {
            behaviour.sd3.hat = sd3::HatConfig {
                cc: hat.cc,
                curve: sd3::HatCurve {
                    lo: hat.curve.lo,
                    hi: hat.curve.hi,
                    lim: hat.curve.lim,
                    gamma: hat.curve.gamma,
                    high_is_closed: hat.curve.high_is_closed,
                },
                transmute_enabled: hat.transmute_enabled,
                transmute_crossfade_ms: hat.transmute_crossfade_ms,
                transmute_loss_db: hat.transmute_loss_db,
                transmute_match_phase: hat.transmute_match_phase,
                chick_enabled: hat.chick_enabled,
                chick_key: hat.chick_key,
                closed_threshold: hat.closed_threshold,
                splash_enabled: hat.splash_enabled,
                splash_key: hat.splash_key,
                splash_sensitivity: hat.splash_sensitivity,
                held_grab_threshold: hat.held_grab_threshold,
            };
        }
        // Every modelled slot starts at its model's saved positions: the
        // type a recalled project loaded there, else the slot's own.
        let slots = (plan.slot_models.iter().map(|m| (m.0, m.1)))
            .chain(plan.loaded.iter().map(|l| (l.0, l.1)));
        for (at, slot) in slots {
            let ty = plan
                .loaded
                .iter()
                .find(|l| (l.0, l.1) == (at, slot))
                .map(|l| l.2);
            if !behaviour.knobs.iter().any(|k| (k.0, k.1) == (at, slot))
                && let Some(model) = plan.knob_model(at, slot, ty)
            {
                behaviour.knobs.push((at, slot, positions(model)));
            }
        }
        behaviour.loaded.extend_from_slice(&plan.loaded);
        if let Some(key) = plan.default_keyswitch {
            behaviour.press(plan, key);
        }
        behaviour
    }

    /// Kontakt's key latch (KONTAKT_START_CONDITIONS, [ref]): a key
    /// inside the span of all switch ranges sets the ranges holding it and
    /// clears the rest, even in a gap; a key outside the span changes nothing.
    /// A note-on: its channel is the one last played, its key may switch.
    pub fn play(&mut self, plan: &Plan, key: u8, channel: u8) {
        self.channel = channel;
        self.press(plan, key);
    }

    pub fn press(&mut self, plan: &Plan, key: u8) {
        let lo = plan.switches.iter().map(|r| *r.start()).min();
        let hi = plan.switches.iter().map(|r| *r.end()).max();
        if lo.is_none_or(|lo| key < lo) || hi.is_none_or(|hi| key > hi) {
            return;
        }
        for (latch, range) in self.switches.iter_mut().zip(&plan.switches) {
            *latch = range.contains(&key);
        }
        if plan.switches.iter().any(|r| r.contains(&key)) {
            self.keyswitch = Some(key);
        }
    }

    /// Whether `zone`'s start conditions hold for this note. They form one
    /// unparenthesized condition, so `and`/`and not` bind tighter than `or`: `a or b and c` is `a or (b and c)`.
    /// A round robin steps after the note-on only when every other atom of
    /// its `and` term holds, so a term another rule turns off (a controller
    /// range, a recent start, another round robin) leaves its counter where
    /// it is. `now` is the note's time in microseconds.
    pub fn starts(
        &mut self,
        zone: &Zone,
        (channel, key, now): (u8, u8, u64),
        draw: RrDraw,
        step: Step,
    ) -> bool {
        self.starts_with_atoms(
            zone.group,
            zone.start.as_slice(),
            (channel, key, now),
            draw,
            step,
        )
    }

    /// Evaluates an explicit slice of `(Join, Atom)` start rules for `group`
    /// without allocating (used for both saved zone rules and live-mutated
    /// group start criteria).
    pub fn starts_with_atoms(
        &mut self,
        group: u32,
        atoms: &[(Join, Atom)],
        (channel, key, now): (u8, u8, u64),
        draw: RrDraw,
        step: Step,
    ) -> bool {
        // A leading `or` follows an empty term, which holds.
        let mut any = atoms.first().is_none_or(|(join, _)| *join == Join::Or);
        let mut i = 0;
        while i < atoms.len() {
            let end = (i + 1..atoms.len())
                .find(|&k| atoms.get(k).is_some_and(|(j, _)| *j == Join::Or))
                .unwrap_or(atoms.len());
            let term = atoms.get(i..end).unwrap_or_default();
            let (mut falses, mut failed) = (0u32, usize::MAX);
            for (k, (join, atom)) in term.iter().enumerate() {
                let value = self.holds(atom, group, (channel, key, now), draw, step);
                if value == (*join == Join::AndNot) {
                    falses += 1;
                    failed = k;
                }
            }
            if matches!(step, Step::Advance) {
                for (k, (_, atom)) in term.iter().enumerate() {
                    if let Atom::RoundRobin(rr) = atom
                        && (falses == 0 || (falses == 1 && failed == k))
                    {
                        self.mark(rr, group, key, draw);
                    }
                }
            }
            any |= falses == 0;
            i = end;
        }
        any
    }

    /// One atom's value; reading changes nothing.
    fn holds(
        &self,
        atom: &Atom,
        group: u32,
        (channel, key, now): (u8, u8, u64),
        draw: RrDraw,
        step: Step,
    ) -> bool {
        match atom {
            Atom::Switch(i) => self.switches.get(usize::from(*i)).copied() == Some(true),
            Atom::Cc(cc, range) => range.contains(&self.cc(channel, *cc)),
            Atom::RoundRobin(rr) => self
                .round_robin_step(rr, group, key, draw, step)
                .is_none_or(|s| s == rr.position),
            Atom::Random { lo, hi } => {
                let p = (draw.unit() * 10_000.0).min(9_999.0) as u16;
                p >= *lo && p < *hi
            }
            Atom::Recent { group, ms } => self.recent(*group, now, *ms),
            Atom::SequencerOnly => self.transport_playing,
        }
    }

    /// Group `group` started a voice at `now` (microseconds).
    pub fn started(&mut self, group: u32, now: u64) {
        if let Some(s) = self.started.get_mut(group as usize)
            && s[0] != now
        {
            *s = [now, s[0]];
        }
    }

    /// Whether group `group` started a voice less than `ms` before `now`,
    /// not counting starts at `now` itself (the note being started).
    #[must_use]
    pub fn recent(&self, group: u32, now: u64, ms: u32) -> bool {
        self.started
            .get(group as usize)
            .is_some_and(|&[last, before]| {
                let at = if last < now { last } else { before };
                at < now && now - at < u64::from(ms) * 1000
            })
    }

    pub fn cc(&self, channel: u8, controller: u8) -> u8 {
        self.cc
            .get(usize::from(channel & 63))
            .and_then(|c| c.get(usize::from(controller & 127)))
            .copied()
            .unwrap_or(0)
    }

    /// Whether a message has set `controller` on `channel`.
    pub fn cc_arrived(&self, channel: u8, controller: u8) -> bool {
        self.cc_set
            .get(usize::from(channel & 63))
            .is_some_and(|bits| bits >> (controller & 127) & 1 == 1)
    }

    pub fn bend(&self, channel: u8) -> f32 {
        self.bend
            .get(usize::from(channel & 63))
            .copied()
            .unwrap_or(0.0)
    }

    /// Channel pressure on `channel`, 0..=1.
    #[must_use]
    pub fn pressure(&self, channel: u8) -> f32 {
        let v = self.pressure.get(usize::from(channel & 63)).copied();
        f32::from(v.unwrap_or(0)) / 127.0
    }

    #[must_use]
    #[inline]
    pub fn cc_epoch(&self) -> u64 {
        self.cc_epoch
    }

    #[inline]
    pub fn bump_cc_epoch(&mut self) {
        self.cc_epoch = self.cc_epoch.wrapping_add(1);
    }

    pub fn set_pressure(&mut self, channel: u8, value: u8) {
        if let Some(v) = self.pressure.get_mut(usize::from(channel & 63))
            && *v != value
        {
            *v = value;
            self.bump_cc_epoch();
        }
    }

    pub fn set_bend(&mut self, channel: u8, value: f32) {
        if let Some(v) = self.bend.get_mut(usize::from(channel & 63)) {
            *v = value;
        }
    }

    /// Updates `controller` on `channel`, returning `true` when either the stored
    /// value or arrival flag changed.
    #[inline]
    pub fn set_cc_checked(&mut self, channel: u8, controller: u8, value: u8) -> bool {
        let (ch, ctrl) = (usize::from(channel & 63), usize::from(controller & 127));
        let mut changed = false;
        if let Some(v) = self.cc.get_mut(ch).and_then(|c| c.get_mut(ctrl))
            && *v != value
        {
            *v = value;
            changed = true;
        }
        if let Some(bits) = self.cc_set.get_mut(ch) {
            let bit = 1u128 << ctrl;
            if (*bits & bit) == 0 {
                *bits |= bit;
                changed = true;
            }
        }
        if changed {
            self.bump_cc_epoch();
        }
        changed
    }

    pub fn set_cc(&mut self, channel: u8, controller: u8, value: u8) {
        let _ = self.set_cc_checked(channel, controller, value);
    }

    /// Resets controllers on `channel` per MIDI RP-015 (CC 121): resets pitch
    /// bend, channel pressure, and channel CCs except bank (0/32), volume
    /// (7/39) and pan (10/42).
    pub fn reset_controllers(&mut self, channel: u8) {
        let ch = usize::from(channel & 63);
        const KEEP_MASK: u128 = (1u128 << 0)
            | (1u128 << 7)
            | (1u128 << 10)
            | (1u128 << 32)
            | (1u128 << 39)
            | (1u128 << 42);
        if let Some(ccs) = self.cc.get_mut(ch) {
            for (cc, value) in ccs.iter_mut().enumerate() {
                if (KEEP_MASK >> cc) & 1 == 0 {
                    *value = if cc == 11 { 127 } else { 0 };
                }
            }
        }
        if let Some(bits) = self.cc_set.get_mut(ch) {
            *bits = (*bits & KEEP_MASK) | (1 << 11);
        }
        if let Some(bend) = self.bend.get_mut(ch) {
            *bend = 0.0;
        }
        if let Some(pressure) = self.pressure.get_mut(ch) {
            *pressure = 0;
        }
        self.bump_cc_epoch();
    }

    /// One draw per note-on: the counters it reads and a fresh random value.
    pub fn draw(&mut self, key: u8) -> RrDraw {
        let random = self.random();
        RrDraw {
            global: self.global.count,
            key: self.keys.get(usize::from(key)).map_or(0, |c| c.count),
            random,
        }
    }

    /// xorshift64*: deterministic, allocation-free.
    pub fn random(&mut self) -> u32 {
        self.rng ^= self.rng >> 12;
        self.rng ^= self.rng << 25;
        self.rng ^= self.rng >> 27;
        (self.rng.wrapping_mul(0x2545_F491_4F6C_DD1D) >> 32) as u32
    }

    fn counter_ref(&self, rr: &RoundRobin, group: u32, key: u8) -> Option<&Counter> {
        match rr.counter {
            RrCounter::Global => Some(&self.global),
            RrCounter::Key => self.keys.get(usize::from(key)),
            RrCounter::Group => self.groups.get(group as usize),
        }
    }

    /// The step `rr` reads on this draw (`None`: it has no counter, so it
    /// plays). Release triggers re-read the attack's draw.
    fn round_robin_step(
        &self,
        rr: &RoundRobin,
        group: u32,
        key: u8,
        draw: RrDraw,
        step: Step,
    ) -> Option<u8> {
        let length = rr.length.max(1);
        let counter = self.counter_ref(rr, group, key)?;
        let advance = matches!(step, Step::Advance);
        Some(if rr.random {
            let raw = match step {
                Step::Reuse { release_random } if rr.release_redraws => release_random,
                _ => draw.random,
            };
            let mut s = (raw % u32::from(length)) as u8;
            if rr.no_repeat && length > 1 && counter.last_random == Some(s) {
                s = (s + 1 + ((raw >> 16) % u32::from(length - 1)) as u8) % length;
            }
            s
        } else {
            let count = match rr.counter {
                RrCounter::Global => draw.global,
                RrCounter::Key => draw.key,
                RrCounter::Group if advance => counter.count,
                RrCounter::Group => counter.count.wrapping_sub(1),
            };
            (count % u32::from(length)) as u8
        })
    }

    /// Marks `rr`'s counter to step once after this note-on.
    fn mark(&mut self, rr: &RoundRobin, group: u32, key: u8, draw: RrDraw) {
        let chosen = self.round_robin_step(rr, group, key, draw, Step::Advance);
        match rr.counter {
            RrCounter::Global => {
                self.global.used = true;
                if rr.random && rr.no_repeat {
                    self.global.pending = chosen;
                }
            }
            RrCounter::Key => {
                if let Some(counter) = self.keys.get_mut(usize::from(key)) {
                    if !counter.used && self.dirty_keys.len() < self.dirty_keys.capacity() {
                        self.dirty_keys.push(key);
                    }
                    counter.used = true;
                    if rr.random && rr.no_repeat {
                        counter.pending = chosen;
                    }
                }
            }
            RrCounter::Group => {
                if let Some(counter) = self.groups.get_mut(group as usize) {
                    if !counter.used && self.dirty_groups.len() < self.dirty_groups.capacity() {
                        self.dirty_groups.push(group);
                    }
                    counter.used = true;
                    if rr.random && rr.no_repeat {
                        counter.pending = chosen;
                    }
                }
            }
        }
    }

    /// Steps every counter a note-on read, once. The global counter is
    /// Kontakt's: it steps on every note-on, matched or not.
    pub fn advance(&mut self) {
        let step = |counter: &mut Counter| {
            counter.used = false;
            counter.count = counter.count.wrapping_add(1);
            if let Some(s) = counter.pending.take() {
                counter.last_random = Some(s);
            }
        };
        step(&mut self.global);
        for k in self.dirty_keys.drain(..) {
            if let Some(counter) = self.keys.get_mut(usize::from(k))
                && counter.used
            {
                step(counter);
            }
        }
        for g in self.dirty_groups.drain(..) {
            if let Some(counter) = self.groups.get_mut(g as usize)
                && counter.used
            {
                step(counter);
            }
        }
    }

    /// The value a crossfade or range reads for a note.
    pub fn control(&self, control: Control, channel: u8, velocity: u8, key: u8) -> u8 {
        match control {
            Control::Velocity => velocity,
            Control::Key => key,
            Control::Cc(n) => self.cc(channel, n),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn group_round_robin_steps_once_per_attack_and_reuses_on_release() {
        let mut plan = Plan::new(Vec::new(), 4);
        plan.groups.resize_with(3, kontra_plan::Group::standard);
        let mut state = Behaviour::new(&plan);
        let rr = RoundRobin {
            counter: RrCounter::Group,
            position: 0,
            length: 3,
            random: false,
            no_repeat: false,
            release_redraws: false,
        };
        let draw = state.draw(60);
        let rule = [(Join::And, Atom::RoundRobin(rr))];
        for _ in 0..4 {
            assert!(state.starts_with_atoms(2, &rule, (0, 60, 0), draw, Step::Advance));
        }
        state.advance();
        let step = |group, when| state.round_robin_step(&rr, group, 60, draw, when);
        assert_eq!(step(2, Step::Advance), Some(1));
        assert_eq!(step(2, Step::Reuse { release_random: 0 }), Some(0));
        assert_eq!(step(1, Step::Advance), Some(0));
        assert_eq!(step(3, Step::Advance), None);
    }

    /// The random modulation sources' per-note value covers 0..1 evenly and
    /// does not follow the round-robin draw it is derived from.
    #[test]
    fn note_random_spans_the_unit_range() {
        let units: Vec<f32> = (0..4096u32)
            .map(|i| {
                RrDraw {
                    random: i.wrapping_mul(0x9E37_79B9),
                    ..RrDraw::default()
                }
                .unit()
            })
            .collect();
        assert!(units.iter().all(|u| (0.0..1.0).contains(u)));
        let mean = units.iter().sum::<f32>() / units.len() as f32;
        assert!((mean - 0.5).abs() < 0.02, "mean {mean}");
        for quarter in 0..4 {
            let lo = quarter as f32 / 4.0;
            let n = units
                .iter()
                .filter(|u| (lo..lo + 0.25).contains(*u))
                .count();
            assert!((900..1150).contains(&n), "quarter {quarter}: {n}");
        }
        let low_rr = |i: u32| i.wrapping_mul(0x9E37_79B9).is_multiple_of(2);
        let even = (0..4096u32)
            .filter(|&i| low_rr(i))
            .map(|i| units[i as usize])
            .sum::<f32>()
            / 2048.0;
        assert!((even - 0.5).abs() < 0.03, "even-step mean {even}");
    }
}
