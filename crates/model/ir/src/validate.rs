//! Structural validation of an [`Instrument`]: checks index bounds, loop and
//! zone ranges and bus send cycles without mutating the IR.

use crate::{
    CrossfadeControl, Diagnostic, Generator, GraphNodeKind, Impact, Instrument, ModRoute,
    ParamAddr, RelayOn, RrScope, Source, StartRule,
};

macro_rules! check {
    ($out:expr, $cond:expr, $feature:expr, $($arg:tt)+) => {
        $out.extend(($cond).then(|| Diagnostic {
            impact: Impact::Broken,
            feature: $feature.into(),
            detail: format!($($arg)+),
        }))
    };
}

/// Validates structural invariants of `instrument`, returning a diagnostic for
/// every violation found. A well-formed instrument yields an empty vector.
#[must_use]
pub fn validate(instrument: &Instrument) -> Vec<Diagnostic> {
    let mut out = Vec::new();
    let sample_count = instrument.samples.len();
    let bus_count = instrument.buses.len();
    let vg_count = instrument.voice_groups.len();

    for (gi, g) in instrument.groups.iter().enumerate() {
        check!(
            out,
            bus_count > 0 && g.bus >= bus_count,
            "ir.group.bus_out_of_bounds",
            "group {gi} references bus {} (buses: {bus_count})",
            g.bus
        );
        if let Some(vg) = g.voice_group {
            check!(
                out,
                vg >= vg_count,
                "ir.group.voice_group_out_of_bounds",
                "group {gi} references voice_group {vg} (voice_groups: {vg_count})"
            );
        }
        for &vg in &g.off_by {
            check!(
                out,
                vg >= vg_count,
                "ir.group.off_by_out_of_bounds",
                "group {gi} references off_by {vg} (voice_groups: {vg_count})"
            );
        }
        match g.generator.as_ref() {
            Some(Generator::Pcm {
                sample, start, end, ..
            }) => {
                check!(
                    out,
                    *sample >= sample_count,
                    "ir.generator.sample_out_of_bounds",
                    "group {gi} PCM generator references sample {sample} (samples: {sample_count})"
                );
                check!(
                    out,
                    *end > 0 && *start > *end,
                    "ir.generator.invalid_bounds",
                    "group {gi} PCM generator has start {start} > end {end}"
                );
            }
            Some(Generator::Oscillator {
                tune_semitones,
                phase,
                ..
            }) => {
                check!(
                    out,
                    !tune_semitones.is_finite() || !phase.is_finite(),
                    "ir.generator.non_finite_param",
                    "group {gi} oscillator generator has non-finite tune ({tune_semitones}) or phase ({phase})"
                );
            }
            Some(Generator::Granular {
                sample,
                grain_ms,
                density,
                position,
                pitch_semitones,
                spread,
            }) => {
                check!(
                    out,
                    *sample >= sample_count,
                    "ir.generator.sample_out_of_bounds",
                    "group {gi} granular generator references sample {sample} (samples: {sample_count})"
                );
                let valid = [*grain_ms, *density, *position, *pitch_semitones, *spread]
                    .into_iter()
                    .all(f32::is_finite)
                    && *grain_ms > 0.0
                    && *density > 0.0;
                check!(
                    out,
                    !valid,
                    "ir.generator.invalid_granular",
                    "group {gi} granular generator has invalid parameters (grain_ms={grain_ms}, density={density})"
                );
            }
            Some(Generator::Wavetable(_)) | None => {}
            Some(
                g_spec @ (Generator::Additive { .. }
                | Generator::UnisonSaw { .. }
                | Generator::Wavefolder { .. }
                | Generator::PhaseDistortion { .. }
                | Generator::Fm3Op { .. }
                | Generator::FormantPulse { .. }
                | Generator::PluckedString { .. }
                | Generator::BowedModal { .. }
                | Generator::HarmonicResonator { .. }
                | Generator::AdaptiveStretch { .. }
                | Generator::SpectralScrub { .. }
                | Generator::DualTexture { .. }),
            ) => {
                if let Some(sample) = g_spec.sample_index() {
                    check!(
                        out,
                        sample >= sample_count,
                        "ir.generator.sample_out_of_bounds",
                        "group {gi} synth generator references sample {sample} (samples: {sample_count})"
                    );
                }
                check!(
                    out,
                    !g_spec.all_params_finite(),
                    "ir.generator.non_finite_param",
                    "group {gi} synth generator has non-finite parameter"
                );
            }
        }

        let is_oscillator = g
            .generator
            .as_ref()
            .is_some_and(Generator::is_synth_without_sample);
        for (zi, z) in g.zones.iter().enumerate() {
            check!(
                out,
                !is_oscillator && z.sample >= sample_count,
                "ir.zone.sample_out_of_bounds",
                "group {gi} zone {zi} (id {}) references sample {} (samples: {sample_count})",
                z.id,
                z.sample
            );
            check!(
                out,
                z.end > 0 && z.start > z.end,
                "ir.zone.invalid_bounds",
                "group {gi} zone {zi} (id {}) has start {} > end {}",
                z.id,
                z.start,
                z.end
            );
            for (li, l) in z.loops.iter().enumerate() {
                check!(
                    out,
                    l.start > l.end,
                    "ir.loop.invalid_bounds",
                    "group {gi} zone {zi} (id {}) loop {li} has start {} > end {}",
                    z.id,
                    l.start,
                    l.end
                );
            }
            for (xi, xf) in z.crossfades.iter().enumerate() {
                if let CrossfadeControl::Cc(cc) = xf.control {
                    check!(
                        out,
                        cc > 127,
                        "ir.zone.cc_out_of_bounds",
                        "group {gi} zone {zi} (id {}) crossfade {xi} references cc {cc} (> 127)",
                        z.id
                    );
                }
                let inverted = xf.fade_in.is_some_and(|(lo, hi)| lo > hi)
                    || xf.fade_out.is_some_and(|(lo, hi)| lo > hi);
                check!(
                    out,
                    inverted,
                    "ir.zone.invalid_crossfade",
                    "group {gi} zone {zi} (id {}) crossfade {xi} has inverted bounds",
                    z.id
                );
            }
        }
        for (ri, (_, rule)) in g.start.iter().enumerate() {
            if let StartRule::Random { lo, hi } = rule {
                check!(
                    out,
                    lo > hi || *hi > 10_000,
                    "ir.start.invalid_random_range",
                    "group {gi} start rule {ri} has invalid random range [{lo}, {hi})"
                );
            }
            if let StartRule::Recent { group, .. } = rule {
                check!(
                    out,
                    *group >= instrument.groups.len(),
                    "ir.start.unknown_group",
                    "group {gi} start rule {ri} names group {group}, which does not exist"
                );
            }
            if let StartRule::RoundRobin {
                scope: RrScope::Group,
                position,
                ..
            } = rule
                && *position > 0
                && !g.zones.is_empty()
                && g.zones.iter().all(|z| z.slot == 0)
            {
                out.push(Diagnostic {
                    impact: Impact::Audible,
                    feature: "ir.start.group_rr_zero_slots".into(),
                    detail: format!(
                        "group {gi} start rule {ri} declares RrScope::Group at position {position}, \
                         but all {} zone(s) have slot == 0 (ZoneRules::apply overwrites position \
                         to 0 so all RR cycles fire simultaneously; use RrScope::Key for per-group \
                         RR or assign distinct zone slots)",
                        g.zones.len()
                    ),
                });
            }
        }
        for (ri, r) in g.relays.iter().enumerate() {
            if let RelayOn::Cc {
                cc,
                low,
                high,
                group,
                ..
            } = r.on
            {
                check!(
                    out,
                    cc > 127,
                    "ir.relay.cc_out_of_bounds",
                    "group {gi} relay {ri} references cc {cc} (> 127)"
                );
                check!(
                    out,
                    low > high || high > 127,
                    "ir.relay.invalid_cc_range",
                    "group {gi} relay {ri} has invalid cc range {low}..={high}"
                );
                if let Some(target_g) = group {
                    check!(
                        out,
                        target_g as usize >= instrument.groups.len(),
                        "ir.relay.group_out_of_bounds",
                        "group {gi} relay {ri} targets group {target_g} (groups: {})",
                        instrument.groups.len()
                    );
                }
            }
        }

        let limits = SourceLimits {
            lfos: g.lfos.len(),
            envelopes: g.envelopes.len(),
            shapers: g.shapers.len(),
            blends: g.blends.len(),
            followers: g.followers.len(),
        };
        for (li, lfo) in g.lfos.iter().enumerate() {
            check_lfo_wave(&lfo.wave, &format!("group {gi} lfo {li}"), &mut out);
        }
        for (mi, m) in g.mods.iter().enumerate() {
            check_route(
                &m.route,
                limits,
                g.zones.len(),
                &format!("group {gi} mod {mi}"),
                &mut out,
            );
        }
        for (si, s) in g.shapers.iter().enumerate() {
            check_source(
                s.source,
                limits,
                &format!("group {gi} shaper {si}"),
                &mut out,
            );
        }
        for (bi, b) in g.blends.iter().enumerate() {
            for (ti, t) in b.terms.iter().enumerate() {
                check_source(
                    t.input.source,
                    limits,
                    &format!("group {gi} blend {bi} term {ti}"),
                    &mut out,
                );
                for (fi, f) in t.factors.iter().enumerate() {
                    check_source(
                        f.input.source,
                        limits,
                        &format!("group {gi} blend {bi} term {ti} factor {fi}"),
                        &mut out,
                    );
                }
            }
        }
    }

    for (bi, bus) in instrument.buses.iter().enumerate() {
        for (si, send) in bus.sends.iter().enumerate() {
            check!(
                out,
                send.bus >= bus_count,
                "ir.bus.send_out_of_bounds",
                "bus {bi} send {si} references bus {} (buses: {bus_count})",
                send.bus
            );
        }
        let limits = SourceLimits::lfos_and_blends(bus.lfos.len(), bus.blends.len());
        for (li, lfo) in bus.lfos.iter().enumerate() {
            check_lfo_wave(&lfo.wave, &format!("bus {bi} lfo {li}"), &mut out);
        }
        for (mi, kind) in bus.mods.iter().enumerate() {
            check_route(kind, limits, 0, &format!("bus {bi} mod {mi}"), &mut out);
        }
    }
    detect_bus_cycles(instrument, &mut out);

    for (ii, imp) in instrument.impulses.iter().enumerate() {
        check!(
            out,
            imp.sample >= sample_count,
            "ir.impulse.sample_out_of_bounds",
            "impulse {ii} references sample {} (samples: {sample_count})",
            imp.sample
        );
    }

    let knob_limits =
        SourceLimits::lfos_and_blends(instrument.knob_lfos.len(), instrument.knob_blends.len());
    for (li, lfo) in instrument.knob_lfos.iter().enumerate() {
        check_lfo_wave(&lfo.wave, &format!("knob_lfo {li}"), &mut out);
    }
    for (ki, km) in instrument.knob_mods.iter().enumerate() {
        check_source(km.source, knob_limits, &format!("knob_mod {ki}"), &mut out);
    }

    if let Some(graph) = &instrument.graph {
        out.extend(graph.validate());
        let has_legacy = instrument.inserts.iter().any(Option::is_some)
            || instrument.sends.iter().any(Option::is_some)
            || instrument.main.iter().any(Option::is_some);
        check!(
            out,
            has_legacy,
            "ir.graph.conflicts_with_legacy_racks",
            "instrument defines both an audio graph and legacy insert/send/main racks"
        );
        let group_count = instrument.groups.len();
        for (ni, node) in graph.nodes.iter().enumerate() {
            if let GraphNodeKind::GroupInput { group } = node.kind {
                check!(
                    out,
                    usize::from(group) >= group_count,
                    "ir.graph.group_out_of_bounds",
                    "graph node {ni} references group {group} (groups: {group_count})"
                );
            }
        }
    }

    out
}

