//! Sampler source modes: granular clouds, time-stretching, Beat Machine,
//! Time Machine 1/2/Pro, Tone Machine, S1200/MP60, and 192 kHz scaling & anti-aliasing.
#![allow(
    clippy::expect_used,
    clippy::unwrap_used,
    clippy::indexing_slicing,
    reason = "integration tests assert loudly on fixture setup"
)]

use std::f64::consts::TAU;

use crate::common::{
    RATE, band_power, gate_env, goertzel_power, make_region, ramp_region, region_fn, render,
    render_voice, sine_region, start,
};
use kontra_stream::{Decoded, Store, StoreConfig};
use kontra_voice::{
    Ahdsr, BeatMachineSpec, BeatSlice, GrainEnvelope, Granular, GranularMode, GranularSpec, Loop,
    MAX_GRAINS, OSC_PERIOD, OscWave, Oscillator, Region, Scratch, SourceModeSpec, SynthCore,
    SynthKind, TimeMachine1Spec, TimeMachine2Spec, TimeMachineProSpec, ToneMachineSpec,
    VintageDacSpec, VintageModel, Voice, VoiceStart,
};

fn granular_region(
    store: &mut Store,
    name: &str,
    frame: impl Fn(u64) -> f32,
) -> std::io::Result<Region> {
    region_fn(store, name, 2 * u64::from(RATE), 2 * u64::from(RATE), frame)
}

/// A stretching voice plays the sample at its pitch (a ramp keeps its slope
/// from the first frame) while its length follows the speed.
#[test]
fn a_stretching_voice_keeps_its_pitch_and_takes_its_speeds_time() {
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    let client = store.client();
    for (speed, ends) in [(2.0, 4096), (0.5, 16_384)] {
        let mut voice = Voice::allocate();
        let mut s = start(
            ramp_region(&mut store, 8192, 8192).unwrap(),
            1.0,
            Ahdsr::GATE,
        );
        s.speed = speed;
        voice.start(s);
        let out = render(&mut voice, &client, ends - 512);
        assert_eq!(
            out[1],
            1.0 / 65_536.0,
            "speed {speed}: the start plays as recorded"
        );
        assert!(
            voice.is_active(),
            "speed {speed}: still playing before its end"
        );
        render(&mut voice, &client, 1024);
        assert!(!voice.is_active(), "speed {speed}: ended on time");
    }
}

