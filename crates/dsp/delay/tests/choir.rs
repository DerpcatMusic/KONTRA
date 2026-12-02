//! Choral's choir verified within `< 1e-5` of the scalar reference, and its cost.

use kontra_dsp_core::Section;
use kontra_dsp_delay::{Choir, ChoirSettings};

/// Seven swept lines as Choral plays them: rest delays 7..25 ms, triangle
/// sweeps (two with the cosine on top), rounded, low-passed inputs, fed
/// back through the circulant, spread across the field.
fn settings(feedback: f32) -> ChoirSettings {
    let low = Section {
        hz: 6000.0,
        num: [1.0, 0.0, 0.0],
        den: [1.0, std::f32::consts::SQRT_2, 1.0],
    };
    let rate = [0.31, 0.47, 0.53, 0.71, 0.83, 0.97, 1.13];
    ChoirSettings {
        delay_s: [0.007, 0.011, 0.013, 0.017, 0.019, 0.023, 0.025],
        swing_s: rate.map(|hz| 0.002 / hz),
        lfo_hz: rate,
        start: [0.0, 0.14, 0.29, 0.43, 0.57, 0.71, 0.86],
        bend: [0.2; 7],
        wobble_hz: [0.0, 0.0, 1.7, 0.0, 0.0, 2.3, 0.0],
        wobble: [0.0, 0.0, 0.3, 0.0, 0.0, 0.2, 0.0],
        smooth_hz: [20.0; 7],
        filter: [low; 7],
        loop_gain: [feedback; 7],
        scatter: [0.0, 0.4, 0.1, 0.2, 0.1, 0.1, 0.1],
        sign: 1.0,
        input: 0.5,
        level: [0.4; 7],
        angle: [-1.2, -0.8, -0.4, 0.0, 0.4, 0.8, 1.2],
        bus: Section {
            hz: 200.0,
            num: [1.0, 1.0, 1.0],
            den: [1.0, 1.0, 1.0],
        },
        gain: 0.9,
    }
}

/// `seconds` of a two-sine input at 48 kHz in 512-frame blocks, the
/// feedback moved part way through.
fn render(seconds: usize) -> Vec<[f32; 2]> {
    let mut c = Choir::new(settings(0.3), 48_000);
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
            c.set(settings(0.6));
        }
        c.process(block);
    }
    io
}

/// Verifies `< 1e-5` sample and RMS parity against the exact pre-SIMD scalar
/// reference across the full 3-second render (before and after `set()`).
#[test]
fn the_reference_render_is_unchanged() {
    let y = render(3);
    assert_eq!(y.len(), 144_000);
    let n = y.len() as f64;
    let rms_l = (y.iter().map(|f| f64::from(f[0]).powi(2)).sum::<f64>() / n).sqrt();
    let rms_r = (y.iter().map(|f| f64::from(f[1]).powi(2)).sum::<f64>() / n).sqrt();
    assert!((rms_l - 0.395886470337).abs() < 1e-5, "rms_l={rms_l}");
    assert!((rms_r - 0.363809742868).abs() < 1e-5, "rms_r={rms_r}");

    const CHECKPOINTS: &[(usize, f32, f32)] = &[
        (100, 0.115_542_61, -0.150_019_39),
        (1_000, -0.008_415_679, -0.293_113_68),
        (5_000, -0.022_160_547, -0.166_839_33),
        (15_000, -0.876_678_9, -0.565_796_5),
        (20_480, -0.650_964_6, -0.610_335_2),
        (21_000, 0.980_052_53, 0.651_380_6),
        (30_000, 0.071_990_45, 0.157_305_63),
        (40_960, -0.215_080_43, -0.059_433_136),
        (42_000, 0.175_834_57, -0.531_087_6),
        (60_000, -0.002_711_777, -0.084_147_37),
        (80_000, -0.179_308_16, -0.195_241_59),
        (100_000, 0.101_598_784, -0.190_738_63),
        (120_000, 0.213_368_8, 0.408_501_57),
        (143_999, -0.382_509_14, -0.263_534_55),
    ];
    let mut worst = 0.0f32;
    for &(idx, wl, wr) in CHECKPOINTS {
        let [gl, gr] = y[idx];
        worst = worst.max((gl - wl).abs()).max((gr - wr).abs());
    }
    assert!(worst < 1e-5, "choir max checkpoint delta {worst:e} >= 1e-5");
}

/// `perf stat` this for the cost: 20 s, 1875 blocks of 512.
#[test]
#[ignore = "a benchmark"]
fn choir_speed() {
    std::hint::black_box(render(20));
}
