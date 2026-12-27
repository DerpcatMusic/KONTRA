//! Envelope-follower + LFO-modulated resonant auto-wah / auto-filter.

use kontra_dsp_core::math::{
    db_to_gain_f32, fast_exp2_f32, fast_sin_cos_cycles_f32, fast_tanh_f32,
};
use kontra_dsp_core::{Smoother, flush, flush_f32};

const SMOOTH_TAU_S: f32 = 0.005;

/// Filter response mode for [`AutoWah`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum AutoWahMode {
    /// 12 dB/oct resonant low-pass.
    LowPass,
    /// 6 dB/oct per side resonant band-pass (classic wah sweep).
    #[default]
    BandPass,
    /// 12 dB/oct resonant high-pass.
    HighPass,
    /// Peaking resonant boost blended over dry signal.
    Peak,
}

/// Parameters for [`AutoWah`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AutoWahSettings {
    /// Resting filter frequency in Hz (typically 120..=2500 Hz).
    pub base_hz: f32,
    /// LFO rate in Hz (`0.0` disables LFO modulation).
    pub lfo_hz: f32,
    /// LFO modulation depth (`0.0..=1.0`, spans up to +/- 2.5 octaves).
    pub depth: f32,
    /// Envelope-follower modulation sensitivity (`0.0..=1.0`, spans up to ~4.5 octaves).
    pub sensitivity: f32,
    /// Envelope attack time in milliseconds.
    pub attack_ms: f32,
    /// Envelope release time in milliseconds.
    pub release_ms: f32,
    /// Filter resonance (`0.0..=1.0`).
    pub resonance: f32,
    /// Filter response mode.
    pub mode: AutoWahMode,
    /// Polarity invert (`false` = sweep up on peaks/LFO, `true` = sweep down).
    pub invert: bool,
    /// Output level in dB (`-60.0..=+24.0`).
    pub level_db: f32,
    /// Dry/wet mix (`0.0..=1.0`).
    pub mix: f32,
}

impl Default for AutoWahSettings {
    fn default() -> Self {
        Self {
            base_hz: 320.0,
            lfo_hz: 1.5,
            depth: 0.35,
            sensitivity: 0.6,
            attack_ms: 4.0,
            release_ms: 150.0,
            resonance: 0.72,
            mode: AutoWahMode::BandPass,
            invert: false,
            level_db: 0.0,
            mix: 1.0,
        }
    }
}

/// Converts a normalized `0.0..=1.0` wah position (e.g. SD3 `filter` knob) to Hz (`140..=2240 Hz`).
#[must_use]
pub fn auto_wah_base_hz(norm: f32) -> f32 {
    140.0 * (4.0 * norm.clamp(0.0, 1.0)).exp2()
}

#[inline]
fn time_coeff(ms: f32, rate: f32) -> f32 {
    let tau = (ms.max(0.2) * 0.001) * rate;
    1.0 - (-1.0 / tau).exp()
}

/// Envelope-follower and LFO-modulated nonlinear state-variable auto-wah.
#[derive(Clone, Debug, PartialEq)]
pub struct AutoWah {
    settings: AutoWahSettings,
    rate: f32,
    env: f32,
    atk_c: f32,
    rel_c: f32,
    lfo_phase: f64,
    lfo_step: f64,
    base_hz: Smoother,
    depth: Smoother,
    sensitivity: Smoother,
    k: Smoother,
    level: Smoother,
    mix: Smoother,
    k_target: f32,
    level_target: f32,
    state: [[f64; 2]; 2],
}

impl AutoWah {
    /// Creates a new [`AutoWah`] at `rate` Hz.
    #[must_use]
    pub fn new(settings: AutoWahSettings, rate: u32) -> Self {
        let rate_f = rate.max(1) as f32;
        let base_hz = settings.base_hz.clamp(40.0, 0.45 * rate_f);
        let depth = settings.depth.clamp(0.0, 1.0);
        let sensitivity = settings.sensitivity.clamp(0.0, 1.0);
        let k_target = (2.0 * (1.0 - 0.94 * settings.resonance.clamp(0.0, 1.0))).max(0.08);
        let level_target = db_to_gain_f32(settings.level_db.clamp(-60.0, 24.0));
        let mix = settings.mix.clamp(0.0, 1.0);

        Self {
            settings: AutoWahSettings {
                base_hz,
                depth,
                sensitivity,
                resonance: settings.resonance.clamp(0.0, 1.0),
                mix,
                ..settings
            },
            rate: rate_f,
            env: 0.0,
            atk_c: time_coeff(settings.attack_ms, rate_f),
            rel_c: time_coeff(settings.release_ms, rate_f),
            lfo_phase: 0.0,
            lfo_step: f64::from(settings.lfo_hz.max(0.0)) / f64::from(rate_f),
            base_hz: Smoother::new(base_hz, SMOOTH_TAU_S, rate_f),
            depth: Smoother::new(depth, SMOOTH_TAU_S, rate_f),
            sensitivity: Smoother::new(sensitivity, SMOOTH_TAU_S, rate_f),
            k: Smoother::new(k_target, SMOOTH_TAU_S, rate_f),
            level: Smoother::new(level_target, SMOOTH_TAU_S, rate_f),
            mix: Smoother::new(mix, SMOOTH_TAU_S, rate_f),
            k_target,
            level_target,
            state: [[0.0; 2]; 2],
        }
    }

