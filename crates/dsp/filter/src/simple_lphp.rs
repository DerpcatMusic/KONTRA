//! Series 1- or 2-pole TPT high-pass and low-pass filter (`Simple LP/HP`).

use kontra_dsp_core::{Smoother, flush, flush_f32};

const SMOOTH_TAU_S: f32 = 0.005;

/// Parameters for [`SimpleLpHp`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SimpleLpHpSettings {
    /// High-pass cutoff in Hz (`<= 1.0` smoothly bypasses the HP stage).
    pub hp_hz: f32,
    /// Low-pass cutoff in Hz (`>= 0.49 * rate` smoothly approaches pass-through).
    pub lp_hz: f32,
    /// Slope order per filter (`1` = 6 dB/oct, `2` = 12 dB/oct Butterworth).
    pub poles: u8,
    /// Linear output gain.
    pub gain: f32,
}

impl Default for SimpleLpHpSettings {
    fn default() -> Self {
        Self {
            hp_hz: 20.0,
            lp_hz: 20_000.0,
            poles: 1,
            gain: 1.0,
        }
    }
}

#[inline]
fn one_pole_coeff(hz: f32, rate: f32, bypass_low: bool) -> f32 {
    if bypass_low && hz <= 1.0 {
        return 0.0;
    }
    let nyq = 0.495 * rate;
    if !bypass_low && hz >= nyq {
        return 1.0;
    }
    let fc = f64::from(hz.clamp(1.0, nyq));
    let g = (std::f64::consts::PI * fc / f64::from(rate)).tan();
    (g / (1.0 + g)) as f32
}

#[inline]
fn svf_g(hz: f32, rate: f32) -> f32 {
    let fc = f64::from(hz.clamp(1.0, 0.48 * rate));
    (std::f64::consts::PI * fc / f64::from(rate)).tan() as f32
}

/// Click-free series high-pass and low-pass filter using trapezoidal integrators.
#[derive(Clone, Debug, PartialEq)]
pub struct SimpleLpHp {
    settings: SimpleLpHpSettings,
    rate: f32,
    hp_a: Smoother,
    lp_a: Smoother,
    hp_g: Smoother,
    lp_g: Smoother,
    gain: Smoother,
    hp_a_target: f32,
    lp_a_target: f32,
    hp_g_target: f32,
    lp_g_target: f32,
    gain_target: f32,
    /// Per-channel state: `[lp1_s, hp1_s, hp2_ic1, hp2_ic2, lp2_ic1, lp2_ic2]`.
    state: [[f64; 6]; 2],
}

impl SimpleLpHp {
    /// Creates a new [`SimpleLpHp`] snapped to `settings` at `rate` Hz.
    #[must_use]
    pub fn new(settings: SimpleLpHpSettings, rate: u32) -> Self {
        let rate_f = rate.max(1) as f32;
        let hp_a = one_pole_coeff(settings.hp_hz, rate_f, true);
        let lp_a = one_pole_coeff(settings.lp_hz, rate_f, false);
        let hp_g = if settings.hp_hz <= 1.0 {
            0.0
        } else {
            svf_g(settings.hp_hz, rate_f)
        };
        let lp_g = svf_g(settings.lp_hz, rate_f);
        let gain = settings.gain;
        Self {
            settings: SimpleLpHpSettings {
                poles: settings.poles.clamp(1, 2),
                ..settings
            },
            rate: rate_f,
            hp_a: Smoother::new(hp_a, SMOOTH_TAU_S, rate_f),
            lp_a: Smoother::new(lp_a, SMOOTH_TAU_S, rate_f),
            hp_g: Smoother::new(hp_g, SMOOTH_TAU_S, rate_f),
            lp_g: Smoother::new(lp_g, SMOOTH_TAU_S, rate_f),
            gain: Smoother::new(gain, SMOOTH_TAU_S, rate_f),
            hp_a_target: hp_a,
            lp_a_target: lp_a,
            hp_g_target: hp_g,
            lp_g_target: lp_g,
            gain_target: gain,
            state: [[0.0; 6]; 2],
        }
    }

