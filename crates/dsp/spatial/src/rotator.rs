//! Two-rotor rotary speaker: Linkwitz-Riley-style crossover into horn and drum
//! rotors with independent spin-up/spin-down acceleration inertia, stereo
//! Doppler delay modulation, and directional amplitude modulation.
//!
//! Real-time safe: pre-allocated power-of-two delay lines, zero heap
//! allocations on [`Rotary::process`], and per-sample parameter smoothing.

use kontra_dsp_core::simd::filter::{RotaryBlockParams, rotary_settled_block};
use kontra_dsp_core::{flush_f32 as flush, math::fast_sin_cos_cycles_f32};

/// Settings for [`Rotary`] in physical units.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RotarySettings {
    pub fast: bool,
    pub horn_slow_hz: f32,
    pub horn_fast_hz: f32,
    pub drum_slow_hz: f32,
    pub drum_fast_hz: f32,
    pub accel_hi: f32,
    pub accel_lo: f32,
    pub crossover_hz: f32,
    pub balance: f32,
    pub distance: f32,
    pub mix: f32,
}

const MAX_DELAY_MS: f32 = 8.0;
const BASE_DELAY_MS: f32 = 3.0;
const HORN_DOPPLER_MS: f32 = 1.6;
const DRUM_DOPPLER_MS: f32 = 0.7;
const SMOOTH_S: f32 = 0.015;

#[derive(Clone, Copy)]
struct FrameParams {
    base_frames: f32,
    st_sin: f32,
    st_cos: f32,
    h_depth: f32,
    d_depth: f32,
    h_am_base: f32,
    h_am_mod: f32,
    d_am_base: f32,
    d_am_mod: f32,
    mix: f32,
}

impl FrameParams {
    #[inline(always)]
    fn from_mic(
        base_frames: f32,
        ms_to_frames: f32,
        distance: f32,
        balance: f32,
        mix: f32,
    ) -> Self {
        let closeness = 1.0 - 0.65 * distance;
        let (st_sin, st_cos) = fast_sin_cos_cycles_f32(0.25 * (0.5 - 0.36 * distance));
        let h_am_half = 0.5 * closeness * 0.45;
        let d_am_half = 0.5 * closeness * 0.28;
        let horn_gain = (2.0 * balance).min(1.0) * (0.75 + 0.25 * balance);
        let drum_gain = (2.0 * (1.0 - balance)).min(1.0) * (1.0 - 0.25 * balance);
        Self {
            base_frames,
            st_sin,
            st_cos,
            h_depth: HORN_DOPPLER_MS * closeness * ms_to_frames,
            d_depth: DRUM_DOPPLER_MS * closeness * ms_to_frames,
            h_am_base: (1.0 - h_am_half) * horn_gain,
            h_am_mod: h_am_half * horn_gain,
            d_am_base: (1.0 - d_am_half) * drum_gain,
            d_am_mod: d_am_half * drum_gain,
            mix,
        }
    }
}

/// Real-time stereo rotary speaker processor.
#[derive(Debug)]
pub struct Rotary {
    s: RotarySettings,
    rate: f32,
    /// Two cascaded Cytomic SVF low-pass states `[a_ic1, a_ic2, b_ic1, b_ic2]`.
    xover_st: [f32; 4],
    /// Cytomic SVF coefficients `[a1, a2, a3]`.
    xover_coeffs: [f32; 3],
    horn_lp: [f32; 2],
    horn_buf: Box<[f32]>,
    drum_buf: Box<[f32]>,
    delay_write: usize,
    delay_mask: usize,
    horn_hz: f32,
    drum_hz: f32,
    horn_phase: f64,
    drum_phase: f64,
    balance: f32,
    distance: f32,
    mix: f32,
    smooth_coeff: f32,
    written: f32,
}

