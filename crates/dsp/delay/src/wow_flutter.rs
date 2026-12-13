//! Three-modulator tape transport processor: independent slow wow, mid-rate
//! flutter, and high-rate filtered scrape modulation on a cubic fractional
//! delay line, plus continuous tape saturation, age rolloff, and signal-gated
//! tape noise.

use kontra_dsp_core::flush_f32 as flush;
use kontra_dsp_core::math::fast_tanh_f32;

use crate::{fract, sine};

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WowFlutterSettings {
    pub wow: f32,
    pub flutter: f32,
    pub scrape: f32,
    pub speed: f32,
    pub stereo: f32,
    pub age: f32,
    pub saturation: f32,
    pub gate: bool,
}

impl Default for WowFlutterSettings {
    fn default() -> Self {
        Self {
            wow: 0.5,
            flutter: 0.15,
            scrape: 0.0,
            speed: 0.5,
            stereo: 0.0,
            age: 0.0,
            saturation: 0.0,
            gate: false,
        }
    }
}

#[derive(Clone, Debug)]
pub struct WowFlutter {
    s: WowFlutterSettings,
    rate: f32,
    ring: Box<[[f32; 2]]>,
    at: usize,
    wow_phase: f64,
    flutter_phase: f64,
    scrape_phase: f64,
    scrape_lp: [f32; 2],
    age_lp: [f32; 2],
    dc_x: [f32; 2],
    dc_y: [f32; 2],
    env: f32,
    seed: u32,
    written: f32,
}

impl WowFlutter {
    #[must_use]
    pub fn new(s: WowFlutterSettings, rate: u32) -> Self {
        let rate = rate.max(8_000) as f32;
        let frames = ((0.025 * rate) as usize).max(64);
        Self {
            s,
            rate,
            ring: vec![[0.0; 2]; frames].into(),
            at: 0,
            wow_phase: 0.0,
            flutter_phase: 0.25,
            scrape_phase: 0.0,
            scrape_lp: [0.0; 2],
            age_lp: [0.0; 2],
            dc_x: [0.0; 2],
            dc_y: [0.0; 2],
            env: 0.0,
            seed: 0x6d2b_79f5,
            written: 0.0,
        }
    }

    pub fn set(&mut self, s: WowFlutterSettings) {
        self.s = s;
    }

    pub fn reset(&mut self) {
        self.ring.fill([0.0; 2]);
        self.at = 0;
        self.wow_phase = 0.0;
        self.flutter_phase = 0.25;
        self.scrape_phase = 0.0;
        self.scrape_lp = [0.0; 2];
        self.age_lp = [0.0; 2];
        self.dc_x = [0.0; 2];
        self.dc_y = [0.0; 2];
        self.env = 0.0;
        self.written = 0.0;
    }

    #[must_use]
    pub fn memory(&self) -> usize {
        self.ring.len()
    }

    #[must_use]
    pub fn written(&self) -> f32 {
        self.written
    }

    pub fn idle(&mut self, frames: usize) {
        let speed = self.s.speed.clamp(0.0, 1.0);
        let r = f64::from(self.rate);
        let n = frames as f64;
        self.wow_phase = fract(self.wow_phase + f64::from(1.5 * 4.0f32.powf(speed - 0.5)) / r * n);
        self.flutter_phase =
            fract(self.flutter_phase + f64::from(10.5 * 2.5f32.powf(speed - 0.5)) / r * n);
        self.scrape_phase =
            fract(self.scrape_phase + f64::from(38.0 * 1.8f32.powf(speed - 0.5)) / r * n);
        self.at = (self.at + frames) % self.ring.len().max(1);
    }

    #[inline(always)]
    fn read_cubic(&self, at: usize, c: usize, delay: f32) -> f32 {
        let n = self.ring.len();
        let d = delay.max(2.0).min(n.saturating_sub(3) as f32);
        let whole = d as usize;
        let t = d - whole as f32;
        let get = |back: usize| {
            let i = (at + n - back) % n;
            self.ring
                .get(i)
                .map_or(0.0, |f| if c == 0 { f[0] } else { f[1] })
        };
        let (ym1, y0, y1, y2) = (get(whole - 1), get(whole), get(whole + 1), get(whole + 2));
        let a = -0.5 * ym1 + 1.5 * y0 - 1.5 * y1 + 0.5 * y2;
        let b = ym1 - 2.5 * y0 + 2.0 * y1 - 0.5 * y2;
        let k = -0.5 * ym1 + 0.5 * y1;
        ((a * t + b) * t + k) * t + y0
    }

    #[inline(always)]
    fn next_white(&mut self) -> f32 {
        self.seed ^= self.seed << 13;
        self.seed ^= self.seed >> 17;
        self.seed ^= self.seed << 5;
        self.seed as f32 * (2.0 / u32::MAX as f32) - 1.0
    }

