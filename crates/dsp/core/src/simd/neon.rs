//! AArch64 NEON (AdvSIMD) kernels mirroring the AVX2+FMA paths in the parent
//! module, as 2 x `float32x4_t` where AVX2 uses one `__m256`.
//!
//! NEON is architecturally mandatory on AArch64, so these kernels are selected
//! at compile time (`detect_tier()` is the constant `TIER_NEON`). Inner kernels
//! carry `#[target_feature(enable = "neon")]` so intrinsics need no per-call
//! `unsafe`; `unsafe` is used only at the thin `pub(super)` entry wrappers and
//! for zero-cost `[f32; N] <-> register` transmutes in the `ld*`/`st*` helpers.
//! Memory bounds are proved by `as_chunks` and checked slicing exactly like the
//! AVX2 kernels; tails and out-of-window frames fall back to the parent's
//! scalar kernels.

use std::arch::aarch64::{
    float32x2_t, float32x4_t, float64x2_t, vadd_f32, vaddq_f32, vbslq_f32, vcgeq_f32, vcgtq_f32,
    vcltq_f32, vcombine_f32, vcvt_f32_f64, vcvt_high_f32_f64, vcvtq_f64_s64, vcvtq_s64_f64,
    vdupq_n_f32, vdupq_n_f64, vfma_n_f32, vfmaq_f32, vfmaq_f64, vget_high_f32, vget_low_f32,
    vgetq_lane_s64, vmul_n_f32, vmulq_f32, vnegq_f32, vrndmq_f32, vsubq_f32, vsubq_f64, vzip1q_f32,
    vzip2q_f32,
};
use std::f32::consts::TAU;

use super::{
    Svf4State, granular_mix_add_scalar, hermite_const_stereo_inner, osc_saw_const_scalar,
    osc_sine_const_scalar,
};

#[inline(always)]
fn ld4(a: [f32; 4]) -> float32x4_t {
    // SAFETY: `[f32; 4]` and `float32x4_t` have identical 16-byte layout.
    unsafe { std::mem::transmute(a) }
}

#[inline(always)]
fn st4(v: float32x4_t) -> [f32; 4] {
    // SAFETY: `float32x4_t` and `[f32; 4]` have identical 16-byte layout.
    unsafe { std::mem::transmute(v) }
}

#[inline(always)]
fn ld8(a: [f32; 8]) -> [float32x4_t; 2] {
    // SAFETY: `[f32; 8]` and `[float32x4_t; 2]` have identical 32-byte layout.
    unsafe { std::mem::transmute(a) }
}

#[inline(always)]
fn ld2(a: [f32; 2]) -> float32x2_t {
    // SAFETY: `[f32; 2]` and `float32x2_t` have identical 8-byte layout.
    unsafe { std::mem::transmute(a) }
}

#[inline(always)]
fn st2(v: float32x2_t) -> [f32; 2] {
    // SAFETY: `float32x2_t` and `[f32; 2]` have identical 8-byte layout.
    unsafe { std::mem::transmute(v) }
}

#[inline(always)]
fn ld2d(a: [f64; 2]) -> float64x2_t {
    // SAFETY: `[f64; 2]` and `float64x2_t` have identical 16-byte layout.
    unsafe { std::mem::transmute(a) }
}

/// Two stereo frames as one `[L0, R0, L1, R1]` register.
#[target_feature(enable = "neon")]
#[inline]
fn ld_frames(a: [f32; 2], b: [f32; 2]) -> float32x4_t {
    vcombine_f32(ld2(a), ld2(b))
}

