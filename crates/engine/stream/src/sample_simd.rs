//! x86_64 SIMD decode-and-mix kernels for [`crate::Sample`]: block-stream
//! emit/mix (all [`BlockScale`] modes), packed PCM (`I16`, `I24`, `F32`)
//! decode-and-accumulate, and constant-step linear stereo resampling.
//!
//! Uses [`crate::fmt::simd_tier`] (`2` = AVX2 + FMA, `3` = AVX-512F/VL/DQ/BW/VBMI + AVX2 + FMA)
//! as the single runtime capability gate.

#![allow(unsafe_code)]

use std::arch::x86_64::*;

use crate::fmt::simd_tier;
use crate::source::BlockScale;

const INV_I16: f32 = 1.0 / 32_768.0;
const INV_I24: f32 = 1.0 / 8_388_608.0;
const INV_I24_SHIFT8: f32 = 1.0 / 2_147_483_648.0;

const MODE_SCALED: u8 = 0;
const MODE_I16: u8 = 1;
const MODE_F32_BITS: u8 = 2;

const PERM_I24_512: [i8; 64] = [
    0, 0, 1, 2, 0, 3, 4, 5, 0, 6, 7, 8, 0, 9, 10, 11, 0, 12, 13, 14, 0, 15, 16, 17, 0, 18, 19, 20,
    0, 21, 22, 23, 0, 24, 25, 26, 0, 27, 28, 29, 0, 30, 31, 32, 0, 33, 34, 35, 0, 36, 37, 38, 0,
    39, 40, 41, 0, 42, 43, 44, 0, 45, 46, 47,
];
const MASK_I24_512: u64 = 0xeeee_eeee_eeee_eeee;

#[target_feature(enable = "avx2")]
#[inline]
unsafe fn shuf_i24_256() -> __m256i {
    _mm256_setr_epi8(
        -1, 0, 1, 2, -1, 3, 4, 5, -1, 6, 7, 8, -1, 9, 10, 11, -1, 4, 5, 6, -1, 7, 8, 9, -1, 10, 11,
        12, -1, 13, 14, 15,
    )
}

#[inline(always)]
fn scalar_convert<const MODE: u8>(v: i32, inv: f32) -> f32 {
    match MODE {
        MODE_I16 => f32::from(v as i16) * INV_I16,
        MODE_F32_BITS => f32::from_bits(v as u32),
        _ => (v as f32) * inv,
    }
}

#[target_feature(enable = "avx512f,avx512vl,avx512dq,avx512bw,avx512vbmi,avx2,fma")]
#[inline]
unsafe fn cvt_512<const MODE: u8>(mut raw: __m512i, v_scale: __m512) -> __m512 {
    if MODE == MODE_F32_BITS {
        return _mm512_castsi512_ps(raw);
    }
    if MODE == MODE_I16 {
        raw = _mm512_srai_epi32::<16>(_mm512_slli_epi32::<16>(raw));
    }
    _mm512_mul_ps(_mm512_cvtepi32_ps(raw), v_scale)
}

#[target_feature(enable = "avx2")]
#[inline]
unsafe fn cvt_256<const MODE: u8>(mut raw: __m256i, v_scale: __m256) -> __m256 {
    if MODE == MODE_F32_BITS {
        return _mm256_castsi256_ps(raw);
    }
    if MODE == MODE_I16 {
        raw = _mm256_srai_epi32::<16>(_mm256_slli_epi32::<16>(raw));
    }
    _mm256_mul_ps(_mm256_cvtepi32_ps(raw), v_scale)
}

#[inline]
pub(crate) fn emit_block(
    scale: BlockScale,
    channels: usize,
    left: &[i32],
    right: &[i32],
    out: &mut [[f32; 2]],
) -> bool {
    let tier = simd_tier();
    if tier < 2 {
        return false;
    }
    // SAFETY: `tier` verified AVX2+FMA (`tier >= 2`) or AVX-512 (`tier >= 3`).
    unsafe { dispatch_emit_block(tier >= 3, scale, channels, left, right, out) };
    true
}

/// # Safety
/// Caller must verify AVX2+FMA (and AVX-512F/VL/DQ/BW/VBMI when `avx512` is true).
#[inline]
unsafe fn dispatch_emit_block(
    avx512: bool,
    scale: BlockScale,
    channels: usize,
    left: &[i32],
    right: &[i32],
    out: &mut [[f32; 2]],
) {
    macro_rules! run {
        ($mode:expr, $inv:expr) => {
            // SAFETY: guaranteed by caller's target-feature contract and clamped `n`.
            unsafe {
                if channels == 1 {
                    let n = out.len().min(left.len());
                    if avx512 {
                        emit_block_mono_avx512::<$mode>(left, out, n, $inv);
                    } else {
                        emit_block_mono_avx2::<$mode>(left, out, n, $inv);
                    }
                } else {
                    let n = out.len().min(left.len()).min(right.len());
                    if avx512 {
                        emit_block_stereo_avx512::<$mode>(left, right, out, n, $inv);
                    } else {
                        emit_block_stereo_avx2::<$mode>(left, right, out, n, $inv);
                    }
                }
            }
        };
    }
    match scale {
        BlockScale::I24 => run!(MODE_SCALED, INV_I24),
        BlockScale::Scaled(inv) => run!(MODE_SCALED, inv),
        BlockScale::I16 => run!(MODE_I16, INV_I16),
        BlockScale::F32Bits => run!(MODE_F32_BITS, 1.0),
    }
}

#[target_feature(enable = "avx512f,avx512vl,avx512dq,avx512bw,avx512vbmi,avx2,fma")]
unsafe fn emit_block_stereo_avx512<const MODE: u8>(
    left: &[i32],
    right: &[i32],
    out: &mut [[f32; 2]],
    n: usize,
    inv: f32,
) {
    let v_scale512 = _mm512_set1_ps(inv);
    let idx_lo = _mm512_setr_epi32(0, 16, 1, 17, 2, 18, 3, 19, 4, 20, 5, 21, 6, 22, 7, 23);
    let idx_hi = _mm512_setr_epi32(8, 24, 9, 25, 10, 26, 11, 27, 12, 28, 13, 29, 14, 30, 15, 31);
    let l_ptr = left.as_ptr();
    let r_ptr = right.as_ptr();
    let o_ptr = out.as_mut_ptr().cast::<f32>();
    let mut i = 0usize;
    while i + 16 <= n {
        // SAFETY: `i + 16 <= n`.
        unsafe {
            let fl = cvt_512::<MODE>(_mm512_loadu_si512(l_ptr.add(i).cast()), v_scale512);
            let fr = cvt_512::<MODE>(_mm512_loadu_si512(r_ptr.add(i).cast()), v_scale512);
            _mm512_storeu_ps(o_ptr.add(i * 2), _mm512_permutex2var_ps(fl, idx_lo, fr));
            _mm512_storeu_ps(
                o_ptr.add(i * 2 + 16),
                _mm512_permutex2var_ps(fl, idx_hi, fr),
            );
        }
        i += 16;
    }
    if i + 8 <= n {
        let v_scale256 = _mm256_set1_ps(inv);
        // SAFETY: `i + 8 <= n`.
        unsafe {
            let fl = cvt_256::<MODE>(_mm256_loadu_si256(l_ptr.add(i).cast()), v_scale256);
            let fr = cvt_256::<MODE>(_mm256_loadu_si256(r_ptr.add(i).cast()), v_scale256);
            let lo = _mm256_unpacklo_ps(fl, fr);
            let hi = _mm256_unpackhi_ps(fl, fr);
            _mm256_storeu_ps(o_ptr.add(i * 2), _mm256_permute2f128_ps::<0x20>(lo, hi));
            _mm256_storeu_ps(o_ptr.add(i * 2 + 8), _mm256_permute2f128_ps::<0x31>(lo, hi));
        }
        i += 8;
    }
    if let (Some(dst), Some(ls), Some(rs)) = (out.get_mut(i..n), left.get(i..n), right.get(i..n)) {
        for (o, (&l, &r)) in dst.iter_mut().zip(ls.iter().zip(rs)) {
            *o = [
                scalar_convert::<MODE>(l, inv),
                scalar_convert::<MODE>(r, inv),
            ];
        }
    }
}

