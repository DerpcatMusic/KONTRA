//! Format-neutral DSP parameter reflection, pre-allocated RT readback
//! (`EditFrame`), and live edit types shared across `kontra-plan`,
//! `kontra-engine`, and `kontra-host`.

use kontra_ir as ir;
use kontra_vm::{ExternalSync, Text};
use kontra_voice::Ahdsr;

use crate::{Group, Plan};

/// Maximum reflected parameters per effect slot in [`EditEffectLive`].
pub const MAX_EFFECT_PARAMS: usize = 16;

/// Maximum LFOs captured per group in [`EditGroupLive`].
pub const MAX_GROUP_LFOS: usize = 16;

/// Maximum sends captured per bus in [`EditBusLive`].
pub const MAX_BUS_SENDS: usize = 8;

/// Physical unit tag formatted on the control thread (zero RT string allocs).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ParamUnit {
    #[default]
    Percent,
    Hz,
    Db,
    Ms,
    Ratio,
    Semitones,
    Pan,
    Plain,
}

impl ParamUnit {
    /// Formats a physical value into a crisp display readout on the control thread.
    #[must_use]
    pub fn format(self, phys: f32) -> String {
        match self {
            Self::Percent => format!("{:.0}%", phys * 100.0),
            Self::Hz => {
                if phys >= 1000.0 {
                    format!("{:.2} kHz", phys / 1000.0)
                } else {
                    format!("{phys:.0} Hz")
                }
            }
            Self::Db => {
                if !phys.is_finite() || phys <= -59.9 {
                    "-inf dB".to_owned()
                } else if phys > 0.05 {
                    format!("+{phys:.1} dB")
                } else if phys > -0.05 {
                    "0.0 dB".to_owned()
                } else {
                    format!("{phys:.1} dB")
                }
            }
            Self::Ms => {
                if phys >= 1000.0 {
                    format!("{:.2} s", phys / 1000.0)
                } else if phys >= 10.0 {
                    format!("{phys:.0} ms")
                } else {
                    format!("{phys:.1} ms")
                }
            }
            Self::Ratio => format!("{phys:.1}:1"),
            Self::Semitones => {
                if phys > 0.05 {
                    format!("+{phys:.1} st")
                } else {
                    format!("{phys:.1} st")
                }
            }
            Self::Pan => {
                let pct = (phys * 100.0).round() as i32;
                if pct.abs() <= 1 {
                    "C".to_owned()
                } else if pct < 0 {
                    format!("L{}", -pct)
                } else {
                    format!("R{pct}")
                }
            }
            Self::Plain => format!("{phys:.2}"),
        }
    }
}

/// How a parameter's normalized value maps to `phys`, for an editor to place and drag it by.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum ParamTaper {
    #[default]
    Unit,
    Linear(f32, f32),
    Log(f32, f32),
}

impl ParamTaper {
    /// Whether `phys` lies in the range the normalized value reaches.
    #[must_use]
    pub fn reaches(self, phys: f32) -> bool {
        let (lo, hi) = match self {
            Self::Unit => (0.0, 1.0),
            Self::Linear(lo, hi) | Self::Log(lo, hi) => (lo, hi),
        };
        let slack = (hi - lo).abs() * 1e-4;
        (lo - slack..=hi + slack).contains(&phys)
    }
}

/// One reflected effect parameter snapshot (100% `Copy`, zero RT allocs).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct EditParamLive {
    pub id: u16,
    pub name: &'static str,
    pub norm: f32,
    pub default_norm: f32,
    pub phys: f32,
    pub unit: ParamUnit,
    pub taper: ParamTaper,
}

/// One live effect slot snapshot (100% `Copy`, zero RT allocs).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct EditEffectLive {
    pub rack: ir::RackAt,
    pub slot: u8,
    pub present: bool,
    pub bypass: bool,
    pub kind_name: &'static str,
    pub param_count: u8,
    pub params: [EditParamLive; MAX_EFFECT_PARAMS],
    /// Live gain reduction in dB (`<= 0.0`, `0.0` at rest or for non-dynamics FX).
    pub gain_reduction_db: f32,
    /// Per-band gain reduction in dB (`[low, mid, high]`, `<= 0.0`) for 3-band dynamics FX.
    pub band_gr_db: [f32; 3],
    /// True when `band_gr_db` carries live 3-band telemetry (e.g. `MultibandComp`).
    pub has_band_gr: bool,
}

impl Default for EditEffectLive {
    fn default() -> Self {
        Self {
            rack: ir::RackAt::Inserts,
            slot: 0,
            present: false,
            bypass: false,
            kind_name: "",
            param_count: 0,
            params: [EditParamLive::default(); MAX_EFFECT_PARAMS],
            gain_reduction_db: 0.0,
            band_gr_db: [0.0; 3],
            has_band_gr: false,
        }
    }
}

/// One live bus snapshot (100% `Copy`, zero RT allocs).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct EditBusLive {
    pub gain: f32,
    pub pan: f32,
    pub muted: bool,
    pub send_count: u8,
    pub sends: [f32; MAX_BUS_SENDS],
}

/// One live LFO snapshot (100% `Copy`, zero RT allocs).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct EditLfoLive {
    pub wave: u8,
    pub rate_hz: f32,
    pub fade_ms: f32,
    pub phase: f32,
    pub free_clock: bool,
    pub synced: bool,
}

/// One live group snapshot (100% `Copy`, zero RT allocs).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct EditGroupLive {
    /// Prepared per-voice units in the eight editable insert slots.
    pub voice_inserts: u8,
    /// Slots processed on the group sum, including shared filters.
    pub sum_inserts: u8,
    pub gain: f32,
    pub pan: f32,
    pub tune: f32,
    pub muted: bool,
    pub purged: bool,
    pub bus: u16,
    pub keytrack: f32,
    pub speed: f32,
    pub active_voices: u16,
    pub env_frames: [u32; 4],
    pub env_sustain: f32,
    pub lfo_count: u8,
    pub lfos: [EditLfoLive; MAX_GROUP_LFOS],
}

/// One live modulation route snapshot (100% `Copy`, zero RT allocs).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct EditModLive {
    pub group: u16,
    pub route: u16,
    pub depth: f32,
    pub bypassed: bool,
}

/// One live script slot snapshot (100% `Copy`, zero RT allocs).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct EditScriptLive {
    pub slot: u8,
    pub bypassed: bool,
    pub runs: u32,
    pub faults: u32,
    pub last_message: Text,
}

impl Default for EditScriptLive {
    fn default() -> Self {
        Self {
            slot: 0,
            bypassed: false,
            runs: 0,
            faults: 0,
            last_message: Text::EMPTY,
        }
    }
}

/// Pre-allocated live readback frame recycled between control and audio threads.
#[derive(Clone, Debug)]
pub struct EditFrame {
    pub part: usize,
    pub generation: u64,
    pub ui_epoch: u64,
    pub rate: u32,
    pub filled: bool,
    pub active_voices: u32,
    pub instrument: [f32; 3],
    pub buses: Vec<EditBusLive>,
    pub groups: Vec<EditGroupLive>,
    pub effects: Vec<EditEffectLive>,
    pub mod_routes: Vec<EditModLive>,
    pub scripts: Vec<EditScriptLive>,
}

impl EditFrame {
    /// Allocates a reusable frame sized generously for `plan` (called off RT).
    #[must_use]
    pub fn for_plan(part: usize, generation: u64, rate: u32, plan: &Plan) -> Self {
        let bus_cap = plan.buses.len().max(16);
        let group_cap = plan.groups.len().max(64);
        let fx_cap = (plan.groups.len() * 8 + plan.buses.len() * 8 + 32).clamp(64, 512);
        let mod_cap = plan
            .groups
            .iter()
            .map(|g| g.mods.len())
            .sum::<usize>()
            .saturating_add(64)
            .clamp(64, 1024);
        let script_cap = plan.scripts.len().max(8);
        Self {
            part,
            generation,
            ui_epoch: 0,
            rate: rate.max(1),
            filled: false,
            active_voices: 0,
            instrument: [1.0, 0.0, 0.0],
            buses: Vec::with_capacity(bus_cap),
            groups: Vec::with_capacity(group_cap),
            effects: Vec::with_capacity(fx_cap),
            mod_routes: Vec::with_capacity(mod_cap),
            scripts: Vec::with_capacity(script_cap),
        }
    }
}

/// Real-time parameter edit executed directly on the engine with zero allocs.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum LiveEdit {
    InstrumentMix {
        gain: f32,
        pan: f32,
        tune: f64,
    },
    BusMix {
        bus: usize,
        gain: f32,
        pan: f32,
    },
    BusMute {
        bus: usize,
        muted: bool,
    },
    BusSend {
        bus: usize,
        send: usize,
        level: f32,
    },
    GroupMute {
        group: usize,
        muted: bool,
    },
    GroupPurged {
        group: usize,
        purged: bool,
    },
    GroupMix {
        group: usize,
        gain: f32,
        pan: f32,
        tune: f64,
    },
    GroupSource {
        group: usize,
        keytrack: f64,
        speed: f32,
        bus: usize,
    },
    GroupEnvelope {
        group: usize,
        envelope: Ahdsr,
    },
    GroupLfo {
        group: usize,
        lfo: usize,
        wave: u8,
        rate_hz: f32,
        fade_ms: f32,
        phase: f32,
        free_clock: bool,
    },
    EffectBypass {
        at: ir::RackAt,
        slot: u8,
        bypassed: bool,
    },
    EffectParam {
        at: ir::RackAt,
        slot: u8,
        param: u16,
        norm: f32,
    },
    ModRouteDepth {
        group: usize,
        route: usize,
        depth: f32,
    },
    ModRouteBypass {
        group: usize,
        route: usize,
        bypassed: bool,
    },
    ScriptBypass {
        slot: u8,
        bypassed: bool,
    },
}

/// Pure diagnostic observation structs (re-exported by `kontra-engine`).
#[derive(Clone, Debug)]
pub struct EqRouteObservation {
    pub voice_slot: usize,
    pub zone: usize,
    pub name: String,
    pub insert: u8,
    pub band: u8,
    pub source: Option<f32>,
    pub contribution_db: Option<f32>,
    pub band_gain_db: Option<f32>,
}

#[derive(Clone, Debug)]
pub struct RouteObservation {
    pub voice_slot: usize,
    pub zone: usize,
    pub name: String,
    pub route: ir::ModRoute,
    pub source: Option<f32>,
    pub routed: Option<f32>,
}

#[derive(Clone, Copy, Debug)]
pub struct BusRouteObservation {
    pub bus: usize,
    pub route: ir::ModRoute,
    pub amount: f32,
}

#[derive(Clone, Debug)]
pub struct VoiceEffectObservation {
    pub voice_slot: usize,
    pub zone: usize,
    pub insert: u8,
    pub target: ir::EffectKind,
}

#[derive(Clone, Debug)]
pub struct SharedEffectObservation {
    pub scope: &'static str,
    pub owner: usize,
    pub slot: usize,
    pub effect: Option<ir::Effect>,
}

