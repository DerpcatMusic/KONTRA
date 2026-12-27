//! Pure group modulation-parameter mutations shared with the engine.

use kontra_ir::{self as ir, EnginePar};
use kontra_plan::par_laws::{
    CUBE, SIGNED_CUBE, SQUARE, STAGE_10S, STAGE_15S, STAGE_25S, attack_shape, attack_x,
    routed_envelope, routed_index, setting, stage_setting,
};
use kontra_plan::route_depth::{set_signed, signed};
use kontra_plan::{Group, is_dbd};
use kontra_voice::{Ahdsr, Quality, Unit};

const fn exp_affine(base: f32, shift: f32, scale: f32) -> ir::Law {
    ir::Law::ExpAffine {
        base,
        offset: 0.0,
        factor: 1.0,
        shift,
        scale,
    }
}

pub const GLIDE_MS: ir::Law = exp_affine(1_251.0, -1.0, 2.0);
pub const ENVF_ATTACK_MS: ir::Law = exp_affine(2_502.0 / 7.0, -2.0 / 7.0, 7.0);
pub const ENVF_RELEASE_MS: ir::Law = exp_affine(2_502.0 / 42.0, -2.0 / 42.0, 42.0);

#[inline]
#[must_use]
pub fn ms_to_frames(ms: f64, rate: u32) -> u32 {
    (ms * f64::from(rate) / 1000.0).round() as u32
}

#[inline]
#[must_use]
pub fn frames_to_ms(frames: u32, rate: u32) -> f64 {
    f64::from(frames) * 1000.0 / f64::from(rate)
}

#[must_use]
pub fn get_amp_stage(e: &Ahdsr, par: EnginePar, rate: u32) -> Option<f64> {
    match par {
        EnginePar::Attack => Some(stage_setting(&STAGE_15S, frames_to_ms(e.attack, rate))),
        EnginePar::Hold => Some(stage_setting(&STAGE_15S, frames_to_ms(e.hold, rate))),
        EnginePar::Decay => Some(stage_setting(&STAGE_25S, frames_to_ms(e.decay, rate))),
        EnginePar::Release => Some(stage_setting(&STAGE_25S, frames_to_ms(e.release, rate))),
        EnginePar::Sustain => Some(setting(&CUBE, f64::from(e.sustain))),
        EnginePar::AttackCurve => Some(attack_x(e.attack_shape)),
        _ => None,
    }
}

#[must_use]
pub fn is_amp_stage(par: EnginePar) -> bool {
    matches!(
        par,
        EnginePar::Attack
            | EnginePar::Hold
            | EnginePar::Decay
            | EnginePar::Release
            | EnginePar::Sustain
            | EnginePar::AttackCurve
    )
}

pub fn set_amp_stage(e: &mut Ahdsr, par: EnginePar, x: f64, rate: u32) -> bool {
    match par {
        EnginePar::Attack => {
            let v = ms_to_frames(STAGE_15S.eval_f64(x), rate);
            let changed = e.attack != v;
            e.attack = v;
            changed
        }
        EnginePar::Hold => {
            let v = ms_to_frames(STAGE_15S.eval_f64(x), rate);
            let changed = e.hold != v;
            e.hold = v;
            changed
        }
        EnginePar::Decay => {
            let v = ms_to_frames(STAGE_25S.eval_f64(x), rate);
            let changed = e.decay != v;
            e.decay = v;
            changed
        }
        EnginePar::Release => {
            let v = ms_to_frames(STAGE_25S.eval_f64(x), rate);
            let changed = e.release != v;
            e.release = v;
            changed
        }
        EnginePar::Sustain => {
            let v = CUBE.eval_f64(x) as f32;
            let changed = e.sustain.to_bits() != v.to_bits();
            e.sustain = v;
            changed
        }
        EnginePar::AttackCurve => {
            let v = attack_shape(x);
            let changed = e.attack_shape.to_bits() != v.to_bits();
            e.attack_shape = v;
            changed
        }
        _ => false,
    }
}

#[must_use]
pub fn uncarried(g: &mut Group, slot: i32, target: i32) -> Option<&mut f32> {
    let r = g.routes.iter_mut().find(|r| i32::from(r.slot) == slot)?;
    r.depths.get_mut(usize::try_from(target.max(0)).ok()?)
}

#[must_use]
pub fn group_held_at(h: &(i8, u32, i32), key: u32, slot: i32) -> bool {
    h.1 == key && (h.0 == -1 || i32::from(h.0) == slot)
}

#[must_use]
pub fn group_held(held: &[(i8, u32, i32)], key: u32, slot: i32) -> Option<&(i8, u32, i32)> {
    held.iter().find(|h| group_held_at(h, key, slot))
}

