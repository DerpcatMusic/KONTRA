//! Mixer effects (B16) onto KONTRA units.
//!
//! A slot names a type: `0` empty, `6` an external plugin, `1`–`5` older
//! numbers for `10`, `10`, `28`, `44`, `15`, and `10`–`44` the built-in
//! units listed in [`UNITS`]. Each built-in unit becomes the closest IR
//! effect, so the mixer lists it on the channel's strip and the user can
//! change or swap it like any other unit. A type with no close unit, or an
//! unknown one, becomes a placeholder slot ([`ir::EffectKind::Other`] or
//! [`ir::EffectKind::OtherWet`]) that passes audio and is reported; no slot
//! is dropped.
//!
//! Values are saved normalised 0..=1; how each maps to its unit's natural
//! value is not known (`[ref]`, open). Reading used here: linear across the
//! natural range each parameter states (a level ±18 dB around ½, a
//! frequency 20 Hz × 1000^x, a time on a log scale), defaults where unset.

use kontra_ir as ir;
use kontra_kontakt_effects::delays;

use crate::config::EffectSlot;

/// What kind of KONTRA unit a built-in type maps onto.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Class {
    Eq,
    Compressor,
    Limiter,
    Filter,
    Reverb,
    Transient,
    Drive,
    Crush,
    Delay,
    Phaser,
    Chorus,
    Flanger,
    /// No close unit: an in-place placeholder.
    Insert,
}

/// The built-in units, type `10 + i` at index `i` (B16).
pub const UNITS: [(&str, Class); 35] = [
    ("EQ", Class::Eq),
    ("Classic Compressor", Class::Compressor),
    ("Multiband Compressor", Class::Compressor),
    ("Creative Filter", Class::Filter),
    ("1981 Classic Reverb", Class::Reverb),
    ("Transient", Class::Transient),
    ("Punch Exciter 180", Class::Drive),
    ("Tape Simulator", Class::Drive),
    ("Bitcrusher", Class::Crush),
    ("Valve Distortion Box", Class::Drive),
    ("Plate Reverb", Class::Reverb),
    ("Room Reverb", Class::Reverb),
    ("Hall Reverb", Class::Reverb),
    ("Inverse Reverb", Class::Reverb),
    ("Spring Reverb", Class::Reverb),
    ("Distortion", Class::Drive),
    ("Filter Delay", Class::Delay),
    ("Phaser", Class::Phaser),
    ("Frequency Gate", Class::Insert),
    ("Punch Exciter 361", Class::Drive),
    ("Tremolo", Class::Insert),
    ("1981 Classic Echo", Class::Delay),
    ("Auto-Wah", Class::Insert),
    ("String Machine Chorus", Class::Chorus),
    ("Limiter Pedal", Class::Limiter),
    ("Chorus", Class::Chorus),
    ("Vibrato", Class::Chorus),
    ("Flanger", Class::Flanger),
    ("Dimension T", Class::Chorus),
    ("Tape Delay", Class::Delay),
    ("Comp 76", Class::Compressor),
    ("Comp 670", Class::Compressor),
    ("EQ84", Class::Eq),
    ("Fat Muff", Class::Drive),
    ("Compressor/Limiter", Class::Compressor),
];

/// The type a slot plays: older numbers moved to their built-in ones.
#[must_use]
pub fn canonical(id: u32) -> u32 {
    match id {
        1 | 2 => 10,
        3 => 28,
        4 => 44,
        5 => 15,
        n => n,
    }
}

/// The built-in unit of type `id`, if it is one.
#[must_use]
pub fn unit(id: u32) -> Option<(&'static str, Class)> {
    let i = canonical(id).checked_sub(10)?;
    UNITS.get(usize::try_from(i).ok()?).copied()
}

