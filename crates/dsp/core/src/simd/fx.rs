//! AVX2+FMA SIMD kernels for modulation FX (Choir, Notches) and stereo EQ.

#![allow(unsafe_code)]

#[cfg(target_arch = "x86_64")]
use std::sync::atomic::{AtomicU8, Ordering};

use super::detect_tier;

#[cfg(target_arch = "x86_64")]
#[inline]
fn has_avx512() -> bool {
    static AVX512: AtomicU8 = AtomicU8::new(0);
    let c = AVX512.load(Ordering::Relaxed);
    if c != 0 {
        return c == 2;
    }
    let ok = std::arch::is_x86_feature_detected!("avx512f")
        && std::arch::is_x86_feature_detected!("avx512vl")
        && std::arch::is_x86_feature_detected!("avx512dq")
        && std::arch::is_x86_feature_detected!("avx512bw");
    AVX512.store(if ok { 2 } else { 1 }, Ordering::Relaxed);
    ok
}

/// Flushes subnormals below `1e-20` to `0.0`.
#[inline(always)]
fn flush_f32(x: f32) -> f32 {
    if x.abs() < 1e-20 { 0.0 } else { x }
}

/// Flushes subnormals below `1e-20` to `0.0`.
#[inline(always)]
fn flush_f64(x: f64) -> f64 {
    if x.abs() < 1e-20 { 0.0 } else { x }
}

#[inline(always)]
fn fract_f64(x: f64) -> f64 {
    x - x.floor()
}

/// Portable polynomial sine matching `delay::sine` to `< 1e-7`.
#[inline(always)]
fn poly_sine_f64(cycles: f64) -> f64 {
    let f = fract_f64(cycles);
    let x = if f >= 0.5 { f - 1.0 } else { f };
    let t = if x > 0.25 {
        0.5 - x
    } else if x < -0.25 {
        -0.5 - x
    } else {
        x
    };
    let u = t * std::f64::consts::TAU;
    let u2 = u * u;
    u * (1.0 + u2 * (-1.0 / 6.0 + u2 * (1.0 / 120.0 + u2 * (-1.0 / 5_040.0 + u2 / 362_880.0))))
}

// ============================================================================
// 1. Stereo f64x2 Biquad (TDF-II) for EQ Cascades
// ============================================================================

/// Processes stereo `io` in place through a TDF-II `f64` biquad `[b0, b1, b2, a1, a2]`.
#[inline]
pub fn biquad_stereo_block(c: [f64; 5], state: &mut [[f64; 2]; 2], io: &mut [[f32; 2]]) {
    #[cfg(target_arch = "x86_64")]
    if detect_tier() >= 2 {
        // SAFETY: `detect_tier() >= 2` verified avx2 + fma at runtime.
        unsafe { biquad_stereo_avx2(c, state, io) };
        return;
    }
    #[cfg(target_arch = "aarch64")]
    if detect_tier() == super::TIER_NEON {
        // SAFETY: NEON is architecturally mandatory on AArch64.
        unsafe { biquad_stereo_neon(c, state, io) };
        return;
    }
    biquad_stereo_scalar(c, state, io);
}

/// NEON `float64x2` (L, R) TDF-II biquad; same fused schedule as the AVX2 path.
#[cfg(target_arch = "aarch64")]
#[target_feature(enable = "neon")]
fn biquad_stereo_neon(c: [f64; 5], state: &mut [[f64; 2]; 2], io: &mut [[f32; 2]]) {
    use std::arch::aarch64::{
        float32x2_t, float64x2_t, vcvt_f32_f64, vcvt_f64_f32, vdupq_n_f64, vfmaq_f64, vfmsq_f64,
        vmulq_f64,
    };
    let [b0, b1, b2, a1, a2] = c;
    let vb0 = vdupq_n_f64(b0);
    let vb1 = vdupq_n_f64(b1);
    let vb2 = vdupq_n_f64(b2);
    let va1 = vdupq_n_f64(a1);
    let va2 = vdupq_n_f64(a2);
    // SAFETY: `[f64; 2]` and `float64x2_t` have identical 16-byte layout.
    let mut s0: float64x2_t = unsafe { std::mem::transmute([state[0][0], state[1][0]]) };
    // SAFETY: as above.
    let mut s1: float64x2_t = unsafe { std::mem::transmute([state[0][1], state[1][1]]) };
    for frame in io {
        // SAFETY: `[f32; 2]` and `float32x2_t` have identical 8-byte layout.
        let x = vcvt_f64_f32(unsafe { std::mem::transmute::<[f32; 2], float32x2_t>(*frame) });
        let y = vfmaq_f64(s0, vb0, x);
        s0 = vfmaq_f64(vfmsq_f64(s1, va1, y), vb1, x);
        s1 = vfmsq_f64(vmulq_f64(vb2, x), va2, y);
        // SAFETY: as above.
        *frame = unsafe { std::mem::transmute::<float32x2_t, [f32; 2]>(vcvt_f32_f64(y)) };
    }
    // SAFETY: `float64x2_t` and `[f64; 2]` have identical 16-byte layout.
    let (st0, st1): ([f64; 2], [f64; 2]) =
        unsafe { (std::mem::transmute(s0), std::mem::transmute(s1)) };
    *state = [
        [flush_f64(st0[0]), flush_f64(st1[0])],
        [flush_f64(st0[1]), flush_f64(st1[1])],
    ];
}

