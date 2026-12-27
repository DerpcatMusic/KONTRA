//! Runtime-dispatched SIMD filter kernels (SallenKey, Huovilainen, Ladder,
//! Cascade, Rotary, SVF), written once per family and compiled for every CPU
//! tier via [`moose_simd::vectorize`] (SSE2, SSE4.2, AVX2+FMA, AVX-512 on
//! x86_64; NEON+FMA on AArch64; scalar elsewhere).

use moose_simd::{Tier, Vectorize, tier, vectorize};

use crate::Halfband;

// ---------------------------------------------------------------------------
// 1. SallenKey (2-pole MS-style Newton-Raphson nonlinear stereo filter)
//    Kept on original AVX2/AVX-512 reciprocal kernels (`_mm_rcp_ps` /
//    `_mm512_rcp14_ps`): exact division exceeds the +5% speed gate (1v/4v)
//    and the -100 dB difference gate (8v).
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
    if tier() >= Tier::Avx2 {
        // SAFETY: `tier() >= Tier::Avx2` verified avx2 + fma at runtime.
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

/// Per-voice parameters for batched [`sallen_key_4voice_block`] and [`sallen_key_8voice_block`].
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
    if tier() >= Tier::Avx2 {
        // SAFETY: `tier() >= Tier::Avx2` verified avx2 + fma at runtime.
        unsafe { sallen_key_4voice_block_avx2(io, states, params) };
        return;
    }
    sallen_key_4voice_block_vec(io, states, params);
}

