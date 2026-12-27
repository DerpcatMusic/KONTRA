//! Unified DSP contract test suite exercising [`kontra_dsp::core::DspCore`]
//! across all DSP families at every host rate: block-size invariance
//! (`[1, 7, 64, 256]`), finite stability, clean state reset, the same sound
//! at 44.1, 48, 96 and 192 kHz, and moldable `Space` morphing.

use kontra_dsp::core::contract::assert_block_invariant_and_finite;
use kontra_dsp::core::{DspCore, high_pass, low_pass};
use kontra_dsp::delay::{DualDelay, DualDelaySettings};
use kontra_dsp::drive::{
    AmpStack, AmpStackSettings, AmpVoicing, Cabinet, CabinetSettings, Circuit, Clipper, ColorSat,
    ColorSatSettings, Curve, Overdrive, Shaper, Tone, Voicing,
};
use kontra_dsp::filter::{
    Clocked, ClockedShape, PassBank, PassBankSettings, SpectralMorph, SpectralMorphSettings, Wah,
    WahSettings,
};
use kontra_dsp::reverb::{Convolver, Diffuser, Fdn, Plate, Settings, Space};
use kontra_dsp::spatial::{StereoDetune, StereoDetuneSettings};

const RATE: u32 = 48_000;

fn reverb_settings() -> Settings {
    Settings {
        seconds: 1.8,
        size: 1.0,
        damping: 0.4,
        diffusion: 0.85,
        predelay_ms: 12.0,
        high_cut_hz: 8_000.0,
        low_shelf_db: -3.0,
        stereo: 0.9,
        modulation_ms: 0.0,
        modulation_hz: 0.0,
    }
}

/// A short stereo IR: taps at 0, 64 and 180 frames at 48 kHz, at the same
/// times at `rate`.
fn short_ir(rate: u32) -> Convolver {
    let at = |frame: u32| (u64::from(frame) * u64::from(rate) / u64::from(RATE)) as usize;
    let ir = |taps: [(u32, f32); 3]| {
        let mut ir = vec![0.0_f32; at(256)];
        for (frame, gain) in taps {
            if let Some(tap) = ir.get_mut(at(frame)) {
                *tap = gain;
            }
        }
        ir
    };
    Convolver::new(
        &ir([(0, 0.7), (64, 0.25), (180, -0.1)]),
        &ir([(0, 0.7), (64, -0.25), (180, 0.12)]),
    )
}

/// A core behind a box, so one table holds them all.
struct Boxed(Box<dyn DspCore>);

impl DspCore for Boxed {
    fn process(&mut self, io: &mut [[f32; 2]]) {
        self.0.process(io);
    }
    fn reset(&mut self) {
        self.0.reset();
    }
}

/// One DSP core under the contract.
struct Core {
    name: &'static str,
    /// Block-size invariance tolerance.
    tol: f32,
    /// Whether the rate contract holds it to the same sound at every host
    /// rate; a core left out says why where it is listed.
    same_at_every_rate: bool,
    make: fn(u32) -> Box<dyn DspCore>,
}

