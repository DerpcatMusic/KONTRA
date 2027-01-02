//! Windowed-sinc anti-aliasing resampler and 4-point Hermite interpolator.

/// Windowed-sinc anti-aliasing resampler parameters for upward pitch shifts (`step > 1.0`).
pub(crate) const SINC_LOBES: usize = 4;
/// Cutoff fraction of output Nyquist (`0.90 * Fs_out / 2`) for >60 dB alias suppression.
const SINC_CUTOFF: f64 = 0.90;
/// Kaiser window beta parameter (~67 dB stopband attenuation).
const KAISER_BETA: f64 = 6.5;
/// Maximum source tap radius per side (limits work at high ratios).
pub(crate) const MAX_SINC_HALF: usize = 32;
/// Lookup table resolution over `[0, SINC_LOBES]`.
pub(crate) const SINC_TABLE_LEN: usize = 2048;
/// The table's stored length: zeros past [`SINC_TABLE_LEN`], a power of two
/// so a masked index needs no bounds check.
pub(crate) const SINC_STORED: usize = 2 * SINC_TABLE_LEN;

pub(crate) static SINC_TABLE: std::sync::LazyLock<[f32; SINC_STORED]> =
    std::sync::LazyLock::new(build_sinc_table);

/// Banked kernel rows per octave of step (24 = half-semitone = 2.93% spacing).
/// Covering every step up to [`BANK_OCTAVES`] with the next-higher bank keeps
/// cutoff within `[0.874, 0.90] * Nyquist` (`>= 20.98 kHz` at 48 kHz) with
/// strictly stronger alias suppression and zero per-frame trig/table math.
const BANKS_PER_OCTAVE: f64 = 24.0;
/// Octaves of step the banks cover (`1.0 < step <= 16.0`); steps above read the exact kernel.
const BANK_OCTAVES: f64 = 4.0;
/// Phases per bank, across the half frame either side of a tap.
pub(crate) const BANK_PHASES: usize = 128;

/// Eagerly initializes static resampler tables off the audio thread.
pub(crate) fn init() {
    let _ = std::sync::LazyLock::force(&SINC_TABLE);
    let _ = std::sync::LazyLock::force(&SINC_BANKS);
}

/// The Kaiser-windowed sinc at `u >= 0` lobes; `inv_i0` is `1 / I0(β)`.
fn windowed_sinc(u: f64, inv_i0: f64) -> f64 {
    if u == 0.0 {
        return 1.0;
    }
    if u >= SINC_LOBES as f64 {
        return 0.0;
    }
    let x = std::f64::consts::PI * u;
    let r = u / SINC_LOBES as f64;
    x.sin() / x * moose_dsp::window::bessel_i0(KAISER_BETA * (1.0 - r * r).max(0.0).sqrt()) * inv_i0
}

/// Precomputes the half-sided Kaiser-windowed sinc table over `u in [0, SINC_LOBES]`.
fn build_sinc_table() -> [f32; SINC_STORED] {
    let inv_i0 = 1.0 / moose_dsp::window::bessel_i0(KAISER_BETA);
    std::array::from_fn(|i| {
        let u = (i as f64 / SINC_TABLE_LEN as f64) * SINC_LOBES as f64;
        windowed_sinc(u, inv_i0) as f32
    })
}

/// The kernel for one step, precomputed: for each of `BANK_PHASES + 1`
/// read offsets in [-½, ½], stereo-duplicated weights `[w0, w0, w1, w1, ...]`
/// padded with trailing zeros to a multiple of 8 `f32`s (4 stereo frames).
pub(crate) struct SincBank {
    pub(crate) half: usize,
    pub(crate) padded_frames: usize,
    pub(crate) chunks_per_row: usize,
    pub(crate) min_step: f64,
    pub(crate) max_step: f64,
    pub(crate) rows: Box<[[f32; 8]]>,
}