/// Stretching a steady tone keeps it steady: each head restarts where it
/// meets the other head in phase, so their crossfade neither dips nor beats,
/// whatever the block size.
#[test]
fn a_stretched_steady_tone_holds_its_level_through_every_crossfade() {
    const FRAMES: usize = 24_000;
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    let client = store.client();
    // 240 Hz, 480 Hz and 1 kHz at 48 kHz: whole periods, so a window of two
    // of them reads a steady tone's level exactly.
    for period in [200usize, 100, 48] {
        for speed in [0.5, 0.8, 1.5] {
            let mut play = |block: usize| {
                let region = sine_region(&mut store, 96_000, period as f64).unwrap();
                let mut s = start(region, 1.0, Ahdsr::GATE);
                s.speed = speed;
                let mut voice = Voice::allocate();
                voice.start(s);
                let mut out = vec![[0.0; 2]; FRAMES];
                let mut scratch = Scratch::allocate();
                for (i, chunk) in out.chunks_mut(block).enumerate() {
                    voice.render(&mut scratch, &client, (i * block) as u64, chunk);
                }
                out.iter().map(|f| f[0]).collect::<Vec<f32>>()
            };
            let out = play(128);
            let levels: Vec<f32> = out
                .windows(2 * period)
                .step_by(period)
                .map(|w| (w.iter().map(|v| v * v).sum::<f32>() / w.len() as f32).sqrt())
                .collect();
            let low = levels.iter().copied().fold(f32::INFINITY, f32::min);
            let high = levels.iter().copied().fold(0.0, f32::max);
            assert!(
                low / high > 0.97,
                "period {period}, speed {speed}: the level dips to {:.3} of its peak",
                low / high
            );
            let other = play(61);
            let drift = out
                .iter()
                .zip(&other)
                .map(|(a, b)| (a - b).abs())
                .fold(0.0, f32::max);
            assert!(
                drift < 1e-6,
                "period {period}, speed {speed}: blocks of 61 differ by {drift:e}"
            );
        }
    }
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
    let region = granular_region(&mut store, "sine-110", |n| (w * n as f64).sin() as f32).unwrap();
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
    let region = granular_region(&mut store, "noise", noise).unwrap();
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
    let region = granular_region(&mut store, "noise", noise).unwrap();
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

#[test]
fn stretched_voice_192khz_scales_grain_window_cleanly() {
    let rate = 192_000u32;
    let mut store = Store::new(StoreConfig::DEFAULT).expect("store");
    let src_frames = 96_000usize;
    let samples: Vec<f32> = (0..src_frames)
        .map(|i| (TAU * 440.0 * i as f64 / f64::from(rate)).sin() as f32 * 0.8)
        .collect();
    let region = make_region(&mut store, "stretch_192k", &samples);
    let client = store.client();

    let mut voice = Voice::allocate();
    voice.set_sample_rate(rate);
    voice.start(VoiceStart {
        region,
        loop_shift: [0.0; 2],
        mix: None,
        read: None,
        oscillator: None,
        granular: None,
        step: 1.0,
        gain: [[1.0, 0.0], [0.0, 1.0]],
        lag: [kontra_voice::Lag::NONE; kontra_voice::LAGS],
        envelope: gate_env(),
        fade: None,
        speed: 0.5,
    });

    let mut scratch = Scratch::allocate();
    let mut out = vec![[0.0f32; 2]; 24_576];
    let mut now = 0u64;
    for chunk in out.chunks_mut(256) {
        voice.render(&mut scratch, &client, now, chunk);
        now += chunk.len() as u64;
    }

    let p440 = goertzel_power(&out[4096..], rate, 440.0);
    let p_sideband = goertzel_power(&out[4096..], rate, 440.0 + 93.75);
    assert!(
        p440 > 1e-3 && p440 > p_sideband * 100.0,
        "192 kHz stretched sine must preserve clean 440 Hz tone without 10.7 ms grain modulation sidebands: p440={p440}, p_sideband={p_sideband}"
    );
}

#[test]
fn plucked_string_192khz_reaches_sub_30hz_bass_fundamental() {
    let rate = 192_000u32;
    let mut store = Store::new(StoreConfig::DEFAULT).expect("store");
    let region = make_region(&mut store, "dummy_pluck", &[0.0; 64]);
    let client = store.client();

    let mut core = SynthCore {
        kind: SynthKind::PluckedString,
        p: [0.0; 36],
        u: [0; 8],
    };
    core.p[0] = 0.95; // long decay
    core.p[1] = 0.75; // brightness
    core.p[4] = 0.15; // clean fundamental pulse excitation

    let target_hz = 27.5_f64; // A0 (previously clamped to ~94.1 Hz at 192 kHz with DELAY_LEN=2048!)
    let step = target_hz / f64::from(rate) * OSC_PERIOD;

    let mut voice = Voice::allocate();
    voice.set_sample_rate(rate);
    voice.start(VoiceStart {
        region,
        loop_shift: [0.0; 2],
        mix: None,
        read: None,
        oscillator: Some(Oscillator::new(OscWave::Synth(core), 0.0)),
        granular: None,
        step,
        gain: [[1.0, 0.0], [0.0, 1.0]],
        lag: [kontra_voice::Lag::NONE; kontra_voice::LAGS],
        envelope: gate_env(),
        fade: None,
        speed: 1.0,
    });

    let mut scratch = Scratch::allocate();
    let mut out = vec![[0.0f32; 2]; 48_000];
    let mut now = 0u64;
    for chunk in out.chunks_mut(256) {
        voice.render(&mut scratch, &client, now, chunk);
        now += chunk.len() as u64;
    }

    let p_a0 = goertzel_power(&out[8_000..], rate, 27.5);
    let p_clamped = goertzel_power(&out[8_000..], rate, 94.1);
    assert!(
        p_a0 > 1e-5 && p_a0 > p_clamped * 8.0,
        "192 kHz PluckedString must oscillate at 27.5 Hz A0 rather than clamping to 94 Hz: p_a0={p_a0}, p_clamped={p_clamped}"
    );
}

#[test]
fn granular_sister_modes_and_tm2_suppress_upward_pitch_aliasing() {
    // Source tone at 17,000 Hz @ 48 kHz pitched up 2x (step = 2.0):
    // True shifted frequency 34,000 Hz (> Nyquist 24,000 Hz) folds back to 14,000 Hz without SincBank!
    let rate = 48_000u32;
    let mut store = Store::new(StoreConfig::DEFAULT).expect("store");
    let frames = 48_000usize;
    let samples: Vec<f32> = (0..frames)
        .map(|i| (TAU * 17_000.0 * i as f64 / f64::from(rate)).sin() as f32 * 0.8)
        .collect();
    let region = make_region(&mut store, "hf_alias_probe", &samples);
    let client = store.client();

    // 1. Granular AdaptiveStretch at +12 semitones (r_step = 2.0): SincBank attenuates 14 kHz alias!
    let mut p_adapt = [0.0f32; 6];
    p_adapt[2] = 40.0; // window ms
    p_adapt[3] = 1.0; // speed
    let mut voice_gran = Voice::allocate();
    voice_gran.set_sample_rate(rate);
    voice_gran.start(VoiceStart {
        region: region.clone(),
        loop_shift: [0.0; 2],
        mix: None,
        read: None,
        oscillator: None,
        granular: Some(GranularSpec {
            position: 0.0,
            grain_ms: 40.0,
            density: 25.0,
            pitch_semitones: 12.0,
            spread: 0.0,
            pitch_spread: 0.0,
            level_spread: 0.0,
            reverse_prob: 0.0,
            envelope: GrainEnvelope::Hann,
            mode: GranularMode::AdaptiveStretch(p_adapt),
        }),
        step: 1.0,
        gain: [[1.0, 0.0], [0.0, 1.0]],
        lag: [kontra_voice::Lag::NONE; kontra_voice::LAGS],
        envelope: gate_env(),
        fade: None,
        speed: 1.0,
    });
    let mut scratch = Scratch::allocate();
    let mut out_gran = vec![[0.0f32; 2]; 8192];
    let mut now = 0u64;
    for chunk in out_gran.chunks_mut(256) {
        voice_gran.render(&mut scratch, &client, now, chunk);
        now += chunk.len() as u64;
    }
    let alias_gran = goertzel_power(&out_gran[1024..], rate, 14_000.0);
    assert!(
        alias_gran < 1e-5,
        "AdaptiveStretch must bandlimit 17 kHz * 2x foldback at 14 kHz via SincBank: alias_gran={alias_gran}"
    );

    // 2. TimeMachine2 WSOLA at step = 2.0 @ 192 kHz & 48 kHz: SincBank suppresses 14 kHz foldback!
    let mut voice_tm2 = Voice::allocate();
    voice_tm2.set_sample_rate(rate);
    voice_tm2.start(VoiceStart {
        region: region.clone(),
        loop_shift: [0.0; 2],
        mix: None,
        read: None,
        oscillator: None,
        granular: None,
        step: 2.0,
        gain: [[1.0, 0.0], [0.0, 1.0]],
        lag: [kontra_voice::Lag::NONE; kontra_voice::LAGS],
        envelope: gate_env(),
        fade: None,
        speed: 1.0,
    });
    voice_tm2.configure_source_mode(Some(&SourceModeSpec::TimeMachine2(TimeMachine2Spec {
        speed: 1.0,
        grain_ms: 32.0,
        transient_copy: false,
        out_rate: rate,
    })));
    let mut out_tm2 = vec![[0.0f32; 2]; 8192];
    now = 0;
    for chunk in out_tm2.chunks_mut(256) {
        voice_tm2.render(&mut scratch, &client, now, chunk);
        now += chunk.len() as u64;
    }
    let alias_tm2 = goertzel_power(&out_tm2[1024..], rate, 14_000.0);
    assert!(
        alias_tm2 < 1e-5,
        "TimeMachine2 must bandlimit 17 kHz * 2x foldback at 14 kHz via SincBank: alias_tm2={alias_tm2}"
    );

    // 3. Vintage S1200 retains authentic un-windowed DAC imaging (no SincBank):
    let mut voice_s1200 = Voice::allocate();
    voice_s1200.set_sample_rate(rate);
    voice_s1200.start(VoiceStart {
        region,
        loop_shift: [0.0; 2],
        mix: None,
        read: None,
        oscillator: None,
        granular: None,
        step: 2.0,
        gain: [[1.0, 0.0], [0.0, 1.0]],
        lag: [kontra_voice::Lag::NONE; kontra_voice::LAGS],
        envelope: gate_env(),
        fade: None,
        speed: 1.0,
    });
    voice_s1200.configure_source_mode(Some(&SourceModeSpec::Vintage(VintageDacSpec {
        model: VintageModel::S1200,
        filter_mode: 1,
        out_rate: rate,
    })));
    let mut out_s1200 = vec![[0.0f32; 2]; 4096];
    now = 0;
    for chunk in out_s1200.chunks_mut(256) {
        voice_s1200.render(&mut scratch, &client, now, chunk);
        now += chunk.len() as u64;
    }
    let s1200_rms: f64 = out_s1200[512..]
        .iter()
        .map(|f| f64::from(f[0]) * f64::from(f[0]))
        .sum::<f64>()
        / (out_s1200.len() - 512) as f64;
    assert!(
        s1200_rms > 1e-3,
        "Vintage S1200 must keep authentic un-bandlimited DAC energy without SincBank: rms={s1200_rms}"
    );
}

#[test]
fn beat_machine_plays_tempo_synced_slices_without_pitch_shift() {
    // Construct a 4-slice drum/tone loop (48,000 frames @ 48 kHz = 1.0 s at 120 BPM = 2 beats).
    // Each slice starts with a crisp 20 ms 1000 Hz burst followed by silence so slice onset
    // positions AND slice playback pitch can both be measured precisely.
    let total = 48_000usize;
    let slice_len = 12_000usize;
    let mut buf = vec![0.0f32; total];
    for s in 0..4 {
        let base = s * slice_len;
        for k in 0..960 {
            let env = (1.0 - k as f64 / 960.0).max(0.0);
            buf[base + k] = (0.8 * env * (TAU * 1000.0 * k as f64 / f64::from(RATE)).sin()) as f32;
        }
    }
    let slices = [
        BeatSlice {
            start_frame: 0,
            end_frame: 12_000,
            beat_offset: 0.0,
        },
        BeatSlice {
            start_frame: 12_000,
            end_frame: 24_000,
            beat_offset: 0.5,
        },
        BeatSlice {
            start_frame: 24_000,
            end_frame: 36_000,
            beat_offset: 1.0,
        },
        BeatSlice {
            start_frame: 36_000,
            end_frame: 48_000,
            beat_offset: 1.5,
        },
    ];

    let mut store = Store::new(StoreConfig::DEFAULT).expect("store");
    let region_90 = make_region(&mut store, "beat_loop", &buf);
    let region_180 = region_90.clone();

    let mut spec_90 = BeatMachineSpec::from_slices(&slices, 90.0, RATE);
    spec_90.attack_ms = 0.2;
    spec_90.release_ms = 5.0;
    let mut spec_180 = BeatMachineSpec::from_slices(&slices, 180.0, RATE);
    spec_180.attack_ms = 0.2;
    spec_180.release_ms = 5.0;

    // At 90 BPM: beat = 0.6667 s -> 0.5 beat = 16,000 frames; 4 slices span 48,000..64,000.
    // At 180 BPM: beat = 0.3333 s -> 0.5 beat = 8,000 frames; 4 slices span 0..32,000.
    let out_90 = render_voice(
        &store,
        region_90,
        1.0,
        Some(SourceModeSpec::BeatMachine(Box::new(spec_90))),
        60_000,
    );
    let out_180 = render_voice(
        &store,
        region_180,
        1.0,
        Some(SourceModeSpec::BeatMachine(Box::new(spec_180))),
        60_000,
    );

    let find_onsets = |sig: &[[f32; 2]]| -> Vec<usize> {
        let mut onsets = Vec::new();
        let mut i = 0usize;
        while i < sig.len() {
            if sig[i][0].abs() > 0.15 {
                onsets.push(i);
                i += 3_000; // debounce burst width
            } else {
                i += 1;
            }
        }
        onsets
    };

    let onsets_90 = find_onsets(&out_90);
    let onsets_180 = find_onsets(&out_180);
    assert_eq!(
        onsets_90.len(),
        4,
        "expected 4 slices at 90 BPM: {onsets_90:?}"
    );
    assert_eq!(
        onsets_180.len(),
        4,
        "expected 4 slices at 180 BPM: {onsets_180:?}"
    );
    let gap_90 = onsets_90[1] - onsets_90[0];
    let gap_180 = onsets_180[1] - onsets_180[0];
    assert!(
        (gap_90 as i64 - 16_000).abs() < 64,
        "90 BPM inter-slice spacing should be ~16000 frames, got {gap_90}"
    );
    assert!(
        (gap_180 as i64 - 8_000).abs() < 64,
        "180 BPM inter-slice spacing should be ~8000 frames, got {gap_180}"
    );

    // Pitch-independence proof: slice 1 burst still peaks at 1000 Hz at BOTH 90 and 180 BPM!
    let s1_90 = &out_90[onsets_90[1]..onsets_90[1] + 900];
    let s1_180 = &out_180[onsets_180[1]..onsets_180[1] + 900];
    assert!(
        band_power(s1_90, 1000.0) > band_power(s1_90, 500.0) * 10.0,
        "90 BPM slice pitch must remain 1000 Hz"
    );
    assert!(
        band_power(s1_180, 1000.0) > band_power(s1_180, 2000.0) * 10.0,
        "180 BPM slice pitch must remain 1000 Hz"
    );
}

#[test]
fn time_machine_pro_preserves_formants_under_pitch_shift_and_honors_speed() {
    // Rich harmonic signal (F0 = 200 Hz, harmonics 1..16) with a strong vocal formant
    // peak centered at 1000 Hz (h5) and weak energy around 2000 Hz (h10).
    let n = 48_000usize;
    let mut sig = vec![0.0f32; n];
    for (i, dst) in sig.iter_mut().enumerate() {
        let t = i as f64 / f64::from(RATE);
        let mut s = 0.0f64;
        for h in 1..=16 {
            let hz = 200.0 * f64::from(h);
            // Gaussian formant envelope centered at 1000 Hz (sigma = 240 Hz).
            let d = (hz - 1000.0) / 240.0;
            let env = (-0.5 * d * d).exp() + 0.08;
            s += env * (TAU * hz * t).sin();
        }
        *dst = (s * 0.12) as f32;
    }

    let mut store = Store::new(StoreConfig::DEFAULT).expect("store");
    let region = make_region(&mut store, "formant_voice", &sig);

    // Pitch shift UP by +12 semitones (step = 2.0):
    // - keep_formants = false shifts the 1000 Hz formant peak up to ~2000 Hz.
    // - keep_formants = true preserves the spectral envelope peak near ~1000 Hz!
    let out_keep = render_voice(
        &store,
        region.clone(),
        2.0,
        Some(SourceModeSpec::TimeMachinePro(TimeMachineProSpec {
            speed: 1.0,
            keep_formants: true,
            formant_shift: 0.0,
            envelope_order: 0.45,
            out_rate: RATE,
        })),
        16_384,
    );
    let out_shift = render_voice(
        &store,
        region.clone(),
        2.0,
        Some(SourceModeSpec::TimeMachinePro(TimeMachineProSpec {
            speed: 1.0,
            keep_formants: false,
            formant_shift: 0.0,
            envelope_order: 0.45,
            out_rate: RATE,
        })),
        16_384,
    );

    // Measure spectral energy ratio at 1000..1200 Hz (original formant) vs 2000 Hz (shifted formant).
    let steady_keep = &out_keep[4096..12288];
    let steady_shift = &out_shift[4096..12288];
    let keep_orig = band_power(steady_keep, 800.0) + band_power(steady_keep, 1200.0);
    let keep_up = band_power(steady_keep, 2000.0);
    let shift_orig = band_power(steady_shift, 800.0) + band_power(steady_shift, 1200.0);
    let shift_up = band_power(steady_shift, 2000.0);
    let ratio_keep = keep_orig / keep_up.max(1e-12);
    let ratio_shift = shift_orig / shift_up.max(1e-12);
    assert!(
        ratio_keep > ratio_shift * 2.5,
        "TM Pro keep_formants=true should retain much stronger energy in original 1 kHz formant band: ratio_keep={ratio_keep:.3} vs ratio_shift={ratio_shift:.3}"
    );

    // Saved Speed proof: speed=2.0 finishes the 24,000-frame excerpt ~2x faster than speed=0.5!
    let short = make_region(&mut store, "speed_test", &sig[..12_000]);
    let fast = render_voice(
        &store,
        short.clone(),
        1.0,
        Some(SourceModeSpec::TimeMachinePro(TimeMachineProSpec {
            speed: 2.0,
            keep_formants: false,
            formant_shift: 0.0,
            envelope_order: 0.5,
            out_rate: RATE,
        })),
        30_000,
    );
    let slow = render_voice(
        &store,
        short,
        1.0,
        Some(SourceModeSpec::TimeMachinePro(TimeMachineProSpec {
            speed: 0.5,
            keep_formants: false,
            formant_shift: 0.0,
            envelope_order: 0.5,
            out_rate: RATE,
        })),
        30_000,
    );
    let active_len = |s: &[[f32; 2]]| s.iter().rposition(|f| f[0].abs() > 1e-3).unwrap_or(0);
    assert!(
        active_len(&slow) > active_len(&fast) * 2,
        "TM Pro saved speed should stretch duration: fast={} slow={}",
        active_len(&fast),
        active_len(&slow)
    );
}

#[test]
fn time_machine_2_preserves_transients_distinctly_from_time_machine_1() {
    // Low-level tonal bed + sharp transient drum impulse at frame 4096.
    let mut sig = vec![0.0f32; 24_000];
    for (i, dst) in sig.iter_mut().enumerate() {
        let bed = 0.03 * (TAU * 220.0 * i as f64 / f64::from(RATE)).sin();
        let hit = if (4096..4400).contains(&i) {
            let k = (i - 4096) as f64;
            0.9 * (-k / 60.0).exp() * (TAU * 1800.0 * k / f64::from(RATE)).sin()
        } else {
            0.0
        };
        *dst = (bed + hit) as f32;
    }

    let mut store = Store::new(StoreConfig::DEFAULT).expect("store");
    let region = make_region(&mut store, "transient_hit", &sig);

    let out_tm2 = render_voice(
        &store,
        region.clone(),
        1.0,
        Some(SourceModeSpec::TimeMachine2(TimeMachine2Spec {
            speed: 0.5,
            grain_ms: 32.0,
            transient_copy: true,
            out_rate: RATE,
        })),
        20_000,
    );
    let out_tm1 = render_voice(
        &store,
        region,
        1.0,
        Some(SourceModeSpec::TimeMachine1(TimeMachine1Spec {
            speed: 0.5,
            grain_ms: 32.0,
            smooth: 0.5,
            out_rate: RATE,
        })),
        20_000,
    );

    let peak_tm2 = out_tm2.iter().map(|f| f[0].abs()).fold(0.0f32, f32::max);
    let peak_tm1 = out_tm1.iter().map(|f| f[0].abs()).fold(0.0f32, f32::max);
    let hit_idx_tm2 = out_tm2
        .iter()
        .position(|f| f[0].abs() > 0.4)
        .expect("tm2 transient onset");
    let hit_idx_tm1 = out_tm1
        .iter()
        .position(|f| f[0].abs() > 0.4)
        .expect("tm1 transient onset");
    // TM2 transient_copy plays the transient cleanly at higher unity crest AND does
    // not double-trigger a ghost echo one half-grain later like classic TM1 OLA!
    let ghost_tm2 = out_tm2[(hit_idx_tm2 + 600)..(hit_idx_tm2 + 2400).min(out_tm2.len())]
        .iter()
        .map(|f| f[0].abs())
        .fold(0.0f32, f32::max);
    let ghost_tm1 = out_tm1[(hit_idx_tm1 + 600)..(hit_idx_tm1 + 2400).min(out_tm1.len())]
        .iter()
        .map(|f| f[0].abs())
        .fold(0.0f32, f32::max);
    assert!(
        peak_tm2 > 0.70 && peak_tm2 > peak_tm1 * 1.10,
        "TM2 transient_copy should preserve sharp transient peak over TM1: tm2={peak_tm2:.3} tm1={peak_tm1:.3}"
    );
    assert!(
        ghost_tm2 < ghost_tm1 * 0.5,
        "TM2 transient_copy should avoid TM1's double-trigger ghost echo: ghost_tm2={ghost_tm2:.3} ghost_tm1={ghost_tm1:.3}"
    );
}

#[test]
fn tone_machine_honors_dc_filter_and_formant_voicing() {
    let sig: Vec<f32> = (0..16_384)
        .map(|i| 0.35 + 0.3 * (TAU * 440.0 * i as f64 / f64::from(RATE)).sin() as f32)
        .collect();
    let mut store = Store::new(StoreConfig::DEFAULT).expect("store");
    let region = make_region(&mut store, "dc_tone", &sig);

    let with_dc_filter = render_voice(
        &store,
        region.clone(),
        1.0,
        Some(SourceModeSpec::ToneMachine(ToneMachineSpec {
            speed: 1.0,
            formant: 0.0,
            smooth: 0.5,
            dc_filter: true,
            out_rate: RATE,
        })),
        12_000,
    );
    let without_dc_filter = render_voice(
        &store,
        region,
        1.0,
        Some(SourceModeSpec::ToneMachine(ToneMachineSpec {
            speed: 1.0,
            formant: 0.0,
            smooth: 0.5,
            dc_filter: false,
            out_rate: RATE,
        })),
        12_000,
    );

    let mean_dc = |s: &[[f32; 2]]| -> f32 {
        (s[6000..].iter().map(|f| f[0]).sum::<f32>() / (s.len() - 6000) as f32).abs()
    };
    assert!(
        mean_dc(&with_dc_filter) < 0.02,
        "Tone Machine dc_filter=true must strip DC offset, got {}",
        mean_dc(&with_dc_filter)
    );
    assert!(
        mean_dc(&without_dc_filter) > 0.25,
        "Tone Machine dc_filter=false should keep DC offset, got {}",
        mean_dc(&without_dc_filter)
    );
}

#[test]
fn s1200_and_mp60_reshape_hf_spectrum_and_variable_clock_aliasing() {
    // High-frequency sine at 9 kHz + mid tone at 1 kHz to test BOTH variable-clock
    // DAC aliasing (S1200 pitched down) and 4-pole resonant reconstruction LP filtering!
    let sig: Vec<f32> = (0..16_384)
        .map(|i| {
            let t = i as f64 / f64::from(RATE);
            (0.4 * (TAU * 1000.0 * t).sin() + 0.4 * (TAU * 9000.0 * t).sin()) as f32
        })
        .collect();
    let mut store = Store::new(StoreConfig::DEFAULT).expect("store");
    let region = make_region(&mut store, "vintage_hf", &sig);

    let clean = render_voice(&store, region.clone(), 1.0, None, 8192);
    let s1200_bypass = render_voice(
        &store,
        region.clone(),
        0.5, // Pitched down 1 octave -> variable clock drops to 13.02 kHz!
        Some(SourceModeSpec::Vintage(VintageDacSpec {
            model: VintageModel::S1200,
            filter_mode: 1, // Bypass: exposes crisp stair-step aliasing images
            out_rate: RATE,
        })),
        8192,
    );
    let s1200_lp = render_voice(
        &store,
        region.clone(),
        1.0,
        Some(SourceModeSpec::Vintage(VintageDacSpec {
            model: VintageModel::S1200,
            filter_mode: 2, // 2.4 kHz 4-pole resonant SSM2044 LP
            out_rate: RATE,
        })),
        8192,
    );
    let mp60 = render_voice(
        &store,
        region,
        1.0,
        Some(SourceModeSpec::Vintage(VintageDacSpec {
            model: VintageModel::Mp60,
            filter_mode: 5,
            out_rate: RATE,
        })),
        8192,
    );

    // 1. S1200 4-pole resonant LP (mode 2, 2.4 kHz) strongly attenuates 9 kHz vs clean Sampler.
    let clean_9k = band_power(&clean[2048..], 9000.0);
    let s1200_lp_9k = band_power(&s1200_lp[2048..], 9000.0);
    assert!(
        s1200_lp_9k < clean_9k * 0.01,
        "S1200 4-pole LP should attenuate 9 kHz by >20 dB: clean={clean_9k:.3e} lp={s1200_lp_9k:.3e}"
    );

    // 2. S1200 variable-clock DAC pitched down to 0.5x produces aliasing image energy above 8 kHz
    //    (clean Sampler at 0.5x only has 500 Hz and 4500 Hz, zero energy at 8520 Hz!).
    let region_half = make_region(&mut store, "vintage_hf_half", &sig);
    let clean_half = render_voice(&store, region_half, 0.5, None, 8192);
    let clean_alias = band_power(&clean_half[2048..], 8520.0);
    let s1200_alias = band_power(&s1200_bypass[2048..], 8520.0);
    assert!(
        s1200_alias > clean_alias * 20.0 + 1e-6,
        "S1200 variable-clock ZOH at 13.02 kHz should generate strong imaging at 13020-4500=8520 Hz: s1200={s1200_alias:.3e} clean={clean_alias:.3e}"
    );

    // 3. MP60 warm analog 12-bit saturation + 40 kHz DAC introduces measurable 3rd-harmonic (3 kHz)
    //    coloration vs linear clean Sampler.
    let clean_3k = band_power(&clean[2048..], 3000.0);
    let mp60_3k = band_power(&mp60[2048..], 3000.0);
    assert!(
        mp60_3k > clean_3k * 50.0 + 1e-7,
        "MP60 analog saturation + 12-bit DAC should add harmonic warmth at 3 kHz: mp60={mp60_3k:.3e} clean={clean_3k:.3e}"
    );
}

#[test]
fn time_machine_pro_nearest_peak_phase_lock_has_low_ripple_and_drains_tail() {
    let len = 8192usize;
    let sig: Vec<f32> = (0..len)
        .map(|i| (TAU * 1000.0 * i as f64 / f64::from(RATE)).sin() as f32)
        .collect();
    let mut store = Store::new(StoreConfig::DEFAULT).expect("store");
    let region = make_region(&mut store, "tm_pro_ripple", &sig);
    let out = render_voice(
        &store,
        region,
        1.0,
        Some(SourceModeSpec::TimeMachinePro(TimeMachineProSpec {
            speed: 0.7,
            keep_formants: false,
            formant_shift: 0.0,
            envelope_order: 0.5,
            out_rate: RATE,
        })),
        12_288,
    );

    // Measure short-window RMS across steady middle region; nearest-peak IPL
    // should keep amplitude near unity (0.7071) with low ripple (< 1.20x),
    // never the 2.16x (6.7 dB) left-skirt cancellation warble.
    let mut min_rms = f32::INFINITY;
    let mut max_rms = 0.0f32;
    for win in out[2048..8192].as_chunks::<512>().0 {
        let rms = (win.iter().map(|f| f[0] * f[0]).sum::<f32>() / win.len() as f32).sqrt();
        min_rms = min_rms.min(rms);
        max_rms = max_rms.max(rms);
    }
    let ratio = max_rms / min_rms.max(1e-6);
    assert!(
        ratio < 1.20 && min_rms > 0.60,
        "TM Pro nearest-peak IPL should avoid warble: min_rms={min_rms:.4}, max_rms={max_rms:.4}, ratio={ratio:.3}"
    );

    // Short clip must drain its 384-sample OLA tail instead of truncating abruptly.
    let short_sig = vec![0.8f32; 1024];
    let short_region = make_region(&mut store, "tm_pro_tail", &short_sig);
    let tail_out = render_voice(
        &store,
        short_region,
        1.0,
        Some(SourceModeSpec::TimeMachinePro(TimeMachineProSpec {
            speed: 1.0,
            keep_formants: false,
            formant_shift: 0.0,
            envelope_order: 0.5,
            out_rate: RATE,
        })),
        2048,
    );
    let tail_energy: f32 = tail_out[1024..1408].iter().map(|f| f[0] * f[0]).sum();
    assert!(
        tail_energy > 1.0,
        "TM Pro should drain its queued OLA tail past region end: tail_energy={tail_energy:.4}"
    );
}

#[test]
fn time_machine_pro_honors_active_loop_wrap_and_until_release() {
    let sr = 44_100u32;
    let len = sr as usize; // 1.0 s steady 440 Hz sine
    let sig: Vec<f32> = (0..len)
        .map(|i| 0.5 * (TAU * 440.0 * i as f64 / f64::from(sr)).sin() as f32)
        .collect();
    let mut store = Store::new(StoreConfig::DEFAULT).expect("store");
    let client = store.client();
    let mut region = make_region(&mut store, "tm_pro_loop_1649", &sig);
    region.loops = Some(std::sync::Arc::from([Loop {
        start: 11_025, // 0.25 s
        end: 33_075,   // 0.75 s
        crossfade: 0,
        count: 0,
        alternating: false,
        until_release: true,
        tune_ratio: 1.0,
    }]));

    let mut voice = Voice::allocate();
    voice.set_sample_rate(sr);
    voice.start(start(
        region,
        1.0,
        Ahdsr {
            release: 44_100,
            ..Ahdsr::GATE
        },
    ));
    voice.set_rate_ratio(1.0);
    voice.configure_source_mode(Some(&SourceModeSpec::TimeMachinePro(TimeMachineProSpec {
        speed: 1.0,
        keep_formants: false,
        formant_shift: 0.0,
        envelope_order: 0.5,
        out_rate: sr,
    })));

    // Hold for 4 seconds (4x sample length): voice must keep looping and stay audible.
    let mut scratch = Scratch::allocate();
    let mut out = vec![[0.0f32; 2]; len * 4];
    let mut now = 0u64;
    for chunk in out.chunks_mut(256) {
        voice.render(&mut scratch, &client, now, chunk);
        now += chunk.len() as u64;
    }
    assert!(
        voice.is_active(),
        "held looped TM Pro voice must stay active past region end"
    );
    for sec in 0..4 {
        let slice = &out[sec * len + 4096..(sec + 1) * len - 4096];
        let rms = (slice.iter().map(|f| f[0] * f[0]).sum::<f32>() / slice.len() as f32).sqrt();
        assert!(
            rms > 0.15,
            "TM Pro loop must keep sounding in second {}: rms={rms:.4}",
            sec + 1
        );
    }

    // Releasing an `until_release` loop lets the cursor exit past loop_end to region end.
    voice.release();
    let mut tail = vec![[0.0f32; 2]; 256];
    for _ in 0..240 {
        voice.render(&mut scratch, &client, now, &mut tail);
        now += tail.len() as u64;
    }
    assert!(
        !voice.is_active(),
        "released until_release TM Pro voice must finish cleanly after exiting the loop"
    );
}

#[test]
fn odd_grain_length_at_44100_resets_grain_1_in_tm1_tm2_and_tone() {
    let sr = 44_100u32;
    let len = 32_768usize;
    let sig: Vec<f32> = (0..len)
        .map(|i| (TAU * 440.0 * i as f64 / f64::from(sr)).sin() as f32)
        .collect();
    let mut store = Store::new(StoreConfig::DEFAULT).expect("store");
    let region = make_region(&mut store, "odd_grain_44100", &sig);

    // 30 ms at 44.1 kHz => grain_len = 1323.0 (odd integer; half_grain = 661.5).
    let modes = [
        (
            "TM1",
            SourceModeSpec::TimeMachine1(TimeMachine1Spec {
                speed: 0.5,
                grain_ms: 30.0,
                smooth: 1.0,
                out_rate: sr,
            }),
        ),
        (
            "TM2",
            SourceModeSpec::TimeMachine2(TimeMachine2Spec {
                speed: 0.5,
                grain_ms: 30.0,
                transient_copy: false,
                out_rate: sr,
            }),
        ),
        (
            "Tone",
            SourceModeSpec::ToneMachine(ToneMachineSpec {
                speed: 0.5,
                formant: 0.0,
                smooth: 0.5,
                dc_filter: true,
                out_rate: sr,
            }),
        ),
    ];

    for (name, spec) in modes {
        let client = store.client();
        let mut voice = Voice::allocate();
        voice.set_sample_rate(sr);
        voice.start(VoiceStart {
            region: region.clone(),
            loop_shift: [0.0; 2],
            mix: None,
            read: None,
            oscillator: None,
            granular: None,
            step: 1.0,
            gain: [[1.0, 0.0], [0.0, 1.0]],
            lag: [kontra_voice::Lag::NONE; kontra_voice::LAGS],
            envelope: Ahdsr {
                attack: 0,
                hold: 0,
                decay: 0,
                sustain: 1.0,
                release: 64,
                attack_shape: 0.0,
                decay_shape: 0.0,
                release_shape: 0.0,
                lag: 0,
                delay: 0,
                release_delay: 0,
                floor: 0.0,
                depth: 1.0,
                one_shot: false,
            },
            fade: None,
            speed: 1.0,
        });
        voice.set_rate_ratio(1.0);
        voice.configure_source_mode(Some(&spec));
        let mut scratch = Scratch::allocate();
        // Render 48,000 frames (> source length 32,768 at 0.5x speed -> cursor ~24,000,
        // while an un-reset grain_pos[1] would have drifted to 48,000 -> past end into silence!).
        let mut out = vec![[0.0f32; 2]; 48_000];
        let mut now = 0u64;
        for chunk in out.chunks_mut(128) {
            voice.render(&mut scratch, &client, now, chunk);
            now += chunk.len() as u64;
        }
        let mut min_rms = f32::INFINITY;
        for win in out[36_000..46_000].as_chunks::<512>().0 {
            let rms = (win.iter().map(|f| f[0] * f[0]).sum::<f32>() / win.len() as f32).sqrt();
            min_rms = min_rms.min(rms);
        }
        assert!(
            min_rms > 0.25,
            "{name} at 44.1 kHz odd grain_len dropped out (un-reset grain 1): min_rms={min_rms:.4}"
        );
    }
}

#[test]
fn beat_machine_live_bpm_change_is_monotonic_and_loops() {
    // 4 slices with distinct impulse amplitudes at beats 0, 1, 2, 3.
    let mut sig = vec![0.0f32; 16_384];
    for s_idx in 0..4 {
        let base = s_idx * 2048;
        let amp = 0.25 * (s_idx + 1) as f32;
        for f in &mut sig[base..base + 256] {
            *f = amp;
        }
    }
    let mut store = Store::new(StoreConfig::DEFAULT).expect("store");
    let mut region = make_region(&mut store, "bm_bpm_loop", &sig);
    region.loops = Some(std::sync::Arc::from([Loop {
        start: 0,
        end: 8192,
        crossfade: 0,
        count: 0,
        alternating: false,
        until_release: false,
        tune_ratio: 1.0,
    }]));
    let slices = [
        BeatSlice {
            start_frame: 0,
            end_frame: 2048,
            beat_offset: 0.0,
        },
        BeatSlice {
            start_frame: 2048,
            end_frame: 4096,
            beat_offset: 1.0,
        },
        BeatSlice {
            start_frame: 4096,
            end_frame: 6144,
            beat_offset: 2.0,
        },
        BeatSlice {
            start_frame: 6144,
            end_frame: 8192,
            beat_offset: 3.0,
        },
    ];
    let mut spec = BeatMachineSpec::from_slices(&slices, 90.0, RATE);
    spec.attack_ms = 0.0;
    let client = store.client();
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
        lag: [kontra_voice::Lag::NONE; kontra_voice::LAGS],
        envelope: Ahdsr {
            attack: 0,
            hold: 0,
            decay: 0,
            sustain: 1.0,
            release: 64,
            attack_shape: 0.0,
            decay_shape: 0.0,
            release_shape: 0.0,
            lag: 0,
            delay: 0,
            release_delay: 0,
            floor: 0.0,
            depth: 1.0,
            one_shot: false,
        },
        fade: None,
        speed: 1.0,
    });
    voice.set_rate_ratio(1.0);
    voice.configure_beat_machine(&spec);
    assert!(voice.is_source_mode_active());

    let mut scratch = Scratch::allocate();
    let mut out = vec![[0.0f32; 2]; 120_000];
    let mut now = 0u64;
    for (ci, chunk) in out.chunks_mut(128).enumerate() {
        // Jump BPM 90 -> 180 at beat ~1.2 (after slice 1, before slice 2 & 3).
        if ci == 300 {
            voice.set_tempo_bpm(180.0);
        }
        voice.render(&mut scratch, &client, now, chunk);
        now += chunk.len() as u64;
    }

    // Verify slice 2 (amp ~0.75) and slice 3 (amp ~1.0) both fired after the BPM jump,
    // AND verify looping wrapped back to slice 0 past beat 4!
    let mut hit_slice2 = false;
    let mut hit_slice3 = false;
    let mut second_pass_energy = 0.0f32;
    for (idx, f) in out.iter().enumerate() {
        let a = f[0].abs();
        if (0.70..=0.80).contains(&a) && idx > 38_400 {
            hit_slice2 = true;
        }
        if a > 0.92 && idx > 38_400 {
            hit_slice3 = true;
        }
        if idx > 88_000 {
            second_pass_energy += a * a;
        }
    }
    assert!(
        hit_slice2 && hit_slice3,
        "Live BPM jump 90->180 must not retroactively skip slices 2 or 3"
    );
    assert!(
        second_pass_energy > 1.0,
        "Looped Beat Machine zone should wrap and continue playing: energy={second_pass_energy:.4}"
    );
}