#[target_feature(enable = "avx512f,avx512vl,avx512dq,avx512bw,avx512vbmi,avx2,fma")]
unsafe fn emit_block_mono_avx512<const MODE: u8>(
    left: &[i32],
    out: &mut [[f32; 2]],
    n: usize,
    inv: f32,
) {
    let v_scale512 = _mm512_set1_ps(inv);
    let mono_lo = _mm512_setr_epi32(0, 0, 1, 1, 2, 2, 3, 3, 4, 4, 5, 5, 6, 6, 7, 7);
    let mono_hi = _mm512_setr_epi32(8, 8, 9, 9, 10, 10, 11, 11, 12, 12, 13, 13, 14, 14, 15, 15);
    let l_ptr = left.as_ptr();
    let o_ptr = out.as_mut_ptr().cast::<f32>();
    let mut i = 0usize;
    while i + 16 <= n {
        // SAFETY: `i + 16 <= n`.
        unsafe {
            let vf = cvt_512::<MODE>(_mm512_loadu_si512(l_ptr.add(i).cast()), v_scale512);
            _mm512_storeu_ps(o_ptr.add(i * 2), _mm512_permutexvar_ps(mono_lo, vf));
            _mm512_storeu_ps(o_ptr.add(i * 2 + 16), _mm512_permutexvar_ps(mono_hi, vf));
        }
        i += 16;
    }
    if i + 8 <= n {
        let v_scale256 = _mm256_set1_ps(inv);
        // SAFETY: `i + 8 <= n`.
        unsafe {
            let vf = cvt_256::<MODE>(_mm256_loadu_si256(l_ptr.add(i).cast()), v_scale256);
            let lo = _mm256_unpacklo_ps(vf, vf);
            let hi = _mm256_unpackhi_ps(vf, vf);
            _mm256_storeu_ps(o_ptr.add(i * 2), _mm256_permute2f128_ps::<0x20>(lo, hi));
            _mm256_storeu_ps(o_ptr.add(i * 2 + 8), _mm256_permute2f128_ps::<0x31>(lo, hi));
        }
        i += 8;
    }
    if let (Some(dst), Some(src)) = (out.get_mut(i..n), left.get(i..n)) {
        for (o, &v) in dst.iter_mut().zip(src) {
            let f = scalar_convert::<MODE>(v, inv);
            *o = [f, f];
        }
    }
}

#[target_feature(enable = "avx2")]
unsafe fn emit_block_mono_avx2<const MODE: u8>(
    left: &[i32],
    out: &mut [[f32; 2]],
    n: usize,
    inv: f32,
) {
    let scale = _mm256_set1_ps(inv);
    let l_ptr = left.as_ptr();
    let o_ptr = out.as_mut_ptr().cast::<f32>();
    let mut i = 0usize;
    while i + 8 <= n {
        // SAFETY: `i + 8 <= n`.
        unsafe {
            let vf = cvt_256::<MODE>(_mm256_loadu_si256(l_ptr.add(i).cast()), scale);
            let lo = _mm256_unpacklo_ps(vf, vf);
            let hi = _mm256_unpackhi_ps(vf, vf);
            _mm256_storeu_ps(o_ptr.add(i * 2), _mm256_permute2f128_ps::<0x20>(lo, hi));
            _mm256_storeu_ps(o_ptr.add(i * 2 + 8), _mm256_permute2f128_ps::<0x31>(lo, hi));
        }
        i += 8;
    }
    if let (Some(dst), Some(src)) = (out.get_mut(i..n), left.get(i..n)) {
        for (o, &v) in dst.iter_mut().zip(src) {
            let f = scalar_convert::<MODE>(v, inv);
            *o = [f, f];
        }
    }
}

#[target_feature(enable = "avx2")]
unsafe fn emit_block_stereo_avx2<const MODE: u8>(
    left: &[i32],
    right: &[i32],
    out: &mut [[f32; 2]],
    n: usize,
    inv: f32,
) {
    let scale = _mm256_set1_ps(inv);
    let l_ptr = left.as_ptr();
    let r_ptr = right.as_ptr();
    let o_ptr = out.as_mut_ptr().cast::<f32>();
    let mut i = 0usize;
    while i + 8 <= n {
        // SAFETY: `i + 8 <= n`.
        unsafe {
            let fl = cvt_256::<MODE>(_mm256_loadu_si256(l_ptr.add(i).cast()), scale);
            let fr = cvt_256::<MODE>(_mm256_loadu_si256(r_ptr.add(i).cast()), scale);
            let lo = _mm256_unpacklo_ps(fl, fr);
            let hi = _mm256_unpackhi_ps(fl, fr);
            _mm256_storeu_ps(o_ptr.add(i * 2), _mm256_permute2f128_ps::<0x20>(lo, hi));
            _mm256_storeu_ps(o_ptr.add(i * 2 + 8), _mm256_permute2f128_ps::<0x31>(lo, hi));
        }
        i += 8;
    }
    if let (Some(dst), Some(ls), Some(rs)) = (out.get_mut(i..n), left.get(i..n), right.get(i..n)) {
        for (o, (&l, &r)) in dst.iter_mut().zip(ls.iter().zip(rs)) {
            *o = [
                scalar_convert::<MODE>(l, inv),
                scalar_convert::<MODE>(r, inv),
            ];
        }
    }
}

/// Vectorized decoded-block convert-and-accumulate into stereo `dst`:
/// `dst[i] += [scale.value(l) * gl, scale.value(r) * gr]`.
/// Uses separate multiply then add so results are bit-identical to the scalar
/// decode-then-mix path across all `BlockScale` variants.
#[inline]
pub(crate) fn mix_block(
    scale: BlockScale,
    channels: usize,
    left: &[i32],
    right: &[i32],
    dst: &mut [[f32; 2]],
    gl: f32,
    gr: f32,
) -> bool {
    let tier = simd_tier();
    if tier < 2 {
        return false;
    }
    // SAFETY: `tier` verified AVX2+FMA (`tier >= 2`) or AVX-512 (`tier >= 3`).
    unsafe { dispatch_mix_block(tier >= 3, scale, channels, left, right, dst, [gl, gr]) };
    true
}

/// # Safety
/// Caller must verify AVX2+FMA (and AVX-512F/VL/DQ/BW/VBMI when `avx512` is true).
#[inline]
unsafe fn dispatch_mix_block(
    avx512: bool,
    scale: BlockScale,
    channels: usize,
    left: &[i32],
    right: &[i32],
    dst: &mut [[f32; 2]],
    [gl, gr]: [f32; 2],
) {
    macro_rules! run {
        ($mode:expr, $inv:expr) => {
            // SAFETY: guaranteed by caller's target-feature contract and clamped `n`.
            unsafe {
                if channels == 1 {
                    let n = dst.len().min(left.len());
                    if avx512 {
                        mix_block_mono_avx512::<$mode>(left, dst, n, $inv, gl, gr);
                    } else {
                        mix_block_mono_avx2::<$mode>(left, dst, n, $inv, gl, gr);
                    }
                } else {
                    let n = dst.len().min(left.len()).min(right.len());
                    if avx512 {
                        mix_block_stereo_avx512::<$mode>(left, right, dst, n, $inv, gl, gr);
                    } else {
                        mix_block_stereo_avx2::<$mode>(left, right, dst, n, $inv, gl, gr);
                    }
                }
            }
        };
    }
    match scale {
        BlockScale::I24 => run!(MODE_SCALED, INV_I24),
        BlockScale::Scaled(inv) => run!(MODE_SCALED, inv),
        BlockScale::I16 => run!(MODE_I16, INV_I16),
        BlockScale::F32Bits => run!(MODE_F32_BITS, 1.0),
    }
}

#[target_feature(enable = "avx512f,avx512vl,avx512dq,avx512bw,avx512vbmi,avx2,fma")]
unsafe fn mix_block_stereo_avx512<const MODE: u8>(
    left: &[i32],
    right: &[i32],
    dst: &mut [[f32; 2]],
    n: usize,
    inv: f32,
    gl: f32,
    gr: f32,
) {
    let v_scale512 = _mm512_set1_ps(inv);
    let vg512 = _mm512_setr_ps(
        gl, gr, gl, gr, gl, gr, gl, gr, gl, gr, gl, gr, gl, gr, gl, gr,
    );
    let idx_lo = _mm512_setr_epi32(0, 16, 1, 17, 2, 18, 3, 19, 4, 20, 5, 21, 6, 22, 7, 23);
    let idx_hi = _mm512_setr_epi32(8, 24, 9, 25, 10, 26, 11, 27, 12, 28, 13, 29, 14, 30, 15, 31);
    let l_ptr = left.as_ptr();
    let r_ptr = right.as_ptr();
    let d_ptr = dst.as_mut_ptr().cast::<f32>();
    let mut i = 0usize;
    while i + 16 <= n {
        // SAFETY: `i + 16 <= n`.
        unsafe {
            let fl = cvt_512::<MODE>(_mm512_loadu_si512(l_ptr.add(i).cast()), v_scale512);
            let fr = cvt_512::<MODE>(_mm512_loadu_si512(r_ptr.add(i).cast()), v_scale512);
            let s0 = _mm512_permutex2var_ps(fl, idx_lo, fr);
            let s1 = _mm512_permutex2var_ps(fl, idx_hi, fr);
            let d0 = _mm512_loadu_ps(d_ptr.add(i * 2));
            let d1 = _mm512_loadu_ps(d_ptr.add(i * 2 + 16));
            _mm512_storeu_ps(
                d_ptr.add(i * 2),
                _mm512_add_ps(d0, _mm512_mul_ps(s0, vg512)),
            );
            _mm512_storeu_ps(
                d_ptr.add(i * 2 + 16),
                _mm512_add_ps(d1, _mm512_mul_ps(s1, vg512)),
            );
        }
        i += 16;
    }
    if i + 8 <= n {
        let v_scale256 = _mm256_set1_ps(inv);
        let vg256 = _mm512_castps512_ps256(vg512);
        // SAFETY: `i + 8 <= n`.
        unsafe {
            let fl = cvt_256::<MODE>(_mm256_loadu_si256(l_ptr.add(i).cast()), v_scale256);
            let fr = cvt_256::<MODE>(_mm256_loadu_si256(r_ptr.add(i).cast()), v_scale256);
            let lo = _mm256_unpacklo_ps(fl, fr);
            let hi = _mm256_unpackhi_ps(fl, fr);
            let s0 = _mm256_permute2f128_ps::<0x20>(lo, hi);
            let s1 = _mm256_permute2f128_ps::<0x31>(lo, hi);
            let d0 = _mm256_loadu_ps(d_ptr.add(i * 2));
            let d1 = _mm256_loadu_ps(d_ptr.add(i * 2 + 8));
            _mm256_storeu_ps(
                d_ptr.add(i * 2),
                _mm256_add_ps(d0, _mm256_mul_ps(s0, vg256)),
            );
            _mm256_storeu_ps(
                d_ptr.add(i * 2 + 8),
                _mm256_add_ps(d1, _mm256_mul_ps(s1, vg256)),
            );
        }
        i += 8;
    }
    if let (Some(rem_d), Some(ls), Some(rs)) = (dst.get_mut(i..n), left.get(i..n), right.get(i..n))
    {
        for (o, (&l, &r)) in rem_d.iter_mut().zip(ls.iter().zip(rs)) {
            o[0] += scalar_convert::<MODE>(l, inv) * gl;
            o[1] += scalar_convert::<MODE>(r, inv) * gr;
        }
    }
}