    /// Updates all settings at `rate` Hz without resetting filter state.
    pub fn set(&mut self, settings: SimpleLpHpSettings, rate: u32) {
        let next_rate = rate.max(1) as f32;
        if (next_rate - self.rate).abs() > 0.5 {
            self.rate = next_rate;
            self.hp_a.set_tau(SMOOTH_TAU_S, next_rate);
            self.lp_a.set_tau(SMOOTH_TAU_S, next_rate);
            self.hp_g.set_tau(SMOOTH_TAU_S, next_rate);
            self.lp_g.set_tau(SMOOTH_TAU_S, next_rate);
            self.gain.set_tau(SMOOTH_TAU_S, next_rate);
        }
        self.settings = SimpleLpHpSettings {
            poles: settings.poles.clamp(1, 2),
            ..settings
        };
        self.hp_a_target = one_pole_coeff(settings.hp_hz, self.rate, true);
        self.lp_a_target = one_pole_coeff(settings.lp_hz, self.rate, false);
        self.hp_g_target = if settings.hp_hz <= 1.0 {
            0.0
        } else {
            svf_g(settings.hp_hz, self.rate)
        };
        self.lp_g_target = svf_g(settings.lp_hz, self.rate);
        self.gain_target = settings.gain;
    }

    /// Sets the high-pass cutoff in Hz.
    pub fn set_hp_hz(&mut self, hz: f32, rate: u32) {
        let mut next = self.settings;
        next.hp_hz = hz;
        self.set(next, rate);
    }

    /// Sets the low-pass cutoff in Hz.
    pub fn set_lp_hz(&mut self, hz: f32, rate: u32) {
        let mut next = self.settings;
        next.lp_hz = hz;
        self.set(next, rate);
    }

    /// Sets the filter slope (`1` or `2` poles per section).
    pub fn set_poles(&mut self, poles: u8) {
        self.settings.poles = poles.clamp(1, 2);
    }

    /// Processes stereo audio in place with zero allocations.
    pub fn process(&mut self, io: &mut [[f32; 2]]) {
        if io.is_empty() {
            return;
        }
        let settled = (self.hp_a.get() - self.hp_a_target).abs() < 1e-6
            && (self.lp_a.get() - self.lp_a_target).abs() < 1e-6
            && (self.hp_g.get() - self.hp_g_target).abs() < 1e-6
            && (self.lp_g.get() - self.lp_g_target).abs() < 1e-6
            && (self.gain.get() - self.gain_target).abs() < 1e-6;
        if settled && self.is_silent() && io.iter().all(|f| f[0] == 0.0 && f[1] == 0.0) {
            return;
        }

        let poles = self.settings.poles;
        if poles == 1 {
            for frame in io {
                let a_hp = f64::from(self.hp_a.tick(self.hp_a_target));
                let a_lp = f64::from(self.lp_a.tick(self.lp_a_target));
                let g = f64::from(self.gain.tick(self.gain_target));
                for (x, st) in frame.iter_mut().zip(self.state.iter_mut()) {
                    let inp = f64::from(*x);
                    let v_hp = (inp - st[1]) * a_hp;
                    let lp_part = v_hp + st[1];
                    st[1] = lp_part + v_hp;
                    let hp_out = inp - lp_part;

                    let v_lp = (hp_out - st[0]) * a_lp;
                    let lp_out = v_lp + st[0];
                    st[0] = lp_out + v_lp;
                    *x = flush_f32((lp_out * g) as f32);
                }
            }
        } else {
            const K: f64 = std::f64::consts::SQRT_2;
            let lp_bypass = self.settings.lp_hz >= 0.49 * self.rate;
            let hp_bypass = self.settings.hp_hz <= 1.0;
            for frame in io {
                let g_hp = f64::from(self.hp_g.tick(self.hp_g_target));
                let g_lp = f64::from(self.lp_g.tick(self.lp_g_target));
                let gain = f64::from(self.gain.tick(self.gain_target));
                let a1_hp = 1.0 / (1.0 + g_hp * (g_hp + K));
                let a2_hp = g_hp * a1_hp;
                let a3_hp = g_hp * a2_hp;
                let a1_lp = 1.0 / (1.0 + g_lp * (g_lp + K));
                let a2_lp = g_lp * a1_lp;
                let a3_lp = g_lp * a2_lp;

                for (x, st) in frame.iter_mut().zip(self.state.iter_mut()) {
                    let inp = f64::from(*x);
                    let hp_out = if hp_bypass && g_hp < 1e-5 {
                        inp
                    } else {
                        let v3 = inp - st[3];
                        let v1 = a1_hp * st[2] + a2_hp * v3;
                        let v2 = st[3] + a2_hp * st[2] + a3_hp * v3;
                        st[2] = 2.0 * v1 - st[2];
                        st[3] = 2.0 * v2 - st[3];
                        inp - K * v1 - v2
                    };
                    let lp_out = if lp_bypass {
                        hp_out
                    } else {
                        let v3 = hp_out - st[5];
                        let v1 = a1_lp * st[4] + a2_lp * v3;
                        let v2 = st[5] + a2_lp * st[4] + a3_lp * v3;
                        st[4] = 2.0 * v1 - st[4];
                        st[5] = 2.0 * v2 - st[5];
                        v2
                    };
                    *x = flush_f32((lp_out * gain) as f32);
                }
            }
        }
        flush(self.state.as_flattened_mut());
    }