#[must_use]
pub fn sync_ms(unit: ir::Rate, tempo: f32) -> Option<f32> {
    let ms_per_beat = 60_000.0 / tempo.clamp(1.0, 999.0);
    match unit {
        ir::Rate::Steps { beats, count } => Some(beats * count * ms_per_beat),
        ir::Rate::Beats(beats) => Some(beats * ms_per_beat),
        ir::Rate::Hz(_) => None,
    }
}

#[must_use]
pub fn in_unit(rate: ir::Rate, unit: ir::Rate, tempo: f32) -> ir::Rate {
    let sec_per_beat = 60.0 / tempo.clamp(1.0, 999.0);
    let seconds = match rate {
        ir::Rate::Hz(hz) => 1.0 / hz.max(1e-3),
        ir::Rate::Beats(beats) => beats * sec_per_beat,
        ir::Rate::Steps { beats, count } => beats * count * sec_per_beat,
    };
    match (unit, rate) {
        (ir::Rate::Hz(_), ir::Rate::Hz(_)) => rate,
        (ir::Rate::Hz(_), _) => ir::Rate::Hz(1.0 / seconds),
        (ir::Rate::Steps { beats, .. }, ir::Rate::Steps { count, .. }) => {
            ir::Rate::Steps { beats, count }
        }
        (ir::Rate::Steps { beats, .. } | ir::Rate::Beats(beats), _) => ir::Rate::Steps {
            beats,
            count: (seconds / (beats * sec_per_beat)).round().max(1.0),
        },
    }
}

#[must_use]
pub fn flex_slope_x(k: f32) -> f64 {
    let f = 1.0 / (1.0 + (f64::from(k) * 0.5).exp());
    if f <= 0.5 {
        (f * 0.5).sqrt()
    } else {
        1.0 - ((1.0 - f) * 0.5).sqrt()
    }
}

#[must_use]
pub fn is_amp_slot(g: &Group, slot: i32) -> bool {
    g.mods
        .iter()
        .any(|m| i32::from(m.slot) == slot && m.route.target == ir::ParamAddr::AmpEnvelope)
}

#[must_use]
pub fn step_signed(g: &Group, slot: i32) -> bool {
    !g.mods
        .iter()
        .any(|m| i32::from(m.slot) == slot && m.route.target == ir::ParamAddr::Volume)
}

#[must_use]
pub fn get_follower_par(f: &ir::EnvelopeFollower, par: EnginePar) -> Option<i32> {
    let x = match par {
        EnginePar::FollowerAttack => stage_setting(&ENVF_ATTACK_MS, f64::from(f.attack_ms)),
        EnginePar::FollowerRelease => stage_setting(&ENVF_RELEASE_MS, f64::from(f.release_ms)),
        EnginePar::FollowerGainBoost => (f64::from(f.gain_db) / 24.0).clamp(0.0, 1.0),
        EnginePar::FollowerAdaption => (f64::from(f.adaption_ms) / 5_000.0).clamp(0.0, 1.0),
        _ => return None,
    };
    Some((x * 1e6).round() as i32)
}

pub fn set_follower_par(f: &mut ir::EnvelopeFollower, par: EnginePar, x: f64) -> bool {
    match par {
        EnginePar::FollowerAttack => {
            f.attack_ms = ENVF_ATTACK_MS.eval_f64(x) as f32;
            true
        }
        EnginePar::FollowerRelease => {
            f.release_ms = ENVF_RELEASE_MS.eval_f64(x) as f32;
            true
        }
        EnginePar::FollowerGainBoost => {
            f.gain_db = (x * 24.0) as f32;
            true
        }
        EnginePar::FollowerAdaption => {
            f.adaption_ms = (x.clamp(0.0, 1.0) * 5_000.0) as f32;
            true
        }
        _ => false,
    }
}

fn dbd_get(par: EnginePar, [d1, brk, d2]: [f32; 3]) -> i32 {
    let x = match par {
        EnginePar::Decay1 => stage_setting(&STAGE_25S, f64::from(d1)),
        EnginePar::BreakLevel => (f64::from(brk) / 3.0 + 1.0) * 0.5,
        _ => stage_setting(&STAGE_25S, f64::from(d2)),
    };
    (x.clamp(0.0, 1.0) * 1e6).round() as i32
}

fn dbd_set(par: EnginePar, x: f64) -> (usize, f32) {
    match par {
        EnginePar::Decay1 => (0, STAGE_25S.eval_f64(x) as f32),
        EnginePar::BreakLevel => (1, ((2.0 * x - 1.0) * 3.0) as f32),
        _ => (2, STAGE_25S.eval_f64(x) as f32),
    }
}

