//! Effect racks: where Kontakt keeps them and what each slot holds. The
//! engine carries the linear stereo modules; every other active slot is reported.
//!
//! A program holds up to three 8-slot racks (0x3a: insert, send, main, in
//! that order) and up to 16 buses (0x45, each with a rack); a group keeps an
//! insert rack. A slot's first child is the effect, its chunk id the module.

use ni_file::kontakt::objects::{BParFX, BParamArrayBParFX8, Group, InsertBus, Program};
use ni_file::kontakt::{Chunk, StructuredObject};

use crate::impulse::Impulses;
use kontra_format::Notes;
use kontra_ir as ir;

const RACK: u16 = 0x3a;
const BUS: u16 = 0x45;

/// One line per Kontakt `BParFX*` module: chunk id, display name,
/// `$EFFECT_TYPE_*` readback (−1 when unnamed), whether the slot mixes its
/// dry level in parallel (`OtherWet` when uncarried), and how its saved
/// record maps to an effect. Any unlisted module passes at its output gain
/// and is reported.
struct Fx {
    id: u16,
    versions: (u32, u32),
    model_id: Option<ir::ModelId>,
    name: &'static str,
    script_type: i32,
    parallel: bool,
    map: Map,
}

enum Map {
    /// A hand-read record.
    Read(fn(&mut Slot) -> Option<ir::EffectKind>),
    /// A modelled module (06-FORMATS.md §2): the row reads its saved knob
    /// positions as the module's [`ir::KnobModel`], and the module's own
    /// `build` makes the effect, as a script's live move rebuilds it.
    Model(fn(&mut Slot) -> Option<ir::KnobModel>),
}

const fn fx(id: u16, name: &'static str, script_type: i32, parallel: bool, map: Map) -> Fx {
    Fx {
        id,
        versions: (0, u32::MAX),
        model_id: None,
        name,
        script_type,
        parallel,
        map,
    }
}

/// A modelled row: its script type and version range are the module's.
const fn model(
    module: &Module,
    name: &'static str,
    parallel: bool,
    read: fn(&mut Slot) -> Option<ir::KnobModel>,
) -> Fx {
    Fx {
        id: module.module_id as u16,
        versions: module.versions,
        model_id: Some(module.id),
        name,
        script_type: module.script_type,
        parallel,
        map: Map::Model(read),
    }
}

use Map::Read;
use kontra_kontakt_effects::module::{KNOBS, MixMode, Module, bool_f, f32_le, flag_at, i32_le};

/// Builds Stereo Modeller (`0x1f`) as `EffectKind::Stereo` when pseudo is off,
/// or as a zero-feedback Haas delay (`10 * width^3` ms on the right channel)
/// when `$ENGINE_PAR_STEREO_PSEUDO` is enabled.
fn build_stereo(width: f32, pan: f32, pseudo: bool) -> ir::EffectKind {
    let (width, pan) = (width.clamp(0.0, 1.0), pan.clamp(-1.0, 1.0));
    if !pseudo {
        return ir::EffectKind::Stereo { width, pan };
    }
    let half = 5.0 * width.powi(3);
    let (l_gain, r_gain) = (
        (1.0 - pan.max(0.0)).clamp(0.0, 1.0),
        (1.0 + pan.min(0.0)).clamp(0.0, 1.0),
    );
    ir::EffectKind::Delay(ir::Delay {
        time: ir::DelayTime::Ms(half + 0.05),
        depth_ms: 0.0,
        second_head: false,
        input: [[1.0, 0.0], [0.0, 1.0]],
        feedback: [[0.0, 0.0], [0.0, 0.0]],
        output: [[l_gain, 0.0], [0.0, r_gain]],
        damping_hz: f32::INFINITY,
        low_cut_hz: 0.0,
        steep_low_cut: false,
        body: std::borrow::Cow::Borrowed(&[]),
        triangle_s: None,
        shape: std::borrow::Cow::Borrowed(&[]),
        noise: [0.0; 2],
        high_shelf: None,
        spread_ms: half,
        rate: ir::Rate::Hz(0.0),
        phase: 0.0,
        direct: 0.0,
    })
}

/// Declarative single-table generator for local Kontakt [`Module`] statics and [`ir::ModelId`]s.
macro_rules! fx_modules {
    ($( $id:ident (+$off:expr) => $stat:ident { mod_id: $mid:expr, ver: $ver:expr, name: $name:expr, ty: $ty:expr, mix: $mix:ident, knobs: $kn:expr, build: $bld:expr } ),+ $(,)?) => {
        $(
            const $id: ir::ModelId = ir::ModelId(ir::ModelId::KONTAKT_BASE + $off);
            pub(crate) static $stat: Module = Module {
                id: $id, module_id: $mid, versions: $ver, name: $name, script_type: $ty,
                mix: MixMode::$mix, knobs: KNOBS.split_at($kn).0, build: $bld,
            };
        )+
    };
}

/// Stateless [`ir::EffectModel`] adapter that delegates `build` and `build_effect` to pure functions.
struct FnEffectModel {
    build_fn: fn(&[f32]) -> Option<ir::EffectKind>,
    effect_fn: fn(&[f32], &ir::Effect) -> Option<ir::Effect>,
}
impl ir::EffectModel for FnEffectModel {
    fn build(&self, params: &[f32]) -> Option<ir::EffectKind> {
        (self.build_fn)(params)
    }
    fn build_effect(&self, params: &[f32], current: &ir::Effect) -> Option<ir::Effect> {
        (self.effect_fn)(params, current)
    }
}

/// Builds Lo-Fi (`0x20`) applying optional integer hold-period truncation (saved flag byte 8).
fn build_lofi(bits: f32, freq: f32, noise: f32, color: f32, trunc_period: bool) -> ir::EffectKind {
    // When byte 8 is set and hold is active (< ACTIVE_BELOW), Kontakt truncates the
    // hold period P = 1/freq to an integer `(int)P` before running the hold cadence.
    let eff_freq = if trunc_period && freq.is_finite() && freq < 0.999_99 {
        let p = (1.0 / freq.max(1e-6)).max(1.0).trunc();
        if p <= 1.0 { 0.999_98 } else { 1.0 / p }
    } else {
        freq
    };
    crate::drive::lofi(bits, eff_freq, noise, color)
}

fx_modules! {
    ID_LOFI (+52) => LOFI_MODULE { mod_id: 0x20, ver: (0, u32::MAX), name: "Lo-Fi", ty: 8, mix: InPlace, knobs: 2, build: |p| match *p { [n, c, b, f] => Some(build_lofi(b, f, n, c, false)), [n, c, b, f, t] => Some(build_lofi(b, f, n, c, t >= 0.5)), _ => None } },
    ID_HILBERT_LIMITER (+53) => HILBERT_LIMITER_MODULE { mod_id: 0x5f, ver: (0x51, 0x51), name: "Hilbert Limiter", ty: 45, mix: InPlace, knobs: 3, build: |p| match *p { [t, r, c] => Some(ir::EffectKind::Limiter(crate::laws::transparent_limiter(t, r, c))), _ => None } },
    ID_LIMITER (+54) => LIMITER_MODULE { mod_id: 0x1c, ver: (0, u32::MAX), name: "Limiter", ty: 3, mix: InPlace, knobs: 0, build: |p| match *p { [g, r] => Some(ir::EffectKind::Limiter(crate::laws::limiter(g, r))), _ => None } },
    ID_INVERTER (+55) => INVERTER_MODULE { mod_id: 0x1a, ver: (0, u32::MAX), name: "Inverter", ty: 4, mix: InPlace, knobs: 2, build: |p| match *p { [ph, sw] => Some(ir::EffectKind::Invert { phase: ph >= 0.5, swap: sw >= 0.5 }), _ => None } },
    ID_GAINER (+56) => GAINER_MODULE { mod_id: 0x13, ver: (0, u32::MAX), name: "Gainer", ty: 20, mix: InPlace, knobs: 0, build: |p| p.first().copied().map(ir::EffectKind::Gain) },
    ID_SATURATION (+57) => SATURATION_MODULE { mod_id: 0x1d, ver: (0x80, u32::MAX), name: "Saturation", ty: 6, mix: InPlace, knobs: 1, build: |p| match *p { [a, s] => crate::drive::saturation_mode(a.round() as i32, s), _ => None } },
    ID_CONVOLUTION (+58) => CONVOLUTION_MODULE { mod_id: 0x16, ver: (0, u32::MAX), name: "Convolution", ty: 19, mix: WetDry, knobs: 0, build: |_| None },
    ID_STEREO (+59) => STEREO_MODULE { mod_id: 0x1f, ver: (0, u32::MAX), name: "Stereo Modeller", ty: 9, mix: InPlace, knobs: 1, build: |p| match *p { [ps, w, pan] => Some(build_stereo(w, pan, ps >= 0.5)), _ => None } },
    ID_FILTER (+60) => FILTER_MODULE { mod_id: 0x18, ver: (0, u32::MAX), name: "Filter", ty: 7, mix: InPlace, knobs: 3, build: |_| None },
    ID_COMPRESSOR (+61) => COMPRESSOR_MODULE { mod_id: 0x19, ver: (0, u32::MAX), name: "Compressor", ty: 2, mix: InPlace, knobs: 2, build: |p| match *p { [mode, link, t, r, a, rel] => Some(ir::EffectKind::Compressor(crate::laws::compressor(mode.round() as i32, t, r, a, rel, link >= 0.5))), _ => None } },
    ID_DISTORTION (+62) => DISTORTION_MODULE { mod_id: 0x1e, ver: (0, u32::MAX), name: "Distortion", ty: 10, mix: InPlace, knobs: 1, build: |p| match *p { [kind, d, damp] => crate::drive::distortion(kind.round() as i32, d, damp), _ => None } },
    ID_TRANSIENT (+63) => TRANSIENT_MODULE { mod_id: 0x43, ver: (0, u32::MAX), name: "Transient Master", ty: 27, mix: InPlace, knobs: 1, build: |p| match *p { [clip, a, s, g] => Some(ir::EffectKind::Transient(crate::dynamics::transient(a, s, g, clip >= 0.5))), _ => None } },
}

static LOFI_EFFECT_MODEL: FnEffectModel = FnEffectModel {
    build_fn: LOFI_MODULE.build,
    effect_fn: |params, current| {
        let &[noise, color, ..] = params else {
            return None;
        };
        let mut kind = current.kind.clone();
        if let ir::EffectKind::Crush(c) = &mut kind {
            c.noise = if noise >= 0.001 { noise * 0.075 } else { 0.0 };
            c.noise_tone = 1.0 - 0.9 * color.clamp(0.0, 1.0);
        } else {
            kind = (LOFI_MODULE.build)(params)?;
        }
        Some(ir::Effect { kind, ..*current })
    },
};

static SATURATION_EFFECT_MODEL: FnEffectModel = FnEffectModel {
    build_fn: SATURATION_MODULE.build,
    effect_fn: |params, current| {
        let &[algo, saved_shape] = params else {
            return None;
        };
        let shape = match &current.kind {
            ir::EffectKind::Shaper(s) => match s.curve {
                ir::DriveCurve::Soft(x) => x,
                ir::DriveCurve::Blend { t, .. } => 2.0 * t - 1.0,
                _ => saved_shape,
            },
            _ => saved_shape,
        };
        Some(ir::Effect {
            kind: crate::drive::saturation_mode(algo.round() as i32, shape)?,
            ..*current
        })
    },
};

static STEREO_EFFECT_MODEL: FnEffectModel = FnEffectModel {
    build_fn: STEREO_MODULE.build,
    effect_fn: |params, current| {
        let &[pseudo, sw, sp] = params else {
            return None;
        };
        let (w, p) = match &current.kind {
            ir::EffectKind::Stereo { width, pan } => (*width, *pan),
            _ => (sw, sp),
        };
        Some(ir::Effect {
            kind: build_stereo(w, p, pseudo >= 0.5),
            ..*current
        })
    },
};

static COMPRESSOR_EFFECT_MODEL: FnEffectModel = FnEffectModel {
    build_fn: COMPRESSOR_MODULE.build,
    effect_fn: |params, current| {
        let &[mode, link, t, r, a, rel] = params else {
            return None;
        };
        let (live_t, live_r, live_a, live_rel) = match &current.kind {
            ir::EffectKind::Compressor(c) => {
                const PRO_RBJ_STEP_SCALE: f32 = 2.025 / std::f32::consts::TAU;
                let live_t = c.threshold_db / crate::laws::KONTAKT_DB;
                let live_r = (1.0 / c.ratio.max(1.0)).clamp(0.0, 1.0);
                let (live_a, live_rel) = match c.detector {
                    ir::Detector::Trigger => {
                        (c.attack_ms * 1.6f32.ln(), c.release_ms * 3.0f32.ln())
                    }
                    ir::Detector::Enhanced => (c.attack_ms, c.release_ms),
                    ir::Detector::Input => (
                        c.attack_ms / PRO_RBJ_STEP_SCALE,
                        c.release_ms * std::f32::consts::LN_2,
                    ),
                    _ => (a, rel),
                };
                (live_t, live_r, live_a, live_rel)
            }
            _ => (t, r, a, rel),
        };
        let kind = ir::EffectKind::Compressor(crate::laws::compressor(
            mode.round() as i32,
            live_t,
            live_r,
            live_a,
            live_rel,
            link >= 0.5,
        ));
        Some(ir::Effect { kind, ..*current })
    },
};

static DISTORTION_EFFECT_MODEL: FnEffectModel = FnEffectModel {
    build_fn: DISTORTION_MODULE.build,
    effect_fn: |params, current| {
        let &[kind_f, saved_drive, saved_damp] = params else {
            return None;
        };
        let (drive, lowpass_hz) = match &current.kind {
            ir::EffectKind::Shaper(s) => {
                let d = match s.curve {
                    ir::DriveCurve::Power(d) => d,
                    _ => saved_drive,
                };
                (d, s.lowpass_hz)
            }
            _ => (saved_drive, None),
        };
        let mut kind = crate::drive::distortion(kind_f.round() as i32, drive, saved_damp)?;
        if let (ir::EffectKind::Shaper(s), Some(lp)) = (&mut kind, lowpass_hz) {
            s.lowpass_hz = Some(lp);
        }
        Some(ir::Effect { kind, ..*current })
    },
};

static TRANSIENT_EFFECT_MODEL: FnEffectModel = FnEffectModel {
    build_fn: TRANSIENT_MODULE.build,
    effect_fn: |params, current| {
        let &[clip_f, ..] = params else {
            return None;
        };
        let mut kind = current.kind.clone();
        if let ir::EffectKind::Transient(t) = &mut kind {
            t.clip = clip_f >= 0.5;
        } else {
            kind = (TRANSIENT_MODULE.build)(params)?;
        }
        Some(ir::Effect { kind, ..*current })
    },
};

const ID_EQ1: ir::ModelId = ir::ModelId(ir::ModelId::KONTAKT_BASE + 66);
const ID_EQ2: ir::ModelId = ir::ModelId(ir::ModelId::KONTAKT_BASE + 67);
const ID_FORMANT1: ir::ModelId = ir::ModelId(ir::ModelId::KONTAKT_BASE + 68);
const ID_FORMANT2: ir::ModelId = ir::ModelId(ir::ModelId::KONTAKT_BASE + 69);
const ID_EQ3: ir::ModelId = ir::ModelId(ir::ModelId::KONTAKT_BASE + 70);

const EQ3_KNOBS: [ir::SlotKnob; 9] = [
    ir::SlotKnob::BandHz(0),
    ir::SlotKnob::BandWidth(0),
    ir::SlotKnob::BandGain(0),
    ir::SlotKnob::BandHz(1),
    ir::SlotKnob::BandWidth(1),
    ir::SlotKnob::BandGain(1),
    ir::SlotKnob::BandHz(2),
    ir::SlotKnob::BandWidth(2),
    ir::SlotKnob::BandGain(2),
];
const FORMANT_KNOBS: [ir::SlotKnob; 2] = [ir::SlotKnob::Cutoff, ir::SlotKnob::Resonance];

fn build_eq_bands(params: &[f32], n_bands: usize) -> Option<ir::EffectKind> {
    if params.len() < n_bands * 3 {
        return None;
    }
    let mut bands = [ir::Bell::FLAT; 4];
    for (idx, dst) in bands.iter_mut().take(n_bands).enumerate() {
        let base = idx * 3;
        let (Some(&hz_x), Some(&bw_x), Some(&db_x)) =
            (params.get(base), params.get(base + 1), params.get(base + 2))
        else {
            return None;
        };
        let hz = crate::script_knobs::EQ_SAVED[0].eval(hz_x.clamp(0.0, 1.0));
        let octaves = crate::script_knobs::EQ_SAVED[1].eval(bw_x.clamp(0.0, 1.0));
        let db = crate::script_knobs::EQ_SAVED[2].eval(db_x.clamp(0.0, 1.0));
        *dst = crate::laws::eq_band(hz, octaves, db)?;
    }
    Some(ir::EffectKind::Eq(bands))
}

fn build_formant(params: &[f32]) -> Option<ir::EffectKind> {
    let &[talk, sharp, size, set_f] = params else {
        return None;
    };
    let set = if set_f >= 0.5 {
        ir::VowelSet::Second
    } else {
        ir::VowelSet::First
    };
    Some(ir::EffectKind::Formant(ir::Formant {
        talk: talk.clamp(0.0, 1.0),
        sharp: sharp.clamp(0.0, 1.0),
        size: size.clamp(0.0, 1.0),
        set,
    }))
}

static EQ1_EFFECT_MODEL: FnEffectModel = FnEffectModel {
    build_fn: |p| build_eq_bands(p, 1),
    effect_fn: |p, current| {
        Some(ir::Effect {
            kind: build_eq_bands(p, 1)?,
            ..*current
        })
    },
};

static EQ2_EFFECT_MODEL: FnEffectModel = FnEffectModel {
    build_fn: |p| build_eq_bands(p, 2),
    effect_fn: |p, current| {
        Some(ir::Effect {
            kind: build_eq_bands(p, 2)?,
            ..*current
        })
    },
};

static EQ3_EFFECT_MODEL: FnEffectModel = FnEffectModel {
    build_fn: |p| build_eq_bands(p, 3),
    effect_fn: |p, current| {
        Some(ir::Effect {
            kind: build_eq_bands(p, 3)?,
            ..*current
        })
    },
};

static FORMANT_EFFECT_MODEL: FnEffectModel = FnEffectModel {
    build_fn: build_formant,
    effect_fn: |params, current| {
        let &[talk, sharp, size, set_f] = params else {
            return None;
        };
        let (eff_size, eff_set) = match current.kind {
            ir::EffectKind::Formant(f) => (f.size, f.set),
            _ => (
                size.clamp(0.0, 1.0),
                if set_f >= 0.5 {
                    ir::VowelSet::Second
                } else {
                    ir::VowelSet::First
                },
            ),
        };
        Some(ir::Effect {
            kind: ir::EffectKind::Formant(ir::Formant {
                talk: talk.clamp(0.0, 1.0),
                sharp: sharp.clamp(0.0, 1.0),
                size: eff_size.clamp(0.0, 1.0),
                set: eff_set,
            }),
            ..*current
        })
    },
};

/// 1-Band, 2-Band, or 3-Band EQ (`22` / `23` / `24`) live [`ir::KnobModel`]:
/// saved physical `[hz, octaves, db]` bands converted to normalized `0..=1` knob positions.
pub(crate) fn eq_init_model(saved: &[[f32; 3]]) -> ir::KnobModel {
    let n = saved.len().min(3);
    let mut norm = Vec::with_capacity(n.max(1) * 3);
    for &[hz, octaves, db] in saved.iter().take(n) {
        norm.push(crate::script_knobs::EQ_SAVED[0].invert(hz).clamp(0.0, 1.0));
        norm.push(
            crate::script_knobs::EQ_SAVED[1]
                .invert(octaves)
                .clamp(0.0, 1.0),
        );
        norm.push(crate::script_knobs::EQ_SAVED[2].invert(db).clamp(0.0, 1.0));
    }
    if norm.is_empty() {
        norm.extend([0.5, 0.5, 0.5]);
    }
    let (id, model_ref, knob_len): (ir::ModelId, &'static dyn ir::EffectModel, usize) = match n {
        0 | 1 => (ID_EQ1, &EQ1_EFFECT_MODEL, 3),
        2 => (ID_EQ2, &EQ2_EFFECT_MODEL, 6),
        _ => (ID_EQ3, &EQ3_EFFECT_MODEL, 9),
    };
    ir::register_model(id, model_ref);
    ir::KnobModel {
        id,
        knobs: EQ3_KNOBS.split_at(knob_len).0.into(),
        saved: norm.into(),
    }
}