#[derive(Clone, Copy, Default)]
struct SourceLimits {
    lfos: usize,
    envelopes: usize,
    shapers: usize,
    blends: usize,
    followers: usize,
}

impl SourceLimits {
    const fn lfos_and_blends(lfos: usize, blends: usize) -> Self {
        Self {
            lfos,
            envelopes: 0,
            shapers: 0,
            blends,
            followers: 0,
        }
    }
}

fn check_source(source: Source, limits: SourceLimits, where_: &str, out: &mut Vec<Diagnostic>) {
    let spec = match source {
        Source::Lfo(n) => ("ir.mod.lfo_out_of_bounds", "LFO", "lfos", n, limits.lfos),
        Source::Envelope(n) => (
            "ir.mod.envelope_out_of_bounds",
            "envelope",
            "envelopes",
            n,
            limits.envelopes,
        ),
        Source::Shaped(n) => (
            "ir.mod.shaper_out_of_bounds",
            "shaper",
            "shapers",
            n,
            limits.shapers,
        ),
        Source::Blend(n) => (
            "ir.mod.blend_out_of_bounds",
            "blend",
            "blends",
            n,
            limits.blends,
        ),
        Source::EnvelopeFollower(n) => (
            "ir.mod.follower_out_of_bounds",
            "envelope follower",
            "followers",
            n,
            limits.followers,
        ),
        _ => return,
    };
    let (feature, noun, plural, idx, limit) = spec;
    check!(
        out,
        usize::from(idx) >= limit,
        feature,
        "{where_} references {noun} {idx} ({plural}: {limit})"
    );
}

