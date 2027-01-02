//! Runtime-dispatched SIMD kernels for KONTRA's wavetable synthesizer and
//! stereo sample resamplers.
//!
//! Unified via `moose_simd::vectorize` (one lane-generic, zero-`unsafe` kernel
//! compiled per CPU tier — AVX-512, AVX2+FMA, SSE4.2, SSE2, and AArch64 NEON):
//! 1. Constant-step wavetable Hermite + morph + mip blend + 5-tap FIR
//!    (`wavetable_fast_const_simd`)
//! 2. Ramped-parameter wavetable Hermite renderer (`wavetable_ramped_const_simd`)
//!
//! Retained per-ISA x86_64 intrinsic kernels (auto-vectorization did not meet
//! the <=5% speed gate across AVX2 and AVX-512 at block sizes 64..512):
//! 3. Banked windowed-sinc stereo resamplers (`sinc_const_stereo_fast`,
//!    `sinc_ramped_bank_stereo_fast`)
//! 4. Stereo 4-point Hermite and Lagrange resamplers (`hermite_const_stereo_fast`,
//!    `hermite_ramped_stereo_fast`)
//! 5. Full warped + ModOsc + SSB quadrature wavetable renderer
//!    (`wavetable_warped_mod_simd`)

#[cfg(target_arch = "x86_64")]
use moose_simd::Tier;
use moose_simd::{Vectorize, vectorize};

use std::sync::atomic::{AtomicU8, Ordering};

use super::detect_tier;

/// Local cached AVX-512 (Zen 4 / Ice Lake+) feature probe.
///
/// Requires `avx512vbmi` alongside `f/vl/dq/bw/avx2/fma` to exclude Intel
/// Skylake-X's 512-bit downclocking quirk while enabling full ZMM execution on
/// AMD Zen 4/5 and modern Intel CPUs, without touching `simd.rs`.
#[cfg(target_arch = "x86_64")]
static AVX512_TIER: AtomicU8 = AtomicU8::new(0);

#[cfg(target_arch = "x86_64")]
#[inline(always)]
pub(crate) fn has_avx512() -> bool {
    let t = AVX512_TIER.load(Ordering::Relaxed);
    if t != 0 {
        return t == 2;
    }
    has_avx512_slow()
}

#[cfg(target_arch = "x86_64")]
#[cold]
fn has_avx512_slow() -> bool {
    let yes = is_x86_feature_detected!("avx512f")
        && is_x86_feature_detected!("avx512vl")
        && is_x86_feature_detected!("avx512dq")
        && is_x86_feature_detected!("avx512bw")
        && is_x86_feature_detected!("avx512vbmi")
        && is_x86_feature_detected!("avx2")
        && is_x86_feature_detected!("fma");
    AVX512_TIER.store(if yes { 2 } else { 1 }, Ordering::Relaxed);
    yes
}

// ---------------------------------------------------------------------------
// Shared lane math primitives (safe, zero-unsafe, auto-vectorizable)
// ---------------------------------------------------------------------------

/// `2^23`: adding an exact non-negative integer `n` in `[0, 2^22)` places `n`
/// in the low 23 bits of the IEEE-754 `f32` representation.
const MAGIC_U23: f32 = 8_388_608.0;

/// Sub-block size for the separated 5-tap FIR pass (fits in L1D, multiple of 16).
const FIR_SUB: usize = 64;

/// Multiply-add that contracts to hardware FMA on AVX-512, AVX2+FMA, and
/// AArch64 NEON, and stays fast mul+add (never `libm::fmaf`) on SSE2/SSE4.2.
#[inline(always)]
fn fmadd(a: f32, b: f32, c: f32) -> f32 {
    a.algebraic_mul(b).algebraic_add(c)
}

#[inline(always)]
fn fnmadd(a: f32, b: f32, c: f32) -> f32 {
    c.algebraic_sub(a.algebraic_mul(b))
}

#[inline(always)]
fn fmadd64(a: f64, b: f64, c: f64) -> f64 {
    a.algebraic_mul(b).algebraic_add(c)
}

/// Converts an already-floored non-negative `f32` integer in `[0, 2^22)` to `usize`
/// masked by `mask` (always safe even for hostile NaN/inf inputs).
#[inline(always)]
fn floored_f32_to_masked(fl: f32, mask: usize) -> usize {
    ((fl + MAGIC_U23).to_bits() as usize) & mask
}

/// Evaluates `N` lanes of 4-point cubic Hermite interpolation.
#[inline(always)]
fn hermite_lanes<const N: usize>(
    y0: [f32; N],
    y1: [f32; N],
    y2: [f32; N],
    y3: [f32; N],
    t: [f32; N],
) -> [f32; N] {
    let mut out = [0.0f32; N];
    for k in 0..N {
        let a = y0[k];
        let b = y1[k];
        let c = y2[k];
        let d = y3[k];
        let tk = t[k];
        let c1 = 0.5 * (c - a);
        let c2 = fnmadd(0.5, d, fmadd(2.0, c, fnmadd(2.5, b, a)));
        let c3 = fmadd(1.5, b - c, 0.5 * (d - a));
        out[k] = fmadd(fmadd(fmadd(c3, tk, c2), tk, c1), tk, b);
    }
    out
}

/// Branchlessly loads 4 consecutive `i16` Hermite taps `[i-1, i, i+1, i+2]` with
/// ring-seam bitmask wrap for `N` frames into 4 lane arrays.
/// Caller guarantees `s.len() == mask + 1` (power of two).
#[inline(always)]
fn load_wt_taps<const N: usize>(
    s: &[i16],
    mask: usize,
    idx: [usize; N],
) -> ([f32; N], [f32; N], [f32; N], [f32; N]) {
    let mut y0 = [0.0f32; N];
    let mut y1 = [0.0f32; N];
    let mut y2 = [0.0f32; N];
    let mut y3 = [0.0f32; N];
    // Re-slice to `mask + 1` so LLVM proves every `& mask` index is in bounds.
    let s = &s[..=mask];
    for k in 0..N {
        let i = idx[k] & mask;
        y0[k] = f32::from(s[i.wrapping_sub(1) & mask]);
        y1[k] = f32::from(s[i]);
        y2[k] = f32::from(s[i.wrapping_add(1) & mask]);
        y3[k] = f32::from(s[i.wrapping_add(2) & mask]);
    }
    (y0, y1, y2, y3)
}

#[inline(always)]
fn eval_wt_level<const N: usize, const HAS_MORPH: bool>(
    s0: &[i16],
    s1: &[i16],
    len_f: f32,
    mask: usize,
    vp: [f32; N],
    v_morph: [f32; N],
) -> [f32; N] {
    let mut idx = [0usize; N];
    let mut vf = [0.0f32; N];
    for k in 0..N {
        let at = vp[k] * len_f;
        let fl = at.floor();
        vf[k] = at - fl;
        idx[k] = floored_f32_to_masked(fl, mask);
    }
    let (mut y0, mut y1, mut y2, mut y3) = load_wt_taps(s0, mask, idx);
    if HAS_MORPH {
        let (b0, b1, b2, b3) = load_wt_taps(s1, mask, idx);
        for k in 0..N {
            let m = v_morph[k];
            y0[k] = fmadd(m, b0[k] - y0[k], y0[k]);
            y1[k] = fmadd(m, b1[k] - y1[k], y1[k]);
            y2[k] = fmadd(m, b2[k] - y2[k], y2[k]);
            y3[k] = fmadd(m, b3[k] - y3[k], y3[k]);
        }
    }
    hermite_lanes(y0, y1, y2, y3, vf)
}

/// Separated 5-tap symmetric FIR `[fc, fa, center, fa, fc]` over an L1-resident
/// sub-block buffer `pre[0..4 + len]` (`pre[0..4] = [tail[3], tail[2], tail[1], tail[0]]`),
/// writing stereo frames to `dst[..len]` and updating `tail`.
#[inline(always)]
fn finish_subblock_fir(
    pre: &mut [f32; FIR_SUB + 4],
    len: usize,
    fa: f32,
    fc: f32,
    center: f32,
    tail: &mut [f32; 4],
    dst: &mut [[f32; 2]],
) {
    pre[0] = tail[3];
    pre[1] = tail[2];
    pre[2] = tail[1];
    pre[3] = tail[0];
    let b4 = &pre[..len];
    let b3 = &pre[1..1 + len];
    let b2 = &pre[2..2 + len];
    let b1 = &pre[3..3 + len];
    let b0 = &pre[4..4 + len];
    for k in 0..len {
        let y = fmadd(fc, b0[k] + b4[k], fmadd(fa, b1[k] + b3[k], center * b2[k]));
        dst[k] = [y, y];
    }
    let end = 4 + len;
    *tail = [pre[end - 1], pre[end - 2], pre[end - 3], pre[end - 4]];
}

/// Shared `Vectorize` payload for both constant-step (`RAMPED = false`) and
/// linearly/quadratically ramped (`RAMPED = true`) wavetable synthesis.
struct WtBasicWork<'a, const N: usize, const RAMPED: bool> {
    s00: &'a [i16],
    s01: &'a [i16],
    s10: &'a [i16],
    s11: &'a [i16],
    morph0: f32,
    morph_step: f32,
    blend: f32,
    start_p: f64,
    step_p: f64,
    step_p_inc: f64,
    scale0: f32,
    scale_step: f32,
    fir: Option<(f32, f32)>,
    tail: &'a mut [f32; 4],
    last: &'a mut f32,
    out: &'a mut [[f32; 2]],
}

impl<const N: usize, const RAMPED: bool> Vectorize for WtBasicWork<'_, N, RAMPED> {
    type Output = ();
    #[inline(always)]
    fn run(self) {
        let has_morph = self.morph0 != 0.0 || (RAMPED && self.morph_step != 0.0);
        let (has_fir, fa, fc) = self.fir.map_or((false, 0.0, 0.0), |(a, c)| (true, a, c));
        macro_rules! go {
            ($hm:expr, $hb:expr, $hf:expr) => {
                wt_basic_loop::<N, RAMPED, $hm, $hb, $hf>(
                    self.s00,
                    self.s01,
                    self.s10,
                    self.s11,
                    self.morph0,
                    self.morph_step,
                    self.blend,
                    self.start_p,
                    self.step_p,
                    self.step_p_inc,
                    self.scale0,
                    self.scale_step,
                    fa,
                    fc,
                    self.tail,
                    self.last,
                    self.out,
                )
            };
        }
        match (has_morph, self.blend != 0.0, has_fir) {
            (true, true, true) => go!(true, true, true),
            (true, true, false) => go!(true, true, false),
            (true, false, true) => go!(true, false, true),
            (true, false, false) => go!(true, false, false),
            (false, true, true) => go!(false, true, true),
            (false, true, false) => go!(false, true, false),
            (false, false, true) => go!(false, false, true),
            (false, false, false) => go!(false, false, false),
        }
    }
}

#[inline(always)]
#[allow(clippy::too_many_arguments)]
fn dispatch_wt_basic<const RAMPED: bool>(
    s00: &[i16],
    s01: &[i16],
    s10: &[i16],
    s11: &[i16],
    morph0: f32,
    morph_step: f32,
    blend: f32,
    start_p: f64,
    step_p: f64,
    step_p_inc: f64,
    scale0: f32,
    scale_step: f32,
    fir: Option<(f32, f32)>,
    tail: &mut [f32; 4],
    last: &mut f32,
    out: &mut [[f32; 2]],
) {
    macro_rules! run {
        ($n:literal) => {
            vectorize(WtBasicWork::<$n, RAMPED> {
                s00,
                s01,
                s10,
                s11,
                morph0,
                morph_step,
                blend,
                start_p,
                step_p,
                step_p_inc,
                scale0,
                scale_step,
                fir,
                tail,
                last,
                out,
            })
        };
    }
    #[cfg(target_arch = "x86_64")]
    match moose_simd::tier() {
        Tier::Avx512 => run!(16),
        Tier::Avx2 => run!(8),
        Tier::Sse42 | Tier::Baseline => run!(4),
    }
    #[cfg(not(target_arch = "x86_64"))]
    run!(4);
}

/// Synthesizes `mono.len()` pre-FIR samples using `N`-wide SIMD chunks followed
/// by a scalar tail, returning the last written sample.
#[inline(always)]
#[allow(clippy::too_many_arguments)]
fn wt_basic_synth_mono<
    const N: usize,
    const RAMPED: bool,
    const HAS_MORPH: bool,
    const HAS_BLEND: bool,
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
    step_p_inc: f64,
    scale0: f32,
    scale_step: f32,
    mono: &mut [f32],
) -> f32 {
    let len0_f = s00.len() as f32;
    let mask0 = s00.len() - 1;
    let len1_f = s01.len() as f32;
    let mask1 = s01.len().saturating_sub(1);
    let half_ddp = step_p_inc * 0.5;
    let has_accel = RAMPED && step_p_inc != 0.0;

    let (chunks, rem) = mono.as_chunks_mut::<N>();
    let mut cur_last = 0.0f32;
    if !chunks.is_empty() {
        let mut v_morph = if RAMPED {
            std::array::from_fn::<f32, N, _>(|k| fmadd(morph_step, k as f32, morph0))
        } else {
            [morph0; N]
        };
        let mut v_scale = if RAMPED {
            std::array::from_fn::<f32, N, _>(|k| fmadd(scale_step, k as f32, scale0))
        } else {
            [scale0; N]
        };
        let mi = morph_step * N as f32;
        let si = scale_step * N as f32;
        let mut idx = std::array::from_fn::<f64, N, _>(|k| k as f64);
        for dst in chunks.iter_mut() {
            let mut vp = [0.0f32; N];
            for k in 0..N {
                let ik = idx[k];
                let mut r = fmadd64(step_p, ik, start_p);
                if has_accel {
                    r = fmadd64(half_ddp, ik * (ik - 1.0), r);
                }
                vp[k] = (r - r.floor()) as f32;
                idx[k] = ik + N as f64;
            }
            let mut u = eval_wt_level::<N, HAS_MORPH>(s00, s10, len0_f, mask0, vp, v_morph);
            if HAS_BLEND {
                let a1 = eval_wt_level::<N, HAS_MORPH>(s01, s11, len1_f, mask1, vp, v_morph);
                for k in 0..N {
                    u[k] = fmadd(blend, a1[k] - u[k], u[k]);
                }
            }
            for k in 0..N {
                dst[k] = u[k] * if RAMPED { v_scale[k] } else { scale0 };
                if RAMPED {
                    if HAS_MORPH {
                        v_morph[k] += mi;
                    }
                    v_scale[k] += si;
                }
            }
            cur_last = dst[N - 1];
        }
    }
    if !rem.is_empty() {
        let done = chunks.len() * N;
        let df = done as f64;
        let rem_start = if RAMPED {
            start_p + step_p * df + 0.5 * step_p_inc * df * (df - 1.0)
        } else {
            start_p + step_p * df
        };
        let rem_start = rem_start - rem_start.floor();
        let rem_step = if RAMPED {
            step_p + step_p_inc * df
        } else {
            step_p
        };
        let fd = done as f32;
        let m0 = if RAMPED {
            morph0 + morph_step * fd
        } else {
            morph0
        };
        let sc0 = if RAMPED {
            scale0 + scale_step * fd
        } else {
            scale0
        };
        for (i, slot) in rem.iter_mut().enumerate() {
            let fi = i as f32;
            let ik = i as f64;
            let mut r = fmadd64(rem_step, ik, rem_start);
            if has_accel {
                r = fmadd64(half_ddp, ik * (ik - 1.0), r);
            }
            let p = (r - r.floor()) as f32;
            let m = if RAMPED {
                fmadd(morph_step, fi, m0)
            } else {
                morph0
            };
            let mut u = eval_wt_level::<1, HAS_MORPH>(s00, s10, len0_f, mask0, [p], [m])[0];
            if HAS_BLEND {
                let a1 = eval_wt_level::<1, HAS_MORPH>(s01, s11, len1_f, mask1, [p], [m])[0];
                u = fmadd(blend, a1 - u, u);
            }
            let sc = if RAMPED {
                fmadd(scale_step, fi, sc0)
            } else {
                scale0
            };
            cur_last = u * sc;
            *slot = cur_last;
        }
    }
    cur_last
}

#[inline(always)]
#[allow(clippy::too_many_arguments)]
fn wt_basic_loop<
    const N: usize,
    const RAMPED: bool,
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
    step_p_inc: f64,
    scale0: f32,
    scale_step: f32,
    fa: f32,
    fc: f32,
    tail: &mut [f32; 4],
    last: &mut f32,
    out: &mut [[f32; 2]],
) {
    let center = 1.0 - 2.0 * (fa + fc);
    let mut pre = [0.0f32; FIR_SUB + 4];
    let mut offset = 0usize;
    for sub in out.chunks_mut(FIR_SUB) {
        let sub_len = sub.len();
        let df = offset as f64;
        let fd = offset as f32;
        let sub_start = if RAMPED {
            start_p + step_p * df + 0.5 * step_p_inc * df * (df - 1.0)
        } else {
            start_p + step_p * df
        };
        let sub_start = sub_start - sub_start.floor();
        let sub_step = if RAMPED {
            step_p + step_p_inc * df
        } else {
            step_p
        };
        *last = wt_basic_synth_mono::<N, RAMPED, HAS_MORPH, HAS_BLEND>(
            s00,
            s01,
            s10,
            s11,
            if RAMPED {
                morph0 + morph_step * fd
            } else {
                morph0
            },
            morph_step,
            blend,
            sub_start,
            sub_step,
            step_p_inc,
            if RAMPED {
                scale0 + scale_step * fd
            } else {
                scale0
            },
            scale_step,
            &mut pre[4..4 + sub_len],
        );
        if HAS_FIR {
            finish_subblock_fir(&mut pre, sub_len, fa, fc, center, tail, sub);
        } else {
            for (frame, &y) in sub.iter_mut().zip(&pre[4..4 + sub_len]) {
                *frame = [y, y];
            }
        }
        offset += sub_len;
    }
}

// ---------------------------------------------------------------------------
// 1. Constant-Step Wavetable Hermite + Morph + Blend + 5-Tap FIR
// ---------------------------------------------------------------------------

