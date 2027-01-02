//! MIDI 1.0 channel messages from the host's Universal MIDI Packets.

use std::sync::Arc;

use crate::ledger::NoteRef;
use crate::script::ScriptPlan;
use crate::{CallbackContext, Engine, Kind, Running, SustainPedal};

/// The controller numbers scripts hear pitch bend and channel pressure as
/// (`$VCC_PITCH_BEND` and `$VCC_MONO_AT`).
pub(crate) const VCC_PITCH_BEND: u8 = 128;
pub(crate) const VCC_MONO_AT: u8 = 129;

impl Engine {
    fn cc_slot_mut(&mut self, ch: usize, cc: usize) -> Option<&mut u8> {
        self.cc_values.get_mut(ch)?.get_mut(cc)
    }
    fn refresh_channel_voices(&mut self, channel: u8, cc: Option<u8>) {
        self.refresh_channel(channel, cc);
    }
    fn release_held_note(&mut self, note: NoteRef) {
        if let Some(slot) = self.release_callbacks(note) {
            if self
                .plan
                .scripts
                .get(usize::from(slot))
                .is_some_and(|s| s.held_release_ends_children)
            {
                self.end_children(note);
            }
            if self.note_length {
                self.release(note);
            }
        } else {
            self.release(note);
        }
    }
    fn run_heard(
        &mut self,
        channel: u8,
        context: CallbackContext,
        entry_of: impl Fn(&ScriptPlan) -> Option<u32>,
    ) -> Heard {
        let total = self.plan.scripts.len();
        for idx in 0..total {
            let Ok(slot) = u8::try_from(idx) else {
                break;
            };
            if !self.script_allows_channel(slot, channel) {
                continue;
            }
            let Some(entry) = self.plan.scripts.get(idx).and_then(&entry_of) else {
                continue;
            };
            let heard = Heard::of(&self.run_callback(slot, entry, Running::new(context)));
            if heard != Heard::Passed {
                return self.count(heard);
            }
        }
        Heard::Passed
    }

    /// MIDI 1.0 channel messages: controllers feed behaviour and sustain/sostenuto.
    pub(crate) fn ump(&mut self, [word, _]: [u32; 2]) {
        if word >> 28 != 0x2 {
            return;
        }
        let status = (word >> 16) as u8;
        let channel = ((word >> 24) as u8 & 15).min(3) * 16 + (status & 0x0F);
        let ch = usize::from(channel);
        if matches!(status & 0xF0, 0xA0 | 0xB0 | 0xD0 | 0xE0) {
            self.behaviour.channel = channel;
        }
        match status & 0xF0 {
            0xE0 => {
                let raw = (word & 0x7F) << 7 | (word >> 8 & 0x7F);
                let bend = ((raw as f32 - 8192.0) / 8192.0).max(-1.0);
                let before = self.behaviour.bend(channel);
                self.behaviour.set_bend(channel, bend);
                match self.run_controllers(VCC_PITCH_BEND) {
                    Heard::Ignored => self.behaviour.set_bend(channel, before),
                    Heard::Replaced => {}
                    Heard::Passed => self.refresh_channel_voices(channel, None),
                }
            }
            0xA0 => self.poly_aftertouch(channel, (word >> 8) as u8 & 0x7F, word as u8 & 0x7F),
            0xD0 => {
                let value = (word >> 8) as u8 & 0x7F;
                let idx = usize::from(VCC_MONO_AT);
                let before = self.cc_values.get(ch).and_then(|c| c.get(idx)).copied();
                if let Some(v) = self.cc_slot_mut(ch, idx) {
                    *v = value;
                }
                match self.run_controllers(VCC_MONO_AT) {
                    Heard::Ignored => {
                        if let (Some(v), Some(b)) = (self.cc_slot_mut(ch, idx), before) {
                            *v = b;
                        }
                    }
                    Heard::Replaced => {}
                    Heard::Passed => {
                        let before_pressure =
                            (self.behaviour.pressure(channel) * 127.0).round() as u8;
                        self.behaviour.set_pressure(channel, value);
                        self.refresh_channel_voices(channel, None);
                        // Channel pressure grabs every key of the channel and fires pressure relays.
                        let mut hits = std::mem::take(&mut self.hits);
                        self.notes
                            .select(&mut hits, |n| n.host.port_channel() == channel);
                        let mut relay_keys = 0u128;
                        for &nr in &hits {
                            if let Some(n) = self.notes.get(nr)
                                && n.key < 128
                            {
                                relay_keys |= 1u128 << n.key;
                            }
                        }
                        for s in self.voices.iter().take(self.live_end) {
                            if s.voice.is_active()
                                && !s.voice.is_ending()
                                && let Some(nr) = s.note
                                && let Some(n) = self.notes.get(nr)
                                && n.host.port_channel() == channel
                                && n.key < 128
                            {
                                relay_keys |= 1u128 << n.key;
                            }
                        }
                        self.pressure_stops(&hits, u128::MAX, Some(channel), value);
                        self.hits = hits;
                        while relay_keys != 0 {
                            let key = relay_keys.trailing_zeros() as u8;
                            relay_keys &= relay_keys - 1;
                            self.pressure_relays(channel, key, before_pressure, value);
                        }
                    }
                }
            }
            0xB0 => self.handle_cc(channel, (word >> 8) as u8 & 0x7F, word as u8 & 0x7F),
            _ => {}
        }
    }

