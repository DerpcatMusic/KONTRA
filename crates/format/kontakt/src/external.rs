//! External modulators (velocity, controllers, pitch bend, key, scripts)
//! as routes on a group.

use kontra_format::Notes;
use kontra_ir as ir;
use ni_file::kontakt::objects::{ExternalModArray32, Group, ModSource, ModTarget, ShaperCurve};

use crate::laws;

const EXTERNAL_MODS: u16 = 0x3c;

/// Location of a modulation route target for provenance tracing.
#[derive(Clone, Copy)]
pub(crate) struct RouteLoc {
    pub group: usize,
    pub slot: usize,
    pub target: usize,
}

impl RouteLoc {
    fn path(self, suffix: &str) -> String {
        if suffix.is_empty() {
            format!(
                "groups/{}/routes/{}/targets/{}",
                self.group, self.slot, self.target
            )
        } else {
            format!(
                "groups/{}/routes/{}/targets/{}/{suffix}",
                self.group, self.slot, self.target
            )
        }
    }
}

/// Deduplicated transfer-table interning into `shapers`.
pub(crate) fn intern_transfer(
    shapers: &mut Vec<ir::Transfer>,
    source: ir::Source,
    table: Vec<f32>,
    stepped: bool,
) -> Option<ir::Source> {
    if let Some(i) = shapers.iter().position(|t| {
        t.source == source && t.stepped == stepped && t.smooth_s == 0.0 && t.table == table
    }) {
        return u8::try_from(i).ok().map(ir::Source::Shaped);
    }
    let n = u8::try_from(shapers.len()).ok()?;
    shapers.push(ir::Transfer {
        source,
        table,
        smooth_s: 0.0,
        stepped,
    });
    Some(ir::Source::Shaped(n))
}

/// Appends a modulation route to `out.mods`, reporting negative lag if present.
#[allow(
    clippy::too_many_arguments,
    reason = "one translator call per modulation route field"
)]
pub(crate) fn push_mod(
    out: &mut ir::Group,
    notes: &mut Notes,
    name: &str,
    slot: u16,
    target: usize,
    bypass: bool,
    lag_ms: i16,
    route: ir::ModRoute,
) {
    if lag_ms < 0 {
        notes.add(ir::Impact::Audible, "negative modulation lag", name);
    }
    out.mods.push(ir::Mod {
        name: name.to_owned(),
        slot,
        target: u16::try_from(target).unwrap_or(u16::MAX),
        bypass,
        route,
    });
}

