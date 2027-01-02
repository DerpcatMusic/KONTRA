use std::io::{Read, Seek, SeekFrom};

use crate::bits::unpack_block;
use crate::block::{BlockHeader, ChannelEncoding, SAMPLES_PER_BLOCK, SampleFormat};
use crate::block::{decode_mid_side, read_block};
use crate::header::NcwHeader;
use crate::read_bytes::ReadBytesExt;

type Error = crate::NcwError;

/// Reader for an NCW file.
///
/// Samples are returned as `i32`. For PCM files (see [`NcwReader::sample_format`])
/// they are sign-extended integer samples at the header's bit depth. For float
/// files they are the raw IEEE-754 bit patterns; convert with
/// `f32::from_bits(sample as u32)`.
#[derive(Debug)]
pub struct NcwReader<R> {
    reader: R,
    pub header: NcwHeader,
    /// Byte offset of each block, relative to `header.data_offset`.
    pub block_offsets: Vec<u32>,
    /// Sample format declared by the first block of the file, checked against
    /// the header's sample-format word where the format defines one.
    pub sample_format: SampleFormat,
    /// Reader position after the last decoded block, if nothing moved it since.
    position: Option<u64>,
    /// Per-channel samples of the last decoded block, reused across blocks.
    channels: Vec<Vec<i32>>,
}

impl<R: Read + Seek> NcwReader<R> {
    /// Bytes of this decoder's owned heap workspaces, excluding the underlying
    /// byte reader. Capacities include reusable channel buffers and the seek
    /// table, so callers can bound persistent decoder caches after a read.
    pub fn workspace_bytes(&self) -> usize {
        self.block_offsets.capacity() * std::mem::size_of::<u32>()
            + self.channels.capacity() * std::mem::size_of::<Vec<i32>>()
            + self
                .channels
                .iter()
                .map(|channel| channel.capacity() * std::mem::size_of::<i32>())
                .sum::<usize>()
    }

    /// Parse the file header and block offset table.
    pub fn read(mut reader: R) -> Result<Self, Error> {
        let file_len = reader.seek(SeekFrom::End(0))?;
        reader.rewind()?;
        Self::read_with_len(reader, file_len)
    }

    /// Parse a bounded stream positioned at its start, with known byte length.
    pub fn read_with_len(mut reader: R, file_len: u64) -> Result<Self, Error> {
        let header = NcwHeader::read(&mut reader)?;
        header.validate()?;

        if u64::from(header.data_offset) + u64::from(header.data_size) > file_len {
            return Err(std::io::Error::from(std::io::ErrorKind::UnexpectedEof).into());
        }

        // The table holds one entry per block plus a trailing end-of-data
        // sentinel, which is not a block. Extra aligned padding/metadata
        // between the sentinel and `data_offset` is permitted.
        let num_blocks = header.num_samples.div_ceil(SAMPLES_PER_BLOCK as u32) as usize;

        // Relative skips retain buffered bytes across the header, table and first block.
        reader
            .seek_relative(i64::from(header.blocks_offset) - crate::header::HEADER_SIZE as i64)?;
        // Cap the initial allocation: `num_blocks` comes from an untrusted header, and a
        // short file will fail the reads long before the vector grows large.
        // Read in 4 KiB chunks (1024 entries at a time) instead of one `read_exact` per u32.
        let mut block_offsets = Vec::with_capacity(num_blocks.min(1024));
        let mut chunk_buf = [0u8; 4096];
        let mut remaining = num_blocks;
        while remaining > 0 {
            let take = remaining.min(1024);
            let bytes = &mut chunk_buf[..take * 4];
            reader.read_exact(bytes)?;
            block_offsets.reserve(take);
            for &raw in bytes.as_chunks::<4>().0 {
                block_offsets.push(u32::from_le_bytes(raw));
            }
            remaining -= take;
        }

        let sentinel = reader.read_u32_le()?;
        if sentinel != header.data_size {
            return Err(Error::InvalidHeader(
                "terminal offset differs from data size",
            ));
        }
        validate_offsets(&header, &block_offsets)?;

        let sample_format = match block_offsets.first() {
            Some(&offset) => {
                let table_end = i64::from(header.blocks_offset) + 4 * (num_blocks as i64 + 1);
                reader
                    .seek_relative(i64::from(header.data_offset) + i64::from(offset) - table_end)?;
                BlockHeader::read(&mut reader)?.sample_format()
            }
            None => SampleFormat::Pcm,
        };

        // Header word and block flags are separate roles; where the header
        // defines the output type, a block that disagrees has no proved
        // meaning, so refuse it instead of picking one.
        if let Some(float) = header.declared_float()
            && float != (sample_format == SampleFormat::Float)
        {
            return Err(Error::InvalidHeader(
                "header sample-format word contradicts the block flags",
            ));
        }

        Ok(Self {
            reader,
            header,
            block_offsets,
            sample_format,
            position: None,
            channels: Vec::new(),
        })
    }

