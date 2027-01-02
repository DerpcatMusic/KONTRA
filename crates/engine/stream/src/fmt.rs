//! Packed sample encodings, decoded on read (05-STREAM.md §1 "Layout").

/// How one channel value is stored.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Encoding {
    /// Signed 16-bit little endian.
    I16,
    /// Signed 24-bit little endian, packed in 3 bytes.
    I24,
    /// IEEE float little endian.
    F32,
}

impl Encoding {
    /// Bytes per channel value.
    #[must_use]
    pub const fn bytes(self) -> usize {
        match self {
            Self::I16 => 2,
            Self::I24 => 3,
            Self::F32 => 4,
        }
    }
}

/// Most channels a sample may have.
pub const MAX_CHANNELS: usize = 16;

/// How each source channel (row) reaches the left and right outputs.
pub type Mix = [[f32; 2]; MAX_CHANNELS];

/// Exact IEEE-754 reciprocals of 2^15 and 2^23 (powers of two: bit-identical to division).
const INV_I16: f32 = 1.0 / 32_768.0;
const INV_I24: f32 = 1.0 / 8_388_608.0;

/// Cached runtime x86_64 SIMD tier: 1 = scalar, 2 = AVX2 + FMA, 3 = AVX-512F/VL/DQ/BW/VBMI + AVX2 + FMA.
#[cfg(target_arch = "x86_64")]
#[inline(always)]
pub(crate) fn simd_tier() -> u8 {
    simd::detect_tier()
}

#[inline(always)]
fn decode_i16(b: [u8; 2]) -> f32 {
    f32::from(i16::from_le_bytes(b)) * INV_I16
}

#[inline(always)]
fn decode_i24([a, b, c]: [u8; 3]) -> f32 {
    (i32::from_le_bytes([0, a, b, c]) >> 8) as f32 * INV_I24
}

/// The stored layout of a sample: encoding and interleaved channel count, as recorded.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct SampleFmt {
    pub encoding: Encoding,
    pub channels: u8,
}

impl SampleFmt {
    #[must_use]
    pub const fn bytes_per_frame(self) -> usize {
        self.encoding.bytes() * self.channels as usize
    }

    /// Decodes frames `first..first + out.len()` of a page into stereo; a
    /// value not wholly inside `bytes` reads 0.
    /// With `mix`, channel `c` adds `mix[c]` times its value to the outputs;
    /// without, mono plays on both sides and channels past the second are not
    /// played.
    #[inline]
    pub(crate) fn decode(
        self,
        bytes: &[u8],
        first: usize,
        out: &mut [[f32; 2]],
        mix: Option<&Mix>,
    ) {
        if self.decode_whole(bytes, first, out, mix) {
            return;
        }
        std::hint::cold_path();
        self.decode_partial(bytes, first, out, mix);
    }

    #[cold]
    fn decode_partial(self, bytes: &[u8], first: usize, out: &mut [[f32; 2]], mix: Option<&Mix>) {
        let width = self.encoding.bytes();
        let frame_bytes = self.bytes_per_frame();
        let value = |at: usize| -> f32 {
            match (self.encoding, bytes.get(at..at + width)) {
                (Encoding::I16, Some(&[a, b])) => decode_i16([a, b]),
                (Encoding::I24, Some(&[a, b, c])) => decode_i24([a, b, c]),
                (Encoding::F32, Some(&[a, b, c, d])) => f32::from_le_bytes([a, b, c, d]),
                _ => 0.0,
            }
        };
        let at = |n: usize, c: usize| value((first + n) * frame_bytes + c * width);
        emit(usize::from(self.channels), at, out, mix);
    }
}

impl SampleFmt {
    /// [`Self::decode`] of frames wholly inside `bytes`, mono or stereo, one
    /// tight loop per layout; false (nothing written) otherwise. The same
    /// arithmetic in the same order as [`emit`].
    #[inline]
    fn decode_whole(
        self,
        bytes: &[u8],
        first: usize,
        out: &mut [[f32; 2]],
        mix: Option<&Mix>,
    ) -> bool {
        let frame = self.bytes_per_frame();
        let Some(src) = bytes.get(first * frame..(first + out.len()) * frame) else {
            return false;
        };
        let f32_le = f32::from_le_bytes;
        match (self.encoding, self.channels) {
            (Encoding::I16, 1) => {
                #[cfg(target_arch = "x86_64")]
                if simd::decode_i16_mono(src, out, mix) {
                    return true;
                }
                frames::<2, _>(src, out, mix, |&b| [decode_i16(b); 1]);
            }
            (Encoding::I16, 2) => {
                #[cfg(target_arch = "x86_64")]
                if simd::decode_i16_stereo(src, out, mix) {
                    return true;
                }
                frames::<4, _>(src, out, mix, |&[a, b, c, d]| {
                    [decode_i16([a, b]), decode_i16([c, d])]
                });
            }
            (Encoding::I24, 1) => {
                #[cfg(target_arch = "x86_64")]
                if simd::decode_i24_mono(src, out, mix) {
                    return true;
                }
                frames::<3, _>(src, out, mix, |&b| [decode_i24(b); 1]);
            }
            (Encoding::I24, 2) => {
                #[cfg(target_arch = "x86_64")]
                if simd::decode_i24_stereo(src, out, mix) {
                    return true;
                }
                frames::<6, _>(src, out, mix, |&[a, b, c, d, e, f]| {
                    [decode_i24([a, b, c]), decode_i24([d, e, f])]
                });
            }
            (Encoding::F32, 1) => frames::<4, _>(src, out, mix, |&b| [f32_le(b); 1]),
            (Encoding::F32, 2) => frames::<8, _>(src, out, mix, |&[a, b, c, d, e, f, g, h]| {
                [f32_le([a, b, c, d]), f32_le([e, f, g, h])]
            }),
            _ => return false,
        }
        true
    }
}

