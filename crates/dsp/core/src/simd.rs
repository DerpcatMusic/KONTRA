//! Runtime-dispatched SIMD kernels compiled once per family for every CPU tier
//! via [`moose_simd::vectorize`] (SSE2, SSE4.2, AVX2+FMA, AVX-512 on x86_64;
//! NEON+FMA on AArch64; scalar elsewhere), keeping hand-tuned AVX2/NEON paths
//! where interleaved stereo reduction or scaling beat safe loops.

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

use moose_simd::{Vectorize, vectorize};

/// ISA tier: AArch64 NEON (AdvSIMD).
#[cfg(target_arch = "aarch64")]
const TIER_NEON: u8 = 3;

/// Cached runtime ISA tier (delegated to `moose_simd::tier()`):
/// 1 = baseline, 2 = x86-64 AVX2+FMA (or higher), 3 = AArch64 NEON.
#[inline(always)]
fn detect_tier() -> u8 {
    #[cfg(target_arch = "aarch64")]
    {
        TIER_NEON
    }
    #[cfg(target_arch = "x86_64")]
    {
        if moose_simd::tier() >= moose_simd::Tier::Avx2 {
            2
        } else {
            1
        }
    }
    #[cfg(not(any(target_arch = "x86_64", target_arch = "aarch64")))]
    {
        1
    }
}

/// Returns `true` when the host CPU supports AVX2 + FMA.
#[inline(always)]
#[must_use]
pub fn has_avx2_fma() -> bool {
    #[cfg(target_arch = "x86_64")]
    {
        moose_simd::tier() >= moose_simd::Tier::Avx2
    }
    #[cfg(not(target_arch = "x86_64"))]
    {
        false
    }
}

/// Vectorized WSOLA restart-shift search (coarse step-4 over stride-2 taps,
/// fine ±3 refinement, and full 128-frame verification) in one `vectorize` dispatch.
#[inline]
pub fn wsola_best_shift_128(
    taps: &[f32; 64],
    energy_taps: f32,
    frames: &[f32; 128],
    energy_frames: f32,
    sums: &[f32],
    radius: usize,
) -> isize {
    const SPAN: usize = 128;
    const MAX_RADIUS: usize = 192;
    const LANE: usize = (SPAN + 2 * MAX_RADIUS) / 2;
    const TAPS: usize = 64;
    const COARSE: isize = 4;
    const MARGIN: f32 = 1e-3;
    const SILENT: f32 = 1e-10;

    if radius > MAX_RADIUS {
        return 0;
    }

    struct Work<'a> {
        taps: &'a [f32; TAPS],
        energy_taps: f32,
        frames: &'a [f32; SPAN],
        energy_frames: f32,
        sums: &'a [f32],
        radius: usize,
    }
    impl Vectorize for Work<'_> {
        type Output = isize;
        #[inline(always)]
        fn run(self) -> isize {
            #[inline(always)]
            fn norm_corr_fused<const N: usize>(a: &[f32; N], ea: f32, b: &[f32]) -> Option<f32> {
                if b.len() < N {
                    return None;
                }
                let mut ab = [0.0f32; 16];
                let mut bb = [0.0f32; 16];
                let (ac, _) = a.as_chunks::<16>();
                let (bc, _) = b[..N].as_chunks::<16>();
                for (x, y) in ac.iter().zip(bc) {
                    for k in 0..16 {
                        let yk = y[k];
                        ab[k] = ab[k].algebraic_add(x[k].algebraic_mul(yk));
                        bb[k] = bb[k].algebraic_add(yk.algebraic_mul(yk));
                    }
                }
                let eb: f32 = bb.iter().copied().sum();
                if eb <= SILENT {
                    return None;
                }
                let dot_ab: f32 = ab.iter().copied().sum();
                Some(dot_ab / (ea * eb).sqrt())
            }

            #[inline(always)]
            fn score_shift(
                lanes: [&[f32]; 2],
                taps: &[f32; TAPS],
                energy_taps: f32,
                reach: isize,
                shift: isize,
            ) -> Option<f32> {
                let start = usize::try_from(reach + shift).ok()?;
                let win = lanes[start & 1].get(start >> 1..(start >> 1) + TAPS)?;
                norm_corr_fused::<TAPS>(taps, energy_taps, win)
            }

            #[inline(always)]
            fn consider_shift(
                lanes: [&[f32]; 2],
                taps: &[f32; TAPS],
                energy_taps: f32,
                reach: isize,
                shift: isize,
                best: &mut isize,
                best_score: &mut f32,
            ) {
                if shift.abs() <= reach
                    && let Some(s) = score_shift(lanes, taps, energy_taps, reach, shift)
                    && s > *best_score + MARGIN
                {
                    (*best, *best_score) = (shift, s);
                }
            }

            let (mut even, mut odd) = ([0.0f32; LANE], [0.0f32; LANE]);
            let (pairs, _) = self.sums.as_chunks::<2>();
            let n_pairs = pairs.len().min(LANE);
            for i in 0..n_pairs {
                let [a, b] = pairs[i];
                even[i] = a;
                odd[i] = b;
            }
            let lanes = [&even[..n_pairs], &odd[..n_pairs]];
            let reach = isize::try_from(self.radius).unwrap_or(0);
            let mut best = 0isize;
            let mut best_score = score_shift(lanes, self.taps, self.energy_taps, reach, 0)
                .unwrap_or(f32::NEG_INFINITY);
            for k in (COARSE..=reach).step_by(COARSE as usize) {
                consider_shift(
                    lanes,
                    self.taps,
                    self.energy_taps,
                    reach,
                    k,
                    &mut best,
                    &mut best_score,
                );
                consider_shift(
                    lanes,
                    self.taps,
                    self.energy_taps,
                    reach,
                    -k,
                    &mut best,
                    &mut best_score,
                );
            }
            let coarse = best;
            for d in 1..COARSE {
                consider_shift(
                    lanes,
                    self.taps,
                    self.energy_taps,
                    reach,
                    coarse + d,
                    &mut best,
                    &mut best_score,
                );
                consider_shift(
                    lanes,
                    self.taps,
                    self.energy_taps,
                    reach,
                    coarse - d,
                    &mut best,
                    &mut best_score,
                );
            }
            if best == 0 {
                return 0;
            }
            let nominal = usize::try_from(reach)
                .ok()
                .and_then(|s| self.sums.get(s..s + SPAN))
                .and_then(|w| norm_corr_fused::<SPAN>(self.frames, self.energy_frames, w))
                .unwrap_or(f32::NEG_INFINITY);
            let verified = usize::try_from(reach + best)
                .ok()
                .and_then(|s| self.sums.get(s..s + SPAN))
                .and_then(|w| norm_corr_fused::<SPAN>(self.frames, self.energy_frames, w));
            if verified.is_some_and(|s| s > nominal + MARGIN) {
                best
            } else {
                0
            }
        }
    }
    vectorize(Work {
        taps,
        energy_taps,
        frames,
        energy_frames,
        sums,
        radius,
    })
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

