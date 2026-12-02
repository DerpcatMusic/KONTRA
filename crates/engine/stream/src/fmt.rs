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
            (Encoding::I16, 1) => frames::<2, _>(src, out, mix, |&b| [decode_i16(b); 1]),
            (Encoding::I16, 2) => frames::<4, _>(src, out, mix, |&[a, b, c, d]| {
                [decode_i16([a, b]), decode_i16([c, d])]
            }),
            (Encoding::I24, 1) => frames::<3, _>(src, out, mix, |&b| [decode_i24(b); 1]),
            (Encoding::I24, 2) => {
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
}
