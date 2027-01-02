use kontra_dsp_reverb::{Fdn, Settings};

const RATE: u32 = 48_000;

fn settings(seconds: f32) -> Settings {
    Settings {
        seconds,
        size: 1.0,
        damping: 0.0,
        diffusion: 1.0,
        predelay_ms: 10.0,
        high_cut_hz: 20_000.0,
        low_shelf_db: 0.0,
        stereo: 1.0,
        modulation_ms: 0.0,
        modulation_hz: 0.0,
    }
}

/// Energy of `frames` in dB.
fn db(frames: &[[f32; 2]]) -> f32 {
    let e: f32 = frames.iter().map(|[l, r]| l * l + r * r).sum();
    10.0 * e.max(1e-30).log10()
}

#[test]
fn the_tail_falls_60_db_in_its_time_and_is_stereo_and_finite() {
    let mut fdn = Fdn::new(settings(1.0), RATE);
    let mut io = vec![[0.0f32; 2]; 3 * RATE as usize];
    io[0] = [1.0, 1.0];
    for block in io.chunks_mut(97) {
        fdn.process(block);
    }
    assert!(io.iter().flatten().all(|v| v.is_finite()));
    // Predelay: nothing before 10 ms.
    assert!(io[..479].iter().flatten().all(|&v| v == 0.0));
    let window = |s: f32| {
        let at = (s * RATE as f32) as usize;
        db(&io[at..at + 4800])
    };
    let fall = window(0.2) - window(1.2);
    assert!((50.0..70.0).contains(&fall), "fell {fall} dB in 1 s");
    let side: f32 = io[..RATE as usize].iter().map(|[l, r]| (l - r).abs()).sum();
    assert!(side > 1.0, "the tail is decorrelated");
}

fn run(fdn: &mut Fdn, frames: usize, impulse_at: Option<usize>) -> Vec<[f32; 2]> {
    let mut io = vec![[0.0f32; 2]; frames];
    if let Some(frame) = impulse_at.and_then(|at| io.get_mut(at)) {
        *frame = [1.0, 1.0];
    }
    for block in io.chunks_mut(97) {
        fdn.process(block);
    }
    io
}

#[test]
fn set_matches_new_once_the_tail_has_settled() {
    const RATE: u32 = 8_000;
    let mut before = settings(0.2);
    before.size = 1.5;
    let after = Settings {
        seconds: 0.8,
        size: 2.5,
        damping: 0.4,
        diffusion: 0.3,
        predelay_ms: 120.0,
        high_cut_hz: 6_000.0,
        low_shelf_db: -6.0,
        stereo: 0.5,
        modulation_ms: 0.0,
        modulation_hz: 0.0,
    };
    let mut live = Fdn::new(before, RATE);
    run(&mut live, RATE as usize, Some(0));
    // The old tail falls to silence (flushed to zero) well before this.
    run(&mut live, 12 * RATE as usize, None);
    live.set(after);
    let mut fresh = Fdn::new(after, RATE);
    // Past the 10 ms fade in and out, with the same input from here on.
    let (a, b) = (
        run(&mut live, RATE as usize, Some(RATE as usize / 4)),
        run(&mut fresh, RATE as usize, Some(RATE as usize / 4)),
    );
    let worst = a
        .iter()
        .zip(&b)
        .flat_map(|(x, y)| [x[0] - y[0], x[1] - y[1]])
        .fold(0.0f32, |m, d| m.max(d.abs()));
    assert!(worst < 1e-6, "differs by {worst}");
}

#[test]
fn a_changed_decay_time_changes_the_tail() {
    const RATE: u32 = 8_000;
    let window = |io: &[[f32; 2]]| db(&io[RATE as usize / 2..RATE as usize]);
    let mut fdn = Fdn::new(settings(0.2), RATE);
    run(&mut fdn, RATE as usize, Some(0));
    run(&mut fdn, 12 * RATE as usize, None);
    let short = window(&run(&mut fdn, 2 * RATE as usize, Some(0)));
    fdn.set(settings(2.0));
    // The window after the fade: the tail of the longer decay.
    let long = window(&run(&mut fdn, 2 * RATE as usize, Some(0)));
    assert!(long > short + 20.0, "short {short} dB, long {long} dB");
}