/// Four consecutive positions `base + step * (done + lane)` (fused, like the
/// AVX2 `_mm256_fmadd_pd`), split into truncated integer parts and `f32`
/// fractions (one lane per position).
#[target_feature(enable = "neon")]
#[inline]
fn split_pos4(base: f64, step: f64, done: usize) -> ([i64; 4], float32x4_t) {
    let d = done as f64;
    let vb = vdupq_n_f64(base);
    let vs = vdupq_n_f64(step);
    let x_lo = vfmaq_f64(vb, vs, ld2d([d, d + 1.0]));
    let x_hi = vfmaq_f64(vb, vs, ld2d([d + 2.0, d + 3.0]));
    let i_lo = vcvtq_s64_f64(x_lo);
    let i_hi = vcvtq_s64_f64(x_hi);
    let f_lo = vsubq_f64(x_lo, vcvtq_f64_s64(i_lo));
    let f_hi = vsubq_f64(x_hi, vcvtq_f64_s64(i_hi));
    let frac = vcvt_high_f32_f64(vcvt_f32_f64(f_lo), f_hi);
    let idx = [
        vgetq_lane_s64::<0>(i_lo),
        vgetq_lane_s64::<1>(i_lo),
        vgetq_lane_s64::<0>(i_hi),
        vgetq_lane_s64::<1>(i_hi),
    ];
    (idx, frac)
}

/// `dst[i] += [src[i][0] * gl, src[i][1] * gr]`, fused like the AVX2 path.
#[inline]
pub(super) fn mix_scaled_stereo(dst: &mut [[f32; 2]], src: &[[f32; 2]], gl: f32, gr: f32) {
    // SAFETY: NEON is architecturally mandatory on AArch64.
    unsafe { mix_scaled_stereo_neon(dst, src, gl, gr) }
}

#[target_feature(enable = "neon")]
fn mix_scaled_stereo_neon(dst: &mut [[f32; 2]], src: &[[f32; 2]], gl: f32, gr: f32) {
    let n = dst.len().min(src.len());
    let (Some(d_all), Some(s_all)) = (dst.get_mut(..n), src.get(..n)) else {
        return;
    };
    let vg = ld4([gl, gr, gl, gr]);
    let (d_chunks, d_rem) = d_all.as_flattened_mut().as_chunks_mut::<8>();
    let (s_chunks, s_rem) = s_all.as_flattened().as_chunks::<8>();
    for (dc, sc) in d_chunks.iter_mut().zip(s_chunks.iter()) {
        let [d0, d1] = ld8(*dc);
        let [s0, s1] = ld8(*sc);
        let [o0, o1, o2, o3] = st4(vfmaq_f32(d0, s0, vg));
        let [o4, o5, o6, o7] = st4(vfmaq_f32(d1, s1, vg));
        *dc = [o0, o1, o2, o3, o4, o5, o6, o7];
    }
    let (d_pairs, _) = d_rem.as_chunks_mut::<2>();
    let (s_pairs, _) = s_rem.as_chunks::<2>();
    for (d, &[l, r]) in d_pairs.iter_mut().zip(s_pairs.iter()) {
        d[0] = l.mul_add(gl, d[0]);
        d[1] = r.mul_add(gr, d[1]);
    }
}

/// Stereo sinc dot product pair over 8-float chunks, blended by `a32`.
#[inline(always)]
pub(super) fn sinc_dot_reduce(
    tc: &[[f32; 8]],
    u0: &[[f32; 8]],
    u1: &[[f32; 8]],
    a32: f32,
) -> [f32; 2] {
    // SAFETY: NEON is architecturally mandatory on AArch64.
    unsafe { sinc_dot_reduce_neon(tc, u0, u1, a32) }
}