    /// Borrow the underlying reader.
    pub fn get_ref(&self) -> &R {
        &self.reader
    }

    /// Mutably borrow the underlying reader. Moving its position is harmless:
    /// the next block read seeks explicitly.
    pub fn get_mut(&mut self) -> &mut R {
        self.position = None;
        &mut self.reader
    }

    /// Consume the decoder and return the underlying reader.
    pub fn into_inner(self) -> R {
        self.reader
    }

    /// Decode every block into interleaved 32-bit samples.
    ///
    /// The result has exactly `num_samples * channels` entries. Mid/side
    /// encoded blocks (see [`BlockHeader::channel_encoding`]) are converted to
    /// left/right, so the output is always plain channel order.
    pub fn decode_samples(&mut self) -> Result<Vec<i32>, Error> {
        // These fields are public, so validate again in case the caller edited them.
        self.header.validate()?;
        validate_offsets(&self.header, &self.block_offsets)?;
        let file_len = self.reader.seek(SeekFrom::End(0))?;
        if u64::from(self.header.data_offset) + u64::from(self.header.data_size) > file_len {
            return Err(std::io::Error::from(std::io::ErrorKind::UnexpectedEof).into());
        }
        let mut interleaved = Vec::new();
        for index in 0..self.block_offsets.len() {
            self.decode_block_into(index, &mut interleaved)?;
        }
        Ok(interleaved)
    }

    /// Number of frames in each block except possibly the last.
    pub const FRAMES_PER_BLOCK: usize = SAMPLES_PER_BLOCK;

    /// Decode one block and append its interleaved frames to `out`, returning
    /// the frame count. Blocks are independently addressable, so a streamer can
    /// seek to any frame by decoding `frame / FRAMES_PER_BLOCK`.
    pub fn decode_block_into(&mut self, index: usize, out: &mut Vec<i32>) -> Result<usize, Error> {
        let channels = self.decode_block(index)?;
        let frames = channels.first().map_or(0, Vec::len);
        let additional = frames
            .checked_mul(channels.len())
            .ok_or(Error::InvalidHeader("decoded sample count overflow"))?;
        out.try_reserve(additional)
            .map_err(|_| Error::InvalidHeader("decoded samples exceed available memory"))?;
        for i in 0..frames {
            for channel in channels {
                out.push(channel[i]);
            }
        }
        Ok(frames)
    }

    /// Decode one block into per-channel sample buffers, each holding the
    /// block's frames. The buffers are reused, so decoding allocates nothing
    /// once warm.
    pub fn decode_block(&mut self, index: usize) -> Result<&[Vec<i32>], Error> {
        let offset = *self
            .block_offsets
            .get(index)
            .ok_or(Error::InvalidHeader("block index out of range"))?;
        let end = self
            .block_offsets
            .get(index + 1)
            .copied()
            .unwrap_or(self.header.data_size);
        if end < offset || end > self.header.data_size {
            return Err(Error::InvalidHeader(
                "invalid block offsets or channel framing",
            ));
        }
        // Consecutive blocks need no seek, which would discard a read buffer.
        let start = u64::from(self.header.data_offset) + u64::from(offset);
        if self.position.take() != Some(start) {
            self.reader.seek(SeekFrom::Start(start))?;
        }
        // A malformed payload must never consume bytes from the next group.
        let mut group = self.reader.by_ref().take(u64::from(end - offset));
        decode_group(
            &mut group,
            &self.header,
            self.sample_format,
            index,
            &mut self.channels,
        )?;
        if group.limit() != 0 {
            return Err(Error::InvalidHeader("unconsumed block bytes"));
        }
        self.position = Some(u64::from(self.header.data_offset) + u64::from(end));
        Ok(&self.channels)
    }
}

