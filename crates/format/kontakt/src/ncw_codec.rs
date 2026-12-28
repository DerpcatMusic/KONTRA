//! Kontakt NCW audio codec plugin for [`kontra_stream::SampleCodecRegistry`].
//!
//! Lives in `kontra-format-kontakt` so `kontra-stream` and all `engine/*`
//! crates stay 100% free of the proprietary `vendor/ncw` dependency while
//! compressed NCW pinned heads and streaming reads work identically.

use std::io;
use std::ops::Range;
use std::sync::{Arc, Once};

use kontra_stream::{
    BLOCK_FRAMES, BlockDecoder, BlockScale, ByteRegion, Encoding, OpenedSample, Packing,
    SampleCodec, SampleFmt, Source,
};

const _: () = assert!(ncw::SAMPLES_PER_BLOCK == BLOCK_FRAMES);

/// Registers Kontakt's NCW sample codec with [`kontra_stream::SampleCodecRegistry`].
/// Idempotent and thread-safe.
pub fn register_codecs() {
    static INIT: Once = Once::new();
    INIT.call_once(|| {
        kontra_stream::register_codec(Arc::new(NcwCodec));
    });
}

struct NcwCodec;

impl SampleCodec for NcwCodec {
    fn id(&self) -> &'static str {
        "ncw"
    }

    fn matches(&self, head: &[u8]) -> bool {
        let mut slice = head;
        ncw::NcwHeader::read(&mut slice).is_ok()
    }

    fn open(&self, region: ByteRegion) -> io::Result<OpenedSample> {
        // Buffered: the offset table is read four bytes at a time. 4 KiB
        // holds the header and the table of a typical sample (4 bytes a
        // block of 512 frames); a 64 KiB buffer read 1.8 GB more on a
        // 28,000-sample load than the heads it pinned.
        let buffered = io::BufReader::with_capacity(4 << 10, region.reader());
        let reader = ncw::NcwReader::read_with_len(buffered, region.len()).map_err(invalid)?;
        let header = reader.header.clone();
        let (rate, frames) = (header.sample_rate, u64::from(header.num_samples));
        let float = reader.sample_format == ncw::SampleFormat::Float;
        let encoding = match (header.bits_per_sample, float) {
            (16, false) => Encoding::I16,
            (24, false) => Encoding::I24,
            _ => Encoding::F32,
        };
        let channels = u8::try_from(header.channels)
            .map_err(|_| io::Error::new(io::ErrorKind::Unsupported, "channels"))?;
        let scale = match (encoding, reader.sample_format) {
            (Encoding::I16, _) => BlockScale::I16,
            (Encoding::I24, _) => BlockScale::I24,
            (Encoding::F32, ncw::SampleFormat::Float) => BlockScale::F32Bits,
            (Encoding::F32, ncw::SampleFormat::Pcm) => {
                BlockScale::Scaled(1.0 / 2f32.powi(i32::from(header.bits_per_sample) - 1))
            }
        };
        let decoder = Arc::new(NcwBlockDecoder {
            header: header.clone(),
            format: reader.sample_format,
        });
        let source = NcwSource {
            region,
            header,
            format: reader.sample_format,
            encoding,
            packing: Packing { decoder, scale },
            offsets: reader.block_offsets.into(),
        };
        Ok(OpenedSample {
            source: Arc::new(source),
            fmt: SampleFmt { encoding, channels },
            rate,
            frames,
        })
    }
}

fn invalid(e: ncw::NcwError) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, e.to_string())
}

struct NcwBlockDecoder {
    header: ncw::NcwHeader,
    format: ncw::SampleFormat,
}

impl BlockDecoder for NcwBlockDecoder {
    fn decode_block(
        &self,
        encoded: &[u8],
        block_index: usize,
        out: &mut [[i32; BLOCK_FRAMES]; 2],
    ) -> Option<usize> {
        ncw::decode_group_fixed(encoded, &self.header, self.format, block_index, out).ok()
    }
}

/// NCW decoded per block group. The block table is read once at open; a read
/// fetches the bytes of every group it touches in one positional read.
struct NcwSource {
    region: ByteRegion,
    header: ncw::NcwHeader,
    format: ncw::SampleFormat,
    encoding: Encoding,
    packing: Packing,
    offsets: Box<[u32]>,
}