fn sallen_key_4voice_block_vec(
    io: [&mut [[f32; 2]]; 4],
    states: [&mut [[f64; 6]; 2]; 4],
    params: [SallenKeyVoiceParams; 4],
) {
    struct Work<'a> {
        io: [&'a mut [[f32; 2]]; 4],
        states: [&'a mut [[f64; 6]; 2]; 4],
        params: [SallenKeyVoiceParams; 4],
    }
    impl Vectorize for Work<'_> {
        type Output = ();
        #[inline(always)]
        fn run(self) {
            let n = self.io.iter().map(|b| b.len()).min().unwrap_or(0);
            if n == 0 {
                return;
            }
            let c4 = self.params.map(sallen_key_coeffs);
            let all_lp = c4.iter().all(|c| c[1] == 0.0);
            let all_linear = self.params.iter().all(|p| p.k == 0.0);
            let c: [[f32; 8]; 11] = std::array::from_fn(|k| std::array::from_fn(|l| c4[l / 2][k]));
            let [mut y1, mut y2, mut s1, mut s2, mut p1, mut p2]: [[f32; 8]; 6] =
                std::array::from_fn(|idx| {
                    std::array::from_fn(|l| self.states[l / 2][l & 1][idx] as f32)
                });
            for i in 0..n {
                let x: [f32; 8] = std::array::from_fn(|l| self.io[l / 2][i][l & 1]);
                let in1: [f32; 8] = std::array::from_fn(|l| c[0][l].algebraic_mul(x[l]));
                let in2: [f32; 8] = if all_lp {
                    [0.0; 8]
                } else {
                    std::array::from_fn(|l| c[1][l].algebraic_mul(x[l]))
                };
                let (mut o1, mut o2) = ([0.0f32; 8], [0.0f32; 8]);
                for sub in 0..2 {
                    let u1: [f32; 8] = if sub == 0 {
                        std::array::from_fn(|l| 0.5f32.algebraic_mul(p1[l].algebraic_add(in1[l])))
                    } else {
                        in1
                    };
                    let u2: [f32; 8] = if all_lp {
                        [0.0; 8]
                    } else if sub == 0 {
                        std::array::from_fn(|l| 0.5f32.algebraic_mul(p2[l].algebraic_add(in2[l])))
                    } else {
                        in2
                    };
                    let out = if sub == 0 { &mut o1 } else { &mut o2 };
                    if all_linear {
                        for l in 0..8 {
                            y1[l] = c[3][l].algebraic_mul(u1[l].algebraic_sub(s1[l]));
                            let mid = 0.5f32.algebraic_mul(y1[l]).algebraic_add(s1[l]);
                            y2[l] = c[3][l]
                                .algebraic_mul(mid.algebraic_sub(u2[l]).algebraic_sub(s2[l]));
                            out[l] = u2[l]
                                .algebraic_add(0.5f32.algebraic_mul(y2[l]).algebraic_add(s2[l]));
                            s1[l] = s1[l].algebraic_add(y1[l]);
                            s2[l] = s2[l].algebraic_add(y2[l]);
                        }
                    } else {
                        let base2: [f32; 8] = std::array::from_fn(|l| u2[l].algebraic_add(s2[l]));
                        let u1_m_s1: [f32; 8] = std::array::from_fn(|l| u1[l].algebraic_sub(s1[l]));
                        let r: [f32; 8] = std::array::from_fn(|l| {
                            let inner = c[4][l]
                                .algebraic_mul(u1_m_s1[l])
                                .algebraic_add(s1[l].algebraic_sub(base2[l]));
                            c[4][l].algebraic_mul(inner).algebraic_add(base2[l])
                        });
                        let mut v2: [f32; 8] = std::array::from_fn(|l| {
                            0.5f32.algebraic_mul(y2[l]).algebraic_add(base2[l])
                        });
                        for iter in 0..9 {
                            let tol = if iter == 0 { 2e-3 } else { 1e-4 };
                            let mut max_dv = 0.0f32;
                            for l in 0..8 {
                                let inv_q1 = 1.0
                                    / c[6][l]
                                        .algebraic_mul(v2[l].algebraic_mul(v2[l]))
                                        .algebraic_add(1.0);
                                let g = c[8][l]
                                    .algebraic_sub(c[7][l].algebraic_mul(inv_q1))
                                    .algebraic_mul(v2[l])
                                    .algebraic_sub(r[l]);
                                let tl3 = 1.0f32.algebraic_sub(4.0f32.algebraic_mul(inv_q1));
                                let df = c[9][l]
                                    .algebraic_sub(c[10][l].algebraic_mul(tl3.algebraic_mul(tl3)));
                                let dv = g / df;
                                v2[l] = v2[l].algebraic_sub(dv);
                                max_dv = max_dv.max(dv.abs());
                            }
                            if max_dv < tol {
                                break;
                            }
                        }
                        for l in 0..8 {
                            let dy = v2[l].algebraic_sub(base2[l]);
                            y2[l] = dy.algebraic_add(dy);
                            y1[l] = c[3][l]
                                .algebraic_mul(u1_m_s1[l])
                                .algebraic_sub(c[5][l].algebraic_mul(v2[l].algebraic_sub(r[l])));
                            s1[l] = s1[l].algebraic_add(y1[l]);
                            s2[l] = s2[l].algebraic_add(y2[l]);
                        }
                        *out = v2;
                    }
                }
                (p1, p2) = (in1, in2);
                for v in 0..4 {
                    let (l0, l1) = (v * 2, v * 2 + 1);
                    self.io[v][i] = [
                        o1[l0].algebraic_add(o2[l0]).algebraic_mul(c[2][l0]),
                        o1[l1].algebraic_add(o2[l1]).algebraic_mul(c[2][l1]),
                    ];
                }
            }
            let regs = [y1, y2, s1, s2, p1, p2];
            for v in 0..4 {
                *self.states[v] = std::array::from_fn(|ch| {
                    std::array::from_fn(|idx| f64::from(regs[idx][v * 2 + ch]))
                });
            }
        }
    }
    vectorize(Work { io, states, params });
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

/// Runs 8 stereo Sallen-Key filters in lockstep using 16-lane AVX-512 when
/// available, else 2x 4-voice.
#[inline]
pub fn sallen_key_8voice_block(
    io: [&mut [[f32; 2]]; 8],
    states: [&mut [[f64; 6]; 2]; 8],
    params: [SallenKeyVoiceParams; 8],
) {
    #[cfg(target_arch = "x86_64")]
    if tier() == Tier::Avx512 {
        // SAFETY: `tier() == Tier::Avx512` verified avx512f/vl/dq/bw at runtime.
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

#[inline(always)]
fn huovilainen_saturate_scalar(u: f64) -> f64 {
    let u2 = u.algebraic_mul(u);
    u.algebraic_mul(u2 + 27.0) / 9.0f64.algebraic_mul(u2).algebraic_add(27.0)
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
#[inline]
unsafe fn load_stereo_ps(frame: [f32; 2]) -> std::arch::x86_64::__m128 {
    use std::arch::x86_64::*;
    let bits: u64 = unsafe { std::mem::transmute(frame) };
    _mm_castsi128_ps(_mm_cvtsi64_si128(bits as i64))
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
#[inline]
unsafe fn store_stereo_ps(v: std::arch::x86_64::__m128) -> [f32; 2] {
    use std::arch::x86_64::*;
    let bits = _mm_cvtsi128_si64(_mm_castps_si128(v)) as u64;
    unsafe { std::mem::transmute(bits) }
}

/// Runs the Huovilainen 4-pole stereo ladder over `io`, optionally through `halfband`.
///
/// Kept on the original AVX2 12-bit reciprocal kernel: replacing `_mm_rcp_ps`
/// with exact division exceeds the `-100 dB` difference and `+3%` speed gates.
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
    if tier() >= Tier::Avx2 {
        // SAFETY: `tier() >= Tier::Avx2` verified avx2 + fma at runtime.
        unsafe { huovilainen_block_avx2(io, state, halfband, g, feedback, fat, weights, gain) };
        return;
    }
    huovilainen_block_scalar(io, state, halfband, g, feedback, fat, weights, gain);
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
                Some(hb) => hb.process_in_vectorize(io, &mut step),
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

/// Per-voice parameters for batched 4-voice / 8-voice Huovilainen ladder processing.
#[derive(Clone, Copy, Debug)]
pub struct HuovilainenParams {
    pub g: f64,
    pub feedback: f64,
    pub fat: f64,
    pub weights: [f64; 5],
    pub gain: f64,
}

#[inline(always)]
fn huovilainen_coeffs(p: &HuovilainenParams) -> [f32; 10] {
    let g1 = (p.g / 1.3) as f32;
    let g2 = (0.3 * p.g / 1.3) as f32;
    let h = (1.0 - p.g) as f32;
    let k_val = 4.0 * p.feedback;
    let k = k_val as f32;
    let lift = ((1.0 + k_val * p.fat) * p.gain) as f32;
    let makeup = 1.0 / huovilainen_saturate_scalar(p.gain).max(1e-9);
    let w = p.weights.map(|v| (v * makeup) as f32);
    [g1, g2, h, k, lift, w[0], w[1], w[2], w[3], w[4]]
}

/// Processes 4 independent stereo Huovilainen 4-pole ladder filters in lockstep
/// using 8-lane AVX2+FMA SoA (including lockstep 2x HIIR halfband oversampling).
pub fn huovilainen_4voice_block(
    io: [&mut [[f32; 2]]; 4],
    states: [&mut [[f64; 5]; 2]; 4],
    halfbands: [Option<&mut Halfband>; 4],
    params: &[HuovilainenParams; 4],
) {
    let all_same_len = io.iter().all(|b| b.len() == io[0].len());
    #[cfg(target_arch = "x86_64")]
    if all_same_len && tier() >= Tier::Avx2 {
        let all_hb = halfbands.iter().all(Option::is_some);
        let no_hb = halfbands.iter().all(Option::is_none);
        if all_hb || no_hb {
            let coefs_match = !all_hb || {
                let first = halfbands[0].as_deref().map(|h| h.coefs);
                halfbands
                    .iter()
                    .all(|h| h.as_deref().map(|x| x.coefs) == first)
            };
            if coefs_match {
                // SAFETY: `tier() >= Tier::Avx2` verified avx2 + fma at runtime.
                unsafe { huovilainen_4voice_block_avx2(io, states, halfbands, params) };
                return;
            }
        }
    }
    let _ = all_same_len;
    for (((buf, st), hb), p) in io.into_iter().zip(states).zip(halfbands).zip(params) {
        huovilainen_block(buf, st, hb, p.g, p.feedback, p.fat, p.weights, p.gain);
    }
}

/// Processes 8 independent stereo Huovilainen 4-pole ladder filters in lockstep
/// using 16-lane AVX-512F SoA (or two 4-voice AVX2 passes on AVX2-only CPUs).
pub fn huovilainen_8voice_block(
    io: [&mut [[f32; 2]]; 8],
    states: [&mut [[f64; 5]; 2]; 8],
    halfbands: [Option<&mut Halfband>; 8],
    params: &[HuovilainenParams; 8],
) {
    let all_same_len = io.iter().all(|b| b.len() == io[0].len());
    #[cfg(target_arch = "x86_64")]
    if all_same_len && tier() >= Tier::Avx512 {
        let all_hb = halfbands.iter().all(Option::is_some);
        let no_hb = halfbands.iter().all(Option::is_none);
        if all_hb || no_hb {
            let coefs_match = !all_hb || {
                let first = halfbands[0].as_deref().map(|h| h.coefs);
                halfbands
                    .iter()
                    .all(|h| h.as_deref().map(|x| x.coefs) == first)
            };
            if coefs_match {
                // SAFETY: `tier() >= Tier::Avx512` verified avx512f at runtime.
                unsafe { huovilainen_8voice_block_avx512(io, states, halfbands, params) };
                return;
            }
        }
    }
    let _ = all_same_len;
    let [i0, i1, i2, i3, i4, i5, i6, i7] = io;
    let [s0, s1, s2, s3, s4, s5, s6, s7] = states;
    let [h0, h1, h2, h3, h4, h5, h6, h7] = halfbands;
    let p_lo = [params[0], params[1], params[2], params[3]];
    let p_hi = [params[4], params[5], params[6], params[7]];
    huovilainen_4voice_block([i0, i1, i2, i3], [s0, s1, s2, s3], [h0, h1, h2, h3], &p_lo);
    huovilainen_4voice_block([i4, i5, i6, i7], [s4, s5, s6, s7], [h4, h5, h6, h7], &p_hi);
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2,fma")]
#[allow(
    clippy::indexing_slicing,
    reason = "fixed-length 4-voice SIMD arrays and caller-verified equal slice lengths"
)]
fn huovilainen_4voice_block_avx2(
    mut io: [&mut [[f32; 2]]; 4],
    mut states: [&mut [[f64; 5]; 2]; 4],
    mut halfbands: [Option<&mut Halfband>; 4],
    params: &[HuovilainenParams; 4],
) {
    use std::arch::x86_64::*;

    let n = io[0].len();
    if n == 0 {
        return;
    }
    let c4 = [
        huovilainen_coeffs(&params[0]),
        huovilainen_coeffs(&params[1]),
        huovilainen_coeffs(&params[2]),
        huovilainen_coeffs(&params[3]),
    ];
    let c: [__m256; 10] = std::array::from_fn(|k| unsafe {
        std::mem::transmute(std::array::from_fn::<f32, 8, _>(|lane| c4[lane / 2][k]))
    });
    let [mut s0, mut s1, mut s2, mut s3, mut s4]: [__m256; 5] = std::array::from_fn(|idx| unsafe {
        std::mem::transmute(std::array::from_fn::<f32, 8, _>(|lane| {
            states[lane / 2][lane & 1][idx] as f32
        }))
    });

    let all_lp4 = c4
        .iter()
        .all(|v| v[5] == 0.0 && v[6] == 0.0 && v[7] == 0.0 && v[8] == 0.0);
    let any_resonant = params.iter().any(|p| p.feedback != 0.0);
    let v3 = _mm256_set1_ps(3.0);
    let v_ninth = _mm256_set1_ps(1.0 / 9.0);
    let v_8thirds = _mm256_set1_ps(8.0 / 3.0);
    let half = _mm256_set1_ps(0.5);

    macro_rules! step8 {
        ($x:expr, $lp4:expr, $resonant:expr) => {{
            let u = if $resonant {
                _mm256_fmsub_ps(c[4], $x, _mm256_mul_ps(c[3], s4))
            } else {
                _mm256_mul_ps(c[4], $x)
            };
            let inv_q = _mm256_rcp_ps(_mm256_add_ps(_mm256_mul_ps(u, u), v3));
            let t = _mm256_mul_ps(u, _mm256_fmadd_ps(v_8thirds, inv_q, v_ninth));
            let y0 = _mm256_fmadd_ps(t, c[0], s0);
            s0 = _mm256_fmadd_ps(c[2], y0, _mm256_mul_ps(t, c[1]));
            let y1 = _mm256_fmadd_ps(y0, c[0], s1);
            s1 = _mm256_fmadd_ps(c[2], y1, _mm256_mul_ps(y0, c[1]));
            let y2 = _mm256_fmadd_ps(y1, c[0], s2);
            s2 = _mm256_fmadd_ps(c[2], y2, _mm256_mul_ps(y1, c[1]));
            let y3 = _mm256_fmadd_ps(y2, c[0], s3);
            s3 = _mm256_fmadd_ps(c[2], y3, _mm256_mul_ps(y2, c[1]));
            s4 = y3;
            if $lp4 {
                _mm256_mul_ps(c[9], y3)
            } else {
                _mm256_fmadd_ps(
                    c[9],
                    y3,
                    _mm256_fmadd_ps(
                        c[8],
                        y2,
                        _mm256_fmadd_ps(
                            c[7],
                            y1,
                            _mm256_fmadd_ps(c[6], y0, _mm256_mul_ps(c[5], t)),
                        ),
                    ),
                )
            }
        }};
    }

    let [b0, b1, b2, b3] = &mut io;
    if let [Some(h0), Some(h1), Some(h2), Some(h3)] = &mut halfbands {
        let mut hbs: [&mut Halfband; 4] = [h0, h1, h2, h3];
        let coefs = hbs[0].coefs;
        let ca = [
            _mm256_set1_ps(coefs[0][0]),
            _mm256_set1_ps(coefs[1][0]),
            _mm256_set1_ps(coefs[2][0]),
        ];
        let cb = [
            _mm256_set1_ps(coefs[0][2]),
            _mm256_set1_ps(coefs[1][2]),
            _mm256_set1_ps(coefs[2][2]),
        ];
        let load_hb = |is_down: bool, pair: usize, xy: usize, br_off: usize| -> __m256 {
            unsafe {
                std::mem::transmute(std::array::from_fn::<f32, 8, _>(|lane| {
                    let h = &hbs[lane / 2];
                    let arr = if is_down { &h.down } else { &h.up };
                    arr[pair][xy][br_off + (lane & 1)]
                }))
            }
        };
        let mut ux_a = [
            load_hb(false, 0, 0, 0),
            load_hb(false, 1, 0, 0),
            load_hb(false, 2, 0, 0),
        ];
        let mut uy_a = [
            load_hb(false, 0, 1, 0),
            load_hb(false, 1, 1, 0),
            load_hb(false, 2, 1, 0),
        ];
        let mut ux_b = [
            load_hb(false, 0, 0, 2),
            load_hb(false, 1, 0, 2),
            load_hb(false, 2, 0, 2),
        ];
        let mut uy_b = [
            load_hb(false, 0, 1, 2),
            load_hb(false, 1, 1, 2),
            load_hb(false, 2, 1, 2),
        ];
        let mut dx_a = [
            load_hb(true, 0, 0, 0),
            load_hb(true, 1, 0, 0),
            load_hb(true, 2, 0, 0),
        ];
        let mut dy_a = [
            load_hb(true, 0, 1, 0),
            load_hb(true, 1, 1, 0),
            load_hb(true, 2, 1, 0),
        ];
        let mut dx_b = [
            load_hb(true, 0, 0, 2),
            load_hb(true, 1, 0, 2),
            load_hb(true, 2, 0, 2),
        ];
        let mut dy_b = [
            load_hb(true, 0, 1, 2),
            load_hb(true, 1, 1, 2),
            load_hb(true, 2, 1, 2),
        ];

        macro_rules! ap8 {
            ($v:expr, $c:expr, $x:expr, $y:expr) => {{
                let t = _mm256_fmadd_ps(_mm256_sub_ps($v, $y), $c, $x);
                $x = $v;
                $y = t;
                t
            }};
        }

        macro_rules! run_os8 {
            ($lp4:expr, $res:expr) => {
                for i in 0..n {
                    let x: __m256 = unsafe {
                        std::mem::transmute([
                            b0[i][0], b0[i][1], b1[i][0], b1[i][1], b2[i][0], b2[i][1], b3[i][0],
                            b3[i][1],
                        ])
                    };
                    let mut a = ap8!(x, ca[0], ux_a[0], uy_a[0]);
                    a = ap8!(a, ca[1], ux_a[1], uy_a[1]);
                    a = ap8!(a, ca[2], ux_a[2], uy_a[2]);
                    let mut b = ap8!(x, cb[0], ux_b[0], uy_b[0]);
                    b = ap8!(b, cb[1], ux_b[1], uy_b[1]);
                    b = ap8!(b, cb[2], ux_b[2], uy_b[2]);
                    let sa = step8!(a, $lp4, $res);
                    let sb = step8!(b, $lp4, $res);
                    let mut oa = ap8!(sb, ca[0], dx_a[0], dy_a[0]);
                    oa = ap8!(oa, ca[1], dx_a[1], dy_a[1]);
                    oa = ap8!(oa, ca[2], dx_a[2], dy_a[2]);
                    let mut ob = ap8!(sa, cb[0], dx_b[0], dy_b[0]);
                    ob = ap8!(ob, cb[1], dx_b[1], dy_b[1]);
                    ob = ap8!(ob, cb[2], dx_b[2], dy_b[2]);
                    let o: [f32; 8] =
                        unsafe { std::mem::transmute(_mm256_mul_ps(half, _mm256_add_ps(oa, ob))) };
                    b0[i] = [o[0], o[1]];
                    b1[i] = [o[2], o[3]];
                    b2[i] = [o[4], o[5]];
                    b3[i] = [o[6], o[7]];
                }
            };
        }

        match (all_lp4, any_resonant) {
            (true, false) => run_os8!(true, false),
            (false, false) => run_os8!(false, false),
            (true, true) => run_os8!(true, true),
            (false, true) => run_os8!(false, true),
        }

        for pair in 0..3 {
            let uxa: [f32; 8] = unsafe { std::mem::transmute(ux_a[pair]) };
            let uya: [f32; 8] = unsafe { std::mem::transmute(uy_a[pair]) };
            let uxb: [f32; 8] = unsafe { std::mem::transmute(ux_b[pair]) };
            let uyb: [f32; 8] = unsafe { std::mem::transmute(uy_b[pair]) };
            let dxa: [f32; 8] = unsafe { std::mem::transmute(dx_a[pair]) };
            let dya: [f32; 8] = unsafe { std::mem::transmute(dy_a[pair]) };
            let dxb: [f32; 8] = unsafe { std::mem::transmute(dx_b[pair]) };
            let dyb: [f32; 8] = unsafe { std::mem::transmute(dy_b[pair]) };
            for (v, h) in hbs.iter_mut().enumerate() {
                let l = 2 * v;
                h.up[pair][0] = [uxa[l], uxa[l + 1], uxb[l], uxb[l + 1]];
                h.up[pair][1] = [uya[l], uya[l + 1], uyb[l], uyb[l + 1]];
                h.down[pair][0] = [dxa[l], dxa[l + 1], dxb[l], dxb[l + 1]];
                h.down[pair][1] = [dya[l], dya[l + 1], dyb[l], dyb[l + 1]];
            }
        }
        for h in hbs {
            h.flush_states();
        }
    } else {
        macro_rules! run_plain8 {
            ($lp4:expr, $res:expr) => {
                for i in 0..n {
                    let x: __m256 = unsafe {
                        std::mem::transmute([
                            b0[i][0], b0[i][1], b1[i][0], b1[i][1], b2[i][0], b2[i][1], b3[i][0],
                            b3[i][1],
                        ])
                    };
                    let o: [f32; 8] = unsafe { std::mem::transmute(step8!(x, $lp4, $res)) };
                    b0[i] = [o[0], o[1]];
                    b1[i] = [o[2], o[3]];
                    b2[i] = [o[4], o[5]];
                    b3[i] = [o[6], o[7]];
                }
            };
        }
        match (all_lp4, any_resonant) {
            (true, false) => run_plain8!(true, false),
            (false, false) => run_plain8!(false, false),
            (true, true) => run_plain8!(true, true),
            (false, true) => run_plain8!(false, true),
        }
    }

    let out_s: [[f32; 8]; 5] = [s0, s1, s2, s3, s4].map(|v| unsafe { std::mem::transmute(v) });
    for (v, st) in states.iter_mut().enumerate() {
        for idx in 0..5 {
            st[0][idx] = f64::from(out_s[idx][2 * v]);
            st[1][idx] = f64::from(out_s[idx][2 * v + 1]);
        }
    }
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx512f")]
#[allow(
    clippy::indexing_slicing,
    reason = "fixed-length 8-voice SIMD arrays and caller-verified equal slice lengths"
)]
fn huovilainen_8voice_block_avx512(
    mut io: [&mut [[f32; 2]]; 8],
    mut states: [&mut [[f64; 5]; 2]; 8],
    mut halfbands: [Option<&mut Halfband>; 8],
    params: &[HuovilainenParams; 8],
) {
    use std::arch::x86_64::*;

    let n = io[0].len();
    if n == 0 {
        return;
    }
    let c8: [[f32; 10]; 8] = std::array::from_fn(|v| huovilainen_coeffs(&params[v]));
    let c: [__m512; 10] = std::array::from_fn(|k| unsafe {
        std::mem::transmute(std::array::from_fn::<f32, 16, _>(|lane| c8[lane / 2][k]))
    });
    let [mut s0, mut s1, mut s2, mut s3, mut s4]: [__m512; 5] = std::array::from_fn(|idx| unsafe {
        std::mem::transmute(std::array::from_fn::<f32, 16, _>(|lane| {
            states[lane / 2][lane & 1][idx] as f32
        }))
    });

    let all_lp4 = c8
        .iter()
        .all(|v| v[5] == 0.0 && v[6] == 0.0 && v[7] == 0.0 && v[8] == 0.0);
    let any_resonant = params.iter().any(|p| p.feedback != 0.0);
    let v3 = _mm512_set1_ps(3.0);
    let v_ninth = _mm512_set1_ps(1.0 / 9.0);
    let v_8thirds = _mm512_set1_ps(8.0 / 3.0);
    let half = _mm512_set1_ps(0.5);

    macro_rules! step16 {
        ($x:expr, $lp4:expr, $resonant:expr) => {{
            let u = if $resonant {
                _mm512_fmsub_ps(c[4], $x, _mm512_mul_ps(c[3], s4))
            } else {
                _mm512_mul_ps(c[4], $x)
            };
            let inv_q = _mm512_rcp14_ps(_mm512_add_ps(_mm512_mul_ps(u, u), v3));
            let t = _mm512_mul_ps(u, _mm512_fmadd_ps(v_8thirds, inv_q, v_ninth));
            let y0 = _mm512_fmadd_ps(t, c[0], s0);
            s0 = _mm512_fmadd_ps(c[2], y0, _mm512_mul_ps(t, c[1]));
            let y1 = _mm512_fmadd_ps(y0, c[0], s1);
            s1 = _mm512_fmadd_ps(c[2], y1, _mm512_mul_ps(y0, c[1]));
            let y2 = _mm512_fmadd_ps(y1, c[0], s2);
            s2 = _mm512_fmadd_ps(c[2], y2, _mm512_mul_ps(y1, c[1]));
            let y3 = _mm512_fmadd_ps(y2, c[0], s3);
            s3 = _mm512_fmadd_ps(c[2], y3, _mm512_mul_ps(y2, c[1]));
            s4 = y3;
            if $lp4 {
                _mm512_mul_ps(c[9], y3)
            } else {
                _mm512_fmadd_ps(
                    c[9],
                    y3,
                    _mm512_fmadd_ps(
                        c[8],
                        y2,
                        _mm512_fmadd_ps(
                            c[7],
                            y1,
                            _mm512_fmadd_ps(c[6], y0, _mm512_mul_ps(c[5], t)),
                        ),
                    ),
                )
            }
        }};
    }

    let [b0, b1, b2, b3, b4, b5, b6, b7] = &mut io;
    if let [
        Some(h0),
        Some(h1),
        Some(h2),
        Some(h3),
        Some(h4),
        Some(h5),
        Some(h6),
        Some(h7),
    ] = &mut halfbands
    {
        let mut hbs: [&mut Halfband; 8] = [h0, h1, h2, h3, h4, h5, h6, h7];
        let coefs = hbs[0].coefs;
        let ca = [
            _mm512_set1_ps(coefs[0][0]),
            _mm512_set1_ps(coefs[1][0]),
            _mm512_set1_ps(coefs[2][0]),
        ];
        let cb = [
            _mm512_set1_ps(coefs[0][2]),
            _mm512_set1_ps(coefs[1][2]),
            _mm512_set1_ps(coefs[2][2]),
        ];
        let load_hb = |is_down: bool, pair: usize, xy: usize, br_off: usize| -> __m512 {
            unsafe {
                std::mem::transmute(std::array::from_fn::<f32, 16, _>(|lane| {
                    let h = &hbs[lane / 2];
                    let arr = if is_down { &h.down } else { &h.up };
                    arr[pair][xy][br_off + (lane & 1)]
                }))
            }
        };
        let mut ux_a = [
            load_hb(false, 0, 0, 0),
            load_hb(false, 1, 0, 0),
            load_hb(false, 2, 0, 0),
        ];
        let mut uy_a = [
            load_hb(false, 0, 1, 0),
            load_hb(false, 1, 1, 0),
            load_hb(false, 2, 1, 0),
        ];
        let mut ux_b = [
            load_hb(false, 0, 0, 2),
            load_hb(false, 1, 0, 2),
            load_hb(false, 2, 0, 2),
        ];
        let mut uy_b = [
            load_hb(false, 0, 1, 2),
            load_hb(false, 1, 1, 2),
            load_hb(false, 2, 1, 2),
        ];
        let mut dx_a = [
            load_hb(true, 0, 0, 0),
            load_hb(true, 1, 0, 0),
            load_hb(true, 2, 0, 0),
        ];
        let mut dy_a = [
            load_hb(true, 0, 1, 0),
            load_hb(true, 1, 1, 0),
            load_hb(true, 2, 1, 0),
        ];
        let mut dx_b = [
            load_hb(true, 0, 0, 2),
            load_hb(true, 1, 0, 2),
            load_hb(true, 2, 0, 2),
        ];
        let mut dy_b = [
            load_hb(true, 0, 1, 2),
            load_hb(true, 1, 1, 2),
            load_hb(true, 2, 1, 2),
        ];

        macro_rules! ap16 {
            ($v:expr, $c:expr, $x:expr, $y:expr) => {{
                let t = _mm512_fmadd_ps(_mm512_sub_ps($v, $y), $c, $x);
                $x = $v;
                $y = t;
                t
            }};
        }

        macro_rules! run_os16 {
            ($lp4:expr, $res:expr) => {
                for i in 0..n {
                    let x: __m512 = unsafe {
                        std::mem::transmute([
                            b0[i][0], b0[i][1], b1[i][0], b1[i][1], b2[i][0], b2[i][1], b3[i][0],
                            b3[i][1], b4[i][0], b4[i][1], b5[i][0], b5[i][1], b6[i][0], b6[i][1],
                            b7[i][0], b7[i][1],
                        ])
                    };
                    let mut a = ap16!(x, ca[0], ux_a[0], uy_a[0]);
                    a = ap16!(a, ca[1], ux_a[1], uy_a[1]);
                    a = ap16!(a, ca[2], ux_a[2], uy_a[2]);
                    let mut b = ap16!(x, cb[0], ux_b[0], uy_b[0]);
                    b = ap16!(b, cb[1], ux_b[1], uy_b[1]);
                    b = ap16!(b, cb[2], ux_b[2], uy_b[2]);
                    let sa = step16!(a, $lp4, $res);
                    let sb = step16!(b, $lp4, $res);
                    let mut oa = ap16!(sb, ca[0], dx_a[0], dy_a[0]);
                    oa = ap16!(oa, ca[1], dx_a[1], dy_a[1]);
                    oa = ap16!(oa, ca[2], dx_a[2], dy_a[2]);
                    let mut ob = ap16!(sa, cb[0], dx_b[0], dy_b[0]);
                    ob = ap16!(ob, cb[1], dx_b[1], dy_b[1]);
                    ob = ap16!(ob, cb[2], dx_b[2], dy_b[2]);
                    let o: [f32; 16] =
                        unsafe { std::mem::transmute(_mm512_mul_ps(half, _mm512_add_ps(oa, ob))) };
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

        match (all_lp4, any_resonant) {
            (true, false) => run_os16!(true, false),
            (false, false) => run_os16!(false, false),
            (true, true) => run_os16!(true, true),
            (false, true) => run_os16!(false, true),
        }

        for pair in 0..3 {
            let uxa: [f32; 16] = unsafe { std::mem::transmute(ux_a[pair]) };
            let uya: [f32; 16] = unsafe { std::mem::transmute(uy_a[pair]) };
            let uxb: [f32; 16] = unsafe { std::mem::transmute(ux_b[pair]) };
            let uyb: [f32; 16] = unsafe { std::mem::transmute(uy_b[pair]) };
            let dxa: [f32; 16] = unsafe { std::mem::transmute(dx_a[pair]) };
            let dya: [f32; 16] = unsafe { std::mem::transmute(dy_a[pair]) };
            let dxb: [f32; 16] = unsafe { std::mem::transmute(dx_b[pair]) };
            let dyb: [f32; 16] = unsafe { std::mem::transmute(dy_b[pair]) };
            for (v, h) in hbs.iter_mut().enumerate() {
                let l = 2 * v;
                h.up[pair][0] = [uxa[l], uxa[l + 1], uxb[l], uxb[l + 1]];
                h.up[pair][1] = [uya[l], uya[l + 1], uyb[l], uyb[l + 1]];
                h.down[pair][0] = [dxa[l], dxa[l + 1], dxb[l], dxb[l + 1]];
                h.down[pair][1] = [dya[l], dya[l + 1], dyb[l], dyb[l + 1]];
            }
        }
        for h in hbs {
            h.flush_states();
        }
    } else {
        macro_rules! run_plain16 {
            ($lp4:expr, $res:expr) => {
                for i in 0..n {
                    let x: __m512 = unsafe {
                        std::mem::transmute([
                            b0[i][0], b0[i][1], b1[i][0], b1[i][1], b2[i][0], b2[i][1], b3[i][0],
                            b3[i][1], b4[i][0], b4[i][1], b5[i][0], b5[i][1], b6[i][0], b6[i][1],
                            b7[i][0], b7[i][1],
                        ])
                    };
                    let o: [f32; 16] = unsafe { std::mem::transmute(step16!(x, $lp4, $res)) };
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
        match (all_lp4, any_resonant) {
            (true, false) => run_plain16!(true, false),
            (false, false) => run_plain16!(false, false),
            (true, true) => run_plain16!(true, true),
            (false, true) => run_plain16!(false, true),
        }
    }

    let out_s: [[f32; 16]; 5] = [s0, s1, s2, s3, s4].map(|v| unsafe { std::mem::transmute(v) });
    for (v, st) in states.iter_mut().enumerate() {
        for idx in 0..5 {
            st[0][idx] = f64::from(out_s[idx][2 * v]);
            st[1][idx] = f64::from(out_s[idx][2 * v + 1]);
        }
    }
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
    struct Work<'a> {
        io: &'a mut [[f32; 2]],
        state: &'a mut [[f64; 5]; 2],
        halfband: Option<&'a mut Halfband>,
        g: f64,
        feedback: f64,
        fat: f64,
        weights: [f64; 5],
        gain: f64,
    }
    impl Vectorize for Work<'_> {
        type Output = ();
        #[inline(always)]
        fn run(self) {
            let (g1, g2, h) = (
                (self.g / 1.3) as f32,
                (0.3 * self.g / 1.3) as f32,
                (1.0 - self.g) as f32,
            );
            let k_val = 4.0 * self.feedback;
            let k = k_val as f32;
            let lift_in = ((1.0 + k_val * self.fat) * self.gain) as f32;
            let makeup = 1.0 / huovilainen_saturate_scalar(self.gain).max(1e-9);
            let w = self.weights.map(|v| (v * makeup) as f32);
            let mut st: [[f32; 2]; 5] =
                std::array::from_fn(|i| [self.state[0][i] as f32, self.state[1][i] as f32]);
            let mut step = |frame: [f32; 2]| -> [f32; 2] {
                let mut out = [0.0f32; 2];
                for ch in 0..2 {
                    let u = lift_in
                        .algebraic_mul(frame[ch])
                        .algebraic_sub(k.algebraic_mul(st[4][ch]));
                    let inv_q = 1.0 / u.algebraic_mul(u).algebraic_add(3.0);
                    let t = u.algebraic_mul(
                        (8.0f32 / 3.0).algebraic_mul(inv_q).algebraic_add(1.0 / 9.0),
                    );
                    let mut y = t;
                    let mut acc = w[0].algebraic_mul(t);
                    for i in 0..4 {
                        let prev = y;
                        y = prev.algebraic_mul(g1).algebraic_add(st[i][ch]);
                        st[i][ch] = h.algebraic_mul(y).algebraic_add(prev.algebraic_mul(g2));
                        acc = acc.algebraic_add(w[i + 1].algebraic_mul(y));
                    }
                    st[4][ch] = y;
                    out[ch] = acc;
                }
                out
            };
            match self.halfband {
                Some(hb) => hb.process_in_vectorize(self.io, &mut step),
                None => self.io.iter_mut().for_each(|frame| *frame = step(*frame)),
            }
            *self.state = std::array::from_fn(|ch| std::array::from_fn(|i| f64::from(st[i][ch])));
        }
    }
    vectorize(Work {
        io,
        state,
        halfband,
        g,
        feedback,
        fat,
        weights,
        gain,
    });
}

// ---------------------------------------------------------------------------
// 3. Ladder (ZeroDelay 4-pole stereo trapezoidal ladder with soft clip)
//    Kept on original AVX2 kernel: 2-channel scalar SLP exceeds the +5% speed
//    gate against hand-packed `__m128` FMA pole updates.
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
    if tier() >= Tier::Avx2 {
        // SAFETY: `tier() >= Tier::Avx2` verified avx2 + fma at runtime.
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
    struct Work<'a> {
        io: &'a mut [[f32; 2]],
        state: &'a mut [[f64; 5]; 2],
        a: f64,
        k_in: f64,
        k_held: f64,
        inv_1pgc: f64,
        gcm1: f64,
        gc_r2m1: f64,
        w: [f64; 5],
        gain: f64,
    }
    impl Vectorize for Work<'_> {
        type Output = ();
        #[inline(always)]
        fn run(self) {
            const INV_48: f64 = 1.0 / 48.0;
            let mut st: [[f64; 2]; 5] =
                std::array::from_fn(|i| [self.state[0][i], self.state[1][i]]);
            for frame in self.io.iter_mut() {
                let mut out = [0.0f32; 2];
                for ch in 0..2 {
                    let held = self
                        .a
                        .algebraic_mul(
                            self.a
                                .algebraic_mul(
                                    self.a.algebraic_mul(st[0][ch]).algebraic_add(st[1][ch]),
                                )
                                .algebraic_add(st[2][ch]),
                        )
                        .algebraic_add(st[3][ch]);
                    let inp = self.gain.algebraic_mul(f64::from(frame[ch]));
                    let fb0 = self
                        .k_in
                        .algebraic_mul(inp)
                        .algebraic_add(self.k_held.algebraic_mul(held));
                    let low = fb0
                        .algebraic_sub(st[4][ch].algebraic_mul(self.gcm1))
                        .algebraic_mul(self.inv_1pgc);
                    let fb = st[4][ch]
                        .algebraic_add(low)
                        .algebraic_mul(self.gc_r2m1)
                        .algebraic_add(fb0);
                    st[4][ch] = low;
                    let vc = inp.algebraic_sub(fb).clamp(-24.0, 24.0);
                    let mut p =
                        vc.algebraic_mul(1.0f64.algebraic_sub(vc.abs().algebraic_mul(INV_48)));
                    let mut acc = self.w[0].algebraic_mul(p);
                    for i in 0..4 {
                        let d = self.a.algebraic_mul(p.algebraic_sub(st[i][ch]));
                        p = d.algebraic_add(st[i][ch]);
                        st[i][ch] = p.algebraic_add(d);
                        acc = acc.algebraic_add(self.w[i + 1].algebraic_mul(p));
                    }
                    out[ch] = acc as f32;
                }
                *frame = out;
            }
            *self.state = std::array::from_fn(|ch| std::array::from_fn(|i| st[i][ch]));
        }
    }
    vectorize(Work {
        io,
        state,
        a,
        k_in,
        k_held,
        inv_1pgc,
        gcm1,
        gc_r2m1,
        w,
        gain,
    });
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
    struct Work<'a> {
        io: &'a mut [[f32; 2]],
        sl: &'a mut [[f32; 2]; 3],
        sr: &'a mut [[f32; 2]; 3],
        gl: &'a mut f32,
        gr: &'a mut f32,
        stages: [CascadeCoeffs; 3],
        gain: f32,
        glide: f32,
        settled: bool,
    }
    impl Vectorize for Work<'_> {
        type Output = ();
        #[inline(always)]
        fn run(self) {
            let fold = |(g, d, w, wet): CascadeCoeffs| {
                (g, d, [w[0] * wet, w[1] * wet, w[2] * wet], 1.0 - wet)
            };
            let [c0, c1, c2] = self.stages;
            let (s0c, s1c, s2c) = (fold(c0), fold(c1), fold(c2));

            let mut b0 = [self.sl[0][0], self.sr[0][0]];
            let mut b1 = [self.sl[1][0], self.sr[1][0]];
            let mut b2 = [self.sl[2][0], self.sr[2][0]];
            let mut l0 = [self.sl[0][1], self.sr[0][1]];
            let mut l1 = [self.sl[1][1], self.sr[1][1]];
            let mut l2 = [self.sl[2][1], self.sr[2][1]];

            #[inline(always)]
            fn stage_step(
                y: [f32; 2],
                b: &mut [f32; 2],
                l: &mut [f32; 2],
                (g, d, [w0, w1, w2], dry): (f32, f32, [f32; 3], f32),
            ) -> [f32; 2] {
                let mut out = [0.0f32; 2];
                for ch in 0..2 {
                    let k_lo = if b[ch] > -4.0 { b[ch] } else { -4.0 };
                    let knee = if k_lo < 4.0 { k_lo } else { 4.0 };
                    let nl = 0.06f32.algebraic_sub(knee.abs().algebraic_mul(0.0075));
                    let hp = nl.algebraic_mul(knee).algebraic_add(
                        y[ch].algebraic_sub(b[ch].algebraic_mul(d).algebraic_add(l[ch])),
                    );
                    b[ch] = hp.algebraic_mul(g).algebraic_add(b[ch]);
                    l[ch] = b[ch].algebraic_mul(g).algebraic_add(l[ch]);
                    out[ch] = b[ch].algebraic_mul(w1).algebraic_add(
                        hp.algebraic_mul(w2).algebraic_add(
                            l[ch]
                                .algebraic_mul(w0)
                                .algebraic_add(y[ch].algebraic_mul(dry)),
                        ),
                    );
                }
                out
            }

            let mut vg = [*self.gl, *self.gr];
            if self.settled {
                for frame in self.io.iter_mut() {
                    let y = stage_step(*frame, &mut b0, &mut l0, s0c);
                    let y = stage_step(y, &mut b1, &mut l1, s1c);
                    let y = stage_step(y, &mut b2, &mut l2, s2c);
                    *frame = [vg[0].algebraic_mul(y[0]), vg[1].algebraic_mul(y[1])];
                }
            } else {
                for frame in self.io.iter_mut() {
                    let y = stage_step(*frame, &mut b0, &mut l0, s0c);
                    let y = stage_step(y, &mut b1, &mut l1, s1c);
                    let y = stage_step(y, &mut b2, &mut l2, s2c);
                    for ch in 0..2 {
                        vg[ch] = self
                            .gain
                            .algebraic_sub(vg[ch])
                            .algebraic_mul(self.glide)
                            .algebraic_add(vg[ch]);
                    }
                    *frame = [vg[0].algebraic_mul(y[0]), vg[1].algebraic_mul(y[1])];
                }
                (*self.gl, *self.gr) = (vg[0], vg[1]);
            }

            for (i, (b, l)) in [b0, b1, b2].into_iter().zip([l0, l1, l2]).enumerate() {
                (self.sl[i], self.sr[i]) = ([b[0], l[0]], [b[1], l[1]]);
            }
        }
    }
    vectorize(Work {
        io,
        sl,
        sr,
        gl,
        gr,
        stages,
        gain,
        glide,
        settled,
    });
}

// ---------------------------------------------------------------------------
// 5. Rotary (settled stereo Doppler delay + LFO phasor + crossover)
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

/// Runs the settled two-rotor rotary speaker block with vectorized phasors,
/// Doppler linear interpolation, and stereo horn LP + AM.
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
    struct Work<'a> {
        io: &'a mut [[f32; 2]],
        horn_buf: &'a mut [f32],
        drum_buf: &'a mut [f32],
        delay_write: &'a mut usize,
        mask: usize,
        xover_st: &'a mut [f32; 4],
        horn_lp: &'a mut [f32; 2],
        horn_phase: &'a mut f64,
        drum_phase: &'a mut f64,
        p: &'a RotaryBlockParams,
    }
    impl Vectorize for Work<'_> {
        type Output = f32;
        #[inline(always)]
        fn run(self) -> f32 {
            const CHUNK: usize = 64;
            let p = self.p;
            let mask = self.mask;
            let max_d = (mask.saturating_sub(1)) as f32;
            let ((hs_sin, hs_cos), (ds_sin, ds_cos)) = {
                let (a, b) = (std::f64::consts::TAU * p.h_step).sin_cos();
                let (c, d) = (std::f64::consts::TAU * p.d_step).sin_cos();
                ((a as f32, b as f32), (c as f32, d as f32))
            };
            let mut xo = *self.xover_st;
            let mut hlp = *self.horn_lp;
            let full_wet = p.mix == 1.0;
            let (mut w, mut peak) = (*self.delay_write, 0.0f32);

            let (mut h_taps, mut d_taps) = ([[0.0f32; 2]; CHUNK], [[0.0f32; 2]; CHUNK]);
            let (mut h_sins, mut d_sins) = ([[0.0f32; 2]; CHUNK], [[0.0f32; 2]; CHUNK]);

            for chunk in self.io.chunks_mut(CHUNK) {
                let (n, w0) = (chunk.len(), w);
                for frame in chunk.iter() {
                    let mono = 0.5f32.algebraic_mul(frame[0].algebraic_add(frame[1]));
                    peak = peak.max(mono.abs());
                    let low = rotary_xover_lp(mono, &mut xo, p.xover_a1, p.xover_a2, p.xover_a3);
                    if let Some(s) = self.horn_buf.get_mut(w) {
                        *s = mono.algebraic_sub(low);
                    }
                    if let Some(s) = self.drum_buf.get_mut(w) {
                        *s = low;
                    }
                    w = w.wrapping_add(1) & mask;
                }

                let (h0_s, h0_c) =
                    (std::f64::consts::TAU * (*self.horn_phase + p.h_step)).sin_cos();
                let (d0_s, d0_c) =
                    (std::f64::consts::TAU * (*self.drum_phase + p.d_step)).sin_cos();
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
                        tap(self.horn_buf, p.base_frames + p.h_depth * (hc_c + hs_s)),
                        tap(self.horn_buf, p.base_frames + p.h_depth * (hc_c - hs_s)),
                    ];
                    *dt = [
                        tap(self.drum_buf, p.base_frames + p.d_depth * (dc_c - ds_s)),
                        tap(self.drum_buf, p.base_frames + p.d_depth * (dc_c + ds_s)),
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
                    let mut out = [0.0f32; 2];
                    for ch in 0..2 {
                        let lp_g = 0.36f32.algebraic_mul(hsi[ch]).algebraic_add(0.61);
                        hlp[ch] = ht[ch]
                            .algebraic_sub(hlp[ch])
                            .algebraic_mul(lp_g)
                            .algebraic_add(hlp[ch]);
                        let h_am = p.h_am_mod.algebraic_mul(hsi[ch]).algebraic_add(p.h_am_base);
                        let d_am = p.d_am_mod.algebraic_mul(dsi[ch]).algebraic_add(p.d_am_base);
                        let mut wet = hlp[ch]
                            .algebraic_mul(h_am)
                            .algebraic_add(dt[ch].algebraic_mul(d_am));
                        if !full_wet {
                            let dry = frame[ch];
                            wet = wet
                                .algebraic_sub(dry)
                                .algebraic_mul(p.mix)
                                .algebraic_add(dry);
                        }
                        out[ch] = wet;
                    }
                    *frame = out;
                }

                hlp = hlp.map(crate::flush_f32);
                let nf = n as f64;
                *self.horn_phase = (*self.horn_phase + p.h_step * nf).rem_euclid(1.0);
                *self.drum_phase = (*self.drum_phase + p.d_step * nf).rem_euclid(1.0);
            }

            *self.xover_st = xo.map(crate::flush_f32);
            *self.horn_lp = hlp;
            *self.delay_write = w;
            peak
        }
    }
    vectorize(Work {
        io,
        horn_buf,
        drum_buf,
        delay_write,
        mask: delay_mask,
        xover_st,
        horn_lp,
        horn_phase,
        drum_phase,
        p,
    })
}

