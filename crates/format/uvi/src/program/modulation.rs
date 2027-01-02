//! Modulation routes of a program that the engine carries.

use std::collections::HashMap;

use kontra_ir as ir;
use kontra_law::uvi::ENVELOPE_CURVE;
use roxmltree::{Node, NodeId};

use super::{Library, Translator, blend, flag, index_of, matrix, num, source_node};

impl<L: Library> Translator<'_, '_, L> {
    /// The amplitude envelope: `DAHDSR`, `AHD`, `AttackDecayEnv`, or `AnalogADSR`
    /// connected to keygroup `Gain` (non-zero ratio), plus any `AnalogADSR`
    /// key/velocity stage-time modulation routes.
    pub(super) fn envelope(
        &mut self,
        kg: Node,
    ) -> Result<Option<(ir::Envelope, Vec<ir::Mod>)>, String> {
        let Some(connection) = kg.descendants().find(|c| {
            c.has_tag_name("SignalConnection")
                && c.attribute("Destination") == Some("Gain")
                && num(*c, "Ratio", 0.0).is_ok_and(|r| r != 0.0)
                && !flag(*c, "Bypass")
                && source_node(self.program, *c)
                    .is_some_and(|n| is_amp_env(n) && !flag(n, "Bypass"))
        }) else {
            return Ok(None);
        };
        let Some(env) = source_node(self.program, connection) else {
            return Ok(None);
        };
        let source = connection.attribute("Source").unwrap_or_default();
        self.slots
            .insert((self.out.groups.len(), env.id(), Slot::Amp), 0);
        let ratio = num(connection, "Ratio", 1.0)?;
        let depth = ratio.abs().clamp(0.0, 1.0) as f32;
        let floor = (1.0 - depth).max(0.0);
        let is_ad = env.has_tag_name("AttackDecayEnv");
        let is_analog = env.has_tag_name("AnalogADSR");
        let one_shot = env.has_tag_name("AHD")
            || is_ad
            || flag(env, "OneShot")
            || (is_analog && flag(env, "AttackDecayMode"));
        let seconds = |name| num(env, name, 0.0).map(|t| t.clamp(0.0, 30.0) as f32);
        let shape = |name| curve(env, name).unwrap_or(0.0);
        let sustain = if one_shot {
            0.0
        } else {
            num(env, "SustainLevel", 1.0)?.clamp(0.0, 1.0) as f32
        };
        let punch = if is_analog {
            num(env, "Punch", 0.0)?.clamp(0.0, 1.0) as f32
        } else {
            0.0
        };
        let result = ir::Envelope {
            attack: if is_ad {
                seconds("Attack")?
            } else {
                seconds("AttackTime")?
            },
            hold: if is_ad { 0.0 } else { seconds("HoldTime")? },
            decay: seconds("DecayTime")?,
            sustain,
            release: if is_ad { 0.0 } else { seconds("ReleaseTime")? },
            release_delay: 0.0,
            attack_shape: if punch > 0.0 {
                -4.0 * punch
            } else if is_ad {
                0.0
            } else {
                shape("AttackCurve")
            },
            decay_shape: if punch > 0.0 {
                -4.0 * punch
            } else if is_ad {
                0.0
            } else {
                shape("DecayCurve")
            },
            release_shape: if is_ad { 0.0 } else { shape("ReleaseCurve") },
            lag: 0.0,
            delay: if is_ad { 0.0 } else { seconds("DelayTime")? },
            floor,
            depth,
            one_shot,
        };
        let mut mods = Vec::new();
        if is_analog {
            for (attr, scale, src, stage) in [
                ("KeyToAttack", 0.5, ir::Source::Key, ir::EnvStage::Attack),
                ("KeyToDecay", 0.5, ir::Source::Key, ir::EnvStage::Decay),
                (
                    "VelToAttack",
                    1.0,
                    ir::Source::Velocity,
                    ir::EnvStage::Attack,
                ),
                ("VelToDecay", 1.0, ir::Source::Velocity, ir::EnvStage::Decay),
            ] {
                let raw = num(env, attr, 0.0)?;
                if raw != 0.0 {
                    mods.push(ir::Mod {
                        name: String::new(),
                        slot: 0,
                        target: 0,
                        bypass: false,
                        route: ir::ModRoute::new(
                            src,
                            ir::ParamAddr::EnvelopeStage {
                                envelope: None,
                                stage,
                            },
                            (-raw * scale).clamp(-1.0, 1.0) as f32,
                        )
                        .law(ir::RouteLaw::Time(ir::TimeScale::Linear { power: 1 })),
                    });
                }
            }
        }
        super::provenance::record("uvi.amp_envelope.v1", env, &source, &result);
        Ok(Some((result, mods)))
    }

