#![cfg(test)]

use kontra_dsp_reverb::{Network, Settings};
use kontra_law::ReverbNetwork;

const RATE: u32 = 48_000;

/// A small network: 31 lines on an m-sequence (x⁵ + x² + 1), two units a side.
fn law() -> &'static ReverbNetwork {
    let mut sequence = [0u8; 31];
    let mut s = 1u8;
    for bit in &mut sequence {
        *bit = s & 1;
        s = (s >> 1) | ((s ^ (s >> 2)) & 1) << 4;
    }
    let pad =
        |pairs: &[(u8, f32)]| std::array::from_fn(|i| pairs.get(i).copied().unwrap_or((0, 0.0)));
    let tap = |a: u8| {
        std::array::from_fn(|i| (a + i as u8 * 3, if i % 2 == 0 { 0.4 } else { -0.4 }, 0.3))
    };
    Box::leak(Box::new(ReverbNetwork {
        growth: std::array::from_fn(|i| 20.0 + i as f32 * 3.0),
        offset: std::array::from_fn(|i| 40.0 + i as f32 * 17.0),
        sequence,
        inputs: [
            pad(&[(0, 1.0), (2, -1.0), (4, 1.0)]),
            pad(&[(1, 1.0), (3, -1.0), (5, 1.0)]),
        ],
        inject_lead: 0,
        taps: [tap(6), tap(7)],
        units: [[29, 37, 41], [43, 47, 53], [59, 61, 67], [71, 73, 79]],
        unit_count: 2,
        unit_feedback: 0.9,
        hf: [0.5, 0.95, 0.27],
        level: [4.0, 0.5],
        shelf_hz: 200.0,
        rate: 44_100.0,
        max_rate: 48_000.0,
        glide_s: [0.05, 0.2],
    }))
}

fn settings(size: f32) -> Settings {
    Settings {
        seconds: 4.0,
        size,
        damping: 0.3,
        diffusion: 0.5,
        predelay_ms: 0.0,
        high_cut_hz: 20_000.0,
        low_shelf_db: 0.0,
        stereo: 1.0,
        modulation_ms: 0.0,
        modulation_hz: 0.0,
    }
}

fn run(n: &mut Network, frames: usize, impulse: bool) -> Vec<[f32; 2]> {
    let mut io = vec![[0.0f32; 2]; frames];
    if impulse {
        io[0] = [1.0, 1.0];
    }
    for block in io.chunks_mut(64) {
        n.process(block);
    }
    io
}

/// RMS of each millisecond, dB.
fn ms_levels(x: &[[f32; 2]]) -> Vec<f32> {
    x.chunks(RATE as usize / 1000)
        .map(|c| {
            let e = c.iter().map(|f| f[0] * f[0] + f[1] * f[1]).sum::<f32>() / c.len() as f32;
            10.0 * (e + 1e-30).log10()
        })
        .collect()
}

/// A size change rides the tail: the lines glide to their new lengths, the
/// wet output never fades out around it (Kontakt's Reverb, P5.33 oracle).
#[test]
fn a_live_size_change_glides_through_the_tail() {
    let mut n = Network::new(law(), settings(1.0), RATE);
    let before = run(&mut n, RATE as usize / 2, true);
    let level = ms_levels(&before[before.len() - 4800..])
        .iter()
        .sum::<f32>()
        / 100.0;
    n.set(settings(2.0));
    let after = run(&mut n, RATE as usize / 4, false);
    assert!(after.iter().flatten().all(|v| v.is_finite()));
    let low = ms_levels(&after[..2400])
        .into_iter()
        .fold(f32::MAX, f32::min);
    assert!(low > level - 12.0, "dips to {low} dB from {level} dB");
    // Mid-glide a change back starts from where the lines are, still no dip.
    n.set(settings(1.0));
    let back = run(&mut n, RATE as usize / 20, false);
    let low = ms_levels(&back).into_iter().fold(f32::MAX, f32::min);
    assert!(low > level - 24.0, "dips to {low} dB from {level} dB");
}

