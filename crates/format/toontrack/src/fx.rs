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
//! Preset slots save parameters by their descriptor row index (`0..N`) as
//! normalised `0..=1` floats. Each row maps to its natural unit (dB, Hz, s,
//! ratio, Q, percent, or discrete step) through the binary's parameter curve
//! evaluator (`[ref]`), with the parameter's natural default when omitted.

use kontra_ir as ir;
use kontra_kontakt_effects::delays;

use crate::config::EffectSlot;

/// What kind of KONTRA unit a built-in type maps onto.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Class {
    Eq,
    Compressor,
    MultibandComp,
    Limiter,
    Gate,
    AutoWah,
    Filter,
    Reverb,
    Transient,
    Drive,
    Crush,
    Delay,
    Phaser,
    Chorus,
    Flanger,
    Tremolo,
    /// No close unit: an in-place placeholder.
    Insert,
}

/// Extracted parameters for SD3 10-band EQ (`id == 10`), including per-band
/// slope, Mid/Side, and Solo metadata for Wave 3 DSP wiring.
#[derive(Clone, Debug, PartialEq)]
pub struct EqBandSpec {
    pub mode: u8,
    pub gain_db: f32,
    pub hz: f32,
    pub q: f32,
    pub slope: u8,
    pub side_mode: u8,
    pub side_gain_db: f32,
    pub side_hz: f32,
    pub side_q: f32,
    pub side_slope: u8,
    pub mid_side: bool,
    pub solo: bool,
    pub active: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Eq10Params {
    pub bands: [EqBandSpec; 10],
    pub output_db: f32,
}

/// Extracted parameters for SD3 Frequency Gate (`id == 3` / `28`).
#[derive(Clone, Debug, PartialEq)]
pub struct GateParams {
    pub threshold_db: f32,
    pub exp_threshold_db: f32,
    pub ratio: f32,
    pub attack_ms: f32,
    pub hold_ms: f32,
    pub release_ms: f32,
    pub low_cut_hz: f32,
    pub hi_cut_hz: f32,
    pub sidechain: Option<String>,
}

/// Filter pass mode for SD3 Auto-Wah (`id == 32`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AutoWahMode {
    LowPass,
    BandPass,
    HighPass,
}

/// Extracted parameters for SD3 Auto-Wah (`id == 32`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AutoWahParams {
    pub filter_pct: f32,
    pub speed_hz: f32,
    pub depth_pct: f32,
    pub sensitivity_pct: f32,
    pub release_s: f32,
    pub mode: AutoWahMode,
    pub invert_polarity: bool,
    pub level_db: f32,
    pub synced_speed_idx: u8,
    pub sync: bool,
    pub synced_beats: Option<f32>,
}

/// LFO waveform for SD3 Tremolo (`id == 30`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TremoloWave {
    Sine,
    Triangle,
    Square,
}

/// Extracted parameters for SD3 Tremolo (`id == 30`), including waveform,
/// tempo sync, and stereo panning mode.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TremoloParams {
    pub waveform: TremoloWave,
    pub speed_hz: f32,
    pub intensity: f32,
    pub synced_speed_idx: u8,
    pub sync: bool,
    pub synced_beats: Option<f32>,
    pub panning: bool,
}

/// One band of SD3 Multiband Compressor (`id == 12`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MultibandBand {
    pub drive_db: f32,
    pub attack_ms: f32,
    pub release_ms: f32,
    pub ratio: f32,
    pub level_db: f32,
    pub solo: bool,
}

/// Extracted parameters for SD3 Multiband Compressor (`id == 12`).
#[derive(Clone, Debug, PartialEq)]
pub struct MultibandCompParams {
    pub crossovers_hz: [f32; 3],
    pub master_gain_db: f32,
    pub master_level_db: f32,
    pub bands: [MultibandBand; 4],
    pub mix: f32,
    pub sidechain_hz: f32,
    pub sidechain: Option<String>,
}

/// The built-in units, type `10 + i` at index `i` (B16).
pub const UNITS: [(&str, Class); 35] = [
    ("EQ", Class::Eq),
    ("Classic Compressor", Class::Compressor),
    ("Multiband Compressor", Class::MultibandComp),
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
    ("Frequency Gate", Class::Gate),
    ("Punch Exciter 361", Class::Drive),
    ("Tremolo", Class::Tremolo),
    ("1981 Classic Echo", Class::Delay),
    ("Auto-Wah", Class::AutoWah),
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

/// Normalised `0..=1` to natural-unit curve laws used by built-in mixer
/// effects (`[ref]`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Curve {
    /// `lo + (hi - lo) * x` (allows inverted ranges such as `0..-48` dB).
    Linear { lo: f32, hi: f32 },
    /// `lo * (hi / lo)^x`.
    Exp { lo: f32, hi: f32 },
    /// Stepped integer: `(lo + (hi - lo) * x)` rounded half away from zero.
    Int { lo: f32, hi: f32 },
    /// Linear with `-1000` dB mute floor at `x <= 0`.
    LinearFloor { lo: f32, hi: f32 },
    /// Exponential with `0` at `x = 0` and `1000` at `x = 1`.
    ExpZeroInf { lo: f32, hi: f32 },
    /// Bipolar two-slope linear centred at `x = 0.5`.
    BipolarLinear { lo: f32, hi: f32 },
    /// Bipolar symmetric exponential centred at `x = 0.5`.
    BipolarExp { lo: f32, hi: f32 },
    /// Concave exponential: `lo + hi - lo * (hi / lo)^(1 - x)`.
    InvExp { lo: f32, hi: f32 },
    /// Split exponential centred on `1.0` at `x = 0.5`.
    SplitLog { lo: f32, hi: f32 },
    /// Two-slope dB fader with `-1000` floor at `x = 0` and knee at `x = 0.5`.
    TwoSlopeFloor { lo: f32, hi: f32 },
    /// Two-slope dB fader with `-1000` floor at `x <= 0` and `0` dB at `x = 7/9`.
    KneeFloor { lo: f32, hi: f32 },
    /// Three-position switch (`0` below `0.42`, `1` below `0.58`, else `2`).
    ThreeWay,
}

impl Curve {
    /// Evaluates the natural parameter value at normalised `x` (`0..=1`).
    #[must_use]
    pub fn eval(self, x: f32) -> f32 {
        let x = x.clamp(0.0, 1.0);
        match self {
            Self::Linear { lo, hi } => lo + (hi - lo) * x,
            Self::Exp { lo, hi } => lo * (hi / lo).powf(x),
            Self::Int { lo, hi } => {
                let v = lo + (hi - lo) * x;
                if v >= 0.0 {
                    (v + 0.5).trunc()
                } else {
                    (v - 0.5).trunc()
                }
            }
            Self::LinearFloor { lo, hi } => {
                if x <= 0.0 {
                    -1000.0
                } else {
                    lo + (hi - lo) * x
                }
            }
            Self::ExpZeroInf { lo, hi } => {
                if x == 0.0 {
                    0.0
                } else if x == 1.0 {
                    1000.0
                } else {
                    lo * (hi / lo).powf(x)
                }
            }
            Self::BipolarLinear { lo, hi } => {
                if x == 0.5 {
                    0.0
                } else if x > 0.5 {
                    2.0 * hi * (x - 0.5)
                } else {
                    2.0 * lo * (0.5 - x)
                }
            }
            Self::BipolarExp { lo, hi } => {
                if x == 0.5 {
                    0.0
                } else if x > 0.5 {
                    lo * (hi / lo).powf(2.0 * (x - 0.5))
                } else {
                    -lo * (hi / lo).powf(2.0 * (0.5 - x))
                }
            }
            Self::InvExp { lo, hi } => lo + hi - lo * (hi / lo).powf(1.0 - x),
            Self::SplitLog { lo, hi } => {
                if x == 0.5 {
                    1.0
                } else if x < 0.5 {
                    lo * (1.0 / lo).powf(2.0 * x)
                } else {
                    hi.powf(2.0 * (x - 0.5))
                }
            }
            Self::TwoSlopeFloor { lo, hi } => {
                if x == 0.0 {
                    -1000.0
                } else if x <= 0.5 {
                    lo + (hi - lo) * (4.0 / 3.0) * x
                } else {
                    lo + (hi - lo) * ((2.0 / 3.0) * x + (1.0 / 3.0))
                }
            }
            Self::KneeFloor { lo, hi } => {
                if x <= 0.0 {
                    -1000.0
                } else if x < 7.0 / 9.0 {
                    lo * (1.0 - (9.0 / 7.0) * x)
                } else {
                    hi * 4.5 * (x - 7.0 / 9.0)
                }
            }
            Self::ThreeWay => {
                if x < 0.42 {
                    0.0
                } else if x < 0.58 {
                    1.0
                } else {
                    2.0
                }
            }
        }
    }
}

/// The type a slot plays: older numbers moved to their built-in ones. SD2's
/// EQ and filter (1, 2) play as the EQ but keep their own rows ([`effect`]).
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

