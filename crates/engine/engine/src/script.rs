//! The script host. Callbacks run at their sample and act on notes through
//! [`Action`]s. The event of a note callback, and the notes it plays, start
//! when the callback returns or first waits; `wait` resumes through the queue.

use kontra_events::HostNote;
use kontra_plan::files::{ArrayKind, FileRequest};
use kontra_time::SampleTime;
use kontra_vm::{Action, HostApi, HostCall, HostValue, Text, event};
use kontra_voice::{FadeCurve, FadeTarget};

use crate::ledger::{Note, NoteRef, Origin, Releases};
use crate::queue::{Exit, Work};
use crate::{Engine, EnginePar};

pub(crate) use kontra_ledger::running::{CallbackContext, CallbackFrame, Kind, Running};
pub use kontra_plan::{
    Callbacks, CcLink, Controls, KnobModPlan, LookPars, ParLaw, ParRead, ParWrite, ScriptPlan,
};

/// KSP's `$NI_NOT_FOUND`, what the `get_*_idx` lookups answer for a miss
/// (measured on the oracle: `probes/ni_not_found.lua`).
const NOT_FOUND: i32 = -100;

/// Uniform conversion from Rust host handler return types into [`HostValue`].
pub(crate) trait IntoHostValue {
    fn into_host(self) -> HostValue;
}

