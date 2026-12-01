//! Runtime-dispatched AVX2+FMA SIMD kernels for partitioned convolution CMAC,
//! 64-tap FIR head, 8-line FDN, and 31-line Network / Hadamard reverbs.

use super::detect_tier;
use crate::flush_f32;
use std::f32::consts::FRAC_1_SQRT_2;

// ---------------------------------------------------------------------------
// 1. Partitioned Convolution: Complex Multiply-Accumulate & 64-tap FIR head
// ---------------------------------------------------------------------------

/// Interleaved complex multiply-accumulate:
/// `acc[i] += h[i] * x[i]` where each element is `[re, im]`.
///
/// Uses AVX2+FMA (`_mm256_moveldup_ps`, `_mm256_movehdup_ps`,
/// `_mm256_permute_ps`, `_mm256_fmaddsub_ps`) to process 4 complex bins
/// (8 floats) per cycle, with a portable scalar fallback.
#[inline]
pub fn cmac_add_complex(acc: &mut [[f32; 2]], h: &[[f32; 2]], x: &[[f32; 2]]) {
    let n = acc.len().min(h.len()).min(x.len());
    let (Some(a), Some(hb), Some(xb)) = (acc.get_mut(..n), h.get(..n), x.get(..n)) else {
        return;
    };
    #[cfg(target_arch = "x86_64")]
    if detect_tier() >= 2 {
        // SAFETY: `detect_tier() >= 2` verified avx2 + fma at runtime.
        unsafe { cmac_add_complex_avx2(a, hb, xb) };
        return;
    }
    cmac_add_complex_scalar(a, hb, xb);
}