// ---------------------------------------------------------------------------
// 6. Full-Mode Click-Free Multi-Voice Cytomic SVF (4-voice & 8-voice)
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

/// 8-voice stereo 2-pole TPT SVF lowpass state (16 lanes).
#[derive(Clone, Copy, Debug, Default)]
pub struct Svf8State {
    pub ic1: [f32; 16],
    pub ic2: [f32; 16],
    pub a1: [f32; 16],
    pub a2: [f32; 16],
    pub a3: [f32; 16],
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

#[inline]
#[allow(clippy::too_many_arguments)]
fn svf_full_generic<const V: usize, const L: usize, const TWO_STAGE: bool>(
    ic1_st: &mut [f32; L],
    ic2_st: &mut [f32; L],
    ic1_b_st: &mut [f32; L],
    ic2_b_st: &mut [f32; L],
    a1_st: &mut [f32; L],
    a2_st: &mut [f32; L],
    a3_st: &mut [f32; L],
    m0_st: &mut [f32; L],
    m1_st: &mut [f32; L],
    m2_st: &mut [f32; L],
    tgt_a1: &[f32; L],
    tgt_a2: &[f32; L],
    tgt_a3: &[f32; L],
    tgt_m0: &[f32; L],
    tgt_m1: &[f32; L],
    tgt_m2: &[f32; L],
    modulating: bool,
    io: [&mut [[f32; 2]]; V],
) {
    struct Work<'a, const V: usize, const L: usize, const TWO_STAGE: bool> {
        ic1_st: &'a mut [f32; L],
        ic2_st: &'a mut [f32; L],
        ic1_b_st: &'a mut [f32; L],
        ic2_b_st: &'a mut [f32; L],
        a1_st: &'a mut [f32; L],
        a2_st: &'a mut [f32; L],
        a3_st: &'a mut [f32; L],
        m0_st: &'a mut [f32; L],
        m1_st: &'a mut [f32; L],
        m2_st: &'a mut [f32; L],
        tgt_a1: &'a [f32; L],
        tgt_a2: &'a [f32; L],
        tgt_a3: &'a [f32; L],
        tgt_m0: &'a [f32; L],
        tgt_m1: &'a [f32; L],
        tgt_m2: &'a [f32; L],
        modulating: bool,
        io: [&'a mut [[f32; 2]]; V],
    }
    impl<const V: usize, const L: usize, const TWO_STAGE: bool> Vectorize
        for Work<'_, V, L, TWO_STAGE>
    {
        type Output = ();
        #[inline(always)]
        fn run(mut self) {
            let mut n = usize::MAX;
            for b in &self.io {
                if b.len() < n {
                    n = b.len();
                }
            }
            if n == 0 || n == usize::MAX {
                return;
            }
            for b in &mut self.io {
                *b = &mut std::mem::take(b)[..n];
            }
            let mut ic1 = *self.ic1_st;
            let mut ic2 = *self.ic2_st;
            let mut ic1_b = *self.ic1_b_st;
            let mut ic2_b = *self.ic2_b_st;
            let mut a1 = *self.a1_st;
            let mut a2 = *self.a2_st;
            let mut a3 = *self.a3_st;
            let mut m0 = *self.m0_st;
            let mut m1 = *self.m1_st;
            let mut m2 = *self.m2_st;

            #[inline(always)]
            #[allow(clippy::too_many_arguments)]
            fn svf_step<const L: usize>(
                vin: [f32; L],
                ic1: &mut [f32; L],
                ic2: &mut [f32; L],
                a1: &[f32; L],
                a2: &[f32; L],
                a3: &[f32; L],
                m0: &[f32; L],
                m1: &[f32; L],
                m2: &[f32; L],
            ) -> [f32; L] {
                let mut out = [0.0f32; L];
                for l in 0..L {
                    let v3 = vin[l].algebraic_sub(ic2[l]);
                    let v1 = a1[l]
                        .algebraic_mul(ic1[l])
                        .algebraic_add(a2[l].algebraic_mul(v3));
                    let v2 = a2[l]
                        .algebraic_mul(ic1[l])
                        .algebraic_add(a3[l].algebraic_mul(v3).algebraic_add(ic2[l]));
                    ic1[l] = v1.algebraic_add(v1).algebraic_sub(ic1[l]);
                    ic2[l] = v2.algebraic_add(v2).algebraic_sub(ic2[l]);
                    out[l] = m0[l].algebraic_mul(vin[l]).algebraic_add(
                        m1[l]
                            .algebraic_mul(v1)
                            .algebraic_add(m2[l].algebraic_mul(v2)),
                    );
                }
                out
            }

            if !self.modulating {
                for i in 0..n {
                    let mut vin = [0.0f32; L];
                    for v in 0..V {
                        let [l, r] = self.io[v][i];
                        vin[v * 2] = l;
                        vin[v * 2 + 1] = r;
                    }
                    let mut y = svf_step(vin, &mut ic1, &mut ic2, &a1, &a2, &a3, &m0, &m1, &m2);
                    if TWO_STAGE {
                        y = svf_step(y, &mut ic1_b, &mut ic2_b, &a1, &a2, &a3, &m0, &m1, &m2);
                    }
                    for v in 0..V {
                        self.io[v][i] = [y[v * 2], y[v * 2 + 1]];
                    }
                }
            } else {
                let inv_n = 1.0 / n as f32;
                let step_arr = |t: &[f32; L], c: &[f32; L]| -> [f32; L] {
                    let mut out = [0.0f32; L];
                    for l in 0..L {
                        out[l] = t[l].algebraic_sub(c[l]).algebraic_mul(inv_n);
                    }
                    out
                };
                let da1 = step_arr(self.tgt_a1, &a1);
                let da2 = step_arr(self.tgt_a2, &a2);
                let da3 = step_arr(self.tgt_a3, &a3);
                let dm0 = step_arr(self.tgt_m0, &m0);
                let dm1 = step_arr(self.tgt_m1, &m1);
                let dm2 = step_arr(self.tgt_m2, &m2);

                for i in 0..n {
                    for l in 0..L {
                        a1[l] = a1[l].algebraic_add(da1[l]);
                        a2[l] = a2[l].algebraic_add(da2[l]);
                        a3[l] = a3[l].algebraic_add(da3[l]);
                        m0[l] = m0[l].algebraic_add(dm0[l]);
                        m1[l] = m1[l].algebraic_add(dm1[l]);
                        m2[l] = m2[l].algebraic_add(dm2[l]);
                    }
                    let mut vin = [0.0f32; L];
                    for v in 0..V {
                        let [l, r] = self.io[v][i];
                        vin[v * 2] = l;
                        vin[v * 2 + 1] = r;
                    }
                    let mut y = svf_step(vin, &mut ic1, &mut ic2, &a1, &a2, &a3, &m0, &m1, &m2);
                    if TWO_STAGE {
                        y = svf_step(y, &mut ic1_b, &mut ic2_b, &a1, &a2, &a3, &m0, &m1, &m2);
                    }
                    for v in 0..V {
                        self.io[v][i] = [y[v * 2], y[v * 2 + 1]];
                    }
                }
                *self.a1_st = *self.tgt_a1;
                *self.a2_st = *self.tgt_a2;
                *self.a3_st = *self.tgt_a3;
                *self.m0_st = *self.tgt_m0;
                *self.m1_st = *self.tgt_m1;
                *self.m2_st = *self.tgt_m2;
            }

            *self.ic1_st = ic1;
            *self.ic2_st = ic2;
            if TWO_STAGE {
                *self.ic1_b_st = ic1_b;
                *self.ic2_b_st = ic2_b;
            }
        }
    }
    vectorize(Work::<V, L, TWO_STAGE> {
        ic1_st,
        ic2_st,
        ic1_b_st,
        ic2_b_st,
        a1_st,
        a2_st,
        a3_st,
        m0_st,
        m1_st,
        m2_st,
        tgt_a1,
        tgt_a2,
        tgt_a3,
        tgt_m0,
        tgt_m1,
        tgt_m2,
        modulating,
        io,
    });
}

/// Processes 4 stereo voice buffers in parallel through a 1-stage or 2-stage
/// full-mode Cytomic SVF (steady-state or click-free ramped).
#[inline]
pub fn svf_4voice_full_block<const TWO_STAGE: bool>(
    state: &mut Svf4FullState,
    io: [&mut [[f32; 2]]; 4],
) {
    let modulating = state.modulating;
    svf_full_generic::<4, 8, TWO_STAGE>(
        &mut state.ic1,
        &mut state.ic2,
        &mut state.ic1_b,
        &mut state.ic2_b,
        &mut state.a1,
        &mut state.a2,
        &mut state.a3,
        &mut state.m0,
        &mut state.m1,
        &mut state.m2,
        &state.tgt_a1,
        &state.tgt_a2,
        &state.tgt_a3,
        &state.tgt_m0,
        &state.tgt_m1,
        &state.tgt_m2,
        modulating,
        io,
    );
    if modulating {
        state.modulating = false;
    }
}

/// Processes 8 stereo voice buffers in parallel through a 1-stage or 2-stage
/// full-mode Cytomic SVF (16-lane AVX-512 when available, else 2x 4-voice).
#[inline]
pub fn svf_8voice_full_block<const TWO_STAGE: bool>(
    state: &mut Svf8FullState,
    io: [&mut [[f32; 2]]; 8],
) {
    let modulating = state.modulating;
    if tier() == Tier::Avx512 {
        svf_full_generic::<8, 16, TWO_STAGE>(
            &mut state.ic1,
            &mut state.ic2,
            &mut state.ic1_b,
            &mut state.ic2_b,
            &mut state.a1,
            &mut state.a2,
            &mut state.a3,
            &mut state.m0,
            &mut state.m1,
            &mut state.m2,
            &state.tgt_a1,
            &state.tgt_a2,
            &state.tgt_a3,
            &state.tgt_m0,
            &state.tgt_m1,
            &state.tgt_m2,
            modulating,
            io,
        );
        if modulating {
            state.modulating = false;
        }
        return;
    }
    let [b0, b1, b2, b3, b4, b5, b6, b7] = io;
    let mut lo = Svf4FullState::default();
    let mut hi = Svf4FullState::default();
    lo.ic1.copy_from_slice(&state.ic1[..8]);
    lo.ic2.copy_from_slice(&state.ic2[..8]);
    lo.ic1_b.copy_from_slice(&state.ic1_b[..8]);
    lo.ic2_b.copy_from_slice(&state.ic2_b[..8]);
    lo.a1.copy_from_slice(&state.a1[..8]);
    lo.a2.copy_from_slice(&state.a2[..8]);
    lo.a3.copy_from_slice(&state.a3[..8]);
    lo.m0.copy_from_slice(&state.m0[..8]);
    lo.m1.copy_from_slice(&state.m1[..8]);
    lo.m2.copy_from_slice(&state.m2[..8]);
    lo.tgt_a1.copy_from_slice(&state.tgt_a1[..8]);
    lo.tgt_a2.copy_from_slice(&state.tgt_a2[..8]);
    lo.tgt_a3.copy_from_slice(&state.tgt_a3[..8]);
    lo.tgt_m0.copy_from_slice(&state.tgt_m0[..8]);
    lo.tgt_m1.copy_from_slice(&state.tgt_m1[..8]);
    lo.tgt_m2.copy_from_slice(&state.tgt_m2[..8]);
    lo.modulating = modulating;

    hi.ic1.copy_from_slice(&state.ic1[8..]);
    hi.ic2.copy_from_slice(&state.ic2[8..]);
    hi.ic1_b.copy_from_slice(&state.ic1_b[8..]);
    hi.ic2_b.copy_from_slice(&state.ic2_b[8..]);
    hi.a1.copy_from_slice(&state.a1[8..]);
    hi.a2.copy_from_slice(&state.a2[8..]);
    hi.a3.copy_from_slice(&state.a3[8..]);
    hi.m0.copy_from_slice(&state.m0[8..]);
    hi.m1.copy_from_slice(&state.m1[8..]);
    hi.m2.copy_from_slice(&state.m2[8..]);
    hi.tgt_a1.copy_from_slice(&state.tgt_a1[8..]);
    hi.tgt_a2.copy_from_slice(&state.tgt_a2[8..]);
    hi.tgt_a3.copy_from_slice(&state.tgt_a3[8..]);
    hi.tgt_m0.copy_from_slice(&state.tgt_m0[8..]);
    hi.tgt_m1.copy_from_slice(&state.tgt_m1[8..]);
    hi.tgt_m2.copy_from_slice(&state.tgt_m2[8..]);
    hi.modulating = modulating;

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
    if modulating {
        (state.a1, state.a2, state.a3) = (state.tgt_a1, state.tgt_a2, state.tgt_a3);
        (state.m0, state.m1, state.m2) = (state.tgt_m0, state.tgt_m1, state.tgt_m2);
        state.modulating = false;
    }
}

/// Processes 8 stereo voice buffers in parallel through a 2-pole TPT SVF lowpass.
#[inline]
pub fn svf_8voice_lp2_block(state: &mut Svf8State, io: [&mut [[f32; 2]]; 8]) {
    struct Work<'a> {
        state: &'a mut Svf8State,
        io: [&'a mut [[f32; 2]]; 8],
    }
    impl Vectorize for Work<'_> {
        type Output = ();
        #[inline(always)]
        fn run(self) {
            let [b0, b1, b2, b3, b4, b5, b6, b7] = self.io;
            let n = b0
                .len()
                .min(b1.len())
                .min(b2.len())
                .min(b3.len())
                .min(b4.len())
                .min(b5.len())
                .min(b6.len())
                .min(b7.len());
            if n == 0 {
                return;
            }
            let (b0, b1, b2, b3) = (&mut b0[..n], &mut b1[..n], &mut b2[..n], &mut b3[..n]);
            let (b4, b5, b6, b7) = (&mut b4[..n], &mut b5[..n], &mut b6[..n], &mut b7[..n]);
            let mut ic1 = self.state.ic1;
            let mut ic2 = self.state.ic2;
            let a1 = self.state.a1;
            let a2 = self.state.a2;
            let a3 = self.state.a3;

            for i in 0..n {
                let [x0, x1] = b0[i];
                let [x2, x3] = b1[i];
                let [x4, x5] = b2[i];
                let [x6, x7] = b3[i];
                let [x8, x9] = b4[i];
                let [x10, x11] = b5[i];
                let [x12, x13] = b6[i];
                let [x14, x15] = b7[i];
                let vin = [
                    x0, x1, x2, x3, x4, x5, x6, x7, x8, x9, x10, x11, x12, x13, x14, x15,
                ];
                let mut out = [0.0f32; 16];
                for l in 0..16 {
                    let v3 = vin[l].algebraic_sub(ic2[l]);
                    let v1 = a1[l]
                        .algebraic_mul(ic1[l])
                        .algebraic_add(a2[l].algebraic_mul(v3));
                    let v2 = a2[l]
                        .algebraic_mul(ic1[l])
                        .algebraic_add(a3[l].algebraic_mul(v3).algebraic_add(ic2[l]));
                    ic1[l] = v1.algebraic_add(v1).algebraic_sub(ic1[l]);
                    ic2[l] = v2.algebraic_add(v2).algebraic_sub(ic2[l]);
                    out[l] = v2;
                }
                b0[i] = [out[0], out[1]];
                b1[i] = [out[2], out[3]];
                b2[i] = [out[4], out[5]];
                b3[i] = [out[6], out[7]];
                b4[i] = [out[8], out[9]];
                b5[i] = [out[10], out[11]];
                b6[i] = [out[12], out[13]];
                b7[i] = [out[14], out[15]];
            }
            self.state.ic1 = ic1;
            self.state.ic2 = ic2;
        }
    }
    vectorize(Work { state, io });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::simd::{Svf4State, svf_4voice_lp2_block};

