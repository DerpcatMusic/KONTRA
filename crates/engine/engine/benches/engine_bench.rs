//! Realistic full-engine simulation & diagnostic benchmark suite (Wave 10A).
//!
//! Run with:
//! `cargo bench -p kontra-engine --bench engine_bench`

#![allow(
    clippy::expect_used,
    clippy::unwrap_used,
    clippy::indexing_slicing,
    clippy::panic,
    reason = "bench helpers; clippy.toml only relaxes these under cfg(test)"
)]

use std::hint::black_box;
use std::sync::Arc;
use std::time::Instant;

use kontra_effects::Response;
use kontra_engine::ir;
use kontra_engine::{Bus, Control, Crossfade, Engine, Group, Plan, Timed, Zone};
use kontra_events::{Event, HostNote, HostPattern};
use kontra_kontakt_effects as kfx;
use kontra_stream::{BlobKey, Encoding, MemSource, SampleFmt, Store, StoreConfig};
use kontra_time::SampleTime;
use kontra_voice::{Ahdsr, Loop, Region};

const RATE: u32 = 48_000;
const MONO_F32: SampleFmt = SampleFmt {
    encoding: Encoding::F32,
    channels: 1,
};

fn note_on(at: u64, key: u8, velocity: f64) -> Timed<Event> {
    Timed {
        at: SampleTime(at),
        body: Event::NoteOn {
            note: HostNote {
                port: 0,
                channel: 0,
                key,
                id: -1,
                clap: true,
            },
            velocity,
            tune: 0.0,
        },
    }
}

fn note_off(at: u64, key: u8) -> Timed<Event> {
    Timed {
        at: SampleTime(at),
        body: Event::NoteOff(HostPattern {
            port: 0,
            channel: 0,
            key: i32::from(key),
            id: -1,
            clap: true,
        }),
    }
}

fn cc_event(at: u64, controller: u8, value: u8) -> Timed<Event> {
    Timed {
        at: SampleTime(at),
        body: Event::midi1(0xB0, controller, value),
    }
}

fn shared_ir_response(seconds: f32, seed: u32) -> Response {
    let frames = (RATE as f32 * seconds) as usize;
    let mut left = Vec::with_capacity(frames);
    let mut right = Vec::with_capacity(frames);
    let mut sl = seed ^ 0x1234_5678;
    let mut sr = seed ^ 0x9abc_def1;
    for i in 0..frames {
        let t = i as f32 / RATE as f32;
        let env = (-3.5 * t).exp() * 0.06;
        sl = sl.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        sr = sr.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        left.push(((sl as f32 / u32::MAX as f32) * 2.0 - 1.0) * env);
        right.push(((sr as f32 / u32::MAX as f32) * 2.0 - 1.0) * env);
    }
    Response { left, right }
}
use kontra_voice::{
    Inharmonic, LEVELS, ModOsc, ModOscKind, PERIOD, Quality, Read, Shape, Shaper, Side, Table,
    Unit, Warp,
};

const DEFAULT_BLOCK: usize = 256;
const WARMUP_BLOCKS: usize = 32;
const DEFAULT_MEASURED_BLOCKS: usize = 240;

#[derive(Clone, Copy)]
struct BenchConfig {
    block: usize,
    measured_blocks: usize,
    cold: bool,
    stage_timing: bool,
}

impl BenchConfig {
    fn from_env() -> Self {
        let block = std::env::var("KONTRA_BENCH_BLOCK")
            .ok()
            .and_then(|v| v.parse::<usize>().ok())
            .filter(|&b| b >= 64)
            .unwrap_or(DEFAULT_BLOCK);
        let measured_blocks = std::env::var("KONTRA_BENCH_ITERS")
            .ok()
            .and_then(|v| v.parse::<usize>().ok())
            .filter(|&n| n > 0)
            .unwrap_or(DEFAULT_MEASURED_BLOCKS);
        let cold = std::env::var("KONTRA_BENCH_COLD")
            .ok()
            .is_some_and(|v| v == "1" || v.eq_ignore_ascii_case("true"));
        let stage_timing = std::env::var("KONTRA_BENCH_STAGE_TIMING")
            .ok()
            .is_none_or(|v| v != "0" && !v.eq_ignore_ascii_case("false"));
        Self {
            block,
            measured_blocks,
            cold,
            stage_timing,
        }
    }

    fn budget_us(self) -> f64 {
        (self.block as f64 / f64::from(RATE)) * 1_000_000.0
    }
}

struct BenchMetrics {
    name: &'static str,
    block: usize,
    budget_us: f64,
    mean_us: f64,
    p50_us: f64,
    p95_us: f64,
    p99_us: f64,
    peak_us: f64,
    mean_voices: f64,
    max_voices: usize,
    voices_sum: usize,
    max_click_boundary: f32,
    max_click_interior: f32,
    peak_amp: f32,
    rms_l: f64,
    rms_r: f64,
    digest_exact: u64,
    stats: kontra_engine::Stats,
}