/// Returns the `(curve, default_natural)` descriptor for parameter `row` of
/// built-in effect `id` (`10..=44`, `[ref]`).
#[must_use]
pub fn param_spec(id: u32, row: u32) -> Option<(Curve, f32)> {
    use Curve::{Exp, Int, Linear, LinearFloor};
    let lin = |lo, hi, def| Some((Linear { lo, hi }, def));
    let exp = |lo, hi, def| Some((Exp { lo, hi }, def));
    let int = |lo, hi, def| Some((Int { lo, hi }, def));
    let flr = |lo, hi, def| Some((LinearFloor { lo, hi }, def));
    if matches!(id, 1 | 2) {
        return None;
    }

    match canonical(id) {
        // 10: EQ (10 bands x 13 rows + row 130 output level)
        10 => {
            if row == 130 {
                return lin(-15.0, 15.0, 0.0);
            }
            let band = row / 13;
            if band >= 10 {
                return None;
            }
            let def_mode = match band {
                0 | 2..=4 => 4.0,
                1 => 5.0,
                5 => 6.0,
                _ => 1.0,
            };
            let def_hz = match band {
                0 | 3 => 1000.0,
                1 => 100.0,
                2 => 500.0,
                4 => 4000.0,
                5 => 10_000.0,
                _ => 20_000.0,
            };
            let def_off = if band == 0 { 0.0 } else { 1.0 };
            match row % 13 {
                0 | 5 => int(0.0, 9.0, def_mode),
                1 | 6 => lin(-18.0, 18.0, 0.0),
                2 | 7 => exp(20.0, 20_000.0, def_hz),
                3 | 8 => exp(0.1, 10.0, 1.0),
                4 | 9 => int(
                    0.0,
                    5.0,
                    if band == 0 || (2..=4).contains(&band) {
                        0.0
                    } else {
                        1.0
                    },
                ),
                10 | 11 => int(0.0, 1.0, 0.0),
                12 => int(0.0, 1.0, def_off),
                _ => None,
            }
        }
        // 11: Classic Compressor
        11 => match row {
            0 => lin(-40.0, 10.0, -10.0), // Threshold (dB)
            1 => exp(1.0, 20.0, 1.0),     // Ratio
            2 => exp(0.001, 0.3, 0.01),   // Attack (s)
            3 => exp(0.04, 4.0, 0.4),     // Release (s)
            4 => lin(-15.0, 15.0, 0.0),   // Makeup (dB)
            5 => lin(0.0, 100.0, 100.0),  // Mix (%)
            6 => lin(-15.0, 15.0, 0.0),   // Out Level (dB)
            7 => exp(20.0, 1000.0, 20.0), // Side Chain HPF (Hz)
            _ => None,
        },
        // 12: Multiband Compressor
        12 => match row {
            0 => exp(20.0, 20_000.0, 100.0),
            1 => exp(20.0, 20_000.0, 800.0),
            2 => exp(20.0, 20_000.0, 5000.0),
            3 | 4 => lin(-15.0, 15.0, 0.0), // Master Gain / Master Level (dB)
            5..=24 => match (row - 5) % 5 {
                0 => lin(-12.0, 24.0, 0.0), // Band Drive (dB)
                1 => exp(0.01, 0.1, 0.04),  // Band Attack (s)
                2 => exp(0.3, 10.0, 2.0),   // Band Release (s)
                3 => lin(1.5, 4.7, 2.0),    // Band Ratio
                4 => lin(-12.0, 12.0, 0.0), // Band Level (dB)
                _ => None,
            },
            25..=28 => int(0.0, 1.0, 0.0), // Band Solo
            29 => lin(0.0, 100.0, 100.0),  // Mix (%)
            30 => exp(20.0, 1000.0, 20.0), // Side Chain HPF (Hz)
            _ => None,
        },
        // 13: Creative Filter
        13 => match row {
            0 => exp(20.0, 20_000.0, 1000.0), // Cutoff Frequency (Hz)
            1 => exp(0.2, 20.0, 1.0),         // Resonance (Q)
            2 => int(0.0, 3.0, 1.0),          // Poles (6/12/18/24 dB/oct)
            3 => int(0.0, 3.0, 0.0),          // Mode (LP/HP/BP/BR)
            4 | 7 => int(0.0, 1.0, 0.0),      // Analogue / Polarity
            5 => int(0.0, 5.0, 0.0),          // Mod Source
            6 => lin(0.0, 100.0, 0.0),        // Mod Amount (%)
            8 => flr(-40.0, 12.0, 0.0),       // Out Level (dB)
            9 => exp(0.3, 22.2, 1.0),         // LFO Speed (Hz)
            10 => int(0.0, 4.0, 0.0),         // LFO Waveform
            11 | 15 => int(0.0, 18.0, 3.0),   // Synced Speed
            12 => exp(0.06, 1.5, 1.0),        // Envelope Release (s)
            13 => int(0.0, 9.0, 3.0),         // Sequence
            14 => exp(0.3, 9.0, 0.3),         // Sequence Speed (s)
            _ => None,
        },
        // 14: 1981 Classic Reverb
        14 => match row {
            0 => flr(-40.0, 0.0, -40.0), // Dry (dB)
            1 => flr(-40.0, 0.0, -12.0), // Wet (dB)
            2 => lin(0.0, 9.0, 5.0),     // Decay
            3 => lin(0.0, 0.1, 0.0),     // Pre-Delay (s)
            4 => lin(-9.0, 0.0, 0.0),    // High
            5 => lin(-15.0, 15.0, 0.0),  // Level (dB)
            _ => None,
        },
        // 15: Transient
        15 => match row {
            0 => lin(-15.0, 15.0, 0.0), // Attack (dB)
            1 => lin(-24.0, 24.0, 0.0), // Sustain (dB)
            _ => None,
        },
        // 16: Punch Exciter 180
        16 => match row {
            0 => lin(0.0, 100.0, 50.0), // Processed (%)
            1 => lin(0.0, 100.0, 50.0), // Compression (%)
            2 => lin(-15.0, 15.0, 0.0), // Level (dB)
            _ => None,
        },
        // 17: Tape Simulator
        17 => match row {
            0 => lin(0.0, 18.0, 10.0),       // Drive (dB)
            1 => lin(0.0, 100.0, 50.0),      // Bias (%)
            2 => exp(3.75, 30.0, 15.0),      // Speed (ips)
            3 => flr(-72.0, -36.0, -1000.0), // Noise (dB)
            4 => lin(0.0, 100.0, 0.0),       // Wow/Flutter (%)
            5 => lin(-15.0, 15.0, -5.0),     // Level (dB)
            _ => None,
        },
        // 18: Bitcrusher
        18 => match row {
            0 => int(0.0, 23.0, 6.0),             // Bits index (0..23 -> 1..24 bits)
            1 => exp(8000.0, 44_100.0, 22_000.0), // Downsample (Hz)
            2 => int(0.0, 1.0, 0.0),              // Anti-Alias
            3 => lin(0.0, 10.0, 0.0),             // Drive
            _ => None,
        },
        // 19: Valve Distortion Box
        19 => match row {
            0 => lin(-20.0, 13.0, 0.0), // Drive (dB)
            1 => int(0.0, 1.0, 0.0),    // Overdrive
            2 => int(0.0, 9.0, 0.0),    // Dist Type
            3 => lin(1.0, 11.0, 3.0),   // Bias
            4 => int(0.0, 2.0, 0.0),    // Low-Pass Filter (off / 7 kHz / 4 kHz)
            5 => lin(-25.0, 5.0, 0.0),  // Out Level (dB)
            _ => None,
        },
        // 20: Plate Reverb
        20 => match row {
            0 => exp(0.5, 20.0, 2.0),       // Reverb Time (s)
            1..=3 => lin(0.0, 100.0, 50.0), // Size / Diffusion / Shape (%)
            4 => exp(0.25, 4.0, 1.0),       // Color
            5 => lin(0.0, 100.0, 15.0),     // Wet (%)
            6 => lin(0.0, 100.0, 100.0),    // Level (%)
            7 => lin(0.0, 0.5, 0.0),        // Pre-Delay (s)
            8 => int(0.0, 1.0, 0.0),        // Sync
            9 => int(0.0, 8.0, 0.0),        // Pre-Delay BPM
            _ => None,
        },
        // 21: Room Reverb
        21 => match row {
            0 => exp(0.2, 4.5, 2.0),            // Reverb Time (s)
            1 | 2 | 9 => lin(0.0, 100.0, 50.0), // Diffusion / Decay / Size (%)
            3 => lin(0.0, 100.0, 15.0),         // Wet (%)
            4 => exp(1500.0, 18_000.0, 1500.0), // Damping (Hz)
            5 => lin(0.0, 100.0, 100.0),        // Level (%)
            6 => lin(0.0, 0.5, 0.0),            // Pre-Delay (s)
            7 => int(0.0, 1.0, 0.0),            // Sync
            8 => int(0.0, 8.0, 0.0),            // Pre-Delay BPM
            10 => exp(720.0, 18_000.0, 8000.0), // High (Hz)
            11 => exp(30.0, 720.0, 100.0),      // Low (Hz)
            12 | 13 => lin(0.0, 100.0, 20.0),   // Motion / Depth (%)
            _ => None,
        },
        // 22: Hall Reverb
        22 => match row {
            0 => exp(0.6, 20.0, 2.0),       // Reverb Time (s)
            1..=3 => lin(0.0, 100.0, 50.0), // Size / Diffusion / Shape (%)
            4 => exp(0.25, 4.0, 1.0),       // High
            5 => lin(0.0, 100.0, 15.0),     // Wet (%)
            6 => lin(0.0, 100.0, 100.0),    // Level (%)
            7 => lin(0.0, 0.5, 0.0),        // Pre-Delay (s)
            8 => int(0.0, 1.0, 0.0),        // Sync
            9 => int(0.0, 8.0, 0.0),        // Pre-Delay BPM
            _ => None,
        },
        // 23: Inverse Reverb
        23 => match row {
            0 => exp(0.1, 1.5, 1.0),           // Reverb Time (s)
            1 => lin(0.0, 100.0, 50.0),        // Diffusion (%)
            2 => exp(720.0, 18_000.0, 8000.0), // High (Hz)
            3 => lin(0.0, 100.0, 25.0),        // Wet (%)
            4 => lin(0.0, 0.5, 0.0),           // Pre-Delay (s)
            5 => exp(30.0, 720.0, 100.0),      // Low (Hz)
            6 => lin(0.0, 100.0, 100.0),       // Level (%)
            7 | 9 => int(0.0, 1.0, 0.0),       // Sync flags
            8 => int(0.0, 8.0, 0.0),           // Pre-Delay BPM
            10 => int(0.0, 11.0, 0.0),         // Synced Time
            _ => None,
        },
        // 24: Spring Reverb
        24 => match row {
            0 => exp(2.0, 6.0, 4.0),    // Time (s)
            1 => lin(0.0, 100.0, 50.0), // Bright (%)
            2 => lin(0.0, 100.0, 15.0), // Wet (%)
            3 => exp(0.8, 1.25, 1.0),   // Tension
            4 => lin(-15.0, 15.0, 0.0), // Level (dB)
            5 => lin(0.0, 0.5, 0.0),    // Pre-Delay (s)
            _ => None,
        },
        // 25: Distortion
        25 => match row {
            0 => lin(0.0, 10.0, 6.0), // Drive
            1 => lin(0.0, 10.0, 5.0), // Tone
            2 => lin(0.0, 10.0, 7.0), // Level
            _ => None,
        },
        // 26: Filter Delay
        26 => match row {
            0 => exp(0.05, 2.7, 0.5),          // Time (s)
            1 => lin(0.0, 100.0, 25.0),        // Repeat (%)
            2 => exp(0.1, 10.0, 1.0),          // Speed (Hz)
            3 => exp(400.0, 18_000.0, 4000.0), // Center (Hz)
            4 => lin(0.0, 3.0, 1.0),           // Depth
            5 => flr(-40.0, 12.0, 0.0),        // Level (dB)
            6 => int(0.0, 15.0, 7.0),          // Synced Speed
            7..=9 => int(0.0, 1.0, 0.0),       // Sync / Stereo Reverse / Reverse
            10 => lin(0.0, 100.0, 20.0),       // Mix (%)
            _ => None,
        },
        // 27: Phaser
        27 => match row {
            0 => exp(0.15, 10.0, 1.0),  // Speed (Hz)
            1 => lin(0.0, 100.0, 50.0), // Resonance (%)
            2 => lin(0.0, 100.0, 60.0), // Level (%)
            3 => int(0.0, 18.0, 8.0),   // Sync Speed
            4 => int(0.0, 1.0, 0.0),    // Sync On
            _ => None,
        },
        // 28: Frequency Gate
        28 => match row {
            0 => lin(-80.0, 0.0, -40.0),         // Threshold (dB)
            1 => exp(0.001, 0.2, 0.1),           // Attack (s)
            2 => lin(0.0, 0.5, 0.02),            // Hold (s)
            3 => exp(0.04, 3.0, 0.12),           // Release (s)
            4 => lin(-80.0, 0.0, -80.0),         // Exp Thresh (dB)
            5 => lin(0.1, 1.0, 1.0),             // Ratio
            6 => exp(20.0, 5000.0, 20.0),        // Low Cut (Hz)
            7 => exp(100.0, 20_000.0, 20_000.0), // Hi Cut (Hz)
            _ => None,
        },
        // 29: Punch Exciter 361
        29 => match row {
            0 | 2 | 3 => lin(0.0, 100.0, 50.0), // Dry / Compression / Wet (%)
            1 => int(0.0, 1.0, 0.0),            // Vocal Mod
            4 => lin(-15.0, 15.0, 0.0),         // Out Level (dB)
            _ => None,
        },
        // 30: Tremolo
        30 => match row {
            0 => int(0.0, 2.0, 0.0),     // Waveform
            1 => exp(0.3, 22.2, 1.0),    // Speed (Hz)
            2 => lin(0.0, 10.0, 8.0),    // Intensity
            3 => int(0.0, 15.0, 8.0),    // Synced Speed
            4 | 5 => int(0.0, 1.0, 0.0), // Sync / Panning
            _ => None,
        },
        // 31: 1981 Classic Echo
        31 => match row {
            0 => flr(-40.0, 0.0, 0.0),        // Dry (dB)
            1 => flr(-40.0, 0.0, -12.0),      // Wet (dB)
            2 | 4 => exp(0.01, 1.2, 0.5),     // Delay L/R (s)
            3 | 5 => lin(0.0, 9.0, 3.0),      // Repeat L/R
            6 => lin(-9.0, 9.0, 0.0),         // Bass
            7 => lin(-9.0, 0.0, 0.0),         // Treble
            8 | 9 | 11 => int(0.0, 1.0, 0.0), // Reverse / Sync flags
            10 | 12 => int(0.0, 15.0, 7.0),   // Synced Delay L/R
            13 => lin(-15.0, 15.0, 0.0),      // Output Level (dB)
            _ => None,
        },
        // 32: Auto-Wah
        32 => match row {
            0 | 2 | 3 => lin(0.0, 100.0, 0.0), // Filter / Depth / Sensitivity (%)
            1 => exp(0.3, 22.2, 3.0),          // Speed (Hz)
            4 => exp(0.06, 1.5, 1.0),          // Release (s)
            5 => int(0.0, 2.0, 1.0),           // Mode
            6 | 9 => int(0.0, 1.0, 0.0),       // Polarity / Sync
            7 => flr(-40.0, 12.0, 0.0),        // Level (dB)
            8 => int(0.0, 18.0, 8.0),          // Synced Speed
            _ => None,
        },
        // 33: String Machine Chorus
        33 => match row {
            0 | 1 => lin(0.0, 100.0, 50.0), // Depth / Mix (%)
            2 => lin(-15.0, 15.0, 0.0),     // Out Level (dB)
            _ => None,
        },
        // 34: Limiter Pedal
        34 => match row {
            0..=2 => lin(0.0, 100.0, 50.0), // Sensitivity / Attack / Release (%)
            3 => lin(-24.0, 0.0, -10.0),    // Level (dB)
            4 => int(0.0, 1.0, 0.0),        // Stereo
            _ => None,
        },
        // 35: Chorus
        35 => match row {
            0 => exp(0.4, 4.0, 0.5),        // LFO Speed (Hz)
            1 | 3 => lin(0.0, 100.0, 50.0), // Depth / Stereo (%)
            2 => lin(0.0, 100.0, 65.0),     // Amount (%)
            4 => int(0.0, 18.0, 8.0),       // Synced Speed
            5 => int(0.0, 1.0, 0.0),        // Sync
            _ => None,
        },
        // 36: Vibrato
        36 => match row {
            0 => exp(0.9, 20.0, 2.0),   // LFO Speed (Hz)
            1 => lin(0.0, 100.0, 50.0), // Depth (%)
            2 => lin(0.0, 100.0, 80.0), // Level (%)
            3 => int(0.0, 15.0, 8.0),   // Synced Speed
            4 => int(0.0, 1.0, 0.0),    // Sync
            _ => None,
        },
        // 37: Flanger
        37 => match row {
            0 => exp(0.1, 10.0, 1.0),       // LFO Rate (Hz)
            1..=3 => lin(0.0, 100.0, 50.0), // Range / Color / Intensity (%)
            4 => int(0.0, 18.0, 8.0),       // Synced Speed
            5 => int(0.0, 1.0, 0.0),        // Sync
            6 => flr(-40.0, 12.0, 0.0),     // Output Level (dB)
            _ => None,
        },
        // 38: Dimension T
        38 => match row {
            0..=3 => int(0.0, 1.0, 0.0), // Dimension 1..4 On/Off
            _ => None,
        },
        // 39: Tape Delay
        39 => match row {
            0 => exp(0.05, 2.7, 0.5),   // Time (s)
            1 => lin(0.0, 100.0, 25.0), // Repeat (%)
            2 => lin(0.0, 0.5, 0.0),    // Spread (s)
            3 => lin(0.0, 100.0, 0.0),  // Wow/Flutter (%)
            4 => lin(0.0, 100.0, 30.0), // Dist (%)
            5 => lin(0.0, 100.0, 20.0), // Mix (%)
            6 => flr(-40.0, 12.0, 0.0), // Level (dB)
            7 | 8 | 10 | 12 => int(0.0, 1.0, 0.0),
            9 => int(0.0, 15.0, 7.0),  // Synced Time
            11 => int(0.0, 11.0, 0.0), // Synced Spread
            _ => None,
        },
        // 40: Comp 76
        40 => match row {
            0 => flr(-48.0, 0.0, -20.0),  // Input Gain (dB)
            1 => flr(-36.0, 12.0, 0.0),   // Output Level (dB)
            2 => lin(0.0, 7.0, 4.666_67), // Attack Time (1176 knob 0..7)
            3 => lin(0.0, 7.0, 2.333_33), // Release Time (1176 knob 0..7)
            4 => int(0.0, 4.0, 0.0),      // Ratio (4/8/12/20/All)
            5 => lin(0.0, 100.0, 100.0),  // Mix (%)
            _ => None,
        },
        // 41: Comp 670
        41 => match row {
            0 | 4 => lin(-6.0, 14.0, 0.0), // L/Mid & R/Side Gain (dB)
            1 | 5 => lin(0.0, 10.0, 0.0),  // Threshold (0..10)
            2 | 6 => lin(0.0, 10.0, 5.0),  // DC Threshold (0..10)
            3 | 7 => int(0.0, 5.0, 1.0),   // Time Constant (1..6)
            8 => lin(0.0, 100.0, 100.0),   // Mix (%)
            9 => lin(-15.0, 15.0, 0.0),    // Level (dB)
            10 => int(0.0, 1.0, 1.0),      // Stereo / Mid-Side
            _ => None,
        },
        // 42: EQ84
        42 => match row {
            0 => lin(-12.0, 12.0, 0.0),                 // Level (dB)
            1 | 4 | 8 | 11 | 13 => lin(0.0, 1.0, 0.0),  // Stepped freq selectors
            2 | 5 | 9 => lin(-15.0, 15.0, 0.0),         // High / Mid / Low Gain (dB)
            6 => int(0.0, 1.0, 0.0),                    // Mid Q (Low / High)
            3 | 7 | 10 | 12 | 14 => int(0.0, 1.0, 1.0), // Band Mutes & Filter Bypasses
            _ => None,
        },
        // 43: Fat Muff
        43 => match row {
            0 => lin(0.0, 10.0, 5.0), // Drive
            1 => lin(0.0, 10.0, 5.0), // Tone
            2 => lin(0.0, 10.0, 8.0), // Level
            _ => None,
        },
        // 44: Compressor/Limiter
        44 => match row {
            0 => lin(0.0, -48.0, -10.0), // Threshold (dB, inverted: 0 -> 0 dB, 1 -> -48 dB)
            1 => lin(1.5, 13.0, 5.0),    // Ratio (> 10 switches to Limiter)
            2 => exp(0.0001, 0.05, 0.01), // Attack (s)
            3 => exp(0.05, 1.0, 0.1),    // Release (s)
            4 => lin(0.0, 20.0, 0.0),    // Makeup (dB)
            5 => int(0.0, 1.0, 0.0),     // Auto-Makeup
            _ => None,
        },
        _ => None,
    }
}

/// Evaluates parameter `row` of built-in effect `id` at normalised `x` (`0..=1`).
#[must_use]
pub fn param_value(id: u32, row: u32, x: f32) -> Option<f32> {
    let (curve, _) = param_spec(id, row)?;
    Some(curve.eval(x))
}

/// Quarter-note beat ladder for 19-step LFO sync selectors (`unit 31`).
const SYNC_LFO_19: [f32; 19] = [
    16.0,
    12.0,
    8.0,
    6.0,
    4.0,
    3.0,
    8.0 / 3.0,
    2.0,
    1.5,
    4.0 / 3.0,
    1.0,
    0.75,
    2.0 / 3.0,
    0.5,
    0.375,
    1.0 / 3.0,
    0.25,
    0.125,
    1.0 / 16.0,
];

/// Quarter-note beat ladder for 16-step delay/tremolo sync selectors (`unit 33` / `35`).
const SYNC_DELAY_16: [f32; 16] = [
    4.0,
    3.0,
    8.0 / 3.0,
    2.0,
    1.5,
    4.0 / 3.0,
    1.0,
    0.75,
    2.0 / 3.0,
    0.5,
    0.375,
    1.0 / 3.0,
    0.25,
    0.1875,
    1.0 / 6.0,
    0.125,
];

fn ladder_pick(table: &[f32], idx: f32) -> f32 {
    let i = (idx.round().max(0.0) as usize).min(table.len().saturating_sub(1));
    table.get(i).copied().unwrap_or(1.0)
}

fn slot_val(slot: &EffectSlot, id: u32, row: u32) -> f32 {
    let raw = slot
        .params
        .iter()
        .find(|(k, _)| *k == row)
        .map(|(_, v)| (*v as f32).clamp(0.0, 1.0));
    let Some((curve, def)) = param_spec(id, row) else {
        return 0.0;
    };
    raw.map_or(def, |x| curve.eval(x))
}

/// Extracts full 10-band EQ parameters (`id == 10`), including slope, M/S, and Solo.
#[must_use]
pub fn eq10_params(slot: &EffectSlot) -> Eq10Params {
    let val = |row: u32| slot_val(slot, 10, row);
    let band = |b: u32| {
        let base = b * 13;
        EqBandSpec {
            mode: val(base) as u8,
            gain_db: val(base + 1),
            hz: val(base + 2),
            q: val(base + 3),
            slope: val(base + 4) as u8,
            side_mode: val(base + 5) as u8,
            side_gain_db: val(base + 6),
            side_hz: val(base + 7),
            side_q: val(base + 8),
            side_slope: val(base + 9) as u8,
            mid_side: val(base + 10) >= 0.5,
            solo: val(base + 11) >= 0.5,
            active: val(base + 12) < 0.5,
        }
    };
    Eq10Params {
        bands: [
            band(0),
            band(1),
            band(2),
            band(3),
            band(4),
            band(5),
            band(6),
            band(7),
            band(8),
            band(9),
        ],
        output_db: val(130),
    }
}

/// Extracts full Frequency Gate parameters (`id == 3` / `28`).
#[must_use]
pub fn gate_params(slot: &EffectSlot) -> GateParams {
    let val = |row: u32| slot_val(slot, 28, row);
    GateParams {
        threshold_db: val(0),
        attack_ms: val(1) * 1000.0,
        hold_ms: val(2) * 1000.0,
        release_ms: val(3) * 1000.0,
        exp_threshold_db: val(4),
        ratio: val(5),
        low_cut_hz: val(6),
        hi_cut_hz: val(7),
        sidechain: slot.sidechain.clone(),
    }
}

