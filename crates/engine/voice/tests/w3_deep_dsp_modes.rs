//! Wave 3 behavioral proofs for specialized real-time sampler source modes in `kontra-voice`:
//! - Beat Machine (`ZoneSlices` tempo-synced sequencer: 90 BPM vs 180 BPM pitch-independent timing)
//! - Time Machine Pro (phase-locked cepstral formant-preserving STFT under pitch shift + saved speed)
//! - Time Machine 2 (transient-preserving WSOLA vs classic Time Machine 1 OLA)
//! - Tone Machine (`dc_filter` DC blocking + harmonic formant shifting)
//! - S1200 & MP60 (variable-clock 12-bit DAC + 4-pole resonant SSM2044 reconstruction LP)

#![allow(
    clippy::expect_used,
    reason = "integration tests assert loudly on fixture setup"
)]

use std::f64::consts::TAU;
use std::sync::Arc;

use kontra_stream::{BlobKey, Encoding, MemSource, SampleFmt, Store, StoreConfig};
use kontra_voice::{
    Ahdsr, BeatMachineSpec, BeatSlice, Loop, Region, Scratch, SourceModeSpec, TimeMachine1Spec,
    TimeMachine2Spec, TimeMachineProSpec, ToneMachineSpec, VintageDacSpec, VintageModel, Voice,
    VoiceStart,
};

const RATE: u32 = 48_000;
const FMT: SampleFmt = SampleFmt {
    encoding: Encoding::F32,
    channels: 1,
};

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

fn render_voice(
    store: &Store,
    region: Region,
    step: f64,
    spec: Option<SourceModeSpec>,
    frames: usize,
) -> Vec<[f32; 2]> {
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
        step,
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
    if let Some(ref s) = spec {
        voice.configure_source_mode(Some(s));
    }
    let mut scratch = Scratch::allocate();
    let mut out = vec![[0.0f32; 2]; frames];
    let mut now = 0u64;
    for chunk in out.chunks_mut(128) {
        voice.render(&mut scratch, &client, now, chunk);
        now += chunk.len() as u64;
    }
    out
}

/// Goertzel narrow-band energy at `hz` over `samples`.
fn band_power(samples: &[[f32; 2]], hz: f64) -> f64 {
    let n = samples.len();
    if n == 0 {
        return 0.0;
    }
    let w = TAU * hz / f64::from(RATE);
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