/// A short finite loop (`end - start < STFT_N = 512`) must exhaust after the exact
/// repeat count inside the 512-frame STFT analysis window instead of wrapping
/// indefinitely: rendering `[0..64)` with `count = 2` + silent tail must match an
/// unlooped 2-copy reference `[0..64, 0..64, 0...]` sample-for-sample (#1649).
#[test]
fn time_machine_pro_finite_short_loop_exhausts_without_extra_wraps_in_stft_window() {
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    let sample_fn = |i: u64| {
        if i < 64 {
            0.8 * (TAU * 750.0 * i as f64 / f64::from(RATE)).sin() as f32
        } else {
            0.0
        }
    };
    let mut looped_region = region_fn(&mut store, "tmpro-short-finite", 2048, 2048, sample_fn)
        .expect("short finite region");
    looped_region.loops = Some(std::sync::Arc::from(vec![Loop {
        start: 0,
        end: 64,
        count: 2, // 2 passes total = 128 frames, far shorter than the 512-frame STFT window
        crossfade: 0,
        until_release: false,
        ..Loop::default()
    }]));

    // Exact unrolled oracle: 2 copies of [0..64) followed by silence.
    let oracle_region = region_fn(&mut store, "tmpro-short-oracle", 2048, 2048, |i| {
        if i < 128 { sample_fn(i % 64) } else { 0.0 }
    })
    .expect("unlooped oracle region");

    let client = store.client();
    let spec = SourceModeSpec::TimeMachinePro(TimeMachineProSpec {
        speed: 1.0,
        keep_formants: false,
        formant_shift: 0.0,
        envelope_order: 0.5,
        out_rate: RATE,
    });
    let run = |region: Region| {
        let mut voice = Voice::allocate();
        voice.set_sample_rate(RATE);
        voice.start(start(region, 1.0, gate_env()));
        voice.set_rate_ratio(1.0);
        voice.configure_source_mode(Some(&spec));
        let mut scratch = Scratch::allocate();
        let mut out = vec![[0.0f32; 2]; 1024];
        for (idx, chunk) in out.chunks_mut(128).enumerate() {
            voice.render(&mut scratch, &client, (idx * 128) as u64, chunk);
        }
        out
    };

    let looped = run(looped_region);
    let oracle = run(oracle_region);
    let max_err = looped
        .iter()
        .zip(&oracle)
        .map(|(a, b)| (a[0] - b[0]).abs().max((a[1] - b[1]).abs()))
        .fold(0.0f32, f32::max);
    assert!(
        max_err < 1e-5,
        "finite short loop must match exact 2-pass unrolled oracle (no extra STFT wraps), max_err={max_err}"
    );
    let tail_peak = looped[512..]
        .iter()
        .map(|f| f[0].abs().max(f[1].abs()))
        .fold(0.0f32, f32::max);
    assert!(
        tail_peak < 1e-5,
        "post-exhaustion tail must stay silent, peak={tail_peak}"
    );
}

