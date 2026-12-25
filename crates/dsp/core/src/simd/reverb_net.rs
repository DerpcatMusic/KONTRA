//! Runtime-dispatched portable SIMD span kernels for 31-line Network,
//! Hadamard/FWHT, and Plate reverbs (re-exported via `simd::reverb`).
//!
//! Unified [`moose_simd::vectorize`] kernels compile for SSE2, SSE4.2,
//! AVX2+FMA, and AVX-512 on `x86_64`, and NEON+FMA on `aarch64`.

#[cfg(target_arch = "x86_64")]
use super::detect_tier;
#[cfg(target_arch = "x86_64")]
use super::reverb::transpose8x8_avx2;
#[cfg(target_arch = "x86_64")]
use moose_simd::Tier;
use moose_simd::{Vectorize, vectorize};

// ---------------------------------------------------------------------------
// 3. Network Reverb & Hadamard Portable SIMD Span Kernels
// ---------------------------------------------------------------------------

#[inline(always)]
fn flush_branchless_f32(u: f32) -> f32 {
    let a = u.abs();
    if (1e-20..f32::INFINITY).contains(&a) {
        u
    } else {
        0.0
    }
}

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
    struct Work<'a> {
        d: &'a [f32; 64],
        i: &'a [i32; 64],
        x0: &'a [f32; 64],
        x1: &'a [f32; 64],
        out: &'a mut [f32; 64],
        vecs: usize,
    }
    impl Vectorize for Work<'_> {
        type Output = ();
        #[inline(always)]
        fn run(self) {
            let (dc, _) = self.d.as_chunks::<8>();
            let (ic, _) = self.i.as_chunks::<8>();
            let (x0c, _) = self.x0.as_chunks::<8>();
            let (x1c, _) = self.x1.as_chunks::<8>();
            let (oc, _) = self.out.as_chunks_mut::<8>();
            for ((((dv, iv), a), b), o) in dc
                .iter()
                .zip(ic.iter())
                .zip(x0c.iter())
                .zip(x1c.iter())
                .zip(oc.iter_mut())
                .take(self.vecs)
            {
                for k in 0..8 {
                    let frac = dv[k].algebraic_sub(iv[k] as f32);
                    o[k] = frac
                        .algebraic_mul(b[k].algebraic_sub(a[k]))
                        .algebraic_add(a[k]);
                }
            }
        }
    }
    let n = n.min(64);
    if n == 0 {
        return;
    }
    vectorize(Work {
        d,
        i,
        x0,
        x1,
        out,
        vecs: n.div_ceil(8),
    });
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
    struct Work<'a> {
        held: &'a mut [f32; 8],
        a: [f32; 8],
        b: [f32; 8],
        reads: &'a mut [[f32; 64]; 8],
        n: usize,
    }
    impl Vectorize for Work<'_> {
        type Output = ();
        #[inline(always)]
        fn run(self) {
            let mut h = *self.held;
            let (a, b) = (self.a, self.b);
            for f in 0..self.n {
                for c in 0..8 {
                    let r = self.reads[c][f];
                    let next = r
                        .algebraic_mul(a[c])
                        .algebraic_add(b[c].algebraic_mul(h[c]));
                    h[c] = next;
                    self.reads[c][f] = next;
                }
            }
            *self.held = h;
        }
    }
    vectorize(Work {
        held,
        a,
        b,
        reads,
        n,
    });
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
        *held = std::mem::transmute::<__m256, [f32; 8]>(vh);
    }
}