#[cfg(target_arch = "x86_64")]
#[allow(unsafe_code)]
mod simd {
    use std::arch::x86_64::*;
    use std::sync::atomic::{AtomicU8, Ordering};

    use super::{INV_I16, Mix, decode_i16, decode_i24};

    /// Exact IEEE-754 reciprocal of 2^31: for any 24-bit signed integer `x`,
    /// `((x << 8) as f32) * INV_I24_SHIFT8` is bit-identical to `(x as f32) * INV_I24`
    /// (verified exhaustively across all 2^24 values in unit tests), saving one
    /// vector shift per 8 or 16 samples.
    const INV_I24_SHIFT8: f32 = 1.0 / 2_147_483_648.0;

    /// Byte permutation table for AVX-512 VBMI (`vpermb`) unpacking 16 packed
    /// 24-bit LE samples (48 bytes) into 16 left-aligned `i32` lanes (`[0, a, b, c]`).
    pub(crate) const PERM_I24_512: [i8; 64] = [
        0, 0, 1, 2, 0, 3, 4, 5, 0, 6, 7, 8, 0, 9, 10, 11, 0, 12, 13, 14, 0, 15, 16, 17, 0, 18, 19,
        20, 0, 21, 22, 23, 0, 24, 25, 26, 0, 27, 28, 29, 0, 30, 31, 32, 0, 33, 34, 35, 0, 36, 37,
        38, 0, 39, 40, 41, 0, 42, 43, 44, 0, 45, 46, 47,
    ];
    pub(crate) const MASK_I24_512: u64 = 0xeeee_eeee_eeee_eeee;

    /// Cached runtime SIMD tier: 0 = uninit, 1 = scalar, 2 = AVX2 + FMA, 3 = AVX-512 (Zen 4 / Ice Lake+).
    static TIER: AtomicU8 = AtomicU8::new(0);

    #[inline(always)]
    pub(super) fn detect_tier() -> u8 {
        let t = TIER.load(Ordering::Relaxed);
        if t != 0 {
            return t;
        }
        detect_tier_slow()
    }

    #[cold]
    fn detect_tier_slow() -> u8 {
        let t = if is_x86_feature_detected!("avx512f")
            && is_x86_feature_detected!("avx512vl")
            && is_x86_feature_detected!("avx512dq")
            && is_x86_feature_detected!("avx512bw")
            && is_x86_feature_detected!("avx512vbmi")
            && is_x86_feature_detected!("avx2")
            && is_x86_feature_detected!("fma")
        {
            3
        } else if is_x86_feature_detected!("avx2") && is_x86_feature_detected!("fma") {
            2
        } else {
            1
        };
        TIER.store(t, Ordering::Relaxed);
        t
    }

    /// Shuffle mask that unpacks 8 packed 24-bit LE samples from two 16-byte loads
    /// (`src[0..16]` in lane 0, `src[8..24]` in lane 1 — zero over-read past 24 bytes)
    /// into 8 left-aligned `i32` lanes (`[0, a, b, c]` = `sample24 << 8`).
    #[target_feature(enable = "avx2")]
    #[inline]
    unsafe fn shuf_i24_256() -> __m256i {
        _mm256_setr_epi8(
            -1, 0, 1, 2, -1, 3, 4, 5, -1, 6, 7, 8, -1, 9, 10, 11, // lane 0: bytes 0..12
            -1, 4, 5, 6, -1, 7, 8, 9, -1, 10, 11, 12, -1, 13, 14,
            15, // lane 1: bytes 12..24 (in src+8)
        )
    }

    #[inline]
    pub(super) fn decode_i24_stereo(src: &[u8], out: &mut [[f32; 2]], mix: Option<&Mix>) -> bool {
        let tier = detect_tier();
        if tier < 2 || src.len() < out.len().saturating_mul(6) {
            return false;
        }
        // SAFETY: `tier` checked runtime CPU features; `src.len() >= out.len() * 6` verified above.
        unsafe {
            match (tier >= 3, mix) {
                (true, None) => decode_i24_stereo_avx512::<false>(src, out, [[0.0; 2]; 2]),
                (true, Some(m)) => decode_i24_stereo_avx512::<true>(src, out, [m[0], m[1]]),
                (false, None) => decode_i24_stereo_avx2::<false>(src, out, [[0.0; 2]; 2]),
                (false, Some(m)) => decode_i24_stereo_avx2::<true>(src, out, [m[0], m[1]]),
            }
        }
        true
    }

    #[inline]
    pub(super) fn decode_i24_mono(src: &[u8], out: &mut [[f32; 2]], mix: Option<&Mix>) -> bool {
        let tier = detect_tier();
        if tier < 2 || src.len() < out.len().saturating_mul(3) {
            return false;
        }
        // SAFETY: `tier` checked runtime CPU features; `src.len() >= out.len() * 3` verified above.
        unsafe {
            match mix {
                None => decode_i24_mono_avx2::<false>(src, out, [1.0, 1.0]),
                Some(m) => decode_i24_mono_avx2::<true>(src, out, m[0]),
            }
        }
        true
    }

    #[inline]
    pub(super) fn decode_i16_stereo(src: &[u8], out: &mut [[f32; 2]], mix: Option<&Mix>) -> bool {
        let tier = detect_tier();
        if tier < 2 || src.len() < out.len().saturating_mul(4) {
            return false;
        }
        // SAFETY: `tier` checked runtime CPU features; `src.len() >= out.len() * 4` verified above.
        unsafe {
            match (tier >= 3, mix) {
                (true, None) => decode_i16_stereo_avx512::<false>(src, out, [[0.0; 2]; 2]),
                (true, Some(m)) => decode_i16_stereo_avx512::<true>(src, out, [m[0], m[1]]),
                (false, None) => decode_i16_stereo_avx2::<false>(src, out, [[0.0; 2]; 2]),
                (false, Some(m)) => decode_i16_stereo_avx2::<true>(src, out, [m[0], m[1]]),
            }
        }
        true
    }