#[target_feature(enable = "avx512f,avx512vl,avx512dq,avx512bw,avx512vbmi,avx2,fma")]
unsafe fn mix_block_mono_avx512<const MODE: u8>(
    left: &[i32],
    dst: &mut [[f32; 2]],
    n: usize,
    inv: f32,
    gl: f32,
    gr: f32,
) {
    let v_scale512 = _mm512_set1_ps(inv);
    let vg512 = _mm512_setr_ps(
        gl, gr, gl, gr, gl, gr, gl, gr, gl, gr, gl, gr, gl, gr, gl, gr,
    );
    let mono_lo = _mm512_setr_epi32(0, 0, 1, 1, 2, 2, 3, 3, 4, 4, 5, 5, 6, 6, 7, 7);
    let mono_hi = _mm512_setr_epi32(8, 8, 9, 9, 10, 10, 11, 11, 12, 12, 13, 13, 14, 14, 15, 15);
    let l_ptr = left.as_ptr();
    let d_ptr = dst.as_mut_ptr().cast::<f32>();
    let mut i = 0usize;
    while i + 16 <= n {
        // SAFETY: `i + 16 <= n`.
        unsafe {
            let vf = cvt_512::<MODE>(_mm512_loadu_si512(l_ptr.add(i).cast()), v_scale512);
            let s0 = _mm512_permutexvar_ps(mono_lo, vf);
            let s1 = _mm512_permutexvar_ps(mono_hi, vf);
            let d0 = _mm512_loadu_ps(d_ptr.add(i * 2));
            let d1 = _mm512_loadu_ps(d_ptr.add(i * 2 + 16));
            _mm512_storeu_ps(
                d_ptr.add(i * 2),
                _mm512_add_ps(d0, _mm512_mul_ps(s0, vg512)),
            );
            _mm512_storeu_ps(
                d_ptr.add(i * 2 + 16),
                _mm512_add_ps(d1, _mm512_mul_ps(s1, vg512)),
            );
        }
        i += 16;
    }
    if i + 8 <= n {
        let v_scale256 = _mm256_set1_ps(inv);
        let vg256 = _mm512_castps512_ps256(vg512);
        // SAFETY: `i + 8 <= n`.
        unsafe {
            let vf = cvt_256::<MODE>(_mm256_loadu_si256(l_ptr.add(i).cast()), v_scale256);
            let lo = _mm256_unpacklo_ps(vf, vf);
            let hi = _mm256_unpackhi_ps(vf, vf);
            let s0 = _mm256_permute2f128_ps::<0x20>(lo, hi);
            let s1 = _mm256_permute2f128_ps::<0x31>(lo, hi);
            let d0 = _mm256_loadu_ps(d_ptr.add(i * 2));
            let d1 = _mm256_loadu_ps(d_ptr.add(i * 2 + 8));
            _mm256_storeu_ps(
                d_ptr.add(i * 2),
                _mm256_add_ps(d0, _mm256_mul_ps(s0, vg256)),
            );
            _mm256_storeu_ps(
                d_ptr.add(i * 2 + 8),
                _mm256_add_ps(d1, _mm256_mul_ps(s1, vg256)),
            );
        }
        i += 8;
    }
    if let (Some(rem_d), Some(src)) = (dst.get_mut(i..n), left.get(i..n)) {
        for (o, &v) in rem_d.iter_mut().zip(src) {
            let f = scalar_convert::<MODE>(v, inv);
            o[0] += f * gl;
            o[1] += f * gr;
        }
    }
}

#[target_feature(enable = "avx2")]
unsafe fn mix_block_stereo_avx2<const MODE: u8>(
    left: &[i32],
    right: &[i32],
    dst: &mut [[f32; 2]],
    n: usize,
    inv: f32,
    gl: f32,
    gr: f32,
) {
    let scale = _mm256_set1_ps(inv);
    let vg = _mm256_setr_ps(gl, gr, gl, gr, gl, gr, gl, gr);
    let l_ptr = left.as_ptr();
    let r_ptr = right.as_ptr();
    let d_ptr = dst.as_mut_ptr().cast::<f32>();
    let mut i = 0usize;
    while i + 8 <= n {
        // SAFETY: `i + 8 <= n`.
        unsafe {
            let fl = cvt_256::<MODE>(_mm256_loadu_si256(l_ptr.add(i).cast()), scale);
            let fr = cvt_256::<MODE>(_mm256_loadu_si256(r_ptr.add(i).cast()), scale);
            let lo = _mm256_unpacklo_ps(fl, fr);
            let hi = _mm256_unpackhi_ps(fl, fr);
            let s0 = _mm256_permute2f128_ps::<0x20>(lo, hi);
            let s1 = _mm256_permute2f128_ps::<0x31>(lo, hi);
            let d0 = _mm256_loadu_ps(d_ptr.add(i * 2));
            let d1 = _mm256_loadu_ps(d_ptr.add(i * 2 + 8));
            _mm256_storeu_ps(d_ptr.add(i * 2), _mm256_add_ps(d0, _mm256_mul_ps(s0, vg)));
            _mm256_storeu_ps(
                d_ptr.add(i * 2 + 8),
                _mm256_add_ps(d1, _mm256_mul_ps(s1, vg)),
            );
        }
        i += 8;
    }
    if let (Some(rem_d), Some(ls), Some(rs)) = (dst.get_mut(i..n), left.get(i..n), right.get(i..n))
    {
        for (o, (&l, &r)) in rem_d.iter_mut().zip(ls.iter().zip(rs)) {
            o[0] += scalar_convert::<MODE>(l, inv) * gl;
            o[1] += scalar_convert::<MODE>(r, inv) * gr;
        }
    }
}

#[target_feature(enable = "avx2")]
unsafe fn mix_block_mono_avx2<const MODE: u8>(
    left: &[i32],
    dst: &mut [[f32; 2]],
    n: usize,
    inv: f32,
    gl: f32,
    gr: f32,
) {
    let scale = _mm256_set1_ps(inv);
    let vg = _mm256_setr_ps(gl, gr, gl, gr, gl, gr, gl, gr);
    let l_ptr = left.as_ptr();
    let d_ptr = dst.as_mut_ptr().cast::<f32>();
    let mut i = 0usize;
    while i + 8 <= n {
        // SAFETY: `i + 8 <= n`.
        unsafe {
            let vf = cvt_256::<MODE>(_mm256_loadu_si256(l_ptr.add(i).cast()), scale);
            let lo = _mm256_unpacklo_ps(vf, vf);
            let hi = _mm256_unpackhi_ps(vf, vf);
            let s0 = _mm256_permute2f128_ps::<0x20>(lo, hi);
            let s1 = _mm256_permute2f128_ps::<0x31>(lo, hi);
            let d0 = _mm256_loadu_ps(d_ptr.add(i * 2));
            let d1 = _mm256_loadu_ps(d_ptr.add(i * 2 + 8));
            _mm256_storeu_ps(d_ptr.add(i * 2), _mm256_add_ps(d0, _mm256_mul_ps(s0, vg)));
            _mm256_storeu_ps(
                d_ptr.add(i * 2 + 8),
                _mm256_add_ps(d1, _mm256_mul_ps(s1, vg)),
            );
        }
        i += 8;
    }
    if let (Some(rem_d), Some(src)) = (dst.get_mut(i..n), left.get(i..n)) {
        for (o, &v) in rem_d.iter_mut().zip(src) {
            let f = scalar_convert::<MODE>(v, inv);
            o[0] += f * gl;
            o[1] += f * gr;
        }
    }
}