macro_rules! impl_into_host {
    ($( $ty:ty => |$v:ident| $conv:expr ),* $(,)?) => {
        $( impl IntoHostValue for $ty { #[inline] fn into_host(self) -> HostValue { let $v = self; $conv } } )*
    };
}

impl_into_host! {
    () => |_v| HostValue::Nothing,
    i32 => |v| HostValue::Int(v),
    bool => |v| HostValue::Int(i32::from(v)),
    u32 => |v| HostValue::Int(v as i32),
    usize => |v| HostValue::Int(v as i32),
    u8 => |v| HostValue::Int(i32::from(v)),
    i8 => |v| HostValue::Int(i32::from(v)),
    f64 => |v| HostValue::Real(v),
    HostValue => |v| v,
}

/// Writes `text` into the host call's output slot and returns [`HostValue::Text`].
#[inline]
pub(crate) fn text_val(out: &mut Text, text: Text) -> HostValue {
    *out = text;
    HostValue::Text
}

/// Declarative action dispatcher that converts each arm's return value via [`IntoHostValue`].
macro_rules! host_dispatch {
    ($action:expr, { $( $pat:pat $(if $guard:expr)? => $body:expr ),* $(,)? }) => {
        match $action {
            $( $pat $(if $guard)? => $crate::script::IntoHostValue::into_host($body), )*
        }
    };
    (opt $action:expr, { $( $pat:pat $(if $guard:expr)? => $body:expr ),* $(,)? }) => {
        match $action {
            $( $pat $(if $guard)? => Some($crate::script::IntoHostValue::into_host($body)), )*
            _ => None,
        }
    };
}
pub(crate) use host_dispatch;

pub(crate) fn micros_to_frames(micros: i64, rate: u32) -> u64 {
    (micros.max(0) as u128 * u128::from(rate) / 1_000_000) as u64
}

/// Resolves a `find_*` (miss -> 0) vs `get_*_idx` (miss -> `$NI_NOT_FOUND`) lookup.
#[inline]
fn lookup_idx(found: Option<i32>, is_find: bool) -> i32 {
    found.unwrap_or(if is_find { 0 } else { NOT_FOUND })
}

impl Engine {
    /// Default skeleton for a [`FileRequest`] from the currently running script slot.
    pub(crate) fn base_file_request(&self) -> FileRequest {
        FileRequest {
            slot: self.running.slot,
            id: 0,
            base: 0,
            len: 0,
            kind: ArrayKind::Int,
            path: Text::EMPTY,
            name: Text::EMPTY,
            save: false,
            midi: None,
            detect: None,
            navigate: None,
        }
    }

    /// Records `action` as unhandled when `ok` is false.
    #[inline]
    fn or_unhandled(&mut self, action: Action, ok: bool) {
        if !ok {
            self.count_unhandled(action);
        }
    }

    /// One field of the wall clock (`$NI_DATE_*`, `$NI_TIME_*`), UTC.
    fn wall_field(&self, action: Action) -> i32 {
        let secs =
            self.wall_start + i64::try_from(self.now.0 / u64::from(self.rate.max(1))).unwrap_or(0);
        let (days, of_day) = (secs.div_euclid(86_400), secs.rem_euclid(86_400));
        // Civil date from days since 1970-01-01 (Hinnant's days_from_civil, inverted).
        let z = days + 719_468;
        let era = z.div_euclid(146_097);
        let doe = z.rem_euclid(146_097);
        let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
        let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
        let mp = (5 * doy + 2) / 153;
        let day = doy - (153 * mp + 2) / 5 + 1;
        let month = if mp < 10 { mp + 3 } else { mp - 9 };
        let year = yoe + era * 400 + i64::from(month <= 2);
        let v = match action {
            Action::DateYear => year,
            Action::DateMonth => month,
            Action::DateDay => day,
            Action::TimeHour => of_day / 3_600,
            Action::TimeMinute => of_day % 3_600 / 60,
            _ => of_day % 60,
        };
        i32::try_from(v).unwrap_or(0)
    }

    /// `work` in `frames` from now, counted when the queue is full.
    fn later(&mut self, frames: u64, work: Work) {
        if !self.queue.push(SampleTime(self.now.0 + frames), work) {
            self.stats.events_refused += 1;
        }
    }

    /// Fills `out` with the notes an event argument addresses.
    fn targets(&self, id: i32, out: &mut Vec<NoteRef>) {
        out.clear();
        if id == event::ALL {
            self.notes.select(out, |_| true);
        } else if id & event::BY_MARKS != 0 && id > 0 {
            let marks = (id & !event::BY_MARKS) as u32;
            self.notes.select(out, |n| n.marks & marks != 0);
        } else if let Some(note) =
            NoteRef::from_event_id(id).filter(|&n| self.notes.get(n).is_some())
        {
            out.push(note);
        }
    }

    /// Coalesces pending note writes (`refresh_later`) and moved modulator
    /// routes (`routes_moved`) into at most ONE pass over live voices.
    pub(crate) fn flush_all_refreshes(&mut self) {
        if self.refresh_later.is_empty() {
            if self.routes_moved.is_some() {
                self.refresh_moved_routes();
            }
            return;
        }
        let moved = self.routes_moved.take();
        if matches!(moved, Some((_, true))) {
            self.refresh_later.clear();
            self.refresh_all(None);
            return;
        }
        if moved.is_none() && self.refresh_later.len() == 1 {
            let target = self.refresh_later.first().copied();
            self.refresh_later.clear();
            self.refresh_voices(None, |slot, _| slot.note == target);
            return;
        }
        let moved_group = moved.map(|(group, _)| group);
        let notes = std::mem::take(&mut self.refresh_later);
        // Zero-alloc O(1) bitset for up to 1,024 note slots; falls back to
        // linear scan only for slot indices >= 1024.
        let mut bits = [0u64; 16];
        let mut overflow = false;
        for &note in &notes {
            let slot = note.slot();
            if let Some(word) = bits.get_mut(slot >> 6) {
                *word |= 1u64 << (slot & 63);
            } else {
                overflow = true;
            }
        }
        self.refresh_voices(None, |slot, z| {
            if moved_group == Some(z.group as usize) {
                return true;
            }
            let Some(n) = slot.note else {
                return false;
            };
            let idx = n.slot();
            if let Some(&word) = bits.get(idx >> 6) {
                (word >> (idx & 63)) & 1 != 0
            } else {
                overflow && notes.contains(&n)
            }
        });
        self.refresh_later = notes;
        self.refresh_later.clear();
    }

    #[inline]
    fn mark_refresh(&mut self, note: NoteRef) {
        if matches!(self.routes_moved, Some((_, true))) {
            return;
        }
        if !self.refresh_later.contains(&note) {
            if self.refresh_later.len() < self.refresh_later.capacity() {
                self.refresh_later.push(note);
            } else {
                // Overflowed the 64-note dirty list: promote to a single
                // coalesced `refresh_all` pass instead of scanning all voices
                // per overflowing note.
                self.routes_moved = Some((0, true));
            }
        }
    }

    /// Applies `f` to every addressed note, then refreshes the sounding ones
    /// (coalesced at the end of the callback chain).
    pub(crate) fn each(&mut self, id: i32, mut f: impl FnMut(&mut Note)) {
        if id != event::ALL && !(id > 0 && id & event::BY_MARKS != 0) {
            if let Some(note) = NoteRef::from_event_id(id)
                && let Some(n) = self.notes.get_mut(note)
            {
                f(n);
                if n.started {
                    self.mark_refresh(note);
                }
            }
            return;
        }
        let mut hits = std::mem::take(&mut self.targets_scratch);
        self.targets(id, &mut hits);
        if id == event::ALL {
            let mut any_started = false;
            for &note in &hits {
                if let Some(n) = self.notes.get_mut(note) {
                    f(n);
                    any_started |= n.started;
                }
            }
            if any_started {
                self.routes_moved = Some((0, true));
            }
        } else {
            for &note in &hits {
                let started = if let Some(n) = self.notes.get_mut(note) {
                    f(n);
                    n.started
                } else {
                    false
                };
                if started {
                    self.mark_refresh(note);
                }
            }
        }
        self.targets_scratch = hits;
    }

    fn play_note(&mut self, key: i32, velocity: i32, offset: i32, duration: i32) -> i32 {
        let parent = self.running.event();
        let parent_up = parent
            .and_then(|p| self.notes.get(p))
            .is_some_and(|n| n.released);
        let in_release = self.running.is(Kind::Release);
        // A `-1` note started after its parent's key is already up (e.g. from
        // a wait in `on note`) has nothing left to end it, so it is refused,
        // as Kontakt does (play_note returns 0). A release callback is exempt.
        if duration == -1 && parent_up && !in_release {
            self.stats.notes_refused += 1;
            return 0;
        }
        let key = key.clamp(0, 127) as u8;
        let host = parent.and_then(|p| self.notes.get(p)).map_or(
            HostNote {
                port: 0,
                channel: 0,
                key,
                id: -1,
                clap: false,
            },
            |n| n.host,
        );
        let draw = self.behaviour.draw(key);
        let mut note = Note::new(
            HostNote { key, ..host },
            f64::from(velocity.clamp(1, 127)) / 127.0,
            0.0,
            self.now,
            draw,
        );
        note.offset = offset.max(0) as u32;
        // -1 ends with the note that started the callback; 0 plays the whole
        // sample; a positive duration is a note-off after that long.
        let ending = in_release || parent_up;
        note.releases = match (ending, duration > 0) {
            (false, _) => Releases::OnRelease,
            (true, false) => Releases::AtStart,
            (true, true) => Releases::Never,
        };
        note.origin = match (duration, parent) {
            (-1, Some(p)) if !ending => Origin::Child(p),
            _ => Origin::Script,
        };
        let Some(r) = self.admit(note) else {
            self.stats.notes_refused += 1;
            return 0;
        };
        match parent {
            Some(p) => self.masks.copy(p.slot(), r.slot()),
            None => self.masks.copy(self.active_mask_slot(), r.slot()),
        }
        self.hear(r, key);
        if duration > 0 {
            let at = SampleTime(self.now.0 + micros_to_frames(i64::from(duration), self.rate));
            self.queue_end_at(r, at);
        }
        // Only the slots after this one see the note.
        let first = self.running.slot.saturating_add(1);
        if let Some(n) = self.notes.get_mut(r) {
            n.first = first;
            n.pass = first;
        }
        if usize::from(first) == self.plan.scripts.len() {
            self.queue_start(r);
        } else if self.forward.len() < self.forward.capacity() {
            self.forward.push(r);
        } else {
            self.notes.remove(r);
            self.stats.notes_refused += 1;
            return 0;
        }
        r.event_id()
    }

    fn ignore_event(&mut self, id: i32) {
        if self.running.is(Kind::MidiIn) && (id == 0 || self.running.midi_id() == Some(id)) {
            self.running.ignore_controller = true;
            return;
        }
        if self.running.is(Kind::Release) && self.running.event().map(NoteRef::event_id) == Some(id)
        {
            self.running.ignore_release = true;
            return;
        }
        self.each(id, |n| {
            if !n.started {
                n.ignored = true;
            }
        });
    }

    fn script_note_off(&mut self, id: i32, time_offset_us: i32) {
        let player = self.running.slot + 1;
        let from_release = self.running.is(Kind::Release);
        let delay = if time_offset_us > 0 {
            micros_to_frames(i64::from(time_offset_us), self.rate)
        } else {
            0
        };
        let at = SampleTime(self.now.0.saturating_add(delay));
        if id != event::ALL && !(id > 0 && id & event::BY_MARKS != 0) {
            if let Some(note) = NoteRef::from_event_id(id)
                && let Some(n) = self.notes.get_mut(note)
            {
                n.noted_off |= from_release && n.first == player;
                self.queue_end_at(note, at);
            }
            return;
        }
        let mut hits = std::mem::take(&mut self.targets_scratch);
        self.targets(id, &mut hits);
        for &note in &hits {
            if let Some(n) = self.notes.get_mut(note) {
                n.noted_off |= from_release && n.first == player;
            }
            self.queue_end_at(note, at);
        }
        self.targets_scratch = hits;
    }

    fn event_par(&self, id: i32, par: i32) -> i32 {
        let note = NoteRef::from_event_id(id);
        let Some(n) = note.and_then(|r| self.notes.get(r)) else {
            return 0;
        };
        match par {
            event::ZONE_ID => self
                .voices
                .iter()
                .take(self.live_end)
                .filter(|s| s.note == note && s.voice.is_active())
                .filter_map(|s| self.plan.zones.get(s.zone))
                .map(|z| z.id as i32)
                .max()
                .unwrap_or(-1),
            event::PLAY_POS => self
                .voices
                .iter()
                .take(self.live_end)
                .find(|s| s.note == note && s.voice.is_active())
                .and_then(|s| Some((s, self.plan.zones.get(s.zone)?)))
                .map_or(0, |(s, z)| {
                    let frame = s.voice.sample_frame(&z.region).unwrap_or(z.region.end);
                    (frame as f64 * 1e6 / f64::from(z.sample_rate.max(1))) as i32
                }),
            0..=event::CUSTOM_LAST => n.custom.get(par as usize).copied().unwrap_or(0),
            event::VOLUME => n.script_volume,
            event::TUNE => n.script_tune,
            event::PAN => n.script_pan,
            event::NOTE => i32::from(n.key),
            event::VELOCITY => i32::from(n.velocity_byte),
            event::REL_VELOCITY => (n.release_velocity * 127.0).round() as i32,
            event::MIDI_CHANNEL => i32::from(n.host.port_channel()),
            event::ZONE_SLOT => n.zone_slot,
            event::START_OFFSET => i32::try_from(n.offset).unwrap_or(i32::MAX),
            event::MPE_PITCH => (n.expression_tune * 100_000.0).round() as i32,
            event::MPE_PRESSURE => {
                (n.expression_pressure.unwrap_or(0.0) * 1_000_000.0).round() as i32
            }
            event::MPE_SLIDE => {
                (n.expression_brightness.unwrap_or(0.0) * 1_000_000.0).round() as i32
            }
            event::OUTPUT_TYPE => i32::from(n.output_type),
            event::OUTPUT_INDEX => n.output_index,
            event::SOURCE => match n.origin {
                Origin::Host => -1,
                Origin::Child(_) | Origin::Script => i32::from(n.first) - 1,
            },
            _ => 0,
        }
    }

    fn set_event_par(&mut self, id: i32, par: i32, value: i32) {
        self.each(id, |n| match par {
            0..=event::CUSTOM_LAST => {
                if let Some(c) = n.custom.get_mut(par as usize) {
                    *c = value;
                }
            }
            event::VOLUME => {
                n.slot_volume.fill(0);
                n.script_volume = value.clamp(-200_000, 200_000);
            }
            event::TUNE => {
                n.slot_tune.fill(0);
                n.script_tune = value.clamp(-12_000_000, 12_000_000);
            }
            event::PAN => {
                n.slot_pan.fill(0);
                n.script_pan = value.clamp(-1000, 1000);
            }
            event::NOTE if !n.started => n.key = value.clamp(0, 127) as u8,
            event::ZONE_SLOT if !n.started => n.zone_slot = value,
            event::START_OFFSET if !n.started => n.offset = value.max(0).unsigned_abs(),
            event::MPE_PITCH => {
                n.expression_tune = f64::from(value.clamp(-12_000_000, 12_000_000)) / 100_000.0;
            }
            event::MPE_PRESSURE => {
                n.expression_pressure = Some(value.clamp(0, 1_000_000) as f32 / 1e6);
            }
            event::MPE_SLIDE => {
                n.expression_brightness = Some(value.clamp(0, 1_000_000) as f32 / 1e6);
            }
            event::MIDI_CHANNEL => {
                let ch = value.clamp(0, 63) as u8;
                n.host.port = ch / 16;
                n.host.channel = ch % 16;
            }
            event::REL_VELOCITY => n.release_velocity = value.clamp(0, 127) as f32 / 127.0,
            event::VELOCITY if !n.started => {
                n.velocity_byte = value.clamp(1, 127) as u8;
                n.velocity = f64::from(n.velocity_byte) / 127.0;
            }
            _ => {}
        });
    }

    fn set_group(&mut self, id: i32, group: i32, allowed: bool) {
        if id != event::ALL && !(id > 0 && id & event::BY_MARKS != 0) {
            if let Some(note) = NoteRef::from_event_id(id)
                && self.notes.get(note).is_some()
            {
                self.masks.set(note.slot(), group, allowed);
            }
            return;
        }
        let mut hits = std::mem::take(&mut self.targets_scratch);
        self.targets(id, &mut hits);
        for &note in &hits {
            self.masks.set(note.slot(), group, allowed);
        }
        self.targets_scratch = hits;
    }

    fn key_down(&self, key: i32) -> bool {
        self.notes
            .any(|n| n.origin == Origin::Host && i32::from(n.host.key) == key && !n.is_up())
    }

    fn key_down_oct(&self, pc: i32) -> bool {
        (0..12).contains(&pc)
            && self
                .notes
                .any(|n| n.origin == Origin::Host && !n.is_up() && i32::from(n.host.key) % 12 == pc)
    }

    fn pitch_bend_int(&self) -> i32 {
        (self.behaviour.bend(self.behaviour.channel) * 8192.0)
            .round()
            .clamp(-8192.0, 8191.0) as i32
    }

    fn send_rpn(&mut self, nrpn: bool, address: i32, value: i32) {
        let (addr, val) = (
            address.clamp(0, 16_383) as u16,
            value.clamp(0, 16_383) as u16,
        );
        let (hi, lo) = if nrpn { (99u8, 98u8) } else { (101u8, 100u8) };
        let ch = self.behaviour.channel;
        let msgs = [
            (hi, ((addr >> 7) & 0x7F) as u8),
            (lo, (addr & 0x7F) as u8),
            (6u8, ((val >> 7) & 0x7F) as u8),
            (38u8, (val & 0x7F) as u8),
        ];
        if let Some(ccs) = self.cc_values.get_mut(usize::from(ch)) {
            for (cc, v) in msgs {
                if let Some(slot) = ccs.get_mut(usize::from(cc)) {
                    *slot = v;
                }
            }
        }
        if let Some(active) = self.rpn_nrpn.get_mut(usize::from(ch)) {
            *active = Some(nrpn);
        }
        for (cc, v) in msgs {
            self.set_midi([0xB0, ch.min(63), cc, v]);
        }
    }

    /// The value sent every event for "from script" modulator `index`; 0 until sent.
    pub(crate) fn script_mod(&self, index: u16) -> i32 {
        crate::ledger::ramp_at(&self.script_mods, index, self.now).unwrap_or(0)
    }

    /// Sets a program macro modulation channel (`ir::Source::Macro(macro_id)`) immediately
    /// on the audio thread (zero allocations).
    pub fn set_macro(&mut self, macro_id: u16, value: f32) {
        let Some(index) = crate::ir::Source::Macro(macro_id).script_channel() else {
            return;
        };
        let scaled = (f64::from(value) * 1_000_000.0)
            .round()
            .clamp(f64::from(i32::MIN), f64::from(i32::MAX)) as i32;
        let now = self.now;
        let from = self.script_mod(index);
        crate::ledger::set_ramp(&mut self.script_mods, index, scaled, now, 0, from);
    }

    /// Current physical value of program macro `macro_id` (`0.0` until set).
    #[must_use]
    pub fn macro_value(&self, macro_id: u16) -> f32 {
        let Some(index) = crate::ir::Source::Macro(macro_id).script_channel() else {
            return 0.0;
        };
        self.script_mod(index) as f32 / 1_000_000.0
    }

    fn random(&mut self, low: i32, high: i32) -> i32 {
        let (low, high) = (low.min(high), low.max(high));
        let span = (i64::from(high) - i64::from(low) + 1) as u64;
        (i64::from(low) + (u64::from(self.behaviour.random()) % span) as i64) as i32
    }

    fn handle_set_engine_par(&mut self, int: impl Fn(usize) -> i32) -> i32 {
        let par = self.engine_par(int(0));
        let swap = matches!(par, Some(EnginePar::SlotKind | EnginePar::EffectSubtype));
        let set = self.set_engine_par(int(0), int(1), int(2), int(3), int(4));
        let subtype = par == Some(EnginePar::EffectSubtype);
        let loaded = (swap && !set)
            .then(|| self.load_type(int(1), subtype, int(2), int(3), int(4)))
            .flatten();
        if set {
            if par.is_some_and(|p| p.role() == crate::ir::ParRole::HeldOnly) {
                self.count_par([int(0), int(2), int(3), int(4)]);
            }
        } else if loaded.is_none()
            && !self
                .script()
                .is_some_and(|s| !s.module_pars.takes(int(0), int(1)))
            && !self.absent(int(0), int(2), int(3), int(4))
        {
            self.count_unhandled(Action::SetEnginePar);
            self.count_par([int(0), int(2), int(3), int(4)]);
        }
        match loaded {
            Some(answer) => answer,
            None if swap && !self.building && !self.running.is(Kind::Init) => {
                self.start_async(Exit::from(set))
            }
            None => -1,
        }
    }

    fn handle_lfo_set(&mut self, int: impl Fn(usize) -> i32) {
        use crate::ir::{Attractor, Clock, Rate, Wave};
        let [a, b, c, step, scale] = [3, 4, 5, 6, 7].map(|i| {
            let v = f32::from_bits(int(i) as u32);
            if v.is_finite() { v } else { 0.0 }
        });
        let chaos = |attractor| Wave::Chaos {
            attractor,
            step,
            scale,
        };
        let wave = match int(2) {
            0 => Some(Wave::Sine),
            1 => Some(Wave::Triangle),
            2 => Some(Wave::Saw),
            3 => Some(Wave::Ramp),
            4 => Some(Wave::Square { width: a }),
            5 => Some(Wave::Random),
            6 => Some(chaos(Attractor::Lorenz {
                sigma: a,
                rho: b,
                beta: c,
            })),
            7 => Some(chaos(Attractor::Rossler { a, b, c })),
            _ => None,
        };
        let speed = int(9) as f32 / 1e6;
        let rate = match int(8) {
            0 => Some(Rate::Hz(speed)),
            1 => Some(Rate::Beats(speed)),
            _ => None,
        };
        let clock = match int(10) {
            0 => Some(Clock::Free),
            1 => Some(Clock::Voice),
            _ => None,
        };
        let ok = self.set_lfo(int(0), int(1), wave, rate, clock);
        self.or_unhandled(Action::LfoSet, ok);
    }

    fn handle_change_level(&mut self, action: Action, int: impl Fn(usize) -> i32) {
        let (value, mode, slot) = (int(1), int(2), usize::from(self.running.slot).min(4));
        self.each(int(0), |n| {
            let (field, slots) = match action {
                Action::ChangeTune => (&mut n.script_tune, &mut n.slot_tune),
                Action::ChangeVol => (&mut n.script_volume, &mut n.slot_volume),
                _ => (&mut n.script_pan, &mut n.slot_pan),
            };
            let prev = slots.get(slot).copied().unwrap_or(0);
            if mode != 1 && mode != 2 {
                slots.fill(0);
            }
            if let Some(s) = slots.get_mut(slot) {
                *s = if mode == 1 {
                    s.saturating_add(value)
                } else {
                    value
                };
            }
            *field = match mode {
                1 => field.saturating_add(value),
                2 => field.saturating_sub(prev).saturating_add(value),
                _ => value,
            };
            n.script_volume = n.script_volume.clamp(-200_000, 200_000);
            n.script_tune = n.script_tune.clamp(-12_000_000, 12_000_000);
            n.script_pan = n.script_pan.clamp(-1000, 1000);
        });
    }

    /// Counts a call the engine does not carry.
    pub(crate) fn count_unhandled(&mut self, action: Action) {
        self.stats.actions_unhandled += 1;
        if let Some(n) = self.unhandled.get_mut(usize::from(action.id())) {
            *n += 1;
        }
    }

    /// Counts an engine-parameter address left unanswered (par, group, slot,
    /// generic), in the first free entry when it is new; none when full.
    fn count_par(&mut self, address: [i32; 4]) {
        let entry = self
            .unanswered_pars
            .iter()
            .position(|(a, n)| *n == 0 || *a == address);
        if let Some((a, n)) = entry.and_then(|i| self.unanswered_pars.get_mut(i)) {
            *a = address;
            *n += 1;
        }
    }
}

impl Engine {
    pub(crate) fn groups_fast(&self) -> i64 {
        #[cfg(feature = "trace")]
        if self.trace.is_some() {
            return -1;
        }
        self.masks.groups as i64
    }

    /// Reads `get_event_par_arr(event_id, parameter, index)` with live-note and bounds checks.
    pub(crate) fn get_event_par_arr(&self, event_id: i32, par: i32, index: i32) -> i32 {
        match par {
            event::ALLOW_GROUP => {
                let live =
                    NoteRef::from_event_id(event_id).filter(|&r| self.notes.get(r).is_some());
                let group = usize::try_from(index)
                    .ok()
                    .filter(|&g| g < self.masks.groups);
                i32::from(
                    live.zip(group)
                        .is_some_and(|(r, g)| self.masks.allows(r.slot(), g as u32)),
                )
            }
            event::CUSTOM => {
                let note = NoteRef::from_event_id(event_id).and_then(|r| self.notes.get(r));
                note.zip(usize::try_from(index).ok())
                    .map_or(0, |(n, i)| n.custom.get(i).copied().unwrap_or(0))
            }
            event::MOD_VALUE | event::MOD_VALUE_EX => {
                let note = NoteRef::from_event_id(event_id).and_then(|r| self.notes.get(r));
                note.zip(u16::try_from(index).ok()).map_or(0, |(n, i)| {
                    n.mod_value(i, self.now)
                        .unwrap_or_else(|| self.script_mod(i))
                })
            }
            _ => 0,
        }
    }

    /// Hot zero-side-effect integer queries answered directly without
    /// `Text::EMPTY` stack-zeroing, `HostCall` setup, or the 5 sub-handlers.
    /// A traced engine records every call, so it takes the general path.
    pub(crate) fn query_fast(&mut self, action: Action, ints: &[i64]) -> Option<i32> {
        #[cfg(feature = "trace")]
        if self.trace.is_some() {
            return None;
        }
        let int = |i: usize| ints.get(i).map_or(0, |&v| v as i32);
        let value = match action {
            Action::NumGroups => self.masks.groups as i32,
            Action::KeyDown => {
                if self.keys_down.0 != self.notes.version() {
                    let mut mask = 0u128;
                    for (_, n) in self.notes.live() {
                        if n.origin == Origin::Host && !n.is_up() && n.host.key < 128 {
                            mask |= 1 << n.host.key;
                        }
                    }
                    self.keys_down = (self.notes.version(), mask);
                }
                let key = ints.first().map_or(-1, |&v| v as i32);
                i32::from(
                    u32::try_from(key).is_ok_and(|k| k < 128 && self.keys_down.1 >> k & 1 == 1),
                )
            }
            Action::EventNote | Action::EventVelocity | Action::EventId | Action::NoteHeld => {
                let running = self.running.event();
                let current = running.and_then(|r| self.notes.get(r));
                match action {
                    Action::EventNote => current.map_or(0, |n| i32::from(n.key)),
                    Action::EventVelocity => current.map_or(0, |n| i32::from(n.velocity_byte)),
                    Action::NoteHeld => i32::from(current.is_some_and(|n| !n.is_up())),
                    _ => running
                        .map(NoteRef::event_id)
                        .or_else(|| self.running.midi_id())
                        .unwrap_or(0),
                }
            }
            Action::CcNum => i32::from(self.running.controller()),
            Action::CcTouched => i32::from(
                self.running.is(Kind::Controller) && int(0) == i32::from(self.running.controller()),
            ),
            Action::Cc if int(0) == i32::from(crate::midi::VCC_PITCH_BEND) => self.pitch_bend_int(),
            Action::Cc => i32::from(
                usize::try_from(int(0))
                    .ok()
                    .and_then(|i| {
                        self.cc_values
                            .get(usize::from(self.behaviour.channel))
                            .and_then(|ch| ch.get(i))
                    })
                    .copied()
                    .unwrap_or(0),
            ),
            Action::GetEventPar => {
                if self.running.is(Kind::MidiIn)
                    && (int(0) == 0 || self.running.midi_id() == Some(int(0)))
                    && let Some(at) = midi_par(int(1))
                {
                    i32::from(self.running.midi().get(at).copied().unwrap_or(0))
                } else {
                    self.event_par(int(0), int(1))
                }
            }
            Action::GetEventParArr => self.get_event_par_arr(int(0), int(1), int(2)),
            Action::GetEventMark => {
                let marks = NoteRef::from_event_id(int(0))
                    .and_then(|r| self.notes.get(r))
                    .map_or(0, |n| n.marks);
                i32::from(marks & int(1) as u32 != 0)
            }
            Action::ByMarks => event::BY_MARKS | (int(0) & !event::BY_MARKS),
            Action::SignalType => i32::from(self.running.signal()),
            Action::CurrentScriptSlot => i32::from(self.running.slot),
            Action::MidiChannel if self.running.is(Kind::MidiIn) => {
                i32::from(self.running.midi().get(1).copied().unwrap_or(0))
            }
            Action::MidiChannel
                if self.running.is(Kind::Controller) || self.running.is(Kind::PolyAt) =>
            {
                i32::from(self.behaviour.channel)
            }
            Action::MidiChannel => self
                .running
                .event()
                .and_then(|r| self.notes.get(r))
                .map_or(0, |n| i32::from(n.host.port_channel())),
            Action::CallbackType => i32::from(self.running.callback_type()),
            Action::UiIdVar => self.running.ui(),
            Action::CallbackId => self.running.callback_id as i32,
            Action::EventParAt => self
                .running
                .event()
                .and_then(|r| self.notes.get(r))
                .and_then(|n| n.custom.get(usize::try_from(int(0)).ok()?).copied())
                .unwrap_or(0),
            Action::NumZones => self.plan.zones.len() as i32,
            Action::NumOutputChannels => i32::from(crate::Plan::STEMS),
            Action::EngineUptime => (self.now.0 * 1000 / u64::from(self.rate)) as i32,
            Action::PlayedVoicesInst | Action::PlayedVoicesTotal => self.active_voices() as i32,
            Action::GetPurgeState => {
                i32::from(self.groups.get(int(0) as usize).is_some_and(|g| !g.purged))
            }
            Action::SetEventParArr if int(1) == event::ALLOW_GROUP => {
                self.set_group(int(0), int(3), int(2) != 0);
                0
            }
            Action::AllowGroup | Action::DisallowGroup => {
                let mask_slot = self.active_mask_slot();
                self.masks
                    .set(mask_slot, int(0), action == Action::AllowGroup);
                0
            }
            _ => return None,
        };
        if let Some(n) = self.called.get_mut(usize::from(action.id())) {
            *n += 1;
        }
        Some(value)
    }
}

/// Rack-level bridge for `.nkm` multi-script `*_m` engine parameter commands.
/// Routes `set_engine_par_m` / `get_engine_par_m` / `get_engine_par_disp_m`
/// directly to real rack parts, buses, and auxes with zero allocations.
pub trait MultiBridge {
    fn set_engine_par_m(
        &mut self,
        script: Option<&crate::ScriptPlan>,
        par: crate::EnginePar,
        value: i32,
        slot: i32,
        generic: i32,
        target: i32,
    ) -> bool;

    fn get_engine_par_m(
        &mut self,
        script: Option<&crate::ScriptPlan>,
        par: crate::EnginePar,
        slot: i32,
        generic: i32,
        target: i32,
    ) -> Option<i32>;

    fn get_engine_par_disp_m(
        &mut self,
        script: Option<&crate::ScriptPlan>,
        par: crate::EnginePar,
        slot: i32,
        generic: i32,
        target: i32,
        out: &mut Text,
    ) -> bool;
}

/// Safe scoped [`HostApi`] adapter pairing an [`Engine`] with an optional [`MultiBridge`].
pub(crate) struct EngineHost<'a, 'b, 'c> {
    pub(crate) engine: &'a mut Engine,
    pub(crate) bridge: Option<&'b mut (dyn MultiBridge + 'c)>,
}

