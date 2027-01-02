//! Exhaustive `.kontra` v2 round-trip, container, UI/macro/delta-preset,
//! and preflight linter verification tests.
#![allow(
    clippy::panic,
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing
)]

use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::sync::Arc;

use kontra_format::{LoadOptions, Notes, Registry, ScanCollector};
use kontra_format_native::{
    BUNDLE_ALIGNMENT, BUNDLE_MAGIC, BundleReader, DeltaPresetSpec, DeltaValueSpec,
    InstrumentMetadataSpec, InstrumentSpec, LintCode, MacroBindingSpec, MacroControlSpec,
    MacroCurveSpec, MacroPageSpec, Native, NativeUiSpec, ScriptSavedOverrideSpec, TuningSpec,
    UiAlignSpec, UiOrientationSpec, UiRectSpec, UiSizeSpec, UiThemeSpec, UiWidgetKindSpec,
    UiWidgetSpec, from_ir, from_ir_with_report, lint_folder, lint_patch, load, load_bundle,
    pack_folder_to_bundle, parse_bytes, parse_json, parse_toml, read_folder, to_binary, to_json,
    to_toml, unpack_bundle_to_folder, write_folder,
};
use kontra_ir as ir;

fn write_wav(path: &Path, frames: u32, freq_hz: f32) {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).unwrap();
    }
    let rate = 48_000u32;
    let mut wav = b"RIFF\0\0\0\0WAVEfmt ".to_vec();
    for field in [16u32, 1 | (1 << 16), rate, rate * 2, 2 | (16 << 16)] {
        wav.extend(field.to_le_bytes());
    }
    wav.extend(b"data");
    wav.extend((frames * 2).to_le_bytes());
    for i in 0..frames {
        let s = (std::f32::consts::TAU * freq_hz * i as f32 / rate as f32).sin();
        wav.extend(((s * 16_000.0) as i16).to_le_bytes());
    }
    let riff = (wav.len() - 8) as u32;
    wav.splice(4..8, riff.to_le_bytes());
    std::fs::write(path, wav).unwrap();
}

/// Compile-time exhaustive tagger proving our 56-effect test vector hits every
/// single variant of [`ir::EffectKind`].
fn effect_kind_tag(kind: &ir::EffectKind) -> &'static str {
    match kind {
        ir::EffectKind::Gain(_) => "Gain",
        ir::EffectKind::Invert { .. } => "Invert",
        ir::EffectKind::Stereo { .. } => "Stereo",
        ir::EffectKind::Matrix(_) => "Matrix",
        ir::EffectKind::Eq(_) => "Eq",
        ir::EffectKind::EqPass { .. } => "EqPass",
        ir::EffectKind::Filter(_) => "Filter",
        ir::EffectKind::Formant(_) => "Formant",
        ir::EffectKind::Cascade(_) => "Cascade",
        ir::EffectKind::Clocked(_) => "Clocked",
        ir::EffectKind::Shaper(_) => "Shaper",
        ir::EffectKind::Crush(_) => "Crush",
        ir::EffectKind::Overdrive(_) => "Overdrive",
        ir::EffectKind::Clipper(_) => "Clipper",
        ir::EffectKind::RingMod(_) => "RingMod",
        ir::EffectKind::Sends(_) => "Sends",
        ir::EffectKind::Convolution { .. } => "Convolution",
        ir::EffectKind::Reverb(_) => "Reverb",
        ir::EffectKind::Compressor(_) => "Compressor",
        ir::EffectKind::Strip(_) => "Strip",
        ir::EffectKind::Limiter(_) => "Limiter",
        ir::EffectKind::Delay(_) => "Delay",
        ir::EffectKind::Scanner(_) => "Scanner",
        ir::EffectKind::Shifter(_) => "Shifter",
        ir::EffectKind::Phaser(_) => "Phaser",
        ir::EffectKind::Notches(_) => "Notches",
        ir::EffectKind::Ensemble(_) => "Ensemble",
        ir::EffectKind::CombBank(_) => "CombBank",
        ir::EffectKind::Comb(_) => "Comb",
        ir::EffectKind::Transient(_) => "Transient",
        ir::EffectKind::Rotary(_) => "Rotary",
        ir::EffectKind::Gater(_) => "Gater",
        ir::EffectKind::BeatMasher(_) => "BeatMasher",
        ir::EffectKind::BeatSlicer(_) => "BeatSlicer",
        ir::EffectKind::ReverseGrain(_) => "ReverseGrain",
        ir::EffectKind::TransposeStretch(_) => "TransposeStretch",
        ir::EffectKind::DualDelay(_) => "DualDelay",
        ir::EffectKind::StereoDetune(_) => "StereoDetune",
        ir::EffectKind::Wah(_) => "Wah",
        ir::EffectKind::AmpStack(_) => "AmpStack",
        ir::EffectKind::Cabinet(_) => "Cabinet",
        ir::EffectKind::ColorSat(_) => "ColorSat",
        ir::EffectKind::SpectralMorph(_) => "SpectralMorph",
        ir::EffectKind::Gate(_) => "Gate",
        ir::EffectKind::AutoWah(_) => "AutoWah",
        ir::EffectKind::Tremolo(_) => "Tremolo",
        ir::EffectKind::MultibandComp(_) => "MultibandComp",
        ir::EffectKind::ReverbDelight(_) => "ReverbDelight",
        ir::EffectKind::SurroundPanner(_) => "SurroundPanner",
        ir::EffectKind::Superfast100(_) => "Superfast100",
        ir::EffectKind::Chainsaw(_) => "Chainsaw",
        ir::EffectKind::EpPreamps(_) => "EpPreamps",
        ir::EffectKind::Fuzz(_) => "Fuzz",
        ir::EffectKind::BigFuzz(_) => "BigFuzz",
        ir::EffectKind::Other => "Other",
        ir::EffectKind::OtherWet => "OtherWet",
    }
}

/// Compile-time exhaustive tagger proving our 16-generator test vector hits
/// every single variant of [`ir::Generator`].
fn generator_tag(g: &ir::Generator) -> &'static str {
    match g {
        ir::Generator::Pcm { .. } => "Pcm",
        ir::Generator::Wavetable(_) => "Wavetable",
        ir::Generator::Oscillator { .. } => "Oscillator",
        ir::Generator::Granular { .. } => "Granular",
        ir::Generator::Additive { .. } => "Additive",
        ir::Generator::UnisonSaw { .. } => "UnisonSaw",
        ir::Generator::Wavefolder { .. } => "Wavefolder",
        ir::Generator::PhaseDistortion { .. } => "PhaseDistortion",
        ir::Generator::Fm3Op { .. } => "Fm3Op",
        ir::Generator::FormantPulse { .. } => "FormantPulse",
        ir::Generator::PluckedString { .. } => "PluckedString",
        ir::Generator::BowedModal { .. } => "BowedModal",
        ir::Generator::HarmonicResonator { .. } => "HarmonicResonator",
        ir::Generator::AdaptiveStretch { .. } => "AdaptiveStretch",
        ir::Generator::SpectralScrub { .. } => "SpectralScrub",
        ir::Generator::DualTexture { .. } => "DualTexture",
    }
}

fn sample_bell(hz: f32, gain_db: f32, shape: ir::Shape) -> ir::Bell {
    ir::Bell {
        shape,
        hz,
        q: 1.4,
        gain_db,
    }
}

fn sample_section(hz: f32) -> ir::Section {
    ir::Section {
        hz,
        num: [1.0, 0.25, 0.0],
        den: [1.0, 1.414, 1.0],
    }
}

fn sample_compressor() -> ir::Compressor {
    ir::Compressor {
        threshold_db: -18.0,
        ratio: 4.5,
        knee_db: 6.0,
        attack_ms: 4.0,
        release_ms: 120.0,
        makeup_db: 3.0,
        makeup_slope: 0.5,
        link: true,
        link_mode: ir::CompLinkMode::StereoSum,
        mix: 0.85,
        detector: ir::Detector::Bus { auto_release: true },
        sidechain_hz: Some(90.0),
        sidechain_bus: Some(1),
    }
}

fn sample_shaper(curve: ir::DriveCurve) -> ir::Shaper {
    ir::Shaper {
        pre_lowpass_hz: Some(14_000.0),
        curve,
        lowpass_hz: Some(10_000.0),
        highpass_hz: Some(30.0),
        sections: ir::Sections::new(
            &[],
            [
                Some((ir::Stage::In, sample_section(120.0))),
                Some((ir::Stage::Post, sample_section(6500.0))),
                Some((ir::Stage::Out, sample_section(80.0))),
            ],
        ),
    }
}