fn cores() -> [Core; 16] {
    [
        Core {
            name: "PassBank",
            tol: 1e-5,
            same_at_every_rate: true,
            make: |rate| {
                Box::new(PassBank::new(
                    PassBankSettings {
                        hp_on: true,
                        hp_hz: 180.0,
                        lp_on: true,
                        lp_hz: 6_500.0,
                    },
                    rate,
                ))
            },
        },
        Core {
            name: "Wah",
            tol: 1e-5,
            same_at_every_rate: true,
            make: |rate| {
                Box::new(Wah::new(
                    WahSettings {
                        peak_hz: 1200.0,
                        peak_q: 5.0,
                        peak_gain: 2.0,
                        low_hz: 300.0,
                        low_gain: 1.0,
                        mid_hz: 2000.0,
                        mid_gain: 0.2,
                        high_hz: 3400.0,
                        high_gain: 6.0,
                        mono: false,
                    },
                    rate,
                ))
            },
        },
        Core {
            name: "SpectralMorph",
            tol: 1e-5,
            same_at_every_rate: true,
            make: |rate| {
                Box::new(SpectralMorph::new(
                    SpectralMorphSettings {
                        morph: 0.45,
                        amount: 0.85,
                        bank: 1,
                        tracking: true,
                    },
                    rate,
                ))
            },
        },
        Core {
            name: "Shaper",
            tol: 1e-5,
            same_at_every_rate: true,
            make: |rate| {
                Box::new(Shaper::new(
                    Curve::Tanh(4.0),
                    Tone {
                        pre_lowpass_hz: Some(8_000.0),
                        lowpass_hz: Some(6_000.0),
                        highpass_hz: Some(80.0),
                        sections: kontra_dsp::core::Sections::NONE,
                    },
                    rate,
                ))
            },
        },
        Core {
            name: "Clipper",
            tol: 1e-5,
            same_at_every_rate: true,
            make: |rate| {
                Box::new(Clipper::new(
                    Circuit {
                        drive: 4.0,
                        limit: 0.8,
                        tone_hz: 4_000.0,
                        coupling_hz: 40.0,
                        saturation: 1.0,
                        slope: 1.0,
                        asymmetry: 0.2,
                        dc_hz: 20.0,
                    },
                    rate,
                ))
            },
        },
        Core {
            name: "Overdrive",
            tol: 1e-5,
            same_at_every_rate: true,
            make: |rate| {
                Box::new(Overdrive::new(
                    Voicing {
                        split_hz: [220.0, 720.0, 2_400.0],
                        smooth_hz: [3_500.0, 5_000.0, 7_500.0],
                        drive: 4.0,
                        mix: 0.8,
                        level: 0.9,
                        curve: std::borrow::Cow::Borrowed(&[0.0, 0.5, 0.85, 1.0]),
                    },
                    rate,
                ))
            },
        },
        Core {
            name: "AmpStack",
            tol: 1e-5,
            same_at_every_rate: true,
            make: |rate| {
                Box::new(AmpStack::new(
                    AmpStackSettings {
                        voicing: AmpVoicing::BritishHighGain,
                        preamp_gain: 4.0,
                        drive: 2.0,
                        master: 0.9,
                        high_gain: true,
                        bright: true,
                        low_boost: false,
                        high_boost: false,
                        bass_db: 2.0,
                        mid_db: -1.5,
                        mid_hz: 800.0,
                        treble_db: 3.0,
                        presence_db: 1.5,
                        resonance_db: 1.0,
                        tone_cut_hz: 12_000.0,
                        tremolo_hz: 4.0,
                        tremolo_depth: 0.3,
                        geq_enabled: false,
                        geq_db: [0.0; 9],
                        geq_gain_db: 0.0,
                        mono: false,
                    },
                    rate,
                ))
            },
        },
        Core {
            name: "ColorSat",
            tol: 1e-5,
            same_at_every_rate: true,
            make: |rate| {
                Box::new(ColorSat::new(
                    ColorSatSettings {
                        character: 3,
                        drive: 0.7,
                        boost: true,
                        boost_db: 6.0,
                        bass_saver: 0.4,
                        lpf_hz: 14_000.0,
                        hpf_hz: 40.0,
                        bass_db: 2.0,
                        mid_db: -1.0,
                        mid_hz: 1200.0,
                        mid_q: 1.2,
                        treble_db: 2.5,
                        mix: 0.8,
                    },
                    rate,
                ))
            },
        },
        Core {
            name: "Cabinet",
            tol: 1e-5,
            same_at_every_rate: true,
            make: |rate| {
                Box::new(Cabinet::new(
                    CabinetSettings {
                        model: 2,
                        size: 0.5,
                        air: 0.6,
                        bass_db: 1.5,
                        treble_db: -1.0,
                    },
                    rate,
                ))
            },
        },
        Core {
            name: "Plate",
            tol: 1e-5,
            same_at_every_rate: true,
            make: |rate| Box::new(Plate::new(reverb_settings(), rate)),
        },
        Core {
            name: "Fdn",
            tol: 1e-5,
            same_at_every_rate: true,
            make: |rate| Box::new(Fdn::new(reverb_settings(), rate)),
        },
        Core {
            name: "Diffuser",
            tol: 1e-5,
            same_at_every_rate: true,
            make: |rate| Box::new(Diffuser::new(reverb_settings(), rate)),
        },
        Core {
            name: "Convolver",
            tol: 1e-4,
            // It takes no rate: its IR comes at the host rate.
            same_at_every_rate: false,
            make: |rate| Box::new(short_ir(rate)),
        },
        Core {
            name: "Space",
            tol: 1e-4,
            same_at_every_rate: true,
            make: |rate| Box::new(Space::hybrid(short_ir(rate), reverb_settings(), rate, 0.5)),
        },
        Core {
            name: "DualDelay",
            tol: 1e-5,
            same_at_every_rate: true,
            make: |rate| {
                Box::new(DualDelay::new(
                    DualDelaySettings {
                        predelay_ms: [4.0, 7.0],
                        time_ms: [20.0, 31.0],
                        feedback: [0.35, 0.3],
                        cross_feedback: 0.15,
                        level: [0.8, 0.8],
                        width: 0.9,
                    },
                    rate,
                    200.0,
                ))
            },
        },
        Core {
            name: "StereoDetune",
            tol: 1e-5,
            same_at_every_rate: true,
            make: |rate| {
                Box::new(StereoDetune::new(
                    StereoDetuneSettings {
                        split_hz: 300.0,
                        ratio: 1.008,
                        spread: 0.8,
                        mix: 0.6,
                    },
                    rate,
                ))
            },
        },
    ]
}

