//! A granular cloud asking for more grains at once than the pool holds:
//! every grain plays whole, the level holds, and the block size does not
//! change the sound.

use std::sync::Arc;

use kontra_stream::{BlobKey, Decoded, Encoding, MemSource, SampleFmt, Store, StoreConfig};
use kontra_voice::{Granular, GranularSpec, MAX_GRAINS, Region};

const RATE: u32 = 48_000;
const FMT: SampleFmt = SampleFmt {
    encoding: Encoding::F32,
    channels: 1,
};

/// A resident mono region of two seconds whose frame `n` is `frame(n)`.
fn region(store: &mut Store, name: &str, frame: impl Fn(u64) -> f32) -> std::io::Result<Region> {
    let frames = 2 * u64::from(RATE);
    let bytes = (0..frames).flat_map(|n| frame(n).to_le_bytes()).collect();
    let key = BlobKey {
        file: name.into(),
        offset: 0,
        fmt: FMT,
    };
    let sample = store.load(
        &key,
        Arc::new(MemSource::new(FMT, bytes)),
        frames,
        std::slice::from_ref(&(0..frames)),
    )?;
    Ok(Region {
        mix: None,
        table: None,
        sample,
        start: 0,
        end: frames,
        loops: Default::default(),
        reverse: false,
    })
}

/// Two hundred 1.5 s grains a second: three hundred at once, more than
/// the pool holds. Each reads 1.5 s from 0.2 s in, never reaching the end.
fn crowded() -> GranularSpec {
    let spec = GranularSpec {
        grain_ms: 1_500.0,
        density: 200.0,
        position: 0.1,
        pitch_semitones: 0.0,
        spread: 0.0,
        ..GranularSpec::default()
    };
    assert!(spec.density * spec.grain_ms * 0.001 > MAX_GRAINS as f32);
    spec
}

/// Three and a half seconds of `spec` over `region`, `block` frames at a
/// time: the pool fills after one grain length and stays full.
fn cloud(store: &Store, region: &Region, spec: GranularSpec, block: usize) -> Vec<[f32; 2]> {
    let client = store.client();
    let mut decoded = Decoded::new();
    let mut scratch = vec![[0.0; 2]; 512];
    let mut granular = Granular::new(spec, RATE);
    let mut out = vec![[0.0; 2]; 7 * RATE as usize / 2];
    for chunk in out.chunks_mut(block) {
        let missing = granular.render(
            region,
            &client,
            None,
            &mut decoded,
            &mut scratch,
            1.0,
            chunk,
        );
        assert_eq!(missing, 0);
    }
    out
}

/// White noise from a hash of the frame number, in `-1..1`.
fn noise(n: u64) -> f32 {
    let mut x = n.wrapping_add(0x9E37_79B9_7F4A_7C15);
    x = (x ^ (x >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    x = (x ^ (x >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    x ^= x >> 31;
    (x >> 40) as f32 / (1u64 << 23) as f32 - 1.0
}

#[test]
fn a_crowded_cloud_cuts_no_grain_short() {
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    // A sum of 110 Hz grains under half-second windows bends by about
    // w² times its level each frame; a grain cut short is a step.
    let w = std::f64::consts::TAU * 110.0 / f64::from(RATE);
    let region = region(&mut store, "sine-110", |n| (w * n as f64).sin() as f32).unwrap();
    let out = cloud(&store, &region, crowded(), 256);
    let left: Vec<f32> = out.iter().map(|f| f[0]).collect();
    let peak = left.iter().fold(0.0_f32, |m, v| m.max(v.abs()));
    let bend = left
        .windows(3)
        .map(|x| (x[0] - 2.0 * x[1] + x[2]).abs())
        .fold(0.0_f32, f32::max);
    // Evenly spaced grains of one sine partly cancel, so a full cloud of
    // 256 peaks well under one grain; the bend is judged against its peak.
    assert!(peak > 0.01, "the cloud is silent: peak {peak}");
    assert!(
        bend < 2.0 * peak * (w * w) as f32,
        "a grain was cut short: a bend of {bend:e} under a peak of {peak}"
    );
}

#[test]
fn a_crowded_cloud_keeps_the_level_of_a_sparse_one() {
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    // Grains read white noise at different offsets, so they add in power
    // and the level should not depend on how many play at once.
    let region = region(&mut store, "noise", noise).unwrap();
    let level = |spec| {
        let out = cloud(&store, &region, spec, 256);
        // Past the first grain length, once the cloud is full.
        let held = &out[8 * RATE as usize / 5..];
        let power = held
            .iter()
            .flatten()
            .map(|&v| f64::from(v).powi(2))
            .sum::<f64>()
            / (2 * held.len()) as f64;
        10.0 * power.log10()
    };
    let sparse = level(GranularSpec {
        density: 20.0,
        ..crowded()
    });
    let crowded = level(crowded());
    assert!(
        (crowded - sparse).abs() < 1.0,
        "three hundred grains asked for play at {crowded:.2} dB, thirty at {sparse:.2} dB"
    );
}

#[test]
fn a_crowded_cloud_sounds_the_same_at_any_block_size() {
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    let region = region(&mut store, "noise", noise).unwrap();
    let whole = cloud(&store, &region, crowded(), 256);
    for block in [61, 1000] {
        let split = cloud(&store, &region, crowded(), block);
        let err = whole
            .iter()
            .zip(&split)
            .map(|(a, b)| (a[0] - b[0]).abs().max((a[1] - b[1]).abs()))
            .fold(0.0_f32, f32::max);
        assert!(err < 1e-6, "blocks of {block} differ by {err:e}");
    }
}
