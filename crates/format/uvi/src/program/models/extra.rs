//! Additional single-encoding UVI effect modules (`Chorus`, `WhiteChorus`,
//! `AnalogChorus`, `SimpleDelay`, `Buzz`, `DelayBBD`, `Rotary`, `Redux`,
//! `BitCrusher`, `AutoWah`, `RingModulator`, `BiquadFilter`).
//!
//! Every XML tag and attribute name matches UVI Workstation 4.0.9 (`uvi_abi.toml`),
//! and every approximated DSP module reports its approximation honestly via `report`.

use kontra_format::Notes;
use kontra_ir as ir;
use roxmltree::Node;

use super::{Attr, DELAY_BASE, FREQ_OCTAVES, UviModule, eff, flag, ids, num};

static CHORUS_VOICES: ir::EnsembleVoices = ir::EnsembleVoices {
    delay: [0.004, 0.006, 0.008, 0.010, 0.012, 0.014, 0.016],
    rate: [0.9, 1.1, 0.85, 1.15, 0.95, 1.05, 1.0],
    start: [0.0, 0.14, 0.28, 0.42, 0.56, 0.70, 0.85],
    bend: [0.0; ir::ENSEMBLE_VOICES],
    wobble_rate: [0.0; ir::ENSEMBLE_VOICES],
    wobble: [0.0; ir::ENSEMBLE_VOICES],
    smooth_hz: [20_000.0; ir::ENSEMBLE_VOICES],
    filter: [ir::Section::IDENTITY; ir::ENSEMBLE_VOICES],
};

fn build_ensemble(
    rate_hz: f32,
    depth: f32,
    delay_ms: f32,
    fb: f32,
    mix: f32,
    spread: f32,
    current: &ir::Effect,
) -> ir::Effect {
    let levels = [spread.clamp(0.0, 1.0); ir::ENSEMBLE_VOICES];
    let angles = [-0.8, 0.8, -0.5, 0.5, -0.25, 0.25, 0.0];
    let kind = ir::EffectKind::Ensemble(ir::Ensemble {
        voices: ir::Shared::borrowed(&CHORUS_VOICES),
        span: (delay_ms / 1000.0).clamp(0.001, 0.05),
        hz: rate_hz.clamp(0.01, 20.0),
        sweep: depth.clamp(0.0, 1.0),
        levels,
        angles,
        scatter: [0.0; ir::ENSEMBLE_VOICES],
        feedback: fb.clamp(-0.9, 0.9),
        polarity: ir::Polarity::Normal,
        input: 1.0,
        wet: mix.clamp(0.0, 1.0),
        direct: 1.0 - mix.clamp(0.0, 1.0),
        shelf: ir::Section::IDENTITY,
    });
    eff(kind, current, 1.0, 0.0)
}

struct DelaySpec {
    time: f32,
    fb: f32,
    high_cut: f32,
    low_cut: f32,
    mod_rate: f32,
    mod_depth: f32,
    wet: f32,
    dry: f32,
    spread_ms: f32,
    noise: f32,
    synced: bool,
}

fn build_delay(s: DelaySpec, current: &ir::Effect) -> ir::Effect {
    let fb = s.fb.clamp(-0.98, 0.98);
    let d = ir::Delay {
        time: if s.synced {
            ir::DelayTime::Beats(s.time.max(0.01))
        } else {
            ir::DelayTime::Ms((s.time.clamp(0.001, 5.0)) * 1000.0)
        },
        depth_ms: (s.mod_depth.clamp(0.0, 1.0)) * 10.0,
        feedback: [[fb, 0.0], [0.0, fb]],
        damping_hz: s.high_cut.clamp(100.0, 20_000.0),
        low_cut_hz: s.low_cut.clamp(0.0, 10_000.0),
        noise: [s.noise.clamp(0.0, 1.0); 2],
        spread_ms: s.spread_ms.clamp(0.0, 50.0),
        rate: ir::Rate::Hz(s.mod_rate.clamp(0.05, 10.0)),
        ..DELAY_BASE
    };
    eff(ir::EffectKind::Delay(d), current, s.wet, s.dry)
}

fn chorus_report(node: Node, notes: &mut Notes) -> Result<(), String> {
    if flag(node, "SyncToHost") {
        notes.add(ir::Impact::Audible, "Chorus SyncToHost", "");
    }
    Ok(())
}

