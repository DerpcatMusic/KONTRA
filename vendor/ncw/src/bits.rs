//! Bit-level primitives shared by the block decoders.

/// Unpack little-endian bit-packed signed integers of `bits` width (1..=32).
pub fn packed_values(data: &[u8], bits: usize) -> PackedValues<'_> {
    debug_assert!((1..=32).contains(&bits));
    PackedValues {
        data: data.iter(),
        bits,
        mask: (1u64 << bits) - 1,
        accumulator: 0,
        available: 0,
    }
}

pub struct PackedValues<'a> {
    data: std::slice::Iter<'a, u8>,
    bits: usize,
    mask: u64,
    accumulator: u64,
    available: usize,
}

impl Iterator for PackedValues<'_> {
    type Item = i32;

    fn next(&mut self) -> Option<i32> {
        while self.available < self.bits {
            let &byte = self.data.next()?;
            self.accumulator |= (byte as u64) << self.available;
            self.available += 8;
        }
        let value = sign_extend((self.accumulator & self.mask) as u32, self.bits);
        self.accumulator >>= self.bits;
        self.available -= self.bits;
        Some(value)
    }
}

/// Bytes of the widest block body.
pub const BLOCK_BYTES: usize = 32 * crate::SAMPLES_PER_BLOCK / 8;

/// Unpack one block body of `bits`-wide (1..=32) little-endian signed values
/// into `out`. With `base`, the values are deltas: each is replaced by the
/// running sum before it, starting at `base` (wrapping). The body needs no padding.
pub fn unpack_block(
    data: &[u8],
    bits: usize,
    base: Option<i32>,
    out: &mut [i32; crate::SAMPLES_PER_BLOCK],
) {
    debug_assert!((1..=32).contains(&bits));
    // One copy per width: every shift and offset becomes a constant.
    macro_rules! widths {
        ($($b:literal)*) => {
            match (bits, base) {
                $(($b, None) => unpack_fixed::<$b, false>(data, 0, out),)*
                $(($b, Some(base)) => unpack_fixed::<$b, true>(data, base, out),)*
                _ => out.fill(0),
            }
        };
    }
    widths!(1 2 3 4 5 6 7 8 9 10 11 12 13 14 15 16 17 18 19 20 21 22 23 24 25 26 27 28 29 30 31 32)
}

/// [`unpack_block`] at a fixed width: eight values fill exactly `B` bytes.
/// Dispatches to AVX-512VBMI or AVX2 on x86_64 for all `B <= 25` plus `B = 32`,
/// with a fast scalar fallback for `26..=31` and non-x86 targets.
fn unpack_fixed<const B: usize, const DELTA: bool>(
    data: &[u8],
    current: i32,
    out: &mut [i32; crate::SAMPLES_PER_BLOCK],
) {
    #[cfg(target_arch = "x86_64")]
    if (B <= 25 || B == 32) && data.len() >= B * (crate::SAMPLES_PER_BLOCK / 8) {
        let tier = simd_x86::tier();
        if tier >= 3 {
            // SAFETY: `tier >= 3` verified AVX-512F/VL/DQ/BW/VBMI and `data.len() >= B * 64`.
            unsafe { simd_x86::unpack_avx512::<B, DELTA>(data, current, out) };
            return;
        }
        if tier >= 2 {
            // SAFETY: `tier >= 2` verified AVX2 and `data.len() >= B * 64`.
            unsafe { simd_x86::unpack_avx2::<B, DELTA>(data, current, out) };
            return;
        }
    }
    unpack_fixed_scalar::<B, DELTA>(data, current, out);
}

