//! Nonlinear zero-delay feedback 4-pole transistor ladder (`Monark` LP1/LP2/LP4/BP).

use kontra_dsp_core::{Halfband, Smoother, flush, flush_f32};

const SMOOTH_TAU_S: f32 = 0.005;

/// Tap selection for [`MonarkLadder`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum MonarkMode {
    /// 1-pole low-pass (6 dB/oct).
    Lp1,
    /// 2-pole low-pass (12 dB/oct).
    Lp2,
    /// 4-pole low-pass (24 dB/oct).
    #[default]
    Lp4,
    /// 4-pole band-pass (`4 * (y2 - 2*y3 + y4)`).
    Bp,
}

/// Parameters for [`MonarkLadder`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MonarkSettings {
    /// Filter tap mode.
    pub mode: MonarkMode,
    /// Cutoff frequency in Hz.
    pub hz: f32,
    /// Normalized resonance (`0.0..=1.0`; `>= 0.96` enters self-oscillation).
    pub resonance: f32,
    /// Input drive into the ladder saturator (`>= 0.1`).
    pub drive: f32,
    /// Passband bass compensation (`0.0..=1.0`, `0.5` preserves vintage headroom, `1.0` keeps flat DC).
    pub bass_comp: f32,
    /// Linear output gain.
    pub gain: f32,
}

impl Default for MonarkSettings {
    fn default() -> Self {
        Self {
            mode: MonarkMode::Lp4,
            hz: 1000.0,
            resonance: 0.0,
            drive: 1.0,
            bass_comp: 0.5,
            gain: 1.0,
        }
    }
}

#[inline]
fn solve_stage(rhs: f64, g: f64) -> (f64, f64) {
    let mut y = rhs / (1.0 + g);
    for _ in 0..2 {
        let th = crate::sallen_key::fast_tanh_f64(y);
        let f = y + g * th - rhs;
        let df = 1.0 + g * (1.0 - th * th);
        y -= f / df;
    }
    let th = crate::sallen_key::fast_tanh_f64(y);
    (y, th)
}

#[inline]
#[allow(clippy::too_many_arguments)]
fn step_channel(
    st: &mut [f64; 4],
    x: f64,
    g: f64,
    k: f64,
    drive: f64,
    bass_comp: f64,
    mode: MonarkMode,
) -> f64 {
    let x_d = x * drive;
    let g1 = g / (1.0 + g);
    // Linear ZDF seed for y4 so Newton starts near the fixed point even at high k.
    let g2 = g1 * g1;
    let g3 = g2 * g1;
    let g4 = g2 * g2;
    let one_m = 1.0 - g1;
    let s_acc = one_m * (g3 * st[0] + g2 * st[1] + g1 * st[2] + st[3]);
    let target = x_d * (1.0 + k * bass_comp);
    let mut y4 = (g4 * target + s_acc) / (1.0 + k * g4);

    // 3 outer Newton steps on the feedback loop `F(y4) = y4 - stage4(target - k*y4) = 0`.
    for _ in 0..3 {
        let u = target - k * y4;
        let th0 = crate::sallen_key::fast_tanh_f64(u);
        let (_, th1) = solve_stage(g * th0 + st[0], g);
        let (_, th2) = solve_stage(g * th1 + st[1], g);
        let (_, th3) = solve_stage(g * th2 + st[2], g);
        let (y4_new, th4) = solve_stage(g * th3 + st[3], g);

        let d0 = (1.0 - th0 * th0) * (-k);
        let d1 = (g * d0) / (1.0 + g * (1.0 - th1 * th1));
        let d2 = (g * (1.0 - th1 * th1) * d1) / (1.0 + g * (1.0 - th2 * th2));
        let d3 = (g * (1.0 - th2 * th2) * d2) / (1.0 + g * (1.0 - th3 * th3));
        let d4 = (g * (1.0 - th3 * th3) * d3) / (1.0 + g * (1.0 - th4 * th4));

        let err = y4 - y4_new;
        let denom = (1.0 - d4).max(1e-6);
        y4 -= err / denom;
    }

    // Re-evaluate final consistent trapezoidal integrator states at converged y4.
    let u = target - k * y4;
    let th0 = crate::sallen_key::fast_tanh_f64(u);
    let (y1, th1) = solve_stage(g * th0 + st[0], g);
    let (y2, th2) = solve_stage(g * th1 + st[1], g);
    let (y3, th3) = solve_stage(g * th2 + st[2], g);
    let (y4, th4) = solve_stage(g * th3 + st[3], g);

    st[0] = y1 + g * (th0 - th1);
    st[1] = y2 + g * (th1 - th2);
    st[2] = y3 + g * (th2 - th3);
    st[3] = y4 + g * (th3 - th4);

    let out = match mode {
        MonarkMode::Lp1 => y1,
        MonarkMode::Lp2 => y2,
        MonarkMode::Lp4 => y4,
        MonarkMode::Bp => 4.0 * (y2 - 2.0 * y3 + y4),
    };
    out / drive.max(1e-6)
}