    /// A script's modulation (Script Event Modulation) on a gain or pitch:
    /// a route on each group under the element it modulates, driven by `EventId`.
    pub(super) fn script_routes(&mut self) {
        for connection in self.program.descendants() {
            let Some((owner, source)) = script_route(self.program, connection) else {
                continue;
            };
            let Some(id) = source.attribute("EventId").and_then(|i| i.parse().ok()) else {
                continue;
            };
            let macros = matrix::macro_factors(self.program, connection);
            let held = matrix::unmacroed_ratio(self.program, connection);
            let on = held.iter().flat_map(|_| matrix::children(connection));
            self.carried.extend(on.map(|c| c.id()).collect::<Vec<_>>());
            let ratio = held.unwrap_or_else(|| num(connection, "Ratio", 1.0).unwrap_or(1.0) as f32);
            let pitch = connection.attribute("Destination") == Some("Pitch");
            let mapped = matrix::transfer(self.program, connection, None)
                .filter(|t| t.source == ir::Source::Script(id) && !t.table.is_empty());
            let name: String = connection
                .attribute("Source")
                .and_then(|s| s.rsplit('/').next())
                .unwrap_or_default()
                .into();
            let player = owner.has_tag_name("SamplePlayer");
            let scope = if player {
                owner.ancestors().find(|n| n.has_tag_name("Keygroup"))
            } else {
                Some(owner)
            };
            let groups = scope
                .iter()
                .flat_map(|n| n.descendants())
                .filter_map(|n| self.made.get(&n.id()))
                // SamplePlayer zones stay in the first group. Its pitch
                // connection must not leak into sibling generators.
                .flat_map(|range| {
                    if player {
                        range.start..range.start + 1
                    } else {
                        range.clone()
                    }
                });
            for group in groups {
                let Some(g) = self.out.groups.get_mut(group) else {
                    continue;
                };
                let source = if !macros.is_empty() {
                    let input = mapped.clone().unwrap_or(ir::Transfer {
                        source: ir::Source::Script(id),
                        table: Vec::new(),
                        ..Default::default()
                    });
                    let term = ir::Term {
                        input,
                        amount: 1.0,
                        factors: macros.clone(),
                    };
                    let blend = ir::Blend {
                        base: 0.0,
                        terms: vec![term],
                    };
                    ir::Source::Blend(index_of(&mut g.blends, blend))
                } else if let Some(t) = &mapped {
                    ir::Source::Shaped(index_of(&mut g.shapers, t.clone()))
                } else {
                    ir::Source::Script(id)
                };
                let route = if pitch {
                    ir::ModRoute::new(source, ir::ParamAddr::Pitch, 1.0).span(ratio)
                } else {
                    let curve = if ratio < 0.0 {
                        ir::Curve::Falling
                    } else {
                        ir::Curve::Depth { power: 1 }
                    };
                    ir::ModRoute::new(source, ir::ParamAddr::Volume, ratio.abs())
                        .law(ir::RouteLaw::Gain(curve))
                };
                let entry = ir::Mod {
                    name: name.clone(),
                    slot: id,
                    target: 0,
                    bypass: false,
                    route,
                };
                if !g.mods.contains(&entry) {
                    g.mods.push(entry);
                }
            }
        }
    }
}

/// A route: `unit × ratio` per unit of `source`, or of `timed`.
pub(super) struct Route {
    pub source: ir::Source,
    pub timed: Option<Timed>,
    pub unit: f32,
    pub ratio: f32,
}

impl Route {
    fn fixed(source: ir::Source, ratio: f32) -> Self {
        Self {
            source,
            timed: None,
            unit: 1.0,
            ratio,
        }
    }

    fn timed(timed: Timed, ratio: f32) -> Self {
        Self {
            source: ir::Source::Constant,
            timed: Some(timed),
            unit: 1.0,
            ratio,
        }
    }
}

/// A program or layer modulator a group carries a copy of.
pub(super) enum Timed {
    Lfo(ir::Lfo),
    Envelope(ir::Breakpoints),
    /// A saw LFO through a table, and the seconds of a one-pole after it.
    Steps(ir::Lfo, Vec<f32>, f32),
    /// A source read through the connection's mapper ([`matrix::transfer`]).
    Mapped(ir::Transfer),
    /// An LFO its routes reach through a delay and rise ([`rising`]), read
    /// through a table unless it is empty.
    Rising(ir::Lfo, ir::Breakpoints, Vec<f32>),
    /// A source read as a blend ([`blend`]).
    Blend(blend::Blend),
    /// A bipolar LFO read through its connection's mapper table at `(x + 1)/2`.
    MappedLfo {
        lfo: ir::Lfo,
        rise: Option<ir::Breakpoints>,
        table: Vec<f32>,
        stepped: bool,
    },
}

/// The route a connection on `owner`'s `destination` makes.
pub(super) fn route(program: Node, connection: Node, to: (&str, &str)) -> Option<Route> {
    (!flag(connection, "Bypass"))
        .then(|| reach(program, connection, to))
        .flatten()
}

