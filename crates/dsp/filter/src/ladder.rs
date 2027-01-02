//! A four-pole resonant ladder: four trapezoidal one-poles in series, the
//! last fed back through a soft clip, its output a weighted mix of the taps.

use kontra_dsp_core::flush;

const FEEDBACK: f64 = 4.16;

/// Exact compile-time `2^(1196.6813965 / 60 - 20)`.
const CORRECTION_R: f64 = 9.623_875_883_260_87e-1;
const CORRECTION_R2M1: f64 = CORRECTION_R * CORRECTION_R - 1.0;

/// Per selector 1..=12: the weights of the input and the four pole taps.
#[rustfmt::skip]
const WEIGHTS: [[f64; 5]; 12] = [
    [0., 1., 0., 0., 0.], [0., 0., 1., 0., 0.], [0., 0., 0., 1., 0.], [0., 0., 0., 0., 1.],
    [1., -1., 0., 0., 0.], [1., -2., 1., 0., 0.], [1., -3., 3., -1., 0.], [1., -4., 6., -4., 1.],
    [0., -2., 2., 0., 0.], [0., 0., 6., -12., 6.], [1., 0., 0., 0., 0.], [1., -4., 12., -16., 8.],
];

/// Per selector, the compensation curve over `q²`: its knots, and the half
/// gains it eases between.
#[rustfmt::skip]
const COMPENSATION: [([f64; 4], [f64; 4]); 12] = [
    ([0., 0.25, 0.75, 1.], [0.49, 0.83, 0.83, 0.4]),
    ([0., 0.26, 0.73, 1.], [0.5, 0.97, 0.97, 0.5]),
    ([0., 0.34, 0.79, 1.], [0.5, 1., 1., 0.52]),
    ([0., 0.34, 0.83, 1.], [0.51, 1., 1., 0.57]),
    ([0., 0.46, 0.79, 1.], [0.5, 0.5, 0.5, 0.2]),
    ([0., 0.46, 0.75, 1.], [0.5, 0.5, 0.5, 0.2]),
    ([0., 0.46, 0.75, 1.], [0.5, 0.5, 0.5, 0.25]),
    ([0., 0.46, 0.76, 1.], [0.5, 0.5, 0.5, 0.28]),
    ([0., 0.51, 0.63, 1.], [0.5, 0.5, 0.5, 0.25]),
    ([0., 0.56, 0.63, 1.], [0.5, 0.5, 0.5, 0.19]),
    ([0., 0.54, 0.80, 1.], [0.5, 0.5, 0.5, 0.2]),
    ([0., 0.25, 0.60, 1.], [0.5, 0.5, 0.49, 0.19]),
];

fn compensation(q: f64, row: usize) -> f64 {
    let Some(&(knots, values)) = COMPENSATION.get(row) else {
        return 1.0;
    };
    let p = q * q;
    let [k0, k1, k2, k3] = knots;
    let [v0, v1, v2, v3] = values;
    let ((a, b), (y, z)) = if p < k1 {
        ((k0, k1), (v0, v1))
    } else if p < k2 {
        ((k1, k2), (v1, v2))
    } else {
        ((k2, k3), (v2, v3))
    };
    let t = (p - a) / (b - a);
    let s = (1.0 - t) * (1.0 - t);
    let smooth = 1.0 - (2.0 - s) * s;
    let ease = smooth + y.abs() * ((2.0 - t) * t - smooth);
    2.0 * (y + (z - y) * ease)
}

#[inline(always)]
fn pole(w: f64) -> f64 {
    let w2 = w * w;
    (((40.802_63 * w2 + 10.335_426) * w2 + std::f64::consts::PI) * w).min(8.0)
}

#[derive(Clone, Debug, PartialEq)]
pub struct Ladder {
    row: usize,
    g: f64,
    q: f64,
    gc: f64,
    state: [[f64; 5]; 2],
}

impl Ladder {
    #[must_use]
    pub fn new(taps: u8) -> Self {
        Self {
            row: usize::from(taps.clamp(1, 12) - 1),
            g: 0.0,
            q: 0.0,
            gc: 0.0,
            state: [[0.0; 5]; 2],
        }
    }

    pub fn tune(&mut self, hz: f64, rate: f64, q: f64) {
        let inv_rate = 1.0 / rate.max(1.0);
        self.g = pole(hz * inv_rate);
        self.q = q.clamp(0.0, 1.0);
        self.gc = pole((80.0 / CORRECTION_R) * inv_rate);
    }

    /// Updates the tap selector (1..=12) in place without clearing filter state.
    pub fn set_taps(&mut self, taps: u8) {
        self.row = usize::from(taps.clamp(1, 12) - 1);
    }

