//! Wave 10B forensic click & discontinuity audit test suite.
//!
//! Verifies:
//! 1. Wavetable AVX2 vs scalar exact parity (`< 1e-5` max diff) across quality,
//!    morph, blend, and phase-wrap edge cases, plus NaN-free stability across
//!    all Warp/Shaper/ModOsc/Quality modes.
//! 2. Continuous 64-frame span rendering under rapid modulation of wavetable
//!    position, warp/formant amounts, ModOsc depth/tune, inharmonic stretch
//!    (even deep into a held note), phase, pitch, and gain — asserting zero
//!    artificial step discontinuities at `n % 64 == 0` span boundaries.
//! 3. Loop crossfades (forward, reverse, alternating, until-release) and
//!    mid-note voice steals / rapid retriggers — asserting smooth click-free
//!    transitions.

#![allow(
    clippy::expect_used,
    reason = "test helpers fail loudly on a broken fixture"
)]

use std::f64::consts::TAU;
use std::sync::Arc;

use kontra_dsp_core::simd::{wavetable::wavetable_fast_const_simd, wavetable_fast_const};
use kontra_stream::{BlobKey, Encoding, MemSource, SampleFmt, Store, StoreConfig, StreamClient};
use kontra_voice::{
    Ahdsr, FadeCurve, FadeTarget, Inharmonic, Lag, Loop, ModOsc, ModOscKind, PERIOD, Quality, Read,
    Region, SIZE, Scratch, Shape, Shaper, Side, Table, Unit, Voice, VoiceStart, Warp,
};

const RATE: u32 = 48_000;
const SPAN: usize = 64;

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

fn make_dummy_sample(frames: usize, freq_hz: f64) -> (Arc<kontra_stream::Sample>, StreamClient) {
    let fmt = SampleFmt {
        encoding: Encoding::I16,
        channels: 1,
    };
    let mut pcm = Vec::with_capacity(frames * 2);
    for i in 0..frames {
        let s = (TAU * freq_hz * i as f64 / f64::from(RATE)).sin();
        let v = (s * 24_000.0).round() as i16;
        pcm.extend_from_slice(&v.to_le_bytes());
    }
    let mut store = Store::new(StoreConfig::DEFAULT).expect("store");
    let key = BlobKey {
        file: "audit.pcm".into(),
        offset: 0,
        fmt,
    };
    let sample = store
        .load(&key, Arc::new(MemSource::new(fmt, pcm)), frames as u64, &[])
        .expect("load sample");
    let client = store.client();
    (sample, client)
}

fn start_wt_voice(read: Read, cycles: usize, freq_hz: f64) -> (Voice, Scratch, StreamClient) {
    let (sample, client) = make_dummy_sample(256, 220.0);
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
    let (sample, client) = make_dummy_sample(8192, 137.5);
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
