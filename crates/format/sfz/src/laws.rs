//! SFZ value laws (sfzformat.com): units, defaults and the shapes the IR can
//! carry. Pure functions; `translate` calls them.

use std::f32::consts::FRAC_PI_2;
use std::f64::consts::LN_2;
use std::ops::RangeInclusive;

use kontra_ir as ir;
use kontra_law::common::DB_GAIN;

/// Octaves a [`ir::ParamAddr::FilterCutoff`] route of depth 1 moves the filter
/// (±12000 cents = ±10 octaves, matching `fileg_depth` and `cutoff_oncc*`).
pub const CUTOFF_OCTAVES: f32 = 10.0;

/// Octaves of Q a [`ir::ParamAddr::FilterResonance`] route of depth 1 moves
/// the filter (~48 dB range at 6.0206 dB per octave of Q).
pub const RESONANCE_Q_OCTAVES: f32 = 8.0;

/// Decibels per octave of filter Q (`20 * log10(2)`).
const DB_PER_Q_OCTAVE: f64 = 6.020_599_913_279_624;

/// Default SFZ 3-band EQ center frequencies in Hz (`eq1_freq`, `eq2_freq`, `eq3_freq`).
pub const EQ_DEFAULT_HZ: [f64; 3] = [50.0, 500.0, 5_000.0];

/// The amplitude envelope a region gets without `ampeg_*`: attack, hold and
/// decay 0, sustain 100 %, release 1 ms.
pub const ENVELOPE: ir::Envelope = ir::Envelope {
    attack: 0.0,
    hold: 0.0,
    decay: 0.0,
    sustain: 1.0,
    release: 0.001,
    release_delay: 0.0,
    attack_shape: 0.0,
    decay_shape: 0.0,
    release_shape: 0.0,
    lag: 0.0,
    delay: 0.0,
    floor: 0.0,
    depth: 1.0,
    one_shot: false,
};

/// A group number's voice rules before its opcodes (sfizz's defaults): no
/// limit, the oldest voice first with released ones counted alike, and a
/// stopped voice gone in `off_mode=fast`'s 6 ms.
pub const VOICE_GROUP: ir::VoiceGroup = ir::VoiceGroup {
    prefer_released: false,
    fade_ms: 6.0,
    ..ir::VoiceGroup::DEFAULT
};

/// `fil_type` (sfzformat.com) mapped directly to `(pass, stages)`.
const FILTERS: &[(&str, ir::Pass, u8)] = &[
    ("lpf_1p", ir::Pass::Low, 0),
    ("hpf_1p", ir::Pass::High, 0),
    ("lpf_2p", ir::Pass::Low, 1),
    ("hpf_2p", ir::Pass::High, 1),
    ("bpf_2p", ir::Pass::Band, 1),
    ("brf_2p", ir::Pass::Notch, 1),
    ("lpf_4p", ir::Pass::Low, 2),
    ("hpf_4p", ir::Pass::High, 2),
    ("lpf_6p", ir::Pass::Low, 3),
    ("hpf_6p", ir::Pass::High, 3),
];

/// Default `fil_type` (`lpf_2p`).
pub const DEFAULT_FILTER: (ir::Pass, u8) = (ir::Pass::Low, 1);

/// Envelope times are seconds and never negative.
pub fn seconds(value: f64) -> f32 {
    value.max(0.0) as f32
}

/// `ampeg_sustain` / `pitcheg_sustain` / `fileg_sustain` is a percentage.
pub fn sustain(percent: f64) -> f32 {
    (percent / 100.0).clamp(0.0, 1.0) as f32
}

/// `amplitude` is a percentage that adds to `volume` (dB).
pub fn amplitude_db(percent: f64) -> f32 {
    DB_GAIN
        .inverse_f64((percent / 100.0).max(1e-7))
        .unwrap_or(0.0) as f32
}

/// `pan` runs −100..=100 (sfzformat.com); the IR runs −1..=1.
pub fn pan(percent: f64) -> f32 {
    (percent / 100.0).clamp(-1.0, 1.0) as f32
}

/// `amp_veltrack` is a percentage, default 100: the level follows velocity as
/// `1 − (1 − v²)·track` (sfizz RegionStateful.cpp `velocityCurve`; negative
/// tracking reads `1 − v²`). 0 is no tracking.
pub fn velocity_track(percent: f64) -> Option<ir::Mod> {
    let intensity = (percent / 100.0).clamp(-1.0, 1.0) as f32;
    (intensity != 0.0).then(|| ir::Mod {
        name: "amp_veltrack".into(),
        slot: 0,
        target: 0,
        bypass: false,
        route: ir::ModRoute::new(ir::Source::Velocity, ir::ParamAddr::Volume, intensity)
            .law(ir::RouteLaw::Gain(ir::Curve::Squared)),
    })
}

/// `trigger` (sfzformat.com). `release_key` is a release trigger.
pub fn trigger(name: &str) -> Option<ir::Trigger> {
    Some(match name {
        "attack" => ir::Trigger::Attack,
        "release" | "release_key" => ir::Trigger::Release,
        "first" => ir::Trigger::First,
        "legato" => ir::Trigger::Legato,
        _ => return None,
    })
}

