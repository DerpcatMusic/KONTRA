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

#[inline(always)]
fn step_biquad_f64(c: crate::Coeffs<f64>, st: &mut [[f64; 2]; 2], xl: f64, xr: f64) -> (f64, f64) {
    let yl = c.b0.algebraic_mul(xl).algebraic_add(st[0][0]);
    let yr = c.b0.algebraic_mul(xr).algebraic_add(st[1][0]);
    st[0][0] =
        c.b1.algebraic_mul(xl)
            .algebraic_sub(c.a1.algebraic_mul(yl))
            .algebraic_add(st[0][1]);
    st[1][0] =
        c.b1.algebraic_mul(xr)
            .algebraic_sub(c.a1.algebraic_mul(yr))
            .algebraic_add(st[1][1]);
    st[0][1] = c.b2.algebraic_mul(xl).algebraic_sub(c.a2.algebraic_mul(yl));
    st[1][1] = c.b2.algebraic_mul(xr).algebraic_sub(c.a2.algebraic_mul(yr));
    (yl, yr)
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
            let mut cs = [crate::Coeffs {
                b0: 1.0,
                b1: 0.0,
                b2: 0.0,
                a1: 0.0,
                a2: 0.0,
            }; 4];
            let mut sts = [[[0.0f64; 2]; 2]; 4];
            for ((idx, dst_c), dst_s) in active.iter().take(count).zip(&mut cs).zip(&mut sts) {
                if let Some(b) = bands.get(*idx) {
                    *dst_c = b.c;
                    *dst_s = b.state;
                }
            }
            for frame in io.iter_mut() {
                let mut xl = f64::from(frame[0]);
                let mut xr = f64::from(frame[1]);
                for (c, st) in cs.iter().take(count).zip(sts.iter_mut()) {
                    (xl, xr) = step_biquad_f64(*c, st, xl, xr);
                }
                *frame = [xl as f32, xr as f32];
            }
            for (&idx, st) in active.iter().take(count).zip(sts.iter()) {
                if let Some(b) = bands.get_mut(idx) {
                    b.state = *st;
                    crate::flush(b.state.as_flattened_mut());
                }
            }
        }
        _ => {}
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
}
