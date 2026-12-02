//! Runtime-dispatched AVX2+FMA SIMD span kernels for 31-line Network,
//! Hadamard/FWHT, and Plate reverbs (re-exported via `simd::reverb`).

use super::detect_tier;
#[cfg(target_arch = "x86_64")]
use super::reverb::transpose8x8_avx2;
use crate::flush_f32;

// ---------------------------------------------------------------------------
// 3. Network Reverb & Hadamard AVX2+FMA Span Kernels
// ---------------------------------------------------------------------------

/// Linearly blends `x0` and `x1` using `d = swing * depth + base` over `n <= 64` frames.
#[inline]
pub fn network_lerp_span(
    d: &[f32; 64],
    i: &[i32; 64],
    x0: &[f32; 64],
    x1: &[f32; 64],
    out: &mut [f32; 64],
    n: usize,
) {
    let n = n.min(64);
    #[cfg(target_arch = "x86_64")]
    if detect_tier() >= 2 {
        // SAFETY: `detect_tier() >= 2` verified avx2 + fma at runtime.
        unsafe { network_lerp_span_avx2(d, i, x0, x1, out, n) };
        return;
    }
    for f in 0..n {
        if let (Some(&df), Some(&iv), Some(&a), Some(&b), Some(o)) =
            (d.get(f), i.get(f), x0.get(f), x1.get(f), out.get_mut(f))
        {
            let frac = df - iv as f32;
            *o = (1.0 - frac) * a + frac * b;
        }
    }
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2,fma")]
fn network_lerp_span_avx2(
    d: &[f32; 64],
    i: &[i32; 64],
    x0: &[f32; 64],
    x1: &[f32; 64],
    out: &mut [f32; 64],
    n: usize,
) {
    use std::arch::x86_64::{__m256, __m256i, _mm256_cvtepi32_ps, _mm256_fmadd_ps, _mm256_sub_ps};
    let vecs = n.div_ceil(8);
    let (dc, _) = d.as_chunks::<8>();
    let (ic, _) = i.as_chunks::<8>();
    let (x0c, _) = x0.as_chunks::<8>();
    let (x1c, _) = x1.as_chunks::<8>();
    let (oc, _) = out.as_chunks_mut::<8>();
    for ((((dv, iv), a), b), o) in dc
        .iter()
        .zip(ic.iter())
        .zip(x0c.iter())
        .zip(x1c.iter())
        .zip(oc.iter_mut())
        .take(vecs)
    {
        // SAFETY: `[f32; 8]`/`[i32; 8]` and `__m256`/`__m256i` have identical 32-byte layout.
        let vd: __m256 = unsafe { std::mem::transmute(*dv) };
        let vi: __m256i = unsafe { std::mem::transmute(*iv) };
        let va: __m256 = unsafe { std::mem::transmute(*a) };
        let vb: __m256 = unsafe { std::mem::transmute(*b) };
        let frac = _mm256_sub_ps(vd, _mm256_cvtepi32_ps(vi));
        let res = _mm256_fmadd_ps(frac, _mm256_sub_ps(vb, va), va);
        *o = unsafe { std::mem::transmute::<__m256, [f32; 8]>(res) };
    }
}

/// 8-line parallel one-pole damping across `n <= 64` frames:
/// `h[c] = reads[c][f] * a[c] + b[c] * h[c]; reads[c][f] = h[c]`.
#[inline]
pub fn network_damp8(
    held: &mut [f32; 8],
    a: [f32; 8],
    b: [f32; 8],
    reads: &mut [[f32; 64]; 8],
    n: usize,
) {
    let n = n.min(64);
    #[cfg(target_arch = "x86_64")]
    if detect_tier() >= 2 {
        // SAFETY: `detect_tier() >= 2` verified avx2 + fma at runtime.
        unsafe { network_damp8_avx2(held, a, b, reads, n) };
        return;
    }
    for f in 0..n {
        for c in 0..8 {
            if let Some(r) = reads[c].get_mut(f) {
                let h = *r * a[c] + b[c] * held[c];
                held[c] = h;
                *r = h;
            }
        }
    }
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2,fma")]
fn network_damp8_avx2(
    held: &mut [f32; 8],
    a: [f32; 8],
    b: [f32; 8],
    reads: &mut [[f32; 64]; 8],
    n: usize,
) {
    use std::arch::x86_64::{
        __m256, _mm256_fmadd_ps, _mm256_loadu_ps, _mm256_mul_ps, _mm256_storeu_ps,
    };
    // SAFETY: `[f32; 8]` and `__m256` have identical 32-byte layout.
    let mut vh: __m256 = unsafe { std::mem::transmute(*held) };
    let va: __m256 = unsafe { std::mem::transmute(a) };
    let vb: __m256 = unsafe { std::mem::transmute(b) };
    let full_vecs = n / 8;
    // SAFETY: `n <= 64` and every `reads[c]` has length 64.
    unsafe {
        for v in 0..full_vecs {
            let off = v * 8;
            let mut r = [
                _mm256_loadu_ps(reads[0].as_ptr().add(off)),
                _mm256_loadu_ps(reads[1].as_ptr().add(off)),
                _mm256_loadu_ps(reads[2].as_ptr().add(off)),
                _mm256_loadu_ps(reads[3].as_ptr().add(off)),
                _mm256_loadu_ps(reads[4].as_ptr().add(off)),
                _mm256_loadu_ps(reads[5].as_ptr().add(off)),
                _mm256_loadu_ps(reads[6].as_ptr().add(off)),
                _mm256_loadu_ps(reads[7].as_ptr().add(off)),
            ];
            transpose8x8_avx2(&mut r);
            for rf in &mut r {
                vh = _mm256_fmadd_ps(*rf, va, _mm256_mul_ps(vb, vh));
                *rf = vh;
            }
            transpose8x8_avx2(&mut r);
            for c in 0..8 {
                _mm256_storeu_ps(reads[c].as_mut_ptr().add(off), r[c]);
            }
        }
        for f in (full_vecs * 8)..n {
            let vr: __m256 = std::mem::transmute([
                *reads[0].as_ptr().add(f),
                *reads[1].as_ptr().add(f),
                *reads[2].as_ptr().add(f),
                *reads[3].as_ptr().add(f),
                *reads[4].as_ptr().add(f),
                *reads[5].as_ptr().add(f),
                *reads[6].as_ptr().add(f),
                *reads[7].as_ptr().add(f),
            ]);
            vh = _mm256_fmadd_ps(vr, va, _mm256_mul_ps(vb, vh));
            let out: [f32; 8] = std::mem::transmute(vh);
            for c in 0..8 {
                *reads[c].as_mut_ptr().add(f) = out[c];
            }
        }
    }
    *held = unsafe { std::mem::transmute::<__m256, [f32; 8]>(vh) };
}

/// In-place unnormalised 32-point Walsh-Hadamard transform over `n <= 64` frames.
#[inline]
pub fn hadamard32_span(t: &mut [[f32; 64]; 32], n: usize) {
    let n = n.min(64);
    #[cfg(target_arch = "x86_64")]
    if detect_tier() >= 2 {
        // SAFETY: `detect_tier() >= 2` verified avx2 + fma at runtime.
        unsafe { hadamard32_span_avx2(t, n) };
        return;
    }
    for h in [1, 2, 4, 8, 16] {
        for pair in t.chunks_exact_mut(2 * h) {
            let (lo, hi) = pair.split_at_mut(h);
            for (a, b) in lo.iter_mut().zip(hi.iter_mut()) {
                for (av, bv) in a.iter_mut().zip(b.iter_mut()).take(n) {
                    (*av, *bv) = (*av + *bv, *av - *bv);
                }
            }
        }
    }
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2,fma")]
fn hadamard32_span_avx2(t: &mut [[f32; 64]; 32], n: usize) {
    use std::arch::x86_64::{__m256, _mm256_add_ps, _mm256_sub_ps};
    let vecs = n.div_ceil(8);
    for h in [1, 2, 4, 8, 16] {
        for pair in t.chunks_exact_mut(2 * h) {
            let (lo, hi) = pair.split_at_mut(h);
            for (a, b) in lo.iter_mut().zip(hi.iter_mut()) {
                let (ac, _) = a.as_chunks_mut::<8>();
                let (bc, _) = b.as_chunks_mut::<8>();
                for (av, bv) in ac.iter_mut().zip(bc.iter_mut()).take(vecs) {
                    // SAFETY: `[f32; 8]` and `__m256` have identical 32-byte layout.
                    let va: __m256 = unsafe { std::mem::transmute(*av) };
                    let vb: __m256 = unsafe { std::mem::transmute(*bv) };
                    *av = unsafe { std::mem::transmute::<__m256, [f32; 8]>(_mm256_add_ps(va, vb)) };
                    *bv = unsafe { std::mem::transmute::<__m256, [f32; 8]>(_mm256_sub_ps(va, vb)) };
                }
            }
        }
    }
}

/// Computes `out[f] = flush(mean * sum[f] + half * t_row[f])` for `f in 0..n`
/// and returns the maximum absolute value written.
#[inline]
pub fn network_feedback_span(
    sum: &[f32; 64],
    t_row: &[f32; 64],
    out: &mut [f32; 64],
    mean: f32,
    half: f32,
    n: usize,
) -> f32 {
    let n = n.min(64);
    #[cfg(target_arch = "x86_64")]
    if detect_tier() >= 2 {
        // SAFETY: `detect_tier() >= 2` verified avx2 + fma at runtime.
        return unsafe { network_feedback_span_avx2(sum, t_row, out, mean, half, n) };
    }
    let mut peak = 0.0f32;
    for (o, (&s, &t)) in out.iter_mut().zip(sum.iter().zip(t_row.iter())).take(n) {
        let u = flush_f32(mean * s + half * t);
        peak = peak.max(u.abs());
        *o = u;
    }
    peak
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2,fma")]
fn network_feedback_span_avx2(
    sum: &[f32; 64],
    t_row: &[f32; 64],
    out: &mut [f32; 64],
    mean: f32,
    half: f32,
    n: usize,
) -> f32 {
    use std::arch::x86_64::{
        __m256, _CMP_GE_OQ, _CMP_LT_OQ, _mm256_and_ps, _mm256_castsi256_ps, _mm256_cmp_ps,
        _mm256_fmadd_ps, _mm256_max_ps, _mm256_mul_ps, _mm256_set1_epi32, _mm256_set1_ps,
        _mm256_setzero_ps,
    };
    let vecs = n.div_ceil(8);
    let v_mean = _mm256_set1_ps(mean);
    let v_half = _mm256_set1_ps(half);
    let v_abs_mask = _mm256_castsi256_ps(_mm256_set1_epi32(0x7FFF_FFFF));
    let v_thresh = _mm256_set1_ps(1e-20);
    let v_inf = _mm256_set1_ps(f32::INFINITY);
    let mut v_peak = _mm256_setzero_ps();
    let (sc, _) = sum.as_chunks::<8>();
    let (tc, _) = t_row.as_chunks::<8>();
    let (oc, _) = out.as_chunks_mut::<8>();
    for (k, ((sv, tv), ov)) in sc
        .iter()
        .zip(tc.iter())
        .zip(oc.iter_mut())
        .take(vecs)
        .enumerate()
    {
        // SAFETY: `[f32; 8]` and `__m256` have identical 32-byte layout.
        let vs: __m256 = unsafe { std::mem::transmute(*sv) };
        let vt: __m256 = unsafe { std::mem::transmute(*tv) };
        let vu_raw = _mm256_fmadd_ps(v_half, vt, _mm256_mul_ps(v_mean, vs));
        let vabs = _mm256_and_ps(vu_raw, v_abs_mask);
        let vkeep = _mm256_and_ps(
            _mm256_cmp_ps::<_CMP_GE_OQ>(vabs, v_thresh),
            _mm256_cmp_ps::<_CMP_LT_OQ>(vabs, v_inf),
        );
        let vu = _mm256_and_ps(vu_raw, vkeep);
        let arr: [f32; 8] = unsafe { std::mem::transmute(vu) };
        *ov = arr;
        if (k + 1) * 8 <= n {
            v_peak = _mm256_max_ps(v_peak, _mm256_and_ps(vabs, vkeep));
        } else {
            let rem = n - k * 8;
            let mut tail = [0.0f32; 8];
            for (d, &s) in tail.iter_mut().zip(arr.iter()).take(rem) {
                *d = s.abs();
            }
            let vt_peak: __m256 = unsafe { std::mem::transmute(tail) };
            v_peak = _mm256_max_ps(v_peak, vt_peak);
        }
    }
    let p: [f32; 8] = unsafe { std::mem::transmute(v_peak) };
    p.into_iter().fold(0.0f32, f32::max)
}

/// Accumulates `acc[f] += gain * line[f]` for `f in 0..n` (`n <= 64`).
#[inline]
pub fn network_taps_accum(acc: &mut [f32; 64], line: &[f32; 64], gain: f32, n: usize) {
    let n = n.min(64);
    #[cfg(target_arch = "x86_64")]
    if detect_tier() >= 2 {
        // SAFETY: `detect_tier() >= 2` verified avx2 + fma at runtime.
        unsafe { network_taps_accum_avx2(acc, line, gain, n) };
        return;
    }
    for (a, &v) in acc.iter_mut().zip(line.iter()).take(n) {
        *a += gain * v;
    }
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2,fma")]
fn network_taps_accum_avx2(acc: &mut [f32; 64], line: &[f32; 64], gain: f32, n: usize) {
    use std::arch::x86_64::{__m256, _mm256_fmadd_ps, _mm256_set1_ps};
    let vecs = n.div_ceil(8);
    let vg = _mm256_set1_ps(gain);
    let (ac, _) = acc.as_chunks_mut::<8>();
    let (lc, _) = line.as_chunks::<8>();
    for (av, lv) in ac.iter_mut().zip(lc.iter()).take(vecs) {
        // SAFETY: `[f32; 8]` and `__m256` have identical 32-byte layout.
        let va: __m256 = unsafe { std::mem::transmute(*av) };
        let vl: __m256 = unsafe { std::mem::transmute(*lv) };
        *av = unsafe { std::mem::transmute::<__m256, [f32; 8]>(_mm256_fmadd_ps(vg, vl, va)) };
    }
}

/// Computes the 3 coupled allpass-unit ring writes (`out_v[0..3]`) and updates
/// `x[f] = x[f] * q + z0[f] * r` over `x.len() <= 64` frames, returning peak abs written.
#[allow(clippy::too_many_arguments)]
#[inline]
pub fn network_unit_ahead(
    z0: &[f32; 64],
    z1: &[f32; 64],
    z2: &[f32; 64],
    x: &mut [f32],
    cols: &[[f32; 4]; 3],
    q: f32,
    r: f32,
    out_v: &mut [[f32; 64]; 3],
) -> f32 {
    let n = x.len().min(64);
    #[cfg(target_arch = "x86_64")]
    if detect_tier() >= 2 {
        // SAFETY: `detect_tier() >= 2` verified avx2 + fma at runtime.
        return unsafe { network_unit_ahead_avx2(z0, z1, z2, x, cols, q, r, out_v, n) };
    }
    let mut peak = 0.0f32;
    for (ov, &[a, b, c, e]) in out_v.iter_mut().zip(cols.iter()) {
        for (v, (((&s0, &s1), &s2), &xv)) in ov
            .iter_mut()
            .zip(z0.iter().zip(z1.iter()).zip(z2.iter()).zip(x.iter()))
            .take(n)
        {
            let val = flush_f32(a * s0 + b * s1 + c * s2 + e * xv);
            peak = peak.max(val.abs());
            *v = val;
        }
    }
    for (xv, &s0) in x.iter_mut().zip(z0.iter()).take(n) {
        *xv = *xv * q + s0 * r;
    }
    peak
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2,fma")]
#[allow(clippy::too_many_arguments)]
fn network_unit_ahead_avx2(
    z0: &[f32; 64],
    z1: &[f32; 64],
    z2: &[f32; 64],
    x: &mut [f32],
    cols: &[[f32; 4]; 3],
    q: f32,
    r: f32,
    out_v: &mut [[f32; 64]; 3],
    n: usize,
) -> f32 {
    use std::arch::x86_64::{
        __m256, _CMP_GE_OQ, _CMP_LT_OQ, _mm256_and_ps, _mm256_castsi256_ps, _mm256_cmp_ps,
        _mm256_fmadd_ps, _mm256_max_ps, _mm256_mul_ps, _mm256_set1_epi32, _mm256_set1_ps,
        _mm256_setzero_ps,
    };
    let mut x_pad = [0.0f32; 64];
    if let (Some(dst), Some(src)) = (x_pad.get_mut(..n), x.get(..n)) {
        dst.copy_from_slice(src);
    }
    let vecs = n.div_ceil(8);
    let v_abs_mask = _mm256_castsi256_ps(_mm256_set1_epi32(0x7FFF_FFFF));
    let v_thresh = _mm256_set1_ps(1e-20);
    let v_inf = _mm256_set1_ps(f32::INFINITY);
    let mut v_peak = _mm256_setzero_ps();

    let (z0c, _) = z0.as_chunks::<8>();
    let (z1c, _) = z1.as_chunks::<8>();
    let (z2c, _) = z2.as_chunks::<8>();
    let (xc, _) = x_pad.as_chunks::<8>();

    for (ov, &[a, b, c, e]) in out_v.iter_mut().zip(cols.iter()) {
        let va = _mm256_set1_ps(a);
        let vb = _mm256_set1_ps(b);
        let vc = _mm256_set1_ps(c);
        let ve = _mm256_set1_ps(e);
        let (ovc, _) = ov.as_chunks_mut::<8>();
        for (k, (o, (((s0, s1), s2), xv))) in ovc
            .iter_mut()
            .zip(z0c.iter().zip(z1c.iter()).zip(z2c.iter()).zip(xc.iter()))
            .take(vecs)
            .enumerate()
        {
            // SAFETY: `[f32; 8]` and `__m256` have identical 32-byte layout.
            let v0: __m256 = unsafe { std::mem::transmute(*s0) };
            let v1: __m256 = unsafe { std::mem::transmute(*s1) };
            let v2: __m256 = unsafe { std::mem::transmute(*s2) };
            let vx: __m256 = unsafe { std::mem::transmute(*xv) };
            let acc = _mm256_fmadd_ps(
                ve,
                vx,
                _mm256_fmadd_ps(vc, v2, _mm256_fmadd_ps(vb, v1, _mm256_mul_ps(va, v0))),
            );
            let vabs = _mm256_and_ps(acc, v_abs_mask);
            let vkeep = _mm256_and_ps(
                _mm256_cmp_ps::<_CMP_GE_OQ>(vabs, v_thresh),
                _mm256_cmp_ps::<_CMP_LT_OQ>(vabs, v_inf),
            );
            let vf = _mm256_and_ps(acc, vkeep);
            let arr: [f32; 8] = unsafe { std::mem::transmute(vf) };
            *o = arr;
            if (k + 1) * 8 <= n {
                v_peak = _mm256_max_ps(v_peak, _mm256_and_ps(vabs, vkeep));
            } else {
                let rem = n - k * 8;
                let mut tail = [0.0f32; 8];
                for (d, &s) in tail.iter_mut().zip(arr.iter()).take(rem) {
                    *d = s.abs();
                }
                let vt_peak: __m256 = unsafe { std::mem::transmute(tail) };
                v_peak = _mm256_max_ps(v_peak, vt_peak);
            }
        }
    }

    let vq = _mm256_set1_ps(q);
    let vr = _mm256_set1_ps(r);
    let mut x_out = [0.0f32; 64];
    let (xoc, _) = x_out.as_chunks_mut::<8>();
    for ((xo, xv), s0) in xoc.iter_mut().zip(xc.iter()).zip(z0c.iter()).take(vecs) {
        let vx: __m256 = unsafe { std::mem::transmute(*xv) };
        let v0: __m256 = unsafe { std::mem::transmute(*s0) };
        let res = _mm256_fmadd_ps(vr, v0, _mm256_mul_ps(vq, vx));
        *xo = unsafe { std::mem::transmute::<__m256, [f32; 8]>(res) };
    }
    if let (Some(dst), Some(src)) = (x.get_mut(..n), x_out.get(..n)) {
        dst.copy_from_slice(src);
    }

    let p: [f32; 8] = unsafe { std::mem::transmute(v_peak) };
    p.into_iter().fold(0.0f32, f32::max)
}

/// Unnormalised fast Walsh-Hadamard transform in place (accelerated for 8, 16, 32).
#[inline]
pub fn fwht_inplace(y: &mut [f32]) {
    #[cfg(target_arch = "x86_64")]
    if detect_tier() >= 2 && matches!(y.len(), 8 | 16 | 32) {
        // SAFETY: `detect_tier() >= 2` verified avx2 + fma at runtime.
        unsafe { fwht_inplace_avx2(y) };
        return;
    }
    let mut h = 1;
    while h < y.len() {
        for pair in y.chunks_exact_mut(2 * h) {
            let (a, b) = pair.split_at_mut(h);
            for (av, bv) in a.iter_mut().zip(b.iter_mut()) {
                (*av, *bv) = (*av + *bv, *av - *bv);
            }
        }
        h *= 2;
    }
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2,fma")]
fn fwht_inplace_avx2(y: &mut [f32]) {
    use std::arch::x86_64::{
        __m256, _mm256_add_ps, _mm256_fmadd_ps, _mm256_permute_ps, _mm256_permute2f128_ps,
        _mm256_setr_ps, _mm256_sub_ps,
    };
    let v_sign1 = _mm256_setr_ps(1.0, -1.0, 1.0, -1.0, 1.0, -1.0, 1.0, -1.0);
    let v_sign2 = _mm256_setr_ps(1.0, 1.0, -1.0, -1.0, 1.0, 1.0, -1.0, -1.0);
    let v_sign3 = _mm256_setr_ps(1.0, 1.0, 1.0, 1.0, -1.0, -1.0, -1.0, -1.0);
    let fwht8 = |v: __m256| -> __m256 {
        let s1 = _mm256_permute_ps::<0xB1>(v);
        let b = _mm256_fmadd_ps(v, v_sign1, s1);
        let s2 = _mm256_permute_ps::<0x4E>(b);
        let c = _mm256_fmadd_ps(b, v_sign2, s2);
        let s3 = _mm256_permute2f128_ps::<0x01>(c, c);
        _mm256_fmadd_ps(c, v_sign3, s3)
    };
    let (chunks, _) = y.as_chunks_mut::<8>();
    for c in chunks.iter_mut() {
        // SAFETY: `[f32; 8]` and `__m256` have identical 32-byte layout.
        let v: __m256 = unsafe { std::mem::transmute(*c) };
        *c = unsafe { std::mem::transmute::<__m256, [f32; 8]>(fwht8(v)) };
    }
    if chunks.len() == 2 {
        let (a, b) = chunks.split_at_mut(1);
        if let (Some(c0), Some(c1)) = (a.first_mut(), b.first_mut()) {
            let v0: __m256 = unsafe { std::mem::transmute(*c0) };
            let v1: __m256 = unsafe { std::mem::transmute(*c1) };
            *c0 = unsafe { std::mem::transmute::<__m256, [f32; 8]>(_mm256_add_ps(v0, v1)) };
            *c1 = unsafe { std::mem::transmute::<__m256, [f32; 8]>(_mm256_sub_ps(v0, v1)) };
        }
    } else if chunks.len() == 4 {
        // Stage 4: (0,1), (2,3); Stage 5: (0,2), (1,3)
        let [c0, c1, c2, c3] = match chunks {
            [c0, c1, c2, c3] => [c0, c1, c2, c3],
            _ => return,
        };
        let v0: __m256 = unsafe { std::mem::transmute(*c0) };
        let v1: __m256 = unsafe { std::mem::transmute(*c1) };
        let v2: __m256 = unsafe { std::mem::transmute(*c2) };
        let v3: __m256 = unsafe { std::mem::transmute(*c3) };
        let (a0, a1) = (_mm256_add_ps(v0, v1), _mm256_sub_ps(v0, v1));
        let (a2, a3) = (_mm256_add_ps(v2, v3), _mm256_sub_ps(v2, v3));
        *c0 = unsafe { std::mem::transmute::<__m256, [f32; 8]>(_mm256_add_ps(a0, a2)) };
        *c1 = unsafe { std::mem::transmute::<__m256, [f32; 8]>(_mm256_add_ps(a1, a3)) };
        *c2 = unsafe { std::mem::transmute::<__m256, [f32; 8]>(_mm256_sub_ps(a0, a2)) };
        *c3 = unsafe { std::mem::transmute::<__m256, [f32; 8]>(_mm256_sub_ps(a1, a3)) };
    }
}

/// Fused 16-line low-shelf + uniform high-shelf + per-line gain + 16-point
/// unnormalised Walsh-Hadamard transform (2x `__m256` AVX2+FMA with scalar fallback).
#[allow(clippy::too_many_arguments)]
#[inline]
pub fn plate_shelves_gain_fwht16(
    y: &mut [f32; 16],
    low_b0: &[f32; 16],
    low_b1: &[f32; 16],
    low_a1: &[f32; 16],
    low_x1: &mut [f32; 16],
    low_y1: &mut [f32; 16],
    high_b0: f32,
    high_b1: f32,
    high_a1: f32,
    high_x1: &mut [f32; 16],
    high_y1: &mut [f32; 16],
    gain: &[f32; 16],
) {
    #[cfg(target_arch = "x86_64")]
    if detect_tier() >= 2 {
        // SAFETY: `detect_tier() >= 2` verified avx2 + fma at runtime.
        unsafe {
            plate_shelves_gain_fwht16_avx2(
                y, low_b0, low_b1, low_a1, low_x1, low_y1, high_b0, high_b1, high_a1, high_x1,
                high_y1, gain,
            );
        }
        return;
    }
    for i in 0..16 {
        let x = y[i];
        let ly = low_b0[i]
            .algebraic_mul(x)
            .algebraic_add(low_b1[i].algebraic_mul(low_x1[i]))
            .algebraic_sub(low_a1[i].algebraic_mul(low_y1[i]));
        low_x1[i] = x;
        low_y1[i] = ly;
        let hy = high_b0
            .algebraic_mul(ly)
            .algebraic_add(high_b1.algebraic_mul(high_x1[i]))
            .algebraic_sub(high_a1.algebraic_mul(high_y1[i]));
        high_x1[i] = ly;
        high_y1[i] = hy;
        y[i] = hy.algebraic_mul(gain[i]);
    }
    fwht_inplace(y);
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2,fma")]
#[allow(clippy::too_many_arguments)]
fn plate_shelves_gain_fwht16_avx2(
    y: &mut [f32; 16],
    low_b0: &[f32; 16],
    low_b1: &[f32; 16],
    low_a1: &[f32; 16],
    low_x1: &mut [f32; 16],
    low_y1: &mut [f32; 16],
    high_b0: f32,
    high_b1: f32,
    high_a1: f32,
    high_x1: &mut [f32; 16],
    high_y1: &mut [f32; 16],
    gain: &[f32; 16],
) {
    use std::arch::x86_64::{
        __m256, _mm256_add_ps, _mm256_fmadd_ps, _mm256_fnmadd_ps, _mm256_loadu_ps, _mm256_mul_ps,
        _mm256_permute_ps, _mm256_permute2f128_ps, _mm256_set1_ps, _mm256_setr_ps,
        _mm256_storeu_ps, _mm256_sub_ps,
    };
    let v_hb0 = _mm256_set1_ps(high_b0);
    let v_hb1 = _mm256_set1_ps(high_b1);
    let v_ha1 = _mm256_set1_ps(high_a1);
    let v_sign1 = _mm256_setr_ps(1.0, -1.0, 1.0, -1.0, 1.0, -1.0, 1.0, -1.0);
    let v_sign2 = _mm256_setr_ps(1.0, 1.0, -1.0, -1.0, 1.0, 1.0, -1.0, -1.0);
    let v_sign3 = _mm256_setr_ps(1.0, 1.0, 1.0, 1.0, -1.0, -1.0, -1.0, -1.0);
    let fwht8 = |v: __m256| -> __m256 {
        let s1 = _mm256_permute_ps::<0xB1>(v);
        let b = _mm256_fmadd_ps(v, v_sign1, s1);
        let s2 = _mm256_permute_ps::<0x4E>(b);
        let c = _mm256_fmadd_ps(b, v_sign2, s2);
        let s3 = _mm256_permute2f128_ps::<0x01>(c, c);
        _mm256_fmadd_ps(c, v_sign3, s3)
    };
    // SAFETY: All arrays have fixed length 16; offsets 0 and 8 load/store 8 floats in bounds.
    unsafe {
        let mut halves = [std::mem::zeroed::<__m256>(); 2];
        for h in 0..2 {
            let off = h * 8;
            let vx = _mm256_loadu_ps(y.as_ptr().add(off));
            let lb0 = _mm256_loadu_ps(low_b0.as_ptr().add(off));
            let lb1 = _mm256_loadu_ps(low_b1.as_ptr().add(off));
            let la1 = _mm256_loadu_ps(low_a1.as_ptr().add(off));
            let lx1 = _mm256_loadu_ps(low_x1.as_ptr().add(off));
            let ly1 = _mm256_loadu_ps(low_y1.as_ptr().add(off));
            let ly = _mm256_fnmadd_ps(la1, ly1, _mm256_fmadd_ps(lb1, lx1, _mm256_mul_ps(lb0, vx)));
            _mm256_storeu_ps(low_x1.as_mut_ptr().add(off), vx);
            _mm256_storeu_ps(low_y1.as_mut_ptr().add(off), ly);

            let hx1 = _mm256_loadu_ps(high_x1.as_ptr().add(off));
            let hy1 = _mm256_loadu_ps(high_y1.as_ptr().add(off));
            let hy = _mm256_fnmadd_ps(
                v_ha1,
                hy1,
                _mm256_fmadd_ps(v_hb1, hx1, _mm256_mul_ps(v_hb0, ly)),
            );
            _mm256_storeu_ps(high_x1.as_mut_ptr().add(off), ly);
            _mm256_storeu_ps(high_y1.as_mut_ptr().add(off), hy);

            let vg = _mm256_loadu_ps(gain.as_ptr().add(off));
            halves[h] = fwht8(_mm256_mul_ps(hy, vg));
        }
        let v0 = _mm256_add_ps(halves[0], halves[1]);
        let v1 = _mm256_sub_ps(halves[0], halves[1]);
        _mm256_storeu_ps(y.as_mut_ptr(), v0);
        _mm256_storeu_ps(y.as_mut_ptr().add(8), v1);
    }
}
