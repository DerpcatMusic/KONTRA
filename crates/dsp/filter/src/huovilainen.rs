//! A four-pole ladder in Huovilainen's explicit form: one saturator on the
//! input, four one-poles `y = (1 − g)·y₋₁ + g·(x + 0.3·x₋₁)/1.3` in series,
//! the last fed back a sample late, the output a weighted mix of the taps.

use kontra_dsp_core::{Halfband, flush};

#[rustfmt::skip]
const WEIGHTS: [[f64; 5]; 12] = [
    [0., 1., 0., 0., 0.], [0., 0., 1., 0., 0.], [0., 0., 0., 1., 0.], [0., 0., 0., 0., 1.],
    [1., -1., 0., 0., 0.], [1., -2., 1., 0., 0.], [1., -3., 3., -1., 0.], [1., -4., 6., -4., 1.],
    [0., 2., -2., 0., 0.], [0., 0., 4., -8., 4.], [1., -2., 2., 0., 0.], [1., -4., 8., -8., 4.],
];

#[derive(Clone, Debug, PartialEq)]
pub struct Huovilainen {
    weights: [f64; 5],
    fat: f64,
    g: f64,
    feedback: f64,
    halfband: Option<Halfband>,
    state: [[f64; 5]; 2],
}

impl Huovilainen {
    #[must_use]
    pub fn new(taps: u8, fat: f32) -> Self {
        Self {
            weights: WEIGHTS
                .get(usize::from(taps.clamp(1, 12) - 1))
                .copied()
                .unwrap_or_default(),
            fat: f64::from(fat),
            g: 0.0,
            feedback: 0.0,
            halfband: None,
            state: [[0.0; 5]; 2],
        }
    }

    pub fn tune(&mut self, hz: f64, rate: f64, r: f64) {
        let rate = rate.max(1.0);
        if rate > 48_000.0 {
            self.halfband = None;
        } else if self.halfband.is_none() {
            self.halfband = Some(Halfband::new(rate as u32));
        }
        let inner = if self.halfband.is_some() {
            2.0 * rate
        } else {
            rate
        };
        let w = std::f64::consts::TAU * (hz / inner).min(0.5);
        let (w2, w3) = (w * w, w * w * w);
        self.g = 0.9892 * w - 0.4242 * w2 + 0.1381 * w3 - 0.0202 * w2 * w2;
        self.feedback = r.clamp(0.0, 1.0) * (1.0029 + 0.0526 * w - 0.0926 * w2 + 0.0218 * w3);
    }

    /// Updates tap selector (1..=12) and `fat` bass compensation in place without clearing state.
    pub fn set_params(&mut self, taps: u8, fat: f32) {
        self.weights = WEIGHTS
            .get(usize::from(taps.clamp(1, 12) - 1))
            .copied()
            .unwrap_or_default();
        self.fat = f64::from(fat);
    }

    pub fn process(&mut self, io: &mut [[f32; 2]], gain: f64) {
        if io.is_empty() {
            return;
        }
        if self.state.iter().flatten().all(|&s| s == 0.0)
            && self.halfband.as_ref().is_none_or(Halfband::is_silent)
            && io.iter().all(|f| f[0] == 0.0 && f[1] == 0.0)
        {
            return;
        }
        kontra_dsp_core::simd::filter::huovilainen_block(
            io,
            &mut self.state,
            self.halfband.as_mut(),
            self.g,
            self.feedback,
            self.fat,
            self.weights,
            gain,
        );
        flush(self.state.as_flattened_mut());
    }

    /// Processes 4 independent stereo Huovilainen filters in lockstep via 8-lane AVX2+FMA.
    pub fn process_4_batch(filters: [&mut Self; 4], io: [&mut [[f32; 2]]; 4], gains: [f64; 4]) {
        let [f0, f1, f2, f3] = filters;
        let params = [
            kontra_dsp_core::simd::filter::HuovilainenParams {
                g: f0.g,
                feedback: f0.feedback,
                fat: f0.fat,
                weights: f0.weights,
                gain: gains[0],
            },
            kontra_dsp_core::simd::filter::HuovilainenParams {
                g: f1.g,
                feedback: f1.feedback,
                fat: f1.fat,
                weights: f1.weights,
                gain: gains[1],
            },
            kontra_dsp_core::simd::filter::HuovilainenParams {
                g: f2.g,
                feedback: f2.feedback,
                fat: f2.fat,
                weights: f2.weights,
                gain: gains[2],
            },
            kontra_dsp_core::simd::filter::HuovilainenParams {
                g: f3.g,
                feedback: f3.feedback,
                fat: f3.fat,
                weights: f3.weights,
                gain: gains[3],
            },
        ];
        kontra_dsp_core::simd::filter::huovilainen_4voice_block(
            io,
            [&mut f0.state, &mut f1.state, &mut f2.state, &mut f3.state],
            [
                f0.halfband.as_mut(),
                f1.halfband.as_mut(),
                f2.halfband.as_mut(),
                f3.halfband.as_mut(),
            ],
            &params,
        );
        for f in [f0, f1, f2, f3] {
            flush(f.state.as_flattened_mut());
        }
    }