#[target_feature(enable = "neon")]
#[inline]
fn sinc_dot_reduce_neon(tc: &[[f32; 8]], u0: &[[f32; 8]], u1: &[[f32; 8]], a32: f32) -> [f32; 2] {
    let z = vdupq_n_f32(0.0);
    let (mut a0l, mut a0h, mut a1l, mut a1h) = (z, z, z, z);
    for ((x, u), v) in tc.iter().zip(u0).zip(u1) {
        let [xl, xh] = ld8(*x);
        let [ul, uh] = ld8(*u);
        let [vl, vh] = ld8(*v);
        a0l = vfmaq_f32(a0l, xl, ul);
        a0h = vfmaq_f32(a0h, xh, uh);
        a1l = vfmaq_f32(a1l, xl, vl);
        a1h = vfmaq_f32(a1h, xh, vh);
    }
    // Same reduction tree as AVX2: fold the 4-lane halves, then the two frames.
    let s0 = vaddq_f32(a0l, a0h);
    let s1 = vaddq_f32(a1l, a1h);
    let lr0 = vadd_f32(vget_low_f32(s0), vget_high_f32(s0));
    let lr1 = vadd_f32(vget_low_f32(s1), vget_high_f32(s1));
    st2(vfma_n_f32(vmul_n_f32(lr0, 1.0 - a32), lr1, a32))
}

#[target_feature(enable = "neon")]
#[inline]
fn hermite_half(a: [[f32; 2]; 4], b: [[f32; 2]; 4], w: [float32x4_t; 4], lo: bool) -> [f32; 4] {
    let w0 = if lo {
        vzip1q_f32(w[0], w[0])
    } else {
        vzip2q_f32(w[0], w[0])
    };
    let w1 = if lo {
        vzip1q_f32(w[1], w[1])
    } else {
        vzip2q_f32(w[1], w[1])
    };
    let w2 = if lo {
        vzip1q_f32(w[2], w[2])
    } else {
        vzip2q_f32(w[2], w[2])
    };
    let w3 = if lo {
        vzip1q_f32(w[3], w[3])
    } else {
        vzip2q_f32(w[3], w[3])
    };
    let y0 = ld_frames(a[0], b[0]);
    let y1 = ld_frames(a[1], b[1]);
    let y2 = ld_frames(a[2], b[2]);
    let y3 = ld_frames(a[3], b[3]);
    st4(vfmaq_f32(
        vfmaq_f32(vfmaq_f32(vmulq_f32(y3, w3), y2, w2), y1, w1),
        y0,
        w0,
    ))
}

/// Constant-step 4-point Hermite stereo resampler, 4 frames per iteration.
#[inline]
pub(super) fn hermite_const_stereo(
    active: &[[f32; 2]],
    raw: &mut [[f32; 2]],
    base_adj: f64,
    first_step: f64,
) -> usize {
    // SAFETY: NEON is architecturally mandatory on AArch64.
    unsafe { hermite_const_stereo_neon(active, raw, base_adj, first_step) }
}

#[target_feature(enable = "neon")]
fn hermite_const_stereo_neon(
    active: &[[f32; 2]],
    raw: &mut [[f32; 2]],
    base_adj: f64,
    first_step: f64,
) -> usize {
    let v_half = vdupq_n_f32(0.5);
    let v_nhalf = vdupq_n_f32(-0.5);
    let v_1p5 = vdupq_n_f32(1.5);
    let v_n1p5 = vdupq_n_f32(-1.5);
    let v_2p0 = vdupq_n_f32(2.0);
    let v_n2p5 = vdupq_n_f32(-2.5);
    let v_one = vdupq_n_f32(1.0);
    let taps4 = |bi: i64| {
        let b = usize::try_from(bi).ok()?;
        match active.get(b..b.checked_add(4)?) {
            Some(&[y0, y1, y2, y3]) => Some([y0, y1, y2, y3]),
            _ => None,
        }
    };

    let (chunks, rem) = raw.as_chunks_mut::<4>();
    let mut done = 0usize;
    for chunk in chunks {
        let ([i0, i1, i2, i3], t) = split_pos4(base_adj, first_step, done);
        let (Some(a), Some(b), Some(c), Some(d)) = (taps4(i0), taps4(i1), taps4(i2), taps4(i3))
        else {
            return done
                + hermite_const_stereo_inner(
                    active,
                    raw.get_mut(done..).unwrap_or_default(),
                    base_adj + first_step * done as f64,
                    first_step,
                );
        };
        // Weights once per frame (4 lanes), then duplicated across L/R.
        let t2 = vmulq_f32(t, t);
        let t3 = vmulq_f32(t2, t);
        let half_t = vmulq_f32(v_half, t);
        let w = [
            vfmaq_f32(vsubq_f32(t2, half_t), v_nhalf, t3),
            vfmaq_f32(vfmaq_f32(v_one, v_n2p5, t2), v_1p5, t3),
            vfmaq_f32(vfmaq_f32(half_t, v_2p0, t2), v_n1p5, t3),
            vfmaq_f32(vnegq_f32(vmulq_f32(v_half, t2)), v_half, t3),
        ];
        let [l0, r0, l1, r1] = hermite_half(a, b, w, true);
        let [l2, r2, l3, r3] = hermite_half(c, d, w, false);
        *chunk = [[l0, r0], [l1, r1], [l2, r2], [l3, r3]];
        done += 4;
    }
    done + hermite_const_stereo_inner(active, rem, base_adj + first_step * done as f64, first_step)
}