impl BenchMetrics {
    fn print(&self) {
        let ns_per_frame = (self.mean_us * 1_000.0) / self.block as f64;
        let mean_cpu = (self.mean_us / self.budget_us) * 100.0;
        let p50_cpu = (self.p50_us / self.budget_us) * 100.0;
        let p95_cpu = (self.p95_us / self.budget_us) * 100.0;
        let p99_cpu = (self.p99_us / self.budget_us) * 100.0;
        let peak_cpu = (self.peak_us / self.budget_us) * 100.0;
        let ratio = if self.max_click_interior > 1e-9 {
            self.max_click_boundary / self.max_click_interior
        } else {
            0.0
        };
        println!(
            "=== {} ===\n  \
             Mean: {:8.2} us | P50: {:8.2} us ({:5.2}%) | P95: {:8.2} us ({:5.2}%) | P99: {:8.2} us ({:5.2}%) | Max: {:8.2} us ({:5.2}%)\n  \
             Rate: {:7.1} ns/frame | Mean CPU: {:5.2}% | Voices: mean {:5.1} (max {:3}, sum {})\n  \
             Audio: peak={:.6} rms=({:.6}, {:.6}) digest=0x{:016x} | Stats: stolen={} cut={} missing={}\n  \
             Max Click |y[n]-y[n-1]|: 64f-boundary = {:.6}, interior = {:.6} (ratio = {:.2}x)",
            self.name,
            self.mean_us,
            self.p50_us,
            p50_cpu,
            self.p95_us,
            p95_cpu,
            self.p99_us,
            p99_cpu,
            self.peak_us,
            peak_cpu,
            ns_per_frame,
            mean_cpu,
            self.mean_voices,
            self.max_voices,
            self.voices_sum,
            self.peak_amp,
            self.rms_l,
            self.rms_r,
            self.digest_exact,
            self.stats.voices_stolen,
            self.stats.voices_cut,
            self.stats.missing_frames,
            self.max_click_boundary,
            self.max_click_interior,
            ratio,
        );
    }
}

/// Builds a looped multi-harmonic sample region pinned in memory (no disk I/O stall).
fn looped_harmonic_region(store: &mut Store, name: &str, base_hz: f64, frames: u64) -> Region {
    let bytes: Vec<u8> = (0..frames)
        .flat_map(|i| {
            let t = i as f64 / f64::from(RATE);
            let s = 0.08 * (std::f64::consts::TAU * base_hz * t).sin()
                + 0.04 * (std::f64::consts::TAU * 2.0 * base_hz * t).sin()
                + 0.02 * (std::f64::consts::TAU * 3.0 * base_hz * t).sin()
                + 0.01 * (std::f64::consts::TAU * 5.0 * base_hz * t).sin();
            (s as f32).to_le_bytes()
        })
        .collect();
    let key = BlobKey {
        file: name.into(),
        offset: 0,
        fmt: MONO_F32,
    };
    let sample = store
        .load(
            &key,
            Arc::new(MemSource::new(MONO_F32, bytes)),
            frames,
            std::slice::from_ref(&(0..frames)),
        )
        .expect("load harmonic sample");
    Region {
        mix: None,
        table: None,
        sample,
        start: 0,
        end: frames,
        loops: Region::pack_loops([Loop {
            start: 0,
            end: frames,
            crossfade: 0,
            ..Default::default()
        }]),
        reverse: false,
    }
}

/// Builds a band-limited 16-cycle wavetable with `LEVELS` power-of-two mip levels per cycle.
fn build_wavetable_region(store: &mut Store, name: &str, read: Read) -> Region {
    const CYCLES: usize = 16;
    const BASE_LEN: usize = 512;

    let mut data = Vec::new();
    let mut spans = Vec::with_capacity(CYCLES * LEVELS);
    for c in 0..CYCLES {
        let morph = c as f32 / (CYCLES - 1) as f32;
        for lvl in 0..LEVELS {
            let len = (BASE_LEN >> (lvl / 4)).max(16);
            let max_harm = (len / 2).clamp(1, 64);
            let first = data.len() as u32;
            for n in 0..len {
                let p = n as f32 / len as f32;
                let mut v = 0.0_f32;
                for h in 1..=max_harm {
                    let hf = h as f32;
                    // Morph from bright saw-like to odd-harmonic square/hollow spectrum.
                    let odd_boost = if h % 2 == 1 { 1.0 } else { 1.0 - 0.85 * morph };
                    let amp = odd_boost / hf.powf(1.0 + 0.5 * morph);
                    v += amp * (std::f32::consts::TAU * hf * p).sin();
                }
                let scaled = (v * 0.35).clamp(-1.0, 1.0);
                data.push((scaled * 32_767.0) as i16);
            }
            spans.push((first, len as u32));
        }
    }
    let table = Table::new((data.into(), 1.0 / 32_767.0), spans.into(), read)
        .expect("valid wavetable spans");

    // Backing 1-frame sentinel sample (wavetable voices read `region.table`).
    let key = BlobKey {
        file: name.into(),
        offset: 0,
        fmt: MONO_F32,
    };
    let sample = store
        .load(
            &key,
            Arc::new(MemSource::new(MONO_F32, vec![0u8; 4])),
            1,
            std::slice::from_ref(&(0..1)),
        )
        .expect("load wt sentinel");

    Region {
        mix: None,
        table: Some(Arc::new(table)),
        sample,
        start: 0,
        end: 1,
        loops: None,
        reverse: false,
    }
}

fn stereo_eq_effect(low_db: f32, mid_db: f32, high_db: f32) -> ir::Effect {
    ir::Effect {
        kind: ir::EffectKind::Eq([
            ir::Bell {
                shape: ir::Shape::LowShelf,
                hz: 120.0,
                q: 0.707,
                gain_db: low_db,
            },
            ir::Bell {
                shape: ir::Shape::Peak,
                hz: 650.0,
                q: 1.2,
                gain_db: mid_db,
            },
            ir::Bell {
                shape: ir::Shape::Peak,
                hz: 2_800.0,
                q: 1.4,
                gain_db: -mid_db * 0.5,
            },
            ir::Bell {
                shape: ir::Shape::HighShelf,
                hz: 8_500.0,
                q: 0.707,
                gain_db: high_db,
            },
        ]),
        bypass: false,
        output: 1.0,
        dry: 0.0,
    }
}

fn raum_fdn_effect() -> ir::Effect {
    ir::Effect {
        kind: ir::EffectKind::Reverb(ir::Reverb {
            seconds: 2.8,
            size: 1.0,
            network: Some(ir::Network::Hadamard(ir::HadamardNetwork {
                lines: 16,
                shape: 0.65,
                diffusers: true,
                diffuser_ms: 4.5,
                decay_low: 1.15,
                decay_high: 0.65,
                low_hz: 250.0,
                high_hz: 5_500.0,
                low_cut: false,
                high_cut: false,
                freeze: false,
            })),
            damping: 0.35,
            diffusion: 0.75,
            predelay_ms: 22.0,
            high_cut_hz: 11_000.0,
            low_shelf_db: -1.5,
            stereo: 1.0,
            modulation_ms: 1.2,
            modulation_hz: 0.7,
        }),
        bypass: false,
        output: 0.45,
        dry: 0.85,
    }
}