/// Per-frame stereo gain-and-accumulate: `dst[i] += src[i] * amp[i]` via
/// runtime-dispatched `moose_simd::vectorize` (AVX-512 / AVX2+FMA / NEON).
#[inline]
pub fn mix_amp_stereo(dst: &mut [[f32; 2]], src: &[[f32; 2]], amp: &[[f32; 2]]) {
    let n = dst.len().min(src.len()).min(amp.len());
    let (Some(d), Some(s), Some(a)) = (
        dst.get_mut(..n).map(<[[f32; 2]]>::as_flattened_mut),
        src.get(..n).map(<[[f32; 2]]>::as_flattened),
        amp.get(..n).map(<[[f32; 2]]>::as_flattened),
    ) else {
        return;
    };
    struct Work<'a> {
        d: &'a mut [f32],
        s: &'a [f32],
        a: &'a [f32],
    }
    impl Vectorize for Work<'_> {
        type Output = ();
        #[inline(always)]
        fn run(self) {
            for ((x, &y), &g) in self.d.iter_mut().zip(self.s).zip(self.a) {
                *x = x.algebraic_add(y.algebraic_mul(g));
            }
        }
    }
    vectorize(Work { d, s, a });
}

/// Auto-vectorized stereo envelope-scaled 2×2 matrix accumulation:
/// `dst[i] += g * (src[i] * lv[i])` (with diagonal fast path when `g01 == g10 == 0`).
#[inline]
pub fn mix_env_matrix_stereo(
    dst: &mut [[f32; 2]],
    src: &[[f32; 2]],
    lv: &[f32],
    g: [[f32; 2]; 2],
) -> usize {
    let n = dst.len().min(src.len()).min(lv.len());
    let (dst, src, lv) = (&mut dst[..n], &src[..n], &lv[..n]);
    struct Work<'a> {
        dst: &'a mut [[f32; 2]],
        src: &'a [[f32; 2]],
        lv: &'a [f32],
        g: [[f32; 2]; 2],
    }
    impl Vectorize for Work<'_> {
        type Output = ();
        #[inline(always)]
        fn run(self) {
            let [[g00, g01], [g10, g11]] = self.g;
            if g01 == 0.0 && g10 == 0.0 {
                for ((f, &[sl, sr]), &e) in self.dst.iter_mut().zip(self.src).zip(self.lv) {
                    f[0] = f[0].algebraic_add(sl.algebraic_mul(e).algebraic_mul(g00));
                    f[1] = f[1].algebraic_add(sr.algebraic_mul(e).algebraic_mul(g11));
                }
            } else {
                for ((f, &[sl, sr]), &e) in self.dst.iter_mut().zip(self.src).zip(self.lv) {
                    let (s0, s1) = (sl.algebraic_mul(e), sr.algebraic_mul(e));
                    f[0] = f[0]
                        .algebraic_add(g00.algebraic_mul(s0).algebraic_add(g01.algebraic_mul(s1)));
                    f[1] = f[1]
                        .algebraic_add(g10.algebraic_mul(s0).algebraic_add(g11.algebraic_mul(s1)));
                }
            }
        }
    }
    vectorize(Work { dst, src, lv, g });
    n
}

/// Geometric envelope + stereo diagonal mix/fill (`FILL=false`: `dst += src * (env * g)`,
/// `FILL=true`: `dst = env * g`), keeping the serial `state *= step` recurrence and IEEE rounding
/// bit-identical across all SIMD tiers and block splits.
#[inline(always)]
fn geom_env_stereo<const FILL: bool>(
    dst: &mut [[f32; 2]],
    src: &[[f32; 2]],
    curve: [f64; 3],
    state: &mut f64,
    gain: [f32; 2],
) {
    let n = if FILL {
        dst.len()
    } else {
        dst.len().min(src.len())
    };
    if n == 0 {
        return;
    }
    struct Work<'a, const FILL: bool> {
        dst: &'a mut [[f32; 2]],
        src: &'a [[f32; 2]],
        curve: [f64; 3],
        state: &'a mut f64,
        gain: [f32; 2],
    }
    impl<const FILL: bool> Vectorize for Work<'_, FILL> {
        type Output = ();
        #[inline(always)]
        fn run(self) {
            let ([base, scale, step], [gl, gr]) = (self.curve, self.gain);
            let unity = gl == 1.0 && gr == 1.0;
            let mut st = *self.state;
            let (d8, dt) = self.dst.as_chunks_mut::<8>();
            let (s8, stail) = if FILL {
                (&[][..], &[][..])
            } else {
                self.src.as_chunks::<8>()
            };
            for (idx, dc) in d8.iter_mut().enumerate() {
                let mut lv = [0.0f32; 8];
                for q in 0..2 {
                    let a = st * step;
                    let b = a * step;
                    let c = b * step;
                    st = c * step;
                    let o = q * 4;
                    lv[o] = (base + scale * a) as f32;
                    lv[o + 1] = (base + scale * b) as f32;
                    lv[o + 2] = (base + scale * c) as f32;
                    lv[o + 3] = (base + scale * st) as f32;
                }
                if FILL {
                    for k in 0..8 {
                        let e = lv[k];
                        dc[k] = if unity { [e, e] } else { [e * gl, e * gr] };
                    }
                } else {
                    let sc = &s8[idx];
                    for k in 0..8 {
                        let e = lv[k];
                        let (l, r) = if unity { (e, e) } else { (e * gl, e * gr) };
                        dc[k][0] += sc[k][0] * l;
                        dc[k][1] += sc[k][1] * r;
                    }
                }
            }
            for (idx, d) in dt.iter_mut().enumerate() {
                st *= step;
                let e = (base + scale * st) as f32;
                let (l, r) = if unity { (e, e) } else { (e * gl, e * gr) };
                if FILL {
                    *d = [l, r];
                } else {
                    d[0] += stail[idx][0] * l;
                    d[1] += stail[idx][1] * r;
                }
            }
            *self.state = st;
        }
    }
    let src = if FILL { &[][..] } else { &src[..n] };
    vectorize(Work::<FILL> {
        dst: &mut dst[..n],
        src,
        curve,
        state,
        gain,
    });
}

/// Geometric envelope + stereo diagonal mix (`dst[i] += src[i] * (env[i] * g)`).
#[inline]
pub fn mix_geom_env_stereo(
    dst: &mut [[f32; 2]],
    src: &[[f32; 2]],
    curve: [f64; 3],
    state: &mut f64,
    gain: [f32; 2],
) {
    geom_env_stereo::<false>(dst, src, curve, state, gain);
}

/// Geometric envelope + pre-amp stereo diagonal fill (`dst[i] = [env[i] * gl, env[i] * gr]`).
#[inline]
pub fn fill_geom_env_stereo(
    dst: &mut [[f32; 2]],
    curve: [f64; 3],
    state: &mut f64,
    gain: [f32; 2],
) {
    geom_env_stereo::<true>(dst, &[], curve, state, gain);
}

#[inline(always)]
fn smooth_diag_stereo<const FILL: bool>(
    dst: &mut [[f32; 2]],
    src: &[[f32; 2]],
    cur: [f32; 2],
    tgt: [f32; 2],
    coef: f32,
    level: f32,
) -> (f32, f32) {
    let n = if FILL {
        dst.len()
    } else {
        dst.len().min(src.len())
    };
    if n == 0 {
        return (cur[0], cur[1]);
    }
    struct Work<'a, const FILL: bool> {
        dst: &'a mut [[f32; 2]],
        src: &'a [[f32; 2]],
        cur: [f32; 2],
        tgt: [f32; 2],
        coef: f32,
        level: f32,
    }
    impl<const FILL: bool> Vectorize for Work<'_, FILL> {
        type Output = (f32, f32);
        #[inline(always)]
        fn run(self) -> (f32, f32) {
            let ([mut gl, mut gr], [tl, tr], coef, level) =
                (self.cur, self.tgt, self.coef, self.level);
            let (d8, dt) = self.dst.as_chunks_mut::<8>();
            let (s8, st) = if FILL {
                (&[][..], &[][..])
            } else {
                self.src.as_chunks::<8>()
            };
            for (idx, dc) in d8.iter_mut().enumerate() {
                let mut g = [[0.0f32; 2]; 8];
                for slot in &mut g {
                    gl += (tl - gl) * coef;
                    gr += (tr - gr) * coef;
                    *slot = [gl, gr];
                }
                if FILL {
                    for k in 0..8 {
                        dc[k] = [g[k][0] * level, g[k][1] * level];
                    }
                } else {
                    let sc = &s8[idx];
                    for k in 0..8 {
                        dc[k][0] += sc[k][0] * (g[k][0] * level);
                        dc[k][1] += sc[k][1] * (g[k][1] * level);
                    }
                }
            }
            for (idx, slot) in dt.iter_mut().enumerate() {
                gl += (tl - gl) * coef;
                gr += (tr - gr) * coef;
                let (l, r) = (gl * level, gr * level);
                if FILL {
                    *slot = [l, r];
                } else {
                    slot[0] += st[idx][0] * l;
                    slot[1] += st[idx][1] * r;
                }
            }
            (gl, gr)
        }
    }
    let src = if FILL { &[][..] } else { &src[..n] };
    vectorize(Work::<FILL> {
        dst: &mut dst[..n],
        src,
        cur,
        tgt,
        coef,
        level,
    })
}

