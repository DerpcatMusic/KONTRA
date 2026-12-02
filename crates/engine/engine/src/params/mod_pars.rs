use super::*;

/// Exact inverse of `FormulaId::FlexShape` (`ln(((1/f) - 1)^2)`).
pub(super) fn flex_slope_x(k: f32) -> f64 {
    let f = 1.0 / (1.0 + (f64::from(k) * 0.5).exp());
    if f <= 0.5 {
        (f * 0.5).sqrt()
    } else {
        1.0 - ((1.0 - f) * 0.5).sqrt()
    }
}

pub(super) fn is_amp_slot(g: &Group, slot: i32) -> bool {
    g.mods
        .iter()
        .any(|m| i32::from(m.slot) == slot && m.route.target == ir::ParamAddr::AmpEnvelope)
}

pub(super) fn step_signed(g: &Group, slot: i32) -> bool {
    !g.mods
        .iter()
        .any(|m| i32::from(m.slot) == slot && m.route.target == ir::ParamAddr::Volume)
}

/// Single source of truth for Envelope Follower parameter get/set laws.
macro_rules! follower_pars {
    ($( $par:ident => $field:ident : get($v:ident => $get:expr) set($x:ident => $set:expr) ),* $(,)?) => {
        pub(super) fn get_follower_par(f: &ir::EnvelopeFollower, par: EnginePar) -> Option<i32> {
            let x = match par {
                $( EnginePar::$par => { let $v = f64::from(f.$field); $get } )*
                _ => return None,
            };
            Some((x * 1e6).round() as i32)
        }

        pub(super) fn set_follower_par(f: &mut ir::EnvelopeFollower, par: EnginePar, x: f64) -> bool {
            match par {
                $( EnginePar::$par => { let $x = x; f.$field = ($set) as f32; true } )*
                _ => false,
            }
        }
    };
}

follower_pars! {
    FollowerAttack => attack_ms:
        get(v => stage_setting(&ENVF_ATTACK_MS, v)) set(x => ENVF_ATTACK_MS.eval_f64(x)),
    FollowerRelease => release_ms:
        get(v => stage_setting(&ENVF_RELEASE_MS, v)) set(x => ENVF_RELEASE_MS.eval_f64(x)),
    FollowerGainBoost => gain_db:
        get(v => (v / 24.0).clamp(0.0, 1.0)) set(x => x * 24.0),
}

/// Single source of truth for DBD (`Decay1`, `BreakLevel`, `Decay2`) get/set laws.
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

/// Re-applies `flex_loop` onto `e.loop_from` whenever sustain is active.
fn sync_flex_loop(e: &mut ir::Breakpoints, flex_loop: bool, flex_loop_start: u8) {
    if let Some(sus) = e.sustain {
        e.loop_from = flex_loop.then(|| usize::from(flex_loop_start).min(sus));
    }
}

/// Reads the modulator engine parameters backed by live group state.
pub(super) fn get_mod_par(g: &Group, par: EnginePar, slot: i32, generic: i32) -> Option<i32> {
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
            routed_envelope(g, slot).map_or(0, |e| i32::from(e.stages && e.sustain.is_none()))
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
        EnginePar::FollowerAttack | EnginePar::FollowerRelease | EnginePar::FollowerGainBoost => {
            get_follower_par(g.followers.get(g.follower_index(slot)?)?, par)
        }
        _ => None,
    }
}

/// Applies modulator parameters handled in `set_mod_or_envelope`; `None` falls through to AHDSR stages.
#[allow(clippy::too_many_arguments)]
pub(super) fn set_mod_par(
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
            let idx = routed_index(g, slot)?;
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
                        e.sustain = Some(
                            usize::from(sync.flex_sustain).min(e.points.len().saturating_sub(1)),
                        );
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
                                p.curve = ir::Law::Formula(ir::FormulaId::FlexShape)
                                    .eval_unclamped(x as f32)
                            }
                        }
                    }
                }
            }
            Some(true)
        }
        EnginePar::StepSeqNumSteps | EnginePar::StepSeqOneshot | EnginePar::StepSeqStepValue => {
            let (lfo_idx, shaper_idx) = g.step_mod_indices(slot)?;
            let signed = step_signed(g, slot);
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
                    if sync.step_oneshot
                        && let Some(l) = g.lfos.get_mut(lfo_idx)
                    {
                        l.clock = ir::Clock::Voice;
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
        _ => None,
    }
}

/// Switches an LFO's waveform (`0..=5`) or routed envelope's subtype (`0` AHDSR / `1` Flex / `2` DBD)
/// in place without allocating on the audio thread.
pub(super) fn set_mod_subtype(g: &mut Group, slot: i32, value: i32) -> bool {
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
    let Some(idx) = routed_index(g, slot) else {
        return is_amp_slot(g, slot);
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