#[test]
fn dsp_families_satisfy_block_invariance_finite_and_reset_contract() {
    for core in cores() {
        for rate in RATES {
            let what = format!("{} at {rate} Hz", core.name);
            assert_block_invariant_and_finite(&what, || Boxed((core.make)(rate)), 512, core.tol);
        }
    }
}

#[test]
fn dsp_families_sound_the_same_at_every_host_rate() {
    for core in cores().iter().filter(|core| core.same_at_every_rate) {
        assert_same_sound_at_every_rate(core.name, |rate| Boxed((core.make)(rate)));
    }
}

#[test]
fn space_molds_across_diffusion_convolution_and_hybrid_fdn() {
    let s = Settings {
        predelay_ms: 0.0,
        ..reverb_settings()
    };

    // Pure diffusion cloud: smears a single impulse across dozens of ms with finite bounded energy.
    let mut diff = Space::diffuser(s, RATE);
    let mut io = vec![[0.0_f32; 2]; 4096];
    if let Some(first) = io.first_mut() {
        *first = [1.0, 1.0];
    }
    diff.process(&mut io);
    assert!(io.iter().flatten().all(|v| v.is_finite()));
    let active = io.iter().filter(|f| f[0].abs() > 1e-4).count();
    assert!(
        active > 200,
        "Diffuser must smear impulse into dense cloud, got {active} active frames"
    );

    // Hybrid Space: blend=0.0 matches pure Convolver; blend=1.0 matches pure Fdn; 0.5 is exact midpoint.
    let render = |mut space: Space| {
        let mut buf = vec![[0.0_f32; 2]; 2048];
        if let Some(first) = buf.first_mut() {
            *first = [1.0, -0.5];
        }
        space.process(&mut buf);
        buf
    };
    let pure_conv = render(Space::convolver(short_ir(RATE)));
    let pure_fdn = render(Space::fdn(s, RATE));
    let hyb_0 = render(Space::hybrid(short_ir(RATE), s, RATE, 0.0));
    let hyb_50 = render(Space::hybrid(short_ir(RATE), s, RATE, 0.5));
    let hyb_100 = render(Space::hybrid(short_ir(RATE), s, RATE, 1.0));

    let max_diff = |a: &[[f32; 2]], b: &[[f32; 2]]| {
        a.iter()
            .zip(b)
            .map(|(x, y)| (x[0] - y[0]).abs().max((x[1] - y[1]).abs()))
            .fold(0.0_f32, f32::max)
    };
    assert!(
        max_diff(&hyb_0, &pure_conv) < 1e-5,
        "blend=0 must match Convolver"
    );
    assert!(
        max_diff(&hyb_100, &pure_fdn) < 1e-5,
        "blend=1 must match Fdn"
    );
    let mid_err = hyb_50
        .iter()
        .zip(pure_conv.iter().zip(&pure_fdn))
        .map(|(h, (c, f))| {
            let expected = [0.5 * (c[0] + f[0]), 0.5 * (c[1] + f[1])];
            (h[0] - expected[0]).abs().max((h[1] - expected[1]).abs())
        })
        .fold(0.0_f32, f32::max);
    assert!(
        mid_err < 1e-5,
        "blend=0.5 must equal 50/50 Convolver+Fdn mix, err={mid_err}"
    );
}

/// The host rates every core is checked at: the CD and video rates and
/// their doubles.
const RATES: [u32; 4] = [44_100, 48_000, 96_000, 192_000];

/// The rate the others are compared against.
const REFERENCE: u32 = 48_000;
/// The bands compared, in Hz, all well under 44.1 kHz's Nyquist, and the
/// whole of them.
const BANDS: [(f32, f32); 2] = [(40.0, 1_000.0), (1_000.0, 8_000.0)];
const WHOLE: (f32, f32) = (40.0, 8_000.0);
/// How far a band's level may move from the reference rate's, in dB.
const LEVEL_DB: f64 = 1.0;
/// How far the impulse response's centroid may move: this share of the
/// reference's, and never less than [`TIME_FLOOR_S`].
const TIME_SHARE: f64 = 0.05;
const TIME_FLOOR_S: f64 = 0.000_25;
/// Seconds of programme, and of its start left out while filters settle.
const PROGRAMME_S: f64 = 1.0;
const SETTLE_S: f64 = 0.2;
/// Seconds of silence before the impulse (past any start-up ramp), and of
/// response after it.
const QUIET_S: f64 = 0.1;
const RESPONSE_S: f64 = 0.5;
/// Frames per `process` call, a host block.
const BLOCK: usize = 256;
/// The two sections of a fourth-order Butterworth edge.
const BUTTERWORTH_Q: [f32; 2] = [0.541_196, 1.306_563];