/// Vectorized interleaved `I16` stereo PCM decode-and-accumulate:
/// `dst[i] += [l_i * INV_I16 * gl, r_i * INV_I16 * gr]`.
#[inline]
pub(crate) fn mix_pcm_i16_stereo(src: &[u8], dst: &mut [[f32; 2]], gl: f32, gr: f32) -> bool {
    let tier = simd_tier();
    if tier < 2 {
        return false;
    }
    let n = dst.len().min(src.len() / 4);
    // SAFETY: `tier` verified AVX2+FMA (`>= 2`) or AVX-512 (`>= 3`); `src.len() >= n * 4`, `dst.len() >= n`.
    unsafe {
        if tier >= 3 {
            mix_pcm_i16_stereo_avx512(src, dst, n, gl, gr);
        } else {
            mix_pcm_i16_stereo_avx2(src, dst, n, gl, gr);
        }
    }
    true
}

#[target_feature(enable = "avx512f,avx512vl,avx512dq,avx512bw,avx512vbmi,avx2,fma")]
unsafe fn mix_pcm_i16_stereo_avx512(src: &[u8], dst: &mut [[f32; 2]], n: usize, gl: f32, gr: f32) {
    let inv = _mm512_set1_ps(INV_I16);
    let vg = _mm512_setr_ps(
        gl, gr, gl, gr, gl, gr, gl, gr, gl, gr, gl, gr, gl, gr, gl, gr,
    );
    let s_ptr = src.as_ptr();
    let d_ptr = dst.as_mut_ptr().cast::<f32>();
    let mut i = 0usize;
    while i + 8 <= n {
        // SAFETY: `i + 8 <= n` => 32 bytes in `src`, 16 floats in `dst`.
        unsafe {
            let raw = _mm256_loadu_si256(s_ptr.add(i * 4).cast::<__m256i>());
            let f = _mm512_mul_ps(_mm512_cvtepi32_ps(_mm512_cvtepi16_epi32(raw)), inv);
            let d = _mm512_loadu_ps(d_ptr.add(i * 2));
            _mm512_storeu_ps(d_ptr.add(i * 2), _mm512_fmadd_ps(f, vg, d));
        }
        i += 8;
    }
    if i + 4 <= n {
        let inv256 = _mm256_set1_ps(INV_I16);
        let vg256 = _mm512_castps512_ps256(vg);
        // SAFETY: `i + 4 <= n` => 16 bytes in `src`, 8 floats in `dst`.
        unsafe {
            let b0 = _mm_loadu_si128(s_ptr.add(i * 4).cast::<__m128i>());
            let f0 = _mm256_mul_ps(_mm256_cvtepi32_ps(_mm256_cvtepi16_epi32(b0)), inv256);
            let d0 = _mm256_loadu_ps(d_ptr.add(i * 2));
            _mm256_storeu_ps(d_ptr.add(i * 2), _mm256_fmadd_ps(f0, vg256, d0));
        }
        i += 4;
    }
    mix_pcm_i16_stereo_tail(src, dst, i, n, gl, gr);
}

#[target_feature(enable = "avx2,fma")]
unsafe fn mix_pcm_i16_stereo_avx2(src: &[u8], dst: &mut [[f32; 2]], n: usize, gl: f32, gr: f32) {
    let inv = _mm256_set1_ps(INV_I16);
    let vg = _mm256_setr_ps(gl, gr, gl, gr, gl, gr, gl, gr);
    let s_ptr = src.as_ptr();
    let d_ptr = dst.as_mut_ptr().cast::<f32>();
    let mut i = 0usize;
    while i + 8 <= n {
        // SAFETY: `i + 8 <= n` => 32 bytes in `src`, 16 floats in `dst`.
        unsafe {
            let b0 = _mm_loadu_si128(s_ptr.add(i * 4).cast::<__m128i>());
            let b1 = _mm_loadu_si128(s_ptr.add(i * 4 + 16).cast::<__m128i>());
            let f0 = _mm256_mul_ps(_mm256_cvtepi32_ps(_mm256_cvtepi16_epi32(b0)), inv);
            let f1 = _mm256_mul_ps(_mm256_cvtepi32_ps(_mm256_cvtepi16_epi32(b1)), inv);
            let d0 = _mm256_loadu_ps(d_ptr.add(i * 2));
            let d1 = _mm256_loadu_ps(d_ptr.add(i * 2 + 8));
            _mm256_storeu_ps(d_ptr.add(i * 2), _mm256_fmadd_ps(f0, vg, d0));
            _mm256_storeu_ps(d_ptr.add(i * 2 + 8), _mm256_fmadd_ps(f1, vg, d1));
        }
        i += 8;
    }
    if i + 4 <= n {
        // SAFETY: `i + 4 <= n` => 16 bytes in `src`, 8 floats in `dst`.
        unsafe {
            let b0 = _mm_loadu_si128(s_ptr.add(i * 4).cast::<__m128i>());
            let f0 = _mm256_mul_ps(_mm256_cvtepi32_ps(_mm256_cvtepi16_epi32(b0)), inv);
            let d0 = _mm256_loadu_ps(d_ptr.add(i * 2));
            _mm256_storeu_ps(d_ptr.add(i * 2), _mm256_fmadd_ps(f0, vg, d0));
        }
        i += 4;
    }
    mix_pcm_i16_stereo_tail(src, dst, i, n, gl, gr);
}

#[inline(always)]
fn mix_pcm_i16_stereo_tail(
    src: &[u8],
    dst: &mut [[f32; 2]],
    start: usize,
    n: usize,
    gl: f32,
    gr: f32,
) {
    if let (Some(rem_d), Some(rem_s)) = (dst.get_mut(start..n), src.get(start * 4..n * 4)) {
        let (c, _) = rem_s.as_chunks::<4>();
        for (d, &[a, b, c0, d0]) in rem_d.iter_mut().zip(c) {
            let l = f32::from(i16::from_le_bytes([a, b])) * INV_I16;
            let r = f32::from(i16::from_le_bytes([c0, d0])) * INV_I16;
            d[0] = l.mul_add(gl, d[0]);
            d[1] = r.mul_add(gr, d[1]);
        }
    }
}

/// Vectorized mono `I16` PCM decode-and-accumulate:
/// `dst[i] += [v_i * INV_I16 * gl, v_i * INV_I16 * gr]`.
#[inline]
pub(crate) fn mix_pcm_i16_mono(src: &[u8], dst: &mut [[f32; 2]], gl: f32, gr: f32) -> bool {
    let tier = simd_tier();
    if tier < 2 {
        return false;
    }
    let n = dst.len().min(src.len() / 2);
    // SAFETY: `tier` verified AVX2+FMA (`>= 2`) or AVX-512 (`>= 3`); `src.len() >= n * 2`, `dst.len() >= n`.
    unsafe {
        if tier >= 3 {
            mix_pcm_i16_mono_avx512(src, dst, n, gl, gr);
        } else {
            mix_pcm_i16_mono_avx2(src, dst, n, gl, gr);
        }
    }
    true
}

