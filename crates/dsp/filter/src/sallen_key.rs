//! A two-pole Sallen-Key filter with its feedback through a saturating
//! curve: two trapezoidal integrators `y1`, `y2` (outputs `v = S + y/2`)
//! solved together by Newton each half sample.

use kontra_dsp_core::flush;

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
        Self {
            morph: f64::from(morph.clamp(0.0, 1.0)),
            curve: curve.map(f64::from),
            t: 0.0,
            k: 0.0,
            state: [[0.0; 6]; 2],
        }
    }

    /// Moves the cutoff to `hz` at `rate` and the resonance to `q` (0..=1).
    pub fn tune(&mut self, hz: f64, rate: f64, q: f64) {
        self.t = std::f64::consts::PI * hz.min(rate / 2.0) / rate.max(1.0);
        self.k = DIVIDER * q.clamp(0.0, 1.0);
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

    #[must_use]
    pub fn is_silent(&self) -> bool {
        self.state.iter().flatten().all(|s| s.abs() < 1e-10)
    }

    pub fn reset(&mut self) {
        self.state = [[0.0; 6]; 2];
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
}
