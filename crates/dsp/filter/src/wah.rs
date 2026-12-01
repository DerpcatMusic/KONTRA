//! A four-lane staggered bilinear resonant wah filter in physical units, with
//! optional mono summing and smooth per-sample parameter gliding.
//!
//! Lane 0 forms the high-pass first-difference stage prewarped at `high_hz`;
//! lane 1 carries the pass-through feed; lanes 2 and 3 form the resonant
//! second-order wah sections tuned by `low_hz`/`high_hz` and `peak_hz`/`peak_q`,
//! staggered by one sample and blended by `[peak_gain, mid_gain, low_gain, high_gain]`.

use std::f64::consts::{PI, TAU};

use kontra_dsp_core::flush;

/// Settings in physical units.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WahSettings {
    pub peak_hz: f32,
    pub peak_q: f32,
    pub peak_gain: f32,
    pub low_hz: f32,
    pub low_gain: f32,
    pub mid_hz: f32,
    pub mid_gain: f32,
    pub high_hz: f32,
    pub high_gain: f32,
    pub mono: bool,
}

/// Smoothed scalar state for click-free pedal sweeps.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Smooth {
    cur: f64,
    target: f64,
}

impl Smooth {
    fn new(v: f64) -> Self {
        Self { cur: v, target: v }
    }

    #[inline]
    fn step(&mut self, alpha: f64) -> f64 {
        self.cur += alpha * (self.target - self.cur);
        self.cur
    }

    #[inline]
    fn snap(&mut self) {
        self.cur = self.target;
    }
}

/// One stereo channel's four-lane staggered bilinear state (`y1`, `y2`, `u`, `v`, `d`).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct ChannelState {
    y1: [f64; 4],
    y2: [f64; 4],
    u: [f64; 4],
    v: [f64; 4],
    d: [f64; 4],
}

impl ChannelState {
    fn flush_denormals(&mut self) {
        for lane in [
            &mut self.y1,
            &mut self.y2,
            &mut self.u,
            &mut self.v,
            &mut self.d,
        ] {
            flush(lane);
        }
    }
}

/// Precomputed per-sample coefficients for the four bilinear lanes.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Coeffs {
    p: [f64; 4],
    c: [f64; 4],
    fb1: [f64; 4],
    fb2: [f64; 4],
    norm: [f64; 4],
}

/// Four-lane staggered bilinear resonant wah processor. Zero allocations in `set`/`process`.
#[derive(Clone, Debug, PartialEq)]
pub struct Wah {
    rate: f64,
    alpha: f64,
    /// `[peak_hz, peak_q, peak_gain, low_hz, low_gain, mid_gain, high_hz, high_gain]`.
    params: [Smooth; 8],
    mono: bool,
    channels: [ChannelState; 2],
}

impl Wah {
    /// Creates a new wah filter at `rate`.
    #[must_use]
    pub fn new(s: WahSettings, rate: u32) -> Self {
        let rate_f = f64::from(rate.max(1));
        Self {
            rate: rate_f,
            alpha: 1.0 - (-1.0 / (0.002 * rate_f)).exp(),
            params: Self::clamp_params(s, rate_f).map(Smooth::new),
            mono: s.mono,
            channels: [ChannelState::default(); 2],
        }
    }

    fn clamp_params(s: WahSettings, rate: f64) -> [f64; 8] {
        let nyq = 0.45 * rate;
        [
            f64::from(s.peak_hz).clamp(20.0, nyq),
            f64::from(s.peak_q).clamp(0.5, 25.0),
            f64::from(s.peak_gain).clamp(-2.0, 12.0),
            f64::from(s.low_hz).clamp(0.01, nyq),
            f64::from(s.low_gain).clamp(-2.0, 2.0),
            f64::from(s.mid_gain).clamp(0.0, 2.0),
            f64::from(s.high_hz).clamp(20.0, nyq),
            f64::from(s.high_gain).clamp(0.0, 16.0),
        ]
    }

