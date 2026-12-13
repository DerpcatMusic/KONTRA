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
        one_shot: false,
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

fn apply_note_tracking(osc: Node, target: &mut ir::Group) {
    if osc
        .attribute("NoteTracking")
        .is_some_and(|v| v.trim().parse::<f64>().ok().is_some_and(|n| n.abs() < 1e-6))
    {
        target.keytrack = 0.0;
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

#[expect(clippy::too_many_arguments)]
fn target_synth_osc(
    osc: Node,
    span: &Span,
    slot: u16,
    bypassed: bool,
    base: &mut ir::Group,
    extra: &mut Vec<ir::Group>,
    generator: ir::Generator,
    tune_off: f64,
) {
    let zone = synth_zone(osc, span, slot, bypassed, 0.0, tune_off, 0.0);
    with_osc_group(base, extra, generator, vec![zone], |target| {
        apply_note_tracking(osc, target);
    });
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
        "Additive" => {
            let raw_cut = num(osc, "Cutoff", 18_000.0)?;
            let cutoff_hz = (if raw_cut <= 1.0 {
                20.0 * 1000.0_f64.powf(raw_cut.clamp(0.0, 1.0))
            } else {
                raw_cut
            })
            .clamp(40.0, 22_000.0) as f32;
            let gen_spec = ir::Generator::Additive {
                max_harmonics: num(osc, "MaxHarmonics", 32.0)?.round().clamp(1.0, 64.0) as u16,
                even_odd: nf(osc, "EvenOdd", 0.0, -1.0, 1.0)?,
                slope: nf(osc, "Slope", 0.0, -2.0, 3.0)?,
                dissonance: nf(osc, "Dissonance", 0.0, 0.0, 1.0)?,
                beating: nf(osc, "Beating", 0.0, 0.0, 1.0)?,
                comb_freq: nf(osc, "CombFreq", 0.25, 0.01, 4.0)?,
                comb_depth: nf(osc, "CombDepth", 0.0, 0.0, 1.0)?,
                cutoff_hz,
                filter_q: nf(osc, "Q", 0.707, 0.2, 8.0)?,
                filter_type: nu(osc, "FilterType", 0.0, 0.0, 3.0)?,
                filter_order: nu(osc, "FilterOrder", 2.0, 1.0, 4.0)?,
                harm_shift: nf(osc, "HarmShift", 0.0, -12.0, 12.0)?,
                freq_shift: nf(osc, "FreqShift", 0.0, -1000.0, 1000.0)?,
                stretch: nf(osc, "Stretch", 0.0, -0.5, 1.0)?,
                phase_spread: nf(osc, "PhaseSpread", 0.0, 0.0, 1.0)?,
                start_phase: nf(osc, "StartPhase", 0.0, 0.0, 1.0)?,
                detune: nf(osc, "Detune", 0.0, 0.0, 2.0)?,
                voices: nu(osc, "NumVoices", 1.0, 1.0, 4.0)?,
                safe_bass: flag(osc, "SafeBass"),
                tune_semitones: 0.0,
            };
            target_synth_osc(osc, span, slot, bypassed, group, extra, gen_spec, 0.0);
        }
        "HyperSaw" => {
            let gen_spec = ir::Generator::UnisonSaw {
                num_oscs: nu(osc, "NumOscs", 7.0, 1.0, 8.0)?,
                detune: nf(osc, "Detune", 0.25, 0.0, 1.0)?,
                detune_curve: nf(osc, "DetuneCurve", 0.3, 0.0, 1.0)?,
                detune_keytrack: nf(osc, "DetuneKeyTrack", 0.0, -1.0, 1.0)?,
                blend: nf(osc, "Blend", 0.75, 0.0, 1.0)?,
                pan_spread: nf(osc, "PanSpread", 0.65, 0.0, 1.0)?,
                phase_spread: nf(osc, "PhaseSpread", 0.5, 0.0, 1.0)?,
                mod_depth: nf(osc, "ModDepth", 0.0, 0.0, 1.0)?,
                mod_speed: nf(osc, "ModSpeed", 1.5, 0.01, 40.0)?,
                osc_mode: nu(osc, "OscMode", 0.0, 0.0, 2.0)?,
                stack_mode: nu(osc, "StackMode", 0.0, 0.0, 2.0)?,
                tune_semitones: 0.0,
            };
            target_synth_osc(osc, span, slot, bypassed, group, extra, gen_spec, 0.0);
        }
        "BuchlaOscillator" => {
            let gen_spec = ir::Generator::Wavefolder {
                harmonic: nf(osc, "Harmonic", 0.35, 0.0, 1.0)?,
                timbre: nf(osc, "Timbre", 0.5, 0.0, 1.0)?,
                symmetry: nf(osc, "Symmetry", 0.0, -1.0, 1.0)?,
                rounding: nf(osc, "Rounding", 0.35, 0.0, 1.0)?,
                order: nu(osc, "Order", 3.0, 1.0, 5.0)?,
                freq_mod: nf(osc, "FreqMod", 1.0, 0.0, 16.0)?,
                depth_mod: nf(osc, "DepthMod", 0.0, 0.0, 1.0)?,
                phase_mod: nf(osc, "PhaseMod", 0.0, 0.0, 1.0)?,
                wav_mod: nu(osc, "WavMod", 0.0, 0.0, 3.0)?,
                type_mod: nu(osc, "TypeMod", 0.0, 0.0, 2.0)?,
                ratio: nf(osc, "Ratio", 1.0, 0.125, 16.0)?,
                sine_type: nu(osc, "SineType", 0.0, 0.0, 2.0)?,
                filter_mode: nu(osc, "FilterMode", 0.0, 0.0, 2.0)?,
                gate: nf(osc, "Gate", 0.85, 0.0, 1.0)?,
                auto_gate: flag(osc, "AutoGate"),
                resonance: nf(osc, "Resonance", 0.15, 0.0, 0.92)?,
                tune_semitones: 0.0,
            };
            target_synth_osc(osc, span, slot, bypassed, group, extra, gen_spec, 0.0);
        }
        "PdOscillator" => {
            let gen_spec = ir::Generator::PhaseDistortion {
                depth: nf(osc, "Depth", 0.5, 0.0, 1.0)?,
                inflexion: nf(osc, "Inflexion", 0.5, 0.05, 0.95)?,
                shape: nu(osc, "Shape", 0.0, 0.0, 4.0)?,
                symmetry: nf(osc, "Symmetry", 0.5, 0.05, 0.95)?,
                swing: nf(osc, "Swing", 0.0, -0.45, 0.45)?,
                scale: nf(osc, "Scale", 2.0, 1.0, 8.0)?,
                fuzz: nf(osc, "Fuzz", 0.0, 0.0, 1.0)?,
                random: nf(osc, "Random", 0.0, 0.0, 1.0)?,
                oversampling: nu(osc, "Oversampling", 2.0, 1.0, 4.0)?,
                tune_semitones: 0.0,
            };
            target_synth_osc(osc, span, slot, bypassed, group, extra, gen_spec, 0.0);
        }
        "FmExplorerOscillator" => {
            let gen_spec = ir::Generator::Fm3Op {
                morph: nf(osc, "Morph", 0.25, 0.0, 1.0)?,
                depth: nf(osc, "Depth", 0.4, 0.0, 1.0)?,
                balance: nf(osc, "Balance", 0.5, 0.0, 1.0)?,
                feedback_b: nf(osc, "FeedbackB", 0.0, 0.0, 1.0)?,
                feedback_c: nf(osc, "FeedbackC", 0.0, 0.0, 1.0)?,
                shift_b: nf(osc, "ShiftB", 0.0, -4.0, 8.0)?,
                shift_c: nf(osc, "ShiftC", 0.0, -4.0, 8.0)?,
                warp_b: nf(osc, "WarpB", 0.0, 0.0, 1.0)?,
                warp_c: nf(osc, "WarpC", 0.0, 0.0, 1.0)?,
                ring_mod: nf(osc, "RingMod", 0.0, 0.0, 1.0)?,
                transient: nf(osc, "Transient", 0.0, 0.0, 1.0)?,
                shape: nu(osc, "Shape", 0.0, 0.0, 2.0)?,
                oversampling: nu(osc, "Oversampling", 2.0, 1.0, 4.0)?,
                tune_semitones: 0.0,
            };
            target_synth_osc(osc, span, slot, bypassed, group, extra, gen_spec, 0.0);
        }
        "VosimOscillator" => {
            let raw_f = num(osc, "Formant", 900.0)?;
            let formant = (if raw_f <= 16.0 {
                200.0 * 2.0_f64.powf(raw_f.clamp(0.0, 6.0))
            } else {
                raw_f
            })
            .clamp(80.0, 12_000.0) as f32;
            let gen_spec = ir::Generator::FormantPulse {
                formant,
                formant_shift: nf(osc, "FormantShift", 0.0, -2.0, 2.0)?,
                num_formants: nu(osc, "NumFormants", 3.0, 1.0, 8.0)?,
                pulse_width: nf(osc, "PulseWidth", 0.7, 0.1, 1.0)?,
                resonance: nf(osc, "Resonance", 0.5, 0.0, 1.0)?,
                mode: nu(osc, "Mode", 0.0, 0.0, 2.0)?,
                phoneme: nf(osc, "Phonem", 0.0, 0.0, 1.0)?,
                mod_type: nu(osc, "ModType", 0.0, 0.0, 3.0)?,
                mod_depth: nf(osc, "ModDepth", 0.0, 0.0, 1.0)?,
                mod_rate: nf(osc, "ModRate", 2.0, 0.05, 40.0)?,
                morph_time: nf(osc, "MorphTime", 0.05, 0.002, 5.0)?,
                tune_semitones: 0.0,
            };
            target_synth_osc(osc, span, slot, bypassed, group, extra, gen_spec, 0.0);
        }
        "PluckOscillator" => {
            let raw_ec = num(osc, "ExcitationCutoff", 8000.0)?;
            let excitation_cutoff = (if raw_ec <= 1.0 {
                120.0 * 150.0_f64.powf(raw_ec.clamp(0.0, 1.0))
            } else {
                raw_ec
            })
            .clamp(120.0, 20_000.0) as f32;
            let gen_spec = ir::Generator::PluckedString {
                decay: nf(osc, "Decay", 0.7, 0.0, 1.0)?,
                brightness: nf(osc, "Brightness", 0.7, 0.0, 1.0)?,
                excitation_brightness: nf(osc, "ExcitationBrightness", 0.75, 0.0, 1.0)?,
                excitation_cutoff,
                noise_volume: nf(osc, "NoiseVolume", 0.85, 0.0, 1.0)?,
                pick_position: nf(osc, "PickPosition", 0.25, 0.03, 0.95)?,
                pick_depth: nf(osc, "PickDepth", 0.65, 0.0, 1.0)?,
                coupling: nf(osc, "Coupling", 0.15, 0.0, 1.0)?,
                detune: nf(osc, "Detune", 0.08, -1.0, 1.0)?,
                num_strings: nu(osc, "NumStrings", 1.0, 1.0, 2.0)?,
                inharmonicity: nf(osc, "Inharmonicity", 0.0, 0.0, 1.0)?,
                harmonic_damp: nf(osc, "HarmonicDamp", 0.15, 0.0, 1.0)?,
                hf_bridge_loss: nf(osc, "HFBridgeLoss", 0.15, 0.0, 1.0)?,
                stereo: nf(osc, "Stereo", 0.35, 0.0, 1.0)?,
                sustained: flag(osc, "Sustained"),
                tune_semitones: 0.0,
            };
            let str_coarse = num(osc, "StringCoarseTune", 0.0)?;
            target_synth_osc(
                osc, span, slot, bypassed, group, extra, gen_spec, str_coarse,
            );
        }
        "BowedStringOscillatorModal" => {
            let gen_spec = ir::Generator::BowedModal {
                bow_force: nf(osc, "BowForce", 0.55, 0.02, 1.0)?,
                bow_velocity: nf(osc, "BowVelocity", 0.55, 0.02, 1.0)?,
                bow_position: nf(osc, "BowPosition", 0.14, 0.04, 0.48)?,
                bow_volume: nf(osc, "BowVolume", 0.35, 0.0, 1.0)?,
                bridge_volume: nf(osc, "BridgeVolume", 0.85, 0.0, 1.0)?,
                absorption: nf(osc, "Absorbtion", 0.2, 0.0, 1.0)?,
                air_absorption: nf(osc, "AirAbsorbtion", 0.2, 0.0, 1.0)?,
                decay: nf(osc, "Decay", 0.65, 0.0, 1.0)?,
                dynamic_friction: nf(osc, "DynamicFriction", 0.5, 0.05, 1.0)?,
                hysteresis: nf(osc, "Hysteresis", 0.25, 0.0, 0.95)?,
                inharmonicity: nf(osc, "Inharmonicity", 0.02, 0.0, 1.0)?,
                tension_mult: nf(osc, "TensionMult", 1.0, 0.25, 4.0)?,
                instrument: nu(osc, "Instrument", 0.0, 0.0, 3.0)?,
                stroke_freq: nf(osc, "StrokeFreq", 0.0, 0.0, 16.0)?,
                tune_semitones: 0.0,
            };
            target_synth_osc(osc, span, slot, bypassed, group, extra, gen_spec, 0.0);
        }
        "HarmonicResonatorsOscillator" => {
            const DEF_C: [f64; 6] = [0.0, 7.0, 12.0, 19.0, 24.0, 31.0];
            let (mut bc, mut bf, mut bg, mut bcp, mut be) = (
                [0.0f32; 6],
                [0.0f32; 6],
                [0.0f32; 6],
                [0.5f32; 6],
                [true; 6],
            );
            for idx in 0..6 {
                let k = idx + 1;
                if let Some(s) = bc.get_mut(idx) {
                    *s = nf(
                        osc,
                        &format!("BandCoarse{k}"),
                        DEF_C.get(idx).copied().unwrap_or(0.0),
                        -24.0,
                        48.0,
                    )?;
                }
                if let Some(s) = bf.get_mut(idx) {
                    *s = nf(osc, &format!("BandFine{k}"), 0.0, -100.0, 100.0)?;
                }
                if let Some(s) = bg.get_mut(idx) {
                    *s = nf(
                        osc,
                        &format!("BandGain{k}"),
                        0.7 / (k as f64).sqrt(),
                        0.0,
                        2.0,
                    )?;
                }
                if let Some(s) = bcp.get_mut(idx) {
                    *s = nf(osc, &format!("BandCoupling{k}"), 0.6, 0.0, 1.0)?;
                }
                if let Some(s) = be.get_mut(idx) {
                    *s = num(osc, &format!("BandEnable{k}"), 1.0)? != 0.0;
                }
            }
            let gen_spec = ir::Generator::HarmonicResonator {
                band_coarse: bc,
                band_fine: bf,
                band_gain: bg,
                band_coupling: bcp,
                band_enable: be,
                attack_time: nf(osc, "AttackTime", 0.008, 0.001, 2.0)?,
                decay_time: nf(osc, "DecayTime", num(osc, "Decay", 0.9)?, 0.03, 8.0)?,
                decay_scaling: nf(osc, "DecayScaling", 0.0, -1.0, 1.0)?,
                gain_noise: nf(osc, "GainNoise", 0.5, 0.0, 2.0)?,
                gain_transient: nf(osc, "GainTransient", 0.85, 0.0, 2.0)?,
                gain_texture: nf(osc, "GainTexture", 0.25, 0.0, 2.0)?,
                noise_cutoff: nf(osc, "NoiseCutoff", 4500.0, 120.0, 18_000.0)?,
                noise_on: num(osc, "NoiseOnOff", 1.0)? != 0.0,
                tone: nf(osc, "Tone", 0.65, 0.0, 1.0)?,
                tilt: nf(osc, "Tilt", 0.0, -1.0, 1.0)?,
                mix: nf(osc, "Mix", 0.85, 0.0, 1.0)?,
                width: nf(osc, "Width", 0.5, 0.0, 1.0)?,
                tune_semitones: 0.0,
            };
            target_synth_osc(osc, span, slot, bypassed, group, extra, gen_spec, 0.0);
        }
        "OmegaOscillator" => {
            let (sample, before) = opt_sample(tr, osc, placement, span, group, slot, bypassed)?;
            let gen_spec = ir::Generator::AdaptiveStretch {
                sample,
                sample_start: nf(osc, "SampleStart", 0.0, 0.0, 1.0)?,
                sample_start_ms: nf(osc, "SampleStartMillisecond", 0.0, 0.0, 60_000.0)?,
                window_ms: nf(osc, "AdaptiveWindowMillis", 32.0, 4.0, 200.0)?,
                tempo_mult: (num(osc, "TempoMultiplicator", 1.0)?
                    * num(osc, "FineTempoMultiplicator", 1.0)?)
                .clamp(0.1, 8.0) as f32,
                pitch_semitones: 0.0,
                transient_sens: nf(osc, "TransientSensitivity", 0.5, 0.0, 1.0)?,
                legato: flag(osc, "Legato"),
            };
            finish_sample_osc(
                osc, span, slot, bypassed, group, extra, sample, before, gen_spec,
            );
        }
        "SuperVPScrub" => {
            let (sample, before) = opt_sample(tr, osc, placement, span, group, slot, bypassed)?;
            let gen_spec = ir::Generator::SpectralScrub {
                sample,
                position: nf(osc, "Position", 0.0, 0.0, 1.0)?,
                direction: nf(osc, "Direction", 1.0, -1.0, 1.0)?,
                speed: nf(osc, "Speed", 0.0, 0.0, 4.0)?,
                pitch_semitones: 0.0,
                noise_mix: nf(osc, "NoiseMix", 0.2, 0.0, 1.0)?,
                sin_mix: nf(osc, "SinMix", 1.0, 0.0, 2.0)?,
                transient_mix: nf(osc, "TransientMix", 0.5, 0.0, 2.0)?,
                envelope_preserve: nf(osc, "EnvelopePreservation", 0.5, 0.0, 1.0)?,
                preserve_stereo: num(osc, "PreserveStereo", 1.0)? != 0.0,
                window_ms: nf(osc, "WindowSize", 40.0, 8.0, 200.0)?,
                window_overlap: nf(osc, "WindowOverlap", 0.5, 0.25, 0.9)?,
            };
            finish_sample_osc(
                osc, span, slot, bypassed, group, extra, sample, before, gen_spec,
            );
        }
        "TextureOscillator" => {
            let (sample, before) = opt_sample(tr, osc, placement, span, group, slot, bypassed)?;
            let gen_spec = ir::Generator::DualTexture {
                sample,
                gain1: nf(osc, "Gain1", 0.8, 0.0, 2.0)?,
                gain2: nf(osc, "Gain2", 0.6, 0.0, 2.0)?,
                pan1: nf(osc, "Pan1", -0.3, -1.0, 1.0)?,
                pan2: nf(osc, "Pan2", 0.3, -1.0, 1.0)?,
                pitch1: nf(osc, "Pitch1", 0.0, -24.0, 24.0)?,
                pitch2: nf(osc, "Pitch2", 0.0, -24.0, 24.0)?,
                highpass_hz: nf(osc, "Highpass", 20.0, 20.0, 18_000.0)?,
                lowpass_hz: nf(osc, "Lowpass", 20_000.0, 80.0, 22_000.0)?,
                bandpass_hz: nf(osc, "Bandpass", 1200.0, 60.0, 16_000.0)?,
                bandwidth: nf(osc, "Bandwidth", 1.5, 0.25, 12.0)?,
                bp_on: flag(osc, "BPOnOff"),
                peak_on: flag(osc, "PeakOnOff"),
                peak_freq_hz: nf(osc, "PeakFreq", 1000.0, 60.0, 16_000.0)?,
                peak_gain_db: nf(osc, "PeakGain", 0.0, -18.0, 18.0)?,
                peak_q: nf(osc, "PeakQ", 1.5, 0.3, 12.0)?,
                mix: nf(osc, "Mix", 1.0, 0.0, 1.0)?,
                width: nf(osc, "Width", 1.0, 0.0, 1.0)?,
                sample_start: nf(osc, "SampleStart", 0.0, 0.0, 1.0)?,
                random_start: nf(osc, "RandomStartDepth", 0.0, 0.0, 1.0)?,
                legato: flag(osc, "Legato"),
                tune_semitones: 0.0,
            };
            finish_sample_osc(
                osc, span, slot, bypassed, group, extra, sample, before, gen_spec,
            );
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

fn nf(osc: Node, k: &str, def: f64, lo: f64, hi: f64) -> Result<f32, String> {
    Ok(num(osc, k, def)?.clamp(lo, hi) as f32)
}

fn nu(osc: Node, k: &str, def: f64, lo: f64, hi: f64) -> Result<u8, String> {
    Ok(num(osc, k, def)?.round().clamp(lo, hi) as u8)
}

fn opt_sample<L: Library>(
    tr: &mut Translator<'_, '_, L>,
    osc: Node,
    placement: Option<Node>,
    span: &Span,
    group: &mut ir::Group,
    slot: u16,
    bypassed: bool,
) -> Result<(Option<usize>, usize), String> {
    let before = group.zones.len();
    if osc.attribute("SamplePath").is_some_and(|p| !p.is_empty()) {
        tr.player(osc, placement, span, group, slot, bypassed)?;
        Ok((group.zones.get(before).map(|z| z.sample), before))
    } else {
        Ok((None, before))
    }
}

#[expect(clippy::too_many_arguments)]
fn finish_sample_osc(
    osc: Node,
    span: &Span,
    slot: u16,
    bypassed: bool,
    group: &mut ir::Group,
    extra: &mut Vec<ir::Group>,
    sample: Option<usize>,
    before: usize,
    generator: ir::Generator,
) {
    if sample.is_some() {
        if before == 0 && group.generator.is_none() {
            group.generator = Some(generator);
            apply_note_tracking(osc, group);
        } else {
            let mut g = clone_shell(group);
            g.generator = Some(generator);
            g.zones.extend(group.zones.drain(before..));
            apply_note_tracking(osc, &mut g);
            extra.push(g);
        }
    } else {
        target_synth_osc(osc, span, slot, bypassed, group, extra, generator, 0.0);
    }
}