    #[inline]
    pub(super) fn decode_i16_mono(src: &[u8], out: &mut [[f32; 2]], mix: Option<&Mix>) -> bool {
        let tier = detect_tier();
        if tier < 2 || src.len() < out.len().saturating_mul(2) {
            return false;
        }
        // SAFETY: `tier` checked runtime CPU features; `src.len() >= out.len() * 2` verified above.
        unsafe {
            match mix {
                None => decode_i16_mono_avx2::<false>(src, out, [1.0, 1.0]),
                Some(m) => decode_i16_mono_avx2::<true>(src, out, m[0]),
            }
        }
        true
    }

    #[target_feature(enable = "avx512f,avx512vl,avx512dq,avx512bw,avx512vbmi,avx2,fma")]
    unsafe fn decode_i24_stereo_avx512<const HAS_MIX: bool>(
        src: &[u8],
        out: &mut [[f32; 2]],
        m: [[f32; 2]; 2],
    ) {
        let n = out.len();
        let mut s_ptr = src.as_ptr();
        let mut d_ptr = out.as_mut_ptr().cast::<f32>();
        let perm512 = unsafe { _mm512_loadu_si512(PERM_I24_512.as_ptr().cast()) };
        let v_scale512 = _mm512_set1_ps(INV_I24_SHIFT8);
        let vg0_512 = _mm512_setr_ps(
            m[0][0], m[0][1], m[0][0], m[0][1], m[0][0], m[0][1], m[0][0], m[0][1], m[0][0],
            m[0][1], m[0][0], m[0][1], m[0][0], m[0][1], m[0][0], m[0][1],
        );
        let vg1_512 = _mm512_setr_ps(
            m[1][0], m[1][1], m[1][0], m[1][1], m[1][0], m[1][1], m[1][0], m[1][1], m[1][0],
            m[1][1], m[1][0], m[1][1], m[1][0], m[1][1], m[1][0], m[1][1],
        );

        let mut i = 0usize;
        // 8 stereo frames = 16 I24 samples = 48 bytes -> 16 f32 (64 bytes).
        // Loop while `i + 11 <= n` so the 64-byte load (`s_ptr[0..64]`) is strictly
        // within `src` (`11 * 6 = 66 >= 64`, zero over-read).
        while i + 11 <= n {
            // SAFETY: `i + 11 <= n` guarantees `s_ptr[0..64]` and `d_ptr[0..16]` are in bounds.
            unsafe {
                let raw = _mm512_loadu_si512(s_ptr.cast());
                let i32s = _mm512_maskz_permutexvar_epi8(MASK_I24_512, perm512, raw);
                let mut f = _mm512_mul_ps(_mm512_cvtepi32_ps(i32s), v_scale512);
                if HAS_MIX {
                    let vl = _mm512_moveldup_ps(f);
                    let vr = _mm512_movehdup_ps(f);
                    f = _mm512_add_ps(_mm512_mul_ps(vl, vg0_512), _mm512_mul_ps(vr, vg1_512));
                }
                _mm512_storeu_ps(d_ptr, f);
                s_ptr = s_ptr.add(48);
                d_ptr = d_ptr.add(16);
            }
            i += 8;
        }
        if i + 8 <= n {
            // SAFETY: `i + 8 <= n` guarantees `s_ptr[0..48]` and `d_ptr[0..16]` are in bounds;
            // hardware byte-masked load reads only bytes `0..48` (zero over-read).
            unsafe {
                let raw = _mm512_maskz_loadu_epi8(0x0000_ffff_ffff_ffff, s_ptr.cast());
                let i32s = _mm512_maskz_permutexvar_epi8(MASK_I24_512, perm512, raw);
                let mut f = _mm512_mul_ps(_mm512_cvtepi32_ps(i32s), v_scale512);
                if HAS_MIX {
                    let vl = _mm512_moveldup_ps(f);
                    let vr = _mm512_movehdup_ps(f);
                    f = _mm512_add_ps(_mm512_mul_ps(vl, vg0_512), _mm512_mul_ps(vr, vg1_512));
                }
                _mm512_storeu_ps(d_ptr, f);
                s_ptr = s_ptr.add(48);
                d_ptr = d_ptr.add(16);
            }
            i += 8;
        }
        if i + 4 <= n {
            let shuf256 = unsafe { shuf_i24_256() };
            let v_scale256 = _mm256_set1_ps(INV_I24_SHIFT8);
            // SAFETY: `i + 4 <= n` guarantees `s_ptr[0..24]` and `d_ptr[0..8]` are in bounds.
            unsafe {
                let raw = _mm256_set_m128i(
                    _mm_loadu_si128(s_ptr.add(8).cast::<__m128i>()),
                    _mm_loadu_si128(s_ptr.cast::<__m128i>()),
                );
                let i32s = _mm256_shuffle_epi8(raw, shuf256);
                let mut f = _mm256_mul_ps(_mm256_cvtepi32_ps(i32s), v_scale256);
                if HAS_MIX {
                    let vg0 = _mm512_castps512_ps256(vg0_512);
                    let vg1 = _mm512_castps512_ps256(vg1_512);
                    let vl = _mm256_moveldup_ps(f);
                    let vr = _mm256_movehdup_ps(f);
                    f = _mm256_add_ps(_mm256_mul_ps(vl, vg0), _mm256_mul_ps(vr, vg1));
                }
                _mm256_storeu_ps(d_ptr, f);
            }
            i += 4;
        }
        decode_i24_stereo_tail::<HAS_MIX>(src, out, i, m);
    }