    /// Processes 8 independent stereo Huovilainen filters in lockstep via 16-lane AVX-512F.
    pub fn process_8_batch(filters: [&mut Self; 8], io: [&mut [[f32; 2]]; 8], gains: [f64; 8]) {
        let [f0, f1, f2, f3, f4, f5, f6, f7] = filters;
        let params = [
            kontra_dsp_core::simd::filter::HuovilainenParams {
                g: f0.g,
                feedback: f0.feedback,
                fat: f0.fat,
                weights: f0.weights,
                gain: gains[0],
            },
            kontra_dsp_core::simd::filter::HuovilainenParams {
                g: f1.g,
                feedback: f1.feedback,
                fat: f1.fat,
                weights: f1.weights,
                gain: gains[1],
            },
            kontra_dsp_core::simd::filter::HuovilainenParams {
                g: f2.g,
                feedback: f2.feedback,
                fat: f2.fat,
                weights: f2.weights,
                gain: gains[2],
            },
            kontra_dsp_core::simd::filter::HuovilainenParams {
                g: f3.g,
                feedback: f3.feedback,
                fat: f3.fat,
                weights: f3.weights,
                gain: gains[3],
            },
            kontra_dsp_core::simd::filter::HuovilainenParams {
                g: f4.g,
                feedback: f4.feedback,
                fat: f4.fat,
                weights: f4.weights,
                gain: gains[4],
            },
            kontra_dsp_core::simd::filter::HuovilainenParams {
                g: f5.g,
                feedback: f5.feedback,
                fat: f5.fat,
                weights: f5.weights,
                gain: gains[5],
            },
            kontra_dsp_core::simd::filter::HuovilainenParams {
                g: f6.g,
                feedback: f6.feedback,
                fat: f6.fat,
                weights: f6.weights,
                gain: gains[6],
            },
            kontra_dsp_core::simd::filter::HuovilainenParams {
                g: f7.g,
                feedback: f7.feedback,
                fat: f7.fat,
                weights: f7.weights,
                gain: gains[7],
            },
        ];
        kontra_dsp_core::simd::filter::huovilainen_8voice_block(
            io,
            [
                &mut f0.state,
                &mut f1.state,
                &mut f2.state,
                &mut f3.state,
                &mut f4.state,
                &mut f5.state,
                &mut f6.state,
                &mut f7.state,
            ],
            [
                f0.halfband.as_mut(),
                f1.halfband.as_mut(),
                f2.halfband.as_mut(),
                f3.halfband.as_mut(),
                f4.halfband.as_mut(),
                f5.halfband.as_mut(),
                f6.halfband.as_mut(),
                f7.halfband.as_mut(),
            ],
            &params,
        );
        for f in [f0, f1, f2, f3, f4, f5, f6, f7] {
            flush(f.state.as_flattened_mut());
        }
    }

    #[must_use]
    pub fn is_silent(&self) -> bool {
        self.state.iter().flatten().all(|s| s.abs() < 1e-10)
    }

    pub fn reset(&mut self) {
        self.state = [[0.0; 5]; 2];
        if let Some(halfband) = &mut self.halfband {
            halfband.reset();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The level of a `hz` sine through `f` once settled, against the input.
    fn gain_at(f: &mut Huovilainen, hz: f64, rate: f64) -> f64 {
        let n = (rate as usize) / 2;
        let mut peak = 0.0f64;
        for i in 0..n {
            let x = (std::f64::consts::TAU * hz * i as f64 / rate).sin() * 0.01;
            let mut io = [[x as f32; 2]];
            f.process(&mut io, 1.0);
            if i > n / 2 {
                peak = peak.max(f64::from(io[0][0]).abs());
            }
        }
        peak / 0.01
    }

    #[test]
    fn a_low_pass_four_passes_the_lows_and_falls_24_db_an_octave() {
        let rate = 48_000.0;
        let mut f = Huovilainen::new(4, 1.0);
        f.tune(1_000.0, rate, 0.0);
        // Small signals: the saturator is linear, so the makeup's 1/T(1) shows.
        let low = gain_at(&mut f, 30.0, rate);
        assert!((low - 36.0 / 28.0).abs() < 0.02, "{low}");
        f.reset();
        let (a, b) = (gain_at(&mut f, 4_000.0, rate), {
            f.reset();
            gain_at(&mut f, 8_000.0, rate)
        });
        let slope = 20.0 * (a / b).log10();
        assert!((slope - 24.0).abs() < 3.0, "{slope} dB/oct");
    }

    #[test]
    fn resonance_peaks_at_the_cutoff_and_fat_holds_the_passband() {
        let rate = 48_000.0;
        let mut thin = Huovilainen::new(4, 0.0);
        thin.tune(1_000.0, rate, 0.8);
        let (pass, peak) = (gain_at(&mut thin, 100.0, rate), {
            thin.reset();
            gain_at(&mut thin, 1_000.0, rate)
        });
        assert!(peak > 2.0 * pass, "{pass} {peak}");
        let mut fat = Huovilainen::new(4, 1.0);
        fat.tune(1_000.0, rate, 0.8);
        let held = gain_at(&mut fat, 100.0, rate);
        assert!((held - 36.0 / 28.0).abs() < 0.05, "{held}");
    }
}