fn synthetic_ir_response(seconds: f32) -> Response {
    shared_ir_response(seconds, 0)
}

fn plain_bus(name: &str, gain: f32, pan: f32, inserts: Vec<Option<ir::Effect>>) -> Bus {
    Bus {
        name: name.to_owned(),
        gain,
        pan,
        inserts,
        sends: Vec::new(),
        to_main: true,
        output: 0,
        muted: false,
        solo: false,
        solo_safe: false,
        enabled: true,
        mono: false,
        mods: Vec::new(),
        blends: Vec::new(),
        lfos: Vec::new(),
    }
}

fn make_ahdsr() -> Ahdsr {
    Ahdsr {
        attack: 960,  // 20 ms
        hold: 480,    // 10 ms
        decay: 4_800, // 100 ms
        sustain: 0.85,
        release: 14_400, // 300 ms
        attack_shape: 0.5,
        decay_shape: 1.0,
        release_shape: 1.0,
        lag: 0,
        delay: 0,
        ..Ahdsr::GATE
    }
}

#[allow(
    clippy::indexing_slicing,
    reason = "indexes fixed-size arrays or span-bounded buffers in a hot loop"
)]
fn run_benchmark(
    name: &'static str,
    slug: &'static str,
    cfg: BenchConfig,
    engine: &mut Engine,
    mut block_events: impl FnMut(usize, u64, &mut Vec<Timed<Event>>),
) -> BenchMetrics {
    let block = cfg.block;
    let measured_blocks = cfg.measured_blocks;
    let mut buf = vec![[0.0_f32; 2]; block];
    let mut events = Vec::with_capacity(64);
    // 128 MiB thrash buffer evicts Ryzen X3D's 96 MiB L3 V-Cache between blocks when cold=true.
    let mut thrash = if cfg.cold {
        vec![0x5Au8; 128 * 1024 * 1024]
    } else {
        Vec::new()
    };
    let dump_dir = std::env::var("KONTRA_BENCH_DUMP").ok();
    let mut dump_bytes = if dump_dir.is_some() {
        Vec::with_capacity(measured_blocks * block * 8)
    } else {
        Vec::new()
    };

    // Warmup blocks to reach steady-state polyphony and fill delay/reverb/convolution pipelines.
    for b in 0..WARMUP_BLOCKS {
        events.clear();
        let now = engine.now().0;
        block_events(b, now, &mut events);
        engine.process(&mut buf, &events);
        black_box(&buf);
    }

    let mut timings_us = Vec::with_capacity(measured_blocks);
    let mut voices_sum = 0usize;
    let mut max_voices = 0usize;
    let mut max_click_boundary = 0.0_f32;
    let mut max_click_interior = 0.0_f32;
    let mut peak_amp = 0.0_f32;
    let mut sum_sq_l = 0.0_f64;
    let mut sum_sq_r = 0.0_f64;
    let mut digest_exact: u64 = 0xcbf2_9ce4_8422_2325;
    let mut prev = buf[block - 1];
    engine.set_stage_timing(cfg.stage_timing);
    let mut stage_sum = [0u64; 6];
    let mut thrash_acc: u8 = 0;

    for b in 0..measured_blocks {
        events.clear();
        let now = engine.now().0;
        block_events(WARMUP_BLOCKS + b, now, &mut events);

        if cfg.cold {
            let mut acc = thrash_acc;
            let len = thrash.len();
            let mut off = (b * 4096) & (len - 1);
            for _ in 0..(len / 64) {
                acc = acc.wrapping_add(thrash[off]);
                thrash[off] = acc;
                off = (off + 64) & (len - 1);
            }
            thrash_acc = black_box(acc);
        }

        let t0 = Instant::now();
        engine.process(&mut buf, &events);
        let elapsed_us = t0.elapsed().as_secs_f64() * 1_000_000.0;
        if cfg.stage_timing {
            let st = engine.last_stage_ns();
            for k in 0..6 {
                stage_sum[k] += st[k];
            }
        }
        black_box(&buf);

        timings_us.push(elapsed_us);
        let active = engine.active_voices();
        voices_sum += active;
        max_voices = max_voices.max(active);

        for (i, &frame) in buf.iter().enumerate() {
            assert!(
                frame[0].is_finite() && frame[1].is_finite(),
                "{name}: non-finite sample at block {b} frame {i}: {frame:?}"
            );
            peak_amp = peak_amp.max(frame[0].abs()).max(frame[1].abs());
            sum_sq_l += f64::from(frame[0]) * f64::from(frame[0]);
            sum_sq_r += f64::from(frame[1]) * f64::from(frame[1]);
            let bl = if frame[0] == 0.0 {
                0u32
            } else {
                frame[0].to_bits()
            };
            let br = if frame[1] == 0.0 {
                0u32
            } else {
                frame[1].to_bits()
            };
            digest_exact = (digest_exact ^ u64::from(bl)).wrapping_mul(0x0100_0000_01b3);
            digest_exact = (digest_exact ^ u64::from(br)).wrapping_mul(0x0100_0000_01b3);
            if dump_dir.is_some() {
                dump_bytes.extend_from_slice(&frame[0].to_le_bytes());
                dump_bytes.extend_from_slice(&frame[1].to_le_bytes());
            }
            let delta = (frame[0] - prev[0]).abs().max((frame[1] - prev[1]).abs());
            let global_frame = now + i as u64;
            if global_frame.is_multiple_of(64) {
                max_click_boundary = max_click_boundary.max(delta);
            } else {
                max_click_interior = max_click_interior.max(delta);
            }
            prev = frame;
        }
    }

    if let Some(dir) = dump_dir {
        let _ = std::fs::create_dir_all(&dir);
        let path = format!("{dir}/{slug}_{block}.f32");
        std::fs::write(&path, &dump_bytes).expect("write parity dump");
    }

    timings_us.sort_by(|a, b| a.total_cmp(b));
    let n = timings_us.len();
    let mean_us = timings_us.iter().sum::<f64>() / n as f64;
    let p50_us = timings_us[(n / 2).min(n - 1)];
    let p95_us = timings_us[((n as f64 * 0.95) as usize).min(n - 1)];
    let p99_us = timings_us[((n as f64 * 0.99) as usize).min(n - 1)];
    let peak_us = *timings_us.last().unwrap_or(&0.0);

    if cfg.stage_timing {
        let mb = measured_blocks as f64;
        println!(
            "  [STAGES us/blk] {name}: Script={:.1} Mod={:.1} Voice={:.1} VFx={:.1} Grp/Ch={:.1} Bus/MFx={:.1}",
            stage_sum[0] as f64 / (mb * 1000.0),
            stage_sum[1] as f64 / (mb * 1000.0),
            stage_sum[2] as f64 / (mb * 1000.0),
            stage_sum[3] as f64 / (mb * 1000.0),
            stage_sum[4] as f64 / (mb * 1000.0),
            stage_sum[5] as f64 / (mb * 1000.0),
        );
    }
    let total_samples = (measured_blocks * block) as f64;
    BenchMetrics {
        name,
        block,
        budget_us: cfg.budget_us(),
        mean_us,
        p50_us,
        p95_us,
        p99_us,
        peak_us,
        mean_voices: voices_sum as f64 / measured_blocks as f64,
        max_voices,
        voices_sum,
        max_click_boundary,
        max_click_interior,
        peak_amp,
        rms_l: (sum_sq_l / total_samples).sqrt(),
        rms_r: (sum_sq_r / total_samples).sqrt(),
        digest_exact,
        stats: engine.stats(),
    }
}