/// One slot as a KONTRA unit; `None` for an empty slot (type 0). The
/// string, when set, names what is approximated or not carried.
#[must_use]
pub fn effect(slot: &EffectSlot) -> Option<(ir::Effect, Option<String>)> {
    let id = canonical(slot.id);
    if id == 0 {
        return None;
    }
    let p = |i: u32, default: f32| {
        slot.params
            .iter()
            .find(|(k, _)| *k == i)
            .map_or(default, |(_, v)| (*v as f32).clamp(0.0, 1.0))
    };
    let Some((name, class)) = unit(id) else {
        let what = if id == 6 {
            "external plugin".to_owned()
        } else {
            format!("unknown effect type {id}")
        };
        return Some((placeholder(ir::EffectKind::Other, slot), Some(what)));
    };
    let (kind, output, dry) = match (class, id) {
        (Class::Eq, 42) => (eq84(&p), level(p(0, 0.5)), 0.0),
        (Class::Eq, _) => (eq(&p), level(p(130, 0.5)), 0.0),
        (Class::Compressor, _) => compressor(id, &p),
        (Class::Limiter, _) => (
            ir::EffectKind::Limiter(ir::Limiter {
                input_db: 24.0 * p(0, 0.5),
                ceiling_db: -0.3,
                release_ms: log_time(p(2, 0.5), 0.01, 2.0) * 1000.0,
                knee_db: 0.0,
                attack_ms: log_time(p(1, 0.5), 0.0001, 0.1) * 1000.0,
                smooth_ms: 0.0,
                slow: 0.0,
                lookahead_ms: 0.0,
                clip: false,
            }),
            level(p(3, 0.5)),
            0.0,
        ),
        (Class::Filter, _) => (filter(&p), level(p(8, 0.5)), 0.0),
        (Class::Reverb, _) => reverb(id, &p),
        (Class::Transient, _) => (
            ir::EffectKind::Transient(ir::Transient {
                attack: (p(0, 0.5) - 0.5) * 240.0,
                sustain: (p(1, 0.5) - 0.5) * 230.0,
                gain_db: 0.0,
                clip: false,
            }),
            1.0,
            0.0,
        ),
        (Class::Drive, _) => drive(id, &p),
        (Class::Crush, _) => (
            ir::EffectKind::Crush(ir::Crush {
                rate: (freq(p(1, 1.0)) / 44_100.0).clamp(0.0, 1.0),
                bits: 1.0 + 23.0 * p(0, 0.2),
                noise: 0.0,
                noise_tone: 1.0,
                converter: None,
            }),
            1.0,
            0.0,
        ),
        (Class::Delay, _) => delay(id, &p),
        (Class::Phaser, _) => (
            ir::EffectKind::Phaser(ir::Phaser {
                stages: 4,
                triangle: false,
                hz: 800.0,
                spread_hz: 1600.0,
                exponent: 1.0,
                feedback: 0.9 * p(1, 0.5),
                phase: 0.0,
                rate: ir::Rate::Hz(0.05 * 160f32.powf(p(0, 0.3))),
            }),
            1.0,
            1.0 - p(2, 0.6),
        ),
        (Class::Chorus, _) => {
            let kind = delays::CHORUS
                .build_kind(&[p(1, 0.5), p(0, 0.3), 0.5, 0.0])
                .unwrap_or(ir::EffectKind::OtherWet);
            (kind, p(2, 0.65), 1.0)
        }
        (Class::Flanger, _) => {
            let kind = delays::FLANGER
                .build_kind(&[p(1, 0.5), p(4, 0.5), p(0, 0.3), 0.5, p(3, 0.5), 0.0])
                .unwrap_or(ir::EffectKind::OtherWet);
            (kind, 0.5, 1.0)
        }
        (Class::Insert, _) => {
            return Some((
                placeholder(ir::EffectKind::Other, slot),
                Some(format!("{name}: no KONTRA unit yet")),
            ));
        }
    };
    Some((
        ir::Effect {
            kind,
            bypass: !slot.active,
            output,
            dry,
        },
        Some(format!("{name}: parameter curves approximated")),
    ))
}

fn placeholder(kind: ir::EffectKind, slot: &EffectSlot) -> ir::Effect {
    ir::Effect {
        kind,
        bypass: !slot.active,
        output: 1.0,
        dry: 0.0,
    }
}

/// A level knob, ±18 dB around ½, as linear gain.
fn level(x: f32) -> f32 {
    10f32.powf((x - 0.5) * 36.0 / 20.0)
}

/// A frequency knob: 20 Hz × 1000^x.
fn freq(x: f32) -> f32 {
    20.0 * 1000f32.powf(x)
}

/// A time knob from `lo` to `hi` seconds on a log scale.
fn log_time(x: f32, lo: f32, hi: f32) -> f32 {
    lo * (hi / lo).powf(x)
}

fn bell(gain: f32, hz: f32, q: f32) -> ir::Bell {
    ir::Bell {
        shape: ir::Shape::Peak,
        hz: hz.clamp(20.0, 20_000.0),
        q: q.clamp(0.1, 10.0),
        gain_db: gain,
    }
}

