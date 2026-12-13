//! True parallel and serial dual state-variable filters (`SV Par. LP/HP`, `SV Par. BP/BP`, `SV Ser. LP/HP`).

use kontra_dsp_core::{Smoother, finite_clamp, flush, flush_f32};

const SMOOTH_TAU_S: f32 = 0.005;

/// Routing topology for [`SvDual`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SvDualMode {
    /// Parallel low-pass (filter 1) and high-pass (filter 2), blended by `morph`.
    #[default]
    ParLpHp,
    /// Parallel band-pass (filter 1) and band-pass (filter 2), blended by `morph`.
    ParBpBp,
    /// Serial low-pass (filter 1) into high-pass (filter 2).
    SerLpHp,
}

/// Parameters for [`SvDual`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SvDualSettings {
    /// Dual routing topology.
    pub mode: SvDualMode,
    /// Center cutoff frequency in Hz.
    pub hz: f32,
    /// Separation between the two filters in octaves (`0.0..=6.0`).
    /// Filter 1 sits at `hz * 2^(-0.5*bw)` (or `+0.5*bw` for `SerLpHp` LP),
    /// and filter 2 at `hz * 2^(+0.5*bw)` (or `-0.5*bw` for `SerLpHp` HP),
    /// unless overridden via [`SvDual::set_cutoffs`].
    pub bandwidth: f32,
    /// Normalized resonance (`0.0..=1.0`).
    pub resonance: f32,
    /// Parallel mix between filter 1 (`0.0`) and filter 2 (`1.0`); ignored in `SerLpHp`.
    pub morph: f32,
    /// Linear output gain.
    pub gain: f32,
}

impl Default for SvDualSettings {
    fn default() -> Self {
        Self {
            mode: SvDualMode::ParLpHp,
            hz: 1000.0,
            bandwidth: 1.0,
            resonance: 0.25,
            morph: 0.5,
            gain: 1.0,
        }
    }
}

#[derive(Clone, Copy)]
enum Tap {
    Low,
    High,
    Band,
}

#[inline]
fn svf_step(x: f64, st: &mut [f64; 2], g: f64, k: f64, tap: Tap) -> f64 {
    let a1 = 1.0 / (1.0 + g * (g + k));
    let a2 = g * a1;
    let a3 = g * a2;
    let v3 = x - st[1];
    let v1 = a1 * st[0] + a2 * v3;
    let v2 = st[1] + a2 * st[0] + a3 * v3;
    st[0] = 2.0 * v1 - st[0];
    st[1] = 2.0 * v2 - st[1];
    match tap {
        Tap::Low => v2,
        Tap::Band => v1,
        Tap::High => x - k * v1 - v2,
    }
}

#[inline]
fn compute_cutoffs(mode: SvDualMode, hz: f32, bw: f32, rate: f32) -> (f32, f32) {
    let half_oct = 0.5 * bw.clamp(-6.0, 6.0);
    let ratio = half_oct.exp2();
    let max_hz = (0.48 * rate).max(10.0);
    match mode {
        SvDualMode::SerLpHp => (
            (hz * ratio).clamp(10.0, max_hz),
            (hz / ratio).clamp(10.0, max_hz),
        ),
        SvDualMode::ParLpHp | SvDualMode::ParBpBp => (
            (hz / ratio).clamp(10.0, max_hz),
            (hz * ratio).clamp(10.0, max_hz),
        ),
    }
}

#[inline]
fn cutoff_to_g(hz: f32, rate: f32) -> f32 {
    let max_hz = (0.48 * rate).max(10.0);
    let fc = f64::from(hz.clamp(10.0, max_hz));
    (std::f64::consts::PI * fc / f64::from(rate)).tan() as f32
}

#[inline]
fn res_to_k(res: f32) -> f32 {
    (2.0 * (1.0 - res.clamp(0.0, 0.992))).max(0.016)
}