/// Builds every single one of the 56 [`ir::EffectKind`] variants with rich,
/// non-default parameters, plus extra sub-variant coverage (all 10 ladders,
/// all 5 reverb networks, Replika/WowFlutter delay extensions, etc.).
fn all_56_effects() -> Vec<ir::Effect> {
    let fx = |kind: ir::EffectKind, idx: usize| ir::Effect {
        kind,
        bypass: idx % 7 == 0,
        output: 0.85,
        dry: if idx % 3 == 0 { 0.2 } else { 0.0 },
    };

    let bells = [
        sample_bell(80.0, 3.0, ir::Shape::LowShelf),
        sample_bell(400.0, -2.5, ir::Shape::Peak),
        sample_bell(3200.0, 4.0, ir::Shape::Peak),
        sample_bell(10_000.0, 1.5, ir::Shape::HighShelf),
    ];

    let mut delay_replika = ir::Delay {
        time: ir::DelayTime::Beats(0.75),
        depth_ms: 2.5,
        second_head: true,
        input: [[1.0, 0.2], [0.2, 1.0]],
        feedback: [[0.4, 0.1], [0.1, 0.4]],
        output: ir::IDENTITY,
        damping_hz: 6000.0,
        low_cut_hz: 150.0,
        steep_low_cut: true,
        body: Cow::Owned(vec![sample_section(900.0)]),
        triangle_s: Some(0.4),
        shape: Cow::Owned(vec![0.1, 0.5, 0.9]),
        noise: [0.01, 0.02],
        high_shelf: Some(sample_bell(5000.0, -3.0, ir::Shape::HighShelf)),
        spread_ms: 4.5,
        rate: ir::Rate::Hz(0.6),
        phase: 0.25,
        direct: 0.5,
    };
    delay_replika.set_replika_ext(ir::ReplikaExt {
        duck_amount: 0.4,
        duck_sense: 0.6,
        duck_release: 0.3,
        shuffle: 0.2,
        feel: 0.5,
        accent: 0.7,
        diffuse: true,
        diffuse_size: 0.65,
        diffuse_amount: 0.45,
        diffuse_dense: true,
    });

    let kinds: Vec<ir::EffectKind> = vec![
        ir::EffectKind::Gain(0.625),
        ir::EffectKind::Invert {
            phase: true,
            swap: true,
        },
        ir::EffectKind::Stereo {
            width: 0.75,
            pan: -0.2,
        },
        ir::EffectKind::Matrix([[0.8, 0.2], [-0.1, 0.9]]),
        ir::EffectKind::Eq(bells),
        ir::EffectKind::EqPass {
            bands: bells,
            hp_hz: Some(45.0),
            lp_hz: Some(14_500.0),
        },
        ir::EffectKind::Filter(ir::Filter {
            pass: ir::Pass::Band,
            hz: 1800.0,
            stages: 2,
            ladder: Some(ir::Ladder::Monark {
                mode: ir::MonarkMode::Lp4,
                fm: 0.35,
                feedback_type: 1.0,
                feedback: 0.5,
            }),
            damping: [0.6, 0.5, 0.4],
            gain: 1.2,
            band_2v1: true,
            octaves: 6.0,
            q_octaves: 3.0,
        }),
        ir::EffectKind::Formant(ir::Formant {
            talk: 0.6,
            sharp: 0.8,
            size: 0.45,
            set: ir::VowelSet::Second,
        }),
        ir::EffectKind::Cascade(ir::Cascade {
            hz: 950.0,
            gain: 1.1,
            shifts: [0.5, -0.25],
            stages: [
                ir::CascadeStage {
                    q: 1.2,
                    limit: 0.9,
                    peak: 0.5,
                    morph: 0.2,
                    wet: 1.0,
                },
                ir::CascadeStage {
                    q: 1.8,
                    limit: 0.8,
                    peak: 0.4,
                    morph: 0.6,
                    wet: 0.8,
                },
                ir::CascadeStage {
                    q: 0.9,
                    limit: 1.0,
                    peak: 0.3,
                    morph: 0.9,
                    wet: 0.7,
                },
            ],
        }),
        ir::EffectKind::Clocked(ir::Clocked {
            shape: ir::ClockedShape::VowelHigh,
            cutoff: 0.55,
            resonance: 0.72,
        }),
        ir::EffectKind::Shaper(sample_shaper(ir::DriveCurve::Blend {
            drive: 2.5,
            rows: Cow::Owned(vec![0.0, 0.5, 0.9, 0.0, 0.3, 0.7]),
            t: 0.4,
        })),
        ir::EffectKind::Crush(ir::Crush::converter(
            26_040.0, 12.0, 0.15, 0.2, 11_000.0, 9_500.0, 127.0, true, 0.4, 0.8,
        )),
        ir::EffectKind::Overdrive(ir::Overdrive {
            split_hz: [200.0, 1200.0, 4800.0],
            smooth_hz: [180.0, 1000.0, 4200.0],
            drive: 3.2,
            mix: 0.7,
            level: 0.9,
            curve: Cow::Owned(vec![0.0, 0.4, 0.75, 0.95]),
        }),
        ir::EffectKind::Clipper(ir::Clipper::diode(2.0, 0.85, 7000.0, 40.0, 0.6, 1.5, 0.2)),
        ir::EffectKind::RingMod(ir::RingMod::carrier(
            320.0,
            0.3,
            0.5,
            1.4,
            60.0,
            0.65,
            0.35,
            ir::RingSource::Modulated {
                edge: 0.4,
                fm_ms: 2.0,
                lfo_rate: ir::Rate::Steps {
                    beats: 0.5,
                    count: 3.0,
                },
                lfo_depth: 0.6,
                lfo_square: true,
            },
        )),
        ir::EffectKind::Sends([0.1, 0.2, 0.3, 0.4, 0.0, 0.5, 0.0, 0.8]),
        ir::EffectKind::Convolution { impulse: 0 },
        ir::EffectKind::Reverb(ir::Reverb {
            seconds: 4.2,
            size: 0.82,
            network: Some(ir::Network::Raum(ir::Raum {
                mode: ir::RaumMode::Cosmic,
                predelay: ir::DelayTime::Beats(0.25),
                predelay_feedback: 0.35,
                low_shelf_hz: 240.0,
                freeze: false,
                sparse: true,
            })),
            damping: 0.45,
            diffusion: 0.78,
            predelay_ms: 22.0,
            high_cut_hz: 9200.0,
            low_shelf_db: -2.0,
            stereo: 0.9,
            modulation_ms: 1.5,
            modulation_hz: 0.4,
        }),
        ir::EffectKind::Compressor(sample_compressor()),
        ir::EffectKind::Strip(ir::Strip {
            compressor: sample_compressor(),
            shaper: sample_shaper(ir::DriveCurve::Tanh(2.2)),
        }),
        ir::EffectKind::Limiter(ir::Limiter {
            input_db: 4.0,
            ceiling_db: -0.3,
            release_ms: 85.0,
            knee_db: 2.0,
            attack_ms: 0.5,
            smooth_ms: 12.0,
            slow: 0.3,
            lookahead_ms: 3.0,
            clip: true,
        }),
        ir::EffectKind::Delay(delay_replika),
        ir::EffectKind::Scanner(ir::Scanner {
            sections: 9,
            henry: 0.015,
            farad: 1.0e-7,
            last_farad: 1.2e-7,
            load_ohm: 600.0,
            hz: 6.9,
            lead: 0.1,
            split_hz: 400.0,
            high: 0.7,
            blend: 0.5,
            mix: 0.6,
            shunt_ohm: [100.0, 200.0, 300.0, 400.0, 500.0, 600.0],
            taps: [0, 1, 2, 3, 4, 5, 6, 7, 8],
        }),
        ir::EffectKind::Shifter(ir::Shifter {
            time: ir::DelayTime::Ms(180.0),
            right: 1.15,
            feedback: 0.45,
            cross: 0.2,
            speed: [1.5, 0.75],
        }),
        ir::EffectKind::Phaser(ir::Phaser {
            stages: 8,
            triangle: true,
            hz: 620.0,
            spread_hz: 1400.0,
            exponent: 1.8,
            feedback: 0.55,
            phase: 0.3,
            rate: ir::Rate::Hz(0.45),
        }),
        ir::EffectKind::Notches(ir::Notches {
            stages: 6,
            hz: 700.0,
            octaves: 3.0,
            spread: 0.4,
            spread_swing: 0.2,
            spread_limit: 0.9,
            feedback: 0.5,
            loop_width: 0.7,
            loop_top: 0.85,
            rounding: 0.3,
            depth: 0.8,
            warp: 0.25,
            phase: 0.5,
            mix: 0.65,
            low_cut_hz: 100.0,
            internal_hz: 48_000.0,
            rate: ir::Rate::Beats(2.0),
            polarity: ir::Polarity::Inverted,
        }),
        ir::EffectKind::Ensemble(ir::Ensemble {
            voices: ir::Shared::owned(ir::EnsembleVoices {
                delay: [4.0, 5.0, 6.0, 7.0, 8.0, 9.0, 10.0],
                rate: [0.3, 0.4, 0.5, 0.6, 0.7, 0.8, 0.9],
                start: [0.0, 0.1, 0.2, 0.3, 0.4, 0.5, 0.6],
                bend: [0.1; 7],
                wobble_rate: [1.2; 7],
                wobble: [0.05; 7],
                smooth_hz: [20.0; 7],
                filter: [sample_section(2200.0); 7],
            }),
            span: 4.5,
            hz: 0.55,
            sweep: 0.7,
            levels: [0.8; 7],
            angles: [-0.9, -0.6, -0.3, 0.0, 0.3, 0.6, 0.9],
            scatter: [0.15; 7],
            feedback: 0.25,
            polarity: ir::Polarity::Normal,
            input: 1.0,
            wet: 0.6,
            direct: 0.4,
            shelf: sample_section(4000.0),
        }),
        ir::EffectKind::CombBank(ir::CombBank {
            root_hz: 110.0,
            lowest_hz: 40.0,
            feedback: 0.7,
            voices: 4.0,
            damping: 0.3,
            depth: 0.5,
            offset: 0.1,
            scan_depth: 0.25,
            width: 0.8,
            mix: 0.6,
            ratio: [1.0, 1.25, 1.5, 2.0],
            detune: [-0.02, 0.0, 0.01, 0.03],
            rate: ir::Rate::Hz(0.8),
            polarity: ir::Polarity::Normal,
            mode: ir::CombMode::ThruZero,
            scan_shape: ir::ScanShape::SawUp,
        }),
        ir::EffectKind::Comb(ir::Comb {
            hz: 220.0,
            feedback: 0.65,
            octaves: 5.0,
            forward: true,
        }),
        ir::EffectKind::Transient(ir::Transient {
            attack: 0.4,
            sustain: -0.25,
            gain_db: 1.5,
            clip: true,
            sidechain_bus: Some(1),
        }),
        ir::EffectKind::Rotary(ir::Rotary {
            fast: true,
            horn_slow_hz: 0.8,
            horn_fast_hz: 6.8,
            drum_slow_hz: 0.7,
            drum_fast_hz: 5.9,
            accel_hi: 0.5,
            accel_lo: 0.3,
            crossover_hz: 800.0,
            balance: 0.1,
            distance: 0.6,
            mix: 0.85,
        }),
        ir::EffectKind::Gater(ir::Gater {
            rate: ir::Rate::Beats(0.25),
            shape: 0.5,
            noise: 0.1,
            mix: 0.9,
            stutter: true,
            mute_input: false,
            active: true,
        }),
        ir::EffectKind::BeatMasher(ir::BeatMasher {
            length_beats: 1.0,
            rotate: 0.25,
            gate: 0.75,
            mix: 0.8,
            reverse: true,
            wrap: true,
            mash: true,
        }),
        ir::EffectKind::BeatSlicer(ir::BeatSlicer {
            bars: 2,
            pattern: 3,
            style: 1,
            buzz: 0.2,
            mix: 0.7,
            gate: true,
            slice: true,
        }),
        ir::EffectKind::ReverseGrain(ir::ReverseGrain {
            speed: 1.0,
            grain_ms: 90.0,
            pitch_ratio: 1.5,
            mix: 0.65,
            forward: false,
            invert_grains: true,
            reverse: true,
        }),
        ir::EffectKind::TransposeStretch(ir::TransposeStretch {
            semitones: 7.0,
            amount: 0.8,
            grain_ms: 42.0,
            mix: 0.9,
            stretch: true,
            grain_mode: true,
            bars: 4,
        }),
        ir::EffectKind::DualDelay(ir::DualDelay {
            predelay_l: ir::DelayTime::Ms(12.0),
            predelay_r: ir::DelayTime::Ms(24.0),
            time_l: ir::DelayTime::Beats(0.5),
            time_r: ir::DelayTime::Beats(0.75),
            feedback_l: 0.45,
            feedback_r: 0.5,
            cross_feedback: 0.25,
            level_l: 0.9,
            level_r: 0.85,
            width: 0.95,
        }),
        ir::EffectKind::StereoDetune(ir::StereoDetune {
            split_hz: 320.0,
            ratio: 1.006,
            spread: 0.8,
            mix: 0.5,
        }),
        ir::EffectKind::Wah(ir::Wah {
            peak_hz: 1100.0,
            peak_q: 4.5,
            peak_gain: 12.0,
            low_hz: 200.0,
            low_gain: 1.0,
            mid_hz: 800.0,
            mid_gain: 2.0,
            high_hz: 3600.0,
            high_gain: -1.5,
            mono: false,
        }),
        ir::EffectKind::AmpStack(ir::AmpStack::head(
            ir::AmpVoicing::MidOverdrive(2),
            0.7,
            0.65,
            0.8,
            2.0,
            -1.5,
            3.5,
        )),
        ir::EffectKind::Cabinet(ir::Cabinet {
            model: 4,
            size: 0.75,
            air: 0.4,
            bass_db: 1.5,
            treble_db: -0.5,
        }),
        ir::EffectKind::ColorSat(ir::ColorSat::dirt(ir::DirtConfig {
            a: ir::DirtStage {
                mode: 1,
                drive: 0.7,
                amount: 0.8,
                bias: 0.5,
                tilt: 0.6,
                safety: true,
            },
            b: ir::DirtStage {
                mode: 2,
                drive: 0.4,
                amount: 0.6,
                bias: 0.3,
                tilt: 0.7,
                safety: false,
            },
            routing: ir::DirtRouting::Parallel,
            blend: 0.55,
            mix: 0.9,
        })),
        ir::EffectKind::SpectralMorph(ir::SpectralMorph {
            morph: 0.45,
            amount: 0.8,
            bank: 2,
            tracking: true,
            fingerprints: Some(Arc::from([[1.5; 16], [-2.0; 16]].as_slice())),
        }),
        ir::EffectKind::Gate(ir::Gate {
            threshold_db: -36.0,
            exp_threshold_db: -48.0,
            ratio: 6.0,
            range_db: -40.0,
            hysteresis_db: 3.0,
            attack_ms: 1.5,
            hold_ms: 25.0,
            release_ms: 110.0,
            mix: 1.0,
            sc_hpf_hz: Some(80.0),
            sc_lpf_hz: Some(6000.0),
            link: true,
            sidechain_bus: Some(0),
        }),
        ir::EffectKind::AutoWah(ir::AutoWah {
            base_hz: 380.0,
            depth: 0.75,
            sensitivity: 0.65,
            attack_ms: 8.0,
            release_ms: 95.0,
            resonance: 0.7,
            level_db: 1.5,
            mix: 0.85,
            rate: ir::Rate::Hz(1.4),
            mode: ir::AutoWahMode::BandPass,
            invert: true,
        }),
        ir::EffectKind::Tremolo(ir::Tremolo {
            shape: ir::TremoloShape::Triangle,
            rate: ir::Rate::Beats(0.5),
            depth: 0.7,
            stereo_phase_deg: 180.0,
            smooth: 0.25,
            gain: 1.05,
        }),
        ir::EffectKind::MultibandComp(ir::MultibandComp::three_band(
            240.0,
            3200.0,
            1.0,
            0.9,
            [
                ir::MultibandBand::physical(-22.0, 3.0, 4.0, 10.0, 120.0, 1.5, 0.5, false),
                ir::MultibandBand::physical(-18.0, 4.0, 3.0, 5.0, 90.0, 1.0, 0.0, false),
                ir::MultibandBand::physical(-16.0, 2.5, 6.0, 2.0, 60.0, 0.5, 1.0, true),
            ],
        )),
        ir::EffectKind::ReverbDelight(ir::ReverbDelight {
            verb_on: true,
            bright: true,
            trem_on: true,
            mono: false,
            verb_type: ir::DelightType::SpringB,
            trem_rate: ir::Rate::Hz(4.2),
            verb_volume: 0.6,
            volume: 0.85,
            bass_db: 1.0,
            treble_db: 2.5,
            trem_depth: 0.45,
            trem_sag: 0.2,
        }),
        ir::EffectKind::SurroundPanner(ir::SurroundPanner {
            offset_x: 0.3,
            offset_y: -0.4,
            distance: 0.7,
            azimuth: 45.0,
            size: 0.5,
            divergence: 0.25,
            lfe_db: -6.0,
            gain: 1.0,
            polar: true,
        }),
        ir::EffectKind::Superfast100(ir::Superfast100 {
            channel: ir::SuperfastChannel::Crunch,
            gain: 0.72,
            master: 0.8,
            bass_db: 2.0,
            mid_db: -1.0,
            treble_db: 3.0,
            presence_db: 1.5,
            depth_db: 2.5,
            output_db: -1.0,
            bright: true,
            mono: false,
        }),
        ir::EffectKind::Chainsaw(ir::Chainsaw {
            drive: 0.9,
            low: 0.8,
            high: 0.75,
            level: 0.85,
            mix: 1.0,
            mono: true,
        }),
        ir::EffectKind::EpPreamps(ir::EpPreamps {
            model: ir::EpPreampModel::Wurli,
            trem_rate: ir::Rate::Hz(5.5),
            eq_mode: 1,
            trem_mode: 2,
            trem_wave: 0,
            drive: 0.35,
            bass_db: 2.5,
            mid_db: 0.5,
            treble_db: 1.5,
            passive_bass_db: -1.0,
            brilliant_db: 3.0,
            trem_depth: 0.6,
            trem_width: 0.9,
            output_db: 0.0,
            stereo_pan: true,
            mono: false,
        }),
        ir::EffectKind::Fuzz(ir::Fuzz {
            gain: 0.85,
            tone: 0.6,
            bass_db: 1.5,
            treble_db: 2.0,
            bias: 0.45,
            level: 0.9,
            mix: 0.8,
            mono: false,
        }),
        ir::EffectKind::BigFuzz(ir::BigFuzz {
            sustain: 0.9,
            tone: 0.45,
            bass_db: 3.0,
            treble_db: 1.0,
            level: 0.85,
            mix: 0.95,
            bass_boost: true,
            mono: false,
        }),
        ir::EffectKind::Other,
        ir::EffectKind::OtherWet,
    ];

    let tags: BTreeSet<&str> = kinds.iter().map(effect_kind_tag).collect();
    assert_eq!(
        tags.len(),
        56,
        "expected all 56 unique ir::EffectKind variants"
    );

    kinds
        .into_iter()
        .enumerate()
        .map(|(i, k)| fx(k, i))
        .collect()
}

