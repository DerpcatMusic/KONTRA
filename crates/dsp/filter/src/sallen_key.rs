//! A two-pole Sallen-Key filter with its feedback through a saturating
//! curve: two trapezoidal integrators `y1`, `y2` (outputs `v = S + y/2`)
//! solved together by Newton each half sample.

use kontra_dsp_core::{finite_clamp, finite_clamp_f64, flush};

/// Branchless Estrin [9/8] Padé rational `tanh(x)` (`max_err < 1e-5` / `-100 dB`,
/// strictly monotonic on `[-6.2, 6.2]`, zero `libm` calls).
#[inline(always)]
pub(crate) fn fast_tanh_f64(x: f64) -> f64 {
    if x.is_nan() {
        return 0.0;
    }
    let xc = x.clamp(-6.2, 6.2);
    let x2 = xc * xc;
    let x4 = x2 * x2;
    let num = xc * ((34_459_425.0 + 4_729_725.0 * x2) + x4 * ((135_135.0 + 990.0 * x2) + x4));
    let den = (34_459_425.0 + 16_216_200.0 * x2) + x4 * ((945_945.0 + 13_860.0 * x2) + 45.0 * x4);
    (num / den).clamp(-1.0, 1.0)
}

/// The feedback resistor divider `10 kΩ/(10 kΩ + 8.2 kΩ)` on `q`.
const DIVIDER: f64 = 10_000.0 / 18_200.0;

#[derive(Clone, Debug, PartialEq)]
pub struct SallenKey {
    morph: f64,
    curve: [f64; 2],
    t: f64,
    k: f64,
    /// Per channel: the last `y1`, `y2`, the integrators `S1`, `S2` and the
    /// last inputs `a1`, `a2`.
    state: [[f64; 6]; 2],
}

impl SallenKey {
    /// A filter mixing low (`morph` 1) to high (0), its feedback curve `[a, b]`.
    #[must_use]
    pub fn new(morph: f32, curve: [f32; 2]) -> Self {
        let mut f = Self {
            morph: 1.0,
            curve: [2.0, 1.7],
            t: 0.0,
            k: 0.0,
            state: [[0.0; 6]; 2],
        };
        f.set_params(morph, curve);
        f
    }

    /// Moves the cutoff to `hz` at `rate` and the resonance to `q` (0..=1).
    pub fn tune(&mut self, hz: f64, rate: f64, q: f64) {
        let fs = rate.max(1.0);
        let hi = (0.48 * fs).max(1.0);
        let fc = finite_clamp_f64(hz, 1.0_f64.min(hi), hi, 1000.0_f64.min(hi));
        self.t = std::f64::consts::PI * fc / fs;
        self.k = DIVIDER * finite_clamp_f64(q, 0.0, 1.0, 0.0);
    }

    /// Updates `morph` and feedback `curve` in place without clearing integrator state.
    pub fn set_params(&mut self, morph: f32, curve: [f32; 2]) {
        self.morph = f64::from(finite_clamp(morph, 0.0, 1.0, 1.0));
        self.curve = [
            f64::from(finite_clamp(curve[0], 0.01, 10.0, 2.0)),
            f64::from(finite_clamp(curve[1], 0.01, 10.0, 1.7)),
        ];
    }

    /// Filters `io` in place, driving the circuit with `gain` (made up after).
    pub fn process(&mut self, io: &mut [[f32; 2]], gain: f64) {
        if io.is_empty() {
            return;
        }
        if self.state.iter().flatten().all(|&s| s == 0.0)
            && io.iter().all(|f| f[0] == 0.0 && f[1] == 0.0)
        {
            return;
        }
        let gain = gain.max(1e-6);
        kontra_dsp_core::simd::filter::sallen_key_block(
            io,
            &mut self.state,
            self.morph,
            self.curve,
            self.t,
            self.k,
            gain,
        );
        flush(self.state.as_flattened_mut());
    }

    /// Processes 4 Sallen-Key filters in lockstep via 8-lane AVX2+FMA SoA.
    #[inline]
    pub fn process_4_batch(filters: [&mut Self; 4], io: [&mut [[f32; 2]]; 4], gains: [f64; 4]) {
        let [f0, f1, f2, f3] = filters;
        let params = [
            f0.voice_params(gains[0]),
            f1.voice_params(gains[1]),
            f2.voice_params(gains[2]),
            f3.voice_params(gains[3]),
        ];
        kontra_dsp_core::simd::filter::sallen_key_4voice_block(
            io,
            [&mut f0.state, &mut f1.state, &mut f2.state, &mut f3.state],
            params,
        );
        for f in [f0, f1, f2, f3] {
            flush(f.state.as_flattened_mut());
        }
    }

