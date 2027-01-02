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
macro_rules! impl_sallen_key_x86 {
    (
        $fn_name:ident, $feat:literal, $n:literal, $l:literal, $vec:ty,
        $set1:ident, $zero:ident, $add:ident, $sub:ident, $mul:ident,
        $fmadd:ident, $fmsub:ident, $fnmadd:ident,
        $inv_q1:expr, $rcp_df:ident, $converged:expr,
        [$($b:ident : $lo:literal : $hi:literal),+]
    ) => {
        #[target_feature(enable = $feat)]
        fn $fn_name(
            io: [&mut [[f32; 2]]; $n],
            states: [&mut [[f64; 6]; 2]; $n],
            params: [SallenKeyVoiceParams; $n],
        ) {
            use std::arch::x86_64::*;

            let n = io.iter().map(|b| b.len()).min().unwrap_or(0);
            if n == 0 {
                return;
            }
            let [$($b),+] = io;
            $(let $b = &mut $b[..n];)+
            let cn = params.map(sallen_key_coeffs);
            let all_lp = cn.iter().all(|c| c[1] == 0.0);
            let c: [$vec; 11] = std::array::from_fn(|k| unsafe {
                std::mem::transmute(std::array::from_fn::<f32, $l, _>(|lane| cn[lane / 2][k]))
            });
            let [mut y1, mut y2, mut s1, mut s2, mut p1, mut p2]: [$vec; 6] =
                std::array::from_fn(|idx| unsafe {
                    std::mem::transmute(std::array::from_fn::<f32, $l, _>(|lane| {
                        states[lane / 2][lane & 1][idx] as f32
                    }))
                });
            let (half, v1, v4) = ($set1(0.5), $set1(1.0), $set1(4.0));
            let (eps1, eps2) = ($set1(2e-3), $set1(1e-4));
            let all_linear = params.iter().all(|p| p.k == 0.0);

            macro_rules! solve {
                ($u1:expr, $base2:expr) => {{
                    let base2 = $base2;
                    let u1_m_s1 = $sub($u1, s1);
                    let r = $fmadd(c[4], $fmadd(c[4], u1_m_s1, $sub(s1, base2)), base2);
                    let mut v2 = $fmadd(half, y2, base2);
                    for iter in 0..9 {
                        let q1 = $fmadd(c[6], $mul(v2, v2), v1);
                        let inv_q1 = ($inv_q1)(q1);
                        let g = $fmsub($fnmadd(c[7], inv_q1, c[8]), v2, r);
                        let tl3 = $fnmadd(v4, inv_q1, v1);
                        let df = $fnmadd(c[10], $mul(tl3, tl3), c[9]);
                        let dv = $mul(g, $rcp_df(df));
                        v2 = $sub(v2, dv);
                        let tol = if iter == 0 { eps1 } else { eps2 };
                        if ($converged)(dv, tol) {
                            break;
                        }
                    }
                    let dy = $sub(v2, base2);
                    y2 = $add(dy, dy);
                    y1 = $fnmadd(c[5], $sub(v2, r), $mul(c[3], u1_m_s1));
                    (s1, s2) = ($add(s1, y1), $add(s2, y2));
                    v2
                }};
            }

            if all_linear {
                for i in 0..n {
                    let x: $vec = unsafe { std::mem::transmute([$($b[i][0], $b[i][1]),+]) };
                    let (in1, in2) = ($mul(c[0], x), $mul(c[1], x));
                    let (u1, u2) = ($mul(half, $add(p1, in1)), $mul(half, $add(p2, in2)));
                    let ny1 = $mul(c[3], $sub(u1, s1));
                    let ny2 = $mul(c[3], $sub($sub($fmadd(half, ny1, s1), u2), s2));
                    let o1 = $add(u2, $fmadd(half, ny2, s2));
                    (s1, s2) = ($add(s1, ny1), $add(s2, ny2));
                    y1 = $mul(c[3], $sub(in1, s1));
                    y2 = $mul(c[3], $sub($sub($fmadd(half, y1, s1), in2), s2));
                    let o2 = $add(in2, $fmadd(half, y2, s2));
                    (s1, s2, p1, p2) = ($add(s1, y1), $add(s2, y2), in1, in2);
                    let o: [f32; $l] = unsafe { std::mem::transmute($mul($add(o1, o2), c[2])) };
                    $($b[i] = [o[$lo], o[$hi]];)+
                }
            } else {
                for i in 0..n {
                    let x: $vec = unsafe { std::mem::transmute([$($b[i][0], $b[i][1]),+]) };
                    let in1 = $mul(c[0], x);
                    let (o1, o2) = if all_lp {
                        let o1 = solve!($mul(half, $add(p1, in1)), s2);
                        let o2 = solve!(in1, s2);
                        p1 = in1;
                        (o1, o2)
                    } else {
                        let in2 = $mul(c[1], x);
                        let o1 = solve!(
                            $mul(half, $add(p1, in1)),
                            $add($mul(half, $add(p2, in2)), s2)
                        );
                        let o2 = solve!(in1, $add(in2, s2));
                        (p1, p2) = (in1, in2);
                        (o1, o2)
                    };
                    let o: [f32; $l] = unsafe { std::mem::transmute($mul($add(o1, o2), c[2])) };
                    $($b[i] = [o[$lo], o[$hi]];)+
                }
                if all_lp {
                    p2 = $zero();
                }
            }
            let regs: [[f32; $l]; 6] = [y1, y2, s1, s2, p1, p2]
                .map(|r| unsafe { std::mem::transmute(r) });
            for v in 0..$n {
                *states[v] = std::array::from_fn(|ch| {
                    std::array::from_fn(|i| f64::from(regs[i][v * 2 + ch]))
                });
            }
        }
    };
}