/// After wrapping around a loop seam, negative lookbehind (`cursor - STFT_HALF < loop_start`)
/// must stay inside the loop tail rather than rereading pre-loop attack material — even at
/// fractional speed where Hermite interpolation straddles sample boundaries (#1649).
#[test]
fn time_machine_pro_post_wrap_lookbehind_never_rereads_pre_loop_material() {
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    for (name, loop_end) in [("long-loop", 1200u64), ("short-loop", 760u64)] {
        let mut region = region_fn(&mut store, name, 2048, 2048, move |i| {
            if i < 600 || i >= loop_end {
                // Loud pre-loop attack and post-loop marker outside the loop body.
                0.9 * (TAU * 1500.0 * i as f64 / f64::from(RATE)).sin() as f32
            } else {
                // Silent loop body: any non-zero energy after wrap proves pre/post-loop bleed.
                0.0
            }
        })
        .expect("region");
        region.loops = Some(std::sync::Arc::from(vec![Loop {
            start: 600,
            end: loop_end,
            count: 0,
            crossfade: 0,
            until_release: false,
            ..Loop::default()
        }]));

        let client = store.client();
        let mut voice = Voice::allocate();
        voice.set_sample_rate(RATE);
        voice.start(start(region, 1.0, gate_env()));
        voice.set_rate_ratio(1.0);
        let spec = SourceModeSpec::TimeMachinePro(TimeMachineProSpec {
            speed: 0.73, // fractional speed so read_pos straddles sample boundaries
            keep_formants: false,
            formant_shift: 0.0,
            envelope_order: 0.5,
            out_rate: RATE,
        });
        voice.configure_source_mode(Some(&spec));

        let mut scratch = Scratch::allocate();
        let mut out = vec![[0.0f32; 2]; 4096];
        for (idx, chunk) in out.chunks_mut(128).enumerate() {
            voice.render(&mut scratch, &client, (idx * 128) as u64, chunk);
        }

        let attack_peak = out[..800]
            .iter()
            .map(|f| f[0].abs().max(f[1].abs()))
            .fold(0.0f32, f32::max);
        assert!(
            attack_peak > 0.3,
            "{name}: pre-loop attack must play initially (peak={attack_peak})"
        );

        // Past the initial transition (600 + 256 source frames / 0.73 speed ~= 1173 output frames),
        // multiple loop wraps occur across 1800..4096 and must stay strictly silent.
        let post_wrap_peak = out[1800..]
            .iter()
            .map(|f| f[0].abs().max(f[1].abs()))
            .fold(0.0f32, f32::max);
        assert!(
            post_wrap_peak < 1e-5,
            "{name}: post-wrap lookbehind reread pre-loop or post-loop material (peak={post_wrap_peak})"
        );
    }
}

