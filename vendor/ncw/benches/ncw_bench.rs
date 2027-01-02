#![allow(
    clippy::expect_used,
    clippy::unwrap_used,
    clippy::indexing_slicing,
    clippy::panic
)]

use std::hint::black_box;
use std::io::Cursor;
use std::time::Instant;

use ncw::{NcwReader, PcmSpec, SAMPLES_PER_BLOCK, StereoMode, decode_group, decode_group_fixed};

fn stats_ns(mut times: Vec<u64>) -> (u64, u64, u64, u64, f64) {
    times.sort_unstable();
    let n = times.len();
    let p50 = times[n / 2];
    let p99 = times[(n * 99) / 100];
    let p999 = times[(n * 999) / 1000];
    let max = *times.last().unwrap_or(&0);
    let mean = times.iter().sum::<u64>() as f64 / n as f64;
    (p50, p99, p999, max, mean)
}

fn synth_samples(frames: usize, channels: usize, bits: u16) -> Vec<i32> {
    let scale = if bits == 16 { 24_000.0 } else { 6_000_000.0 };
    let mut out = Vec::with_capacity(frames * channels);
    for i in 0..frames {
        let t = i as f64 / 48_000.0;
        let l = ((t * 440.0 * std::f64::consts::TAU).sin() * 0.65
            + (t * 881.3 * std::f64::consts::TAU).sin() * 0.25
            + ((i.wrapping_mul(1_664_525) & 0xFF) as f64 / 255.0 - 0.5) * 0.04)
            * scale;
        out.push(l as i32);
        if channels == 2 {
            let r = ((t * 440.0 * std::f64::consts::TAU).sin() * 0.62
                + (t * 659.25 * std::f64::consts::TAU).sin() * 0.28
                + ((i.wrapping_mul(2_269_547) & 0xFF) as f64 / 255.0 - 0.5) * 0.04)
                * scale;
            out.push(r as i32);
        }
    }
    out
}

fn bench_fixed(label: &str, bits: u16, channels: u16, mode: StereoMode, total_blocks: usize) {
    let samples = synth_samples(total_blocks * SAMPLES_PER_BLOCK, channels as usize, bits);
    let encoded = ncw::encode_pcm(
        &samples,
        PcmSpec {
            channels,
            bits_per_sample: bits,
            sample_rate: 48_000,
        },
        mode,
    )
    .unwrap();
    let reader = NcwReader::read(Cursor::new(&encoded)).unwrap();
    let header = reader.header.clone();
    let format = reader.sample_format;
    let offsets = reader.block_offsets.clone();
    let slices: Vec<&[u8]> = (0..offsets.len())
        .map(|i| {
            let s = (header.data_offset + offsets[i]) as usize;
            let e = header.data_offset as usize
                + offsets.get(i + 1).copied().unwrap_or(header.data_size) as usize;
            &encoded[s..e]
        })
        .collect();

    let mut out = [[0i32; SAMPLES_PER_BLOCK]; 2];
    for (i, slice) in slices.iter().enumerate().take(64) {
        black_box(decode_group_fixed(slice, &header, format, i, &mut out).unwrap());
    }

    // Hot-cache: 20,000 block decodes
    let iters = 20_000usize;
    let mut times = Vec::with_capacity(iters);
    let t0 = Instant::now();
    for k in 0..iters {
        let idx = k % slices.len();
        let s = Instant::now();
        let n = decode_group_fixed(black_box(slices[idx]), &header, format, idx, &mut out).unwrap();
        black_box(n);
        black_box(out[0][0]);
        times.push(s.elapsed().as_nanos() as u64);
    }
    let elapsed_s = t0.elapsed().as_secs_f64();
    let pcm_bytes = iters as f64 * SAMPLES_PER_BLOCK as f64 * channels as f64 * (bits as f64 / 8.0);
    let mb_s = pcm_bytes / (1024.0 * 1024.0) / elapsed_s;
    let (p50, p99, p999, max, mean) = stats_ns(times);
    println!(
        "{label:<28} hot : {mb_s:8.1} MB/s | mean={mean:6.1} ns  p50={p50:5}  p99={p99:5}  p999={p999:6}  max={max}"
    );
}

