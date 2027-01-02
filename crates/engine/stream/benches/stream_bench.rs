#![allow(
    clippy::expect_used,
    clippy::unwrap_used,
    clippy::indexing_slicing,
    clippy::panic
)]

use std::hint::black_box;
use std::io;
use std::ops::Range;
use std::sync::Arc;
use std::time::Instant;

use kontra_stream::{
    BLOCK_FRAMES, BlobKey, BlockDecoder, BlockScale, Decoded, Encoding, LoadRequest, MemSource,
    PAGE_FRAMES, Packing, SampleFmt, Source, Store, StoreConfig,
};

struct RawBlockDecoder;

impl BlockDecoder for RawBlockDecoder {
    fn decode_block(
        &self,
        encoded: &[u8],
        _block_index: usize,
        out: &mut [[i32; BLOCK_FRAMES]; 2],
    ) -> Option<usize> {
        let frames = (encoded.len() / 8).min(BLOCK_FRAMES);
        for i in 0..frames {
            let b = i * 8;
            out[0][i] =
                i32::from_le_bytes([encoded[b], encoded[b + 1], encoded[b + 2], encoded[b + 3]]);
            out[1][i] = i32::from_le_bytes([
                encoded[b + 4],
                encoded[b + 5],
                encoded[b + 6],
                encoded[b + 7],
            ]);
        }
        Some(frames)
    }
}

struct PackedBlockSource {
    blocks: Vec<Vec<u8>>,
    packing: Packing,
}

impl PackedBlockSource {
    fn new(num_blocks: usize, scale: BlockScale) -> Self {
        let mut blocks = Vec::with_capacity(num_blocks);
        for bi in 0..num_blocks {
            let mut b = Vec::with_capacity(BLOCK_FRAMES * 8);
            for i in 0..BLOCK_FRAMES {
                let s = ((bi * BLOCK_FRAMES + i) as i32).wrapping_mul(1103515245) >> 9;
                let l = match scale {
                    BlockScale::I16 => (s as i16) as i32,
                    BlockScale::F32Bits => (((s as f32) / 8_388_608.0).to_bits()) as i32,
                    _ => s,
                };
                let r = l.wrapping_neg();
                b.extend_from_slice(&l.to_le_bytes());
                b.extend_from_slice(&r.to_le_bytes());
            }
            blocks.push(b);
        }
        Self {
            blocks,
            packing: Packing {
                decoder: Arc::new(RawBlockDecoder),
                scale,
            },
        }
    }
}

impl Source for PackedBlockSource {
    fn read(&self, _first: u64, out: &mut [u8]) -> io::Result<()> {
        out.fill(0);
        Ok(())
    }
    fn packing(&self) -> Option<&Packing> {
        Some(&self.packing)
    }
    fn read_blocks(&self, blocks: Range<usize>) -> io::Result<(Vec<u8>, Vec<u32>)> {
        let mut bytes = Vec::new();
        let mut starts = Vec::with_capacity(blocks.len() + 1);
        for bi in blocks {
            starts.push(bytes.len() as u32);
            if let Some(b) = self.blocks.get(bi) {
                bytes.extend_from_slice(b);
            }
        }
        starts.push(bytes.len() as u32);
        Ok((bytes, starts))
    }
}

fn stats_ns(mut times: Vec<u64>) -> (u64, u64, u64, f64) {
    times.sort_unstable();
    let n = times.len();
    let p50 = times[n / 2];
    let p99 = times[(n * 99) / 100];
    let p999 = times[(n * 999) / 1000];
    let mean = times.iter().sum::<u64>() as f64 / n as f64;
    (p50, p99, p999, mean)
}