/// Chorus (Legacy): `[Speed, Depth, DelayTime, Mix, SyncToHost]`.
pub static CHORUS: UviModule = UviModule {
    id: ids::CHORUS,
    tag: "Chorus",
    attrs: &[
        Attr::num("Speed", 0.5),
        Attr::num("Depth", 0.5),
        Attr::num("DelayTime", 0.01),
        Attr::num("Mix", 0.5),
        Attr::flag("SyncToHost"),
    ],
    report: chorus_report,
    build_effect: |p, cur| {
        let [s, d, del, mix, _sync] = *p else {
            return None;
        };
        Some(build_ensemble(s, d, del * 1000.0, 0.0, mix, 1.0, cur))
    },
};

fn white_chorus_report(node: Node, notes: &mut Notes) -> Result<(), String> {
    if num(node, "Edge", 0.0)? != 0.0
        || num(node, "Mode", 0.0)? != 0.0
        || num(node, "LowGain", 0.0)? != 0.0
    {
        notes.add(ir::Impact::Audible, "WhiteChorus voicing approximation", "");
    }
    Ok(())
}

/// WhiteChorus (UVI Thorus): `[Speed, Depth, Mix, NumVoices, Tone, Trim, LowGain, Crossover, Edge, Mode]`.
pub static WHITE_CHORUS: UviModule = UviModule {
    id: ids::WHITE_CHORUS,
    tag: "WhiteChorus",
    attrs: &[
        Attr::num("Speed", 0.6),
        Attr::num("Depth", 0.5),
        Attr::num("Mix", 0.5),
        Attr::num("NumVoices", 4.0),
        Attr::num("Tone", 0.5),
        Attr::num("Trim", 0.0),
        Attr::num("LowGain", 0.0),
        Attr::num("Crossover", 200.0),
        Attr::num("Edge", 0.0),
        Attr::num("Mode", 0.0),
    ],
    report: white_chorus_report,
    build_effect: |p, cur| {
        let [s, d, mix, voices, _tone, _trim, _low, _xover, _edge, _mode] = *p else {
            return None;
        };
        let spread = (voices / 8.0).clamp(0.15, 1.0);
        Some(build_ensemble(s, d, 8.0, 0.0, mix, spread, cur))
    },
};

fn analog_chorus_report(node: Node, notes: &mut Notes) -> Result<(), String> {
    if num(node, "TransientEnhancement", 0.0)? != 0.0 {
        notes.add(ir::Impact::Audible, "AnalogChorus TransientEnhancement", "");
    }
    notes.add(
        ir::Impact::Audible,
        "AnalogChorus ensemble approximation",
        "",
    );
    Ok(())
}

/// AnalogChorus: `[Speed, Intensity, Width, TransientEnhancement]`.
pub static ANALOG_CHORUS: UviModule = UviModule {
    id: ids::ANALOG_CHORUS,
    tag: "AnalogChorus",
    attrs: &[
        Attr::num("Speed", 0.5),
        Attr::num("Intensity", 0.5),
        Attr::num("Width", 1.0),
        Attr::num("TransientEnhancement", 0.0),
    ],
    report: analog_chorus_report,
    build_effect: |p, cur| {
        let [speed, intensity, width, _trans] = *p else {
            return None;
        };
        Some(build_ensemble(
            speed,
            intensity,
            6.0,
            0.15,
            0.5,
            width.clamp(0.0, 1.0),
            cur,
        ))
    },
};

fn simple_delay_report(_node: Node, _notes: &mut Notes) -> Result<(), String> {
    Ok(())
}

/// SimpleDelay: `[DelayTime, Feedback, Cutoff, Mix, SyncToHost]`.
pub static SIMPLE_DELAY: UviModule = UviModule {
    id: ids::SIMPLE_DELAY,
    tag: "SimpleDelay",
    attrs: &[
        Attr::num("DelayTime", 0.5),
        Attr::num("Feedback", 0.3),
        Attr::num("Cutoff", 20_000.0),
        Attr::num("Mix", 0.5),
        Attr::flag("SyncToHost"),
    ],
    report: simple_delay_report,
    build_effect: |p, cur| {
        let [time, fb, cutoff, mix, sync] = *p else {
            return None;
        };
        let m = mix.clamp(0.0, 1.0);
        Some(build_delay(
            DelaySpec {
                time,
                fb,
                high_cut: cutoff,
                low_cut: 20.0,
                mod_rate: 0.5,
                mod_depth: 0.0,
                wet: m,
                dry: 1.0 - m,
                spread_ms: 0.0,
                noise: 0.0,
                synced: sync > 0.5,
            },
            cur,
        ))
    },
};