/// [`route`] whether or not the connection is bypassed (a script may turn it on).
pub(super) fn reach(
    program: Node,
    connection: Node,
    (owner, destination): (&str, &str),
) -> Option<Route> {
    if !connection.has_tag_name("SignalConnection")
        || !connection.parent()?.parent()?.has_tag_name(owner)
        || connection.attribute("Destination") != Some(destination)
    {
        return None;
    }
    let sign = if flag(connection, "Inverted") {
        -1.0
    } else {
        1.0
    };
    let ratio = matrix::unkeyed_ratio(program, connection)?;
    let keyed = |r| blend::keyed(program, connection, r);
    if flag(connection, "ConnectionMode") {
        let m = source_node(program, connection)?;
        let id = matrix::live_macro(program, m)?;
        let m0 = num(m, "Value", 0.0).ok()? as f32;
        return keyed(Route::timed(
            Timed::Mapped(ir::Transfer {
                source: ir::Source::Macro(id),
                table: vec![-m0, 1.0 - m0],
                ..Default::default()
            }),
            ratio * sign,
        ));
    }
    if connection
        .attribute("Mapper")
        .is_some_and(|m| !m.is_empty())
    {
        if let Some(node) = source_node(program, connection)
            && (node.has_tag_name("LFO") || node.has_tag_name("MultiLFO"))
            && let Some((lfo, depth, rise)) = rising(node)
            && let Some(mut table) = matrix::mapper(connection)
        {
            if sign < 0.0 {
                return None;
            }
            if depth < 0.0 {
                table.reverse();
            }
            let abs_depth = depth.abs().clamp(0.0, 1.0);
            let scaled_rise = match rise {
                Some(mut bp) => {
                    bp.start *= abs_depth;
                    bp.points.iter_mut().for_each(|pt| pt.level *= abs_depth);
                    Some(bp)
                }
                None if (abs_depth - 1.0).abs() > 1e-6 => Some(ir::Breakpoints {
                    start: abs_depth,
                    points: Vec::new(),
                    sustain: None,
                    loop_from: None,
                    stages: false,
                }),
                None => None,
            };
            return keyed(Route::timed(
                Timed::MappedLfo {
                    lfo,
                    rise: scaled_rise,
                    table,
                    stepped: matrix::discrete(connection),
                },
                ratio,
            ));
        }
        let t = matrix::transfer(program, connection, None)?;
        let held = matches!(
            t.source,
            ir::Source::Constant | ir::Source::Script(_) | ir::Source::Macro(_)
        );
        return (sign > 0.0 && !held)
            .then(|| keyed(Route::timed(Timed::Mapped(t), ratio)))
            .flatten();
    }
    keyed(match connection.attribute("Source")? {
        "@PitchBend" => Route {
            unit: sign,
            ..Route::fixed(ir::Source::PitchBend, ratio)
        },
        "@VoiceParam Velocity" => {
            // MIDI velocity 1..=127 maps to 0..=1; tabulate over 0..=127.
            let table = (0..=127u8)
                .map(|v| f32::from(v.saturating_sub(1)) / 126.0)
                .map(|v| if sign < 0.0 { 1.0 - v } else { v })
                .collect();
            Route::timed(
                Timed::Mapped(ir::Transfer {
                    source: ir::Source::Velocity,
                    table,
                    ..Default::default()
                }),
                ratio,
            )
        }
        s if s.starts_with('$') => {
            let node = source_node(program, connection)?;
            if flag(node, "Bypass") {
                return None;
            }
            match node.tag_name().name() {
                "AHD" if sign > 0.0 => Route::timed(Timed::Envelope(ahd(node)?), ratio),
                "AttackDecayEnv" if sign > 0.0 => {
                    Route::timed(Timed::Envelope(attack_decay(node)?), ratio)
                }
                "DAHDSR" | "AnalogADSR" if sign > 0.0 => {
                    Route::timed(Timed::Envelope(dahdsr(node)?), ratio)
                }
                "MultiEnvelope" | "DataEnvelope" if sign > 0.0 => {
                    Route::timed(Timed::Envelope(multi_env(node)?), ratio)
                }
                "StepEnvelope" if sign > 0.0 => {
                    let (lfo, table, tau) = steps(node)?;
                    Route::timed(Timed::Steps(lfo, table, tau), ratio)
                }
                "Drunk" => {
                    let rate_hz = num(node, "Rate", 1.0).ok()?.clamp(0.05, 20.0) as f32;
                    let step = num(node, "Step", 0.5).ok()?.clamp(0.05, 1.0) as f32;
                    let lfo = ir::Lfo {
                        wave: ir::Wave::Chaos {
                            attractor: ir::Attractor::Lorenz {
                                sigma: 10.0,
                                rho: 28.0,
                                beta: 8.0 / 3.0,
                            },
                            step: (step * 0.25).clamp(0.05, 0.35),
                            scale: 0.05,
                        },
                        rate: ir::Rate::Hz(rate_hz),
                        phase: 0.0,
                        fade_ms: 0.0,
                        clock: parse_clock(node, 1.0)?,
                    };
                    Route {
                        source: ir::Source::Lfo(0),
                        timed: Some(Timed::Lfo(lfo)),
                        unit: sign,
                        ratio,
                    }
                }
                "InterpolationRandom" => {
                    let rate_hz = num(node, "Rate", 1.0).ok()?.clamp(0.05, 20.0) as f32;
                    let lfo = ir::Lfo {
                        wave: ir::Wave::Chaos {
                            attractor: ir::Attractor::Rossler {
                                a: 0.2,
                                b: 0.2,
                                c: 5.7,
                            },
                            step: 0.6,
                            scale: 0.1,
                        },
                        rate: ir::Rate::Hz(rate_hz),
                        phase: 0.0,
                        fade_ms: 0.0,
                        clock: parse_clock(node, 1.0)?,
                    };
                    Route {
                        source: ir::Source::Lfo(0),
                        timed: Some(Timed::Lfo(lfo)),
                        unit: sign * num(node, "Depth", 1.0).ok()?.clamp(0.0, 1.0) as f32,
                        ratio,
                    }
                }
                "StdRandom" => {
                    let rate_hz = num(node, "Rate", 1.0).ok()?.clamp(0.05, 50.0) as f32;
                    let lfo = ir::Lfo {
                        wave: ir::Wave::Random,
                        rate: ir::Rate::Hz(rate_hz),
                        phase: 0.0,
                        fade_ms: 0.0,
                        clock: parse_clock(node, 1.0)?,
                    };
                    Route {
                        source: ir::Source::Lfo(0),
                        timed: Some(Timed::Lfo(lfo)),
                        unit: sign * num(node, "Depth", 1.0).ok()?.clamp(0.0, 1.0) as f32,
                        ratio,
                    }
                }
                "VoiceModulator" => {
                    let steps = num(node, "NumSteps", 8.0).ok()?.round().clamp(1.0, 16.0) as u8;
                    let legato = flag(node, "Legato");
                    Route::fixed(ir::Source::VoiceStep { steps, legato }, ratio * sign)
                }
                "AHD" | "AttackDecayEnv" | "DAHDSR" | "AnalogADSR" | "MultiEnvelope"
                | "DataEnvelope" | "StepEnvelope" => return None,
                _ => {
                    if let Some(steps) = blend::table(program, node, sign < 0.0) {
                        Route::timed(steps?, ratio)
                    } else {
                        let (lfo, depth, rise) = rising(node)?;
                        let timed = match rise {
                            Some(rise) => Timed::Rising(lfo, rise, Vec::new()),
                            None => Timed::Lfo(lfo),
                        };
                        Route {
                            source: ir::Source::Lfo(0),
                            timed: Some(timed),
                            unit: sign * depth,
                            ratio,
                        }
                    }
                }
            }
        }
        s => {
            let source = ir::Source::Controller(s.strip_prefix("@MIDI CC ")?.trim().parse().ok()?);
            if sign > 0.0 {
                Route::fixed(source, ratio)
            } else {
                Route::timed(
                    Timed::Mapped(ir::Transfer {
                        source,
                        table: vec![1.0, 0.0],
                        ..Default::default()
                    }),
                    ratio,
                )
            }
        }
    })
}