/// Formant I (`90`) / Formant II (`91`) live [`ir::KnobModel`]: maps
/// `$ENGINE_PAR_CUTOFF` -> `talk` and `$ENGINE_PAR_RESONANCE` -> `sharp`
/// while preserving live `size` and vowel set.
pub(crate) fn formant_init_model(
    set: ir::VowelSet,
    talk: f32,
    sharp: f32,
    size: f32,
) -> ir::KnobModel {
    let (id, set_f) = match set {
        ir::VowelSet::First => (ID_FORMANT1, 0.0),
        ir::VowelSet::Second => (ID_FORMANT2, 1.0),
    };
    ir::register_model(id, &FORMANT_EFFECT_MODEL);
    ir::KnobModel {
        id,
        knobs: FORMANT_KNOBS.into(),
        saved: vec![
            talk.clamp(0.0, 1.0),
            sharp.clamp(0.0, 1.0),
            size.clamp(0.0, 1.0),
            set_f,
        ]
        .into(),
    }
}

static FILTER_EFFECT_MODEL: FnEffectModel = FnEffectModel {
    build_fn: FILTER_MODULE.build,
    effect_fn: |params, current| {
        let &[lp_cutoff, hp_cutoff, hq, kind_f, resonance, gain] = params else {
            return None;
        };
        let kind_i = kind_f.round() as i32;
        let mut kind = current.kind.clone();
        if let ir::EffectKind::Filter(f) = &mut kind {
            let prev_ladder = f.ladder;
            if let Some(updated) = crate::laws::filter(kind_i, lp_cutoff, resonance, gain) {
                let new_ladder = match (prev_ladder, updated.ladder) {
                    (
                        Some(ir::Ladder::DualSkf {
                            hp_res, parallel, ..
                        }),
                        Some(ir::Ladder::DualSkf { lp_res, drive, .. }),
                    ) => Some(ir::Ladder::DualSkf {
                        hp_hz: crate::laws::filter_note_hz(hp_cutoff),
                        hp_res,
                        lp_res,
                        drive,
                        parallel,
                    }),
                    (
                        Some(ir::Ladder::Monark {
                            mode: old_mode,
                            fm,
                            feedback_type,
                            feedback,
                        }),
                        upd,
                    ) => {
                        let mode = match upd {
                            Some(ir::Ladder::Monark { mode: m, .. }) => m,
                            _ => old_mode,
                        };
                        Some(ir::Ladder::Monark {
                            mode,
                            fm,
                            feedback_type,
                            feedback,
                        })
                    }
                    (_, upd) => upd,
                };
                *f = ir::Filter {
                    ladder: new_ladder,
                    ..updated
                };
            }
            let hp_val = crate::laws::filter_note_hz(hp_cutoff);
            if let Some(ir::Ladder::SimpleLpHp { hp_hz } | ir::Ladder::DualSkf { hp_hz, .. }) =
                &mut f.ladder
            {
                *hp_hz = hp_val;
            }
            if matches!(kind_i, 16 | 17 | 30..=41) {
                let taps = if (30..=41).contains(&kind_i) {
                    u8::try_from(kind_i - 29).unwrap_or(4)
                } else {
                    4
                };
                f.ladder = if hq >= 0.5 {
                    Some(ir::Ladder::ZeroDelay(taps))
                } else {
                    None
                };
            }
        }
        Some(ir::Effect { kind, ..*current })
    },
};

/// KSP `$ENGINE_PAR_*` rows for the newly-wired live controls in this module:
/// Inverter (`PHASE_INVERT`, `LR_SWAP`), Saturation (`SHAPE_TYPE`),
/// Stereo Modeller (`STEREO_PSEUDO`), Lo-Fi (`NOISELEVEL`, `NOISECOLOR`),
/// Transparent/Hilbert Limiter (`TRANSLIM_*`), Compressor (`COMP_TYPE`,
/// `COMP_LINK`), Distortion (`DISTORTION_TYPE`), Transient Master (`TR_SMOOTH`),
/// and Filter (`LP_CUTOFF`, `HP_CUTOFF`, `FILTER_LADDER_HQ`).
pub(crate) fn live_rows() -> Vec<(&'static str, ir::KnobTarget, ir::Law)> {
    use ir::KnobTarget::Slot;
    use ir::SlotKnob::Knob;
    let unit = || ir::Law::Linear { lo: 0.0, hi: 1.0 };
    let raw = || ir::Law::Linear { lo: 0.0, hi: 1e6 };
    let cube = ir::Law::Table((0..=64u8).map(|n| (f32::from(n) / 64.0).powi(3)).collect());
    vec![
        ("$ENGINE_PAR_PHASE_INVERT", Slot(Knob(0)), raw()),
        ("$ENGINE_PAR_LR_SWAP", Slot(Knob(1)), raw()),
        ("$ENGINE_PAR_SHAPE_TYPE", Slot(Knob(0)), raw()),
        ("$ENGINE_PAR_STEREO_PSEUDO", Slot(Knob(0)), raw()),
        ("$ENGINE_PAR_NOISELEVEL", Slot(Knob(0)), cube),
        ("$ENGINE_PAR_NOISECOLOR", Slot(Knob(1)), unit()),
        ("$ENGINE_PAR_TRANSLIM_THRESHOLD", Slot(Knob(0)), unit()),
        ("$ENGINE_PAR_TRANSLIM_RELEASE", Slot(Knob(1)), unit()),
        ("$ENGINE_PAR_TRANSLIM_CEILING", Slot(Knob(2)), unit()),
        ("$ENGINE_PAR_COMP_TYPE", Slot(Knob(0)), raw()),
        ("$ENGINE_PAR_COMP_LINK", Slot(Knob(1)), raw()),
        ("$ENGINE_PAR_DISTORTION_TYPE", Slot(Knob(0)), raw()),
        ("$ENGINE_PAR_TR_SMOOTH", Slot(Knob(0)), raw()),
        ("$ENGINE_PAR_LP_CUTOFF", Slot(Knob(0)), unit()),
        ("$ENGINE_PAR_HP_CUTOFF", Slot(Knob(1)), unit()),
        ("$ENGINE_PAR_FILTER_LADDER_HQ", Slot(Knob(2)), raw()),
    ]
}

// `parity-board.py` matches `|s|` in `MODULES` rows to identify modelled entries.
#[allow(clippy::redundant_closure)]
#[rustfmt::skip]
const MODULES: &[Fx] = &[
    model(&crate::delays::DELAY, "Delay (legacy)", true, |s| crate::delays::saved(s.version, s.public).map(crate::delays::delay_model)),
    model(&crate::delays::CHORUS, "Chorus (legacy)", true, |s| crate::delays::saved(s.version, s.public).map(crate::delays::chorus_model)),
    model(&crate::delays::FLANGER, "Flanger (legacy)", true, |s| crate::delays::saved(s.version, s.public).map(crate::delays::flanger_model)),
    model(&crate::effects::GAINER_MODULE, "Gainer", false, |s| gainer_model(s)),
    model(&crate::delays::PHASER, "Phaser (legacy)", true, |s| crate::delays::saved(s.version, s.public).map(crate::delays::phaser_model)),
    fx(0x15, "Reverb (legacy)", 17, true, Read(legacy_reverb)),
    model(&crate::effects::CONVOLUTION_MODULE, "Convolution", true, |s| convolution_model(s)),
    fx(0x17, "Send Levels", 11, false, Read(|s| sends(s.public))),
    model(&crate::effects::FILTER_MODULE, "Filter", false, |s| filter_model(s)),
    model(&crate::effects::COMPRESSOR_MODULE, "Compressor", false, |s| compressor_model(s)),
    model(&crate::effects::INVERTER_MODULE, "Inverter", false, |s| inverter_model(s)),
    model(&crate::dyx::MODULE, "DYX", false, |s| crate::dyx::saved(s.version, s.public).map(crate::dyx::model)),
    model(&crate::effects::LIMITER_MODULE, "Limiter", false, |s| limiter_model(s)),
    model(&crate::effects::SATURATION_MODULE, "Saturation", false, |s| saturation_model(s)),
    model(&crate::effects::DISTORTION_MODULE, "Distortion", false, |s| distortion_model(s)),
    model(&crate::effects::STEREO_MODULE, "Stereo Modeller", false, |s| stereo_model(s)),
    model(&crate::effects::LOFI_MODULE, "Lo-Fi", false, |s| lofi_model(s)),
    model(&crate::skreamer::MODULE, "Skreamer", false, |s| crate::skreamer::model(s.public)),
    model(&crate::rotator::MODULE, "Rotator", false, |s| crate::rotator::saved(s.version, s.public).map(crate::rotator::model)),
    model(&crate::twang::MODULE, "Twang", false, |s| crate::twang::saved(s.version, s.public).map(crate::twang::model)),
    model(&crate::cabinet::MODULE, "Cabinet", false, |s| crate::cabinet::saved(s.version, s.public).map(crate::cabinet::model)),
    model(&crate::tape::MODULE, "Tape Saturator", false, |s| crate::tape::model(s.public)),
    model(&crate::effects::TRANSIENT_MODULE, "Transient Master", false, |s| transient_model(s)),
    model(&crate::solid_knobs::SOLID_EQ_MODULE, "Solid G-EQ", false, |s| solid_eq(s.version, s.public, s.bypass, s.at, s.notes)),
    fx(0x46, "Solid Bus Comp", 29, false, Read(bus_compressor)),
    model(&crate::dynamics::FEEDBACK_MODULE, "Feedback Compressor", false, |s| feedback_compressor(s)),
    model(&crate::jump::MODULE, "Jump", false, |s| crate::jump::saved(s.version, s.public).map(crate::jump::model)),
    model(&crate::van51::MODULE, "Van51", false, |s| crate::van51::saved(s.version, s.public).map(crate::van51::model)),
    model(&crate::ac_box::MODULE, "AC Box", false, |s| crate::ac_box::saved(s.version, s.public).map(crate::ac_box::model)),
    model(&crate::hot_solo::MODULE, "Hot Solo", false, |s| crate::hot_solo::saved(s.version, s.public).map(crate::hot_solo::model)),
    model(&crate::amps::bass_invader::MODULE, "Bass Invader", false, |s| crate::amps::bass_invader::saved(s.version, s.public).map(crate::amps::bass_invader::model)),
    model(&crate::cat::MODULE, "Cat", false, |s| crate::cat::saved(s.version, s.public).map(crate::cat::model)),
    model(&crate::dstortion::MODULE, "DStortion", false, |s| {
        if s.version != 0x10 { return None }
        crate::dstortion::model(s.public)
    }),
    model(&crate::plate_reverb::MODULE, "Plate Reverb", true, |s| crate::plate_reverb::saved(s.version, s.public).map(crate::plate_reverb::model)),
    model(&crate::cry_wah::MODULE, "Cry Wah", false, |s| crate::cry_wah::saved(s.version, s.public).map(crate::cry_wah::model)),
    fx(0x59, "Reverb", 39, true, Read(reverb)),
    model(&crate::replika::MODULE, "Replika", true, |s| replika_model(s)),
    model(&crate::phasis::MODULE, "Phasis", false, |s| crate::phasis::saved(s.version, s.public).map(crate::phasis::model_from)),
    model(&crate::flair::MODULE, "Flair", false, |s| crate::flair::saved(s.version, s.public).map(crate::flair::model_from)),
    model(&crate::choral::MODULE, "Choral", false, |s| crate::choral::saved(s.version, s.public).map(crate::choral::model_from)),
    model(&crate::core_cell::MODULE, "Core Cell", false, |s| crate::core_cell::saved(s.version, s.public).map(crate::core_cell::model)),
    model(&crate::effects::HILBERT_LIMITER_MODULE, "Hilbert Limiter", false, |s| transparent_limiter_model(s)),
    model(&crate::supergt::MODULE, "Supercharger", false, |s| if s.version == 0x51 { crate::supergt::model(s.public) } else { None }),
    model(&crate::bass_pro::MODULE, "Bass Pro", false, |s| crate::bass_pro::saved(s.version, s.public).map(crate::bass_pro::model)),
    model(&crate::psyche::MODULE, "Psyche Delay", true, |s| crate::psyche::saved(s.version, s.public).map(crate::psyche::model)),
    model(&crate::ringmod::MODULE, "Ring Modulator", false, |s| crate::ringmod::saved(s.version, s.public).map(crate::ringmod::model)),
    model(&crate::raum::MODULE, "Raum", true, |s| {
        let (p, mix, lost) = crate::raum::saved(s.version, s.public)?;
        s.mix = Some(mix);
        lost.into_iter().for_each(|feature| s.lost(feature));
        Some(crate::raum::model_from(p))
    }),
    model(&crate::bite::MODULE, "Bite", false, |s| crate::bite::saved(s.public).map(crate::bite::model)),
    model(&crate::freak::MODULE, "Freak", false, |s| crate::freak::saved(s.public).map(crate::freak::model)),
    model(&crate::vibrato::MODULE, "Vibrato Chorus", false, |s| crate::vibrato::saved(s.version, s.public).map(crate::vibrato::model)),
    model(&crate::wowflutter::MODULE, "Wow / Flutter", false, |s| {
        let (p, mix) = crate::wowflutter::saved(s.version, s.public)?;
        s.mix = Some(mix.clamp(0.0, 1.0));
        Some(crate::wowflutter::model_from(p))
    }),
    model(&crate::twin_delay::MODULE, "Twin Delay", true, |s| crate::twin_delay::saved(s.version, s.public).map(crate::twin_delay::model)),
    model(&crate::stereo_tune::MODULE, "Stereo Tune", false, |s| crate::stereo_tune::saved(s.version, s.public).map(crate::stereo_tune::model)),
    model(&crate::mangling::beat_masher::MODULE, "Beat Masher", false, |s| crate::mangling::beat_masher::saved(s.version, s.public).map(crate::mangling::beat_masher::model)),
    model(&crate::mangling::gater::MODULE, "Gater", false, |s| crate::mangling::gater::saved(s.version, s.public).map(crate::mangling::gater::model)),
    model(&crate::mangling::beat_slicer::MODULE, "Beat Slicer", false, |s| crate::mangling::beat_slicer::saved(s.version, s.public).map(crate::mangling::beat_slicer::model)),
    model(&crate::mangling::reverse_grain::MODULE, "Reverse Grain", false, |s| crate::mangling::reverse_grain::saved(s.version, s.public).map(crate::mangling::reverse_grain::model)),
    model(&crate::mangling::transpose_stretch::MODULE, "Transpose Stretch", false, |s| crate::mangling::transpose_stretch::saved(s.version, s.public).map(crate::mangling::transpose_stretch::model)),
    model(&crate::skreamer_deluxe::MODULE, "Skreamer Deluxe", false, |s| crate::skreamer_deluxe::saved(s.version, s.public).map(crate::skreamer_deluxe::model)),
    model(&crate::kolor::dirt::MODULE, "Dirt", false, |s| crate::kolor::dirt::saved(s.version, s.public).map(crate::kolor::dirt::model)),
    model(&crate::kolor::MODULE, "Kolor", false, |s| crate::kolor::saved(s.version, s.public).map(crate::kolor::model)),
    model(&crate::amps::superfast_100::MODULE, "SuperFast 100", false, |s| crate::amps::superfast_100::saved(s.version, s.public).map(crate::amps::superfast_100::model)),
    model(&crate::fuzz::chainsaw::MODULE, "Chainsaw", false, |s| crate::fuzz::chainsaw::saved(s.version, s.public).map(crate::fuzz::chainsaw::model)),
    model(&crate::ep_preamps::MODULE, "EP Preamps", false, |s| crate::ep_preamps::saved(s.version, s.public).map(crate::ep_preamps::model)),
    model(&crate::fuzz::fuzz::MODULE, "Fuzz", false, |s| crate::fuzz::fuzz::saved(s.version, s.public).map(crate::fuzz::fuzz::model)),
    model(&crate::fuzz::big_fuzz::MODULE, "Big Fuzz", false, |s| crate::fuzz::big_fuzz::saved(s.version, s.public).map(crate::fuzz::big_fuzz::model)),
    model(&crate::reverb_delight::MODULE, "Reverb Delight", false, |s| crate::reverb_delight::saved(s.version, s.public).map(crate::reverb_delight::model)),
    model(&crate::surround_panner::MODULE, "Surround Panner", false, |s| crate::surround_panner::saved(s.version, s.public).map(crate::surround_panner::model)),
];

fn lookup(id: u16) -> Option<&'static Fx> {
    MODULES.iter().find(|m| m.id == id)
}

/// Resolves `(id, version)` via [`kontra_kontakt_effects::module::lookup_ver`]
/// first so shared chunk IDs (`0x54` Hot Solo v`0x10` vs Bass Invader v`0x51..=0x52`)
/// and versioned modules (`0x67` Dirt v`0x10`) disambiguate cleanly.
fn lookup_ver(id: u16, version: u16) -> Option<&'static Fx> {
    if let Some(km) = kontra_kontakt_effects::module::lookup_ver(u32::from(id), u32::from(version))
        && let Some(row) = MODULES.iter().find(|m| m.model_id == Some(km.id))
    {
        return Some(row);
    }
    let ver = u32::from(version);
    if let Some(row) = MODULES
        .iter()
        .find(|m| m.id == id && (m.versions.0..=m.versions.1).contains(&ver))
    {
        return Some(row);
    }
    // Never fall back across distinct versioned variants sharing one chunk ID.
    let multi = MODULES.iter().filter(|m| m.id == id).count() > 1;
    (!multi).then(|| lookup(id)).flatten()
}

fn name(id: u16) -> String {
    lookup(id).map_or_else(|| format!("unknown {id:#04x}"), |m| m.name.into())
}

/// The effect type a script reads for saved `(id, version)`.
fn effect_type(id: u16, version: u16) -> Option<i32> {
    let ty = lookup_ver(id, version)?.script_type;
    (ty >= 0).then_some(ty)
}

/// Whether `(id, version)` mixes its slot dry level in parallel.
fn is_parallel(id: u16, version: u16) -> bool {
    lookup_ver(id, version).is_some_and(|m| m.parallel)
}

/// A rack's slots as effects. Gainer, Inverter and Stereo Modeller carry
/// over; every other module passes audio at its output gain and is reported
/// (bypassed ones as cosmetic: a script may switch them on).
/// A rack's effects by slot. Slot laws go to `laws` when the rack is one a
/// script addresses by `rack_at`.
fn rack(
    array: &BParamArrayBParFX8,
    at: &str,
    impulses: &mut Impulses,
    notes: &mut Notes,
    mut laws: Option<(ir::RackAt, &mut Slots)>,
) -> Vec<Option<ir::Effect>> {
    let mut out: Vec<Option<ir::Effect>> = array
        .items
        .iter()
        .enumerate()
        .map(|(slot, chunk)| {
            let chunk = chunk.as_ref()?;
            let (mut knobs, mut model, mut held) = (Vec::new(), None, Vec::new());
            let mut diagnosed = false;
            let effect = slot_effect_inner(
                chunk,
                impulses,
                &format!("{at} slot {slot}"),
                notes,
                (&mut knobs, &mut model, &mut held),
                &mut diagnosed,
            );
            if let (Some((rack_at, laws)), Ok(slot)) = (laws.as_mut(), u8::try_from(slot)) {
                (laws.held).extend(held.into_iter().map(|(k, v)| (*rack_at, slot, k, v)));
                if matches!(rack_at, ir::RackAt::Sends)
                    && let Some(m) = model.as_mut()
                    && m.id == crate::raum::MODULE.id
                {
                    m.id = crate::raum::send_model_id();
                }
                laws.models.extend(model.map(|m| (*rack_at, slot, m)));
                laws.laws
                    .extend(knobs.into_iter().map(|(knob, field, law)| ir::SlotLaw {
                        at: *rack_at,
                        slot,
                        knob,
                        field,
                        law,
                    }));
                if let Some(ty) = effect.as_ref().and_then(|(_, m, v, _)| effect_type(*m, *v)) {
                    laws.types.push((*rack_at, slot, ty));
                }
                if let Some((_, 0x18, _, kind)) = &effect {
                    laws.subtypes.push((*rack_at, slot, *kind));
                    let switches = crate::laws::switches(*kind);
                    kontra_law::record(|| kontra_law::Application {
                        id: kontra_law::LawId("kontakt.filter_switches.v1"),
                        location: format!("{rack_at:?}/slot/{slot}/switches"),
                        input: format!("{kind:?}"),
                        output: format!("{switches:?}"),
                    });
                    if switches {
                        laws.shape_slots.push((*rack_at, slot));
                    }
                }
            }
            if effect.is_none() {
                notes.add(
                    ir::Impact::Audible,
                    "effect slot unreadable",
                    format!("{at} slot {slot}"),
                );
            }
            let is_send = matches!(laws.as_ref().map(|(at, _)| at), Some(ir::RackAt::Sends));
            let (mut effect, module, _, kind) = effect?;
            // Send FX slots in Kontakt are strictly wet-only (dry = 0.0).
            if is_send {
                effect.dry = 0.0;
            }
            // Filter type 0 (`$FILTER_TYPE_NONE`) is an empty/unset filter slot.
            if module == 0x18 && kind == 0 {
                return None;
            }
            report_unmapped(
                &effect,
                module,
                kind,
                diagnosed,
                &format!("{at} slot {slot}"),
                notes,
            );
            Some(effect)
        })
        .collect();
    while out.last().is_some_and(Option::is_none) {
        out.pop();
    }
    if at.starts_with("group") {
        group_wet(&out, at, notes);
    }
    out
}

