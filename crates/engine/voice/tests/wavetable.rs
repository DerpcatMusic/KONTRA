//! Wavetable synthesis: morphing, AVX2/scalar parity, warp/shaper/ModOsc stability,
//! span-boundary click audits, Kontakt 8.13.1 quality benchmarks, and gliding block invariance.
#![allow(
    clippy::expect_used,
    clippy::unwrap_used,
    clippy::indexing_slicing,
    reason = "integration tests assert loudly on fixture setup"
)]

mod common;

use std::f64::consts::TAU;
use std::sync::Arc;

use common::{FMT, RATE, make_i16_sine_sample, render, start};
use kontra_dsp_core::simd::{wavetable::wavetable_fast_const_simd, wavetable_fast_const};
use kontra_stream::{BlobKey, MemSource, Store, StoreConfig, StreamClient};
use kontra_voice::{
    Ahdsr, FadeCurve, FadeTarget, Inharmonic, Lag, Loop, ModOsc, ModOscKind, PERIOD, Quality, Read,
    Region, SIZE, Scratch, Shape, Shaper, Side, Table, Unit, Voice, VoiceStart, Warp,
};

const SPAN: usize = 64;

/// Two cycles, a sine then its negation: a table voice plays the sine's
/// frequency for any sample length, and a position halfway cancels them.
#[test]
fn a_table_plays_its_cycle_at_the_step_and_morphs_by_position() {
    use kontra_voice::{CYCLE, LEVELS, PERIOD, Read, Table, Warp};
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    let client = store.client();
    let frames = 2 * CYCLE;
    let bytes = (0..frames)
        .flat_map(|n| {
            let sine = (std::f32::consts::TAU * (n % CYCLE) as f32 / CYCLE as f32).sin();
            if n < CYCLE { sine } else { -sine }.to_le_bytes()
        })
        .collect();
    let key = BlobKey {
        file: "table".into(),
        offset: 0,
        fmt: FMT,
    };
    let sample = store
        .load(
            &key,
            Arc::new(MemSource::new(FMT, bytes)),
            frames,
            std::slice::from_ref(&(0..frames)),
        )
        .unwrap();
    // Each cycle's every level is the one cycle.
    let data: Arc<[i16]> = (0..frames)
        .map(|n| {
            let sine = (std::f32::consts::TAU * (n % CYCLE) as f32 / CYCLE as f32).sin();
            (if n < CYCLE { sine } else { -sine } * 32767.0) as i16
        })
        .collect();
    let spans: Arc<[(u32, u32)]> = (0..2 * LEVELS)
        .map(|i| (if i < LEVELS { 0 } else { CYCLE as u32 }, CYCLE as u32))
        .collect();
    let play = |position| {
        let read = Read {
            position,
            phase: 0.0,
            phase_random: 0.0,
            gain: 1.0,
            inharmonic: kontra_voice::Inharmonic::OFF,
            modosc: kontra_voice::ModOsc::OFF,
            rate: 48_000.0,
            // MEDIUM reads the table as it is: HIGH filters and delays it.
            quality: kontra_voice::Quality::Medium,
            warps: [Warp::OFF; 2],
        };
        let region = Region {
            mix: None,
            table: Table::new((Arc::clone(&data), 1.0 / 32767.0), Arc::clone(&spans), read)
                .map(Arc::new),
            sample: Arc::clone(&sample),
            start: 0,
            end: frames,
            loops: Default::default(),
            reverse: false,
        };
        let mut voice = Voice::allocate();
        // 480 Hz at 48 kHz: a cycle each 100 frames.
        voice.start(start(region, PERIOD / 100.0, Ahdsr::GATE));
        render(&mut voice, &client, 10_000)
    };
    let first = play(0.0);
    for (n, v) in first.iter().enumerate() {
        let want = (std::f32::consts::TAU * n as f32 / 100.0).sin();
        assert!((v - want).abs() < 1e-3, "frame {n}: {v} vs {want}");
    }
    assert!(play(0.5).iter().all(|v| v.abs() < 1e-6));
    assert!(
        (play(1.0)[25] + 1.0).abs() < 1e-3,
        "the second cycle is the negated sine"
    );
}