#[must_use]
pub fn get_mod_par(g: &Group, par: EnginePar, slot: i32, generic: i32) -> Option<i32> {
    if let Some(idx) = par.env_unit_index() {
        return Some(i32::from(*g.mod_sync.slot(slot)?.env_units.get(idx)?));
    }
    match par {
        EnginePar::IntModType => Some(g.mod_type_and_subtype(slot).0),
        EnginePar::IntModSubtype => Some(g.mod_type_and_subtype(slot).1),
        EnginePar::LfoDelayUnit => Some(i32::from(g.mod_sync.slot(slot)?.lfo_delay_unit)),
        EnginePar::GlideCoefUnit => g.glide.map(|_| i32::from(g.mod_sync.glide_unit)),
        EnginePar::EnvAhd => Some(if is_amp_slot(g, slot) {
            i32::from(g.envelope.one_shot)
        } else {
            let e = routed_envelope(g, slot)?;
            i32::from(e.stages && e.sustain.is_none())
        }),
        EnginePar::Decay1 | EnginePar::BreakLevel | EnginePar::Decay2 | EnginePar::DbdEasy => {
            let sync = g.mod_sync.slot(slot)?;
            let e = routed_envelope(g, slot)?;
            if !is_dbd(e, sync.dbd_easy) {
                return Some(0);
            }
            if par == EnginePar::DbdEasy {
                return Some(i32::from(sync.dbd_easy));
            }
            let vals = if sync.dbd_easy {
                sync.dbd_saved
            } else if let [p0, p1] = e.points.as_slice() {
                [p0.ms, p0.level, p1.ms]
            } else {
                return Some(0);
            };
            Some(dbd_get(par, vals))
        }
        EnginePar::FlexNumStages
        | EnginePar::FlexOneshot
        | EnginePar::FlexLoop
        | EnginePar::FlexLoopStart
        | EnginePar::FlexLoopEnd
        | EnginePar::FlexStageTime
        | EnginePar::FlexStageLevel
        | EnginePar::FlexStageSlope => {
            let sync = g.mod_sync.slot(slot)?;
            let e = routed_envelope(g, slot)?;
            if e.stages || is_dbd(e, sync.dbd_easy) {
                return Some(0);
            }
            let pt = usize::try_from(generic).ok().and_then(|i| e.points.get(i));
            Some(match par {
                EnginePar::FlexNumStages => e.points.len() as i32,
                EnginePar::FlexOneshot => i32::from(e.sustain.is_none()),
                EnginePar::FlexLoop => i32::from(sync.flex_loop || e.loop_from.is_some()),
                EnginePar::FlexLoopStart => {
                    e.loop_from
                        .unwrap_or_else(|| usize::from(sync.flex_loop_start))
                        as i32
                        + 1
                }
                EnginePar::FlexLoopEnd => {
                    e.sustain.unwrap_or_else(|| usize::from(sync.flex_sustain)) as i32 + 1
                }
                EnginePar::FlexStageTime => {
                    pt.map_or(0, |p| (f64::from(p.ms) * 1000.0).round() as i32)
                }
                EnginePar::FlexStageLevel => {
                    pt.map_or(0, |p| (f64::from(p.level) * 1e6).round() as i32)
                }
                _ => pt.map_or(0, |p| (flex_slope_x(p.curve) * 1e6).round() as i32),
            })
        }
        EnginePar::StepSeqNumSteps | EnginePar::StepSeqOneshot | EnginePar::StepSeqStepValue => {
            let sync = g.mod_sync.slot(slot)?;
            let t = g.shapers.get(g.step_mod_indices(slot)?.1)?;
            let n = t.table.len().saturating_sub(1);
            Some(match par {
                EnginePar::StepSeqNumSteps => n as i32,
                EnginePar::StepSeqOneshot => i32::from(sync.step_oneshot),
                _ => usize::try_from(generic)
                    .ok()
                    .filter(|&i| i < n)
                    .and_then(|i| t.table.get(i))
                    .map_or(0, |&v| {
                        let u = if step_signed(g, slot) {
                            (f64::from(v) + 1.0) * 0.5
                        } else {
                            f64::from(v)
                        };
                        (u.clamp(0.0, 1.0) * 1e6).round() as i32
                    }),
            })
        }
        EnginePar::FollowerAttack
        | EnginePar::FollowerRelease
        | EnginePar::FollowerGainBoost
        | EnginePar::FollowerAdaption => {
            get_follower_par(g.followers.get(g.follower_index(slot)?)?, par)
        }
        _ => None,
    }
}

