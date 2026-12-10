//! Translates official UVI Workstation 4.0.9 non-`SamplePlayer` oscillators
//! into `ir::Generator` / `ir::Wavetable` / `ir::Group` representations.
//!
//! Every XML tag and attribute name matches `uvi_abi.toml`. Unsupported active
//! oscillator types are reported explicitly via `Impact::Broken`.

use kontra_ir as ir;
use roxmltree::Node;

use super::{Library, SILENT_OSC_DB, Span, Translator, db, flag, midi_or, num};

/// Hammond 9-drawbar semitone offsets relative to 8' fundamental:
/// 16', 5⅓', 8', 4', 2⅔', 2', 1⅗', 1⅓', 1'.
const ORGAN_RATIOS_SEMI: [f64; 9] = [
    -12.0, 7.019_55, 0.0, 12.0, 19.019_55, 24.0, 27.863_14, 31.019_55, 36.0,
];

fn wave_from_index(shape: i32, pwm: f32) -> ir::Wave {
    match shape {
        0 => ir::Wave::Sine,
        2 => ir::Wave::Ramp,
        3 => ir::Wave::Triangle,
        4 => ir::Wave::Square {
            width: pwm.clamp(0.05, 0.95),
        },
        _ => ir::Wave::Saw,
    }
}

fn synth_zone(
    node: Node,
    span: &Span,
    slot: u16,
    bypassed: bool,
    extra_db: f32,
    tune_off: f64,
    pan: f32,
) -> ir::Zone {
    let volume_db = if bypassed {
        SILENT_OSC_DB
    } else {
        db(num(node, "Gain", 1.0).unwrap_or(1.0)) + extra_db
    };
    let tune = num(node, "CoarseTune", 0.0).unwrap_or(0.0)
        + num(node, "FineTune", 0.0).unwrap_or(0.0) / 100.0
        + num(node, "Pitch", 0.0).unwrap_or(0.0)
        + tune_off;
    ir::Zone {
        id: 0,
        mix: Vec::new(),
        sample: 0,
        keys: span.keys.0..=span.keys.1,
        velocities: span.velocities.0..=span.velocities.1,
        velocity_fade: span.velocity_fade,
        key_fade: span.key_fade,
        crossfades: Vec::new(),
        root: midi_or(node, "BaseNote", 60),
        tune,
        volume_db,
        pan: pan.clamp(-1.0, 1.0),
        start: 0,
        end: 0,
        start_mod: 0,
        loops: Vec::new(),
        reverse: false,
        slot,
        envelopes: Vec::new(),
    }
}

fn clone_shell(base: &ir::Group) -> ir::Group {
    ir::Group {
        zones: Vec::new(),
        generator: None,
        speed: None,
        wavetable: None,
        ..base.clone()
    }
}

/// Attaches a generator + zones to `base` if empty, otherwise appends ONE extra
/// group (never cloning a group per voice/drawbar) and invokes `configure` on it.
fn with_osc_group(
    base: &mut ir::Group,
    extra: &mut Vec<ir::Group>,
    generator: ir::Generator,
    zones: Vec<ir::Zone>,
    configure: impl FnOnce(&mut ir::Group),
) {
    if base.zones.is_empty() && base.generator.is_none() {
        base.generator = Some(generator);
        base.zones.extend(zones);
        configure(base);
    } else {
        let mut g = clone_shell(base);
        g.generator = Some(generator);
        g.zones = zones;
        configure(&mut g);
        extra.push(g);
    }
}

fn target_osc_group(
    base: &mut ir::Group,
    extra: &mut Vec<ir::Group>,
    generator: ir::Generator,
    zones: Vec<ir::Zone>,
) {
    with_osc_group(base, extra, generator, zones, |_| {});
}

fn attach_pitch_drop(target: &mut ir::Group, decay_ms: f32, depth_semitones: f32) {
    let idx = u8::try_from(target.envelopes.len()).unwrap_or(u8::MAX);
    target.envelopes.push(ir::Breakpoints {
        start: 1.0,
        points: vec![ir::Breakpoint {
            ms: decay_ms.clamp(5.0, 2000.0),
            level: 0.0,
            curve: -2.0,
        }],
        sustain: None,
        loop_from: None,
        stages: false,
    });
    target.mods.push(ir::Mod {
        name: String::new(),
        slot: 0,
        target: 0,
        bypass: false,
        route: ir::ModRoute::new(ir::Source::Envelope(idx), ir::ParamAddr::Pitch, 1.0)
            .span(depth_semitones),
    });
}

