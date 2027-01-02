//! The host's transport as scripts see it: tempo, whether it runs, the song
//! position at 960 ticks per quarter and the time signature.

use kontra_vm::{Action, HostValue};

use crate::Engine;

/// Song-position ticks per quarter note (measured, probes/transport_laws.lua).
const PPQ: f64 = 960.0;
/// Microseconds in a minute: a tempo in quarters per minute → µs per quarter.
const MICROS_PER_MINUTE: f64 = 60e6;
/// Seconds in a minute: a tempo → quarters per second.
const SECONDS_PER_MINUTE: f64 = 60.0;
// Measured, probes/callback_constants.lua.
const TRANSP_START: u8 = 1;
const TRANSP_STOP: u8 = 2;

/// Whether the host's transport runs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Play {
    Stopped,
    Running,
}

pub(crate) struct Transport {
    playing: bool,
    ticks: f64,
    signature: (u8, u8),
    /// Per script slot, bit `signal`: its listener hears transport start or
    /// stop.
    listens: Box<[u8]>,
}

impl Transport {
    pub(super) fn clear_listeners(&mut self, slot: usize) {
        if let Some(bits) = self.listens.get_mut(slot) {
            *bits = 0;
        }
    }

    pub(crate) fn new(slots: usize) -> Self {
        Self {
            playing: false,
            ticks: 0.0,
            signature: (4, 4),
            listens: vec![0; slots].into(),
        }
    }
}

impl Engine {
    /// The host's tempo in quarter notes per minute; ignored unless finite
    /// and positive.
    pub fn set_tempo(&mut self, bpm: f32) {
        if bpm.is_finite() && bpm > 0.0 {
            let changed = (self.tempo - bpm).abs() > 1e-6;
            self.tempo = bpm;
            if changed {
                for slot in &mut self.voices {
                    if slot.voice.is_active() {
                        slot.voice.set_tempo_bpm(f64::from(bpm));
                    }
                }
                // Sounding notes whose speed is synced follow the new tempo.
                for group in 0..self.extras.group_speed_unit.len() {
                    let unit = self.extras.group_speed_unit.get(group);
                    if unit.is_some_and(|&u| u >= 5) {
                        self.refresh_group_voices(group);
                    }
                }
                self.reschedule_tick_waits();
                self.rearm_beat_timers();
            }
        }
    }

    /// Current transport ticks if the DAW transport is playing, else `None`.
    pub(crate) fn transport_running_ticks(&self) -> Option<f64> {
        self.transport.playing.then_some(self.transport.ticks)
    }

    /// The host's transport at the start of the next block: whether it runs,
    /// the song position in quarter notes and the time signature. Starting or
    /// stopping runs the listener callbacks that asked for it.
    pub fn set_transport(&mut self, play: Play, quarters: f64, signature: (u8, u8)) {
        let playing = play == Play::Running;
        let prev_ticks = self.transport.ticks;
        let mut pos_jumped = false;
        if quarters.is_finite() {
            let next_ticks = quarters.max(0.0) * PPQ;
            pos_jumped = (next_ticks - prev_ticks).abs() > 1.0;
            self.transport.ticks = next_ticks;
        }
        if signature.0 > 0 && signature.1 > 0 {
            self.transport.signature = signature;
        }
        let state_changed = playing != self.transport.playing;
        if !state_changed {
            if playing && pos_jumped {
                self.rearm_beat_timers();
            }
            return;
        }
        self.transport.playing = playing;
        self.behaviour.transport_playing = playing;
        if playing {
            self.rearm_beat_timers();
        }
        let signal = if playing { TRANSP_START } else { TRANSP_STOP };
        for slot in 0..self.transport.listens.len() {
            let hears = self
                .transport
                .listens
                .get(slot)
                .is_some_and(|bits| bits & 1 << signal != 0);
            if let (true, Ok(slot)) = (hears, u8::try_from(slot)) {
                self.run_listener(slot, signal);
            }
        }
    }

    /// `set_listener` for a transport signal; other signals do nothing.
    pub(crate) fn listen_transport(&mut self, slot: u8, signal: u8, on: bool) {
        if !matches!(signal, TRANSP_START | TRANSP_STOP) {
            return;
        }
        if let Some(bits) = self.transport.listens.get_mut(usize::from(slot)) {
            *bits = if on {
                *bits | 1 << signal
            } else {
                *bits & !(1 << signal)
            };
        }
    }

    /// Moves the song position and monotonic tick clock on by `frames`.
    pub(crate) fn advance_transport(&mut self, frames: usize) {
        let dt_ticks =
            frames as f64 * f64::from(self.tempo) / SECONDS_PER_MINUTE * PPQ / f64::from(self.rate);
        self.tick_pos += dt_ticks;
        if self.transport.playing {
            self.transport.ticks += dt_ticks;
        }
    }

    /// The transport's answer to a script's `action`, or `None` if it is not
    /// a transport query. `arg` is the call's first integer.
    pub(crate) fn transport_value(&self, action: Action, arg: i32) -> Option<HostValue> {
        let t = &self.transport;
        // set_tempo keeps the tempo finite and positive.
        let quarter = MICROS_PER_MINUTE / f64::from(self.tempo);
        let int =
            |v: f64| HostValue::Int(v.round().clamp(-2_147_483_648.0, 2_147_483_647.0) as i32);
        let (num, denom) = t.signature;
        Some(match action {
            Action::TransportRunning => HostValue::Int(i32::from(t.playing)),
            Action::SongPosition => int(t.ticks.floor()),
            Action::SignatureNum => HostValue::Int(i32::from(num)),
            Action::SignatureDenom => HostValue::Int(i32::from(denom)),
            Action::Bpm | Action::Tempo => int(f64::from(self.tempo)),
            Action::MsToTicks => int(f64::from(arg) / quarter * PPQ),
            Action::TicksToMicros => int(f64::from(arg) / PPQ * quarter),
            Action::TicksToMs => int(f64::from(arg) / PPQ * quarter),
            // The manual: a bar's duration is 0 while the clock stands.
            Action::DurationBar if !t.playing => HostValue::Int(0),
            Action::DurationBar => int(quarter * 4.0 * f64::from(num) / f64::from(denom)),
            Action::DistanceBarStart if !t.playing => HostValue::Int(0),
            Action::DistanceBarStart => {
                let bar_ticks = PPQ * 4.0 * f64::from(num) / f64::from(denom);
                int(t.ticks.rem_euclid(bar_ticks) / PPQ * quarter)
            }
            Action::BarStartPosition => {
                let bar_ticks = PPQ * 4.0 * f64::from(num) / f64::from(denom);
                int((t.ticks / bar_ticks).floor() * bar_ticks)
            }
            Action::DurationQuarter => int(quarter),
            Action::DurationEighth => int(quarter / 2.0),
            Action::DurationSixteenth => int(quarter / 4.0),
            Action::DurationQuarterTriplet => int(quarter * 2.0 / 3.0),
            Action::DurationEighthTriplet => int(quarter / 3.0),
            Action::DurationSixteenthTriplet => int(quarter / 6.0),
            _ => return None,
        })
    }
}