    fn handle_cc(&mut self, channel: u8, controller: u8, value: u8) {
        let ch = usize::from(channel);
        let before = self
            .cc_slot_mut(ch, usize::from(controller))
            .map_or(0, |v| std::mem::replace(v, value));
        if self
            .plan
            .scripts
            .iter()
            .any(|s| s.links.iter().any(|l| l.cc == controller))
        {
            let plan = Arc::clone(&self.plan);
            for (slot, script) in (0u8..).zip(&plan.scripts) {
                for link in script.links.iter().filter(|l| l.cc == controller) {
                    self.set_control(slot, link.id, link.value(value));
                }
            }
        }
        if let (Some(ccs), Some(active)) = (self.cc_values.get(ch), self.rpn_nrpn.get_mut(ch)) {
            match controller {
                101 | 100 => *active = (!(ccs[101] == 127 && ccs[100] == 127)).then_some(false),
                99 | 98 => *active = (!(ccs[99] == 127 && ccs[98] == 127)).then_some(true),
                38 => {
                    if let Some(nrpn) = *active {
                        self.run_rpns(channel, nrpn);
                    }
                }
                _ => {}
            }
        }
        if self.run_controllers(controller) != Heard::Passed {
            return;
        }
        let mut cc_changed = self.behaviour.set_cc_checked(channel, controller, value);
        if controller == self.behaviour.sd3.hat.cc {
            let (shaped_cc, delta_closed, pedal_action) = self
                .behaviour
                .sd3
                .process_hat_cc(value, self.now.0, self.rate);
            if shaped_cc != value {
                cc_changed |= self
                    .behaviour
                    .set_cc_checked(channel, controller, shaped_cc);
            }
            if delta_closed > 0.005 && self.behaviour.sd3.hat.transmute_enabled {
                self.apply_hat_transmute(channel, shaped_cc, delta_closed);
            }
            match pedal_action {
                kontra_behaviour::sd3::PedalAction::Chick { key, velocity }
                | kontra_behaviour::sd3::PedalAction::Splash { key, velocity }
                    if !self.in_relay =>
                {
                    let has_zone = self.zone_index.listed(key).is_some_and(|l| !l.is_empty());
                    if has_zone {
                        self.trigger_pedal_hit(channel, key, velocity);
                    }
                }
                _ => {}
            }
        }
        self.output_controller(controller, value);
        let mut hits = std::mem::take(&mut self.hits);
        match controller {
            64 => {
                let raw = value >= 64;
                let was_raw = self.pedal_raw.get(ch).copied().unwrap_or(false);
                if let Some(pr) = self.pedal_raw.get_mut(ch) {
                    *pr = raw;
                }
                let down = match self.plan.sustain_pedal {
                    SustainPedal::Holds | SustainPedal::SustainNoRetrigger => raw,
                    SustainPedal::Hold => {
                        let cur = self.pedal.get(ch).copied().unwrap_or(false);
                        if !was_raw && raw { !cur } else { cur }
                    }
                    SustainPedal::ToScripts | SustainPedal::CcOnly | _ => false,
                };
                if let Some(p) = self.pedal.get_mut(ch) {
                    *p = down;
                }
                if !down {
                    self.notes.select(&mut hits, |n| {
                        n.pedal_held && n.host.port_channel() == channel
                    });
                    for &note in &hits {
                        let still_sostenuto = self.notes.get_mut(note).is_some_and(|n| {
                            n.pedal_held = false;
                            n.sostenuto_held
                        });
                        if !still_sostenuto {
                            self.release_held_note(note);
                        }
                    }
                }
            }
            66 => {
                let was_down = self.sostenuto.get(ch).copied().unwrap_or(false);
                let down = value >= 64;
                if let Some(s) = self.sostenuto.get_mut(ch) {
                    *s = down;
                }
                if !was_down && down {
                    self.notes.select(&mut hits, |n| {
                        n.host.port_channel() == channel
                            && !n.is_up()
                            && !n.released
                            && !n.pedal_held
                    });
                    for &note in &hits {
                        if let Some(n) = self.notes.get_mut(note) {
                            n.sostenuto_held = true;
                        }
                    }
                } else if was_down && !down {
                    self.notes.select(&mut hits, |n| {
                        n.sostenuto_held && n.host.port_channel() == channel
                    });
                    let sustain_down = self.pedal.get(ch) == Some(&true);
                    for &note in &hits {
                        let should_release = self.notes.get_mut(note).is_some_and(|n| {
                            n.sostenuto_held = false;
                            if !n.key_up || n.released {
                                return false;
                            }
                            n.pedal_held = sustain_down;
                            !sustain_down
                        });
                        if should_release {
                            self.release_held_note(note);
                        }
                    }
                }
            }
            120 => {
                if !self.plan.accept_all_notes_off {
                    self.hits = hits;
                    return;
                }
                self.notes_ended |= 1 << (channel & 63);
                let fast_fade = (0.002 * f64::from(self.rate)).round().max(2.0) as u32;
                self.notes
                    .select(&mut hits, |n| n.host.port_channel() == channel);
                for &note in &hits {
                    if let Some(n) = self.notes.get_mut(note) {
                        (n.released, n.key_up, n.pedal_held, n.sostenuto_held) =
                            (true, true, false, false);
                    }
                }
                self.fade_where(fast_fade, |slot| {
                    slot.note.is_some_and(|n| hits.contains(&n))
                });
                self.hits = hits;
                return;
            }
            121 => {
                const KEEP_MASK: u128 =
                    (1 << 0) | (1 << 7) | (1 << 10) | (1 << 32) | (1 << 39) | (1 << 42);
                self.behaviour.reset_controllers(channel);
                self.expression = 1.0;
                if let Some(ccs) = self.cc_values.get_mut(ch) {
                    for (cc, slot) in ccs.iter_mut().enumerate().take(128) {
                        if (KEEP_MASK >> cc) & 1 == 0 {
                            *slot = if cc == 11 { 127 } else { 0 };
                        }
                    }
                    if let Some(v) = ccs.get_mut(usize::from(VCC_MONO_AT)) {
                        *v = 0;
                    }
                }
                if let (Some(rpn), Some(p), Some(pr), Some(s)) = (
                    self.rpn_nrpn.get_mut(ch),
                    self.pedal.get_mut(ch),
                    self.pedal_raw.get_mut(ch),
                    self.sostenuto.get_mut(ch),
                ) {
                    (*rpn, *p, *pr, *s) = (None, false, false, false);
                }
                self.notes
                    .select(&mut hits, |n| n.host.port_channel() == channel);
                for &note in &hits {
                    let release = self.notes.get_mut(note).is_some_and(|n| {
                        n.expression_pressure = None;
                        if let Some(p) = self.poly_at.get_mut(usize::from(n.key)) {
                            *p = 0;
                        }
                        let held = n.pedal_held || n.sostenuto_held;
                        (n.pedal_held, n.sostenuto_held) = (false, false);
                        held && n.key_up && !n.released
                    });
                    if release {
                        self.release(note);
                    }
                }
                self.hits = hits;
                self.refresh_channel(channel, None);
                return;
            }
            123 => {
                if !self.plan.accept_all_notes_off {
                    self.hits = hits;
                    return;
                }
                self.notes_ended |= 1 << (channel & 63);
                let sustain_down = self.pedal.get(ch) == Some(&true);
                self.notes.select(&mut hits, |n| {
                    !n.released && n.host.port_channel() == channel
                });
                for &note in &hits {
                    let should_release = self.notes.get_mut(note).is_some_and(|n| {
                        n.key_up = true;
                        n.pedal_held = sustain_down;
                        !sustain_down && !n.sostenuto_held
                    });
                    if should_release {
                        self.release(note);
                    }
                }
                self.hits = hits;
                return;
            }
            _ => {}
        }
        self.hits = hits;
        if cc_changed || self.is_tracing() {
            if !self.is_tracing()
                && self.in_dispatch
                && controller < 128
                && ch < kontra_behaviour::CHANNELS
                && let Some(mask) = self.deferred_ch_cc.get_mut(ch)
            {
                *mask |= 1u128 << controller;
                self.deferred_ch_dirty |= 1u64 << ch;
            } else {
                self.refresh_channel_voices(channel, Some(controller));
            }
        }
        self.cc_relays(channel, controller, before, value);
    }

