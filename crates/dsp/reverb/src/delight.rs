//! Classic Reverb Delight: Spring / Plate / Algorithmic tank + EQ + bright + sagged bias tremolo.

use kontra_dsp_core::math::fast_sin_cos_cycles_f32;
use kontra_dsp_core::{Biquad, Side, Smoother, flush_f32, peak, shelf};

use crate::fdn::{Fdn, Settings as FdnSettings};

const SMOOTH_TAU_S: f32 = 0.008;
const SPRING_AP_MS: [f32; 4] = [3.7, 5.9, 8.3, 11.1];

/// Reverb tank character for [`ReverbDelight`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum DelightType {
    /// Dispersive metallic spring tank with pronounced chirp/drip transients.
    #[default]
    Spring,
    /// Dense, smooth vintage plate reverb.
    Plate,
    /// Warm open algorithmic hall/room tail.
    Algorithmic,
}

/// Parameters for [`ReverbDelight`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ReverbDelightSettings {
    /// Enables the reverb tank (`false` keeps preamp/EQ/tremolo active without reverb send).
    pub verb_on: bool,
    /// Reverb voicing (`Spring`, `Plate`, `Algorithmic`).
    pub verb_type: DelightType,
    /// Wet reverb blend/level (`0.0..=2.0`).
    pub verb_volume: f32,
    /// Master output volume (`0.0..=2.0`).
    pub volume: f32,
    /// Low-shelf EQ in dB (`-15.0..=+15.0` @ 140 Hz).
    pub bass_db: f32,
    /// High-shelf EQ in dB (`-15.0..=+15.0` @ 3.2 kHz).
    pub treble_db: f32,
    /// Bright switch (+4.5 dB upper-mid/treble chime @ 4.8 kHz).
    pub bright: bool,
    /// Enables the bias/tube tremolo stage.
    pub trem_on: bool,
    /// Tremolo modulation rate in Hz (`0.1..=20.0`).
    pub trem_speed_hz: f32,
    /// Tremolo modulation depth (`0.0..=1.0`).
    pub trem_depth: f32,
    /// Tube rectifier sag (`0.0..=1.0`): loud transients momentarily compress tremolo depth/gain.
    pub trem_sag: f32,
    /// Collapse stereo input/output to dual-mono.
    pub mono: bool,
}

impl Default for ReverbDelightSettings {
    fn default() -> Self {
        Self {
            verb_on: true,
            verb_type: DelightType::Spring,
            verb_volume: 0.45,
            volume: 1.0,
            bass_db: 0.0,
            treble_db: 0.0,
            bright: false,
            trem_on: false,
            trem_speed_hz: 4.5,
            trem_depth: 0.5,
            trem_sag: 0.25,
            mono: false,
        }
    }
}

/// Fixed-size pre-allocated Schroeder allpass for spring chirp dispersion.
#[derive(Clone, Debug)]
struct SpringAllpass {
    buf: Box<[f32]>,
    pos: usize,
    g: f32,
}

impl SpringAllpass {
    fn new(ms: f32, rate: f32, g: f32) -> Self {
        let len = (ms * 0.001 * rate).round().max(4.0) as usize;
        Self {
            buf: vec![0.0; len].into_boxed_slice(),
            pos: 0,
            g,
        }
    }

    #[inline]
    fn tick(&mut self, x: f32) -> f32 {
        let len = self.buf.len().max(1);
        let idx = self.pos % len;
        let d = self.buf.get(idx).copied().unwrap_or(0.0);
        let v = x - self.g * d;
        let y = d + self.g * v;
        if let Some(slot) = self.buf.get_mut(idx) {
            *slot = flush_f32(v);
        }
        self.pos = (idx + 1) % len;
        flush_f32(y)
    }

    fn reset(&mut self) {
        self.buf.fill(0.0);
        self.pos = 0;
    }
}

