use kontra_dsp_delay::{ModDelay, Phaser, PhaserSettings, Settings, Shelf};

const RATE: u32 = 48_000;
const IDENTITY: [[f32; 2]; 2] = [[1.0, 0.0], [0.0, 1.0]];

fn diagonal(g: f32) -> [[f32; 2]; 2] {
    [[g, 0.0], [0.0, g]]
}

fn echo() -> Settings {
    Settings {
        direct: 0.0,
        ms: 10.0,
        depth_ms: 0.0,
        second_head: false,
        input: IDENTITY,
        feedback: diagonal(0.5),
        output: IDENTITY,
        damping_hz: f32::INFINITY,
        low_cut_hz: 0.0,
        steep_low_cut: false,
        body: std::borrow::Cow::Borrowed(&[]),
        triangle_s: None,
        shape: std::borrow::Cow::Borrowed(&[]),
        noise: [0.0; 2],
        high_shelf: None,
        spread_ms: 0.0,
        lfo_hz: 0.0,
        phase: 0.0,
    }
}

fn impulse(frames: usize) -> Vec<[f32; 2]> {
    let mut io = vec![[0.0; 2]; frames];
    if let Some(first) = io.first_mut() {
        *first = [1.0, 1.0];
    }
    io
}

#[test]
fn an_echo_repeats_at_its_time_and_falls_by_the_feedback() {
    let mut d = ModDelay::new(echo(), RATE, 10.0);
    let mut io = impulse(1500);
    d.process(&mut io);
    let peaks: Vec<_> = io
        .iter()
        .enumerate()
        .filter(|(_, f)| f[0].abs() > 1e-4)
        .collect();
    assert_eq!(peaks.len(), 3, "{peaks:?}");
    for (k, (at, f)) in peaks.iter().enumerate() {
        assert_eq!(*at, 480 * (k + 1));
        assert!((f[0] - 0.5f32.powi(k as i32)).abs() < 1e-6 && f[0] == f[1]);
    }
}

#[test]
fn cross_feedback_ping_pongs_and_the_cuts_round_the_repeats() {
    let mut s = echo();
    (s.input, s.feedback) = ([[1.0, 0.0], [0.0, 0.0]], [[0.0, 0.5], [0.5, 0.0]]);
    let mut io = impulse(1000);
    ModDelay::new(s.clone(), RATE, 10.0).process(&mut io);
    assert!((io[480][0] - 1.0).abs() < 1e-6 && io[480][1] == 0.0);
    assert!((io[960][1] - 0.5).abs() < 1e-6 && io[960][0] == 0.0);

    s.damping_hz = 2000.0;
    let mut io = impulse(600);
    ModDelay::new(s.clone(), RATE, 10.0).process(&mut io);
    let tail: f32 = io[480..].iter().map(|f| f[0]).sum();
    assert!(
        io[480][0] < 0.5 && (tail - 1.0).abs() < 0.01,
        "a low-pass keeps DC"
    );

    s.low_cut_hz = 50.0;
    let mut io = impulse(48_000);
    ModDelay::new(s.clone(), RATE, 10.0).process(&mut io);
    let tail: f32 = io.iter().map(|f| f[0]).sum();
    assert!(tail.abs() < 0.01, "a high-pass takes DC out: {tail}");
}