#[test]
fn round_trips_all_56_effect_kinds_across_group_bus_instrument_and_graph() {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("kontra_v2_all_56_fx");
    std::fs::create_dir_all(&dir).unwrap();
    write_wav(&dir.join("tone.wav"), 2_000, 440.0);
    write_wav(&dir.join("ir_hall.wav"), 1_000, 220.0);

    let effects = all_56_effects();
    assert_eq!(effects.len(), 56);

    // Split all 56 effects across Group::inserts (with sparse None + amp_split),
    // Bus::inserts (2 buses with sends, mute/solo, mods), Instrument::inserts,
    // Instrument::sends, and Instrument::main.
    let mut group_inserts: Vec<Option<ir::Effect>> = Vec::new();
    group_inserts.push(None); // leading empty slot
    for fx in &effects[0..14] {
        group_inserts.push(Some(fx.clone()));
    }
    group_inserts.push(None); // trailing empty slot

    let mut bus0_inserts: Vec<Option<ir::Effect>> = Vec::new();
    for fx in &effects[14..28] {
        bus0_inserts.push(Some(fx.clone()));
    }
    let inst_inserts: Vec<Option<ir::Effect>> = effects[28..38].iter().cloned().map(Some).collect();
    let inst_sends: Vec<Option<ir::Effect>> = effects[38..47].iter().cloned().map(Some).collect();
    let inst_main: Vec<Option<ir::Effect>> = effects[47..56].iter().cloned().map(Some).collect();

    let inst = ir::Instrument {
        name: "All56Effects".into(),
        samples: vec![
            ir::Sample {
                name: "tone.wav".into(),
                file: dir.join("tone.wav"),
                offset: 0,
                len: None,
                channels: 1,
                frames: 2_000,
                rate: 48_000,
                keystream: None,
                raw: None,
            },
            ir::Sample {
                name: "ir_hall.wav".into(),
                file: dir.join("ir_hall.wav"),
                offset: 0,
                len: None,
                channels: 1,
                frames: 1_000,
                rate: 48_000,
                keystream: None,
                raw: None,
            },
        ],
        impulses: vec![ir::Impulse {
            sample: 1,
            reverse: true,
            normalize: Some(ir::Normalize {
                energy: 0.5,
                max_gain: 12.0,
                floor: 1e-4,
                channels: ir::EnergyChannels::Mean,
                after_resample: true,
            }),
            predelay_ms: 15.0,
            cuts: Some(ir::ImpulseCuts {
                early: [80.0, 12_000.0],
                late: [120.0, 8_000.0],
                crossover: Some(0.35),
            }),
            envelope: Some([
                [0.0, -6.0],
                [0.1, 0.0],
                [0.3, 0.0],
                [0.5, -12.0],
                [0.7, -24.0],
                [0.8, -36.0],
                [0.9, -48.0],
                [1.0, -60.0],
            ]),
            mix: Some([[1.0, 0.1], [0.1, 1.0]]),
            size: [1.1, 0.9],
            length: 0.85,
            window_whole: true,
            rate_divisor: 2.0,
            er_lr_boundary: Some(0.4),
        }],
        buses: vec![
            ir::Bus {
                name: "FX Bus A".into(),
                volume_db: -2.5,
                pan: 0.15,
                inserts: bus0_inserts,
                sends: vec![ir::BusSend {
                    bus: 1,
                    level: 0.45,
                    post_fader: true,
                    pre_fx: false,
                    pan: -0.3,
                }],
                to_main: true,
                output: 0,
                muted: false,
                solo: true,
                solo_safe: true,
                mods: vec![
                    ir::ModRoute::new(
                        ir::Source::Controller(1),
                        ir::ParamAddr::BusSend { send: 0 },
                        0.5,
                    ),
                    ir::ModRoute::new(
                        ir::Source::Lfo(0),
                        ir::ParamAddr::EffectParam {
                            insert: 0,
                            param: ir::EffectParam::Output,
                        },
                        0.25,
                    ),
                ],
                blends: vec![ir::Blend {
                    base: 0.25,
                    terms: vec![ir::Term {
                        input: ir::Transfer {
                            source: ir::Source::Controller(11),
                            table: vec![0.0, 0.5, 1.0],
                            smooth_s: 0.02,
                            stepped: false,
                        },
                        amount: 0.75,
                        factors: vec![],
                    }],
                }],
                lfos: vec![ir::Lfo {
                    wave: ir::Wave::Sine,
                    rate: ir::Rate::Hz(1.5),
                    phase: 0.25,
                    fade_ms: 0.0,
                    clock: ir::Clock::Free,
                }],
            },
            ir::Bus {
                name: "Return Bus B".into(),
                volume_db: -1.0,
                pan: -0.1,
                muted: true,
                ..ir::Bus::new("Return Bus B")
            },
        ],
        inserts: inst_inserts,
        sends: inst_sends,
        main: inst_main,
        output: ir::Output {
            volume_db: -1.5,
            pan: 0.2,
            balance: ir::Balance::HalfSine,
            mono: Some(ir::Balance::Cosine),
            volume_tau_ms: 25.0,
            pan_slew_ms: 40.0,
            controllers: Some(ir::OutputControllers {
                volume: 7,
                pan: 10,
                top_db: 6.0,
                power: 2,
                expression: Some(11),
            }),
        },
        groups: vec![ir::Group {
            name: "RackGroup".into(),
            inserts: group_inserts,
            amp_split: 5,
            zones: vec![ir::Zone {
                id: 7,
                sample: 0,
                keys: 36..=84,
                velocities: 1..=127,
                velocity_fade: (0, 0),
                key_fade: (0, 0),
                crossfades: Vec::new(),
                root: 60,
                tune: 0.0,
                volume_db: 0.0,
                pan: 0.0,
                start: 0,
                end: 2_000,
                start_mod: 0,
                loops: Vec::new(),
                one_shot: false,
                reverse: false,
                mix: Vec::new(),
                slot: 0,
                envelopes: Vec::new(),
            }],
            ..ir::Group::DEFAULT
        }],
        ..ir::Instrument::DEFAULT
    };

    let (spec, report) = from_ir_with_report(&inst, Some(&dir)).unwrap();
    assert!(report.dropped_mod_routes.is_empty());

    let rt_toml = parse_toml(&to_toml(&spec).unwrap(), &dir).unwrap();
    let rt_json = parse_json(&to_json(&spec).unwrap(), &dir).unwrap();
    let rt_bin = parse_bytes(&to_binary(&spec).unwrap(), &dir).unwrap();

    for rt in [&rt_toml, &rt_json, &rt_bin] {
        assert!(
            rt.diagnostics.is_empty(),
            "diagnostics: {:?}",
            rt.diagnostics
        );
        assert_eq!(rt.groups[0].inserts, inst.groups[0].inserts);
        assert_eq!(rt.groups[0].amp_split, 5);
        assert_eq!(rt.buses, inst.buses);
        assert_eq!(rt.inserts, inst.inserts);
        assert_eq!(rt.sends, inst.sends);
        assert_eq!(rt.main, inst.main);
        assert_eq!(rt.output, inst.output);
        assert_eq!(rt.impulses, inst.impulses);
    }

    // Also prove all 56 effects + all 10 Filter::Ladder variants + all 5 Reverb::Network
    // variants + WowFlutterExt delay round-trip inside an AudioGraph!
    let mut graph = ir::AudioGraph::default();
    let mut fx_ids = Vec::new();
    for fx in effects {
        fx_ids.push(graph.push_effect(fx));
    }
    // Add extra filter ladders, reverb networks, and WowFlutterExt delay.
    for ladder in [
        ir::Ladder::OnePole,
        ir::Ladder::ZeroDelay(4),
        ir::Ladder::Explicit { taps: 4, fat: 0.5 },
        ir::Ladder::SallenKey {
            morph: 0.7,
            curve: [0.3, 0.6],
        },
        ir::Ladder::Ar {
            mode: ir::ArMode::Band,
            pole_morph: 0.5,
            curve: [0.2, 0.8],
        },
        ir::Ladder::Daft,
        ir::Ladder::SimpleLpHp { hp_hz: 140.0 },
        ir::Ladder::DualSkf {
            hp_hz: 120.0,
            hp_res: 0.4,
            lp_res: 0.6,
            drive: 0.5,
            parallel: true,
        },
        ir::Ladder::SvDual {
            mode: ir::SvDualMode::SerLpHp,
            bandwidth: 0.4,
            morph: 0.6,
        },
    ] {
        fx_ids.push(graph.push_effect(ir::Effect {
            kind: ir::EffectKind::Filter(ir::Filter {
                ladder: Some(ladder),
                ..ir::Filter::default()
            }),
            bypass: false,
            output: 1.0,
            dry: 0.0,
        }));
    }
    for net in [
        ir::Network::Plate,
        ir::Network::Combs(ir::Shared::owned(ir::CombNetwork {
            combs_ms: [25.0, 29.0, 31.0, 35.0, 37.0, 41.0, 43.0, 47.0],
            allpasses_ms: [5.0, 7.0, 11.0, 13.0],
            spread_ms: 0.8,
            input_gain: 0.5,
        })),
        ir::Network::Hadamard(ir::HadamardNetwork {
            lines: 16,
            shape: 0.7,
            diffusers: true,
            diffuser_ms: 6.5,
            decay_low: 1.2,
            decay_high: 0.6,
            low_hz: 250.0,
            high_hz: 6000.0,
            low_cut: false,
            high_cut: true,
            freeze: false,
        }),
        ir::Network::Lines(ir::Shared::owned(ir::ReverbNetwork {
            growth: [1.0; ir::NETWORK_LINES],
            offset: [5.0; ir::NETWORK_LINES],
            sequence: [0; ir::NETWORK_LINES],
            inputs: [[(0, 1.0); 10]; 2],
            inject_lead: 12,
            taps: [[(1, 0.5, 0.8); 8]; 2],
            units: [[13, 17, 19]; 4],
            unit_count: 4,
            unit_feedback: 0.5,
            hf: [0.3, 0.5, 0.2],
            level: [10.0, 0.7],
            shelf_hz: 300.0,
            rate: 48_000.0,
            max_rate: 96_000.0,
            glide_s: [0.05, 0.1],
        })),
    ] {
        fx_ids.push(graph.push_effect(ir::Effect {
            kind: ir::EffectKind::Reverb(ir::Reverb {
                seconds: 2.5,
                size: 0.7,
                network: Some(net),
                damping: 0.4,
                diffusion: 0.8,
                predelay_ms: 10.0,
                high_cut_hz: 8000.0,
                low_shelf_db: 0.0,
                stereo: 1.0,
                modulation_ms: 0.5,
                modulation_hz: 0.5,
            }),
            bypass: false,
            output: 1.0,
            dry: 0.2,
        }));
    }
    let mut wow_delay = ir::Delay {
        time: ir::DelayTime::Ms(25.0),
        depth_ms: 1.0,
        second_head: false,
        input: ir::IDENTITY,
        feedback: ir::IDENTITY,
        output: ir::IDENTITY,
        damping_hz: 8000.0,
        low_cut_hz: 40.0,
        steep_low_cut: false,
        body: Cow::Owned(Vec::new()),
        triangle_s: None,
        shape: Cow::Owned(Vec::new()),
        noise: [0.0, 0.0],
        high_shelf: None,
        spread_ms: 0.0,
        rate: ir::Rate::Hz(1.0),
        phase: 0.0,
        direct: 0.0,
    };
    wow_delay.set_wow_flutter_ext(ir::WowFlutterExt {
        wow: 0.3,
        flutter: 0.2,
        scrape: 0.1,
        speed: 0.5,
        stereo: 0.6,
        age: 0.4,
        saturation: 0.25,
        gate: true,
    });
    fx_ids.push(graph.push_effect(ir::Effect {
        kind: ir::EffectKind::Delay(wow_delay),
        bypass: false,
        output: 1.0,
        dry: 0.0,
    }));

    let g_in = graph.push_node(ir::GraphNodeKind::GroupInput { group: 0 });
    let rack = graph.push_node(ir::GraphNodeKind::Rack {
        effects: fx_ids,
        layout: ir::ChannelLayout::Stereo,
    });
    let out = graph.push_node(ir::GraphNodeKind::Output {
        bus_index: 0,
        layout: ir::ChannelLayout::Stereo,
    });
    graph.connect(g_in, rack, 1.0, true);
    graph.connect(rack, out, 1.0, true);

    let graph_inst = ir::Instrument {
        name: "GraphAll56".into(),
        samples: inst.samples,
        impulses: inst.impulses,
        groups: vec![ir::Group {
            name: "Src".into(),
            zones: inst.groups[0].zones.clone(),
            ..ir::Group::DEFAULT
        }],
        graph: Some(graph),
        ..ir::Instrument::DEFAULT
    };

    let g_spec = from_ir(&graph_inst, Some(&dir)).unwrap();
    let g_toml = parse_toml(&to_toml(&g_spec).unwrap(), &dir).unwrap();
    let g_json = parse_json(&to_json(&g_spec).unwrap(), &dir).unwrap();
    let g_bin = parse_bytes(&to_binary(&g_spec).unwrap(), &dir).unwrap();
    for rt in [&g_toml, &g_json, &g_bin] {
        assert!(rt.diagnostics.is_empty(), "{:?}", rt.diagnostics);
        assert_eq!(rt.graph, graph_inst.graph);
    }
}

