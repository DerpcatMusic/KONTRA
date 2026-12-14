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
pub const MAX_GROUP_LFOS: usize = 4;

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
                if phys <= -59.9 {
                    "-inf dB".to_owned()
                } else if phys > 0.05 {
                    format!("+{phys:.1} dB")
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

/// One reflected effect parameter snapshot (100% `Copy`, zero RT allocs).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct EditParamLive {
    pub id: u16,
    pub name: &'static str,
    pub norm: f32,
    pub default_norm: f32,
    pub phys: f32,
    pub unit: ParamUnit,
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
        K::Shaper(_) => "Saturator",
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
        K::Scanner(_) => "Scanner",
        K::Shifter(_) => "Pitch Delay",
        K::Phaser(_) => "Phaser",
        K::Notches(_) => "Notch Phaser",
        K::Ensemble(_) => "Chorus",
        K::CombBank(_) => "Comb Bank",
        K::Comb(_) => "Comb Filter",
        K::Transient(_) => "Transient",
        K::Rotary(_) => "Rotary",
        K::Gater(_) => "Gater",
        K::BeatMasher(_) => "Beat Masher",
        K::BeatSlicer(_) => "Beat Slicer",
        K::ReverseGrain(_) => "Grain Delay",
        K::TransposeStretch(_) => "Pitch Shift",
        K::DualDelay(_) => "Dual Delay",
        K::StereoDetune(_) => "Detune",
        K::Wah(_) => "Wah",
        K::AmpStack(_) => "Amp",
        K::Cabinet(_) => "Cabinet",
        K::ColorSat(_) => "Color Sat",
        K::SpectralMorph(_) => "Spectral Morph",
        K::Gate(_) => "Noise Gate",
        K::AutoWah(_) => "Auto Wah",
        K::Tremolo(_) => "Tremolo",
        K::MultibandComp(_) => "Multiband Comp",
        K::ReverbDelight(_) => "Spring Reverb",
        K::SurroundPanner(_) => "Surround Pan",
        _ => "Effect",
    }
}

fn push_param(
    out: &mut [EditParamLive; MAX_EFFECT_PARAMS],
    count: &mut usize,
    name: &'static str,
    norm: f32,
    default_norm: f32,
    phys: f32,
    unit: ParamUnit,
) {
    if let Some(slot) = out.get_mut(*count) {
        *slot = EditParamLive {
            id: *count as u16,
            name,
            norm: norm.clamp(0.0, 1.0),
            default_norm: default_norm.clamp(0.0, 1.0),
            phys,
            unit,
        };
        *count += 1;
    }
}