/// Nonlinear 4-pole ZDF transistor ladder with 2x oversampling at `<= 48 kHz`.
#[derive(Clone, Debug, PartialEq)]
pub struct MonarkLadder {
    settings: MonarkSettings,
    rate: f32,
    halfband: Option<Halfband>,
    g: Smoother,
    k: Smoother,
    drive: Smoother,
    bass_comp: Smoother,
    gain: Smoother,
    g_target: f32,
    k_target: f32,
    drive_target: f32,
    bass_comp_target: f32,
    gain_target: f32,
    state: [[f64; 4]; 2],
}

impl MonarkLadder {
    /// Creates a new [`MonarkLadder`] tuned to `settings` at `rate` Hz.
    #[must_use]
    pub fn new(settings: MonarkSettings, rate: u32) -> Self {
        let rate_u = rate.max(1);
        let rate_f = rate_u as f32;
        let halfband = (rate_u <= 48_000).then(|| Halfband::new(rate_u));
        let inner_rate = if halfband.is_some() {
            2.0 * f64::from(rate_f)
        } else {
            f64::from(rate_f)
        };
        let g_target = compute_g(settings.hz, inner_rate);
        let k_target = compute_k(settings.resonance);
        let drive_target = settings.drive.max(0.05);
        let bass_comp_target = settings.bass_comp.clamp(0.0, 1.0);
        let gain_target = settings.gain;

        Self {
            settings: MonarkSettings {
                drive: drive_target,
                bass_comp: bass_comp_target,
                resonance: settings.resonance.clamp(0.0, 1.0),
                ..settings
            },
            rate: rate_f,
            halfband,
            g: Smoother::new(g_target, SMOOTH_TAU_S, rate_f),
            k: Smoother::new(k_target, SMOOTH_TAU_S, rate_f),
            drive: Smoother::new(drive_target, SMOOTH_TAU_S, rate_f),
            bass_comp: Smoother::new(bass_comp_target, SMOOTH_TAU_S, rate_f),
            gain: Smoother::new(gain_target, SMOOTH_TAU_S, rate_f),
            g_target,
            k_target,
            drive_target,
            bass_comp_target,
            gain_target,
            state: [[0.0; 4]; 2],
        }
    }

    /// Updates all settings at `rate` Hz without clearing state.
    pub fn set(&mut self, settings: MonarkSettings, rate: u32) {
        let rate_u = rate.max(1);
        let rate_f = rate_u as f32;
        if (rate_f - self.rate).abs() > 0.5 {
            self.rate = rate_f;
            if rate_u > 48_000 {
                self.halfband = None;
            } else if self.halfband.is_none() {
                self.halfband = Some(Halfband::new(rate_u));
            }
            self.g.set_tau(SMOOTH_TAU_S, rate_f);
            self.k.set_tau(SMOOTH_TAU_S, rate_f);
            self.drive.set_tau(SMOOTH_TAU_S, rate_f);
            self.bass_comp.set_tau(SMOOTH_TAU_S, rate_f);
            self.gain.set_tau(SMOOTH_TAU_S, rate_f);
        }
        let inner_rate = if self.halfband.is_some() {
            2.0 * f64::from(self.rate)
        } else {
            f64::from(self.rate)
        };
        let drive = settings.drive.max(0.05);
        let bass_comp = settings.bass_comp.clamp(0.0, 1.0);
        let res = settings.resonance.clamp(0.0, 1.0);
        self.settings = MonarkSettings {
            drive,
            bass_comp,
            resonance: res,
            ..settings
        };
        self.g_target = compute_g(settings.hz, inner_rate);
        self.k_target = compute_k(res);
        self.drive_target = drive;
        self.bass_comp_target = bass_comp;
        self.gain_target = settings.gain;
    }

    /// Sets the cutoff frequency in Hz.
    pub fn set_cutoff(&mut self, hz: f32, rate: u32) {
        let mut s = self.settings;
        s.hz = hz;
        self.set(s, rate);
    }