fn make_pcm_bytes(fmt: SampleFmt, frames: usize) -> Vec<u8> {
    let mut bytes = Vec::with_capacity(frames * fmt.bytes_per_frame());
    for i in 0..frames {
        let v = (i as f32 * 0.031).sin() * 0.7;
        for ch in 0..fmt.channels {
            let x = if ch == 0 { v } else { -v * 0.8 };
            match fmt.encoding {
                Encoding::I16 => bytes.extend_from_slice(&((x * 32767.0) as i16).to_le_bytes()),
                Encoding::I24 => {
                    let q = (x * 8_388_607.0) as i32;
                    let b = q.to_le_bytes();
                    bytes.extend_from_slice(&b[..3]);
                }
                Encoding::F32 => bytes.extend_from_slice(&x.to_le_bytes()),
            }
        }
    }
    bytes
}

fn bench_mix_pcm(store: &mut Store, label: &str, fmt: SampleFmt) {
    let frames = 65_536u64;
    let bytes = make_pcm_bytes(fmt, frames as usize);
    let src: Arc<dyn Source> = Arc::new(MemSource::new(fmt, bytes));
    let key = BlobKey {
        file: Arc::from(label),
        offset: 0,
        fmt,
    };
    let full = 0..frames;
    let sample = store
        .load(&key, src, frames, std::slice::from_ref(&full))
        .unwrap();
    let mut dec = Decoded::new();
    let mut out = [[0.0f32; 2]; 256];

    for _ in 0..200 {
        sample.mix_scaled_cached(0, &mut out, 0.75, 0.5, &mut dec);
    }

    let iters = 20_000usize;
    let mut times = Vec::with_capacity(iters);
    let t0 = Instant::now();
    for k in 0..iters {
        let pos = ((k * 256) as u64) % (frames - 256);
        out[0] = [0.0, 0.0];
        let s = Instant::now();
        let r = sample.mix_scaled_cached(pos, black_box(&mut out), 0.75, 0.5, &mut dec);
        black_box(r);
        black_box(out[0]);
        times.push(s.elapsed().as_nanos() as u64);
    }
    let elapsed_s = t0.elapsed().as_secs_f64();
    let gframes_s = (iters as f64 * 256.0) / elapsed_s / 1e6;
    let (p50, p99, p999, mean) = stats_ns(times);
    println!(
        "{label:<28} hot : {gframes_s:7.1} Mfr/s | mean={mean:6.1} ns  p50={p50:5}  p99={p99:5}  p999={p999:6}"
    );
}

fn bench_mix_blocks(store: &mut Store, label: &str, scale: BlockScale, cross_boundary: bool) {
    let fmt = SampleFmt {
        encoding: Encoding::I24,
        channels: 2,
    };
    let blocks = 128usize;
    let frames = (blocks * BLOCK_FRAMES) as u64;
    let src: Arc<dyn Source> = Arc::new(PackedBlockSource::new(blocks, scale));
    let key = BlobKey {
        file: Arc::from(label),
        offset: 0,
        fmt,
    };
    let full = 0..frames;
    let sample = store
        .load(&key, src, frames, std::slice::from_ref(&full))
        .unwrap();
    let client = store.client();
    let mut dec = Decoded::new();
    let mut out = [[0.0f32; 2]; 256];
    let mut scratch = [[0.0f32; 2]; 256];

    let iters = 15_000usize;
    let mut times = Vec::with_capacity(iters);
    let mut direct_hits = 0usize;
    let t0 = Instant::now();
    for k in 0..iters {
        let base = ((k % (blocks - 2)) * BLOCK_FRAMES) as u64;
        let pos = if cross_boundary {
            base + 384
        } else {
            base + 128
        };
        let s = Instant::now();
        if let Some(r) = sample.mix_scaled_cached(pos, black_box(&mut out), 0.75, 0.5, &mut dec) {
            direct_hits += 1;
            black_box(r);
        } else {
            let r = sample.read_cached(&client, pos, &mut scratch, None, Some(&mut dec));
            for (o, &[l, r]) in out.iter_mut().zip(&scratch) {
                o[0] += l * 0.75;
                o[1] += r * 0.5;
            }
            black_box(r);
        }
        black_box(out[0]);
        times.push(s.elapsed().as_nanos() as u64);
    }
    let elapsed_s = t0.elapsed().as_secs_f64();
    let mfr_s = (iters as f64 * 256.0) / elapsed_s / 1e6;
    let (p50, p99, p999, mean) = stats_ns(times);
    println!(
        "{label:<28} hot : {mfr_s:7.1} Mfr/s | mean={mean:6.1} ns  p50={p50:5}  p99={p99:5}  p999={p999:6}  direct={direct_hits}/{iters}"
    );
}