#[allow(clippy::too_many_arguments)]
pub fn set_mod_par(
    g: &mut Group,
    par: EnginePar,
    value: i32,
    x: f64,
    unit: Option<ir::Rate>,
    rate: u32,
    tempo: f32,
    slot: i32,
    generic: i32,
) -> Option<bool> {
    if let Some(idx) = par.env_unit_index() {
        let sync = g.mod_sync.slot_mut(slot)?;
        if let Some(u) = unit {
            if let Some(cell) = sync.env_units.get_mut(idx) {
                *cell = value as u8;
            }
            let easy = sync.dbd_easy;
            if let Some(ms) = sync_ms(u, tempo) {
                let clamped = ms.min(if idx <= 1 { 15_000.0 } else { 25_000.0 });
                if is_amp_slot(g, slot) {
                    let dst = match idx {
                        0 => &mut g.envelope.attack,
                        1 => &mut g.envelope.hold,
                        2 => &mut g.envelope.decay,
                        _ => &mut g.envelope.release,
                    };
                    *dst = ms_to_frames(f64::from(clamped), rate);
                }
                if let Some(e) = routed_index(g, slot).and_then(|n| g.envelopes.get_mut(n)) {
                    let pt = if e.stages {
                        Some(idx)
                    } else if is_dbd(e, easy) {
                        match par {
                            EnginePar::Decay1Unit => Some(0),
                            EnginePar::Decay2Unit => Some(1),
                            _ => None,
                        }
                    } else {
                        None
                    };
                    if let Some(p) = pt.and_then(|i| e.points.get_mut(i)) {
                        p.ms = clamped;
                    }
                }
            }
        }
        return Some(true);
    }
    match par {
        EnginePar::EnvAhd => {
            let on = value != 0;
            let mut any = false;
            if is_amp_slot(g, slot) {
                g.envelope.one_shot = on;
                any = true;
            }
            if let Some(e) = routed_index(g, slot).and_then(|n| g.envelopes.get_mut(n))
                && e.stages
            {
                e.sustain = (!on).then_some(2);
                any = true;
            }
            Some(any)
        }
        EnginePar::Decay1 | EnginePar::BreakLevel | EnginePar::Decay2 | EnginePar::DbdEasy => {
            let idx = routed_index(g, slot)?;
            let sync = g.mod_sync.slot_mut(slot)?;
            let e = g.envelopes.get_mut(idx)?;
            if !is_dbd(e, sync.dbd_easy) {
                return Some(true);
            }
            if par == EnginePar::DbdEasy {
                let on = value != 0;
                if on
                    && !sync.dbd_easy
                    && let [p0, p1] = e.points.as_slice()
                {
                    (sync.dbd_saved, sync.dbd_easy, e.start) =
                        ([p0.ms, p0.level, p1.ms], true, 0.0);
                    e.points.clear();
                } else if !on && sync.dbd_easy && e.points.capacity() >= 2 {
                    let [d1, brk, d2] = sync.dbd_saved;
                    (sync.dbd_easy, e.start) = (false, 1.0);
                    e.points.clear();
                    e.points.extend([
                        ir::Breakpoint {
                            ms: d1,
                            level: brk,
                            curve: 0.0,
                        },
                        ir::Breakpoint {
                            ms: d2,
                            level: 0.0,
                            curve: 0.0,
                        },
                    ]);
                }
                return Some(true);
            }
            if value < 0 {
                return Some(true);
            }
            let (field, val) = dbd_set(par, x);
            if sync.dbd_easy {
                if let Some(cell) = sync.dbd_saved.get_mut(field) {
                    *cell = val;
                }
            } else if let [p0, p1] = e.points.as_mut_slice() {
                match field {
                    0 => p0.ms = val,
                    1 => p0.level = val,
                    _ => p1.ms = val,
                }
            }
            Some(true)
        }
        EnginePar::FlexNumStages
        | EnginePar::FlexOneshot
        | EnginePar::FlexLoop
        | EnginePar::FlexLoopStart
        | EnginePar::FlexLoopEnd
        | EnginePar::FlexStageTime
        | EnginePar::FlexStageLevel
        | EnginePar::FlexStageSlope => {
            let routed = routed_index(g, slot);
            flex_par(g, slot, generic, par, value, x, routed)
        }
        EnginePar::StepSeqNumSteps | EnginePar::StepSeqOneshot | EnginePar::StepSeqStepValue => {
            let signed = step_signed(g, slot);
            step_seq_par(g, slot, generic, par, value, x, signed)
        }
        _ => None,
    }
}

fn sync_flex_loop(e: &mut ir::Breakpoints, loop_on: bool, start: u8) {
    e.loop_from = loop_on.then_some(usize::from(start));
}