impl Rotary {
    /// Allocates delay lines and initializes the rotors at their target speed.
    /// Not real-time.
    #[must_use]
    pub fn new(s: RotarySettings, rate: u32) -> Self {
        let rate_f = rate.max(1) as f32;
        let min_frames = ((rate_f * 0.001 * MAX_DELAY_MS).ceil() as usize).max(64);
        let cap = (min_frames + 4).next_power_of_two();
        let (horn_hz, drum_hz) = target_hzs(&s);
        Self {
            s,
            rate: rate_f,
            xover_st: [0.0; 4],
            xover_coeffs: xover_svf(s.crossover_hz, rate_f),
            horn_lp: [0.0; 2],
            horn_buf: vec![0.0; cap].into_boxed_slice(),
            drum_buf: vec![0.0; cap].into_boxed_slice(),
            delay_write: 0,
            delay_mask: cap - 1,
            horn_hz,
            drum_hz,
            horn_phase: 0.0,
            drum_phase: 0.25,
            balance: s.balance.clamp(0.0, 1.0),
            distance: s.distance.clamp(0.0, 1.0),
            mix: s.mix.clamp(0.0, 1.0),
            smooth_coeff: one_pole_time(SMOOTH_S, rate_f),
            written: 0.0,
        }
    }

    /// Updates target settings without allocation. Real-time.
    pub fn set(&mut self, mut s: RotarySettings) {
        use kontra_dsp_core::finite_clamp as fc;
        s.horn_slow_hz = fc(s.horn_slow_hz, 0.0, 20.0, 0.8);
        s.horn_fast_hz = fc(s.horn_fast_hz, 0.0, 20.0, 6.8);
        s.drum_slow_hz = fc(s.drum_slow_hz, 0.0, 20.0, 0.6);
        s.drum_fast_hz = fc(s.drum_fast_hz, 0.0, 20.0, 5.8);
        s.accel_hi = fc(s.accel_hi, 0.0, 1.0, 0.5);
        s.accel_lo = fc(s.accel_lo, 0.0, 1.0, 0.5);
        s.crossover_hz = fc(s.crossover_hz, 80.0, 8000.0, 800.0);
        s.balance = fc(s.balance, 0.0, 1.0, 0.5);
        s.distance = fc(s.distance, 0.0, 1.0, 0.3);
        s.mix = fc(s.mix, 0.0, 1.0, 1.0);
        if (s.crossover_hz - self.s.crossover_hz).abs() > 0.5 {
            self.xover_coeffs = xover_svf(s.crossover_hz, self.rate);
        }
        self.s = s;
    }

    /// Current instantaneous horn rotation frequency (Hz), for telemetry and tests.
    #[must_use]
    pub fn horn_hz(&self) -> f32 {
        self.horn_hz
    }

    /// Current instantaneous drum rotation frequency (Hz), for telemetry and tests.
    #[must_use]
    pub fn drum_hz(&self) -> f32 {
        self.drum_hz
    }

    /// Maximum sample magnitude written into delay state during the last block.
    #[must_use]
    pub fn written(&self) -> f32 {
        self.written
    }

    /// Tail memory in frames.
    #[must_use]
    pub fn memory(&self) -> usize {
        self.horn_buf.len()
    }

    /// Advances rotor clocks while silent. Real-time.
    pub fn idle(&mut self, frames: usize) {
        let dt = frames as f32 / self.rate;
        let (horn_target, drum_target) = target_hzs(&self.s);
        let (horn_tau, drum_tau) = rotor_taus(&self.s);
        self.horn_hz += (horn_target - self.horn_hz) * (1.0 - (-dt / horn_tau).exp());
        self.drum_hz += (drum_target - self.drum_hz) * (1.0 - (-dt / drum_tau).exp());
        self.horn_phase = (self.horn_phase + f64::from(self.horn_hz * dt)).rem_euclid(1.0);
        self.drum_phase = (self.drum_phase + f64::from(self.drum_hz * dt)).rem_euclid(1.0);
        self.written = 0.0;
    }