#[test]
fn the_spread_splits_the_lines_and_the_shelf_cuts_only_the_highs() {
    let mut s = echo();
    s.feedback = diagonal(0.0);
    s.spread_ms = 1.0;
    let mut io = impulse(1000);
    ModDelay::new(s.clone(), RATE, 10.0).process(&mut io);
    assert!((io[432][0] - 1.0).abs() < 1e-6 && (io[528][1] - 1.0).abs() < 1e-6);

    s.spread_ms = 0.0;
    s.high_shelf = Some(Shelf {
        hz: 1000.0,
        gain_db: -10.0,
        slope: 0.75,
    });
    let mut io = impulse(4000);
    ModDelay::new(s.clone(), RATE, 10.0).process(&mut io);
    let dc: f32 = io.iter().map(|f| f[0]).sum();
    let nyquist: f32 = io
        .iter()
        .zip([1.0, -1.0].iter().cycle())
        .map(|(f, s)| f[0] * s)
        .sum();
    assert!((dc - 1.0).abs() < 1e-3, "the lows pass: {dc}");
    assert!(
        (nyquist.abs() - 10f32.powf(-0.5)).abs() < 0.01,
        "the highs fall 10 dB: {nyquist}"
    );
}

#[test]
fn a_new_time_glides_without_a_jump() {
    let mut d = ModDelay::new(echo(), RATE, 100.0);
    let mut tone: Vec<[f32; 2]> = (0..4800).map(|i| [(i as f32 * 0.01).sin(); 2]).collect();
    d.process(&mut tone[..2400]);
    d.set(Settings { ms: 50.0, ..echo() });
    d.process(&mut tone[2400..]);
    let jump = tone
        .windows(2)
        .skip(2400)
        .map(|w| (w[1][0] - w[0][0]).abs())
        .fold(0.0, f32::max);

    assert!(jump < 0.05, "largest step {jump}");
}

/// Test stimulus: `0.5 sin(0.05 n) + impulse` / `0.5 sin(0.031 n)`.
fn stimulus(n: usize) -> Vec<[f32; 2]> {
    (0..n)
        .map(|i| {
            let t = i as f64;
            [
                ((t * 0.05).sin() * 0.5 + if i == 0 { 1. } else { 0. }) as f32,
                ((t * 0.031).sin() * 0.5) as f32,
            ]
        })
        .collect()
}

/// Legacy Chorus and Flanger reference audio vectors at 48 kHz, wet output.
/// Chorus depth .6, speed 1.5 Hz, phase
/// .3: a zero base delay, so two heads a frame or two back, each smoothed by
/// 0.95. Flanger depth .7, feedback .6, 0.8 Hz, phase .4, colour 2.5 ms.
#[test]
fn legacy_chorus_and_flanger_land_near_the_native_vectors() {
    let near = |y: &[[f32; 2]], want: &[(usize, u32, u32)], tolerance: f32| {
        for &(i, l, r) in want {
            let w = [f32::from_bits(l), f32::from_bits(r)];
            let e = (y[i][0] - w[0]).abs().max((y[i][1] - w[1]).abs());
            assert!(e < tolerance, "frame {i}: {:?} vs {w:?}", y[i]);
        }
    };
    let chorus = Settings {
        direct: 0.0,
        ms: 0.0,
        depth_ms: 0.0,
        second_head: true,
        input: IDENTITY,
        feedback: diagonal(0.0),
        output: IDENTITY,
        damping_hz: 22_885.0,
        low_cut_hz: 0.0,
        steep_low_cut: false,
        body: std::borrow::Cow::Borrowed(&[]),
        triangle_s: None,
        shape: std::borrow::Cow::Borrowed(&[]),
        noise: [0.0; 2],
        high_shelf: None,
        spread_ms: 0.0,
        lfo_hz: 1.5,
        phase: 0.3 * 0.25,
    };
    let mut y = stimulus(2000);
    ModDelay::new(chorus.clone(), RATE, 0.0).process(&mut y);
    near(
        &y,
        &[
            (150, 0x3f6e9348, 0xbf87a26f),
            (777, 0x3f6c99aa, 0xbf6cf386),
            (1500, 0xbedffe9a, 0x3f1fce4e),
            (1999, 0xbf1aa44c, 0xbf4d2a8e),
        ],
        0.08,
    );
    let flanger = Settings {
        direct: 0.0,
        ms: 2.5,
        depth_ms: 0.7 * 50.0 / 48.0,
        second_head: false,
        input: IDENTITY,
        feedback: diagonal(-0.6 * 0.95),
        output: IDENTITY,
        damping_hz: f32::INFINITY,
        low_cut_hz: 0.0,
        steep_low_cut: false,
        body: std::borrow::Cow::Borrowed(&[]),
        triangle_s: None,
        shape: std::borrow::Cow::Borrowed(&[]),
        noise: [0.0; 2],
        high_shelf: None,
        spread_ms: 0.0,
        lfo_hz: 0.8,
        phase: 0.4 * 0.25,
    };
    let mut y = stimulus(2000);
    ModDelay::new(flanger, RATE, 2.5).process(&mut y);
    near(
        &y,
        &[
            (150, 0x3efd2f1d, 0x3dfad0db),
            (777, 0x3e93b433, 0x3dc530ac),
            (1500, 0xbe081447, 0xbe84e6f9),
            (1999, 0xbe4acd84, 0x3e0fa710),
        ],
        0.02,
    );
}