#[cfg(target_arch = "x86_64")]
impl_sallen_key_x86!(
    sallen_key_4voice_block_avx2, "avx2,fma", 4, 8, __m256,
    _mm256_set1_ps, _mm256_setzero_ps, _mm256_add_ps, _mm256_sub_ps, _mm256_mul_ps,
    _mm256_fmadd_ps, _mm256_fmsub_ps, _mm256_fnmadd_ps,
    |q1| {
        let r0 = _mm256_rcp_ps(q1);
        _mm256_mul_ps(r0, _mm256_fnmadd_ps(q1, r0, _mm256_set1_ps(2.0)))
    },
    _mm256_rcp_ps,
    |dv, tol| {
        _mm256_movemask_ps(_mm256_cmp_ps::<_CMP_LT_OQ>(
            _mm256_andnot_ps(_mm256_set1_ps(-0.0), dv),
            tol,
        )) == 0xFF
    },
    [b0: 0: 1, b1: 2: 3, b2: 4: 5, b3: 6: 7]
);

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
impl_sallen_key_x86!(
    sallen_key_8voice_block_avx512, "avx512f,avx512vl,avx512dq,avx512bw,avx2,fma", 8, 16, __m512,
    _mm512_set1_ps, _mm512_setzero_ps, _mm512_add_ps, _mm512_sub_ps, _mm512_mul_ps,
    _mm512_fmadd_ps, _mm512_fmsub_ps, _mm512_fnmadd_ps,
    |q1| _mm512_rcp14_ps(q1),
    _mm512_rcp14_ps,
    |dv, tol| _mm512_cmp_ps_mask::<_CMP_LT_OQ>(_mm512_abs_ps(dv), tol) == 0xFFFF,
    [b0: 0: 1, b1: 2: 3, b2: 4: 5, b3: 6: 7, b4: 8: 9, b5: 10: 11, b6: 12: 13, b7: 14: 15]
);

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
macro_rules! impl_huovilainen_x86 {
    (
        $fn_name:ident, $feat:literal, $n:literal, $l:literal, $vec:ty,
        $set1:ident, $add:ident, $sub:ident, $mul:ident, $fmadd:ident, $fmsub:ident, $rcp:ident,
        [$($b:ident : $h:ident : $lo:literal : $hi:literal),+]
    ) => {
        #[target_feature(enable = $feat)]
        fn $fn_name(
            io: [&mut [[f32; 2]]; $n],
            mut states: [&mut [[f64; 5]; 2]; $n],
            mut halfbands: [Option<&mut Halfband>; $n],
            params: &[HuovilainenParams; $n],
        ) {
            use std::arch::x86_64::*;

            let n = io.iter().map(|b| b.len()).min().unwrap_or(0);
            if n == 0 {
                return;
            }
            let [$($b),+] = io;
            $(let $b = &mut $b[..n];)+
            let cn: [[f32; 10]; $n] = std::array::from_fn(|v| huovilainen_coeffs(&params[v]));
            let c: [$vec; 10] = std::array::from_fn(|k| unsafe {
                std::mem::transmute(std::array::from_fn::<f32, $l, _>(|lane| cn[lane / 2][k]))
            });
            let [mut s0, mut s1, mut s2, mut s3, mut s4]: [$vec; 5] =
                std::array::from_fn(|idx| unsafe {
                    std::mem::transmute(std::array::from_fn::<f32, $l, _>(|lane| {
                        states[lane / 2][lane & 1][idx] as f32
                    }))
                });
            let all_lp4 = cn
                .iter()
                .all(|v| v[5] == 0.0 && v[6] == 0.0 && v[7] == 0.0 && v[8] == 0.0);
            let any_resonant = params.iter().any(|p| p.feedback != 0.0);
            let (v3, v_ninth, v_8thirds, half) = (
                $set1(3.0),
                $set1(1.0 / 9.0),
                $set1(8.0 / 3.0),
                $set1(0.5),
            );

            macro_rules! step {
                ($x:expr, $lp4:expr, $res:expr) => {{
                    let u = if $res {
                        $fmsub(c[4], $x, $mul(c[3], s4))
                    } else {
                        $mul(c[4], $x)
                    };
                    let inv_q = $rcp($add($mul(u, u), v3));
                    let t = $mul(u, $fmadd(v_8thirds, inv_q, v_ninth));
                    let y0 = $fmadd(t, c[0], s0);
                    s0 = $fmadd(c[2], y0, $mul(t, c[1]));
                    let y1 = $fmadd(y0, c[0], s1);
                    s1 = $fmadd(c[2], y1, $mul(y0, c[1]));
                    let y2 = $fmadd(y1, c[0], s2);
                    s2 = $fmadd(c[2], y2, $mul(y1, c[1]));
                    let y3 = $fmadd(y2, c[0], s3);
                    s3 = $fmadd(c[2], y3, $mul(y2, c[1]));
                    s4 = y3;
                    if $lp4 {
                        $mul(c[9], y3)
                    } else {
                        $fmadd(
                            c[9],
                            y3,
                            $fmadd(c[8], y2, $fmadd(c[7], y1, $fmadd(c[6], y0, $mul(c[5], t)))),
                        )
                    }
                }};
            }

            if let [$(Some($h)),+] = &mut halfbands {
                let mut hbs: [&mut Halfband; $n] = [$($h),+];
                let coefs = hbs[0].coefs;
                let ca: [$vec; 3] = std::array::from_fn(|p| $set1(coefs[p][0]));
                let cb: [$vec; 3] = std::array::from_fn(|p| $set1(coefs[p][2]));
                let load_hb = |down: bool, xy: usize, off: usize| -> [$vec; 3] {
                    std::array::from_fn(|pair| unsafe {
                        std::mem::transmute(std::array::from_fn::<f32, $l, _>(|lane| {
                            let h = &hbs[lane / 2];
                            (if down { &h.down } else { &h.up })[pair][xy][off + (lane & 1)]
                        }))
                    })
                };
                let (mut ux_a, mut uy_a) = (load_hb(false, 0, 0), load_hb(false, 1, 0));
                let (mut ux_b, mut uy_b) = (load_hb(false, 0, 2), load_hb(false, 1, 2));
                let (mut dx_a, mut dy_a) = (load_hb(true, 0, 0), load_hb(true, 1, 0));
                let (mut dx_b, mut dy_b) = (load_hb(true, 0, 2), load_hb(true, 1, 2));

                macro_rules! ap {
                    ($v:expr, $c:expr, $x:expr, $y:expr) => {{
                        let v = $v;
                        let t = $fmadd($sub(v, $y), $c, $x);
                        $x = v;
                        $y = t;
                        t
                    }};
                }
                macro_rules! run_os {
                    ($lp4:expr, $res:expr) => {
                        for i in 0..n {
                            let x: $vec = unsafe { std::mem::transmute([$($b[i][0], $b[i][1]),+]) };
                            let a = ap!(ap!(ap!(x, ca[0], ux_a[0], uy_a[0]), ca[1], ux_a[1], uy_a[1]), ca[2], ux_a[2], uy_a[2]);
                            let b = ap!(ap!(ap!(x, cb[0], ux_b[0], uy_b[0]), cb[1], ux_b[1], uy_b[1]), cb[2], ux_b[2], uy_b[2]);
                            let (sa, sb) = (step!(a, $lp4, $res), step!(b, $lp4, $res));
                            let oa = ap!(ap!(ap!(sb, ca[0], dx_a[0], dy_a[0]), ca[1], dx_a[1], dy_a[1]), ca[2], dx_a[2], dy_a[2]);
                            let ob = ap!(ap!(ap!(sa, cb[0], dx_b[0], dy_b[0]), cb[1], dx_b[1], dy_b[1]), cb[2], dx_b[2], dy_b[2]);
                            let o: [f32; $l] = unsafe { std::mem::transmute($mul(half, $add(oa, ob))) };
                            $($b[i] = [o[$lo], o[$hi]];)+
                        }
                    };
                }
                match (all_lp4, any_resonant) {
                    (true, false) => run_os!(true, false),
                    (false, false) => run_os!(false, false),
                    (true, true) => run_os!(true, true),
                    (false, true) => run_os!(false, true),
                }
                for pair in 0..3 {
                    let [uxa, uya, uxb, uyb, dxa, dya, dxb, dyb]: [[f32; $l]; 8] = [
                        ux_a[pair], uy_a[pair], ux_b[pair], uy_b[pair],
                        dx_a[pair], dy_a[pair], dx_b[pair], dy_b[pair],
                    ]
                    .map(|v| unsafe { std::mem::transmute(v) });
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
                macro_rules! run_plain {
                    ($lp4:expr, $res:expr) => {
                        for i in 0..n {
                            let x: $vec = unsafe { std::mem::transmute([$($b[i][0], $b[i][1]),+]) };
                            let o: [f32; $l] = unsafe { std::mem::transmute(step!(x, $lp4, $res)) };
                            $($b[i] = [o[$lo], o[$hi]];)+
                        }
                    };
                }
                match (all_lp4, any_resonant) {
                    (true, false) => run_plain!(true, false),
                    (false, false) => run_plain!(false, false),
                    (true, true) => run_plain!(true, true),
                    (false, true) => run_plain!(false, true),
                }
            }

            let out_s: [[f32; $l]; 5] = [s0, s1, s2, s3, s4]
                .map(|v| unsafe { std::mem::transmute(v) });
            for (v, st) in states.iter_mut().enumerate() {
                for idx in 0..5 {
                    st[0][idx] = f64::from(out_s[idx][2 * v]);
                    st[1][idx] = f64::from(out_s[idx][2 * v + 1]);
                }
            }
        }
    };
}

#[cfg(target_arch = "x86_64")]
impl_huovilainen_x86!(
    huovilainen_4voice_block_avx2, "avx2,fma", 4, 8, __m256,
    _mm256_set1_ps, _mm256_add_ps, _mm256_sub_ps, _mm256_mul_ps,
    _mm256_fmadd_ps, _mm256_fmsub_ps, _mm256_rcp_ps,
    [b0: h0: 0: 1, b1: h1: 2: 3, b2: h2: 4: 5, b3: h3: 6: 7]
);

#[cfg(target_arch = "x86_64")]
impl_huovilainen_x86!(
    huovilainen_8voice_block_avx512, "avx512f,avx512vl,avx512dq,avx512bw,avx2,fma", 8, 16, __m512,
    _mm512_set1_ps, _mm512_add_ps, _mm512_sub_ps, _mm512_mul_ps,
    _mm512_fmadd_ps, _mm512_fmsub_ps, _mm512_rcp14_ps,
    [
        b0: h0: 0: 1, b1: h1: 2: 3, b2: h2: 4: 5, b3: h3: 6: 7,
        b4: h4: 8: 9, b5: h5: 10: 11, b6: h6: 12: 13, b7: h7: 14: 15
    ]
);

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

/// Single-pass 1-stage or 2-stage Cytomic SVF batch state supporting independent
/// stage-1 coefficients, click-free per-sample coefficient ramping, and optional
/// inline output gain (constant or ramped).
#[derive(Clone, Copy, Debug)]
pub struct SvfFusedState<const L: usize> {
    pub ic1: [f32; L],
    pub ic2: [f32; L],
    pub ic1_b: [f32; L],
    pub ic2_b: [f32; L],
    pub a1: [f32; L],
    pub a2: [f32; L],
    pub a3: [f32; L],
    pub tgt_a1: [f32; L],
    pub tgt_a2: [f32; L],
    pub tgt_a3: [f32; L],
    pub a1_b: [f32; L],
    pub a2_b: [f32; L],
    pub a3_b: [f32; L],
    pub tgt_a1_b: [f32; L],
    pub tgt_a2_b: [f32; L],
    pub tgt_a3_b: [f32; L],
    pub m0: [f32; L],
    pub m1: [f32; L],
    pub m2: [f32; L],
    pub tgt_m0: [f32; L],
    pub tgt_m1: [f32; L],
    pub tgt_m2: [f32; L],
    pub m0_b: [f32; L],
    pub m1_b: [f32; L],
    pub m2_b: [f32; L],
    pub tgt_m0_b: [f32; L],
    pub tgt_m1_b: [f32; L],
    pub tgt_m2_b: [f32; L],
    pub gain: [f32; L],
    pub tgt_gain: [f32; L],
    pub modulating: bool,
    pub has_gain: bool,
}

impl<const L: usize> Default for SvfFusedState<L> {
    fn default() -> Self {
        Self {
            ic1: [0.0; L],
            ic2: [0.0; L],
            ic1_b: [0.0; L],
            ic2_b: [0.0; L],
            a1: [0.0; L],
            a2: [0.0; L],
            a3: [0.0; L],
            tgt_a1: [0.0; L],
            tgt_a2: [0.0; L],
            tgt_a3: [0.0; L],
            a1_b: [0.0; L],
            a2_b: [0.0; L],
            a3_b: [0.0; L],
            tgt_a1_b: [0.0; L],
            tgt_a2_b: [0.0; L],
            tgt_a3_b: [0.0; L],
            m0: [0.0; L],
            m1: [0.0; L],
            m2: [1.0; L],
            tgt_m0: [0.0; L],
            tgt_m1: [0.0; L],
            tgt_m2: [1.0; L],
            m0_b: [0.0; L],
            m1_b: [0.0; L],
            m2_b: [1.0; L],
            tgt_m0_b: [0.0; L],
            tgt_m1_b: [0.0; L],
            tgt_m2_b: [1.0; L],
            gain: [1.0; L],
            tgt_gain: [1.0; L],
            modulating: false,
            has_gain: false,
        }
    }
}

#[inline(always)]
fn svf_stage_step<const L: usize, const LP_ONLY: bool>(
    vin: [f32; L],
    ic1: &mut [f32; L],
    ic2: &mut [f32; L],
    [a1, a2, a3]: [&[f32; L]; 3],
    [m0, m1, m2]: [&[f32; L]; 3],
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
        out[l] = if LP_ONLY {
            v2
        } else {
            m0[l].algebraic_mul(vin[l]).algebraic_add(
                m1[l]
                    .algebraic_mul(v1)
                    .algebraic_add(m2[l].algebraic_mul(v2)),
            )
        };
    }
    out
}

