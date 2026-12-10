//! Speaker cabinet and room early-reflection simulator.
//!
//! Pre-allocated stereo early-reflection ring buffer + multi-band speaker
//! enclosure formant filter bank + bass/treble shelving EQ. Zero allocations
//! after [`Cabinet::new`].

use kontra_dsp_core::{
    Biquad, DelayLine, Side, flush_f32 as flush32, high_pass, low_pass, peak, shelf,
};

const MAX_AIR_MS: f32 = 35.0;

/// Physical settings for [`Cabinet`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CabinetSettings {
    /// Speaker/enclosure voicing index (`0..=11`).
    pub model: u8,
    /// Enclosure size scale (`0.0..=1.0`; larger shifts formants lower).
    pub size: f32,
    /// Room early-reflection mix (`0.0..=1.0`).
    pub air: f32,
    /// Low-shelf tone control in dB (`-12.0..=12.0`).
    pub bass_db: f32,
    /// High-shelf tone control in dB (`-12.0..=12.0`).
    pub treble_db: f32,
}

/// Speaker enclosure acoustic profiles:
/// `[low_cut_hz, body_hz, body_db, body_q, cone_hz, cone_db, cone_q, high_cut_hz, trim_db]`.
const PROFILES: [[f32; 9]; 12] = [
    [68.0, 235.0, 5.25, 1.1, 3600.0, 3.2, 1.3, 4870.0, -6.9],
    [65.0, 190.0, 4.5, 1.2, 2700.0, 4.2, 1.5, 4900.0, -4.5],
    [60.0, 225.0, 5.2, 1.2, 3400.0, 3.2, 1.3, 3750.0, -2.5],
    [58.0, 145.0, 4.5, 1.4, 2800.0, 4.5, 1.8, 5200.0, -3.5],
    [78.0, 195.0, 3.5, 1.1, 3100.0, 4.0, 1.5, 5500.0, -4.0],
    [95.0, 240.0, 4.0, 1.3, 2400.0, 3.2, 1.6, 4400.0, -4.5],
    [120.0, 260.0, 4.5, 1.5, 1850.0, 3.8, 1.8, 3900.0, -4.5],
    [62.0, 165.0, 2.8, 1.1, 3400.0, 2.5, 1.2, 6200.0, -3.5],
    [60.0, 140.0, 5.5, 1.3, 1500.0, -3.5, 1.3, 4500.0, -3.5],
    [35.0, 100.0, 3.2, 1.0, 2000.0, -18.5, 2.6, 19_000.0, -2.6],
    [45.0, 110.0, 4.5, 1.2, 1800.0, 3.0, 1.4, 4500.0, -3.5],
    [38.0, 90.0, 5.5, 1.3, 1250.0, 2.8, 1.5, 4100.0, -3.0],
];

/// Early-reflection stereo tap times (ms) and gains `[left_gain, right_gain]`.
const AIR_TAPS: [(f32, [f32; 2]); 6] = [
    (4.3, [0.32, 0.14]),
    (7.9, [0.16, 0.30]),
    (12.7, [-0.24, 0.18]),
    (18.1, [0.15, -0.22]),
    (24.3, [-0.16, -0.12]),
    (31.1, [0.11, -0.14]),
];

/// Speaker cabinet simulator with room early reflections.
#[derive(Clone, Debug)]
pub struct Cabinet {
    s: CabinetSettings,
    rate: u32,
    /// `[hp, body, cone, lp1, lp2, tweeter, bass, treble]`.
    filters: [Biquad; 8],
    trim: f32,
    trim_cur: f32,
    ring: DelayLine,
    tap_offsets: [usize; 6],
    air_lp: [f32; 2],
    air_cur: f32,
    smooth: f32,
}