#[test]
fn a_phaser_with_feedback_notches_and_stays_bounded() {
    let s = PhaserSettings {
        stages: 4,
        triangle: false,
        hz: 292.8,
        spread_hz: 260.7,
        exponent: 1.5,
        feedback: 0.5 * 0.85,
        lfo_hz: 0.5,
        phase: 0.25,
    };
    let mut p = Phaser::new(s, RATE);
    let mut y = stimulus(RATE as usize);
    p.process(&mut y);
    let peak = y.iter().flatten().fold(0.0f32, |m, v| m.max(v.abs()));
    assert!(peak.is_finite() && peak < 4.0 && peak > 0.1, "peak {peak}");
}

#[test]
fn a_long_triangle_swept_chain_without_feedback_passes_every_frequency() {
    let s = PhaserSettings {
        stages: 24,
        triangle: true,
        hz: 3000.0,
        spread_hz: 3000.0,
        exponent: 1.35,
        feedback: 0.0,
        lfo_hz: 0.0,
        phase: 0.0,
    };
    // A frozen LFO: the chain is an allpass, so a steady sine keeps its level.
    for hz in [200.0f32, 2000.0, 9000.0] {
        let mut y: Vec<[f32; 2]> = (0..RATE as usize)
            .map(|i| [(std::f32::consts::TAU * hz * i as f32 / RATE as f32).sin(); 2])
            .collect();
        Phaser::new(s, RATE).process(&mut y);
        let peak = y
            .iter()
            .skip(RATE as usize / 2)
            .fold(0.0f32, |m, v| m.max(v[0].abs()));
        assert!((peak - 1.0).abs() < 0.01, "{hz} Hz: {peak}");
    }
}

#[test]
fn the_polynomial_sine_matches_libm() {
    for n in -40_000..40_000 {
        let cycles = f64::from(n) / 9_973.0;
        let err = (kontra_dsp_delay::sine(cycles) - (std::f64::consts::TAU * cycles).sin()).abs();
        assert!(err < 1e-7, "{cycles}: {err}");
    }
}

/// What a skipped stretch of silence leaves: idling `frames` lands the LFO,
/// the head's glide and the write point where processing silence would,
/// so the next note plays within -120 dB of an unskipped run.
#[test]
fn an_idled_chorus_plays_on_in_step_with_one_that_ran() {
    let mut s = echo();
    (s.ms, s.depth_ms, s.lfo_hz, s.phase, s.second_head) = (12.0, 4.0, 0.7, 0.25, true);
    s.feedback = diagonal(0.2);
    let (mut ran, mut idled) = (
        ModDelay::new(s.clone(), RATE, 12.0),
        ModDelay::new(s.clone(), RATE, 12.0),
    );
    for d in [&mut ran, &mut idled] {
        let mut io = impulse(RATE as usize);
        d.process(&mut io);
        // A new time while silent: the head glides there unheard.
        d.set(Settings {
            ms: 7.0,
            ..s.clone()
        });
    }
    let quiet = 30_011;
    let mut silence = vec![[0.0; 2]; quiet];
    ran.process(&mut silence);
    let tail = silence.iter().flatten().fold(0.0f32, |m, x| m.max(x.abs()));
    assert!(tail < 1e-7, "only silence is ever skipped: {tail}");
    idled.idle(quiet);
    let (mut a, mut b) = (impulse(RATE as usize / 2), impulse(RATE as usize / 2));
    ran.process(&mut a);
    idled.process(&mut b);
    let worst = (a.iter().flatten().zip(b.iter().flatten()))
        .map(|(x, y)| (x - y).abs())
        .fold(0.0f32, f32::max);
    assert!(worst < 1e-6, "{worst}");
}

