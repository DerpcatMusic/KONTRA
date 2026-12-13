//! Kontakt's legacy Delay (0x10), Chorus (0x11), Flanger (0x12) and Phaser
//! (0x14) onto `ir::Delay` and `ir::Phaser`. Saved fields in file order
//! (v2 sampler-kontakt effects/timemod.rs `read`, versions 0x50 and 0x51);
//! laws from the Kontakt 8 setters and audio (docs/re/engine/k-delays.md).
//! Kontakt counts its swings and one-pole coefficients in frames; they are
//! given here at 48 kHz.

use kontra_ir as ir;

const SYNC: f32 = 1e-9;
const RATE: f32 = 48_000.0;
const DELAY_LOOP: f32 = 0.98;
const DELAY_DAMPING: f32 = 0.7;
const CHORUS_SMOOTHING: f32 = 0.95;
const FLANGER_LOOP: f32 = 0.95;
const PHASER_LOOP: f32 = 0.85;
const QUARTER: f32 = 0.25;

/// The record's effect, `None` when a field is missing or out of range.
pub fn legacy(module: u16, version: u16, public: &[u8]) -> Option<ir::EffectKind> {
    if !matches!(version, 0x50 | 0x51) {
        return None;
    }
    Some(match module {
        0x10 => {
            let [time, feedback, pan, damping, unit] = saved(version, public)?;
            ir::EffectKind::Delay(delay(time, feedback, pan, damping, unit))
        }
        0x11 => (CHORUS.build)(&saved::<4>(version, public)?)?,
        0x12 => (FLANGER.build)(&saved::<6>(version, public)?)?,
        0x14 => {
            let [depth, feedback, speed, phase, unit] = saved(version, public)?;
            ir::EffectKind::Phaser(phaser(depth, feedback, speed, phase, unit))
        }
        _ => return None,
    })
}

/// The first `N` saved floats: the legacy Delay's time, feedback, pan, damping and unit;
/// the Chorus's and Flanger's knobs in [`CHORUS`] and [`FLANGER`] order.
pub fn saved<const N: usize>(version: u16, public: &[u8]) -> Option<[f32; N]> {
    matches!(version, 0x50 | 0x51)
        .then(|| crate::module::Cursor::new(public).f32_array())
        .flatten()
}

/// The LFO speed: Hz (0..=8 Hz, matching legacy Chorus/Flanger/Phaser), or
/// synced, `unit·max(speed, 1)` beats per cycle (getter [ref]).
fn rate(speed: f32, unit: f32) -> ir::Rate {
    if unit > SYNC {
        ir::Rate::Beats(unit * speed.max(1.0))
    } else {
        ir::Rate::Hz(speed.clamp(0.0, 8.0))
    }
}

/// Resolves a live module's `(speed, unit_code)` into beats or Hz.
fn synced_mod_unit(unit_code: f32) -> f32 {
    crate::module::sync_beats(unit_code.round() as i32).unwrap_or(-1.0)
}

/// The corner of a one-pole `y += (x − y)·c` at 48 kHz.
fn corner(c: f32) -> f32 {
    if c >= 1.0 {
        f32::INFINITY
    } else {
        -(1.0 - c.max(0.0)).ln() * RATE / std::f32::consts::TAU
    }
}

/// Shared baseline for legacy Delay / Chorus / Flanger `ir::Delay` records.
fn base_delay(time: ir::DelayTime, rate: ir::Rate, phase: f32) -> ir::Delay {
    ir::Delay {
        direct: 0.0,
        time,
        depth_ms: 0.0,
        second_head: false,
        input: ir::IDENTITY,
        feedback: [[0.0; 2]; 2],
        output: ir::IDENTITY,
        damping_hz: f32::INFINITY,
        low_cut_hz: 0.0,
        steep_low_cut: false,
        body: std::borrow::Cow::Borrowed(&[]),
        triangle_s: None,
        shape: std::borrow::Cow::Borrowed(&[]),
        noise: [0.0; 2],
        high_shelf: None,
        spread_ms: 0.0,
        rate,
        phase,
    }
}

/// Legacy Delay: time ms (synced: a note count times the unit, at least one),
/// feedback, pan, damping.
pub fn delay(time: f32, feedback: f32, pan: f32, damping: f32, unit: f32) -> ir::Delay {
    let [feedback, pan, damping] = [feedback, pan, damping].map(|x| x.clamp(0.0, 1.0));
    let g = DELAY_LOOP * feedback;
    let time = if unit > SYNC {
        ir::DelayTime::Beats(unit * time.max(1.0))
    } else {
        ir::DelayTime::Ms(time.clamp(0.0, 5800.0))
    };
    ir::Delay {
        input: [[g, 0.0], [0.0, (1.0 - pan) * g]],
        feedback: [[1.0 - pan, pan], [pan, 1.0 - pan]].map(|row| row.map(|x| x * g)),
        damping_hz: corner(1.0 - DELAY_DAMPING * damping),
        ..base_delay(time, ir::Rate::Hz(0.0), 0.0)
    }
}