/// Extracts full Auto-Wah parameters (`id == 32`).
#[must_use]
pub fn autowah_params(slot: &EffectSlot) -> AutoWahParams {
    let val = |row: u32| slot_val(slot, 32, row);
    let mode = match val(5) as u8 {
        0 => AutoWahMode::LowPass,
        2 => AutoWahMode::HighPass,
        _ => AutoWahMode::BandPass,
    };
    let synced_speed_idx = val(8) as u8;
    let sync = val(9) >= 0.5;
    AutoWahParams {
        filter_pct: val(0),
        speed_hz: val(1),
        depth_pct: val(2),
        sensitivity_pct: val(3),
        release_s: val(4),
        mode,
        invert_polarity: val(6) >= 0.5,
        level_db: val(7),
        synced_speed_idx,
        sync,
        synced_beats: sync.then(|| ladder_pick(&SYNC_LFO_19, f32::from(synced_speed_idx))),
    }
}

/// Extracts full Tremolo parameters (`id == 30`), including waveform and stereo panning.
#[must_use]
pub fn tremolo_params(slot: &EffectSlot) -> TremoloParams {
    let val = |row: u32| slot_val(slot, 30, row);
    let waveform = match val(0) as u8 {
        1 => TremoloWave::Triangle,
        2 => TremoloWave::Square,
        _ => TremoloWave::Sine,
    };
    let synced_speed_idx = val(3) as u8;
    let sync = val(4) >= 0.5;
    TremoloParams {
        waveform,
        speed_hz: val(1),
        intensity: val(2),
        synced_speed_idx,
        sync,
        synced_beats: sync.then(|| ladder_pick(&SYNC_DELAY_16, f32::from(synced_speed_idx))),
        panning: val(5) >= 0.5,
    }
}

/// Extracts full Multiband Compressor parameters (`id == 12`).
#[must_use]
pub fn multiband_params(slot: &EffectSlot) -> MultibandCompParams {
    let val = |row: u32| slot_val(slot, 12, row);
    let band = |b: u32| MultibandBand {
        drive_db: val(5 + b * 5),
        attack_ms: val(5 + b * 5 + 1) * 1000.0,
        release_ms: val(5 + b * 5 + 2) * 1000.0,
        ratio: val(5 + b * 5 + 3),
        level_db: val(5 + b * 5 + 4),
        solo: val(25 + b) >= 0.5,
    };
    MultibandCompParams {
        crossovers_hz: [val(0), val(1), val(2)],
        master_gain_db: val(3),
        master_level_db: val(4),
        bands: [band(0), band(1), band(2), band(3)],
        mix: (val(29) / 100.0).clamp(0.0, 1.0),
        sidechain_hz: val(30),
        sidechain: slot.sidechain.clone(),
    }
}

/// Translates `slot` into a serial chain of KONTRA units (empty for slot type 0).
/// Multi-stage units such as 10-band EQ (`> 4` bands or multi-pole pass filters),
/// 5-band SD2 EQ, 5-band EQ84, and Bitcrusher+Drive expand into chained IR stages
/// so no active band is silently dropped.
#[must_use]
pub fn effect_chain(slot: &EffectSlot) -> Vec<(ir::Effect, Option<String>)> {
    if let Some(chain) = sd2_chain(slot) {
        return chain;
    }
    let id = canonical(slot.id);
    if id == 0 {
        return Vec::new();
    }
    let Some((name, class)) = unit(id) else {
        return effect(slot).into_iter().collect();
    };
    let val = |row: u32| slot_val(slot, id, row);
    match (class, id) {
        (Class::Eq, 42) => eq84_chain(&val, !slot.active),
        (Class::Eq, _) => eq10_chain(slot, !slot.active),
        (Class::Delay, 31) if val(6).abs() > 0.01 || val(7).abs() > 0.01 => {
            let Some((delay_fx, note)) = effect(slot) else {
                return Vec::new();
            };
            let stage = [
                if val(6).abs() > 0.01 {
                    bell(ir::Shape::LowShelf, val(6), 120.0, 0.7)
                } else {
                    ir::Bell::FLAT
                },
                if val(7).abs() > 0.01 {
                    bell(ir::Shape::HighShelf, val(7), 4500.0, 0.7)
                } else {
                    ir::Bell::FLAT
                },
                ir::Bell::FLAT,
                ir::Bell::FLAT,
            ];
            let eq = ir::Effect {
                kind: ir::EffectKind::Eq(stage),
                bypass: !slot.active,
                output: 1.0,
                dry: 0.0,
            };
            vec![(delay_fx, note), (eq, None)]
        }
        (Class::Crush, _) if val(3) > 0.0 => {
            let shaper = ir::Effect {
                kind: ir::EffectKind::Shaper(ir::Shaper {
                    pre_lowpass_hz: None,
                    curve: ir::DriveCurve::Tanh(db_to_gain(val(3) * 2.4)),
                    lowpass_hz: None,
                    highpass_hz: None,
                    sections: ir::Sections::NONE,
                }),
                bypass: !slot.active,
                output: 1.0,
                dry: 0.0,
            };
            let Some(crush) = effect(slot) else {
                return Vec::new();
            };
            vec![(shaper, None), crush]
        }
        (Class::Transient, _) if slot.sidechain.is_some() => {
            // SD2 Sonalksis Transient (effect 5 / 15) supports an external sidechain
            // key (e.g. `InsideOut.s20` sustain-gating and `ReverseGating.s20`
            // attack-ducking keyed off Bus 16). Since `ir::Transient` has no
            // external detector input yet, pair the shaper with a sidechain-keyed
            // `ir::Compressor` (attack cut / reverse-gate ducking) or `ir::Gate`
            // (sustain cut / transient-keyed gating) that `translate::resolve_sidechains`
            // wires to the resolved external bus.
            let attack_db = val(0);
            let sustain_db = val(1);
            let bypass = !slot.active;
            if attack_db < -0.5 {
                let shaper = ir::Effect {
                    kind: ir::EffectKind::Transient(ir::Transient {
                        attack: 0.0,
                        sustain: sustain_db.max(0.0) * (115.0 / 24.0),
                        gain_db: 0.0,
                        clip: false,
                    }),
                    bypass,
                    output: 1.0,
                    dry: 0.0,
                };
                let duck = ir::Effect {
                    kind: ir::EffectKind::Compressor(ir::Compressor {
                        threshold_db: -24.0,
                        ratio: (1.0 + (-attack_db) * 0.4).clamp(1.5, 10.0),
                        knee_db: 3.0,
                        attack_ms: 1.0,
                        release_ms: 45.0,
                        makeup_db: 0.0,
                        makeup_slope: 0.0,
                        link: true,
                        link_mode: ir::CompLinkMode::StereoMax,
                        detector: ir::Detector::Input,
                        mix: 1.0,
                        sidechain_hz: None,
                        sidechain_bus: None,
                    }),
                    bypass,
                    output: 1.0,
                    dry: 0.0,
                };
                vec![(shaper, None), (duck, None)]
            } else if sustain_db < -0.5 {
                let shaper = ir::Effect {
                    kind: ir::EffectKind::Transient(ir::Transient {
                        attack: attack_db.max(0.0) * (120.0 / 15.0),
                        sustain: 0.0,
                        gain_db: 0.0,
                        clip: false,
                    }),
                    bypass,
                    output: 1.0,
                    dry: 0.0,
                };
                let gate = ir::Effect {
                    kind: ir::EffectKind::Gate(ir::Gate {
                        threshold_db: -28.0,
                        exp_threshold_db: -48.0,
                        ratio: 4.0,
                        range_db: sustain_db.clamp(-80.0, -1.0),
                        hysteresis_db: 2.0,
                        attack_ms: 0.5,
                        hold_ms: 25.0,
                        release_ms: 80.0,
                        sc_hpf_hz: None,
                        sc_lpf_hz: None,
                        link: true,
                        mix: 1.0,
                        sidechain_bus: None,
                    }),
                    bypass,
                    output: 1.0,
                    dry: 0.0,
                };
                vec![(shaper, None), (gate, None)]
            } else {
                let Some(transient) = effect(slot) else {
                    return Vec::new();
                };
                let gate = ir::Effect {
                    kind: ir::EffectKind::Gate(ir::Gate {
                        threshold_db: -30.0,
                        exp_threshold_db: -50.0,
                        ratio: 2.0,
                        range_db: -6.0,
                        hysteresis_db: 2.0,
                        attack_ms: 1.0,
                        hold_ms: 40.0,
                        release_ms: 120.0,
                        sc_hpf_hz: None,
                        sc_lpf_hz: None,
                        link: true,
                        mix: 1.0,
                        sidechain_bus: None,
                    }),
                    bypass,
                    output: 1.0,
                    dry: 0.0,
                };
                vec![transient, (gate, None)]
            }
        }
        _ => {
            let _ = name;
            effect(slot).into_iter().collect()
        }
    }
}