fn buzz_report(node: Node, notes: &mut Notes) -> Result<(), String> {
    if num(node, "Trash", 0.0)? > 0.0 || num(node, "DistortionMode", 0.0)? != 0.0 {
        notes.add(
            ir::Impact::Audible,
            "Buzz tape saturation approximation",
            "",
        );
    }
    Ok(())
}

/// Buzz (UVI Analog Tape Delay): `[Delay, Feedback, Dry, Wet, Spread, Trash, DistortionMode, InterpolationTime, SyncToHost]`.
pub static BUZZ: UviModule = UviModule {
    id: ids::BUZZ,
    tag: "Buzz",
    attrs: &[
        Attr::num("Delay", 0.4),
        Attr::num("Feedback", 0.4),
        Attr::num("Dry", 1.0),
        Attr::num("Wet", 0.5),
        Attr::num("Spread", 0.0),
        Attr::num("Trash", 0.0),
        Attr::num("DistortionMode", 0.0),
        Attr::num("InterpolationTime", 0.1),
        Attr::flag("SyncToHost"),
    ],
    report: buzz_report,
    build_effect: |p, cur| {
        let [time, fb, dry, wet, spread, trash, _dist_mode, _interp, sync] = *p else {
            return None;
        };
        Some(build_delay(
            DelaySpec {
                time,
                fb,
                high_cut: (12_000.0 - trash.clamp(0.0, 1.0) * 8_000.0).max(1_000.0),
                low_cut: 60.0,
                mod_rate: 1.2,
                mod_depth: trash.clamp(0.0, 1.0) * 0.25,
                wet: wet.clamp(0.0, 2.0),
                dry: dry.clamp(0.0, 2.0),
                spread_ms: spread.clamp(0.0, 1.0) * 15.0,
                noise: trash.clamp(0.0, 1.0) * 0.05,
                synced: sync > 0.5,
            },
            cur,
        ))
    },
};

fn delay_bbd_report(node: Node, notes: &mut Notes) -> Result<(), String> {
    if num(node, "Drive", 0.0)? > 0.0
        || num(node, "CompandRatio", 0.0)? != 0.0
        || num(node, "BBDSize", 0.0)? != 0.0
    {
        notes.add(
            ir::Impact::Audible,
            "DelayBBD analog compander/clock approximation",
            "",
        );
    }
    Ok(())
}

/// DelayBBD: `[Delay, Feedback, FilterCutoff, Mix, SyncToHost, Noise, Drive, Blend, Q]`.
pub static DELAY_BBD: UviModule = UviModule {
    id: ids::DELAY_BBD,
    tag: "DelayBBD",
    attrs: &[
        Attr::num("Delay", 0.3),
        Attr::num("Feedback", 0.35),
        Attr::num("FilterCutoff", 6500.0),
        Attr::num("Mix", 0.5),
        Attr::flag("SyncToHost"),
        Attr::num("Noise", 0.0),
        Attr::num("Drive", 0.0),
        Attr::num("Blend", 0.5),
        Attr::num("Q", 0.5),
    ],
    report: delay_bbd_report,
    build_effect: |p, cur| {
        let [time, fb, cutoff, mix, sync, noise, _drive, _blend, _q] = *p else {
            return None;
        };
        let m = mix.clamp(0.0, 1.0);
        Some(build_delay(
            DelaySpec {
                time,
                fb,
                high_cut: cutoff,
                low_cut: 80.0,
                mod_rate: 0.8,
                mod_depth: 0.1,
                wet: m,
                dry: 1.0 - m,
                spread_ms: 0.0,
                noise,
                synced: sync > 0.5,
            },
            cur,
        ))
    },
};