/// Legacy Delay (`$EFFECT_TYPE_DELAY`, `0x10`): time (0..1), feedback, pan, damping, and time unit.
const DELAY_MS_LAW: [(f32, f32, f32); 2] = [(0.0, 5.0, 6.027), (1.0, 2900.0, 0.0)];

fn delay_ms_from_unit(x: f32) -> f32 {
    ir::Law::Breakpoints(DELAY_MS_LAW.into()).eval(x.clamp(0.0, 1.0))
}

fn delay_unit_from_ms(ms: f32) -> f32 {
    ir::Law::Breakpoints(DELAY_MS_LAW.into()).invert(ms.clamp(5.0, 2900.0))
}

/// Legacy Delay (`0x10`, `$EFFECT_TYPE_DELAY` = 18) with live `$ENGINE_PAR_DL_TIME_UNIT` sync.
pub static DELAY: crate::module::Module = crate::module::Module {
    id: crate::module::ids::LEGACY_DELAY,
    module_id: 0x10,
    versions: (0x50, 0x51),
    name: "Delay (legacy)",
    script_type: 18,
    mix: crate::module::MixMode::WetDry,
    knobs: &[
        ir::SlotKnob::DelayTime,
        ir::SlotKnob::DelayFeedback,
        ir::SlotKnob::DelayPan,
        ir::SlotKnob::DelayDamping,
        ir::SlotKnob::Knob(4),
    ],
    build: |p| {
        let &[time_x, feedback, pan, damping, unit_code] = p else {
            return None;
        };
        let (time, unit) = match crate::module::sync_beats(unit_code.round() as i32) {
            Some(b) => ((1.0 + 15.0 * time_x.clamp(0.0, 1.0)).round().max(1.0), b),
            None => (delay_ms_from_unit(time_x), -1.0),
        };
        Some(ir::EffectKind::Delay(delay(
            time, feedback, pan, damping, unit,
        )))
    },
};

/// Knob model for a saved legacy Delay (`0x10`) record.
#[must_use]
pub fn delay_model([time, feedback, pan, damping, unit]: [f32; 5]) -> ir::KnobModel {
    let (time_x, unit_code) = if unit > SYNC {
        (
            ((time.max(1.0) - 1.0) / 15.0).clamp(0.0, 1.0),
            crate::module::sync_unit(unit) as f32,
        )
    } else {
        (delay_unit_from_ms(time), 0.0)
    };
    DELAY.knob_model(&[time_x, feedback, pan, damping, unit_code])
}

fn saved_unit_code(unit: f32) -> f32 {
    if unit > SYNC {
        crate::module::sync_unit(unit) as f32
    } else {
        0.0
    }
}

/// The legacy Chorus (`$EFFECT_TYPE_CHORUS`): depth, speed, phase and sync unit.
pub static CHORUS: crate::module::Module = crate::module::Module {
    id: crate::module::ids::LEGACY_CHORUS,
    module_id: 0x11,
    versions: (0x50, 0x51),
    name: "Chorus (legacy)",
    script_type: 16,
    mix: crate::module::MixMode::WetDry,
    knobs: crate::module::KNOBS.split_at(4).0,
    build: |p| {
        let [depth, speed, phase, u] = p.try_into().ok()?;
        Some(ir::EffectKind::Delay(chorus(
            depth,
            speed,
            phase,
            synced_mod_unit(u),
        )))
    },
};

/// Knob model for a saved legacy Chorus (`0x11`) record.
#[must_use]
pub fn chorus_model([depth, speed, phase, unit]: [f32; 4]) -> ir::KnobModel {
    CHORUS.knob_model(&[depth, speed, phase, saved_unit_code(unit)])
}

/// The legacy Flanger (`$EFFECT_TYPE_FLANGER`): depth, feedback, speed, phase, colour and sync unit.
pub static FLANGER: crate::module::Module = crate::module::Module {
    id: crate::module::ids::LEGACY_FLANGER,
    module_id: 0x12,
    versions: (0x50, 0x51),
    name: "Flanger (legacy)",
    script_type: 15,
    mix: crate::module::MixMode::WetDry,
    knobs: crate::module::KNOBS.split_at(6).0,
    build: |p| {
        let [depth, fb, speed, phase, colour, u] = p.try_into().ok()?;
        Some(ir::EffectKind::Delay(flanger(
            depth,
            fb,
            speed,
            phase,
            colour,
            synced_mod_unit(u),
        )))
    },
};