#[allow(clippy::too_many_arguments)]
pub fn flex_par(
    g: &mut Group,
    slot: i32,
    generic: i32,
    par: EnginePar,
    value: i32,
    x: f64,
    routed: Option<usize>,
) -> Option<bool> {
    let idx = routed?;
    let sync = g.mod_sync.slot_mut(slot)?;
    let e = g.envelopes.get_mut(idx)?;
    if e.stages || is_dbd(e, sync.dbd_easy) {
        return Some(true);
    }
    match par {
        EnginePar::FlexNumStages => {
            let n = usize::try_from(value)
                .ok()?
                .clamp(3, 31)
                .min(e.points.capacity());
            e.points.resize(
                n,
                ir::Breakpoint {
                    ms: 100.0,
                    level: 0.0,
                    curve: 0.0,
                },
            );
            let sus = usize::from(sync.flex_sustain).min(e.points.len().saturating_sub(1));
            let ls = usize::from(sync.flex_loop_start).min(sus);
            (sync.flex_sustain, sync.flex_loop_start) = (sus as u8, ls as u8);
            if e.sustain.is_some() {
                e.sustain = Some(sus);
                sync_flex_loop(e, sync.flex_loop, sync.flex_loop_start);
            }
        }
        EnginePar::FlexOneshot => {
            if value != 0 {
                if let Some(sus) = e.sustain.take() {
                    sync.flex_sustain = sus as u8;
                }
                if let Some(ls) = e.loop_from.take() {
                    (sync.flex_loop_start, sync.flex_loop) = (ls as u8, true);
                }
            } else {
                e.sustain =
                    Some(usize::from(sync.flex_sustain).min(e.points.len().saturating_sub(1)));
                sync_flex_loop(e, sync.flex_loop, sync.flex_loop_start);
            }
        }
        EnginePar::FlexLoop => {
            sync.flex_loop = value != 0;
            sync_flex_loop(e, sync.flex_loop, sync.flex_loop_start);
        }
        EnginePar::FlexLoopStart => {
            let ls = usize::try_from(value - 1).ok()?;
            let le = e.sustain.unwrap_or_else(|| usize::from(sync.flex_sustain));
            if ls < e.points.len() && ls < le {
                sync.flex_loop_start = ls as u8;
                if e.loop_from.is_some() {
                    e.loop_from = Some(ls);
                }
            }
        }
        EnginePar::FlexLoopEnd => {
            let le = usize::try_from(value - 1).ok()?;
            let ls = e
                .loop_from
                .unwrap_or_else(|| usize::from(sync.flex_loop_start));
            if le < e.points.len() && le > ls {
                sync.flex_sustain = le as u8;
                if e.sustain.is_some() {
                    e.sustain = Some(le);
                }
            }
        }
        _ => {
            let len = e.points.len();
            if let Some(i) = usize::try_from(generic).ok()
                && let Some(p) = e.points.get_mut(i)
            {
                match par {
                    EnginePar::FlexStageTime => {
                        p.ms = (f64::from(value.max(1_000)) / 1000.0) as f32
                    }
                    EnginePar::FlexStageLevel => {
                        p.level = x as f32;
                        if i + 1 == len {
                            e.start = p.level;
                        }
                    }
                    _ => {
                        p.curve =
                            ir::Law::Formula(ir::FormulaId::FlexShape).eval_unclamped(x as f32)
                    }
                }
            }
        }
    }
    Some(true)
}

pub fn step_seq_par(
    g: &mut Group,
    slot: i32,
    generic: i32,
    par: EnginePar,
    value: i32,
    x: f64,
    signed: bool,
) -> Option<bool> {
    let (lfo_idx, shaper_idx) = g.step_mod_indices(slot)?;
    let sync = g.mod_sync.slot_mut(slot)?;
    let t = g.shapers.get_mut(shaper_idx)?;
    match par {
        EnginePar::StepSeqNumSteps => {
            let n = usize::try_from(value).ok()?.clamp(2, 32);
            let old_n = t.table.len().saturating_sub(1).max(1);
            if n != old_n && n < t.table.capacity() {
                if n > old_n
                    && let Some(last) = t.table.get_mut(old_n)
                {
                    *last = 0.0;
                }
                t.table.resize(n + 1, 0.0);
                if let Some(&prev) = t.table.get(n - 1)
                    && let Some(sentinel) = t.table.get_mut(n)
                {
                    *sentinel = prev;
                }
                if let Some(l) = g.lfos.get_mut(lfo_idx) {
                    let ratio = old_n as f32 / n as f32;
                    l.rate = match l.rate {
                        ir::Rate::Hz(f) => ir::Rate::Hz(f * ratio),
                        ir::Rate::Beats(b) => ir::Rate::Beats(b / ratio),
                        ir::Rate::Steps { beats, count } => ir::Rate::Steps {
                            beats: beats / ratio,
                            count,
                        },
                    };
                }
            }
        }
        EnginePar::StepSeqOneshot => {
            sync.step_oneshot = value != 0;
            if let Some(l) = g.lfos.get_mut(lfo_idx) {
                let free = l.clock.is_free();
                l.clock = match (free, sync.step_oneshot) {
                    (true, true) => ir::Clock::FreeOneShot,
                    (true, false) => ir::Clock::Free,
                    (false, true) => ir::Clock::VoiceOneShot,
                    (false, false) => ir::Clock::Voice,
                };
            }
            if lfo_idx < 32 {
                if sync.step_oneshot {
                    g.lfo_oneshot_mask |= 1u32 << lfo_idx;
                } else {
                    g.lfo_oneshot_mask &= !(1u32 << lfo_idx);
                }
            }
        }
        _ => {
            let n = t.table.len().saturating_sub(1);
            if let Some(i) = usize::try_from(generic).ok().filter(|&i| i < n) {
                let val = if signed {
                    (2.0 * x - 1.0) as f32
                } else {
                    x as f32
                };
                if let Some(cell) = t.table.get_mut(i) {
                    *cell = val;
                }
                if i + 1 == n
                    && let Some(sentinel) = t.table.get_mut(n)
                {
                    *sentinel = val;
                }
            }
        }
    }
    Some(true)
}