/// Adds `group`'s external modulators to `out` as routes. `timed_slots` are
/// the internal modulator slots that made an LFO or envelope, with the source
/// each made.
pub(crate) fn external(
    group: &Group,
    group_index: usize,
    timed_slots: &[(usize, ir::Source)],
    release_counter: ir::Source,
    out: &mut ir::Group,
    notes: &mut Notes,
) -> Result<(), ni_file::Error> {
    let slot_u16 = |n: usize| u16::try_from(n).unwrap_or(u16::MAX);
    let Some(chunk) = group.0.find_first(EXTERNAL_MODS) else {
        return Ok(());
    };
    for (ext_idx, m) in ExternalModArray32::try_from(chunk)?.slots()? {
        let p = m.params()?;
        let n = ext_idx.saturating_add(usize::from(laws::EXTERNAL_MOD_BASE));
        out.routes.push(ir::Routes {
            slot: slot_u16(n),
            name: p.name.clone(),
            names: p.targets.iter().map(|t| t.name.clone()).collect(),
            depths: p.targets.iter().map(|t| t.signed_intensity()).collect(),
        });
        if p.source == ModSource::Unassigned {
            notes.add(
                ir::Impact::Cosmetic,
                "unassigned external modulator",
                external_mod_detail(group_index, &out.name, n, &p.name, None),
            );
            continue;
        }
        let source = match p.source {
            ModSource::Velocity => Some(ir::Source::Velocity),
            ModSource::MidiCc(cc) => Some(match p.cc_start() {
                Some(start) => ir::Source::ControllerFrom { cc, start },
                None => ir::Source::Controller(cc),
            }),
            ModSource::PitchBend => Some(ir::Source::PitchBend),
            ModSource::PolyAftertouch => Some(ir::Source::PolyPressure),
            ModSource::MonoAftertouch => Some(ir::Source::ChannelPressure),
            ModSource::KeyPosition => Some(ir::Source::Key),
            ModSource::ReleaseVelocity => Some(ir::Source::ReleaseVelocity),
            ModSource::Constant => Some(ir::Source::Constant),
            ModSource::Script(index) => u16::try_from(index).ok().map(ir::Source::Script),
            ModSource::ReleaseTriggerCounter => Some(release_counter),
            ModSource::RandomUnipolar => Some(ir::Source::Random { bipolar: false }),
            ModSource::RandomBipolar => Some(ir::Source::Random { bipolar: true }),
            ModSource::ZoneEnvelope => u8::try_from(ext_idx).ok().map(ir::Source::ZoneEnvelope),
            ModSource::PolyExpression(code) => poly_expression_source(code),
            ModSource::Unassigned => None,
        };
        for (target, t) in p.targets.iter().enumerate() {
            if matches!(t.param.as_str(), "loopStart" | "loopLength") && out.stream.is_some() {
                continue;
            }
            let loc = RouteLoc {
                group: group_index,
                slot: n,
                target,
            };
            let raw = match source {
                Some(ir::Source::Script(id)) if signed_route(&t.param) => {
                    Some(ir::Source::ScriptBipolar(id))
                }
                other => other,
            };
            let source = match (raw, t.shaper.as_ref().filter(|s| s.enabled)) {
                (Some(s), Some(shaper)) => {
                    let signed =
                        (s.is_bipolar() || matches!(s, ir::Source::Key)) && signed_route(&t.param);
                    let result = shaped(&mut out.shapers, s, &shaper.curve, signed);
                    kontra_law::record(|| kontra_law::Application {
                        id: kontra_law::LawId("kontakt.mod_shaper.v1"),
                        location: loc.path("shaper"),
                        input: format!("source={s:?}, curve={:?}", shaper.curve),
                        output: format!(
                            "source={result:?}, transfer={:?}",
                            result.and_then(|id| match id {
                                ir::Source::Shaped(i) => out.shapers.get(usize::from(i)),
                                _ => None,
                            })
                        ),
                    });
                    result
                }
                // Unshaped KeyPosition on signed targets produces C3-centered octaves `(key - 60) / 12`.
                (Some(ir::Source::Key), None) if signed_route(&t.param) => {
                    key_bipolar(&mut out.shapers)
                }
                _ => raw,
            };
            if let Some(env_stage) = ahdsr_stage(&t.param)
                && let (Some(source), Some(at)) = (source, t.slot)
            {
                let is_amp = out.mods.iter().any(|m| {
                    m.route.target == ir::ParamAddr::AmpEnvelope && m.slot == u16::from(at)
                });
                let timed_env = staged_envelope(out, timed_slots, at, &t.param);
                if is_amp || timed_env.is_some() {
                    let intensity = t.signed_intensity();
                    let raw_source = raw.unwrap_or(source);
                    let scale = laws::time_scale(raw_source, p.simulate_k2_env_time());
                    if env_stage != ir::EnvStage::Sustain {
                        kontra_law::record(|| kontra_law::Application {
                            id: kontra_law::LawId("kontakt.time_scale.v1"),
                            location: loc.path("time_scale"),
                            input: format!(
                                "source={raw_source:?}, simulate_k2={}",
                                p.simulate_k2_env_time()
                            ),
                            output: format!("{scale:?}"),
                        });
                    }
                    if t.lag_ms < 0 {
                        notes.add(ir::Impact::Audible, "negative modulation lag", &p.name);
                    }
                    for env in [is_amp.then_some(None), timed_env.map(Some)]
                        .into_iter()
                        .flatten()
                    {
                        if let Some(kind) =
                            ahdsr_route(&t.param, source, raw_source, intensity, scale, env)
                        {
                            out.mods.push(ir::Mod {
                                name: p.name.clone(),
                                slot: slot_u16(n),
                                target: slot_u16(target),
                                bypass: p.bypass(),
                                route: kind,
                            });
                        }
                    }
                    continue;
                }
            }
            let kind = match (source, t.param.as_str(), t.slot) {
                (Some(source), param @ ("loopStart" | "loopLength"), None)
                    if !matches!(source, ir::Source::HeldTime { .. }) =>
                {
                    Some(ir::ModRoute::new(
                        source,
                        ir::ParamAddr::LoopShift {
                            length: param == "loopLength",
                        },
                        t.signed_intensity(),
                    ))
                }
                (Some(source), "playPos", None) => Some(ir::ModRoute::new(
                    source,
                    ir::ParamAddr::SampleStart,
                    t.signed_intensity(),
                )),
                (Some(source), "startPhase", Some(at))
                    if !matches!(source, ir::Source::HeldTime { .. }) =>
                {
                    timed_slots.iter().find_map(|&(s, of)| match of {
                        ir::Source::Lfo(lfo) if s == usize::from(at) => Some(ir::ModRoute::new(
                            source,
                            ir::ParamAddr::LfoParam {
                                lfo,
                                param: ir::LfoParam::Phase,
                            },
                            t.signed_intensity(),
                        )),
                        _ => None,
                    })
                }
                (Some(source), param, Some(at))
                    if !matches!(source, ir::Source::HeldTime { .. })
                        && (matches!(
                            param,
                            "frequency" | "intensity" | "pulseWidth" | "legacyAddIntensity"
                        ) || crate::modulation::dbd_stage(param).is_some()
                            || crate::modulation::flex_stage_addr(param, 0).is_some()
                            || crate::modulation::step_mod_step(param).is_some()) =>
                {
                    let result = modulator_route(source, param, at, t, timed_slots)
                        .or_else(|| added_depth(out, source, param, at, t, timed_slots));
                    kontra_law::record(|| kontra_law::Application {
                        id: kontra_law::LawId("kontakt.modulator_route.v1"),
                        location: loc.path(""),
                        input: format!("source={source:?}, param={param}, slot={at}"),
                        output: format!("{result:?}"),
                    });
                    result
                }
                (Some(source), _, _) => common_route(
                    source,
                    raw.unwrap_or(source),
                    t,
                    laws::volume(raw.unwrap_or(source)),
                    laws::PITCH_SEMITONES,
                    true,
                    loc,
                ),
                _ => None,
            };
            if let Some(kind) = kind {
                push_mod(
                    out,
                    notes,
                    &p.name,
                    slot_u16(n),
                    target,
                    p.bypass(),
                    t.lag_ms,
                    kind,
                );
            } else {
                let to = if t.slot.is_some() { "module " } else { "" };
                notes.add(
                    ir::Impact::Audible,
                    &format!("external modulator {:?} -> {to}{}", p.source, t.param),
                    external_mod_detail(group_index, &out.name, n, &p.name, t.slot),
                );
            }
        }
    }
    Ok(())
}

fn external_mod_detail(
    group_index: usize,
    group_name: &str,
    mod_slot: usize,
    mod_name: &str,
    target_slot: Option<u8>,
) -> String {
    use std::fmt::Write;
    let mut detail = if group_name.is_empty() {
        format!("group {group_index}")
    } else {
        format!("group {group_index} ({group_name})")
    };
    if let Some(at) = target_slot {
        let _ = write!(detail, " target slot {at}");
    }
    if mod_name.is_empty() {
        let _ = write!(detail, " mod slot {mod_slot}");
    } else {
        let _ = write!(detail, " mod slot {mod_slot} ({mod_name})");
    }
    detail
}

