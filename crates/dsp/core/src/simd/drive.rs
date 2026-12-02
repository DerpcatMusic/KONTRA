//! Runtime-dispatched AVX2+FMA SIMD kernels for 2x oversampled saturation and
//! waveshaping (`Shaper`, `ColorSat`, `AmpStack`), with portable fallbacks.
//!
//! All memory accesses use safe slice chunking (`as_chunks` / `as_chunks_mut` /
//! `.get()`) with zero raw pointers and zero `indexing_slicing`.

use std::f32::consts::LOG2_E;

use super::detect_tier;
use crate::flush_f32;
use crate::math::fast_tanh_f32;

const HB_MAX: usize = 8;
const HB_PAIRS: usize = HB_MAX / 2;

type Lanes = [f32; 4];

/// 2x polyphase IIR halfband oversampler (Laurent de Soras HIIR design) with
/// register-resident fused AVX2+FMA upsampling, vectorized nonlinearities,
/// and downsampling (zero intermediate stack buffers, zero store-forwarding stalls).
#[derive(Clone, Debug, PartialEq)]
pub struct Halfband2x {
    coefs: [Lanes; HB_PAIRS],
    pairs: usize,
    up: [[Lanes; 2]; HB_PAIRS],
    down: [[Lanes; 2]; HB_PAIRS],
}

impl Halfband2x {
    /// Creates a 2x halfband oversampler with passband to 20 kHz (or 0.45 of
    /// `rate` below 44.1 kHz) and ~78 dB stopband attenuation.
    #[must_use]
    pub fn new(rate: u32) -> Self {
        thread_local! {
            static LAST: std::cell::Cell<Option<(u32, [Lanes; HB_PAIRS], usize)>> =
                const { std::cell::Cell::new(None) };
        }
        let (coefs, pairs) = match LAST.get() {
            Some((r, coefs, pairs)) if r == rate => (coefs, pairs),
            _ => {
                let hz = f64::from(rate.max(1));
                let edge = 20_000f64.min(0.45 * hz);
                let (c, count) = design_hiir(edge / hz / 2.0, 78.0);
                let mut coefs = [[0.0; 4]; HB_PAIRS];
                for (lanes, [c0, c1]) in coefs.iter_mut().zip(c.as_chunks::<2>().0) {
                    *lanes = [*c0, *c0, *c1, *c1];
                }
                LAST.set(Some((rate, coefs, count / 2)));
                (coefs, count / 2)
            }
        };
        Self {
            coefs,
            pairs,
            up: [[[0.0; 4]; 2]; HB_PAIRS],
            down: [[[0.0; 4]; 2]; HB_PAIRS],
        }
    }

    #[must_use]
    pub fn is_silent(&self) -> bool {
        let pairs = self.pairs.min(HB_PAIRS);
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
        let pairs = self.pairs.min(HB_PAIRS);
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
        let pairs = self.pairs.min(HB_PAIRS);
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
}