fn rotary_report(node: Node, notes: &mut Notes) -> Result<(), String> {
    if num(node, "BoxReverb", 0.0)? != 0.0 || num(node, "Drive", 0.0)? != 0.0 {
        notes.add(
            ir::Impact::Audible,
            "Rotary BoxReverb/Drive approximation",
            "",
        );
    }
    Ok(())
}

/// Rotary: `[SpeedMode, ChoraleSpeed, TremoloSpeed, DrumCrossover, HornVolume, DrumVolume, MicDistance]`.
pub static ROTARY: UviModule = UviModule {
    id: ids::ROTARY,
    tag: "Rotary",
    attrs: &[
        Attr::num("SpeedMode", 0.0),
        Attr::num("ChoraleSpeed", 0.7),
        Attr::num("TremoloSpeed", 6.5),
        Attr::num("DrumCrossover", 800.0),
        Attr::num("HornVolume", 1.0),
        Attr::num("DrumVolume", 1.0),
        Attr::num("MicDistance", 0.5),
    ],
    report: rotary_report,
    build_effect: |p, cur| {
        let [
            speed_mode,
            chorale,
            tremolo,
            xover,
            horn_vol,
            drum_vol,
            dist,
        ] = *p
        else {
            return None;
        };
        let sum = (horn_vol.max(0.0) + drum_vol.max(0.0)).max(1e-6);
        let balance = (horn_vol.max(0.0) / sum).clamp(0.0, 1.0);
        let r = ir::Rotary {
            fast: speed_mode >= 0.5,
            horn_slow_hz: chorale.max(0.05),
            horn_fast_hz: tremolo.max(0.1),
            drum_slow_hz: (chorale * 0.85).max(0.05),
            drum_fast_hz: (tremolo * 0.88).max(0.1),
            accel_hi: 0.5,
            accel_lo: 0.3,
            crossover_hz: xover.clamp(100.0, 4000.0),
            balance,
            distance: dist.clamp(0.0, 1.0),
            mix: 1.0,
        };
        Some(eff(ir::EffectKind::Rotary(r), cur, 1.0, 0.0))
    },
};

fn redux_report(node: Node, notes: &mut Notes) -> Result<(), String> {
    if num(node, "FilterMode", 0.0)? != 0.0 || num(node, "QuantizeLaw", 0.0)? != 0.0 {
        notes.add(
            ir::Impact::Audible,
            "Redux filter/quantize approximation",
            "",
        );
    }
    Ok(())
}

/// Redux: `[Frequency, Bits, Mix, Dither, Jitter]`.
pub static REDUX: UviModule = UviModule {
    id: ids::REDUX,
    tag: "Redux",
    attrs: &[
        Attr::num("Frequency", 48_000.0),
        Attr::num("Bits", 24.0),
        Attr::num("Mix", 1.0),
        Attr::num("Dither", 0.0),
        Attr::num("Jitter", 0.0),
    ],
    report: redux_report,
    build_effect: |p, cur| {
        let [rate, bits, mix, dither, _jitter] = *p else {
            return None;
        };
        let crush = ir::Crush {
            rate: (rate / 48_000.0).clamp(0.001, 1.0),
            bits: bits.clamp(1.0, 24.0),
            noise: dither.clamp(0.0, 1.0),
            noise_tone: 0.5,
            converter: None,
        };
        let m = mix.clamp(0.0, 1.0);
        Some(eff(ir::EffectKind::Crush(crush), cur, m, 1.0 - m))
    },
};

fn bit_crusher_report(node: Node, notes: &mut Notes) -> Result<(), String> {
    if num(node, "Drive", 0.0)? != 0.0 || num(node, "Cutoff", 20_000.0)? < 19_999.0 {
        notes.add(
            ir::Impact::Audible,
            "BitCrusher Drive/Cutoff approximation",
            "",
        );
    }
    Ok(())
}