/// Click-free dual ZDF SVF processor (`ParLpHp`, `ParBpBp`, `SerLpHp`).
#[derive(Clone, Debug, PartialEq)]
pub struct SvDual {
    settings: SvDualSettings,
    rate: f32,
    explicit_cutoffs: Option<[f32; 2]>,
    g1: Smoother,
    g2: Smoother,
    k: Smoother,
    morph: Smoother,
    gain: Smoother,
    g1_target: f32,
    g2_target: f32,
    k_target: f32,
    morph_target: f32,
    gain_target: f32,
    /// `[filter1_ic1, filter1_ic2, filter2_ic1, filter2_ic2]` per channel.
    state: [[f64; 4]; 2],
}

impl SvDual {
    /// Creates a new [`SvDual`] initialized at `rate` Hz.
    #[must_use]
    pub fn new(settings: SvDualSettings, rate: u32) -> Self {
        let rate_f = rate.max(8_000) as f32;
        let hz = finite_clamp(settings.hz, 10.0, 0.48 * rate_f, 1000.0);
        let bandwidth = finite_clamp(settings.bandwidth, -6.0, 8.0, 1.0);
        let res = finite_clamp(settings.resonance, 0.0, 1.0, 0.0);
        let morph = finite_clamp(settings.morph, 0.0, 1.0, 0.5);
        let gain = finite_clamp(settings.gain, 0.0, 16.0, 1.0);
        let (f1, f2) = compute_cutoffs(settings.mode, hz, bandwidth, rate_f);
        let g1 = cutoff_to_g(f1, rate_f);
        let g2 = cutoff_to_g(f2, rate_f);
        let k = res_to_k(res);
        Self {
            settings: SvDualSettings {
                hz,
                bandwidth,
                resonance: res,
                morph,
                gain,
                ..settings
            },
            rate: rate_f,
            explicit_cutoffs: None,
            g1: Smoother::new(g1, SMOOTH_TAU_S, rate_f),
            g2: Smoother::new(g2, SMOOTH_TAU_S, rate_f),
            k: Smoother::new(k, SMOOTH_TAU_S, rate_f),
            morph: Smoother::new(morph, SMOOTH_TAU_S, rate_f),
            gain: Smoother::new(gain, SMOOTH_TAU_S, rate_f),
            g1_target: g1,
            g2_target: g2,
            k_target: k,
            morph_target: morph,
            gain_target: gain,
            state: [[0.0; 4]; 2],
        }
    }

    /// Updates all settings at `rate` Hz (clears any explicit cutoff override).
    pub fn set(&mut self, settings: SvDualSettings, rate: u32) {
        let rate_f = rate.max(8_000) as f32;
        if (rate_f - self.rate).abs() > 0.5 {
            self.rate = rate_f;
            self.g1.set_tau(SMOOTH_TAU_S, rate_f);
            self.g2.set_tau(SMOOTH_TAU_S, rate_f);
            self.k.set_tau(SMOOTH_TAU_S, rate_f);
            self.morph.set_tau(SMOOTH_TAU_S, rate_f);
            self.gain.set_tau(SMOOTH_TAU_S, rate_f);
        }
        let hz = finite_clamp(settings.hz, 10.0, 0.48 * self.rate, 1000.0);
        let bandwidth = finite_clamp(settings.bandwidth, 0.0, 8.0, 1.0);
        let morph = finite_clamp(settings.morph, 0.0, 1.0, 0.5);
        let res = finite_clamp(settings.resonance, 0.0, 1.0, 0.0);
        let gain = finite_clamp(settings.gain, 0.0, 16.0, 1.0);
        self.settings = SvDualSettings {
            hz,
            bandwidth,
            resonance: res,
            morph,
            gain,
            ..settings
        };
        self.explicit_cutoffs = None;
        let (f1, f2) = compute_cutoffs(settings.mode, hz, bandwidth, self.rate);
        self.g1_target = cutoff_to_g(f1, self.rate);
        self.g2_target = cutoff_to_g(f2, self.rate);
        self.k_target = res_to_k(res);
        self.morph_target = morph;
        self.gain_target = gain;
    }