    fn svf_4voice_full_ref<const TWO_STAGE: bool>(
        state: &mut Svf4FullState,
        io: [&mut [[f32; 2]]; 4],
    ) {
        let n = io.iter().map(|b| b.len()).min().unwrap_or(0);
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
        for i in 0..n {
            let inp = [
                io[0][i][0],
                io[0][i][1],
                io[1][i][0],
                io[1][i][1],
                io[2][i][0],
                io[2][i][1],
                io[3][i][0],
                io[3][i][1],
            ];
            let mut out = [0.0f32; 8];
            for l in 0..8 {
                if modulating {
                    state.a1[l] += d[0][l];
                    state.a2[l] += d[1][l];
                    state.a3[l] += d[2][l];
                    state.m0[l] += d[3][l];
                    state.m1[l] += d[4][l];
                    state.m2[l] += d[5][l];
                }
                let mut y = step(
                    inp[l],
                    &mut state.ic1[l],
                    &mut state.ic2[l],
                    state.a1[l],
                    state.a2[l],
                    state.a3[l],
                    state.m0[l],
                    state.m1[l],
                    state.m2[l],
                );
                if TWO_STAGE {
                    y = step(
                        y,
                        &mut state.ic1_b[l],
                        &mut state.ic2_b[l],
                        state.a1[l],
                        state.a2[l],
                        state.a3[l],
                        state.m0[l],
                        state.m1[l],
                        state.m2[l],
                    );
                }
                out[l] = y;
            }
            for v in 0..4 {
                io[v][i] = [out[v * 2], out[v * 2 + 1]];
            }
        }
        if modulating {
            (state.a1, state.a2, state.a3) = (state.tgt_a1, state.tgt_a2, state.tgt_a3);
            (state.m0, state.m1, state.m2) = (state.tgt_m0, state.tgt_m1, state.tgt_m2);
            state.modulating = false;
        }
    }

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
            svf_4voice_full_ref::<false>(&mut st_sc, [&mut s0, &mut s1, &mut s2, &mut s3]);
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
            svf_4voice_lp2_block(&mut s4a, [b0, b1, b2, b3]);
            svf_4voice_lp2_block(&mut s4b, [b4, b5, b6, b7]);
        }
        let lp2_err = bufs8
            .iter()
            .zip(&bufs4)
            .flat_map(|(a, b)| a.iter().zip(b))
            .map(|(x, y)| (x[0] - y[0]).abs().max((x[1] - y[1]).abs()))
            .fold(0.0f32, f32::max);
        assert!(lp2_err < 1e-5, "svf_8voice_lp2 max_err={lp2_err:e}");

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
            svf_4voice_full_ref::<true>(&mut f4a, [b0, b1, b2, b3]);
            svf_4voice_full_ref::<true>(&mut f4b, [b4, b5, b6, b7]);
        }
        let full_err = full8
            .iter()
            .zip(&full4)
            .flat_map(|(a, b)| a.iter().zip(b))
            .map(|(x, y)| (x[0] - y[0]).abs().max((x[1] - y[1]).abs()))
            .fold(0.0f32, f32::max);
        assert!(full_err < 1e-4, "svf_8voice_full max_err={full_err:e}");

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
            let mut st1 = st8;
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
            let mut sk1 = sk8.clone();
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
            for ((buf, st), p) in sk1.iter_mut().zip(&mut st1).zip(params) {
                sallen_key_block_scalar(buf, st, p.morph, p.curve, p.t, p.k, p.gain);
            }
            let sk_err = sk8
                .iter()
                .zip(&sk1)
                .flat_map(|(a, b)| a.iter().zip(b))
                .map(|(x, y)| (x[0] - y[0]).abs().max((x[1] - y[1]).abs()))
                .fold(0.0f32, f32::max);
            assert!(
                sk_err < 1e-4,
                "sallen_key_8voice(nonlinear={nonlinear}) max_err={sk_err:e}"
            );
        }
    }

    #[test]
    fn portable_filter_vectorize_paths_match_f64_oracle() {
        // 1. sallen_key_4voice_block_vec (both linear and nonlinear resonant) vs f64 scalar oracle
        for nonlinear in [false, true] {
            let params: [SallenKeyVoiceParams; 4] = std::array::from_fn(|v| SallenKeyVoiceParams {
                morph: [0.0, 0.25, 0.5, 1.0][v],
                curve: [1.0, 1.0],
                t: 0.14 + 0.04 * v as f64,
                k: if nonlinear { 0.4 + 0.2 * v as f64 } else { 0.0 },
                gain: 0.75 + 0.1 * v as f64,
            });
            let mut st_vec = [[[0.0f64; 6]; 2]; 4];
            let mut st_ref = st_vec;
            let mut bufs_vec: Vec<Vec<[f32; 2]>> = (0..4)
                .map(|v| {
                    (0..96)
                        .map(|i| {
                            let t = (i as f32 + v as f32 * 2.5) * 0.12;
                            [0.35 * t.sin(), 0.3 * (t * 1.19).cos()]
                        })
                        .collect()
                })
                .collect();
            let mut bufs_ref = bufs_vec.clone();
            {
                let [b0, b1, b2, b3] = bufs_vec.as_mut_slice() else {
                    return;
                };
                let [s0, s1, s2, s3] = &mut st_vec;
                sallen_key_4voice_block_vec([b0, b1, b2, b3], [s0, s1, s2, s3], params);
            }
            for ((buf, st), p) in bufs_ref.iter_mut().zip(&mut st_ref).zip(params) {
                sallen_key_block_scalar(buf, st, p.morph, p.curve, p.t, p.k, p.gain);
            }
            let max_err = bufs_vec
                .iter()
                .zip(&bufs_ref)
                .flat_map(|(a, b)| a.iter().zip(b))
                .map(|(x, y)| {
                    (f64::from(x[0]) - f64::from(y[0]))
                        .abs()
                        .max((f64::from(x[1]) - f64::from(y[1])).abs())
                })
                .fold(0.0f64, f64::max);
            assert!(
                max_err <= 1e-4,
                "sallen_key_4voice_block_vec(nonlinear={nonlinear}) max_err={max_err:e}"
            );
        }

        // 2. huovilainen_block_scalar (vectorize f32 stereo) vs f64 scalar oracle
        let mut io_vec: Vec<[f32; 2]> = (0..96)
            .map(|i| {
                let t = i as f32 * 0.13;
                [0.4 * t.sin(), 0.35 * (t * 1.31).cos()]
            })
            .collect();
        let io_src = io_vec.clone();
        let mut st_vec = [[0.0f64; 5]; 2];
        let (g, fb, fat, w, gain) = (0.28, 0.55, 0.25, [0.0, 0.0, 0.0, 0.0, 1.0], 1.15);
        huovilainen_block_scalar(&mut io_vec, &mut st_vec, None, g, fb, fat, w, gain);
        let (g1, g2, h, k) = (g / 1.3, 0.3 * g / 1.3, 1.0 - g, 4.0 * fb);
        let lift_in = (1.0 + k * fat) * gain;
        let makeup = 1.0 / huovilainen_saturate_scalar(gain).max(1e-9);
        let mut st_ref = [[0.0f64; 5]; 2];
        for (i, (&src, &got)) in io_src.iter().zip(&io_vec).enumerate() {
            for ch in 0..2 {
                let s = &mut st_ref[ch];
                let t = huovilainen_saturate_scalar(lift_in * f64::from(src[ch]) - k * s[4]);
                let mut y = t;
                for p in 0..4 {
                    let prev = y;
                    y = prev * g1 + s[p];
                    s[p] = h * y + prev * g2;
                }
                s[4] = y;
                let want = y * makeup;
                let err = (f64::from(got[ch]) - want).abs();
                assert!(err <= 1e-5, "huovilainen_vec i={i} ch={ch}: err={err:e}");
            }
        }

        // 3. ladder_block_scalar (vectorize f64 stereo) vs f64 reference
        let mut io_lad = io_src.clone();
        let mut st_lad = [[0.0f64; 5]; 2];
        let (a, k_in, k_held, inv_1pgc, gcm1, gc_r2m1, lw, lgain) = (
            0.22,
            0.05,
            1.8,
            0.85,
            -0.7,
            0.2,
            [0.0, 0.0, 0.0, 0.0, 1.0],
            1.2,
        );
        ladder_block_scalar(
            &mut io_lad,
            &mut st_lad,
            a,
            k_in,
            k_held,
            inv_1pgc,
            gcm1,
            gc_r2m1,
            lw,
            lgain,
        );
        let mut st_lad_ref = [[0.0f64; 5]; 2];
        for (i, (&src, &got)) in io_src.iter().zip(&io_lad).enumerate() {
            for ch in 0..2 {
                let s = &mut st_lad_ref[ch];
                let held = a * (a * (a * s[0] + s[1]) + s[2]) + s[3];
                let inp = lgain * f64::from(src[ch]);
                let fb0 = k_in * inp + k_held * held;
                let low = (fb0 - s[4] * gcm1) * inv_1pgc;
                let fb = (s[4] + low) * gc_r2m1 + fb0;
                s[4] = low;
                let vc = (inp - fb).clamp(-24.0, 24.0);
                let mut p = vc * (1.0 - vc.abs() / 48.0);
                for slot in &mut s[..4] {
                    let d = a * (p - *slot);
                    p = d + *slot;
                    *slot = p + d;
                }
                let err = (f64::from(got[ch]) - p).abs();
                assert!(err <= 1e-5, "ladder_vec i={i} ch={ch}: err={err:e}");
            }
        }
    }
}