    #[inline]
    fn build_coeffs(
        rate: f64,
        [
            peak_hz,
            peak_q,
            peak_gain,
            low_hz,
            low_gain,
            mid_gain,
            high_hz,
            high_gain,
        ]: [f64; 8],
    ) -> Coeffs {
        let w = (high_hz * TAU).clamp(1.0, 0.9 * PI * rate);
        let (sin_w, cos_w) = ((0.5 / rate) * w).sin_cos();
        let k = (cos_w / sin_w.max(1e-9)) * w;
        let (wk, kk, ww) = (w * k, k * k, w * w);

        let q0 = peak_hz * TAU;
        let (q0k, q0_2) = (q0 * k, q0 * q0);
        let (a0, a1, a2, a3) = (
            (ww + kk) * low_hz,
            (kk + q0_2) * peak_q,
            (ww - kk) * low_hz,
            (q0_2 - kk) * peak_q,
        );

        Coeffs {
            p: [peak_gain, mid_gain, low_gain, high_gain],
            c: [k / (k + w), 0.0, wk, q0k],
            fb1: [(k - w) / (k + w), 0.0, -2.0 * a2, -2.0 * a3],
            fb2: [0.0, 0.0, wk - a0, q0k - a1],
            norm: [
                1.0,
                1.0,
                1.0 / (a0 + wk).max(1e-12),
                1.0 / (a1 + q0k).max(1e-12),
            ],
        }
    }

    #[inline(always)]
    fn tick_channel(st: &mut ChannelState, cf: &Coeffs, x: f64) -> f64 {
        let u = [x, st.u[1], st.u[2], st.u[3]];
        let v = [x, st.v[1], st.v[2], st.v[3]];
        // Lane 1 has zero coefficients (c=0, fb1=0, fb2=0), so y1_out is always 0.
        let y0 = (u[0] - st.d[0])
            .algebraic_mul(cf.c[0])
            .algebraic_add(st.y1[0].algebraic_mul(cf.fb1[0]));
        let y2 = (u[2] - st.d[2])
            .algebraic_mul(cf.c[2])
            .algebraic_add(st.y1[2].algebraic_mul(cf.fb1[2]))
            .algebraic_add(st.y2[2].algebraic_mul(cf.fb2[2]))
            .algebraic_mul(cf.norm[2]);
        let y3 = (u[3] - st.d[3])
            .algebraic_mul(cf.c[3])
            .algebraic_add(st.y1[3].algebraic_mul(cf.fb1[3]))
            .algebraic_add(st.y2[3].algebraic_mul(cf.fb2[3]))
            .algebraic_mul(cf.norm[3]);
        (st.y2, st.y1, st.d, st.v) = (st.y1, [y0, 0.0, y2, y3], v, u);
        let t0 = cf.p[0].algebraic_mul(y0).algebraic_add(x);
        let t1 = u[1];
        let t2 = cf.p[2].algebraic_mul(y2).algebraic_add(u[2]);
        let t3 = cf.p[3]
            .algebraic_mul(y3)
            .algebraic_add(u[3].algebraic_mul(cf.p[1]));
        st.u = [t3, t1, t0, t2];
        t3
    }

    /// Updates target filter parameters without allocating.
    pub fn set(&mut self, s: WahSettings) {
        for (p, tgt) in self.params.iter_mut().zip(Self::clamp_params(s, self.rate)) {
            p.target = tgt;
        }
        self.mono = s.mono;
    }

    /// Resets filter state and snaps smoothers to their current targets.
    pub fn reset(&mut self) {
        self.channels = [ChannelState::default(); 2];
        for p in &mut self.params {
            p.snap();
        }
    }