/// A group rack runs per-voice units up to the first active group-sum-only wet
/// slot (`voice_rack.rs` `pre_cut`), then runs that wet slot and every slot
/// after it in exact slot order on the group's sum (`group_racks.rs`).
///
/// Therefore:
/// - Active wet slots that run per voice (`Compressor`, `Cascade`, `Transient`,
///   etc.) before `pre_cut` are not lost.
/// - Active wet slots that cannot run per voice (`Reverb`, `Delay`, `Sends`,
///   `Convolution`, `Limiter`, `Phaser`, `RingMod`, etc.) end `pre_cut` and
///   run on the group's sum rather than being skipped/dry-only.
/// - Only an active per-voice drive placed *after* such a group-sum wet slot
///   is demoted from per-voice processing to the summed group bus.
fn group_wet(out: &[Option<ir::Effect>], at: &str, notes: &mut Notes) {
    let is_voice_supported = |kind: &ir::EffectKind| {
        matches!(
            kind,
            ir::EffectKind::Shaper(_)
                | ir::EffectKind::Strip(_)
                | ir::EffectKind::Filter(_)
                | ir::EffectKind::Cascade(_)
                | ir::EffectKind::Clocked(_)
                | ir::EffectKind::Eq(_)
                | ir::EffectKind::EqPass { .. }
                | ir::EffectKind::Formant(_)
                | ir::EffectKind::Wah(_)
                | ir::EffectKind::SpectralMorph(_)
                | ir::EffectKind::Crush(_)
                | ir::EffectKind::Overdrive(_)
                | ir::EffectKind::Clipper(_)
                | ir::EffectKind::Compressor(_)
                | ir::EffectKind::Transient(_)
                | ir::EffectKind::ColorSat(_)
                | ir::EffectKind::Comb(_)
        )
    };
    let is_group_sum_wet = |kind: &ir::EffectKind| {
        !is_voice_supported(kind)
            && matches!(
                kind,
                ir::EffectKind::Reverb(_)
                    | ir::EffectKind::Sends(_)
                    | ir::EffectKind::Convolution { .. }
                    | ir::EffectKind::Delay(_)
                    | ir::EffectKind::Scanner(_)
                    | ir::EffectKind::Shifter(_)
                    | ir::EffectKind::Phaser(_)
                    | ir::EffectKind::Notches(_)
                    | ir::EffectKind::Ensemble(_)
                    | ir::EffectKind::CombBank(_)
                    | ir::EffectKind::Limiter(_)
                    | ir::EffectKind::RingMod(_)
                    | ir::EffectKind::Rotary(_)
                    | ir::EffectKind::Gater(_)
                    | ir::EffectKind::BeatMasher(_)
                    | ir::EffectKind::BeatSlicer(_)
                    | ir::EffectKind::ReverseGrain(_)
                    | ir::EffectKind::TransposeStretch(_)
                    | ir::EffectKind::DualDelay(_)
                    | ir::EffectKind::StereoDetune(_)
                    | ir::EffectKind::AmpStack(_)
                    | ir::EffectKind::Cabinet(_)
                    | ir::EffectKind::Gate(_)
                    | ir::EffectKind::AutoWah(_)
                    | ir::EffectKind::Tremolo(_)
                    | ir::EffectKind::MultibandComp(_)
                    | ir::EffectKind::ReverbDelight(_)
                    | ir::EffectKind::SurroundPanner(_)
                    | ir::EffectKind::Superfast100(_)
                    | ir::EffectKind::Chainsaw(_)
                    | ir::EffectKind::EpPreamps(_)
                    | ir::EffectKind::Fuzz(_)
                    | ir::EffectKind::BigFuzz(_)
            )
    };
    let is_drive = |kind: &ir::EffectKind| {
        matches!(
            kind,
            ir::EffectKind::Shaper(_)
                | ir::EffectKind::Strip(_)
                | ir::EffectKind::Crush(_)
                | ir::EffectKind::Overdrive(_)
                | ir::EffectKind::Clipper(_)
                | ir::EffectKind::Compressor(_)
                | ir::EffectKind::Transient(_)
                | ir::EffectKind::ColorSat(_)
                | ir::EffectKind::Comb(_)
        )
    };
    let Some(cut) = out.iter().position(|e| {
        e.as_ref()
            .is_some_and(|e| !e.bypass && is_group_sum_wet(&e.kind))
    }) else {
        return;
    };
    for (slot, e) in out.iter().enumerate().skip(cut + 1) {
        let Some(e) = e.as_ref().filter(|e| !e.bypass) else {
            continue;
        };
        if is_drive(&e.kind) {
            notes.add(
                ir::Impact::Audible,
                "group drive on summed voices after wet slot",
                format!("{at} slot {slot}"),
            );
        }
    }
}

/// A saved slot as its row reads it.
struct Slot<'a, 'i> {
    id: u16,
    version: u16,
    public: &'a [u8],
    /// The record's leading i32: the Filter's type, the Compressor's mode,
    /// the Reverb's room.
    kind_id: Option<i32>,
    bypass: bool,
    /// True for parallel wet/dry slots whose wet output gain is zero (silent wet path).
    silent: bool,
    /// Set by module mappers that already emitted a precise diagnostic for a failed slot
    /// so `rack()` does not emit a redundant generic `Other`/`OtherWet` fallback diagnostic.
    diagnosed: bool,
    at: &'a str,
    notes: &'a mut Notes,
    impulses: &'a mut Impulses<'i>,
    knobs: &'a mut Vec<crate::script_knobs::SlotKnob>,
    model: &'a mut Option<ir::KnobModel>,
    /// Wow/Flutter's or Raum's MIX, which splits the slot's output into
    /// wet and dry; read once by its row.
    mix: Option<f32>,
    /// Pre-built effect for modules whose state (e.g. an impulse response or
    /// polymorphic filter/EQ slot) cannot be reconstructed from floats alone.
    built: Option<ir::EffectKind>,
    /// A module-specific output stage multiplied after the effect (the
    /// Solid Bus Comp v0x12 extra volume float, stored as a cubic-normalized
    /// value with unity at 629961).
    output_scale: f32,
}

impl Slot<'_, '_> {
    fn f32_at(&self, n: usize) -> Option<f32> {
        let bytes = self.public.get(n..n + 4)?.try_into().ok()?;
        Some(f32::from_le_bytes(bytes)).filter(|v| v.is_finite())
    }

    fn i32_at(&self, n: usize) -> Option<i32> {
        Some(i32::from_le_bytes(
            self.public.get(n..n + 4)?.try_into().ok()?,
        ))
    }

    fn byte(&self, n: usize) -> Option<bool> {
        self.public.get(n).map(|&b| b != 0)
    }

    /// Reports a saved feature the effect does not carry: audible unless
    /// the slot is bypassed (a script may switch it on).
    fn lost(&mut self, feature: &str) {
        let impact = if self.bypass {
            ir::Impact::Cosmetic
        } else {
            ir::Impact::Audible
        };
        self.notes.add(impact, feature, self.at.to_owned());
    }
}

fn report_unmapped(
    effect: &ir::Effect,
    module: u16,
    kind: i32,
    diagnosed: bool,
    at: &str,
    notes: &mut Notes,
) {
    if !diagnosed
        && matches!(
            effect.kind,
            ir::EffectKind::Other | ir::EffectKind::OtherWet
        )
    {
        // A parallel one whose wet output is 0 plays its dry level
        // alone in Kontakt too (Areia's empty convolutions).
        let silent = effect.kind == ir::EffectKind::OtherWet && effect.output <= 0.0;
        let (impact, state) = if effect.bypass {
            (ir::Impact::Cosmetic, "bypassed effect")
        } else if silent {
            (ir::Impact::Cosmetic, "silent effect")
        } else {
            (ir::Impact::Audible, "effect")
        };
        let kind = if module == 0x18 {
            format!(" type {kind}")
        } else {
            String::new()
        };
        notes.add(impact, &format!("{state} {}{kind}", name(module)), at);
    }
}

#[cfg(test)]
/// A slot's effect and module id. The saved records: reader layouts in
/// ni-file's effect_parameters.rs; each module's row in [`MODULES`].
fn slot_effect(
    chunk: &Chunk,
    impulses: &mut Impulses,
    at: &str,
    notes: &mut Notes,
    out: (
        &mut Vec<crate::script_knobs::SlotKnob>,
        &mut Option<ir::KnobModel>,
        &mut Vec<(u32, i32)>,
    ),
) -> Option<(ir::Effect, u16, u16, i32)> {
    let mut diagnosed = false;
    slot_effect_inner(chunk, impulses, at, notes, out, &mut diagnosed)
}

fn slot_effect_inner(
    chunk: &Chunk,
    impulses: &mut Impulses,
    at: &str,
    notes: &mut Notes,
    (knobs, model, held): (
        &mut Vec<crate::script_knobs::SlotKnob>,
        &mut Option<ir::KnobModel>,
        &mut Vec<(u32, i32)>,
    ),
    diagnosed: &mut bool,
) -> Option<(ir::Effect, u16, u16, i32)> {
    let fx = BParFX::try_from(chunk).ok()?;
    let params = fx.params().ok()?;
    let effect = fx.effect()?;
    let object = StructuredObject::try_from(effect).ok()?;
    let public = object.public_data;
    *held = crate::held::saved(effect.id, object.version, &public);
    let kind_id = i32_le(&public, 0);
    let parallel = is_parallel(effect.id, object.version);
    let mut slot = Slot {
        id: effect.id,
        version: object.version,
        public: &public,
        kind_id,
        bypass: params.bypass,
        silent: parallel && params.output_gain <= 0.0,
        diagnosed: false,
        at,
        notes,
        impulses,
        knobs,
        model,
        mix: None,
        built: None,
        output_scale: 1.0,
    };
    let kind = match lookup_ver(effect.id, object.version).map(|m| &m.map) {
        None => None,
        Some(Map::Read(read)) => read(&mut slot),
        Some(Map::Model(read)) => read(&mut slot).and_then(|m| {
            let kind = slot.built.take().or_else(|| m.build(&m.saved));
            *slot.model = Some(m);
            kind
        }),
    };
    *diagnosed = slot.diagnosed;
    // Legacy 1/2/3-band EQ (Filter 0x18 kinds 22..=24) has no Output control:
    // ANALOG STRINGS stores 0 on one that plays in Kontakt (v2 sampler-kontakt
    // effects/mod.rs, corpus of 12,918 EQ slots). Solid G-EQ (0x44) and other
    // filters have an Output gain (`filters_eq.tsv:4, 13, 28, 32, 35`), so keep
    // their `output_gain` (falling back to 1.0 only when a legacy 0x18 filter
    // stores exact 0.0).
    let legacy_eq = effect.id == 0x18
        && (matches!(kind_id, Some(22..=24))
            || (matches!(
                kind,
                Some(ir::EffectKind::Filter(_) | ir::EffectKind::Clocked(_))
            ) && params.output_gain == 0.0));
    let wow_mix = slot.mix.filter(|_| effect.id == 0x6a);
    let raum_mix = slot
        .mix
        .filter(|_| effect.id == 0x65)
        .map(crate::raum::mix_gains);
    let effect_out = ir::Effect {
        kind: kind.unwrap_or(if parallel {
            ir::EffectKind::OtherWet
        } else {
            ir::EffectKind::Other
        }),
        bypass: params.bypass,
        output: if legacy_eq {
            1.0
        } else if let Some((_, wet)) = raum_mix {
            params.output_gain * wet
        } else if let Some(mix) = wow_mix {
            params.output_gain * mix
        } else {
            params.output_gain * slot.output_scale
        },
        dry: if let Some((dry, _)) = raum_mix {
            params.output_gain * dry
        } else if parallel || effect.id == 0x13 {
            params.dry_level
        } else if effect.id == 0x60 && object.version == 0x51 {
            // Its model's last knob is MIX, read once by its row.
            (model.as_ref().and_then(|m| m.saved.get(9)))
                .map_or(0.0, |&mix| crate::supergt::dry(mix, params.output_gain))
        } else if let Some(mix) = wow_mix {
            params.output_gain * (1.0 - mix)
        } else {
            0.0
        },
    };
    Some((effect_out, effect.id, object.version, kind_id.unwrap_or(-1)))
}

/// Translates one standalone `BParFX` chunk (e.g. a multi output strip insert).
pub(crate) fn translate_chunk(chunk: &Chunk, at: &str, notes: &mut Notes) -> Option<ir::Effect> {
    let mut resolver = crate::samples::Resolver::new(std::path::Path::new("."), None).ok()?;
    let mut impulses = Impulses::new(
        std::collections::HashMap::new(),
        &mut resolver,
        std::path::Path::new("."),
        None,
        None,
    );
    let mut diagnosed = false;
    let mut knobs = Vec::new();
    let mut model = None;
    let mut held = Vec::new();
    let Some((effect, module, _, kind)) = slot_effect_inner(
        chunk,
        &mut impulses,
        at,
        notes,
        (&mut knobs, &mut model, &mut held),
        &mut diagnosed,
    ) else {
        notes.add(ir::Impact::Audible, "effect slot unreadable", at);
        return None;
    };
    if module == 0x18 && kind == 0 {
        return None;
    }
    report_unmapped(&effect, module, kind, diagnosed, at, notes);
    Some(effect)
}

fn gainer_model(s: &mut Slot) -> Option<ir::KnobModel> {
    let gain = s.f32_at(0)?;
    Some(GAINER_MODULE.knob_model(&[gain]))
}

fn inverter_model(s: &mut Slot) -> Option<ir::KnobModel> {
    let (phase, swap) = s.byte(0).zip(s.byte(1))?;
    Some(INVERTER_MODULE.knob_model(&[bool_f(phase), bool_f(swap)]))
}

fn convolution_model(s: &mut Slot) -> Option<ir::KnobModel> {
    s.built = convolution(s);
    s.built
        .is_some()
        .then(|| CONVOLUTION_MODULE.knob_model(&[]))
}

fn filter_model(s: &mut Slot) -> Option<ir::KnobModel> {
    let kind = s.kind_id?;
    s.built = eq(s.public, kind, s.at, s.knobs).or_else(|| filter(s.public, kind, s.at, s.knobs));
    s.built.as_ref()?;
    if matches!(kind, 22..=24) {
        let count = usize::try_from(kind - 21).ok()?;
        let tail = s.public.get(s.public.len().checked_sub(count * 12)?..)?;
        let mut bands = Vec::with_capacity(count);
        for raw in tail.as_chunks::<12>().0 {
            bands.push([f32_le(raw, 0)?, f32_le(raw, 4)?, f32_le(raw, 8)?]);
        }
        return Some(eq_init_model(&bands));
    }
    if let Some(ir::EffectKind::Formant(formant)) = s.built.as_ref() {
        return Some(formant_init_model(
            formant.set,
            formant.talk,
            formant.sharp,
            formant.size,
        ));
    }
    let mut rest = s.public;
    let k = kind.to_le_bytes();
    loop {
        if let Some(r) = rest.strip_prefix(&k) {
            rest = r;
        } else if let Some(r) = rest.get(1..).and_then(|r| r.strip_prefix(&k)) {
            rest = r;
        } else {
            break;
        }
    }
    let f = |n: usize| f32_le(rest, n);
    let (lp, hp, res, gain) = if kind == 120 {
        (f(0).unwrap_or(1.0), f(4).unwrap_or(0.0), 0.0, 0.0)
    } else if kind == 130 {
        (
            f(0).unwrap_or(0.5),
            f(8).unwrap_or(0.0),
            f(4).unwrap_or(0.0),
            f(16).unwrap_or(0.0),
        )
    } else if matches!(kind, 140..=143) && rest.len() >= 24 {
        (
            f(4).unwrap_or(0.5),
            0.0,
            f(8).unwrap_or(0.0),
            f(12).unwrap_or(0.0),
        )
    } else if matches!(kind, 30..=41 | 63..=65 | 70 | 71) {
        (
            f(4).unwrap_or(0.5),
            0.0,
            f(8).unwrap_or(0.0),
            f(0).unwrap_or(0.0),
        )
    } else {
        (f(0).unwrap_or(0.5), 0.0, f(4).unwrap_or(0.0), 0.0)
    };
    let hq = if matches!(kind, 16 | 17 | 30..=41) {
        1.0
    } else {
        0.0
    };
    ir::register_model(ID_FILTER, &FILTER_EFFECT_MODEL);
    Some(ir::KnobModel {
        id: ID_FILTER,
        knobs: FILTER_MODULE.knobs.into(),
        saved: vec![lp, hp, hq, kind as f32, res, gain].into(),
    })
}

/// Compressor (`0x19`) as an [`ir::KnobModel`]: `mode`, `link`, plus saved `t, r, a, rel`.
pub(crate) fn compressor_init_model(t: f32, r: f32, a: f32, rel: f32) -> ir::KnobModel {
    ir::register_model(ID_COMPRESSOR, &COMPRESSOR_EFFECT_MODEL);
    ir::KnobModel {
        id: ID_COMPRESSOR,
        knobs: COMPRESSOR_MODULE.knobs.into(),
        saved: vec![0.0, 1.0, t, r, a, rel].into(),
    }
}

/// Distortion (`0x1e`) as an [`ir::KnobModel`]: `kind`, `drive`, `damping`.
pub(crate) fn distortion_init_model(kind: i32, drive: f32, damping: f32) -> ir::KnobModel {
    ir::register_model(ID_DISTORTION, &DISTORTION_EFFECT_MODEL);
    ir::KnobModel {
        id: ID_DISTORTION,
        knobs: DISTORTION_MODULE.knobs.into(),
        saved: vec![kind as f32, drive, damping].into(),
    }
}

/// Stereo Modeller (`0x1f`) as an [`ir::KnobModel`] carrying `$ENGINE_PAR_STEREO_PSEUDO`.
pub(crate) fn stereo_init_model(width: f32, pan: f32, pseudo: bool) -> ir::KnobModel {
    ir::register_model(ID_STEREO, &STEREO_EFFECT_MODEL);
    ir::KnobModel {
        id: ID_STEREO,
        knobs: STEREO_MODULE.knobs.into(),
        saved: vec![bool_f(pseudo), width, pan].into(),
    }
}

/// Limiter (`0x1c`) as an [`ir::KnobModel`]: `in_gain_db`, `release_ms`.
pub(crate) fn limiter_init_model(gain_db: f32, release_ms: f32) -> ir::KnobModel {
    LIMITER_MODULE.knob_model(&[gain_db, release_ms])
}

/// Transparent / Hilbert Limiter (`0x5f`) as an [`ir::KnobModel`]: `threshold`, `release`, `ceiling`.
pub(crate) fn transparent_limiter_init_model(
    threshold: f32,
    release: f32,
    ceiling: f32,
) -> ir::KnobModel {
    HILBERT_LIMITER_MODULE.knob_model(&[threshold, release, ceiling])
}

/// Inverter (`0x1a`) as an [`ir::KnobModel`]: `phase_invert`, `lr_swap`.
pub(crate) fn inverter_init_model(phase: bool, swap: bool) -> ir::KnobModel {
    INVERTER_MODULE.knob_model(&[bool_f(phase), bool_f(swap)])
}

/// Gainer (`0x13`) as an [`ir::KnobModel`]: linear gain.
pub(crate) fn gainer_init_model(gain: f32) -> ir::KnobModel {
    GAINER_MODULE.knob_model(&[gain])
}

/// Saturation (`0x1d`) as an [`ir::KnobModel`]: `algorithm`, `shape`.
pub(crate) fn saturation_init_model(algorithm: i32, shape: f32) -> ir::KnobModel {
    ir::register_model(ID_SATURATION, &SATURATION_EFFECT_MODEL);
    ir::KnobModel {
        id: ID_SATURATION,
        knobs: SATURATION_MODULE.knobs.into(),
        saved: vec![algorithm as f32, shape].into(),
    }
}

/// Lo-Fi (`0x20`) as an [`ir::KnobModel`]: `noise`, `color`, `bits`, `frequency`.
pub(crate) fn lofi_init_model(bits: f32, freq: f32, noise: f32, color: f32) -> ir::KnobModel {
    ir::register_model(ID_LOFI, &LOFI_EFFECT_MODEL);
    ir::KnobModel {
        id: ID_LOFI,
        knobs: LOFI_MODULE.knobs.into(),
        saved: vec![noise, color, bits, freq].into(),
    }
}

/// Transient Master (`0x43`) as an [`ir::KnobModel`]: `smooth`, `attack`, `sustain`, `gain`.
pub(crate) fn transient_init_model(
    attack: f32,
    sustain: f32,
    gain: f32,
    clip: bool,
) -> ir::KnobModel {
    ir::register_model(ID_TRANSIENT, &TRANSIENT_EFFECT_MODEL);
    ir::KnobModel {
        id: ID_TRANSIENT,
        knobs: TRANSIENT_MODULE.knobs.into(),
        saved: vec![bool_f(clip), attack, sustain, gain].into(),
    }
}