/// Vectorized one-pole diagonal gain smoothing into pre-amp stereo buffer.
#[inline]
pub fn fill_smooth_diag_amp_simd(
    dst: &mut [[f32; 2]],
    cur: [f32; 2],
    tgt: [f32; 2],
    coef: f32,
    level: f32,
) -> (f32, f32) {
    smooth_diag_stereo::<true>(dst, &[], cur, tgt, coef, level)
}

/// Vectorized one-pole diagonal gain smoothing + stereo mix.
#[inline]
pub fn mix_smooth_diag_stereo_simd(
    dst: &mut [[f32; 2]],
    src: &[[f32; 2]],
    cur: [f32; 2],
    tgt: [f32; 2],
    coef: f32,
    level: f32,
) -> (f32, f32) {
    smooth_diag_stereo::<false>(dst, src, cur, tgt, coef, level)
}

/// Applies envelope-modulated 2×2 matrix gain to a stereo chunk (SIMD when
/// the gain is stationary and tracing is off, scalar at quiet tail boundaries).
/// Returns the frames written, whether the tail ended the voice, and the peak,
/// which is only metered with `allow_simd` off.
#[inline]
pub fn mix_env_chunk<const PRE_AMP: bool>(
    dst: &mut [[f32; 2]],
    src: Option<&[[f32; 2]]>,
    lv: &[f32],
    gain: &mut [[f32; 2]; 2],
    target: [[f32; 2]; 2],
    (coef, scale, fixed_gain, allow_simd): (f32, f32, bool, bool),
    (silent_tail, check_tail, tail_silence, tail_frames): (&mut u32, bool, f32, u32),
) -> (usize, bool, f32) {
    let n = dst
        .len()
        .min(lv.len())
        .min(src.map_or(usize::MAX, |s| s.len()));
    if n == 0 {
        return (0, false, 0.0);
    }
    let dst = &mut dst[..n];
    let lv = &lv[..n];
    if fixed_gain && !check_tail && allow_simd && (!PRE_AMP || src.is_none()) {
        *silent_tail = 0;
        let w = if let Some(s) = src {
            let g = [
                [gain[0][0] * scale, gain[0][1] * scale],
                [gain[1][0] * scale, gain[1][1] * scale],
            ];
            mix_env_matrix_stereo(dst, &s[..n], lv, g)
        } else {
            let (gl, gr) = (
                (gain[0][0] + gain[0][1]) * scale,
                (gain[1][0] + gain[1][1]) * scale,
            );
            struct FillWork<'a, const PA: bool> {
                dst: &'a mut [[f32; 2]],
                lv: &'a [f32],
                gl: f32,
                gr: f32,
            }
            impl<const PA: bool> Vectorize for FillWork<'_, PA> {
                type Output = ();
                #[inline(always)]
                fn run(self) {
                    if PA {
                        for (slot, &e) in self.dst.iter_mut().zip(self.lv) {
                            *slot = [e.algebraic_mul(self.gl), e.algebraic_mul(self.gr)];
                        }
                    } else {
                        for (slot, &e) in self.dst.iter_mut().zip(self.lv) {
                            slot[0] += e.algebraic_mul(self.gl);
                            slot[1] += e.algebraic_mul(self.gr);
                        }
                    }
                }
            }
            vectorize(FillWork::<PRE_AMP> { dst, lv, gl, gr });
            n
        };
        return (w, false, 0.0);
    }
    // A release usually spends many spans above the silence threshold. With
    // stationary gain, test all the levels together, then mix/fill without a
    // loop-carried tail counter. Keep the scalar path for any quiet frame.
    // Smoothing can round back to the same gain before reaching its target.
    if check_tail && allow_simd {
        let stationary = fixed_gain
            || gain
                .as_flattened()
                .iter()
                .zip(target.as_flattened())
                .all(|(&g, &t)| (g + (t - g) * coef).to_bits() == g.to_bits());
        if stationary {
            let limits = [scale, tail_silence];
            if PRE_AMP && src.is_none() {
                if vectorize(LoudReleasePreAmp(dst, lv, *gain, limits)) {
                    *silent_tail = 0;
                    return (n, false, 0.0);
                }
            } else if !PRE_AMP
                && let Some(s) = src
                && vectorize(LoudRelease(dst, &s[..n], lv, *gain, limits))
            {
                *silent_tail = 0;
                return (n, false, 0.0);
            }
        }
    }
    // When this chunk cannot exhaust the tail budget, only its final
    // quiet suffix matters. A loud last frame erases the entire history.
    // Use the general loop below whenever a stop is possible.
    if allow_simd
        && (!check_tail || n < tail_frames.saturating_sub(*silent_tail) as usize)
        && gain[0][1] == 0.
        && gain[1][0] == 0.
        && target[0][1] == 0.
        && target[1][0] == 0.
        && (PRE_AMP && src.is_none() || !PRE_AMP && src.is_some())
    {
        let initial = [gain[0][0], gain[1][1]];
        let advance = |[l, r]: [f32; 2]| {
            if fixed_gain {
                [l, r]
            } else {
                [l + (target[0][0] - l) * coef, r + (target[1][1] - r) * coef]
            }
        };
        let mut g = initial;
        if PRE_AMP {
            for (d, &e) in dst.iter_mut().zip(lv) {
                g = advance(g);
                let level = e * scale;
                *d = [g[0] * level, g[1] * level];
            }
        } else if let Some(s) = src {
            for ((d, &[sl, sr]), &e) in dst.iter_mut().zip(&s[..n]).zip(lv) {
                g = advance(g);
                let level = e * scale;
                d[0] += g[0] * (sl * level);
                d[1] += g[1] * (sr * level);
            }
        }
        let quiet =
            |e: f32, [l, r]: [f32; 2]| (e * scale).abs() * l.abs().max(r.abs()) < tail_silence;
        if check_tail && quiet(lv[n - 1], g) {
            // Replay just the gain recurrence, with identical f32 rounding.
            let mut probe = initial;
            for &e in lv {
                probe = advance(probe);
                *silent_tail = if quiet(e, probe) { *silent_tail + 1 } else { 0 };
            }
        } else {
            *silent_tail = 0;
        }
        [gain[0][0], gain[1][1]] = g;
        return (n, false, 0.0);
    }
    let (mut written, mut peak) = (0usize, 0.0f32);
    for (k, (slot, &e)) in dst.iter_mut().zip(lv).enumerate() {
        if !fixed_gain {
            for (g, t) in gain
                .as_flattened_mut()
                .iter_mut()
                .zip(target.as_flattened())
            {
                *g += (t - *g) * coef;
            }
        }
        let [sl, sr] = src.map_or([1.0, 1.0], |s| s[k]);
        let env_scale = e * scale;
        let (in_l, in_r) = (sl * env_scale, sr * env_scale);
        let [[ll, lr], [rl, rr]] = *gain;
        let (l, r) = (ll * in_l + lr * in_r, rl * in_l + rr * in_r);
        if !allow_simd {
            peak = peak.max(l.abs().max(r.abs()));
        }
        if PRE_AMP {
            *slot = [l, r];
        } else {
            slot[0] += l;
            slot[1] += r;
        }
        written += 1;
        if check_tail {
            // Cull only when the voice's own gain ceiling (not instantaneous sample
            // amplitude) has decayed below `tail_silence`, so quiet gaps in a sample
            // during release or fade-out never cut off subsequent audio.
            let gain_ceiling = env_scale.abs() * (ll.abs() + lr.abs()).max(rl.abs() + rr.abs());
            if gain_ceiling < tail_silence {
                *silent_tail += 1;
                if *silent_tail >= tail_frames {
                    return (written, true, peak);
                }
            } else {
                *silent_tail = 0;
            }
        } else {
            *silent_tail = 0;
        }
    }
    (written, false, peak)
}

