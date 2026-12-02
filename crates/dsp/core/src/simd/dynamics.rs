use super::*;

/// AVX2+FMA-compiled feed-forward stereo-linked compressor block (with portable fallback).
#[inline]
#[allow(clippy::too_many_arguments)]
pub fn compressor_ff_linked_block(
    io: &mut [[f32; 2]],
    red: &mut f32,
    keyed: &mut [[f32; 2]; 2],
    hp_p: f32,
    lin_knee_lo: f32,
    thresh_db: f32,
    half_w: f32,
    inv_2w: f32,
    slope: f32,
    attack: f32,
    release: f32,
    dry: f32,
    wet_makeup: f32,
) {
    #[cfg(target_arch = "x86_64")]
    if detect_tier() >= 2 {
        // SAFETY: `detect_tier() >= 2` verified avx2 + fma at runtime.
        unsafe {
            compressor_ff_linked_avx2(
                io,
                red,
                keyed,
                hp_p,
                lin_knee_lo,
                thresh_db,
                half_w,
                inv_2w,
                slope,
                attack,
                release,
                dry,
                wet_makeup,
            );
        }
        return;
    }
    compressor_ff_linked_inner(
        io,
        red,
        keyed,
        hp_p,
        lin_knee_lo,
        thresh_db,
        half_w,
        inv_2w,
        slope,
        attack,
        release,
        dry,
        wet_makeup,
    );
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2,fma")]
#[allow(clippy::too_many_arguments)]
fn compressor_ff_linked_avx2(
    io: &mut [[f32; 2]],
    red: &mut f32,
    keyed: &mut [[f32; 2]; 2],
    hp_p: f32,
    lin_knee_lo: f32,
    thresh_db: f32,
    half_w: f32,
    inv_2w: f32,
    slope: f32,
    attack: f32,
    release: f32,
    dry: f32,
    wet_makeup: f32,
) {
    compressor_ff_linked_inner(
        io,
        red,
        keyed,
        hp_p,
        lin_knee_lo,
        thresh_db,
        half_w,
        inv_2w,
        slope,
        attack,
        release,
        dry,
        wet_makeup,
    );
}

#[inline(always)]
#[allow(clippy::too_many_arguments)]
fn compressor_ff_linked_inner(
    io: &mut [[f32; 2]],
    red_out: &mut f32,
    keyed: &mut [[f32; 2]; 2],
    hp_p: f32,
    lin_knee_lo: f32,
    thresh_db: f32,
    half_w: f32,
    inv_2w: f32,
    slope: f32,
    attack: f32,
    release: f32,
    dry: f32,
    wet_makeup: f32,
) {
    #[inline(always)]
    #[allow(clippy::too_many_arguments)]
    fn run<const HAS_HP: bool>(
        io: &mut [[f32; 2]],
        red_out: &mut f32,
        keyed: &mut [[f32; 2]; 2],
        hp_p: f32,
        lin_knee_lo: f32,
        thresh_db: f32,
        half_w: f32,
        inv_2w: f32,
        slope: f32,
        attack: f32,
        release: f32,
        dry: f32,
        wet_makeup: f32,
    ) {
        let mut red = *red_out;
        let hp_b = 0.5 * (1.0 + hp_p);
        let [[mut x1l, mut y1l], [mut x1r, mut y1r]] = *keyed;
        for frame in io.iter_mut() {
            let [fl, fr] = *frame;
            let level = if HAS_HP {
                let yl = hp_b
                    .algebraic_mul(fl - x1l)
                    .algebraic_add(hp_p.algebraic_mul(y1l));
                let yr = hp_b
                    .algebraic_mul(fr - x1r)
                    .algebraic_add(hp_p.algebraic_mul(y1r));
                y1l = if yl.abs() < 1e-20 { 0.0 } else { yl };
                y1r = if yr.abs() < 1e-20 { 0.0 } else { yr };
                (x1l, x1r) = (fl, fr);
                y1l.abs().max(y1r.abs())
            } else {
                fl.abs().max(fr.abs())
            };
            let target = if level <= lin_knee_lo {
                0.0
            } else {
                let over = crate::math::gain_to_db_f32(level.max(1e-9)) - thresh_db;
                let into = if over <= -half_w {
                    0.0
                } else if over < half_w {
                    let t = over + half_w;
                    t.algebraic_mul(t).algebraic_mul(inv_2w)
                } else {
                    over
                };
                into.algebraic_mul(slope)
            };
            let k = if target > red { attack } else { release };
            red = red.algebraic_add((target - red).algebraic_mul(k));
            if red < 1e-6 {
                red = 0.0;
            }
            let gr = if red == 0.0 {
                1.0
            } else {
                crate::math::db_to_gain_f32(-red)
            };
            let total_g = dry.algebraic_add(wet_makeup.algebraic_mul(gr));
            *frame = [fl.algebraic_mul(total_g), fr.algebraic_mul(total_g)];
        }
        *red_out = red;
        if HAS_HP {
            *keyed = [[x1l, y1l], [x1r, y1r]];
        }
    }
    if hp_p != 0.0 {
        run::<true>(
            io,
            red_out,
            keyed,
            hp_p,
            lin_knee_lo,
            thresh_db,
            half_w,
            inv_2w,
            slope,
            attack,
            release,
            dry,
            wet_makeup,
        );
    } else {
        run::<false>(
            io,
            red_out,
            keyed,
            hp_p,
            lin_knee_lo,
            thresh_db,
            half_w,
            inv_2w,
            slope,
            attack,
            release,
            dry,
            wet_makeup,
        );
    }
}

/// AVX2+FMA-compiled transient shaper block (with portable fallback).
#[inline]
#[allow(clippy::too_many_arguments)]
pub fn transient_process_block(
    io: &mut [[f32; 2]],
    k: [f32; 9],
    dc: [f32; 3],
    sub: [f32; 3],
    e: &mut [f32; 6],
    attack_hp: &mut [f32; 2],
    detect: &mut [[f32; 2]; 2],
    out: &mut [[f32; 2]; 2],
    attack_coef: f32,
    sustain: f32,
    gain_db: f32,
    clip: bool,
) {
    #[cfg(target_arch = "x86_64")]
    if detect_tier() >= 2 {
        // SAFETY: `detect_tier() >= 2` verified avx2 + fma at runtime.
        unsafe {
            transient_process_avx2(
                io,
                k,
                dc,
                sub,
                e,
                attack_hp,
                detect,
                out,
                attack_coef,
                sustain,
                gain_db,
                clip,
            );
        }
        return;
    }
    transient_process_inner(
        io,
        k,
        dc,
        sub,
        e,
        attack_hp,
        detect,
        out,
        attack_coef,
        sustain,
        gain_db,
        clip,
    );
}

/// 8-wide AVX2+FMA `2^x` for finite `x` (clamps underflow <= -126.99999 to 0.0,
/// overflow > 127.0 to 2^127). Max relative error `< 5e-7`.
#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2,fma")]
#[inline]
fn fast_exp2_ps8(x: std::arch::x86_64::__m256) -> std::arch::x86_64::__m256 {
    use std::arch::x86_64::*;

    let under = _mm256_cmp_ps::<_CMP_GT_OQ>(x, _mm256_set1_ps(-126.999_99));
    let clamped = _mm256_max_ps(
        _mm256_min_ps(x, _mm256_set1_ps(127.0)),
        _mm256_set1_ps(-126.0),
    );
    let n_f = _mm256_floor_ps(_mm256_add_ps(clamped, _mm256_set1_ps(0.5)));
    let f = _mm256_sub_ps(clamped, n_f);
    let f2 = _mm256_mul_ps(f, f);
    let f4 = _mm256_mul_ps(f2, f2);

    let p01 = _mm256_fmadd_ps(
        _mm256_set1_ps(std::f32::consts::LN_2),
        f,
        _mm256_set1_ps(1.0),
    );
    let p23 = _mm256_fmadd_ps(_mm256_set1_ps(0.055_504_11), f, _mm256_set1_ps(0.240_226_5));
    let p45 = _mm256_fmadd_ps(
        _mm256_set1_ps(0.001_333_355_8),
        f,
        _mm256_set1_ps(0.009_618_129),
    );
    let p456 = _mm256_fmadd_ps(_mm256_set1_ps(0.000_154_035_3), f2, p45);
    let p0123 = _mm256_fmadd_ps(p23, f2, p01);
    let poly = _mm256_fmadd_ps(p456, f4, p0123);

    let n_i = _mm256_cvttps_epi32(n_f);
    let exp_bits = _mm256_slli_epi32(_mm256_add_epi32(n_i, _mm256_set1_epi32(127)), 23);
    let res = _mm256_mul_ps(poly, _mm256_castsi256_ps(exp_bits));
    _mm256_and_ps(res, under)
}

/// 8-wide AVX2+FMA `0.7 * x^0.1` for non-negative `x` (returns `0.0` for `x <= 0.0`).
#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2,fma")]
#[inline]
fn fast_pow_0_1_scaled_ps8(x: std::arch::x86_64::__m256) -> std::arch::x86_64::__m256 {
    use std::arch::x86_64::*;

    let zero = _mm256_setzero_ps();
    let pos = _mm256_cmp_ps::<_CMP_GT_OQ>(x, zero);
    let safe_x = _mm256_blendv_ps(_mm256_set1_ps(1.0), x, pos);
    let bits = _mm256_castps_si256(safe_x);
    let e_int = _mm256_sub_epi32(_mm256_srli_epi32::<23>(bits), _mm256_set1_epi32(126));
    let mut e = _mm256_cvtepi32_ps(e_int);
    let mant_bits = _mm256_or_si256(
        _mm256_and_si256(bits, _mm256_set1_epi32(0x007f_ffff)),
        _mm256_set1_epi32(0x3f00_0000),
    );
    let mut m = _mm256_castsi256_ps(mant_bits);
    let lt = _mm256_cmp_ps::<_CMP_LT_OQ>(m, _mm256_set1_ps(std::f32::consts::FRAC_1_SQRT_2));
    m = _mm256_blendv_ps(m, _mm256_add_ps(m, m), lt);
    e = _mm256_blendv_ps(e, _mm256_sub_ps(e, _mm256_set1_ps(1.0)), lt);

    let one = _mm256_set1_ps(1.0);
    let u = _mm256_div_ps(_mm256_sub_ps(m, one), _mm256_add_ps(m, one));
    let u2 = _mm256_mul_ps(u, u);
    let u4 = _mm256_mul_ps(u2, u2);
    let p_lo = _mm256_fmadd_ps(_mm256_set1_ps(1.0 / 3.0), u2, one);
    let p_hi = _mm256_fmadd_ps(_mm256_set1_ps(1.0 / 7.0), u2, _mm256_set1_ps(1.0 / 5.0));
    let ln_m = _mm256_mul_ps(_mm256_add_ps(u, u), _mm256_fmadd_ps(u4, p_hi, p_lo));
    let log2_x = _mm256_fmadd_ps(ln_m, _mm256_set1_ps(std::f32::consts::LOG2_E), e);
    let pow01 = fast_exp2_ps8(_mm256_mul_ps(log2_x, _mm256_set1_ps(0.1)));
    _mm256_and_ps(_mm256_mul_ps(pow01, _mm256_set1_ps(0.7)), pos)
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2,fma")]
#[allow(clippy::too_many_arguments)]
fn transient_process_avx2(
    io: &mut [[f32; 2]],
    [k1u, k1d, k2u, k2d, k3d, k4d, k5u, k6u, k6d]: [f32; 9],
    [c0, c1, c2]: [f32; 3],
    [h0, h1, h2]: [f32; 3],
    e: &mut [f32; 6],
    attack_hp: &mut [f32; 2],
    detect: &mut [[f32; 2]; 2],
    out: &mut [[f32; 2]; 2],
    attack_coef: f32,
    sustain: f32,
    gain_db: f32,
    clip: bool,
) {
    use std::arch::x86_64::*;

    const CHUNK: usize = 64;
    const DB_TO_LOG2: f32 = std::f32::consts::LOG2_10 * 0.05;

    #[inline(always)]
    fn step(env: f32, target: f32, up: f32, down: f32) -> f32 {
        let d = target - env;
        (if d > 0.0 { up } else { down })
            .algebraic_mul(d)
            .algebraic_add(env)
    }

    let [mut e0, mut e1, mut e2, mut e3, mut e4, mut e5] = *e;
    let [mut ah0, mut ah1] = *attack_hp;
    let [[dl0, dl1], [dr0, dr1]] = *detect;
    let [[ol0, ol1], [or0, or1]] = *out;

    let mut d_x = _mm_setr_ps(dl0, dr0, 0.0, 0.0);
    let mut d_y = _mm_setr_ps(dl1, dr1, 0.0, 0.0);
    let mut o_x = _mm_setr_ps(ol0, or0, 0.0, 0.0);
    let mut o_y = _mm_setr_ps(ol1, or1, 0.0, 0.0);

    let vc0 = _mm_set1_ps(c0);
    let vc1 = _mm_set1_ps(c1);
    let vc2 = _mm_set1_ps(c2);
    let sign_mask = _mm_set1_ps(-0.0);
    let v_clip_pos = _mm_set1_ps(0.9999);
    let v_clip_neg = _mm_set1_ps(-0.9999);
    let v_db_scale = _mm256_set1_ps(DB_TO_LOG2);

    let mut det_buf = [0.0f32; CHUNK];
    let mut db_buf = [0.0f32; CHUNK];

    for chunk in io.chunks_mut(CHUNK) {
        let n = chunk.len();
        let (Some(det_s), Some(db_s)) = (det_buf.get_mut(..n), db_buf.get_mut(..n)) else {
            continue;
        };

        // Pass 1: Stereo detect HPF in __m128 FMA -> det_s[0..n]
        for (frame, det_o) in chunk.iter().zip(det_s.iter_mut()) {
            let bits: i64 = unsafe { std::mem::transmute(*frame) };
            let x = _mm_castsi128_ps(_mm_cvtsi64_si128(bits));
            let y = _mm_fnmadd_ps(vc2, d_y, _mm_fmadd_ps(vc1, d_x, _mm_mul_ps(x, vc0)));
            d_x = x;
            d_y = y;
            let ay = _mm_andnot_ps(sign_mask, y);
            let m = _mm_max_ss(ay, _mm_shuffle_ps::<0x55>(ay, ay));
            *det_o = _mm_cvtss_f32(m);
        }

        // Pass 2: 8-wide AVX2+FMA 0.7 * det^0.1 in place
        let (d_chunks, d_rem) = det_s.as_chunks_mut::<8>();
        for c in d_chunks {
            let v: __m256 = unsafe { std::mem::transmute(*c) };
            let r = fast_pow_0_1_scaled_ps8(v);
            *c = unsafe { std::mem::transmute::<__m256, [f32; 8]>(r) };
        }
        if !d_rem.is_empty() {
            let mut tail = [0.0f32; 8];
            if let Some(t) = tail.get_mut(..d_rem.len()) {
                t.copy_from_slice(d_rem);
            }
            let v: __m256 = unsafe { std::mem::transmute(tail) };
            let out_t: [f32; 8] = unsafe { std::mem::transmute(fast_pow_0_1_scaled_ps8(v)) };
            if let Some(src) = out_t.get(..d_rem.len()) {
                d_rem.copy_from_slice(src);
            }
        }

        // Pass 3: 6 envelope followers + attack HPF -> db_s[0..n]
        for (&l, db_o) in det_s.iter().zip(db_s.iter_mut()) {
            e0 = step(e0, l, k1u, k1d);
            e1 = step(e1, l, k2u, k2d);
            let mut v = e0 - e1;
            if v > 0.0744 {
                v = v.algebraic_mul(1.1417);
            }
            let w = (v - 0.0504).clamp(0.0, 0.12);
            let y = h1
                .algebraic_mul(ah0)
                .algebraic_add(w.algebraic_mul(h0))
                .algebraic_sub(h2.algebraic_mul(ah1));
            (ah0, ah1) = (w, y);
            let ya = y.abs();
            let d2 = ya - e2;
            e2 = if d2 <= 0.0 {
                d2.algebraic_mul(k3d).algebraic_add(e2)
            } else {
                ya
            };
            let d3 = l - e3;
            e3 = if d3 <= 0.0 {
                d3.algebraic_mul(k4d).algebraic_add(e3)
            } else {
                l
            };
            e4 = step(e4, l, k5u, k4d);
            let held = (e3 - e4 - 0.04).clamp(0.0, 10_000.0);
            e5 = step(e5, l, k6u, k6d);
            let sus = (e5 - e4 - held).clamp(0.0, 10_000.0);
            *db_o = sus
                .algebraic_mul(sustain)
                .algebraic_add(e2.algebraic_mul(attack_coef))
                .algebraic_add(gain_db);
        }

        // Pass 4: 8-wide AVX2+FMA db_to_gain in place
        let (g_chunks, g_rem) = db_s.as_chunks_mut::<8>();
        for c in g_chunks {
            let v: __m256 = unsafe { std::mem::transmute(*c) };
            let r = fast_exp2_ps8(_mm256_mul_ps(v, v_db_scale));
            *c = unsafe { std::mem::transmute::<__m256, [f32; 8]>(r) };
        }
        if !g_rem.is_empty() {
            let mut tail = [0.0f32; 8];
            if let Some(t) = tail.get_mut(..g_rem.len()) {
                t.copy_from_slice(g_rem);
            }
            let v: __m256 = unsafe { std::mem::transmute(tail) };
            let out_t: [f32; 8] =
                unsafe { std::mem::transmute(fast_exp2_ps8(_mm256_mul_ps(v, v_db_scale))) };
            if let Some(src) = out_t.get(..g_rem.len()) {
                g_rem.copy_from_slice(src);
            }
        }

        // Pass 5: Stereo gain + output HPF + optional clip in __m128 FMA
        if clip {
            for (frame, &g) in chunk.iter_mut().zip(db_s.iter()) {
                let bits: i64 = unsafe { std::mem::transmute(*frame) };
                let x = _mm_castsi128_ps(_mm_cvtsi64_si128(bits));
                let u = _mm_mul_ps(x, _mm_set1_ps(g));
                let y = _mm_fnmadd_ps(vc2, o_y, _mm_fmadd_ps(vc1, o_x, _mm_mul_ps(u, vc0)));
                o_x = u;
                o_y = y;
                let cl = _mm_min_ps(_mm_max_ps(y, v_clip_neg), v_clip_pos);
                let out_bits: i64 = _mm_cvtsi128_si64(_mm_castps_si128(cl));
                *frame = unsafe { std::mem::transmute::<i64, [f32; 2]>(out_bits) };
            }
        } else {
            for (frame, &g) in chunk.iter_mut().zip(db_s.iter()) {
                let bits: i64 = unsafe { std::mem::transmute(*frame) };
                let x = _mm_castsi128_ps(_mm_cvtsi64_si128(bits));
                let u = _mm_mul_ps(x, _mm_set1_ps(g));
                let y = _mm_fnmadd_ps(vc2, o_y, _mm_fmadd_ps(vc1, o_x, _mm_mul_ps(u, vc0)));
                o_x = u;
                o_y = y;
                let out_bits: i64 = _mm_cvtsi128_si64(_mm_castps_si128(y));
                *frame = unsafe { std::mem::transmute::<i64, [f32; 2]>(out_bits) };
            }
        }
    }

    *e = [e0, e1, e2, e3, e4, e5];
    *attack_hp = [ah0, ah1];
    let dx: [f32; 4] = unsafe { std::mem::transmute(d_x) };
    let dy: [f32; 4] = unsafe { std::mem::transmute(d_y) };
    let ox: [f32; 4] = unsafe { std::mem::transmute(o_x) };
    let oy: [f32; 4] = unsafe { std::mem::transmute(o_y) };
    *detect = [[dx[0], dy[0]], [dx[1], dy[1]]];
    *out = [[ox[0], oy[0]], [ox[1], oy[1]]];
}

#[inline(always)]
#[allow(clippy::too_many_arguments)]
fn transient_process_inner(
    io: &mut [[f32; 2]],
    k: [f32; 9],
    dc: [f32; 3],
    sub: [f32; 3],
    e: &mut [f32; 6],
    attack_hp: &mut [f32; 2],
    detect: &mut [[f32; 2]; 2],
    out: &mut [[f32; 2]; 2],
    attack_coef: f32,
    sustain: f32,
    gain_db: f32,
    clip: bool,
) {
    #[inline(always)]
    fn step(env: f32, target: f32, up: f32, down: f32) -> f32 {
        let d = target - env;
        (if d > 0.0 { up } else { down })
            .algebraic_mul(d)
            .algebraic_add(env)
    }
    #[inline(always)]
    #[allow(clippy::too_many_arguments)]
    fn run<const CLIP: bool>(
        io: &mut [[f32; 2]],
        [k1u, k1d, k2u, k2d, k3d, k4d, k5u, k6u, k6d]: [f32; 9],
        [c0, c1, c2]: [f32; 3],
        [h0, h1, h2]: [f32; 3],
        e: &mut [f32; 6],
        attack_hp: &mut [f32; 2],
        detect: &mut [[f32; 2]; 2],
        out: &mut [[f32; 2]; 2],
        attack_coef: f32,
        sustain: f32,
        gain_db: f32,
    ) {
        let [mut e0, mut e1, mut e2, mut e3, mut e4, mut e5] = *e;
        let [mut ah0, mut ah1] = *attack_hp;
        let [[mut dl0, mut dl1], [mut dr0, mut dr1]] = *detect;
        let [[mut ol0, mut ol1], [mut or0, mut or1]] = *out;
        for frame in io {
            let [xl, xr] = *frame;
            let yl = xl
                .algebraic_mul(c0)
                .algebraic_add(c1.algebraic_mul(dl0))
                .algebraic_sub(c2.algebraic_mul(dl1));
            let yr = xr
                .algebraic_mul(c0)
                .algebraic_add(c1.algebraic_mul(dr0))
                .algebraic_sub(c2.algebraic_mul(dr1));
            (dl0, dl1, dr0, dr1) = (xl, yl, xr, yr);
            let det = yl.abs().max(yr.abs());
            let l = crate::math::fast_powf_pos_f32(det, 0.1).algebraic_mul(0.7);
            e0 = step(e0, l, k1u, k1d);
            e1 = step(e1, l, k2u, k2d);
            let mut v = e0 - e1;
            if v > 0.0744 {
                v = v.algebraic_mul(1.1417);
            }
            let w = (v - 0.0504).clamp(0.0, 0.12);
            let y = h1
                .algebraic_mul(ah0)
                .algebraic_add(w.algebraic_mul(h0))
                .algebraic_sub(h2.algebraic_mul(ah1));
            (ah0, ah1) = (w, y);
            let ya = y.abs();
            let d2 = ya - e2;
            e2 = if d2 <= 0.0 {
                d2.algebraic_mul(k3d).algebraic_add(e2)
            } else {
                ya
            };
            let d3 = l - e3;
            e3 = if d3 <= 0.0 {
                d3.algebraic_mul(k4d).algebraic_add(e3)
            } else {
                l
            };
            e4 = step(e4, l, k5u, k4d);
            let held = (e3 - e4 - 0.04).clamp(0.0, 10_000.0);
            e5 = step(e5, l, k6u, k6d);
            let sus = (e5 - e4 - held).clamp(0.0, 10_000.0);
            let db = sus
                .algebraic_mul(sustain)
                .algebraic_add(e2.algebraic_mul(attack_coef))
                .algebraic_add(gain_db);
            let g = crate::math::db_to_gain_f32(db);
            let (ul, ur) = (g.algebraic_mul(xl), g.algebraic_mul(xr));
            let out_l = ul
                .algebraic_mul(c0)
                .algebraic_add(c1.algebraic_mul(ol0))
                .algebraic_sub(ol1.algebraic_mul(c2));
            let out_r = ur
                .algebraic_mul(c0)
                .algebraic_add(c1.algebraic_mul(or0))
                .algebraic_sub(or1.algebraic_mul(c2));
            (ol0, ol1, or0, or1) = (ul, out_l, ur, out_r);
            *frame = if CLIP {
                [out_l.clamp(-0.9999, 0.9999), out_r.clamp(-0.9999, 0.9999)]
            } else {
                [out_l, out_r]
            };
        }
        *e = [e0, e1, e2, e3, e4, e5];
        *attack_hp = [ah0, ah1];
        *detect = [[dl0, dl1], [dr0, dr1]];
        *out = [[ol0, ol1], [or0, or1]];
    }
    if clip {
        run::<true>(
            io,
            k,
            dc,
            sub,
            e,
            attack_hp,
            detect,
            out,
            attack_coef,
            sustain,
            gain_db,
        );
    } else {
        run::<false>(
            io,
            k,
            dc,
            sub,
            e,
            attack_hp,
            detect,
            out,
            attack_coef,
            sustain,
            gain_db,
        );
    }
}

/// AVX2+FMA-compiled lookahead limiter block (with portable fallback).
#[inline]
#[allow(clippy::too_many_arguments)]
pub fn limiter_process_block(
    io: &mut [[f32; 2]],
    delay: &mut [[f32; 2]],
    delay_pos: &mut usize,
    maxima: &mut std::collections::VecDeque<(usize, f32)>,
    frame_idx: &mut usize,
    held: &mut f32,
    smooth: &mut [f32; 3],
    input_gain: f32,
    ceiling: f32,
    ceiling_db: f32,
    knee: f32,
    knee_floor: f32,
    step: f32,
    attack: f32,
    fast: f32,
    slow: f32,
    blend: f32,
    clip: bool,
) {
    #[cfg(target_arch = "x86_64")]
    if detect_tier() >= 2 {
        // SAFETY: `detect_tier() >= 2` verified avx2 + fma at runtime.
        unsafe {
            limiter_process_avx2(
                io, delay, delay_pos, maxima, frame_idx, held, smooth, input_gain, ceiling,
                ceiling_db, knee, knee_floor, step, attack, fast, slow, blend, clip,
            );
        }
        return;
    }
    limiter_process_inner(
        io, delay, delay_pos, maxima, frame_idx, held, smooth, input_gain, ceiling, ceiling_db,
        knee, knee_floor, step, attack, fast, slow, blend, clip,
    );
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2,fma")]
#[allow(clippy::too_many_arguments)]
fn limiter_process_avx2(
    io: &mut [[f32; 2]],
    delay: &mut [[f32; 2]],
    delay_pos: &mut usize,
    maxima: &mut std::collections::VecDeque<(usize, f32)>,
    frame_idx: &mut usize,
    held: &mut f32,
    smooth: &mut [f32; 3],
    input_gain: f32,
    ceiling: f32,
    ceiling_db: f32,
    knee: f32,
    knee_floor: f32,
    step: f32,
    attack: f32,
    fast: f32,
    slow: f32,
    blend: f32,
    clip: bool,
) {
    limiter_process_inner(
        io, delay, delay_pos, maxima, frame_idx, held, smooth, input_gain, ceiling, ceiling_db,
        knee, knee_floor, step, attack, fast, slow, blend, clip,
    );
}

#[inline(always)]
#[allow(clippy::too_many_arguments)]
fn limiter_process_inner(
    io: &mut [[f32; 2]],
    delay: &mut [[f32; 2]],
    delay_pos: &mut usize,
    maxima: &mut std::collections::VecDeque<(usize, f32)>,
    frame_idx: &mut usize,
    held: &mut f32,
    smooth: &mut [f32; 3],
    input_gain: f32,
    ceiling: f32,
    ceiling_db: f32,
    knee: f32,
    knee_floor: f32,
    step: f32,
    attack: f32,
    fast: f32,
    slow: f32,
    blend: f32,
    clip: bool,
) {
    #[inline(always)]
    #[allow(clippy::too_many_arguments)]
    fn run<const CLIP: bool>(
        io: &mut [[f32; 2]],
        delay: &mut [[f32; 2]],
        delay_pos_ref: &mut usize,
        maxima: &mut std::collections::VecDeque<(usize, f32)>,
        frame_idx_ref: &mut usize,
        held_ref: &mut f32,
        smooth: &mut [f32; 3],
        input_gain: f32,
        c: f32,
        ceiling_db: f32,
        knee: f32,
        knee_floor: f32,
        step: f32,
        attack: f32,
        fast_c: f32,
        slow_c: f32,
        blend: f32,
    ) {
        let window = delay.len();
        let inv_4k = if knee > 0.0 { 0.25 / knee } else { 0.0 };
        let mut dpos = *delay_pos_ref;
        let mut fidx = *frame_idx_ref;
        let mut held = *held_ref;
        let [mut s_fast, mut s_slow, mut s_out] = *smooth;

        for frame in io.iter_mut() {
            let x = [
                frame[0].algebraic_mul(input_gain),
                frame[1].algebraic_mul(input_gain),
            ];
            let level = x[0].abs().max(x[1].abs());
            let over = if level <= knee_floor {
                0.0
            } else {
                let ov = crate::math::gain_to_db_f32(level.max(1e-10)) - ceiling_db;
                if ov <= -knee {
                    0.0
                } else if ov < knee {
                    let t = ov + knee;
                    t.algebraic_mul(t).algebraic_mul(inv_4k)
                } else {
                    ov
                }
            };
            held = over.max(held - step);
            let r = if held == 0.0 && s_fast == 0.0 && s_slow == 0.0 {
                s_out = 0.0;
                0.0
            } else {
                let (cf, cs) = if held >= s_out {
                    (attack, attack)
                } else {
                    (fast_c, slow_c)
                };
                s_fast = cf
                    .algebraic_mul(s_fast)
                    .algebraic_add((1.0 - cf).algebraic_mul(held));
                s_slow = cs
                    .algebraic_mul(s_slow)
                    .algebraic_add((1.0 - cs).algebraic_mul(held));
                if s_fast < 1e-6 {
                    s_fast = 0.0;
                }
                if s_slow < 1e-6 {
                    s_slow = 0.0;
                }
                s_out = s_fast.algebraic_add((s_slow - s_fast).algebraic_mul(blend));
                s_out
            };

            while maxima.back().is_some_and(|&(_, v)| v <= r) {
                maxima.pop_back();
            }
            maxima.push_back((fidx, r));
            if maxima.front().is_some_and(|&(t, _)| t + window < fidx) {
                maxima.pop_front();
            }
            let r_win = maxima.front().map_or(0.0, |&(_, v)| v);
            let delayed = if let Some(slot) = delay.get_mut(dpos) {
                dpos += 1;
                if dpos == window {
                    dpos = 0;
                }
                std::mem::replace(slot, x)
            } else {
                x
            };
            fidx += 1;
            let g = if r_win > 0.0 {
                crate::math::db_to_gain_f32(-r_win)
            } else {
                1.0
            };
            let (l, r_ch) = (delayed[0].algebraic_mul(g), delayed[1].algebraic_mul(g));
            *frame = if CLIP {
                [l.clamp(-c, c), r_ch.clamp(-c, c)]
            } else {
                [l, r_ch]
            };
        }
        *delay_pos_ref = dpos;
        *frame_idx_ref = fidx;
        *held_ref = held;
        *smooth = [s_fast, s_slow, s_out];
    }
    if clip {
        run::<true>(
            io, delay, delay_pos, maxima, frame_idx, held, smooth, input_gain, ceiling, ceiling_db,
            knee, knee_floor, step, attack, fast, slow, blend,
        );
    } else {
        run::<false>(
            io, delay, delay_pos, maxima, frame_idx, held, smooth, input_gain, ceiling, ceiling_db,
            knee, knee_floor, step, attack, fast, slow, blend,
        );
    }
}