fn key_bipolar(shapers: &mut Vec<ir::Transfer>) -> Option<ir::Source> {
    intern_transfer(shapers, ir::Source::Key, vec![-5.0, 67.0 / 12.0], false)
}

fn ahdsr_stage(param: &str) -> Option<ir::EnvStage> {
    Some(match param {
        "ahdsr_attack" => ir::EnvStage::Attack,
        "ahdsr_hold" => ir::EnvStage::Hold,
        "ahdsr_decay" => ir::EnvStage::Decay,
        "ahdsr_sustain" => ir::EnvStage::Sustain,
        "ahdsr_release" => ir::EnvStage::Release,
        _ => return None,
    })
}

fn staged_envelope(
    out: &ir::Group,
    slots: &[(usize, ir::Source)],
    at: u8,
    param: &str,
) -> Option<u8> {
    let needs_stages = matches!(param, "ahdsr_hold" | "ahdsr_decay" | "ahdsr_sustain");
    slots.iter().find_map(|&(slot, source)| match source {
        ir::Source::Envelope(e)
            if slot == usize::from(at)
                && (!needs_stages
                    || out
                        .envelopes
                        .get(usize::from(e))
                        .is_some_and(|env| env.stages)) =>
        {
            Some(e)
        }
        _ => None,
    })
}

/// Shared live target routing for external and timed modulators.
pub(crate) fn common_route(
    source: ir::Source,
    raw_source: ir::Source,
    t: &ModTarget,
    volume_curve: ir::Curve,
    pitch_semitones: f32,
    record_volume_curve: bool,
    loc: RouteLoc,
) -> Option<ir::ModRoute> {
    let intensity = t.signed_intensity();
    let tau_ms = laws::route_tau_ms(t.lag_ms);
    let route = match (t.param.as_str(), t.slot) {
        ("volume", None) => {
            if record_volume_curve {
                kontra_law::record(|| kontra_law::Application {
                    id: kontra_law::LawId("kontakt.volume_source_curve.v1"),
                    location: loc.path("curve"),
                    input: format!("source={raw_source:?}"),
                    output: format!("{volume_curve:?}"),
                });
            }
            ir::ModRoute::new(source, ir::ParamAddr::Volume, intensity)
                .law(ir::RouteLaw::Gain(volume_curve))
        }
        ("pan", None) => ir::ModRoute::new(source, ir::ParamAddr::Pan, intensity),
        ("pitch", None) => {
            ir::ModRoute::new(source, ir::ParamAddr::Pitch, intensity).span(pitch_semitones)
        }
        ("filterCutoff", Some(insert)) => {
            ir::ModRoute::new(source, ir::ParamAddr::FilterCutoff { insert }, intensity)
        }
        ("filterQ", Some(insert)) => {
            ir::ModRoute::new(source, ir::ParamAddr::FilterResonance { insert }, intensity)
        }
        (param, None) if let Some(value) = crate::wavetable::target(param) => {
            ir::ModRoute::new(source, ir::ParamAddr::Wavetable(value), intensity)
        }
        (param, Some(insert))
            if crate::provenance::eq_band_index(param, loc.group, loc.slot, loc.target)
                .is_some() =>
        {
            let result = laws::eq_gain(source, insert, param, intensity);
            kontra_law::record(|| kontra_law::Application {
                id: kontra_law::LawId("kontakt.eq_gain_route.v1"),
                location: loc.path(""),
                input: format!(
                    "source={source:?}, insert={insert}, param={param}, intensity={intensity:?}"
                ),
                output: format!("{result:?}"),
            });
            result?
        }
        (param, Some(insert)) if param.starts_with("sendLevel") => {
            // The summed rack follows MIDI changes at span boundaries. Do not
            // silently accept routes that additionally require a smoothing ramp.
            if t.lag_ms > 0 {
                return None;
            }
            crate::modulation::group_send_route(source, raw_source, insert, param, intensity)?
        }
        (param, Some(insert)) => crate::drive::route(source, insert, param, intensity)?,
        (param, None) => crate::modulation::bus_route(source, param, intensity)?,
    };
    if tau_ms > 0.0
        || matches!(
            route.target,
            ir::ParamAddr::Volume | ir::ParamAddr::Pitch | ir::ParamAddr::Wavetable(_)
        )
    {
        record_lag(loc.group, loc.slot, loc.target, t.lag_ms, tau_ms);
    }
    Some(route.smooth(tau_ms))
}

