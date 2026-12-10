//! Safe runtime-dispatched AVX2+FMA SIMD kernels (with portable fallback for
//! legacy non-AVX2 CPUs).
//!
//! This is the sole isolated SIMD dispatch leaf in the repository. Memory bounds
//! are proved via `slice::as_chunks::<8>()` (zero raw pointers, zero
//! `get_unchecked`); lane and tap indices into fixed-size arrays and chunked
//! slices are checked by indexing; `unsafe` is used strictly for
//! `is_x86_feature_detected!`-guarded `#[target_feature]` dispatch and
//! zero-cost `[f32; 8] <-> __m256` register transmutes.

#![allow(unsafe_code)]
// ponytail: indexing allowed for the kernel tree; its indices are fixed lane
// counts or chunk-bounded taps. Narrow to per-function allows (or `get`) if a
// kernel takes a caller-sized index.
#![allow(
    clippy::indexing_slicing,
    clippy::needless_range_loop,
    reason = "SIMD kernels index fixed-size lanes and chunk-bounded taps"
)]
#![allow(
    clippy::missing_transmute_annotations,
    reason = "register transmutes between [f32; N] and __m128/__m256; the binding names the target"
)]
#![allow(
    clippy::too_many_arguments,
    reason = "kernels take each coefficient and state buffer as its own slice"
)]

use std::f32::consts::TAU;
#[cfg(not(target_arch = "aarch64"))]
use std::sync::atomic::{AtomicU8, Ordering};

/// ISA tier: portable scalar kernels only.
#[cfg(not(target_arch = "aarch64"))]
const TIER_BASELINE: u8 = 1;
/// ISA tier: x86-64 AVX2 + FMA kernels (runtime-detected).
const TIER_AVX2: u8 = 2;
/// ISA tier: AArch64 NEON (AdvSIMD) kernels. NEON is architecturally mandatory
/// on AArch64, so this tier is a compile-time constant there. Every `>= 2`
/// AVX2 dispatch check is `cfg(target_arch = "x86_64")`, so it never sees it.
#[cfg(target_arch = "aarch64")]
const TIER_NEON: u8 = 3;

/// Cached runtime ISA tier: 0 = uninitialized, else one of the `TIER_*` values.
#[cfg(not(target_arch = "aarch64"))]
static ISA_TIER: AtomicU8 = AtomicU8::new(0);

#[cfg(target_arch = "aarch64")]
#[inline(always)]
const fn detect_tier() -> u8 {
    TIER_NEON
}

#[cfg(not(target_arch = "aarch64"))]
#[inline]
fn detect_tier() -> u8 {
    let cached = ISA_TIER.load(Ordering::Relaxed);
    if cached != 0 {
        return cached;
    }
    #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
    let tier = if std::arch::is_x86_feature_detected!("avx2")
        && std::arch::is_x86_feature_detected!("fma")
    {
        TIER_AVX2
    } else {
        TIER_BASELINE
    };
    #[cfg(not(any(target_arch = "x86", target_arch = "x86_64")))]
    let tier = TIER_BASELINE;
    ISA_TIER.store(tier, Ordering::Relaxed);
    tier
}

/// Returns `true` when the host CPU supports AVX2 + FMA.
#[inline(always)]
#[must_use]
pub fn has_avx2_fma() -> bool {
    detect_tier() == TIER_AVX2
}

/// Returns `true` when the kernels run their AArch64 NEON paths.
#[inline(always)]
#[must_use]
pub fn has_neon() -> bool {
    cfg!(target_arch = "aarch64")
}

/// Stereo scale-and-accumulate: `dst[i] += [src[i][0] * gl, src[i][1] * gr]`.
#[inline]
pub fn mix_scaled_stereo(dst: &mut [[f32; 2]], src: &[[f32; 2]], gl: f32, gr: f32) {
    #[cfg(target_arch = "x86_64")]
    if detect_tier() >= 2 {
        // SAFETY: `detect_tier() >= 2` verified avx2 + fma at runtime.
        unsafe { mix_scaled_stereo_avx2(dst, src, gl, gr) };
        return;
    }
    #[cfg(target_arch = "aarch64")]
    if detect_tier() == TIER_NEON {
        neon::mix_scaled_stereo(dst, src, gl, gr);
        return;
    }
    mix_scaled_stereo_scalar(dst, src, gl, gr);
}