    /// Directly specifies both filter cutoffs (`filter1_hz`, `filter2_hz`) in Hz.
    pub fn set_cutoffs(&mut self, filter1_hz: f32, filter2_hz: f32, rate: u32) {
        let rate_f = rate.max(8_000) as f32;
        let f1 = finite_clamp(filter1_hz, 10.0, 0.48 * rate_f, 1000.0);
        let f2 = finite_clamp(filter2_hz, 10.0, 0.48 * rate_f, 1000.0);
        self.rate = rate_f;
        self.explicit_cutoffs = Some([f1, f2]);
        self.g1_target = cutoff_to_g(f1, rate_f);
        self.g2_target = cutoff_to_g(f2, rate_f);
    }

    /// Sets the center cutoff frequency in Hz.
    pub fn set_cutoff(&mut self, hz: f32, rate: u32) {
        let mut s = self.settings;
        s.hz = hz;
        self.set(s, rate);
    }

    /// Sets the separation bandwidth in octaves.
    pub fn set_bandwidth(&mut self, bandwidth: f32, rate: u32) {
        let mut s = self.settings;
        s.bandwidth = bandwidth;
        self.set(s, rate);
    }

    /// Sets normalized resonance (`0.0..=1.0`).
    pub fn set_resonance(&mut self, resonance: f32) {
        let res = finite_clamp(resonance, 0.0, 1.0, 0.0);
        self.settings.resonance = res;
        self.k_target = res_to_k(res);
    }

    /// Sets the parallel blend (`0.0` = filter 1, `1.0` = filter 2).
    pub fn set_morph(&mut self, morph: f32) {
        let m = finite_clamp(morph, 0.0, 1.0, 0.5);
        self.settings.morph = m;
        self.morph_target = m;
    }

    /// Sets the routing topology (`ParLpHp`, `ParBpBp`, `SerLpHp`).
    pub fn set_mode(&mut self, mode: SvDualMode) {
        self.settings.mode = mode;
        if self.explicit_cutoffs.is_none() {
            let (f1, f2) =
                compute_cutoffs(mode, self.settings.hz, self.settings.bandwidth, self.rate);
            self.g1_target = cutoff_to_g(f1, self.rate);
            self.g2_target = cutoff_to_g(f2, self.rate);
        }
    }

    /// Processes stereo audio in place with zero allocations.
    pub fn process(&mut self, io: &mut [[f32; 2]]) {
        if io.is_empty() {
            return;
        }
        let settled = (self.g1.get() - self.g1_target).abs() < 1e-6
            && (self.g2.get() - self.g2_target).abs() < 1e-6
            && (self.k.get() - self.k_target).abs() < 1e-6
            && (self.morph.get() - self.morph_target).abs() < 1e-6
            && (self.gain.get() - self.gain_target).abs() < 1e-6;
        if settled && self.is_silent() && io.iter().all(|f| f[0] == 0.0 && f[1] == 0.0) {
            return;
        }

        let mode = self.settings.mode;
        for frame in io {
            let g1 = f64::from(self.g1.tick(self.g1_target));
            let g2 = f64::from(self.g2.tick(self.g2_target));
            let k = f64::from(self.k.tick(self.k_target));
            let m = f64::from(self.morph.tick(self.morph_target));
            let gain = f64::from(self.gain.tick(self.gain_target));

            for (x, st) in frame.iter_mut().zip(self.state.iter_mut()) {
                let inp = if x.is_finite() { f64::from(*x) } else { 0.0 };
                let mut s1 = [st[0], st[1]];
                let mut s2 = [st[2], st[3]];
                let y = match mode {
                    SvDualMode::ParLpHp => {
                        let y1 = svf_step(inp, &mut s1, g1, k, Tap::Low);
                        let y2 = svf_step(inp, &mut s2, g2, k, Tap::High);
                        (1.0 - m) * y1 + m * y2
                    }
                    SvDualMode::ParBpBp => {
                        let y1 = svf_step(inp, &mut s1, g1, k, Tap::Band);
                        let y2 = svf_step(inp, &mut s2, g2, k, Tap::Band);
                        (1.0 - m) * y1 + m * y2
                    }
                    SvDualMode::SerLpHp => {
                        let y1 = svf_step(inp, &mut s1, g1, k, Tap::Low);
                        svf_step(y1, &mut s2, g2, k, Tap::High)
                    }
                };
                st[0] = s1[0];
                st[1] = s1[1];
                st[2] = s2[0];
                st[3] = s2[1];
                *x = flush_f32((y * gain) as f32);
            }
        }
        flush(self.state.as_flattened_mut());
    }