    /// Processes 8 Sallen-Key filters in lockstep via 16-lane AVX-512 SoA
    /// (falling back to 2x 4-voice AVX2).
    #[inline]
    pub fn process_8_batch(filters: [&mut Self; 8], io: [&mut [[f32; 2]]; 8], gains: [f64; 8]) {
        let [f0, f1, f2, f3, f4, f5, f6, f7] = filters;
        let params = [
            f0.voice_params(gains[0]),
            f1.voice_params(gains[1]),
            f2.voice_params(gains[2]),
            f3.voice_params(gains[3]),
            f4.voice_params(gains[4]),
            f5.voice_params(gains[5]),
            f6.voice_params(gains[6]),
            f7.voice_params(gains[7]),
        ];
        kontra_dsp_core::simd::filter::sallen_key_8voice_block(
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
            params,
        );
        for f in [f0, f1, f2, f3, f4, f5, f6, f7] {
            flush(f.state.as_flattened_mut());
        }
    }

    #[inline]
    pub(crate) fn voice_params(
        &self,
        gain: f64,
    ) -> kontra_dsp_core::simd::filter::SallenKeyVoiceParams {
        kontra_dsp_core::simd::filter::SallenKeyVoiceParams {
            morph: self.morph,
            curve: self.curve,
            t: self.t,
            k: self.k,
            gain: gain.max(1e-6),
        }
    }

    #[must_use]
    pub fn is_silent(&self) -> bool {
        self.state.iter().flatten().all(|s| s.abs() < 1e-10)
    }

    pub fn reset(&mut self) {
        self.state = [[0.0; 6]; 2];
    }
}

impl crate::Svf {
    #[must_use]
    #[inline]
    pub fn is_sallen_key_simd_eligible(&self) -> bool {
        matches!(self.ladder, Some(crate::Kernel::SallenKey(_)))
    }

    #[must_use]
    #[inline]
    pub fn is_sallen_key_linear(&self) -> bool {
        let last = usize::from(self.shape.stages.clamp(1, 3) - 1);
        self.is_sallen_key_simd_eligible()
            && self.shape.damping.get(last).copied().unwrap_or(2.0) >= 2.0
    }

    #[inline]
    pub fn process_4_sallen_key_batch(mut filters: [&mut Self; 4], mut io: [&mut [[f32; 2]]; 4]) {
        let mut gains = [1.0f64; 4];
        for (gain, f) in gains.iter_mut().zip(filters.iter_mut()) {
            let k = f
                .shape
                .damping
                .get(usize::from(f.shape.stages.clamp(1, 3) - 1))
                .copied()
                .unwrap_or(2.0);
            *gain = f64::from(f.shape.gain);
            if let Some(crate::Kernel::SallenKey(sk)) = &mut f.ladder {
                sk.tune(f64::from(f.hz), f.rate, 1.0 - f64::from(k) / 2.0);
            }
        }
        let [f0, f1, f2, f3] = filters;
        if let (
            Some(crate::Kernel::SallenKey(s0)),
            Some(crate::Kernel::SallenKey(s1)),
            Some(crate::Kernel::SallenKey(s2)),
            Some(crate::Kernel::SallenKey(s3)),
        ) = (
            &mut f0.ladder,
            &mut f1.ladder,
            &mut f2.ladder,
            &mut f3.ladder,
        ) {
            SallenKey::process_4_batch([s0, s1, s2, s3], io, gains);
        } else {
            for (f, buf) in [f0, f1, f2, f3].into_iter().zip(io.iter_mut()) {
                f.process(buf);
            }
        }
    }