/// Switches an LFO's waveform (`0..=5`) or routed envelope's subtype (`0` AHDSR / `1` Flex / `2` DBD)
/// in place without allocating on the audio thread.
pub fn set_mod_subtype(
    g: &mut Group,
    slot: i32,
    value: i32,
    routed: Option<usize>,
    is_amp: bool,
) -> bool {
    if let Some(l) = g.lfo_mut(slot) {
        let width = match l.wave {
            ir::Wave::Square { width } | ir::Wave::Multi { width, .. } => width,
            _ => 0.5,
        };
        l.wave = match value {
            0 => ir::Wave::Sine,
            1 => ir::Wave::Square { width },
            2 => ir::Wave::Triangle,
            3 => ir::Wave::Saw,
            4 => ir::Wave::Random,
            5 => match l.wave {
                w @ ir::Wave::Multi { .. } => w,
                _ => ir::Wave::Multi {
                    weights: [1.0, 0.0, 0.0, 0.0, 0.0, 0.0],
                    width,
                    normalize: false,
                },
            },
            _ => return true,
        };
        return true;
    }
    let Some(idx) = routed else {
        return is_amp;
    };
    let (Some(sync), Some(e)) = (g.mod_sync.slot_mut(slot), g.envelopes.get_mut(idx)) else {
        return false;
    };
    const PT: fn(f32, f32) -> ir::Breakpoint = |ms, level| ir::Breakpoint {
        ms,
        level,
        curve: 0.0,
    };
    let (stages, start, sustain, pts): (bool, f32, Option<usize>, &[ir::Breakpoint]) = match value {
        0 => (
            true,
            0.0,
            Some(2),
            &[PT(0.0, 1.0), PT(0.0, 1.0), PT(250.0, 1.0), PT(100.0, 0.0)],
        ),
        1 => (
            false,
            0.0,
            Some(1),
            &[PT(100.0, 1.0), PT(100.0, 0.5), PT(100.0, 0.0)],
        ),
        2 => (false, 1.0, None, &[PT(250.0, 0.0), PT(500.0, 0.0)]),
        _ => return true,
    };
    if e.points.capacity() >= pts.len() {
        sync.dbd_easy = false;
        (e.stages, e.start, e.sustain, e.loop_from) = (stages, start, sustain, None);
        e.points.clear();
        e.points.extend_from_slice(pts);
        if value == 1 {
            (sync.flex_sustain, sync.flex_loop_start, sync.flex_loop) = (1, 0, false);
        }
    }
    true
}

const TABLE_QUALITIES: [Quality; 4] =
    [Quality::Lofi, Quality::Medium, Quality::High, Quality::Best];
const MOD_OSC_UNITS: [Unit; 3] = [Unit::Semitones, Unit::Ratio, Unit::Hz];

macro_rules! sym_group_pars {
    ($( $pat:pat => get($g:ident, $slot:ident) $get:expr ; set($gm:ident, $sm:ident, $val:ident, $x:ident) $set:expr ),* $(,)?) => {
        #[must_use]
        pub fn get_sym_group_par(group: &Group, par: EnginePar, slot: i32) -> Option<i32> {
            match par {
                $( $pat => { let ($g, $slot) = (group, slot); $get } )*
                _ => None,
            }
        }

        pub fn set_sym_group_par(group: &mut Group, par: EnginePar, slot: i32, value: i32, x: f64) -> Option<bool> {
            match par {
                $( $pat => Some({ let ($gm, $sm, $val, $x) = (group, slot, value, x); $set }), )*
                _ => None,
            }
        }
    };
}