/// Knob model for a saved legacy Flanger (`0x12`) record.
#[must_use]
pub fn flanger_model([depth, fb, speed, phase, colour, unit]: [f32; 6]) -> ir::KnobModel {
    FLANGER.knob_model(&[depth, fb, speed, phase, colour, saved_unit_code(unit)])
}

/// The legacy Phaser (`$EFFECT_TYPE_PHASER`): depth, feedback, speed, phase and sync unit.
pub static PHASER: crate::module::Module = crate::module::Module {
    id: crate::module::ids::LEGACY_PHASER,
    module_id: 0x14,
    versions: (0x50, 0x51),
    name: "Phaser (legacy)",
    script_type: 14,
    mix: crate::module::MixMode::WetDry,
    knobs: crate::module::KNOBS.split_at(5).0,
    build: |p| {
        let [depth, fb, speed, phase, u] = p.try_into().ok()?;
        Some(ir::EffectKind::Phaser(phaser(
            depth,
            fb,
            speed,
            phase,
            synced_mod_unit(u),
        )))
    },
};

/// Knob model for a saved legacy Phaser (`0x14`) record.
#[must_use]
pub fn phaser_model([depth, fb, speed, phase, unit]: [f32; 5]) -> ir::KnobModel {
    PHASER.knob_model(&[depth, fb, speed, phase, saved_unit_code(unit)])
}