/// Scenario 1: Aeria-like Dense Multi-Mic
/// 264 voices (44 keys × 6 voices/note), 36 groups, 4 mic buses, CC1/CC11 crossfades,
/// AHDSR + LFO + pitch mod, group EQ + bus reverb.
#[allow(
    clippy::needless_range_loop,
    reason = "indexes several arrays in lockstep"
)]
#[allow(
    clippy::indexing_slicing,
    reason = "indexes fixed-size arrays or span-bounded buffers in a hot loop"
)]
fn scenario_1_aeria_multi_mic(cfg: BenchConfig) -> BenchMetrics {
    let mut store = Store::new(StoreConfig::DEFAULT).expect("store");
    let mut regions = Vec::with_capacity(6);
    for m in 0..6 {
        let hz = 220.0 + m as f64 * 11.5;
        regions.push(looped_harmonic_region(
            &mut store,
            &format!("aeria_mic_{m}"),
            hz,
            48_000,
        ));
    }

    let mut groups = Vec::with_capacity(36);
    for g in 0..36 {
        let mut grp = Group::standard();
        grp.name = format!("aeria_grp_{g}");
        grp.bus = g % 4;
        grp.envelope = make_ahdsr();
        grp.inserts = vec![Some(stereo_eq_effect(1.5, -1.2, 2.0))];
        grp.lfos = vec![ir::Lfo {
            wave: ir::Wave::Sine,
            rate: ir::Rate::Hz(5.2 + (g % 5) as f32 * 0.15),
            phase: 0.0,
            fade_ms: 80.0,
            clock: ir::Clock::Voice,
        }];
        grp.mods = vec![
            ir::Mod {
                name: "vel_vol".into(),
                slot: 0,
                target: 0,
                bypass: false,
                route: ir::ModRoute::new(ir::Source::Velocity, ir::ParamAddr::Volume, 0.8)
                    .law(ir::RouteLaw::Gain(ir::Curve::Decibels(24.0))),
            },
            ir::Mod {
                name: "cc11_vol".into(),
                slot: 1,
                target: 0,
                bypass: false,
                route: ir::ModRoute::new(ir::Source::Controller(11), ir::ParamAddr::Volume, 0.7)
                    .law(ir::RouteLaw::Gain(ir::Curve::Decibels(18.0))),
            },
            ir::Mod {
                name: "lfo_pitch".into(),
                slot: 2,
                target: 0,
                bypass: false,
                route: ir::ModRoute::new(ir::Source::Lfo(0), ir::ParamAddr::Pitch, 0.18).span(1.0),
            },
            ir::Mod {
                name: "cc1_eq".into(),
                slot: 3,
                target: 0,
                bypass: false,
                route: ir::ModRoute::new(
                    ir::Source::Controller(1),
                    ir::ParamAddr::EqBandGain { insert: 0, band: 3 },
                    3.0,
                )
                .law(ir::RouteLaw::Clamp(6.0)),
            },
        ];
        grp.refresh_mod_mask();
        groups.push(grp);
    }

    // 6 active layers per note across 44 keys (keys 36..80 -> 264 voices), spanning 36 groups
    // (6 key-range bands × 6 mic/layer groups = 36 groups).
    let mut zones = Vec::with_capacity(36);
    let band_ranges = [36..=43, 44..=50, 51..=57, 58..=64, 65..=71, 72..=79];
    for (band_idx, range) in band_ranges.iter().enumerate() {
        for layer in 0..6usize {
            let group_id = (band_idx * 6 + layer) as u32;
            let mut z = Zone::new(regions[layer].clone(), *range.start() + 3, RATE);
            z.keys = range.clone();
            z.group = group_id;
            z.pan = (layer as f32 / 5.0) * 1.4 - 0.7;
            z.gain = 0.04;
            z.crossfades = vec![
                Crossfade {
                    control: Control::Cc(1),
                    fade_in: if layer > 0 { Some((0, 90)) } else { None },
                    fade_out: if layer < 5 { Some((40, 127)) } else { None },
                    law: ir::CrossfadeLaw::EqualPower,
                },
                Crossfade {
                    control: Control::Cc(11),
                    fade_in: Some((0, 48)),
                    fade_out: None,
                    law: ir::CrossfadeLaw::EqualPower,
                },
            ];
            zones.push(z);
        }
    }

    let buses = vec![
        plain_bus(
            "Close",
            0.85,
            -0.15,
            vec![Some(stereo_eq_effect(1.0, 0.5, 1.5))],
        ),
        plain_bus("Decca", 0.75, 0.0, vec![Some(raum_fdn_effect())]),
        plain_bus(
            "Outrigger",
            0.65,
            0.15,
            vec![Some(stereo_eq_effect(-1.0, 0.0, 1.0))],
        ),
        plain_bus("Ambient", 0.55, 0.0, vec![Some(raum_fdn_effect())]),
    ];

    let mut plan = Plan::new(zones, 320);
    plan.groups = groups;
    plan.buses = buses;
    plan.notes = 128;
    plan.queue = 512;

    let mut engine = Engine::new(Arc::new(plan), store.client(), RATE);

    run_benchmark(
        "Scenario 1: Aeria-like Dense Multi-Mic (264v, 36g, 4 buses)",
        "s1_aeria",
        cfg,
        &mut engine,
        |block, now, events| {
            if block == 0 {
                events.push(cc_event(now, 1, 88));
                events.push(cc_event(now, 11, 110));
                for (i, key) in (36u8..80u8).enumerate() {
                    events.push(note_on(now + (i as u64 % 32), key, 0.82));
                }
            } else {
                // Continuous smooth CC1/CC11 expressive motion.
                let phase = block as f32 * 0.05;
                let cc1 = (72.0 + 36.0 * phase.sin()).clamp(16.0, 120.0) as u8;
                let cc11 = (96.0 + 20.0 * (phase * 0.7).cos()).clamp(40.0, 127.0) as u8;
                events.push(cc_event(now, 1, cc1));
                events.push(cc_event(now, 11, cc11));
            }
        },
    )
}