#[test]
fn a_sweep_of_the_decay_time_keeps_the_wet_level() {
    const RATE: u32 = 8_000;
    let block = RATE as usize / 400;
    let mut steady = Fdn::new(settings(2.0), RATE);
    let mut swept = Fdn::new(settings(2.0), RATE);
    run(&mut steady, RATE as usize / 2, Some(0));
    run(&mut swept, RATE as usize / 2, Some(0));
    // A new decay time every 2.5 ms block for a quarter second.
    let (mut a, mut b) = (Vec::new(), Vec::new());
    for i in 0..100 {
        a.extend(run(&mut steady, block, None));
        swept.set(settings(2.0 + i as f32 * 0.002));
        b.extend(run(&mut swept, block, None));
    }
    let (a, b) = (db(&a), db(&b));
    assert!((a - b).abs() < 1.0, "steady {a} dB, swept {b} dB");
}

#[test]
fn a_live_low_shelf_change_glides_without_a_step() {
    let mut same = Fdn::new(settings(2.0), RATE);
    let mut moved = Fdn::new(settings(2.0), RATE);
    run(&mut same, RATE as usize / 2, Some(0));
    run(&mut moved, RATE as usize / 2, Some(0));
    let mut louder = settings(2.0);
    louder.low_shelf_db = 12.0;
    moved.set(louder);
    let (a, b) = (run(&mut same, 4800, None), run(&mut moved, 4800, None));
    let diff: Vec<f32> = a.iter().zip(&b).map(|(x, y)| (x[0] - y[0]).abs()).collect();
    let settled = diff[2400..].iter().fold(0.0f32, |m, &d| m.max(d));
    // The first sample after the change moves by a sliver of the full step.
    assert!(
        diff[0] < 0.05 * settled,
        "{} at once, {settled} settled",
        diff[0]
    );
}

#[test]
fn modulation_moves_the_tail_and_keeps_its_decay() {
    let tail = |modulation_ms| {
        let mut fdn = Fdn::new(
            Settings {
                modulation_ms,
                modulation_hz: 2.0,
                ..settings(1.0)
            },
            RATE,
        );
        run(&mut fdn, 2 * RATE as usize, Some(0))
    };
    let (still, moving) = (tail(0.0), tail(0.25));
    assert!(moving.iter().flatten().all(|v| v.is_finite()));
    let window = |io: &[[f32; 2]], s: f32| {
        let at = (s * RATE as f32) as usize;
        db(&io[at..at + 4800])
    };
    let fall = window(&moving, 0.2) - window(&moving, 1.2);
    assert!((50.0..70.0).contains(&fall), "fell {fall} dB in 1 s");
    let apart: f32 = still[RATE as usize..]
        .iter()
        .zip(&moving[RATE as usize..])
        .map(|(a, b)| (a[0] - b[0]).abs())
        .sum();
    let level: f32 = still[RATE as usize..].iter().map(|a| a[0].abs()).sum();
    assert!(
        apart > 0.2 * level,
        "the swing changes the tail: {apart} vs {level}"
    );
}

/// The tail's energy per channel, for a unit impulse in both channels, is
/// `c·m/(1 − m)`, `m` the loop's power gain per pass at the lines' mean length
/// (51.36 ms at size 1) and `c` = 0.84 (−0.75 dB) within 1 dB over 0.5..4 s.
/// Translators that match a vendor's level (UVI's SparkVerb) rely on it.
#[test]
fn the_tail_energy_follows_the_loop_power() {
    for seconds in [0.5, 1.0, 2.0, 4.0] {
        let mut fdn = Fdn::new(settings(seconds), RATE);
        let mut io = vec![[0.0f32; 2]; (3.0 * seconds) as usize * RATE as usize];
        io[0] = [1.0, 1.0];
        for block in io.chunks_mut(97) {
            fdn.process(block);
        }
        let energy: f32 = io.iter().map(|[l, _]| l * l).sum();
        let m = 10f32.powf(-6.0 * 0.05136 / seconds);
        let off_db = 10.0 * (energy * (1.0 - m) / m).log10() + 0.75;
        assert!(off_db.abs() < 1.0, "{seconds} s: {off_db} dB");
    }
}

/// 1 s of noise, unswung then swung (modulation switched on at 0.5 s).
fn reference_render() -> Vec<[f32; 2]> {
    let s = Settings {
        damping: 0.4,
        diffusion: 0.7,
        stereo: 0.8,
        ..settings(2.0)
    };
    let mut fdn = Fdn::new(s, RATE);
    let mut seed = 0x6c07_8965_u32;
    let mut noise = || {
        seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        (seed >> 8) as f32 / (1u32 << 24) as f32 - 0.5
    };
    let mut io: Vec<[f32; 2]> = (0..RATE as usize).map(|_| [noise(), noise()]).collect();
    for (k, block) in io.chunks_mut(480).enumerate() {
        if k == 50 {
            fdn.set(Settings {
                modulation_ms: 1.5,
                modulation_hz: 0.8,
                ..s
            });
        }
        fdn.process(block);
    }
    io
}