/// Pre-amp counterpart of [`LoudRelease`]: fills `dst[i] = [e * gl, e * gr]` when
/// every frame's gain ceiling stays above the tail-silence threshold.
struct LoudReleasePreAmp<'a>(&'a mut [[f32; 2]], &'a [f32], [[f32; 2]; 2], [f32; 2]);

impl Vectorize for LoudReleasePreAmp<'_> {
    type Output = bool;
    #[inline(always)]
    fn run(self) -> bool {
        let Self(dst, lv, [[ll, lr], [rl, rr]], [scale, silence]) = self;
        let ceiling = (ll.abs() + lr.abs()).max(rl.abs() + rr.abs());
        let quiet = |any, &e: &f32| any | ((e * scale).abs() * ceiling < silence);
        if lv.iter().fold(false, quiet) {
            return false;
        }
        let (gl, gr) = (ll + lr, rl + rr);
        for (d, &e) in dst.iter_mut().zip(lv) {
            let es = e * scale;
            *d = [gl * es, gr * es];
        }
        true
    }
}

/// Mixes a release whose gain stands still, unless the gain ceiling of any
/// frame is under the silence threshold: then it mixes nothing and returns
/// false. Keeps the scalar multiplication order, so every tier is bit-identical.
/// Fields: output, source, levels, gain and `[scale, silence]`.
struct LoudRelease<'a>(
    &'a mut [[f32; 2]],
    &'a [[f32; 2]],
    &'a [f32],
    [[f32; 2]; 2],
    [f32; 2],
);

impl Vectorize for LoudRelease<'_> {
    type Output = bool;
    #[inline(always)]
    fn run(self) -> bool {
        let Self(dst, src, lv, [[ll, lr], [rl, rr]], [scale, silence]) = self;
        let ceiling = (ll.abs() + lr.abs()).max(rl.abs() + rr.abs());
        let quiet = |any, &e: &f32| any | ((e * scale).abs() * ceiling < silence);
        if lv.iter().fold(false, quiet) {
            return false;
        }
        for ((d, &[sl, sr]), &e) in dst.iter_mut().zip(src).zip(lv) {
            let (l, r) = (sl * (e * scale), sr * (e * scale));
            d[0] += ll * l + lr * r;
            d[1] += rl * l + rr * r;
        }
        true
    }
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
    for (d, &[l, r]) in d_pairs.iter_mut().zip(s_pairs.iter()) {
        d[0] = l.mul_add(gl, d[0]);
        d[1] = r.mul_add(gr, d[1]);
    }
}