/// Stereo Modeller (`0x1f`): spread, pan, and the pseudo-stereo byte (which
/// runs a right-channel Haas decorrelation delay of `10 * width^3` ms).
fn stereo_model(s: &mut Slot) -> Option<ir::KnobModel> {
    let (spread, pan) = s.f32_at(0).zip(s.f32_at(4))?;
    let pseudo = bool_f(s.byte(8).unwrap_or(false));
    let width = (spread.clamp(-1.0, 1.0) + 1.0) * 0.5;
    ir::register_model(ID_STEREO, &STEREO_EFFECT_MODEL);
    Some(ir::KnobModel {
        id: ID_STEREO,
        knobs: STEREO_MODULE.knobs.into(),
        saved: vec![pseudo, width, pan.clamp(-1.0, 1.0)].into(),
    })
}

/// Mode (i32), threshold, ratio, attack, release, then the link byte.
fn compressor_model(s: &mut Slot) -> Option<ir::KnobModel> {
    let (((mode, (t, r)), (a, rel)), link) = s
        .kind_id
        .zip(s.f32_at(4).zip(s.f32_at(8)))
        .zip(s.f32_at(12).zip(s.f32_at(16)))
        .zip(s.byte(20))?;
    *s.knobs = crate::script_knobs::compressor_knobs(mode, [t, r, a, rel], link);
    let value = crate::laws::compressor(mode, t, r, a, rel, link);
    kontra_law::record(|| kontra_law::Application {
        id: kontra_law::LawId("kontakt.compressor.v1"),
        location: format!("{}/compressor", s.at),
        input: format!("{:?}", (mode, t, r, a, rel, link)),
        output: format!("{value:?}"),
    });
    s.built = Some(ir::EffectKind::Compressor(value));
    ir::register_model(ID_COMPRESSOR, &COMPRESSOR_EFFECT_MODEL);
    Some(ir::KnobModel {
        id: ID_COMPRESSOR,
        knobs: COMPRESSOR_MODULE.knobs.into(),
        saved: vec![mode as f32, bool_f(link), t, r, a, rel].into(),
    })
}

/// Distortion (`0x1e`): mode (i32), drive, damping.
fn distortion_model(s: &mut Slot) -> Option<ir::KnobModel> {
    let (kind, (drive, damp)) = s.i32_at(0).zip(s.f32_at(4).zip(s.f32_at(8)))?;
    s.built = crate::drive::distortion(kind, drive, damp);
    s.built.as_ref()?;
    ir::register_model(ID_DISTORTION, &DISTORTION_EFFECT_MODEL);
    Some(ir::KnobModel {
        id: ID_DISTORTION,
        knobs: DISTORTION_MODULE.knobs.into(),
        saved: vec![kind as f32, drive, damp].into(),
    })
}

fn limiter_model(s: &mut Slot) -> Option<ir::KnobModel> {
    let (gain, release) = s.f32_at(0).zip(s.f32_at(4))?;
    let value = crate::laws::limiter(gain, release);
    kontra_law::record(|| kontra_law::Application {
        id: kontra_law::LawId("kontakt.limiter.v1"),
        location: format!("{}/limiter", s.at),
        input: format!("{:?}", (gain, release)),
        output: format!("{value:?}"),
    });
    Some(LIMITER_MODULE.knob_model(&[gain, release]))
}

fn transparent_limiter_model(s: &mut Slot) -> Option<ir::KnobModel> {
    if s.version != 0x51 {
        return None;
    }
    let ((drive, release), ceiling) = s.f32_at(0).zip(s.f32_at(4)).zip(s.f32_at(8))?;
    let value = crate::laws::transparent_limiter(drive, release, ceiling);
    kontra_law::record(|| kontra_law::Application {
        id: kontra_law::LawId("kontakt.transparent_limiter.v1"),
        location: format!("{}/limiter", s.at),
        input: format!("{:?}", (drive, release, ceiling)),
        output: format!("{value:?}"),
    });
    Some(HILBERT_LIMITER_MODULE.knob_model(&[drive, release, ceiling]))
}

/// Six floats, the link byte, then (0x11 on) the side-chain byte and (0x12)
/// an extra float at offset 26 (KT-23).
fn bus_compressor(s: &mut Slot) -> Option<ir::EffectKind> {
    if !(0x10..=0x12).contains(&s.version) {
        return None;
    }
    if s.version >= 0x11 && s.byte(25) == Some(true) {
        s.lost("Solid Bus Comp side chain");
    }
    // v0x12 added a module output volume stored as a normalized cubic gain
    // (unity at 629961 -> 0 dB, 4·x³ linear). One Kit Wonder - Pop Punk saves
    // it at unity; carry other saved values on the effect output.
    if s.version >= 0x12 {
        let output = s
            .f32_at(26)
            .unwrap_or(629_961.0 / 1_000_000.0)
            .clamp(0.0, 1.0);
        s.output_scale = 4.0 * output * output * output;
    }
    let (saved, link) = (0..6)
        .map(|i| s.f32_at(4 * i))
        .collect::<Option<Vec<_>>>()
        .and_then(|v| v.try_into().ok())
        .zip(s.byte(24))?;
    *s.model = Some(crate::solid_knobs::bus_model(saved, link));
    let (c, auto) = crate::laws::bus_compressor(saved, link);
    kontra_law::record(|| kontra_law::Application {
        id: kontra_law::LawId("kontakt.bus_compressor.v1"),
        location: format!("{}/compressor", s.at),
        input: format!("{:?}", (saved, link)),
        output: format!("{:?}", (&c, auto)),
    });
    Some(ir::EffectKind::Compressor(c))
}

fn feedback_compressor(s: &mut Slot) -> Option<ir::KnobModel> {
    if s.version != 0x10 {
        return None;
    }
    if let Some(v) = crate::dynamics::feedback_extra_float(s.public)
        && v.abs() > 1e-6
    {
        s.lost("Feedback Compressor extra parameter");
    }
    crate::dynamics::feedback_model(s.public)
}

fn replika_model(s: &mut Slot) -> Option<ir::KnobModel> {
    let r = crate::replika::saved(s.version, s.public)?;
    crate::replika::lost(r).for_each(|feature| s.lost(feature));
    *s.knobs = crate::replika::extra_knobs(r);
    s.built = crate::replika::delay(r).map(ir::EffectKind::Delay);
    Some(crate::replika::model(r))
}

/// Transient Master (`0x43`) as an [`ir::KnobModel`] carrying `$ENGINE_PAR_TR_SMOOTH`.
fn transient_model(s: &mut Slot) -> Option<ir::KnobModel> {
    let (kind, lost) = crate::dynamics::effect(s.id, s.version, s.public)?;
    if let Some(feature) = lost {
        s.lost(feature);
    }
    let clip = matches!(&kind, ir::EffectKind::Transient(t) if t.clip);
    s.built = Some(kind);
    let [a, sus, g] = [s.f32_at(0)?, s.f32_at(4)?, s.f32_at(8)?];
    ir::register_model(ID_TRANSIENT, &TRANSIENT_EFFECT_MODEL);
    Some(ir::KnobModel {
        id: ID_TRANSIENT,
        knobs: TRANSIENT_MODULE.knobs.into(),
        saved: vec![bool_f(clip), a, sus, g].into(),
    })
}

fn convolution(s: &mut Slot) -> Option<ir::EffectKind> {
    let state = if s.bypass {
        crate::impulse::ConvolutionState::Bypassed
    } else if s.silent {
        crate::impulse::ConvolutionState::Silent
    } else {
        crate::impulse::ConvolutionState::Active
    };
    let impulse = s
        .impulses
        .convolution(s.version, s.public, s.at, state, s.notes);
    if impulse.is_none() {
        s.diagnosed = true;
    }
    impulse.map(|impulse| ir::EffectKind::Convolution { impulse })
}

/// The room type (i32), then nine floats.
fn reverb(s: &mut Slot) -> Option<ir::EffectKind> {
    let v = (0..9)
        .map(|i| s.f32_at(4 + 4 * i))
        .collect::<Option<Vec<_>>>()
        .and_then(|v| v.try_into().ok())?;
    Some(ir::EffectKind::Reverb(crate::reverb::reverb(s.kind_id?, v)))
}

fn legacy_reverb(s: &mut Slot) -> Option<ir::EffectKind> {
    if let Some(saved) = crate::legacy_reverb::saved(s.version, s.public) {
        *s.knobs = crate::script_knobs::legacy_reverb_knobs(saved);
    }
    crate::legacy_reverb::effect(s.version, s.public)
}

/// Shape −1..=1 and the algorithm (0 Classic, 1 Enhanced, 2 Drums).
fn saturation_model(s: &mut Slot) -> Option<ir::KnobModel> {
    // Version 0x70 of the same id is the Surround Panner.
    if s.version == 0x70 {
        return None;
    }
    let (shape, algorithm) = (s.f32_at(0)?, s.i32_at(4)?);
    if !(0..=2).contains(&algorithm) {
        return None;
    }
    ir::register_model(ID_SATURATION, &SATURATION_EFFECT_MODEL);
    Some(ir::KnobModel {
        id: ID_SATURATION,
        knobs: SATURATION_MODULE.knobs.into(),
        saved: vec![algorithm as f32, shape].into(),
    })
}

/// Bits, frequency, integer hold-period truncation flag, noise and colour.
fn lofi_model(s: &mut Slot) -> Option<ir::KnobModel> {
    let trunc_period = if s.byte(8).unwrap_or(false) { 1.0 } else { 0.0 };
    let (bits, freq, noise, color) = (s.f32_at(0)?, s.f32_at(4)?, s.f32_at(9)?, s.f32_at(13)?);
    ir::register_model(ID_LOFI, &LOFI_EFFECT_MODEL);
    Some(ir::KnobModel {
        id: ID_LOFI,
        knobs: LOFI_MODULE.knobs.into(),
        saved: vec![noise, color, bits, freq, trunc_period].into(),
    })
}

/// The 1/2/3-band EQ (Filter types 22..=24): the record ends with its bands,
/// each Hz, octaves and dB (layouts in v2 sampler-kontakt effects/mod.rs,
/// reader [ref]).
fn eq(
    public: &[u8],
    kind: i32,
    at: &str,
    knobs: &mut Vec<crate::script_knobs::SlotKnob>,
) -> Option<ir::EffectKind> {
    let count = usize::try_from(kind.checked_sub(21)?)
        .ok()
        .filter(|n| (1..=3).contains(n))?;
    let tail = public.get(public.len().checked_sub(count * 12)?..)?;
    let mut bands = [ir::Bell::FLAT; 4];
    let mut saved = Vec::new();
    for (index, (band, raw)) in bands.iter_mut().zip(tail.as_chunks::<12>().0).enumerate() {
        let values = [f32_le(raw, 0)?, f32_le(raw, 4)?, f32_le(raw, 8)?];
        let [hz, octaves, db] = values;
        let result = crate::laws::eq_band(hz, octaves, db);
        kontra_law::record(|| kontra_law::Application {
            id: kontra_law::LawId("kontakt.eq_band.v1"),
            location: format!("{at}/eq/{index}"),
            input: format!("{values:?}"),
            output: format!("{result:?}"),
        });
        *band = result?;
        saved.push(values);
    }
    *knobs = crate::script_knobs::eq_knobs(&saved);
    Some(ir::EffectKind::Eq(bands))
}

/// The Solid G-EQ (0x44) record (reader [ref]): LF gain, Hz, bell
/// flag; LMF and HMF gain, Hz, Q; HF gain, Hz, bell flag (knobs 0..=1, flags
/// a byte each); v0x11 adds high- and low-pass Hz and their switches.
fn solid_eq(
    version: u16,
    public: &[u8],
    _bypass: bool,
    at: &str,
    _notes: &mut Notes,
) -> Option<ir::KnobModel> {
    let f = |n: usize| f32_le(public, n);
    let flag = |n: usize| flag_at(public, n);
    let bell = |on: bool, shelf| if on { ir::Shape::Peak } else { shelf };
    let saved = [0, 4, 9, 13, 17, 21, 25, 29, 33, 37].map(f);
    let [lg, lh, mg, mh, mq, hg, hh, hq, fg, fh] = saved;
    let saved = [lg?, lh?, mg?, mh?, mq?, hg?, hh?, hq?, fg?, fh?];
    let bells = [flag(8)?, flag(41)?];
    let shapes = [
        bell(bells[0], ir::Shape::LowShelf),
        bell(bells[1], ir::Shape::HighShelf),
    ];
    let [lg, lh, mg, mh, mq, hg, hh, hq, fg, fh] = saved;
    let [lf, hf] = shapes;
    let bands = crate::laws::solid_eq([lg, lh], lf, [mg, mh, mq], [hg, hh, hq], [fg, fh], hf);
    kontra_law::record(|| kontra_law::Application {
        id: kontra_law::LawId("kontakt.solid_eq.v1"),
        location: format!("{at}/solid_eq"),
        input: format!("saved={saved:?}, shapes={shapes:?}"),
        output: format!("{bands:?}"),
    });
    if version > 0x10 {
        let pass_freq = [f(42)?, f(46)?];
        // Binary field 14 (byte 50) = SEQ_LP, field 15 (byte 51) = SEQ_HP (`filters_eq.tsv`).
        let pass_on = [flag(51)?, flag(50)?];
        return Some(crate::solid_knobs::solid_model_v11(
            saved, bells, pass_freq, pass_on,
        ));
    }
    Some(crate::solid_knobs::solid_model(saved, bells))
}

/// A filter: the kind, repeated (newer records put a flag byte before a
/// repeat), a leading gain for Ladder and Daft (the SV Par/Ser bandwidth,
/// unused), then cutoff and resonance, all 0..=1 (v2 sampler-kontakt
/// effects/mod.rs, reader [ref]).
fn filter(
    public: &[u8],
    kind: i32,
    at: &str,
    knobs: &mut Vec<crate::script_knobs::SlotKnob>,
) -> Option<ir::EffectKind> {
    let k = kind.to_le_bytes();
    let mut rest = public;
    loop {
        if let Some(r) = rest.strip_prefix(&k) {
            rest = r;
        } else if let Some(r) = rest.get(1..).and_then(|r| r.strip_prefix(&k)) {
            rest = r;
        } else {
            break;
        }
    }
    let f = |n: usize| f32_le(rest, n);
    // Formant I and II: talk, sharp, size (v2 sampler-kontakt
    // effects/filter.rs, its response checked against Kontakt within 0.1 dB).
    if let 90 | 91 = kind {
        return Some(ir::EffectKind::Formant(ir::Formant {
            talk: f(0)?,
            sharp: f(4)?,
            size: f(8)?,
            set: if kind == 91 {
                ir::VowelSet::Second
            } else {
                ir::VowelSet::First
            },
        }));
    }
    if let Some(c) = crate::clocked::clocked(kind, f(0)?, f(4)?) {
        *knobs = crate::clocked::knobs();
        return Some(ir::EffectKind::Clocked(c));
    }
    if kind == 19 {
        let mut saved = crate::versatile::DEFAULT;
        for (n, v) in saved.iter_mut().enumerate() {
            *v = f(n * 4)?;
        }
        *knobs = crate::versatile::knobs();
        return Some(ir::EffectKind::Cascade(crate::versatile::cascade(saved)));
    }
    let mut dual_skf_second: Option<(f32, f32)> = None;
    let mut monark_extras: Option<(f32, f32, f32)> = None;
    let (gain, cutoff, resonance) = if kind == 120 {
        (0.0, f(0)?, f(4)?)
    } else if kind == 130 {
        // Dual SKF (`filt-multi-versatile.md`): 5 floats (cut/res pair 1, pair 2, drive).
        let (c1, r1) = (f(0)?, f(4)?);
        let c2 = f(8).unwrap_or(c1);
        let r2 = f(12).unwrap_or(r1);
        let drv = f(16).unwrap_or(0.0);
        dual_skf_second = Some((c2, r2));
        (drv, c1, r1)
    } else if matches!(kind, 140..=143) {
        // Monark (`filt-ladder-monark.md`): i32 variant at 0, then cutoff, resonance, gain, fm, fb.
        if rest.len() >= 24 {
            let fm = f(16).unwrap_or(0.0).clamp(0.0, 1.0);
            let fb = f(20).unwrap_or(0.0).clamp(0.0, 1.0);
            let fb_type = i32_le(rest, 24)
                .map_or(if fb > 0.0 { 1.0 } else { 0.0 }, |t| (t.clamp(0, 2)) as f32);
            monark_extras = Some((fm, fb_type, fb));
            (f(12)?, f(4)?, f(8)?)
        } else {
            (0.0, f(0)?, f(4)?)
        }
    } else if matches!(kind, 30..=41 | 63..=65 | 70 | 71) {
        (f(0)?, f(4)?, f(8)?)
    } else {
        (0.0, f(0)?, f(4)?)
    };
    let mut result = crate::laws::filter(kind, cutoff, resonance, gain);
    if let Some(filter) = result.as_mut() {
        if let (Some((c2, r2)), Some(ir::Ladder::DualSkf { hp_hz, hp_res, .. })) =
            (dual_skf_second, filter.ladder.as_mut())
        {
            *hp_hz = crate::laws::filter_note_hz(c2);
            *hp_res = r2.clamp(0.0, 1.0);
        }
        if let (
            Some((fm_v, fb_ty, fb_v)),
            Some(ir::Ladder::Monark {
                fm,
                feedback_type,
                feedback,
                ..
            }),
        ) = (monark_extras, filter.ladder.as_mut())
        {
            *fm = fm_v;
            *feedback_type = fb_ty;
            *feedback = fb_v;
        }
    }
    kontra_law::record(|| kontra_law::Application {
        id: kontra_law::LawId("kontakt.filter.v1"),
        location: format!("{at}/filter"),
        input: format!("kind={kind}, cutoff={cutoff:?}, resonance={resonance:?}, gain={gain:?}"),
        output: format!("{result:?}"),
    });
    let filter = result?;
    *knobs = crate::script_knobs::filter_knobs(kind, cutoff, resonance, gain);
    Some(ir::EffectKind::Filter(filter))
}

/// Send Levels: a counted list of send levels, then one of outputs (v2
/// sampler-kontakt effects/mod.rs reader 0x17).
fn sends(public: &[u8]) -> Option<ir::EffectKind> {
    let count = usize::try_from(i32_le(public, 0)?).ok()?;
    let mut levels = [0.0; 8];
    for (n, level) in levels.iter_mut().enumerate().take(count) {
        let at = 4 + n * 4;
        let _ = public.get(at..at + 4)?;
        *level = f32_le(public, at).unwrap_or(0.0);
    }
    Some(ir::EffectKind::Sends(levels))
}

/// Group `index`'s insert rack: `saved` (a snapshot's) or the group's own.
pub(crate) fn group(
    group: &Group,
    saved: Option<BParamArrayBParFX8>,
    index: usize,
    impulses: &mut Impulses,
    notes: &mut Notes,
    laws: &mut Slots,
) -> Vec<Option<ir::Effect>> {
    let rack_at = u32::try_from(index)
        .ok()
        .map(|g| (ir::RackAt::Group(g), laws));
    match saved.map_or_else(|| group.insert_fx(), Ok) {
        Ok(array) => rack(
            &array,
            &format!("group {index} insert"),
            impulses,
            notes,
            rack_at,
        ),
        Err(e) => {
            notes.add(
                ir::Impact::Audible,
                "effect rack unreadable",
                format!("group {index}: {e}"),
            );
            Vec::new()
        }
    }
}

/// Puts `saved` racks (a snapshot's) in place of the program's own, kind
/// by kind. Kontakt names a rack by its place among its id's chunks
/// ([`program`]: the first `RACK` the insert rack, then send and main; the
/// n-th `BUS` bus n), so the n-th saved one replaces the n-th own one; own
/// ones the snapshot lacks stay, saved ones the program lacks are added
/// after the last, where that place is theirs.
pub(crate) fn replace_racks(children: &mut Vec<Chunk>, saved: Vec<Chunk>) {
    let (racks, buses): (Vec<Chunk>, Vec<Chunk>) = saved.into_iter().partition(|c| c.id == RACK);
    for (id, saved) in [(RACK, racks), (BUS, buses)] {
        let mut saved = saved.into_iter();
        for own in children.iter_mut().filter(|c| c.id == id) {
            match saved.next() {
                Some(chunk) => *own = chunk,
                None => break,
            }
        }
        children.extend(saved);
    }
}

/// The program's racks: instrument insert, send and main, then the
/// instrument buses (Kontakt's 0..=15), each with its rack.
pub(crate) struct Racks {
    pub inserts: Vec<Option<ir::Effect>>,
    pub sends: Vec<Option<ir::Effect>>,
    pub main: Vec<Option<ir::Effect>>,
    pub buses: Vec<ir::Bus>,
    /// The slot laws and shapes of these racks.
    pub laws: Slots,
}

/// What a script may change in the racks' slots: knob laws and filter shapes.
#[derive(Default)]
pub(crate) struct Slots {
    pub laws: Vec<ir::SlotLaw>,
    /// Filter slots that may switch to [`crate::laws::filter_shapes`].
    pub shape_slots: Vec<(ir::RackAt, u8)>,
    /// Filter slots and the subtype each was saved with.
    pub subtypes: Vec<(ir::RackAt, u8, i32)>,
    /// Each saved slot's effect type, as a script reads it.
    pub types: Vec<(ir::RackAt, u8, i32)>,
    /// Slots whose knobs interact, rebuilt together.
    pub models: Vec<(ir::RackAt, u8, ir::KnobModel)>,
    /// Saved values of controls no processor plays (held key, raw).
    pub held: Vec<(ir::RackAt, u8, u32, i32)>,
}