/// Speed-ups stay within < 1e-5 max-abs and < -110 dB RMS of the pre-SIMD golden reference.
#[test]
fn the_reference_render_is_unchanged() {
    const GOLDEN_RMS: f64 = 1.3028392780e-01;
    const GOLDEN_POINTS: [(usize, [f32; 2]); 32] = [
        (750, [0.0_f32, 0.0_f32]),
        (2250, [-0.008_618_107_f32, -0.000_957_567_54_f32]),
        (3750, [0.046_578_445_f32, 0.038_287_316_f32]),
        (5250, [0.296_718_5_f32, 0.227_597_36_f32]),
        (6750, [0.059_192_415_f32, -0.233_801_96_f32]),
        (8250, [-0.047_692_44_f32, -0.156_145_83_f32]),
        (9750, [0.089_412_585_f32, 0.108_283_14_f32]),
        (11250, [-0.251_472_95_f32, 0.033_355_378_f32]),
        (12750, [-0.089_725_494_f32, 0.188_534_69_f32]),
        (14250, [-0.062_338_19_f32, 0.025_925_005_f32]),
        (15750, [-0.109_044_8_f32, 0.046_001_32_f32]),
        (17250, [-0.147_176_2_f32, 0.141_658_28_f32]),
        (18750, [-0.018_295_225_f32, -0.328_895_3_f32]),
        (20250, [0.002_910_687_1_f32, 0.022_466_132_f32]),
        (21750, [0.005_261_787_f32, -0.112_515_54_f32]),
        (23250, [-0.078_949_24_f32, 0.110_594_57_f32]),
        (24750, [-0.104_483_85_f32, 0.255_996_5_f32]),
        (26250, [-0.295_091_54_f32, 0.046_866_82_f32]),
        (27750, [0.055_602_286_f32, -0.078_544_54_f32]),
        (29250, [-0.085_182_734_f32, -0.127_905_89_f32]),
        (30750, [-0.034_515_93_f32, 0.056_333_23_f32]),
        (32250, [0.141_287_77_f32, 0.049_204_756_f32]),
        (33750, [0.135_795_95_f32, 0.055_644_967_f32]),
        (35250, [0.035_525_788_f32, 0.018_658_204_f32]),
        (36750, [-0.123_364_195_f32, 0.171_326_04_f32]),
        (38250, [0.041_733_1_f32, -0.078_857_11_f32]),
        (39750, [0.176_396_88_f32, 0.071_583_495_f32]),
        (41250, [0.068_326_69_f32, 0.012_791_014_f32]),
        (42750, [-0.121_376_224_f32, -0.058_499_083_f32]),
        (44250, [-0.118_145_63_f32, -0.149_348_2_f32]),
        (45750, [0.032_658_555_f32, -0.108_473_01_f32]),
        (47250, [0.098_192_51_f32, 0.110_934_5_f32]),
    ];

    let out = reference_render();
    let mut max_abs = 0.0f32;
    let mut err_sq = 0.0f64;
    let mut ref_sq = 0.0f64;
    for (idx, expected) in GOLDEN_POINTS {
        let got = out[idx];
        for c in 0..2 {
            let d = (got[c] - expected[c]).abs();
            max_abs = max_abs.max(d);
            err_sq += f64::from(d) * f64::from(d);
            ref_sq += f64::from(expected[c]) * f64::from(expected[c]);
        }
    }
    let rel_rms_db = 20.0 * (err_sq.max(1e-30).sqrt() / ref_sq.max(1e-30).sqrt()).log10();
    let full_rms = (out
        .iter()
        .flatten()
        .map(|&v| f64::from(v) * f64::from(v))
        .sum::<f64>()
        / (out.len() * 2) as f64)
        .sqrt();
    let rms_diff = (full_rms - GOLDEN_RMS).abs();
    assert!(
        max_abs < 1e-5 && rel_rms_db < -110.0 && rms_diff < 1e-6,
        "FDN golden parity failed: max_abs={max_abs:e}, rel_rms_db={rel_rms_db:.2} dB, rms_diff={rms_diff:e}"
    );
}