sym_group_pars! {
    EnginePar::InharmonicOn =>
        get(g, _s) Some(i32::from(g.wavetable?.inharmonic.on));
        set(g, _s, v, _x) g.wavetable.as_mut().map(|t| t.inharmonic.on = v != 0).is_some(),
    EnginePar::TableModWave =>
        get(g, _s) Some(i32::from(g.wavetable?.modosc.wave));
        set(g, _s, v, _x) g.wavetable.as_mut().zip(u8::try_from(v).ok().filter(|&w| w <= 8)).map(|(t, w)| t.modosc.wave = w).is_some(),
    EnginePar::TableQuality =>
        get(g, _s) { let q = g.wavetable?.quality; TABLE_QUALITIES.iter().position(|&v| v == q).map(|i| i as i32) };
        set(g, _s, v, _x) g.wavetable.as_mut().zip(usize::try_from(v).ok().and_then(|i| TABLE_QUALITIES.get(i).copied())).map(|(t, q)| t.quality = q).is_some(),
    EnginePar::ModOscUnit =>
        get(g, _s) { let u = g.wavetable?.modosc.unit; MOD_OSC_UNITS.iter().position(|&v| v == u).map(|i| i as i32) };
        set(g, _s, v, _x) g.wavetable.as_mut().zip(usize::try_from(v).ok().and_then(|i| MOD_OSC_UNITS.get(i).copied())).map(|(t, u)| t.modosc.unit = u).is_some(),
    EnginePar::LfoRetrigger =>
        get(g, s) Some(i32::from(g.lfo(s)?.clock == ir::Clock::Voice));
        set(g, s, v, _x) g.lfo_mut(s).is_some_and(|l| { l.clock = if v >= 1 { ir::Clock::Voice } else { ir::Clock::Free }; true }),
    EnginePar::LfoFade =>
        get(g, s) Some((stage_setting(&STAGE_10S, f64::from(g.lfo(s)?.fade_ms)) * 1e6).round() as i32);
        set(g, s, _v, x) g.lfo_mut(s).is_some_and(|l| { l.fade_ms = STAGE_10S.eval_f64(x) as f32; true }),
    EnginePar::LfoNormalize =>
        get(g, s) Some(match g.lfo(s)?.wave { ir::Wave::Multi { normalize, .. } => i32::from(normalize), _ => 0 });
        set(g, s, v, _x) g.lfo_mut(s).is_some_and(|l| { if let ir::Wave::Multi { normalize, .. } = &mut l.wave { *normalize = v != 0; } true }),
    EnginePar::GlideCoef =>
        get(g, _s) Some((stage_setting(&GLIDE_MS, f64::from(g.glide?.seconds * 1000.0)) * 1e6).round() as i32);
        set(g, _s, _v, x) g.glide.as_mut().is_some_and(|gl| { gl.seconds = (GLIDE_MS.eval_f64(x) / 1000.0) as f32; true }),
    EnginePar::ModBypass =>
        get(g, s) Some(i32::from(g.mods.iter().find(|m| i32::from(m.slot) == s)?.bypass));
        set(g, s, v, _x) {
            let mut any = false;
            for m in g.mods.iter_mut().filter(|m| i32::from(m.slot) == s) { m.bypass = v != 0; any = true; }
            any
        },
    EnginePar::KeyTracking =>
        get(g, _s) Some(i32::from(g.keytrack != 0.0));
        set(g, _s, v, _x) { g.keytrack = if v != 0 { 1.0 } else { 0.0 }; true },
}

pub fn set_group_amp_envelope(
    g: &mut Group,
    rate: u32,
    [
        attack,
        hold,
        decay,
        sustain,
        release,
        attack_shape,
        fall_shape,
        delay,
    ]: [f32; 8],
) {
    let frames = |s: f32| (f64::from(s.max(0.0)) * f64::from(rate)).round() as u32;
    g.envelope = Ahdsr {
        attack: frames(attack),
        hold: frames(hold),
        decay: frames(decay),
        sustain: sustain.clamp(0.0, 1.0),
        release: frames(release).max(1),
        attack_shape,
        decay_shape: fall_shape,
        release_shape: fall_shape,
        delay: frames(delay),
        lag: 0,
        ..g.envelope
    };
}

pub fn set_group_envelope_point(g: &mut Group, index: i32, point: i32, to: ir::Breakpoint) -> bool {
    let Some(p) = usize::try_from(index)
        .ok()
        .and_then(|i| g.envelopes.get_mut(i))
        .and_then(|e| e.points.get_mut(usize::try_from(point).ok()?))
    else {
        return false;
    };
    *p = ir::Breakpoint {
        ms: to.ms.max(0.0),
        level: to.level,
        curve: to.curve,
    };
    true
}

pub fn set_group_lfo(
    g: &mut Group,
    index: i32,
    wave: Option<ir::Wave>,
    rate: Option<ir::Rate>,
    clock: Option<ir::Clock>,
) -> bool {
    let Some(lfo) = usize::try_from(index).ok().and_then(|i| g.lfos.get_mut(i)) else {
        return false;
    };
    if let Some(wave) = wave {
        lfo.wave = wave;
    }
    if let Some(rate) =
        rate.filter(|r| matches!(r, ir::Rate::Hz(x) | ir::Rate::Beats(x) if *x > 0.0))
    {
        lfo.rate = rate;
    }
    if let Some(clock) = clock {
        lfo.clock = clock;
    }
    true
}