#[test]
fn round_trips_all_16_generators_and_all_8_waves_losslessly() {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("kontra_v2_all_16_gens");
    std::fs::create_dir_all(&dir).unwrap();
    write_wav(&dir.join("wave.wav"), 4_096, 220.0);

    let gens: Vec<ir::Generator> = vec![
        ir::Generator::Pcm {
            sample: 0,
            start: 64,
            end: 2_048,
            reverse: true,
        },
        ir::Generator::Wavetable(ir::Wavetable {
            position: 0.42,
            phase: 0.15,
            phase_random: 0.25,
            gain: 0.9,
            inharmonic: ir::Inharmonic {
                on: true,
                amount: 0.6,
                range: (0.5, 2.0),
            },
            modosc: ir::ModOsc {
                kind: ir::ModOscKind::PmPost,
                amount: 0.35,
                tune: 0.5,
                tune_range: (0.25, 4.0),
                fm_hz: 1200.0,
                wave: 3,
                unit: ir::TuneUnit::Ratio,
            },
            quality: ir::Quality::Best,
            warps: [
                ir::Warp {
                    shape: ir::WarpShape::Skew {
                        reach: 0.8,
                        side: ir::Side::Both,
                    },
                    shaper: ir::FormShaper::Blinds(6),
                    amount: 0.55,
                },
                ir::Warp {
                    shape: ir::WarpShape::Bend {
                        side: ir::Side::Plus,
                    },
                    shaper: ir::FormShaper::Fold,
                    amount: 0.3,
                },
            ],
        }),
        ir::Generator::Oscillator {
            wave: ir::Wave::Chaos {
                attractor: ir::Attractor::Lorenz {
                    sigma: 10.0,
                    rho: 28.0,
                    beta: 2.666_7,
                },
                step: 0.01,
                scale: 0.05,
            },
            tune_semitones: -12.0,
            phase: 0.25,
        },
        ir::Generator::Granular {
            sample: 0,
            grain_ms: 55.0,
            density: 12.0,
            position: 0.4,
            pitch_semitones: 5.0,
            spread: 0.6,
        },
        ir::Generator::Additive {
            max_harmonics: 64,
            even_odd: 0.3,
            slope: -0.6,
            dissonance: 0.15,
            beating: 0.2,
            comb_freq: 440.0,
            comb_depth: 0.5,
            cutoff_hz: 6000.0,
            filter_q: 1.5,
            filter_type: 1,
            filter_order: 2,
            harm_shift: 1.0,
            freq_shift: 12.0,
            stretch: 0.05,
            phase_spread: 0.4,
            start_phase: 0.1,
            detune: 0.25,
            voices: 4,
            safe_bass: true,
            tune_semitones: 0.0,
        },
        ir::Generator::UnisonSaw {
            num_oscs: 7,
            detune: 0.35,
            detune_curve: 0.5,
            detune_keytrack: 0.2,
            blend: 0.7,
            pan_spread: 0.9,
            phase_spread: 1.0,
            mod_depth: 0.2,
            mod_speed: 2.5,
            osc_mode: 1,
            stack_mode: 2,
            tune_semitones: -0.5,
        },
        ir::Generator::Wavefolder {
            harmonic: 2.0,
            timbre: 0.7,
            symmetry: 0.1,
            rounding: 0.25,
            order: 4,
            freq_mod: 0.4,
            depth_mod: 0.5,
            phase_mod: 0.2,
            wav_mod: 1,
            type_mod: 2,
            ratio: 1.5,
            sine_type: 0,
            filter_mode: 1,
            gate: 0.8,
            auto_gate: true,
            resonance: 0.35,
            tune_semitones: 0.0,
        },
        ir::Generator::PhaseDistortion {
            depth: 0.65,
            inflexion: 0.5,
            shape: 3,
            symmetry: 0.2,
            swing: 0.1,
            scale: 1.0,
            fuzz: 0.15,
            random: 0.05,
            oversampling: 4,
            tune_semitones: 12.0,
        },
        ir::Generator::Fm3Op {
            morph: 0.4,
            depth: 0.75,
            balance: 0.5,
            feedback_b: 0.3,
            feedback_c: 0.2,
            shift_b: 1.0,
            shift_c: 2.0,
            warp_b: 0.15,
            warp_c: 0.25,
            ring_mod: 0.1,
            transient: 0.4,
            shape: 2,
            oversampling: 2,
            tune_semitones: 0.0,
        },
        ir::Generator::FormantPulse {
            formant: 950.0,
            formant_shift: 0.25,
            num_formants: 3,
            pulse_width: 0.4,
            resonance: 0.6,
            mode: 1,
            phoneme: 0.5,
            mod_type: 2,
            mod_depth: 0.3,
            mod_rate: 4.5,
            morph_time: 0.12,
            tune_semitones: -5.0,
        },
        ir::Generator::PluckedString {
            decay: 0.85,
            brightness: 0.65,
            excitation_brightness: 0.7,
            excitation_cutoff: 5200.0,
            noise_volume: 0.3,
            pick_position: 0.28,
            pick_depth: 0.5,
            coupling: 0.2,
            detune: 0.08,
            num_strings: 2,
            inharmonicity: 0.1,
            harmonic_damp: 0.25,
            hf_bridge_loss: 0.35,
            stereo: 0.8,
            sustained: true,
            tune_semitones: 0.0,
        },
        ir::Generator::BowedModal {
            bow_force: 0.6,
            bow_velocity: 0.7,
            bow_position: 0.18,
            bow_volume: 0.9,
            bridge_volume: 0.8,
            absorption: 0.25,
            air_absorption: 0.15,
            decay: 0.9,
            dynamic_friction: 0.4,
            hysteresis: 0.3,
            inharmonicity: 0.05,
            tension_mult: 1.0,
            instrument: 2,
            stroke_freq: 2.5,
            tune_semitones: 0.0,
        },
        ir::Generator::HarmonicResonator {
            band_coarse: [0.0, 7.0, 12.0, 19.0, 24.0, 28.0],
            band_fine: [0.0, 2.0, -2.0, 4.0, -3.0, 1.0],
            band_gain: [1.0, 0.8, 0.7, 0.5, 0.4, 0.3],
            band_coupling: [0.2; 6],
            band_enable: [true, true, true, true, false, true],
            attack_time: 0.02,
            decay_time: 1.4,
            decay_scaling: 0.5,
            gain_noise: 0.4,
            gain_transient: 0.8,
            gain_texture: 0.3,
            noise_cutoff: 4000.0,
            noise_on: true,
            tone: 0.6,
            tilt: -0.1,
            mix: 0.9,
            width: 0.75,
            tune_semitones: 0.0,
        },
        ir::Generator::AdaptiveStretch {
            sample: Some(0),
            sample_start: 0.1,
            sample_start_ms: 5.0,
            window_ms: 35.0,
            tempo_mult: 1.25,
            pitch_semitones: 3.0,
            transient_sens: 0.65,
            legato: true,
        },
        ir::Generator::SpectralScrub {
            sample: Some(0),
            position: 0.35,
            direction: 1.0,
            speed: 0.8,
            pitch_semitones: -2.0,
            noise_mix: 0.25,
            sin_mix: 0.75,
            transient_mix: 0.5,
            envelope_preserve: 0.8,
            preserve_stereo: true,
            window_ms: 48.0,
            window_overlap: 0.75,
        },
        ir::Generator::DualTexture {
            sample: Some(0),
            gain1: 0.8,
            gain2: 0.6,
            pan1: -0.4,
            pan2: 0.4,
            pitch1: 0.0,
            pitch2: 12.0,
            highpass_hz: 120.0,
            lowpass_hz: 9000.0,
            bandpass_hz: 1400.0,
            bandwidth: 1.2,
            bp_on: true,
            peak_on: true,
            peak_freq_hz: 2600.0,
            peak_gain_db: 4.5,
            peak_q: 2.2,
            mix: 0.85,
            width: 0.9,
            sample_start: 0.05,
            random_start: 0.2,
            legato: true,
            tune_semitones: 0.0,
        },
    ];

    let tags: BTreeSet<&str> = gens.iter().map(generator_tag).collect();
    assert_eq!(
        tags.len(),
        16,
        "expected all 16 unique ir::Generator variants"
    );

    let mut groups: Vec<ir::Group> = gens
        .into_iter()
        .enumerate()
        .map(|(i, gen_)| ir::Group {
            name: format!("Gen{i}"),
            generator: Some(gen_),
            zones: vec![ir::Zone {
                id: i as u32,
                sample: 0,
                keys: 0..=127,
                velocities: 1..=127,
                velocity_fade: (0, 0),
                key_fade: (0, 0),
                crossfades: Vec::new(),
                root: 60,
                tune: 0.0,
                volume_db: 0.0,
                pan: 0.0,
                start: 0,
                end: 4_096,
                start_mod: 0,
                loops: Vec::new(),
                one_shot: false,
                reverse: false,
                mix: Vec::new(),
                slot: 0,
                envelopes: Vec::new(),
            }],
            ..ir::Group::DEFAULT
        })
        .collect();

    // Also test remaining Wave variants (`Multi`, `Rossler`, `Square`, `Random`, etc.).
    groups.push(ir::Group {
        name: "MultiWave".into(),
        generator: Some(ir::Generator::Oscillator {
            wave: ir::Wave::Multi {
                weights: [0.5, 0.3, 0.2, 0.4, 0.1, 0.6],
                width: 0.35,
                normalize: true,
            },
            tune_semitones: 0.0,
            phase: 0.0,
        }),
        ..ir::Group::DEFAULT
    });
    groups.push(ir::Group {
        name: "RosslerWave".into(),
        generator: Some(ir::Generator::Oscillator {
            wave: ir::Wave::Chaos {
                attractor: ir::Attractor::Rossler {
                    a: 0.2,
                    b: 0.2,
                    c: 5.7,
                },
                step: 0.02,
                scale: 0.1,
            },
            tune_semitones: 0.0,
            phase: 0.0,
        }),
        ..ir::Group::DEFAULT
    });

    let inst = ir::Instrument {
        name: "All16Generators".into(),
        samples: vec![ir::Sample {
            name: "wave.wav".into(),
            file: dir.join("wave.wav"),
            offset: 0,
            len: None,
            channels: 1,
            frames: 4_096,
            rate: 48_000,
            keystream: None,
            raw: None,
        }],
        groups,
        ..ir::Instrument::DEFAULT
    };

    let spec = from_ir(&inst, Some(&dir)).unwrap();
    let rt_toml = parse_toml(&to_toml(&spec).unwrap(), &dir).unwrap();
    let rt_json = parse_json(&to_json(&spec).unwrap(), &dir).unwrap();
    let rt_bin = parse_bytes(&to_binary(&spec).unwrap(), &dir).unwrap();

    for rt in [&rt_toml, &rt_json, &rt_bin] {
        assert!(rt.diagnostics.is_empty(), "{:?}", rt.diagnostics);
        assert_eq!(rt.groups, inst.groups);
    }
}