#[target_feature(enable = "neon")]
#[inline]
fn granular_half(
    s0: float32x4_t,
    s1: float32x4_t,
    f: float32x4_t,
    w: [f32; 4],
    v_gain: float32x4_t,
    dst: float32x4_t,
) -> [f32; 4] {
    let vs = vfmaq_f32(s0, vsubq_f32(s1, s0), f);
    let vw = vmulq_f32(ld4(w), v_gain);
    st4(vfmaq_f32(dst, vs, vw))
}

/// Hann-windowed linear-interpolated stereo grain accumulate, 4 frames per
/// iteration (index truncation and phasor recurrence as in the AVX2 path).
#[inline]
pub(super) fn granular_mix_add(
    win: &[[f32; 2]],
    out: &mut [[f32; 2]],
    rel_start: f64,
    grain_step: f64,
    cos_p: f64,
    sin_p: f64,
    cos_d: f64,
    sin_d: f64,
    gain_l: f32,
    gain_r: f32,
) -> (f64, f64) {
    // SAFETY: NEON is architecturally mandatory on AArch64.
    unsafe {
        granular_mix_add_neon(
            win, out, rel_start, grain_step, cos_p, sin_p, cos_d, sin_d, gain_l, gain_r,
        )
    }
}

#[target_feature(enable = "neon")]
fn granular_mix_add_neon(
    win: &[[f32; 2]],
    out: &mut [[f32; 2]],
    rel_start: f64,
    grain_step: f64,
    mut cos_p: f64,
    mut sin_p: f64,
    cos_d: f64,
    sin_d: f64,
    gain_l: f32,
    gain_r: f32,
) -> (f64, f64) {
    let last_idx = win.len().saturating_sub(1);
    let v_gain = ld4([gain_l, gain_r, gain_l, gain_r]);
    let read_pair = |idx: i64| -> ([f32; 2], [f32; 2]) {
        let i0 = usize::try_from(idx.max(0))
            .unwrap_or(usize::MAX)
            .min(last_idx);
        let i1 = (i0 + 1).min(last_idx);
        let s0 = win.get(i0).copied().unwrap_or([0.0; 2]);
        let s1 = win.get(i1).copied().unwrap_or(s0);
        (s0, s1)
    };
    let (chunks, rem) = out.as_chunks_mut::<4>();
    let mut done = 0usize;
    for chunk in chunks {
        let ([i0, i1, i2, i3], frac) = split_pos4(rel_start, grain_step, done);
        let (a0, a1) = read_pair(i0);
        let (b0, b1) = read_pair(i1);
        let (c0, c1) = read_pair(i2);
        let (d0, d1) = read_pair(i3);

        let mut h = [0.0f32; 4];
        for hk in &mut h {
            *hk = 1.0 - cos_p as f32;
            (cos_p, sin_p) = (cos_p * cos_d - sin_p * sin_d, sin_p * cos_d + cos_p * sin_d);
        }
        let [h0, h1, h2, h3] = h;
        let [[l0, r0], [l1, r1], [l2, r2], [l3, r3]] = *chunk;
        let [o0, o1, o2, o3] = granular_half(
            ld_frames(a0, b0),
            ld_frames(a1, b1),
            vzip1q_f32(frac, frac),
            [h0, h0, h1, h1],
            v_gain,
            ld4([l0, r0, l1, r1]),
        );
        let [o4, o5, o6, o7] = granular_half(
            ld_frames(c0, d0),
            ld_frames(c1, d1),
            vzip2q_f32(frac, frac),
            [h2, h2, h3, h3],
            v_gain,
            ld4([l2, r2, l3, r3]),
        );
        *chunk = [[o0, o1], [o2, o3], [o4, o5], [o6, o7]];
        done += 4;
    }
    granular_mix_add_scalar(
        win,
        rem,
        rel_start + grain_step * done as f64,
        grain_step,
        cos_p,
        sin_p,
        cos_d,
        sin_d,
        gain_l,
        gain_r,
    )
}

