//! The fused NCW fast path (`Sample::mix_scaled_cached`) must apply the left
//! gain to the left channel and the right gain to the right channel.
//!
//! Oracle: the source PCM itself, scaled by `1 / 2^(bits-1)` and the gain of
//! its own channel — computed here independently of the decoder.

#![allow(clippy::single_range_in_vec_init, clippy::unwrap_used)]

use kontra_stream::{BlobKey, Decoded, Store, StoreConfig};

fn stereo_ncw(frames: u64) -> (Vec<i32>, std::path::PathBuf) {
    let samples: Vec<i32> = (0..frames as i32)
        .flat_map(|n| [n * 40 - 60_000, 1000 - n * 7])
        .collect();
    let spec = ncw::PcmSpec {
        channels: 2,
        bits_per_sample: 24,
        sample_rate: 48_000,
    };
    let data = ncw::encode_pcm(&samples, spec, ncw::StereoMode::Direct).unwrap();
    let path = std::env::temp_dir().join(format!("kontra-stream-pan-{}.ncw", std::process::id()));
    std::fs::write(&path, &data).unwrap();
    (samples, path)
}

#[test]
fn stereo_ncw_fast_path_applies_each_channels_own_gain() {
    let frames = 2048u64;
    let (pcm, path) = stereo_ncw(frames);
    let sample = kontra_ir::Sample {
        name: "pan".into(),
        file: path.clone(),
        offset: 0,
        len: None,
        channels: 2,
        frames,
        rate: 48_000,
        keystream: None,
        raw: None,
    };
    let (source, fmt) = kontra_stream::open(&sample).unwrap();
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    let key = BlobKey {
        file: "pan".into(),
        offset: 0,
        fmt,
    };
    let loaded = store.load(&key, source, frames, &[0..frames]).unwrap();
    let mut decoded = Decoded::new();

    // Hard left, centre, hard right, and an asymmetric balance.
    for (gl, gr) in [(1.0f32, 0.0f32), (0.5, 0.5), (0.0, 1.0), (0.25, 0.75)] {
        // One NCW block (512 frames) at a time: the fast path's unit.
        for block in 0..(frames / 512) {
            let first = block * 512;
            let mut out = vec![[0.0f32; 2]; 512];
            loaded
                .mix_scaled_cached(first, &mut out, gl, gr, &mut decoded)
                .expect("a pinned NCW block takes the fast path");
            for (n, got) in out.iter().enumerate() {
                let i = (first as usize + n) * 2;
                let want = [
                    pcm[i] as f32 / 8_388_608.0 * gl,
                    pcm[i + 1] as f32 / 8_388_608.0 * gr,
                ];
                for c in 0..2 {
                    assert!(
                        (got[c] - want[c]).abs() <= 1e-6,
                        "gains ({gl}, {gr}) frame {} ch {c}: got {} want {}",
                        first as usize + n,
                        got[c],
                        want[c]
                    );
                }
            }
        }
    }
    std::fs::remove_file(path).unwrap();
}