fn check_lfo_wave(wave: &crate::Wave, where_: &str, out: &mut Vec<Diagnostic>) {
    let crate::Wave::Curve(curve) = wave else {
        return;
    };
    let count = usize::from(curve.len);
    check!(
        out,
        !(2..=crate::MAX_MSEG_KNOTS).contains(&count),
        "ir.lfo.curve_knot_count",
        "{where_} curve has {count} knots (must be 2..={})",
        crate::MAX_MSEG_KNOTS
    );
    let active = curve.as_slice();
    let mut prev_x: Option<f32> = None;
    for (ki, k) in active.iter().enumerate() {
        let valid_coords = k.x.is_finite()
            && k.y.is_finite()
            && k.tension.is_finite()
            && (0.0..=1.0).contains(&k.x)
            && (-1.0..=1.0).contains(&k.y)
            && (-1.0..=1.0).contains(&k.tension);
        check!(
            out,
            !valid_coords,
            "ir.lfo.curve_knot_range",
            "{where_} curve knot {ki} out of range (x={}, y={}, tension={})",
            k.x,
            k.y,
            k.tension
        );
        if let Some(px) = prev_x
            && px.is_finite()
            && k.x.is_finite()
        {
            check!(
                out,
                k.x < px,
                "ir.lfo.curve_non_monotonic",
                "{where_} curve knot {ki} x={} < previous x={px}",
                k.x
            );
        }
        prev_x = Some(k.x);
    }
}