impl Cabinet {
    #[must_use]
    pub fn new(s: CabinetSettings, rate: u32) -> Self {
        let rate = rate.max(8_000);
        let frames = ((MAX_AIR_MS * 0.001 * rate as f32) as usize).max(64) + 8;
        let tap_offsets =
            AIR_TAPS.map(|(ms, _)| ((ms * 0.001 * rate as f32) as usize).clamp(1, frames - 1));
        let mut cab = Self {
            s,
            rate,
            filters: std::array::from_fn(|_| high_pass(75.0, 0.707, rate)),
            trim: 1.0,
            trim_cur: 1.0,
            ring: DelayLine::new(frames),
            tap_offsets,
            air_lp: [0.0; 2],
            air_cur: s.air.clamp(0.0, 1.0),
            smooth: 1.0 - (-1.0 / (0.010 * rate as f32)).exp(),
        };
        cab.retune(s);
        cab.trim_cur = cab.trim;
        cab
    }

    pub fn set(&mut self, s: CabinetSettings) {
        if self.s == s {
            return;
        }
        self.s = s;
        self.retune(s);
    }

    pub fn reset(&mut self) {
        for f in &mut self.filters {
            f.reset();
        }
        self.ring.reset();
        self.air_lp = [0.0; 2];
        self.air_cur = self.s.air.clamp(0.0, 1.0);
        self.trim_cur = self.trim;
    }

    fn retune(&mut self, s: CabinetSettings) {
        let idx = usize::from(s.model) % PROFILES.len();
        let [
            hp_hz,
            body_hz,
            body_db,
            body_q,
            cone_hz,
            cone_db,
            cone_q,
            lp_hz,
            trim_db,
        ] = PROFILES.get(idx).copied().unwrap_or(PROFILES[0]);
        let scale = (0.85 * (0.5 - s.size.clamp(0.0, 1.0))).exp2();
        let r = self.rate;
        let next = [
            high_pass(hp_hz * scale, 0.707, r),
            peak(body_hz * scale, body_q, body_db, r),
            peak(cone_hz * scale, cone_q, cone_db, r),
            low_pass(lp_hz * scale, 0.85, r),
            low_pass(lp_hz * scale * 1.18, 0.707, r),
            shelf(
                5200.0,
                if idx == 9 { 11.2 } else { 0.0 },
                0.7,
                Side::High,
                r,
            ),
            shelf(320.0, s.bass_db.clamp(-18.0, 18.0), 0.65, Side::Low, r),
            shelf(1450.0, s.treble_db.clamp(-18.0, 18.0), 0.65, Side::High, r),
        ];
        for (dst, src) in self.filters.iter_mut().zip(&next) {
            dst.retune(src);
        }
        self.trim = 10.0f32.powf(trim_db / 20.0);
    }