/// Translates one non-`SamplePlayer` UVI oscillator node inside a keygroup.
#[expect(clippy::too_many_arguments)]
pub(super) fn translate<L: Library>(
    tr: &mut Translator<'_, '_, L>,
    osc: Node,
    placement: Option<Node>,
    span: &Span,
    group: &mut ir::Group,
    extra: &mut Vec<ir::Group>,
    slot: u16,
    bypassed: bool,
) -> Result<(), String> {
    let tag = osc.tag_name().name();
    match tag {
        "SampleMappingOscillator" => {
            if osc.attribute("SamplePath").is_some_and(|p| !p.is_empty()) {
                tr.player(osc, placement, span, group, slot, bypassed)?;
            } else {
                for child in osc.children().filter(|c| {
                    c.is_element() && (c.has_tag_name("SamplePlayer") || c.has_tag_name("Zone"))
                }) {
                    tr.player(child, placement, span, group, slot, bypassed)?;
                }
            }
        }
        "TimeAndPitchOscillator" | "PhaseVocoderOscillator" => {
            let speed = num(osc, "Speed", 1.0)?.clamp(0.1, 4.0) as f32;
            let before = group.zones.len();
            tr.player(osc, placement, span, group, slot, bypassed)?;
            if group.zones.len() > before {
                group.speed = Some(speed);
            }
            if !bypassed {
                tr.notes
                    .add(ir::Impact::Audible, "spectral time-stretch formant", tag);
            }
        }
        "LoopLabOscillator" => {
            let speed = num(osc, "TempoMultiplicator", 1.0)?.clamp(0.1, 4.0) as f32;
            let before = group.zones.len();
            tr.player(osc, placement, span, group, slot, bypassed)?;
            if group.zones.len() > before {
                group.speed = Some(speed);
            }
            if !bypassed {
                tr.notes
                    .add(ir::Impact::Audible, "LoopLabOscillator slice playback", tag);
            }
        }
        "GranularOscillator" | "MultiGrainOscillator" | "NewGranularOscillator" => {
            let before = group.zones.len();
            tr.player(osc, placement, span, group, slot, bypassed)?;
            let sample = group.zones.get(before).map(|z| z.sample);
            if let Some(sample) = sample {
                let raw_grain = num(osc, "GrainSize", 0.08)?;
                let grain_ms = (if raw_grain < 2.0 {
                    raw_grain * 1000.0
                } else {
                    raw_grain
                })
                .clamp(2.0, 2000.0) as f32;
                let density = num(osc, "Density", 8.0)?.clamp(0.1, 100.0) as f32;
                let position = num(osc, "Position", 0.0)?.clamp(0.0, 1.0) as f32;
                let pitch_semitones =
                    (num(osc, "CoarseTune", 0.0)? + num(osc, "FineTune", 0.0)? / 100.0) as f32;
                let generator = ir::Generator::Granular {
                    sample,
                    grain_ms,
                    density,
                    position,
                    pitch_semitones,
                    spread: 0.0,
                };
                if before == 0 && group.generator.is_none() {
                    group.generator = Some(generator);
                } else {
                    let mut g = clone_shell(group);
                    g.generator = Some(generator);
                    g.zones.extend(group.zones.drain(before..));
                    extra.push(g);
                }
            } else {
                target_osc_group(
                    group,
                    extra,
                    ir::Generator::Oscillator {
                        wave: ir::Wave::Saw,
                        tune_semitones: 0.0,
                        phase: 0.0,
                    },
                    vec![synth_zone(osc, span, slot, bypassed, 0.0, 0.0, 0.0)],
                );
            }
        }
        "MinBlepGenerator" => {
            let shape = num(osc, "Waveform", 1.0)? as i32;
            let pwm = num(osc, "Pwm", 0.5)? as f32;
            let wave = wave_from_index(shape, pwm);
            let phase = num(osc, "StartPhase", 0.0)?.rem_euclid(1.0) as f32;
            let voices = (num(osc, "NumOscillators", 1.0)? as usize).clamp(1, 8);
            let detune_cents = num(osc, "MultiOscSpread", 0.0)?;
            let stereo = if flag(osc, "Stereo") {
                num(osc, "StereoSpread", 0.5)?.clamp(0.0, 1.0) as f32
            } else {
                0.0
            };
            let norm_db = db(1.0 / (voices as f64).sqrt());
            let mut zones = Vec::with_capacity(voices);
            for v in 0..voices {
                let frac = if voices <= 1 {
                    0.0
                } else {
                    (v as f64 / (voices - 1) as f64) * 2.0 - 1.0
                };
                let tune_off = frac * detune_cents / 100.0;
                let pan = (frac as f32) * stereo;
                zones.push(synth_zone(
                    osc, span, slot, bypassed, norm_db, tune_off, pan,
                ));
            }
            target_osc_group(
                group,
                extra,
                ir::Generator::Oscillator {
                    wave,
                    tune_semitones: 0.0,
                    phase,
                },
                zones,
            );
        }
        "MinBlepGeneratorStack" => {
            // Up to 8 stacked oscillators with official per-oscillator attrs (`Waveform1..8`,
            // `Gain1..8`, `Octave1..8`, `CoarseTune1..8`, `FineTune1..8`, `Pan1..8`, `Bypass1..8`).
            let mut by_wave: Vec<(ir::Wave, f32, Vec<ir::Zone>)> = Vec::new();
            let mut active = 0usize;
            for i in 1..=8u8 {
                if flag(osc, &format!("Bypass{i}")) {
                    continue;
                }
                let gain_i = num(osc, &format!("Gain{i}"), if i == 1 { 1.0 } else { 0.0 })?;
                if gain_i <= 0.0 {
                    continue;
                }
                active += 1;
                let shape = num(osc, &format!("Waveform{i}"), 1.0)? as i32;
                let pwm = num(osc, &format!("Pwm{i}"), 0.5)? as f32;
                let wave = wave_from_index(shape, pwm);
                let phase = num(osc, &format!("StartPhase{i}"), 0.0)?.rem_euclid(1.0) as f32;
                let tune_off = num(osc, &format!("Octave{i}"), 0.0)? * 12.0
                    + num(osc, &format!("CoarseTune{i}"), 0.0)?
                    + num(osc, &format!("FineTune{i}"), 0.0)? / 100.0;
                let pan = num(osc, &format!("Pan{i}"), 0.0)?.clamp(-1.0, 1.0) as f32;
                let zone = synth_zone(osc, span, slot, bypassed, db(gain_i), tune_off, pan);
                if let Some((_, _, list)) = by_wave.iter_mut().find(|(w, _, _)| *w == wave) {
                    list.push(zone);
                } else {
                    by_wave.push((wave, phase, vec![zone]));
                }
            }
            if active == 0 {
                by_wave.push((
                    ir::Wave::Saw,
                    0.0,
                    vec![synth_zone(osc, span, slot, bypassed, 0.0, 0.0, 0.0)],
                ));
            }
            let norm_db = db(1.0 / (active.max(1) as f64).sqrt());
            for (wave, phase, mut zones) in by_wave {
                for z in &mut zones {
                    if !bypassed {
                        z.volume_db += norm_db;
                    }
                }
                target_osc_group(
                    group,
                    extra,
                    ir::Generator::Oscillator {
                        wave,
                        tune_semitones: 0.0,
                        phase,
                    },
                    zones,
                );
            }
        }
        "NoiseOscillator" => {
            target_osc_group(
                group,
                extra,
                ir::Generator::Oscillator {
                    wave: ir::Wave::Random,
                    tune_semitones: 0.0,
                    phase: 0.0,
                },
                vec![synth_zone(osc, span, slot, bypassed, 0.0, 0.0, 0.0)],
            );
        }
        "WaveTableOscillator" => {
            let before = group.zones.len();
            if osc.attribute("SamplePath").is_some_and(|p| !p.is_empty()) {
                tr.player(osc, placement, span, group, slot, bypassed)?;
            }
            if group.zones.len() > before {
                let enable_fm = flag(osc, "EnableFM");
                let fm_depth = num(osc, "FMDepth", 0.0)?.clamp(0.0, 1.0) as f32;
                let fm_ratio = num(osc, "FMRatio", 1.0)?.clamp(0.25, 16.0) as f32;
                let modosc = if enable_fm && fm_depth > 0.0 {
                    ir::ModOsc {
                        kind: ir::ModOscKind::Pm,
                        amount: fm_depth,
                        tune: ((fm_ratio - 1.0) / 30.0 + 0.5).clamp(0.0, 1.0),
                        tune_range: (0.25, 16.0),
                        fm_hz: 1000.0,
                        wave: 0,
                        unit: ir::TuneUnit::Ratio,
                    }
                } else {
                    ir::ModOsc::OFF
                };
                let wt = ir::Wavetable {
                    position: num(osc, "WaveIndex", 0.0)?.clamp(0.0, 1.0) as f32,
                    phase: num(osc, "StartPhase", 0.0)?.rem_euclid(1.0) as f32,
                    phase_random: num(osc, "PhaseSpread", 0.0)?.clamp(0.0, 1.0) as f32,
                    gain: 1.0,
                    inharmonic: ir::Inharmonic::OFF,
                    modosc,
                    quality: ir::Quality::High,
                    warps: [ir::Warp::OFF; 2],
                };
                if before == 0 && group.wavetable.is_none() {
                    group.wavetable = Some(wt);
                    group.generator = Some(ir::Generator::Wavetable(wt));
                } else {
                    let mut g = clone_shell(group);
                    g.wavetable = Some(wt);
                    g.generator = Some(ir::Generator::Wavetable(wt));
                    g.zones.extend(group.zones.drain(before..));
                    extra.push(g);
                }
            } else {
                target_osc_group(
                    group,
                    extra,
                    ir::Generator::Oscillator {
                        wave: ir::Wave::Saw,
                        tune_semitones: 0.0,
                        phase: num(osc, "StartPhase", 0.0)?.rem_euclid(1.0) as f32,
                    },
                    vec![synth_zone(osc, span, slot, bypassed, 0.0, 0.0, 0.0)],
                );
                if !bypassed {
                    tr.notes
                        .add(ir::Impact::Audible, "wavetable builtin cycle", tag);
                }
            }
        }
        "FmOscillator" => {
            // 4-operator FM/PM synthesis lowered onto a sine carrier + audio-rate
            // sideband modulation (`RingMod` at modulator ratio/freq + Bessel-like
            // sine-PM waveshaper for index/feedback sidebands).
            let phase_a = num(osc, "PhaseA", 0.0)?.rem_euclid(1.0) as f32;
            let ratio_a = num(osc, "RatioA", 1.0)?.clamp(0.0625, 32.0);
            let ratio_b = num(osc, "RatioB", 2.0)?.clamp(0.0625, 32.0);
            let level_b = num(osc, "LevelB", 0.5)?.clamp(0.0, 1.0) as f32;
            let level_c = num(osc, "LevelC", 0.0)?.clamp(0.0, 1.0) as f32;
            let level_d = num(osc, "LevelD", 0.0)?.clamp(0.0, 1.0) as f32;
            let feedback = num(osc, "Feedback", 0.0)?.clamp(0.0, 1.0) as f32;
            let fixed_b = flag(osc, "FixedFreqB");
            let freq_b = num(osc, "FreqB", 440.0)?.clamp(1.0, 10_000.0) as f32;
            let base_note = f64::from(midi_or(osc, "BaseNote", 60));
            let base_hz = 440.0 * 2.0_f64.powf((base_note - 69.0) / 12.0);
            let mod_hz = if fixed_b {
                freq_b
            } else {
                (base_hz * ratio_b).clamp(1.0, 10_000.0) as f32
            };
            let mod_index = (level_b + 0.5 * level_c + 0.25 * level_d + feedback).clamp(0.0, 2.0);

            let tune_a = 12.0 * ratio_a.log2();
            let generator = ir::Generator::Oscillator {
                wave: ir::Wave::Sine,
                tune_semitones: 0.0,
                phase: phase_a,
            };
            let zone = synth_zone(osc, span, slot, bypassed, 0.0, tune_a, 0.0);
            with_osc_group(group, extra, generator, vec![zone], |target| {
                if mod_index > 1e-4 {
                    let wet = (mod_index * 0.75).clamp(0.0, 1.0);
                    let rm = ir::RingMod {
                        hz: mod_hz,
                        spread: 0.0,
                        bias: 0.0,
                        quadrature: 0.0,
                        drive: (feedback * 0.8).clamp(0.0, 1.0),
                        highpass_hz: 10.0,
                        feedback: (feedback * 0.5).clamp(0.0, 0.9),
                        wet,
                        dry: 1.0 - wet * 0.5,
                        gate: false,
                        source: ir::RingSource::Oscillator,
                    };
                    target.inserts.push(Some(ir::Effect {
                        kind: ir::EffectKind::RingMod(rm),
                        bypass: false,
                        output: 1.0,
                        dry: 0.0,
                    }));
                    // Sine-PM waveshaping `sin(β·x)` adds Bessel harmonic sidebands `J_n(β)`.
                    let beta = (1.0 + mod_index * 2.5).clamp(1.0, 6.0);
                    let shaper = ir::Shaper {
                        pre_lowpass_hz: None,
                        curve: ir::DriveCurve::Sine(beta),
                        lowpass_hz: None,
                        highpass_hz: None,
                        sections: ir::Sections::NONE,
                    };
                    target.inserts.push(Some(ir::Effect {
                        kind: ir::EffectKind::Shaper(shaper),
                        bypass: false,
                        output: 0.85,
                        dry: 0.15,
                    }));
                }
            });
            if !bypassed {
                tr.notes.add(
                    ir::Impact::Audible,
                    "FmOscillator 4-op FM approximation",
                    tag,
                );
            }
        }
        "Organ" => {
            // Single-group harmonic synthesis reading official `DrawbarGain0..8`
            // and `DrawbarPan0..8` (never cloning 9 separate `ir::Group`s!).
            let any_specified =
                (0..9usize).any(|i| osc.attribute(format!("DrawbarGain{i}").as_str()).is_some());
            let mut active: Vec<(f64, f64, f32)> = Vec::new();
            for (i, &semi) in ORGAN_RATIOS_SEMI.iter().enumerate() {
                let default = if !any_specified && i == 2 { 1.0 } else { 0.0 };
                let raw = num(osc, &format!("DrawbarGain{i}"), default)?;
                let gain = if raw > 1.0 {
                    (raw / 8.0).clamp(0.0, 1.0)
                } else {
                    raw.clamp(0.0, 1.0)
                };
                if gain > 0.0 {
                    let pan = num(osc, &format!("DrawbarPan{i}"), 0.0)?.clamp(-1.0, 1.0) as f32;
                    active.push((semi, gain, pan));
                }
            }
            if active.is_empty() {
                active.push((0.0, 1.0, 0.0));
            }
            let sum_gain: f64 = active.iter().map(|&(_, g, _)| g).sum::<f64>().max(1.0);
            let zones: Vec<ir::Zone> = active
                .into_iter()
                .map(|(semi, gain, pan)| {
                    synth_zone(osc, span, slot, bypassed, db(gain / sum_gain), semi, pan)
                })
                .collect();
            target_osc_group(
                group,
                extra,
                ir::Generator::Oscillator {
                    wave: ir::Wave::Sine,
                    tune_semitones: 0.0,
                    phase: 0.0,
                },
                zones,
            );
        }
        "DrumOscillator" => {
            let shape = num(osc, "Waveform", 0.0)? as i32;
            let wave = wave_from_index(shape, 0.5);
            let decay_ms = (num(osc, "OscDecay", 0.08)? * 1000.0) as f32;
            let pitch_mod = num(osc, "PitchModAmount", 0.5)?.clamp(0.0, 1.0) as f32;
            let generator = ir::Generator::Oscillator {
                wave,
                tune_semitones: 0.0,
                phase: 0.0,
            };
            let zone = synth_zone(osc, span, slot, bypassed, 0.0, 0.0, 0.0);
            with_osc_group(group, extra, generator, vec![zone], |target| {
                attach_pitch_drop(target, decay_ms, 24.0 * pitch_mod.max(0.1));
            });
            if !bypassed {
                tr.notes
                    .add(ir::Impact::Audible, "drum synthesis envelope", tag);
            }
        }
        "BassDrumOscillator" => {
            let decay_ms = (num(osc, "Decay", 0.12)? * 1000.0) as f32;
            let tone = num(osc, "Tone", 0.5)?.clamp(0.0, 1.0) as f32;
            let generator = ir::Generator::Oscillator {
                wave: ir::Wave::Sine,
                tune_semitones: 0.0,
                phase: 0.0,
            };
            let zone = synth_zone(osc, span, slot, bypassed, 0.0, 0.0, 0.0);
            with_osc_group(group, extra, generator, vec![zone], |target| {
                attach_pitch_drop(target, decay_ms, 12.0 + 24.0 * tone);
            });
            if !bypassed {
                tr.notes
                    .add(ir::Impact::Audible, "drum synthesis envelope", tag);
            }
        }
        _ => {
            let impact = if bypassed {
                ir::Impact::Latent
            } else {
                ir::Impact::Broken
            };
            tr.notes.add(impact, "unsupported oscillator", tag);
        }
    }
    Ok(())
}