fn make_multicycle_table(cycles: usize, read: Read) -> Table {
    let mut data = Vec::new();
    let mut quad = Vec::new();
    let mut spans = Vec::new();
    for c in 0..cycles {
        let mix = if cycles > 1 {
            c as f64 / (cycles - 1) as f64
        } else {
            0.0
        };
        for &len in &SIZE {
            let first = data.len() as u32;
            for i in 0..len {
                let ph = f64::from(i) / f64::from(len);
                // Smooth multi-harmonic cycle that morphs cleanly across cycles.
                let s = (1.0 - 0.5 * mix) * (TAU * ph).sin()
                    + 0.4 * mix * (TAU * 2.0 * ph).sin()
                    + 0.25 * (1.0 - mix) * (TAU * 3.0 * ph).cos();
                let q = (1.0 - 0.5 * mix) * (TAU * ph).cos() + 0.4 * mix * (TAU * 2.0 * ph).cos()
                    - 0.25 * (1.0 - mix) * (TAU * 3.0 * ph).sin();
                data.push((s * 18_000.0).round() as i16);
                quad.push((q * 18_000.0).round() as i16);
            }
            spans.push((first, len));
        }
    }
    let mut table = Table::new((data.into(), 1.0 / 32_768.0), spans.into(), read)
        .expect("valid multi-cycle wavetable");
    table.quad = Some(quad.into());
    table
}

fn start_wt_voice(read: Read, cycles: usize, freq_hz: f64) -> (Voice, Scratch, StreamClient) {
    let (sample, client) = make_i16_sine_sample(256, 220.0);
    let table = make_multicycle_table(cycles, read);
    let region = Region {
        sample,
        start: 0,
        end: 256,
        loops: None,
        mix: None,
        table: Some(Arc::new(table)),
        reverse: false,
    };
    let mut voice = Voice::allocate();
    voice.set_sample_rate(RATE);
    let step = PERIOD * freq_hz / f64::from(RATE);
    voice.start(VoiceStart {
        region,
        loop_shift: [0.0; 2],
        mix: None,
        read: Some(read),
        oscillator: None,
        granular: None,
        step,
        gain: [[1.0, 0.0], [0.0, 1.0]],
        lag: [Lag::NONE; 4],
        envelope: Ahdsr::GATE,
        fade: None,
        speed: 1.0,
    });
    (voice, Scratch::allocate(), client)
}

fn default_read() -> Read {
    Read {
        position: 0.0,
        phase: 0.0,
        phase_random: 0.0,
        gain: 0.85,
        inharmonic: Inharmonic::OFF,
        modosc: ModOsc::OFF,
        rate: RATE as f32,
        quality: Quality::High,
        warps: [Warp::OFF; 2],
    }
}

/// Checks that boundary deltas (`n % SPAN == 0`) do not spike above interior
/// sample-to-sample deltas.
#[allow(
    clippy::indexing_slicing,
    reason = "indexes fixed-size arrays or span-bounded buffers in a hot loop"
)]
fn assert_no_span_boundary_clicks(label: &str, samples: &[f32], warmup: usize) {
    let mut max_interior = 0.0f32;
    let mut max_boundary = 0.0f32;
    let mut worst_boundary_idx = 0usize;
    for i in (warmup.max(1))..samples.len() {
        assert!(
            samples[i].is_finite(),
            "{label}: non-finite sample at frame {i}"
        );
        let d = (samples[i] - samples[i - 1]).abs();
        if i % SPAN == 0 {
            if d > max_boundary {
                max_boundary = d;
                worst_boundary_idx = i;
            }
        } else {
            max_interior = max_interior.max(d);
        }
    }
    // Allow small headroom over interior slope (25% + 5e-3) for normal harmonic curvature.
    let limit = max_interior * 1.25 + 5e-3;
    assert!(
        max_boundary <= limit,
        "{label}: span boundary click at frame {worst_boundary_idx}: \
         boundary delta {max_boundary:.5} > limit {limit:.5} (max interior {max_interior:.5})"
    );
}

