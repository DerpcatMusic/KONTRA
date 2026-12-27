//! The effect kinds any mixer slot can become, the same list for every
//! patch whatever its format: one default unit per IR [`ir::EffectKind`] the
//! engine builds, named by [`kontra_engine::edit::effect_kind_name`].
//!
//! The defaults are the reference units the effect-type table holds
//! (`kontra_format_kontakt::slot_types`, each module's initial knobs), and
//! for kinds no table holds, plain starting points of their own ([`own`]).
//! They are read here as IR units only: no slot asks which format a patch
//! came from, and a UVI or SFZ patch gets the same list.

use std::sync::OnceLock;

use kontra_engine::ir;

/// One kind a slot can become: its neutral name and its default unit.
#[derive(Clone, Debug)]
pub struct Kind {
    pub name: &'static str,
    pub effect: ir::Effect,
}

/// Every kind, by name, once each.
#[must_use]
pub fn all() -> &'static [Kind] {
    static ALL: OnceLock<Vec<Kind>> = OnceLock::new();
    ALL.get_or_init(|| {
        let mut out: Vec<Kind> = Vec::new();
        #[cfg(feature = "compat")]
        let effects = own().into_iter().chain(
            kontra_format_kontakt::slot_types()
                .into_iter()
                .filter_map(|t| t.effect),
        );
        #[cfg(not(feature = "compat"))]
        let effects = own().into_iter().chain(core_defaults());
        for effect in effects {
            // A send tap, a response-less convolution and an unknown unit
            // do nothing on their own in a slot.
            if matches!(
                effect.kind,
                ir::EffectKind::Sends(_)
                    | ir::EffectKind::Convolution { .. }
                    | ir::EffectKind::Other
                    | ir::EffectKind::OtherWet
            ) {
                continue;
            }
            let name = kontra_engine::edit::effect_kind_name(&effect.kind);
            if out.iter().any(|k| k.name == name) {
                continue;
            }
            out.push(Kind {
                name,
                effect: ir::Effect {
                    bypass: false,
                    ..effect
                },
            });
        }
        out.sort_by_key(|k| k.name);
        out
    })
}

/// Units for the kinds no effect-type table holds: plain, audible starting
/// points, in place (`dry` 0). A comb is not one: it runs only per voice
/// and passes unchanged on a bus.
fn own() -> Vec<ir::Effect> {
    use ir::EffectKind as K;
    let unit = |kind| ir::Effect {
        kind,
        bypass: false,
        output: 1.0,
        dry: 0.0,
    };
    vec![
        unit(K::Gain(0.5)),
        unit(K::Invert {
            phase: true,
            swap: false,
        }),
        // Left and right swapped.
        unit(K::Matrix([[0.0, 1.0], [1.0, 0.0]])),
        unit(K::EqPass {
            bands: [ir::Bell::FLAT; 4],
            hp_hz: Some(80.0),
            lp_hz: Some(8_000.0),
        }),
        unit(K::Limiter(ir::Limiter {
            input_db: 12.0,
            ceiling_db: -6.0,
            release_ms: 50.0,
            attack_ms: 1.0,
            ..ir::Limiter::PEAK
        })),
        unit(K::Formant(ir::Formant {
            talk: 0.5,
            sharp: 0.5,
            size: 0.5,
            set: ir::VowelSet::First,
        })),
        unit(K::Clipper(ir::Clipper {
            drive: 4.0,
            limit: 1.0,
            tone_hz: 8_000.0,
            coupling_hz: 20.0,
            saturation: 0.5,
            slope: 1.0,
            asymmetry: 0.0,
            dc_hz: 5.0,
            mono: false,
        })),
        unit(K::Filter(ir::Filter {
            pass: ir::Pass::Low,
            hz: 1_200.0,
            stages: 1,
            ladder: Some(ir::Ladder::Ar {
                mode: ir::ArMode::Low,
                pole_morph: 0.0,
                curve: [2.065_561, 1.749_079],
            }),
            damping: [2.0, std::f32::consts::SQRT_2, std::f32::consts::SQRT_2],
            gain: 1.0,
            band_2v1: false,
            octaves: 12.0,
            q_octaves: 4.0,
        })),
        unit(K::MultibandComp(ir::MultibandComp {
            low_hz: 200.0,
            high_hz: 2_500.0,
            output_db: 0.0,
            mix: 1.0,
            bands: [ir::MultibandBand::physical(-18.0, 4.0, 6.0, 10.0, 100.0, 0.0, 0.0, false); 3],
            sidechain_hz: None,
            sidechain_bus: None,
        })),
    ]
}