impl NcwSource {
    /// Byte range of group `index` relative to the data start.
    fn group(&self, index: usize) -> Option<(u32, u32)> {
        let start = *self.offsets.get(index)?;
        let end = self
            .offsets
            .get(index + 1)
            .copied()
            .unwrap_or(self.header.data_size);
        (start <= end).then_some((start, end))
    }

    fn write(&self, value: i32, dest: &mut [u8]) {
        match self.encoding {
            Encoding::I16 | Encoding::I24 => {
                let width = dest.len();
                dest.copy_from_slice(value.to_le_bytes().get(..width).unwrap_or_default());
            }
            Encoding::F32 => {
                let v = if self.format == ncw::SampleFormat::Float {
                    f32::from_bits(value as u32)
                } else {
                    value as f32 / 2f32.powi(i32::from(self.header.bits_per_sample) - 1)
                };
                dest.copy_from_slice(&v.to_le_bytes());
            }
        }
    }
}

impl Source for NcwSource {
    fn loaded(&self) {
        self.region.loaded();
    }

    fn read(&self, first: u64, out: &mut [u8]) -> io::Result<()> {
        out.fill(0);
        let channels = usize::from(self.header.channels);
        let width = self.encoding.bytes();
        let frame = width * channels;
        let frames = (out.len() / frame.max(1)) as u64;
        let per_block = ncw::SAMPLES_PER_BLOCK as u64;
        let last = (first + frames)
            .div_ceil(per_block)
            .min(self.offsets.len() as u64);
        let blocks = (first / per_block) as usize..last as usize;
        let (Some((from, _)), Some((_, to))) = (
            self.group(blocks.start),
            self.group(blocks.end.saturating_sub(1)),
        ) else {
            return Ok(());
        };
        let mut bytes = vec![0; (to - from) as usize];
        self.region.read_at(
            u64::from(self.header.data_offset) + u64::from(from),
            &mut bytes,
        )?;
        let mut decoded = Vec::new();
        for index in blocks {
            let (start, end) = self.group(index).unwrap_or((from, from));
            let mut group = bytes
                .get((start - from) as usize..(end - from) as usize)
                .unwrap_or_default();
            ncw::decode_group(&mut group, &self.header, self.format, index, &mut decoded)
                .map_err(invalid)?;
            if !group.is_empty() {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "unconsumed block bytes",
                ));
            }
            // The part of this block the caller asked for, interleaved into `out`.
            let block_first = index as u64 * per_block;
            let skip = first.saturating_sub(block_first) as usize;
            let start = block_first.max(first) - first;
            for (c, samples) in decoded.iter().enumerate() {
                let at = start as usize * frame + c * width;
                let dest = out.get_mut(at..).unwrap_or_default().chunks_mut(frame);
                for (&value, d) in samples.get(skip..).unwrap_or_default().iter().zip(dest) {
                    if let Some(d) = d.get_mut(..width) {
                        self.write(value, d);
                    }
                }
            }
        }
        Ok(())
    }

    fn packing(&self) -> Option<&Packing> {
        (self.header.channels <= 2).then_some(&self.packing)
    }

    fn block_bytes(&self, blocks: Range<usize>) -> Option<u64> {
        let (from, _) = self.group(blocks.start)?;
        let (_, to) = self.group(blocks.end.checked_sub(1)?)?;
        to.checked_sub(from).map(u64::from)
    }

    fn read_blocks(&self, blocks: Range<usize>) -> io::Result<(Vec<u8>, Vec<u32>)> {
        let last = blocks.end.saturating_sub(1);
        let (Some((from, _)), Some((_, to))) = (self.group(blocks.start), self.group(last)) else {
            return Err(io::ErrorKind::UnexpectedEof.into());
        };
        let mut bytes = vec![0; (to - from) as usize];
        self.region.read_at(
            u64::from(self.header.data_offset) + u64::from(from),
            &mut bytes,
        )?;
        let starts = blocks
            .map(|i| self.group(i).map_or(0, |(start, _)| start - from))
            .chain([to - from])
            .collect();
        Ok((bytes, starts))
    }
}
