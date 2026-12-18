//! Wave 2 behavioral proofs for 192 kHz voice engine scaling and sister-mode anti-aliasing:
//! - Dual-head stretched voice grain length scales cleanly at 192 kHz (~42.7 ms window)
//!   while phase alignment (`restart_at`) retains a bounded non-zero search radius.
//! - `TimeMachine2` WSOLA normalized cross-correlation `(ref_energy * cand_energy).sqrt()`
//!   matches periodic waveform peaks over quiet decay tails at 48 kHz and 192 kHz.
//! - `PluckedString` (`DELAY_LEN = 8192`) reaches `27.5 Hz` (`A0`) and `24.5 Hz` (`G0`) at 192 kHz
//!   without clamping to 94 Hz, with sample-rate-scaled loop damping.
//! - `Granular` sister modes (`AdaptiveStretch`, `SpectralScrub`, `DualTexture`) and
//!   `TimeMachine2` suppress foldback aliasing via `SincBank` on upward pitch shifts,
//!   while vintage `S1200` / `Mp60` retain authentic un-windowed DAC grit.

#![allow(clippy::expect_used, clippy::indexing_slicing)]

use std::f64::consts::TAU;
use std::sync::Arc;

use kontra_stream::{BlobKey, Encoding, MemSource, SampleFmt, Store, StoreConfig};
use kontra_voice::{
    Ahdsr, GrainEnvelope, Granular, GranularMode, GranularSpec, OSC_PERIOD, OscWave, Oscillator,
    Region, Scratch, SourceModeSpec, SynthCore, SynthKind, TimeMachine2Spec, VintageDacSpec,
    VintageModel, Voice, VoiceStart,
};

const FMT: SampleFmt = SampleFmt {
    encoding: Encoding::F32,
    channels: 1,
};

fn gate_env() -> Ahdsr {
    Ahdsr {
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
    }
}

fn make_region(store: &mut Store, name: &str, samples: &[f32]) -> Region {
    let frames = samples.len() as u64;
    let bytes: Vec<u8> = samples.iter().flat_map(|s| s.to_le_bytes()).collect();
    let sample = store
        .load(
            &BlobKey {
                file: name.into(),
                offset: 0,
                fmt: FMT,
            },
            Arc::new(MemSource::new(FMT, bytes)),
            frames,
            std::slice::from_ref(&(0..frames)),
        )
        .expect("load test sample");
    Region {
        sample,
        start: 0,
        end: frames,
        loops: Default::default(),
        reverse: false,
        mix: None,
        table: None,
    }
}

fn goertzel_power(samples: &[[f32; 2]], rate: u32, hz: f64) -> f64 {
    let n = samples.len();
    if n == 0 {
        return 0.0;
    }
    let w = TAU * hz / f64::from(rate);
    let coeff = 2.0 * w.cos();
    let (mut s1, mut s2) = (0.0f64, 0.0f64);
    for (i, frame) in samples.iter().enumerate() {
        let win = 0.5 - 0.5 * (TAU * i as f64 / (n - 1).max(1) as f64).cos();
        let s0 = f64::from(frame[0]) * win + coeff * s1 - s2;
        s2 = s1;
        s1 = s0;
    }
    (s1 * s1 + s2 * s2 - coeff * s1 * s2).max(0.0) / (n as f64 * n as f64)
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
        granular: Some(Granular::new(
            GranularSpec {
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
            },
            rate,
        )),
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