#[test]
fn wavetable_avx2_matches_scalar_exact_parity() {
    let make_cycle = |len: usize, harm: f32| -> Vec<i16> {
        (0..len)
            .map(|i| {
                let ph = std::f32::consts::TAU * i as f32 / len as f32;
                (((ph).sin() + 0.35 * (harm * ph).cos()) * 20_000.0) as i16
            })
            .collect()
    };
    let s00 = make_cycle(256, 2.0);
    let s01 = make_cycle(128, 2.0);
    let s10 = make_cycle(256, 3.0);
    let s11 = make_cycle(128, 3.0);

    let firs: [Option<(f32, f32)>; 3] = [
        None,
        Some((0.120_806, -0.010_462)), // High
        Some((0.137_987, -0.036_672)), // Best
    ];
    for &morph in &[0.0f32, 0.37, 0.9999] {
        for &blend in &[0.0f32, 0.42, 1.0] {
            for &fir in &firs {
                for &start_p in &[0.0f64, 0.123, 0.999_999_999_999_999, 0.996] {
                    for &len in &[7usize, 64, 259] {
                        let mut out_simd = vec![[0.0f32; 2]; len];
                        let mut out_ref = vec![[0.0f32; 2]; len];
                        let mut tail_s = [0.1, -0.05, 0.02, -0.01];
                        let mut tail_r = tail_s;
                        let mut last_s = 0.0f32;
                        let mut last_r = 0.0f32;
                        wavetable_fast_const_simd(
                            &s00,
                            &s01,
                            &s10,
                            &s11,
                            morph,
                            blend,
                            false,
                            start_p,
                            0.0173,
                            1.0 / 32_768.0,
                            fir,
                            &mut tail_s,
                            &mut last_s,
                            &mut out_simd,
                        );
                        wavetable_fast_const(
                            &s00,
                            &s01,
                            &s10,
                            &s11,
                            morph,
                            blend,
                            false,
                            start_p,
                            0.0173,
                            1.0 / 32_768.0,
                            fir,
                            &mut tail_r,
                            &mut last_r,
                            &mut out_ref,
                        );
                        let worst = out_simd
                            .iter()
                            .flatten()
                            .zip(out_ref.iter().flatten())
                            .map(|(a, b)| (a - b).abs())
                            .fold(0.0f32, f32::max);
                        assert!(
                            worst < 1e-5,
                            "SIMD/scalar mismatch {worst:e} (morph={morph}, blend={blend}, start_p={start_p}, len={len})"
                        );
                        assert!((last_s - last_r).abs() < 1e-5);
                        for (a, b) in tail_s.iter().zip(tail_r.iter()) {
                            assert!((a - b).abs() < 1e-5);
                        }
                    }
                }
            }
        }
    }
}