    /// Sets normalized resonance (`0.0..=1.0`).
    pub fn set_resonance(&mut self, resonance: f32) {
        let res = resonance.clamp(0.0, 1.0);
        self.settings.resonance = res;
        self.k_target = compute_k(res);
    }

    /// Sets the tap mode (`Lp1`, `Lp2`, `Lp4`, `Bp`).
    pub fn set_mode(&mut self, mode: MonarkMode) {
        self.settings.mode = mode;
    }

    /// Sets the input saturation drive (`>= 0.05`).
    pub fn set_drive(&mut self, drive: f32) {
        let d = drive.max(0.05);
        self.settings.drive = d;
        self.drive_target = d;
    }

    /// Processes stereo audio in place with zero allocations.
    pub fn process(&mut self, io: &mut [[f32; 2]]) {
        if io.is_empty() {
            return;
        }
        let settled = (self.g.get() - self.g_target).abs() < 1e-6
            && (self.k.get() - self.k_target).abs() < 1e-6
            && (self.drive.get() - self.drive_target).abs() < 1e-6
            && (self.bass_comp.get() - self.bass_comp_target).abs() < 1e-6
            && (self.gain.get() - self.gain_target).abs() < 1e-6;
        if settled && self.is_silent() && io.iter().all(|f| f[0] == 0.0 && f[1] == 0.0) {
            return;
        }

        let mode = self.settings.mode;
        if let Some(hb) = &mut self.halfband {
            let state = &mut self.state;
            let (g_s, k_s, d_s, b_s, gn_s) = (
                &mut self.g,
                &mut self.k,
                &mut self.drive,
                &mut self.bass_comp,
                &mut self.gain,
            );
            let (g_t, k_t, d_t, b_t, gn_t) = (
                self.g_target,
                self.k_target,
                self.drive_target,
                self.bass_comp_target,
                self.gain_target,
            );
            let mut sub = 0usize;
            let (mut g, mut k, mut drive, mut comp, mut gain) = (
                f64::from(if settled { g_t } else { g_s.get() }),
                f64::from(if settled { k_t } else { k_s.get() }),
                f64::from(if settled { d_t } else { d_s.get() }),
                f64::from(if settled { b_t } else { b_s.get() }),
                f64::from(if settled { gn_t } else { gn_s.get() }),
            );
            hb.process(io, |[l, r]| {
                if !settled && (sub & 1) == 0 {
                    (g, k, drive, comp, gain) = (
                        f64::from(g_s.tick(g_t)),
                        f64::from(k_s.tick(k_t)),
                        f64::from(d_s.tick(d_t)),
                        f64::from(b_s.tick(b_t)),
                        f64::from(gn_s.tick(gn_t)),
                    );
                }
                sub += 1;
                let out_l = step_channel(&mut state[0], f64::from(l), g, k, drive, comp, mode);
                let out_r = step_channel(&mut state[1], f64::from(r), g, k, drive, comp, mode);
                [
                    flush_f32((out_l * gain) as f32),
                    flush_f32((out_r * gain) as f32),
                ]
            });
        } else {
            let (mut g, mut k, mut drive, mut comp, mut gain) = (
                f64::from(self.g_target),
                f64::from(self.k_target),
                f64::from(self.drive_target),
                f64::from(self.bass_comp_target),
                f64::from(self.gain_target),
            );
            for frame in io {
                if !settled {
                    (g, k, drive, comp, gain) = (
                        f64::from(self.g.tick(self.g_target)),
                        f64::from(self.k.tick(self.k_target)),
                        f64::from(self.drive.tick(self.drive_target)),
                        f64::from(self.bass_comp.tick(self.bass_comp_target)),
                        f64::from(self.gain.tick(self.gain_target)),
                    );
                }
                let out_l = step_channel(
                    &mut self.state[0],
                    f64::from(frame[0]),
                    g,
                    k,
                    drive,
                    comp,
                    mode,
                );
                let out_r = step_channel(
                    &mut self.state[1],
                    f64::from(frame[1]),
                    g,
                    k,
                    drive,
                    comp,
                    mode,
                );
                frame[0] = flush_f32((out_l * gain) as f32);
                frame[1] = flush_f32((out_r * gain) as f32);
            }
        }
        flush(self.state.as_flattened_mut());
    }