// ---------------------------------------------------------------------------
// Generic ir::Effect parameter reflection
// ---------------------------------------------------------------------------

#[inline]
fn log_to_norm(v: f32, lo: f32, hi: f32) -> f32 {
    let v = v.clamp(lo, hi);
    ((v / lo).ln() / (hi / lo).ln()).clamp(0.0, 1.0)
}

#[inline]
fn norm_to_log(n: f32, lo: f32, hi: f32) -> f32 {
    lo * (hi / lo).powf(n.clamp(0.0, 1.0))
}

#[inline]
fn lin_to_norm(v: f32, lo: f32, hi: f32) -> f32 {
    ((v - lo) / (hi - lo)).clamp(0.0, 1.0)
}

#[inline]
fn norm_to_lin(n: f32, lo: f32, hi: f32) -> f32 {
    lo + n.clamp(0.0, 1.0) * (hi - lo)
}

#[inline]
pub fn gain_to_db(g: f32) -> f32 {
    if g <= 1e-4 {
        -60.0
    } else {
        (20.0 * g.log10()).clamp(-60.0, 24.0)
    }
}

#[inline]
pub fn db_to_gain(db: f32) -> f32 {
    if db <= -59.9 {
        0.0
    } else {
        10.0_f32.powf(db / 20.0)
    }
}

/// Human-readable neutral name for any [`ir::EffectKind`].
#[must_use]
pub fn effect_kind_name(kind: &ir::EffectKind) -> &'static str {
    use ir::EffectKind as K;
    match kind {
        K::Gain(_) => "Gain",
        K::Invert { .. } => "Invert",
        K::Stereo { .. } => "Stereo",
        K::Matrix(_) => "Matrix",
        K::Eq(_) => "EQ",
        K::EqPass { .. } => "Console EQ",
        K::Filter(_) => "Filter",
        K::Formant(_) => "Formant",
        K::Cascade(_) => "Cascade Filter",
        K::Clocked(_) => "Clocked Filter",
        K::Shaper(_) => "Shaper",
        K::Crush(_) => "Lo-Fi",
        K::Overdrive(_) => "Overdrive",
        K::Clipper(_) => "Clipper",
        K::RingMod(_) => "Ring Mod",
        K::Sends(_) => "Send Levels",
        K::Convolution { .. } => "Convolution",
        K::Reverb(_) => "Reverb",
        K::Compressor(_) => "Compressor",
        K::Strip(_) => "Channel Strip",
        K::Limiter(_) => "Limiter",
        K::Delay(_) => "Delay",
        K::Scanner(_) => "Vibrato",
        K::Shifter(_) => "Pitch Delay",
        K::Phaser(_) => "Phaser",
        K::Notches(_) => "Phaser",
        K::Ensemble(_) => "Chorus",
        K::CombBank(_) => "Flanger",
        K::Comb(_) => "Comb",
        K::Transient(_) => "Transient",
        K::Rotary(_) => "Rotary",
        K::Gater(_) => "Gater",
        K::BeatMasher(_) => "Beat Masher",
        K::BeatSlicer(_) => "Beat Slicer",
        K::ReverseGrain(_) => "Reverse Grain",
        K::TransposeStretch(_) => "Pitch Stretch",
        K::DualDelay(_) => "Dual Delay",
        K::StereoDetune(_) => "Detune",
        K::Wah(_) => "Wah",
        K::AmpStack(_) => "Amp",
        K::Cabinet(_) => "Cabinet",
        K::ColorSat(_) => "Saturator",
        K::SpectralMorph(_) => "Spectral Morph",
        K::Gate(_) => "Gate",
        K::AutoWah(_) => "Auto-Wah",
        K::Tremolo(_) => "Tremolo",
        K::MultibandComp(_) => "Multiband Comp",
        K::ReverbDelight(_) => "Combo Reverb",
        K::SurroundPanner(_) => "Surround Panner",
        K::Superfast100(_) => "High-Gain Amp",
        K::Chainsaw(_) => "Chainsaw",
        K::EpPreamps(_) => "EP Preamp",
        K::Fuzz(_) => "Fuzz",
        K::BigFuzz(_) => "Big Fuzz",
        K::Other => "Effect",
        K::OtherWet => "Wet Effect",
    }
}

/// Mapping between a normalized `0..=1` control and an effect's stored value.
#[derive(Clone, Copy, Debug)]
enum ParamLaw {
    /// Direct `0..=1` value.
    Unit,
    /// Linear `lo..=hi`.
    Lin(f32, f32),
    /// Logarithmic `lo..=hi`.
    Log(f32, f32),
    /// Linear `0..=max` scaled by `max` (`v / max` and `norm * max`).
    Scale(f32),
    /// Linear dB `lo..=hi` backed by linear gain (`gain_to_db` / `db_to_gain`).
    /// `return_db`: `true` if [`apply_effect_param_norm`] returns dB, `false` if linear gain.
    GainDb { lo: f32, hi: f32, return_db: bool },
}

#[derive(Clone, Copy)]
enum ParamOps {
    Standard {
        law: ParamLaw,
        get: fn(&ir::Effect) -> f32,
        set: fn(&mut ir::Effect, f32) -> f32,
    },
    Custom {
        /// The range `reflect` maps over, in the unit it returns.
        taper: fn(&ir::Effect) -> ParamTaper,
        reflect: fn(&ir::Effect) -> (f32, f32),
        apply: fn(&mut ir::Effect, f32) -> f32,
    },
}

/// Declarative descriptor for one editable effect parameter.
#[derive(Clone, Copy)]
struct EffectParamSpec {
    id: u16,
    name: &'static str,
    default_norm: f32,
    unit: ParamUnit,
    ops: ParamOps,
}

impl EffectParamSpec {
    #[inline]
    fn taper(&self, effect: &ir::Effect) -> ParamTaper {
        match self.ops {
            ParamOps::Standard { law, .. } => match law {
                ParamLaw::Unit => ParamTaper::Unit,
                ParamLaw::Lin(lo, hi) | ParamLaw::GainDb { lo, hi, .. } => {
                    ParamTaper::Linear(lo, hi)
                }
                ParamLaw::Log(lo, hi) => ParamTaper::Log(lo, hi),
                ParamLaw::Scale(max) => ParamTaper::Linear(0.0, max),
            },
            ParamOps::Custom { taper, .. } => taper(effect),
        }
    }

    #[inline]
    fn reflect(&self, effect: &ir::Effect) -> (f32, f32) {
        match self.ops {
            ParamOps::Standard { law, get, .. } => {
                let raw = get(effect);
                match law {
                    ParamLaw::Unit => (raw.clamp(0.0, 1.0), raw),
                    ParamLaw::Lin(lo, hi) => (lin_to_norm(raw, lo, hi), raw),
                    ParamLaw::Log(lo, hi) => (log_to_norm(raw, lo, hi), raw),
                    ParamLaw::Scale(max) => (raw.clamp(0.0, max) / max, raw),
                    ParamLaw::GainDb { lo, hi, .. } => {
                        let db = gain_to_db(raw);
                        (lin_to_norm(db, lo, hi), db)
                    }
                }
            }
            ParamOps::Custom { reflect, .. } => reflect(effect),
        }
    }

    #[inline]
    fn apply(&self, effect: &mut ir::Effect, norm: f32) -> f32 {
        match self.ops {
            ParamOps::Standard { law, set, .. } => match law {
                ParamLaw::Unit => set(effect, norm),
                ParamLaw::Lin(lo, hi) => set(effect, norm_to_lin(norm, lo, hi)),
                ParamLaw::Log(lo, hi) => set(effect, norm_to_log(norm, lo, hi)),
                ParamLaw::Scale(max) => set(effect, norm * max),
                ParamLaw::GainDb { lo, hi, return_db } => {
                    let db = norm_to_lin(norm, lo, hi);
                    let gain = set(effect, db_to_gain(db));
                    if return_db { db } else { gain }
                }
            },
            ParamOps::Custom { apply, .. } => apply(effect, norm),
        }
    }
}

struct EffectParamTable {
    params: &'static [EffectParamSpec],
    /// `Compressor` and `Strip` return the clamped `norm` from [`apply_effect_param_norm`].
    apply_returns_norm: bool,
}

#[inline]
fn delay_time_ms(time: ir::DelayTime) -> f32 {
    match time {
        ir::DelayTime::Ms(ms) => ms,
        ir::DelayTime::Beats(b) => b * 500.0,
    }
}

fn reflect_shaper_drive(s: &ir::Shaper) -> (f32, f32) {
    let amt = match &s.curve {
        ir::DriveCurve::Soft(x)
        | ir::DriveCurve::Power(x)
        | ir::DriveCurve::Sine(x)
        | ir::DriveCurve::Fold(x)
        | ir::DriveCurve::Tanh(x)
        | ir::DriveCurve::Atan(x)
        | ir::DriveCurve::Saturate(x)
        | ir::DriveCurve::Table { drive: x, .. }
        | ir::DriveCurve::MonoTable { drive: x, .. }
        | ir::DriveCurve::Blend { drive: x, .. }
        | ir::DriveCurve::AsymBlend { t: x, .. } => *x,
    };
    let drive_n = match &s.curve {
        ir::DriveCurve::Soft(_) => lin_to_norm(amt, -1.0, 1.0),
        ir::DriveCurve::Power(_) | ir::DriveCurve::AsymBlend { .. } => amt.clamp(0.0, 1.0),
        _ => log_to_norm(amt.max(0.1), 0.1, 20.0),
    };
    (drive_n, amt)
}

fn shaper_drive_taper(s: &ir::Shaper) -> ParamTaper {
    match &s.curve {
        ir::DriveCurve::Soft(_) => ParamTaper::Linear(-1.0, 1.0),
        ir::DriveCurve::Power(_) | ir::DriveCurve::AsymBlend { .. } => ParamTaper::Unit,
        _ => ParamTaper::Log(0.1, 20.0),
    }
}

/// The static curve of a waveshaper: the output for each of `points` inputs from silence to full
/// scale. `None` for every other effect. Allocates: control thread only.
#[must_use]
pub fn drive_transfer(kind: &ir::EffectKind, points: usize) -> Option<Vec<f32>> {
    let ir::EffectKind::Shaper(s) = kind else {
        return None;
    };
    let curve = kontra_effects::processors::curve(&s.curve);
    let last = points.saturating_sub(1).max(1) as f32;
    Some(
        (0..points)
            .map(|i| curve.clone().transfer(i as f32 / last))
            .collect(),
    )
}