/// After note release exits an `until_release` loop, cursor and STFT analysis must
/// agree on a subsequent active loop (preserving exit lookbehind for the first loop,
/// resetting repeats cleanly for the second loop, and wrapping seamlessly across the
/// second loop's boundaries without leaking into post-loop silence) (#1649).
#[test]
fn time_machine_pro_transitions_from_until_release_loop_to_second_loop_coherently() {
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    let make_region_with_second_loop = |store: &mut Store, name: &str, loop2_count: u32| {
        let mut region = region_fn(store, name, 3072, 3072, |i| match i {
            // Exact integer cycles per 500-frame loop at 48 kHz (96 Hz fundamental) so
            // loop wraps stay phase-continuous without spectral splitting.
            0..600 => 0.9 * (TAU * 2016.0 * i as f64 / f64::from(RATE)).sin() as f32,
            600..1100 => 0.7 * (TAU * 480.0 * i as f64 / f64::from(RATE)).sin() as f32,
            1600..2100 => 0.7 * (TAU * 1152.0 * i as f64 / f64::from(RATE)).sin() as f32,
            _ => 0.0,
        })
        .expect("two-loop region");
        region.loops = Some(std::sync::Arc::from(vec![
            Loop {
                start: 600,
                end: 1100,
                count: 0,
                crossfade: 0,
                until_release: true,
                ..Loop::default()
            },
            Loop {
                start: 1600,
                end: 2100,
                count: loop2_count,
                crossfade: 0,
                until_release: false,
                ..Loop::default()
            },
        ]));
        region
    };

    let mut env = gate_env();
    env.release = 48_000; // long release so the voice stays audible across the second loop
    let spec = SourceModeSpec::TimeMachinePro(TimeMachineProSpec {
        speed: 1.0,
        keep_formants: false,
        formant_shift: 0.0,
        envelope_order: 0.5,
        out_rate: RATE,
    });

    // (a) Infinite second loop after release: cursor and STFT must loop coherently at 1100 Hz
    // without dipping into the silent [2100..3072) tail or rereading the 2000 Hz attack.
    let region_inf = make_region_with_second_loop(&mut store, "tmpro-two-loops-inf", 0);
    let client = store.client();
    let mut voice = Voice::allocate();
    voice.set_sample_rate(RATE);
    voice.start(start(region_inf, 1.0, env));
    voice.set_rate_ratio(1.0);
    voice.configure_source_mode(Some(&spec));
    let mut scratch = Scratch::allocate();
    let mut out = vec![[0.0f32; 2]; 7680];
    for (idx, chunk) in out.chunks_mut(128).enumerate() {
        let now = (idx * 128) as u64;
        if now == 2560 {
            voice.release();
        }
        voice.render(&mut scratch, &client, now, chunk);
    }
    assert!(
        voice.is_active(),
        "infinite second loop must keep voice active well past release"
    );
    assert!(
        goertzel_power(&out[1536..2560], RATE, 480.0)
            > goertzel_power(&out[1536..2560], RATE, 2016.0) * 100.0,
        "held phase must stay in 480 Hz loop 0 with no 2016 Hz attack bleed"
    );
    let loop2_steady = &out[5120..7680];
    let p1152 = goertzel_power(loop2_steady, RATE, 1152.0);
    let p480 = goertzel_power(loop2_steady, RATE, 480.0);
    let p2016 = goertzel_power(loop2_steady, RATE, 2016.0);
    // Every 256-frame slice inside the sustained second loop must stay audible (no silent gaps from STFT reading past 2100).
    let min_rms = loop2_steady
        .chunks(256)
        .map(|c| (c.iter().map(|f| f[0] * f[0]).sum::<f32>() / c.len() as f32).sqrt())
        .fold(f32::INFINITY, f32::min);
    assert!(
        p1152 > 0.005 && p1152 > p480 * 50.0 && p1152 > p2016 * 50.0,
        "post-release second loop must sustain 1152 Hz cleanly (p1152={p1152:.6}, p480={p480:.6}, p2016={p2016:.6}, min_rms={min_rms:.4})"
    );
    assert!(
        min_rms > 0.10,
        "STFT window must wrap across second loop boundaries without dipping into post-loop silence (min_rms={min_rms:.4})"
    );

    // (b) Finite second loop (`count = 3`) after >= 3 wraps of loop 0: repeat counter must reset
    // for loop 1 so all 3 passes (1500 frames) play before exhausting cleanly to silence.
    let region_fin = make_region_with_second_loop(&mut store, "tmpro-two-loops-fin", 3);
    let client = store.client();
    let mut voice_fin = Voice::allocate();
    voice_fin.set_sample_rate(RATE);
    voice_fin.start(start(region_fin, 1.0, env));
    voice_fin.set_rate_ratio(1.0);
    voice_fin.configure_source_mode(Some(&spec));
    let mut out_fin = vec![[0.0f32; 2]; 7680];
    for (idx, chunk) in out_fin.chunks_mut(128).enumerate() {
        let now = (idx * 128) as u64;
        if now == 2560 {
            voice_fin.release();
        }
        voice_fin.render(&mut scratch, &client, now, chunk);
    }
    let fin_l1_power = goertzel_power(&out_fin[4096..5120], RATE, 1152.0);
    assert!(
        fin_l1_power > 0.005,
        "finite second loop must get its own 3 passes after loop 0 repeats (power={fin_l1_power:.6})"
    );
    let fin_tail_peak = out_fin[6400..]
        .iter()
        .map(|f| f[0].abs().max(f[1].abs()))
        .fold(0.0f32, f32::max);
    assert!(
        fin_tail_peak < 1e-4,
        "finite second loop must exhaust cleanly after 3 passes (tail_peak={fin_tail_peak})"
    );
}