/// Scenario 2: Afflatus Brass-like Orchestral Sustain
/// 192 voices (48 keys × 4 mic layers), 24 groups, 4 mic buses, CC1 dynamics + legato pitch,
/// partitioned Convolution reverb + stereo EQ.
#[allow(
    clippy::needless_range_loop,
    reason = "indexes several arrays in lockstep"
)]
#[allow(
    clippy::indexing_slicing,
    reason = "indexes fixed-size arrays or span-bounded buffers in a hot loop"
)]
fn scenario_2_afflatus_brass(cfg: BenchConfig) -> BenchMetrics {
    let mut store = Store::new(StoreConfig::DEFAULT).expect("store");
    let mut regions = Vec::with_capacity(4);
    for m in 0..4 {
        let hz = 146.83 + m as f64 * 4.0;
        regions.push(looped_harmonic_region(
            &mut store,
            &format!("brass_mic_{m}"),
            hz,
            48_000,
        ));
    }

    let mut groups = Vec::with_capacity(24);
    for g in 0..24 {
        let mut grp = Group::standard();
        grp.name = format!("brass_grp_{g}");
        grp.bus = g % 4;
        grp.envelope = make_ahdsr();
        grp.inserts = vec![Some(ir::Effect {
            kind: ir::EffectKind::Filter(ir::Filter {
                pass: ir::Pass::Low,
                hz: 450.0,
                stages: 1,
                ladder: None,
                damping: [1.3, 1.3, 1.3],
                gain: 1.0,
                octaves: 5.0,
                q_octaves: 0.0,
                band_2v1: false,
            }),
            bypass: false,
            output: 1.0,
            dry: 0.0,
        })];
        grp.lfos = vec![ir::Lfo {
            wave: ir::Wave::Sine,
            rate: ir::Rate::Hz(4.6),
            phase: 0.0,
            fade_ms: 120.0,
            clock: ir::Clock::Voice,
        }];
        grp.mods = vec![
            ir::Mod {
                name: "cc1_vol".into(),
                slot: 0,
                target: 0,
                bypass: false,
                route: ir::ModRoute::new(ir::Source::Controller(1), ir::ParamAddr::Volume, 0.85)
                    .law(ir::RouteLaw::Gain(ir::Curve::Decibels(24.0))),
            },
            ir::Mod {
                name: "cc1_cutoff".into(),
                slot: 1,
                target: 0,
                bypass: false,
                route: ir::ModRoute::new(
                    ir::Source::Controller(1),
                    ir::ParamAddr::FilterCutoff { insert: 0 },
                    0.85,
                ),
            },
            ir::Mod {
                name: "lfo_pitch".into(),
                slot: 2,
                target: 0,
                bypass: false,
                route: ir::ModRoute::new(ir::Source::Lfo(0), ir::ParamAddr::Pitch, 0.12).span(1.0),
            },
            ir::Mod {
                name: "pb_pitch".into(),
                slot: 3,
                target: 0,
                bypass: false,
                route: ir::ModRoute::new(ir::Source::PitchBend, ir::ParamAddr::Pitch, 1.0)
                    .span(2.0),
            },
        ];
        grp.refresh_mod_mask();
        groups.push(grp);
    }

    // 6 key-range bands × 4 mic layers = 24 groups; 48 keys (36..84) × 4 mics = 192 voices.
    let mut zones = Vec::with_capacity(24);
    for band in 0..6usize {
        let lo = 36 + (band as u8) * 8;
        let hi = lo + 7;
        for mic in 0..4usize {
            let mut z = Zone::new(regions[mic].clone(), lo + 4, RATE);
            z.keys = lo..=hi;
            z.group = (band * 4 + mic) as u32;
            z.pan = (mic as f32 / 3.0) * 1.2 - 0.6;
            z.gain = 0.05;
            z.crossfades = vec![Crossfade {
                control: Control::Cc(1),
                fade_in: Some((0, 64)),
                fade_out: None,
                law: ir::CrossfadeLaw::EqualPower,
            }];
            zones.push(z);
        }
    }

    let buses = vec![
        plain_bus(
            "Close",
            0.9,
            -0.1,
            vec![Some(stereo_eq_effect(1.0, 0.5, 1.0))],
        ),
        plain_bus(
            "Stage",
            0.8,
            0.0,
            vec![Some(stereo_eq_effect(0.5, -0.5, 0.5))],
        ),
        plain_bus(
            "Hall",
            0.7,
            0.1,
            vec![Some(stereo_eq_effect(-1.0, 0.0, -0.5))],
        ),
        plain_bus(
            "Far",
            0.6,
            0.0,
            vec![Some(stereo_eq_effect(-1.5, 0.0, -1.0))],
        ),
    ];

    let mut plan = Plan::new(zones, 256);
    plan.groups = groups;
    plan.buses = buses;
    plan.notes = 128;
    plan.queue = 512;
    plan.impulses = vec![Some(synthetic_ir_response(2.0))];
    plan.main = vec![
        Some(ir::Effect {
            kind: ir::EffectKind::Convolution { impulse: 0 },
            bypass: false,
            output: 0.35,
            dry: 0.85,
        }),
        Some(stereo_eq_effect(1.2, -0.8, 1.8)),
    ];

    let mut engine = Engine::new(Arc::new(plan), store.client(), RATE);

    run_benchmark(
        "Scenario 2: Afflatus Brass-like Sustain (192v, 24g, 4 buses + Conv)",
        "s2_afflatus",
        cfg,
        &mut engine,
        |block, now, events| {
            if block == 0 {
                events.push(cc_event(now, 1, 96));
                for (i, key) in (36u8..84u8).enumerate() {
                    events.push(note_on(now + (i as u64 % 32), key, 0.85));
                }
            } else {
                let phase = block as f32 * 0.04;
                let cc1 = (88.0 + 30.0 * phase.sin()).clamp(32.0, 124.0) as u8;
                events.push(cc_event(now, 1, cc1));
            }
        },
    )
}