/// Per-chunk `f32` phases `phase32 + [k * dt32]` wrapped to `[0, 1)`, for the
/// low (`k = 0..4`) and high (`k = 4..8`) halves of an 8-sample chunk.
#[target_feature(enable = "neon")]
#[inline]
fn chunk_phases(phase: f64, off: [float32x4_t; 2]) -> [float32x4_t; 2] {
    let p0 = vdupq_n_f32(phase as f32);
    let p_lo = vaddq_f32(p0, off[0]);
    let p_hi = vaddq_f32(p0, off[1]);
    [
        vsubq_f32(p_lo, vrndmq_f32(p_lo)),
        vsubq_f32(p_hi, vrndmq_f32(p_hi)),
    ]
}

#[inline(always)]
fn dt_offsets(dt32: f32) -> [float32x4_t; 2] {
    [
        ld4([0.0, dt32, dt32 * 2.0, dt32 * 3.0]),
        ld4([dt32 * 4.0, dt32 * 5.0, dt32 * 6.0, dt32 * 7.0]),
    ]
}

#[inline(always)]
fn write_mono8(chunk: &mut [[f32; 2]; 8], lo: float32x4_t, hi: float32x4_t) {
    let [v0, v1, v2, v3] = st4(lo);
    let [v4, v5, v6, v7] = st4(hi);
    *chunk = [v0, v1, v2, v3, v4, v5, v6, v7].map(|v| [v, v]);
}

#[target_feature(enable = "neon")]
#[inline]
fn sine4(t: float32x4_t) -> float32x4_t {
    let v_half = vdupq_n_f32(0.5);
    let v_nhalf = vdupq_n_f32(-0.5);
    let v_qtr = vdupq_n_f32(0.25);
    let v_nqtr = vdupq_n_f32(-0.25);
    let v_one = vdupq_n_f32(1.0);
    let v_tau = vdupq_n_f32(TAU);
    let c3 = vdupq_n_f32(-1.0 / 6.0);
    let c5 = vdupq_n_f32(1.0 / 120.0);
    let c7 = vdupq_n_f32(-1.0 / 5_040.0);
    let c9 = vdupq_n_f32(1.0 / 362_880.0);
    let c11 = vdupq_n_f32(-1.0 / 39_916_800.0);
    let u0 = vbslq_f32(vcgeq_f32(t, v_half), vsubq_f32(t, v_one), t);
    let u1 = vbslq_f32(vcgtq_f32(u0, v_qtr), vsubq_f32(v_half, u0), u0);
    let u = vbslq_f32(vcltq_f32(u0, v_nqtr), vsubq_f32(v_nhalf, u0), u1);
    let x = vmulq_f32(u, v_tau);
    let x2 = vmulq_f32(x, x);
    let x4 = vmulq_f32(x2, x2);
    let lo = vfmaq_f32(v_one, c3, x2);
    let mid = vfmaq_f32(c5, c7, x2);
    let hi = vfmaq_f32(c9, c11, x2);
    vmulq_f32(x, vfmaq_f32(lo, x4, vfmaq_f32(mid, x4, hi)))
}