/// When two tight loops (`A = [512, 768)` `until_release`, `B = [784, 864)`) fall inside the
/// same 512-frame STFT window right after release (`cursor = 640`, window `[384, 896)`),
/// samples left of `A.start` must still wrap through A's history (zero pre-loop bleed) while
/// samples at/past `B.end` simultaneously wrap through B respecting B's repeat limit (#1649).
#[test]
fn time_machine_pro_close_loop_spanning_window_preserves_exit_history_and_next_loop() {
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    let make_tight_region =
        |store: &mut Store, name: &str, loop_b_tone: bool, loop_b_count: u32| {
            let mut region = region_fn(store, name, 2048, 2048, |i| match i {
                // Loud pre-loop material in [0, 512); must never bleed after loop A wraps.
                0..512 => 0.95 * (TAU * 3000.0 * i as f64 / f64::from(RATE)).sin() as f32,
                // Loop A [512, 768) and gap [768, 784): strictly silent.
                512..784 => 0.0,
                // Loop B [784, 864) (80 frames): optional 1200 Hz (exact 2 cycles in 80 frames).
                784..864 if loop_b_tone => {
                    0.7 * (TAU * 1200.0 * i as f64 / f64::from(RATE)).sin() as f32
                }
                _ => 0.0,
            })
            .expect("tight two-loop region");
            region.loops = Some(std::sync::Arc::from(vec![
                Loop {
                    start: 512,
                    end: 768,
                    count: 0,
                    crossfade: 0,
                    until_release: true,
                    ..Loop::default()
                },
                Loop {
                    start: 784,
                    end: 864,
                    count: loop_b_count,
                    crossfade: 0,
                    until_release: false,
                    ..Loop::default()
                },
            ]));
            region
        };

    let mut env = gate_env();
    env.release = 48_000;
    let spec = SourceModeSpec::TimeMachinePro(TimeMachineProSpec {
        speed: 1.0,
        keep_formants: false,
        formant_shift: 0.0,
        envelope_order: 0.5,
        out_rate: RATE,
    });
    let mut scratch = Scratch::allocate();

    // (a) Silent A + silent B: release at frame 1152 (cursor = 640 after 2 wraps of A,
    // STFT window [384, 896) spans both A.start and B.end). Any pre-loop leak would
    // produce a non-zero spike; output after release must stay strictly silent.
    let region_zero = make_tight_region(&mut store, "tmpro-tight-zero-bleed", false, 0);
    let client = store.client();
    let mut voice_zero = Voice::allocate();
    voice_zero.set_sample_rate(RATE);
    voice_zero.start(start(region_zero, 1.0, env));
    voice_zero.set_rate_ratio(1.0);
    voice_zero.configure_source_mode(Some(&spec));
    let mut out_zero = vec![[0.0f32; 2]; 3072];
    for (idx, chunk) in out_zero.chunks_mut(128).enumerate() {
        let now = (idx * 128) as u64;
        if now == 1152 {
            voice_zero.release();
        }
        voice_zero.render(&mut scratch, &client, now, chunk);
    }
    let post_release_bleed = out_zero[1152..]
        .iter()
        .map(|f| f[0].abs().max(f[1].abs()))
        .fold(0.0f32, f32::max);
    assert!(
        post_release_bleed < 1e-5,
        "spanning transition window must map < A.start through A's tail, never pre-loop attack (peak={post_release_bleed})"
    );

    // (b) Loud 3000 Hz pre-loop, silent A, 1200 Hz infinite B: zero 3000 Hz bleed during
    // transition AND clean sustained 1200 Hz wrap inside B.
    let region_inf = make_tight_region(&mut store, "tmpro-tight-inf-b", true, 0);
    let client = store.client();
    let mut voice_inf = Voice::allocate();
    voice_inf.set_sample_rate(RATE);
    voice_inf.start(start(region_inf, 1.0, env));
    voice_inf.set_rate_ratio(1.0);
    voice_inf.configure_source_mode(Some(&spec));
    let mut out_inf = vec![[0.0f32; 2]; 4096];
    for (idx, chunk) in out_inf.chunks_mut(128).enumerate() {
        let now = (idx * 128) as u64;
        if now == 1152 {
            voice_inf.release();
        }
        voice_inf.render(&mut scratch, &client, now, chunk);
    }
    assert!(voice_inf.is_active(), "infinite tight loop B must sustain");
    let trans_p3000 = goertzel_power(&out_inf[1152..2048], RATE, 3000.0);
    assert!(
        trans_p3000 < 1e-5,
        "transition spanning window must not leak 3000 Hz pre-loop attack (p3000={trans_p3000:.8})"
    );
    let b_steady = &out_inf[2048..4096];
    let p1200 = goertzel_power(b_steady, RATE, 1200.0);
    let p3000 = goertzel_power(b_steady, RATE, 3000.0);
    let min_rms = b_steady
        .chunks(256)
        .map(|c| (c.iter().map(|f| f[0] * f[0]).sum::<f32>() / c.len() as f32).sqrt())
        .fold(f32::INFINITY, f32::min);
    assert!(
        p1200 > 0.01 && p1200 > p3000 * 100.0 && min_rms > 0.10,
        "tight loop B must wrap cleanly at 1200 Hz (p1200={p1200:.6}, p3000={p3000:.8}, min_rms={min_rms:.4})"
    );

    // (c) Finite B (`count = 4`, 4 * 80 = 320 frames): must play B cleanly without extra wraps
    // past the limit and exhaust to silence in the post-B tail.
    let region_fin = make_tight_region(&mut store, "tmpro-tight-fin-b", true, 4);
    let client = store.client();
    let mut voice_fin = Voice::allocate();
    voice_fin.set_sample_rate(RATE);
    voice_fin.start(start(region_fin, 1.0, env));
    voice_fin.set_rate_ratio(1.0);
    voice_fin.configure_source_mode(Some(&spec));
    let mut out_fin = vec![[0.0f32; 2]; 3584];
    for (idx, chunk) in out_fin.chunks_mut(128).enumerate() {
        let now = (idx * 128) as u64;
        if now == 1152 {
            voice_fin.release();
        }
        voice_fin.render(&mut scratch, &client, now, chunk);
    }
    let fin_b_power = goertzel_power(&out_fin[1408..1920], RATE, 1200.0);
    assert!(
        fin_b_power > 0.005,
        "finite tight loop B must play its 4 passes (p1200={fin_b_power:.6})"
    );
    let fin_tail_peak = out_fin[2560..]
        .iter()
        .map(|f| f[0].abs().max(f[1].abs()))
        .fold(0.0f32, f32::max);
    assert!(
        fin_tail_peak < 1e-4,
        "finite tight loop B must exhaust cleanly to silence (tail_peak={fin_tail_peak})"
    );
}