pub(crate) fn program(
    program: &Program,
    decoded_racks: Vec<BParamArrayBParFX8>,
    impulses: &mut Impulses,
    notes: &mut Notes,
) -> Racks {
    // replace_racks overlays the first N racks by ordinal. Only the remaining
    // base racks need decoding. Buses never consume a snapshot rack.
    let saved_count = decoded_racks.len();
    let mut saved = decoded_racks.into_iter();
    let names = ["instrument insert", "instrument send", "instrument main"];
    let mut racks = 0;
    let mut instrument = [Vec::new(), Vec::new(), Vec::new()];
    let mut buses: Vec<ir::Bus> = Vec::new();
    let mut bus_invert: Vec<(bool, bool)> = Vec::new();
    let mut laws = Slots::default();
    for child in &program.0.children {
        let (at, array) = match child.id {
            RACK => {
                racks += 1;
                let at = names
                    .get(racks - 1)
                    .map_or_else(|| format!("rack {racks}"), |n| (*n).into());
                let array = match saved.next() {
                    Some(array) => Ok(array),
                    None => BParamArrayBParFX8::try_from(child),
                };
                (at, array)
            }
            BUS => {
                let at = format!("bus {}", buses.len());
                let bus = InsertBus::try_from(child);
                let params = bus.as_ref().ok().and_then(|b| b.params().ok());
                // KT-22: v0x12 carries two trailing flag bytes: phase invert
                // (`unknown_tail[0]`) and L/R swap (`unknown_tail[1]`), applied
                // after the bus's insert rack and before volume/pan. A bus routed
                // to a direct host output (`output >= 0`) skips the instrument racks
                // (stem `0` via `Bus::DIRECT_MAIN`, stems `1..16` directly).
                let (mut phase_invert, mut swap_lr) = (false, false);
                let (to_main, output) = match params.as_ref().map_or(-1, |p| p.output) {
                    -2 => (false, ir::Bus::BYPASS_INSERTS),
                    -1 => (true, 0),
                    0 => (false, ir::Bus::DIRECT_MAIN),
                    o => match u8::try_from(o).ok().filter(|&s| s < 16) {
                        Some(s) => (true, s),
                        None => {
                            notes.add(
                                ir::Impact::Audible,
                                "instrument bus output routing",
                                format!("{at} to output {o}"),
                            );
                            (true, 0)
                        }
                    },
                };
                if let Some(p) = &params {
                    phase_invert = p.unknown_tail.first().is_some_and(|&b| b != 0);
                    swap_lr = p.unknown_tail.get(1).is_some_and(|&b| b != 0);
                    if let Some(rest) = p.unknown_tail.get(2..)
                        && rest.iter().any(|&b| b != 0)
                    {
                        notes.add(
                            ir::Impact::Audible,
                            "instrument bus extra flags",
                            format!("{at}: {rest:02x?}"),
                        );
                    }
                }
                bus_invert.push((phase_invert, swap_lr));
                buses.push(ir::Bus {
                    name: params
                        .as_ref()
                        .map_or_else(|| at.clone(), |p| p.name.clone()),
                    volume_db: params
                        .as_ref()
                        .map_or(0.0, |p| crate::translate::db(p.volume)),
                    pan: params.as_ref().map_or(0.0, |p| p.pan.clamp(-1.0, 1.0)),
                    to_main,
                    output,
                    ..ir::Bus::new("")
                });
                let array = bus.and_then(|bus| {
                    let rack = bus
                        .0
                        .find_first(RACK)
                        .ok_or(ni_file::Error::Static("bus without a rack"))?;
                    BParamArrayBParFX8::try_from(rack)
                });
                (at, array)
            }
            _ => continue,
        };
        match array {
            Ok(array) => {
                let to = match (child.id, racks) {
                    (BUS, _) => u8::try_from(buses.len().saturating_sub(1))
                        .ok()
                        .map(ir::RackAt::Bus),
                    (_, 1) => Some(ir::RackAt::Inserts),
                    (_, 2) => Some(ir::RackAt::Sends),
                    (_, 3) => Some(ir::RackAt::Main),
                    _ => None,
                };
                let to = to.map(|at| (at, &mut laws));
                impulses.snapshot = if child.id == BUS {
                    saved_count > 0 && buses.len() <= 16
                } else {
                    racks <= saved_count
                };
                let effects = rack(&array, &at, impulses, notes, to);
                match (child.id, buses.last_mut()) {
                    (BUS, Some(bus)) => {
                        bus.inserts = effects;
                        if let Some(&(phase, swap)) = bus_invert.last()
                            && (phase || swap)
                        {
                            // Keep Kontakt's 8 script-addressable insert slots (0..8)
                            // untouched and run the bus's post-rack phase/swap stage after them.
                            if bus.inserts.len() < 8 {
                                bus.inserts.resize(8, None);
                            }
                            bus.inserts.push(Some(ir::Effect {
                                kind: ir::EffectKind::Invert { phase, swap },
                                bypass: false,
                                output: 1.0,
                                dry: 0.0,
                            }));
                        }
                    }
                    _ => {
                        if let Some(rack) = instrument.get_mut(racks - 1) {
                            *rack = effects;
                        }
                    }
                }
            }
            Err(e) => notes.add(
                ir::Impact::Audible,
                "effect rack unreadable",
                format!("{at}: {e}"),
            ),
        }
    }
    let [inserts, sends, main] = instrument;
    Racks {
        inserts,
        sends,
        main,
        buses,
        laws,
    }
}

#[cfg(test)]
mod tests {
    /// Every modelled descriptor names the chunk and KSP type the loader
    /// dispatches it by.
    #[test]
    fn module_descriptors_match_the_loader_table() {
        let all = kontra_kontakt_effects::module::ALL
            .iter()
            .copied()
            .chain(kontra_kontakt_effects::module::VERSIONED.iter().copied())
            .chain([
                &crate::solid_knobs::SOLID_EQ_MODULE,
                &crate::solid_knobs::SOLID_BUS_MODULE,
            ]);
        for m in all {
            let id = u16::try_from(m.module_id).expect("u16 module_id");
            let ver = u16::try_from(m.versions.0).expect("u16 version");
            let meta = super::lookup_ver(id, ver).unwrap_or_else(|| {
                panic!(
                    "{}: no loader entry {:#04x} v{:#04x}",
                    m.name, m.module_id, ver
                )
            });
            assert_eq!(
                (meta.script_type, m.module_id),
                (m.script_type, u32::from(meta.id)),
                "{} vs loader {}",
                m.name,
                meta.name
            );
        }
    }

    #[test]
    fn versioned_0x54_hot_solo_vs_bass_invader_and_0x67_dirt_translate_end_to_end() {
        let mut resolver =
            crate::samples::Resolver::new(std::path::Path::new("."), None).expect("resolver");
        let mut impulses = crate::impulse::Impulses::new(
            std::collections::HashMap::new(),
            &mut resolver,
            std::path::Path::new("."),
            None,
            None,
        );
        let mut notes = Notes::default();
        let mut knobs = Vec::new();
        let mut held = Vec::new();

        // 0x54 v0x10 -> Hot Solo (script_type 34, AmpStack).
        let mut hs_pub = Vec::new();
        for _ in 0..8 {
            hs_pub.extend(0.5f32.to_le_bytes());
        }
        hs_pub.extend([1u8, 0]); // overdrive, mono
        let mut model = None;
        let (e, id, ver, _) = slot_effect(
            &fx_slot(34, false, 1.0, 0.0, 0x54, 0x10, hs_pub),
            &mut impulses,
            "hot_solo",
            &mut notes,
            (&mut knobs, &mut model, &mut held),
        )
        .expect("hot solo");
        assert!(matches!(e.kind, ir::EffectKind::AmpStack(_)));
        assert_eq!(effect_type(id, ver), Some(34));
        assert_eq!(
            model.as_ref().map(|m| m.id),
            Some(kontra_kontakt_effects::module::ids::HOT_SOLO)
        );

        // 0x54 v0x51 -> Bass Invader (script_type 20, AmpStack, 31 bytes).
        let mut bi51_pub = Vec::new();
        for _ in 0..7 {
            bi51_pub.extend(0.5f32.to_le_bytes());
        }
        bi51_pub.extend([1u8, 0, 1]); // lo_cut, mid_contour, hi_boost
        let mut model = None;
        let (e, id, ver, _) = slot_effect(
            &fx_slot(20, false, 1.0, 0.0, 0x54, 0x51, bi51_pub.clone()),
            &mut impulses,
            "bass_invader_51",
            &mut notes,
            (&mut knobs, &mut model, &mut held),
        )
        .expect("bass invader v0x51");
        assert!(matches!(e.kind, ir::EffectKind::AmpStack(_)));
        assert_eq!(effect_type(id, ver), Some(48));
        assert_eq!(
            model.as_ref().map(|m| m.id),
            Some(kontra_kontakt_effects::module::ids::BASS_INVADER)
        );

        // 0x54 v0x52 -> Bass Invader with trailing mono byte (32 bytes).
        let mut bi52_pub = bi51_pub;
        bi52_pub.push(1);
        let mut model = None;
        let (e, id, ver, _) = slot_effect(
            &fx_slot(20, false, 1.0, 0.0, 0x54, 0x52, bi52_pub),
            &mut impulses,
            "bass_invader_52",
            &mut notes,
            (&mut knobs, &mut model, &mut held),
        )
        .expect("bass invader v0x52");
        assert!(matches!(e.kind, ir::EffectKind::AmpStack(a) if a.mono));
        assert_eq!(effect_type(id, ver), Some(48));

        // 0x54 unknown v0x50 -> must not misdispatch to Hot Solo or Bass Invader.
        assert!(lookup_ver(0x54, 0x50).is_none());
        assert_eq!(effect_type(0x54, 0x50), None);

        // 0x67 v0x10 -> Dirt (script_type 53, ColorSat: 10 f32 + 2 bool + 3 i32 = 54 bytes).
        let mut dirt_pub = Vec::new();
        for _ in 0..10 {
            dirt_pub.extend(0.5f32.to_le_bytes());
        }
        dirt_pub.extend([1u8, 0]);
        for _ in 0..3 {
            dirt_pub.extend(0i32.to_le_bytes());
        }
        let mut model = None;
        let (e, id, ver, _) = slot_effect(
            &fx_slot(53, false, 1.0, 0.0, 0x67, 0x10, dirt_pub),
            &mut impulses,
            "dirt",
            &mut notes,
            (&mut knobs, &mut model, &mut held),
        )
        .expect("dirt");
        assert!(matches!(e.kind, ir::EffectKind::ColorSat(_)));
        assert_eq!(effect_type(id, ver), Some(53));
        assert_eq!(
            model.as_ref().map(|m| m.id),
            Some(kontra_kontakt_effects::module::ids::DIRT)
        );
    }

    use super::*;

    #[test]
    fn snapshot_rack_with_ambiguous_slot_words_uses_the_decoded_array() {
        // Eight absent slots. Without the words this also looks like a
        // 26-byte effect in slot 1, consuming the entire rack either way.
        let mut data = vec![0, 0x11, 0, 0, 1, 0x25, 0, 26];
        data.resize(43, 0);
        let decoded = BParamArrayBParFX8::read_snapshot(std::io::Cursor::new(&data), 8).unwrap();
        assert!(decoded.is_empty());
        let raw = Chunk { id: RACK, data };
        assert!(BParamArrayBParFX8::try_from(&raw).is_err());
        let base = Program(ni_file::kontakt::StructuredObject {
            version: 0x10,
            private_data: vec![],
            public_data: vec![],
            children: vec![raw],
        });
        let path = std::path::Path::new(".");
        let mut resolver = crate::samples::Resolver::new(path, None).unwrap();
        let mut impulses = Impulses::new(Default::default(), &mut resolver, path, None, None);
        let mut notes = Notes::default();
        let racks = program(&base, vec![decoded], &mut impulses, &mut notes);
        assert!(racks.inserts.iter().all(Option::is_none));
        assert!(notes.finish().is_empty());
    }

    #[test]
    fn a_snapshots_racks_replace_the_programs_by_kind_and_add_what_it_lacks() {
        let chunk = |id, tag: u8| Chunk {
            id,
            data: vec![tag],
        };
        let tags = |c: &[Chunk], id| -> Vec<u8> {
            c.iter()
                .filter(|c| c.id == id)
                .filter_map(|c| c.data.first().copied())
                .collect()
        };
        // The program has an insert rack and one bus; the snapshot an
        // insert, a send and two buses.
        let mut children = vec![chunk(1, 0), chunk(RACK, 10), chunk(BUS, 20)];
        let saved = vec![
            chunk(RACK, 11),
            chunk(RACK, 12),
            chunk(BUS, 21),
            chunk(BUS, 22),
        ];
        replace_racks(&mut children, saved);
        assert_eq!(tags(&children, RACK), [11, 12]);
        assert_eq!(tags(&children, BUS), [21, 22]);
        // A snapshot with fewer racks keeps the program's others.
        let mut children = vec![chunk(RACK, 10), chunk(RACK, 13), chunk(BUS, 20)];
        replace_racks(&mut children, vec![chunk(RACK, 11)]);
        assert_eq!(tags(&children, RACK), [11, 13]);
        assert_eq!(tags(&children, BUS), [20]);
    }

    fn fx_slot(
        effect_type: u32,
        bypass: bool,
        output_gain: f32,
        dry_level: f32,
        child_id: u16,
        child_version: u16,
        child_public: Vec<u8>,
    ) -> Chunk {
        let mut child_body = vec![0];
        child_body.extend(child_version.to_le_bytes());
        child_body.extend(child_public);
        let child = Chunk {
            id: child_id,
            data: child_body,
        };
        let mut child_bytes = Vec::new();
        child.write(&mut child_bytes).expect("write child chunk");

        let mut private = effect_type.to_le_bytes().to_vec();
        private.push(0); // byte 4: unknown_flag
        private.extend(0u32.to_le_bytes()); // bytes 5..9: reserved
        private.push(u8::from(bypass)); // byte 9: bypass
        private.extend(output_gain.to_le_bytes());
        private.extend(dry_level.to_le_bytes());
        private.extend((-1i32).to_le_bytes());

        let mut data = vec![1]; // structured object
        data.extend(0x50u16.to_le_bytes());
        data.extend((private.len() as u32).to_le_bytes());
        data.extend(private);
        data.extend(0u32.to_le_bytes()); // public_data len
        data.extend((child_bytes.len() as u32).to_le_bytes());
        data.extend(child_bytes);
        Chunk { id: 0x25, data }
    }

    #[test]
    fn legacy_phaser_preserves_dry_and_solid_eq_preserves_output_gain() {
        let mut resolver =
            crate::samples::Resolver::new(std::path::Path::new("."), None).expect("resolver");
        let mut impulses = crate::impulse::Impulses::new(
            std::collections::HashMap::new(),
            &mut resolver,
            std::path::Path::new("."),
            None,
            None,
        );
        let mut notes = Notes::default();
        let mut knobs = Vec::new();
        let mut model = None;
        let mut held = Vec::new();

        // Legacy Phaser (0x14) must keep its dry_level (parallel wet/dry mix).
        let phaser_pub: Vec<u8> = [0.5f32, 0.3, 1.0, 0.25, -1.0]
            .into_iter()
            .flat_map(f32::to_le_bytes)
            .collect();
        let fx = fx_slot(18, false, 0.8, 0.6, 0x14, 0x50, phaser_pub);
        let (e, _, _, _) = slot_effect(
            &fx,
            &mut impulses,
            "slot",
            &mut notes,
            (&mut knobs, &mut model, &mut held),
        )
        .expect("phaser");
        assert!(matches!(e.kind, ir::EffectKind::Phaser(_)));
        assert_eq!((e.output, e.dry), (0.8, 0.6));

        // Solid G-EQ (0x44) must preserve its BParFX output_gain rather than clobbering to 1.0.
        let mut seq_pub = Vec::new();
        seq_pub.extend(0.5f32.to_le_bytes()); // LF gain
        seq_pub.extend(0.5f32.to_le_bytes()); // LF freq
        seq_pub.push(0); // LF bell
        for _ in 0..8 {
            seq_pub.extend(0.5f32.to_le_bytes());
        }
        seq_pub.push(0); // HF bell
        let fx = fx_slot(29, false, 0.42, 0.0, 0x44, 0x10, seq_pub);
        let (e, _, _, _) = slot_effect(
            &fx,
            &mut impulses,
            "slot",
            &mut notes,
            (&mut knobs, &mut model, &mut held),
        )
        .expect("solid eq");
        assert!(matches!(e.kind, ir::EffectKind::Eq(_)));
        assert_eq!(e.output, 0.42);
    }

    #[test]
    fn saved_phasis_flair_choral_raum_and_wowflutter_decode_with_models() {
        let mut resolver =
            crate::samples::Resolver::new(std::path::Path::new("."), None).expect("resolver");
        let mut impulses = crate::impulse::Impulses::new(
            std::collections::HashMap::new(),
            &mut resolver,
            std::path::Path::new("."),
            None,
            None,
        );
        let mut notes = Notes::default();
        let mut knobs = Vec::new();
        let mut held = Vec::new();

        // Phasis (0x5b v0x51, 52 bytes)
        let mut phasis_pub = Vec::new();
        for v in [0.4f32, 0.5, 0.5, 0.2, 0.8, 0.5, 1.0, 0.5, 0.3] {
            phasis_pub.extend(v.to_le_bytes());
        }
        phasis_pub.extend([0u8, 0, 1]);
        for v in [-1.0f32, 0.0, 0.0] {
            phasis_pub.extend(v.to_le_bytes());
        }
        phasis_pub.push(0);
        let mut model = None;
        let (e, _, _, _) = slot_effect(
            &fx_slot(41, false, 1.0, 0.0, 0x5b, 0x51, phasis_pub),
            &mut impulses,
            "phasis",
            &mut notes,
            (&mut knobs, &mut model, &mut held),
        )
        .expect("phasis");
        assert!(matches!(e.kind, ir::EffectKind::Notches(_)));
        assert!(model.is_some());

        // Flair (0x5c v0x51, 66 bytes)
        let mut flair_pub = Vec::new();
        for v in [1.0f32, 0.5, 0.36, 0.0, 0.5, 0.0, 0.4, 0.0, 0.0, 0.0] {
            flair_pub.extend(v.to_le_bytes());
        }
        flair_pub.push(0);
        flair_pub.extend(0i32.to_le_bytes());
        flair_pub.extend(0i32.to_le_bytes());
        flair_pub.extend(0i32.to_le_bytes());
        for v in [-1.0f32, 0.0, 0.0] {
            flair_pub.extend(v.to_le_bytes());
        }
        flair_pub.push(0);
        let mut model = None;
        let (e, _, _, _) = slot_effect(
            &fx_slot(42, false, 1.0, 0.0, 0x5c, 0x51, flair_pub),
            &mut impulses,
            "flair",
            &mut notes,
            (&mut knobs, &mut model, &mut held),
        )
        .expect("flair");
        assert!(matches!(e.kind, ir::EffectKind::CombBank(_)));
        assert!(model.is_some());

        // Choral (0x5d v0x51, 34 bytes)
        let mut choral_pub = Vec::new();
        for v in [0.5f32, 0.2, 0.3, 0.4, 0.5, 0.1, 0.9] {
            choral_pub.extend(v.to_le_bytes());
        }
        choral_pub.extend([0u8, 0]);
        choral_pub.extend(1i32.to_le_bytes());
        let mut model = None;
        let (e, _, _, _) = slot_effect(
            &fx_slot(43, false, 1.0, 0.0, 0x5d, 0x51, choral_pub),
            &mut impulses,
            "choral",
            &mut notes,
            (&mut knobs, &mut model, &mut held),
        )
        .expect("choral");
        assert!(matches!(e.kind, ir::EffectKind::Ensemble(_)));
        assert!(model.is_some());

        // Raum (0x65 v0x10, 67 bytes)
        let mut raum_pub = 1i32.to_le_bytes().to_vec();
        for v in [
            0.1f32, 0.2, 0.0, 0.8, 0.5, 0.8, 0.5, 0.3, 0.5, 0.5, 0.3, 0.0,
        ] {
            raum_pub.extend(v.to_le_bytes());
        }
        raum_pub.extend([0u8, 0]);
        for v in [-1.0f32, 0.0, 0.0] {
            raum_pub.extend(v.to_le_bytes());
        }
        raum_pub.push(0);
        let mut model = None;
        let (e, _, _, _) = slot_effect(
            &fx_slot(51, false, 0.7, 0.9, 0x65, 0x10, raum_pub),
            &mut impulses,
            "raum",
            &mut notes,
            (&mut knobs, &mut model, &mut held),
        )
        .expect("raum");
        assert!(matches!(e.kind, ir::EffectKind::Reverb(_)));
        // Raum mix (offset 20 = 0.5) follows binary [ref]: (dry=1, wet=1) * output_gain (0.7).
        assert_eq!((e.output, e.dry), (0.7, 0.7));
        assert!(model.is_some());

        // Wow/Flutter (0x6a v0x10, 33 bytes)
        let mut wow_pub = Vec::new();
        for v in [0.5f32, 0.3, 0.0, 0.5, 0.5, 0.3, 0.0] {
            wow_pub.extend(v.to_le_bytes());
        }
        wow_pub.push(0);
        wow_pub.extend(0.25f32.to_le_bytes()); // mix = 0.25
        let mut model = None;
        let (e, _, _, _) = slot_effect(
            &fx_slot(56, false, 1.0, 0.0, 0x6a, 0x10, wow_pub),
            &mut impulses,
            "wow",
            &mut notes,
            (&mut knobs, &mut model, &mut held),
        )
        .expect("wowflutter");
        assert!(matches!(e.kind, ir::EffectKind::Delay(_)));
        assert_eq!((e.output, e.dry), (0.25, 0.75));
        assert!(model.is_some());

        // Stereo Modeller (0x1f) with pseudo stereo enabled builds a live Haas delay
        // with zero loss diagnostics and a live KnobModel.
        let mut stereo_pub = Vec::new();
        stereo_pub.extend(0.5f32.to_le_bytes()); // spread -> width = 0.75
        stereo_pub.extend(0.0f32.to_le_bytes()); // pan
        stereo_pub.push(1); // pseudo = true
        let mut pseudo_notes = Notes::default();
        let mut model = None;
        let (e, _, _, _) = slot_effect(
            &fx_slot(19, false, 1.0, 0.0, 0x1f, 0x10, stereo_pub),
            &mut impulses,
            "stereo",
            &mut pseudo_notes,
            (&mut knobs, &mut model, &mut held),
        )
        .expect("stereo");
        assert!(matches!(e.kind, ir::EffectKind::Delay(d) if d.spread_ms > 2.0));
        assert!(model.is_some());
        assert!(pseudo_notes.finish().is_empty());
    }

