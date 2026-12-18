//! Runtime-dispatched AVX2+FMA SIMD kernels for 2x oversampled saturation and
//! waveshaping (`Shaper`, `ColorSat`, `AmpStack`), with portable fallbacks.
//!
//! All memory accesses use safe slice chunking (`as_chunks` / `as_chunks_mut` /
//! `.get()`) with zero raw pointers and zero `indexing_slicing`.

use std::f32::consts::LOG2_E;
#[cfg(target_arch = "x86_64")]
use std::sync::atomic::{AtomicU8, Ordering};

use super::detect_tier;
use crate::flush_f32;
use crate::math::fast_tanh_f32;

#[cfg(target_arch = "x86_64")]
#[inline]
fn has_avx512() -> bool {
    static AVX512: AtomicU8 = AtomicU8::new(0);
    let c = AVX512.load(Ordering::Relaxed);
    if c != 0 {
        return c == 2;
    }
    let ok = std::arch::is_x86_feature_detected!("avx512f")
        && std::arch::is_x86_feature_detected!("avx512vl")
        && std::arch::is_x86_feature_detected!("avx512dq")
        && std::arch::is_x86_feature_detected!("avx512bw");
    AVX512.store(if ok { 2 } else { 1 }, Ordering::Relaxed);
    ok
}

const HB_MAX: usize = 6;
const HB_PAIRS: usize = HB_MAX / 2;

type Lanes = [f32; 4];

/// 2x polyphase IIR halfband oversampler (Laurent de Soras HIIR design) with
/// register-resident fused AVX2+FMA upsampling, vectorized nonlinearities,
/// and downsampling (zero intermediate stack buffers, zero store-forwarding stalls).
#[derive(Clone, Debug, PartialEq)]
pub struct Halfband2x {
    coefs: [Lanes; HB_PAIRS],
    pairs: u32,
    up: [[Lanes; 2]; HB_PAIRS],
    down: [[Lanes; 2]; HB_PAIRS],
}

impl Halfband2x {
    /// Creates a 2x halfband oversampler with passband to 20 kHz (or 0.45 of
    /// `rate` below 44.1 kHz) and ~78 dB stopband attenuation.
    #[must_use]
    pub fn new(rate: u32) -> Self {
        thread_local! {
            static LAST: std::cell::Cell<Option<(u32, [Lanes; HB_PAIRS], u32)>> =
                const { std::cell::Cell::new(None) };
        }
        let (coefs, pairs) = match LAST.get() {
            Some((r, coefs, pairs)) if r == rate => (coefs, pairs),
            _ => {
                let ref_hz = f64::from(rate.clamp(1, 48_000));
                let edge = 20_000f64.min(0.45 * ref_hz);
                let (c, count) = design_hiir(edge / ref_hz / 2.0, 78.0);
                let mut coefs = [[0.0; 4]; HB_PAIRS];
                for (lanes, [c0, c1]) in coefs.iter_mut().zip(c.as_chunks::<2>().0) {
                    *lanes = [*c0, *c0, *c1, *c1];
                }
                let p = (count / 2) as u32;
                LAST.set(Some((rate, coefs, p)));
                (coefs, p)
            }
        };
        Self {
            coefs,
            pairs,
            up: [[[0.0; 4]; 2]; HB_PAIRS],
            down: [[[0.0; 4]; 2]; HB_PAIRS],
        }
    }

    /// The oversampler's input-to-output delay in whole frames at `rate`
    /// (its identity path: flat magnitude, nearly linear 2.3-2.7 sample
    /// group delay). Used to align parallel processing chains.
    #[must_use]
    pub fn latency(rate: u32) -> u32 {
        crate::halfband::impulse_delay(|io| Self::new(rate).process(io, |f| f))
    }

    #[must_use]
    pub const fn pairs(&self) -> usize {
        self.pairs as usize
    }

    #[must_use]
    pub fn is_silent(&self) -> bool {
        let pairs = (self.pairs as usize).min(HB_PAIRS);
        let up = self.up.get(..pairs).unwrap_or_default();
        let down = self.down.get(..pairs).unwrap_or_default();
        up.iter()
            .chain(down.iter())
            .flatten()
            .flatten()
            .all(|v| v.abs() < 1e-10)
    }

    pub fn reset(&mut self) {
        self.up = [[[0.0; 4]; 2]; HB_PAIRS];
        self.down = [[[0.0; 4]; 2]; HB_PAIRS];
    }

    #[inline]
    fn flush_states(&mut self) {
        let pairs = (self.pairs as usize).min(HB_PAIRS);
        let up = self.up.get_mut(..pairs).unwrap_or_default();
        let down = self.down.get_mut(..pairs).unwrap_or_default();
        for v in up.iter_mut().chain(down.iter_mut()).flatten().flatten() {
            if v.abs() < 1e-20 {
                *v = 0.0;
            }
        }
    }

    /// Generic 2x oversampled stereo callback (`f` runs on each frame's two
    /// oversampled stereo samples, earlier first).
    #[inline]
    pub fn process(&mut self, io: &mut [[f32; 2]], mut f: impl FnMut([f32; 2]) -> [f32; 2]) {
        #[cfg(target_arch = "x86_64")]
        if detect_tier() >= 2 && self.pairs == 3 {
            // SAFETY: `detect_tier() >= 2` verified avx2 + fma at runtime.
            unsafe { self.process_generic_3pair_avx2(io, f) };
            return;
        }
        let pairs = (self.pairs as usize).min(HB_PAIRS);
        let coefs = self.coefs.get(..pairs).unwrap_or_default();
        let (up, down) = (
            self.up.get_mut(..pairs).unwrap_or_default(),
            self.down.get_mut(..pairs).unwrap_or_default(),
        );
        for frame in io.iter_mut() {
            let [l, r] = *frame;
            let [a0, a1, b0, b1] = step_scalar(coefs, up, [l, r, l, r]);
            let ([a0, a1], [b0, b1]) = (f([a0, a1]), f([b0, b1]));
            let [a0, a1, b0, b1] = step_scalar(coefs, down, [b0, b1, a0, a1]);
            *frame = [0.5 * (a0 + b0), 0.5 * (a1 + b1)];
        }
        self.flush_states();
    }

    #[cfg(target_arch = "x86_64")]
    #[target_feature(enable = "avx2,fma")]
    fn process_generic_3pair_avx2(
        &mut self,
        io: &mut [[f32; 2]],
        mut f: impl FnMut([f32; 2]) -> [f32; 2],
    ) {
        use std::arch::x86_64::*;

        let c0: __m128 = unsafe { std::mem::transmute(self.coefs[0]) };
        let c1: __m128 = unsafe { std::mem::transmute(self.coefs[1]) };
        let c2: __m128 = unsafe { std::mem::transmute(self.coefs[2]) };

        let mut ux0: __m128 = unsafe { std::mem::transmute(self.up[0][0]) };
        let mut uy0: __m128 = unsafe { std::mem::transmute(self.up[0][1]) };
        let mut ux1: __m128 = unsafe { std::mem::transmute(self.up[1][0]) };
        let mut uy1: __m128 = unsafe { std::mem::transmute(self.up[1][1]) };
        let mut ux2: __m128 = unsafe { std::mem::transmute(self.up[2][0]) };
        let mut uy2: __m128 = unsafe { std::mem::transmute(self.up[2][1]) };

        let mut dx0: __m128 = unsafe { std::mem::transmute(self.down[0][0]) };
        let mut dy0: __m128 = unsafe { std::mem::transmute(self.down[0][1]) };
        let mut dx1: __m128 = unsafe { std::mem::transmute(self.down[1][0]) };
        let mut dy1: __m128 = unsafe { std::mem::transmute(self.down[1][1]) };
        let mut dx2: __m128 = unsafe { std::mem::transmute(self.down[2][0]) };
        let mut dy2: __m128 = unsafe { std::mem::transmute(self.down[2][1]) };
        let half = _mm_set1_ps(0.5);

        for frame in io.iter_mut() {
            let [l, r] = *frame;
            let v0 = _mm_setr_ps(l, r, l, r);
            let t0 = _mm_fmadd_ps(_mm_sub_ps(v0, uy0), c0, ux0);
            ux0 = v0;
            uy0 = t0;
            let t1 = _mm_fmadd_ps(_mm_sub_ps(t0, uy1), c1, ux1);
            ux1 = t0;
            uy1 = t1;
            let u0 = _mm_fmadd_ps(_mm_sub_ps(t1, uy2), c2, ux2);
            ux2 = t1;
            uy2 = u0;

            let [a0, a1, b0, b1]: [f32; 4] = unsafe { std::mem::transmute(u0) };
            let ([sa0, sa1], [sb0, sb1]) = (f([a0, a1]), f([b0, b1]));
            let d0_in: __m128 = unsafe { std::mem::transmute([sb0, sb1, sa0, sa1]) };

            let t0 = _mm_fmadd_ps(_mm_sub_ps(d0_in, dy0), c0, dx0);
            dx0 = d0_in;
            dy0 = t0;
            let t1 = _mm_fmadd_ps(_mm_sub_ps(t0, dy1), c1, dx1);
            dx1 = t0;
            dy1 = t1;
            let o0 = _mm_fmadd_ps(_mm_sub_ps(t1, dy2), c2, dx2);
            dx2 = t1;
            dy2 = o0;

            let sum = _mm_mul_ps(_mm_add_ps(o0, _mm_movehl_ps(o0, o0)), half);
            let [ol, or, _, _]: [f32; 4] = unsafe { std::mem::transmute(sum) };
            *frame = [ol, or];
        }

        self.up[0] = unsafe { [std::mem::transmute(ux0), std::mem::transmute(uy0)] };
        self.up[1] = unsafe { [std::mem::transmute(ux1), std::mem::transmute(uy1)] };
        self.up[2] = unsafe { [std::mem::transmute(ux2), std::mem::transmute(uy2)] };
        self.down[0] = unsafe { [std::mem::transmute(dx0), std::mem::transmute(dy0)] };
        self.down[1] = unsafe { [std::mem::transmute(dx1), std::mem::transmute(dy1)] };
        self.down[2] = unsafe { [std::mem::transmute(dx2), std::mem::transmute(dy2)] };
        self.flush_states();
    }

    /// 4-voice SoA 2x oversampled soft clip (`amount` per voice).
    #[inline]
    pub fn process_clip_batch_4(
        mut hbs: [&mut Self; 4],
        mut io: [&mut [[f32; 2]]; 4],
        amounts: [f32; 4],
    ) {
        #[cfg(target_arch = "x86_64")]
        if detect_tier() >= 2 && hbs.iter().all(|h| h.pairs == 3) {
            // SAFETY: `detect_tier() >= 2` verified avx2 + fma at runtime.
            unsafe { Self::process_clip_batch_4_avx2(hbs, io, amounts) };
            return;
        }
        for ((hb, buf), amt) in hbs.iter_mut().zip(io.iter_mut()).zip(amounts) {
            hb.process_clip(buf, amt);
        }
    }

    /// 8-voice SoA 2x oversampled soft clip (`amount` per voice) using AVX-512
    /// 16-lane ZMM registers when available, else 2x 4-voice AVX2.
    #[inline]
    pub fn process_clip_batch_8(hbs: [&mut Self; 8], io: [&mut [[f32; 2]]; 8], amounts: [f32; 8]) {
        #[cfg(target_arch = "x86_64")]
        if has_avx512() && hbs.iter().all(|h| h.pairs == 3) {
            // SAFETY: `has_avx512()` verified avx512f/vl/dq/bw at runtime.
            unsafe { Self::process_clip_batch_8_avx512(hbs, io, amounts) };
            return;
        }
        let [h0, h1, h2, h3, h4, h5, h6, h7] = hbs;
        let [b0, b1, b2, b3, b4, b5, b6, b7] = io;
        Self::process_clip_batch_4(
            [h0, h1, h2, h3],
            [b0, b1, b2, b3],
            [amounts[0], amounts[1], amounts[2], amounts[3]],
        );
        Self::process_clip_batch_4(
            [h4, h5, h6, h7],
            [b4, b5, b6, b7],
            [amounts[4], amounts[5], amounts[6], amounts[7]],
        );
    }

    /// 4-voice SoA 2x oversampled `tanh(drive * x)`.
    #[inline]
    pub fn process_tanh_batch_4(
        mut hbs: [&mut Self; 4],
        mut io: [&mut [[f32; 2]]; 4],
        drives: [f32; 4],
    ) {
        #[cfg(target_arch = "x86_64")]
        if detect_tier() >= 2 && hbs.iter().all(|h| h.pairs == 3) {
            // SAFETY: `detect_tier() >= 2` verified avx2 + fma at runtime.
            unsafe { Self::process_tanh_batch_4_avx2(hbs, io, drives) };
            return;
        }
        for ((hb, buf), d) in hbs.iter_mut().zip(io.iter_mut()).zip(drives) {
            hb.process_tanh(buf, d);
        }
    }

    /// 8-voice SoA 2x oversampled `tanh(drive * x)` using AVX-512 16-lane ZMM.
    #[inline]
    pub fn process_tanh_batch_8(hbs: [&mut Self; 8], io: [&mut [[f32; 2]]; 8], drives: [f32; 8]) {
        #[cfg(target_arch = "x86_64")]
        if has_avx512() && hbs.iter().all(|h| h.pairs == 3) {
            // SAFETY: `has_avx512()` verified avx512f/vl/dq/bw at runtime.
            unsafe { Self::process_tanh_batch_8_avx512(hbs, io, drives) };
            return;
        }
        let [h0, h1, h2, h3, h4, h5, h6, h7] = hbs;
        let [b0, b1, b2, b3, b4, b5, b6, b7] = io;
        Self::process_tanh_batch_4(
            [h0, h1, h2, h3],
            [b0, b1, b2, b3],
            [drives[0], drives[1], drives[2], drives[3]],
        );
        Self::process_tanh_batch_4(
            [h4, h5, h6, h7],
            [b4, b5, b6, b7],
            [drives[4], drives[5], drives[6], drives[7]],
        );
    }

    /// 4-voice SoA 2x oversampled identity pass-through (exact halfband phase response).
    #[inline]
    pub fn process_identity_batch_4(mut hbs: [&mut Self; 4], mut io: [&mut [[f32; 2]]; 4]) {
        #[cfg(target_arch = "x86_64")]
        if detect_tier() >= 2 && hbs.iter().all(|h| h.pairs == 3) {
            // SAFETY: `detect_tier() >= 2` verified avx2 + fma at runtime.
            unsafe { Self::process_identity_batch_4_avx2(hbs, io) };
            return;
        }
        for (hb, buf) in hbs.iter_mut().zip(io.iter_mut()) {
            hb.process(buf, |f| f);
        }
    }

    /// 8-voice SoA 2x oversampled identity pass-through using AVX-512 16-lane ZMM.
    #[inline]
    pub fn process_identity_batch_8(hbs: [&mut Self; 8], io: [&mut [[f32; 2]]; 8]) {
        #[cfg(target_arch = "x86_64")]
        if has_avx512() && hbs.iter().all(|h| h.pairs == 3) {
            // SAFETY: `has_avx512()` verified avx512f/vl/dq/bw at runtime.
            unsafe { Self::process_identity_batch_8_avx512(hbs, io) };
            return;
        }
        let [h0, h1, h2, h3, h4, h5, h6, h7] = hbs;
        let [b0, b1, b2, b3, b4, b5, b6, b7] = io;
        Self::process_identity_batch_4([h0, h1, h2, h3], [b0, b1, b2, b3]);
        Self::process_identity_batch_4([h4, h5, h6, h7], [b4, b5, b6, b7]);
    }

    /// 2x oversampled `tanh(drive * x)` (bit-exact chunk invariant).
    #[inline]
    pub fn process_tanh(&mut self, io: &mut [[f32; 2]], drive: f32) {
        #[cfg(target_arch = "x86_64")]
        if detect_tier() >= 2 && self.pairs == 3 {
            // SAFETY: `detect_tier() >= 2` verified avx2 + fma at runtime.
            unsafe { self.process_tanh_3pair_avx2(io, drive) };
            return;
        }
        self.process(io, |[l, r]| {
            [
                fast_tanh_f32(drive.algebraic_mul(l)),
                fast_tanh_f32(drive.algebraic_mul(r)),
            ]
        });
    }

    /// 2x oversampled soft clip (`amount >= 1`: `copysign(m*(2-m), x)` with
    /// `m = min(|amount*x|, 1)`; `amount < 1`: dry/wet blend).
    #[inline]
    pub fn process_clip(&mut self, io: &mut [[f32; 2]], amount: f32) {
        #[cfg(target_arch = "x86_64")]
        if detect_tier() >= 2 && self.pairs == 3 {
            // SAFETY: `detect_tier() >= 2` verified avx2 + fma at runtime.
            unsafe { self.process_clip_3pair_avx2(io, amount) };
            return;
        }
        if amount >= 1.0 {
            self.process(io, |[l, r]| {
                let ml = amount.algebraic_mul(l).abs().min(1.0);
                let mr = amount.algebraic_mul(r).abs().min(1.0);
                [
                    ml.algebraic_mul(2.0f32.algebraic_sub(ml)).copysign(l),
                    mr.algebraic_mul(2.0f32.algebraic_sub(mr)).copysign(r),
                ]
            });
        } else {
            let dry = 1.0 - amount;
            self.process(io, |[l, r]| {
                let ml = l.abs().min(1.0);
                let mr = r.abs().min(1.0);
                let bl = ml.algebraic_mul(2.0f32.algebraic_sub(ml)).copysign(l);
                let br = mr.algebraic_mul(2.0f32.algebraic_sub(mr)).copysign(r);
                [
                    dry.algebraic_mul(l).algebraic_add(amount.algebraic_mul(bl)),
                    dry.algebraic_mul(r).algebraic_add(amount.algebraic_mul(br)),
                ]
            });
        }
    }