    #[target_feature(enable = "avx2")]
    unsafe fn decode_i24_stereo_avx2<const HAS_MIX: bool>(
        src: &[u8],
        out: &mut [[f32; 2]],
        m: [[f32; 2]; 2],
    ) {
        let n = out.len();
        let mut s_ptr = src.as_ptr();
        let mut d_ptr = out.as_mut_ptr().cast::<f32>();
        let shuf256 = unsafe { shuf_i24_256() };
        let v_scale = _mm256_set1_ps(INV_I24_SHIFT8);
        let vg0 = _mm256_setr_ps(
            m[0][0], m[0][1], m[0][0], m[0][1], m[0][0], m[0][1], m[0][0], m[0][1],
        );
        let vg1 = _mm256_setr_ps(
            m[1][0], m[1][1], m[1][0], m[1][1], m[1][0], m[1][1], m[1][0], m[1][1],
        );

        let mut i = 0usize;
        while i + 4 <= n {
            // SAFETY: `i + 4 <= n` guarantees `s_ptr[0..24]` and `d_ptr[0..8]` are in bounds.
            unsafe {
                let raw = _mm256_set_m128i(
                    _mm_loadu_si128(s_ptr.add(8).cast::<__m128i>()),
                    _mm_loadu_si128(s_ptr.cast::<__m128i>()),
                );
                let i32s = _mm256_shuffle_epi8(raw, shuf256);
                let mut f = _mm256_mul_ps(_mm256_cvtepi32_ps(i32s), v_scale);
                if HAS_MIX {
                    let vl = _mm256_moveldup_ps(f);
                    let vr = _mm256_movehdup_ps(f);
                    f = _mm256_add_ps(_mm256_mul_ps(vl, vg0), _mm256_mul_ps(vr, vg1));
                }
                _mm256_storeu_ps(d_ptr, f);
                s_ptr = s_ptr.add(24);
                d_ptr = d_ptr.add(8);
            }
            i += 4;
        }
        decode_i24_stereo_tail::<HAS_MIX>(src, out, i, m);
    }

    #[inline(always)]
    fn decode_i24_stereo_tail<const HAS_MIX: bool>(
        src: &[u8],
        out: &mut [[f32; 2]],
        start: usize,
        m: [[f32; 2]; 2],
    ) {
        if let (Some(s_rem), Some(o_rem)) = (src.get(start * 6..), out.get_mut(start..)) {
            let (chunks, _) = s_rem.as_chunks::<6>();
            for (dst, &[a, b, c, d, e, f]) in o_rem.iter_mut().zip(chunks) {
                let v = [decode_i24([a, b, c]), decode_i24([d, e, f])];
                *dst = if HAS_MIX {
                    [
                        v[0] * m[0][0] + v[1] * m[1][0],
                        v[0] * m[0][1] + v[1] * m[1][1],
                    ]
                } else {
                    v
                };
            }
        }
    }

    #[target_feature(enable = "avx2")]
    unsafe fn decode_i24_mono_avx2<const HAS_MIX: bool>(
        src: &[u8],
        out: &mut [[f32; 2]],
        m0: [f32; 2],
    ) {
        let n = out.len();
        let mut s_ptr = src.as_ptr();
        let mut d_ptr = out.as_mut_ptr().cast::<f32>();
        let shuf256 = unsafe { shuf_i24_256() };
        let v_scale = _mm256_set1_ps(INV_I24_SHIFT8);
        let vg = _mm256_setr_ps(m0[0], m0[1], m0[0], m0[1], m0[0], m0[1], m0[0], m0[1]);

        let mut i = 0usize;
        while i + 8 <= n {
            // SAFETY: `i + 8 <= n` guarantees `s_ptr[0..24]` and `d_ptr[0..16]` are in bounds.
            unsafe {
                let raw = _mm256_set_m128i(
                    _mm_loadu_si128(s_ptr.add(8).cast::<__m128i>()),
                    _mm_loadu_si128(s_ptr.cast::<__m128i>()),
                );
                let f = _mm256_mul_ps(
                    _mm256_cvtepi32_ps(_mm256_shuffle_epi8(raw, shuf256)),
                    v_scale,
                );
                let lo = _mm256_unpacklo_ps(f, f);
                let hi = _mm256_unpackhi_ps(f, f);
                let mut out_lo = _mm256_permute2f128_ps::<0x20>(lo, hi);
                let mut out_hi = _mm256_permute2f128_ps::<0x31>(lo, hi);
                if HAS_MIX {
                    out_lo = _mm256_mul_ps(out_lo, vg);
                    out_hi = _mm256_mul_ps(out_hi, vg);
                }
                _mm256_storeu_ps(d_ptr, out_lo);
                _mm256_storeu_ps(d_ptr.add(8), out_hi);
                s_ptr = s_ptr.add(24);
                d_ptr = d_ptr.add(16);
            }
            i += 8;
        }
        if let (Some(s_rem), Some(o_rem)) = (src.get(i * 3..), out.get_mut(i..)) {
            let (chunks, _) = s_rem.as_chunks::<3>();
            for (dst, &b) in o_rem.iter_mut().zip(chunks) {
                let v = decode_i24(b);
                *dst = if HAS_MIX {
                    [v * m0[0], v * m0[1]]
                } else {
                    [v, v]
                };
            }
        }
    }