const SECOND: u64 = RATE as u64;

fn time_machines(speed: f64, grain_ms: f32) -> [SourceModeSpec; 3] {
    [
        SourceModeSpec::TimeMachine1(TimeMachine1Spec {
            speed,
            grain_ms,
            out_rate: RATE,
            ..Default::default()
        }),
        SourceModeSpec::TimeMachine2(TimeMachine2Spec {
            speed,
            grain_ms,
            out_rate: RATE,
            ..Default::default()
        }),
        SourceModeSpec::TimeMachinePro(TimeMachineProSpec {
            speed,
            keep_formants: true,
            formant_shift: 0.0,
            envelope_order: 0.5,
            out_rate: RATE,
        }),
    ]
}

/// A Time Machine voice moves through its sample at its own speed, and the
/// disk stream follows it: nothing is missing far past the pinned head, in
/// a loop or out of one.
#[test]
fn a_streamed_time_machine_voice_finds_its_sample_at_any_speed() {
    for (speed, loops) in [(2.0, false), (1.4, true), (0.5, false)] {
        for (i, spec) in time_machines(speed, 0.0).into_iter().enumerate() {
            let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
            let client = store.client();
            let name = format!("streamed-tm{i}-{speed}");
            let mut region = region_fn(&mut store, &name, 20 * SECOND, SECOND / 4, |n| {
                0.5 * noise(n)
            })
            .unwrap();
            if loops {
                region.loops = Region::pack_loops([Loop {
                    start: 2 * SECOND,
                    end: 4 * SECOND,
                    crossfade: 4_800,
                    count: 0,
                    alternating: false,
                    until_release: false,
                    tune_ratio: 1.0,
                }]);
            }
            // Resampled as a transposed note is, so the pitch and the speed differ.
            let mut voice = Voice::allocate();
            voice.start(start(region, 1.2, Ahdsr::GATE));
            voice.configure_source_mode(Some(&spec));
            let mut scratch = Scratch::allocate();
            for block in 0..8 * SECOND / 512 {
                let mut out = [[0.0; 2]; 512];
                voice.render(&mut scratch, &client, block * 512, &mut out);
                assert!(client.settle(std::time::Duration::from_secs(5)));
            }
            assert!(voice.is_active(), "{name}: ended early");
            assert_eq!(voice.missing_frames(), 0, "{name}: missing frames");
        }
    }
}