/// Neutral open-IR default units for every core DSP effect kind when
/// `kontra-format-kontakt` is compiled out (`--no-default-features`).
#[cfg(not(feature = "compat"))]
#[allow(clippy::too_many_lines)]
fn core_defaults() -> Vec<ir::Effect> {
    use std::borrow::Cow;

    use ir::EffectKind as K;
    let unit = |kind| ir::Effect {
        kind,
        bypass: false,
        output: 1.0,
        dry: 0.0,
    };
    let wet = |kind, dry| ir::Effect {
        kind,
        bypass: false,
        output: 1.0,
        dry,
    };
    let default_comp = ir::Compressor {
        threshold_db: -18.0,
        ratio: 4.0,
        knee_db: 6.0,
        attack_ms: 10.0,
        release_ms: 100.0,
        makeup_db: 0.0,
        makeup_slope: 0.0,
        mix: 1.0,
        link: true,
        link_mode: ir::CompLinkMode::StereoMax,
        detector: ir::Detector::Input,
        sidechain_hz: None,
        sidechain_bus: None,
    };
    let default_shaper = ir::Shaper {
        pre_lowpass_hz: None,
        curve: ir::DriveCurve::Tanh(2.0),
        lowpass_hz: Some(12_000.0),
        highpass_hz: None,
        sections: ir::Sections::NONE,
    };
    let mb_band = ir::MultibandBand {
        threshold_db: -18.0,
        ratio: 3.0,
        knee_db: 4.0,
        attack_ms: 10.0,
        release_ms: 80.0,
        makeup_db: 0.0,
        gain_db: 0.0,
        upward_threshold_db: -40.0,
        upward_ratio: 1.0,
        upward_max_gain_db: 18.0,
        bypass: false,
        solo: false,
    };
    vec![
        unit(K::Stereo {
            width: 0.5,
            pan: 0.0,
        }),
        unit(K::Eq([ir::Bell::FLAT; 4])),
        unit(K::Shaper(default_shaper.clone())),
        unit(K::Crush(ir::Crush {
            rate: 4_000.0,
            bits: 6.0,
            noise: 0.05,
            noise_tone: 0.5,
            converter: None,
        })),
        unit(K::Overdrive(ir::Overdrive {
            split_hz: [120.0, 1_000.0, 5_000.0],
            smooth_hz: [400.0, 2_000.0, 8_000.0],
            drive: 3.0,
            mix: 1.0,
            level: 1.0,
            curve: Cow::Borrowed(&[]),
        })),
        unit(K::RingMod(ir::RingMod {
            hz: 220.0,
            spread: 0.0,
            bias: 0.0,
            quadrature: 0.0,
            drive: 1.0,
            highpass_hz: 20.0,
            feedback: 0.0,
            wet: 0.5,
            dry: 0.5,
            gate: false,
            source: ir::RingSource::Oscillator,
        })),
        wet(
            K::Reverb(ir::Reverb {
                seconds: 2.0,
                size: 0.7,
                network: None,
                damping: 0.5,
                diffusion: 0.7,
                predelay_ms: 15.0,
                high_cut_hz: 12_000.0,
                low_shelf_db: 0.0,
                stereo: 1.0,
                modulation_ms: 0.5,
                modulation_hz: 0.4,
            }),
            0.7,
        ),
        unit(K::Compressor(default_comp)),
        unit(K::Strip(ir::Strip {
            compressor: default_comp,
            shaper: default_shaper,
        })),
        wet(
            K::Delay(ir::Delay {
                time: ir::DelayTime::Ms(250.0),
                depth_ms: 0.0,
                second_head: false,
                input: ir::IDENTITY,
                feedback: [[0.35, 0.0], [0.0, 0.35]],
                output: ir::IDENTITY,
                damping_hz: 8_000.0,
                low_cut_hz: 80.0,
                steep_low_cut: false,
                body: Cow::Borrowed(&[]),
                triangle_s: None,
                shape: Cow::Borrowed(&[]),
                noise: [0.0, 0.0],
                high_shelf: None,
                spread_ms: 0.0,
                rate: ir::Rate::Hz(0.5),
                phase: 0.0,
                direct: 0.0,
            }),
            0.7,
        ),
        unit(K::Scanner(ir::Scanner {
            sections: 6,
            henry: 0.01,
            farad: 1e-6,
            last_farad: 1e-6,
            load_ohm: 1_000.0,
            hz: 6.5,
            lead: 0.5,
            split_hz: 500.0,
            high: 1.0,
            blend: 0.5,
            mix: 0.5,
            shunt_ohm: [10_000.0; 6],
            taps: [0, 1, 2, 3, 4, 5, 4, 3, 2],
        })),
        wet(
            K::Shifter(ir::Shifter {
                time: ir::DelayTime::Ms(180.0),
                right: 1.0,
                feedback: 0.3,
                cross: 0.0,
                speed: [1.0, 1.0],
            }),
            0.7,
        ),
        unit(K::Phaser(ir::Phaser {
            stages: 6,
            triangle: false,
            hz: 800.0,
            spread_hz: 400.0,
            exponent: 1.0,
            feedback: 0.4,
            phase: 0.5,
            rate: ir::Rate::Hz(0.6),
        })),
        unit(K::CombBank(ir::CombBank {
            root_hz: 400.0,
            lowest_hz: 80.0,
            feedback: 0.35,
            voices: 2.0,
            damping: 0.2,
            depth: 0.5,
            offset: 0.0,
            scan_depth: 0.0,
            width: 0.5,
            mix: 0.5,
            ratio: [1.0; 4],
            detune: [0.0; 4],
            rate: ir::Rate::Hz(0.4),
            polarity: ir::Polarity::Normal,
            mode: ir::CombMode::Standard,
            scan_shape: ir::ScanShape::Triangle,
        })),
        unit(K::Transient(ir::Transient {
            attack: 0.0,
            sustain: 0.0,
            gain_db: 0.0,
            clip: false,
            sidechain_bus: None,
        })),
        unit(K::Rotary(ir::Rotary {
            fast: false,
            horn_slow_hz: 0.8,
            horn_fast_hz: 6.5,
            drum_slow_hz: 0.6,
            drum_fast_hz: 5.5,
            accel_hi: 0.5,
            accel_lo: 0.5,
            crossover_hz: 800.0,
            balance: 0.5,
            distance: 0.5,
            mix: 1.0,
        })),
        unit(K::Gater(ir::Gater {
            rate: ir::Rate::Beats(0.25),
            shape: 0.5,
            noise: 0.0,
            mix: 1.0,
            stutter: false,
            mute_input: false,
            active: true,
        })),
        unit(K::BeatMasher(ir::BeatMasher {
            length_beats: 1.0,
            rotate: 0.0,
            gate: 1.0,
            mix: 1.0,
            reverse: false,
            wrap: true,
            mash: false,
        })),
        unit(K::BeatSlicer(ir::BeatSlicer {
            bars: 1,
            pattern: 0,
            style: 0,
            buzz: 0.0,
            mix: 1.0,
            gate: false,
            slice: false,
        })),
        unit(K::ReverseGrain(ir::ReverseGrain {
            speed: 1.0,
            grain_ms: 80.0,
            pitch_ratio: 1.0,
            mix: 0.5,
            forward: false,
            invert_grains: false,
            reverse: true,
        })),
        unit(K::TransposeStretch(ir::TransposeStretch {
            semitones: 0.0,
            amount: 1.0,
            grain_ms: 60.0,
            mix: 1.0,
            stretch: false,
            grain_mode: false,
            bars: 1,
        })),
        wet(
            K::DualDelay(ir::DualDelay {
                predelay_l: ir::DelayTime::Ms(0.0),
                predelay_r: ir::DelayTime::Ms(0.0),
                time_l: ir::DelayTime::Ms(250.0),
                time_r: ir::DelayTime::Ms(375.0),
                feedback_l: 0.3,
                feedback_r: 0.3,
                cross_feedback: 0.1,
                level_l: 0.8,
                level_r: 0.8,
                width: 1.0,
            }),
            0.7,
        ),
        unit(K::StereoDetune(ir::StereoDetune {
            split_hz: 200.0,
            ratio: 1.005,
            spread: 0.5,
            mix: 0.5,
        })),
        unit(K::Wah(ir::Wah {
            peak_hz: 900.0,
            peak_q: 4.0,
            peak_gain: 12.0,
            low_hz: 120.0,
            low_gain: 0.0,
            mid_hz: 800.0,
            mid_gain: 0.0,
            high_hz: 4_000.0,
            high_gain: 0.0,
            mono: false,
        })),
        unit(K::AmpStack(ir::AmpStack {
            voicing: ir::AmpVoicing::CleanCombo,
            preamp_gain: 0.4,
            alt_preamp_gain: 0.4,
            drive: 0.3,
            master: 0.7,
            bass_db: 0.0,
            mid_db: 0.0,
            mid_hz: 700.0,
            treble_db: 0.0,
            presence_db: 0.0,
            resonance_db: 0.0,
            tone_cut_hz: 8_000.0,
            tremolo_hz: 4.0,
            tremolo_depth: 0.0,
            geq_gain_db: 0.0,
            high_gain: false,
            bright: false,
            low_boost: false,
            high_boost: false,
            geq_enabled: false,
            mono: false,
            geq_db: [0.0; 9],
        })),
        unit(K::Cabinet(ir::Cabinet {
            model: 0,
            size: 0.5,
            air: 0.25,
            bass_db: 0.0,
            treble_db: 0.0,
        })),
        unit(K::ColorSat(ir::ColorSat {
            character: 0,
            boost: false,
            drive: 0.35,
            boost_db: 0.0,
            bass_saver: 0.2,
            lpf_hz: 16_000.0,
            hpf_hz: 30.0,
            bass_db: 0.0,
            mid_db: 0.0,
            mid_hz: 1_000.0,
            mid_q: 1.0,
            treble_db: 0.0,
            mix: 1.0,
        })),
        unit(K::Gate(ir::Gate {
            threshold_db: 0.0,
            exp_threshold_db: 0.0,
            ratio: 10.0,
            range_db: -60.0,
            hysteresis_db: 0.0,
            attack_ms: 1.0,
            hold_ms: 0.0,
            release_ms: 50.0,
            mix: 1.0,
            sc_hpf_hz: None,
            sc_lpf_hz: None,
            link: true,
            sidechain_bus: None,
        })),
        unit(K::AutoWah(ir::AutoWah {
            base_hz: 400.0,
            depth: 0.6,
            sensitivity: 0.5,
            attack_ms: 10.0,
            release_ms: 120.0,
            resonance: 0.5,
            level_db: 0.0,
            mix: 1.0,
            rate: ir::Rate::Hz(1.5),
            mode: ir::AutoWahMode::BandPass,
            invert: false,
        })),
        unit(K::Tremolo(ir::Tremolo {
            shape: ir::TremoloShape::Sine,
            rate: ir::Rate::Hz(4.0),
            depth: 0.5,
            stereo_phase_deg: 0.0,
            smooth: 0.0,
            gain: 1.0,
        })),
        unit(K::Filter(ir::Filter {
            pass: ir::Pass::Low,
            hz: 1_200.0,
            stages: 1,
            ladder: Some(ir::Ladder::Ar {
                mode: ir::ArMode::Low,
                pole_morph: 0.0,
                curve: [2.065_561, 1.749_079],
            }),
            damping: [2.0, std::f32::consts::SQRT_2, std::f32::consts::SQRT_2],
            gain: 1.0,
            band_2v1: false,
            octaves: 12.0,
            q_octaves: 4.0,
        })),
        unit(K::MultibandComp(ir::MultibandComp {
            low_hz: 200.0,
            high_hz: 2_500.0,
            output_db: 0.0,
            mix: 1.0,
            bands: [mb_band; 3],
            sidechain_hz: None,
            sidechain_bus: None,
        })),
        unit(K::ReverbDelight(ir::ReverbDelight {
            verb_on: true,
            bright: false,
            trem_on: false,
            mono: false,
            verb_type: ir::DelightType::SpringA,
            trem_rate: ir::Rate::Hz(4.0),
            verb_volume: 0.4,
            volume: 0.7,
            bass_db: 0.0,
            treble_db: 0.0,
            trem_depth: 0.3,
            trem_sag: 0.0,
        })),
        unit(K::SurroundPanner(ir::SurroundPanner {
            offset_x: 0.0,
            offset_y: 0.0,
            distance: 0.5,
            azimuth: 0.0,
            size: 0.5,
            divergence: 0.5,
            lfe_db: -60.0,
            gain: 1.0,
            polar: false,
        })),
        unit(K::Superfast100(ir::Superfast100 {
            channel: ir::SuperfastChannel::Crunch,
            gain: 0.5,
            master: 0.6,
            bass_db: 0.0,
            mid_db: 0.0,
            treble_db: 0.0,
            presence_db: 0.0,
            depth_db: 0.0,
            output_db: 0.0,
            bright: false,
            mono: false,
        })),
        unit(K::Chainsaw(ir::Chainsaw {
            drive: 0.5,
            low: 0.5,
            high: 0.5,
            level: 0.7,
            mix: 1.0,
            mono: false,
        })),
        unit(K::EpPreamps(ir::EpPreamps {
            model: ir::EpPreampModel::Suitcase,
            trem_rate: ir::Rate::Hz(4.0),
            eq_mode: 0,
            trem_mode: 0,
            trem_wave: 0,
            drive: 0.3,
            bass_db: 0.0,
            mid_db: 0.0,
            treble_db: 0.0,
            passive_bass_db: 0.0,
            brilliant_db: 0.0,
            trem_depth: 0.3,
            trem_width: 0.5,
            output_db: 0.0,
            stereo_pan: true,
            mono: false,
        })),
        unit(K::Fuzz(ir::Fuzz {
            gain: 0.5,
            tone: 0.5,
            bass_db: 0.0,
            treble_db: 0.0,
            bias: 0.5,
            level: 0.7,
            mix: 1.0,
            mono: false,
        })),
        unit(K::BigFuzz(ir::BigFuzz {
            sustain: 0.5,
            tone: 0.5,
            bass_db: 0.0,
            treble_db: 0.0,
            level: 0.7,
            mix: 1.0,
            bass_boost: false,
            mono: false,
        })),
    ]
}

/// The kind named `name`.
#[must_use]
pub fn named(name: &str) -> Option<&'static Kind> {
    all().iter().find(|k| k.name == name)
}

/// Kind `name`'s unit as slot `slot` of `at` holds it: a send rack's slot
/// carries only the wet signal.
#[must_use]
pub fn unit(name: &str, at: ir::RackAt) -> Option<ir::Effect> {
    let e = named(name)?.effect.clone();
    Some(match at {
        ir::RackAt::Sends => ir::Effect { dry: 0.0, ..e },
        _ => e,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_filter_cutoff_is_musical_not_sub_bass() {
        let effect = unit("Filter", ir::RackAt::MainBus).expect("Filter kind exists");
        match effect.kind {
            ir::EffectKind::Filter(f) => {
                assert_eq!(f.pass, ir::Pass::Low);
                assert!(
                    (f.hz - 1_200.0).abs() < 1e-3,
                    "newly inserted Filter must open at 1.2 kHz, got {} Hz",
                    f.hz
                );
            }
            other => panic!("expected Filter effect, got {other:?}"),
        }
    }
}