    /// Updates all settings at `rate` Hz without clearing state or LFO phase.
    pub fn set(&mut self, settings: AutoWahSettings, rate: u32) {
        let rate_f = rate.max(1) as f32;
        if (rate_f - self.rate).abs() > 0.5 {
            self.rate = rate_f;
            self.base_hz.set_tau(SMOOTH_TAU_S, rate_f);
            self.depth.set_tau(SMOOTH_TAU_S, rate_f);
            self.sensitivity.set_tau(SMOOTH_TAU_S, rate_f);
            self.k.set_tau(SMOOTH_TAU_S, rate_f);
            self.level.set_tau(SMOOTH_TAU_S, rate_f);
            self.mix.set_tau(SMOOTH_TAU_S, rate_f);
        }
        let base_hz = settings.base_hz.clamp(40.0, 0.45 * self.rate);
        let depth = settings.depth.clamp(0.0, 1.0);
        let sensitivity = settings.sensitivity.clamp(0.0, 1.0);
        let res = settings.resonance.clamp(0.0, 1.0);
        let mix = settings.mix.clamp(0.0, 1.0);

        self.settings = AutoWahSettings {
            base_hz,
            depth,
            sensitivity,
            resonance: res,
            mix,
            ..settings
        };
        self.atk_c = time_coeff(settings.attack_ms, self.rate);
        self.rel_c = time_coeff(settings.release_ms, self.rate);
        self.lfo_step = f64::from(settings.lfo_hz.max(0.0)) / f64::from(self.rate);
        self.k_target = (2.0 * (1.0 - 0.94 * res)).max(0.08);
        self.level_target = db_to_gain_f32(settings.level_db.clamp(-60.0, 24.0));
    }

    /// Sets the resting center frequency in Hz.
    pub fn set_base_hz(&mut self, hz: f32, rate: u32) {
        let mut s = self.settings;
        s.base_hz = hz;
        self.set(s, rate);
    }

    /// Sets the LFO modulation rate in Hz.
    pub fn set_lfo_hz(&mut self, hz: f32, rate: u32) {
        self.settings.lfo_hz = hz.max(0.0);
        self.lfo_step = f64::from(self.settings.lfo_hz) / f64::from(rate.max(1) as f32);
    }

    /// Sets the LFO modulation depth (`0.0..=1.0`).
    pub fn set_depth(&mut self, depth: f32) {
        self.settings.depth = depth.clamp(0.0, 1.0);
    }

    /// Sets the envelope-follower sensitivity (`0.0..=1.0`).
    pub fn set_sensitivity(&mut self, sensitivity: f32) {
        self.settings.sensitivity = sensitivity.clamp(0.0, 1.0);
    }

    /// Sets the envelope release time in milliseconds.
    pub fn set_release_ms(&mut self, ms: f32, rate: u32) {
        self.settings.release_ms = ms;
        self.rel_c = time_coeff(ms, rate.max(1) as f32);
    }

    /// Sets the filter mode.
    pub fn set_mode(&mut self, mode: AutoWahMode) {
        self.settings.mode = mode;
    }

    /// Sets sweep polarity (`true` = inverted downward sweep).
    pub fn set_invert(&mut self, invert: bool) {
        self.settings.invert = invert;
    }

    /// Sets the normalized LFO phase (`0.0..1.0`).
    pub fn set_lfo_phase(&mut self, phase: f64) {
        self.lfo_phase = phase.rem_euclid(1.0);
    }