#[inline(always)]
fn svf_fused_run_inner<
    const V: usize,
    const L: usize,
    const TWO_STAGE: bool,
    const LP_ONLY: bool,
>(
    st: &mut SvfFusedState<L>,
    io: [&mut [[f32; 2]]; V],
) {
    let n = io.iter().map(|b| b.len()).min().unwrap_or(0);
    if n == 0 {
        return;
    }
    let ptrs: [*mut [f32; 2]; V] = std::array::from_fn(|v| io[v].as_mut_ptr());
    let (mut ic1, mut ic2, mut ic1_b, mut ic2_b) = (st.ic1, st.ic2, st.ic1_b, st.ic2_b);
    let (mut a1, mut a2, mut a3) = (st.a1, st.a2, st.a3);
    let (mut a1_b, mut a2_b, mut a3_b) = (st.a1_b, st.a2_b, st.a3_b);
    let (mut m0, mut m1, mut m2) = (st.m0, st.m1, st.m2);
    let (mut m0_b, mut m1_b, mut m2_b) = (st.m0_b, st.m1_b, st.m2_b);
    let (mut gain, has_gain) = (st.gain, st.has_gain);
    let delta = |tgt: &[f32; L], cur: &[f32; L], inv_n: f32| -> [f32; L] {
        std::array::from_fn(|l| tgt[l].algebraic_sub(cur[l]).algebraic_mul(inv_n))
    };
    let step_vec = |cur: &mut [f32; L], d: &[f32; L]| {
        for l in 0..L {
            cur[l] = cur[l].algebraic_add(d[l]);
        }
    };

    if !st.modulating {
        for i in 0..n {
            let mut vin = [0.0f32; L];
            for v in 0..V {
                // SAFETY: `i < n <= io[v].len()` for every `v in 0..V`.
                let [l, r] = unsafe { *ptrs[v].add(i) };
                (vin[v * 2], vin[v * 2 + 1]) = (l, r);
            }
            let mut y = svf_stage_step::<L, LP_ONLY>(
                vin,
                &mut ic1,
                &mut ic2,
                [&a1, &a2, &a3],
                [&m0, &m1, &m2],
            );
            if TWO_STAGE {
                y = svf_stage_step::<L, LP_ONLY>(
                    y,
                    &mut ic1_b,
                    &mut ic2_b,
                    [&a1_b, &a2_b, &a3_b],
                    [&m0_b, &m1_b, &m2_b],
                );
            }
            if has_gain {
                for l in 0..L {
                    y[l] = y[l].algebraic_mul(gain[l]);
                }
            }
            for v in 0..V {
                // SAFETY: `i < n <= io[v].len()` for every `v in 0..V`.
                unsafe { *ptrs[v].add(i) = [y[v * 2], y[v * 2 + 1]] };
            }
        }
    } else {
        let inv_n = 1.0f32 / (n as f32);
        let (da1, da2, da3) = (
            delta(&st.tgt_a1, &a1, inv_n),
            delta(&st.tgt_a2, &a2, inv_n),
            delta(&st.tgt_a3, &a3, inv_n),
        );
        let (da1_b, da2_b, da3_b) = if TWO_STAGE {
            (
                delta(&st.tgt_a1_b, &a1_b, inv_n),
                delta(&st.tgt_a2_b, &a2_b, inv_n),
                delta(&st.tgt_a3_b, &a3_b, inv_n),
            )
        } else {
            ([0.0; L], [0.0; L], [0.0; L])
        };
        let (dm0, dm1, dm2) = if LP_ONLY {
            ([0.0; L], [0.0; L], [0.0; L])
        } else {
            (
                delta(&st.tgt_m0, &m0, inv_n),
                delta(&st.tgt_m1, &m1, inv_n),
                delta(&st.tgt_m2, &m2, inv_n),
            )
        };
        let (dm0_b, dm1_b, dm2_b) = if TWO_STAGE && !LP_ONLY {
            (
                delta(&st.tgt_m0_b, &m0_b, inv_n),
                delta(&st.tgt_m1_b, &m1_b, inv_n),
                delta(&st.tgt_m2_b, &m2_b, inv_n),
            )
        } else {
            ([0.0; L], [0.0; L], [0.0; L])
        };
        let dgain = if has_gain {
            delta(&st.tgt_gain, &gain, inv_n)
        } else {
            [0.0; L]
        };

        for i in 0..n {
            step_vec(&mut a1, &da1);
            step_vec(&mut a2, &da2);
            step_vec(&mut a3, &da3);
            if !LP_ONLY {
                step_vec(&mut m0, &dm0);
                step_vec(&mut m1, &dm1);
                step_vec(&mut m2, &dm2);
            }
            if TWO_STAGE {
                step_vec(&mut a1_b, &da1_b);
                step_vec(&mut a2_b, &da2_b);
                step_vec(&mut a3_b, &da3_b);
                if !LP_ONLY {
                    step_vec(&mut m0_b, &dm0_b);
                    step_vec(&mut m1_b, &dm1_b);
                    step_vec(&mut m2_b, &dm2_b);
                }
            }
            let mut vin = [0.0f32; L];
            for v in 0..V {
                // SAFETY: `i < n <= io[v].len()` for every `v in 0..V`.
                let [l, r] = unsafe { *ptrs[v].add(i) };
                (vin[v * 2], vin[v * 2 + 1]) = (l, r);
            }
            let mut y = svf_stage_step::<L, LP_ONLY>(
                vin,
                &mut ic1,
                &mut ic2,
                [&a1, &a2, &a3],
                [&m0, &m1, &m2],
            );
            if TWO_STAGE {
                y = svf_stage_step::<L, LP_ONLY>(
                    y,
                    &mut ic1_b,
                    &mut ic2_b,
                    [&a1_b, &a2_b, &a3_b],
                    [&m0_b, &m1_b, &m2_b],
                );
            }
            if has_gain {
                step_vec(&mut gain, &dgain);
                for l in 0..L {
                    y[l] = y[l].algebraic_mul(gain[l]);
                }
            }
            for v in 0..V {
                // SAFETY: `i < n <= io[v].len()` for every `v in 0..V`.
                unsafe { *ptrs[v].add(i) = [y[v * 2], y[v * 2 + 1]] };
            }
        }
        (st.a1, st.a2, st.a3) = (st.tgt_a1, st.tgt_a2, st.tgt_a3);
        if !LP_ONLY {
            (st.m0, st.m1, st.m2) = (st.tgt_m0, st.tgt_m1, st.tgt_m2);
        }
        if TWO_STAGE {
            (st.a1_b, st.a2_b, st.a3_b) = (st.tgt_a1_b, st.tgt_a2_b, st.tgt_a3_b);
            if !LP_ONLY {
                (st.m0_b, st.m1_b, st.m2_b) = (st.tgt_m0_b, st.tgt_m1_b, st.tgt_m2_b);
            }
        }
        if has_gain {
            st.gain = st.tgt_gain;
        }
        st.modulating = false;
    }

    (st.ic1, st.ic2) = (ic1, ic2);
    if TWO_STAGE {
        (st.ic1_b, st.ic2_b) = (ic1_b, ic2_b);
    }
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2,fma")]
fn svf_4voice_fused_avx2<const TWO_STAGE: bool, const LP_ONLY: bool>(
    state: &mut SvfFusedState<8>,
    io: [&mut [[f32; 2]]; 4],
) {
    svf_fused_run_inner::<4, 8, TWO_STAGE, LP_ONLY>(state, io);
}

#[inline]
fn svf_fused_dispatch<
    const V: usize,
    const L: usize,
    const TWO_STAGE: bool,
    const LP_ONLY: bool,
>(
    state: &mut SvfFusedState<L>,
    io: [&mut [[f32; 2]]; V],
) {
    struct Work<'a, const V: usize, const L: usize, const TWO_STAGE: bool, const LP_ONLY: bool> {
        state: &'a mut SvfFusedState<L>,
        io: [&'a mut [[f32; 2]]; V],
    }
    impl<const V: usize, const L: usize, const TWO_STAGE: bool, const LP_ONLY: bool> Vectorize
        for Work<'_, V, L, TWO_STAGE, LP_ONLY>
    {
        type Output = ();
        #[inline(always)]
        fn run(self) {
            svf_fused_run_inner::<V, L, TWO_STAGE, LP_ONLY>(self.state, self.io);
        }
    }
    vectorize(Work::<V, L, TWO_STAGE, LP_ONLY> { state, io });
}

/// Processes 4 stereo voices in a single pass through a 1-stage or 2-stage Cytomic SVF
/// (dispatches at AVX2+FMA on x86_64 to avoid 8-lane ZMM SLP regression).
#[inline]
pub fn svf_4voice_fused_block<const TWO_STAGE: bool, const LP_ONLY: bool>(
    state: &mut SvfFusedState<8>,
    io: [&mut [[f32; 2]]; 4],
) {
    #[cfg(target_arch = "x86_64")]
    if tier() >= Tier::Avx2 {
        // SAFETY: `tier() >= Tier::Avx2` guarantees AVX2 + FMA.
        unsafe { svf_4voice_fused_avx2::<TWO_STAGE, LP_ONLY>(state, io) };
        return;
    }
    svf_fused_dispatch::<4, 8, TWO_STAGE, LP_ONLY>(state, io);
}

/// Processes 8 stereo voices in a single pass through a 1-stage or 2-stage Cytomic SVF
/// (16-lane AVX-512 when available, else 2× 4-voice AVX2).
#[inline]
pub fn svf_8voice_fused_block<const TWO_STAGE: bool, const LP_ONLY: bool>(
    state: &mut SvfFusedState<16>,
    io: [&mut [[f32; 2]]; 8],
) {
    if tier() == Tier::Avx512 {
        svf_fused_dispatch::<8, 16, TWO_STAGE, LP_ONLY>(state, io);
        return;
    }
    let [b0, b1, b2, b3, b4, b5, b6, b7] = io;
    let (mut lo, mut hi) = (SvfFusedState::<8>::default(), SvfFusedState::<8>::default());
    macro_rules! split {
        ($($f:ident),+) => { $(lo.$f.copy_from_slice(&state.$f[..8]); hi.$f.copy_from_slice(&state.$f[8..]);)+ };
    }
    split!(
        ic1, ic2, a1, a2, a3, m0, m1, m2, tgt_a1, tgt_a2, tgt_a3, tgt_m0, tgt_m1, tgt_m2, ic1_b,
        ic2_b, a1_b, a2_b, a3_b, m0_b, m1_b, m2_b, tgt_a1_b, tgt_a2_b, tgt_a3_b, tgt_m0_b,
        tgt_m1_b, tgt_m2_b, gain, tgt_gain
    );
    (lo.modulating, hi.modulating) = (state.modulating, state.modulating);
    (lo.has_gain, hi.has_gain) = (state.has_gain, state.has_gain);
    svf_4voice_fused_block::<TWO_STAGE, LP_ONLY>(&mut lo, [b0, b1, b2, b3]);
    svf_4voice_fused_block::<TWO_STAGE, LP_ONLY>(&mut hi, [b4, b5, b6, b7]);
    macro_rules! join {
        ($($f:ident),+) => { $(state.$f[..8].copy_from_slice(&lo.$f); state.$f[8..].copy_from_slice(&hi.$f);)+ };
    }
    join!(ic1, ic2, ic1_b, ic2_b);
    state.modulating = false;
}

// ---------------------------------------------------------------------------
// 7. Batched One-Pole (4-voice / 8-voice branchless LP/HP f64 SoA)
// ---------------------------------------------------------------------------

/// Per-voice parameters for batched one-pole filtering (`[one_minus_a, x_scale, y_scale]`).
#[derive(Clone, Copy, Debug)]
pub struct OnePoleVoiceParams {
    pub one_minus_a: f64,
    pub x_scale: f64,
    pub y_scale: f64,
}

fn one_pole_nvoice_vec<const V: usize, const L: usize>(
    io: [&mut [[f32; 2]]; V],
    states: [&mut [f64; 2]; V],
    params: [OnePoleVoiceParams; V],
) {
    struct Work<'a, const V: usize, const L: usize>(
        [&'a mut [[f32; 2]]; V],
        [&'a mut [f64; 2]; V],
        [OnePoleVoiceParams; V],
    );
    impl<const V: usize, const L: usize> Vectorize for Work<'_, V, L> {
        type Output = ();
        #[inline(always)]
        fn run(self) {
            let (io, states, params) = (self.0, self.1, self.2);
            let n = io.iter().map(|b| b.len()).min().unwrap_or(0);
            if n == 0 {
                return;
            }
            let ptrs: [*mut [f32; 2]; V] = std::array::from_fn(|v| io[v].as_mut_ptr());
            let mut st: [f64; L] = std::array::from_fn(|l| states[l >> 1][l & 1]);
            let oma: [f64; L] = std::array::from_fn(|l| params[l >> 1].one_minus_a);
            let xs: [f64; L] = std::array::from_fn(|l| params[l >> 1].x_scale);
            let ys: [f64; L] = std::array::from_fn(|l| params[l >> 1].y_scale);
            for i in 0..n {
                let mut x = [0.0f64; L];
                for v in 0..V {
                    // SAFETY: `i < n <= io[v].len()` for every `v in 0..V`.
                    let [l, r] = unsafe { *ptrs[v].add(i) };
                    (x[v * 2], x[v * 2 + 1]) = (f64::from(l), f64::from(r));
                }
                let mut out = [0.0f64; L];
                for l in 0..L {
                    let y = oma[l]
                        .algebraic_mul(x[l].algebraic_sub(st[l]))
                        .algebraic_add(st[l]);
                    st[l] = y;
                    out[l] = xs[l]
                        .algebraic_mul(x[l])
                        .algebraic_add(ys[l].algebraic_mul(y));
                }
                for v in 0..V {
                    // SAFETY: `i < n <= io[v].len()` for every `v in 0..V`.
                    unsafe { *ptrs[v].add(i) = [out[v * 2] as f32, out[v * 2 + 1] as f32] };
                }
            }
            for v in 0..V {
                states[v][0] = super::fx::flush_f64(st[v * 2]);
                states[v][1] = super::fx::flush_f64(st[v * 2 + 1]);
            }
        }
    }
    vectorize(Work::<V, L>(io, states, params));
}

#[inline]
pub fn one_pole_4voice_block(
    io: [&mut [[f32; 2]]; 4],
    states: [&mut [f64; 2]; 4],
    params: [OnePoleVoiceParams; 4],
) {
    one_pole_nvoice_vec::<4, 8>(io, states, params);
}

#[inline]
pub fn one_pole_8voice_block(
    io: [&mut [[f32; 2]]; 8],
    states: [&mut [f64; 2]; 8],
    params: [OnePoleVoiceParams; 8],
) {
    if tier() == Tier::Avx512 {
        one_pole_nvoice_vec::<8, 16>(io, states, params);
        return;
    }
    let (
        [b0, b1, b2, b3, b4, b5, b6, b7],
        [s0, s1, s2, s3, s4, s5, s6, s7],
        [p0, p1, p2, p3, p4, p5, p6, p7],
    ) = (io, states, params);
    one_pole_nvoice_vec::<4, 8>([b0, b1, b2, b3], [s0, s1, s2, s3], [p0, p1, p2, p3]);
    one_pole_nvoice_vec::<4, 8>([b4, b5, b6, b7], [s4, s5, s6, s7], [p4, p5, p6, p7]);
}

// ---------------------------------------------------------------------------
// 8. Batched Zero-Delay Ladder (4-voice 8-lane f32 AVX2+FMA, bit-exact with ladder_block_avx2)
// ---------------------------------------------------------------------------

/// Per-voice coefficients for [`ladder_4voice_block`] / [`ladder_8voice_block`].
#[derive(Clone, Copy, Debug)]
pub struct LadderVoiceParams {
    pub a: f64,
    pub k_in: f64,
    pub k_held: f64,
    pub inv_1pgc: f64,
    pub gcm1: f64,
    pub gc_r2m1: f64,
    pub w: [f64; 5],
    pub gain: f64,
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2,fma")]
fn ladder_4voice_avx2(
    io: [&mut [[f32; 2]]; 4],
    states: [&mut [[f64; 5]; 2]; 4],
    params: [LadderVoiceParams; 4],
) {
    use std::arch::x86_64::*;
    let n = io.iter().map(|b| b.len()).min().unwrap_or(0);
    if n == 0 {
        return;
    }
    let ptrs: [*mut [f32; 2]; 4] = std::array::from_fn(|v| io[v].as_mut_ptr());
    let pack = |f: fn(&LadderVoiceParams) -> f32| -> __m256 {
        let arr: [f32; 8] = std::array::from_fn(|l| f(&params[l >> 1]));
        // SAFETY: `arr` is 8 contiguous `f32` values.
        unsafe { _mm256_loadu_ps(arr.as_ptr()) }
    };
    let va = pack(|p| p.a as f32);
    let va2 = pack(|p| (p.a * p.a) as f32);
    let va3 = pack(|p| (p.a * p.a * p.a) as f32);
    let va4 = pack(|p| {
        let a2 = p.a * p.a;
        (a2 * a2) as f32
    });
    let v_oma = pack(|p| (1.0 - p.a) as f32);
    let vgain = pack(|p| p.gain as f32);
    let vk_in = pack(|p| p.k_in as f32);
    let vk_q3 = pack(|p| {
        let oma = 1.0 - p.a;
        (if oma > 1e-12 { p.k_held / oma } else { 0.0 }) as f32
    });
    let vinv_1pgc = pack(|p| p.inv_1pgc as f32);
    let vneg_gcm1_inv = pack(|p| (-p.gcm1 * p.inv_1pgc) as f32);
    let vc_fb0 = pack(|p| (1.0 + p.gc_r2m1 * p.inv_1pgc) as f32);
    let vc_sc = pack(|p| (p.gc_r2m1 * (1.0 - p.gcm1 * p.inv_1pgc)) as f32);
    let vw: [__m256; 5] = std::array::from_fn(|k| {
        let arr: [f32; 8] = std::array::from_fn(|l| params[l >> 1].w[k] as f32);
        // SAFETY: `arr` is 8 contiguous `f32` values.
        unsafe { _mm256_loadu_ps(arr.as_ptr()) }
    });
    let (v2, pos24, neg24) = (
        _mm256_set1_ps(2.0),
        _mm256_set1_ps(24.0),
        _mm256_set1_ps(-24.0),
    );
    let (one, inv48, sign_mask) = (
        _mm256_set1_ps(1.0),
        _mm256_set1_ps(1.0 / 48.0),
        _mm256_set1_ps(-0.0),
    );
    let [mut s0, mut s1, mut s2, mut s3, mut sc]: [__m256; 5] = std::array::from_fn(|k| {
        let arr: [f32; 8] = std::array::from_fn(|l| states[l >> 1][l & 1][k] as f32);
        // SAFETY: `arr` is 8 contiguous `f32` values.
        unsafe { _mm256_loadu_ps(arr.as_ptr()) }
    });
    let lp4_only = params
        .iter()
        .all(|p| p.w[0] == 0.0 && p.w[1] == 0.0 && p.w[2] == 0.0 && p.w[3] == 0.0);

    for i in 0..n {
        let mut x = [0.0f32; 8];
        for v in 0..4 {
            // SAFETY: `i < n <= io[v].len()` for every `v in 0..4`.
            let [l, r] = unsafe { *ptrs[v].add(i) };
            (x[v * 2], x[v * 2 + 1]) = (l, r);
        }
        // SAFETY: `x` is 8 contiguous `f32` values.
        let vx = unsafe { _mm256_loadu_ps(x.as_ptr()) };
        let q0 = _mm256_mul_ps(v_oma, s0);
        let q1 = _mm256_fmadd_ps(va, q0, _mm256_mul_ps(v_oma, s1));
        let q2 = _mm256_fmadd_ps(va, q1, _mm256_mul_ps(v_oma, s2));
        let q3 = _mm256_fmadd_ps(va, q2, _mm256_mul_ps(v_oma, s3));
        let inp = _mm256_mul_ps(vgain, vx);
        let fb0 = _mm256_fmadd_ps(vk_in, inp, _mm256_mul_ps(vk_q3, q3));
        let fb = _mm256_fmadd_ps(vc_fb0, fb0, _mm256_mul_ps(vc_sc, sc));
        sc = _mm256_fmadd_ps(vinv_1pgc, fb0, _mm256_mul_ps(vneg_gcm1_inv, sc));

        let raw_v = _mm256_sub_ps(inp, fb);
        let vc = _mm256_min_ps(_mm256_max_ps(raw_v, neg24), pos24);
        let v = _mm256_mul_ps(
            vc,
            _mm256_fnmadd_ps(_mm256_andnot_ps(sign_mask, vc), inv48, one),
        );

        let p0 = _mm256_fmadd_ps(va, v, q0);
        let p1 = _mm256_fmadd_ps(va2, v, q1);
        let p2 = _mm256_fmadd_ps(va3, v, q2);
        let p3 = _mm256_fmadd_ps(va4, v, q3);
        s0 = _mm256_fmsub_ps(v2, p0, s0);
        s1 = _mm256_fmsub_ps(v2, p1, s1);
        s2 = _mm256_fmsub_ps(v2, p2, s2);
        s3 = _mm256_fmsub_ps(v2, p3, s3);

        let out = if lp4_only {
            _mm256_mul_ps(vw[4], p3)
        } else {
            _mm256_fmadd_ps(
                vw[4],
                p3,
                _mm256_fmadd_ps(
                    vw[3],
                    p2,
                    _mm256_fmadd_ps(
                        vw[2],
                        p1,
                        _mm256_fmadd_ps(vw[1], p0, _mm256_mul_ps(vw[0], v)),
                    ),
                ),
            )
        };
        let mut y = [0.0f32; 8];
        // SAFETY: `y` is 8 contiguous `f32` values.
        unsafe { _mm256_storeu_ps(y.as_mut_ptr(), out) };
        for v in 0..4 {
            // SAFETY: `i < n <= io[v].len()` for every `v in 0..4`.
            unsafe { *ptrs[v].add(i) = [y[v * 2], y[v * 2 + 1]] };
        }
    }
    for (k, reg) in [s0, s1, s2, s3, sc].into_iter().enumerate() {
        let mut tmp = [0.0f32; 8];
        // SAFETY: `tmp` is 8 contiguous `f32` values.
        unsafe { _mm256_storeu_ps(tmp.as_mut_ptr(), reg) };
        for v in 0..4 {
            states[v][0][k] = super::fx::flush_f64(f64::from(tmp[v * 2]));
            states[v][1][k] = super::fx::flush_f64(f64::from(tmp[v * 2 + 1]));
        }
    }
}

/// Processes 4 stereo voices in lockstep through the zero-delay 4-pole resonant ladder
/// (bit-exact with [`ladder_block`] on AVX2+ and scalar fallback).
#[inline]
pub fn ladder_4voice_block(
    io: [&mut [[f32; 2]]; 4],
    states: [&mut [[f64; 5]; 2]; 4],
    params: [LadderVoiceParams; 4],
) {
    #[cfg(target_arch = "x86_64")]
    if tier() >= Tier::Avx2 {
        // SAFETY: `tier() >= Tier::Avx2` guarantees AVX2 + FMA.
        unsafe { ladder_4voice_avx2(io, states, params) };
        return;
    }
    for ((buf, st), p) in io.into_iter().zip(states).zip(params) {
        ladder_block(
            buf, st, p.a, p.k_in, p.k_held, p.inv_1pgc, p.gcm1, p.gc_r2m1, p.w, p.gain,
        );
    }
}

/// Processes 8 stereo voices as 2× 4-voice AVX2 blocks.
#[inline]
pub fn ladder_8voice_block(
    io: [&mut [[f32; 2]]; 8],
    states: [&mut [[f64; 5]; 2]; 8],
    params: [LadderVoiceParams; 8],
) {
    let (
        [b0, b1, b2, b3, b4, b5, b6, b7],
        [s0, s1, s2, s3, s4, s5, s6, s7],
        [p0, p1, p2, p3, p4, p5, p6, p7],
    ) = (io, states, params);
    ladder_4voice_block([b0, b1, b2, b3], [s0, s1, s2, s3], [p0, p1, p2, p3]);
    ladder_4voice_block([b4, b5, b6, b7], [s4, s5, s6, s7], [p4, p5, p6, p7]);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::simd::{Svf4State, svf_4voice_lp2_block};

    #[derive(Clone, Copy)]
    enum Svf4Mode {
        Low,
        High,
        Band,
        Notch,
        Peak,
        Bell(f32),
        LowShelf(f32),
        HighShelf(f32),
    }

    fn cytomic_svf_coeffs(mode: Svf4Mode, hz: f32, k: f32, rate: f32) -> [f32; 6] {
        let base_g = (std::f32::consts::PI * (hz / rate.max(1.0)).clamp(1e-5, 0.49)).tan();
        let k = k.max(1e-4);
        let (g, ke, m0, m1, m2) = match mode {
            Svf4Mode::Low => (base_g, k, 0.0, 0.0, 1.0),
            Svf4Mode::High => (base_g, k, 1.0, -k, -1.0),
            Svf4Mode::Band => (base_g, k, 0.0, 1.0, 0.0),
            Svf4Mode::Notch => (base_g, k, 1.0, -k, 0.0),
            Svf4Mode::Peak => (base_g, k, 1.0, -k, -2.0),
            Svf4Mode::Bell(a) => (base_g, k / a, 1.0, (k / a) * (a * a - 1.0), 0.0),
            Svf4Mode::LowShelf(a) => (base_g / a.sqrt(), k, 1.0, k * (a - 1.0), a * a - 1.0),
            Svf4Mode::HighShelf(a) => (base_g * a.sqrt(), k, a * a, k * (1.0 - a) * a, 1.0 - a * a),
        };
        let a1 = 1.0 / (1.0 + g * (g + ke));
        let a2 = g * a1;
        [a1, a2, g * a2, m0, m1, m2]
    }

    fn set_fused_voice<const L: usize>(
        st: &mut SvfFusedState<L>,
        v: usize,
        cur: [f32; 6],
        tgt: [f32; 6],
        ramp: bool,
    ) {
        let b = v * 2;
        for (dst, val) in [
            (&mut st.a1, cur[0]),
            (&mut st.a2, cur[1]),
            (&mut st.a3, cur[2]),
            (&mut st.m0, cur[3]),
            (&mut st.m1, cur[4]),
            (&mut st.m2, cur[5]),
            (&mut st.a1_b, cur[0]),
            (&mut st.a2_b, cur[1]),
            (&mut st.a3_b, cur[2]),
            (&mut st.m0_b, cur[3]),
            (&mut st.m1_b, cur[4]),
            (&mut st.m2_b, cur[5]),
            (&mut st.tgt_a1, tgt[0]),
            (&mut st.tgt_a2, tgt[1]),
            (&mut st.tgt_a3, tgt[2]),
            (&mut st.tgt_m0, tgt[3]),
            (&mut st.tgt_m1, tgt[4]),
            (&mut st.tgt_m2, tgt[5]),
            (&mut st.tgt_a1_b, tgt[0]),
            (&mut st.tgt_a2_b, tgt[1]),
            (&mut st.tgt_a3_b, tgt[2]),
            (&mut st.tgt_m0_b, tgt[3]),
            (&mut st.tgt_m1_b, tgt[4]),
            (&mut st.tgt_m2_b, tgt[5]),
        ] {
            dst[b..b + 2].fill(val);
        }
        st.modulating |= ramp;
    }

    fn svf_4voice_full_ref<const TWO_STAGE: bool>(
        state: &mut SvfFusedState<8>,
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
            let (mut st_avx, mut st_sc) =
                (SvfFusedState::<8>::default(), SvfFusedState::<8>::default());
            for (v, &m) in chunk.iter().enumerate() {
                let c = cytomic_svf_coeffs(m, 800.0 + 300.0 * v as f32, 0.707, 48_000.0);
                set_fused_voice(&mut st_avx, v, c, c, false);
                set_fused_voice(&mut st_sc, v, c, c, false);
            }
            let (mut a0, mut a1, mut a2, mut a3) =
                (src.clone(), src.clone(), src.clone(), src.clone());
            let (mut s0, mut s1, mut s2, mut s3) =
                (src.clone(), src.clone(), src.clone(), src.clone());
            svf_4voice_fused_block::<false, false>(
                &mut st_avx,
                [&mut a0, &mut a1, &mut a2, &mut a3],
            );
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
        let mut st = SvfFusedState::<8>::default();
        let mut prev_c = cytomic_svf_coeffs(Svf4Mode::Low, 300.0, 0.3, 48_000.0);
        let (mut b0, mut b1, mut b2, mut b3) = (
            vec![[0.5f32; 2]; 256],
            vec![[0.5f32; 2]; 256],
            vec![[0.5f32; 2]; 256],
            vec![[0.5f32; 2]; 256],
        );
        for blk in 0..4 {
            let hz = 300.0 * 2.0f32.powi(blk);
            let next_c = cytomic_svf_coeffs(Svf4Mode::Low, hz, 0.3, 48_000.0);
            for v in 0..4 {
                set_fused_voice(&mut st, v, prev_c, next_c, blk > 0);
            }
            prev_c = next_c;
            let r = blk as usize * 64..(blk as usize + 1) * 64;
            svf_4voice_fused_block::<true, false>(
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
        let mut s8 = SvfFusedState::<16>::default();
        let mut s4a = Svf4State::default();
        let mut s4b = Svf4State::default();
        for v in 0..8 {
            let hz = 400.0 + v as f32 * 550.0;
            let k = 0.25 + v as f32 * 0.2;
            let c = cytomic_svf_coeffs(Svf4Mode::Low, hz, k, 48_000.0);
            set_fused_voice(&mut s8, v, c, c, false);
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
            svf_8voice_fused_block::<false, true>(&mut s8, [b0, b1, b2, b3, b4, b5, b6, b7]);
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
        let mut f8 = SvfFusedState::<16>::default();
        let mut f4a = SvfFusedState::<8>::default();
        let mut f4b = SvfFusedState::<8>::default();
        for (v, &m) in modes.iter().enumerate() {
            let c0 =
                cytomic_svf_coeffs(m, 500.0 + v as f32 * 300.0, 0.5 + v as f32 * 0.15, 48_000.0);
            let c1 =
                cytomic_svf_coeffs(m, 900.0 + v as f32 * 350.0, 0.4 + v as f32 * 0.1, 48_000.0);
            set_fused_voice(&mut f8, v, c0, c1, true);
            if v < 4 {
                set_fused_voice(&mut f4a, v, c0, c1, true);
            } else {
                set_fused_voice(&mut f4b, v - 4, c0, c1, true);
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
            svf_8voice_fused_block::<true, false>(&mut f8, [b0, b1, b2, b3, b4, b5, b6, b7]);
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