fn is_amp_env(n: Node) -> bool {
    matches!(
        n.tag_name().name(),
        "DAHDSR" | "AHD" | "AttackDecayEnv" | "AnalogADSR"
    )
}

/// A connection on a keygroup's `Gain` (excluding the amplitude envelope).
pub(super) fn gain_route(program: Node, connection: Node) -> Option<Route> {
    if source_node(program, connection).is_some_and(is_amp_env) {
        return None;
    }
    factor(
        route(program, connection, ("Keygroup", "Gain"))?,
        connection,
    )
}

/// Adapts `r` for a multiplicative destination (`1 − r + r·x`, or `1 + r·x` below zero).
pub(super) fn factor(mut r: Route, connection: Node) -> Option<Route> {
    r.ratio = r.ratio.clamp(-1.0, 1.0);
    let d = r.unit;
    let table = vec![(1.0 - d) / 2.0, (1.0 + d) / 2.0];
    r.timed = match r.timed.take() {
        Some(Timed::Rising(lfo, rise, t)) if t.is_empty() => {
            r.unit = 1.0;
            Some(Timed::Rising(lfo, rise, table))
        }
        Some(Timed::MappedLfo {
            lfo,
            rise,
            table: t,
            stepped,
        }) => {
            r.unit = 1.0;
            Some(Timed::MappedLfo {
                lfo,
                rise,
                table: matrix::centred(connection, t),
                stepped,
            })
        }
        Some(Timed::Lfo(lfo)) => {
            r.unit = 1.0;
            Some(Timed::Steps(lfo, table, 0.0))
        }
        Some(Timed::Blend(b)) => Some(Timed::Blend(blend::gain(b, r.ratio))),
        Some(Timed::Mapped(mut t)) => {
            t.table = matrix::centred(connection, t.table);
            Some(Timed::Mapped(t))
        }
        timed => timed,
    };
    Some(r)
}

/// Which copy of a modulator a group holds ([`Slots`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(super) enum Slot {
    Amp,
    Envelope,
    Lfo,
    Rise,
    MappedLfo,
    MappedRise,
}