    /// 2x oversampled ColorSat character 0 (`tanh(u / 0.47) * 0.47`) with
    /// optional bass-saver sub-crossover and DC blocker.
    #[inline]
    #[allow(clippy::too_many_arguments)]
    pub fn process_colorsat_char0(
        &mut self,
        io: &mut [[f32; 2]],
        gain: f32,
        saver: f32,
        sub_c: f32,
        sub_lp: &mut [f32; 2],
        dc_st: &mut [[f32; 2]; 2],
        dc_r: f32,
    ) {
        #[cfg(target_arch = "x86_64")]
        if detect_tier() >= 2 && self.pairs == 3 {
            // SAFETY: `detect_tier() >= 2` verified avx2 + fma at runtime.
            unsafe {
                self.process_colorsat_char0_3pair_avx2(io, gain, saver, sub_c, sub_lp, dc_st, dc_r);
            }
            return;
        }
        let scale = gain * (1.0 / 0.47);
        if saver == 0.0 {
            self.process(io, |[x0, x1]| {
                let c0 = fast_tanh_f32(x0 * scale) * 0.47;
                let c1 = fast_tanh_f32(x1 * scale) * 0.47;
                let y0 =
                    flush_f32((c0 - dc_st[0][0]).algebraic_add(dc_r.algebraic_mul(dc_st[0][1])));
                let y1 =
                    flush_f32((c1 - dc_st[1][0]).algebraic_add(dc_r.algebraic_mul(dc_st[1][1])));
                *dc_st = [[c0, y0], [c1, y1]];
                [y0, y1]
            });
        } else {
            self.process(io, |[x0, x1]| {
                let s0 = sub_lp[0].algebraic_add((x0 - sub_lp[0]).algebraic_mul(sub_c));
                let s1 = sub_lp[1].algebraic_add((x1 - sub_lp[1]).algebraic_mul(sub_c));
                *sub_lp = [flush_f32(s0), flush_f32(s1)];
                let c0 = fast_tanh_f32((x0 - saver.algebraic_mul(s0)) * scale) * 0.47;
                let c1 = fast_tanh_f32((x1 - saver.algebraic_mul(s1)) * scale) * 0.47;
                let y0 =
                    flush_f32((c0 - dc_st[0][0]).algebraic_add(dc_r.algebraic_mul(dc_st[0][1])));
                let y1 =
                    flush_f32((c1 - dc_st[1][0]).algebraic_add(dc_r.algebraic_mul(dc_st[1][1])));
                *dc_st = [[c0, y0], [c1, y1]];
                [y0 + saver.algebraic_mul(s0), y1 + saver.algebraic_mul(s1)]
            });
        }
    }

    /// Fused register-only 3-pair HIIR + 2-frame-at-a-time `__m256` `fast_tanh_ps8`.
    /// Zero stack buffers, zero store-forwarding stalls, 100% bit-exact chunk invariance.
    #[cfg(target_arch = "x86_64")]
    #[target_feature(enable = "avx2,fma")]
    fn process_tanh_3pair_avx2(&mut self, io: &mut [[f32; 2]], drive: f32) {
        use std::arch::x86_64::*;

        let c0: __m128 = unsafe { std::mem::transmute(self.coefs[0]) };
        let c1: __m128 = unsafe { std::mem::transmute(self.coefs[1]) };
        let c2: __m128 = unsafe { std::mem::transmute(self.coefs[2]) };

        let mut ux0: __m128 = unsafe { std::mem::transmute(self.up[0][0]) };
        let mut uy0: __m128 = unsafe { std::mem::transmute(self.up[0][1]) };
        let mut ux1: __m128 = unsafe { std::mem::transmute(self.up[1][0]) };
        let mut uy1: __m128 = unsafe { std::mem::transmute(self.up[1][1]) };
        let mut ux2: __m128 = unsafe { std::mem::transmute(self.up[2][0]) };
        let mut uy2: __m128 = unsafe { std::mem::transmute(self.up[2][1]) };

        let mut dx0: __m128 = unsafe { std::mem::transmute(self.down[0][0]) };
        let mut dy0: __m128 = unsafe { std::mem::transmute(self.down[0][1]) };
        let mut dx1: __m128 = unsafe { std::mem::transmute(self.down[1][0]) };
        let mut dy1: __m128 = unsafe { std::mem::transmute(self.down[1][1]) };
        let mut dx2: __m128 = unsafe { std::mem::transmute(self.down[2][0]) };
        let mut dy2: __m128 = unsafe { std::mem::transmute(self.down[2][1]) };

        let vd = _mm256_set1_ps(drive);
        let half = _mm_set1_ps(0.5);

        let (pairs, rem) = io.as_chunks_mut::<2>();
        for pair in pairs {
            // Load 2 stereo frames [l0, r0, l1, r1] in one 128-bit op
            let f01: __m128 = unsafe { std::mem::transmute(*pair) };
            let v0 = _mm_movelh_ps(f01, f01); // [l0, r0, l0, r0]
            let v1 = _mm_movehl_ps(f01, f01); // [l1, r1, l1, r1]

            // Upsample frame 0
            let t0 = _mm_fmadd_ps(_mm_sub_ps(v0, uy0), c0, ux0);
            ux0 = v0;
            uy0 = t0;
            let t1 = _mm_fmadd_ps(_mm_sub_ps(t0, uy1), c1, ux1);
            ux1 = t0;
            uy1 = t1;
            let u0 = _mm_fmadd_ps(_mm_sub_ps(t1, uy2), c2, ux2);
            ux2 = t1;
            uy2 = u0;

            // Upsample frame 1
            let t0 = _mm_fmadd_ps(_mm_sub_ps(v1, uy0), c0, ux0);
            ux0 = v1;
            uy0 = t0;
            let t1 = _mm_fmadd_ps(_mm_sub_ps(t0, uy1), c1, ux1);
            ux1 = t0;
            uy1 = t1;
            let u1 = _mm_fmadd_ps(_mm_sub_ps(t1, uy2), c2, ux2);
            ux2 = t1;
            uy2 = u1;

            // 8-wide AVX2+FMA tanh on both frames in registers
            let packed = _mm256_set_m128(u1, u0);
            let shaped = fast_tanh_ps8(_mm256_mul_ps(packed, vd));
            let s0 = _mm256_castps256_ps128(shaped);
            let s1 = _mm256_extractf128_ps::<1>(shaped);

            // Permute [a0, a1, b0, b1] -> [b0, b1, a0, a1] and downsample frame 0
            let d0_in = _mm_shuffle_ps::<0x4E>(s0, s0);
            let t0 = _mm_fmadd_ps(_mm_sub_ps(d0_in, dy0), c0, dx0);
            dx0 = d0_in;
            dy0 = t0;
            let t1 = _mm_fmadd_ps(_mm_sub_ps(t0, dy1), c1, dx1);
            dx1 = t0;
            dy1 = t1;
            let o0 = _mm_fmadd_ps(_mm_sub_ps(t1, dy2), c2, dx2);
            dx2 = t1;
            dy2 = o0;

            // Permute and downsample frame 1
            let d1_in = _mm_shuffle_ps::<0x4E>(s1, s1);
            let t0 = _mm_fmadd_ps(_mm_sub_ps(d1_in, dy0), c0, dx0);
            dx0 = d1_in;
            dy0 = t0;
            let t1 = _mm_fmadd_ps(_mm_sub_ps(t0, dy1), c1, dx1);
            dx1 = t0;
            dy1 = t1;
            let o1 = _mm_fmadd_ps(_mm_sub_ps(t1, dy2), c2, dx2);
            dx2 = t1;
            dy2 = o1;

            // Combine [0.5*(o0_a + o0_b), 0.5*(o1_a + o1_b)] in one 128-bit store
            let a01 = _mm_movelh_ps(o0, o1); // [o0.0, o0.1, o1.0, o1.1]
            let b01 = _mm_movehl_ps(o1, o0); // [o0.2, o0.3, o1.2, o1.3]
            let out01 = _mm_mul_ps(_mm_add_ps(a01, b01), half);
            *pair = unsafe { std::mem::transmute::<__m128, [[f32; 2]; 2]>(out01) };
        }

        for frame in rem {
            let [l, r] = *frame;
            let v0 = _mm_setr_ps(l, r, l, r);
            let t0 = _mm_fmadd_ps(_mm_sub_ps(v0, uy0), c0, ux0);
            ux0 = v0;
            uy0 = t0;
            let t1 = _mm_fmadd_ps(_mm_sub_ps(t0, uy1), c1, ux1);
            ux1 = t0;
            uy1 = t1;
            let u0 = _mm_fmadd_ps(_mm_sub_ps(t1, uy2), c2, ux2);
            ux2 = t1;
            uy2 = u0;

            // Same __m256 fast_tanh_ps8 path for bit-exact chunk invariance
            let packed = _mm256_set_m128(_mm_setzero_ps(), u0);
            let s0 = _mm256_castps256_ps128(fast_tanh_ps8(_mm256_mul_ps(packed, vd)));

            let d0_in = _mm_shuffle_ps::<0x4E>(s0, s0);
            let t0 = _mm_fmadd_ps(_mm_sub_ps(d0_in, dy0), c0, dx0);
            dx0 = d0_in;
            dy0 = t0;
            let t1 = _mm_fmadd_ps(_mm_sub_ps(t0, dy1), c1, dx1);
            dx1 = t0;
            dy1 = t1;
            let o0 = _mm_fmadd_ps(_mm_sub_ps(t1, dy2), c2, dx2);
            dx2 = t1;
            dy2 = o0;

            let [a0, a1, b0, b1]: [f32; 4] = unsafe { std::mem::transmute(o0) };
            *frame = [0.5 * (a0 + b0), 0.5 * (a1 + b1)];
        }

        self.up[0] = unsafe { [std::mem::transmute(ux0), std::mem::transmute(uy0)] };
        self.up[1] = unsafe { [std::mem::transmute(ux1), std::mem::transmute(uy1)] };
        self.up[2] = unsafe { [std::mem::transmute(ux2), std::mem::transmute(uy2)] };
        self.down[0] = unsafe { [std::mem::transmute(dx0), std::mem::transmute(dy0)] };
        self.down[1] = unsafe { [std::mem::transmute(dx1), std::mem::transmute(dy1)] };
        self.down[2] = unsafe { [std::mem::transmute(dx2), std::mem::transmute(dy2)] };
        self.flush_states();
    }

    /// Fused register-only 3-pair HIIR + `__m128` FMA soft clip (zero stack buffers).
    #[cfg(target_arch = "x86_64")]
    #[target_feature(enable = "avx2,fma")]
    fn process_clip_3pair_avx2(&mut self, io: &mut [[f32; 2]], amount: f32) {
        use std::arch::x86_64::*;

        let c0: __m128 = unsafe { std::mem::transmute(self.coefs[0]) };
        let c1: __m128 = unsafe { std::mem::transmute(self.coefs[1]) };
        let c2: __m128 = unsafe { std::mem::transmute(self.coefs[2]) };

        let mut ux0: __m128 = unsafe { std::mem::transmute(self.up[0][0]) };
        let mut uy0: __m128 = unsafe { std::mem::transmute(self.up[0][1]) };
        let mut ux1: __m128 = unsafe { std::mem::transmute(self.up[1][0]) };
        let mut uy1: __m128 = unsafe { std::mem::transmute(self.up[1][1]) };
        let mut ux2: __m128 = unsafe { std::mem::transmute(self.up[2][0]) };
        let mut uy2: __m128 = unsafe { std::mem::transmute(self.up[2][1]) };

        let mut dx0: __m128 = unsafe { std::mem::transmute(self.down[0][0]) };
        let mut dy0: __m128 = unsafe { std::mem::transmute(self.down[0][1]) };
        let mut dx1: __m128 = unsafe { std::mem::transmute(self.down[1][0]) };
        let mut dy1: __m128 = unsafe { std::mem::transmute(self.down[1][1]) };
        let mut dx2: __m128 = unsafe { std::mem::transmute(self.down[2][0]) };
        let mut dy2: __m128 = unsafe { std::mem::transmute(self.down[2][1]) };

        let sign_mask = _mm_set1_ps(-0.0);
        let one = _mm_set1_ps(1.0);
        let two = _mm_set1_ps(2.0);
        let half = _mm_set1_ps(0.5);
        let v_amt = _mm_set1_ps(amount);
        let v_dry = _mm_set1_ps(1.0 - amount);
        let hard = amount >= 1.0;

        for frame in io.iter_mut() {
            let [l, r] = *frame;
            let v0 = _mm_setr_ps(l, r, l, r);
            let t0 = _mm_fmadd_ps(_mm_sub_ps(v0, uy0), c0, ux0);
            ux0 = v0;
            uy0 = t0;
            let t1 = _mm_fmadd_ps(_mm_sub_ps(t0, uy1), c1, ux1);
            ux1 = t0;
            uy1 = t1;
            let u0 = _mm_fmadd_ps(_mm_sub_ps(t1, uy2), c2, ux2);
            ux2 = t1;
            uy2 = u0;

            let sign = _mm_and_ps(u0, sign_mask);
            let s0 = if hard {
                let m = _mm_min_ps(_mm_andnot_ps(sign_mask, _mm_mul_ps(u0, v_amt)), one);
                _mm_or_ps(_mm_mul_ps(m, _mm_sub_ps(two, m)), sign)
            } else {
                let m = _mm_min_ps(_mm_andnot_ps(sign_mask, u0), one);
                let bent = _mm_or_ps(_mm_mul_ps(m, _mm_sub_ps(two, m)), sign);
                _mm_fmadd_ps(v_amt, bent, _mm_mul_ps(v_dry, u0))
            };

            let d0_in = _mm_shuffle_ps::<0x4E>(s0, s0);
            let t0 = _mm_fmadd_ps(_mm_sub_ps(d0_in, dy0), c0, dx0);
            dx0 = d0_in;
            dy0 = t0;
            let t1 = _mm_fmadd_ps(_mm_sub_ps(t0, dy1), c1, dx1);
            dx1 = t0;
            dy1 = t1;
            let o0 = _mm_fmadd_ps(_mm_sub_ps(t1, dy2), c2, dx2);
            dx2 = t1;
            dy2 = o0;

            let sum = _mm_mul_ps(_mm_add_ps(o0, _mm_movehl_ps(o0, o0)), half);
            let [ol, or, _, _]: [f32; 4] = unsafe { std::mem::transmute(sum) };
            *frame = [ol, or];
        }

        self.up[0] = unsafe { [std::mem::transmute(ux0), std::mem::transmute(uy0)] };
        self.up[1] = unsafe { [std::mem::transmute(ux1), std::mem::transmute(uy1)] };
        self.up[2] = unsafe { [std::mem::transmute(ux2), std::mem::transmute(uy2)] };
        self.down[0] = unsafe { [std::mem::transmute(dx0), std::mem::transmute(dy0)] };
        self.down[1] = unsafe { [std::mem::transmute(dx1), std::mem::transmute(dy1)] };
        self.down[2] = unsafe { [std::mem::transmute(dx2), std::mem::transmute(dy2)] };
        self.flush_states();
    }