#[test]
fn wavetable_all_modes_finite_and_bounded() {
    let shapes = [
        Shape::Off,
        Shape::Sync,
        Shape::Cosine,
        Shape::Arcsine,
        Shape::CosineArcsine,
        Shape::Pulse,
        Shape::Skew {
            reach: 0.95,
            side: Side::Both,
        },
        Shape::Flip,
        Shape::Mirror,
        Shape::Quantize,
        Shape::Seesaw,
        Shape::Exp,
        Shape::Log,
        Shape::LogExp,
        Shape::Bend { side: Side::Both },
    ];
    let shapers = [
        Shaper::Off,
        Shaper::Edges,
        Shaper::Window,
        Shaper::Saturate,
        Shaper::Fold,
        Shaper::Blinds(4),
        Shaper::Arch,
        Shaper::Peak,
        Shaper::Fall,
        Shaper::Wrap,
    ];
    let mod_kinds = [
        ModOscKind::Off,
        ModOscKind::Fm,
        ModOscKind::FmBy,
        ModOscKind::FmFeedback,
        ModOscKind::Pm,
        ModOscKind::PmPost,
        ModOscKind::PmFeedback,
        ModOscKind::Ring,
        ModOscKind::Mix,
        ModOscKind::Blend,
    ];
    let qualities = [Quality::Lofi, Quality::Medium, Quality::High, Quality::Best];

    for &shape in &shapes {
        for &shaper in &shapers {
            let read = Read {
                warps: [
                    Warp {
                        shape,
                        shaper,
                        amount: 0.85,
                    },
                    Warp {
                        shape: Shape::Arcsine,
                        shaper: Shaper::Off,
                        amount: 0.6,
                    },
                ],
                ..default_read()
            };
            let (mut voice, mut scratch, client) = start_wt_voice(read, 4, 220.0);
            let mut out = [[0.0f32; 2]; SPAN];
            voice.render(&mut scratch, &client, 0, &mut out);
            assert!(
                out.iter()
                    .flatten()
                    .all(|v| v.is_finite() && v.abs() < 10.0),
                "non-finite or exploded output for {shape:?} + {shaper:?}"
            );
        }
    }
    for &kind in &mod_kinds {
        for &quality in &qualities {
            let read = Read {
                quality,
                modosc: ModOsc {
                    kind,
                    amount: 0.6,
                    tune: 0.62,
                    tune_range: (0.25, 4.0),
                    fm_hz: 1500.0,
                    wave: 2,
                    unit: Unit::Semitones,
                },
                ..default_read()
            };
            let (mut voice, mut scratch, client) = start_wt_voice(read, 4, 220.0);
            let mut out = [[0.0f32; 2]; SPAN];
            voice.render(&mut scratch, &client, 0, &mut out);
            assert!(
                out.iter()
                    .flatten()
                    .all(|v| v.is_finite() && v.abs() < 10.0),
                "non-finite or exploded output for {kind:?} + {quality:?}"
            );
        }
    }
}

#[test]
fn modulated_position_has_zero_span_boundary_clicks() {
    let mut read = default_read();
    let (mut voice, mut scratch, client) = start_wt_voice(read, 8, 220.0);
    let mut mono = Vec::with_capacity(SPAN * 40);
    for span in 0..40usize {
        read.position = (span as f32 / 39.0).clamp(0.0, 1.0);
        voice.set_read(read);
        let mut out = [[0.0f32; 2]; SPAN];
        voice.render(&mut scratch, &client, (span * SPAN) as u64, &mut out);
        mono.extend(out.iter().map(|f| f[0]));
    }
    assert_no_span_boundary_clicks("modulated_position", &mono, SPAN);
}