fn bench_load_many() {
    let fmt = SampleFmt {
        encoding: Encoding::I24,
        channels: 2,
    };
    let frames = 16 * PAGE_FRAMES;
    let bytes = make_pcm_bytes(fmt, frames as usize);
    let src: Arc<dyn Source> = Arc::new(MemSource::new(fmt, bytes));

    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    let n_samples = 400usize;
    let requests: Vec<LoadRequest> = (0..n_samples)
        .map(|i| LoadRequest {
            key: BlobKey {
                file: Arc::from(format!("bank/sample_{i:04}.wav")),
                offset: 0,
                fmt,
            },
            source: Arc::clone(&src),
            frames,
            pin: std::iter::once(0..frames).collect(),
        })
        .collect();

    let t0 = Instant::now();
    let loaded = store.load_many(requests);
    let ms = t0.elapsed().as_secs_f64() * 1000.0;
    let ok = loaded.iter().filter(|r| r.is_ok()).count();
    println!(
        "{:<28}     : {ms:7.2} ms for {ok} samples x 16 pages (6,400 pages)",
        "store_load_many_cold"
    );

    // Warm reload (cache hit in pinned map)
    let requests2: Vec<LoadRequest> = (0..n_samples)
        .map(|i| LoadRequest {
            key: BlobKey {
                file: Arc::from(format!("bank/sample_{i:04}.wav")),
                offset: 0,
                fmt,
            },
            source: Arc::clone(&src),
            frames,
            pin: std::iter::once(0..frames).collect(),
        })
        .collect();
    let t1 = Instant::now();
    let loaded2 = store.load_many(requests2);
    let ms2 = t1.elapsed().as_secs_f64() * 1000.0;
    black_box(loaded2.len());
    black_box(loaded.len());
    println!(
        "{:<28}     : {ms2:7.2} ms for {n_samples} samples x 16 pages (pinned hit)",
        "store_load_many_warm"
    );
}

fn main() {
    println!("=== Stream Mix, Block Decode & Preload Release Benchmark ===");
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    bench_mix_pcm(
        &mut store,
        "mix_pcm_i16_stereo",
        SampleFmt {
            encoding: Encoding::I16,
            channels: 2,
        },
    );
    bench_mix_pcm(
        &mut store,
        "mix_pcm_i24_stereo",
        SampleFmt {
            encoding: Encoding::I24,
            channels: 2,
        },
    );
    bench_mix_pcm(
        &mut store,
        "mix_pcm_f32_stereo",
        SampleFmt {
            encoding: Encoding::F32,
            channels: 2,
        },
    );
    bench_mix_pcm(
        &mut store,
        "mix_pcm_i24_mono",
        SampleFmt {
            encoding: Encoding::I24,
            channels: 1,
        },
    );
    bench_mix_blocks(&mut store, "mix_blocks_i24_intra", BlockScale::I24, false);
    bench_mix_blocks(&mut store, "mix_blocks_i24_cross", BlockScale::I24, true);
    bench_mix_blocks(&mut store, "mix_blocks_i16_intra", BlockScale::I16, false);
    bench_mix_blocks(
        &mut store,
        "mix_blocks_f32_intra",
        BlockScale::F32Bits,
        false,
    );
    bench_load_many();
}