impl HostApi for EngineHost<'_, '_, '_> {
    fn group_run(&mut self, id: i32, first: u32, count: u8, allow: bool) -> bool {
        #[cfg(feature = "trace")]
        if self.engine.trace.is_some() {
            return false;
        }
        if id <= 0 || id & event::BY_MARKS != 0 {
            return false;
        }
        let Some(note) = NoteRef::from_event_id(id) else {
            return false;
        };
        if self.engine.notes.get(note).is_none() {
            return false;
        }
        if let Some(n) = self
            .engine
            .called
            .get_mut(usize::from(Action::SetEventParArr.id()))
        {
            *n += u32::from(count);
        }
        self.engine
            .masks
            .set_run(note.slot(), first as usize, usize::from(count), allow);
        true
    }

    fn groups(&self) -> i64 {
        self.engine.groups_fast()
    }

    fn query(&mut self, action: Action, ints: &[i64]) -> Option<i32> {
        self.engine.query_fast(action, ints)
    }

    fn call(&mut self, call: HostCall<'_>) -> HostValue {
        self.engine
            .call_with_bridge(call, self.bridge.as_deref_mut())
    }
}

impl Engine {
    /// Active group-mask row: the running note's slot, or the current non-note
    /// callback's per-coroutine mask row (falling back to `cb_mask_slot`).
    #[inline]
    pub(crate) fn active_mask_slot(&self) -> usize {
        self.running.event().map_or(
            if self.running.mask_slot != usize::MAX {
                self.running.mask_slot
            } else {
                self.cb_mask_slot
            },
            NoteRef::slot,
        )
    }