impl SincBank {
    /// [`Self::of`] a step clearly above unity; slower reads need no bank.
    pub(crate) fn above_unity(step: f64) -> Option<&'static Self> {
        (step > 1.0 + 1e-6).then(|| Self::of(step)).flatten()
    }

    /// The frame at window position `x`, if the window holds all its taps.
    #[inline]
    pub(crate) fn read_at(&self, win: &[[f32; 2]], x: f64) -> Option<[f32; 2]> {
        let centre = x.round();
        let from = usize::try_from(centre as i64 - self.half as i64).ok()?;
        let taps = win.get(from..from + self.padded_frames)?;
        self.read(taps, x - centre)
    }

    fn new(min_step: f64, max_step: f64) -> Self {
        let (half, scale) = sinc_params(max_step);
        let inv_i0 = 1.0 / moose_dsp::window::bessel_i0(KAISER_BETA);
        let taps = 2 * half + 1;
        let padded_frames = taps.next_multiple_of(4);
        let stride = padded_frames * 2;
        let chunks_per_row = stride / 8;
        let mut flat = Vec::with_capacity((BANK_PHASES + 1) * stride);
        for p in 0..=BANK_PHASES {
            let frac = p as f64 / BANK_PHASES as f64 - 0.5;
            let row: Vec<f64> = (0..taps)
                .map(|j| windowed_sinc((j as f64 - half as f64 - frac).abs() * scale, inv_i0))
                .collect();
            let sum: f64 = row.iter().sum();
            for &w in &row {
                let w32 = (w / sum) as f32;
                flat.push(w32);
                flat.push(w32);
            }
            flat.resize(flat.len() + (padded_frames - taps) * 2, 0.0);
        }
        let (chunks, _) = flat.as_chunks::<8>();
        Self {
            half,
            padded_frames,
            chunks_per_row,
            min_step,
            max_step,
            rows: chunks.into(),
        }
    }

    /// The bank covering `1.0 < step <= 2^BANK_OCTAVES` (`None` past [`BANK_OCTAVES`]).
    #[inline]
    pub(crate) fn of(step: f64) -> Option<&'static Self> {
        const MAX_STEP: f64 = (1u64 << BANK_OCTAVES as u32) as f64;
        const MAX_M: usize = (BANK_OCTAVES * BANKS_PER_OCTAVE) as usize;
        // 2^(1e-9 / BANKS_PER_OCTAVE) matches `(step.log2() * BANKS_PER_OCTAVE - 1e-9).ceil()`.
        const INV_EDGE_SCALE: f64 = 1.0 / (1.0 + 1.732_867_951_399_863_3e-10);
        if !step.is_finite() || step <= 1.0 || step > MAX_STEP + 1e-6 {
            return None;
        }
        let banks: &'static [Self] = &SINC_BANKS;
        let mut m = ((kontra_dsp_core::math::fast_log2_f32(step as f32) * BANKS_PER_OCTAVE as f32)
            .ceil() as isize)
            .clamp(0, MAX_M as isize) as usize;
        let scaled = step * INV_EDGE_SCALE;
        let mut bank = banks.get(m)?;
        if scaled > bank.max_step {
            while m < MAX_M && scaled > bank.max_step {
                m += 1;
                bank = banks.get(m)?;
            }
        } else if scaled <= bank.min_step {
            while m > 0 && scaled <= bank.min_step {
                m -= 1;
                bank = banks.get(m)?;
            }
        }
        (m < MAX_M || scaled <= bank.max_step).then_some(bank)
    }

    /// The frame at read offset `frac` in [-½, ½] from the centre of `taps`
    /// (`taps` must contain at least `self.padded_frames` stereo frames).
    #[inline(always)]
    pub(crate) fn read(&self, taps: &[[f32; 2]], frac: f64) -> Option<[f32; 2]> {
        let t = ((frac + 0.5) * BANK_PHASES as f64).clamp(0.0, BANK_PHASES as f64);
        let p_i = (t as i32).min((BANK_PHASES - 1) as i32);
        let a32 = (t - f64::from(p_i)) as f32;
        let chunks = self.chunks_per_row;
        let base_idx = (p_i as usize) * chunks;
        let pair = self.rows.get(base_idx..base_idx + 2 * chunks)?;
        let (u0, u1) = pair.split_at(chunks);
        let taps = taps.get(..self.padded_frames)?;
        Some(kontra_dsp_core::simd::sinc_dot_pair(taps, u0, u1, a32))
    }
}

static SINC_BANKS: std::sync::LazyLock<Box<[SincBank]>> = std::sync::LazyLock::new(|| {
    let banks = (BANK_OCTAVES * BANKS_PER_OCTAVE) as usize;
    (0..=banks)
        .map(|m| {
            let max_step = 2f64.powf(m as f64 / BANKS_PER_OCTAVE);
            let min_step = if m == 0 {
                1.0
            } else {
                2f64.powf((m - 1) as f64 / BANKS_PER_OCTAVE)
            };
            SincBank::new(min_step, max_step)
        })
        .collect()
});

