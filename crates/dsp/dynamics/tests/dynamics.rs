use kontra_dsp_dynamics::{
    Compressor, CompressorSettings, Detector, Limiter, LimiterSettings, Transient,
    TransientSettings,
};

const RATE: u32 = 48_000;

fn sine(amplitude: f32, frames: usize) -> Vec<[f32; 2]> {
    (0..frames)
        .map(|i| {
            let v =
                amplitude * (i as f32 * 2.0 * std::f32::consts::PI * 1_000.0 / RATE as f32).sin();
            [v, v]
        })
        .collect()
}

fn gain(db: f32) -> f32 {
    10f32.powf(db / 20.0)
}

fn peak_db(io: &[[f32; 2]]) -> f32 {
    let p = io
        .iter()
        .map(|f| f[0].abs().max(f[1].abs()))
        .fold(0.0, f32::max);
    20.0 * p.log10()
}

fn settings() -> CompressorSettings {
    CompressorSettings {
        threshold_db: -20.0,
        ratio: 4.0,
        knee_db: 0.0,
        attack_ms: 1.0,
        release_ms: 100.0,
        makeup_db: 0.0,
        link: true,
        mix: 1.0,
        detector: Detector::Input,
        sidechain_hz: None,
    }
}

#[test]
fn a_steady_tone_settles_to_the_ratio() {
    // 0 dBFS peak, 20 dB over a -20 dB threshold at 4:1: 15 dB of reduction.
    let mut c = Compressor::new(settings(), RATE);
    let mut io = sine(1.0, RATE as usize);
    c.process(&mut io);
    let tail = io.get(RATE as usize / 2..).unwrap();
    let out = peak_db(tail);
    assert!(
        (out - -15.0).abs() < 0.5,
        "settled at {out} dB, expected -15"
    );
}

#[test]
fn attack_follows_its_time_constant() {
    let mut s = settings();
    s.attack_ms = 10.0;
    let mut c = Compressor::new(s, RATE);
    // A step 20 dB over: after one attack time, 1 - 1/e of the 15 dB.
    let frames = (s.attack_ms * 0.001 * RATE as f32) as usize;
    c.process(&mut vec![[1.0, 1.0]; frames]);
    let got = c.reduction()[0];
    let want = 15.0 * (1.0 - (-1.0f32).exp());
    assert!(
        (got - want).abs() < 0.2 * want,
        "reduction {got} dB after one attack, want {want}"
    );
}

#[test]
fn below_the_threshold_and_dry_mix_pass_unchanged() {
    let mut c = Compressor::new(settings(), RATE);
    let quiet = sine(0.05, 4_800);
    let mut io = quiet.clone();
    c.process(&mut io);
    assert_eq!(io, quiet);
    let mut s = settings();
    s.mix = 0.0;
    let mut dry = Compressor::new(s, RATE);
    let loud = sine(1.0, 4_800);
    let mut io = loud.clone();
    dry.process(&mut io);
    assert_eq!(io, loud);
}

#[test]
fn a_soft_knee_starts_below_the_threshold() {
    let mut s = settings();
    s.knee_db = 12.0;
    s.attack_ms = 0.0;
    let mut c = Compressor::new(s, RATE);
    // 3 dB under the threshold, inside the 12 dB knee.
    let level = 10f32.powf(-23.0 / 20.0);
    c.process(&mut vec![[level, level]; 64]);
    assert!(c.reduction()[0] > 0.0);
}

#[test]
fn the_limiter_never_passes_its_ceiling_and_releases() {
    let mut l = Limiter::new(
        LimiterSettings {
            input_db: 12.0,
            ceiling_db: -1.0,
            release_ms: 50.0,
            knee_db: 0.0,
            attack_ms: 0.0,
            smooth_ms: 0.0,
            slow: 0.0,
            lookahead_ms: 0.0,
            clip: true,
        },
        RATE,
    );
    let mut io = sine(1.0, RATE as usize / 4);
    l.process(&mut io);
    assert!(peak_db(&io) <= -1.0 + 1e-4, "peak {} dB", peak_db(&io));
    // After the loud part, a quiet tone comes back to its own level.
    let mut quiet = sine(0.01, RATE as usize);
    l.process(&mut quiet);
    let tail = quiet.get(RATE as usize / 2..).unwrap();
    let out = peak_db(tail);
    assert!((out - (-40.0 + 12.0)).abs() < 0.5, "quiet tail at {out} dB");
}