pub fn set_route_depth_par(g: &mut Group, par: EnginePar, x: f64, slot: i32, generic: i32) -> bool {
    let is_intensity = par == EnginePar::RouteIntensity;
    let mag = if is_intensity {
        SQUARE.eval_f64(x)
    } else {
        SIGNED_CUBE.eval_f64(x)
    } as f32;
    let saved =
        uncarried(g, slot, generic).map(|d| *d = if is_intensity { d.signum() * mag } else { mag });
    match g.mod_mut(slot, generic) {
        Some(m) => {
            let mut r = m.route;
            let depth = if is_intensity {
                signed(&r).unwrap_or(1.0).signum() * mag
            } else {
                mag
            };
            let set = set_signed(&mut r, depth);
            m.route = r;
            set
        }
        None => saved.is_some(),
    }
}

pub fn set_lfo_delay_unit(
    g: &mut Group,
    slot: i32,
    value: i32,
    unit: Option<ir::Rate>,
    tempo: f32,
) -> bool {
    let Some(l) = g.lfo_mut(slot) else {
        return false;
    };
    if let Some(u) = unit {
        if let Some(ms) = sync_ms(u, tempo) {
            l.fade_ms = ms.min(10_002.0);
        }
        if let Some(sync) = g.mod_sync.slot_mut(slot) {
            sync.lfo_delay_unit = value as u8;
        }
    }
    true
}

pub fn set_glide_coef_unit(g: &mut Group, value: i32, unit: Option<ir::Rate>, tempo: f32) -> bool {
    g.glide.as_mut().is_some_and(|gl| {
        if let Some(u) = unit {
            g.mod_sync.glide_unit = value as u8;
            if let Some(ms) = sync_ms(u, tempo) {
                gl.seconds = ms / 1000.0;
            }
        }
        true
    })
}

#[inline]
fn fnv1a_64(bytes: &[u8]) -> u64 {
    let mut h = 0xcbf2_9ce4_8422_2325u64;
    for &b in bytes {
        h ^= u64::from(b);
        h = h.wrapping_mul(0x0100_0000_01b3);
    }
    h
}

/// Entry tuple: `(name_hash, source_idx, kind (0 = routes, 1 = mods), slot_id)`.
pub type ModNameEntry = (u64, u16, u8, i32);

/// Per-group sorted modulator-name lookup index.
pub type ModNameIndex = Box<[Box<[ModNameEntry]>]>;

/// Pre-indexes each group's modulator names (`routes` before `mods`, preserving
/// original order for duplicate names) into a compact sorted table keyed by
/// FNV-1a 64-bit hash so `find_mod` / `get_mod_idx` avoids linear string scans.
#[must_use]
pub fn build_mod_name_index(groups: &[Group]) -> ModNameIndex {
    groups
        .iter()
        .map(|g| {
            let mut entries = Vec::with_capacity(g.routes.len() + g.mods.len());
            for (idx, r) in g.routes.iter().enumerate() {
                if let Ok(idx16) = u16::try_from(idx) {
                    entries.push((fnv1a_64(r.name.as_bytes()), idx16, 0u8, i32::from(r.slot)));
                }
            }
            for (idx, m) in g.mods.iter().enumerate() {
                if let Ok(idx16) = u16::try_from(idx) {
                    entries.push((fnv1a_64(m.name.as_bytes()), idx16, 1u8, i32::from(m.slot)));
                }
            }
            entries.sort_unstable_by_key(|&(h, idx, kind, _)| (h, kind, idx));
            entries.into_boxed_slice()
        })
        .collect::<Vec<_>>()
        .into_boxed_slice()
}

/// Looks up modulator `name` in `group` using the pre-built `entries` table.
#[must_use]
pub fn find_mod_slot(group: &Group, entries: &[ModNameEntry], name: &str) -> Option<i32> {
    let h = fnv1a_64(name.as_bytes());
    let pos = entries.partition_point(|&(eh, _, _, _)| eh < h);
    for &(eh, idx, kind, slot) in entries.get(pos..)? {
        if eh != h {
            break;
        }
        let matched = if kind == 0 {
            group
                .routes
                .get(usize::from(idx))
                .is_some_and(|r| r.name == name)
        } else {
            group
                .mods
                .get(usize::from(idx))
                .is_some_and(|m| m.name == name)
        };
        if matched {
            return Some(slot);
        }
    }
    None
}

#[cfg(test)]
mod amp_stage_noop_tests {
    use super::*;

    #[test]
    fn set_amp_stage_returns_false_on_unchanged_repeat() {
        let mut e = Group::standard().envelope;
        assert!(set_amp_stage(&mut e, EnginePar::Attack, 0.42, 48_000));
        assert!(
            !set_amp_stage(&mut e, EnginePar::Attack, 0.42, 48_000),
            "repeating identical attack value must return false to avoid redundant envelope refresh"
        );
        assert!(set_amp_stage(&mut e, EnginePar::Attack, 0.50, 48_000));
        assert!(set_amp_stage(&mut e, EnginePar::Sustain, 0.75, 48_000));
        assert!(!set_amp_stage(&mut e, EnginePar::Sustain, 0.75, 48_000));
    }
}