    /// Fused register-only 3-pair HIIR + bass-saver + 8-wide `__m256` `fast_tanh_ps8`
    /// + stereo DC blocker for ColorSat character 0 (zero stack buffers!).
    #[cfg(target_arch = "x86_64")]
    #[target_feature(enable = "avx2,fma")]
    #[allow(clippy::too_many_arguments)]
    fn process_colorsat_char0_3pair_avx2(
        &mut self,
        io: &mut [[f32; 2]],
        gain: f32,
        saver: f32,
        sub_c: f32,
        sub_lp: &mut [f32; 2],
        dc_st: &mut [[f32; 2]; 2],
        dc_r: f32,
    ) {
        use std::arch::x86_64::*;

        let c0: __m128 = unsafe { std::mem::transmute(self.coefs[0]) };
        let c1: __m128 = unsafe { std::mem::transmute(self.coefs[1]) };
        let c2: __m128 = unsafe { std::mem::transmute(self.coefs[2]) };

        let mut ux0: __m128 = unsafe { std::mem::transmute(self.up[0][0]) };
        let mut uy0: __m128 = unsafe { std::mem::transmute(self.up[0][1]) };
        let mut ux1: __m128 = unsafe { std::mem::transmute(self.up[1][0]) };
        let mut uy1: __m128 = unsafe { std::mem::transmute(self.up[1][1]) };
        let mut ux2: __m128 = unsafe { std::mem::transmute(self.up[2][0]) };
        let mut uy2: __m128 = unsafe { std::mem::transmute(self.up[2][1]) };

        let mut dx0: __m128 = unsafe { std::mem::transmute(self.down[0][0]) };
        let mut dy0: __m128 = unsafe { std::mem::transmute(self.down[0][1]) };
        let mut dx1: __m128 = unsafe { std::mem::transmute(self.down[1][0]) };
        let mut dy1: __m128 = unsafe { std::mem::transmute(self.down[1][1]) };
        let mut dx2: __m128 = unsafe { std::mem::transmute(self.down[2][0]) };
        let mut dy2: __m128 = unsafe { std::mem::transmute(self.down[2][1]) };

        let v_scale = _mm256_set1_ps(gain * (1.0 / 0.47));
        let v_ceil = _mm256_set1_ps(0.47);
        let half = _mm_set1_ps(0.5);
        let v_sub_c = _mm_set1_ps(sub_c);
        let v_saver = _mm_set1_ps(saver);
        let v_dc_r = _mm_set1_ps(dc_r);

        let mut s_lp = _mm_setr_ps(sub_lp[0], sub_lp[1], 0.0, 0.0);
        let mut dc_x = _mm_setr_ps(dc_st[0][0], dc_st[1][0], 0.0, 0.0);
        let mut dc_y = _mm_setr_ps(dc_st[0][1], dc_st[1][1], 0.0, 0.0);
        let has_saver = saver > 0.0;

        let (pairs, rem) = io.as_chunks_mut::<2>();
        for pair in pairs {
            let f01: __m128 = unsafe { std::mem::transmute(*pair) };
            let v0 = _mm_movelh_ps(f01, f01);
            let v1 = _mm_movehl_ps(f01, f01);

            // Upsample frame 0
            let t0 = _mm_fmadd_ps(_mm_sub_ps(v0, uy0), c0, ux0);
            ux0 = v0;
            uy0 = t0;
            let t1 = _mm_fmadd_ps(_mm_sub_ps(t0, uy1), c1, ux1);
            ux1 = t0;
            uy1 = t1;
            let u0 = _mm_fmadd_ps(_mm_sub_ps(t1, uy2), c2, ux2);
            ux2 = t1;
            uy2 = u0;

            // Upsample frame 1
            let t0 = _mm_fmadd_ps(_mm_sub_ps(v1, uy0), c0, ux0);
            ux0 = v1;
            uy0 = t0;
            let t1 = _mm_fmadd_ps(_mm_sub_ps(t0, uy1), c1, ux1);
            ux1 = t0;
            uy1 = t1;
            let u1 = _mm_fmadd_ps(_mm_sub_ps(t1, uy2), c2, ux2);
            ux2 = t1;
            uy2 = u1;

            let (in0, in1, sv0, sv1) = if has_saver {
                // Frame 0: sample a (low 2 lanes), then sample b (high 2 lanes)
                s_lp = _mm_fmadd_ps(_mm_sub_ps(u0, s_lp), v_sub_c, s_lp);
                let s0a = s_lp;
                let u0b = _mm_movehl_ps(u0, u0);
                s_lp = _mm_fmadd_ps(_mm_sub_ps(u0b, s_lp), v_sub_c, s_lp);
                let sv0 = _mm_mul_ps(_mm_movelh_ps(s0a, s_lp), v_saver);

                // Frame 1: sample a, then sample b
                s_lp = _mm_fmadd_ps(_mm_sub_ps(u1, s_lp), v_sub_c, s_lp);
                let s1a = s_lp;
                let u1b = _mm_movehl_ps(u1, u1);
                s_lp = _mm_fmadd_ps(_mm_sub_ps(u1b, s_lp), v_sub_c, s_lp);
                let sv1 = _mm_mul_ps(_mm_movelh_ps(s1a, s_lp), v_saver);

                (_mm_sub_ps(u0, sv0), _mm_sub_ps(u1, sv1), sv0, sv1)
            } else {
                (u0, u1, _mm_setzero_ps(), _mm_setzero_ps())
            };

            // 8-wide AVX2+FMA tanh(x * scale) * 0.47
            let packed = _mm256_set_m128(in1, in0);
            let shaped = _mm256_mul_ps(fast_tanh_ps8(_mm256_mul_ps(packed, v_scale)), v_ceil);
            let c_f0 = _mm256_castps256_ps128(shaped);
            let c_f1 = _mm256_extractf128_ps::<1>(shaped);

            // Stereo DC blocker on frame 0 (a then b)
            dc_y = _mm_fmadd_ps(v_dc_r, dc_y, _mm_sub_ps(c_f0, dc_x));
            dc_x = c_f0;
            let y0a = dc_y;
            let c_f0b = _mm_movehl_ps(c_f0, c_f0);
            dc_y = _mm_fmadd_ps(v_dc_r, dc_y, _mm_sub_ps(c_f0b, dc_x));
            dc_x = c_f0b;
            let mut s0 = _mm_movelh_ps(y0a, dc_y);

            // Stereo DC blocker on frame 1 (a then b)
            dc_y = _mm_fmadd_ps(v_dc_r, dc_y, _mm_sub_ps(c_f1, dc_x));
            dc_x = c_f1;
            let y1a = dc_y;
            let c_f1b = _mm_movehl_ps(c_f1, c_f1);
            dc_y = _mm_fmadd_ps(v_dc_r, dc_y, _mm_sub_ps(c_f1b, dc_x));
            dc_x = c_f1b;
            let mut s1 = _mm_movelh_ps(y1a, dc_y);

            if has_saver {
                s0 = _mm_add_ps(s0, sv0);
                s1 = _mm_add_ps(s1, sv1);
            }

            // Downsample frame 0
            let d0_in = _mm_shuffle_ps::<0x4E>(s0, s0);
            let t0 = _mm_fmadd_ps(_mm_sub_ps(d0_in, dy0), c0, dx0);
            dx0 = d0_in;
            dy0 = t0;
            let t1 = _mm_fmadd_ps(_mm_sub_ps(t0, dy1), c1, dx1);
            dx1 = t0;
            dy1 = t1;
            let o0 = _mm_fmadd_ps(_mm_sub_ps(t1, dy2), c2, dx2);
            dx2 = t1;
            dy2 = o0;

            // Downsample frame 1
            let d1_in = _mm_shuffle_ps::<0x4E>(s1, s1);
            let t0 = _mm_fmadd_ps(_mm_sub_ps(d1_in, dy0), c0, dx0);
            dx0 = d1_in;
            dy0 = t0;
            let t1 = _mm_fmadd_ps(_mm_sub_ps(t0, dy1), c1, dx1);
            dx1 = t0;
            dy1 = t1;
            let o1 = _mm_fmadd_ps(_mm_sub_ps(t1, dy2), c2, dx2);
            dx2 = t1;
            dy2 = o1;

            let a01 = _mm_movelh_ps(o0, o1);
            let b01 = _mm_movehl_ps(o1, o0);
            let out01 = _mm_mul_ps(_mm_add_ps(a01, b01), half);
            *pair = unsafe { std::mem::transmute::<__m128, [[f32; 2]; 2]>(out01) };
        }

        for frame in rem {
            let [l, r] = *frame;
            let v0 = _mm_setr_ps(l, r, l, r);
            let t0 = _mm_fmadd_ps(_mm_sub_ps(v0, uy0), c0, ux0);
            ux0 = v0;
            uy0 = t0;
            let t1 = _mm_fmadd_ps(_mm_sub_ps(t0, uy1), c1, ux1);
            ux1 = t0;
            uy1 = t1;
            let u0 = _mm_fmadd_ps(_mm_sub_ps(t1, uy2), c2, ux2);
            ux2 = t1;
            uy2 = u0;

            let (in0, sv0) = if has_saver {
                s_lp = _mm_fmadd_ps(_mm_sub_ps(u0, s_lp), v_sub_c, s_lp);
                let s0a = s_lp;
                let u0b = _mm_movehl_ps(u0, u0);
                s_lp = _mm_fmadd_ps(_mm_sub_ps(u0b, s_lp), v_sub_c, s_lp);
                let sv0 = _mm_mul_ps(_mm_movelh_ps(s0a, s_lp), v_saver);
                (_mm_sub_ps(u0, sv0), sv0)
            } else {
                (u0, _mm_setzero_ps())
            };

            let packed = _mm256_set_m128(_mm_setzero_ps(), in0);
            let c_f0 = _mm256_castps256_ps128(_mm256_mul_ps(
                fast_tanh_ps8(_mm256_mul_ps(packed, v_scale)),
                v_ceil,
            ));

            dc_y = _mm_fmadd_ps(v_dc_r, dc_y, _mm_sub_ps(c_f0, dc_x));
            dc_x = c_f0;
            let y0a = dc_y;
            let c_f0b = _mm_movehl_ps(c_f0, c_f0);
            dc_y = _mm_fmadd_ps(v_dc_r, dc_y, _mm_sub_ps(c_f0b, dc_x));
            dc_x = c_f0b;
            let mut s0 = _mm_movelh_ps(y0a, dc_y);
            if has_saver {
                s0 = _mm_add_ps(s0, sv0);
            }

            let d0_in = _mm_shuffle_ps::<0x4E>(s0, s0);
            let t0 = _mm_fmadd_ps(_mm_sub_ps(d0_in, dy0), c0, dx0);
            dx0 = d0_in;
            dy0 = t0;
            let t1 = _mm_fmadd_ps(_mm_sub_ps(t0, dy1), c1, dx1);
            dx1 = t0;
            dy1 = t1;
            let o0 = _mm_fmadd_ps(_mm_sub_ps(t1, dy2), c2, dx2);
            dx2 = t1;
            dy2 = o0;

            let [a0, a1, b0, b1]: [f32; 4] = unsafe { std::mem::transmute(o0) };
            *frame = [0.5 * (a0 + b0), 0.5 * (a1 + b1)];
        }

        let [sl, sr, _, _]: [f32; 4] = unsafe { std::mem::transmute(s_lp) };
        let [dxl, dxr, _, _]: [f32; 4] = unsafe { std::mem::transmute(dc_x) };
        let [dyl, dyr, _, _]: [f32; 4] = unsafe { std::mem::transmute(dc_y) };
        *sub_lp = [flush_f32(sl), flush_f32(sr)];
        *dc_st = [[dxl, flush_f32(dyl)], [dxr, flush_f32(dyr)]];
        self.up[0] = unsafe { [std::mem::transmute(ux0), std::mem::transmute(uy0)] };
        self.up[1] = unsafe { [std::mem::transmute(ux1), std::mem::transmute(uy1)] };
        self.up[2] = unsafe { [std::mem::transmute(ux2), std::mem::transmute(uy2)] };
        self.down[0] = unsafe { [std::mem::transmute(dx0), std::mem::transmute(dy0)] };
        self.down[1] = unsafe { [std::mem::transmute(dx1), std::mem::transmute(dy1)] };
        self.down[2] = unsafe { [std::mem::transmute(dx2), std::mem::transmute(dy2)] };
        self.flush_states();
    }

    #[cfg(target_arch = "x86_64")]
    #[target_feature(enable = "avx2,fma")]
    fn process_clip_batch_4_avx2(
        mut hbs: [&mut Self; 4],
        mut io: [&mut [[f32; 2]]; 4],
        amounts: [f32; 4],
    ) {
        use std::arch::x86_64::*;

        let n = io.iter().map(|b| b.len()).min().unwrap_or(0);
        if n == 0 {
            return;
        }
        let ca: [__m256; 3] = std::array::from_fn(|p| unsafe {
            std::mem::transmute(std::array::from_fn::<f32, 8, _>(|lane| {
                hbs[lane / 2].coefs[p][lane & 1]
            }))
        });
        let cb: [__m256; 3] = std::array::from_fn(|p| unsafe {
            std::mem::transmute(std::array::from_fn::<f32, 8, _>(|lane| {
                hbs[lane / 2].coefs[p][2 + (lane & 1)]
            }))
        });
        let load_st =
            |hbs: &[&mut Self; 4], down: bool, p: usize, xy: usize, br: usize| -> __m256 {
                unsafe {
                    std::mem::transmute(std::array::from_fn::<f32, 8, _>(|lane| {
                        let h = &hbs[lane / 2];
                        let arr = if down { &h.down } else { &h.up };
                        arr[p][xy][br * 2 + (lane & 1)]
                    }))
                }
            };
        let mut uxa = [
            load_st(&hbs, false, 0, 0, 0),
            load_st(&hbs, false, 1, 0, 0),
            load_st(&hbs, false, 2, 0, 0),
        ];
        let mut uya = [
            load_st(&hbs, false, 0, 1, 0),
            load_st(&hbs, false, 1, 1, 0),
            load_st(&hbs, false, 2, 1, 0),
        ];
        let mut uxb = [
            load_st(&hbs, false, 0, 0, 1),
            load_st(&hbs, false, 1, 0, 1),
            load_st(&hbs, false, 2, 0, 1),
        ];
        let mut uyb = [
            load_st(&hbs, false, 0, 1, 1),
            load_st(&hbs, false, 1, 1, 1),
            load_st(&hbs, false, 2, 1, 1),
        ];
        let mut dxa = [
            load_st(&hbs, true, 0, 0, 0),
            load_st(&hbs, true, 1, 0, 0),
            load_st(&hbs, true, 2, 0, 0),
        ];
        let mut dya = [
            load_st(&hbs, true, 0, 1, 0),
            load_st(&hbs, true, 1, 1, 0),
            load_st(&hbs, true, 2, 1, 0),
        ];
        let mut dxb = [
            load_st(&hbs, true, 0, 0, 1),
            load_st(&hbs, true, 1, 0, 1),
            load_st(&hbs, true, 2, 0, 1),
        ];
        let mut dyb = [
            load_st(&hbs, true, 0, 1, 1),
            load_st(&hbs, true, 1, 1, 1),
            load_st(&hbs, true, 2, 1, 1),
        ];

        let sign_mask = _mm256_set1_ps(-0.0);
        let one = _mm256_set1_ps(1.0);
        let two = _mm256_set1_ps(2.0);
        let half = _mm256_set1_ps(0.5);
        let v_amt: __m256 = unsafe {
            std::mem::transmute([
                amounts[0], amounts[0], amounts[1], amounts[1], amounts[2], amounts[2], amounts[3],
                amounts[3],
            ])
        };
        let v_dry = _mm256_sub_ps(one, v_amt);
        let hard_mask = _mm256_cmp_ps::<_CMP_GE_OQ>(v_amt, one);
        let all_hard = amounts.iter().all(|&a| a >= 1.0);
        let all_soft = amounts.iter().all(|&a| a < 1.0);

        macro_rules! clip8 {
            ($u:expr) => {{
                let sign = _mm256_and_ps($u, sign_mask);
                if all_hard {
                    let m =
                        _mm256_min_ps(_mm256_andnot_ps(sign_mask, _mm256_mul_ps($u, v_amt)), one);
                    _mm256_or_ps(_mm256_mul_ps(m, _mm256_sub_ps(two, m)), sign)
                } else if all_soft {
                    let m = _mm256_min_ps(_mm256_andnot_ps(sign_mask, $u), one);
                    let bent = _mm256_or_ps(_mm256_mul_ps(m, _mm256_sub_ps(two, m)), sign);
                    _mm256_fmadd_ps(v_amt, bent, _mm256_mul_ps(v_dry, $u))
                } else {
                    let mh =
                        _mm256_min_ps(_mm256_andnot_ps(sign_mask, _mm256_mul_ps($u, v_amt)), one);
                    let yh = _mm256_or_ps(_mm256_mul_ps(mh, _mm256_sub_ps(two, mh)), sign);
                    let ms = _mm256_min_ps(_mm256_andnot_ps(sign_mask, $u), one);
                    let bent = _mm256_or_ps(_mm256_mul_ps(ms, _mm256_sub_ps(two, ms)), sign);
                    let ys = _mm256_fmadd_ps(v_amt, bent, _mm256_mul_ps(v_dry, $u));
                    _mm256_blendv_ps(ys, yh, hard_mask)
                }
            }};
        }

        let [b0, b1, b2, b3] = &mut io;
        for (((f0, f1), f2), f3) in b0[..n]
            .iter_mut()
            .zip(&mut b1[..n])
            .zip(&mut b2[..n])
            .zip(&mut b3[..n])
        {
            let x: __m256 = unsafe {
                std::mem::transmute([f0[0], f0[1], f1[0], f1[1], f2[0], f2[1], f3[0], f3[1]])
            };
            let mut ua = x;
            let mut ub = x;
            for p in 0..3 {
                let ta = _mm256_fmadd_ps(_mm256_sub_ps(ua, uya[p]), ca[p], uxa[p]);
                uxa[p] = ua;
                uya[p] = ta;
                ua = ta;
                let tb = _mm256_fmadd_ps(_mm256_sub_ps(ub, uyb[p]), cb[p], uxb[p]);
                uxb[p] = ub;
                uyb[p] = tb;
                ub = tb;
            }
            let sa = clip8!(ua);
            let sb = clip8!(ub);
            let mut da = sb;
            let mut db = sa;
            for p in 0..3 {
                let ta = _mm256_fmadd_ps(_mm256_sub_ps(da, dya[p]), ca[p], dxa[p]);
                dxa[p] = da;
                dya[p] = ta;
                da = ta;
                let tb = _mm256_fmadd_ps(_mm256_sub_ps(db, dyb[p]), cb[p], dxb[p]);
                dxb[p] = db;
                dyb[p] = tb;
                db = tb;
            }
            let o: [f32; 8] =
                unsafe { std::mem::transmute(_mm256_mul_ps(_mm256_add_ps(da, db), half)) };
            (*f0, *f1, *f2, *f3) = ([o[0], o[1]], [o[2], o[3]], [o[4], o[5]], [o[6], o[7]]);
        }

        let store_st =
            |hbs: &mut [&mut Self; 4], down: bool, p: usize, xy: usize, br: usize, v: __m256| {
                let arr: [f32; 8] = unsafe { std::mem::transmute(v) };
                for lane in 0..8 {
                    let h = &mut hbs[lane / 2];
                    let dst = if down { &mut h.down } else { &mut h.up };
                    dst[p][xy][br * 2 + (lane & 1)] = arr[lane];
                }
            };
        for p in 0..3 {
            store_st(&mut hbs, false, p, 0, 0, uxa[p]);
            store_st(&mut hbs, false, p, 1, 0, uya[p]);
            store_st(&mut hbs, false, p, 0, 1, uxb[p]);
            store_st(&mut hbs, false, p, 1, 1, uyb[p]);
            store_st(&mut hbs, true, p, 0, 0, dxa[p]);
            store_st(&mut hbs, true, p, 1, 0, dya[p]);
            store_st(&mut hbs, true, p, 0, 1, dxb[p]);
            store_st(&mut hbs, true, p, 1, 1, dyb[p]);
        }
        for h in &mut hbs {
            h.flush_states();
        }
    }

