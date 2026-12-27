//! Nonlinear 2-pole Daft resonant filter (`Daft LP`, `Daft HP`) with feedback saturation.

use kontra_dsp_core::{Halfband, Smoother, finite_clamp, finite_clamp_f64, flush, flush_f32};

const SMOOTH_TAU_S: f32 = 0.005;

/// Pass selection for [`DaftFilter`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum DaftMode {
    /// 12 dB/oct resonant low-pass.
    #[default]
    Low,
    /// 12 dB/oct resonant high-pass.
    High,
}

/// Parameters for [`DaftFilter`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DaftSettings {
    /// Low-pass or high-pass response.
    pub mode: DaftMode,
    /// Cutoff frequency in Hz.
    pub hz: f32,
    /// Normalized resonance (`0.0..=1.0`).
    pub resonance: f32,
    /// Input/feedback saturation drive (`>= 0.1`).
    pub drive: f32,
    /// Linear output gain.
    pub gain: f32,
}

impl Default for DaftSettings {
    fn default() -> Self {
        Self {
            mode: DaftMode::Low,
            hz: 1000.0,
            resonance: 0.35,
            drive: 1.5,
            gain: 1.0,
        }
    }
}

#[inline]
fn daft_step(st: &mut [f64; 2], x: f64, g: f64, k: f64, drive: f64, mode: DaftMode) -> f64 {
    let x = if x.is_finite() { x } else { 0.0 };
    let xd = crate::sallen_key::fast_tanh_f64(x * drive);
    let a1 = 1.0 / (1.0 + g * (g + k));
    let a2 = g * a1;
    let a3 = g * a2;
    let v3 = xd - st[1];
    let v1 = a1 * st[0] + a2 * v3;
    let v1_nl = crate::sallen_key::fast_tanh_f64(v1 * 1.15) * (1.0 / 1.15);
    let v2 = st[1] + a2 * st[0] + a3 * v3;
    st[0] = 2.0 * v1_nl - st[0];
    st[1] = 2.0 * v2 - st[1];
    if !st[0].is_finite() || !st[1].is_finite() {
        *st = [0.0; 2];
        return 0.0;
    }
    let raw = match mode {
        DaftMode::Low => v2,
        DaftMode::High => xd - k * v1_nl - v2,
    };
    raw / drive.max(1e-6)
}

/// 2x oversampled (at `<= 48 kHz`) nonlinear Daft 2-pole filter.
#[derive(Clone, Debug, PartialEq)]
pub struct DaftFilter {
    settings: DaftSettings,
    rate: f32,
    halfband: Option<Halfband>,
    g: Smoother,
    k: Smoother,
    drive: Smoother,
    gain: Smoother,
    g_target: f32,
    k_target: f32,
    drive_target: f32,
    gain_target: f32,
    state: [[f64; 2]; 2],
}

#[inline]
fn sanitize_daft(mut s: DaftSettings, inner: f64) -> DaftSettings {
    use kontra_dsp_core::finite_clamp as fc;
    let hi = ((0.45 * inner) as f32).max(5.0);
    s.hz = fc(s.hz, 5.0, hi, 1000.0);
    s.resonance = fc(s.resonance, 0.0, 1.0, 0.35);
    s.drive = fc(s.drive, 0.05, 64.0, 1.5);
    s.gain = fc(s.gain, 0.0, 16.0, 1.0);
    s
}

impl DaftFilter {
    /// Creates a new [`DaftFilter`] initialized at `rate` Hz.
    #[must_use]
    pub fn new(settings: DaftSettings, rate: u32) -> Self {
        let rate_u = rate.max(1);
        let rate_f = rate_u as f32;
        let halfband = (rate_u <= 48_000).then(|| Halfband::new(rate_u));
        let inner = if halfband.is_some() {
            2.0 * f64::from(rate_f)
        } else {
            f64::from(rate_f)
        };
        let s = sanitize_daft(settings, inner);
        let (g_target, k_target) = (compute_g(s.hz, inner), compute_k(s.resonance));
        Self {
            settings: s,
            rate: rate_f,
            halfband,
            g: Smoother::new(g_target, SMOOTH_TAU_S, rate_f),
            k: Smoother::new(k_target, SMOOTH_TAU_S, rate_f),
            drive: Smoother::new(s.drive, SMOOTH_TAU_S, rate_f),
            gain: Smoother::new(s.gain, SMOOTH_TAU_S, rate_f),
            g_target,
            k_target,
            drive_target: s.drive,
            gain_target: s.gain,
            state: [[0.0; 2]; 2],
        }
    }