#[target_feature(enable = "avx512f,avx512vl,avx512dq,avx512bw,avx512vbmi,avx2,fma")]
unsafe fn mix_pcm_i16_mono_avx512(src: &[u8], dst: &mut [[f32; 2]], n: usize, gl: f32, gr: f32) {
    let inv = _mm512_set1_ps(INV_I16);
    let vg = _mm512_setr_ps(
        gl, gr, gl, gr, gl, gr, gl, gr, gl, gr, gl, gr, gl, gr, gl, gr,
    );
    let mono_lo = _mm512_setr_epi32(0, 0, 1, 1, 2, 2, 3, 3, 4, 4, 5, 5, 6, 6, 7, 7);
    let mono_hi = _mm512_setr_epi32(8, 8, 9, 9, 10, 10, 11, 11, 12, 12, 13, 13, 14, 14, 15, 15);
    let s_ptr = src.as_ptr();
    let d_ptr = dst.as_mut_ptr().cast::<f32>();
    let mut i = 0usize;
    while i + 16 <= n {
        // SAFETY: `i + 16 <= n` => 32 bytes in `src`, 32 floats in `dst`.
        unsafe {
            let b = _mm256_loadu_si256(s_ptr.add(i * 2).cast::<__m256i>());
            let vf = _mm512_mul_ps(_mm512_cvtepi32_ps(_mm512_cvtepi16_epi32(b)), inv);
            let s0 = _mm512_permutexvar_ps(mono_lo, vf);
            let s1 = _mm512_permutexvar_ps(mono_hi, vf);
            let d0 = _mm512_loadu_ps(d_ptr.add(i * 2));
            let d1 = _mm512_loadu_ps(d_ptr.add(i * 2 + 16));
            _mm512_storeu_ps(d_ptr.add(i * 2), _mm512_fmadd_ps(s0, vg, d0));
            _mm512_storeu_ps(d_ptr.add(i * 2 + 16), _mm512_fmadd_ps(s1, vg, d1));
        }
        i += 16;
    }
    if i + 8 <= n {
        let inv256 = _mm256_set1_ps(INV_I16);
        let vg256 = _mm512_castps512_ps256(vg);
        // SAFETY: `i + 8 <= n` => 16 bytes in `src`, 16 floats in `dst`.
        unsafe {
            let b = _mm_loadu_si128(s_ptr.add(i * 2).cast::<__m128i>());
            let vf = _mm256_mul_ps(_mm256_cvtepi32_ps(_mm256_cvtepi16_epi32(b)), inv256);
            let lo = _mm256_unpacklo_ps(vf, vf);
            let hi = _mm256_unpackhi_ps(vf, vf);
            let s0 = _mm256_permute2f128_ps::<0x20>(lo, hi);
            let s1 = _mm256_permute2f128_ps::<0x31>(lo, hi);
            let d0 = _mm256_loadu_ps(d_ptr.add(i * 2));
            let d1 = _mm256_loadu_ps(d_ptr.add(i * 2 + 8));
            _mm256_storeu_ps(d_ptr.add(i * 2), _mm256_fmadd_ps(s0, vg256, d0));
            _mm256_storeu_ps(d_ptr.add(i * 2 + 8), _mm256_fmadd_ps(s1, vg256, d1));
        }
        i += 8;
    }
    mix_pcm_i16_mono_tail(src, dst, i, n, gl, gr);
}

#[target_feature(enable = "avx2,fma")]
unsafe fn mix_pcm_i16_mono_avx2(src: &[u8], dst: &mut [[f32; 2]], n: usize, gl: f32, gr: f32) {
    let inv = _mm256_set1_ps(INV_I16);
    let vg = _mm256_setr_ps(gl, gr, gl, gr, gl, gr, gl, gr);
    let s_ptr = src.as_ptr();
    let d_ptr = dst.as_mut_ptr().cast::<f32>();
    let mut i = 0usize;
    while i + 8 <= n {
        // SAFETY: `i + 8 <= n` => 16 bytes in `src`, 16 floats in `dst`.
        unsafe {
            let b = _mm_loadu_si128(s_ptr.add(i * 2).cast::<__m128i>());
            let vf = _mm256_mul_ps(_mm256_cvtepi32_ps(_mm256_cvtepi16_epi32(b)), inv);
            let lo = _mm256_unpacklo_ps(vf, vf);
            let hi = _mm256_unpackhi_ps(vf, vf);
            let s0 = _mm256_permute2f128_ps::<0x20>(lo, hi);
            let s1 = _mm256_permute2f128_ps::<0x31>(lo, hi);
            let d0 = _mm256_loadu_ps(d_ptr.add(i * 2));
            let d1 = _mm256_loadu_ps(d_ptr.add(i * 2 + 8));
            _mm256_storeu_ps(d_ptr.add(i * 2), _mm256_fmadd_ps(s0, vg, d0));
            _mm256_storeu_ps(d_ptr.add(i * 2 + 8), _mm256_fmadd_ps(s1, vg, d1));
        }
        i += 8;
    }
    mix_pcm_i16_mono_tail(src, dst, i, n, gl, gr);
}

#[inline(always)]
fn mix_pcm_i16_mono_tail(
    src: &[u8],
    dst: &mut [[f32; 2]],
    start: usize,
    n: usize,
    gl: f32,
    gr: f32,
) {
    if let (Some(rem_d), Some(rem_s)) = (dst.get_mut(start..n), src.get(start * 2..n * 2)) {
        let (c, _) = rem_s.as_chunks::<2>();
        for (d, &b) in rem_d.iter_mut().zip(c) {
            let v = f32::from(i16::from_le_bytes(b)) * INV_I16;
            d[0] = v.mul_add(gl, d[0]);
            d[1] = v.mul_add(gr, d[1]);
        }
    }
}

/// Vectorized interleaved `I24` stereo PCM decode-and-accumulate.
#[inline]
pub(crate) fn mix_pcm_i24_stereo(src: &[u8], dst: &mut [[f32; 2]], gl: f32, gr: f32) -> bool {
    let tier = simd_tier();
    if tier < 2 {
        return false;
    }
    let n = dst.len().min(src.len() / 6);
    // SAFETY: `tier` verified AVX2+FMA (`>= 2`) or AVX-512 (`>= 3`); `src.len() >= n * 6`, `dst.len() >= n`.
    unsafe {
        if tier >= 3 {
            mix_pcm_i24_stereo_avx512(src, dst, n, gl, gr);
        } else {
            mix_pcm_i24_stereo_avx2(src, dst, n, gl, gr);
        }
    }
    true
}

#[target_feature(enable = "avx512f,avx512vl,avx512dq,avx512bw,avx512vbmi,avx2,fma")]
unsafe fn mix_pcm_i24_stereo_avx512(src: &[u8], dst: &mut [[f32; 2]], n: usize, gl: f32, gr: f32) {
    let perm512 = unsafe { _mm512_loadu_si512(PERM_I24_512.as_ptr().cast()) };
    let v_scale = _mm512_set1_ps(INV_I24_SHIFT8);
    let vg = _mm512_setr_ps(
        gl, gr, gl, gr, gl, gr, gl, gr, gl, gr, gl, gr, gl, gr, gl, gr,
    );
    let s_ptr = src.as_ptr();
    let d_ptr = dst.as_mut_ptr().cast::<f32>();
    let mut i = 0usize;
    // 11 stereo frames = 66 bytes >= 64 bytes -> zero over-read.
    while i + 11 <= n {
        // SAFETY: `i + 11 <= n` guarantees `s_ptr[i*6..i*6+64]` and `d_ptr[i*2..i*2+16]` are in bounds.
        unsafe {
            let raw = _mm512_loadu_si512(s_ptr.add(i * 6).cast());
            let i32s = _mm512_maskz_permutexvar_epi8(MASK_I24_512, perm512, raw);
            let f = _mm512_mul_ps(_mm512_cvtepi32_ps(i32s), v_scale);
            let d = _mm512_loadu_ps(d_ptr.add(i * 2));
            _mm512_storeu_ps(d_ptr.add(i * 2), _mm512_fmadd_ps(f, vg, d));
        }
        i += 8;
    }
    if i + 8 <= n {
        // SAFETY: hardware byte-masked load reads only bytes `0..48` (`8 * 6 = 48`).
        unsafe {
            let raw = _mm512_maskz_loadu_epi8(0x0000_ffff_ffff_ffff, s_ptr.add(i * 6).cast());
            let i32s = _mm512_maskz_permutexvar_epi8(MASK_I24_512, perm512, raw);
            let f = _mm512_mul_ps(_mm512_cvtepi32_ps(i32s), v_scale);
            let d = _mm512_loadu_ps(d_ptr.add(i * 2));
            _mm512_storeu_ps(d_ptr.add(i * 2), _mm512_fmadd_ps(f, vg, d));
        }
        i += 8;
    }
    if i + 4 <= n {
        let shuf256 = unsafe { shuf_i24_256() };
        let v_scale256 = _mm256_set1_ps(INV_I24_SHIFT8);
        let vg256 = _mm512_castps512_ps256(vg);
        // SAFETY: `i + 4 <= n` => 24 bytes in `src`, 8 floats in `dst`.
        unsafe {
            let p = s_ptr.add(i * 6);
            let raw = _mm256_set_m128i(
                _mm_loadu_si128(p.add(8).cast::<__m128i>()),
                _mm_loadu_si128(p.cast::<__m128i>()),
            );
            let f = _mm256_mul_ps(
                _mm256_cvtepi32_ps(_mm256_shuffle_epi8(raw, shuf256)),
                v_scale256,
            );
            let d = _mm256_loadu_ps(d_ptr.add(i * 2));
            _mm256_storeu_ps(d_ptr.add(i * 2), _mm256_fmadd_ps(f, vg256, d));
        }
        i += 4;
    }
    mix_pcm_i24_stereo_tail(src, dst, i, n, gl, gr);
}