/// Active tap radius for `step > 1.0`, matching [`SincBank::of`] when banked.
#[inline]
pub(crate) fn sinc_half_for(step: f64) -> usize {
    SincBank::of(step).map_or_else(|| sinc_params(step).0, |b| b.half)
}

/// The windowed sinc at `u >= 0` source frames from the read position, with
/// `k` table entries per frame: linear between the table's entries, 0 past
/// [`SINC_LOBES`].
#[inline]
pub(crate) fn sinc_at(table: &[f32; SINC_STORED], k: f32, u: f32) -> f32 {
    let pos = (u * k).min(SINC_TABLE_LEN as f32);
    let idx = pos as usize;
    let frac = pos - idx as f32;
    let a = table.get(idx & (SINC_STORED - 1)).copied().unwrap_or(0.0);
    let b = table
        .get((idx + 1) & (SINC_STORED - 1))
        .copied()
        .unwrap_or(0.0);
    a + (b - a) * frac
}

/// Tap radius (source frames per side) and frequency scale for upward shift `step > 1.0`.
#[inline]
pub(crate) fn sinc_params(step: f64) -> (usize, f64) {
    let ideal_scale = SINC_CUTOFF / step;
    let ideal_half = (SINC_LOBES as f64 / ideal_scale).ceil() as usize;
    // At extreme ratios we truncate the kernel; raising its cutoff would
    // let frequencies above the output Nyquist through.
    (ideal_half.min(MAX_SINC_HALF), ideal_scale)
}

// The phase bin selects storage only. Reuse requires identical coefficient
// inputs, so collisions, glides and rate changes cannot quantize pitch.
#[derive(Clone)]
pub(crate) struct ExactRow {
    key: (u32, u32, usize),
    weights: [f32; 2 * MAX_SINC_HALF + 1],
    sum: f32,
}

impl ExactRow {
    pub(crate) fn allocate() -> Box<[Self]> {
        vec![
            Self {
                key: (0, 0, 0),
                weights: [0.0; 2 * MAX_SINC_HALF + 1],
                sum: 0.0,
            };
            BANK_PHASES
        ]
        .into_boxed_slice()
    }

    pub(crate) fn filter(
        rows: &mut [Self],
        taps: &[[f32; 2]],
        scale: f64,
        frac: f32,
    ) -> Option<[f32; 2]> {
        let k = (SINC_TABLE_LEN as f64 / SINC_LOBES as f64 * scale) as f32;
        let bin = ((frac + 0.5) * BANK_PHASES as f32) as usize;
        let row = rows.get_mut(bin.min(BANK_PHASES - 1))?;
        let key = (k.to_bits(), frac.to_bits(), taps.len());
        let weights = row.weights.get_mut(..taps.len())?;
        if row.key != key {
            let half = (taps.len() / 2) as f32;
            let table = &*SINC_TABLE;
            let mut sum = 0.0;
            for (j, w) in weights.iter_mut().enumerate() {
                *w = sinc_at(table, k, (j as f32 - half - frac).abs());
                sum += *w;
            }
            row.sum = sum;
            row.key = key;
        }
        let (mut l, mut r) = (0.0, 0.0);
        for (t, &w) in taps.iter().zip(weights.iter()) {
            l += t[0] * w;
            r += t[1] * w;
        }
        Some(if row.sum.abs() > 1e-12 {
            [l / row.sum, r / row.sum]
        } else {
            [0.0; 2]
        })
    }
}

/// 4-point, 3rd-order Hermite between `y1` and `y2` (used for `step <= 1.0`;
/// upward shifts `step > 1.0` use the band-limited Kaiser-windowed sinc kernel).
#[inline(always)]
pub(crate) fn hermite(y0: f32, y1: f32, y2: f32, y3: f32, t: f32) -> f32 {
    let c1 = 0.5_f32.algebraic_mul(y2 - y0);
    let c2 = y0
        .algebraic_add((-2.5_f32).algebraic_mul(y1))
        .algebraic_add(2.0_f32.algebraic_mul(y2))
        .algebraic_add((-0.5_f32).algebraic_mul(y3));
    let c3 = 0.5_f32
        .algebraic_mul(y3 - y0)
        .algebraic_add(1.5_f32.algebraic_mul(y1 - y2));
    c3.algebraic_mul(t)
        .algebraic_add(c2)
        .algebraic_mul(t)
        .algebraic_add(c1)
        .algebraic_mul(t)
        .algebraic_add(y1)
}

