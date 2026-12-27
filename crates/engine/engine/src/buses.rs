//! The host's bus controls: gain and whether a bus plays (a purged mic).

use crate::{Engine, plan};

pub(crate) use kontra_racks::bus::{BusState, Reroute};

impl Engine {
    /// `Scope::Bus(n)`'s output peaks since the last take (silence if none), then resets.
    pub fn take_bus_peak(&mut self, n: usize) -> [f32; 2] {
        self.buses
            .get_mut(n)
            .map_or([0.0; 2], |b| std::mem::take(&mut b.peak))
    }

    pub fn set_bus_gain(&mut self, bus: usize, gain: f32) {
        if let Some(b) = self.buses.get_mut(bus) {
            b.gain = gain;
            if self.running.context.is_none() {
                self.fire_ui_update();
            }
        }
    }

    /// Mixer mute: a gain multiplier, voices play on (the host resolves solo).
    pub fn set_bus_muted(&mut self, bus: usize, muted: bool) {
        if let Some(held) = Reroute::held_mute(&mut self.buses, bus) {
            *held = muted;
        } else if let Some(b) = self.buses.get_mut(bus) {
            b.muted = muted;
        } else {
            return;
        }
        if self.running.context.is_none() {
            self.fire_ui_update();
        }
    }

    /// Toggles mono collapse (`0.5 * (L + R)` pre-rack) on bus `bus`.
    pub fn set_bus_mono(&mut self, bus: usize, mono: bool) {
        if let Some(b) = self.buses.get_mut(bus) {
            b.mono = mono;
        }
    }

    /// A disabled bus (purged mic) fades its voices and starts no new ones.
    pub fn set_bus_enabled(&mut self, bus: usize, enabled: bool) {
        if let Some(b) = self.buses.get_mut(bus) {
            b.enabled = enabled;
        }
        if !enabled {
            let fade = self.fade_frames();
            let plan = self.plan.clone();
            let groups = std::mem::take(&mut self.groups);
            self.fade_where(fade, |s| {
                plan.zones
                    .get(s.zone)
                    .is_some_and(|z| plan::bus(&groups, z) == bus)
            });
            self.groups = groups;
        }
    }
}