/// 32-point in-place Walsh-Hadamard transform across `n <= 64` frames
/// (vectorized across frames via `moose_simd::vectorize`).
#[inline]
pub fn hadamard32_span(t: &mut [[f32; 64]; 32], n: usize) {
    struct Work<'a> {
        t: &'a mut [[f32; 64]; 32],
        n: usize,
    }
    impl Vectorize for Work<'_> {
        type Output = ();
        #[inline(always)]
        fn run(self) {
            let Self { t, n } = self;
            let len = n.next_multiple_of(8).min(64);
            for h in [1usize, 2, 4, 8, 16] {
                for pair in t.chunks_exact_mut(2 * h) {
                    let (lo, hi) = pair.split_at_mut(h);
                    for (a, b) in lo.iter_mut().zip(hi.iter_mut()) {
                        let a = &mut a[..len];
                        let b = &mut b[..len];
                        for f in 0..len {
                            let x = a[f];
                            let y = b[f];
                            a[f] = x.algebraic_add(y);
                            b[f] = x.algebraic_sub(y);
                        }
                    }
                }
            }
        }
    }
    vectorize(Work { t, n });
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
    struct Work<'a> {
        sum: &'a [f32; 64],
        t_row: &'a [f32; 64],
        out: &'a mut [f32; 64],
        mean: f32,
        half: f32,
        n: usize,
    }
    impl Vectorize for Work<'_> {
        type Output = f32;
        #[inline(always)]
        fn run(self) -> f32 {
            let vecs = self.n.div_ceil(8);
            let mut v_peak = [0.0f32; 8];
            let (sc, _) = self.sum.as_chunks::<8>();
            let (tc, _) = self.t_row.as_chunks::<8>();
            let (oc, _) = self.out.as_chunks_mut::<8>();
            for (k, ((sv, tv), ov)) in sc
                .iter()
                .zip(tc.iter())
                .zip(oc.iter_mut())
                .take(vecs)
                .enumerate()
            {
                let mut res = [0.0f32; 8];
                for j in 0..8 {
                    let raw = self
                        .half
                        .algebraic_mul(tv[j])
                        .algebraic_add(self.mean.algebraic_mul(sv[j]));
                    res[j] = flush_branchless_f32(raw);
                }
                *ov = res;
                if (k + 1) * 8 <= self.n {
                    for j in 0..8 {
                        let a = res[j].abs();
                        v_peak[j] = if a > v_peak[j] { a } else { v_peak[j] };
                    }
                } else {
                    let rem = self.n - k * 8;
                    for j in 0..rem {
                        let a = res[j].abs();
                        v_peak[j] = if a > v_peak[j] { a } else { v_peak[j] };
                    }
                }
            }
            v_peak.into_iter().fold(0.0f32, f32::max)
        }
    }
    let n = n.min(64);
    if n == 0 {
        return 0.0;
    }
    vectorize(Work {
        sum,
        t_row,
        out,
        mean,
        half,
        n,
    })
}

/// Accumulates `acc[f] += gain * line[f]` for `f in 0..n` (`n <= 64`).
#[inline]
pub fn network_taps_accum(acc: &mut [f32; 64], line: &[f32; 64], gain: f32, n: usize) {
    struct Work<'a> {
        acc: &'a mut [f32; 64],
        line: &'a [f32; 64],
        gain: f32,
        vecs: usize,
    }
    impl Vectorize for Work<'_> {
        type Output = ();
        #[inline(always)]
        fn run(self) {
            let (ac, _) = self.acc.as_chunks_mut::<8>();
            let (lc, _) = self.line.as_chunks::<8>();
            for (av, lv) in ac.iter_mut().zip(lc.iter()).take(self.vecs) {
                for j in 0..8 {
                    av[j] = self.gain.algebraic_mul(lv[j]).algebraic_add(av[j]);
                }
            }
        }
    }
    let n = n.min(64);
    if n == 0 {
        return;
    }
    vectorize(Work {
        acc,
        line,
        gain,
        vecs: n.div_ceil(8),
    });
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
    struct Work<'a> {
        z0: &'a [f32; 64],
        z1: &'a [f32; 64],
        z2: &'a [f32; 64],
        x: &'a mut [f32],
        cols: &'a [[f32; 4]; 3],
        q: f32,
        r: f32,
        out_v: &'a mut [[f32; 64]; 3],
        n: usize,
    }
    impl Vectorize for Work<'_> {
        type Output = f32;
        #[inline(always)]
        fn run(self) -> f32 {
            let mut x_pad = [0.0f32; 64];
            if let (Some(dst), Some(src)) = (x_pad.get_mut(..self.n), self.x.get(..self.n)) {
                dst.copy_from_slice(src);
            }
            let vecs = self.n.div_ceil(8);
            let mut v_peak = [0.0f32; 8];
            let (z0c, _) = self.z0.as_chunks::<8>();
            let (z1c, _) = self.z1.as_chunks::<8>();
            let (z2c, _) = self.z2.as_chunks::<8>();
            let (xc, _) = x_pad.as_chunks::<8>();

            for (ov, &[a, b, c, e]) in self.out_v.iter_mut().zip(self.cols.iter()) {
                let (ovc, _) = ov.as_chunks_mut::<8>();
                for (k, (o, (((s0, s1), s2), xv))) in ovc
                    .iter_mut()
                    .zip(z0c.iter().zip(z1c.iter()).zip(z2c.iter()).zip(xc.iter()))
                    .take(vecs)
                    .enumerate()
                {
                    let mut res = [0.0f32; 8];
                    for j in 0..8 {
                        let raw = e.algebraic_mul(xv[j]).algebraic_add(
                            c.algebraic_mul(s2[j]).algebraic_add(
                                b.algebraic_mul(s1[j]).algebraic_add(a.algebraic_mul(s0[j])),
                            ),
                        );
                        res[j] = flush_branchless_f32(raw);
                    }
                    *o = res;
                    if (k + 1) * 8 <= self.n {
                        for j in 0..8 {
                            let av = res[j].abs();
                            v_peak[j] = if av > v_peak[j] { av } else { v_peak[j] };
                        }
                    } else {
                        let rem = self.n - k * 8;
                        for j in 0..rem {
                            let av = res[j].abs();
                            v_peak[j] = if av > v_peak[j] { av } else { v_peak[j] };
                        }
                    }
                }
            }

            let mut x_out = [0.0f32; 64];
            let (xoc, _) = x_out.as_chunks_mut::<8>();
            for ((xo, xv), s0) in xoc.iter_mut().zip(xc.iter()).zip(z0c.iter()).take(vecs) {
                for j in 0..8 {
                    xo[j] = self
                        .r
                        .algebraic_mul(s0[j])
                        .algebraic_add(self.q.algebraic_mul(xv[j]));
                }
            }
            if let (Some(dst), Some(src)) = (self.x.get_mut(..self.n), x_out.get(..self.n)) {
                dst.copy_from_slice(src);
            }
            v_peak.into_iter().fold(0.0f32, f32::max)
        }
    }
    let n = x.len().min(64);
    if n == 0 {
        return 0.0;
    }
    vectorize(Work {
        z0,
        z1,
        z2,
        x,
        cols,
        q,
        r,
        out_v,
        n,
    })
}