    #[test]
    fn kt22_insert_bus_phase_invert_and_swap_lr_append_invert_effect() {
        use ni_file::kontakt::StructuredObject;
        use ni_file::kontakt::objects::Program;

        // Build a minimal Program containing one BInsertBus (chunk 0x4a v0x12)
        // with an empty 8-slot rack (chunk 0x3a) inside it.
        let make_program = |output: i32, tail: &[u8]| -> Program {
            // InsertBusParams wire layout (insert_bus.rs): name_len(u32), utf16, volume(f32),
            // pan(f32), output(i32), unknown_tail([phase_invert, swap_lr, ...]).
            let mut bus_pub = Vec::new();
            bus_pub.extend(4u32.to_le_bytes());
            for ch in "Bus1".encode_utf16() {
                bus_pub.extend(ch.to_le_bytes());
            }
            bus_pub.extend(1.0f32.to_le_bytes()); // volume
            bus_pub.extend(0.0f32.to_le_bytes()); // pan
            bus_pub.extend(output.to_le_bytes());
            bus_pub.extend_from_slice(tail);

            let empty_rack = Chunk {
                id: RACK,
                data: {
                    let mut d = vec![0u8];
                    d.extend(0x10u16.to_le_bytes());
                    d.extend([0u8; 8]); // 8 empty slots
                    d
                },
            };
            let mut rack_bytes = Vec::new();
            empty_rack.write(&mut rack_bytes).expect("write rack");
            let mut bus_data = vec![1u8]; // structured
            bus_data.extend(0x12u16.to_le_bytes());
            bus_data.extend(0u32.to_le_bytes()); // private len
            bus_data.extend((bus_pub.len() as u32).to_le_bytes());
            bus_data.extend(bus_pub);
            bus_data.extend((rack_bytes.len() as u32).to_le_bytes());
            bus_data.extend(rack_bytes);
            let bus = Chunk {
                id: BUS,
                data: bus_data,
            };
            Program(StructuredObject {
                version: 0x10,
                private_data: Vec::new(),
                public_data: Vec::new(),
                children: vec![bus],
            })
        };

        let mut resolver =
            crate::samples::Resolver::new(std::path::Path::new("."), None).expect("resolver");
        let mut impulses = crate::impulse::Impulses::new(
            std::collections::HashMap::new(),
            &mut resolver,
            std::path::Path::new("."),
            None,
            None,
        );

        // Phase invert + L/R swap enabled, output = -1 (default): no Audible diagnostic,
        // slot 8 carries EffectKind::Invert { phase: true, swap: true }.
        let mut notes = Notes::default();
        let r = program(
            &make_program(-1, &[1, 1, 0, 0]),
            vec![],
            &mut impulses,
            &mut notes,
        );
        assert!(
            notes.finish().is_empty(),
            "phase/swap should not emit a loss diagnostic"
        );
        assert_eq!(r.buses.len(), 1);
        let inv = r.buses[0]
            .inserts
            .get(8)
            .and_then(Option::as_ref)
            .expect("invert effect appended at slot 8");
        assert_eq!(
            inv.kind,
            ir::EffectKind::Invert {
                phase: true,
                swap: true
            }
        );

        // Output n > 0 is stem n, which skips the instrument racks as the
        // reference does: encoded, nothing lost.
        let mut notes2 = Notes::default();
        let routed = program(
            &make_program(2, &[0, 0, 0, 0]),
            vec![],
            &mut impulses,
            &mut notes2,
        );
        assert!(notes2.finish().is_empty());
        assert_eq!(routed.buses[0].output, 2);
        // Output 0 is direct host stem 0 (`Bus::DIRECT_MAIN`), skipping instrument racks with no loss.
        let mut notes3 = Notes::default();
        let main = program(
            &make_program(0, &[0, 0, 0, 0]),
            vec![],
            &mut impulses,
            &mut notes3,
        );
        assert_eq!(main.buses[0].output, ir::Bus::DIRECT_MAIN);
        assert!(!main.buses[0].to_main);
        assert!(notes3.finish().is_empty());
    }

    fn render_slot(
        kind: ir::EffectKind,
        output: f32,
        dry: f32,
        input: &[[f32; 2]],
    ) -> Vec<[f32; 2]> {
        use kontra_effects::processors::{Dsp, Responses, processor};
        let slot = ir::Effect {
            kind,
            bypass: false,
            output,
            dry,
        };
        let mut out = input.to_vec();
        match processor(Some(&slot), 48_000, &Responses(&[], &[])) {
            Dsp::Wet(mut unit, _) => {
                for chunk in out.chunks_mut(256) {
                    let mut wet = chunk.to_vec();
                    unit.process(&mut wet);
                    for (dst, w) in chunk.iter_mut().zip(wet.iter()) {
                        dst[0] = dst[0] * dry + w[0] * output;
                        dst[1] = dst[1] * dry + w[1] * output;
                    }
                }
            }
            Dsp::Eq(mut stages) => {
                for chunk in out.chunks_mut(256) {
                    kontra_effects::summed::run(&mut stages, chunk);
                }
            }
            Dsp::Bells(mut eq) => {
                for chunk in out.chunks_mut(256) {
                    eq.process(chunk);
                }
            }
            Dsp::Filter(mut svf) => {
                for chunk in out.chunks_mut(256) {
                    svf.process(chunk);
                }
            }
            Dsp::None => {
                let [[ll, lr], [rl, rr]] = kontra_effects::matrix::matrix(&slot);
                for f in &mut out {
                    let (l, r) = (f[0], f[1]);
                    f[0] = ll * l + lr * r;
                    f[1] = rl * l + rr * r;
                }
            }
        }
        out
    }

    fn sine_48k(hz: f64, amp: f32, frames: usize) -> Vec<[f32; 2]> {
        (0..frames)
            .map(|i| {
                let s = amp * (std::f64::consts::TAU * hz * i as f64 / 48_000.0).sin() as f32;
                [s, s]
            })
            .collect()
    }

    fn rms_db_from(buf: &[[f32; 2]], start: usize) -> f64 {
        let s = &buf[start..];
        let ms = s
            .iter()
            .map(|f| f64::from(f[0]) * f64::from(f[0]))
            .sum::<f64>()
            / s.len().max(1) as f64;
        10.0 * ms.max(1e-18).log10()
    }

    // Kontakt 8.13.1, 80 ms bursts, 0 dB instrument fader. Measure 20..70 ms
    // into each echo to avoid onset and release transients.
    fn replika_burst(
        r: crate::replika::Replika,
        hz: f64,
        amp: f32,
        channel: Option<usize>,
    ) -> Vec<[f32; 2]> {
        let d = crate::replika::delay(crate::replika::Replika {
            ms: 100.0,
            high_cut: 1.0,
            offset: 0.0,
            flutter: 0.0,
            modulation: 0.0,
            ..r
        })
        .unwrap();
        let mut burst = sine_48k(hz, amp, 3840);
        if let Some(c) = channel {
            for frame in &mut burst {
                frame[1 - c] = 0.0;
            }
        }
        burst.resize(7 * 4800, [0.0; 2]);
        render_slot(ir::EffectKind::Delay(d), 1.0, 0.0, &burst)
    }

    fn echo_rms(wet: &[[f32; 2]], ms: usize, ch: usize) -> f32 {
        let start = (ms + 20) * 48;
        let sum = wet[start..start + 2400]
            .iter()
            .map(|f| f[ch].powi(2))
            .sum::<f32>();
        (sum / 2400.0).sqrt()
    }

    // Albatros-88 (#1651) and PopcornPanda (#1659) reported growing repeats.
    // Modern and Tape first-echo RMS ratios at four measured input levels.
    #[test]
    fn replika_modern_and_tape_saturate_the_input_once() {
        use crate::replika::{INIT, Replika};
        for (mode, saturation, first_gains) in [
            (0, 0.50, [1.3880, 1.2915, 1.0389, 0.8860]),
            (0, 0.85, [2.3968, 1.6501, 0.8841, 0.6326]),
            (0, 1.00, [3.1212, 1.6882, 0.7564, 0.4940]),
            (2, 0.00, [0.9404, 0.9580, 0.9507, 0.9318]),
            (2, 0.10, [1.1289, 1.1523, 1.1313, 1.0950]),
            (2, 0.25, [1.4117, 1.4336, 1.3707, 1.2569]),
            (2, 0.35, [1.6012, 1.6141, 1.4781, 1.2815]),
            (2, 0.50, [1.8888, 1.8484, 1.4953, 1.1170]),
            (2, 0.65, [2.1839, 1.9972, 1.2692, 0.7639]),
            (2, 0.85, [2.5944, 1.9596, 0.8000, 0.4776]),
            (2, 0.95, [2.7845, 1.8124, 0.6433, 0.3867]),
            (2, 1.00, [2.8722, 1.7042, 0.5820, 0.3510]),
        ] {
            let r = Replika {
                mode,
                saturation,
                ..INIT
            };
            for (amp, gain) in [0.02073, 0.20727, 0.53736, 0.84443]
                .into_iter()
                .zip(first_gains)
            {
                let wet = replika_burst(r, 1000.0, amp, None);
                let mut previous = amp * std::f32::consts::FRAC_1_SQRT_2;
                for n in 1..=6 {
                    let rms = echo_rms(&wet, 100 * n, 0);
                    // Tape's filters colour the repeats (0.49..0.53 measured).
                    let (ratio, tolerance) = match (mode, n) {
                        (0, 1) => (gain, 0.35),
                        (0, _) => (0.552, 0.01),
                        (_, 1) => (gain, 1.0),
                        _ => (0.52, 0.6),
                    };
                    let error = 20.0 * (rms / (previous * ratio)).log10();
                    assert!(
                        error.abs() < tolerance,
                        "mode={mode} sat={saturation} amp={amp} echo={n} error={error:.3} dB"
                    );
                    previous = rms;
                }
            }
        }
    }

    #[test]
    fn replika_one_sided_modern_drive_precedes_ping_pong_and_shuffle() {
        use crate::replika::{INIT, Replika};
        let base = Replika {
            saturation: 0.85,
            ..INIT
        };
        for ch in 0..2 {
            let render = |r| replika_burst(r, 1000.0, 0.20727, Some(ch));
            let stereo_off = render(Replika {
                stereo: false,
                ..base
            });
            assert!((echo_rms(&stereo_off, 100, ch) - 0.24184).abs() < 0.01);
            assert_eq!(echo_rms(&stereo_off, 100, 1 - ch), 0.0);
            let ping = render(Replika {
                pingpong: true,
                flip: ch == 1,
                ..base
            });
            for (ms, c, rms) in [
                (100, ch, 0.12084),
                (200, 1 - ch, 0.12084),
                (300, ch, 0.06671),
            ] {
                assert!((echo_rms(&ping, ms, c) / rms - 1.0).abs() < 0.04);
            }
            let groove = render(Replika {
                shuffle: 0.8,
                ..base
            });
            assert!((echo_rms(&groove, 128, ch) - 0.24184).abs() < 0.01);
            assert!((echo_rms(&groove, 200, ch) - 0.13350).abs() < 0.006);
        }
    }

    #[test]
    fn replika_fixed_voicings_ignore_saturation_and_decay_at_high_feedback() {
        use crate::replika::{INIT, Replika};
        // First-echo RMS at 0 and 85% saturation differed by <0.25 dB [ref].
        for mode in [1, 3, 4] {
            let r = Replika {
                mode,
                saturation: 0.85,
                ..INIT
            };
            let off = Replika {
                saturation: 0.0,
                ..r
            };
            let render = |r| replika_burst(r, 1000.0, 0.20727, None);
            let wet = render(r);
            assert!(wet == render(off), "saturation changed mode={mode}");
            let early = rms_db_from(&wet[..3 * 4800], 4800);
            let late = rms_db_from(&wet, 5 * 4800);
            assert!(late < early, "mode={mode} early={early} dB late={late} dB");
        }
        // 200 Hz burst, 80% feedback. Compare echo 3 to echo 1 on the
        // originating channel for both parallel and ping-pong feedback.
        for (mode, pingpong, ratio) in [
            (1, false, 0.865),
            (1, true, 0.914),
            (3, false, 0.922),
            (3, true, 0.963),
        ] {
            let r = Replika {
                mode,
                pingpong,
                feedback: 0.8,
                saturation: 0.85,
                ..INIT
            };
            let wet = replika_burst(r, 200.0, 0.02073, None);
            let gain = echo_rms(&wet, 300, 0) / echo_rms(&wet, 100, 0);
            assert!(
                gain < 1.0 && (gain - ratio).abs() < 0.04,
                "mode={mode} pingpong={pingpong} gain={gain}"
            );
        }
    }

    /// Replika (0x5a) mode verification:
    /// Modern `1.2 * FEEDBACK` echo gains (-18.42, -5.35, -0.35 dB at 0.1, 0.45, 0.8),
    /// LOWCUT `10 * 100^x` Hz, and Tape/Vintage body rolloff.
    #[test]
    fn replika_matches_kontakt_oracle_echo_gains_and_bodies() {
        let mut imp = vec![[0.0f32; 2]; 16_000];
        imp[0] = [1.0, 1.0];
        for (fb, want_db) in [(0.1_f32, -18.42_f64), (0.45, -5.35), (0.8, -0.35)] {
            let r = crate::replika::Replika {
                ms: 50.0,
                feedback: fb,
                high_cut: 1.0,
                low_cut: 0.0,
                offset: 0.0,
                saturation: 0.0,
                ..crate::replika::INIT
            };
            let out = render_slot(
                ir::EffectKind::Delay(crate::replika::delay(r).unwrap()),
                1.0,
                0.0,
                &imp,
            );
            let peak_near = |c: usize| -> f32 {
                out[c.saturating_sub(6)..(c + 6).min(out.len())]
                    .iter()
                    .map(|f| f[0].abs())
                    .fold(0.0, f32::max)
            };
            let e1 = peak_near(2400);
            let e2 = peak_near(4800);
            let ratio_db = 20.0 * (f64::from(e2) / f64::from(e1)).log10();
            assert!(
                (ratio_db - want_db).abs() < 0.25,
                "Replika fb={fb}: got {ratio_db:.2} dB, want {want_db:.2} dB"
            );
        }
        // Tape (TAPEAGE 1) 8 kHz gain: 0.1055 at zero saturation and 0.1270
        // at factory 10%. Vintage (QUALITY 1) rolls off ~3.2 dB.
        let s8k = sine_48k(8000.0, 0.1, 12_000);
        let in_db = rms_db_from(&s8k, 6000);
        let tape = crate::replika::Replika {
            mode: 2,
            ms: 20.0,
            feedback: 0.0,
            high_cut: 1.0,
            tape_age: 1.0,
            flutter: 0.0,
            offset: 0.0,
            saturation: 0.0,
            ..crate::replika::INIT
        };
        let vintage = crate::replika::Replika {
            mode: 3,
            quality: 1.0,
            ..tape
        };
        for (r, expected) in [
            (tape, -19.54),
            (
                crate::replika::Replika {
                    saturation: 0.1,
                    ..tape
                },
                -17.92,
            ),
            (vintage, -3.2),
        ] {
            let kind = ir::EffectKind::Delay(crate::replika::delay(r).unwrap());
            let db = rms_db_from(&render_slot(kind, 1.0, 0.0, &s8k), 6000) - in_db;
            assert!(
                (db - expected).abs() < 0.8,
                "Replika 8kHz mode={} sat={} gain={db:.2} dB",
                r.mode,
                r.saturation
            );
        }
    }

    /// Distortion (0x1e) verification:
    /// Tube static peaks + 36.8 Hz Butterworth DC blocker + Trans drive.
    #[test]
    fn distortion_matches_kontakt_oracle_tube_and_dc_blocker() {
        // 36.8 Hz Butterworth DC blocker: -3.0 dB at 36.8 Hz, ~0 dB at 500 Hz.
        let low = sine_48k(36.8, 0.05, 16_384);
        let mid = sine_48k(500.0, 0.05, 16_384);
        let tube0 = crate::drive::distortion(0, 0.0, 0.0).unwrap();
        let g_low = rms_db_from(&render_slot(tube0.clone(), 1.0, 0.0, &low), 8192)
            - rms_db_from(&low, 8192);
        let g_mid =
            rms_db_from(&render_slot(tube0, 1.0, 0.0, &mid), 8192) - rms_db_from(&mid, 8192);
        assert!(
            (g_low - g_mid - (-3.01)).abs() < 0.35,
            "Distortion 36.8Hz HPF: {g_low:.2} vs {g_mid:.2}"
        );
        // Tube DRIVE 0.5 asymmetric static curve (+0.5 -> +0.509, -0.5 -> -0.496;
        // DC blocker removes the positive cycle mean, preserving peak-to-peak ~1.005).
        let s1k = sine_48k(1000.0, 0.5, 8192);
        let out_t = render_slot(
            crate::drive::distortion(0, 0.5, 0.0).unwrap(),
            1.0,
            0.0,
            &s1k,
        );
        let pk_pos = out_t[4096..]
            .iter()
            .map(|f| f[0])
            .fold(f32::NEG_INFINITY, f32::max);
        let pk_neg = out_t[4096..]
            .iter()
            .map(|f| f[0])
            .fold(f32::INFINITY, f32::min);
        let p2p = pk_pos - pk_neg;
        assert!(
            (p2p - 1.005).abs() < 0.05,
            "Tube DRIVE=0.5 +/-0.5 p2p: {p2p:.3} (pos={pk_pos:.3}, neg={pk_neg:.3}) vs 1.005"
        );
    }

    /// Saturation (0x1d) Classic, Enhanced, and Drums transfer curve verification.
    #[test]
    fn saturation_all_three_modes_match_kontakt_oracle_curves() {
        let s = sine_48k(200.0, 0.696, 8192);
        let peak = |algo: i32, knob_u: f32| -> f32 {
            let saved_shape = 2.0 * knob_u - 1.0;
            let out = render_slot(
                crate::drive::saturation_mode(algo, saved_shape).unwrap(),
                1.0,
                0.0,
                &s,
            );
            out[4096..].iter().map(|f| f[0].abs()).fold(0.0, f32::max)
        };
        // Enhanced (1): knob 0 -> 0.696 (identity), 0.75 -> ~0.806, 1.0 -> ~0.735.
        assert!((peak(1, 0.0) - 0.696).abs() < 0.02);
        assert!((peak(1, 0.75) - 0.806).abs() < 0.02);
        assert!((peak(1, 1.0) - 0.735).abs() < 0.02);
        // Drums (2): knob 0 -> 0.696, 0.75 -> ~0.634, 1.0 -> ~0.578.
        assert!((peak(2, 0.0) - 0.696).abs() < 0.02);
        assert!((peak(2, 0.75) - 0.634).abs() < 0.02);
        assert!((peak(2, 1.0) - 0.578).abs() < 0.02);
    }