/// `(group, modulator node, slot)` to the index of its copy in the group.
pub(super) type Slots = HashMap<(usize, NodeId, Slot), u8>;

/// The index of `item` in `items`: modulator `at`'s own copy, or any equal one.
pub(super) fn slot<T: PartialEq>(
    items: &mut Vec<T>,
    item: T,
    at: Option<(usize, NodeId)>,
    kind: Slot,
    slots: &mut Slots,
) -> u8 {
    let Some((group, node)) = at else {
        return index_of(items, item);
    };
    if let Some(&i) = slots.get(&(group, node, kind))
        && items.get(usize::from(i)) == Some(&item)
    {
        return i;
    }
    items.push(item);
    let i = u8::try_from(items.len() - 1).unwrap_or(u8::MAX);
    slots.insert((group, node, kind), i);
    i
}

fn push_rise_intensity(
    group: &mut ir::Group,
    rise: ir::Breakpoints,
    at: Option<(usize, NodeId)>,
    kind: Slot,
    of: ir::Source,
    slots: &mut Slots,
) {
    let source = ir::Source::Envelope(slot(&mut group.envelopes, rise, at, kind, slots));
    let route = ir::ModRoute::new(source, ir::ParamAddr::RouteIntensity { of }, 1.0);
    if !group.mods.iter().any(|m| m.route == route) {
        group.mods.push(ir::Mod {
            name: String::new(),
            slot: 0,
            target: 0,
            bypass: false,
            route,
        });
    }
}

/// Lowers `timed` (or `source`) into `group`, copying its modulators as needed.
pub(super) fn group_source(
    group: &mut ir::Group,
    source: ir::Source,
    timed: Option<Timed>,
    at: Option<(usize, NodeId)>,
    slots: &mut Slots,
) -> ir::Source {
    match timed {
        None => source,
        Some(Timed::Lfo(lfo)) => ir::Source::Lfo(slot(&mut group.lfos, lfo, at, Slot::Lfo, slots)),
        Some(Timed::Rising(lfo, rise, table)) => {
            let of = ir::Source::Lfo(slot(&mut group.lfos, lfo, at, Slot::Lfo, slots));
            push_rise_intensity(group, rise, at, Slot::Rise, of, slots);
            if table.is_empty() {
                of
            } else {
                ir::Source::Shaped(index_of(
                    &mut group.shapers,
                    ir::Transfer {
                        source: of,
                        table,
                        ..Default::default()
                    },
                ))
            }
        }
        Some(Timed::Envelope(e)) => {
            ir::Source::Envelope(slot(&mut group.envelopes, e, at, Slot::Envelope, slots))
        }
        Some(Timed::Steps(lfo, table, smooth_s)) => {
            let source = ir::Source::Lfo(slot(&mut group.lfos, lfo, at, Slot::Lfo, slots));
            ir::Source::Shaped(index_of(
                &mut group.shapers,
                ir::Transfer {
                    source,
                    table,
                    smooth_s,
                    stepped: false,
                },
            ))
        }
        Some(Timed::Mapped(t)) => ir::Source::Shaped(index_of(&mut group.shapers, t)),
        Some(Timed::Blend(b)) => blend::lower(group, b, at, slots),
        Some(Timed::MappedLfo {
            lfo,
            rise,
            table,
            stepped,
        }) => {
            let shared = lfo.clock == ir::Clock::Free && matches!(lfo.wave, ir::Wave::Random);
            let i = match (&rise, at) {
                _ if shared => slot(&mut group.lfos, lfo, at, Slot::Lfo, slots),
                (None, _) => slot(&mut group.lfos, lfo, at, Slot::Lfo, slots),
                (Some(_), Some(_)) => slot(&mut group.lfos, lfo, at, Slot::MappedLfo, slots),
                (Some(_), None) => {
                    group.lfos.push(lfo);
                    u8::try_from(group.lfos.len() - 1).unwrap_or(u8::MAX)
                }
            };
            let of = ir::Source::Lfo(i);
            if let Some(rise) = rise {
                push_rise_intensity(group, rise, at, Slot::MappedRise, of, slots);
            }
            ir::Source::Shaped(index_of(
                &mut group.shapers,
                ir::Transfer {
                    source: of,
                    table,
                    stepped,
                    ..Default::default()
                },
            ))
        }
    }
}

/// A bipolar `LFO` or `MultiLFO` with no delay or rise, as an LFO and its signed depth.
pub(super) fn lfo(node: Node) -> Option<(ir::Lfo, f32)> {
    let still = !flag(node, "DelayTime") && !flag(node, "RiseTime");
    (still && matrix::bipolar(node))
        .then(|| shape(node, false))
        .flatten()
}