/// Constant-step wavetable renderer for standard playback (no ModOsc/warps/quad).
///
/// Processes `N` output frames per SIMD iteration (16 on AVX-512, 8 on AVX2,
/// 4 on SSE4.2/SSE2/AArch64 NEON), with fused morph + 4-point Hermite, optional
/// mip-level blend, separated 5-tap symmetric FIR for High/Best quality, and
/// stereo stores.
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
    if !lofi
        && !s00.is_empty()
        && s00.len().is_power_of_two()
        && s10.len() == s00.len()
        && (blend == 0.0
            || (!s01.is_empty() && s01.len().is_power_of_two() && s11.len() == s01.len()))
    {
        if out.len() < 4 {
            let (has_fir, fa, fc) = fir.map_or((false, 0.0, 0.0), |(a, c)| (true, a, c));
            let center = 1.0 - 2.0 * (fa + fc);
            let (len0_f, mask0) = (s00.len() as f32, s00.len() - 1);
            let (len1_f, mask1) = (s01.len() as f32, s01.len().saturating_sub(1));
            let (has_morph, has_blend) = (morph != 0.0, blend != 0.0);
            let [mut x1, mut x2, mut x3, mut x4] = *tail;
            let mut cur_last = *last;
            for (i, frame) in out.iter_mut().enumerate() {
                let raw = fmadd64(step_p, i as f64, start_p);
                let p = (raw - raw.floor()) as f32;
                let mut u = if has_morph {
                    eval_wt_level::<1, true>(s00, s10, len0_f, mask0, [p], [morph])[0]
                } else {
                    eval_wt_level::<1, false>(s00, s10, len0_f, mask0, [p], [morph])[0]
                };
                if has_blend {
                    let a1 = if has_morph {
                        eval_wt_level::<1, true>(s01, s11, len1_f, mask1, [p], [morph])[0]
                    } else {
                        eval_wt_level::<1, false>(s01, s11, len1_f, mask1, [p], [morph])[0]
                    };
                    u = fmadd(blend, a1 - u, u);
                }
                let s = u * total_scale;
                cur_last = s;
                let y = if has_fir {
                    let y = fmadd(fc, s + x4, fmadd(fa, x1 + x3, center * x2));
                    (x4, x3, x2, x1) = (x3, x2, x1, s);
                    y
                } else {
                    s
                };
                *frame = [y, y];
            }
            if has_fir {
                *tail = [x1, x2, x3, x4];
            }
            *last = cur_last;
            return;
        }
        dispatch_wt_basic::<false>(
            s00,
            s01,
            s10,
            s11,
            morph,
            0.0,
            blend,
            start_p,
            step_p,
            0.0,
            total_scale,
            0.0,
            fir,
            tail,
            last,
            out,
        );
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
    base: f64,
    lo: i64,
    start_frame: u64,
    first_step: f64,
) -> usize {
    let base_rel = (base + first_step * start_frame as f64) - lo as f64;
    #[cfg(target_arch = "x86_64")]
    if detect_tier() >= 2 && !raw.is_empty() && bank_phases >= 1 {
        let need_rows = (bank_phases + 1).saturating_mul(chunks_per_row);
        let p_first = base_rel;
        let p_last =
            (base + first_step * (start_frame + (raw.len() - 1) as u64) as f64) - lo as f64;
        let c_min = (p_first.min(p_last) + 0.5).floor() as isize;
        let c_max = (p_first.max(p_last) + 0.5).floor() as isize;
        if rows.len() >= need_rows
            && c_min >= half as isize
            && c_max >= half as isize
            && (c_max as usize - half).saturating_add(padded_frames) <= window.len()
        {
            // SAFETY: runtime CPU features verified (`has_avx512` or `detect_tier() >= 2`),
            // and both `window` and `rows` bounds are proved for every frame `0..raw.len()`.
            macro_rules! run_const {
                ($f:ident) => {
                    match chunks_per_row {
                        4 => $f::<4>(
                            window,
                            raw,
                            rows,
                            bank_phases,
                            4,
                            half,
                            base,
                            lo,
                            start_frame,
                            first_step,
                        ),
                        3 => $f::<3>(
                            window,
                            raw,
                            rows,
                            bank_phases,
                            3,
                            half,
                            base,
                            lo,
                            start_frame,
                            first_step,
                        ),
                        _ => $f::<0>(
                            window,
                            raw,
                            rows,
                            bank_phases,
                            chunks_per_row,
                            half,
                            base,
                            lo,
                            start_frame,
                            first_step,
                        ),
                    }
                };
            }
            unsafe {
                if has_avx512() {
                    run_const!(sinc_const_8x_avx512);
                } else {
                    run_const!(sinc_const_4x_avx2);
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
            // SAFETY: runtime CPU features verified (`has_avx512` or `detect_tier() >= 2`),
            // and `window`/`rows` bounds are proved for every frame `0..raw.len()`.
            macro_rules! run_ramped {
                ($f:ident) => {
                    match chunks_per_row {
                        4 => $f::<4>(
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
                        3 => $f::<3>(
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
                        _ => $f::<0>(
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
                };
            }
            unsafe {
                if has_avx512() {
                    run_ramped!(sinc_ramped_8x_avx512);
                } else {
                    run_ramped!(sinc_ramped_4x_avx2);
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
/// Computes the phase-blended unreduced 4-stereo-pair `__m256` accumulator for one sinc frame.
/// Blending at 256-bit before reduction cuts shuffle/add work in half and enables a 4x4 64-bit
/// transpose reduction across 4 frames with zero register spills.
#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2,fma")]
#[inline(always)]
unsafe fn sinc_frame_blended_avx2<const CHUNKS: usize>(
    win_ptr: *const f32,
    row_ptr: *const f32,
    row_chunks: usize,
    alpha: f32,
) -> std::arch::x86_64::__m256 {
    use std::arch::x86_64::{
        _mm256_add_ps, _mm256_fmadd_ps, _mm256_loadu_ps, _mm256_mul_ps, _mm256_set1_ps,
        _mm256_setzero_ps, _mm256_sub_ps,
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
            let mut a0_a = _mm256_setzero_ps();
            let mut a0_b = _mm256_setzero_ps();
            let mut a1_a = _mm256_setzero_ps();
            let mut a1_b = _mm256_setzero_ps();
            let mut c = 0usize;
            while c + 2 <= row_chunks {
                let off0 = c * 8;
                let off1 = off0 + 8;
                let vx0 = _mm256_loadu_ps(win_ptr.add(off0));
                let vx1 = _mm256_loadu_ps(win_ptr.add(off1));
                a0_a = _mm256_fmadd_ps(vx0, _mm256_loadu_ps(row_ptr.add(off0)), a0_a);
                a0_b = _mm256_fmadd_ps(vx1, _mm256_loadu_ps(row_ptr.add(off1)), a0_b);
                a1_a = _mm256_fmadd_ps(vx0, _mm256_loadu_ps(u1_ptr.add(off0)), a1_a);
                a1_b = _mm256_fmadd_ps(vx1, _mm256_loadu_ps(u1_ptr.add(off1)), a1_b);
                c += 2;
            }
            let mut a0 = _mm256_add_ps(a0_a, a0_b);
            let mut a1 = _mm256_add_ps(a1_a, a1_b);
            if c < row_chunks {
                let off = c * 8;
                let vx = _mm256_loadu_ps(win_ptr.add(off));
                a0 = _mm256_fmadd_ps(vx, _mm256_loadu_ps(row_ptr.add(off)), a0);
                a1 = _mm256_fmadd_ps(vx, _mm256_loadu_ps(u1_ptr.add(off)), a1);
            }
            (a0, a1)
        }
    };
    _mm256_fmadd_ps(_mm256_set1_ps(alpha), _mm256_sub_ps(acc1, acc0), acc0)
}

/// Horizontally reduces 4 stereo-pair `__m256` accumulators into `[L0,R0, L1,R1, L2,R2, L3,R3]`.
#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2,fma")]
#[inline(always)]
fn hsum_stereo4_avx2(
    r0: std::arch::x86_64::__m256,
    r1: std::arch::x86_64::__m256,
    r2: std::arch::x86_64::__m256,
    r3: std::arch::x86_64::__m256,
) -> std::arch::x86_64::__m256 {
    use std::arch::x86_64::{
        _mm256_add_ps, _mm256_castpd_ps, _mm256_castps_pd, _mm256_permute2f128_ps,
        _mm256_unpackhi_pd, _mm256_unpacklo_pd,
    };
    let s02 = _mm256_castps_pd(_mm256_add_ps(
        _mm256_permute2f128_ps::<0x20>(r0, r2),
        _mm256_permute2f128_ps::<0x31>(r0, r2),
    ));
    let s13 = _mm256_castps_pd(_mm256_add_ps(
        _mm256_permute2f128_ps::<0x20>(r1, r3),
        _mm256_permute2f128_ps::<0x31>(r1, r3),
    ));
    _mm256_add_ps(
        _mm256_castpd_ps(_mm256_unpacklo_pd(s02, s13)),
        _mm256_castpd_ps(_mm256_unpackhi_pd(s02, s13)),
    )
}

/// Horizontally reduces one stereo-pair `__m256` accumulator into `[L, R]`
/// in the exact `((p0+p2) + (p1+p3))` order used by `hsum_stereo4_avx2`.
#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2,fma")]
#[inline(always)]
fn hsum_stereo1_avx2(r: std::arch::x86_64::__m256) -> [f32; 2] {
    use std::arch::x86_64::{
        _mm_add_ps, _mm_movehl_ps, _mm256_castps256_ps128, _mm256_extractf128_ps,
    };
    let s = _mm_add_ps(_mm256_castps256_ps128(r), _mm256_extractf128_ps::<1>(r));
    let out = _mm_add_ps(s, _mm_movehl_ps(s, s));
    let arr: [f32; 4] = unsafe { std::mem::transmute(out) };
    [arr[0], arr[1]]
}

/// Evaluates 4 stereo sinc frames from precomputed `__m256d` positions and writes
/// a single 32-byte (`4 × [f32; 2]`) chunk.
#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2,fma")]
#[inline(always)]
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
        _mm_max_epi32, _mm_min_epi32, _mm_setzero_si128, _mm256_add_pd, _mm256_cvtepi32_pd,
        _mm256_cvtpd_ps, _mm256_cvttpd_epi32, _mm256_floor_pd, _mm256_max_pd, _mm256_min_pd,
        _mm256_mul_pd, _mm256_set1_pd, _mm256_setzero_pd, _mm256_storeu_ps, _mm256_sub_pd,
    };
    let v_half = _mm256_set1_pd(0.5);
    let v_c_pd = _mm256_floor_pd(_mm256_add_pd(v_pos, v_half));
    let v_c_i = _mm256_cvttpd_epi32(v_c_pd);
    let v_frac = _mm256_sub_pd(v_pos, v_c_pd);
    let v_t = _mm256_min_pd(
        _mm256_max_pd(
            _mm256_mul_pd(_mm256_add_pd(v_frac, v_half), v_phases),
            _mm256_setzero_pd(),
        ),
        v_phases,
    );
    let v_p_raw = _mm256_cvttpd_epi32(v_t);
    let v_p = _mm_min_epi32(_mm_max_epi32(v_p_raw, _mm_setzero_si128()), v_max_p);
    let v_a4 = _mm256_cvtpd_ps(_mm256_sub_pd(v_t, _mm256_cvtepi32_pd(v_p)));

    // SAFETY: `__m128i`/`__m128` and `[i32; 4]`/`[f32; 4]` have identical 16-byte layouts.
    let centers: [i32; 4] = unsafe { std::mem::transmute(v_c_i) };
    let phases: [i32; 4] = unsafe { std::mem::transmute(v_p) };
    let alphas: [f32; 4] = unsafe { std::mem::transmute(v_a4) };

    // SAFETY: Caller proved all 4 frames' window and row ranges are in bounds.
    let (r0, r1, r2, r3) = unsafe {
        (
            sinc_frame_blended_avx2::<CHUNKS>(
                win_base.add((centers[0] as usize - half) * 2),
                rows_base.add((phases[0] as usize) * row_floats),
                row_chunks,
                alphas[0],
            ),
            sinc_frame_blended_avx2::<CHUNKS>(
                win_base.add((centers[1] as usize - half) * 2),
                rows_base.add((phases[1] as usize) * row_floats),
                row_chunks,
                alphas[1],
            ),
            sinc_frame_blended_avx2::<CHUNKS>(
                win_base.add((centers[2] as usize - half) * 2),
                rows_base.add((phases[2] as usize) * row_floats),
                row_chunks,
                alphas[2],
            ),
            sinc_frame_blended_avx2::<CHUNKS>(
                win_base.add((centers[3] as usize - half) * 2),
                rows_base.add((phases[3] as usize) * row_floats),
                row_chunks,
                alphas[3],
            ),
        )
    };
    let res = hsum_stereo4_avx2(r0, r1, r2, r3);
    // SAFETY: `dst` is 8 contiguous `f32` values.
    unsafe { _mm256_storeu_ps(dst.as_mut_ptr(), res) };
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
    base: f64,
    lo: i64,
    start_frame: u64,
    first_step: f64,
) {
    use std::arch::x86_64::{
        _mm_set1_epi32, _mm256_add_pd, _mm256_mul_pd, _mm256_set1_pd, _mm256_setr_pd, _mm256_sub_pd,
    };
    let row_chunks = if CHUNKS > 0 { CHUNKS } else { chunks_per_row };
    let row_floats = row_chunks * 8;
    let win_base = window.as_flattened().as_ptr();
    let rows_base = rows.as_flattened().as_ptr();
    let v_phases = _mm256_set1_pd(bank_phases as f64);
    let v_max_p = _mm_set1_epi32((bank_phases - 1) as i32);
    let v_base = _mm256_set1_pd(base);
    let v_lo = _mm256_set1_pd(lo as f64);
    let v_step = _mm256_set1_pd(first_step);
    let k0 = start_frame as f64;
    let mut v_idx = _mm256_setr_pd(k0, k0 + 1.0, k0 + 2.0, k0 + 3.0);
    let v_four = _mm256_set1_pd(4.0);

    let (dst_chunks, dst_rem) = raw.as_flattened_mut().as_chunks_mut::<8>();
    for dst in dst_chunks.iter_mut() {
        let v_pos = _mm256_sub_pd(_mm256_add_pd(v_base, _mm256_mul_pd(v_step, v_idx)), v_lo);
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
        let pos = (base + first_step * (start_frame + (done + j) as u64) as f64) - lo as f64;
        let center_i = (pos + 0.5).floor() as i32;
        let frac = pos - f64::from(center_i);
        let t = ((frac + 0.5) * phases_f).clamp(0.0, phases_f);
        let p_i = (t as i32).min(max_p);
        let a32 = (t - f64::from(p_i)) as f32;
        let from = (center_i as usize - half) * 2;
        let row = (p_i as usize) * row_floats;
        // SAFETY: Caller proved bounds for every frame in `raw`.
        let r = unsafe {
            sinc_frame_blended_avx2::<CHUNKS>(
                win_base.add(from),
                rows_base.add(row),
                row_chunks,
                a32,
            )
        };
        *frame = hsum_stereo1_avx2(r);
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
        _mm_set1_epi32, _mm256_add_pd, _mm256_fmadd_pd, _mm256_max_pd, _mm256_min_pd,
        _mm256_mul_pd, _mm256_set1_pd, _mm256_setr_pd, _mm256_sub_pd,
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
        let r = unsafe {
            sinc_frame_blended_avx2::<CHUNKS>(
                win_base.add(from),
                rows_base.add(row),
                row_chunks,
                a32,
            )
        };
        *frame = hsum_stereo1_avx2(r);
    }
}

/// Horizontally reduces 4 stereo-pair `__m256` accumulators into `[L0,R0, L1,R1, L2,R2, L3,R3]`
/// under matching AVX-512 target features (zero `vzeroupper` / ABI transitions).
#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx512f,avx512vl,avx512dq,avx512bw,avx512vbmi,avx2,fma")]
#[inline(always)]
fn hsum_stereo4_avx512(
    r0: std::arch::x86_64::__m256,
    r1: std::arch::x86_64::__m256,
    r2: std::arch::x86_64::__m256,
    r3: std::arch::x86_64::__m256,
) -> std::arch::x86_64::__m256 {
    use std::arch::x86_64::{
        _mm256_add_ps, _mm256_castpd_ps, _mm256_castps_pd, _mm256_permute2f128_ps,
        _mm256_unpackhi_pd, _mm256_unpacklo_pd,
    };
    let s02 = _mm256_castps_pd(_mm256_add_ps(
        _mm256_permute2f128_ps::<0x20>(r0, r2),
        _mm256_permute2f128_ps::<0x31>(r0, r2),
    ));
    let s13 = _mm256_castps_pd(_mm256_add_ps(
        _mm256_permute2f128_ps::<0x20>(r1, r3),
        _mm256_permute2f128_ps::<0x31>(r1, r3),
    ));
    _mm256_add_ps(
        _mm256_castpd_ps(_mm256_unpacklo_pd(s02, s13)),
        _mm256_castpd_ps(_mm256_unpackhi_pd(s02, s13)),
    )
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx512f,avx512vl,avx512dq,avx512bw,avx512vbmi,avx2,fma")]
#[inline(always)]
fn hsum_stereo1_avx512(r: std::arch::x86_64::__m256) -> [f32; 2] {
    use std::arch::x86_64::{
        _mm_add_ps, _mm_movehl_ps, _mm256_castps256_ps128, _mm256_extractf128_ps,
    };
    let s = _mm_add_ps(_mm256_castps256_ps128(r), _mm256_extractf128_ps::<1>(r));
    let out = _mm_add_ps(s, _mm_movehl_ps(s, s));
    let arr: [f32; 4] = unsafe { std::mem::transmute(out) };
    [arr[0], arr[1]]
}

/// Computes the phase-blended unreduced 4-stereo-pair `__m256` accumulator for one sinc frame
/// using AVX-512 16-float (8 stereo frames per FMA) accumulation, blending at 512-bit before
/// folding `512 -> 256` once.
#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx512f,avx512vl,avx512dq,avx512bw,avx512vbmi,avx2,fma")]
#[inline(always)]
unsafe fn sinc_frame_blended_avx512<const CHUNKS: usize>(
    win_ptr: *const f32,
    row_ptr: *const f32,
    row_chunks: usize,
    alpha: f32,
) -> std::arch::x86_64::__m256 {
    use std::arch::x86_64::*;
    let va512 = _mm512_set1_ps(alpha);
    // SAFETY: Caller proved `win_ptr[0..row_chunks*8]` and `row_ptr[0..2*row_chunks*8]` are in bounds.
    unsafe {
        if CHUNKS == 4 {
            let u1_ptr = row_ptr.add(32);
            let x0 = _mm512_loadu_ps(win_ptr);
            let x1 = _mm512_loadu_ps(win_ptr.add(16));
            let a0 = _mm512_fmadd_ps(
                x1,
                _mm512_loadu_ps(row_ptr.add(16)),
                _mm512_mul_ps(x0, _mm512_loadu_ps(row_ptr)),
            );
            let a1 = _mm512_fmadd_ps(
                x1,
                _mm512_loadu_ps(u1_ptr.add(16)),
                _mm512_mul_ps(x0, _mm512_loadu_ps(u1_ptr)),
            );
            let b = _mm512_fmadd_ps(va512, _mm512_sub_ps(a1, a0), a0);
            _mm256_add_ps(_mm512_castps512_ps256(b), _mm512_extractf32x8_ps::<1>(b))
        } else if CHUNKS == 3 {
            let u1_ptr = row_ptr.add(24);
            let x0 = _mm512_loadu_ps(win_ptr);
            let x1 = _mm256_loadu_ps(win_ptr.add(16));
            let a0_512 = _mm512_mul_ps(x0, _mm512_loadu_ps(row_ptr));
            let a1_512 = _mm512_mul_ps(x0, _mm512_loadu_ps(u1_ptr));
            let a0 = _mm256_fmadd_ps(
                x1,
                _mm256_loadu_ps(row_ptr.add(16)),
                _mm256_add_ps(
                    _mm512_castps512_ps256(a0_512),
                    _mm512_extractf32x8_ps::<1>(a0_512),
                ),
            );
            let a1 = _mm256_fmadd_ps(
                x1,
                _mm256_loadu_ps(u1_ptr.add(16)),
                _mm256_add_ps(
                    _mm512_castps512_ps256(a1_512),
                    _mm512_extractf32x8_ps::<1>(a1_512),
                ),
            );
            _mm256_fmadd_ps(_mm512_castps512_ps256(va512), _mm256_sub_ps(a1, a0), a0)
        } else {
            let u1_ptr = row_ptr.add(row_chunks * 8);
            let mut a0_a = _mm512_setzero_ps();
            let mut a0_b = _mm512_setzero_ps();
            let mut a1_a = _mm512_setzero_ps();
            let mut a1_b = _mm512_setzero_ps();
            let mut c = 0usize;
            while c + 4 <= row_chunks {
                let off0 = c * 8;
                let off1 = off0 + 16;
                let vx0 = _mm512_loadu_ps(win_ptr.add(off0));
                let vx1 = _mm512_loadu_ps(win_ptr.add(off1));
                a0_a = _mm512_fmadd_ps(vx0, _mm512_loadu_ps(row_ptr.add(off0)), a0_a);
                a0_b = _mm512_fmadd_ps(vx1, _mm512_loadu_ps(row_ptr.add(off1)), a0_b);
                a1_a = _mm512_fmadd_ps(vx0, _mm512_loadu_ps(u1_ptr.add(off0)), a1_a);
                a1_b = _mm512_fmadd_ps(vx1, _mm512_loadu_ps(u1_ptr.add(off1)), a1_b);
                c += 4;
            }
            let mut a0_512 = _mm512_add_ps(a0_a, a0_b);
            let mut a1_512 = _mm512_add_ps(a1_a, a1_b);
            if c + 2 <= row_chunks {
                let off = c * 8;
                let vx = _mm512_loadu_ps(win_ptr.add(off));
                a0_512 = _mm512_fmadd_ps(vx, _mm512_loadu_ps(row_ptr.add(off)), a0_512);
                a1_512 = _mm512_fmadd_ps(vx, _mm512_loadu_ps(u1_ptr.add(off)), a1_512);
                c += 2;
            }
            let b_512 = _mm512_fmadd_ps(va512, _mm512_sub_ps(a1_512, a0_512), a0_512);
            let mut b = _mm256_add_ps(
                _mm512_castps512_ps256(b_512),
                _mm512_extractf32x8_ps::<1>(b_512),
            );
            if c < row_chunks {
                let off = c * 8;
                let vx = _mm256_loadu_ps(win_ptr.add(off));
                let r0 = _mm256_mul_ps(vx, _mm256_loadu_ps(row_ptr.add(off)));
                let r1 = _mm256_mul_ps(vx, _mm256_loadu_ps(u1_ptr.add(off)));
                b = _mm256_add_ps(
                    b,
                    _mm256_fmadd_ps(_mm512_castps512_ps256(va512), _mm256_sub_ps(r1, r0), r0),
                );
            }
            b
        }
    }
}

/// Evaluates 8 stereo sinc frames from precomputed `__m512d` positions and writes
/// a single 64-byte (`8 × [f32; 2]`) chunk in two 4-frame groups (zero register spills).
#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx512f,avx512vl,avx512dq,avx512bw,avx512vbmi,avx2,fma")]
#[inline(always)]
unsafe fn sinc_eval8_from_pos_avx512<const CHUNKS: usize>(
    win_base: *const f32,
    rows_base: *const f32,
    shape: (usize, usize, usize),
    v_pos: std::arch::x86_64::__m512d,
    v_phases: std::arch::x86_64::__m512d,
    v_max_p: std::arch::x86_64::__m256i,
    dst: &mut [f32; 16],
) {
    use std::arch::x86_64::*;
    let (row_floats, row_chunks, half) = shape;
    let v_half = _mm512_set1_pd(0.5);
    let v_c_pd = _mm512_roundscale_pd::<0x09>(_mm512_add_pd(v_pos, v_half));
    let v_c_i = _mm512_cvttpd_epi32(v_c_pd);
    let v_frac = _mm512_sub_pd(v_pos, v_c_pd);
    let v_t = _mm512_min_pd(
        _mm512_max_pd(
            _mm512_mul_pd(_mm512_add_pd(v_frac, v_half), v_phases),
            _mm512_setzero_pd(),
        ),
        v_phases,
    );
    let v_p_raw = _mm512_cvttpd_epi32(v_t);
    let v_p = _mm256_min_epi32(_mm256_max_epi32(v_p_raw, _mm256_setzero_si256()), v_max_p);
    let v_a8 = _mm512_cvtpd_ps(_mm512_sub_pd(v_t, _mm512_cvtepi32_pd(v_p)));

    // SAFETY: `__m256i`/`__m256` and `[i32; 8]`/`[f32; 8]` have identical 32-byte layouts.
    let centers: [i32; 8] = unsafe { std::mem::transmute(v_c_i) };
    let phases: [i32; 8] = unsafe { std::mem::transmute(v_p) };
    let alphas: [f32; 8] = unsafe { std::mem::transmute(v_a8) };

    // SAFETY: Caller proved all 8 frames' window and row ranges are in bounds, and `dst` is 16 floats.
    unsafe {
        let r0 = sinc_frame_blended_avx512::<CHUNKS>(
            win_base.add((centers[0] as usize - half) * 2),
            rows_base.add((phases[0] as usize) * row_floats),
            row_chunks,
            alphas[0],
        );
        let r1 = sinc_frame_blended_avx512::<CHUNKS>(
            win_base.add((centers[1] as usize - half) * 2),
            rows_base.add((phases[1] as usize) * row_floats),
            row_chunks,
            alphas[1],
        );
        let r2 = sinc_frame_blended_avx512::<CHUNKS>(
            win_base.add((centers[2] as usize - half) * 2),
            rows_base.add((phases[2] as usize) * row_floats),
            row_chunks,
            alphas[2],
        );
        let r3 = sinc_frame_blended_avx512::<CHUNKS>(
            win_base.add((centers[3] as usize - half) * 2),
            rows_base.add((phases[3] as usize) * row_floats),
            row_chunks,
            alphas[3],
        );
        _mm256_storeu_ps(dst.as_mut_ptr(), hsum_stereo4_avx512(r0, r1, r2, r3));

        let r4 = sinc_frame_blended_avx512::<CHUNKS>(
            win_base.add((centers[4] as usize - half) * 2),
            rows_base.add((phases[4] as usize) * row_floats),
            row_chunks,
            alphas[4],
        );
        let r5 = sinc_frame_blended_avx512::<CHUNKS>(
            win_base.add((centers[5] as usize - half) * 2),
            rows_base.add((phases[5] as usize) * row_floats),
            row_chunks,
            alphas[5],
        );
        let r6 = sinc_frame_blended_avx512::<CHUNKS>(
            win_base.add((centers[6] as usize - half) * 2),
            rows_base.add((phases[6] as usize) * row_floats),
            row_chunks,
            alphas[6],
        );
        let r7 = sinc_frame_blended_avx512::<CHUNKS>(
            win_base.add((centers[7] as usize - half) * 2),
            rows_base.add((phases[7] as usize) * row_floats),
            row_chunks,
            alphas[7],
        );
        _mm256_storeu_ps(dst.as_mut_ptr().add(8), hsum_stereo4_avx512(r4, r5, r6, r7));
    }
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx512f,avx512vl,avx512dq,avx512bw,avx512vbmi,avx2,fma")]
#[allow(clippy::too_many_arguments)]
unsafe fn sinc_const_8x_avx512<const CHUNKS: usize>(
    window: &[[f32; 2]],
    raw: &mut [[f32; 2]],
    rows: &[[f32; 8]],
    bank_phases: usize,
    row_chunks: usize,
    half: usize,
    base: f64,
    lo: i64,
    start_frame: u64,
    first_step: f64,
) {
    use std::arch::x86_64::*;
    let win_base = window.as_ptr().cast::<f32>();
    let rows_base = rows.as_ptr().cast::<f32>();
    let row_floats = row_chunks * 8;
    let v_base = _mm512_set1_pd(base);
    let v_lo = _mm512_set1_pd(lo as f64);
    let v_step = _mm512_set1_pd(first_step);
    let v_eight = _mm512_set1_pd(8.0);
    let v_phases = _mm512_set1_pd(bank_phases as f64);
    let v_max_p = _mm256_set1_epi32((bank_phases - 1) as i32);
    let k0 = start_frame as f64;
    let mut v_idx = _mm512_setr_pd(
        k0,
        k0 + 1.0,
        k0 + 2.0,
        k0 + 3.0,
        k0 + 4.0,
        k0 + 5.0,
        k0 + 6.0,
        k0 + 7.0,
    );

    let (dst_chunks, dst_rem) = raw.as_flattened_mut().as_chunks_mut::<16>();
    for dst in dst_chunks.iter_mut() {
        let v_pos = _mm512_sub_pd(_mm512_add_pd(v_base, _mm512_mul_pd(v_step, v_idx)), v_lo);
        v_idx = _mm512_add_pd(v_idx, v_eight);
        // SAFETY: Caller proved bounds for every frame in `raw`.
        unsafe {
            sinc_eval8_from_pos_avx512::<CHUNKS>(
                win_base,
                rows_base,
                (row_floats, row_chunks, half),
                v_pos,
                v_phases,
                v_max_p,
                dst,
            );
        }
    }

    let phases_f = bank_phases as f64;
    let max_p = (bank_phases - 1) as i32;
    let done = dst_chunks.len() * 8;
    let (rem_frames, _) = dst_rem.as_chunks_mut::<2>();
    for (j, frame) in rem_frames.iter_mut().enumerate() {
        let pos = (base + first_step * (start_frame + (done + j) as u64) as f64) - lo as f64;
        let center_i = (pos + 0.5).floor() as i32;
        let frac = pos - f64::from(center_i);
        let t = ((frac + 0.5) * phases_f).clamp(0.0, phases_f);
        let p_i = (t as i32).min(max_p);
        let a32 = (t - f64::from(p_i)) as f32;
        let from = (center_i as usize - half) * 2;
        let row = (p_i as usize) * row_floats;
        // SAFETY: Caller proved bounds for every frame in `raw`.
        let r = unsafe {
            sinc_frame_blended_avx512::<CHUNKS>(
                win_base.add(from),
                rows_base.add(row),
                row_chunks,
                a32,
            )
        };
        *frame = hsum_stereo1_avx512(r);
    }
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx512f,avx512vl,avx512dq,avx512bw,avx512vbmi,avx2,fma")]
#[allow(clippy::too_many_arguments)]
unsafe fn sinc_ramped_8x_avx512<const CHUNKS: usize>(
    window: &[[f32; 2]],
    raw: &mut [[f32; 2]],
    rows: &[[f32; 8]],
    bank_phases: usize,
    row_chunks: usize,
    half: usize,
    base_minus_lo: f64,
    first_step: f64,
    per_frame: f64,
    ramp_frames: u64,
    start_k: u64,
) {
    use std::arch::x86_64::*;
    let win_base = window.as_ptr().cast::<f32>();
    let rows_base = rows.as_ptr().cast::<f32>();
    let row_floats = row_chunks * 8;
    let v_base = _mm512_set1_pd(base_minus_lo);
    let v_step = _mm512_set1_pd(first_step);
    let v_pf = _mm512_set1_pd(per_frame);
    let v_rf = _mm512_set1_pd(ramp_frames as f64);
    let v_zero = _mm512_setzero_pd();
    let v_half = _mm512_set1_pd(0.5);
    let v_one = _mm512_set1_pd(1.0);
    let v_eight = _mm512_set1_pd(8.0);
    let v_phases = _mm512_set1_pd(bank_phases as f64);
    let v_max_p = _mm256_set1_epi32((bank_phases - 1) as i32);
    let k0 = start_k as f64;
    let mut v_k = _mm512_setr_pd(
        k0,
        k0 + 1.0,
        k0 + 2.0,
        k0 + 3.0,
        k0 + 4.0,
        k0 + 5.0,
        k0 + 6.0,
        k0 + 7.0,
    );

    let (dst_chunks, dst_rem) = raw.as_flattened_mut().as_chunks_mut::<16>();
    for dst in dst_chunks.iter_mut() {
        let v_r = _mm512_min_pd(v_k, v_rf);
        let v_held = _mm512_max_pd(_mm512_sub_pd(v_k, v_rf), v_zero);
        let v_quad = _mm512_fmadd_pd(
            v_held,
            v_rf,
            _mm512_mul_pd(_mm512_mul_pd(v_r, _mm512_sub_pd(v_r, v_one)), v_half),
        );
        let v_pos = _mm512_fmadd_pd(v_pf, v_quad, _mm512_fmadd_pd(v_step, v_k, v_base));
        v_k = _mm512_add_pd(v_k, v_eight);
        // SAFETY: Caller proved bounds for every frame in `raw`.
        unsafe {
            sinc_eval8_from_pos_avx512::<CHUNKS>(
                win_base,
                rows_base,
                (row_floats, row_chunks, half),
                v_pos,
                v_phases,
                v_max_p,
                dst,
            );
        }
    }

    let phases_f = bank_phases as f64;
    let max_p = (bank_phases - 1) as i32;
    let rf_f = ramp_frames as f64;
    let done = dst_chunks.len() * 8;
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
        let r = unsafe {
            sinc_frame_blended_avx512::<CHUNKS>(
                win_base.add(from),
                rows_base.add(row),
                row_chunks,
                a32,
            )
        };
        *frame = hsum_stereo1_avx512(r);
    }
}

// ---------------------------------------------------------------------------
// 2b. Constant & Ramped Stereo 4-Point Cubic (AVX-512 8-wide + AVX2 4-wide)
// ---------------------------------------------------------------------------

#[inline(always)]
fn lagrange_stereo(a: [f32; 2], b: [f32; 2], c: [f32; 2], d: [f32; 2], t: f32) -> [f32; 2] {
    // Newton form on nodes 0, 1, -1, 2. The correction to linear vanishes
    // at both integer endpoints, including on upward transpositions.
    std::array::from_fn(|i| {
        let delta = c[i] - b[i];
        let second = a[i] - b[i] + delta;
        let third = fnmadd(3.0, delta, d[i] - a[i]);
        let q = fmadd((t + 1.0) * (1.0 / 6.0), third, second * 0.5);
        fmadd(t * (t - 1.0), q, fmadd(t, delta, b[i]))
    })
}

/// Four-point Lagrange at any pitch, sharing the Hermite tap loads, ramp
/// and scalar tail. Select the polynomial once per span.
#[inline]
pub fn lagrange_stereo_fast(
    window: &[[f32; 2]],
    raw: &mut [[f32; 2]],
    base: f64,
    lo: i64,
    start_frame: u64,
    first_step: f64,
    (per_frame, ramp_frames): (f64, u64),
) -> usize {
    CubicSpan {
        base,
        lo: lo as f64,
        start: start_frame,
        step: first_step,
        per_frame,
        ramp_frames,
    }
    .render::<true, true>(window, raw)
}

#[inline]
fn cubic_stereo_scalar<const LAGRANGE: bool>(
    y0: [f32; 2],
    y1: [f32; 2],
    y2: [f32; 2],
    y3: [f32; 2],
    t: f32,
) -> [f32; 2] {
    if LAGRANGE {
        return lagrange_stereo(y0, y1, y2, y3, t);
    }
    let eval = |a: f32, b: f32, c: f32, d: f32| {
        let c1 = 0.5 * (c - a);
        let c2 = a - 2.5 * b + 2.0 * c - 0.5 * d;
        let c3 = 0.5 * (d - a) + 1.5 * (b - c);
        ((c3 * t + c2) * t + c1) * t + b
    };
    [
        eval(y0[0], y1[0], y2[0], y3[0]),
        eval(y0[1], y1[1], y2[1], y3[1]),
    ]
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2,fma")]
#[inline]
unsafe fn cubic_stereo_fma<const LAGRANGE: bool>(
    y0: [f32; 2],
    y1: [f32; 2],
    y2: [f32; 2],
    y3: [f32; 2],
    t: f32,
) -> [f32; 2] {
    if LAGRANGE {
        return lagrange_stereo(y0, y1, y2, y3, t);
    }
    let eval = |a: f32, b: f32, c: f32, d: f32| {
        let c1 = 0.5 * (c - a);
        let c2 = (-0.5f32).mul_add(d, 2.0f32.mul_add(c, (-2.5f32).mul_add(b, a)));
        let c3 = 1.5f32.mul_add(b - c, 0.5 * (d - a));
        c3.mul_add(t, c2).mul_add(t, c1).mul_add(t, b)
    };
    [
        eval(y0[0], y1[0], y2[0], y3[0]),
        eval(y0[1], y1[1], y2[1], y3[1]),
    ]
}

/// Constant-step stereo 4-point Hermite resampler (AVX-512 8 stereo frames/iter,
/// AVX2 4 stereo frames/iter, scalar fallback). Handles arbitrary output length
/// without requiring a multiple-of-4 padded tail copy.
#[inline]
pub fn hermite_const_stereo_fast(
    window: &[[f32; 2]],
    raw: &mut [[f32; 2]],
    base: f64,
    lo: i64,
    start_frame: u64,
    first_step: f64,
) -> usize {
    CubicSpan {
        base,
        lo: lo as f64,
        start: start_frame,
        step: first_step,
        per_frame: 0.,
        ramp_frames: 0,
    }
    .render::<false, true>(window, raw)
}

/// Ramped-step stereo 4-point Hermite resampler for pitch-modulated voices with
/// `step <= 1.0` (AVX-512 8 stereo frames/iter, AVX2 4 stereo frames/iter, scalar fallback).
#[inline]
#[allow(clippy::too_many_arguments)]
pub fn hermite_ramped_stereo_fast(
    window: &[[f32; 2]],
    raw: &mut [[f32; 2]],
    base_minus_lo: f64,
    first_step: f64,
    per_frame: f64,
    ramp_frames: u64,
    start_k: u64,
) -> usize {
    CubicSpan {
        base: base_minus_lo,
        lo: 0.,
        start: start_k,
        step: first_step,
        per_frame,
        ramp_frames,
    }
    .render::<false, true>(window, raw)
}

#[derive(Clone, Copy)]
struct CubicSpan {
    base: f64,
    lo: f64,
    start: u64,
    step: f64,
    per_frame: f64,
    ramp_frames: u64,
}

impl CubicSpan {
    #[inline]
    fn render<const LAGRANGE: bool, const WIDE: bool>(
        self,
        window: &[[f32; 2]],
        raw: &mut [[f32; 2]],
    ) -> usize {
        if self.per_frame == 0.0 {
            self.fill::<LAGRANGE, WIDE, false>(window, raw)
        } else {
            self.fill::<LAGRANGE, WIDE, true>(window, raw)
        }
    }

    #[inline]
    fn fill<const LAGRANGE: bool, const WIDE: bool, const RAMP: bool>(
        self,
        window: &[[f32; 2]],
        raw: &mut [[f32; 2]],
    ) -> usize {
        if raw.is_empty() || self.start.checked_add((raw.len() - 1) as u64).is_none() {
            return 0;
        }
        let mut filled = 0;
        #[cfg(target_arch = "x86_64")]
        let simd = detect_tier() >= 2 && window.len() <= i32::MAX as usize;
        #[cfg(target_arch = "x86_64")]
        if simd {
            // SAFETY: CPU features checked. Every vector validates its tap
            // positions and returns the completed prefix for scalar cleanup.
            filled = unsafe {
                if WIDE && has_avx512() {
                    cubic_stereo_avx512::<LAGRANGE, RAMP>(window, raw, self)
                } else {
                    cubic_stereo_avx2::<LAGRANGE, RAMP>(window, raw, self)
                }
            };
        }
        for frame in &mut raw[filled..] {
            let k = self.start + filled as u64;
            let x = if RAMP {
                let r = k.min(self.ramp_frames) as f64;
                let held = k.saturating_sub(self.ramp_frames) as f64;
                (self.base - self.lo)
                    + self.step * k as f64
                    + self.per_frame * (r * (r - 1.) * 0.5 + held * self.ramp_frames as f64)
            } else {
                (self.base + self.step * k as f64) - self.lo
            };
            if !x.is_finite() || x < 1.0 {
                break;
            }
            let b = x.floor() as usize;
            let Some([a, b0, c, d]) = window.get(b - 1..b.saturating_add(3)) else {
                break;
            };
            let t = (x - b as f64) as f32;
            #[cfg(target_arch = "x86_64")]
            if !RAMP && simd {
                // SAFETY: simd includes AVX2 and FMA.
                *frame = unsafe { cubic_stereo_fma::<LAGRANGE>(*a, *b0, *c, *d, t) };
                filled += 1;
                continue;
            }
            *frame = cubic_stereo_scalar::<LAGRANGE>(*a, *b0, *c, *d, t);
            filled += 1;
        }
        filled
    }
}

/// Loads 4 stereo 4-tap windows (`window[b-1..b+3]`) and 4×4-transposes the 64-bit
/// stereo pairs into `(vy0, vy1, vy2, vy3)`, each holding `[L0,R0, L1,R1, L2,R2, L3,R3]`.
#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2,fma")]
#[inline(always)]
unsafe fn load_hermite_stereo4_avx2(
    win_base: *const f32,
    b: [i32; 4],
) -> (
    std::arch::x86_64::__m256,
    std::arch::x86_64::__m256,
    std::arch::x86_64::__m256,
    std::arch::x86_64::__m256,
) {
    use std::arch::x86_64::*;
    // SAFETY: Caller proved `b[k] >= 1` and `b[k] + 3 <= window.len()`.
    let (d0, d1, d2, d3) = unsafe {
        (
            _mm256_castps_pd(_mm256_loadu_ps(win_base.add((b[0] as usize - 1) * 2))),
            _mm256_castps_pd(_mm256_loadu_ps(win_base.add((b[1] as usize - 1) * 2))),
            _mm256_castps_pd(_mm256_loadu_ps(win_base.add((b[2] as usize - 1) * 2))),
            _mm256_castps_pd(_mm256_loadu_ps(win_base.add((b[3] as usize - 1) * 2))),
        )
    };
    let t0 = _mm256_unpacklo_pd(d0, d1);
    let t1 = _mm256_unpackhi_pd(d0, d1);
    let t2 = _mm256_unpacklo_pd(d2, d3);
    let t3 = _mm256_unpackhi_pd(d2, d3);
    (
        _mm256_castpd_ps(_mm256_permute2f128_pd::<0x20>(t0, t2)),
        _mm256_castpd_ps(_mm256_permute2f128_pd::<0x20>(t1, t3)),
        _mm256_castpd_ps(_mm256_permute2f128_pd::<0x31>(t0, t2)),
        _mm256_castpd_ps(_mm256_permute2f128_pd::<0x31>(t1, t3)),
    )
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx512f,avx512vl,avx512dq,avx512bw,avx512vbmi,avx2,fma")]
#[inline(always)]
unsafe fn load_hermite_stereo4_avx512(
    win_base: *const f32,
    b: [i32; 4],
) -> (
    std::arch::x86_64::__m256,
    std::arch::x86_64::__m256,
    std::arch::x86_64::__m256,
    std::arch::x86_64::__m256,
) {
    use std::arch::x86_64::*;
    // SAFETY: Caller proved `b[k] >= 1` and `b[k] + 3 <= window.len()`.
    let (d0, d1, d2, d3) = unsafe {
        (
            _mm256_castps_pd(_mm256_loadu_ps(win_base.add((b[0] as usize - 1) * 2))),
            _mm256_castps_pd(_mm256_loadu_ps(win_base.add((b[1] as usize - 1) * 2))),
            _mm256_castps_pd(_mm256_loadu_ps(win_base.add((b[2] as usize - 1) * 2))),
            _mm256_castps_pd(_mm256_loadu_ps(win_base.add((b[3] as usize - 1) * 2))),
        )
    };
    let t0 = _mm256_unpacklo_pd(d0, d1);
    let t1 = _mm256_unpackhi_pd(d0, d1);
    let t2 = _mm256_unpacklo_pd(d2, d3);
    let t3 = _mm256_unpackhi_pd(d2, d3);
    (
        _mm256_castpd_ps(_mm256_permute2f128_pd::<0x20>(t0, t2)),
        _mm256_castpd_ps(_mm256_permute2f128_pd::<0x20>(t1, t3)),
        _mm256_castpd_ps(_mm256_permute2f128_pd::<0x31>(t0, t2)),
        _mm256_castpd_ps(_mm256_permute2f128_pd::<0x31>(t1, t3)),
    )
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2,fma")]
#[inline(always)]
unsafe fn cubic_eval4_from_pos_avx2<const LAGRANGE: bool>(
    win_base: *const f32,
    v_pos: std::arch::x86_64::__m256d,
    dst: &mut [f32; 8],
) {
    use std::arch::x86_64::*;
    let v_b_pd = _mm256_floor_pd(v_pos);
    let v_b_i = _mm256_cvttpd_epi32(v_b_pd);
    let v_t4 = _mm256_cvtpd_ps(_mm256_sub_pd(v_pos, v_b_pd));
    let vt = _mm256_set_m128(_mm_unpackhi_ps(v_t4, v_t4), _mm_unpacklo_ps(v_t4, v_t4));
    // SAFETY: `__m128i` and `[i32; 4]` have identical 16-byte layout.
    let b: [i32; 4] = unsafe { std::mem::transmute(v_b_i) };
    let (vy0, vy1, vy2, vy3) = unsafe { load_hermite_stereo4_avx2(win_base, b) };
    let res = if LAGRANGE {
        let delta = _mm256_sub_ps(vy2, vy1);
        let second = _mm256_add_ps(_mm256_sub_ps(vy0, vy1), delta);
        let third = _mm256_fnmadd_ps(_mm256_set1_ps(3.0), delta, _mm256_sub_ps(vy3, vy0));
        let t1 = _mm256_add_ps(vt, _mm256_set1_ps(1.0));
        let q = _mm256_fmadd_ps(
            _mm256_mul_ps(t1, _mm256_set1_ps(1.0 / 6.0)),
            third,
            _mm256_mul_ps(second, _mm256_set1_ps(0.5)),
        );
        _mm256_fmadd_ps(
            _mm256_fmsub_ps(vt, vt, vt),
            q,
            _mm256_fmadd_ps(vt, delta, vy1),
        )
    } else {
        let v_half = _mm256_set1_ps(0.5);
        let v_nhalf = _mm256_set1_ps(-0.5);
        let v_1p5 = _mm256_set1_ps(1.5);
        let v_2p0 = _mm256_set1_ps(2.0);
        let v_n2p5 = _mm256_set1_ps(-2.5);
        let c1 = _mm256_mul_ps(v_half, _mm256_sub_ps(vy2, vy0));
        let c2 = _mm256_fmadd_ps(
            v_nhalf,
            vy3,
            _mm256_fmadd_ps(v_2p0, vy2, _mm256_fmadd_ps(v_n2p5, vy1, vy0)),
        );
        let c3 = _mm256_fmadd_ps(
            v_1p5,
            _mm256_sub_ps(vy1, vy2),
            _mm256_mul_ps(v_half, _mm256_sub_ps(vy3, vy0)),
        );
        _mm256_fmadd_ps(
            _mm256_fmadd_ps(_mm256_fmadd_ps(c3, vt, c2), vt, c1),
            vt,
            vy1,
        )
    };
    // SAFETY: `dst` is 8 contiguous `f32` values.
    unsafe { _mm256_storeu_ps(dst.as_mut_ptr(), res) };
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx512f,avx512vl,avx512dq,avx512bw,avx512vbmi,avx2,fma")]
#[inline(always)]
unsafe fn cubic_eval8_from_pos_avx512<const LAGRANGE: bool>(
    win_base: *const f32,
    v_pos: std::arch::x86_64::__m512d,
    v_dup_idx: std::arch::x86_64::__m512i,
    dst: &mut [f32; 16],
) {
    use std::arch::x86_64::*;
    let v_b_pd = _mm512_roundscale_pd::<0x09>(v_pos);
    let v_b_i = _mm512_cvttpd_epi32(v_b_pd);
    let v_t8 = _mm512_cvtpd_ps(_mm512_sub_pd(v_pos, v_b_pd));
    let vt = _mm512_permutexvar_ps(v_dup_idx, _mm512_castps256_ps512(v_t8));
    // SAFETY: `__m256i` and `[i32; 8]` have identical 32-byte layout.
    let b: [i32; 8] = unsafe { std::mem::transmute(v_b_i) };
    let (a0, a1, a2, a3) =
        unsafe { load_hermite_stereo4_avx512(win_base, [b[0], b[1], b[2], b[3]]) };
    let (c0, c1_h, c2_h, c3_h) =
        unsafe { load_hermite_stereo4_avx512(win_base, [b[4], b[5], b[6], b[7]]) };
    let vy0 = _mm512_insertf32x8::<1>(_mm512_castps256_ps512(a0), c0);
    let vy1 = _mm512_insertf32x8::<1>(_mm512_castps256_ps512(a1), c1_h);
    let vy2 = _mm512_insertf32x8::<1>(_mm512_castps256_ps512(a2), c2_h);
    let vy3 = _mm512_insertf32x8::<1>(_mm512_castps256_ps512(a3), c3_h);

    let res = if LAGRANGE {
        let delta = _mm512_sub_ps(vy2, vy1);
        let second = _mm512_add_ps(_mm512_sub_ps(vy0, vy1), delta);
        let third = _mm512_fnmadd_ps(_mm512_set1_ps(3.0), delta, _mm512_sub_ps(vy3, vy0));
        let t1 = _mm512_add_ps(vt, _mm512_set1_ps(1.0));
        let q = _mm512_fmadd_ps(
            _mm512_mul_ps(t1, _mm512_set1_ps(1.0 / 6.0)),
            third,
            _mm512_mul_ps(second, _mm512_set1_ps(0.5)),
        );
        _mm512_fmadd_ps(
            _mm512_fmsub_ps(vt, vt, vt),
            q,
            _mm512_fmadd_ps(vt, delta, vy1),
        )
    } else {
        let v_half = _mm512_set1_ps(0.5);
        let v_nhalf = _mm512_set1_ps(-0.5);
        let v_1p5 = _mm512_set1_ps(1.5);
        let v_2p0 = _mm512_set1_ps(2.0);
        let v_n2p5 = _mm512_set1_ps(-2.5);
        let c1 = _mm512_mul_ps(v_half, _mm512_sub_ps(vy2, vy0));
        let c2 = _mm512_fmadd_ps(
            v_nhalf,
            vy3,
            _mm512_fmadd_ps(v_2p0, vy2, _mm512_fmadd_ps(v_n2p5, vy1, vy0)),
        );
        let c3 = _mm512_fmadd_ps(
            v_1p5,
            _mm512_sub_ps(vy1, vy2),
            _mm512_mul_ps(v_half, _mm512_sub_ps(vy3, vy0)),
        );
        _mm512_fmadd_ps(
            _mm512_fmadd_ps(_mm512_fmadd_ps(c3, vt, c2), vt, c1),
            vt,
            vy1,
        )
    };
    // SAFETY: `dst` is 16 contiguous `f32` values.
    unsafe { _mm512_storeu_ps(dst.as_mut_ptr(), res) };
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2,fma")]
unsafe fn cubic_stereo_avx2<const LAGRANGE: bool, const RAMP: bool>(
    window: &[[f32; 2]],
    raw: &mut [[f32; 2]],
    span: CubicSpan,
) -> usize {
    let CubicSpan {
        base,
        lo,
        start: start_k,
        step: first_step,
        per_frame,
        ramp_frames,
    } = span;
    let base_minus_lo = if RAMP { base - lo } else { base };
    let v_lo = _mm256_set1_pd(lo);
    use std::arch::x86_64::*;
    let win_base = window.as_ptr().cast::<f32>();
    let v_base = _mm256_set1_pd(base_minus_lo);
    let v_step = _mm256_set1_pd(first_step);
    let v_pf = _mm256_set1_pd(per_frame);
    let v_rf = _mm256_set1_pd(ramp_frames as f64);
    let v_zero = _mm256_setzero_pd();
    let v_half = _mm256_set1_pd(0.5);
    let v_one = _mm256_set1_pd(1.0);
    let v_four = _mm256_set1_pd(4.0);
    let k0 = start_k as f64;
    let mut v_k = _mm256_setr_pd(k0, k0 + 1.0, k0 + 2.0, k0 + 3.0);

    let (dst_chunks, _) = raw.as_flattened_mut().as_chunks_mut::<8>();
    // The fused vector position can round across a tap boundary
    // even when a separately evaluated scalar endpoint fits.
    let limit = _mm256_set1_pd(window.len().saturating_sub(2) as f64);
    for (chunk, dst) in dst_chunks.iter_mut().enumerate() {
        let v_pos = if RAMP {
            let v_r = _mm256_min_pd(v_k, v_rf);
            let v_held = _mm256_max_pd(_mm256_sub_pd(v_k, v_rf), v_zero);
            let v_quad = _mm256_fmadd_pd(
                v_held,
                v_rf,
                _mm256_mul_pd(_mm256_mul_pd(v_r, _mm256_sub_pd(v_r, v_one)), v_half),
            );
            _mm256_fmadd_pd(v_pf, v_quad, _mm256_fmadd_pd(v_step, v_k, v_base))
        } else {
            _mm256_sub_pd(_mm256_add_pd(v_base, _mm256_mul_pd(v_step, v_k)), v_lo)
        };
        v_k = _mm256_add_pd(v_k, v_four);
        let valid = _mm256_and_pd(
            _mm256_cmp_pd::<_CMP_GE_OQ>(v_pos, v_one),
            _mm256_cmp_pd::<_CMP_LT_OQ>(v_pos, limit),
        );
        if _mm256_movemask_pd(valid) != 0xf {
            return chunk * 4;
        }
        // SAFETY: all lanes have four readable taps and fit signed indices.
        unsafe { cubic_eval4_from_pos_avx2::<LAGRANGE>(win_base, v_pos, dst) };
    }
    dst_chunks.len() * 4
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx512f,avx512vl,avx512dq,avx512bw,avx512vbmi,avx2,fma")]
unsafe fn cubic_stereo_avx512<const LAGRANGE: bool, const RAMP: bool>(
    window: &[[f32; 2]],
    raw: &mut [[f32; 2]],
    span: CubicSpan,
) -> usize {
    let CubicSpan {
        base,
        lo,
        start: start_k,
        step: first_step,
        per_frame,
        ramp_frames,
    } = span;
    let base_minus_lo = if RAMP { base - lo } else { base };
    let v_lo = _mm512_set1_pd(lo);
    use std::arch::x86_64::*;
    let win_base = window.as_ptr().cast::<f32>();
    let v_base = _mm512_set1_pd(base_minus_lo);
    let v_step = _mm512_set1_pd(first_step);
    let v_pf = _mm512_set1_pd(per_frame);
    let v_rf = _mm512_set1_pd(ramp_frames as f64);
    let v_zero = _mm512_setzero_pd();
    let v_half = _mm512_set1_pd(0.5);
    let v_one = _mm512_set1_pd(1.0);
    let v_eight = _mm512_set1_pd(8.0);
    let v_dup_idx = _mm512_setr_epi32(0, 0, 1, 1, 2, 2, 3, 3, 4, 4, 5, 5, 6, 6, 7, 7);
    let k0 = start_k as f64;
    let mut v_k = _mm512_setr_pd(
        k0,
        k0 + 1.0,
        k0 + 2.0,
        k0 + 3.0,
        k0 + 4.0,
        k0 + 5.0,
        k0 + 6.0,
        k0 + 7.0,
    );

    let (dst_chunks, _) = raw.as_flattened_mut().as_chunks_mut::<16>();
    // The fused vector position can round across a tap boundary
    // even when a separately evaluated scalar endpoint fits.
    let limit = _mm512_set1_pd(window.len().saturating_sub(2) as f64);
    for (chunk, dst) in dst_chunks.iter_mut().enumerate() {
        let v_pos = if RAMP {
            let v_r = _mm512_min_pd(v_k, v_rf);
            let v_held = _mm512_max_pd(_mm512_sub_pd(v_k, v_rf), v_zero);
            let v_quad = _mm512_fmadd_pd(
                v_held,
                v_rf,
                _mm512_mul_pd(_mm512_mul_pd(v_r, _mm512_sub_pd(v_r, v_one)), v_half),
            );
            _mm512_fmadd_pd(v_pf, v_quad, _mm512_fmadd_pd(v_step, v_k, v_base))
        } else {
            _mm512_sub_pd(_mm512_add_pd(v_base, _mm512_mul_pd(v_step, v_k)), v_lo)
        };
        v_k = _mm512_add_pd(v_k, v_eight);
        let valid = _mm512_cmp_pd_mask::<_CMP_GE_OQ>(v_pos, v_one)
            & _mm512_cmp_pd_mask::<_CMP_LT_OQ>(v_pos, limit);
        if valid != 0xff {
            return chunk * 8;
        }
        // SAFETY: all lanes have four readable taps and fit signed indices.
        unsafe { cubic_eval8_from_pos_avx512::<LAGRANGE>(win_base, v_pos, v_dup_idx, dst) };
    }
    dst_chunks.len() * 8
}

// ---------------------------------------------------------------------------
// 3. AVX-512 (16-wide) & AVX2 (8-wide) Ramped & Warped/ModOsc Wavetable Kernels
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
pub const WT_WARP_ARCSINE: u8 = 10;
pub const WT_WARP_COSINE_ARCSINE: u8 = 11;
pub const WT_WARP_FLIP: u8 = 12;
pub const WT_WARP_MIRROR: u8 = 13;
pub const WT_WARP_QUANTIZE: u8 = 14;
pub const WT_WARP_SEESAW: u8 = 15;
pub const WT_WARP_EXP: u8 = 16;
pub const WT_WARP_LOG: u8 = 17;
pub const WT_WARP_LOG_EXP: u8 = 18;

pub const WT_SHAPER_OFF: u8 = 0;
pub const WT_SHAPER_WINDOW: u8 = 1;
pub const WT_SHAPER_SATURATE: u8 = 2;
pub const WT_SHAPER_ARCH: u8 = 3;
pub const WT_SHAPER_PEAK: u8 = 4;
pub const WT_SHAPER_FALL: u8 = 5;
pub const WT_SHAPER_EDGES: u8 = 6;
pub const WT_SHAPER_FOLD: u8 = 7;
pub const WT_SHAPER_BLINDS: u8 = 8;
pub const WT_SHAPER_WRAP: u8 = 9;

pub const WT_MOD_OFF: u8 = 0;
pub const WT_MOD_FM: u8 = 1;
pub const WT_MOD_PM: u8 = 2;
pub const WT_MOD_PM_POST: u8 = 3;
pub const WT_MOD_RING: u8 = 4;
pub const WT_MOD_MIX: u8 = 5;
pub const WT_MOD_BLEND: u8 = 6;
pub const WT_MOD_FM_BY: u8 = 7;

const WT_RING_DEPTH: f32 = 0.24;

#[inline(always)]
const fn is_nonlinear_wt_shaper(shaper: u8) -> bool {
    matches!(shaper, WT_SHAPER_SATURATE | WT_SHAPER_FOLD | WT_SHAPER_WRAP)
}

/// Compact warp/shaper specification with optional per-sample linear ramp.
#[derive(Clone, Copy, Debug)]
pub struct WtWarpSpec {
    pub shape: u8,
    pub shaper: u8,
    /// Auxiliary integer parameter for shapers that take one (`Blinds(n)`).
    pub param: u8,
    pub reach: f32,
    pub amount0: f32,
    pub amount_step: f32,
}

impl WtWarpSpec {
    pub const OFF: Self = Self {
        shape: WT_WARP_OFF,
        shaper: WT_SHAPER_OFF,
        param: 0,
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

/// Optional Hilbert/quadrature wavetable slices and SSB carrier phase ramp
/// (`ssb(i) = ssb_start + ssb_step * i + 0.5 * ssb_step_inc * i * (i - 1)`).
#[derive(Clone, Copy, Debug)]
pub struct WtQuadParams<'a> {
    pub q00: &'a [i16],
    pub q01: &'a [i16],
    pub q10: &'a [i16],
    pub q11: &'a [i16],
    pub ssb_start: f64,
    pub ssb_step: f64,
    pub ssb_step_inc: f64,
}

/// Constant- or quadratic-phase wavetable renderer with per-sample linearly ramped
/// `morph`, `phase`, and `total_scale`.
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
    step_p_inc: f64,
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
    if !start_p.is_finite() || !step_p.is_finite() || !step_p_inc.is_finite() {
        out.fill([0.0; 2]);
        return;
    }
    if !s00.is_empty()
        && s00.len().is_power_of_two()
        && s10.len() == s00.len()
        && (blend == 0.0
            || (!s01.is_empty() && s01.len().is_power_of_two() && s11.len() == s01.len()))
    {
        dispatch_wt_basic::<true>(
            s00, s01, s10, s11, morph0, morph_step, blend, start_p, step_p, step_p_inc, scale0,
            scale_step, fir, tail, last, out,
        );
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
        step_p_inc,
        1.0,
        scale0,
        scale_step,
        WtWarpSpec::OFF,
        WtWarpSpec::OFF,
        WtModParams::OFF,
        None,
        fir,
        &mut mp,
        &mut off,
        tail,
        last,
        out,
    );
}

/// Loads 4 consecutive `i16` Hermite taps `[i-1, i, i+1, i+2]` as `__m128` (`f32x4`).
/// Uses a single 64-bit load + `pmovsxwd` + `cvtdq2ps` when not wrapping the ring seam.
#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2,fma")]
#[inline(always)]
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
#[inline(always)]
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
#[inline(always)]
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
#[inline(always)]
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
#[target_feature(enable = "avx512f,avx512vl,avx512dq,avx512bw,avx512vbmi,avx2,fma")]
#[inline(always)]
fn hermite16_avx512(
    y0: std::arch::x86_64::__m512,
    y1: std::arch::x86_64::__m512,
    y2: std::arch::x86_64::__m512,
    y3: std::arch::x86_64::__m512,
    f: std::arch::x86_64::__m512,
) -> std::arch::x86_64::__m512 {
    use std::arch::x86_64::*;
    let v_half = _mm512_set1_ps(0.5);
    let v_nhalf = _mm512_set1_ps(-0.5);
    let v_1p5 = _mm512_set1_ps(1.5);
    let v_2p0 = _mm512_set1_ps(2.0);
    let v_n2p5 = _mm512_set1_ps(-2.5);
    let c1 = _mm512_mul_ps(v_half, _mm512_sub_ps(y2, y0));
    let c2 = _mm512_fmadd_ps(
        v_nhalf,
        y3,
        _mm512_fmadd_ps(v_2p0, y2, _mm512_fmadd_ps(v_n2p5, y1, y0)),
    );
    let c3 = _mm512_fmadd_ps(
        v_1p5,
        _mm512_sub_ps(y1, y2),
        _mm512_mul_ps(v_half, _mm512_sub_ps(y3, y0)),
    );
    _mm512_fmadd_ps(_mm512_fmadd_ps(_mm512_fmadd_ps(c3, f, c2), f, c1), f, y1)
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx512f,avx512vl,avx512dq,avx512bw,avx512vbmi,avx2,fma")]
#[inline(always)]
unsafe fn load4_taps_m128_avx512(
    ptr: *const i16,
    mask: usize,
    i: usize,
) -> std::arch::x86_64::__m128 {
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

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx512f,avx512vl,avx512dq,avx512bw,avx512vbmi,avx2,fma")]
#[inline(always)]
unsafe fn load_hermite_taps8_avx512(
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
            _mm256_castps128_ps256(load4_taps_m128_avx512(ptr, mask, ii[0] as usize)),
            load4_taps_m128_avx512(ptr, mask, ii[4] as usize),
        );
        let r1 = _mm256_insertf128_ps::<1>(
            _mm256_castps128_ps256(load4_taps_m128_avx512(ptr, mask, ii[1] as usize)),
            load4_taps_m128_avx512(ptr, mask, ii[5] as usize),
        );
        let r2 = _mm256_insertf128_ps::<1>(
            _mm256_castps128_ps256(load4_taps_m128_avx512(ptr, mask, ii[2] as usize)),
            load4_taps_m128_avx512(ptr, mask, ii[6] as usize),
        );
        let r3 = _mm256_insertf128_ps::<1>(
            _mm256_castps128_ps256(load4_taps_m128_avx512(ptr, mask, ii[3] as usize)),
            load4_taps_m128_avx512(ptr, mask, ii[7] as usize),
        );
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

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx512f,avx512vl,avx512dq,avx512bw,avx512vbmi,avx2,fma")]
#[inline(always)]
unsafe fn load_hermite_taps16(
    ptr: *const i16,
    mask: usize,
    ii: &[i32; 16],
) -> (
    std::arch::x86_64::__m512,
    std::arch::x86_64::__m512,
    std::arch::x86_64::__m512,
    std::arch::x86_64::__m512,
) {
    use std::arch::x86_64::*;
    let lo_i: [i32; 8] = [ii[0], ii[1], ii[2], ii[3], ii[4], ii[5], ii[6], ii[7]];
    let hi_i: [i32; 8] = [ii[8], ii[9], ii[10], ii[11], ii[12], ii[13], ii[14], ii[15]];
    let (a0, a1, a2, a3) = unsafe { load_hermite_taps8_avx512(ptr, mask, lo_i) };
    let (b0, b1, b2, b3) = unsafe { load_hermite_taps8_avx512(ptr, mask, hi_i) };
    (
        _mm512_insertf32x8::<1>(_mm512_castps256_ps512(a0), b0),
        _mm512_insertf32x8::<1>(_mm512_castps256_ps512(a1), b1),
        _mm512_insertf32x8::<1>(_mm512_castps256_ps512(a2), b2),
        _mm512_insertf32x8::<1>(_mm512_castps256_ps512(a3), b3),
    )
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx512f,avx512vl,avx512dq,avx512bw,avx512vbmi,avx2,fma")]
#[inline(always)]
unsafe fn eval_wt_level16<const HAS_MORPH: bool>(
    p0: *const i16,
    p1: *const i16,
    len_f: f32,
    mask: usize,
    vp: std::arch::x86_64::__m512,
    v_morph: std::arch::x86_64::__m512,
) -> std::arch::x86_64::__m512 {
    use std::arch::x86_64::*;
    let v_at = _mm512_mul_ps(vp, _mm512_set1_ps(len_f));
    let v_ii = _mm512_cvttps_epi32(v_at);
    let vf = _mm512_sub_ps(v_at, _mm512_cvtepi32_ps(v_ii));
    let ii: [i32; 16] = unsafe { std::mem::transmute(v_ii) };
    let (mut y0, mut y1, mut y2, mut y3) = unsafe { load_hermite_taps16(p0, mask, &ii) };
    if HAS_MORPH {
        let (b0, b1, b2, b3) = unsafe { load_hermite_taps16(p1, mask, &ii) };
        y0 = _mm512_fmadd_ps(v_morph, _mm512_sub_ps(b0, y0), y0);
        y1 = _mm512_fmadd_ps(v_morph, _mm512_sub_ps(b1, y1), y1);
        y2 = _mm512_fmadd_ps(v_morph, _mm512_sub_ps(b2, y2), y2);
        y3 = _mm512_fmadd_ps(v_morph, _mm512_sub_ps(b3, y3), y3);
    }
    hermite16_avx512(y0, y1, y2, y3, vf)
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx512f,avx512vl,avx512dq,avx512bw,avx512vbmi,avx2,fma")]
#[inline(always)]
unsafe fn apply_fir16_avx512(
    vs: std::arch::x86_64::__m512,
    v_fa: std::arch::x86_64::__m512,
    v_fc: std::arch::x86_64::__m512,
    v_center: std::arch::x86_64::__m512,
    tail: &mut [f32; 4],
    fir_buf: &mut [f32; 20],
) -> std::arch::x86_64::__m512 {
    use std::arch::x86_64::*;
    fir_buf[0] = tail[3];
    fir_buf[1] = tail[2];
    fir_buf[2] = tail[1];
    fir_buf[3] = tail[0];
    unsafe { _mm512_storeu_ps(fir_buf.as_mut_ptr().add(4), vs) };
    *tail = [fir_buf[19], fir_buf[18], fir_buf[17], fir_buf[16]];
    unsafe {
        let fp = fir_buf.as_ptr();
        let (b4, b3, b2, b1) = (
            _mm512_loadu_ps(fp),
            _mm512_loadu_ps(fp.add(1)),
            _mm512_loadu_ps(fp.add(2)),
            _mm512_loadu_ps(fp.add(3)),
        );
        _mm512_fmadd_ps(
            v_fc,
            _mm512_add_ps(vs, b4),
            _mm512_fmadd_ps(v_fa, _mm512_add_ps(b1, b3), _mm512_mul_ps(v_center, b2)),
        )
    }
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx512f,avx512vl,avx512dq,avx512bw,avx512vbmi,avx2,fma")]
#[inline(always)]
unsafe fn store_stereo16_avx512(
    vy: std::arch::x86_64::__m512,
    v_lo_idx: std::arch::x86_64::__m512i,
    v_hi_idx: std::arch::x86_64::__m512i,
    dst16: &mut [[f32; 2]; 16],
) {
    use std::arch::x86_64::*;
    let dp = dst16.as_mut_ptr().cast::<f32>();
    let out_lo = _mm512_permutexvar_ps(v_lo_idx, vy);
    let out_hi = _mm512_permutexvar_ps(v_hi_idx, vy);
    // SAFETY: `dst16` is 32 contiguous `f32` values.
    unsafe {
        _mm512_storeu_ps(dp, out_lo);
        _mm512_storeu_ps(dp.add(16), out_hi);
    }
}

/// Full-coverage AVX-512 (16-wide) + AVX2 (8-wide) warped + modulation-oscillator +
/// optional quadratic-phase + optional SSB quadrature wavetable kernel.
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
    step_p_inc: f64,
    scale: f32,
    gain0: f32,
    gain_step: f32,
    w1: WtWarpSpec,
    w2: WtWarpSpec,
    modp: WtModParams<'_>,
    quad: Option<WtQuadParams<'_>>,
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
    if !start_p.is_finite() || !step_p.is_finite() || !step_p_inc.is_finite() {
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
        && quad.is_none_or(|q| {
            q.q00.len() == s00.len()
                && q.q10.len() == s00.len()
                && (blend == 0.0 || (q.q01.len() == s01.len() && q.q11.len() == s01.len()))
                && q.ssb_start.is_finite()
                && q.ssb_step.is_finite()
                && q.ssb_step_inc.is_finite()
        })
    {
        let (has_fir, fa, fc) = fir.map_or((false, 0.0, 0.0), |(a, c)| (true, a, c));
        if has_avx512() {
            macro_rules! run512 {
                ($hm:expr, $hb:expr, $hf:expr) => {
                    unsafe {
                        wt_warped_mod_loop_avx512::<$hm, $hb, $hf>(
                            s00, s01, s10, s11, morph0, morph_step, blend, start_p, step_p,
                            step_p_inc, scale, gain0, gain_step, w1, w2, modp, quad, fa, fc,
                            mod_phase, offset, tail, last, out,
                        )
                    }
                };
            }
            match (morph0 != 0.0 || morph_step != 0.0, blend != 0.0, has_fir) {
                (true, true, true) => run512!(true, true, true),
                (true, true, false) => run512!(true, true, false),
                (true, false, true) => run512!(true, false, true),
                (true, false, false) => run512!(true, false, false),
                (false, true, true) => run512!(false, true, true),
                (false, true, false) => run512!(false, true, false),
                (false, false, true) => run512!(false, false, true),
                (false, false, false) => run512!(false, false, false),
            }
        } else {
            macro_rules! run {
                ($hm:expr, $hb:expr, $hf:expr) => {
                    unsafe {
                        wt_warped_mod_loop_avx2::<$hm, $hb, $hf>(
                            s00, s01, s10, s11, morph0, morph_step, blend, start_p, step_p,
                            step_p_inc, scale, gain0, gain_step, w1, w2, modp, quad, fa, fc,
                            mod_phase, offset, tail, last, out,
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
        }
        return;
    }
    wavetable_warped_mod_scalar(
        s00, s01, s10, s11, morph0, morph_step, blend, start_p, step_p, step_p_inc, scale, gain0,
        gain_step, w1, w2, modp, quad, fir, mod_phase, offset, tail, last, out,
    );
}

// Fast Estrin minimax polynomial math primitives (zero libm calls, < 5e-7 error).
const EXP2_C1: f32 = 6.931_472e-1;
const EXP2_C2: f32 = 2.402_210_7e-1;
const EXP2_C3: f32 = 5.550_327e-2;
const EXP2_C4: f32 = 9.676_037e-3;
const EXP2_C5: f32 = 1.340_043_2e-3;

const LOG2_C1: f32 = 1.442_700_9;
const LOG2_C2: f32 = -7.213_762_7e-1;
const LOG2_C3: f32 = 4.804_116_5e-1;
const LOG2_C4: f32 = -3.590_345_5e-1;
const LOG2_C5: f32 = 2.979_934_9e-1;
const LOG2_C6: f32 = -2.719_832e-1;
const LOG2_C7: f32 = 1.672_021_4e-1;

const ASIN_Q0: f32 = 0.5;
const ASIN_Q1: f32 = -6.830_882e-2;
const ASIN_Q2: f32 = 2.832_133_5e-2;
const ASIN_Q3: f32 = -1.596_165_7e-2;
const ASIN_Q4: f32 = 9.806_571_6e-3;
const ASIN_Q5: f32 = -5.400_277_5e-3;
const ASIN_Q6: f32 = 2.094_760_8e-3;
const ASIN_Q7: f32 = -3.937_508_8e-4;

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2,fma")]
#[inline(always)]
fn exp2_8_avx2(x: std::arch::x86_64::__m256) -> std::arch::x86_64::__m256 {
    use std::arch::x86_64::*;
    let v_lo = _mm256_set1_ps(-126.0);
    let xc = _mm256_min_ps(_mm256_max_ps(x, v_lo), _mm256_set1_ps(127.0));
    let kf = _mm256_round_ps::<{ _MM_FROUND_TO_NEAREST_INT | _MM_FROUND_NO_EXC }>(xc);
    let f = _mm256_sub_ps(xc, kf);
    let f2 = _mm256_mul_ps(f, f);
    let p01 = _mm256_fmadd_ps(_mm256_set1_ps(EXP2_C1), f, _mm256_set1_ps(1.0));
    let p23 = _mm256_fmadd_ps(_mm256_set1_ps(EXP2_C3), f, _mm256_set1_ps(EXP2_C2));
    let p45 = _mm256_fmadd_ps(_mm256_set1_ps(EXP2_C5), f, _mm256_set1_ps(EXP2_C4));
    let poly = _mm256_fmadd_ps(_mm256_fmadd_ps(p45, f2, p23), f2, p01);
    let ki = _mm256_cvtps_epi32(kf);
    let pow2k = _mm256_castsi256_ps(_mm256_slli_epi32::<23>(_mm256_add_epi32(
        ki,
        _mm256_set1_epi32(127),
    )));
    let res = _mm256_mul_ps(poly, pow2k);
    _mm256_and_ps(res, _mm256_cmp_ps::<_CMP_GE_OQ>(x, v_lo))
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2,fma")]
#[inline(always)]
fn log2_8_avx2(x: std::arch::x86_64::__m256) -> std::arch::x86_64::__m256 {
    use std::arch::x86_64::*;
    let x = _mm256_max_ps(x, _mm256_set1_ps(f32::MIN_POSITIVE));
    let sqrt_half_bits = _mm256_set1_epi32(0x3f35_04f3);
    let diff = _mm256_sub_epi32(_mm256_castps_si256(x), sqrt_half_bits);
    let e = _mm256_cvtepi32_ps(_mm256_srai_epi32::<23>(diff));
    let m = _mm256_castsi256_ps(_mm256_add_epi32(
        _mm256_and_si256(diff, _mm256_set1_epi32(0x007f_ffff)),
        sqrt_half_bits,
    ));
    let r = _mm256_sub_ps(m, _mm256_set1_ps(1.0));
    let r2 = _mm256_mul_ps(r, r);
    let r4 = _mm256_mul_ps(r2, r2);
    let q1 = _mm256_fmadd_ps(_mm256_set1_ps(LOG2_C2), r, _mm256_set1_ps(LOG2_C1));
    let q2 = _mm256_fmadd_ps(_mm256_set1_ps(LOG2_C4), r, _mm256_set1_ps(LOG2_C3));
    let q3 = _mm256_fmadd_ps(_mm256_set1_ps(LOG2_C6), r, _mm256_set1_ps(LOG2_C5));
    let lo = _mm256_fmadd_ps(q2, r2, q1);
    let hi = _mm256_fmadd_ps(_mm256_set1_ps(LOG2_C7), r2, q3);
    let poly = _mm256_fmadd_ps(hi, r4, lo);
    _mm256_fmadd_ps(poly, r, e)
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2,fma")]
#[inline(always)]
fn pow_unit_8_avx2(
    x: std::arch::x86_64::__m256,
    y: std::arch::x86_64::__m256,
) -> std::arch::x86_64::__m256 {
    use std::arch::x86_64::*;
    let pos = _mm256_cmp_ps::<_CMP_GT_OQ>(x, _mm256_setzero_ps());
    let val = exp2_8_avx2(_mm256_mul_ps(y, log2_8_avx2(x)));
    _mm256_and_ps(val, pos)
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2,fma")]
#[inline(always)]
fn arcsine_norm_8_avx2(p: std::arch::x86_64::__m256) -> std::arch::x86_64::__m256 {
    use std::arch::x86_64::*;
    let v_half = _mm256_set1_ps(0.5);
    let v_sign_mask = _mm256_set1_ps(-0.0);
    let x = _mm256_fmadd_ps(p, _mm256_set1_ps(2.0), _mm256_set1_ps(-1.0));
    let sign = _mm256_and_ps(x, v_sign_mask);
    let u = _mm256_andnot_ps(v_sign_mask, x);
    let u2 = _mm256_mul_ps(u, u);
    let u4 = _mm256_mul_ps(u2, u2);
    let q01 = _mm256_fmadd_ps(_mm256_set1_ps(ASIN_Q1), u, _mm256_set1_ps(ASIN_Q0));
    let q23 = _mm256_fmadd_ps(_mm256_set1_ps(ASIN_Q3), u, _mm256_set1_ps(ASIN_Q2));
    let q45 = _mm256_fmadd_ps(_mm256_set1_ps(ASIN_Q5), u, _mm256_set1_ps(ASIN_Q4));
    let q67 = _mm256_fmadd_ps(_mm256_set1_ps(ASIN_Q7), u, _mm256_set1_ps(ASIN_Q6));
    let poly = _mm256_fmadd_ps(
        _mm256_fmadd_ps(q67, u2, q45),
        u4,
        _mm256_fmadd_ps(q23, u2, q01),
    );
    let root = _mm256_sqrt_ps(_mm256_max_ps(
        _mm256_sub_ps(_mm256_set1_ps(1.0), u),
        _mm256_setzero_ps(),
    ));
    let mag = _mm256_fnmadd_ps(root, poly, v_half);
    _mm256_add_ps(v_half, _mm256_or_ps(mag, sign))
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx512f,avx512vl,avx512dq,avx512bw,avx512vbmi,avx2,fma")]
#[inline(always)]
fn exp2_16_avx512(x: std::arch::x86_64::__m512) -> std::arch::x86_64::__m512 {
    use std::arch::x86_64::*;
    let v_lo = _mm512_set1_ps(-126.0);
    let xc = _mm512_min_ps(_mm512_max_ps(x, v_lo), _mm512_set1_ps(127.0));
    let kf = _mm512_roundscale_ps::<0x08>(xc);
    let f = _mm512_sub_ps(xc, kf);
    let f2 = _mm512_mul_ps(f, f);
    let p01 = _mm512_fmadd_ps(_mm512_set1_ps(EXP2_C1), f, _mm512_set1_ps(1.0));
    let p23 = _mm512_fmadd_ps(_mm512_set1_ps(EXP2_C3), f, _mm512_set1_ps(EXP2_C2));
    let p45 = _mm512_fmadd_ps(_mm512_set1_ps(EXP2_C5), f, _mm512_set1_ps(EXP2_C4));
    let poly = _mm512_fmadd_ps(_mm512_fmadd_ps(p45, f2, p23), f2, p01);
    let ki = _mm512_cvtps_epi32(kf);
    let pow2k = _mm512_castsi512_ps(_mm512_slli_epi32::<23>(_mm512_add_epi32(
        ki,
        _mm512_set1_epi32(127),
    )));
    let res = _mm512_mul_ps(poly, pow2k);
    _mm512_maskz_mov_ps(_mm512_cmp_ps_mask::<_CMP_GE_OQ>(x, v_lo), res)
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx512f,avx512vl,avx512dq,avx512bw,avx512vbmi,avx2,fma")]
#[inline(always)]
fn log2_16_avx512(x: std::arch::x86_64::__m512) -> std::arch::x86_64::__m512 {
    use std::arch::x86_64::*;
    let x = _mm512_max_ps(x, _mm512_set1_ps(f32::MIN_POSITIVE));
    let sqrt_half_bits = _mm512_set1_epi32(0x3f35_04f3);
    let diff = _mm512_sub_epi32(_mm512_castps_si512(x), sqrt_half_bits);
    let e = _mm512_cvtepi32_ps(_mm512_srai_epi32::<23>(diff));
    let m = _mm512_castsi512_ps(_mm512_add_epi32(
        _mm512_and_si512(diff, _mm512_set1_epi32(0x007f_ffff)),
        sqrt_half_bits,
    ));
    let r = _mm512_sub_ps(m, _mm512_set1_ps(1.0));
    let r2 = _mm512_mul_ps(r, r);
    let r4 = _mm512_mul_ps(r2, r2);
    let q1 = _mm512_fmadd_ps(_mm512_set1_ps(LOG2_C2), r, _mm512_set1_ps(LOG2_C1));
    let q2 = _mm512_fmadd_ps(_mm512_set1_ps(LOG2_C4), r, _mm512_set1_ps(LOG2_C3));
    let q3 = _mm512_fmadd_ps(_mm512_set1_ps(LOG2_C6), r, _mm512_set1_ps(LOG2_C5));
    let lo = _mm512_fmadd_ps(q2, r2, q1);
    let hi = _mm512_fmadd_ps(_mm512_set1_ps(LOG2_C7), r2, q3);
    let poly = _mm512_fmadd_ps(hi, r4, lo);
    _mm512_fmadd_ps(poly, r, e)
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx512f,avx512vl,avx512dq,avx512bw,avx512vbmi,avx2,fma")]
#[inline(always)]
fn pow_unit_16_avx512(
    x: std::arch::x86_64::__m512,
    y: std::arch::x86_64::__m512,
) -> std::arch::x86_64::__m512 {
    use std::arch::x86_64::*;
    let pos = _mm512_cmp_ps_mask::<_CMP_GT_OQ>(x, _mm512_setzero_ps());
    let val = exp2_16_avx512(_mm512_mul_ps(y, log2_16_avx512(x)));
    _mm512_maskz_mov_ps(pos, val)
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx512f,avx512vl,avx512dq,avx512bw,avx512vbmi,avx2,fma")]
#[inline(always)]
fn arcsine_norm_16_avx512(p: std::arch::x86_64::__m512) -> std::arch::x86_64::__m512 {
    use std::arch::x86_64::*;
    let v_half = _mm512_set1_ps(0.5);
    let sign_mask = _mm512_set1_epi32(i32::MIN);
    let abs_mask = _mm512_set1_epi32(0x7fff_ffff);
    let x = _mm512_fmadd_ps(p, _mm512_set1_ps(2.0), _mm512_set1_ps(-1.0));
    let xi = _mm512_castps_si512(x);
    let sign = _mm512_and_si512(xi, sign_mask);
    let u = _mm512_castsi512_ps(_mm512_and_si512(xi, abs_mask));
    let u2 = _mm512_mul_ps(u, u);
    let u4 = _mm512_mul_ps(u2, u2);
    let q01 = _mm512_fmadd_ps(_mm512_set1_ps(ASIN_Q1), u, _mm512_set1_ps(ASIN_Q0));
    let q23 = _mm512_fmadd_ps(_mm512_set1_ps(ASIN_Q3), u, _mm512_set1_ps(ASIN_Q2));
    let q45 = _mm512_fmadd_ps(_mm512_set1_ps(ASIN_Q5), u, _mm512_set1_ps(ASIN_Q4));
    let q67 = _mm512_fmadd_ps(_mm512_set1_ps(ASIN_Q7), u, _mm512_set1_ps(ASIN_Q6));
    let poly = _mm512_fmadd_ps(
        _mm512_fmadd_ps(q67, u2, q45),
        u4,
        _mm512_fmadd_ps(q23, u2, q01),
    );
    let root = _mm512_sqrt_ps(_mm512_max_ps(
        _mm512_sub_ps(_mm512_set1_ps(1.0), u),
        _mm512_setzero_ps(),
    ));
    let mag = _mm512_fnmadd_ps(root, poly, v_half);
    let signed = _mm512_castsi512_ps(_mm512_or_si512(_mm512_castps_si512(mag), sign));
    _mm512_add_ps(v_half, signed)
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx512f,avx512vl,avx512dq,avx512bw,avx512vbmi,avx2,fma")]
#[inline(always)]
fn sin_turns16_avx512(u: std::arch::x86_64::__m512) -> std::arch::x86_64::__m512 {
    use std::arch::x86_64::*;
    let u = _mm512_sub_ps(u, _mm512_roundscale_ps::<0x09>(u));
    let m1 = _mm512_cmp_ps_mask::<_CMP_LT_OQ>(u, _mm512_set1_ps(0.25));
    let m2 = _mm512_cmp_ps_mask::<_CMP_LT_OQ>(u, _mm512_set1_ps(0.75));
    let t = _mm512_mask_blend_ps(
        m1,
        _mm512_mask_blend_ps(
            m2,
            _mm512_sub_ps(u, _mm512_set1_ps(1.0)),
            _mm512_sub_ps(_mm512_set1_ps(0.5), u),
        ),
        u,
    );
    let x = _mm512_mul_ps(t, _mm512_set1_ps(std::f32::consts::TAU));
    let x2 = _mm512_mul_ps(x, x);
    let x4 = _mm512_mul_ps(x2, x2);
    let x8 = _mm512_mul_ps(x4, x4);
    let p01 = _mm512_fmadd_ps(_mm512_set1_ps(-1.666_666_7e-1), x2, _mm512_set1_ps(1.0));
    let p23 = _mm512_fmadd_ps(
        _mm512_set1_ps(-1.984_127e-4),
        x2,
        _mm512_set1_ps(8.333_333e-3),
    );
    let p45 = _mm512_fmadd_ps(
        _mm512_set1_ps(-2.505_210_8e-8),
        x2,
        _mm512_set1_ps(2.755_731_9e-6),
    );
    let p03 = _mm512_fmadd_ps(p23, x4, p01);
    _mm512_mul_ps(x, _mm512_fmadd_ps(p45, x8, p03))
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx512f,avx512vl,avx512dq,avx512bw,avx512vbmi,avx2,fma")]
#[inline(always)]
unsafe fn eval_mod_wave16_avx512(
    wave_table: Option<&[i16]>,
    vp_mod: std::arch::x86_64::__m512,
) -> std::arch::x86_64::__m512 {
    use std::arch::x86_64::*;
    let Some(tbl) = wave_table else {
        return sin_turns16_avx512(vp_mod);
    };
    let (mask, ptr) = (tbl.len() - 1, tbl.as_ptr());
    let v_at = _mm512_mul_ps(vp_mod, _mm512_set1_ps(tbl.len() as f32));
    let v_ii = _mm512_cvttps_epi32(v_at);
    let vf = _mm512_sub_ps(v_at, _mm512_cvtepi32_ps(v_ii));
    let ii: [i32; 16] = unsafe { std::mem::transmute(v_ii) };
    let (mut a, mut b) = ([0.0f32; 16], [0.0f32; 16]);
    for k in 0..16 {
        let i = (ii[k] as usize) & mask;
        unsafe {
            a[k] = f32::from(*ptr.add(i));
            b[k] = f32::from(*ptr.add((i + 1) & mask));
        }
    }
    let (va, vb): (__m512, __m512) = unsafe { (std::mem::transmute(a), std::mem::transmute(b)) };
    _mm512_mul_ps(
        _mm512_fmadd_ps(vf, _mm512_sub_ps(vb, va), va),
        _mm512_set1_ps(1.0 / 32767.0),
    )
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2,fma")]
#[inline(always)]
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
#[inline(always)]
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
#[inline(always)]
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
    let x4 = _mm256_mul_ps(x2, x2);
    let x8 = _mm256_mul_ps(x4, x4);
    let p01 = _mm256_fmadd_ps(_mm256_set1_ps(-1.666_666_7e-1), x2, _mm256_set1_ps(1.0));
    let p23 = _mm256_fmadd_ps(
        _mm256_set1_ps(-1.984_127e-4),
        x2,
        _mm256_set1_ps(8.333_333e-3),
    );
    let p45 = _mm256_fmadd_ps(
        _mm256_set1_ps(-2.505_210_8e-8),
        x2,
        _mm256_set1_ps(2.755_731_9e-6),
    );
    let p03 = _mm256_fmadd_ps(p23, x4, p01);
    _mm256_mul_ps(x, _mm256_fmadd_ps(p45, x8, p03))
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2,fma")]
#[inline(always)]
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
#[inline(always)]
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
            // Keep mul + add unfused to match scalar `((a * a * a * 15.0 + 1.0) * p) % 1.0`
            // without 1-ULP FMA drift across the 16x phase wrap boundary.
            let t = _mm256_mul_ps(
                _mm256_add_ps(
                    _mm256_mul_ps(_mm256_mul_ps(_mm256_mul_ps(a, a), a), _mm256_set1_ps(15.0)),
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
        WT_WARP_ARCSINE => {
            let as_p = arcsine_norm_8_avx2(p);
            _mm256_fmadd_ps(a, _mm256_sub_ps(as_p, p), p)
        }
        WT_WARP_COSINE_ARCSINE => {
            let vh = _mm256_set1_ps(0.5);
            let cos_p = _mm256_mul_ps(
                _mm256_sub_ps(
                    v1,
                    sin_turns8_avx2(_mm256_fmadd_ps(p, vh, _mm256_set1_ps(0.25))),
                ),
                vh,
            );
            let as_p = arcsine_norm_8_avx2(p);
            let to = _mm256_blendv_ps(cos_p, as_p, _mm256_cmp_ps::<_CMP_GE_OQ>(a, vh));
            let w = _mm256_andnot_ps(
                _mm256_set1_ps(-0.0),
                _mm256_fmadd_ps(a, _mm256_set1_ps(2.0), _mm256_set1_ps(-1.0)),
            );
            _mm256_fmadd_ps(w, _mm256_sub_ps(to, p), p)
        }
        WT_WARP_FLIP => {
            let vh = _mm256_set1_ps(0.5);
            let a2 = _mm256_add_ps(a, a);
            let m_lo = _mm256_cmp_ps::<_CMP_LT_OQ>(p, a2);
            let m_hi = _mm256_cmp_ps::<_CMP_GE_OQ>(p, _mm256_sub_ps(a2, v1));
            let m_flip = _mm256_blendv_ps(m_hi, m_lo, _mm256_cmp_ps::<_CMP_LT_OQ>(a, vh));
            _mm256_blendv_ps(p, _mm256_sub_ps(v1, p), m_flip)
        }
        WT_WARP_MIRROR => {
            let folded = _mm256_min_ps(p, _mm256_sub_ps(v1, p));
            let width = _mm256_fmadd_ps(
                a,
                _mm256_set1_ps(f32::from_bits(0x3f51_758e)),
                _mm256_set1_ps(f32::from_bits(0x3da7_913f)),
            );
            let lo = _mm256_div_ps(folded, width);
            let hi = _mm256_add_ps(
                _mm256_div_ps(
                    _mm256_sub_ps(folded, _mm256_set1_ps(f32::from_bits(0x3f00_0011))),
                    _mm256_sub_ps(v1, width),
                ),
                v1,
            );
            _mm256_blendv_ps(
                hi,
                lo,
                _mm256_cmp_ps::<_CMP_LT_OQ>(folded, _mm256_mul_ps(width, _mm256_set1_ps(0.5))),
            )
        }
        WT_WARP_QUANTIZE => {
            let e = _mm256_fmadd_ps(_mm256_sub_ps(v1, a), _mm256_set1_ps(15.0), v1);
            let steps = _mm256_floor_ps(exp2_8_avx2(e));
            let sp = _mm256_mul_ps(steps, p);
            let rounded = _mm256_floor_ps(_mm256_add_ps(sp, _mm256_set1_ps(0.5)));
            _mm256_max_ps(
                _mm256_sub_ps(_mm256_div_ps(rounded, steps), _mm256_set1_ps(1e-5)),
                v0,
            )
        }
        WT_WARP_SEESAW => {
            let oma = _mm256_sub_ps(v1, a);
            let eps = _mm256_set1_ps(1e-30);
            let lo = _mm256_div_ps(p, _mm256_max_ps(oma, eps));
            let hi = _mm256_div_ps(_mm256_sub_ps(v1, p), _mm256_max_ps(a, eps));
            let res = _mm256_blendv_ps(hi, lo, _mm256_cmp_ps::<_CMP_LT_OQ>(p, oma));
            _mm256_blendv_ps(res, p, _mm256_cmp_ps::<_CMP_EQ_OQ>(a, v0))
        }
        WT_WARP_EXP => {
            let exp = _mm256_fmadd_ps(a, _mm256_set1_ps(9.0), v1);
            pow_unit_8_avx2(p, exp)
        }
        WT_WARP_LOG => {
            let exp = _mm256_fmadd_ps(a, _mm256_set1_ps(9.0), v1);
            _mm256_sub_ps(v1, pow_unit_8_avx2(_mm256_sub_ps(v1, p), exp))
        }
        WT_WARP_LOG_EXP => {
            let vh = _mm256_set1_ps(0.5);
            let m_log = _mm256_cmp_ps::<_CMP_LT_OQ>(a, vh);
            let base = _mm256_blendv_ps(p, _mm256_sub_ps(v1, p), m_log);
            let dist = _mm256_andnot_ps(_mm256_set1_ps(-0.0), _mm256_sub_ps(a, vh));
            let exp = _mm256_fmadd_ps(dist, _mm256_set1_ps(18.0), v1);
            let val = pow_unit_8_avx2(base, exp);
            _mm256_blendv_ps(val, _mm256_sub_ps(v1, val), m_log)
        }
        _ => p,
    }
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2,fma")]
#[inline(always)]
fn shape8_avx2(
    shaper: u8,
    param: u8,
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
        WT_SHAPER_EDGES => {
            let vh = _mm256_set1_ps(0.5);
            let m = _mm256_min_ps(vp, _mm256_sub_ps(v1, vp));
            let x = _mm256_min_ps(_mm256_add_ps(m, m), vh);
            let v32 = _mm256_set1_ps(32.0);
            let lo = _mm256_mul_ps(_mm256_mul_ps(_mm256_mul_ps(x, x), x), v32);
            let d = _mm256_sub_ps(vh, x);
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
        WT_SHAPER_FOLD => {
            let vq = _mm256_set1_ps(0.25);
            let gain = _mm256_fmadd_ps(_mm256_mul_ps(va, va), _mm256_set1_ps(3.75), vq);
            let t = _mm256_fmadd_ps(gain, vs, vq);
            let tr = _mm256_round_ps::<{ _MM_FROUND_TO_NEAREST_INT | _MM_FROUND_NO_EXC }>(t);
            let tri = _mm256_andnot_ps(_mm256_set1_ps(-0.0), _mm256_sub_ps(t, tr));
            _mm256_mul_ps(_mm256_sub_ps(tri, vq), _mm256_set1_ps(4.0))
        }
        WT_SHAPER_BLINDS => {
            let scale = _mm256_set1_ps(f32::from(param) * 2.0);
            let k = _mm256_cvttps_epi32(_mm256_mul_ps(vp, scale));
            let one_i = _mm256_set1_epi32(1);
            let m_odd = _mm256_castsi256_ps(_mm256_cmpeq_epi32(_mm256_and_si256(k, one_i), one_i));
            _mm256_blendv_ps(vs, _mm256_mul_ps(_mm256_sub_ps(v1, va), vs), m_odd)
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
        WT_SHAPER_WRAP => {
            let t = _mm256_blendv_ps(
                _mm256_sub_ps(vs, va),
                _mm256_add_ps(vs, va),
                _mm256_cmp_ps::<_CMP_GE_OQ>(vp, _mm256_set1_ps(0.5)),
            );
            let v2 = _mm256_set1_ps(2.0);
            let t = _mm256_blendv_ps(
                t,
                _mm256_add_ps(t, v2),
                _mm256_cmp_ps::<_CMP_LT_OQ>(t, _mm256_set1_ps(-1.0)),
            );
            _mm256_blendv_ps(t, _mm256_sub_ps(t, v2), _mm256_cmp_ps::<_CMP_GT_OQ>(t, v1))
        }
        _ => vs,
    }
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx512f,avx512vl,avx512dq,avx512bw,avx512vbmi,avx2,fma")]
#[inline(always)]
fn warp16_avx512(
    shape: u8,
    reach: f32,
    vp: std::arch::x86_64::__m512,
    va: std::arch::x86_64::__m512,
) -> std::arch::x86_64::__m512 {
    use std::arch::x86_64::*;
    if shape == WT_WARP_OFF {
        return vp;
    }
    let (v0, v1) = (_mm512_setzero_ps(), _mm512_set1_ps(1.0));
    let p = _mm512_min_ps(_mm512_max_ps(vp, v0), v1);
    let a = _mm512_min_ps(_mm512_max_ps(va, v0), v1);
    let abs_mask = _mm512_set1_epi32(0x7fff_ffff);
    match shape {
        WT_WARP_SYNC => {
            // Keep mul + add unfused to match scalar `((a * a * a * 15.0 + 1.0) * p) % 1.0`
            // without 1-ULP FMA drift across the 16x phase wrap boundary.
            let t = _mm512_mul_ps(
                _mm512_add_ps(
                    _mm512_mul_ps(_mm512_mul_ps(_mm512_mul_ps(a, a), a), _mm512_set1_ps(15.0)),
                    v1,
                ),
                p,
            );
            _mm512_sub_ps(t, _mm512_roundscale_ps::<0x09>(t))
        }
        WT_WARP_COSINE => {
            let vh = _mm512_set1_ps(0.5);
            let c = _mm512_mul_ps(
                _mm512_sub_ps(
                    v1,
                    sin_turns16_avx512(_mm512_fmadd_ps(p, vh, _mm512_set1_ps(0.25))),
                ),
                vh,
            );
            _mm512_fmadd_ps(a, _mm512_sub_ps(c, p), p)
        }
        WT_WARP_PULSE => {
            let r = _mm512_div_ps(p, _mm512_fnmadd_ps(a, _mm512_set1_ps(0.9375), v1));
            _mm512_maskz_mov_ps(_mm512_cmp_ps_mask::<_CMP_LT_OQ>(r, v1), r)
        }
        WT_WARP_SKEW_MINUS | WT_WARP_SKEW_PLUS | WT_WARP_SKEW_BOTH => {
            let lean = match shape {
                WT_WARP_SKEW_MINUS => _mm512_sub_ps(v0, a),
                WT_WARP_SKEW_PLUS => a,
                _ => _mm512_fmadd_ps(a, _mm512_set1_ps(2.0), _mm512_set1_ps(-1.0)),
            };
            let off = _mm512_mul_ps(lean, _mm512_set1_ps(reach));
            let vh = _mm512_set1_ps(0.5);
            let lo = _mm512_div_ps(p, _mm512_add_ps(v1, off));
            let hi = _mm512_add_ps(
                _mm512_div_ps(_mm512_sub_ps(p, v1), _mm512_sub_ps(v1, off)),
                v1,
            );
            _mm512_mask_blend_ps(
                _mm512_cmp_ps_mask::<_CMP_LT_OQ>(p, _mm512_fmadd_ps(off, vh, vh)),
                hi,
                lo,
            )
        }
        WT_WARP_BEND_MINUS | WT_WARP_BEND_PLUS | WT_WARP_BEND_BOTH => {
            let lean = match shape {
                WT_WARP_BEND_MINUS => _mm512_sub_ps(v0, a),
                WT_WARP_BEND_PLUS => a,
                _ => _mm512_fmadd_ps(a, _mm512_set1_ps(2.0), _mm512_set1_ps(-1.0)),
            };
            let bend = _mm512_mul_ps(lean, _mm512_set1_ps(0.9));
            let vh = _mm512_set1_ps(0.5);
            let abs_pm = _mm512_castsi512_ps(_mm512_and_si512(
                _mm512_castps_si512(_mm512_sub_ps(p, vh)),
                abs_mask,
            ));
            let den = _mm512_fmadd_ps(
                abs_pm,
                _mm512_mul_ps(bend, _mm512_set1_ps(4.0)),
                _mm512_sub_ps(_mm512_sub_ps(v0, bend), v1),
            );
            let num = _mm512_mul_ps(
                _mm512_sub_ps(_mm512_add_ps(p, p), v1),
                _mm512_sub_ps(bend, v1),
            );
            _mm512_fmadd_ps(_mm512_div_ps(vh, den), num, vh)
        }
        WT_WARP_ARCSINE => {
            let as_p = arcsine_norm_16_avx512(p);
            _mm512_fmadd_ps(a, _mm512_sub_ps(as_p, p), p)
        }
        WT_WARP_COSINE_ARCSINE => {
            let vh = _mm512_set1_ps(0.5);
            let cos_p = _mm512_mul_ps(
                _mm512_sub_ps(
                    v1,
                    sin_turns16_avx512(_mm512_fmadd_ps(p, vh, _mm512_set1_ps(0.25))),
                ),
                vh,
            );
            let as_p = arcsine_norm_16_avx512(p);
            let to = _mm512_mask_blend_ps(_mm512_cmp_ps_mask::<_CMP_GE_OQ>(a, vh), cos_p, as_p);
            let w_raw = _mm512_fmadd_ps(a, _mm512_set1_ps(2.0), _mm512_set1_ps(-1.0));
            let w = _mm512_castsi512_ps(_mm512_and_si512(_mm512_castps_si512(w_raw), abs_mask));
            _mm512_fmadd_ps(w, _mm512_sub_ps(to, p), p)
        }
        WT_WARP_FLIP => {
            let vh = _mm512_set1_ps(0.5);
            let a2 = _mm512_add_ps(a, a);
            let k_lt_half = _mm512_cmp_ps_mask::<_CMP_LT_OQ>(a, vh);
            let k_lo = _mm512_cmp_ps_mask::<_CMP_LT_OQ>(p, a2);
            let k_hi = _mm512_cmp_ps_mask::<_CMP_GE_OQ>(p, _mm512_sub_ps(a2, v1));
            let k_flip = (k_lt_half & k_lo) | (!k_lt_half & k_hi);
            _mm512_mask_blend_ps(k_flip, p, _mm512_sub_ps(v1, p))
        }
        WT_WARP_MIRROR => {
            let folded = _mm512_min_ps(p, _mm512_sub_ps(v1, p));
            let width = _mm512_fmadd_ps(
                a,
                _mm512_set1_ps(f32::from_bits(0x3f51_758e)),
                _mm512_set1_ps(f32::from_bits(0x3da7_913f)),
            );
            let lo = _mm512_div_ps(folded, width);
            let hi = _mm512_add_ps(
                _mm512_div_ps(
                    _mm512_sub_ps(folded, _mm512_set1_ps(f32::from_bits(0x3f00_0011))),
                    _mm512_sub_ps(v1, width),
                ),
                v1,
            );
            _mm512_mask_blend_ps(
                _mm512_cmp_ps_mask::<_CMP_LT_OQ>(folded, _mm512_mul_ps(width, _mm512_set1_ps(0.5))),
                hi,
                lo,
            )
        }
        WT_WARP_QUANTIZE => {
            let e = _mm512_fmadd_ps(_mm512_sub_ps(v1, a), _mm512_set1_ps(15.0), v1);
            let steps = _mm512_roundscale_ps::<0x09>(exp2_16_avx512(e));
            let sp = _mm512_mul_ps(steps, p);
            let rounded = _mm512_roundscale_ps::<0x09>(_mm512_add_ps(sp, _mm512_set1_ps(0.5)));
            _mm512_max_ps(
                _mm512_sub_ps(_mm512_div_ps(rounded, steps), _mm512_set1_ps(1e-5)),
                v0,
            )
        }
        WT_WARP_SEESAW => {
            let oma = _mm512_sub_ps(v1, a);
            let eps = _mm512_set1_ps(1e-30);
            let lo = _mm512_div_ps(p, _mm512_max_ps(oma, eps));
            let hi = _mm512_div_ps(_mm512_sub_ps(v1, p), _mm512_max_ps(a, eps));
            let res = _mm512_mask_blend_ps(_mm512_cmp_ps_mask::<_CMP_LT_OQ>(p, oma), hi, lo);
            _mm512_mask_blend_ps(_mm512_cmp_ps_mask::<_CMP_EQ_OQ>(a, v0), res, p)
        }
        WT_WARP_EXP => {
            let exp = _mm512_fmadd_ps(a, _mm512_set1_ps(9.0), v1);
            pow_unit_16_avx512(p, exp)
        }
        WT_WARP_LOG => {
            let exp = _mm512_fmadd_ps(a, _mm512_set1_ps(9.0), v1);
            _mm512_sub_ps(v1, pow_unit_16_avx512(_mm512_sub_ps(v1, p), exp))
        }
        WT_WARP_LOG_EXP => {
            let vh = _mm512_set1_ps(0.5);
            let k_log = _mm512_cmp_ps_mask::<_CMP_LT_OQ>(a, vh);
            let base = _mm512_mask_blend_ps(k_log, p, _mm512_sub_ps(v1, p));
            let dist = _mm512_castsi512_ps(_mm512_and_si512(
                _mm512_castps_si512(_mm512_sub_ps(a, vh)),
                abs_mask,
            ));
            let exp = _mm512_fmadd_ps(dist, _mm512_set1_ps(18.0), v1);
            let val = pow_unit_16_avx512(base, exp);
            _mm512_mask_blend_ps(k_log, val, _mm512_sub_ps(v1, val))
        }
        _ => p,
    }
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx512f,avx512vl,avx512dq,avx512bw,avx512vbmi,avx2,fma")]
#[inline(always)]
fn shape16_avx512(
    shaper: u8,
    param: u8,
    vp: std::arch::x86_64::__m512,
    va: std::arch::x86_64::__m512,
    vs: std::arch::x86_64::__m512,
) -> std::arch::x86_64::__m512 {
    use std::arch::x86_64::*;
    let v1 = _mm512_set1_ps(1.0);
    match shaper {
        WT_SHAPER_OFF => vs,
        WT_SHAPER_WINDOW => {
            let x = _mm512_min_ps(vp, _mm512_sub_ps(v1, vp));
            let v32 = _mm512_set1_ps(32.0);
            let lo = _mm512_mul_ps(_mm512_mul_ps(_mm512_mul_ps(x, x), x), v32);
            let d = _mm512_sub_ps(_mm512_set1_ps(0.5), x);
            let hi = _mm512_fnmadd_ps(_mm512_mul_ps(_mm512_mul_ps(d, d), d), v32, v1);
            _mm512_mul_ps(
                _mm512_mask_blend_ps(
                    _mm512_cmp_ps_mask::<_CMP_GT_OQ>(x, _mm512_set1_ps(0.25)),
                    lo,
                    hi,
                ),
                vs,
            )
        }
        WT_SHAPER_EDGES => {
            let vh = _mm512_set1_ps(0.5);
            let m = _mm512_min_ps(vp, _mm512_sub_ps(v1, vp));
            let x = _mm512_min_ps(_mm512_add_ps(m, m), vh);
            let v32 = _mm512_set1_ps(32.0);
            let lo = _mm512_mul_ps(_mm512_mul_ps(_mm512_mul_ps(x, x), x), v32);
            let d = _mm512_sub_ps(vh, x);
            let hi = _mm512_fnmadd_ps(_mm512_mul_ps(_mm512_mul_ps(d, d), d), v32, v1);
            _mm512_mul_ps(
                _mm512_mask_blend_ps(
                    _mm512_cmp_ps_mask::<_CMP_GT_OQ>(x, _mm512_set1_ps(0.25)),
                    lo,
                    hi,
                ),
                vs,
            )
        }
        WT_SHAPER_SATURATE => {
            let drv = _mm512_fmadd_ps(_mm512_mul_ps(va, va), _mm512_set1_ps(8.0), v1);
            _mm512_max_ps(
                _mm512_set1_ps(-1.0),
                _mm512_min_ps(v1, _mm512_mul_ps(drv, vs)),
            )
        }
        WT_SHAPER_FOLD => {
            let vq = _mm512_set1_ps(0.25);
            let gain = _mm512_fmadd_ps(_mm512_mul_ps(va, va), _mm512_set1_ps(3.75), vq);
            let t = _mm512_fmadd_ps(gain, vs, vq);
            let tr = _mm512_roundscale_ps::<0x08>(t);
            let tri = _mm512_castsi512_ps(_mm512_and_si512(
                _mm512_castps_si512(_mm512_sub_ps(t, tr)),
                _mm512_set1_epi32(0x7fff_ffff),
            ));
            _mm512_mul_ps(_mm512_sub_ps(tri, vq), _mm512_set1_ps(4.0))
        }
        WT_SHAPER_BLINDS => {
            let scale = _mm512_set1_ps(f32::from(param) * 2.0);
            let k = _mm512_cvttps_epi32(_mm512_mul_ps(vp, scale));
            let k_odd = _mm512_test_epi32_mask(k, _mm512_set1_epi32(1));
            _mm512_mask_blend_ps(k_odd, vs, _mm512_mul_ps(_mm512_sub_ps(v1, va), vs))
        }
        WT_SHAPER_ARCH => _mm512_mul_ps(
            sin_turns16_avx512(_mm512_mul_ps(vp, _mm512_set1_ps(0.5))),
            vs,
        ),
        WT_SHAPER_PEAK => {
            let p2 = _mm512_add_ps(vp, vp);
            _mm512_mul_ps(
                _mm512_min_ps(p2, _mm512_sub_ps(_mm512_set1_ps(2.0), p2)),
                vs,
            )
        }
        WT_SHAPER_FALL => _mm512_mul_ps(_mm512_sub_ps(v1, vp), vs),
        WT_SHAPER_WRAP => {
            let t = _mm512_mask_blend_ps(
                _mm512_cmp_ps_mask::<_CMP_GE_OQ>(vp, _mm512_set1_ps(0.5)),
                _mm512_sub_ps(vs, va),
                _mm512_add_ps(vs, va),
            );
            let v2 = _mm512_set1_ps(2.0);
            let t = _mm512_mask_blend_ps(
                _mm512_cmp_ps_mask::<_CMP_LT_OQ>(t, _mm512_set1_ps(-1.0)),
                t,
                _mm512_add_ps(t, v2),
            );
            _mm512_mask_blend_ps(
                _mm512_cmp_ps_mask::<_CMP_GT_OQ>(t, v1),
                t,
                _mm512_sub_ps(t, v2),
            )
        }
        _ => vs,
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
    step_p_inc: f64,
    scale: f32,
    gain0: f32,
    gain_step: f32,
    w1: WtWarpSpec,
    w2: WtWarpSpec,
    modp: WtModParams<'_>,
    quad: Option<WtQuadParams<'_>>,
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
    let mut v_idx = v_lane;
    let v_idx_step = _mm256_set1_ps(8.0);
    let mut v_morph = _mm256_fmadd_ps(_mm256_set1_ps(morph_step), v_lane, _mm256_set1_ps(morph0));
    let mut v_gain = _mm256_fmadd_ps(_mm256_set1_ps(gain_step), v_lane, _mm256_set1_ps(gain0));
    let (v_w1a0, v_w1as) = (_mm256_set1_ps(w1.amount0), _mm256_set1_ps(w1.amount_step));
    let (v_w2a0, v_w2as) = (_mm256_set1_ps(w2.amount0), _mm256_set1_ps(w2.amount_step));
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
    let nonlinear = is_nonlinear_wt_shaper(w1.shaper) || is_nonlinear_wt_shaper(w2.shaper);
    let (v_start, v_step, v_half_ddp, v_one, v_eight) = (
        _mm256_set1_pd(start_p),
        _mm256_set1_pd(step_p),
        _mm256_set1_pd(step_p_inc * 0.5),
        _mm256_set1_pd(1.0),
        _mm256_set1_pd(8.0),
    );
    let has_accel = step_p_inc != 0.0;
    let (mut v_lo, mut v_hi) = (
        _mm256_setr_pd(0.0, 1.0, 2.0, 3.0),
        _mm256_setr_pd(4.0, 5.0, 6.0, 7.0),
    );
    // Optional SSB quadrature phasor state (complex rotation `z *= dz` when pitch is constant).
    let (mut v_ssb_re, mut v_ssb_im, v_ssb_dre, v_ssb_dim, v_ssb_start, v_ssb_step, v_ssb_hddp) =
        if let Some(qp) = quad {
            let mut re = [0.0f32; 8];
            let mut im = [0.0f32; 8];
            if qp.ssb_step_inc == 0.0 {
                for k in 0..8 {
                    let (s, c) =
                        (std::f64::consts::TAU * (qp.ssb_start + qp.ssb_step * k as f64)).sin_cos();
                    re[k] = c as f32;
                    im[k] = s as f32;
                }
            }
            let (ds, dc) = (std::f64::consts::TAU * (qp.ssb_step * 8.0)).sin_cos();
            (
                unsafe { std::mem::transmute::<[f32; 8], __m256>(re) },
                unsafe { std::mem::transmute::<[f32; 8], __m256>(im) },
                _mm256_set1_ps(dc as f32),
                _mm256_set1_ps(ds as f32),
                _mm256_set1_pd(qp.ssb_start),
                _mm256_set1_pd(qp.ssb_step),
                _mm256_set1_pd(qp.ssb_step_inc * 0.5),
            )
        } else {
            let z = _mm256_setzero_ps();
            let zd = _mm256_setzero_pd();
            (z, z, z, z, zd, zd, zd)
        };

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
        let vm = if modp.kind != WT_MOD_OFF && modp.kind != WT_MOD_FM_BY {
            let mut mp_arr = [0.0f32; 8];
            for slot in &mut mp_arr {
                *slot = cur_mp as f32;
                let rp = cur_mp + cur_ms;
                cur_mp = rp - rp.floor();
                cur_ms += modp.mod_step_inc;
            }
            unsafe { eval_mod_wave8_avx2(modp.wave_table, std::mem::transmute(mp_arr)) }
        } else if modp.kind == WT_MOD_OFF {
            let rp = cur_mp + cur_ms * 8.0 + modp.mod_step_inc * 28.0;
            cur_mp = rp - rp.floor();
            cur_ms += modp.mod_step_inc * 8.0;
            _mm256_setzero_ps()
        } else {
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
            if modp.kind != WT_MOD_FM_BY {
                cur_hz += modp.hz_step * 8.0;
            }
            let vo = _mm256_set1_pd(cur_off);
            (vo, vo)
        };
        let mut r0 = _mm256_add_pd(_mm256_fmadd_pd(v_step, v_lo, v_start), off_lo);
        let mut r1 = _mm256_add_pd(_mm256_fmadd_pd(v_step, v_hi, v_start), off_hi);
        if has_accel {
            r0 = _mm256_fmadd_pd(
                v_half_ddp,
                _mm256_mul_pd(v_lo, _mm256_sub_pd(v_lo, v_one)),
                r0,
            );
            r1 = _mm256_fmadd_pd(
                v_half_ddp,
                _mm256_mul_pd(v_hi, _mm256_sub_pd(v_hi, v_one)),
                r1,
            );
        }
        if modp.kind == WT_MOD_PM {
            let pm = _mm256_mul_ps(v_a, vm);
            r0 = _mm256_add_pd(r0, _mm256_cvtps_pd(_mm256_extractf128_ps::<0>(pm)));
            r1 = _mm256_add_pd(r1, _mm256_cvtps_pd(_mm256_extractf128_ps::<1>(pm)));
        }
        let vp = _mm256_insertf128_ps::<1>(
            _mm256_castps128_ps256(_mm256_cvtpd_ps(_mm256_sub_pd(r0, _mm256_floor_pd(r0)))),
            _mm256_cvtpd_ps(_mm256_sub_pd(r1, _mm256_floor_pd(r1))),
        );
        // Compute warp amounts directly from exact integer sample index `v_idx` so long
        // ramps never accumulate chunk-addition drift across 16x sync wrap boundaries.
        let v_w1a = _mm256_add_ps(v_w1a0, _mm256_mul_ps(v_w1as, v_idx));
        let v_w2a = _mm256_add_ps(v_w2a0, _mm256_mul_ps(v_w2as, v_idx));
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
        if let Some(qp) = quad {
            let mut qu = unsafe {
                eval_wt_level8::<HAS_MORPH>(
                    qp.q00.as_ptr(),
                    qp.q10.as_ptr(),
                    len0_f,
                    mask0,
                    vq,
                    v_morph,
                )
            };
            if HAS_BLEND {
                let qa1 = unsafe {
                    eval_wt_level8::<HAS_MORPH>(
                        qp.q01.as_ptr(),
                        qp.q11.as_ptr(),
                        len1_f,
                        mask1,
                        vq,
                        v_morph,
                    )
                };
                qu = _mm256_fmadd_ps(v_blend, _mm256_sub_ps(qa1, qu), qu);
            }
            if qp.ssb_step_inc == 0.0 {
                u = _mm256_fnmadd_ps(qu, v_ssb_im, _mm256_mul_ps(u, v_ssb_re));
                let n_re =
                    _mm256_fnmadd_ps(v_ssb_im, v_ssb_dim, _mm256_mul_ps(v_ssb_re, v_ssb_dre));
                let n_im = _mm256_fmadd_ps(v_ssb_re, v_ssb_dim, _mm256_mul_ps(v_ssb_im, v_ssb_dre));
                let mag2 = _mm256_fmadd_ps(n_re, n_re, _mm256_mul_ps(n_im, n_im));
                let inv_r = _mm256_fnmadd_ps(_mm256_set1_ps(0.5), mag2, _mm256_set1_ps(1.5));
                v_ssb_re = _mm256_mul_ps(n_re, inv_r);
                v_ssb_im = _mm256_mul_ps(n_im, inv_r);
            } else {
                let sb0 = _mm256_fmadd_pd(
                    v_ssb_hddp,
                    _mm256_mul_pd(v_lo, _mm256_sub_pd(v_lo, v_one)),
                    _mm256_fmadd_pd(v_ssb_step, v_lo, v_ssb_start),
                );
                let sb1 = _mm256_fmadd_pd(
                    v_ssb_hddp,
                    _mm256_mul_pd(v_hi, _mm256_sub_pd(v_hi, v_one)),
                    _mm256_fmadd_pd(v_ssb_step, v_hi, v_ssb_start),
                );
                let v_sb = _mm256_insertf128_ps::<1>(
                    _mm256_castps128_ps256(_mm256_cvtpd_ps(_mm256_sub_pd(
                        sb0,
                        _mm256_floor_pd(sb0),
                    ))),
                    _mm256_cvtpd_ps(_mm256_sub_pd(sb1, _mm256_floor_pd(sb1))),
                );
                let v_sin = sin_turns8_avx2(v_sb);
                let v_cos = sin_turns8_avx2(_mm256_add_ps(v_sb, _mm256_set1_ps(0.25)));
                u = _mm256_fnmadd_ps(qu, v_sin, _mm256_mul_ps(u, v_cos));
            }
        }
        v_lo = _mm256_add_pd(v_lo, v_eight);
        v_hi = _mm256_add_pd(v_hi, v_eight);

        let mut vs = if nonlinear {
            _mm256_mul_ps(u, v_scale)
        } else {
            _mm256_mul_ps(u, _mm256_mul_ps(v_scale, v_gain))
        };
        if w1.shaper != WT_SHAPER_OFF {
            vs = shape8_avx2(w1.shaper, w1.param, vp, v_w1a, vs);
        }
        if w2.shaper != WT_SHAPER_OFF {
            vs = shape8_avx2(w2.shaper, w2.param, vp, v_w2a, vs);
        }
        if nonlinear {
            vs = _mm256_mul_ps(vs, v_gain);
        }
        let s_arr: [f32; 8] = unsafe { std::mem::transmute(vs) };
        cur_last = s_arr[7];
        vs = match modp.kind {
            WT_MOD_FM_BY => {
                let a_arr: [f32; 8] = unsafe { std::mem::transmute(v_a) };
                let mut mp_arr = [0.0f32; 8];
                for k in 0..8 {
                    mp_arr[k] = cur_mp as f32;
                    let by = 2.0 * cur_hz * f64::from(a_arr[k]) * f64::from(s_arr[k]);
                    let rp = cur_mp + cur_ms + by;
                    if rp.is_finite() {
                        cur_mp = rp - rp.floor();
                    }
                    cur_ms += modp.mod_step_inc;
                    cur_hz += modp.hz_step;
                }
                let vm_by =
                    unsafe { eval_mod_wave8_avx2(modp.wave_table, std::mem::transmute(mp_arr)) };
                _mm256_mul_ps(v_gain, vm_by)
            }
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
        v_idx = _mm256_add_ps(v_idx, v_idx_step);
        v_morph = _mm256_add_ps(v_morph, _mm256_set1_ps(morph_step * 8.0));
        v_gain = _mm256_add_ps(v_gain, _mm256_set1_ps(gain_step * 8.0));
        v_ma = _mm256_add_ps(v_ma, _mm256_set1_ps(modp.amount_step * 8.0));
    }
    *mod_phase = cur_mp;
    *offset = cur_off;
    *last = cur_last;
    if !rem.is_empty() {
        let done = chunks8.len() * 8;
        let df = done as f64;
        let rem_start = start_p + step_p * df + 0.5 * step_p_inc * df * (df - 1.0);
        let rem_step = step_p + step_p_inc * df;
        let fd = done as f32;
        let rem_quad = quad.map(|qp| {
            let rs = qp.ssb_start + qp.ssb_step * df + 0.5 * qp.ssb_step_inc * df * (df - 1.0);
            WtQuadParams {
                ssb_start: rs - rs.floor(),
                ssb_step: qp.ssb_step + qp.ssb_step_inc * df,
                ..qp
            }
        });
        wavetable_warped_mod_scalar(
            s00,
            s01,
            s10,
            s11,
            morph0 + morph_step * fd,
            morph_step,
            blend,
            rem_start - rem_start.floor(),
            rem_step,
            step_p_inc,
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
            rem_quad,
            HAS_FIR.then_some((fa, fc)),
            mod_phase,
            offset,
            tail,
            last,
            rem,
        );
    }
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx512f,avx512vl,avx512dq,avx512bw,avx512vbmi,avx2,fma")]
#[allow(clippy::too_many_arguments)]
unsafe fn wt_warped_mod_loop_avx512<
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
    step_p_inc: f64,
    scale: f32,
    gain0: f32,
    gain_step: f32,
    w1: WtWarpSpec,
    w2: WtWarpSpec,
    modp: WtModParams<'_>,
    quad: Option<WtQuadParams<'_>>,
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
    let v_lane = _mm512_setr_ps(
        0.0, 1.0, 2.0, 3.0, 4.0, 5.0, 6.0, 7.0, 8.0, 9.0, 10.0, 11.0, 12.0, 13.0, 14.0, 15.0,
    );
    let mut v_idx = v_lane;
    let v_idx_step = _mm512_set1_ps(16.0);
    let mut v_morph = _mm512_fmadd_ps(_mm512_set1_ps(morph_step), v_lane, _mm512_set1_ps(morph0));
    let mut v_gain = _mm512_fmadd_ps(_mm512_set1_ps(gain_step), v_lane, _mm512_set1_ps(gain0));
    let (v_w1a0, v_w1as) = (_mm512_set1_ps(w1.amount0), _mm512_set1_ps(w1.amount_step));
    let (v_w2a0, v_w2as) = (_mm512_set1_ps(w2.amount0), _mm512_set1_ps(w2.amount_step));
    let mut v_ma = _mm512_fmadd_ps(
        _mm512_set1_ps(modp.amount_step),
        v_lane,
        _mm512_set1_ps(modp.amount0),
    );
    let (v_scale, v_blend) = (_mm512_set1_ps(scale), _mm512_set1_ps(blend));
    let (v_fa, v_fc, v_center) = (
        _mm512_set1_ps(fa),
        _mm512_set1_ps(fc),
        _mm512_set1_ps(1.0 - 2.0 * (fa + fc)),
    );
    let nonlinear = is_nonlinear_wt_shaper(w1.shaper) || is_nonlinear_wt_shaper(w2.shaper);
    let (v_start, v_step, v_half_ddp, v_one, v_sixteen) = (
        _mm512_set1_pd(start_p),
        _mm512_set1_pd(step_p),
        _mm512_set1_pd(step_p_inc * 0.5),
        _mm512_set1_pd(1.0),
        _mm512_set1_pd(16.0),
    );
    let has_accel = step_p_inc != 0.0;
    let mut v_lo = _mm512_setr_pd(0.0, 1.0, 2.0, 3.0, 4.0, 5.0, 6.0, 7.0);
    let mut v_hi = _mm512_setr_pd(8.0, 9.0, 10.0, 11.0, 12.0, 13.0, 14.0, 15.0);
    let v_lo_idx = _mm512_setr_epi32(0, 0, 1, 1, 2, 2, 3, 3, 4, 4, 5, 5, 6, 6, 7, 7);
    let v_hi_idx = _mm512_setr_epi32(8, 8, 9, 9, 10, 10, 11, 11, 12, 12, 13, 13, 14, 14, 15, 15);

    let (mut v_ssb_re, mut v_ssb_im, v_ssb_dre, v_ssb_dim, v_ssb_start, v_ssb_step, v_ssb_hddp) =
        if let Some(qp) = quad {
            let mut re = [0.0f32; 16];
            let mut im = [0.0f32; 16];
            if qp.ssb_step_inc == 0.0 {
                for k in 0..16 {
                    let (s, c) =
                        (std::f64::consts::TAU * (qp.ssb_start + qp.ssb_step * k as f64)).sin_cos();
                    re[k] = c as f32;
                    im[k] = s as f32;
                }
            }
            let (ds, dc) = (std::f64::consts::TAU * (qp.ssb_step * 16.0)).sin_cos();
            (
                unsafe { std::mem::transmute::<[f32; 16], __m512>(re) },
                unsafe { std::mem::transmute::<[f32; 16], __m512>(im) },
                _mm512_set1_ps(dc as f32),
                _mm512_set1_ps(ds as f32),
                _mm512_set1_pd(qp.ssb_start),
                _mm512_set1_pd(qp.ssb_step),
                _mm512_set1_pd(qp.ssb_step_inc * 0.5),
            )
        } else {
            let z = _mm512_setzero_ps();
            let zd = _mm512_setzero_pd();
            (z, z, z, z, zd, zd, zd)
        };

    let (mut cur_mp, mut cur_off, mut cur_ms, mut cur_hz) =
        (*mod_phase, *offset, modp.mod_step0, modp.hz0);
    let mut cur_last = *last;
    let mut fir_buf = [0.0f32; 20];

    let (chunks16, rem) = out.as_chunks_mut::<16>();
    for dst16 in chunks16.iter_mut() {
        let v_a = _mm512_min_ps(
            _mm512_max_ps(v_ma, _mm512_setzero_ps()),
            _mm512_set1_ps(1.0),
        );
        let vm = if modp.kind != WT_MOD_OFF && modp.kind != WT_MOD_FM_BY {
            let mut mp_arr = [0.0f32; 16];
            for slot in &mut mp_arr {
                *slot = cur_mp as f32;
                let rp = cur_mp + cur_ms;
                cur_mp = rp - rp.floor();
                cur_ms += modp.mod_step_inc;
            }
            unsafe { eval_mod_wave16_avx512(modp.wave_table, std::mem::transmute(mp_arr)) }
        } else if modp.kind == WT_MOD_OFF {
            let rp = cur_mp + cur_ms * 16.0 + modp.mod_step_inc * 120.0;
            cur_mp = rp - rp.floor();
            cur_ms += modp.mod_step_inc * 16.0;
            _mm512_setzero_ps()
        } else {
            _mm512_setzero_ps()
        };
        let (off_lo, off_hi) = if modp.kind == WT_MOD_FM {
            let (m_arr, a_arr): ([f32; 16], [f32; 16]) =
                unsafe { (std::mem::transmute(vm), std::mem::transmute(v_a)) };
            let mut off_arr = [0.0f64; 16];
            for k in 0..16 {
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
                    _mm512_loadu_pd(off_arr.as_ptr()),
                    _mm512_loadu_pd(off_arr.as_ptr().add(8)),
                )
            }
        } else {
            if modp.kind != WT_MOD_FM_BY {
                cur_hz += modp.hz_step * 16.0;
            }
            let vo = _mm512_set1_pd(cur_off);
            (vo, vo)
        };
        let mut r0 = _mm512_add_pd(_mm512_fmadd_pd(v_step, v_lo, v_start), off_lo);
        let mut r1 = _mm512_add_pd(_mm512_fmadd_pd(v_step, v_hi, v_start), off_hi);
        if has_accel {
            r0 = _mm512_fmadd_pd(
                v_half_ddp,
                _mm512_mul_pd(v_lo, _mm512_sub_pd(v_lo, v_one)),
                r0,
            );
            r1 = _mm512_fmadd_pd(
                v_half_ddp,
                _mm512_mul_pd(v_hi, _mm512_sub_pd(v_hi, v_one)),
                r1,
            );
        }
        if modp.kind == WT_MOD_PM {
            let pm = _mm512_mul_ps(v_a, vm);
            r0 = _mm512_add_pd(r0, _mm512_cvtps_pd(_mm512_castps512_ps256(pm)));
            r1 = _mm512_add_pd(r1, _mm512_cvtps_pd(_mm512_extractf32x8_ps::<1>(pm)));
        }
        let f0 = _mm512_cvtpd_ps(_mm512_sub_pd(r0, _mm512_roundscale_pd::<0x09>(r0)));
        let f1 = _mm512_cvtpd_ps(_mm512_sub_pd(r1, _mm512_roundscale_pd::<0x09>(r1)));
        let vp = _mm512_insertf32x8::<1>(_mm512_castps256_ps512(f0), f1);
        let v_w1a = _mm512_add_ps(v_w1a0, _mm512_mul_ps(v_w1as, v_idx));
        let v_w2a = _mm512_add_ps(v_w2a0, _mm512_mul_ps(v_w2as, v_idx));
        let vwarped = warp16_avx512(
            w2.shape,
            w2.reach,
            warp16_avx512(w1.shape, w1.reach, vp, v_w1a),
            v_w2a,
        );
        let vq = if modp.kind == WT_MOD_PM_POST {
            let rq = _mm512_fmadd_ps(v_a, vm, vwarped);
            _mm512_sub_ps(rq, _mm512_roundscale_ps::<0x09>(rq))
        } else {
            vwarped
        };
        let mut u = unsafe { eval_wt_level16::<HAS_MORPH>(p00, p10, len0_f, mask0, vq, v_morph) };
        if HAS_BLEND {
            let a1 = unsafe { eval_wt_level16::<HAS_MORPH>(p01, p11, len1_f, mask1, vq, v_morph) };
            u = _mm512_fmadd_ps(v_blend, _mm512_sub_ps(a1, u), u);
        }
        if let Some(qp) = quad {
            let mut qu = unsafe {
                eval_wt_level16::<HAS_MORPH>(
                    qp.q00.as_ptr(),
                    qp.q10.as_ptr(),
                    len0_f,
                    mask0,
                    vq,
                    v_morph,
                )
            };
            if HAS_BLEND {
                let qa1 = unsafe {
                    eval_wt_level16::<HAS_MORPH>(
                        qp.q01.as_ptr(),
                        qp.q11.as_ptr(),
                        len1_f,
                        mask1,
                        vq,
                        v_morph,
                    )
                };
                qu = _mm512_fmadd_ps(v_blend, _mm512_sub_ps(qa1, qu), qu);
            }
            if qp.ssb_step_inc == 0.0 {
                u = _mm512_fnmadd_ps(qu, v_ssb_im, _mm512_mul_ps(u, v_ssb_re));
                let n_re =
                    _mm512_fnmadd_ps(v_ssb_im, v_ssb_dim, _mm512_mul_ps(v_ssb_re, v_ssb_dre));
                let n_im = _mm512_fmadd_ps(v_ssb_re, v_ssb_dim, _mm512_mul_ps(v_ssb_im, v_ssb_dre));
                let mag2 = _mm512_fmadd_ps(n_re, n_re, _mm512_mul_ps(n_im, n_im));
                let inv_r = _mm512_fnmadd_ps(_mm512_set1_ps(0.5), mag2, _mm512_set1_ps(1.5));
                v_ssb_re = _mm512_mul_ps(n_re, inv_r);
                v_ssb_im = _mm512_mul_ps(n_im, inv_r);
            } else {
                let sb0 = _mm512_fmadd_pd(
                    v_ssb_hddp,
                    _mm512_mul_pd(v_lo, _mm512_sub_pd(v_lo, v_one)),
                    _mm512_fmadd_pd(v_ssb_step, v_lo, v_ssb_start),
                );
                let sb1 = _mm512_fmadd_pd(
                    v_ssb_hddp,
                    _mm512_mul_pd(v_hi, _mm512_sub_pd(v_hi, v_one)),
                    _mm512_fmadd_pd(v_ssb_step, v_hi, v_ssb_start),
                );
                let sbf0 = _mm512_cvtpd_ps(_mm512_sub_pd(sb0, _mm512_roundscale_pd::<0x09>(sb0)));
                let sbf1 = _mm512_cvtpd_ps(_mm512_sub_pd(sb1, _mm512_roundscale_pd::<0x09>(sb1)));
                let v_sb = _mm512_insertf32x8::<1>(_mm512_castps256_ps512(sbf0), sbf1);
                let v_sin = sin_turns16_avx512(v_sb);
                let v_cos = sin_turns16_avx512(_mm512_add_ps(v_sb, _mm512_set1_ps(0.25)));
                u = _mm512_fnmadd_ps(qu, v_sin, _mm512_mul_ps(u, v_cos));
            }
        }
        v_lo = _mm512_add_pd(v_lo, v_sixteen);
        v_hi = _mm512_add_pd(v_hi, v_sixteen);

        let mut vs = if nonlinear {
            _mm512_mul_ps(u, v_scale)
        } else {
            _mm512_mul_ps(u, _mm512_mul_ps(v_scale, v_gain))
        };
        if w1.shaper != WT_SHAPER_OFF {
            vs = shape16_avx512(w1.shaper, w1.param, vp, v_w1a, vs);
        }
        if w2.shaper != WT_SHAPER_OFF {
            vs = shape16_avx512(w2.shaper, w2.param, vp, v_w2a, vs);
        }
        if nonlinear {
            vs = _mm512_mul_ps(vs, v_gain);
        }
        let s_arr: [f32; 16] = unsafe { std::mem::transmute(vs) };
        cur_last = s_arr[15];
        vs = match modp.kind {
            WT_MOD_FM_BY => {
                let a_arr: [f32; 16] = unsafe { std::mem::transmute(v_a) };
                let mut mp_arr = [0.0f32; 16];
                for k in 0..16 {
                    mp_arr[k] = cur_mp as f32;
                    let by = 2.0 * cur_hz * f64::from(a_arr[k]) * f64::from(s_arr[k]);
                    let rp = cur_mp + cur_ms + by;
                    if rp.is_finite() {
                        cur_mp = rp - rp.floor();
                    }
                    cur_ms += modp.mod_step_inc;
                    cur_hz += modp.hz_step;
                }
                let vm_by =
                    unsafe { eval_mod_wave16_avx512(modp.wave_table, std::mem::transmute(mp_arr)) };
                _mm512_mul_ps(v_gain, vm_by)
            }
            WT_MOD_RING => _mm512_mul_ps(
                vs,
                _mm512_fmadd_ps(
                    _mm512_mul_ps(_mm512_set1_ps(WT_RING_DEPTH), v_a),
                    vm,
                    _mm512_sub_ps(_mm512_set1_ps(1.0), v_a),
                ),
            ),
            WT_MOD_MIX => _mm512_fmadd_ps(
                _mm512_mul_ps(_mm512_set1_ps(2.0), _mm512_mul_ps(v_a, v_gain)),
                vm,
                vs,
            ),
            WT_MOD_BLEND => _mm512_fmadd_ps(_mm512_sub_ps(_mm512_mul_ps(v_gain, vm), vs), v_a, vs),
            _ => vs,
        };
        let vy = if HAS_FIR {
            unsafe { apply_fir16_avx512(vs, v_fa, v_fc, v_center, tail, &mut fir_buf) }
        } else {
            vs
        };
        unsafe { store_stereo16_avx512(vy, v_lo_idx, v_hi_idx, dst16) };
        v_idx = _mm512_add_ps(v_idx, v_idx_step);
        v_morph = _mm512_add_ps(v_morph, _mm512_set1_ps(morph_step * 16.0));
        v_gain = _mm512_add_ps(v_gain, _mm512_set1_ps(gain_step * 16.0));
        v_ma = _mm512_add_ps(v_ma, _mm512_set1_ps(modp.amount_step * 16.0));
    }
    *mod_phase = cur_mp;
    *offset = cur_off;
    *last = cur_last;
    if !rem.is_empty() {
        let done = chunks16.len() * 16;
        let df = done as f64;
        let rem_start = start_p + step_p * df + 0.5 * step_p_inc * df * (df - 1.0);
        let rem_step = step_p + step_p_inc * df;
        let fd = done as f32;
        let rem_quad = quad.map(|qp| {
            let rs = qp.ssb_start + qp.ssb_step * df + 0.5 * qp.ssb_step_inc * df * (df - 1.0);
            WtQuadParams {
                ssb_start: rs - rs.floor(),
                ssb_step: qp.ssb_step + qp.ssb_step_inc * df,
                ..qp
            }
        });
        unsafe {
            wt_warped_mod_loop_avx2::<HAS_MORPH, HAS_BLEND, HAS_FIR>(
                s00,
                s01,
                s10,
                s11,
                morph0 + morph_step * fd,
                morph_step,
                blend,
                rem_start - rem_start.floor(),
                rem_step,
                step_p_inc,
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
                rem_quad,
                fa,
                fc,
                mod_phase,
                offset,
                tail,
                last,
                rem,
            );
        }
    }
}

#[inline]
fn read_morphed_scalar(s0: &[i16], s1: &[i16], morph: f32, q: f32) -> f32 {
    if s0.is_empty() || !q.is_finite() {
        return 0.0;
    }
    if morph != 0.0 && s1.len() != s0.len() {
        if s1.is_empty() {
            return 0.0;
        }
        let a = read_morphed_scalar(s0, s0, 0.0, q);
        let b = read_morphed_scalar(s1, s1, 0.0, q);
        return a + (b - a) * morph;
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
        WT_WARP_ARCSINE => {
            let as_p = (2.0 * p - 1.0).asin() * std::f32::consts::FRAC_1_PI + 0.5;
            (as_p - p) * a + p
        }
        WT_WARP_COSINE_ARCSINE => {
            let to = if a >= 0.5 {
                (2.0 * p - 1.0).asin() * std::f32::consts::FRAC_1_PI + 0.5
            } else {
                (1.0 - (p * std::f32::consts::PI).cos()) * 0.5
            };
            (2.0 * a - 1.0).abs() * (to - p) + p
        }
        WT_WARP_FLIP => {
            let flip = if a < 0.5 {
                p < a * 2.0
            } else {
                f64::from(p) >= f64::from(a) * 2.0 - 1.0
            };
            if flip { 1.0 - p } else { p }
        }
        WT_WARP_MIRROR => {
            let folded = if p > 0.5 { 1.0 - p } else { p };
            let width = a * f32::from_bits(0x3f51_758e) + f32::from_bits(0x3da7_913f);
            if folded < width * 0.5 {
                folded / width
            } else {
                (folded - f32::from_bits(0x3f00_0011)) / (1.0 - width) + 1.0
            }
        }
        WT_WARP_QUANTIZE => {
            let steps = 2f64.powf(f64::from((1.0 - a) * 15.0 + 1.0)) as i64 as f32;
            ((steps * p).round() / steps - 1e-5).max(0.0)
        }
        WT_WARP_SEESAW => match a {
            0.0 => p,
            1.0 => 1.0 - p,
            _ if p < 1.0 - a => p / (1.0 - a),
            _ => (1.0 - p) / a,
        },
        WT_WARP_EXP => p.powf(a * 9.0 + 1.0),
        WT_WARP_LOG => 1.0 - (1.0 - p).powf(a * 9.0 + 1.0),
        WT_WARP_LOG_EXP if a < 0.5 => 1.0 - (1.0 - p).powf((0.5 - a) * 18.0 + 1.0),
        WT_WARP_LOG_EXP => p.powf((a - 0.5) * 18.0 + 1.0),
        _ => p,
    }
}

fn shape_scalar(shaper: u8, param: u8, p: f32, a: f32, s: f32) -> f32 {
    let window = |x: f32| {
        let x = if x > 0.5 { 1.0 - x } else { x };
        if x > 0.25 {
            1.0 - (0.5 - x).powi(3) * 32.0
        } else {
            x.powi(3) * 32.0
        }
    };
    match shaper {
        WT_SHAPER_WINDOW => window(p) * s,
        WT_SHAPER_EDGES if p < 0.25 => window(p + p) * s,
        WT_SHAPER_EDGES if p > 0.75 => window(p + p - 1.0) * s,
        WT_SHAPER_EDGES => s,
        WT_SHAPER_SATURATE => ((a * a * 8.0 + 1.0) * s).clamp(-1.0, 1.0),
        WT_SHAPER_FOLD => {
            let t = (a * a * 3.75 + 0.25) * s + 0.25;
            ((t - t.round()).abs() - 0.25) * 4.0
        }
        WT_SHAPER_BLINDS if (f32::from(param) * 2.0 * p) as i32 % 2 != 0 => (1.0 - a) * s,
        WT_SHAPER_BLINDS => s,
        WT_SHAPER_ARCH => (p * std::f32::consts::PI).sin() * s,
        WT_SHAPER_PEAK => (if p < 0.5 { p + p } else { 2.0 - (p + p) }) * s,
        WT_SHAPER_FALL => (1.0 - p) * s,
        WT_SHAPER_WRAP => {
            let t = if p >= 0.5 { s + a } else { s - a };
            if t < -1.0 {
                t + 2.0
            } else if t > 1.0 {
                t - 2.0
            } else {
                t
            }
        }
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
    step_p_inc: f64,
    scale: f32,
    gain0: f32,
    gain_step: f32,
    w1: WtWarpSpec,
    w2: WtWarpSpec,
    modp: WtModParams<'_>,
    quad: Option<WtQuadParams<'_>>,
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
        let i64_f = i as f64;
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
            + step_p * i64_f
            + 0.5 * step_p_inc * i64_f * (i64_f - 1.0)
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
        let mut unscaled = if blend != 0.0 {
            a0 + (read_morphed_scalar(s01, s11, morph, q) - a0) * blend
        } else {
            a0
        };
        if let Some(qp) = quad {
            let qa0 = read_morphed_scalar(qp.q00, qp.q10, morph, q);
            let qu = if blend != 0.0 {
                qa0 + (read_morphed_scalar(qp.q01, qp.q11, morph, q) - qa0) * blend
            } else {
                qa0
            };
            let ssb =
                qp.ssb_start + qp.ssb_step * i64_f + 0.5 * qp.ssb_step_inc * i64_f * (i64_f - 1.0);
            let (sin, cos) = (std::f64::consts::TAU * ssb).sin_cos();
            unscaled = unscaled * cos as f32 - qu * sin as f32;
        }
        let s = shape_scalar(
            w2.shaper,
            w2.param,
            p,
            w2a,
            shape_scalar(w1.shaper, w1.param, p, w1a, unscaled * scale),
        ) * gain;
        cur_last = s;
        let m32 = m as f32;
        let s = match modp.kind {
            WT_MOD_FM_BY => gain * m32,
            WT_MOD_RING => s * (1.0 - a + WT_RING_DEPTH * a * m32),
            WT_MOD_MIX => s + 2.0 * a * gain * m32,
            WT_MOD_BLEND => s + (gain * m32 - s) * a,
            _ => s,
        };
        if modp.kind == WT_MOD_FM {
            let d = (modp.hz0 + modp.hz_step * i64_f) * f64::from(a) * m;
            if d != 0.0 && d.is_finite() {
                let ro = cur_off + d;
                cur_off = ro - ro.floor();
            }
        }
        let by = if modp.kind == WT_MOD_FM_BY {
            2.0 * (modp.hz0 + modp.hz_step * i64_f) * f64::from(a) * f64::from(cur_last)
        } else {
            0.0
        };
        let rp = cur_mp + modp.mod_step0 + modp.mod_step_inc * i64_f + by;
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
            0,
            0,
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
            1.5e-5,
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
            1.5e-5,
            1.0,
            0.4 / 32768.0,
            0.002 / 32768.0,
            WtWarpSpec::OFF,
            WtWarpSpec::OFF,
            WtModParams::OFF,
            None,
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
                param: 4,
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
                2.5e-5,
                1.0 / 32768.0,
                0.7,
                0.001,
                w1,
                WtWarpSpec::OFF,
                modp,
                None,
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
                2.5e-5,
                1.0 / 32768.0,
                0.7,
                0.001,
                w1,
                WtWarpSpec::OFF,
                modp,
                None,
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

    #[test]
    fn all_15_warps_10_shapers_fmby_ramped_and_ssb_match_scalar_across_avx2_and_avx512() {
        let s00: Vec<i16> = (0..256)
            .map(|i| ((std::f32::consts::TAU * i as f32 / 256.0).sin() * 22_000.0) as i16)
            .collect();
        let s01: Vec<i16> = (0..128)
            .map(|i| ((std::f32::consts::TAU * i as f32 / 128.0).sin() * 20_000.0) as i16)
            .collect();
        let s10: Vec<i16> = (0..256)
            .map(|i| ((std::f32::consts::TAU * 2.0 * i as f32 / 256.0).cos() * 21_000.0) as i16)
            .collect();
        let s11: Vec<i16> = (0..128)
            .map(|i| ((std::f32::consts::TAU * 2.0 * i as f32 / 128.0).cos() * 19_000.0) as i16)
            .collect();
        let q00: Vec<i16> = (0..256)
            .map(|i| ((std::f32::consts::TAU * i as f32 / 256.0).cos() * 22_000.0) as i16)
            .collect();
        let q01: Vec<i16> = (0..128)
            .map(|i| ((std::f32::consts::TAU * i as f32 / 128.0).cos() * 20_000.0) as i16)
            .collect();
        let q10: Vec<i16> = (0..256)
            .map(|i| ((std::f32::consts::TAU * 2.0 * i as f32 / 256.0).sin() * 21_000.0) as i16)
            .collect();
        let q11: Vec<i16> = (0..128)
            .map(|i| ((std::f32::consts::TAU * 2.0 * i as f32 / 128.0).sin() * 19_000.0) as i16)
            .collect();

        // Test every single warp shape (0..=18) in both AVX2 and AVX-512 against scalar oracle.
        for shape in 0u8..=18u8 {
            let w1 = WtWarpSpec {
                shape,
                shaper: WT_SHAPER_OFF,
                param: 0,
                reach: 0.9,
                amount0: 0.17,
                amount_step: 0.0045,
            };
            let (mut os, mut or) = (vec![[0.0f32; 2]; 139], vec![[0.0f32; 2]; 139]);
            let (mut mps, mut mpr, mut ofs, mut ofr) = (0.0, 0.0, 0.0, 0.0);
            let (mut ts, mut tr, mut ls, mut lr) = ([0.0f32; 4], [0.0f32; 4], 0.0, 0.0);
            wavetable_warped_mod_simd(
                &s00,
                &s01,
                &s10,
                &s11,
                0.25,
                0.002,
                0.3,
                0.073,
                0.0191,
                1.2e-5,
                1.0 / 32768.0,
                0.85,
                0.0005,
                w1,
                WtWarpSpec::OFF,
                WtModParams::OFF,
                None,
                None,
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
                0.25,
                0.002,
                0.3,
                0.073,
                0.0191,
                1.2e-5,
                1.0 / 32768.0,
                0.85,
                0.0005,
                w1,
                WtWarpSpec::OFF,
                WtModParams::OFF,
                None,
                None,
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
                worst < 1e-5,
                "warp shape={shape} mismatch vs scalar: {worst:e}"
            );

            // Also explicitly exercise AVX2 even on AVX-512 hosts so both tiers stay locked.
            #[cfg(target_arch = "x86_64")]
            if detect_tier() >= 2 {
                let mut oa2 = vec![[0.0f32; 2]; 139];
                let (mut mp2, mut of2, mut t2, mut l2) = (0.0, 0.0, [0.0f32; 4], 0.0);
                unsafe {
                    wt_warped_mod_loop_avx2::<true, true, false>(
                        &s00,
                        &s01,
                        &s10,
                        &s11,
                        0.25,
                        0.002,
                        0.3,
                        0.073,
                        0.0191,
                        1.2e-5,
                        1.0 / 32768.0,
                        0.85,
                        0.0005,
                        w1,
                        WtWarpSpec::OFF,
                        WtModParams::OFF,
                        None,
                        0.0,
                        0.0,
                        &mut mp2,
                        &mut of2,
                        &mut t2,
                        &mut l2,
                        &mut oa2,
                    );
                }
                let worst_avx2 = oa2
                    .iter()
                    .flatten()
                    .zip(or.iter().flatten())
                    .map(|(a, b)| (a - b).abs())
                    .fold(0.0f32, f32::max);
                assert!(
                    worst_avx2 < 1e-5,
                    "warp shape={shape} avx2 mismatch vs scalar: {worst_avx2:e}"
                );
            }
        }

        // Test every single shaper (0..=9), including nonlinear Fold/Wrap/Saturate and Blinds(5)/Edges.
        for shaper in 0u8..=9u8 {
            let w1 = WtWarpSpec {
                shape: WT_WARP_OFF,
                shaper,
                param: 5,
                reach: 0.0,
                amount0: 0.23,
                amount_step: 0.004,
            };
            let (mut os, mut or) = (vec![[0.0f32; 2]; 139], vec![[0.0f32; 2]; 139]);
            let (mut mps, mut mpr, mut ofs, mut ofr) = (0.0, 0.0, 0.0, 0.0);
            let (mut ts, mut tr, mut ls, mut lr) = ([0.0f32; 4], [0.0f32; 4], 0.0, 0.0);
            wavetable_warped_mod_simd(
                &s00,
                &s01,
                &s10,
                &s11,
                0.15,
                0.002,
                0.25,
                0.091,
                0.0173,
                -0.8e-5,
                1.0 / 32768.0,
                0.75,
                0.001,
                w1,
                WtWarpSpec::OFF,
                WtModParams::OFF,
                None,
                None,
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
                0.15,
                0.002,
                0.25,
                0.091,
                0.0173,
                -0.8e-5,
                1.0 / 32768.0,
                0.75,
                0.001,
                w1,
                WtWarpSpec::OFF,
                WtModParams::OFF,
                None,
                None,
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
                worst < 1e-5,
                "shaper={shaper} mismatch vs scalar: {worst:e}"
            );
        }

        // Test WT_MOD_FM_BY + SSB quadrature (both constant-pitch phasor rotation AND ramped pitch).
        for (ssb_inc, kind) in [(0.0, WT_MOD_FM_BY), (0.0, WT_MOD_OFF), (2.0e-5, WT_MOD_PM)] {
            let qp = WtQuadParams {
                q00: &q00,
                q01: &q01,
                q10: &q10,
                q11: &q11,
                ssb_start: 0.19,
                ssb_step: 0.0073,
                ssb_step_inc: ssb_inc,
            };
            let modp = WtModParams {
                kind,
                amount0: 0.35,
                amount_step: 0.001,
                mod_step0: 0.011,
                mod_step_inc: 1e-5,
                hz0: 0.018,
                hz_step: 5e-6,
                wave_table: None,
            };
            let (mut os, mut or) = (vec![[0.0f32; 2]; 259], vec![[0.0f32; 2]; 259]);
            let (mut mps, mut mpr, mut ofs, mut ofr) = (0.12, 0.12, 0.05, 0.05);
            let (mut ts, mut tr, mut ls, mut lr) = ([0.0f32; 4], [0.0f32; 4], 0.0, 0.0);
            wavetable_warped_mod_simd(
                &s00,
                &s01,
                &s10,
                &s11,
                0.2,
                0.001,
                0.35,
                0.05,
                0.015,
                ssb_inc,
                1.0 / 32768.0,
                0.8,
                0.0005,
                WtWarpSpec {
                    shape: WT_WARP_EXP,
                    shaper: WT_SHAPER_EDGES,
                    param: 0,
                    reach: 0.0,
                    amount0: 0.4,
                    amount_step: 0.001,
                },
                WtWarpSpec::OFF,
                modp,
                Some(qp),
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
                0.001,
                0.35,
                0.05,
                0.015,
                ssb_inc,
                1.0 / 32768.0,
                0.8,
                0.0005,
                WtWarpSpec {
                    shape: WT_WARP_EXP,
                    shaper: WT_SHAPER_EDGES,
                    param: 0,
                    reach: 0.0,
                    amount0: 0.4,
                    amount_step: 0.001,
                },
                WtWarpSpec::OFF,
                modp,
                Some(qp),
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
                worst < 1e-5,
                "quad/fmby (ssb_inc={ssb_inc}, kind={kind}) mismatch: {worst:e}"
            );
            assert!((mps - mpr).abs() < 1e-6, "mod_phase drift: {mps} vs {mpr}");
        }
    }

    #[test]
    fn lagrange_ramp_checks_fused_positions_at_last_tap() {
        let window = std::array::from_fn::<_, 101, _>(|i| [i as f32; 2]);
        // k=127 rounds to 99 with FMA and just below 99 without it.
        let span = CubicSpan {
            base: 0.1,
            lo: 0.,
            start: 120,
            step: 0.7,
            per_frame: 0.0012498437695288096,
            ramp_frames: 128,
        };
        for (len, count) in [(101, 8), (100, 6)] {
            for render in [
                CubicSpan::render::<true, true>,
                CubicSpan::render::<true, false>,
                CubicSpan::render::<false, false>,
            ] {
                let mut out = [[f32::NAN; 2]; 8];
                assert_eq!(render(span, &window[..len], &mut out), count);
                assert!(out[..count].iter().flatten().all(|x| x.is_finite()));
                assert!(out[count..].iter().flatten().all(|x| x.is_nan()));
                if count == 8 {
                    assert_eq!(out[7], [99.0; 2]);
                }
            }
        }
    }

    #[test]
    fn lagrange_stereo_matches_f64_basis_through_unity_and_ramp_end() {
        let win: Vec<_> = (0..320)
            .map(|i| [(i as f32 * 2.61).sin(), (i as f32 * 1.67).cos()])
            .collect();
        for (step, inc) in [(1.4983, 0.0), (0.55, 0.011), (1.62, -0.013)] {
            let mut out = [[0.0; 2]; 139];
            let got = lagrange_stereo_fast(&win, &mut out, 2.4, 0, 10, step, (inc, 75));
            assert_eq!(got, out.len());
            let check = |audio: &[[f32; 2]]| {
                let mut x = 2.4;
                for k in 0..audio.len() + 10 {
                    if k >= 10 {
                        let b = x as usize;
                        let t = x - b as f64;
                        let weights = [
                            -t * (t - 1.0) * (t - 2.0) / 6.0,
                            (t + 1.0) * (t - 1.0) * (t - 2.0) / 2.0,
                            -(t + 1.0) * t * (t - 2.0) / 2.0,
                            (t + 1.0) * t * (t - 1.0) / 6.0,
                        ];
                        let taps = &win[b - 1..b + 3];
                        for ch in 0..2 {
                            let expected: f64 = taps
                                .iter()
                                .zip(weights)
                                .map(|(y, w)| f64::from(y[ch]) * w)
                                .sum();
                            let actual = audio[k - 10][ch];
                            assert!((f64::from(actual) - expected).abs() < 1e-6, "k={k} x={x}");
                        }
                    }
                    x += step + inc * k.min(75) as f64;
                }
            };
            check(&out);
            #[cfg(target_arch = "x86_64")]
            if has_avx512() {
                out.fill([f32::NAN; 2]);
                let span = CubicSpan {
                    base: 2.4,
                    lo: 0.,
                    start: 10,
                    step,
                    per_frame: inc,
                    ramp_frames: 75,
                };
                assert_eq!(span.render::<true, false>(&win, &mut out), out.len());
                check(&out);
            }
        }
    }

    #[test]
    fn hermite_const_and_ramped_avx2_avx512_match_scalar() {
        let win: Vec<[f32; 2]> = (0..512)
            .map(|i| {
                let x = i as f32 * 0.13;
                [x.sin() * 0.8 + (x * 2.3).cos() * 0.2, (x * 1.1).cos() * 0.7]
            })
            .collect();
        // Constant step, odd length 139
        let mut out_fast = vec![[0.0f32; 2]; 139];
        let got = hermite_const_stereo_fast(&win, &mut out_fast, 3.25, 0, 0, 0.731);
        assert_eq!(got, 139);
        for (i, &actual) in out_fast.iter().enumerate() {
            let pos = 3.25 + 0.731 * i as f64;
            let b = pos.floor() as usize;
            let t = (pos - b as f64) as f32;
            let expected =
                cubic_stereo_scalar::<false>(win[b - 1], win[b], win[b + 1], win[b + 2], t);
            let err = (actual[0] - expected[0])
                .abs()
                .max((actual[1] - expected[1]).abs());
            assert!(err < 1e-6, "hermite_const mismatch at {i}: {err:e}");
        }

        // Ramped step crossing ramp_frames boundary (k=10..149 with ramp_frames=75)
        let mut out_ramped = vec![[0.0f32; 2]; 139];
        let (base_minus_lo, first_step, per_frame, ramp_frames, start_k) =
            (2.4, 0.55, 0.004, 75u64, 10u64);
        let got_r = hermite_ramped_stereo_fast(
            &win,
            &mut out_ramped,
            base_minus_lo,
            first_step,
            per_frame,
            ramp_frames,
            start_k,
        );
        assert_eq!(got_r, 139);
        #[cfg(target_arch = "x86_64")]
        let mut out_avx2 = vec![[f32::NAN; 2]; 139];
        #[cfg(target_arch = "x86_64")]
        if detect_tier() >= 2 {
            let span = CubicSpan {
                base: base_minus_lo,
                lo: 0.,
                start: start_k,
                step: first_step,
                per_frame,
                ramp_frames,
            };
            let filled = span.render::<false, false>(&win, &mut out_avx2);
            assert_eq!(filled, out_avx2.len());
        }
        for (i, &actual) in out_ramped.iter().enumerate() {
            let k = start_k + i as u64;
            let r = k.min(ramp_frames) as f64;
            let held = k.saturating_sub(ramp_frames) as f64;
            let pos = base_minus_lo
                + first_step * k as f64
                + per_frame * (r * (r - 1.0) * 0.5 + held * ramp_frames as f64);
            let b = pos.floor() as usize;
            let t = (pos - b as f64) as f32;
            let expected =
                cubic_stereo_scalar::<false>(win[b - 1], win[b], win[b + 1], win[b + 2], t);
            let err = (actual[0] - expected[0])
                .abs()
                .max((actual[1] - expected[1]).abs());
            assert!(err < 1e-6, "hermite_ramped mismatch at {i}: {err:e}");
            #[cfg(target_arch = "x86_64")]
            if detect_tier() >= 2 {
                let err2 = (out_avx2[i][0] - expected[0])
                    .abs()
                    .max((out_avx2[i][1] - expected[1]).abs());
                assert!(err2 < 1e-6, "hermite_ramped_avx2 mismatch at {i}: {err2:e}");
            }
        }
    }

    #[cfg(target_arch = "x86_64")]
    #[test]
    fn exhaustive_simd_math_primitives_within_1e6() {
        if detect_tier() < 2 {
            return;
        }
        // Exhaustively sweep all 2^16 = 65536 stratified bit patterns across domain + full [0, 1] for arcsine.
        let mut worst_exp2 = 0.0f32;
        let mut worst_log2 = 0.0f32;
        let mut worst_asin = 0.0f32;
        // Sweep 65536 values of f in [-0.5, 0.5] and x in [1.0, 2.0) and p in [0.0, 1.0] (16 lanes at a time).
        for step in (0..65_536u32).step_by(16) {
            let mut ex_in = [0.0f32; 16];
            let mut lg_in = [0.0f32; 16];
            let mut as_in = [0.0f32; 16];
            for k in 0..16 {
                let u = (step + k as u32) as f32 / 65_535.0;
                ex_in[k] = -12.0 + u * 28.0; // covers [-12, +16] (Quantize + Exp/Log)
                lg_in[k] = f32::from_bits(0x3f80_0000 | ((step + k as u32) << 7)); // [1.0, 2.0)
                as_in[k] = u;
            }
            unsafe {
                let (e_out, l_out, a_out): ([f32; 16], [f32; 16], [f32; 16]) = if has_avx512() {
                    let e = exp2_16_avx512(std::mem::transmute(ex_in));
                    let l = log2_16_avx512(std::mem::transmute(lg_in));
                    let a = arcsine_norm_16_avx512(std::mem::transmute(as_in));
                    (
                        std::mem::transmute(e),
                        std::mem::transmute(l),
                        std::mem::transmute(a),
                    )
                } else {
                    let lo_e: [f32; 8] = std::mem::transmute(exp2_8_avx2(std::mem::transmute(
                        <[f32; 8]>::try_from(&ex_in[0..8]).unwrap_or([0.0; 8]),
                    )));
                    let hi_e: [f32; 8] = std::mem::transmute(exp2_8_avx2(std::mem::transmute(
                        <[f32; 8]>::try_from(&ex_in[8..16]).unwrap_or([0.0; 8]),
                    )));
                    let lo_l: [f32; 8] = std::mem::transmute(log2_8_avx2(std::mem::transmute(
                        <[f32; 8]>::try_from(&lg_in[0..8]).unwrap_or([1.0; 8]),
                    )));
                    let hi_l: [f32; 8] = std::mem::transmute(log2_8_avx2(std::mem::transmute(
                        <[f32; 8]>::try_from(&lg_in[8..16]).unwrap_or([1.0; 8]),
                    )));
                    let lo_a: [f32; 8] = std::mem::transmute(arcsine_norm_8_avx2(
                        std::mem::transmute(<[f32; 8]>::try_from(&as_in[0..8]).unwrap_or([0.0; 8])),
                    ));
                    let hi_a: [f32; 8] =
                        std::mem::transmute(arcsine_norm_8_avx2(std::mem::transmute(
                            <[f32; 8]>::try_from(&as_in[8..16]).unwrap_or([0.0; 8]),
                        )));
                    let mut e = [0.0f32; 16];
                    let mut l = [0.0f32; 16];
                    let mut a = [0.0f32; 16];
                    e[0..8].copy_from_slice(&lo_e);
                    e[8..16].copy_from_slice(&hi_e);
                    l[0..8].copy_from_slice(&lo_l);
                    l[8..16].copy_from_slice(&hi_l);
                    a[0..8].copy_from_slice(&lo_a);
                    a[8..16].copy_from_slice(&hi_a);
                    (e, l, a)
                };
                for k in 0..16 {
                    let ref_e = ex_in[k].exp2();
                    worst_exp2 = worst_exp2.max(((e_out[k] - ref_e) / ref_e).abs());
                    worst_log2 = worst_log2.max((l_out[k] - lg_in[k].log2()).abs());
                    let ref_a = (2.0 * as_in[k] - 1.0).asin() * std::f32::consts::FRAC_1_PI + 0.5;
                    worst_asin = worst_asin.max((a_out[k] - ref_a).abs());
                }
            }
        }
        assert!(worst_exp2 < 5e-7, "exp2 rel err: {worst_exp2:e}");
        assert!(worst_log2 < 1e-6, "log2 abs err: {worst_log2:e}");
        assert!(worst_asin < 5e-7, "arcsine abs err: {worst_asin:e}");

        // Also explicitly verify the AVX2 8-wide math & warped loop tiers even on AVX-512 CPUs.
        let mut worst_e2 = 0.0f32;
        let mut worst_l2 = 0.0f32;
        let mut worst_a2 = 0.0f32;
        for step in (0..4096u32).step_by(8) {
            let mut ex_in = [0.0f32; 8];
            let mut lg_in = [0.0f32; 8];
            let mut as_in = [0.0f32; 8];
            for k in 0..8 {
                let u = (step + k as u32) as f32 / 4095.0;
                ex_in[k] = -12.0 + u * 28.0;
                lg_in[k] = 0.05 + u * 15.0;
                as_in[k] = u;
            }
            unsafe {
                let e: [f32; 8] = std::mem::transmute(exp2_8_avx2(std::mem::transmute(ex_in)));
                let l: [f32; 8] = std::mem::transmute(log2_8_avx2(std::mem::transmute(lg_in)));
                let a: [f32; 8] =
                    std::mem::transmute(arcsine_norm_8_avx2(std::mem::transmute(as_in)));
                for k in 0..8 {
                    let ref_e = ex_in[k].exp2();
                    worst_e2 = worst_e2.max(((e[k] - ref_e) / ref_e).abs());
                    worst_l2 = worst_l2.max((l[k] - lg_in[k].log2()).abs());
                    let ref_a = (2.0 * as_in[k] - 1.0).asin() * std::f32::consts::FRAC_1_PI + 0.5;
                    worst_a2 = worst_a2.max((a[k] - ref_a).abs());
                }
            }
        }
        assert!(worst_e2 < 5e-7, "avx2 exp2 rel err: {worst_e2:e}");
        assert!(worst_l2 < 1e-6, "avx2 log2 abs err: {worst_l2:e}");
        assert!(worst_a2 < 5e-7, "avx2 arcsine abs err: {worst_a2:e}");

        // Explicitly exercise wt_warped_mod_loop_avx2 across all 19 warp IDs and 10 shapers.
        let s00: Vec<i16> = (0..256)
            .map(|i| ((std::f32::consts::TAU * i as f32 / 256.0).sin() * 20_000.0) as i16)
            .collect();
        let s10: Vec<i16> = (0..256)
            .map(|i| ((std::f32::consts::TAU * 2.0 * i as f32 / 256.0).cos() * 19_000.0) as i16)
            .collect();
        for shape in 0u8..=18u8 {
            let shaper = shape % 10;
            let w1 = WtWarpSpec {
                shape,
                shaper,
                param: 4,
                reach: 0.85,
                amount0: 0.2,
                amount_step: 0.005,
            };
            let (mut oa, mut or) = (vec![[0.0f32; 2]; 75], vec![[0.0f32; 2]; 75]);
            let (mut mpa, mut mpr, mut ofa, mut ofr) = (0.1, 0.1, 0.0, 0.0);
            let (mut ta, mut tr, mut la, mut lr) = ([0.0f32; 4], [0.0f32; 4], 0.0, 0.0);
            unsafe {
                wt_warped_mod_loop_avx2::<true, false, false>(
                    &s00,
                    &s00,
                    &s10,
                    &s10,
                    0.3,
                    0.002,
                    0.0,
                    0.13,
                    0.017,
                    1.5e-5,
                    1.0 / 32768.0,
                    0.8,
                    0.0,
                    w1,
                    WtWarpSpec::OFF,
                    WtModParams::OFF,
                    None,
                    0.0,
                    0.0,
                    &mut mpa,
                    &mut ofa,
                    &mut ta,
                    &mut la,
                    &mut oa,
                );
            }
            wavetable_warped_mod_scalar(
                &s00,
                &s00,
                &s10,
                &s10,
                0.3,
                0.002,
                0.0,
                0.13,
                0.017,
                1.5e-5,
                1.0 / 32768.0,
                0.8,
                0.0,
                w1,
                WtWarpSpec::OFF,
                WtModParams::OFF,
                None,
                None,
                &mut mpr,
                &mut ofr,
                &mut tr,
                &mut lr,
                &mut or,
            );
            let worst = oa
                .iter()
                .flatten()
                .zip(or.iter().flatten())
                .map(|(a, b)| (a - b).abs())
                .fold(0.0f32, f32::max);
            assert!(
                worst < 1e-5,
                "avx2 loop (shape={shape}, shaper={shaper}) mismatch: {worst:e}"
            );
        }
    }

    #[test]
    #[ignore = "benchmark"]
    fn bench_l3_kernels_simd_vs_scalar() {
        use std::hint::black_box;
        use std::time::Instant;

        let s00: Vec<i16> = (0..256)
            .map(|i| ((std::f32::consts::TAU * i as f32 / 256.0).sin() * 22_000.0) as i16)
            .collect();
        let s01: Vec<i16> = (0..128)
            .map(|i| ((std::f32::consts::TAU * i as f32 / 128.0).sin() * 20_000.0) as i16)
            .collect();
        let s10: Vec<i16> = (0..256)
            .map(|i| ((std::f32::consts::TAU * 2.0 * i as f32 / 256.0).cos() * 21_000.0) as i16)
            .collect();
        let s11: Vec<i16> = (0..128)
            .map(|i| ((std::f32::consts::TAU * 2.0 * i as f32 / 128.0).cos() * 19_000.0) as i16)
            .collect();
        let q00: Vec<i16> = (0..256)
            .map(|i| ((std::f32::consts::TAU * i as f32 / 256.0).cos() * 22_000.0) as i16)
            .collect();
        let q01: Vec<i16> = (0..128)
            .map(|i| ((std::f32::consts::TAU * i as f32 / 128.0).cos() * 20_000.0) as i16)
            .collect();
        let q10: Vec<i16> = (0..256)
            .map(|i| ((std::f32::consts::TAU * 2.0 * i as f32 / 256.0).sin() * 21_000.0) as i16)
            .collect();
        let q11: Vec<i16> = (0..128)
            .map(|i| ((std::f32::consts::TAU * 2.0 * i as f32 / 128.0).sin() * 19_000.0) as i16)
            .collect();

        let mut out = vec![[0.0f32; 2]; 256];
        let iters = 10_000usize;
        let cases: [(&str, WtWarpSpec, WtModParams<'_>, Option<WtQuadParams<'_>>); 4] = [
            (
                "wt_exp_edges_ramped (Morphology)",
                WtWarpSpec {
                    shape: WT_WARP_EXP,
                    shaper: WT_SHAPER_EDGES,
                    param: 0,
                    reach: 0.0,
                    amount0: 0.72,
                    amount_step: 0.0,
                },
                WtModParams::OFF,
                None,
            ),
            (
                "wt_logexp_fold_pm_ramped (Morph)",
                WtWarpSpec {
                    shape: WT_WARP_LOG_EXP,
                    shaper: WT_SHAPER_FOLD,
                    param: 0,
                    reach: 0.0,
                    amount0: 0.28,
                    amount_step: 0.0005,
                },
                WtModParams {
                    kind: WT_MOD_PM,
                    amount0: 0.35,
                    amount_step: 0.0,
                    mod_step0: 0.013,
                    mod_step_inc: 0.0,
                    hz0: 0.0,
                    hz_step: 0.0,
                    wave_table: None,
                },
                None,
            ),
            (
                "wt_quantize_blinds_ring",
                WtWarpSpec {
                    shape: WT_WARP_QUANTIZE,
                    shaper: WT_SHAPER_BLINDS,
                    param: 4,
                    reach: 0.0,
                    amount0: 0.65,
                    amount_step: 0.0,
                },
                WtModParams {
                    kind: WT_MOD_RING,
                    amount0: 0.5,
                    amount_step: 0.0,
                    mod_step0: 0.019,
                    mod_step_inc: 0.0,
                    hz0: 0.0,
                    hz_step: 0.0,
                    wave_table: None,
                },
                None,
            ),
            (
                "wt_ssb_phasor_arcsine (Inharm)",
                WtWarpSpec {
                    shape: WT_WARP_ARCSINE,
                    shaper: WT_SHAPER_WRAP,
                    param: 0,
                    reach: 0.0,
                    amount0: 0.45,
                    amount_step: 0.0,
                },
                WtModParams::OFF,
                Some(WtQuadParams {
                    q00: &q00,
                    q01: &q01,
                    q10: &q10,
                    q11: &q11,
                    ssb_start: 0.13,
                    ssb_step: 0.0041,
                    ssb_step_inc: 0.0,
                }),
            ),
        ];

        for (label, w1, modp, quad) in cases {
            let (mut mp, mut off, mut tail, mut last) = (0.1, 0.0, [0.0f32; 4], 0.0);
            let t0 = Instant::now();
            for _ in 0..iters {
                wavetable_warped_mod_scalar(
                    &s00,
                    &s01,
                    &s10,
                    &s11,
                    0.35,
                    0.0,
                    0.4,
                    0.1,
                    0.017,
                    1.5e-5,
                    1.0 / 32768.0,
                    0.8,
                    0.0,
                    w1,
                    WtWarpSpec::OFF,
                    modp,
                    quad,
                    Some((0.120_806, -0.010_462)),
                    &mut mp,
                    &mut off,
                    &mut tail,
                    &mut last,
                    &mut out,
                );
                black_box(&out);
            }
            let sc_ns = t0.elapsed().as_nanos() as f64 / (iters * 256) as f64;

            let (mut mp, mut off, mut tail, mut last) = (0.1, 0.0, [0.0f32; 4], 0.0);
            let t1 = Instant::now();
            for _ in 0..iters {
                wavetable_warped_mod_simd(
                    &s00,
                    &s01,
                    &s10,
                    &s11,
                    0.35,
                    0.0,
                    0.4,
                    0.1,
                    0.017,
                    1.5e-5,
                    1.0 / 32768.0,
                    0.8,
                    0.0,
                    w1,
                    WtWarpSpec::OFF,
                    modp,
                    quad,
                    Some((0.120_806, -0.010_462)),
                    &mut mp,
                    &mut off,
                    &mut tail,
                    &mut last,
                    &mut out,
                );
                black_box(&out);
            }
            let simd_ns = t1.elapsed().as_nanos() as f64 / (iters * 256) as f64;
            println!(
                "{label:<34} | scalar={sc_ns:5.2} ns/f  SIMD={simd_ns:5.2} ns/f  ({:.2}x)",
                sc_ns / simd_ns
            );
        }

        // Ramped Hermite (step 0.65 -> 0.95): scalar vs AVX-512
        let win: Vec<[f32; 2]> = (0..512)
            .map(|i| [(i as f32 * 0.1).sin(), (i as f32 * 0.1).cos()])
            .collect();
        let h_iters = 50_000usize;
        let t0 = Instant::now();
        for _ in 0..h_iters {
            for (i, frame) in out.iter_mut().enumerate() {
                let k = 10 + i as u64;
                let r = k.min(256) as f64;
                let x = 2.5 + 0.65 * k as f64 + 0.001 * (r * (r - 1.0) * 0.5);
                let b = x.floor() as usize;
                let t = (x - b as f64) as f32;
                *frame =
                    cubic_stereo_scalar::<false>(win[b - 1], win[b], win[b + 1], win[b + 2], t);
            }
            black_box(&out);
        }
        let h_sc = t0.elapsed().as_nanos() as f64 / (h_iters * 256) as f64;
        let t1 = Instant::now();
        for _ in 0..h_iters {
            hermite_ramped_stereo_fast(&win, &mut out, 2.5, 0.65, 0.001, 256, 10);
            black_box(&out);
        }
        let h_simd = t1.elapsed().as_nanos() as f64 / (h_iters * 256) as f64;
        println!(
            "{:<34} | scalar={h_sc:5.2} ns/f  SIMD={h_simd:5.2} ns/f  ({:.2}x)",
            "hermite_ramped_stereo (AO Harm)",
            h_sc / h_simd
        );
    }
}