    /// Returns `true` when all filter states have settled below the silence threshold.
    #[must_use]
    pub fn is_silent(&self) -> bool {
        self.state.iter().flatten().all(|s| s.abs() < 1e-10)
    }

    /// Clears all integrator state without altering parameters.
    pub fn reset(&mut self) {
        self.state = [[0.0; 6]; 2];
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kontra_dsp_core::contract::assert_block_invariant_and_finite;

    fn sine_gain_db(settings: SimpleLpHpSettings, freq_hz: f64, rate: u32) -> f64 {
        let mut f = SimpleLpHp::new(settings, rate);
        let n = rate as usize;
        let mut buf: Vec<[f32; 2]> = (0..n)
            .map(|i| {
                [(std::f64::consts::TAU * freq_hz * i as f64 / f64::from(rate)).sin() as f32; 2]
            })
            .collect();
        let ref_pow: f64 = buf[n / 2..].iter().map(|s| f64::from(s[0]).powi(2)).sum();
        f.process(&mut buf);
        let out_pow: f64 = buf[n / 2..].iter().map(|s| f64::from(s[0]).powi(2)).sum();
        10.0 * (out_pow / ref_pow.max(1e-30)).log10()
    }

    #[test]
    fn one_pole_lp_hp_match_6db_per_octave_and_3db_cutoff() {
        let lp_only = SimpleLpHpSettings {
            hp_hz: 1.0,
            lp_hz: 1000.0,
            poles: 1,
            gain: 1.0,
        };
        assert!(sine_gain_db(lp_only, 50.0, 48_000).abs() < 0.1);
        assert!((sine_gain_db(lp_only, 1000.0, 48_000) + 3.01).abs() < 0.15);
        let g4k = sine_gain_db(lp_only, 4000.0, 48_000);
        let g8k = sine_gain_db(lp_only, 8000.0, 48_000);
        assert!(((g4k - g8k) - 6.0).abs() < 0.7, "slope={}", g4k - g8k);

        let hp_only = SimpleLpHpSettings {
            hp_hz: 1000.0,
            lp_hz: 23_900.0,
            poles: 1,
            gain: 1.0,
        };
        assert!((sine_gain_db(hp_only, 1000.0, 48_000) + 3.01).abs() < 0.15);
        assert!(sine_gain_db(hp_only, 10_000.0, 48_000).abs() < 0.25);
        let g250 = sine_gain_db(hp_only, 250.0, 48_000);
        let g125 = sine_gain_db(hp_only, 125.0, 48_000);
        assert!(((g250 - g125) - 6.0).abs() < 0.3, "slope={}", g250 - g125);
    }

    #[test]
    fn two_pole_mode_matches_12db_butterworth_slopes() {
        let s = SimpleLpHpSettings {
            hp_hz: 200.0,
            lp_hz: 2000.0,
            poles: 2,
            gain: 1.0,
        };
        assert!(sine_gain_db(s, 700.0, 48_000).abs() < 0.2);
        assert!((sine_gain_db(s, 2000.0, 48_000) + 3.01).abs() < 0.2);
        let g4k = sine_gain_db(s, 4000.0, 48_000);
        let g8k = sine_gain_db(s, 8000.0, 48_000);
        assert!(((g4k - g8k) - 12.0).abs() < 1.2, "slope={}", g4k - g8k);
        let g100 = sine_gain_db(s, 100.0, 48_000);
        let g50 = sine_gain_db(s, 50.0, 48_000);
        assert!(((g100 - g50) - 12.0).abs() < 0.5, "slope={}", g100 - g50);
    }

    #[test]
    fn block_invariant_and_finite() {
        assert_block_invariant_and_finite(
            "SimpleLpHp",
            || {
                SimpleLpHp::new(
                    SimpleLpHpSettings {
                        hp_hz: 120.0,
                        lp_hz: 4200.0,
                        poles: 2,
                        gain: 0.9,
                    },
                    48_000,
                )
            },
            512,
            1e-6,
        );
    }
}