    /// Updates all settings at `rate` Hz without clearing filter state.
    pub fn set(&mut self, settings: DaftSettings, rate: u32) {
        let rate_u = rate.max(1);
        let rate_f = rate_u as f32;
        if (rate_f - self.rate).abs() > 0.5 {
            self.rate = rate_f;
            if rate_u > 48_000 {
                self.halfband = None;
            } else if self.halfband.is_none() {
                self.halfband = Some(Halfband::new(rate_u));
            }
            for sm in [&mut self.g, &mut self.k, &mut self.drive, &mut self.gain] {
                sm.set_tau(SMOOTH_TAU_S, rate_f);
            }
        }
        let inner = if self.halfband.is_some() {
            2.0 * f64::from(self.rate)
        } else {
            f64::from(self.rate)
        };
        let s = sanitize_daft(settings, inner);
        self.settings = s;
        (
            self.g_target,
            self.k_target,
            self.drive_target,
            self.gain_target,
        ) = (
            compute_g(s.hz, inner),
            compute_k(s.resonance),
            s.drive,
            s.gain,
        );
    }

    /// Sets cutoff frequency in Hz.
    pub fn set_cutoff(&mut self, hz: f32, rate: u32) {
        let mut s = self.settings;
        s.hz = hz;
        self.set(s, rate);
    }

    /// Sets resonance (`0.0..=1.0`).
    pub fn set_resonance(&mut self, resonance: f32) {
        let res = finite_clamp(resonance, 0.0, 1.0, 0.35);
        self.settings.resonance = res;
        self.k_target = compute_k(res);
    }

    /// Sets drive (`>= 0.05`).
    pub fn set_drive(&mut self, drive: f32) {
        let d = finite_clamp(drive, 0.05, 64.0, 1.5);
        self.settings.drive = d;
        self.drive_target = d;
    }

    /// Sets the pass mode (`Low` or `High`).
    pub fn set_mode(&mut self, mode: DaftMode) {
        self.settings.mode = mode;
    }

    /// Processes stereo audio in place with zero allocations.
    pub fn process(&mut self, io: &mut [[f32; 2]]) {
        if io.is_empty() {
            return;
        }
        let settled = (self.g.get() - self.g_target).abs() < 1e-6
            && (self.k.get() - self.k_target).abs() < 1e-6
            && (self.drive.get() - self.drive_target).abs() < 1e-6
            && (self.gain.get() - self.gain_target).abs() < 1e-6;
        if settled && self.is_silent() && io.iter().all(|f| f[0] == 0.0 && f[1] == 0.0) {
            return;
        }

        let mode = self.settings.mode;
        if let Some(hb) = &mut self.halfband {
            let state = &mut self.state;
            let (g_s, k_s, d_s, gn_s) = (&mut self.g, &mut self.k, &mut self.drive, &mut self.gain);
            let (g_t, k_t, d_t, gn_t) = (
                self.g_target,
                self.k_target,
                self.drive_target,
                self.gain_target,
            );
            let mut sub = 0usize;
            let (mut g, mut k, mut drive, mut gain) = (
                f64::from(if settled { g_t } else { g_s.get() }),
                f64::from(if settled { k_t } else { k_s.get() }),
                f64::from(if settled { d_t } else { d_s.get() }),
                f64::from(if settled { gn_t } else { gn_s.get() }),
            );
            hb.process(io, |[l, r]| {
                if !settled && (sub & 1) == 0 {
                    (g, k, drive, gain) = (
                        f64::from(g_s.tick(g_t)),
                        f64::from(k_s.tick(k_t)),
                        f64::from(d_s.tick(d_t)),
                        f64::from(gn_s.tick(gn_t)),
                    );
                }
                sub += 1;
                [
                    flush_f32(
                        (daft_step(&mut state[0], f64::from(l), g, k, drive, mode) * gain) as f32,
                    ),
                    flush_f32(
                        (daft_step(&mut state[1], f64::from(r), g, k, drive, mode) * gain) as f32,
                    ),
                ]
            });
        } else {
            let (mut g, mut k, mut drive, mut gain) = (
                f64::from(self.g_target),
                f64::from(self.k_target),
                f64::from(self.drive_target),
                f64::from(self.gain_target),
            );
            for frame in io {
                if !settled {
                    (g, k, drive, gain) = (
                        f64::from(self.g.tick(self.g_target)),
                        f64::from(self.k.tick(self.k_target)),
                        f64::from(self.drive.tick(self.drive_target)),
                        f64::from(self.gain.tick(self.gain_target)),
                    );
                }
                frame[0] = flush_f32(
                    (daft_step(&mut self.state[0], f64::from(frame[0]), g, k, drive, mode) * gain)
                        as f32,
                );
                frame[1] = flush_f32(
                    (daft_step(&mut self.state[1], f64::from(frame[1]), g, k, drive, mode) * gain)
                        as f32,
                );
            }
        }
        flush(self.state.as_flattened_mut());
    }