/// [`lfo`], plus a delay/rise breakpoint envelope when `DelayTime` or `RiseTime` is set.
fn rising(node: Node) -> Option<(ir::Lfo, f32, Option<ir::Breakpoints>)> {
    matrix::bipolar(node).then_some(())?;
    let (mut lfo, depth) = shape(node, false)?;
    let seconds = |name| num(node, name, 0.0).ok().map(|t| t.clamp(0.0, 30.0) as f32);
    let (delay, rise) = (seconds("DelayTime")?, seconds("RiseTime")?);
    if delay == 0.0 && rise == 0.0 {
        return Some((lfo, depth, None));
    }
    if delay > 0.0 && lfo.clock == ir::Clock::Voice {
        let ir::Rate::Hz(hz) = lfo.rate else {
            return None;
        };
        lfo.phase = (lfo.phase - hz * delay).rem_euclid(1.0);
    }
    let bp = ir::Breakpoints {
        start: 0.0,
        points: vec![
            ir::Breakpoint {
                ms: delay * 1000.0,
                level: 0.0,
                curve: 0.0,
            },
            ir::Breakpoint {
                ms: rise * 1000.0,
                level: 1.0,
                curve: 0.0,
            },
        ],
        sustain: None,
        loop_from: None,
        stages: false,
    };
    Some((lfo, depth, Some(bp)))
}

/// [`lfo`] whatever its delay and rise.
pub(super) fn shape(node: Node, user: bool) -> Option<(ir::Lfo, f32)> {
    let result = shape_value(node, user);
    super::provenance::record("uvi.lfo_shape.v1", node, &user, &result);
    result
}

fn parse_clock(node: Node, default: f64) -> Option<ir::Clock> {
    match num(node, "Retrigger", default).ok()? {
        0.0 => Some(ir::Clock::Free),
        1.0 => Some(ir::Clock::Voice),
        _ => None,
    }
}

fn parse_rate(node: Node, freq: f32, scale: f32) -> ir::Rate {
    if flag(node, "SyncToHost") {
        ir::Rate::Beats(freq * scale)
    } else {
        ir::Rate::Hz(freq / scale)
    }
}

fn shape_value(node: Node, user: bool) -> Option<(ir::Lfo, f32)> {
    if flag(node, "Bypass") || flag(node, "ManualTrigger") {
        return None;
    }
    let wave = if node.has_tag_name("LFO") {
        match num(node, "WaveFormType", 0.0).ok()? {
            0.0 => ir::Wave::Sine,
            1.0 => ir::Wave::Square { width: 0.5 },
            2.0 => ir::Wave::Triangle,
            3.0 => ir::Wave::Ramp,
            4.0 => ir::Wave::Saw,
            6.0 => ir::Wave::Random,
            7.0 => ir::Wave::Chaos {
                attractor: ir::Attractor::Lorenz {
                    sigma: 10.0,
                    rho: 28.0,
                    beta: f32::from_bits(0x402a_9fbe),
                },
                step: 1.0,
                scale: f32::from_bits(0x3d51_2ec7),
            },
            8.0 => ir::Wave::Chaos {
                attractor: ir::Attractor::Rossler {
                    a: f32::from_bits(0x3e19_999a),
                    b: f32::from_bits(0x3e4c_cccd),
                    c: 10.0,
                },
                step: f32::from_bits(0x403a_3d71),
                scale: f32::from_bits(0x3d6b_ce85),
            },
            9.0 if user => ir::Wave::Saw,
            _ => return None,
        }
    } else if node.has_tag_name("MultiLFO") {
        multi(node)?
    } else if node.has_tag_name("ParametricLFO") {
        match num(node, "Shape", 0.0).ok()? as i32 {
            1 => ir::Wave::Triangle,
            2 => ir::Wave::Saw,
            3 => ir::Wave::Square {
                width: num(node, "PulseWidth", 0.5).ok()?.clamp(0.05, 0.95) as f32,
            },
            _ => ir::Wave::Sine,
        }
    } else {
        return None;
    };
    let clock = parse_clock(node, 1.0)?;
    let freq = num(node, "Freq", 0.5).ok()? as f32;
    if freq <= 0.0 || !freq.is_finite() {
        return None;
    }
    let half = if wave == ir::Wave::Random { 2.0 } else { 1.0 };
    let lfo = ir::Lfo {
        wave,
        rate: parse_rate(node, freq, half),
        phase: num(node, "Phase", 0.0).ok()?.rem_euclid(1.0) as f32,
        fade_ms: 0.0,
        clock,
    };
    Some((lfo, num(node, "Depth", 1.0).ok()?.clamp(0.0, 1.0) as f32))
}

/// A `MultiLFO`'s mix at phase `p`, with `NormalizeOutput` and `Invert` folded into weights.
fn multi(node: Node) -> Option<ir::Wave> {
    let d = |name| num(node, name, 0.0).ok().map(|v| v as f32);
    let (s, t, w, q, n) = (
        d("SineDepth")?,
        d("TriangleDepth")?,
        d("SawDepth")?,
        d("SquareDepth")?,
        d("NoiseDepth")?,
    );
    let width = num(node, "PulseWidth", 0.5).ok()?.clamp(0.0, 1.0) as f32;
    let peak = super::multi_peak::peak(s, t, w, q, width) + n.abs();
    if !peak.is_finite() {
        return None;
    }
    let scale = if flag(node, "NormalizeOutput") {
        peak.max(1.0)
    } else {
        1.0
    };
    let k = if flag(node, "Invert") { -1.0 } else { 1.0 } / scale;
    Some(if (s, t, w, q, n, k) == (1.0, 0.0, 0.0, 0.0, 0.0, 1.0) {
        ir::Wave::Sine
    } else {
        ir::Wave::Multi {
            weights: [-s * k, -w * k, -t * k, -q * k, n * k, 0.0],
            width,
            normalize: false,
        }
    })
}