/// Scenario 3: Conflux-like Heavy Wavetable + FX
/// 54 voices (18 keys × 3 layers: 2 warped+ModOsc wavetable layers + 1 sample layer),
/// per-voice LP4 + SallenKey filters, heavy LFO/Env mod on pos/warp/cutoff/gain,
/// Raum FDN + Choral + Phasis + Replika + Flair chain.
fn scenario_3_conflux_wavetable_fx(cfg: BenchConfig) -> BenchMetrics {
    let mut store = Store::new(StoreConfig::DEFAULT).expect("store");

    let wt_read_a = Read {
        position: 0.35,
        phase: 0.0,
        phase_random: 0.25,
        gain: 0.35,
        inharmonic: Inharmonic::OFF,
        modosc: ModOsc {
            kind: ModOscKind::Pm,
            amount: 0.42,
            tune: 0.58,
            tune_range: (0.25, 4.0),
            fm_hz: 450.0,
            wave: 2,
            unit: Unit::Semitones,
        },
        rate: RATE as f32,
        quality: Quality::High,
        warps: [
            Warp {
                shape: Shape::Sync,
                shaper: Shaper::Saturate,
                amount: 0.38,
            },
            Warp {
                shape: Shape::Skew {
                    reach: 0.8,
                    side: Side::Both,
                },
                shaper: Shaper::Fold,
                amount: 0.28,
            },
        ],
    };

    let wt_read_b = Read {
        position: 0.65,
        phase: 0.15,
        phase_random: 0.5,
        gain: 0.30,
        inharmonic: Inharmonic::OFF,
        modosc: ModOsc {
            kind: ModOscKind::Fm,
            amount: 0.35,
            tune: 0.66,
            tune_range: (0.25, 4.0),
            fm_hz: 600.0,
            wave: 0,
            unit: Unit::Ratio,
        },
        rate: RATE as f32,
        quality: Quality::High,
        warps: [
            Warp {
                shape: Shape::Mirror,
                shaper: Shaper::Window,
                amount: 0.45,
            },
            Warp {
                shape: Shape::CosineArcsine,
                shaper: Shaper::Off,
                amount: 0.30,
            },
        ],
    };

    let wt_region_a = build_wavetable_region(&mut store, "conflux_wt_a", wt_read_a);
    let wt_region_b = build_wavetable_region(&mut store, "conflux_wt_b", wt_read_b);
    let sample_region = looped_harmonic_region(&mut store, "conflux_sample", 220.0, 48_000);

    let make_conflux_group = |name: &str, wt: Option<Read>| {
        let mut grp = Group::standard();
        grp.name = name.to_owned();
        grp.envelope = make_ahdsr();
        grp.wavetable = wt;
        grp.inserts = vec![
            Some(ir::Effect {
                kind: ir::EffectKind::Filter(ir::Filter {
                    pass: ir::Pass::Low,
                    hz: 900.0,
                    stages: 2, // 4-pole LP4
                    ladder: None,
                    damping: [1.4, 0.85, 0.0],
                    gain: 1.0,
                    octaves: 5.0,
                    q_octaves: 1.5,
                    band_2v1: false,
                }),
                bypass: false,
                output: 1.0,
                dry: 0.0,
            }),
            Some(ir::Effect {
                kind: ir::EffectKind::Filter(ir::Filter {
                    pass: ir::Pass::Low,
                    hz: 1_800.0,
                    stages: 1,
                    ladder: Some(ir::Ladder::SallenKey {
                        morph: 0.85,
                        curve: [0.5, 0.5],
                    }),
                    damping: [1.1, 1.1, 1.1],
                    gain: 1.0,
                    octaves: 4.5,
                    q_octaves: 1.0,
                    band_2v1: false,
                }),
                bypass: false,
                output: 1.0,
                dry: 0.0,
            }),
        ];
        grp.lfos = vec![
            ir::Lfo {
                wave: ir::Wave::Sine,
                rate: ir::Rate::Hz(1.8),
                phase: 0.0,
                fade_ms: 0.0,
                clock: ir::Clock::Voice,
            },
            ir::Lfo {
                wave: ir::Wave::Triangle,
                rate: ir::Rate::Hz(3.7),
                phase: 0.25,
                fade_ms: 0.0,
                clock: ir::Clock::Voice,
            },
        ];
        grp.envelopes = vec![ir::Breakpoints {
            start: 0.0,
            points: vec![
                ir::Breakpoint {
                    ms: 35.0,
                    level: 1.0,
                    curve: 1.0,
                },
                ir::Breakpoint {
                    ms: 600.0,
                    level: 0.45,
                    curve: -1.5,
                },
                ir::Breakpoint {
                    ms: 400.0,
                    level: 0.0,
                    curve: -1.0,
                },
            ],
            sustain: Some(1),
            loop_from: None,
            stages: false,
        }];
        grp.mods = vec![
            ir::Mod {
                name: "lfo0_pos".into(),
                slot: 0,
                target: 0,
                bypass: false,
                route: ir::ModRoute::new(
                    ir::Source::Lfo(0),
                    ir::ParamAddr::Wavetable(ir::TableValue::Position),
                    0.35,
                ),
            },
            ir::Mod {
                name: "lfo1_warp".into(),
                slot: 1,
                target: 0,
                bypass: false,
                route: ir::ModRoute::new(
                    ir::Source::Lfo(1),
                    ir::ParamAddr::Wavetable(ir::TableValue::Warp(0)),
                    0.30,
                ),
            },
            ir::Mod {
                name: "env0_modamt".into(),
                slot: 2,
                target: 0,
                bypass: false,
                route: ir::ModRoute::new(
                    ir::Source::Envelope(0),
                    ir::ParamAddr::Wavetable(ir::TableValue::ModAmount),
                    0.25,
                ),
            },
            ir::Mod {
                name: "env0_lp4".into(),
                slot: 3,
                target: 0,
                bypass: false,
                route: ir::ModRoute::new(
                    ir::Source::Envelope(0),
                    ir::ParamAddr::FilterCutoff { insert: 0 },
                    0.65,
                ),
            },
            ir::Mod {
                name: "lfo0_sk".into(),
                slot: 4,
                target: 0,
                bypass: false,
                route: ir::ModRoute::new(
                    ir::Source::Lfo(0),
                    ir::ParamAddr::FilterCutoff { insert: 1 },
                    0.45,
                ),
            },
            ir::Mod {
                name: "lfo1_gain".into(),
                slot: 5,
                target: 0,
                bypass: false,
                route: ir::ModRoute::new(ir::Source::Lfo(1), ir::ParamAddr::Volume, 0.25)
                    .law(ir::RouteLaw::Gain(ir::Curve::Depth { power: 1 })),
            },
            ir::Mod {
                name: "cc1_cutoff".into(),
                slot: 6,
                target: 0,
                bypass: false,
                route: ir::ModRoute::new(
                    ir::Source::Controller(1),
                    ir::ParamAddr::FilterCutoff { insert: 0 },
                    0.50,
                ),
            },
        ];
        grp.refresh_mod_mask();
        grp
    };

    let groups = vec![
        make_conflux_group("wt_a", Some(wt_read_a)),
        make_conflux_group("wt_b", Some(wt_read_b)),
        make_conflux_group("sample_layer", None),
    ];

    let wt_rate = (440.0 * PERIOD) as u32;
    let mut z0 = Zone::new(wt_region_a, 69, wt_rate);
    z0.group = 0;
    z0.pan = -0.35;
    z0.gain = 0.08;

    let mut z1 = Zone::new(wt_region_b, 69, wt_rate);
    z1.group = 1;
    z1.pan = 0.35;
    z1.gain = 0.08;

    let mut z2 = Zone::new(sample_region, 60, RATE);
    z2.group = 2;
    z2.pan = 0.0;
    z2.gain = 0.06;

    let mut plan = Plan::new(vec![z0, z1, z2], 96);
    plan.groups = groups;
    plan.notes = 64;
    plan.queue = 512;

    // Conflux-like heavy master FX chain: Raum FDN + Choral + Phasis + Replika + Flair.
    let choral_fx = ir::Effect {
        kind: kfx::choral::choral([0.35, 0.55, 0.4, 0.45, 0.3, 0.5, 0.5, 0.0, 0.4, 0.0]),
        bypass: false,
        output: 1.0,
        dry: 0.0,
    };
    let phasis_fx = ir::Effect {
        kind: kfx::phasis::phasis([
            0.35, 0.55, 0.5, 0.45, 0.4, 0.35, 0.5, 0.3, 0.5, 0.5, 0.0, 0.4, 0.0,
        ]),
        bypass: false,
        output: 1.0,
        dry: 0.0,
    };
    let replika_fx = ir::Effect {
        kind: ir::EffectKind::Delay(kfx::delays::delay(0.38, 0.45, 0.65, 0.35, 0.0)),
        bypass: false,
        output: 0.35,
        dry: 0.85,
    };
    let flair_fx = ir::Effect {
        kind: kfx::flair::flair([
            0.4, 0.5, 0.45, 0.5, 0.35, 0.3, 0.4, 0.5, 0.5, 0.35, 0.4, 0.5, 0.0, 0.35, 0.0,
        ]),
        bypass: false,
        output: 1.0,
        dry: 0.0,
    };

    plan.main = vec![
        Some(choral_fx),
        Some(phasis_fx),
        Some(replika_fx),
        Some(flair_fx),
        Some(raum_fdn_effect()),
    ];

    let mut engine = Engine::new(Arc::new(plan), store.client(), RATE);

    run_benchmark(
        "Scenario 3: Conflux-like Wavetable + FX (54v, 2xWT+Sample, 2xFilt, 5xFX)",
        "s3_conflux",
        cfg,
        &mut engine,
        |block, now, events| {
            if block == 0 {
                events.push(cc_event(now, 1, 80));
                // 18 keys × 3 layers = 54 voices.
                let keys = [
                    48u8, 50, 52, 53, 55, 57, 59, 60, 62, 64, 65, 67, 69, 71, 72, 74, 76, 79,
                ];
                for (i, &key) in keys.iter().enumerate() {
                    events.push(note_on(now + (i as u64 * 4), key, 0.85));
                }
            } else {
                let phase = block as f32 * 0.08;
                let cc1 = (64.0 + 48.0 * phase.sin()).clamp(10.0, 120.0) as u8;
                events.push(cc_event(now, 1, cc1));
            }
        },
    )
}

