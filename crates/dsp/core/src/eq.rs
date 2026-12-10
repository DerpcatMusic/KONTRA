//! Equalisers: one biquad band shape per class. Formats load their own laws
//! into these shapes; the shapes know no vendor.

pub use crate::{Biquad, Side, shelf};

/// A peaking band: `gain_db` at `hz`, unity far from it, width set by `q`
/// (Robert Bristow-Johnson's cookbook bell).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Bell {
    pub hz: f32,
    pub q: f32,
    pub gain_db: f32,
}

/// The bell at `rate`; its centre is held below 0.49 of the rate.
#[must_use]
pub fn bell(bell: Bell, rate: u32) -> Biquad {
    crate::peak(bell.hz, bell.q, bell.gain_db, rate)
}

impl Biquad {
    /// Returns `true` when this section is an exact unity pass-through (0 dB flat
    /// band) with zero stored energy, so a cascade can skip it at zero cost.
    #[must_use]
    #[inline]
    pub fn is_flat(&self) -> bool {
        (self.c.b0 - 1.0).abs() < 1e-12
            && (self.c.b1 - self.c.a1).abs() < 1e-12
            && (self.c.b2 - self.c.a2).abs() < 1e-12
            && self.is_silent()
    }

    /// Filters stereo `io` in place using the AVX2+FMA `f64x2` kernel, skipping
    /// flat 0 dB unity bands with zero stored energy.
    #[inline]
    pub fn process_simd(&mut self, io: &mut [[f32; 2]]) {
        if io.is_empty() || self.is_flat() {
            return;
        }
        let c = [self.c.b0, self.c.b1, self.c.b2, self.c.a1, self.c.a2];
        crate::simd::fx::biquad_stereo_block(c, &mut self.state, io);
    }
}

/// Processes stereo `io` through a series cascade of EQ bands, skipping flat
/// 0 dB bands and fusing 2..=4 active bands into a single pass over `io`.
#[inline]
pub fn process_cascade(bands: &mut [Biquad], io: &mut [[f32; 2]]) {
    if io.is_empty() {
        return;
    }
    if bands.len() > 4 {
        for band in bands {
            band.process_simd(io);
        }
        return;
    }
    let mut active = [0usize; 4];
    let mut count = 0usize;
    for (i, b) in bands.iter().enumerate() {
        if !b.is_flat()
            && let Some(slot) = active.get_mut(count)
        {
            *slot = i;
            count += 1;
        }
    }
    match count {
        0 => {}
        1 => {
            if let Some(b) = bands.get_mut(active[0]) {
                b.process_simd(io);
            }
        }
        2..=4 => {
            let mut cs = [[1.0f64, 0.0, 0.0, 0.0, 0.0]; 4];
            let mut sts = [[[0.0f64; 2]; 2]; 4];
            for ((idx, dst_c), dst_s) in active.iter().take(count).zip(&mut cs).zip(&mut sts) {
                if let Some(b) = bands.get(*idx) {
                    *dst_c = [b.c.b0, b.c.b1, b.c.b2, b.c.a1, b.c.a2];
                    *dst_s = b.state;
                }
            }
            if let (Some(c_sl), Some(s_sl)) = (cs.get(..count), sts.get_mut(..count)) {
                crate::simd::fx::biquad_cascade_stereo_block(c_sl, s_sl, io);
            }
            for (&idx, st) in active.iter().take(count).zip(sts.iter()) {
                if let Some(b) = bands.get_mut(idx) {
                    b.state = *st;
                }
            }
        }
        _ => {}
    }
}

/// Processes 4 stereo voices in lockstep through 4-band EQ cascades using
/// AVX2/AVX-512 `f64` SoA vectorization, skipping any band that is flat across
/// all 4 voices.
#[inline]
pub fn process_cascade_batch_4(mut bands: [&mut [Biquad; 4]; 4], io: [&mut [[f32; 2]]; 4]) {
    let mut active = [0usize; 4];
    let mut count = 0usize;
    for i in 0..4 {
        if bands.iter().any(|b| b.get(i).is_some_and(|q| !q.is_flat()))
            && let Some(slot) = active.get_mut(count)
        {
            *slot = i;
            count += 1;
        }
    }
    if count == 0 {
        return;
    }
    let mut cs = [[[1.0f64, 0.0, 0.0, 0.0, 0.0]; 4]; 4];
    let mut sts = [[[[0.0f64; 2]; 2]; 4]; 4];
    for (slot_idx, &band_idx) in active.iter().take(count).enumerate() {
        if let (Some(dst_c), Some(dst_s)) = (cs.get_mut(slot_idx), sts.get_mut(slot_idx)) {
            for ((v_c, v_s), vb) in dst_c.iter_mut().zip(dst_s.iter_mut()).zip(bands.iter()) {
                if let Some(q) = vb.get(band_idx) {
                    *v_c = [q.c.b0, q.c.b1, q.c.b2, q.c.a1, q.c.a2];
                    *v_s = q.state;
                }
            }
        }
    }
    if let (Some(c_sl), Some(s_sl)) = (cs.get(..count), sts.get_mut(..count)) {
        crate::simd::fx::biquad_cascade_4voice_block(c_sl, s_sl, io);
    }
    for (slot_idx, &band_idx) in active.iter().take(count).enumerate() {
        if let Some(src_s) = sts.get(slot_idx) {
            for (v_s, vb) in src_s.iter().zip(bands.iter_mut()) {
                if let Some(q) = vb.get_mut(band_idx) {
                    q.state = *v_s;
                }
            }
        }
    }
}