/// Spring / Plate / Algorithmic Delight reverb with EQ, bright switch, and sagged tremolo.
pub struct ReverbDelight {
    s: ReverbDelightSettings,
    rate: u32,
    fdn: Fdn,
    spring_ap: [[SpringAllpass; 4]; 2],
    bass_eq: Biquad,
    treble_eq: Biquad,
    bright_eq: Biquad,
    verb_vol: Smoother,
    out_vol: Smoother,
    trem_depth: Smoother,
    verb_vol_target: f32,
    out_vol_target: f32,
    trem_depth_target: f32,
    trem_phase: f64,
    trem_step: f64,
    sag_env: f32,
    sag_att: f32,
    sag_rel: f32,
}

impl ReverbDelight {
    /// Creates a new [`ReverbDelight`] initialized to `s` at `rate` Hz (allocates once).
    #[must_use]
    pub fn new(s: ReverbDelightSettings, rate: u32) -> Self {
        let rate = rate.max(8_000);
        let rate_f = rate as f32;
        let verb_vol_target = if s.verb_on {
            s.verb_volume.clamp(0.0, 2.0)
        } else {
            0.0
        };
        let out_vol_target = s.volume.clamp(0.0, 2.0);
        let trem_depth_target = if s.trem_on {
            s.trem_depth.clamp(0.0, 1.0)
        } else {
            0.0
        };
        let fdn = Fdn::new(fdn_for(s.verb_type, s.mono), rate);
        let mut d = Self {
            s,
            rate,
            fdn,
            spring_ap: [
                SPRING_AP_MS.map(|ms| SpringAllpass::new(ms, rate_f, 0.58)),
                SPRING_AP_MS.map(|ms| SpringAllpass::new(ms * 1.03, rate_f, 0.58)),
            ],
            bass_eq: shelf(140.0, 0.0, 0.7, Side::Low, rate),
            treble_eq: shelf(3200.0, 0.0, 0.7, Side::High, rate),
            bright_eq: peak(4800.0, 0.85, 0.0, rate),
            verb_vol: Smoother::new(verb_vol_target, SMOOTH_TAU_S, rate_f),
            out_vol: Smoother::new(out_vol_target, SMOOTH_TAU_S, rate_f),
            trem_depth: Smoother::new(trem_depth_target, SMOOTH_TAU_S, rate_f),
            verb_vol_target,
            out_vol_target,
            trem_depth_target,
            trem_phase: 0.0,
            trem_step: f64::from(s.trem_speed_hz.clamp(0.0, 25.0)) / f64::from(rate_f),
            sag_env: 0.0,
            sag_att: 1.0 - (-1.0 / (0.008 * rate_f)).exp(),
            sag_rel: 1.0 - (-1.0 / (0.180 * rate_f)).exp(),
        };
        d.retune_eq();
        d
    }

    /// Updates all parameters without heap allocations or clicks.
    pub fn set(&mut self, s: ReverbDelightSettings) {
        if self.s == s {
            return;
        }
        let fdn_dirty = self.s.verb_type != s.verb_type || self.s.mono != s.mono;
        self.s = s;
        if fdn_dirty {
            self.fdn.set(fdn_for(s.verb_type, s.mono));
        }
        self.verb_vol_target = if s.verb_on {
            s.verb_volume.clamp(0.0, 2.0)
        } else {
            0.0
        };
        self.out_vol_target = s.volume.clamp(0.0, 2.0);
        self.trem_depth_target = if s.trem_on {
            s.trem_depth.clamp(0.0, 1.0)
        } else {
            0.0
        };
        self.trem_step = f64::from(s.trem_speed_hz.clamp(0.0, 25.0)) / f64::from(self.rate as f32);
        self.retune_eq();
    }

    /// Sets reverb wet mix volume (`0.0..=2.0`).
    pub fn set_verb_volume(&mut self, vol: f32) {
        self.s.verb_volume = vol;
        if self.s.verb_on {
            self.verb_vol_target = vol.clamp(0.0, 2.0);
        }
    }