#[inline(always)]
fn mix_scaled_stereo_scalar(dst: &mut [[f32; 2]], src: &[[f32; 2]], gl: f32, gr: f32) {
    let n = dst.len().min(src.len());
    let (Some(d_all), Some(s_all)) = (dst.get_mut(..n), src.get(..n)) else {
        return;
    };
    if gl == gr {
        for (d, &s) in d_all
            .as_flattened_mut()
            .iter_mut()
            .zip(s_all.as_flattened())
        {
            *d += s * gl;
        }
    } else {
        for (d, &[l, r]) in d_all.iter_mut().zip(s_all.iter()) {
            d[0] += l * gl;
            d[1] += r * gr;
        }
    }
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2,fma")]
fn mix_scaled_stereo_avx2(dst: &mut [[f32; 2]], src: &[[f32; 2]], gl: f32, gr: f32) {
    use std::arch::x86_64::{__m256, _mm256_fmadd_ps, _mm256_setr_ps};
    let n = dst.len().min(src.len());
    let (Some(d_all), Some(s_all)) = (dst.get_mut(..n), src.get(..n)) else {
        return;
    };
    let vg = _mm256_setr_ps(gl, gr, gl, gr, gl, gr, gl, gr);
    let (d_chunks, d_rem) = d_all.as_flattened_mut().as_chunks_mut::<8>();
    let (s_chunks, s_rem) = s_all.as_flattened().as_chunks::<8>();
    for (dc, sc) in d_chunks.iter_mut().zip(s_chunks.iter()) {
        // SAFETY: `[f32; 8]` and `__m256` have identical 32-byte layout.
        let vd: __m256 = unsafe { std::mem::transmute(*dc) };
        let vs: __m256 = unsafe { std::mem::transmute(*sc) };
        let out = _mm256_fmadd_ps(vs, vg, vd);
        *dc = unsafe { std::mem::transmute::<__m256, [f32; 8]>(out) };
    }
    let (d_pairs, _) = d_rem.as_chunks_mut::<2>();
    let (s_pairs, _) = s_rem.as_chunks::<2>();
    // The tail fuses like the vector body (`fma`), so a sample's result does
    // not depend on whether it landed in a chunk or the tail.
    for (d, &[l, r]) in d_pairs.iter_mut().zip(s_pairs.iter()) {
        d[0] = l.mul_add(gl, d[0]);
        d[1] = r.mul_add(gr, d[1]);
    }
}

/// Constant-step 4-point Hermite stereo resampler over a pre-validated active window.
#[inline]
pub fn hermite_const_stereo(
    active: &[[f32; 2]],
    raw: &mut [[f32; 2]],
    base_adj: f64,
    first_step: f64,
) -> usize {
    #[cfg(target_arch = "x86_64")]
    if detect_tier() >= 2 {
        // SAFETY: `detect_tier() >= 2` verified avx2 + fma at runtime.
        return unsafe { hermite_const_stereo_avx2(active, raw, base_adj, first_step) };
    }
    #[cfg(target_arch = "aarch64")]
    if detect_tier() == TIER_NEON {
        return neon::hermite_const_stereo(active, raw, base_adj, first_step);
    }
    hermite_const_stereo_inner(active, raw, base_adj, first_step)
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2,fma")]
fn hermite_const_stereo_avx2(
    active: &[[f32; 2]],
    raw: &mut [[f32; 2]],
    base_adj: f64,
    first_step: f64,
) -> usize {
    use std::arch::x86_64::{
        __m256, _mm_unpackhi_ps, _mm_unpacklo_ps, _mm256_add_pd, _mm256_cvtepi32_pd,
        _mm256_cvtpd_ps, _mm256_cvttpd_epi32, _mm256_fmadd_pd, _mm256_fmadd_ps, _mm256_fmsub_ps,
        _mm256_mul_ps, _mm256_set_m128, _mm256_set1_pd, _mm256_set1_ps, _mm256_setr_pd,
        _mm256_sub_pd, _mm256_sub_ps,
    };
    let v_base = _mm256_set1_pd(base_adj);
    let v_step = _mm256_set1_pd(first_step);
    let v_lanes = _mm256_setr_pd(0.0, 1.0, 2.0, 3.0);
    let v_half = _mm256_set1_ps(0.5);
    let v_nhalf = _mm256_set1_ps(-0.5);
    let v_1p5 = _mm256_set1_ps(1.5);
    let v_n1p5 = _mm256_set1_ps(-1.5);
    let v_2p0 = _mm256_set1_ps(2.0);
    let v_n2p5 = _mm256_set1_ps(-2.5);
    let v_one = _mm256_set1_ps(1.0);

    let (chunks, rem) = raw.as_chunks_mut::<4>();
    let mut done = 0usize;
    for chunk in chunks {
        let idx_d = _mm256_add_pd(_mm256_set1_pd(done as f64), v_lanes);
        let vx = _mm256_fmadd_pd(v_step, idx_d, v_base);
        let bi_vec = _mm256_cvttpd_epi32(vx);
        let bi_arr: [i32; 4] = unsafe { std::mem::transmute(bi_vec) };
        let (
            Some(&[a0, a1, a2, a3]),
            Some(&[b0, b1, b2, b3]),
            Some(&[c0, c1, c2, c3]),
            Some(&[d0, d1, d2, d3]),
        ) = (
            active.get(bi_arr[0] as usize..bi_arr[0] as usize + 4),
            active.get(bi_arr[1] as usize..bi_arr[1] as usize + 4),
            active.get(bi_arr[2] as usize..bi_arr[2] as usize + 4),
            active.get(bi_arr[3] as usize..bi_arr[3] as usize + 4),
        )
        else {
            return done
                + hermite_const_stereo_inner(
                    active,
                    raw.get_mut(done..).unwrap_or_default(),
                    base_adj + first_step * done as f64,
                    first_step,
                );
        };
        let t4 = _mm256_cvtpd_ps(_mm256_sub_pd(vx, _mm256_cvtepi32_pd(bi_vec)));
        let vt = _mm256_set_m128(_mm_unpackhi_ps(t4, t4), _mm_unpacklo_ps(t4, t4));
        let t2 = _mm256_mul_ps(vt, vt);
        let t3 = _mm256_mul_ps(t2, vt);
        let half_t = _mm256_mul_ps(v_half, vt);
        let w0 = _mm256_fmadd_ps(v_nhalf, t3, _mm256_sub_ps(t2, half_t));
        let w1 = _mm256_fmadd_ps(v_1p5, t3, _mm256_fmadd_ps(v_n2p5, t2, v_one));
        let w2 = _mm256_fmadd_ps(v_n1p5, t3, _mm256_fmadd_ps(v_2p0, t2, half_t));
        let w3 = _mm256_fmsub_ps(v_half, t3, _mm256_mul_ps(v_half, t2));

        let vy0: __m256 = unsafe { std::mem::transmute([a0, b0, c0, d0]) };
        let vy1: __m256 = unsafe { std::mem::transmute([a1, b1, c1, d1]) };
        let vy2: __m256 = unsafe { std::mem::transmute([a2, b2, c2, d2]) };
        let vy3: __m256 = unsafe { std::mem::transmute([a3, b3, c3, d3]) };

        let out = _mm256_fmadd_ps(
            vy0,
            w0,
            _mm256_fmadd_ps(vy1, w1, _mm256_fmadd_ps(vy2, w2, _mm256_mul_ps(vy3, w3))),
        );
        *chunk = unsafe { std::mem::transmute::<__m256, [[f32; 2]; 4]>(out) };
        done += 4;
    }
    done + hermite_const_stereo_inner(active, rem, base_adj + first_step * done as f64, first_step)
}

#[inline(always)]
fn hermite_const_stereo_inner(
    active: &[[f32; 2]],
    raw: &mut [[f32; 2]],
    base_adj: f64,
    first_step: f64,
) -> usize {
    for (i, frame) in raw.iter_mut().enumerate() {
        let x = base_adj + first_step * f64::from(i as i32);
        let bi_i = x as i32;
        let bi = bi_i as usize;
        let t = (x - f64::from(bi_i)) as f32;
        let Some(&[y0, y1, y2, y3]) = active.get(bi..bi + 4) else {
            return i;
        };
        let t2 = t.algebraic_mul(t);
        let t3 = t2.algebraic_mul(t);
        let w0 = (-0.5f32)
            .algebraic_mul(t3)
            .algebraic_add(t2)
            .algebraic_sub(0.5f32.algebraic_mul(t));
        let w1 = 1.5f32
            .algebraic_mul(t3)
            .algebraic_sub(2.5f32.algebraic_mul(t2))
            .algebraic_add(1.0);
        let w2 = (-1.5f32)
            .algebraic_mul(t3)
            .algebraic_add(2.0f32.algebraic_mul(t2))
            .algebraic_add(0.5f32.algebraic_mul(t));
        let w3 = 0.5f32
            .algebraic_mul(t3)
            .algebraic_sub(0.5f32.algebraic_mul(t2));
        *frame = [
            y0[0]
                .algebraic_mul(w0)
                .algebraic_add(y1[0].algebraic_mul(w1))
                .algebraic_add(y2[0].algebraic_mul(w2))
                .algebraic_add(y3[0].algebraic_mul(w3)),
            y0[1]
                .algebraic_mul(w0)
                .algebraic_add(y1[1].algebraic_mul(w1))
                .algebraic_add(y2[1].algebraic_mul(w2))
                .algebraic_add(y3[1].algebraic_mul(w3)),
        ];
    }
    raw.len()
}

/// Constant-step banked windowed-sinc stereo resampler using stereo-duplicated
/// 8-float-padded rows (`rows: &[[f32; 8]]`, `chunks_per_row` chunks per phase).
#[inline]
#[allow(clippy::too_many_arguments)]
pub fn sinc_const_stereo(
    window: &[[f32; 2]],
    raw: &mut [[f32; 2]],
    rows: &[[f32; 8]],
    bank_phases: usize,
    chunks_per_row: usize,
    half: usize,
    padded_frames: usize,
    base_rel: f64,
    first_step: f64,
) -> usize {
    #[cfg(target_arch = "x86_64")]
    if detect_tier() >= 2 {
        // SAFETY: `detect_tier() >= 2` verified avx2 + fma at runtime.
        return unsafe {
            sinc_const_stereo_avx2(
                window,
                raw,
                rows,
                bank_phases,
                chunks_per_row,
                half,
                padded_frames,
                base_rel,
                first_step,
            )
        };
    }
    #[cfg(target_arch = "aarch64")]
    if detect_tier() == TIER_NEON {
        return sinc_const_drive(
            window,
            raw,
            rows,
            bank_phases,
            chunks_per_row,
            half,
            padded_frames,
            base_rel,
            first_step,
            neon::sinc_dot_reduce,
        );
    }
    sinc_const_stereo_scalar(
        window,
        raw,
        rows,
        bank_phases,
        chunks_per_row,
        half,
        padded_frames,
        base_rel,
        first_step,
    )
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2,fma")]
#[inline]
fn sinc_dot_reduce_avx2<const CHUNKS: usize>(
    tc: &[[f32; 8]],
    u0: &[[f32; 8]],
    u1: &[[f32; 8]],
    a32: f32,
) -> [f32; 2] {
    use std::arch::x86_64::{
        __m256, _mm_add_ps, _mm_fmadd_ps, _mm_movehl_ps, _mm_mul_ps, _mm_set1_ps,
        _mm256_castps256_ps128, _mm256_extractf128_ps, _mm256_fmadd_ps, _mm256_mul_ps,
        _mm256_setzero_ps,
    };
    let (acc0, acc1) = if CHUNKS == 4
        && let (&[x0, x1, x2, x3], &[u00, u01, u02, u03], &[v00, v01, v02, v03]) = (tc, u0, u1)
    {
        let (vx0, vu0, vv0): (__m256, __m256, __m256) = unsafe {
            (
                std::mem::transmute(x0),
                std::mem::transmute(u00),
                std::mem::transmute(v00),
            )
        };
        let (vx1, vu1, vv1): (__m256, __m256, __m256) = unsafe {
            (
                std::mem::transmute(x1),
                std::mem::transmute(u01),
                std::mem::transmute(v01),
            )
        };
        let (vx2, vu2, vv2): (__m256, __m256, __m256) = unsafe {
            (
                std::mem::transmute(x2),
                std::mem::transmute(u02),
                std::mem::transmute(v02),
            )
        };
        let (vx3, vu3, vv3): (__m256, __m256, __m256) = unsafe {
            (
                std::mem::transmute(x3),
                std::mem::transmute(u03),
                std::mem::transmute(v03),
            )
        };
        let a0 = _mm256_fmadd_ps(
            vx3,
            vu3,
            _mm256_fmadd_ps(vx2, vu2, _mm256_fmadd_ps(vx1, vu1, _mm256_mul_ps(vx0, vu0))),
        );
        let a1 = _mm256_fmadd_ps(
            vx3,
            vv3,
            _mm256_fmadd_ps(vx2, vv2, _mm256_fmadd_ps(vx1, vv1, _mm256_mul_ps(vx0, vv0))),
        );
        (a0, a1)
    } else if CHUNKS == 3
        && let (&[x0, x1, x2], &[u00, u01, u02], &[v00, v01, v02]) = (tc, u0, u1)
    {
        let (vx0, vu0, vv0): (__m256, __m256, __m256) = unsafe {
            (
                std::mem::transmute(x0),
                std::mem::transmute(u00),
                std::mem::transmute(v00),
            )
        };
        let (vx1, vu1, vv1): (__m256, __m256, __m256) = unsafe {
            (
                std::mem::transmute(x1),
                std::mem::transmute(u01),
                std::mem::transmute(v01),
            )
        };
        let (vx2, vu2, vv2): (__m256, __m256, __m256) = unsafe {
            (
                std::mem::transmute(x2),
                std::mem::transmute(u02),
                std::mem::transmute(v02),
            )
        };
        let a0 = _mm256_fmadd_ps(vx2, vu2, _mm256_fmadd_ps(vx1, vu1, _mm256_mul_ps(vx0, vu0)));
        let a1 = _mm256_fmadd_ps(vx2, vv2, _mm256_fmadd_ps(vx1, vv1, _mm256_mul_ps(vx0, vv0)));
        (a0, a1)
    } else {
        let mut a0 = _mm256_setzero_ps();
        let mut a1 = _mm256_setzero_ps();
        for ((x, u), v) in tc.iter().zip(u0).zip(u1) {
            let vx: __m256 = unsafe { std::mem::transmute(*x) };
            let vu: __m256 = unsafe { std::mem::transmute(*u) };
            let vv: __m256 = unsafe { std::mem::transmute(*v) };
            a0 = _mm256_fmadd_ps(vx, vu, a0);
            a1 = _mm256_fmadd_ps(vx, vv, a1);
        }
        (a0, a1)
    };
    let s0 = _mm_add_ps(
        _mm256_castps256_ps128(acc0),
        _mm256_extractf128_ps::<1>(acc0),
    );
    let s1 = _mm_add_ps(
        _mm256_castps256_ps128(acc1),
        _mm256_extractf128_ps::<1>(acc1),
    );
    let lr0 = _mm_add_ps(s0, _mm_movehl_ps(s0, s0));
    let lr1 = _mm_add_ps(s1, _mm_movehl_ps(s1, s1));
    let out = _mm_fmadd_ps(
        lr1,
        _mm_set1_ps(a32),
        _mm_mul_ps(lr0, _mm_set1_ps(1.0 - a32)),
    );
    let arr: [f32; 4] = unsafe { std::mem::transmute(out) };
    [arr[0], arr[1]]
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2,fma")]
#[allow(clippy::too_many_arguments)]
fn sinc_const_loop_avx2<const CHUNKS: usize>(
    window: &[[f32; 2]],
    raw: &mut [[f32; 2]],
    rows: &[[f32; 8]],
    bank_phases: usize,
    chunks_per_row: usize,
    half: usize,
    padded_frames: usize,
    base_rel: f64,
    first_step: f64,
) -> usize {
    let phases_f = bank_phases as f64;
    let max_p = (bank_phases - 1) as i32;
    let row_chunks = if CHUNKS > 0 { CHUNKS } else { chunks_per_row };
    for (i, frame) in raw.iter_mut().enumerate() {
        let pos = base_rel + first_step * f64::from(i as i32);
        let center_i = (pos + 0.5) as i32;
        let frac = pos - f64::from(center_i);
        let Some(from) = (center_i as usize).checked_sub(half) else {
            return i;
        };
        let Some(taps) = window.get(from..from + padded_frames) else {
            return i;
        };
        let t = ((frac + 0.5) * phases_f).clamp(0.0, phases_f);
        let p_i = (t as i32).min(max_p);
        let a32 = (t - f64::from(p_i)) as f32;
        let base_idx = (p_i as usize) * row_chunks;
        let Some(pair) = rows.get(base_idx..base_idx + 2 * row_chunks) else {
            return i;
        };
        let (u0, u1) = pair.split_at(row_chunks);
        let (tc, _) = taps.as_flattened().as_chunks::<8>();
        *frame = sinc_dot_reduce_avx2::<CHUNKS>(tc, u0, u1, a32);
    }
    raw.len()
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2,fma")]
#[allow(clippy::too_many_arguments)]
fn sinc_const_stereo_avx2(
    window: &[[f32; 2]],
    raw: &mut [[f32; 2]],
    rows: &[[f32; 8]],
    bank_phases: usize,
    chunks_per_row: usize,
    half: usize,
    padded_frames: usize,
    base_rel: f64,
    first_step: f64,
) -> usize {
    match chunks_per_row {
        4 => sinc_const_loop_avx2::<4>(
            window,
            raw,
            rows,
            bank_phases,
            4,
            half,
            padded_frames,
            base_rel,
            first_step,
        ),
        3 => sinc_const_loop_avx2::<3>(
            window,
            raw,
            rows,
            bank_phases,
            3,
            half,
            padded_frames,
            base_rel,
            first_step,
        ),
        _ => sinc_const_loop_avx2::<0>(
            window,
            raw,
            rows,
            bank_phases,
            chunks_per_row,
            half,
            padded_frames,
            base_rel,
            first_step,
        ),
    }
}

/// Ramped-step banked windowed-sinc stereo resampler for a contiguous sub-run
/// that stays within a single `SincBank`, using closed-form `f64` travel.
#[inline]
#[allow(clippy::too_many_arguments)]
pub fn sinc_ramped_bank_stereo(
    window: &[[f32; 2]],
    raw: &mut [[f32; 2]],
    rows: &[[f32; 8]],
    bank_phases: usize,
    chunks_per_row: usize,
    half: usize,
    padded_frames: usize,
    base_minus_lo: f64,
    first_step: f64,
    per_frame: f64,
    ramp_frames: u64,
    start_k: u64,
) -> usize {
    #[cfg(target_arch = "x86_64")]
    if detect_tier() >= 2 {
        // SAFETY: `detect_tier() >= 2` verified avx2 + fma at runtime.
        return unsafe {
            sinc_ramped_bank_stereo_avx2(
                window,
                raw,
                rows,
                bank_phases,
                chunks_per_row,
                half,
                padded_frames,
                base_minus_lo,
                first_step,
                per_frame,
                ramp_frames,
                start_k,
            )
        };
    }
    #[cfg(target_arch = "aarch64")]
    if detect_tier() == TIER_NEON {
        return sinc_ramped_drive(
            window,
            raw,
            rows,
            bank_phases,
            chunks_per_row,
            half,
            padded_frames,
            base_minus_lo,
            first_step,
            per_frame,
            ramp_frames,
            start_k,
            neon::sinc_dot_reduce,
        );
    }
    sinc_ramped_bank_stereo_scalar(
        window,
        raw,
        rows,
        bank_phases,
        chunks_per_row,
        half,
        padded_frames,
        base_minus_lo,
        first_step,
        per_frame,
        ramp_frames,
        start_k,
    )
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2,fma")]
#[allow(clippy::too_many_arguments)]
fn sinc_ramped_loop_avx2<const CHUNKS: usize>(
    window: &[[f32; 2]],
    raw: &mut [[f32; 2]],
    rows: &[[f32; 8]],
    bank_phases: usize,
    chunks_per_row: usize,
    half: usize,
    padded_frames: usize,
    base_minus_lo: f64,
    first_step: f64,
    per_frame: f64,
    ramp_frames: u64,
    start_k: u64,
) -> usize {
    let phases_f = bank_phases as f64;
    let max_p = (bank_phases - 1) as i32;
    let row_chunks = if CHUNKS > 0 { CHUNKS } else { chunks_per_row };
    let rf_f = ramp_frames as f64;
    for (i, frame) in raw.iter_mut().enumerate() {
        let k = start_k + i as u64;
        let r = k.min(ramp_frames) as f64;
        let held = k.saturating_sub(ramp_frames) as f64;
        let pos =
            base_minus_lo + first_step * k as f64 + per_frame * (r * (r - 1.0) * 0.5 + held * rf_f);
        let center_i = (pos + 0.5) as i32;
        let frac = pos - f64::from(center_i);
        let Some(from) = (center_i as usize).checked_sub(half) else {
            return i;
        };
        let Some(taps) = window.get(from..from + padded_frames) else {
            return i;
        };
        let t = ((frac + 0.5) * phases_f).clamp(0.0, phases_f);
        let p_i = (t as i32).min(max_p);
        let a32 = (t - f64::from(p_i)) as f32;
        let base_idx = (p_i as usize) * row_chunks;
        let Some(pair) = rows.get(base_idx..base_idx + 2 * row_chunks) else {
            return i;
        };
        let (u0, u1) = pair.split_at(row_chunks);
        let (tc, _) = taps.as_flattened().as_chunks::<8>();
        *frame = sinc_dot_reduce_avx2::<CHUNKS>(tc, u0, u1, a32);
    }
    raw.len()
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2,fma")]
#[allow(clippy::too_many_arguments)]
fn sinc_ramped_bank_stereo_avx2(
    window: &[[f32; 2]],
    raw: &mut [[f32; 2]],
    rows: &[[f32; 8]],
    bank_phases: usize,
    chunks_per_row: usize,
    half: usize,
    padded_frames: usize,
    base_minus_lo: f64,
    first_step: f64,
    per_frame: f64,
    ramp_frames: u64,
    start_k: u64,
) -> usize {
    match chunks_per_row {
        4 => sinc_ramped_loop_avx2::<4>(
            window,
            raw,
            rows,
            bank_phases,
            4,
            half,
            padded_frames,
            base_minus_lo,
            first_step,
            per_frame,
            ramp_frames,
            start_k,
        ),
        3 => sinc_ramped_loop_avx2::<3>(
            window,
            raw,
            rows,
            bank_phases,
            3,
            half,
            padded_frames,
            base_minus_lo,
            first_step,
            per_frame,
            ramp_frames,
            start_k,
        ),
        _ => sinc_ramped_loop_avx2::<0>(
            window,
            raw,
            rows,
            bank_phases,
            chunks_per_row,
            half,
            padded_frames,
            base_minus_lo,
            first_step,
            per_frame,
            ramp_frames,
            start_k,
        ),
    }
}

#[allow(clippy::too_many_arguments)]
fn sinc_ramped_bank_stereo_scalar(
    window: &[[f32; 2]],
    raw: &mut [[f32; 2]],
    rows: &[[f32; 8]],
    bank_phases: usize,
    chunks_per_row: usize,
    half: usize,
    padded_frames: usize,
    base_minus_lo: f64,
    first_step: f64,
    per_frame: f64,
    ramp_frames: u64,
    start_k: u64,
) -> usize {
    sinc_ramped_drive(
        window,
        raw,
        rows,
        bank_phases,
        chunks_per_row,
        half,
        padded_frames,
        base_minus_lo,
        first_step,
        per_frame,
        ramp_frames,
        start_k,
        sinc_dot_reduce_scalar,
    )
}

/// Hann-windowed linear-interpolated stereo grain accumulate over a non-wrapping
/// window segment, returning updated `(cos_p, sin_p)`.
#[inline]
#[allow(clippy::too_many_arguments)]
pub fn granular_mix_add(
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
    #[cfg(target_arch = "x86_64")]
    if detect_tier() >= 2 {
        // SAFETY: `detect_tier() >= 2` verified avx2 + fma at runtime.
        return unsafe {
            granular_mix_add_avx2(
                win, out, rel_start, grain_step, cos_p, sin_p, cos_d, sin_d, gain_l, gain_r,
            )
        };
    }
    #[cfg(target_arch = "aarch64")]
    if detect_tier() == TIER_NEON {
        return neon::granular_mix_add(
            win, out, rel_start, grain_step, cos_p, sin_p, cos_d, sin_d, gain_l, gain_r,
        );
    }
    granular_mix_add_scalar(
        win, out, rel_start, grain_step, cos_p, sin_p, cos_d, sin_d, gain_l, gain_r,
    )
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2,fma")]
#[allow(clippy::too_many_arguments)]
fn granular_mix_add_avx2(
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
    use std::arch::x86_64::{
        __m256, _mm_unpackhi_ps, _mm_unpacklo_ps, _mm256_add_pd, _mm256_cvtepi32_pd,
        _mm256_cvtpd_ps, _mm256_cvttpd_epi32, _mm256_fmadd_pd, _mm256_fmadd_ps, _mm256_mul_ps,
        _mm256_set_m128, _mm256_set1_pd, _mm256_setr_pd, _mm256_setr_ps, _mm256_sub_pd,
        _mm256_sub_ps,
    };
    let last_idx = win.len().saturating_sub(1);
    let v_base = _mm256_set1_pd(rel_start);
    let v_step = _mm256_set1_pd(grain_step);
    let v_lanes = _mm256_setr_pd(0.0, 1.0, 2.0, 3.0);
    let v_gain = _mm256_setr_ps(
        gain_l, gain_r, gain_l, gain_r, gain_l, gain_r, gain_l, gain_r,
    );
    let (chunks, rem) = out.as_chunks_mut::<4>();
    let mut done = 0usize;
    for chunk in chunks {
        let idx_d = _mm256_add_pd(_mm256_set1_pd(done as f64), v_lanes);
        let vx = _mm256_fmadd_pd(v_step, idx_d, v_base);
        let i_vec = _mm256_cvttpd_epi32(vx);
        let i_arr: [i32; 4] = unsafe { std::mem::transmute(i_vec) };
        let f4 = _mm256_cvtpd_ps(_mm256_sub_pd(vx, _mm256_cvtepi32_pd(i_vec)));
        let vfrac = _mm256_set_m128(_mm_unpackhi_ps(f4, f4), _mm_unpacklo_ps(f4, f4));

        let read_pair = |idx: i32| -> ([f32; 2], [f32; 2]) {
            let i0 = (idx.max(0) as usize).min(last_idx);
            let i1 = (i0 + 1).min(last_idx);
            let s0 = win.get(i0).copied().unwrap_or([0.0; 2]);
            let s1 = win.get(i1).copied().unwrap_or(s0);
            (s0, s1)
        };
        let (a0, a1) = read_pair(i_arr[0]);
        let (b0, b1) = read_pair(i_arr[1]);
        let (c0, c1) = read_pair(i_arr[2]);
        let (d0, d1) = read_pair(i_arr[3]);

        let h0 = 1.0 - cos_p as f32;
        (cos_p, sin_p) = (cos_p * cos_d - sin_p * sin_d, sin_p * cos_d + cos_p * sin_d);
        let h1 = 1.0 - cos_p as f32;
        (cos_p, sin_p) = (cos_p * cos_d - sin_p * sin_d, sin_p * cos_d + cos_p * sin_d);
        let h2 = 1.0 - cos_p as f32;
        (cos_p, sin_p) = (cos_p * cos_d - sin_p * sin_d, sin_p * cos_d + cos_p * sin_d);
        let h3 = 1.0 - cos_p as f32;
        (cos_p, sin_p) = (cos_p * cos_d - sin_p * sin_d, sin_p * cos_d + cos_p * sin_d);

        let vs0: __m256 = unsafe { std::mem::transmute([a0, b0, c0, d0]) };
        let vs1: __m256 = unsafe { std::mem::transmute([a1, b1, c1, d1]) };
        let vs = _mm256_fmadd_ps(_mm256_sub_ps(vs1, vs0), vfrac, vs0);
        let vh = _mm256_setr_ps(h0, h0, h1, h1, h2, h2, h3, h3);
        let vw = _mm256_mul_ps(vh, v_gain);
        let vdst: __m256 = unsafe { std::mem::transmute(*chunk) };
        let vout = _mm256_fmadd_ps(vs, vw, vdst);
        *chunk = unsafe { std::mem::transmute::<__m256, [[f32; 2]; 4]>(vout) };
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

#[inline(always)]
#[allow(clippy::too_many_arguments)]
fn granular_mix_add_scalar(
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
    for (i, dst) in out.iter_mut().enumerate() {
        let rel = rel_start + grain_step * i as f64;
        let idx0 = (rel.floor() as usize).min(last_idx);
        let idx1 = (idx0 + 1).min(last_idx);
        let frac = (rel - rel.floor()).clamp(0.0, 1.0) as f32;
        let s0 = win.get(idx0).copied().unwrap_or([0.0; 2]);
        let s1 = win.get(idx1).copied().unwrap_or(s0);
        let sl = s0[0].algebraic_add((s1[0] - s0[0]).algebraic_mul(frac));
        let sr = s0[1].algebraic_add((s1[1] - s0[1]).algebraic_mul(frac));
        let hann = 1.0 - cos_p as f32;
        dst[0] = dst[0].algebraic_add(sl.algebraic_mul(hann.algebraic_mul(gain_l)));
        dst[1] = dst[1].algebraic_add(sr.algebraic_mul(hann.algebraic_mul(gain_r)));
        (cos_p, sin_p) = (cos_p * cos_d - sin_p * sin_d, sin_p * cos_d + cos_p * sin_d);
    }
    (cos_p, sin_p)
}

#[inline(always)]
#[allow(clippy::too_many_arguments)]
fn sinc_const_stereo_scalar(
    window: &[[f32; 2]],
    raw: &mut [[f32; 2]],
    rows: &[[f32; 8]],
    bank_phases: usize,
    chunks_per_row: usize,
    half: usize,
    padded_frames: usize,
    base_rel: f64,
    first_step: f64,
) -> usize {
    sinc_const_drive(
        window,
        raw,
        rows,
        bank_phases,
        chunks_per_row,
        half,
        padded_frames,
        base_rel,
        first_step,
        sinc_dot_reduce_scalar,
    )
}

/// 8-wide hardware AVX2+FMA constant-step sine oscillator (`phase in [0, 1)`).
#[inline]
pub fn osc_sine_const(phase: f64, dt: f64, out: &mut [[f32; 2]]) -> f64 {
    #[cfg(target_arch = "x86_64")]
    if detect_tier() >= 2 {
        // SAFETY: `detect_tier() >= 2` verified avx2 + fma at runtime.
        return unsafe { osc_sine_const_avx2(phase, dt, out) };
    }
    #[cfg(target_arch = "aarch64")]
    if detect_tier() == TIER_NEON {
        return neon::osc_sine_const(phase, dt, out);
    }
    osc_sine_const_scalar(phase, dt, out)
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2,fma")]
fn osc_sine_const_avx2(mut phase: f64, dt: f64, out: &mut [[f32; 2]]) -> f64 {
    use std::arch::x86_64::{
        _CMP_GE_OQ, _CMP_GT_OQ, _CMP_LT_OQ, _mm256_blendv_ps, _mm256_cmp_ps, _mm256_floor_ps,
        _mm256_fmadd_ps, _mm256_mul_ps, _mm256_set1_ps, _mm256_setr_ps, _mm256_sub_ps,
    };
    let dt32 = dt as f32;
    let v_offsets = _mm256_setr_ps(
        0.0,
        dt32,
        dt32 * 2.0,
        dt32 * 3.0,
        dt32 * 4.0,
        dt32 * 5.0,
        dt32 * 6.0,
        dt32 * 7.0,
    );
    let v_half = _mm256_set1_ps(0.5);
    let v_nhalf = _mm256_set1_ps(-0.5);
    let v_qtr = _mm256_set1_ps(0.25);
    let v_nqtr = _mm256_set1_ps(-0.25);
    let v_one = _mm256_set1_ps(1.0);
    let v_tau = _mm256_set1_ps(TAU);
    let c3 = _mm256_set1_ps(-1.0 / 6.0);
    let c5 = _mm256_set1_ps(1.0 / 120.0);
    let c7 = _mm256_set1_ps(-1.0 / 5_040.0);
    let c9 = _mm256_set1_ps(1.0 / 362_880.0);
    let c11 = _mm256_set1_ps(-1.0 / 39_916_800.0);
    let step8 = dt * 8.0;

    let (chunks, rem) = out.as_chunks_mut::<8>();
    for chunk in chunks {
        let p = _mm256_fmadd_ps(_mm256_set1_ps(1.0), _mm256_set1_ps(phase as f32), v_offsets);
        let t = _mm256_sub_ps(p, _mm256_floor_ps(p));
        let ge_half = _mm256_cmp_ps::<_CMP_GE_OQ>(t, v_half);
        let u0 = _mm256_blendv_ps(t, _mm256_sub_ps(t, v_one), ge_half);
        let gt_q = _mm256_cmp_ps::<_CMP_GT_OQ>(u0, v_qtr);
        let lt_nq = _mm256_cmp_ps::<_CMP_LT_OQ>(u0, v_nqtr);
        let u1 = _mm256_blendv_ps(u0, _mm256_sub_ps(v_half, u0), gt_q);
        let u = _mm256_blendv_ps(u1, _mm256_sub_ps(v_nhalf, u0), lt_nq);

        let x = _mm256_mul_ps(u, v_tau);
        let x2 = _mm256_mul_ps(x, x);
        let x4 = _mm256_mul_ps(x2, x2);
        let lo = _mm256_fmadd_ps(c3, x2, v_one);
        let mid = _mm256_fmadd_ps(c7, x2, c5);
        let hi = _mm256_fmadd_ps(c11, x2, c9);
        let poly = _mm256_fmadd_ps(x4, _mm256_fmadd_ps(x4, hi, mid), lo);
        let vals: [f32; 8] = unsafe { std::mem::transmute(_mm256_mul_ps(x, poly)) };
        for (frame, &v) in chunk.iter_mut().zip(vals.iter()) {
            *frame = [v, v];
        }
        phase += step8;
        phase -= phase.floor();
    }
    osc_sine_const_scalar(phase, dt, rem)
}

#[inline(always)]
fn osc_sine_const_scalar(mut phase: f64, dt: f64, out: &mut [[f32; 2]]) -> f64 {
    for frame in out {
        let t = phase as f32;
        let mut u = if t >= 0.5 { t - 1.0 } else { t };
        if u > 0.25 {
            u = 0.5 - u;
        } else if u < -0.25 {
            u = -0.5 - u;
        }
        let x = u * TAU;
        let x2 = x * x;
        let x4 = x2 * x2;
        let v = x
            * (((-1.0 / 6.0) * x2 + 1.0)
                + x4 * (((-1.0 / 5_040.0) * x2 + (1.0 / 120.0))
                    + x4 * ((-1.0 / 39_916_800.0) * x2 + (1.0 / 362_880.0))));
        *frame = [v, v];
        phase += dt;
        if phase >= 1.0 {
            phase -= 1.0;
        }
    }
    phase
}

/// 8-wide hardware AVX2+FMA constant-step polyBLEP saw/ramp oscillator.
#[inline]
pub fn osc_saw_const(phase: f64, dt: f64, out: &mut [[f32; 2]], ramp: bool) -> f64 {
    #[cfg(target_arch = "x86_64")]
    if detect_tier() >= 2 {
        // SAFETY: `detect_tier() >= 2` verified avx2 + fma at runtime.
        return unsafe { osc_saw_const_avx2(phase, dt, out, ramp) };
    }
    #[cfg(target_arch = "aarch64")]
    if detect_tier() == TIER_NEON {
        return neon::osc_saw_const(phase, dt, out, ramp);
    }
    osc_saw_const_scalar(phase, dt, out, ramp)
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2,fma")]
fn osc_saw_const_avx2(mut phase: f64, dt: f64, out: &mut [[f32; 2]], ramp: bool) -> f64 {
    use std::arch::x86_64::{
        _CMP_GT_OQ, _CMP_LT_OQ, _mm256_add_ps, _mm256_blendv_ps, _mm256_cmp_ps, _mm256_floor_ps,
        _mm256_fmadd_ps, _mm256_fmsub_ps, _mm256_mul_ps, _mm256_set1_ps, _mm256_setr_ps,
        _mm256_setzero_ps, _mm256_sub_ps,
    };
    let dt32 = dt as f32;
    let inv_dt = if dt32 > 0.0 { 1.0 / dt32 } else { 0.0 };
    let v_offsets = _mm256_setr_ps(
        0.0,
        dt32,
        dt32 * 2.0,
        dt32 * 3.0,
        dt32 * 4.0,
        dt32 * 5.0,
        dt32 * 6.0,
        dt32 * 7.0,
    );
    let v_dt = _mm256_set1_ps(dt32);
    let v_inv_dt = _mm256_set1_ps(inv_dt);
    let v_one_m_dt = _mm256_set1_ps(1.0 - dt32);
    let v_one = _mm256_set1_ps(1.0);
    let v_two = _mm256_set1_ps(2.0);
    let v_zero = _mm256_setzero_ps();
    let v_sign = _mm256_set1_ps(if ramp { 1.0 } else { -1.0 });
    let step8 = dt * 8.0;

    let (chunks, rem) = out.as_chunks_mut::<8>();
    for chunk in chunks {
        let p = _mm256_add_ps(_mm256_set1_ps(phase as f32), v_offsets);
        let t = _mm256_sub_ps(p, _mm256_floor_ps(p));
        let lo_mask = _mm256_cmp_ps::<_CMP_LT_OQ>(t, v_dt);
        let hi_mask = _mm256_cmp_ps::<_CMP_GT_OQ>(t, v_one_m_dt);

        let x_lo = _mm256_mul_ps(t, v_inv_dt);
        let b_lo = _mm256_sub_ps(
            _mm256_fmsub_ps(x_lo, _mm256_sub_ps(v_two, x_lo), v_one),
            v_zero,
        );
        let x_hi = _mm256_mul_ps(_mm256_sub_ps(t, v_one), v_inv_dt);
        let b_hi = _mm256_fmadd_ps(x_hi, _mm256_add_ps(x_hi, v_two), v_one);

        let blep = _mm256_blendv_ps(_mm256_blendv_ps(v_zero, b_hi, hi_mask), b_lo, lo_mask);
        let raw = _mm256_sub_ps(_mm256_fmsub_ps(v_two, t, v_one), blep);
        let vals: [f32; 8] = unsafe { std::mem::transmute(_mm256_mul_ps(raw, v_sign)) };
        for (frame, &v) in chunk.iter_mut().zip(vals.iter()) {
            *frame = [v, v];
        }
        phase += step8;
        phase -= phase.floor();
    }
    osc_saw_const_scalar(phase, dt, rem, ramp)
}

#[inline(always)]
fn osc_saw_const_scalar(mut phase: f64, dt: f64, out: &mut [[f32; 2]], ramp: bool) -> f64 {
    let dt32 = dt as f32;
    let inv_dt = if dt32 > 0.0 { 1.0 / dt32 } else { 0.0 };
    let one_m_dt = 1.0 - dt32;
    let sign = if ramp { 1.0f32 } else { -1.0f32 };
    for frame in out {
        let t = phase as f32;
        let blep = if dt32 <= 0.0 {
            0.0
        } else if t < dt32 {
            let x = t * inv_dt;
            x + x - x * x - 1.0
        } else if t > one_m_dt {
            let x = (t - 1.0) * inv_dt;
            x * x + x + x + 1.0
        } else {
            0.0
        };
        let v = ((2.0 * t - 1.0) - blep) * sign;
        *frame = [v, v];
        phase += dt;
        if phase >= 1.0 {
            phase -= 1.0;
        }
    }
    phase
}

/// Single-frame AVX2+FMA stereo sinc dot product pair (for ramped vibrato / variable step).
#[inline]
pub fn sinc_dot_pair(taps: &[[f32; 2]], u0: &[[f32; 8]], u1: &[[f32; 8]], a32: f32) -> [f32; 2] {
    #[cfg(target_arch = "x86_64")]
    if detect_tier() >= 2 {
        // SAFETY: `detect_tier() >= 2` verified avx2 + fma at runtime.
        return unsafe { sinc_dot_pair_avx2(taps, u0, u1, a32) };
    }
    let (tc, _) = taps.as_flattened().as_chunks::<8>();
    #[cfg(target_arch = "aarch64")]
    if detect_tier() == TIER_NEON {
        return neon::sinc_dot_reduce(tc, u0, u1, a32);
    }
    sinc_dot_reduce_scalar(tc, u0, u1, a32)
}

/// Portable stereo sinc dot product pair over 8-float chunks (`[L, R] x 4`),
/// blended between the two phase rows by `a32`. Scalar oracle for every
/// SIMD `sinc_dot_reduce_*`.
#[inline(always)]
fn sinc_dot_reduce_scalar(tc: &[[f32; 8]], u0: &[[f32; 8]], u1: &[[f32; 8]], a32: f32) -> [f32; 2] {
    let mut a0 = [0.0f32; 8];
    let mut a1 = [0.0f32; 8];
    for ((x, u), v) in tc.iter().zip(u0).zip(u1) {
        for (((d0, d1), &xi), (&ui, &vi)) in
            a0.iter_mut().zip(a1.iter_mut()).zip(x).zip(u.iter().zip(v))
        {
            *d0 = d0.algebraic_add(xi.algebraic_mul(ui));
            *d1 = d1.algebraic_add(xi.algebraic_mul(vi));
        }
    }
    let l0 = (a0[0] + a0[2]) + (a0[4] + a0[6]);
    let r0 = (a0[1] + a0[3]) + (a0[5] + a0[7]);
    let l1 = (a1[0] + a1[2]) + (a1[4] + a1[6]);
    let r1 = (a1[1] + a1[3]) + (a1[5] + a1[7]);
    let b32 = 1.0 - a32;
    [l0 * b32 + l1 * a32, r0 * b32 + r1 * a32]
}

/// Constant-step banked sinc driver: resolves each output frame's tap window
/// and phase-row pair, then hands the dot product to `reduce`. Returns the
/// number of frames written (stops at the first frame whose window or rows
/// fall outside the inputs).
#[inline(always)]
fn sinc_const_drive(
    window: &[[f32; 2]],
    raw: &mut [[f32; 2]],
    rows: &[[f32; 8]],
    bank_phases: usize,
    chunks_per_row: usize,
    half: usize,
    padded_frames: usize,
    base_rel: f64,
    first_step: f64,
    reduce: impl Fn(&[[f32; 8]], &[[f32; 8]], &[[f32; 8]], f32) -> [f32; 2],
) -> usize {
    let phases_f = bank_phases as f64;
    let max_p = (bank_phases - 1) as i32;
    for (i, frame) in raw.iter_mut().enumerate() {
        let pos = base_rel + first_step * f64::from(i as i32);
        let center_i = (pos + 0.5) as i32;
        let frac = pos - f64::from(center_i);
        let Some(from) = (center_i as usize).checked_sub(half) else {
            return i;
        };
        let Some(taps) = window.get(from..from + padded_frames) else {
            return i;
        };
        let t = ((frac + 0.5) * phases_f).clamp(0.0, phases_f);
        let p_i = (t as i32).min(max_p);
        let a32 = (t - f64::from(p_i)) as f32;
        let base_idx = (p_i as usize) * chunks_per_row;
        let Some(pair) = rows.get(base_idx..base_idx + 2 * chunks_per_row) else {
            return i;
        };
        let (u0, u1) = pair.split_at(chunks_per_row);
        let (tc, _) = taps.as_flattened().as_chunks::<8>();
        *frame = reduce(tc, u0, u1, a32);
    }
    raw.len()
}

/// Ramped-step banked sinc driver (closed-form `f64` travel); see
/// [`sinc_const_drive`].
#[inline(always)]
fn sinc_ramped_drive(
    window: &[[f32; 2]],
    raw: &mut [[f32; 2]],
    rows: &[[f32; 8]],
    bank_phases: usize,
    chunks_per_row: usize,
    half: usize,
    padded_frames: usize,
    base_minus_lo: f64,
    first_step: f64,
    per_frame: f64,
    ramp_frames: u64,
    start_k: u64,
    reduce: impl Fn(&[[f32; 8]], &[[f32; 8]], &[[f32; 8]], f32) -> [f32; 2],
) -> usize {
    let phases_f = bank_phases as f64;
    let max_p = (bank_phases - 1) as i32;
    let rf_f = ramp_frames as f64;
    for (i, frame) in raw.iter_mut().enumerate() {
        let k = start_k + i as u64;
        let r = k.min(ramp_frames) as f64;
        let held = k.saturating_sub(ramp_frames) as f64;
        let pos =
            base_minus_lo + first_step * k as f64 + per_frame * (r * (r - 1.0) * 0.5 + held * rf_f);
        let center_i = (pos + 0.5) as i32;
        let frac = pos - f64::from(center_i);
        let Some(from) = (center_i as usize).checked_sub(half) else {
            return i;
        };
        let Some(taps) = window.get(from..from + padded_frames) else {
            return i;
        };
        let t = ((frac + 0.5) * phases_f).clamp(0.0, phases_f);
        let p_i = (t as i32).min(max_p);
        let a32 = (t - f64::from(p_i)) as f32;
        let base_idx = (p_i as usize) * chunks_per_row;
        let Some(pair) = rows.get(base_idx..base_idx + 2 * chunks_per_row) else {
            return i;
        };
        let (u0, u1) = pair.split_at(chunks_per_row);
        let (tc, _) = taps.as_flattened().as_chunks::<8>();
        *frame = reduce(tc, u0, u1, a32);
    }
    raw.len()
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2,fma")]
fn sinc_dot_pair_avx2(taps: &[[f32; 2]], u0: &[[f32; 8]], u1: &[[f32; 8]], a32: f32) -> [f32; 2] {
    use std::arch::x86_64::{__m256, _mm256_fmadd_ps, _mm256_setzero_ps};
    let (tc, _) = taps.as_flattened().as_chunks::<8>();
    let mut acc0 = _mm256_setzero_ps();
    let mut acc1 = _mm256_setzero_ps();
    for ((x, u), v) in tc.iter().zip(u0).zip(u1) {
        let vx: __m256 = unsafe { std::mem::transmute(*x) };
        let vu: __m256 = unsafe { std::mem::transmute(*u) };
        let vv: __m256 = unsafe { std::mem::transmute(*v) };
        acc0 = _mm256_fmadd_ps(vx, vu, acc0);
        acc1 = _mm256_fmadd_ps(vx, vv, acc1);
    }
    let a0: [f32; 8] = unsafe { std::mem::transmute(acc0) };
    let a1: [f32; 8] = unsafe { std::mem::transmute(acc1) };
    let l0 = (a0[0] + a0[2]) + (a0[4] + a0[6]);
    let r0 = (a0[1] + a0[3]) + (a0[5] + a0[7]);
    let l1 = (a1[0] + a1[2]) + (a1[4] + a1[6]);
    let r1 = (a1[1] + a1[3]) + (a1[5] + a1[7]);
    let b32 = 1.0 - a32;
    [l0 * b32 + l1 * a32, r0 * b32 + r1 * a32]
}

/// 4-voice stereo Structure-of-Arrays TPT State Variable Filter (8 lanes =
/// `[v0_L, v0_R, v1_L, v1_R, v2_L, v2_R, v3_L, v3_R]`) stepping all 4 stereo
/// voices in lockstep per AVX2+FMA instruction.
#[derive(Clone, Copy, Debug, Default)]
pub struct Svf4State {
    pub ic1: [f32; 8],
    pub ic2: [f32; 8],
    pub a1: [f32; 8],
    pub a2: [f32; 8],
    pub a3: [f32; 8],
}

impl Svf4State {
    /// Configures voice `v` (`0..4`) with cutoff `hz`, damping `k` (`2.0 / q` or `2 - 2*res`), and sample `rate`.
    pub fn set_voice(&mut self, v: usize, hz: f32, k: f32, rate: f32) {
        if v >= 4 {
            return;
        }
        let g = (std::f32::consts::PI * (hz / rate).clamp(1e-5, 0.49)).tan();
        let a1 = 1.0 / (1.0 + g * (g + k));
        let a2 = g * a1;
        let a3 = g * a2;
        let base = v * 2;
        if let Some(s) = self.a1.get_mut(base..base + 2) {
            s.fill(a1);
        }
        if let Some(s) = self.a2.get_mut(base..base + 2) {
            s.fill(a2);
        }
        if let Some(s) = self.a3.get_mut(base..base + 2) {
            s.fill(a3);
        }
    }
}

/// Processes 4 stereo voice buffers in parallel through a 2-pole TPT SVF lowpass
/// using 8-wide hardware AVX2+FMA (`vfmadd231ps`).
#[inline]
pub fn svf_4voice_lp2_block(state: &mut Svf4State, io: [&mut [[f32; 2]]; 4]) {
    #[cfg(target_arch = "x86_64")]
    if detect_tier() >= 2 {
        // SAFETY: `detect_tier() >= 2` verified avx2 + fma at runtime.
        unsafe { svf_4voice_lp2_avx2(state, io) };
        return;
    }
    #[cfg(target_arch = "aarch64")]
    if detect_tier() == TIER_NEON {
        neon::svf_4voice_lp2(state, io);
        return;
    }
    svf_4voice_lp2_scalar(state, io);
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2,fma")]
fn svf_4voice_lp2_avx2(state: &mut Svf4State, mut io: [&mut [[f32; 2]]; 4]) {
    use std::arch::x86_64::{__m256, _mm256_add_ps, _mm256_fmadd_ps, _mm256_sub_ps};
    let n = io.iter().map(|b| b.len()).min().unwrap_or(0);
    let mut ic1: __m256 = unsafe { std::mem::transmute(state.ic1) };
    let mut ic2: __m256 = unsafe { std::mem::transmute(state.ic2) };
    let a1: __m256 = unsafe { std::mem::transmute(state.a1) };
    let a2: __m256 = unsafe { std::mem::transmute(state.a2) };
    let a3: __m256 = unsafe { std::mem::transmute(state.a3) };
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
        let vin: __m256 = unsafe {
            std::mem::transmute([f0[0], f0[1], f1[0], f1[1], f2[0], f2[1], f3[0], f3[1]])
        };
        let v3 = _mm256_sub_ps(vin, ic2);
        let v1 = _mm256_fmadd_ps(a1, ic1, _mm256_fmadd_ps(a2, v3, _mm256_sub_ps(vin, vin)));
        let v2 = _mm256_fmadd_ps(a2, ic1, _mm256_fmadd_ps(a3, v3, ic2));
        ic1 = _mm256_sub_ps(_mm256_add_ps(v1, v1), ic1);
        ic2 = _mm256_sub_ps(_mm256_add_ps(v2, v2), ic2);
        let out: [f32; 8] = unsafe { std::mem::transmute(v2) };
        *f0 = [out[0], out[1]];
        *f1 = [out[2], out[3]];
        *f2 = [out[4], out[5]];
        *f3 = [out[6], out[7]];
    }
    state.ic1 = unsafe { std::mem::transmute(ic1) };
    state.ic2 = unsafe { std::mem::transmute(ic2) };
}

#[inline(always)]
fn svf_4voice_lp2_scalar(state: &mut Svf4State, mut io: [&mut [[f32; 2]]; 4]) {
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
    for (((f0, f1), f2), f3) in s0
        .iter_mut()
        .zip(s1.iter_mut())
        .zip(s2.iter_mut())
        .zip(s3.iter_mut())
    {
        let inp = [f0[0], f0[1], f1[0], f1[1], f2[0], f2[1], f3[0], f3[1]];
        let mut out = [0.0f32; 8];
        for i in 0..8 {
            let v3 = inp[i] - state.ic2[i];
            let v1 = state.a1[i] * state.ic1[i] + state.a2[i] * v3;
            let v2 = state.ic2[i] + state.a2[i] * state.ic1[i] + state.a3[i] * v3;
            state.ic1[i] = 2.0 * v1 - state.ic1[i];
            state.ic2[i] = 2.0 * v2 - state.ic2[i];
            out[i] = v2;
        }
        *f0 = [out[0], out[1]];
        *f1 = [out[2], out[3]];
        *f2 = [out[4], out[5]];
        *f3 = [out[6], out[7]];
    }
}

/// Runtime-dispatched AVX2+FMA constant-step wavetable renderer (hoists morph/blend/lofi
/// branches outside the inner sample loop and compiles Hermite + 5-tap FIR with FMA).
#[inline]
#[allow(clippy::too_many_arguments)]
pub fn wavetable_fast_const(
    s00: &[i16],
    s01: &[i16],
    s10: &[i16],
    s11: &[i16],
    morph: f32,
    blend: f32,
    lofi: bool,
    start_p: f64,
    step_p: f64,
    total_scale: f32,
    fir: Option<(f32, f32)>,
    tail: &mut [f32; 4],
    last: &mut f32,
    out: &mut [[f32; 2]],
) {
    #[cfg(target_arch = "x86_64")]
    if detect_tier() >= 2 {
        // SAFETY: `detect_tier() >= 2` verified avx2 + fma at runtime.
        unsafe {
            wavetable_fast_const_avx2(
                s00,
                s01,
                s10,
                s11,
                morph,
                blend,
                lofi,
                start_p,
                step_p,
                total_scale,
                fir,
                tail,
                last,
                out,
            );
        }
        return;
    }
    wavetable_fast_const_inner(
        s00,
        s01,
        s10,
        s11,
        morph,
        blend,
        lofi,
        start_p,
        step_p,
        total_scale,
        fir,
        tail,
        last,
        out,
    );
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2,fma")]
#[allow(clippy::too_many_arguments)]
fn wavetable_fast_const_avx2(
    s00: &[i16],
    s01: &[i16],
    s10: &[i16],
    s11: &[i16],
    morph: f32,
    blend: f32,
    lofi: bool,
    start_p: f64,
    step_p: f64,
    total_scale: f32,
    fir: Option<(f32, f32)>,
    tail: &mut [f32; 4],
    last: &mut f32,
    out: &mut [[f32; 2]],
) {
    wavetable_fast_const_inner(
        s00,
        s01,
        s10,
        s11,
        morph,
        blend,
        lofi,
        start_p,
        step_p,
        total_scale,
        fir,
        tail,
        last,
        out,
    );
}

#[inline(always)]
fn wt_hermite(y0: f32, y1: f32, y2: f32, y3: f32, t: f32) -> f32 {
    let c1 = 0.5f32.algebraic_mul(y2 - y0);
    let c2 = y0
        .algebraic_sub(2.5f32.algebraic_mul(y1))
        .algebraic_add(2.0f32.algebraic_mul(y2))
        .algebraic_sub(0.5f32.algebraic_mul(y3));
    let c3 = 0.5f32
        .algebraic_mul(y3 - y0)
        .algebraic_add(1.5f32.algebraic_mul(y1 - y2));
    c3.algebraic_mul(t)
        .algebraic_add(c2)
        .algebraic_mul(t)
        .algebraic_add(c1)
        .algebraic_mul(t)
        .algebraic_add(y1)
}

#[inline(always)]
fn wt_read_one(s: &[i16], q: f32, lofi: bool) -> f32 {
    let len = s.len();
    if len == 0 {
        return 0.0;
    }
    let mask = len - 1;
    let at = (len as f32).algebraic_mul(q);
    let ii = at as i32;
    let i = ii as usize;
    let f = at - ii as f32;
    let t1 = f32::from(s.get(i & mask).copied().unwrap_or(0));
    let t2 = f32::from(s.get((i + 1) & mask).copied().unwrap_or(0));
    if lofi {
        return t1.algebraic_add((t2 - t1).algebraic_mul(f));
    }
    let t0 = f32::from(s.get(i.wrapping_sub(1) & mask).copied().unwrap_or(0));
    let t3 = f32::from(s.get((i + 2) & mask).copied().unwrap_or(0));
    wt_hermite(t0, t1, t2, t3, f)
}

#[inline(always)]
fn wt_read_morphed(s0: &[i16], s1: &[i16], morph: f32, q: f32, lofi: bool) -> f32 {
    let len = s0.len();
    if len == 0 || s1.len() != len {
        return 0.0;
    }
    let mask = len - 1;
    let at = (len as f32).algebraic_mul(q);
    let ii = at as i32;
    let i = ii as usize;
    let f = at - ii as f32;
    let tap = |k: usize| {
        let idx = k & mask;
        let a = f32::from(s0.get(idx).copied().unwrap_or(0));
        let b = f32::from(s1.get(idx).copied().unwrap_or(0));
        a.algebraic_add((b - a).algebraic_mul(morph))
    };
    if lofi {
        let a = tap(i);
        let b = tap(i + 1);
        return a.algebraic_add((b - a).algebraic_mul(f));
    }
    wt_hermite(tap(i.wrapping_sub(1)), tap(i), tap(i + 1), tap(i + 2), f)
}

#[inline(always)]
#[allow(clippy::too_many_arguments)]
fn wavetable_fast_const_inner(
    s00: &[i16],
    s01: &[i16],
    s10: &[i16],
    s11: &[i16],
    morph: f32,
    blend: f32,
    lofi: bool,
    start_p: f64,
    step_p: f64,
    total_scale: f32,
    fir: Option<(f32, f32)>,
    tail: &mut [f32; 4],
    last: &mut f32,
    out: &mut [[f32; 2]],
) {
    let has_morph = morph != 0.0;
    let has_blend = blend != 0.0;
    match fir {
        Some((fa, fc)) => {
            let center = 1.0 - 2.0 * (fa + fc);
            let [mut x1, mut x2, mut x3, mut x4] = *tail;
            for (i, frame) in out.iter_mut().enumerate() {
                let raw_p = start_p + step_p * f64::from(i as i32);
                let p = (raw_p - raw_p.floor()) as f32;
                let unscaled = if !has_morph {
                    let a0 = wt_read_one(s00, p, lofi);
                    if !has_blend {
                        a0
                    } else {
                        a0.algebraic_add((wt_read_one(s01, p, lofi) - a0).algebraic_mul(blend))
                    }
                } else {
                    let a0 = wt_read_morphed(s00, s10, morph, p, lofi);
                    if !has_blend {
                        a0
                    } else {
                        a0.algebraic_add(
                            (wt_read_morphed(s01, s11, morph, p, lofi) - a0).algebraic_mul(blend),
                        )
                    }
                };
                let s = unscaled.algebraic_mul(total_scale);
                let y = fc * (s + x4) + fa * (x1 + x3) + center * x2;
                x4 = x3;
                x3 = x2;
                x2 = x1;
                x1 = s;
                *frame = [y, y];
            }
            *tail = [x1, x2, x3, x4];
            *last = x1;
        }
        None => {
            let mut cur = *last;
            for (i, frame) in out.iter_mut().enumerate() {
                let raw_p = start_p + step_p * f64::from(i as i32);
                let p = (raw_p - raw_p.floor()) as f32;
                let unscaled = if !has_morph {
                    let a0 = wt_read_one(s00, p, lofi);
                    if !has_blend {
                        a0
                    } else {
                        a0.algebraic_add((wt_read_one(s01, p, lofi) - a0).algebraic_mul(blend))
                    }
                } else {
                    let a0 = wt_read_morphed(s00, s10, morph, p, lofi);
                    if !has_blend {
                        a0
                    } else {
                        a0.algebraic_add(
                            (wt_read_morphed(s01, s11, morph, p, lofi) - a0).algebraic_mul(blend),
                        )
                    }
                };
                cur = unscaled.algebraic_mul(total_scale);
                *frame = [cur, cur];
            }
            *last = cur;
        }
    }
}

pub mod drive;
mod dynamics;
pub mod filter;
pub mod fx;
#[cfg(target_arch = "aarch64")]
mod neon;
pub mod reverb;
mod reverb_net;
pub mod wavetable;
pub use dynamics::{compressor_ff_linked_block, limiter_process_block, transient_process_block};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mix_scaled_stereo_matches_scalar_reference() {
        let src: Vec<[f32; 2]> = (0..131)
            .map(|i| [(i as f32) * 0.01 - 0.5, (i as f32) * -0.007 + 0.3])
            .collect();
        let mut dst_simd = vec![[0.25f32, -0.15f32]; src.len()];
        let mut dst_ref = dst_simd.clone();
        mix_scaled_stereo(&mut dst_simd, &src, 0.75, 0.42);
        mix_scaled_stereo_scalar(&mut dst_ref, &src, 0.75, 0.42);
        for (a, b) in dst_simd.iter().zip(dst_ref.iter()) {
            assert!((a[0] - b[0]).abs() < 1e-6);
            assert!((a[1] - b[1]).abs() < 1e-6);
        }
    }

    #[test]
    fn svf_4voice_lp2_matches_scalar_reference() {
        let mut s_simd = Svf4State::default();
        let mut s_ref = Svf4State::default();
        for v in 0..4 {
            let hz = 400.0 + (v as f32) * 350.0;
            s_simd.set_voice(v, hz, 0.7, 48_000.0);
            s_ref.set_voice(v, hz, 0.7, 48_000.0);
        }
        let make = || {
            let mut b = [[0.0f32; 2]; 128];
            b[0] = [1.0, -0.5];
            b
        };
        let (mut a0, mut a1, mut a2, mut a3) = (make(), make(), make(), make());
        let (mut r0, mut r1, mut r2, mut r3) = (make(), make(), make(), make());
        svf_4voice_lp2_block(&mut s_simd, [&mut a0, &mut a1, &mut a2, &mut a3]);
        svf_4voice_lp2_scalar(&mut s_ref, [&mut r0, &mut r1, &mut r2, &mut r3]);
        for (a, b) in a0
            .iter()
            .chain(&a1)
            .chain(&a2)
            .chain(&a3)
            .zip(r0.iter().chain(&r1).chain(&r2).chain(&r3))
        {
            assert!((a[0] - b[0]).abs() < 1e-5 && (a[1] - b[1]).abs() < 1e-5);
        }
    }

    // ------------------------------------------------------------------
    // Differential harnesses: the scalar kernel is the oracle, the kernel
    // under test is a parameter. Each harness runs against the public
    // dispatcher on every arch (AVX2 on x86-64 hosts, NEON on AArch64) and,
    // on AArch64, directly against the `neon::` kernel.
    // ------------------------------------------------------------------

    /// Deterministic xorshift64* stream (no dev-dependencies).
    pub(super) struct Rng(u64);

    impl Rng {
        pub(super) fn new(seed: u64) -> Self {
            Self(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1)
        }
        pub(super) fn next_u64(&mut self) -> u64 {
            self.0 ^= self.0 >> 12;
            self.0 ^= self.0 << 25;
            self.0 ^= self.0 >> 27;
            self.0.wrapping_mul(0x2545_F491_4F6C_DD1D)
        }
        /// Uniform in `[0, 1)`.
        pub(super) fn unit(&mut self) -> f64 {
            (self.next_u64() >> 11) as f64 / (1u64 << 53) as f64
        }
        pub(super) fn range(&mut self, lo: f64, hi: f64) -> f64 {
            lo + (hi - lo) * self.unit()
        }
        /// Signed sample in `[-scale, scale)`; one in 16 is an exact zero
        /// and one in 16 a subnormal-sized value.
        pub(super) fn sample(&mut self, scale: f32) -> f32 {
            match self.next_u64() % 16 {
                0 => 0.0,
                1 => 1.0e-39 * if self.unit() < 0.5 { -1.0 } else { 1.0 },
                _ => (self.range(-1.0, 1.0) as f32) * scale,
            }
        }
        pub(super) fn frames(&mut self, n: usize, scale: f32) -> Vec<[f32; 2]> {
            (0..n)
                .map(|_| [self.sample(scale), self.sample(scale)])
                .collect()
        }
        pub(super) fn index(&mut self, n: usize) -> usize {
            (self.next_u64() % n as u64) as usize
        }
    }

    /// Lengths that hit empty, sub-vector, exact-vector and ragged tails for
    /// 2-, 4- and 8-frame bodies.
    const LENS: [usize; 16] = [0, 1, 2, 3, 4, 5, 7, 8, 9, 15, 16, 17, 31, 33, 64, 131];
    /// Input magnitudes: unit, loud and quiet.
    const SCALES: [f32; 3] = [1.0, 1.0e3, 1.0e-3];

    fn assert_frames_close(got: &[[f32; 2]], want: &[[f32; 2]], tol: f32, what: &str) {
        assert_eq!(got.len(), want.len(), "{what}: length");
        for (i, (g, w)) in got.iter().zip(want).enumerate() {
            for c in 0..2 {
                let err = (g[c] - w[c]).abs();
                assert!(
                    err <= tol * (1.0 + w[c].abs()),
                    "{what}: frame {i} ch {c}: got {} want {} (err {err})",
                    g[c],
                    w[c]
                );
            }
        }
    }

    type MixFn = fn(&mut [[f32; 2]], &[[f32; 2]], f32, f32);

    fn check_mix(kernel: MixFn) {
        let mut rng = Rng::new(1);
        for &n in &LENS {
            for &scale in &SCALES {
                // `src` shorter than, equal to, and longer than `dst`.
                for src_n in [n.saturating_sub(3), n, n + 5] {
                    let src = rng.frames(src_n, scale);
                    let dst0 = rng.frames(n, scale);
                    let (gl, gr) = (rng.range(-2.0, 2.0) as f32, rng.range(-2.0, 2.0) as f32);
                    for (gl, gr) in [(gl, gr), (gl, gl)] {
                        let mut got = dst0.clone();
                        let mut want = dst0.clone();
                        kernel(&mut got, &src, gl, gr);
                        mix_scaled_stereo_scalar(&mut want, &src, gl, gr);
                        assert_frames_close(&got, &want, 1e-6 * scale, "mix_scaled_stereo");
                    }
                }
            }
        }
    }

    type SincReduceFn = fn(&[[f32; 8]], &[[f32; 8]], &[[f32; 8]], f32) -> [f32; 2];

    fn check_sinc_reduce(kernel: SincReduceFn) {
        let mut rng = Rng::new(2);
        for chunks in 0..7 {
            for &scale in &SCALES {
                // Ragged operands: the shortest one bounds the dot product.
                for (nt, nu) in [(chunks, chunks), (chunks + 1, chunks), (chunks, chunks + 2)] {
                    let tc: Vec<[f32; 8]> = (0..nt)
                        .map(|_| std::array::from_fn(|_| rng.sample(scale)))
                        .collect();
                    let u0: Vec<[f32; 8]> = (0..nu)
                        .map(|_| std::array::from_fn(|_| rng.sample(1.0)))
                        .collect();
                    let u1: Vec<[f32; 8]> = (0..nu)
                        .map(|_| std::array::from_fn(|_| rng.sample(1.0)))
                        .collect();
                    for a32 in [0.0, 1.0, rng.unit() as f32] {
                        let got = kernel(&tc, &u0, &u1, a32);
                        let want = sinc_dot_reduce_scalar(&tc, &u0, &u1, a32);
                        let tol = 1e-6 * scale * (8 * chunks.max(1)) as f32;
                        assert_frames_close(&[got], &[want], tol, "sinc_dot_reduce");
                    }
                }
            }
        }
    }

    struct SincCase {
        window: Vec<[f32; 2]>,
        rows: Vec<[f32; 8]>,
        bank_phases: usize,
        chunks_per_row: usize,
        half: usize,
        padded_frames: usize,
    }

    /// Random banked-sinc geometry, rows sized for the `p_i + 1` row read.
    fn sinc_case(rng: &mut Rng, scale: f32) -> SincCase {
        let chunks_per_row = 1 + rng.index(5);
        let bank_phases = [1, 2, 7, 32][rng.index(4)];
        let padded_frames = chunks_per_row * 4;
        let half = padded_frames / 2;
        let win_len = 96 + rng.index(64);
        let window = rng.frames(win_len, scale);
        let rows = (0..(bank_phases + 1) * chunks_per_row)
            .map(|_| std::array::from_fn(|_| rng.sample(1.0)))
            .collect();
        SincCase {
            window,
            rows,
            bank_phases,
            chunks_per_row,
            half,
            padded_frames,
        }
    }

    fn check_sinc_const(kernel: fn(SincConstArgs<'_>, &mut [[f32; 2]]) -> usize) {
        let mut rng = Rng::new(3);
        for &n in &LENS {
            for &scale in &SCALES {
                let sc = sinc_case(&mut rng, scale);
                let (cpr, half, padded) = (sc.chunks_per_row, sc.half, sc.padded_frames);
                // Runs that end inside and past the window (early return).
                let step = rng.range(0.3, 2.5);
                let base_rel = half as f64 + rng.range(0.0, 4.0);
                let args = SincConstArgs {
                    window: &sc.window,
                    rows: &sc.rows,
                    bank_phases: sc.bank_phases,
                    chunks_per_row: cpr,
                    half,
                    padded_frames: padded,
                    base_rel,
                    first_step: step,
                };
                let sentinel = vec![[7.0f32, -7.0]; n];
                let (mut got, mut want) = (sentinel.clone(), sentinel);
                let got_n = kernel(args, &mut got);
                let want_n = sinc_const_stereo_scalar(
                    &sc.window,
                    &mut want,
                    &sc.rows,
                    sc.bank_phases,
                    cpr,
                    half,
                    padded,
                    base_rel,
                    step,
                );
                assert_eq!(got_n, want_n, "sinc_const_stereo: frames written");
                let tol = 1e-6 * scale * (8 * cpr) as f32;
                assert_frames_close(&got, &want, tol, "sinc_const_stereo");
            }
        }
    }

    #[derive(Clone, Copy)]
    struct SincConstArgs<'a> {
        window: &'a [[f32; 2]],
        rows: &'a [[f32; 8]],
        bank_phases: usize,
        chunks_per_row: usize,
        half: usize,
        padded_frames: usize,
        base_rel: f64,
        first_step: f64,
    }

    fn sinc_const_dispatch(a: SincConstArgs<'_>, raw: &mut [[f32; 2]]) -> usize {
        sinc_const_stereo(
            a.window,
            raw,
            a.rows,
            a.bank_phases,
            a.chunks_per_row,
            a.half,
            a.padded_frames,
            a.base_rel,
            a.first_step,
        )
    }

    fn check_sinc_ramped(kernel: SincReduceFn, via_dispatch: bool) {
        let mut rng = Rng::new(4);
        for &n in &LENS {
            for &scale in &SCALES {
                let sc = sinc_case(&mut rng, scale);
                let (window, rows, bank_phases, cpr, half, padded) = (
                    sc.window,
                    sc.rows,
                    sc.bank_phases,
                    sc.chunks_per_row,
                    sc.half,
                    sc.padded_frames,
                );
                let step = rng.range(0.4, 1.6);
                let per_frame = rng.range(-0.01, 0.01);
                let ramp_frames = rng.index(40) as u64;
                let start_k = rng.index(8) as u64;
                let base = half as f64 + rng.range(0.0, 3.0);
                let sentinel = vec![[7.0f32, -7.0]; n];
                let (mut got, mut want) = (sentinel.clone(), sentinel);
                let got_n = if via_dispatch {
                    sinc_ramped_bank_stereo(
                        &window,
                        &mut got,
                        &rows,
                        bank_phases,
                        cpr,
                        half,
                        padded,
                        base,
                        step,
                        per_frame,
                        ramp_frames,
                        start_k,
                    )
                } else {
                    sinc_ramped_drive(
                        &window,
                        &mut got,
                        &rows,
                        bank_phases,
                        cpr,
                        half,
                        padded,
                        base,
                        step,
                        per_frame,
                        ramp_frames,
                        start_k,
                        kernel,
                    )
                };
                let want_n = sinc_ramped_bank_stereo_scalar(
                    &window,
                    &mut want,
                    &rows,
                    bank_phases,
                    cpr,
                    half,
                    padded,
                    base,
                    step,
                    per_frame,
                    ramp_frames,
                    start_k,
                );
                assert_eq!(got_n, want_n, "sinc_ramped_bank_stereo: frames written");
                let tol = 1e-6 * scale * (8 * cpr) as f32;
                assert_frames_close(&got, &want, tol, "sinc_ramped_bank_stereo");
            }
        }
    }

    type HermiteFn = fn(&[[f32; 2]], &mut [[f32; 2]], f64, f64) -> usize;

    fn check_hermite(kernel: HermiteFn) {
        let mut rng = Rng::new(5);
        for &n in &LENS {
            for &scale in &SCALES {
                let active_len = 40 + rng.index(40);
                let active = rng.frames(active_len, scale);
                let base = rng.range(0.0, 6.0);
                let step = rng.range(0.2, 2.2);
                let sentinel = vec![[7.0f32, -7.0]; n];
                let (mut got, mut want) = (sentinel.clone(), sentinel);
                let got_n = kernel(&active, &mut got, base, step);
                let want_n = hermite_const_stereo_inner(&active, &mut want, base, step);
                assert_eq!(got_n, want_n, "hermite_const_stereo: frames written");
                assert_frames_close(&got, &want, 4e-6 * scale, "hermite_const_stereo");
            }
        }
    }

    type GranularFn =
        fn(&[[f32; 2]], &mut [[f32; 2]], f64, f64, f64, f64, f64, f64, f32, f32) -> (f64, f64);

    fn check_granular(kernel: GranularFn) {
        let mut rng = Rng::new(6);
        for &n in &LENS {
            for &scale in &SCALES {
                let win_len = 1 + rng.index(60);
                let win = rng.frames(win_len, scale);
                // Positions run past the window end (clamped reads).
                let rel = rng.range(0.0, 20.0);
                let step = rng.range(0.25, 1.75);
                let (ph, w) = (rng.range(0.0, 6.0), rng.range(0.0, 0.2));
                let (cos_p, sin_p, cos_d, sin_d) = (ph.cos(), ph.sin(), w.cos(), w.sin());
                let (gl, gr) = (rng.range(-1.0, 1.0) as f32, rng.range(-1.0, 1.0) as f32);
                let dst0 = rng.frames(n, scale);
                let (mut got, mut want) = (dst0.clone(), dst0);
                let gp = kernel(
                    &win, &mut got, rel, step, cos_p, sin_p, cos_d, sin_d, gl, gr,
                );
                let wp = granular_mix_add_scalar(
                    &win, &mut want, rel, step, cos_p, sin_p, cos_d, sin_d, gl, gr,
                );
                assert_eq!(gp, wp, "granular_mix_add: phasor");
                assert_frames_close(&got, &want, 4e-6 * scale, "granular_mix_add");
            }
        }
    }

    fn wrap_dist(a: f64, b: f64) -> f64 {
        let d = (a - b).rem_euclid(1.0);
        d.min(1.0 - d)
    }

    type OscFn = fn(f64, f64, &mut [[f32; 2]]) -> f64;

    fn check_osc_sine(kernel: OscFn) {
        let mut rng = Rng::new(7);
        for &n in &LENS {
            for _ in 0..4 {
                let phase = rng.unit();
                let dt = rng.range(1e-4, 0.3);
                let (mut got, mut want) = (vec![[0.0f32; 2]; n], vec![[0.0f32; 2]; n]);
                let gp = kernel(phase, dt, &mut got);
                let wp = osc_sine_const_scalar(phase, dt, &mut want);
                assert!(
                    wrap_dist(gp, wp) < 1e-9,
                    "osc_sine_const: end phase {gp} vs {wp}"
                );
                assert_frames_close(&got, &want, 2e-5, "osc_sine_const");
            }
        }
    }

    type SawFn = fn(f64, f64, &mut [[f32; 2]], bool) -> f64;

    fn check_osc_saw(kernel: SawFn) {
        let mut rng = Rng::new(8);
        for &n in &LENS {
            for ramp in [false, true] {
                let phase = rng.unit();
                let dt = rng.range(5e-3, 0.3);
                let (mut got, mut want) = (vec![[0.0f32; 2]; n], vec![[0.0f32; 2]; n]);
                let gp = kernel(phase, dt, &mut got, ramp);
                let wp = osc_saw_const_scalar(phase, dt, &mut want, ramp);
                assert!(
                    wrap_dist(gp, wp) < 1e-9,
                    "osc_saw_const: end phase {gp} vs {wp}"
                );
                for (k, (g, w)) in got.iter().zip(&want).enumerate() {
                    // The saw is discontinuous at the wrap: an f32-vs-f64 phase
                    // ulp may land a sample on either side, so skip that edge.
                    let ph = (phase + dt * k as f64).rem_euclid(1.0);
                    if ph.min(1.0 - ph) < 1e-4 {
                        continue;
                    }
                    assert!(
                        (g[0] - w[0]).abs() < 1e-3 && g[0] == g[1],
                        "osc_saw_const: sample {k}: got {g:?} want {w:?}"
                    );
                }
            }
        }
    }

    type SvfFn = fn(&mut Svf4State, [&mut [[f32; 2]]; 4]);

    fn check_svf(kernel: SvfFn) {
        let mut rng = Rng::new(9);
        for &n in &LENS {
            let mut s_got = Svf4State::default();
            for v in 0..4 {
                let hz = rng.range(20.0, 20_000.0) as f32;
                s_got.set_voice(v, hz, rng.range(0.05, 2.0) as f32, 48_000.0);
            }
            s_got.ic1 = std::array::from_fn(|_| rng.sample(0.5));
            s_got.ic2 = std::array::from_fn(|_| rng.sample(0.5));
            let mut s_want = s_got;
            // Ragged voice buffers: only the shortest length is processed.
            let lens = [n, n + 1, n + rng.index(4), n + 3];
            let mut got = lens.map(|l| rng.frames(l, 1.0));
            let mut want = got.clone();
            let [g0, g1, g2, g3] = &mut got;
            kernel(&mut s_got, [g0, g1, g2, g3]);
            let [w0, w1, w2, w3] = &mut want;
            svf_4voice_lp2_scalar(&mut s_want, [w0, w1, w2, w3]);
            for (g, w) in got.iter().zip(&want) {
                assert_frames_close(g, w, 1e-4, "svf_4voice_lp2");
            }
            let st = |s: &Svf4State| {
                let mut v = s.ic1.to_vec();
                v.extend(s.ic2);
                v.chunks(2).map(|c| [c[0], c[1]]).collect::<Vec<_>>()
            };
            assert_frames_close(&st(&s_got), &st(&s_want), 1e-4, "svf_4voice_lp2 state");
        }
    }

    fn dot_pair_dispatch(tc: &[[f32; 8]], u0: &[[f32; 8]], u1: &[[f32; 8]], a32: f32) -> [f32; 2] {
        let taps: Vec<[f32; 2]> = tc.as_flattened().as_chunks::<2>().0.to_vec();
        sinc_dot_pair(&taps, u0, u1, a32)
    }

    #[test]
    fn dispatch_mix_scaled_stereo_matches_scalar() {
        check_mix(mix_scaled_stereo);
    }

    #[test]
    fn dispatch_sinc_dot_pair_matches_scalar() {
        check_sinc_reduce(dot_pair_dispatch);
    }

    #[test]
    fn dispatch_sinc_const_stereo_matches_scalar() {
        check_sinc_const(sinc_const_dispatch);
    }

    #[test]
    fn dispatch_sinc_ramped_bank_stereo_matches_scalar() {
        check_sinc_ramped(sinc_dot_reduce_scalar, true);
    }

    #[test]
    fn dispatch_hermite_const_stereo_matches_scalar() {
        check_hermite(hermite_const_stereo);
    }

    #[test]
    fn dispatch_granular_mix_add_matches_scalar() {
        check_granular(granular_mix_add);
    }

    #[test]
    fn dispatch_osc_sine_const_matches_scalar() {
        check_osc_sine(osc_sine_const);
    }

    #[test]
    fn dispatch_osc_saw_const_matches_scalar() {
        check_osc_saw(osc_saw_const);
    }

    #[test]
    fn dispatch_svf_4voice_lp2_matches_scalar() {
        check_svf(svf_4voice_lp2_block);
    }

    #[test]
    fn tier_flags_match_arch() {
        assert_eq!(has_neon(), cfg!(target_arch = "aarch64"));
        if cfg!(not(target_arch = "x86_64")) {
            assert!(!has_avx2_fma(), "AVX2 tier reported on a non-x86-64 target");
        }
    }

    #[cfg(target_arch = "aarch64")]
    mod neon_direct {
        use super::super::neon;
        use super::*;

        #[test]
        fn neon_tier_is_selected() {
            assert_eq!(detect_tier(), TIER_NEON);
            assert!(has_neon() && !has_avx2_fma());
        }

        #[test]
        fn neon_mix_scaled_stereo_matches_scalar() {
            check_mix(neon::mix_scaled_stereo);
        }

        #[test]
        fn neon_sinc_dot_reduce_matches_scalar() {
            check_sinc_reduce(neon::sinc_dot_reduce);
        }

        #[test]
        fn neon_sinc_const_drive_matches_scalar() {
            check_sinc_const(|a, raw| {
                sinc_const_drive(
                    a.window,
                    raw,
                    a.rows,
                    a.bank_phases,
                    a.chunks_per_row,
                    a.half,
                    a.padded_frames,
                    a.base_rel,
                    a.first_step,
                    neon::sinc_dot_reduce,
                )
            });
        }

        #[test]
        fn neon_sinc_ramped_drive_matches_scalar() {
            check_sinc_ramped(neon::sinc_dot_reduce, false);
        }

        #[test]
        fn neon_hermite_const_stereo_matches_scalar() {
            check_hermite(neon::hermite_const_stereo);
        }

        #[test]
        fn neon_granular_mix_add_matches_scalar() {
            check_granular(neon::granular_mix_add);
        }

        #[test]
        fn neon_osc_sine_const_matches_scalar() {
            check_osc_sine(neon::osc_sine_const);
        }

        #[test]
        fn neon_osc_saw_const_matches_scalar() {
            check_osc_saw(neon::osc_saw_const);
        }

        #[test]
        fn neon_svf_4voice_lp2_matches_scalar() {
            check_svf(neon::svf_4voice_lp2);
        }
    }
}