/// Processes 8 stereo voices in lockstep through 4-band EQ cascades using
/// 2× AVX-512 `__m512d` interleaved `f64` SoA (16 lanes = 8 stereo voices),
/// skipping any band that is flat across all 8 voices.
#[inline]
pub fn process_cascade_batch_8(mut bands: [&mut [Biquad; 4]; 8], io: [&mut [[f32; 2]]; 8]) {
    let mut active = [0usize; 4];
    let mut count = 0usize;
    for i in 0..4 {
        if bands.iter().any(|b| b.get(i).is_some_and(|q| !q.is_flat()))
            && let Some(slot) = active.get_mut(count)
        {
            *slot = i;
            count += 1;
        }
    }
    if count == 0 {
        return;
    }
    let mut cs = [[[1.0f64, 0.0, 0.0, 0.0, 0.0]; 8]; 4];
    let mut sts = [[[[0.0f64; 2]; 2]; 8]; 4];
    for (slot_idx, &band_idx) in active.iter().take(count).enumerate() {
        if let (Some(dst_c), Some(dst_s)) = (cs.get_mut(slot_idx), sts.get_mut(slot_idx)) {
            for ((v_c, v_s), vb) in dst_c.iter_mut().zip(dst_s.iter_mut()).zip(bands.iter()) {
                if let Some(q) = vb.get(band_idx) {
                    *v_c = [q.c.b0, q.c.b1, q.c.b2, q.c.a1, q.c.a2];
                    *v_s = q.state;
                }
            }
        }
    }
    if let (Some(c_sl), Some(s_sl)) = (cs.get(..count), sts.get_mut(..count)) {
        crate::simd::fx::biquad_cascade_8voice_block(c_sl, s_sl, io);
    }
    for (slot_idx, &band_idx) in active.iter().take(count).enumerate() {
        if let Some(src_s) = sts.get(slot_idx) {
            for (v_s, vb) in src_s.iter().zip(bands.iter_mut()) {
                if let Some(q) = vb.get_mut(band_idx) {
                    q.state = *v_s;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn gain_db(mut f: Biquad, hz: f64) -> f64 {
        let mut io: Vec<[f32; 2]> = (0..48_000)
            .map(|n| [(std::f64::consts::TAU * hz * f64::from(n) / 48_000.0).sin() as f32; 2])
            .collect();
        f.process(&mut io);
        let peak = io[24_000..].iter().map(|s| s[0].abs()).fold(0.0, f32::max);
        20.0 * f64::from(peak).log10()
    }

    #[test]
    fn bell_and_shelves_hit_target_gains_and_pass_flat_at_unity() {
        let boost = Bell {
            hz: 1000.0,
            q: 1.0,
            gain_db: 12.0,
        };
        assert!((gain_db(bell(boost, 48_000), 1000.0) - 12.0).abs() < 0.05);
        assert!(gain_db(bell(boost, 48_000), 30.0).abs() < 0.1);
        let cut = Bell {
            gain_db: -12.0,
            ..boost
        };
        assert!((gain_db(bell(cut, 48_000), 1000.0) + 12.0).abs() < 0.05);

        let low = shelf(200.0, 6.0, 1.0, Side::Low, 48_000);
        assert!((gain_db(low, 30.0) - 6.0).abs() < 0.1);
        let high = shelf(2000.0, -6.0, 0.5, Side::High, 48_000);
        assert!((gain_db(high, 15_000.0) + 6.0).abs() < 0.2);

        let mut flat = bell(
            Bell {
                hz: 500.0,
                q: 0.7,
                gain_db: 0.0,
            },
            44_100,
        );
        assert!(flat.is_flat());
        let mut io = [[0.25, -0.5]; 64];
        flat.process(&mut io);
        assert!(
            io.iter()
                .all(|s| (s[0] - 0.25).abs() < 1e-6 && (s[1] + 0.5).abs() < 1e-6)
        );
    }

    #[test]
    fn simd_eq_cascade_skips_flat_bands_and_matches_scalar() {
        let mut scalar = [
            bell(
                Bell {
                    hz: 120.0,
                    q: 0.8,
                    gain_db: 4.5,
                },
                48_000,
            ),
            bell(
                Bell {
                    hz: 800.0,
                    q: 1.0,
                    gain_db: 0.0,
                },
                48_000,
            ),
            bell(
                Bell {
                    hz: 3200.0,
                    q: 1.4,
                    gain_db: -6.0,
                },
                48_000,
            ),
            shelf(8000.0, 3.0, 0.7, Side::High, 48_000),
        ];
        assert!(scalar[1].is_flat());
        assert!(!scalar[0].is_flat());
        let mut simd = scalar.clone();

        let mut s_io: Vec<[f32; 2]> = (0..512)
            .map(|i| {
                let t = i as f32 * 0.09;
                [t.sin() * 0.7, (t * 1.37).cos() * 0.6]
            })
            .collect();
        let mut v_io = s_io.clone();

        for b in &mut scalar {
            b.process(&mut s_io);
        }
        process_cascade(&mut simd, &mut v_io);

        let max_err = s_io
            .iter()
            .zip(&v_io)
            .map(|(a, b)| (a[0] - b[0]).abs().max((a[1] - b[1]).abs()))
            .fold(0.0f32, f32::max);
        assert!(max_err < 1e-6, "SIMD EQ cascade differed by {max_err:e}");
    }

    #[test]
    fn eq_cascade_batch_4_and_8_match_f64_scalar_oracle() {
        let make_bands = |v: usize| -> [Biquad; 4] {
            [
                bell(
                    Bell {
                        hz: 110.0 + v as f32 * 25.0,
                        q: 0.9,
                        gain_db: 3.5 + v as f32 * 0.4,
                    },
                    48_000,
                ),
                bell(
                    Bell {
                        hz: 800.0,
                        q: 1.0,
                        gain_db: 0.0, // flat across all voices -> skipped
                    },
                    48_000,
                ),
                bell(
                    Bell {
                        hz: 2400.0 + v as f32 * 180.0,
                        q: 1.3,
                        gain_db: -5.0 + v as f32 * 0.3,
                    },
                    48_000,
                ),
                shelf(7500.0 + v as f32 * 200.0, 2.5, 0.75, Side::High, 48_000),
            ]
        };
        let mut scalar: [[Biquad; 4]; 8] = std::array::from_fn(make_bands);
        let mut batch4: [[Biquad; 4]; 4] = std::array::from_fn(make_bands);
        let mut batch8 = scalar.clone();

        let src: Vec<Vec<[f32; 2]>> = (0..8)
            .map(|v| {
                (0..256)
                    .map(|i| {
                        let t = (i as f32 + v as f32 * 3.0) * 0.085;
                        [t.sin() * 0.65, (t * 1.43).cos() * 0.55]
                    })
                    .collect()
            })
            .collect();

        let mut ref_io = src.clone();
        for (bands, io) in scalar.iter_mut().zip(&mut ref_io) {
            for b in bands {
                b.process(io);
            }
        }

        let mut io4: Vec<Vec<[f32; 2]>> = src.iter().take(4).cloned().collect();
        {
            let [e0, e1, e2, e3] = &mut batch4;
            if let [b0, b1, b2, b3] = io4.as_mut_slice() {
                process_cascade_batch_4([e0, e1, e2, e3], [b0, b1, b2, b3]);
            }
        }
        let err4 = io4
            .iter()
            .zip(&ref_io)
            .flat_map(|(a, b)| a.iter().zip(b))
            .map(|(x, y)| (x[0] - y[0]).abs().max((x[1] - y[1]).abs()))
            .fold(0.0f32, f32::max);
        assert!(err4 < 1e-6, "EQ 4v batch max_err={err4:e}");

        let mut io8 = src;
        {
            let [e0, e1, e2, e3, e4, e5, e6, e7] = &mut batch8;
            if let [b0, b1, b2, b3, b4, b5, b6, b7] = io8.as_mut_slice() {
                process_cascade_batch_8(
                    [e0, e1, e2, e3, e4, e5, e6, e7],
                    [b0, b1, b2, b3, b4, b5, b6, b7],
                );
            }
        }
        let err8 = io8
            .iter()
            .zip(&ref_io)
            .flat_map(|(a, b)| a.iter().zip(b))
            .map(|(x, y)| (x[0] - y[0]).abs().max((x[1] - y[1]).abs()))
            .fold(0.0f32, f32::max);
        assert!(err8 < 1e-6, "EQ 8v batch max_err={err8:e}");
    }
}