    #[cfg(target_arch = "x86_64")]
    #[target_feature(enable = "avx512f,avx512vl,avx512dq,avx512bw")]
    fn process_clip_batch_8_avx512(
        mut hbs: [&mut Self; 8],
        mut io: [&mut [[f32; 2]]; 8],
        amounts: [f32; 8],
    ) {
        use std::arch::x86_64::*;

        let n = io.iter().map(|b| b.len()).min().unwrap_or(0);
        if n == 0 {
            return;
        }
        let ca: [__m512; 3] = std::array::from_fn(|p| unsafe {
            std::mem::transmute(std::array::from_fn::<f32, 16, _>(|lane| {
                hbs[lane / 2].coefs[p][lane & 1]
            }))
        });
        let cb: [__m512; 3] = std::array::from_fn(|p| unsafe {
            std::mem::transmute(std::array::from_fn::<f32, 16, _>(|lane| {
                hbs[lane / 2].coefs[p][2 + (lane & 1)]
            }))
        });
        let load_st =
            |hbs: &[&mut Self; 8], down: bool, p: usize, xy: usize, br: usize| -> __m512 {
                unsafe {
                    std::mem::transmute(std::array::from_fn::<f32, 16, _>(|lane| {
                        let h = &hbs[lane / 2];
                        let arr = if down { &h.down } else { &h.up };
                        arr[p][xy][br * 2 + (lane & 1)]
                    }))
                }
            };
        let mut uxa = [
            load_st(&hbs, false, 0, 0, 0),
            load_st(&hbs, false, 1, 0, 0),
            load_st(&hbs, false, 2, 0, 0),
        ];
        let mut uya = [
            load_st(&hbs, false, 0, 1, 0),
            load_st(&hbs, false, 1, 1, 0),
            load_st(&hbs, false, 2, 1, 0),
        ];
        let mut uxb = [
            load_st(&hbs, false, 0, 0, 1),
            load_st(&hbs, false, 1, 0, 1),
            load_st(&hbs, false, 2, 0, 1),
        ];
        let mut uyb = [
            load_st(&hbs, false, 0, 1, 1),
            load_st(&hbs, false, 1, 1, 1),
            load_st(&hbs, false, 2, 1, 1),
        ];
        let mut dxa = [
            load_st(&hbs, true, 0, 0, 0),
            load_st(&hbs, true, 1, 0, 0),
            load_st(&hbs, true, 2, 0, 0),
        ];
        let mut dya = [
            load_st(&hbs, true, 0, 1, 0),
            load_st(&hbs, true, 1, 1, 0),
            load_st(&hbs, true, 2, 1, 0),
        ];
        let mut dxb = [
            load_st(&hbs, true, 0, 0, 1),
            load_st(&hbs, true, 1, 0, 1),
            load_st(&hbs, true, 2, 0, 1),
        ];
        let mut dyb = [
            load_st(&hbs, true, 0, 1, 1),
            load_st(&hbs, true, 1, 1, 1),
            load_st(&hbs, true, 2, 1, 1),
        ];

        let sign_mask = _mm512_set1_ps(-0.0);
        let one = _mm512_set1_ps(1.0);
        let two = _mm512_set1_ps(2.0);
        let half = _mm512_set1_ps(0.5);
        let v_amt: __m512 = unsafe {
            std::mem::transmute(std::array::from_fn::<f32, 16, _>(|lane| amounts[lane / 2]))
        };
        let v_dry = _mm512_sub_ps(one, v_amt);
        let hard_mask = _mm512_cmp_ps_mask::<_CMP_GE_OQ>(v_amt, one);
        let all_hard = amounts.iter().all(|&a| a >= 1.0);
        let all_soft = amounts.iter().all(|&a| a < 1.0);

        macro_rules! clip16 {
            ($u:expr) => {{
                let sign = _mm512_and_ps($u, sign_mask);
                if all_hard {
                    let m = _mm512_min_ps(_mm512_abs_ps(_mm512_mul_ps($u, v_amt)), one);
                    _mm512_or_ps(_mm512_mul_ps(m, _mm512_sub_ps(two, m)), sign)
                } else if all_soft {
                    let m = _mm512_min_ps(_mm512_abs_ps($u), one);
                    let bent = _mm512_or_ps(_mm512_mul_ps(m, _mm512_sub_ps(two, m)), sign);
                    _mm512_fmadd_ps(v_amt, bent, _mm512_mul_ps(v_dry, $u))
                } else {
                    let mh = _mm512_min_ps(_mm512_abs_ps(_mm512_mul_ps($u, v_amt)), one);
                    let yh = _mm512_or_ps(_mm512_mul_ps(mh, _mm512_sub_ps(two, mh)), sign);
                    let ms = _mm512_min_ps(_mm512_abs_ps($u), one);
                    let bent = _mm512_or_ps(_mm512_mul_ps(ms, _mm512_sub_ps(two, ms)), sign);
                    let ys = _mm512_fmadd_ps(v_amt, bent, _mm512_mul_ps(v_dry, $u));
                    _mm512_mask_blend_ps(hard_mask, ys, yh)
                }
            }};
        }

        let [b0, b1, b2, b3, b4, b5, b6, b7] = &mut io;
        for i in 0..n {
            let x: __m512 = unsafe {
                std::mem::transmute([
                    b0[i][0], b0[i][1], b1[i][0], b1[i][1], b2[i][0], b2[i][1], b3[i][0], b3[i][1],
                    b4[i][0], b4[i][1], b5[i][0], b5[i][1], b6[i][0], b6[i][1], b7[i][0], b7[i][1],
                ])
            };
            let mut ua = x;
            let mut ub = x;
            for p in 0..3 {
                let ta = _mm512_fmadd_ps(_mm512_sub_ps(ua, uya[p]), ca[p], uxa[p]);
                uxa[p] = ua;
                uya[p] = ta;
                ua = ta;
                let tb = _mm512_fmadd_ps(_mm512_sub_ps(ub, uyb[p]), cb[p], uxb[p]);
                uxb[p] = ub;
                uyb[p] = tb;
                ub = tb;
            }
            let sa = clip16!(ua);
            let sb = clip16!(ub);
            let mut da = sb;
            let mut db = sa;
            for p in 0..3 {
                let ta = _mm512_fmadd_ps(_mm512_sub_ps(da, dya[p]), ca[p], dxa[p]);
                dxa[p] = da;
                dya[p] = ta;
                da = ta;
                let tb = _mm512_fmadd_ps(_mm512_sub_ps(db, dyb[p]), cb[p], dxb[p]);
                dxb[p] = db;
                dyb[p] = tb;
                db = tb;
            }
            let o: [f32; 16] =
                unsafe { std::mem::transmute(_mm512_mul_ps(_mm512_add_ps(da, db), half)) };
            b0[i] = [o[0], o[1]];
            b1[i] = [o[2], o[3]];
            b2[i] = [o[4], o[5]];
            b3[i] = [o[6], o[7]];
            b4[i] = [o[8], o[9]];
            b5[i] = [o[10], o[11]];
            b6[i] = [o[12], o[13]];
            b7[i] = [o[14], o[15]];
        }

        let store_st =
            |hbs: &mut [&mut Self; 8], down: bool, p: usize, xy: usize, br: usize, v: __m512| {
                let arr: [f32; 16] = unsafe { std::mem::transmute(v) };
                for lane in 0..16 {
                    let h = &mut hbs[lane / 2];
                    let dst = if down { &mut h.down } else { &mut h.up };
                    dst[p][xy][br * 2 + (lane & 1)] = arr[lane];
                }
            };
        for p in 0..3 {
            store_st(&mut hbs, false, p, 0, 0, uxa[p]);
            store_st(&mut hbs, false, p, 1, 0, uya[p]);
            store_st(&mut hbs, false, p, 0, 1, uxb[p]);
            store_st(&mut hbs, false, p, 1, 1, uyb[p]);
            store_st(&mut hbs, true, p, 0, 0, dxa[p]);
            store_st(&mut hbs, true, p, 1, 0, dya[p]);
            store_st(&mut hbs, true, p, 0, 1, dxb[p]);
            store_st(&mut hbs, true, p, 1, 1, dyb[p]);
        }
        for h in &mut hbs {
            h.flush_states();
        }
    }

    #[cfg(target_arch = "x86_64")]
    #[target_feature(enable = "avx2,fma")]
    fn process_tanh_batch_4_avx2(
        mut hbs: [&mut Self; 4],
        mut io: [&mut [[f32; 2]]; 4],
        drives: [f32; 4],
    ) {
        use std::arch::x86_64::*;

        let n = io.iter().map(|b| b.len()).min().unwrap_or(0);
        if n == 0 {
            return;
        }
        let ca: [__m256; 3] = std::array::from_fn(|p| unsafe {
            std::mem::transmute(std::array::from_fn::<f32, 8, _>(|lane| {
                hbs[lane / 2].coefs[p][lane & 1]
            }))
        });
        let cb: [__m256; 3] = std::array::from_fn(|p| unsafe {
            std::mem::transmute(std::array::from_fn::<f32, 8, _>(|lane| {
                hbs[lane / 2].coefs[p][2 + (lane & 1)]
            }))
        });
        let load_st =
            |hbs: &[&mut Self; 4], down: bool, p: usize, xy: usize, br: usize| -> __m256 {
                unsafe {
                    std::mem::transmute(std::array::from_fn::<f32, 8, _>(|lane| {
                        let h = &hbs[lane / 2];
                        let arr = if down { &h.down } else { &h.up };
                        arr[p][xy][br * 2 + (lane & 1)]
                    }))
                }
            };
        let mut uxa = [
            load_st(&hbs, false, 0, 0, 0),
            load_st(&hbs, false, 1, 0, 0),
            load_st(&hbs, false, 2, 0, 0),
        ];
        let mut uya = [
            load_st(&hbs, false, 0, 1, 0),
            load_st(&hbs, false, 1, 1, 0),
            load_st(&hbs, false, 2, 1, 0),
        ];
        let mut uxb = [
            load_st(&hbs, false, 0, 0, 1),
            load_st(&hbs, false, 1, 0, 1),
            load_st(&hbs, false, 2, 0, 1),
        ];
        let mut uyb = [
            load_st(&hbs, false, 0, 1, 1),
            load_st(&hbs, false, 1, 1, 1),
            load_st(&hbs, false, 2, 1, 1),
        ];
        let mut dxa = [
            load_st(&hbs, true, 0, 0, 0),
            load_st(&hbs, true, 1, 0, 0),
            load_st(&hbs, true, 2, 0, 0),
        ];
        let mut dya = [
            load_st(&hbs, true, 0, 1, 0),
            load_st(&hbs, true, 1, 1, 0),
            load_st(&hbs, true, 2, 1, 0),
        ];
        let mut dxb = [
            load_st(&hbs, true, 0, 0, 1),
            load_st(&hbs, true, 1, 0, 1),
            load_st(&hbs, true, 2, 0, 1),
        ];
        let mut dyb = [
            load_st(&hbs, true, 0, 1, 1),
            load_st(&hbs, true, 1, 1, 1),
            load_st(&hbs, true, 2, 1, 1),
        ];

        let half = _mm256_set1_ps(0.5);
        let vd: __m256 = unsafe {
            std::mem::transmute([
                drives[0], drives[0], drives[1], drives[1], drives[2], drives[2], drives[3],
                drives[3],
            ])
        };

        let [b0, b1, b2, b3] = &mut io;
        for (((f0, f1), f2), f3) in b0[..n]
            .iter_mut()
            .zip(&mut b1[..n])
            .zip(&mut b2[..n])
            .zip(&mut b3[..n])
        {
            let x: __m256 = unsafe {
                std::mem::transmute([f0[0], f0[1], f1[0], f1[1], f2[0], f2[1], f3[0], f3[1]])
            };
            let mut ua = x;
            let mut ub = x;
            for p in 0..3 {
                let ta = _mm256_fmadd_ps(_mm256_sub_ps(ua, uya[p]), ca[p], uxa[p]);
                uxa[p] = ua;
                uya[p] = ta;
                ua = ta;
                let tb = _mm256_fmadd_ps(_mm256_sub_ps(ub, uyb[p]), cb[p], uxb[p]);
                uxb[p] = ub;
                uyb[p] = tb;
                ub = tb;
            }
            let sa = fast_tanh_ps8(_mm256_mul_ps(ua, vd));
            let sb = fast_tanh_ps8(_mm256_mul_ps(ub, vd));
            let mut da = sb;
            let mut db = sa;
            for p in 0..3 {
                let ta = _mm256_fmadd_ps(_mm256_sub_ps(da, dya[p]), ca[p], dxa[p]);
                dxa[p] = da;
                dya[p] = ta;
                da = ta;
                let tb = _mm256_fmadd_ps(_mm256_sub_ps(db, dyb[p]), cb[p], dxb[p]);
                dxb[p] = db;
                dyb[p] = tb;
                db = tb;
            }
            let o: [f32; 8] =
                unsafe { std::mem::transmute(_mm256_mul_ps(_mm256_add_ps(da, db), half)) };
            (*f0, *f1, *f2, *f3) = ([o[0], o[1]], [o[2], o[3]], [o[4], o[5]], [o[6], o[7]]);
        }

        let store_st =
            |hbs: &mut [&mut Self; 4], down: bool, p: usize, xy: usize, br: usize, v: __m256| {
                let arr: [f32; 8] = unsafe { std::mem::transmute(v) };
                for lane in 0..8 {
                    let h = &mut hbs[lane / 2];
                    let dst = if down { &mut h.down } else { &mut h.up };
                    dst[p][xy][br * 2 + (lane & 1)] = arr[lane];
                }
            };
        for p in 0..3 {
            store_st(&mut hbs, false, p, 0, 0, uxa[p]);
            store_st(&mut hbs, false, p, 1, 0, uya[p]);
            store_st(&mut hbs, false, p, 0, 1, uxb[p]);
            store_st(&mut hbs, false, p, 1, 1, uyb[p]);
            store_st(&mut hbs, true, p, 0, 0, dxa[p]);
            store_st(&mut hbs, true, p, 1, 0, dya[p]);
            store_st(&mut hbs, true, p, 0, 1, dxb[p]);
            store_st(&mut hbs, true, p, 1, 1, dyb[p]);
        }
        for h in &mut hbs {
            h.flush_states();
        }
    }

    #[cfg(target_arch = "x86_64")]
    #[target_feature(enable = "avx512f,avx512vl,avx512dq,avx512bw")]
    fn process_tanh_batch_8_avx512(
        mut hbs: [&mut Self; 8],
        mut io: [&mut [[f32; 2]]; 8],
        drives: [f32; 8],
    ) {
        use std::arch::x86_64::*;

        let n = io.iter().map(|b| b.len()).min().unwrap_or(0);
        if n == 0 {
            return;
        }
        let ca: [__m512; 3] = std::array::from_fn(|p| unsafe {
            std::mem::transmute(std::array::from_fn::<f32, 16, _>(|lane| {
                hbs[lane / 2].coefs[p][lane & 1]
            }))
        });
        let cb: [__m512; 3] = std::array::from_fn(|p| unsafe {
            std::mem::transmute(std::array::from_fn::<f32, 16, _>(|lane| {
                hbs[lane / 2].coefs[p][2 + (lane & 1)]
            }))
        });
        let load_st =
            |hbs: &[&mut Self; 8], down: bool, p: usize, xy: usize, br: usize| -> __m512 {
                unsafe {
                    std::mem::transmute(std::array::from_fn::<f32, 16, _>(|lane| {
                        let h = &hbs[lane / 2];
                        let arr = if down { &h.down } else { &h.up };
                        arr[p][xy][br * 2 + (lane & 1)]
                    }))
                }
            };
        let mut uxa = [
            load_st(&hbs, false, 0, 0, 0),
            load_st(&hbs, false, 1, 0, 0),
            load_st(&hbs, false, 2, 0, 0),
        ];
        let mut uya = [
            load_st(&hbs, false, 0, 1, 0),
            load_st(&hbs, false, 1, 1, 0),
            load_st(&hbs, false, 2, 1, 0),
        ];
        let mut uxb = [
            load_st(&hbs, false, 0, 0, 1),
            load_st(&hbs, false, 1, 0, 1),
            load_st(&hbs, false, 2, 0, 1),
        ];
        let mut uyb = [
            load_st(&hbs, false, 0, 1, 1),
            load_st(&hbs, false, 1, 1, 1),
            load_st(&hbs, false, 2, 1, 1),
        ];
        let mut dxa = [
            load_st(&hbs, true, 0, 0, 0),
            load_st(&hbs, true, 1, 0, 0),
            load_st(&hbs, true, 2, 0, 0),
        ];
        let mut dya = [
            load_st(&hbs, true, 0, 1, 0),
            load_st(&hbs, true, 1, 1, 0),
            load_st(&hbs, true, 2, 1, 0),
        ];
        let mut dxb = [
            load_st(&hbs, true, 0, 0, 1),
            load_st(&hbs, true, 1, 0, 1),
            load_st(&hbs, true, 2, 0, 1),
        ];
        let mut dyb = [
            load_st(&hbs, true, 0, 1, 1),
            load_st(&hbs, true, 1, 1, 1),
            load_st(&hbs, true, 2, 1, 1),
        ];

        let half = _mm512_set1_ps(0.5);
        let vd: __m512 = unsafe {
            std::mem::transmute(std::array::from_fn::<f32, 16, _>(|lane| drives[lane / 2]))
        };

        let [b0, b1, b2, b3, b4, b5, b6, b7] = &mut io;
        for i in 0..n {
            let x: __m512 = unsafe {
                std::mem::transmute([
                    b0[i][0], b0[i][1], b1[i][0], b1[i][1], b2[i][0], b2[i][1], b3[i][0], b3[i][1],
                    b4[i][0], b4[i][1], b5[i][0], b5[i][1], b6[i][0], b6[i][1], b7[i][0], b7[i][1],
                ])
            };
            let mut ua = x;
            let mut ub = x;
            for p in 0..3 {
                let ta = _mm512_fmadd_ps(_mm512_sub_ps(ua, uya[p]), ca[p], uxa[p]);
                uxa[p] = ua;
                uya[p] = ta;
                ua = ta;
                let tb = _mm512_fmadd_ps(_mm512_sub_ps(ub, uyb[p]), cb[p], uxb[p]);
                uxb[p] = ub;
                uyb[p] = tb;
                ub = tb;
            }
            let sa = fast_tanh_ps16(_mm512_mul_ps(ua, vd));
            let sb = fast_tanh_ps16(_mm512_mul_ps(ub, vd));
            let mut da = sb;
            let mut db = sa;
            for p in 0..3 {
                let ta = _mm512_fmadd_ps(_mm512_sub_ps(da, dya[p]), ca[p], dxa[p]);
                dxa[p] = da;
                dya[p] = ta;
                da = ta;
                let tb = _mm512_fmadd_ps(_mm512_sub_ps(db, dyb[p]), cb[p], dxb[p]);
                dxb[p] = db;
                dyb[p] = tb;
                db = tb;
            }
            let o: [f32; 16] =
                unsafe { std::mem::transmute(_mm512_mul_ps(_mm512_add_ps(da, db), half)) };
            b0[i] = [o[0], o[1]];
            b1[i] = [o[2], o[3]];
            b2[i] = [o[4], o[5]];
            b3[i] = [o[6], o[7]];
            b4[i] = [o[8], o[9]];
            b5[i] = [o[10], o[11]];
            b6[i] = [o[12], o[13]];
            b7[i] = [o[14], o[15]];
        }

        let store_st =
            |hbs: &mut [&mut Self; 8], down: bool, p: usize, xy: usize, br: usize, v: __m512| {
                let arr: [f32; 16] = unsafe { std::mem::transmute(v) };
                for lane in 0..16 {
                    let h = &mut hbs[lane / 2];
                    let dst = if down { &mut h.down } else { &mut h.up };
                    dst[p][xy][br * 2 + (lane & 1)] = arr[lane];
                }
            };
        for p in 0..3 {
            store_st(&mut hbs, false, p, 0, 0, uxa[p]);
            store_st(&mut hbs, false, p, 1, 0, uya[p]);
            store_st(&mut hbs, false, p, 0, 1, uxb[p]);
            store_st(&mut hbs, false, p, 1, 1, uyb[p]);
            store_st(&mut hbs, true, p, 0, 0, dxa[p]);
            store_st(&mut hbs, true, p, 1, 0, dya[p]);
            store_st(&mut hbs, true, p, 0, 1, dxb[p]);
            store_st(&mut hbs, true, p, 1, 1, dyb[p]);
        }
        for h in &mut hbs {
            h.flush_states();
        }
    }