/// Whether `kind` follows the tempo somewhere: its reflected times and rates are then only what
/// they are at one tempo, and setting them back does not bring the tie back.
#[must_use]
pub fn follows_tempo(kind: &ir::EffectKind) -> bool {
    use ir::EffectKind as K;
    let beats = |t: &ir::DelayTime| matches!(t, ir::DelayTime::Beats(_));
    let synced = |r: &ir::Rate| !matches!(r, ir::Rate::Hz(_));
    match kind {
        K::Delay(d) => beats(&d.time) || synced(&d.rate),
        K::DualDelay(d) => beats(&d.time_l) || beats(&d.time_r),
        K::Shifter(s) => beats(&s.time),
        K::Phaser(p) => synced(&p.rate),
        K::Notches(p) => synced(&p.rate),
        K::CombBank(c) => synced(&c.rate),
        K::Gater(g) => synced(&g.rate),
        K::Tremolo(t) => synced(&t.rate),
        K::EpPreamps(e) => synced(&e.trem_rate),
        K::ReverbDelight(v) => synced(&v.trem_rate),
        _ => false,
    }
}

fn apply_shaper_drive(s: &mut ir::Shaper, norm: f32) -> f32 {
    match &mut s.curve {
        ir::DriveCurve::Soft(x) => {
            *x = norm_to_lin(norm, -1.0, 1.0);
            *x
        }
        ir::DriveCurve::Power(x) | ir::DriveCurve::AsymBlend { t: x, .. } => {
            *x = norm;
            *x
        }
        other => {
            let x = other.amount_mut();
            *x = norm_to_log(norm, 0.1, 20.0);
            *x
        }
    }
}

const fn mix_param(id: u16, default_norm: f32) -> EffectParamSpec {
    EffectParamSpec {
        id,
        name: "Mix",
        default_norm,
        unit: ParamUnit::Percent,
        ops: ParamOps::Custom {
            taper: |_| ParamTaper::Unit,
            reflect: |e| {
                let mix = (1.0 - e.dry).clamp(0.0, 1.0);
                (mix, mix)
            },
            apply: |e, norm| {
                e.dry = 1.0 - norm;
                norm
            },
        },
    }
}

const fn output_param(id: u16) -> EffectParamSpec {
    EffectParamSpec {
        id,
        name: "Output",
        default_norm: 0.75,
        unit: ParamUnit::Db,
        ops: ParamOps::Standard {
            law: ParamLaw::GainDb {
                lo: -36.0,
                hi: 12.0,
                return_db: false,
            },
            get: |e| e.output,
            set: |e, g| {
                e.output = g;
                g
            },
        },
    }
}

#[expect(
    clippy::indexing_slicing,
    reason = "runs at compile time, below the length"
)]
const fn assert_valid_table(specs: &[EffectParamSpec]) {
    assert!(specs.len() <= MAX_EFFECT_PARAMS);
    let mut i = 0;
    while i < specs.len() {
        assert!(specs[i].id == i as u16);
        i += 1;
    }
}

macro_rules! effect_params_munch {
    ($pat:pat => [ $($out:expr,)* ]) => {
        &[ $($out,)* ]
    };
    ($pat:pat => [ $($out:expr,)* ] $id:literal : mix($def:expr); $($rest:tt)*) => {
        effect_params_munch!($pat => [ $($out,)* mix_param($id, $def), ] $($rest)*)
    };
    ($pat:pat => [ $($out:expr,)* ] $id:literal : output; $($rest:tt)*) => {
        effect_params_munch!($pat => [ $($out,)* output_param($id), ] $($rest)*)
    };
    ($pat:pat => [ $($out:expr,)* ] $id:literal : $name:literal, $def:expr, $unit:ident, $law:expr, field $field:expr; $($rest:tt)*) => {
        effect_params_munch!($pat => [
            $($out,)*
            EffectParamSpec {
                id: $id,
                name: $name,
                default_norm: $def,
                unit: ParamUnit::$unit,
                ops: ParamOps::Standard {
                    law: $law,
                    get: |e| match &e.kind {
                        #[allow(unused_variables)]
                        $pat => $field,
                        _ => 0.0,
                    },
                    set: |e, v| match &mut e.kind {
                        #[allow(unused_variables)]
                        $pat => {
                            $field = v;
                            v
                        }
                        _ => 0.0,
                    },
                },
            },
        ] $($rest)*)
    };
    ($pat:pat => [ $($out:expr,)* ] $id:literal : $name:literal, $def:expr, $unit:ident, $law:expr, delay_time $field:expr; $($rest:tt)*) => {
        effect_params_munch!($pat => [
            $($out,)*
            EffectParamSpec {
                id: $id,
                name: $name,
                default_norm: $def,
                unit: ParamUnit::$unit,
                ops: ParamOps::Standard {
                    law: $law,
                    get: |e| match &e.kind {
                        #[allow(unused_variables)]
                        $pat => delay_time_ms($field),
                        _ => 0.0,
                    },
                    set: |e, ms| match &mut e.kind {
                        #[allow(unused_variables)]
                        $pat => {
                            $field = ir::DelayTime::Ms(ms);
                            ms
                        }
                        _ => 0.0,
                    },
                },
            },
        ] $($rest)*)
    };
    ($pat:pat => [ $($out:expr,)* ] $id:literal : $name:literal, $def:expr, $unit:ident, $law:expr, rate $field:expr; $($rest:tt)*) => {
        effect_params_munch!($pat => [
            $($out,)*
            EffectParamSpec {
                id: $id,
                name: $name,
                default_norm: $def,
                unit: ParamUnit::$unit,
                ops: ParamOps::Standard {
                    law: $law,
                    get: |e| match &e.kind {
                        #[allow(unused_variables)]
                        $pat => rate_to_hz($field, 120.0),
                        _ => 0.0,
                    },
                    set: |e, hz| match &mut e.kind {
                        #[allow(unused_variables)]
                        $pat => {
                            $field = ir::Rate::Hz(hz);
                            hz
                        }
                        _ => 0.0,
                    },
                },
            },
        ] $($rest)*)
    };
    ($pat:pat => [ $($out:expr,)* ] $id:literal : $name:literal, $def:expr, $unit:ident, opt_log_above($lo:expr, $hi:expr, $thresh:expr), $field:expr; $($rest:tt)*) => {
        effect_params_munch!($pat => [
            $($out,)*
            EffectParamSpec {
                id: $id,
                name: $name,
                default_norm: $def,
                unit: ParamUnit::$unit,
                ops: ParamOps::Custom {
                    taper: |_| ParamTaper::Log($lo, $hi),
                    reflect: |e| match &e.kind {
                        #[allow(unused_variables)]
                        $pat => {
                            let hz = $field.unwrap_or($lo);
                            (log_to_norm(hz, $lo, $hi), hz)
                        }
                        _ => (0.0, 0.0),
                    },
                    apply: |e, norm| match &mut e.kind {
                        #[allow(unused_variables)]
                        $pat => {
                            let hz = norm_to_log(norm, $lo, $hi);
                            $field = (norm > $thresh).then_some(hz);
                            hz
                        }
                        _ => 0.0,
                    },
                },
            },
        ] $($rest)*)
    };
    ($pat:pat => [ $($out:expr,)* ] $id:literal : $name:literal, $def:expr, $unit:ident, opt_log_below($lo:expr, $hi:expr, $thresh:expr), $field:expr; $($rest:tt)*) => {
        effect_params_munch!($pat => [
            $($out,)*
            EffectParamSpec {
                id: $id,
                name: $name,
                default_norm: $def,
                unit: ParamUnit::$unit,
                ops: ParamOps::Custom {
                    taper: |_| ParamTaper::Log($lo, $hi),
                    reflect: |e| match &e.kind {
                        #[allow(unused_variables)]
                        $pat => {
                            let hz = $field.unwrap_or($hi);
                            (log_to_norm(hz, $lo, $hi), hz)
                        }
                        _ => (0.0, 0.0),
                    },
                    apply: |e, norm| match &mut e.kind {
                        #[allow(unused_variables)]
                        $pat => {
                            let hz = norm_to_log(norm, $lo, $hi);
                            $field = (norm < $thresh).then_some(hz);
                            hz
                        }
                        _ => 0.0,
                    },
                },
            },
        ] $($rest)*)
    };
    ($pat:pat => [ $($out:expr,)* ] $id:literal : $name:literal, $def:expr, $unit:ident, $law:expr, get $get:expr, set |$v:ident| $set:expr; $($rest:tt)*) => {
        effect_params_munch!($pat => [
            $($out,)*
            EffectParamSpec {
                id: $id,
                name: $name,
                default_norm: $def,
                unit: ParamUnit::$unit,
                ops: ParamOps::Standard {
                    law: $law,
                    get: |e| match &e.kind {
                        #[allow(unused_variables)]
                        $pat => $get,
                        _ => 0.0,
                    },
                    set: |e, $v| match &mut e.kind {
                        #[allow(unused_variables)]
                        $pat => $set,
                        _ => 0.0,
                    },
                },
            },
        ] $($rest)*)
    };
    ($pat:pat => [ $($out:expr,)* ] $id:literal : $name:literal, $def:expr, $unit:ident, taper $taper:expr, reflect $ref:expr, apply |$n:ident| $app:expr; $($rest:tt)*) => {
        effect_params_munch!($pat => [
            $($out,)*
            EffectParamSpec {
                id: $id,
                name: $name,
                default_norm: $def,
                unit: ParamUnit::$unit,
                ops: ParamOps::Custom {
                    taper: |e| match &e.kind {
                        #[allow(unused_variables)]
                        $pat => $taper,
                        _ => ParamTaper::Unit,
                    },
                    reflect: |e| match &e.kind {
                        #[allow(unused_variables)]
                        $pat => $ref,
                        _ => (0.0, 0.0),
                    },
                    apply: |e, $n| match &mut e.kind {
                        #[allow(unused_variables)]
                        $pat => $app,
                        _ => 0.0,
                    },
                },
            },
        ] $($rest)*)
    };
}

macro_rules! effect_params {
    ($name:ident, $pat:pat => [ $($body:tt)* ]) => {
        const $name: &[EffectParamSpec] = {
            #[allow(unused_imports)]
            use ParamLaw::*;
            #[allow(unused_imports)]
            use ir::EffectKind as K;
            const ITEMS: &[EffectParamSpec] = effect_params_munch!($pat => [] $($body)*);
            assert_valid_table(ITEMS);
            ITEMS
        };
    };
}

macro_rules! compressor_params {
    ($name:ident, $pat:pat => $c:expr) => {
        effect_params!($name, $pat => [
            0: "Threshold", 0.7,  Db,      Lin(-60.0, 0.0),  field $c.threshold_db;
            1: "Ratio",     0.46, Ratio,   Log(1.0, 20.0),   field $c.ratio;
            2: "Attack",    0.4,  Ms,      Log(0.1, 200.0),  field $c.attack_ms;
            3: "Release",   0.45, Ms,      Log(5.0, 2000.0), field $c.release_ms;
            4: "Knee",      0.25, Db,      Lin(0.0, 24.0),   field $c.knee_db;
            5: "Makeup",    0.33, Db,      Lin(-12.0, 24.0), field $c.makeup_db;
            6: "Mix",       1.0,  Percent, Unit,             field $c.mix;
            7: output;
        ]);
    };
}