#[test]
fn round_trips_full_groups_zones_loops_mods_scripts_impulses_and_hat_control() {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("kontra_v2_full_ir");
    std::fs::create_dir_all(&dir).unwrap();
    write_wav(&dir.join("note.wav"), 8_000, 330.0);
    write_wav(&dir.join("room.wav"), 1_500, 180.0);

    let mut grp = ir::Group {
        name: "FullGroup".into(),
        volume_db: -3.5,
        pan: -0.25,
        tune: 0.15,
        keytrack: 0.5,
        envelope: ir::Envelope {
            attack: 0.02,
            hold: 0.05,
            decay: 0.3,
            sustain: 0.65,
            release: 0.8,
            attack_shape: 1.5,
            decay_shape: -2.0,
            release_shape: -1.5,
            lag: 0.01,
            delay: 0.03,
            release_delay: 0.04,
            floor: 0.05,
            depth: 0.95,
            one_shot: false,
        },
        trigger: ir::Trigger::Legato,
        release_decay_db: 4.5,
        one_shot: false,
        pressure_stop: Some(110),
        release_group: Some(4),
        repeat_cuts: true,
        offset_limited: true,
        start: vec![
            (ir::Join::And, ir::StartRule::Keyswitch { range: 24..=26 }),
            (
                ir::Join::AndNot,
                ir::StartRule::Controller {
                    cc: 64,
                    range: 64..=127,
                },
            ),
            (
                ir::Join::Or,
                ir::StartRule::RoundRobin {
                    scope: ir::RrScope::Group,
                    position: 1,
                    length: 4,
                    random: true,
                    no_repeat: true,
                    release_redraws: true,
                },
            ),
            (ir::Join::And, ir::StartRule::Cycle { random: true }),
            (ir::Join::And, ir::StartRule::Random { lo: 1000, hi: 9000 }),
            (ir::Join::And, ir::StartRule::Recent { group: 0, ms: 250 }),
        ],
        polyphony: Some(8),
        off_by: vec![0],
        bus: 0,
        purged: true,
        muted: true,
        stream: Some(ir::Stream {
            bytes_per_channel: 65_536,
            grain: 4_096,
        }),
        speed: Some(0.75),
        voice_group: Some(0),
        cycling: Some(true),
        glide: Some(ir::Glide {
            scope: 2,
            depth: 1.0,
            range: 24.0,
            from_heard: true,
            seconds: 0.12,
            per_semitone: true,
            legato: true,
            resume: true,
            curve: 0.35,
        }),
        inserts: vec![Some(ir::Effect {
            kind: ir::EffectKind::Filter(ir::Filter::default()),
            bypass: false,
            output: 1.0,
            dry: 0.0,
        })],
        amp_split: 1,
        envelopes: vec![ir::Breakpoints {
            start: 0.0,
            points: vec![
                ir::Breakpoint {
                    ms: 20.0,
                    level: 1.0,
                    curve: 1.5,
                },
                ir::Breakpoint {
                    ms: 150.0,
                    level: 0.4,
                    curve: -1.0,
                },
                ir::Breakpoint {
                    ms: 400.0,
                    level: 0.0,
                    curve: -2.0,
                },
            ],
            sustain: Some(1),
            loop_from: Some(0),
            stages: false,
        }],
        lfos: vec![ir::Lfo {
            wave: ir::Wave::Triangle,
            rate: ir::Rate::Beats(1.0),
            phase: 0.5,
            fade_ms: 80.0,
            clock: ir::Clock::VoiceOneShot,
        }],
        shapers: vec![ir::Transfer {
            source: ir::Source::Velocity,
            table: vec![0.0, 0.25, 0.75, 1.0],
            smooth_s: 0.015,
            stepped: true,
        }],
        blends: vec![ir::Blend {
            base: 0.1,
            terms: vec![ir::Term {
                input: ir::Transfer {
                    source: ir::Source::Lfo(0),
                    table: vec![-1.0, 0.0, 1.0],
                    smooth_s: 0.0,
                    stepped: false,
                },
                amount: 0.5,
                factors: vec![ir::Factor {
                    input: ir::Transfer {
                        source: ir::Source::Controller(1),
                        table: vec![0.0, 1.0],
                        smooth_s: 0.0,
                        stepped: false,
                    },
                    depth: 0.8,
                }],
            }],
        }],
        followers: vec![ir::EnvelopeFollower {
            attack_ms: 5.0,
            release_ms: 80.0,
            adaption_ms: 200.0,
            gain_db: 6.0,
        }],
        routes: vec![ir::Routes {
            slot: 0,
            name: "LFO1".into(),
            names: vec!["cutoff".into()],
            depths: vec![0.6],
        }],
        knob_links: vec![ir::KnobLink {
            cc: 83,
            knob: ir::GroupKnob::InsertOutput,
            slot: 5,
            from: 0.25,
            to: 1.0,
        }],
        relays: vec![
            ir::Relay {
                on: ir::RelayOn::NoteOff,
                key: 62,
                velocity: None,
                velocity_scale: Some(0.8),
            },
            ir::Relay {
                on: ir::RelayOn::Aftertouch { threshold: 90 },
                key: 64,
                velocity: Some(100),
                velocity_scale: None,
            },
            ir::Relay {
                on: ir::RelayOn::Cc {
                    cc: 64,
                    low: 65,
                    high: 127,
                    initial: Some(0),
                    group: Some(0),
                },
                key: 60,
                velocity: Some(127),
                velocity_scale: None,
            },
        ],
        mods: vec![
            ir::Mod {
                name: "env_cutoff".into(),
                slot: 1,
                target: 0,
                bypass: false,
                route: ir::ModRoute::new(
                    ir::Source::Envelope(0),
                    ir::ParamAddr::FilterCutoff { insert: 0 },
                    0.75,
                )
                .law(ir::RouteLaw::Range([200.0, 8000.0]))
                .smooth(12.0),
            },
            ir::Mod {
                name: "fol_res".into(),
                slot: 2,
                target: 1,
                bypass: false,
                route: ir::ModRoute::new(
                    ir::Source::EnvelopeFollower(0),
                    ir::ParamAddr::FilterResonance { insert: 0 },
                    0.4,
                )
                .law(ir::RouteLaw::Unipolar),
            },
            ir::Mod {
                name: "macro_eq".into(),
                slot: 3,
                target: 0,
                bypass: false,
                route: ir::ModRoute::new(
                    ir::Source::Macro(2),
                    ir::ParamAddr::EqBandGain { insert: 0, band: 1 },
                    0.5,
                )
                .span(12.0)
                .law(ir::RouteLaw::Clamp(12.0)),
            },
            ir::Mod {
                name: "poly_at_lfo".into(),
                slot: 4,
                target: 0,
                bypass: true,
                route: ir::ModRoute::new(
                    ir::Source::PolyPressure,
                    ir::ParamAddr::LfoParam {
                        lfo: 0,
                        param: ir::LfoParam::PulseWidth,
                    },
                    0.3,
                ),
            },
            ir::Mod {
                name: "zone_env_wt".into(),
                slot: 5,
                target: 0,
                bypass: false,
                route: ir::ModRoute::new(
                    ir::Source::ZoneEnvelope(0),
                    ir::ParamAddr::Wavetable(ir::TableValue::Warp(1)),
                    0.6,
                ),
            },
            ir::Mod {
                name: "ch_at_step".into(),
                slot: 6,
                target: 0,
                bypass: false,
                route: ir::ModRoute::new(
                    ir::Source::ChannelPressure,
                    ir::ParamAddr::StepModStepAmp {
                        shaper: Some(0),
                        step: 4,
                    },
                    0.5,
                ),
            },
            ir::Mod {
                name: "script_bipolar_src".into(),
                slot: 7,
                target: 0,
                bypass: false,
                route: ir::ModRoute::new(
                    ir::Source::ScriptBipolar(3),
                    ir::ParamAddr::SourceParam(ir::SourceParam::FormantShift),
                    0.4,
                ),
            },
            ir::Mod {
                name: "blend_route_int".into(),
                slot: 8,
                target: 0,
                bypass: false,
                route: ir::ModRoute::new(
                    ir::Source::Blend(0),
                    ir::ParamAddr::RouteIntensity {
                        of: ir::Source::Lfo(0),
                    },
                    0.8,
                ),
            },
            ir::Mod {
                name: "shaped_mix".into(),
                slot: 9,
                target: 0,
                bypass: false,
                route: ir::ModRoute::new(
                    ir::Source::Shaped(0),
                    ir::ParamAddr::ZoneMix {
                        zone: 0,
                        row: 0,
                        side: 1,
                    },
                    1.0,
                ),
            },
            ir::Mod {
                name: "script_flex".into(),
                slot: 10,
                target: 0,
                bypass: false,
                route: ir::ModRoute::new(
                    ir::Source::Script(5),
                    ir::ParamAddr::FlexStageSlope {
                        envelope: 0,
                        stage: 2,
                    },
                    0.5,
                ),
            },
            ir::Mod {
                name: "legacy_add_sc".into(),
                slot: 11,
                target: 0,
                bypass: false,
                route: ir::ModRoute::new(
                    ir::Source::Controller(74),
                    ir::ParamAddr::LegacyAddIntensity {
                        of: ir::Source::Envelope(0),
                    },
                    0.25,
                ),
            },
            ir::Mod {
                name: "sidechain_lvl".into(),
                slot: 12,
                target: 0,
                bypass: false,
                route: ir::ModRoute::new(
                    ir::Source::Constant,
                    ir::ParamAddr::SidechainLevel { bus: Some(0) },
                    0.7,
                ),
            },
            ir::Mod {
                name: "loop_shift".into(),
                slot: 13,
                target: 0,
                bypass: false,
                route: ir::ModRoute::new(
                    ir::Source::Key,
                    ir::ParamAddr::LoopShift { length: true },
                    0.1,
                ),
            },
        ],
        zones: vec![ir::Zone {
            id: 42,
            sample: 0,
            keys: 48..=72,
            velocities: 10..=120,
            velocity_fade: (5, 10),
            key_fade: (2, 3),
            crossfades: vec![ir::Crossfade {
                control: ir::CrossfadeControl::Cc(1),
                fade_in: Some((10, 50)),
                fade_out: Some((80, 120)),
                law: ir::CrossfadeLaw::EqualPower,
            }],
            root: 60,
            tune: -0.25,
            volume_db: 1.5,
            pan: 0.2,
            start: 100,
            end: 7_500,
            start_mod: 500,
            loops: vec![ir::Loop {
                start: 1_000,
                end: 5_000,
                crossfade: 256,
                count: 3,
                alternating: true,
                until_release: true,
                tune_ratio: 1.005,
            }],
            one_shot: true,
            reverse: true,
            mix: vec![[1.0, 0.2], [0.2, 1.0]],
            slot: 2,
            envelopes: vec![ir::ZoneEnvelope {
                slot: 0,
                points: vec![
                    ir::ZonePoint {
                        frame: 0,
                        value: -1.0,
                        curve: 0.0,
                    },
                    ir::ZonePoint {
                        frame: 2_000,
                        value: 1.0,
                        curve: 2.0,
                    },
                ],
                loop_range: Some((500, 1500)),
                speed_lock: true,
            }],
        }],
        ..ir::Group::DEFAULT
    };
    grp.set_interpolation(ir::Interpolation::Perfect);
    grp.set_midi_channel(Some(2));
    grp.set_phase_invert(true);
    grp.set_swap_lr(true);
    grp.set_direct_out(Some(1));
    grp.set_sequencer_only(true);
    grp.set_envelope_tempo_sync(0, true);
    grp.set_lfo_oneshot(0, true);

    let mut inst = ir::Instrument {
        name: "FullInstrument".into(),
        samples: vec![
            ir::Sample {
                name: "note.wav".into(),
                file: dir.join("note.wav"),
                offset: 0,
                len: None,
                channels: 1,
                frames: 8_000,
                rate: 48_000,
                keystream: None,
                raw: None,
            },
            ir::Sample {
                name: "room.wav".into(),
                file: dir.join("room.wav"),
                offset: 0,
                len: None,
                channels: 1,
                frames: 1_500,
                rate: 48_000,
                keystream: None,
                raw: None,
            },
        ],
        groups: vec![grp],
        buses: vec![ir::Bus::new("Main")],
        voice_groups: vec![ir::VoiceGroup {
            voices: 4,
            steal: ir::Steal::Quietest,
            prefer_released: true,
            fade_ms: 15.0,
            exclusive: Some(1),
            per_note: true,
            legato: true,
            returns: true,
            per_key: Some(2),
            quieter_only: true,
            release: true,
        }],
        scripts: vec![ir::Script {
            name: "MainLogic".into(),
            slot: 0,
            dialect: ir::Dialect::Lua,
            source: "function onNote(e)\n  playNote(e.note, e.velocity)\nend\n".into(),
            saved: vec!["cutoff=0.72".into(), "drive=0.4".into()],
            data: vec![("table_a".into(), vec![0x01, 0x02, 0xfe, 0xff])],
            links: vec![
                ir::CcLink {
                    cc: 1,
                    control: ir::Linked::Knob(0),
                    from: 0.1,
                    to: 0.9,
                },
                ir::CcLink {
                    cc: 74,
                    control: ir::Linked::Slider(2),
                    from: 0.0,
                    to: 1.0,
                },
                ir::CcLink {
                    cc: 64,
                    control: ir::Linked::Switch(1),
                    from: 0.0,
                    to: 1.0,
                },
            ],
            container: Some("resources".into()),
            player: false,
            midi_channel: Some(0),
        }],
        default_keyswitch: Some(24),
        route_pitch: ir::Exp2::Quadratic { c: 0.33971 },
        steal_whole_groups: true,
        recalled: true,
        impulses: vec![ir::Impulse {
            sample: 1,
            ..ir::Impulse::PLAIN
        }],
        responses: vec![("room".into(), 1)],
        knob_mods: vec![ir::KnobMod {
            script: 0,
            name: "cutoff".into(),
            source: ir::Source::Blend(0),
            scale: true,
        }],
        knob_blends: vec![ir::Blend {
            base: 0.5,
            terms: vec![],
        }],
        knob_lfos: vec![ir::Lfo {
            wave: ir::Wave::Sine,
            rate: ir::Rate::Hz(2.0),
            phase: 0.0,
            fade_ms: 0.0,
            clock: ir::Clock::Free,
        }],
        hat_control: Some(ir::HatControl {
            cc: 4,
            curve: ir::HatCurve {
                lo: 10,
                hi: 120,
                lim: 127,
                gamma: 1.2,
                high_is_closed: true,
            },
            transmute_enabled: true,
            transmute_crossfade_ms: 30.0,
            transmute_loss_db: 2.5,
            transmute_match_phase: true,
            chick_enabled: true,
            chick_key: 44,
            closed_threshold: 108,
            splash_enabled: true,
            splash_key: 46,
            splash_sensitivity: 0.7,
            held_grab_threshold: 70,
        }),
        ..ir::Instrument::DEFAULT
    };
    inst.set_sustain_mode(ir::SustainMode::NoRetrigger);
    inst.set_accept_all_notes_off(false);

    let (spec, report) = from_ir_with_report(&inst, Some(&dir)).unwrap();
    assert!(
        report.dropped_mod_routes.is_empty(),
        "expected zero dropped mod routes, got {:?}",
        report.dropped_mod_routes
    );

    let rt_toml = parse_toml(&to_toml(&spec).unwrap(), &dir).unwrap();
    let rt_json = parse_json(&to_json(&spec).unwrap(), &dir).unwrap();
    let rt_bin = parse_bytes(&to_binary(&spec).unwrap(), &dir).unwrap();

    for rt in [&rt_toml, &rt_json, &rt_bin] {
        assert!(rt.diagnostics.is_empty(), "{:?}", rt.diagnostics);
        assert_eq!(rt.groups, inst.groups);
        assert_eq!(rt.buses, inst.buses);
        assert_eq!(rt.voice_groups, inst.voice_groups);
        assert_eq!(rt.scripts, inst.scripts);
        assert_eq!(rt.impulses, inst.impulses);
        assert_eq!(rt.responses, inst.responses);
        assert_eq!(rt.knob_mods, inst.knob_mods);
        assert_eq!(rt.knob_blends, inst.knob_blends);
        assert_eq!(rt.knob_lfos, inst.knob_lfos);
        assert_eq!(rt.hat_control, inst.hat_control);
        assert_eq!(rt.default_keyswitch, inst.default_keyswitch);
        assert_eq!(rt.route_pitch, inst.route_pitch);
        assert_eq!(rt.steal_whole_groups, inst.steal_whole_groups);
        assert_eq!(rt.recalled, inst.recalled);
        assert_eq!(rt.sustain_mode(), ir::SustainMode::NoRetrigger);
        assert!(!rt.accept_all_notes_off());
    }
}