    fn run_controllers(&mut self, cc: u8) -> Heard {
        self.run_heard(
            self.behaviour.channel,
            CallbackContext::Controller { cc },
            |s| s.callbacks.controller,
        )
    }

    fn run_rpns(&mut self, channel: u8, nrpn: bool) {
        let ch = usize::from(channel);
        let pair = |hi: usize, lo: usize| -> u16 {
            let cc = |n: usize| {
                u16::from(
                    self.cc_values
                        .get(ch)
                        .and_then(|c| c.get(n))
                        .copied()
                        .unwrap_or(0),
                )
            };
            cc(hi) * 128 + cc(lo)
        };
        let value = pair(6, 38);
        let address = if nrpn { pair(99, 98) } else { pair(101, 100) };
        let context = if nrpn {
            CallbackContext::Nrpn { address, value }
        } else {
            CallbackContext::Rpn { address, value }
        };
        let total = self.plan.scripts.len();
        for idx in 0..total {
            let Ok(slot) = u8::try_from(idx) else {
                break;
            };
            let entry = self.plan.scripts.get(idx).and_then(|s| {
                if nrpn {
                    s.callbacks.nrpn
                } else {
                    s.callbacks.rpn
                }
            });
            if let Some(entry) = entry {
                self.run_callback(slot, entry, Running::new(context));
            }
        }
    }