#[test]
fn modulated_warps_and_formant_have_zero_span_boundary_clicks() {
    let cases = [
        (
            "bend_both",
            Warp {
                shape: Shape::Bend { side: Side::Both },
                shaper: Shaper::Off,
                amount: 0.0,
            },
        ),
        (
            "skew_both",
            Warp {
                shape: Shape::Skew {
                    reach: 0.9,
                    side: Side::Both,
                },
                shaper: Shaper::Off,
                amount: 0.0,
            },
        ),
        (
            "cosine_arcsine",
            Warp {
                shape: Shape::CosineArcsine,
                shaper: Shaper::Off,
                amount: 0.0,
            },
        ),
        (
            "sync_window",
            Warp {
                shape: Shape::Sync,
                shaper: Shaper::Window,
                amount: 0.0,
            },
        ),
        (
            "exp_saturate",
            Warp {
                shape: Shape::Exp,
                shaper: Shaper::Saturate,
                amount: 0.0,
            },
        ),
        (
            "logexp_fold",
            Warp {
                shape: Shape::LogExp,
                shaper: Shaper::Fold,
                amount: 0.0,
            },
        ),
    ];
    for (name, base_warp) in cases {
        let mut read = Read {
            warps: [base_warp, Warp::OFF],
            ..default_read()
        };
        let (mut voice, mut scratch, client) = start_wt_voice(read, 4, 220.0);
        let mut mono = Vec::with_capacity(SPAN * 40);
        for span in 0..40usize {
            let phase = span as f32 / 39.0;
            read.warps[0].amount =
                0.05 + 0.85 * (0.5 - 0.5 * (std::f32::consts::TAU * phase).cos());
            voice.set_read(read);
            let mut out = [[0.0f32; 2]; SPAN];
            voice.render(&mut scratch, &client, (span * SPAN) as u64, &mut out);
            mono.extend(out.iter().map(|f| f[0]));
        }
        assert_no_span_boundary_clicks(name, &mono, SPAN);
    }
}

#[test]
fn modulated_modosc_and_phase_and_gain_have_zero_span_boundary_clicks() {
    for &kind in &[
        ModOscKind::Pm,
        ModOscKind::PmPost,
        ModOscKind::PmFeedback,
        ModOscKind::Fm,
        ModOscKind::Ring,
        ModOscKind::Mix,
        ModOscKind::Blend,
    ] {
        let mut read = Read {
            modosc: ModOsc {
                kind,
                amount: 0.0,
                tune: 0.5,
                tune_range: (0.5, 2.0),
                fm_hz: 800.0,
                wave: 0,
                unit: Unit::Semitones,
            },
            ..default_read()
        };
        let (mut voice, mut scratch, client) = start_wt_voice(read, 4, 220.0);
        let mut mono = Vec::with_capacity(SPAN * 40);
        for span in 0..40usize {
            let t = span as f32 / 39.0;
            read.modosc.amount = 0.7 * (0.5 - 0.5 * (std::f32::consts::TAU * t).cos());
            read.modosc.tune = 0.4 + 0.2 * t;
            read.phase = 0.35 * t;
            read.gain = 0.4 + 0.5 * t;
            voice.set_read(read);
            let step0 = PERIOD * (220.0 + 40.0 * t as f64) / f64::from(RATE);
            let step1 = PERIOD * (220.0 + 40.0 * ((span + 1) as f64 / 39.0)) / f64::from(RATE);
            voice.set_step_ramp(step0, step1, SPAN as u32);
            voice.set_gain([[0.6 + 0.4 * t, 0.0], [0.0, 0.6 + 0.4 * t]]);
            let mut out = [[0.0f32; 2]; SPAN];
            voice.render(&mut scratch, &client, (span * SPAN) as u64, &mut out);
            mono.extend(out.iter().map(|f| f[0]));
        }
        assert_no_span_boundary_clicks(&format!("modosc_{kind:?}"), &mono, SPAN);
    }
}

#[test]
fn modulated_inharmonic_stretch_deep_in_note_has_zero_phase_click() {
    let mut read = Read {
        inharmonic: Inharmonic {
            on: true,
            amount: 0.5,
            range: (0.5, 2.0),
        },
        ..default_read()
    };
    let (mut voice, mut scratch, client) = start_wt_voice(read, 4, 220.0);
    let mut out = [[0.0f32; 2]; SPAN];
    // Advance 1 second (750 spans) so cursor is large (~220 cycles).
    for span in 0..750usize {
        voice.render(&mut scratch, &client, (span * SPAN) as u64, &mut out);
    }
    let mut mono = Vec::with_capacity(SPAN * 40);
    for span in 0..40usize {
        let t = span as f32 / 39.0;
        read.inharmonic.amount = 0.5 + 0.25 * (std::f32::consts::TAU * t).sin();
        voice.set_read(read);
        let mut buf = [[0.0f32; 2]; SPAN];
        voice.render(
            &mut scratch,
            &client,
            ((750 + span) * SPAN) as u64,
            &mut buf,
        );
        mono.extend(buf.iter().map(|f| f[0]));
    }
    assert_no_span_boundary_clicks("inharmonic_stretch_deep", &mono, SPAN);
}