/// Scenario 4: Note-On Burst & Voice Stealing Stress
/// Rapid 8-note chords (48 voices/burst) into a 128-voice pool + CC1 sweeps triggering
/// continuous voice steals & fades.
fn scenario_4_burst_and_steal_stress(cfg: BenchConfig) -> BenchMetrics {
    let mut store = Store::new(StoreConfig::DEFAULT).expect("store");
    let mut regions = Vec::with_capacity(6);
    for m in 0..6 {
        regions.push(looped_harmonic_region(
            &mut store,
            &format!("steal_layer_{m}"),
            196.0 + m as f64 * 9.0,
            48_000,
        ));
    }

    let mut groups = Vec::with_capacity(6);
    for g in 0..6 {
        let mut grp = Group::standard();
        grp.name = format!("steal_grp_{g}");
        grp.envelope = Ahdsr {
            attack: 240,
            hold: 0,
            decay: 2_400,
            sustain: 0.8,
            release: 9_600,
            ..Ahdsr::GATE
        };
        grp.inserts = vec![Some(ir::Effect {
            kind: ir::EffectKind::Filter(ir::Filter {
                pass: ir::Pass::Low,
                hz: 600.0,
                stages: 2,
                ladder: None,
                damping: [1.3, 0.9, 0.0],
                gain: 1.0,
                octaves: 5.0,
                q_octaves: 0.0,
                band_2v1: false,
            }),
            bypass: false,
            output: 1.0,
            dry: 0.0,
        })];
        grp.mods = vec![
            ir::Mod {
                name: "cc1_cutoff".into(),
                slot: 0,
                target: 0,
                bypass: false,
                route: ir::ModRoute::new(
                    ir::Source::Controller(1),
                    ir::ParamAddr::FilterCutoff { insert: 0 },
                    0.9,
                ),
            },
            ir::Mod {
                name: "vel_vol".into(),
                slot: 1,
                target: 0,
                bypass: false,
                route: ir::ModRoute::new(ir::Source::Velocity, ir::ParamAddr::Volume, 0.9)
                    .law(ir::RouteLaw::Gain(ir::Curve::Decibels(24.0))),
            },
        ];
        grp.refresh_mod_mask();
        groups.push(grp);
    }

    let mut zones = Vec::with_capacity(6);
    for (i, region) in regions.into_iter().enumerate() {
        let mut z = Zone::new(region, 60, RATE);
        z.group = i as u32;
        z.pan = (i as f32 / 5.0) * 1.4 - 0.7;
        z.gain = 0.05;
        zones.push(z);
    }

    let mut plan = Plan::new(zones, 128);
    plan.groups = groups;
    plan.notes = 128;
    plan.queue = 512;
    plan.steal.fade_ms = 10.0;
    plan.main = vec![Some(raum_fdn_effect())];

    let mut engine = Engine::new(Arc::new(plan), store.client(), RATE);

    run_benchmark(
        "Scenario 4: Note-On Burst & Voice Stealing Stress (128v cap, 48v/burst)",
        "s4_burst",
        cfg,
        &mut engine,
        |block, now, events| {
            // Rapid CC1 sweep every block.
            let cc1 = ((block * 7) % 128) as u8;
            events.push(cc_event(now, 1, cc1));

            // Fire an 8-note chord (48 new voices) every 4 blocks and release the previous chord
            // 2 blocks later, forcing steady voice stealing & fade-outs.
            let chord_id = (block / 4) % 4;
            let base = 42u8 + (chord_id as u8) * 7;
            if block % 4 == 0 {
                for n in 0..8u8 {
                    let key = base + n * 3;
                    events.push(note_on(
                        now + u64::from(n) * 16,
                        key,
                        0.75 + 0.02 * f64::from(n),
                    ));
                }
            } else if block % 4 == 2 {
                let prev_chord = (chord_id + 3) % 4;
                let prev_base = 42u8 + (prev_chord as u8) * 7;
                for n in 0..8u8 {
                    let key = prev_base + n * 3;
                    events.push(note_off(now + u64::from(n) * 16, key));
                }
            }
        },
    )
}

fn main() {
    let cfg = BenchConfig::from_env();
    let filter = std::env::var("KONTRA_BENCH_FILTER").ok();
    println!(
        "\nKONTRA Full-Engine Realistic Benchmark Suite (48 kHz, {} frames/block, {:.2} us budget, {} measured blocks, cold={}, stages={})\n",
        cfg.block,
        cfg.budget_us(),
        cfg.measured_blocks,
        cfg.cold,
        cfg.stage_timing,
    );

    type ScenarioFn = fn(BenchConfig) -> BenchMetrics;
    let scenarios: [(&str, ScenarioFn); 4] = [
        ("s1_aeria", scenario_1_aeria_multi_mic),
        ("s2_afflatus", scenario_2_afflatus_brass),
        ("s3_conflux", scenario_3_conflux_wavetable_fx),
        ("s4_burst", scenario_4_burst_and_steal_stress),
    ];

    for (slug, run) in scenarios {
        if filter.as_deref().is_some_and(|f| !slug.contains(f)) {
            continue;
        }
        let r = run(cfg);
        r.print();
        assert!(
            r.peak_amp > 1e-4,
            "{}: expected audible non-silent output, got peak_amp={}",
            r.name,
            r.peak_amp
        );
    }
}