/// Fast scalar unpacker: loads `B`-byte groups once when `B < 8` and uses direct
/// 8-byte unaligned loads when `B >= 8`.
fn unpack_fixed_scalar<const B: usize, const DELTA: bool>(
    data: &[u8],
    mut current: i32,
    out: &mut [i32; crate::SAMPLES_PER_BLOCK],
) {
    if B == 32 && !DELTA {
        let (chunks, _) = data.as_chunks::<4>();
        for (&chunk, dst) in chunks.iter().zip(out.iter_mut()) {
            *dst = i32::from_le_bytes(chunk);
        }
        return;
    }
    if B < 8 {
        let (src_chunks, _) = data.as_chunks::<B>();
        let (out_chunks, _) = out.as_chunks_mut::<8>();
        for (bytes, values) in src_chunks.iter().zip(out_chunks.iter_mut()) {
            let mut word = [0u8; 8];
            word[..B].copy_from_slice(bytes);
            let mut acc = u64::from_le_bytes(word);
            for value in values.iter_mut() {
                let v = sign_extend(acc as u32, B);
                acc >>= B;
                *value = if DELTA {
                    let before = current;
                    current = current.wrapping_add(v);
                    before
                } else {
                    v
                };
            }
        }
        return;
    }
    let (src_chunks, _) = data.as_chunks::<B>();
    let (out_chunks, _) = out.as_chunks_mut::<8>();
    for (bytes, values) in src_chunks.iter().zip(out_chunks.iter_mut()) {
        for (k, value) in values.iter_mut().enumerate() {
            let bit = k * B;
            let byte = (bit / 8).min(B - 8);
            let raw = u64::from_le_bytes([
                bytes[byte],
                bytes[byte + 1],
                bytes[byte + 2],
                bytes[byte + 3],
                bytes[byte + 4],
                bytes[byte + 5],
                bytes[byte + 6],
                bytes[byte + 7],
            ]) >> (bit - byte * 8);
            let v = sign_extend(raw as u32, B);
            *value = if DELTA {
                let before = current;
                current = current.wrapping_add(v);
                before
            } else {
                v
            };
        }
    }
}

/// Sign-extend the low `bits` bits of `raw` to an i32.
#[inline(always)]
pub fn sign_extend(raw: u32, bits: usize) -> i32 {
    let shift = 32 - bits as u32;
    ((raw << shift) as i32) >> shift
}

#[cfg(target_arch = "x86_64")]
mod simd_x86 {
    use std::arch::x86_64::*;
    use std::sync::atomic::{AtomicU8, Ordering};

    static TIER: AtomicU8 = AtomicU8::new(0);

    #[inline(always)]
    pub(super) fn tier() -> u8 {
        let t = TIER.load(Ordering::Relaxed);
        if t != 0 {
            return t;
        }
        detect_slow()
    }

    #[cold]
    fn detect_slow() -> u8 {
        let t = if is_x86_feature_detected!("avx512f")
            && is_x86_feature_detected!("avx512vl")
            && is_x86_feature_detected!("avx512dq")
            && is_x86_feature_detected!("avx512bw")
            && is_x86_feature_detected!("avx512vbmi")
            && is_x86_feature_detected!("avx2")
        {
            3
        } else if is_x86_feature_detected!("avx2") {
            2
        } else {
            1
        };
        TIER.store(t, Ordering::Relaxed);
        t
    }

    /// 64-byte permutation indices gathering 16 `B`-bit fields (each inside 4 bytes
    /// for `1 <= B <= 25`) from a single 64-byte load (`2*B <= 50` bytes).
    const fn perm512<const B: usize>() -> [u8; 64] {
        let mut t = [0u8; 64];
        let mut k = 0;
        while k < 16 {
            let b = ((k * B) / 8) as u8;
            t[k * 4] = b;
            t[k * 4 + 1] = b + 1;
            t[k * 4 + 2] = b + 2;
            t[k * 4 + 3] = b + 3;
            k += 1;
        }
        t
    }

    /// Left-shift counts moving each `B`-bit field's sign bit to bit 31.
    const fn lshift512<const B: usize>() -> [i32; 16] {
        let mut t = [0i32; 16];
        let mut k = 0;
        while k < 16 {
            let r = (k * B) & 7;
            t[k] = (32 - B - r) as i32;
            k += 1;
        }
        t
    }

    /// Two-lane 128-bit shuffle indices for AVX2: low lane reads from `src`,
    /// high lane reads from `src + B / 2`. For all `1 <= B <= 25`, every sample's
    /// 4-byte window stays strictly within its 16-byte lane.
    const fn shuf256<const B: usize>() -> [u8; 32] {
        let mut t = [0u8; 32];
        let mut k = 0;
        while k < 4 {
            let b = ((k * B) / 8) as u8;
            t[k * 4] = b;
            t[k * 4 + 1] = b + 1;
            t[k * 4 + 2] = b + 2;
            t[k * 4 + 3] = b + 3;
            k += 1;
        }
        let base = B / 2;
        while k < 8 {
            let b = ((k * B) / 8 - base) as u8;
            t[k * 4] = b;
            t[k * 4 + 1] = b + 1;
            t[k * 4 + 2] = b + 2;
            t[k * 4 + 3] = b + 3;
            k += 1;
        }
        t
    }