/// Two modulated delays (one a flanger with a steep cut, one a chorus with
/// two heads, damping and a shelf) and both phasers on 2 s of noise, a
/// setting changed and a stretch idled on the way.
fn reference_render() -> Vec<[f32; 2]> {
    let chorus = Settings {
        ms: 7.0,
        depth_ms: 3.0,
        second_head: true,
        feedback: [[0.2, 0.1], [0.1, 0.2]],
        damping_hz: 6_000.0,
        low_cut_hz: 80.0,
        high_shelf: Some(Shelf {
            hz: 3_000.0,
            gain_db: -6.0,
            slope: 1.0,
        }),
        spread_ms: 1.5,
        lfo_hz: 1.3,
        phase: 0.3,
        ..echo()
    };
    let flanger = Settings {
        ms: 2.5,
        depth_ms: 1.8,
        feedback: diagonal(0.6),
        low_cut_hz: 120.0,
        steep_low_cut: true,
        body: std::borrow::Cow::Borrowed(&[]),
        triangle_s: None,
        shape: std::borrow::Cow::Borrowed(&[]),
        noise: [0.0; 2],
        lfo_hz: 0.7,
        phase: 0.4,
        ..echo()
    };
    let phaser = |triangle| PhaserSettings {
        stages: 6,
        triangle,
        hz: 600.0,
        spread_hz: 400.0,
        exponent: 1.5,
        feedback: 0.4,
        lfo_hz: 0.9,
        phase: 0.25,
    };
    // ANALOG's echo: a long line, unmodulated.
    let long = Settings {
        ms: 250.0,
        feedback: [[0.3, 0.15], [0.15, 0.3]],
        damping_hz: 5_000.0,
        low_cut_hz: 100.0,
        ..echo()
    };
    let mut delays = [
        ModDelay::new(chorus.clone(), RATE, 50.0),
        ModDelay::new(flanger, RATE, 50.0),
        ModDelay::new(long, RATE, 300.0),
    ];
    let mut phasers = [
        Phaser::new(phaser(false), RATE),
        Phaser::new(phaser(true), RATE),
    ];
    let mut seed = 0x9e37_79b9_u32;
    let mut noise = || {
        seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        (seed >> 8) as f32 / (1u32 << 24) as f32 - 0.5
    };
    let frames = 2 * RATE as usize;
    let mut out = Vec::with_capacity(5 * frames);
    for k in 0..frames / 512 {
        let input: Vec<[f32; 2]> = (0..512).map(|_| [noise(), noise()]).collect();
        if k == 60 {
            delays[0].set(Settings {
                ms: 11.0,
                lfo_hz: 2.1,
                ..chorus.clone()
            });
        }
        for d in &mut delays {
            let mut io = input.clone();
            if (100..110).contains(&k) {
                d.idle(io.len());
                io.fill([0.0; 2]);
            } else {
                d.process(&mut io);
            }
            out.extend(io);
        }
        for p in &mut phasers {
            let mut io = input.clone();
            p.process(&mut io);
            out.extend(io);
        }
    }
    out
}