#[target_feature(enable = "avx2,fma")]
unsafe fn mix_pcm_i24_stereo_avx2(src: &[u8], dst: &mut [[f32; 2]], n: usize, gl: f32, gr: f32) {
    let shuf256 = unsafe { shuf_i24_256() };
    let v_scale = _mm256_set1_ps(INV_I24_SHIFT8);
    let vg = _mm256_setr_ps(gl, gr, gl, gr, gl, gr, gl, gr);
    let s_ptr = src.as_ptr();
    let d_ptr = dst.as_mut_ptr().cast::<f32>();
    let mut i = 0usize;
    while i + 4 <= n {
        // SAFETY: `i + 4 <= n` => 24 bytes in `src`, 8 floats in `dst`.
        unsafe {
            let p = s_ptr.add(i * 6);
            let raw = _mm256_set_m128i(
                _mm_loadu_si128(p.add(8).cast::<__m128i>()),
                _mm_loadu_si128(p.cast::<__m128i>()),
            );
            let f = _mm256_mul_ps(
                _mm256_cvtepi32_ps(_mm256_shuffle_epi8(raw, shuf256)),
                v_scale,
            );
            let d = _mm256_loadu_ps(d_ptr.add(i * 2));
            _mm256_storeu_ps(d_ptr.add(i * 2), _mm256_fmadd_ps(f, vg, d));
        }
        i += 4;
    }
    mix_pcm_i24_stereo_tail(src, dst, i, n, gl, gr);
}

#[inline(always)]
fn mix_pcm_i24_stereo_tail(
    src: &[u8],
    dst: &mut [[f32; 2]],
    start: usize,
    n: usize,
    gl: f32,
    gr: f32,
) {
    if let (Some(rem_d), Some(rem_s)) = (dst.get_mut(start..n), src.get(start * 6..n * 6)) {
        let (c, _) = rem_s.as_chunks::<6>();
        for (d, &[a0, b0, c0, a1, b1, c1]) in rem_d.iter_mut().zip(c) {
            let l = (i32::from_le_bytes([0, a0, b0, c0]) >> 8) as f32 * INV_I24;
            let r = (i32::from_le_bytes([0, a1, b1, c1]) >> 8) as f32 * INV_I24;
            d[0] = l.mul_add(gl, d[0]);
            d[1] = r.mul_add(gr, d[1]);
        }
    }
}

/// Vectorized mono `I24` PCM decode-and-accumulate.
#[inline]
pub(crate) fn mix_pcm_i24_mono(src: &[u8], dst: &mut [[f32; 2]], gl: f32, gr: f32) -> bool {
    let tier = simd_tier();
    if tier < 2 {
        return false;
    }
    let n = dst.len().min(src.len() / 3);
    // SAFETY: `tier` verified AVX2+FMA (`>= 2`) or AVX-512 (`>= 3`); `src.len() >= n * 3`, `dst.len() >= n`.
    unsafe {
        if tier >= 3 {
            mix_pcm_i24_mono_avx512(src, dst, n, gl, gr);
        } else {
            mix_pcm_i24_mono_avx2(src, dst, n, gl, gr);
        }
    }
    true
}

#[target_feature(enable = "avx512f,avx512vl,avx512dq,avx512bw,avx512vbmi,avx2,fma")]
unsafe fn mix_pcm_i24_mono_avx512(src: &[u8], dst: &mut [[f32; 2]], n: usize, gl: f32, gr: f32) {
    let perm512 = unsafe { _mm512_loadu_si512(PERM_I24_512.as_ptr().cast()) };
    let v_scale = _mm512_set1_ps(INV_I24_SHIFT8);
    let vg = _mm512_setr_ps(
        gl, gr, gl, gr, gl, gr, gl, gr, gl, gr, gl, gr, gl, gr, gl, gr,
    );
    let mono_lo = _mm512_setr_epi32(0, 0, 1, 1, 2, 2, 3, 3, 4, 4, 5, 5, 6, 6, 7, 7);
    let mono_hi = _mm512_setr_epi32(8, 8, 9, 9, 10, 10, 11, 11, 12, 12, 13, 13, 14, 14, 15, 15);
    let s_ptr = src.as_ptr();
    let d_ptr = dst.as_mut_ptr().cast::<f32>();
    let mut i = 0usize;
    // 22 mono frames = 66 bytes >= 64 bytes -> zero over-read.
    while i + 22 <= n {
        // SAFETY: `i + 22 <= n` guarantees `s_ptr[i*3..i*3+64]` and `d_ptr[i*2..i*2+32]` are in bounds.
        unsafe {
            let raw = _mm512_loadu_si512(s_ptr.add(i * 3).cast());
            let vf = _mm512_mul_ps(
                _mm512_cvtepi32_ps(_mm512_maskz_permutexvar_epi8(MASK_I24_512, perm512, raw)),
                v_scale,
            );
            let s0 = _mm512_permutexvar_ps(mono_lo, vf);
            let s1 = _mm512_permutexvar_ps(mono_hi, vf);
            let d0 = _mm512_loadu_ps(d_ptr.add(i * 2));
            let d1 = _mm512_loadu_ps(d_ptr.add(i * 2 + 16));
            _mm512_storeu_ps(d_ptr.add(i * 2), _mm512_fmadd_ps(s0, vg, d0));
            _mm512_storeu_ps(d_ptr.add(i * 2 + 16), _mm512_fmadd_ps(s1, vg, d1));
        }
        i += 16;
    }
    if i + 16 <= n {
        // SAFETY: hardware byte-masked load reads only bytes `0..48` (`16 * 3 = 48`).
        unsafe {
            let raw = _mm512_maskz_loadu_epi8(0x0000_ffff_ffff_ffff, s_ptr.add(i * 3).cast());
            let vf = _mm512_mul_ps(
                _mm512_cvtepi32_ps(_mm512_maskz_permutexvar_epi8(MASK_I24_512, perm512, raw)),
                v_scale,
            );
            let s0 = _mm512_permutexvar_ps(mono_lo, vf);
            let s1 = _mm512_permutexvar_ps(mono_hi, vf);
            let d0 = _mm512_loadu_ps(d_ptr.add(i * 2));
            let d1 = _mm512_loadu_ps(d_ptr.add(i * 2 + 16));
            _mm512_storeu_ps(d_ptr.add(i * 2), _mm512_fmadd_ps(s0, vg, d0));
            _mm512_storeu_ps(d_ptr.add(i * 2 + 16), _mm512_fmadd_ps(s1, vg, d1));
        }
        i += 16;
    }
    if i + 8 <= n {
        let shuf256 = unsafe { shuf_i24_256() };
        let v_scale256 = _mm256_set1_ps(INV_I24_SHIFT8);
        let vg256 = _mm512_castps512_ps256(vg);
        // SAFETY: `i + 8 <= n` => 24 bytes in `src`, 16 floats in `dst`.
        unsafe {
            let p = s_ptr.add(i * 3);
            let raw = _mm256_set_m128i(
                _mm_loadu_si128(p.add(8).cast::<__m128i>()),
                _mm_loadu_si128(p.cast::<__m128i>()),
            );
            let vf = _mm256_mul_ps(
                _mm256_cvtepi32_ps(_mm256_shuffle_epi8(raw, shuf256)),
                v_scale256,
            );
            let lo = _mm256_unpacklo_ps(vf, vf);
            let hi = _mm256_unpackhi_ps(vf, vf);
            let s0 = _mm256_permute2f128_ps::<0x20>(lo, hi);
            let s1 = _mm256_permute2f128_ps::<0x31>(lo, hi);
            let d0 = _mm256_loadu_ps(d_ptr.add(i * 2));
            let d1 = _mm256_loadu_ps(d_ptr.add(i * 2 + 8));
            _mm256_storeu_ps(d_ptr.add(i * 2), _mm256_fmadd_ps(s0, vg256, d0));
            _mm256_storeu_ps(d_ptr.add(i * 2 + 8), _mm256_fmadd_ps(s1, vg256, d1));
        }
        i += 8;
    }
    mix_pcm_i24_mono_tail(src, dst, i, n, gl, gr);
}

#[target_feature(enable = "avx2,fma")]
unsafe fn mix_pcm_i24_mono_avx2(src: &[u8], dst: &mut [[f32; 2]], n: usize, gl: f32, gr: f32) {
    let shuf256 = unsafe { shuf_i24_256() };
    let v_scale = _mm256_set1_ps(INV_I24_SHIFT8);
    let vg = _mm256_setr_ps(gl, gr, gl, gr, gl, gr, gl, gr);
    let s_ptr = src.as_ptr();
    let d_ptr = dst.as_mut_ptr().cast::<f32>();
    let mut i = 0usize;
    while i + 8 <= n {
        // SAFETY: `i + 8 <= n` => 24 bytes in `src`, 16 floats in `dst`.
        unsafe {
            let p = s_ptr.add(i * 3);
            let raw = _mm256_set_m128i(
                _mm_loadu_si128(p.add(8).cast::<__m128i>()),
                _mm_loadu_si128(p.cast::<__m128i>()),
            );
            let vf = _mm256_mul_ps(
                _mm256_cvtepi32_ps(_mm256_shuffle_epi8(raw, shuf256)),
                v_scale,
            );
            let lo = _mm256_unpacklo_ps(vf, vf);
            let hi = _mm256_unpackhi_ps(vf, vf);
            let s0 = _mm256_permute2f128_ps::<0x20>(lo, hi);
            let s1 = _mm256_permute2f128_ps::<0x31>(lo, hi);
            let d0 = _mm256_loadu_ps(d_ptr.add(i * 2));
            let d1 = _mm256_loadu_ps(d_ptr.add(i * 2 + 8));
            _mm256_storeu_ps(d_ptr.add(i * 2), _mm256_fmadd_ps(s0, vg, d0));
            _mm256_storeu_ps(d_ptr.add(i * 2 + 8), _mm256_fmadd_ps(s1, vg, d1));
        }
        i += 8;
    }
    mix_pcm_i24_mono_tail(src, dst, i, n, gl, gr);
}

