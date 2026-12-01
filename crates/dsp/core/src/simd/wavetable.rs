//! Runtime-dispatched AVX2+FMA SIMD kernels for 8-frame wavetable Hermite
//! synthesis (morph + mip blend + 5-tap FIR + stereo output) and 4-frame
//! unrolled banked windowed-sinc resampling (constant and ramped pitch).

use super::detect_tier;

// ---------------------------------------------------------------------------
// 1. 8-Frame-at-a-Time AVX2+FMA Wavetable Hermite + Morph + Blend + 5-Tap FIR
// ---------------------------------------------------------------------------

/// Constant-step wavetable renderer for standard playback (no ModOsc/warps/quad).
///
/// Processes 8 output frames per AVX2+FMA iteration (dual `__m256d` `f64` phases,
/// fused morph + 4-point Hermite in `__m256`, optional mip-level blend, 8-wide
/// 5-tap symmetric FIR for High/Best quality, and dual 32-byte stereo stores),
/// with a portable scalar fallback.
#[inline]
#[allow(clippy::too_many_arguments)]
pub fn wavetable_fast_const_simd(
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
    if out.is_empty() {
        return;
    }
    if !start_p.is_finite() || !step_p.is_finite() {
        out.fill([0.0; 2]);
        return;
    }
    #[cfg(target_arch = "x86_64")]
    if detect_tier() >= 2
        && !lofi
        && !s00.is_empty()
        && s00.len().is_power_of_two()
        && s10.len() == s00.len()
        && (blend == 0.0
            || (!s01.is_empty() && s01.len().is_power_of_two() && s11.len() == s01.len()))
    {
        // SAFETY: `detect_tier() >= 2` verified avx2 + fma at runtime, and all
        // active level slices are non-empty power-of-two lengths.
        unsafe {
            wavetable_const_dispatch_avx2(
                s00,
                s01,
                s10,
                s11,
                morph,
                blend,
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
    super::wavetable_fast_const(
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
unsafe fn wavetable_const_dispatch_avx2(
    s00: &[i16],
    s01: &[i16],
    s10: &[i16],
    s11: &[i16],
    morph: f32,
    blend: f32,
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
    let (has_fir, fa, fc) = match fir {
        Some((a, c)) => (true, a, c),
        None => (false, 0.0, 0.0),
    };
    macro_rules! run {
        ($hm:expr, $hb:expr, $hf:expr) => {
            unsafe {
                wt_const_loop_avx2::<$hm, $hb, $hf>(
                    s00,
                    s01,
                    s10,
                    s11,
                    morph,
                    blend,
                    start_p,
                    step_p,
                    total_scale,
                    fa,
                    fc,
                    tail,
                    last,
                    out,
                )
            }
        };
    }
    match (has_morph, has_blend, has_fir) {
        (true, true, true) => run!(true, true, true),
        (true, true, false) => run!(true, true, false),
        (true, false, true) => run!(true, false, true),
        (true, false, false) => run!(true, false, false),
        (false, true, true) => run!(false, true, true),
        (false, true, false) => run!(false, true, false),
        (false, false, true) => run!(false, false, true),
        (false, false, false) => run!(false, false, false),
    }
}

/// Loads 4 consecutive `i16` Hermite taps `[i-1, i, i+1, i+2]` as `__m128` (`f32x4`).
/// Uses a single 64-bit load + `pmovsxwd` + `cvtdq2ps` when not wrapping the ring seam.
#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2,fma")]
#[inline]
unsafe fn load4_taps_m128(ptr: *const i16, mask: usize, i: usize) -> std::arch::x86_64::__m128 {
    use std::arch::x86_64::{
        __m128i, _mm_cvtepi16_epi32, _mm_cvtepi32_ps, _mm_loadl_epi64, _mm_setr_ps,
    };
    // SAFETY: Caller proved `len == mask + 1` (power of two).
    unsafe {
        if i >= 1 && i + 2 <= mask {
            let v16 = _mm_loadl_epi64(ptr.add(i - 1).cast::<__m128i>());
            _mm_cvtepi32_ps(_mm_cvtepi16_epi32(v16))
        } else {
            _mm_setr_ps(
                f32::from(*ptr.add(i.wrapping_sub(1) & mask)),
                f32::from(*ptr.add(i & mask)),
                f32::from(*ptr.add(i.wrapping_add(1) & mask)),
                f32::from(*ptr.add(i.wrapping_add(2) & mask)),
            )
        }
    }
}

/// Loads 4 Hermite taps `(y0, y1, y2, y3)` for 8 frames using 64-bit vector loads
/// and an in-register AVX2 4x4 dual-lane transpose (zero stack spills).
#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2,fma")]
#[inline]
unsafe fn load_hermite_taps8(
    ptr: *const i16,
    mask: usize,
    ii: [i32; 8],
) -> (
    std::arch::x86_64::__m256,
    std::arch::x86_64::__m256,
    std::arch::x86_64::__m256,
    std::arch::x86_64::__m256,
) {
    use std::arch::x86_64::{
        _mm256_castps128_ps256, _mm256_insertf128_ps, _mm256_shuffle_ps, _mm256_unpackhi_ps,
        _mm256_unpacklo_ps,
    };
    // SAFETY: Caller proved `len == mask + 1`.
    unsafe {
        let r0 = _mm256_insertf128_ps::<1>(
            _mm256_castps128_ps256(load4_taps_m128(ptr, mask, ii[0] as usize)),
            load4_taps_m128(ptr, mask, ii[4] as usize),
        );
        let r1 = _mm256_insertf128_ps::<1>(
            _mm256_castps128_ps256(load4_taps_m128(ptr, mask, ii[1] as usize)),
            load4_taps_m128(ptr, mask, ii[5] as usize),
        );
        let r2 = _mm256_insertf128_ps::<1>(
            _mm256_castps128_ps256(load4_taps_m128(ptr, mask, ii[2] as usize)),
            load4_taps_m128(ptr, mask, ii[6] as usize),
        );
        let r3 = _mm256_insertf128_ps::<1>(
            _mm256_castps128_ps256(load4_taps_m128(ptr, mask, ii[3] as usize)),
            load4_taps_m128(ptr, mask, ii[7] as usize),
        );
        // Dual 4x4 in-lane transpose: rows = frames (0..3 | 4..7), cols = taps (y0,y1,y2,y3).
        let t0 = _mm256_unpacklo_ps(r0, r1);
        let t1 = _mm256_unpackhi_ps(r0, r1);
        let t2 = _mm256_unpacklo_ps(r2, r3);
        let t3 = _mm256_unpackhi_ps(r2, r3);
        let y0 = _mm256_shuffle_ps::<0x44>(t0, t2);
        let y1 = _mm256_shuffle_ps::<0xEE>(t0, t2);
        let y2 = _mm256_shuffle_ps::<0x44>(t1, t3);
        let y3 = _mm256_shuffle_ps::<0xEE>(t1, t3);
        (y0, y1, y2, y3)
    }
}

/// Evaluates 8 frames of 4-point cubic Hermite interpolation in AVX2+FMA.
#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2,fma")]
#[inline]
fn hermite8_avx2(
    y0: std::arch::x86_64::__m256,
    y1: std::arch::x86_64::__m256,
    y2: std::arch::x86_64::__m256,
    y3: std::arch::x86_64::__m256,
    t: std::arch::x86_64::__m256,
) -> std::arch::x86_64::__m256 {
    use std::arch::x86_64::{
        _mm256_fmadd_ps, _mm256_fnmadd_ps, _mm256_mul_ps, _mm256_set1_ps, _mm256_sub_ps,
    };
    let v_half = _mm256_set1_ps(0.5);
    let v_1p5 = _mm256_set1_ps(1.5);
    let v_2 = _mm256_set1_ps(2.0);
    let v_2p5 = _mm256_set1_ps(2.5);
    let c1 = _mm256_mul_ps(v_half, _mm256_sub_ps(y2, y0));
    let c2 = _mm256_fnmadd_ps(
        v_half,
        y3,
        _mm256_fmadd_ps(v_2, y2, _mm256_fnmadd_ps(v_2p5, y1, y0)),
    );
    let c3 = _mm256_fmadd_ps(
        v_1p5,
        _mm256_sub_ps(y1, y2),
        _mm256_mul_ps(v_half, _mm256_sub_ps(y3, y0)),
    );
    _mm256_fmadd_ps(_mm256_fmadd_ps(_mm256_fmadd_ps(c3, t, c2), t, c1), t, y1)
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2,fma")]
#[inline]
unsafe fn eval_wt_level8<const HAS_MORPH: bool>(
    p0: *const i16,
    p1: *const i16,
    len_f: f32,
    mask: usize,
    vp: std::arch::x86_64::__m256,
    v_morph: std::arch::x86_64::__m256,
) -> std::arch::x86_64::__m256 {
    use std::arch::x86_64::{
        _mm256_cvtepi32_ps, _mm256_cvttps_epi32, _mm256_fmadd_ps, _mm256_mul_ps, _mm256_set1_ps,
        _mm256_sub_ps,
    };
    let v_at = _mm256_mul_ps(vp, _mm256_set1_ps(len_f));
    let v_ii = _mm256_cvttps_epi32(v_at);
    let vf = _mm256_sub_ps(v_at, _mm256_cvtepi32_ps(v_ii));
    // SAFETY: `__m256i` and `[i32; 8]` have identical 32-byte layout.
    let ii: [i32; 8] = unsafe { std::mem::transmute(v_ii) };
    // SAFETY: Caller proved `p0` (and `p1` when `HAS_MORPH`) have length `mask + 1`.
    let (mut y0, mut y1, mut y2, mut y3) = unsafe { load_hermite_taps8(p0, mask, ii) };
    if HAS_MORPH {
        let (b0, b1, b2, b3) = unsafe { load_hermite_taps8(p1, mask, ii) };
        y0 = _mm256_fmadd_ps(v_morph, _mm256_sub_ps(b0, y0), y0);
        y1 = _mm256_fmadd_ps(v_morph, _mm256_sub_ps(b1, y1), y1);
        y2 = _mm256_fmadd_ps(v_morph, _mm256_sub_ps(b2, y2), y2);
        y3 = _mm256_fmadd_ps(v_morph, _mm256_sub_ps(b3, y3), y3);
    }
    hermite8_avx2(y0, y1, y2, y3, vf)
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2,fma")]
#[allow(clippy::too_many_arguments)]
unsafe fn wt_const_loop_avx2<const HAS_MORPH: bool, const HAS_BLEND: bool, const HAS_FIR: bool>(
    s00: &[i16],
    s01: &[i16],
    s10: &[i16],
    s11: &[i16],
    morph: f32,
    blend: f32,
    start_p: f64,
    step_p: f64,
    total_scale: f32,
    fa: f32,
    fc: f32,
    tail: &mut [f32; 4],
    last: &mut f32,
    out: &mut [[f32; 2]],
) {
    use std::arch::x86_64::*;

    let p00 = s00.as_ptr();
    let p10 = s10.as_ptr();
    let len0_f = s00.len() as f32;
    let mask0 = s00.len() - 1;

    let p01 = s01.as_ptr();
    let p11 = s11.as_ptr();
    let len1_f = s01.len() as f32;
    let mask1 = s01.len().saturating_sub(1);

    let v_morph = _mm256_set1_ps(morph);
    let v_blend = _mm256_set1_ps(blend);
    let v_scale = _mm256_set1_ps(total_scale);
    let center = 1.0 - 2.0 * (fa + fc);
    let v_fa = _mm256_set1_ps(fa);
    let v_fc = _mm256_set1_ps(fc);
    let v_center = _mm256_set1_ps(center);

    let v_start = _mm256_set1_pd(start_p);
    let v_step = _mm256_set1_pd(step_p);
    let v_idx_lo_init = _mm256_setr_pd(0.0, 1.0, 2.0, 3.0);
    let v_idx_hi_init = _mm256_setr_pd(4.0, 5.0, 6.0, 7.0);
    let v_eight = _mm256_set1_pd(8.0);
    let mut v_idx_lo = v_idx_lo_init;
    let mut v_idx_hi = v_idx_hi_init;

    let mut cur_last = *last;
    let mut fir_buf = [0.0f32; 12];
    let (chunks8, rem) = out.as_chunks_mut::<8>();
    for dst8 in chunks8.iter_mut() {
        let raw0 = _mm256_fmadd_pd(v_step, v_idx_lo, v_start);
        let raw1 = _mm256_fmadd_pd(v_step, v_idx_hi, v_start);
        let p0 = _mm256_cvtpd_ps(_mm256_sub_pd(raw0, _mm256_floor_pd(raw0)));
        let p1 = _mm256_cvtpd_ps(_mm256_sub_pd(raw1, _mm256_floor_pd(raw1)));
        let vp = _mm256_insertf128_ps::<1>(_mm256_castps128_ps256(p0), p1);
        v_idx_lo = _mm256_fmadd_pd(v_eight, _mm256_set1_pd(1.0), v_idx_lo);
        v_idx_hi = _mm256_fmadd_pd(v_eight, _mm256_set1_pd(1.0), v_idx_hi);
        let mut unscaled =
            unsafe { eval_wt_level8::<HAS_MORPH>(p00, p10, len0_f, mask0, vp, v_morph) };
        if HAS_BLEND {
            let a1 = unsafe { eval_wt_level8::<HAS_MORPH>(p01, p11, len1_f, mask1, vp, v_morph) };
            unscaled = _mm256_fmadd_ps(v_blend, _mm256_sub_ps(a1, unscaled), unscaled);
        }
        let vs = _mm256_mul_ps(unscaled, v_scale);
        cur_last = unsafe { std::mem::transmute::<__m256, [f32; 8]>(vs) }[7];
        let vy = if HAS_FIR {
            unsafe { apply_fir8_avx2(vs, v_fa, v_fc, v_center, tail, &mut fir_buf) }
        } else {
            vs
        };
        unsafe { store_stereo8_avx2(vy, dst8) };
    }
    *last = cur_last;

    if !rem.is_empty() {
        let done = chunks8.len() * 8;
        let rem_start = start_p + step_p * done as f64;
        let rem_start = rem_start - rem_start.floor();
        let fir_opt = HAS_FIR.then_some((fa, fc));
        super::wavetable_fast_const(
            s00,
            s01,
            s10,
            s11,
            morph,
            blend,
            false,
            rem_start,
            step_p,
            total_scale,
            fir_opt,
            tail,
            last,
            rem,
        );
    }
}

// ---------------------------------------------------------------------------
// 2. 4-Frame Unrolled AVX2+FMA Banked Windowed-Sinc Resamplers
// ---------------------------------------------------------------------------

/// Constant-step banked windowed-sinc stereo resampler (4-frame unrolled AVX2+FMA
/// with vectorized `__m256d` cursor math, zero inner-loop bounds checks, 2-way
/// FMA trees, and batched 4-frame horizontal reduction).
#[inline]
#[allow(clippy::too_many_arguments)]
pub fn sinc_const_stereo_fast(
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
    if detect_tier() >= 2 && !raw.is_empty() && bank_phases >= 1 {
        let need_rows = (bank_phases + 1).saturating_mul(chunks_per_row);
        let p_first = base_rel;
        let p_last = base_rel + first_step * (raw.len() - 1) as f64;
        let c_min = (p_first.min(p_last) + 0.5).floor() as isize;
        let c_max = (p_first.max(p_last) + 0.5).floor() as isize;
        if rows.len() >= need_rows
            && c_min >= half as isize
            && c_max >= half as isize
            && (c_max as usize - half).saturating_add(padded_frames) <= window.len()
        {
            // SAFETY: `detect_tier() >= 2` verified avx2 + fma at runtime, and
            // both `window` and `rows` bounds are proved for every frame `0..raw.len()`.
            unsafe {
                match chunks_per_row {
                    4 => sinc_const_4x_avx2::<4>(
                        window,
                        raw,
                        rows,
                        bank_phases,
                        4,
                        half,
                        base_rel,
                        first_step,
                    ),
                    3 => sinc_const_4x_avx2::<3>(
                        window,
                        raw,
                        rows,
                        bank_phases,
                        3,
                        half,
                        base_rel,
                        first_step,
                    ),
                    _ => sinc_const_4x_avx2::<0>(
                        window,
                        raw,
                        rows,
                        bank_phases,
                        chunks_per_row,
                        half,
                        base_rel,
                        first_step,
                    ),
                }
            }
            return raw.len();
        }
    }
    super::sinc_const_stereo(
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

/// Ramped-step banked windowed-sinc stereo resampler for a single-`SincBank` sub-run
/// (4-frame unrolled AVX2+FMA with closed-form `__m256d` `f64` travel math).
#[inline]
#[allow(clippy::too_many_arguments)]
pub fn sinc_ramped_bank_stereo_fast(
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
    if detect_tier() >= 2 && !raw.is_empty() && bank_phases >= 1 {
        let need_rows = (bank_phases + 1).saturating_mul(chunks_per_row);
        let travel_at = |k: u64| {
            let r = k.min(ramp_frames) as f64;
            let held = k.saturating_sub(ramp_frames) as f64;
            base_minus_lo
                + first_step * k as f64
                + per_frame * (r * (r - 1.0) * 0.5 + held * ramp_frames as f64)
        };
        let p_first = travel_at(start_k);
        let p_last = travel_at(start_k + (raw.len() - 1) as u64);
        // Step > 1.0 throughout a SincBank run, so `pos` is strictly increasing.
        let c_first = (p_first + 0.5).floor() as isize;
        let c_last = (p_last + 0.5).floor() as isize;
        if rows.len() >= need_rows
            && c_first >= half as isize
            && c_last >= c_first
            && (c_last as usize - half).saturating_add(padded_frames) <= window.len()
        {
            // SAFETY: `detect_tier() >= 2` verified avx2 + fma at runtime, and
            // `window`/`rows` bounds are proved for every frame `0..raw.len()`.
            unsafe {
                match chunks_per_row {
                    4 => sinc_ramped_4x_avx2::<4>(
                        window,
                        raw,
                        rows,
                        bank_phases,
                        4,
                        half,
                        base_minus_lo,
                        first_step,
                        per_frame,
                        ramp_frames,
                        start_k,
                    ),
                    3 => sinc_ramped_4x_avx2::<3>(
                        window,
                        raw,
                        rows,
                        bank_phases,
                        3,
                        half,
                        base_minus_lo,
                        first_step,
                        per_frame,
                        ramp_frames,
                        start_k,
                    ),
                    _ => sinc_ramped_4x_avx2::<0>(
                        window,
                        raw,
                        rows,
                        bank_phases,
                        chunks_per_row,
                        half,
                        base_minus_lo,
                        first_step,
                        per_frame,
                        ramp_frames,
                        start_k,
                    ),
                }
            }
            return raw.len();
        }
    }
    super::sinc_ramped_bank_stereo(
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

/// Computes `(lr0, lr1)` as two `__m128` vectors (each holding `[L, R, _, _]`)
/// for a single frame using 2-way FMA trees to halve dependency latency.
#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2,fma")]
#[inline]
unsafe fn sinc_frame_pair_avx2<const CHUNKS: usize>(
    win_ptr: *const f32,
    row_ptr: *const f32,
    row_chunks: usize,
) -> (std::arch::x86_64::__m128, std::arch::x86_64::__m128) {
    use std::arch::x86_64::{
        _mm_add_ps, _mm_movehl_ps, _mm256_add_ps, _mm256_castps256_ps128, _mm256_extractf128_ps,
        _mm256_fmadd_ps, _mm256_loadu_ps, _mm256_mul_ps, _mm256_setzero_ps,
    };
    // SAFETY: Caller proved `win_ptr[0..row_chunks*8]` and `row_ptr[0..2*row_chunks*8]` are in bounds.
    let (acc0, acc1) = unsafe {
        if CHUNKS == 4 {
            let u1_ptr = row_ptr.add(32);
            let x0 = _mm256_loadu_ps(win_ptr);
            let x1 = _mm256_loadu_ps(win_ptr.add(8));
            let x2 = _mm256_loadu_ps(win_ptr.add(16));
            let x3 = _mm256_loadu_ps(win_ptr.add(24));

            let a0_a = _mm256_fmadd_ps(
                x2,
                _mm256_loadu_ps(row_ptr.add(16)),
                _mm256_mul_ps(x0, _mm256_loadu_ps(row_ptr)),
            );
            let a0_b = _mm256_fmadd_ps(
                x3,
                _mm256_loadu_ps(row_ptr.add(24)),
                _mm256_mul_ps(x1, _mm256_loadu_ps(row_ptr.add(8))),
            );
            let a1_a = _mm256_fmadd_ps(
                x2,
                _mm256_loadu_ps(u1_ptr.add(16)),
                _mm256_mul_ps(x0, _mm256_loadu_ps(u1_ptr)),
            );
            let a1_b = _mm256_fmadd_ps(
                x3,
                _mm256_loadu_ps(u1_ptr.add(24)),
                _mm256_mul_ps(x1, _mm256_loadu_ps(u1_ptr.add(8))),
            );
            (_mm256_add_ps(a0_a, a0_b), _mm256_add_ps(a1_a, a1_b))
        } else if CHUNKS == 3 {
            let u1_ptr = row_ptr.add(24);
            let x0 = _mm256_loadu_ps(win_ptr);
            let x1 = _mm256_loadu_ps(win_ptr.add(8));
            let x2 = _mm256_loadu_ps(win_ptr.add(16));
            let a0 = _mm256_fmadd_ps(
                x2,
                _mm256_loadu_ps(row_ptr.add(16)),
                _mm256_fmadd_ps(
                    x1,
                    _mm256_loadu_ps(row_ptr.add(8)),
                    _mm256_mul_ps(x0, _mm256_loadu_ps(row_ptr)),
                ),
            );
            let a1 = _mm256_fmadd_ps(
                x2,
                _mm256_loadu_ps(u1_ptr.add(16)),
                _mm256_fmadd_ps(
                    x1,
                    _mm256_loadu_ps(u1_ptr.add(8)),
                    _mm256_mul_ps(x0, _mm256_loadu_ps(u1_ptr)),
                ),
            );
            (a0, a1)
        } else {
            let u1_ptr = row_ptr.add(row_chunks * 8);
            let mut a0 = _mm256_setzero_ps();
            let mut a1 = _mm256_setzero_ps();
            for c in 0..row_chunks {
                let off = c * 8;
                let vx = _mm256_loadu_ps(win_ptr.add(off));
                a0 = _mm256_fmadd_ps(vx, _mm256_loadu_ps(row_ptr.add(off)), a0);
                a1 = _mm256_fmadd_ps(vx, _mm256_loadu_ps(u1_ptr.add(off)), a1);
            }
            (a0, a1)
        }
    };
    let s0 = _mm_add_ps(
        _mm256_castps256_ps128(acc0),
        _mm256_extractf128_ps::<1>(acc0),
    );
    let s1 = _mm_add_ps(
        _mm256_castps256_ps128(acc1),
        _mm256_extractf128_ps::<1>(acc1),
    );
    (
        _mm_add_ps(s0, _mm_movehl_ps(s0, s0)),
        _mm_add_ps(s1, _mm_movehl_ps(s1, s1)),
    )
}

/// Evaluates 4 stereo sinc frames from precomputed `__m256d` positions and writes
/// a single 32-byte (`4 × [f32; 2]`) chunk.
#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2,fma")]
#[inline]
unsafe fn sinc_eval4_from_pos_avx2<const CHUNKS: usize>(
    win_base: *const f32,
    rows_base: *const f32,
    row_floats: usize,
    row_chunks: usize,
    half: usize,
    v_pos: std::arch::x86_64::__m256d,
    v_phases: std::arch::x86_64::__m256d,
    v_max_p: std::arch::x86_64::__m128i,
    dst: &mut [f32; 8],
) {
    use std::arch::x86_64::{
        __m256, _mm_max_epi32, _mm_min_epi32, _mm_movelh_ps, _mm_setzero_si128, _mm256_add_pd,
        _mm256_castps128_ps256, _mm256_cvtepi32_pd, _mm256_cvtpd_ps, _mm256_cvttpd_epi32,
        _mm256_floor_pd, _mm256_fmadd_ps, _mm256_insertf128_ps, _mm256_mul_pd, _mm256_set1_pd,
        _mm256_sub_pd, _mm256_sub_ps, _mm256_unpacklo_ps,
    };
    let v_half = _mm256_set1_pd(0.5);
    let v_c_pd = _mm256_floor_pd(_mm256_add_pd(v_pos, v_half));
    let v_c_i = _mm256_cvttpd_epi32(v_c_pd);
    let v_frac = _mm256_sub_pd(v_pos, v_c_pd);
    let v_t = std::arch::x86_64::_mm256_min_pd(
        std::arch::x86_64::_mm256_max_pd(
            _mm256_mul_pd(_mm256_add_pd(v_frac, v_half), v_phases),
            std::arch::x86_64::_mm256_setzero_pd(),
        ),
        v_phases,
    );
    let v_p_raw = _mm256_cvttpd_epi32(v_t);
    let v_p = _mm_min_epi32(_mm_max_epi32(v_p_raw, _mm_setzero_si128()), v_max_p);
    let v_a4 = _mm256_cvtpd_ps(_mm256_sub_pd(v_t, _mm256_cvtepi32_pd(v_p)));

    // SAFETY: `__m128i` and `[i32; 4]` have identical 16-byte layout.
    let centers: [i32; 4] = unsafe { std::mem::transmute(v_c_i) };
    let phases: [i32; 4] = unsafe { std::mem::transmute(v_p) };

    // SAFETY: Caller proved all 4 frames' window and row ranges are in bounds.
    let (a0, b0) = unsafe {
        let from = (centers[0] as usize - half) * 2;
        let row = (phases[0] as usize) * row_floats;
        sinc_frame_pair_avx2::<CHUNKS>(win_base.add(from), rows_base.add(row), row_chunks)
    };
    let (a1, b1) = unsafe {
        let from = (centers[1] as usize - half) * 2;
        let row = (phases[1] as usize) * row_floats;
        sinc_frame_pair_avx2::<CHUNKS>(win_base.add(from), rows_base.add(row), row_chunks)
    };
    let (a2, b2) = unsafe {
        let from = (centers[2] as usize - half) * 2;
        let row = (phases[2] as usize) * row_floats;
        sinc_frame_pair_avx2::<CHUNKS>(win_base.add(from), rows_base.add(row), row_chunks)
    };
    let (a3, b3) = unsafe {
        let from = (centers[3] as usize - half) * 2;
        let row = (phases[3] as usize) * row_floats;
        sinc_frame_pair_avx2::<CHUNKS>(win_base.add(from), rows_base.add(row), row_chunks)
    };

    // Pack 4 stereo pairs into two __m256 registers and blend all 4 frames in one FMA.
    let lo_a = _mm_movelh_ps(a0, a1);
    let hi_a = _mm_movelh_ps(a2, a3);
    let all_a = _mm256_insertf128_ps::<1>(_mm256_castps128_ps256(lo_a), hi_a);

    let lo_b = _mm_movelh_ps(b0, b1);
    let hi_b = _mm_movelh_ps(b2, b3);
    let all_b = _mm256_insertf128_ps::<1>(_mm256_castps128_ps256(lo_b), hi_b);

    // Duplicate [a0, a1, a2, a3] -> [a0, a0, a1, a1 | a2, a2, a3, a3]
    let a_lo = _mm256_castps128_ps256(v_a4);
    let a_hi = _mm256_insertf128_ps::<1>(a_lo, std::arch::x86_64::_mm_movehl_ps(v_a4, v_a4));
    let v_a_dup = _mm256_unpacklo_ps(a_hi, a_hi);
    let res = _mm256_fmadd_ps(v_a_dup, _mm256_sub_ps(all_b, all_a), all_a);
    // SAFETY: `[f32; 8]` and `__m256` have identical 32-byte layout.
    *dst = unsafe { std::mem::transmute::<__m256, [f32; 8]>(res) };
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2,fma")]
#[allow(clippy::too_many_arguments)]
unsafe fn sinc_const_4x_avx2<const CHUNKS: usize>(
    window: &[[f32; 2]],
    raw: &mut [[f32; 2]],
    rows: &[[f32; 8]],
    bank_phases: usize,
    chunks_per_row: usize,
    half: usize,
    base_rel: f64,
    first_step: f64,
) {
    use std::arch::x86_64::{
        _mm_add_ps, _mm_fmadd_ps, _mm_set1_epi32, _mm_set1_ps, _mm_sub_ps, _mm256_add_pd,
        _mm256_fmadd_pd, _mm256_set1_pd, _mm256_setr_pd,
    };
    let row_chunks = if CHUNKS > 0 { CHUNKS } else { chunks_per_row };
    let row_floats = row_chunks * 8;
    let win_base = window.as_flattened().as_ptr();
    let rows_base = rows.as_flattened().as_ptr();
    let v_phases = _mm256_set1_pd(bank_phases as f64);
    let v_max_p = _mm_set1_epi32((bank_phases - 1) as i32);
    let v_base = _mm256_set1_pd(base_rel);
    let v_step = _mm256_set1_pd(first_step);
    let mut v_idx = _mm256_setr_pd(0.0, 1.0, 2.0, 3.0);
    let v_four = _mm256_set1_pd(4.0);

    let (dst_chunks, dst_rem) = raw.as_flattened_mut().as_chunks_mut::<8>();
    for dst in dst_chunks.iter_mut() {
        let v_pos = _mm256_fmadd_pd(v_step, v_idx, v_base);
        v_idx = _mm256_add_pd(v_idx, v_four);
        // SAFETY: Caller proved bounds for every frame in `raw`.
        unsafe {
            sinc_eval4_from_pos_avx2::<CHUNKS>(
                win_base, rows_base, row_floats, row_chunks, half, v_pos, v_phases, v_max_p, dst,
            );
        }
    }

    let phases_f = bank_phases as f64;
    let max_p = (bank_phases - 1) as i32;
    let done = dst_chunks.len() * 4;
    let (rem_frames, _) = dst_rem.as_chunks_mut::<2>();
    for (j, frame) in rem_frames.iter_mut().enumerate() {
        let pos = base_rel + first_step * (done + j) as f64;
        let center_i = (pos + 0.5).floor() as i32;
        let frac = pos - f64::from(center_i);
        let t = ((frac + 0.5) * phases_f).clamp(0.0, phases_f);
        let p_i = (t as i32).min(max_p);
        let a32 = (t - f64::from(p_i)) as f32;
        let from = (center_i as usize - half) * 2;
        let row = (p_i as usize) * row_floats;
        // SAFETY: Caller proved bounds for every frame in `raw`.
        let (lr0, lr1) = unsafe {
            sinc_frame_pair_avx2::<CHUNKS>(win_base.add(from), rows_base.add(row), row_chunks)
        };
        let out = _mm_fmadd_ps(_mm_set1_ps(a32), _mm_sub_ps(lr1, lr0), lr0);
        let arr: [f32; 4] = unsafe { std::mem::transmute(_mm_add_ps(out, _mm_set1_ps(0.0))) };
        *frame = [arr[0], arr[1]];
    }
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2,fma")]
#[allow(clippy::too_many_arguments)]
unsafe fn sinc_ramped_4x_avx2<const CHUNKS: usize>(
    window: &[[f32; 2]],
    raw: &mut [[f32; 2]],
    rows: &[[f32; 8]],
    bank_phases: usize,
    chunks_per_row: usize,
    half: usize,
    base_minus_lo: f64,
    first_step: f64,
    per_frame: f64,
    ramp_frames: u64,
    start_k: u64,
) {
    use std::arch::x86_64::{
        _mm_fmadd_ps, _mm_set1_epi32, _mm_set1_ps, _mm_sub_ps, _mm256_add_pd, _mm256_fmadd_pd,
        _mm256_max_pd, _mm256_min_pd, _mm256_mul_pd, _mm256_set1_pd, _mm256_setr_pd, _mm256_sub_pd,
    };
    let row_chunks = if CHUNKS > 0 { CHUNKS } else { chunks_per_row };
    let row_floats = row_chunks * 8;
    let win_base = window.as_flattened().as_ptr();
    let rows_base = rows.as_flattened().as_ptr();
    let v_phases = _mm256_set1_pd(bank_phases as f64);
    let v_max_p = _mm_set1_epi32((bank_phases - 1) as i32);

    let v_base = _mm256_set1_pd(base_minus_lo);
    let v_step = _mm256_set1_pd(first_step);
    let v_pf = _mm256_set1_pd(per_frame);
    let v_rf = _mm256_set1_pd(ramp_frames as f64);
    let v_half = _mm256_set1_pd(0.5);
    let v_one = _mm256_set1_pd(1.0);
    let v_zero = _mm256_set1_pd(0.0);
    let v_four = _mm256_set1_pd(4.0);
    let mut v_k = _mm256_add_pd(
        _mm256_set1_pd(start_k as f64),
        _mm256_setr_pd(0.0, 1.0, 2.0, 3.0),
    );

    let (dst_chunks, dst_rem) = raw.as_flattened_mut().as_chunks_mut::<8>();
    for dst in dst_chunks.iter_mut() {
        let v_r = _mm256_min_pd(v_k, v_rf);
        let v_held = _mm256_max_pd(_mm256_sub_pd(v_k, v_rf), v_zero);
        let v_quad = _mm256_fmadd_pd(
            v_held,
            v_rf,
            _mm256_mul_pd(_mm256_mul_pd(v_r, _mm256_sub_pd(v_r, v_one)), v_half),
        );
        let v_pos = _mm256_fmadd_pd(v_pf, v_quad, _mm256_fmadd_pd(v_step, v_k, v_base));
        v_k = _mm256_add_pd(v_k, v_four);
        // SAFETY: Caller proved bounds for every frame in `raw`.
        unsafe {
            sinc_eval4_from_pos_avx2::<CHUNKS>(
                win_base, rows_base, row_floats, row_chunks, half, v_pos, v_phases, v_max_p, dst,
            );
        }
    }

    let phases_f = bank_phases as f64;
    let max_p = (bank_phases - 1) as i32;
    let rf_f = ramp_frames as f64;
    let done = dst_chunks.len() * 4;
    let (rem_frames, _) = dst_rem.as_chunks_mut::<2>();
    for (j, frame) in rem_frames.iter_mut().enumerate() {
        let k = start_k + (done + j) as u64;
        let r = k.min(ramp_frames) as f64;
        let held = k.saturating_sub(ramp_frames) as f64;
        let pos =
            base_minus_lo + first_step * k as f64 + per_frame * (r * (r - 1.0) * 0.5 + held * rf_f);
        let center_i = (pos + 0.5).floor() as i32;
        let frac = pos - f64::from(center_i);
        let t = ((frac + 0.5) * phases_f).clamp(0.0, phases_f);
        let p_i = (t as i32).min(max_p);
        let a32 = (t - f64::from(p_i)) as f32;
        let from = (center_i as usize - half) * 2;
        let row = (p_i as usize) * row_floats;
        // SAFETY: Caller proved bounds for every frame in `raw`.
        let (lr0, lr1) = unsafe {
            sinc_frame_pair_avx2::<CHUNKS>(win_base.add(from), rows_base.add(row), row_chunks)
        };
        let out = _mm_fmadd_ps(_mm_set1_ps(a32), _mm_sub_ps(lr1, lr0), lr0);
        let arr: [f32; 4] = unsafe { std::mem::transmute(out) };
        *frame = [arr[0], arr[1]];
    }
}

// ---------------------------------------------------------------------------
// 3. 8-Frame-at-a-Time AVX2+FMA Ramped & Warped/ModOsc Wavetable Kernels
// ---------------------------------------------------------------------------

pub const WT_WARP_OFF: u8 = 0;
pub const WT_WARP_SYNC: u8 = 1;
pub const WT_WARP_COSINE: u8 = 2;
pub const WT_WARP_PULSE: u8 = 3;
pub const WT_WARP_SKEW_MINUS: u8 = 4;
pub const WT_WARP_SKEW_PLUS: u8 = 5;
pub const WT_WARP_SKEW_BOTH: u8 = 6;
pub const WT_WARP_BEND_MINUS: u8 = 7;
pub const WT_WARP_BEND_PLUS: u8 = 8;
pub const WT_WARP_BEND_BOTH: u8 = 9;

pub const WT_SHAPER_OFF: u8 = 0;
pub const WT_SHAPER_WINDOW: u8 = 1;
pub const WT_SHAPER_SATURATE: u8 = 2;
pub const WT_SHAPER_ARCH: u8 = 3;
pub const WT_SHAPER_PEAK: u8 = 4;
pub const WT_SHAPER_FALL: u8 = 5;

pub const WT_MOD_OFF: u8 = 0;
pub const WT_MOD_FM: u8 = 1;
pub const WT_MOD_PM: u8 = 2;
pub const WT_MOD_PM_POST: u8 = 3;
pub const WT_MOD_RING: u8 = 4;
pub const WT_MOD_MIX: u8 = 5;
pub const WT_MOD_BLEND: u8 = 6;

const WT_RING_DEPTH: f32 = 0.24;

/// Compact warp/shaper specification with optional per-sample linear ramp.
#[derive(Clone, Copy, Debug)]
pub struct WtWarpSpec {
    pub shape: u8,
    pub shaper: u8,
    pub reach: f32,
    pub amount0: f32,
    pub amount_step: f32,
}

impl WtWarpSpec {
    pub const OFF: Self = Self {
        shape: WT_WARP_OFF,
        shaper: WT_SHAPER_OFF,
        reach: 0.0,
        amount0: 0.0,
        amount_step: 0.0,
    };
}

/// Compact modulation-oscillator parameters with optional per-sample linear ramps.
#[derive(Clone, Copy, Debug)]
pub struct WtModParams<'a> {
    pub kind: u8,
    pub amount0: f32,
    pub amount_step: f32,
    pub mod_step0: f64,
    pub mod_step_inc: f64,
    pub hz0: f64,
    pub hz_step: f64,
    pub wave_table: Option<&'a [i16]>,
}

impl WtModParams<'_> {
    pub const OFF: Self = Self {
        kind: WT_MOD_OFF,
        amount0: 0.0,
        amount_step: 0.0,
        mod_step0: 0.0,
        mod_step_inc: 0.0,
        hz0: 0.0,
        hz_step: 0.0,
        wave_table: None,
    };
}

/// Constant-step wavetable renderer with per-sample linearly ramped `morph`,
/// `phase` (folded into `start_p` / `step_p`), and `total_scale`.
#[inline]
#[allow(clippy::too_many_arguments)]
pub fn wavetable_ramped_const_simd(
    s00: &[i16],
    s01: &[i16],
    s10: &[i16],
    s11: &[i16],
    morph0: f32,
    morph_step: f32,
    blend: f32,
    start_p: f64,
    step_p: f64,
    scale0: f32,
    scale_step: f32,
    fir: Option<(f32, f32)>,
    tail: &mut [f32; 4],
    last: &mut f32,
    out: &mut [[f32; 2]],
) {
    if out.is_empty() {
        return;
    }
    if !start_p.is_finite() || !step_p.is_finite() {
        out.fill([0.0; 2]);
        return;
    }
    #[cfg(target_arch = "x86_64")]
    if detect_tier() >= 2
        && !s00.is_empty()
        && s00.len().is_power_of_two()
        && s10.len() == s00.len()
        && (blend == 0.0
            || (!s01.is_empty() && s01.len().is_power_of_two() && s11.len() == s01.len()))
    {
        let (has_fir, fa, fc) = fir.map_or((false, 0.0, 0.0), |(a, c)| (true, a, c));
        macro_rules! run {
            ($hb:expr, $hf:expr) => {
                unsafe {
                    wt_ramped_loop_avx2::<$hb, $hf>(
                        s00, s01, s10, s11, morph0, morph_step, blend, start_p, step_p, scale0,
                        scale_step, fa, fc, tail, last, out,
                    )
                }
            };
        }
        match (blend != 0.0, has_fir) {
            (true, true) => run!(true, true),
            (true, false) => run!(true, false),
            (false, true) => run!(false, true),
            (false, false) => run!(false, false),
        }
        return;
    }
    let (mut mp, mut off) = (0.0, 0.0);
    wavetable_warped_mod_scalar(
        s00,
        s01,
        s10,
        s11,
        morph0,
        morph_step,
        blend,
        start_p,
        step_p,
        1.0,
        scale0,
        scale_step,
        WtWarpSpec::OFF,
        WtWarpSpec::OFF,
        WtModParams::OFF,
        fir,
        &mut mp,
        &mut off,
        tail,
        last,
        out,
    );
}

/// 8-wide AVX2+FMA warped + modulation-oscillator wavetable kernel (static or ramped).
#[inline]
#[allow(clippy::too_many_arguments)]
pub fn wavetable_warped_mod_simd(
    s00: &[i16],
    s01: &[i16],
    s10: &[i16],
    s11: &[i16],
    morph0: f32,
    morph_step: f32,
    blend: f32,
    start_p: f64,
    step_p: f64,
    scale: f32,
    gain0: f32,
    gain_step: f32,
    w1: WtWarpSpec,
    w2: WtWarpSpec,
    modp: WtModParams<'_>,
    fir: Option<(f32, f32)>,
    mod_phase: &mut f64,
    offset: &mut f64,
    tail: &mut [f32; 4],
    last: &mut f32,
    out: &mut [[f32; 2]],
) {
    if out.is_empty() {
        return;
    }
    if !start_p.is_finite() || !step_p.is_finite() {
        out.fill([0.0; 2]);
        return;
    }
    #[cfg(target_arch = "x86_64")]
    if detect_tier() >= 2
        && !s00.is_empty()
        && s00.len().is_power_of_two()
        && s10.len() == s00.len()
        && (blend == 0.0
            || (!s01.is_empty() && s01.len().is_power_of_two() && s11.len() == s01.len()))
        && modp
            .wave_table
            .is_none_or(|t| !t.is_empty() && t.len().is_power_of_two())
    {
        let (has_fir, fa, fc) = fir.map_or((false, 0.0, 0.0), |(a, c)| (true, a, c));
        macro_rules! run {
            ($hm:expr, $hb:expr, $hf:expr) => {
                unsafe {
                    wt_warped_mod_loop_avx2::<$hm, $hb, $hf>(
                        s00, s01, s10, s11, morph0, morph_step, blend, start_p, step_p, scale,
                        gain0, gain_step, w1, w2, modp, fa, fc, mod_phase, offset, tail, last, out,
                    )
                }
            };
        }
        match (morph0 != 0.0 || morph_step != 0.0, blend != 0.0, has_fir) {
            (true, true, true) => run!(true, true, true),
            (true, true, false) => run!(true, true, false),
            (true, false, true) => run!(true, false, true),
            (true, false, false) => run!(true, false, false),
            (false, true, true) => run!(false, true, true),
            (false, true, false) => run!(false, true, false),
            (false, false, true) => run!(false, false, true),
            (false, false, false) => run!(false, false, false),
        }
        return;
    }
    wavetable_warped_mod_scalar(
        s00, s01, s10, s11, morph0, morph_step, blend, start_p, step_p, scale, gain0, gain_step,
        w1, w2, modp, fir, mod_phase, offset, tail, last, out,
    );
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2,fma")]
#[inline]
unsafe fn apply_fir8_avx2(
    vs: std::arch::x86_64::__m256,
    v_fa: std::arch::x86_64::__m256,
    v_fc: std::arch::x86_64::__m256,
    v_center: std::arch::x86_64::__m256,
    tail: &mut [f32; 4],
    fir_buf: &mut [f32; 12],
) -> std::arch::x86_64::__m256 {
    use std::arch::x86_64::*;
    let s_arr: [f32; 8] = unsafe { std::mem::transmute(vs) };
    fir_buf[0] = tail[3];
    fir_buf[1] = tail[2];
    fir_buf[2] = tail[1];
    fir_buf[3] = tail[0];
    fir_buf[4..12].copy_from_slice(&s_arr);
    *tail = [s_arr[7], s_arr[6], s_arr[5], s_arr[4]];
    unsafe {
        let fp = fir_buf.as_ptr();
        let (b4, b3, b2, b1) = (
            _mm256_loadu_ps(fp),
            _mm256_loadu_ps(fp.add(1)),
            _mm256_loadu_ps(fp.add(2)),
            _mm256_loadu_ps(fp.add(3)),
        );
        _mm256_fmadd_ps(
            v_fc,
            _mm256_add_ps(vs, b4),
            _mm256_fmadd_ps(v_fa, _mm256_add_ps(b1, b3), _mm256_mul_ps(v_center, b2)),
        )
    }
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2,fma")]
#[inline]
unsafe fn store_stereo8_avx2(vy: std::arch::x86_64::__m256, dst8: &mut [[f32; 2]; 8]) {
    use std::arch::x86_64::*;
    let (lo, hi) = (_mm256_unpacklo_ps(vy, vy), _mm256_unpackhi_ps(vy, vy));
    let (out_lo, out_hi) = (
        _mm256_permute2f128_ps::<0x20>(lo, hi),
        _mm256_permute2f128_ps::<0x31>(lo, hi),
    );
    let (d_chunks, _) = dst8.as_flattened_mut().as_chunks_mut::<8>();
    if let [d0, d1] = d_chunks {
        *d0 = unsafe { std::mem::transmute::<__m256, [f32; 8]>(out_lo) };
        *d1 = unsafe { std::mem::transmute::<__m256, [f32; 8]>(out_hi) };
    }
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2,fma")]
#[inline]
fn sin_turns8_avx2(u: std::arch::x86_64::__m256) -> std::arch::x86_64::__m256 {
    use std::arch::x86_64::*;
    let u = _mm256_sub_ps(u, _mm256_floor_ps(u));
    let m1 = _mm256_cmp_ps::<_CMP_LT_OQ>(u, _mm256_set1_ps(0.25));
    let m2 = _mm256_cmp_ps::<_CMP_LT_OQ>(u, _mm256_set1_ps(0.75));
    let t = _mm256_blendv_ps(
        _mm256_blendv_ps(
            _mm256_sub_ps(u, _mm256_set1_ps(1.0)),
            _mm256_sub_ps(_mm256_set1_ps(0.5), u),
            m2,
        ),
        u,
        m1,
    );
    let x = _mm256_mul_ps(t, _mm256_set1_ps(std::f32::consts::TAU));
    let x2 = _mm256_mul_ps(x, x);
    let p = _mm256_fmadd_ps(
        _mm256_set1_ps(-2.505_210_8e-8),
        x2,
        _mm256_set1_ps(2.755_731_9e-6),
    );
    let p = _mm256_fmadd_ps(p, x2, _mm256_set1_ps(-1.984_127e-4));
    let p = _mm256_fmadd_ps(p, x2, _mm256_set1_ps(8.333_333e-3));
    let p = _mm256_fmadd_ps(p, x2, _mm256_set1_ps(-1.666_666_7e-1));
    _mm256_mul_ps(x, _mm256_fmadd_ps(p, x2, _mm256_set1_ps(1.0)))
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2,fma")]
#[inline]
unsafe fn eval_mod_wave8_avx2(
    wave_table: Option<&[i16]>,
    vp_mod: std::arch::x86_64::__m256,
) -> std::arch::x86_64::__m256 {
    use std::arch::x86_64::*;
    let Some(tbl) = wave_table else {
        return sin_turns8_avx2(vp_mod);
    };
    let (mask, ptr) = (tbl.len() - 1, tbl.as_ptr());
    let v_at = _mm256_mul_ps(vp_mod, _mm256_set1_ps(tbl.len() as f32));
    let v_ii = _mm256_cvttps_epi32(v_at);
    let vf = _mm256_sub_ps(v_at, _mm256_cvtepi32_ps(v_ii));
    let ii: [i32; 8] = unsafe { std::mem::transmute(v_ii) };
    let (mut a, mut b) = ([0.0f32; 8], [0.0f32; 8]);
    for k in 0..8 {
        let i = (ii[k] as usize) & mask;
        unsafe {
            a[k] = f32::from(*ptr.add(i));
            b[k] = f32::from(*ptr.add((i + 1) & mask));
        }
    }
    let (va, vb): (__m256, __m256) = unsafe { (std::mem::transmute(a), std::mem::transmute(b)) };
    _mm256_mul_ps(
        _mm256_fmadd_ps(vf, _mm256_sub_ps(vb, va), va),
        _mm256_set1_ps(1.0 / 32767.0),
    )
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2,fma")]
#[inline]
fn warp8_avx2(
    shape: u8,
    reach: f32,
    vp: std::arch::x86_64::__m256,
    va: std::arch::x86_64::__m256,
) -> std::arch::x86_64::__m256 {
    use std::arch::x86_64::*;
    if shape == WT_WARP_OFF {
        return vp;
    }
    let (v0, v1) = (_mm256_setzero_ps(), _mm256_set1_ps(1.0));
    let p = _mm256_min_ps(_mm256_max_ps(vp, v0), v1);
    let a = _mm256_min_ps(_mm256_max_ps(va, v0), v1);
    match shape {
        WT_WARP_SYNC => {
            let t = _mm256_mul_ps(
                _mm256_fmadd_ps(
                    _mm256_mul_ps(_mm256_mul_ps(a, a), a),
                    _mm256_set1_ps(15.0),
                    v1,
                ),
                p,
            );
            _mm256_sub_ps(t, _mm256_floor_ps(t))
        }
        WT_WARP_COSINE => {
            let vh = _mm256_set1_ps(0.5);
            let c = _mm256_mul_ps(
                _mm256_sub_ps(
                    v1,
                    sin_turns8_avx2(_mm256_fmadd_ps(p, vh, _mm256_set1_ps(0.25))),
                ),
                vh,
            );
            _mm256_fmadd_ps(a, _mm256_sub_ps(c, p), p)
        }
        WT_WARP_PULSE => {
            let r = _mm256_div_ps(p, _mm256_fnmadd_ps(a, _mm256_set1_ps(0.9375), v1));
            _mm256_and_ps(r, _mm256_cmp_ps::<_CMP_LT_OQ>(r, v1))
        }
        WT_WARP_SKEW_MINUS | WT_WARP_SKEW_PLUS | WT_WARP_SKEW_BOTH => {
            let lean = match shape {
                WT_WARP_SKEW_MINUS => _mm256_sub_ps(v0, a),
                WT_WARP_SKEW_PLUS => a,
                _ => _mm256_fmadd_ps(a, _mm256_set1_ps(2.0), _mm256_set1_ps(-1.0)),
            };
            let off = _mm256_mul_ps(lean, _mm256_set1_ps(reach));
            let vh = _mm256_set1_ps(0.5);
            let lo = _mm256_div_ps(p, _mm256_add_ps(v1, off));
            let hi = _mm256_add_ps(
                _mm256_div_ps(_mm256_sub_ps(p, v1), _mm256_sub_ps(v1, off)),
                v1,
            );
            _mm256_blendv_ps(
                hi,
                lo,
                _mm256_cmp_ps::<_CMP_LT_OQ>(p, _mm256_fmadd_ps(off, vh, vh)),
            )
        }
        WT_WARP_BEND_MINUS | WT_WARP_BEND_PLUS | WT_WARP_BEND_BOTH => {
            let lean = match shape {
                WT_WARP_BEND_MINUS => _mm256_sub_ps(v0, a),
                WT_WARP_BEND_PLUS => a,
                _ => _mm256_fmadd_ps(a, _mm256_set1_ps(2.0), _mm256_set1_ps(-1.0)),
            };
            let bend = _mm256_mul_ps(lean, _mm256_set1_ps(0.9));
            let vh = _mm256_set1_ps(0.5);
            let abs_pm = _mm256_andnot_ps(_mm256_set1_ps(-0.0), _mm256_sub_ps(p, vh));
            let den = _mm256_fmadd_ps(
                abs_pm,
                _mm256_mul_ps(bend, _mm256_set1_ps(4.0)),
                _mm256_sub_ps(_mm256_sub_ps(v0, bend), v1),
            );
            let num = _mm256_mul_ps(
                _mm256_sub_ps(_mm256_add_ps(p, p), v1),
                _mm256_sub_ps(bend, v1),
            );
            _mm256_fmadd_ps(_mm256_div_ps(vh, den), num, vh)
        }
        _ => p,
    }
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2,fma")]
#[inline]
fn shape8_avx2(
    shaper: u8,
    vp: std::arch::x86_64::__m256,
    va: std::arch::x86_64::__m256,
    vs: std::arch::x86_64::__m256,
) -> std::arch::x86_64::__m256 {
    use std::arch::x86_64::*;
    let v1 = _mm256_set1_ps(1.0);
    match shaper {
        WT_SHAPER_OFF => vs,
        WT_SHAPER_WINDOW => {
            let x = _mm256_min_ps(vp, _mm256_sub_ps(v1, vp));
            let v32 = _mm256_set1_ps(32.0);
            let lo = _mm256_mul_ps(_mm256_mul_ps(_mm256_mul_ps(x, x), x), v32);
            let d = _mm256_sub_ps(_mm256_set1_ps(0.5), x);
            let hi = _mm256_fnmadd_ps(_mm256_mul_ps(_mm256_mul_ps(d, d), d), v32, v1);
            _mm256_mul_ps(
                _mm256_blendv_ps(lo, hi, _mm256_cmp_ps::<_CMP_GT_OQ>(x, _mm256_set1_ps(0.25))),
                vs,
            )
        }
        WT_SHAPER_SATURATE => {
            let drv = _mm256_fmadd_ps(_mm256_mul_ps(va, va), _mm256_set1_ps(8.0), v1);
            _mm256_max_ps(
                _mm256_set1_ps(-1.0),
                _mm256_min_ps(v1, _mm256_mul_ps(drv, vs)),
            )
        }
        WT_SHAPER_ARCH => {
            _mm256_mul_ps(sin_turns8_avx2(_mm256_mul_ps(vp, _mm256_set1_ps(0.5))), vs)
        }
        WT_SHAPER_PEAK => {
            let p2 = _mm256_add_ps(vp, vp);
            _mm256_mul_ps(
                _mm256_min_ps(p2, _mm256_sub_ps(_mm256_set1_ps(2.0), p2)),
                vs,
            )
        }
        WT_SHAPER_FALL => _mm256_mul_ps(_mm256_sub_ps(v1, vp), vs),
        _ => vs,
    }
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2,fma")]
#[allow(clippy::too_many_arguments)]
unsafe fn wt_ramped_loop_avx2<const HAS_BLEND: bool, const HAS_FIR: bool>(
    s00: &[i16],
    s01: &[i16],
    s10: &[i16],
    s11: &[i16],
    morph0: f32,
    morph_step: f32,
    blend: f32,
    start_p: f64,
    step_p: f64,
    scale0: f32,
    scale_step: f32,
    fa: f32,
    fc: f32,
    tail: &mut [f32; 4],
    last: &mut f32,
    out: &mut [[f32; 2]],
) {
    use std::arch::x86_64::*;
    let (p00, p10, len0_f, mask0) = (s00.as_ptr(), s10.as_ptr(), s00.len() as f32, s00.len() - 1);
    let (p01, p11, len1_f, mask1) = (
        s01.as_ptr(),
        s11.as_ptr(),
        s01.len() as f32,
        s01.len().saturating_sub(1),
    );
    let v_lane = _mm256_setr_ps(0.0, 1.0, 2.0, 3.0, 4.0, 5.0, 6.0, 7.0);
    let mut v_morph = _mm256_fmadd_ps(_mm256_set1_ps(morph_step), v_lane, _mm256_set1_ps(morph0));
    let mut v_scale = _mm256_fmadd_ps(_mm256_set1_ps(scale_step), v_lane, _mm256_set1_ps(scale0));
    let (v_mi, v_si, v_blend) = (
        _mm256_set1_ps(morph_step * 8.0),
        _mm256_set1_ps(scale_step * 8.0),
        _mm256_set1_ps(blend),
    );
    let (v_fa, v_fc, v_center) = (
        _mm256_set1_ps(fa),
        _mm256_set1_ps(fc),
        _mm256_set1_ps(1.0 - 2.0 * (fa + fc)),
    );
    let (v_start, v_step, v_eight) = (
        _mm256_set1_pd(start_p),
        _mm256_set1_pd(step_p),
        _mm256_set1_pd(8.0),
    );
    let (mut v_lo, mut v_hi) = (
        _mm256_setr_pd(0.0, 1.0, 2.0, 3.0),
        _mm256_setr_pd(4.0, 5.0, 6.0, 7.0),
    );
    let mut fir_buf = [0.0f32; 12];
    let mut cur_last = *last;

    let (chunks8, rem) = out.as_chunks_mut::<8>();
    for dst8 in chunks8.iter_mut() {
        let (r0, r1) = (
            _mm256_fmadd_pd(v_step, v_lo, v_start),
            _mm256_fmadd_pd(v_step, v_hi, v_start),
        );
        let p0 = _mm256_cvtpd_ps(_mm256_sub_pd(r0, _mm256_floor_pd(r0)));
        let p1 = _mm256_cvtpd_ps(_mm256_sub_pd(r1, _mm256_floor_pd(r1)));
        let vp = _mm256_insertf128_ps::<1>(_mm256_castps128_ps256(p0), p1);
        v_lo = _mm256_add_pd(v_lo, v_eight);
        v_hi = _mm256_add_pd(v_hi, v_eight);
        let mut u = unsafe { eval_wt_level8::<true>(p00, p10, len0_f, mask0, vp, v_morph) };
        if HAS_BLEND {
            let a1 = unsafe { eval_wt_level8::<true>(p01, p11, len1_f, mask1, vp, v_morph) };
            u = _mm256_fmadd_ps(v_blend, _mm256_sub_ps(a1, u), u);
        }
        let vs = _mm256_mul_ps(u, v_scale);
        v_morph = _mm256_add_ps(v_morph, v_mi);
        v_scale = _mm256_add_ps(v_scale, v_si);
        let s_arr: [f32; 8] = unsafe { std::mem::transmute(vs) };
        cur_last = s_arr[7];
        let vy = if HAS_FIR {
            unsafe { apply_fir8_avx2(vs, v_fa, v_fc, v_center, tail, &mut fir_buf) }
        } else {
            vs
        };
        unsafe { store_stereo8_avx2(vy, dst8) };
    }
    *last = cur_last;
    if !rem.is_empty() {
        let done = chunks8.len() * 8;
        let rem_start = start_p + step_p * done as f64;
        let (mut mp, mut off) = (0.0, 0.0);
        wavetable_warped_mod_scalar(
            s00,
            s01,
            s10,
            s11,
            morph0 + morph_step * done as f32,
            morph_step,
            blend,
            rem_start - rem_start.floor(),
            step_p,
            1.0,
            scale0 + scale_step * done as f32,
            scale_step,
            WtWarpSpec::OFF,
            WtWarpSpec::OFF,
            WtModParams::OFF,
            HAS_FIR.then_some((fa, fc)),
            &mut mp,
            &mut off,
            tail,
            last,
            rem,
        );
    }
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2,fma")]
#[allow(clippy::too_many_arguments)]
unsafe fn wt_warped_mod_loop_avx2<
    const HAS_MORPH: bool,
    const HAS_BLEND: bool,
    const HAS_FIR: bool,
>(
    s00: &[i16],
    s01: &[i16],
    s10: &[i16],
    s11: &[i16],
    morph0: f32,
    morph_step: f32,
    blend: f32,
    start_p: f64,
    step_p: f64,
    scale: f32,
    gain0: f32,
    gain_step: f32,
    w1: WtWarpSpec,
    w2: WtWarpSpec,
    modp: WtModParams<'_>,
    fa: f32,
    fc: f32,
    mod_phase: &mut f64,
    offset: &mut f64,
    tail: &mut [f32; 4],
    last: &mut f32,
    out: &mut [[f32; 2]],
) {
    use std::arch::x86_64::*;
    let (p00, p10, len0_f, mask0) = (s00.as_ptr(), s10.as_ptr(), s00.len() as f32, s00.len() - 1);
    let (p01, p11, len1_f, mask1) = (
        s01.as_ptr(),
        s11.as_ptr(),
        s01.len() as f32,
        s01.len().saturating_sub(1),
    );
    let v_lane = _mm256_setr_ps(0.0, 1.0, 2.0, 3.0, 4.0, 5.0, 6.0, 7.0);
    let mut v_morph = _mm256_fmadd_ps(_mm256_set1_ps(morph_step), v_lane, _mm256_set1_ps(morph0));
    let mut v_gain = _mm256_fmadd_ps(_mm256_set1_ps(gain_step), v_lane, _mm256_set1_ps(gain0));
    let mut v_w1a = _mm256_fmadd_ps(
        _mm256_set1_ps(w1.amount_step),
        v_lane,
        _mm256_set1_ps(w1.amount0),
    );
    let mut v_w2a = _mm256_fmadd_ps(
        _mm256_set1_ps(w2.amount_step),
        v_lane,
        _mm256_set1_ps(w2.amount0),
    );
    let mut v_ma = _mm256_fmadd_ps(
        _mm256_set1_ps(modp.amount_step),
        v_lane,
        _mm256_set1_ps(modp.amount0),
    );
    let (v_scale, v_blend) = (_mm256_set1_ps(scale), _mm256_set1_ps(blend));
    let (v_fa, v_fc, v_center) = (
        _mm256_set1_ps(fa),
        _mm256_set1_ps(fc),
        _mm256_set1_ps(1.0 - 2.0 * (fa + fc)),
    );
    let nonlinear = w1.shaper == WT_SHAPER_SATURATE || w2.shaper == WT_SHAPER_SATURATE;
    let (v_start, v_step, v_eight) = (
        _mm256_set1_pd(start_p),
        _mm256_set1_pd(step_p),
        _mm256_set1_pd(8.0),
    );
    let (mut v_lo, mut v_hi) = (
        _mm256_setr_pd(0.0, 1.0, 2.0, 3.0),
        _mm256_setr_pd(4.0, 5.0, 6.0, 7.0),
    );
    let (mut cur_mp, mut cur_off, mut cur_ms, mut cur_hz) =
        (*mod_phase, *offset, modp.mod_step0, modp.hz0);
    let mut cur_last = *last;
    let mut fir_buf = [0.0f32; 12];

    let (chunks8, rem) = out.as_chunks_mut::<8>();
    for dst8 in chunks8.iter_mut() {
        let v_a = _mm256_min_ps(
            _mm256_max_ps(v_ma, _mm256_setzero_ps()),
            _mm256_set1_ps(1.0),
        );
        let vm = if modp.kind != WT_MOD_OFF {
            let mut mp_arr = [0.0f32; 8];
            for slot in &mut mp_arr {
                *slot = cur_mp as f32;
                let rp = cur_mp + cur_ms;
                cur_mp = rp - rp.floor();
                cur_ms += modp.mod_step_inc;
            }
            unsafe { eval_mod_wave8_avx2(modp.wave_table, std::mem::transmute(mp_arr)) }
        } else {
            let rp = cur_mp + cur_ms * 8.0 + modp.mod_step_inc * 28.0;
            cur_mp = rp - rp.floor();
            cur_ms += modp.mod_step_inc * 8.0;
            _mm256_setzero_ps()
        };
        let (off_lo, off_hi) = if modp.kind == WT_MOD_FM {
            let (m_arr, a_arr): ([f32; 8], [f32; 8]) =
                unsafe { (std::mem::transmute(vm), std::mem::transmute(v_a)) };
            let mut off_arr = [0.0f64; 8];
            for k in 0..8 {
                off_arr[k] = cur_off;
                let d = cur_hz * f64::from(a_arr[k]) * f64::from(m_arr[k]);
                if d != 0.0 && d.is_finite() {
                    let ro = cur_off + d;
                    cur_off = ro - ro.floor();
                }
                cur_hz += modp.hz_step;
            }
            unsafe {
                (
                    _mm256_loadu_pd(off_arr.as_ptr()),
                    _mm256_loadu_pd(off_arr.as_ptr().add(4)),
                )
            }
        } else {
            cur_hz += modp.hz_step * 8.0;
            let vo = _mm256_set1_pd(cur_off);
            (vo, vo)
        };
        let mut r0 = _mm256_add_pd(_mm256_fmadd_pd(v_step, v_lo, v_start), off_lo);
        let mut r1 = _mm256_add_pd(_mm256_fmadd_pd(v_step, v_hi, v_start), off_hi);
        if modp.kind == WT_MOD_PM {
            let pm = _mm256_mul_ps(v_a, vm);
            r0 = _mm256_add_pd(r0, _mm256_cvtps_pd(_mm256_extractf128_ps::<0>(pm)));
            r1 = _mm256_add_pd(r1, _mm256_cvtps_pd(_mm256_extractf128_ps::<1>(pm)));
        }
        v_lo = _mm256_add_pd(v_lo, v_eight);
        v_hi = _mm256_add_pd(v_hi, v_eight);
        let vp = _mm256_insertf128_ps::<1>(
            _mm256_castps128_ps256(_mm256_cvtpd_ps(_mm256_sub_pd(r0, _mm256_floor_pd(r0)))),
            _mm256_cvtpd_ps(_mm256_sub_pd(r1, _mm256_floor_pd(r1))),
        );
        let vwarped = warp8_avx2(
            w2.shape,
            w2.reach,
            warp8_avx2(w1.shape, w1.reach, vp, v_w1a),
            v_w2a,
        );
        let vq = if modp.kind == WT_MOD_PM_POST {
            let rq = _mm256_fmadd_ps(v_a, vm, vwarped);
            _mm256_sub_ps(rq, _mm256_floor_ps(rq))
        } else {
            vwarped
        };
        let mut u = unsafe { eval_wt_level8::<HAS_MORPH>(p00, p10, len0_f, mask0, vq, v_morph) };
        if HAS_BLEND {
            let a1 = unsafe { eval_wt_level8::<HAS_MORPH>(p01, p11, len1_f, mask1, vq, v_morph) };
            u = _mm256_fmadd_ps(v_blend, _mm256_sub_ps(a1, u), u);
        }
        let mut vs = if nonlinear {
            _mm256_mul_ps(u, v_scale)
        } else {
            _mm256_mul_ps(u, _mm256_mul_ps(v_scale, v_gain))
        };
        if w1.shaper != WT_SHAPER_OFF {
            vs = shape8_avx2(w1.shaper, vp, v_w1a, vs);
        }
        if w2.shaper != WT_SHAPER_OFF {
            vs = shape8_avx2(w2.shaper, vp, v_w2a, vs);
        }
        if nonlinear {
            vs = _mm256_mul_ps(vs, v_gain);
        }
        cur_last = unsafe { std::mem::transmute::<__m256, [f32; 8]>(vs) }[7];
        vs = match modp.kind {
            WT_MOD_RING => _mm256_mul_ps(
                vs,
                _mm256_fmadd_ps(
                    _mm256_mul_ps(_mm256_set1_ps(WT_RING_DEPTH), v_a),
                    vm,
                    _mm256_sub_ps(_mm256_set1_ps(1.0), v_a),
                ),
            ),
            WT_MOD_MIX => _mm256_fmadd_ps(
                _mm256_mul_ps(_mm256_set1_ps(2.0), _mm256_mul_ps(v_a, v_gain)),
                vm,
                vs,
            ),
            WT_MOD_BLEND => _mm256_fmadd_ps(_mm256_sub_ps(_mm256_mul_ps(v_gain, vm), vs), v_a, vs),
            _ => vs,
        };
        let vy = if HAS_FIR {
            unsafe { apply_fir8_avx2(vs, v_fa, v_fc, v_center, tail, &mut fir_buf) }
        } else {
            vs
        };
        unsafe { store_stereo8_avx2(vy, dst8) };
        v_morph = _mm256_add_ps(v_morph, _mm256_set1_ps(morph_step * 8.0));
        v_gain = _mm256_add_ps(v_gain, _mm256_set1_ps(gain_step * 8.0));
        v_w1a = _mm256_add_ps(v_w1a, _mm256_set1_ps(w1.amount_step * 8.0));
        v_w2a = _mm256_add_ps(v_w2a, _mm256_set1_ps(w2.amount_step * 8.0));
        v_ma = _mm256_add_ps(v_ma, _mm256_set1_ps(modp.amount_step * 8.0));
    }
    *mod_phase = cur_mp;
    *offset = cur_off;
    *last = cur_last;
    if !rem.is_empty() {
        let done = chunks8.len() * 8;
        let rem_start = start_p + step_p * done as f64;
        let fd = done as f32;
        wavetable_warped_mod_scalar(
            s00,
            s01,
            s10,
            s11,
            morph0 + morph_step * fd,
            morph_step,
            blend,
            rem_start - rem_start.floor(),
            step_p,
            scale,
            gain0 + gain_step * fd,
            gain_step,
            WtWarpSpec {
                amount0: w1.amount0 + w1.amount_step * fd,
                ..w1
            },
            WtWarpSpec {
                amount0: w2.amount0 + w2.amount_step * fd,
                ..w2
            },
            WtModParams {
                amount0: modp.amount0 + modp.amount_step * fd,
                mod_step0: cur_ms,
                hz0: cur_hz,
                ..modp
            },
            HAS_FIR.then_some((fa, fc)),
            mod_phase,
            offset,
            tail,
            last,
            rem,
        );
    }
}

#[inline]
fn read_morphed_scalar(s0: &[i16], s1: &[i16], morph: f32, q: f32) -> f32 {
    if s0.is_empty() || s1.len() != s0.len() || !q.is_finite() {
        return 0.0;
    }
    let q = q - q.floor();
    let mask = s0.len() - 1;
    let at = s0.len() as f32 * q;
    let ii = at as i32;
    let (i, f) = (ii as usize, at - ii as f32);
    let tap = |k: usize| {
        let idx = k & mask;
        let a = f32::from(s0[idx]);
        if morph == 0.0 {
            a
        } else {
            a + (f32::from(s1[idx]) - a) * morph
        }
    };
    let (y0, y1, y2, y3) = (
        tap(i.wrapping_sub(1)),
        tap(i),
        tap(i.wrapping_add(1)),
        tap(i.wrapping_add(2)),
    );
    let c1 = 0.5 * (y2 - y0);
    let c2 = y0 - 2.5 * y1 + 2.0 * y2 - 0.5 * y3;
    let c3 = 1.5 * (y1 - y2) + 0.5 * (y3 - y0);
    ((c3 * f + c2) * f + c1) * f + y1
}

fn warp_scalar(shape: u8, reach: f32, p: f32, a: f32) -> f32 {
    if shape == WT_WARP_OFF {
        return p;
    }
    let p = if p.is_finite() {
        p.clamp(0.0, 1.0)
    } else {
        0.0
    };
    let a = if a.is_finite() {
        a.clamp(0.0, 1.0)
    } else {
        0.0
    };
    let lean = |s: u8| {
        if s == WT_WARP_SKEW_MINUS || s == WT_WARP_BEND_MINUS {
            -a
        } else if s == WT_WARP_SKEW_PLUS || s == WT_WARP_BEND_PLUS {
            a
        } else {
            (a - 0.5) * 2.0
        }
    };
    match shape {
        WT_WARP_SYNC => ((a * a * a * 15.0 + 1.0) * p) % 1.0,
        WT_WARP_COSINE => ((1.0 - (p * std::f32::consts::PI).cos()) * 0.5 - p) * a + p,
        WT_WARP_PULSE => {
            let r = p / (1.0 - a * 0.9375);
            if r < 1.0 { r } else { 0.0 }
        }
        WT_WARP_SKEW_MINUS | WT_WARP_SKEW_PLUS | WT_WARP_SKEW_BOTH => {
            let off = lean(shape) * reach;
            if p < 0.5 + off * 0.5 {
                p / (1.0 + off)
            } else {
                (p - 1.0) / (1.0 - off) + 1.0
            }
        }
        WT_WARP_BEND_MINUS | WT_WARP_BEND_PLUS | WT_WARP_BEND_BOTH => {
            let bend = lean(shape) * 0.9;
            let den = (p - 0.5).abs() * (bend * 4.0) - bend - 1.0;
            (0.5 / den) * ((p + p - 1.0) * (bend - 1.0)) + 0.5
        }
        _ => p,
    }
}

fn shape_scalar(shaper: u8, p: f32, a: f32, s: f32) -> f32 {
    match shaper {
        WT_SHAPER_WINDOW => {
            let x = if p > 0.5 { 1.0 - p } else { p };
            (if x > 0.25 {
                1.0 - (0.5 - x).powi(3) * 32.0
            } else {
                x.powi(3) * 32.0
            }) * s
        }
        WT_SHAPER_SATURATE => ((a * a * 8.0 + 1.0) * s).clamp(-1.0, 1.0),
        WT_SHAPER_ARCH => (p * std::f32::consts::PI).sin() * s,
        WT_SHAPER_PEAK => (if p < 0.5 { p + p } else { 2.0 - (p + p) }) * s,
        WT_SHAPER_FALL => (1.0 - p) * s,
        _ => s,
    }
}

#[allow(clippy::too_many_arguments)]
fn wavetable_warped_mod_scalar(
    s00: &[i16],
    s01: &[i16],
    s10: &[i16],
    s11: &[i16],
    morph0: f32,
    morph_step: f32,
    blend: f32,
    start_p: f64,
    step_p: f64,
    scale: f32,
    gain0: f32,
    gain_step: f32,
    w1: WtWarpSpec,
    w2: WtWarpSpec,
    modp: WtModParams<'_>,
    fir: Option<(f32, f32)>,
    mod_phase: &mut f64,
    offset: &mut f64,
    tail: &mut [f32; 4],
    last: &mut f32,
    out: &mut [[f32; 2]],
) {
    let fir_c = fir.map(|(fa, fc)| (fa, fc, 1.0 - 2.0 * (fa + fc)));
    let [mut x1, mut x2, mut x3, mut x4] = *tail;
    let (mut cur_last, mut cur_mp, mut cur_off) = (*last, *mod_phase, *offset);
    for (i, frame) in out.iter_mut().enumerate() {
        let fi = i as f32;
        let (morph, gain) = (morph0 + morph_step * fi, gain0 + gain_step * fi);
        let (w1a, w2a) = (
            w1.amount0 + w1.amount_step * fi,
            w2.amount0 + w2.amount_step * fi,
        );
        let a = (modp.amount0 + modp.amount_step * fi).clamp(0.0, 1.0);
        let m = if modp.kind != WT_MOD_OFF {
            match modp.wave_table {
                Some(tbl) if !tbl.is_empty() => {
                    let at = cur_mp.rem_euclid(1.0) * tbl.len() as f64;
                    let (idx, mask) = (at as usize, tbl.len() - 1);
                    let (a0, a1) = (
                        f64::from(tbl[idx & mask]) / 32767.0,
                        f64::from(tbl[(idx + 1) & mask]) / 32767.0,
                    );
                    a0 + (a1 - a0) * at.fract()
                }
                _ => (std::f64::consts::TAU * cur_mp).sin(),
            }
        } else {
            0.0
        };
        let raw_p = start_p
            + step_p * i as f64
            + cur_off
            + if modp.kind == WT_MOD_PM {
                f64::from(a) * m
            } else {
                0.0
            };
        let p = (raw_p - raw_p.floor()) as f32;
        let warped = warp_scalar(
            w2.shape,
            w2.reach,
            warp_scalar(w1.shape, w1.reach, p, w1a),
            w2a,
        );
        let q = if modp.kind == WT_MOD_PM_POST {
            let rq = f64::from(warped) + f64::from(a) * m;
            (rq - rq.floor()) as f32
        } else {
            warped
        };
        let a0 = read_morphed_scalar(s00, s10, morph, q);
        let unscaled = if blend != 0.0 {
            a0 + (read_morphed_scalar(s01, s11, morph, q) - a0) * blend
        } else {
            a0
        };
        let s = shape_scalar(
            w2.shaper,
            p,
            w2a,
            shape_scalar(w1.shaper, p, w1a, unscaled * scale),
        ) * gain;
        cur_last = s;
        let m32 = m as f32;
        let s = match modp.kind {
            WT_MOD_RING => s * (1.0 - a + WT_RING_DEPTH * a * m32),
            WT_MOD_MIX => s + 2.0 * a * gain * m32,
            WT_MOD_BLEND => s + (gain * m32 - s) * a,
            _ => s,
        };
        if modp.kind == WT_MOD_FM {
            let d = (modp.hz0 + modp.hz_step * i as f64) * f64::from(a) * m;
            if d != 0.0 && d.is_finite() {
                let ro = cur_off + d;
                cur_off = ro - ro.floor();
            }
        }
        let rp = cur_mp + modp.mod_step0 + modp.mod_step_inc * i as f64;
        if rp.is_finite() {
            cur_mp = rp - rp.floor();
        }
        let y = match fir_c {
            Some((fa, fc, center)) => {
                let y = fc * (s + x4) + fa * (x1 + x3) + center * x2;
                x4 = x3;
                x3 = x2;
                x2 = x1;
                x1 = s;
                y
            }
            None => s,
        };
        *frame = [y, y];
    }
    *mod_phase = cur_mp;
    *offset = cur_off;
    *tail = [x1, x2, x3, x4];
    *last = cur_last;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wavetable_8x_avx2_matches_scalar() {
        let s00: Vec<i16> = (0..256)
            .map(|i| ((std::f32::consts::TAU * i as f32 / 256.0).sin() * 20_000.0) as i16)
            .collect();
        let s01: Vec<i16> = (0..128)
            .map(|i| ((std::f32::consts::TAU * i as f32 / 128.0).sin() * 18_000.0) as i16)
            .collect();
        let s10: Vec<i16> = (0..256)
            .map(|i| ((std::f32::consts::TAU * 2.0 * i as f32 / 256.0).cos() * 19_000.0) as i16)
            .collect();
        let s11: Vec<i16> = (0..128)
            .map(|i| ((std::f32::consts::TAU * 2.0 * i as f32 / 128.0).cos() * 17_000.0) as i16)
            .collect();
        let mut out_simd = vec![[0.0f32; 2]; 259];
        let mut out_ref = vec![[0.0f32; 2]; 259];
        let mut tail_s = [0.0f32; 4];
        let mut tail_r = [0.0f32; 4];
        let mut last_s = 0.0f32;
        let mut last_r = 0.0f32;
        wavetable_fast_const_simd(
            &s00,
            &s01,
            &s10,
            &s11,
            0.37,
            0.42,
            false,
            0.123,
            0.0173,
            1.0 / 32768.0,
            Some((0.120_806, -0.010_462)),
            &mut tail_s,
            &mut last_s,
            &mut out_simd,
        );
        super::super::wavetable_fast_const(
            &s00,
            &s01,
            &s10,
            &s11,
            0.37,
            0.42,
            false,
            0.123,
            0.0173,
            1.0 / 32768.0,
            Some((0.120_806, -0.010_462)),
            &mut tail_r,
            &mut last_r,
            &mut out_ref,
        );
        let worst = out_simd
            .iter()
            .flatten()
            .zip(out_ref.iter().flatten())
            .map(|(a, b)| (a - b).abs())
            .fold(0.0f32, f32::max);
        assert!(worst < 1e-6, "wavetable SIMD mismatch: {worst:e}");
        assert!((last_s - last_r).abs() < 1e-6);
        for (a, b) in tail_s.iter().zip(tail_r.iter()) {
            assert!((a - b).abs() < 1e-6);
        }
    }

    #[test]
    fn sinc_4x_const_and_ramped_match_scalar() {
        let win: Vec<[f32; 2]> = (0..1024)
            .map(|i| [(i as f32 * 0.11).sin(), (i as f32 * 0.17).cos()])
            .collect();
        let bank_phases = 128usize;
        let chunks_per_row = 4usize;
        let half = 7usize;
        let padded_frames = 16usize;
        let rows: Vec<[f32; 8]> = (0..(bank_phases + 1) * chunks_per_row)
            .map(|i| std::array::from_fn(|j| ((i * 8 + j) as f32 * 0.03).sin() * 0.05))
            .collect();

        let mut out_s = vec![[0.0f32; 2]; 259];
        let mut out_r = vec![[0.0f32; 2]; 259];
        let gs = sinc_const_stereo_fast(
            &win,
            &mut out_s,
            &rows,
            bank_phases,
            chunks_per_row,
            half,
            padded_frames,
            32.25,
            1.498,
        );
        let gr = super::super::sinc_const_stereo(
            &win,
            &mut out_r,
            &rows,
            bank_phases,
            chunks_per_row,
            half,
            padded_frames,
            32.25,
            1.498,
        );
        assert_eq!(gs, gr);
        let worst = out_s
            .iter()
            .flatten()
            .zip(out_r.iter().flatten())
            .map(|(a, b)| (a - b).abs())
            .fold(0.0f32, f32::max);
        assert!(worst < 1e-6, "sinc_const mismatch: {worst:e}");

        let mut rs = vec![[0.0f32; 2]; 259];
        let mut rr = vec![[0.0f32; 2]; 259];
        let g1 = sinc_ramped_bank_stereo_fast(
            &win,
            &mut rs,
            &rows,
            bank_phases,
            chunks_per_row,
            half,
            padded_frames,
            20.5,
            1.2,
            0.0007,
            200,
            10,
        );
        let g2 = super::super::sinc_ramped_bank_stereo(
            &win,
            &mut rr,
            &rows,
            bank_phases,
            chunks_per_row,
            half,
            padded_frames,
            20.5,
            1.2,
            0.0007,
            200,
            10,
        );
        assert_eq!(g1, g2);
        let worst_r = rs
            .iter()
            .flatten()
            .zip(rr.iter().flatten())
            .map(|(a, b)| (a - b).abs())
            .fold(0.0f32, f32::max);
        assert!(worst_r < 1e-6, "sinc_ramped mismatch: {worst_r:e}");
    }

    #[test]
    fn wavetable_ramped_8x_avx2_matches_scalar() {
        let s00: Vec<i16> = (0..256)
            .map(|i| ((std::f32::consts::TAU * i as f32 / 256.0).sin() * 20_000.0) as i16)
            .collect();
        let s01: Vec<i16> = (0..128)
            .map(|i| ((std::f32::consts::TAU * i as f32 / 128.0).sin() * 18_000.0) as i16)
            .collect();
        let s10: Vec<i16> = (0..256)
            .map(|i| ((std::f32::consts::TAU * 2.0 * i as f32 / 256.0).cos() * 19_000.0) as i16)
            .collect();
        let s11: Vec<i16> = (0..128)
            .map(|i| ((std::f32::consts::TAU * 2.0 * i as f32 / 128.0).cos() * 17_000.0) as i16)
            .collect();
        let (mut os, mut or) = (vec![[0.0f32; 2]; 131], vec![[0.0f32; 2]; 131]);
        let (mut ts, mut tr, mut ls, mut lr, mut mp, mut off) =
            ([0.0f32; 4], [0.0f32; 4], 0.0, 0.0, 0.0, 0.0);
        wavetable_ramped_const_simd(
            &s00,
            &s01,
            &s10,
            &s11,
            0.1,
            0.004,
            0.35,
            0.21,
            0.0193,
            0.4 / 32768.0,
            0.002 / 32768.0,
            Some((0.120_806, -0.010_462)),
            &mut ts,
            &mut ls,
            &mut os,
        );
        wavetable_warped_mod_scalar(
            &s00,
            &s01,
            &s10,
            &s11,
            0.1,
            0.004,
            0.35,
            0.21,
            0.0193,
            1.0,
            0.4 / 32768.0,
            0.002 / 32768.0,
            WtWarpSpec::OFF,
            WtWarpSpec::OFF,
            WtModParams::OFF,
            Some((0.120_806, -0.010_462)),
            &mut mp,
            &mut off,
            &mut tr,
            &mut lr,
            &mut or,
        );
        let worst = os
            .iter()
            .flatten()
            .zip(or.iter().flatten())
            .map(|(a, b)| (a - b).abs())
            .fold(0.0f32, f32::max);
        assert!(worst < 1e-6, "ramped SIMD mismatch: {worst:e}");
        assert!((ls - lr).abs() < 1e-6);
    }

    #[test]
    fn wavetable_warped_mod_8x_avx2_matches_scalar() {
        let s00: Vec<i16> = (0..256)
            .map(|i| ((std::f32::consts::TAU * i as f32 / 256.0).sin() * 20_000.0) as i16)
            .collect();
        let s01: Vec<i16> = (0..128)
            .map(|i| ((std::f32::consts::TAU * i as f32 / 128.0).sin() * 18_000.0) as i16)
            .collect();
        let s10: Vec<i16> = (0..256)
            .map(|i| ((std::f32::consts::TAU * 2.0 * i as f32 / 256.0).cos() * 19_000.0) as i16)
            .collect();
        let s11: Vec<i16> = (0..128)
            .map(|i| ((std::f32::consts::TAU * 2.0 * i as f32 / 128.0).cos() * 17_000.0) as i16)
            .collect();
        let mod_tbl: Vec<i16> = (0..256)
            .map(|i| ((std::f32::consts::TAU * i as f32 / 256.0).sin() * 32_767.0) as i16)
            .collect();
        let cases = [
            (WT_WARP_BEND_BOTH, WT_SHAPER_OFF, WT_MOD_PM, None),
            (
                WT_WARP_SYNC,
                WT_SHAPER_WINDOW,
                WT_MOD_FM,
                Some(mod_tbl.as_slice()),
            ),
            (
                WT_WARP_COSINE,
                WT_SHAPER_SATURATE,
                WT_MOD_RING,
                Some(mod_tbl.as_slice()),
            ),
            (WT_WARP_PULSE, WT_SHAPER_ARCH, WT_MOD_PM_POST, None),
            (WT_WARP_SKEW_BOTH, WT_SHAPER_PEAK, WT_MOD_MIX, None),
            (
                WT_WARP_BEND_MINUS,
                WT_SHAPER_FALL,
                WT_MOD_BLEND,
                Some(mod_tbl.as_slice()),
            ),
        ];
        for (shape, shaper, kind, tbl) in cases {
            let w1 = WtWarpSpec {
                shape,
                shaper,
                reach: 0.9,
                amount0: 0.25,
                amount_step: 0.003,
            };
            let modp = WtModParams {
                kind,
                amount0: 0.3,
                amount_step: 0.002,
                mod_step0: 0.013,
                mod_step_inc: 1e-5,
                hz0: 0.02,
                hz_step: 1e-5,
                wave_table: tbl,
            };
            let (mut os, mut or) = (vec![[0.0f32; 2]; 131], vec![[0.0f32; 2]; 131]);
            let (mut mps, mut mpr, mut ofs, mut ofr) = (0.15, 0.15, 0.07, 0.07);
            let (mut ts, mut tr, mut ls, mut lr) = ([0.0f32; 4], [0.0f32; 4], 0.0, 0.0);
            wavetable_warped_mod_simd(
                &s00,
                &s01,
                &s10,
                &s11,
                0.2,
                0.003,
                0.4,
                0.11,
                0.017,
                1.0 / 32768.0,
                0.7,
                0.001,
                w1,
                WtWarpSpec::OFF,
                modp,
                Some((0.120_806, -0.010_462)),
                &mut mps,
                &mut ofs,
                &mut ts,
                &mut ls,
                &mut os,
            );
            wavetable_warped_mod_scalar(
                &s00,
                &s01,
                &s10,
                &s11,
                0.2,
                0.003,
                0.4,
                0.11,
                0.017,
                1.0 / 32768.0,
                0.7,
                0.001,
                w1,
                WtWarpSpec::OFF,
                modp,
                Some((0.120_806, -0.010_462)),
                &mut mpr,
                &mut ofr,
                &mut tr,
                &mut lr,
                &mut or,
            );
            let worst = os
                .iter()
                .flatten()
                .zip(or.iter().flatten())
                .map(|(a, b)| (a - b).abs())
                .fold(0.0f32, f32::max);
            assert!(
                worst < 5e-5,
                "warped_mod ({shape},{shaper},{kind}) mismatch: {worst:e}"
            );
            assert!((mps - mpr).abs() < 1e-9 && (ofs - ofr).abs() < 1e-5);
        }
    }
}
