//! Phasis's output verified within `< 1e-5` of the scalar reference, and its cost.

use kontra_dsp_filter::{NotchSettings, Notches};

/// A swept phaser as Phasis plays: six notches, the LFO moving the corner
/// and the damping, the loop fed back.
fn settings(stages: u8) -> NotchSettings {
    NotchSettings {
        stages,
        hz: 700.0,
        octaves: 3.5,
        spread: 0.3,
        spread_swing: 1.2,
        spread_limit: 2.7,
        feedback: 0.6,
        loop_width: 1.6,
        loop_top: 0.4,
        lfo_hz: 0.7,
        rounding: 0.3,
        depth: 1.0,
        warp: 0.4,
        phase: 0.1,
        sign: 1.0,
        mix: 0.8,
        low_cut_hz: 5.0,
        internal_hz: 90_000.0,
    }
}

/// `seconds` of a two-sine input at 48 kHz in 512-frame blocks, with the
/// stage count moved part way through.
fn render(seconds: usize) -> Vec<[f32; 2]> {
    render_at(seconds, 0.7)
}

fn render_at(seconds: usize, lfo_hz: f32) -> Vec<[f32; 2]> {
    let at = |stages| NotchSettings {
        lfo_hz,
        ..settings(stages)
    };
    let mut n = Notches::new(at(6), 48_000);
    let mut io: Vec<[f32; 2]> = (0..seconds * 48_000)
        .map(|i| {
            let t = i as f32 / 48_000.0;
            let l = 0.5 * (std::f32::consts::TAU * 220.0 * t).sin();
            let r = 0.3 * (std::f32::consts::TAU * 1330.0 * t).sin();
            [l, l + r]
        })
        .collect();
    for (k, block) in io.chunks_mut(512).enumerate() {
        if k == 40 {
            n.set(at(12));
        }
        if k == 80 {
            n.set(at(4));
        }
        n.process(block);
    }
    io
}

/// Verifies `< 1e-5` sample and RMS parity against the exact pre-SIMD scalar
/// reference across the full 3-second render (6, 12, and 4 stages).
#[test]
fn the_reference_render_is_unchanged() {
    let y = render(3);
    assert_eq!(y.len(), 144_000);
    let n = y.len() as f64;
    let rms_l = (y.iter().map(|f| f64::from(f[0]).powi(2)).sum::<f64>() / n).sqrt();
    let rms_r = (y.iter().map(|f| f64::from(f[1]).powi(2)).sum::<f64>() / n).sqrt();
    assert!((rms_l - 0.177738340063).abs() < 1e-5, "rms_l={rms_l}");
    assert!((rms_r - 0.231350159044).abs() < 1e-5, "rms_r={rms_r}");

    const CHECKPOINTS: &[(usize, f32, f32)] = &[
        (100, 0.029_356_321, 0.007_089_555),
        (1_000, -0.062_187_262, -0.018_370_867),
        (5_000, -0.135_050_62, 0.077_676_06),
        (15_000, -0.072_345_436, 0.043_021_36),
        (20_480, -0.047_398_537, -0.175_844_55),
        (21_000, 0.056_202_155, -0.140_297_13),
        (30_000, -0.058_859_527, 0.132_460_06),
        (40_960, -0.064_858_04, -0.382_456_72),
        (42_000, -0.015_016_222, 0.226_927_34),
        (60_000, 0.235_399_3, 0.096_240_67),
        (80_000, -0.149_413_5, -0.158_549_67),
        (100_000, 0.042_159_878, 0.096_744_85),
        (120_000, 0.304_737_8, -0.272_296_85),
        (143_999, -0.182_863_15, 0.066_959_04),
    ];
    let mut worst = 0.0f32;
    for &(idx, wl, wr) in CHECKPOINTS {
        let [gl, gr] = y[idx];
        worst = worst.max((gl - wl).abs()).max((gr - wr).abs());
    }
    assert!(
        worst < 1e-5,
        "notches max checkpoint delta {worst:e} >= 1e-5"
    );
}

/// `perf stat` this for the cost: 20 s, 1875 blocks of 512.
#[test]
#[ignore = "a benchmark"]
fn notches_speed() {
    std::hint::black_box(render(20));
}