/// What a skipped stretch of silence leaves: idling lands the modulation,
/// the glides and (above the law's rate) the resampler's phase where
/// processing silence would, so the next note's tail matches an unskipped run.
#[test]
fn an_idled_network_plays_on_in_step_with_one_that_ran() {
    for rate in [48_000, 96_000] {
        let s = Settings {
            seconds: 0.3,
            modulation_ms: 3.0,
            modulation_hz: 0.7,
            ..settings(1.0)
        };
        let (mut ran, mut idled) = (Network::new(law(), s, rate), Network::new(law(), s, rate));
        let block =
            |n: &mut Network, io: &mut [[f32; 2]]| io.chunks_mut(64).for_each(|b| n.process(b));
        for n in [&mut ran, &mut idled] {
            let mut io = vec![[0.0; 2]; 3 * rate as usize];
            io[0] = [1.0, 1.0];
            block(n, &mut io);
            // A new size while silent: the lines glide there unheard.
            n.set(settings(1.5));
        }
        let quiet = 20_011;
        block(&mut ran, &mut vec![[0.0; 2]; quiet]);
        let mut scratch = vec![[0.0; 2]; quiet];
        scratch.chunks_mut(64).for_each(|b| idled.idle(b));
        let mut a = vec![[0.0; 2]; rate as usize / 2];
        a[0] = [1.0, 1.0];
        let mut b = a.clone();
        block(&mut ran, &mut a);
        block(&mut idled, &mut b);
        let worst = (a.iter().flatten().zip(b.iter().flatten()))
            .map(|(x, y)| (x - y).abs())
            .fold(0.0f32, f32::max);
        assert!(worst < 1e-6, "{rate}: {worst}");
    }
}

/// A modulated four-unit network on 2 s of noise, its settings moved half
/// way: the reference render that every speed-up must reproduce.
fn reference_render() -> Vec<[f32; 2]> {
    render(Box::leak(Box::new(ReverbNetwork {
        unit_count: 4,
        ..*law()
    })))
}

/// The reference with the input landing short of every line's reads and
/// units longer than a span.
fn far_input_render() -> Vec<[f32; 2]> {
    render(far_input_law())
}

fn far_input_law() -> &'static ReverbNetwork {
    Box::leak(Box::new(ReverbNetwork {
        inject_lead: 150,
        units: [
            [89, 97, 101],
            [103, 107, 109],
            [113, 127, 131],
            [137, 139, 149],
        ],
        unit_count: 3,
        ..*law()
    }))
}

/// The far-input reference swung so wide that lines read past their rings'
/// ends, onto frames just written (as Room B's line 7 does natively).
fn wrapping_render() -> Vec<[f32; 2]> {
    render_swung(far_input_law(), 2.0, [4.0, 4.0])
}

/// 2 s of noise through `law`, its size and damping changed at 0.96 s.
fn render(law: &'static ReverbNetwork) -> Vec<[f32; 2]> {
    render_swung(law, 2.0, [1.0, 1.4])
}

/// [`render`] with the lines' swing at `modulation_ms`, its size `sizes[0]`
/// and then `sizes[1]`.
fn render_swung(law: &'static ReverbNetwork, modulation_ms: f32, sizes: [f32; 2]) -> Vec<[f32; 2]> {
    let s = Settings {
        seconds: 2.5,
        damping: 0.6,
        predelay_ms: 12.0,
        high_cut_hz: 9_000.0,
        low_shelf_db: -4.0,
        stereo: 0.7,
        modulation_ms,
        modulation_hz: 0.6,
        ..settings(sizes[0])
    };
    let mut n = Network::new(law, s, RATE);
    let mut seed = 0x2545_f491_u32;
    let mut noise = || {
        seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        (seed >> 8) as f32 / (1u32 << 24) as f32 - 0.5
    };
    let mut io: Vec<[f32; 2]> = (0..2 * RATE as usize).map(|_| [noise(), noise()]).collect();
    for (k, block) in io.chunks_mut(512).enumerate() {
        if k == 90 {
            n.set(Settings {
                size: sizes[1],
                damping: 0.2,
                ..s
            });
        }
        n.process(block);
    }
    io
}