effect_params!(FILTER_PARAMS, K::Filter(f) => [
    0: "Cutoff", 0.67, Hz, Log(20.0, 20_000.0), field f.hz;
    1: "Resonance", 0.1, Plain, Log(0.5, 24.0),
        get {
            let last = usize::from(f.stages.max(1)).saturating_sub(1).min(2);
            let damp = f.damping.get(last).copied().unwrap_or(1.0);
            1.0 / damp.max(0.02)
        },
        set |q| {
            let last = usize::from(f.stages.max(1)).saturating_sub(1).min(2);
            let damp = f.damping.get(last).copied().unwrap_or(1.0);
            let scale = (1.0 / q) / damp.max(1e-6);
            for k in &mut f.damping {
                *k = (*k * scale).clamp(0.02, 2.0);
            }
            q
        };
    2: "Gain", 0.5, Db, GainDb { lo: -24.0, hi: 24.0, return_db: true }, field f.gain;
    3: mix(1.0);
    4: output;
]);

effect_params!(EQ_PARAMS, K::Eq(bands) => [
    0:  "Low Freq",   0.5,  Hz,    Log(20.0, 20_000.0), field bands[0].hz;
    1:  "Low Gain",   0.5,  Db,    Lin(-24.0, 24.0),    field bands[0].gain_db;
    2:  "Low Q",      0.33, Plain, Log(0.3, 12.0),      field bands[0].q;
    3:  "LoMid Freq", 0.5,  Hz,    Log(20.0, 20_000.0), field bands[1].hz;
    4:  "LoMid Gain", 0.5,  Db,    Lin(-24.0, 24.0),    field bands[1].gain_db;
    5:  "LoMid Q",    0.33, Plain, Log(0.3, 12.0),      field bands[1].q;
    6:  "HiMid Freq", 0.5,  Hz,    Log(20.0, 20_000.0), field bands[2].hz;
    7:  "HiMid Gain", 0.5,  Db,    Lin(-24.0, 24.0),    field bands[2].gain_db;
    8:  "HiMid Q",    0.33, Plain, Log(0.3, 12.0),      field bands[2].q;
    9:  "High Freq",  0.5,  Hz,    Log(20.0, 20_000.0), field bands[3].hz;
    10: "High Gain",  0.5,  Db,    Lin(-24.0, 24.0),    field bands[3].gain_db;
    11: "High Q",     0.33, Plain, Log(0.3, 12.0),      field bands[3].q;
    12: output;
]);

effect_params!(EQ_PASS_PARAMS, K::EqPass { bands, hp_hz, lp_hz } => [
    0:  "B1 Freq", 0.5, Hz, Log(20.0, 20_000.0),              field bands[0].hz;
    1:  "B1 Gain", 0.5, Db, Lin(-24.0, 24.0),                 field bands[0].gain_db;
    2:  "B2 Freq", 0.5, Hz, Log(20.0, 20_000.0),              field bands[1].hz;
    3:  "B2 Gain", 0.5, Db, Lin(-24.0, 24.0),                 field bands[1].gain_db;
    4:  "B3 Freq", 0.5, Hz, Log(20.0, 20_000.0),              field bands[2].hz;
    5:  "B3 Gain", 0.5, Db, Lin(-24.0, 24.0),                 field bands[2].gain_db;
    6:  "B4 Freq", 0.5, Hz, Log(20.0, 20_000.0),              field bands[3].hz;
    7:  "B4 Gain", 0.5, Db, Lin(-24.0, 24.0),                 field bands[3].gain_db;
    8:  "HP Freq", 0.0, Hz, opt_log_above(20.0, 2_000.0, 0.01),   *hp_hz;
    9:  "LP Freq", 1.0, Hz, opt_log_below(1_000.0, 20_000.0, 0.99), *lp_hz;
    10: output;
]);

compressor_params!(COMPRESSOR_PARAMS, K::Compressor(c) => c);
compressor_params!(STRIP_PARAMS, K::Strip(s) => s.compressor);

effect_params!(LIMITER_PARAMS, K::Limiter(l) => [
    0: "Input",   0.0, Db, Lin(0.0, 24.0),   field l.input_db;
    1: "Ceiling", 1.0, Db, Lin(-24.0, 0.0),  field l.ceiling_db;
    2: "Attack",  0.2, Ms, Log(0.1, 50.0),   field l.attack_ms;
    3: "Release", 0.4, Ms, Log(1.0, 1000.0), field l.release_ms;
    4: output;
]);

effect_params!(TRANSIENT_PARAMS, K::Transient(t) => [
    0: "Attack",  0.5, Percent, Lin(-1.0, 1.0),   field t.attack;
    1: "Sustain", 0.5, Percent, Lin(-1.0, 1.0),   field t.sustain;
    2: "Gain",    0.5, Db,      Lin(-12.0, 12.0), field t.gain_db;
    3: output;
]);

effect_params!(REVERB_PARAMS, K::Reverb(r) => [
    0: "Decay", 0.45, Ms,
        taper ParamTaper::Log(100.0, 20_000.0),
        reflect (log_to_norm(r.seconds.max(0.1), 0.1, 20.0), r.seconds * 1000.0),
        apply |norm| {
            r.seconds = norm_to_log(norm, 0.1, 20.0);
            r.seconds
        };
    1: "Size",      0.5,  Percent, Unit,                field r.size;
    2: "Pre-Delay", 0.08, Ms,      Lin(0.0, 250.0),     field r.predelay_ms;
    3: "Damping",   0.5,  Percent, Unit,                field r.damping;
    4: "High Cut",  0.8,  Hz,      Log(500.0, 20_000.0), field r.high_cut_hz;
    5: "Stereo",    1.0,  Percent, Unit,                field r.stereo;
    6: mix(0.35);
    7: output;
]);

effect_params!(DELAY_PARAMS, K::Delay(d) => [
    0: "Time", 0.5, Ms, Log(1.0, 2000.0), delay_time d.time;
    1: "Feedback", 0.35, Percent, Scale(0.98),
        get d.feedback[0][0].abs().max(d.feedback[1][1].abs()),
        set |fb| {
            d.feedback[0][0] = fb;
            d.feedback[1][1] = fb;
            fb
        };
    2: "Damping",   0.75, Hz, Log(500.0, 20_000.0), field d.damping_hz;
    3: "Low Cut",   0.15, Hz, Log(20.0, 2000.0),    field d.low_cut_hz;
    4: "Mod Depth", 0.0,  Ms, Lin(0.0, 20.0),       field d.depth_ms;
    5: mix(0.35);
    6: output;
]);

effect_params!(DUAL_DELAY_PARAMS, K::DualDelay(d) => [
    0: "Time L",   0.5,  Ms,      Log(1.0, 2000.0), delay_time d.time_l;
    1: "Time R",   0.5,  Ms,      Log(1.0, 2000.0), delay_time d.time_r;
    2: "FB L",     0.35, Percent, Scale(0.98),      field d.feedback_l;
    3: "FB R",     0.35, Percent, Scale(0.98),      field d.feedback_r;
    4: "Cross FB", 0.0,  Percent, Scale(0.98),      field d.cross_feedback;
    5: mix(0.35);
    6: output;
]);

effect_params!(PHASER_PARAMS, K::Phaser(p) => [
    0: "Rate",     0.35, Hz,      Log(0.05, 16.0),   rate p.rate;
    1: "Center",   0.5,  Hz,      Log(40.0, 8000.0), field p.hz;
    2: "Spread",   0.5,  Hz,      Log(20.0, 8000.0), field p.spread_hz;
    3: "Feedback", 0.5,  Percent, Lin(-0.95, 0.95),  field p.feedback;
    4: mix(0.5);
    5: output;
]);

effect_params!(NOTCHES_PARAMS, K::Notches(p) => [
    0: "Rate",     0.35, Hz,      Log(0.05, 16.0),   rate p.rate;
    1: "Center",   0.5,  Hz,      Log(40.0, 8000.0), field p.hz;
    2: "Depth",    0.5,  Percent, Unit,              field p.depth;
    3: "Feedback", 0.5,  Percent, Lin(-0.95, 0.95),  field p.feedback;
    4: "Mix",      0.5,  Percent, Unit,              field p.mix;
    5: output;
]);

effect_params!(ENSEMBLE_PARAMS, K::Ensemble(e) => [
    0: "Rate",     0.35, Hz,      Log(0.05, 12.0), field e.hz;
    1: "Depth",    0.5,  Percent, Unit,            field e.sweep;
    2: "Feedback", 0.5,  Percent, Lin(-0.9, 0.9),  field e.feedback;
    3: "Wet",      0.5,  Percent, Unit,            field e.wet;
    4: output;
]);

effect_params!(OVERDRIVE_PARAMS, K::Overdrive(o) => [
    0: "Drive", 0.35, Plain,   Log(0.5, 40.0),                                 field o.drive;
    1: "Mix",   1.0,  Percent, Unit,                                           field o.mix;
    2: "Level", 0.67, Db,      GainDb { lo: -24.0, hi: 12.0, return_db: true }, field o.level;
    3: output;
]);

effect_params!(CLIPPER_PARAMS, K::Clipper(c) => [
    0: "Drive",      0.35, Plain,   Log(0.5, 40.0),       field c.drive;
    1: "Tone",       0.75, Hz,      Log(400.0, 20_000.0), field c.tone_hz;
    2: "Saturation", 0.5,  Percent, Unit,                 field c.saturation;
    3: mix(1.0);
    4: output;
]);

effect_params!(CRUSH_PARAMS, K::Crush(c) => [
    0: "Rate",  1.0,  Hz,      Log(200.0, 48_000.0), field c.rate;
    1: "Bits",  0.65, Plain,   Lin(1.0, 24.0),       field c.bits;
    2: "Noise", 0.0,  Percent, Unit,                 field c.noise;
    3: output;
]);

effect_params!(RING_MOD_PARAMS, K::RingMod(r) => [
    0: "Freq",  0.45, Hz,      Log(20.0, 8000.0), field r.hz;
    1: "Drive", 0.25, Plain,   Lin(0.0, 4.0),     field r.drive;
    2: "Wet",   0.5,  Percent, Unit,              field r.wet;
    3: output;
]);

effect_params!(STEREO_PARAMS, K::Stereo { width, pan } => [
    0: "Width", 0.5, Percent,
        taper ParamTaper::Linear(0.0, 2.0),
        reflect (width.clamp(0.0, 1.0), *width * 2.0),
        apply |norm| {
            *width = norm;
            *width
        };
    1: "Pan", 0.5, Pan, Lin(-1.0, 1.0), field *pan;
    2: output;
]);

effect_params!(GAIN_PARAMS, K::Gain(g) => [
    0: "Gain", (0.0_f32 - -60.0) / (24.0 - -60.0), Db,
        GainDb { lo: -60.0, hi: 24.0, return_db: false }, field *g;
]);

effect_params!(FORMANT_PARAMS, K::Formant(f) => [
    0: "Talk",  0.5, Percent, Unit, field f.talk;
    1: "Sharp", 0.5, Percent, Unit, field f.sharp;
    2: "Size",  0.5, Percent, Unit, field f.size;
    3: mix(1.0);
    4: output;
]);