    pub(crate) fn rpn(&self, value: bool) -> i32 {
        match self.running.rpn() {
            Some((addr, val)) => i32::from(if value { val } else { addr }),
            None => 0,
        }
    }

    fn output_controller(&mut self, cc: u8, value: u8) {
        let Some(c) = self.plan.output.controllers else {
            return;
        };
        let v = f32::from(value);
        if cc == c.volume {
            let top = crate::ir::common::DB_GAIN.eval_unclamped(c.top_db);
            let taper = crate::ir::Law::IntegerPower {
                exponent: c.power,
                bipolar: false,
            };
            self.instrument.gain = top * taper.eval_unclamped(v / 127.0);
        }
        if Some(cc) == c.expression {
            self.expression = v / 127.0;
        }
        if cc == c.pan {
            self.instrument.pan = ((v - 63.5) / 63.5).clamp(-1.0, 1.0);
        }
    }

    pub(crate) fn poly_aftertouch(&mut self, channel: u8, key: u8, value: u8) {
        let at = usize::from(key);
        let before = self.poly_at.get(at).copied();
        if let Some(v) = self.poly_at.get_mut(at) {
            *v = value;
        }
        match self.run_poly_at(key) {
            Heard::Ignored => {
                if let (Some(v), Some(b)) = (self.poly_at.get_mut(at), before) {
                    *v = b;
                }
            }
            Heard::Replaced => {}
            Heard::Passed => {
                self.set_poly_at(channel, key, value);
                self.pressure_relays(channel, key, before.unwrap_or(0), value);
            }
        }
    }

    pub(crate) fn set_poly_at(&mut self, channel: u8, key: u8, value: u8) {
        if let Some(v) = self.poly_at.get_mut(usize::from(key)) {
            *v = value;
        }
        if self.running.is(Kind::PolyAt) && self.running.controller() == key {
            self.running.set_own = true;
        }
        let mut hits = std::mem::take(&mut self.hits);
        self.notes.select(&mut hits, |n| {
            n.host.port_channel() == channel && n.key == key
        });
        for &note in &hits {
            if let Some(n) = self.notes.get_mut(note) {
                n.expression_pressure = Some(f32::from(value) / 127.0);
            }
        }
        self.refresh_voices(None, |slot, _| slot.note.is_some_and(|n| hits.contains(&n)));
        let key_mask = if key < 128 { 1u128 << key } else { 0 };
        self.pressure_stops(&hits, key_mask, Some(channel), value);
        self.hits = hits;
    }

    pub(crate) fn run_poly_at(&mut self, key: u8) -> Heard {
        self.run_heard(
            self.behaviour.channel,
            CallbackContext::PolyAt { key },
            |s| s.callbacks.poly_at,
        )
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Heard {
    Passed,
    Ignored,
    Replaced,
}

impl Engine {
    fn count(&mut self, heard: Heard) -> Heard {
        match heard {
            Heard::Ignored => self.stats.controllers_ignored += 1,
            Heard::Replaced => self.stats.controllers_replaced += 1,
            Heard::Passed => {}
        }
        heard
    }
}

impl Heard {
    pub(crate) fn of(ran: &Running) -> Self {
        match (ran.ignore_controller, ran.set_own) {
            (false, _) => Self::Passed,
            (true, false) => Self::Ignored,
            (true, true) => Self::Replaced,
        }
    }
}