    const fn lshift256<const B: usize>() -> [i32; 8] {
        let mut t = [0i32; 8];
        let mut k = 0;
        while k < 8 {
            let r = (k * B) & 7;
            t[k] = (32 - B - r) as i32;
            k += 1;
        }
        t
    }

    #[target_feature(enable = "avx512f,avx512vl,avx512dq,avx512bw,avx512vbmi,avx2")]
    #[inline]
    unsafe fn exclusive_prefix_512(
        v: __m512i,
        carry: &mut __m512i,
        zero: __m512i,
        splat15: __m512i,
    ) -> __m512i {
        // 4-step Kogge-Stone inclusive prefix sum across 16 x i32 lanes (wrapping).
        let p1 = _mm512_add_epi32(v, _mm512_alignr_epi32::<15>(v, zero));
        let p2 = _mm512_add_epi32(p1, _mm512_alignr_epi32::<14>(p1, zero));
        let p4 = _mm512_add_epi32(p2, _mm512_alignr_epi32::<12>(p2, zero));
        let p8 = _mm512_add_epi32(p4, _mm512_alignr_epi32::<8>(p4, zero));
        // Exclusive prefix = inclusive - v, plus incoming carry.
        let out = _mm512_add_epi32(_mm512_sub_epi32(p8, v), *carry);
        // Carry advances by lane 15 (sum of all 16 deltas).
        let total = _mm512_permutexvar_epi32(splat15, p8);
        *carry = _mm512_add_epi32(*carry, total);
        out
    }

    #[target_feature(enable = "avx2")]
    #[inline]
    unsafe fn exclusive_prefix_256(v: __m256i, carry: &mut __m256i) -> __m256i {
        // Within-lane 4-element inclusive prefix sum.
        let p1 = _mm256_add_epi32(v, _mm256_slli_si256::<4>(v));
        let p2 = _mm256_add_epi32(p1, _mm256_slli_si256::<8>(p1));
        // Broadcast lane 3 into lanes 4..7 (zeros in lanes 0..3).
        let lane3 = _mm256_shuffle_epi32::<0xFF>(p2);
        let cross = _mm256_permute2x128_si256::<0x08>(lane3, lane3);
        let p = _mm256_add_epi32(p2, cross);
        let out = _mm256_add_epi32(_mm256_sub_epi32(p, v), *carry);
        // Broadcast lane 7 into all 8 lanes and advance carry.
        let hi = _mm256_permute2x128_si256::<0x11>(p, p);
        let total = _mm256_shuffle_epi32::<0xFF>(hi);
        *carry = _mm256_add_epi32(*carry, total);
        out
    }