    /// Processes stereo audio in place. Zero allocations, real-time safe.
    pub fn process(&mut self, io: &mut [[f32; 2]]) {
        let inv_rate_f64 = f64::from(1.0 / self.rate);
        let ms_to_frames = self.rate * 0.001;
        let base_frames = BASE_DELAY_MS * ms_to_frames;
        let (horn_target, drum_target) = target_hzs(&self.s);
        let (horn_tau, drum_tau) = rotor_taus(&self.s);
        let (horn_alpha, drum_alpha) = (
            one_pole_time(horn_tau, self.rate),
            one_pole_time(drum_tau, self.rate),
        );
        let (bal_target, dist_target, mix_target) = (
            self.s.balance.clamp(0.0, 1.0),
            self.s.distance.clamp(0.0, 1.0),
            self.s.mix.clamp(0.0, 1.0),
        );
        let sm = self.smooth_coeff;
        let still = |a: f32, b: f32, k: f32| (a + (b - a) * k).to_bits() == a.to_bits();
        let settled = still(self.balance, bal_target, sm)
            && still(self.distance, dist_target, sm)
            && still(self.mix, mix_target, sm)
            && still(self.horn_hz, horn_target, horn_alpha)
            && still(self.drum_hz, drum_target, drum_alpha);

        let peak = if settled {
            let fp = FrameParams::from_mic(
                base_frames,
                ms_to_frames,
                self.distance,
                self.balance,
                self.mix,
            );
            let params = RotaryBlockParams {
                xover_a1: self.xover_coeffs[0],
                xover_a2: self.xover_coeffs[1],
                xover_a3: self.xover_coeffs[2],
                base_frames: fp.base_frames,
                st_sin: fp.st_sin,
                st_cos: fp.st_cos,
                h_depth: fp.h_depth,
                d_depth: fp.d_depth,
                h_am_base: fp.h_am_base,
                h_am_mod: fp.h_am_mod,
                d_am_base: fp.d_am_base,
                d_am_mod: fp.d_am_mod,
                mix: fp.mix,
                h_step: f64::from(self.horn_hz) * inv_rate_f64,
                d_step: f64::from(self.drum_hz) * inv_rate_f64,
            };
            rotary_settled_block(
                io,
                &mut self.horn_buf,
                &mut self.drum_buf,
                &mut self.delay_write,
                self.delay_mask,
                &mut self.xover_st,
                &mut self.horn_lp,
                &mut self.horn_phase,
                &mut self.drum_phase,
                &params,
            )
        } else {
            let mask = self.delay_mask;
            let max_d = (mask.saturating_sub(1)) as f32;
            let [xa1, xa2, xa3] = self.xover_coeffs;
            let [mut a1_ic1, mut a1_ic2, mut b1_ic1, mut b1_ic2] = self.xover_st;
            let mut w = self.delay_write;
            let mut peak = 0.0f32;

            let read_lin = |buf: &[f32], write: usize, delay: f32| -> f32 {
                let d = delay.clamp(0.0, max_d);
                let i = d.floor() as usize;
                let f = d - i as f32;
                let a = buf
                    .get(write.wrapping_sub(1 + i) & mask)
                    .copied()
                    .unwrap_or(0.0);
                let b = buf
                    .get(write.wrapping_sub(2 + i) & mask)
                    .copied()
                    .unwrap_or(0.0);
                a + (b - a) * f
            };

            for frame in io {
                self.balance += (bal_target - self.balance) * sm;
                self.distance += (dist_target - self.distance) * sm;
                self.mix += (mix_target - self.mix) * sm;
                self.horn_hz += (horn_target - self.horn_hz) * horn_alpha;
                self.drum_hz += (drum_target - self.drum_hz) * drum_alpha;
                self.horn_phase += f64::from(self.horn_hz) * inv_rate_f64;
                if self.horn_phase >= 1.0 {
                    self.horn_phase -= 1.0;
                }
                self.drum_phase += f64::from(self.drum_hz) * inv_rate_f64;
                if self.drum_phase >= 1.0 {
                    self.drum_phase -= 1.0;
                }

                let p = FrameParams::from_mic(
                    base_frames,
                    ms_to_frames,
                    self.distance,
                    self.balance,
                    self.mix,
                );
                let (hs, hc) = fast_sin_cos_cycles_f32(self.horn_phase as f32);
                let (ds, dc) = fast_sin_cos_cycles_f32(self.drum_phase as f32);

                let [dry_l, dry_r] = *frame;
                let mono = 0.5 * (dry_l + dry_r);
                peak = peak.max(mono.abs());

                let v3a = mono - a1_ic2;
                let v1a = xa1 * a1_ic1 + xa2 * v3a;
                let lp1 = a1_ic2 + xa2 * a1_ic1 + xa3 * v3a;
                a1_ic1 = 2.0 * v1a - a1_ic1;
                a1_ic2 = 2.0 * lp1 - a1_ic2;

                let v3b = lp1 - b1_ic2;
                let v1b = xa1 * b1_ic1 + xa2 * v3b;
                let low = b1_ic2 + xa2 * b1_ic1 + xa3 * v3b;
                b1_ic1 = 2.0 * v1b - b1_ic1;
                b1_ic2 = 2.0 * low - b1_ic2;

                if let Some(s) = self.horn_buf.get_mut(w) {
                    *s = mono - low;
                }
                if let Some(s) = self.drum_buf.get_mut(w) {
                    *s = low;
                }
                w = w.wrapping_add(1) & mask;

                let h_cos_l = hc * p.st_cos + hs * p.st_sin;
                let h_cos_r = hc * p.st_cos - hs * p.st_sin;
                let h_sin_l = hs * p.st_cos - hc * p.st_sin;
                let h_sin_r = hs * p.st_cos + hc * p.st_sin;
                let d_cos_l = dc * p.st_cos - ds * p.st_sin;
                let d_cos_r = dc * p.st_cos + ds * p.st_sin;
                let d_sin_l = ds * p.st_cos + dc * p.st_sin;
                let d_sin_r = ds * p.st_cos - dc * p.st_sin;

                let horn_l = read_lin(&self.horn_buf, w, p.base_frames + p.h_depth * h_cos_l);
                let horn_r = read_lin(&self.horn_buf, w, p.base_frames + p.h_depth * h_cos_r);
                let drum_l = read_lin(&self.drum_buf, w, p.base_frames + p.d_depth * d_cos_l);
                let drum_r = read_lin(&self.drum_buf, w, p.base_frames + p.d_depth * d_cos_r);

                self.horn_lp[0] += (horn_l - self.horn_lp[0]) * (0.61 + 0.36 * h_sin_l);
                self.horn_lp[1] += (horn_r - self.horn_lp[1]) * (0.61 + 0.36 * h_sin_r);

                let wet_l = self.horn_lp[0] * (p.h_am_base + p.h_am_mod * h_sin_l)
                    + drum_l * (p.d_am_base + p.d_am_mod * d_sin_l);
                let wet_r = self.horn_lp[1] * (p.h_am_base + p.h_am_mod * h_sin_r)
                    + drum_r * (p.d_am_base + p.d_am_mod * d_sin_r);
                *frame = [
                    dry_l + (wet_l - dry_l) * p.mix,
                    dry_r + (wet_r - dry_r) * p.mix,
                ];
            }
            self.delay_write = w;
            self.xover_st = [flush(a1_ic1), flush(a1_ic2), flush(b1_ic1), flush(b1_ic2)];
            self.horn_lp = [flush(self.horn_lp[0]), flush(self.horn_lp[1])];
            peak
        };
        self.written = peak;
    }
}