/// Verifies `< 1e-5` max-abs and `< -110 dB` relative RMS against pre-SIMD golden checkpoints.
fn assert_golden_parity(
    label: &str,
    out: &[[f32; 2]],
    golden_rms: f64,
    points: &[(usize, [f32; 2])],
) {
    let mut max_abs = 0.0f32;
    let mut err_sq = 0.0f64;
    let mut ref_sq = 0.0f64;
    for &(idx, expected) in points {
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
    let rms_diff = (full_rms - golden_rms).abs();
    assert!(
        max_abs < 1e-5 && rel_rms_db < -110.0 && rms_diff < 1e-6,
        "{label} golden parity failed: max_abs={max_abs:e}, rel_rms_db={rel_rms_db:.2} dB, rms_diff={rms_diff:e}"
    );
}

/// Speed-ups stay within < 1e-5 max-abs and < -110 dB RMS of the pre-SIMD golden references.
#[test]
fn the_reference_render_is_unchanged() {
    const REF_POINTS: [(usize, [f32; 2]); 32] = [
        (1500, [0.0_f32, 0.0_f32]),
        (4500, [0.005_395_095_f32, 0.019_092_068_f32]),
        (7500, [-0.040_009_57_f32, -0.026_173_294_f32]),
        (10500, [-0.015_143_119_f32, 0.000_476_563_87_f32]),
        (13500, [0.051_807_7_f32, 0.023_688_06_f32]),
        (16500, [-0.041_319_4_f32, -0.027_685_894_f32]),
        (19500, [-0.008_142_762_f32, 0.001_569_218_8_f32]),
        (22500, [0.019_225_286_f32, 0.015_724_592_f32]),
        (25500, [-0.009_859_348_f32, 0.027_805_796_f32]),
        (28500, [-0.026_930_828_f32, -0.046_368_156_f32]),
        (31500, [0.011_776_563_f32, 0.003_345_738_2_f32]),
        (34500, [0.042_680_82_f32, 0.027_473_204_f32]),
        (37500, [-0.023_630_843_f32, -0.000_558_881_2_f32]),
        (40500, [0.057_489_924_f32, 0.021_878_662_f32]),
        (43500, [0.017_394_91_f32, 0.050_897_114_f32]),
        (46500, [0.008_798_869_f32, -0.010_396_095_f32]),
        (49500, [-0.008_992_678_5_f32, 0.028_935_697_f32]),
        (52500, [-0.022_420_421_f32, 0.002_592_881_7_f32]),
        (55500, [-0.002_692_164_f32, 0.002_045_117_3_f32]),
        (58500, [0.002_842_645_6_f32, 0.020_584_08_f32]),
        (61500, [0.004_240_097_5_f32, 0.013_278_495_f32]),
        (64500, [0.001_466_824_1_f32, -0.000_590_206_9_f32]),
        (67500, [-0.009_115_262_f32, 0.051_804_077_f32]),
        (70500, [0.020_065_53_f32, -0.035_985_04_f32]),
        (73500, [0.014_968_616_f32, 0.014_649_806_f32]),
        (76500, [-0.005_969_941_6_f32, 0.014_132_653_f32]),
        (79500, [0.006_129_937_2_f32, 0.005_195_217_7_f32]),
        (82500, [-0.025_363_864_f32, -0.004_802_411_f32]),
        (85500, [0.012_342_409_f32, 0.033_207_484_f32]),
        (88500, [-0.002_958_126_6_f32, 0.030_044_9_f32]),
        (91500, [-0.012_978_418_f32, 0.005_597_375_f32]),
        (94500, [0.048_096_616_f32, 0.012_457_593_f32]),
    ];
    const FAR_POINTS: [(usize, [f32; 2]); 32] = [
        (1500, [0.0_f32, 0.0_f32]),
        (4500, [-0.004_035_283_3_f32, 0.000_294_165_37_f32]),
        (7500, [0.005_630_769_3_f32, 0.031_069_493_f32]),
        (10500, [0.037_791_483_f32, 0.018_379_688_f32]),
        (13500, [5.832_667_7e-5_f32, 0.014_359_771_f32]),
        (16500, [-0.034_164_898_f32, -0.037_992_92_f32]),
        (19500, [-0.027_061_231_f32, -0.045_963_623_f32]),
        (22500, [0.061_516_41_f32, 0.006_103_709_3_f32]),
        (25500, [-0.023_287_967_f32, 0.005_041_792_f32]),
        (28500, [0.021_108_348_f32, 0.012_150_083_f32]),
        (31500, [0.001_793_321_6_f32, 0.004_055_265_3_f32]),
        (34500, [-0.009_588_385_f32, -0.030_819_16_f32]),
        (37500, [0.014_624_296_f32, 0.011_739_817_f32]),
        (40500, [0.023_993_425_f32, -0.012_843_333_f32]),
        (43500, [0.028_727_5_f32, 0.056_893_945_f32]),
        (46500, [-0.001_052_372_2_f32, -0.028_698_342_f32]),
        (49500, [0.035_306_11_f32, 0.082_829_47_f32]),
        (52500, [-0.071_711_71_f32, 0.013_363_629_f32]),
        (55500, [-0.036_114_655_f32, -0.012_189_065_f32]),
        (58500, [-0.003_216_985_4_f32, 0.008_332_681_f32]),
        (61500, [-0.013_611_466_f32, -0.031_139_398_f32]),
        (64500, [0.003_021_682_1_f32, -0.015_632_438_f32]),
        (67500, [0.065_791_51_f32, 0.063_526_675_f32]),
        (70500, [-0.001_135_42_f32, -0.011_699_771_f32]),
        (73500, [0.031_650_785_f32, 0.053_279_787_f32]),
        (76500, [-0.073_779_31_f32, -0.068_467_036_f32]),
        (79500, [0.061_361_186_f32, 0.025_496_267_f32]),
        (82500, [-0.010_818_96_f32, -0.001_582_719_3_f32]),
        (85500, [-0.072_361_745_f32, -0.061_347_57_f32]),
        (88500, [0.002_549_191_f32, -0.006_157_858_f32]),
        (91500, [-0.038_120_236_f32, 0.008_819_592_f32]),
        (94500, [-0.029_574_277_f32, 0.013_456_566_f32]),
    ];
    const WRAP_POINTS: [(usize, [f32; 2]); 32] = [
        (1500, [0.000_310_808_68_f32, 5.484_858_8e-5_f32]),
        (4500, [0.011_184_338_5_f32, 0.000_808_806_5_f32]),
        (7500, [0.004_199_694_4_f32, -0.017_306_533_f32]),
        (10500, [0.014_864_775_f32, 0.011_923_261_f32]),
        (13500, [0.047_831_703_f32, -0.004_614_030_5_f32]),
        (16500, [0.026_012_084_f32, 0.004_327_316_3_f32]),
        (19500, [-0.007_383_598_5_f32, -0.020_668_047_f32]),
        (22500, [-0.001_333_092_6_f32, 0.008_225_745_5_f32]),
        (25500, [0.000_791_248_1_f32, -0.023_910_13_f32]),
        (28500, [-0.002_632_525_7_f32, -0.009_442_079_f32]),
        (31500, [0.003_865_186_1_f32, -0.015_002_652_f32]),
        (34500, [0.020_979_876_f32, -0.012_478_492_f32]),
        (37500, [0.040_202_633_f32, 0.028_106_203_f32]),
        (40500, [0.010_027_693_f32, -0.028_818_743_f32]),
        (43500, [0.033_915_102_f32, 0.002_647_667_7_f32]),
        (46500, [-0.002_149_618_5_f32, -0.029_325_468_f32]),
        (49500, [0.021_569_699_f32, 0.043_919_597_f32]),
        (52500, [-0.001_549_868_7_f32, 0.018_874_157_f32]),
        (55500, [0.010_062_207_f32, -0.001_420_594_f32]),
        (58500, [-0.010_041_965_f32, 0.037_173_428_f32]),
        (61500, [0.019_209_577_f32, 0.049_154_673_f32]),
        (64500, [-0.001_773_926_5_f32, -0.042_962_898_f32]),
        (67500, [0.001_078_270_4_f32, -0.031_527_407_f32]),
        (70500, [0.018_526_9_f32, 0.010_571_987_f32]),
        (73500, [0.009_175_351_f32, 0.023_592_426_f32]),
        (76500, [0.014_133_959_f32, -0.001_745_264_6_f32]),
        (79500, [0.020_651_17_f32, -0.013_818_806_f32]),
        (82500, [0.030_079_441_f32, 0.001_488_906_1_f32]),
        (85500, [-0.034_824_632_f32, -0.017_498_968_f32]),
        (88500, [0.020_084_629_f32, 0.013_578_073_f32]),
        (91500, [-0.002_232_532_5_f32, -0.010_653_963_f32]),
        (94500, [-0.015_303_591_f32, -0.025_723_677_f32]),
    ];

    let out = reference_render();
    if let Some(path) = std::env::var_os("KONTRA_NETWORK_REFERENCE") {
        let bytes: Vec<u8> = out.iter().flatten().flat_map(|v| v.to_le_bytes()).collect();
        std::fs::write(path, bytes).expect("reference written");
    }
    assert_golden_parity("reference", &out, 2.6263711995e-02, &REF_POINTS);
    assert_golden_parity(
        "far_input",
        &far_input_render(),
        2.8921090386e-02,
        &FAR_POINTS,
    );
    assert_golden_parity(
        "wrapping",
        &wrapping_render(),
        2.1664904382e-02,
        &WRAP_POINTS,
    );
}

#[test]
fn idle_at_96khz_matches_process_on_silence_with_fast_pair_skip() {
    let rate = 96_000u32;
    let s = Settings {
        seconds: 0.25,
        modulation_ms: 2.5,
        modulation_hz: 0.9,
        ..settings(1.0)
    };
    let (mut ran, mut idled) = (Network::new(law(), s, rate), Network::new(law(), s, rate));
    let mut scratch = [[0.0f32; 2]; 64];
    for _ in 0..500 {
        let mut z = [[0.0f32; 2]; 64];
        ran.process(&mut z);
        idled.idle(&mut scratch);
    }
    let mut a = vec![[0.0; 2]; 24_000];
    a[0] = [1.0, 1.0];
    let mut b = a.clone();
    a.chunks_mut(64).for_each(|c| ran.process(c));
    b.chunks_mut(64).for_each(|c| idled.process(c));
    let worst = a
        .iter()
        .flatten()
        .zip(b.iter().flatten())
        .map(|(x, y)| (x - y).abs())
        .fold(0.0f32, f32::max);
    assert!(worst < 1e-6, "96 kHz Network::idle diverged: worst={worst}");
}

/// Nanoseconds per frame of the reference render (release, `--ignored`).
#[test]
#[ignore = "timing"]
fn network_speed() {
    let started = std::time::Instant::now();
    let runs = 5;
    for _ in 0..runs {
        std::hint::black_box(reference_render());
    }
    let ns = started.elapsed().as_nanos() as f64 / f64::from(runs) / f64::from(2 * RATE);
    eprintln!(
        "network: {ns:.1} ns per frame, {:.1} us per 512-frame block",
        ns * 0.512
    );
}

mod common;

#[test]
fn space_reset_clears_the_tail() {
    for rate in [44_100, 192_000] {
        common::check_reset(
            kontra_dsp_reverb::Space::network(law(), settings(0.5), rate),
            rate,
        );
    }
}