/// The ten-band EQ: the four bands that move the most, as peaks.
fn eq(p: &dyn Fn(u32, f32) -> f32) -> ir::EffectKind {
    let mut bands: Vec<ir::Bell> = (0..10u32)
        .map(|b| {
            let base = b * 13;
            bell(
                (p(base + 1, 0.5) - 0.5) * 36.0,
                freq(p(base + 2, 0.5)),
                0.1 * 100f32.powf(p(base + 3, 0.5)),
            )
        })
        .collect();
    bands.sort_by(|a, b| b.gain_db.abs().total_cmp(&a.gain_db.abs()));
    let mut out = [ir::Bell::FLAT; 4];
    for (o, b) in out.iter_mut().zip(bands) {
        *o = b;
    }
    ir::EffectKind::Eq(out)
}

/// The EQ84: high, mid and low bands, each muted by its switch.
fn eq84(p: &dyn Fn(u32, f32) -> f32) -> ir::EffectKind {
    let band = |f: u32, g: u32, mute: u32, shape: ir::Shape, lo: f32, hi: f32| {
        if p(mute, 1.0) >= 0.5 {
            return ir::Bell::FLAT;
        }
        ir::Bell {
            shape,
            ..bell(
                (p(g, 0.5) - 0.5) * 36.0,
                lo * (hi / lo).powf(p(f, 0.0)),
                0.7,
            )
        }
    };
    ir::EffectKind::Eq([
        band(1, 2, 3, ir::Shape::HighShelf, 3_000.0, 16_000.0),
        band(4, 5, 7, ir::Shape::Peak, 200.0, 7_000.0),
        band(12, 13, 14, ir::Shape::LowShelf, 30.0, 300.0),
        ir::Bell::FLAT,
    ])
}

/// The compressors; `(kind, output, dry)`.
fn compressor(id: u32, p: &dyn Fn(u32, f32) -> f32) -> (ir::EffectKind, f32, f32) {
    // (threshold, ratio, attack, release, makeup, mix) parameter indices.
    let (thr, ratio, att, rel, makeup, mix) = match id {
        11 => (0, 3, 1, 2, Some(4), Some(6)),
        44 => (0, 1, 2, 3, Some(4), None),
        // Comp 76: input drives into a fixed threshold.
        40 => (0, 4, 2, 3, Some(1), Some(11)),
        41 => (5, u32::MAX, 7, 7, Some(4), Some(8)),
        _ => (u32::MAX, u32::MAX, u32::MAX, u32::MAX, Some(3), Some(30)),
    };
    let mix = mix.map_or(1.0, |i| p(i, 1.0));
    let c = ir::Compressor {
        threshold_db: -60.0 * (1.0 - p(thr, 0.83)),
        ratio: 1.0 + 19.0 * p(ratio, 0.2),
        knee_db: 0.0,
        attack_ms: log_time(p(att, 0.5), 0.0001, 0.1) * 1000.0,
        release_ms: log_time(p(rel, 0.5), 0.01, 2.0) * 1000.0,
        makeup_db: makeup.map_or(0.0, |i| 24.0 * p(i, 0.0)),
        makeup_slope: 0.0,
        mix,
        link: true,
        detector: ir::Detector::Input,
        sidechain_hz: None,
    };
    (ir::EffectKind::Compressor(c), 1.0, 0.0)
}

fn filter(p: &dyn Fn(u32, f32) -> f32) -> ir::EffectKind {
    let pass = match (p(3, 0.0) * 3.0).round() as u8 {
        1 => ir::Pass::High,
        2 => ir::Pass::Band,
        3 => ir::Pass::Notch,
        _ => ir::Pass::Low,
    };
    let k = 2.0 - 1.9 * p(1, 0.1);
    ir::EffectKind::Filter(ir::Filter {
        pass,
        hz: freq(p(0, 0.5)),
        stages: if p(2, 0.0) >= 0.5 { 2 } else { 1 },
        ladder: None,
        damping: [k; 3],
        gain: 1.0,
        octaves: 1000f32.log2(),
        q_octaves: 0.0,
    })
}