    /// Processes stereo audio in place.
    pub fn process(&mut self, io: &mut [[f32; 2]]) {
        if io.is_empty() {
            return;
        }
        let (rate, alpha) = (self.rate, self.alpha);
        let finite = |y: f64| if y.is_finite() { y as f32 } else { 0.0 };
        let settled = self
            .params
            .iter()
            .all(|p| (p.target - p.cur).abs() <= 1e-12);
        if settled {
            for p in &mut self.params {
                p.snap();
            }
            let cf = Self::build_coeffs(rate, self.params.map(|p| p.cur));
            if self.mono {
                let mut ch0 = self.channels[0];
                for frame in io {
                    let m = 0.5 * (f64::from(frame[0]) + f64::from(frame[1]));
                    *frame = [finite(Self::tick_channel(&mut ch0, &cf, m)); 2];
                }
                ch0.flush_denormals();
                self.channels[0] = ch0;
            } else {
                let [mut ch0, mut ch1] = self.channels;
                for frame in io {
                    *frame = [
                        finite(Self::tick_channel(&mut ch0, &cf, f64::from(frame[0]))),
                        finite(Self::tick_channel(&mut ch1, &cf, f64::from(frame[1]))),
                    ];
                }
                ch0.flush_denormals();
                ch1.flush_denormals();
                self.channels = [ch0, ch1];
            }
            return;
        }
        for frame in io {
            let vals = self.params.each_mut().map(|p| p.step(alpha));
            let cf = Self::build_coeffs(rate, vals);
            *frame = if self.mono {
                let m = 0.5 * (f64::from(frame[0]) + f64::from(frame[1]));
                [finite(Self::tick_channel(&mut self.channels[0], &cf, m)); 2]
            } else {
                [
                    finite(Self::tick_channel(
                        &mut self.channels[0],
                        &cf,
                        f64::from(frame[0]),
                    )),
                    finite(Self::tick_channel(
                        &mut self.channels[1],
                        &cf,
                        f64::from(frame[1]),
                    )),
                ]
            };
        }
        for ch in &mut self.channels {
            ch.flush_denormals();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn wah(peak_hz: f32, peak_q: f32, mono: bool) -> WahSettings {
        WahSettings {
            peak_hz,
            peak_q,
            peak_gain: 2.0,
            low_hz: 0.25,
            low_gain: -0.9,
            mid_hz: 2000.0,
            mid_gain: 0.22,
            high_hz: 21_536.875 / std::f32::consts::TAU,
            high_gain: 6.3,
            mono,
        }
    }

    fn tone_rms(s: WahSettings, hz: f32) -> f32 {
        let mut w = Wah::new(s, 48_000);
        let mut io: Vec<[f32; 2]> = (0..16_384)
            .map(|n| [(std::f32::consts::TAU * hz * n as f32 / 48_000.0).sin() * 0.25; 2])
            .collect();
        w.process(&mut io);
        assert!(io.iter().flatten().all(|v| v.is_finite()));
        let sum: f32 = io[8192..].iter().map(|f| f[0] * f[0]).sum();
        (sum / 8192.0).sqrt()
    }

    #[test]
    fn peak_frequency_boosts_on_resonance_and_attenuates_far_off() {
        let heel = wah(462.0, 9.78, false);
        let toe = wah(2217.0, 3.19, false);
        assert!(tone_rms(heel, 462.0) > 3.0 * tone_rms(heel, 2217.0));
        assert!(tone_rms(toe, 2217.0) > 2.0 * tone_rms(toe, 462.0));
    }

    #[test]
    fn mono_mode_sums_channels_and_block_size_is_invariant() {
        let mut w = Wah::new(wah(800.0, 5.0, true), 48_000);
        let mut io: Vec<[f32; 2]> = (0..512).map(|n| [(n as f32 * 0.1).sin(), 0.0]).collect();
        w.process(&mut io);
        for [l, r] in &io {
            assert_eq!(l, r, "mono mode must produce identical L/R");
        }

        let input: Vec<[f32; 2]> = (0..512)
            .map(|n| [(n as f32 * 0.07).sin(), -(n as f32 * 0.05).cos()])
            .collect();
        let mut a = input.clone();
        let mut w1 = Wah::new(wah(900.0, 6.0, false), 48_000);
        w1.process(&mut a);
        let mut b = input;
        let mut w2 = Wah::new(wah(900.0, 6.0, false), 48_000);
        for chunk in b.chunks_mut(13) {
            w2.process(chunk);
        }
        assert_eq!(a, b);
    }
}