effect_params!(ROTARY_PARAMS, K::Rotary(r) => [
    0: "Slow Hz",  0.2, Hz,      Lin(0.2, 4.0),  field r.horn_slow_hz;
    1: "Fast Hz",  0.5, Hz,      Lin(2.0, 12.0), field r.horn_fast_hz;
    2: "Balance",  0.5, Pan,     Lin(-1.0, 1.0), field r.balance;
    3: "Distance", 0.5, Percent, Unit,           field r.distance;
    4: "Mix",      1.0, Percent, Unit,           field r.mix;
]);

effect_params!(SENDS_PARAMS, K::Sends(levels) => [
    0: "Send 1", 0.0, Db, GainDb { lo: -60.0, hi: 12.0, return_db: false }, field levels[0];
    1: "Send 2", 0.0, Db, GainDb { lo: -60.0, hi: 12.0, return_db: false }, field levels[1];
    2: "Send 3", 0.0, Db, GainDb { lo: -60.0, hi: 12.0, return_db: false }, field levels[2];
    3: "Send 4", 0.0, Db, GainDb { lo: -60.0, hi: 12.0, return_db: false }, field levels[3];
    4: "Send 5", 0.0, Db, GainDb { lo: -60.0, hi: 12.0, return_db: false }, field levels[4];
    5: "Send 6", 0.0, Db, GainDb { lo: -60.0, hi: 12.0, return_db: false }, field levels[5];
    6: "Send 7", 0.0, Db, GainDb { lo: -60.0, hi: 12.0, return_db: false }, field levels[6];
    7: "Send 8", 0.0, Db, GainDb { lo: -60.0, hi: 12.0, return_db: false }, field levels[7];
]);

effect_params!(SHAPER_PARAMS, K::Shaper(s) => [
    0: "Drive", 0.5, Plain,
        taper shaper_drive_taper(s),
        reflect reflect_shaper_drive(s),
        apply |norm| apply_shaper_drive(s, norm);
    1: "Tone LP", 1.0, Hz, opt_log_below(200.0, 20_000.0, 0.995), s.lowpass_hz;
    2: "Low Cut", 0.0, Hz, opt_log_above(20.0, 2000.0, 0.005),    s.highpass_hz;
    3: mix(1.0);
    4: output;
]);

effect_params!(COLOR_SAT_PARAMS, K::ColorSat(c) => [
    0: "Drive",  0.3, Percent, Unit,                field c.drive;
    1: "Bass",   0.5, Db,      Lin(-18.0, 18.0),    field c.bass_db;
    2: "Mid",    0.5, Db,      Lin(-18.0, 18.0),    field c.mid_db;
    3: "Treble", 0.5, Db,      Lin(-18.0, 18.0),    field c.treble_db;
    4: "LPF",    1.0, Hz,      Log(500.0, 20_000.0), field c.lpf_hz;
    5: "HPF",    0.0, Hz,      Log(20.0, 2000.0),   field c.hpf_hz;
    6: "Mix",    1.0, Percent, Unit,                field c.mix;
    7: output;
]);

effect_params!(CABINET_PARAMS, K::Cabinet(c) => [
    0: "Size",   0.5, Plain,   Lin(-1.0, 1.0),   field c.size;
    1: "Air",    0.3, Percent, Unit,             field c.air;
    2: "Bass",   0.5, Db,      Lin(-18.0, 18.0), field c.bass_db;
    3: "Treble", 0.5, Db,      Lin(-18.0, 18.0), field c.treble_db;
    4: mix(1.0);
    5: output;
]);

effect_params!(AMP_STACK_PARAMS, K::AmpStack(a) => [
    0: "Gain",     0.5, Percent, Unit,             field a.preamp_gain;
    1: "Drive",    0.5, Percent, Unit,             field a.drive;
    2: "Bass",     0.5, Db,      Lin(-15.0, 15.0), field a.bass_db;
    3: "Mid",      0.5, Db,      Lin(-15.0, 15.0), field a.mid_db;
    4: "Treble",   0.5, Db,      Lin(-15.0, 15.0), field a.treble_db;
    5: "Presence", 0.5, Db,      Lin(-15.0, 15.0), field a.presence_db;
    6: "Master",   0.7, Percent, Unit,             field a.master;
    7: output;
]);

effect_params!(SUPERFAST100_PARAMS, K::Superfast100(a) => [
    0: "Gain",     0.5,  Percent, Unit,             field a.gain;
    1: "Bass",     0.5,  Db,      Lin(-15.0, 15.0), field a.bass_db;
    2: "Mid",      0.5,  Db,      Lin(-15.0, 15.0), field a.mid_db;
    3: "Treble",   0.5,  Db,      Lin(-15.0, 15.0), field a.treble_db;
    4: "Presence", 0.5,  Db,      Lin(-15.0, 15.0), field a.presence_db;
    5: "Master",   0.7,  Percent, Unit,             field a.master;
    6: "Output",   0.67, Db,      Lin(-24.0, 12.0), field a.output_db;
]);

effect_params!(EP_PREAMPS_PARAMS, K::EpPreamps(e) => [
    0: "Drive",      0.4,  Percent, Unit,             field e.drive;
    1: "Bass",       0.5,  Db,      Lin(-15.0, 15.0), field e.bass_db;
    2: "Mid",        0.5,  Db,      Lin(-15.0, 15.0), field e.mid_db;
    3: "Treble",     0.5,  Db,      Lin(-15.0, 15.0), field e.treble_db;
    4: "Trem Rate",  0.4,  Hz,      Log(0.2, 20.0),   rate e.trem_rate;
    5: "Trem Depth", 0.0,  Percent, Unit,             field e.trem_depth;
    6: "Output",     0.67, Db,      Lin(-24.0, 12.0), field e.output_db;
]);

effect_params!(FUZZ_PARAMS, K::Fuzz(f) => [
    0: "Gain",   0.6, Percent, Unit,             field f.gain;
    1: "Tone",   0.5, Percent, Unit,             field f.tone;
    2: "Bias",   0.5, Percent, Unit,             field f.bias;
    3: "Bass",   0.5, Db,      Lin(-15.0, 15.0), field f.bass_db;
    4: "Treble", 0.5, Db,      Lin(-15.0, 15.0), field f.treble_db;
    5: "Mix",    1.0, Percent, Unit,             field f.mix;
    6: "Level",  0.7, Percent, Unit,             field f.level;
]);

effect_params!(BIG_FUZZ_PARAMS, K::BigFuzz(f) => [
    0: "Sustain", 0.6, Percent, Unit,             field f.sustain;
    1: "Tone",    0.5, Percent, Unit,             field f.tone;
    2: "Bass",    0.5, Db,      Lin(-15.0, 15.0), field f.bass_db;
    3: "Treble",  0.5, Db,      Lin(-15.0, 15.0), field f.treble_db;
    4: "Mix",     1.0, Percent, Unit,             field f.mix;
    5: "Level",   0.7, Percent, Unit,             field f.level;
]);

effect_params!(CHAINSAW_PARAMS, K::Chainsaw(c) => [
    0: "Drive", 0.6, Percent, Unit, field c.drive;
    1: "Low",   0.5, Percent, Unit, field c.low;
    2: "High",  0.5, Percent, Unit, field c.high;
    3: "Mix",   1.0, Percent, Unit, field c.mix;
    4: "Level", 0.7, Percent, Unit, field c.level;
]);

effect_params!(COMB_BANK_PARAMS, K::CombBank(c) => [
    0: "Rate",     0.3, Hz,      Log(0.05, 16.0),   rate c.rate;
    1: "Depth",    0.5, Percent, Unit,              field c.depth;
    2: "Freq",     0.4, Hz,      Log(40.0, 4000.0), field c.root_hz;
    3: "Feedback", 0.6, Percent, Lin(-0.95, 0.95),  field c.feedback;
    4: "Damping",  0.3, Percent, Unit,              field c.damping;
    5: "Mix",      0.5, Percent, Unit,              field c.mix;
]);

effect_params!(WAH_PARAMS, K::Wah(w) => [
    0: "Pedal",     0.5, Hz,    Log(200.0, 4500.0), field w.peak_hz;
    1: "Resonance", 0.4, Plain, Log(0.5, 16.0),     field w.peak_q;
    2: "Gain",      0.5, Plain, Lin(0.0, 4.0),      field w.peak_gain;
    3: mix(1.0);
    4: output;
]);

effect_params!(AUTO_WAH_PARAMS, K::AutoWah(w) => [
    0: "Base Freq", 0.4,  Hz,      Log(100.0, 4000.0), field w.base_hz;
    1: "Depth",     0.6,  Percent, Unit,               field w.depth;
    2: "Sens",      0.5,  Percent, Unit,               field w.sensitivity;
    3: "Resonance", 0.5,  Percent, Lin(0.05, 0.95),    field w.resonance;
    4: "Attack",    0.2,  Ms,      Log(1.0, 200.0),    field w.attack_ms;
    5: "Release",   0.35, Ms,      Log(10.0, 1000.0),  field w.release_ms;
    6: "Mix",       1.0,  Percent, Unit,               field w.mix;
]);

effect_params!(GATE_PARAMS, K::Gate(g) => [
    0: "Threshold", 0.55, Db,      Lin(-90.0, 0.0),  field g.threshold_db;
    1: "Range",     0.0,  Db,      Lin(-90.0, 0.0),  field g.range_db;
    2: "Attack",    0.2,  Ms,      Log(0.1, 100.0),  field g.attack_ms;
    3: "Hold",      0.25, Ms,      Log(0.1, 500.0),  field g.hold_ms;
    4: "Release",   0.35, Ms,      Log(5.0, 2000.0), field g.release_ms;
    5: "Mix",       1.0,  Percent, Unit,             field g.mix;
]);

effect_params!(GATER_PARAMS, K::Gater(g) => [
    0: "Rate",  0.45, Hz,      Log(0.25, 32.0), rate g.rate;
    1: "Shape", 0.5,  Percent, Unit,            field g.shape;
    2: "Noise", 0.0,  Percent, Unit,            field g.noise;
    3: "Mix",   1.0,  Percent, Unit,            field g.mix;
]);

effect_params!(TREMOLO_PARAMS, K::Tremolo(t) => [
    0: "Rate",   0.45, Hz,      Log(0.1, 25.0),                                  rate t.rate;
    1: "Depth",  0.5,  Percent, Unit,                                            field t.depth;
    2: "Phase",  0.0,  Plain,   Lin(0.0, 360.0),                                 field t.stereo_phase_deg;
    3: "Smooth", 0.2,  Percent, Unit,                                            field t.smooth;
    4: "Gain",   0.67, Db,      GainDb { lo: -24.0, hi: 12.0, return_db: false }, field t.gain;
]);