    /// # Safety
    /// Caller must verify AVX-512F/VL/DQ/BW/VBMI, `B <= 25 || B == 32`, and
    /// `data.len() >= B * 64`.
    #[target_feature(enable = "avx512f,avx512vl,avx512dq,avx512bw,avx512vbmi,avx2")]
    pub(super) unsafe fn unpack_avx512<const B: usize, const DELTA: bool>(
        data: &[u8],
        current: i32,
        out: &mut [i32; crate::SAMPLES_PER_BLOCK],
    ) {
        let mut carry = _mm512_set1_epi32(current);
        let zero = _mm512_setzero_si512();
        let splat15 = _mm512_set1_epi32(15);
        let s_ptr = data.as_ptr();
        let d_ptr = out.as_mut_ptr();

        if B == 32 {
            for g in 0..32usize {
                // SAFETY: `g * 64 + 64 <= 2048 == B * 64 <= data.len()` and `g * 16 + 16 <= 512`.
                unsafe {
                    let v = _mm512_loadu_si512(s_ptr.add(g * 64).cast());
                    let res = if DELTA {
                        exclusive_prefix_512(v, &mut carry, zero, splat15)
                    } else {
                        v
                    };
                    _mm512_storeu_si512(d_ptr.add(g * 16).cast(), res);
                }
            }
            return;
        }
        if B == 16 {
            for g in 0..32usize {
                // SAFETY: `g * 32 + 32 <= 1024 <= data.len()` and `g * 16 + 16 <= 512`.
                unsafe {
                    let raw = _mm256_loadu_si256(s_ptr.add(g * 32).cast());
                    let v = _mm512_cvtepi16_epi32(raw);
                    let res = if DELTA {
                        exclusive_prefix_512(v, &mut carry, zero, splat15)
                    } else {
                        v
                    };
                    _mm512_storeu_si512(d_ptr.add(g * 16).cast(), res);
                }
            }
            return;
        }
        if B == 8 {
            for g in 0..32usize {
                // SAFETY: `g * 16 + 16 <= 512 <= data.len()` and `g * 16 + 16 <= 512`.
                unsafe {
                    let raw = _mm_loadu_si128(s_ptr.add(g * 16).cast());
                    let v = _mm512_cvtepi8_epi32(raw);
                    let res = if DELTA {
                        exclusive_prefix_512(v, &mut carry, zero, splat15)
                    } else {
                        v
                    };
                    _mm512_storeu_si512(d_ptr.add(g * 16).cast(), res);
                }
            }
            return;
        }

        // General 1..=25 bit width: 16 samples occupy `2 * B <= 50` bytes.
        let perm_arr = perm512::<B>();
        let lshift_arr = lshift512::<B>();
        // SAFETY: stack arrays are 64 bytes wide.
        let perm = unsafe { _mm512_loadu_si512(perm_arr.as_ptr().cast()) };
        let lshift = unsafe { _mm512_loadu_si512(lshift_arr.as_ptr().cast()) };
        let rshift = _mm_cvtsi32_si128((32 - B) as i32);
        let len = data.len();
        let step = 2 * B;
        let mut g = 0usize;
        let mut off = 0usize;

        while g < 32 && off + 64 <= len {
            // SAFETY: `off + 64 <= len` and `g * 16 + 16 <= 512`.
            unsafe {
                let raw = _mm512_loadu_si512(s_ptr.add(off).cast());
                let gathered = _mm512_permutexvar_epi8(perm, raw);
                let v = _mm512_sra_epi32(_mm512_sllv_epi32(gathered, lshift), rshift);
                let res = if DELTA {
                    exclusive_prefix_512(v, &mut carry, zero, splat15)
                } else {
                    v
                };
                _mm512_storeu_si512(d_ptr.add(g * 16).cast(), res);
            }
            off += step;
            g += 1;
        }
        // Hardware byte-masked tail loads: zero over-read past `data.len()`.
        while g < 32 {
            let rem = len - off;
            let mask = if rem >= 64 {
                u64::MAX
            } else {
                (1u64 << rem) - 1
            };
            // SAFETY: masked load accesses only `s_ptr[off..off+rem]` and `g * 16 + 16 <= 512`.
            unsafe {
                let raw = _mm512_maskz_loadu_epi8(mask, s_ptr.add(off).cast());
                let gathered = _mm512_permutexvar_epi8(perm, raw);
                let v = _mm512_sra_epi32(_mm512_sllv_epi32(gathered, lshift), rshift);
                let res = if DELTA {
                    exclusive_prefix_512(v, &mut carry, zero, splat15)
                } else {
                    v
                };
                _mm512_storeu_si512(d_ptr.add(g * 16).cast(), res);
            }
            off += step;
            g += 1;
        }
    }