/// Verifies that a DSP processor sounds the same at every rate in [`RATES`],
/// so its cutoffs, delays and decays are set in hertz and seconds, not in
/// frames. Against the 48 kHz render, a programme fixed in seconds keeps
/// its level in each band within [`LEVEL_DB`], and an impulse's response
/// keeps the centroid of its energy in time. `make` builds the processor
/// for a rate; `what` names it in a failure.
fn assert_same_sound_at_every_rate<F, P>(what: &str, make: F)
where
    F: Fn(u32) -> P,
    P: DspCore,
{
    let reference = Sound::of(what, &make, REFERENCE);
    for rate in RATES.into_iter().filter(|&rate| rate != REFERENCE) {
        let sound = Sound::of(what, &make, rate);
        for ((lo, hi), (got, want)) in BANDS.iter().zip(sound.levels.iter().zip(&reference.levels))
        {
            assert!(
                (got - want).abs() <= LEVEL_DB,
                "{what}: {lo}..{hi} Hz is {got:.2} dB at {rate} Hz against {want:.2} dB at {REFERENCE} Hz"
            );
        }
        let allowed = (TIME_SHARE * reference.centroid).max(TIME_FLOOR_S);
        assert!(
            (sound.centroid - reference.centroid).abs() <= allowed,
            "{what}: the impulse response's centroid is {:.2} ms at {rate} Hz against {:.2} ms at {REFERENCE} Hz",
            1e3 * sound.centroid,
            1e3 * reference.centroid,
        );
    }
}

/// What the rate contract compares at one rate.
struct Sound {
    /// The programme's level in each of [`BANDS`], in dB.
    levels: [f64; 2],
    /// The centroid of the impulse response's energy in the whole band, in
    /// seconds after the impulse.
    centroid: f64,
}

impl Sound {
    fn of<F, P>(what: &str, make: &F, rate: u32) -> Self
    where
        F: Fn(u32) -> P,
        P: DspCore,
    {
        let mut io = programme(rate);
        render(&mut make(rate), &mut io);
        assert!(
            io.iter().flatten().all(|v| v.is_finite()),
            "{what}: non-finite output at {rate} Hz"
        );
        let settle = frames(SETTLE_S, rate);
        let levels = BANDS.map(|(lo, hi)| {
            db(mean_square(
                band(&io, rate, lo, hi).get(settle..).unwrap_or_default(),
            ))
        });

        let quiet = frames(QUIET_S, rate);
        let mut io = vec![[0.0; 2]; quiet + frames(RESPONSE_S, rate)];
        // Rate-consistent 1.0 ms Hann-windowed bandlimited pulse inside 40..8_000 Hz
        // so nonlinear drive cores receive identical peak amplitude and continuous-time
        // energy across 44.1..=192 kHz instead of a 1/rate Kronecker delta.
        const PULSE_S: f64 = 0.001;
        for i in 0..frames(PULSE_S, rate) {
            let dt = i as f64 / f64::from(rate);
            let win = 0.5 * (1.0 - (std::f64::consts::TAU * dt / PULSE_S).cos());
            let s = (0.55
                * win
                * (0.45 * (std::f64::consts::TAU * 320.0 * dt).sin()
                    + 0.35 * (std::f64::consts::TAU * 1_250.0 * dt).sin()
                    + 0.20 * (std::f64::consts::TAU * 3_600.0 * dt).sin()))
                as f32;
            if let Some(frame) = io.get_mut(quiet + i) {
                *frame = [s, -0.85 * s];
            }
        }
        render(&mut make(rate), &mut io);
        let (mut moment, mut energy) = (0.0, 0.0);
        for (n, &[l, r]) in band(&io, rate, WHOLE.0, WHOLE.1)
            .iter()
            .skip(quiet)
            .enumerate()
        {
            let e = f64::from(l).powi(2) + f64::from(r).powi(2);
            moment += e * n as f64;
            energy += e;
        }
        Self {
            levels,
            centroid: moment / energy.max(1e-30) / f64::from(rate),
        }
    }
}