effect_params!(SCANNER_PARAMS, K::Scanner(s) => [
    0: "Rate",  0.5, Hz,      Log(0.1, 20.0), field s.hz;
    1: "Blend", 0.5, Percent, Unit,           field s.blend;
    2: "High",  0.5, Percent, Unit,           field s.high;
    3: "Mix",   1.0, Percent, Unit,           field s.mix;
]);

effect_params!(SHIFTER_PARAMS, K::Shifter(s) => [
    0: "Pitch", 0.5, Semitones, Lin(-24.0, 24.0),
        get s.speed[0].max(0.125).log2() * 12.0,
        set |semi| {
            let ratio = 2.0f32.powf(semi / 12.0);
            s.speed = [ratio, ratio];
            semi
        };
    1: "Time",     0.4,  Ms,      Log(1.0, 1000.0), delay_time s.time;
    2: "Feedback", 0.25, Percent, Scale(0.95),      field s.feedback;
    3: "Cross",    0.0,  Percent, Unit,             field s.cross;
    4: mix(0.5);
    5: output;
]);

effect_params!(STEREO_DETUNE_PARAMS, K::StereoDetune(d) => [
    0: "Detune", 0.35, Percent, Unit,              field d.ratio;
    1: "Spread", 0.5,  Percent, Unit,              field d.spread;
    2: "Split",  0.35, Hz,      Log(80.0, 4000.0), field d.split_hz;
    3: "Mix",    0.5,  Percent, Unit,              field d.mix;
]);

effect_params!(REVERB_DELIGHT_PARAMS, K::ReverbDelight(r) => [
    0: "Reverb", 0.4, Percent, Unit,
        get r.verb_volume,
        set |v| {
            r.verb_volume = v;
            r.verb_on = v > 0.001;
            r.verb_volume
        };
    1: "Bass",      0.5,  Db, Lin(-15.0, 15.0), field r.bass_db;
    2: "Treble",    0.5,  Db, Lin(-15.0, 15.0), field r.treble_db;
    3: "Trem Rate", 0.45, Hz, Log(0.2, 20.0),   rate r.trem_rate;
    4: "Trem Depth", 0.0, Percent, Unit,
        get r.trem_depth,
        set |v| {
            r.trem_depth = v;
            r.trem_on = v > 0.001;
            r.trem_depth
        };
    5: "Volume", 0.7, Percent, Unit, field r.volume;
]);

effect_params!(MULTIBAND_COMP_PARAMS, K::MultibandComp(m) => [
    0: "Low Xover",  0.4,  Hz,      Log(40.0, 1000.0),    field m.low_hz;
    1: "High Xover", 0.45, Hz,      Log(1000.0, 16_000.0), field m.high_hz;
    2: "Low Thr",    0.67, Db,      Lin(-60.0, 0.0),      field m.bands[0].threshold_db;
    3: "Mid Thr",    0.67, Db,      Lin(-60.0, 0.0),      field m.bands[1].threshold_db;
    4: "High Thr",   0.67, Db,      Lin(-60.0, 0.0),      field m.bands[2].threshold_db;
    5: "Low Gain",   0.5,  Db,      Lin(-18.0, 18.0),     field m.bands[0].gain_db;
    6: "Mid Gain",   0.5,  Db,      Lin(-18.0, 18.0),     field m.bands[1].gain_db;
    7: "High Gain",  0.5,  Db,      Lin(-18.0, 18.0),     field m.bands[2].gain_db;
    8: "Mix",        1.0,  Percent, Unit,                 field m.mix;
    9: "Output",     0.67, Db,      Lin(-24.0, 12.0),     field m.output_db;
    10: "Up Thr",    0.33, Db,      Lin(-60.0, 0.0),
        get m.bands[1].upward_threshold_db,
        set |v| {
            for b in &mut m.bands {
                b.upward_threshold_db = v;
            }
            v
        };
    11: "Up Ratio",  0.0,  Ratio,   Lin(1.0, 12.0),
        get m.bands[1].upward_ratio,
        set |v| {
            for b in &mut m.bands {
                b.upward_ratio = v;
            }
            v
        };
    12: "Up Max",    0.5,  Db,      Lin(0.0, 36.0),
        get m.bands[1].upward_max_gain_db,
        set |v| {
            for b in &mut m.bands {
                b.upward_max_gain_db = v;
            }
            v
        };
]);

effect_params!(SURROUND_PANNER_PARAMS, K::SurroundPanner(p) => [
    0: "Pan X",   0.5,  Pan,     Lin(-1.0, 1.0),                                  field p.offset_x;
    1: "Depth Y", 0.5,  Plain,   Lin(-1.0, 1.0),                                  field p.offset_y;
    2: "Size",    0.5,  Percent, Unit,                                            field p.size;
    3: "Diverge", 0.5,  Percent, Unit,                                            field p.divergence;
    4: "Gain",    0.67, Db,      GainDb { lo: -24.0, hi: 12.0, return_db: false }, field p.gain;
]);

effect_params!(BEAT_MASHER_PARAMS, K::BeatMasher(b) => [
    0: "Length", 0.25, Plain,   Lin(0.125, 4.0), field b.length_beats;
    1: "Rotate", 0.0,  Percent, Unit,            field b.rotate;
    2: "Gate",   1.0,  Percent, Unit,            field b.gate;
    3: "Mix",    1.0,  Percent, Unit,            field b.mix;
]);

effect_params!(BEAT_SLICER_PARAMS, K::BeatSlicer(b) => [
    0: "Buzz", 0.0, Percent, Unit, field b.buzz;
    1: "Style", 0.0, Plain, Lin(0.0, 7.0),
        get f32::from(b.style),
        set |v| {
            b.style = v.round() as u8;
            f32::from(b.style)
        };
    2: "Mix", 1.0, Percent, Unit, field b.mix;
]);

effect_params!(REVERSE_GRAIN_PARAMS, K::ReverseGrain(r) => [
    0: "Speed", 0.2, Plain, Lin(0.25, 4.0), field r.speed;
    1: "Grain", 0.5, Ms,    Log(5.0, 500.0), field r.grain_ms;
    2: "Pitch", 0.5, Semitones, Lin(-24.0, 24.0),
        get r.pitch_ratio.max(0.25).log2() * 12.0,
        set |semi| {
            r.pitch_ratio = 2.0f32.powf(semi / 12.0);
            semi
        };
    3: "Mix", 1.0, Percent, Unit, field r.mix;
]);

effect_params!(TRANSPOSE_STRETCH_PARAMS, K::TransposeStretch(t) => [
    0: "Pitch",   0.5,  Semitones, Lin(-24.0, 24.0), field t.semitones;
    1: "Stretch", 0.5,  Percent,   Unit,             field t.amount;
    2: "Grain",   0.45, Ms,        Log(5.0, 500.0),  field t.grain_ms;
    3: "Mix",     1.0,  Percent,   Unit,             field t.mix;
]);

effect_params!(SPECTRAL_MORPH_PARAMS, K::SpectralMorph(s) => [
    0: "Morph",  0.5, Percent, Unit, field s.morph;
    1: "Amount", 0.5, Percent, Unit, field s.amount;
    2: output;
]);

effect_params!(CASCADE_PARAMS, K::Cascade(c) => [
    0: "Freq", 0.6, Hz, Log(20.0, 20_000.0),                             field c.hz;
    1: "Gain", 0.5, Db, GainDb { lo: -24.0, hi: 24.0, return_db: false }, field c.gain;
    2: mix(1.0);
    3: output;
]);

effect_params!(CLOCKED_PARAMS, K::Clocked(c) => [
    0: "Cutoff",    0.7, Percent, Unit, field c.cutoff;
    1: "Resonance", 0.2, Percent, Unit, field c.resonance;
    2: mix(1.0);
    3: output;
]);

effect_params!(INVERT_PARAMS, K::Invert { phase, swap } => [
    0: "Phase", 1.0, Percent, Unit,
        get if *phase { 1.0 } else { 0.0 },
        set |v| {
            *phase = v >= 0.5;
            if *phase { 1.0 } else { 0.0 }
        };
    1: "Swap LR", 0.0, Percent, Unit,
        get if *swap { 1.0 } else { 0.0 },
        set |v| {
            *swap = v >= 0.5;
            if *swap { 1.0 } else { 0.0 }
        };
    2: output;
]);

effect_params!(MATRIX_PARAMS, K::Matrix(m) => [
    0: "L -> L", 1.0, Plain, Lin(-1.0, 1.0), field m[0][0];
    1: "R -> L", 0.5, Plain, Lin(-1.0, 1.0), field m[0][1];
    2: "L -> R", 0.5, Plain, Lin(-1.0, 1.0), field m[1][0];
    3: "R -> R", 1.0, Plain, Lin(-1.0, 1.0), field m[1][1];
    4: output;
]);

effect_params!(DEFAULT_PARAMS, _ => [
    0: mix(1.0);
    1: output;
]);

fn effect_param_table(kind: &ir::EffectKind) -> EffectParamTable {
    use ir::EffectKind as K;
    let params = match kind {
        K::Filter(_) => FILTER_PARAMS,
        K::Eq(_) => EQ_PARAMS,
        K::EqPass { .. } => EQ_PASS_PARAMS,
        K::Compressor(_) => {
            return EffectParamTable {
                params: COMPRESSOR_PARAMS,
                apply_returns_norm: true,
            };
        }
        K::Strip(_) => {
            return EffectParamTable {
                params: STRIP_PARAMS,
                apply_returns_norm: true,
            };
        }
        K::Limiter(_) => LIMITER_PARAMS,
        K::Transient(_) => TRANSIENT_PARAMS,
        K::Reverb(_) => REVERB_PARAMS,
        K::Delay(_) => DELAY_PARAMS,
        K::DualDelay(_) => DUAL_DELAY_PARAMS,
        K::Phaser(_) => PHASER_PARAMS,
        K::Notches(_) => NOTCHES_PARAMS,
        K::Ensemble(_) => ENSEMBLE_PARAMS,
        K::Overdrive(_) => OVERDRIVE_PARAMS,
        K::Clipper(_) => CLIPPER_PARAMS,
        K::Crush(_) => CRUSH_PARAMS,
        K::RingMod(_) => RING_MOD_PARAMS,
        K::Stereo { .. } => STEREO_PARAMS,
        K::Gain(_) => GAIN_PARAMS,
        K::Formant(_) => FORMANT_PARAMS,
        K::Rotary(_) => ROTARY_PARAMS,
        K::Sends(_) => SENDS_PARAMS,
        K::Shaper(_) => SHAPER_PARAMS,
        K::ColorSat(_) => COLOR_SAT_PARAMS,
        K::Cabinet(_) => CABINET_PARAMS,
        K::AmpStack(_) => AMP_STACK_PARAMS,
        K::Superfast100(_) => SUPERFAST100_PARAMS,
        K::EpPreamps(_) => EP_PREAMPS_PARAMS,
        K::Fuzz(_) => FUZZ_PARAMS,
        K::BigFuzz(_) => BIG_FUZZ_PARAMS,
        K::Chainsaw(_) => CHAINSAW_PARAMS,
        K::CombBank(_) => COMB_BANK_PARAMS,
        K::Wah(_) => WAH_PARAMS,
        K::AutoWah(_) => AUTO_WAH_PARAMS,
        K::Gate(_) => GATE_PARAMS,
        K::Gater(_) => GATER_PARAMS,
        K::Tremolo(_) => TREMOLO_PARAMS,
        K::Scanner(_) => SCANNER_PARAMS,
        K::Shifter(_) => SHIFTER_PARAMS,
        K::StereoDetune(_) => STEREO_DETUNE_PARAMS,
        K::ReverbDelight(_) => REVERB_DELIGHT_PARAMS,
        K::MultibandComp(_) => MULTIBAND_COMP_PARAMS,
        K::SurroundPanner(_) => SURROUND_PANNER_PARAMS,
        K::BeatMasher(_) => BEAT_MASHER_PARAMS,
        K::BeatSlicer(_) => BEAT_SLICER_PARAMS,
        K::ReverseGrain(_) => REVERSE_GRAIN_PARAMS,
        K::TransposeStretch(_) => TRANSPOSE_STRETCH_PARAMS,
        K::SpectralMorph(_) => SPECTRAL_MORPH_PARAMS,
        K::Cascade(_) => CASCADE_PARAMS,
        K::Clocked(_) => CLOCKED_PARAMS,
        K::Invert { .. } => INVERT_PARAMS,
        K::Matrix(_) => MATRIX_PARAMS,
        _ => DEFAULT_PARAMS,
    };
    EffectParamTable {
        params,
        apply_returns_norm: false,
    }
}