#[inline(always)]
fn fwht8_array(v: [f32; 8]) -> [f32; 8] {
    let [a0, a1, a2, a3, a4, a5, a6, a7] = v;
    let b0 = a0.algebraic_add(a1);
    let b1 = a0.algebraic_sub(a1);
    let b2 = a2.algebraic_add(a3);
    let b3 = a2.algebraic_sub(a3);
    let b4 = a4.algebraic_add(a5);
    let b5 = a4.algebraic_sub(a5);
    let b6 = a6.algebraic_add(a7);
    let b7 = a6.algebraic_sub(a7);
    let c0 = b0.algebraic_add(b2);
    let c2 = b0.algebraic_sub(b2);
    let c1 = b1.algebraic_add(b3);
    let c3 = b1.algebraic_sub(b3);
    let c4 = b4.algebraic_add(b6);
    let c6 = b4.algebraic_sub(b6);
    let c5 = b5.algebraic_add(b7);
    let c7 = b5.algebraic_sub(b7);
    [
        c0.algebraic_add(c4),
        c1.algebraic_add(c5),
        c2.algebraic_add(c6),
        c3.algebraic_add(c7),
        c0.algebraic_sub(c4),
        c1.algebraic_sub(c5),
        c2.algebraic_sub(c6),
        c3.algebraic_sub(c7),
    ]
}