/// The Augmented Orchestra Maximizer: 2 ms lookahead, no clip.
#[test]
fn a_lookahead_limiter_turns_down_before_the_peak_without_clipping() {
    let s = LimiterSettings {
        input_db: 0.0,
        ceiling_db: -6.0,
        release_ms: 12.0,
        knee_db: 0.0,
        attack_ms: 0.0,
        smooth_ms: 10.0,
        slow: 0.1,
        lookahead_ms: 2.0,
        clip: false,
    };
    let mut l = Limiter::new(s, RATE);
    let mut io = vec![[0.1; 2]; 960];
    io.extend(vec![[1.0; 2]; 960]);
    l.process(&mut io);
    // 96 frames of delay; the last quiet frames out are already turned down.
    let (quiet, loud) = io.split_at(960 + 96);
    assert!(quiet[96..960].iter().all(|f| f[0] == 0.1));
    assert!(
        (quiet[1055][0] - 0.1 * gain(-6.0)).abs() < 1e-4,
        "{:?}",
        quiet[1055]
    );
    assert!(
        loud.iter().all(|f| f[0] <= gain(-6.0) + 1e-4),
        "{}",
        peak_db(loud)
    );
}

#[test]
fn silence_after_a_loud_tone_releases_to_exactly_zero() {
    let mut c = Compressor::new(settings(), RATE);
    c.process(&mut sine(1.0, RATE as usize / 10));
    assert!(c.reduction()[0] > 1.0);
    c.process(&mut vec![[0.0; 2]; RATE as usize * 4]);
    assert_eq!(c.reduction(), [0.0; 2]);
}

/// Kontakt 8's Transient Master core under tools/re/kemu.py at 48 kHz,
/// controls .9 .2 .6 without clip (attack 96, sustain −69, +1.2 dB), on
/// bursts of 1.2 and 0.05 every 1024 frames (v2 sampler-core dynamics tests).
#[test]
fn the_transient_shaper_matches_the_native_core() {
    let mut io: Vec<[f32; 2]> = (0..4096)
        .map(|n| {
            let env = if (n / 1024) % 2 == 0 { 1.2 } else { 0.05 };
            let n = f64::from(n);
            [
                (env * (n * 0.0576).sin()) as f32,
                (env * 0.5 * (n * 0.1305).cos()) as f32,
            ]
        })
        .collect();
    let s = TransientSettings {
        attack: 96.0,
        sustain: -69.0,
        gain_db: 1.2,
        clip: false,
    };
    Transient::new(s, RATE).process(&mut io);
    let native: [(usize, f32, f32); 9] = [
        (1, 0.369_388_13, 3.176_668_2),
        (10, 3.247_984_2, 0.756_784),
        (100, -2.667_317_2, 2.334_353_7),
        (1000, 3.002_772_6, 0.229_918_15),
        (1500, -0.117_230_52, 0.009_873_159),
        (2047, -0.071_667_75, -0.028_402_573),
        (2500, -0.991_985_9, 0.922_746),
        (3000, -0.081_362_96, -0.388_658_14),
        (4095, -0.008_966_117, 0.025_019_621),
    ];
    for (n, l, r) in native {
        for (got, want) in io[n].iter().zip([l, r]) {
            assert!(
                (got - want).abs() <= 2e-3 * want.abs().max(0.01),
                "{n}: {:?} vs {l} {r}",
                io[n]
            );
        }
    }
}

#[test]
fn a_feedback_detector_compresses_less_than_feed_forward_at_the_same_ratio() {
    let squash = |detector| {
        let mut c = Compressor::new(
            CompressorSettings {
                detector,
                ..settings()
            },
            RATE,
        );
        let mut io = sine(1.0, RATE as usize / 2);
        c.process(&mut io);
        c.reduction()[0]
    };
    let (forward, back) = (squash(Detector::Input), squash(Detector::Output));
    // 20 dB over at 4:1: 15 dB forward; the output it hears is lower, so less.
    assert!(
        (forward - 15.0).abs() < 0.5 && back > 1.0 && back < forward - 3.0,
        "{forward} {back}"
    );
}

#[test]
fn a_trigger_pulls_any_level_past_the_threshold_to_one_fixed_depth() {
    // -20 dB at 4:1: a fixed 15 dB, however far past the threshold.
    let settled = |amplitude: f32| {
        let mut c = Compressor::new(
            CompressorSettings {
                detector: Detector::Trigger,
                sidechain_hz: None,
                ..settings()
            },
            RATE,
        );
        let mut io = sine(amplitude, RATE as usize);
        c.process(&mut io);
        let tail = io.get(RATE as usize / 2..).unwrap_or_default();
        peak_db(tail) - 20.0 * amplitude.log10()
    };
    let (loud, soft) = (settled(1.0), settled(0.3));
    assert!(
        (loud - -15.0).abs() < 1.0 && (soft - -15.0).abs() < 1.0,
        "{loud} {soft}"
    );
}