/// Reflects all live editable parameters of `effect` into fixed stack storage.
pub fn reflect_effect_params(
    effect: &ir::Effect,
    out: &mut [EditParamLive; MAX_EFFECT_PARAMS],
) -> u8 {
    use ir::EffectKind as K;
    let mut n = 0usize;
    let out_db = gain_to_db(effect.output);
    let mix = (1.0 - effect.dry).clamp(0.0, 1.0);
    let out_n = lin_to_norm(out_db, -36.0, 12.0);
    match &effect.kind {
        K::Filter(f) => {
            let last = usize::from(f.stages.max(1)).saturating_sub(1).min(2);
            let damp = f.damping.get(last).copied().unwrap_or(1.0);
            let q = 1.0 / damp.max(0.02);
            let gdb = gain_to_db(f.gain);
            push_param(
                out,
                &mut n,
                "Cutoff",
                log_to_norm(f.hz, 20.0, 20_000.0),
                0.67,
                f.hz,
                ParamUnit::Hz,
            );
            push_param(
                out,
                &mut n,
                "Resonance",
                log_to_norm(q, 0.5, 24.0),
                0.1,
                q,
                ParamUnit::Plain,
            );
            push_param(
                out,
                &mut n,
                "Gain",
                lin_to_norm(gdb, -24.0, 24.0),
                0.5,
                gdb,
                ParamUnit::Db,
            );
            push_param(out, &mut n, "Mix", mix, 1.0, mix, ParamUnit::Percent);
            push_param(out, &mut n, "Output", out_n, 0.75, out_db, ParamUnit::Db);
        }
        K::Eq(bands) => {
            let labels = [
                ("Low Freq", "Low Gain", "Low Q"),
                ("LoMid Freq", "LoMid Gain", "LoMid Q"),
                ("HiMid Freq", "HiMid Gain", "HiMid Q"),
                ("High Freq", "High Gain", "High Q"),
            ];
            for (b, (lf, lg, lq)) in bands.iter().zip(labels) {
                push_param(
                    out,
                    &mut n,
                    lf,
                    log_to_norm(b.hz, 20.0, 20_000.0),
                    0.5,
                    b.hz,
                    ParamUnit::Hz,
                );
                push_param(
                    out,
                    &mut n,
                    lg,
                    lin_to_norm(b.gain_db, -24.0, 24.0),
                    0.5,
                    b.gain_db,
                    ParamUnit::Db,
                );
                push_param(
                    out,
                    &mut n,
                    lq,
                    log_to_norm(b.q, 0.3, 12.0),
                    0.33,
                    b.q,
                    ParamUnit::Plain,
                );
            }
            push_param(out, &mut n, "Output", out_n, 0.75, out_db, ParamUnit::Db);
        }
        K::EqPass {
            bands,
            hp_hz,
            lp_hz,
        } => {
            let labels = [
                ("B1 Freq", "B1 Gain"),
                ("B2 Freq", "B2 Gain"),
                ("B3 Freq", "B3 Gain"),
                ("B4 Freq", "B4 Gain"),
            ];
            for (b, (lf, lg)) in bands.iter().zip(labels) {
                push_param(
                    out,
                    &mut n,
                    lf,
                    log_to_norm(b.hz, 20.0, 20_000.0),
                    0.5,
                    b.hz,
                    ParamUnit::Hz,
                );
                push_param(
                    out,
                    &mut n,
                    lg,
                    lin_to_norm(b.gain_db, -24.0, 24.0),
                    0.5,
                    b.gain_db,
                    ParamUnit::Db,
                );
            }
            let hp = hp_hz.unwrap_or(20.0);
            let lp = lp_hz.unwrap_or(20_000.0);
            push_param(
                out,
                &mut n,
                "HP Freq",
                log_to_norm(hp, 20.0, 2_000.0),
                0.0,
                hp,
                ParamUnit::Hz,
            );
            push_param(
                out,
                &mut n,
                "LP Freq",
                log_to_norm(lp, 1_000.0, 20_000.0),
                1.0,
                lp,
                ParamUnit::Hz,
            );
            push_param(out, &mut n, "Output", out_n, 0.75, out_db, ParamUnit::Db);
        }
        K::Compressor(c) => reflect_compressor(c, out_db, out, &mut n),
        K::Strip(s) => reflect_compressor(&s.compressor, out_db, out, &mut n),
        K::Limiter(l) => {
            push_param(
                out,
                &mut n,
                "Input",
                lin_to_norm(l.input_db, 0.0, 24.0),
                0.0,
                l.input_db,
                ParamUnit::Db,
            );
            push_param(
                out,
                &mut n,
                "Ceiling",
                lin_to_norm(l.ceiling_db, -24.0, 0.0),
                1.0,
                l.ceiling_db,
                ParamUnit::Db,
            );
            push_param(
                out,
                &mut n,
                "Attack",
                log_to_norm(l.attack_ms.max(0.1), 0.1, 50.0),
                0.2,
                l.attack_ms,
                ParamUnit::Ms,
            );
            push_param(
                out,
                &mut n,
                "Release",
                log_to_norm(l.release_ms.max(1.0), 1.0, 1000.0),
                0.4,
                l.release_ms,
                ParamUnit::Ms,
            );
            push_param(out, &mut n, "Output", out_n, 0.75, out_db, ParamUnit::Db);
        }
        K::Transient(t) => {
            push_param(
                out,
                &mut n,
                "Attack",
                lin_to_norm(t.attack, -1.0, 1.0),
                0.5,
                t.attack,
                ParamUnit::Percent,
            );
            push_param(
                out,
                &mut n,
                "Sustain",
                lin_to_norm(t.sustain, -1.0, 1.0),
                0.5,
                t.sustain,
                ParamUnit::Percent,
            );
            push_param(
                out,
                &mut n,
                "Gain",
                lin_to_norm(t.gain_db, -12.0, 12.0),
                0.5,
                t.gain_db,
                ParamUnit::Db,
            );
            push_param(out, &mut n, "Output", out_n, 0.75, out_db, ParamUnit::Db);
        }
        K::Reverb(r) => {
            push_param(
                out,
                &mut n,
                "Decay",
                log_to_norm(r.seconds.max(0.1), 0.1, 20.0),
                0.45,
                r.seconds * 1000.0,
                ParamUnit::Ms,
            );
            push_param(
                out,
                &mut n,
                "Size",
                r.size.clamp(0.0, 1.0),
                0.5,
                r.size,
                ParamUnit::Percent,
            );
            push_param(
                out,
                &mut n,
                "Pre-Delay",
                lin_to_norm(r.predelay_ms, 0.0, 250.0),
                0.08,
                r.predelay_ms,
                ParamUnit::Ms,
            );
            push_param(
                out,
                &mut n,
                "Damping",
                r.damping.clamp(0.0, 1.0),
                0.5,
                r.damping,
                ParamUnit::Percent,
            );
            push_param(
                out,
                &mut n,
                "High Cut",
                log_to_norm(r.high_cut_hz.max(500.0), 500.0, 20_000.0),
                0.8,
                r.high_cut_hz,
                ParamUnit::Hz,
            );
            push_param(
                out,
                &mut n,
                "Stereo",
                r.stereo.clamp(0.0, 1.0),
                1.0,
                r.stereo,
                ParamUnit::Percent,
            );
            push_param(out, &mut n, "Mix", mix, 0.35, mix, ParamUnit::Percent);
            push_param(out, &mut n, "Output", out_n, 0.75, out_db, ParamUnit::Db);
        }
        K::Delay(d) => {
            let ms = match d.time {
                ir::DelayTime::Ms(ms) => ms,
                ir::DelayTime::Beats(b) => b * 500.0,
            };
            let fb = d.feedback[0][0].abs().max(d.feedback[1][1].abs());
            push_param(
                out,
                &mut n,
                "Time",
                log_to_norm(ms.max(1.0), 1.0, 2000.0),
                0.5,
                ms,
                ParamUnit::Ms,
            );
            push_param(
                out,
                &mut n,
                "Feedback",
                fb.clamp(0.0, 0.98) / 0.98,
                0.35,
                fb,
                ParamUnit::Percent,
            );
            push_param(
                out,
                &mut n,
                "Damping",
                log_to_norm(d.damping_hz.max(500.0), 500.0, 20_000.0),
                0.75,
                d.damping_hz,
                ParamUnit::Hz,
            );
            push_param(
                out,
                &mut n,
                "Low Cut",
                log_to_norm(d.low_cut_hz.max(20.0), 20.0, 2000.0),
                0.15,
                d.low_cut_hz,
                ParamUnit::Hz,
            );
            push_param(
                out,
                &mut n,
                "Mod Depth",
                lin_to_norm(d.depth_ms, 0.0, 20.0),
                0.0,
                d.depth_ms,
                ParamUnit::Ms,
            );
            push_param(out, &mut n, "Mix", mix, 0.35, mix, ParamUnit::Percent);
            push_param(out, &mut n, "Output", out_n, 0.75, out_db, ParamUnit::Db);
        }
        K::DualDelay(d) => {
            let ms_l = match d.time_l {
                ir::DelayTime::Ms(ms) => ms,
                ir::DelayTime::Beats(b) => b * 500.0,
            };
            let ms_r = match d.time_r {
                ir::DelayTime::Ms(ms) => ms,
                ir::DelayTime::Beats(b) => b * 500.0,
            };
            push_param(
                out,
                &mut n,
                "Time L",
                log_to_norm(ms_l.max(1.0), 1.0, 2000.0),
                0.5,
                ms_l,
                ParamUnit::Ms,
            );
            push_param(
                out,
                &mut n,
                "Time R",
                log_to_norm(ms_r.max(1.0), 1.0, 2000.0),
                0.5,
                ms_r,
                ParamUnit::Ms,
            );
            push_param(
                out,
                &mut n,
                "FB L",
                d.feedback_l.clamp(0.0, 0.98) / 0.98,
                0.35,
                d.feedback_l,
                ParamUnit::Percent,
            );
            push_param(
                out,
                &mut n,
                "FB R",
                d.feedback_r.clamp(0.0, 0.98) / 0.98,
                0.35,
                d.feedback_r,
                ParamUnit::Percent,
            );
            push_param(
                out,
                &mut n,
                "Cross FB",
                d.cross_feedback.clamp(0.0, 0.98) / 0.98,
                0.0,
                d.cross_feedback,
                ParamUnit::Percent,
            );
            push_param(out, &mut n, "Mix", mix, 0.35, mix, ParamUnit::Percent);
            push_param(out, &mut n, "Output", out_n, 0.75, out_db, ParamUnit::Db);
        }
        K::Phaser(p) => {
            let hz = rate_to_hz(p.rate, 120.0);
            push_param(
                out,
                &mut n,
                "Rate",
                log_to_norm(hz.max(0.05), 0.05, 16.0),
                0.35,
                hz,
                ParamUnit::Hz,
            );
            push_param(
                out,
                &mut n,
                "Center",
                log_to_norm(p.hz.max(40.0), 40.0, 8000.0),
                0.5,
                p.hz,
                ParamUnit::Hz,
            );
            push_param(
                out,
                &mut n,
                "Spread",
                log_to_norm(p.spread_hz.max(20.0), 20.0, 8000.0),
                0.5,
                p.spread_hz,
                ParamUnit::Hz,
            );
            push_param(
                out,
                &mut n,
                "Feedback",
                lin_to_norm(p.feedback, -0.95, 0.95),
                0.5,
                p.feedback,
                ParamUnit::Percent,
            );
            push_param(out, &mut n, "Mix", mix, 0.5, mix, ParamUnit::Percent);
            push_param(out, &mut n, "Output", out_n, 0.75, out_db, ParamUnit::Db);
        }
        K::Notches(p) => {
            let hz = rate_to_hz(p.rate, 120.0);
            push_param(
                out,
                &mut n,
                "Rate",
                log_to_norm(hz.max(0.05), 0.05, 16.0),
                0.35,
                hz,
                ParamUnit::Hz,
            );
            push_param(
                out,
                &mut n,
                "Center",
                log_to_norm(p.hz.max(40.0), 40.0, 8000.0),
                0.5,
                p.hz,
                ParamUnit::Hz,
            );
            push_param(
                out,
                &mut n,
                "Depth",
                p.depth.clamp(0.0, 1.0),
                0.5,
                p.depth,
                ParamUnit::Percent,
            );
            push_param(
                out,
                &mut n,
                "Feedback",
                lin_to_norm(p.feedback, -0.95, 0.95),
                0.5,
                p.feedback,
                ParamUnit::Percent,
            );
            push_param(
                out,
                &mut n,
                "Mix",
                p.mix.clamp(0.0, 1.0),
                0.5,
                p.mix,
                ParamUnit::Percent,
            );
            push_param(out, &mut n, "Output", out_n, 0.75, out_db, ParamUnit::Db);
        }
        K::Ensemble(e) => {
            push_param(
                out,
                &mut n,
                "Rate",
                log_to_norm(e.hz.max(0.05), 0.05, 12.0),
                0.35,
                e.hz,
                ParamUnit::Hz,
            );
            push_param(
                out,
                &mut n,
                "Depth",
                e.sweep.clamp(0.0, 1.0),
                0.5,
                e.sweep,
                ParamUnit::Percent,
            );
            push_param(
                out,
                &mut n,
                "Feedback",
                lin_to_norm(e.feedback, -0.9, 0.9),
                0.5,
                e.feedback,
                ParamUnit::Percent,
            );
            push_param(
                out,
                &mut n,
                "Wet",
                e.wet.clamp(0.0, 1.0),
                0.5,
                e.wet,
                ParamUnit::Percent,
            );
            push_param(out, &mut n, "Output", out_n, 0.75, out_db, ParamUnit::Db);
        }
        K::Overdrive(o) => {
            let ldb = gain_to_db(o.level);
            push_param(
                out,
                &mut n,
                "Drive",
                log_to_norm(o.drive.max(0.5), 0.5, 40.0),
                0.35,
                o.drive,
                ParamUnit::Plain,
            );
            push_param(
                out,
                &mut n,
                "Mix",
                o.mix.clamp(0.0, 1.0),
                1.0,
                o.mix,
                ParamUnit::Percent,
            );
            push_param(
                out,
                &mut n,
                "Level",
                lin_to_norm(ldb, -24.0, 12.0),
                0.67,
                ldb,
                ParamUnit::Db,
            );
            push_param(out, &mut n, "Output", out_n, 0.75, out_db, ParamUnit::Db);
        }
        K::Clipper(c) => {
            push_param(
                out,
                &mut n,
                "Drive",
                log_to_norm(c.drive.max(0.5), 0.5, 40.0),
                0.35,
                c.drive,
                ParamUnit::Plain,
            );
            push_param(
                out,
                &mut n,
                "Tone",
                log_to_norm(c.tone_hz.max(400.0), 400.0, 20_000.0),
                0.75,
                c.tone_hz,
                ParamUnit::Hz,
            );
            push_param(
                out,
                &mut n,
                "Saturation",
                c.saturation.clamp(0.0, 1.0),
                0.5,
                c.saturation,
                ParamUnit::Percent,
            );
            push_param(out, &mut n, "Mix", mix, 1.0, mix, ParamUnit::Percent);
            push_param(out, &mut n, "Output", out_n, 0.75, out_db, ParamUnit::Db);
        }
        K::Crush(c) => {
            push_param(
                out,
                &mut n,
                "Rate",
                log_to_norm(c.rate.max(200.0), 200.0, 48_000.0),
                1.0,
                c.rate,
                ParamUnit::Hz,
            );
            push_param(
                out,
                &mut n,
                "Bits",
                lin_to_norm(c.bits, 1.0, 24.0),
                0.65,
                c.bits,
                ParamUnit::Plain,
            );
            push_param(
                out,
                &mut n,
                "Noise",
                c.noise.clamp(0.0, 1.0),
                0.0,
                c.noise,
                ParamUnit::Percent,
            );
            push_param(out, &mut n, "Output", out_n, 0.75, out_db, ParamUnit::Db);
        }
        K::RingMod(r) => {
            push_param(
                out,
                &mut n,
                "Freq",
                log_to_norm(r.hz.max(20.0), 20.0, 8000.0),
                0.45,
                r.hz,
                ParamUnit::Hz,
            );
            push_param(
                out,
                &mut n,
                "Drive",
                lin_to_norm(r.drive, 0.0, 4.0),
                0.25,
                r.drive,
                ParamUnit::Plain,
            );
            push_param(
                out,
                &mut n,
                "Wet",
                r.wet.clamp(0.0, 1.0),
                0.5,
                r.wet,
                ParamUnit::Percent,
            );
            push_param(out, &mut n, "Output", out_n, 0.75, out_db, ParamUnit::Db);
        }
        K::Stereo { width, pan } => {
            push_param(
                out,
                &mut n,
                "Width",
                width.clamp(0.0, 1.0),
                0.5,
                *width * 2.0,
                ParamUnit::Percent,
            );
            push_param(
                out,
                &mut n,
                "Pan",
                lin_to_norm(*pan, -1.0, 1.0),
                0.5,
                *pan,
                ParamUnit::Pan,
            );
            push_param(out, &mut n, "Output", out_n, 0.75, out_db, ParamUnit::Db);
        }
        K::Gain(g) => {
            let db = gain_to_db(*g);
            push_param(
                out,
                &mut n,
                "Gain",
                lin_to_norm(db, -60.0, 24.0),
                lin_to_norm(0.0, -60.0, 24.0),
                db,
                ParamUnit::Db,
            );
        }
        K::Formant(f) => {
            push_param(
                out,
                &mut n,
                "Talk",
                f.talk.clamp(0.0, 1.0),
                0.5,
                f.talk,
                ParamUnit::Percent,
            );
            push_param(
                out,
                &mut n,
                "Sharp",
                f.sharp.clamp(0.0, 1.0),
                0.5,
                f.sharp,
                ParamUnit::Percent,
            );
            push_param(
                out,
                &mut n,
                "Size",
                f.size.clamp(0.0, 1.0),
                0.5,
                f.size,
                ParamUnit::Percent,
            );
            push_param(out, &mut n, "Mix", mix, 1.0, mix, ParamUnit::Percent);
            push_param(out, &mut n, "Output", out_n, 0.75, out_db, ParamUnit::Db);
        }
        K::Rotary(r) => {
            push_param(
                out,
                &mut n,
                "Slow Hz",
                lin_to_norm(r.horn_slow_hz, 0.2, 4.0),
                0.2,
                r.horn_slow_hz,
                ParamUnit::Hz,
            );
            push_param(
                out,
                &mut n,
                "Fast Hz",
                lin_to_norm(r.horn_fast_hz, 2.0, 12.0),
                0.5,
                r.horn_fast_hz,
                ParamUnit::Hz,
            );
            push_param(
                out,
                &mut n,
                "Balance",
                lin_to_norm(r.balance, -1.0, 1.0),
                0.5,
                r.balance,
                ParamUnit::Pan,
            );
            push_param(
                out,
                &mut n,
                "Distance",
                r.distance.clamp(0.0, 1.0),
                0.5,
                r.distance,
                ParamUnit::Percent,
            );
            push_param(
                out,
                &mut n,
                "Mix",
                r.mix.clamp(0.0, 1.0),
                1.0,
                r.mix,
                ParamUnit::Percent,
            );
        }
        K::Sends(levels) => {
            let names = [
                "Send 1", "Send 2", "Send 3", "Send 4", "Send 5", "Send 6", "Send 7", "Send 8",
            ];
            for (lvl, name) in levels.iter().zip(names) {
                let db = gain_to_db(*lvl);
                push_param(
                    out,
                    &mut n,
                    name,
                    lin_to_norm(db, -60.0, 12.0),
                    0.0,
                    db,
                    ParamUnit::Db,
                );
            }
        }
        K::Shaper(s) => {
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
            let lp = s.lowpass_hz.unwrap_or(20_000.0);
            let hp = s.highpass_hz.unwrap_or(20.0);
            push_param(out, &mut n, "Drive", drive_n, 0.5, amt, ParamUnit::Plain);
            push_param(
                out,
                &mut n,
                "Tone LP",
                log_to_norm(lp, 200.0, 20_000.0),
                1.0,
                lp,
                ParamUnit::Hz,
            );
            push_param(
                out,
                &mut n,
                "Low Cut",
                log_to_norm(hp, 20.0, 2000.0),
                0.0,
                hp,
                ParamUnit::Hz,
            );
            push_param(out, &mut n, "Mix", mix, 1.0, mix, ParamUnit::Percent);
            push_param(out, &mut n, "Output", out_n, 0.75, out_db, ParamUnit::Db);
        }
        K::ColorSat(c) => {
            push_param(
                out,
                &mut n,
                "Drive",
                lin_to_norm(c.drive, 0.0, 1.0),
                0.3,
                c.drive,
                ParamUnit::Percent,
            );
            push_param(
                out,
                &mut n,
                "Bass",
                lin_to_norm(c.bass_db, -18.0, 18.0),
                0.5,
                c.bass_db,
                ParamUnit::Db,
            );
            push_param(
                out,
                &mut n,
                "Mid",
                lin_to_norm(c.mid_db, -18.0, 18.0),
                0.5,
                c.mid_db,
                ParamUnit::Db,
            );
            push_param(
                out,
                &mut n,
                "Treble",
                lin_to_norm(c.treble_db, -18.0, 18.0),
                0.5,
                c.treble_db,
                ParamUnit::Db,
            );
            push_param(
                out,
                &mut n,
                "LPF",
                log_to_norm(c.lpf_hz, 500.0, 20_000.0),
                1.0,
                c.lpf_hz,
                ParamUnit::Hz,
            );
            push_param(
                out,
                &mut n,
                "HPF",
                log_to_norm(c.hpf_hz, 20.0, 2000.0),
                0.0,
                c.hpf_hz,
                ParamUnit::Hz,
            );
            push_param(
                out,
                &mut n,
                "Mix",
                c.mix.clamp(0.0, 1.0),
                1.0,
                c.mix,
                ParamUnit::Percent,
            );
            push_param(out, &mut n, "Output", out_n, 0.75, out_db, ParamUnit::Db);
        }
        K::Cabinet(c) => {
            push_param(
                out,
                &mut n,
                "Size",
                lin_to_norm(c.size, -1.0, 1.0),
                0.5,
                c.size,
                ParamUnit::Plain,
            );
            push_param(
                out,
                &mut n,
                "Air",
                c.air.clamp(0.0, 1.0),
                0.3,
                c.air,
                ParamUnit::Percent,
            );
            push_param(
                out,
                &mut n,
                "Bass",
                lin_to_norm(c.bass_db, -18.0, 18.0),
                0.5,
                c.bass_db,
                ParamUnit::Db,
            );
            push_param(
                out,
                &mut n,
                "Treble",
                lin_to_norm(c.treble_db, -18.0, 18.0),
                0.5,
                c.treble_db,
                ParamUnit::Db,
            );
            push_param(out, &mut n, "Mix", mix, 1.0, mix, ParamUnit::Percent);
            push_param(out, &mut n, "Output", out_n, 0.75, out_db, ParamUnit::Db);
        }
        K::AmpStack(a) => {
            push_param(
                out,
                &mut n,
                "Gain",
                lin_to_norm(a.preamp_gain, 0.0, 1.0),
                0.5,
                a.preamp_gain,
                ParamUnit::Percent,
            );
            push_param(
                out,
                &mut n,
                "Drive",
                lin_to_norm(a.drive, 0.0, 1.0),
                0.5,
                a.drive,
                ParamUnit::Percent,
            );
            push_param(
                out,
                &mut n,
                "Bass",
                lin_to_norm(a.bass_db, -15.0, 15.0),
                0.5,
                a.bass_db,
                ParamUnit::Db,
            );
            push_param(
                out,
                &mut n,
                "Mid",
                lin_to_norm(a.mid_db, -15.0, 15.0),
                0.5,
                a.mid_db,
                ParamUnit::Db,
            );
            push_param(
                out,
                &mut n,
                "Treble",
                lin_to_norm(a.treble_db, -15.0, 15.0),
                0.5,
                a.treble_db,
                ParamUnit::Db,
            );
            push_param(
                out,
                &mut n,
                "Presence",
                lin_to_norm(a.presence_db, -15.0, 15.0),
                0.5,
                a.presence_db,
                ParamUnit::Db,
            );
            push_param(
                out,
                &mut n,
                "Master",
                lin_to_norm(a.master, 0.0, 1.0),
                0.7,
                a.master,
                ParamUnit::Percent,
            );
            push_param(out, &mut n, "Output", out_n, 0.75, out_db, ParamUnit::Db);
        }
        K::Superfast100(a) => {
            push_param(
                out,
                &mut n,
                "Gain",
                a.gain.clamp(0.0, 1.0),
                0.5,
                a.gain,
                ParamUnit::Percent,
            );
            push_param(
                out,
                &mut n,
                "Bass",
                lin_to_norm(a.bass_db, -15.0, 15.0),
                0.5,
                a.bass_db,
                ParamUnit::Db,
            );
            push_param(
                out,
                &mut n,
                "Mid",
                lin_to_norm(a.mid_db, -15.0, 15.0),
                0.5,
                a.mid_db,
                ParamUnit::Db,
            );
            push_param(
                out,
                &mut n,
                "Treble",
                lin_to_norm(a.treble_db, -15.0, 15.0),
                0.5,
                a.treble_db,
                ParamUnit::Db,
            );
            push_param(
                out,
                &mut n,
                "Presence",
                lin_to_norm(a.presence_db, -15.0, 15.0),
                0.5,
                a.presence_db,
                ParamUnit::Db,
            );
            push_param(
                out,
                &mut n,
                "Master",
                a.master.clamp(0.0, 1.0),
                0.7,
                a.master,
                ParamUnit::Percent,
            );
            push_param(
                out,
                &mut n,
                "Output",
                lin_to_norm(a.output_db, -24.0, 12.0),
                0.67,
                a.output_db,
                ParamUnit::Db,
            );
        }
        K::EpPreamps(e) => {
            push_param(
                out,
                &mut n,
                "Drive",
                e.drive.clamp(0.0, 1.0),
                0.4,
                e.drive,
                ParamUnit::Percent,
            );
            push_param(
                out,
                &mut n,
                "Bass",
                lin_to_norm(e.bass_db, -15.0, 15.0),
                0.5,
                e.bass_db,
                ParamUnit::Db,
            );
            push_param(
                out,
                &mut n,
                "Mid",
                lin_to_norm(e.mid_db, -15.0, 15.0),
                0.5,
                e.mid_db,
                ParamUnit::Db,
            );
            push_param(
                out,
                &mut n,
                "Treble",
                lin_to_norm(e.treble_db, -15.0, 15.0),
                0.5,
                e.treble_db,
                ParamUnit::Db,
            );
            let hz = rate_to_hz(e.trem_rate, 120.0);
            push_param(
                out,
                &mut n,
                "Trem Rate",
                log_to_norm(hz, 0.2, 20.0),
                0.4,
                hz,
                ParamUnit::Hz,
            );
            push_param(
                out,
                &mut n,
                "Trem Depth",
                e.trem_depth.clamp(0.0, 1.0),
                0.0,
                e.trem_depth,
                ParamUnit::Percent,
            );
            push_param(
                out,
                &mut n,
                "Output",
                lin_to_norm(e.output_db, -24.0, 12.0),
                0.67,
                e.output_db,
                ParamUnit::Db,
            );
        }
        K::Fuzz(f) => {
            push_param(
                out,
                &mut n,
                "Gain",
                f.gain.clamp(0.0, 1.0),
                0.6,
                f.gain,
                ParamUnit::Percent,
            );
            push_param(
                out,
                &mut n,
                "Tone",
                f.tone.clamp(0.0, 1.0),
                0.5,
                f.tone,
                ParamUnit::Percent,
            );
            push_param(
                out,
                &mut n,
                "Bias",
                f.bias.clamp(0.0, 1.0),
                0.5,
                f.bias,
                ParamUnit::Percent,
            );
            push_param(
                out,
                &mut n,
                "Bass",
                lin_to_norm(f.bass_db, -15.0, 15.0),
                0.5,
                f.bass_db,
                ParamUnit::Db,
            );
            push_param(
                out,
                &mut n,
                "Treble",
                lin_to_norm(f.treble_db, -15.0, 15.0),
                0.5,
                f.treble_db,
                ParamUnit::Db,
            );
            push_param(
                out,
                &mut n,
                "Mix",
                f.mix.clamp(0.0, 1.0),
                1.0,
                f.mix,
                ParamUnit::Percent,
            );
            push_param(
                out,
                &mut n,
                "Level",
                f.level.clamp(0.0, 1.0),
                0.7,
                f.level,
                ParamUnit::Percent,
            );
        }
        K::BigFuzz(f) => {
            push_param(
                out,
                &mut n,
                "Sustain",
                f.sustain.clamp(0.0, 1.0),
                0.6,
                f.sustain,
                ParamUnit::Percent,
            );
            push_param(
                out,
                &mut n,
                "Tone",
                f.tone.clamp(0.0, 1.0),
                0.5,
                f.tone,
                ParamUnit::Percent,
            );
            push_param(
                out,
                &mut n,
                "Bass",
                lin_to_norm(f.bass_db, -15.0, 15.0),
                0.5,
                f.bass_db,
                ParamUnit::Db,
            );
            push_param(
                out,
                &mut n,
                "Treble",
                lin_to_norm(f.treble_db, -15.0, 15.0),
                0.5,
                f.treble_db,
                ParamUnit::Db,
            );
            push_param(
                out,
                &mut n,
                "Mix",
                f.mix.clamp(0.0, 1.0),
                1.0,
                f.mix,
                ParamUnit::Percent,
            );
            push_param(
                out,
                &mut n,
                "Level",
                f.level.clamp(0.0, 1.0),
                0.7,
                f.level,
                ParamUnit::Percent,
            );
        }
        K::Chainsaw(c) => {
            push_param(
                out,
                &mut n,
                "Drive",
                c.drive.clamp(0.0, 1.0),
                0.6,
                c.drive,
                ParamUnit::Percent,
            );
            push_param(
                out,
                &mut n,
                "Low",
                c.low.clamp(0.0, 1.0),
                0.5,
                c.low,
                ParamUnit::Percent,
            );
            push_param(
                out,
                &mut n,
                "High",
                c.high.clamp(0.0, 1.0),
                0.5,
                c.high,
                ParamUnit::Percent,
            );
            push_param(
                out,
                &mut n,
                "Mix",
                c.mix.clamp(0.0, 1.0),
                1.0,
                c.mix,
                ParamUnit::Percent,
            );
            push_param(
                out,
                &mut n,
                "Level",
                c.level.clamp(0.0, 1.0),
                0.7,
                c.level,
                ParamUnit::Percent,
            );
        }
        K::CombBank(c) => {
            let hz = rate_to_hz(c.rate, 120.0);
            push_param(
                out,
                &mut n,
                "Rate",
                log_to_norm(hz, 0.05, 16.0),
                0.3,
                hz,
                ParamUnit::Hz,
            );
            push_param(
                out,
                &mut n,
                "Depth",
                c.depth.clamp(0.0, 1.0),
                0.5,
                c.depth,
                ParamUnit::Percent,
            );
            push_param(
                out,
                &mut n,
                "Freq",
                log_to_norm(c.root_hz, 40.0, 4000.0),
                0.4,
                c.root_hz,
                ParamUnit::Hz,
            );
            push_param(
                out,
                &mut n,
                "Feedback",
                lin_to_norm(c.feedback, -0.95, 0.95),
                0.6,
                c.feedback,
                ParamUnit::Percent,
            );
            push_param(
                out,
                &mut n,
                "Damping",
                c.damping.clamp(0.0, 1.0),
                0.3,
                c.damping,
                ParamUnit::Percent,
            );
            push_param(
                out,
                &mut n,
                "Mix",
                c.mix.clamp(0.0, 1.0),
                0.5,
                c.mix,
                ParamUnit::Percent,
            );
        }
        K::Wah(w) => {
            push_param(
                out,
                &mut n,
                "Pedal",
                log_to_norm(w.peak_hz, 200.0, 4500.0),
                0.5,
                w.peak_hz,
                ParamUnit::Hz,
            );
            push_param(
                out,
                &mut n,
                "Resonance",
                log_to_norm(w.peak_q, 0.5, 16.0),
                0.4,
                w.peak_q,
                ParamUnit::Plain,
            );
            push_param(
                out,
                &mut n,
                "Gain",
                lin_to_norm(w.peak_gain, 0.0, 4.0),
                0.5,
                w.peak_gain,
                ParamUnit::Plain,
            );
            push_param(out, &mut n, "Mix", mix, 1.0, mix, ParamUnit::Percent);
            push_param(out, &mut n, "Output", out_n, 0.75, out_db, ParamUnit::Db);
        }
        K::AutoWah(w) => {
            push_param(
                out,
                &mut n,
                "Base Freq",
                log_to_norm(w.base_hz, 100.0, 4000.0),
                0.4,
                w.base_hz,
                ParamUnit::Hz,
            );
            push_param(
                out,
                &mut n,
                "Depth",
                w.depth.clamp(0.0, 1.0),
                0.6,
                w.depth,
                ParamUnit::Percent,
            );
            push_param(
                out,
                &mut n,
                "Sens",
                w.sensitivity.clamp(0.0, 1.0),
                0.5,
                w.sensitivity,
                ParamUnit::Percent,
            );
            push_param(
                out,
                &mut n,
                "Resonance",
                lin_to_norm(w.resonance, 0.05, 0.95),
                0.5,
                w.resonance,
                ParamUnit::Percent,
            );
            push_param(
                out,
                &mut n,
                "Attack",
                log_to_norm(w.attack_ms, 1.0, 200.0),
                0.2,
                w.attack_ms,
                ParamUnit::Ms,
            );
            push_param(
                out,
                &mut n,
                "Release",
                log_to_norm(w.release_ms, 10.0, 1000.0),
                0.35,
                w.release_ms,
                ParamUnit::Ms,
            );
            push_param(
                out,
                &mut n,
                "Mix",
                w.mix.clamp(0.0, 1.0),
                1.0,
                w.mix,
                ParamUnit::Percent,
            );
        }
        K::Gate(g) => {
            push_param(
                out,
                &mut n,
                "Threshold",
                lin_to_norm(g.threshold_db, -90.0, 0.0),
                0.55,
                g.threshold_db,
                ParamUnit::Db,
            );
            push_param(
                out,
                &mut n,
                "Range",
                lin_to_norm(g.range_db, -90.0, 0.0),
                0.0,
                g.range_db,
                ParamUnit::Db,
            );
            push_param(
                out,
                &mut n,
                "Attack",
                log_to_norm(g.attack_ms, 0.1, 100.0),
                0.2,
                g.attack_ms,
                ParamUnit::Ms,
            );
            push_param(
                out,
                &mut n,
                "Hold",
                log_to_norm(g.hold_ms.max(0.1), 0.1, 500.0),
                0.25,
                g.hold_ms,
                ParamUnit::Ms,
            );
            push_param(
                out,
                &mut n,
                "Release",
                log_to_norm(g.release_ms, 5.0, 2000.0),
                0.35,
                g.release_ms,
                ParamUnit::Ms,
            );
            push_param(
                out,
                &mut n,
                "Mix",
                g.mix.clamp(0.0, 1.0),
                1.0,
                g.mix,
                ParamUnit::Percent,
            );
        }
        K::Gater(g) => {
            let hz = rate_to_hz(g.rate, 120.0);
            push_param(
                out,
                &mut n,
                "Rate",
                log_to_norm(hz, 0.25, 32.0),
                0.45,
                hz,
                ParamUnit::Hz,
            );
            push_param(
                out,
                &mut n,
                "Shape",
                g.shape.clamp(0.0, 1.0),
                0.5,
                g.shape,
                ParamUnit::Percent,
            );
            push_param(
                out,
                &mut n,
                "Noise",
                g.noise.clamp(0.0, 1.0),
                0.0,
                g.noise,
                ParamUnit::Percent,
            );
            push_param(
                out,
                &mut n,
                "Mix",
                g.mix.clamp(0.0, 1.0),
                1.0,
                g.mix,
                ParamUnit::Percent,
            );
        }
        K::Tremolo(t) => {
            let hz = rate_to_hz(t.rate, 120.0);
            push_param(
                out,
                &mut n,
                "Rate",
                log_to_norm(hz, 0.1, 25.0),
                0.45,
                hz,
                ParamUnit::Hz,
            );
            push_param(
                out,
                &mut n,
                "Depth",
                t.depth.clamp(0.0, 1.0),
                0.5,
                t.depth,
                ParamUnit::Percent,
            );
            push_param(
                out,
                &mut n,
                "Phase",
                lin_to_norm(t.stereo_phase_deg, 0.0, 360.0),
                0.0,
                t.stereo_phase_deg,
                ParamUnit::Plain,
            );
            push_param(
                out,
                &mut n,
                "Smooth",
                t.smooth.clamp(0.0, 1.0),
                0.2,
                t.smooth,
                ParamUnit::Percent,
            );
            let gdb = gain_to_db(t.gain);
            push_param(
                out,
                &mut n,
                "Gain",
                lin_to_norm(gdb, -24.0, 12.0),
                0.67,
                gdb,
                ParamUnit::Db,
            );
        }
        K::Scanner(s) => {
            push_param(
                out,
                &mut n,
                "Rate",
                log_to_norm(s.hz, 0.1, 20.0),
                0.5,
                s.hz,
                ParamUnit::Hz,
            );
            push_param(
                out,
                &mut n,
                "Blend",
                s.blend.clamp(0.0, 1.0),
                0.5,
                s.blend,
                ParamUnit::Percent,
            );
            push_param(
                out,
                &mut n,
                "High",
                s.high.clamp(0.0, 1.0),
                0.5,
                s.high,
                ParamUnit::Percent,
            );
            push_param(
                out,
                &mut n,
                "Mix",
                s.mix.clamp(0.0, 1.0),
                1.0,
                s.mix,
                ParamUnit::Percent,
            );
        }
        K::Shifter(s) => {
            let ms = match s.time {
                ir::DelayTime::Ms(ms) => ms,
                ir::DelayTime::Beats(b) => b * 500.0,
            };
            let semi = s.speed[0].max(0.125).log2() * 12.0;
            push_param(
                out,
                &mut n,
                "Pitch",
                lin_to_norm(semi, -24.0, 24.0),
                0.5,
                semi,
                ParamUnit::Semitones,
            );
            push_param(
                out,
                &mut n,
                "Time",
                log_to_norm(ms.max(1.0), 1.0, 1000.0),
                0.4,
                ms,
                ParamUnit::Ms,
            );
            push_param(
                out,
                &mut n,
                "Feedback",
                s.feedback.clamp(0.0, 0.95) / 0.95,
                0.25,
                s.feedback,
                ParamUnit::Percent,
            );
            push_param(
                out,
                &mut n,
                "Cross",
                s.cross.clamp(0.0, 1.0),
                0.0,
                s.cross,
                ParamUnit::Percent,
            );
            push_param(out, &mut n, "Mix", mix, 0.5, mix, ParamUnit::Percent);
            push_param(out, &mut n, "Output", out_n, 0.75, out_db, ParamUnit::Db);
        }
        K::StereoDetune(d) => {
            push_param(
                out,
                &mut n,
                "Detune",
                lin_to_norm(d.ratio, 0.0, 1.0),
                0.35,
                d.ratio,
                ParamUnit::Percent,
            );
            push_param(
                out,
                &mut n,
                "Spread",
                d.spread.clamp(0.0, 1.0),
                0.5,
                d.spread,
                ParamUnit::Percent,
            );
            push_param(
                out,
                &mut n,
                "Split",
                log_to_norm(d.split_hz, 80.0, 4000.0),
                0.35,
                d.split_hz,
                ParamUnit::Hz,
            );
            push_param(
                out,
                &mut n,
                "Mix",
                d.mix.clamp(0.0, 1.0),
                0.5,
                d.mix,
                ParamUnit::Percent,
            );
        }
        K::ReverbDelight(r) => {
            push_param(
                out,
                &mut n,
                "Reverb",
                r.verb_volume.clamp(0.0, 1.0),
                0.4,
                r.verb_volume,
                ParamUnit::Percent,
            );
            push_param(
                out,
                &mut n,
                "Bass",
                lin_to_norm(r.bass_db, -15.0, 15.0),
                0.5,
                r.bass_db,
                ParamUnit::Db,
            );
            push_param(
                out,
                &mut n,
                "Treble",
                lin_to_norm(r.treble_db, -15.0, 15.0),
                0.5,
                r.treble_db,
                ParamUnit::Db,
            );
            let hz = rate_to_hz(r.trem_rate, 120.0);
            push_param(
                out,
                &mut n,
                "Trem Rate",
                log_to_norm(hz, 0.2, 20.0),
                0.45,
                hz,
                ParamUnit::Hz,
            );
            push_param(
                out,
                &mut n,
                "Trem Depth",
                r.trem_depth.clamp(0.0, 1.0),
                0.0,
                r.trem_depth,
                ParamUnit::Percent,
            );
            push_param(
                out,
                &mut n,
                "Volume",
                r.volume.clamp(0.0, 1.0),
                0.7,
                r.volume,
                ParamUnit::Percent,
            );
        }
        K::MultibandComp(m) => {
            push_param(
                out,
                &mut n,
                "Low Xover",
                log_to_norm(m.low_hz, 40.0, 1000.0),
                0.4,
                m.low_hz,
                ParamUnit::Hz,
            );
            push_param(
                out,
                &mut n,
                "High Xover",
                log_to_norm(m.high_hz, 1000.0, 16_000.0),
                0.45,
                m.high_hz,
                ParamUnit::Hz,
            );
            let band_labels = ["Low Thr", "Mid Thr", "High Thr"];
            for (b, label) in m.bands.iter().zip(band_labels) {
                push_param(
                    out,
                    &mut n,
                    label,
                    lin_to_norm(b.threshold_db, -60.0, 0.0),
                    0.67,
                    b.threshold_db,
                    ParamUnit::Db,
                );
            }
            let gain_labels = ["Low Gain", "Mid Gain", "High Gain"];
            for (b, label) in m.bands.iter().zip(gain_labels) {
                push_param(
                    out,
                    &mut n,
                    label,
                    lin_to_norm(b.gain_db, -18.0, 18.0),
                    0.5,
                    b.gain_db,
                    ParamUnit::Db,
                );
            }
            push_param(
                out,
                &mut n,
                "Mix",
                m.mix.clamp(0.0, 1.0),
                1.0,
                m.mix,
                ParamUnit::Percent,
            );
            push_param(
                out,
                &mut n,
                "Output",
                lin_to_norm(m.output_db, -24.0, 12.0),
                0.67,
                m.output_db,
                ParamUnit::Db,
            );
        }
        K::SurroundPanner(p) => {
            push_param(
                out,
                &mut n,
                "Pan X",
                lin_to_norm(p.offset_x, -1.0, 1.0),
                0.5,
                p.offset_x,
                ParamUnit::Pan,
            );
            push_param(
                out,
                &mut n,
                "Depth Y",
                lin_to_norm(p.offset_y, -1.0, 1.0),
                0.5,
                p.offset_y,
                ParamUnit::Plain,
            );
            push_param(
                out,
                &mut n,
                "Size",
                p.size.clamp(0.0, 1.0),
                0.5,
                p.size,
                ParamUnit::Percent,
            );
            push_param(
                out,
                &mut n,
                "Diverge",
                p.divergence.clamp(0.0, 1.0),
                0.5,
                p.divergence,
                ParamUnit::Percent,
            );
            let gdb = gain_to_db(p.gain);
            push_param(
                out,
                &mut n,
                "Gain",
                lin_to_norm(gdb, -24.0, 12.0),
                0.67,
                gdb,
                ParamUnit::Db,
            );
        }
        K::BeatMasher(b) => {
            push_param(
                out,
                &mut n,
                "Length",
                lin_to_norm(b.length_beats, 0.125, 4.0),
                0.25,
                b.length_beats,
                ParamUnit::Plain,
            );
            push_param(
                out,
                &mut n,
                "Rotate",
                b.rotate.clamp(0.0, 1.0),
                0.0,
                b.rotate,
                ParamUnit::Percent,
            );
            push_param(
                out,
                &mut n,
                "Gate",
                b.gate.clamp(0.0, 1.0),
                1.0,
                b.gate,
                ParamUnit::Percent,
            );
            push_param(
                out,
                &mut n,
                "Mix",
                b.mix.clamp(0.0, 1.0),
                1.0,
                b.mix,
                ParamUnit::Percent,
            );
        }
        K::BeatSlicer(b) => {
            push_param(
                out,
                &mut n,
                "Buzz",
                b.buzz.clamp(0.0, 1.0),
                0.0,
                b.buzz,
                ParamUnit::Percent,
            );
            push_param(
                out,
                &mut n,
                "Style",
                lin_to_norm(f32::from(b.style), 0.0, 7.0),
                0.0,
                f32::from(b.style),
                ParamUnit::Plain,
            );
            push_param(
                out,
                &mut n,
                "Mix",
                b.mix.clamp(0.0, 1.0),
                1.0,
                b.mix,
                ParamUnit::Percent,
            );
        }
        K::ReverseGrain(r) => {
            push_param(
                out,
                &mut n,
                "Speed",
                lin_to_norm(r.speed, 0.25, 4.0),
                0.2,
                r.speed,
                ParamUnit::Plain,
            );
            push_param(
                out,
                &mut n,
                "Grain",
                log_to_norm(r.grain_ms.max(5.0), 5.0, 500.0),
                0.5,
                r.grain_ms,
                ParamUnit::Ms,
            );
            let semi = r.pitch_ratio.max(0.25).log2() * 12.0;
            push_param(
                out,
                &mut n,
                "Pitch",
                lin_to_norm(semi, -24.0, 24.0),
                0.5,
                semi,
                ParamUnit::Semitones,
            );
            push_param(
                out,
                &mut n,
                "Mix",
                r.mix.clamp(0.0, 1.0),
                1.0,
                r.mix,
                ParamUnit::Percent,
            );
        }
        K::TransposeStretch(t) => {
            push_param(
                out,
                &mut n,
                "Pitch",
                lin_to_norm(t.semitones, -24.0, 24.0),
                0.5,
                t.semitones,
                ParamUnit::Semitones,
            );
            push_param(
                out,
                &mut n,
                "Stretch",
                t.amount.clamp(0.0, 1.0),
                0.5,
                t.amount,
                ParamUnit::Percent,
            );
            push_param(
                out,
                &mut n,
                "Grain",
                log_to_norm(t.grain_ms.max(5.0), 5.0, 500.0),
                0.45,
                t.grain_ms,
                ParamUnit::Ms,
            );
            push_param(
                out,
                &mut n,
                "Mix",
                t.mix.clamp(0.0, 1.0),
                1.0,
                t.mix,
                ParamUnit::Percent,
            );
        }
        K::SpectralMorph(s) => {
            push_param(
                out,
                &mut n,
                "Morph",
                s.morph.clamp(0.0, 1.0),
                0.5,
                s.morph,
                ParamUnit::Percent,
            );
            push_param(
                out,
                &mut n,
                "Amount",
                s.amount.clamp(0.0, 1.0),
                0.5,
                s.amount,
                ParamUnit::Percent,
            );
            push_param(out, &mut n, "Output", out_n, 0.75, out_db, ParamUnit::Db);
        }
        K::Cascade(c) => {
            push_param(
                out,
                &mut n,
                "Freq",
                log_to_norm(c.hz, 20.0, 20_000.0),
                0.6,
                c.hz,
                ParamUnit::Hz,
            );
            let gdb = gain_to_db(c.gain);
            push_param(
                out,
                &mut n,
                "Gain",
                lin_to_norm(gdb, -24.0, 24.0),
                0.5,
                gdb,
                ParamUnit::Db,
            );
            push_param(out, &mut n, "Mix", mix, 1.0, mix, ParamUnit::Percent);
            push_param(out, &mut n, "Output", out_n, 0.75, out_db, ParamUnit::Db);
        }
        K::Clocked(c) => {
            push_param(
                out,
                &mut n,
                "Cutoff",
                c.cutoff.clamp(0.0, 1.0),
                0.7,
                c.cutoff,
                ParamUnit::Percent,
            );
            push_param(
                out,
                &mut n,
                "Resonance",
                c.resonance.clamp(0.0, 1.0),
                0.2,
                c.resonance,
                ParamUnit::Percent,
            );
            push_param(out, &mut n, "Mix", mix, 1.0, mix, ParamUnit::Percent);
            push_param(out, &mut n, "Output", out_n, 0.75, out_db, ParamUnit::Db);
        }
        K::Invert { phase, swap } => {
            push_param(
                out,
                &mut n,
                "Phase",
                if *phase { 1.0 } else { 0.0 },
                1.0,
                if *phase { 1.0 } else { 0.0 },
                ParamUnit::Percent,
            );
            push_param(
                out,
                &mut n,
                "Swap LR",
                if *swap { 1.0 } else { 0.0 },
                0.0,
                if *swap { 1.0 } else { 0.0 },
                ParamUnit::Percent,
            );
            push_param(out, &mut n, "Output", out_n, 0.75, out_db, ParamUnit::Db);
        }
        K::Matrix(m) => {
            push_param(
                out,
                &mut n,
                "L -> L",
                lin_to_norm(m[0][0], -1.0, 1.0),
                1.0,
                m[0][0],
                ParamUnit::Plain,
            );
            push_param(
                out,
                &mut n,
                "R -> L",
                lin_to_norm(m[0][1], -1.0, 1.0),
                0.5,
                m[0][1],
                ParamUnit::Plain,
            );
            push_param(
                out,
                &mut n,
                "L -> R",
                lin_to_norm(m[1][0], -1.0, 1.0),
                0.5,
                m[1][0],
                ParamUnit::Plain,
            );
            push_param(
                out,
                &mut n,
                "R -> R",
                lin_to_norm(m[1][1], -1.0, 1.0),
                1.0,
                m[1][1],
                ParamUnit::Plain,
            );
            push_param(out, &mut n, "Output", out_n, 0.75, out_db, ParamUnit::Db);
        }
        _ => {
            push_param(out, &mut n, "Mix", mix, 1.0, mix, ParamUnit::Percent);
            push_param(out, &mut n, "Output", out_n, 0.75, out_db, ParamUnit::Db);
        }
    }
    n as u8
}