/// Reflects all live editable parameters of `effect` into fixed stack storage.
pub fn reflect_effect_params(
    effect: &ir::Effect,
    out: &mut [EditParamLive; MAX_EFFECT_PARAMS],
) -> u8 {
    let table = effect_param_table(&effect.kind);
    let mut n = 0usize;
    for spec in table.params {
        let (norm, phys) = spec.reflect(effect);
        if let Some(slot) = out.get_mut(n) {
            *slot = EditParamLive {
                id: spec.id,
                name: spec.name,
                norm: norm.clamp(0.0, 1.0),
                default_norm: spec.default_norm.clamp(0.0, 1.0),
                phys,
                unit: spec.unit,
                taper: spec.taper(effect),
            };
            n += 1;
        }
    }
    n as u8
}

/// Applies normalized `norm` (`0..=1`) to parameter `param` of `effect` in-place.
pub fn apply_effect_param_norm(effect: &mut ir::Effect, param: u16, norm: f32) -> Option<f32> {
    let norm = if norm.is_finite() {
        norm.clamp(0.0, 1.0)
    } else {
        0.0
    };
    let table = effect_param_table(&effect.kind);
    let spec = table.params.get(usize::from(param))?;
    let val = spec.apply(effect, norm);
    Some(if table.apply_returns_norm { norm } else { val })
}

/// Wire/UI wave code identifying [`ir::Wave::Multi`].
pub const WAVE_CODE_MULTI: u8 = 6;

/// Wire/UI wave code identifying [`ir::Wave::Chaos`].
pub const WAVE_CODE_CHAOS: u8 = 7;

/// Wire/UI wave code identifying [`ir::Wave::Curve`].
pub const WAVE_CODE_CURVE: u8 = 8;

/// Wire/UI wave code identifying [`ir::Wave::SmoothRandom`].
pub const WAVE_CODE_SMOOTH_RANDOM: u8 = 9;

#[must_use]
pub fn wave_to_code(w: &ir::Wave) -> u8 {
    match w {
        ir::Wave::Sine => 0,
        ir::Wave::Triangle => 1,
        ir::Wave::Saw => 2,
        ir::Wave::Ramp => 3,
        ir::Wave::Square { .. } => 4,
        ir::Wave::Random => 5,
        ir::Wave::Multi { .. } => WAVE_CODE_MULTI,
        ir::Wave::Chaos { .. } => WAVE_CODE_CHAOS,
        ir::Wave::Curve(_) => WAVE_CODE_CURVE,
        ir::Wave::SmoothRandom => WAVE_CODE_SMOOTH_RANDOM,
    }
}

#[must_use]
pub fn code_to_wave(code: u8) -> ir::Wave {
    match code {
        1 => ir::Wave::Triangle,
        2 => ir::Wave::Saw,
        3 => ir::Wave::Ramp,
        4 => ir::Wave::Square { width: 0.5 },
        5 => ir::Wave::Random,
        WAVE_CODE_MULTI => ir::Wave::Multi {
            weights: [1.0, 0.0, 0.0, 0.0, 0.0, 0.0],
            width: 0.5,
            normalize: false,
        },
        WAVE_CODE_CHAOS => ir::Wave::Chaos {
            attractor: ir::Attractor::Lorenz {
                sigma: 10.0,
                rho: 28.0,
                beta: 8.0 / 3.0,
            },
            step: 1.0,
            scale: 0.05,
        },
        WAVE_CODE_CURVE => ir::Wave::Curve(ir::MsegCurve::sine()),
        WAVE_CODE_SMOOTH_RANDOM => ir::Wave::SmoothRandom,
        _ => ir::Wave::Sine,
    }
}

#[must_use]
pub fn rate_to_hz(rate: ir::Rate, tempo: f32) -> f32 {
    match rate {
        ir::Rate::Hz(h) => h,
        ir::Rate::Beats(b) => (tempo / 60.0) / b.max(0.01),
        ir::Rate::Steps { beats, count } => (tempo / 60.0) / (beats * count).max(0.01),
    }
}

#[must_use]
pub fn rack_at_code(at: ir::RackAt) -> (u8, usize) {
    match at {
        ir::RackAt::Group(g) => (0, g as usize),
        ir::RackAt::MainBus => (1, 0),
        ir::RackAt::Bus(b) => (1, usize::from(b) + 1),
        ir::RackAt::Inserts => (2, 0),
        ir::RackAt::Sends => (3, 0),
        ir::RackAt::Main => (4, 0),
    }
}

/// Pushes one reflected slot into `frame.effects` without allocating.
pub fn push_effect_slot(
    frame: &mut EditFrame,
    rack: ir::RackAt,
    slot: u8,
    eff: Option<&ir::Effect>,
) {
    push_effect_slot_metered(frame, rack, slot, eff, 0.0, [0.0; 3], false);
}

/// Pushes one reflected slot with live RT gain-reduction telemetry into
/// `frame.effects` without allocating.
pub fn push_effect_slot_metered(
    frame: &mut EditFrame,
    rack: ir::RackAt,
    slot: u8,
    eff: Option<&ir::Effect>,
    gain_reduction_db: f32,
    band_gr_db: [f32; 3],
    has_band_gr: bool,
) {
    if frame.effects.len() == frame.effects.capacity() {
        return;
    }
    let mut entry = EditEffectLive {
        rack,
        slot,
        present: eff.is_some(),
        gain_reduction_db,
        band_gr_db,
        has_band_gr,
        ..EditEffectLive::default()
    };
    if let Some(e) = eff {
        entry.bypass = e.bypass;
        entry.kind_name = effect_kind_name(&e.kind);
        entry.param_count = reflect_effect_params(e, &mut entry.params);
    }
    frame.effects.push(entry);
}

/// Builds an [`EditGroupLive`] entry from `g` without allocating.
#[must_use]
pub fn snapshot_group_live(g: &Group, active_voices: u16, tempo: f32) -> EditGroupLive {
    let mut lfos = [EditLfoLive::default(); MAX_GROUP_LFOS];
    let lfo_count = g.lfos.len().min(MAX_GROUP_LFOS);
    for (dst, l) in lfos.iter_mut().zip(g.lfos.iter().take(lfo_count)) {
        *dst = EditLfoLive {
            wave: wave_to_code(&l.wave),
            rate_hz: rate_to_hz(l.rate, tempo),
            fade_ms: l.fade_ms,
            phase: l.phase,
            free_clock: matches!(l.clock, ir::Clock::Free),
            synced: !matches!(l.rate, ir::Rate::Hz(_)),
        };
    }
    EditGroupLive {
        voice_inserts: 0,
        sum_inserts: 0,
        gain: g.level.gain,
        pan: g.level.pan,
        tune: g.level.tune as f32,
        muted: g.muted,
        purged: g.purged,
        bus: g.bus as u16,
        keytrack: g.keytrack as f32,
        speed: g.speed.unwrap_or(1.0),
        active_voices,
        env_frames: [
            g.envelope.attack,
            g.envelope.hold,
            g.envelope.decay,
            g.envelope.release,
        ],
        env_sustain: g.envelope.sustain,
        lfo_count: lfo_count as u8,
        lfos,
    }
}