/// Independent `f64` steady-state upward boost transfer oracle matching
/// `MultibandComp`'s soft-knee + `-72 dB` noise-floor gated upward law.
fn upward_boost_oracle_f64(
    level_db: f64,
    upward_threshold_db: f64,
    upward_ratio: f64,
    knee_db: f64,
    max_gain_db: f64,
) -> f64 {
    if upward_ratio <= 1.0 || max_gain_db <= 0.0 || level_db <= -72.0 {
        return 0.0;
    }
    let under = upward_threshold_db - level_db;
    let half_k = 0.5 * knee_db;
    let eff_under = if knee_db <= 0.0 {
        under.max(0.0)
    } else if under <= -half_k {
        0.0
    } else if under >= half_k {
        under
    } else {
        let t = under + half_k;
        (t * t) / (2.0 * knee_db)
    };
    let slope = 1.0 - 1.0 / upward_ratio;
    let raw = (eff_under * slope).min(max_gain_db);
    let gate = if level_db >= -66.0 {
        1.0
    } else {
        let t = ((level_db + 72.0) / 6.0).clamp(0.0, 1.0);
        t * t * (3.0 - 2.0 * t)
    };
    raw * gate
}

#[test]
fn multiband_ott_upward_matches_f64_oracle_and_preserves_silence() {
    use kontra_dsp_dynamics::{BandSettings, MultibandComp, MultibandSettings};

    // 1. Silence (exact 0.0) and sub--72 dB noise stay completely unboosted (zero hiss).
    let ott = MultibandSettings::ott(1.0, 1.0);
    let mut mb_silent = MultibandComp::new(ott, RATE);
    let mut zeros = vec![[0.0f32; 2]; RATE as usize / 2];
    mb_silent.process(&mut zeros);
    assert!(
        zeros.iter().all(|f| f[0] == 0.0 && f[1] == 0.0),
        "exact silence must remain exact zero"
    );
    assert_eq!(mb_silent.band_gain_reduction_db(), [0.0; 3]);
    assert_eq!(mb_silent.gain_reduction_db(), 0.0);

    // -80 dB tone (below -72 dB floor) receives zero upward boost.
    let mut mb_floor = MultibandComp::new(
        MultibandSettings {
            bands: [BandSettings {
                comp: CompressorSettings {
                    threshold_db: 0.0,
                    ratio: 1.0,
                    knee_db: 0.0,
                    attack_ms: 5.0,
                    release_ms: 40.0,
                    makeup_db: 0.0,
                    link: true,
                    mix: 1.0,
                    detector: Detector::Input,
                    sidechain_hz: None,
                },
                gain_db: 0.0,
                bypass: false,
                solo: false,
                upward_threshold_db: -30.0,
                upward_ratio: 4.0,
                upward_max_gain_db: 24.0,
            }; 3],
            ..MultibandSettings::default()
        },
        RATE,
    );
    let floor_amp = 10f32.powf(-80.0 / 20.0);
    let mut floor_io = sine(floor_amp, RATE as usize);
    mb_floor.process(&mut floor_io);
    let floor_out_db = peak_db(floor_io.get(RATE as usize / 2..).unwrap_or(&[]));
    assert!(
        (floor_out_db - (-80.0)).abs() < 0.25,
        "-80 dB signal below -72 dB floor must not be boosted: got {floor_out_db:.2} dB"
    );

    // 2. Differential f64 oracle check on mid band (600 Hz) across quiet, knee, and loud levels.
    let mut s = MultibandSettings {
        low_hz: 150.0,
        high_hz: 2500.0,
        output_db: 0.0,
        mix: 1.0,
        bands: [BandSettings::default(); 3],
    };
    for b in &mut s.bands {
        b.comp.threshold_db = -12.0;
        b.comp.ratio = 1.0; // isolate upward transfer curve
        b.comp.knee_db = 4.0;
        b.comp.attack_ms = 2.0;
        b.comp.release_ms = 25.0;
        b.gain_db = 0.0;
        b.upward_threshold_db = -30.0;
        b.upward_ratio = 4.0;
        b.upward_max_gain_db = 18.0;
    }
    for &in_db in &[-60.0_f64, -50.0, -40.0, -32.0, -20.0] {
        let amp = 10f64.powf(in_db / 20.0) as f32;
        let n = RATE as usize * 2;
        let mut io: Vec<[f32; 2]> = (0..n)
            .map(|i| {
                let x = amp * (std::f64::consts::TAU * 600.0 * i as f64 / RATE as f64).sin() as f32;
                [x, x]
            })
            .collect();
        let mut mb = MultibandComp::new(s, RATE);
        mb.process(&mut io);
        let tail = io.get(n / 2..).unwrap_or(&[]);
        let measured_boost = f64::from(peak_db(tail)) - in_db;
        // Peak detector on a sine wave tracks the amplitude envelope (~in_db, small release ripple).
        let want = upward_boost_oracle_f64(in_db, -30.0, 4.0, 4.0, 18.0);
        assert!(
            (measured_boost - want).abs() < 1.0,
            "in_db={in_db}: measured_boost={measured_boost:.2} dB vs oracle={want:.2} dB"
        );
    }

    // 3. Full OTT preset: quiet -52 dB mid tone gets boosted; loud -4 dB tone compresses downward.
    let mut mb_quiet = MultibandComp::new(ott, RATE);
    let mut quiet: Vec<[f32; 2]> = (0..RATE as usize * 2)
        .map(|i| {
            let amp = 10f32.powf(-52.0 / 20.0);
            let x = amp * (std::f64::consts::TAU * 600.0 * i as f64 / RATE as f64).sin() as f32;
            [x, x]
        })
        .collect();
    mb_quiet.process(&mut quiet);
    let quiet_gain = peak_db(quiet.get(RATE as usize..).unwrap_or(&[])) - (-52.0);
    assert!(
        quiet_gain > 8.0,
        "OTT should strongly boost quiet -52 dB mid tone: got +{quiet_gain:.2} dB"
    );
    assert!(
        mb_quiet.band_gain_reduction_db()[1] > 1.0,
        "OTT mid band should report positive upward gain: {:?}",
        mb_quiet.band_gain_reduction_db()
    );

    let mut mb_loud = MultibandComp::new(ott, RATE);
    let mut loud = sine(0.65, RATE as usize);
    mb_loud.process(&mut loud);
    assert!(
        mb_loud.gain_reduction_db() < -1.0,
        "OTT on loud signal must report negative downward GR: {}",
        mb_loud.gain_reduction_db()
    );

    // 4. Downward-only preset (upward_ratio = 1.0) stays bit-identical across runs & finite on hostile input.
    let base = MultibandSettings::default();
    let mut a = MultibandComp::new(base, RATE);
    let mut b = MultibandComp::new(base, RATE);
    let mut io_a = sine(0.5, 4096);
    let mut io_b = io_a.clone();
    a.process(&mut io_a);
    b.process(&mut io_b);
    assert_eq!(io_a, io_b);

    let mut hostile = vec![[10.0f32, -10.0]; 1024];
    hostile.extend(vec![[0.0; 2]; 1024]);
    let mut mb_hostile = MultibandComp::new(ott, RATE);
    mb_hostile.process(&mut hostile);
    assert!(
        hostile.iter().all(|f| f[0].is_finite() && f[1].is_finite()),
        "OTT output must stay finite under hostile input"
    );
}