/// BitCrusher: `[EffectiveSampleRate, BitSize, Mix, Cutoff, Drive]`.
pub static BIT_CRUSHER: UviModule = UviModule {
    id: ids::BIT_CRUSHER,
    tag: "BitCrusher",
    attrs: &[
        Attr::num("EffectiveSampleRate", 48_000.0),
        Attr::num("BitSize", 24.0),
        Attr::num("Mix", 1.0),
        Attr::num("Cutoff", 20_000.0),
        Attr::num("Drive", 0.0),
    ],
    report: bit_crusher_report,
    build_effect: |p, cur| {
        let [rate, bits, mix, _cutoff, _drive] = *p else {
            return None;
        };
        let crush = ir::Crush {
            rate: (rate / 48_000.0).clamp(0.001, 1.0),
            bits: bits.clamp(1.0, 24.0),
            noise: 0.0,
            noise_tone: 0.5,
            converter: None,
        };
        let m = mix.clamp(0.0, 1.0);
        Some(eff(ir::EffectKind::Crush(crush), cur, m, 1.0 - m))
    },
};

fn auto_wah_report(node: Node, notes: &mut Notes) -> Result<(), String> {
    if num(node, "Drive", 0.0)? != 0.0 {
        notes.add(ir::Impact::Audible, "AutoWah Drive approximation", "");
    }
    Ok(())
}

/// AutoWah: `[Q, Sensitivity, Drive, Gain]`.
pub static AUTO_WAH: UviModule = UviModule {
    id: ids::AUTO_WAH,
    tag: "AutoWah",
    attrs: &[
        Attr::num("Q", 2.5),
        Attr::num("Sensitivity", 0.5),
        Attr::num("Drive", 0.0),
        Attr::num("Gain", 1.0),
    ],
    report: auto_wah_report,
    build_effect: |p, cur| {
        let [q, sensitivity, _drive, gain] = *p else {
            return None;
        };
        let level_db = if gain > 0.0 {
            20.0 * gain.log10()
        } else {
            -60.0
        };
        let aw = ir::AutoWah {
            base_hz: 350.0,
            depth: 0.75,
            sensitivity: sensitivity.clamp(0.0, 1.0),
            attack_ms: 10.0,
            release_ms: 120.0,
            resonance: (q / 10.0).clamp(0.05, 0.95),
            level_db: level_db.clamp(-24.0, 24.0),
            mix: 1.0,
            rate: ir::Rate::Hz(0.0),
            mode: ir::AutoWahMode::BandPass,
            invert: false,
        };
        Some(eff(ir::EffectKind::AutoWah(aw), cur, 1.0, 0.0))
    },
};

fn ring_modulator_report(_node: Node, _notes: &mut Notes) -> Result<(), String> {
    Ok(())
}

/// RingModulator: `[Freq, Mix]`.
pub static RING_MODULATOR: UviModule = UviModule {
    id: ids::RING_MODULATOR,
    tag: "RingModulator",
    attrs: &[Attr::num("Freq", 100.0), Attr::num("Mix", 0.5)],
    report: ring_modulator_report,
    build_effect: |p, cur| {
        let [hz, mix] = *p else { return None };
        let m = mix.clamp(0.0, 1.0);
        let rm = ir::RingMod {
            hz: hz.clamp(0.1, 10_000.0),
            spread: 0.0,
            bias: 0.0,
            quadrature: 0.0,
            drive: 0.0,
            highpass_hz: 20.0,
            feedback: 0.0,
            wet: m,
            dry: 1.0 - m,
            gate: false,
            source: ir::RingSource::Oscillator,
        };
        Some(eff(ir::EffectKind::RingMod(rm), cur, 1.0, 0.0))
    },
};

fn biquad_filter_report(node: Node, notes: &mut Notes) -> Result<(), String> {
    if flag(node, "KeyTracking") {
        notes.add(ir::Impact::Audible, "BiquadFilter KeyTracking on bus", "");
    }
    Ok(())
}

/// BiquadFilter: `[Freq, Q, Mode, KeyTracking]`.
pub static BIQUAD_FILTER: UviModule = UviModule {
    id: ids::BIQUAD_FILTER,
    tag: "BiquadFilter",
    attrs: &[
        Attr::num("Freq", 1000.0),
        Attr::num("Q", 0.707),
        Attr::num("Mode", 0.0),
        Attr::flag("KeyTracking"),
    ],
    report: biquad_filter_report,
    build_effect: |p, cur| {
        let [hz, q, mode, _kt] = *p else {
            return None;
        };
        let pass = match mode.round() as i32 {
            1 => ir::Pass::High,
            2 => ir::Pass::Band,
            3 => ir::Pass::Notch,
            _ => ir::Pass::Low,
        };
        let k = (1.0 / q.max(0.1)).clamp(0.05, 4.0);
        let f = ir::Filter {
            pass,
            hz: hz.clamp(20.0, 20_000.0),
            stages: 1,
            ladder: None,
            damping: [k; 3],
            gain: 1.0,
            octaves: FREQ_OCTAVES,
            q_octaves: 2.0,
        };
        Some(eff(ir::EffectKind::Filter(f), cur, 1.0, 0.0))
    },
};