    /// Returns `true` when all ladder integrators and oversampler states are silent.
    #[must_use]
    pub fn is_silent(&self) -> bool {
        self.state.iter().flatten().all(|s| s.abs() < 1e-10)
            && self.halfband.as_ref().is_none_or(Halfband::is_silent)
    }

    /// Clears all state without changing settings.
    pub fn reset(&mut self) {
        self.state = [[0.0; 4]; 2];
        if let Some(hb) = &mut self.halfband {
            hb.reset();
        }
    }
}

#[inline]
fn compute_g(hz: f32, inner_rate: f64) -> f32 {
    let fc = f64::from(hz).clamp(5.0, 0.45 * inner_rate);
    (std::f64::consts::PI * fc / inner_rate).tan() as f32
}

#[inline]
fn compute_k(resonance: f32) -> f32 {
    let r = resonance.clamp(0.0, 1.0);
    4.0 * r + 0.35 * r * r * r * r
}

#[cfg(test)]
mod tests {
    use super::*;
    use kontra_dsp_core::contract::assert_block_invariant_and_finite;

    fn sine_gain_db(mode: MonarkMode, hz: f32, res: f32, probe_hz: f64, level: f32) -> f64 {
        let mut f = MonarkLadder::new(
            MonarkSettings {
                mode,
                hz,
                resonance: res,
                drive: 1.0,
                bass_comp: 0.5,
                gain: 1.0,
            },
            48_000,
        );
        let n = 24_000usize;
        let mut buf: Vec<[f32; 2]> = (0..n)
            .map(|i| {
                [level * (std::f64::consts::TAU * probe_hz * i as f64 / 48_000.0).sin() as f32; 2]
            })
            .collect();
        let ref_pow: f64 = buf[n / 2..].iter().map(|s| f64::from(s[0]).powi(2)).sum();
        f.process(&mut buf);
        let out_pow: f64 = buf[n / 2..].iter().map(|s| f64::from(s[0]).powi(2)).sum();
        10.0 * (out_pow / ref_pow.max(1e-30)).log10()
    }

    #[test]
    fn lp1_lp2_lp4_bp_match_expected_slopes() {
        let s1 = sine_gain_db(MonarkMode::Lp1, 1000.0, 0.0, 4000.0, 0.01)
            - sine_gain_db(MonarkMode::Lp1, 1000.0, 0.0, 8000.0, 0.01);
        assert!((s1 - 6.0).abs() < 1.0, "LP1 slope={s1}");

        let s2 = sine_gain_db(MonarkMode::Lp2, 1000.0, 0.0, 4000.0, 0.01)
            - sine_gain_db(MonarkMode::Lp2, 1000.0, 0.0, 8000.0, 0.01);
        assert!((s2 - 12.0).abs() < 1.5, "LP2 slope={s2}");

        let s4 = sine_gain_db(MonarkMode::Lp4, 1000.0, 0.0, 4000.0, 0.01)
            - sine_gain_db(MonarkMode::Lp4, 1000.0, 0.0, 8000.0, 0.01);
        assert!((s4 - 24.0).abs() < 2.5, "LP4 slope={s4}");

        let bp_pass = sine_gain_db(MonarkMode::Bp, 1000.0, 0.0, 1000.0, 0.01);
        let bp_low = sine_gain_db(MonarkMode::Bp, 1000.0, 0.0, 100.0, 0.01);
        let bp_high = sine_gain_db(MonarkMode::Bp, 1000.0, 0.0, 10_000.0, 0.01);
        assert!(bp_pass > bp_low + 25.0, "pass={bp_pass} low={bp_low}");
        assert!(bp_pass > bp_high + 25.0, "pass={bp_pass} high={bp_high}");
    }

    #[test]
    fn resonance_self_oscillates_and_stays_bounded_under_heavy_drive() {
        let mut f = MonarkLadder::new(
            MonarkSettings {
                mode: MonarkMode::Lp4,
                hz: 1000.0,
                resonance: 1.0,
                drive: 2.0,
                bass_comp: 0.7,
                gain: 1.0,
            },
            48_000,
        );
        let mut io = vec![[0.0f32; 2]; 24_000];
        io[0] = [0.1, 0.1];
        f.process(&mut io);
        let tail_peak = io[18_000..]
            .iter()
            .map(|s| s[0].abs())
            .fold(0.0f32, f32::max);
        assert!(tail_peak > 0.05 && tail_peak < 3.0, "tail_peak={tail_peak}");
    }