    /// Dense count of allowed groups for `num_elements(%GROUPS_AFFECTED)`.
    pub(crate) fn affected_group_count(&self) -> i32 {
        let slot = self.active_mask_slot();
        (0..self.masks.groups)
            .filter(|&g| self.masks.allows(slot, g as u32))
            .count() as i32
    }

    /// Dense `index`-th allowed group ID for `%GROUPS_AFFECTED[index]`.
    pub(crate) fn affected_group_at(&self, index: i32) -> i32 {
        let Ok(idx) = usize::try_from(index) else {
            return 0;
        };
        let slot = self.active_mask_slot();
        (0..self.masks.groups)
            .filter(|&g| self.masks.allows(slot, g as u32))
            .nth(idx)
            .map_or(0, |g| g as i32)
    }

    /// Active global scale bitmask rotated by `set_global_key` and selected by `set_global_scale`.
    #[must_use]
    pub fn active_global_scale_bits(&self) -> u16 {
        let idx = usize::try_from(self.global_scale).unwrap_or(0);
        let base = crate::runtime::scale_bits(idx);
        crate::runtime::rotate_scale_bits(base, self.global_key)
    }

    /// Whether MIDI note `key` belongs to the active global key/scale.
    #[must_use]
    pub fn note_in_global_scale(&self, key: u8) -> bool {
        let pc = key % 12;
        (self.active_global_scale_bits() >> pc) & 1 != 0
    }