    pub fn process(&mut self, io: &mut [[f32; 2]]) {
        if io.is_empty() {
            return;
        }
        let rate = self.rate;
        let per_ms = 0.001 * rate;
        let speed = kontra_dsp_core::finite_clamp(self.s.speed, 0.0, 1.0, 0.5);
        let wow_v = kontra_dsp_core::finite_clamp(self.s.wow, 0.0, 1.0, 0.0);
        let flut_v = kontra_dsp_core::finite_clamp(self.s.flutter, 0.0, 1.0, 0.0);
        let scrape_v = kontra_dsp_core::finite_clamp(self.s.scrape, 0.0, 1.0, 0.0);
        let stereo_v = kontra_dsp_core::finite_clamp(self.s.stereo, 0.0, 1.0, 0.0);
        let wow_d = 1.6 * wow_v * per_ms;
        let flut_d = 0.22 * flut_v * per_ms;
        let scrape_d = 0.065 * scrape_v * per_ms;
        let stereo = f64::from(0.25 * stereo_v);
        let age = kontra_dsp_core::finite_clamp(self.s.age, 0.0, 1.0, 0.0);
        let sat = kontra_dsp_core::finite_clamp(self.s.saturation, 0.0, 1.0, 0.0);
        let sat_drive = 1.0 + 5.5 * sat * sat;
        let sat_norm = if sat > 1e-4 {
            1.0 / fast_tanh_f32(sat_drive)
        } else {
            1.0
        };
        let bias = 0.08 * sat;
        let bias_dc = fast_tanh_f32(bias);
        let dc_c = (-std::f32::consts::TAU * 20.0 / rate).exp();
        let age_hz = 18_000.0 * (2_800.0f32 / 18_000.0).powf(age);
        let age_c = 1.0 - (-std::f32::consts::TAU * age_hz / rate).exp();
        let scrape_c = 1.0 - (-std::f32::consts::TAU * 65.0 / rate).exp();
        let att = 1.0 - (-1.0 / (0.005 * rate)).exp();
        let rel = 1.0 - (-1.0 / (0.080 * rate)).exp();
        let noise_lvl = 0.004 * scrape_v + 0.0025 * age * age;
        let base_delay = 5.0 * per_ms;
        let wow_step = f64::from(1.5 * 4.0f32.powf(speed - 0.5)) / f64::from(rate);
        let flut_step = f64::from(10.5 * 2.5f32.powf(speed - 0.5)) / f64::from(rate);
        let scrape_step = f64::from(38.0 * 1.8f32.powf(speed - 0.5)) / f64::from(rate);
        let n_len = self.ring.len();
        let mut peak = 0.0f32;

        for frame in io.iter_mut() {
            let inp = *frame;
            let level = inp[0].abs().max(inp[1].abs());
            let env_c = if level > self.env { att } else { rel };
            self.env = flush(self.env + (level - self.env) * env_c);

            let mut driven = inp;
            if sat > 1e-4 {
                for ((d, x1), y1) in driven.iter_mut().zip(&mut self.dc_x).zip(&mut self.dc_y) {
                    let s = (fast_tanh_f32(*d * sat_drive + bias) - bias_dc) * sat_norm;
                    let dc = flush(s - *x1 + dc_c * *y1);
                    (*x1, *y1, *d) = (s, dc, dc);
                }
            } else {
                for (x1, y1) in self.dc_x.iter_mut().zip(&mut self.dc_y) {
                    *x1 = flush(*x1 * dc_c);
                    *y1 = flush(*y1 * dc_c);
                }
            }
            if noise_lvl > 1e-6 {
                let gate_gain = if self.s.gate {
                    (self.env * 12.0).clamp(0.0, 1.0)
                } else {
                    1.0
                };
                let amp = noise_lvl * gate_gain;
                driven[0] += self.next_white() * amp;
                driven[1] += self.next_white() * amp;
            }
            if let Some(slot) = self.ring.get_mut(self.at) {
                *slot = [flush(driven[0]), flush(driven[1])];
            }
            peak = peak.max(driven[0].abs()).max(driven[1].abs());

            let wl = (sine(self.wow_phase) + 0.15 * sine(self.wow_phase * 2.0)) as f32;
            let wr = (sine(self.wow_phase + stereo) + 0.15 * sine((self.wow_phase + stereo) * 2.0))
                as f32;
            let fl = sine(self.flutter_phase) as f32;
            let fr = sine(self.flutter_phase + stereo) as f32;
            let s_osc_l = sine(self.scrape_phase) as f32;
            let s_osc_r = sine(self.scrape_phase + 0.37 * stereo) as f32;
            let nl = self.next_white();
            let nr = self.next_white();
            self.scrape_lp[0] = flush(self.scrape_lp[0] + (nl - self.scrape_lp[0]) * scrape_c);
            self.scrape_lp[1] = flush(self.scrape_lp[1] + (nr - self.scrape_lp[1]) * scrape_c);
            let sl = 0.6 * s_osc_l + 1.6 * self.scrape_lp[0];
            let sr = 0.6 * s_osc_r + 1.6 * self.scrape_lp[1];

            let dl = base_delay + wow_d * wl + flut_d * fl + scrape_d * sl;
            let dr = base_delay + wow_d * wr + flut_d * fr + scrape_d * sr;
            let yl = self.read_cubic(self.at, 0, dl);
            let yr = self.read_cubic(self.at, 1, dr);

            self.age_lp[0] = flush(self.age_lp[0] + (yl - self.age_lp[0]) * age_c);
            self.age_lp[1] = flush(self.age_lp[1] + (yr - self.age_lp[1]) * age_c);
            *frame = self.age_lp;

            self.at += 1;
            if self.at >= n_len {
                self.at = 0;
            }
            self.wow_phase = fract(self.wow_phase + wow_step);
            self.flutter_phase = fract(self.flutter_phase + flut_step);
            self.scrape_phase = fract(self.scrape_phase + scrape_step);
        }
        self.written = peak;
    }
}