#[inline(always)]
fn fwht_inplace_inner(y: &mut [f32]) {
    match y.len() {
        8 => {
            let v = fwht8_array([y[0], y[1], y[2], y[3], y[4], y[5], y[6], y[7]]);
            y.copy_from_slice(&v);
        }
        16 => {
            let lo = fwht8_array([y[0], y[1], y[2], y[3], y[4], y[5], y[6], y[7]]);
            let hi = fwht8_array([y[8], y[9], y[10], y[11], y[12], y[13], y[14], y[15]]);
            for i in 0..8 {
                y[i] = lo[i].algebraic_add(hi[i]);
                y[i + 8] = lo[i].algebraic_sub(hi[i]);
            }
        }
        32 => {
            let v0 = fwht8_array([y[0], y[1], y[2], y[3], y[4], y[5], y[6], y[7]]);
            let v1 = fwht8_array([y[8], y[9], y[10], y[11], y[12], y[13], y[14], y[15]]);
            let v2 = fwht8_array([y[16], y[17], y[18], y[19], y[20], y[21], y[22], y[23]]);
            let v3 = fwht8_array([y[24], y[25], y[26], y[27], y[28], y[29], y[30], y[31]]);
            for i in 0..8 {
                let a0 = v0[i].algebraic_add(v1[i]);
                let a1 = v0[i].algebraic_sub(v1[i]);
                let a2 = v2[i].algebraic_add(v3[i]);
                let a3 = v2[i].algebraic_sub(v3[i]);
                y[i] = a0.algebraic_add(a2);
                y[i + 8] = a1.algebraic_add(a3);
                y[i + 16] = a0.algebraic_sub(a2);
                y[i + 24] = a1.algebraic_sub(a3);
            }
        }
        len => {
            let mut h = 1usize;
            while h < len {
                for chunk in y.chunks_exact_mut(h * 2) {
                    let (a, b) = chunk.split_at_mut(h);
                    for (x, z) in a.iter_mut().zip(b.iter_mut()) {
                        let u = *x;
                        let v = *z;
                        *x = u.algebraic_add(v);
                        *z = u.algebraic_sub(v);
                    }
                }
                h <<= 1;
            }
        }
    }
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
fn fwht_inplace_avx2(y: &mut [f32]) {
    fwht_inplace_inner(y);
}

/// In-place unnormalized Walsh-Hadamard transform (power-of-two `y.len()`).
#[inline]
pub fn fwht_inplace(y: &mut [f32]) {
    #[cfg(target_arch = "x86_64")]
    if moose_simd::tier() >= Tier::Avx2 {
        // SAFETY: `tier() >= Tier::Avx2` verified avx2 at runtime.
        unsafe { fwht_inplace_avx2(y) };
        return;
    }
    struct Work<'a>(&'a mut [f32]);
    impl Vectorize for Work<'_> {
        type Output = ();
        #[inline(always)]
        fn run(self) {
            fwht_inplace_inner(self.0);
        }
    }
    vectorize(Work(y));
}

/// Fused 16-line low-shelf + uniform high-shelf + per-line gain + 16-point
/// unnormalised Walsh-Hadamard transform (AVX2+FMA on `x86_64`, unified
/// `moose_simd::vectorize` NEON+FMA on `aarch64` / SSE elsewhere).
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
    struct Work<'a> {
        y: &'a mut [f32; 16],
        low_b0: &'a [f32; 16],
        low_b1: &'a [f32; 16],
        low_a1: &'a [f32; 16],
        low_x1: &'a mut [f32; 16],
        low_y1: &'a mut [f32; 16],
        high_b0: f32,
        high_b1: f32,
        high_a1: f32,
        high_x1: &'a mut [f32; 16],
        high_y1: &'a mut [f32; 16],
        gain: &'a [f32; 16],
    }
    impl Vectorize for Work<'_> {
        type Output = ();
        #[inline(always)]
        fn run(self) {
            for i in 0..16 {
                let x = self.y[i];
                let ly = self.low_b0[i]
                    .algebraic_mul(x)
                    .algebraic_add(self.low_b1[i].algebraic_mul(self.low_x1[i]))
                    .algebraic_sub(self.low_a1[i].algebraic_mul(self.low_y1[i]));
                self.low_x1[i] = x;
                self.low_y1[i] = ly;
                let hy = self
                    .high_b0
                    .algebraic_mul(ly)
                    .algebraic_add(self.high_b1.algebraic_mul(self.high_x1[i]))
                    .algebraic_sub(self.high_a1.algebraic_mul(self.high_y1[i]));
                self.high_x1[i] = ly;
                self.high_y1[i] = hy;
                self.y[i] = hy.algebraic_mul(self.gain[i]);
            }
            fwht_inplace_inner(self.y);
        }
    }
    vectorize(Work {
        y,
        low_b0,
        low_b1,
        low_a1,
        low_x1,
        low_y1,
        high_b0,
        high_b1,
        high_a1,
        high_x1,
        high_y1,
        gain,
    });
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

#[cfg(test)]
mod tests {
    use super::*;

    fn oracle_flush_f64(u: f64) -> f64 {
        let a = u.abs();
        if a >= 1e-20 && a.is_finite() { u } else { 0.0 }
    }

