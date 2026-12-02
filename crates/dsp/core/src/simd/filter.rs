//! AVX2+FMA stereo SIMD kernels for nonlinear filters (SallenKey, Huovilainen, Ladder, Cascade).
//!
//! Each kernel processes L+R stereo simultaneously in packed `__m128` (`[L, R, 0, 0]`)
//! registers using hardware FMA, single-instruction `vmovq` stereo load/store,
//! algebraically shortened critical paths (1D-reduced SallenKey Newton, fused
//! `p = a*v + (1-a)*s` Ladder poles, `1/9 + (8/3)/(u²+3)` Padé tanh), and portable
//! fallbacks for non-AVX2 hosts. State is stored as exact `f32` values widened to
//! `f64` at block boundaries (`f64::from(x) as f32 == x` bit-exact) to guarantee
//! block-size invariance.

use super::*;
use crate::Halfband;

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

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2,fma")]
#[allow(clippy::too_many_arguments)]
fn sallen_key_block_avx2(
    io: &mut [[f32; 2]],
    state: &mut [[f64; 6]; 2],
    morph: f64,
    [a, b]: [f64; 2],
    t: f64,
    k: f64,
    gain: f64,
) {
    use std::arch::x86_64::*;

    let m_lo = (morph * gain) as f32;
    let m_hi = ((morph - 1.0) * gain) as f32;
    let inv_2gain = (0.5 / gain) as f32;
    let c64 = 1.0 + 0.5 * t;
    let tc64 = t / c64;
    let half = _mm_set1_ps(0.5);
    let vm_lo = _mm_set1_ps(m_lo);
    let vm_hi = _mm_set1_ps(m_hi);
    let vinv_2g = _mm_set1_ps(inv_2gain);

    let [sl, sr] = *state;
    let mut y1 = unsafe { load_stereo_ps([sl[0] as f32, sr[0] as f32]) };
    let mut y2 = unsafe { load_stereo_ps([sl[1] as f32, sr[1] as f32]) };
    let mut s1 = unsafe { load_stereo_ps([sl[2] as f32, sr[2] as f32]) };
    let mut s2 = unsafe { load_stereo_ps([sl[3] as f32, sr[3] as f32]) };
    let mut p1 = unsafe { load_stereo_ps([sl[4] as f32, sr[4] as f32]) };
    let mut p2 = unsafe { load_stereo_ps([sl[5] as f32, sr[5] as f32]) };

    if k == 0.0 {
        let tc = _mm_set1_ps(tc64 as f32);
        for frame in io.iter_mut() {
            let x = unsafe { load_stereo_ps(*frame) };
            let (in1, in2) = (_mm_mul_ps(vm_lo, x), _mm_mul_ps(vm_hi, x));
            let (u1, u2) = (
                _mm_mul_ps(half, _mm_add_ps(p1, in1)),
                _mm_mul_ps(half, _mm_add_ps(p2, in2)),
            );
            let ny1 = _mm_mul_ps(tc, _mm_sub_ps(u1, s1));
            let ny2 = _mm_mul_ps(
                tc,
                _mm_sub_ps(_mm_sub_ps(_mm_fmadd_ps(half, ny1, s1), u2), s2),
            );
            let mut out = _mm_add_ps(u2, _mm_fmadd_ps(half, ny2, s2));
            s1 = _mm_add_ps(s1, ny1);
            s2 = _mm_add_ps(s2, ny2);
            let ny1 = _mm_mul_ps(tc, _mm_sub_ps(in1, s1));
            let ny2 = _mm_mul_ps(
                tc,
                _mm_sub_ps(_mm_sub_ps(_mm_fmadd_ps(half, ny1, s1), in2), s2),
            );
            out = _mm_add_ps(out, _mm_add_ps(in2, _mm_fmadd_ps(half, ny2, s2)));
            s1 = _mm_add_ps(s1, ny1);
            s2 = _mm_add_ps(s2, ny2);
            (y1, y2, p1, p2) = (ny1, ny2, in1, in2);
            *frame = unsafe { store_stereo_ps(_mm_mul_ps(out, vinv_2g)) };
        }
    } else {
        // Normalized 1D Newton in `v2 = base2 + 0.5*y2`, dividing by `2*c`:
        //   `G(v2)  = (c_lin - b_nl3 / q1) * v2 - r = 0`, `q1 = (bk^2/3)*v2^2 + 1`
        //   `G'(v2) = d_const - d_quad9 * (1 - 4/q1)^2`
        // At the root, `nl(v2) = (v2 - r) / beta`, so `y1` needs no saved `nl`.
        let htc64 = 0.5 * tc64;
        let alpha64 = t * (1.0 - htc64);
        let beta64 = alpha64 / (2.0 * c64);
        let vtc = _mm_set1_ps(tc64 as f32);
        let vhtc = _mm_set1_ps(htc64 as f32);
        let vtc_inv_b = _mm_set1_ps((tc64 / beta64.max(1e-12)) as f32);
        let vbk2_div3 = _mm_set1_ps((b * k * b * k / 3.0) as f32);
        let vb_nl3 = _mm_set1_ps((beta64 * 8.0 * a * b * k / 9.0) as f32);
        let vc_lin = _mm_set1_ps((1.0 - beta64 * k * (1.0 + a * b / 9.0)) as f32);
        let vd_const = _mm_set1_ps((1.0 - beta64 * k) as f32);
        let vd_quad9 = _mm_set1_ps((beta64 * k * a * b / 9.0) as f32);
        let v1 = _mm_set1_ps(1.0);
        let v4 = _mm_set1_ps(4.0);
        let sign_mask = _mm_set1_ps(-0.0);
        let eps1 = _mm_set1_ps(4e-3);
        let eps2 = _mm_set1_ps(2.5e-4);

        macro_rules! newton_step {
            ($v2:expr, $r:expr) => {{
                let inv_q1 = _mm_rcp_ps(_mm_fmadd_ps(vbk2_div3, _mm_mul_ps($v2, $v2), v1));
                let g = _mm_fmsub_ps(_mm_fnmadd_ps(vb_nl3, inv_q1, vc_lin), $v2, $r);
                let tl3 = _mm_fnmadd_ps(v4, inv_q1, v1);
                let df = _mm_fnmadd_ps(vd_quad9, _mm_mul_ps(tl3, tl3), vd_const);
                let dv = _mm_mul_ps(g, _mm_rcp_ps(df));
                $v2 = _mm_sub_ps($v2, dv);
                dv
            }};
        }

        macro_rules! solve_substep {
            ($u1:expr, $base2:expr) => {{
                let u1_m_s1 = _mm_sub_ps($u1, s1);
                let r = _mm_fmadd_ps(
                    vhtc,
                    _mm_fmadd_ps(vhtc, u1_m_s1, _mm_sub_ps(s1, $base2)),
                    $base2,
                );
                let mut v2 = _mm_fmadd_ps(half, y2, $base2);
                let dv = newton_step!(v2, r);
                if (_mm_movemask_ps(_mm_cmplt_ps(_mm_andnot_ps(sign_mask, dv), eps1)) & 0b11)
                    != 0b11
                {
                    for _ in 0..8 {
                        let ndv = newton_step!(v2, r);
                        if (_mm_movemask_ps(_mm_cmplt_ps(_mm_andnot_ps(sign_mask, ndv), eps2))
                            & 0b11)
                            == 0b11
                        {
                            break;
                        }
                    }
                }
                let dy = _mm_sub_ps(v2, $base2);
                y2 = _mm_add_ps(dy, dy);
                y1 = _mm_fnmadd_ps(vtc_inv_b, _mm_sub_ps(v2, r), _mm_mul_ps(vtc, u1_m_s1));
                s1 = _mm_add_ps(s1, y1);
                s2 = _mm_add_ps(s2, y2);
                v2
            }};
        }

        if m_hi == 0.0 {
            for frame in io.iter_mut() {
                let in1 = _mm_mul_ps(vm_lo, unsafe { load_stereo_ps(*frame) });
                let o1 = solve_substep!(_mm_mul_ps(half, _mm_add_ps(p1, in1)), s2);
                let o2 = solve_substep!(in1, s2);
                p1 = in1;
                *frame = unsafe { store_stereo_ps(_mm_mul_ps(_mm_add_ps(o1, o2), vinv_2g)) };
            }
            p2 = _mm_setzero_ps();
        } else {
            for frame in io.iter_mut() {
                let x = unsafe { load_stereo_ps(*frame) };
                let (in1, in2) = (_mm_mul_ps(vm_lo, x), _mm_mul_ps(vm_hi, x));
                let u1 = _mm_mul_ps(half, _mm_add_ps(p1, in1));
                let u2 = _mm_mul_ps(half, _mm_add_ps(p2, in2));
                let o1 = solve_substep!(u1, _mm_add_ps(u2, s2));
                let o2 = solve_substep!(in1, _mm_add_ps(in2, s2));
                (p1, p2) = (in1, in2);
                *frame = unsafe { store_stereo_ps(_mm_mul_ps(_mm_add_ps(o1, o2), vinv_2g)) };
            }
        }
    }
    let (y1a, y2a, s1a, s2a, p1a, p2a) = unsafe {
        (
            store_stereo_ps(y1),
            store_stereo_ps(y2),
            store_stereo_ps(s1),
            store_stereo_ps(s2),
            store_stereo_ps(p1),
            store_stereo_ps(p2),
        )
    };
    *state = [
        [
            f64::from(y1a[0]),
            f64::from(y2a[0]),
            f64::from(s1a[0]),
            f64::from(s2a[0]),
            f64::from(p1a[0]),
            f64::from(p2a[0]),
        ],
        [
            f64::from(y1a[1]),
            f64::from(y2a[1]),
            f64::from(s1a[1]),
            f64::from(s2a[1]),
            f64::from(p1a[1]),
            f64::from(p2a[1]),
        ],
    ];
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
    let m_lo = morph * gain;
    let m_hi = (morph - 1.0) * gain;
    let inv_2gain = 0.5 / gain;
    let c = 1.0 + 0.5 * t;
    let [
        [mut ly1, mut ly2, mut ls1, mut ls2, mut lp1, mut lp2],
        [mut ry1, mut ry2, mut rs1, mut rs2, mut rp1, mut rp2],
    ] = *state;

    if k == 0.0 {
        let tc = t / c;
        for frame in io {
            let (xl, xr) = (f64::from(frame[0]), f64::from(frame[1]));
            let (in1_l, in2_l) = (m_lo.algebraic_mul(xl), m_hi.algebraic_mul(xl));
            let (in1_r, in2_r) = (m_lo.algebraic_mul(xr), m_hi.algebraic_mul(xr));
            let (u1_l, u2_l) = (0.5 * (lp1 + in1_l), 0.5 * (lp2 + in2_l));
            let (u1_r, u2_r) = (0.5 * (rp1 + in1_r), 0.5 * (rp2 + in2_r));
            let (ny1_l, ny1_r) = (tc.algebraic_mul(u1_l - ls1), tc.algebraic_mul(u1_r - rs1));
            let v1_l = 0.5f64.algebraic_mul(ny1_l).algebraic_add(ls1);
            let v1_r = 0.5f64.algebraic_mul(ny1_r).algebraic_add(rs1);
            let ny2_l = tc.algebraic_mul(v1_l - u2_l - ls2);
            let ny2_r = tc.algebraic_mul(v1_r - u2_r - rs2);
            let mut out_l = u2_l + 0.5f64.algebraic_mul(ny2_l).algebraic_add(ls2);
            let mut out_r = u2_r + 0.5f64.algebraic_mul(ny2_r).algebraic_add(rs2);
            ls1 += ny1_l;
            ls2 += ny2_l;
            rs1 += ny1_r;
            rs2 += ny2_r;
            let (ny1_l, ny1_r) = (tc.algebraic_mul(in1_l - ls1), tc.algebraic_mul(in1_r - rs1));
            let v1_l = 0.5f64.algebraic_mul(ny1_l).algebraic_add(ls1);
            let v1_r = 0.5f64.algebraic_mul(ny1_r).algebraic_add(rs1);
            let ny2_l = tc.algebraic_mul(v1_l - in2_l - ls2);
            let ny2_r = tc.algebraic_mul(v1_r - in2_r - rs2);
            out_l += in2_l + 0.5f64.algebraic_mul(ny2_l).algebraic_add(ls2);
            out_r += in2_r + 0.5f64.algebraic_mul(ny2_r).algebraic_add(rs2);
            ls1 += ny1_l;
            ls2 += ny2_l;
            rs1 += ny1_r;
            rs2 += ny2_r;
            (ly1, ly2, lp1, lp2) = (ny1_l, ny2_l, in1_l, in2_l);
            (ry1, ry2, rp1, rp2) = (ny1_r, ny2_r, in1_r, in2_r);
            frame[0] = (out_l * inv_2gain) as f32;
            frame[1] = (out_r * inv_2gain) as f32;
        }
        *state = [
            [ly1, ly2, ls1, ls2, lp1, lp2],
            [ry1, ry2, rs1, rs2, rp1, rp2],
        ];
        return;
    }

    let bk = b * k;
    let a_div_3 = a * (1.0 / 3.0);
    let t_half_k = t * 0.5 * k;
    let t_half_k_ab = t_half_k * a * b;
    let c2 = c * c;
    let ht = 0.5 * t;
    let mut y1 = [ly1, ry1];
    let mut y2 = [ly2, ry2];
    let mut s1 = [ls1, rs1];
    let mut s2 = [ls2, rs2];
    let solve = |u1: [f64; 2],
                 u2: [f64; 2],
                 y1: &mut [f64; 2],
                 y2: &mut [f64; 2],
                 s1: &mut [f64; 2],
                 s2: &mut [f64; 2]|
     -> [f64; 2] {
        let base2 = [u2[0] + s2[0], u2[1] + s2[1]];
        let u1_m_s1 = [u1[0] - s1[0], u1[1] - s1[1]];
        let s1_m_b2 = [s1[0] - base2[0], s1[1] - base2[1]];
        for _ in 0..20 {
            let mut max_err = 0.0f64;
            for ch in 0..2 {
                let sum2 = 0.5f64.algebraic_mul(y2[ch]).algebraic_add(base2[ch]);
                let u = bk.algebraic_mul(sum2);
                let u2v = u.algebraic_mul(u);
                let inv_p = 1.0 / 3.0f64.algebraic_mul(u2v).algebraic_add(9.0);
                let sh = a_div_3
                    .algebraic_mul(u)
                    .algebraic_mul(u2v + 27.0)
                    .algebraic_mul(inv_p);
                let tl = (u2v - 9.0).algebraic_mul(inv_p);
                let nl = k.algebraic_mul(sum2).algebraic_add(sh);
                let j12 = t_half_k_ab
                    .algebraic_mul(tl.algebraic_mul(tl))
                    .algebraic_add(t_half_k);
                let f1 = c
                    .algebraic_mul(y1[ch])
                    .algebraic_add(t.algebraic_mul(nl - u1_m_s1[ch]));
                let f2 = c.algebraic_mul(y2[ch])
                    - t.algebraic_mul(
                        nl.algebraic_add(0.5f64.algebraic_mul(y1[ch]).algebraic_add(s1_m_b2[ch])),
                    );
                let inv_det = 1.0 / (c2 - j12);
                let d1 = (f1.algebraic_mul(c - j12) - f2.algebraic_mul(j12)).algebraic_mul(inv_det);
                let d2 = f2
                    .algebraic_mul(c)
                    .algebraic_add(f1.algebraic_mul(ht))
                    .algebraic_mul(inv_det);
                y1[ch] -= d1;
                y2[ch] -= d2;
                max_err = max_err.max(d1.abs().max(d2.abs()));
            }
            if max_err < 1e-6 {
                break;
            }
        }
        s1[0] += y1[0];
        s1[1] += y1[1];
        s2[0] += y2[0];
        s2[1] += y2[1];
        [
            0.5f64.algebraic_mul(y2[0]).algebraic_add(base2[0]),
            0.5f64.algebraic_mul(y2[1]).algebraic_add(base2[1]),
        ]
    };
    for frame in io {
        let (xl, xr) = (f64::from(frame[0]), f64::from(frame[1]));
        let (in1_l, in2_l) = (m_lo.algebraic_mul(xl), m_hi.algebraic_mul(xl));
        let (in1_r, in2_r) = (m_lo.algebraic_mul(xr), m_hi.algebraic_mul(xr));
        let o1 = solve(
            [0.5 * (lp1 + in1_l), 0.5 * (rp1 + in1_r)],
            [0.5 * (lp2 + in2_l), 0.5 * (rp2 + in2_r)],
            &mut y1,
            &mut y2,
            &mut s1,
            &mut s2,
        );
        let o2 = solve(
            [in1_l, in1_r],
            [in2_l, in2_r],
            &mut y1,
            &mut y2,
            &mut s1,
            &mut s2,
        );
        (lp1, lp2, rp1, rp2) = (in1_l, in2_l, in1_r, in2_r);
        frame[0] = ((o1[0] + o2[0]) * inv_2gain) as f32;
        frame[1] = ((o1[1] + o2[1]) * inv_2gain) as f32;
    }
    *state = [
        [y1[0], y2[0], s1[0], s2[0], lp1, lp2],
        [y1[1], y2[1], s1[1], s2[1], rp1, rp2],
    ];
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

    let [sl, sr] = *state;
    let mut s0 = unsafe { load_stereo_ps([sl[0] as f32, sr[0] as f32]) };
    let mut s1 = unsafe { load_stereo_ps([sl[1] as f32, sr[1] as f32]) };
    let mut s2 = unsafe { load_stereo_ps([sl[2] as f32, sr[2] as f32]) };
    let mut s3 = unsafe { load_stereo_ps([sl[3] as f32, sr[3] as f32]) };
    let mut s4 = unsafe { load_stereo_ps([sl[4] as f32, sr[4] as f32]) };

    macro_rules! run_steps {
        ($lp4:expr) => {{
            let mut step = |frame: [f32; 2]| -> [f32; 2] {
                let x = unsafe { load_stereo_ps(frame) };
                let u = _mm_fmsub_ps(vlift, x, _mm_mul_ps(vk, s4));
                let u2 = _mm_mul_ps(u, u);
                // `(u²+27)/(9u²+27) = 1/9 + (8/3)/(u²+3)` saves 2 serial ops per oversampled sample.
                let inv_q = _mm_rcp_ps(_mm_add_ps(u2, v3));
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

    if lp4_only {
        run_steps!(true);
    } else {
        run_steps!(false);
    }

    let a0 = unsafe { store_stereo_ps(s0) };
    let a1 = unsafe { store_stereo_ps(s1) };
    let a2 = unsafe { store_stereo_ps(s2) };
    let a3 = unsafe { store_stereo_ps(s3) };
    let a4 = unsafe { store_stereo_ps(s4) };
    *state = [
        [
            f64::from(a0[0]),
            f64::from(a1[0]),
            f64::from(a2[0]),
            f64::from(a3[0]),
            f64::from(a4[0]),
        ],
        [
            f64::from(a0[1]),
            f64::from(a1[1]),
            f64::from(a2[1]),
            f64::from(a3[1]),
            f64::from(a4[1]),
        ],
    ];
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
    let (g1, g2, h) = (g / 1.3, 0.3 * g / 1.3, 1.0 - g);
    let k = 4.0 * feedback;
    let lift_in = (1.0 + k * fat) * gain;
    let makeup = 1.0 / huovilainen_saturate_scalar(gain).max(1e-9);
    let [w0, w1, w2, w3, w4] = weights.map(|w| w * makeup);
    let [mut s_l, mut s_r] = *state;
    let mut run = |frame: [f32; 2]| {
        let tl = huovilainen_saturate_scalar(
            lift_in.algebraic_mul(f64::from(frame[0])) - k.algebraic_mul(s_l[4]),
        );
        let tr = huovilainen_saturate_scalar(
            lift_in.algebraic_mul(f64::from(frame[1])) - k.algebraic_mul(s_r[4]),
        );
        let yl0 = tl.algebraic_mul(g1).algebraic_add(s_l[0]);
        let yr0 = tr.algebraic_mul(g1).algebraic_add(s_r[0]);
        s_l[0] = h.algebraic_mul(yl0).algebraic_add(tl.algebraic_mul(g2));
        s_r[0] = h.algebraic_mul(yr0).algebraic_add(tr.algebraic_mul(g2));
        let yl1 = yl0.algebraic_mul(g1).algebraic_add(s_l[1]);
        let yr1 = yr0.algebraic_mul(g1).algebraic_add(s_r[1]);
        s_l[1] = h.algebraic_mul(yl1).algebraic_add(yl0.algebraic_mul(g2));
        s_r[1] = h.algebraic_mul(yr1).algebraic_add(yr0.algebraic_mul(g2));
        let yl2 = yl1.algebraic_mul(g1).algebraic_add(s_l[2]);
        let yr2 = yr1.algebraic_mul(g1).algebraic_add(s_r[2]);
        s_l[2] = h.algebraic_mul(yl2).algebraic_add(yl1.algebraic_mul(g2));
        s_r[2] = h.algebraic_mul(yr2).algebraic_add(yr1.algebraic_mul(g2));
        let yl3 = yl2.algebraic_mul(g1).algebraic_add(s_l[3]);
        let yr3 = yr2.algebraic_mul(g1).algebraic_add(s_r[3]);
        s_l[3] = h.algebraic_mul(yl3).algebraic_add(yl2.algebraic_mul(g2));
        s_r[3] = h.algebraic_mul(yr3).algebraic_add(yr2.algebraic_mul(g2));
        s_l[4] = yl3;
        s_r[4] = yr3;
        let ml = w0
            .algebraic_mul(tl)
            .algebraic_add(w1.algebraic_mul(yl0))
            .algebraic_add(w2.algebraic_mul(yl1))
            .algebraic_add(w3.algebraic_mul(yl2))
            .algebraic_add(w4.algebraic_mul(yl3));
        let mr = w0
            .algebraic_mul(tr)
            .algebraic_add(w1.algebraic_mul(yr0))
            .algebraic_add(w2.algebraic_mul(yr1))
            .algebraic_add(w3.algebraic_mul(yr2))
            .algebraic_add(w4.algebraic_mul(yr3));
        [ml as f32, mr as f32]
    };
    match halfband {
        Some(hb) => hb.process(io, &mut run),
        None => io.iter_mut().for_each(|frame| *frame = run(*frame)),
    }
    *state = [s_l, s_r];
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

    let [sl, sr] = *state;
    let mut s0 = unsafe { load_stereo_ps([sl[0] as f32, sr[0] as f32]) };
    let mut s1 = unsafe { load_stereo_ps([sl[1] as f32, sr[1] as f32]) };
    let mut s2 = unsafe { load_stereo_ps([sl[2] as f32, sr[2] as f32]) };
    let mut s3 = unsafe { load_stereo_ps([sl[3] as f32, sr[3] as f32]) };
    let mut sc = unsafe { load_stereo_ps([sl[4] as f32, sr[4] as f32]) };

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

    let a0 = unsafe { store_stereo_ps(s0) };
    let a1 = unsafe { store_stereo_ps(s1) };
    let a2 = unsafe { store_stereo_ps(s2) };
    let a3 = unsafe { store_stereo_ps(s3) };
    let ac = unsafe { store_stereo_ps(sc) };
    *state = [
        [
            f64::from(a0[0]),
            f64::from(a1[0]),
            f64::from(a2[0]),
            f64::from(a3[0]),
            f64::from(ac[0]),
        ],
        [
            f64::from(a0[1]),
            f64::from(a1[1]),
            f64::from(a2[1]),
            f64::from(a3[1]),
            f64::from(ac[1]),
        ],
    ];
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
    [w0, w1, w2, w3, w4]: [f64; 5],
    gain: f64,
) {
    const INV_48: f64 = 1.0 / 48.0;
    let clip = |v: f64| {
        let vc = v.clamp(-24.0, 24.0);
        vc.algebraic_mul(1.0 - vc.abs().algebraic_mul(INV_48))
    };
    let [
        [mut l0, mut l1, mut l2, mut l3, mut lc],
        [mut r0, mut r1, mut r2, mut r3, mut rc],
    ] = *state;
    for frame in io {
        let held_l = a
            .algebraic_mul(
                a.algebraic_mul(a.algebraic_mul(l0).algebraic_add(l1))
                    .algebraic_add(l2),
            )
            .algebraic_add(l3);
        let held_r = a
            .algebraic_mul(
                a.algebraic_mul(a.algebraic_mul(r0).algebraic_add(r1))
                    .algebraic_add(r2),
            )
            .algebraic_add(r3);
        let in_l = gain.algebraic_mul(f64::from(frame[0]));
        let in_r = gain.algebraic_mul(f64::from(frame[1]));
        let fb_l0 = k_in
            .algebraic_mul(in_l)
            .algebraic_add(k_held.algebraic_mul(held_l));
        let fb_r0 = k_in
            .algebraic_mul(in_r)
            .algebraic_add(k_held.algebraic_mul(held_r));
        let low_l = (fb_l0 - lc.algebraic_mul(gcm1)).algebraic_mul(inv_1pgc);
        let low_r = (fb_r0 - rc.algebraic_mul(gcm1)).algebraic_mul(inv_1pgc);
        let fb_l = (lc + low_l).algebraic_mul(gc_r2m1).algebraic_add(fb_l0);
        let fb_r = (rc + low_r).algebraic_mul(gc_r2m1).algebraic_add(fb_r0);
        lc = low_l;
        rc = low_r;
        let (vl, vr) = (clip(in_l - fb_l), clip(in_r - fb_r));
        let (dl0, dr0) = (a.algebraic_mul(vl - l0), a.algebraic_mul(vr - r0));
        let (pl0, pr0) = (dl0 + l0, dr0 + r0);
        (l0, r0) = (pl0 + dl0, pr0 + dr0);
        let (dl1, dr1) = (a.algebraic_mul(pl0 - l1), a.algebraic_mul(pr0 - r1));
        let (pl1, pr1) = (dl1 + l1, dr1 + r1);
        (l1, r1) = (pl1 + dl1, pr1 + dr1);
        let (dl2, dr2) = (a.algebraic_mul(pl1 - l2), a.algebraic_mul(pr1 - r2));
        let (pl2, pr2) = (dl2 + l2, dr2 + r2);
        (l2, r2) = (pl2 + dl2, pr2 + dr2);
        let (dl3, dr3) = (a.algebraic_mul(pl2 - l3), a.algebraic_mul(pr2 - r3));
        let (pl3, pr3) = (dl3 + l3, dr3 + r3);
        (l3, r3) = (pl3 + dl3, pr3 + dr3);
        frame[0] = w0
            .algebraic_mul(vl)
            .algebraic_add(w1.algebraic_mul(pl0))
            .algebraic_add(w2.algebraic_mul(pl1))
            .algebraic_add(w3.algebraic_mul(pl2))
            .algebraic_add(w4.algebraic_mul(pl3)) as f32;
        frame[1] = w0
            .algebraic_mul(vr)
            .algebraic_add(w1.algebraic_mul(pr0))
            .algebraic_add(w2.algebraic_mul(pr1))
            .algebraic_add(w3.algebraic_mul(pr2))
            .algebraic_add(w4.algebraic_mul(pr3)) as f32;
    }
    *state = [[l0, l1, l2, l3, lc], [r0, r1, r2, r3, rc]];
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

    let mut b0 = unsafe { load_stereo_ps([sl[0][0], sr[0][0]]) };
    let mut l0 = unsafe { load_stereo_ps([sl[0][1], sr[0][1]]) };
    let mut b1 = unsafe { load_stereo_ps([sl[1][0], sr[1][0]]) };
    let mut l1 = unsafe { load_stereo_ps([sl[1][1], sr[1][1]]) };
    let mut b2 = unsafe { load_stereo_ps([sl[2][0], sr[2][0]]) };
    let mut l2 = unsafe { load_stereo_ps([sl[2][1], sr[2][1]]) };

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

    let b0a = unsafe { store_stereo_ps(b0) };
    let l0a = unsafe { store_stereo_ps(l0) };
    let b1a = unsafe { store_stereo_ps(b1) };
    let l1a = unsafe { store_stereo_ps(l1) };
    let b2a = unsafe { store_stereo_ps(b2) };
    let l2a = unsafe { store_stereo_ps(l2) };
    *sl = [[b0a[0], l0a[0]], [b1a[0], l1a[0]], [b2a[0], l2a[0]]];
    *sr = [[b0a[1], l0a[1]], [b1a[1], l1a[1]], [b2a[1], l2a[1]]];
}

#[allow(clippy::too_many_arguments)]
fn cascade_block_scalar(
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
    if settled {
        let (gl_v, gr_v) = (*gl, *gr);
        for frame in io.iter_mut() {
            let yl = step_stage(
                step_stage(step_stage(frame[0], &mut sl[0], c0), &mut sl[1], c1),
                &mut sl[2],
                c2,
            );
            let yr = step_stage(
                step_stage(step_stage(frame[1], &mut sr[0], c0), &mut sr[1], c1),
                &mut sr[2],
                c2,
            );
            frame[0] = gl_v * yl;
            frame[1] = gr_v * yr;
        }
    } else {
        for frame in io.iter_mut() {
            let yl = step_stage(
                step_stage(step_stage(frame[0], &mut sl[0], c0), &mut sl[1], c1),
                &mut sl[2],
                c2,
            );
            let yr = step_stage(
                step_stage(step_stage(frame[1], &mut sr[0], c0), &mut sr[1], c1),
                &mut sr[2],
                c2,
            );
            *gl += (gain - *gl) * glide;
            *gr += (gain - *gr) * glide;
            frame[0] = *gl * yl;
            frame[1] = *gr * yr;
        }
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
    let (hs_sin_d, hs_cos_d) = (std::f64::consts::TAU * p.h_step).sin_cos();
    let (ds_sin_d, ds_cos_d) = (std::f64::consts::TAU * p.d_step).sin_cos();
    let (hs_sin, hs_cos) = (hs_sin_d as f32, hs_cos_d as f32);
    let (ds_sin, ds_cos) = (ds_sin_d as f32, ds_cos_d as f32);

    let [mut a1_ic1, mut a1_ic2, mut b1_ic1, mut b1_ic2] = *xover_st;
    let (xa1, xa2, xa3) = (p.xover_a1, p.xover_a2, p.xover_a3);
    let mut hlp = unsafe { load_stereo_ps(*horn_lp_ref) };
    let v_lp_base = _mm_set1_ps(0.61);
    let v_lp_mod = _mm_set1_ps(0.36);
    let v_h_base = _mm_set1_ps(p.h_am_base);
    let v_h_mod = _mm_set1_ps(p.h_am_mod);
    let v_d_base = _mm_set1_ps(p.d_am_base);
    let v_d_mod = _mm_set1_ps(p.d_am_mod);
    let v_mix = _mm_set1_ps(p.mix);
    let full_wet = p.mix == 1.0;

    let mut w = *delay_write;
    let mut peak = 0.0f32;

    // Power-of-two capacity check: guarantees `(idx & mask) < len` for all `idx`.
    let len = mask + 1;
    if horn_buf.len() < len || drum_buf.len() < len {
        return 0.0;
    }

    #[inline(always)]
    fn read_lin(buf: &[f32], w: usize, mask: usize, max_d: f32, d: f32) -> f32 {
        let d = d.max(0.0).min(max_d);
        let i = d as usize;
        let f = d - i as f32;
        let a = buf
            .get(w.wrapping_sub(1 + i) & mask)
            .copied()
            .unwrap_or(0.0);
        let b = buf
            .get(w.wrapping_sub(2 + i) & mask)
            .copied()
            .unwrap_or(0.0);
        a.algebraic_add((b.algebraic_sub(a)).algebraic_mul(f))
    }

    let mut h_taps = [[0.0f32; 2]; CHUNK];
    let mut d_taps = [[0.0f32; 2]; CHUNK];
    let mut h_sins = [[0.0f32; 2]; CHUNK];
    let mut d_sins = [[0.0f32; 2]; CHUNK];

    for chunk in io.chunks_mut(CHUNK) {
        let n = chunk.len();
        let w0 = w;

        // Pass 1: Tight crossover SVF + ring writes (decoupled from Doppler reads).
        for frame in chunk.iter() {
            let mono = 0.5f32.algebraic_mul(frame[0].algebraic_add(frame[1]));
            peak = peak.max(mono.abs());
            let v3a = mono.algebraic_sub(a1_ic2);
            let v1a = xa1
                .algebraic_mul(a1_ic1)
                .algebraic_add(xa2.algebraic_mul(v3a));
            let lp1 = a1_ic2
                .algebraic_add(xa2.algebraic_mul(a1_ic1))
                .algebraic_add(xa3.algebraic_mul(v3a));
            a1_ic1 = v1a.algebraic_add(v1a).algebraic_sub(a1_ic1);
            a1_ic2 = lp1.algebraic_add(lp1).algebraic_sub(a1_ic2);

            let v3b = lp1.algebraic_sub(b1_ic2);
            let v1b = xa1
                .algebraic_mul(b1_ic1)
                .algebraic_add(xa2.algebraic_mul(v3b));
            let low = b1_ic2
                .algebraic_add(xa2.algebraic_mul(b1_ic1))
                .algebraic_add(xa3.algebraic_mul(v3b));
            b1_ic1 = v1b.algebraic_add(v1b).algebraic_sub(b1_ic1);
            b1_ic2 = low.algebraic_add(low).algebraic_sub(b1_ic2);

            if let Some(s) = horn_buf.get_mut(w) {
                *s = mono.algebraic_sub(low);
            }
            if let Some(s) = drum_buf.get_mut(w) {
                *s = low;
            }
            w = w.wrapping_add(1) & mask;
        }

        // Pass 2: Phasor + Doppler reads (independent across all 64 frames -> full OoO ILP).
        let (h0_s, h0_c) = (std::f64::consts::TAU * (*horn_phase + p.h_step)).sin_cos();
        let (d0_s, d0_c) = (std::f64::consts::TAU * (*drum_phase + p.d_step)).sin_cos();
        let (mut hs, mut hc) = (h0_s as f32, h0_c as f32);
        let (mut ds, mut dc) = (d0_s as f32, d0_c as f32);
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
            .zip(dt_s.iter_mut())
            .zip(hs_arr.iter_mut())
            .zip(ds_arr.iter_mut())
        {
            wr = wr.wrapping_add(1) & mask;
            let (hc_c, hs_s) = (hc.algebraic_mul(p.st_cos), hs.algebraic_mul(p.st_sin));
            let (hs_c, hc_s) = (hs.algebraic_mul(p.st_cos), hc.algebraic_mul(p.st_sin));
            let (dc_c, ds_s) = (dc.algebraic_mul(p.st_cos), ds.algebraic_mul(p.st_sin));
            let (ds_c, dc_s) = (ds.algebraic_mul(p.st_cos), dc.algebraic_mul(p.st_sin));
            *hso = [hs_c.algebraic_sub(hc_s), hs_c.algebraic_add(hc_s)];
            *dso = [ds_c.algebraic_add(dc_s), ds_c.algebraic_sub(dc_s)];
            *ht = [
                read_lin(
                    horn_buf,
                    wr,
                    mask,
                    max_d,
                    p.base_frames
                        .algebraic_add(p.h_depth.algebraic_mul(hc_c.algebraic_add(hs_s))),
                ),
                read_lin(
                    horn_buf,
                    wr,
                    mask,
                    max_d,
                    p.base_frames
                        .algebraic_add(p.h_depth.algebraic_mul(hc_c.algebraic_sub(hs_s))),
                ),
            ];
            *dt = [
                read_lin(
                    drum_buf,
                    wr,
                    mask,
                    max_d,
                    p.base_frames
                        .algebraic_add(p.d_depth.algebraic_mul(dc_c.algebraic_sub(ds_s))),
                ),
                read_lin(
                    drum_buf,
                    wr,
                    mask,
                    max_d,
                    p.base_frames
                        .algebraic_add(p.d_depth.algebraic_mul(dc_c.algebraic_add(ds_s))),
                ),
            ];
            let nhs = hs
                .algebraic_mul(hs_cos)
                .algebraic_add(hc.algebraic_mul(hs_sin));
            let nhc = hc
                .algebraic_mul(hs_cos)
                .algebraic_sub(hs.algebraic_mul(hs_sin));
            (hs, hc) = (nhs, nhc);
            let nds = ds
                .algebraic_mul(ds_cos)
                .algebraic_add(dc.algebraic_mul(ds_sin));
            let ndc = dc
                .algebraic_mul(ds_cos)
                .algebraic_sub(ds.algebraic_mul(ds_sin));
            (ds, dc) = (nds, ndc);
        }

        // Pass 3: Stereo __m128 FMA horn LP + AM + output mix.
        for ((((frame, &ht), &dt), &hsi), &dsi) in chunk
            .iter_mut()
            .zip(ht_s.iter())
            .zip(dt_s.iter())
            .zip(hs_arr.iter())
            .zip(ds_arr.iter())
        {
            let h_in = unsafe { load_stereo_ps(ht) };
            let d_in = unsafe { load_stereo_ps(dt) };
            let hs_v = unsafe { load_stereo_ps(hsi) };
            let ds_v = unsafe { load_stereo_ps(dsi) };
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

    *xover_st = [
        crate::flush_f32(a1_ic1),
        crate::flush_f32(a1_ic2),
        crate::flush_f32(b1_ic1),
        crate::flush_f32(b1_ic2),
    ];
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
    let ((hs_s, hs_c), (ds_s, ds_c)) = (
        (std::f64::consts::TAU * p.h_step).sin_cos(),
        (std::f64::consts::TAU * p.d_step).sin_cos(),
    );
    let ((hs_sin, hs_cos), (ds_sin, ds_cos)) =
        ((hs_s as f32, hs_c as f32), (ds_s as f32, ds_c as f32));
    let [mut a1_ic1, mut a1_ic2, mut b1_ic1, mut b1_ic2] = *xover_st;
    let (xa1, xa2, xa3) = (p.xover_a1, p.xover_a2, p.xover_a3);
    let [mut hlp_l, mut hlp_r] = *horn_lp;
    let (mut w, mut peak) = (*delay_write, 0.0f32);
    let read_lin = |buf: &[f32], wr: usize, d: f32| {
        let d = d.clamp(0.0, max_d);
        let i = d as usize;
        let a = buf
            .get(wr.wrapping_sub(1 + i) & mask)
            .copied()
            .unwrap_or(0.0);
        let b = buf
            .get(wr.wrapping_sub(2 + i) & mask)
            .copied()
            .unwrap_or(0.0);
        a + (b - a) * (d - i as f32)
    };
    for chunk in io.chunks_mut(256) {
        let ((h0_s, h0_c), (d0_s, d0_c)) = (
            (std::f64::consts::TAU * (*horn_phase + p.h_step)).sin_cos(),
            (std::f64::consts::TAU * (*drum_phase + p.d_step)).sin_cos(),
        );
        let ((mut hs, mut hc), (mut ds, mut dc)) =
            ((h0_s as f32, h0_c as f32), (d0_s as f32, d0_c as f32));
        for frame in chunk.iter_mut() {
            let [dry_l, dry_r] = *frame;
            let mono = 0.5 * (dry_l + dry_r);
            peak = peak.max(mono.abs());
            let v3a = mono - a1_ic2;
            let (v1a, lp1) = (xa1 * a1_ic1 + xa2 * v3a, a1_ic2 + xa2 * a1_ic1 + xa3 * v3a);
            (a1_ic1, a1_ic2) = (2.0 * v1a - a1_ic1, 2.0 * lp1 - a1_ic2);
            let v3b = lp1 - b1_ic2;
            let (v1b, low) = (xa1 * b1_ic1 + xa2 * v3b, b1_ic2 + xa2 * b1_ic1 + xa3 * v3b);
            (b1_ic1, b1_ic2) = (2.0 * v1b - b1_ic1, 2.0 * low - b1_ic2);
            if let Some(s) = horn_buf.get_mut(w) {
                *s = mono - low;
            }
            if let Some(s) = drum_buf.get_mut(w) {
                *s = low;
            }
            w = w.wrapping_add(1) & mask;
            let (h_sin_l, h_sin_r) = (hs * p.st_cos - hc * p.st_sin, hs * p.st_cos + hc * p.st_sin);
            let (d_sin_l, d_sin_r) = (ds * p.st_cos + dc * p.st_sin, ds * p.st_cos - dc * p.st_sin);
            let hl = read_lin(
                horn_buf,
                w,
                p.base_frames + p.h_depth * (hc * p.st_cos + hs * p.st_sin),
            );
            let hr = read_lin(
                horn_buf,
                w,
                p.base_frames + p.h_depth * (hc * p.st_cos - hs * p.st_sin),
            );
            let dl = read_lin(
                drum_buf,
                w,
                p.base_frames + p.d_depth * (dc * p.st_cos - ds * p.st_sin),
            );
            let dr = read_lin(
                drum_buf,
                w,
                p.base_frames + p.d_depth * (dc * p.st_cos + ds * p.st_sin),
            );
            hlp_l += (hl - hlp_l) * (0.61 + 0.36 * h_sin_l);
            hlp_r += (hr - hlp_r) * (0.61 + 0.36 * h_sin_r);
            let wl = hlp_l * (p.h_am_base + p.h_am_mod * h_sin_l)
                + dl * (p.d_am_base + p.d_am_mod * d_sin_l);
            let wr = hlp_r * (p.h_am_base + p.h_am_mod * h_sin_r)
                + dr * (p.d_am_base + p.d_am_mod * d_sin_r);
            *frame = [dry_l + (wl - dry_l) * p.mix, dry_r + (wr - dry_r) * p.mix];
            (hs, hc) = (hs * hs_cos + hc * hs_sin, hc * hs_cos - hs * hs_sin);
            (ds, dc) = (ds * ds_cos + dc * ds_sin, dc * ds_cos - ds * ds_sin);
        }
        (hlp_l, hlp_r) = (crate::flush_f32(hlp_l), crate::flush_f32(hlp_r));
        let n = chunk.len() as f64;
        *horn_phase = (*horn_phase + p.h_step * n).rem_euclid(1.0);
        *drum_phase = (*drum_phase + p.d_step * n).rem_euclid(1.0);
    }
    *xover_st = [
        crate::flush_f32(a1_ic1),
        crate::flush_f32(a1_ic2),
        crate::flush_f32(b1_ic1),
        crate::flush_f32(b1_ic2),
    ];
    *horn_lp = [hlp_l, hlp_r];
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
    /// Sets voice `v` (`0..4`) targets; snaps on first call, smoothly interpolates per sample thereafter.
    pub fn set_voice(&mut self, v: usize, mode: Svf4Mode, hz: f32, k: f32, rate: f32) {
        if v >= 4 {
            return;
        }
        let [a1, a2, a3, m0, m1, m2] = cytomic_svf_coeffs(mode, hz, k, rate);
        let base = v * 2;
        let snap = !self.initialized.get(v).copied().unwrap_or(false);
        if let Some(slot) = self.initialized.get_mut(v) {
            *slot = true;
        }
        let fill2 = |dst: &mut [f32; 8], val: f32| {
            if let Some(s) = dst.get_mut(base..base + 2) {
                s.fill(val);
            }
        };
        fill2(&mut self.tgt_a1, a1);
        fill2(&mut self.tgt_a2, a2);
        fill2(&mut self.tgt_a3, a3);
        fill2(&mut self.tgt_m0, m0);
        fill2(&mut self.tgt_m1, m1);
        fill2(&mut self.tgt_m2, m2);
        if snap {
            fill2(&mut self.a1, a1);
            fill2(&mut self.a2, a2);
            fill2(&mut self.a3, a3);
            fill2(&mut self.m0, m0);
            fill2(&mut self.m1, m1);
            fill2(&mut self.m2, m2);
        } else if (self.a1.get(base).copied().unwrap_or(a1) - a1).abs() > 1e-7
            || (self.a2.get(base).copied().unwrap_or(a2) - a2).abs() > 1e-7
            || (self.m0.get(base).copied().unwrap_or(m0) - m0).abs() > 1e-7
            || (self.m1.get(base).copied().unwrap_or(m1) - m1).abs() > 1e-7
            || (self.m2.get(base).copied().unwrap_or(m2) - m2).abs() > 1e-7
        {
            self.modulating = true;
        }
    }

    /// Sets voice `v` (`0..4`) directly from precomputed `(cur, tgt)` `[a1, a2, a3, m0, m1, m2]`.
    #[inline]
    pub fn set_voice_raw(&mut self, v: usize, cur: [f32; 6], tgt: [f32; 6], ramp: bool) {
        if v >= 4 {
            return;
        }
        let base = v * 2;
        if let Some(slot) = self.initialized.get_mut(v) {
            *slot = true;
        }
        let fill2 = |dst: &mut [f32; 8], val: f32| {
            if let Some(s) = dst.get_mut(base..base + 2) {
                s.fill(val);
            }
        };
        fill2(&mut self.a1, cur[0]);
        fill2(&mut self.a2, cur[1]);
        fill2(&mut self.a3, cur[2]);
        fill2(&mut self.m0, cur[3]);
        fill2(&mut self.m1, cur[4]);
        fill2(&mut self.m2, cur[5]);
        fill2(&mut self.tgt_a1, tgt[0]);
        fill2(&mut self.tgt_a2, tgt[1]);
        fill2(&mut self.tgt_a3, tgt[2]);
        fill2(&mut self.tgt_m0, tgt[3]);
        fill2(&mut self.tgt_m1, tgt[4]);
        fill2(&mut self.tgt_m2, tgt[5]);
        if ramp {
            self.modulating = true;
        }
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

    if !state.modulating {
        for (((f0, f1), f2), f3) in s0
            .iter_mut()
            .zip(s1.iter_mut())
            .zip(s2.iter_mut())
            .zip(s3.iter_mut())
        {
            let vin: __m256 = unsafe {
                std::mem::transmute([f0[0], f0[1], f1[0], f1[1], f2[0], f2[1], f3[0], f3[1]])
            };
            let mut y = svf_step!(vin, ic1, ic2);
            if TWO_STAGE {
                y = svf_step!(y, ic1_b, ic2_b);
            }
            let out: [f32; 8] = unsafe { std::mem::transmute(y) };
            (*f0, *f1, *f2, *f3) = (
                [out[0], out[1]],
                [out[2], out[3]],
                [out[4], out[5]],
                [out[6], out[7]],
            );
        }
    } else {
        let inv_n = _mm256_set1_ps(1.0 / n as f32);
        let da1 = _mm256_mul_ps(
            _mm256_sub_ps(unsafe { std::mem::transmute(state.tgt_a1) }, a1),
            inv_n,
        );
        let da2 = _mm256_mul_ps(
            _mm256_sub_ps(unsafe { std::mem::transmute(state.tgt_a2) }, a2),
            inv_n,
        );
        let da3 = _mm256_mul_ps(
            _mm256_sub_ps(unsafe { std::mem::transmute(state.tgt_a3) }, a3),
            inv_n,
        );
        let dm0 = _mm256_mul_ps(
            _mm256_sub_ps(unsafe { std::mem::transmute(state.tgt_m0) }, m0),
            inv_n,
        );
        let dm1 = _mm256_mul_ps(
            _mm256_sub_ps(unsafe { std::mem::transmute(state.tgt_m1) }, m1),
            inv_n,
        );
        let dm2 = _mm256_mul_ps(
            _mm256_sub_ps(unsafe { std::mem::transmute(state.tgt_m2) }, m2),
            inv_n,
        );
        for (((f0, f1), f2), f3) in s0
            .iter_mut()
            .zip(s1.iter_mut())
            .zip(s2.iter_mut())
            .zip(s3.iter_mut())
        {
            a1 = _mm256_add_ps(a1, da1);
            a2 = _mm256_add_ps(a2, da2);
            a3 = _mm256_add_ps(a3, da3);
            m0 = _mm256_add_ps(m0, dm0);
            m1 = _mm256_add_ps(m1, dm1);
            m2 = _mm256_add_ps(m2, dm2);
            let vin: __m256 = unsafe {
                std::mem::transmute([f0[0], f0[1], f1[0], f1[1], f2[0], f2[1], f3[0], f3[1]])
            };
            let mut y = svf_step!(vin, ic1, ic2);
            if TWO_STAGE {
                y = svf_step!(y, ic1_b, ic2_b);
            }
            let out: [f32; 8] = unsafe { std::mem::transmute(y) };
            (*f0, *f1, *f2, *f3) = (
                [out[0], out[1]],
                [out[2], out[3]],
                [out[4], out[5]],
                [out[6], out[7]],
            );
        }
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
    let diff8 = |t: [f32; 8], c: [f32; 8]| -> [f32; 8] {
        let mut d = [0.0f32; 8];
        for ((o, tv), cv) in d.iter_mut().zip(t).zip(c) {
            *o = (tv - cv) * inv_n;
        }
        d
    };
    let (da1, da2, da3) = (
        diff8(state.tgt_a1, state.a1),
        diff8(state.tgt_a2, state.a2),
        diff8(state.tgt_a3, state.a3),
    );
    let (dm0, dm1, dm2) = (
        diff8(state.tgt_m0, state.m0),
        diff8(state.tgt_m1, state.m1),
        diff8(state.tgt_m2, state.m2),
    );
    for (((f0, f1), f2), f3) in s0
        .iter_mut()
        .zip(s1.iter_mut())
        .zip(s2.iter_mut())
        .zip(s3.iter_mut())
    {
        let inp = [f0[0], f0[1], f1[0], f1[1], f2[0], f2[1], f3[0], f3[1]];
        let mut out = [0.0f32; 8];
        for i in 0..8 {
            if modulating {
                state.a1[i] += da1[i];
                state.a2[i] += da2[i];
                state.a3[i] += da3[i];
                state.m0[i] += dm0[i];
                state.m1[i] += dm1[i];
                state.m2[i] += dm2[i];
            }
            let v3 = inp[i] - state.ic2[i];
            let v1 = state.a1[i] * state.ic1[i] + state.a2[i] * v3;
            let v2 = state.ic2[i] + state.a2[i] * state.ic1[i] + state.a3[i] * v3;
            (state.ic1[i], state.ic2[i]) = (2.0 * v1 - state.ic1[i], 2.0 * v2 - state.ic2[i]);
            let mut y = state.m0[i] * inp[i] + state.m1[i] * v1 + state.m2[i] * v2;
            if TWO_STAGE {
                let v3b = y - state.ic2_b[i];
                let v1b = state.a1[i] * state.ic1_b[i] + state.a2[i] * v3b;
                let v2b = state.ic2_b[i] + state.a2[i] * state.ic1_b[i] + state.a3[i] * v3b;
                (state.ic1_b[i], state.ic2_b[i]) =
                    (2.0 * v1b - state.ic1_b[i], 2.0 * v2b - state.ic2_b[i]);
                y = state.m0[i] * y + state.m1[i] * v1b + state.m2[i] * v2b;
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
}