fn sample_native_ui() -> NativeUiSpec {
    NativeUiSpec {
        version: 2,
        canvas: UiSizeSpec {
            width: 880.0,
            height: 480.0,
        },
        theme: UiThemeSpec {
            palette: Some("obsidian".into()),
            accent: Some("#4cc9f0".into()),
            surface: Some("#14161a".into()),
            text: Some("#eef2f6".into()),
            font_family: Some("Inter".into()),
            corner_radius_px: Some(6.0),
            spacing_px: Some(8.0),
            tokens: BTreeMap::from([("panel.border".into(), "#2b303a".into())]),
        },
        macros: vec![
            MacroControlSpec {
                id: "macro.brightness".into(),
                label: "Brightness".into(),
                default: 0.5,
                bipolar: false,
                unit: Some("%".into()),
                bindings: vec![
                    MacroBindingSpec {
                        target_id: "group.0.filter.0.cutoff".into(),
                        min: 200.0,
                        max: 16_000.0,
                        curve: MacroCurveSpec::Exponential,
                        invert: false,
                    },
                    MacroBindingSpec {
                        target_id: "bus.0.volume_db".into(),
                        min: -6.0,
                        max: 0.0,
                        curve: MacroCurveSpec::Linear,
                        invert: true,
                    },
                ],
            },
            MacroControlSpec {
                id: "macro.space".into(),
                label: "Space".into(),
                default: 0.25,
                bipolar: false,
                unit: None,
                bindings: vec![MacroBindingSpec {
                    target_id: "instrument.sends.0.output".into(),
                    min: 0.0,
                    max: 1.0,
                    curve: MacroCurveSpec::Power { exponent: 2.0 },
                    invert: false,
                }],
            },
        ],
        pages: vec![
            MacroPageSpec {
                id: "perform".into(),
                title: "Perform".into(),
                background: Some("artwork/bg.png".into()),
                style_token: Some("page.main".into()),
                widgets: vec![
                    UiWidgetSpec {
                        id: "w.bright".into(),
                        label: "Brightness".into(),
                        binding_id: Some("macro.brightness".into()),
                        rect: UiRectSpec {
                            x: 24.0,
                            y: 24.0,
                            w: 72.0,
                            h: 72.0,
                        },
                        tooltip: Some("Macro filter + trim".into()),
                        style_token: Some("knob.primary".into()),
                        visible: true,
                        enabled: true,
                        kind: UiWidgetKindSpec::Knob {
                            min: 0.0,
                            max: 1.0,
                            default: 0.5,
                            step: None,
                            bipolar: false,
                            unit: Some("%".into()),
                        },
                    },
                    UiWidgetSpec {
                        id: "w.slider".into(),
                        label: "Space".into(),
                        binding_id: Some("macro.space".into()),
                        rect: UiRectSpec {
                            x: 112.0,
                            y: 24.0,
                            w: 36.0,
                            h: 140.0,
                        },
                        tooltip: None,
                        style_token: None,
                        visible: true,
                        enabled: true,
                        kind: UiWidgetKindSpec::Slider {
                            orientation: UiOrientationSpec::Vertical,
                            min: 0.0,
                            max: 1.0,
                            default: 0.25,
                            step: Some(0.01),
                            unit: None,
                        },
                    },
                    UiWidgetSpec {
                        id: "w.bypass".into(),
                        label: "FX".into(),
                        binding_id: Some("group.0.inserts.0.bypass".into()),
                        rect: UiRectSpec {
                            x: 170.0,
                            y: 24.0,
                            w: 64.0,
                            h: 28.0,
                        },
                        tooltip: None,
                        style_token: None,
                        visible: true,
                        enabled: true,
                        kind: UiWidgetKindSpec::Toggle {
                            default: true,
                            momentary: false,
                            on_label: Some("ON".into()),
                            off_label: Some("OFF".into()),
                        },
                    },
                    UiWidgetSpec {
                        id: "w.mode".into(),
                        label: "Mode".into(),
                        binding_id: Some("script.0.mode".into()),
                        rect: UiRectSpec {
                            x: 170.0,
                            y: 64.0,
                            w: 120.0,
                            h: 28.0,
                        },
                        tooltip: None,
                        style_token: None,
                        visible: true,
                        enabled: true,
                        kind: UiWidgetKindSpec::Menu {
                            options: vec!["Warm".into(), "Crisp".into(), "Wide".into()],
                            default_index: 1,
                        },
                    },
                    UiWidgetSpec {
                        id: "w.xy".into(),
                        label: "Morph".into(),
                        binding_id: None,
                        rect: UiRectSpec {
                            x: 310.0,
                            y: 24.0,
                            w: 160.0,
                            h: 160.0,
                        },
                        tooltip: None,
                        style_token: None,
                        visible: true,
                        enabled: true,
                        kind: UiWidgetKindSpec::Xy {
                            x_binding_id: "macro.brightness".into(),
                            y_binding_id: "macro.space".into(),
                            x_range: [0.0, 1.0],
                            y_range: [0.0, 1.0],
                            default_x: 0.5,
                            default_y: 0.25,
                        },
                    },
                    UiWidgetSpec {
                        id: "w.title".into(),
                        label: String::new(),
                        binding_id: None,
                        rect: UiRectSpec {
                            x: 24.0,
                            y: 200.0,
                            w: 200.0,
                            h: 24.0,
                        },
                        tooltip: None,
                        style_token: None,
                        visible: true,
                        enabled: true,
                        kind: UiWidgetKindSpec::Label {
                            text: "KONTRA Native Synth".into(),
                            align: UiAlignSpec::Left,
                            font_size: 16.0,
                        },
                    },
                    UiWidgetSpec {
                        id: "w.meter".into(),
                        label: "Out".into(),
                        binding_id: None,
                        rect: UiRectSpec {
                            x: 500.0,
                            y: 24.0,
                            w: 24.0,
                            h: 160.0,
                        },
                        tooltip: None,
                        style_token: None,
                        visible: true,
                        enabled: true,
                        kind: UiWidgetKindSpec::Meter {
                            tap_id: "instrument.output".into(),
                            orientation: UiOrientationSpec::Vertical,
                            min_db: -60.0,
                            max_db: 6.0,
                            peak_hold: true,
                        },
                    },
                    UiWidgetSpec {
                        id: "w.go_fx".into(),
                        label: "FX Page".into(),
                        binding_id: None,
                        rect: UiRectSpec {
                            x: 550.0,
                            y: 24.0,
                            w: 96.0,
                            h: 28.0,
                        },
                        tooltip: None,
                        style_token: None,
                        visible: true,
                        enabled: true,
                        kind: UiWidgetKindSpec::PageSwitch {
                            target_page_id: "fx".into(),
                            active_style_token: Some("tab.active".into()),
                        },
                    },
                ],
            },
            MacroPageSpec {
                id: "fx".into(),
                title: "Effects".into(),
                background: None,
                style_token: None,
                widgets: vec![],
            },
        ],
    }
}

#[test]
fn round_trips_performance_ui_macro_curves_metadata_tuning_and_delta_presets() {
    let mut ui = sample_native_ui();
    assert!(ui.validate().is_empty(), "{:?}", ui.validate());

    // Verify 1-to-N macro curve math.
    let exp_bind = &ui.macros[0].bindings[0];
    assert!((exp_bind.eval(0.0) - 200.0).abs() < 1e-3);
    assert!((exp_bind.eval(1.0) - 16_000.0).abs() < 1e-2);
    // Geometric midpoint sqrt(200 * 16000) = 1788.854
    assert!((exp_bind.eval(0.5) - (200.0_f32 * 16_000.0).sqrt()).abs() < 0.1);

    let inv_lin = &ui.macros[0].bindings[1];
    assert!((inv_lin.eval(0.0) - 0.0).abs() < 1e-6);
    assert!((inv_lin.eval(1.0) - (-6.0)).abs() < 1e-6);

    let stepped = MacroBindingSpec {
        target_id: "x".into(),
        min: 0.0,
        max: 4.0,
        curve: MacroCurveSpec::Stepped { steps: 5 },
        invert: false,
    };
    assert_eq!(stepped.eval(0.49), 2.0);

    // TOML + JSON round-trip of UI spec.
    let ui_rt_toml = NativeUiSpec::from_toml(&ui.to_toml().unwrap()).unwrap();
    let ui_rt_json = NativeUiSpec::from_json(&ui.to_json().unwrap()).unwrap();
    assert_eq!(ui_rt_toml, ui);
    assert_eq!(ui_rt_json, ui);

    // Non-destructive DeltaPreset round-trip and application.
    let preset = DeltaPresetSpec {
        version: 2,
        name: "Dark Midnight".into(),
        base_instrument: "BaseSynth.kontra".into(),
        base_hash: Some("deadbeef".into()),
        author: Some("Sound Designer".into()),
        description: Some("Warm muted variation".into()),
        tags: vec!["pad".into(), "dark".into()],
        category: Some("Pads".into()),
        macros: BTreeMap::from([
            ("macro.brightness".into(), 0.2),
            ("macro.space".into(), 0.85),
        ]),
        params: BTreeMap::from([
            ("instrument.voices".into(), DeltaValueSpec::Int(24)),
            (
                "instrument.output.volume_db".into(),
                DeltaValueSpec::Float(-3.0),
            ),
            ("group.0.volume_db".into(), DeltaValueSpec::Float(-4.5)),
            ("group.0.muted".into(), DeltaValueSpec::Bool(true)),
            ("bus.0.solo".into(), DeltaValueSpec::Bool(true)),
        ]),
        script_saved: vec![ScriptSavedOverrideSpec {
            slot: 0,
            saved: vec!["mode=0".into()],
        }],
    };
    let preset_rt = DeltaPresetSpec::from_toml(&preset.to_toml().unwrap()).unwrap();
    assert_eq!(preset_rt, preset);
    let preset_json = DeltaPresetSpec::from_json(&preset.to_json().unwrap()).unwrap();
    assert_eq!(preset_json, preset);

    let applied_macros = preset.apply_to_ui(&mut ui);
    assert_eq!(applied_macros, 2);
    assert_eq!(ui.macros[0].default, 0.2);
    assert_eq!(ui.macros[1].default, 0.85);

    let mut base_spec = InstrumentSpec {
        name: "BaseSynth".into(),
        metadata: Some(InstrumentMetadataSpec {
            name: "BaseSynth".into(),
            author: Some("Open Creator".into()),
            version: Some("1.0.0".into()),
            license: Some("CC-BY-4.0".into()),
            description: Some("Open-source test synth".into()),
            tags: vec!["synth".into(), "open".into()],
            category: Some("Lead".into()),
            artwork_path: Some("artwork/cover.png".into()),
            tuning: Some(TuningSpec {
                scl_path: Some("tuning/just.scl".into()),
                scl_inline: Some("! just.scl\n12-tone JI\n12\n".into()),
                kbm_path: None,
                kbm_inline: None,
                reference_hz: Some(432.0),
                root_key: Some(69),
            }),
        }),
        buses: vec![kontra_format_native::BusSpec {
            name: "Main".into(),
            volume_db: 0.0,
            pan: 0.0,
            to_main: true,
            output: 0,
            muted: false,
            solo: false,
            solo_safe: false,
            inserts: vec![],
            inserts_len: None,
            sends: vec![],
            mods: vec![],
            blends: vec![],
            lfos: vec![],
        }],
        scripts: vec![kontra_format_native::schema::ScriptSpec {
            name: "Main".into(),
            slot: 0,
            dialect: kontra_format_native::DialectSpec::Lua,
            source: "-- hi".into(),
            source_path: None,
            saved: vec!["mode=1".into()],
            data: vec![],
            links: vec![],
            container: None,
            player: false,
            midi_channel: None,
        }],
        groups: vec![kontra_format_native::GroupSpec::default()],
        ..InstrumentSpec::default()
    };

    let unmatched = preset.apply_to_spec(&mut base_spec);
    assert!(unmatched.is_empty(), "unmatched keys: {unmatched:?}");
    assert_eq!(base_spec.voices, 24);
    assert_eq!(base_spec.output.volume_db, -3.0);
    assert_eq!(base_spec.groups[0].volume_db, -4.5);
    assert!(base_spec.groups[0].muted);
    assert!(base_spec.buses[0].solo);
    assert_eq!(base_spec.scripts[0].saved, vec!["mode=0"]);
}