    /// Dynamic BPM-aware `wait_ticks(ticks)` handler.
    fn handle_wait_ticks(&mut self, ticks: i32) -> HostValue {
        if ticks <= 0 {
            return HostValue::Nothing;
        }
        let Some(co) = self.running_co else {
            // Fallback when invoked outside a coroutine.
            let quarter_us = 60_000_000.0 / f64::from(self.tempo).max(1.0);
            let us = (f64::from(ticks) / 960.0 * quarter_us).round().max(1.0) as u64;
            return HostValue::Wait(us);
        };
        let slot = self.running.slot;
        if let Some(pos) = self
            .tick_waits
            .iter()
            .position(|tw| tw.slot == slot && tw.co == co)
        {
            let tw = self.tick_waits.get(pos).copied();
            let Some(tw) = tw else {
                return HostValue::Nothing;
            };
            if tw.stopped || self.tick_pos + 1e-4 >= tw.target_ticks {
                self.tick_waits.swap_remove(pos);
                return HostValue::Nothing;
            }
            let rem_ticks = (tw.target_ticks - self.tick_pos).max(0.0);
            let quarter_us = 60_000_000.0 / f64::from(self.tempo).max(1.0);
            let us = (rem_ticks / 960.0 * quarter_us).round().max(1.0) as u64;
            return HostValue::Wait(us);
        }
        let target_ticks = self.tick_pos + f64::from(ticks);
        if self.tick_waits.len() < self.tick_waits.capacity() {
            self.tick_waits.push(crate::TickWait {
                slot,
                co,
                target_ticks,
                stopped: false,
            });
        }
        let quarter_us = 60_000_000.0 / f64::from(self.tempo).max(1.0);
        let us = (f64::from(ticks) / 960.0 * quarter_us).round().max(1.0) as u64;
        HostValue::Wait(us)
    }