    /// # Safety
    /// Caller must verify AVX2, `B <= 25 || B == 32`, and `data.len() >= B * 64`.
    #[target_feature(enable = "avx2")]
    pub(super) unsafe fn unpack_avx2<const B: usize, const DELTA: bool>(
        data: &[u8],
        current: i32,
        out: &mut [i32; crate::SAMPLES_PER_BLOCK],
    ) {
        let mut carry = _mm256_set1_epi32(current);
        let s_ptr = data.as_ptr();
        let d_ptr = out.as_mut_ptr();

        if B == 32 {
            for g in 0..64usize {
                // SAFETY: `g * 32 + 32 <= 2048 <= data.len()` and `g * 8 + 8 <= 512`.
                unsafe {
                    let v = _mm256_loadu_si256(s_ptr.add(g * 32).cast());
                    let res = if DELTA {
                        exclusive_prefix_256(v, &mut carry)
                    } else {
                        v
                    };
                    _mm256_storeu_si256(d_ptr.add(g * 8).cast(), res);
                }
            }
            return;
        }
        if B == 16 {
            for g in 0..64usize {
                // SAFETY: `g * 16 + 16 <= 1024 <= data.len()` and `g * 8 + 8 <= 512`.
                unsafe {
                    let raw = _mm_loadu_si128(s_ptr.add(g * 16).cast());
                    let v = _mm256_cvtepi16_epi32(raw);
                    let res = if DELTA {
                        exclusive_prefix_256(v, &mut carry)
                    } else {
                        v
                    };
                    _mm256_storeu_si256(d_ptr.add(g * 8).cast(), res);
                }
            }
            return;
        }
        if B == 8 {
            for g in 0..64usize {
                // SAFETY: `g * 8 + 8 <= 512 <= data.len()` and `g * 8 + 8 <= 512`.
                unsafe {
                    let raw = _mm_loadl_epi64(s_ptr.add(g * 8).cast());
                    let v = _mm256_cvtepi8_epi32(raw);
                    let res = if DELTA {
                        exclusive_prefix_256(v, &mut carry)
                    } else {
                        v
                    };
                    _mm256_storeu_si256(d_ptr.add(g * 8).cast(), res);
                }
            }
            return;
        }

        // General 1..=25 bit width: 8 samples occupy `B` bytes.
        let shuf_arr = shuf256::<B>();
        let lshift_arr = lshift256::<B>();
        // SAFETY: stack arrays are 32 bytes wide.
        let shuf = unsafe { _mm256_loadu_si256(shuf_arr.as_ptr().cast()) };
        let lshift = unsafe { _mm256_loadu_si256(lshift_arr.as_ptr().cast()) };
        let rshift = _mm_cvtsi32_si128((32 - B) as i32);
        let len = data.len();
        let hi_off = B / 2;
        let reach = hi_off + 16;
        let mut g = 0usize;
        let mut off = 0usize;

        while g < 64 && off + reach <= len {
            // SAFETY: `off + hi_off + 16 <= len` and `g * 8 + 8 <= 512`.
            unsafe {
                let lo = _mm_loadu_si128(s_ptr.add(off).cast());
                let hi = _mm_loadu_si128(s_ptr.add(off + hi_off).cast());
                let raw = _mm256_set_m128i(hi, lo);
                let gathered = _mm256_shuffle_epi8(raw, shuf);
                let v = _mm256_sra_epi32(_mm256_sllv_epi32(gathered, lshift), rshift);
                let res = if DELTA {
                    exclusive_prefix_256(v, &mut carry)
                } else {
                    v
                };
                _mm256_storeu_si256(d_ptr.add(g * 8).cast(), res);
            }
            off += B;
            g += 1;
        }
        if g < 64 {
            let rem = len - off;
            let mut tail = [0u8; 64];
            tail[..rem].copy_from_slice(&data[off..]);
            let t_ptr = tail.as_ptr();
            let mut rel = 0usize;
            while g < 64 {
                // SAFETY: `rem < reach <= 28`, so `rel + reach < 56 <= 64 == tail.len()`.
                unsafe {
                    let lo = _mm_loadu_si128(t_ptr.add(rel).cast());
                    let hi = _mm_loadu_si128(t_ptr.add(rel + hi_off).cast());
                    let raw = _mm256_set_m128i(hi, lo);
                    let gathered = _mm256_shuffle_epi8(raw, shuf);
                    let v = _mm256_sra_epi32(_mm256_sllv_epi32(gathered, lshift), rshift);
                    let res = if DELTA {
                        exclusive_prefix_256(v, &mut carry)
                    } else {
                        v
                    };
                    _mm256_storeu_si256(d_ptr.add(g * 8).cast(), res);
                }
                rel += B;
                g += 1;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn unpack(data: &[u8], bits: usize) -> Vec<i32> {
        packed_values(data, bits).collect()
    }

    #[test]
    fn packed_values_sign_extend() {
        // Two 4-bit values: 0x7 and 0xF (-1), then 0x8 (-8) and 0x0.
        assert_eq!(unpack(&[0xF7, 0x08], 4), vec![7, -1, -8, 0]);
    }

    #[test]
    fn packed_values_full_width() {
        assert_eq!(unpack(&(-24i32).to_le_bytes(), 32), vec![-24]);
        assert_eq!(unpack(&(-24i16).to_le_bytes(), 16), vec![-24]);
    }

    #[test]
    fn packed_values_unaligned_width() {
        // 5-bit values 1, 2, 3 packed LSB-first: 0b00011_00010_00001 = 0x0C41
        assert_eq!(unpack(&[0x41, 0x0C], 5), vec![1, 2, 3]);
    }

    #[test]
    fn unpack_block_matches_packed_values() {
        for bits in 1..=32 {
            let len = bits * crate::SAMPLES_PER_BLOCK / 8;
            let mut data = [0u8; BLOCK_BYTES];
            for (i, byte) in data[..len].iter_mut().enumerate() {
                *byte = (i as u32).wrapping_mul(2654435761).rotate_right(13) as u8;
            }
            let expected: Vec<_> = packed_values(&data[..len], bits).collect();
            let mut out = [0; crate::SAMPLES_PER_BLOCK];
            unpack_block(&data[..len], bits, None, &mut out);
            assert_eq!(out.to_vec(), expected, "{bits} bits");

            let mut current = i32::MAX - 5;
            let deltas: Vec<_> = expected
                .iter()
                .map(|&v| {
                    let before = current;
                    current = current.wrapping_add(v);
                    before
                })
                .collect();
            unpack_block(&data[..len], bits, Some(i32::MAX - 5), &mut out);
            assert_eq!(out.to_vec(), deltas, "{bits} bits, delta");
        }
    }

    #[cfg(target_arch = "x86_64")]
    #[test]
    fn simd_tiers_match_scalar_across_all_widths() {
        macro_rules! check_width {
            ($($b:literal)*) => {{
                $(
                    let len = $b * crate::SAMPLES_PER_BLOCK / 8;
                    let mut data = vec![0u8; len];
                    for (i, byte) in data.iter_mut().enumerate() {
                        *byte = (i as u32).wrapping_mul(2654435761).rotate_right(11) as u8;
                    }
                    let mut scalar_raw = [0i32; crate::SAMPLES_PER_BLOCK];
                    let mut scalar_delta = [0i32; crate::SAMPLES_PER_BLOCK];
                    unpack_fixed_scalar::<$b, false>(&data, 0, &mut scalar_raw);
                    unpack_fixed_scalar::<$b, true>(&data, i32::MIN + 17, &mut scalar_delta);

                    if simd_x86::tier() >= 2 {
                        let mut avx2_raw = [0i32; crate::SAMPLES_PER_BLOCK];
                        let mut avx2_delta = [0i32; crate::SAMPLES_PER_BLOCK];
                        // SAFETY: tier >= 2 verified AVX2 and data.len() == B * 64.
                        unsafe {
                            simd_x86::unpack_avx2::<$b, false>(&data, 0, &mut avx2_raw);
                            simd_x86::unpack_avx2::<$b, true>(&data, i32::MIN + 17, &mut avx2_delta);
                        }
                        assert_eq!(avx2_raw, scalar_raw, "avx2 raw B={}", $b);
                        assert_eq!(avx2_delta, scalar_delta, "avx2 delta B={}", $b);
                    }
                    if simd_x86::tier() >= 3 {
                        let mut avx512_raw = [0i32; crate::SAMPLES_PER_BLOCK];
                        let mut avx512_delta = [0i32; crate::SAMPLES_PER_BLOCK];
                        // SAFETY: tier >= 3 verified AVX-512VBMI and data.len() == B * 64.
                        unsafe {
                            simd_x86::unpack_avx512::<$b, false>(&data, 0, &mut avx512_raw);
                            simd_x86::unpack_avx512::<$b, true>(&data, i32::MIN + 17, &mut avx512_delta);
                        }
                        assert_eq!(avx512_raw, scalar_raw, "avx512 raw B={}", $b);
                        assert_eq!(avx512_delta, scalar_delta, "avx512 delta B={}", $b);
                    }
                )*
            }};
        }
        check_width!(1 2 3 4 5 6 7 8 9 10 11 12 13 14 15 16 17 18 19 20 21 22 23 24 25 32);
    }

    #[test]
    fn packed_values_ignore_trailing_partial_value() {
        // 3 bits over one byte: two full values, two leftover bits dropped.
        assert_eq!(unpack(&[0b11_010_001], 3), vec![1, 2]);
    }
}