    /// Processes stereo audio in place with zero allocations.
    pub fn process(&mut self, io: &mut [[f32; 2]]) {
        if io.is_empty() {
            return;
        }
        let max_fc = 0.45 * self.rate;
        let sign = if self.settings.invert {
            -1.0f32
        } else {
            1.0f32
        };
        let mode = self.settings.mode;
        let inv_rate = 1.0 / f64::from(self.rate);

        for frame in io {
            let base = self.base_hz.tick(self.settings.base_hz);
            let depth = self.depth.tick(self.settings.depth);
            let sens = self.sensitivity.tick(self.settings.sensitivity);
            let k = f64::from(self.k.tick(self.k_target));
            let level = self.level.tick(self.level_target);
            let mix = self.mix.tick(self.settings.mix);

            let det = frame[0].abs().max(frame[1].abs());
            let coeff = if det > self.env {
                self.atk_c
            } else {
                self.rel_c
            };
            self.env = flush_f32(self.env + (det - self.env) * coeff);

            let lfo_unipolar = if self.lfo_step > 0.0 {
                let (_, cos_v) = fast_sin_cos_cycles_f32(self.lfo_phase as f32);
                let next = self.lfo_phase + self.lfo_step;
                self.lfo_phase = if next >= 1.0 { next - 1.0 } else { next };
                0.5 * (1.0 - cos_v)
            } else {
                0.0
            };

            let mod_oct = sign * (4.5 * sens * self.env.min(2.0) + 3.0 * depth * lfo_unipolar);
            let fc = (base * fast_exp2_f32(mod_oct)).clamp(40.0, max_fc);
            let g = (std::f64::consts::PI * f64::from(fc) * inv_rate).tan();
            let a1 = 1.0 / (1.0 + g * (g + k));
            let a2 = g * a1;
            let a3 = g * a2;

            for (x, st) in frame.iter_mut().zip(self.state.iter_mut()) {
                let dry = f64::from(*x);
                let v3 = dry - st[1];
                let v1 = a1 * st[0] + a2 * v3;
                let v2 = st[1] + a2 * st[0] + a3 * v3;
                // Gentle saturation in bandpass node models analog wah inductor compression.
                let v1_sat = f64::from(fast_tanh_f32((v1 as f32) * 0.6)) / 0.6;
                st[0] = 2.0 * v1_sat - st[0];
                st[1] = 2.0 * v2 - st[1];

                let wet = match mode {
                    AutoWahMode::LowPass => v2,
                    AutoWahMode::BandPass => v1 * k.sqrt(),
                    AutoWahMode::HighPass => dry - k * v1 - v2,
                    AutoWahMode::Peak => dry + v1 * (2.0 * k.sqrt()),
                };
                let blended = ((1.0 - f64::from(mix)) * dry + f64::from(mix) * wet) as f32;
                *x = flush_f32(blended * level);
            }
        }
        flush(self.state.as_flattened_mut());
    }

    /// Returns `true` when filter and envelope states are silent.
    #[must_use]
    pub fn is_silent(&self) -> bool {
        self.env < 1e-7 && self.state.iter().flatten().all(|s| s.abs() < 1e-10)
    }

    /// Clears filter and envelope state and resets LFO phase to zero.
    pub fn reset(&mut self) {
        self.env = 0.0;
        self.lfo_phase = 0.0;
        self.state = [[0.0; 2]; 2];
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kontra_dsp_core::contract::assert_block_invariant_and_finite;

    fn rms(buf: &[[f32; 2]]) -> f64 {
        let sum: f64 = buf.iter().map(|s| f64::from(s[0]).powi(2)).sum();
        (sum / buf.len().max(1) as f64).sqrt()
    }

    #[test]
    fn envelope_sensitivity_sweeps_cutoff_up_and_invert_sweeps_down() {
        let make = |sens: f32, invert: bool| {
            AutoWah::new(
                AutoWahSettings {
                    base_hz: 400.0,
                    lfo_hz: 0.0,
                    depth: 0.0,
                    sensitivity: sens,
                    attack_ms: 2.0,
                    release_ms: 80.0,
                    resonance: 0.6,
                    mode: AutoWahMode::BandPass,
                    invert,
                    level_db: 0.0,
                    mix: 1.0,
                },
                48_000,
            )
        };

        // 2400 Hz probe sits far above 400 Hz base; envelope triggers upward sweep toward it.
        let probe = |mut wah: AutoWah, amp: f32| -> f64 {
            let mut io: Vec<[f32; 2]> = (0..12_000)
                .map(|i| {
                    [amp * (std::f64::consts::TAU * 2400.0 * i as f64 / 48_000.0).sin() as f32; 2]
                })
                .collect();
            wah.process(&mut io);
            rms(&io[6000..]) / f64::from(amp)
        };

        let static_ratio = probe(make(0.0, false), 0.7);
        let env_up_ratio = probe(make(1.0, false), 0.7);
        let env_down_ratio = probe(make(1.0, true), 0.7);
        assert!(
            env_up_ratio > static_ratio * 2.0,
            "up={env_up_ratio} static={static_ratio}"
        );
        assert!(
            env_down_ratio < static_ratio * 0.6,
            "down={env_down_ratio} static={static_ratio}"
        );
    }

    #[test]
    fn lfo_modulates_output_amplitude_periodically() {
        let mut wah = AutoWah::new(
            AutoWahSettings {
                base_hz: 300.0,
                lfo_hz: 4.0,
                depth: 0.8,
                sensitivity: 0.0,
                resonance: 0.8,
                mode: AutoWahMode::BandPass,
                ..AutoWahSettings::default()
            },
            48_000,
        );
        let mut io: Vec<[f32; 2]> = (0..24_000)
            .map(|i| [0.5 * (std::f64::consts::TAU * 1000.0 * i as f64 / 48_000.0).sin() as f32; 2])
            .collect();
        wah.process(&mut io);
        let peak_a = rms(&io[5500..6500]); // near 0.125 s (LFO peak)
        let trough = rms(&io[11500..12500]); // near 0.25 s (LFO trough)
        assert!(
            (peak_a / trough.max(1e-6) - 1.0).abs() > 0.3,
            "peak_a={peak_a} trough={trough}"
        );
    }

    #[test]
    fn block_invariant_and_finite() {
        assert_block_invariant_and_finite(
            "AutoWah",
            || AutoWah::new(AutoWahSettings::default(), 48_000),
            512,
            1e-6,
        );
    }
}