/// Constant-step banked windowed-sinc stereo resampler using stereo-duplicated
/// 8-float-padded rows (`rows: &[[f32; 8]]`, `chunks_per_row` chunks per phase).
#[inline]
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
            sinc_const_drive_avx2(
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

/// Ramped-step banked windowed-sinc stereo resampler for a contiguous sub-run
/// that stays within a single `SincBank`, using closed-form `f64` travel.
#[inline]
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
            sinc_ramped_drive_avx2(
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

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2,fma")]
fn sinc_const_drive_avx2(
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
        |tc, u0, u1, a32| sinc_dot_chunks_avx2(tc, u0, u1, a32),
    )
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2,fma")]
fn sinc_ramped_drive_avx2(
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
        |tc, u0, u1, a32| sinc_dot_chunks_avx2(tc, u0, u1, a32),
    )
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
#[inline]
fn sinc_dot_chunks_avx2(tc: &[[f32; 8]], u0: &[[f32; 8]], u1: &[[f32; 8]], a32: f32) -> [f32; 2] {
    use std::arch::x86_64::{
        __m256, _mm_add_ps, _mm_cvtss_f32, _mm_movehl_ps, _mm_shuffle_ps, _mm256_castps256_ps128,
        _mm256_extractf128_ps, _mm256_fmadd_ps, _mm256_set1_ps, _mm256_setzero_ps, _mm256_sub_ps,
    };
    let mut acc0 = _mm256_setzero_ps();
    let mut acc1 = _mm256_setzero_ps();
    for ((x, u), v) in tc.iter().zip(u0).zip(u1) {
        let vx: __m256 = unsafe { std::mem::transmute(*x) };
        let vu: __m256 = unsafe { std::mem::transmute(*u) };
        let vv: __m256 = unsafe { std::mem::transmute(*v) };
        acc0 = _mm256_fmadd_ps(vx, vu, acc0);
        acc1 = _mm256_fmadd_ps(vx, vv, acc1);
    }
    let blended = _mm256_fmadd_ps(_mm256_set1_ps(a32), _mm256_sub_ps(acc1, acc0), acc0);
    let s128 = _mm_add_ps(
        _mm256_castps256_ps128(blended),
        _mm256_extractf128_ps::<1>(blended),
    );
    let pair = _mm_add_ps(s128, _mm_movehl_ps(s128, s128));
    [
        _mm_cvtss_f32(pair),
        _mm_cvtss_f32(_mm_shuffle_ps::<0x55>(pair, pair)),
    ]
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2,fma")]
fn sinc_dot_pair_avx2(taps: &[[f32; 2]], u0: &[[f32; 8]], u1: &[[f32; 8]], a32: f32) -> [f32; 2] {
    let (tc, _) = taps.as_flattened().as_chunks::<8>();
    sinc_dot_chunks_avx2(tc, u0, u1, a32)
}

#[inline(always)]
fn eval_sine_phase(t: f32) -> f32 {
    let u0 = if t >= 0.5 { t - 1.0 } else { t };
    let u1 = if u0 > 0.25 { 0.5 - u0 } else { u0 };
    let u = if u0 < -0.25 { -0.5 - u0 } else { u1 };
    let x = u.algebraic_mul(TAU);
    let x2 = x.algebraic_mul(x);
    let x4 = x2.algebraic_mul(x2);
    let lo = (-1.0f32 / 6.0).algebraic_mul(x2).algebraic_add(1.0);
    let mid = (-1.0f32 / 5_040.0)
        .algebraic_mul(x2)
        .algebraic_add(1.0 / 120.0);
    let hi = (-1.0f32 / 39_916_800.0)
        .algebraic_mul(x2)
        .algebraic_add(1.0 / 362_880.0);
    let poly = x4
        .algebraic_mul(x4.algebraic_mul(hi).algebraic_add(mid))
        .algebraic_add(lo);
    x.algebraic_mul(poly)
}

/// Constant-step sine oscillator (`phase in [0, 1)`).
#[inline]
pub fn osc_sine_const(phase: f64, dt: f64, out: &mut [[f32; 2]]) -> f64 {
    struct Work<'a> {
        phase: f64,
        dt: f64,
        out: &'a mut [[f32; 2]],
    }
    impl Vectorize for Work<'_> {
        type Output = f64;
        #[inline(always)]
        fn run(self) -> f64 {
            let Self { mut phase, dt, out } = self;
            let dt32 = dt as f32;
            let offsets16: [f32; 16] = std::array::from_fn(|i| dt32 * i as f32);
            let step16 = dt * 16.0;
            let (chunks, rem) = out.as_chunks_mut::<16>();
            for chunk in chunks {
                let p0 = phase as f32;
                let mut vals = [0.0f32; 16];
                for i in 0..16 {
                    let p = p0 + offsets16[i];
                    let t = p - p.floor();
                    vals[i] = eval_sine_phase(t);
                }
                for i in 0..16 {
                    let v = vals[i];
                    chunk[i] = [v, v];
                }
                phase += step16;
                phase -= phase.floor();
            }
            for frame in rem {
                let t = (phase - phase.floor()) as f32;
                let v = eval_sine_phase(t);
                *frame = [v, v];
                phase += dt;
                phase -= phase.floor();
            }
            phase
        }
    }
    vectorize(Work { phase, dt, out })
}

#[inline(always)]
fn eval_saw_phase(t: f32, dt32: f32, inv_dt: f32, one_m_dt: f32, sign: f32) -> f32 {
    let x_lo = t.algebraic_mul(inv_dt);
    let b_lo = x_lo
        .algebraic_mul(2.0f32.algebraic_sub(x_lo))
        .algebraic_sub(1.0);
    let x_hi = t.algebraic_sub(1.0).algebraic_mul(inv_dt);
    let b_hi = x_hi
        .algebraic_mul(x_hi.algebraic_add(2.0))
        .algebraic_add(1.0);
    let blep = if t < dt32 {
        b_lo
    } else if t > one_m_dt {
        b_hi
    } else {
        0.0
    };
    let raw = 2.0f32
        .algebraic_mul(t)
        .algebraic_sub(1.0)
        .algebraic_sub(blep);
    raw.algebraic_mul(sign)
}

/// Constant-step polyBLEP saw/ramp oscillator.
#[inline]
pub fn osc_saw_const(phase: f64, dt: f64, out: &mut [[f32; 2]], ramp: bool) -> f64 {
    struct Work<'a> {
        phase: f64,
        dt: f64,
        out: &'a mut [[f32; 2]],
        ramp: bool,
    }
    impl Vectorize for Work<'_> {
        type Output = f64;
        #[inline(always)]
        fn run(self) -> f64 {
            let Self {
                mut phase,
                dt,
                out,
                ramp,
            } = self;
            let dt32 = dt as f32;
            let dt_pos = dt32.max(0.0);
            let inv_dt = if dt_pos > 0.0 { 1.0 / dt_pos } else { 0.0 };
            let one_m_dt = 1.0 - dt_pos;
            let sign = if ramp { 1.0f32 } else { -1.0f32 };
            let offsets16: [f32; 16] = std::array::from_fn(|i| dt32 * i as f32);
            let step16 = dt * 16.0;
            let (chunks, rem) = out.as_chunks_mut::<16>();
            for chunk in chunks {
                let p0 = phase as f32;
                let mut vals = [0.0f32; 16];
                for i in 0..16 {
                    let p = p0 + offsets16[i];
                    let t = p - p.floor();
                    vals[i] = eval_saw_phase(t, dt_pos, inv_dt, one_m_dt, sign);
                }
                for i in 0..16 {
                    let v = vals[i];
                    chunk[i] = [v, v];
                }
                phase += step16;
                phase -= phase.floor();
            }
            for frame in rem {
                let t = (phase - phase.floor()) as f32;
                let v = eval_saw_phase(t, dt_pos, inv_dt, one_m_dt, sign);
                *frame = [v, v];
                phase += dt;
                phase -= phase.floor();
            }
            phase
        }
    }
    vectorize(Work {
        phase,
        dt,
        out,
        ramp,
    })
}

/// 4-voice stereo Structure-of-Arrays TPT State Variable Filter (8 lanes =
/// `[v0_L, v0_R, v1_L, v1_R, v2_L, v2_R, v3_L, v3_R]`) stepping all 4 stereo
/// voices in lockstep.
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

#[inline(always)]
fn svf_4voice_lp2_inner(state: &mut Svf4State, mut io: [&mut [[f32; 2]]; 4]) {
    let n = io.iter().map(|b| b.len()).min().unwrap_or(0);
    let mut ic1 = state.ic1;
    let mut ic2 = state.ic2;
    let a1 = state.a1;
    let a2 = state.a2;
    let a3 = state.a3;
    let [b0, b1, b2, b3] = &mut io;
    let (Some(s0), Some(s1), Some(s2), Some(s3)) = (
        b0.get_mut(..n),
        b1.get_mut(..n),
        b2.get_mut(..n),
        b3.get_mut(..n),
    ) else {
        return;
    };
    for i in 0..n {
        let f0 = s0[i];
        let f1 = s1[i];
        let f2 = s2[i];
        let f3 = s3[i];
        let vin = [f0[0], f0[1], f1[0], f1[1], f2[0], f2[1], f3[0], f3[1]];
        let mut out = [0.0f32; 8];
        for l in 0..8 {
            let v3 = vin[l].algebraic_sub(ic2[l]);
            let v1 = a1[l]
                .algebraic_mul(ic1[l])
                .algebraic_add(a2[l].algebraic_mul(v3));
            let v2 = a2[l]
                .algebraic_mul(ic1[l])
                .algebraic_add(a3[l].algebraic_mul(v3).algebraic_add(ic2[l]));
            ic1[l] = v1.algebraic_add(v1).algebraic_sub(ic1[l]);
            ic2[l] = v2.algebraic_add(v2).algebraic_sub(ic2[l]);
            out[l] = v2;
        }
        s0[i] = [out[0], out[1]];
        s1[i] = [out[2], out[3]];
        s2[i] = [out[4], out[5]];
        s3[i] = [out[6], out[7]];
    }
    state.ic1 = ic1;
    state.ic2 = ic2;
}

