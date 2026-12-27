//! The reducer: a sample hold, a quantizer that truncates toward zero, then
//! coloured LCG noise (ported from v2 sampler-core dsp/color/lofi.rs; the
//! format translators carry the provenance and the knob laws); or, given a
//! [`Converter`], that modelled converter pair in place of hold and quantizer.

use crate::converter::{Converter, Unit};

/// What it reduces.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Reduction {
    /// Frames between held samples (1 holds nothing; fractions alternate).
    pub hold: f32,
    /// Quantizer resolution, `2^bits` steps per unit (none: off).
    pub bits: Option<f32>,
    /// Noise level, linear.
    pub noise: f32,
    /// The noise's one-pole smoothing, 0..=1 (1 white).
    pub noise_tone: f32,
    /// Replaces the hold and quantizer.
    pub converter: Option<Converter>,
    /// The rate the converter runs at.
    pub rate: u32,
}

/// A stereo reducer with its hold, quantizer and noise state.
#[derive(Clone, Debug, PartialEq)]
pub struct Crush {
    hold: f32,
    /// `(2^bits, 2^−bits)`.
    step: Option<(f32, f32)>,
    noise: f32,
    tone: f32,
    phase: f32,
    held: [f32; 2],
    seed: u32,
    /// The seed [`Crush::reset`] restarts from.
    origin: u32,
    colour: [f32; 2],
    converter: Option<Unit>,
}

impl Crush {
    /// `seed` starts its noise; voices given different seeds sum as noise.
    #[must_use]
    pub fn new(r: Reduction, seed: u32) -> Self {
        let mut c = Self {
            hold: 1.0,
            step: None,
            noise: 0.0,
            tone: 1.0,
            phase: 0.0,
            held: [0.0; 2],
            seed: seed.max(1),
            origin: seed.max(1),
            colour: [0.0; 2],
            converter: None,
        };
        c.set(r);
        c
    }

    /// Moves the settings; the hold phase, converter and noise carry on.
    pub fn set(&mut self, r: Reduction) {
        match (&mut self.converter, r.converter) {
            (Some(unit), Some(c)) => unit.set(c, r.rate),
            (unit, c) => *unit = c.map(|c| Unit::new(c, r.rate)),
        }
        self.hold = kontra_dsp_core::finite_clamp(r.hold, 1.0, 1_000_000.0, 1.0);
        // Prevent runaway catch-up if hold period shrinks below accumulated phase.
        if self.phase >= self.hold {
            self.phase = (self.hold - 1.0).max(0.0);
        }
        self.step = r.bits.filter(|b| b.is_finite()).map(|b| {
            let q = b.clamp(1.0, 24.0).exp2();
            (q, 1.0 / q)
        });
        self.noise = kontra_dsp_core::finite_clamp(r.noise, 0.0, 2.0, 0.0);
        self.tone = kontra_dsp_core::finite_clamp(r.noise_tone, 0.0, 1.0, 1.0);
    }

    /// Reduces `io` (frames of `[left, right]`) in place.
    pub fn process(&mut self, io: &mut [[f32; 2]]) {
        if let Some(unit) = &mut self.converter {
            unit.process(io);
        } else {
            self.hold_and_quantize(io);
        }
        self.add_noise(io);
    }

    fn hold_and_quantize(&mut self, io: &mut [[f32; 2]]) {
        if self.hold > 1.0 {
            for frame in io.iter_mut() {
                self.phase += 1.0;
                if self.phase >= self.hold {
                    self.phase -= self.hold;
                    self.held = *frame;
                }
                *frame = self.held;
            }
        }
        if let Some((q, inverse)) = self.step {
            for x in io.iter_mut().flatten() {
                *x = ((*x * q) as i32) as f32 * inverse;
            }
        }
    }

    fn add_noise(&mut self, io: &mut [[f32; 2]]) {
        if self.noise > 0.0 {
            for frame in io.iter_mut() {
                for (x, h) in frame.iter_mut().zip(&mut self.colour) {
                    self.seed = self
                        .seed
                        .wrapping_mul(0x0bb3_8435)
                        .wrapping_add(0x3619_636b);
                    // −1..1 from the mantissa of a float in 2..4.
                    let u = f32::from_bits((self.seed & 0x007f_ffff) | 0x4000_0000) - 3.0;
                    *h += self.tone * (u - *h);
                    *x += *h * self.noise;
                }
            }
        }
    }