#[test]
fn dynamics_processors_report_signed_gain_reduction_db() {
    use kontra_dsp_dynamics::{Gate, GateSettings};

    // Compressor: 0 dB at rest, negative dB under loud input.
    let mut c = Compressor::new(settings(), RATE);
    assert_eq!(c.gain_reduction_db(), 0.0);
    let mut io = sine(1.0, RATE as usize / 4);
    c.process(&mut io);
    assert!(
        c.gain_reduction_db() < -5.0,
        "compressor GR should be negative: {}",
        c.gain_reduction_db()
    );

    // Limiter: 0 dB at rest, negative dB when exceeding ceiling.
    let mut l = Limiter::new(
        LimiterSettings {
            input_db: 12.0,
            ceiling_db: -3.0,
            release_ms: 80.0,
            knee_db: 0.0,
            attack_ms: 0.0,
            smooth_ms: 0.0,
            slow: 0.0,
            lookahead_ms: 1.0,
            clip: true,
        },
        RATE,
    );
    assert_eq!(l.gain_reduction_db(), 0.0);
    let mut io_l = sine(1.0, RATE as usize / 4);
    l.process(&mut io_l);
    assert!(
        l.gain_reduction_db() < -5.0,
        "limiter GR should be negative: {}",
        l.gain_reduction_db()
    );

    // Gate: negative attenuation on silence below threshold, ~0 dB on loud input.
    let mut g = Gate::new(
        GateSettings {
            threshold_db: -20.0,
            range_db: -60.0,
            attack_ms: 1.0,
            hold_ms: 0.0,
            release_ms: 10.0,
            ..GateSettings::default()
        },
        RATE,
    );
    let mut quiet = vec![[1e-4_f32; 2]; RATE as usize / 4];
    g.process(&mut quiet);
    assert!(
        g.gain_reduction_db() < -10.0,
        "closed gate GR should be negative: {}",
        g.gain_reduction_db()
    );
    let mut loud = sine(0.8, RATE as usize / 4);
    g.process(&mut loud);
    assert!(
        g.gain_reduction_db() > -0.5,
        "open gate GR should return near 0 dB: {}",
        g.gain_reduction_db()
    );
}