fn env_breakpoints(
    node: Node,
    specs: &[(&str, f64, f32, &str)],
    sustain: Option<usize>,
) -> Option<ir::Breakpoints> {
    let points = specs
        .iter()
        .map(|&(time, default, level, curve_attr)| {
            Some(ir::Breakpoint {
                ms: (num(node, time, default).ok()?.clamp(0.0, 30.0) * 1000.0) as f32,
                level,
                curve: if curve_attr.is_empty() {
                    0.0
                } else {
                    curve(node, curve_attr)?
                },
            })
        })
        .collect::<Option<Vec<_>>>()?;
    Some(ir::Breakpoints {
        start: 0.0,
        points,
        sustain,
        loop_from: None,
        stages: false,
    })
}

fn multi_env(node: Node) -> Option<ir::Breakpoints> {
    if flag(node, "Bypass") {
        return None;
    }
    let speed = num(node, "Speed", 1.0).ok()?.clamp(0.05, 32.0) as f32;
    let depth = if node.has_tag_name("DataEnvelope") {
        num(node, "Depth", 1.0).ok()?.clamp(0.0, 1.0) as f32
    } else {
        1.0
    };
    let mut points = Vec::new();
    let mut point_sustain = None;
    for pt in node
        .children()
        .filter(|c| c.is_element() && (c.has_tag_name("Point") || c.has_tag_name("Breakpoint")))
    {
        let idx = points.len();
        if flag(pt, "Sustain") || flag(pt, "IsSustain") {
            point_sustain = Some(idx);
        }
        let ms =
            ((num(pt, "Time", num(pt, "X", 0.1).ok()?).ok()?.max(0.0) * 1000.0) as f32) / speed;
        let level = (num(pt, "Level", num(pt, "Y", 1.0).ok()?)
            .ok()?
            .clamp(0.0, 1.0) as f32)
            * depth;
        points.push(ir::Breakpoint {
            ms,
            level,
            curve: curve(pt, "Curve").unwrap_or(0.0),
        });
    }
    let loop_enabled = num(node, "LoopMode", 0.0).ok().is_some_and(|m| m != 0.0);
    if points.is_empty() {
        let mut bp = env_breakpoints(
            node,
            &[
                ("AttackTime", 0.01, 1.0, "AttackCurve"),
                ("DecayTime", 0.1, 0.0, "DecayCurve"),
            ],
            loop_enabled.then_some(1),
        )?;
        for p in &mut bp.points {
            p.ms /= speed;
            p.level *= depth;
        }
        if loop_enabled {
            bp.loop_from = Some(0);
        }
        return Some(bp);
    }
    let last = points.len() - 1;
    let node_sustain = node
        .attribute("SustainPoint")
        .or_else(|| node.attribute("SustainIndex"))
        .and_then(|s| s.trim().parse::<f64>().ok())
        .filter(|x| x.is_finite() && *x >= 0.0)
        .map(|x| (x.round() as usize).min(last));
    let (sustain, loop_from) = if loop_enabled {
        let loop_end = node
            .attribute("LoopEnd")
            .and_then(|s| s.trim().parse::<f64>().ok())
            .filter(|x| x.is_finite() && *x > 0.0)
            .map(|x| (x.round() as usize).min(last))
            .or(point_sustain)
            .or(node_sustain)
            .unwrap_or(last);
        let loop_start = num(node, "LoopStart", 0.0)
            .ok()
            .map_or(0, |x| x.max(0.0).round() as usize)
            .min(loop_end);
        (Some(loop_end), Some(loop_start))
    } else {
        (point_sustain.or(node_sustain), None)
    };
    Some(ir::Breakpoints {
        start: 0.0,
        points,
        sustain,
        loop_from,
        stages: false,
    })
}

/// An `AttackDecayEnv` as 2-stage breakpoints from 0: `Attack` -> 1, `DecayTime` -> 0
/// (zero hold stage; official UVI 4.0.9 attrs `Attack`, `Bypass`, `DecayTime`).
pub(super) fn attack_decay(node: Node) -> Option<ir::Breakpoints> {
    (!flag(node, "Bypass"))
        .then(|| {
            env_breakpoints(
                node,
                &[("Attack", 0.0, 1.0, ""), ("DecayTime", 0.1, 0.0, "")],
                None,
            )
        })
        .flatten()
}