    #[target_feature(enable = "avx512f,avx512vl,avx512dq,avx512bw,avx512vbmi,avx2,fma")]
    unsafe fn decode_i16_stereo_avx512<const HAS_MIX: bool>(
        src: &[u8],
        out: &mut [[f32; 2]],
        m: [[f32; 2]; 2],
    ) {
        let n = out.len();
        let mut s_ptr = src.as_ptr();
        let mut d_ptr = out.as_mut_ptr().cast::<f32>();
        let v_scale512 = _mm512_set1_ps(INV_I16);
        let vg0_512 = _mm512_setr_ps(
            m[0][0], m[0][1], m[0][0], m[0][1], m[0][0], m[0][1], m[0][0], m[0][1], m[0][0],
            m[0][1], m[0][0], m[0][1], m[0][0], m[0][1], m[0][0], m[0][1],
        );
        let vg1_512 = _mm512_setr_ps(
            m[1][0], m[1][1], m[1][0], m[1][1], m[1][0], m[1][1], m[1][0], m[1][1], m[1][0],
            m[1][1], m[1][0], m[1][1], m[1][0], m[1][1], m[1][0], m[1][1],
        );

        let mut i = 0usize;
        // 8 stereo frames = 16 i16 = 32 bytes -> 16 f32 (64 bytes).
        while i + 8 <= n {
            // SAFETY: `i + 8 <= n` guarantees `s_ptr[0..32]` and `d_ptr[0..16]` are in bounds.
            unsafe {
                let raw = _mm256_loadu_si256(s_ptr.cast::<__m256i>());
                let mut f =
                    _mm512_mul_ps(_mm512_cvtepi32_ps(_mm512_cvtepi16_epi32(raw)), v_scale512);
                if HAS_MIX {
                    let vl = _mm512_moveldup_ps(f);
                    let vr = _mm512_movehdup_ps(f);
                    f = _mm512_add_ps(_mm512_mul_ps(vl, vg0_512), _mm512_mul_ps(vr, vg1_512));
                }
                _mm512_storeu_ps(d_ptr, f);
                s_ptr = s_ptr.add(32);
                d_ptr = d_ptr.add(16);
            }
            i += 8;
        }
        if i + 4 <= n {
            let v_scale256 = _mm256_set1_ps(INV_I16);
            // SAFETY: `i + 4 <= n` guarantees `s_ptr[0..16]` and `d_ptr[0..8]` are in bounds.
            unsafe {
                let raw = _mm_loadu_si128(s_ptr.cast::<__m128i>());
                let mut f =
                    _mm256_mul_ps(_mm256_cvtepi32_ps(_mm256_cvtepi16_epi32(raw)), v_scale256);
                if HAS_MIX {
                    let vg0 = _mm512_castps512_ps256(vg0_512);
                    let vg1 = _mm512_castps512_ps256(vg1_512);
                    let vl = _mm256_moveldup_ps(f);
                    let vr = _mm256_movehdup_ps(f);
                    f = _mm256_add_ps(_mm256_mul_ps(vl, vg0), _mm256_mul_ps(vr, vg1));
                }
                _mm256_storeu_ps(d_ptr, f);
            }
            i += 4;
        }
        decode_i16_stereo_tail::<HAS_MIX>(src, out, i, m);
    }

    #[target_feature(enable = "avx2")]
    unsafe fn decode_i16_stereo_avx2<const HAS_MIX: bool>(
        src: &[u8],
        out: &mut [[f32; 2]],
        m: [[f32; 2]; 2],
    ) {
        let n = out.len();
        let mut s_ptr = src.as_ptr();
        let mut d_ptr = out.as_mut_ptr().cast::<f32>();
        let v_scale = _mm256_set1_ps(INV_I16);
        let vg0 = _mm256_setr_ps(
            m[0][0], m[0][1], m[0][0], m[0][1], m[0][0], m[0][1], m[0][0], m[0][1],
        );
        let vg1 = _mm256_setr_ps(
            m[1][0], m[1][1], m[1][0], m[1][1], m[1][0], m[1][1], m[1][0], m[1][1],
        );

        let mut i = 0usize;
        while i + 4 <= n {
            // SAFETY: `i + 4 <= n` guarantees `s_ptr[0..16]` and `d_ptr[0..8]` are in bounds.
            unsafe {
                let raw = _mm_loadu_si128(s_ptr.cast::<__m128i>());
                let mut f = _mm256_mul_ps(_mm256_cvtepi32_ps(_mm256_cvtepi16_epi32(raw)), v_scale);
                if HAS_MIX {
                    let vl = _mm256_moveldup_ps(f);
                    let vr = _mm256_movehdup_ps(f);
                    f = _mm256_add_ps(_mm256_mul_ps(vl, vg0), _mm256_mul_ps(vr, vg1));
                }
                _mm256_storeu_ps(d_ptr, f);
                s_ptr = s_ptr.add(16);
                d_ptr = d_ptr.add(8);
            }
            i += 4;
        }
        decode_i16_stereo_tail::<HAS_MIX>(src, out, i, m);
    }

    #[inline(always)]
    fn decode_i16_stereo_tail<const HAS_MIX: bool>(
        src: &[u8],
        out: &mut [[f32; 2]],
        start: usize,
        m: [[f32; 2]; 2],
    ) {
        if let (Some(s_rem), Some(o_rem)) = (src.get(start * 4..), out.get_mut(start..)) {
            let (chunks, _) = s_rem.as_chunks::<4>();
            for (dst, &[a, b, c, d]) in o_rem.iter_mut().zip(chunks) {
                let v = [decode_i16([a, b]), decode_i16([c, d])];
                *dst = if HAS_MIX {
                    [
                        v[0] * m[0][0] + v[1] * m[1][0],
                        v[0] * m[0][1] + v[1] * m[1][1],
                    ]
                } else {
                    v
                };
            }
        }
    }

    #[target_feature(enable = "avx2")]
    unsafe fn decode_i16_mono_avx2<const HAS_MIX: bool>(
        src: &[u8],
        out: &mut [[f32; 2]],
        m0: [f32; 2],
    ) {
        let n = out.len();
        let mut s_ptr = src.as_ptr();
        let mut d_ptr = out.as_mut_ptr().cast::<f32>();
        let v_scale = _mm256_set1_ps(INV_I16);
        let vg = _mm256_setr_ps(m0[0], m0[1], m0[0], m0[1], m0[0], m0[1], m0[0], m0[1]);

        let mut i = 0usize;
        while i + 8 <= n {
            // SAFETY: `i + 8 <= n` guarantees `s_ptr[0..16]` and `d_ptr[0..16]` are in bounds.
            unsafe {
                let raw = _mm_loadu_si128(s_ptr.cast::<__m128i>());
                let f = _mm256_mul_ps(_mm256_cvtepi32_ps(_mm256_cvtepi16_epi32(raw)), v_scale);
                let lo = _mm256_unpacklo_ps(f, f);
                let hi = _mm256_unpackhi_ps(f, f);
                let mut out_lo = _mm256_permute2f128_ps::<0x20>(lo, hi);
                let mut out_hi = _mm256_permute2f128_ps::<0x31>(lo, hi);
                if HAS_MIX {
                    out_lo = _mm256_mul_ps(out_lo, vg);
                    out_hi = _mm256_mul_ps(out_hi, vg);
                }
                _mm256_storeu_ps(d_ptr, out_lo);
                _mm256_storeu_ps(d_ptr.add(8), out_hi);
                s_ptr = s_ptr.add(16);
                d_ptr = d_ptr.add(16);
            }
            i += 8;
        }
        if let (Some(s_rem), Some(o_rem)) = (src.get(i * 2..), out.get_mut(i..)) {
            let (chunks, _) = s_rem.as_chunks::<2>();
            for (dst, &b) in o_rem.iter_mut().zip(chunks) {
                let v = decode_i16(b);
                *dst = if HAS_MIX {
                    [v * m0[0], v * m0[1]]
                } else {
                    [v, v]
                };
            }
        }
    }