/// FNV-1a over the output's bits.
fn bits_hash(x: &[[f32; 2]]) -> u64 {
    x.iter().flatten().fold(0xcbf2_9ce4_8422_2325, |h, v| {
        (h ^ u64::from(v.to_bits())).wrapping_mul(0x0100_0000_01b3)
    })
}

/// Speed-ups keep the sound bit for bit.
#[test]
fn the_reference_render_is_unchanged() {
    assert_eq!(
        bits_hash(&reference_render()),
        9_431_784_985_003_804_209,
        "render changed"
    );
}

/// Nanoseconds per frame of each effect in the reference (release, `--ignored`).
#[test]
#[ignore = "timing"]
fn delay_speed() {
    let started = std::time::Instant::now();
    let runs = 5;
    for _ in 0..runs {
        std::hint::black_box(reference_render());
    }
    let ns = started.elapsed().as_nanos() as f64 / f64::from(runs) / f64::from(10 * RATE);
    eprintln!(
        "delay: {ns:.1} ns per effect frame, {:.1} us per 512-frame block",
        ns * 0.512
    );
}

#[test]
fn the_line_bends_what_it_writes_and_its_noise_rides_on_sound() {
    static HALF: [f32; 3] = [-0.5, 0.0, 0.5];
    let s = Settings {
        feedback: diagonal(0.0),
        shape: std::borrow::Cow::Borrowed(&HALF),
        noise: [0.01, 1.0],
        ..echo()
    };
    let mut d = ModDelay::new(s.clone(), RATE, 50.0);
    let mut silent = vec![[0.0; 2]; 4800];
    d.process(&mut silent);
    assert!(silent.iter().all(|f| *f == [0.0; 2]));
    let mut tone: Vec<_> = (0..9600)
        .map(|i| [0.8 * (i as f32 * 0.13).sin(); 2])
        .collect();
    let input = tone.clone();
    d.process(&mut tone);
    // 480 frames on: the input at half, plus a little noise.
    let late = &tone[2400..9000];
    let (mut err, mut peak) = (0f32, 0f32);
    for (y, x) in late.iter().zip(&input[1920..]) {
        err = err.max((y[0] - 0.5 * x[0]).abs());
        peak = peak.max(y[0].abs());
    }
    assert!(
        (peak - 0.4).abs() < 0.03 && err > 1e-4 && err < 0.05,
        "{peak} {err}"
    );
}

#[test]
fn positive_high_shelf_with_high_feedback_decays_without_runaway() {
    // Reproduces City Hunter DualDelay: Feedback=0.98 with +7.52 dB boost.
    let s = Settings {
        ms: 280.0,
        input: [[0.98, 0.0], [0.0, 0.973]],
        feedback: [[0.98, 0.0], [0.0, 0.973]],
        damping_hz: 11_800.0,
        low_cut_hz: 244.0,
        high_shelf: Some(Shelf {
            hz: 973.0,
            gain_db: 7.52,
            slope: 0.26,
        }),
        ..echo()
    };
    let mut d = ModDelay::new(s, RATE, 500.0);
    let mut buf = vec![[0.0f32; 2]; RATE as usize * 15];
    for (i, frame) in buf.iter_mut().take(4800).enumerate() {
        let x = 0.5 * (i as f32 * 0.2).sin();
        *frame = [x, x];
    }
    for chunk in buf.chunks_mut(128) {
        d.process(chunk);
    }
    assert!(
        buf.iter().all(|f| f[0].is_finite() && f[1].is_finite()),
        "delay output must remain finite"
    );
    let peak = buf
        .iter()
        .fold(0.0f32, |m, f| m.max(f[0].abs()).max(f[1].abs()));
    let tail_peak = buf[buf.len() - 4800..]
        .iter()
        .fold(0.0f32, |m, f| m.max(f[0].abs()).max(f[1].abs()));
    assert!(peak < 4.0, "expected bounded peak, got {peak}");
    assert!(
        tail_peak < peak * 0.5,
        "expected decaying tail, got peak={peak} tail={tail_peak}"
    );
}