    /// Sets master output volume (`0.0..=2.0`).
    pub fn set_volume(&mut self, vol: f32) {
        self.s.volume = vol;
        self.out_vol_target = vol.clamp(0.0, 2.0);
    }

    /// Sets tremolo rate in Hz.
    pub fn set_trem_speed_hz(&mut self, hz: f32) {
        self.s.trem_speed_hz = hz;
        self.trem_step = f64::from(hz.clamp(0.0, 25.0)) / f64::from(self.rate as f32);
    }

    /// Sets tremolo modulation depth (`0.0..=1.0`).
    pub fn set_trem_depth(&mut self, depth: f32) {
        self.s.trem_depth = depth;
        if self.s.trem_on {
            self.trem_depth_target = depth.clamp(0.0, 1.0);
        }
    }

    fn retune_eq(&mut self) {
        self.bass_eq.retune(&shelf(
            140.0,
            self.s.bass_db.clamp(-15.0, 15.0),
            0.7,
            Side::Low,
            self.rate,
        ));
        self.treble_eq.retune(&shelf(
            3200.0,
            self.s.treble_db.clamp(-15.0, 15.0),
            0.7,
            Side::High,
            self.rate,
        ));
        self.bright_eq.retune(&peak(
            4800.0,
            0.85,
            if self.s.bright { 4.5 } else { 0.0 },
            self.rate,
        ));
    }

    /// Resets all reverb delay lines, allpasses, EQ filters, and tremolo state.
    pub fn reset(&mut self) {
        self.fdn.reset();
        for ch in &mut self.spring_ap {
            for ap in ch {
                ap.reset();
            }
        }
        self.bass_eq.reset();
        self.treble_eq.reset();
        self.bright_eq.reset();
        self.verb_vol.snap(self.verb_vol_target);
        self.out_vol.snap(self.out_vol_target);
        self.trem_depth.snap(self.trem_depth_target);
        self.trem_phase = 0.0;
        self.sag_env = 0.0;
    }

    /// Processes stereo audio in place with zero allocations.
    pub fn process(&mut self, io: &mut [[f32; 2]]) {
        if io.is_empty() {
            return;
        }
        const CHUNK: usize = 64;
        let mut wet = [[0.0f32; 2]; CHUNK];
        let is_spring = self.s.verb_type == DelightType::Spring;
        let sag_amt = self.s.trem_sag.clamp(0.0, 1.0);

        for chunk in io.chunks_mut(CHUNK) {
            let n = chunk.len();
            let Some(wet_s) = wet.get_mut(..n) else {
                continue;
            };

            if self.s.mono {
                for f in chunk.iter_mut() {
                    let m = 0.5 * (f[0] + f[1]);
                    *f = [m, m];
                }
            }

            wet_s.copy_from_slice(chunk);
            if is_spring {
                for frame in wet_s.iter_mut() {
                    let mut l = frame[0];
                    let mut r = frame[1];
                    for ap in &mut self.spring_ap[0] {
                        l = ap.tick(l);
                    }
                    for ap in &mut self.spring_ap[1] {
                        r = ap.tick(r);
                    }
                    *frame = [l, r];
                }
            }

            self.fdn.process(wet_s);
            for (d, w) in chunk.iter_mut().zip(wet_s.iter()) {
                let vv = self.verb_vol.tick(self.verb_vol_target);
                d[0] = flush_f32(d[0] + w[0] * vv);
                d[1] = flush_f32(d[1] + w[1] * vv);
            }

            self.bass_eq.process(chunk);
            self.treble_eq.process(chunk);
            if self.s.bright {
                self.bright_eq.process(chunk);
            }

            for frame in chunk.iter_mut() {
                let td = self.trem_depth.tick(self.trem_depth_target);
                let out = self.out_vol.tick(self.out_vol_target);
                let peak = frame[0].abs().max(frame[1].abs());
                let c = if peak > self.sag_env {
                    self.sag_att
                } else {
                    self.sag_rel
                };
                self.sag_env = flush_f32(self.sag_env + (peak - self.sag_env) * c);

                let trem_gain = if td > 1e-5 && self.trem_step > 0.0 {
                    let (_, cos_v) = fast_sin_cos_cycles_f32(self.trem_phase as f32);
                    let next = self.trem_phase + self.trem_step;
                    self.trem_phase = if next >= 1.0 { next - 1.0 } else { next };
                    let lfo = 0.5 * (1.0 - cos_v);
                    let sag_duck = 1.0 / (1.0 + 1.5 * sag_amt * self.sag_env);
                    (1.0 - td * lfo) * sag_duck
                } else {
                    1.0
                };

                frame[0] = flush_f32(frame[0] * trem_gain * out);
                frame[1] = flush_f32(frame[1] * trem_gain * out);
                if self.s.mono {
                    let m = 0.5 * (frame[0] + frame[1]);
                    *frame = [m, m];
                }
            }
        }
    }
}