fn reverb(id: u32, p: &dyn Fn(u32, f32) -> f32) -> (ir::EffectKind, f32, f32) {
    // (time, wet, predelay, level) indices; wet and level are 0..=1.
    let (time, wet, pre, lvl) = match id {
        14 => (2, 1, 3, 5),
        20 => (0, 5, 12, 11),
        21 => (0, 5, 6, 11),
        22 => (0, 5, 7, 17),
        23 => (0, 3, 4, 8),
        _ => (1, 4, 9, 7),
    };
    let r = ir::Reverb {
        seconds: log_time(p(time, 0.5), 0.1, 20.0),
        size: 1.0,
        network: (id == 20).then_some(ir::Network::Plate),
        damping: 0.3,
        diffusion: 0.8,
        predelay_ms: 250.0 * p(pre, 0.0),
        high_cut_hz: 12_000.0,
        low_shelf_db: 0.0,
        stereo: 1.0,
        modulation_ms: 0.0,
        modulation_hz: 0.0,
    };
    let level = p(lvl, 1.0);
    let wet = p(wet, 0.15);
    (ir::EffectKind::Reverb(r), wet * level, (1.0 - wet) * level)
}

fn drive(id: u32, p: &dyn Fn(u32, f32) -> f32) -> (ir::EffectKind, f32, f32) {
    // (drive index, output level index).
    let (d, out) = match id {
        16 => (2, 3),
        17 => (0, 5),
        19 => (0, 5),
        29 => (2, 4),
        43 => (0, 2),
        _ => (0, 2),
    };
    let k = ir::EffectKind::Shaper(ir::Shaper {
        pre_lowpass_hz: None,
        curve: ir::DriveCurve::Tanh(10f32.powf(40.0 * p(d, 0.25) / 20.0)),
        lowpass_hz: None,
        highpass_hz: None,
        sections: ir::Sections::NONE,
    });
    (k, level(p(out, 0.5)), 0.0)
}

fn delay(id: u32, p: &dyn Fn(u32, f32) -> f32) -> (ir::EffectKind, f32, f32) {
    // (time, repeat, mix) indices; the Classic Echo has wet/dry levels.
    let (time, repeat, mix) = match id {
        31 => (2, 3, 1),
        39 => (0, 1, 5),
        _ => (0, 1, 5),
    };
    let ms = log_time(p(time, 0.5), 0.01, 2.0) * 1000.0;
    let d = delays::delay(ms, p(repeat, 0.25), 0.5, 0.3, 0.0);
    let wet = p(mix, 0.2);
    (ir::EffectKind::Delay(d), wet, 1.0 - wet)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn slot(id: u32, params: &[(u32, f64)]) -> EffectSlot {
        EffectSlot {
            slot: 0,
            id,
            active: true,
            params: params.to_vec(),
            other: Vec::new(),
        }
    }

    /// Every slot type 1..=60 gives exactly one unit (never dropped), an
    /// empty slot none; every type outside the built-in table, and every
    /// built-in type without a close unit, is reported.
    #[test]
    fn every_type_is_a_listed_unit_or_a_reported_placeholder() {
        assert!(effect(&slot(0, &[])).is_none());
        for id in 1..=60 {
            let (e, note) = effect(&slot(id, &[])).expect("a unit");
            let placeholder = matches!(e.kind, ir::EffectKind::Other | ir::EffectKind::OtherWet);
            let builtin = unit(id).filter(|(_, c)| *c != Class::Insert).is_some();
            assert_eq!(placeholder, !builtin, "type {id}");
            assert!(note.is_some(), "type {id} is reported");
        }
        // Older numbers play their built-in type.
        for (old, new) in [(1, 10), (2, 10), (3, 28), (4, 44), (5, 15)] {
            assert_eq!(unit(old), unit(new));
        }
    }

    /// An inactive slot stays listed, bypassed.
    #[test]
    fn inactive_slots_are_bypassed_not_dropped() {
        for id in [10, 11, 20, 50] {
            let mut s = slot(id, &[]);
            s.active = false;
            assert!(effect(&s).unwrap().0.bypass);
        }
    }

    /// A rising knob moves its unit the same way (thresholds, times, gains).
    #[test]
    fn knobs_move_their_units_monotonically() {
        let thr = |x: f64| match effect(&slot(44, &[(0, x)])).unwrap().0.kind {
            ir::EffectKind::Compressor(c) => c.threshold_db,
            k => panic!("{k:?}"),
        };
        let t: Vec<f32> = (0..=10).map(|i| thr(f64::from(i) / 10.0)).collect();
        assert!(t.windows(2).all(|w| w[0] < w[1]));
        let secs = |x: f64| match effect(&slot(22, &[(0, x)])).unwrap().0.kind {
            ir::EffectKind::Reverb(r) => r.seconds,
            k => panic!("{k:?}"),
        };
        assert!(secs(0.2) < secs(0.8));
    }
}