#[test]
fn loop_crossfades_and_mid_note_steals_are_click_free() {
    // 1. Forward loop crossfade on a continuous sine wave whose loop length is
    //    NOT an integer multiple of the period (so without crossfade it would click).
    let (sample, client) = make_i16_sine_sample(8192, 137.5);
    let region = Region {
        sample,
        start: 0,
        end: 8192,
        loops: Region::pack_loops([Loop {
            start: 1000,
            end: 3000,
            crossfade: 512,
            count: 0,
            alternating: false,
            until_release: false,
            tune_ratio: 1.0,
        }]),
        mix: None,
        table: None,
        reverse: false,
    };
    let mut voice = Voice::allocate();
    voice.set_sample_rate(RATE);
    voice.start(VoiceStart {
        region,
        loop_shift: [0.0; 2],
        mix: None,
        read: None,
        oscillator: None,
        granular: None,
        step: 1.0,
        gain: [[1.0, 0.0], [0.0, 1.0]],
        lag: [Lag::NONE; 4],
        envelope: Ahdsr::GATE,
        fade: None,
        speed: 1.0,
    });
    let mut scratch = Scratch::allocate();
    let mut rendered = vec![[0.0f32; 2]; 6000];
    voice.render(&mut scratch, &client, 0, &mut rendered);
    let max_step = rendered
        .windows(2)
        .map(|w| (w[1][0] - w[0][0]).abs())
        .fold(0.0f32, f32::max);
    assert!(
        max_step < 0.05,
        "loop crossfade produced click: max sample delta {max_step:.4}"
    );

    // 2. Mid-note voice steal with QuarterSine & HalfCosine & Linear fades.
    for curve in [
        FadeCurve::Linear,
        FadeCurve::QuarterSine,
        FadeCurve::HalfCosine,
    ] {
        let read = default_read();
        let (mut v, mut sc, cl) = start_wt_voice(read, 4, 220.0);
        let mut mono = Vec::with_capacity(SPAN * 12);
        for span in 0..12usize {
            if span == 4 {
                v.fade_along(FadeTarget::End, 256, curve);
            }
            let mut buf = [[0.0f32; 2]; SPAN];
            v.render(&mut sc, &cl, (span * SPAN) as u64, &mut buf);
            mono.extend(buf.iter().map(|f| f[0]));
        }
        assert!(
            !v.is_active(),
            "stolen voice should finish after 256-frame fade"
        );
        assert_no_span_boundary_clicks(&format!("steal_{curve:?}"), &mono, SPAN);
    }
}

mod kontakt_quality {
    use std::sync::Arc;

    use crate::common::FMT;
    use kontra_stream::{BlobKey, MemSource, Store, StoreConfig};
    use kontra_voice::{
        Ahdsr, CYCLE, LEVELS, PERIOD, Quality, Read, Region, SIZE, Scratch, TOP, Table, Voice,
        VoiceStart, Warp,
    };

    const RATE: f64 = 48_000.0;
    const N: usize = 4096;

    /// What a read prints: harmonic gains against the ideal 1/h (dB) and the alias floor (dB under h1).
    struct Heard {
        gains: Vec<(usize, f64)>,
        alias: f64,
    }