#[inline]
fn target_hzs(s: &RotarySettings) -> (f32, f32) {
    if s.fast {
        (s.horn_fast_hz.max(0.05), s.drum_fast_hz.max(0.05))
    } else {
        (s.horn_slow_hz.max(0.05), s.drum_slow_hz.max(0.05))
    }
}

#[inline]
fn rotor_taus(s: &RotarySettings) -> (f32, f32) {
    (
        accel_tau(s.accel_hi, 0.15, 1.2, s.fast),
        accel_tau(s.accel_lo, 0.45, 2.4, s.fast),
    )
}

#[inline]
fn accel_tau(accel: f32, fast_s: f32, slow_s: f32, speeding_up: bool) -> f32 {
    let base = slow_s + (fast_s - slow_s) * accel.clamp(0.0, 1.0);
    if speeding_up { base } else { base * 1.4 }
}

#[inline]
fn one_pole_time(tau_s: f32, rate: f32) -> f32 {
    if tau_s <= 1e-5 {
        1.0
    } else {
        1.0 - (-1.0 / (tau_s * rate)).exp()
    }
}

#[inline]
fn xover_svf(hz: f32, rate: f32) -> [f32; 3] {
    let g = (std::f32::consts::PI * hz.clamp(80.0, 0.45 * rate) / rate).tan();
    let a1 = 1.0 / (1.0 + g * (g + std::f32::consts::SQRT_2));
    let a2 = g * a1;
    let a3 = g * a2;
    [a1, a2, a3]
}