    #[cfg(test)]
    pub(super) fn test_all_tiers_i24_stereo(
        src: &[u8],
        mix: Option<&Mix>,
    ) -> (Vec<[f32; 2]>, Vec<[f32; 2]>) {
        let frames = src.len() / 6;
        let mut out_avx2 = vec![[0.0f32; 2]; frames];
        let mut out_avx512 = vec![[0.0f32; 2]; frames];
        let m = mix.map_or([[0.0; 2]; 2], |mx| [mx[0], mx[1]]);
        let tier = detect_tier();
        if tier >= 2 {
            // SAFETY: tier >= 2 guarantees AVX2.
            unsafe {
                if mix.is_some() {
                    decode_i24_stereo_avx2::<true>(src, &mut out_avx2, m);
                } else {
                    decode_i24_stereo_avx2::<false>(src, &mut out_avx2, m);
                }
            }
        }
        if tier >= 3 {
            // SAFETY: tier >= 3 guarantees AVX-512F/VL/DQ/BW/VBMI + AVX2 + FMA.
            unsafe {
                if mix.is_some() {
                    decode_i24_stereo_avx512::<true>(src, &mut out_avx512, m);
                } else {
                    decode_i24_stereo_avx512::<false>(src, &mut out_avx512, m);
                }
            }
        } else {
            out_avx512.clone_from(&out_avx2);
        }
        (out_avx2, out_avx512)
    }

    #[cfg(test)]
    pub(super) fn test_all_tiers_i16_stereo(
        src: &[u8],
        mix: Option<&Mix>,
    ) -> (Vec<[f32; 2]>, Vec<[f32; 2]>) {
        let frames = src.len() / 4;
        let mut out_avx2 = vec![[0.0f32; 2]; frames];
        let mut out_avx512 = vec![[0.0f32; 2]; frames];
        let m = mix.map_or([[0.0; 2]; 2], |mx| [mx[0], mx[1]]);
        let tier = detect_tier();
        if tier >= 2 {
            // SAFETY: tier >= 2 guarantees AVX2.
            unsafe {
                if mix.is_some() {
                    decode_i16_stereo_avx2::<true>(src, &mut out_avx2, m);
                } else {
                    decode_i16_stereo_avx2::<false>(src, &mut out_avx2, m);
                }
            }
        }
        if tier >= 3 {
            // SAFETY: tier >= 3 guarantees AVX-512F/VL/DQ/BW/VBMI + AVX2 + FMA.
            unsafe {
                if mix.is_some() {
                    decode_i16_stereo_avx512::<true>(src, &mut out_avx512, m);
                } else {
                    decode_i16_stereo_avx512::<false>(src, &mut out_avx512, m);
                }
            }
        } else {
            out_avx512.clone_from(&out_avx2);
        }
        (out_avx2, out_avx512)
    }
}

/// Each `F`-byte frame of `src` into `out` through [`stereo`] or [`mixed`],
/// unrolled 4 frames at a time via `as_chunks` for auto-vectorization.
#[inline(always)]
fn frames<const F: usize, const C: usize>(
    src: &[u8],
    out: &mut [[f32; 2]],
    mix: Option<&Mix>,
    value: impl Fn(&[u8; F]) -> [f32; C],
) {
    let (chunks, _) = src.as_chunks::<F>();
    let (out4, out_rem) = out.as_chunks_mut::<4>();
    let (src4, src_rem) = chunks.as_chunks::<4>();
    match mix {
        Some(mix) => {
            for (dst, [c0, c1, c2, c3]) in out4.iter_mut().zip(src4) {
                *dst = [
                    mixed(value(c0), mix),
                    mixed(value(c1), mix),
                    mixed(value(c2), mix),
                    mixed(value(c3), mix),
                ];
            }
            for (frame, chunk) in out_rem.iter_mut().zip(src_rem) {
                *frame = mixed(value(chunk), mix);
            }
        }
        None => {
            for (dst, [c0, c1, c2, c3]) in out4.iter_mut().zip(src4) {
                *dst = [
                    stereo(value(c0)),
                    stereo(value(c1)),
                    stereo(value(c2)),
                    stereo(value(c3)),
                ];
            }
            for (frame, chunk) in out_rem.iter_mut().zip(src_rem) {
                *frame = stereo(value(chunk));
            }
        }
    }
}

/// A frame of 1 or 2 channel values as [`emit`] plays it without a mix.
#[inline(always)]
pub(crate) fn stereo<const C: usize>(v: [f32; C]) -> [f32; 2] {
    match v.as_slice() {
        &[l, r, ..] => [l, r],
        &[m] => [m, m],
        [] => [0.0; 2],
    }
}

/// A frame of channel values through `mix`, summed as [`emit`] sums them.
#[inline(always)]
pub(crate) fn mixed<const C: usize>(v: [f32; C], mix: &Mix) -> [f32; 2] {
    v.iter().zip(mix).fold([0.0; 2], |[l, r], (v, gain)| {
        [l + v * gain[0], r + v * gain[1]]
    })
}