    /// Restarts its noise from `seed`, also on later resets.
    pub fn reseed(&mut self, seed: u32) {
        (self.seed, self.origin) = (seed.max(1), seed.max(1));
    }

    /// Clears the hold and noise state and restarts the noise from its seed;
    /// the settings stay.
    pub fn reset(&mut self) {
        (self.phase, self.held, self.colour) = (0.0, [0.0; 2], [0.0; 2]);
        if let Some(unit) = &mut self.converter {
            unit.reset();
        }
        self.seed = self.origin;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quantizer_hold_and_colored_noise_match_f64_oracle() {
        // 1. Fractional-bit quantizer truncates toward zero: floor_zero(x * 2^b) / 2^b.
        for bits in [1.0f32, 3.5, 8.0, 12.0] {
            let mut c = Crush::new(
                Reduction {
                    hold: 1.0,
                    bits: Some(bits),
                    noise: 0.0,
                    noise_tone: 1.0,
                    converter: None,
                    rate: 48_000,
                },
                1,
            );
            let mut io: Vec<[f32; 2]> = (-10..=10)
                .map(|i| {
                    let v = i as f32 * 0.097;
                    [v, -v * 0.73]
                })
                .collect();
            let orig = io.clone();
            c.process(&mut io);
            let q = 2.0_f64.powf(f64::from(bits));
            for (got, src) in io.iter().zip(&orig) {
                for ch in 0..2 {
                    let want = ((f64::from(src[ch]) * q).trunc() / q) as f32;
                    assert!(
                        (got[ch] - want).abs() < 1e-6,
                        "bits={bits} src={} got={} want={want}",
                        src[ch],
                        got[ch]
                    );
                }
            }
        }

        // 2. Fractional hold cadence (hold = 3.5 -> alternating 3 and 4 frame holds)
        //    and dynamic hold shrink does not stall or burst-capture.
        let mut c = Crush::new(
            Reduction {
                hold: 3.5,
                bits: None,
                noise: 0.0,
                noise_tone: 1.0,
                converter: None,
                rate: 48_000,
            },
            1,
        );
        let mut io: Vec<[f32; 2]> = (1..=14).map(|i| [i as f32; 2]).collect();
        c.process(&mut io);
        let left: Vec<f32> = io.iter().map(|f| f[0]).collect();
        // Captures at frames 3 (index 3 -> val 4), 6 (val 7), 10 (val 11), 13 (val 14).
        assert_eq!(left[3], 4.0);
        assert_eq!(left[6], 7.0);
        assert_eq!(left[10], 11.0);
        // Shrink hold dynamically from large accumulated phase -> still stays bounded.
        c.set(Reduction {
            hold: 100.0,
            bits: None,
            noise: 0.0,
            noise_tone: 1.0,
            converter: None,
            rate: 48_000,
        });
        let mut warm = vec![[1.0; 2]; 50];
        c.process(&mut warm);
        c.set(Reduction {
            hold: 2.0,
            bits: None,
            noise: 0.0,
            noise_tone: 1.0,
            converter: None,
            rate: 48_000,
        });
        let mut after: Vec<[f32; 2]> = (1..=6).map(|i| [i as f32; 2]).collect();
        c.process(&mut after);
        assert_eq!(after[0][0], 1.0);
        assert_eq!(after[1][0], 1.0);
        assert_eq!(after[2][0], 3.0);

        // 3. Colored LCG noise matches analytical 1-pole variance reduction:
        //    for white input with variance sigma^2 and y[n] = (1-a)*y[n-1] + a*u[n],
        //    steady-state variance ratio is a / (2 - a).
        let rms_noise = |tone: f32| -> f64 {
            let mut io = vec![[0.0f32; 2]; 32_768];
            Crush::new(
                Reduction {
                    hold: 1.0,
                    bits: None,
                    noise: 0.075,
                    noise_tone: tone,
                    converter: None,
                    rate: 48_000,
                },
                42,
            )
            .process(&mut io);
            let pow: f64 = io[2048..].iter().map(|f| f64::from(f[0]).powi(2)).sum();
            pow / (io.len() - 2048) as f64
        };
        let p_white = rms_noise(1.0);
        let p_dark = rms_noise(0.1);
        let want_ratio = 0.1 / (2.0 - 0.1);
        let got_ratio = p_dark / p_white;
        assert!(
            (got_ratio / want_ratio - 1.0).abs() < 0.12,
            "colored noise variance ratio got={got_ratio:.4} vs analytical {want_ratio:.4}"
        );
    }
}