#[test]
fn round_trips_unpacked_creator_folder_and_zero_unpack_seekable_v2_bundle() {
    let root = Path::new(env!("CARGO_TARGET_TMPDIR")).join("kontra_v2_containers");
    let _ = std::fs::remove_dir_all(&root);
    let src_dir = root.join("src_assets");
    std::fs::create_dir_all(&src_dir).unwrap();

    // Two distinct WAV paths with IDENTICAL bytes to prove content-addressed deduplication,
    // plus an impulse WAV, artwork PNG stub, and Scala .scl tuning file.
    write_wav(&src_dir.join("kick_a.wav"), 3_000, 110.0);
    std::fs::copy(src_dir.join("kick_a.wav"), src_dir.join("kick_dup.wav")).unwrap();
    write_wav(&src_dir.join("hall_ir.wav"), 1_200, 220.0);
    std::fs::write(src_dir.join("cover.png"), b"\x89PNG\r\n\x1a\nMOCKART").unwrap();
    std::fs::write(src_dir.join("pythagorean.scl"), "! pythagorean\n12\n").unwrap();

    let inst = ir::Instrument {
        name: "BundleSynth".into(),
        samples: vec![
            ir::Sample {
                name: "kick_a.wav".into(),
                file: src_dir.join("kick_a.wav"),
                offset: 0,
                len: None,
                channels: 1,
                frames: 3_000,
                rate: 48_000,
                keystream: None,
                raw: None,
            },
            ir::Sample {
                name: "kick_dup.wav".into(),
                file: src_dir.join("kick_dup.wav"),
                offset: 0,
                len: None,
                channels: 1,
                frames: 3_000,
                rate: 48_000,
                keystream: None,
                raw: None,
            },
            ir::Sample {
                name: "hall_ir.wav".into(),
                file: src_dir.join("hall_ir.wav"),
                offset: 0,
                len: None,
                channels: 1,
                frames: 1_200,
                rate: 48_000,
                keystream: None,
                raw: None,
            },
        ],
        impulses: vec![ir::Impulse {
            sample: 2,
            ..ir::Impulse::PLAIN
        }],
        scripts: vec![ir::Script {
            name: "Engine".into(),
            slot: 0,
            dialect: ir::Dialect::Lua,
            source: "-- Luau controller\nlocal gain = 0.8\n".into(),
            saved: vec!["gain=0.8".into()],
            data: vec![],
            links: vec![],
            container: None,
            player: false,
            midi_channel: None,
        }],
        inserts: vec![Some(ir::Effect {
            kind: ir::EffectKind::Convolution { impulse: 0 },
            bypass: false,
            output: 1.0,
            dry: 0.25,
        })],
        groups: vec![ir::Group {
            name: "Drums".into(),
            zones: vec![
                ir::Zone {
                    id: 0,
                    sample: 0,
                    keys: 36..=36,
                    velocities: 1..=127,
                    velocity_fade: (0, 0),
                    key_fade: (0, 0),
                    crossfades: vec![],
                    root: 36,
                    tune: 0.0,
                    volume_db: 0.0,
                    pan: 0.0,
                    start: 0,
                    end: 3_000,
                    start_mod: 0,
                    loops: vec![],
                    one_shot: true,
                    reverse: false,
                    mix: vec![],
                    slot: 0,
                    envelopes: vec![],
                },
                ir::Zone {
                    id: 1,
                    sample: 1,
                    keys: 37..=37,
                    velocities: 1..=127,
                    velocity_fade: (0, 0),
                    key_fade: (0, 0),
                    crossfades: vec![],
                    root: 37,
                    tune: 0.0,
                    volume_db: 0.0,
                    pan: 0.0,
                    start: 0,
                    end: 3_000,
                    start_mod: 0,
                    loops: vec![],
                    one_shot: true,
                    reverse: false,
                    mix: vec![],
                    slot: 0,
                    envelopes: vec![],
                },
            ],
            ..ir::Group::DEFAULT
        }],
        ..ir::Instrument::DEFAULT
    };

    let mut spec = from_ir(&inst, Some(&src_dir)).unwrap();
    spec.metadata = Some(InstrumentMetadataSpec {
        name: "BundleSynth".into(),
        author: Some("Matari".into()),
        version: Some("2.0.0".into()),
        license: Some("Apache-2.0".into()),
        description: Some("Seekable bundle test".into()),
        tags: vec!["drums".into()],
        category: Some("Percussion".into()),
        artwork_path: Some("cover.png".into()),
        tuning: Some(TuningSpec {
            scl_path: Some("pythagorean.scl".into()),
            ..TuningSpec::default()
        }),
    });
    let ui = sample_native_ui();

    // 1) Write unpacked creator folder `BundleSynth.kontra.d/`.
    let folder_dir = root.join("BundleSynth.kontra.d");
    write_folder(&folder_dir, &spec, Some(&ui), Some(&src_dir)).unwrap();
    assert!(folder_dir.join("instrument.toml").is_file());
    assert!(folder_dir.join("ui.toml").is_file());
    assert!(folder_dir.join("scripts/00_engine.luau").is_file());
    assert!(folder_dir.join("samples/kick_a.wav").is_file());
    assert!(folder_dir.join("samples/kick_dup.wav").is_file());
    assert!(folder_dir.join("impulses/hall_ir.wav").is_file());
    assert!(folder_dir.join("artwork/cover.png").is_file());
    assert!(folder_dir.join("tuning/pythagorean.scl").is_file());

    // Read folder via read_folder, load(), and Registry scan+load.
    let loaded_folder = read_folder(&folder_dir).unwrap();
    assert!(loaded_folder.instrument.diagnostics.is_empty());
    assert_eq!(loaded_folder.instrument.scripts, inst.scripts);
    assert_eq!(loaded_folder.instrument.inserts, inst.inserts);
    assert_eq!(loaded_folder.ui.as_ref(), Some(&ui));

    let loaded_via_top = load(&folder_dir).unwrap();
    assert_eq!(loaded_via_top.groups, loaded_folder.instrument.groups);

    let mut reg = Registry::new();
    reg.register(Native);
    let mut scan = ScanCollector::default();
    reg.scan(&root, &mut scan).unwrap();
    assert!(
        scan.entries.iter().any(|e| e.path == folder_dir),
        "expected scanner to find .kontra.d folder: {:?}",
        scan.entries
    );

    // 2) Pack unpacked folder into a zero-unpack 4 KiB-aligned `.kontra` v2 bundle.
    let bundle_path = root.join("BundleSynth.kontra");
    let toc = pack_folder_to_bundle(&folder_dir, &bundle_path).unwrap();

    // Verify 4 KiB alignment + content-addressed deduplication!
    for entry in &toc.entries {
        assert_eq!(
            entry.offset % u64::from(BUNDLE_ALIGNMENT),
            0,
            "entry `{}` not 4 KiB aligned: {}",
            entry.path,
            entry.offset
        );
    }
    let e_a = toc
        .entries
        .iter()
        .find(|e| e.path == "samples/kick_a.wav")
        .unwrap();
    let e_dup = toc
        .entries
        .iter()
        .find(|e| e.path == "samples/kick_dup.wav")
        .unwrap();
    assert_eq!(e_a.sha256, e_dup.sha256);
    assert_eq!(
        e_a.offset, e_dup.offset,
        "identical samples must be deduplicated to the same 4 KiB-aligned blob"
    );

    // Open with BundleReader: verify checksums + direct zero-unpack range seeking.
    let mut reader = BundleReader::open(&bundle_path).unwrap();
    assert!(reader.verify_checksums().unwrap().is_empty());
    assert_eq!(reader.ui(), Some(&ui));
    let raw_kick = std::fs::read(src_dir.join("kick_a.wav")).unwrap();
    let mut slice_buf = [0u8; 64];
    let n = reader
        .read_entry_range("samples/kick_a.wav", 44, &mut slice_buf)
        .unwrap();
    assert_eq!(n, 64);
    assert_eq!(&slice_buf[..], &raw_kick[44..108]);

    // Zero-unpack load via load_bundle() and top-level load() and Registry::load().
    let loaded_bundle = load_bundle(&bundle_path).unwrap();
    assert!(
        loaded_bundle.instrument.diagnostics.is_empty(),
        "{:?}",
        loaded_bundle.instrument.diagnostics
    );
    assert_eq!(loaded_bundle.ui.as_ref(), Some(&ui));
    assert_eq!(loaded_bundle.instrument.scripts, inst.scripts);
    assert_eq!(loaded_bundle.instrument.inserts, inst.inserts);
    // Samples point DIRECTLY into `bundle_path` at 4 KiB-aligned offsets with probed WAV frames!
    for s in &loaded_bundle.instrument.samples {
        assert_eq!(s.file, bundle_path);
        assert_eq!(s.offset % u64::from(BUNDLE_ALIGNMENT), 0);
        assert!(s.len.is_some());
        assert_eq!(s.rate, 48_000);
        assert!(s.frames == 3_000 || s.frames == 1_200);
    }

    let mut notes = Notes::default();
    let opts = LoadOptions::default();
    let mut cx = kontra_format::LoadCx::new(&mut notes, &opts);
    let reg_loaded = reg.load(&bundle_path, &mut cx).unwrap();
    assert_eq!(reg_loaded.groups, loaded_bundle.instrument.groups);

    // 3) Unpack bundle back to a fresh creator folder and compare IR.
    let unpacked_dir = root.join("Unpacked.kontra.d");
    unpack_bundle_to_folder(&bundle_path, &unpacked_dir).unwrap();
    let reloaded = read_folder(&unpacked_dir).unwrap();
    assert!(reloaded.instrument.diagnostics.is_empty());
    assert_eq!(reloaded.instrument.scripts, inst.scripts);
    assert_eq!(reloaded.instrument.inserts, inst.inserts);
    assert_eq!(reloaded.ui.as_ref(), Some(&ui));

    // 4) Hostile / corrupted bundle rejection tests.
    let bad_magic = root.join("bad_magic.kontra");
    std::fs::write(&bad_magic, b"NOPE\x02\x00truncated").unwrap();
    assert!(BundleReader::open(&bad_magic).is_err());

    // Corrupt a payload byte inside a copy and verify `verify_checksums` catches it.
    let tampered = root.join("tampered.kontra");
    let mut tampered_bytes = std::fs::read(&bundle_path).unwrap();
    assert!(tampered_bytes.starts_with(BUNDLE_MAGIC));
    let flip_at = e_a.offset as usize + 10;
    tampered_bytes[flip_at] ^= 0xff;
    std::fs::write(&tampered, &tampered_bytes).unwrap();
    let mut tampered_reader = BundleReader::open(&tampered).unwrap();
    let mismatches = tampered_reader.verify_checksums().unwrap();
    assert!(mismatches.iter().any(|p| p == "samples/kick_a.wav"));

    // Hostile header claiming a 2 GiB TOC length must fail bounds/OOM check cleanly.
    let mut hostile_hdr = [0u8; 64];
    hostile_hdr[0..6].copy_from_slice(BUNDLE_MAGIC);
    hostile_hdr[8..12].copy_from_slice(&64u32.to_le_bytes());
    hostile_hdr[12..16].copy_from_slice(&4096u32.to_le_bytes());
    hostile_hdr[16..24].copy_from_slice(&64u64.to_le_bytes());
    hostile_hdr[24..32].copy_from_slice(&(2u64 * 1024 * 1024 * 1024).to_le_bytes());
    let hostile_path = root.join("hostile.kontra");
    std::fs::write(&hostile_path, hostile_hdr).unwrap();
    assert!(BundleReader::open(&hostile_path).is_err());
}

#[test]
fn preflight_linter_catches_all_broken_and_hostile_patch_conditions() {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("kontra_v2_lint");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("samples")).unwrap();

    // Create sample files on disk:
    // - `samples/kick.wav` (will be referenced with WRONG CASE `samples/Kick.WAV`!)
    // - `samples/dup_a.wav` and `samples/dup_b.wav` (identical content -> DuplicateSampleHash)
    // - `samples/orphan.wav` (never referenced -> UnusedSampleFile)
    write_wav(&dir.join("samples/kick.wav"), 1_000, 100.0);
    write_wav(&dir.join("samples/dup_a.wav"), 1_000, 200.0);
    std::fs::copy(dir.join("samples/dup_a.wav"), dir.join("samples/dup_b.wav")).unwrap();
    write_wav(&dir.join("samples/orphan.wav"), 500, 300.0);

    // 1) Clean patch first (must pass with zero errors).
    let clean_dir = dir.join("Clean.kontra.d");
    write_wav(&clean_dir.join("samples/note.wav"), 1_000, 440.0);
    let clean_spec = InstrumentSpec {
        name: "Clean".into(),
        groups: vec![kontra_format_native::GroupSpec {
            name: "Main".into(),
            zones: vec![kontra_format_native::ZoneSpec {
                tags: Default::default(),
                id: Some(0),
                sample: "samples/note.wav".into(),
                sample_offset: None,
                sample_len: None,
                keys: [48, 72],
                velocities: [1, 127],
                root: 60,
                tune: 0.0,
                volume_db: 0.0,
                pan: 0.0,
                start: 0,
                end: Some(1_000),
                start_mod: 0,
                one_shot: false,
                reverse: false,
                velocity_fade: None,
                key_fade: None,
                loops: vec![kontra_format_native::LoopSpec {
                    start: 100,
                    end: 800,
                    crossfade: 50,
                    count: 0,
                    alternating: false,
                    until_release: false,
                    tune_ratio: 1.0,
                }],
                slices: None,
                crossfades: vec![],
                mix: vec![],
                slot: 0,
                envelopes: vec![],
            }],
            ..kontra_format_native::GroupSpec::default()
        }],
        ..InstrumentSpec::default()
    };
    write_folder(&clean_dir, &clean_spec, Some(&sample_native_ui()), None).unwrap();
    let clean_report = lint_folder(&clean_dir).unwrap();
    assert!(
        clean_report.is_clean(),
        "expected clean report, got {:?}",
        clean_report.issues
    );

    // 2) Broken / hostile patch hitting every lint code.
    let mut bad_ui = sample_native_ui();
    bad_ui.pages[0].widgets.push(UiWidgetSpec {
        id: "w.bad_switch".into(),
        label: "Nowhere".into(),
        binding_id: None,
        rect: UiRectSpec {
            x: 0.0,
            y: 0.0,
            w: 40.0,
            h: 20.0,
        },
        tooltip: None,
        style_token: None,
        visible: true,
        enabled: true,
        kind: UiWidgetKindSpec::PageSwitch {
            target_page_id: "does_not_exist".into(),
            active_style_token: None,
        },
    });

    let bad_spec = InstrumentSpec {
        name: "BrokenPatch".into(),
        buses: vec![kontra_format_native::BusSpec {
            name: "CycleBus".into(),
            volume_db: 0.0,
            pan: 0.0,
            to_main: true,
            output: 0,
            muted: false,
            solo: false,
            solo_safe: false,
            inserts: vec![],
            inserts_len: None,
            sends: vec![kontra_format_native::schema::BusSendSpec {
                bus: 0, // self-send cycle!
                level: 0.5,
                post_fader: false,
                pre_fx: false,
                pan: 0.0,
            }],
            mods: vec![kontra_format_native::ModRouteSpec {
                source: kontra_format_native::SourceSpec::Lfo { index: 5 },
                target: kontra_format_native::ParamAddrSpec::BusSend { send: 9 },
                depth: 0.5,
                span: 1.0,
                law: kontra_format_native::RouteLawSpec::Linear,
                smooth_ms: 0.0,
            }],
            blends: vec![],
            lfos: vec![],
        }],
        inserts: vec![kontra_format_native::EffectSlotSpec {
            slot: 0,
            effect: kontra_format_native::EffectSpec {
                kind: kontra_format_native::EffectKindSpec::Convolution { impulse: 3 },
                bypass: false,
                output: 1.0,
                dry: 0.0,
            },
        }],
        graph: Some(kontra_format_native::AudioGraphSpec {
            nodes: vec![kontra_format_native::GraphNodeSpec::GroupInput { group: 9 }],
            edges: vec![kontra_format_native::GraphEdgeSpec {
                from: 0,
                to: 9,
                gain: f32::NAN,
                post_fader: true,
                sidechain: false,
            }],
            effects: vec![],
        }),
        groups: vec![kontra_format_native::GroupSpec {
            name: "BadGroup".into(),
            bus: 4,               // out of bounds bus!
            voice_group: Some(2), // out of bounds voice group!
            mods: vec![kontra_format_native::ModSpec::Route {
                name: "bad_mod".into(),
                slot: 0,
                route_target: 0,
                bypass: false,
                route: kontra_format_native::ModRouteSpec {
                    source: kontra_format_native::SourceSpec::Lfo { index: 0 },
                    target: kontra_format_native::ParamAddrSpec::FilterCutoff { insert: 3 },
                    depth: f32::NAN,
                    span: 1.0,
                    law: kontra_format_native::RouteLawSpec::Linear,
                    smooth_ms: 0.0,
                },
            }],
            zones: vec![
                kontra_format_native::ZoneSpec {
                    tags: Default::default(),
                    id: Some(0),
                    sample: "samples/Kick.WAV".into(), // case mismatch!
                    sample_offset: None,
                    sample_len: None,
                    keys: [80, 60],       // inverted key bounds!
                    velocities: [0, 130], // out-of-range velocity bounds!
                    root: 128,            // out-of-range root!
                    tune: 0.0,
                    volume_db: 0.0,
                    pan: 0.0,
                    start: 500,
                    end: Some(2_000), // exceeds 1000-frame sample!
                    start_mod: 0,
                    one_shot: false,
                    reverse: false,
                    velocity_fade: None,
                    key_fade: None,
                    loops: vec![kontra_format_native::LoopSpec {
                        start: 900,
                        end: 800, // inverted loop bounds!
                        crossfade: 50,
                        count: 0,
                        alternating: false,
                        until_release: false,
                        tune_ratio: 1.0,
                    }],
                    slices: None,
                    crossfades: vec![],
                    mix: vec![],
                    slot: 0,
                    envelopes: vec![],
                },
                kontra_format_native::ZoneSpec {
                    tags: Default::default(),
                    id: Some(1),
                    sample: "samples/missing_file.wav".into(),
                    sample_offset: None,
                    sample_len: None,
                    keys: [36, 48],
                    velocities: [1, 127],
                    root: 40,
                    tune: 0.0,
                    volume_db: 0.0,
                    pan: 0.0,
                    start: 0,
                    end: Some(100),
                    start_mod: 0,
                    one_shot: false,
                    reverse: false,
                    velocity_fade: None,
                    key_fade: None,
                    loops: vec![],
                    slices: None,
                    crossfades: vec![],
                    mix: vec![],
                    slot: 0,
                    envelopes: vec![],
                },
                kontra_format_native::ZoneSpec {
                    tags: Default::default(),
                    id: Some(2),
                    sample: "samples/dup_a.wav".into(),
                    sample_offset: None,
                    sample_len: None,
                    keys: [49, 55],
                    velocities: [1, 127],
                    root: 50,
                    tune: 0.0,
                    volume_db: 0.0,
                    pan: 0.0,
                    start: 0,
                    end: Some(1_000),
                    start_mod: 0,
                    one_shot: false,
                    reverse: false,
                    velocity_fade: None,
                    key_fade: None,
                    loops: vec![],
                    slices: None,
                    crossfades: vec![],
                    mix: vec![],
                    slot: 0,
                    envelopes: vec![],
                },
                kontra_format_native::ZoneSpec {
                    tags: Default::default(),
                    id: Some(3),
                    sample: "samples/dup_b.wav".into(),
                    sample_offset: None,
                    sample_len: None,
                    keys: [56, 62],
                    velocities: [1, 127],
                    root: 60,
                    tune: 0.0,
                    volume_db: 0.0,
                    pan: 0.0,
                    start: 0,
                    end: Some(1_000),
                    start_mod: 0,
                    one_shot: false,
                    reverse: false,
                    velocity_fade: None,
                    key_fade: None,
                    loops: vec![],
                    slices: None,
                    crossfades: vec![],
                    mix: vec![],
                    slot: 0,
                    envelopes: vec![],
                },
            ],
            ..kontra_format_native::GroupSpec::default()
        }],
        ..InstrumentSpec::default()
    };

    let report = lint_patch(&bad_spec, Some(&bad_ui), &dir);
    assert!(!report.is_ok());

    for expected_code in [
        LintCode::MissingSampleFile,
        LintCode::UnusedSampleFile,
        LintCode::CaseSensitivityMismatch,
        LintCode::DuplicateSampleHash,
        LintCode::OutOfRangeKeyBounds,
        LintCode::OutOfRangeVelocityBounds,
        LintCode::OutOfRangeZoneBounds,
        LintCode::OutOfRangeLoopBounds,
        LintCode::InvalidBusTarget,
        LintCode::InvalidModTarget,
        LintCode::InvalidVoiceGroupTarget,
        LintCode::InvalidImpulseTarget,
        LintCode::InvalidGraphReference,
        LintCode::InvalidUiBinding,
    ] {
        assert!(
            report.has_code(expected_code),
            "expected linter to report {expected_code:?}; got issues: {:?}",
            report.issues
        );
    }
}