#[inline(always)]
fn mix_pcm_i24_mono_tail(
    src: &[u8],
    dst: &mut [[f32; 2]],
    start: usize,
    n: usize,
    gl: f32,
    gr: f32,
) {
    if let (Some(rem_d), Some(rem_s)) = (dst.get_mut(start..n), src.get(start * 3..n * 3)) {
        let (c, _) = rem_s.as_chunks::<3>();
        for (d, &[a, b, c0]) in rem_d.iter_mut().zip(c) {
            let v = (i32::from_le_bytes([0, a, b, c0]) >> 8) as f32 * INV_I24;
            d[0] = v.mul_add(gl, d[0]);
            d[1] = v.mul_add(gr, d[1]);
        }
    }
}

/// Vectorized interleaved `F32` stereo PCM accumulate.
#[inline]
pub(crate) fn mix_pcm_f32_stereo(src: &[u8], dst: &mut [[f32; 2]], gl: f32, gr: f32) -> bool {
    let tier = simd_tier();
    if tier < 2 {
        return false;
    }
    let n = dst.len().min(src.len() / 8);
    // SAFETY: `tier` verified AVX2+FMA (`>= 2`) or AVX-512 (`>= 3`); `src.len() >= n * 8`, `dst.len() >= n`.
    unsafe {
        if tier >= 3 {
            mix_pcm_f32_stereo_avx512(src, dst, n, gl, gr);
        } else {
            mix_pcm_f32_stereo_avx2(src, dst, n, gl, gr);
        }
    }
    true
}

#[target_feature(enable = "avx512f,avx512vl,avx512dq,avx512bw,avx512vbmi,avx2,fma")]
unsafe fn mix_pcm_f32_stereo_avx512(src: &[u8], dst: &mut [[f32; 2]], n: usize, gl: f32, gr: f32) {
    let vg = _mm512_setr_ps(
        gl, gr, gl, gr, gl, gr, gl, gr, gl, gr, gl, gr, gl, gr, gl, gr,
    );
    let s_ptr = src.as_ptr().cast::<f32>();
    let d_ptr = dst.as_mut_ptr().cast::<f32>();
    let mut i = 0usize;
    while i + 8 <= n {
        // SAFETY: `i + 8 <= n` => 64 bytes in `src`, 16 floats in `dst`.
        unsafe {
            let f = _mm512_loadu_ps(s_ptr.add(i * 2));
            let d = _mm512_loadu_ps(d_ptr.add(i * 2));
            _mm512_storeu_ps(d_ptr.add(i * 2), _mm512_fmadd_ps(f, vg, d));
        }
        i += 8;
    }
    if i + 4 <= n {
        let vg256 = _mm512_castps512_ps256(vg);
        // SAFETY: `i + 4 <= n` => 32 bytes in `src`, 8 floats in `dst`.
        unsafe {
            let f = _mm256_loadu_ps(s_ptr.add(i * 2));
            let d = _mm256_loadu_ps(d_ptr.add(i * 2));
            _mm256_storeu_ps(d_ptr.add(i * 2), _mm256_fmadd_ps(f, vg256, d));
        }
        i += 4;
    }
    mix_pcm_f32_stereo_tail(src, dst, i, n, gl, gr);
}

#[target_feature(enable = "avx2,fma")]
unsafe fn mix_pcm_f32_stereo_avx2(src: &[u8], dst: &mut [[f32; 2]], n: usize, gl: f32, gr: f32) {
    let vg = _mm256_setr_ps(gl, gr, gl, gr, gl, gr, gl, gr);
    let s_ptr = src.as_ptr().cast::<f32>();
    let d_ptr = dst.as_mut_ptr().cast::<f32>();
    let mut i = 0usize;
    while i + 4 <= n {
        // SAFETY: `i + 4 <= n` => 32 bytes in `src`, 8 floats in `dst`.
        unsafe {
            let f = _mm256_loadu_ps(s_ptr.add(i * 2));
            let d = _mm256_loadu_ps(d_ptr.add(i * 2));
            _mm256_storeu_ps(d_ptr.add(i * 2), _mm256_fmadd_ps(f, vg, d));
        }
        i += 4;
    }
    mix_pcm_f32_stereo_tail(src, dst, i, n, gl, gr);
}

#[inline(always)]
fn mix_pcm_f32_stereo_tail(
    src: &[u8],
    dst: &mut [[f32; 2]],
    start: usize,
    n: usize,
    gl: f32,
    gr: f32,
) {
    if let (Some(rem_d), Some(rem_s)) = (dst.get_mut(start..n), src.get(start * 8..n * 8)) {
        let (c, _) = rem_s.as_chunks::<8>();
        for (d, &[a0, b0, c0, d0, a1, b1, c1, d1]) in rem_d.iter_mut().zip(c) {
            let l = f32::from_le_bytes([a0, b0, c0, d0]);
            let r = f32::from_le_bytes([a1, b1, c1, d1]);
            d[0] = l.mul_add(gl, d[0]);
            d[1] = r.mul_add(gr, d[1]);
        }
    }
}

/// Vectorized mono `F32` PCM accumulate.
#[inline]
pub(crate) fn mix_pcm_f32_mono(src: &[u8], dst: &mut [[f32; 2]], gl: f32, gr: f32) -> bool {
    let tier = simd_tier();
    if tier < 2 {
        return false;
    }
    let n = dst.len().min(src.len() / 4);
    // SAFETY: `tier` verified AVX2+FMA (`>= 2`) or AVX-512 (`>= 3`); `src.len() >= n * 4`, `dst.len() >= n`.
    unsafe {
        if tier >= 3 {
            mix_pcm_f32_mono_avx512(src, dst, n, gl, gr);
        } else {
            mix_pcm_f32_mono_avx2(src, dst, n, gl, gr);
        }
    }
    true
}

#[target_feature(enable = "avx512f,avx512vl,avx512dq,avx512bw,avx512vbmi,avx2,fma")]
unsafe fn mix_pcm_f32_mono_avx512(src: &[u8], dst: &mut [[f32; 2]], n: usize, gl: f32, gr: f32) {
    let vg = _mm512_setr_ps(
        gl, gr, gl, gr, gl, gr, gl, gr, gl, gr, gl, gr, gl, gr, gl, gr,
    );
    let mono_lo = _mm512_setr_epi32(0, 0, 1, 1, 2, 2, 3, 3, 4, 4, 5, 5, 6, 6, 7, 7);
    let mono_hi = _mm512_setr_epi32(8, 8, 9, 9, 10, 10, 11, 11, 12, 12, 13, 13, 14, 14, 15, 15);
    let s_ptr = src.as_ptr().cast::<f32>();
    let d_ptr = dst.as_mut_ptr().cast::<f32>();
    let mut i = 0usize;
    while i + 16 <= n {
        // SAFETY: `i + 16 <= n` => 64 bytes in `src`, 32 floats in `dst`.
        unsafe {
            let vf = _mm512_loadu_ps(s_ptr.add(i));
            let s0 = _mm512_permutexvar_ps(mono_lo, vf);
            let s1 = _mm512_permutexvar_ps(mono_hi, vf);
            let d0 = _mm512_loadu_ps(d_ptr.add(i * 2));
            let d1 = _mm512_loadu_ps(d_ptr.add(i * 2 + 16));
            _mm512_storeu_ps(d_ptr.add(i * 2), _mm512_fmadd_ps(s0, vg, d0));
            _mm512_storeu_ps(d_ptr.add(i * 2 + 16), _mm512_fmadd_ps(s1, vg, d1));
        }
        i += 16;
    }
    if i + 8 <= n {
        let vg256 = _mm512_castps512_ps256(vg);
        // SAFETY: `i + 8 <= n` => 32 bytes in `src`, 16 floats in `dst`.
        unsafe {
            let vf = _mm256_loadu_ps(s_ptr.add(i));
            let lo = _mm256_unpacklo_ps(vf, vf);
            let hi = _mm256_unpackhi_ps(vf, vf);
            let s0 = _mm256_permute2f128_ps::<0x20>(lo, hi);
            let s1 = _mm256_permute2f128_ps::<0x31>(lo, hi);
            let d0 = _mm256_loadu_ps(d_ptr.add(i * 2));
            let d1 = _mm256_loadu_ps(d_ptr.add(i * 2 + 8));
            _mm256_storeu_ps(d_ptr.add(i * 2), _mm256_fmadd_ps(s0, vg256, d0));
            _mm256_storeu_ps(d_ptr.add(i * 2 + 8), _mm256_fmadd_ps(s1, vg256, d1));
        }
        i += 8;
    }
    mix_pcm_f32_mono_tail(src, dst, i, n, gl, gr);
}