/// `sustain_sw` (`on` / `off`).
pub fn sustain_sw(name: &str) -> Option<bool> {
    match name {
        "on" => Some(true),
        "off" => Some(false),
        _ => None,
    }
}

/// `rt_decay` (sfzformat.com): release-trigger attenuation in dB per second
/// the key was held (`0..=200`).
pub fn rt_decay(db_per_sec: f64) -> f32 {
    db_per_sec.clamp(0.0, 200.0) as f32
}

/// Whether `loop_mode` loops. `one_shot` and `no_loop` play once;
/// `loop_continuous` and `loop_sustain` loop. `None` is unknown.
pub fn loops(mode: &str) -> Option<bool> {
    match mode {
        "no_loop" | "one_shot" => Some(false),
        "loop_continuous" | "loop_sustain" => Some(true),
        _ => None,
    }
}

/// The `(pass, stages)` `fil_type` names; `None` for an unknown name.
pub fn filter(name: &str) -> Option<(ir::Pass, u8)> {
    FILTERS
        .iter()
        .find_map(|&(n, pass, stages)| (n == name).then_some((pass, stages)))
}

/// The voice filter for `(pass, stages)` at `hz` with damping `k`. Poles beyond
/// two are two-pole stages in series at the same damping; a band-pass is scaled
/// to unity at its peak.
// ponytail: 4- and 6-pole shapes repeat the resonance on every stage.
pub fn voice_filter((pass, stages): (ir::Pass, u8), hz: f64, k: f64) -> ir::Filter {
    let k = k as f32;
    ir::Filter {
        pass,
        hz: hz.clamp(1.0, 22_000.0) as f32,
        stages,
        ladder: None,
        damping: [k; 3],
        gain: if pass == ir::Pass::Band { k } else { 1.0 },
        octaves: CUTOFF_OCTAVES,
        q_octaves: RESONANCE_Q_OCTAVES,
        band_2v1: false,
    }
}

/// Damping k = 1/Q for `resonance` in dB, with Q = 10^(dB/20) and at least
/// 0.707 (sfzformat.com: resonance is dB above flat, default 0).
pub fn damping(resonance_db: f64) -> f64 {
    1.0 / DB_GAIN.eval_unclamped_f64(resonance_db).max(0.707)
}

/// Cutoff modulation in cents converted to `FilterCutoff` route depth.
pub fn cutoff_cents_depth(cents: f64) -> f32 {
    ((cents / 1200.0) as f32) / CUTOFF_OCTAVES
}

/// Resonance modulation in dB converted to `FilterResonance` route depth.
pub fn resonance_db_depth(db: f64) -> f32 {
    ((db / DB_PER_Q_OCTAVE) as f32) / RESONANCE_Q_OCTAVES
}

/// Converts SFZ `eqN_bw` (bandwidth in octaves, `0.001..=4.0`) to peaking-filter Q
/// using the Audio EQ Cookbook exact relation `Q = 1 / (2 · sinh(ln(2)/2 · BW))`.
pub fn bw_to_q(bw_octaves: f64) -> f32 {
    let bw = bw_octaves.clamp(0.001, 4.0);
    (1.0 / (2.0 * (0.5 * LN_2 * bw).sinh())).clamp(0.1, 100.0) as f32
}

/// SFZ v2 / ARIA `lfoN_wave` waveform selector (`sfzformat.com/opcodes/lfoN_wave/`).
pub fn lfo_wave(code: i32) -> Option<ir::Wave> {
    Some(match code {
        -1 | 12 => ir::Wave::Random,
        0 => ir::Wave::Triangle,
        1 => ir::Wave::Sine,
        2 => ir::Wave::Square { width: 0.75 },
        3 => ir::Wave::Square { width: 0.5 },
        4 => ir::Wave::Square { width: 0.25 },
        5 => ir::Wave::Square { width: 0.125 },
        6 => ir::Wave::Ramp,
        7 => ir::Wave::Saw,
        _ => return None,
    })
}

/// ARIA built-in `<curve>` tables `0..=6` (`sfzformat.com/headers/curve/`).
pub fn builtin_curve(index: u16) -> Option<Vec<f32>> {
    let sample =
        |f: fn(f32) -> f32| -> Vec<f32> { (0..128).map(|i| f(i as f32 / 127.0)).collect() };
    Some(match index {
        0 => sample(|t| t),
        1 => sample(|t| 2.0 * t - 1.0),
        2 => sample(|t| 1.0 - t),
        3 => sample(|t| 1.0 - 2.0 * t),
        4 => sample(|t| t * t),
        5 => sample(|t| (FRAC_PI_2 * t).sin()),
        6 => sample(|t| (FRAC_PI_2 * t).cos()),
        _ => return None,
    })
}

/// A key or velocity range with its crossfades. `xfin_lo*` fades in up to
/// `lo*` and `xfout_hi*` fades out from `hi*` (sfzformat.com). The IR fades
/// inside the zone, so the zone widens over the crossfade and the fade is its
/// width: `(start, fade in, fade out)` steps.
pub fn span(lo: u8, hi: u8, xfin_lo: u8, xfout_hi: u8) -> (RangeInclusive<u8>, (u8, u8)) {
    let start = xfin_lo.min(lo);
    let end = xfout_hi.max(hi);
    (start..=end, (lo - start, end - hi))
}