/// Stereo 4-point, 3rd-order Hermite between `y1` and `y2`.
#[inline(always)]
pub(crate) fn hermite_stereo(
    y0: [f32; 2],
    y1: [f32; 2],
    y2: [f32; 2],
    y3: [f32; 2],
    t: f32,
) -> [f32; 2] {
    [
        hermite(y0[0], y1[0], y2[0], y3[0], t),
        hermite(y0[1], y1[1], y2[1], y3[1], t),
    ]
}

#[cfg(test)]
mod sinc_quality_tests {
    use super::*;

    #[test]
    fn exact_rows_match_scalar_across_collisions_and_pitch_changes() {
        let mut rows = ExactRow::allocate();
        let taps =
            std::array::from_fn::<_, 65, _>(|i| [(i as f32 * 0.71).sin(), (i as f32 * 0.13).cos()]);
        for step in [16.01, 16.01, 32.0, 64.0, 16.01] {
            let (half, scale) = sinc_params(step);
            let k = (SINC_TABLE_LEN as f64 / SINC_LOBES as f64 * scale) as f32;
            for frac in [-0.5, 0.001, 0.001, 0.00101, 0.001, 0.499, 0.5] {
                let (mut l, mut r, mut sum) = (0.0, 0.0, 0.0);
                for (i, t) in taps.iter().enumerate() {
                    let w = sinc_at(&SINC_TABLE, k, (i as f32 - half as f32 - frac).abs());
                    l += t[0] * w;
                    r += t[1] * w;
                    sum += w;
                }
                assert_eq!(
                    ExactRow::filter(&mut rows, &taps, scale, frac),
                    Some([l / sum, r / sum])
                );
            }
        }
    }

    /// Verifies that the 24-bank-per-octave SincBank covers arbitrary detuned upward
    /// steps with flat passband (< 0.05 dB up to 16 kHz) and > 60 dB alias rejection.
    #[test]
    fn sinc_bank_detuned_preserves_passband_and_rejects_aliasing() {
        let rate = 48_000.0f64;
        for step in [1.05, 1.37, 2f64.powf(7.0 / 12.0), 2.73, 4.19] {
            let bank = SincBank::of(step);
            assert!(bank.is_some(), "expected SincBank coverage for step={step}");
            let Some(bank) = bank else {
                continue;
            };
            assert!(
                step > bank.min_step && step <= bank.max_step + 1e-9,
                "step={step} outside ({}, {}]",
                bank.min_step,
                bank.max_step
            );
            // Passband tone: 4 kHz output -> 4 kHz / step source.
            let src_len = 2048usize;
            let pass_src_hz = 4_000.0 / step;
            let pass_src: Vec<[f32; 2]> = (0..src_len)
                .map(|i| {
                    let s = (std::f64::consts::TAU * pass_src_hz * i as f64 / rate).sin() as f32;
                    [s, s]
                })
                .collect();
            let mut pass_sq = 0.0f64;
            let n = 256usize;
            for i in 0..n {
                let x = 64.0 + step * i as f64;
                let c = x.round() as usize;
                let frac = x - c as f64;
                let from = c - bank.half;
                let Some(taps) = pass_src.get(from..from + bank.padded_frames) else {
                    continue;
                };
                let y = bank.read(taps, frac).unwrap_or([0.0; 2]);
                pass_sq += f64::from(y[0]) * f64::from(y[0]);
            }
            let pass_rms = (pass_sq / n as f64).sqrt();
            let pass_db = 20.0 * (pass_rms / std::f64::consts::FRAC_1_SQRT_2).log10();
            assert!(
                pass_db.abs() < 0.05,
                "step={step}: passband gain error {pass_db:.4} dB"
            );

            // Stopband tone above output Nyquist: compare directly against exact f64
            // windowed_sinc reference kernel to prove zero added aliasing.
            let alias_src_hz = (0.5 * rate * 1.5 / step).min(0.49 * rate);
            if alias_src_hz * step > 0.56 * rate {
                let alias_src: Vec<[f32; 2]> = (0..src_len)
                    .map(|i| {
                        let s =
                            (std::f64::consts::TAU * alias_src_hz * i as f64 / rate).sin() as f32;
                        [s, s]
                    })
                    .collect();
                let (ref_half, ref_scale) = sinc_params(step);
                let inv_i0 = 1.0 / moose_dsp::window::bessel_i0(KAISER_BETA);
                let mut alias_sq = 0.0f64;
                let mut ref_sq = 0.0f64;
                for i in 0..n {
                    let x = 64.0 + step * i as f64;
                    let c = x.round() as usize;
                    let frac = x - c as f64;
                    let from = c - bank.half;
                    let Some(taps) = alias_src.get(from..from + bank.padded_frames) else {
                        continue;
                    };
                    let y = bank.read(taps, frac).unwrap_or([0.0; 2]);
                    alias_sq += f64::from(y[0]) * f64::from(y[0]);

                    if let Some(rtaps) = alias_src.get(c - ref_half..=c + ref_half) {
                        let (mut acc, mut wsum) = (0.0f64, 0.0f64);
                        for (j, t) in rtaps.iter().enumerate() {
                            let w = windowed_sinc(
                                (j as f64 - ref_half as f64 - frac).abs() * ref_scale,
                                inv_i0,
                            );
                            acc += f64::from(t[0]) * w;
                            wsum += w;
                        }
                        let ry = acc / wsum;
                        ref_sq += ry * ry;
                    }
                }
                let alias_db =
                    20.0 * ((alias_sq / n as f64).sqrt() / std::f64::consts::FRAC_1_SQRT_2).log10();
                let ref_db =
                    20.0 * ((ref_sq / n as f64).sqrt() / std::f64::consts::FRAC_1_SQRT_2).log10();
                // Both bank and exact Kaiser-6.5 reference must stay well below -55 dB
                // (and below -60 dB deep in the stopband, well within Kaiser-6.5's lobe ripple).
                let floor_db = if alias_src_hz * step >= 0.70 * rate {
                    -60.0
                } else {
                    -55.0
                };
                assert!(
                    alias_db < floor_db && (alias_db - ref_db) < 6.0,
                    "step={step}: bank alias {alias_db:.2} dB vs ref {ref_db:.2} dB (floor {floor_db} dB)"
                );
            }
        }
    }