/// Decodes block group `index` (one block per channel) from `group`, which
/// holds exactly that group's bytes, into per-channel buffers of its frames.
/// Stateless: a streamer that keeps the block table can decode any group from
/// bytes it read itself.
pub fn decode_group<R: Read>(
    group: &mut R,
    header: &NcwHeader,
    format: SampleFormat,
    index: usize,
    channels: &mut Vec<Vec<i32>>,
) -> Result<(), Error> {
    let num_channels = header.channels as usize;
    channels.resize_with(num_channels, Vec::new);
    let mut pair_is_mid_side = false;
    for channel_index in 0..num_channels {
        let block_header = BlockHeader::read(group).map_err(|error| match error {
            Error::InvalidBlockSignature => Error::InvalidBlockSignatureAt {
                block: index,
                channel: channel_index,
            },
            other => other,
        })?;
        if block_header.sample_format() != format {
            return Err(Error::InvalidHeader("sample format changes between blocks"));
        }
        if channel_index % 2 == 0 {
            let mid_side = block_header.channel_encoding() == ChannelEncoding::MidSide;
            if mid_side && (num_channels < 2 || num_channels & 1 != 0) {
                return Err(Error::InvalidHeader(
                    "mid/side encoding requires an even channel count",
                ));
            }
            pair_is_mid_side = mid_side;
        }
        let channel = &mut channels[channel_index];
        channel.clear();
        read_block(group, header, &block_header, channel)?;
        if channel_index % 2 == 1 && pair_is_mid_side {
            let (left_half, right_half) =
                channels[channel_index - 1..=channel_index].split_at_mut(1);
            decode_mid_side(&mut left_half[0], &mut right_half[0], format);
        }
    }
    let frames = (header.num_samples as usize)
        .saturating_sub(index.saturating_mul(SAMPLES_PER_BLOCK))
        .min(SAMPLES_PER_BLOCK);
    for channel in channels.iter_mut() {
        channel.truncate(frames);
    }
    Ok(())
}

/// [`decode_group`] into fixed buffers, for a real-time reader: `group` holds
/// exactly the group's bytes, `out` gets each channel's frames and the frame
/// count comes back. Allocates nothing. One or two channels only.
pub fn decode_group_fixed(
    group: &[u8],
    header: &NcwHeader,
    format: SampleFormat,
    index: usize,
    out: &mut [[i32; SAMPLES_PER_BLOCK]; 2],
) -> Result<usize, Error> {
    let channels = header.channels as usize;
    if !(1..=2).contains(&channels) {
        return Err(Error::InvalidHeader(
            "fixed decode takes one or two channels",
        ));
    }
    let mut rest = group;
    let mut mid_side = false;
    for (channel, values) in out.iter_mut().take(channels).enumerate() {
        let (block, after_header) = BlockHeader::from_slice(rest)?;
        rest = after_header;
        if block.sample_format() != format {
            return Err(Error::InvalidHeader("sample format changes between blocks"));
        }
        if channel == 0 {
            mid_side = block.channel_encoding() == ChannelEncoding::MidSide;
            if mid_side && channels != 2 {
                return Err(Error::InvalidHeader(
                    "mid/side encoding requires an even channel count",
                ));
            }
        }
        let bits = block.bits.unsigned_abs() as usize;
        if bits > 32 {
            return Err(Error::UnsupportedBitDepth(block.bits));
        }
        if bits == 0 {
            if !matches!(header.bits_per_sample, 8 | 16 | 24 | 32) {
                return Err(Error::InvalidHeader("unsupported bits per sample"));
            }
            let bytes_per_sample = header.bits_per_sample as usize / 8;
            let len = bytes_per_sample * SAMPLES_PER_BLOCK;
            let body = rest.get(..len).ok_or(Error::InvalidHeader("short block"))?;
            rest = &rest[len..];
            for (dest, chunk) in values.iter_mut().zip(body.chunks_exact(bytes_per_sample)) {
                let mut raw = [0u8; 4];
                raw[..bytes_per_sample].copy_from_slice(chunk);
                *dest = crate::bits::sign_extend(u32::from_le_bytes(raw), bytes_per_sample * 8);
            }
        } else {
            let len = bits * SAMPLES_PER_BLOCK / 8;
            let body = rest.get(..len).ok_or(Error::InvalidHeader("short block"))?;
            rest = &rest[len..];
            unpack_block(
                body,
                bits,
                (block.bits > 0).then_some(block.base_value),
                values,
            );
        }
    }
    if !rest.is_empty() {
        return Err(Error::InvalidHeader("unconsumed block bytes"));
    }
    if mid_side && channels == 2 {
        let [mid, side] = out;
        decode_mid_side(mid, side, format);
    }
    Ok((header.num_samples as usize)
        .saturating_sub(index.saturating_mul(SAMPLES_PER_BLOCK))
        .min(SAMPLES_PER_BLOCK))
}