#[cfg(test)]
mod tests {
    use std::f32::consts::TAU;

    use super::*;

    fn default_settings(fast: bool) -> RotarySettings {
        RotarySettings {
            fast,
            horn_slow_hz: 0.81,
            horn_fast_hz: 6.09,
            drum_slow_hz: 0.68,
            drum_fast_hz: 5.40,
            accel_hi: 0.5,
            accel_lo: 0.5,
            crossover_hz: 800.0,
            balance: 0.5,
            distance: 0.3,
            mix: 1.0,
        }
    }

    #[test]
    fn rotor_inertia_accelerates_and_decelerates_smoothly() {
        let mut r = Rotary::new(default_settings(false), 48_000);
        assert!((r.horn_hz() - 0.81).abs() < 1e-3);
        r.set(default_settings(true));
        let mut buf = vec![[0.0; 2]; 24_000];
        r.process(&mut buf);
        assert!(
            r.horn_hz() > 1.5 && r.horn_hz() < 5.9,
            "horn mid-ramp: {}",
            r.horn_hz()
        );
        assert!(
            r.drum_hz() > 0.8 && r.drum_hz() < r.horn_hz(),
            "drum heavier than horn: drum={} horn={}",
            r.drum_hz(),
            r.horn_hz()
        );
        let mut long = vec![[0.0; 2]; 480_000];
        r.process(&mut long);
        assert!((r.horn_hz() - 6.09).abs() < 0.05, "{}", r.horn_hz());
        assert!((r.drum_hz() - 5.40).abs() < 0.05, "{}", r.drum_hz());
    }

    #[test]
    fn fast_horn_produces_am_and_doppler_modulation_and_stereo_spread() {
        let mut r = Rotary::new(default_settings(true), 48_000);
        let n = 48_000;
        let mut io: Vec<[f32; 2]> = (0..n)
            .map(|i| {
                let s = (TAU * 1500.0 * i as f32 / 48_000.0).sin() * 0.5;
                [s, s]
            })
            .collect();
        r.process(&mut io);
        let mut diff_energy = 0.0f32;
        let mut env_min = f32::MAX;
        let mut env_max = 0.0f32;
        for chunk in io[4800..].chunks(480) {
            let rms_l =
                (chunk.iter().map(|f| f[0] * f[0]).sum::<f32>() / chunk.len() as f32).sqrt();
            env_min = env_min.min(rms_l);
            env_max = env_max.max(rms_l);
            diff_energy += chunk.iter().map(|f| (f[0] - f[1]).powi(2)).sum::<f32>();
        }
        assert!(
            env_max > env_min * 1.15,
            "AM modulation: min={env_min} max={env_max}"
        );
        assert!(diff_energy > 1.0, "stereo spread: {diff_energy}");
        assert!(io.iter().all(|f| f[0].is_finite() && f[1].is_finite()));
    }
}