/// A route to another modulator's knob (`frequency`, `intensity`, or `startPhase`).
pub(crate) fn modulator_route(
    source: ir::Source,
    param: &str,
    at: u8,
    t: &ModTarget,
    timed_slots: &[(usize, ir::Source)],
) -> Option<ir::ModRoute> {
    let (_, of) = timed_slots.iter().find(|&&(n, _)| n == usize::from(at))?;
    let tau_ms = laws::route_tau_ms(t.lag_ms);
    match (param, *of) {
        ("frequency", ir::Source::Lfo(lfo)) => {
            Some(laws::lfo_rate(source, lfo, t.signed_intensity()).smooth(tau_ms))
        }
        ("pulseWidth", ir::Source::Lfo(lfo)) => Some(
            ir::ModRoute::new(
                source,
                ir::ParamAddr::LfoParam {
                    lfo,
                    param: ir::LfoParam::PulseWidth,
                },
                t.signed_intensity(),
            )
            .smooth(tau_ms),
        ),
        ("startPhase", ir::Source::Lfo(lfo)) if !matches!(source, ir::Source::HeldTime { .. }) => {
            Some(
                ir::ModRoute::new(
                    source,
                    ir::ParamAddr::LfoParam {
                        lfo,
                        param: ir::LfoParam::Phase,
                    },
                    t.signed_intensity(),
                )
                .smooth(tau_ms),
            )
        }
        ("intensity", of) if t.unknown_flags & 4 == 0 => Some(
            ir::ModRoute::new(
                source,
                ir::ParamAddr::RouteIntensity { of },
                t.signed_intensity(),
            )
            .smooth(tau_ms),
        ),
        ("legacyAddIntensity", of) => Some(
            ir::ModRoute::new(
                source,
                ir::ParamAddr::LegacyAddIntensity { of },
                t.signed_intensity(),
            )
            .smooth(tau_ms),
        ),
        (param, ir::Source::Envelope(env)) if crate::modulation::dbd_stage(param).is_some() => {
            let stage = crate::modulation::dbd_stage(param)?;
            let law = if stage == ir::EnvStage::Break {
                ir::RouteLaw::Linear
            } else {
                ir::RouteLaw::Time(laws::time_scale(source, false))
            };
            Some(
                ir::ModRoute::new(
                    source,
                    ir::ParamAddr::EnvelopeStage {
                        envelope: Some(env),
                        stage,
                    },
                    t.signed_intensity(),
                )
                .law(law)
                .smooth(tau_ms),
            )
        }
        (param, ir::Source::Envelope(env))
            if crate::modulation::flex_stage_addr(param, env).is_some() =>
        {
            let addr = crate::modulation::flex_stage_addr(param, env)?;
            let law = match addr {
                ir::ParamAddr::FlexStageTime { .. } => {
                    ir::RouteLaw::Time(laws::time_scale(source, false))
                }
                _ => crate::modulation::flex_law(addr),
            };
            Some(
                ir::ModRoute::new(source, addr, t.signed_intensity())
                    .law(law)
                    .smooth(tau_ms),
            )
        }
        (param, of) if crate::modulation::step_mod_step(param).is_some() => {
            let step = crate::modulation::step_mod_step(param)?;
            let shaper = match of {
                ir::Source::Shaped(s) => Some(s),
                _ => None,
            };
            Some(
                ir::ModRoute::new(
                    source,
                    ir::ParamAddr::StepModStepAmp { shaper, step },
                    t.signed_intensity(),
                )
                .smooth(tau_ms),
            )
        }
        _ => None,
    }
}

/// A route that adds to another modulator's depth instead of scaling it
/// (target flag 4), where that depth rests at zero: a mod wheel that fades a
/// vibrato in. `0 + d·x` is the modulator at depth `d` scaled by `x`. On any
/// other resting depth the route is not carried.
fn added_depth(
    out: &mut ir::Group,
    source: ir::Source,
    param: &str,
    at: u8,
    t: &ModTarget,
    timed_slots: &[(usize, ir::Source)],
) -> Option<ir::ModRoute> {
    let depth = t.signed_intensity();
    if param != "intensity" || t.unknown_flags & 4 == 0 || depth < 0.0 || source.is_bipolar() {
        return None;
    }
    let &(_, of) = timed_slots.iter().find(|&&(n, _)| n == usize::from(at))?;
    let mut driven = out.mods.iter_mut().filter(|m| m.route.source == of);
    let (Some(only), None) = (driven.next(), driven.next()) else {
        return None;
    };
    if only.route.target != ir::ParamAddr::Pitch || only.route.depth != 0.0 {
        return None;
    }
    only.route.depth = depth;
    Some(
        ir::ModRoute::new(source, ir::ParamAddr::RouteIntensity { of }, 1.0)
            .smooth(laws::route_tau_ms(t.lag_ms)),
    )
}

fn ahdsr_route(
    stage: &str,
    source: ir::Source,
    raw_source: ir::Source,
    intensity: f32,
    scale: ir::TimeScale,
    envelope: Option<u8>,
) -> Option<ir::ModRoute> {
    let stage = ahdsr_stage(stage)?;
    // Sustain scales knob `u` by `m^p`, and Kontakt sustain is `S = u³`, so `S' = S·m^(3p)`.
    let law = if stage == ir::EnvStage::Sustain {
        ir::RouteLaw::Gain(ir::Curve::Depth {
            power: 3 * laws::source_power(raw_source),
        })
    } else {
        ir::RouteLaw::Time(scale)
    };
    Some(
        ir::ModRoute::new(
            source,
            ir::ParamAddr::EnvelopeStage { envelope, stage },
            intensity,
        )
        .law(law),
    )
}

/// Whether a Kontakt target reads its source signed (-1..=1).
pub(crate) fn signed_route(param: &str) -> bool {
    crate::modulation::is_signed(param)
}

/// `source` through a modulation shaper, sampled at 128 even steps.
pub(crate) fn shaped(
    shapers: &mut Vec<ir::Transfer>,
    source: ir::Source,
    curve: &ShaperCurve,
    signed: bool,
) -> Option<ir::Source> {
    let n = u8::try_from(shapers.len()).ok()?;
    let law = match curve {
        ShaperCurve::Breakpoints(points) if !points.is_empty() => {
            let points: Vec<_> = points.iter().map(|p| (p.x, p.y, p.curve)).collect();
            Some(kontra_law::kontakt::modulation_shaper(&points))
        }
        _ => None,
    };
    shapers.push(ir::Transfer {
        stepped: false,
        source,
        table: (0..128)
            .map(|k| {
                let x = k as f32 / 127.0;
                let y = law
                    .as_ref()
                    .map_or_else(|| curve.evaluate(x), |l| l.eval(x));
                if signed { 2.0 * y - 1.0 } else { y }
            })
            .collect(),
        smooth_s: 0.0,
    });
    Some(ir::Source::Shaped(n))
}