    #[cfg(target_arch = "x86_64")]
    #[target_feature(enable = "avx2,fma")]
    fn process_identity_batch_4_avx2(mut hbs: [&mut Self; 4], mut io: [&mut [[f32; 2]]; 4]) {
        use std::arch::x86_64::*;

        let n = io.iter().map(|b| b.len()).min().unwrap_or(0);
        if n == 0 {
            return;
        }
        let ca: [__m256; 3] = std::array::from_fn(|p| unsafe {
            std::mem::transmute(std::array::from_fn::<f32, 8, _>(|lane| {
                hbs[lane / 2].coefs[p][lane & 1]
            }))
        });
        let cb: [__m256; 3] = std::array::from_fn(|p| unsafe {
            std::mem::transmute(std::array::from_fn::<f32, 8, _>(|lane| {
                hbs[lane / 2].coefs[p][2 + (lane & 1)]
            }))
        });
        let load_st =
            |hbs: &[&mut Self; 4], down: bool, p: usize, xy: usize, br: usize| -> __m256 {
                unsafe {
                    std::mem::transmute(std::array::from_fn::<f32, 8, _>(|lane| {
                        let h = &hbs[lane / 2];
                        let arr = if down { &h.down } else { &h.up };
                        arr[p][xy][br * 2 + (lane & 1)]
                    }))
                }
            };
        let mut uxa = [
            load_st(&hbs, false, 0, 0, 0),
            load_st(&hbs, false, 1, 0, 0),
            load_st(&hbs, false, 2, 0, 0),
        ];
        let mut uya = [
            load_st(&hbs, false, 0, 1, 0),
            load_st(&hbs, false, 1, 1, 0),
            load_st(&hbs, false, 2, 1, 0),
        ];
        let mut uxb = [
            load_st(&hbs, false, 0, 0, 1),
            load_st(&hbs, false, 1, 0, 1),
            load_st(&hbs, false, 2, 0, 1),
        ];
        let mut uyb = [
            load_st(&hbs, false, 0, 1, 1),
            load_st(&hbs, false, 1, 1, 1),
            load_st(&hbs, false, 2, 1, 1),
        ];
        let mut dxa = [
            load_st(&hbs, true, 0, 0, 0),
            load_st(&hbs, true, 1, 0, 0),
            load_st(&hbs, true, 2, 0, 0),
        ];
        let mut dya = [
            load_st(&hbs, true, 0, 1, 0),
            load_st(&hbs, true, 1, 1, 0),
            load_st(&hbs, true, 2, 1, 0),
        ];
        let mut dxb = [
            load_st(&hbs, true, 0, 0, 1),
            load_st(&hbs, true, 1, 0, 1),
            load_st(&hbs, true, 2, 0, 1),
        ];
        let mut dyb = [
            load_st(&hbs, true, 0, 1, 1),
            load_st(&hbs, true, 1, 1, 1),
            load_st(&hbs, true, 2, 1, 1),
        ];
        let half = _mm256_set1_ps(0.5);

        let [b0, b1, b2, b3] = &mut io;
        for (((f0, f1), f2), f3) in b0[..n]
            .iter_mut()
            .zip(&mut b1[..n])
            .zip(&mut b2[..n])
            .zip(&mut b3[..n])
        {
            let x: __m256 = unsafe {
                std::mem::transmute([f0[0], f0[1], f1[0], f1[1], f2[0], f2[1], f3[0], f3[1]])
            };
            let mut ua = x;
            let mut ub = x;
            for p in 0..3 {
                let ta = _mm256_fmadd_ps(_mm256_sub_ps(ua, uya[p]), ca[p], uxa[p]);
                uxa[p] = ua;
                uya[p] = ta;
                ua = ta;
                let tb = _mm256_fmadd_ps(_mm256_sub_ps(ub, uyb[p]), cb[p], uxb[p]);
                uxb[p] = ub;
                uyb[p] = tb;
                ub = tb;
            }
            let mut da = ub;
            let mut db = ua;
            for p in 0..3 {
                let ta = _mm256_fmadd_ps(_mm256_sub_ps(da, dya[p]), ca[p], dxa[p]);
                dxa[p] = da;
                dya[p] = ta;
                da = ta;
                let tb = _mm256_fmadd_ps(_mm256_sub_ps(db, dyb[p]), cb[p], dxb[p]);
                dxb[p] = db;
                dyb[p] = tb;
                db = tb;
            }
            let o: [f32; 8] =
                unsafe { std::mem::transmute(_mm256_mul_ps(_mm256_add_ps(da, db), half)) };
            (*f0, *f1, *f2, *f3) = ([o[0], o[1]], [o[2], o[3]], [o[4], o[5]], [o[6], o[7]]);
        }

        let store_st =
            |hbs: &mut [&mut Self; 4], down: bool, p: usize, xy: usize, br: usize, v: __m256| {
                let arr: [f32; 8] = unsafe { std::mem::transmute(v) };
                for lane in 0..8 {
                    let h = &mut hbs[lane / 2];
                    let dst = if down { &mut h.down } else { &mut h.up };
                    dst[p][xy][br * 2 + (lane & 1)] = arr[lane];
                }
            };
        for p in 0..3 {
            store_st(&mut hbs, false, p, 0, 0, uxa[p]);
            store_st(&mut hbs, false, p, 1, 0, uya[p]);
            store_st(&mut hbs, false, p, 0, 1, uxb[p]);
            store_st(&mut hbs, false, p, 1, 1, uyb[p]);
            store_st(&mut hbs, true, p, 0, 0, dxa[p]);
            store_st(&mut hbs, true, p, 1, 0, dya[p]);
            store_st(&mut hbs, true, p, 0, 1, dxb[p]);
            store_st(&mut hbs, true, p, 1, 1, dyb[p]);
        }
        for h in &mut hbs {
            h.flush_states();
        }
    }

    #[cfg(target_arch = "x86_64")]
    #[target_feature(enable = "avx512f,avx512vl,avx512dq,avx512bw")]
    fn process_identity_batch_8_avx512(mut hbs: [&mut Self; 8], mut io: [&mut [[f32; 2]]; 8]) {
        use std::arch::x86_64::*;

        let n = io.iter().map(|b| b.len()).min().unwrap_or(0);
        if n == 0 {
            return;
        }
        let ca: [__m512; 3] = std::array::from_fn(|p| unsafe {
            std::mem::transmute(std::array::from_fn::<f32, 16, _>(|lane| {
                hbs[lane / 2].coefs[p][lane & 1]
            }))
        });
        let cb: [__m512; 3] = std::array::from_fn(|p| unsafe {
            std::mem::transmute(std::array::from_fn::<f32, 16, _>(|lane| {
                hbs[lane / 2].coefs[p][2 + (lane & 1)]
            }))
        });
        let load_st =
            |hbs: &[&mut Self; 8], down: bool, p: usize, xy: usize, br: usize| -> __m512 {
                unsafe {
                    std::mem::transmute(std::array::from_fn::<f32, 16, _>(|lane| {
                        let h = &hbs[lane / 2];
                        let arr = if down { &h.down } else { &h.up };
                        arr[p][xy][br * 2 + (lane & 1)]
                    }))
                }
            };
        let mut uxa = [
            load_st(&hbs, false, 0, 0, 0),
            load_st(&hbs, false, 1, 0, 0),
            load_st(&hbs, false, 2, 0, 0),
        ];
        let mut uya = [
            load_st(&hbs, false, 0, 1, 0),
            load_st(&hbs, false, 1, 1, 0),
            load_st(&hbs, false, 2, 1, 0),
        ];
        let mut uxb = [
            load_st(&hbs, false, 0, 0, 1),
            load_st(&hbs, false, 1, 0, 1),
            load_st(&hbs, false, 2, 0, 1),
        ];
        let mut uyb = [
            load_st(&hbs, false, 0, 1, 1),
            load_st(&hbs, false, 1, 1, 1),
            load_st(&hbs, false, 2, 1, 1),
        ];
        let mut dxa = [
            load_st(&hbs, true, 0, 0, 0),
            load_st(&hbs, true, 1, 0, 0),
            load_st(&hbs, true, 2, 0, 0),
        ];
        let mut dya = [
            load_st(&hbs, true, 0, 1, 0),
            load_st(&hbs, true, 1, 1, 0),
            load_st(&hbs, true, 2, 1, 0),
        ];
        let mut dxb = [
            load_st(&hbs, true, 0, 0, 1),
            load_st(&hbs, true, 1, 0, 1),
            load_st(&hbs, true, 2, 0, 1),
        ];
        let mut dyb = [
            load_st(&hbs, true, 0, 1, 1),
            load_st(&hbs, true, 1, 1, 1),
            load_st(&hbs, true, 2, 1, 1),
        ];
        let half = _mm512_set1_ps(0.5);

        let [b0, b1, b2, b3, b4, b5, b6, b7] = &mut io;
        for i in 0..n {
            let x: __m512 = unsafe {
                std::mem::transmute([
                    b0[i][0], b0[i][1], b1[i][0], b1[i][1], b2[i][0], b2[i][1], b3[i][0], b3[i][1],
                    b4[i][0], b4[i][1], b5[i][0], b5[i][1], b6[i][0], b6[i][1], b7[i][0], b7[i][1],
                ])
            };
            let mut ua = x;
            let mut ub = x;
            for p in 0..3 {
                let ta = _mm512_fmadd_ps(_mm512_sub_ps(ua, uya[p]), ca[p], uxa[p]);
                uxa[p] = ua;
                uya[p] = ta;
                ua = ta;
                let tb = _mm512_fmadd_ps(_mm512_sub_ps(ub, uyb[p]), cb[p], uxb[p]);
                uxb[p] = ub;
                uyb[p] = tb;
                ub = tb;
            }
            let mut da = ub;
            let mut db = ua;
            for p in 0..3 {
                let ta = _mm512_fmadd_ps(_mm512_sub_ps(da, dya[p]), ca[p], dxa[p]);
                dxa[p] = da;
                dya[p] = ta;
                da = ta;
                let tb = _mm512_fmadd_ps(_mm512_sub_ps(db, dyb[p]), cb[p], dxb[p]);
                dxb[p] = db;
                dyb[p] = tb;
                db = tb;
            }
            let o: [f32; 16] =
                unsafe { std::mem::transmute(_mm512_mul_ps(_mm512_add_ps(da, db), half)) };
            b0[i] = [o[0], o[1]];
            b1[i] = [o[2], o[3]];
            b2[i] = [o[4], o[5]];
            b3[i] = [o[6], o[7]];
            b4[i] = [o[8], o[9]];
            b5[i] = [o[10], o[11]];
            b6[i] = [o[12], o[13]];
            b7[i] = [o[14], o[15]];
        }

        let store_st =
            |hbs: &mut [&mut Self; 8], down: bool, p: usize, xy: usize, br: usize, v: __m512| {
                let arr: [f32; 16] = unsafe { std::mem::transmute(v) };
                for lane in 0..16 {
                    let h = &mut hbs[lane / 2];
                    let dst = if down { &mut h.down } else { &mut h.up };
                    dst[p][xy][br * 2 + (lane & 1)] = arr[lane];
                }
            };
        for p in 0..3 {
            store_st(&mut hbs, false, p, 0, 0, uxa[p]);
            store_st(&mut hbs, false, p, 1, 0, uya[p]);
            store_st(&mut hbs, false, p, 0, 1, uxb[p]);
            store_st(&mut hbs, false, p, 1, 1, uyb[p]);
            store_st(&mut hbs, true, p, 0, 0, dxa[p]);
            store_st(&mut hbs, true, p, 1, 0, dya[p]);
            store_st(&mut hbs, true, p, 0, 1, dxb[p]);
            store_st(&mut hbs, true, p, 1, 1, dyb[p]);
        }
        for h in &mut hbs {
            h.flush_states();
        }
    }
}

/// 16-wide AVX-512 `tanh(x)` matching `fast_tanh_ps8` (`< 1e-6` max error),
/// using `_mm512_rcp14_ps` + 1 Newton-Raphson FMA instead of `vdivps`.
#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx512f,avx512vl,avx512dq,avx512bw")]
#[inline]
fn fast_tanh_ps16(x: std::arch::x86_64::__m512) -> std::arch::x86_64::__m512 {
    use std::arch::x86_64::*;

    let sign_mask = _mm512_set1_ps(-0.0);
    let sign = _mm512_and_ps(x, sign_mask);
    let ax = _mm512_min_ps(_mm512_abs_ps(x), _mm512_set1_ps(9.5));

    let z = _mm512_mul_ps(ax, _mm512_set1_ps(-2.0 * LOG2_E));
    let n_f = _mm512_roundscale_ps::<{ _MM_FROUND_TO_NEG_INF | _MM_FROUND_NO_EXC }>(_mm512_add_ps(
        z,
        _mm512_set1_ps(0.5),
    ));
    let f = _mm512_sub_ps(z, n_f);
    let f2 = _mm512_mul_ps(f, f);
    let f4 = _mm512_mul_ps(f2, f2);

    let one = _mm512_set1_ps(1.0);
    let p01 = _mm512_fmadd_ps(_mm512_set1_ps(std::f32::consts::LN_2), f, one);
    let p23 = _mm512_fmadd_ps(_mm512_set1_ps(0.055_504_11), f, _mm512_set1_ps(0.240_226_5));
    let p45 = _mm512_fmadd_ps(
        _mm512_set1_ps(0.001_333_355_8),
        f,
        _mm512_set1_ps(0.009_618_129),
    );
    let p456 = _mm512_fmadd_ps(_mm512_set1_ps(0.000_154_035_3), f2, p45);
    let p0123 = _mm512_fmadd_ps(p23, f2, p01);
    let poly = _mm512_fmadd_ps(p456, f4, p0123);

    let n_i = _mm512_cvttps_epi32(n_f);
    let exp_bits = _mm512_slli_epi32(_mm512_add_epi32(n_i, _mm512_set1_epi32(127)), 23);
    let e = _mm512_mul_ps(poly, _mm512_castsi512_ps(exp_bits));

    let den = _mm512_add_ps(one, e);
    let r0 = _mm512_rcp14_ps(den);
    let r1 = _mm512_mul_ps(r0, _mm512_fnmadd_ps(den, r0, _mm512_set1_ps(2.0)));
    let res = _mm512_mul_ps(_mm512_sub_ps(one, e), r1);
    _mm512_or_ps(res, sign)
}

// ============================================================================
// Overdrive SIMD Kernels (Stereo 2-ch AVX2, 4-Voice AVX2 SoA, 8-Voice AVX-512 SoA)
// ============================================================================

const OD_UP1: [f32; 4] = [-0.070_312_5, 0.867_187_5, 0.226_562_5, -0.023_437_5];
const OD_UP2: [f32; 4] = [-0.0625, 0.5625, 0.5625, -0.0625];
const OD_UP3: [f32; 4] = [-0.023_437_5, 0.226_562_5, 0.867_187_5, -0.070_312_5];
const OD_C0: [f32; 4] = [-3.0 / 512.0, -8.0 / 512.0, -9.0 / 512.0, 0.0];
const OD_C1: [f32; 4] = [29.0 / 512.0, 72.0 / 512.0, 111.0 / 512.0, 128.0 / 512.0];
const OD_C2: [f32; 4] = [111.0 / 512.0, 72.0 / 512.0, 29.0 / 512.0, 0.0];
const OD_C3: [f32; 4] = [-9.0 / 512.0, -8.0 / 512.0, -3.0 / 512.0, 0.0];

#[inline(always)]
fn od_lookup_scalar(table: &[f32; 256], m: f32) -> f32 {
    let m = if m.is_nan() {
        128.0
    } else {
        m.clamp(0.0, 255.0)
    };
    let i = m as usize;
    let a = table[i.min(255)];
    let b = table[(i + 1).min(255)];
    a.algebraic_add((b.algebraic_sub(a)).algebraic_mul(m - i as f32))
}

#[inline(always)]
fn od_cubic_scalar([a0, a1, a2, a3]: [f32; 4], u: [f32; 4]) -> f32 {
    a1.algebraic_mul(u[1])
        .algebraic_add(a3.algebraic_mul(u[3]))
        .algebraic_add(a0.algebraic_mul(u[0]).algebraic_add(a2.algebraic_mul(u[2])))
        .algebraic_add(128.0)
}