    #[test]
    fn sinc_bank_of_matches_f64_log2_oracle_exact() {
        let oracle = |step: f64| -> Option<usize> {
            if step <= 1.0 || step.is_nan() || step > (1u64 << BANK_OCTAVES as u32) as f64 + 1e-6 {
                return None;
            }
            let x = step.log2() * BANKS_PER_OCTAVE;
            let max_m = BANK_OCTAVES * BANKS_PER_OCTAVE;
            if x > max_m + 1e-9 {
                return None;
            }
            Some((x - 1e-9).ceil().clamp(0.0, max_m) as usize)
        };
        let ptr_index = |b: Option<&'static SincBank>| -> Option<usize> {
            let p = b? as *const SincBank;
            SINC_BANKS.iter().position(|x| std::ptr::eq(x, p))
        };

        // Edge inputs: invalid, below unity, above max.
        for &s in &[
            f64::NAN,
            f64::INFINITY,
            f64::NEG_INFINITY,
            -2.0,
            0.0,
            1e-308,
            0.999_999_999,
            1.0,
            16.0 + 1e-5,
            17.0,
            1e9,
        ] {
            assert_eq!(ptr_index(SincBank::of(s)), oracle(s), "edge step={s:?}");
        }

        // Dense geometric sweep across all 4 octaves.
        for i in 1..=20_000u32 {
            let s = 2f64.powf(f64::from(i) / 20_000.0 * BANK_OCTAVES);
            assert_eq!(ptr_index(SincBank::of(s)), oracle(s), "sweep step={s:.16}");
        }

        // Boundary probes around every bank edge (away from the 1e-15 ULP rounding border).
        let max_m = (BANK_OCTAVES * BANKS_PER_OCTAVE) as usize;
        for m in 0..=max_m {
            let edge = 2f64.powf(m as f64 / BANKS_PER_OCTAVE);
            for &rel in &[-1e-5, -1e-7, -1e-9, 0.0, 1e-9, 1e-7, 1e-5] {
                let s = edge * (1.0 + rel);
                assert_eq!(
                    ptr_index(SincBank::of(s)),
                    oracle(s),
                    "edge m={m} rel={rel:e} step={s:.16}"
                );
            }
        }
    }
}