#[inline(always)]
fn biquad_stereo_scalar(c: [f64; 5], state: &mut [[f64; 2]; 2], io: &mut [[f32; 2]]) {
    let [b0, b1, b2, a1, a2] = c;
    let [mut s0l, mut s1l] = state[0];
    let [mut s0r, mut s1r] = state[1];
    for frame in io {
        let xl = f64::from(frame[0]);
        let xr = f64::from(frame[1]);
        let yl = b0 * xl + s0l;
        let yr = b0 * xr + s0r;
        s0l = b1 * xl - a1 * yl + s1l;
        s0r = b1 * xr - a1 * yr + s1r;
        s1l = b2 * xl - a2 * yl;
        s1r = b2 * xr - a2 * yr;
        *frame = [yl as f32, yr as f32];
    }
    *state = [
        [flush_f64(s0l), flush_f64(s1l)],
        [flush_f64(s0r), flush_f64(s1r)],
    ];
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2,fma")]
fn biquad_stereo_avx2(c: [f64; 5], state: &mut [[f64; 2]; 2], io: &mut [[f32; 2]]) {
    use std::arch::x86_64::{__m128d, _mm_fmadd_pd, _mm_fnmadd_pd, _mm_mul_pd, _mm_set1_pd};
    let [b0, b1, b2, a1, a2] = c;
    let vb0 = _mm_set1_pd(b0);
    let vb1 = _mm_set1_pd(b1);
    let vb2 = _mm_set1_pd(b2);
    let va1 = _mm_set1_pd(a1);
    let va2 = _mm_set1_pd(a2);
    let mut s0: __m128d = unsafe { std::mem::transmute([state[0][0], state[1][0]]) };
    let mut s1: __m128d = unsafe { std::mem::transmute([state[0][1], state[1][1]]) };
    for frame in io {
        let x: __m128d = unsafe { std::mem::transmute([f64::from(frame[0]), f64::from(frame[1])]) };
        let y = _mm_fmadd_pd(vb0, x, s0);
        s0 = _mm_fmadd_pd(vb1, x, _mm_fnmadd_pd(va1, y, s1));
        s1 = _mm_fnmadd_pd(va2, y, _mm_mul_pd(vb2, x));
        let out: [f64; 2] = unsafe { std::mem::transmute(y) };
        *frame = [out[0] as f32, out[1] as f32];
    }
    let st0: [f64; 2] = unsafe { std::mem::transmute(s0) };
    let st1: [f64; 2] = unsafe { std::mem::transmute(s1) };
    *state = [
        [flush_f64(st0[0]), flush_f64(st1[0])],
        [flush_f64(st0[1]), flush_f64(st1[1])],
    ];
}

/// Processes stereo `io` in place through a series cascade of `1..=4` TDF-II
/// `f64` biquads `[b0, b1, b2, a1, a2]` in a single pass using `__m128d` FMA.
#[inline]
pub fn biquad_cascade_stereo_block(
    coeffs: &[[f64; 5]],
    states: &mut [[[f64; 2]; 2]],
    io: &mut [[f32; 2]],
) {
    let nb = coeffs.len().min(states.len());
    if io.is_empty() || nb == 0 {
        return;
    }
    #[cfg(target_arch = "x86_64")]
    if detect_tier() >= 2 && nb <= 4 {
        // SAFETY: `detect_tier() >= 2` verified avx2 + fma at runtime.
        unsafe {
            match nb {
                1 => biquad_cascade_stereo_avx2::<1>(coeffs, states, io),
                2 => biquad_cascade_stereo_avx2::<2>(coeffs, states, io),
                3 => biquad_cascade_stereo_avx2::<3>(coeffs, states, io),
                4 => biquad_cascade_stereo_avx2::<4>(coeffs, states, io),
                _ => {}
            }
        }
        return;
    }
    for (c, st) in coeffs.iter().take(nb).zip(states.iter_mut().take(nb)) {
        biquad_stereo_block(*c, st, io);
    }
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2,fma")]
fn biquad_cascade_stereo_avx2<const B: usize>(
    coeffs: &[[f64; 5]],
    states: &mut [[[f64; 2]; 2]],
    io: &mut [[f32; 2]],
) {
    use std::arch::x86_64::{__m128d, _mm_fmadd_pd, _mm_fnmadd_pd, _mm_mul_pd, _mm_set1_pd};

    let c: [[__m128d; 5]; B] = std::array::from_fn(|b| {
        let [b0, b1, b2, a1, a2] = coeffs[b];
        [
            _mm_set1_pd(b0),
            _mm_set1_pd(b1),
            _mm_set1_pd(b2),
            _mm_set1_pd(a1),
            _mm_set1_pd(a2),
        ]
    });
    let mut s0: [__m128d; B] =
        std::array::from_fn(|b| unsafe { std::mem::transmute([states[b][0][0], states[b][1][0]]) });
    let mut s1: [__m128d; B] =
        std::array::from_fn(|b| unsafe { std::mem::transmute([states[b][0][1], states[b][1][1]]) });

    for frame in io.iter_mut() {
        let mut x: __m128d =
            unsafe { std::mem::transmute([f64::from(frame[0]), f64::from(frame[1])]) };
        for b in 0..B {
            let y = _mm_fmadd_pd(c[b][0], x, s0[b]);
            s0[b] = _mm_fmadd_pd(c[b][1], x, _mm_fnmadd_pd(c[b][3], y, s1[b]));
            s1[b] = _mm_fnmadd_pd(c[b][4], y, _mm_mul_pd(c[b][2], x));
            x = y;
        }
        let out: [f64; 2] = unsafe { std::mem::transmute(x) };
        *frame = [out[0] as f32, out[1] as f32];
    }

    for b in 0..B {
        let st0: [f64; 2] = unsafe { std::mem::transmute(s0[b]) };
        let st1: [f64; 2] = unsafe { std::mem::transmute(s1[b]) };
        states[b] = [
            [flush_f64(st0[0]), flush_f64(st1[0])],
            [flush_f64(st0[1]), flush_f64(st1[1])],
        ];
    }
}

/// Processes 4 stereo voices in lockstep through a series cascade of `1..=4`
/// TDF-II `f64` biquads using AVX-512 (`__m512d`, 8 `f64` lanes) or AVX2
/// (2× `__m256d`, 8 `f64` lanes).
#[inline]
pub fn biquad_cascade_4voice_block(
    coeffs: &[[[f64; 5]; 4]],
    states: &mut [[[[f64; 2]; 2]; 4]],
    io: [&mut [[f32; 2]]; 4],
) {
    let nb = coeffs.len().min(states.len());
    let n = io.iter().map(|b| b.len()).min().unwrap_or(0);
    if n == 0 || nb == 0 {
        return;
    }
    #[cfg(target_arch = "x86_64")]
    if nb <= 4 {
        if has_avx512() {
            // SAFETY: `has_avx512()` verified avx512f/vl/dq/bw at runtime.
            unsafe {
                match nb {
                    1 => biquad_cascade_4voice_avx512::<1>(coeffs, states, io),
                    2 => biquad_cascade_4voice_avx512::<2>(coeffs, states, io),
                    3 => biquad_cascade_4voice_avx512::<3>(coeffs, states, io),
                    4 => biquad_cascade_4voice_avx512::<4>(coeffs, states, io),
                    _ => {}
                }
            }
            return;
        }
        if detect_tier() >= 2 {
            // SAFETY: `detect_tier() >= 2` verified avx2 + fma at runtime.
            unsafe {
                match nb {
                    1 => biquad_cascade_4voice_avx2::<1>(coeffs, states, io),
                    2 => biquad_cascade_4voice_avx2::<2>(coeffs, states, io),
                    3 => biquad_cascade_4voice_avx2::<3>(coeffs, states, io),
                    4 => biquad_cascade_4voice_avx2::<4>(coeffs, states, io),
                    _ => {}
                }
            }
            return;
        }
    }
    for v in 0..4 {
        for b in 0..nb {
            biquad_stereo_block(coeffs[b][v], &mut states[b][v], &mut io[v][..n]);
        }
    }
}

/// Processes 8 stereo voices in lockstep through a series cascade of `1..=4`
/// TDF-II `f64` biquads using 2 interleaved AVX-512 `__m512d` streams (16 `f64`
/// lanes = 8 stereo voices, saturating dual FMA pipes) when available, else
/// 2× 4-voice AVX2.
#[inline]
pub fn biquad_cascade_8voice_block(
    coeffs: &[[[f64; 5]; 8]],
    states: &mut [[[[f64; 2]; 2]; 8]],
    io: [&mut [[f32; 2]]; 8],
) {
    let nb = coeffs.len().min(states.len());
    let n = io.iter().map(|b| b.len()).min().unwrap_or(0);
    if n == 0 || nb == 0 {
        return;
    }
    #[cfg(target_arch = "x86_64")]
    if has_avx512() && nb <= 4 {
        // SAFETY: `has_avx512()` verified avx512f/vl/dq/bw at runtime.
        unsafe {
            match nb {
                1 => biquad_cascade_8voice_avx512::<1>(coeffs, states, io),
                2 => biquad_cascade_8voice_avx512::<2>(coeffs, states, io),
                3 => biquad_cascade_8voice_avx512::<3>(coeffs, states, io),
                4 => biquad_cascade_8voice_avx512::<4>(coeffs, states, io),
                _ => {}
            }
        }
        return;
    }
    let [b0, b1, b2, b3, b4, b5, b6, b7] = io;
    let mut c_lo = [[[0.0f64; 5]; 4]; 4];
    let mut c_hi = [[[0.0f64; 5]; 4]; 4];
    let mut s_lo = [[[[0.0f64; 2]; 2]; 4]; 4];
    let mut s_hi = [[[[0.0f64; 2]; 2]; 4]; 4];
    let bands = nb.min(4);
    for b in 0..bands {
        c_lo[b].copy_from_slice(&coeffs[b][..4]);
        c_hi[b].copy_from_slice(&coeffs[b][4..8]);
        s_lo[b].copy_from_slice(&states[b][..4]);
        s_hi[b].copy_from_slice(&states[b][4..8]);
    }
    biquad_cascade_4voice_block(&c_lo[..bands], &mut s_lo[..bands], [b0, b1, b2, b3]);
    biquad_cascade_4voice_block(&c_hi[..bands], &mut s_hi[..bands], [b4, b5, b6, b7]);
    for b in 0..bands {
        states[b][..4].copy_from_slice(&s_lo[b]);
        states[b][4..8].copy_from_slice(&s_hi[b]);
    }
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2,fma")]
fn biquad_cascade_4voice_avx2<const B: usize>(
    coeffs: &[[[f64; 5]; 4]],
    states: &mut [[[[f64; 2]; 2]; 4]],
    mut io: [&mut [[f32; 2]]; 4],
) {
    use std::arch::x86_64::*;

    let n = io.iter().map(|b| b.len()).min().unwrap_or(0);
    let pack_c = |b: usize, k: usize, lo: usize| -> __m256d {
        unsafe {
            std::mem::transmute([
                coeffs[b][lo][k],
                coeffs[b][lo][k],
                coeffs[b][lo + 1][k],
                coeffs[b][lo + 1][k],
            ])
        }
    };
    let c_a: [[__m256d; 5]; B] = std::array::from_fn(|b| std::array::from_fn(|k| pack_c(b, k, 0)));
    let c_b: [[__m256d; 5]; B] = std::array::from_fn(|b| std::array::from_fn(|k| pack_c(b, k, 2)));

    let pack_s = |b: usize, tap: usize, lo: usize| -> __m256d {
        unsafe {
            std::mem::transmute([
                states[b][lo][0][tap],
                states[b][lo][1][tap],
                states[b][lo + 1][0][tap],
                states[b][lo + 1][1][tap],
            ])
        }
    };
    let mut s0a: [__m256d; B] = std::array::from_fn(|b| pack_s(b, 0, 0));
    let mut s1a: [__m256d; B] = std::array::from_fn(|b| pack_s(b, 1, 0));
    let mut s0b: [__m256d; B] = std::array::from_fn(|b| pack_s(b, 0, 2));
    let mut s1b: [__m256d; B] = std::array::from_fn(|b| pack_s(b, 1, 2));

    let [b0, b1, b2, b3] = &mut io;
    for (((f0, f1), f2), f3) in b0[..n]
        .iter_mut()
        .zip(&mut b1[..n])
        .zip(&mut b2[..n])
        .zip(&mut b3[..n])
    {
        let mut xa = _mm256_cvtps_pd(unsafe {
            std::mem::transmute::<[f32; 4], __m128>([f0[0], f0[1], f1[0], f1[1]])
        });
        let mut xb = _mm256_cvtps_pd(unsafe {
            std::mem::transmute::<[f32; 4], __m128>([f2[0], f2[1], f3[0], f3[1]])
        });
        for b in 0..B {
            let ya = _mm256_fmadd_pd(c_a[b][0], xa, s0a[b]);
            let yb = _mm256_fmadd_pd(c_b[b][0], xb, s0b[b]);
            s0a[b] = _mm256_fmadd_pd(c_a[b][1], xa, _mm256_fnmadd_pd(c_a[b][3], ya, s1a[b]));
            s0b[b] = _mm256_fmadd_pd(c_b[b][1], xb, _mm256_fnmadd_pd(c_b[b][3], yb, s1b[b]));
            s1a[b] = _mm256_fnmadd_pd(c_a[b][4], ya, _mm256_mul_pd(c_a[b][2], xa));
            s1b[b] = _mm256_fnmadd_pd(c_b[b][4], yb, _mm256_mul_pd(c_b[b][2], xb));
            xa = ya;
            xb = yb;
        }
        let oa: [f32; 4] = unsafe { std::mem::transmute(_mm256_cvtpd_ps(xa)) };
        let ob: [f32; 4] = unsafe { std::mem::transmute(_mm256_cvtpd_ps(xb)) };
        *f0 = [oa[0], oa[1]];
        *f1 = [oa[2], oa[3]];
        *f2 = [ob[0], ob[1]];
        *f3 = [ob[2], ob[3]];
    }

    for b in 0..B {
        let a0: [f64; 4] = unsafe { std::mem::transmute(s0a[b]) };
        let a1: [f64; 4] = unsafe { std::mem::transmute(s1a[b]) };
        let b0s: [f64; 4] = unsafe { std::mem::transmute(s0b[b]) };
        let b1s: [f64; 4] = unsafe { std::mem::transmute(s1b[b]) };
        states[b][0] = [
            [flush_f64(a0[0]), flush_f64(a1[0])],
            [flush_f64(a0[1]), flush_f64(a1[1])],
        ];
        states[b][1] = [
            [flush_f64(a0[2]), flush_f64(a1[2])],
            [flush_f64(a0[3]), flush_f64(a1[3])],
        ];
        states[b][2] = [
            [flush_f64(b0s[0]), flush_f64(b1s[0])],
            [flush_f64(b0s[1]), flush_f64(b1s[1])],
        ];
        states[b][3] = [
            [flush_f64(b0s[2]), flush_f64(b1s[2])],
            [flush_f64(b0s[3]), flush_f64(b1s[3])],
        ];
    }
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx512f,avx512vl,avx512dq,avx512bw")]
fn biquad_cascade_4voice_avx512<const B: usize>(
    coeffs: &[[[f64; 5]; 4]],
    states: &mut [[[[f64; 2]; 2]; 4]],
    mut io: [&mut [[f32; 2]]; 4],
) {
    use std::arch::x86_64::*;

    let n = io.iter().map(|b| b.len()).min().unwrap_or(0);
    let c: [[__m512d; 5]; B] = std::array::from_fn(|b| {
        std::array::from_fn(|k| unsafe {
            std::mem::transmute(std::array::from_fn::<f64, 8, _>(|lane| {
                coeffs[b][lane / 2][k]
            }))
        })
    });
    let mut s0: [__m512d; B] = std::array::from_fn(|b| unsafe {
        std::mem::transmute(std::array::from_fn::<f64, 8, _>(|lane| {
            states[b][lane / 2][lane & 1][0]
        }))
    });
    let mut s1: [__m512d; B] = std::array::from_fn(|b| unsafe {
        std::mem::transmute(std::array::from_fn::<f64, 8, _>(|lane| {
            states[b][lane / 2][lane & 1][1]
        }))
    });

    let [b0, b1, b2, b3] = &mut io;
    for (((f0, f1), f2), f3) in b0[..n]
        .iter_mut()
        .zip(&mut b1[..n])
        .zip(&mut b2[..n])
        .zip(&mut b3[..n])
    {
        let mut x = _mm512_cvtps_pd(unsafe {
            std::mem::transmute::<[f32; 8], __m256>([
                f0[0], f0[1], f1[0], f1[1], f2[0], f2[1], f3[0], f3[1],
            ])
        });
        for b in 0..B {
            let y = _mm512_fmadd_pd(c[b][0], x, s0[b]);
            s0[b] = _mm512_fmadd_pd(c[b][1], x, _mm512_fnmadd_pd(c[b][3], y, s1[b]));
            s1[b] = _mm512_fnmadd_pd(c[b][4], y, _mm512_mul_pd(c[b][2], x));
            x = y;
        }
        let o: [f32; 8] = unsafe { std::mem::transmute(_mm512_cvtpd_ps(x)) };
        (*f0, *f1, *f2, *f3) = ([o[0], o[1]], [o[2], o[3]], [o[4], o[5]], [o[6], o[7]]);
    }

    for b in 0..B {
        let a0: [f64; 8] = unsafe { std::mem::transmute(s0[b]) };
        let a1: [f64; 8] = unsafe { std::mem::transmute(s1[b]) };
        for v in 0..4 {
            let base = v * 2;
            states[b][v] = [
                [flush_f64(a0[base]), flush_f64(a1[base])],
                [flush_f64(a0[base + 1]), flush_f64(a1[base + 1])],
            ];
        }
    }
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx512f,avx512vl,avx512dq,avx512bw")]
fn biquad_cascade_8voice_avx512<const B: usize>(
    coeffs: &[[[f64; 5]; 8]],
    states: &mut [[[[f64; 2]; 2]; 8]],
    mut io: [&mut [[f32; 2]]; 8],
) {
    use std::arch::x86_64::*;

    let n = io.iter().map(|b| b.len()).min().unwrap_or(0);
    let pack_c = |b: usize, k: usize, lo: usize| -> __m512d {
        unsafe {
            std::mem::transmute(std::array::from_fn::<f64, 8, _>(|lane| {
                coeffs[b][lo + lane / 2][k]
            }))
        }
    };
    let c_a: [[__m512d; 5]; B] = std::array::from_fn(|b| std::array::from_fn(|k| pack_c(b, k, 0)));
    let c_b: [[__m512d; 5]; B] = std::array::from_fn(|b| std::array::from_fn(|k| pack_c(b, k, 4)));

    let pack_s = |b: usize, tap: usize, lo: usize| -> __m512d {
        unsafe {
            std::mem::transmute(std::array::from_fn::<f64, 8, _>(|lane| {
                states[b][lo + lane / 2][lane & 1][tap]
            }))
        }
    };
    let mut s0a: [__m512d; B] = std::array::from_fn(|b| pack_s(b, 0, 0));
    let mut s1a: [__m512d; B] = std::array::from_fn(|b| pack_s(b, 1, 0));
    let mut s0b: [__m512d; B] = std::array::from_fn(|b| pack_s(b, 0, 4));
    let mut s1b: [__m512d; B] = std::array::from_fn(|b| pack_s(b, 1, 4));

    let [b0, b1, b2, b3, b4, b5, b6, b7] = &mut io;
    for i in 0..n {
        let mut xa = _mm512_cvtps_pd(unsafe {
            std::mem::transmute::<[f32; 8], __m256>([
                b0[i][0], b0[i][1], b1[i][0], b1[i][1], b2[i][0], b2[i][1], b3[i][0], b3[i][1],
            ])
        });
        let mut xb = _mm512_cvtps_pd(unsafe {
            std::mem::transmute::<[f32; 8], __m256>([
                b4[i][0], b4[i][1], b5[i][0], b5[i][1], b6[i][0], b6[i][1], b7[i][0], b7[i][1],
            ])
        });
        for b in 0..B {
            let ya = _mm512_fmadd_pd(c_a[b][0], xa, s0a[b]);
            let yb = _mm512_fmadd_pd(c_b[b][0], xb, s0b[b]);
            s0a[b] = _mm512_fmadd_pd(c_a[b][1], xa, _mm512_fnmadd_pd(c_a[b][3], ya, s1a[b]));
            s0b[b] = _mm512_fmadd_pd(c_b[b][1], xb, _mm512_fnmadd_pd(c_b[b][3], yb, s1b[b]));
            s1a[b] = _mm512_fnmadd_pd(c_a[b][4], ya, _mm512_mul_pd(c_a[b][2], xa));
            s1b[b] = _mm512_fnmadd_pd(c_b[b][4], yb, _mm512_mul_pd(c_b[b][2], xb));
            xa = ya;
            xb = yb;
        }
        let oa: [f32; 8] = unsafe { std::mem::transmute(_mm512_cvtpd_ps(xa)) };
        let ob: [f32; 8] = unsafe { std::mem::transmute(_mm512_cvtpd_ps(xb)) };
        b0[i] = [oa[0], oa[1]];
        b1[i] = [oa[2], oa[3]];
        b2[i] = [oa[4], oa[5]];
        b3[i] = [oa[6], oa[7]];
        b4[i] = [ob[0], ob[1]];
        b5[i] = [ob[2], ob[3]];
        b6[i] = [ob[4], ob[5]];
        b7[i] = [ob[6], ob[7]];
    }

    for b in 0..B {
        let a0: [f64; 8] = unsafe { std::mem::transmute(s0a[b]) };
        let a1: [f64; 8] = unsafe { std::mem::transmute(s1a[b]) };
        let b0s: [f64; 8] = unsafe { std::mem::transmute(s0b[b]) };
        let b1s: [f64; 8] = unsafe { std::mem::transmute(s1b[b]) };
        for v in 0..4 {
            let base = v * 2;
            states[b][v] = [
                [flush_f64(a0[base]), flush_f64(a1[base])],
                [flush_f64(a0[base + 1]), flush_f64(a1[base + 1])],
            ];
            states[b][v + 4] = [
                [flush_f64(b0s[base]), flush_f64(b1s[base])],
                [flush_f64(b0s[base + 1]), flush_f64(b1s[base + 1])],
            ];
        }
    }
}

// ============================================================================
// 2. 7-Voice Choir 8-Lane AVX2+FMA Kernel
// ============================================================================

/// Mutable state passed into [`choir_voices_block`].
pub struct ChoirBlockState<'a> {
    pub ring: &'a mut [[f32; 2]],
    pub len: usize,
    pub at: &'a mut usize,
    pub mix: &'a mut [[f32; 7]; 7],
    pub mix_aim: &'a [[f32; 7]; 7],
    pub mix_left: &'a mut u32,
    pub rest: &'a mut [f32; 7],
    pub swing: &'a mut [f32; 7],
    pub turn: &'a mut [[f32; 7]; 2],
    pub gain: &'a mut f32,
    pub aim_rest: [f32; 7],
    pub aim_swing: [f32; 7],
    pub aim_turn: [[f32; 7]; 2],
    pub aim_gain: f32,
    pub live_settled: bool,
    pub glide: f32,
    pub sign: f32,
    pub input: f32,
    pub start: [f32; 7],
    pub bend: [f32; 7],
    pub wobble: [f32; 7],
    pub alpha: [f32; 7],
    pub step: [[f64; 7]; 2],
    pub cycle: &'a mut [[f64; 7]; 2],
    pub sweep: &'a mut [f32; 7],
    pub read: &'a mut [[f32; 7]; 2],
    pub c: [[f32; 7]; 5],
    pub z: &'a mut [[[f32; 7]; 2]; 2],
    pub bus: &'a mut crate::Biquad,
}

#[inline(always)]
fn pad7(r: [f32; 7]) -> [f32; 8] {
    let [a0, a1, a2, a3, a4, a5, a6] = r;
    [a0, a1, a2, a3, a4, a5, a6, 0.0]
}

#[inline(always)]
fn unpad7(r: [f32; 8]) -> [f32; 7] {
    let [a0, a1, a2, a3, a4, a5, a6, _] = r;
    [a0, a1, a2, a3, a4, a5, a6]
}

/// Processes a stereo block through all 7 choir voices in 8-lane AVX2+FMA.
/// Returns the peak absolute value written into the delay lines.
#[inline]
pub fn choir_voices_block(state: &mut ChoirBlockState<'_>, io: &mut [[f32; 2]]) -> f32 {
    #[cfg(target_arch = "x86_64")]
    if detect_tier() >= 2 {
        // SAFETY: `detect_tier() >= 2` verified avx2 + fma at runtime.
        return unsafe { choir_voices_avx2(state, io) };
    }
    choir_voices_scalar(state, io)
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2,fma")]
#[inline]
fn hsum2_8(a: std::arch::x86_64::__m256, b: std::arch::x86_64::__m256) -> (f32, f32) {
    use std::arch::x86_64::{
        _mm_add_ps, _mm_hadd_ps, _mm256_castps256_ps128, _mm256_extractf128_ps, _mm256_hadd_ps,
    };
    let h = _mm256_hadd_ps(a, b);
    let s = _mm_add_ps(_mm256_castps256_ps128(h), _mm256_extractf128_ps::<1>(h));
    let out: [f32; 4] = unsafe { std::mem::transmute(_mm_hadd_ps(s, s)) };
    (out[0], out[1])
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2,fma")]
fn fast_cos8_avx2(p: std::arch::x86_64::__m256) -> std::arch::x86_64::__m256 {
    use std::arch::x86_64::{
        _CMP_GE_OQ, _CMP_GT_OQ, _CMP_LT_OQ, _mm256_add_ps, _mm256_blendv_ps, _mm256_cmp_ps,
        _mm256_floor_ps, _mm256_fmadd_ps, _mm256_mul_ps, _mm256_set1_ps, _mm256_sub_ps,
    };
    let v_half = _mm256_set1_ps(0.5);
    let v_nhalf = _mm256_set1_ps(-0.5);
    let v_qtr = _mm256_set1_ps(0.25);
    let v_nqtr = _mm256_set1_ps(-0.25);
    let v_one = _mm256_set1_ps(1.0);
    let v_tau = _mm256_set1_ps(std::f32::consts::TAU);
    let p_shift = _mm256_add_ps(p, v_qtr);
    let t = _mm256_sub_ps(p_shift, _mm256_floor_ps(p_shift));
    let ge_half = _mm256_cmp_ps::<_CMP_GE_OQ>(t, v_half);
    let u0 = _mm256_blendv_ps(t, _mm256_sub_ps(t, v_one), ge_half);
    let gt_q = _mm256_cmp_ps::<_CMP_GT_OQ>(u0, v_qtr);
    let lt_nq = _mm256_cmp_ps::<_CMP_LT_OQ>(u0, v_nqtr);
    let u1 = _mm256_blendv_ps(u0, _mm256_sub_ps(v_half, u0), gt_q);
    let u = _mm256_blendv_ps(u1, _mm256_sub_ps(v_nhalf, u0), lt_nq);
    let x = _mm256_mul_ps(u, v_tau);
    let x2 = _mm256_mul_ps(x, x);
    let x4 = _mm256_mul_ps(x2, x2);
    let lo = _mm256_fmadd_ps(_mm256_set1_ps(-1.0 / 6.0), x2, v_one);
    let mid = _mm256_fmadd_ps(
        _mm256_set1_ps(-1.0 / 5_040.0),
        x2,
        _mm256_set1_ps(1.0 / 120.0),
    );
    let hi = _mm256_fmadd_ps(
        _mm256_set1_ps(-1.0 / 39_916_800.0),
        x2,
        _mm256_set1_ps(1.0 / 362_880.0),
    );
    let poly = _mm256_fmadd_ps(x4, _mm256_fmadd_ps(x4, hi, mid), lo);
    _mm256_mul_ps(x, poly)
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2,fma")]
fn choir_voices_avx2(s: &mut ChoirBlockState<'_>, io: &mut [[f32; 2]]) -> f32 {
    if s.live_settled && *s.mix_left == 0 {
        choir_voices_avx2_inner::<true>(s, io)
    } else {
        choir_voices_avx2_inner::<false>(s, io)
    }
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2,fma")]
fn choir_voices_avx2_inner<const STEADY: bool>(
    s: &mut ChoirBlockState<'_>,
    io: &mut [[f32; 2]],
) -> f32 {
    use std::arch::x86_64::{
        __m256, __m256d, _CMP_GE_OQ, _mm_add_ps, _mm_movehl_ps, _mm256_add_pd, _mm256_add_ps,
        _mm256_and_pd, _mm256_andnot_ps, _mm256_castps256_ps128, _mm256_cmp_pd, _mm256_cvtepi32_ps,
        _mm256_cvtpd_ps, _mm256_cvttps_epi32, _mm256_extractf128_ps, _mm256_floor_ps,
        _mm256_fmadd_ps, _mm256_fmsub_ps, _mm256_fnmadd_ps, _mm256_max_ps, _mm256_min_ps,
        _mm256_mul_ps, _mm256_set_m128, _mm256_set1_pd, _mm256_set1_ps, _mm256_setr_ps,
        _mm256_setzero_ps, _mm256_sub_pd, _mm256_sub_ps,
    };
    const FLOOR: f32 = 2.0;
    let len = s.len;
    if len < 4 || s.ring.len() < len * 7 {
        return 0.0;
    }
    let mask = len - 1;
    let longest = (len - 4) as f32;
    let mut at_idx = *s.at;
    let mut mix_left = *s.mix_left;
    let mut gain = *s.gain;
    let glide = s.glide;
    let input_gain = s.input;
    let has_wobble = s.wobble.iter().any(|&w| w != 0.0);

    let pack_cols = |m: &[[f32; 7]; 7]| -> [__m256; 7] {
        std::array::from_fn(|k| {
            let col = [
                m[0][k], m[1][k], m[2][k], m[3][k], m[4][k], m[5][k], m[6][k], 0.0,
            ];
            unsafe { std::mem::transmute::<[f32; 8], __m256>(col) }
        })
    };
    let mut cols = pack_cols(s.mix);
    let cols_aim = pack_cols(s.mix_aim);

    let load = |r: [f32; 7]| -> __m256 { unsafe { std::mem::transmute(pad7(r)) } };
    let mut rest = load(*s.rest);
    let mut swing = load(*s.swing);
    let mut cos_v = load(s.turn[0]);
    let mut sin_v = load(s.turn[1]);
    let aim_rest = load(s.aim_rest);
    let aim_swing = load(s.aim_swing);
    let aim_cos = load(s.aim_turn[0]);
    let aim_sin = load(s.aim_turn[1]);

    let mut read_l = load(s.read[0]);
    let mut read_r = load(s.read[1]);
    let mut sweep = load(*s.sweep);
    let alpha = load(s.alpha);
    let start_v = load(s.start);
    let bend_v = load(s.bend);
    let one_m_bend = _mm256_sub_ps(_mm256_set1_ps(1.0), bend_v);
    let wobble_v = load(s.wobble);

    let b0 = load(s.c[0]);
    let b1 = load(s.c[1]);
    let b2 = load(s.c[2]);
    let a1 = load(s.c[3]);
    let a2 = load(s.c[4]);
    let mut z1_l = load(s.z[0][0]);
    let mut z2_l = load(s.z[0][1]);
    let mut z1_r = load(s.z[1][0]);
    let mut z2_r = load(s.z[1][1]);

    // Vectorized f64x4 LFO phase registers (4 + 3 voices).
    let mut c0_lo: __m256d = unsafe {
        std::mem::transmute([s.cycle[0][0], s.cycle[0][1], s.cycle[0][2], s.cycle[0][3]])
    };
    let mut c0_hi: __m256d =
        unsafe { std::mem::transmute([s.cycle[0][4], s.cycle[0][5], s.cycle[0][6], 0.0]) };
    let s0_lo: __m256d =
        unsafe { std::mem::transmute([s.step[0][0], s.step[0][1], s.step[0][2], s.step[0][3]]) };
    let s0_hi: __m256d =
        unsafe { std::mem::transmute([s.step[0][4], s.step[0][5], s.step[0][6], 0.0]) };
    let mut c1_lo: __m256d = unsafe {
        std::mem::transmute([s.cycle[1][0], s.cycle[1][1], s.cycle[1][2], s.cycle[1][3]])
    };
    let mut c1_hi: __m256d =
        unsafe { std::mem::transmute([s.cycle[1][4], s.cycle[1][5], s.cycle[1][6], 0.0]) };
    let s1_lo: __m256d =
        unsafe { std::mem::transmute([s.step[1][0], s.step[1][1], s.step[1][2], s.step[1][3]]) };
    let s1_hi: __m256d =
        unsafe { std::mem::transmute([s.step[1][4], s.step[1][5], s.step[1][6], 0.0]) };
    let v_one_d = _mm256_set1_pd(1.0);

    let v_sign = _mm256_set1_ps(s.sign);
    let v_glide = _mm256_set1_ps(glide);
    let v_floor = _mm256_set1_ps(FLOOR);
    let v_longest = _mm256_set1_ps(longest);
    let v_one = _mm256_set1_ps(1.0);
    let v_two = _mm256_set1_ps(2.0);
    let v_half = _mm256_set1_ps(0.5);
    let v_nhalf = _mm256_set1_ps(-0.5);
    let v_p15 = _mm256_set1_ps(1.5);
    let v_n15 = _mm256_set1_ps(-1.5);
    let v_p25 = _mm256_set1_ps(2.5);
    let sign_bit = _mm256_set1_ps(-0.0);
    let lane7_mask: __m256 =
        unsafe { std::mem::transmute([1.0f32, 1.0, 1.0, 1.0, 1.0, 1.0, 1.0, 0.0]) };
    let mut written_v = _mm256_setzero_ps();

    for frame in io.iter_mut() {
        // 1. 7x7 circulant matrix-vector multiply (unrolled column SAXPY).
        let rl: [f32; 8] = unsafe { std::mem::transmute(read_l) };
        let rr: [f32; 8] = unsafe { std::mem::transmute(read_r) };
        let mut into_l = _mm256_mul_ps(_mm256_set1_ps(frame[0] * input_gain), lane7_mask);
        let mut into_r = _mm256_mul_ps(_mm256_set1_ps(frame[1] * input_gain), lane7_mask);
        for k in 0..7 {
            let col = cols[k];
            into_l = _mm256_fmadd_ps(col, _mm256_set1_ps(rl[k]), into_l);
            into_r = _mm256_fmadd_ps(col, _mm256_set1_ps(rr[k]), into_r);
        }

        // 2. Taps + stereo rotation onto bus (hoist bus biquad out of loop when STEADY!).
        let tap_l = _mm256_fmadd_ps(v_sign, read_l, into_l);
        let tap_r = _mm256_fmadd_ps(v_sign, read_r, into_r);
        let (bl, br) = hsum2_8(
            _mm256_fmsub_ps(cos_v, tap_l, _mm256_mul_ps(sin_v, tap_r)),
            _mm256_fmadd_ps(sin_v, tap_l, _mm256_mul_ps(cos_v, tap_r)),
        );
        if STEADY {
            *frame = [bl, br];
        } else {
            let (bus_l, bus_r) = s.bus.tick_f64(f64::from(bl), f64::from(br));
            *frame = [(bus_l as f32) * gain, (bus_r as f32) * gain];
        }

        // 3. 7-voice TDF-II line biquads (L and R in parallel 8-lane FMA).
        let y_l = _mm256_fmadd_ps(b0, into_l, z1_l);
        z1_l = _mm256_fmadd_ps(b1, into_l, _mm256_fnmadd_ps(a1, y_l, z2_l));
        z2_l = _mm256_fnmadd_ps(a2, y_l, _mm256_mul_ps(b2, into_l));

        let y_r = _mm256_fmadd_ps(b0, into_r, z1_r);
        z1_r = _mm256_fmadd_ps(b1, into_r, _mm256_fnmadd_ps(a1, y_r, z2_r));
        z2_r = _mm256_fnmadd_ps(a2, y_r, _mm256_mul_ps(b2, into_r));

        written_v = _mm256_max_ps(
            written_v,
            _mm256_max_ps(
                _mm256_andnot_ps(sign_bit, y_l),
                _mm256_andnot_ps(sign_bit, y_r),
            ),
        );

        // 4. Write 7 filtered frames into ring lines.
        let yl: [f32; 8] = unsafe { std::mem::transmute(y_l) };
        let yr: [f32; 8] = unsafe { std::mem::transmute(y_r) };
        for (v, line) in s.ring.chunks_exact_mut(len).take(7).enumerate() {
            if let Some(slot) = line.get_mut(at_idx) {
                *slot = [yl[v], yr[v]];
            }
        }
        at_idx = (at_idx + 1) & mask;

        // 5. Vectorized LFO shape + one-pole sweep rounding.
        let p1_raw = _mm256_add_ps(
            _mm256_set_m128(_mm256_cvtpd_ps(c0_hi), _mm256_cvtpd_ps(c0_lo)),
            start_v,
        );
        let p1 = _mm256_sub_ps(p1_raw, _mm256_floor_ps(p1_raw));
        let tri = _mm256_sub_ps(
            v_one,
            _mm256_andnot_ps(sign_bit, _mm256_fnmadd_ps(v_two, p1, v_one)),
        );
        let mut shp = _mm256_fmadd_ps(
            bend_v,
            _mm256_mul_ps(tri, tri),
            _mm256_mul_ps(one_m_bend, tri),
        );
        if has_wobble {
            let p2 = _mm256_set_m128(_mm256_cvtpd_ps(c1_hi), _mm256_cvtpd_ps(c1_lo));
            let cos_w = _mm256_fnmadd_ps(v_half, fast_cos8_avx2(p2), v_one);
            shp = _mm256_fmadd_ps(cos_w, wobble_v, shp);
        }
        sweep = _mm256_fmadd_ps(_mm256_sub_ps(sweep, shp), alpha, shp);

        // 6. Glide targets (compiled out completely when STEADY).
        if !STEADY {
            if !s.live_settled {
                rest = _mm256_fmadd_ps(_mm256_sub_ps(aim_rest, rest), v_glide, rest);
                swing = _mm256_fmadd_ps(_mm256_sub_ps(aim_swing, swing), v_glide, swing);
                cos_v = _mm256_fmadd_ps(_mm256_sub_ps(aim_cos, cos_v), v_glide, cos_v);
                sin_v = _mm256_fmadd_ps(_mm256_sub_ps(aim_sin, sin_v), v_glide, sin_v);
                gain += (s.aim_gain - gain) * glide;
            }
            if mix_left > 0 {
                mix_left -= 1;
                if mix_left == 0 {
                    cols = cols_aim;
                } else {
                    for (c, &a) in cols.iter_mut().zip(&cols_aim) {
                        *c = _mm256_fmadd_ps(_mm256_sub_ps(a, *c), v_glide, *c);
                    }
                }
            }
        }

        // 7. 7-voice Catmull-Rom delay read: compute all 7 weights in 1 AVX2 block,
        //    then do 1 contiguous 32-byte load + 1 mul + 2 adds per voice (no stack transpose!).
        let d = _mm256_min_ps(
            _mm256_max_ps(_mm256_fmadd_ps(swing, sweep, rest), v_floor),
            v_longest,
        );
        let whole_i = _mm256_cvttps_epi32(d);
        let t = _mm256_sub_ps(d, _mm256_cvtepi32_ps(whole_i));
        let whole: [i32; 8] = unsafe { std::mem::transmute(whole_i) };

        let t2 = _mm256_mul_ps(t, t);
        let t3 = _mm256_mul_ps(t2, t);
        let w0_a: [f32; 8] = unsafe {
            std::mem::transmute(_mm256_fnmadd_ps(
                v_half,
                t,
                _mm256_fmadd_ps(v_nhalf, t3, t2),
            ))
        };
        let w1_a: [f32; 8] = unsafe {
            std::mem::transmute(_mm256_fmadd_ps(
                v_p15,
                t3,
                _mm256_fnmadd_ps(v_p25, t2, v_one),
            ))
        };
        let w2_a: [f32; 8] = unsafe {
            std::mem::transmute(_mm256_fmadd_ps(
                v_half,
                t,
                _mm256_fmadd_ps(v_n15, t3, _mm256_add_ps(t2, t2)),
            ))
        };
        let w3_a: [f32; 8] =
            unsafe { std::mem::transmute(_mm256_fmsub_ps(v_half, t3, _mm256_mul_ps(v_half, t2))) };

        let mut rl_out = [0.0f32; 8];
        let mut rr_out = [0.0f32; 8];
        for (v, line) in s.ring.chunks_exact(len).take(7).enumerate() {
            let w = whole[v] as usize;
            let base = (at_idx + len - w) & mask;
            let taps: __m256 = if let Some(win) =
                base.checked_sub(2).and_then(|lo| line.get(lo..lo + 4))
                && let &[f3, f2, f1, f0] = win
            {
                // Contiguous 32-byte load: [y2_L, y2_R, y1_L, y1_R, y0_L, y0_R, ym1_L, ym1_R]
                unsafe {
                    std::mem::transmute([f3[0], f3[1], f2[0], f2[1], f1[0], f1[1], f0[0], f0[1]])
                }
            } else {
                let f0 = line.get((base + 1) & mask).copied().unwrap_or([0.0; 2]);
                let f1 = line.get(base).copied().unwrap_or([0.0; 2]);
                let f2 = line
                    .get((base + len - 1) & mask)
                    .copied()
                    .unwrap_or([0.0; 2]);
                let f3 = line
                    .get((base + len - 2) & mask)
                    .copied()
                    .unwrap_or([0.0; 2]);
                unsafe {
                    std::mem::transmute([f3[0], f3[1], f2[0], f2[1], f1[0], f1[1], f0[0], f0[1]])
                }
            };
            let wv = _mm256_setr_ps(
                w3_a[v], w3_a[v], w2_a[v], w2_a[v], w1_a[v], w1_a[v], w0_a[v], w0_a[v],
            );
            let prod = _mm256_mul_ps(taps, wv);
            let sum2 = _mm_add_ps(
                _mm256_castps256_ps128(prod),
                _mm256_extractf128_ps::<1>(prod),
            );
            let sum1 = _mm_add_ps(sum2, _mm_movehl_ps(sum2, sum2));
            let pair: [f32; 4] = unsafe { std::mem::transmute(sum1) };
            rl_out[v] = pair[0];
            rr_out[v] = pair[1];
        }
        read_l = unsafe { std::mem::transmute(rl_out) };
        read_r = unsafe { std::mem::transmute(rr_out) };

        // 8. Advance LFO cycles in vectorized f64x4.
        let n0_lo = _mm256_add_pd(c0_lo, s0_lo);
        let n0_hi = _mm256_add_pd(c0_hi, s0_hi);
        c0_lo = _mm256_sub_pd(
            n0_lo,
            _mm256_and_pd(_mm256_cmp_pd::<_CMP_GE_OQ>(n0_lo, v_one_d), v_one_d),
        );
        c0_hi = _mm256_sub_pd(
            n0_hi,
            _mm256_and_pd(_mm256_cmp_pd::<_CMP_GE_OQ>(n0_hi, v_one_d), v_one_d),
        );
        if has_wobble {
            let n1_lo = _mm256_add_pd(c1_lo, s1_lo);
            let n1_hi = _mm256_add_pd(c1_hi, s1_hi);
            c1_lo = _mm256_sub_pd(
                n1_lo,
                _mm256_and_pd(_mm256_cmp_pd::<_CMP_GE_OQ>(n1_lo, v_one_d), v_one_d),
            );
            c1_hi = _mm256_sub_pd(
                n1_hi,
                _mm256_and_pd(_mm256_cmp_pd::<_CMP_GE_OQ>(n1_hi, v_one_d), v_one_d),
            );
        }
    }

    if STEADY {
        s.bus.process_simd(io);
        if gain != 1.0 {
            let vg = _mm256_set1_ps(gain);
            let (chunks, rem) = io.as_flattened_mut().as_chunks_mut::<8>();
            for c in chunks {
                let v: __m256 = unsafe { std::mem::transmute(*c) };
                *c = unsafe { std::mem::transmute::<__m256, [f32; 8]>(_mm256_mul_ps(v, vg)) };
            }
            for x in rem {
                *x *= gain;
            }
        }
    } else {
        s.bus.settle();
    }

    // Write back state and flush subnormals once per block.
    *s.at = at_idx;
    *s.mix_left = mix_left;
    *s.gain = gain;
    *s.rest = unpad7(unsafe { std::mem::transmute(rest) });
    *s.swing = unpad7(unsafe { std::mem::transmute(swing) });
    s.turn[0] = unpad7(unsafe { std::mem::transmute(cos_v) });
    s.turn[1] = unpad7(unsafe { std::mem::transmute(sin_v) });
    *s.sweep = unpad7(unsafe { std::mem::transmute(sweep) });
    s.read[0] = unpad7(unsafe { std::mem::transmute(read_l) });
    s.read[1] = unpad7(unsafe { std::mem::transmute(read_r) });
    s.z[0][0] = unpad7(unsafe { std::mem::transmute(z1_l) }).map(flush_f32);
    s.z[0][1] = unpad7(unsafe { std::mem::transmute(z2_l) }).map(flush_f32);
    s.z[1][0] = unpad7(unsafe { std::mem::transmute(z1_r) }).map(flush_f32);
    s.z[1][1] = unpad7(unsafe { std::mem::transmute(z2_r) }).map(flush_f32);
    let c0l: [f64; 4] = unsafe { std::mem::transmute(c0_lo) };
    let c0h: [f64; 4] = unsafe { std::mem::transmute(c0_hi) };
    s.cycle[0] = [c0l[0], c0l[1], c0l[2], c0l[3], c0h[0], c0h[1], c0h[2]];
    let c1l: [f64; 4] = unsafe { std::mem::transmute(c1_lo) };
    let c1h: [f64; 4] = unsafe { std::mem::transmute(c1_hi) };
    s.cycle[1] = [c1l[0], c1l[1], c1l[2], c1l[3], c1h[0], c1h[1], c1h[2]];
    if !STEADY {
        for (k, &col) in cols.iter().enumerate() {
            let arr: [f32; 8] = unsafe { std::mem::transmute(col) };
            for (i, row) in s.mix.iter_mut().enumerate() {
                if let (Some(dst), Some(&val)) = (row.get_mut(k), arr.get(i)) {
                    *dst = val;
                }
            }
        }
    }
    let w_arr: [f32; 8] = unsafe { std::mem::transmute(written_v) };
    w_arr.iter().take(7).copied().fold(0.0f32, f32::max)
}

#[inline(always)]
fn choir_voices_scalar(s: &mut ChoirBlockState<'_>, io: &mut [[f32; 2]]) -> f32 {
    const FLOOR: f32 = 2.0;
    let len = s.len;
    if len < 4 || s.ring.len() < len * 7 {
        return 0.0;
    }
    let mask = len - 1;
    let longest = (len - 4) as f32;
    let mut written = 0.0f32;
    let glide = s.glide;
    let toward = |now: &mut [f32; 7], aim: &[f32; 7]| {
        for (n, &a) in now.iter_mut().zip(aim) {
            *n += (a - *n) * glide;
        }
    };
    let dot = |a: &[f32; 7], b: &[f32; 7]| a.iter().zip(b).map(|(x, y)| x * y).sum::<f32>();

    for frame in io.iter_mut() {
        let mut into = [[0.0f32; 7]; 2];
        let mut taps = [[0.0f32; 7]; 2];
        for (((into_c, taps_c), read_c), x) in
            into.iter_mut().zip(&mut taps).zip(&*s.read).zip(*frame)
        {
            for (dst, m) in into_c.iter_mut().zip(&*s.mix) {
                *dst = dot(m, read_c) + s.input * x;
            }
            for ((tap, &r), &i) in taps_c.iter_mut().zip(read_c).zip(&*into_c) {
                *tap = s.sign * r + i;
            }
        }
        let [l, r] = &taps;
        let [cos, sin] = &*s.turn;
        let bl = dot(cos, l) - dot(sin, r);
        let br = dot(sin, l) + dot(cos, r);
        let (bus_l, bus_r) = s.bus.tick_f64(f64::from(bl), f64::from(br));
        *frame = [(bus_l as f32) * *s.gain, (bus_r as f32) * *s.gain];

        let [b0, b1, b2, a1, a2] = &s.c;
        let mut filtered = [[0.0f32; 7]; 2];
        for ((x, [z1, z2]), out) in into.iter().zip(s.z.iter_mut()).zip(&mut filtered) {
            for ((((((&b0, &b1), &b2), &a1), &a2), ((&x, z1), z2)), y_slot) in b0
                .iter()
                .zip(b1)
                .zip(b2)
                .zip(a1)
                .zip(a2)
                .zip(x.iter().zip(z1.iter_mut()).zip(z2.iter_mut()))
                .zip(out.iter_mut())
            {
                let y = b0 * x + *z1;
                *z1 = flush_f32(b1 * x - a1 * y + *z2);
                *z2 = flush_f32(b2 * x - a2 * y);
                written = written.max(y.abs());
                *y_slot = y;
            }
        }
        let at_idx = *s.at;
        for ((&yl, &yr), line) in filtered[0]
            .iter()
            .zip(&filtered[1])
            .zip(s.ring.chunks_exact_mut(len))
        {
            if let Some(slot) = line.get_mut(at_idx) {
                *slot = [yl, yr];
            }
        }
        *s.at = (at_idx + 1) & mask;

        for (v, ((sw, &al), (&st, (&bn, &wb)))) in s
            .sweep
            .iter_mut()
            .zip(&s.alpha)
            .zip(s.start.iter().zip(s.bend.iter().zip(&s.wobble)))
            .enumerate()
        {
            let p1 = fract_f64(s.cycle[0].get(v).copied().unwrap_or(0.0) + f64::from(st));
            let u = 1.0 - (1.0 - 2.0 * p1).abs() as f32;
            let cos_w = if wb == 0.0 {
                0.0
            } else {
                let p2 = s.cycle[1].get(v).copied().unwrap_or(0.0);
                (1.0 - 0.5 * poly_sine_f64(p2 + 0.25) as f32) * wb
            };
            let shp = (1.0 - bn) * u + bn * u * u + cos_w;
            *sw = shp + (*sw - shp) * al;
        }
        if !s.live_settled {
            toward(s.rest, &s.aim_rest);
            toward(s.swing, &s.aim_swing);
            toward(&mut s.turn[0], &s.aim_turn[0]);
            toward(&mut s.turn[1], &s.aim_turn[1]);
            *s.gain += (s.aim_gain - *s.gain) * glide;
        }
        if *s.mix_left > 0 {
            *s.mix_left -= 1;
            if *s.mix_left == 0 {
                *s.mix = *s.mix_aim;
            } else {
                for (n, a) in s.mix.iter_mut().zip(s.mix_aim) {
                    toward(n, a);
                }
            }
        }
        let at_after = *s.at;
        let [read_l, read_r] = &mut *s.read;
        for ((((&rest, &swg), &swp), (rl, rr)), line) in s
            .rest
            .iter()
            .zip(&*s.swing)
            .zip(&*s.sweep)
            .zip(read_l.iter_mut().zip(read_r.iter_mut()))
            .zip(s.ring.chunks_exact(len))
        {
            let d = (rest + swg * swp).max(FLOOR).min(longest);
            let w = d as usize;
            let t = d - w as f32;
            let back = |b: usize| {
                line.get((at_after + len - b) & mask)
                    .copied()
                    .unwrap_or([0.0; 2])
            };
            let ([m0, m1], [a0, a1], [b0, b1], [c0, c1]) =
                (back(w - 1), back(w), back(w + 1), back(w + 2));
            let cubic = |ym1: f32, y0: f32, y1: f32, y2: f32| {
                let a = -0.5 * ym1 + 1.5 * y0 - 1.5 * y1 + 0.5 * y2;
                let b = ym1 - 2.5 * y0 + 2.0 * y1 - 0.5 * y2;
                let k = -0.5 * ym1 + 0.5 * y1;
                ((a * t + b) * t + k) * t + y0
            };
            *rl = cubic(m0, a0, b0, c0);
            *rr = cubic(m1, a1, b1, c1);
        }
        for (cycle, step) in s.cycle.iter_mut().zip(&s.step) {
            for (c, &st) in cycle.iter_mut().zip(step) {
                let next = *c + st;
                *c = if next >= 1.0 { fract_f64(next) } else { next };
            }
        }
    }
    s.bus.settle();
    written
}

// ============================================================================
// 3. Stereo f64x2 Notch Phaser Cascade (2x Halfband + AVX2+FMA)
// ============================================================================

/// Per-channel control-rate coefficients for [`notches_process_block`].
#[derive(Clone, Copy, Debug, Default)]
pub struct NotchesCoeffs {
    pub g: f64,
    pub h: f64,
    pub k: f64,
    pub pass: f64,
    pub gb: f64,
    pub kb: f64,
    pub hb: f64,
    pub share: f64,
    pub loop_gain: f64,
    pub inv_loop_den: f64,
}

/// Block-constant parameters for [`notches_process_block`].
#[derive(Clone, Copy, Debug)]
pub struct NotchesParams {
    pub fb: f64,
    pub mix: f64,
    pub level: f64,
    pub sign: f64,
    pub low_cut: f64,
    pub lfo_inc: f64,
    pub control: u32,
}

/// Processes stereo `io` through an `S`-stage stereo allpass notch cascade
/// (optionally inside 2× [`crate::Halfband`] oversampling) using AVX2+FMA `f64x2`.
#[inline]
#[allow(clippy::too_many_arguments)]
pub fn notches_process_block<const S: usize>(
    io: &mut [[f32; 2]],
    halfband: Option<&mut crate::Halfband>,
    stages: &mut [[[f64; 2]; 2]; S],
    band: &mut [[f64; 2]; 2],
    low: &mut [f64; 2],
    cycle: &mut f64,
    until: &mut u32,
    held: &mut [NotchesCoeffs; 2],
    p: NotchesParams,
    compute_held: impl FnMut(f64) -> [NotchesCoeffs; 2],
) -> f32 {
    #[cfg(target_arch = "x86_64")]
    if detect_tier() >= 2 {
        // SAFETY: `detect_tier() >= 2` verified avx2 + fma at runtime.
        return unsafe {
            notches_process_avx2::<S>(
                io,
                halfband,
                stages,
                band,
                low,
                cycle,
                until,
                held,
                p,
                compute_held,
            )
        };
    }
    notches_process_scalar::<S>(
        io,
        halfband,
        stages,
        band,
        low,
        cycle,
        until,
        held,
        p,
        compute_held,
    )
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2,fma")]
#[allow(clippy::too_many_arguments)]
fn notches_process_avx2<const S: usize>(
    io: &mut [[f32; 2]],
    halfband: Option<&mut crate::Halfband>,
    stages: &mut [[[f64; 2]; 2]; S],
    band: &mut [[f64; 2]; 2],
    low: &mut [f64; 2],
    cycle: &mut f64,
    until: &mut u32,
    held: &mut [NotchesCoeffs; 2],
    p: NotchesParams,
    mut compute_held: impl FnMut(f64) -> [NotchesCoeffs; 2],
) -> f32 {
    use std::arch::x86_64::{
        __m128, __m128d, _mm_add_pd, _mm_add_ps, _mm_cvtpd_ps, _mm_cvtps_pd, _mm_fmadd_ps,
        _mm_fmsub_ps, _mm_fnmadd_ps, _mm_mul_pd, _mm_mul_ps, _mm_set1_pd, _mm_set1_ps,
        _mm_setzero_ps, _mm_sub_pd, _mm_sub_ps,
    };

    let pack32 =
        |l: f32, r: f32| -> __m128 { unsafe { std::mem::transmute([l, r, 0.0f32, 0.0f32]) } };
    let pack64 = |l: f64, r: f64| -> __m128d { unsafe { std::mem::transmute([l, r]) } };
    let mut st: [(__m128, __m128); S] = std::array::from_fn(|i| {
        let row = stages.get(i).copied().unwrap_or([[0.0; 2]; 2]);
        (
            pack32(row[0][0] as f32, row[1][0] as f32),
            pack32(row[0][1] as f32, row[1][1] as f32),
        )
    });
    let mut b1 = pack32(band[0][0] as f32, band[1][0] as f32);
    let mut b2 = pack32(band[0][1] as f32, band[1][1] as f32);
    let mut lp = pack64(low[0], low[1]);

    let v_fb = _mm_set1_ps(p.fb as f32);
    let v_mix = _mm_set1_ps(p.mix as f32);
    let v_level = _mm_set1_ps(p.level as f32);
    let v_sign = _mm_set1_ps(p.sign as f32);
    let v_low_cut = _mm_set1_pd(p.low_cut);
    let v_half = _mm_set1_ps(0.5);
    let v_two = _mm_set1_ps(2.0);
    let zero = _mm_setzero_ps();

    let mut cyc = *cycle;
    let mut rem = *until;
    let mut cur = *held;
    let mut written = 0.0f32;

    let unpack_c = |h: [NotchesCoeffs; 2]| {
        let [c0, c1] = h;
        let g = pack32(c0.g as f32, c1.g as f32);
        let gb = pack32(c0.gb as f32, c1.gb as f32);
        (
            g,
            _mm_mul_ps(v_two, g),
            pack32(c0.h as f32, c1.h as f32),
            pack32((c0.k * c0.g * c0.h) as f32, (c1.k * c1.g * c1.h) as f32),
            pack32(c0.pass as f32, c1.pass as f32),
            gb,
            _mm_mul_ps(v_two, gb),
            pack32((c0.kb * c0.share) as f32, (c1.kb * c1.share) as f32),
            pack32(c0.hb as f32, c1.hb as f32),
            pack32(c0.loop_gain as f32, c1.loop_gain as f32),
            pack32(c0.inv_loop_den as f32, c1.inv_loop_den as f32),
        )
    };
    let mut cv = unpack_c(cur);

    let mut run_tick = |frame: [f32; 2]| -> [f32; 2] {
        if rem == 0 {
            cur = compute_held(cyc);
            cv = unpack_c(cur);
            rem = p.control;
        }
        rem -= 1;
        let (vg, v2g, vh, vkgh, vpass, vgb, v2gb, vkb_share, vhb, vlg, vinv_den) = cv;
        let x = pack32(frame[0], frame[1]);

        // Pass 1: independent `term_i = h*(s0_i - g*s1_i)` and offset `B` in f32x2.
        let mut terms = [zero; S];
        let mut off = zero;
        for (&(s0, s1), slot) in st.iter().zip(terms.iter_mut()) {
            let term = _mm_mul_ps(vh, _mm_fnmadd_ps(vg, s1, s0));
            *slot = term;
            off = _mm_fmsub_ps(off, vpass, term);
        }

        // Loop solve in f32x2.
        let band_out = _mm_mul_ps(_mm_fnmadd_ps(vgb, b2, b1), vhb);
        let loop_sig = _mm_fmadd_ps(vlg, off, band_out);
        let u = _mm_mul_ps(_mm_fmadd_ps(v_fb, loop_sig, x), vinv_den);

        // Pass 2: 1-FMA critical path `t = t*pass - term_i`.
        let mut t = u;
        for ((s0, s1), &term) in st.iter_mut().zip(&terms) {
            let v = _mm_fmadd_ps(t, vkgh, term);
            t = _mm_fmsub_ps(t, vpass, term);
            *s0 = _mm_fmsub_ps(v_two, v, *s0);
            *s1 = _mm_fmadd_ps(v2g, v, *s1);
        }

        // Loop band-pass update.
        let tail = _mm_mul_ps(v_sign, t);
        let vb = _mm_mul_ps(
            _mm_fmadd_ps(_mm_fmsub_ps(tail, vkb_share, b2), vgb, b1),
            vhb,
        );
        b1 = _mm_fmsub_ps(v_two, vb, b1);
        b2 = _mm_fmadd_ps(v2gb, vb, b2);

        // Wet/dry mix + level, then 5 Hz HPF in f64x2 for DC stability.
        let wet = _mm_mul_ps(v_half, _mm_add_ps(u, tail));
        let sum32 = _mm_mul_ps(_mm_fmadd_ps(_mm_sub_ps(wet, x), v_mix, x), v_level);
        let sum64 = _mm_cvtps_pd(sum32);
        let d = _mm_mul_pd(_mm_sub_pd(sum64, lp), v_low_cut);
        let lp_mid = _mm_add_pd(d, lp);
        lp = _mm_add_pd(d, lp_mid);
        let out32: [f32; 4] =
            unsafe { std::mem::transmute(_mm_cvtpd_ps(_mm_sub_pd(sum64, lp_mid))) };

        let u_arr: [f32; 4] = unsafe { std::mem::transmute(u) };
        written = written.max(u_arr[0].abs()).max(u_arr[1].abs());

        let next = cyc + p.lfo_inc;
        cyc = if next > 0.0 && next < 1.0 {
            next
        } else {
            next - next.floor()
        };
        [out32[0], out32[1]]
    };

    match halfband {
        Some(h) => h.process(io, run_tick),
        None => io.iter_mut().for_each(|f| *f = run_tick(*f)),
    }

    for (dst, (s0, s1)) in stages.iter_mut().zip(st) {
        let (a0, a1): ([f32; 4], [f32; 4]) =
            unsafe { (std::mem::transmute(s0), std::mem::transmute(s1)) };
        *dst = [
            [flush_f64(f64::from(a0[0])), flush_f64(f64::from(a1[0]))],
            [flush_f64(f64::from(a0[1])), flush_f64(f64::from(a1[1]))],
        ];
    }
    let (ab1, ab2): ([f32; 4], [f32; 4]) =
        unsafe { (std::mem::transmute(b1), std::mem::transmute(b2)) };
    *band = [
        [flush_f64(f64::from(ab1[0])), flush_f64(f64::from(ab2[0]))],
        [flush_f64(f64::from(ab1[1])), flush_f64(f64::from(ab2[1]))],
    ];
    let alp: [f64; 2] = unsafe { std::mem::transmute(lp) };
    *low = [flush_f64(alp[0]), flush_f64(alp[1])];
    *cycle = cyc;
    *until = rem;
    *held = cur;
    written
}

#[inline(always)]
#[allow(clippy::too_many_arguments)]
fn notches_process_scalar<const S: usize>(
    io: &mut [[f32; 2]],
    halfband: Option<&mut crate::Halfband>,
    stages: &mut [[[f64; 2]; 2]; S],
    band: &mut [[f64; 2]; 2],
    low: &mut [f64; 2],
    cycle: &mut f64,
    until: &mut u32,
    held: &mut [NotchesCoeffs; 2],
    p: NotchesParams,
    mut compute_held: impl FnMut(f64) -> [NotchesCoeffs; 2],
) -> f32 {
    let mut written = 0.0f32;
    let mut run_tick = |frame: [f32; 2]| -> [f32; 2] {
        if *until == 0 {
            *held = compute_held(*cycle);
            *until = p.control;
        }
        *until -= 1;
        let [c0, c1] = *held;
        let [x0, x1] = [f64::from(frame[0]), f64::from(frame[1])];
        let (mut off0, mut off1) = (0.0f64, 0.0f64);
        for stage in stages.iter() {
            off0 = off0 * c0.pass - c0.h * (stage[0][0] - c0.g * stage[0][1]);
            off1 = off1 * c1.pass - c1.h * (stage[1][0] - c1.g * stage[1][1]);
        }
        let [b0_1, b0_2] = band[0];
        let [b1_1, b1_2] = band[1];
        let u0 =
            (x0 + p.fb * ((b0_1 - c0.gb * b0_2) * c0.hb + c0.loop_gain * off0)) * c0.inv_loop_den;
        let u1 =
            (x1 + p.fb * ((b1_1 - c1.gb * b1_2) * c1.hb + c1.loop_gain * off1)) * c1.inv_loop_den;
        let (mut t0, mut t1) = (u0, u1);
        for stage in stages.iter_mut() {
            let v0 = ((t0 * c0.k - stage[0][1]) * c0.g + stage[0][0]) * c0.h;
            t0 -= v0;
            stage[0][0] = 2.0 * v0 - stage[0][0];
            stage[0][1] += 2.0 * c0.g * v0;

            let v1 = ((t1 * c1.k - stage[1][1]) * c1.g + stage[1][0]) * c1.h;
            t1 -= v1;
            stage[1][0] = 2.0 * v1 - stage[1][0];
            stage[1][1] += 2.0 * c1.g * v1;
        }
        let tail0 = p.sign * t0;
        let tail1 = p.sign * t1;
        let vb0 = ((c0.share * tail0 * c0.kb - b0_2) * c0.gb + b0_1) * c0.hb;
        let vb1 = ((c1.share * tail1 * c1.kb - b1_2) * c1.gb + b1_1) * c1.hb;
        band[0] = [2.0 * vb0 - b0_1, b0_2 + 2.0 * c0.gb * vb0];
        band[1] = [2.0 * vb1 - b1_1, b1_2 + 2.0 * c1.gb * vb1];

        let wet0 = 0.5 * (u0 + tail0);
        let wet1 = 0.5 * (u1 + tail1);
        let sum0 = (x0 + (wet0 - x0) * p.mix) * p.level;
        let sum1 = (x1 + (wet1 - x1) * p.mix) * p.level;
        let d0 = (sum0 - low[0]) * p.low_cut;
        let d1 = (sum1 - low[1]) * p.low_cut;
        let lp0 = d0 + low[0];
        let lp1 = d1 + low[1];
        low[0] = d0 + lp0;
        low[1] = d1 + lp1;
        written = written.max(u0.abs() as f32).max(u1.abs() as f32);
        let next = *cycle + p.lfo_inc;
        *cycle = if next > 0.0 && next < 1.0 {
            next
        } else {
            next - next.floor()
        };
        [(sum0 - lp0) as f32, (sum1 - lp1) as f32]
    };
    match halfband {
        Some(h) => h.process(io, run_tick),
        None => io.iter_mut().for_each(|f| *f = run_tick(*f)),
    }
    for s in stages.as_flattened_mut().as_flattened_mut() {
        *s = flush_f64(*s);
    }
    for s in band.as_flattened_mut() {
        *s = flush_f64(*s);
    }
    written
}

// ============================================================================
// 4. 4-Voice Stereo CombBank 8-Lane AVX2+FMA Kernel (4 stereo = 8 floats = 1 YMM)
// ============================================================================

/// Parameters and mutable state for steady-state (`left == 0`, `scan == 0.0`)
/// 4-voice stereo [`comb_bank_4voice_block`].
pub struct CombBankBlockState<'a> {
    pub ring0: &'a mut [[f32; 2]],
    pub ring1: &'a mut [[f32; 2]],
    pub ring2: &'a mut [[f32; 2]],
    pub ring3: &'a mut [[f32; 2]],
    pub ring_len: usize,
    pub at: &'a mut usize,
    /// Per-voice feedback `[v0, v1, v2, v3]`.
    pub feedback: &'a mut [[f32; 2]; 4],
    /// Per-voice 4-tap smoother history `[v0, v1, v2, v3][0..4]`.
    pub smoother: &'a mut [[[f32; 2]; 4]; 4],
    /// Input SVF shelf state `[[s1l, s1r], [s2l, s2r]]`.
    pub shelf: &'a mut [[f32; 2]; 2],
    /// Clock state `(phase, lfo)`.
    pub phase: &'a mut f64,
    pub lfo: &'a mut f32,
    pub lfo_pole: f32,
    pub step: f64,
    pub shelf_c: [f32; 4],
    pub input_gain: f32,
    pub fir: [f32; 3],
    pub base_m1: [f32; 4],
    pub swing_scale: [f32; 4],
    pub still_m1: [f32; 4],
    pub fb_cos: [f32; 4],
    pub fb_sin: [f32; 4],
    pub level: [f32; 4],
    pub pan_a: [f32; 2],
    pub pan_b: [f32; 2],
    pub polarity: f32,
    pub thru_zero: f32,
    pub fixed_gain: f32,
    pub dry: f32,
}

/// Processes stereo `io` through all 4 stereo comb voices in a single 8-lane
/// `__m256` register pack using AVX2+FMA. Returns peak absolute written value.
#[inline]
pub fn comb_bank_4voice_block<const HAS_MIRROR: bool, const HAS_TZ: bool>(
    s: &mut CombBankBlockState<'_>,
    io: &mut [[f32; 2]],
) -> f32 {
    #[cfg(target_arch = "x86_64")]
    if detect_tier() >= 2 {
        // SAFETY: `detect_tier() >= 2` verified avx2 + fma at runtime.
        return unsafe { comb_bank_4voice_avx2::<HAS_MIRROR, HAS_TZ>(s, io) };
    }
    comb_bank_4voice_scalar::<HAS_MIRROR, HAS_TZ>(s, io)
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2,fma")]
fn comb_catmull4_avx2(
    r0: &[[f32; 2]],
    r1: &[[f32; 2]],
    r2: &[[f32; 2]],
    r3: &[[f32; 2]],
    at: usize,
    mask: usize,
    back: std::arch::x86_64::__m256,
    v_one: std::arch::x86_64::__m256,
    v_max_back: std::arch::x86_64::__m256,
) -> std::arch::x86_64::__m256 {
    use std::arch::x86_64::{
        __m256, _mm256_add_ps, _mm256_cvtepi32_ps, _mm256_cvttps_epi32, _mm256_fmadd_ps,
        _mm256_fmsub_ps, _mm256_fnmadd_ps, _mm256_max_ps, _mm256_min_ps, _mm256_mul_ps,
        _mm256_set1_ps, _mm256_sub_ps,
    };
    let b = _mm256_min_ps(_mm256_max_ps(back, v_one), v_max_back);
    let wi = _mm256_cvttps_epi32(b);
    let t = _mm256_sub_ps(b, _mm256_cvtepi32_ps(wi));
    let w: [i32; 8] = unsafe { std::mem::transmute(wi) };

    let fetch = |line: &[[f32; 2]], whole: i32| -> ([f32; 2], [f32; 2], [f32; 2], [f32; 2]) {
        let base_idx = at.wrapping_sub(whole as usize);
        (
            line.get(base_idx.wrapping_add(1) & mask)
                .copied()
                .unwrap_or([0.0; 2]),
            line.get(base_idx & mask).copied().unwrap_or([0.0; 2]),
            line.get(base_idx.wrapping_sub(1) & mask)
                .copied()
                .unwrap_or([0.0; 2]),
            line.get(base_idx.wrapping_sub(2) & mask)
                .copied()
                .unwrap_or([0.0; 2]),
        )
    };
    let (m0, a0, b0, c0) = fetch(r0, w[0]);
    let (m1, a1, b1, c1) = fetch(r1, w[2]);
    let (m2, a2, b2, c2) = fetch(r2, w[4]);
    let (m3, a3, b3, c3) = fetch(r3, w[6]);

    let ym1: __m256 =
        unsafe { std::mem::transmute([m0[0], m0[1], m1[0], m1[1], m2[0], m2[1], m3[0], m3[1]]) };
    let y0: __m256 =
        unsafe { std::mem::transmute([a0[0], a0[1], a1[0], a1[1], a2[0], a2[1], a3[0], a3[1]]) };
    let y1: __m256 =
        unsafe { std::mem::transmute([b0[0], b0[1], b1[0], b1[1], b2[0], b2[1], b3[0], b3[1]]) };
    let y2: __m256 =
        unsafe { std::mem::transmute([c0[0], c0[1], c1[0], c1[1], c2[0], c2[1], c3[0], c3[1]]) };

    let v_half = _mm256_set1_ps(0.5);
    let v_nhalf = _mm256_set1_ps(-0.5);
    let v_p15 = _mm256_set1_ps(1.5);
    let v_n15 = _mm256_set1_ps(-1.5);
    let v_p25 = _mm256_set1_ps(2.5);

    let t2 = _mm256_mul_ps(t, t);
    let t3 = _mm256_mul_ps(t2, t);
    let w0 = _mm256_fnmadd_ps(v_half, t, _mm256_fmadd_ps(v_nhalf, t3, t2));
    let w1 = _mm256_fmadd_ps(v_p15, t3, _mm256_fnmadd_ps(v_p25, t2, v_one));
    let w2 = _mm256_fmadd_ps(v_half, t, _mm256_fmadd_ps(v_n15, t3, _mm256_add_ps(t2, t2)));
    let w3 = _mm256_fmsub_ps(v_half, t3, _mm256_mul_ps(v_half, t2));
    _mm256_fmadd_ps(
        w3,
        y2,
        _mm256_fmadd_ps(w2, y1, _mm256_fmadd_ps(w1, y0, _mm256_mul_ps(w0, ym1))),
    )
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2,fma")]
fn comb_bank_4voice_avx2<const HAS_MIRROR: bool, const HAS_TZ: bool>(
    s: &mut CombBankBlockState<'_>,
    io: &mut [[f32; 2]],
) -> f32 {
    use std::arch::x86_64::{
        __m256, _mm_add_ps, _mm_movehl_ps, _mm256_add_ps, _mm256_andnot_ps, _mm256_castps256_ps128,
        _mm256_extractf128_ps, _mm256_fmadd_ps, _mm256_fmaddsub_ps, _mm256_max_ps, _mm256_mul_ps,
        _mm256_permute_ps, _mm256_rsqrt_ps, _mm256_set1_ps, _mm256_setr_ps, _mm256_setzero_ps,
        _mm256_sub_ps,
    };
    let mask = s.ring_len.saturating_sub(1);
    if mask >= s.ring0.len()
        || mask >= s.ring1.len()
        || mask >= s.ring2.len()
        || mask >= s.ring3.len()
    {
        return 0.0;
    }
    let max_back = s.ring_len.saturating_sub(3) as f32;
    let dup4 = |v: [f32; 4]| -> __m256 {
        unsafe { std::mem::transmute([v[0], v[0], v[1], v[1], v[2], v[2], v[3], v[3]]) }
    };
    let pack4 = |v: [[f32; 2]; 4]| -> __m256 {
        unsafe {
            std::mem::transmute([
                v[0][0], v[0][1], v[1][0], v[1][1], v[2][0], v[2][1], v[3][0], v[3][1],
            ])
        }
    };
    let unpack4 = |v: __m256| -> [[f32; 2]; 4] {
        let a: [f32; 8] = unsafe { std::mem::transmute(v) };
        [[a[0], a[1]], [a[2], a[3]], [a[4], a[5]], [a[6], a[7]]]
    };

    let mut fb = pack4(*s.feedback);
    let mut h0 = pack4([
        s.smoother[0][0],
        s.smoother[1][0],
        s.smoother[2][0],
        s.smoother[3][0],
    ]);
    let mut h1 = pack4([
        s.smoother[0][1],
        s.smoother[1][1],
        s.smoother[2][1],
        s.smoother[3][1],
    ]);
    let mut h2 = pack4([
        s.smoother[0][2],
        s.smoother[1][2],
        s.smoother[2][2],
        s.smoother[3][2],
    ]);
    let mut h3 = pack4([
        s.smoother[0][3],
        s.smoother[1][3],
        s.smoother[2][3],
        s.smoother[3][3],
    ]);

    let [outer, next, centre] = s.fir;
    let v_outer = _mm256_set1_ps(outer);
    let v_next = _mm256_set1_ps(next);
    let v_centre = _mm256_set1_ps(centre);
    let v_base_m1 = dup4(s.base_m1);
    let v_swing_scale = dup4(s.swing_scale);
    let v_still_m1 = dup4(s.still_m1);
    let v_fb_cos = dup4(s.fb_cos);
    let v_fb_sin = dup4(s.fb_sin);
    let v_level = dup4(s.level);
    let v_pan_ac = _mm256_set1_ps(s.pan_a[0]);
    let v_pan_as = _mm256_set1_ps(s.pan_a[1]);
    let v_pan_bc = _mm256_set1_ps(s.pan_b[0]);
    let v_pan_bs = _mm256_set1_ps(s.pan_b[1]);
    let v_pol = _mm256_set1_ps(s.polarity);
    let v_tz = _mm256_set1_ps(s.thru_zero);
    let v_one = _mm256_set1_ps(1.0);
    let v_quarter = _mm256_set1_ps(0.25);
    let v_half = _mm256_set1_ps(0.5);
    let v_1p5 = _mm256_set1_ps(1.5);
    let v_max_back = _mm256_set1_ps(max_back);
    let sign_bit = _mm256_set1_ps(-0.0);
    let mut written_v = _mm256_setzero_ps();

    let [sg, sa, slow, sband] = s.shelf_c;
    let [mut s1l, mut s1r] = s.shelf[0];
    let [mut s2l, mut s2r] = s.shelf[1];
    let mut phase = *s.phase;
    let mut lfo = *s.lfo;
    let lfo_pole = s.lfo_pole;
    let one_m_lfo_pole = 1.0 - lfo_pole;
    let step = s.step;
    let input_gain = s.input_gain;
    let fixed_gain = s.fixed_gain;
    let dry = s.dry;
    let mut at = *s.at;

    for frame in io.iter_mut() {
        // 1. LFO tick + input SVF shelf.
        let ph32 = phase as f32;
        let tri = (2.0 - 4.0 * ph32).abs() - 1.0;
        lfo = lfo_pole
            .algebraic_mul(lfo)
            .algebraic_add(one_m_lfo_pole.algebraic_mul(tri));
        let next_p = phase + step;
        phase = if next_p >= 1.0 { next_p - 1.0 } else { next_p };

        let [xl, xr] = *frame;
        let v1l = (s1l + sg * (xl - s2l)) * sa;
        let v1r = (s1r + sg * (xr - s2r)) * sa;
        let lpl = s2l + sg * v1l;
        let lpr = s2r + sg * v1r;
        s1l = 2.0 * v1l - s1l;
        s1r = 2.0 * v1r - s1r;
        s2l += 2.0 * sg * v1l;
        s2r += 2.0 * sg * v1r;
        let fl = input_gain * (xl + slow * lpl + sband * v1l);
        let fr = input_gain * (xr + slow * lpr + sband * v1r);
        let feed = _mm256_setr_ps(fl, fr, fl, fr, fl, fr, fl, fr);

        // 2. Soft clip `fb / sqrt(1 + 0.25*fb^2)` via rsqrt + 1 Newton-Raphson step (~23-bit exact).
        let arg = _mm256_fmadd_ps(_mm256_mul_ps(fb, fb), v_quarter, v_one);
        let r0 = _mm256_rsqrt_ps(arg);
        let r1 = _mm256_mul_ps(
            r0,
            _mm256_sub_ps(
                v_1p5,
                _mm256_mul_ps(_mm256_mul_ps(v_half, arg), _mm256_mul_ps(r0, r0)),
            ),
        );
        let fresh = _mm256_fmadd_ps(fb, r1, feed);

        // 3. 5-tap symmetric FIR smoother across all 4 stereo voices in 5 instructions.
        let y_line = _mm256_fmadd_ps(
            v_outer,
            _mm256_add_ps(fresh, h3),
            _mm256_fmadd_ps(v_next, _mm256_add_ps(h0, h2), _mm256_mul_ps(v_centre, h1)),
        );
        h3 = h2;
        h2 = h1;
        h1 = h0;
        h0 = fresh;
        written_v = _mm256_max_ps(written_v, _mm256_andnot_ps(sign_bit, y_line));

        // 4. Write 4 stereo voices into their rings.
        at = at.wrapping_add(1) & mask;
        let y_arr: [f32; 8] = unsafe { std::mem::transmute(y_line) };
        if let Some(slot) = s.ring0.get_mut(at) {
            *slot = [y_arr[0], y_arr[1]];
        }
        if let Some(slot) = s.ring1.get_mut(at) {
            *slot = [y_arr[2], y_arr[3]];
        }
        if let Some(slot) = s.ring2.get_mut(at) {
            *slot = [y_arr[4], y_arr[5]];
        }
        if let Some(slot) = s.ring3.get_mut(at) {
            *slot = [y_arr[6], y_arr[7]];
        }

        // 5. Main head read + rotated feedback (single-instruction fmaddsub stereo rotation!).
        let swing = _mm256_mul_ps(v_swing_scale, _mm256_set1_ps(lfo));
        let a = comb_catmull4_avx2(
            s.ring0,
            s.ring1,
            s.ring2,
            s.ring3,
            at,
            mask,
            _mm256_add_ps(v_base_m1, swing),
            v_one,
            v_max_back,
        );
        let a_swap = _mm256_permute_ps::<0xB1>(a);
        fb = _mm256_fmaddsub_ps(a, v_fb_cos, _mm256_mul_ps(a_swap, v_fb_sin));

        // 6. Thru-zero + pan_a + optional mirror head + pan_b.
        let x0 = _mm256_add_ps(feed, fb);
        let t = if HAS_TZ {
            let c = comb_catmull4_avx2(
                s.ring0, s.ring1, s.ring2, s.ring3, at, mask, v_still_m1, v_one, v_max_back,
            );
            _mm256_fmadd_ps(v_tz, _mm256_fmadd_ps(v_pol, x0, c), x0)
        } else {
            x0
        };
        let pa_in = _mm256_fmadd_ps(v_pol, a, t);
        let pa_swap = _mm256_permute_ps::<0xB1>(pa_in);
        let ya = _mm256_fmaddsub_ps(pa_in, v_pan_ac, _mm256_mul_ps(pa_swap, v_pan_as));
        let y = if HAS_MIRROR {
            let b = comb_catmull4_avx2(
                s.ring0,
                s.ring1,
                s.ring2,
                s.ring3,
                at,
                mask,
                _mm256_sub_ps(v_base_m1, swing),
                v_one,
                v_max_back,
            );
            let pb_in = _mm256_fmadd_ps(v_pol, b, t);
            let pb_swap = _mm256_permute_ps::<0xB1>(pb_in);
            let yb = _mm256_fmaddsub_ps(pb_in, v_pan_bc, _mm256_mul_ps(pb_swap, v_pan_bs));
            _mm256_add_ps(ya, yb)
        } else {
            ya
        };

        // 7. Scale by voice level and reduce 4 stereo voices to 1 stereo pair.
        let scaled = _mm256_mul_ps(y, v_level);
        let lo128 = _mm256_castps256_ps128(scaled);
        let hi128 = _mm256_extractf128_ps::<1>(scaled);
        let sum2 = _mm_add_ps(lo128, hi128);
        let sum1 = _mm_add_ps(sum2, _mm_movehl_ps(sum2, sum2));
        let sum_arr: [f32; 4] = unsafe { std::mem::transmute(sum1) };
        *frame = [
            fixed_gain
                .algebraic_mul(sum_arr[0])
                .algebraic_add(dry.algebraic_mul(xl)),
            fixed_gain
                .algebraic_mul(sum_arr[1])
                .algebraic_add(dry.algebraic_mul(xr)),
        ];
    }

    // Write back state and flush subnormals once per block.
    *s.at = at;
    *s.phase = phase;
    *s.lfo = flush_f32(lfo);
    s.shelf[0] = [flush_f32(s1l), flush_f32(s1r)];
    s.shelf[1] = [flush_f32(s2l), flush_f32(s2r)];
    let fb_u = unpack4(fb);
    let h0_u = unpack4(h0);
    let h1_u = unpack4(h1);
    let h2_u = unpack4(h2);
    let h3_u = unpack4(h3);
    for v in 0..4 {
        s.feedback[v] = [flush_f32(fb_u[v][0]), flush_f32(fb_u[v][1])];
        s.smoother[v] = [
            [flush_f32(h0_u[v][0]), flush_f32(h0_u[v][1])],
            [flush_f32(h1_u[v][0]), flush_f32(h1_u[v][1])],
            [flush_f32(h2_u[v][0]), flush_f32(h2_u[v][1])],
            [flush_f32(h3_u[v][0]), flush_f32(h3_u[v][1])],
        ];
    }
    let w_arr: [f32; 8] = unsafe { std::mem::transmute(written_v) };
    w_arr.iter().copied().fold(0.0f32, f32::max)
}

#[inline(always)]
fn comb_bank_4voice_scalar<const HAS_MIRROR: bool, const HAS_TZ: bool>(
    s: &mut CombBankBlockState<'_>,
    io: &mut [[f32; 2]],
) -> f32 {
    let mask = s.ring_len.saturating_sub(1);
    let max_back = s.ring_len.saturating_sub(3) as f32;
    let [outer, next, centre] = s.fir;
    let [sg, sa, slow, sband] = s.shelf_c;
    let mut written = 0.0f32;

    let read_one = |line: &[[f32; 2]], at: usize, back: f32| -> [f32; 2] {
        let back = back.max(1.0).min(max_back);
        let whole = back as usize;
        let t = back - whole as f32;
        let base_idx = at.wrapping_sub(whole);
        let ym1 = line
            .get(base_idx.wrapping_add(1) & mask)
            .copied()
            .unwrap_or([0.0; 2]);
        let y0 = line.get(base_idx & mask).copied().unwrap_or([0.0; 2]);
        let y1 = line
            .get(base_idx.wrapping_sub(1) & mask)
            .copied()
            .unwrap_or([0.0; 2]);
        let y2 = line
            .get(base_idx.wrapping_sub(2) & mask)
            .copied()
            .unwrap_or([0.0; 2]);
        let cubic = |m: f32, a: f32, b: f32, c: f32| {
            let ca = -0.5 * m + 1.5 * a - 1.5 * b + 0.5 * c;
            let cb = m - 2.5 * a + 2.0 * b - 0.5 * c;
            let cc = -0.5 * m + 0.5 * b;
            ((ca * t + cb) * t + cc) * t + a
        };
        [
            cubic(ym1[0], y0[0], y1[0], y2[0]),
            cubic(ym1[1], y0[1], y1[1], y2[1]),
        ]
    };
    let rot = |[c, sn]: [f32; 2], [l, r]: [f32; 2]| [c * l - sn * r, sn * l + c * r];
    let clip = |x: f32| x / (1.0 + 0.25 * x * x).sqrt();

    let rings: [&mut [[f32; 2]]; 4] = [s.ring0, s.ring1, s.ring2, s.ring3];
    for frame in io.iter_mut() {
        let ph32 = *s.phase as f32;
        let tri = (2.0 - 4.0 * ph32).abs() - 1.0;
        *s.lfo = flush_f32(s.lfo_pole * *s.lfo + (1.0 - s.lfo_pole) * tri);
        let next_p = *s.phase + s.step;
        *s.phase = if next_p >= 1.0 { next_p - 1.0 } else { next_p };

        let [xl, xr] = *frame;
        let v1l = (s.shelf[0][0] + sg * (xl - s.shelf[1][0])) * sa;
        let v1r = (s.shelf[0][1] + sg * (xr - s.shelf[1][1])) * sa;
        let lpl = s.shelf[1][0] + sg * v1l;
        let lpr = s.shelf[1][1] + sg * v1r;
        s.shelf[0] = [
            flush_f32(2.0 * v1l - s.shelf[0][0]),
            flush_f32(2.0 * v1r - s.shelf[0][1]),
        ];
        s.shelf[1] = [
            flush_f32(s.shelf[1][0] + 2.0 * sg * v1l),
            flush_f32(s.shelf[1][1] + 2.0 * sg * v1r),
        ];
        let feed = [
            s.input_gain * (xl + slow * lpl + sband * v1l),
            s.input_gain * (xr + slow * lpr + sband * v1r),
        ];

        *s.at = s.at.wrapping_add(1) & mask;
        let at = *s.at;
        let mut sum = [0.0f32; 2];
        for v in 0..4 {
            let line = &mut *rings[v];
            let [h0, h1, h2, h3] = s.smoother[v];
            let fresh = [
                feed[0] + clip(s.feedback[v][0]),
                feed[1] + clip(s.feedback[v][1]),
            ];
            s.smoother[v] = [fresh, h0, h1, h2];
            let yl =
                flush_f32(outer * (fresh[0] + h3[0]) + next * (h0[0] + h2[0]) + centre * h1[0]);
            let yr =
                flush_f32(outer * (fresh[1] + h3[1]) + next * (h0[1] + h2[1]) + centre * h1[1]);
            written = written.max(yl.abs()).max(yr.abs());
            if let Some(slot) = line.get_mut(at) {
                *slot = [yl, yr];
            }
            let swing = s.swing_scale[v] * *s.lfo;
            let a = read_one(line, at, s.base_m1[v] + swing);
            let fb = rot([s.fb_cos[v], s.fb_sin[v]], a).map(flush_f32);
            s.feedback[v] = fb;
            if s.level[v] == 0.0 {
                continue;
            }
            let x0 = [feed[0] + fb[0], feed[1] + fb[1]];
            let t = if HAS_TZ {
                let c = read_one(line, at, s.still_m1[v]);
                [
                    x0[0] + s.thru_zero * (s.polarity * x0[0] + c[0]),
                    x0[1] + s.thru_zero * (s.polarity * x0[1] + c[1]),
                ]
            } else {
                x0
            };
            let ya = rot(
                s.pan_a,
                [s.polarity * a[0] + t[0], s.polarity * a[1] + t[1]],
            );
            let y = if HAS_MIRROR {
                let b = read_one(line, at, s.base_m1[v] - swing);
                let yb = rot(
                    s.pan_b,
                    [s.polarity * b[0] + t[0], s.polarity * b[1] + t[1]],
                );
                [ya[0] + yb[0], ya[1] + yb[1]]
            } else {
                ya
            };
            sum[0] += s.level[v] * y[0];
            sum[1] += s.level[v] * y[1];
        }
        *frame = [
            s.fixed_gain * sum[0] + s.dry * xl,
            s.fixed_gain * sum[1] + s.dry * xr,
        ];
    }
    written
}

// ============================================================================
// 5. Bit-Exact AVX2 4-Wide f64 Sine & Stereo Phaser Allpass Cascade (No FMA)
// ============================================================================

/// Bit-exact 4-wide `sin(2pi * cycles)` matching `delay::sine` bit-for-bit (no FMA).
#[inline]
pub fn sine_4_f64(cycles: [f64; 4]) -> [f64; 4] {
    #[cfg(target_arch = "x86_64")]
    if detect_tier() >= 2 {
        // SAFETY: `detect_tier() >= 2` verified avx2 at runtime.
        return unsafe { sine_4_f64_avx2(cycles) };
    }
    cycles.map(sine_scalar_exact)
}

#[inline(always)]
fn sine_scalar_exact(cycles: f64) -> f64 {
    let whole = if cycles.abs() < 4_503_599_627_370_496.0 {
        (cycles as i64 as f64).copysign(cycles)
    } else {
        cycles
    };
    let rest = cycles - whole;
    let r = if rest >= 0.5 {
        whole + 1.0
    } else if rest <= -0.5 {
        whole - 1.0
    } else {
        whole
    };
    let mut t = cycles - r;
    if t > 0.25 {
        t = 0.5 - t;
    } else if t < -0.25 {
        t = -0.5 - t;
    }
    let x = std::f64::consts::TAU * t;
    let x2 = x * x;
    let p = -1.0 / 39_916_800.0 * x2 + 1.0 / 362_880.0;
    let p = p * x2 - 1.0 / 5_040.0;
    let p = p * x2 + 1.0 / 120.0;
    let p = p * x2 - 1.0 / 6.0;
    x * (p * x2 + 1.0)
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
fn sine_4_f64_avx2(cycles: [f64; 4]) -> [f64; 4] {
    use std::arch::x86_64::{
        __m256d, _CMP_GE_OQ, _CMP_GT_OQ, _CMP_LE_OQ, _CMP_LT_OQ, _MM_FROUND_NO_EXC,
        _MM_FROUND_TO_ZERO, _mm256_add_pd, _mm256_blendv_pd, _mm256_cmp_pd, _mm256_mul_pd,
        _mm256_round_pd, _mm256_set1_pd, _mm256_sub_pd,
    };
    let c: __m256d = unsafe { std::mem::transmute(cycles) };
    let whole = _mm256_round_pd::<{ _MM_FROUND_TO_ZERO | _MM_FROUND_NO_EXC }>(c);
    let rest = _mm256_sub_pd(c, whole);
    let (half, nhalf, one) = (
        _mm256_set1_pd(0.5),
        _mm256_set1_pd(-0.5),
        _mm256_set1_pd(1.0),
    );
    let r0 = _mm256_blendv_pd(
        whole,
        _mm256_add_pd(whole, one),
        _mm256_cmp_pd::<_CMP_GE_OQ>(rest, half),
    );
    let r = _mm256_blendv_pd(
        r0,
        _mm256_sub_pd(whole, one),
        _mm256_cmp_pd::<_CMP_LE_OQ>(rest, nhalf),
    );
    let t0 = _mm256_sub_pd(c, r);
    let (qtr, nqtr) = (_mm256_set1_pd(0.25), _mm256_set1_pd(-0.25));
    let t1 = _mm256_blendv_pd(
        t0,
        _mm256_sub_pd(half, t0),
        _mm256_cmp_pd::<_CMP_GT_OQ>(t0, qtr),
    );
    let t = _mm256_blendv_pd(
        t1,
        _mm256_sub_pd(nhalf, t0),
        _mm256_cmp_pd::<_CMP_LT_OQ>(t0, nqtr),
    );
    let x = _mm256_mul_pd(_mm256_set1_pd(std::f64::consts::TAU), t);
    let x2 = _mm256_mul_pd(x, x);
    let p = _mm256_add_pd(
        _mm256_mul_pd(_mm256_set1_pd(-1.0 / 39_916_800.0), x2),
        _mm256_set1_pd(1.0 / 362_880.0),
    );
    let p = _mm256_sub_pd(_mm256_mul_pd(p, x2), _mm256_set1_pd(1.0 / 5_040.0));
    let p = _mm256_add_pd(_mm256_mul_pd(p, x2), _mm256_set1_pd(1.0 / 120.0));
    let p = _mm256_sub_pd(_mm256_mul_pd(p, x2), _mm256_set1_pd(1.0 / 6.0));
    unsafe { std::mem::transmute(_mm256_mul_pd(x, _mm256_add_pd(_mm256_mul_pd(p, x2), one))) }
}

/// Bit-exact stereo first-order allpass cascade for `Phaser` (AVX2 `__m128` register stages, no FMA).
#[inline]
#[allow(clippy::too_many_arguments)]
pub fn phaser_allpass_block(
    io: &mut [[f32; 2]],
    xs_l: &mut [f32],
    ys_l: &mut [f32],
    xs_r: &mut [f32],
    ys_r: &mut [f32],
    al: &[f32],
    ar: &[f32],
    fb: f32,
) {
    #[cfg(target_arch = "x86_64")]
    if detect_tier() >= 2 {
        // SAFETY: `detect_tier() >= 2` verified avx2 at runtime.
        unsafe {
            match xs_l.len() {
                4 => phaser_stages_avx2::<4>(io, xs_l, ys_l, xs_r, ys_r, al, ar, fb),
                6 => phaser_stages_avx2::<6>(io, xs_l, ys_l, xs_r, ys_r, al, ar, fb),
                8 => phaser_stages_avx2::<8>(io, xs_l, ys_l, xs_r, ys_r, al, ar, fb),
                12 => phaser_stages_avx2::<12>(io, xs_l, ys_l, xs_r, ys_r, al, ar, fb),
                _ => phaser_stages_scalar(io, xs_l, ys_l, xs_r, ys_r, al, ar, fb),
            }
        }
        return;
    }
    phaser_stages_scalar(io, xs_l, ys_l, xs_r, ys_r, al, ar, fb);
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
#[allow(clippy::too_many_arguments)]
fn phaser_stages_avx2<const S: usize>(
    io: &mut [[f32; 2]],
    xs_l: &mut [f32],
    ys_l: &mut [f32],
    xs_r: &mut [f32],
    ys_r: &mut [f32],
    al: &[f32],
    ar: &[f32],
    fb: f32,
) {
    use std::arch::x86_64::{
        __m128, _mm_add_ps, _mm_and_ps, _mm_andnot_ps, _mm_cmpge_ps, _mm_mul_ps, _mm_set1_ps,
        _mm_sub_ps,
    };
    let pack =
        |l: f32, r: f32| -> __m128 { unsafe { std::mem::transmute([l, r, 0.0f32, 0.0f32]) } };
    let mut xs: [__m128; S] = std::array::from_fn(|i| {
        pack(
            xs_l.get(i).copied().unwrap_or(0.0),
            xs_r.get(i).copied().unwrap_or(0.0),
        )
    });
    let mut ys: [__m128; S] = std::array::from_fn(|i| {
        pack(
            ys_l.get(i).copied().unwrap_or(0.0),
            ys_r.get(i).copied().unwrap_or(0.0),
        )
    });
    let (v_fb, sign_bit, v_eps, last) = (
        _mm_set1_ps(fb),
        _mm_set1_ps(-0.0),
        _mm_set1_ps(1e-20),
        S.saturating_sub(1),
    );
    for (frame, (&a_l, &a_r)) in io.iter_mut().zip(al.iter().zip(ar)) {
        let a = pack(a_l, a_r);
        let mut inp = _mm_add_ps(pack(frame[0], frame[1]), _mm_mul_ps(v_fb, ys[last]));
        for (x_st, y_st) in xs.iter_mut().zip(ys.iter_mut()) {
            let raw = _mm_sub_ps(_mm_mul_ps(_mm_add_ps(inp, *y_st), a), *x_st);
            let out = _mm_and_ps(raw, _mm_cmpge_ps(_mm_andnot_ps(sign_bit, raw), v_eps));
            *x_st = inp;
            *y_st = out;
            inp = out;
        }
        let res: [f32; 4] = unsafe { std::mem::transmute(inp) };
        *frame = [res[0], res[1]];
    }
    for i in 0..S {
        let (xv, yv): ([f32; 4], [f32; 4]) =
            unsafe { (std::mem::transmute(xs[i]), std::mem::transmute(ys[i])) };
        if let Some(s) = xs_l.get_mut(i) {
            *s = xv[0];
        }
        if let Some(s) = xs_r.get_mut(i) {
            *s = xv[1];
        }
        if let Some(s) = ys_l.get_mut(i) {
            *s = yv[0];
        }
        if let Some(s) = ys_r.get_mut(i) {
            *s = yv[1];
        }
    }
}

#[inline(always)]
#[allow(clippy::too_many_arguments)]
fn phaser_stages_scalar(
    io: &mut [[f32; 2]],
    xs_l: &mut [f32],
    ys_l: &mut [f32],
    xs_r: &mut [f32],
    ys_r: &mut [f32],
    al: &[f32],
    ar: &[f32],
    fb: f32,
) {
    for (frame, (&a_l, &a_r)) in io.iter_mut().zip(al.iter().zip(ar)) {
        let mut in_l = frame[0] + fb * ys_l.last().copied().unwrap_or(0.0);
        let mut in_r = frame[1] + fb * ys_r.last().copied().unwrap_or(0.0);
        for (((xl, yl), xr), yr) in xs_l
            .iter_mut()
            .zip(ys_l.iter_mut())
            .zip(xs_r.iter_mut())
            .zip(ys_r.iter_mut())
        {
            let (ol, or) = (
                flush_f32((in_l + *yl) * a_l - *xl),
                flush_f32((in_r + *yr) * a_r - *xr),
            );
            (*xl, *yl, *xr, *yr) = (in_l, ol, in_r, or);
            (in_l, in_r) = (ol, or);
        }
        *frame = [in_l, in_r];
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn comb_bank_4voice_avx2_matches_scalar_within_1e5() {
        let len = 512usize;
        let run_case = |has_mirror: bool, has_tz: bool| {
            let mut r_simd = [
                vec![[0.0f32; 2]; len],
                vec![[0.0; 2]; len],
                vec![[0.0; 2]; len],
                vec![[0.0; 2]; len],
            ];
            let mut r_ref = r_simd.clone();
            let (mut at_s, mut at_r) = (0usize, 0usize);
            let (mut fb_s, mut fb_r) = ([[0.0f32; 2]; 4], [[0.0f32; 2]; 4]);
            let (mut sm_s, mut sm_r) = ([[[0.0f32; 2]; 4]; 4], [[[0.0f32; 2]; 4]; 4]);
            let (mut sh_s, mut sh_r) = ([[0.0f32; 2]; 2], [[0.0f32; 2]; 2]);
            let (mut ph_s, mut ph_r) = (0.0f64, 0.0f64);
            let (mut lfo_s, mut lfo_r) = (1.0f32, 1.0f32);
            let mut io_s: Vec<[f32; 2]> = (0..256)
                .map(|i| [(i as f32 * 0.09).sin() * 0.6, (i as f32 * 0.13).cos() * 0.5])
                .collect();
            let mut io_r = io_s.clone();

            macro_rules! mk {
                ($r:ident, $at:ident, $fb:ident, $sm:ident, $sh:ident, $ph:ident, $lfo:ident) => {{
                    let [r0, r1, r2, r3] = &mut $r;
                    CombBankBlockState {
                        ring0: r0,
                        ring1: r1,
                        ring2: r2,
                        ring3: r3,
                        ring_len: len,
                        at: &mut $at,
                        feedback: &mut $fb,
                        smoother: &mut $sm,
                        shelf: &mut $sh,
                        phase: &mut $ph,
                        lfo: &mut $lfo,
                        lfo_pole: 0.9994,
                        step: 1.5 / 48_000.0,
                        shelf_c: [0.004, 0.994, -0.5, -0.4],
                        input_gain: 0.8,
                        fir: [0.04, 0.24, 0.44],
                        base_m1: [47.0, 61.0, 79.0, 103.0],
                        swing_scale: [8.0, 10.0, 12.0, 15.0],
                        still_m1: [60.0, 77.0, 99.0, 128.0],
                        fb_cos: [0.65, 0.62, 0.58, 0.54],
                        fb_sin: [-0.04, 0.04, -0.03, 0.03],
                        level: [1.0, 0.9, 0.8, 0.7],
                        pan_a: [0.45, -0.35],
                        pan_b: [0.35, 0.25],
                        polarity: 1.0,
                        thru_zero: if has_tz { 0.4 } else { 0.0 },
                        fixed_gain: 0.35,
                        dry: 0.2,
                    }
                }};
            }
            let mut ss = mk!(r_simd, at_s, fb_s, sm_s, sh_s, ph_s, lfo_s);
            let mut sr = mk!(r_ref, at_r, fb_r, sm_r, sh_r, ph_r, lfo_r);
            match (has_mirror, has_tz) {
                (false, false) => {
                    comb_bank_4voice_block::<false, false>(&mut ss, &mut io_s);
                    comb_bank_4voice_scalar::<false, false>(&mut sr, &mut io_r);
                }
                (false, true) => {
                    comb_bank_4voice_block::<false, true>(&mut ss, &mut io_s);
                    comb_bank_4voice_scalar::<false, true>(&mut sr, &mut io_r);
                }
                (true, false) => {
                    comb_bank_4voice_block::<true, false>(&mut ss, &mut io_s);
                    comb_bank_4voice_scalar::<true, false>(&mut sr, &mut io_r);
                }
                (true, true) => {
                    comb_bank_4voice_block::<true, true>(&mut ss, &mut io_s);
                    comb_bank_4voice_scalar::<true, true>(&mut sr, &mut io_r);
                }
            }
            let max_diff = io_s
                .iter()
                .zip(&io_r)
                .map(|(a, b)| (a[0] - b[0]).abs().max((a[1] - b[1]).abs()))
                .fold(0.0f32, f32::max);
            assert!(
                max_diff < 1e-5,
                "mirror={has_mirror} tz={has_tz} max_diff={max_diff:e}"
            );
        };
        for m in [false, true] {
            for tz in [false, true] {
                run_case(m, tz);
            }
        }
    }

    type BiquadFn = fn([f64; 5], &mut [[f64; 2]; 2], &mut [[f32; 2]]);

    fn check_biquad(kernel: BiquadFn) {
        // Stable resonant lowpass + high-shelf + peaking coeff sets.
        let coeffs_sets: [[f64; 5]; 3] = [
            [0.06745527, 0.13491055, 0.06745527, -1.1429805, 0.4128016],
            [1.12, -1.85, 0.78, -1.84, 0.86],
            [0.98, -1.94, 0.96, -1.94, 0.95],
        ];
        let mut rng = super::super::tests::Rng::new(0xB10A_D001);
        for &n in &[0usize, 1, 2, 3, 4, 7, 15, 31, 64, 131] {
            for &c in &coeffs_sets {
                let st0 = [
                    [rng.range(-0.5, 0.5), rng.range(-0.5, 0.5)],
                    [rng.range(-0.5, 0.5), rng.range(-0.5, 0.5)],
                ];
                let io0 = rng.frames(n, 1.0);
                let (mut got_st, mut want_st) = (st0, st0);
                let (mut got_io, mut want_io) = (io0.clone(), io0);
                kernel(c, &mut got_st, &mut got_io);
                biquad_stereo_scalar(c, &mut want_st, &mut want_io);
                for (i, (g, w)) in got_io.iter().zip(&want_io).enumerate() {
                    for ch in 0..2 {
                        let err = (g[ch] - w[ch]).abs();
                        assert!(
                            err <= 1e-6 * (1.0 + w[ch].abs()),
                            "biquad n={n} frame={i} ch={ch}: got {} want {} (err {err})",
                            g[ch],
                            w[ch]
                        );
                    }
                }
                for ch in 0..2 {
                    for k in 0..2 {
                        let err = (got_st[ch][k] - want_st[ch][k]).abs();
                        assert!(
                            err <= 1e-12 * (1.0 + want_st[ch][k].abs()),
                            "biquad state ch={ch} k={k}: got {} want {} (err {err})",
                            got_st[ch][k],
                            want_st[ch][k]
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn dispatch_biquad_stereo_matches_scalar() {
        check_biquad(biquad_stereo_block);
    }

    #[cfg(target_arch = "aarch64")]
    #[test]
    fn neon_biquad_stereo_matches_scalar() {
        check_biquad(|c, st, io| {
            // SAFETY: NEON is architecturally mandatory on AArch64.
            unsafe { biquad_stereo_neon(c, st, io) }
        });
    }
}