#[test]
fn replika_positive_high_shelf_applies_post_feedback_without_runaway() {
    use kontra_dsp_delay::ReplikaSettings;
    let base = Settings {
        ms: 60.0,
        input: [[0.95, 0.0], [0.0, 0.95]],
        feedback: [[0.95, 0.0], [0.0, 0.95]],
        damping_hz: 16_000.0,
        low_cut_hz: 40.0,
        direct: 0.0,
        ..echo()
    };
    let boosted = Settings {
        high_shelf: Some(Shelf {
            hz: 1200.0,
            gain_db: 8.0,
            slope: 0.5,
        }),
        ..base.clone()
    };
    let ext = ReplikaSettings {
        duck_amount: 0.0,
        duck_sense: 0.0,
        duck_release: 0.0,
        shuffle: 0.0,
        feel: 0.0,
        accent: 0.0,
        diffuse: false,
        diffuse_size: 0.0,
        diffuse_amount: 0.0,
        diffuse_dense: false,
    };
    let mut flat = ModDelay::new(base.clone(), RATE, 500.0);
    flat.set_replika(base, ext);
    let mut shelf = ModDelay::new(boosted.clone(), RATE, 500.0);
    shelf.set_replika(boosted, ext);
    let mut buf_flat = vec![[0.0f32; 2]; RATE as usize * 3];
    for (i, frame) in buf_flat.iter_mut().take(1024).enumerate() {
        let x = 0.25 * (i as f32 * 0.9).sin();
        *frame = [x, x];
    }
    let mut buf_shelf = buf_flat.clone();
    for (cf, cs) in buf_flat.chunks_mut(128).zip(buf_shelf.chunks_mut(128)) {
        flat.process(cf);
        shelf.process(cs);
    }
    let rms = |b: &[[f32; 2]]| -> f32 {
        (b.iter().map(|f| f[0] * f[0] + f[1] * f[1]).sum::<f32>() / (2.0 * b.len() as f32)).sqrt()
    };
    assert!(
        buf_shelf
            .iter()
            .all(|f| f[0].is_finite() && f[1].is_finite())
    );
    let peak_shelf = buf_shelf
        .iter()
        .fold(0.0f32, |m, f| m.max(f[0].abs()).max(f[1].abs()));
    assert!(peak_shelf < 4.0, "expected bounded peak, got {peak_shelf}");
    assert!(
        rms(&buf_shelf) > rms(&buf_flat) * 1.3,
        "positive high_shelf must boost Replika HF output (flat={}, shelf={})",
        rms(&buf_flat),
        rms(&buf_shelf)
    );
}

#[test]
fn a_lopsided_curve_keeps_both_signs_at_full_feedback() {
    let ext = kontra_dsp_delay::ReplikaSettings {
        duck_amount: 0.0,
        duck_sense: 0.0,
        duck_release: 0.0,
        shuffle: 0.0,
        feel: 0.5,
        accent: 0.5,
        diffuse: false,
        diffuse_size: 0.0,
        diffuse_amount: 0.0,
        diffuse_dense: false,
    };
    let s = Settings {
        feedback: IDENTITY,
        shape: std::borrow::Cow::Borrowed(&[-1.0, -0.6, 0.0, 0.55, 1.0]),
        ..echo()
    };
    let mut io = vec![[0.0; 2]; 480 * 21];
    io[0] = [0.01, -0.01];
    ModDelay::new_replika(s, ext, RATE, 10.0).process(&mut io);
    for c in 0..2 {
        let (first, last) = (io[480][c], io[480 * 20][c]);
        assert!(
            first != 0.0 && (last / first - 1.0).abs() < 1e-3,
            "channel {c}: {first} then {last}"
        );
    }
}