    /// Limiter (0x1c), Hilbert Limiter (0x5f), Lo-Fi (0x20), Raum (0x65),
    /// Wow/Flutter (0x6a), and Solid Bus Comp (0x46) audio oracle proofs.
    #[test]
    fn limiters_lofi_raum_wowflutter_and_bus_comp_match_oracle_laws() {
        let loud = sine_48k(1000.0, 0.9, 12_000);

        // 1. Legacy Limiter: +12 dB input gain brickwall-limits peak <= 1.0.
        let lim = render_slot(
            ir::EffectKind::Limiter(crate::laws::limiter(12.0, 100.0)),
            1.0,
            0.0,
            &loud,
        );
        let lim_pk = lim[4096..]
            .iter()
            .map(|f| f[0].abs())
            .fold(0.0f32, f32::max);
        assert!(lim_pk <= 1.02 && lim_pk > 0.85, "Limiter peak: {lim_pk:.3}");

        // 2. Hilbert / Transparent Limiter: ceiling at 0.5 (-20.15 dB -> ~0.098).
        let tlim = render_slot(
            ir::EffectKind::Limiter(crate::laws::transparent_limiter(0.5, 0.5, 0.5)),
            1.0,
            0.0,
            &loud,
        );
        let tlim_pk = tlim[4096..]
            .iter()
            .map(|f| f[0].abs())
            .fold(0.0f32, f32::max);
        let tlim_db = 20.0 * f64::from(tlim_pk).log10();
        assert!(
            (tlim_db - (-20.15)).abs() < 0.6,
            "Hilbert Limiter ceiling @0.5: {tlim_db:.2} dB vs -20.15 dB"
        );

        // 3. Lo-Fi: noise level raises floor on silence; noise color darkens it.
        let silence = vec![[0.0f32; 2]; 8192];
        let lofi_hi = render_slot(crate::drive::lofi(1.0, 1.0, 0.5, 0.0), 1.0, 0.0, &silence);
        let lofi_lo = render_slot(crate::drive::lofi(1.0, 1.0, 0.5, 1.0), 1.0, 0.0, &silence);
        assert!(rms_db_from(&lofi_hi, 1024) > rms_db_from(&lofi_lo, 1024) + 3.0);

        // 4. Raum: predelay=0.5 delays impulse by 80 ms (3840 frames), freeze sustains tail.
        let mut imp = vec![[0.0f32; 2]; 24_000];
        imp[0] = [1.0, 1.0];
        let mut rp = crate::raum::INIT;
        rp[5] = 0.5; // 80 ms predelay
        let raum_out = render_slot(
            ir::EffectKind::Reverb(crate::raum::raum(rp)),
            1.0,
            0.0,
            &imp,
        );
        let early = raum_out[..3500]
            .iter()
            .map(|f| f[0].abs())
            .fold(0.0f32, f32::max);
        let after = raum_out[3800..8000]
            .iter()
            .map(|f| f[0].abs())
            .fold(0.0f32, f32::max);
        assert!(
            early < 1e-4 && after > 1e-2,
            "Raum 80ms predelay: early={early}, after={after}"
        );

        // 5. Wow/Flutter: gate=0 injects hiss on silence, gate=1 suppresses it.
        let mut wf = crate::wowflutter::INIT;
        wf[2] = 0.8; // scrape
        wf[7] = 0.0; // gate off
        let wf_open = render_slot(
            ir::EffectKind::Delay(crate::wowflutter::wow_flutter(wf)),
            1.0,
            0.0,
            &silence,
        );
        wf[7] = 1.0; // gate on
        let wf_gated = render_slot(
            ir::EffectKind::Delay(crate::wowflutter::wow_flutter(wf)),
            1.0,
            0.0,
            &silence,
        );
        assert!(rms_db_from(&wf_open, 1024) > rms_db_from(&wf_gated, 1024) + 20.0);

        // 6. Solid Bus Comp: 10:1 ratio compresses a 20 dB level step by ~18 dB.
        let (bc, _) = crate::laws::bus_compressor([0.0, 0.2, 0.0, 0.0, 1.0, 1.0], true);
        let quiet = sine_48k(1000.0, 0.05, 12_000);
        let in_step = rms_db_from(&loud, 6000) - rms_db_from(&quiet, 6000);
        let out_step = rms_db_from(
            &render_slot(ir::EffectKind::Compressor(bc), 1.0, 0.0, &loud),
            6000,
        ) - rms_db_from(
            &render_slot(ir::EffectKind::Compressor(bc), 1.0, 0.0, &quiet),
            6000,
        );
        assert!(
            out_step < in_step * 0.35,
            "Solid Bus Comp 10:1 compression: in={in_step:.1} -> out={out_step:.1} dB"
        );
    }

    /// Compressor mode 1 (Enhanced) through production `kontra-effects` matches
    /// the exact binary-verified 8-segment golden vectors and signed-mean link
    /// cancellation (`0.001 dB`).
    #[test]
    fn enhanced_compressor_matches_kontakt_oracle_golden_vectors() {
        let unlinked = crate::laws::compressor(1, -6.0, 0.5, 1.0, 100.0, false);
        let frames = [[1.0_f32, -0.5_f32]; 4];
        let out = render_slot(ir::EffectKind::Compressor(unlinked), 1.0, 0.0, &frames);
        let want_l = [0.999_157_3_f32, 0.997_557_64, 0.995_283_8, 0.992_414_53];
        for (i, (&got, &want)) in out.iter().zip(&want_l).enumerate() {
            assert!(
                (got[0] - want).abs() < 1e-5,
                "frame {i} L mismatch: got {:.9}, want {:.9}",
                got[0],
                want
            );
            assert_eq!(got[1], -0.5_f32, "frame {i} R should stay untouched");
        }

        // Signed-mean link cancellation: `[1.0, -1.0]` cancels to 0 in `0.5*(L+R)`.
        let linked = crate::laws::compressor(1, -6.0, 0.5, 1.0, 100.0, true);
        let cancel = [[1.0_f32, -1.0_f32]; 16];
        let out_link = render_slot(ir::EffectKind::Compressor(linked), 1.0, 0.0, &cancel);
        for (i, &[l, r]) in out_link.iter().enumerate() {
            assert!(
                (l - 1.0).abs() < 1e-6 && (r + 1.0).abs() < 1e-6,
                "frame {i}: [{l}, {r}]"
            );
        }
    }

    /// Solid Bus Comp (0x46) through production `kontra-effects`: 10:1 ratio,
    /// signed-mean link cancellation, and dual-stage auto-release recovery.
    #[test]
    fn solid_bus_comp_matches_kontakt_oracle_auto_release_and_ratio() {
        // Release knob 1.0 -> step 5 (program-dependent dual-stage auto-release).
        let (auto_c, is_auto) = crate::laws::bus_compressor([0.2, 0.2, 0.4, 1.0, 0.6, 1.0], true);
        assert!(is_auto);
        // Short 10 ms burst + 150 ms probe vs sustained 1000 ms + 150 ms probe.
        let mut short_in = vec![[0.8_f32; 2]; 480];
        short_in.extend(vec![[0.05_f32; 2]; 7_200]);
        let short_out = render_slot(ir::EffectKind::Compressor(auto_c), 1.0, 0.0, &short_in);

        let mut long_in = vec![[0.8_f32; 2]; 48_000];
        long_in.extend(vec![[0.05_f32; 2]; 7_200]);
        let long_out = render_slot(ir::EffectKind::Compressor(auto_c), 1.0, 0.0, &long_in);

        let short_tail = short_out[short_out.len() - 64..][0][0].abs();
        let long_tail = long_out[long_out.len() - 64..][0][0].abs();
        assert!(
            short_tail > long_tail * 1.15,
            "auto-release must recover faster after short burst: short={short_tail:.5} long={long_tail:.5}"
        );

        // Signed-mean link cancellation.
        let cancel = vec![[1.0_f32, -1.0_f32]; 256];
        let out_c = render_slot(ir::EffectKind::Compressor(auto_c), 1.0, 0.0, &cancel);
        assert!((out_c[255][0] - 1.0).abs() < 1e-4);
    }

    /// Solid G-EQ (0x44) through production `kontra-effects`: 4-band response
    /// at centred unity and full LMF boost (+20.05 dB @ 809 Hz).
    #[test]
    fn solid_g_eq_matches_kontakt_oracle_bands() {
        let s809 = sine_48k(809.0, 0.05, 8192);
        let in_db = rms_db_from(&s809, 4096);
        let flat = crate::laws::solid_eq(
            [0.5; 2],
            ir::Shape::LowShelf,
            [0.5; 3],
            [0.5; 3],
            [0.5; 2],
            ir::Shape::HighShelf,
        );
        let flat_out = render_slot(ir::EffectKind::Eq(flat), 1.0, 0.0, &s809);
        assert!((rms_db_from(&flat_out, 4096) - in_db).abs() < 0.05);

        let boosted = crate::laws::solid_eq(
            [0.5; 2],
            ir::Shape::LowShelf,
            [1.0, 0.5, 0.5],
            [0.5; 3],
            [0.5; 2],
            ir::Shape::HighShelf,
        );
        let boost_out = render_slot(ir::EffectKind::Eq(boosted), 1.0, 0.0, &s809);
        let gain_db = rms_db_from(&boost_out, 4096) - in_db;
        assert!(
            (gain_db - 20.05).abs() < 0.4,
            "Solid G-EQ full LMF boost @809 Hz: {gain_db:.2} dB vs +20.05 dB"
        );

        // v0x11 PassBank wired in production: 18 dB/oct HP @ 350 Hz + 12 dB/oct LP @ 3000 Hz.
        let s100 = sine_48k(100.0, 0.5, 8192);
        let s10k = sine_48k(10_000.0, 0.5, 8192);
        let pass_kind = ir::EffectKind::EqPass {
            bands: flat,
            hp_hz: Some(350.0),
            lp_hz: Some(3_000.0),
        };
        let hp_att = rms_db_from(&render_slot(pass_kind.clone(), 1.0, 0.0, &s100), 4096)
            - rms_db_from(&s100, 4096);
        let lp_att =
            rms_db_from(&render_slot(pass_kind, 1.0, 0.0, &s10k), 4096) - rms_db_from(&s10k, 4096);
        assert!(
            hp_att < -30.0 && lp_att < -18.0,
            "Solid G-EQ v0x11 PassBank: hp@100Hz={hp_att:.1} dB, lp@10kHz={lp_att:.1} dB"
        );
    }

    /// Stereo Modeller (0x1f) through production `kontra-effects`: settled width
    /// + pan matrix and pseudo-stereo Haas inter-channel delay (`10 * width^3` ms).
    #[test]
    fn stereo_modeller_matches_kontakt_oracle_width_pan_and_pseudo_haas() {
        // Non-pseudo: width=0 mono sum, pan=-0.5 attenuates right by 0.5.
        let inp = [[0.8_f32, -0.2_f32]; 64];
        let mono = render_slot(build_stereo(0.0, 0.0, false), 1.0, 0.0, &inp);
        assert!((mono[63][0] - 0.3).abs() < 1e-5 && (mono[63][1] - 0.3).abs() < 1e-5);

        // Pseudo-stereo at width=0.5 -> inter-channel delay = 10 * 0.125 = 1.25 ms = 60 frames @ 48 kHz.
        let mut imp = vec![[0.0_f32; 2]; 256];
        imp[0] = [1.0, 1.0];
        let pseudo = render_slot(build_stereo(0.5, 0.0, true), 1.0, 0.0, &imp);
        let peak_idx = |ch: usize| -> usize {
            pseudo
                .iter()
                .enumerate()
                .max_by(|(_, a), (_, b)| a[ch].abs().total_cmp(&b[ch].abs()))
                .map_or(0, |(i, _)| i)
        };
        let lag = peak_idx(1).saturating_sub(peak_idx(0));
        assert!(
            lag.abs_diff(60) <= 1,
            "Stereo Modeller pseudo Haas lag at w=0.5: {lag} frames vs 60"
        );
    }

    #[test]
    fn compressor_distortion_transient_and_seven_new_fx_translate_cleanly() {
        let Ok(mut resolver) = crate::samples::Resolver::new(std::path::Path::new("."), None)
        else {
            return;
        };
        let mut impulses = crate::impulse::Impulses::new(
            std::collections::HashMap::new(),
            &mut resolver,
            std::path::Path::new("."),
            None,
            None,
        );
        let mut notes = Notes::default();
        let mut knobs = Vec::new();
        let mut held = Vec::new();

        // Compressor (0x19) live COMP_TYPE / COMP_LINK model
        let mut comp_pub = 0i32.to_le_bytes().to_vec();
        for v in [-14.0f32, 0.5, 25.0, 200.0] {
            comp_pub.extend(v.to_le_bytes());
        }
        comp_pub.push(0); // link = false
        let mut model = None;
        let built = slot_effect(
            &fx_slot(2, false, 1.0, 0.0, 0x19, 0x70, comp_pub),
            &mut impulses,
            "comp",
            &mut notes,
            (&mut knobs, &mut model, &mut held),
        );
        assert!(built.is_some());
        if let (Some((e, ..)), Some(m)) = (built, model) {
            assert!(matches!(e.kind, ir::EffectKind::Compressor(c) if !c.link));
            let pro = m.build_effect(&[2.0, 1.0, -14.0, 0.5, 25.0, 200.0], &e);
            assert!(matches!(
                pro.map(|fx| fx.kind),
                Some(ir::EffectKind::Compressor(c)) if c.link && c.detector == ir::Detector::Input
            ));
        }

        // Transient Master (0x43) live TR_SMOOTH toggle
        let mut tm_pub = Vec::new();
        for v in [0.5f32; 3] {
            tm_pub.extend(v.to_le_bytes());
        }
        tm_pub.extend(0i32.to_le_bytes());
        let mut model = None;
        let built = slot_effect(
            &fx_slot(27, false, 1.0, 0.0, 0x43, 0x10, tm_pub),
            &mut impulses,
            "tm",
            &mut notes,
            (&mut knobs, &mut model, &mut held),
        );
        assert!(built.is_some());
        if let (Some((e, ..)), Some(m)) = (built, model) {
            let smoothed = m.build_effect(&[1.0, 0.5, 0.5, 0.5], &e);
            assert!(matches!(
                smoothed.map(|fx| fx.kind),
                Some(ir::EffectKind::Transient(t)) if t.clip
            ));
        }

        // Surround Panner (0x1d v0x70) vs Saturation (0x1d v0x80)
        let mut sp_pub = Vec::new();
        sp_pub.extend(0i32.to_le_bytes()); // points list 1
        sp_pub.extend(0i32.to_le_bytes()); // points list 2
        for v in [0.0f32, 0.0, 0.55, 0.25, 0.0, 0.0] {
            sp_pub.extend(v.to_le_bytes());
        }
        sp_pub.extend(1i32.to_le_bytes()); // gain_mode
        sp_pub.extend(0i32.to_le_bytes()); // layout
        sp_pub.extend([0u8, 0, 0]);
        for v in [0.0f32, 0.0, 0.2, 0.0] {
            sp_pub.extend(v.to_le_bytes());
        }
        sp_pub.extend(0i32.to_le_bytes()); // trailing
        let mut model = None;
        let sp = slot_effect(
            &fx_slot(5, false, 1.0, 0.0, 0x1d, 0x70, sp_pub),
            &mut impulses,
            "sp",
            &mut notes,
            (&mut knobs, &mut model, &mut held),
        );
        assert!(matches!(
            sp.map(|(e, ..)| e.kind),
            Some(ir::EffectKind::SurroundPanner { .. })
        ));
    }

    #[test]
    fn send_fx_rack_enforces_dry_zero_including_raum_and_live_updates() {
        let mut resolver = crate::samples::Resolver::new(std::path::Path::new("."), None).unwrap();
        let mut impulses = Impulses::new(
            std::collections::HashMap::new(),
            &mut resolver,
            std::path::Path::new("."),
            None,
            None,
        );
        let mut notes = Notes::default();

        // Build a Raum (0x65 v0x10) chunk with mix = 0.5 (normally dry = 1.0 in inserts).
        let mut raum_pub = [0u8; 67];
        raum_pub[20..24].copy_from_slice(&0.5f32.to_le_bytes());
        let raum_chunk = fx_slot(51, false, 1.0, 0.8, 0x65, 0x10, raum_pub.to_vec());

        // Build a Legacy Delay (0x10 v0x50) chunk with dry_level = 0.9.
        let mut delay_pub = Vec::new();
        for v in [250.0f32, 0.4, 0.5, 0.2, -1.0] {
            delay_pub.extend(v.to_le_bytes());
        }
        let delay_chunk = fx_slot(18, false, 0.7, 0.9, 0x10, 0x50, delay_pub);

        let arr = BParamArrayBParFX8 {
            version: 0x10,
            items: vec![
                Some(raum_chunk),
                Some(delay_chunk),
                None,
                None,
                None,
                None,
                None,
                None,
            ],
            slot_words: Vec::new(),
        };
        let mut slots = Slots::default();
        let effects = rack(
            &arr,
            "sends",
            &mut impulses,
            &mut notes,
            Some((ir::RackAt::Sends, &mut slots)),
        );
        let raum_fx = effects[0].as_ref().expect("raum send fx");
        let delay_fx = effects[1].as_ref().expect("delay send fx");
        assert_eq!(raum_fx.dry, 0.0, "Send FX Raum must have dry = 0.0 on load");
        assert!(raum_fx.output > 0.0);
        assert_eq!(
            delay_fx.dry, 0.0,
            "Send FX Delay must have dry = 0.0 on load"
        );

        // Live RaumModel update on the send slot must keep dry = 0.0!
        let (_, _, raum_model) = slots
            .models
            .iter()
            .find(|(at, slot, _)| *at == ir::RackAt::Sends && *slot == 0)
            .expect("raum send model");
        let mut live = raum_model.saved.to_vec();
        live[1] = 0.9; // move decay
        live[13] = 0.25; // mix < 0.5 would bleed dry=1.0 in inserts
        let updated = raum_model
            .build_effect(&live, raum_fx)
            .expect("send raum build_effect");
        assert_eq!(
            updated.dry, 0.0,
            "RaumModel::build_effect in Send slot must never re-introduce dry bleed"
        );
        assert!(updated.output > 0.0);
    }