/// The KSP names of [`CHORUS`]'s, [`FLANGER`]'s and [`PHASER`]'s knobs (including sync units).
pub fn rows() -> [(&'static str, ir::KnobTarget, ir::Law); 15] {
    const HZ: ir::Law = ir::Law::Exp { lo: 0.05, hi: 8.0 };
    crate::knob_rows!(
        "";
        0 => CH_DEPTH: unit,
        1 => CH_SPEED: HZ,
        2 => CH_PHASE: unit,
        3 => CH_SPEED_UNIT: raw,
        0 => FL_DEPTH: unit,
        1 => FL_FEEDBACK: unit,
        2 => FL_SPEED: HZ,
        3 => FL_PHASE: unit,
        4 => FL_COLOR: (ir::Law::Linear { lo: 0.0, hi: 5.0 }),
        5 => FL_SPEED_UNIT: raw,
        0 => PH_DEPTH: unit,
        1 => PH_FEEDBACK: unit,
        2 => PH_SPEED: HZ,
        3 => PH_PHASE: unit,
        4 => PH_SPEED_UNIT: raw,
    )
}

/// Legacy Chorus: depth, speed, phase, unit.
fn chorus(depth: f32, speed: f32, phase: f32, unit: f32) -> ir::Delay {
    ir::Delay {
        depth_ms: kontra_law::Law::Linear {
            lo: 0.0,
            hi: 1.5625,
        }
        .eval(depth),
        second_head: true,
        damping_hz: corner(CHORUS_SMOOTHING),
        ..base_delay(
            ir::DelayTime::Ms(20.0),
            rate(speed, unit),
            QUARTER * phase.clamp(0.0, 1.0),
        )
    }
}

/// Legacy Flanger: depth, feedback, speed, phase, colour, unit.
fn flanger(depth: f32, feedback: f32, speed: f32, phase: f32, colour: f32, unit: f32) -> ir::Delay {
    let colour = colour.clamp(0.0, 5.0);
    let swing = 50.0 * depth.clamp(0.0, 1.0) / RATE * 1000.0;
    ir::Delay {
        depth_ms: swing.min((colour - 1000.0 / RATE).max(0.0)),
        feedback: ir::IDENTITY.map(|row| row.map(|x| -FLANGER_LOOP * feedback.clamp(0.0, 1.0) * x)),
        ..base_delay(
            ir::DelayTime::Ms(colour),
            rate(speed, unit),
            QUARTER * phase.clamp(0.0, 1.0),
        )
    }
}

/// Legacy Phaser: depth, feedback, speed, phase, unit.
fn phaser(depth: f32, feedback: f32, speed: f32, phase: f32, unit: f32) -> ir::Phaser {
    let hz = |w: f32| w * RATE / std::f32::consts::PI;
    ir::Phaser {
        stages: 4,
        triangle: false,
        hz: hz(0.019_166_7),
        spread_hz: hz(0.017_062_7),
        exponent: 3.0 * depth.clamp(0.0, 1.0),
        feedback: PHASER_LOOP * feedback.clamp(0.0, 1.0),
        rate: rate(speed, unit),
        phase: QUARTER * phase.clamp(0.0, 1.0),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn record(fields: &[f32]) -> Vec<u8> {
        fields.iter().flat_map(|f| f.to_le_bytes()).collect()
    }

    /// A script's depth, feedback and colour reach the delay (audit KT-07): each row's law
    /// gives the knob, and the module rebuilds from every knob as a live move does.
    #[test]
    fn script_rows_move_the_legacy_chorus_and_flanger() {
        let rows = rows();
        let law = |name| {
            rows.iter()
                .find(|r| r.0 == name)
                .map(|r| r.2.clone())
                .unwrap()
        };
        let delay = |m: &crate::module::Module, p: &[f32]| match (m.build)(p) {
            Some(ir::EffectKind::Delay(d)) => d,
            _ => panic!("{}", m.name),
        };
        let depth = law("$ENGINE_PAR_CH_DEPTH").eval(1.0);
        assert_eq!(delay(&CHORUS, &[depth, 1.0, 0.0, 0.0]).depth_ms, 1.5625);
        let colour = law("$ENGINE_PAR_FL_COLOR").eval(0.5);
        let feedback = law("$ENGINE_PAR_FL_FEEDBACK").eval(1.0);
        let d = delay(&FLANGER, &[1.0, feedback, 1.0, 0.0, colour, 0.0]);
        assert_eq!(d.time, ir::DelayTime::Ms(2.5));
        assert_eq!(d.feedback[0][0], -FLANGER_LOOP);
        // The swing (50 frames at full depth) stays under the 2.5 ms base.
        assert!(
            (d.depth_ms - 50.0 / RATE * 1000.0).abs() < 1e-6,
            "{}",
            d.depth_ms
        );
        assert_eq!(law("$ENGINE_PAR_FL_COLOR").eval(1.0), 5.0);
    }

    #[test]
    fn the_legacy_delay_scales_its_input_by_the_feedback_and_syncs_to_notes() {
        let Some(ir::EffectKind::Delay(d)) =
            legacy(0x10, 0x50, &record(&[250.0, 0.5, 0.25, 0.0, -1.0]))
        else {
            panic!()
        };
        assert_eq!(d.time, ir::DelayTime::Ms(250.0));
        assert_eq!(d.input, [[0.49, 0.0], [0.0, 0.75 * 0.49]]);
        assert_eq!(
            d.feedback,
            [[0.75 * 0.49, 0.25 * 0.49], [0.25 * 0.49, 0.75 * 0.49]]
        );
        assert_eq!(d.damping_hz, f32::INFINITY);
        let Some(ir::EffectKind::Delay(d)) =
            legacy(0x10, 0x51, &record(&[3.0, 0.5, 0.5, 1.0, 0.5]))
        else {
            panic!()
        };
        assert_eq!(d.time, ir::DelayTime::Beats(1.5));
        assert!((d.damping_hz - 2724.6).abs() < 1.0, "{}", d.damping_hz);
        assert!(legacy(0x10, 0x52, &record(&[3.0; 5])).is_none());
    }

    #[test]
    fn chorus_keeps_the_native_two_delay_heads_and_depth() {
        let Some(ir::EffectKind::Delay(d)) = legacy(0x11, 0x51, &record(&[0.5, 1.0, 0.0, -1.0]))
        else {
            panic!()
        };
        assert_eq!(d.time, ir::DelayTime::Ms(20.0));
        assert_eq!(d.depth_ms, 0.78125);
        assert!(d.second_head);
    }

    #[test]
    fn the_flanger_swing_stays_inside_its_base_and_the_phaser_sweeps_from_293_hz() {
        let Some(ir::EffectKind::Delay(f)) =
            legacy(0x12, 0x50, &record(&[1.0, 0.5, 2.0, 1.0, 0.5, -1.0]))
        else {
            panic!()
        };
        assert!((f.depth_ms - (0.5 - 1.0 / 48.0)).abs() < 1e-6);
        assert_eq!(
            (f.feedback, f.rate, f.phase),
            ([[-0.475, -0.0], [-0.0, -0.475]], ir::Rate::Hz(2.0), 0.25)
        );
        let Some(ir::EffectKind::Phaser(p)) =
            legacy(0x14, 0x50, &record(&[0.5, 1.0, 1.0, 0.0, 0.25]))
        else {
            panic!()
        };
        assert!((p.hz - 292.8).abs() < 0.1 && (p.exponent - 1.5).abs() < 1e-6);
        assert_eq!(p.rate, ir::Rate::Beats(0.25));
    }
}