/// An `AHD` as breakpoints from 0: attack, hold, decay.
pub(super) fn ahd(node: Node) -> Option<ir::Breakpoints> {
    let result = (!flag(node, "Bypass") && !flag(node, "VelocityAmount"))
        .then(|| {
            env_breakpoints(
                node,
                &[
                    ("AttackTime", 0.0, 1.0, "AttackCurve"),
                    ("HoldTime", 1.0, 1.0, ""),
                    ("DecayTime", 0.1, 0.0, "DecayCurve"),
                ],
                None,
            )
        })
        .flatten();
    super::provenance::record("uvi.ahd_envelope.v1", node, &(), &result);
    result
}

/// A `DAHDSR` or `AnalogADSR` as a modulation source.
fn dahdsr(node: Node) -> Option<ir::Breakpoints> {
    if flag(node, "Bypass") || flag(node, "VelocityAmount") || flag(node, "VelocitySens") {
        return None;
    }
    let sustain = num(node, "SustainLevel", 1.0).ok()?.clamp(0.0, 1.0) as f32;
    let mut bp = env_breakpoints(
        node,
        &[
            ("DelayTime", 0.0, 0.0, ""),
            ("AttackTime", 0.0, 1.0, "AttackCurve"),
            ("HoldTime", 0.0, 1.0, ""),
            ("DecayTime", 0.0, sustain, "DecayCurve"),
            ("ReleaseTime", 0.0, 0.0, "ReleaseCurve"),
        ],
        Some(3),
    )?;
    if node.has_tag_name("AnalogADSR") {
        let punch = num(node, "Punch", 0.0).ok()?.clamp(0.0, 1.0) as f32;
        if punch > 0.0 {
            if let Some(p) = bp.points.get_mut(1) {
                p.curve = -4.0 * punch;
            }
            if let Some(p) = bp.points.get_mut(3) {
                p.curve = -4.0 * punch;
            }
        }
    }
    Some(bp)
}

/// An envelope segment's curve attribute `name` as the IR's shape `k`.
pub(super) fn curve(node: Node, name: &str) -> Option<f32> {
    Some(ENVELOPE_CURVE.eval_unclamped_f64(num(node, name, 0.0).ok()?) as f32)
}

/// Table entries per step: a step's edge ramps over 1/16 of it.
const ENTRIES_PER_STEP: usize = 16;

/// A `StepEnvelope` as a saw LFO read through a held or linearly interpolated step table
/// plus one-pole smooth tau.
pub(super) fn steps(node: Node) -> Option<(ir::Lfo, Vec<f32>, f32)> {
    if flag(node, "Bypass") {
        return None;
    }
    let interp = flag(node, "InterpolationMode");
    let levels: Vec<f32> = node
        .attribute("Levels")?
        .split_whitespace()
        .map(|l| {
            l.replace(',', ".")
                .parse::<f32>()
                .ok()
                .filter(|v| v.is_finite())
        })
        .collect::<Option<_>>()?;
    let n = levels.len();
    let freq = num(node, "Freq", 0.25).ok()? as f32;
    if n == 0 || num(node, "NumSteps", 16.0).ok()? != n as f64 || freq <= 0.0 {
        return None;
    }
    let clock = parse_clock(node, 0.0)?;
    let smooth = num(node, "Smooth", 0.0)
        .ok()
        .map_or(0.0, |v| v.max(0.0) as f32);
    let tau = smooth / 3f32.ln();
    let depth = num(node, "Depth", 1.0).ok()?.clamp(0.0, 1.0) as f32;
    let last = ENTRIES_PER_STEP * n;
    let table = (0..=last)
        .map(|j| {
            let pos = (last - j) % last;
            let step = pos / ENTRIES_PER_STEP;
            let a = levels.get(step).copied().unwrap_or(0.0);
            let val = if interp {
                let b = levels.get((step + 1) % n).copied().unwrap_or(a);
                let frac = (pos % ENTRIES_PER_STEP) as f32 / ENTRIES_PER_STEP as f32;
                a + (b - a) * frac
            } else {
                a
            };
            val * depth
        })
        .collect();
    let lfo = ir::Lfo {
        wave: ir::Wave::Saw,
        rate: parse_rate(node, freq, n as f32),
        phase: 0.0,
        fade_ms: 0.0,
        clock,
    };
    Some((lfo, table, tau))
}

/// A live connection from a script modulation to the gain or pitch of an owner element.
pub(super) fn script_route<'a, 'input>(
    program: Node<'a, 'input>,
    connection: Node<'a, 'input>,
) -> Option<(Node<'a, 'input>, Node<'a, 'input>)> {
    if !connection.has_tag_name("SignalConnection")
        || flag(connection, "Bypass")
        || flag(connection, "Inverted")
    {
        return None;
    }
    let owners: &[&str] = match connection.attribute("Destination")? {
        "Gain" => &["Layer", "Keygroup", "Program"],
        "Pitch" => &["Layer", "Keygroup", "Program", "SamplePlayer"],
        _ => return None,
    };
    let owner = connection.parent()?.parent()?;
    let source = source_node(program, connection)?;
    (owners.iter().any(|tag| owner.has_tag_name(*tag))
        && source.has_tag_name("ScriptEventModulation")
        && !flag(source, "Bypass"))
    .then_some((owner, source))
}