/// Writes frame `n` of `out` from `value(n, channel)`. With `mix`, channel
/// `c` adds `mix[c]` times its value to the outputs; without, mono plays on
/// both sides and channels past the second are not played.
pub(crate) fn emit(
    channels: usize,
    value: impl Fn(usize, usize) -> f32,
    out: &mut [[f32; 2]],
    mix: Option<&Mix>,
) {
    if let Some(mix) = mix {
        let rows = mix.iter().take(channels);
        for (n, frame) in out.iter_mut().enumerate() {
            *frame = rows
                .clone()
                .enumerate()
                .fold([0.0; 2], |[l, r], (c, gain)| {
                    let v = value(n, c);
                    [l + v * gain[0], r + v * gain[1]]
                });
        }
        return;
    }
    for (n, frame) in out.iter_mut().enumerate() {
        let left = value(n, 0);
        let right = if channels >= 2 { value(n, 1) } else { left };
        *frame = [left, right];
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn decode(fmt: SampleFmt, bytes: &[u8], frames: usize) -> Vec<[f32; 2]> {
        let mut out = vec![[9.0; 2]; frames];
        fmt.decode(bytes, 0, &mut out, None);
        out
    }

    #[test]
    fn a_mix_sums_each_channel_into_both_outputs_by_its_row() {
        let fmt = SampleFmt {
            encoding: Encoding::I16,
            channels: 3,
        };
        let bytes = [0x00, 0x40, 0x00, 0x20, 0x00, 0xC0]; // 0.5, 0.25, -0.5
        let mut mix = [[0.0; 2]; MAX_CHANNELS];
        mix[0] = [1.0, 0.0];
        mix[2] = [0.5, 1.0];
        let mut out = [[9.0; 2]];
        fmt.decode(&bytes, 0, &mut out, Some(&mix));
        assert_eq!(out, [[0.25, -0.5]]);
    }

    #[test]
    fn i16_stereo_decodes_both_sides() {
        let fmt = SampleFmt {
            encoding: Encoding::I16,
            channels: 2,
        };
        let bytes = [0x00, 0x40, 0x00, 0xC0]; // 16384, -16384
        assert_eq!(decode(fmt, &bytes, 1), vec![[0.5, -0.5]]);
    }

    #[test]
    fn i24_mono_plays_on_both_sides_and_keeps_its_sign() {
        let fmt = SampleFmt {
            encoding: Encoding::I24,
            channels: 1,
        };
        let bytes = [0x00, 0x00, 0xC0, 0x00, 0x00, 0x40]; // -4194304, 4194304
        assert_eq!(decode(fmt, &bytes, 2), vec![[-0.5, -0.5], [0.5, 0.5]]);
    }

    #[test]
    fn f32_round_trips_and_reads_past_the_end_as_silence() {
        let fmt = SampleFmt {
            encoding: Encoding::F32,
            channels: 1,
        };
        let bytes = 0.25f32.to_le_bytes();
        assert_eq!(decode(fmt, &bytes, 2), vec![[0.25, 0.25], [0.0, 0.0]]);
    }

    #[test]
    fn simd_i24_and_i16_match_scalar_bit_exact_across_lengths_and_mix() {
        let mut mix = [[0.0f32; 2]; MAX_CHANNELS];
        mix[0] = [0.75, -0.25];
        mix[1] = [0.5, 0.875];

        // Deterministic PRNG covering sign extremes, boundaries, and odd tail lengths 0..=37.
        let mut seed = 0x1234_5678_9abc_def0u64;
        let mut next_u8 = || -> u8 {
            seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1);
            (seed >> 56) as u8
        };

        for frames_n in 0..=37usize {
            // I24 stereo & mono
            let mut b24_s = vec![0u8; frames_n * 6];
            for b in &mut b24_s {
                *b = next_u8();
            }
            // Inject extreme 24-bit values (-2^23, 2^23-1, 0, -1, 1) when space permits.
            if frames_n >= 3 {
                let extremes: [[u8; 3]; 6] = [
                    [0x00, 0x00, 0x80], // -8388608
                    [0xff, 0xff, 0x7f], // +8388607
                    [0x00, 0x00, 0x00], // 0
                    [0xff, 0xff, 0xff], // -1
                    [0x01, 0x00, 0x00], // +1
                    [0x00, 0x00, 0xc0], // -4194304
                ];
                for (k, ex) in extremes.iter().enumerate() {
                    if let Some(slot) = b24_s.get_mut(k * 3..k * 3 + 3) {
                        slot.copy_from_slice(ex);
                    }
                }
            }
            let fmt_i24_s = SampleFmt {
                encoding: Encoding::I24,
                channels: 2,
            };
            for mx in [None, Some(&mix)] {
                let mut ref_out = vec![[0.0f32; 2]; frames_n];
                frames::<6, _>(&b24_s, &mut ref_out, mx, |&[a, b, c, d, e, f]| {
                    [decode_i24([a, b, c]), decode_i24([d, e, f])]
                });
                let mut fast_out = vec![[9.0f32; 2]; frames_n];
                fmt_i24_s.decode(&b24_s, 0, &mut fast_out, mx);
                assert_eq!(fast_out, ref_out, "I24 stereo mismatch len={frames_n}");
                #[cfg(target_arch = "x86_64")]
                {
                    let (a2, a512) = simd::test_all_tiers_i24_stereo(&b24_s, mx);
                    assert_eq!(a2, ref_out, "I24 stereo AVX2 mismatch len={frames_n}");
                    assert_eq!(a512, ref_out, "I24 stereo AVX512 mismatch len={frames_n}");
                }
            }

            let mut b24_m = vec![0u8; frames_n * 3];
            for b in &mut b24_m {
                *b = next_u8();
            }
            let fmt_i24_m = SampleFmt {
                encoding: Encoding::I24,
                channels: 1,
            };
            for mx in [None, Some(&mix)] {
                let mut ref_out = vec![[0.0f32; 2]; frames_n];
                frames::<3, _>(&b24_m, &mut ref_out, mx, |&b| [decode_i24(b); 1]);
                let mut fast_out = vec![[9.0f32; 2]; frames_n];
                fmt_i24_m.decode(&b24_m, 0, &mut fast_out, mx);
                assert_eq!(fast_out, ref_out, "I24 mono mismatch len={frames_n}");
            }

            // I16 stereo & mono
            let mut b16_s = vec![0u8; frames_n * 4];
            for b in &mut b16_s {
                *b = next_u8();
            }
            if frames_n >= 2 {
                let extremes: [[u8; 2]; 4] = [
                    [0x00, 0x80], // -32768
                    [0xff, 0x7f], // +32767
                    [0x00, 0x00], // 0
                    [0xff, 0xff], // -1
                ];
                for (k, ex) in extremes.iter().enumerate() {
                    if let Some(slot) = b16_s.get_mut(k * 2..k * 2 + 2) {
                        slot.copy_from_slice(ex);
                    }
                }
            }
            let fmt_i16_s = SampleFmt {
                encoding: Encoding::I16,
                channels: 2,
            };
            for mx in [None, Some(&mix)] {
                let mut ref_out = vec![[0.0f32; 2]; frames_n];
                frames::<4, _>(&b16_s, &mut ref_out, mx, |&[a, b, c, d]| {
                    [decode_i16([a, b]), decode_i16([c, d])]
                });
                let mut fast_out = vec![[9.0f32; 2]; frames_n];
                fmt_i16_s.decode(&b16_s, 0, &mut fast_out, mx);
                assert_eq!(fast_out, ref_out, "I16 stereo mismatch len={frames_n}");
                #[cfg(target_arch = "x86_64")]
                {
                    let (a2, a512) = simd::test_all_tiers_i16_stereo(&b16_s, mx);
                    assert_eq!(a2, ref_out, "I16 stereo AVX2 mismatch len={frames_n}");
                    assert_eq!(a512, ref_out, "I16 stereo AVX512 mismatch len={frames_n}");
                }
            }

            let mut b16_m = vec![0u8; frames_n * 2];
            for b in &mut b16_m {
                *b = next_u8();
            }
            let fmt_i16_m = SampleFmt {
                encoding: Encoding::I16,
                channels: 1,
            };
            for mx in [None, Some(&mix)] {
                let mut ref_out = vec![[0.0f32; 2]; frames_n];
                frames::<2, _>(&b16_m, &mut ref_out, mx, |&b| [decode_i16(b); 1]);
                let mut fast_out = vec![[9.0f32; 2]; frames_n];
                fmt_i16_m.decode(&b16_m, 0, &mut fast_out, mx);
                assert_eq!(fast_out, ref_out, "I16 mono mismatch len={frames_n}");
            }
        }
    }

    #[test]
    fn i24_shift8_scale_is_bit_exact_for_all_2_pow_24_values() {
        const INV_I24_SHIFT8: f32 = 1.0 / 2_147_483_648.0;
        for raw in 0u32..(1u32 << 24) {
            let b = [raw as u8, (raw >> 8) as u8, (raw >> 16) as u8];
            let ref_v = decode_i24(b);
            let shifted = i32::from_le_bytes([0, b[0], b[1], b[2]]);
            let fast_v = (shifted as f32) * INV_I24_SHIFT8;
            assert_eq!(
                fast_v.to_bits(),
                ref_v.to_bits(),
                "bit mismatch at raw={raw:#x}"
            );
        }
    }

    #[test]
    #[ignore = "benchmark"]
    fn bench_pcm_decode_simd_vs_scalar() {
        use std::hint::black_box;
        use std::time::Instant;
        let n = 256usize;
        let iters = 200_000usize;
        let b24: Vec<u8> = (0..n * 6)
            .map(|i| (i.wrapping_mul(37) & 0xff) as u8)
            .collect();
        let b16: Vec<u8> = (0..n * 4)
            .map(|i| (i.wrapping_mul(53) & 0xff) as u8)
            .collect();
        let mut out = vec![[0.0f32; 2]; n];

        let t0 = Instant::now();
        for _ in 0..iters {
            frames::<6, _>(&b24, &mut out, None, |&[a, b, c, d, e, f]| {
                [decode_i24([a, b, c]), decode_i24([d, e, f])]
            });
            black_box(&out);
        }
        let i24_scalar_ns = t0.elapsed().as_nanos() as f64 / iters as f64;

        let fmt24 = SampleFmt {
            encoding: Encoding::I24,
            channels: 2,
        };
        let t1 = Instant::now();
        for _ in 0..iters {
            fmt24.decode(&b24, 0, &mut out, None);
            black_box(&out);
        }
        let i24_simd_ns = t1.elapsed().as_nanos() as f64 / iters as f64;

        let t2 = Instant::now();
        for _ in 0..iters {
            frames::<4, _>(&b16, &mut out, None, |&[a, b, c, d]| {
                [decode_i16([a, b]), decode_i16([c, d])]
            });
            black_box(&out);
        }
        let i16_scalar_ns = t2.elapsed().as_nanos() as f64 / iters as f64;

        let fmt16 = SampleFmt {
            encoding: Encoding::I16,
            channels: 2,
        };
        let t3 = Instant::now();
        for _ in 0..iters {
            fmt16.decode(&b16, 0, &mut out, None);
            black_box(&out);
        }
        let i16_simd_ns = t3.elapsed().as_nanos() as f64 / iters as f64;

        println!(
            "I24 stereo 256f: scalar={i24_scalar_ns:6.1} ns  SIMD={i24_simd_ns:5.1} ns  ({:.2}x)",
            i24_scalar_ns / i24_simd_ns
        );
        println!(
            "I16 stereo 256f: scalar={i16_scalar_ns:6.1} ns  SIMD={i16_simd_ns:5.1} ns  ({:.2}x)",
            i16_scalar_ns / i16_simd_ns
        );
    }
}