    pub(crate) fn call_with_bridge<'b>(
        &mut self,
        mut call: HostCall<'_>,
        bridge: Option<&mut (dyn MultiBridge + 'b)>,
    ) -> HostValue {
        #[cfg(feature = "trace")]
        if let Some(trace) = &mut self.trace {
            let mut args = [0i64; 8];
            let count = call.ints.len().min(args.len());
            if let (Some(dst), Some(src)) = (args.get_mut(..count), call.ints.get(..count)) {
                dst.copy_from_slice(src);
            }
            let call_id = trace.next_action;
            trace.next_action = trace.next_action.wrapping_add(1);
            trace.push(crate::TraceEvent::Action {
                frame: self.now.0,
                slot: self.running.slot,
                callback: self.running.callback_id,
                action: call.action,
                call_id,
                args,
                len: count as u8,
                integer_count: call.ints.len(),
                text_count: call.texts.len(),
            });
            for (index, &value) in call.ints.iter().enumerate().skip(count) {
                trace.push(crate::TraceEvent::ActionInteger {
                    call_id,
                    index,
                    value,
                });
            }
            for (index, value) in call.texts.iter().enumerate() {
                trace.text(call_id, index, value.as_str());
            }
        }
        if let Some(n) = self.called.get_mut(usize::from(call.action.id())) {
            *n += 1;
        }
        // Direct dispatch in frequency order (avoids indirect fn-pointer calls).
        if let Some(value) = self
            .ui_call(&mut call)
            .or_else(|| self.runtime_call(&mut call))
            .or_else(|| self.pgs_call(&mut call))
            .or_else(|| self.midi_call(&mut call))
            .or_else(|| self.zone_call(&mut call))
        {
            return value;
        }
        let int = |i: usize| call.ints.get(i).map_or(0, |&v| v as i32);
        let text0 = || call.texts.first().copied().unwrap_or(Text::EMPTY);
        let text0_str = || call.texts.first().map_or("", Text::as_str);
        if let Some(value) = self.transport_value(call.action, int(0)) {
            return value;
        }
        let running = self.running.event();
        let current = running.and_then(|r| self.notes.get(r));
        let in_midi_par = || {
            self.running.is(Kind::MidiIn)
                && (int(0) == 0 || self.running.midi_id() == Some(int(0)))
                && midi_par(int(1)).is_some()
        };
        host_dispatch!(call.action, {
            Action::EventId => running
                .map(NoteRef::event_id)
                .or_else(|| self.running.midi_id())
                .unwrap_or(0),
            Action::EventNote => current.map_or(0, |n| n.key),
            Action::EventVelocity => current.map_or(0, |n| n.velocity_byte),
            Action::CcNum => self.running.controller(),
            Action::RpnAddress => self.rpn(false),
            Action::RpnValue => self.rpn(true),
            Action::CcTouched => {
                self.running.is(Kind::Controller) && int(0) == i32::from(self.running.controller())
            },
            // `%CC[128]` and `$PITCH_BEND` read the bend, -8192..8191, on the last channel heard.
            Action::PitchBend => self.pitch_bend_int(),
            Action::Cc if int(0) == i32::from(crate::midi::VCC_PITCH_BEND) => self.pitch_bend_int(),
            Action::KeyDownOct => self.key_down_oct(int(0)),
            Action::GroupsAffected => self.affected_group_at(int(0)),
            Action::NumGroupsAffected => self.affected_group_count(),
            Action::WaitTicks => self.handle_wait_ticks(int(0)),
            Action::Cc => usize::try_from(int(0))
                .ok()
                .and_then(|i| {
                    self.cc_values
                        .get(usize::from(self.behaviour.channel))
                        .and_then(|ch| ch.get(i))
                })
                .copied()
                .unwrap_or(0),
            Action::KeyDown => self.key_down(int(0)),
            Action::EngineUptime => (self.now.0 * 1000 / u64::from(self.rate)) as i32,
            Action::EngineMs => self.now.0 as f64 * 1000.0 / f64::from(self.rate),
            Action::NumGroups => self.masks.groups,
            Action::DateYear
            | Action::DateMonth
            | Action::DateDay
            | Action::TimeHour
            | Action::TimeMinute
            | Action::TimeSecond => self.wall_field(call.action),
            Action::Random => self.random(int(0), int(1)),
            Action::GroupVolume | Action::GroupPan | Action::GroupTune => {
                self.set_group_level(call.action, int(0), int(1))
            },
            Action::RouteAmount => self.set_route_amount(int(0), int(1)),
            Action::EffectBypass => self.set_effect_bypass(int(0), int(1), int(2), int(3) != 0),
            Action::EffectField => {
                self.set_effect_field(int(0), int(1), int(2), int(3), int(4) as f32 / 1000.0)
            },
            Action::EffectKnob => {
                let value = f32::from_bits(call.ints.get(4).copied().unwrap_or(0) as u32);
                if value.is_finite() {
                    self.set_placed_knob(int(0), int(1), int(2), int(3), value);
                }
            },
            Action::EffectGain => {
                self.set_effect_gain(int(0), int(1), int(2), int(3) as f32 / 1e6)
            },
            Action::BusVolume => {
                let gain = match int(1) {
                    ..=-200_000 => 0.0,
                    mdb => crate::ir::common::MILLIBEL_GAIN.eval_unclamped(mdb as f32),
                };
                if let Ok(bus) = usize::try_from(int(0)) {
                    self.set_bus_gain(bus, gain);
                }
            },
            Action::Message => {
                self.last_message = text0();
                self.stats.messages += 1;
            },
            Action::IgnoreMidi | Action::IgnoreController => {
                self.running.ignore_controller = true;
            },
            Action::SetMidi => {
                let byte = |i| int(i).clamp(0, 255) as u8;
                self.set_midi([byte(1) & 0xF0, byte(0).min(63), byte(2) & 0x7F, byte(3) & 0x7F]);
            },
            Action::SetNoteController => {
                if !self.running.is(Kind::Init) {
                    self.note_controller(self.running.slot, int(0), int(1), int(2));
                }
            },
            Action::SetRpn | Action::SetNrpn => {
                self.send_rpn(call.action == Action::SetNrpn, int(0), int(1))
            },
            // In `on midi_in` the message's own fields (accepting `$EVENT_ID` or 0).
            Action::SetEventPar if in_midi_par() => {
                if let Some(at) = midi_par(int(1)) {
                    let max = if at == 3 || at == 2 { 127 } else { 255 };
                    let v = int(2).clamp(0, max) as u8;
                    if let Some(byte) = self.running.midi_mut().and_then(|m| m.get_mut(at)) {
                        *byte = if at == 0 { v & 0xF0 } else { v };
                    }
                }
            },
            Action::GetEventPar if in_midi_par() => midi_par(int(1))
                .and_then(|at| self.running.midi().get(at).copied())
                .unwrap_or(0),
            Action::IgnoreEvent => self.ignore_event(int(0)),
            Action::PlayNote => self.play_note(int(0), int(1), int(2), int(3)),
            Action::NoteOff => self.script_note_off(int(0), int(1)),
            Action::FadeOut | Action::FadeIn => {
                let (target, curve) = match call.action {
                    Action::FadeIn => (FadeTarget::In, int(2)),
                    _ if int(2) != 0 => (FadeTarget::End, int(3)),
                    _ => (FadeTarget::Hold(0.0), int(3)),
                };
                let curve = match curve {
                    1 => FadeCurve::QuarterSine,
                    2 => FadeCurve::HalfCosine,
                    3 => FadeCurve::Square,
                    4 => FadeCurve::InverseSquare,
                    _ => FadeCurve::Linear,
                };
                let frames = micros_to_frames(i64::from(int(1)), self.rate) as u32;
                let mut hits = std::mem::take(&mut self.targets_scratch);
                self.targets(int(0), &mut hits);
                self.fade_notes(&hits, frames, target, curve);
                self.targets_scratch = hits;
            },
            Action::ChangeTune | Action::ChangeVol | Action::ChangePan => {
                self.handle_change_level(call.action, int)
            },
            Action::ChangeNote | Action::ChangeVelo | Action::SetEventPar => {
                let (par, value) = match call.action {
                    Action::ChangeNote => (event::NOTE, int(1)),
                    Action::ChangeVelo => (event::VELOCITY, int(1)),
                    _ => (int(1), int(2)),
                };
                self.set_event_par(int(0), par, value);
            },
            Action::GetEventPar => self.event_par(int(0), int(1)),
            Action::SetEventParArr if int(1) == event::ALLOW_GROUP => {
                self.set_group(int(0), int(3), int(2) != 0)
            },
            Action::SetEventParArr if int(1) == event::CUSTOM => {
                if let Ok(index) = usize::try_from(int(3)) {
                    self.each(int(0), |n| {
                        if let Some(c) = n.custom.get_mut(index) {
                            *c = int(2);
                        }
                    });
                }
            },
            Action::SetEventParArr if matches!(int(1), event::MOD_VALUE | event::MOD_VALUE_EX) => {
                if let Ok(index) = u16::try_from(int(3)) {
                    let value = if int(1) == event::MOD_VALUE {
                        int(2).clamp(-1_000_000, 1_000_000)
                    } else {
                        int(2)
                    };
                    let now = self.now;
                    let frames =
                        u64::try_from(int(4)).unwrap_or(0) * u64::from(self.rate) / 1_000_000;
                    let from = self.script_mod(index);
                    if frames > 0 {
                        let end = now.0 + frames + u64::from(self.rate / 100);
                        self.ramping_until = self.ramping_until.max(end);
                    }
                    if int(0) == event::ALL {
                        crate::ledger::set_ramp(
                            &mut self.script_mods,
                            index,
                            value,
                            now,
                            frames,
                            from,
                        );
                    }
                    self.each(int(0), |n| n.set_mod_value(index, value, now, frames, from));
                }
            },
            Action::GetEventParArr => self.get_event_par_arr(int(0), int(1), int(2)),
            Action::AllowGroup | Action::DisallowGroup => {
                let mask_slot = self.active_mask_slot();
                self.masks
                    .set(mask_slot, int(0), call.action == Action::AllowGroup);
            },
            Action::SetEventMark | Action::DeleteEventMark => {
                let (mark, set) = (int(1) as u32, call.action == Action::SetEventMark);
                self.each(int(0), |n| {
                    n.marks = if set { n.marks | mark } else { n.marks & !mark };
                });
            },
            Action::GetEventMark => {
                let marks = NoteRef::from_event_id(int(0))
                    .and_then(|r| self.notes.get(r))
                    .map_or(0, |n| n.marks);
                marks & int(1) as u32 != 0
            },
            Action::ByMarks => event::BY_MARKS | (int(0) & !event::BY_MARKS),
            Action::SignalType => self.running.signal(),
            Action::SetListener | Action::ChangeListenerPar => self.set_listener(int(0), int(1)),
            Action::CurrentScriptSlot => self.running.slot,
            Action::SampleRate => self.rate,
            Action::MidiChannel if self.running.is(Kind::MidiIn) => {
                self.running.midi().get(1).copied().unwrap_or(0)
            },
            Action::MidiChannel
                if self.running.is(Kind::Controller) || self.running.is(Kind::PolyAt) =>
            {
                self.behaviour.channel
            },
            Action::MidiChannel => current.map_or(0, |n| n.host.port_channel()),
            Action::NoteHeld => current.is_some_and(|n| !n.is_up()),
            Action::PlayedVoicesInst | Action::PlayedVoicesTotal => self.active_voices(),
            Action::CallbackType => self.running.callback_type(),
            Action::UiIdVar => self.running.ui(),
            Action::ControlParIdx => self.ui.last_cell(self.running.slot),
            // During a `ui_xy` callback the pointer event type (1 down, 2 up,
            // 3 drag); otherwise the file drag type (drop 4, drag 3, else 0).
            Action::MouseEventType => if self.mouse_event_type != 0 {
                self.mouse_event_type
            } else {
                self.ui
                    .dragged(self.running.slot)
                    .map_or(0, |(drop, _)| if drop { 4 } else { 3 })
            },
            Action::MouseOverControl => self
                .ui
                .dragged(self.running.slot)
                .is_some_and(|(_, over)| over),
            Action::DndItemsAudio | Action::DndItemsMidi | Action::DndItemsArray => {
                let kind = match call.action {
                    Action::DndItemsAudio => 0,
                    Action::DndItemsMidi => 1,
                    _ => 2,
                };
                let path = usize::try_from(int(0))
                    .ok()
                    .and_then(|i| self.ui.dropped(kind).nth(i));
                text_val(call.text_out, path.copied().unwrap_or(Text::EMPTY))
            },
            Action::DndItemsCount => self.ui.dropped(u8::try_from(int(0)).unwrap_or(u8::MAX)).count(),
            Action::ResetRlsTrigCounter => self.reset_rls_trig_counter(int(0)),
            Action::CallbackId => self.running.callback_id,
            Action::EventParAt => running
                .and_then(|r| self.notes.get(r))
                .and_then(|n| n.custom.get(usize::try_from(int(0)).ok()?).copied())
                .unwrap_or(0),
            Action::NoteDuration => u8::try_from(int(0))
                .ok()
                .and_then(|key| self.notes.newest(key))
                .map_or(0, |n| {
                    let frames = self.now.0.saturating_sub(n.at.0);
                    i32::try_from(frames * 1_000_000 / u64::from(self.rate)).unwrap_or(i32::MAX)
                }),
            Action::NumZones => self.plan.zones.len(),
            Action::FindGroup | Action::GetGroupIdx => {
                let name = text0_str();
                let found = self
                    .plan
                    .groups
                    .iter()
                    .position(|g| g.name == name)
                    .map(|g| g as i32);
                lookup_idx(found, call.action == Action::FindGroup)
            },
            Action::GetFolder => match self.script().and_then(|s| s.folder(int(0))) {
                Some(folder) => text_val(call.text_out, folder),
                None => {
                    self.count_unhandled(Action::GetFolder);
                    HostValue::Nothing
                }
            },
            Action::GroupName => {
                let name = usize::try_from(int(0))
                    .ok()
                    .and_then(|g| self.plan.groups.get(g))
                    .map_or("", |g| g.name.as_str());
                call.text_out.set_str_cut(name);
                HostValue::Text
            },
            Action::PurgeGroup => {
                let grp = int(0);
                if grp == kontra_vm::event::ALL_GROUPS {
                    if int(1) != 0 {
                        self.unpurge_all()
                    } else {
                        self.purge_all()
                    }
                } else {
                    match u32::try_from(grp) {
                        Ok(group) if int(1) != 0 => self.unpurge(group),
                        Ok(group) => self.purge(group),
                        Err(_) => self.start_async(Exit::Done),
                    }
                }
            },
            Action::AsyncId => self.ids.async_done,
            Action::AsyncExitStatus => self.ids.async_exit == Exit::Done,
            Action::WaitAsync if int(0) > 0 && self.ids.running.contains(&int(0)) => {
                HostValue::Wait(1000)
            },
            Action::WaitAsync | Action::DisableLogging => (),
            Action::NumOutputChannels => i32::from(crate::Plan::STEMS),
            Action::StopWait => self.stop_wait(int(0), int(1) != 0),
            Action::GetPurgeState => self.groups.get(int(0) as usize).is_some_and(|g| !g.purged),
            Action::FindMod | Action::GetModIdx => {
                let name = text0_str();
                let gi = usize::try_from(int(0)).ok();
                let found = gi.and_then(|i| {
                    let (g, idx) = (self.groups.get(i)?, self.mod_name_index.get(i)?);
                    kontra_behaviour::mod_pars::find_mod_slot(g, idx, name)
                });
                lookup_idx(found, call.action == Action::FindMod)
            },
            Action::FindTarget | Action::GetTargetIdx => {
                let name = text0_str();
                let found = self.groups.get(int(0) as usize).and_then(|g| {
                    let routes = g.routes.iter().find(|r| i32::from(r.slot) == int(1))?;
                    routes.names.iter().position(|n| n == name).map(|n| n as i32)
                });
                lookup_idx(found, call.action == Action::FindTarget)
            },
            Action::GetEnginePar => match self.get_engine_par(int(0), int(1), int(2), int(3)) {
                Some(value) => HostValue::Int(value),
                None => {
                    self.count_unhandled(Action::GetEnginePar);
                    HostValue::Nothing
                }
            },
            Action::GetEngineParM => {
                if let Some(bridge) = bridge
                    && let Some(par) = self.engine_par(int(0))
                    && let Some(val) =
                        bridge.get_engine_par_m(self.script(), par, int(1), int(2), int(3))
                {
                    return HostValue::Int(val);
                }
                if let Some(par) = self.engine_par(int(0))
                    && let Some(&(_, _, v, ..)) = self
                        .pending_multi_pars
                        .iter()
                        .rev()
                        .find(|&&(_, p, _, s, g, t)| p == par && s == int(1) && g == int(2) && t == int(3))
                {
                    return HostValue::Int(v);
                }
                let g = if int(3) >= 0 { crate::params::BUS_OFFSET + int(3) } else { int(2) };
                self.get_engine_par(int(0), -1, int(1), g).unwrap_or(0)
            },
            Action::GetEngineParDispM => {
                if let Some(bridge) = bridge
                    && let Some(par) = self.engine_par(int(0))
                    && bridge.get_engine_par_disp_m(
                        self.script(),
                        par,
                        int(1),
                        int(2),
                        int(3),
                        call.text_out,
                    )
                {
                    return HostValue::Text;
                }
                let g = if int(3) >= 0 { crate::params::BUS_OFFSET + int(3) } else { int(2) };
                let (par, slot) = (int(0), int(1));
                let _ = self.par_text(
                    false,
                    |i| [par, -1, slot, g].get(i).copied().unwrap_or(g),
                    call.text_out,
                );
                HostValue::Text
            },
            Action::SetEngineParM => {
                if let Some(par) = self.engine_par(int(0)) {
                    if let Some(bridge) = bridge {
                        let _ = bridge.set_engine_par_m(
                            self.script(),
                            par,
                            int(1),
                            int(2),
                            int(3),
                            int(4),
                        );
                        return HostValue::Int(-1);
                    }
                    if self.pending_multi_pars.len() < self.pending_multi_pars.capacity() {
                        self.pending_multi_pars
                            .push((self.running.slot, par, int(1), int(2), int(3), int(4)));
                    }
                }
                let g = if int(4) >= 0 { crate::params::BUS_OFFSET + int(4) } else { int(3) };
                let _ = self.set_engine_par(int(0), int(1), -1, int(2), g);
                -1i32
            },
            action @ (Action::GetEngineParDisp | Action::GetEngineParDispExt)
                if self.par_text(action == Action::GetEngineParDispExt, int, call.text_out) =>
            {
                HostValue::Text
            },
            Action::SetEnginePar => self.handle_set_engine_par(int),
            Action::ImpulseKnob => {
                let ok = self.set_placed_impulse_knob(int(0), int(1), int(2), int(3), int(4) as f32 / 1e6);
                self.or_unhandled(Action::ImpulseKnob, ok);
            },
            Action::VoiceLine => {
                let law = crate::glide::LineLaw {
                    voices: u16::try_from(int(2)).unwrap_or(0),
                    legato: int(3) != 0,
                    returns: int(4) != 0,
                    glide: int(5) != 0,
                    glide_legato: int(6) != 0,
                    resume: int(7) != 0,
                };
                let ok = usize::try_from(int(0))
                    .ok()
                    .zip(u16::try_from(int(1)).ok())
                    .is_some_and(|(vg, scope)| self.set_voice_line(vg, scope, law));
                self.or_unhandled(Action::VoiceLine, ok);
            },
            Action::AmpEnvelope => {
                let ok = self.set_amp_envelope(int(0), [1, 2, 3, 4, 5, 6, 7, 8].map(|i| int(i) as f32 / 1e6));
                self.or_unhandled(Action::AmpEnvelope, ok);
            },
            Action::EnvelopePoint => {
                let n = |i: usize| int(i) as f32 / 1e6;
                let point = crate::ir::Breakpoint {
                    ms: n(3) * 1000.0,
                    level: n(4),
                    curve: n(5),
                };
                let ok = self.set_envelope_point(int(0), int(1), int(2), point);
                self.or_unhandled(Action::EnvelopePoint, ok);
            },
            Action::LfoSet => self.handle_lfo_set(int),
            Action::GlideKnob => {
                use crate::glide::GlideKnob;
                let knob = match int(1) {
                    1 => Some(GlideKnob::Seconds),
                    2 => Some(GlideKnob::PerSemitone),
                    3 => Some(GlideKnob::Curve),
                    _ => None,
                };
                let ok = u16::try_from(int(0))
                    .ok()
                    .zip(knob)
                    .is_some_and(|(scope, knob)| self.set_glide_knob(scope, knob, int(2) as f32 / 1e6));
                self.or_unhandled(Action::GlideKnob, ok);
            },
            Action::LoadImpulse => {
                let name = text0_str();
                match self.load_placed_impulse(name, int(0), int(1), int(2)) {
                    Some(answer) => HostValue::Int(answer),
                    None => {
                        self.count_unhandled(Action::LoadImpulse);
                        HostValue::Nothing
                    }
                }
            },
            Action::LoadIrSample => {
                let name = text0_str();
                match self.load_ir_sample(name, int(0), int(1)) {
                    Some(answer) => answer,
                    None if self.building || self.running.is(Kind::Init) => -1,
                    None => self.start_async(Exit::Failed),
                }
            },
            Action::SetPolyAt => {
                let channel = running
                    .and_then(|r| self.notes.get(r))
                    .map_or(0, |n| n.host.port_channel());
                let (key, value) = (int(0).clamp(0, 127) as u8, int(1).clamp(0, 127) as u8);
                match micros_to_frames(i64::from(int(2)), self.rate) {
                    0 => self.set_poly_at(channel, key, value),
                    frames => self.later(frames, Work::PolyAt { channel, key, value }),
                }
            },
            Action::SetController => {
                match (
                    micros_to_frames(i64::from(int(2)), self.rate),
                    u8::try_from(int(0)),
                ) {
                    (0, _) | (_, Err(_)) => self.set_controller(int(0), int(1)),
                    (frames, Ok(controller)) => {
                        let value = int(1).clamp(-8192, 8191) as i16;
                        self.later(frames, Work::Controller { controller, value });
                    }
                }
            },
            Action::LoadArray if int(2) == 2 && int(3) == 2 => {
                if self.script().is_some_and(|s| {
                    s.load_text_data(int(0) as u32, int(1) as usize, call.text_cells)
                }) {
                    HostValue::Int(0)
                } else {
                    self.count_unhandled(Action::LoadArray);
                    HostValue::Nothing
                }
            },
            action @ (Action::LoadArray | Action::SaveArray) if int(2) == 0 && !self.building => {
                let save = action == Action::SaveArray;
                let (slot, at) = (self.running.slot, (int(0) as u32, int(1) as u32));
                match self
                    .script()
                    .map(|s| s.file_request(slot, Text::EMPTY, at, i64::from(int(3)), save))
                {
                    Some(request) => self.request_file(request),
                    None => self.start_async(Exit::Failed),
                }
            },
            action @ (Action::LoadArray | Action::SaveArray) if int(2) == 1 => {
                // Mode 1: direct NKI / Data folder load/save using the array's own name (`<name>.nka`).
                let save = action == Action::SaveArray;
                let (slot, at) = (self.running.slot, (int(0) as u32, int(1) as u32));
                let kind = i64::from(int(3));
                let is_text = kind == 2;
                let script = self.script();
                let name = script
                    .and_then(|s| {
                        s.arrays
                            .iter()
                            .find(|(cell, txt, _)| *cell == at.0 && *txt == is_text)
                            .map(|(_, _, n)| n.as_ref())
                    })
                    .map(|arr_name| {
                        // The file is named without the variable's type sigil
                        // (`%StoreKit` -> `StoreKit.nka`), its first line with it.
                        let stem = arr_name.trim_start_matches(['%', '?', '!', '~', '@', '$']);
                        let mut t = Text::EMPTY;
                        t.push_fmt(format_args!("{stem}.nka"));
                        t
                    })
                    .unwrap_or(Text::EMPTY);
                let request = script.map(|s| s.file_request(slot, name, at, kind, save));
                if let Some(request) = request.filter(|_| save || !self.building) {
                    self.request_file(request)
                } else {
                    let cells = (call.cells, call.text_cells);
                    let loaded = script.zip(request).is_some_and(|(s, r)| s.load(&r, cells));
                    self.start_async(Exit::from(loaded))
                }
            },
            Action::LoadArray | Action::SaveArray if int(2) < 1 => {
                self.start_async(Exit::Failed)
            },
            Action::LoadArray if int(2) == 2 && int(3) != 2 => {
                if let Some(s) = self.script() {
                    s.load_number_data(int(0) as u32, int(1) as usize, call.cells);
                }
                0
            },
            Action::ReadPersistentVar => {
                let whole = |i| u32::try_from(int(i)).unwrap_or(0);
                let range = whole(0)..whole(0).saturating_add(whole(1));
                self.read_persistent(range, int(2) == 1, call.cells, call.text_cells);
            },
            action @ (Action::LoadArrayStr | Action::SaveArrayStr) => {
                let (at, kind) = ((int(0) as u32, int(1) as u32), i64::from(int(2)));
                let save = action == Action::SaveArrayStr;
                let slot = self.running.slot;
                let script = self.script();
                let request = script.map(|s| s.file_request(slot, text0(), at, kind, save));
                if let Some(request) = request.filter(|_| save || !self.building) {
                    self.request_file(request)
                } else {
                    let cells = (call.cells, call.text_cells);
                    let loaded = script.zip(request).is_some_and(|(s, r)| s.load(&r, cells));
                    self.start_async(Exit::from(loaded))
                }
            },
            Action::PickFile => {
                let request = FileRequest {
                    kind: ArrayKind::Text,
                    name: text0(),
                    save: int(0) == 1,
                    ..self.base_file_request()
                };
                self.request_file(request)
            },
            Action::PickedFile => match self.take_picked(self.running.slot, int(0)) {
                Some(Some(name)) => text_val(call.text_out, name),
                Some(None) => HostValue::Int(0),
                None => HostValue::Nothing,
            },
            Action::SetSnapshotType => {
                self.recall = kontra_plan::Recall::of_type(i64::from(int(0)));
            },
            Action::EventStatus => {
                let id = int(0);
                if self.running.is(Kind::MidiIn) && self.running.midi_id() == Some(id) {
                    if self.running.ignore_controller { 0 } else { 4 }
                } else {
                    let active = NoteRef::from_event_id(id)
                        .and_then(|r| self.notes.get(r).map(|n| (r, n)))
                        .is_some_and(|(r, n)| {
                            !n.ignored
                                && (!n.started
                                    || !n.released
                                    || self
                                        .voices
                                        .iter()
                                        .take(self.live_end)
                                        .any(|s| s.note == Some(r) && s.voice.is_active()))
                        });
                    i32::from(active)
                }
            },
            other => {
                self.count_unhandled(other);
                match other {
                    Action::GetEngineParDisp => self.count_par([int(0), int(1), int(2), int(3)]),
                    Action::GetEngineParDispExt => self.count_par([int(0), int(2), int(3), int(4)]),
                    _ => {}
                }
            },
        })
    }
}