fn reflect_compressor(
    c: &ir::Compressor,
    out_db: f32,
    out: &mut [EditParamLive; MAX_EFFECT_PARAMS],
    n: &mut usize,
) {
    push_param(
        out,
        n,
        "Threshold",
        lin_to_norm(c.threshold_db, -60.0, 0.0),
        0.7,
        c.threshold_db,
        ParamUnit::Db,
    );
    push_param(
        out,
        n,
        "Ratio",
        log_to_norm(c.ratio.max(1.0), 1.0, 20.0),
        0.46,
        c.ratio,
        ParamUnit::Ratio,
    );
    push_param(
        out,
        n,
        "Attack",
        log_to_norm(c.attack_ms.max(0.1), 0.1, 200.0),
        0.4,
        c.attack_ms,
        ParamUnit::Ms,
    );
    push_param(
        out,
        n,
        "Release",
        log_to_norm(c.release_ms.max(5.0), 5.0, 2000.0),
        0.45,
        c.release_ms,
        ParamUnit::Ms,
    );
    push_param(
        out,
        n,
        "Knee",
        lin_to_norm(c.knee_db, 0.0, 24.0),
        0.25,
        c.knee_db,
        ParamUnit::Db,
    );
    push_param(
        out,
        n,
        "Makeup",
        lin_to_norm(c.makeup_db, -12.0, 24.0),
        0.33,
        c.makeup_db,
        ParamUnit::Db,
    );
    push_param(
        out,
        n,
        "Mix",
        c.mix.clamp(0.0, 1.0),
        1.0,
        c.mix,
        ParamUnit::Percent,
    );
    push_param(
        out,
        n,
        "Output",
        lin_to_norm(out_db, -36.0, 12.0),
        0.75,
        out_db,
        ParamUnit::Db,
    );
}

