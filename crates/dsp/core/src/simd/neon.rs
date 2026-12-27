//! AArch64 NEON (AdvSIMD) kernels for families whose safe lane loops were slower
//! than hand-written interleaved stereo intrinsics (`mix_scaled_stereo` and
//! `sinc_dot_reduce`). All other families run unified `moose_simd::vectorize`
//! kernels from the parent module.

use std::arch::aarch64::{
    float32x2_t, float32x4_t, vadd_f32, vaddq_f32, vdupq_n_f32, vfma_n_f32, vfmaq_f32,
    vget_high_f32, vget_low_f32, vmul_n_f32,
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
fn st2(v: float32x2_t) -> [f32; 2] {
    // SAFETY: `float32x2_t` and `[f32; 2]` have identical 8-byte layout.
    unsafe { std::mem::transmute(v) }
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
    let s0 = vaddq_f32(a0l, a0h);
    let s1 = vaddq_f32(a1l, a1h);
    let lr0 = vadd_f32(vget_low_f32(s0), vget_high_f32(s0));
    let lr1 = vadd_f32(vget_low_f32(s1), vget_high_f32(s1));
    st2(vfma_n_f32(vmul_n_f32(lr0, 1.0 - a32), lr1, a32))
}