#[target_feature(enable = "avx2,fma")]
unsafe fn mix_pcm_f32_mono_avx2(src: &[u8], dst: &mut [[f32; 2]], n: usize, gl: f32, gr: f32) {
    let vg = _mm256_setr_ps(gl, gr, gl, gr, gl, gr, gl, gr);
    let s_ptr = src.as_ptr().cast::<f32>();
    let d_ptr = dst.as_mut_ptr().cast::<f32>();
    let mut i = 0usize;
    while i + 8 <= n {
        // SAFETY: `i + 8 <= n` => 32 bytes in `src`, 16 floats in `dst`.
        unsafe {
            let vf = _mm256_loadu_ps(s_ptr.add(i));
            let lo = _mm256_unpacklo_ps(vf, vf);
            let hi = _mm256_unpackhi_ps(vf, vf);
            let s0 = _mm256_permute2f128_ps::<0x20>(lo, hi);
            let s1 = _mm256_permute2f128_ps::<0x31>(lo, hi);
            let d0 = _mm256_loadu_ps(d_ptr.add(i * 2));
            let d1 = _mm256_loadu_ps(d_ptr.add(i * 2 + 8));
            _mm256_storeu_ps(d_ptr.add(i * 2), _mm256_fmadd_ps(s0, vg, d0));
            _mm256_storeu_ps(d_ptr.add(i * 2 + 8), _mm256_fmadd_ps(s1, vg, d1));
        }
        i += 8;
    }
    mix_pcm_f32_mono_tail(src, dst, i, n, gl, gr);
}

#[inline(always)]
fn mix_pcm_f32_mono_tail(
    src: &[u8],
    dst: &mut [[f32; 2]],
    start: usize,
    n: usize,
    gl: f32,
    gr: f32,
) {
    if let (Some(rem_d), Some(rem_s)) = (dst.get_mut(start..n), src.get(start * 4..n * 4)) {
        let (c, _) = rem_s.as_chunks::<4>();
        for (d, &b) in rem_d.iter_mut().zip(c) {
            let v = f32::from_le_bytes(b);
            d[0] = v.mul_add(gl, d[0]);
            d[1] = v.mul_add(gr, d[1]);
        }
    }
}

#[inline]
pub(crate) fn resample_linear_const_stereo(
    window: &[[f32; 2]],
    raw: &mut [[f32; 2]],
    base: f64,
    lo: i64,
    start_frame: u64,
    first_step: f64,
) -> bool {
    if simd_tier() < 2 {
        return false;
    }
    // SAFETY: `simd_tier() >= 2` verified AVX2+FMA and caller verified window bounds.
    unsafe { resample_linear_const_stereo_avx2(window, raw, base, lo, start_frame, first_step) };
    true
}

#[target_feature(enable = "avx2,fma")]
unsafe fn resample_linear_const_stereo_avx2(
    window: &[[f32; 2]],
    raw: &mut [[f32; 2]],
    base: f64,
    lo: i64,
    start_frame: u64,
    first_step: f64,
) {
    let (n, w_ptr, o_ptr) = (
        raw.len(),
        window.as_ptr().cast::<f32>(),
        raw.as_mut_ptr().cast::<f32>(),
    );
    let (v_base, v_lo, v_step) = (
        _mm256_set1_pd(base),
        _mm256_set1_pd(lo as f64),
        _mm256_set1_pd(first_step),
    );
    let v_zero = _mm256_setzero_pd();
    let v_max_idx = _mm256_set1_pd((window.len().saturating_sub(2)) as f64);
    let v_lanes = _mm256_setr_pd(0.0, 1.0, 2.0, 3.0);
    let mut i = 0usize;
    while i + 4 <= n {
        let k = _mm256_add_pd(_mm256_set1_pd((start_frame + i as u64) as f64), v_lanes);
        let x = _mm256_sub_pd(_mm256_fmadd_pd(v_step, k, v_base), v_lo);
        let fl = _mm256_min_pd(_mm256_max_pd(_mm256_floor_pd(x), v_zero), v_max_idx);
        let frac = _mm256_cvtpd_ps(_mm256_sub_pd(x, fl));
        let vt = _mm256_insertf128_ps::<1>(
            _mm256_castps128_ps256(_mm_unpacklo_ps(frac, frac)),
            _mm_unpackhi_ps(frac, frac),
        );
        let mut idxs = [0i32; 4];
        // SAFETY: stack array + caller-verified `window.len() >= 2` and `fl` clamped to
        // `[0, window.len() - 2]`, so `i0..i3` and `i+1` are strictly within `window`.
        unsafe {
            _mm_storeu_si128(idxs.as_mut_ptr().cast::<__m128i>(), _mm256_cvttpd_epi32(fl));
            let [i0, i1, i2, i3] = idxs;
            let p0 = _mm_castps_pd(_mm_loadu_ps(w_ptr.add((i0 as usize) * 2)));
            let p1 = _mm_castps_pd(_mm_loadu_ps(w_ptr.add((i1 as usize) * 2)));
            let p2 = _mm_castps_pd(_mm_loadu_ps(w_ptr.add((i2 as usize) * 2)));
            let p3 = _mm_castps_pd(_mm_loadu_ps(w_ptr.add((i3 as usize) * 2)));
            let va = _mm256_insertf128_ps::<1>(
                _mm256_castps128_ps256(_mm_castpd_ps(_mm_unpacklo_pd(p0, p1))),
                _mm_castpd_ps(_mm_unpacklo_pd(p2, p3)),
            );
            let vb = _mm256_insertf128_ps::<1>(
                _mm256_castps128_ps256(_mm_castpd_ps(_mm_unpackhi_pd(p0, p1))),
                _mm_castpd_ps(_mm_unpackhi_pd(p2, p3)),
            );
            _mm256_storeu_ps(
                o_ptr.add(i * 2),
                _mm256_fmadd_ps(_mm256_sub_ps(vb, va), vt, va),
            );
        }
        i += 4;
    }
    if let Some(tail) = raw.get_mut(i..) {
        for (j, frame) in tail.iter_mut().enumerate() {
            let x = first_step.mul_add((start_frame + (i + j) as u64) as f64, base) - lo as f64;
            let b = (x.floor().max(0.0) as usize).min(window.len().saturating_sub(2));
            let a = window.get(b).copied().unwrap_or([0.0; 2]);
            let b1 = window.get(b + 1).copied().unwrap_or(a);
            let t = (x - b as f64) as f32;
            *frame = [
                (b1[0] - a[0]).mul_add(t, a[0]),
                (b1[1] - a[1]).mul_add(t, a[1]),
            ];
        }
    }
}

#[cfg(test)]
pub(crate) fn test_all_tiers_emit_block(
    scale: BlockScale,
    channels: usize,
    left: &[i32],
    right: &[i32],
) -> (Vec<[f32; 2]>, Vec<[f32; 2]>) {
    let n = if channels == 1 {
        left.len()
    } else {
        left.len().min(right.len())
    };
    let mut out_avx2 = vec![[0.0f32; 2]; n];
    let mut out_avx512 = vec![[0.0f32; 2]; n];
    let tier = simd_tier();
    if tier >= 2 {
        // SAFETY: `tier >= 2` verified AVX2+FMA.
        unsafe { dispatch_emit_block(false, scale, channels, left, right, &mut out_avx2) };
    }
    if tier >= 3 {
        // SAFETY: `tier >= 3` verified AVX-512F/VL/DQ/BW/VBMI + AVX2 + FMA.
        unsafe { dispatch_emit_block(true, scale, channels, left, right, &mut out_avx512) };
    } else {
        out_avx512.clone_from(&out_avx2);
    }
    (out_avx2, out_avx512)
}

#[cfg(test)]
pub(crate) fn test_all_tiers_mix_block(
    scale: BlockScale,
    channels: usize,
    left: &[i32],
    right: &[i32],
    init: &[[f32; 2]],
    gl: f32,
    gr: f32,
) -> (Vec<[f32; 2]>, Vec<[f32; 2]>) {
    let mut out_avx2 = init.to_vec();
    let mut out_avx512 = init.to_vec();
    let tier = simd_tier();
    if tier >= 2 {
        // SAFETY: `tier >= 2` verified AVX2+FMA.
        unsafe {
            dispatch_mix_block(false, scale, channels, left, right, &mut out_avx2, [gl, gr]);
        }
    }
    if tier >= 3 {
        // SAFETY: `tier >= 3` verified AVX-512F/VL/DQ/BW/VBMI + AVX2 + FMA.
        unsafe {
            dispatch_mix_block(
                true,
                scale,
                channels,
                left,
                right,
                &mut out_avx512,
                [gl, gr],
            );
        }
    } else {
        out_avx512.clone_from(&out_avx2);
    }
    (out_avx2, out_avx512)
}