    /// Processes stereo audio in place with zero allocations.
    pub fn process(&mut self, io: &mut [[f32; 2]]) {
        if io.is_empty() {
            return;
        }
        for f in &mut self.filters {
            f.process(io);
        }
        let (trim_tgt, air_tgt, smooth, damp) =
            (self.trim, self.s.air.clamp(0.0, 1.0), self.smooth, 0.35f32);
        for frame in io.iter_mut() {
            self.trim_cur += (trim_tgt - self.trim_cur) * smooth;
            self.air_cur += (air_tgt - self.air_cur) * smooth;
            let [l, r] = [
                frame[0].algebraic_mul(self.trim_cur),
                frame[1].algebraic_mul(self.trim_cur),
            ];
            self.ring.push(0.5 * (l + r));
            if self.air_cur > 1e-5 {
                let mut er = [0.0f32; 2];
                for (&off, &(_, g)) in self.tap_offsets.iter().zip(&AIR_TAPS) {
                    let tap = self.ring.read_int(off);
                    er[0] = er[0].algebraic_add(tap.algebraic_mul(g[0]));
                    er[1] = er[1].algebraic_add(tap.algebraic_mul(g[1]));
                }
                self.air_lp[0] =
                    self.air_lp[0].algebraic_add((er[0] - self.air_lp[0]).algebraic_mul(damp));
                self.air_lp[1] =
                    self.air_lp[1].algebraic_add((er[1] - self.air_lp[1]).algebraic_mul(damp));
                let wet = 0.65 * self.air_cur;
                *frame = [
                    l.algebraic_add(wet.algebraic_mul(self.air_lp[0])),
                    r.algebraic_add(wet.algebraic_mul(self.air_lp[1])),
                ];
            } else {
                *frame = [l, r];
            }
        }
        self.air_lp = [flush32(self.air_lp[0]), flush32(self.air_lp[1])];
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cabinet_models_and_air_shape_spectrum_cleanly() {
        let mut cab = Cabinet::new(
            CabinetSettings {
                model: 2,
                size: 0.5,
                air: 0.5,
                bass_db: 0.0,
                treble_db: 0.0,
            },
            48_000,
        );
        let mut io = vec![[0.0f32; 2]; 2048];
        io[0] = [1.0, 1.0];
        cab.process(&mut io);
        assert!(io.iter().flatten().all(|v| v.is_finite()));
        // Early reflection tail should be non-zero past 10 ms (~480 frames).
        let tail: f32 = io[400..1600].iter().map(|[l, r]| l.abs() + r.abs()).sum();
        assert!(tail > 0.05, "expected cabinet air reflections, got {tail}");
    }

    #[test]
    fn type0_and_type9_match_measured_spectral_targets() {
        let measure_db = |s: CabinetSettings, hz: f64| -> f64 {
            let mut cab = Cabinet::new(s, 48_000);
            let n = 24_000usize;
            let mut io: Vec<[f32; 2]> = (0..n)
                .map(|i| [0.2 * (std::f64::consts::TAU * hz * i as f64 / 48_000.0).sin() as f32; 2])
                .collect();
            let in_pow: f64 = io[n / 2..].iter().map(|f| f64::from(f[0]).powi(2)).sum();
            cab.process(&mut io);
            let out_pow: f64 = io[n / 2..].iter().map(|f| f64::from(f[0]).powi(2)).sum();
            10.0 * (out_pow / in_pow.max(1e-30)).log10()
        };
        let t0 = CabinetSettings {
            model: 0,
            size: 0.5,
            air: 0.0,
            bass_db: 0.0,
            treble_db: 0.0,
        };
        let g250 = measure_db(t0, 250.0);
        let g1k = measure_db(t0, 1000.0);
        let g8k = measure_db(t0, 8000.0);
        assert!((g250 - (-1.77)).abs() < 0.35, "g250={g250:.2}");
        assert!((g1k - (-6.45)).abs() < 0.35, "g1k={g1k:.2}");
        assert!((g8k - (-23.29)).abs() < 0.5, "g8k={g8k:.2}");

        let t9 = CabinetSettings {
            model: 9,
            size: 0.5,
            air: 0.0,
            bass_db: 0.0,
            treble_db: 0.0,
        };
        let t9_2k = measure_db(t9, 2000.0);
        let t9_12k = measure_db(t9, 12_000.0);
        assert!((t9_2k - (-21.0)).abs() < 1.0, "t9_2k={t9_2k:.2}");
        assert!((t9_12k - 8.6).abs() < 1.0, "t9_12k={t9_12k:.2}");

        let bass_up = measure_db(
            CabinetSettings {
                bass_db: 18.0,
                ..t0
            },
            100.0,
        ) - measure_db(t0, 100.0);
        let treb_up = measure_db(
            CabinetSettings {
                treble_db: 18.0,
                ..t0
            },
            4000.0,
        ) - measure_db(t0, 4000.0);
        assert!((bass_up - 16.0).abs() < 1.5, "bass_up={bass_up:.2}");
        assert!((treb_up - 15.0).abs() < 1.5, "treb_up={treb_up:.2}");
    }
}