fn apply_compressor_param(c: &mut ir::Compressor, output: &mut f32, param: u16, norm: f32) -> bool {
    match param {
        0 => c.threshold_db = norm_to_lin(norm, -60.0, 0.0),
        1 => c.ratio = norm_to_log(norm, 1.0, 20.0),
        2 => c.attack_ms = norm_to_log(norm, 0.1, 200.0),
        3 => c.release_ms = norm_to_log(norm, 5.0, 2000.0),
        4 => c.knee_db = norm_to_lin(norm, 0.0, 24.0),
        5 => c.makeup_db = norm_to_lin(norm, -12.0, 24.0),
        6 => c.mix = norm.clamp(0.0, 1.0),
        7 => *output = db_to_gain(norm_to_lin(norm, -36.0, 12.0)),
        _ => return false,
    }
    true
}

/// Applies normalized `norm` (`0..=1`) to parameter `param` of `effect` in-place.
pub fn apply_effect_param_norm(effect: &mut ir::Effect, param: u16, norm: f32) -> Option<f32> {
    use ir::EffectKind as K;
    let norm = if norm.is_finite() {
        norm.clamp(0.0, 1.0)
    } else {
        0.0
    };
    let out_gain = |n: f32| db_to_gain(norm_to_lin(n, -36.0, 12.0));
    match &mut effect.kind {
        K::Filter(f) => match param {
            0 => {
                f.hz = norm_to_log(norm, 20.0, 20_000.0);
                Some(f.hz)
            }
            1 => {
                let q = norm_to_log(norm, 0.5, 24.0);
                let last = usize::from(f.stages.max(1)).saturating_sub(1).min(2);
                let damp = f.damping.get(last).copied().unwrap_or(1.0);
                let scale = (1.0 / q) / damp.max(1e-6);
                for k in &mut f.damping {
                    *k = (*k * scale).clamp(0.02, 2.0);
                }
                Some(q)
            }
            2 => {
                let db = norm_to_lin(norm, -24.0, 24.0);
                f.gain = db_to_gain(db);
                Some(db)
            }
            3 => {
                effect.dry = 1.0 - norm;
                Some(norm)
            }
            4 => {
                effect.output = out_gain(norm);
                Some(effect.output)
            }
            _ => None,
        },
        K::Eq(bands) => {
            if param < 12 {
                let b = bands.get_mut(usize::from(param / 3))?;
                match param % 3 {
                    0 => {
                        b.hz = norm_to_log(norm, 20.0, 20_000.0);
                        Some(b.hz)
                    }
                    1 => {
                        b.gain_db = norm_to_lin(norm, -24.0, 24.0);
                        Some(b.gain_db)
                    }
                    _ => {
                        b.q = norm_to_log(norm, 0.3, 12.0);
                        Some(b.q)
                    }
                }
            } else if param == 12 {
                effect.output = out_gain(norm);
                Some(effect.output)
            } else {
                None
            }
        }
        K::EqPass {
            bands,
            hp_hz,
            lp_hz,
        } => {
            if param < 8 {
                let b = bands.get_mut(usize::from(param / 2))?;
                if param.is_multiple_of(2) {
                    b.hz = norm_to_log(norm, 20.0, 20_000.0);
                    Some(b.hz)
                } else {
                    b.gain_db = norm_to_lin(norm, -24.0, 24.0);
                    Some(b.gain_db)
                }
            } else if param == 8 {
                let hz = norm_to_log(norm, 20.0, 2_000.0);
                *hp_hz = (norm > 0.01).then_some(hz);
                Some(hz)
            } else if param == 9 {
                let hz = norm_to_log(norm, 1_000.0, 20_000.0);
                *lp_hz = (norm < 0.99).then_some(hz);
                Some(hz)
            } else if param == 10 {
                effect.output = out_gain(norm);
                Some(effect.output)
            } else {
                None
            }
        }
        K::Compressor(c) => {
            apply_compressor_param(c, &mut effect.output, param, norm).then_some(norm)
        }
        K::Strip(s) => apply_compressor_param(&mut s.compressor, &mut effect.output, param, norm)
            .then_some(norm),
        K::Limiter(l) => match param {
            0 => {
                l.input_db = norm_to_lin(norm, 0.0, 24.0);
                Some(l.input_db)
            }
            1 => {
                l.ceiling_db = norm_to_lin(norm, -24.0, 0.0);
                Some(l.ceiling_db)
            }
            2 => {
                l.attack_ms = norm_to_log(norm, 0.1, 50.0);
                Some(l.attack_ms)
            }
            3 => {
                l.release_ms = norm_to_log(norm, 1.0, 1000.0);
                Some(l.release_ms)
            }
            4 => {
                effect.output = out_gain(norm);
                Some(effect.output)
            }
            _ => None,
        },
        K::Transient(t) => match param {
            0 => {
                t.attack = norm_to_lin(norm, -1.0, 1.0);
                Some(t.attack)
            }
            1 => {
                t.sustain = norm_to_lin(norm, -1.0, 1.0);
                Some(t.sustain)
            }
            2 => {
                t.gain_db = norm_to_lin(norm, -12.0, 12.0);
                Some(t.gain_db)
            }
            3 => {
                effect.output = out_gain(norm);
                Some(effect.output)
            }
            _ => None,
        },
        K::Reverb(r) => match param {
            0 => {
                r.seconds = norm_to_log(norm, 0.1, 20.0);
                Some(r.seconds)
            }
            1 => {
                r.size = norm;
                Some(r.size)
            }
            2 => {
                r.predelay_ms = norm_to_lin(norm, 0.0, 250.0);
                Some(r.predelay_ms)
            }
            3 => {
                r.damping = norm;
                Some(r.damping)
            }
            4 => {
                r.high_cut_hz = norm_to_log(norm, 500.0, 20_000.0);
                Some(r.high_cut_hz)
            }
            5 => {
                r.stereo = norm;
                Some(r.stereo)
            }
            6 => {
                effect.dry = 1.0 - norm;
                Some(norm)
            }
            7 => {
                effect.output = out_gain(norm);
                Some(effect.output)
            }
            _ => None,
        },
        K::Delay(d) => match param {
            0 => {
                let ms = norm_to_log(norm, 1.0, 2000.0);
                d.time = ir::DelayTime::Ms(ms);
                Some(ms)
            }
            1 => {
                let fb = norm * 0.98;
                d.feedback[0][0] = fb;
                d.feedback[1][1] = fb;
                Some(fb)
            }
            2 => {
                d.damping_hz = norm_to_log(norm, 500.0, 20_000.0);
                Some(d.damping_hz)
            }
            3 => {
                d.low_cut_hz = norm_to_log(norm, 20.0, 2000.0);
                Some(d.low_cut_hz)
            }
            4 => {
                d.depth_ms = norm_to_lin(norm, 0.0, 20.0);
                Some(d.depth_ms)
            }
            5 => {
                effect.dry = 1.0 - norm;
                Some(norm)
            }
            6 => {
                effect.output = out_gain(norm);
                Some(effect.output)
            }
            _ => None,
        },
        K::DualDelay(d) => match param {
            0 => {
                let ms = norm_to_log(norm, 1.0, 2000.0);
                d.time_l = ir::DelayTime::Ms(ms);
                Some(ms)
            }
            1 => {
                let ms = norm_to_log(norm, 1.0, 2000.0);
                d.time_r = ir::DelayTime::Ms(ms);
                Some(ms)
            }
            2 => {
                d.feedback_l = norm * 0.98;
                Some(d.feedback_l)
            }
            3 => {
                d.feedback_r = norm * 0.98;
                Some(d.feedback_r)
            }
            4 => {
                d.cross_feedback = norm * 0.98;
                Some(d.cross_feedback)
            }
            5 => {
                effect.dry = 1.0 - norm;
                Some(norm)
            }
            6 => {
                effect.output = out_gain(norm);
                Some(effect.output)
            }
            _ => None,
        },
        K::Phaser(p) => match param {
            0 => {
                let hz = norm_to_log(norm, 0.05, 16.0);
                p.rate = ir::Rate::Hz(hz);
                Some(hz)
            }
            1 => {
                p.hz = norm_to_log(norm, 40.0, 8000.0);
                Some(p.hz)
            }
            2 => {
                p.spread_hz = norm_to_log(norm, 20.0, 8000.0);
                Some(p.spread_hz)
            }
            3 => {
                p.feedback = norm_to_lin(norm, -0.95, 0.95);
                Some(p.feedback)
            }
            4 => {
                effect.dry = 1.0 - norm;
                Some(norm)
            }
            5 => {
                effect.output = out_gain(norm);
                Some(effect.output)
            }
            _ => None,
        },
        K::Notches(p) => match param {
            0 => {
                let hz = norm_to_log(norm, 0.05, 16.0);
                p.rate = ir::Rate::Hz(hz);
                Some(hz)
            }
            1 => {
                p.hz = norm_to_log(norm, 40.0, 8000.0);
                Some(p.hz)
            }
            2 => {
                p.depth = norm;
                Some(p.depth)
            }
            3 => {
                p.feedback = norm_to_lin(norm, -0.95, 0.95);
                Some(p.feedback)
            }
            4 => {
                p.mix = norm;
                Some(p.mix)
            }
            5 => {
                effect.output = out_gain(norm);
                Some(effect.output)
            }
            _ => None,
        },
        K::Ensemble(e) => match param {
            0 => {
                e.hz = norm_to_log(norm, 0.05, 12.0);
                Some(e.hz)
            }
            1 => {
                e.sweep = norm;
                Some(e.sweep)
            }
            2 => {
                e.feedback = norm_to_lin(norm, -0.9, 0.9);
                Some(e.feedback)
            }
            3 => {
                e.wet = norm;
                Some(e.wet)
            }
            4 => {
                effect.output = out_gain(norm);
                Some(effect.output)
            }
            _ => None,
        },
        K::Overdrive(o) => match param {
            0 => {
                o.drive = norm_to_log(norm, 0.5, 40.0);
                Some(o.drive)
            }
            1 => {
                o.mix = norm;
                Some(o.mix)
            }
            2 => {
                let db = norm_to_lin(norm, -24.0, 12.0);
                o.level = db_to_gain(db);
                Some(db)
            }
            3 => {
                effect.output = out_gain(norm);
                Some(effect.output)
            }
            _ => None,
        },
        K::Clipper(c) => match param {
            0 => {
                c.drive = norm_to_log(norm, 0.5, 40.0);
                Some(c.drive)
            }
            1 => {
                c.tone_hz = norm_to_log(norm, 400.0, 20_000.0);
                Some(c.tone_hz)
            }
            2 => {
                c.saturation = norm;
                Some(c.saturation)
            }
            3 => {
                effect.dry = 1.0 - norm;
                Some(norm)
            }
            4 => {
                effect.output = out_gain(norm);
                Some(effect.output)
            }
            _ => None,
        },
        K::Crush(c) => match param {
            0 => {
                c.rate = norm_to_log(norm, 200.0, 48_000.0);
                Some(c.rate)
            }
            1 => {
                c.bits = norm_to_lin(norm, 1.0, 24.0);
                Some(c.bits)
            }
            2 => {
                c.noise = norm;
                Some(c.noise)
            }
            3 => {
                effect.output = out_gain(norm);
                Some(effect.output)
            }
            _ => None,
        },
        K::RingMod(r) => match param {
            0 => {
                r.hz = norm_to_log(norm, 20.0, 8000.0);
                Some(r.hz)
            }
            1 => {
                r.drive = norm_to_lin(norm, 0.0, 4.0);
                Some(r.drive)
            }
            2 => {
                r.wet = norm;
                Some(r.wet)
            }
            3 => {
                effect.output = out_gain(norm);
                Some(effect.output)
            }
            _ => None,
        },
        K::Stereo { width, pan } => match param {
            0 => {
                *width = norm;
                Some(*width)
            }
            1 => {
                *pan = norm_to_lin(norm, -1.0, 1.0);
                Some(*pan)
            }
            2 => {
                effect.output = out_gain(norm);
                Some(effect.output)
            }
            _ => None,
        },
        K::Gain(g) => (param == 0).then(|| {
            *g = db_to_gain(norm_to_lin(norm, -60.0, 24.0));
            *g
        }),
        K::Formant(f) => match param {
            0 => {
                f.talk = norm;
                Some(f.talk)
            }
            1 => {
                f.sharp = norm;
                Some(f.sharp)
            }
            2 => {
                f.size = norm;
                Some(f.size)
            }
            3 => {
                effect.dry = 1.0 - norm;
                Some(norm)
            }
            4 => {
                effect.output = out_gain(norm);
                Some(effect.output)
            }
            _ => None,
        },
        K::Rotary(r) => match param {
            0 => {
                r.horn_slow_hz = norm_to_lin(norm, 0.2, 4.0);
                Some(r.horn_slow_hz)
            }
            1 => {
                r.horn_fast_hz = norm_to_lin(norm, 2.0, 12.0);
                Some(r.horn_fast_hz)
            }
            2 => {
                r.balance = norm_to_lin(norm, -1.0, 1.0);
                Some(r.balance)
            }
            3 => {
                r.distance = norm;
                Some(r.distance)
            }
            4 => {
                r.mix = norm;
                Some(r.mix)
            }
            _ => None,
        },
        K::Sends(levels) => {
            let s = levels.get_mut(usize::from(param))?;
            *s = db_to_gain(norm_to_lin(norm, -60.0, 12.0));
            Some(*s)
        }
        K::Shaper(s) => match param {
            0 => {
                let v = match &mut s.curve {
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
                };
                Some(v)
            }
            1 => {
                let hz = norm_to_log(norm, 200.0, 20_000.0);
                s.lowpass_hz = (norm < 0.995).then_some(hz);
                Some(hz)
            }
            2 => {
                let hz = norm_to_log(norm, 20.0, 2000.0);
                s.highpass_hz = (norm > 0.005).then_some(hz);
                Some(hz)
            }
            3 => {
                effect.dry = 1.0 - norm;
                Some(norm)
            }
            4 => {
                effect.output = out_gain(norm);
                Some(effect.output)
            }
            _ => None,
        },
        K::ColorSat(c) => match param {
            0 => {
                c.drive = norm;
                Some(c.drive)
            }
            1 => {
                c.bass_db = norm_to_lin(norm, -18.0, 18.0);
                Some(c.bass_db)
            }
            2 => {
                c.mid_db = norm_to_lin(norm, -18.0, 18.0);
                Some(c.mid_db)
            }
            3 => {
                c.treble_db = norm_to_lin(norm, -18.0, 18.0);
                Some(c.treble_db)
            }
            4 => {
                c.lpf_hz = norm_to_log(norm, 500.0, 20_000.0);
                Some(c.lpf_hz)
            }
            5 => {
                c.hpf_hz = norm_to_log(norm, 20.0, 2000.0);
                Some(c.hpf_hz)
            }
            6 => {
                c.mix = norm;
                Some(c.mix)
            }
            7 => {
                effect.output = out_gain(norm);
                Some(effect.output)
            }
            _ => None,
        },
        K::Cabinet(c) => match param {
            0 => {
                c.size = norm_to_lin(norm, -1.0, 1.0);
                Some(c.size)
            }
            1 => {
                c.air = norm;
                Some(c.air)
            }
            2 => {
                c.bass_db = norm_to_lin(norm, -18.0, 18.0);
                Some(c.bass_db)
            }
            3 => {
                c.treble_db = norm_to_lin(norm, -18.0, 18.0);
                Some(c.treble_db)
            }
            4 => {
                effect.dry = 1.0 - norm;
                Some(norm)
            }
            5 => {
                effect.output = out_gain(norm);
                Some(effect.output)
            }
            _ => None,
        },
        K::AmpStack(a) => match param {
            0 => {
                a.preamp_gain = norm;
                Some(a.preamp_gain)
            }
            1 => {
                a.drive = norm;
                Some(a.drive)
            }
            2 => {
                a.bass_db = norm_to_lin(norm, -15.0, 15.0);
                Some(a.bass_db)
            }
            3 => {
                a.mid_db = norm_to_lin(norm, -15.0, 15.0);
                Some(a.mid_db)
            }
            4 => {
                a.treble_db = norm_to_lin(norm, -15.0, 15.0);
                Some(a.treble_db)
            }
            5 => {
                a.presence_db = norm_to_lin(norm, -15.0, 15.0);
                Some(a.presence_db)
            }
            6 => {
                a.master = norm;
                Some(a.master)
            }
            7 => {
                effect.output = out_gain(norm);
                Some(effect.output)
            }
            _ => None,
        },
        K::Superfast100(a) => match param {
            0 => {
                a.gain = norm;
                Some(a.gain)
            }
            1 => {
                a.bass_db = norm_to_lin(norm, -15.0, 15.0);
                Some(a.bass_db)
            }
            2 => {
                a.mid_db = norm_to_lin(norm, -15.0, 15.0);
                Some(a.mid_db)
            }
            3 => {
                a.treble_db = norm_to_lin(norm, -15.0, 15.0);
                Some(a.treble_db)
            }
            4 => {
                a.presence_db = norm_to_lin(norm, -15.0, 15.0);
                Some(a.presence_db)
            }
            5 => {
                a.master = norm;
                Some(a.master)
            }
            6 => {
                a.output_db = norm_to_lin(norm, -24.0, 12.0);
                Some(a.output_db)
            }
            _ => None,
        },
        K::EpPreamps(e) => match param {
            0 => {
                e.drive = norm;
                Some(e.drive)
            }
            1 => {
                e.bass_db = norm_to_lin(norm, -15.0, 15.0);
                Some(e.bass_db)
            }
            2 => {
                e.mid_db = norm_to_lin(norm, -15.0, 15.0);
                Some(e.mid_db)
            }
            3 => {
                e.treble_db = norm_to_lin(norm, -15.0, 15.0);
                Some(e.treble_db)
            }
            4 => {
                let hz = norm_to_log(norm, 0.2, 20.0);
                e.trem_rate = ir::Rate::Hz(hz);
                Some(hz)
            }
            5 => {
                e.trem_depth = norm;
                Some(e.trem_depth)
            }
            6 => {
                e.output_db = norm_to_lin(norm, -24.0, 12.0);
                Some(e.output_db)
            }
            _ => None,
        },
        K::Fuzz(f) => match param {
            0 => {
                f.gain = norm;
                Some(f.gain)
            }
            1 => {
                f.tone = norm;
                Some(f.tone)
            }
            2 => {
                f.bias = norm;
                Some(f.bias)
            }
            3 => {
                f.bass_db = norm_to_lin(norm, -15.0, 15.0);
                Some(f.bass_db)
            }
            4 => {
                f.treble_db = norm_to_lin(norm, -15.0, 15.0);
                Some(f.treble_db)
            }
            5 => {
                f.mix = norm;
                Some(f.mix)
            }
            6 => {
                f.level = norm;
                Some(f.level)
            }
            _ => None,
        },
        K::BigFuzz(f) => match param {
            0 => {
                f.sustain = norm;
                Some(f.sustain)
            }
            1 => {
                f.tone = norm;
                Some(f.tone)
            }
            2 => {
                f.bass_db = norm_to_lin(norm, -15.0, 15.0);
                Some(f.bass_db)
            }
            3 => {
                f.treble_db = norm_to_lin(norm, -15.0, 15.0);
                Some(f.treble_db)
            }
            4 => {
                f.mix = norm;
                Some(f.mix)
            }
            5 => {
                f.level = norm;
                Some(f.level)
            }
            _ => None,
        },
        K::Chainsaw(c) => match param {
            0 => {
                c.drive = norm;
                Some(c.drive)
            }
            1 => {
                c.low = norm;
                Some(c.low)
            }
            2 => {
                c.high = norm;
                Some(c.high)
            }
            3 => {
                c.mix = norm;
                Some(c.mix)
            }
            4 => {
                c.level = norm;
                Some(c.level)
            }
            _ => None,
        },
        K::CombBank(c) => match param {
            0 => {
                let hz = norm_to_log(norm, 0.05, 16.0);
                c.rate = ir::Rate::Hz(hz);
                Some(hz)
            }
            1 => {
                c.depth = norm;
                Some(c.depth)
            }
            2 => {
                c.root_hz = norm_to_log(norm, 40.0, 4000.0);
                Some(c.root_hz)
            }
            3 => {
                c.feedback = norm_to_lin(norm, -0.95, 0.95);
                Some(c.feedback)
            }
            4 => {
                c.damping = norm;
                Some(c.damping)
            }
            5 => {
                c.mix = norm;
                Some(c.mix)
            }
            _ => None,
        },
        K::Wah(w) => match param {
            0 => {
                w.peak_hz = norm_to_log(norm, 200.0, 4500.0);
                Some(w.peak_hz)
            }
            1 => {
                w.peak_q = norm_to_log(norm, 0.5, 16.0);
                Some(w.peak_q)
            }
            2 => {
                w.peak_gain = norm_to_lin(norm, 0.0, 4.0);
                Some(w.peak_gain)
            }
            3 => {
                effect.dry = 1.0 - norm;
                Some(norm)
            }
            4 => {
                effect.output = out_gain(norm);
                Some(effect.output)
            }
            _ => None,
        },
        K::AutoWah(w) => match param {
            0 => {
                w.base_hz = norm_to_log(norm, 100.0, 4000.0);
                Some(w.base_hz)
            }
            1 => {
                w.depth = norm;
                Some(w.depth)
            }
            2 => {
                w.sensitivity = norm;
                Some(w.sensitivity)
            }
            3 => {
                w.resonance = norm_to_lin(norm, 0.05, 0.95);
                Some(w.resonance)
            }
            4 => {
                w.attack_ms = norm_to_log(norm, 1.0, 200.0);
                Some(w.attack_ms)
            }
            5 => {
                w.release_ms = norm_to_log(norm, 10.0, 1000.0);
                Some(w.release_ms)
            }
            6 => {
                w.mix = norm;
                Some(w.mix)
            }
            _ => None,
        },
        K::Gate(g) => match param {
            0 => {
                g.threshold_db = norm_to_lin(norm, -90.0, 0.0);
                Some(g.threshold_db)
            }
            1 => {
                g.range_db = norm_to_lin(norm, -90.0, 0.0);
                Some(g.range_db)
            }
            2 => {
                g.attack_ms = norm_to_log(norm, 0.1, 100.0);
                Some(g.attack_ms)
            }
            3 => {
                g.hold_ms = norm_to_log(norm, 0.1, 500.0);
                Some(g.hold_ms)
            }
            4 => {
                g.release_ms = norm_to_log(norm, 5.0, 2000.0);
                Some(g.release_ms)
            }
            5 => {
                g.mix = norm;
                Some(g.mix)
            }
            _ => None,
        },
        K::Gater(g) => match param {
            0 => {
                let hz = norm_to_log(norm, 0.25, 32.0);
                g.rate = ir::Rate::Hz(hz);
                Some(hz)
            }
            1 => {
                g.shape = norm;
                Some(g.shape)
            }
            2 => {
                g.noise = norm;
                Some(g.noise)
            }
            3 => {
                g.mix = norm;
                Some(g.mix)
            }
            _ => None,
        },
        K::Tremolo(t) => match param {
            0 => {
                let hz = norm_to_log(norm, 0.1, 25.0);
                t.rate = ir::Rate::Hz(hz);
                Some(hz)
            }
            1 => {
                t.depth = norm;
                Some(t.depth)
            }
            2 => {
                t.stereo_phase_deg = norm_to_lin(norm, 0.0, 360.0);
                Some(t.stereo_phase_deg)
            }
            3 => {
                t.smooth = norm;
                Some(t.smooth)
            }
            4 => {
                t.gain = db_to_gain(norm_to_lin(norm, -24.0, 12.0));
                Some(t.gain)
            }
            _ => None,
        },
        K::Scanner(s) => match param {
            0 => {
                s.hz = norm_to_log(norm, 0.1, 20.0);
                Some(s.hz)
            }
            1 => {
                s.blend = norm;
                Some(s.blend)
            }
            2 => {
                s.high = norm;
                Some(s.high)
            }
            3 => {
                s.mix = norm;
                Some(s.mix)
            }
            _ => None,
        },
        K::Shifter(s) => match param {
            0 => {
                let semi = norm_to_lin(norm, -24.0, 24.0);
                let ratio = 2.0f32.powf(semi / 12.0);
                s.speed = [ratio, ratio];
                Some(semi)
            }
            1 => {
                let ms = norm_to_log(norm, 1.0, 1000.0);
                s.time = ir::DelayTime::Ms(ms);
                Some(ms)
            }
            2 => {
                s.feedback = norm * 0.95;
                Some(s.feedback)
            }
            3 => {
                s.cross = norm;
                Some(s.cross)
            }
            4 => {
                effect.dry = 1.0 - norm;
                Some(norm)
            }
            5 => {
                effect.output = out_gain(norm);
                Some(effect.output)
            }
            _ => None,
        },
        K::StereoDetune(d) => match param {
            0 => {
                d.ratio = norm;
                Some(d.ratio)
            }
            1 => {
                d.spread = norm;
                Some(d.spread)
            }
            2 => {
                d.split_hz = norm_to_log(norm, 80.0, 4000.0);
                Some(d.split_hz)
            }
            3 => {
                d.mix = norm;
                Some(d.mix)
            }
            _ => None,
        },
        K::ReverbDelight(r) => match param {
            0 => {
                r.verb_volume = norm;
                r.verb_on = norm > 0.001;
                Some(r.verb_volume)
            }
            1 => {
                r.bass_db = norm_to_lin(norm, -15.0, 15.0);
                Some(r.bass_db)
            }
            2 => {
                r.treble_db = norm_to_lin(norm, -15.0, 15.0);
                Some(r.treble_db)
            }
            3 => {
                let hz = norm_to_log(norm, 0.2, 20.0);
                r.trem_rate = ir::Rate::Hz(hz);
                Some(hz)
            }
            4 => {
                r.trem_depth = norm;
                r.trem_on = norm > 0.001;
                Some(r.trem_depth)
            }
            5 => {
                r.volume = norm;
                Some(r.volume)
            }
            _ => None,
        },
        K::MultibandComp(m) => match param {
            0 => {
                m.low_hz = norm_to_log(norm, 40.0, 1000.0);
                Some(m.low_hz)
            }
            1 => {
                m.high_hz = norm_to_log(norm, 1000.0, 16_000.0);
                Some(m.high_hz)
            }
            2..=4 => {
                let b = m.bands.get_mut(usize::from(param - 2))?;
                b.threshold_db = norm_to_lin(norm, -60.0, 0.0);
                Some(b.threshold_db)
            }
            5..=7 => {
                let b = m.bands.get_mut(usize::from(param - 5))?;
                b.gain_db = norm_to_lin(norm, -18.0, 18.0);
                Some(b.gain_db)
            }
            8 => {
                m.mix = norm;
                Some(m.mix)
            }
            9 => {
                m.output_db = norm_to_lin(norm, -24.0, 12.0);
                Some(m.output_db)
            }
            _ => None,
        },
        K::SurroundPanner(p) => match param {
            0 => {
                p.offset_x = norm_to_lin(norm, -1.0, 1.0);
                Some(p.offset_x)
            }
            1 => {
                p.offset_y = norm_to_lin(norm, -1.0, 1.0);
                Some(p.offset_y)
            }
            2 => {
                p.size = norm;
                Some(p.size)
            }
            3 => {
                p.divergence = norm;
                Some(p.divergence)
            }
            4 => {
                p.gain = db_to_gain(norm_to_lin(norm, -24.0, 12.0));
                Some(p.gain)
            }
            _ => None,
        },
        K::BeatMasher(b) => match param {
            0 => {
                b.length_beats = norm_to_lin(norm, 0.125, 4.0);
                Some(b.length_beats)
            }
            1 => {
                b.rotate = norm;
                Some(b.rotate)
            }
            2 => {
                b.gate = norm;
                Some(b.gate)
            }
            3 => {
                b.mix = norm;
                Some(b.mix)
            }
            _ => None,
        },
        K::BeatSlicer(b) => match param {
            0 => {
                b.buzz = norm;
                Some(b.buzz)
            }
            1 => {
                b.style = (norm * 7.0).round() as u8;
                Some(f32::from(b.style))
            }
            2 => {
                b.mix = norm;
                Some(b.mix)
            }
            _ => None,
        },
        K::ReverseGrain(r) => match param {
            0 => {
                r.speed = norm_to_lin(norm, 0.25, 4.0);
                Some(r.speed)
            }
            1 => {
                r.grain_ms = norm_to_log(norm, 5.0, 500.0);
                Some(r.grain_ms)
            }
            2 => {
                let semi = norm_to_lin(norm, -24.0, 24.0);
                r.pitch_ratio = 2.0f32.powf(semi / 12.0);
                Some(semi)
            }
            3 => {
                r.mix = norm;
                Some(r.mix)
            }
            _ => None,
        },
        K::TransposeStretch(t) => match param {
            0 => {
                t.semitones = norm_to_lin(norm, -24.0, 24.0);
                Some(t.semitones)
            }
            1 => {
                t.amount = norm;
                Some(t.amount)
            }
            2 => {
                t.grain_ms = norm_to_log(norm, 5.0, 500.0);
                Some(t.grain_ms)
            }
            3 => {
                t.mix = norm;
                Some(t.mix)
            }
            _ => None,
        },
        K::SpectralMorph(s) => match param {
            0 => {
                s.morph = norm;
                Some(s.morph)
            }
            1 => {
                s.amount = norm;
                Some(s.amount)
            }
            2 => {
                effect.output = out_gain(norm);
                Some(effect.output)
            }
            _ => None,
        },
        K::Cascade(c) => match param {
            0 => {
                c.hz = norm_to_log(norm, 20.0, 20_000.0);
                Some(c.hz)
            }
            1 => {
                c.gain = db_to_gain(norm_to_lin(norm, -24.0, 24.0));
                Some(c.gain)
            }
            2 => {
                effect.dry = 1.0 - norm;
                Some(norm)
            }
            3 => {
                effect.output = out_gain(norm);
                Some(effect.output)
            }
            _ => None,
        },
        K::Clocked(c) => match param {
            0 => {
                c.cutoff = norm;
                Some(c.cutoff)
            }
            1 => {
                c.resonance = norm;
                Some(c.resonance)
            }
            2 => {
                effect.dry = 1.0 - norm;
                Some(norm)
            }
            3 => {
                effect.output = out_gain(norm);
                Some(effect.output)
            }
            _ => None,
        },
        K::Invert { phase, swap } => match param {
            0 => {
                *phase = norm >= 0.5;
                Some(if *phase { 1.0 } else { 0.0 })
            }
            1 => {
                *swap = norm >= 0.5;
                Some(if *swap { 1.0 } else { 0.0 })
            }
            2 => {
                effect.output = out_gain(norm);
                Some(effect.output)
            }
            _ => None,
        },
        K::Matrix(m) => match param {
            0 => {
                m[0][0] = norm_to_lin(norm, -1.0, 1.0);
                Some(m[0][0])
            }
            1 => {
                m[0][1] = norm_to_lin(norm, -1.0, 1.0);
                Some(m[0][1])
            }
            2 => {
                m[1][0] = norm_to_lin(norm, -1.0, 1.0);
                Some(m[1][0])
            }
            3 => {
                m[1][1] = norm_to_lin(norm, -1.0, 1.0);
                Some(m[1][1])
            }
            4 => {
                effect.output = out_gain(norm);
                Some(effect.output)
            }
            _ => None,
        },
        _ => match param {
            0 => {
                effect.dry = 1.0 - norm;
                Some(norm)
            }
            1 => {
                effect.output = out_gain(norm);
                Some(effect.output)
            }
            _ => None,
        },
    }
}

#[must_use]
pub fn wave_to_code(w: &ir::Wave) -> u8 {
    match w {
        ir::Wave::Sine => 0,
        ir::Wave::Triangle => 1,
        ir::Wave::Saw => 2,
        ir::Wave::Ramp => 3,
        ir::Wave::Square { .. } => 4,
        ir::Wave::Random => 5,
        ir::Wave::Multi { .. } => 6,
        ir::Wave::Chaos { .. } => 7,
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
    if frame.effects.len() == frame.effects.capacity() {
        return;
    }
    let mut entry = EditEffectLive {
        rack,
        slot,
        present: eff.is_some(),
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
            l.wave = code_to_wave(wave);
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
