#![allow(
    clippy::expect_used,
    clippy::unwrap_used,
    clippy::indexing_slicing,
    clippy::panic
)]

use std::hint::black_box;
use std::io;
use std::sync::Arc;
use std::time::Instant;

use kontra_ir as ir;
use kontra_prepare::{apply_snapshot, prepare, tables};
use kontra_stream::{Encoding, MemSource, SampleFmt, Source, Store, StoreConfig};

const RATE: u32 = 48_000;
const FMT_I24: SampleFmt = SampleFmt {
    encoding: Encoding::I24,
    channels: 2,
};
const FMT_WT: SampleFmt = SampleFmt {
    encoding: Encoding::F32,
    channels: 1,
};

fn build_large_instrument(
    groups: usize,
    zones_per_group: usize,
    unique_samples: usize,
) -> ir::Instrument {
    let samples: Vec<ir::Sample> = (0..unique_samples)
        .map(|i| ir::Sample {
            name: format!("sample_{i:04}.wav"),
            file: format!("mem/sample_{i:04}.wav").into(),
            offset: 0,
            len: None,
            channels: 2,
            frames: 8192,
            rate: RATE,
            keystream: None,
            raw: None,
        })
        .collect();
    let groups_vec: Vec<ir::Group> = (0..groups)
        .map(|g| {
            let zones = (0..zones_per_group)
                .map(|z| {
                    let key = (24 + (z % 84)) as u8;
                    ir::Zone {
                        id: (g * zones_per_group + z) as u32,
                        sample: (g * zones_per_group + z) % unique_samples,
                        keys: key..=key,
                        velocities: 1..=127,
                        velocity_fade: (0, 0),
                        key_fade: (0, 0),
                        crossfades: Vec::new(),
                        root: key,
                        tune: 0.0,
                        volume_db: 0.0,
                        pan: 0.0,
                        start: 0,
                        end: 8192,
                        start_mod: 0,
                        loops: Vec::new(),
                        one_shot: false,
                        reverse: false,
                        mix: Vec::new(),
                        slot: 0,
                        envelopes: Vec::new(),
                    }
                })
                .collect();
            ir::Group {
                name: format!("Group {g}"),
                start: vec![(
                    ir::Join::And,
                    ir::StartRule::Keyswitch {
                        range: (g as u8)..=(g as u8),
                    },
                )],
                zones,
                ..ir::Group::DEFAULT
            }
        })
        .collect();
    ir::Instrument {
        samples,
        groups: groups_vec,
        ..ir::Instrument::DEFAULT
    }
}

fn build_wavetable_instrument(cycles: usize) -> (ir::Instrument, Vec<u8>) {
    let frames = cycles * 2048;
    let mut bytes = Vec::with_capacity(frames * 4);
    for c in 0..cycles {
        let morph = c as f32 / cycles.max(1) as f32;
        for i in 0..2048 {
            let w = std::f32::consts::TAU * i as f32 / 2048.0;
            // Rich harmonic wave morphing from saw-like to pulse-like
            let mut x = 0.0f32;
            for h in 1..=24 {
                let hf = h as f32;
                let a = if h % 2 == 1 {
                    1.0 / hf
                } else {
                    (1.0 - morph) / hf
                };
                x += a * (hf * w).sin();
            }
            bytes.extend_from_slice(&(x * 0.4).to_le_bytes());
        }
    }
    let inst = ir::Instrument {
        samples: vec![ir::Sample {
            name: "wt_256.wav".into(),
            file: "mem/wt_256.wav".into(),
            offset: 0,
            len: None,
            channels: 1,
            frames: frames as u64,
            rate: RATE,
            keystream: None,
            raw: None,
        }],
        groups: vec![ir::Group {
            name: "Wavetable".into(),
            wavetable: Some(ir::Wavetable {
                position: 0.0,
                phase: 0.0,
                phase_random: 0.0,
                gain: 1.0,
                inharmonic: ir::Inharmonic::OFF,
                modosc: ir::ModOsc::OFF,
                quality: ir::Quality::High,
                warps: [ir::Warp::OFF; 2],
            }),
            zones: vec![ir::Zone {
                id: 1,
                sample: 0,
                keys: 0..=127,
                velocities: 1..=127,
                velocity_fade: (0, 0),
                key_fade: (0, 0),
                crossfades: Vec::new(),
                root: 60,
                tune: 0.0,
                volume_db: 0.0,
                pan: 0.0,
                start: 0,
                end: frames as u64,
                start_mod: 0,
                loops: Vec::new(),
                one_shot: false,
                reverse: false,
                mix: Vec::new(),
                slot: 0,
                envelopes: Vec::new(),
            }],
            ..ir::Group::DEFAULT
        }],
        ..ir::Instrument::DEFAULT
    };
    (inst, bytes)
}

fn main() {
    println!("=== Prepare & Wavetable Mip Release Benchmark ===");

    // 1. Large instrument prepare (16 groups x 64 zones = 1,024 zones, 256 samples)
    let inst = build_large_instrument(16, 64, 256);
    let sample_bytes = vec![0u8; 8192 * FMT_I24.bytes_per_frame()];
    let open_sample = |_: &ir::Sample| -> io::Result<(Arc<dyn Source>, SampleFmt)> {
        Ok((
            Arc::new(MemSource::new(FMT_I24, sample_bytes.clone())),
            FMT_I24,
        ))
    };

    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    let t0 = Instant::now();
    let (mut plan, diags) = prepare(&inst, RATE, &mut store, &open_sample);
    let prepare_ms = t0.elapsed().as_secs_f64() * 1000.0;
    assert!(diags.is_empty(), "{diags:?}");
    println!(
        "{:<28}     : {prepare_ms:7.2} ms (1024 zones, 256 samples)",
        "prepare_1024_zones_cold"
    );

    // 2. apply_snapshot (20 runs)
    let client = store.client();
    let snap_iters = 20usize;
    let t1 = Instant::now();
    for _ in 0..snap_iters {
        let mut d = Vec::new();
        apply_snapshot(&mut plan, &inst, RATE, &client, &mut d);
        black_box(d.len());
    }
    let snap_ms = t1.elapsed().as_secs_f64() * 1000.0 / snap_iters as f64;
    println!(
        "{:<28}     : {snap_ms:7.3} ms (1024 zones)",
        "apply_snapshot_1024_zones"
    );

    // 3. Wavetable 256-cycle mip generation
    let (wt_inst, wt_bytes) = build_wavetable_instrument(256);
    let wt_src: Arc<dyn Source> = Arc::new(MemSource::new(FMT_WT, wt_bytes));
    let mut wt_store = Store::new(StoreConfig::DEFAULT).unwrap();
    let (mut wt_plan, wt_diags) = prepare(&wt_inst, RATE, &mut wt_store, &|_| {
        Ok((Arc::clone(&wt_src), FMT_WT))
    });
    assert!(wt_diags.is_empty(), "{wt_diags:?}");
    let wt_client = wt_store.client();
    wt_plan.zones[0].region.table = None;

    // Warmup 1 run
    black_box(tables(&wt_plan, &wt_client).unwrap());
    let wt_iters = 5usize;
    let t2 = Instant::now();
    for _ in 0..wt_iters {
        black_box(tables(&wt_plan, &wt_client).unwrap());
    }
    let wt_ms = t2.elapsed().as_secs_f64() * 1000.0 / wt_iters as f64;
    println!(
        "{:<28}     : {wt_ms:7.2} ms (256 cycles x 2048 frames, all mip levels)",
        "wavetable_256_cycles"
    );
}