fn check_route(
    route: &ModRoute,
    limits: SourceLimits,
    zones: usize,
    where_: &str,
    out: &mut Vec<Diagnostic>,
) {
    let Some(source) = route.driver() else {
        return;
    };
    check_source(source, limits, where_, out);
    if let ParamAddr::RouteIntensity { of } = route.target {
        check_source(of, limits, where_, out);
    }
    let spec = match route.target {
        ParamAddr::EnvelopeStage {
            envelope: Some(e), ..
        } => (
            "ir.mod.envelope_out_of_bounds",
            "envelope",
            "envelopes",
            usize::from(e),
            limits.envelopes,
        ),
        ParamAddr::LfoParam { lfo, .. } => (
            "ir.mod.lfo_out_of_bounds",
            "LFO",
            "lfos",
            usize::from(lfo),
            limits.lfos,
        ),
        ParamAddr::ZoneMix { zone, .. } => (
            "ir.mod.zone_out_of_bounds",
            "zone",
            "zones",
            usize::from(zone),
            zones,
        ),
        _ => return,
    };
    let (feature, noun, plural, idx, limit) = spec;
    check!(
        out,
        idx >= limit,
        feature,
        "{where_} targets {noun} {idx} ({plural}: {limit})"
    );
}

fn detect_bus_cycles(instrument: &Instrument, out: &mut Vec<Diagnostic>) {
    #[derive(Clone, Copy, PartialEq, Eq)]
    enum Color {
        White,
        Gray,
        Black,
    }

    let mut color = vec![Color::White; instrument.buses.len()];
    // Iterative 3-color DFS avoids deep recursion on long bus chains.
    for start in 0..color.len() {
        if color.get(start) != Some(&Color::White) {
            continue;
        }
        let mut stack = vec![(start, 0usize)];
        if let Some(c) = color.get_mut(start) {
            *c = Color::Gray;
        }
        while let Some((u, next_edge)) = stack.last_mut() {
            let u = *u;
            let Some(bus) = instrument.buses.get(u) else {
                stack.pop();
                continue;
            };
            if let Some(send) = bus.sends.get(*next_edge) {
                let v = send.bus;
                *next_edge += 1;
                match color.get_mut(v) {
                    Some(c @ Color::White) => {
                        *c = Color::Gray;
                        stack.push((v, 0));
                    }
                    Some(Color::Gray) => check!(
                        out,
                        true,
                        "ir.bus.send_cycle",
                        "bus send cycle detected on edge {u} -> {v}"
                    ),
                    _ => {}
                }
            } else {
                if let Some(c) = color.get_mut(u) {
                    *c = Color::Black;
                }
                stack.pop();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::*;
    use crate::{
        Blend, Breakpoints, Bus, BusSend, Clock, Curve, Group, Lfo, Loop, Mod, ParamAddr, Rate,
        RouteLaw, Sample, Transfer, Wave, Zone,
    };

    fn sample() -> Sample {
        Sample {
            name: "s".into(),
            file: PathBuf::from("s.wav"),
            offset: 0,
            len: None,
            channels: 2,
            frames: 1000,
            rate: 48_000,
            keystream: None,
            raw: None,
        }
    }

    fn zone(sample: usize) -> Zone {
        Zone {
            id: 0,
            sample,
            keys: 0..=127,
            velocities: 1..=127,
            velocity_fade: (0, 0),
            key_fade: (0, 0),
            crossfades: Vec::new(),
            root: 60,
            tune: 0.0,
            volume_db: 0.0,
            pan: 0.0,
            start: 0,
            end: 1000,
            start_mod: 0,
            loops: Vec::new(),
            one_shot: false,
            reverse: false,
            mix: Vec::new(),
            slot: 0,
            envelopes: Vec::new(),
        }
    }

    fn lfo() -> Lfo {
        Lfo {
            wave: Wave::Sine,
            rate: Rate::Hz(1.0),
            phase: 0.0,
            fade_ms: 0.0,
            clock: Clock::Voice,
        }
    }

    fn env() -> Breakpoints {
        Breakpoints {
            start: 0.0,
            points: Vec::new(),
            sustain: None,
            loop_from: None,
            stages: false,
        }
    }

    fn vol_mod(source: Source) -> Mod {
        Mod {
            name: String::new(),
            slot: 0,
            target: 0,
            bypass: false,
            route: ModRoute::new(source, ParamAddr::Volume, 1.0)
                .law(RouteLaw::Gain(Curve::Decibels(24.0))),
        }
    }

    #[test]
    fn valid_instrument_has_no_diagnostics() {
        let mut bus0 = Bus::new("Main");
        bus0.sends.push(BusSend {
            bus: 1,
            level: 0.5,
            post_fader: true,
            ..BusSend::DEFAULT
        });
        let bus1 = Bus::new("Aux");
        let mut z = zone(0);
        z.loops.push(Loop {
            start: 100,
            end: 500,
            ..Loop::default()
        });
        let inst = Instrument {
            samples: vec![sample()],
            buses: vec![bus0, bus1],
            groups: vec![Group {
                bus: 0,
                zones: vec![z],
                lfos: vec![lfo()],
                envelopes: vec![env()],
                shapers: vec![Transfer {
                    source: Source::Lfo(0),
                    ..Transfer::default()
                }],
                blends: vec![Blend {
                    base: 0.0,
                    terms: Vec::new(),
                }],
                mods: vec![
                    vol_mod(Source::Lfo(0)),
                    vol_mod(Source::Envelope(0)),
                    vol_mod(Source::Shaped(0)),
                    vol_mod(Source::Blend(0)),
                ],
                ..Group::DEFAULT
            }],
            ..Instrument::DEFAULT
        };
        assert!(validate(&inst).is_empty());
    }

    #[test]
    fn reports_zone_sample_out_of_bounds() {
        let inst = Instrument {
            samples: vec![sample()],
            groups: vec![Group {
                zones: vec![zone(1)],
                ..Group::DEFAULT
            }],
            ..Instrument::DEFAULT
        };
        let diags = validate(&inst);
        assert_eq!(diags.len(), 1);
        assert_eq!(diags[0].feature, "ir.zone.sample_out_of_bounds");
    }

    #[test]
    fn reports_invalid_zone_and_loop_bounds() {
        let mut z = zone(0);
        z.start = 500;
        z.end = 200;
        z.loops.push(Loop {
            start: 300,
            end: 100,
            ..Loop::default()
        });
        let inst = Instrument {
            samples: vec![sample()],
            groups: vec![Group {
                zones: vec![z],
                ..Group::DEFAULT
            }],
            ..Instrument::DEFAULT
        };
        let features: Vec<_> = validate(&inst).into_iter().map(|d| d.feature).collect();
        assert_eq!(
            features,
            ["ir.zone.invalid_bounds", "ir.loop.invalid_bounds"]
        );

        // `end == 0` means whole sample / unset and is allowed.
        let mut open_end = zone(0);
        open_end.start = 100;
        open_end.end = 0;
        let inst_open = Instrument {
            samples: vec![sample()],
            groups: vec![Group {
                zones: vec![open_end],
                ..Group::DEFAULT
            }],
            ..Instrument::DEFAULT
        };
        assert!(validate(&inst_open).is_empty());
    }

    #[test]
    fn reports_group_bus_out_of_bounds_only_when_buses_non_empty() {
        let no_buses = Instrument {
            groups: vec![Group {
                bus: 0,
                ..Group::DEFAULT
            }],
            ..Instrument::DEFAULT
        };
        assert!(validate(&no_buses).is_empty());

        let with_buses = Instrument {
            buses: vec![Bus::new("Main")],
            groups: vec![Group {
                bus: 2,
                ..Group::DEFAULT
            }],
            ..Instrument::DEFAULT
        };
        let diags = validate(&with_buses);
        assert_eq!(diags.len(), 1);
        assert_eq!(diags[0].feature, "ir.group.bus_out_of_bounds");
    }

    #[test]
    fn reports_bus_send_out_of_bounds_and_cycles() {
        let mut a = Bus::new("A");
        a.sends.push(BusSend {
            bus: 1,
            level: 1.0,
            post_fader: true,
            ..BusSend::DEFAULT
        });
        a.sends.push(BusSend {
            bus: 9,
            level: 1.0,
            post_fader: true,
            ..BusSend::DEFAULT
        });
        let mut b = Bus::new("B");
        b.sends.push(BusSend {
            bus: 0,
            level: 1.0,
            post_fader: true,
            ..BusSend::DEFAULT
        });
        let inst = Instrument {
            buses: vec![a, b],
            ..Instrument::DEFAULT
        };
        let features: Vec<_> = validate(&inst).into_iter().map(|d| d.feature).collect();
        assert_eq!(features, ["ir.bus.send_out_of_bounds", "ir.bus.send_cycle"]);
    }

    #[test]
    fn reports_self_loop_bus_cycle() {
        let mut a = Bus::new("A");
        a.sends.push(BusSend {
            bus: 0,
            level: 1.0,
            post_fader: true,
            ..BusSend::DEFAULT
        });
        let inst = Instrument {
            buses: vec![a],
            ..Instrument::DEFAULT
        };
        let features: Vec<_> = validate(&inst).into_iter().map(|d| d.feature).collect();
        assert_eq!(features, ["ir.bus.send_cycle"]);
    }

    #[test]
    fn reports_mod_source_out_of_bounds_but_not_many_timed_modulators() {
        let inst = Instrument {
            groups: vec![Group {
                lfos: vec![lfo(); 9],
                envelopes: vec![env(); 9],
                mods: vec![
                    vol_mod(Source::Lfo(9)),
                    vol_mod(Source::Envelope(9)),
                    vol_mod(Source::Shaped(0)),
                    vol_mod(Source::Blend(0)),
                ],
                ..Group::DEFAULT
            }],
            ..Instrument::DEFAULT
        };
        let features: Vec<_> = validate(&inst).into_iter().map(|d| d.feature).collect();
        assert_eq!(
            features,
            [
                "ir.mod.lfo_out_of_bounds",
                "ir.mod.envelope_out_of_bounds",
                "ir.mod.shaper_out_of_bounds",
                "ir.mod.blend_out_of_bounds",
            ]
        );
    }

    #[test]
    fn validates_phase3_generators_and_audio_graph() {
        // Valid oscillator group needs no samples in `instrument.samples`.
        let mut graph = crate::AudioGraph::default();
        let g0 = graph.push_node(GraphNodeKind::GroupInput { group: 0 });
        let out = graph.push_node(GraphNodeKind::Output {
            bus_index: 0,
            layout: crate::ChannelLayout::Stereo,
        });
        graph.connect(g0, out, 1.0, true);
        let valid_osc = Instrument {
            groups: vec![Group {
                generator: Some(Generator::Oscillator {
                    wave: Wave::Saw,
                    tune_semitones: 0.0,
                    phase: 0.0,
                }),
                zones: vec![zone(0)],
                ..Group::DEFAULT
            }],
            graph: Some(graph),
            ..Instrument::DEFAULT
        };
        assert!(validate(&valid_osc).is_empty());

        // Invalid generator parameters & out-of-bounds graph group input.
        let mut bad_graph = crate::AudioGraph::default();
        let bad_in = bad_graph.push_node(GraphNodeKind::GroupInput { group: 5 });
        let bad_out = bad_graph.push_node(GraphNodeKind::Output {
            bus_index: 0,
            layout: crate::ChannelLayout::Stereo,
        });
        bad_graph.connect(bad_in, bad_out, f32::NAN, true);
        let bad_inst = Instrument {
            groups: vec![
                Group {
                    generator: Some(Generator::Oscillator {
                        wave: Wave::Sine,
                        tune_semitones: f32::INFINITY,
                        phase: 0.0,
                    }),
                    ..Group::DEFAULT
                },
                Group {
                    generator: Some(Generator::Granular {
                        sample: 2,
                        grain_ms: 0.0,
                        density: -1.0,
                        position: 0.0,
                        pitch_semitones: 0.0,
                        spread: 0.0,
                    }),
                    ..Group::DEFAULT
                },
            ],
            graph: Some(bad_graph),
            ..Instrument::DEFAULT
        };
        let features: Vec<_> = validate(&bad_inst).into_iter().map(|d| d.feature).collect();
        assert_eq!(
            features,
            [
                "ir.generator.non_finite_param",
                "ir.generator.sample_out_of_bounds",
                "ir.generator.invalid_granular",
                "ir.graph.non_finite_gain",
                "ir.graph.group_out_of_bounds",
            ]
        );

        // Defining legacy insert/send/main racks alongside an explicit graph is flagged.
        let mut conflict = valid_osc;
        conflict.inserts.push(Some(crate::Effect {
            kind: crate::EffectKind::Gain(0.5),
            bypass: false,
            output: 1.0,
            dry: 0.0,
        }));
        let conflict_features: Vec<_> =
            validate(&conflict).into_iter().map(|d| d.feature).collect();
        assert_eq!(conflict_features, ["ir.graph.conflicts_with_legacy_racks"]);
    }

    #[test]
    fn warns_on_group_scope_round_robin_with_nonzero_position_and_all_zero_slots() {
        let rr = |scope: RrScope, position: u8| {
            (
                crate::Join::And,
                StartRule::RoundRobin {
                    scope,
                    position,
                    length: 4,
                    random: false,
                    no_repeat: false,
                    release_redraws: false,
                },
            )
        };

        // Footgun: RrScope::Group with position > 0 while all zones have slot == 0.
        let bad = Instrument {
            samples: vec![sample()],
            groups: vec![Group {
                start: vec![rr(RrScope::Group, 1)],
                zones: vec![zone(0)],
                ..Group::DEFAULT
            }],
            ..Instrument::DEFAULT
        };
        let diags = validate(&bad);
        assert_eq!(diags.len(), 1, "expected 1 warning, got {diags:?}");
        assert_eq!(
            diags.first().map(|d| (d.impact, d.feature.as_str())),
            Some((Impact::Audible, "ir.start.group_rr_zero_slots"))
        );

        // Safe: RrScope::Key preserves explicit position across separate groups.
        let key_scoped = Instrument {
            samples: vec![sample()],
            groups: vec![Group {
                start: vec![rr(RrScope::Key, 1)],
                zones: vec![zone(0)],
                ..Group::DEFAULT
            }],
            ..Instrument::DEFAULT
        };
        assert!(validate(&key_scoped).is_empty());

        // Safe: RrScope::Group with position == 0 (first slot) or non-zero zone slots.
        let mut slotted_zone = zone(0);
        slotted_zone.slot = 1;
        let with_slots = Instrument {
            samples: vec![sample()],
            groups: vec![
                Group {
                    start: vec![rr(RrScope::Group, 0)],
                    zones: vec![zone(0)],
                    ..Group::DEFAULT
                },
                Group {
                    start: vec![rr(RrScope::Group, 1)],
                    zones: vec![zone(0), slotted_zone],
                    ..Group::DEFAULT
                },
            ],
            ..Instrument::DEFAULT
        };
        assert!(validate(&with_slots).is_empty());
    }

    #[test]
    fn validates_mseg_curve_lfo_invariants() {
        use crate::{MAX_MSEG_KNOTS, MsegCurve, MsegKnot, MsegMode};

        let mut valid_lfo = lfo();
        valid_lfo.wave = Wave::Curve(MsegCurve::pluck());
        let ok = Instrument {
            samples: vec![sample()],
            groups: vec![Group {
                lfos: vec![valid_lfo],
                zones: vec![zone(0)],
                ..Group::DEFAULT
            }],
            ..Instrument::DEFAULT
        };
        assert!(validate(&ok).is_empty());

        // Too few knots (len = 1)
        let mut short_curve = MsegCurve::sine();
        short_curve.len = 1;
        let mut bad_short = lfo();
        bad_short.wave = Wave::Curve(short_curve);
        let diags = validate(&Instrument {
            samples: vec![sample()],
            groups: vec![Group {
                lfos: vec![bad_short],
                zones: vec![zone(0)],
                ..Group::DEFAULT
            }],
            ..Instrument::DEFAULT
        });
        assert!(diags.iter().any(|d| d.feature == "ir.lfo.curve_knot_count"));

        // Too many knots (len = MAX + 1)
        let mut long_curve = MsegCurve::sine();
        long_curve.len = (MAX_MSEG_KNOTS + 1) as u8;
        let mut bad_long = lfo();
        bad_long.wave = Wave::Curve(long_curve);
        let diags = validate(&Instrument {
            samples: vec![sample()],
            groups: vec![Group {
                lfos: vec![bad_long],
                zones: vec![zone(0)],
                ..Group::DEFAULT
            }],
            ..Instrument::DEFAULT
        });
        assert!(diags.iter().any(|d| d.feature == "ir.lfo.curve_knot_count"));

        // Non-finite coordinate & non-monotonic x
        let mut raw_curve = MsegCurve {
            len: 3,
            knots: [MsegKnot::default(); MAX_MSEG_KNOTS],
        };
        if let Some(k) = raw_curve.knots.get_mut(0) {
            *k = MsegKnot::new(0.6, 0.0, 0.0, MsegMode::Linear);
        }
        if let Some(k) = raw_curve.knots.get_mut(1) {
            *k = MsegKnot::new(0.3, f32::NAN, 0.0, MsegMode::Smooth);
        }
        if let Some(k) = raw_curve.knots.get_mut(2) {
            *k = MsegKnot::new(1.0, 0.0, 0.0, MsegMode::Linear);
        }
        let mut bad_raw = lfo();
        bad_raw.wave = Wave::Curve(raw_curve);
        let diags = validate(&Instrument {
            samples: vec![sample()],
            groups: vec![Group {
                lfos: vec![bad_raw],
                zones: vec![zone(0)],
                ..Group::DEFAULT
            }],
            ..Instrument::DEFAULT
        });
        assert!(diags.iter().any(|d| d.feature == "ir.lfo.curve_knot_range"));
        assert!(
            diags
                .iter()
                .any(|d| d.feature == "ir.lfo.curve_non_monotonic")
        );
    }
}