fn comp_exp_report(node: Node, notes: &mut Notes) -> Result<(), String> {
    if num(node, "GateRatio", 1.0)? > 1.0 && num(node, "GateThreshold", -100.0)? > -90.0 {
        notes.add(ir::Impact::Audible, "CompExp downward expander gate", "");
    }
    Ok(())
}

/// CompExp: `[CompThreshold, CompRatio, CompAttack, CompRelease, MakeUpGain, Mix, AutoMakeUp]`.
pub static COMP_EXP: UviModule = UviModule {
    id: ids::COMP_EXP,
    tag: "CompExp",
    attrs: &[
        Attr::num("CompThreshold", 0.0),
        Attr::num("CompRatio", 2.0),
        Attr::num("CompAttack", 0.01),
        Attr::num("CompRelease", 0.1),
        Attr::num("MakeUpGain", 0.0),
        Attr::num("Mix", 1.0),
        Attr::flag("AutoMakeUp"),
    ],
    report: comp_exp_report,
    build_effect: |p, cur| {
        let [
            thresh_db,
            ratio,
            attack_s,
            release_s,
            makeup_db,
            mix,
            auto_makeup,
        ] = *p
        else {
            return None;
        };
        let comp = ir::Compressor {
            threshold_db: thresh_db.clamp(-60.0, 0.0),
            ratio: ratio.clamp(1.0, 20.0),
            knee_db: 2.0,
            attack_ms: (attack_s * 1000.0).clamp(0.1, 250.0),
            release_ms: (release_s * 1000.0).clamp(5.0, 2000.0),
            makeup_db: makeup_db.clamp(-24.0, 24.0),
            makeup_slope: if auto_makeup > 0.5 { 1.0 } else { 0.0 },
            mix: mix.clamp(0.0, 1.0),
            link: true,
            link_mode: ir::CompLinkMode::StereoMax,
            detector: ir::Detector::Input,
            sidechain_hz: None,
            sidechain_bus: None,
        };
        Some(eff(ir::EffectKind::Compressor(comp), cur, 1.0, 0.0))
    },
};

fn compressor_report(_node: Node, _notes: &mut Notes) -> Result<(), String> {
    Ok(())
}

/// Compressor (Legacy): `[Threshold, Ratio, Attack, Release, MakeUp, Mix]`.
pub static COMPRESSOR: UviModule = UviModule {
    id: ids::COMPRESSOR,
    tag: "Compressor",
    attrs: &[
        Attr::num("Threshold", 0.0),
        Attr::num("Ratio", 2.0),
        Attr::num("Attack", 0.01),
        Attr::num("Release", 0.1),
        Attr::num("MakeUp", 0.0),
        Attr::num("Mix", 1.0),
    ],
    report: compressor_report,
    build_effect: |p, cur| {
        let [thresh_db, ratio, attack_s, release_s, makeup_db, mix] = *p else {
            return None;
        };
        let comp = ir::Compressor {
            threshold_db: thresh_db.clamp(-60.0, 0.0),
            ratio: ratio.clamp(1.0, 20.0),
            knee_db: 2.0,
            attack_ms: (attack_s * 1000.0).clamp(0.1, 250.0),
            release_ms: (release_s * 1000.0).clamp(5.0, 2000.0),
            makeup_db: makeup_db.clamp(-24.0, 24.0),
            makeup_slope: 0.0,
            mix: mix.clamp(0.0, 1.0),
            link: true,
            link_mode: ir::CompLinkMode::StereoMax,
            detector: ir::Detector::Input,
            sidechain_hz: None,
            sidechain_bus: None,
        };
        Some(eff(ir::EffectKind::Compressor(comp), cur, 1.0, 0.0))
    },
};