/// Processes 4 stereo voice buffers in parallel through a 2-pole TPT SVF lowpass.
#[inline]
pub fn svf_4voice_lp2_block(state: &mut Svf4State, io: [&mut [[f32; 2]]; 4]) {
    // 8 f32 lanes fit one 256-bit YMM register; compiling this body with
    // `avx512f` triggers an LLVM SLP pass that merges `ic1`+`ic2` into a ZMM
    // with per-sample cross-lane shuffles (2.2x slower). Dispatching at AVX2
    // on x86_64 AVX2+ CPUs keeps clean 256-bit YMM FMA (-32% vs hand AVX2).
    #[cfg(target_arch = "x86_64")]
    if moose_simd::tier() >= moose_simd::Tier::Avx2 {
        #[target_feature(enable = "avx2,fma")]
        fn run_avx2(state: &mut Svf4State, io: [&mut [[f32; 2]]; 4]) {
            svf_4voice_lp2_inner(state, io);
        }
        // SAFETY: `moose_simd::tier() >= Tier::Avx2` verified avx2 + fma.
        unsafe { run_avx2(state, io) };
        return;
    }
    struct Work<'a, 'b> {
        state: &'a mut Svf4State,
        io: [&'b mut [[f32; 2]]; 4],
    }
    impl Vectorize for Work<'_, '_> {
        type Output = ();
        #[inline(always)]
        fn run(self) {
            svf_4voice_lp2_inner(self.state, self.io);
        }
    }
    vectorize(Work { state, io });
}

/// Runtime-dispatched constant-step wavetable renderer (hoists morph/blend/lofi
/// branches outside the inner sample loop and compiles Hermite + 5-tap FIR with FMA).
#[inline]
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
    struct Work<'a> {
        s00: &'a [i16],
        s01: &'a [i16],
        s10: &'a [i16],
        s11: &'a [i16],
        morph: f32,
        blend: f32,
        lofi: bool,
        start_p: f64,
        step_p: f64,
        total_scale: f32,
        fir: Option<(f32, f32)>,
        tail: &'a mut [f32; 4],
        last: &'a mut f32,
        out: &'a mut [[f32; 2]],
    }
    impl Vectorize for Work<'_> {
        type Output = ();
        #[inline(always)]
        fn run(self) {
            wavetable_fast_const_inner(
                self.s00,
                self.s01,
                self.s10,
                self.s11,
                self.morph,
                self.blend,
                self.lofi,
                self.start_p,
                self.step_p,
                self.total_scale,
                self.fir,
                self.tail,
                self.last,
                self.out,
            );
        }
    }
    vectorize(Work {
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
    });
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
    if len == 0 || s1.is_empty() {
        return 0.0;
    }
    if s1.len() != len {
        let a = wt_read_one(s0, q, lofi);
        let b = wt_read_one(s1, q, lofi);
        return a.algebraic_add((b - a).algebraic_mul(morph));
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
    fn release_mix_matches_scalar_through_threshold_and_stop() {
        let src: [[f32; 2]; 64] = std::array::from_fn(|i| {
            let x = i as f32 * 0.21;
            [x.sin(), x.cos()]
        });
        for gain in [
            [[0.75_f32, -0.25], [0.125, 0.375]],
            [[0.75, 0.0], [0.0, -0.375]],
        ] {
            let next = gain[0][0].next_up();
            for target in [
                gain,
                [[next, -0.25], gain[1]],
                [[0.25, 0.0], gain[1]],
                [[0.1, 0.0], [0.0, 0.4]],
            ] {
                for (start, end, len) in [
                    (0, 0, 0),
                    (0, 0, 64),
                    (0, 1, 64),
                    (0, 29, 64),
                    (0, 64, 64),
                    (7, 19, 33),
                ] {
                    let mut levels = [0.0; 64];
                    levels[start..end].fill(0.5);
                    let render = |simd, check_tail, mut tail| {
                        let mut out = [[0.03, -0.07]; 64];
                        let mut matrix = gain;
                        let (frames, stop, _) = mix_env_chunk::<false>(
                            &mut out,
                            Some(&src),
                            &levels[..len],
                            &mut matrix,
                            target,
                            (0.01, 0.87, gain == target, simd),
                            (&mut tail, check_tail, 1e-6, 512),
                        );
                        // Only the traced (scalar) paths meter their peak.
                        let bits = out.map(|frame| frame.map(f32::to_bits));
                        (bits, matrix, tail, (frames, stop))
                    };
                    for tail in [0, 447, 448, 510, 512] {
                        assert_eq!(render(true, true, tail), render(false, true, tail));
                    }
                    if len != 64 {
                        continue;
                    }
                    if gain != target {
                        assert_eq!(render(true, false, 510), render(false, false, 510));
                    } else {
                        // The existing stationary path folds scale into the matrix,
                        // and allows reassociation.
                        let (samples, matrix, tail, stats) = render(true, false, 510);
                        assert_eq!((matrix, tail, stats), (gain, 0, (64, false)));
                        for (i, frame) in samples.iter().enumerate() {
                            for ch in 0..2 {
                                let [l, r] = gain[ch].map(f64::from);
                                let [a, b] = src[i].map(f64::from);
                                let expected = [0.03, -0.07][ch]
                                    + (l * a + r * b) * f64::from(levels[i]) * 0.87;
                                assert!(
                                    (f64::from(f32::from_bits(frame[ch])) - expected).abs() < 1e-7
                                );
                            }
                        }
                    }
                }
            }
        }
    }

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

    fn svf_4voice_lp2_scalar(state: &mut Svf4State, mut io: [&mut [[f32; 2]]; 4]) {
        let n = io.iter().map(|b| b.len()).min().unwrap_or(0);
        let [b0, b1, b2, b3] = &mut io;
        for (((f0, f1), f2), f3) in b0[..n]
            .iter_mut()
            .zip(&mut b1[..n])
            .zip(&mut b2[..n])
            .zip(&mut b3[..n])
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
        pub(super) fn unit(&mut self) -> f64 {
            (self.next_u64() >> 11) as f64 / (1u64 << 53) as f64
        }
        pub(super) fn range(&mut self, lo: f64, hi: f64) -> f64 {
            lo + (hi - lo) * self.unit()
        }
        pub(super) fn index(&mut self, bound: usize) -> usize {
            (self.next_u64() as usize) % bound
        }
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
    }

    const LENS: [usize; 16] = [0, 1, 2, 3, 4, 5, 7, 8, 9, 15, 16, 17, 31, 33, 64, 131];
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

    #[test]
    fn dispatch_mix_scaled_stereo_matches_scalar() {
        let mut rng = Rng::new(1);
        for &n in &LENS {
            for &scale in &SCALES {
                for src_n in [n.saturating_sub(3), n, n + 5] {
                    let src = rng.frames(src_n, scale);
                    let dst0 = rng.frames(n, scale);
                    let (gl, gr) = (rng.range(-2.0, 2.0) as f32, rng.range(-2.0, 2.0) as f32);
                    for (gl, gr) in [(gl, gr), (gl, gl)] {
                        let mut got = dst0.clone();
                        let mut want = dst0.clone();
                        mix_scaled_stereo(&mut got, &src, gl, gr);
                        mix_scaled_stereo_scalar(&mut want, &src, gl, gr);
                        assert_frames_close(&got, &want, 1e-6 * scale, "mix_scaled_stereo");
                    }
                }
            }
        }
    }

    #[test]
    fn dispatch_sinc_dot_pair_matches_scalar() {
        let mut rng = Rng::new(2);
        for chunks in [1usize, 2, 3, 4, 5] {
            for &scale in &SCALES {
                let taps = rng.frames(chunks * 4, scale);
                let u0: Vec<[f32; 8]> = (0..chunks)
                    .map(|_| std::array::from_fn(|_| rng.sample(1.0)))
                    .collect();
                let u1: Vec<[f32; 8]> = (0..chunks)
                    .map(|_| std::array::from_fn(|_| rng.sample(1.0)))
                    .collect();
                let a32 = rng.unit() as f32;
                let (tc, _) = taps.as_flattened().as_chunks::<8>();
                let got = sinc_dot_pair(&taps, &u0, &u1, a32);
                let want = sinc_dot_reduce_scalar(tc, &u0, &u1, a32);
                assert_frames_close(&[got], &[want], 2e-5 * scale, "sinc_dot_pair");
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

    #[test]
    fn dispatch_sinc_const_stereo_matches_scalar() {
        let mut rng = Rng::new(3);
        for &n in &LENS {
            for &scale in &SCALES {
                let sc = sinc_case(&mut rng, scale);
                let (cpr, half, padded) = (sc.chunks_per_row, sc.half, sc.padded_frames);
                let step = rng.range(0.3, 2.5);
                let base_rel = half as f64 + rng.range(0.0, 4.0);
                let sentinel = vec![[7.0f32, -7.0]; n];
                let (mut got, mut want) = (sentinel.clone(), sentinel);
                let got_n = sinc_const_stereo(
                    &sc.window,
                    &mut got,
                    &sc.rows,
                    sc.bank_phases,
                    cpr,
                    half,
                    padded,
                    base_rel,
                    step,
                );
                let want_n = sinc_const_drive(
                    &sc.window,
                    &mut want,
                    &sc.rows,
                    sc.bank_phases,
                    cpr,
                    half,
                    padded,
                    base_rel,
                    step,
                    sinc_dot_reduce_scalar,
                );
                assert_eq!(got_n, want_n, "sinc_const_stereo: frames written");
                let tol = 1e-6 * scale * (8 * cpr) as f32;
                assert_frames_close(&got, &want, tol, "sinc_const_stereo");
            }
        }
    }

    #[test]
    fn dispatch_sinc_ramped_bank_stereo_matches_scalar() {
        let mut rng = Rng::new(4);
        for &n in &LENS {
            for &scale in &SCALES {
                let sc = sinc_case(&mut rng, scale);
                let (cpr, half, padded) = (sc.chunks_per_row, sc.half, sc.padded_frames);
                let step = rng.range(0.4, 1.6);
                let per_frame = rng.range(-0.01, 0.01);
                let ramp_frames = rng.index(40) as u64;
                let start_k = rng.index(8) as u64;
                let base = half as f64 + rng.range(0.0, 3.0);
                let sentinel = vec![[7.0f32, -7.0]; n];
                let (mut got, mut want) = (sentinel.clone(), sentinel);
                let got_n = sinc_ramped_bank_stereo(
                    &sc.window,
                    &mut got,
                    &sc.rows,
                    sc.bank_phases,
                    cpr,
                    half,
                    padded,
                    base,
                    step,
                    per_frame,
                    ramp_frames,
                    start_k,
                );
                let want_n = sinc_ramped_drive(
                    &sc.window,
                    &mut want,
                    &sc.rows,
                    sc.bank_phases,
                    cpr,
                    half,
                    padded,
                    base,
                    step,
                    per_frame,
                    ramp_frames,
                    start_k,
                    sinc_dot_reduce_scalar,
                );
                assert_eq!(got_n, want_n, "sinc_ramped_bank_stereo: frames written");
                let tol = 1e-6 * scale * (8 * cpr) as f32;
                assert_frames_close(&got, &want, tol, "sinc_ramped_bank_stereo");
            }
        }
    }

    #[test]
    fn dispatch_osc_sine_const_matches_scalar() {
        let mut rng = Rng::new(6);
        for &n in &LENS {
            for _ in 0..4 {
                let phase = rng.unit();
                let dt = rng.range(1e-4, 0.3);
                let mut got = vec![[0.0; 2]; n];
                let mut want = vec![[0.0; 2]; n];
                let p_got = osc_sine_const(phase, dt, &mut got);
                let p_want = osc_sine_const_scalar(phase, dt, &mut want);
                assert_frames_close(&got, &want, 5e-5, "osc_sine_const");
                let d = (p_got - p_want).abs();
                assert!(d.min(1.0 - d) < 1e-9);
            }
        }
    }

    #[test]
    fn dispatch_osc_saw_const_matches_scalar() {
        let mut rng = Rng::new(7);
        for &n in &LENS {
            for ramp in [false, true] {
                let phase = rng.unit();
                let dt = rng.range(1e-4, 0.25);
                let mut got = vec![[0.0; 2]; n];
                let mut want = vec![[0.0; 2]; n];
                let p_got = osc_saw_const(phase, dt, &mut got, ramp);
                let p_want = osc_saw_const_scalar(phase, dt, &mut want, ramp);
                assert_frames_close(&got, &want, 5e-4, "osc_saw_const");
                let d = (p_got - p_want).abs();
                assert!(d.min(1.0 - d) < 1e-9);
            }
        }
    }

    #[test]
    fn dispatch_svf_4voice_lp2_matches_scalar() {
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
            {
                let [a, b, c, d] = &mut got;
                svf_4voice_lp2_block(&mut s_got, [a, b, c, d]);
            }
            {
                let [a, b, c, d] = &mut want;
                svf_4voice_lp2_scalar(&mut s_want, [a, b, c, d]);
            }
            for v in 0..4 {
                assert_frames_close(&got[v], &want[v], 1e-4, "svf_4voice_lp2");
            }
            let st = |s: &Svf4State| {
                let mut v = s.ic1.to_vec();
                v.extend(s.ic2);
                v.chunks(2).map(|c| [c[0], c[1]]).collect::<Vec<_>>()
            };
            assert_frames_close(&st(&s_got), &st(&s_want), 1e-4, "svf_4voice_lp2 state");
        }
    }

    #[test]
    fn tier_flags_match_arch() {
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
            assert!(!has_avx2_fma());
        }

        #[test]
        fn neon_mix_scaled_stereo_matches_scalar() {
            let mut rng = Rng::new(1);
            for &n in &LENS {
                for &scale in &SCALES {
                    let src = rng.frames(n, scale);
                    let dst0 = rng.frames(n, scale);
                    let (gl, gr) = (rng.range(-2.0, 2.0) as f32, rng.range(-2.0, 2.0) as f32);
                    let (mut got, mut want) = (dst0.clone(), dst0);
                    neon::mix_scaled_stereo(&mut got, &src, gl, gr);
                    mix_scaled_stereo_scalar(&mut want, &src, gl, gr);
                    assert_frames_close(&got, &want, 1e-6 * scale, "neon::mix_scaled_stereo");
                }
            }
        }

        #[test]
        fn neon_sinc_const_drive_matches_scalar() {
            let mut rng = Rng::new(3);
            for &n in &LENS {
                for &scale in &SCALES {
                    let sc = sinc_case(&mut rng, scale);
                    let (cpr, half, padded) = (sc.chunks_per_row, sc.half, sc.padded_frames);
                    let step = rng.range(0.3, 2.5);
                    let base_rel = half as f64 + rng.range(0.0, 4.0);
                    let sentinel = vec![[7.0f32, -7.0]; n];
                    let (mut got, mut want) = (sentinel.clone(), sentinel);
                    let got_n = sinc_const_drive(
                        &sc.window,
                        &mut got,
                        &sc.rows,
                        sc.bank_phases,
                        cpr,
                        half,
                        padded,
                        base_rel,
                        step,
                        neon::sinc_dot_reduce,
                    );
                    let want_n = sinc_const_drive(
                        &sc.window,
                        &mut want,
                        &sc.rows,
                        sc.bank_phases,
                        cpr,
                        half,
                        padded,
                        base_rel,
                        step,
                        sinc_dot_reduce_scalar,
                    );
                    assert_eq!(got_n, want_n);
                    assert_frames_close(
                        &got,
                        &want,
                        1e-6 * scale * (8 * cpr) as f32,
                        "neon_sinc_const",
                    );
                }
            }
        }

        #[test]
        fn neon_sinc_ramped_drive_matches_scalar() {
            let mut rng = Rng::new(4);
            for &n in &LENS {
                for &scale in &SCALES {
                    let sc = sinc_case(&mut rng, scale);
                    let (cpr, half, padded) = (sc.chunks_per_row, sc.half, sc.padded_frames);
                    let step = rng.range(0.4, 1.6);
                    let per_frame = rng.range(-0.01, 0.01);
                    let ramp_frames = rng.index(40) as u64;
                    let start_k = rng.index(8) as u64;
                    let base = half as f64 + rng.range(0.0, 3.0);
                    let sentinel = vec![[7.0f32, -7.0]; n];
                    let (mut got, mut want) = (sentinel.clone(), sentinel);
                    let got_n = sinc_ramped_drive(
                        &sc.window,
                        &mut got,
                        &sc.rows,
                        sc.bank_phases,
                        cpr,
                        half,
                        padded,
                        base,
                        step,
                        per_frame,
                        ramp_frames,
                        start_k,
                        neon::sinc_dot_reduce,
                    );
                    let want_n = sinc_ramped_drive(
                        &sc.window,
                        &mut want,
                        &sc.rows,
                        sc.bank_phases,
                        cpr,
                        half,
                        padded,
                        base,
                        step,
                        per_frame,
                        ramp_frames,
                        start_k,
                        sinc_dot_reduce_scalar,
                    );
                    assert_eq!(got_n, want_n);
                    assert_frames_close(
                        &got,
                        &want,
                        1e-6 * scale * (8 * cpr) as f32,
                        "neon_sinc_ramped",
                    );
                }
            }
        }
    }

    #[test]
    fn mix_amp_stereo_matches_f64_oracle() {
        let mut rng = Rng::new(0x5EED_A110);
        let lens = [
            0usize, 1, 2, 3, 7, 15, 16, 17, 31, 32, 33, 64, 127, 256, 512,
        ];
        for &n in &lens {
            for &scale in &SCALES {
                let dst0 = rng.frames(n, scale);
                let src = rng.frames(n, scale);
                let amp = rng.frames(n, 2.0);
                let mut got = dst0.clone();
                mix_amp_stereo(&mut got, &src, &amp);
                let want: Vec<[f32; 2]> = dst0
                    .iter()
                    .zip(&src)
                    .zip(&amp)
                    .map(|((d, s), a)| {
                        [
                            (f64::from(d[0]) + f64::from(s[0]) * f64::from(a[0])) as f32,
                            (f64::from(d[1]) + f64::from(s[1]) * f64::from(a[1])) as f32,
                        ]
                    })
                    .collect();
                assert_frames_close(&got, &want, 1e-5 * scale.max(1e-6), "mix_amp_stereo_f64");
            }
        }
        // Edge cases: silence and denormals.
        let mut dst = vec![[0.0f32; 2]; 37];
        let src = vec![[1e-40f32, -1e-40f32]; 37];
        let amp = vec![[0.5f32, 0.25f32]; 37];
        mix_amp_stereo(&mut dst, &src, &amp);
        for frame in &dst {
            assert!(frame[0].is_finite() && frame[1].is_finite());
        }
    }

    #[test]
    fn wavetable_mismatched_mip_spans_match_f64_oracle() {
        use crate::simd::wavetable::{
            WtModParams, WtWarpSpec, wavetable_fast_const_simd, wavetable_ramped_const_simd,
            wavetable_warped_mod_simd,
        };

        let make_sine = |n: usize| -> Vec<i16> {
            (0..n)
                .map(|i| {
                    let p = i as f64 / n as f64;
                    ((std::f64::consts::TAU * p).sin() * 24_000.0).round() as i16
                })
                .collect()
        };
        let make_cos2 = |n: usize| -> Vec<i16> {
            (0..n)
                .map(|i| {
                    let p = i as f64 / n as f64;
                    ((std::f64::consts::TAU * 2.0 * p).cos() * 20_000.0).round() as i16
                })
                .collect()
        };

        // Mismatched span sizes across adjacent cycles (e.g. 4096 vs 512).
        let s00 = make_sine(4096);
        let s01 = make_sine(4096);
        let s10 = make_cos2(512);
        let s11 = make_cos2(256);

        let morph = 0.4f32;
        let blend = 0.35f32;
        let start_p = 0.07f64;
        let step_p = 440.0 / 48_000.0;
        let scale = 1.0f32 / 32_767.0;
        let n = 128usize;

        let oracle: Vec<f64> = (0..n)
            .map(|i| {
                let raw = start_p + step_p * i as f64;
                let p = raw - raw.floor();
                let a = (std::f64::consts::TAU * p).sin() * 24_000.0;
                let b = (std::f64::consts::TAU * 2.0 * p).cos() * 20_000.0;
                (a + (b - a) * f64::from(morph)) * f64::from(scale)
            })
            .collect();

        for lofi in [false, true] {
            let mut out = vec![[0.0f32; 2]; n];
            let mut tail = [0.0f32; 4];
            let mut last = 0.0f32;
            wavetable_fast_const(
                &s00, &s01, &s10, &s11, morph, blend, lofi, start_p, step_p, scale, None,
                &mut tail, &mut last, &mut out,
            );
            let max_err = out
                .iter()
                .zip(&oracle)
                .map(|(g, &w)| (f64::from(g[0]) - w).abs())
                .fold(0.0f64, f64::max);
            assert!(
                max_err < 2e-3,
                "wavetable_fast_const(lofi={lofi}) mismatched-span error too high: {max_err}"
            );
        }

        let mut out_fast = vec![[0.0f32; 2]; n];
        let (mut tail, mut last) = ([0.0f32; 4], 0.0f32);
        wavetable_fast_const_simd(
            &s00,
            &s01,
            &s10,
            &s11,
            morph,
            blend,
            false,
            start_p,
            step_p,
            scale,
            None,
            &mut tail,
            &mut last,
            &mut out_fast,
        );
        let max_err_fast = out_fast
            .iter()
            .zip(&oracle)
            .map(|(g, &w)| (f64::from(g[0]) - w).abs())
            .fold(0.0f64, f64::max);
        assert!(
            max_err_fast < 2e-3,
            "wavetable_fast_const_simd mismatched-span error too high: {max_err_fast}"
        );

        let mut out_ramp = vec![[0.0f32; 2]; n];
        let (mut tail, mut last) = ([0.0f32; 4], 0.0f32);
        wavetable_ramped_const_simd(
            &s00,
            &s01,
            &s10,
            &s11,
            morph,
            0.0,
            blend,
            start_p,
            step_p,
            0.0,
            scale,
            0.0,
            None,
            &mut tail,
            &mut last,
            &mut out_ramp,
        );
        let max_err_ramp = out_ramp
            .iter()
            .zip(&oracle)
            .map(|(g, &w)| (f64::from(g[0]) - w).abs())
            .fold(0.0f64, f64::max);
        assert!(
            max_err_ramp < 2e-3,
            "wavetable_ramped_const_simd mismatched-span error too high: {max_err_ramp}"
        );

        let mut out_warp = vec![[0.0f32; 2]; n];
        let (mut mp, mut off, mut tail, mut last) = (0.0f64, 0.0f64, [0.0f32; 4], 0.0f32);
        wavetable_warped_mod_simd(
            &s00,
            &s01,
            &s10,
            &s11,
            morph,
            0.0,
            blend,
            start_p,
            step_p,
            0.0,
            scale,
            1.0,
            0.0,
            WtWarpSpec::OFF,
            WtWarpSpec::OFF,
            WtModParams::OFF,
            None,
            None,
            &mut mp,
            &mut off,
            &mut tail,
            &mut last,
            &mut out_warp,
        );
        let max_err_warp = out_warp
            .iter()
            .zip(&oracle)
            .map(|(g, &w)| (f64::from(g[0]) - w).abs())
            .fold(0.0f64, f64::max);
        assert!(
            max_err_warp < 2e-3,
            "wavetable_warped_mod_simd mismatched-span error too high: {max_err_warp}"
        );
    }
}
