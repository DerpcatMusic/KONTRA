//! End-to-end NCW codec integration tests through [`kontra_stream::SampleCodecRegistry`].
//!
//! Verifies that `kontra-format-kontakt::register_codecs()` plugs NCW decoding
//! and compressed pinned heads cleanly into `kontra-stream` with zero `ncw`
//! dependency in `kontra-stream` or any `engine/*` crate.

#![allow(
    clippy::single_range_in_vec_init,
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing
)]

use kontra_stream::{BlobKey, Decoded, Encoding, SampleFmt, Store, StoreConfig};

#[test]
fn ncw_decodes_the_frames_asked_for_at_any_offset() {
    kontra_format_kontakt::register_codecs();
    let pcm: Vec<i32> = (0..1500).flat_map(|i| [i * 3, -i * 3]).collect();
    let spec = ncw::PcmSpec {
        channels: 2,
        bits_per_sample: 16,
        sample_rate: 48_000,
    };
    let bytes = ncw::encode_pcm(&pcm, spec, ncw::StereoMode::Direct).unwrap();
    let mut monolith = vec![0xAA; 100];
    monolith.extend(&bytes);
    let path = std::env::temp_dir().join(format!(
        "kontra-kontakt-ncw-offset-{}.ncw",
        std::process::id()
    ));
    std::fs::write(&path, &monolith).unwrap();
    let s = kontra_ir::Sample {
        name: "a.ncw".into(),
        file: path.clone(),
        offset: 100,
        len: Some(bytes.len() as u64),
        channels: 2,
        frames: 1500,
        rate: 48_000,
        keystream: None,
        raw: None,
    };
    let (source, fmt) = kontra_stream::open(&s).unwrap();
    assert_eq!(
        fmt,
        SampleFmt {
            encoding: Encoding::I16,
            channels: 2
        }
    );
    let mut out = vec![0; 10 * 4];
    source.read(1020, &mut out).unwrap();
    let first = i16::from_le_bytes([out[0], out[1]]);
    let right = i16::from_le_bytes([out[2], out[3]]);
    assert_eq!(
        (first, right),
        (3060, -3060),
        "frame 1020 crosses no block edge wrongly"
    );
    let last = i16::from_le_bytes([out[36], out[37]]);
    assert_eq!(last, 3 * 1029);
    let _ = std::fs::remove_file(path);
}

#[test]
fn an_ncw_head_stays_compressed_and_plays_exactly() {
    kontra_format_kontakt::register_codecs();
    let frames = 3000u64;
    let samples: Vec<i32> = (0..frames as i32)
        .flat_map(|n| [n * 40 - 60_000, 1000 - n * 7])
        .collect();
    let spec = ncw::PcmSpec {
        channels: 2,
        bits_per_sample: 24,
        sample_rate: 48_000,
    };
    let data = ncw::encode_pcm(&samples, spec, ncw::StereoMode::Auto).unwrap();
    let path = std::env::temp_dir().join(format!("kontra-kontakt-{}.ncw", std::process::id()));
    std::fs::write(&path, &data).unwrap();
    let sample = kontra_ir::Sample {
        name: "ncw".into(),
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
        file: "ncw".into(),
        offset: 0,
        fmt,
    };
    let loaded = store.load(&key, source, frames, &[0..frames]).unwrap();
    // Held as stored: under the packed 24-bit PCM it decodes to.
    assert!(
        store.pinned_bytes() < frames * 6 / 2,
        "{}",
        store.pinned_bytes()
    );
    let client = store.client();
    let mut at = 0;
    for len in [1usize, 511, 2, 700, 1000, 786].into_iter().cycle() {
        if at >= frames {
            break;
        }
        let mut out = vec![[9.0; 2]; len];
        assert_eq!(loaded.read(&client, at, &mut out).missing, 0);
        for (n, frame) in out.iter().enumerate() {
            let i = at as usize + n;
            let expect = match samples.get(2 * i..2 * i + 2) {
                Some([l, r]) => [*l as f32 / 8_388_608.0, *r as f32 / 8_388_608.0],
                _ => [0.0; 2],
            };
            assert_eq!(*frame, expect, "frame {i}");
        }
        at += len as u64;
    }
    let _ = std::fs::remove_file(path);
}