    /// A voice reading the sawtooth table at `step` a frame, and its store.
    fn saw(quality: Quality, step: f64) -> (Store, Voice) {
        let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
        let frames = CYCLE;
        let sample = store
            .load(
                &BlobKey {
                    file: "saw".into(),
                    offset: 0,
                    fmt: FMT,
                },
                Arc::new(MemSource::new(FMT, vec![0; frames as usize * 4])),
                frames,
                std::slice::from_ref(&(0..frames)),
            )
            .unwrap();
        let mut data = Vec::new();
        let mut spans = Vec::new();
        for (&top, &size) in TOP.iter().zip(&SIZE) {
            spans.push((data.len() as u32, size));
            let harmonics = (top as usize / 2).min(1023);
            for n in 0..size as usize {
                let x = std::f64::consts::TAU * n as f64 / f64::from(size);
                data.push(
                    (1..=harmonics)
                        .map(|h| (h as f64 * x).sin() / h as f64)
                        .sum::<f64>()
                        * 0.4,
                );
            }
        }
        assert_eq!(spans.len(), LEVELS);
        let peak = data.iter().fold(0.0f64, |m, x| m.max(x.abs()));
        let steps: Arc<[i16]> = data
            .iter()
            .map(|x| (x / peak * 32767.0).round() as i16)
            .collect();
        let read = Read {
            position: 0.0,
            phase: 0.0,
            phase_random: 0.0,
            gain: 1.0,
            inharmonic: kontra_voice::Inharmonic::OFF,
            modosc: kontra_voice::ModOsc::OFF,
            rate: RATE as f32,
            quality,
            warps: [Warp::OFF; 2],
        };
        let region = Region {
            mix: None,
            table: Table::new((steps, (peak / 32767.0) as f32), spans.into(), read).map(Arc::new),
            sample,
            start: 0,
            end: frames,
            loops: Default::default(),
            reverse: false,
        };
        let mut voice = Voice::allocate();
        voice.start(VoiceStart {
            speed: 1.0,
            region,
            loop_shift: [0.0; 2],
            mix: None,
            read: None,
            oscillator: None,
            granular: None,
            step,
            gain: [[1.0, 0.0], [0.0, 1.0]],
            lag: [kontra_voice::Lag::NONE; kontra_voice::LAGS],
            envelope: Ahdsr::GATE,
            fade: None,
        });
        (store, voice)
    }

    fn play(quality: Quality, key: i32) -> Heard {
        let f0 = 261.6256 * 2f64.powf(f64::from(key - 60) / 12.0);
        let (store, mut voice) = saw(quality, PERIOD * f0 / RATE);
        let client = store.client();
        let mut out = vec![[0.0f32; 2]; 8192 + N];
        for (i, block) in out.chunks_mut(128).enumerate() {
            voice.render(&mut Scratch::allocate(), &client, (i * 128) as u64, block);
        }
        let x: Vec<f64> = out[8192..]
            .iter()
            .enumerate()
            .map(|(n, f)| {
                let w = 0.5 - 0.5 * (std::f64::consts::TAU * n as f64 / N as f64).cos();
                f64::from(f[0]) * w
            })
            .collect();
        let bins = (20_000.0 / RATE * N as f64) as usize;
        let power: Vec<f64> = (0..=bins)
            .map(|b| {
                let (mut re, mut im) = (0.0, 0.0);
                for (n, v) in x.iter().enumerate() {
                    let a = std::f64::consts::TAU * (b * n % N) as f64 / N as f64;
                    re += v * a.cos();
                    im -= v * a.sin();
                }
                re * re + im * im
            })
            .collect();
        let at = |f: f64| (f / RATE * N as f64).round() as usize;
        let band = |h: usize| {
            (at(h as f64 * f0).saturating_sub(2)..=at(h as f64 * f0) + 2).filter(|&b| b <= bins)
        };
        let h1: f64 = band(1).map(|b| power[b]).sum();
        let mut on = vec![false; bins + 1];
        let mut gains = Vec::new();
        for h in 1..=(20_000.0 / f0) as usize {
            let p: f64 = band(h).map(|b| power[b]).sum();
            band(h).for_each(|b| on[b] = true);
            if [2, 4, 8, 16, 32].contains(&h) {
                gains.push((h, 10.0 * (p / h1 * (h * h) as f64 + 1e-20).log10()));
            }
        }
        let off: f64 = (5..=bins).filter(|&b| !on[b]).map(|b| power[b]).sum();
        Heard {
            gains,
            alias: 10.0 * (off / h1 + 1e-20).log10(),
        }
    }