/// 8-sample-per-iteration constant-step sine oscillator (`phase in [0, 1)`).
#[inline]
pub(super) fn osc_sine_const(phase: f64, dt: f64, out: &mut [[f32; 2]]) -> f64 {
    // SAFETY: NEON is architecturally mandatory on AArch64.
    unsafe { osc_sine_const_neon(phase, dt, out) }
}

#[target_feature(enable = "neon")]
fn osc_sine_const_neon(mut phase: f64, dt: f64, out: &mut [[f32; 2]]) -> f64 {
    let off = dt_offsets(dt as f32);
    let step8 = dt * 8.0;
    let (chunks, rem) = out.as_chunks_mut::<8>();
    for chunk in chunks {
        let [t_lo, t_hi] = chunk_phases(phase, off);
        write_mono8(chunk, sine4(t_lo), sine4(t_hi));
        phase += step8;
        phase -= phase.floor();
    }
    osc_sine_const_scalar(phase, dt, rem)
}

#[target_feature(enable = "neon")]
#[inline]
fn saw4(
    t: float32x4_t,
    v_dt: float32x4_t,
    v_inv_dt: float32x4_t,
    v_one_m_dt: float32x4_t,
    v_sign: float32x4_t,
) -> float32x4_t {
    let v_one = vdupq_n_f32(1.0);
    let v_neg_one = vdupq_n_f32(-1.0);
    let v_two = vdupq_n_f32(2.0);
    let v_zero = vdupq_n_f32(0.0);
    let x_lo = vmulq_f32(t, v_inv_dt);
    let b_lo = vfmaq_f32(v_neg_one, x_lo, vsubq_f32(v_two, x_lo));
    let x_hi = vmulq_f32(vsubq_f32(t, v_one), v_inv_dt);
    let b_hi = vfmaq_f32(v_one, x_hi, vaddq_f32(x_hi, v_two));
    let blep = vbslq_f32(
        vcltq_f32(t, v_dt),
        b_lo,
        vbslq_f32(vcgtq_f32(t, v_one_m_dt), b_hi, v_zero),
    );
    let raw = vsubq_f32(vfmaq_f32(v_neg_one, v_two, t), blep);
    vmulq_f32(raw, v_sign)
}

/// 8-sample-per-iteration constant-step polyBLEP saw/ramp oscillator.
#[inline]
pub(super) fn osc_saw_const(phase: f64, dt: f64, out: &mut [[f32; 2]], ramp: bool) -> f64 {
    // SAFETY: NEON is architecturally mandatory on AArch64.
    unsafe { osc_saw_const_neon(phase, dt, out, ramp) }
}

#[target_feature(enable = "neon")]
fn osc_saw_const_neon(mut phase: f64, dt: f64, out: &mut [[f32; 2]], ramp: bool) -> f64 {
    let dt32 = dt as f32;
    let inv_dt = if dt32 > 0.0 { 1.0 / dt32 } else { 0.0 };
    let off = dt_offsets(dt32);
    let v_dt = vdupq_n_f32(dt32);
    let v_inv_dt = vdupq_n_f32(inv_dt);
    let v_one_m_dt = vdupq_n_f32(1.0 - dt32);
    let v_sign = vdupq_n_f32(if ramp { 1.0 } else { -1.0 });
    let step8 = dt * 8.0;
    let (chunks, rem) = out.as_chunks_mut::<8>();
    for chunk in chunks {
        let [t_lo, t_hi] = chunk_phases(phase, off);
        write_mono8(
            chunk,
            saw4(t_lo, v_dt, v_inv_dt, v_one_m_dt, v_sign),
            saw4(t_hi, v_dt, v_inv_dt, v_one_m_dt, v_sign),
        );
        phase += step8;
        phase -= phase.floor();
    }
    osc_saw_const_scalar(phase, dt, rem, ramp)
}