fn bench_cold_fixed() {
    // >136 MB encoded + eviction working set to defeat 96 MB 3D V-Cache.
    let single_blocks = 256usize;
    let samples = synth_samples(single_blocks * SAMPLES_PER_BLOCK, 2, 24);
    let base = ncw::encode_pcm(
        &samples,
        PcmSpec {
            channels: 2,
            bits_per_sample: 24,
            sample_rate: 48_000,
        },
        StereoMode::Auto,
    )
    .unwrap();
    let reader = NcwReader::read(Cursor::new(&base)).unwrap();
    let header = reader.header.clone();
    let format = reader.sample_format;
    let offsets = reader.block_offsets.clone();
    let copies = (140 * 1024 * 1024 / base.len()).max(2);
    let pool: Vec<Vec<u8>> = (0..copies).map(|_| base.clone()).collect();

    let mut out = [[0i32; SAMPLES_PER_BLOCK]; 2];
    let total = copies * offsets.len();
    let mut times = Vec::with_capacity(total.min(16_384));
    let t0 = Instant::now();
    let mut count = 0usize;
    for (ci, buf) in pool.iter().enumerate() {
        for i in 0..offsets.len() {
            let idx = (i + ci * 13) % offsets.len();
            let s = (header.data_offset + offsets[idx]) as usize;
            let e = header.data_offset as usize
                + offsets.get(idx + 1).copied().unwrap_or(header.data_size) as usize;
            let st = Instant::now();
            let n =
                decode_group_fixed(black_box(&buf[s..e]), &header, format, idx, &mut out).unwrap();
            black_box(n);
            black_box(out[0][0]);
            if times.len() < 16_384 {
                times.push(st.elapsed().as_nanos() as u64);
            }
            count += 1;
        }
    }
    let elapsed_s = t0.elapsed().as_secs_f64();
    let pcm_bytes = count as f64 * SAMPLES_PER_BLOCK as f64 * 2.0 * 3.0;
    let mb_s = pcm_bytes / (1024.0 * 1024.0) / elapsed_s;
    let (p50, p99, p999, max, mean) = stats_ns(times);
    println!(
        "{:<28} cold: {mb_s:8.1} MB/s | mean={mean:6.1} ns  p50={p50:5}  p99={p99:5}  p999={p999:6}  max={max} (pool={} MiB)",
        "fixed_24b_stereo_ms",
        (copies * base.len()) >> 20
    );
}

fn bench_streaming_and_header() {
    let total_blocks = 4096usize;
    let samples = synth_samples(total_blocks * SAMPLES_PER_BLOCK, 2, 24);
    let encoded = ncw::encode_pcm(
        &samples,
        PcmSpec {
            channels: 2,
            bits_per_sample: 24,
            sample_rate: 48_000,
        },
        StereoMode::Auto,
    )
    .unwrap();

    // Header + 4096-block offset table parse
    let mut parse_times = Vec::with_capacity(500);
    for _ in 0..500 {
        let s = Instant::now();
        let r = NcwReader::read_with_len(Cursor::new(black_box(&encoded)), encoded.len() as u64)
            .unwrap();
        black_box(r.block_offsets.len());
        parse_times.push(s.elapsed().as_nanos() as u64);
    }
    let (p50, p99, _, _, mean) = stats_ns(parse_times);
    println!(
        "{:<28}     : mean={mean:8.1} ns  p50={p50:6}  p99={p99:6}",
        "reader_open_4096_blocks"
    );

    // decode_group (streaming Reader path)
    let reader = NcwReader::read(Cursor::new(&encoded)).unwrap();
    let header = reader.header.clone();
    let format = reader.sample_format;
    let offsets = reader.block_offsets.clone();
    let mut channels = Vec::new();
    let iters = 10_000usize;
    let t0 = Instant::now();
    for k in 0..iters {
        let idx = k % offsets.len();
        let s = (header.data_offset + offsets[idx]) as usize;
        let e = header.data_offset as usize
            + offsets.get(idx + 1).copied().unwrap_or(header.data_size) as usize;
        let mut slice = &encoded[s..e];
        decode_group(&mut slice, &header, format, idx, &mut channels).unwrap();
        black_box(channels[0][0]);
    }
    let elapsed_s = t0.elapsed().as_secs_f64();
    let pcm_bytes = iters as f64 * SAMPLES_PER_BLOCK as f64 * 2.0 * 3.0;
    let mb_s = pcm_bytes / (1024.0 * 1024.0) / elapsed_s;
    println!(
        "{:<28} hot : {mb_s:8.1} MB/s | mean={:6.1} ns",
        "decode_group_24b_stereo",
        elapsed_s * 1e9 / iters as f64
    );
}

fn main() {
    println!("=== NCW Decode Release Benchmark ===");
    bench_fixed("fixed_24b_stereo_ms", 24, 2, StereoMode::Auto, 256);
    bench_fixed("fixed_24b_stereo_direct", 24, 2, StereoMode::Direct, 256);
    bench_fixed("fixed_16b_stereo_ms", 16, 2, StereoMode::Auto, 256);
    bench_fixed("fixed_24b_mono", 24, 1, StereoMode::Direct, 256);
    bench_cold_fixed();
    bench_streaming_and_header();
}