/// Streams each Time Machine, with short and long grains, for `seconds` through
/// a 20 s sample from `start_at`, and hands `check` the frames missing once the
/// start has loaded and the pages read.
fn stream_time_machines(
    (speed, step): (f64, f64),
    start_at: u64,
    looped: Loop,
    seconds: u64,
    check: impl Fn(usize, u64, u64),
) {
    for (i, spec) in time_machines(speed, 4.0)
        .into_iter()
        .chain(time_machines(speed, 100.0))
        .enumerate()
    {
        let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
        let client = store.client();
        let mut region = region_fn(&mut store, "streamed", 20 * SECOND, 1024, |n| {
            0.5 * noise(n)
        })
        .unwrap();
        region.start = start_at;
        region.loops = Region::pack_loops([looped]);
        let mut voice = Voice::allocate();
        voice.start(start(region, step, Ahdsr::GATE));
        voice.configure_source_mode(Some(&spec));
        let mut scratch = Scratch::allocate();
        let mut at_start = 0;
        for block in 0..seconds * SECOND / 512 {
            let mut out = [[0.0; 2]; 512];
            voice.render(&mut scratch, &client, block * 512, &mut out);
            assert!(client.settle(std::time::Duration::from_secs(5)));
            if block == 0 {
                at_start = voice.missing_frames();
            }
        }
        assert!(voice.is_active(), "engine {i}: ended early");
        check(
            i,
            voice.missing_frames() - at_start,
            client.stats().pages_read,
        );
    }
}

/// After a loop's last pass the voice plays on to the sample's end, and the
/// disk stream goes there with it. The loop ends with a page.
#[test]
fn a_streamed_time_machine_voice_finds_what_follows_a_counted_loop() {
    for count in [1, 2, 3] {
        let looped = Loop {
            start: 30 * 1024,
            end: 80 * 1024,
            count,
            ..Loop::default()
        };
        stream_time_machines((1.4, 1.2), 0, looped, 6, |i, missing, _| {
            assert_eq!(missing, 0, "engine {i}, {count} passes: missing frames");
        });
    }
}

/// A note may start inside its loop: later passes play the part before the
/// start, from the loop's own start whatever its crossfade.
#[test]
fn a_streamed_time_machine_voice_finds_a_loop_it_started_inside() {
    for crossfade in [0, 2 * SECOND] {
        let looped = Loop {
            start: 3 * SECOND,
            end: 8 * SECOND,
            crossfade,
            ..Loop::default()
        };
        stream_time_machines((1.0, 1.2), 7 * SECOND, looped, 7, |i, missing, _| {
            assert_eq!(
                missing, 0,
                "engine {i}, crossfade {crossfade}: missing frames"
            );
        });
    }
}

/// A grain still finishing at a loop's end does not make the voice fetch all
/// of the loop it has wrapped back into.
#[test]
fn a_streamed_time_machine_voice_wraps_without_fetching_its_whole_loop() {
    let looped = Loop {
        start: SECOND,
        end: 19 * SECOND,
        ..Loop::default()
    };
    stream_time_machines((2.0, 1.0), 18 * SECOND, looped, 1, |i, _, pages| {
        // Two seconds of sample are about 94 pages of the loop's 844.
        assert!(pages < 200, "engine {i}: read {pages} pages");
    });
}

/// A voice that speeds up is fetched for at its new speed from that block on.
#[test]
fn a_streamed_time_machine_voice_that_speeds_up_is_fetched_for_at_once() {
    for (i, spec) in time_machines(1.0, 0.0).into_iter().enumerate() {
        let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
        let client = store.client();
        let region =
            region_fn(&mut store, "faster", 20 * SECOND, 1024, |n| 0.5 * noise(n)).unwrap();
        let mut voice = Voice::allocate();
        voice.start(start(region, 1.0, Ahdsr::GATE));
        voice.configure_source_mode(Some(&spec));
        voice.set_speed(0.05);
        let mut scratch = Scratch::allocate();
        let mut missing = Vec::new();
        for block in 0..40 {
            if block == 8 {
                voice.set_speed(8.0);
            }
            let mut out = [[0.0; 2]; 512];
            voice.render(&mut scratch, &client, block * 512, &mut out);
            assert!(client.settle(std::time::Duration::from_secs(5)));
            missing.push(voice.missing_frames());
        }
        // The block that speeds up may read what is not loaded yet, no other.
        assert_eq!(missing[39], missing[8], "engine {i}: {missing:?}");
    }
}

/// A copied transient plays at the note's pitch, not the cursor's speed:
/// several octaves up it runs far ahead of the cursor and its grains.
#[test]
fn a_streamed_time_machine_voice_finds_the_transients_it_copies() {
    for (speed, step) in [(1.0, 32.0), (0.3, 32.0), (2.0, 12.0)] {
        let spec = SourceModeSpec::TimeMachine2(TimeMachine2Spec {
            speed,
            grain_ms: 8.0,
            transient_copy: true,
            out_rate: 96_000,
        });
        let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
        let client = store.client();
        // Loud for 12,000 frames of every 48,000.
        let onsets = |n| if n % 48_000 < 12_000 { 0.95 } else { 0.0 };
        let region = region_fn(&mut store, "onsets", 20 * SECOND, 1024, onsets).unwrap();
        let mut voice = Voice::allocate();
        voice.start(start(region, step, Ahdsr::GATE));
        voice.configure_source_mode(Some(&spec));
        let mut scratch = Scratch::allocate();
        let mut missing = Vec::new();
        for block in 0..200 {
            let mut out = [[0.0; 2]; 512];
            voice.render(&mut scratch, &client, block * 512, &mut out);
            assert!(client.settle(std::time::Duration::from_secs(5)));
            missing.push(voice.missing_frames());
        }
        assert!(voice.is_active(), "speed {speed}: ended early");
        // All but the first block, before anything is loaded.
        assert_eq!(missing[199], missing[0], "speed {speed}: {missing:?}");
    }
}