pub(crate) fn record_lag(group: usize, route: usize, target: usize, lag: i16, tau: f32) {
    kontra_law::record(|| kontra_law::Application {
        id: kontra_law::LawId("kontakt.route_tau_ms.v1"),
        location: format!("groups/{group}/routes/{route}/targets/{target}/tau_ms"),
        input: format!("lag_ms={lag}"),
        output: format!("{tau:?}"),
    });
}

/// Kontakt 8 polyphonic expression source codes (`13..=18`):
/// 13 = Poly Pitch Bend, 14 = Poly Volume, 15 = Poly Pan,
/// 16 = Poly Expression, 17 = Poly Timbre, 18 = Poly Brightness.
fn poly_expression_source(code: u8) -> Option<ir::Source> {
    match code {
        13 => Some(ir::Source::NoteExpr(ir::NoteExpr::Tune)),
        14 => Some(ir::Source::NoteExpr(ir::NoteExpr::Gain)),
        15 => Some(ir::Source::NoteExpr(ir::NoteExpr::Pan)),
        16 => Some(ir::Source::NoteExpr(ir::NoteExpr::Expression)),
        17 | 18 => Some(ir::Source::NoteExpr(ir::NoteExpr::Brightness)),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ni_file::kontakt::objects::Breakpoint;

    #[test]
    fn stage_targets_only_accept_staged_envelopes() {
        let mut group = ir::Group::DEFAULT;
        group.envelopes = vec![
            ir::Breakpoints {
                start: 0.0,
                points: vec![],
                sustain: None,
                loop_from: None,
                stages: false,
            },
            ir::Breakpoints {
                start: 0.0,
                points: vec![],
                sustain: None,
                loop_from: None,
                stages: true,
            },
        ];
        let slots = [(4, ir::Source::Envelope(0)), (5, ir::Source::Envelope(1))];
        for stage in ["ahdsr_hold", "ahdsr_decay", "ahdsr_sustain"] {
            assert_eq!(staged_envelope(&group, &slots, 4, stage), None);
            assert_eq!(staged_envelope(&group, &slots, 5, stage), Some(1));
        }
        for stage in ["ahdsr_attack", "ahdsr_release"] {
            assert_eq!(staged_envelope(&group, &slots, 4, stage), Some(0));
            assert_eq!(staged_envelope(&group, &slots, 5, stage), Some(1));
        }
    }

    #[test]
    fn curved_crossfade_keeps_both_layers_near_the_native_midpoint() {
        let point = |x, y, curve| Breakpoint { x, y, curve };
        for (a, b, native) in [(1.0, 0.0, 0.663), (0.0, 1.0, 0.664)] {
            let curve = ShaperCurve::Breakpoints(vec![
                point(0.332_677_16, a, -0.084_459_46),
                point(0.667_322_8, b, 0.0),
            ]);
            let mut shapers = Vec::new();
            shaped(&mut shapers, ir::Source::Controller(1), &curve, false).unwrap();
            let actual = shapers[0].apply(64.0 / 127.0);
            assert!((actual - native).abs() < 0.035, "{actual} vs {native}");
        }
    }

    #[test]
    fn a_shaped_pitch_bend_stays_bipolar_on_a_signed_route() {
        let flat = ShaperCurve::Breakpoints(vec![
            Breakpoint {
                x: 0.0,
                y: 0.5,
                curve: 0.0,
            },
            Breakpoint {
                x: 1.0,
                y: 0.5,
                curve: 0.0,
            },
        ]);
        let mut shapers = Vec::new();
        shaped(
            &mut shapers,
            ir::Source::PitchBend,
            &flat,
            signed_route("playPos"),
        )
        .unwrap();
        shaped(
            &mut shapers,
            ir::Source::PitchBend,
            &flat,
            signed_route("volume"),
        )
        .unwrap();
        assert!(shapers[0].apply(0.5).abs() < 1e-6, "{:?}", shapers[0].table);
        assert!((shapers[1].apply(0.5) - 0.5).abs() < 1e-6);
    }

    #[test]
    fn key_position_unshaped_is_c3_centered_octaves_and_deduplicated() {
        let mut shapers = Vec::new();
        let a = key_bipolar(&mut shapers).unwrap();
        let b = key_bipolar(&mut shapers).unwrap();
        assert_eq!(a, b);
        assert_eq!(shapers.len(), 1);
        let t = &shapers[0];
        assert_eq!(t.source, ir::Source::Key);
        for (key, expected) in [
            (0u8, -5.0f32),
            (48, -1.0),
            (60, 0.0),
            (72, 1.0),
            (127, 67.0 / 12.0),
        ] {
            let actual = t.apply(f32::from(key) / 127.0);
            assert!((actual - expected).abs() < 1e-5, "key {key}: {actual}");
        }
        assert!(!signed_route("ahdsr_hold"));
        assert!(!signed_route("ahdsr_decay"));
        assert!(!signed_route("ahdsr_sustain"));
        assert!(signed_route("pan"));
        assert!(signed_route("pitch"));
    }

    #[test]
    fn laws_cover_inverted_env_depth_pressure_power_time_scale_and_dbd() {
        let mut env = ir::Envelope::GATE;
        laws::envelope_depth(&mut env, -0.6, false);
        assert!((env.floor - 1.0).abs() < 1e-6);
        assert!((env.depth - -0.6).abs() < 1e-6);
        laws::envelope_depth(&mut env, -0.6, true);
        assert!((env.floor - 0.6).abs() < 1e-6);
        assert!((env.depth - -0.6).abs() < 1e-6);

        assert_eq!(
            laws::volume(ir::Source::Pressure),
            ir::Curve::Depth { power: 1 }
        );
        assert_eq!(
            laws::volume(ir::Source::ReleaseVelocity),
            ir::Curve::Depth { power: 3 }
        );
        for cubed in [
            ir::Source::Key,
            ir::Source::Velocity,
            ir::Source::ReleaseVelocity,
            ir::Source::HeldTime { span_ms: 1000 },
            ir::Source::Constant,
            ir::Source::Random { bipolar: false },
            ir::Source::Random { bipolar: true },
        ] {
            assert_eq!(
                laws::time_scale(cubed, false),
                ir::TimeScale::LogKnob {
                    floor_ms: 2.0,
                    power: 3
                },
                "KT-01: modern AHDSR time must apply fcubic (power 3) for {cubed:?}"
            );
            assert_eq!(
                laws::time_scale(cubed, true),
                ir::TimeScale::Linear { power: 3 }
            );
            let sustain = ahdsr_route(
                "ahdsr_sustain",
                ir::Source::Shaped(0),
                cubed,
                1.0,
                laws::time_scale(cubed, false),
                None,
            )
            .expect("cubed sustain route");
            assert_eq!(
                sustain.law,
                ir::RouteLaw::Gain(ir::Curve::Depth { power: 9 }),
                "KT-01: cubed source {cubed:?} -> Sustain must compose to power 9"
            );
        }
        for plain in [
            ir::Source::PitchBend,
            ir::Source::Pressure,
            ir::Source::Controller(1),
            ir::Source::ControllerFrom { cc: 11, start: 127 },
            ir::Source::Script(0),
            ir::Source::ZoneEnvelope(0),
        ] {
            assert_eq!(
                laws::time_scale(plain, false),
                ir::TimeScale::LogKnob {
                    floor_ms: 2.0,
                    power: 1
                },
                "KT-01: modern AHDSR time stays power 1 for {plain:?}"
            );
            assert_eq!(
                laws::time_scale(plain, true),
                ir::TimeScale::Linear { power: 3 }
            );
            let sustain = ahdsr_route(
                "ahdsr_sustain",
                plain,
                plain,
                1.0,
                laws::time_scale(plain, false),
                None,
            )
            .expect("plain sustain route");
            assert_eq!(
                sustain.law,
                ir::RouteLaw::Gain(ir::Curve::Depth { power: 3 }),
                "KT-01: plain source {plain:?} -> Sustain stays power 3"
            );
        }

        let dbd = ni_file::kontakt::objects::EnvelopeDbd {
            version: 0x12,
            values: [100.0, 0.1, 200.0],
            extra: None,
            records: None,
            flag: Some(0),
        };
        let bp = laws::dbd(&dbd);
        assert!((bp.start - 1.0).abs() < 1e-6);
        assert_eq!(bp.points.len(), 2);
        assert!((bp.points[0].ms - 100.0).abs() < 1e-6);
        assert!((bp.points[0].level - 0.3).abs() < 1e-6);
        assert!((bp.points[1].ms - 200.0).abs() < 1e-6);
        assert!((bp.points[1].level - 0.0).abs() < 1e-6);
        assert_eq!(bp.sustain, None);

        let flagged = ni_file::kontakt::objects::EnvelopeDbd {
            flag: Some(1),
            ..dbd
        };
        let bp = laws::dbd(&flagged);
        assert_eq!(bp.start, 0.0);
        assert!(bp.points.is_empty());
    }

    #[test]
    fn kt14_common_route_preserves_lag_ms_across_all_live_targets() {
        let make_target = |param: &str, slot: Option<u8>| ModTarget {
            name: String::new(),
            param: param.to_string(),
            intensity: 0.5,
            slot,
            lag_ms: 50,
            shaper: None,
            table_open: false,
            unknown_i16: -1,
            unknown_flags: 0,
        };
        let cases = [
            ("volume", None),
            ("pan", None),
            ("pitch", None),
            ("wavetablePosition", None),
            ("filterCutoff", Some(0)),
            ("filterQ", Some(0)),
            ("eqGain1", Some(1)),
            ("distortionIntensity", Some(2)),
        ];
        for (param, slot) in cases {
            let t = make_target(param, slot);
            let route = common_route(
                ir::Source::Controller(1),
                ir::Source::Controller(1),
                &t,
                ir::Curve::Depth { power: 1 },
                laws::PITCH_SEMITONES,
                false,
                RouteLoc {
                    group: 0,
                    slot: 0,
                    target: 0,
                },
            )
            .unwrap_or_else(|| panic!("expected route for {param}"));
            assert!(
                route.smooth_ms > 0.0,
                "KT-14: expected smooth_ms > 0 for {param}, got {}",
                route.smooth_ms
            );
        }
        let freq = make_target("frequency", Some(0));
        let lfo_route = modulator_route(
            ir::Source::Controller(1),
            "frequency",
            0,
            &freq,
            &[(0, ir::Source::Lfo(0))],
        )
        .expect("lfo frequency route");
        assert!(
            lfo_route.smooth_ms > 0.0,
            "KT-14: expected smooth_ms > 0 for LFO frequency"
        );
    }

    #[test]
    fn a_wheel_that_adds_to_a_resting_vibrato_fades_it_in() {
        let wheel = ModTarget {
            name: String::new(),
            param: "intensity".into(),
            intensity: 0.49 / 12.0,
            slot: Some(2),
            lag_ms: 0,
            shaper: None,
            table_open: false,
            unknown_i16: -1,
            unknown_flags: 20,
        };
        let (cc, lfo) = (ir::Source::Controller(1), ir::Source::Lfo(0));
        let group = |rest: f32| {
            let mut group = ir::Group::DEFAULT;
            group.mods.push(ir::Mod {
                name: String::new(),
                slot: 2,
                target: 0,
                bypass: false,
                route: ir::ModRoute::new(lfo, ir::ParamAddr::Pitch, rest).span(12.0),
            });
            group
        };
        let mut resting = group(0.0);
        let slots = [(2, lfo)];
        assert!(modulator_route(cc, "intensity", 2, &wheel, &slots).is_none());
        let route = added_depth(&mut resting, cc, "intensity", 2, &wheel, &slots).expect("route");
        assert_eq!(route.target, ir::ParamAddr::RouteIntensity { of: lfo });
        assert_eq!((route.source, route.depth), (cc, 1.0));
        assert_eq!(resting.mods[0].route.depth, wheel.intensity);

        let mut sounding = group(0.1);
        assert!(added_depth(&mut sounding, cc, "intensity", 2, &wheel, &slots).is_none());
        assert_eq!(sounding.mods[0].route.depth, 0.1);
    }

    #[test]
    fn poly_expression_sources_map_to_note_expr() {
        let expected = [
            (13u8, ir::NoteExpr::Tune),
            (14, ir::NoteExpr::Gain),
            (15, ir::NoteExpr::Pan),
            (16, ir::NoteExpr::Expression),
            (17, ir::NoteExpr::Brightness),
            (18, ir::NoteExpr::Brightness),
        ];
        for (code, expr) in expected {
            assert_eq!(
                poly_expression_source(code),
                Some(ir::Source::NoteExpr(expr)),
                "code {code}"
            );
        }
        assert_eq!(poly_expression_source(99), None);
    }

    #[test]
    fn group_send_levels_preserve_the_insert_cc_depth_and_rerouted_send_numbers() {
        use ni_file::kontakt::{Chunk, StructuredObject};
        // Native external modulation array, including both CC orders seen in
        // user reports. The insert number must not become the send number.
        for order in [[1, 2, 3, 4], [2, 3, 0, 1]] {
            let mut array = vec![0, 0x12, 0];
            for (cc, send) in (100u8..).zip(order) {
                let name = format!("sendLevel{send}");
                let mut fields = 1u32.to_le_bytes().to_vec();
                fields.extend((name.len() as u32).to_le_bytes());
                fields.extend(name.bytes());
                fields.extend(0.75f32.to_le_bytes());
                fields.extend((-1i16).to_le_bytes());
                fields.push(0x12); // Negative depth.
                fields.extend(0i16.to_le_bytes()); // No lag.
                fields.extend(0u32.to_le_bytes()); // No target name.
                fields.extend([6, 0]); // Insert 6, table closed.
                if cc == 103 {
                    fields.extend([1, 1]); // Enabled 128-point shaper.
                    for step in 0..128 {
                        fields.extend((step as f32 / 127.).powi(2).to_le_bytes());
                    }
                } else {
                    fields.push(0);
                }
                fields.extend(0u32.to_le_bytes()); // No assignment name.
                fields.extend(1u32.to_le_bytes());
                fields.extend(4u32.to_le_bytes()); // MIDI CC.
                fields.extend([cc, 80, 0, 0, 0]); // Starts at 80, enabled.
                fields.extend(0u32.to_le_bytes());
                let mut data = vec![1, 0, 1];
                data.extend((fields.len() as u32).to_le_bytes());
                data.extend(fields);
                data.extend([0; 8]);
                array.push(1);
                Chunk { id: 0x0c, data }
                    .write(&mut array)
                    .expect("assignment");
            }
            array.extend([0; 28]);
            let group = Group(StructuredObject {
                version: 0x90,
                private_data: vec![],
                public_data: vec![],
                children: vec![Chunk {
                    id: EXTERNAL_MODS,
                    data: array,
                }],
            });
            let mut out = ir::Group::DEFAULT;
            let mut notes = Notes::default();
            external(&group, 0, &[], ir::Source::Constant, &mut out, &mut notes).expect("group");
            assert!(notes.finish().is_empty());
            assert_eq!(out.mods.len(), 4);
            for ((cc, send), m) in (100u8..).zip(order).zip(&out.mods) {
                let raw = ir::Source::ControllerFrom { cc, start: 80 };
                if cc == 103 {
                    assert_eq!(m.route.source, ir::Source::Shaped(0));
                    assert_eq!(out.shapers[0].source, raw);
                    let x = 80.0f32 / 127.;
                    assert!((out.shapers[0].apply(x) - x * x).abs() < 1e-5);
                } else {
                    assert_eq!(m.route.source, raw);
                }
                assert_eq!(
                    m.route.target,
                    ir::ParamAddr::EffectParam {
                        insert: 6,
                        param: ir::EffectParam::SendLevel(send),
                    }
                );
                assert_eq!(m.route.depth, -0.75);
                assert_eq!(
                    m.route.law,
                    ir::RouteLaw::Gain(ir::Curve::Depth { power: 1 })
                );
            }
        }
    }

    #[test]
    fn missing_external_modulator_target_reports_group_and_target_slot_context() {
        let xml = r#"<?xml version="1.0"?>
<K2_Container index="0" type="single_program" version="0.50"><Programs>
<K2_Program index="0" name="ModDiag" version="0.80">
<Parameters/><Scripts/><Polyphony/><ProgramInsertFX/><ProgramSendFX/>
<Groups>
<K2_Group index="0" name="Brass" version="0.90">
<Parameters/><GroupStart/><PlaybackMode version="1.0"><V name="type" value="sampler"/></PlaybackMode>
<GroupInsertFX/><IntModulators/>
<ExtModulators>
<K2_ExtMod index="0" version="1.0">
<Targets>
<Target index="0"><V name="target" value="frequency"/><V name="targetObjIdx" value="3"/><V name="intensity" value="0.5"/></Target>
</Targets>
<V name="type" value="extMod"/><V name="source" value="midiCC"/><V name="ccNumber" value="1"/><V name="name" value="CC1_MOD"/>
</K2_ExtMod>
<K2_ExtMod index="1" version="1.0">
<Targets>
<Target index="0"><V name="target" value="loopStart"/><V name="intensity" value="0.5"/></Target>
</Targets>
<V name="type" value="extMod"/><V name="source" value="rlsTrigCounter"/><V name="name" value="REL_LOOP"/>
</K2_ExtMod>
</ExtModulators>
</K2_Group>
</Groups>
<Zones/>
</K2_Program></Programs></K2_Container>"#;
        let bytes = crate::legacy_xml::chunk_stream(xml).expect("xml chunks");
        let chunks = ni_file::kontakt::KontaktChunks::read(std::io::Cursor::new(bytes))
            .expect("kontakt chunks");
        let program = chunks.program().unwrap().expect("program");
        let groups = ni_file::kontakt::objects::GroupList::try_from(
            program.0.find_first(0x33).expect("group list"),
        )
        .expect("group list");

        let mut notes = Notes::default();
        let mut out = ir::Group {
            name: "Brass".into(),
            ..ir::Group::DEFAULT
        };
        external(
            &groups.groups[0],
            2,
            &[],
            ir::Source::HeldTime { span_ms: 1000 },
            &mut out,
            &mut notes,
        )
        .expect("external mods");

        let diags = notes.finish();
        let find = |feature: &str| {
            diags
                .iter()
                .find(|d| d.feature == feature)
                .unwrap_or_else(|| panic!("missing diagnostic {feature}: {diags:?}"))
        };
        let slot_diag = find("external modulator MidiCc(1) -> module frequency");
        assert_eq!(slot_diag.impact, ir::Impact::Audible);
        assert!(
            slot_diag.detail.contains("group 2 (Brass)"),
            "{slot_diag:?}"
        );
        assert!(slot_diag.detail.contains("target slot 3"), "{slot_diag:?}");
        assert!(
            slot_diag.detail.contains("mod slot 16 (CC1_MOD)"),
            "{slot_diag:?}"
        );

        let param_diag = find("external modulator ReleaseTriggerCounter -> loopStart");
        assert_eq!(param_diag.impact, ir::Impact::Audible);
        assert!(
            param_diag.detail.contains("group 2 (Brass)"),
            "{param_diag:?}"
        );
        assert!(!param_diag.detail.contains("target slot"), "{param_diag:?}");
        assert!(
            param_diag.detail.contains("mod slot 17 (REL_LOOP)"),
            "{param_diag:?}"
        );
    }

    #[test]
    fn poly_and_channel_aftertouch_emit_distinct_sources_directly() {
        use ni_file::kontakt::{Chunk, StructuredObject};
        assert_eq!(
            laws::volume(ir::Source::PolyPressure),
            ir::Curve::Depth { power: 1 }
        );
        assert_eq!(
            laws::volume(ir::Source::ChannelPressure),
            ir::Curve::Depth { power: 1 }
        );
        for pressure in [ir::Source::PolyPressure, ir::Source::ChannelPressure] {
            assert_eq!(
                laws::time_scale(pressure, false),
                ir::TimeScale::LogKnob {
                    floor_ms: 2.0,
                    power: 1
                }
            );
        }

        let mut array = vec![0, 0x12, 0];
        for (source_code, target_name, target_slot) in
            [(2u32, "volume", None), (3u32, "intensity", Some(0u8))]
        {
            let mut fields = 1u32.to_le_bytes().to_vec();
            fields.extend((target_name.len() as u32).to_le_bytes());
            fields.extend(target_name.bytes());
            fields.extend(0.5f32.to_le_bytes());
            fields.extend((-1i16).to_le_bytes());
            fields.push(0x10); // Positive depth.
            fields.extend(0i16.to_le_bytes());
            fields.extend(0u32.to_le_bytes());
            match target_slot {
                Some(slot) => fields.extend([slot, 0]),
                None => fields.push(0),
            }
            fields.push(0); // No shaper.
            fields.extend(0u32.to_le_bytes());
            fields.extend(1u32.to_le_bytes());
            fields.extend(source_code.to_le_bytes());
            fields.extend([0, 0, 0, 0]);
            fields.extend(0u32.to_le_bytes());
            let mut data = vec![1, 0, 1];
            data.extend((fields.len() as u32).to_le_bytes());
            data.extend(fields);
            data.extend([0; 8]);
            array.push(1);
            Chunk { id: 0x0c, data }
                .write(&mut array)
                .expect("assignment");
        }
        array.extend([0; 30]);
        let group = Group(StructuredObject {
            version: 0x90,
            private_data: vec![],
            public_data: vec![],
            children: vec![Chunk {
                id: EXTERNAL_MODS,
                data: array,
            }],
        });
        let mut out = ir::Group::DEFAULT;
        let mut notes = Notes::default();
        let lfo = ir::Source::Lfo(0);
        external(
            &group,
            0,
            &[(0, lfo)],
            ir::Source::Constant,
            &mut out,
            &mut notes,
        )
        .expect("external mods");
        assert!(notes.finish().is_empty());
        assert_eq!(out.mods.len(), 2);
        assert_eq!(out.mods[0].route.source, ir::Source::PolyPressure);
        assert_eq!(out.mods[0].route.target, ir::ParamAddr::Volume);
        assert_eq!(out.mods[1].route.source, ir::Source::ChannelPressure);
        assert_eq!(
            out.mods[1].route.target,
            ir::ParamAddr::RouteIntensity { of: lfo }
        );
    }
}