/// Mirrors the AVX2 schedule (including its `vin - vin` zero seed).
#[target_feature(enable = "neon")]
#[inline]
fn svf_step2(
    vin: float32x4_t,
    ic1: &mut float32x4_t,
    ic2: &mut float32x4_t,
    a1: float32x4_t,
    a2: float32x4_t,
    a3: float32x4_t,
) -> [f32; 4] {
    let v3 = vsubq_f32(vin, *ic2);
    let v1 = vfmaq_f32(vfmaq_f32(vsubq_f32(vin, vin), a2, v3), a1, *ic1);
    let v2 = vfmaq_f32(vfmaq_f32(*ic2, a3, v3), a2, *ic1);
    *ic1 = vsubq_f32(vaddq_f32(v1, v1), *ic1);
    *ic2 = vsubq_f32(vaddq_f32(v2, v2), *ic2);
    st4(v2)
}

/// 4-voice stereo TPT SVF lowpass: voices 0-1 in one register, 2-3 in another.
#[inline]
pub(super) fn svf_4voice_lp2(state: &mut Svf4State, io: [&mut [[f32; 2]]; 4]) {
    // SAFETY: NEON is architecturally mandatory on AArch64.
    unsafe { svf_4voice_lp2_neon(state, io) }
}

#[target_feature(enable = "neon")]
fn svf_4voice_lp2_neon(state: &mut Svf4State, mut io: [&mut [[f32; 2]]; 4]) {
    let n = io.iter().map(|b| b.len()).min().unwrap_or(0);
    let [mut ic1_l, mut ic1_h] = ld8(state.ic1);
    let [mut ic2_l, mut ic2_h] = ld8(state.ic2);
    let [a1_l, a1_h] = ld8(state.a1);
    let [a2_l, a2_h] = ld8(state.a2);
    let [a3_l, a3_h] = ld8(state.a3);
    let [b0, b1, b2, b3] = &mut io;
    let (Some(s0), Some(s1), Some(s2), Some(s3)) = (
        b0.get_mut(..n),
        b1.get_mut(..n),
        b2.get_mut(..n),
        b3.get_mut(..n),
    ) else {
        return;
    };
    for (((f0, f1), f2), f3) in s0
        .iter_mut()
        .zip(s1.iter_mut())
        .zip(s2.iter_mut())
        .zip(s3.iter_mut())
    {
        let [o0, o1, o2, o3] = svf_step2(
            ld_frames(*f0, *f1),
            &mut ic1_l,
            &mut ic2_l,
            a1_l,
            a2_l,
            a3_l,
        );
        let [o4, o5, o6, o7] = svf_step2(
            ld_frames(*f2, *f3),
            &mut ic1_h,
            &mut ic2_h,
            a1_h,
            a2_h,
            a3_h,
        );
        *f0 = [o0, o1];
        *f1 = [o2, o3];
        *f2 = [o4, o5];
        *f3 = [o6, o7];
    }
    let [i0, i1, i2, i3] = st4(ic1_l);
    let [i4, i5, i6, i7] = st4(ic1_h);
    state.ic1 = [i0, i1, i2, i3, i4, i5, i6, i7];
    let [j0, j1, j2, j3] = st4(ic2_l);
    let [j4, j5, j6, j7] = st4(ic2_h);
    state.ic2 = [j0, j1, j2, j3, j4, j5, j6, j7];
}
