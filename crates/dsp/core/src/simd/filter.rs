//! AVX2+FMA stereo & 4-voice SIMD filter kernels (SallenKey, Huovilainen, Ladder, Cascade, Rotary, SVF).

#[cfg(target_arch = "x86_64")]
use std::sync::atomic::{AtomicU8, Ordering};

use super::*;
use crate::Halfband;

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

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2,fma")]
#[inline]
unsafe fn load_stereo_ps(frame: [f32; 2]) -> std::arch::x86_64::__m128 {
    use std::arch::x86_64::*;
    // SAFETY: `[f32; 2]` and `i64` have identical 8-byte layout.
    let bits: i64 = unsafe { std::mem::transmute(frame) };
    _mm_castsi128_ps(_mm_cvtsi64_si128(bits))
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2,fma")]
#[inline]
unsafe fn store_stereo_ps(v: std::arch::x86_64::__m128) -> [f32; 2] {
    use std::arch::x86_64::*;
    let bits: i64 = _mm_cvtsi128_si64(_mm_castps_si128(v));
    // SAFETY: `i64` and `[f32; 2]` have identical 8-byte layout.
    unsafe { std::mem::transmute::<i64, [f32; 2]>(bits) }
}

// ---------------------------------------------------------------------------
// 1. SallenKey (2-pole MS-style Newton-Raphson nonlinear stereo filter)
// ---------------------------------------------------------------------------

/// Runs the nonlinear Sallen-Key stereo filter (`k > 0.0` or `k == 0.0`) over `io`.
///
/// `state` is `[[y1, y2, s1, s2, p1, p2]; 2]` (left, right).
#[inline]
#[allow(clippy::too_many_arguments)]
pub fn sallen_key_block(
    io: &mut [[f32; 2]],
    state: &mut [[f64; 6]; 2],
    morph: f64,
    curve: [f64; 2],
    t: f64,
    k: f64,
    gain: f64,
) {
    #[cfg(target_arch = "x86_64")]
    if detect_tier() >= 2 {
        // SAFETY: `detect_tier() >= 2` verified avx2 + fma at runtime.
        unsafe { sallen_key_block_avx2(io, state, morph, curve, t, k, gain) };
        return;
    }
    sallen_key_block_scalar(io, state, morph, curve, t, k, gain);
}

#[inline(always)]
fn sallen_key_coeffs(p: SallenKeyVoiceParams) -> [f32; 11] {
    let (g, c64, [a, b]) = (p.gain.max(1e-6), 1.0 + 0.5 * p.t, p.curve);
    let (tc64, htc64) = (p.t / c64, 0.5 * p.t / c64);
    let beta64 = p.t * (1.0 - htc64) / (2.0 * c64);
    [
        (p.morph * g) as f32,
        ((p.morph - 1.0) * g) as f32,
        (0.5 / g) as f32,
        tc64 as f32,
        htc64 as f32,
        (tc64 / beta64.max(1e-12)) as f32,
        (b * p.k * b * p.k / 3.0) as f32,
        (beta64 * 8.0 * a * b * p.k / 9.0) as f32,
        (1.0 - beta64 * p.k * (1.0 + a * b / 9.0)) as f32,
        (1.0 - beta64 * p.k) as f32,
        (beta64 * p.k * a * b / 9.0) as f32,
    ]
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2,fma")]
#[allow(clippy::too_many_arguments)]
fn sallen_key_block_avx2(
    io: &mut [[f32; 2]],
    state: &mut [[f64; 6]; 2],
    morph: f64,
    curve: [f64; 2],
    t: f64,
    k: f64,
    gain: f64,
) {
    use std::arch::x86_64::*;

    let c = sallen_key_coeffs(SallenKeyVoiceParams {
        morph,
        curve,
        t,
        k,
        gain,
    })
    .map(|v| _mm_set1_ps(v));
    let (half, v1, v2c, v4) = (
        _mm_set1_ps(0.5),
        _mm_set1_ps(1.0),
        _mm_set1_ps(2.0),
        _mm_set1_ps(4.0),
    );
    let (sign_mask, eps1, eps2) = (_mm_set1_ps(-0.0), _mm_set1_ps(2e-3), _mm_set1_ps(1e-4));
    let [mut y1, mut y2, mut s1, mut s2, mut p1, mut p2] = std::array::from_fn(|i| unsafe {
        load_stereo_ps([state[0][i] as f32, state[1][i] as f32])
    });

    macro_rules! solve2 {
        ($u1:expr, $base2:expr) => {{
            let u1_m_s1 = _mm_sub_ps($u1, s1);
            let r = _mm_fmadd_ps(
                c[4],
                _mm_fmadd_ps(c[4], u1_m_s1, _mm_sub_ps(s1, $base2)),
                $base2,
            );
            let mut v2 = _mm_fmadd_ps(half, y2, $base2);
            for iter in 0..9 {
                let q1 = _mm_fmadd_ps(c[6], _mm_mul_ps(v2, v2), v1);
                let r0 = _mm_rcp_ps(q1);
                let inv_q1 = _mm_mul_ps(r0, _mm_fnmadd_ps(q1, r0, v2c));
                let g = _mm_fmsub_ps(_mm_fnmadd_ps(c[7], inv_q1, c[8]), v2, r);
                let tl3 = _mm_fnmadd_ps(v4, inv_q1, v1);
                let df = _mm_fnmadd_ps(c[10], _mm_mul_ps(tl3, tl3), c[9]);
                let dv = _mm_mul_ps(g, _mm_rcp_ps(df));
                v2 = _mm_sub_ps(v2, dv);
                let tol = if iter == 0 { eps1 } else { eps2 };
                if (_mm_movemask_ps(_mm_cmplt_ps(_mm_andnot_ps(sign_mask, dv), tol)) & 0b11) == 0b11
                {
                    break;
                }
            }
            let dy = _mm_sub_ps(v2, $base2);
            y2 = _mm_add_ps(dy, dy);
            y1 = _mm_fnmadd_ps(c[5], _mm_sub_ps(v2, r), _mm_mul_ps(c[3], u1_m_s1));
            (s1, s2) = (_mm_add_ps(s1, y1), _mm_add_ps(s2, y2));
            v2
        }};
    }

    if k == 0.0 {
        for frame in io.iter_mut() {
            let x = unsafe { load_stereo_ps(*frame) };
            let (in1, in2) = (_mm_mul_ps(c[0], x), _mm_mul_ps(c[1], x));
            let (u1, u2) = (
                _mm_mul_ps(half, _mm_add_ps(p1, in1)),
                _mm_mul_ps(half, _mm_add_ps(p2, in2)),
            );
            let ny1 = _mm_mul_ps(c[3], _mm_sub_ps(u1, s1));
            let ny2 = _mm_mul_ps(
                c[3],
                _mm_sub_ps(_mm_sub_ps(_mm_fmadd_ps(half, ny1, s1), u2), s2),
            );
            let o1 = _mm_add_ps(u2, _mm_fmadd_ps(half, ny2, s2));
            (s1, s2) = (_mm_add_ps(s1, ny1), _mm_add_ps(s2, ny2));
            y1 = _mm_mul_ps(c[3], _mm_sub_ps(in1, s1));
            y2 = _mm_mul_ps(
                c[3],
                _mm_sub_ps(_mm_sub_ps(_mm_fmadd_ps(half, y1, s1), in2), s2),
            );
            let o2 = _mm_add_ps(in2, _mm_fmadd_ps(half, y2, s2));
            (s1, s2, p1, p2) = (_mm_add_ps(s1, y1), _mm_add_ps(s2, y2), in1, in2);
            *frame = unsafe { store_stereo_ps(_mm_mul_ps(_mm_add_ps(o1, o2), c[2])) };
        }
    } else {
        let is_lp = morph == 1.0;
        for frame in io.iter_mut() {
            let x = unsafe { load_stereo_ps(*frame) };
            let in1 = _mm_mul_ps(c[0], x);
            let (o1, o2) = if is_lp {
                let o1 = solve2!(_mm_mul_ps(half, _mm_add_ps(p1, in1)), s2);
                let o2 = solve2!(in1, s2);
                p1 = in1;
                (o1, o2)
            } else {
                let in2 = _mm_mul_ps(c[1], x);
                let o1 = solve2!(
                    _mm_mul_ps(half, _mm_add_ps(p1, in1)),
                    _mm_add_ps(_mm_mul_ps(half, _mm_add_ps(p2, in2)), s2)
                );
                let o2 = solve2!(in1, _mm_add_ps(in2, s2));
                (p1, p2) = (in1, in2);
                (o1, o2)
            };
            *frame = unsafe { store_stereo_ps(_mm_mul_ps(_mm_add_ps(o1, o2), c[2])) };
        }
        if is_lp {
            p2 = _mm_setzero_ps();
        }
    }
    let cols = [y1, y2, s1, s2, p1, p2].map(|r| unsafe { store_stereo_ps(r) });
    *state = std::array::from_fn(|ch| std::array::from_fn(|idx| f64::from(cols[idx][ch])));
}

/// Per-voice parameters for 4-voice batched [`sallen_key_4voice_block`].
#[derive(Clone, Copy, Debug)]
pub struct SallenKeyVoiceParams {
    pub morph: f64,
    pub curve: [f64; 2],
    pub t: f64,
    pub k: f64,
    pub gain: f64,
}

/// Runs 4 stereo Sallen-Key filters in lockstep using 8-wide AVX2+FMA (`__m256`).
#[inline]
pub fn sallen_key_4voice_block(
    io: [&mut [[f32; 2]]; 4],
    states: [&mut [[f64; 6]; 2]; 4],
    params: [SallenKeyVoiceParams; 4],
) {
    #[cfg(target_arch = "x86_64")]
    if detect_tier() >= 2 {
        // SAFETY: `detect_tier() >= 2` verified avx2 + fma at runtime.
        unsafe { sallen_key_4voice_block_avx2(io, states, params) };
        return;
    }
    for ((buf, st), p) in io.into_iter().zip(states).zip(params) {
        sallen_key_block_scalar(buf, st, p.morph, p.curve, p.t, p.k, p.gain.max(1e-6));
    }
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2,fma")]
fn sallen_key_4voice_block_avx2(
    mut io: [&mut [[f32; 2]]; 4],
    states: [&mut [[f64; 6]; 2]; 4],
    params: [SallenKeyVoiceParams; 4],
) {
    use std::arch::x86_64::*;

    let n = io.iter().map(|b| b.len()).min().unwrap_or(0);
    let [b0, b1, b2, b3] = &mut io;
    let (Some(io0), Some(io1), Some(io2), Some(io3)) = (
        b0.get_mut(..n),
        b1.get_mut(..n),
        b2.get_mut(..n),
        b3.get_mut(..n),
    ) else {
        return;
    };
    if n == 0 {
        return;
    }
    let c4 = params.map(sallen_key_coeffs);
    let all_lp = c4.iter().all(|c| c[1] == 0.0);
    let c: [__m256; 11] = std::array::from_fn(|k| unsafe {
        std::mem::transmute(std::array::from_fn::<f32, 8, _>(|lane| c4[lane / 2][k]))
    });
    let [mut y1, mut y2, mut s1, mut s2, mut p1, mut p2]: [__m256; 6] =
        std::array::from_fn(|idx| unsafe {
            std::mem::transmute(std::array::from_fn::<f32, 8, _>(|lane| {
                states[lane / 2][lane & 1][idx] as f32
            }))
        });
    let (half, v1, v2c, v4) = (
        _mm256_set1_ps(0.5),
        _mm256_set1_ps(1.0),
        _mm256_set1_ps(2.0),
        _mm256_set1_ps(4.0),
    );
    let (sign_mask, eps1, eps2) = (
        _mm256_set1_ps(-0.0),
        _mm256_set1_ps(2e-3),
        _mm256_set1_ps(1e-4),
    );
    let all_linear = params.iter().all(|p| p.k == 0.0);

    macro_rules! solve8 {
        ($u1:expr, $base2:expr) => {{
            let u1_m_s1 = _mm256_sub_ps($u1, s1);
            let r = _mm256_fmadd_ps(
                c[4],
                _mm256_fmadd_ps(c[4], u1_m_s1, _mm256_sub_ps(s1, $base2)),
                $base2,
            );
            let mut v2 = _mm256_fmadd_ps(half, y2, $base2);
            for iter in 0..9 {
                let q1 = _mm256_fmadd_ps(c[6], _mm256_mul_ps(v2, v2), v1);
                let r0 = _mm256_rcp_ps(q1);
                let inv_q1 = _mm256_mul_ps(r0, _mm256_fnmadd_ps(q1, r0, v2c));
                let g = _mm256_fmsub_ps(_mm256_fnmadd_ps(c[7], inv_q1, c[8]), v2, r);
                let tl3 = _mm256_fnmadd_ps(v4, inv_q1, v1);
                let df = _mm256_fnmadd_ps(c[10], _mm256_mul_ps(tl3, tl3), c[9]);
                let dv = _mm256_mul_ps(g, _mm256_rcp_ps(df));
                v2 = _mm256_sub_ps(v2, dv);
                let tol = if iter == 0 { eps1 } else { eps2 };
                if _mm256_movemask_ps(_mm256_cmp_ps::<_CMP_LT_OQ>(
                    _mm256_andnot_ps(sign_mask, dv),
                    tol,
                )) == 0xFF
                {
                    break;
                }
            }
            let dy = _mm256_sub_ps(v2, $base2);
            y2 = _mm256_add_ps(dy, dy);
            y1 = _mm256_fnmadd_ps(c[5], _mm256_sub_ps(v2, r), _mm256_mul_ps(c[3], u1_m_s1));
            (s1, s2) = (_mm256_add_ps(s1, y1), _mm256_add_ps(s2, y2));
            v2
        }};
    }

    if all_linear {
        for (((f0, f1), f2), f3) in io0.iter_mut().zip(io1).zip(io2).zip(io3) {
            let x: __m256 = unsafe {
                std::mem::transmute([f0[0], f0[1], f1[0], f1[1], f2[0], f2[1], f3[0], f3[1]])
            };
            let (in1, in2) = (_mm256_mul_ps(c[0], x), _mm256_mul_ps(c[1], x));
            let (u1, u2) = (
                _mm256_mul_ps(half, _mm256_add_ps(p1, in1)),
                _mm256_mul_ps(half, _mm256_add_ps(p2, in2)),
            );
            let ny1 = _mm256_mul_ps(c[3], _mm256_sub_ps(u1, s1));
            let ny2 = _mm256_mul_ps(
                c[3],
                _mm256_sub_ps(_mm256_sub_ps(_mm256_fmadd_ps(half, ny1, s1), u2), s2),
            );
            let o1 = _mm256_add_ps(u2, _mm256_fmadd_ps(half, ny2, s2));
            (s1, s2) = (_mm256_add_ps(s1, ny1), _mm256_add_ps(s2, ny2));
            y1 = _mm256_mul_ps(c[3], _mm256_sub_ps(in1, s1));
            y2 = _mm256_mul_ps(
                c[3],
                _mm256_sub_ps(_mm256_sub_ps(_mm256_fmadd_ps(half, y1, s1), in2), s2),
            );
            let o2 = _mm256_add_ps(in2, _mm256_fmadd_ps(half, y2, s2));
            (s1, s2, p1, p2) = (_mm256_add_ps(s1, y1), _mm256_add_ps(s2, y2), in1, in2);
            let o: [f32; 8] =
                unsafe { std::mem::transmute(_mm256_mul_ps(_mm256_add_ps(o1, o2), c[2])) };
            (*f0, *f1, *f2, *f3) = ([o[0], o[1]], [o[2], o[3]], [o[4], o[5]], [o[6], o[7]]);
        }
    } else {
        for (((f0, f1), f2), f3) in io0.iter_mut().zip(io1).zip(io2).zip(io3) {
            let x: __m256 = unsafe {
                std::mem::transmute([f0[0], f0[1], f1[0], f1[1], f2[0], f2[1], f3[0], f3[1]])
            };
            let in1 = _mm256_mul_ps(c[0], x);
            let (o1, o2) = if all_lp {
                let o1 = solve8!(_mm256_mul_ps(half, _mm256_add_ps(p1, in1)), s2);
                let o2 = solve8!(in1, s2);
                p1 = in1;
                (o1, o2)
            } else {
                let in2 = _mm256_mul_ps(c[1], x);
                let o1 = solve8!(
                    _mm256_mul_ps(half, _mm256_add_ps(p1, in1)),
                    _mm256_add_ps(_mm256_mul_ps(half, _mm256_add_ps(p2, in2)), s2)
                );
                let o2 = solve8!(in1, _mm256_add_ps(in2, s2));
                (p1, p2) = (in1, in2);
                (o1, o2)
            };
            let o: [f32; 8] =
                unsafe { std::mem::transmute(_mm256_mul_ps(_mm256_add_ps(o1, o2), c[2])) };
            (*f0, *f1, *f2, *f3) = ([o[0], o[1]], [o[2], o[3]], [o[4], o[5]], [o[6], o[7]]);
        }
        if all_lp {
            p2 = _mm256_setzero_ps();
        }
    }
    let regs: [[f32; 8]; 6] = [y1, y2, s1, s2, p1, p2].map(|r| unsafe { std::mem::transmute(r) });
    for v in 0..4 {
        *states[v] =
            std::array::from_fn(|ch| std::array::from_fn(|i| f64::from(regs[i][v * 2 + ch])));
    }
}

#[allow(clippy::too_many_arguments)]
fn sallen_key_block_scalar(
    io: &mut [[f32; 2]],
    state: &mut [[f64; 6]; 2],
    morph: f64,
    [a, b]: [f64; 2],
    t: f64,
    k: f64,
    gain: f64,
) {
    let (m_lo, m_hi, inv_2gain, c) = (
        morph * gain,
        (morph - 1.0) * gain,
        0.5 / gain,
        1.0 + 0.5 * t,
    );
    if k == 0.0 {
        let tc = t / c;
        for frame in io {
            for ch in 0..2 {
                let x = f64::from(frame[ch]);
                let (in1, in2) = (m_lo * x, m_hi * x);
                let [_, _, ref mut s1, ref mut s2, ref mut p1, ref mut p2] = state[ch];
                let (u1, u2) = (0.5 * (*p1 + in1), 0.5 * (*p2 + in2));
                let ny1a = tc * (u1 - *s1);
                let ny2a = tc * (0.5 * ny1a + *s1 - u2 - *s2);
                let out1 = u2 + 0.5 * ny2a + *s2;
                (*s1, *s2) = (*s1 + ny1a, *s2 + ny2a);
                let ny1b = tc * (in1 - *s1);
                let ny2b = tc * (0.5 * ny1b + *s1 - in2 - *s2);
                let out2 = in2 + 0.5 * ny2b + *s2;
                (*s1, *s2, *p1, *p2) = (*s1 + ny1b, *s2 + ny2b, in1, in2);
                (state[ch][0], state[ch][1]) = (ny1b, ny2b);
                frame[ch] = ((out1 + out2) * inv_2gain) as f32;
            }
        }
        return;
    }
    let (bk, a_div_3, t_half_k, c2, ht) = (b * k, a / 3.0, t * 0.5 * k, c * c, 0.5 * t);
    let t_half_k_ab = t_half_k * a * b;
    let solve = |st: &mut [f64; 6], u1: f64, u2: f64| -> f64 {
        let (base2, u1_m_s1) = (u2 + st[3], u1 - st[2]);
        let s1_m_b2 = st[2] - base2;
        for _ in 0..20 {
            let sum2 = 0.5 * st[1] + base2;
            let u = bk * sum2;
            let u2v = u * u;
            let inv_p = 1.0 / (3.0 * u2v + 9.0);
            let nl = k * sum2 + a_div_3 * u * (u2v + 27.0) * inv_p;
            let tl = (u2v - 9.0) * inv_p;
            let j12 = t_half_k_ab * tl * tl + t_half_k;
            let f1 = c * st[0] + t * (nl - u1_m_s1);
            let f2 = c * st[1] - t * (nl + 0.5 * st[0] + s1_m_b2);
            let inv_det = 1.0 / (c2 - j12);
            let d1 = (f1 * (c - j12) - f2 * j12) * inv_det;
            let d2 = (f2 * c + f1 * ht) * inv_det;
            (st[0], st[1]) = (st[0] - d1, st[1] - d2);
            if d1.abs().max(d2.abs()) < 1e-6 {
                break;
            }
        }
        (st[2], st[3]) = (st[2] + st[0], st[3] + st[1]);
        0.5 * st[1] + base2
    };
    for frame in io {
        for ch in 0..2 {
            let x = f64::from(frame[ch]);
            let (in1, in2) = (m_lo * x, m_hi * x);
            let (u1, u2) = (0.5 * (state[ch][4] + in1), 0.5 * (state[ch][5] + in2));
            let o1 = solve(&mut state[ch], u1, u2);
            let o2 = solve(&mut state[ch], in1, in2);
            (state[ch][4], state[ch][5]) = (in1, in2);
            frame[ch] = ((o1 + o2) * inv_2gain) as f32;
        }
    }
}

// ---------------------------------------------------------------------------
// 2. Huovilainen (4-pole explicit ladder, optional 2x Halfband oversampling)
// ---------------------------------------------------------------------------

/// Runs the Huovilainen 4-pole stereo ladder over `io`, optionally through `halfband`
/// so both the 2× polyphase allpasses and the `__m128` FMA ladder stay inside a
/// single AVX2+FMA loop with zero per-sample boundary crossings.
#[inline]
#[allow(clippy::too_many_arguments)]
pub fn huovilainen_block(
    io: &mut [[f32; 2]],
    state: &mut [[f64; 5]; 2],
    halfband: Option<&mut Halfband>,
    g: f64,
    feedback: f64,
    fat: f64,
    weights: [f64; 5],
    gain: f64,
) {
    #[cfg(target_arch = "x86_64")]
    if detect_tier() >= 2 {
        // SAFETY: `detect_tier() >= 2` verified avx2 + fma at runtime.
        unsafe { huovilainen_block_avx2(io, state, halfband, g, feedback, fat, weights, gain) };
        return;
    }
    huovilainen_block_scalar(io, state, halfband, g, feedback, fat, weights, gain);
}

#[inline(always)]
fn huovilainen_saturate_scalar(u: f64) -> f64 {
    let u2 = u.algebraic_mul(u);
    u.algebraic_mul(u2 + 27.0) / 9.0f64.algebraic_mul(u2).algebraic_add(27.0)
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2,fma")]
#[allow(clippy::too_many_arguments)]
fn huovilainen_block_avx2(
    io: &mut [[f32; 2]],
    state: &mut [[f64; 5]; 2],
    halfband: Option<&mut Halfband>,
    g: f64,
    feedback: f64,
    fat: f64,
    weights: [f64; 5],
    gain: f64,
) {
    use std::arch::x86_64::*;

    let vg1 = _mm_set1_ps((g / 1.3) as f32);
    let vg2 = _mm_set1_ps((0.3 * g / 1.3) as f32);
    let vh = _mm_set1_ps((1.0 - g) as f32);
    let k_val = 4.0 * feedback;
    let vk = _mm_set1_ps(k_val as f32);
    let vlift = _mm_set1_ps(((1.0 + k_val * fat) * gain) as f32);
    let makeup = 1.0 / huovilainen_saturate_scalar(gain).max(1e-9);
    let w = weights.map(|v| (v * makeup) as f32);
    let lp4_only = w[0] == 0.0 && w[1] == 0.0 && w[2] == 0.0 && w[3] == 0.0;
    let v3 = _mm_set1_ps(3.0);
    let v_ninth = _mm_set1_ps(1.0 / 9.0);
    let v_8thirds = _mm_set1_ps(8.0 / 3.0);
    let vw4 = _mm_set1_ps(w[4]);

    let [mut s0, mut s1, mut s2, mut s3, mut s4] = std::array::from_fn(|i| unsafe {
        load_stereo_ps([state[0][i] as f32, state[1][i] as f32])
    });

    macro_rules! run_steps {
        ($lp4:expr, $resonant:expr) => {{
            let mut step = |frame: [f32; 2]| -> [f32; 2] {
                let x = unsafe { load_stereo_ps(frame) };
                // At zero resonance the saturator can run ahead of all four
                // poles. Still store the final tap for the next cutoff edit.
                let u = if $resonant {
                    _mm_fmsub_ps(vlift, x, _mm_mul_ps(vk, s4))
                } else {
                    _mm_mul_ps(vlift, x)
                };
                let inv_q = _mm_rcp_ps(_mm_add_ps(_mm_mul_ps(u, u), v3));
                let t = _mm_mul_ps(u, _mm_fmadd_ps(v_8thirds, inv_q, v_ninth));
                let y0 = _mm_fmadd_ps(t, vg1, s0);
                s0 = _mm_fmadd_ps(vh, y0, _mm_mul_ps(t, vg2));
                let y1 = _mm_fmadd_ps(y0, vg1, s1);
                s1 = _mm_fmadd_ps(vh, y1, _mm_mul_ps(y0, vg2));
                let y2 = _mm_fmadd_ps(y1, vg1, s2);
                s2 = _mm_fmadd_ps(vh, y2, _mm_mul_ps(y1, vg2));
                let y3 = _mm_fmadd_ps(y2, vg1, s3);
                s3 = _mm_fmadd_ps(vh, y3, _mm_mul_ps(y2, vg2));
                s4 = y3;
                let out = if $lp4 {
                    _mm_mul_ps(vw4, y3)
                } else {
                    _mm_fmadd_ps(
                        _mm_set1_ps(w[4]),
                        y3,
                        _mm_fmadd_ps(
                            _mm_set1_ps(w[3]),
                            y2,
                            _mm_fmadd_ps(
                                _mm_set1_ps(w[2]),
                                y1,
                                _mm_fmadd_ps(
                                    _mm_set1_ps(w[1]),
                                    y0,
                                    _mm_mul_ps(_mm_set1_ps(w[0]), t),
                                ),
                            ),
                        ),
                    )
                };
                unsafe { store_stereo_ps(out) }
            };
            match halfband {
                Some(hb) => hb.process(io, &mut step),
                None => io.iter_mut().for_each(|frame| *frame = step(*frame)),
            }
        }};
    }

    match (lp4_only, feedback == 0.0) {
        (true, true) => run_steps!(true, false),
        (false, true) => run_steps!(false, false),
        (true, false) => run_steps!(true, true),
        (false, false) => run_steps!(false, true),
    }

    let a = [s0, s1, s2, s3, s4].map(|v| unsafe { store_stereo_ps(v) });
    *state = std::array::from_fn(|ch| std::array::from_fn(|i| f64::from(a[i][ch])));
}

#[allow(clippy::too_many_arguments)]
fn huovilainen_block_scalar(
    io: &mut [[f32; 2]],
    state: &mut [[f64; 5]; 2],
    halfband: Option<&mut Halfband>,
    g: f64,
    feedback: f64,
    fat: f64,
    weights: [f64; 5],
    gain: f64,
) {
    let (g1, g2, h, k) = (g / 1.3, 0.3 * g / 1.3, 1.0 - g, 4.0 * feedback);
    let lift_in = (1.0 + k * fat) * gain;
    let makeup = 1.0 / huovilainen_saturate_scalar(gain).max(1e-9);
    let w = weights.map(|v| v * makeup);
    let mut st = *state;
    let mut run = |frame: [f32; 2]| {
        std::array::from_fn(|ch| {
            let s = &mut st[ch];
            let t = huovilainen_saturate_scalar(
                lift_in.algebraic_mul(f64::from(frame[ch])) - k.algebraic_mul(s[4]),
            );
            let mut y = t;
            let mut acc = w[0].algebraic_mul(t);
            for i in 0..4 {
                let prev = y;
                y = prev.algebraic_mul(g1).algebraic_add(s[i]);
                s[i] = h.algebraic_mul(y).algebraic_add(prev.algebraic_mul(g2));
                acc = acc.algebraic_add(w[i + 1].algebraic_mul(y));
            }
            s[4] = y;
            acc as f32
        })
    };
    match halfband {
        Some(hb) => hb.process(io, &mut run),
        None => io.iter_mut().for_each(|frame| *frame = run(*frame)),
    }
    *state = st;
}

// ---------------------------------------------------------------------------
// 3. Ladder (ZeroDelay 4-pole stereo trapezoidal ladder with soft clip)
// ---------------------------------------------------------------------------

/// Runs the 4-pole zero-delay stereo ladder over `io`.
#[inline]
#[allow(clippy::too_many_arguments)]
pub fn ladder_block(
    io: &mut [[f32; 2]],
    state: &mut [[f64; 5]; 2],
    a: f64,
    k_in: f64,
    k_held: f64,
    inv_1pgc: f64,
    gcm1: f64,
    gc_r2m1: f64,
    weights: [f64; 5],
    gain: f64,
) {
    #[cfg(target_arch = "x86_64")]
    if detect_tier() >= 2 {
        // SAFETY: `detect_tier() >= 2` verified avx2 + fma at runtime.
        unsafe {
            ladder_block_avx2(
                io, state, a, k_in, k_held, inv_1pgc, gcm1, gc_r2m1, weights, gain,
            );
        }
        return;
    }
    ladder_block_scalar(
        io, state, a, k_in, k_held, inv_1pgc, gcm1, gc_r2m1, weights, gain,
    );
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2,fma")]
#[allow(clippy::too_many_arguments)]
fn ladder_block_avx2(
    io: &mut [[f32; 2]],
    state: &mut [[f64; 5]; 2],
    a: f64,
    k_in: f64,
    k_held: f64,
    inv_1pgc: f64,
    gcm1: f64,
    gc_r2m1: f64,
    weights: [f64; 5],
    gain: f64,
) {
    use std::arch::x86_64::*;

    // Algebraic critical-path compression:
    // 1. Pole: `p = a*x + (1-a)*s` (1 FMA = 4c instead of sub+mul+add = 12c!), `s = 2*p - s` (off path).
    // 2. Feedback: `fb = (1 + gc_r2m1*inv_1pgc)*fb0 + gc_r2m1*(1 - gcm1*inv_1pgc)*sc` (1 FMA!).
    // 3. Held sum: binary tree `(kh3*s0 + kh2*s1) + (kh1*s2 + kh0*s3)` (8c instead of 16c).
    let a2 = a * a;
    let a3 = a2 * a;
    let a4 = a2 * a2;
    let oma = 1.0 - a;
    let va = _mm_set1_ps(a as f32);
    let va2 = _mm_set1_ps(a2 as f32);
    let va3 = _mm_set1_ps(a3 as f32);
    let va4 = _mm_set1_ps(a4 as f32);
    let v_oma = _mm_set1_ps(oma as f32);
    let v2 = _mm_set1_ps(2.0);
    let vgain = _mm_set1_ps(gain as f32);
    let vk_in = _mm_set1_ps(k_in as f32);
    // Since `q3 = oma * held`, `k_held * held = (k_held / oma) * q3` when `oma > 0`.
    let vk_q3 = _mm_set1_ps((if oma > 1e-12 { k_held / oma } else { 0.0 }) as f32);
    let vinv_1pgc = _mm_set1_ps(inv_1pgc as f32);
    let vneg_gcm1_inv = _mm_set1_ps((-gcm1 * inv_1pgc) as f32);
    let vc_fb0 = _mm_set1_ps((1.0 + gc_r2m1 * inv_1pgc) as f32);
    let vc_sc = _mm_set1_ps((gc_r2m1 * (1.0 - gcm1 * inv_1pgc)) as f32);
    let w = weights.map(|v| v as f32);
    let lp4_only = w[0] == 0.0 && w[1] == 0.0 && w[2] == 0.0 && w[3] == 0.0;
    let pos24 = _mm_set1_ps(24.0);
    let neg24 = _mm_set1_ps(-24.0);
    let one = _mm_set1_ps(1.0);
    let inv48 = _mm_set1_ps(1.0 / 48.0);
    let sign_mask = _mm_set1_ps(-0.0);
    let vw4 = _mm_set1_ps(w[4]);

    let [mut s0, mut s1, mut s2, mut s3, mut sc] = std::array::from_fn(|i| unsafe {
        load_stereo_ps([state[0][i] as f32, state[1][i] as f32])
    });

    macro_rules! run_loop {
        ($lp4:expr) => {
            for frame in io.iter_mut() {
                let q0 = _mm_mul_ps(v_oma, s0);
                let q1 = _mm_fmadd_ps(va, q0, _mm_mul_ps(v_oma, s1));
                let q2 = _mm_fmadd_ps(va, q1, _mm_mul_ps(v_oma, s2));
                let q3 = _mm_fmadd_ps(va, q2, _mm_mul_ps(v_oma, s3));
                let inp = _mm_mul_ps(vgain, unsafe { load_stereo_ps(*frame) });
                let fb0 = _mm_fmadd_ps(vk_in, inp, _mm_mul_ps(vk_q3, q3));
                let fb = _mm_fmadd_ps(vc_fb0, fb0, _mm_mul_ps(vc_sc, sc));
                sc = _mm_fmadd_ps(vinv_1pgc, fb0, _mm_mul_ps(vneg_gcm1_inv, sc));

                let raw_v = _mm_sub_ps(inp, fb);
                let vc = _mm_min_ps(_mm_max_ps(raw_v, neg24), pos24);
                let v = _mm_mul_ps(vc, _mm_fnmadd_ps(_mm_andnot_ps(sign_mask, vc), inv48, one));

                // All 4 poles resolve in parallel in 4 cycles instead of 16 serial cycles!
                let p0 = _mm_fmadd_ps(va, v, q0);
                let p1 = _mm_fmadd_ps(va2, v, q1);
                let p2 = _mm_fmadd_ps(va3, v, q2);
                let p3 = _mm_fmadd_ps(va4, v, q3);
                s0 = _mm_fmsub_ps(v2, p0, s0);
                s1 = _mm_fmsub_ps(v2, p1, s1);
                s2 = _mm_fmsub_ps(v2, p2, s2);
                s3 = _mm_fmsub_ps(v2, p3, s3);

                let out = if $lp4 {
                    _mm_mul_ps(vw4, p3)
                } else {
                    _mm_fmadd_ps(
                        _mm_set1_ps(w[4]),
                        p3,
                        _mm_fmadd_ps(
                            _mm_set1_ps(w[3]),
                            p2,
                            _mm_fmadd_ps(
                                _mm_set1_ps(w[2]),
                                p1,
                                _mm_fmadd_ps(
                                    _mm_set1_ps(w[1]),
                                    p0,
                                    _mm_mul_ps(_mm_set1_ps(w[0]), v),
                                ),
                            ),
                        ),
                    )
                };
                *frame = unsafe { store_stereo_ps(out) };
            }
        };
    }

    if lp4_only {
        run_loop!(true);
    } else {
        run_loop!(false);
    }

    let a = [s0, s1, s2, s3, sc].map(|v| unsafe { store_stereo_ps(v) });
    *state = std::array::from_fn(|ch| std::array::from_fn(|i| f64::from(a[i][ch])));
}

#[allow(clippy::too_many_arguments)]
fn ladder_block_scalar(
    io: &mut [[f32; 2]],
    state: &mut [[f64; 5]; 2],
    a: f64,
    k_in: f64,
    k_held: f64,
    inv_1pgc: f64,
    gcm1: f64,
    gc_r2m1: f64,
    w: [f64; 5],
    gain: f64,
) {
    const INV_48: f64 = 1.0 / 48.0;
    let mut st = *state;
    for frame in io {
        for ch in 0..2 {
            let s = &mut st[ch];
            let held = a
                .algebraic_mul(
                    a.algebraic_mul(a.algebraic_mul(s[0]).algebraic_add(s[1]))
                        .algebraic_add(s[2]),
                )
                .algebraic_add(s[3]);
            let inp = gain.algebraic_mul(f64::from(frame[ch]));
            let fb0 = k_in
                .algebraic_mul(inp)
                .algebraic_add(k_held.algebraic_mul(held));
            let low = (fb0 - s[4].algebraic_mul(gcm1)).algebraic_mul(inv_1pgc);
            let fb = (s[4] + low).algebraic_mul(gc_r2m1).algebraic_add(fb0);
            s[4] = low;
            let vc = (inp - fb).clamp(-24.0, 24.0);
            let mut p = vc.algebraic_mul(1.0 - vc.abs().algebraic_mul(INV_48));
            let mut acc = w[0].algebraic_mul(p);
            for i in 0..4 {
                let d = a.algebraic_mul(p - s[i]);
                p = d + s[i];
                s[i] = p + d;
                acc = acc.algebraic_add(w[i + 1].algebraic_mul(p));
            }
            frame[ch] = acc as f32;
        }
    }
    *state = st;
}

// ---------------------------------------------------------------------------
// 4. Cascade (3-stage Chamberlin SVF stereo filter with soft knee)
// ---------------------------------------------------------------------------

/// Coefficients for one stage of [`cascade_block`]: `(g, d, [w_low, w_band, w_high], wet)`.
pub type CascadeCoeffs = (f32, f32, [f32; 3], f32);

/// Runs the 3-stage stereo Chamberlin cascade over `io` in place.
#[inline]
#[allow(clippy::too_many_arguments)]
pub fn cascade_block(
    io: &mut [[f32; 2]],
    sl: &mut [[f32; 2]; 3],
    sr: &mut [[f32; 2]; 3],
    gl: &mut f32,
    gr: &mut f32,
    stages: [CascadeCoeffs; 3],
    gain: f32,
    glide: f32,
    settled: bool,
) {
    #[cfg(target_arch = "x86_64")]
    if detect_tier() >= 2 {
        // SAFETY: `detect_tier() >= 2` verified avx2 + fma at runtime.
        unsafe { cascade_block_avx2(io, sl, sr, gl, gr, stages, gain, glide, settled) };
        return;
    }
    cascade_block_scalar(io, sl, sr, gl, gr, stages, gain, glide, settled);
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2,fma")]
#[allow(clippy::too_many_arguments)]
fn cascade_block_avx2(
    io: &mut [[f32; 2]],
    sl: &mut [[f32; 2]; 3],
    sr: &mut [[f32; 2]; 3],
    gl: &mut f32,
    gr: &mut f32,
    [c0, c1, c2]: [CascadeCoeffs; 3],
    gain: f32,
    glide: f32,
    settled: bool,
) {
    use std::arch::x86_64::*;

    let fold =
        |(g, d, w, wet): CascadeCoeffs| (g, d, [w[0] * wet, w[1] * wet, w[2] * wet], 1.0 - wet);
    let (s0c, s1c, s2c) = (fold(c0), fold(c1), fold(c2));

    let pos4 = _mm_set1_ps(4.0);
    let neg4 = _mm_set1_ps(-4.0);
    let knee_a = _mm_set1_ps(0.06);
    let knee_c = _mm_set1_ps(0.0075);
    let sign_mask = _mm_set1_ps(-0.0);

    let [mut b0, mut b1, mut b2] =
        std::array::from_fn(|i| unsafe { load_stereo_ps([sl[i][0], sr[i][0]]) });
    let [mut l0, mut l1, mut l2] =
        std::array::from_fn(|i| unsafe { load_stereo_ps([sl[i][1], sr[i][1]]) });

    macro_rules! stage_step {
        ($y:expr, $b:expr, $l:expr, $c:expr) => {{
            let (g, d, [w0, w1, w2], dry) = $c;
            let knee = _mm_min_ps(_mm_max_ps($b, neg4), pos4);
            let nl = _mm_fnmadd_ps(_mm_andnot_ps(sign_mask, knee), knee_c, knee_a);
            let hp = _mm_fmadd_ps(
                nl,
                knee,
                _mm_sub_ps($y, _mm_fmadd_ps($b, _mm_set1_ps(d), $l)),
            );
            let vg = _mm_set1_ps(g);
            $b = _mm_fmadd_ps(hp, vg, $b);
            $l = _mm_fmadd_ps($b, vg, $l);
            _mm_fmadd_ps(
                $b,
                _mm_set1_ps(w1),
                _mm_fmadd_ps(
                    hp,
                    _mm_set1_ps(w2),
                    _mm_fmadd_ps($l, _mm_set1_ps(w0), _mm_mul_ps($y, _mm_set1_ps(dry))),
                ),
            )
        }};
    }

    let mut vg = unsafe { load_stereo_ps([*gl, *gr]) };
    if settled {
        for frame in io.iter_mut() {
            let y = unsafe { load_stereo_ps(*frame) };
            let y = stage_step!(y, b0, l0, s0c);
            let y = stage_step!(y, b1, l1, s1c);
            let y = stage_step!(y, b2, l2, s2c);
            *frame = unsafe { store_stereo_ps(_mm_mul_ps(vg, y)) };
        }
    } else {
        let vgain = _mm_set1_ps(gain);
        let vglide = _mm_set1_ps(glide);
        for frame in io.iter_mut() {
            let y = unsafe { load_stereo_ps(*frame) };
            let y = stage_step!(y, b0, l0, s0c);
            let y = stage_step!(y, b1, l1, s1c);
            let y = stage_step!(y, b2, l2, s2c);
            vg = _mm_fmadd_ps(_mm_sub_ps(vgain, vg), vglide, vg);
            *frame = unsafe { store_stereo_ps(_mm_mul_ps(vg, y)) };
        }
        let ga = unsafe { store_stereo_ps(vg) };
        (*gl, *gr) = (ga[0], ga[1]);
    }

    for (i, (b, l)) in [b0, b1, b2].into_iter().zip([l0, l1, l2]).enumerate() {
        let (ba, la) = unsafe { (store_stereo_ps(b), store_stereo_ps(l)) };
        (sl[i], sr[i]) = ([ba[0], la[0]], [ba[1], la[1]]);
    }
}

#[allow(clippy::too_many_arguments)]
fn cascade_block_scalar(
    io: &mut [[f32; 2]],
    sl: &mut [[f32; 2]; 3],
    sr: &mut [[f32; 2]; 3],
    gl: &mut f32,
    gr: &mut f32,
    cs: [CascadeCoeffs; 3],
    gain: f32,
    glide: f32,
    settled: bool,
) {
    #[inline(always)]
    fn step_stage(y: f32, st: &mut [f32; 2], (g, d, w, wet): CascadeCoeffs) -> f32 {
        let [b, l] = *st;
        let knee = b.clamp(-4.0, 4.0);
        let nl = 0.06 - knee.abs().algebraic_mul(0.0075);
        let hp = nl
            .algebraic_mul(knee)
            .algebraic_add(y - b.algebraic_mul(d).algebraic_add(l));
        let b = hp.algebraic_mul(g).algebraic_add(b);
        let l = b.algebraic_mul(g).algebraic_add(l);
        *st = [b, l];
        let mode = b
            .algebraic_mul(w[1])
            .algebraic_add(hp.algebraic_mul(w[2]))
            .algebraic_add(l.algebraic_mul(w[0]));
        y.algebraic_add((mode - y).algebraic_mul(wet))
    }
    for frame in io.iter_mut() {
        let mut yl = frame[0];
        let mut yr = frame[1];
        for i in 0..3 {
            yl = step_stage(yl, &mut sl[i], cs[i]);
            yr = step_stage(yr, &mut sr[i], cs[i]);
        }
        if !settled {
            *gl += (gain - *gl) * glide;
            *gr += (gain - *gr) * glide;
        }
        *frame = [*gl * yl, *gr * yr];
    }
}

// ---------------------------------------------------------------------------
// 5. Rotary (AVX2+FMA settled stereo Doppler delay + LFO phasor + crossover)
// ---------------------------------------------------------------------------

/// Settled block parameters for [`rotary_settled_block`].
#[derive(Clone, Copy, Debug)]
pub struct RotaryBlockParams {
    pub xover_a1: f32,
    pub xover_a2: f32,
    pub xover_a3: f32,
    pub base_frames: f32,
    pub st_sin: f32,
    pub st_cos: f32,
    pub h_depth: f32,
    pub d_depth: f32,
    pub h_am_base: f32,
    pub h_am_mod: f32,
    pub d_am_base: f32,
    pub d_am_mod: f32,
    pub mix: f32,
    pub h_step: f64,
    pub d_step: f64,
}

/// Runs the settled two-rotor rotary speaker block with AVX2+FMA vectorized
/// phasors, register-direct Doppler linear interpolation, and stereo horn LP + AM.
#[inline]
#[allow(clippy::too_many_arguments)]
pub fn rotary_settled_block(
    io: &mut [[f32; 2]],
    horn_buf: &mut [f32],
    drum_buf: &mut [f32],
    delay_write: &mut usize,
    delay_mask: usize,
    xover_st: &mut [f32; 4],
    horn_lp: &mut [f32; 2],
    horn_phase: &mut f64,
    drum_phase: &mut f64,
    p: &RotaryBlockParams,
) -> f32 {
    #[cfg(target_arch = "x86_64")]
    if detect_tier() >= 2 && delay_mask < horn_buf.len() && delay_mask < drum_buf.len() {
        // SAFETY: `detect_tier() >= 2` verified avx2 + fma at runtime.
        return unsafe {
            rotary_settled_avx2(
                io,
                horn_buf,
                drum_buf,
                delay_write,
                delay_mask,
                xover_st,
                horn_lp,
                horn_phase,
                drum_phase,
                p,
            )
        };
    }
    rotary_settled_scalar(
        io,
        horn_buf,
        drum_buf,
        delay_write,
        delay_mask,
        xover_st,
        horn_lp,
        horn_phase,
        drum_phase,
        p,
    )
}

#[inline(always)]
fn rotary_read_lin(buf: &[f32], w: usize, mask: usize, max_d: f32, d: f32) -> f32 {
    let d = d.clamp(0.0, max_d);
    let i = d as usize;
    let a = buf
        .get(w.wrapping_sub(1 + i) & mask)
        .copied()
        .unwrap_or(0.0);
    let b = buf
        .get(w.wrapping_sub(2 + i) & mask)
        .copied()
        .unwrap_or(0.0);
    a.algebraic_add((b.algebraic_sub(a)).algebraic_mul(d - i as f32))
}

#[inline(always)]
fn rotary_xover_lp(x: f32, st: &mut [f32; 4], xa1: f32, xa2: f32, xa3: f32) -> f32 {
    let mut y = x;
    for pair in st.as_chunks_mut::<2>().0 {
        let v3 = y.algebraic_sub(pair[1]);
        let v1 = xa1
            .algebraic_mul(pair[0])
            .algebraic_add(xa2.algebraic_mul(v3));
        y = pair[1]
            .algebraic_add(xa2.algebraic_mul(pair[0]))
            .algebraic_add(xa3.algebraic_mul(v3));
        pair[0] = v1.algebraic_add(v1).algebraic_sub(pair[0]);
        pair[1] = y.algebraic_add(y).algebraic_sub(pair[1]);
    }
    y
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2,fma")]
#[allow(clippy::too_many_arguments)]
fn rotary_settled_avx2(
    io: &mut [[f32; 2]],
    horn_buf: &mut [f32],
    drum_buf: &mut [f32],
    delay_write: &mut usize,
    mask: usize,
    xover_st: &mut [f32; 4],
    horn_lp_ref: &mut [f32; 2],
    horn_phase: &mut f64,
    drum_phase: &mut f64,
    p: &RotaryBlockParams,
) -> f32 {
    use std::arch::x86_64::*;

    const CHUNK: usize = 64;
    let max_d = (mask.saturating_sub(1)) as f32;
    let ((hs_sin, hs_cos), (ds_sin, ds_cos)) = {
        let (a, b) = (std::f64::consts::TAU * p.h_step).sin_cos();
        let (c, d) = (std::f64::consts::TAU * p.d_step).sin_cos();
        ((a as f32, b as f32), (c as f32, d as f32))
    };
    let mut xo = *xover_st;
    let mut hlp = unsafe { load_stereo_ps(*horn_lp_ref) };
    let (v_lp_base, v_lp_mod) = (_mm_set1_ps(0.61), _mm_set1_ps(0.36));
    let (v_h_base, v_h_mod) = (_mm_set1_ps(p.h_am_base), _mm_set1_ps(p.h_am_mod));
    let (v_d_base, v_d_mod) = (_mm_set1_ps(p.d_am_base), _mm_set1_ps(p.d_am_mod));
    let (v_mix, full_wet) = (_mm_set1_ps(p.mix), p.mix == 1.0);
    let (mut w, mut peak) = (*delay_write, 0.0f32);
    if horn_buf.len() <= mask || drum_buf.len() <= mask {
        return 0.0;
    }

    let (mut h_taps, mut d_taps) = ([[0.0f32; 2]; CHUNK], [[0.0f32; 2]; CHUNK]);
    let (mut h_sins, mut d_sins) = ([[0.0f32; 2]; CHUNK], [[0.0f32; 2]; CHUNK]);

    for chunk in io.chunks_mut(CHUNK) {
        let (n, w0) = (chunk.len(), w);
        for frame in chunk.iter() {
            let mono = 0.5f32.algebraic_mul(frame[0].algebraic_add(frame[1]));
            peak = peak.max(mono.abs());
            let low = rotary_xover_lp(mono, &mut xo, p.xover_a1, p.xover_a2, p.xover_a3);
            if let Some(s) = horn_buf.get_mut(w) {
                *s = mono.algebraic_sub(low);
            }
            if let Some(s) = drum_buf.get_mut(w) {
                *s = low;
            }
            w = w.wrapping_add(1) & mask;
        }

        let (h0_s, h0_c) = (std::f64::consts::TAU * (*horn_phase + p.h_step)).sin_cos();
        let (d0_s, d0_c) = (std::f64::consts::TAU * (*drum_phase + p.d_step)).sin_cos();
        let ((mut hs, mut hc), (mut ds, mut dc)) =
            ((h0_s as f32, h0_c as f32), (d0_s as f32, d0_c as f32));
        let mut wr = w0;
        let (Some(ht_s), Some(dt_s), Some(hs_arr), Some(ds_arr)) = (
            h_taps.get_mut(..n),
            d_taps.get_mut(..n),
            h_sins.get_mut(..n),
            d_sins.get_mut(..n),
        ) else {
            continue;
        };
        for (((ht, dt), hso), dso) in ht_s
            .iter_mut()
            .zip(&mut *dt_s)
            .zip(&mut *hs_arr)
            .zip(&mut *ds_arr)
        {
            wr = wr.wrapping_add(1) & mask;
            let tap = |buf: &[f32], d| rotary_read_lin(buf, wr, mask, max_d, d);
            let (hc_c, hs_s) = (hc.algebraic_mul(p.st_cos), hs.algebraic_mul(p.st_sin));
            let (hs_c, hc_s) = (hs.algebraic_mul(p.st_cos), hc.algebraic_mul(p.st_sin));
            let (dc_c, ds_s) = (dc.algebraic_mul(p.st_cos), ds.algebraic_mul(p.st_sin));
            let (ds_c, dc_s) = (ds.algebraic_mul(p.st_cos), dc.algebraic_mul(p.st_sin));
            *hso = [hs_c.algebraic_sub(hc_s), hs_c.algebraic_add(hc_s)];
            *dso = [ds_c.algebraic_add(dc_s), ds_c.algebraic_sub(dc_s)];
            *ht = [
                tap(horn_buf, p.base_frames + p.h_depth * (hc_c + hs_s)),
                tap(horn_buf, p.base_frames + p.h_depth * (hc_c - hs_s)),
            ];
            *dt = [
                tap(drum_buf, p.base_frames + p.d_depth * (dc_c - ds_s)),
                tap(drum_buf, p.base_frames + p.d_depth * (dc_c + ds_s)),
            ];
            (hs, hc) = (hs * hs_cos + hc * hs_sin, hc * hs_cos - hs * hs_sin);
            (ds, dc) = (ds * ds_cos + dc * ds_sin, dc * ds_cos - ds * ds_sin);
        }

        for ((((frame, &ht), &dt), &hsi), &dsi) in chunk
            .iter_mut()
            .zip(ht_s.iter())
            .zip(dt_s.iter())
            .zip(hs_arr.iter())
            .zip(ds_arr.iter())
        {
            let (h_in, d_in) = unsafe { (load_stereo_ps(ht), load_stereo_ps(dt)) };
            let (hs_v, ds_v) = unsafe { (load_stereo_ps(hsi), load_stereo_ps(dsi)) };
            let lp_g = _mm_fmadd_ps(v_lp_mod, hs_v, v_lp_base);
            hlp = _mm_fmadd_ps(_mm_sub_ps(h_in, hlp), lp_g, hlp);
            let h_am = _mm_fmadd_ps(v_h_mod, hs_v, v_h_base);
            let d_am = _mm_fmadd_ps(v_d_mod, ds_v, v_d_base);
            let mut wet = _mm_fmadd_ps(hlp, h_am, _mm_mul_ps(d_in, d_am));
            if !full_wet {
                let dry = unsafe { load_stereo_ps(*frame) };
                wet = _mm_fmadd_ps(_mm_sub_ps(wet, dry), v_mix, dry);
            }
            *frame = unsafe { store_stereo_ps(wet) };
        }

        let lp_a = unsafe { store_stereo_ps(hlp) };
        hlp = unsafe { load_stereo_ps([crate::flush_f32(lp_a[0]), crate::flush_f32(lp_a[1])]) };
        let nf = n as f64;
        *horn_phase = (*horn_phase + p.h_step * nf).rem_euclid(1.0);
        *drum_phase = (*drum_phase + p.d_step * nf).rem_euclid(1.0);
    }

    *xover_st = xo.map(crate::flush_f32);
    *horn_lp_ref = unsafe { store_stereo_ps(hlp) };
    *delay_write = w;
    peak
}

#[allow(clippy::too_many_arguments)]
fn rotary_settled_scalar(
    io: &mut [[f32; 2]],
    horn_buf: &mut [f32],
    drum_buf: &mut [f32],
    delay_write: &mut usize,
    mask: usize,
    xover_st: &mut [f32; 4],
    horn_lp: &mut [f32; 2],
    horn_phase: &mut f64,
    drum_phase: &mut f64,
    p: &RotaryBlockParams,
) -> f32 {
    let max_d = (mask.saturating_sub(1)) as f32;
    let ((hs_sin, hs_cos), (ds_sin, ds_cos)) = {
        let (a, b) = (std::f64::consts::TAU * p.h_step).sin_cos();
        let (c, d) = (std::f64::consts::TAU * p.d_step).sin_cos();
        ((a as f32, b as f32), (c as f32, d as f32))
    };
    let (mut xo, mut hlp, mut w, mut peak) = (*xover_st, *horn_lp, *delay_write, 0.0f32);
    for chunk in io.chunks_mut(256) {
        let (h0_s, h0_c) = (std::f64::consts::TAU * (*horn_phase + p.h_step)).sin_cos();
        let (d0_s, d0_c) = (std::f64::consts::TAU * (*drum_phase + p.d_step)).sin_cos();
        let ((mut hs, mut hc), (mut ds, mut dc)) =
            ((h0_s as f32, h0_c as f32), (d0_s as f32, d0_c as f32));
        for frame in chunk.iter_mut() {
            let [dry_l, dry_r] = *frame;
            let mono = 0.5 * (dry_l + dry_r);
            peak = peak.max(mono.abs());
            let low = rotary_xover_lp(mono, &mut xo, p.xover_a1, p.xover_a2, p.xover_a3);
            if let Some(s) = horn_buf.get_mut(w) {
                *s = mono - low;
            }
            if let Some(s) = drum_buf.get_mut(w) {
                *s = low;
            }
            w = w.wrapping_add(1) & mask;
            let tap = |buf: &[f32], d| rotary_read_lin(buf, w, mask, max_d, d);
            let h_sin = [hs * p.st_cos - hc * p.st_sin, hs * p.st_cos + hc * p.st_sin];
            let d_sin = [ds * p.st_cos + dc * p.st_sin, ds * p.st_cos - dc * p.st_sin];
            let h = [
                tap(
                    horn_buf,
                    p.base_frames + p.h_depth * (hc * p.st_cos + hs * p.st_sin),
                ),
                tap(
                    horn_buf,
                    p.base_frames + p.h_depth * (hc * p.st_cos - hs * p.st_sin),
                ),
            ];
            let d = [
                tap(
                    drum_buf,
                    p.base_frames + p.d_depth * (dc * p.st_cos - ds * p.st_sin),
                ),
                tap(
                    drum_buf,
                    p.base_frames + p.d_depth * (dc * p.st_cos + ds * p.st_sin),
                ),
            ];
            for ch in 0..2 {
                hlp[ch] += (h[ch] - hlp[ch]) * (0.61 + 0.36 * h_sin[ch]);
                let wet = hlp[ch] * (p.h_am_base + p.h_am_mod * h_sin[ch])
                    + d[ch] * (p.d_am_base + p.d_am_mod * d_sin[ch]);
                frame[ch] = frame[ch] + (wet - frame[ch]) * p.mix;
            }
            (hs, hc) = (hs * hs_cos + hc * hs_sin, hc * hs_cos - hs * hs_sin);
            (ds, dc) = (ds * ds_cos + dc * ds_sin, dc * ds_cos - ds * ds_sin);
        }
        hlp = hlp.map(crate::flush_f32);
        let n = chunk.len() as f64;
        *horn_phase = (*horn_phase + p.h_step * n).rem_euclid(1.0);
        *drum_phase = (*drum_phase + p.d_step * n).rem_euclid(1.0);
    }
    *xover_st = xo.map(crate::flush_f32);
    *horn_lp = hlp;
    *delay_write = w;
    peak
}

// ---------------------------------------------------------------------------
// 6. Full-Mode Click-Free 4-Voice AVX2+FMA Cytomic SVF Batching
// ---------------------------------------------------------------------------

/// Filter response mode for [`Svf4FullState`] (`m0*v0 + m1*v1 + m2*v2`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Svf4Mode {
    Low,
    High,
    Band,
    Notch,
    Peak,
    Allpass,
    Bell(f32),
    LowShelf(f32),
    HighShelf(f32),
}

/// 4-voice stereo Cytomic SVF state supporting ALL filter modes, 1-stage (2-pole)
/// and 2-stage (4-pole), and click-free per-sample coefficient interpolation.
#[derive(Clone, Copy, Debug)]
pub struct Svf4FullState {
    pub ic1: [f32; 8],
    pub ic2: [f32; 8],
    pub ic1_b: [f32; 8],
    pub ic2_b: [f32; 8],
    pub a1: [f32; 8],
    pub a2: [f32; 8],
    pub a3: [f32; 8],
    pub m0: [f32; 8],
    pub m1: [f32; 8],
    pub m2: [f32; 8],
    tgt_a1: [f32; 8],
    tgt_a2: [f32; 8],
    tgt_a3: [f32; 8],
    tgt_m0: [f32; 8],
    tgt_m1: [f32; 8],
    tgt_m2: [f32; 8],
    initialized: [bool; 4],
    modulating: bool,
}

impl Default for Svf4FullState {
    fn default() -> Self {
        Self {
            ic1: [0.0; 8],
            ic2: [0.0; 8],
            ic1_b: [0.0; 8],
            ic2_b: [0.0; 8],
            a1: [0.0; 8],
            a2: [0.0; 8],
            a3: [0.0; 8],
            m0: [0.0; 8],
            m1: [0.0; 8],
            m2: [1.0; 8],
            tgt_a1: [0.0; 8],
            tgt_a2: [0.0; 8],
            tgt_a3: [0.0; 8],
            tgt_m0: [0.0; 8],
            tgt_m1: [0.0; 8],
            tgt_m2: [1.0; 8],
            initialized: [false; 4],
            modulating: false,
        }
    }
}

/// Computes Cytomic SVF `(a1, a2, a3, m0, m1, m2)` for any [`Svf4Mode`].
#[inline]
#[must_use]
pub fn cytomic_svf_coeffs(mode: Svf4Mode, hz: f32, k: f32, rate: f32) -> [f32; 6] {
    let base_g = (std::f32::consts::PI * (hz / rate.max(1.0)).clamp(1e-5, 0.49)).tan();
    let k = k.max(1e-4);
    let (g, ke, m0, m1, m2) = match mode {
        Svf4Mode::Low => (base_g, k, 0.0, 0.0, 1.0),
        Svf4Mode::High => (base_g, k, 1.0, -k, -1.0),
        Svf4Mode::Band => (base_g, k, 0.0, 1.0, 0.0),
        Svf4Mode::Notch => (base_g, k, 1.0, -k, 0.0),
        Svf4Mode::Peak => (base_g, k, 1.0, -k, -2.0),
        Svf4Mode::Allpass => (base_g, k, 1.0, -2.0 * k, 0.0),
        Svf4Mode::Bell(a) => {
            let a = a.max(1e-3);
            let ke = k / a;
            (base_g, ke, 1.0, ke * (a * a - 1.0), 0.0)
        }
        Svf4Mode::LowShelf(a) => {
            let a = a.max(1e-3);
            (base_g / a.sqrt(), k, 1.0, k * (a - 1.0), a * a - 1.0)
        }
        Svf4Mode::HighShelf(a) => {
            let a = a.max(1e-3);
            (base_g * a.sqrt(), k, a * a, k * (1.0 - a) * a, 1.0 - a * a)
        }
    };
    let a1 = 1.0 / (1.0 + g * (g + ke));
    let a2 = g * a1;
    [a1, a2, g * a2, m0, m1, m2]
}

impl Svf4FullState {
    #[inline]
    fn coeff_pairs_mut(&mut self) -> [(&mut [f32; 8], &mut [f32; 8]); 6] {
        [
            (&mut self.a1, &mut self.tgt_a1),
            (&mut self.a2, &mut self.tgt_a2),
            (&mut self.a3, &mut self.tgt_a3),
            (&mut self.m0, &mut self.tgt_m0),
            (&mut self.m1, &mut self.tgt_m1),
            (&mut self.m2, &mut self.tgt_m2),
        ]
    }

    /// Sets voice `v` (`0..4`) targets; snaps on first call, smoothly interpolates thereafter.
    pub fn set_voice(&mut self, v: usize, mode: Svf4Mode, hz: f32, k: f32, rate: f32) {
        if v >= 4 {
            return;
        }
        let (c, base, snap) = (
            cytomic_svf_coeffs(mode, hz, k, rate),
            v * 2,
            !self.initialized[v],
        );
        self.initialized[v] = true;
        let mut moved = false;
        for ((cur, t), val) in self.coeff_pairs_mut().into_iter().zip(c) {
            t[base..base + 2].fill(val);
            if snap {
                cur[base..base + 2].fill(val);
            } else if (cur[base] - val).abs() > 1e-7 {
                moved = true;
            }
        }
        self.modulating |= moved;
    }

    /// Sets voice `v` (`0..4`) directly from precomputed `(cur, tgt)` `[a1, a2, a3, m0, m1, m2]`.
    #[inline]
    pub fn set_voice_raw(&mut self, v: usize, cur: [f32; 6], tgt: [f32; 6], ramp: bool) {
        if v >= 4 {
            return;
        }
        let base = v * 2;
        self.initialized[v] = true;
        for ((c_dst, t_dst), (cv, tv)) in self
            .coeff_pairs_mut()
            .into_iter()
            .zip(cur.into_iter().zip(tgt))
        {
            c_dst[base..base + 2].fill(cv);
            t_dst[base..base + 2].fill(tv);
        }
        self.modulating |= ramp;
    }

    pub fn reset(&mut self) {
        (self.ic1, self.ic2, self.ic1_b, self.ic2_b) = ([0.0; 8], [0.0; 8], [0.0; 8], [0.0; 8]);
        (self.a1, self.a2, self.a3) = (self.tgt_a1, self.tgt_a2, self.tgt_a3);
        (self.m0, self.m1, self.m2) = (self.tgt_m0, self.tgt_m1, self.tgt_m2);
        self.modulating = false;
    }
}

/// Processes 4 stereo voice buffers in parallel through a 1-stage or 2-stage
/// full-mode Cytomic SVF using 8-wide AVX2+FMA (steady-state or click-free ramped).
#[inline]
pub fn svf_4voice_full_block<const TWO_STAGE: bool>(
    state: &mut Svf4FullState,
    io: [&mut [[f32; 2]]; 4],
) {
    #[cfg(target_arch = "x86_64")]
    if detect_tier() >= 2 {
        // SAFETY: `detect_tier() >= 2` verified avx2 + fma at runtime.
        unsafe { svf_4voice_full_avx2::<TWO_STAGE>(state, io) };
        return;
    }
    svf_4voice_full_scalar::<TWO_STAGE>(state, io);
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2,fma")]
fn svf_4voice_full_avx2<const TWO_STAGE: bool>(
    state: &mut Svf4FullState,
    mut io: [&mut [[f32; 2]]; 4],
) {
    use std::arch::x86_64::*;

    let n = io.iter().map(|b| b.len()).min().unwrap_or(0);
    let [b0, b1, b2, b3] = &mut io;
    let (Some(s0), Some(s1), Some(s2), Some(s3)) = (
        b0.get_mut(..n),
        b1.get_mut(..n),
        b2.get_mut(..n),
        b3.get_mut(..n),
    ) else {
        return;
    };
    if n == 0 {
        return;
    }

    let (mut ic1, mut ic2): (__m256, __m256) = unsafe {
        (
            std::mem::transmute(state.ic1),
            std::mem::transmute(state.ic2),
        )
    };
    let (mut ic1_b, mut ic2_b): (__m256, __m256) = unsafe {
        (
            std::mem::transmute(state.ic1_b),
            std::mem::transmute(state.ic2_b),
        )
    };
    let (mut a1, mut a2, mut a3): (__m256, __m256, __m256) = unsafe {
        (
            std::mem::transmute(state.a1),
            std::mem::transmute(state.a2),
            std::mem::transmute(state.a3),
        )
    };
    let (mut m0, mut m1, mut m2): (__m256, __m256, __m256) = unsafe {
        (
            std::mem::transmute(state.m0),
            std::mem::transmute(state.m1),
            std::mem::transmute(state.m2),
        )
    };

    macro_rules! svf_step {
        ($vin:expr, $i1:expr, $i2:expr) => {{
            let v3 = _mm256_sub_ps($vin, $i2);
            let v1 = _mm256_fmadd_ps(a1, $i1, _mm256_mul_ps(a2, v3));
            let v2 = _mm256_fmadd_ps(a2, $i1, _mm256_fmadd_ps(a3, v3, $i2));
            $i1 = _mm256_sub_ps(_mm256_add_ps(v1, v1), $i1);
            $i2 = _mm256_sub_ps(_mm256_add_ps(v2, v2), $i2);
            _mm256_fmadd_ps(m0, $vin, _mm256_fmadd_ps(m1, v1, _mm256_mul_ps(m2, v2)))
        }};
    }

    macro_rules! run_loop {
        ($ramp:expr, $da1:expr, $da2:expr, $da3:expr, $dm0:expr, $dm1:expr, $dm2:expr) => {
            for (((f0, f1), f2), f3) in s0
                .iter_mut()
                .zip(s1.iter_mut())
                .zip(s2.iter_mut())
                .zip(s3.iter_mut())
            {
                if $ramp {
                    a1 = _mm256_add_ps(a1, $da1);
                    a2 = _mm256_add_ps(a2, $da2);
                    a3 = _mm256_add_ps(a3, $da3);
                    m0 = _mm256_add_ps(m0, $dm0);
                    m1 = _mm256_add_ps(m1, $dm1);
                    m2 = _mm256_add_ps(m2, $dm2);
                }
                let vin: __m256 = unsafe {
                    std::mem::transmute([f0[0], f0[1], f1[0], f1[1], f2[0], f2[1], f3[0], f3[1]])
                };
                let mut y = svf_step!(vin, ic1, ic2);
                if TWO_STAGE {
                    y = svf_step!(y, ic1_b, ic2_b);
                }
                let o: [f32; 8] = unsafe { std::mem::transmute(y) };
                (*f0, *f1, *f2, *f3) = ([o[0], o[1]], [o[2], o[3]], [o[4], o[5]], [o[6], o[7]]);
            }
        };
    }

    if !state.modulating {
        let z = _mm256_setzero_ps();
        run_loop!(false, z, z, z, z, z, z);
    } else {
        let inv_n = _mm256_set1_ps(1.0 / n as f32);
        let step_v = |t: [f32; 8], c: __m256| {
            _mm256_mul_ps(_mm256_sub_ps(unsafe { std::mem::transmute(t) }, c), inv_n)
        };
        let (da1, da2, da3) = (
            step_v(state.tgt_a1, a1),
            step_v(state.tgt_a2, a2),
            step_v(state.tgt_a3, a3),
        );
        let (dm0, dm1, dm2) = (
            step_v(state.tgt_m0, m0),
            step_v(state.tgt_m1, m1),
            step_v(state.tgt_m2, m2),
        );
        run_loop!(true, da1, da2, da3, dm0, dm1, dm2);
        (state.a1, state.a2, state.a3) = (state.tgt_a1, state.tgt_a2, state.tgt_a3);
        (state.m0, state.m1, state.m2) = (state.tgt_m0, state.tgt_m1, state.tgt_m2);
        state.modulating = false;
    }

    state.ic1 = unsafe { std::mem::transmute(ic1) };
    state.ic2 = unsafe { std::mem::transmute(ic2) };
    if TWO_STAGE {
        state.ic1_b = unsafe { std::mem::transmute(ic1_b) };
        state.ic2_b = unsafe { std::mem::transmute(ic2_b) };
    }
}

fn svf_4voice_full_scalar<const TWO_STAGE: bool>(
    state: &mut Svf4FullState,
    mut io: [&mut [[f32; 2]]; 4],
) {
    let n = io.iter().map(|b| b.len()).min().unwrap_or(0);
    let [b0, b1, b2, b3] = &mut io;
    let (Some(s0), Some(s1), Some(s2), Some(s3)) = (
        b0.get_mut(..n),
        b1.get_mut(..n),
        b2.get_mut(..n),
        b3.get_mut(..n),
    ) else {
        return;
    };
    if n == 0 {
        return;
    }
    let inv_n = 1.0 / n as f32;
    let modulating = state.modulating;
    let diff8 =
        |t: [f32; 8], c: [f32; 8]| std::array::from_fn::<f32, 8, _>(|i| (t[i] - c[i]) * inv_n);
    let d = [
        diff8(state.tgt_a1, state.a1),
        diff8(state.tgt_a2, state.a2),
        diff8(state.tgt_a3, state.a3),
        diff8(state.tgt_m0, state.m0),
        diff8(state.tgt_m1, state.m1),
        diff8(state.tgt_m2, state.m2),
    ];
    let step = |x: f32,
                i1: &mut f32,
                i2: &mut f32,
                a1: f32,
                a2: f32,
                a3: f32,
                m0: f32,
                m1: f32,
                m2: f32| {
        let v3 = x - *i2;
        let v1 = a1 * *i1 + a2 * v3;
        let v2 = *i2 + a2 * *i1 + a3 * v3;
        (*i1, *i2) = (2.0 * v1 - *i1, 2.0 * v2 - *i2);
        m0 * x + m1 * v1 + m2 * v2
    };
    for (((f0, f1), f2), f3) in s0.iter_mut().zip(s1).zip(s2).zip(s3) {
        let inp = [f0[0], f0[1], f1[0], f1[1], f2[0], f2[1], f3[0], f3[1]];
        let mut out = [0.0f32; 8];
        for i in 0..8 {
            if modulating {
                state.a1[i] += d[0][i];
                state.a2[i] += d[1][i];
                state.a3[i] += d[2][i];
                state.m0[i] += d[3][i];
                state.m1[i] += d[4][i];
                state.m2[i] += d[5][i];
            }
            let (a1, a2, a3, m0, m1, m2) = (
                state.a1[i],
                state.a2[i],
                state.a3[i],
                state.m0[i],
                state.m1[i],
                state.m2[i],
            );
            let mut y = step(
                inp[i],
                &mut state.ic1[i],
                &mut state.ic2[i],
                a1,
                a2,
                a3,
                m0,
                m1,
                m2,
            );
            if TWO_STAGE {
                y = step(
                    y,
                    &mut state.ic1_b[i],
                    &mut state.ic2_b[i],
                    a1,
                    a2,
                    a3,
                    m0,
                    m1,
                    m2,
                );
            }
            out[i] = y;
        }
        (*f0, *f1, *f2, *f3) = (
            [out[0], out[1]],
            [out[2], out[3]],
            [out[4], out[5]],
            [out[6], out[7]],
        );
    }
    if modulating {
        (state.a1, state.a2, state.a3) = (state.tgt_a1, state.tgt_a2, state.tgt_a3);
        (state.m0, state.m1, state.m2) = (state.tgt_m0, state.tgt_m1, state.tgt_m2);
        state.modulating = false;
    }
}

// ---------------------------------------------------------------------------
// 7. 8-Voice AVX-512 16-Lane SoA Kernels (SallenKey, SVF LP2, SVF Full)
// ---------------------------------------------------------------------------

/// Runs 8 stereo Sallen-Key filters in lockstep using 16-lane AVX-512 (`__m512`)
/// when available, else 2x 4-voice AVX2.
#[inline]
pub fn sallen_key_8voice_block(
    io: [&mut [[f32; 2]]; 8],
    states: [&mut [[f64; 6]; 2]; 8],
    params: [SallenKeyVoiceParams; 8],
) {
    #[cfg(target_arch = "x86_64")]
    if has_avx512() {
        // SAFETY: `has_avx512()` verified avx512f/vl/dq/bw at runtime.
        unsafe { sallen_key_8voice_block_avx512(io, states, params) };
        return;
    }
    let [b0, b1, b2, b3, b4, b5, b6, b7] = io;
    let [s0, s1, s2, s3, s4, s5, s6, s7] = states;
    sallen_key_4voice_block(
        [b0, b1, b2, b3],
        [s0, s1, s2, s3],
        [params[0], params[1], params[2], params[3]],
    );
    sallen_key_4voice_block(
        [b4, b5, b6, b7],
        [s4, s5, s6, s7],
        [params[4], params[5], params[6], params[7]],
    );
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx512f,avx512vl,avx512dq,avx512bw")]
fn sallen_key_8voice_block_avx512(
    mut io: [&mut [[f32; 2]]; 8],
    states: [&mut [[f64; 6]; 2]; 8],
    params: [SallenKeyVoiceParams; 8],
) {
    use std::arch::x86_64::*;

    let n = io.iter().map(|b| b.len()).min().unwrap_or(0);
    if n == 0 {
        return;
    }
    let c8 = params.map(sallen_key_coeffs);
    let all_lp = c8.iter().all(|c| c[1] == 0.0);
    let c: [__m512; 11] = std::array::from_fn(|k| unsafe {
        std::mem::transmute(std::array::from_fn::<f32, 16, _>(|lane| c8[lane / 2][k]))
    });
    let [mut y1, mut y2, mut s1, mut s2, mut p1, mut p2]: [__m512; 6] =
        std::array::from_fn(|idx| unsafe {
            std::mem::transmute(std::array::from_fn::<f32, 16, _>(|lane| {
                states[lane / 2][lane & 1][idx] as f32
            }))
        });
    let (half, v1, v4) = (
        _mm512_set1_ps(0.5),
        _mm512_set1_ps(1.0),
        _mm512_set1_ps(4.0),
    );
    let (eps1, eps2) = (_mm512_set1_ps(2e-3), _mm512_set1_ps(1e-4));
    let all_linear = params.iter().all(|p| p.k == 0.0);

    macro_rules! solve16 {
        ($u1:expr, $base2:expr) => {{
            let u1_m_s1 = _mm512_sub_ps($u1, s1);
            let r = _mm512_fmadd_ps(
                c[4],
                _mm512_fmadd_ps(c[4], u1_m_s1, _mm512_sub_ps(s1, $base2)),
                $base2,
            );
            let mut v2 = _mm512_fmadd_ps(half, y2, $base2);
            for iter in 0..9 {
                let q1 = _mm512_fmadd_ps(c[6], _mm512_mul_ps(v2, v2), v1);
                let inv_q1 = _mm512_rcp14_ps(q1);
                let g = _mm512_fmsub_ps(_mm512_fnmadd_ps(c[7], inv_q1, c[8]), v2, r);
                let tl3 = _mm512_fnmadd_ps(v4, inv_q1, v1);
                let df = _mm512_fnmadd_ps(c[10], _mm512_mul_ps(tl3, tl3), c[9]);
                let dv = _mm512_mul_ps(g, _mm512_rcp14_ps(df));
                v2 = _mm512_sub_ps(v2, dv);
                let tol = if iter == 0 { eps1 } else { eps2 };
                if _mm512_cmp_ps_mask::<_CMP_LT_OQ>(_mm512_abs_ps(dv), tol) == 0xFFFF {
                    break;
                }
            }
            let dy = _mm512_sub_ps(v2, $base2);
            y2 = _mm512_add_ps(dy, dy);
            y1 = _mm512_fnmadd_ps(c[5], _mm512_sub_ps(v2, r), _mm512_mul_ps(c[3], u1_m_s1));
            (s1, s2) = (_mm512_add_ps(s1, y1), _mm512_add_ps(s2, y2));
            v2
        }};
    }

    let [b0, b1, b2, b3, b4, b5, b6, b7] = &mut io;
    if all_linear {
        for i in 0..n {
            let x: __m512 = unsafe {
                std::mem::transmute([
                    b0[i][0], b0[i][1], b1[i][0], b1[i][1], b2[i][0], b2[i][1], b3[i][0], b3[i][1],
                    b4[i][0], b4[i][1], b5[i][0], b5[i][1], b6[i][0], b6[i][1], b7[i][0], b7[i][1],
                ])
            };
            let (in1, in2) = (_mm512_mul_ps(c[0], x), _mm512_mul_ps(c[1], x));
            let (u1, u2) = (
                _mm512_mul_ps(half, _mm512_add_ps(p1, in1)),
                _mm512_mul_ps(half, _mm512_add_ps(p2, in2)),
            );
            let ny1 = _mm512_mul_ps(c[3], _mm512_sub_ps(u1, s1));
            let ny2 = _mm512_mul_ps(
                c[3],
                _mm512_sub_ps(_mm512_sub_ps(_mm512_fmadd_ps(half, ny1, s1), u2), s2),
            );
            let o1 = _mm512_add_ps(u2, _mm512_fmadd_ps(half, ny2, s2));
            (s1, s2) = (_mm512_add_ps(s1, ny1), _mm512_add_ps(s2, ny2));
            y1 = _mm512_mul_ps(c[3], _mm512_sub_ps(in1, s1));
            y2 = _mm512_mul_ps(
                c[3],
                _mm512_sub_ps(_mm512_sub_ps(_mm512_fmadd_ps(half, y1, s1), in2), s2),
            );
            let o2 = _mm512_add_ps(in2, _mm512_fmadd_ps(half, y2, s2));
            (s1, s2, p1, p2) = (_mm512_add_ps(s1, y1), _mm512_add_ps(s2, y2), in1, in2);
            let o: [f32; 16] =
                unsafe { std::mem::transmute(_mm512_mul_ps(_mm512_add_ps(o1, o2), c[2])) };
            b0[i] = [o[0], o[1]];
            b1[i] = [o[2], o[3]];
            b2[i] = [o[4], o[5]];
            b3[i] = [o[6], o[7]];
            b4[i] = [o[8], o[9]];
            b5[i] = [o[10], o[11]];
            b6[i] = [o[12], o[13]];
            b7[i] = [o[14], o[15]];
        }
    } else {
        for i in 0..n {
            let x: __m512 = unsafe {
                std::mem::transmute([
                    b0[i][0], b0[i][1], b1[i][0], b1[i][1], b2[i][0], b2[i][1], b3[i][0], b3[i][1],
                    b4[i][0], b4[i][1], b5[i][0], b5[i][1], b6[i][0], b6[i][1], b7[i][0], b7[i][1],
                ])
            };
            let in1 = _mm512_mul_ps(c[0], x);
            let (o1, o2) = if all_lp {
                let o1 = solve16!(_mm512_mul_ps(half, _mm512_add_ps(p1, in1)), s2);
                let o2 = solve16!(in1, s2);
                p1 = in1;
                (o1, o2)
            } else {
                let in2 = _mm512_mul_ps(c[1], x);
                let o1 = solve16!(
                    _mm512_mul_ps(half, _mm512_add_ps(p1, in1)),
                    _mm512_add_ps(_mm512_mul_ps(half, _mm512_add_ps(p2, in2)), s2)
                );
                let o2 = solve16!(in1, _mm512_add_ps(in2, s2));
                (p1, p2) = (in1, in2);
                (o1, o2)
            };
            let o: [f32; 16] =
                unsafe { std::mem::transmute(_mm512_mul_ps(_mm512_add_ps(o1, o2), c[2])) };
            b0[i] = [o[0], o[1]];
            b1[i] = [o[2], o[3]];
            b2[i] = [o[4], o[5]];
            b3[i] = [o[6], o[7]];
            b4[i] = [o[8], o[9]];
            b5[i] = [o[10], o[11]];
            b6[i] = [o[12], o[13]];
            b7[i] = [o[14], o[15]];
        }
        if all_lp {
            p2 = _mm512_setzero_ps();
        }
    }

    let out_vecs = [y1, y2, s1, s2, p1, p2];
    for (idx, v) in out_vecs.into_iter().enumerate() {
        let arr: [f32; 16] = unsafe { std::mem::transmute(v) };
        for lane in 0..16 {
            states[lane / 2][lane & 1][idx] = f64::from(arr[lane]);
        }
    }
}

/// 8-voice stereo 2-pole TPT SVF lowpass state (16 lanes).
#[derive(Clone, Copy, Debug, Default)]
pub struct Svf8State {
    pub ic1: [f32; 16],
    pub ic2: [f32; 16],
    pub a1: [f32; 16],
    pub a2: [f32; 16],
    pub a3: [f32; 16],
}

/// Processes 8 stereo voice buffers in parallel through a 2-pole TPT SVF
/// lowpass using 16-lane AVX-512 (`__m512`) when available, else 2x 4-voice AVX2.
#[inline]
pub fn svf_8voice_lp2_block(state: &mut Svf8State, io: [&mut [[f32; 2]]; 8]) {
    #[cfg(target_arch = "x86_64")]
    if has_avx512() {
        // SAFETY: `has_avx512()` verified avx512f/vl/dq/bw at runtime.
        unsafe { svf_8voice_lp2_avx512(state, io) };
        return;
    }
    let [b0, b1, b2, b3, b4, b5, b6, b7] = io;
    let mut lo = Svf4State {
        ic1: std::array::from_fn(|i| state.ic1[i]),
        ic2: std::array::from_fn(|i| state.ic2[i]),
        a1: std::array::from_fn(|i| state.a1[i]),
        a2: std::array::from_fn(|i| state.a2[i]),
        a3: std::array::from_fn(|i| state.a3[i]),
    };
    let mut hi = Svf4State {
        ic1: std::array::from_fn(|i| state.ic1[i + 8]),
        ic2: std::array::from_fn(|i| state.ic2[i + 8]),
        a1: std::array::from_fn(|i| state.a1[i + 8]),
        a2: std::array::from_fn(|i| state.a2[i + 8]),
        a3: std::array::from_fn(|i| state.a3[i + 8]),
    };
    svf_4voice_lp2_block(&mut lo, [b0, b1, b2, b3]);
    svf_4voice_lp2_block(&mut hi, [b4, b5, b6, b7]);
    state.ic1[..8].copy_from_slice(&lo.ic1);
    state.ic1[8..].copy_from_slice(&hi.ic1);
    state.ic2[..8].copy_from_slice(&lo.ic2);
    state.ic2[8..].copy_from_slice(&hi.ic2);
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx512f,avx512vl,avx512dq,avx512bw")]
fn svf_8voice_lp2_avx512(state: &mut Svf8State, mut io: [&mut [[f32; 2]]; 8]) {
    use std::arch::x86_64::{__m512, _mm512_add_ps, _mm512_fmadd_ps, _mm512_mul_ps, _mm512_sub_ps};

    let n = io.iter().map(|b| b.len()).min().unwrap_or(0);
    if n == 0 {
        return;
    }
    let mut ic1: __m512 = unsafe { std::mem::transmute(state.ic1) };
    let mut ic2: __m512 = unsafe { std::mem::transmute(state.ic2) };
    let a1: __m512 = unsafe { std::mem::transmute(state.a1) };
    let a2: __m512 = unsafe { std::mem::transmute(state.a2) };
    let a3: __m512 = unsafe { std::mem::transmute(state.a3) };

    let [b0, b1, b2, b3, b4, b5, b6, b7] = &mut io;
    for i in 0..n {
        let vin: __m512 = unsafe {
            std::mem::transmute([
                b0[i][0], b0[i][1], b1[i][0], b1[i][1], b2[i][0], b2[i][1], b3[i][0], b3[i][1],
                b4[i][0], b4[i][1], b5[i][0], b5[i][1], b6[i][0], b6[i][1], b7[i][0], b7[i][1],
            ])
        };
        let v3 = _mm512_sub_ps(vin, ic2);
        let v1 = _mm512_fmadd_ps(a1, ic1, _mm512_mul_ps(a2, v3));
        let v2 = _mm512_fmadd_ps(a2, ic1, _mm512_fmadd_ps(a3, v3, ic2));
        ic1 = _mm512_sub_ps(_mm512_add_ps(v1, v1), ic1);
        ic2 = _mm512_sub_ps(_mm512_add_ps(v2, v2), ic2);
        let o: [f32; 16] = unsafe { std::mem::transmute(v2) };
        b0[i] = [o[0], o[1]];
        b1[i] = [o[2], o[3]];
        b2[i] = [o[4], o[5]];
        b3[i] = [o[6], o[7]];
        b4[i] = [o[8], o[9]];
        b5[i] = [o[10], o[11]];
        b6[i] = [o[12], o[13]];
        b7[i] = [o[14], o[15]];
    }
    state.ic1 = unsafe { std::mem::transmute(ic1) };
    state.ic2 = unsafe { std::mem::transmute(ic2) };
}

/// 8-voice stereo full-mode Cytomic SVF state (16 lanes) supporting all modes
/// (`Low`, `High`, `Band`, `Notch`), 1-stage or 2-stage, and click-free ramping.
#[derive(Clone, Copy, Debug)]
pub struct Svf8FullState {
    pub ic1: [f32; 16],
    pub ic2: [f32; 16],
    pub ic1_b: [f32; 16],
    pub ic2_b: [f32; 16],
    pub a1: [f32; 16],
    pub a2: [f32; 16],
    pub a3: [f32; 16],
    pub m0: [f32; 16],
    pub m1: [f32; 16],
    pub m2: [f32; 16],
    tgt_a1: [f32; 16],
    tgt_a2: [f32; 16],
    tgt_a3: [f32; 16],
    tgt_m0: [f32; 16],
    tgt_m1: [f32; 16],
    tgt_m2: [f32; 16],
    modulating: bool,
}

impl Default for Svf8FullState {
    fn default() -> Self {
        Self {
            ic1: [0.0; 16],
            ic2: [0.0; 16],
            ic1_b: [0.0; 16],
            ic2_b: [0.0; 16],
            a1: [0.0; 16],
            a2: [0.0; 16],
            a3: [0.0; 16],
            m0: [0.0; 16],
            m1: [0.0; 16],
            m2: [1.0; 16],
            tgt_a1: [0.0; 16],
            tgt_a2: [0.0; 16],
            tgt_a3: [0.0; 16],
            tgt_m0: [0.0; 16],
            tgt_m1: [0.0; 16],
            tgt_m2: [1.0; 16],
            modulating: false,
        }
    }
}

impl Svf8FullState {
    #[inline]
    pub fn set_voice_raw(&mut self, v: usize, cur: [f32; 6], tgt: [f32; 6], ramp: bool) {
        if v >= 8 {
            return;
        }
        let base = v * 2;
        self.a1[base..base + 2].fill(cur[0]);
        self.a2[base..base + 2].fill(cur[1]);
        self.a3[base..base + 2].fill(cur[2]);
        self.m0[base..base + 2].fill(cur[3]);
        self.m1[base..base + 2].fill(cur[4]);
        self.m2[base..base + 2].fill(cur[5]);
        self.tgt_a1[base..base + 2].fill(tgt[0]);
        self.tgt_a2[base..base + 2].fill(tgt[1]);
        self.tgt_a3[base..base + 2].fill(tgt[2]);
        self.tgt_m0[base..base + 2].fill(tgt[3]);
        self.tgt_m1[base..base + 2].fill(tgt[4]);
        self.tgt_m2[base..base + 2].fill(tgt[5]);
        self.modulating |= ramp;
    }
}

/// Processes 8 stereo voice buffers in parallel through a 1-stage or 2-stage
/// full-mode Cytomic SVF using 16-lane AVX-512 when available, else 2x 4-voice AVX2.
#[inline]
pub fn svf_8voice_full_block<const TWO_STAGE: bool>(
    state: &mut Svf8FullState,
    io: [&mut [[f32; 2]]; 8],
) {
    #[cfg(target_arch = "x86_64")]
    if has_avx512() {
        // SAFETY: `has_avx512()` verified avx512f/vl/dq/bw at runtime.
        unsafe { svf_8voice_full_avx512::<TWO_STAGE>(state, io) };
        return;
    }
    let [b0, b1, b2, b3, b4, b5, b6, b7] = io;
    let mut lo = Svf4FullState::default();
    let mut hi = Svf4FullState::default();
    lo.ic1.copy_from_slice(&state.ic1[..8]);
    lo.ic2.copy_from_slice(&state.ic2[..8]);
    lo.ic1_b.copy_from_slice(&state.ic1_b[..8]);
    lo.ic2_b.copy_from_slice(&state.ic2_b[..8]);
    hi.ic1.copy_from_slice(&state.ic1[8..]);
    hi.ic2.copy_from_slice(&state.ic2[8..]);
    hi.ic1_b.copy_from_slice(&state.ic1_b[8..]);
    hi.ic2_b.copy_from_slice(&state.ic2_b[8..]);
    for v in 0..4 {
        let base = v * 2;
        lo.set_voice_raw(
            v,
            [
                state.a1[base],
                state.a2[base],
                state.a3[base],
                state.m0[base],
                state.m1[base],
                state.m2[base],
            ],
            [
                state.tgt_a1[base],
                state.tgt_a2[base],
                state.tgt_a3[base],
                state.tgt_m0[base],
                state.tgt_m1[base],
                state.tgt_m2[base],
            ],
            state.modulating,
        );
        let b2 = (v + 4) * 2;
        hi.set_voice_raw(
            v,
            [
                state.a1[b2],
                state.a2[b2],
                state.a3[b2],
                state.m0[b2],
                state.m1[b2],
                state.m2[b2],
            ],
            [
                state.tgt_a1[b2],
                state.tgt_a2[b2],
                state.tgt_a3[b2],
                state.tgt_m0[b2],
                state.tgt_m1[b2],
                state.tgt_m2[b2],
            ],
            state.modulating,
        );
    }
    svf_4voice_full_block::<TWO_STAGE>(&mut lo, [b0, b1, b2, b3]);
    svf_4voice_full_block::<TWO_STAGE>(&mut hi, [b4, b5, b6, b7]);
    state.ic1[..8].copy_from_slice(&lo.ic1);
    state.ic1[8..].copy_from_slice(&hi.ic1);
    state.ic2[..8].copy_from_slice(&lo.ic2);
    state.ic2[8..].copy_from_slice(&hi.ic2);
    if TWO_STAGE {
        state.ic1_b[..8].copy_from_slice(&lo.ic1_b);
        state.ic1_b[8..].copy_from_slice(&hi.ic1_b);
        state.ic2_b[..8].copy_from_slice(&lo.ic2_b);
        state.ic2_b[8..].copy_from_slice(&hi.ic2_b);
    }
    if state.modulating {
        (state.a1, state.a2, state.a3) = (state.tgt_a1, state.tgt_a2, state.tgt_a3);
        (state.m0, state.m1, state.m2) = (state.tgt_m0, state.tgt_m1, state.tgt_m2);
        state.modulating = false;
    }
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx512f,avx512vl,avx512dq,avx512bw")]
fn svf_8voice_full_avx512<const TWO_STAGE: bool>(
    state: &mut Svf8FullState,
    mut io: [&mut [[f32; 2]]; 8],
) {
    use std::arch::x86_64::*;

    let n = io.iter().map(|b| b.len()).min().unwrap_or(0);
    if n == 0 {
        return;
    }
    let mut ic1: __m512 = unsafe { std::mem::transmute(state.ic1) };
    let mut ic2: __m512 = unsafe { std::mem::transmute(state.ic2) };
    let mut ic1_b: __m512 = unsafe { std::mem::transmute(state.ic1_b) };
    let mut ic2_b: __m512 = unsafe { std::mem::transmute(state.ic2_b) };
    let mut a1: __m512 = unsafe { std::mem::transmute(state.a1) };
    let mut a2: __m512 = unsafe { std::mem::transmute(state.a2) };
    let mut a3: __m512 = unsafe { std::mem::transmute(state.a3) };
    let mut m0: __m512 = unsafe { std::mem::transmute(state.m0) };
    let mut m1: __m512 = unsafe { std::mem::transmute(state.m1) };
    let mut m2: __m512 = unsafe { std::mem::transmute(state.m2) };

    macro_rules! svf_step16 {
        ($vin:expr, $c1:expr, $c2:expr) => {{
            let v3 = _mm512_sub_ps($vin, $c2);
            let v1 = _mm512_fmadd_ps(a1, $c1, _mm512_mul_ps(a2, v3));
            let v2 = _mm512_fmadd_ps(a2, $c1, _mm512_fmadd_ps(a3, v3, $c2));
            $c1 = _mm512_sub_ps(_mm512_add_ps(v1, v1), $c1);
            $c2 = _mm512_sub_ps(_mm512_add_ps(v2, v2), $c2);
            _mm512_fmadd_ps(m0, $vin, _mm512_fmadd_ps(m1, v1, _mm512_mul_ps(m2, v2)))
        }};
    }

    let [b0, b1, b2, b3, b4, b5, b6, b7] = &mut io;
    macro_rules! run_loop16 {
        ($ramp:expr, $da1:expr, $da2:expr, $da3:expr, $dm0:expr, $dm1:expr, $dm2:expr) => {
            for i in 0..n {
                if $ramp {
                    a1 = _mm512_add_ps(a1, $da1);
                    a2 = _mm512_add_ps(a2, $da2);
                    a3 = _mm512_add_ps(a3, $da3);
                    m0 = _mm512_add_ps(m0, $dm0);
                    m1 = _mm512_add_ps(m1, $dm1);
                    m2 = _mm512_add_ps(m2, $dm2);
                }
                let vin: __m512 = unsafe {
                    std::mem::transmute([
                        b0[i][0], b0[i][1], b1[i][0], b1[i][1], b2[i][0], b2[i][1], b3[i][0],
                        b3[i][1], b4[i][0], b4[i][1], b5[i][0], b5[i][1], b6[i][0], b6[i][1],
                        b7[i][0], b7[i][1],
                    ])
                };
                let mut y = svf_step16!(vin, ic1, ic2);
                if TWO_STAGE {
                    y = svf_step16!(y, ic1_b, ic2_b);
                }
                let o: [f32; 16] = unsafe { std::mem::transmute(y) };
                b0[i] = [o[0], o[1]];
                b1[i] = [o[2], o[3]];
                b2[i] = [o[4], o[5]];
                b3[i] = [o[6], o[7]];
                b4[i] = [o[8], o[9]];
                b5[i] = [o[10], o[11]];
                b6[i] = [o[12], o[13]];
                b7[i] = [o[14], o[15]];
            }
        };
    }

    if !state.modulating {
        let z = _mm512_setzero_ps();
        run_loop16!(false, z, z, z, z, z, z);
    } else {
        let inv_n = _mm512_set1_ps(1.0 / n as f32);
        let step_v = |t: [f32; 16], c: __m512| {
            _mm512_mul_ps(_mm512_sub_ps(unsafe { std::mem::transmute(t) }, c), inv_n)
        };
        let (da1, da2, da3) = (
            step_v(state.tgt_a1, a1),
            step_v(state.tgt_a2, a2),
            step_v(state.tgt_a3, a3),
        );
        let (dm0, dm1, dm2) = (
            step_v(state.tgt_m0, m0),
            step_v(state.tgt_m1, m1),
            step_v(state.tgt_m2, m2),
        );
        run_loop16!(true, da1, da2, da3, dm0, dm1, dm2);
        (state.a1, state.a2, state.a3) = (state.tgt_a1, state.tgt_a2, state.tgt_a3);
        (state.m0, state.m1, state.m2) = (state.tgt_m0, state.tgt_m1, state.tgt_m2);
        state.modulating = false;
    }

    state.ic1 = unsafe { std::mem::transmute(ic1) };
    state.ic2 = unsafe { std::mem::transmute(ic2) };
    if TWO_STAGE {
        state.ic1_b = unsafe { std::mem::transmute(ic1_b) };
        state.ic2_b = unsafe { std::mem::transmute(ic2_b) };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn svf4_full_modes_match_scalar_and_interpolate_click_free() {
        let modes = [
            Svf4Mode::Low,
            Svf4Mode::High,
            Svf4Mode::Band,
            Svf4Mode::Notch,
            Svf4Mode::Peak,
            Svf4Mode::Bell(1.4),
            Svf4Mode::LowShelf(1.4),
            Svf4Mode::HighShelf(0.7),
        ];
        let src: Vec<[f32; 2]> = (0..128)
            .map(|i| {
                let t = i as f32 / 48_000.0;
                let v = 0.5 * (std::f32::consts::TAU * 440.0 * t).sin()
                    + 0.3 * (std::f32::consts::TAU * 3200.0 * t).sin();
                [v, v * 0.8]
            })
            .collect();
        for chunk in modes.chunks(4) {
            let (mut st_avx, mut st_sc) = (Svf4FullState::default(), Svf4FullState::default());
            for (v, &m) in chunk.iter().enumerate() {
                st_avx.set_voice(v, m, 800.0 + 300.0 * v as f32, 0.707, 48_000.0);
                st_sc.set_voice(v, m, 800.0 + 300.0 * v as f32, 0.707, 48_000.0);
            }
            let (mut a0, mut a1, mut a2, mut a3) =
                (src.clone(), src.clone(), src.clone(), src.clone());
            let (mut s0, mut s1, mut s2, mut s3) =
                (src.clone(), src.clone(), src.clone(), src.clone());
            svf_4voice_full_block::<false>(&mut st_avx, [&mut a0, &mut a1, &mut a2, &mut a3]);
            svf_4voice_full_scalar::<false>(&mut st_sc, [&mut s0, &mut s1, &mut s2, &mut s3]);
            for (av, sc) in [a0, a1, a2, a3].iter().zip([s0, s1, s2, s3].iter()) {
                let err = av
                    .iter()
                    .zip(sc)
                    .flat_map(|(x, y)| [(x[0] - y[0]).abs(), (x[1] - y[1]).abs()])
                    .fold(0.0f32, f32::max);
                assert!(err < 1e-5, "mode chunk err {err:e}");
            }
        }
        let mut st = Svf4FullState::default();
        for v in 0..4 {
            st.set_voice(v, Svf4Mode::Low, 300.0, 0.3, 48_000.0);
        }
        let (mut b0, mut b1, mut b2, mut b3) = (
            vec![[0.5f32; 2]; 256],
            vec![[0.5f32; 2]; 256],
            vec![[0.5f32; 2]; 256],
            vec![[0.5f32; 2]; 256],
        );
        for blk in 0..4 {
            let hz = 300.0 * 2.0f32.powi(blk);
            for v in 0..4 {
                st.set_voice(v, Svf4Mode::Low, hz, 0.3, 48_000.0);
            }
            let r = blk as usize * 64..(blk as usize + 1) * 64;
            svf_4voice_full_block::<true>(
                &mut st,
                [
                    &mut b0[r.clone()],
                    &mut b1[r.clone()],
                    &mut b2[r.clone()],
                    &mut b3[r],
                ],
            );
        }
        assert!(b0.iter().flatten().all(|v| v.is_finite()));
    }

    #[test]
    fn svf8_lp2_full_and_sallen_key_8voice_match_scalar_oracle() {
        // 1. 8-voice LP2 vs 2x 4-voice scalar oracle
        let mut s8 = Svf8State::default();
        let mut s4a = Svf4State::default();
        let mut s4b = Svf4State::default();
        for v in 0..8 {
            let hz = 400.0 + v as f32 * 550.0;
            let k = 0.25 + v as f32 * 0.2;
            let g = (std::f32::consts::PI * (hz / 48_000.0)).tan();
            let a1 = 1.0 / (1.0 + g * (g + k));
            let a2 = g * a1;
            let a3 = g * a2;
            s8.a1[v * 2..v * 2 + 2].fill(a1);
            s8.a2[v * 2..v * 2 + 2].fill(a2);
            s8.a3[v * 2..v * 2 + 2].fill(a3);
            if v < 4 {
                s4a.set_voice(v, hz, k, 48_000.0);
            } else {
                s4b.set_voice(v - 4, hz, k, 48_000.0);
            }
        }
        let mut bufs8: Vec<Vec<[f32; 2]>> = (0..8)
            .map(|v| {
                (0..128)
                    .map(|i| {
                        let t = (i as f32 + v as f32 * 7.0) * 0.17;
                        [0.6 * t.sin(), 0.5 * (t * 1.31).cos()]
                    })
                    .collect()
            })
            .collect();
        let mut bufs4 = bufs8.clone();
        {
            let [b0, b1, b2, b3, b4, b5, b6, b7] = bufs8.as_mut_slice() else {
                return;
            };
            svf_8voice_lp2_block(&mut s8, [b0, b1, b2, b3, b4, b5, b6, b7]);
        }
        {
            let [b0, b1, b2, b3, b4, b5, b6, b7] = bufs4.as_mut_slice() else {
                return;
            };
            svf_4voice_lp2_scalar(&mut s4a, [b0, b1, b2, b3]);
            svf_4voice_lp2_scalar(&mut s4b, [b4, b5, b6, b7]);
        }
        let lp2_err = bufs8
            .iter()
            .zip(&bufs4)
            .flat_map(|(a, b)| a.iter().zip(b))
            .map(|(x, y)| (x[0] - y[0]).abs().max((x[1] - y[1]).abs()))
            .fold(0.0f32, f32::max);
        assert!(lp2_err < 1e-5, "svf_8voice_lp2 max_err={lp2_err:e}");

        // 2. 8-voice full SVF (mixed Low/High/Band/Notch, steady + ramped, 2-stage) vs scalar oracle
        let modes = [
            Svf4Mode::Low,
            Svf4Mode::High,
            Svf4Mode::Band,
            Svf4Mode::Notch,
            Svf4Mode::Low,
            Svf4Mode::Notch,
            Svf4Mode::Band,
            Svf4Mode::High,
        ];
        let mut f8 = Svf8FullState::default();
        let mut f4a = Svf4FullState::default();
        let mut f4b = Svf4FullState::default();
        for (v, &m) in modes.iter().enumerate() {
            let c0 =
                cytomic_svf_coeffs(m, 500.0 + v as f32 * 300.0, 0.5 + v as f32 * 0.15, 48_000.0);
            let c1 =
                cytomic_svf_coeffs(m, 900.0 + v as f32 * 350.0, 0.4 + v as f32 * 0.1, 48_000.0);
            f8.set_voice_raw(v, c0, c1, true);
            if v < 4 {
                f4a.set_voice_raw(v, c0, c1, true);
            } else {
                f4b.set_voice_raw(v - 4, c0, c1, true);
            }
        }
        let mut full8: Vec<Vec<[f32; 2]>> = (0..8)
            .map(|v| {
                (0..128)
                    .map(|i| {
                        let t = (i as f32 + v as f32 * 5.0) * 0.13;
                        [0.5 * t.sin(), 0.45 * (t * 1.19).cos()]
                    })
                    .collect()
            })
            .collect();
        let mut full4 = full8.clone();
        {
            let [b0, b1, b2, b3, b4, b5, b6, b7] = full8.as_mut_slice() else {
                return;
            };
            svf_8voice_full_block::<true>(&mut f8, [b0, b1, b2, b3, b4, b5, b6, b7]);
        }
        {
            let [b0, b1, b2, b3, b4, b5, b6, b7] = full4.as_mut_slice() else {
                return;
            };
            svf_4voice_full_scalar::<true>(&mut f4a, [b0, b1, b2, b3]);
            svf_4voice_full_scalar::<true>(&mut f4b, [b4, b5, b6, b7]);
        }
        let full_err = full8
            .iter()
            .zip(&full4)
            .flat_map(|(a, b)| a.iter().zip(b))
            .map(|(x, y)| (x[0] - y[0]).abs().max((x[1] - y[1]).abs()))
            .fold(0.0f32, f32::max);
        assert!(full_err < 1e-4, "svf_8voice_full max_err={full_err:e}");

        // 3. 8-voice Sallen-Key (nonlinear & linear) vs scalar f64 oracle
        for nonlinear in [false, true] {
            let params: [SallenKeyVoiceParams; 8] = std::array::from_fn(|v| SallenKeyVoiceParams {
                morph: if v % 2 == 0 { 1.0 } else { 0.65 },
                curve: [2.065_561, 1.749_079],
                t: std::f64::consts::PI * (400.0 + v as f64 * 450.0) / 48_000.0,
                k: if nonlinear {
                    0.2 + v as f64 * 0.04
                } else {
                    0.0
                },
                gain: 1.0 + v as f64 * 0.1,
            });
            let mut st8 = [[[0.0f64; 6]; 2]; 8];
            let mut st_sc = st8;
            let mut sk8: Vec<Vec<[f32; 2]>> = (0..8)
                .map(|v| {
                    (0..128)
                        .map(|i| {
                            let t = (i as f32 + v as f32 * 3.0) * 0.11;
                            [0.4 * t.sin(), 0.35 * (t * 1.27).cos()]
                        })
                        .collect()
                })
                .collect();
            let mut sk_sc = sk8.clone();
            {
                let [b0, b1, b2, b3, b4, b5, b6, b7] = sk8.as_mut_slice() else {
                    return;
                };
                let [s0, s1, s2, s3, s4, s5, s6, s7] = &mut st8;
                sallen_key_8voice_block(
                    [b0, b1, b2, b3, b4, b5, b6, b7],
                    [s0, s1, s2, s3, s4, s5, s6, s7],
                    params,
                );
            }
            for ((buf, st), p) in sk_sc.iter_mut().zip(&mut st_sc).zip(params) {
                sallen_key_block_scalar(buf, st, p.morph, p.curve, p.t, p.k, p.gain);
            }
            let sk_err = sk8
                .iter()
                .zip(&sk_sc)
                .flat_map(|(a, b)| a.iter().zip(b))
                .map(|(x, y)| (x[0] - y[0]).abs().max((x[1] - y[1]).abs()))
                .fold(0.0f32, f32::max);
            assert!(
                sk_err < 1e-4,
                "sallen_key_8voice(nonlinear={nonlinear}) max_err={sk_err:e}"
            );
        }
    }
}