/// Applies group-scoped [`LiveEdit`] variants to `groups` and returns
/// `(changed, touched_group, sync_events, sync_count)` with zero allocations.
pub fn apply_group_live_edit(
    groups: &mut [Group],
    bus_count: usize,
    rate: u32,
    edit: LiveEdit,
) -> (bool, Option<usize>, [Option<ExternalSync>; 5], usize) {
    let mut syncs = [None; 5];
    let mut n = 0usize;
    let mut push = |s: ExternalSync| {
        if let Some(cell) = syncs.get_mut(n) {
            *cell = Some(s);
            n += 1;
        }
    };
    match edit {
        LiveEdit::GroupMute { group, muted } => {
            let Some(g) = groups.get_mut(group) else {
                return (false, None, syncs, 0);
            };
            g.muted = muted;
            push(ExternalSync::Group {
                group,
                kind: 3,
                value: if muted { 1.0 } else { 0.0 },
            });
            (true, None, syncs, n)
        }
        LiveEdit::GroupPurged { group, purged } => {
            let Some(g) = groups.get_mut(group) else {
                return (false, None, syncs, 0);
            };
            g.purged = purged;
            (true, None, syncs, n)
        }
        LiveEdit::GroupMix {
            group,
            gain,
            pan,
            tune,
        } => {
            let Some(g) = groups.get_mut(group) else {
                return (false, None, syncs, 0);
            };
            g.level.gain = gain.max(0.0);
            g.level.pan = pan.clamp(-1.0, 1.0);
            g.level.tune = tune.clamp(-36.0, 36.0);
            push(ExternalSync::Group {
                group,
                kind: 0,
                value: f64::from(g.level.gain),
            });
            push(ExternalSync::Group {
                group,
                kind: 1,
                value: f64::from(g.level.pan),
            });
            push(ExternalSync::Group {
                group,
                kind: 2,
                value: g.level.tune,
            });
            (true, Some(group), syncs, n)
        }
        LiveEdit::GroupSource {
            group,
            keytrack,
            speed,
            bus,
        } => {
            let Some(g) = groups.get_mut(group) else {
                return (false, None, syncs, 0);
            };
            g.keytrack = keytrack.clamp(0.0, 2.0);
            if g.speed.is_some() || (speed - 1.0).abs() > 1e-4 {
                g.speed = Some(speed.clamp(0.1, 4.0));
            }
            g.bus = bus.min(bus_count.saturating_sub(1));
            (true, Some(group), syncs, n)
        }
        LiveEdit::GroupEnvelope { group, envelope } => {
            let Some(g) = groups.get_mut(group) else {
                return (false, None, syncs, 0);
            };
            g.envelope = envelope;
            let r = f64::from(rate.max(1));
            push(ExternalSync::AmpEnv {
                group,
                stage: 0,
                value: f64::from(envelope.attack) / r,
            });
            push(ExternalSync::AmpEnv {
                group,
                stage: 1,
                value: f64::from(envelope.hold) / r,
            });
            push(ExternalSync::AmpEnv {
                group,
                stage: 2,
                value: f64::from(envelope.decay) / r,
            });
            push(ExternalSync::AmpEnv {
                group,
                stage: 3,
                value: f64::from(envelope.sustain),
            });
            push(ExternalSync::AmpEnv {
                group,
                stage: 4,
                value: f64::from(envelope.release) / r,
            });
            (true, Some(group), syncs, n)
        }
        LiveEdit::GroupLfo {
            group,
            lfo,
            wave,
            rate_hz,
            fade_ms,
            phase,
            free_clock,
        } => {
            let Some(l) = groups.get_mut(group).and_then(|g| g.lfos.get_mut(lfo)) else {
                return (false, None, syncs, 0);
            };
            if wave_to_code(&l.wave) != wave {
                l.wave = code_to_wave(wave);
            }
            l.rate = ir::Rate::Hz(rate_hz.clamp(0.01, 50.0));
            l.fade_ms = fade_ms.clamp(0.0, 5000.0);
            l.phase = phase.clamp(0.0, 1.0);
            l.clock = if free_clock {
                ir::Clock::Free
            } else {
                ir::Clock::Voice
            };
            push(ExternalSync::Lfo {
                group,
                lfo,
                kind: 0,
                value: f64::from(wave),
            });
            push(ExternalSync::Lfo {
                group,
                lfo,
                kind: 1,
                value: f64::from(rate_hz),
            });
            push(ExternalSync::Lfo {
                group,
                lfo,
                kind: 2,
                value: f64::from(fade_ms) * 0.001,
            });
            push(ExternalSync::Lfo {
                group,
                lfo,
                kind: 3,
                value: f64::from(phase),
            });
            (true, Some(group), syncs, n)
        }
        LiveEdit::ModRouteDepth {
            group,
            route,
            depth,
        } => {
            let Some(m) = groups.get_mut(group).and_then(|g| g.mods.get_mut(route)) else {
                return (false, None, syncs, 0);
            };
            m.route.depth = depth.clamp(-1.0, 1.0);
            push(ExternalSync::ModRoute {
                group,
                route,
                is_bypass: false,
                value: f64::from(m.route.depth),
            });
            (true, Some(group), syncs, n)
        }
        LiveEdit::ModRouteBypass {
            group,
            route,
            bypassed,
        } => {
            let Some(m) = groups.get_mut(group).and_then(|g| g.mods.get_mut(route)) else {
                return (false, None, syncs, 0);
            };
            m.bypass = bypassed;
            push(ExternalSync::ModRoute {
                group,
                route,
                is_bypass: true,
                value: if bypassed { 1.0 } else { 0.0 },
            });
            (true, Some(group), syncs, n)
        }
        _ => (false, None, syncs, 0),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::modulation::{Age, CHAOS_START, chaos_step, lfo as eval_lfo};

    #[test]
    fn code_to_wave_roundtrips_all_wave_codes() {
        for code in 0..=WAVE_CODE_SMOOTH_RANDOM {
            let wave = code_to_wave(code);
            assert_eq!(
                wave_to_code(&wave),
                code,
                "code_to_wave({code}) produced {wave:?} which maps back to code {}",
                wave_to_code(&wave)
            );
        }

        let multi = code_to_wave(6);
        assert!(
            matches!(multi, ir::Wave::Multi { .. }),
            "code 6 must construct Wave::Multi, got {multi:?}"
        );
        let multi_lfo = ir::Lfo {
            wave: multi,
            rate: ir::Rate::Hz(1.0),
            phase: 0.0,
            fade_ms: 0.0,
            clock: ir::Clock::Voice,
        };
        let multi_sample = eval_lfo(
            &multi_lfo,
            Age {
                held: 0.25,
                now: 0.25,
                ..Age::START
            },
            0,
            120.0,
        );
        assert!(
            multi_sample.is_finite() && multi_sample.abs() > 0.5 && multi_sample.abs() <= 1.01,
            "default Wave::Multi must produce finite bounded signal at quarter cycle, got {multi_sample}"
        );

        let chaos = code_to_wave(7);
        assert!(
            matches!(chaos, ir::Wave::Chaos { .. }),
            "code 7 must construct Wave::Chaos, got {chaos:?}"
        );
        let chaos_lfo = ir::Lfo {
            wave: chaos,
            rate: ir::Rate::Hz(4.5),
            phase: 0.0,
            fade_ms: 0.0,
            clock: ir::Clock::Voice,
        };
        let mut state = CHAOS_START;
        let (mut lo, mut hi) = (0.0_f32, 0.0_f32);
        for _ in 0..3000 {
            state = chaos_step(&chaos_lfo, state, 64.0 / 48_000.0, 120.0);
            assert!(
                state.iter().all(|v| v.is_finite()),
                "default Wave::Chaos must remain finite: {state:?}"
            );
            lo = lo.min(state[3]);
            hi = hi.max(state[3]);
        }
        assert!(
            lo < -0.5 && hi > 0.5 && lo > -1.5 && hi < 1.5,
            "default Wave::Chaos must wander both lobes cleanly within bounded range: lo={lo}, hi={hi}"
        );
    }

    #[test]
    fn apply_group_live_edit_preserves_parameterized_waves_when_code_matches() {
        let custom_multi = ir::Wave::Multi {
            weights: [0.6, -0.4, 0.25, 0.15, 0.05, -0.1],
            width: 0.3,
            normalize: true,
        };
        let custom_chaos = ir::Wave::Chaos {
            attractor: ir::Attractor::Rossler {
                a: 0.15,
                b: 0.2,
                c: 10.0,
            },
            step: 2.91,
            scale: 0.057,
        };
        let custom_square = ir::Wave::Square { width: 0.2 };
        let custom_curve = ir::Wave::Curve(ir::MsegCurve::trance_gate_8());

        let make_lfo = |wave| ir::Lfo {
            wave,
            rate: ir::Rate::Hz(1.0),
            phase: 0.0,
            fade_ms: 0.0,
            clock: ir::Clock::Voice,
        };

        let mut group = Group::standard();
        group.lfos = vec![
            make_lfo(custom_multi),
            make_lfo(custom_chaos),
            make_lfo(custom_square),
            make_lfo(custom_curve),
        ];
        let mut groups = vec![group];

        let expected = [
            (
                0usize,
                6u8,
                custom_multi,
                3.25_f32,
                120.0_f32,
                0.25_f32,
                true,
            ),
            (1, 7, custom_chaos, 4.5, 250.0, 0.5, true),
            (2, 4, custom_square, 2.0, 50.0, 0.75, false),
            (3, WAVE_CODE_CURVE, custom_curve, 1.75, 10.0, 0.1, true),
        ];

        for &(lfo, wave, orig_wave, rate_hz, fade_ms, phase, free_clock) in &expected {
            let (changed, touched, _, _) = apply_group_live_edit(
                &mut groups,
                1,
                48_000,
                LiveEdit::GroupLfo {
                    group: 0,
                    lfo,
                    wave,
                    rate_hz,
                    fade_ms,
                    phase,
                    free_clock,
                },
            );
            assert!(changed);
            assert_eq!(touched, Some(0));
            let after = groups[0].lfos[lfo];
            assert_eq!(
                after.wave, orig_wave,
                "LFO {lfo} with matching wave code {wave} must preserve its exact wave parameters"
            );
            assert_eq!(after.rate, ir::Rate::Hz(rate_hz));
            assert_eq!(after.fade_ms, fade_ms);
            assert_eq!(after.phase, phase);
            assert_eq!(
                after.clock,
                if free_clock {
                    ir::Clock::Free
                } else {
                    ir::Clock::Voice
                }
            );
        }

        // Explicitly switching wave codes replaces the wave with the target code's wave.
        for &(lfo, target_code) in &[(0usize, 2u8), (1, 1), (2, WAVE_CODE_SMOOTH_RANDOM), (3, 0)] {
            let (changed, _, _, _) = apply_group_live_edit(
                &mut groups,
                1,
                48_000,
                LiveEdit::GroupLfo {
                    group: 0,
                    lfo,
                    wave: target_code,
                    rate_hz: 2.0,
                    fade_ms: 0.0,
                    phase: 0.0,
                    free_clock: false,
                },
            );
            assert!(changed);
            assert_eq!(groups[0].lfos[lfo].wave, code_to_wave(target_code));
        }

        // Switching back to Multi (6) and Chaos (7) constructs default Multi/Chaos waves.
        for &(lfo, target_code) in &[(0usize, 6u8), (1, 7)] {
            let (changed, _, _, _) = apply_group_live_edit(
                &mut groups,
                1,
                48_000,
                LiveEdit::GroupLfo {
                    group: 0,
                    lfo,
                    wave: target_code,
                    rate_hz: 2.0,
                    fade_ms: 0.0,
                    phase: 0.0,
                    free_clock: false,
                },
            );
            assert!(changed);
            assert_eq!(wave_to_code(&groups[0].lfos[lfo].wave), target_code);
            assert_eq!(groups[0].lfos[lfo].wave, code_to_wave(target_code));
        }
    }

    #[test]
    fn snapshot_group_live_captures_all_sixteen_lfos_and_stays_compact() {
        assert_eq!(MAX_GROUP_LFOS, 16);
        assert!(
            std::mem::size_of::<EditGroupLive>() <= 512,
            "EditGroupLive grew to {} bytes",
            std::mem::size_of::<EditGroupLive>()
        );
        let mut g = Group::standard();
        g.lfos = (0..20)
            .map(|i| ir::Lfo {
                wave: code_to_wave((i % 5) as u8),
                rate: ir::Rate::Hz(0.5 + i as f32 * 0.25),
                phase: (i as f32) * 0.05,
                fade_ms: (i as f32) * 10.0,
                clock: if i % 2 == 0 {
                    ir::Clock::Free
                } else {
                    ir::Clock::Voice
                },
            })
            .collect();
        let live = snapshot_group_live(&g, 3, 120.0);
        assert_eq!(usize::from(live.lfo_count), MAX_GROUP_LFOS);
        for (i, lfo) in live.lfos.iter().enumerate().take(MAX_GROUP_LFOS) {
            assert_eq!(lfo.wave, (i % 5) as u8);
            assert!((lfo.rate_hz - (0.5 + i as f32 * 0.25)).abs() < 1e-4);
            assert_eq!(lfo.free_clock, i % 2 == 0);
        }
    }
}