    #[test]
    fn block_invariant_and_finite() {
        assert_block_invariant_and_finite(
            "MonarkLadder",
            || {
                MonarkLadder::new(
                    MonarkSettings {
                        mode: MonarkMode::Lp4,
                        hz: 1200.0,
                        resonance: 0.6,
                        drive: 1.5,
                        bass_comp: 0.5,
                        gain: 1.0,
                    },
                    48_000,
                )
            },
            512,
            1e-5,
        );
    }

    #[test]
    fn fast_tanh_monark_step_matches_libm_f64_reference_below_80db() {
        fn ref_solve(rhs: f64, g: f64) -> (f64, f64) {
            let mut y = rhs / (1.0 + g);
            for _ in 0..2 {
                let th = y.tanh();
                let f = y + g * th - rhs;
                let df = 1.0 + g * (1.0 - th * th);
                y -= f / df;
            }
            (y, y.tanh())
        }
        fn ref_step(
            st: &mut [f64; 4],
            x: f64,
            g: f64,
            k: f64,
            drive: f64,
            bass_comp: f64,
            mode: MonarkMode,
        ) -> f64 {
            let x_d = x * drive;
            let g1 = g / (1.0 + g);
            let g2 = g1 * g1;
            let g3 = g2 * g1;
            let g4 = g2 * g2;
            let s_acc = (1.0 - g1) * (g3 * st[0] + g2 * st[1] + g1 * st[2] + st[3]);
            let target = x_d * (1.0 + k * bass_comp);
            let mut y4 = (g4 * target + s_acc) / (1.0 + k * g4);
            for _ in 0..3 {
                let u = target - k * y4;
                let th0 = u.tanh();
                let (_, th1) = ref_solve(g * th0 + st[0], g);
                let (_, th2) = ref_solve(g * th1 + st[1], g);
                let (_, th3) = ref_solve(g * th2 + st[2], g);
                let (y4_new, th4) = ref_solve(g * th3 + st[3], g);
                let d0 = (1.0 - th0 * th0) * (-k);
                let d1 = (g * d0) / (1.0 + g * (1.0 - th1 * th1));
                let d2 = (g * (1.0 - th1 * th1) * d1) / (1.0 + g * (1.0 - th2 * th2));
                let d3 = (g * (1.0 - th2 * th2) * d2) / (1.0 + g * (1.0 - th3 * th3));
                let d4 = (g * (1.0 - th3 * th3) * d3) / (1.0 + g * (1.0 - th4 * th4));
                y4 -= (y4 - y4_new) / (1.0 - d4).max(1e-6);
            }
            let u = target - k * y4;
            let th0 = u.tanh();
            let (y1, th1) = ref_solve(g * th0 + st[0], g);
            let (y2, th2) = ref_solve(g * th1 + st[1], g);
            let (y3, th3) = ref_solve(g * th2 + st[2], g);
            let (y4, th4) = ref_solve(g * th3 + st[3], g);
            st[0] = y1 + g * (th0 - th1);
            st[1] = y2 + g * (th1 - th2);
            st[2] = y3 + g * (th2 - th3);
            st[3] = y4 + g * (th3 - th4);
            let out = match mode {
                MonarkMode::Lp1 => y1,
                MonarkMode::Lp2 => y2,
                MonarkMode::Lp4 => y4,
                MonarkMode::Bp => 4.0 * (y2 - 2.0 * y3 + y4),
            };
            out / drive.max(1e-6)
        }
        let g = f64::from(compute_g(1000.0, 96_000.0));
        let k = f64::from(compute_k(0.75));
        for mode in [
            MonarkMode::Lp1,
            MonarkMode::Lp2,
            MonarkMode::Lp4,
            MonarkMode::Bp,
        ] {
            let (mut st_fast, mut st_ref) = ([0.0f64; 4], [0.0f64; 4]);
            let mut max_err = 0.0f64;
            for n in 0..1024 {
                let x = 0.6 * (std::f64::consts::TAU * 220.0 * f64::from(n) / 96_000.0).sin()
                    + 0.35 * (std::f64::consts::TAU * 880.0 * f64::from(n) / 96_000.0).cos();
                let yf = step_channel(&mut st_fast, x, g, k, 1.8, 0.5, mode);
                let yr = ref_step(&mut st_ref, x, g, k, 1.8, 0.5, mode);
                max_err = max_err.max((yf - yr).abs());
            }
            assert!(max_err < 1e-4, "{mode:?} max_err={max_err:.3e}");
        }
    }
}