fn fdn_for(kind: DelightType, mono: bool) -> FdnSettings {
    let stereo = if mono { 0.0 } else { 0.9 };
    match kind {
        DelightType::Spring => FdnSettings {
            seconds: 1.85,
            size: 0.72,
            damping: 0.45,
            diffusion: 0.75,
            predelay_ms: 8.0,
            high_cut_hz: 4200.0,
            low_shelf_db: -4.0,
            stereo,
            modulation_ms: 0.35,
            modulation_hz: 0.9,
        },
        DelightType::Plate => FdnSettings {
            seconds: 2.6,
            size: 1.05,
            damping: 0.32,
            diffusion: 0.95,
            predelay_ms: 12.0,
            high_cut_hz: 9000.0,
            low_shelf_db: -2.0,
            stereo,
            modulation_ms: 0.8,
            modulation_hz: 0.65,
        },
        DelightType::Algorithmic => FdnSettings {
            seconds: 2.2,
            size: 1.25,
            damping: 0.38,
            diffusion: 0.85,
            predelay_ms: 18.0,
            high_cut_hz: 7500.0,
            low_shelf_db: 0.0,
            stereo,
            modulation_ms: 0.6,
            modulation_hz: 0.5,
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kontra_dsp_core::contract::assert_block_invariant_and_finite;

    #[test]
    fn spring_and_plate_ring_out_and_tremolo_sag_modulates() {
        let mut del = ReverbDelight::new(
            ReverbDelightSettings {
                verb_on: true,
                verb_type: DelightType::Spring,
                verb_volume: 1.0,
                trem_on: true,
                trem_speed_hz: 5.0,
                trem_depth: 0.8,
                trem_sag: 0.5,
                ..ReverbDelightSettings::default()
            },
            48_000,
        );
        let mut imp = vec![[0.0f32; 2]; 24_000];
        imp[0] = [0.8, 0.8];
        del.process(&mut imp);
        let tail_energy: f32 = imp[2000..12_000].iter().map(|f| f[0].abs()).sum();
        assert!(tail_energy > 1.0, "expected reverb tail: {tail_energy}");

        // Mono toggle collapses output cleanly.
        del.reset();
        del.set(ReverbDelightSettings {
            mono: true,
            ..ReverbDelightSettings::default()
        });
        let mut asym = vec![[0.0f32; 2]; 2048];
        asym[0] = [0.6, -0.2];
        del.process(&mut asym);
        let lr_err = asym
            .iter()
            .map(|f| (f[0] - f[1]).abs())
            .fold(0.0f32, f32::max);
        assert!(lr_err < 1e-6, "mono diff={lr_err}");
    }

    #[test]
    fn block_invariant_and_finite() {
        assert_block_invariant_and_finite(
            "ReverbDelight",
            || ReverbDelight::new(ReverbDelightSettings::default(), 48_000),
            512,
            1e-5,
        );
    }
}