// Check framing before allocating any decoded sample buffers. Width one is the
// smallest representation accepted by the legacy reader: 16 header + 64 payload bytes.
fn validate_offsets(header: &NcwHeader, offsets: &[u32]) -> Result<(), Error> {
    if offsets.len() != header.num_samples.div_ceil(SAMPLES_PER_BLOCK as u32) as usize {
        return Err(Error::InvalidHeader(
            "block count does not match frame count",
        ));
    }
    if offsets.is_empty() {
        if header.data_size != 0 {
            return Err(Error::InvalidHeader("empty audio has nonempty block data"));
        }
        return Ok(());
    }
    if offsets[0] != 0 {
        return Err(Error::InvalidHeader("first block offset is not zero"));
    }
    let minimum = u32::from(header.channels) * 80;
    for (index, &start) in offsets.iter().enumerate() {
        let end = offsets.get(index + 1).copied().unwrap_or(header.data_size);
        if end > header.data_size || end.checked_sub(start).is_none_or(|size| size < minimum) {
            return Err(Error::InvalidHeader(
                "invalid block offsets or channel framing",
            ));
        }
    }
    Ok(())
}

#[cfg(test)]
mod workspace_tests {
    use super::*;
    #[test]
    fn workspace_accounting_keeps_reused_channel_capacity_after_a_partial_block() {
        let samples: Vec<i32> = (0..513).flat_map(|i| [i * 2, -i * 2]).collect();
        let data = crate::encode_pcm(
            &samples,
            crate::PcmSpec {
                channels: 2,
                bits_per_sample: 16,
                sample_rate: 48000,
            },
            crate::StereoMode::Direct,
        )
        .unwrap();
        let mut reader = NcwReader::read(std::io::Cursor::new(data)).unwrap();
        let index_bytes = reader.workspace_bytes();
        assert!(index_bytes >= reader.block_offsets.len() * 4);
        assert_eq!(reader.decode_block(0).unwrap()[0].len(), 512);
        let full = reader.workspace_bytes();
        assert!(full >= index_bytes + 2 * 512 * 4);
        assert_eq!(reader.decode_block(1).unwrap()[0].len(), 1);
        assert_eq!(reader.workspace_bytes(), full);
    }
}

#[cfg(test)]
mod fixed_tests {
    use super::*;

    #[test]
    fn fixed_decode_matches_the_allocating_decoder() {
        for (channels, mode) in [
            (1u16, crate::StereoMode::Direct),
            (2, crate::StereoMode::Auto),
        ] {
            let samples: Vec<i32> = (0..1300).map(|i| (i * 7919) % 60_000 - 30_000).collect();
            let data = crate::encode_pcm(
                &samples,
                crate::PcmSpec {
                    channels,
                    bits_per_sample: 24,
                    sample_rate: 48_000,
                },
                mode,
            )
            .unwrap();
            let mut reader = NcwReader::read(std::io::Cursor::new(&data)).unwrap();
            let header = reader.header.clone();
            let format = reader.sample_format;
            let offsets = reader.block_offsets.clone();
            for index in 0..offsets.len() {
                let expect: Vec<Vec<i32>> = reader.decode_block(index).unwrap().to_vec();
                let start = (header.data_offset + offsets[index]) as usize;
                let end = header.data_offset as usize
                    + offsets.get(index + 1).copied().unwrap_or(header.data_size) as usize;
                let mut out = [[0; SAMPLES_PER_BLOCK]; 2];
                let mut stale = data[start..end].to_vec();
                stale.push(0);
                assert!(decode_group_fixed(&stale, &header, format, index, &mut out).is_err());
                assert!(
                    decode_group_fixed(&data[start..end - 1], &header, format, index, &mut out)
                        .is_err()
                );
                let frames =
                    decode_group_fixed(&data[start..end], &header, format, index, &mut out)
                        .unwrap();
                for (c, e) in expect.iter().enumerate() {
                    assert_eq!(&out[c][..frames], e.as_slice());
                }
            }
        }
    }
}