    /// Kontakt 8.13.1's numbers, per key 60 / 84 / 96: the alias floor (dB under h1), and the gain (dB) at 8.4 and
    /// 16.7 kHz (harmonic 32 / 8 / 4 and none / 16 / 8).
    #[test]
    fn the_quality_settings_sound_as_kontakts_do() {
        let keys = [60, 84, 96];
        let alias_of = |h: &Heard| h.alias;
        let gain_at = |h: &Heard, n: usize| h.gains.iter().find(|g| g.0 == n).map(|g| g.1);
        // LOFI: aliases 5..13 dB more than the others (Kontakt -29.7 / -24.3 / -21.5).
        for (key, want) in keys.iter().zip([-29.7, -24.3, -21.5]) {
            let a = alias_of(&play(Quality::Lofi, *key));
            assert!(
                (a - want).abs() < 3.0,
                "LOFI key {key}: alias {a:.1}, Kontakt {want}"
            );
        }
        // MEDIUM: flat to the top, the leakage floor (-34.0 / -34.2 / -33.4).
        for key in keys {
            let h = play(Quality::Medium, key);
            assert!(h.gains.iter().all(|g| g.1.abs() < 0.5), "MEDIUM key {key}");
            assert!(
                (alias_of(&h) + 34.0).abs() < 1.0,
                "MEDIUM key {key}: {:.1}",
                alias_of(&h)
            );
        }
        // HIGH and BEST: the same droop at the same frequency whatever the note.
        for (q, mid, top) in [(Quality::High, -0.9, -3.8), (Quality::Best, -0.3, -3.6)] {
            for key in keys {
                let h = play(q, key);
                let (m, t) = match key {
                    60 => (gain_at(&h, 32), None),
                    84 => (gain_at(&h, 8), gain_at(&h, 16)),
                    _ => (gain_at(&h, 4), gain_at(&h, 8)),
                };
                assert!(
                    (m.unwrap() - mid).abs() < 0.4,
                    "{q:?} key {key}: 8.4 kHz {m:?}, Kontakt {mid}"
                );
                if let Some(t) = t {
                    assert!(
                        (t - top).abs() < 0.4,
                        "{q:?} key {key}: 16.7 kHz {t}, Kontakt {top}"
                    );
                }
            }
        }
    }

    /// A gliding table voice moves its pitch every frame: the same sound at any
    /// block size (the read takes each frame's ramped cursor).
    #[test]
    fn a_gliding_table_sounds_the_same_at_any_block_size() {
        let run = |block: usize| {
            let step = PERIOD * 261.6256 / RATE;
            let (store, mut voice) = saw(Quality::default(), step);
            let client = store.client();
            voice.set_step_ramp(step, step * 2.0, 4096);
            let mut out = vec![[0.0f32; 2]; 4096];
            for (i, chunk) in out.chunks_mut(block).enumerate() {
                voice.render(&mut Scratch::allocate(), &client, (i * block) as u64, chunk);
            }
            out
        };
        let (a, b) = (run(512), run(37));
        let worst = a
            .iter()
            .zip(&b)
            .map(|(x, y)| (x[0] - y[0]).abs())
            .fold(0.0f32, f32::max);
        // The level (mip) is picked per chunk, so blocks differ by ~0.016; a
        // chunk read at one pitch with a phase jump after it is off by ~0.4.
        assert!(worst < 0.05, "{worst}");
    }
}