/// One slot as a KONTRA unit; `None` for an empty slot (type 0). The
/// string, when set, names what is approximated or not carried.
#[must_use]
pub fn effect(slot: &EffectSlot) -> Option<(ir::Effect, Option<String>)> {
    if let Some(legacy) = sd2(slot) {
        return Some(legacy);
    }
    let id = canonical(slot.id);
    if id == 0 {
        return None;
    }
    let Some((name, class)) = unit(id) else {
        let what = if id == 6 {
            "external plugin".to_owned()
        } else {
            format!("unknown effect type {id}")
        };
        return Some((placeholder(ir::EffectKind::Other, slot), Some(what)));
    };
    let raw = |row: u32| -> Option<f32> {
        slot.params
            .iter()
            .find(|(k, _)| *k == row)
            .map(|(_, v)| (*v as f32).clamp(0.0, 1.0))
    };
    let val = |row: u32| -> f32 {
        let Some((curve, def)) = param_spec(id, row) else {
            return 0.0;
        };
        raw(row).map_or(def, |x| curve.eval(x))
    };
    let mut note: Option<String> = None;
    let (kind, output, dry) = match (class, id) {
        (Class::Eq, 42) => (eq84(&val), db_to_gain(val(0)), 0.0),
        (Class::Eq, _) => (eq(&val), db_to_gain(val(130)), 0.0),
        (Class::Compressor, _) => {
            if id == 41 {
                let r_differs = (val(0) - val(4)).abs() > 1e-3
                    || (val(1) - val(5)).abs() > 1e-3
                    || (val(3) - val(7)).abs() > 0.5;
                if r_differs || val(10) < 0.5 {
                    note = Some(format!(
                        "{name}: dual/mid-side channel compression collapsed to linked compressor"
                    ));
                }
            }
            compressor(id, &val)
        }
        (Class::MultibandComp, _) => {
            let mb = multiband_params(slot);
            let make_band = |b: &MultibandBand| ir::MultibandBand {
                threshold_db: (-12.0 - b.drive_db).clamp(-60.0, 0.0),
                ratio: b.ratio.max(1.0),
                knee_db: 3.0,
                attack_ms: b.attack_ms.max(0.1),
                release_ms: b.release_ms.max(1.0),
                makeup_db: mb.master_gain_db,
                gain_db: b.level_db,
                bypass: false,
                solo: b.solo,
            };
            let mid = MultibandBand {
                drive_db: 0.5 * (mb.bands[1].drive_db + mb.bands[2].drive_db),
                attack_ms: 0.5 * (mb.bands[1].attack_ms + mb.bands[2].attack_ms),
                release_ms: 0.5 * (mb.bands[1].release_ms + mb.bands[2].release_ms),
                ratio: 0.5 * (mb.bands[1].ratio + mb.bands[2].ratio),
                level_db: 0.5 * (mb.bands[1].level_db + mb.bands[2].level_db),
                solo: mb.bands[1].solo || mb.bands[2].solo,
            };
            let kind = ir::EffectKind::MultibandComp(ir::MultibandComp {
                low_hz: mb.crossovers_hz[0].max(20.0),
                high_hz: mb.crossovers_hz[2].max(mb.crossovers_hz[0] + 40.0),
                output_db: mb.master_level_db,
                mix: mb.mix,
                bands: [
                    make_band(&mb.bands[0]),
                    make_band(&mid),
                    make_band(&mb.bands[3]),
                ],
                sidechain_hz: (mb.sidechain_hz > 20.5).then_some(mb.sidechain_hz),
                sidechain_bus: None,
            });
            (kind, 1.0, 0.0)
        }
        (Class::Gate, _) => {
            let gp = gate_params(slot);
            let kind = ir::EffectKind::Gate(ir::Gate {
                threshold_db: gp.threshold_db,
                exp_threshold_db: gp.exp_threshold_db,
                ratio: (1.0 / gp.ratio.max(0.05)).clamp(1.0, 20.0),
                range_db: -80.0,
                hysteresis_db: 2.0,
                attack_ms: gp.attack_ms.max(0.1),
                hold_ms: gp.hold_ms.max(0.0),
                release_ms: gp.release_ms.max(1.0),
                sc_hpf_hz: (gp.low_cut_hz > 20.5).then_some(gp.low_cut_hz),
                sc_lpf_hz: (gp.hi_cut_hz < 19_900.0).then_some(gp.hi_cut_hz),
                link: true,
                mix: 1.0,
                sidechain_bus: None,
            });
            (kind, 1.0, 0.0)
        }
        (Class::AutoWah, _) => {
            let wp = autowah_params(slot);
            let rate = match wp.synced_beats {
                Some(beats) => ir::Rate::Beats(beats),
                None => ir::Rate::Hz(wp.speed_hz),
            };
            let mode = match wp.mode {
                AutoWahMode::LowPass => ir::AutoWahMode::LowPass,
                AutoWahMode::BandPass => ir::AutoWahMode::BandPass,
                AutoWahMode::HighPass => ir::AutoWahMode::HighPass,
            };
            let base_hz = 120.0 * 20.0f32.powf((wp.filter_pct / 100.0).clamp(0.0, 1.0));
            let kind = ir::EffectKind::AutoWah(ir::AutoWah {
                base_hz,
                depth: (wp.depth_pct / 100.0).clamp(0.0, 1.0),
                sensitivity: (wp.sensitivity_pct / 100.0).clamp(0.0, 1.0),
                attack_ms: 5.0,
                release_ms: (wp.release_s * 1000.0).max(5.0),
                resonance: 0.7,
                level_db: wp.level_db,
                mix: 1.0,
                rate,
                mode,
                invert: wp.invert_polarity,
            });
            (kind, 1.0, 0.0)
        }
        (Class::Limiter, _) => limiter(&val, &raw),
        (Class::Filter, _) => {
            if val(5) >= 0.5 && val(6) > 0.0 {
                note = Some(format!(
                    "{name}: filter modulation (LFO/Env/Seq) not carried"
                ));
            }
            (filter(&val), db_to_gain(val(8)), 0.0)
        }
        (Class::Reverb, _) => {
            if id == 23 {
                note = Some(format!(
                    "{name}: inverse envelope approximated as forward reverb"
                ));
            } else if id == 24 {
                note = Some(format!("{name}: spring dispersion approximated as reverb"));
            }
            reverb(id, &val)
        }
        (Class::Transient, _) => (
            ir::EffectKind::Transient(ir::Transient {
                // SD3 Attack is -15..+15 dB, Sustain is -24..+24 dB; KONTRA's
                // shaper scales +/-120 and +/-115 dB per envelope unit.
                attack: val(0) * (120.0 / 15.0),
                sustain: val(1) * (115.0 / 24.0),
                gain_db: 0.0,
                clip: false,
            }),
            1.0,
            0.0,
        ),
        (Class::Drive, _) => drive(id, &val),
        (Class::Crush, _) => (
            ir::EffectKind::Crush(ir::Crush {
                rate: (val(1) / 44_100.0).clamp(0.0, 1.0),
                bits: (val(0) + 1.0).clamp(1.0, 24.0),
                noise: 0.0,
                noise_tone: 1.0,
                converter: None,
            }),
            1.0,
            0.0,
        ),
        (Class::Delay, _) => delay(id, &val),
        (Class::Phaser, _) => {
            let level = (val(2) / 100.0).clamp(0.0, 1.0);
            let rate = if val(4) >= 0.5 {
                ir::Rate::Beats(ladder_pick(&SYNC_LFO_19, val(3)))
            } else {
                ir::Rate::Hz(val(0))
            };
            (
                ir::EffectKind::Phaser(ir::Phaser {
                    stages: 4,
                    triangle: false,
                    hz: 800.0,
                    spread_hz: 1600.0,
                    exponent: 1.0,
                    feedback: 0.9 * (val(1) / 100.0).clamp(0.0, 1.0),
                    phase: 0.0,
                    rate,
                }),
                level,
                1.0 - level,
            )
        }
        (Class::Chorus, _) => chorus(id, &val),
        (Class::Flanger, _) => {
            let rate = if id == 37 && val(5) >= 0.5 {
                let beats = ladder_pick(&SYNC_LFO_19, val(4));
                let hz = (2.0 / beats).clamp(0.1, 10.0);
                ((hz / 0.1).ln() / 100.0f32.ln()).clamp(0.0, 1.0)
            } else {
                ((val(0) / 0.1).ln() / 100.0f32.ln()).clamp(0.0, 1.0)
            };
            let depth = (val(1) / 100.0).clamp(0.0, 1.0);
            let color = (val(2) / 100.0).clamp(0.0, 1.0);
            let intensity = (val(3) / 100.0).clamp(0.0, 1.0);
            let kind = delays::FLANGER
                .build_kind(&[depth, intensity, rate, 0.5, color, 0.0])
                .unwrap_or(ir::EffectKind::OtherWet);
            let out = db_to_gain(val(6));
            (kind, 0.5 * out, out)
        }
        (Class::Tremolo, _) => {
            let tp = tremolo_params(slot);
            let rate = match tp.synced_beats {
                Some(beats) => ir::Rate::Beats(beats),
                None => ir::Rate::Hz(tp.speed_hz),
            };
            let shape = match tp.waveform {
                TremoloWave::Sine => ir::TremoloShape::Sine,
                TremoloWave::Triangle => ir::TremoloShape::Triangle,
                TremoloWave::Square => ir::TremoloShape::Square,
            };
            let kind = ir::EffectKind::Tremolo(ir::Tremolo {
                shape,
                rate,
                depth: (tp.intensity / 10.0).clamp(0.0, 1.0),
                stereo_phase_deg: if tp.panning { 180.0 } else { 0.0 },
                smooth: 0.25,
                gain: 1.0,
            });
            (kind, 1.0, 0.0)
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
        note,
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

/// Converts decibels to linear gain, muting at or below -144 dB.
fn db_to_gain(db: f32) -> f32 {
    if db <= -144.0 {
        0.0
    } else {
        10f32.powf(db / 20.0)
    }
}

fn bell(shape: ir::Shape, gain: f32, hz: f32, q: f32) -> ir::Bell {
    ir::Bell {
        shape,
        hz: hz.clamp(20.0, 20_000.0),
        q: q.clamp(0.1, 10.0),
        gain_db: gain,
    }
}

/// Picks the closest discrete value from `steps` for a normalised selector `x`.
fn stepped(x: f32, steps: &[f32]) -> f32 {
    if steps.is_empty() {
        return 0.0;
    }
    let idx =
        ((x.clamp(0.0, 1.0) * (steps.len() - 1) as f32).round() as usize).min(steps.len() - 1);
    steps.get(idx).copied().unwrap_or(0.0)
}

/// Converts a single EQ band spec into 1+ IR bells (cascaded pass stages for
/// steep HP/LP slopes, dual shelves for tilt, HP+LP pair for band-pass).
fn eq_band_bells(b: &EqBandSpec) -> Vec<ir::Bell> {
    if !b.active {
        return Vec::new();
    }
    let pass_stages = |slope: u8| -> (usize, f32) {
        match slope {
            0 => (1, 0.5),
            1 => (1, core::f32::consts::FRAC_1_SQRT_2),
            2 | 3 => (2, core::f32::consts::FRAC_1_SQRT_2),
            4 => (3, core::f32::consts::FRAC_1_SQRT_2),
            _ => (4, core::f32::consts::FRAC_1_SQRT_2),
        }
    };
    match b.mode {
        0 => {
            let (n, default_q) = pass_stages(b.slope);
            (0..n)
                .map(|i| {
                    let q = if i == 0 && b.q > 0.71 { b.q } else { default_q };
                    bell(ir::Shape::HighPass, 0.0, b.hz, q)
                })
                .collect()
        }
        1 => {
            let (n, default_q) = pass_stages(b.slope);
            (0..n)
                .map(|i| {
                    let q = if i == 0 && b.q > 0.71 { b.q } else { default_q };
                    bell(ir::Shape::LowPass, 0.0, b.hz, q)
                })
                .collect()
        }
        2 => {
            // Band-pass: HP + LP at `hz` with `q`.
            vec![
                bell(ir::Shape::HighPass, 0.0, b.hz, b.q),
                bell(ir::Shape::LowPass, 0.0, b.hz, b.q),
            ]
        }
        3 => vec![bell(ir::Shape::Peak, -36.0, b.hz, b.q.max(2.0))],
        5 | 8 => vec![bell(ir::Shape::LowShelf, b.gain_db, b.hz, b.q)],
        6 | 9 => vec![bell(ir::Shape::HighShelf, b.gain_db, b.hz, b.q)],
        7 => {
            // Tilt shelf: opposite low/high shelves around pivot `hz`.
            if b.gain_db.abs() <= 0.01 {
                Vec::new()
            } else {
                vec![
                    bell(ir::Shape::LowShelf, -0.5 * b.gain_db, b.hz, 0.7),
                    bell(ir::Shape::HighShelf, 0.5 * b.gain_db, b.hz, 0.7),
                ]
            }
        }
        _ => vec![bell(ir::Shape::Peak, b.gain_db, b.hz, b.q)],
    }
}

fn pack_eq_stages(
    bells: Vec<ir::Bell>,
    bypass: bool,
    output: f32,
    note: Option<String>,
) -> Vec<(ir::Effect, Option<String>)> {
    let active: Vec<ir::Bell> = bells.into_iter().filter(|b| weight(b) > 0.01).collect();
    if active.is_empty() {
        return vec![(
            ir::Effect {
                kind: ir::EffectKind::Eq([ir::Bell::FLAT; 4]),
                bypass,
                output,
                dry: 0.0,
            },
            note,
        )];
    }
    let chunks: Vec<&[ir::Bell]> = active.chunks(4).collect();
    let last = chunks.len() - 1;
    chunks
        .into_iter()
        .enumerate()
        .map(|(i, chunk)| {
            let mut stage = [ir::Bell::FLAT; 4];
            for (dst, src) in stage.iter_mut().zip(chunk) {
                *dst = *src;
            }
            (
                ir::Effect {
                    kind: ir::EffectKind::Eq(stage),
                    bypass,
                    output: if i == last { output } else { 1.0 },
                    dry: 0.0,
                },
                if i == 0 { note.clone() } else { None },
            )
        })
        .collect()
}

fn eq10_chain(slot: &EffectSlot, bypass: bool) -> Vec<(ir::Effect, Option<String>)> {
    let p = eq10_params(slot);
    let mut bells = Vec::new();
    let mut has_ms = false;
    let mut has_solo = false;
    for b in &p.bands {
        if b.active {
            if b.mid_side {
                has_ms = true;
            }
            if b.solo {
                has_solo = true;
            }
            bells.extend(eq_band_bells(b));
        }
    }
    let note = match (has_ms, has_solo) {
        (true, true) => Some("EQ: Mid/Side bands and Solo not carried".to_owned()),
        (true, false) => Some("EQ: Mid/Side side-channel bands not carried".to_owned()),
        (false, true) => Some("EQ: band Solo not carried".to_owned()),
        (false, false) => None,
    };
    pack_eq_stages(bells, bypass, db_to_gain(p.output_db), note)
}

/// The ten-band EQ: up to four bands that change the sound (for single-stage
/// callers; [`effect_chain`] preserves all 10 bands across chained EQ stages).
fn eq(val: &dyn Fn(u32) -> f32) -> ir::EffectKind {
    let bands = (0..10u32).filter_map(|b| {
        let base = b * 13;
        if val(base + 12) >= 0.5 {
            return None;
        }
        let (gain, hz, q) = (val(base + 1), val(base + 2), val(base + 3));
        let (shape, gain_db) = match val(base) as i32 {
            0 => (ir::Shape::HighPass, 0.0),
            1 => (ir::Shape::LowPass, 0.0),
            // Notch: a deep narrow cut.
            3 => (ir::Shape::Peak, -18.0),
            5 | 8 => (ir::Shape::LowShelf, gain),
            6 | 9 => (ir::Shape::HighShelf, gain),
            // Band-pass, peak and tilt: a bell.
            _ => (ir::Shape::Peak, gain),
        };
        Some(bell(shape, gain_db, hz, q))
    });
    ir::EffectKind::Eq(strongest(bands))
}

/// How much a band changes the sound: cuts always do, others by their gain.
fn weight(b: &ir::Bell) -> f32 {
    match b.shape {
        ir::Shape::HighPass | ir::Shape::LowPass => f32::INFINITY,
        _ => b.gain_db.abs(),
    }
}

/// The four bands that change the sound most; flat bands are dropped.
fn strongest(bands: impl Iterator<Item = ir::Bell>) -> [ir::Bell; 4] {
    let mut bands: Vec<ir::Bell> = bands.filter(|b| weight(b) > 0.01).collect();
    bands.sort_by(|a, b| weight(b).total_cmp(&weight(a)));
    let mut out = [ir::Bell::FLAT; 4];
    for (o, b) in out.iter_mut().zip(bands) {
        *o = b;
    }
    out
}

fn sd2_chain(slot: &EffectSlot) -> Option<Vec<(ir::Effect, Option<String>)>> {
    let raw = |row: u32, def: f32| -> f32 {
        slot.params
            .iter()
            .find(|(k, _)| *k == row)
            .map_or(def, |(_, v)| (*v as f32).clamp(0.0, 1.0))
    };
    match slot.id {
        1 => Some(pack_eq_stages(sd2_eq_all(&raw), !slot.active, 1.0, None)),
        2 => Some(vec![(
            ir::Effect {
                kind: ir::EffectKind::Eq(sd2_filter(&raw)),
                bypass: !slot.active,
                output: 1.0,
                dry: 0.0,
            },
            None,
        )]),
        _ => None,
    }
}

/// An SD2 slot (`effect 1` five-band EQ, `effect 2` filter): SD3 converts
/// these into its ten-band EQ with laws of their own (`[ref]`), so they are
/// read here, not as type 10 rows.
fn sd2(slot: &EffectSlot) -> Option<(ir::Effect, Option<String>)> {
    let raw = |row: u32, def: f32| -> f32 {
        slot.params
            .iter()
            .find(|(k, _)| *k == row)
            .map_or(def, |(_, v)| (*v as f32).clamp(0.0, 1.0))
    };
    let (kind, note) = match slot.id {
        1 => (ir::EffectKind::Eq(sd2_eq(&raw)), None),
        2 => (ir::EffectKind::Eq(sd2_filter(&raw)), None),
        _ => return None,
    };
    Some((
        ir::Effect {
            kind,
            bypass: !slot.active,
            output: 1.0,
            dry: 0.0,
        },
        note,
    ))
}

/// A shelf's Q: past 1 it widens less the louder the shelf (SD2 laws).
fn sd2_shelf_q(v: f32, gain_db: f32) -> f32 {
    if v > 1.0 {
        (0.81 * gain_db * gain_db / 225.0 + 0.19) * (v - 1.0) + 1.0
    } else {
        v
    }
}

fn sd2_eq_all(raw: &dyn Fn(u32, f32) -> f32) -> Vec<ir::Bell> {
    let gain = |row: u32| (raw(row, 0.5) - 0.5) * 36.0;
    let low_db = gain(0);
    let low = bell(
        ir::Shape::LowShelf,
        low_db,
        28.0 * 8f32.powf(raw(1, 0.5)) - 1.0,
        sd2_shelf_q(2.34 * raw(2, 0.5) + 0.55, low_db),
    );
    let peak_hz = [
        |x: f32| 20.0 * 600f32.powf(x),
        |x: f32| 20.0 * 1000f32.powf(x),
        |x: f32| 270.0 * (200.0f32 / 3.0).powf(x),
    ];
    let peaks = (0..3u32).zip(peak_hz).map(|(k, hz)| {
        let base = 3 + 3 * k;
        let db = gain(base);
        let q = (0.43 + 0.031_666_7 * db.abs()) * (0.4 + 3.6 * raw(base + 2, 0.5));
        bell(ir::Shape::Peak, db, hz(raw(base + 1, 0.5)), q)
    });
    let high_db = gain(12);
    let high_hz = 1000.0 * (8.9 * (4.0 * 5f32.powf(raw(13, 0.5)) + 1.8).ln() - 10.0);
    let high = bell(
        ir::Shape::HighShelf,
        high_db,
        high_hz,
        sd2_shelf_q(3.24 * raw(14, 0.5) + 0.554, high_db),
    );
    let mut all: Vec<ir::Bell> = std::iter::once(low)
        .chain(peaks)
        .chain(std::iter::once(high))
        .collect();
    all.sort_by(|a, b| weight(b).total_cmp(&weight(a)));
    all
}

/// The SD2 five-band EQ: `[gain, freq, Q]` for a low shelf, three peaks and
/// a high shelf. Gains are -18..18 dB (centre 0); each band has its own
/// frequency law; a peak's Q narrows with its gain.
fn sd2_eq(raw: &dyn Fn(u32, f32) -> f32) -> [ir::Bell; 4] {
    strongest(sd2_eq_all(raw).into_iter())
}

/// The SD2 dual LP/HP filter (`effect 2`, keys `0..=5`): keys `0..=2` are
/// low-pass cutoff, resonance and slope; keys `3..=5` are high-pass cutoff,
/// resonance and slope. Cutoff uses `20 * 1000^x` Hz (`20..20_000` Hz),
/// resonance quantises into four steps (`0..=3`), and slope quantises into
/// 12 / 24 / 36 dB/oct (`1..=3` cascaded 12 dB/oct pass stages).
fn sd2_filter(raw: &dyn Fn(u32, f32) -> f32) -> [ir::Bell; 4] {
    const RES_Q: [f32; 4] = [0.7, 2.0, 5.0, 8.0];
    let res_step = |x: f32| -> usize {
        if x >= 1.0 {
            3
        } else if x > 0.6666 {
            2
        } else if x > 0.3333 {
            1
        } else {
            0
        }
    };
    let slope_stages = |x: f32| -> usize {
        if x >= 1.0 {
            3
        } else if x > 0.5 {
            2
        } else {
            1
        }
    };

    let lp_x = raw(0, 1.0);
    let lp_res = res_step(raw(1, 0.0));
    let lp_active = lp_x < 0.9999 || lp_res > 0;
    let mut lp_n = if lp_active {
        slope_stages(raw(2, 0.0))
    } else {
        0
    };

    let hp_x = raw(3, 0.0);
    let hp_res = res_step(raw(4, 0.0));
    let hp_active = hp_x > 0.0001 || hp_res > 0;
    let mut hp_n = if hp_active {
        slope_stages(raw(5, 0.0))
    } else {
        0
    };

    if lp_n + hp_n > 4 {
        lp_n = lp_n.min(2);
        hp_n = hp_n.min(2);
    }

    let mut out = [ir::Bell::FLAT; 4];
    let mut idx = 0;
    let lp_hz = 20.0 * 1000.0f32.powf(lp_x);
    let lp_q = RES_Q.get(lp_res).copied().unwrap_or(RES_Q[0]);
    for stage in 0..lp_n {
        let q = if stage == 0 {
            lp_q
        } else {
            core::f32::consts::FRAC_1_SQRT_2
        };
        if let Some(slot) = out.get_mut(idx) {
            *slot = bell(ir::Shape::LowPass, 0.0, lp_hz, q);
            idx += 1;
        }
    }
    let hp_hz = 20.0 * 1000.0f32.powf(hp_x);
    let hp_q = RES_Q.get(hp_res).copied().unwrap_or(RES_Q[0]);
    for stage in 0..hp_n {
        let q = if stage == 0 {
            hp_q
        } else {
            core::f32::consts::FRAC_1_SQRT_2
        };
        if let Some(slot) = out.get_mut(idx) {
            *slot = bell(ir::Shape::HighPass, 0.0, hp_hz, q);
            idx += 1;
        }
    }
    out
}

fn eq84_all(val: &dyn Fn(u32) -> f32) -> Vec<ir::Bell> {
    const HIGH_HZ: [f32; 3] = [10_000.0, 12_000.0, 16_000.0];
    const MID_HZ: [f32; 7] = [350.0, 700.0, 1600.0, 3200.0, 4800.0, 7260.0, 10_000.0];
    const LOW_HZ: [f32; 4] = [35.0, 60.0, 110.0, 220.0];
    const HPF_HZ: [f32; 4] = [45.0, 70.0, 160.0, 360.0];
    const LPF_HZ: [f32; 5] = [6000.0, 8000.0, 10_000.0, 14_000.0, 18_000.0];

    let mut out = Vec::new();
    if val(3) < 0.5 {
        out.push(bell(
            ir::Shape::HighShelf,
            val(2),
            stepped(val(1), &HIGH_HZ),
            0.7,
        ));
    }
    if val(7) < 0.5 {
        let q = if val(6) >= 0.5 { 2.0 } else { 0.7 };
        out.push(bell(ir::Shape::Peak, val(5), stepped(val(4), &MID_HZ), q));
    }
    if val(10) < 0.5 {
        out.push(bell(
            ir::Shape::LowShelf,
            val(9),
            stepped(val(8), &LOW_HZ),
            0.7,
        ));
    }
    if val(12) < 0.5 {
        out.push(bell(
            ir::Shape::HighPass,
            0.0,
            stepped(val(11), &HPF_HZ),
            core::f32::consts::FRAC_1_SQRT_2,
        ));
    }
    if val(14) < 0.5 {
        out.push(bell(
            ir::Shape::LowPass,
            0.0,
            stepped(val(13), &LPF_HZ),
            core::f32::consts::FRAC_1_SQRT_2,
        ));
    }
    out
}

fn eq84_chain(val: &dyn Fn(u32) -> f32, bypass: bool) -> Vec<(ir::Effect, Option<String>)> {
    pack_eq_stages(eq84_all(val), bypass, db_to_gain(val(0)), None)
}

/// The EQ84 (Neve 1084): discrete frequency selectors for High, Mid, Low,
/// HPF and LPF, with ±15 dB shelf/peak gains and band mute switches (`[ref]`).
fn eq84(val: &dyn Fn(u32) -> f32) -> ir::EffectKind {
    let mut bands = [ir::Bell::FLAT; 4];
    for (dst, src) in bands.iter_mut().zip(eq84_all(val)) {
        *dst = src;
    }
    ir::EffectKind::Eq(bands)
}

/// 1176 RC attack time in ms from normalised knob position `x` (`0..=1`, `[ref]`).
fn comp76_attack_ms(x: f32) -> f32 {
    let x = x.clamp(0.0, 1.0);
    let r = (30.0f32.powf(x) - 1.0) * 844.828;
    let rem = 24_750.0 - r;
    let r_eff = (r + 1930.0) + (rem * 470.0) / (rem + 470.0);
    1000.0 * 2.2e-7 * r_eff
}

/// 1176 RC release time in ms from normalised knob position `x` (`0..=1`, `[ref]`).
fn comp76_release_ms(x: f32) -> f32 {
    let x = x.clamp(0.0, 1.0);
    let r = (30.0f32.powf(x) - 1.0) * 168_966.0 + 50_000.0;
    let rem = 5_000_000.0 - r;
    let r_eff = r + (rem * 270_000.0) / (rem + 270_000.0);
    1000.0 * 2.2e-7 * r_eff
}

/// The compressors; `(kind, output, dry)`.
fn compressor(id: u32, val: &dyn Fn(u32) -> f32) -> (ir::EffectKind, f32, f32) {
    match id {
        // 11: Classic Compressor
        11 => {
            let sc = val(7);
            let c = ir::Compressor {
                threshold_db: val(0),
                ratio: val(1),
                knee_db: 0.0,
                attack_ms: val(2) * 1000.0,
                release_ms: val(3) * 1000.0,
                makeup_db: val(4),
                makeup_slope: 0.0,
                mix: (val(5) / 100.0).clamp(0.0, 1.0),
                link: true,
                link_mode: ir::CompLinkMode::StereoMax,
                detector: ir::Detector::Input,
                sidechain_hz: (sc > 20.5).then_some(sc),
                sidechain_bus: None,
            };
            (ir::EffectKind::Compressor(c), db_to_gain(val(6)), 0.0)
        }
        // 44: Compressor/Limiter (inverted threshold 0..-48 dB; ratio > 10 -> Limiter)
        44 => {
            let raw_ratio = val(1);
            let ratio = if raw_ratio > 10.0 { 1000.0 } else { raw_ratio };
            let auto_makeup = val(5) >= 0.5;
            let c = ir::Compressor {
                threshold_db: val(0),
                ratio,
                knee_db: 0.0,
                attack_ms: val(2) * 1000.0,
                release_ms: val(3) * 1000.0,
                makeup_db: val(4),
                makeup_slope: if auto_makeup { 0.5 } else { 0.0 },
                mix: 1.0,
                link: true,
                link_mode: ir::CompLinkMode::StereoMax,
                detector: ir::Detector::Input,
                sidechain_hz: None,
                sidechain_bus: None,
            };
            (ir::EffectKind::Compressor(c), 1.0, 0.0)
        }
        // 40: Comp 76 (input drives into fixed threshold; RC attack/release; stepped ratio)
        40 => {
            const RATIOS: [f32; 5] = [4.0, 8.0, 12.0, 20.0, 24.0];
            let input_db = val(0).max(-100.0);
            let out_db = val(1);
            let att_x = (val(2) / 7.0).clamp(0.0, 1.0);
            let rel_x = (val(3) / 7.0).clamp(0.0, 1.0);
            let ratio_idx = (val(4) as usize).min(RATIOS.len() - 1);
            let ratio = RATIOS.get(ratio_idx).copied().unwrap_or(4.0);
            // Input gain drives the signal into a fixed threshold: as a
            // threshold on the dry signal it falls dB for dB as input rises,
            // from 0 dB at the knob's floor (-48 dB) to -48 dB at full input.
            let threshold_db = (-48.0 - input_db).clamp(-96.0, 0.0);
            let c = ir::Compressor {
                threshold_db,
                ratio,
                knee_db: 0.0,
                attack_ms: comp76_attack_ms(att_x),
                release_ms: comp76_release_ms(rel_x),
                makeup_db: 0.0,
                makeup_slope: 0.0,
                mix: (val(5) / 100.0).clamp(0.0, 1.0),
                link: true,
                link_mode: ir::CompLinkMode::StereoMax,
                detector: ir::Detector::Output,
                sidechain_hz: None,
                sidechain_bus: None,
            };
            (ir::EffectKind::Compressor(c), db_to_gain(out_db), 0.0)
        }
        // 41: Comp 670 (Fairchild 670: L/Mid & R/Side gain -6..14 dB, thresh 0..10, 6 time constants)
        _ => {
            const ATT_MS: [f32; 6] = [0.2, 0.2, 0.4, 0.8, 0.4, 0.2];
            const REL_MS: [f32; 6] = [300.0, 800.0, 2000.0, 5000.0, 2000.0, 3000.0];
            let gain_db = 0.5 * (val(0) + val(4));
            let thresh_knob = 0.5 * (val(1) + val(5));
            let dc_bias = 0.5 * (val(2) + val(6)); // 0..10: higher softens knee/ratio
            let tc = ((0.5 * (val(3) + val(7))).round() as usize).min(5);
            let ratio = (2.0 + 0.4 * dc_bias).clamp(2.0, 8.0);
            let link = val(10) >= 0.5;
            let c = ir::Compressor {
                threshold_db: (-3.0 * thresh_knob - gain_db).clamp(-60.0, 0.0),
                ratio,
                knee_db: (2.0 + 0.8 * dc_bias).clamp(2.0, 12.0),
                attack_ms: ATT_MS.get(tc).copied().unwrap_or(0.2),
                release_ms: REL_MS.get(tc).copied().unwrap_or(800.0),
                makeup_db: gain_db,
                makeup_slope: 0.0,
                mix: (val(8) / 100.0).clamp(0.0, 1.0),
                link,
                link_mode: if link {
                    ir::CompLinkMode::StereoMax
                } else {
                    ir::CompLinkMode::Unlinked
                },
                detector: ir::Detector::Output,
                sidechain_hz: None,
                sidechain_bus: None,
            };
            (ir::EffectKind::Compressor(c), db_to_gain(val(9)), 0.0)
        }
    }
}

/// Type 34: Limiter Pedal (Sensitivity, RC Attack/Release, Level -24..0 dB).
fn limiter(
    val: &dyn Fn(u32) -> f32,
    raw: &dyn Fn(u32) -> Option<f32>,
) -> (ir::EffectKind, f32, f32) {
    let sens = val(0) / 100.0;
    let att_x = raw(1).unwrap_or(0.5);
    let rel_x = raw(2).unwrap_or(0.5);
    // Exact RC attack/release scaling from the pedal detector (`[ref]`).
    let a30 = 30.0f32.powf(att_x) - 1.0;
    let att_ms =
        ((3.379_31e-7 * a30 + 2.01e-5) / (0.033_793_1 * a30 + 0.01) * 1e6).clamp(0.1, 100.0);
    let r30 = 30.0f32.powf(rel_x) - 1.0;
    let rel_ms = ((r30 * 16_896.6 + 15_000.0) / 15_000.0 * 30.0).clamp(10.0, 2000.0);
    (
        ir::EffectKind::Limiter(ir::Limiter {
            input_db: 24.0 * sens,
            ceiling_db: -0.3,
            release_ms: rel_ms,
            knee_db: 0.0,
            attack_ms: att_ms,
            smooth_ms: 0.0,
            slow: 0.0,
            lookahead_ms: 0.0,
            clip: false,
        }),
        db_to_gain(val(3)),
        0.0,
    )
}

fn filter(val: &dyn Fn(u32) -> f32) -> ir::EffectKind {
    let pass = match val(3) as i32 {
        1 => ir::Pass::High,
        2 => ir::Pass::Band,
        3 => ir::Pass::Notch,
        _ => ir::Pass::Low,
    };
    let q = val(1).max(0.2);
    let k = (1.0 / q).clamp(0.05, 2.0);
    let poles = val(2) as i32;
    ir::EffectKind::Filter(ir::Filter {
        pass,
        hz: val(0),
        stages: if poles >= 2 { 2 } else { 1 },
        ladder: None,
        damping: [k; 3],
        gain: if pass == ir::Pass::Band { k } else { 1.0 },
        band_2v1: false,
        octaves: 1000f32.log2(),
        q_octaves: 0.0,
    })
}

fn reverb(id: u32, val: &dyn Fn(u32) -> f32) -> (ir::EffectKind, f32, f32) {
    match id {
        // 14: 1981 Classic Reverb (Dry/Wet in dB, Decay 0..9, Pre-Delay 0..0.1 s, Level -15..15 dB)
        14 => {
            let decay = val(2);
            let seconds = 0.4 * 25.0f32.powf(decay / 9.0);
            let high_cut_hz = (12_000.0 * 2.0f32.powf(val(4) / 3.0)).clamp(1500.0, 18_000.0);
            let r = ir::Reverb {
                seconds,
                size: 1.0,
                network: None,
                damping: 0.3,
                diffusion: 0.8,
                predelay_ms: val(3) * 1000.0,
                high_cut_hz,
                low_shelf_db: 0.0,
                stereo: 1.0,
                modulation_ms: 0.0,
                modulation_hz: 0.0,
            };
            let level = db_to_gain(val(5));
            let wet = db_to_gain(val(1));
            let dry = db_to_gain(val(0));
            (ir::EffectKind::Reverb(r), wet * level, dry * level)
        }
        // 20: Plate Reverb, 22: Hall Reverb (shared row layout)
        20 | 22 => {
            let color = val(4); // 0.25..4 exp
            let r = ir::Reverb {
                seconds: val(0),
                size: (val(1) / 100.0).clamp(0.1, 1.0),
                network: (id == 20).then_some(ir::Network::Plate),
                damping: (1.0 - (color / 4.0)).clamp(0.0, 1.0),
                diffusion: (val(2) / 100.0).clamp(0.0, 1.0),
                predelay_ms: val(7) * 1000.0,
                high_cut_hz: (6000.0 * color).clamp(1500.0, 18_000.0),
                low_shelf_db: 0.0,
                stereo: 1.0,
                modulation_ms: 0.0,
                modulation_hz: 0.0,
            };
            let wet = (val(5) / 100.0).clamp(0.0, 1.0);
            let level = (val(6) / 100.0).clamp(0.0, 1.0);
            (ir::EffectKind::Reverb(r), wet * level, (1.0 - wet) * level)
        }
        // 21: Room Reverb
        21 => {
            let damp_hz = val(4);
            let damping =
                (1.0 - ((damp_hz / 1500.0).ln() / (18_000.0f32 / 1500.0).ln())).clamp(0.0, 1.0);
            let r = ir::Reverb {
                seconds: val(0),
                size: (val(9) / 100.0).clamp(0.1, 1.0),
                network: None,
                damping,
                diffusion: (val(1) / 100.0).clamp(0.0, 1.0),
                predelay_ms: val(6) * 1000.0,
                high_cut_hz: val(10).clamp(720.0, 18_000.0),
                low_shelf_db: 0.0,
                stereo: 1.0,
                modulation_ms: (val(13) / 100.0) * 4.0,
                modulation_hz: (val(12) / 100.0) * 2.0,
            };
            let wet = (val(3) / 100.0).clamp(0.0, 1.0);
            let level = (val(5) / 100.0).clamp(0.0, 1.0);
            (ir::EffectKind::Reverb(r), wet * level, (1.0 - wet) * level)
        }
        // 23: Inverse Reverb
        23 => {
            let r = ir::Reverb {
                seconds: val(0),
                size: 1.0,
                network: None,
                damping: 0.2,
                diffusion: (val(1) / 100.0).clamp(0.0, 1.0),
                predelay_ms: val(4) * 1000.0,
                high_cut_hz: val(2).clamp(720.0, 18_000.0),
                low_shelf_db: 0.0,
                stereo: 1.0,
                modulation_ms: 0.0,
                modulation_hz: 0.0,
            };
            let wet = (val(3) / 100.0).clamp(0.0, 1.0);
            let level = (val(6) / 100.0).clamp(0.0, 1.0);
            (ir::EffectKind::Reverb(r), wet * level, (1.0 - wet) * level)
        }
        // 24: Spring Reverb
        _ => {
            let bright = (val(1) / 100.0).clamp(0.0, 1.0);
            let r = ir::Reverb {
                seconds: val(0),
                size: 0.5,
                network: None,
                damping: 1.0 - bright,
                diffusion: 0.6,
                predelay_ms: val(5) * 1000.0,
                high_cut_hz: 2000.0 * 9.0f32.powf(bright),
                low_shelf_db: 0.0,
                stereo: 1.0,
                modulation_ms: 0.0,
                modulation_hz: 0.0,
            };
            let wet = (val(2) / 100.0).clamp(0.0, 1.0);
            let level = db_to_gain(val(4));
            (ir::EffectKind::Reverb(r), wet * level, (1.0 - wet) * level)
        }
    }
}

fn drive(id: u32, val: &dyn Fn(u32) -> f32) -> (ir::EffectKind, f32, f32) {
    match id {
        // 16: Punch Exciter 180 (Dolby-A style HF compression/excitation)
        16 => {
            let wet = (val(0) / 100.0).clamp(0.0, 1.0);
            let comp = (val(1) / 100.0).clamp(0.0, 1.0);
            let lvl = db_to_gain(val(2));
            let k = ir::EffectKind::ColorSat(ir::ColorSat {
                character: 2,
                boost: true,
                drive: comp,
                boost_db: 6.0 * comp,
                bass_saver: 1.0,
                lpf_hz: 18_000.0,
                hpf_hz: 2400.0,
                bass_db: 0.0,
                mid_db: 0.0,
                mid_hz: 4000.0,
                mid_q: 0.7,
                treble_db: 6.0 * comp,
                mix: wet,
            });
            (k, lvl, 0.0)
        }
        // 29: Punch Exciter 361 (Dry %, Compression %, Wet %, Vocal Mod, Out Level)
        29 => {
            let dry_pct = (val(0) / 100.0).clamp(0.0, 1.0);
            let comp = (val(2) / 100.0).clamp(0.0, 1.0);
            let wet_pct = (val(3) / 100.0).clamp(0.0, 1.0);
            let vocal = val(1) >= 0.5;
            let lvl = db_to_gain(val(4));
            let k = ir::EffectKind::ColorSat(ir::ColorSat {
                character: 2,
                boost: vocal,
                drive: comp,
                boost_db: if vocal { 6.0 } else { 3.0 } * comp,
                bass_saver: 1.0,
                lpf_hz: 18_000.0,
                hpf_hz: if vocal { 1500.0 } else { 2500.0 },
                bass_db: 0.0,
                mid_db: if vocal { 4.0 * comp } else { 0.0 },
                mid_hz: 2800.0,
                mid_q: 0.8,
                treble_db: 6.0 * comp,
                mix: (wet_pct / (wet_pct + dry_pct).max(1e-4)).clamp(0.0, 1.0),
            });
            (k, lvl * (wet_pct + dry_pct).clamp(0.0, 2.0), 0.0)
        }
        // 17: Tape Simulator (Drive 0..18 dB, Bias 0..100%, Speed 3.75..30 ips, Level -15..15 dB)
        17 => {
            let ips = val(2).clamp(3.75, 30.0);
            // Tape HF rolloff rises with tape speed (3.75 ips ~8 kHz .. 30 ips ~20 kHz).
            let lp_hz = (8000.0 + (ips - 3.75) * (12_000.0 / 26.25)).clamp(6000.0, 20_000.0);
            let bias_drive = 1.0 + (val(1) / 100.0 - 0.5) * 0.4;
            let k = ir::EffectKind::Shaper(ir::Shaper {
                pre_lowpass_hz: None,
                curve: ir::DriveCurve::Tanh(db_to_gain(val(0)) * bias_drive),
                lowpass_hz: Some(lp_hz),
                highpass_hz: None,
                sections: ir::Sections::NONE,
            });
            (k, db_to_gain(val(5)), 0.0)
        }
        // 19: Valve Distortion Box (Drive, Overdrive, Dist Type 0..9, Bias 1..11, LPF, Out)
        19 => {
            let boost = if val(1) >= 0.5 { 12.0 } else { 0.0 };
            let bias_gain = (0.7 + 0.1 * val(3)).clamp(0.5, 2.0);
            let amt = db_to_gain((val(0) + boost).max(0.0)) * bias_gain;
            let curve = match val(2) as i32 {
                1 | 2 => ir::DriveCurve::Soft((amt / 8.0).clamp(0.1, 1.0)),
                3 | 4 => ir::DriveCurve::Atan(amt),
                5 | 6 => ir::DriveCurve::Saturate(amt),
                7 | 8 => ir::DriveCurve::Sine(amt.min(3.0)),
                9 => ir::DriveCurve::Fold(amt.min(3.0)),
                _ => ir::DriveCurve::Tanh(amt),
            };
            let lp = match val(4) as i32 {
                1 => Some(7000.0),
                2 => Some(4000.0),
                _ => None,
            };
            let k = ir::EffectKind::Shaper(ir::Shaper {
                pre_lowpass_hz: None,
                curve,
                lowpass_hz: lp,
                highpass_hz: None,
                sections: ir::Sections::NONE,
            });
            (k, db_to_gain(val(5)), 0.0)
        }
        // 43: Fat Muff (Drive/Tone 0..10; Level row 2 is a 30 dB log taper:
        // 0.6 * 10^(1.5 * (x - 1)), i.e. 0.6 * db_to_gain(30 * (x - 1))).
        43 => {
            let d = (val(0) / 10.0).clamp(0.0, 1.0);
            let tone = (val(1) / 10.0).clamp(0.0, 1.0);
            let x = (val(2) / 10.0).clamp(0.0, 1.0);
            let lvl = 0.6 * db_to_gain(30.0 * (x - 1.0));
            let k = ir::EffectKind::Shaper(ir::Shaper {
                pre_lowpass_hz: None,
                curve: ir::DriveCurve::Tanh(db_to_gain(36.0 * d)),
                lowpass_hz: Some(800.0 * 20.0f32.powf(tone)),
                highpass_hz: None,
                sections: ir::Sections::NONE,
            });
            (k, lvl, 0.0)
        }
        // 25: Distortion (Drive/Tone/Level 0..10)
        _ => {
            let d = (val(0) / 10.0).clamp(0.0, 1.0);
            let tone = (val(1) / 10.0).clamp(0.0, 1.0);
            let lvl = (val(2) / 10.0).clamp(0.0, 1.0);
            let k = ir::EffectKind::Shaper(ir::Shaper {
                pre_lowpass_hz: None,
                curve: ir::DriveCurve::Tanh(db_to_gain(36.0 * d)),
                lowpass_hz: Some(800.0 * 20.0f32.powf(tone)),
                highpass_hz: None,
                sections: ir::Sections::NONE,
            });
            (k, lvl, 0.0)
        }
    }
}

fn delay(id: u32, val: &dyn Fn(u32) -> f32) -> (ir::EffectKind, f32, f32) {
    match id {
        // 31: 1981 Classic Echo (Dry/Wet dB, Delay L/R, Repeat L/R, Bass/Treble, L/R Sync, Out)
        31 => {
            let time_l = if val(9) >= 0.5 {
                ir::DelayTime::Beats(ladder_pick(&SYNC_DELAY_16, val(10)))
            } else {
                ir::DelayTime::Ms(val(2) * 1000.0)
            };
            let time_r = if val(11) >= 0.5 {
                ir::DelayTime::Beats(ladder_pick(&SYNC_DELAY_16, val(12)))
            } else {
                ir::DelayTime::Ms(val(4) * 1000.0)
            };
            let fb_l = (val(3) / 9.0 * 0.95).clamp(0.0, 0.95);
            let fb_r = (val(5) / 9.0 * 0.95).clamp(0.0, 0.95);
            let lvl = db_to_gain(val(13));
            let wet = db_to_gain(val(1));
            let dry = db_to_gain(val(0));
            if time_l != time_r || (fb_l - fb_r).abs() > 1e-4 {
                let kind = ir::EffectKind::DualDelay(ir::DualDelay {
                    predelay_l: ir::DelayTime::Ms(0.0),
                    predelay_r: ir::DelayTime::Ms(0.0),
                    time_l,
                    time_r,
                    feedback_l: fb_l,
                    feedback_r: fb_r,
                    cross_feedback: 0.0,
                    level_l: 1.0,
                    level_r: 1.0,
                    width: 1.0,
                });
                (kind, wet * lvl, dry * lvl)
            } else {
                let ms = val(2) * 1000.0;
                let damp = ((val(7) + 9.0) / 9.0).clamp(0.0, 1.0) * 0.8 + 0.1;
                let mut d = delays::delay(ms, fb_l, 0.5, 1.0 - damp, 0.0);
                d.time = time_l;
                // Bass (-9..9) controls low cut: lower Bass raises low_cut_hz.
                let bass_norm = ((val(6) + 9.0) / 18.0).clamp(0.0, 1.0);
                d.low_cut_hz = 400.0 * (1.0 - bass_norm) + 20.0;
                (ir::EffectKind::Delay(d), wet * lvl, dry * lvl)
            }
        }
        // 26: Filter Delay (Time, Repeat %, Speed, Center Hz, Depth, Level, Synced Speed, Sync, Mix %)
        26 => {
            let ms = val(0) * 1000.0;
            let fb = (val(1) / 100.0).clamp(0.0, 0.98);
            let mut d = delays::delay(ms, fb, 0.5, 0.3, 0.0);
            d.damping_hz = val(3).clamp(400.0, 18_000.0);
            d.depth_ms = val(4) * 3.0;
            d.rate = if val(7) >= 0.5 {
                ir::Rate::Beats(ladder_pick(&SYNC_DELAY_16, val(6)))
            } else {
                ir::Rate::Hz(val(2))
            };
            let lvl = db_to_gain(val(5));
            let wet = (val(10) / 100.0).clamp(0.0, 1.0);
            (ir::EffectKind::Delay(d), wet * lvl, (1.0 - wet) * lvl)
        }
        // 39: Tape Delay (Time/Sync, Repeat %, Spread, Wow/Flutter, Dist, Mix %, Level)
        _ => {
            let ms = val(0) * 1000.0;
            let fb = (val(1) / 100.0).clamp(0.0, 0.98);
            let mut d = delays::delay(ms, fb, 0.5, 0.35, 0.0);
            if val(10) >= 0.5 {
                d.time = ir::DelayTime::Beats(ladder_pick(&SYNC_DELAY_16, val(9)));
            }
            d.spread_ms = val(2) * 1000.0;
            let wow = (val(3) / 100.0).clamp(0.0, 1.0);
            if wow > 0.0 {
                d.depth_ms = wow * 6.0;
                d.rate = ir::Rate::Hz(1.5);
            }
            let lvl = db_to_gain(val(6));
            let wet = (val(5) / 100.0).clamp(0.0, 1.0);
            (ir::EffectKind::Delay(d), wet * lvl, (1.0 - wet) * lvl)
        }
    }
}

fn chorus(id: u32, val: &dyn Fn(u32) -> f32) -> (ir::EffectKind, f32, f32) {
    let (depth, rate, width, wet, dry) = match id {
        // 33: String Machine Chorus (Depth %, Mix %, Out Level -15..15 dB)
        33 => {
            let lvl = db_to_gain(val(2));
            let mix = (val(1) / 100.0).clamp(0.0, 1.0);
            (
                (val(0) / 100.0).clamp(0.0, 1.0),
                0.35,
                0.5,
                mix * lvl,
                (1.0 - mix) * lvl,
            )
        }
        // 35: Chorus (LFO Speed 0.4..4 Hz, Depth %, Amount %, Stereo %, Synced Speed, Sync)
        35 => {
            let hz = if val(5) >= 0.5 {
                let beats = ladder_pick(&SYNC_LFO_19, val(4));
                (2.0 / beats).clamp(0.4, 4.0)
            } else {
                val(0)
            };
            let rate = ((hz / 0.4).ln() / 10.0f32.ln()).clamp(0.0, 1.0);
            let mix = (val(2) / 100.0).clamp(0.0, 1.0);
            let width = (val(3) / 100.0).clamp(0.0, 1.0);
            (
                (val(1) / 100.0).clamp(0.0, 1.0),
                rate,
                width,
                mix,
                1.0 - mix,
            )
        }
        // 36: Vibrato (LFO Speed 0.9..20 Hz, Depth %, Level %, Synced Speed, Sync)
        36 => {
            let hz = if val(4) >= 0.5 {
                let beats = ladder_pick(&SYNC_LFO_19, val(3));
                (2.0 / beats).clamp(0.9, 20.0)
            } else {
                val(0)
            };
            let rate = ((hz / 0.9).ln() / (20.0f32 / 0.9).ln()).clamp(0.0, 1.0);
            let lvl = (val(2) / 100.0).clamp(0.0, 1.0);
            ((val(1) / 100.0).clamp(0.0, 1.0), rate, 0.5, lvl, 0.0)
        }
        // 38: Dimension T (4 on/off buttons; all off = dry bypass)
        _ => {
            let active = (0..4u32).filter(|&i| val(i) >= 0.5).count() as f32;
            if active == 0.0 {
                (0.0, 0.25, 0.5, 0.0, 1.0)
            } else {
                ((active / 4.0).clamp(0.25, 1.0), 0.25, 0.85, 0.5, 1.0)
            }
        }
    };
    let kind = delays::CHORUS
        .build_kind(&[depth, rate, width, 0.0])
        .unwrap_or(ir::EffectKind::OtherWet);
    (kind, wet, dry)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn slot(id: u32, params: &[(u32, f64)]) -> EffectSlot {
        EffectSlot {
            slot: 0,
            id,
            active: true,
            sidechain: None,
            params: params.to_vec(),
            other: Vec::new(),
        }
    }

    fn bells(slot: &EffectSlot) -> [ir::Bell; 4] {
        match effect(slot).map(|(fx, _)| fx.kind) {
            Some(ir::EffectKind::Eq(b)) => b,
            other => panic!("expected an EQ, got {other:?}"),
        }
    }

    fn close(got: f32, want: f32) -> bool {
        (got - want).abs() <= 1e-3 * want.abs().max(1.0)
    }

    /// SD2's five-band EQ reads `[gain, freq, Q]` per band: one boosted
    /// peak among flat bands comes out as exactly that peak, at its own
    /// frequency law, never its frequency read as a gain.
    #[test]
    fn an_sd2_eq_reads_its_own_rows() {
        for (k, gain_x, freq_x, q_x) in [
            (0u32, 0.8, 0.3, 0.2),
            (1, 0.1, 0.7, 0.9),
            (2, 0.65, 0.5, 0.5),
        ] {
            let base = 3 + 3 * k;
            let mut params: Vec<(u32, f64)> = (0..15).map(|r| (r, 0.5)).collect();
            params[base as usize] = (base, gain_x);
            params[base as usize + 1] = (base + 1, freq_x);
            params[base as usize + 2] = (base + 2, q_x);
            let moved: Vec<ir::Bell> = bells(&slot(1, &params))
                .into_iter()
                .filter(|b| b.gain_db != 0.0)
                .collect();
            assert_eq!(moved.len(), 1, "band {k}: {moved:?}");
            let b = moved[0];
            let db = (gain_x as f32 - 0.5) * 36.0;
            let (lo, hi) =
                [(20.0f32, 12_000.0f32), (20.0, 20_000.0), (270.0, 18_000.0)][k as usize];
            let hz = lo * (hi / lo).powf(freq_x as f32);
            let q = (0.43 + db.abs() * 0.95 / 30.0) * (0.4 + 3.6 * q_x as f32);
            assert_eq!(b.shape, ir::Shape::Peak);
            assert!(close(b.gain_db, db), "band {k} gain {} vs {db}", b.gain_db);
            assert!(close(b.hz, hz), "band {k} hz {} vs {hz}", b.hz);
            assert!(close(b.q, q.clamp(0.1, 10.0)), "band {k} q {} vs {q}", b.q);
        }
        // The shelves sit at the ends and keep their gains' signs.
        let shelves = bells(&slot(1, &[(0, 0.25), (1, 0.0), (12, 0.75), (13, 1.0)]));
        let low = shelves
            .iter()
            .find(|b| b.shape == ir::Shape::LowShelf)
            .unwrap();
        let high = shelves
            .iter()
            .find(|b| b.shape == ir::Shape::HighShelf)
            .unwrap();
        assert!(low.gain_db < 0.0 && high.gain_db > 0.0);
        assert!(close(low.hz, 27.0) && high.hz > 10_000.0 && high.hz > 100.0 * low.hz);
        // A legacy slot has no type 10 rows to show.
        assert!(param_spec(1, 1).is_none());
    }

    /// Ten-band EQ modes: cuts are pass filters even at 0 dB and win a
    /// place over gentle bells; a bypassed band is never heard.
    #[test]
    fn eq_bands_keep_their_modes_and_switches() {
        let mode = |m: f64| m / 9.0;
        let mut params = Vec::new();
        // Band 1: high-pass at 0 dB; band 2: low-pass; band 3: low shelf -6 dB;
        // band 4: peak +3 dB but bypassed; bands 5-6: small bells.
        for (b, (m, gain, on)) in [
            (0.0, 0.5, true),
            (1.0, 0.5, true),
            (5.0, 1.0 / 3.0, true),
            (4.0, 7.0 / 12.0, false),
            (4.0, 0.52, true),
            (4.0, 0.51, true),
        ]
        .into_iter()
        .enumerate()
        {
            let base = 13 * b as u32;
            params.extend([
                (base, mode(m)),
                (base + 1, gain),
                (base + 12, if on { 0.0 } else { 1.0 }),
            ]);
        }
        let out = bells(&slot(10, &params));
        let shapes: Vec<ir::Shape> = out.iter().map(|b| b.shape).collect();
        assert!(shapes.contains(&ir::Shape::HighPass) && shapes.contains(&ir::Shape::LowPass));
        assert!(
            out.iter()
                .any(|b| b.shape == ir::Shape::LowShelf && close(b.gain_db, -6.0))
        );
        assert!(
            !out.iter().any(|b| close(b.gain_db, 3.0)),
            "bypassed band heard: {out:?}"
        );
        // Four slots: two cuts, the shelf and the louder of the small bells.
        assert!(out.iter().any(|b| close(b.gain_db, 0.72)));
        assert!(!out.iter().any(|b| close(b.gain_db, 0.36)));
    }

    /// Comp 76: more input gain drives harder into the fixed threshold, so
    /// the effective threshold falls as input rises; Mix is row ordinal 5.
    #[test]
    fn comp76_input_drives_into_its_threshold() {
        let comp = |params: &[(u32, f64)]| match effect(&slot(40, params)).unwrap().0.kind {
            ir::EffectKind::Compressor(c) => c,
            k => panic!("{k:?}"),
        };
        let thresholds: Vec<f32> = [0.2, 0.5, 0.8]
            .iter()
            .map(|&x| comp(&[(0, x)]).threshold_db)
            .collect();
        assert!(thresholds.windows(2).all(|w| w[1] < w[0]), "{thresholds:?}");
        let gain_step = (0.8 - 0.5) * 48.0;
        assert!(close(thresholds[1] - thresholds[2], gain_step));
        assert!(close(comp(&[(5, 0.25)]).mix, 0.25));
        assert!(
            close(comp(&[(11, 0.25)]).mix, 1.0),
            "row 11 is out of range"
        );
    }

    /// String Machine Chorus reads Depth, Mix, Out; the 1981 Classic Reverb's
    /// dry is row 0; Dimension T's rows are its four buttons.
    #[test]
    fn chorus_reverb_and_dimension_read_their_rows() {
        let (fx, _) = effect(&slot(33, &[(1, 0.3), (2, 0.5)])).unwrap();
        assert!(close(fx.output, 0.3) && close(fx.dry, 0.7), "{fx:?}");
        let louder = effect(&slot(33, &[(1, 0.3), (2, 1.0)])).unwrap().0;
        assert!(close(louder.output / fx.output, 10f32.powf(15.0 / 20.0)));

        let dry = |x: f64| effect(&slot(14, &[(0, x), (5, 0.5)])).unwrap().0.dry;
        assert!(close(dry(0.5) / dry(0.25), 10f32.powf(10.0 / 20.0)));
        assert!(close(dry(1.0), 1.0));

        let depth = |on: &[u32]| {
            let params: Vec<(u32, f64)> = on.iter().map(|&r| (r, 1.0)).collect();
            effect(&slot(38, &params)).unwrap().0
        };
        assert_ne!(
            depth(&[0]),
            depth(&[0, 1, 2, 3]),
            "buttons must change the unit"
        );
        assert_eq!(depth(&[1]), depth(&[2]), "one button is one button");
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
            if placeholder {
                assert!(note.is_some(), "placeholder type {id} is reported");
            }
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

    /// Table-driven check of SD3's exact parameter value->unit curves across
    /// effect families and curve kinds, verified against independent closed-form
    /// reference formulas (dB, Hz, s/ms, ratio, Q, discrete steps, RC ballistics).
    #[test]
    fn effect_curves_match_independent_unit_formulas() {
        // 1. Curve family laws at representative normalised points.
        type Case<'a> = (&'a str, Curve, &'a [(f32, f32)]);
        let curve_cases: &[Case] = &[
            (
                "linear dB (-18..18)",
                Curve::Linear {
                    lo: -18.0,
                    hi: 18.0,
                },
                &[(0.0, -18.0), (0.25, -9.0), (0.5, 0.0), (1.0, 18.0)],
            ),
            (
                "inverted linear threshold (0..-48 dB)",
                Curve::Linear { lo: 0.0, hi: -48.0 },
                &[(0.0, 0.0), (0.25, -12.0), (0.5, -24.0), (1.0, -48.0)],
            ),
            (
                "exp frequency (20..20000 Hz)",
                Curve::Exp {
                    lo: 20.0,
                    hi: 20_000.0,
                },
                &[
                    (0.0, 20.0),
                    (1.0 / 3.0, 200.0),
                    (0.5, 20.0 * 1000.0f32.sqrt()),
                    (2.0 / 3.0, 2000.0),
                    (1.0, 20_000.0),
                ],
            ),
            (
                "exp Q (0.1..10)",
                Curve::Exp { lo: 0.1, hi: 10.0 },
                &[(0.0, 0.1), (0.5, 1.0), (1.0, 10.0)],
            ),
            (
                "linear floor fader (-40..12 dB)",
                Curve::LinearFloor {
                    lo: -40.0,
                    hi: 12.0,
                },
                &[(0.0, -1000.0), (0.5, -14.0), (1.0, 12.0)],
            ),
            (
                "stepped integer (0..4)",
                Curve::Int { lo: 0.0, hi: 4.0 },
                &[(0.0, 0.0), (0.25, 1.0), (0.5, 2.0), (0.75, 3.0), (1.0, 4.0)],
            ),
            (
                "bipolar linear (-12..6)",
                Curve::BipolarLinear { lo: -12.0, hi: 6.0 },
                &[
                    (0.0, -12.0),
                    (0.25, -6.0),
                    (0.5, 0.0),
                    (0.75, 3.0),
                    (1.0, 6.0),
                ],
            ),
            (
                "split log around 1 (0.25..4)",
                Curve::SplitLog { lo: 0.25, hi: 4.0 },
                &[
                    (0.0, 0.25),
                    (0.25, 0.5),
                    (0.5, 1.0),
                    (0.75, 2.0),
                    (1.0, 4.0),
                ],
            ),
            (
                "knee floor (-48..12 dB, 0 dB at 7/9)",
                Curve::KneeFloor {
                    lo: -48.0,
                    hi: 12.0,
                },
                &[
                    (0.0, -1000.0),
                    (7.0 / 18.0, -24.0),
                    (7.0 / 9.0, 0.0),
                    (1.0, 12.0),
                ],
            ),
            (
                "three-way switch",
                Curve::ThreeWay,
                &[(0.0, 0.0), (0.5, 1.0), (1.0, 2.0)],
            ),
        ];
        for &(label, curve, pts) in curve_cases {
            for &(x, want) in pts {
                let got = curve.eval(x);
                assert!(
                    (got - want).abs() <= 1e-3 * want.abs().max(1.0),
                    "{label} at x={x}: got {got}, want {want}"
                );
            }
        }

        // 2. End-to-end translated IR units per effect type against independent formulas.
        let approx = |label: &str, got: f32, want: f32| {
            assert!(
                (got - want).abs() <= 2e-3 * want.abs().max(1.0),
                "{label}: got {got}, want {want}"
            );
        };

        // Type 10 (EQ): Band 1 active (row 12=0), mode=Peak (row 0=4/9), gain=+9 dB (0.75),
        // freq=2000 Hz (2/3), Q=1.0 (0.5); output level row 130 = +6 dB (0.7).
        let (eq_fx, eq_note) = effect(&slot(
            10,
            &[
                (0, 4.0 / 9.0),
                (1, 0.75),
                (2, 2.0 / 3.0),
                (3, 0.5),
                (12, 0.0),
                (130, 0.7),
            ],
        ))
        .unwrap();
        assert!(eq_note.is_none());
        let ir::EffectKind::Eq(bells) = eq_fx.kind else {
            panic!("expected EQ");
        };
        assert_eq!(bells[0].shape, ir::Shape::Peak);
        approx("EQ band1 gain_db", bells[0].gain_db, 9.0);
        approx("EQ band1 hz", bells[0].hz, 2000.0);
        approx("EQ band1 q", bells[0].q, 1.0);
        approx(
            "EQ output gain (+6 dB)",
            eq_fx.output,
            10.0f32.powf(6.0 / 20.0),
        );

        // Type 11 (Classic Compressor): row order 0=Thresh(-40..10), 1=Ratio(1..20 exp),
        // 2=Attack(1..300 ms exp), 3=Release(40..4000 ms exp), 4=Makeup(-15..15), 5=Mix, 6=Out, 7=SC HPF.
        let (cc_fx, _) = effect(&slot(
            11,
            &[
                (0, 0.4), // -40 + 50*0.4 = -20 dB
                (1, 0.5), // 1 * 20^0.5 = 4.4721
                (2, 0.5), // 1 * 300^0.5 = 17.3205 ms
                (3, 0.5), // 40 * 100^0.5 = 400 ms
                (4, 0.7), // -15 + 30*0.7 = +6 dB
                (5, 0.6), // 60% mix
                (6, 0.5), // 0 dB out
                (7, 0.5), // 20 * 50^0.5 = 141.42 Hz
            ],
        ))
        .unwrap();
        let ir::EffectKind::Compressor(cc) = cc_fx.kind else {
            panic!("expected Classic Compressor");
        };
        approx("ClassicComp thresh", cc.threshold_db, -20.0);
        approx("ClassicComp ratio", cc.ratio, 20.0f32.sqrt());
        approx("ClassicComp attack_ms", cc.attack_ms, 300.0f32.sqrt());
        approx("ClassicComp release_ms", cc.release_ms, 400.0);
        approx("ClassicComp makeup_db", cc.makeup_db, 6.0);
        approx("ClassicComp mix", cc.mix, 0.6);
        approx(
            "ClassicComp sidechain_hz",
            cc.sidechain_hz.unwrap(),
            20.0 * 50.0f32.sqrt(),
        );

        // Type 44 (Compressor/Limiter): inverted threshold 0..-48 dB; ratio > 10 -> Limiter (1000).
        let (cl_fx, _) = effect(&slot(
            44,
            &[(0, 0.25), (1, 0.5), (2, 0.5), (3, 0.5), (4, 0.5), (5, 1.0)],
        ))
        .unwrap();
        let ir::EffectKind::Compressor(cl) = cl_fx.kind else {
            panic!("expected Compressor/Limiter");
        };
        approx("Comp/Lim thresh (inverted)", cl.threshold_db, -12.0);
        approx("Comp/Lim ratio", cl.ratio, 1.5 + (13.0 - 1.5) * 0.5);
        approx("Comp/Lim attack_ms", cl.attack_ms, 0.1 * 500.0f32.sqrt());
        approx("Comp/Lim release_ms", cl.release_ms, 50.0 * 20.0f32.sqrt());
        approx("Comp/Lim makeup_db", cl.makeup_db, 10.0);
        approx("Comp/Lim auto_makeup", cl.makeup_slope, 0.5);
        // Pushing ratio above 10:1 switches into limiter mode (1000:1).
        let ir::EffectKind::Compressor(cl_lim) = effect(&slot(44, &[(1, 0.9)])).unwrap().0.kind
        else {
            panic!("expected Compressor/Limiter");
        };
        assert_eq!(cl_lim.ratio, 1000.0);

        // Type 40 (Comp 76): stepped ratio [4,8,12,20,All] + 1176 RC ballistics + row 5 Mix.
        let (c76_fx, _) = effect(&slot(
            40,
            &[(0, 0.5), (1, 0.75), (2, 0.0), (3, 1.0), (4, 0.5), (5, 0.8)],
        ))
        .unwrap();
        let ir::EffectKind::Compressor(c76) = c76_fx.kind else {
            panic!("expected Comp 76");
        };
        approx(
            "Comp76 thresh (input -24 dB)",
            c76.threshold_db,
            -48.0 + 24.0,
        );
        approx("Comp76 ratio (step 2 = 12:1)", c76.ratio, 12.0);
        approx("Comp76 mix (row 5)", c76.mix, 0.8);
        assert!(
            c76.attack_ms > 0.4 && c76.attack_ms < 0.7,
            "fast 1176 attack: {}",
            c76.attack_ms
        );
        assert!(
            c76.release_ms > 1000.0 && c76.release_ms < 1200.0,
            "slow 1176 release: {}",
            c76.release_ms
        );
        approx("Comp76 out gain (0 dB)", c76_fx.output, 1.0);

        // Type 42 (EQ84): discrete Neve 1084 frequencies + band mutes (row 3/7/10 = 0 unmuted).
        let (e84_fx, _) = effect(&slot(
            42,
            &[
                (0, 0.5),
                (1, 0.5),  // 12 kHz
                (2, 0.7),  // +6 dB
                (3, 0.0),  // unmuted
                (4, 0.5),  // 3200 Hz
                (5, 0.3),  // -6 dB
                (6, 1.0),  // High Q (2.0)
                (7, 0.0),  // unmuted
                (8, 1.0),  // 220 Hz
                (9, 0.6),  // +3 dB
                (10, 0.0), // unmuted
            ],
        ))
        .unwrap();
        let ir::EffectKind::Eq(b84) = e84_fx.kind else {
            panic!("expected EQ84");
        };
        approx("EQ84 high hz", b84[0].hz, 12_000.0);
        approx("EQ84 high gain", b84[0].gain_db, 6.0);
        approx("EQ84 mid hz", b84[1].hz, 3200.0);
        approx("EQ84 mid gain", b84[1].gain_db, -6.0);
        approx("EQ84 mid q", b84[1].q, 2.0);
        approx("EQ84 low hz", b84[2].hz, 220.0);
        approx("EQ84 low gain", b84[2].gain_db, 3.0);

        // Type 20 (Plate Reverb): row 0 Time (0.5..20 s exp), row 5 Wet %, row 6 Level %, row 7 Pre-Delay (0..0.5 s).
        let (pr_fx, _) = effect(&slot(20, &[(0, 0.5), (5, 0.4), (6, 0.5), (7, 0.2)])).unwrap();
        let ir::EffectKind::Reverb(pr) = pr_fx.kind else {
            panic!("expected Plate Reverb");
        };
        approx("Plate seconds", pr.seconds, 0.5 * 40.0f32.sqrt());
        approx("Plate predelay_ms", pr.predelay_ms, 100.0);
        approx("Plate wet*level", pr_fx.output, 0.2);
        approx("Plate dry*level", pr_fx.dry, 0.3);

        // Type 15 (Transient): row 0 Attack (-15..15 dB), row 1 Sustain (-24..24 dB).
        let ir::EffectKind::Transient(tr) =
            effect(&slot(15, &[(0, 0.75), (1, 0.25)])).unwrap().0.kind
        else {
            panic!("expected Transient");
        };
        approx("Transient attack (+7.5 dB)", tr.attack, 60.0);
        approx("Transient sustain (-12 dB)", tr.sustain, -57.5);

        // Type 18 (Bitcrusher): row 0 Bits (0..23 -> 1..24), row 1 Downsample (8k..44.1k exp).
        let ir::EffectKind::Crush(cr) = effect(&slot(18, &[(0, 7.0 / 23.0), (1, 0.0)]))
            .unwrap()
            .0
            .kind
        else {
            panic!("expected Bitcrusher");
        };
        approx("Bitcrusher bits", cr.bits, 8.0);
        approx("Bitcrusher rate (8000/44100)", cr.rate, 8000.0 / 44_100.0);

        // Type 39 (Tape Delay): row 0 Time (0.05..2.7 s exp), row 5 Mix %, row 6 Level (-40..12 dB).
        let (td_fx, _) =
            effect(&slot(39, &[(0, 0.5), (1, 0.4), (5, 0.5), (6, 40.0 / 52.0)])).unwrap();
        let ir::EffectKind::Delay(td) = td_fx.kind else {
            panic!("expected Tape Delay");
        };
        let ir::DelayTime::Ms(td_ms) = td.time else {
            panic!("expected Ms delay");
        };
        approx("TapeDelay ms", td_ms, 50.0 * 54.0f32.sqrt());
        approx("TapeDelay wet (0 dB, 50%)", td_fx.output, 0.5);
        approx("TapeDelay dry (0 dB, 50%)", td_fx.dry, 0.5);
    }

    /// Monotonicity sanity checks (note Compressor/Limiter threshold decreases
    /// from 0 dB to -48 dB as the knob rises, whereas Classic Compressor rises
    /// from -40 dB to +10 dB).
    #[test]
    fn knobs_move_their_units_monotonically() {
        let thr_44 = |x: f64| match effect(&slot(44, &[(0, x)])).unwrap().0.kind {
            ir::EffectKind::Compressor(c) => c.threshold_db,
            k => panic!("{k:?}"),
        };
        let t44: Vec<f32> = (0..=10).map(|i| thr_44(f64::from(i) / 10.0)).collect();
        assert!(t44.windows(2).all(|w| w[0] > w[1]));

        let thr_11 = |x: f64| match effect(&slot(11, &[(0, x)])).unwrap().0.kind {
            ir::EffectKind::Compressor(c) => c.threshold_db,
            k => panic!("{k:?}"),
        };
        let t11: Vec<f32> = (0..=10).map(|i| thr_11(f64::from(i) / 10.0)).collect();
        assert!(t11.windows(2).all(|w| w[0] < w[1]));

        let secs = |x: f64| match effect(&slot(22, &[(0, x)])).unwrap().0.kind {
            ir::EffectKind::Reverb(r) => r.seconds,
            k => panic!("{k:?}"),
        };
        assert!(secs(0.2) < secs(0.8));
    }

    /// SD2 Filter (`effect 2`, keys 0..=5): LP cutoff/res/slope (0..2) and HP
    /// cutoff/res/slope (3..5) convert to real HighPass/LowPass bands using
    /// `20 * 1000^x` Hz, 4-level resonance, and 1/2/3-stage (12/24/36 dB/oct)
    /// slope laws from SD3's `0x1809e6780`.
    #[test]
    fn sd2_filter_converts_lp_hp_cutoff_resonance_and_slope() {
        // Real preset slot from SL-Avatar/SampleProjs/WierdFilterSplit.s20.
        let (fx, note) = effect(&slot(
            2,
            &[
                (0, 0.676_025),
                (1, 0.166_667),
                (2, 0.0),
                (3, 0.355_011),
                (4, 0.833_333),
                (5, 0.25),
            ],
        ))
        .unwrap();
        assert!(note.is_none(), "unexpected note: {note:?}");
        let ir::EffectKind::Eq(b) = fx.kind else {
            panic!("expected Eq, got {:?}", fx.kind);
        };
        let want_lp = 20.0 * 1000.0f32.powf(0.676_025);
        let want_hp = 20.0 * 1000.0f32.powf(0.355_011);
        let lp = b
            .iter()
            .find(|x| x.shape == ir::Shape::LowPass)
            .expect("expected LowPass band");
        let hp = b
            .iter()
            .find(|x| x.shape == ir::Shape::HighPass)
            .expect("expected HighPass band");
        assert!(close(lp.hz, want_lp), "lp.hz={} want={want_lp}", lp.hz);
        assert!(lp.q < 1.0, "res=0 should be non-resonant, got {}", lp.q);
        assert!(close(hp.hz, want_hp), "hp.hz={} want={want_hp}", hp.hz);
        assert!(hp.q > 2.0, "res=2 should be resonant, got {}", hp.q);

        // Second slot from WierdFilterSplit.s20: LP fully open (x0=1, res=0),
        // HP active at x3=0.222091 with res=2.
        let b2 = bells(&slot(
            2,
            &[
                (0, 1.0),
                (1, 0.0),
                (2, 0.0),
                (3, 0.222_091),
                (4, 0.833_333),
                (5, 0.25),
            ],
        ));
        assert!(
            !b2.iter().any(|x| x.shape == ir::Shape::LowPass),
            "open LP should not emit a band: {b2:?}"
        );
        let hp2 = b2
            .iter()
            .find(|x| x.shape == ir::Shape::HighPass)
            .expect("expected HighPass band");
        assert!(close(hp2.hz, 20.0 * 1000.0f32.powf(0.222_091)));

        // Slope stacking: 24 dB/oct (x=0.75 -> 2 stages), 36 dB/oct (x=1.0 -> 3 stages).
        let b_24 = bells(&slot(2, &[(0, 0.5), (2, 0.75), (3, 0.0), (5, 0.0)]));
        assert_eq!(
            b_24.iter()
                .filter(|x| x.shape == ir::Shape::LowPass)
                .count(),
            2
        );
        let b_36 = bells(&slot(2, &[(0, 1.0), (3, 0.3), (5, 1.0)]));
        assert_eq!(
            b_36.iter()
                .filter(|x| x.shape == ir::Shape::HighPass)
                .count(),
            3
        );
        // Both at 36 dB/oct cap cleanly at 2 HP + 2 LP inside 4 Bell slots.
        let b_both = bells(&slot(2, &[(0, 0.6), (2, 1.0), (3, 0.2), (5, 1.0)]));
        assert_eq!(
            b_both
                .iter()
                .filter(|x| x.shape == ir::Shape::LowPass)
                .count(),
            2
        );
        assert_eq!(
            b_both
                .iter()
                .filter(|x| x.shape == ir::Shape::HighPass)
                .count(),
            2
        );
    }

    /// Tremolo (type 30) maps to `ir::EffectKind::Tremolo` with exact LFO rate,
    /// waveform, depth (`intensity / 10`), and stereo phase (`180°` when panning).
    #[test]
    fn tremolo_maps_to_gater_with_rate_and_depth() {
        let (fx, note) = effect(&slot(30, &[(1, 0.5), (2, 0.6), (5, 0.0)])).unwrap();
        assert!(note.is_none(), "unexpected note: {note:?}");
        let ir::EffectKind::Tremolo(t) = fx.kind else {
            panic!("expected Tremolo, got {:?}", fx.kind);
        };
        let ir::Rate::Hz(hz) = t.rate else {
            panic!("expected Hz rate, got {:?}", t.rate);
        };
        let want_hz = 0.3 * (22.2f32 / 0.3).powf(0.5);
        assert!(close(hz, want_hz), "hz={hz} want={want_hz}");
        assert!(close(t.depth, 0.6), "depth={}", t.depth);
        assert!(close(t.stereo_phase_deg, 0.0));
        assert!(close(fx.output, 1.0) && close(fx.dry, 0.0));

        let (pan_fx, pan_note) = effect(&slot(30, &[(5, 1.0)])).unwrap();
        assert!(pan_note.is_none());
        let ir::EffectKind::Tremolo(tp) = pan_fx.kind else {
            panic!("expected Tremolo");
        };
        assert!(close(tp.stereo_phase_deg, 180.0));
    }

    /// Every built-in effect `id` (`10..=44`) must define `param_spec` for
    /// exactly its fx-table row ordinals `0..count` and `None` beyond `count`.
    #[test]
    fn every_param_spec_key_fits_in_fx_table_row_count() {
        // Exact descriptor row counts from SD3's built-in FX table (FX #0..#34).
        const ROW_COUNTS: [u32; 35] = [
            131, 8, 31, 16, 6, 2, 3, 6, 4, 6, 10, 14, 10, 11, 6, 3, 11, 5, 8, 5, 6, 14, 10, 3, 5,
            6, 5, 7, 4, 13, 6, 11, 15, 3, 6,
        ];
        for (i, &count) in ROW_COUNTS.iter().enumerate() {
            let id = 10 + i as u32;
            for row in 0..count {
                assert!(
                    param_spec(id, row).is_some(),
                    "id {id} ({}) missing param_spec for row {row} (count={count})",
                    UNITS[i].0
                );
            }
            for row in count..200 {
                assert!(
                    param_spec(id, row).is_none(),
                    "id {id} ({}) has out-of-range param_spec for row {row} (count={count})",
                    UNITS[i].0
                );
            }
        }
    }

    /// EQ84 HPF/LPF use real HighPass/LowPass shapes; Dimension T with all 4
    /// buttons off is dry unity bypass; Fat Muff Level uses SD3's 30 dB log
    /// taper (`0.6 * 10^(1.5 * (x - 1))`).
    #[test]
    fn eq84_cuts_dimension_t_bypass_and_fat_muff_db_level() {
        // EQ84 HPF (row 12 = 0 active, row 11 = 1/3 -> 70 Hz)
        let b_hp = bells(&slot(42, &[(11, 1.0 / 3.0), (12, 0.0)]));
        let hp = b_hp
            .iter()
            .find(|b| b.shape == ir::Shape::HighPass)
            .expect("EQ84 HPF must use Shape::HighPass");
        assert!(close(hp.hz, 70.0), "hp.hz={}", hp.hz);
        assert!(close(hp.gain_db, 0.0));

        // EQ84 LPF (row 14 = 0 active, row 13 = 0.5 -> 10_000 Hz)
        let b_lp = bells(&slot(42, &[(13, 0.5), (14, 0.0)]));
        let lp = b_lp
            .iter()
            .find(|b| b.shape == ir::Shape::LowPass)
            .expect("EQ84 LPF must use Shape::LowPass");
        assert!(close(lp.hz, 10_000.0), "lp.hz={}", lp.hz);
        assert!(close(lp.gain_db, 0.0));

        // Both HPF and LPF active when High band is muted (default row 3 = 1).
        let b_both = bells(&slot(42, &[(11, 0.0), (12, 0.0), (13, 1.0), (14, 0.0)]));
        assert!(
            b_both
                .iter()
                .any(|b| b.shape == ir::Shape::HighPass && close(b.hz, 45.0))
        );
        assert!(
            b_both
                .iter()
                .any(|b| b.shape == ir::Shape::LowPass && close(b.hz, 18_000.0))
        );

        // Dimension T: all 4 buttons OFF -> pure dry bypass (output=0, dry=1).
        let dim_off = effect(&slot(38, &[])).unwrap().0;
        assert!(
            close(dim_off.output, 0.0) && close(dim_off.dry, 1.0),
            "Dimension T off should bypass dry, got {dim_off:?}"
        );

        // Fat Muff (43): Level row 2 is 0.6 * 10^(1.5 * (x - 1)), default x=0.8.
        let muff_def = effect(&slot(43, &[])).unwrap().0.output;
        assert!(
            close(muff_def, 0.6 * 10f32.powf(1.5 * (0.8 - 1.0))),
            "default Fat Muff output={muff_def}"
        );
        for x in [0.0f32, 0.5, 0.8, 1.0] {
            let got = effect(&slot(43, &[(2, f64::from(x))])).unwrap().0.output;
            let want = 0.6 * 10f32.powf(1.5 * (x - 1.0));
            assert!(close(got, want), "Fat Muff x={x}: got={got} want={want}");
        }
    }

    /// Deliverable 2A: 10-band EQ (`10`) preserves all 10 bands via multi-stage
    /// `Eq` chaining, Band-Pass / Notch / Tilt shapes, variable pass slopes,
    /// and full M/S / Solo metadata in `eq10_params`; EQ84 (`42`) chains 5 bands
    /// without truncation.
    #[test]
    fn eq10_preserves_all_10_bands_slopes_ms_and_sd2_eq84_chain() {
        // Enable all 10 bands on type 10: row base = b * 13, band on = row base + 12 = 0.0.
        // Band 0 (Peak), Band 1 (Band-Pass mode 2/9, solo=1), Band 2 (Notch mode 3/9),
        // Band 3 (Tilt mode 7/9), Band 4 (LowPass mode 1/9, 36 dB/oct slope = 0.8),
        // Bands 5..=9 (Peak). Band 0 has mid_side=1 (row base+10 = 1.0).
        let mut p: Vec<(u32, f64)> = Vec::new();
        for band in 0..10u32 {
            let base = band * 13;
            let mode = match band {
                1 => 2.0 / 9.0, // Band-Pass -> 2 bells (HPF + LPF)
                2 => 3.0 / 9.0, // Notch -> Peak -36 dB
                3 => 7.0 / 9.0, // Tilt -> 2 bells (LowShelf + HighShelf)
                4 => 1.0 / 9.0, // LowPass
                _ => 4.0 / 9.0, // Peak
            };
            p.push((base, mode));
            p.push((base + 1, 0.75)); // +9 dB
            p.push((base + 2, 0.2 + 0.06 * f64::from(band)));
            p.push((base + 3, 0.5)); // Q = 1.0
            if band == 4 {
                p.push((base + 4, 0.8)); // Slope ord 4 (36/48 dB/oct -> 3 cascaded stages)
            }
            p.push((base + 10, if band == 0 { 1.0 } else { 0.0 })); // mid_side on band 0
            p.push((base + 11, if band == 1 { 1.0 } else { 0.0 })); // solo on band 1
            p.push((base + 12, 0.0)); // active when norm == 0
        }
        p.push((130, 0.7)); // +6 dB output on final stage only

        let s10 = slot(10, &p);
        let parsed = eq10_params(&s10);
        assert_eq!(parsed.bands.len(), 10);
        assert_eq!(parsed.bands[4].slope, 4);
        assert!(parsed.bands[0].mid_side);
        assert!(parsed.bands[1].solo);

        let chain = effect_chain(&s10);
        // Band 1 (+2) + Band 3 (+2) + Band 4 (3 cascaded LP stages -> +3) + 7 single-bell bands = 14 bells -> 4 stages.
        let stages: Vec<&ir::Effect> = chain
            .iter()
            .filter(|(fx, _)| matches!(fx.kind, ir::EffectKind::Eq(_)))
            .map(|(fx, _)| fx)
            .collect();
        assert_eq!(
            stages.len(),
            4,
            "14 bells across all 10 bands must pack into 4 chained 4-band Eq stages, got {}",
            stages.len()
        );
        let total_bells: usize = stages
            .iter()
            .map(|fx| match &fx.kind {
                ir::EffectKind::Eq(b) => b.iter().filter(|bell| weight(bell) > 0.01).count(),
                _ => 0,
            })
            .sum();
        assert_eq!(
            total_bells, 14,
            "all 10 bands (14 filter bells) must survive"
        );
        // Earlier stages have unity output (1.0); final stage carries +6 dB output.
        for s in &stages[..stages.len() - 1] {
            assert!(close(s.output, 1.0));
        }
        assert!(close(
            stages[stages.len() - 1].output,
            10.0f32.powf(6.0 / 20.0)
        ));

        // Verify Mid-Side / Solo emits diagnostic until Wave 3 adds MidSideEq IR.
        assert!(
            chain
                .iter()
                .filter_map(|(_, n)| n.as_ref())
                .any(|n| n.contains("Mid/Side") && n.contains("Solo")),
            "10-band EQ M/S/Solo metadata must emit diagnostic"
        );

        // EQ84 (42): High (2/3) + Mid (5/7) + Low (9/10) + HPF (11/12) + LPF (13/14) = 5 active bells -> 2 Eq stages!
        let s84 = slot(
            42,
            &[
                (2, 0.75),
                (3, 0.0),
                (5, 0.75),
                (7, 0.0),
                (9, 0.75),
                (10, 0.0),
                (11, 0.0),
                (12, 0.0),
                (13, 0.5),
                (14, 0.0),
            ],
        );
        let c84 = effect_chain(&s84);
        assert_eq!(
            c84.len(),
            2,
            "EQ84 with 5 active bands must chain across 2 Eq stages"
        );
    }

    /// Deliverable 2B: Typed parameter extractors for Gate, Auto-Wah, Tremolo,
    /// and Multiband Compressor match independent formulas from `fx-table.txt`.
    #[test]
    fn typed_fx_extractors_gate_autowah_tremolo_multiband() {
        // 1. Frequency Gate (28 & 3) with sidechain routing.
        let mut sg = slot(28, &[(0, 0.5), (4, 0.5), (6, 0.5), (7, 0.5)]);
        sg.sidechain = Some("Snare".to_owned());
        let gp = gate_params(&sg);
        assert_eq!(gp.sidechain.as_deref(), Some("Snare"));
        assert!(gp.threshold_db < 0.0 && gp.low_cut_hz > 20.0 && gp.hi_cut_hz > gp.low_cut_hz);

        // 2. Auto-Wah (32): mode=BandPass(0.5), Speed, Depth, Sensitivity, Sync=1.
        let sw = slot(
            32,
            &[
                (0, 0.5),
                (1, 0.4),
                (2, 1.0),
                (3, 0.75),
                (4, 0.5),
                (5, 0.5),
                (8, 0.5),
                (9, 1.0),
            ],
        );
        let wp = autowah_params(&sw);
        assert_eq!(wp.mode, AutoWahMode::BandPass);
        assert!(wp.sync && wp.synced_beats.is_some());
        assert!(close(wp.sensitivity_pct, 75.0));

        // 3. Tremolo (30): wave=Square(row 0 = 1.0 -> ord 2), sync=true (row 4=1.0), panning=true (row 5=1.0).
        let st = slot(
            30,
            &[(0, 1.0), (1, 0.5), (2, 0.9), (3, 0.5), (4, 1.0), (5, 1.0)],
        );
        let tp = tremolo_params(&st);
        assert_eq!(tp.waveform, TremoloWave::Square);
        assert!(tp.sync && tp.synced_beats.is_some());
        assert!(tp.panning);

        // 4. Multiband Compressor (12): 4 bands, 3 ordered crossovers, solo flag, sidechain.
        let mut smb = slot(12, &[(26, 1.0)]);
        smb.sidechain = Some("Kick".to_owned());
        let mb = multiband_params(&smb);
        assert_eq!(mb.bands.len(), 4);
        assert!(mb.bands[1].solo);
        assert!(
            mb.crossovers_hz[0] < mb.crossovers_hz[1] && mb.crossovers_hz[1] < mb.crossovers_hz[2]
        );
        assert_eq!(mb.sidechain.as_deref(), Some("Kick"));
    }

    /// Deliverable 2C: Multi-unit chains & curves for 1981 Classic Echo (`31`),
    /// Bitcrusher (`18`), Valve Distortion (`19`), Tape Simulator (`17`),
    /// Punch Exciter (`29`), Phaser (`27`) sync, Comp 670 (`41`).
    #[test]
    fn remaining_fx_chains_curves_and_tempo_sync() {
        // 1981 Classic Echo (31): L/R split timing -> DualDelay + Bass/Treble tone Eq stage.
        let echo_chain = effect_chain(&slot(
            31,
            &[
                (2, 0.3),
                (4, 0.7),
                (6, 0.75),
                (7, 0.25),
                (9, 1.0),
                (10, 0.5),
            ],
        ));
        let ir::EffectKind::DualDelay(dd) = &echo_chain[0].0.kind else {
            panic!(
                "Classic Echo with L/R diff must emit DualDelay, got {:?}",
                echo_chain[0].0.kind
            );
        };
        assert!(matches!(dd.time_l, ir::DelayTime::Beats(_)));
        assert!(matches!(dd.time_r, ir::DelayTime::Ms(_)));
        assert!(
            echo_chain
                .iter()
                .any(|(fx, _)| matches!(fx.kind, ir::EffectKind::Eq(_))),
            "Classic Echo Bass/Treble must emit an Eq stage"
        );

        // Bitcrusher (18) with Drive (row 3) > 0 emits Shaper + Crush.
        let bc_chain = effect_chain(&slot(18, &[(0, 0.5), (1, 0.6), (3, 0.8)]));
        assert!(
            bc_chain
                .iter()
                .any(|(fx, _)| matches!(fx.kind, ir::EffectKind::Shaper(_)))
        );
        assert!(
            bc_chain
                .iter()
                .any(|(fx, _)| matches!(fx.kind, ir::EffectKind::Crush(_)))
        );

        // Punch Exciter 361 (29) emits ColorSat.
        let punch_chain = effect_chain(&slot(29, &[(2, 0.8), (3, 0.8), (1, 1.0)]));
        assert!(
            punch_chain
                .iter()
                .any(|(fx, _)| matches!(fx.kind, ir::EffectKind::ColorSat(_)))
        );

        // Tape Simulator (17): higher Speed widens HF lowpass; Bias scales saturation drive.
        let ts0 = effect_chain(&slot(17, &[(0, 0.5), (1, 0.0), (2, 0.0)]));
        let ts1 = effect_chain(&slot(17, &[(0, 0.5), (1, 1.0), (2, 1.0)]));
        let ir::EffectKind::Shaper(s0) = &ts0[0].0.kind else {
            panic!("Shaper")
        };
        let ir::EffectKind::Shaper(s1) = &ts1[0].0.kind else {
            panic!("Shaper")
        };
        assert!(s1.lowpass_hz.unwrap() > s0.lowpass_hz.unwrap());
        assert_ne!(s0.curve, s1.curve);

        // Valve Distortion (19): Dist Type selector picks Atan/Fold vs default Tanh.
        let vd = effect_chain(&slot(19, &[(0, 0.5), (2, 1.0), (3, 1.0)]));
        let ir::EffectKind::Shaper(sv) = &vd[0].0.kind else {
            panic!("Shaper")
        };
        assert!(matches!(sv.curve, ir::DriveCurve::Fold(_)));

        // Phaser (27) with Sync=1 (row 4=1.0) emits Beat rate.
        let ph = effect_chain(&slot(27, &[(3, 0.5), (4, 1.0)]));
        let ir::EffectKind::Phaser(p27) = &ph[0].0.kind else {
            panic!("Phaser")
        };
        assert!(matches!(p27.rate, ir::Rate::Beats(_)));

        // Comp 670 (41) in M/S mode (row 10 = 0.0 -> link=false) averages L/R threshold and emits M/S note.
        let c670 = effect_chain(&slot(41, &[(0, 0.0), (4, 1.0), (10, 0.0)]));
        let ir::EffectKind::Compressor(comp) = &c670[0].0.kind else {
            panic!("Comp")
        };
        assert!(!comp.link);
        assert!(
            c670.iter()
                .filter_map(|(_, n)| n.as_ref())
                .any(|n| n.contains("Comp 670"))
        );
    }
}