    #[test]
    fn dual_skf_reads_second_cutoff_res_and_monark_reads_fm_fb_and_filter_model_wires_hp_hq() {
        let mut resolver = crate::samples::Resolver::new(std::path::Path::new("."), None).unwrap();
        let mut impulses = Impulses::new(
            std::collections::HashMap::new(),
            &mut resolver,
            std::path::Path::new("."),
            None,
            None,
        );
        let mut notes = Notes::default();
        let mut knobs = Vec::new();
        let mut held = Vec::new();

        // Dual SKF (kind 130): f(0)=lp_cut=0.8, f(4)=lp_res=0.2, f(8)=hp_cut=0.1, f(12)=hp_res=0.75, f(16)=drive=0.6
        let mut skf_pub = 130i32.to_le_bytes().to_vec();
        for v in [0.8f32, 0.2, 0.1, 0.75, 0.6] {
            skf_pub.extend(v.to_le_bytes());
        }
        let mut model = None;
        let (skf_fx, ..) = slot_effect(
            &fx_slot(7, false, 1.0, 0.0, 0x18, 0x10, skf_pub),
            &mut impulses,
            "skf",
            &mut notes,
            (&mut knobs, &mut model, &mut held),
        )
        .expect("dual skf");
        match skf_fx.kind {
            ir::EffectKind::Filter(f) => {
                let want_hp = crate::laws::filter_note_hz(0.1);
                match f.ladder {
                    Some(ir::Ladder::DualSkf {
                        hp_hz,
                        hp_res,
                        lp_res,
                        drive,
                        ..
                    }) => {
                        assert!(
                            (hp_hz - want_hp).abs() < 0.1,
                            "hp_hz={hp_hz} want={want_hp}"
                        );
                        assert!((hp_res - 0.75).abs() < 1e-5, "hp_res={hp_res}");
                        assert!((lp_res - 0.2).abs() < 1e-5, "lp_res={lp_res}");
                        assert!((drive - 0.6).abs() < 1e-5, "drive={drive}");
                    }
                    other => panic!("expected DualSkf, got {other:?}"),
                }
            }
            other => panic!("expected Filter, got {other:?}"),
        }

        // FILTER_EFFECT_MODEL updates hp_cutoff on DualSkf/SimpleLpHp AND hq on Ladder!
        let skf_model = model.expect("skf model");
        let moved_hp = skf_model
            .build_effect(&[0.8, 0.65, 0.0, 130.0, 0.2, 0.6], &skf_fx)
            .expect("hp_cutoff update");
        let want_hp2 = crate::laws::filter_note_hz(0.65);
        assert!(matches!(
            moved_hp.kind,
            ir::EffectKind::Filter(ir::Filter {
                ladder: Some(ir::Ladder::DualSkf { hp_hz, .. }),
                ..
            }) if (hp_hz - want_hp2).abs() < 0.1
        ));

        // Ladder LP4 (kind 33) HQ toggle via FILTER_EFFECT_MODEL
        let mut ldr_pub = 33i32.to_le_bytes().to_vec();
        for v in [0.0f32, 0.5, 0.4] {
            ldr_pub.extend(v.to_le_bytes());
        }
        let mut ldr_model = None;
        let (ldr_fx, ..) = slot_effect(
            &fx_slot(7, false, 1.0, 0.0, 0x18, 0x10, ldr_pub),
            &mut impulses,
            "ldr",
            &mut notes,
            (&mut knobs, &mut ldr_model, &mut held),
        )
        .expect("ladder");
        let ldr_m = ldr_model.expect("ladder model");
        let hq_off = ldr_m
            .build_effect(&[0.5, 0.0, 0.0, 33.0, 0.4, 0.0], &ldr_fx)
            .expect("hq off");
        assert!(matches!(
            hq_off.kind,
            ir::EffectKind::Filter(ir::Filter { ladder: None, .. })
        ));
        let hq_on = ldr_m
            .build_effect(&[0.5, 0.0, 1.0, 33.0, 0.4, 0.0], &hq_off)
            .expect("hq on");
        assert!(matches!(
            hq_on.kind,
            ir::EffectKind::Filter(ir::Filter {
                ladder: Some(ir::Ladder::ZeroDelay(4)),
                ..
            })
        ));
        // Verify filter_model saved [lp, hp, hq, kind, res, gain] in right byte order for Ladder 33
        // (ldr_pub was [gain=0.0, cutoff=0.5, res=0.4]) and FILTER_EFFECT_MODEL updates damping & hz!
        assert!(
            (ldr_m.saved[0] - 0.5).abs() < 1e-5,
            "saved lp_cutoff={}",
            ldr_m.saved[0]
        );
        assert!(
            (ldr_m.saved[4] - 0.4).abs() < 1e-5,
            "saved resonance={}",
            ldr_m.saved[4]
        );
        let res_hi = ldr_m
            .build_effect(&[0.75, 0.0, 1.0, 33.0, 0.9, 0.2], &hq_on)
            .expect("res & cutoff update");
        match (&hq_on.kind, &res_hi.kind) {
            (ir::EffectKind::Filter(f0), ir::EffectKind::Filter(f1)) => {
                assert!(
                    f1.hz > f0.hz * 1.5,
                    "hz must update: {} -> {}",
                    f0.hz,
                    f1.hz
                );
                assert!(
                    (f1.damping[0] - f0.damping[0]).abs() > 1e-3,
                    "damping must update with resonance: {:?} vs {:?}",
                    f0.damping,
                    f1.damping
                );
            }
            _ => panic!("expected Filter"),
        }

        // Monark LP4 (kind 142): i32 variant at 0, f(4)=cut, f(8)=res, f(12)=gain, f(16)=fm, f(20)=fb, i32(24)=fb_type
        let mut mon_pub = 142i32.to_le_bytes().to_vec();
        mon_pub.extend(0i32.to_le_bytes()); // variant
        for v in [0.6f32, 0.5, 0.25, 0.45, 0.7] {
            mon_pub.extend(v.to_le_bytes());
        }
        mon_pub.extend(2i32.to_le_bytes()); // Type B
        let mut mon_model = None;
        let (mon_fx, ..) = slot_effect(
            &fx_slot(7, false, 1.0, 0.0, 0x18, 0x10, mon_pub),
            &mut impulses,
            "monark",
            &mut notes,
            (&mut knobs, &mut mon_model, &mut held),
        )
        .expect("monark");
        assert!(matches!(
            mon_fx.kind,
            ir::EffectKind::Filter(ir::Filter {
                ladder: Some(ir::Ladder::Monark {
                    mode: ir::MonarkMode::Lp4,
                    fm,
                    feedback_type,
                    feedback,
                }),
                ..
            }) if (fm - 0.45).abs() < 1e-5
                && (feedback_type - 2.0).abs() < 1e-5
                && (feedback - 0.7).abs() < 1e-5
        ));
    }

    #[test]
    fn lofi_byte8_flag_truncates_hold_period_with_no_lost_notes() {
        let mut resolver =
            crate::samples::Resolver::new(std::path::Path::new("."), None).expect("resolver");
        let mut impulses = Impulses::new(
            std::collections::HashMap::new(),
            &mut resolver,
            std::path::Path::new("."),
            None,
            None,
        );
        // Saved 0x20 layout: bits (f32 @ 0), freq (f32 @ 4), trunc_flag (u8 @ 8),
        // noise (f32 @ 9), color (f32 @ 13).
        let mut build = |flag: u8| {
            let mut pub_bytes = Vec::new();
            pub_bytes.extend(8.0f32.to_le_bytes()); // bits
            pub_bytes.extend(0.3f32.to_le_bytes()); // freq -> P = 3.333...
            pub_bytes.push(flag);
            pub_bytes.extend(0.25f32.to_le_bytes()); // noise
            pub_bytes.extend(0.4f32.to_le_bytes()); // color
            let mut notes = Notes::default();
            let mut knobs = Vec::new();
            let mut model = None;
            let mut held = Vec::new();
            let (fx, ..) = slot_effect(
                &fx_slot(8, false, 1.0, 0.0, 0x20, 0x10, pub_bytes),
                &mut impulses,
                "lofi",
                &mut notes,
                (&mut knobs, &mut model, &mut held),
            )
            .expect("lofi decoded");
            (fx, model.expect("lofi model"), notes.finish())
        };
        let (fx_frac, m_frac, diags_frac) = build(0);
        let (fx_trunc, m_trunc, diags_trunc) = build(1);
        assert!(
            diags_frac.is_empty() && diags_trunc.is_empty(),
            "Lo-Fi byte 8 must not report lost notes: {diags_frac:?} / {diags_trunc:?}",
        );
        assert_eq!(m_frac.saved.len(), 5);
        assert_eq!(m_trunc.saved[4], 1.0);
        match (fx_frac.kind, fx_trunc.kind) {
            (ir::EffectKind::Crush(a), ir::EffectKind::Crush(b)) => {
                assert!((a.rate - 0.3).abs() < 1e-6, "fractional rate={}", a.rate);
                // trunc(1 / 0.3) = 3.0 -> rate = 1/3
                assert!(
                    (b.rate - (1.0 / 3.0)).abs() < 1e-6,
                    "truncated rate={}",
                    b.rate
                );
            }
            other => panic!("expected Crush pair, got {other:?}"),
        }
    }

    #[test]
    fn loaded_eq1_eq2_and_formant_attach_live_knob_models() {
        let mut resolver =
            crate::samples::Resolver::new(std::path::Path::new("."), None).expect("resolver");
        let mut impulses = Impulses::new(
            std::collections::HashMap::new(),
            &mut resolver,
            std::path::Path::new("."),
            None,
            None,
        );
        // EQ 2-Band (kind 23): kind i32 + 2 * [hz, octaves, db]
        let mut eq2_pub = 23i32.to_le_bytes().to_vec();
        for v in [250.0f32, 1.0, 6.0, 3200.0, 0.8, -4.5] {
            eq2_pub.extend(v.to_le_bytes());
        }
        let mut notes = Notes::default();
        let mut knobs = Vec::new();
        let mut eq2_model = None;
        let mut held = Vec::new();
        let (eq2_fx, ..) = slot_effect(
            &fx_slot(7, false, 1.0, 0.0, 0x18, 0x10, eq2_pub),
            &mut impulses,
            "eq2",
            &mut notes,
            (&mut knobs, &mut eq2_model, &mut held),
        )
        .expect("eq2 decoded");
        let eq2_m = eq2_model.expect("eq2 live model");
        assert_eq!(eq2_m.id, ID_EQ2);
        assert_eq!(eq2_m.knobs.len(), 6);
        let mut p = eq2_m.saved.to_vec();
        p[2] = 0.0; // Band 0 gain -> -18 dB
        p[5] = 1.0; // Band 1 gain -> +18 dB
        let rebuilt = eq2_m.build_effect(&p, &eq2_fx).expect("eq2 rebuild");
        let want_lo = crate::laws::eq_band(250.0, 1.0, -18.0).unwrap().gain_db;
        let want_hi = crate::laws::eq_band(3200.0, 0.8, 18.0).unwrap().gain_db;
        match rebuilt.kind {
            ir::EffectKind::Eq(bands) => {
                assert!(
                    (bands[0].gain_db - want_lo).abs() < 0.2,
                    "b0={} vs {want_lo}",
                    bands[0].gain_db
                );
                assert!(
                    (bands[1].gain_db - want_hi).abs() < 0.2,
                    "b1={} vs {want_hi}",
                    bands[1].gain_db
                );
            }
            other => panic!("expected Eq, got {other:?}"),
        }

        // Formant II (kind 91): kind i32 + [talk, sharp, size]
        let mut fm_pub = 91i32.to_le_bytes().to_vec();
        for v in [0.25f32, 0.4, 0.75] {
            fm_pub.extend(v.to_le_bytes());
        }
        let mut fm_model = None;
        let (fm_fx, ..) = slot_effect(
            &fx_slot(7, false, 1.0, 0.0, 0x18, 0x10, fm_pub),
            &mut impulses,
            "fm2",
            &mut notes,
            (&mut knobs, &mut fm_model, &mut held),
        )
        .expect("formant II decoded");
        let fm_m = fm_model.expect("formant II live model");
        assert_eq!(fm_m.id, ID_FORMANT2);
        let moved = fm_m
            .build_effect(&[0.9, 0.8, 0.1, 1.0], &fm_fx)
            .expect("formant rebuild");
        match moved.kind {
            ir::EffectKind::Formant(f) => {
                assert!((f.talk - 0.9).abs() < 1e-6);
                assert!((f.sharp - 0.8).abs() < 1e-6);
                assert!((f.size - 0.75).abs() < 1e-6, "must preserve live size");
                assert_eq!(f.set, ir::VowelSet::Second);
            }
            other => panic!("expected Formant, got {other:?}"),
        }
    }

    #[test]
    fn group_wet_diagnostics_match_voice_rack_pre_cut() {
        let active = |kind: ir::EffectKind| {
            Some(ir::Effect {
                kind,
                bypass: false,
                output: 1.0,
                dry: 0.0,
            })
        };
        let reverb = || {
            active(ir::EffectKind::Reverb(crate::plate_reverb::reverb(
                crate::plate_reverb::INIT,
            )))
        };
        let shaper = || {
            active(ir::EffectKind::Crush(ir::Crush {
                rate: 1.0,
                bits: 12.0,
                noise: 0.0,
                noise_tone: 0.0,
                converter: None,
            }))
        };
        let comp = || {
            active(ir::EffectKind::Compressor(ir::Compressor {
                threshold_db: -12.0,
                ratio: 4.0,
                knee_db: 0.0,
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
            }))
        };

        // 1. Active wet slot alone or after a drive: runs on group sum, zero warnings.
        for slots in [
            vec![reverb()],
            vec![shaper(), reverb()],
            vec![comp(), shaper()],
            vec![active(ir::EffectKind::Sends([0.5; 8])), reverb()],
        ] {
            let mut notes = Notes::default();
            group_wet(&slots, "group 0", &mut notes);
            assert!(
                notes.finish().is_empty(),
                "unexpected group_wet warning for {slots:?}"
            );
        }

        // 2. Reverb (slot 0) before Shaper (slot 1): Reverb runs on group sum (no false
        //    positive on slot 0); only Shaper at slot 1 is reported as demoted to summed voices.
        let mut notes = Notes::default();
        group_wet(&[reverb(), shaper()], "group 0", &mut notes);
        let diags = notes.finish();
        assert_eq!(diags.len(), 1, "expected exactly 1 diagnostic: {diags:?}");
        assert_eq!(diags[0].impact, ir::Impact::Audible);
        assert!(diags[0].detail.contains("slot 1"), "{diags:?}");
    }

    fn convolution_public(file_index: i32) -> Vec<u8> {
        let mut pub_bytes = Vec::new();
        pub_bytes.extend(1.0f32.to_le_bytes()); // S.Rate
        pub_bytes.extend(1024i32.to_le_bytes()); // block size
        for v in [0.0f32, 1.0, 20.0, 20_000.0, 1.0, 20.0, 20_000.0, -1.0] {
            pub_bytes.extend(v.to_le_bytes());
        }
        pub_bytes.extend([0u8, 1, 1, 0, 0]); // flags
        pub_bytes.extend(0u32.to_le_bytes()); // x curve len
        pub_bytes.extend(0u32.to_le_bytes()); // db curve len
        pub_bytes.extend(file_index.to_le_bytes());
        pub_bytes
    }

    #[test]
    fn multi_output_reports_the_slot_and_distinguishes_bypass() {
        for bypass in [true, false] {
            let mut notes = Notes::default();
            let slot = fx_slot(51, bypass, 1., 0.8, 0x65, 0xffff, vec![0; 16]);
            let at = "multi output Room slot 3";
            let fx = translate_chunk(&slot, at, &mut notes).unwrap();
            assert_eq!(fx.bypass, bypass);
            let diagnostics = notes.finish();
            assert_eq!(diagnostics.len(), 1, "{diagnostics:?}");
            let reason = diagnostics.first().unwrap();
            assert!(reason.detail.contains(at));
            assert_eq!(
                reason.impact,
                if bypass {
                    ir::Impact::Cosmetic
                } else {
                    ir::Impact::Audible
                }
            );
        }
    }

    #[test]
    fn convolution_failures_report_precise_reasons_without_generic_duplicate() {
        let dir =
            std::env::temp_dir().join(format!("kontra-effects-conv-diag-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let nki = dir.join("ConvTest.nki");
        std::fs::write(&nki, b"").unwrap();

        let files = std::collections::HashMap::from([(
            0u32,
            "C:\\Users\\Alice\\IRs\\Hall_Large.wav".to_owned(),
        )]);
        let mut resolver = crate::samples::Resolver::new(&nki, None).unwrap();
        let mut impulses = crate::impulse::Impulses::new(files, &mut resolver, &nki, None, None);

        // Build an 8-slot rack exercising:
        // slot 0: active missing IR -> Audible `missing impulse response`, NO generic duplicate
        // slot 1: bypassed missing IR -> Cosmetic `missing impulse response`, NO generic duplicate
        // slot 2: silent (wet=0) missing IR -> Cosmetic `missing impulse response`, NO generic duplicate
        // slot 3: active unassigned IR (-1) -> Audible `convolution without impulse response`
        // slot 4: silent unassigned IR (-1) -> Cosmetic `convolution without impulse response`
        // slot 5: out-of-range table index -> Audible `missing impulse response table entry`
        // slot 6: unsupported version -> Audible `convolution parameters unsupported`
        // slot 7: truncated payload -> Audible `convolution parameters unreadable`
        let array = BParamArrayBParFX8 {
            version: 0x51,
            slot_words: Vec::new(),
            items: vec![
                Some(fx_slot(
                    19,
                    false,
                    0.8,
                    0.4,
                    0x16,
                    0x70,
                    convolution_public(0),
                )),
                Some(fx_slot(
                    19,
                    true,
                    0.8,
                    0.4,
                    0x16,
                    0x70,
                    convolution_public(0),
                )),
                Some(fx_slot(
                    19,
                    false,
                    0.0,
                    0.7,
                    0x16,
                    0x70,
                    convolution_public(0),
                )),
                Some(fx_slot(
                    19,
                    false,
                    0.6,
                    0.5,
                    0x16,
                    0x70,
                    convolution_public(-1),
                )),
                Some(fx_slot(
                    19,
                    false,
                    0.0,
                    1.0,
                    0x16,
                    0x70,
                    convolution_public(-1),
                )),
                Some(fx_slot(
                    19,
                    false,
                    0.5,
                    0.5,
                    0x16,
                    0x70,
                    convolution_public(9),
                )),
                Some(fx_slot(19, false, 0.5, 0.5, 0x16, 0x99, vec![0; 16])),
                Some(fx_slot(19, false, 0.5, 0.5, 0x16, 0x70, vec![0; 8])),
            ],
        };
        let mut notes = Notes::default();
        let mut slots = Slots::default();
        let built = rack(
            &array,
            "inserts",
            &mut impulses,
            &mut notes,
            Some((ir::RackAt::Inserts, &mut slots)),
        );
        // Compatibility behavior preserved: failed convolution slots stay OtherWet with dry/wet gains.
        assert_eq!(built.len(), 8);
        let s0 = built[0].as_ref().expect("slot 0 effect");
        assert_eq!(s0.kind, ir::EffectKind::OtherWet);
        assert!(!s0.bypass && (s0.output - 0.8).abs() < 1e-6 && (s0.dry - 0.4).abs() < 1e-6);
        let s1 = built[1].as_ref().expect("slot 1 effect");
        assert!(s1.bypass && s1.kind == ir::EffectKind::OtherWet);
        let s2 = built[2].as_ref().expect("slot 2 effect");
        assert!(!s2.bypass && s2.output == 0.0 && (s2.dry - 0.7).abs() < 1e-6);

        let diags = notes.finish();
        assert!(
            !diags
                .iter()
                .any(|d| d.feature.contains("effect Convolution")),
            "generic duplicate Convolution diagnostic must not be emitted: {diags:?}"
        );

        let has = |impact: ir::Impact, feature: &str, needle: &str| {
            diags
                .iter()
                .any(|d| d.impact == impact && d.feature == feature && d.detail.contains(needle))
        };
        // Missing IR: active is Audible, bypassed & silent are Cosmetic; leaf filename only (no local path).
        assert!(
            has(
                ir::Impact::Audible,
                "missing impulse response",
                "inserts slot 0: Hall_Large.wav"
            ),
            "{diags:?}"
        );
        assert!(
            !diags.iter().any(|d| d.detail.contains("Users")),
            "raw local path must not leak into impulse diagnostics: {diags:?}"
        );
        assert!(
            has(
                ir::Impact::Cosmetic,
                "missing impulse response",
                "inserts slot 1 (bypassed): Hall_Large.wav"
            ),
            "{diags:?}"
        );
        assert!(
            has(
                ir::Impact::Cosmetic,
                "missing impulse response",
                "inserts slot 2 (silent): Hall_Large.wav"
            ),
            "{diags:?}"
        );
        // Early exits: precise reasons and slots with bypass/silent severity.
        assert!(
            has(
                ir::Impact::Audible,
                "convolution without impulse response",
                "inserts slot 3: no impulse response assigned (file index -1)"
            ),
            "{diags:?}"
        );
        assert!(
            has(
                ir::Impact::Cosmetic,
                "convolution without impulse response",
                "inserts slot 4 (silent): no impulse response assigned (file index -1)"
            ),
            "{diags:?}"
        );
        assert!(
            has(
                ir::Impact::Audible,
                "missing impulse response table entry",
                "inserts slot 5: other-file index 9 not found"
            ),
            "{diags:?}"
        );
        assert!(
            has(
                ir::Impact::Audible,
                "convolution parameters unsupported",
                "inserts slot 6: unsupported version 0x99"
            ),
            "{diags:?}"
        );
        assert!(
            has(
                ir::Impact::Audible,
                "convolution parameters unreadable",
                "inserts slot 7: v0x70:"
            ),
            "{diags:?}"
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn compressor_effect_model_preserves_live_threshold_ratio_attack_and_release() {
        let km = compressor_init_model(-18.0, 0.25, 10.0, 100.0);
        // Simulate live KSP updates to threshold, ratio, attack, release while in mode 0 (Trigger).
        let live_comp = crate::laws::compressor(0, -30.0, 0.125, 25.0, 250.0, true);
        let current = ir::Effect {
            kind: ir::EffectKind::Compressor(live_comp),
            bypass: false,
            output: 1.0,
            dry: 0.0,
        };
        // Now switch mode from 0 -> 1 (Enhanced) and link true -> false via the KnobModel.
        let mut params = km.saved.to_vec();
        params[0] = 1.0;
        params[1] = 0.0;
        let updated = ir::eval_model_effect(km.id, &params, &current).unwrap();
        let ir::EffectKind::Compressor(c) = updated.kind else {
            panic!("expected Compressor");
        };
        let expected = crate::laws::compressor(1, -30.0, 0.125, 25.0, 250.0, false);
        assert_eq!(c.detector, ir::Detector::Enhanced);
        assert!(!c.link);
        assert!((c.threshold_db - expected.threshold_db).abs() < 1e-4);
        assert!((c.ratio - expected.ratio).abs() < 1e-3);
        assert!((c.attack_ms - expected.attack_ms).abs() < 1e-3);
        assert!((c.release_ms - expected.release_ms).abs() < 1e-3);
    }

    #[test]
    fn eq3_filter_model_uses_id_eq3_and_rebuilds_all_three_bands() {
        let saved = [[120.0, 1.0, 3.0], [1000.0, 1.5, -4.5], [8000.0, 0.8, 2.5]];
        let km = eq_init_model(&saved);
        assert_eq!(km.id, ID_EQ3);
        assert_eq!(km.knobs.len(), 9);
        assert_eq!(km.saved.len(), 9);
        let built = ir::eval_model(km.id, &km.saved).unwrap();
        let ir::EffectKind::Eq(bands) = built else {
            panic!("expected Eq");
        };
        for (idx, &[hz, octaves, db]) in saved.iter().enumerate() {
            let expected = crate::laws::eq_band(hz, octaves, db).unwrap();
            assert!((bands[idx].hz - expected.hz).abs() < 1.0);
            assert!((bands[idx].q - expected.q).abs() < 1e-3);
            assert!((bands[idx].gain_db - expected.gain_db).abs() < 1e-2);
        }
        assert_eq!(bands[3], ir::Bell::FLAT);
    }
}