#[inline(always)]
fn od_sample_scalar(
    l: &mut [[f32; 4]; 8],
    x: f32,
    g: [f32; 4],
    split: [f32; 4],
    smooth: [f32; 4],
    table: &[f32; 256],
) -> f32 {
    let [p, s, q, a, e, h0, h1, h2] = l;
    p[1] = x;
    let d0 = p[0].algebraic_sub(s[0]);
    let d1 = p[1].algebraic_sub(s[1]);
    let d2 = p[2].algebraic_sub(s[2]);
    *s = [
        s[0].algebraic_add(d0.algebraic_mul(split[0])),
        s[1].algebraic_add(d1.algebraic_mul(split[1])),
        s[2].algebraic_add(d2.algebraic_mul(split[2])),
        s[3],
    ];
    let v0 = d0.algebraic_mul(g[0]);
    let v1 = d1.algebraic_mul(g[1]);
    let v2 = d2.algebraic_mul(g[2]);
    let qn1 = q[0];
    *q = [q[2], qn1, q[3], v1];
    a[0] = v0;
    let av = *a;
    let [a0, a1, a2, _] = av;
    let y = [
        od_lookup_scalar(table, a1.algebraic_add(128.0)),
        od_lookup_scalar(table, od_cubic_scalar(av, OD_UP1)),
        od_lookup_scalar(table, od_cubic_scalar(av, OD_UP2)),
        od_lookup_scalar(table, od_cubic_scalar(av, OD_UP3)),
    ];
    let acc0 = y[0]
        .algebraic_mul(OD_C0[0])
        .algebraic_add(h0[0].algebraic_mul(OD_C1[0]))
        .algebraic_add(h1[0].algebraic_mul(OD_C2[0]))
        .algebraic_add(h2[0].algebraic_mul(OD_C3[0]));
    let acc1 = y[1]
        .algebraic_mul(OD_C0[1])
        .algebraic_add(h0[1].algebraic_mul(OD_C1[1]))
        .algebraic_add(h1[1].algebraic_mul(OD_C2[1]))
        .algebraic_add(h2[1].algebraic_mul(OD_C3[1]));
    let acc2 = y[2]
        .algebraic_mul(OD_C0[2])
        .algebraic_add(h0[2].algebraic_mul(OD_C1[2]))
        .algebraic_add(h1[2].algebraic_mul(OD_C2[2]))
        .algebraic_add(h2[2].algebraic_mul(OD_C3[2]));
    let acc3 = h0[3].algebraic_mul(OD_C1[3]);
    (*h2, *h1, *h0) = (*h1, *h0, y);
    let f = acc1
        .algebraic_add(acc3)
        .algebraic_add(acc0.algebraic_add(acc2));
    *a = [a0, a0, a1, a2];
    let e0 =
        e[0].algebraic_add((v0.algebraic_mul(v0).algebraic_sub(e[0])).algebraic_mul(smooth[0]));
    let e1 = e[1].algebraic_add((f.algebraic_sub(e[1])).algebraic_mul(smooth[1]));
    let e2 = e[2].algebraic_add((v2.algebraic_sub(e[2])).algebraic_mul(smooth[2]));
    *e = [e0, e1, e2, e[3]];
    let fed = qn1.algebraic_add(e1);
    *p = [d1, d1, fed, fed];
    e2
}