    /// Returns `true` when filter and oversampler states are quiet.
    #[must_use]
    pub fn is_silent(&self) -> bool {
        self.state.iter().flatten().all(|s| s.abs() < 1e-10)
            && self.halfband.as_ref().is_none_or(Halfband::is_silent)
    }

    /// Clears all state without changing settings.
    pub fn reset(&mut self) {
        self.state = [[0.0; 2]; 2];
        if let Some(hb) = &mut self.halfband {
            hb.reset();
        }
    }
}

#[inline]
fn compute_g(hz: f32, inner_rate: f64) -> f32 {
    let hi = (0.45 * inner_rate).max(5.0);
    let fc = finite_clamp_f64(f64::from(hz), 5.0_f64.min(hi), hi, 1000.0_f64.min(hi));
    (std::f64::consts::PI * fc / inner_rate).tan() as f32
}

#[inline]
fn compute_k(res: f32) -> f32 {
    let r = finite_clamp(res, 0.0, 1.0, 0.35);
    (std::f64::consts::SQRT_2 * (1.0 - 0.96 * f64::from(r))).max(0.04) as f32
}

#[cfg(test)]
mod tests {
    use super::*;
    use kontra_dsp_core::contract::assert_block_invariant_and_finite;

    fn sine_gain_db(mode: DaftMode, probe_hz: f64, res: f32, drive: f32, level: f32) -> f64 {
        let mut f = DaftFilter::new(
            DaftSettings {
                mode,
                hz: 1000.0,
                resonance: res,
                drive,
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
    fn lp_and_hp_roll_off_12db_per_octave_and_saturate_peaks() {
        let lp_slope = sine_gain_db(DaftMode::Low, 4000.0, 0.0, 1.0, 0.01)
            - sine_gain_db(DaftMode::Low, 8000.0, 0.0, 1.0, 0.01);
        assert!((lp_slope - 12.0).abs() < 1.5, "lp_slope={lp_slope}");

        let hp_slope = sine_gain_db(DaftMode::High, 250.0, 0.0, 1.0, 0.01)
            - sine_gain_db(DaftMode::High, 125.0, 0.0, 1.0, 0.01);
        assert!((hp_slope - 12.0).abs() < 1.5, "hp_slope={hp_slope}");

        let small = sine_gain_db(DaftMode::Low, 1000.0, 0.9, 2.0, 0.01);
        let loud = sine_gain_db(DaftMode::Low, 1000.0, 0.9, 2.0, 1.0);
        assert!(small > loud + 4.0, "small={small} loud={loud}");
    }

    #[test]
    fn block_invariant_and_finite() {
        assert_block_invariant_and_finite(
            "DaftFilter",
            || DaftFilter::new(DaftSettings::default(), 48_000),
            512,
            1e-5,
        );
    }

    #[test]
    fn fast_tanh_daft_step_matches_libm_f64_reference_below_80db() {
        fn ref_step(st: &mut [f64; 2], x: f64, g: f64, k: f64, drive: f64, mode: DaftMode) -> f64 {
            let xd = (x * drive).tanh();
            let a1 = 1.0 / (1.0 + g * (g + k));
            let a2 = g * a1;
            let a3 = g * a2;
            let v3 = xd - st[1];
            let v1 = a1 * st[0] + a2 * v3;
            let v1_nl = (v1 * 1.15).tanh() / 1.15;
            let v2 = st[1] + a2 * st[0] + a3 * v3;
            st[0] = 2.0 * v1_nl - st[0];
            st[1] = 2.0 * v2 - st[1];
            let raw = match mode {
                DaftMode::Low => v2,
                DaftMode::High => xd - k * v1_nl - v2,
            };
            raw / drive.max(1e-6)
        }
        let g = f64::from(compute_g(1200.0, 96_000.0));
        let k = f64::from(compute_k(0.75));
        for mode in [DaftMode::Low, DaftMode::High] {
            let (mut st_fast, mut st_ref) = ([0.0f64; 2], [0.0f64; 2]);
            let mut max_err = 0.0f64;
            for n in 0..1024 {
                let x = 0.7 * (std::f64::consts::TAU * 330.0 * f64::from(n) / 96_000.0).sin()
                    + 0.4 * (std::f64::consts::TAU * 1100.0 * f64::from(n) / 96_000.0).cos();
                let yf = daft_step(&mut st_fast, x, g, k, 2.2, mode);
                let yr = ref_step(&mut st_ref, x, g, k, 2.2, mode);
                max_err = max_err.max((yf - yr).abs());
            }
            assert!(max_err < 1e-4, "{mode:?} max_err={max_err:.3e}");
        }
    }
}