    /// Processes 8 Sallen-Key SVF filters in lockstep via 16-lane AVX-512 SoA.
    #[inline]
    pub fn process_8_sallen_key_batch(mut filters: [&mut Self; 8], mut io: [&mut [[f32; 2]]; 8]) {
        let mut gains = [1.0f64; 8];
        for (gain, f) in gains.iter_mut().zip(filters.iter_mut()) {
            let k = f
                .shape
                .damping
                .get(usize::from(f.shape.stages.clamp(1, 3) - 1))
                .copied()
                .unwrap_or(2.0);
            *gain = f64::from(f.shape.gain);
            if let Some(crate::Kernel::SallenKey(sk)) = &mut f.ladder {
                sk.tune(f64::from(f.hz), f.rate, 1.0 - f64::from(k) / 2.0);
            }
        }
        let [f0, f1, f2, f3, f4, f5, f6, f7] = filters;
        if let (
            Some(crate::Kernel::SallenKey(s0)),
            Some(crate::Kernel::SallenKey(s1)),
            Some(crate::Kernel::SallenKey(s2)),
            Some(crate::Kernel::SallenKey(s3)),
            Some(crate::Kernel::SallenKey(s4)),
            Some(crate::Kernel::SallenKey(s5)),
            Some(crate::Kernel::SallenKey(s6)),
            Some(crate::Kernel::SallenKey(s7)),
        ) = (
            &mut f0.ladder,
            &mut f1.ladder,
            &mut f2.ladder,
            &mut f3.ladder,
            &mut f4.ladder,
            &mut f5.ladder,
            &mut f6.ladder,
            &mut f7.ladder,
        ) {
            SallenKey::process_8_batch([s0, s1, s2, s3, s4, s5, s6, s7], io, gains);
        } else {
            for (f, buf) in [f0, f1, f2, f3, f4, f5, f6, f7]
                .into_iter()
                .zip(io.iter_mut())
            {
                f.process(buf);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn gain_db(morph: f32, q: f64, hz: f64, level: f32) -> f64 {
        let mut f = SallenKey::new(morph, [2.065_561, 1.749_079]);
        f.tune(1000.0, 48_000.0, q);
        let sine: Vec<[f32; 2]> = (0..24_000)
            .map(|n| {
                [level * (std::f64::consts::TAU * hz * f64::from(n) / 48_000.0).sin() as f32; 2]
            })
            .collect();
        let mut io = sine.clone();
        f.process(&mut io, 1.0);
        let power = |v: &[[f32; 2]]| {
            v[12_000..]
                .iter()
                .map(|x| f64::from(x[0]).powi(2))
                .sum::<f64>()
        };
        10.0 * (power(&io) / power(&sine)).log10()
    }

    #[test]
    fn without_resonance_it_is_two_poles_low_or_high() {
        // Two coincident one-poles: −6 dB at the cutoff, −12 dB an octave per octave beyond.
        assert!(gain_db(1.0, 0.0, 50.0, 0.01).abs() < 0.1);
        assert!((gain_db(1.0, 0.0, 1000.0, 0.01) + 6.0).abs() < 0.3);
        assert!((gain_db(1.0, 0.0, 8000.0, 0.01) + 36.0).abs() < 2.0);
        // The half-sample input interpolation shades the top: −3 dB at 15 kHz.
        assert!(gain_db(0.0, 0.0, 4000.0, 0.01).abs() < 0.5);
        assert!((gain_db(0.0, 0.0, 15_000.0, 0.01) + 3.1).abs() < 0.3);
        assert!(gain_db(0.0, 0.0, 100.0, 0.01) < -20.0);
    }

    #[test]
    fn resonance_peaks_at_the_cutoff_and_loud_input_stays_bounded() {
        assert!(gain_db(1.0, 0.7, 1000.0, 0.01) > gain_db(1.0, 0.0, 1000.0, 0.01) + 6.0);
        let mut f = SallenKey::new(1.0, [2.087_344, 2.568_901]);
        f.tune(1000.0, 48_000.0, 1.0);
        let mut io: Vec<[f32; 2]> = (0..48_000)
            .map(|n| [if n % 100 < 50 { 4.0 } else { -4.0 }; 2])
            .collect();
        f.process(&mut io, 1.0);
        let peak = io.iter().map(|x| x[0].abs()).fold(0.0, f32::max);
        assert!(peak.is_finite() && peak < 40.0, "{peak}");
    }

    #[test]
    fn batch_4voice_avx2_matches_scalar_reference() {
        let cfgs = [
            (1.0f32, [2.065_561, 1.749_079], 600.0, 0.0, 1.0),
            (1.0, [2.087_344, 2.568_901], 1400.0, 0.72, 1.5),
            (0.45, [2.065_561, 1.749_079], 2800.0, 0.55, 1.2),
            (0.0, [2.065_561, 1.749_079], 950.0, 0.85, 0.9),
        ];
        let mut batched: [SallenKey; 4] = std::array::from_fn(|i| {
            let (morph, curve, hz, q, _) = cfgs[i];
            let mut f = SallenKey::new(morph, curve);
            f.tune(hz, 48_000.0, q);
            f
        });
        let mut single = batched.clone();
        let gains = cfgs.map(|c| c.4);

        let mut bufs_b: [Vec<[f32; 2]>; 4] = std::array::from_fn(|v| {
            (0..512)
                .map(|n| {
                    let t = n as f64 / 48_000.0;
                    let f = 110.0 * (v + 1) as f64;
                    [
                        0.45 * (std::f64::consts::TAU * f * t).sin() as f32
                            + 0.25 * (std::f64::consts::TAU * f * 3.1 * t).cos() as f32,
                        0.35 * (std::f64::consts::TAU * f * 1.5 * t).sin() as f32,
                    ]
                })
                .collect()
        });
        let mut bufs_s = bufs_b.clone();

        for (f, (buf, &g)) in single.iter_mut().zip(bufs_s.iter_mut().zip(&gains)) {
            f.process(buf, g);
        }
        let [f0, f1, f2, f3] = &mut batched;
        let [b0, b1, b2, b3] = &mut bufs_b;
        SallenKey::process_4_batch([f0, f1, f2, f3], [b0, b1, b2, b3], gains);

        for v in 0..4 {
            let max_err = bufs_b[v]
                .iter()
                .flatten()
                .zip(bufs_s[v].iter().flatten())
                .map(|(a, b)| (a - b).abs())
                .fold(0.0f32, f32::max);
            assert!(
                max_err < 1e-4,
                "voice {v} batch vs single max_err={max_err:.3e}"
            );
        }
    }
}