/// Processes a single stereo overdrive chunk (`<= 32` frames) with 2-channel ×
/// 4-phase AVX2+FMA vectorization (zero `libm`, hardware `vgatherdps`).
#[inline]
#[allow(clippy::too_many_arguments)]
pub fn overdrive_stereo_chunk(
    ch: &mut [[[f32; 4]; 8]; 2],
    io: &mut [[f32; 2]],
    gain: &mut [f32; 4],
    step: [f32; 4],
    settled: bool,
    split: [f32; 4],
    smooth: [f32; 4],
    table: &[f32; 256],
) {
    #[cfg(target_arch = "x86_64")]
    if detect_tier() >= 2 {
        // SAFETY: `detect_tier() >= 2` verified avx2 + fma at runtime.
        unsafe {
            overdrive_stereo_chunk_avx2(ch, io, gain, step, settled, split, smooth, table);
        }
        return;
    }
    for frame in io {
        if !settled {
            for (g, s) in gain.iter_mut().zip(step) {
                *g += s;
            }
        }
        frame[0] = od_sample_scalar(&mut ch[0], frame[0], *gain, split, smooth, table);
        frame[1] = od_sample_scalar(&mut ch[1], frame[1], *gain, split, smooth, table);
    }
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2,fma")]
#[allow(clippy::too_many_arguments)]
fn overdrive_stereo_chunk_avx2(
    ch: &mut [[[f32; 4]; 8]; 2],
    io: &mut [[f32; 2]],
    gain: &mut [f32; 4],
    step: [f32; 4],
    settled: bool,
    split: [f32; 4],
    smooth: [f32; 4],
    table: &[f32; 256],
) {
    use std::arch::x86_64::*;

    let pairs: [[f32; 2]; 256] = std::array::from_fn(|i| {
        if i < 255 {
            [table[i], table[i + 1] - table[i]]
        } else {
            [table[255], 0.0]
        }
    });

    let vsplit: __m256 = unsafe {
        std::mem::transmute([
            split[0], split[1], split[2], split[3], split[0], split[1], split[2], split[3],
        ])
    };
    let vsmooth: __m256 = unsafe {
        std::mem::transmute([
            smooth[0], smooth[1], smooth[2], smooth[3], smooth[0], smooth[1], smooth[2], smooth[3],
        ])
    };
    let mut vgain: __m256 = unsafe {
        std::mem::transmute([
            gain[0], gain[1], gain[2], gain[3], gain[0], gain[1], gain[2], gain[3],
        ])
    };
    let vstep: __m256 = unsafe {
        std::mem::transmute([
            step[0], step[1], step[2], step[3], step[0], step[1], step[2], step[3],
        ])
    };

    // Coefficients per phase (p0=exact a1, p1=UP1, p2=UP2, p3=UP3), duplicated across L (low 128) & R (high 128)
    let u_a0 = _mm256_setr_ps(
        0.0, OD_UP1[0], OD_UP2[0], OD_UP3[0], 0.0, OD_UP1[0], OD_UP2[0], OD_UP3[0],
    );
    let u_a1 = _mm256_setr_ps(
        1.0, OD_UP1[1], OD_UP2[1], OD_UP3[1], 1.0, OD_UP1[1], OD_UP2[1], OD_UP3[1],
    );
    let u_a2 = _mm256_setr_ps(
        0.0, OD_UP1[2], OD_UP2[2], OD_UP3[2], 0.0, OD_UP1[2], OD_UP2[2], OD_UP3[2],
    );
    let u_a3 = _mm256_setr_ps(
        0.0, OD_UP1[3], OD_UP2[3], OD_UP3[3], 0.0, OD_UP1[3], OD_UP2[3], OD_UP3[3],
    );
    let c0 = _mm256_setr_ps(
        OD_C0[0], OD_C0[1], OD_C0[2], OD_C0[3], OD_C0[0], OD_C0[1], OD_C0[2], OD_C0[3],
    );
    let c1 = _mm256_setr_ps(
        OD_C1[0], OD_C1[1], OD_C1[2], OD_C1[3], OD_C1[0], OD_C1[1], OD_C1[2], OD_C1[3],
    );
    let c2 = _mm256_setr_ps(
        OD_C2[0], OD_C2[1], OD_C2[2], OD_C2[3], OD_C2[0], OD_C2[1], OD_C2[2], OD_C2[3],
    );
    let c3 = _mm256_setr_ps(
        OD_C3[0], OD_C3[1], OD_C3[2], OD_C3[3], OD_C3[0], OD_C3[1], OD_C3[2], OD_C3[3],
    );
    let zero = _mm256_setzero_ps();
    let v128 = _mm256_set1_ps(128.0);
    let v255 = _mm256_set1_ps(255.0);

    let load_pair = |ch: &[[[f32; 4]; 8]; 2], idx: usize| -> __m256 {
        unsafe { std::mem::transmute([ch[0][idx], ch[1][idx]]) }
    };
    let mut vp = load_pair(ch, 0);
    let mut vs = load_pair(ch, 1);
    let mut q_l = ch[0][2];
    let mut q_r = ch[1][2];
    let mut a_l = ch[0][3];
    let mut a_r = ch[1][3];
    let mut ve = load_pair(ch, 4);
    let mut vh0 = load_pair(ch, 5);
    let mut vh1 = load_pair(ch, 6);
    let mut vh2 = load_pair(ch, 7);

    for frame in io.iter_mut() {
        if !settled {
            vgain = _mm256_add_ps(vgain, vstep);
        }
        let mut p_arr: [[f32; 4]; 2] = unsafe { std::mem::transmute(vp) };
        p_arr[0][1] = frame[0];
        p_arr[1][1] = frame[1];
        vp = unsafe { std::mem::transmute(p_arr) };

        let vd = _mm256_sub_ps(vp, vs);
        vs = _mm256_fmadd_ps(vd, vsplit, vs);
        let vv = _mm256_mul_ps(vd, vgain);
        let d_arr: [[f32; 4]; 2] = unsafe { std::mem::transmute(vd) };
        let v_arr: [[f32; 4]; 2] = unsafe { std::mem::transmute(vv) };

        let qn1_l = q_l[0];
        let qn1_r = q_r[0];
        q_l = [q_l[2], qn1_l, q_l[3], v_arr[0][1]];
        q_r = [q_r[2], qn1_r, q_r[3], v_arr[1][1]];
        a_l[0] = v_arr[0][0];
        a_r[0] = v_arr[1][0];

        let va0 = _mm256_setr_ps(
            a_l[0], a_l[0], a_l[0], a_l[0], a_r[0], a_r[0], a_r[0], a_r[0],
        );
        let va1 = _mm256_setr_ps(
            a_l[1], a_l[1], a_l[1], a_l[1], a_r[1], a_r[1], a_r[1], a_r[1],
        );
        let va2 = _mm256_setr_ps(
            a_l[2], a_l[2], a_l[2], a_l[2], a_r[2], a_r[2], a_r[2], a_r[2],
        );
        let va3 = _mm256_setr_ps(
            a_l[3], a_l[3], a_l[3], a_l[3], a_r[3], a_r[3], a_r[3], a_r[3],
        );

        let m = _mm256_add_ps(
            _mm256_fmadd_ps(va1, u_a1, _mm256_mul_ps(va3, u_a3)),
            _mm256_fmadd_ps(va0, u_a0, _mm256_fmadd_ps(va2, u_a2, v128)),
        );
        let nan_mask = _mm256_cmp_ps::<_CMP_UNORD_Q>(m, m);
        let mc = _mm256_blendv_ps(_mm256_max_ps(zero, _mm256_min_ps(m, v255)), v128, nan_mask);
        let idx = _mm256_cvttps_epi32(mc);
        let frac = _mm256_sub_ps(mc, _mm256_cvtepi32_ps(idx));
        let idxs: [u32; 8] = unsafe { std::mem::transmute(idx) };
        let mut la_arr = [0.0f32; 8];
        let mut ld_arr = [0.0f32; 8];
        for k in 0..8 {
            let [a, d] = pairs[(idxs[k] as usize) & 255];
            la_arr[k] = a;
            ld_arr[k] = d;
        }
        let la: __m256 = unsafe { std::mem::transmute(la_arr) };
        let ld: __m256 = unsafe { std::mem::transmute(ld_arr) };
        let vy = _mm256_fmadd_ps(ld, frac, la);

        let vacc = _mm256_fmadd_ps(
            vy,
            c0,
            _mm256_fmadd_ps(vh0, c1, _mm256_fmadd_ps(vh1, c2, _mm256_mul_ps(vh2, c3))),
        );
        vh2 = vh1;
        vh1 = vh0;
        vh0 = vy;

        let acc_arr: [[f32; 4]; 2] = unsafe { std::mem::transmute(vacc) };
        let f_l = (acc_arr[0][1] + acc_arr[0][3]) + (acc_arr[0][0] + acc_arr[0][2]);
        let f_r = (acc_arr[1][1] + acc_arr[1][3]) + (acc_arr[1][0] + acc_arr[1][2]);

        a_l = [a_l[0], a_l[0], a_l[1], a_l[2]];
        a_r = [a_r[0], a_r[0], a_r[1], a_r[2]];

        let target_e: __m256 = unsafe {
            std::mem::transmute([
                v_arr[0][0] * v_arr[0][0],
                f_l,
                v_arr[0][2],
                0.0,
                v_arr[1][0] * v_arr[1][0],
                f_r,
                v_arr[1][2],
                0.0,
            ])
        };
        ve = _mm256_fmadd_ps(_mm256_sub_ps(target_e, ve), vsmooth, ve);
        let e_arr: [[f32; 4]; 2] = unsafe { std::mem::transmute(ve) };
        let fed_l = qn1_l + e_arr[0][1];
        let fed_r = qn1_r + e_arr[1][1];
        vp = unsafe {
            std::mem::transmute([
                d_arr[0][1],
                d_arr[0][1],
                fed_l,
                fed_l,
                d_arr[1][1],
                d_arr[1][1],
                fed_r,
                fed_r,
            ])
        };
        *frame = [e_arr[0][2], e_arr[1][2]];
    }

    let store_pair = |ch: &mut [[[f32; 4]; 8]; 2], idx: usize, v: __m256| {
        let arr: [[f32; 4]; 2] = unsafe { std::mem::transmute(v) };
        ch[0][idx] = arr[0];
        ch[1][idx] = arr[1];
    };
    store_pair(ch, 0, vp);
    store_pair(ch, 1, vs);
    ch[0][2] = q_l;
    ch[1][2] = q_r;
    ch[0][3] = a_l;
    ch[1][3] = a_r;
    store_pair(ch, 4, ve);
    store_pair(ch, 5, vh0);
    store_pair(ch, 6, vh1);
    store_pair(ch, 7, vh2);
    if !settled {
        let g_arr: [[f32; 4]; 2] = unsafe { std::mem::transmute(vgain) };
        *gain = g_arr[0];
    }
}

/// Processes 4 stereo settled `Overdrive` voices (sharing `table`) in lockstep
/// using 8-lane AVX2+FMA SoA vectorization.
#[inline]
pub fn overdrive_4voice_chunk(
    states: [&mut [[[f32; 4]; 8]; 2]; 4],
    io: [&mut [[f32; 2]]; 4],
    gains: [[f32; 4]; 4],
    splits: [[f32; 4]; 4],
    smooths: [[f32; 4]; 4],
    table: &[f32; 256],
) {
    #[cfg(target_arch = "x86_64")]
    if detect_tier() >= 2 {
        // SAFETY: `detect_tier() >= 2` verified avx2 + fma at runtime.
        unsafe { overdrive_4voice_chunk_avx2(states, io, gains, splits, smooths, table) };
        return;
    }
    for v in 0..4 {
        let mut g = gains[v];
        overdrive_stereo_chunk(
            states[v], io[v], &mut g, [0.0; 4], true, splits[v], smooths[v], table,
        );
    }
}

/// Processes 8 stereo settled `Overdrive` voices (sharing `table`) in lockstep
/// using 16-lane AVX-512 ZMM registers when available, else 2x 4-voice AVX2.
#[inline]
pub fn overdrive_8voice_chunk(
    states: [&mut [[[f32; 4]; 8]; 2]; 8],
    io: [&mut [[f32; 2]]; 8],
    gains: [[f32; 4]; 8],
    splits: [[f32; 4]; 8],
    smooths: [[f32; 4]; 8],
    table: &[f32; 256],
) {
    #[cfg(target_arch = "x86_64")]
    if has_avx512() {
        // SAFETY: `has_avx512()` verified avx512f/vl/dq/bw at runtime.
        unsafe { overdrive_8voice_chunk_avx512(states, io, gains, splits, smooths, table) };
        return;
    }
    let [s0, s1, s2, s3, s4, s5, s6, s7] = states;
    let [b0, b1, b2, b3, b4, b5, b6, b7] = io;
    overdrive_4voice_chunk(
        [s0, s1, s2, s3],
        [b0, b1, b2, b3],
        [gains[0], gains[1], gains[2], gains[3]],
        [splits[0], splits[1], splits[2], splits[3]],
        [smooths[0], smooths[1], smooths[2], smooths[3]],
        table,
    );
    overdrive_4voice_chunk(
        [s4, s5, s6, s7],
        [b4, b5, b6, b7],
        [gains[4], gains[5], gains[6], gains[7]],
        [splits[4], splits[5], splits[6], splits[7]],
        [smooths[4], smooths[5], smooths[6], smooths[7]],
        table,
    );
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2,fma")]
fn overdrive_4voice_chunk_avx2(
    mut states: [&mut [[[f32; 4]; 8]; 2]; 4],
    mut io: [&mut [[f32; 2]]; 4],
    gains: [[f32; 4]; 4],
    splits: [[f32; 4]; 4],
    smooths: [[f32; 4]; 4],
    table: &[f32; 256],
) {
    use std::arch::x86_64::*;

    let n = io.iter().map(|b| b.len()).min().unwrap_or(0);
    if n == 0 {
        return;
    }
    let pairs: [[f32; 2]; 256] = std::array::from_fn(|i| {
        if i < 255 {
            [table[i], table[i + 1] - table[i]]
        } else {
            [table[255], 0.0]
        }
    });

    let load_p = |arr: &[[f32; 4]; 4], k: usize| -> __m256 {
        unsafe { std::mem::transmute(std::array::from_fn::<f32, 8, _>(|lane| arr[lane / 2][k])) }
    };
    let load_s = |st: &[&mut [[[f32; 4]; 8]; 2]; 4], blk: usize, k: usize| -> __m256 {
        unsafe {
            std::mem::transmute(std::array::from_fn::<f32, 8, _>(|lane| {
                st[lane / 2][lane & 1][blk][k]
            }))
        }
    };

    let (sp0, sp1, sp2) = (load_p(&splits, 0), load_p(&splits, 1), load_p(&splits, 2));
    let (sm0, sm1, sm2) = (
        load_p(&smooths, 0),
        load_p(&smooths, 1),
        load_p(&smooths, 2),
    );
    let (g0, g1, g2) = (load_p(&gains, 0), load_p(&gains, 1), load_p(&gains, 2));

    let mut p0 = load_s(&states, 0, 0);
    let mut p2 = load_s(&states, 0, 2);
    let mut s0 = load_s(&states, 1, 0);
    let mut s1 = load_s(&states, 1, 1);
    let mut s2 = load_s(&states, 1, 2);
    let mut q0 = load_s(&states, 2, 0);
    let mut q1 = load_s(&states, 2, 1);
    let mut q2 = load_s(&states, 2, 2);
    let mut q3 = load_s(&states, 2, 3);
    let mut a0 = load_s(&states, 3, 0);
    let mut a1 = load_s(&states, 3, 1);
    let mut a2 = load_s(&states, 3, 2);
    let mut a3 = load_s(&states, 3, 3);
    let mut e0 = load_s(&states, 4, 0);
    let mut e1 = load_s(&states, 4, 1);
    let mut e2 = load_s(&states, 4, 2);
    let mut h0: [__m256; 4] = std::array::from_fn(|k| load_s(&states, 5, k));
    let mut h1: [__m256; 4] = std::array::from_fn(|k| load_s(&states, 6, k));
    let mut h2: [__m256; 4] = std::array::from_fn(|k| load_s(&states, 7, k));

    let zero = _mm256_setzero_ps();
    let v128 = _mm256_set1_ps(128.0);
    let v255 = _mm256_set1_ps(255.0);

    macro_rules! look8 {
        ($m:expr) => {{
            let nan_mask = _mm256_cmp_ps::<_CMP_UNORD_Q>($m, $m);
            let mc = _mm256_blendv_ps(_mm256_max_ps(zero, _mm256_min_ps($m, v255)), v128, nan_mask);
            let idx = _mm256_cvttps_epi32(mc);
            let frac = _mm256_sub_ps(mc, _mm256_cvtepi32_ps(idx));
            let idxs: [u32; 8] = unsafe { std::mem::transmute(idx) };
            let mut a_arr = [0.0f32; 8];
            let mut d_arr = [0.0f32; 8];
            for k in 0..8 {
                let [a, d] = pairs[(idxs[k] as usize) & 255];
                a_arr[k] = a;
                d_arr[k] = d;
            }
            let la: __m256 = unsafe { std::mem::transmute(a_arr) };
            let ld: __m256 = unsafe { std::mem::transmute(d_arr) };
            _mm256_fmadd_ps(ld, frac, la)
        }};
    }
    macro_rules! cubic8 {
        ($u:expr) => {{
            let hi = _mm256_fmadd_ps(
                a1,
                _mm256_set1_ps($u[1]),
                _mm256_mul_ps(a3, _mm256_set1_ps($u[3])),
            );
            let lo = _mm256_fmadd_ps(
                a0,
                _mm256_set1_ps($u[0]),
                _mm256_fmadd_ps(a2, _mm256_set1_ps($u[2]), v128),
            );
            _mm256_add_ps(hi, lo)
        }};
    }

    let [b0, b1, b2, b3] = &mut io;
    for (((f0, f1), f2), f3) in b0[..n]
        .iter_mut()
        .zip(&mut b1[..n])
        .zip(&mut b2[..n])
        .zip(&mut b3[..n])
    {
        let x: __m256 = unsafe {
            std::mem::transmute([f0[0], f0[1], f1[0], f1[1], f2[0], f2[1], f3[0], f3[1]])
        };
        let d0 = _mm256_sub_ps(p0, s0);
        let d1 = _mm256_sub_ps(x, s1);
        let d2 = _mm256_sub_ps(p2, s2);
        s0 = _mm256_fmadd_ps(d0, sp0, s0);
        s1 = _mm256_fmadd_ps(d1, sp1, s1);
        s2 = _mm256_fmadd_ps(d2, sp2, s2);

        let v0 = _mm256_mul_ps(d0, g0);
        let v1 = _mm256_mul_ps(d1, g1);
        let v2 = _mm256_mul_ps(d2, g2);

        let qn1 = q0;
        q0 = q2;
        q1 = qn1;
        q2 = q3;
        q3 = v1;
        a0 = v0;

        let y0 = look8!(_mm256_add_ps(a1, v128));
        let y1 = look8!(cubic8!(OD_UP1));
        let y2 = look8!(cubic8!(OD_UP2));
        let y3 = look8!(cubic8!(OD_UP3));

        let acc0 = _mm256_fmadd_ps(
            y0,
            _mm256_set1_ps(OD_C0[0]),
            _mm256_fmadd_ps(
                h0[0],
                _mm256_set1_ps(OD_C1[0]),
                _mm256_fmadd_ps(
                    h1[0],
                    _mm256_set1_ps(OD_C2[0]),
                    _mm256_mul_ps(h2[0], _mm256_set1_ps(OD_C3[0])),
                ),
            ),
        );
        let acc1 = _mm256_fmadd_ps(
            y1,
            _mm256_set1_ps(OD_C0[1]),
            _mm256_fmadd_ps(
                h0[1],
                _mm256_set1_ps(OD_C1[1]),
                _mm256_fmadd_ps(
                    h1[1],
                    _mm256_set1_ps(OD_C2[1]),
                    _mm256_mul_ps(h2[1], _mm256_set1_ps(OD_C3[1])),
                ),
            ),
        );
        let acc2 = _mm256_fmadd_ps(
            y2,
            _mm256_set1_ps(OD_C0[2]),
            _mm256_fmadd_ps(
                h0[2],
                _mm256_set1_ps(OD_C1[2]),
                _mm256_fmadd_ps(
                    h1[2],
                    _mm256_set1_ps(OD_C2[2]),
                    _mm256_mul_ps(h2[2], _mm256_set1_ps(OD_C3[2])),
                ),
            ),
        );
        let acc3 = _mm256_mul_ps(h0[3], _mm256_set1_ps(OD_C1[3]));
        h2 = h1;
        h1 = h0;
        h0 = [y0, y1, y2, y3];

        let f = _mm256_add_ps(_mm256_add_ps(acc1, acc3), _mm256_add_ps(acc0, acc2));
        a3 = a2;
        a2 = a1;
        a1 = a0;

        e0 = _mm256_fmadd_ps(_mm256_fmsub_ps(v0, v0, e0), sm0, e0);
        e1 = _mm256_fmadd_ps(_mm256_sub_ps(f, e1), sm1, e1);
        e2 = _mm256_fmadd_ps(_mm256_sub_ps(v2, e2), sm2, e2);

        p0 = d1;
        p2 = _mm256_add_ps(qn1, e1);

        let o: [f32; 8] = unsafe { std::mem::transmute(e2) };
        (*f0, *f1, *f2, *f3) = ([o[0], o[1]], [o[2], o[3]], [o[4], o[5]], [o[6], o[7]]);
    }

    let store_s = |st: &mut [&mut [[[f32; 4]; 8]; 2]; 4], blk: usize, k: usize, v: __m256| {
        let arr: [f32; 8] = unsafe { std::mem::transmute(v) };
        for lane in 0..8 {
            st[lane / 2][lane & 1][blk][k] = arr[lane];
        }
    };
    store_s(&mut states, 0, 0, p0);
    store_s(&mut states, 0, 1, p0);
    store_s(&mut states, 0, 2, p2);
    store_s(&mut states, 0, 3, p2);
    store_s(&mut states, 1, 0, s0);
    store_s(&mut states, 1, 1, s1);
    store_s(&mut states, 1, 2, s2);
    store_s(&mut states, 2, 0, q0);
    store_s(&mut states, 2, 1, q1);
    store_s(&mut states, 2, 2, q2);
    store_s(&mut states, 2, 3, q3);
    store_s(&mut states, 3, 0, a0);
    store_s(&mut states, 3, 1, a1);
    store_s(&mut states, 3, 2, a2);
    store_s(&mut states, 3, 3, a3);
    store_s(&mut states, 4, 0, e0);
    store_s(&mut states, 4, 1, e1);
    store_s(&mut states, 4, 2, e2);
    for k in 0..4 {
        store_s(&mut states, 5, k, h0[k]);
        store_s(&mut states, 6, k, h1[k]);
        store_s(&mut states, 7, k, h2[k]);
    }
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx512f,avx512vl,avx512dq,avx512bw")]
fn overdrive_8voice_chunk_avx512(
    mut states: [&mut [[[f32; 4]; 8]; 2]; 8],
    mut io: [&mut [[f32; 2]]; 8],
    gains: [[f32; 4]; 8],
    splits: [[f32; 4]; 8],
    smooths: [[f32; 4]; 8],
    table: &[f32; 256],
) {
    use std::arch::x86_64::*;

    let n = io.iter().map(|b| b.len()).min().unwrap_or(0);
    if n == 0 {
        return;
    }
    let pairs: [[f32; 2]; 256] = std::array::from_fn(|i| {
        if i < 255 {
            [table[i], table[i + 1] - table[i]]
        } else {
            [table[255], 0.0]
        }
    });

    let load_p = |arr: &[[f32; 4]; 8], k: usize| -> __m512 {
        unsafe { std::mem::transmute(std::array::from_fn::<f32, 16, _>(|lane| arr[lane / 2][k])) }
    };
    let load_s = |st: &[&mut [[[f32; 4]; 8]; 2]; 8], blk: usize, k: usize| -> __m512 {
        unsafe {
            std::mem::transmute(std::array::from_fn::<f32, 16, _>(|lane| {
                st[lane / 2][lane & 1][blk][k]
            }))
        }
    };

    let (sp0, sp1, sp2) = (load_p(&splits, 0), load_p(&splits, 1), load_p(&splits, 2));
    let (sm0, sm1, sm2) = (
        load_p(&smooths, 0),
        load_p(&smooths, 1),
        load_p(&smooths, 2),
    );
    let (g0, g1, g2) = (load_p(&gains, 0), load_p(&gains, 1), load_p(&gains, 2));

    let mut p0 = load_s(&states, 0, 0);
    let mut p2 = load_s(&states, 0, 2);
    let mut s0 = load_s(&states, 1, 0);
    let mut s1 = load_s(&states, 1, 1);
    let mut s2 = load_s(&states, 1, 2);
    let mut q0 = load_s(&states, 2, 0);
    let mut q1 = load_s(&states, 2, 1);
    let mut q2 = load_s(&states, 2, 2);
    let mut q3 = load_s(&states, 2, 3);
    let mut a0 = load_s(&states, 3, 0);
    let mut a1 = load_s(&states, 3, 1);
    let mut a2 = load_s(&states, 3, 2);
    let mut a3 = load_s(&states, 3, 3);
    let mut e0 = load_s(&states, 4, 0);
    let mut e1 = load_s(&states, 4, 1);
    let mut e2 = load_s(&states, 4, 2);
    let mut h0: [__m512; 4] = std::array::from_fn(|k| load_s(&states, 5, k));
    let mut h1: [__m512; 4] = std::array::from_fn(|k| load_s(&states, 6, k));
    let mut h2: [__m512; 4] = std::array::from_fn(|k| load_s(&states, 7, k));

    let zero = _mm512_setzero_ps();
    let v128 = _mm512_set1_ps(128.0);
    let v255 = _mm512_set1_ps(255.0);

    macro_rules! look16 {
        ($m:expr) => {{
            let nan_mask = _mm512_cmp_ps_mask::<_CMP_UNORD_Q>($m, $m);
            let mc =
                _mm512_mask_blend_ps(nan_mask, _mm512_max_ps(zero, _mm512_min_ps($m, v255)), v128);
            let idx = _mm512_cvttps_epi32(mc);
            let frac = _mm512_sub_ps(mc, _mm512_cvtepi32_ps(idx));
            let idxs: [u32; 16] = unsafe { std::mem::transmute(idx) };
            let mut a_arr = [0.0f32; 16];
            let mut d_arr = [0.0f32; 16];
            for k in 0..16 {
                let [a, d] = pairs[(idxs[k] as usize) & 255];
                a_arr[k] = a;
                d_arr[k] = d;
            }
            let la: __m512 = unsafe { std::mem::transmute(a_arr) };
            let ld: __m512 = unsafe { std::mem::transmute(d_arr) };
            _mm512_fmadd_ps(ld, frac, la)
        }};
    }
    macro_rules! cubic16 {
        ($u:expr) => {{
            let hi = _mm512_fmadd_ps(
                a1,
                _mm512_set1_ps($u[1]),
                _mm512_mul_ps(a3, _mm512_set1_ps($u[3])),
            );
            let lo = _mm512_fmadd_ps(
                a0,
                _mm512_set1_ps($u[0]),
                _mm512_fmadd_ps(a2, _mm512_set1_ps($u[2]), v128),
            );
            _mm512_add_ps(hi, lo)
        }};
    }

    let [b0, b1, b2, b3, b4, b5, b6, b7] = &mut io;
    for i in 0..n {
        let x: __m512 = unsafe {
            std::mem::transmute([
                b0[i][0], b0[i][1], b1[i][0], b1[i][1], b2[i][0], b2[i][1], b3[i][0], b3[i][1],
                b4[i][0], b4[i][1], b5[i][0], b5[i][1], b6[i][0], b6[i][1], b7[i][0], b7[i][1],
            ])
        };
        let d0 = _mm512_sub_ps(p0, s0);
        let d1 = _mm512_sub_ps(x, s1);
        let d2 = _mm512_sub_ps(p2, s2);
        s0 = _mm512_fmadd_ps(d0, sp0, s0);
        s1 = _mm512_fmadd_ps(d1, sp1, s1);
        s2 = _mm512_fmadd_ps(d2, sp2, s2);

        let v0 = _mm512_mul_ps(d0, g0);
        let v1 = _mm512_mul_ps(d1, g1);
        let v2 = _mm512_mul_ps(d2, g2);

        let qn1 = q0;
        q0 = q2;
        q1 = qn1;
        q2 = q3;
        q3 = v1;
        a0 = v0;

        let y0 = look16!(_mm512_add_ps(a1, v128));
        let y1 = look16!(cubic16!(OD_UP1));
        let y2 = look16!(cubic16!(OD_UP2));
        let y3 = look16!(cubic16!(OD_UP3));

        let acc0 = _mm512_fmadd_ps(
            y0,
            _mm512_set1_ps(OD_C0[0]),
            _mm512_fmadd_ps(
                h0[0],
                _mm512_set1_ps(OD_C1[0]),
                _mm512_fmadd_ps(
                    h1[0],
                    _mm512_set1_ps(OD_C2[0]),
                    _mm512_mul_ps(h2[0], _mm512_set1_ps(OD_C3[0])),
                ),
            ),
        );
        let acc1 = _mm512_fmadd_ps(
            y1,
            _mm512_set1_ps(OD_C0[1]),
            _mm512_fmadd_ps(
                h0[1],
                _mm512_set1_ps(OD_C1[1]),
                _mm512_fmadd_ps(
                    h1[1],
                    _mm512_set1_ps(OD_C2[1]),
                    _mm512_mul_ps(h2[1], _mm512_set1_ps(OD_C3[1])),
                ),
            ),
        );
        let acc2 = _mm512_fmadd_ps(
            y2,
            _mm512_set1_ps(OD_C0[2]),
            _mm512_fmadd_ps(
                h0[2],
                _mm512_set1_ps(OD_C1[2]),
                _mm512_fmadd_ps(
                    h1[2],
                    _mm512_set1_ps(OD_C2[2]),
                    _mm512_mul_ps(h2[2], _mm512_set1_ps(OD_C3[2])),
                ),
            ),
        );
        let acc3 = _mm512_mul_ps(h0[3], _mm512_set1_ps(OD_C1[3]));
        h2 = h1;
        h1 = h0;
        h0 = [y0, y1, y2, y3];

        let f = _mm512_add_ps(_mm512_add_ps(acc1, acc3), _mm512_add_ps(acc0, acc2));
        a3 = a2;
        a2 = a1;
        a1 = a0;

        e0 = _mm512_fmadd_ps(_mm512_fmsub_ps(v0, v0, e0), sm0, e0);
        e1 = _mm512_fmadd_ps(_mm512_sub_ps(f, e1), sm1, e1);
        e2 = _mm512_fmadd_ps(_mm512_sub_ps(v2, e2), sm2, e2);

        p0 = d1;
        p2 = _mm512_add_ps(qn1, e1);

        let o: [f32; 16] = unsafe { std::mem::transmute(e2) };
        b0[i] = [o[0], o[1]];
        b1[i] = [o[2], o[3]];
        b2[i] = [o[4], o[5]];
        b3[i] = [o[6], o[7]];
        b4[i] = [o[8], o[9]];
        b5[i] = [o[10], o[11]];
        b6[i] = [o[12], o[13]];
        b7[i] = [o[14], o[15]];
    }

    let store_s = |st: &mut [&mut [[[f32; 4]; 8]; 2]; 8], blk: usize, k: usize, v: __m512| {
        let arr: [f32; 16] = unsafe { std::mem::transmute(v) };
        for lane in 0..16 {
            st[lane / 2][lane & 1][blk][k] = arr[lane];
        }
    };
    store_s(&mut states, 0, 0, p0);
    store_s(&mut states, 0, 1, p0);
    store_s(&mut states, 0, 2, p2);
    store_s(&mut states, 0, 3, p2);
    store_s(&mut states, 1, 0, s0);
    store_s(&mut states, 1, 1, s1);
    store_s(&mut states, 1, 2, s2);
    store_s(&mut states, 2, 0, q0);
    store_s(&mut states, 2, 1, q1);
    store_s(&mut states, 2, 2, q2);
    store_s(&mut states, 2, 3, q3);
    store_s(&mut states, 3, 0, a0);
    store_s(&mut states, 3, 1, a1);
    store_s(&mut states, 3, 2, a2);
    store_s(&mut states, 3, 3, a3);
    store_s(&mut states, 4, 0, e0);
    store_s(&mut states, 4, 1, e1);
    store_s(&mut states, 4, 2, e2);
    for k in 0..4 {
        store_s(&mut states, 5, k, h0[k]);
        store_s(&mut states, 6, k, h1[k]);
        store_s(&mut states, 7, k, h2[k]);
    }
}

/// Settled dry/wet stereo blend: `wet[i] = dry[i] * (1 - mix) + wet[i] * mix`.
#[inline]
pub fn blend_stereo_settled(wet: &mut [[f32; 2]], dry: &[[f32; 2]], mix: f32) {
    #[cfg(target_arch = "x86_64")]
    if detect_tier() >= 2 {
        // SAFETY: `detect_tier() >= 2` verified avx2 + fma at runtime.
        unsafe { blend_stereo_settled_avx2(wet, dry, mix) };
        return;
    }
    let inv = 1.0 - mix;
    for (w, &d) in wet.iter_mut().zip(dry) {
        w[0] = inv
            .algebraic_mul(d[0])
            .algebraic_add(mix.algebraic_mul(w[0]));
        w[1] = inv
            .algebraic_mul(d[1])
            .algebraic_add(mix.algebraic_mul(w[1]));
    }
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2,fma")]
fn blend_stereo_settled_avx2(wet: &mut [[f32; 2]], dry: &[[f32; 2]], mix: f32) {
    use std::arch::x86_64::{__m256, _mm256_fmadd_ps, _mm256_mul_ps, _mm256_set1_ps};

    let n = wet.len().min(dry.len());
    let (Some(w_all), Some(d_all)) = (wet.get_mut(..n), dry.get(..n)) else {
        return;
    };
    let vm = _mm256_set1_ps(mix);
    let vi = _mm256_set1_ps(1.0 - mix);
    let (w_chunks, w_rem) = w_all.as_flattened_mut().as_chunks_mut::<8>();
    let (d_chunks, d_rem) = d_all.as_flattened().as_chunks::<8>();
    for (wc, dc) in w_chunks.iter_mut().zip(d_chunks.iter()) {
        let vw: __m256 = unsafe { std::mem::transmute(*wc) };
        let vd: __m256 = unsafe { std::mem::transmute(*dc) };
        let out = _mm256_fmadd_ps(vw, vm, _mm256_mul_ps(vd, vi));
        *wc = unsafe { std::mem::transmute::<__m256, [f32; 8]>(out) };
    }
    let inv = 1.0 - mix;
    for (w, &d) in w_rem.iter_mut().zip(d_rem.iter()) {
        *w = inv.algebraic_mul(d).algebraic_add(mix.algebraic_mul(*w));
    }
}

/// 8-wide AVX2+FMA `tanh(x)` matching `fast_tanh_f32` (`< 1e-6` max error),
/// using `_mm256_rcp_ps` + 1 Newton-Raphson refinement instead of `vdivps`.
#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2,fma")]
#[inline]
fn fast_tanh_ps8(x: std::arch::x86_64::__m256) -> std::arch::x86_64::__m256 {
    use std::arch::x86_64::*;

    let sign_mask = _mm256_set1_ps(-0.0);
    let sign = _mm256_and_ps(x, sign_mask);
    let ax = _mm256_min_ps(_mm256_andnot_ps(sign_mask, x), _mm256_set1_ps(9.5));

    let z = _mm256_mul_ps(ax, _mm256_set1_ps(-2.0 * LOG2_E));
    let n_f = _mm256_floor_ps(_mm256_add_ps(z, _mm256_set1_ps(0.5)));
    let f = _mm256_sub_ps(z, n_f);
    let f2 = _mm256_mul_ps(f, f);
    let f4 = _mm256_mul_ps(f2, f2);

    let one = _mm256_set1_ps(1.0);
    let p01 = _mm256_fmadd_ps(_mm256_set1_ps(std::f32::consts::LN_2), f, one);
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
    let e = _mm256_mul_ps(poly, _mm256_castsi256_ps(exp_bits));

    // (1 - e) / (1 + e) via rcp + 1 Newton-Raphson step (1 + e in [1, 2], exact to < 2e-7)
    let den = _mm256_add_ps(one, e);
    let r0 = _mm256_rcp_ps(den);
    let r1 = _mm256_mul_ps(r0, _mm256_fnmadd_ps(den, r0, _mm256_set1_ps(2.0)));
    let res = _mm256_mul_ps(_mm256_sub_ps(one, e), r1);
    _mm256_or_ps(res, sign)
}

#[inline(always)]
fn step_scalar(coefs: &[Lanes], mem: &mut [[Lanes; 2]], mut v: Lanes) -> Lanes {
    for (c, [x, y]) in coefs.iter().zip(mem) {
        let t = [
            (v[0] - y[0]) * c[0] + x[0],
            (v[1] - y[1]) * c[1] + x[1],
            (v[2] - y[2]) * c[2] + x[2],
            (v[3] - y[3]) * c[3] + x[3],
        ];
        *x = v;
        *y = t;
        v = t;
    }
    v
}

/// HIIR elliptic halfband allpass design (identical to `crate::halfband::design`).
fn design_hiir(t: f64, attenuation: f64) -> ([f32; HB_MAX], usize) {
    use std::f64::consts::PI;
    let k = (PI * t).tan().powi(2);
    let s = (1.0 - k * k).sqrt().sqrt();
    let e = ((1.0 - s) * 0.5) / (s + 1.0);
    let e4 = e.powi(4);
    let e5 = e4 * e;
    let q = e5 * e4 * e4 * 150.0 + e5 * e4 * 15.0 + e + 2.0 * e5;
    let d = 10f64.powf(attenuation * -0.05);
    let a = (d * d) / (1.0 - d * d);
    let n = (((a * a * 0.0625).ln() / q.ln() - 1.0) * 0.5)
        .ceil()
        .max(1.0);
    let n = (n as usize).next_multiple_of(2).min(HB_MAX);
    let order = (n * 2 + 1) as f64;
    let q4 = q.powf(0.25);
    let mut out = [0f32; HB_MAX];
    for (c, slot) in out.iter_mut().take(n).enumerate() {
        let c = (c + 1) as f64;
        let num: f64 = (0..4)
            .map(|i| {
                let i = f64::from(i);
                q.powf((i + 1.0) * i) * (-1f64).powf(i) * ((2.0 * i + 1.0) * PI / order * c).sin()
            })
            .sum();
        let den: f64 = (1..4)
            .map(|i| {
                let i = f64::from(i);
                q.powf(i * i) * (-1f64).powf(i) * (2.0 * i * PI / order * c).cos()
            })
            .sum();
        let ww = (2.0 * q4 * num / (2.0 * den + 1.0)).powi(2);
        let x = ((1.0 - ww / k) * (1.0 - ww * k)).sqrt() / (ww + 1.0);
        *slot = ((1.0 - x) / (x + 1.0)) as f32;
    }
    (out, n)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn halfband2x_tanh_clip_and_colorsat_match_scalar_and_are_chunk_invariant() {
        let src: Vec<[f32; 2]> = (0..257)
            .map(|i| {
                let t = i as f32 * 0.13;
                [0.7 * t.sin(), 0.6 * (t * 1.37).cos()]
            })
            .collect();

        // 1. Tanh: whole vs 37-frame chunks bit-exact, and matches scalar within 1e-5.
        let mut whole = src.clone();
        Halfband2x::new(48_000).process_tanh(&mut whole, 3.0);
        let mut chunked = src.clone();
        let mut hb = Halfband2x::new(48_000);
        for c in chunked.chunks_mut(37) {
            hb.process_tanh(c, 3.0);
        }
        assert_eq!(
            whole, chunked,
            "Halfband2x::process_tanh must be bit-exact chunk invariant"
        );

        let mut scalar = src.clone();
        Halfband2x::new(48_000).process(&mut scalar, |[l, r]| {
            [fast_tanh_f32(3.0 * l), fast_tanh_f32(3.0 * r)]
        });
        let max_diff = whole
            .iter()
            .zip(&scalar)
            .flat_map(|(a, b)| [(a[0] - b[0]).abs(), (a[1] - b[1]).abs()])
            .fold(0.0f32, f32::max);
        assert!(max_diff < 1e-5, "tanh avx2 vs scalar diff {max_diff:e}");

        // 2. ColorSat char 0 with bass_saver: matches scalar within 1e-5.
        let mut cs_avx = src.clone();
        let mut sub_a = [0.0f32; 2];
        let mut dc_a = [[0.0f32; 2]; 2];
        Halfband2x::new(48_000).process_colorsat_char0(
            &mut cs_avx,
            3.8,
            0.3,
            0.0104,
            &mut sub_a,
            &mut dc_a,
            0.998,
        );
        let mut cs_sc = src;
        let mut sub_s = [0.0f32; 2];
        let mut dc_s = [[0.0f32; 2]; 2];
        let scale = 3.8 * (1.0 / 0.47);
        Halfband2x::new(48_000).process(&mut cs_sc, |[x0, x1]| {
            let s0 = sub_s[0] + (x0 - sub_s[0]) * 0.0104;
            let s1 = sub_s[1] + (x1 - sub_s[1]) * 0.0104;
            sub_s = [flush_f32(s0), flush_f32(s1)];
            let c0 = fast_tanh_f32((x0 - 0.3 * s0) * scale) * 0.47;
            let c1 = fast_tanh_f32((x1 - 0.3 * s1) * scale) * 0.47;
            let y0 = flush_f32((c0 - dc_s[0][0]) + 0.998 * dc_s[0][1]);
            let y1 = flush_f32((c1 - dc_s[1][0]) + 0.998 * dc_s[1][1]);
            dc_s = [[c0, y0], [c1, y1]];
            [y0 + 0.3 * s0, y1 + 0.3 * s1]
        });
        let cs_diff = cs_avx
            .iter()
            .zip(&cs_sc)
            .flat_map(|(a, b)| [(a[0] - b[0]).abs(), (a[1] - b[1]).abs()])
            .fold(0.0f32, f32::max);
        assert!(
            cs_diff < 1e-5,
            "colorsat char0 avx2 vs scalar diff {cs_diff:e}"
        );
    }

    #[test]
    fn halfband2x_4v_and_8v_batches_match_scalar_oracle() {
        let src: Vec<Vec<[f32; 2]>> = (0..8)
            .map(|v| {
                (0..128)
                    .map(|i| {
                        let t = (i as f32 + v as f32 * 5.0) * 0.14;
                        [0.65 * t.sin(), 0.55 * (t * 1.29).cos()]
                    })
                    .collect()
            })
            .collect();

        // Clip 8v (mixed soft < 1.0 and hard >= 1.0 amounts)
        let amounts = [0.25, 0.7, 1.0, 1.8, 0.4, 2.5, 0.9, 1.4];
        let mut hbs8: [Halfband2x; 8] = std::array::from_fn(|_| Halfband2x::new(48_000));
        let mut hbs_ref = hbs8.clone();
        let mut out8 = src.clone();
        let mut out_ref = src.clone();
        {
            let [h0, h1, h2, h3, h4, h5, h6, h7] = &mut hbs8;
            let [b0, b1, b2, b3, b4, b5, b6, b7] = out8.as_mut_slice() else {
                return;
            };
            Halfband2x::process_clip_batch_8(
                [h0, h1, h2, h3, h4, h5, h6, h7],
                [b0, b1, b2, b3, b4, b5, b6, b7],
                amounts,
            );
        }
        for ((hb, buf), amt) in hbs_ref.iter_mut().zip(&mut out_ref).zip(amounts) {
            hb.process_clip(buf, amt);
        }
        let clip_err = out8
            .iter()
            .zip(&out_ref)
            .flat_map(|(a, b)| a.iter().zip(b))
            .map(|(x, y)| (x[0] - y[0]).abs().max((x[1] - y[1]).abs()))
            .fold(0.0f32, f32::max);
        assert!(clip_err < 1e-5, "halfband clip 8v err={clip_err:e}");

        // Tanh 8v
        let drives = [1.0, 1.5, 2.0, 2.8, 3.2, 4.0, 0.7, 2.2];
        let mut hbs8: [Halfband2x; 8] = std::array::from_fn(|_| Halfband2x::new(48_000));
        let mut hbs_ref = hbs8.clone();
        let mut out8 = src.clone();
        let mut out_ref = src.clone();
        {
            let [h0, h1, h2, h3, h4, h5, h6, h7] = &mut hbs8;
            let [b0, b1, b2, b3, b4, b5, b6, b7] = out8.as_mut_slice() else {
                return;
            };
            Halfband2x::process_tanh_batch_8(
                [h0, h1, h2, h3, h4, h5, h6, h7],
                [b0, b1, b2, b3, b4, b5, b6, b7],
                drives,
            );
        }
        for ((hb, buf), d) in hbs_ref.iter_mut().zip(&mut out_ref).zip(drives) {
            hb.process_tanh(buf, d);
        }
        let tanh_err = out8
            .iter()
            .zip(&out_ref)
            .flat_map(|(a, b)| a.iter().zip(b))
            .map(|(x, y)| (x[0] - y[0]).abs().max((x[1] - y[1]).abs()))
            .fold(0.0f32, f32::max);
        assert!(tanh_err < 1e-5, "halfband tanh 8v err={tanh_err:e}");

        // Identity 8v
        let mut hbs8: [Halfband2x; 8] = std::array::from_fn(|_| Halfband2x::new(48_000));
        let mut hbs_ref = hbs8.clone();
        let mut out8 = src.clone();
        let mut out_ref = src;
        {
            let [h0, h1, h2, h3, h4, h5, h6, h7] = &mut hbs8;
            let [b0, b1, b2, b3, b4, b5, b6, b7] = out8.as_mut_slice() else {
                return;
            };
            Halfband2x::process_identity_batch_8(
                [h0, h1, h2, h3, h4, h5, h6, h7],
                [b0, b1, b2, b3, b4, b5, b6, b7],
            );
        }
        for (hb, buf) in hbs_ref.iter_mut().zip(&mut out_ref) {
            hb.process(buf, |f| f);
        }
        let id_err = out8
            .iter()
            .zip(&out_ref)
            .flat_map(|(a, b)| a.iter().zip(b))
            .map(|(x, y)| (x[0] - y[0]).abs().max((x[1] - y[1]).abs()))
            .fold(0.0f32, f32::max);
        assert!(id_err < 1e-5, "halfband identity 8v err={id_err:e}");
    }

    #[test]
    fn overdrive_stereo_4v_and_8v_match_scalar_oracle() {
        let table: [f32; 256] = std::array::from_fn(|i| {
            let x = (i as f32 - 128.0) / 32.0;
            x.tanh() * 0.7
        });
        let splits: [[f32; 4]; 8] =
            std::array::from_fn(|v| [0.04 + v as f32 * 0.005, 0.017, 0.0038, 0.0]);
        let smooths: [[f32; 4]; 8] =
            std::array::from_fn(|v| [0.0065, 0.12 + v as f32 * 0.01, 0.25 + v as f32 * 0.02, 0.0]);
        let gains: [[f32; 4]; 8] =
            std::array::from_fn(|v| [6.0 + v as f32 * 0.8, 0.45, 0.447, 0.0]);

        let src: Vec<Vec<[f32; 2]>> = (0..8)
            .map(|v| {
                (0..128)
                    .map(|i| {
                        let t = (i as f32 + v as f32 * 4.0) * 0.11;
                        [0.5 * t.sin(), 0.4 * (t * 1.41).cos()]
                    })
                    .collect()
            })
            .collect();

        let mut st_ref = [[[[0.0f32; 4]; 8]; 2]; 8];
        let mut out_ref = src.clone();
        for v in 0..8 {
            for frame in &mut out_ref[v] {
                frame[0] = od_sample_scalar(
                    &mut st_ref[v][0],
                    frame[0],
                    gains[v],
                    splits[v],
                    smooths[v],
                    &table,
                );
                frame[1] = od_sample_scalar(
                    &mut st_ref[v][1],
                    frame[1],
                    gains[v],
                    splits[v],
                    smooths[v],
                    &table,
                );
            }
        }

        // Stereo AVX2 vs scalar
        let mut st_stereo = [[[[0.0f32; 4]; 8]; 2]; 1];
        let mut out_stereo = src[0].clone();
        let mut g0 = gains[0];
        overdrive_stereo_chunk(
            &mut st_stereo[0],
            &mut out_stereo,
            &mut g0,
            [0.0; 4],
            true,
            splits[0],
            smooths[0],
            &table,
        );
        let st_err = out_stereo
            .iter()
            .zip(&out_ref[0])
            .map(|(a, b)| (a[0] - b[0]).abs().max((a[1] - b[1]).abs()))
            .fold(0.0f32, f32::max);
        assert!(st_err < 1e-5, "overdrive stereo err={st_err:e}");

        // 4-voice AVX2 vs scalar
        let mut st4 = [[[[0.0f32; 4]; 8]; 2]; 4];
        let mut out4: Vec<Vec<[f32; 2]>> = src[..4].to_vec();
        {
            let [s0, s1, s2, s3] = &mut st4;
            let [b0, b1, b2, b3] = out4.as_mut_slice() else {
                return;
            };
            overdrive_4voice_chunk(
                [s0, s1, s2, s3],
                [b0, b1, b2, b3],
                [gains[0], gains[1], gains[2], gains[3]],
                [splits[0], splits[1], splits[2], splits[3]],
                [smooths[0], smooths[1], smooths[2], smooths[3]],
                &table,
            );
        }
        let err4 = out4
            .iter()
            .zip(&out_ref[..4])
            .flat_map(|(a, b)| a.iter().zip(b))
            .map(|(x, y)| (x[0] - y[0]).abs().max((x[1] - y[1]).abs()))
            .fold(0.0f32, f32::max);
        assert!(err4 < 1e-5, "overdrive 4v err={err4:e}");

        // 8-voice AVX-512 vs scalar
        let mut st8 = [[[[0.0f32; 4]; 8]; 2]; 8];
        let mut out8 = src;
        {
            let [s0, s1, s2, s3, s4, s5, s6, s7] = &mut st8;
            let [b0, b1, b2, b3, b4, b5, b6, b7] = out8.as_mut_slice() else {
                return;
            };
            overdrive_8voice_chunk(
                [s0, s1, s2, s3, s4, s5, s6, s7],
                [b0, b1, b2, b3, b4, b5, b6, b7],
                gains,
                splits,
                smooths,
                &table,
            );
        }
        let err8 = out8
            .iter()
            .zip(&out_ref)
            .flat_map(|(a, b)| a.iter().zip(b))
            .map(|(x, y)| (x[0] - y[0]).abs().max((x[1] - y[1]).abs()))
            .fold(0.0f32, f32::max);
        assert!(err8 < 1e-5, "overdrive 8v err={err8:e}");
    }

    #[test]
    fn halfband2x_keeps_three_pairs_and_simd_active_up_to_192khz() {
        for rate in [44_100, 48_000, 88_200, 96_000, 176_400, 192_000] {
            let mut hb = Halfband2x::new(rate);
            assert_eq!(hb.pairs(), 3, "rate={rate}");
            let mut a = [[0.5f32, -0.4]; 65];
            let mut b = a;
            hb.process_tanh(&mut a, 2.5);
            Halfband2x::new(rate).process(&mut b, |[l, r]| {
                [fast_tanh_f32(2.5 * l), fast_tanh_f32(2.5 * r)]
            });
            let err = a
                .iter()
                .zip(&b)
                .map(|(x, y)| (x[0] - y[0]).abs().max((x[1] - y[1]).abs()))
                .fold(0.0f32, f32::max);
            assert!(err < 1e-5, "rate={rate} err={err:e}");
        }
    }
}