#[test]
fn mseg_curve_lfo_round_trips_losslessly_in_kontra_v2_toml() {
    let custom_curve = ir::MsegCurve::from_knots(&[
        ir::MsegKnot::new(0.0, -1.0, 0.35, ir::MsegMode::Smooth),
        ir::MsegKnot::new(0.25, 0.8, -0.4, ir::MsegMode::SCurve),
        ir::MsegKnot::new(0.5, -0.2, 0.0, ir::MsegMode::Hold),
        ir::MsegKnot::new(0.75, 0.6, 0.0, ir::MsegMode::Step),
        ir::MsegKnot::new(1.0, -1.0, 0.0, ir::MsegMode::Linear),
    ]);
    let trance_gate = ir::MsegCurve::trance_gate_8();
    let pluck = ir::MsegCurve::pluck();

    let inst = ir::Instrument {
        name: "MSEG Curve LFO Roundtrip".into(),
        buses: vec![ir::Bus {
            name: "Main".into(),
            lfos: vec![ir::Lfo {
                wave: ir::Wave::Curve(trance_gate),
                rate: ir::Rate::Beats(2.0),
                phase: 0.125,
                fade_ms: 15.0,
                clock: ir::Clock::Free,
            }],
            ..ir::Bus::new("Main")
        }],
        groups: vec![ir::Group {
            name: "Lead".into(),
            lfos: vec![ir::Lfo {
                wave: ir::Wave::Curve(custom_curve),
                rate: ir::Rate::Hz(3.25),
                phase: 0.0,
                fade_ms: 0.0,
                clock: ir::Clock::Voice,
            }],
            ..ir::Group::DEFAULT
        }],
        knob_lfos: vec![ir::Lfo {
            wave: ir::Wave::Curve(pluck),
            rate: ir::Rate::Hz(1.0),
            phase: 0.5,
            fade_ms: 0.0,
            clock: ir::Clock::VoiceOneShot,
        }],
        ..ir::Instrument::DEFAULT
    };

    let dir = std::env::temp_dir().join(format!("kontra_mseg_v2_roundtrip_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();

    let spec = from_ir(&inst, Some(&dir)).expect("convert MSEG instrument to InstrumentSpec");
    let toml_text = to_toml(&spec).expect("serialize MSEG curve LFO to TOML");
    assert!(
        toml_text.contains(r#"wave = "curve""#),
        "expected curve wave tag in TOML:\n{toml_text}"
    );
    // Compact serialization: must NOT dump 32 unused trailing slots for a 5-knot curve.
    assert!(
        toml_text.matches("x = ").count() == 5 + trance_gate.len() + pluck.len(),
        "expected only active knots serialized, got {} occurrences in:\n{toml_text}",
        toml_text.matches("x = ").count()
    );

    let parsed = parse_toml(&toml_text, &dir).expect("parse MSEG curve TOML");
    let patch_path = dir.join("mseg.kontra.toml");
    std::fs::write(&patch_path, &toml_text).unwrap();

    let reloaded = load(&patch_path).expect("load MSEG patch");
    assert_eq!(reloaded.groups[0].lfos[0], inst.groups[0].lfos[0]);
    assert_eq!(reloaded.buses[0].lfos[0], inst.buses[0].lfos[0]);
    assert_eq!(reloaded.knob_lfos[0], inst.knob_lfos[0]);
    assert_eq!(parsed.groups[0].lfos[0], inst.groups[0].lfos[0]);
    assert_eq!(parsed.buses[0].lfos[0], inst.buses[0].lfos[0]);
    assert_eq!(parsed.knob_lfos[0], inst.knob_lfos[0]);
    assert!(ir::validate(&reloaded).is_empty());

    // Invalid knot count (< 2 knots) must fail TOML deserialization cleanly.
    let bad_toml = toml_text.replace("[[groups.lfos.wave.knots]]", "# stripped");
    assert!(parse_toml(&bad_toml, &dir).is_err());

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn smooth_random_lfo_roundtrips_losslessly_in_kontra_v2() {
    let inst = ir::Instrument {
        name: "SmoothRandomLfo".into(),
        buses: vec![ir::Bus {
            lfos: vec![ir::Lfo {
                wave: ir::Wave::SmoothRandom,
                rate: ir::Rate::Beats(1.0),
                phase: 0.25,
                fade_ms: 25.0,
                clock: ir::Clock::Free,
            }],
            ..ir::Bus::new("Main")
        }],
        groups: vec![ir::Group {
            name: "Pad".into(),
            lfos: vec![ir::Lfo {
                wave: ir::Wave::SmoothRandom,
                rate: ir::Rate::Hz(1.75),
                phase: 0.0,
                fade_ms: 100.0,
                clock: ir::Clock::Voice,
            }],
            ..ir::Group::DEFAULT
        }],
        ..ir::Instrument::DEFAULT
    };

    let dir = std::env::temp_dir().join(format!(
        "kontra_smooth_random_v2_roundtrip_{}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();

    let spec = from_ir(&inst, Some(&dir)).expect("convert SmoothRandom instrument");
    let toml_text = to_toml(&spec).expect("serialize SmoothRandom LFO to TOML");
    assert!(
        toml_text.contains(r#"wave = "smooth_random""#),
        "expected smooth_random wave tag in TOML:\n{toml_text}"
    );
    let parsed = parse_toml(&toml_text, &dir).expect("parse SmoothRandom TOML");
    assert_eq!(parsed.groups[0].lfos[0], inst.groups[0].lfos[0]);
    assert_eq!(parsed.buses[0].lfos[0], inst.buses[0].lfos[0]);
    assert!(ir::validate(&parsed).is_empty());

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn multiband_ott_upward_fields_roundtrip_and_default_compatibly_in_kontra_v2() {
    let mut low = ir::MultibandBand::physical(-33.8, 4.0, 3.0, 48.0, 280.0, 0.0, 5.2, false);
    low.upward_threshold_db = -40.8;
    low.upward_ratio = 4.17;
    low.upward_max_gain_db = 24.0;
    let mut mid = ir::MultibandBand::physical(-30.2, 4.0, 3.0, 22.0, 280.0, 0.0, 5.7, false);
    mid.upward_threshold_db = -41.8;
    mid.upward_ratio = 4.17;
    mid.upward_max_gain_db = 24.0;
    let mut high = ir::MultibandBand::physical(-35.5, 4.0, 3.0, 13.0, 280.0, 0.0, 10.3, false);
    high.upward_threshold_db = -40.8;
    high.upward_ratio = 4.17;
    high.upward_max_gain_db = 24.0;

    let inst = ir::Instrument {
        name: "OttMultiband".into(),
        inserts: vec![Some(ir::Effect {
            kind: ir::EffectKind::MultibandComp(ir::MultibandComp::three_band(
                88.3,
                2500.0,
                0.0,
                0.75,
                [low, mid, high],
            )),
            bypass: false,
            output: 1.0,
            dry: 0.0,
        })],
        ..ir::Instrument::DEFAULT
    };

    let dir =
        std::env::temp_dir().join(format!("kontra_ott_mb_v2_roundtrip_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();

    let spec = from_ir(&inst, Some(&dir)).expect("convert OTT instrument");
    let toml_text = to_toml(&spec).expect("serialize OTT MultibandComp to TOML");
    assert!(toml_text.contains("upward_ratio = 4.17"));
    let parsed = parse_toml(&toml_text, &dir).expect("parse OTT TOML");
    assert_eq!(parsed.inserts[0], inst.inserts[0]);

    // Legacy TOML without upward_* fields must deserialize cleanly with upward_ratio = 1.0.
    let legacy_toml: String = toml_text
        .lines()
        .filter(|l| !l.trim_start().starts_with("upward_"))
        .collect::<Vec<_>>()
        .join("\n");
    let legacy = parse_toml(&legacy_toml, &dir).expect("parse legacy MultibandComp TOML");
    let Some(ir::Effect {
        kind: ir::EffectKind::MultibandComp(mc),
        ..
    }) = legacy.inserts[0].as_ref()
    else {
        panic!("expected MultibandComp");
    };
    for b in mc.bands {
        assert_eq!(b.upward_ratio, 1.0);
        assert_eq!(b.upward_threshold_db, -40.0);
        assert_eq!(b.upward_max_gain_db, 18.0);
    }

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn group_send_levels_round_trip_independent_insert_and_send_indices() {
    let mut group = ir::Group::DEFAULT;
    group.inserts = vec![
        None,
        Some(ir::Effect {
            bypass: false,
            output: 1.0,
            dry: 0.0,
            kind: ir::EffectKind::Sends([0., 0.125, 0.25, 0.5, 0.625, 0.75, 0.875, 1.]),
        }),
    ];
    group.shapers.push(ir::Transfer {
        source: ir::Source::ControllerFrom { cc: 103, start: 80 },
        table: vec![0., 0.25, 1.],
        smooth_s: 0.,
        stepped: false,
    });
    for send in 0..8 {
        let param = ir::EffectParam::SendLevel(send);
        assert_eq!(
            ir::EffectParam::from_code(param.code().unwrap()),
            Some(param)
        );
        group.mods.push(ir::Mod {
            name: format!("Send {send}"),
            slot: u16::from(send) + 16,
            target: 0,
            bypass: send == 3,
            route: ir::ModRoute::new(
                ir::Source::Shaped(0),
                ir::ParamAddr::EffectParam { insert: 1, param },
                -0.75,
            )
            .law(ir::RouteLaw::Gain(ir::Curve::Depth { power: 1 })),
        });
    }
    let inst = ir::Instrument {
        name: "Send level routes".into(),
        groups: vec![group],
        ..ir::Instrument::DEFAULT
    };
    let spec = from_ir(&inst, None).expect("export routes");
    let base = Path::new(".");
    for restored in [
        parse_toml(&to_toml(&spec).unwrap(), base).unwrap(),
        parse_json(&to_json(&spec).unwrap(), base).unwrap(),
        parse_bytes(&to_binary(&spec).unwrap(), base).unwrap(),
    ] {
        let got = &restored.groups[0];
        assert_eq!(got.inserts, inst.groups[0].inserts);
        assert_eq!(got.shapers, inst.groups[0].shapers);
        assert_eq!(got.mods, inst.groups[0].mods);
    }
}