impl HostApi for Engine {
    fn groups(&self) -> i64 {
        self.groups_fast()
    }

    fn query(&mut self, action: Action, ints: &[i64]) -> Option<i32> {
        self.query_fast(action, ints)
    }

    fn call(&mut self, call: HostCall<'_>) -> HostValue {
        self.call_with_bridge(call, None)
    }
}

/// Which of `on midi_in`'s `[command, channel, data 1, data 2]` an event
/// parameter id names.
fn midi_par(par: i32) -> Option<usize> {
    match par {
        event::MIDI_COMMAND => Some(0),
        event::MIDI_CHANNEL => Some(1),
        event::MIDI_BYTE_1 => Some(2),
        event::MIDI_BYTE_2 => Some(3),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ir;

    #[test]
    fn event_ids_round_trip_and_reject_garbage() {
        assert_eq!(NoteRef::from_event_id(0), None);
        assert_eq!(NoteRef::from_event_id(-5), None);
        assert_eq!(NoteRef::from_event_id(17), None);
    }

    #[test]
    fn mod_name_index_preserves_routes_precedence_and_first_match() {
        let mut g = kontra_plan::Group::standard();
        g.routes.push(ir::Routes {
            slot: 3,
            name: String::from("ENV_AHDSR"),
            names: Vec::new(),
            depths: Vec::new(),
        });
        g.routes.push(ir::Routes {
            slot: 9,
            name: String::from("ENV_AHDSR"),
            names: Vec::new(),
            depths: Vec::new(),
        });
        g.mods.push(ir::Mod {
            name: String::from("ENV_AHDSR"),
            slot: 12,
            target: 0,
            bypass: false,
            route: ir::ModRoute::new(ir::Source::Constant, ir::ParamAddr::Volume, 0.0),
        });
        g.mods.push(ir::Mod {
            name: String::from("LFO_VIB"),
            slot: 5,
            target: 0,
            bypass: false,
            route: ir::ModRoute::new(ir::Source::Constant, ir::ParamAddr::Pitch, 0.0),
        });
        let groups = [g];
        let index = kontra_behaviour::mod_pars::build_mod_name_index(&groups);
        let entries = index.first().expect("group 0 index entry");
        assert_eq!(
            kontra_behaviour::mod_pars::find_mod_slot(&groups[0], entries, "ENV_AHDSR"),
            Some(3)
        );
        assert_eq!(
            kontra_behaviour::mod_pars::find_mod_slot(&groups[0], entries, "LFO_VIB"),
            Some(5)
        );
        assert_eq!(
            kontra_behaviour::mod_pars::find_mod_slot(&groups[0], entries, "MISSING"),
            None
        );
    }
}