/// A stereo programme fixed in seconds: a loud sweep from 100 Hz to 10 kHz
/// whose level swings, so level-dependent cores move, over a steady 60 Hz
/// tone and a quiet steady tone on each channel.
fn programme(rate: u32) -> Vec<[f32; 2]> {
    use std::f64::consts::TAU;
    let fs = f64::from(rate);
    let (from, to) = (100.0_f64, 10_000.0_f64);
    let k = (to / from).ln() / PROGRAMME_S;
    (0..frames(PROGRAMME_S, rate))
        .map(|n| {
            let t = n as f64 / fs;
            let swing = 0.6 + 0.4 * (TAU * 3.0 * t).sin();
            let sweep = 0.5 * swing * (TAU * from * ((k * t).exp() - 1.0) / k).sin();
            let tone = |hz: f64| 0.05 * (TAU * hz * t).sin();
            let low = 2.0 * tone(60.0);
            [
                (sweep + low + tone(1_000.0)) as f32,
                (sweep + low + tone(1_377.0)) as f32,
            ]
        })
        .collect()
}

fn render<P: DspCore>(unit: &mut P, io: &mut [[f32; 2]]) {
    for block in io.chunks_mut(BLOCK) {
        unit.process(block);
    }
}

/// `x` through fourth-order Butterworth band edges at `lo` and `hi` Hz.
fn band(x: &[[f32; 2]], rate: u32, lo: f32, hi: f32) -> Vec<[f32; 2]> {
    let mut y = x.to_vec();
    for q in BUTTERWORTH_Q {
        high_pass(lo, q, rate).process(&mut y);
        low_pass(hi, q, rate).process(&mut y);
    }
    y
}

fn frames(seconds: f64, rate: u32) -> usize {
    (seconds * f64::from(rate)).round() as usize
}

fn mean_square(x: &[[f32; 2]]) -> f64 {
    let sum: f64 = x.iter().flatten().map(|&v| f64::from(v).powi(2)).sum();
    sum / (2 * x.len()).max(1) as f64
}

fn db(mean_square: f64) -> f64 {
    10.0 * mean_square.max(1e-24).log10()
}

#[test]
fn cabinet_192khz_and_clocked_allpass_satisfy_multi_rate_and_block_contracts() {
    let cab192 = Cabinet::new(
        CabinetSettings {
            model: 2,
            size: 0.5,
            air: 0.7,
            bass_db: 1.5,
            treble_db: -1.0,
        },
        192_000,
    );
    let (ir_l, ir_r) = cab192.impulse_response();
    assert_eq!(ir_l.len(), 1024);
    let late_diff: f32 = ir_l[680..850]
        .iter()
        .zip(&ir_r[680..850])
        .map(|(l, r)| (l - r).abs())
        .sum();
    assert!(
        late_diff > 1e-3,
        "192 kHz Cabinet late diffraction missing: {late_diff}"
    );

    // Clocked Allpass holds its 48 kHz corner across 44.1..=192 kHz and is block-size invariant at steady state.
    struct ClockedCore(Clocked, u32);
    impl DspCore for ClockedCore {
        fn process(&mut self, io: &mut [[f32; 2]]) {
            self.0.process(io);
        }
        fn reset(&mut self) {
            self.0 = Clocked::new(ClockedShape::Allpass, [0.55, 0.65], self.1);
        }
    }
    assert_same_sound_at_every_rate("Clocked(Allpass)", |rate| {
        ClockedCore(
            Clocked::new(ClockedShape::Allpass, [0.55, 0.65], rate),
            rate,
        )
    });
    for rate in RATES {
        let src: Vec<[f32; 2]> = (0..257)
            .map(|i| {
                let t = i as f32 * 0.11;
                [0.45 * t.sin(), -0.35 * (t * 1.23).cos()]
            })
            .collect();
        let mut whole = src.clone();
        Clocked::new(ClockedShape::Allpass, [0.55, 0.65], rate).process(&mut whole);
        for bsz in [1usize, 7, 16, 64] {
            let mut split = src.clone();
            let mut c = Clocked::new(ClockedShape::Allpass, [0.55, 0.65], rate);
            for chunk in split.chunks_mut(bsz) {
                c.process(chunk);
            }
            let diff = whole
                .iter()
                .zip(&split)
                .map(|(a, b)| (a[0] - b[0]).abs().max((a[1] - b[1]).abs()))
                .fold(0.0f32, f32::max);
            assert!(
                diff < 1e-6,
                "Clocked steady-state rate={rate} bsz={bsz} diff={diff:e}"
            );
        }
    }
}