    /// Returns `true` when all SVF integrators are below the silence threshold.
    #[must_use]
    pub fn is_silent(&self) -> bool {
        self.state.iter().flatten().all(|s| s.abs() < 1e-10)
    }

    /// Clears all state without changing parameters.
    pub fn reset(&mut self) {
        self.state = [[0.0; 4]; 2];
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kontra_dsp_core::contract::assert_block_invariant_and_finite;

    fn sine_gain_db(settings: SvDualSettings, freq_hz: f64) -> f64 {
        let mut f = SvDual::new(settings, 48_000);
        let n = 24_000usize;
        let mut buf: Vec<[f32; 2]> = (0..n)
            .map(|i| [(std::f64::consts::TAU * freq_hz * i as f64 / 48_000.0).sin() as f32; 2])
            .collect();
        let ref_pow: f64 = buf[n / 2..].iter().map(|s| f64::from(s[0]).powi(2)).sum();
        f.process(&mut buf);
        let out_pow: f64 = buf[n / 2..].iter().map(|s| f64::from(s[0]).powi(2)).sum();
        10.0 * (out_pow / ref_pow.max(1e-30)).log10()
    }

    #[test]
    fn par_lphp_par_bpbp_and_ser_lphp_match_expected_responses() {
        let par_lphp = SvDualSettings {
            mode: SvDualMode::ParLpHp,
            hz: 1000.0,
            bandwidth: 3.0, // LP at ~354 Hz, HP at ~2828 Hz -> notch around 1 kHz
            resonance: 0.25,
            morph: 0.5,
            gain: 1.0,
        };
        assert!(sine_gain_db(par_lphp, 80.0) > sine_gain_db(par_lphp, 1000.0) + 6.0);
        assert!(sine_gain_db(par_lphp, 10_000.0) > sine_gain_db(par_lphp, 1000.0) + 6.0);

        let par_bpbp = SvDualSettings {
            mode: SvDualMode::ParBpBp,
            hz: 1000.0,
            bandwidth: 2.0, // BP at 500 Hz and 2000 Hz
            resonance: 0.7,
            morph: 0.5,
            gain: 1.0,
        };
        assert!(sine_gain_db(par_bpbp, 500.0) > sine_gain_db(par_bpbp, 100.0) + 10.0);
        assert!(sine_gain_db(par_bpbp, 2000.0) > sine_gain_db(par_bpbp, 10_000.0) + 10.0);

        let ser_lphp = SvDualSettings {
            mode: SvDualMode::SerLpHp,
            hz: 1000.0,
            bandwidth: 2.0, // HP at 500 Hz, LP at 2000 Hz -> passband around 1 kHz
            resonance: 0.25,
            morph: 0.5,
            gain: 1.0,
        };
        let mid = sine_gain_db(ser_lphp, 1000.0);
        assert!(mid > sine_gain_db(ser_lphp, 100.0) + 20.0);
        assert!(mid > sine_gain_db(ser_lphp, 10_000.0) + 20.0);
    }

    #[test]
    fn block_invariant_and_finite() {
        assert_block_invariant_and_finite(
            "SvDual",
            || SvDual::new(SvDualSettings::default(), 48_000),
            512,
            1e-6,
        );
    }
}