#[test]
#[cfg(target_os = "linux")]
fn the_samples_of_one_file_open_it_once() {
    kontra_format_kontakt::register_codecs();
    let frames = 1000u64;
    let samples: Vec<i32> = (0..frames as i32).flat_map(|n| [n, -n]).collect();
    let spec = ncw::PcmSpec {
        channels: 2,
        bits_per_sample: 24,
        sample_rate: 48_000,
    };
    let one = ncw::encode_pcm(&samples, spec, ncw::StereoMode::Auto).unwrap();
    let path = std::env::temp_dir().join(format!(
        "kontra-kontakt-monolith-{}.nkx",
        std::process::id()
    ));
    std::fs::write(&path, [one.as_slice(), one.as_slice()].concat()).unwrap();
    let at = |offset: u64| kontra_ir::Sample {
        name: format!("at {offset}"),
        file: path.clone(),
        offset,
        len: Some(one.len() as u64),
        channels: 2,
        frames,
        rate: 48_000,
        keystream: None,
        raw: None,
    };
    let handles = || {
        (std::fs::read_dir("/proc/self/fd").unwrap().flatten())
            .filter(|fd| std::fs::read_link(fd.path()).is_ok_and(|p| p == path))
            .count()
    };
    let files = kontra_stream::Files::new([path.as_path()]);
    let opened = [at(0), at(one.len() as u64)].map(|s| files.open(&s).unwrap());
    drop(files);
    assert_eq!(handles(), 1);
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    for (n, (source, fmt)) in opened.into_iter().enumerate() {
        let key = BlobKey {
            file: format!("monolith {n}").into(),
            offset: 0,
            fmt,
        };
        let loaded = store.load(&key, source, frames, &[0..frames]).unwrap();
        let mut out = vec![[0.0; 2]; 4];
        loaded.read(&store.client(), 500, &mut out);
        assert_eq!(out[1][0], -out[1][1], "sample {n} reads its own bytes");
        assert!(out[1][0] > 0.0);
    }
    let _ = std::fs::remove_file(path);
}

#[test]
fn stereo_ncw_fast_path_applies_each_channels_own_gain() {
    kontra_format_kontakt::register_codecs();
    let frames = 2048u64;
    let pcm: Vec<i32> = (0..frames as i32)
        .flat_map(|n| [n * 40 - 60_000, 1000 - n * 7])
        .collect();
    let spec = ncw::PcmSpec {
        channels: 2,
        bits_per_sample: 24,
        sample_rate: 48_000,
    };
    let data = ncw::encode_pcm(&pcm, spec, ncw::StereoMode::Direct).unwrap();
    let path = std::env::temp_dir().join(format!("kontra-kontakt-pan-{}.ncw", std::process::id()));
    std::fs::write(&path, &data).unwrap();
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

    for (gl, gr) in [(1.0f32, 0.0f32), (0.5, 0.5), (0.0, 1.0), (0.25, 0.75)] {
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
    let _ = std::fs::remove_file(path);
}

#[test]
fn streamed_read_rejects_a_group_that_extends_into_the_next_block() {
    kontra_format_kontakt::register_codecs();
    let spec = ncw::PcmSpec {
        channels: 1,
        bits_per_sample: 16,
        sample_rate: 48000,
    };
    let pcm: Vec<_> = (0..1024).collect();
    let mut data = ncw::encode_pcm(&pcm, spec, ncw::StereoMode::Direct).unwrap();
    let header = ncw::NcwHeader::read(&mut data.as_slice()).unwrap();
    let at = header.blocks_offset as usize + 4;
    let second = u32::from_le_bytes(data[at..at + 4].try_into().unwrap());
    data[at..at + 4].copy_from_slice(&(second + 1).to_le_bytes());
    let path = std::env::temp_dir().join(format!("kontra-stale-group-{}.ncw", std::process::id()));
    std::fs::write(&path, data).unwrap();
    let sample = kontra_ir::Sample {
        name: "stale".into(),
        file: path.clone(),
        offset: 0,
        len: None,
        channels: 1,
        frames: 1024,
        rate: 48000,
        keystream: None,
        raw: None,
    };
    let (source, _) = kontra_stream::open(&sample).unwrap();
    let err = source.read(0, &mut [0; 2]).unwrap_err();
    assert_eq!(err.kind(), std::io::ErrorKind::InvalidData);
    let _ = std::fs::remove_file(path);
}