#[inline(always)]
fn cmac_add_complex_scalar(acc: &mut [[f32; 2]], h: &[[f32; 2]], x: &[[f32; 2]]) {
    for ((a, &[hr, hi]), &[xr, xi]) in acc.iter_mut().zip(h.iter()).zip(x.iter()) {
        a[0] = a[0].algebraic_add(hr.algebraic_mul(xr).algebraic_sub(hi.algebraic_mul(xi)));
        a[1] = a[1].algebraic_add(hr.algebraic_mul(xi).algebraic_add(hi.algebraic_mul(xr)));
    }
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2,fma")]
fn cmac_add_complex_avx2(acc: &mut [[f32; 2]], h: &[[f32; 2]], x: &[[f32; 2]]) {
    use std::arch::x86_64::{
        __m256, _mm256_add_ps, _mm256_fmaddsub_ps, _mm256_movehdup_ps, _mm256_moveldup_ps,
        _mm256_mul_ps, _mm256_permute_ps,
    };
    let (a_chunks, a_rem) = acc.as_flattened_mut().as_chunks_mut::<8>();
    let (h_chunks, h_rem) = h.as_flattened().as_chunks::<8>();
    let (x_chunks, x_rem) = x.as_flattened().as_chunks::<8>();

    let (a_pairs, a_odd) = a_chunks.as_chunks_mut::<2>();
    let (h_pairs, h_odd) = h_chunks.as_chunks::<2>();
    let (x_pairs, x_odd) = x_chunks.as_chunks::<2>();
    for ((ap, hp), xp) in a_pairs.iter_mut().zip(h_pairs.iter()).zip(x_pairs.iter()) {
        // SAFETY: `[f32; 8]` and `__m256` have identical 32-byte layout.
        let va0: __m256 = unsafe { std::mem::transmute(ap[0]) };
        let vh0: __m256 = unsafe { std::mem::transmute(hp[0]) };
        let vx0: __m256 = unsafe { std::mem::transmute(xp[0]) };
        let va1: __m256 = unsafe { std::mem::transmute(ap[1]) };
        let vh1: __m256 = unsafe { std::mem::transmute(hp[1]) };
        let vx1: __m256 = unsafe { std::mem::transmute(xp[1]) };

        let hr0 = _mm256_moveldup_ps(vh0);
        let hi0 = _mm256_movehdup_ps(vh0);
        let xs0 = _mm256_permute_ps::<0xB1>(vx0);
        let hr1 = _mm256_moveldup_ps(vh1);
        let hi1 = _mm256_movehdup_ps(vh1);
        let xs1 = _mm256_permute_ps::<0xB1>(vx1);

        let p0 = _mm256_fmaddsub_ps(hr0, vx0, _mm256_mul_ps(hi0, xs0));
        let p1 = _mm256_fmaddsub_ps(hr1, vx1, _mm256_mul_ps(hi1, xs1));
        ap[0] = unsafe { std::mem::transmute::<__m256, [f32; 8]>(_mm256_add_ps(va0, p0)) };
        ap[1] = unsafe { std::mem::transmute::<__m256, [f32; 8]>(_mm256_add_ps(va1, p1)) };
    }
    for ((ac, hc), xc) in a_odd.iter_mut().zip(h_odd.iter()).zip(x_odd.iter()) {
        // SAFETY: `[f32; 8]` and `__m256` have identical 32-byte layout.
        let va: __m256 = unsafe { std::mem::transmute(*ac) };
        let vh: __m256 = unsafe { std::mem::transmute(*hc) };
        let vx: __m256 = unsafe { std::mem::transmute(*xc) };
        let hr = _mm256_moveldup_ps(vh);
        let hi = _mm256_movehdup_ps(vh);
        let x_swap = _mm256_permute_ps::<0xB1>(vx);
        let prod = _mm256_fmaddsub_ps(hr, vx, _mm256_mul_ps(hi, x_swap));
        *ac = unsafe { std::mem::transmute::<__m256, [f32; 8]>(_mm256_add_ps(va, prod)) };
    }
    let (a_tail, _) = a_rem.as_chunks_mut::<2>();
    let (h_tail, _) = h_rem.as_chunks::<2>();
    let (x_tail, _) = x_rem.as_chunks::<2>();
    cmac_add_complex_scalar(a_tail, h_tail, x_tail);
}

/// Split (SoA) complex multiply-accumulate:
/// `acc_re[i] += h_re[i] * x_re[i] - h_im[i] * x_im[i]`
/// `acc_im[i] += h_re[i] * x_im[i] + h_im[i] * x_re[i]`
///
/// Processes 8 complex bins per AVX2+FMA iteration with 4 FMAs and zero shuffles.
#[inline]
pub fn cmac_add_split(
    acc_re: &mut [f32],
    acc_im: &mut [f32],
    h_re: &[f32],
    h_im: &[f32],
    x_re: &[f32],
    x_im: &[f32],
) {
    let n = acc_re
        .len()
        .min(acc_im.len())
        .min(h_re.len())
        .min(h_im.len())
        .min(x_re.len())
        .min(x_im.len());
    let (Some(ar), Some(ai), Some(hr), Some(hi), Some(xr), Some(xi)) = (
        acc_re.get_mut(..n),
        acc_im.get_mut(..n),
        h_re.get(..n),
        h_im.get(..n),
        x_re.get(..n),
        x_im.get(..n),
    ) else {
        return;
    };
    #[cfg(target_arch = "x86_64")]
    if detect_tier() >= 2 {
        // SAFETY: `detect_tier() >= 2` verified avx2 + fma at runtime.
        unsafe { cmac_add_split_avx2(ar, ai, hr, hi, xr, xi) };
        return;
    }
    cmac_add_split_scalar(ar, ai, hr, hi, xr, xi);
}

#[inline(always)]
fn cmac_add_split_scalar(
    acc_re: &mut [f32],
    acc_im: &mut [f32],
    h_re: &[f32],
    h_im: &[f32],
    x_re: &[f32],
    x_im: &[f32],
) {
    for ((ar, ai), ((&hr, &hi), (&xr, &xi))) in acc_re.iter_mut().zip(acc_im.iter_mut()).zip(
        h_re.iter()
            .zip(h_im.iter())
            .zip(x_re.iter().zip(x_im.iter())),
    ) {
        *ar = ar.algebraic_add(hr.algebraic_mul(xr).algebraic_sub(hi.algebraic_mul(xi)));
        *ai = ai.algebraic_add(hr.algebraic_mul(xi).algebraic_add(hi.algebraic_mul(xr)));
    }
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2,fma")]
fn cmac_add_split_avx2(
    acc_re: &mut [f32],
    acc_im: &mut [f32],
    h_re: &[f32],
    h_im: &[f32],
    x_re: &[f32],
    x_im: &[f32],
) {
    use std::arch::x86_64::{__m256, _mm256_fmadd_ps, _mm256_fnmadd_ps};
    let (ar_c, ar_r) = acc_re.as_chunks_mut::<8>();
    let (ai_c, ai_r) = acc_im.as_chunks_mut::<8>();
    let (hr_c, hr_r) = h_re.as_chunks::<8>();
    let (hi_c, hi_r) = h_im.as_chunks::<8>();
    let (xr_c, xr_r) = x_re.as_chunks::<8>();
    let (xi_c, xi_r) = x_im.as_chunks::<8>();

    let (ar_p, ar_o) = ar_c.as_chunks_mut::<2>();
    let (ai_p, ai_o) = ai_c.as_chunks_mut::<2>();
    let (hr_p, hr_o) = hr_c.as_chunks::<2>();
    let (hi_p, hi_o) = hi_c.as_chunks::<2>();
    let (xr_p, xr_o) = xr_c.as_chunks::<2>();
    let (xi_p, xi_o) = xi_c.as_chunks::<2>();
    for ((ar, ai), ((hr, hi), (xr, xi))) in ar_p.iter_mut().zip(ai_p.iter_mut()).zip(
        hr_p.iter()
            .zip(hi_p.iter())
            .zip(xr_p.iter().zip(xi_p.iter())),
    ) {
        // SAFETY: `[f32; 8]` and `__m256` have identical 32-byte layout.
        let var0: __m256 = unsafe { std::mem::transmute(ar[0]) };
        let vai0: __m256 = unsafe { std::mem::transmute(ai[0]) };
        let vhr0: __m256 = unsafe { std::mem::transmute(hr[0]) };
        let vhi0: __m256 = unsafe { std::mem::transmute(hi[0]) };
        let vxr0: __m256 = unsafe { std::mem::transmute(xr[0]) };
        let vxi0: __m256 = unsafe { std::mem::transmute(xi[0]) };

        let var1: __m256 = unsafe { std::mem::transmute(ar[1]) };
        let vai1: __m256 = unsafe { std::mem::transmute(ai[1]) };
        let vhr1: __m256 = unsafe { std::mem::transmute(hr[1]) };
        let vhi1: __m256 = unsafe { std::mem::transmute(hi[1]) };
        let vxr1: __m256 = unsafe { std::mem::transmute(xr[1]) };
        let vxi1: __m256 = unsafe { std::mem::transmute(xi[1]) };

        let or0 = _mm256_fnmadd_ps(vhi0, vxi0, _mm256_fmadd_ps(vhr0, vxr0, var0));
        let oi0 = _mm256_fmadd_ps(vhi0, vxr0, _mm256_fmadd_ps(vhr0, vxi0, vai0));
        let or1 = _mm256_fnmadd_ps(vhi1, vxi1, _mm256_fmadd_ps(vhr1, vxr1, var1));
        let oi1 = _mm256_fmadd_ps(vhi1, vxr1, _mm256_fmadd_ps(vhr1, vxi1, vai1));

        ar[0] = unsafe { std::mem::transmute::<__m256, [f32; 8]>(or0) };
        ai[0] = unsafe { std::mem::transmute::<__m256, [f32; 8]>(oi0) };
        ar[1] = unsafe { std::mem::transmute::<__m256, [f32; 8]>(or1) };
        ai[1] = unsafe { std::mem::transmute::<__m256, [f32; 8]>(oi1) };
    }
    for ((ar, ai), ((hr, hi), (xr, xi))) in ar_o.iter_mut().zip(ai_o.iter_mut()).zip(
        hr_o.iter()
            .zip(hi_o.iter())
            .zip(xr_o.iter().zip(xi_o.iter())),
    ) {
        // SAFETY: `[f32; 8]` and `__m256` have identical 32-byte layout.
        let var: __m256 = unsafe { std::mem::transmute(*ar) };
        let vai: __m256 = unsafe { std::mem::transmute(*ai) };
        let vhr: __m256 = unsafe { std::mem::transmute(*hr) };
        let vhi: __m256 = unsafe { std::mem::transmute(*hi) };
        let vxr: __m256 = unsafe { std::mem::transmute(*xr) };
        let vxi: __m256 = unsafe { std::mem::transmute(*xi) };
        let out_r = _mm256_fnmadd_ps(vhi, vxi, _mm256_fmadd_ps(vhr, vxr, var));
        let out_i = _mm256_fmadd_ps(vhi, vxr, _mm256_fmadd_ps(vhr, vxi, vai));
        *ar = unsafe { std::mem::transmute::<__m256, [f32; 8]>(out_r) };
        *ai = unsafe { std::mem::transmute::<__m256, [f32; 8]>(out_i) };
    }
    cmac_add_split_scalar(ar_r, ai_r, hr_r, hi_r, xr_r, xi_r);
}

/// 64-tap direct FIR over `out.len()` frames:
/// `out[k] = dot(&line[k..k + 64], head)`.
#[inline]
pub fn fir_head_block(line: &[f32], head: &[f32; 64], out: &mut [f32]) {
    if out.is_empty() || line.len() < out.len().saturating_add(63) {
        return;
    }
    #[cfg(target_arch = "x86_64")]
    if detect_tier() >= 2 {
        // SAFETY: `detect_tier() >= 2` verified avx2 + fma at runtime.
        unsafe { fir_head_block_avx2(line, head, out) };
        return;
    }
    fir_head_block_scalar(line, head, out);
}

#[inline(always)]
fn fir_head_block_scalar(line: &[f32], head: &[f32; 64], out: &mut [f32]) {
    let (h_chunks, _) = head.as_chunks::<16>();
    for (o, win) in out.iter_mut().zip(line.windows(64)) {
        let (w_chunks, _) = win.as_chunks::<16>();
        let mut lanes = [0.0f32; 16];
        for (x, y) in w_chunks.iter().zip(h_chunks.iter()) {
            for ((l, &xv), &yv) in lanes.iter_mut().zip(x.iter()).zip(y.iter()) {
                *l = l.algebraic_add(xv.algebraic_mul(yv));
            }
        }
        let mut s = 0.0f32;
        for v in lanes {
            s = s.algebraic_add(v);
        }
        *o = s;
    }
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2,fma")]
fn fir_head_block_avx2(line: &[f32], head: &[f32; 64], out: &mut [f32]) {
    use std::arch::x86_64::{
        __m256, _mm_add_ps, _mm_add_ss, _mm_cvtss_f32, _mm_movehl_ps, _mm_shuffle_ps,
        _mm256_add_ps, _mm256_castps256_ps128, _mm256_extractf128_ps, _mm256_fmadd_ps,
        _mm256_loadu_ps, _mm256_mul_ps,
    };
    let (h8, _) = head.as_chunks::<8>();
    let [
        Some(hc0),
        Some(hc1),
        Some(hc2),
        Some(hc3),
        Some(hc4),
        Some(hc5),
        Some(hc6),
        Some(hc7),
    ] = [
        h8.first(),
        h8.get(1),
        h8.get(2),
        h8.get(3),
        h8.get(4),
        h8.get(5),
        h8.get(6),
        h8.get(7),
    ]
    else {
        return;
    };
    // Keep all 64 taps live in 8 YMM registers across the entire chunk.
    // SAFETY: `[f32; 8]` and `__m256` have identical 32-byte layout.
    let h0: __m256 = unsafe { std::mem::transmute(*hc0) };
    let h1: __m256 = unsafe { std::mem::transmute(*hc1) };
    let h2: __m256 = unsafe { std::mem::transmute(*hc2) };
    let h3: __m256 = unsafe { std::mem::transmute(*hc3) };
    let h4: __m256 = unsafe { std::mem::transmute(*hc4) };
    let h5: __m256 = unsafe { std::mem::transmute(*hc5) };
    let h6: __m256 = unsafe { std::mem::transmute(*hc6) };
    let h7: __m256 = unsafe { std::mem::transmute(*hc7) };

    let base = line.as_ptr();
    for (k, o) in out.iter_mut().enumerate() {
        // SAFETY: `line.len() >= out.len() + 63`, so `k..k+64` is in bounds.
        unsafe {
            let p = base.add(k);
            let s0 = _mm256_mul_ps(_mm256_loadu_ps(p), h0);
            let s1 = _mm256_mul_ps(_mm256_loadu_ps(p.add(8)), h1);
            let s2 = _mm256_mul_ps(_mm256_loadu_ps(p.add(16)), h2);
            let s3 = _mm256_mul_ps(_mm256_loadu_ps(p.add(24)), h3);
            let s0 = _mm256_fmadd_ps(_mm256_loadu_ps(p.add(32)), h4, s0);
            let s1 = _mm256_fmadd_ps(_mm256_loadu_ps(p.add(40)), h5, s1);
            let s2 = _mm256_fmadd_ps(_mm256_loadu_ps(p.add(48)), h6, s2);
            let s3 = _mm256_fmadd_ps(_mm256_loadu_ps(p.add(56)), h7, s3);
            let sum = _mm256_add_ps(_mm256_add_ps(s0, s1), _mm256_add_ps(s2, s3));
            let lo = _mm256_castps256_ps128(sum);
            let hi = _mm256_extractf128_ps::<1>(sum);
            let v4 = _mm_add_ps(lo, hi);
            let v2 = _mm_add_ps(v4, _mm_movehl_ps(v4, v4));
            let v1 = _mm_add_ss(v2, _mm_shuffle_ps::<0x55>(v2, v2));
            *o = _mm_cvtss_f32(v1);
        }
    }
}

// ---------------------------------------------------------------------------
// 2. FDN 8-Line Settled Block Kernel (Predelay + 4 Allpasses + 8-Line Hadamard)
// ---------------------------------------------------------------------------

/// Fixed parameters for a settled 8-line FDN block.
pub struct FdnBlockParams {
    pub wet_half: f32,
    pub diffusion: f32,
    pub damp: f32,
    pub gains: [f32; 8],
    pub high_cut: f32,
    pub shelf: f32,
    pub shelf_gain: f32,
    pub stereo: f32,
    pub swing: f32,
    pub step_s: f64,
    pub step_c: f64,
}

/// Mutable state passed into [`fdn_process_block`].
pub struct FdnBlockState<'a> {
    pub pre_buf: &'a mut [f32],
    pub pre_mask: usize,
    pub pre_len: usize,
    pub pre_w: &'a mut usize,
    pub diff_bufs: [&'a mut [f32]; 4],
    pub diff_masks: [usize; 4],
    pub diff_lens: [usize; 4],
    pub diff_w: &'a mut [usize; 4],
    pub line_bufs: [&'a mut [f32]; 8],
    pub line_masks: [usize; 8],
    pub line_lens: [usize; 8],
    pub line_w: &'a mut usize,
    pub lows: &'a mut [f32; 8],
    pub out_state: &'a mut [[f32; 2]; 2],
    pub sin_p: &'a mut f64,
    pub cos_p: &'a mut f64,
}

/// Processes a settled 8-line FDN block in place, returning the block's peak
/// absolute value across written feedback samples and stereo outputs.
#[inline]
pub fn fdn_process_block(io: &mut [[f32; 2]], p: &FdnBlockParams, st: FdnBlockState<'_>) -> f32 {
    if io.is_empty() {
        return 0.0;
    }
    // Validate power-of-two ring buffer bounds once up front.
    let valid_pre = st.pre_buf.len() > st.pre_mask;
    let valid_diff = st
        .diff_bufs
        .iter()
        .zip(st.diff_masks)
        .all(|(b, m)| b.len() > m);
    let valid_lines = st
        .line_bufs
        .iter()
        .zip(st.line_masks)
        .all(|(b, m)| b.len() > m);
    if !valid_pre || !valid_diff || !valid_lines {
        return 0.0;
    }
    #[cfg(target_arch = "x86_64")]
    if detect_tier() >= 2 {
        // SAFETY: `detect_tier() >= 2` verified avx2 + fma at runtime, and all
        // ring buffer lengths exceed their masks (`idx & mask < len`).
        return if p.swing > 0.0 {
            unsafe { fdn_process_block_avx2::<true>(io, p, st) }
        } else {
            unsafe { fdn_process_block_avx2::<false>(io, p, st) }
        };
    }
    fdn_process_block_scalar(io, p, st)
}

#[inline(always)]
fn hadamard8_scalar(v: &mut [f32; 8]) {
    let [a0, a1, a2, a3, a4, a5, a6, a7] = *v;
    let (b0, b1) = (a0 + a1, a0 - a1);
    let (b2, b3) = (a2 + a3, a2 - a3);
    let (b4, b5) = (a4 + a5, a4 - a5);
    let (b6, b7) = (a6 + a7, a6 - a7);
    let (c0, c2) = (b0 + b2, b0 - b2);
    let (c1, c3) = (b1 + b3, b1 - b3);
    let (c4, c6) = (b4 + b6, b4 - b6);
    let (c5, c7) = (b5 + b7, b5 - b7);
    const SCALE: f32 = FRAC_1_SQRT_2 * 0.5;
    *v = [
        (c0 + c4) * SCALE,
        (c1 + c5) * SCALE,
        (c2 + c6) * SCALE,
        (c3 + c7) * SCALE,
        (c0 - c4) * SCALE,
        (c1 - c5) * SCALE,
        (c2 - c6) * SCALE,
        (c3 - c7) * SCALE,
    ];
}

fn fdn_process_block_scalar(io: &mut [[f32; 2]], p: &FdnBlockParams, st: FdnBlockState<'_>) -> f32 {
    let mut pre_w = *st.pre_w;
    let mut diff_w = *st.diff_w;
    let mut line_w = *st.line_w;
    let mut lows = *st.lows;
    let mut out_st = *st.out_state;
    let mut sin_p = *st.sin_p;
    let mut cos_p = *st.cos_p;
    let modulated = p.swing > 0.0;
    let mut block_peak = 0.0f32;
    let line_max_back: [f32; 8] =
        std::array::from_fn(|i| st.line_bufs[i].len().saturating_sub(2) as f32);
    const SIGNS: [f32; 8] = [1.0, -1.0, 1.0, -1.0, 1.0, -1.0, 1.0, -1.0];

    for frame in io.iter_mut() {
        let [l, r] = *frame;
        let pre_rd = pre_w.wrapping_sub(st.pre_len) & st.pre_mask;
        let mut x = st.pre_buf.get(pre_rd).copied().unwrap_or(0.0);
        if let Some(slot) = st.pre_buf.get_mut(pre_w) {
            *slot = flush_f32(0.5 * (l + r));
        }
        pre_w = (pre_w + 1) & st.pre_mask;

        for i in 0..4 {
            let m = st.diff_masks[i];
            let dw = diff_w[i];
            let rd = dw.wrapping_sub(st.diff_lens[i]) & m;
            let d_val = st.diff_bufs[i].get(rd).copied().unwrap_or(0.0);
            let y = d_val - p.diffusion * x;
            if let Some(slot) = st.diff_bufs[i].get_mut(dw) {
                *slot = flush_f32(x + p.diffusion * y);
            }
            diff_w[i] = (dw + 1) & m;
            x = y;
        }

        let mut y = [0.0f32; 8];
        if modulated {
            let s1 = p.swing * (0.5 + 0.5 * sin_p as f32);
            let s2 = p.swing * (0.5 + 0.5 * cos_p as f32);
            let next_s = sin_p * p.step_c + cos_p * p.step_s;
            let next_c = cos_p * p.step_c - sin_p * p.step_s;
            sin_p = next_s;
            cos_p = next_c;
            let offsets = [0.0, s2, s1, s2, s1, s2, s1, s2];
            for i in 0..8 {
                let m = st.line_masks[i];
                let out = if i == 0 {
                    st.line_bufs[0]
                        .get(line_w.wrapping_sub(st.line_lens[0]) & m)
                        .copied()
                        .unwrap_or(0.0)
                } else {
                    let back = (st.line_lens[i] as f32 + offsets[i]).min(line_max_back[i]);
                    let whole = back as usize;
                    let t = back - whole as f32;
                    let i0 = line_w.wrapping_sub(whole) & m;
                    let i1 = i0.wrapping_sub(1) & m;
                    let a = st.line_bufs[i].get(i0).copied().unwrap_or(0.0);
                    let b = st.line_bufs[i].get(i1).copied().unwrap_or(0.0);
                    a + t * (b - a)
                };
                lows[i] = out + p.damp * (lows[i] - out);
                y[i] = lows[i] * p.gains[i];
            }
        } else {
            for i in 0..8 {
                let m = st.line_masks[i];
                let out = st.line_bufs[i]
                    .get(line_w.wrapping_sub(st.line_lens[i]) & m)
                    .copied()
                    .unwrap_or(0.0);
                lows[i] = out + p.damp * (lows[i] - out);
                y[i] = lows[i] * p.gains[i];
            }
        }

        let [a, b, c, d, e, f, g, h] = y;
        let (left, right) = (a - c + e - g, b - d + f - h);
        hadamard8_scalar(&mut y);
        for i in 0..8 {
            let w = flush_f32(y[i] + SIGNS[i] * x);
            block_peak = block_peak.max(w.abs());
            let idx = line_w & st.line_masks[i];
            if let Some(slot) = st.line_bufs[i].get_mut(idx) {
                *slot = w;
            }
        }
        line_w = line_w.wrapping_add(1);

        let mid = 0.5 * (left + right);
        let side = 0.5 * (left - right) * p.stereo;
        let vl = mid + side;
        let vr = mid - side;
        let cut_l = vl + p.high_cut * (out_st[0][0] - vl);
        let low_l = cut_l + p.shelf * (out_st[0][1] - cut_l);
        out_st[0] = [cut_l, low_l];
        let cut_r = vr + p.high_cut * (out_st[1][0] - vr);
        let low_r = cut_r + p.shelf * (out_st[1][1] - cut_r);
        out_st[1] = [cut_r, low_r];
        let out_l = p.wet_half * (cut_l + p.shelf_gain * low_l);
        let out_r = p.wet_half * (cut_r + p.shelf_gain * low_r);
        block_peak = block_peak.max(out_l.abs()).max(out_r.abs());
        *frame = [out_l, out_r];
    }

    *st.pre_w = pre_w;
    *st.diff_w = diff_w;
    *st.line_w = line_w;
    *st.lows = lows;
    *st.out_state = out_st;
    *st.sin_p = sin_p;
    *st.cos_p = cos_p;
    block_peak
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2,fma")]
#[inline]
pub(super) fn transpose8x8_avx2(r: &mut [std::arch::x86_64::__m256; 8]) {
    use std::arch::x86_64::{
        _mm256_permute2f128_ps, _mm256_shuffle_ps, _mm256_unpackhi_ps, _mm256_unpacklo_ps,
    };
    let t0 = _mm256_unpacklo_ps(r[0], r[1]);
    let t1 = _mm256_unpackhi_ps(r[0], r[1]);
    let t2 = _mm256_unpacklo_ps(r[2], r[3]);
    let t3 = _mm256_unpackhi_ps(r[2], r[3]);
    let t4 = _mm256_unpacklo_ps(r[4], r[5]);
    let t5 = _mm256_unpackhi_ps(r[4], r[5]);
    let t6 = _mm256_unpacklo_ps(r[6], r[7]);
    let t7 = _mm256_unpackhi_ps(r[6], r[7]);

    let s0 = _mm256_shuffle_ps::<0x44>(t0, t2);
    let s1 = _mm256_shuffle_ps::<0xEE>(t0, t2);
    let s2 = _mm256_shuffle_ps::<0x44>(t1, t3);
    let s3 = _mm256_shuffle_ps::<0xEE>(t1, t3);
    let s4 = _mm256_shuffle_ps::<0x44>(t4, t6);
    let s5 = _mm256_shuffle_ps::<0xEE>(t4, t6);
    let s6 = _mm256_shuffle_ps::<0x44>(t5, t7);
    let s7 = _mm256_shuffle_ps::<0xEE>(t5, t7);

    r[0] = _mm256_permute2f128_ps::<0x20>(s0, s4);
    r[1] = _mm256_permute2f128_ps::<0x20>(s1, s5);
    r[2] = _mm256_permute2f128_ps::<0x20>(s2, s6);
    r[3] = _mm256_permute2f128_ps::<0x20>(s3, s7);
    r[4] = _mm256_permute2f128_ps::<0x31>(s0, s4);
    r[5] = _mm256_permute2f128_ps::<0x31>(s1, s5);
    r[6] = _mm256_permute2f128_ps::<0x31>(s2, s6);
    r[7] = _mm256_permute2f128_ps::<0x31>(s3, s7);
}

#[cfg(target_arch = "x86_64")]
#[inline(always)]
unsafe fn ring_read_contig(src: *const f32, mask: usize, start: usize, dst: *mut f32, n: usize) {
    let cap = mask + 1;
    let s = start & mask;
    let first = (cap - s).min(n);
    // SAFETY: Caller verified `buf.len() > mask` and `dst` has room for `n` floats.
    unsafe {
        std::ptr::copy_nonoverlapping(src.add(s), dst, first);
        if first < n {
            std::ptr::copy_nonoverlapping(src, dst.add(first), n - first);
        }
    }
}

#[cfg(target_arch = "x86_64")]
#[inline(always)]
unsafe fn ring_write_contig(dst: *mut f32, mask: usize, start: usize, src: *const f32, n: usize) {
    let cap = mask + 1;
    let s = start & mask;
    let first = (cap - s).min(n);
    // SAFETY: Caller verified `buf.len() > mask` and `src` has `n` floats.
    unsafe {
        std::ptr::copy_nonoverlapping(src, dst.add(s), first);
        if first < n {
            std::ptr::copy_nonoverlapping(src.add(first), dst, n - first);
        }
    }
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2,fma")]
#[inline]
unsafe fn read_ring_lerp_const_w_avx2(
    buf_ptr: *const f32,
    mask: usize,
    start: usize,
    l_len_f: f32,
    whole_f: f32,
    s_ptr: *const f32,
    out_ptr: *mut f32,
    rlen: usize,
) {
    use std::arch::x86_64::{
        _mm256_add_ps, _mm256_fmadd_ps, _mm256_loadu_ps, _mm256_set1_ps, _mm256_storeu_ps,
        _mm256_sub_ps,
    };
    let cap = mask + 1;
    let s0 = start & mask;
    let v_lf = _mm256_set1_ps(l_len_f);
    let v_wf = _mm256_set1_ps(whole_f);
    // SAFETY: Caller verified `buf.len() > mask` and `s_ptr`/`out_ptr` have `rlen` floats.
    unsafe {
        if s0 >= 1 && s0 + rlen <= cap {
            let p0 = buf_ptr.add(s0);
            let p1 = buf_ptr.add(s0 - 1);
            let mut k = 0usize;
            while k + 8 <= rlen {
                let va = _mm256_loadu_ps(p0.add(k));
                let vb = _mm256_loadu_ps(p1.add(k));
                let vs = _mm256_loadu_ps(s_ptr.add(k));
                let vt = _mm256_sub_ps(_mm256_add_ps(v_lf, vs), v_wf);
                let v = _mm256_fmadd_ps(vt, _mm256_sub_ps(vb, va), va);
                _mm256_storeu_ps(out_ptr.add(k), v);
                k += 8;
            }
            while k < rlen {
                let a = *p0.add(k);
                let b = *p1.add(k);
                let t = (l_len_f + *s_ptr.add(k)) - whole_f;
                *out_ptr.add(k) = a + t * (b - a);
                k += 1;
            }
        } else {
            for k in 0..rlen {
                let i0 = start.wrapping_add(k) & mask;
                let i1 = i0.wrapping_sub(1) & mask;
                let a = *buf_ptr.add(i0);
                let b = *buf_ptr.add(i1);
                let t = (l_len_f + *s_ptr.add(k)) - whole_f;
                *out_ptr.add(k) = a + t * (b - a);
            }
        }
    }
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2,fma")]
unsafe fn fdn_process_block_avx2<const MODULATED: bool>(
    io: &mut [[f32; 2]],
    p: &FdnBlockParams,
    st: FdnBlockState<'_>,
) -> f32 {
    use std::arch::x86_64::{
        __m128, __m256, _CMP_GE_OQ, _CMP_LT_OQ, _mm_and_ps, _mm_castsi128_ps, _mm_fmadd_ps,
        _mm_load_ss, _mm_max_ps, _mm_mul_ps, _mm_set1_epi32, _mm_set1_ps, _mm_setr_ps,
        _mm_setzero_ps, _mm_sub_ps, _mm_unpacklo_ps, _mm256_add_ps, _mm256_and_ps,
        _mm256_castpd_ps, _mm256_castps_pd, _mm256_castsi256_ps, _mm256_cmp_ps, _mm256_fmadd_ps,
        _mm256_fmsub_ps, _mm256_fnmadd_ps, _mm256_hadd_ps, _mm256_loadu_ps, _mm256_max_ps,
        _mm256_mul_ps, _mm256_permute4x64_pd, _mm256_set1_epi32, _mm256_set1_ps, _mm256_setzero_ps,
        _mm256_storeu_ps, _mm256_sub_ps,
    };

    let l_lens = st.line_lens;
    let min_line_len = l_lens.iter().copied().min().unwrap_or(0);
    if min_line_len < 8 {
        return fdn_process_block_scalar(io, p, st);
    }
    if MODULATED {
        let safe_mod = (1..8).all(|i| {
            let max_back = st.line_bufs[i].len().saturating_sub(2) as f32;
            (l_lens[i] as f32 + p.swing) <= max_back
        });
        if !safe_mod {
            return fdn_process_block_scalar(io, p, st);
        }
    }

    let chunk_cap = min_line_len.min(64);
    let pre_ptr = st.pre_buf.as_mut_ptr();
    let pre_mask = st.pre_mask;
    let pre_len = st.pre_len;
    let mut pre_w = *st.pre_w;

    let d_ptrs: [*mut f32; 4] = [
        st.diff_bufs[0].as_mut_ptr(),
        st.diff_bufs[1].as_mut_ptr(),
        st.diff_bufs[2].as_mut_ptr(),
        st.diff_bufs[3].as_mut_ptr(),
    ];
    let d_masks = st.diff_masks;
    let d_lens = st.diff_lens;
    let mut d_w = *st.diff_w;

    let l_ptrs: [*mut f32; 8] = [
        st.line_bufs[0].as_mut_ptr(),
        st.line_bufs[1].as_mut_ptr(),
        st.line_bufs[2].as_mut_ptr(),
        st.line_bufs[3].as_mut_ptr(),
        st.line_bufs[4].as_mut_ptr(),
        st.line_bufs[5].as_mut_ptr(),
        st.line_bufs[6].as_mut_ptr(),
        st.line_bufs[7].as_mut_ptr(),
    ];
    let l_masks = st.line_masks;
    let mut line_w = *st.line_w;

    // SAFETY: `[f32; 8]` and `__m256` have identical 32-byte layout.
    let mut v_low: __m256 = unsafe { std::mem::transmute(*st.lows) };
    let v_gains: __m256 = unsafe { std::mem::transmute(p.gains) };
    let v_damp = _mm256_set1_ps(p.damp);
    let v_diff = _mm256_set1_ps(p.diffusion);
    let v_half = _mm256_set1_ps(0.5);
    let v_half_stereo = _mm256_set1_ps(0.5 * p.stereo);
    let v_scale = _mm256_set1_ps(FRAC_1_SQRT_2 * 0.5);
    let v_abs_mask = _mm256_castsi256_ps(_mm256_set1_epi32(0x7FFF_FFFF));
    let v_thresh = _mm256_set1_ps(1e-20);
    let v_inf = _mm256_set1_ps(f32::INFINITY);
    let mut v_peak = _mm256_setzero_ps();

    let v_hc = _mm_set1_ps(p.high_cut);
    let v_sh = _mm_set1_ps(p.shelf);
    let v_sg = _mm_set1_ps(p.shelf_gain);
    let v_wet_half = _mm_set1_ps(p.wet_half);
    let v_abs_mask_128 = _mm_castsi128_ps(_mm_set1_epi32(0x7FFF_FFFF));
    let mut v_cut: __m128 = _mm_setr_ps(st.out_state[0][0], st.out_state[1][0], 0.0, 0.0);
    let mut v_low_out: __m128 = _mm_setr_ps(st.out_state[0][1], st.out_state[1][1], 0.0, 0.0);
    let mut v_out_peak: __m128 = _mm_setzero_ps();

    let mut sin_p = *st.sin_p;
    let mut cos_p = *st.cos_p;
    let diff = p.diffusion;
    let swing = p.swing;
    let step_s = p.step_s;
    let step_c = p.step_c;

    let mut mono_in = [0.0f32; 64];
    let mut x_buf = [0.0f32; 64];
    let mut d_tmp = [0.0f32; 64];
    let mut w_tmp = [0.0f32; 64];
    let mut line_buf = [[0.0f32; 64]; 8];
    let mut vl_buf = [0.0f32; 64];
    let mut vr_buf = [0.0f32; 64];
    let mut w1_arr = [0usize; 64];
    let mut t1_arr = [0.0f32; 64];
    let mut w2_arr = [0usize; 64];
    let mut t2_arr = [0.0f32; 64];

    const TAIL_MASKS: [[u32; 8]; 9] = [
        [0, 0, 0, 0, 0, 0, 0, 0],
        [!0, 0, 0, 0, 0, 0, 0, 0],
        [!0, !0, 0, 0, 0, 0, 0, 0],
        [!0, !0, !0, 0, 0, 0, 0, 0],
        [!0, !0, !0, !0, 0, 0, 0, 0],
        [!0, !0, !0, !0, !0, 0, 0, 0],
        [!0, !0, !0, !0, !0, !0, 0, 0],
        [!0, !0, !0, !0, !0, !0, !0, 0],
        [!0, !0, !0, !0, !0, !0, !0, !0],
    ];

    // SAFETY: Caller validated `buf.len() > mask` for predelay, 4 diffusers, and 8 lines.
    unsafe {
        for chunk in io.chunks_mut(chunk_cap) {
            let n = chunk.len();
            let vecs = n.div_ceil(8);
            let full_vecs = n / 8;

            // Stage 1a: Stereo-to-mono + branchless FTZ
            let io_ptr = chunk.as_ptr().cast::<f32>();
            for v in 0..full_vecs {
                let base = v * 16;
                let a = _mm256_loadu_ps(io_ptr.add(base));
                let b = _mm256_loadu_ps(io_ptr.add(base + 8));
                let h = _mm256_hadd_ps(a, b);
                let sum = _mm256_castpd_ps(_mm256_permute4x64_pd::<0xD8>(_mm256_castps_pd(h)));
                let raw = _mm256_mul_ps(sum, v_half);
                let vabs = _mm256_and_ps(raw, v_abs_mask);
                let vkeep = _mm256_and_ps(
                    _mm256_cmp_ps::<_CMP_GE_OQ>(vabs, v_thresh),
                    _mm256_cmp_ps::<_CMP_LT_OQ>(vabs, v_inf),
                );
                _mm256_storeu_ps(mono_in.as_mut_ptr().add(v * 8), _mm256_and_ps(raw, vkeep));
            }
            for f in (full_vecs * 8)..n {
                let [l, r] = *chunk.as_ptr().add(f);
                *mono_in.as_mut_ptr().add(f) = flush_f32(0.5 * (l + r));
            }

            // Stage 1b: Predelay
            if pre_len >= n {
                ring_read_contig(
                    pre_ptr,
                    pre_mask,
                    pre_w.wrapping_sub(pre_len),
                    x_buf.as_mut_ptr(),
                    n,
                );
                ring_write_contig(pre_ptr, pre_mask, pre_w, mono_in.as_ptr(), n);
                pre_w = (pre_w + n) & pre_mask;
            } else {
                for f in 0..n {
                    *x_buf.as_mut_ptr().add(f) =
                        *pre_ptr.add(pre_w.wrapping_sub(pre_len) & pre_mask);
                    *pre_ptr.add(pre_w & pre_mask) = *mono_in.as_ptr().add(f);
                    pre_w = (pre_w + 1) & pre_mask;
                }
            }

            // Stage 1c: 4 Schroeder allpass diffusers (8-wide AVX2 when dl >= n)
            for k in 0..4 {
                let d_ptr = d_ptrs[k];
                let dm = d_masks[k];
                let dl = d_lens[k];
                let mut dw = d_w[k];
                if dl >= n {
                    ring_read_contig(d_ptr, dm, dw.wrapping_sub(dl), d_tmp.as_mut_ptr(), n);
                    for v in 0..vecs {
                        let off = v * 8;
                        let vx = _mm256_loadu_ps(x_buf.as_ptr().add(off));
                        let vd = _mm256_loadu_ps(d_tmp.as_ptr().add(off));
                        let vy = _mm256_fnmadd_ps(v_diff, vx, vd);
                        let vw_raw = _mm256_fmadd_ps(v_diff, vy, vx);
                        let vabs = _mm256_and_ps(vw_raw, v_abs_mask);
                        let vkeep = _mm256_and_ps(
                            _mm256_cmp_ps::<_CMP_GE_OQ>(vabs, v_thresh),
                            _mm256_cmp_ps::<_CMP_LT_OQ>(vabs, v_inf),
                        );
                        _mm256_storeu_ps(w_tmp.as_mut_ptr().add(off), _mm256_and_ps(vw_raw, vkeep));
                        _mm256_storeu_ps(x_buf.as_mut_ptr().add(off), vy);
                    }
                    ring_write_contig(d_ptr, dm, dw, w_tmp.as_ptr(), n);
                    dw = (dw + n) & dm;
                } else {
                    for f in 0..n {
                        let x = *x_buf.as_ptr().add(f);
                        let d = *d_ptr.add(dw.wrapping_sub(dl) & dm);
                        let y = d - diff * x;
                        *d_ptr.add(dw & dm) = flush_f32(x + diff * y);
                        dw = (dw + 1) & dm;
                        *x_buf.as_mut_ptr().add(f) = y;
                    }
                }
                d_w[k] = dw;
            }

            // Stage 2: 8-line delay reads -> line_buf[0..8][0..n]
            ring_read_contig(
                l_ptrs[0],
                l_masks[0],
                line_w.wrapping_sub(l_lens[0]),
                line_buf[0].as_mut_ptr(),
                n,
            );
            if MODULATED {
                for f in 0..n {
                    let s1 = swing * (0.5 + 0.5 * sin_p as f32);
                    let s2 = swing * (0.5 + 0.5 * cos_p as f32);
                    let next_s = sin_p * step_c + cos_p * step_s;
                    let next_c = cos_p * step_c - sin_p * step_s;
                    sin_p = next_s;
                    cos_p = next_c;
                    *w1_arr.as_mut_ptr().add(f) = s1 as usize;
                    *t1_arr.as_mut_ptr().add(f) = s1;
                    *w2_arr.as_mut_ptr().add(f) = s2 as usize;
                    *t2_arr.as_mut_ptr().add(f) = s2;
                }
                // Lines 2, 4, 6 share w1/s1; split into constant-w1 runs.
                let mut rs = 0usize;
                while rs < n {
                    let wv = *w1_arr.as_ptr().add(rs);
                    let mut re = rs + 1;
                    while re < n && *w1_arr.as_ptr().add(re) == wv {
                        re += 1;
                    }
                    let rlen = re - rs;
                    let base_w = line_w.wrapping_add(rs).wrapping_sub(wv);
                    for i in [2usize, 4, 6] {
                        let ll = l_lens[i];
                        read_ring_lerp_const_w_avx2(
                            l_ptrs[i],
                            l_masks[i],
                            base_w.wrapping_sub(ll),
                            ll as f32,
                            (ll + wv) as f32,
                            t1_arr.as_ptr().add(rs),
                            line_buf[i].as_mut_ptr().add(rs),
                            rlen,
                        );
                    }
                    rs = re;
                }
                // Lines 1, 3, 5, 7 share w2/s2; split into constant-w2 runs.
                let mut rs = 0usize;
                while rs < n {
                    let wv = *w2_arr.as_ptr().add(rs);
                    let mut re = rs + 1;
                    while re < n && *w2_arr.as_ptr().add(re) == wv {
                        re += 1;
                    }
                    let rlen = re - rs;
                    let base_w = line_w.wrapping_add(rs).wrapping_sub(wv);
                    for i in [1usize, 3, 5, 7] {
                        let ll = l_lens[i];
                        read_ring_lerp_const_w_avx2(
                            l_ptrs[i],
                            l_masks[i],
                            base_w.wrapping_sub(ll),
                            ll as f32,
                            (ll + wv) as f32,
                            t2_arr.as_ptr().add(rs),
                            line_buf[i].as_mut_ptr().add(rs),
                            rlen,
                        );
                    }
                    rs = re;
                }
            } else {
                for i in 1..8 {
                    ring_read_contig(
                        l_ptrs[i],
                        l_masks[i],
                        line_w.wrapping_sub(l_lens[i]),
                        line_buf[i].as_mut_ptr(),
                        n,
                    );
                }
            }

            // Stage 3: In-place 8x8 transpose -> 8-line damping + feedback gain -> 8x8 transpose
            for v in 0..full_vecs {
                let off = v * 8;
                let mut r = [
                    _mm256_loadu_ps(line_buf[0].as_ptr().add(off)),
                    _mm256_loadu_ps(line_buf[1].as_ptr().add(off)),
                    _mm256_loadu_ps(line_buf[2].as_ptr().add(off)),
                    _mm256_loadu_ps(line_buf[3].as_ptr().add(off)),
                    _mm256_loadu_ps(line_buf[4].as_ptr().add(off)),
                    _mm256_loadu_ps(line_buf[5].as_ptr().add(off)),
                    _mm256_loadu_ps(line_buf[6].as_ptr().add(off)),
                    _mm256_loadu_ps(line_buf[7].as_ptr().add(off)),
                ];
                transpose8x8_avx2(&mut r);
                for rf in &mut r {
                    v_low = _mm256_fmadd_ps(v_damp, _mm256_sub_ps(v_low, *rf), *rf);
                    *rf = _mm256_mul_ps(v_low, v_gains);
                }
                transpose8x8_avx2(&mut r);
                for c in 0..8 {
                    _mm256_storeu_ps(line_buf[c].as_mut_ptr().add(off), r[c]);
                }
            }
            if full_vecs * 8 < n {
                for f in (full_vecs * 8)..n {
                    let v_out: __m256 = std::mem::transmute([
                        *line_buf[0].as_ptr().add(f),
                        *line_buf[1].as_ptr().add(f),
                        *line_buf[2].as_ptr().add(f),
                        *line_buf[3].as_ptr().add(f),
                        *line_buf[4].as_ptr().add(f),
                        *line_buf[5].as_ptr().add(f),
                        *line_buf[6].as_ptr().add(f),
                        *line_buf[7].as_ptr().add(f),
                    ]);
                    v_low = _mm256_fmadd_ps(v_damp, _mm256_sub_ps(v_low, v_out), v_out);
                    let vy: [f32; 8] = std::mem::transmute(_mm256_mul_ps(v_low, v_gains));
                    for c in 0..8 {
                        *line_buf[c].as_mut_ptr().add(f) = vy[c];
                    }
                }
            }

            // Stage 4: Time-vectorized stereo taps + Hadamard + feedback + FTZ + peak
            for v in 0..vecs {
                let off = v * 8;
                let y0 = _mm256_loadu_ps(line_buf[0].as_ptr().add(off));
                let y1 = _mm256_loadu_ps(line_buf[1].as_ptr().add(off));
                let y2 = _mm256_loadu_ps(line_buf[2].as_ptr().add(off));
                let y3 = _mm256_loadu_ps(line_buf[3].as_ptr().add(off));
                let y4 = _mm256_loadu_ps(line_buf[4].as_ptr().add(off));
                let y5 = _mm256_loadu_ps(line_buf[5].as_ptr().add(off));
                let y6 = _mm256_loadu_ps(line_buf[6].as_ptr().add(off));
                let y7 = _mm256_loadu_ps(line_buf[7].as_ptr().add(off));

                // Stereo taps + mid/side
                let v_left = _mm256_add_ps(_mm256_sub_ps(y0, y2), _mm256_sub_ps(y4, y6));
                let v_right = _mm256_add_ps(_mm256_sub_ps(y1, y3), _mm256_sub_ps(y5, y7));
                let v_mid = _mm256_mul_ps(v_half, _mm256_add_ps(v_left, v_right));
                let v_side = _mm256_mul_ps(v_half_stereo, _mm256_sub_ps(v_left, v_right));
                _mm256_storeu_ps(vl_buf.as_mut_ptr().add(off), _mm256_add_ps(v_mid, v_side));
                _mm256_storeu_ps(vr_buf.as_mut_ptr().add(off), _mm256_sub_ps(v_mid, v_side));

                // Shuffle-free orthonormal 8-point Walsh-Hadamard + fused feedback
                let b0 = _mm256_add_ps(y0, y1);
                let b1 = _mm256_sub_ps(y0, y1);
                let b2 = _mm256_add_ps(y2, y3);
                let b3 = _mm256_sub_ps(y2, y3);
                let b4 = _mm256_add_ps(y4, y5);
                let b5 = _mm256_sub_ps(y4, y5);
                let b6 = _mm256_add_ps(y6, y7);
                let b7 = _mm256_sub_ps(y6, y7);

                let c0 = _mm256_add_ps(b0, b2);
                let c2 = _mm256_sub_ps(b0, b2);
                let c1 = _mm256_add_ps(b1, b3);
                let c3 = _mm256_sub_ps(b1, b3);
                let c4 = _mm256_add_ps(b4, b6);
                let c6 = _mm256_sub_ps(b4, b6);
                let c5 = _mm256_add_ps(b5, b7);
                let c7 = _mm256_sub_ps(b5, b7);

                let vx = _mm256_loadu_ps(x_buf.as_ptr().add(off));
                let ws = [
                    _mm256_fmadd_ps(_mm256_add_ps(c0, c4), v_scale, vx),
                    _mm256_fmsub_ps(_mm256_add_ps(c1, c5), v_scale, vx),
                    _mm256_fmadd_ps(_mm256_add_ps(c2, c6), v_scale, vx),
                    _mm256_fmsub_ps(_mm256_add_ps(c3, c7), v_scale, vx),
                    _mm256_fmadd_ps(_mm256_sub_ps(c0, c4), v_scale, vx),
                    _mm256_fmsub_ps(_mm256_sub_ps(c1, c5), v_scale, vx),
                    _mm256_fmadd_ps(_mm256_sub_ps(c2, c6), v_scale, vx),
                    _mm256_fmsub_ps(_mm256_sub_ps(c3, c7), v_scale, vx),
                ];

                let lane_mask: __m256 = if off + 8 <= n {
                    std::mem::transmute(TAIL_MASKS[8])
                } else {
                    std::mem::transmute(TAIL_MASKS[n - off])
                };

                for (c, &w_raw) in ws.iter().enumerate() {
                    let vabs = _mm256_and_ps(w_raw, v_abs_mask);
                    let vkeep = _mm256_and_ps(
                        _mm256_cmp_ps::<_CMP_GE_OQ>(vabs, v_thresh),
                        _mm256_cmp_ps::<_CMP_LT_OQ>(vabs, v_inf),
                    );
                    let vw = _mm256_and_ps(w_raw, vkeep);
                    _mm256_storeu_ps(line_buf[c].as_mut_ptr().add(off), vw);
                    v_peak =
                        _mm256_max_ps(v_peak, _mm256_and_ps(_mm256_and_ps(vabs, vkeep), lane_mask));
                }
            }

            // Contiguous ring writes for all 8 lines
            for c in 0..8 {
                ring_write_contig(l_ptrs[c], l_masks[c], line_w, line_buf[c].as_ptr(), n);
            }
            line_w = line_w.wrapping_add(n);

            // Stage 5: 2-lane SSE+FMA stereo output filter (high-cut + low-shelf)
            for f in 0..n {
                let v_in = _mm_unpacklo_ps(
                    _mm_load_ss(vl_buf.as_ptr().add(f)),
                    _mm_load_ss(vr_buf.as_ptr().add(f)),
                );
                v_cut = _mm_fmadd_ps(v_hc, _mm_sub_ps(v_cut, v_in), v_in);
                v_low_out = _mm_fmadd_ps(v_sh, _mm_sub_ps(v_low_out, v_cut), v_cut);
                let v_out = _mm_mul_ps(v_wet_half, _mm_fmadd_ps(v_sg, v_low_out, v_cut));
                v_out_peak = _mm_max_ps(v_out_peak, _mm_and_ps(v_out, v_abs_mask_128));
                let tmp: [f32; 4] = std::mem::transmute(v_out);
                *chunk.as_mut_ptr().add(f) = [tmp[0], tmp[1]];
            }
        }
    }

    *st.pre_w = pre_w;
    *st.diff_w = d_w;
    *st.line_w = line_w;
    // SAFETY: `[f32; 8]`/`[f32; 4]` and `__m256`/`__m128` have identical layouts.
    *st.lows = unsafe { std::mem::transmute::<__m256, [f32; 8]>(v_low) };
    let cut_arr: [f32; 4] = unsafe { std::mem::transmute(v_cut) };
    let low_arr: [f32; 4] = unsafe { std::mem::transmute(v_low_out) };
    *st.out_state = [[cut_arr[0], low_arr[0]], [cut_arr[1], low_arr[1]]];
    *st.sin_p = sin_p;
    *st.cos_p = cos_p;
    let out_p_arr: [f32; 4] = unsafe { std::mem::transmute(v_out_peak) };
    let out_peak = out_p_arr[0].max(out_p_arr[1]);
    let peak_arr: [f32; 8] = unsafe { std::mem::transmute(v_peak) };
    peak_arr.into_iter().fold(out_peak, f32::max)
}

pub use super::reverb_net::*;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cmac_complex_and_split_match_scalar() {
        let n = 37;
        let h: Vec<[f32; 2]> = (0..n)
            .map(|i| [0.1 * i as f32 - 1.5, 0.05 * i as f32])
            .collect();
        let x: Vec<[f32; 2]> = (0..n)
            .map(|i| [0.2 - 0.03 * i as f32, -0.1 * i as f32])
            .collect();
        let mut acc_simd = vec![[0.25f32, -0.5f32]; n];
        let mut acc_ref = acc_simd.clone();
        cmac_add_complex(&mut acc_simd, &h, &x);
        cmac_add_complex_scalar(&mut acc_ref, &h, &x);
        for (a, b) in acc_simd.iter().zip(acc_ref.iter()) {
            assert!((a[0] - b[0]).abs() < 1e-5, "{a:?} vs {b:?}");
            assert!((a[1] - b[1]).abs() < 1e-5, "{a:?} vs {b:?}");
        }

        let mut are = vec![0.25f32; n];
        let mut aim = vec![-0.5f32; n];
        let hre: Vec<f32> = h.iter().map(|v| v[0]).collect();
        let him: Vec<f32> = h.iter().map(|v| v[1]).collect();
        let xre: Vec<f32> = x.iter().map(|v| v[0]).collect();
        let xim: Vec<f32> = x.iter().map(|v| v[1]).collect();
        cmac_add_split(&mut are, &mut aim, &hre, &him, &xre, &xim);
        for ((&r, &im), b) in are.iter().zip(aim.iter()).zip(acc_ref.iter()) {
            assert!((r - b[0]).abs() < 1e-5);
            assert!((im - b[1]).abs() < 1e-5);
        }
    }

    #[test]
    fn fir_head_and_fwht_match_scalar() {
        let head: [f32; 64] = std::array::from_fn(|i| ((i as f32) * 0.17).sin() * 0.1);
        let line: Vec<f32> = (0..127).map(|i| ((i as f32) * 0.23).cos()).collect();
        let mut out_simd = [0.0f32; 64];
        let mut out_ref = [0.0f32; 64];
        fir_head_block(&line, &head, &mut out_simd);
        fir_head_block_scalar(&line, &head, &mut out_ref);
        for (a, b) in out_simd.iter().zip(out_ref.iter()) {
            assert!((a - b).abs() < 1e-5, "{a} vs {b}");
        }

        let mut y = [1.0, 2.0, 3.0, 4.0, 5.0, 6.0, 7.0, 8.0];
        fwht_inplace(&mut y);
        fwht_inplace(&mut y);
        assert_eq!(y, [8.0, 16.0, 24.0, 32.0, 40.0, 48.0, 56.0, 64.0]);
    }
}