    #[test]
    fn reverb_net_kernels_match_f64_oracle() {
        let mut rng = super::super::tests::Rng::new(0xAE01_7711);
        for &n in &[1usize, 7, 8, 13, 31, 64] {
            // 1. network_lerp_span
            let mut d = [0.0f32; 64];
            let mut iv = [0i32; 64];
            let mut x0 = [0.0f32; 64];
            let mut x1 = [0.0f32; 64];
            for k in 0..64 {
                let base = rng.range(1.0, 20.0);
                d[k] = base as f32;
                iv[k] = base.floor() as i32;
                x0[k] = rng.range(-1.0, 1.0) as f32;
                x1[k] = rng.range(-1.0, 1.0) as f32;
            }
            let mut out = [0.0f32; 64];
            network_lerp_span(&d, &iv, &x0, &x1, &mut out, n);
            for k in 0..n {
                let frac = f64::from(d[k]) - f64::from(iv[k]);
                let want = f64::from(x0[k]) + frac * (f64::from(x1[k]) - f64::from(x0[k]));
                let err = (f64::from(out[k]) - want).abs();
                assert!(err <= 1e-5, "lerp n={n} k={k}: err={err}");
            }

            // 2. network_damp8
            let held0: [f32; 8] = std::array::from_fn(|_| rng.range(-0.5, 0.5) as f32);
            let a: [f32; 8] = std::array::from_fn(|_| rng.range(0.1, 0.9) as f32);
            let b: [f32; 8] = std::array::from_fn(|c| 1.0 - a[c]);
            let reads0: [[f32; 64]; 8] =
                std::array::from_fn(|_| std::array::from_fn(|_| rng.range(-1.0, 1.0) as f32));
            let mut held = held0;
            let mut reads = reads0;
            network_damp8(&mut held, a, b, &mut reads, n);
            let mut ref_h = held0.map(f64::from);
            for f in 0..n {
                for c in 0..8 {
                    ref_h[c] =
                        f64::from(reads0[c][f]) * f64::from(a[c]) + f64::from(b[c]) * ref_h[c];
                    let err = (f64::from(reads[c][f]) - ref_h[c]).abs();
                    assert!(err <= 1e-5, "damp8 n={n} c={c} f={f}: err={err}");
                }
            }

            // 3. network_feedback_span (including denormal/tail guard)
            let mut sum = [0.0f32; 64];
            let mut trow = [0.0f32; 64];
            for k in 0..64 {
                sum[k] = rng.range(-1.0, 1.0) as f32;
                trow[k] = rng.range(-1.0, 1.0) as f32;
            }
            sum[0] = 1e-30;
            trow[0] = 1e-30;
            if n < 64 {
                // Sentinel past `n` must never pollute returned peak.
                sum[n] = 999.0;
                trow[n] = 999.0;
            }
            let mut fb_out = [0.0f32; 64];
            let peak = network_feedback_span(&sum, &trow, &mut fb_out, 0.25, 0.5, n);
            let mut want_peak = 0.0f64;
            for k in 0..n {
                let w = oracle_flush_f64(0.25 * f64::from(sum[k]) + 0.5 * f64::from(trow[k]));
                want_peak = want_peak.max(w.abs());
                let err = (f64::from(fb_out[k]) - w).abs();
                assert!(err <= 1e-5, "feedback n={n} k={k}: err={err}");
            }
            assert!(
                (f64::from(peak) - want_peak).abs() <= 1e-5,
                "feedback peak n={n}: got={peak} want={want_peak}"
            );

            // 4. network_taps_accum
            let acc0: [f32; 64] = std::array::from_fn(|_| rng.range(-1.0, 1.0) as f32);
            let line: [f32; 64] = std::array::from_fn(|_| rng.range(-1.0, 1.0) as f32);
            let mut acc = acc0;
            let gain = 0.37f32;
            network_taps_accum(&mut acc, &line, gain, n);
            for k in 0..n {
                let want = f64::from(acc0[k]) + f64::from(gain) * f64::from(line[k]);
                let err = (f64::from(acc[k]) - want).abs();
                assert!(err <= 1e-5, "taps_accum n={n} k={k}: err={err}");
            }

            // 5. network_unit_ahead
            let z0: [f32; 64] = std::array::from_fn(|_| rng.range(-1.0, 1.0) as f32);
            let z1: [f32; 64] = std::array::from_fn(|_| rng.range(-1.0, 1.0) as f32);
            let z2: [f32; 64] = std::array::from_fn(|_| rng.range(-1.0, 1.0) as f32);
            let x_init: Vec<f32> = (0..n).map(|_| rng.range(-1.0, 1.0) as f32).collect();
            let mut x_buf = x_init.clone();
            let cols = [
                [0.3, -0.4, 0.2, 0.5],
                [-0.2, 0.6, -0.1, 0.3],
                [0.5, 0.1, -0.5, -0.2],
            ];
            let (q, r) = (0.7f32, -0.3f32);
            let mut out_v = [[0.0f32; 64]; 3];
            let u_peak = network_unit_ahead(&z0, &z1, &z2, &mut x_buf, &cols, q, r, &mut out_v);
            let mut ref_peak = 0.0f64;
            for (ov, &[ca, cb, cc, ce]) in out_v.iter().zip(&cols) {
                for k in 0..n {
                    let w = oracle_flush_f64(
                        f64::from(ca) * f64::from(z0[k])
                            + f64::from(cb) * f64::from(z1[k])
                            + f64::from(cc) * f64::from(z2[k])
                            + f64::from(ce) * f64::from(x_init[k]),
                    );
                    ref_peak = ref_peak.max(w.abs());
                    let err = (f64::from(ov[k]) - w).abs();
                    assert!(err <= 1e-5, "unit_ahead n={n} k={k}: err={err}");
                }
            }
            for k in 0..n {
                let wx = f64::from(x_init[k]) * f64::from(q) + f64::from(z0[k]) * f64::from(r);
                let err = (f64::from(x_buf[k]) - wx).abs();
                assert!(err <= 1e-5, "unit_ahead x n={n} k={k}: err={err}");
            }
            assert!(
                (f64::from(u_peak) - ref_peak).abs() <= 1e-5,
                "unit_ahead peak n={n}: got={u_peak} want={ref_peak}"
            );
        }

        // 6. plate_shelves_gain_fwht16
        let y0: [f32; 16] = std::array::from_fn(|_| rng.range(-0.5, 0.5) as f32);
        let lb0: [f32; 16] = std::array::from_fn(|_| rng.range(0.2, 0.8) as f32);
        let lb1: [f32; 16] = std::array::from_fn(|_| rng.range(-0.3, 0.3) as f32);
        let la1: [f32; 16] = std::array::from_fn(|_| rng.range(-0.4, 0.4) as f32);
        let lx0: [f32; 16] = std::array::from_fn(|_| rng.range(-0.5, 0.5) as f32);
        let ly0: [f32; 16] = std::array::from_fn(|_| rng.range(-0.5, 0.5) as f32);
        let hx0: [f32; 16] = std::array::from_fn(|_| rng.range(-0.5, 0.5) as f32);
        let hy0: [f32; 16] = std::array::from_fn(|_| rng.range(-0.5, 0.5) as f32);
        let gain: [f32; 16] = std::array::from_fn(|_| rng.range(0.5, 0.95) as f32);
        let (hb0, hb1, ha1) = (0.65f32, -0.25f32, 0.35f32);
        let (mut y, mut lx, mut ly, mut hx, mut hy) = (y0, lx0, ly0, hx0, hy0);
        plate_shelves_gain_fwht16(
            &mut y, &lb0, &lb1, &la1, &mut lx, &mut ly, hb0, hb1, ha1, &mut hx, &mut hy, &gain,
        );
        let mut ref_y = [0.0f64; 16];
        for i in 0..16 {
            let x = f64::from(y0[i]);
            let l = f64::from(lb0[i]) * x + f64::from(lb1[i]) * f64::from(lx0[i])
                - f64::from(la1[i]) * f64::from(ly0[i]);
            let h = f64::from(hb0) * l + f64::from(hb1) * f64::from(hx0[i])
                - f64::from(ha1) * f64::from(hy0[i]);
            ref_y[i] = h * f64::from(gain[i]);
        }
        let mut step = 1usize;
        while step < 16 {
            for chunk in ref_y.chunks_exact_mut(step * 2) {
                let (lo, hi) = chunk.split_at_mut(step);
                for (u, v) in lo.iter_mut().zip(hi.iter_mut()) {
                    let (a, b) = (*u, *v);
                    *u = a + b;
                    *v = a - b;
                }
            }
            step <<= 1;
        }
        for i in 0..16 {
            let err = (f64::from(y[i]) - ref_y[i]).abs();
            assert!(err <= 1e-5, "plate_fwht16 i={i}: err={err}");
        }
    }
}