    pub fn process(&mut self, io: &mut [[f32; 2]], gain: f64) {
        if io.is_empty() {
            return;
        }
        if self.state.iter().flatten().all(|&s| s == 0.0)
            && io.iter().all(|f| f[0] == 0.0 && f[1] == 0.0)
        {
            return;
        }
        let (params, state) = self.batch_parts(gain);
        kontra_dsp_core::simd::filter::ladder_block(
            io,
            state,
            params.a,
            params.k_in,
            params.k_held,
            params.inv_1pgc,
            params.gcm1,
            params.gc_r2m1,
            params.w,
            params.gain,
        );
        flush(self.state.as_flattened_mut());
    }

    #[inline]
    pub(crate) fn batch_parts(
        &mut self,
        gain: f64,
    ) -> (
        kontra_dsp_core::simd::filter::LadderVoiceParams,
        &mut [[f64; 5]; 2],
    ) {
        let (g, k) = (self.g, self.q * FEEDBACK);
        let inv_1pg = 1.0 / (1.0 + g);
        let a = g * inv_1pg;
        let out = compensation(self.q, self.row);
        let w = WEIGHTS
            .get(self.row)
            .copied()
            .unwrap_or_default()
            .map(|w| w * out);
        let gc = self.gc;
        let a2 = a * a;
        let a4 = a2 * a2;
        let k_inv = k / (1.0 + k * a4);
        (
            kontra_dsp_core::simd::filter::LadderVoiceParams {
                a,
                k_in: k_inv * a4,
                k_held: k_inv * inv_1pg,
                inv_1pgc: 1.0 / (1.0 + gc),
                gcm1: gc - 1.0,
                gc_r2m1: gc * CORRECTION_R2M1,
                w,
                gain,
            },
            &mut self.state,
        )
    }

    #[must_use]
    pub fn is_silent(&self) -> bool {
        self.state.iter().flatten().all(|s| s.abs() < 1e-10)
    }

    pub fn reset(&mut self) {
        self.state = [[0.0; 5]; 2];
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Reference Ladder (cutoff knob 0.4997, about 717 Hz, gain 0) in dB
    /// against bypass at 200, 500, 1000, 2000 and 5000 Hz, per selector and
    /// resonance knob (reference filter measurements).
    const MEASURED: [(u8, f64, [f64; 5]); 6] = [
        (1, 0.5039, [-6.2, 3.6, 2.2, -5.2, -12.9]),
        (2, 0.5039, [-5.2, 3.2, -1.1, -13.3, -28.8]),
        (3, 0.5039, [-5.3, 1.7, -5.5, -22.5, -45.8]),
        (1, 0.8031, [-13.4, -4.3, -2.5, -10.6, -18.3]),
        (2, 0.8031, [-12.0, -4.5, -5.6, -18.5, -33.9]),
        (3, 0.8031, [-11.7, -5.5, -9.6, -27.2, -50.5]),
    ];

    fn gain_db(taps: u8, r: f64, hz: f64) -> f64 {
        let mut f = Ladder::new(taps);
        let cutoff = 440.0 * 2f64.powf((115.0 * 0.4997 + 20.0 - 69.0) / 12.0);
        f.tune(cutoff, 48_000.0, 1.0 - (1.0 - r) * (1.0 - r));
        let sine: Vec<[f32; 2]> = (0..24_000)
            .map(|n| {
                [(0.01 * (std::f64::consts::TAU * hz * f64::from(n) / 48_000.0).sin()) as f32; 2]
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
    fn the_taps_match_reference_measured_responses() {
        for (taps, r, expected) in MEASURED {
            for (hz, want) in [200.0, 500.0, 1000.0, 2000.0, 5000.0]
                .into_iter()
                .zip(expected)
            {
                let got = gain_db(taps, r, hz);
                assert!(
                    (got - want).abs() < 0.7,
                    "LP{taps} r={r} {hz} Hz: {got:.2} vs {want}"
                );
            }
        }
    }

    #[test]
    fn full_feedback_rings_but_stays_bounded() {
        let mut f = Ladder::new(4);
        f.tune(1000.0, 48_000.0, 1.0);
        let mut io: Vec<[f32; 2]> = (0..48_000)
            .map(|n| [if n == 0 { 1.0 } else { 0.0 }; 2])
            .collect();
        f.process(&mut io, 4.0);
        let tail = io[24_000..].iter().map(|x| x[0].abs()).fold(0.0, f32::max);
        assert!(tail.is_finite() && tail < 30.0, "{tail}");
    }
}
