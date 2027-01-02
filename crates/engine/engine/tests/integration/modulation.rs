//! Sampler behaviour as engine data: modulation routes, filters, effects and scripts.
#![cfg(test)]

use std::sync::Arc;

use kontra_engine::ir::{self};
use kontra_engine::{Bus, Engine, Plan, Timed, Zone};
use kontra_events::Event;
use kontra_stream::{Store, StoreConfig};
use kontra_time::SampleTime;
use kontra_voice::Region;

use crate::common::*;

#[test]
fn a_controller_opens_a_voice_filter() {
    use kontra_engine::ir::{Effect, EffectKind, Filter, Mod, ModRoute, ParamAddr, Pass, Source};
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    let mut plan = Plan::new(vec![Zone::new(sine(&mut store), 60, RATE)], 8);
    // A 4-pole low pass at 100 Hz that a controller opens by 6 octaves.
    plan.groups[0].inserts = vec![Some(Effect {
        kind: EffectKind::Filter(Filter {
            pass: Pass::Low,
            hz: 100.0,
            stages: 2,
            ladder: None,
            damping: [1.85, 0.77, 0.0],
            gain: 1.0,
            octaves: 6.0,
            q_octaves: 0.0,
            band_2v1: false,
        }),
        bypass: false,
        output: 1.0,
        dry: 0.0,
    })];
    plan.groups[0].mods = vec![Mod {
        name: String::new(),
        slot: 0,
        target: 0,
        bypass: false,
        route: ModRoute::new(
            Source::Controller(74),
            ParamAddr::FilterCutoff { insert: 0 },
            1.0,
        ),
    }];
    let mut e = Engine::new(Arc::new(plan), store.client(), RATE);
    let peak = |e: &mut Engine, events: &[Timed<Event>]| {
        let now = e.now();
        let input: Vec<_> = events
            .iter()
            .map(|ev| Timed {
                at: now,
                body: ev.body,
            })
            .collect();
        let mut out = vec![[0.0f32; 2]; 4800];
        e.process(&mut out, &input);
        out[2400..].iter().map(|s| s[0].abs()).fold(0.0, f32::max)
    };
    peak(&mut e, &[on(60, 1.0)]);
    let closed = peak(&mut e, &[]);
    peak(&mut e, &[cc(74, 127)]);
    let open = peak(&mut e, &[]);
    assert!(closed < 0.001, "closed {closed}");
    assert!((open - 0.1).abs() < 0.01, "open {open}");
}

#[test]
fn an_additive_cutoff_route_interpolates_in_hertz() {
    use kontra_engine::ir::{
        Effect, EffectKind, Filter, Mod, ModRoute, ParamAddr, Pass, RouteLaw, Source,
    };

    for maximum in [2000.0, 6000.0] {
        let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
        let mut plan = Plan::new(vec![Zone::new(sine(&mut store), 60, RATE)], 8);
        plan.groups[0].inserts = vec![Some(Effect {
            kind: EffectKind::Filter(Filter {
                pass: Pass::Low,
                hz: 60.0,
                stages: 1,
                ladder: None,
                damping: [1.0; 3],
                gain: 1.0,
                octaves: 10.0,
                q_octaves: 0.0,
                band_2v1: false,
            }),
            bypass: false,
            output: 1.0,
            dry: 0.0,
        })];
        plan.groups[0].mods = vec![Mod {
            name: String::new(),
            slot: 0,
            target: 0,
            bypass: false,
            route: ModRoute::new(
                Source::Controller(1),
                ParamAddr::FilterCutoff { insert: 0 },
                1.0,
            )
            .law(RouteLaw::Range([0.0, maximum])),
        }];
        let mut engine = Engine::new(Arc::new(plan), store.client(), RATE);
        let mut out = [[0.0; 2]; 512];
        engine.process(&mut out, &[on(60, 1.0)]);
        for value in [0, 64, 127] {
            let event = Timed {
                at: engine.now(),
                body: cc(1, value).body,
            };
            engine.process(&mut out, &[event]);
            let (groups, cutoffs) = engine.voice_filters();
            assert_eq!(groups, 1);
            let expected = 60.0 + maximum * f32::from(value) / 127.0;
            assert!(
                (cutoffs[0] - expected).abs() < 0.01,
                "{cutoffs:?} != {expected}"
            );
        }
    }

    // Bipolar Script source at 0.0 maps to the midpoint (0.5 -> 60 + 1000 = 1060 Hz).
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    let mut plan = Plan::new(vec![Zone::new(sine(&mut store), 60, RATE)], 8);
    plan.groups[0].inserts = vec![Some(Effect {
        kind: EffectKind::Filter(Filter {
            pass: Pass::Low,
            hz: 60.0,
            stages: 1,
            ladder: None,
            damping: [1.0; 3],
            gain: 1.0,
            octaves: 10.0,
            q_octaves: 0.0,
            band_2v1: false,
        }),
        bypass: false,
        output: 1.0,
        dry: 0.0,
    })];
    plan.groups[0].mods = vec![Mod {
        name: String::new(),
        slot: 0,
        target: 0,
        bypass: false,
        route: ModRoute::new(
            Source::Script(0),
            ParamAddr::FilterCutoff { insert: 0 },
            1.0,
        )
        .law(RouteLaw::Range([0.0, 2000.0])),
    }];
    let mut engine = Engine::new(Arc::new(plan), store.client(), RATE);
    let mut out = [[0.0; 2]; 512];
    engine.process(&mut out, &[on(60, 1.0)]);
    let (_, cutoffs) = engine.voice_filters();
    assert!(
        (cutoffs[0] - 1060.0).abs() < 0.01,
        "script 0.0 should select midpoint 1060 Hz, got {:?}",
        cutoffs
    );

    // Intensity route scaling an LFO to 0 removes its CutoffHz contribution.
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    let mut plan = Plan::new(vec![Zone::new(sine(&mut store), 60, RATE)], 8);
    plan.groups[0].inserts = vec![Some(Effect {
        kind: EffectKind::Filter(Filter {
            pass: Pass::Low,
            hz: 60.0,
            stages: 1,
            ladder: None,
            damping: [1.0; 3],
            gain: 1.0,
            octaves: 10.0,
            q_octaves: 0.0,
            band_2v1: false,
        }),
        bypass: false,
        output: 1.0,
        dry: 0.0,
    })];
    plan.groups[0].lfos = vec![kontra_engine::ir::Lfo {
        wave: kontra_engine::ir::Wave::Sine,
        rate: kontra_engine::ir::Rate::Hz(0.0),
        phase: 0.25, // sine(0.25) = +1.0
        fade_ms: 0.0,
        clock: kontra_engine::ir::Clock::Voice,
    }];
    plan.groups[0].mods = vec![
        Mod {
            name: String::new(),
            slot: 0,
            target: 0,
            bypass: false,
            route: ModRoute::new(Source::Lfo(0), ParamAddr::FilterCutoff { insert: 0 }, 1.0)
                .law(RouteLaw::Range([0.0, 2000.0])),
        },
        Mod {
            name: String::new(),
            slot: 1,
            target: 0,
            bypass: false,
            route: ModRoute::new(
                Source::Controller(1),
                ParamAddr::RouteIntensity { of: Source::Lfo(0) },
                1.0,
            ),
        },
    ];
    let mut engine = Engine::new(Arc::new(plan), store.client(), RATE);
    // At CC1 = 0, intensity scale is 0 -> cutoff stays at base 60 Hz.
    engine.process(&mut out, &[cc(1, 0), on(60, 1.0)]);
    let (_, cutoffs_zero) = engine.voice_filters();
    assert!(
        (cutoffs_zero[0] - 60.0).abs() < 0.01,
        "zero intensity should leave base cutoff 60 Hz, got {:?}",
        cutoffs_zero
    );
    // At CC1 = 127, intensity scale is 1 -> cutoff reaches 2060 Hz.
    let event = Timed {
        at: engine.now(),
        body: cc(1, 127).body,
    };
    engine.process(&mut out, &[event]);
    let (_, cutoffs_full) = engine.voice_filters();
    assert!(
        (cutoffs_full[0] - 2060.0).abs() < 0.01,
        "full intensity should reach 2060 Hz, got {:?}",
        cutoffs_full
    );
}

#[test]
fn group_filter_writes_after_init_open_shared_and_graph_chains_live() {
    for with_graph in [false, true] {
        check_group_filter_write(with_graph);
    }
}

fn check_group_filter_write(with_graph: bool) {
    use kontra_engine::ir::{Effect, EffectKind, Filter, Pass};
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    let mut plan = Plan::new(vec![Zone::new(sine(&mut store), 60, RATE)], 8);
    // No route moves it, so its voices share one chain on the group's sum.
    let filter = |hz| Effect {
        kind: EffectKind::Filter(Filter {
            pass: Pass::Low,
            hz,
            stages: 2,
            ladder: None,
            damping: [1.85, 0.77, 0.0],
            gain: 1.0,
            octaves: 0.0,
            q_octaves: 0.0,
            band_2v1: false,
        }),
        bypass: false,
        output: 1.0,
        dry: 0.0,
    };
    plan.groups[0].inserts = vec![Some(filter(100.0))];
    if with_graph {
        let mut graph = kontra_ir::AudioGraph::default();
        let input = graph.push_node(kontra_ir::GraphNodeKind::GroupInput { group: 0 });
        let out = graph.push_node(kontra_ir::GraphNodeKind::Output {
            bus_index: 0,
            layout: kontra_ir::ChannelLayout::Stereo,
        });
        graph.connect(input, out, 1.0, true);
        plan.graph = Some(graph);
    }
    let mut e = Engine::new(Arc::new(plan), store.client(), RATE);
    let peak = |e: &mut Engine, events: &[Timed<Event>]| {
        let mut out = vec![[0.0f32; 2]; 4800];
        e.process(&mut out, events);
        out[2400..].iter().map(|s| s[0].abs()).fold(0.0, f32::max)
    };
    peak(&mut e, &[on(60, 1.0)]);
    let closed = peak(&mut e, &[]);
    let envelope = e.group_sounds()[0].0;
    e.set_group_sound(0, envelope, Some((0, filter(20_000.0))));
    let open = peak(&mut e, &[]);
    assert!(closed < 0.001, "closed {closed}");
    assert!((open - 0.1).abs() < 0.01, "open {open}");
}

#[test]
fn a_group_past_the_256th_takes_its_own_private_chain() {
    use kontra_engine::ir::{Effect, EffectKind, Filter, Pass};
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    let mut zone = Zone::new(sine(&mut store), 60, RATE);
    // Group 300 of 301, every one on the same shared chain.
    zone.group = 300;
    let mut plan = Plan::new(vec![zone], 8);
    let filter = |hz| Effect {
        kind: EffectKind::Filter(Filter {
            pass: Pass::Low,
            hz,
            stages: 2,
            ladder: None,
            damping: [1.85, 0.77, 0.0],
            gain: 1.0,
            octaves: 0.0,
            q_octaves: 0.0,
            band_2v1: false,
        }),
        bypass: false,
        output: 1.0,
        dry: 0.0,
    };
    for group in &mut plan.groups {
        group.inserts = vec![Some(filter(100.0))];
    }
    let mut e = Engine::new(Arc::new(plan), store.client(), RATE);
    let peak = |e: &mut Engine, events: &[Timed<Event>]| {
        let mut out = vec![[0.0f32; 2]; 4800];
        e.process(&mut out, events);
        out[2400..].iter().map(|s| s[0].abs()).fold(0.0, f32::max)
    };
    peak(&mut e, &[on(60, 1.0)]);
    let closed = peak(&mut e, &[]);
    let envelope = e.group_sounds()[300].0;
    e.set_group_sound(300, envelope, Some((0, filter(20_000.0))));
    let open = peak(&mut e, &[]);
    assert!(closed < 0.001, "closed {closed}");
    assert!((open - 0.1).abs() < 0.01, "open {open}");
}

/// A group with one EQ insert, `eq`, and the given routes.
fn eq_group(
    region: Region,
    eq: [kontra_engine::ir::Bell; 4],
    mods: Vec<kontra_engine::ir::Mod>,
) -> Plan {
    use kontra_engine::ir::{Effect, EffectKind};
    let mut plan = Plan::new(vec![Zone::new(region, 60, RATE)], 8);
    plan.groups[0].mods = mods;
    plan.groups[0].inserts = vec![Some(Effect {
        kind: EffectKind::Eq(eq),
        bypass: false,
        output: 1.0,
        dry: 0.0,
    })];
    plan
}

#[test]
fn a_velocity_moved_eq_band_makes_a_hard_note_louder_at_its_frequency() {
    use kontra_engine::ir::{Bell, Mod, ModRoute, ParamAddr, RouteLaw, Source};
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    let region = sine(&mut store);
    // The 1 kHz band moves +24 dB across velocity: 12 dB at 0.5, 24 dB at 1.
    let route = Mod {
        name: String::new(),
        slot: 0,
        target: 0,
        bypass: false,
        route: ModRoute::new(
            Source::Velocity,
            ParamAddr::EqBandGain { insert: 0, band: 0 },
            24.0,
        )
        .span(72.0)
        .law(RouteLaw::Clamp(36.0)),
    };
    let bell = Bell {
        hz: 1000.0,
        q: 1.0,
        gain_db: 0.0,
        ..Bell::FLAT
    };
    let peak = |velocity: f64| {
        let mut e = Engine::new(
            Arc::new(eq_group(
                region.clone(),
                [bell, Bell::FLAT, Bell::FLAT, Bell::FLAT],
                vec![route.clone()],
            )),
            store.client(),
            RATE,
        );
        let mut out = vec![[0.0; 2]; 4800];
        e.process(&mut out, &[on(60, velocity)]);
        out[2400..].iter().map(|s| s[0].abs()).fold(0.0, f32::max)
    };
    let (soft, hard) = (peak(0.5), peak(1.0));
    let ratio = hard / soft;
    assert!(
        (ratio / 10f32.powf(12.0 / 20.0) - 1.0).abs() < 0.05,
        "soft {soft} hard {hard} ratio {ratio}"
    );
}

#[test]
fn an_lfo_moved_resonance_changes_the_response_over_time() {
    use kontra_engine::ir::{
        Clock, Effect, EffectKind, Filter, Lfo, Mod, ModRoute, ParamAddr, Pass, Rate, Source, Wave,
    };
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    let mut plan = Plan::new(vec![Zone::new(sine(&mut store), 60, RATE)], 8);
    // A 1 kHz band pass with unit gain at its peak, its Q moved by a square
    // LFO at 1 Hz: its damping falls 4× (Q 4×) for one half, rises 4× for the other.
    plan.groups[0].inserts = vec![Some(Effect {
        kind: EffectKind::Filter(Filter {
            pass: Pass::Band,
            hz: 1000.0,
            stages: 1,
            ladder: None,
            damping: [1.0; 3],
            gain: 1.0,
            octaves: 0.0,
            q_octaves: 2.0,
            band_2v1: false,
        }),
        bypass: false,
        output: 1.0,
        dry: 0.0,
    })];
    plan.groups[0].lfos = vec![Lfo {
        wave: Wave::Square { width: 0.5 },
        rate: Rate::Hz(1.0),
        phase: 0.0,
        fade_ms: 0.0,
        clock: Clock::Free,
    }];
    plan.groups[0].mods = vec![Mod {
        name: String::new(),
        slot: 0,
        target: 0,
        bypass: false,
        route: ModRoute::new(
            Source::Lfo(0),
            ParamAddr::FilterResonance { insert: 0 },
            1.0,
        ),
    }];
    let mut e = Engine::new(Arc::new(plan), store.client(), RATE);
    let mut out = vec![[0.0f32; 2]; 48_000];
    e.process(&mut out, &[on(60, 1.0)]);
    let window = |from: f32, to: f32| {
        let (a, b) = ((from * 48_000.0) as usize, (to * 48_000.0) as usize);
        out[a..b].iter().map(|s| s[0].abs()).fold(0.0, f32::max)
    };
    let (first, second) = (window(0.1, 0.4), window(0.6, 0.9));
    let swing = (first / second).max(second / first);
    assert!(swing > 4.0, "first {first} second {second}");
}

#[test]
fn a_ladders_resonance_route_scales_its_resonance() {
    use kontra_engine::ir::{
        Clock, Effect, EffectKind, Filter, Ladder, Lfo, Mod, ModRoute, ParamAddr, Pass, Rate,
        Source, Wave,
    };
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    let mut plan = Plan::new(vec![Zone::new(sine(&mut store), 60, RATE)], 8);
    // A four-pole ladder at the sine's 1 kHz, resonance 0.9 (k = 0.2), its
    // resonance scaled by a square LFO at full depth: (x + 1)/2 is 1 for one
    // half (the peak rings) and 0 for the other (k = 2, no peak).
    plan.groups[0].inserts = vec![Some(Effect {
        kind: EffectKind::Filter(Filter {
            pass: Pass::Low,
            hz: 1000.0,
            stages: 0,
            ladder: Some(Ladder::Explicit { taps: 4, fat: 0.0 }),
            damping: [0.2; 3],
            gain: 1.0,
            octaves: 0.0,
            q_octaves: 0.0,
            band_2v1: false,
        }),
        bypass: false,
        output: 1.0,
        dry: 0.0,
    })];
    plan.groups[0].lfos = vec![Lfo {
        wave: Wave::Square { width: 0.5 },
        rate: Rate::Hz(1.0),
        phase: 0.0,
        fade_ms: 0.0,
        clock: Clock::Free,
    }];
    plan.groups[0].mods = vec![Mod {
        name: String::new(),
        slot: 0,
        target: 0,
        bypass: false,
        route: ModRoute::new(
            Source::Lfo(0),
            ParamAddr::FilterResonance { insert: 0 },
            1.0,
        ),
    }];
    let mut e = Engine::new(Arc::new(plan), store.client(), RATE);
    let mut out = vec![[0.0f32; 2]; 48_000];
    e.process(&mut out, &[on(60, 1.0)]);
    let window = |from: f32, to: f32| {
        let (a, b) = ((from * 48_000.0) as usize, (to * 48_000.0) as usize);
        out[a..b].iter().map(|s| s[0].abs()).fold(0.0, f32::max)
    };
    let (first, second) = (window(0.1, 0.4), window(0.6, 0.9));
    let swing = (first / second).max(second / first);
    assert!(swing > 2.0, "first {first} second {second}");
}

#[test]
fn a_group_formant_shapes_its_voices() {
    use kontra_engine::ir::{Effect, EffectKind, Formant};
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    let mut plan = Plan::new(vec![Zone::new(sine(&mut store), 60, RATE)], 8);
    plan.groups[0].inserts = vec![Some(Effect {
        kind: EffectKind::Formant(Formant {
            talk: 0.5,
            sharp: 0.5,
            size: 0.5,
            set: kontra_engine::ir::VowelSet::First,
        }),
        bypass: false,
        output: 1.0,
        dry: 0.0,
    })];
    let mut e = Engine::new(Arc::new(plan), store.client(), RATE);
    let mut out = vec![[0.0f32; 2]; 9600];
    e.process(&mut out, &[on(60, 1.0)]);
    let peak = out[4800..].iter().map(|s| s[0].abs()).fold(0.0, f32::max);
    // Kontakt's Formant I at these knobs: -2.15 dB at 1 kHz.
    let db = 20.0 * (peak / 0.1).log10();
    assert!((db - -2.15).abs() < 0.3, "{db} dB");
}

#[test]
fn a_velocity_attack_route_shortens_soft_attacks() {
    use kontra_engine::ir;
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    let mut plan = Plan::new(vec![zone(&mut store, 0.5)], 8);
    plan.groups[0].envelope.attack = 4800; // 100 ms, linear
    plan.groups[0].mods = vec![ir::Mod {
        name: "VEL_ATTACK".into(),
        slot: 0,
        target: 0,
        bypass: false,
        route: ir::ModRoute::new(
            ir::Source::Velocity,
            ir::ParamAddr::EnvelopeStage {
                envelope: None,
                stage: ir::EnvStage::Attack,
            },
            1.0,
        )
        .law(ir::RouteLaw::Time(ir::TimeScale::LogKnob {
            floor_ms: 2.0,
            power: 1,
        })),
    }];
    let mut e = Engine::new(Arc::new(plan), store.client(), RATE);
    let [hard, _] = level(&mut e, &[on(60, 1.0)]);
    assert!((hard - 0.5 * 128.0 / 4800.0).abs() < 1e-3, "{hard}");
    level(&mut e, &[off(60)]);
    for _ in 0..40 {
        level(&mut e, &[]);
    }
    // Modern K3-K8 (`LogKnob { floor_ms: 2.0, power: 1 }`): velocity 0.9 scales
    // the log knob by 0.9 -> 2·(102/2)^0.9 − 2 ≈ 66.8 ms.
    let [soft, _] = level(&mut e, &[on(60, 0.9)]);
    let frames = (2.0 * 51f32.powf(0.9) - 2.0) * 48.0;
    assert!((soft - 0.5 * 128.0 / frames).abs() < 2e-3, "{soft}");
}

#[test]
fn timed_modulation_does_not_depend_on_the_block_size() {
    use kontra_engine::ir::{
        Clock, Curve, Lfo, Mod, ModRoute, ParamAddr, Rate, RouteLaw, Source, Wave,
    };
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    let mut plan = Plan::new(vec![zone(&mut store, 0.5)], 8);
    plan.groups[0].lfos = vec![Lfo {
        wave: Wave::Sine,
        rate: Rate::Hz(7.0),
        phase: 0.0,
        fade_ms: 0.0,
        clock: Clock::Voice,
    }];
    plan.groups[0].mods = vec![Mod {
        name: String::new(),
        slot: 0,
        target: 0,
        bypass: false,
        route: ModRoute::new(Source::Lfo(0), ParamAddr::Volume, 1.0)
            .law(RouteLaw::Gain(Curve::Depth { power: 1 })),
    }];
    let plan = Arc::new(plan);
    let render = |block: usize| {
        let mut e = Engine::new(Arc::clone(&plan), store.client(), RATE);
        let mut out = Vec::new();
        let mut buf = vec![[0.0; 2]; block];
        e.process(&mut buf, &[on(60, 1.0)]);
        out.extend_from_slice(&buf);
        while out.len() < 9_600 {
            e.process(&mut buf, &[]);
            out.extend_from_slice(&buf);
        }
        out.truncate(9_600);
        out
    };
    let reference = render(256);
    for block in [64, 100, 1000] {
        assert_eq!(render(block), reference, "block {block}");
    }
}

#[test]
fn an_instrument_convolution_adds_its_wet_path() {
    use kontra_engine::{Response, ir};
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    let mut plan = Plan::new(vec![zone(&mut store, 0.5)], 8);
    // A delayed half-level tap: on a constant input the wet path is 0.25.
    plan.impulses = vec![Some(Response {
        left: vec![0.0, 0.0, 0.5],
        right: vec![0.0, 0.0, 0.5],
    })];
    plan.inserts = vec![Some(ir::Effect {
        kind: ir::EffectKind::Convolution { impulse: 0 },
        bypass: false,
        output: 1.0,
        dry: 0.5,
    })];
    let mut e = engine(&store, plan);
    let [l, r] = level(&mut e, &[on(60, 1.0)]);
    // Dry 0.5 × 0.5 plus wet 0.25.
    assert!(close(l, 0.5) && close(r, 0.5), "{l} {r}");
}

#[test]
fn an_instrument_reverb_rings_on_after_the_note() {
    use kontra_engine::ir;
    let reverb = ir::Effect {
        kind: ir::EffectKind::Reverb(ir::Reverb {
            seconds: 2.0,
            size: 1.0,
            network: None,
            damping: 0.5,
            diffusion: 1.0,
            predelay_ms: 0.0,
            high_cut_hz: 20_000.0,
            low_shelf_db: 0.0,
            stereo: 1.0,
            modulation_ms: 0.0,
            modulation_hz: 0.0,
        }),
        bypass: false,
        output: 1.0,
        dry: 0.0,
    };
    // The summed level of the last block, a second after key up.
    let tail = |inserts: Vec<Option<ir::Effect>>, group: bool| {
        let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
        let mut plan = Plan::new(vec![zone(&mut store, 0.5)], 8);
        if group {
            plan.groups[0].inserts = inserts;
        } else {
            plan.inserts = inserts;
        }
        let mut e = engine(&store, plan);
        let first = level(&mut e, &[on(60, 1.0)]);
        let mut buf = vec![[0.0; 2]; 256];
        for _ in 0..50 {
            e.process(&mut buf, &[]);
        }
        level(&mut e, &[off(60)]);
        for _ in 0..190 {
            e.process(&mut buf, &[]);
        }
        let sum: f32 = buf.iter().map(|[l, r]| l.abs() + r.abs()).sum();
        (first, sum)
    };
    let (dry_first, dry_tail) = tail(Vec::new(), false);
    assert!(dry_first[0] > 0.1 && dry_tail == 0.0, "the voice has ended");
    let (first, wet) = tail(vec![Some(reverb.clone())], false);
    // Fully wet: nothing until the shortest line (30 ms) comes round.
    assert_eq!(first, [0.0; 2]);
    assert!(wet > 1e-3 && wet.is_finite(), "tail {wet}");
    // In a group rack it runs on the group's sum, the same way.
    let (first, group) = tail(vec![Some(reverb)], true);
    assert_eq!(first, [0.0; 2]);
    assert!(
        (group - wet).abs() < 1e-3 * wet,
        "group {group} instrument {wet}"
    );
}

#[test]
fn a_compressor_slot_mixes_its_dry_level_from_the_input() {
    use kontra_engine::ir;
    let render = |output: f32| {
        let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
        let mut plan = Plan::new(vec![zone(&mut store, 0.5)], 8);
        // Squashes hard; the slot adds its dry signal to `output` of it.
        plan.inserts = vec![Some(ir::Effect {
            kind: ir::EffectKind::Compressor(ir::Compressor {
                threshold_db: -40.0,
                ratio: 20.0,
                knee_db: 0.0,
                attack_ms: 0.0,
                release_ms: 100.0,
                makeup_db: 0.0,
                makeup_slope: 0.0,
                link: true,
                link_mode: ir::CompLinkMode::StereoMax,
                mix: 1.0,
                detector: ir::Detector::Input,
                sidechain_hz: None,
                sidechain_bus: None,
            }),
            bypass: false,
            output,
            dry: 1.0,
        })];
        let mut e = engine(&store, plan);
        level(&mut e, &[on(60, 1.0)])
    };
    let [l, r] = render(0.0);
    assert!(close(l, 0.5) && close(r, 0.5), "{l} {r}");
    // The compressed path adds a little on top of the dry 0.5.
    let [l, _] = render(1.0);
    assert!(l > 0.5 && l < 0.6, "{l}");
}

#[test]
fn a_group_waveshaper_clips_each_voice_not_their_sum() {
    use kontra_engine::ir::{DriveCurve, Effect, EffectKind, Shaper};
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    let zones = vec![
        Zone::new(sine(&mut store), 60, RATE),
        Zone::new(sine(&mut store), 60, RATE),
    ];
    let mut plan = Plan::new(zones, 8);
    plan.groups[0].inserts = vec![Some(Effect {
        kind: EffectKind::Shaper(Shaper {
            pre_lowpass_hz: None,
            curve: DriveCurve::Soft(1.0),
            lowpass_hz: None,
            highpass_hz: None,
            sections: ir::Sections::NONE,
        }),
        bypass: false,
        output: 1.0,
        dry: 0.0,
    })];
    let mut e = Engine::new(Arc::new(plan), store.client(), RATE);
    let mut out = vec![[0.0f32; 2]; 9600];
    e.process(&mut out, &[on(60, 1.0)]);
    let peak = out[4800..].iter().map(|s| s[0].abs()).fold(0.0, f32::max);
    // Each 0.1 sine clips to 0.64 (4x, then 2|x| − x²): 1.28 together. The
    // sum through one curve would peak at 0.96.
    assert!((peak - 1.28).abs() < 0.02, "{peak}");
}

#[test]
fn a_group_lofis_noise_fades_with_the_voice() {
    use kontra_engine::ir::{Crush, Effect, EffectKind};
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    let mut plan = Plan::new(vec![Zone::new(sine(&mut store), 60, RATE)], 8);
    plan.groups[0].envelope.release = 2400;
    plan.groups[0].inserts = vec![Some(Effect {
        kind: EffectKind::Crush(Crush {
            rate: 1.0,
            bits: 16.0,
            noise: 0.075,
            noise_tone: 1.0,
            converter: None,
        }),
        bypass: false,
        output: 1.0,
        dry: 0.0,
    })];
    let mut e = Engine::new(Arc::new(plan), store.client(), RATE);
    let mut out = vec![[0.0f32; 2]; 4800];
    e.process(&mut out, &[on(60, 1.0)]);
    let peak = out.iter().map(|s| s[0].abs()).fold(0.0, f32::max);
    assert!(peak > 0.1, "{peak}");
    out.fill([0.0; 2]);
    e.process(&mut out, &[off(60)]);
    // The noise sits before the envelope, so it fades with the release
    // (after it, at 0.075, it would outlast the faded sine).
    let end = out[2300..2400]
        .iter()
        .map(|s| s[0].abs())
        .fold(0.0, f32::max);
    assert!(end < 0.02, "{end}");
}

#[test]
fn a_route_moves_a_group_waveshapers_amount_per_voice() {
    use kontra_engine::ir::{
        DriveCurve, Effect, EffectKind, EffectParam, Mod, ModRoute, ParamAddr, Shaper, Source,
    };
    let peak = |bypass: bool| {
        let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
        let mut plan = Plan::new(vec![Zone::new(sine(&mut store), 60, RATE)], 8);
        plan.groups[0].inserts = vec![Some(Effect {
            kind: EffectKind::Shaper(Shaper {
                pre_lowpass_hz: None,
                curve: DriveCurve::Soft(0.0),
                lowpass_hz: None,
                highpass_hz: None,
                sections: ir::Sections::NONE,
            }),
            bypass: false,
            output: 1.0,
            dry: 0.0,
        })];
        plan.groups[0].mods = vec![Mod {
            name: String::new(),
            slot: 0,
            target: 0,
            bypass,
            route: ModRoute::new(
                Source::Velocity,
                ParamAddr::EffectParam {
                    insert: 0,
                    param: EffectParam::ShaperAmount,
                },
                1.0,
            ),
        }];
        let mut e = Engine::new(Arc::new(plan), store.client(), RATE);
        let mut out = vec![[0.0f32; 2]; 9600];
        e.process(&mut out, &[on(60, 1.0)]);
        out[4800..].iter().map(|s| s[0].abs()).fold(0.0, f32::max)
    };
    // Velocity 1 takes the curve from none to full: the 0.1 sine clips to 0.64.
    assert!((peak(true) - 0.1).abs() < 0.005, "{}", peak(true));
    assert!((peak(false) - 0.64).abs() < 0.01, "{}", peak(false));
}

#[test]
fn a_route_moves_an_eq_bands_centre_per_voice() {
    use kontra_engine::ir::{
        Bell, Effect, EffectKind, EffectParam, Mod, ModRoute, ParamAddr, Shape, Source,
    };
    let peak = |octaves: f32| {
        let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
        let mut plan = Plan::new(vec![Zone::new(sine(&mut store), 60, RATE)], 8);
        let bell = Bell {
            shape: Shape::Peak,
            hz: 100.0,
            q: 2.0,
            gain_db: 12.0,
        };
        plan.groups[0].inserts = vec![Some(Effect {
            kind: EffectKind::Eq([bell, Bell::FLAT, Bell::FLAT, Bell::FLAT]),
            bypass: false,
            output: 1.0,
            dry: 0.0,
        })];
        plan.groups[0].mods = vec![Mod {
            name: String::new(),
            slot: 0,
            target: 0,
            bypass: false,
            route: ModRoute::new(
                Source::Constant,
                ParamAddr::EffectParam {
                    insert: 0,
                    param: EffectParam::BellOctaves(0),
                },
                octaves,
            ),
        }];
        let mut e = Engine::new(Arc::new(plan), store.client(), RATE);
        let mut out = vec![[0.0f32; 2]; 4800];
        e.process(&mut out, &[on(60, 1.0)]);
        out[2400..].iter().map(|s| s[0].abs()).fold(0.0, f32::max)
    };
    // The 1 kHz sine is far from a bell at 100 Hz; moved up 10x it takes the
    // full 12 dB.
    let (away, on_it) = (peak(0.0), peak(10f32.log2()));
    assert!((away - 0.1).abs() < 0.01, "{away}");
    assert!((on_it / 0.1 - 10f32.powf(0.6)).abs() < 0.1, "{on_it}");
}

#[test]
fn an_lfo_on_a_group_waveshaper_retunes_it_every_32_frames() {
    use kontra_engine::ir::{
        Clock, DriveCurve, Effect, EffectKind, EffectParam, Lfo, Mod, ModRoute, ParamAddr, Rate,
        Shaper, Source, Wave,
    };
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    let mut plan = Plan::new(vec![zone(&mut store, 0.1)], 8);
    plan.groups[0].inserts = vec![Some(Effect {
        kind: EffectKind::Shaper(Shaper {
            pre_lowpass_hz: None,
            curve: DriveCurve::Soft(0.0),
            lowpass_hz: None,
            highpass_hz: None,
            sections: ir::Sections::NONE,
        }),
        bypass: false,
        output: 1.0,
        dry: 0.0,
    })];
    plan.groups[0].lfos = vec![Lfo {
        wave: Wave::Sine,
        rate: Rate::Hz(20.0),
        phase: 0.0,
        fade_ms: 0.0,
        clock: Clock::Voice,
    }];
    plan.groups[0].mods = vec![Mod {
        name: String::new(),
        slot: 0,
        target: 0,
        bypass: false,
        route: ModRoute::new(
            Source::Lfo(0),
            ParamAddr::EffectParam {
                insert: 0,
                param: EffectParam::ShaperAmount,
            },
            1.0,
        ),
    }];
    let mut e = Engine::new(Arc::new(plan), store.client(), RATE);
    let mut out = vec![[0.0f32; 2]; 1024];
    e.process(&mut out, &[on(60, 1.0)]);
    // Within one 256-frame span of the full refresh, the DC through the
    // curve takes a new level at each of its 32-frame ticks.
    let mut levels: Vec<f32> = out[512..768].iter().step_by(32).map(|s| s[0]).collect();
    levels.dedup_by(|a, b| (*a - *b).abs() < 1e-4);
    assert!(levels.len() >= 6, "{levels:?}");
}

#[test]
fn a_synced_delay_echoes_one_beat_later_at_the_host_tempo() {
    use kontra_engine::ir;
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    let mut plan = Plan::new(vec![zone(&mut store, 0.5)], 8);
    plan.inserts = vec![Some(ir::Effect {
        kind: ir::EffectKind::Delay(ir::Delay {
            direct: 0.0,
            time: ir::DelayTime::Beats(1.0),
            depth_ms: 0.0,
            second_head: false,
            input: ir::IDENTITY,
            feedback: [[0.0; 2]; 2],
            output: ir::IDENTITY,
            damping_hz: f32::INFINITY,
            low_cut_hz: 0.0,
            steep_low_cut: false,
            body: std::borrow::Cow::Borrowed(&[]),
            triangle_s: None,
            shape: std::borrow::Cow::Borrowed(&[]),
            noise: [0.0; 2],
            high_shelf: None,
            spread_ms: 0.0,
            rate: ir::Rate::Hz(0.0),
            phase: 0.0,
        }),
        bypass: false,
        output: 1.0,
        dry: 0.0,
    })];
    let mut e = engine(&store, plan);
    e.set_tempo(240.0);
    let mut out = Vec::new();
    let mut buf = vec![[0.0; 2]; 256];
    e.process(&mut buf, &[on(60, 1.0)]);
    out.extend_from_slice(&buf);
    while out.len() < RATE as usize / 2 {
        e.process(&mut buf, &[]);
        out.extend_from_slice(&buf);
    }
    let first = out.iter().position(|f| f[0].abs() > 1e-6).unwrap();
    // A quarter note at 240 BPM: 250 ms, within the read's interpolation.
    assert!(
        first.abs_diff(RATE as usize / 4) <= 1,
        "first echo at {first}"
    );
}

#[test]
fn a_group_phaser_without_a_dry_level_plays_on_the_group_sum() {
    use kontra_engine::ir;
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    let mut plan = Plan::new(vec![zone(&mut store, 0.5)], 8);
    // The phaser runs on the group's sum: its wet path carries the voice.
    plan.groups[0].inserts = vec![Some(ir::Effect {
        kind: ir::EffectKind::Phaser(ir::Phaser {
            stages: 4,
            triangle: false,
            hz: 300.0,
            spread_hz: 270.0,
            exponent: 1.5,
            feedback: 0.5,
            rate: ir::Rate::Hz(1.0),
            phase: 0.0,
        }),
        bypass: false,
        output: 1.0,
        dry: 0.0,
    })];
    let mut e = engine(&store, plan);
    let [l, r] = level(&mut e, &[on(60, 1.0)]);
    assert!(
        l.abs() > 0.05 && r.abs() > 0.05 && !close(l, 0.5),
        "{l} {r}"
    );
}

#[test]
fn a_pitch_bend_release_route_reads_the_wheel_from_zero_to_one() {
    use kontra_engine::ir;
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    let mut plan = Plan::new(vec![zone(&mut store, 0.5)], 8);
    plan.groups[0].envelope.release = 48_000; // 1 s
    plan.groups[0].mods = vec![ir::Mod {
        name: "PB_ATTACK".into(),
        slot: 0,
        target: 0,
        bypass: false,
        route: ir::ModRoute::new(
            ir::Source::PitchBend,
            ir::ParamAddr::EnvelopeStage {
                envelope: None,
                stage: ir::EnvStage::Release,
            },
            1.0,
        )
        .law(ir::RouteLaw::Time(ir::TimeScale::Linear { power: 1 })),
    }];
    let mut e = Engine::new(Arc::new(plan), store.client(), RATE);
    level(&mut e, &[on(60, 1.0)]);
    level(&mut e, &[off(60)]);
    // The wheel at rest reads 0.5 and halves the 1 s release: still
    // sounding 400 ms after the key is let go, silent by 600 ms.
    let mut tail = |blocks| {
        let mut tail = [1.0; 2];
        for _ in 0..blocks {
            tail = level(&mut e, &[]);
        }
        tail
    };
    assert!(tail(75)[0] > 0.0);
    assert_eq!(tail(40), [0.0; 2]);
}

#[test]
fn a_pitch_bend_volume_route_reads_the_wheel_from_zero_to_one() {
    use kontra_engine::ir::{Curve, Mod, ModRoute, ParamAddr, RouteLaw, Source};
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    let mut plan = Plan::new(vec![zone(&mut store, 1.0)], 8);
    plan.groups[0].mods = vec![Mod {
        name: "PB_VOLUME".into(),
        slot: 0,
        target: 0,
        bypass: false,
        route: ModRoute::new(Source::PitchBend, ParamAddr::Volume, 1.0)
            .law(RouteLaw::Gain(Curve::Depth { power: 1 })),
    }];
    let mut e = Engine::new(Arc::new(plan), store.client(), RATE);
    let bend = |lsb, msb| Timed {
        at: SampleTime(0),
        body: Event::midi1(0xE0, lsb, msb),
    };
    let settled = |e: &mut Engine, events: &[Timed<Event>]| {
        level(e, events);
        (0..8).map(|_| level(e, &[])[0]).last().unwrap_or(0.0)
    };
    // At rest the wheel reads 0.5: half level; fully up, all of it.
    let rest = settled(&mut e, &[on(60, 1.0)]);
    assert!((rest - 0.5).abs() < 1e-3, "{rest}");
    let up = settled(&mut e, &[bend(0x7F, 0x7F)]);
    assert!((up - 1.0).abs() < 1e-3, "{up}");
}

#[test]
fn a_notes_own_bend_moves_its_pitch_bend_routes() {
    use kontra_engine::ir::{Mod, ModRoute, ParamAddr, Source};
    use kontra_events::{HostPattern, NoteExpression};
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    let mut plan = Plan::new(vec![zone(&mut store, 1.0)], 8);
    plan.groups[0].mods = vec![Mod {
        name: String::new(),
        slot: 0,
        target: 0,
        bypass: false,
        route: ModRoute::new(Source::PitchBend, ParamAddr::Pan, 1.0),
    }];
    let mut e = Engine::new(Arc::new(plan), store.client(), RATE);
    level(&mut e, &[on(60, 1.0)]);
    // Its own bend up 24 of the per-note 48 semitones: half the wheel up,
    // the voice panned half right (the left at half, a balance).
    let tune = Timed {
        at: SampleTime(0),
        body: Event::Expression(
            HostPattern {
                port: 0,
                channel: 0,
                key: 60,
                id: -1,
                clap: true,
            },
            NoteExpression::Tune(24.0),
        ),
    };
    level(&mut e, &[tune]);
    let [l, r] = (0..8).map(|_| level(&mut e, &[])).last().unwrap();
    assert!((l / r - 0.5).abs() < 1e-3, "{l} {r}");
}

#[test]
fn lagging_controller_route_glides_independently_of_other_lags() {
    for with_slow_sibling in [false, true] {
        a_lagging_cc11_route(with_slow_sibling);
    }
}

/// CC 11 lagging its 120 ms on the level; `slow`: beside the wheel, held,
/// lagging 2 s (Kontakt lags each route on its own).
fn a_lagging_cc11_route(slow: bool) {
    use kontra_engine::ir::{Curve, Mod, ModRoute, ParamAddr, RouteLaw, Source};
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    let mut plan = Plan::new(vec![zone(&mut store, 1.0)], 8);
    // Kontakt's lag 120 ms: τ = 120 / ln 100.
    let tau_ms = 120.0 / 100f32.ln();
    let route = |cc, tau_ms| Mod {
        name: String::new(),
        slot: 0,
        target: 0,
        bypass: false,
        route: ModRoute::new(Source::Controller(cc), ParamAddr::Volume, 1.0)
            .law(RouteLaw::Gain(Curve::Depth { power: 1 }))
            .smooth(tau_ms),
    };
    plan.groups[0].mods = vec![route(11, tau_ms)];
    if slow {
        plan.groups[0]
            .mods
            .insert(0, route(1, 2000.0 / 100f32.ln()));
    }
    let mut e = Engine::new(Arc::new(plan), store.client(), RATE);
    level(&mut e, &[cc(1, 127), cc(11, 127), on(60, 1.0)]);
    let mut out = vec![[0.0; 2]; 9600];
    e.process(&mut out, &[]);
    let from = out[9599][0];
    e.process(&mut out, &[cc(11, 64)]);
    e.process(&mut out[..4800], &[]);
    let to = out[4799][0];
    e.process(&mut out, &[cc(11, 127)]);
    // Back up: e^-1 of the way left after τ, under 2% after 4τ.
    let left = |ms: f32| (from - out[(ms * 48.0) as usize][0]) / (from - to);
    assert!(
        (left(tau_ms) - (-1.0f32).exp()).abs() < 0.01,
        "{}",
        left(tau_ms)
    );
    assert!(left(4.0 * tau_ms) < 0.02 && left(0.1) > 0.99, "{from} {to}");
}

#[test]
fn a_lagging_pitch_route_glides_its_semitones() {
    use kontra_engine::ir::{Mod, ModRoute, ParamAddr, Source};
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    let mut plan = Plan::new(vec![zone(&mut store, 1.0)], 8);
    // Kontakt's pitch-bend route, lag 250 ms: τ = 250 / ln 100.
    let tau_ms = 250.0 / 100f64.ln();
    plan.groups[0].mods = vec![Mod {
        name: String::new(),
        slot: 0,
        target: 0,
        bypass: false,
        route: ModRoute::new(Source::PitchBend, ParamAddr::Pitch, 1.0)
            .span(2.0)
            .smooth(tau_ms as f32),
    }];
    let mut e = Engine::new(Arc::new(plan), store.client(), RATE);
    level(&mut e, &[on(60, 1.0)]);
    // Semitones the voice plays over each 256-frame block from the bend on.
    let at = |e: &Engine| e.voices().next().map(|(_, p, _)| p).unwrap();
    let mut semitones = Vec::new();
    for n in 0..48 {
        let from = at(&e);
        let bend = Timed {
            at: SampleTime(0),
            body: Event::midi1(0xE0, 0, 0x60),
        };
        level(
            &mut e,
            if n == 0 {
                std::slice::from_ref(&bend)
            } else {
                &[]
            },
        );
        semitones.push(12.0 * ((at(&e) - from) / 256.0).log2());
    }
    // Half the range: a third of the way left after τ, under 2% after 4τ.
    let left = |ms: f64| 1.0 - semitones[(ms * 48.0 / 256.0) as usize];
    assert!(left(0.0) > 0.85, "{semitones:?}");
    assert!(
        (left(tau_ms) - (-1.0f64).exp()).abs() < 0.05,
        "{semitones:?}"
    );
    assert!(left(4.0 * tau_ms) < 0.02, "{semitones:?}");
}

#[test]
fn a_constant_start_phase_route_shifts_a_voices_lfo() {
    use kontra_engine::ir::{
        Clock, Curve, Lfo, LfoParam, Mod, ModRoute, ParamAddr, Rate, RouteLaw, Source, Wave,
    };
    let first = |phase_route: Option<f32>| {
        let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
        let mut plan = Plan::new(vec![zone(&mut store, 1.0)], 8);
        plan.groups[0].lfos = vec![Lfo {
            wave: Wave::Sine,
            rate: Rate::Hz(0.1),
            phase: 0.0,
            fade_ms: 0.0,
            clock: Clock::Voice,
        }];
        let route = |kind| Mod {
            name: String::new(),
            slot: 0,
            target: 0,
            bypass: false,
            route: kind,
        };
        plan.groups[0].mods = vec![route(
            ModRoute::new(Source::Lfo(0), ParamAddr::Volume, 1.0)
                .law(RouteLaw::Gain(Curve::Depth { power: 1 })),
        )];
        plan.groups[0].mods.extend(phase_route.map(|depth| {
            route(ModRoute::new(
                Source::Constant,
                ParamAddr::LfoParam {
                    lfo: 0,
                    param: LfoParam::Phase,
                },
                depth,
            ))
        }));
        let mut e = Engine::new(Arc::new(plan), store.client(), RATE);
        level(&mut e, &[on(60, 1.0)])[0]
    };
    // A slow sine at 0 reads 0.5 on the level; a quarter cycle on, its peak.
    assert!((first(None) - 0.5).abs() < 0.01, "{}", first(None));
    assert!(
        (first(Some(0.25)) - 1.0).abs() < 0.01,
        "{}",
        first(Some(0.25))
    );
}

#[test]
fn an_intensity_route_scales_its_lfos_routes() {
    use kontra_engine::ir::{
        Clock, Curve, Lfo, Mod, ModRoute, ParamAddr, Rate, RouteLaw, Source, Wave,
    };
    let first = |by: Source| {
        let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
        let mut plan = Plan::new(vec![zone(&mut store, 1.0)], 8);
        plan.groups[0].lfos = vec![Lfo {
            wave: Wave::Sine,
            rate: Rate::Hz(0.1),
            phase: 0.0,
            fade_ms: 0.0,
            clock: Clock::Voice,
        }];
        let route = |kind| Mod {
            name: String::new(),
            slot: 0,
            target: 0,
            bypass: false,
            route: kind,
        };
        plan.groups[0].mods = vec![
            route(
                ModRoute::new(Source::Lfo(0), ParamAddr::Volume, 1.0)
                    .law(RouteLaw::Gain(Curve::Depth { power: 1 })),
            ),
            route(ModRoute::new(
                by,
                ParamAddr::RouteIntensity { of: Source::Lfo(0) },
                1.0,
            )),
        ];
        let mut e = Engine::new(Arc::new(plan), store.client(), RATE);
        level(&mut e, &[on(60, 1.0)])[0]
    };
    // A slow sine at 0 reads 0.5 at full intensity; a controller at rest
    // takes the LFO's route away.
    assert!((first(Source::Constant) - 0.5).abs() < 0.01);
    assert!((first(Source::Controller(124)) - 1.0).abs() < 0.01);
}

#[test]
fn a_velocity_rate_route_speeds_a_voices_lfo() {
    use kontra_engine::ir::{
        Clock, Curve, Lfo, LfoParam, Mod, ModRoute, ParamAddr, Rate, RouteLaw, Source, Wave,
    };
    let at_half_a_second = |octaves: f32| {
        let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
        let mut plan = Plan::new(vec![zone(&mut store, 1.0)], 8);
        plan.groups[0].lfos = vec![Lfo {
            wave: Wave::Sine,
            rate: Rate::Hz(0.5),
            phase: 0.0,
            fade_ms: 0.0,
            clock: Clock::Voice,
        }];
        let route = |kind| Mod {
            name: String::new(),
            slot: 0,
            target: 0,
            bypass: false,
            route: kind,
        };
        plan.groups[0].mods = vec![
            route(
                ModRoute::new(Source::Lfo(0), ParamAddr::Volume, 1.0)
                    .law(RouteLaw::Gain(Curve::Depth { power: 1 })),
            ),
            route(
                ModRoute::new(
                    Source::Velocity,
                    ParamAddr::LfoParam {
                        lfo: 0,
                        param: LfoParam::Rate,
                    },
                    1.0,
                )
                .span(octaves)
                .law(RouteLaw::Range([0.01, 213.0])),
            ),
        ];
        let mut e = Engine::new(Arc::new(plan), store.client(), RATE);
        let blocks = (f64::from(RATE) / 512.0).round() as usize;
        let mut last = level(&mut e, &[on(60, 1.0)])[0];
        for _ in 1..blocks {
            last = level(&mut e, &[])[0];
        }
        last
    };
    // Half a second in, a 0.5 Hz sine is at its peak; doubled by full
    // velocity, half a cycle on, back at the middle.
    let still = at_half_a_second(0.0);
    let doubled = at_half_a_second(1.0);
    assert!((still - 1.0).abs() < 0.03, "{still}");
    assert!((doubled - 0.5).abs() < 0.03, "{doubled}");
}

#[test]
fn live_controller_moves_lfo_rate_across_params_and_high_indices() {
    for (lfo, param) in [
        (0, ir::LfoParam::Hz),
        (0, ir::LfoParam::Rate),
        (11, ir::LfoParam::Hz),
    ] {
        an_lfos_rate_moved_mid_note(lfo, param);
    }
}

/// LFO `n` of a group (the ones before it idle), its rate moved by the
/// wheel through `param` (Hz added, or octaves on its knob).
fn an_lfos_rate_moved_mid_note(n: u8, param: ir::LfoParam) {
    use kontra_engine::ir::{
        Clock, Curve, Lfo, Mod, ModRoute, ParamAddr, Rate, RouteLaw, Source, Wave,
    };
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    let mut plan = Plan::new(vec![zone(&mut store, 1.0)], 8);
    let lfo = Lfo {
        wave: Wave::Sine,
        rate: Rate::Hz(1.0),
        phase: 0.0,
        fade_ms: 0.0,
        clock: Clock::Voice,
    };
    plan.groups[0].lfos = vec![lfo; usize::from(n) + 1];
    let route = |kind| Mod {
        name: String::new(),
        slot: 0,
        target: 0,
        bypass: false,
        route: kind,
    };
    plan.groups[0].mods = vec![
        route(
            ModRoute::new(Source::Lfo(n), ParamAddr::Volume, 1.0)
                .law(RouteLaw::Gain(Curve::Depth { power: 1 })),
        ),
        // The wheel adds up to 2 Hz, the rate held within 0..=2 Hz.
        route(
            ModRoute::new(
                Source::Controller(1),
                ParamAddr::LfoParam { lfo: n, param },
                1.0,
            )
            .law(RouteLaw::Range([0.0, 2.0])),
        ),
    ];
    let mut e = Engine::new(Arc::new(plan), store.client(), RATE);
    level(&mut e, &[on(60, 1.0)]);
    for _ in 1..47 {
        level(&mut e, &[]);
    }
    // A quarter cycle in at 1 Hz, the wheel goes up: 2 Hz from there.
    let mut last = level(&mut e, &[cc(1, 127)])[0];
    for _ in 48..=70 {
        last = level(&mut e, &[])[0];
    }
    // 0.376 s: half a cycle (0.85 had the rate stayed, 0.15 unheld at 3 Hz).
    let t1 = 47.0 * 256.0 / RATE as f32;
    let t = (70.0 * 256.0 + 128.0) / RATE as f32;
    let phase = t1 + 2.0 * (t - t1);
    let want = (1.0 + (std::f32::consts::TAU * phase).sin()) / 2.0;
    assert!((last - want).abs() < 0.03, "{last} vs {want}");
}

#[test]
fn a_controller_moves_a_bus_eq_band_while_it_plays() {
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    let mut z = Zone::new(sine(&mut store), 60, RATE);
    z.region.loops = Region::pack_loops([kontra_voice::Loop {
        start: 0,
        end: 48_000,
        crossfade: 0,
        ..Default::default()
    }]);
    let mut plan = Plan::new(vec![z], 8);
    plan.groups[0].bus = 1;
    let bell = ir::Bell {
        hz: 1000.0,
        ..ir::Bell::FLAT
    };
    let eq = ir::Effect {
        kind: ir::EffectKind::Eq([bell, ir::Bell::FLAT, ir::Bell::FLAT, ir::Bell::FLAT]),
        bypass: false,
        output: 1.0,
        dry: 0.0,
    };
    plan.buses.push(Bus {
        name: "Aux".into(),
        gain: 1.0,
        pan: 0.0,
        inserts: vec![Some(eq)],
        sends: Vec::new(),
        to_main: true,
        output: 0,
        muted: false,
        solo: false,
        solo_safe: false,
        enabled: true,
        mono: false,
        // CC 7 pulls the 1 kHz band down 20 dB at full travel.
        mods: vec![ir::ModRoute::new(
            ir::Source::Controller(7),
            ir::ParamAddr::EffectParam {
                insert: 0,
                param: ir::EffectParam::BellGain(0),
            },
            -20.0,
        )],
        blends: Vec::new(),
        lfos: Vec::new(),
    });
    let mut e = engine(&store, plan);
    let peak = |e: &mut Engine, events: &[Timed<Event>]| {
        let mut p = 0.0f32;
        for n in 0..20 {
            let mut out = vec![[0.0; 2]; 256];
            e.process(&mut out, if n == 0 { events } else { &[] });
            p = out
                .iter()
                .fold(if n < 10 { 0.0 } else { p }, |p, f| p.max(f[0].abs()));
        }
        p
    };
    let open = peak(&mut e, &[cc(7, 0), on(60, 1.0)]);
    // Played on channel 4 now: the route follows it.
    let ch4 = Timed {
        at: SampleTime(0),
        body: Event::midi1(0xB3, 7, 127),
    };
    let cut = peak(&mut e, &[ch4]);
    let db = 20.0 * (cut / open).log10();
    assert!((db - -20.0).abs() < 1.0, "{open} -> {cut}: {db} dB");
}

/// An attack route into a modulation envelope stretches that envelope's
/// attack per voice with the amplitude attack's law: velocity 0.5 at
/// intensity 1 halves a 100 ms rise, so 60 ms in its pitch route is at the
/// top (an octave) while a full-velocity voice is still rising.
/// One zone whose envelope 0 rises over 100 ms and bends pitch up an octave,
/// its attack timed by `source`.
fn a_rise_timed_by(store: &mut Store, source: kontra_engine::ir::Source) -> Plan {
    use kontra_engine::ir::{
        Breakpoint, Breakpoints, EnvStage, Mod, ModRoute, ParamAddr, RouteLaw, Source,
    };
    let route = |kind| Mod {
        name: String::new(),
        slot: 0,
        target: 0,
        bypass: false,
        route: kind,
    };
    let mut plan = Plan::new(vec![zone(store, 1.0)], 8);
    plan.groups[0].envelopes = vec![Breakpoints {
        start: 0.0,
        points: vec![Breakpoint {
            ms: 100.0,
            level: 1.0,
            curve: 0.0,
        }],
        sustain: Some(0),
        loop_from: None,
        stages: false,
    }];
    plan.groups[0].mods = vec![
        route(ModRoute::new(Source::Envelope(0), ParamAddr::Pitch, 1.0).span(12.0)),
        route(
            ModRoute::new(
                source,
                ParamAddr::EnvelopeStage {
                    envelope: Some(0),
                    stage: EnvStage::Attack,
                },
                1.0,
            )
            .law(RouteLaw::Time(kontra_engine::ir::TimeScale::Linear {
                power: 1,
            })),
        ),
    ];
    plan
}

/// Runs `e` to `ms` and returns each sounding voice's bend over one block,
/// semitones above its key's own pitch (`keys` in voice order).
fn bends_at(e: &mut Engine, ms: u64, keys: &[u8]) -> Vec<f64> {
    while e.now().0 < u64::from(RATE) * ms / 1000 {
        level(e, &[]);
    }
    let from: Vec<f64> = e.voices().map(|(_, p, _)| p).collect();
    level(e, &[]);
    let to = e.voices().map(|(_, p, _)| p);
    (from.iter().zip(to).zip(keys))
        .map(|((a, b), &k)| 12.0 * ((b - a) / 256.0).log2() - (f64::from(k) - 60.0))
        .collect()
}

#[test]
fn an_attack_route_stretches_a_modulation_envelopes_attack() {
    let semitones_at_60_ms = |velocity| {
        let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
        let plan = a_rise_timed_by(&mut store, kontra_engine::ir::Source::Velocity);
        let mut e = Engine::new(Arc::new(plan), store.client(), RATE);
        level(&mut e, &[on(60, velocity)]);
        bends_at(&mut e, 60, &[60])[0]
    };
    let soft = semitones_at_60_ms(0.5);
    assert!(
        (soft - 12.0).abs() < 0.1,
        "a 50 ms rise is at the top: {soft}"
    );
    let hard = semitones_at_60_ms(1.0);
    // Measured across 3,072..3,328 frames (midpoint 3,200 = 66.67 ms into 100 ms rise).
    assert!(
        (hard - 12.0 * (3200.0 / 4800.0)).abs() < 0.2,
        "a 100 ms rise at 64..69.3 ms is ~8.0 st: {hard}"
    );
}

#[test]
fn a_controller_times_the_next_attack_not_the_rising_one() {
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    let plan = a_rise_timed_by(&mut store, kontra_engine::ir::Source::Controller(1));
    let mut e = Engine::new(Arc::new(plan), store.client(), RATE);
    level(&mut e, &[cc(1, 127), on(60, 1.0)]);
    bends_at(&mut e, 30, &[60]);
    level(&mut e, &[cc(1, 64), on(72, 1.0)]);
    // Read 3,072..3,328 frames in (midpoint 3,200 = 66.67 ms): the first voice
    // is ~66.7 ms into its 100 ms rise; the next started at 1,792 (37.3 ms), so
    // ~29.3 ms into 50.4 ms. Re-timed live, the first would sit at the top (12).
    let [first, next] = bends_at(&mut e, 60, &[60, 72])[..] else {
        panic!("two voices");
    };
    assert!(
        (first - 12.0 * (3200.0 / 4800.0)).abs() < 0.2,
        "the rising voice keeps its 100 ms: {first}"
    );
    let x = (3200.0 - 1792.0) / 48.0 / (100.0 * 64.0 / 127.0);
    assert!(
        (next - 12.0 * x).abs() < 0.2,
        "the next note rises over 50 ms: {next}"
    );
}

#[test]
fn an_envelope_timing_its_own_attack_renders() {
    use kontra_engine::ir::{EnvStage, ModRoute, ParamAddr, RouteLaw, Source};
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    let mut plan = a_rise_timed_by(&mut store, Source::Envelope(0));
    // A second envelope and the first time each other's attack too.
    let rise = plan.groups[0].envelopes[0].clone();
    plan.groups[0].envelopes.push(rise);
    let mut cross = plan.groups[0].mods[1].clone();
    cross.route = ModRoute::new(
        Source::Envelope(1),
        ParamAddr::EnvelopeStage {
            envelope: Some(0),
            stage: EnvStage::Attack,
        },
        1.0,
    )
    .law(RouteLaw::Time(kontra_engine::ir::TimeScale::Linear {
        power: 1,
    }));
    plan.groups[0].mods.push(cross);
    let mut e = Engine::new(Arc::new(plan), store.client(), RATE);
    level(&mut e, &[on(60, 1.0)]);
    // Read at note-on, an envelope is its start level (0 here), which
    // shortens the rise to nothing: the bend is at the top at once.
    let bend = bends_at(&mut e, 10, &[60])[0];
    assert!((bend - 12.0).abs() < 0.1, "{bend}");
}

/// A foreign machine that records the knob moves it is given.
#[derive(Debug)]
struct Knobbed(std::sync::mpsc::Sender<(i32, f64, f64)>);

struct KnobMachine(std::sync::mpsc::Sender<(i32, f64, f64)>);

impl kontra_vm::Foreign for Knobbed {
    fn machine(&self) -> Box<dyn kontra_vm::Machine> {
        Box::new(KnobMachine(self.0.clone()))
    }
    fn controls(&self) -> &[String] {
        &[]
    }
}

impl kontra_vm::Machine for KnobMachine {
    fn start(&mut self, _: u32, _: u64) -> Option<kontra_vm::CoId> {
        None
    }
    fn run(&mut self, _: kontra_vm::CoId, _: &mut dyn kontra_vm::HostApi) -> kontra_vm::Step {
        kontra_vm::Step::Done
    }
    fn cancel(&mut self, _: kontra_vm::CoId) {}
    fn context(&self, _: kontra_vm::CoId) -> Option<u64> {
        None
    }
    fn is_running(&self, _: &dyn Fn(u64) -> bool) -> bool {
        false
    }
    fn spawned(&mut self) -> Option<(kontra_vm::CoId, Option<u64>)> {
        None
    }
    fn faults(&self) -> kontra_vm::Faults {
        kontra_vm::Faults::default()
    }
    fn control(&mut self, _: i32, _: f64, _: u64) -> Option<kontra_vm::CoId> {
        None
    }
    fn control_has_route_base(&self, id: i32) -> bool {
        id == 7
    }
    fn control_mod(&mut self, id: i32, scale: f64, m: f64, _: u64) -> Option<kontra_vm::CoId> {
        let _ = self.0.send((id, scale, m));
        None
    }
}

/// Routes onto one script knob add (a multiplicative one apart), the knob
/// moves once per change of the sums and not while they hold still.
#[test]
fn routes_onto_one_script_knob_move_it_once_with_their_sums() {
    use kontra_engine::{Callbacks, Controls, EnginePars, Executable, KnobModPlan, ScriptPlan};
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    let mut plan = Plan::new(vec![zone(&mut store, 0.5)], 8);
    let (sender, moves) = std::sync::mpsc::channel();
    plan.scripts.push(ScriptPlan {
        executable: Executable::Foreign(Arc::new(Knobbed(sender))),
        callbacks: Callbacks::default(),
        coroutines: 4,
        data: vec![],
        text_data: vec![],
        source_folder: None,
        library_folder: None,
        rc_folder: None,
        factory_folder: None,
        restore: vec![],
        restore_texts: vec![],
        controls: Controls::default(),
        module_pars: EnginePars::default(),
        view: None,
        links: vec![],
        reverb_laws: ir::ReverbControls::from_fn(|_| ir::Law::Linear { lo: 0.0, hi: 1.0 }),
        reverb_networks: vec![],
        lfo_units: vec![],
        warp_modes: vec![],
        mod_kinds: vec![],
        knobs: vec![],
        files: None,
        arrays: Vec::new(),
        hears_own_releases: false,
        held_release_ends_children: false,
        midi_channel: None,
    });
    let blend = |cc: u8, amount: f32| ir::Blend {
        base: 0.0,
        terms: vec![ir::Term {
            input: ir::Transfer {
                source: ir::Source::Controller(cc),
                ..Default::default()
            },
            amount,
            factors: vec![],
        }],
    };
    // Controllers 1 and 2 add onto knob 7; 3 scales knob 7; 4 moves knob 8.
    plan.knob_blends = vec![blend(1, 1.0), blend(2, 1.0), blend(3, 1.0), blend(4, 1.0)];
    let knob = |id, source, scale| KnobModPlan {
        slot: 0,
        id,
        source: ir::Source::Blend(source),
        scale,
    };
    // Knob 7 starts with a nonzero additive and multiplicative route.
    plan.knob_blends[0].base = 0.5;
    plan.knob_blends[2].base = -0.5;
    plan.knob_blends[3].base = 0.25;
    plan.knob_mods = vec![
        knob(7, 0, false),
        knob(8, 3, false),
        knob(7, 1, false),
        knob(7, 2, true),
    ];
    let mut engine = Engine::new(Arc::new(plan), store.client(), RATE);
    let mut all: Vec<(i32, f64, f64)> = Vec::new();
    let at = |all: &mut Vec<_>| {
        all.extend(moves.try_iter());
        all.len()
    };
    assert_eq!(at(&mut all), 1, "loading moves only the unsaved knob");
    assert_eq!(all.pop(), Some((8, 0.0, 0.25)));
    // Both controllers arrive at the start of the first rendered block.
    // The loaded offset is already in the saved value, so only the two
    // live contributions should be forwarded.
    level(&mut engine, &[cc(1, 127), cc(2, 127)]);
    assert_eq!(at(&mut all), 1);
    let (id, scale, add) = all[0];
    assert_eq!(id, 7);
    assert!(
        (add - 2.0).abs() < 1e-3 && scale.abs() < 1e-3,
        "{scale} {add}"
    );
    level(&mut engine, &[]);
    assert_eq!(at(&mut all), 1, "unchanged routes do not move the knob");
    // The multiplicative controller moves the same knob's scale alone.
    level(&mut engine, &[cc(3, 127)]);
    assert_eq!(at(&mut all), 2);
    let (id, scale, add) = all[1];
    assert_eq!(id, 7);
    assert!(
        (scale - 1.0).abs() < 1e-3 && (add - 2.0).abs() < 1e-3,
        "{scale} {add}"
    );
    // Returning both kinds of route to their loaded readings restores the
    // saved position, even though their absolute readings are nonzero.
    level(&mut engine, &[cc(1, 0), cc(2, 0), cc(3, 0)]);
    assert_eq!(at(&mut all), 3);
    assert_eq!(all[2], (7, 0.0, 0.0));
    // The default knob continues to receive its full route position.
    level(&mut engine, &[cc(4, 127)]);
    assert_eq!(at(&mut all), 4);
    assert!((all[3].2 - 1.25).abs() < 1e-3);
    level(&mut engine, &[cc(4, 0)]);
    assert_eq!(at(&mut all), 5);
    assert_eq!(all[4], (8, 0.0, 0.25));
}

#[test]
fn zone_envelope_ramps_volume_respects_speed_lock_and_skips_zones_without_it() {
    use kontra_engine::ir::{
        Curve, Mod, ModRoute, ParamAddr, RouteLaw, Source, Transfer, ZoneEnvelope, ZonePoint,
    };
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();

    // Zone 0 (key 60): has a zone envelope in slot 4 ramping -1 -> +1 over 4800 frames,
    // routed through a linear shaper table [0.0, 1.0] to volume.
    let mut z_with = Zone::new(region(&mut store, 1.0, 48_000).unwrap(), 60, RATE);
    z_with.keys = 60..=72;
    z_with.envelopes.push(ZoneEnvelope {
        slot: 4,
        points: vec![
            ZonePoint {
                frame: 0,
                value: -1.0,
                curve: 0.0,
            },
            ZonePoint {
                frame: 4800,
                value: 1.0,
                curve: 0.0,
            },
        ],
        loop_range: None,
        speed_lock: false,
    });

    // Zone 1 (key 48): in the same group, WITHOUT a matching zone envelope; must play at unity.
    let mut z_without = Zone::new(region(&mut store, 1.0, 48_000).unwrap(), 48, RATE);
    z_without.keys = 48..=48;

    let mut plan = Plan::new(vec![z_with, z_without], 8);
    plan.groups[0].shapers = vec![Transfer {
        source: Source::ZoneEnvelope(4),
        table: vec![0.0, 1.0],
        stepped: false,
        smooth_s: 0.0,
    }];
    plan.groups[0].mods = vec![Mod {
        name: String::from("ZENV"),
        slot: 20,
        target: 0,
        bypass: false,
        route: ModRoute::new(Source::Shaped(0), ParamAddr::Volume, 1.0)
            .law(RouteLaw::Gain(Curve::Depth { power: 1 })),
    }];

    // Unpitched (speed_lock = false): key 72 (+12 st) advances at 1 frame/sample,
    // so after 2400 output frames it is at ~0.5 gain, reaching ~1.0 by 5600 frames.
    let mut e = Engine::new(Arc::new(plan.clone()), store.client(), RATE);
    let mut out = vec![[0.0f32; 2]; 6000];
    e.process(&mut out, &[on(72, 1.0)]);
    assert!(out[10][0] < 0.05, "starts muted: {}", out[10][0]);
    assert!(
        (out[2560][0] - 0.5).abs() < 0.1,
        "mid ramp unpitched: {}",
        out[2560][0]
    );
    assert!(
        (out[5800][0] - 1.0).abs() < 0.02,
        "reaches unity: {}",
        out[5800][0]
    );

    // Pitch-locked (speed_lock = true): key 72 (+12 st, 2x playback rate) reaches
    // sample frame 4800 after only 2400 output frames!
    let mut locked_plan = plan.clone();
    locked_plan.zones[0].envelopes[0].speed_lock = true;
    let mut e_locked = Engine::new(Arc::new(locked_plan), store.client(), RATE);
    let mut out_locked = vec![[0.0f32; 2]; 4000];
    e_locked.process(&mut out_locked, &[on(72, 1.0)]);
    assert!(
        out_locked[3000][0] > 0.95,
        "speed_lock advances at 2x on +12st: {}",
        out_locked[3000][0]
    );

    // Zone without a matching zone envelope ignores the route and sounds at unity immediately.
    let mut e_none = Engine::new(Arc::new(plan), store.client(), RATE);
    let mut out_none = vec![[0.0f32; 2]; 512];
    e_none.process(&mut out_none, &[on(48, 1.0)]);
    assert!(
        (out_none[10][0] - 1.0).abs() < 0.02,
        "missing zone envelope skips route: {}",
        out_none[10][0]
    );
}

#[test]
fn zone_envelope_sets_lfo_phase_at_onset_and_moves_its_rate_live() {
    use kontra_engine::ir::{
        Clock, Curve, Lfo, LfoParam, Mod, ModRoute, ParamAddr, Rate, RouteLaw, Source, Wave,
        ZoneEnvelope, ZonePoint,
    };

    let levels = |speed_lock, source, phase| {
        let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
        let mut z = zone(&mut store, 1.0);
        z.region.start = 2400;
        z.envelopes.push(ZoneEnvelope {
            slot: 4,
            points: vec![
                ZonePoint {
                    frame: 0,
                    value: 0.0,
                    curve: 0.0,
                },
                ZonePoint {
                    frame: 2400,
                    value: 1.0,
                    curve: 0.0,
                },
                ZonePoint {
                    frame: 2464,
                    value: 0.0,
                    curve: 0.0,
                },
            ],
            loop_range: None,
            speed_lock,
        });
        let mut plan = Plan::new(vec![z], 8);
        plan.groups[0].lfos = vec![Lfo {
            wave: Wave::Sine,
            rate: Rate::Hz(20.0),
            phase: 0.0,
            fade_ms: 0.0,
            clock: Clock::Voice,
        }];
        let route = |kind| Mod {
            name: String::new(),
            slot: 0,
            target: 0,
            bypass: false,
            route: kind,
        };
        plan.groups[0].mods = vec![
            route(
                ModRoute::new(Source::Lfo(0), ParamAddr::Volume, 1.0)
                    .law(RouteLaw::Gain(Curve::Depth { power: 1 })),
            ),
            route(if phase {
                ModRoute::new(
                    source,
                    ParamAddr::LfoParam {
                        lfo: 0,
                        param: LfoParam::Phase,
                    },
                    0.25,
                )
            } else {
                ModRoute::new(
                    source,
                    ParamAddr::LfoParam {
                        lfo: 0,
                        param: LfoParam::Rate,
                    },
                    1.0,
                )
                .law(RouteLaw::Range([0.0, 100.0]))
            }),
        ];
        let mut e = Engine::new(Arc::new(plan), store.client(), RATE);
        [level(&mut e, &[on(60, 1.0)])[0], level(&mut e, &[])[0]]
    };

    for speed_lock in [false, true] {
        // The phase is read once at onset: the envelope is 1 there, like
        // Constant, even though it reads 0 at frame zero and again after the
        // voice advances 64 frames.
        let got = levels(speed_lock, Source::ZoneEnvelope(4), true);
        let want = levels(speed_lock, Source::Constant, true);
        for (got, want) in got.into_iter().zip(want) {
            assert!(
                (got - want).abs() < 0.001,
                "phase, speed lock={speed_lock}: {got} vs {want}"
            );
        }
        // The rate follows a live source (#128): once the envelope falls to 0
        // the LFO slows, so the voice no longer matches a fixed Constant rate.
        let got = levels(speed_lock, Source::ZoneEnvelope(4), false);
        let want = levels(speed_lock, Source::Constant, false);
        assert!(
            (got[1] - want[1]).abs() > 0.01,
            "rate, speed lock={speed_lock}: a live envelope must move the rate: {got:?} vs {want:?}"
        );
    }
}

#[test]
fn zone_envelope_times_attacks_at_onset_and_release_at_note_off() {
    use kontra_engine::ir::{
        EnvStage, Mod, ModRoute, ParamAddr, RouteLaw, Source, TimeScale, ZoneEnvelope, ZonePoint,
    };

    for speed_lock in [false, true] {
        for start in [0, 2400] {
            let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
            let mut plan = a_rise_timed_by(&mut store, Source::ZoneEnvelope(4));
            plan.zones[0].region.start = start;
            plan.zones[0].envelopes.push(ZoneEnvelope {
                slot: 4,
                points: vec![
                    ZonePoint {
                        frame: 0,
                        value: -1.0,
                        curve: 0.0,
                    },
                    ZonePoint {
                        frame: 4800,
                        value: 1.0,
                        curve: 0.0,
                    },
                ],
                loop_range: None,
                speed_lock,
            });
            let mut e = Engine::new(Arc::new(plan.clone()), store.client(), RATE);
            level(&mut e, &[on(60, 1.0)]);
            let bend = bends_at(&mut e, 10, &[60])[0];
            if start == 0 {
                assert!((bend - 12.0).abs() < 0.1, "zero onset: {bend}");
            } else {
                // Measured across 512..768 frames (midpoint 640 = 13.33 ms into 50 ms rise).
                assert!(
                    (bend - 12.0 * (640.0 / 2400.0)).abs() < 0.2,
                    "half onset: {bend}"
                );
            }

            let route = |kind| Mod {
                name: String::new(),
                slot: 0,
                target: 0,
                bypass: false,
                route: kind,
            };
            plan.groups[0].mods = vec![route(
                ModRoute::new(
                    Source::ZoneEnvelope(4),
                    ParamAddr::EnvelopeStage {
                        envelope: None,
                        stage: EnvStage::Attack,
                    },
                    1.0,
                )
                .law(RouteLaw::Time(TimeScale::Linear { power: 1 })),
            )];
            plan.groups[0].envelope.attack = 4800;
            let mut e = Engine::new(Arc::new(plan.clone()), store.client(), RATE);
            let attack = level(&mut e, &[on(60, 1.0)])[0];
            if start == 0 {
                assert!(attack > 0.95, "zero onset attack: {attack}");
            } else {
                assert!(
                    (attack - 128.0 / 2400.0).abs() < 0.01,
                    "half onset attack: {attack}"
                );
            }

            plan.groups[0].mods = vec![route(
                ModRoute::new(
                    Source::ZoneEnvelope(4),
                    ParamAddr::EnvelopeStage {
                        envelope: None,
                        stage: EnvStage::Release,
                    },
                    1.0,
                )
                .law(RouteLaw::Time(TimeScale::Linear { power: 1 })),
            )];
            plan.groups[0].envelope.attack = 0;
            plan.groups[0].envelope.release = 4800;
            let mut e = Engine::new(Arc::new(plan), store.client(), RATE);
            level(&mut e, &[on(60, 1.0)]);
            let release = level(&mut e, &[off(60)])[0];
            // Release routes read live at note-off: one 256-frame block in,
            // the ramp reads its value at `start + 256`, so the release
            // lasts `start + 256` frames; the level is 128 frames into it.
            let want = 1.0 - 128.0 / (start as f32 + 256.0);
            assert!(
                (release - want).abs() < 0.01,
                "onset {start} release: {release} vs {want}"
            );
        }
    }
}

#[test]
fn negative_depth_on_volume_and_intensity_inverts_without_boosting() {
    use kontra_engine::ir::{Curve, Mod, ModRoute, ParamAddr, RouteLaw, Source};
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    let mut plan = Plan::new(vec![zone(&mut store, 0.5)], 8);
    plan.groups[0].mods = vec![Mod {
        name: "INV_VOL".into(),
        slot: 0,
        target: 0,
        bypass: false,
        route: ModRoute::new(Source::Controller(1), ParamAddr::Volume, -1.0)
            .law(RouteLaw::Gain(Curve::Depth { power: 3 })),
    }];
    let mut e = Engine::new(Arc::new(plan), store.client(), RATE);
    // At CC=0, inverted source is 1.0 -> unity gain (0.5), never boosted!
    let [low, _] = level(&mut e, &[cc(1, 0), on(60, 1.0)]);
    assert!((low - 0.5).abs() < 1e-3, "CC=0 expected 0.5, got {low}");
    // At CC=127, inverted source is 0.0 -> settles to silence after click-guard ramp!
    level(&mut e, &[cc(1, 127)]);
    for _ in 0..10 {
        level(&mut e, &[]);
    }
    let [high, _] = level(&mut e, &[]);
    assert!(high < 1e-3, "CC=127 expected silence, got {high}");

    // Negative Intensity route on an LFO scaling volume: CC=0 -> 1× depth (not 2×), CC=127 -> 0× depth.
    let mut plan = Plan::new(vec![zone(&mut store, 0.5)], 8);
    plan.groups[0].lfos = vec![kontra_engine::ir::Lfo {
        wave: kontra_engine::ir::Wave::Square { width: 0.0 },
        rate: kontra_engine::ir::Rate::Hz(1.0),
        phase: 0.0,
        fade_ms: 0.0,
        clock: kontra_engine::ir::Clock::Voice,
    }];
    plan.groups[0].mods = vec![
        Mod {
            name: "LFO_VOL".into(),
            slot: 0,
            target: 0,
            bypass: false,
            route: ModRoute::new(Source::Lfo(0), ParamAddr::Volume, 0.5)
                .law(RouteLaw::Gain(Curve::Depth { power: 1 })),
        },
        Mod {
            name: "INV_INT".into(),
            slot: 1,
            target: 0,
            bypass: false,
            route: ModRoute::new(
                Source::Controller(1),
                ParamAddr::RouteIntensity { of: Source::Lfo(0) },
                -1.0,
            ),
        },
    ];
    let mut e = Engine::new(Arc::new(plan), store.client(), RATE);
    // Square width 0.0 outputs -1.0 -> unit = 0.0.
    // With CC=0, inverted scale = 1.0 (never boosted to 2.0!) -> intensity 0.5 -> gain 0.5 -> output 0.25.
    let [at_zero, _] = level(&mut e, &[cc(1, 0), on(60, 1.0)]);
    assert!((at_zero - 0.25).abs() < 1e-3, "{at_zero}");
    // With CC=127, inverted scale = 0.0 -> intensity 0.0 -> gain 1.0 -> output 0.5.
    level(&mut e, &[cc(1, 127)]);
    for _ in 0..10 {
        level(&mut e, &[]);
    }
    let [at_max, _] = level(&mut e, &[]);
    assert!((at_max - 0.5).abs() < 1e-3, "{at_max}");
}

/// A controller learnt onto a group's Release knob: it sets the knob between
/// its two ends, for the notes already held too, and the knob stays there.
#[test]
fn a_controller_tied_to_a_release_knob_sets_it_and_it_stays() {
    use kontra_engine::ir::{GroupKnob, KnobLink, Mod, ModRoute};
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    let mut plan = Plan::new(vec![zone(&mut store, 0.5)], 8);
    plan.groups[0].envelope.release = 48; // 1 ms
    plan.groups[0].mods = vec![Mod {
        name: "ENV_AHDSR".into(),
        slot: 0,
        target: 0,
        bypass: false,
        route: ModRoute::AMP_ENVELOPE,
    }];
    plan.knob_links = vec![(
        0,
        KnobLink {
            cc: 83,
            knob: GroupKnob::Release,
            slot: 0,
            from: 0.0,
            to: 0.5,
        },
    )];
    let mut e = Engine::new(Arc::new(plan), store.client(), RATE);
    // How loud a note still is 8 ms after its key went up.
    let mut tail = |before: &[Timed<Event>], held: &[Timed<Event>]| {
        level(&mut e, before);
        level(&mut e, &[on(60, 1.0)]);
        level(&mut e, held);
        level(&mut e, &[off(60)]);
        let [left, _] = level(&mut e, &[]);
        for _ in 0..1000 {
            level(&mut e, &[]);
        }
        left
    };
    assert!(tail(&[], &[]) < 1e-3, "the saved 1 ms until it moves");
    assert!(
        tail(&[cc(83, 127)], &[]) > 0.1,
        "half way up, set before the note"
    );
    assert!(tail(&[], &[]) > 0.1, "the knob stays where it was set");
    assert!(tail(&[], &[cc(83, 0)]) < 1e-3, "set under a held note");
    assert!(tail(&[cc(82, 127)], &[]) < 1e-3, "another controller");
}

/// A held note whose release a route modulates takes a knob moved under it as
/// a later note does: modulated once, at its key-up.
#[test]
fn a_release_knob_moved_under_a_held_note_is_modulated_once() {
    use kontra_engine::ir::{
        EnvStage, GroupKnob, KnobLink, Mod, ModRoute, ParamAddr, RouteLaw, Source, TimeScale,
    };
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    let mut plan = Plan::new(vec![zone(&mut store, 0.5)], 8);
    plan.groups[0].envelope.release = 48; // 1 ms
    let release = ParamAddr::EnvelopeStage {
        envelope: None,
        stage: EnvStage::Release,
    };
    let halved = ModRoute::new(Source::Controller(1), release, 1.0)
        .law(RouteLaw::Time(TimeScale::Linear { power: 1 }));
    plan.groups[0].mods = [("ENV_AHDSR", ModRoute::AMP_ENVELOPE), ("CC_REL", halved)]
        .map(|(name, route)| Mod {
            name: name.into(),
            slot: 0,
            target: 0,
            bypass: false,
            route,
        })
        .into();
    let link = KnobLink {
        cc: 83,
        knob: GroupKnob::Release,
        slot: 0,
        from: 0.0,
        to: 0.4,
    };
    plan.knob_links = vec![(0, link)];
    let plan = Arc::new(plan);
    // How loud a note still is a while after its key went up.
    let tail = |amount: u8, before: &[Timed<Event>], held: &[Timed<Event>]| {
        let mut e = Engine::new(Arc::clone(&plan), store.client(), RATE);
        level(&mut e, &[cc(1, amount)]);
        level(&mut e, before);
        level(&mut e, &[on(60, 1.0)]);
        level(&mut e, held);
        level(&mut e, &[off(60)]);
        (0..4).fold(0.0, |_, _| level(&mut e, &[])[0])
    };
    let moved = [cc(83, 127)];
    let (half, whole) = (tail(64, &moved, &[]), tail(127, &moved, &[]));
    assert!(half > 0.01 && half < whole * 0.9, "{half} {whole}");
    let held = tail(64, &[], &moved);
    assert!((held - half).abs() < 1e-3, "{held}, not {half}");
}

#[test]
fn live_release_modulation_reads_cc_and_release_velocity_at_note_off() {
    use kontra_engine::ir::{EnvStage, Mod, ModRoute, ParamAddr, RouteLaw, Source, TimeScale};
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    let mut plan = Plan::new(vec![zone(&mut store, 0.5)], 8);
    plan.groups[0].envelope.release = 48_000; // 1 s
    plan.groups[0].mods = vec![Mod {
        name: "CC_REL".into(),
        slot: 0,
        target: 0,
        bypass: false,
        route: ModRoute::new(
            Source::Controller(1),
            ParamAddr::EnvelopeStage {
                envelope: None,
                stage: EnvStage::Release,
            },
            1.0,
        )
        .law(RouteLaw::Time(TimeScale::Linear { power: 1 })),
    }];
    let mut e = Engine::new(Arc::new(plan), store.client(), RATE);
    // Start note with CC1 = 127 (would be 1 s release), then drop CC1 to 0 BEFORE note-off!
    level(&mut e, &[cc(1, 127), on(60, 1.0)]);
    level(&mut e, &[cc(1, 0), off(60)]);
    // Live note-off evaluation reads CC1=0 -> 0 ms release -> immediately silent on next block!
    let [after, _] = level(&mut e, &[]);
    assert_eq!(
        after, 0.0,
        "expected immediate silence after CC1=0 note-off"
    );

    // ReleaseVelocity drives release routes via Event::NoteOffVelocity.
    let mut plan = Plan::new(vec![zone(&mut store, 0.5)], 8);
    plan.groups[0].envelope.release = 48_000; // 1 s
    plan.groups[0].mods = vec![Mod {
        name: "RVEL_REL".into(),
        slot: 0,
        target: 0,
        bypass: false,
        route: ModRoute::new(
            Source::ReleaseVelocity,
            ParamAddr::EnvelopeStage {
                envelope: None,
                stage: EnvStage::Release,
            },
            1.0,
        )
        .law(RouteLaw::Time(TimeScale::Linear { power: 1 })),
    }];
    let mut e = Engine::new(Arc::new(plan), store.client(), RATE);
    let note_off_vel = |key, vel| Timed {
        at: SampleTime(0),
        body: Event::NoteOffVelocity(
            kontra_engine::HostPattern {
                port: -1,
                channel: -1,
                key,
                id: -1,
                clap: false,
            },
            vel,
        ),
    };
    level(&mut e, &[on(60, 1.0)]);
    level(&mut e, &[note_off_vel(60, 0.0)]);
    let [fast_off, _] = level(&mut e, &[]);
    assert_eq!(fast_off, 0.0, "release velocity 0 cuts release to 0 ms");

    level(&mut e, &[on(62, 1.0)]);
    level(&mut e, &[note_off_vel(62, 1.0)]);
    for _ in 0..20 {
        level(&mut e, &[]);
    }
    let [slow_off, _] = level(&mut e, &[]);
    assert!(
        slow_off > 0.2,
        "release velocity 1 keeps full 1 s tail: {slow_off}"
    );
}

#[test]
fn amp_envelope_bypass_muted_group_and_sustain_modulation() {
    use kontra_engine::ir::{Curve, EnvStage, Mod, ModRoute, ParamAddr, RouteLaw, Source};
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();

    // Bypassed primary amp envelope falls back to Ahdsr::GATE (ignores 1 s attack).
    let mut plan = Plan::new(vec![zone(&mut store, 0.5)], 8);
    plan.groups[0].envelope.attack = 48_000;
    plan.groups[0].mods = vec![Mod {
        name: "AMP_ENV".into(),
        slot: 0,
        target: 0,
        bypass: true,
        route: ModRoute::AMP_ENVELOPE,
    }];
    let mut e = Engine::new(Arc::new(plan), store.client(), RATE);
    let [bypassed, _] = level(&mut e, &[on(60, 1.0)]);
    assert!(
        (bypassed - 0.5).abs() < 1e-3,
        "bypassed amp env should hit full level at once: {bypassed}"
    );

    // Muted group produces silence while retaining its zones in the plan.
    let mut plan = Plan::new(vec![zone(&mut store, 0.5)], 8);
    plan.groups[0].muted = true;
    assert_eq!(plan.zones.len(), 1);
    let mut e = Engine::new(Arc::new(plan), store.client(), RATE);
    let [muted, _] = level(&mut e, &[on(60, 1.0)]);
    assert_eq!(muted, 0.0);

    // Sustain modulation scales amp sustain level by Curve::Depth { power: 3 }.
    let mut plan = Plan::new(vec![zone(&mut store, 0.5)], 8);
    plan.groups[0].envelope.attack = 0;
    plan.groups[0].envelope.hold = 0;
    plan.groups[0].envelope.decay = 0;
    plan.groups[0].envelope.sustain = 1.0;
    plan.groups[0].mods = vec![Mod {
        name: "VEL_SUS".into(),
        slot: 0,
        target: 0,
        bypass: false,
        route: ModRoute::new(
            Source::Velocity,
            ParamAddr::EnvelopeStage {
                envelope: None,
                stage: EnvStage::Sustain,
            },
            1.0,
        )
        .law(RouteLaw::Gain(Curve::Depth { power: 3 })),
    }];
    let mut e = Engine::new(Arc::new(plan), store.client(), RATE);
    let [sustain_level, _] = level(&mut e, &[on(60, 0.5)]);
    // 0.5 (zone) * 0.5^3 (sustain) = 0.0625
    assert!((sustain_level - 0.0625).abs() < 2e-3, "{sustain_level}");
}

#[test]
fn random_lfo_varies_across_same_key_notes_for_voice_clock_and_syncs_for_free() {
    use kontra_engine::ir::{
        Clock, Curve, Lfo, Mod, ModRoute, ParamAddr, Rate, RouteLaw, Source, Wave,
    };
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();

    // Voice clock: repeated hits on the same key get distinct per-note seeds.
    let mut plan = Plan::new(vec![zone(&mut store, 1.0)], 8);
    plan.groups[0].lfos = vec![Lfo {
        wave: Wave::Random,
        rate: Rate::Hz(1.0),
        phase: 0.0,
        fade_ms: 0.0,
        clock: Clock::Voice,
    }];
    plan.groups[0].mods = vec![Mod {
        name: "RND_LFO".into(),
        slot: 0,
        target: 0,
        bypass: false,
        route: ModRoute::new(Source::Lfo(0), ParamAddr::Volume, 1.0)
            .law(RouteLaw::Gain(Curve::Depth { power: 1 })),
    }];
    let mut e = Engine::new(Arc::new(plan), store.client(), RATE);
    let mut hits = Vec::new();
    for _ in 0..4 {
        let [v, _] = level(&mut e, &[on(60, 1.0)]);
        hits.push(v);
        level(&mut e, &[off(60)]);
        for _ in 0..4 {
            level(&mut e, &[]);
        }
    }
    assert!(
        hits.windows(2).any(|w| (w[0] - w[1]).abs() > 1e-3),
        "Voice-clock Random LFO should vary on repeated same-key notes: {hits:?}"
    );

    // Free clock: two simultaneous notes on different keys read the same LFO sample.
    let mut plan = Plan::new(vec![zone(&mut store, 0.5)], 8);
    plan.groups[0].lfos = vec![Lfo {
        wave: Wave::Random,
        rate: Rate::Hz(1.0),
        phase: 0.0,
        fade_ms: 0.0,
        clock: Clock::Free,
    }];
    plan.groups[0].mods = vec![Mod {
        name: "RND_FREE".into(),
        slot: 0,
        target: 0,
        bypass: false,
        route: ModRoute::new(Source::Lfo(0), ParamAddr::Volume, 1.0)
            .law(RouteLaw::Gain(Curve::Depth { power: 1 })),
    }];
    let mut e1 = Engine::new(Arc::new(plan.clone()), store.client(), RATE);
    let mut e2 = Engine::new(Arc::new(plan), store.client(), RATE);
    let [k60, _] = level(&mut e1, &[on(60, 1.0)]);
    let [k72, _] = level(&mut e2, &[on(72, 1.0)]);
    assert!(
        (k60 - k72).abs() < 1e-5,
        "Free-clock Random LFO should match across keys: {k60} vs {k72}"
    );
}

/// Two Free-clock Random LFOs with equal settings are two LFOs: each draws
/// its own sequence.
#[test]
fn equal_free_random_lfos_draw_independently() {
    use kontra_engine::ir::{
        Clock, Curve, Lfo, Mod, ModRoute, ParamAddr, Rate, RouteLaw, Source, Wave,
    };
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    let lfo = Lfo {
        wave: Wave::Random,
        rate: Rate::Hz(1.0),
        phase: 0.0,
        fade_ms: 0.0,
        clock: Clock::Free,
    };
    let reading = |n: u8, store: &mut Store| {
        let mut plan = Plan::new(vec![zone(store, 0.5)], 8);
        plan.groups[0].lfos = vec![lfo, lfo];
        plan.groups[0].mods = vec![Mod {
            name: String::new(),
            slot: 0,
            target: 0,
            bypass: false,
            route: ModRoute::new(Source::Lfo(n), ParamAddr::Volume, 1.0)
                .law(RouteLaw::Gain(Curve::Depth { power: 1 })),
        }];
        let mut e = Engine::new(Arc::new(plan), store.client(), RATE);
        level(&mut e, &[on(60, 1.0)])[0]
    };
    let (first, second) = (reading(0, &mut store), reading(1, &mut store));
    assert!((first - second).abs() > 1e-4, "{first} vs {second}");
}

#[test]
fn k2_compat_attack_scales_linearly_cubed() {
    use kontra_engine::ir::{EnvStage, Mod, ModRoute, ParamAddr, RouteLaw, Source, TimeScale};
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    let mut plan = Plan::new(vec![zone(&mut store, 0.5)], 8);
    plan.groups[0].envelope.attack = 4800; // 100 ms
    plan.groups[0].mods = vec![Mod {
        name: "K2_ATK".into(),
        slot: 0,
        target: 0,
        bypass: false,
        route: ModRoute::new(
            Source::Velocity,
            ParamAddr::EnvelopeStage {
                envelope: None,
                stage: EnvStage::Attack,
            },
            1.0,
        )
        .law(RouteLaw::Time(TimeScale::Linear { power: 3 })),
    }];
    let mut e = Engine::new(Arc::new(plan), store.client(), RATE);
    // Velocity 0.5 -> 0.5^3 = 0.125 -> 12.5 ms = 600 frames.
    let [soft, _] = level(&mut e, &[on(60, 0.5)]);
    assert!((soft - 0.5 * 128.0 / 600.0).abs() < 2e-3, "{soft}");
}

#[test]
fn release_velocity_refreshes_a_pedal_held_voice_without_timed_modulators() {
    use kontra_engine::ir::{Curve, Mod, ModRoute, ParamAddr, RouteLaw, Source};
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    let mut plan = Plan::new(vec![zone(&mut store, 0.5)], 8);
    plan.groups[0].mods = vec![Mod {
        name: String::new(),
        slot: 0,
        target: 0,
        bypass: false,
        route: ModRoute::new(Source::ReleaseVelocity, ParamAddr::Volume, 1.0)
            .law(RouteLaw::Gain(Curve::Depth { power: 1 })),
    }];
    let mut e = Engine::new(Arc::new(plan), store.client(), RATE);
    let [onset, _] = level(&mut e, &[cc(64, 127), on(60, 1.0)]);
    assert!((onset - 0.25).abs() < 0.01, "{onset}");
    let off = Timed {
        at: SampleTime(0),
        body: Event::NoteOffVelocity(
            kontra_engine::HostPattern {
                port: -1,
                channel: -1,
                key: 60,
                id: -1,
                clap: false,
            },
            0.0,
        ),
    };
    level(&mut e, &[off]);
    for _ in 0..10 {
        level(&mut e, &[]);
    }
    let [tail, _] = level(&mut e, &[]);
    assert!(tail.abs() < 0.001, "{tail}");
}

#[test]
fn release_route_uses_each_voices_original_amplitude_release() {
    use kontra_engine::ir::{EnvStage, Mod, ModRoute, ParamAddr, RouteLaw, Source, TimeScale};
    let run = |change_after_start: bool| {
        let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
        let mut plan = Plan::new(vec![zone(&mut store, 0.5)], 8);
        plan.groups[0].envelope.release = RATE / 2;
        plan.groups[0].mods = vec![Mod {
            name: String::new(),
            slot: 0,
            target: 0,
            bypass: false,
            route: ModRoute::new(
                Source::Constant,
                ParamAddr::EnvelopeStage {
                    envelope: None,
                    stage: EnvStage::Release,
                },
                1.0,
            )
            .law(RouteLaw::Time(TimeScale::Linear { power: 1 })),
        }];
        let mut e = Engine::new(Arc::new(plan), store.client(), RATE);
        let mut envelope = e.group_sounds()[0].0;
        envelope.release = RATE / 20;
        if !change_after_start {
            e.set_group_sound(0, envelope, None);
        }
        level(&mut e, &[on(60, 1.0)]);
        if change_after_start {
            e.set_group_sound(0, envelope, None);
        }
        level(&mut e, &[off(60)]);
        for _ in 0..25 {
            level(&mut e, &[]);
        }
        level(&mut e, &[])[0]
    };
    let old = run(true);
    let new = run(false);
    assert!(old > 0.1, "held voice should keep long release: {old}");
    assert!(
        new.abs() < 0.001,
        "new voice should use short release: {new}"
    );
}

#[test]
fn release_counter_is_latched_at_key_up_before_pedal_delay() {
    use kontra_engine::ir::{EnvStage, Mod, ModRoute, ParamAddr, RouteLaw, Source, TimeScale};
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    let mut plan = Plan::new(vec![zone(&mut store, 0.5)], 8);
    plan.groups[0].envelope.release = RATE * 2 / 5;
    plan.groups[0].mods = vec![Mod {
        name: String::new(),
        slot: 0,
        target: 0,
        bypass: false,
        route: ModRoute::new(
            Source::HeldTime { span_ms: 400 },
            ParamAddr::EnvelopeStage {
                envelope: None,
                stage: EnvStage::Release,
            },
            1.0,
        )
        .law(RouteLaw::Time(TimeScale::Linear { power: 1 })),
    }];
    let mut e = Engine::new(Arc::new(plan), store.client(), RATE);
    level(&mut e, &[cc(64, 127), on(60, 1.0)]);
    for _ in 0..18 {
        level(&mut e, &[]);
    }
    level(&mut e, &[off(60)]);
    for _ in 0..40 {
        level(&mut e, &[]);
    }
    level(&mut e, &[cc(64, 0)]);
    for _ in 0..8 {
        level(&mut e, &[]);
    }
    let early = level(&mut e, &[])[0];
    for _ in 0..25 {
        level(&mut e, &[]);
    }
    let middle = level(&mut e, &[])[0];
    for _ in 0..40 {
        level(&mut e, &[]);
    }
    let late = level(&mut e, &[])[0];
    assert!(early > 0.05, "key-up hold should produce a tail: {early}");
    assert!(
        middle > 0.05,
        "pedal delay must not shorten the tail: {middle}"
    );
    assert!(
        late.abs() < 0.001,
        "the key-up release should finish: {late}"
    );
}

#[test]
fn post_amp_waveshaper_sees_amp_scaled_signal() {
    use kontra_engine::ir::{DriveCurve, Effect, EffectKind, Shaper};
    let peak = |amp_split: u8| {
        let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
        let mut plan = Plan::new(vec![Zone::new(sine(&mut store), 60, RATE)], 8);
        plan.groups[0].level.gain = 0.25;
        plan.groups[0].amp_split = amp_split;
        plan.groups[0].inserts = vec![Some(Effect {
            kind: EffectKind::Shaper(Shaper {
                pre_lowpass_hz: None,
                curve: DriveCurve::Soft(1.0),
                lowpass_hz: None,
                highpass_hz: None,
                sections: ir::Sections::NONE,
            }),
            bypass: false,
            output: 1.0,
            dry: 0.0,
        })];
        let mut e = Engine::new(Arc::new(plan), store.client(), RATE);
        let mut out = vec![[0.0f32; 2]; 9600];
        e.process(&mut out, &[on(60, 1.0)]);
        out[4800..].iter().map(|s| s[0].abs()).fold(0.0, f32::max)
    };
    // Pre-amp (split = 1): 0.1 sine clips to 0.64, then * 0.25 = 0.16.
    // Post-amp (split = 0): 0.1 * 0.25 = 0.025, then 4x = 0.1 -> 2*0.1 - 0.01 = 0.19.
    let pre = peak(1);
    let post = peak(0);
    assert!((pre - 0.16).abs() < 0.01, "pre-amp peak {pre}");
    assert!((post - 0.19).abs() < 0.01, "post-amp peak {post}");
}

#[test]
fn post_amp_lofi_noise_stays_unattenuated_during_release_then_stops() {
    use kontra_engine::ir::{Crush, Effect, EffectKind};
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    let mut plan = Plan::new(vec![Zone::new(sine(&mut store), 60, RATE)], 8);
    plan.groups[0].envelope.release = 2400;
    plan.groups[0].amp_split = 0;
    plan.groups[0].inserts = vec![Some(Effect {
        kind: EffectKind::Crush(Crush {
            rate: 1.0,
            bits: 16.0,
            noise: 0.075,
            noise_tone: 1.0,
            converter: None,
        }),
        bypass: false,
        output: 1.0,
        dry: 0.0,
    })];
    let mut e = Engine::new(Arc::new(plan), store.client(), RATE);
    let mut out = vec![[0.0f32; 2]; 4800];
    e.process(&mut out, &[on(60, 1.0)]);
    out.fill([0.0; 2]);
    e.process(&mut out, &[off(60)]);
    // Post-amp Lo-Fi sits after the amp envelope, so its noise floor stays
    // active right up to the end of the 2400-frame release...
    let late_release = out[2100..2350]
        .iter()
        .map(|s| s[0].abs())
        .fold(0.0, f32::max);
    assert!(
        late_release > 0.03,
        "expected post-amp noise {late_release}"
    );
    // ...and drops cleanly to zero once the envelope finishes.
    let after_end = out[2600..3000]
        .iter()
        .map(|s| s[0].abs())
        .fold(0.0, f32::max);
    assert_eq!(after_end, 0.0, "expected voice stopped {after_end}");
}

#[test]
fn gain_slot_stays_on_its_side_of_a_drive_insert() {
    use kontra_engine::ir::{DriveCurve, Effect, EffectKind, Shaper};
    let shaper = Effect {
        kind: EffectKind::Shaper(Shaper {
            pre_lowpass_hz: None,
            curve: DriveCurve::Soft(1.0),
            lowpass_hz: None,
            highpass_hz: None,
            sections: ir::Sections::NONE,
        }),
        bypass: false,
        output: 1.0,
        dry: 0.0,
    };
    let gain = |g: f32| Effect {
        kind: EffectKind::Gain(g),
        bypass: false,
        output: 1.0,
        dry: 0.0,
    };
    let peak = |inserts: Vec<Option<Effect>>, amp_split: u8| {
        let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
        let mut plan = Plan::new(vec![Zone::new(sine(&mut store), 60, RATE)], 8);
        plan.groups[0].amp_split = amp_split;
        plan.groups[0].inserts = inserts;
        let mut e = Engine::new(Arc::new(plan), store.client(), RATE);
        let mut out = vec![[0.0f32; 2]; 9600];
        e.process(&mut out, &[on(60, 1.0)]);
        out[4800..].iter().map(|s| s[0].abs()).fold(0.0, f32::max)
    };
    // Pre-amp: Gain(2.0) before Shaper saturates harder (0.2 * 4 = 0.8 -> 0.96)
    // than Shaper before Gain(2.0) (0.1 -> 0.64, then * 2 = 1.28).
    let pre_gain_before = peak(vec![Some(gain(2.0)), Some(shaper.clone())], 2);
    let pre_gain_after = peak(vec![Some(shaper.clone()), Some(gain(2.0))], 2);
    assert!(
        (pre_gain_before - 0.96).abs() < 0.02,
        "pre gain->shaper {pre_gain_before}"
    );
    assert!(
        (pre_gain_after - 1.28).abs() < 0.02,
        "pre shaper->gain {pre_gain_after}"
    );
    // Post-amp: same ordering holds after amp_split = 0.
    let post_gain_before = peak(vec![Some(gain(2.0)), Some(shaper.clone())], 0);
    let post_gain_after = peak(vec![Some(shaper), Some(gain(2.0))], 0);
    assert!(
        (post_gain_before - 0.96).abs() < 0.02,
        "post gain->shaper {post_gain_before}"
    );
    assert!(
        (post_gain_after - 1.28).abs() < 0.02,
        "post shaper->gain {post_gain_after}"
    );
}

#[test]
fn amp_split_orders_pre_and_post_swap_around_amp_pan() {
    use kontra_engine::ir::{Effect, EffectKind};
    let swap = Effect {
        kind: EffectKind::Invert {
            phase: false,
            swap: true,
        },
        bypass: false,
        output: 1.0,
        dry: 0.0,
    };
    let render = |amp_split: u8| {
        let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
        // Left-only stereo source: [0.5, 0.0].
        let frames = 2048u64;
        let fmt = kontra_stream::SampleFmt {
            encoding: kontra_stream::Encoding::F32,
            channels: 2,
        };
        let bytes: Vec<u8> = (0..frames)
            .flat_map(|_| {
                [0.5f32.to_le_bytes(), 0.0f32.to_le_bytes()]
                    .into_iter()
                    .flatten()
            })
            .collect();
        let key = kontra_stream::BlobKey {
            file: "stereo_left_only".into(),
            offset: frames,
            fmt,
        };
        let sample = store
            .load(
                &key,
                Arc::new(kontra_stream::MemSource::new(fmt, bytes)),
                frames,
                std::slice::from_ref(&(0..frames)),
            )
            .unwrap();
        let reg = kontra_voice::Region {
            mix: None,
            table: None,
            sample,
            start: 0,
            end: frames,
            loops: Default::default(),
            reverse: false,
        };
        let mut plan = Plan::new(vec![Zone::new(reg, 60, RATE)], 8);
        plan.groups[0].level.pan = -1.0; // hard left: keeps L, silences R
        plan.groups[0].amp_split = amp_split;
        plan.groups[0].inserts = vec![Some(swap.clone())];
        let mut e = engine(&store, plan);
        level(&mut e, &[on(60, 1.0)])
    };
    // Pre-amp swap moves L->R before hard-left pan, so output is silent.
    let pre = render(1);
    assert!(
        pre[0].abs() < 1e-4 && pre[1].abs() < 1e-4,
        "pre-amp swap {pre:?}"
    );
    // Post-amp swap moves L->R after hard-left pan, so signal lands on R.
    let post = render(0);
    assert!(
        post[0].abs() < 1e-4 && (post[1] - 0.5).abs() < 0.02,
        "post-amp swap {post:?}"
    );
}

#[test]
fn modulation_cadence_updates_every_64_frames() {
    use kontra_engine::ir::{Clock, Lfo, Mod, ModRoute, ParamAddr, Rate, Source, Wave};
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    let mut plan = Plan::new(vec![zone(&mut store, 1.0)], 8);
    // 137 Hz sine LFO on pitch: at the old 256-frame cadence (187.5 Hz) it stayed
    // frozen for the whole 256-frame block; at 64-frame cadence (750 Hz) it updates
    // 4 times across a single 256-frame block.
    plan.groups[0].lfos = vec![Lfo {
        wave: Wave::Sine,
        rate: Rate::Hz(137.0),
        phase: 0.0,
        fade_ms: 0.0,
        clock: Clock::Voice,
    }];
    plan.groups[0].mods = vec![Mod {
        name: String::new(),
        slot: 0,
        target: 0,
        bypass: false,
        route: ModRoute::new(Source::Lfo(0), ParamAddr::Pitch, 1.0).span(12.0),
    }];
    let mut e = Engine::new(Arc::new(plan), store.client(), RATE);
    let mut out = [[0.0; 2]; 64];
    e.process(&mut out, &[on(60, 1.0)]);
    let mut steps = Vec::with_capacity(4);
    let mut prev_pos = e.voices().next().unwrap().1;
    for _ in 0..4 {
        e.process(&mut out, &[]);
        let pos = e.voices().next().unwrap().1;
        steps.push((pos - prev_pos) / 64.0);
        prev_pos = pos;
    }
    // Every consecutive 64-frame sub-span within one 256-frame block must see a
    // distinct instantaneous pitch step as the 137 Hz LFO sweeps.
    let distinct_transitions = steps
        .windows(2)
        .filter(|w| (w[1] - w[0]).abs() > 1e-3)
        .count();
    assert_eq!(
        distinct_transitions, 3,
        "expected 3 distinct 64-frame pitch transitions across 256 frames, got {distinct_transitions}: {steps:?}"
    );
}

#[test]
fn lfo_phase_offset_is_latched_at_note_on_not_shifted_mid_note() {
    use kontra_engine::ir::{
        Clock, Curve, Lfo, LfoParam, Mod, ModRoute, ParamAddr, Rate, RouteLaw, Source, Wave,
    };
    let make_plan = |store: &mut Store| {
        let mut plan = Plan::new(vec![zone(store, 0.5)], 8);
        plan.groups[0].lfos = vec![Lfo {
            wave: Wave::Sine,
            rate: Rate::Hz(2.0),
            phase: 0.0,
            fade_ms: 0.0,
            clock: Clock::Voice,
        }];
        plan.groups[0].mods = vec![
            Mod {
                name: String::new(),
                slot: 0,
                target: 0,
                bypass: false,
                route: ModRoute::new(Source::Lfo(0), ParamAddr::Volume, 1.0)
                    .law(RouteLaw::Gain(Curve::Depth { power: 1 })),
            },
            Mod {
                name: String::new(),
                slot: 1,
                target: 0,
                bypass: false,
                route: ModRoute::new(
                    Source::Controller(1),
                    ParamAddr::LfoParam {
                        lfo: 0,
                        param: LfoParam::Phase,
                    },
                    0.25,
                ),
            },
        ];
        Arc::new(plan)
    };

    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    let plan = make_plan(&mut store);
    let mut moving = Engine::new(Arc::clone(&plan), store.client(), RATE);
    let mut control = Engine::new(Arc::clone(&plan), store.client(), RATE);

    // Start both notes at CC1 = 0.
    let mut a = vec![[0.0; 2]; 256];
    let mut b = vec![[0.0; 2]; 256];
    moving.process(&mut a, &[cc(1, 0), on(60, 1.0)]);
    control.process(&mut b, &[cc(1, 0), on(60, 1.0)]);
    assert_eq!(a, b);

    // Move CC1 to 127 mid-note on `moving`; the already-sounding voice must NOT shift phase.
    let now = moving.now();
    let move_cc = Timed {
        at: now,
        body: cc(1, 127).body,
    };
    moving.process(&mut a, &[move_cc]);
    control.process(&mut b, &[]);
    assert_eq!(a, b, "moving CC1 mid-note shifted phase of an active voice");
    for _ in 0..8 {
        moving.process(&mut a, &[]);
        control.process(&mut b, &[]);
        assert_eq!(
            a, b,
            "active voice phase diverged after mid-note CC1 change"
        );
    }

    // A brand-new note started while CC1 = 127 MUST latch the +0.25 cycle phase offset
    // (sin(2π * 0.25) = +1.0 vs sin(0) = 0.0).
    let mut fresh = Engine::new(plan, store.client(), RATE);
    let [shifted, _] = level(&mut fresh, &[cc(1, 127), on(60, 1.0)]);
    let [unshifted, _] = level(&mut control, &[off(60), cc(1, 0), on(60, 1.0)]);
    assert!(
        (shifted - unshifted).abs() > 0.1,
        "new note at CC1=127 should latch +0.25 phase shift: shifted={shifted} unshifted={unshifted}"
    );
}

#[test]
fn rising_lfo_through_shaped_mapper_starts_quiet_and_grows_over_rise_time() {
    use kontra_engine::ir::{
        Breakpoint, Breakpoints, Clock, Curve, Lfo, Mod, ModRoute, ParamAddr, Rate, RouteLaw,
        Source, Transfer, Wave,
    };
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    let mut plan = Plan::new(vec![zone(&mut store, 1.0)], 8);
    // Zero-Hz LFO fixed at phase 0.25 (sine = +1.0) with a 200 ms linear rise envelope.
    plan.groups[0].lfos = vec![Lfo {
        wave: Wave::Sine,
        rate: Rate::Hz(0.0),
        phase: 0.25,
        fade_ms: 0.0,
        clock: Clock::Voice,
    }];
    plan.groups[0].envelopes = vec![Breakpoints {
        start: 0.0,
        points: vec![Breakpoint {
            ms: 200.0,
            level: 1.0,
            curve: 0.0,
        }],
        sustain: Some(0),
        loop_from: None,
        stages: false,
    }];
    // Shaped(0): bipolar Pitch mapper ([-1, +1], midpoint 0.0 -> 0 st at rise=0, +12 st at rise=1).
    // Shaped(1): unipolar Gain mapper ([0, 1], midpoint 0.5 -> 0.5 rest level at rise=0, 1.0 at rise=1).
    plan.groups[0].shapers = vec![
        Transfer {
            source: Source::Lfo(0),
            table: vec![-1.0, 1.0],
            stepped: false,
            smooth_s: 0.0,
        },
        Transfer {
            source: Source::Lfo(0),
            table: vec![0.0, 1.0],
            stepped: false,
            smooth_s: 0.0,
        },
    ];
    plan.groups[0].mods = vec![
        Mod {
            name: String::new(),
            slot: 0,
            target: 0,
            bypass: false,
            route: ModRoute::new(
                Source::Envelope(0),
                ParamAddr::RouteIntensity { of: Source::Lfo(0) },
                1.0,
            ),
        },
        // Pitch route driven by Shaped(0): at rise=0, scaled LFO = 0 -> table(0.5) = 0 st.
        // After 200 ms (rise=1), scaled LFO = +1 -> table(1.0) = +1 -> +12 st (2x step).
        Mod {
            name: String::new(),
            slot: 1,
            target: 0,
            bypass: false,
            route: ModRoute::new(Source::Shaped(0), ParamAddr::Pitch, 1.0).span(12.0),
        },
        // Gain route driven by Shaped(1): preserves UVI's 0.5 (-6 dB) rest level at rise=0.
        Mod {
            name: String::new(),
            slot: 2,
            target: 0,
            bypass: false,
            route: ModRoute::new(Source::Shaped(1), ParamAddr::Volume, 1.0)
                .law(RouteLaw::Gain(Curve::Signed)),
        },
    ];
    // Verify Group::reads_modulated unwraps Source::Shaped when a CC scales its LFO.
    let mut cc_group = plan.groups[0].clone();
    cc_group.mods.push(Mod {
        name: String::new(),
        slot: 3,
        target: 0,
        bypass: false,
        route: ModRoute::new(
            Source::Controller(1),
            ParamAddr::RouteIntensity { of: Source::Lfo(0) },
            1.0,
        ),
    });
    assert!(
        cc_group.reads_modulated(Source::Shaped(0), 1),
        "reads_modulated must recognize Source::Shaped wrapping a CC-modulated LFO"
    );

    let mut e = Engine::new(Arc::new(plan), store.client(), RATE);
    let mut buf = [[0.0; 2]; 64];
    e.process(&mut buf, &[on(60, 1.0)]);
    let pos_start = e.voices().next().unwrap().1;
    // At onset (rise ~= 0), pitch step should be ~1.0 (unshifted) and level ~0.5.
    assert!(
        (pos_start / 64.0 - 1.0).abs() < 0.05,
        "onset pitch step should be ~1.0, got {}",
        pos_start / 64.0
    );
    assert!(
        (buf[63][0] - 0.5).abs() < 0.05,
        "onset Gain with Signed curve should sit at 0.5 rest level, got {}",
        buf[63][0]
    );

    // Advance 250 ms (> 200 ms rise time) so rise envelope reaches 1.0.
    for _ in 0..((RATE as usize / 4) / 64) {
        e.process(&mut buf, &[]);
    }
    let before = e.voices().next().unwrap().1;
    e.process(&mut buf, &[]);
    let after = e.voices().next().unwrap().1;
    let step_after = (after - before) / 64.0;
    assert!(
        (step_after - 2.0).abs() < 0.05,
        "after RiseTime, mapped LFO pitch step should reach +12 st (2.0), got {step_after}"
    );
    assert!(
        (buf[63][0] - 1.0).abs() < 0.05,
        "after RiseTime, mapped LFO Gain should reach 1.0, got {}",
        buf[63][0]
    );
}

#[test]
fn lfo_phase_onset_applies_to_envelope_start_offset_and_loop_shift() {
    use kontra_engine::ir::{
        Clock, EnvStage, Lfo, LfoParam, Mod, ModRoute, ParamAddr, Rate, RouteLaw, Source,
        TimeScale, Wave,
    };
    use kontra_stream::{BlobKey, Encoding, MemSource, SampleFmt};
    use kontra_voice::{Ahdsr, Loop};

    // 1. SampleStart + LoopShift: a ramp sample `frame_index / 48000.0` reveals
    // the exact starting frame and loop start frame directly in the rendered audio.
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    let frames = 4096u64;
    let fmt = SampleFmt {
        encoding: Encoding::F32,
        channels: 1,
    };
    let bytes: Vec<u8> = (0..frames)
        .flat_map(|i| (i as f32 / 4096.0).to_le_bytes())
        .collect();
    let key = BlobKey {
        file: "lfo-phase-onset-ramp".into(),
        offset: 0,
        fmt,
    };
    let sample = store
        .load(
            &key,
            Arc::new(MemSource::new(fmt, bytes)),
            frames,
            std::slice::from_ref(&(0..frames)),
        )
        .unwrap();
    let mut reg = Region {
        mix: None,
        table: None,
        sample,
        start: 0,
        end: frames,
        loops: Default::default(),
        reverse: false,
    };
    reg.loops = Some(Arc::from([Loop {
        start: 100,
        end: 200,
        count: 0,
        crossfade: 0,
        alternating: false,
        until_release: false,
        tune_ratio: 1.0,
    }]));
    let mut z = Zone::new(reg, 60, RATE);
    z.start_mod = 1000;
    let mut plan = Plan::new(vec![z], 8);
    // Zero-Hz sine at phase 0.0 -> 0.0 unshifted, +1.0 with +0.25 phase route.
    plan.groups[0].lfos = vec![Lfo {
        wave: Wave::Sine,
        rate: Rate::Hz(0.0),
        phase: 0.0,
        fade_ms: 0.0,
        clock: Clock::Voice,
    }];
    plan.groups[0].mods = vec![
        Mod {
            name: String::new(),
            slot: 0,
            target: 0,
            bypass: false,
            route: ModRoute::new(
                Source::Constant,
                ParamAddr::LfoParam {
                    lfo: 0,
                    param: LfoParam::Phase,
                },
                0.25,
            ),
        },
        Mod {
            name: String::new(),
            slot: 1,
            target: 0,
            bypass: false,
            route: ModRoute::new(Source::Lfo(0), ParamAddr::SampleStart, 1.0),
        },
        Mod {
            name: String::new(),
            slot: 2,
            target: 0,
            bypass: false,
            route: ModRoute::new(Source::Lfo(0), ParamAddr::LoopShift { length: false }, 0.5),
        },
    ];
    let mut e = Engine::new(Arc::new(plan), store.client(), RATE);
    let mut buf = [[0.0; 2]; 64];
    e.process(&mut buf, &[on(60, 1.0)]);
    // With +0.25 phase shift, sine = +1.0 -> start_offset moves +1000 frames -> frame 1000 = 1000/4096 ~= 0.244.
    assert!(
        buf[0][0] > 0.20,
        "start_offset should see latched LFO phase (+1000 frames), got first sample {}",
        buf[0][0]
    );

    // 2. EnvelopeStage::Attack: constant 1.0 sample with 100 ms linear-time attack route.
    let mut plan = Plan::new(vec![zone(&mut store, 1.0)], 8);
    plan.groups[0].envelope = Ahdsr {
        attack: RATE / 10, // 100 ms
        ..Ahdsr::GATE
    };
    plan.groups[0].lfos = vec![Lfo {
        wave: Wave::Sine,
        rate: Rate::Hz(0.0),
        phase: 0.0,
        fade_ms: 0.0,
        clock: Clock::Voice,
    }];
    plan.groups[0].mods = vec![
        Mod {
            name: String::new(),
            slot: 0,
            target: 0,
            bypass: false,
            route: ModRoute::new(
                Source::Constant,
                ParamAddr::LfoParam {
                    lfo: 0,
                    param: LfoParam::Phase,
                },
                0.25,
            ),
        },
        Mod {
            name: String::new(),
            slot: 1,
            target: 0,
            bypass: false,
            route: ModRoute::new(
                Source::Lfo(0),
                ParamAddr::EnvelopeStage {
                    envelope: None,
                    stage: EnvStage::Attack,
                },
                1.0,
            )
            .law(RouteLaw::Time(TimeScale::Linear { power: 1 })),
        },
    ];
    let mut e = Engine::new(Arc::new(plan), store.client(), RATE);
    let mut buf = [[0.0; 2]; 64];
    e.process(&mut buf, &[on(60, 1.0)]);
    // Attack = 100 ms (4800 frames) at x = (1 + 1)/2 = 1.0 -> stays 100 ms (level at 64 frames ~= 64/4800 = 0.013),
    // whereas unshifted x = 0.5 would halve attack to 50 ms (~0.026).
    assert!(
        buf[63][0] < 0.02,
        "envelope attack should see latched LFO phase (100 ms, not halved 50 ms), got {}",
        buf[63][0]
    );
}

mod pitch_bend_ramp {
    use std::sync::Arc;

    use crate::common::make_sample;
    use kontra_engine::{Engine, Event, Group, HostNote, Plan, SampleTime, Timed, Zone, ir};
    use kontra_stream::{Store, StoreConfig};
    use kontra_voice::Region;

    fn make_ramp_sample(store: &mut Store, frames: usize) -> Arc<kontra_stream::Sample> {
        make_sample(store, "<engine-ramp>", frames, |i| i as f32 / frames as f32)
    }

    #[test]
    fn engine_pitch_bend_uses_32_frame_linear_ramp_without_step_jump() {
        let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
        let sample = make_ramp_sample(&mut store, 8192);
        let mut zone = Zone::new(
            Region {
                sample,
                start: 0,
                end: 8192,
                loops: None,
                mix: None,
                table: None,
                reverse: false,
            },
            60,
            48_000,
        );
        zone.keys = 60..=60;
        let mut group = Group::standard();
        group.mods.push(ir::Mod {
            name: String::new(),
            slot: 0,
            target: 0,
            bypass: false,
            route: ir::ModRoute {
                span: 12.0,
                ..ir::ModRoute::new(ir::Source::PitchBend, ir::ParamAddr::Pitch, 1.0)
            },
        });
        let mut plan = Plan::new(vec![zone], 8);
        plan.groups = vec![group];
        let mut engine = Engine::new(Arc::new(plan), store.client(), 48_000);

        let on = Timed {
            at: SampleTime(0),
            body: Event::NoteOn {
                note: HostNote {
                    port: 0,
                    channel: 0,
                    key: 60,
                    id: -1,
                    clap: true,
                },
                velocity: 0.8,
                tune: 0.0,
            },
        };
        let mut warmup = [[0.0f32; 2]; 64];
        engine.process(&mut warmup, &[on]);

        // Jump pitch bend from 0 to +12 semitones (step 1.0 -> 2.0) at frame 0.
        // Raw 14-bit pitch bend max = 16383 -> wheel = +1.0.
        let word0 = (0x20u32 << 24) | (0xE0u32 << 16) | 0x7F7F;
        let bend = Timed {
            at: SampleTime(0),
            body: Event::Ump([word0, 0]),
        };
        let mut buf = [[0.0f32; 2]; 64];
        engine.process(&mut buf, &[bend]);

        // Measure step per frame relative to the unbent baseline step.
        let baseline = f64::from(warmup[33][0] - warmup[32][0]);
        assert!(baseline > 0.0, "warmup must render non-zero ramp");
        let step_at = |k: usize| f64::from(buf[k + 1][0] - buf[k][0]) / baseline;
        let early = step_at(1);
        let mid = step_at(16);
        let settled = step_at(40);
        // With the old set_step(), early was ~2.0 (step jump); with a 32-frame ramp,
        // early is ~1.06, mid is ~1.53, settled is ~2.0.
        assert!(
            early < 1.25 && early > 0.95,
            "pitch must ramp smoothly from 1.0 rather than jumping (early={early})"
        );
        assert!(
            (mid - 1.5).abs() < 0.15,
            "pitch midpoint at frame 16 must be ~1.5 (mid={mid})"
        );
        assert!(
            (settled - 2.0).abs() < 0.05,
            "pitch after 32 frames must settle at 2.0 (settled={settled})"
        );
    }
}

mod advanced_modulators {
    use crate::common::{
        build_prepared_engine as build_engine, channel_at as mono_at_ev, dc_sample, mean_channel,
        off_ch as note_off, on_ch as note_on, poly_at as poly_at_ev,
        render_blocks_pos as render_blocks, rms_channel, zone_for,
    };
    use kontra_engine::ir;

    #[test]
    fn poly_aftertouch_vs_mono_aftertouch_are_strictly_isolated() {
        let sample = dc_sample(0, 0.5, 0.5, 16_384);
        let build_at_inst = |source: ir::Source| {
            let vol_mod = ir::Mod {
                name: "at".into(),
                slot: 0,
                target: 0,
                bypass: false,
                route: ir::ModRoute::new(source, ir::ParamAddr::Volume, 1.0)
                    .law(ir::RouteLaw::Gain(ir::Curve::Depth { power: 1 })),
            };
            let group = ir::Group {
                mods: vec![vol_mod],
                zones: vec![
                    ir::Zone {
                        pan: -1.0,
                        ..zone_for(0, 60..=60, 60, 16_384)
                    },
                    ir::Zone {
                        pan: 1.0,
                        ..zone_for(0, 64..=64, 64, 16_384)
                    },
                ],
                ..ir::Group::DEFAULT
            };
            ir::Instrument {
                samples: vec![sample.ir.clone()],
                groups: vec![group],
                ..ir::Instrument::DEFAULT
            }
        };

        // Case A: PolyPressure responds ONLY to PolyAT on its own key, NEVER to MonoAT or another key's PolyAT.
        {
            let (mut engine, _store) = build_engine(
                &build_at_inst(ir::Source::PolyPressure),
                std::slice::from_ref(&sample.source),
            );
            let events = [
                note_on(0, 0, 60, 1.0),
                note_on(0, 0, 64, 1.0),
                mono_at_ev(512, 0, 127),
                poly_at_ev(1536, 0, 60, 127),
            ];
            let out = render_blocks(&mut engine, 3072, 256, &events);
            let after_mono_l = rms_channel(&out[1024..1536], 0);
            let after_mono_r = rms_channel(&out[1024..1536], 1);
            assert!(
                after_mono_l < 0.01 && after_mono_r < 0.01,
                "PolyPressure must ignore MonoAT: L={after_mono_l}, R={after_mono_r}"
            );
            let after_poly_l = rms_channel(&out[2304..3072], 0);
            let after_poly_r = rms_channel(&out[2304..3072], 1);
            assert!(
                after_poly_l > 0.35 && after_poly_r < 0.01,
                "PolyAT(60) must modulate ONLY voice 60 (L), not voice 64 (R): L={after_poly_l}, R={after_poly_r}"
            );
        }

        // Case B: ChannelPressure responds ONLY to MonoAT (modulating BOTH voices), NEVER to PolyAT.
        {
            let (mut engine, _store) = build_engine(
                &build_at_inst(ir::Source::ChannelPressure),
                std::slice::from_ref(&sample.source),
            );
            let events = [
                note_on(0, 0, 60, 1.0),
                note_on(0, 0, 64, 1.0),
                poly_at_ev(512, 0, 60, 127),
                mono_at_ev(1536, 0, 127),
            ];
            let out = render_blocks(&mut engine, 3072, 256, &events);
            let after_poly_l = rms_channel(&out[1024..1536], 0);
            let after_poly_r = rms_channel(&out[1024..1536], 1);
            assert!(
                after_poly_l < 0.01 && after_poly_r < 0.01,
                "ChannelPressure must ignore PolyAT: L={after_poly_l}, R={after_poly_r}"
            );
            let after_mono_l = rms_channel(&out[2304..3072], 0);
            let after_mono_r = rms_channel(&out[2304..3072], 1);
            assert!(
                after_mono_l > 0.35 && after_mono_r > 0.35,
                "MonoAT must modulate BOTH voices (L and R): L={after_mono_l}, R={after_mono_r}"
            );
        }
    }

    // ============================================================================
    // 4. Full Modulation Matrix Parity
    // ============================================================================

    #[test]
    fn lfo_to_lfo_rate_and_intensity_modulation_and_cycle_guard() {
        let sample = dc_sample(0, 0.5, 0.5, 24_000);
        let render_with_mod = |enable_rate_mod: bool,
                               enable_intensity_mod: bool,
                               mutual_cycle: bool| {
            let mut mods = vec![ir::Mod {
                name: "lfo1_vol".into(),
                slot: 1,
                target: 0,
                bypass: false,
                route: ir::ModRoute::new(ir::Source::Lfo(1), ir::ParamAddr::Volume, 0.8)
                    .law(ir::RouteLaw::Gain(ir::Curve::Depth { power: 1 })),
            }];
            if enable_rate_mod {
                mods.push(ir::Mod {
                    name: "lfo0_to_lfo1_rate".into(),
                    slot: 0,
                    target: 0,
                    bypass: false,
                    route: ir::ModRoute::new(
                        ir::Source::Lfo(0),
                        ir::ParamAddr::LfoParam {
                            lfo: 1,
                            param: ir::LfoParam::Rate,
                        },
                        1.0,
                    )
                    .span(3.0)
                    .law(ir::RouteLaw::Range([0.1, 100.0])),
                });
            }
            if enable_intensity_mod {
                mods.push(ir::Mod {
                    name: "lfo0_to_lfo1_depth".into(),
                    slot: 0,
                    target: 1,
                    bypass: false,
                    route: ir::ModRoute::new(
                        ir::Source::Lfo(0),
                        ir::ParamAddr::RouteIntensity {
                            of: ir::Source::Lfo(1),
                        },
                        0.9,
                    ),
                });
            }
            if mutual_cycle {
                mods.push(ir::Mod {
                    name: "lfo1_to_lfo0_rate".into(),
                    slot: 1,
                    target: 1,
                    bypass: false,
                    route: ir::ModRoute::new(
                        ir::Source::Lfo(1),
                        ir::ParamAddr::LfoParam {
                            lfo: 0,
                            param: ir::LfoParam::Rate,
                        },
                        0.5,
                    )
                    .span(2.0)
                    .law(ir::RouteLaw::Range([0.1, 100.0])),
                });
            }
            let group = ir::Group {
                lfos: vec![
                    ir::Lfo {
                        wave: ir::Wave::Sine,
                        rate: ir::Rate::Hz(2.0),
                        phase: 0.25,
                        fade_ms: 0.0,
                        clock: ir::Clock::Voice,
                    },
                    ir::Lfo {
                        wave: ir::Wave::Sine,
                        rate: ir::Rate::Hz(5.0),
                        phase: 0.0,
                        fade_ms: 0.0,
                        clock: ir::Clock::Voice,
                    },
                ],
                mods,
                zones: vec![zone_for(0, 0..=127, 60, 24_000)],
                ..ir::Group::DEFAULT
            };
            let inst = ir::Instrument {
                samples: vec![sample.ir.clone()],
                groups: vec![group],
                ..ir::Instrument::DEFAULT
            };
            let (mut engine, _store) = build_engine(&inst, std::slice::from_ref(&sample.source));
            render_blocks(&mut engine, 16_000, 256, &[note_on(0, 0, 60, 1.0)])
        };

        let base = render_with_mod(false, false, false);
        let rate_modded = render_with_mod(true, false, false);
        let depth_modded = render_with_mod(false, true, false);
        let cyclic = render_with_mod(true, false, true);

        let max_diff = |a: &[[f32; 2]], b: &[[f32; 2]]| -> f32 {
            a.iter()
                .zip(b)
                .fold(0.0f32, |m, (x, y)| m.max((x[0] - y[0]).abs()))
        };
        assert!(
            max_diff(&base, &rate_modded) > 0.05,
            "LFO -> LFO rate modulation must audibly shift target LFO trajectory"
        );
        assert!(
            max_diff(&base, &depth_modded) > 0.05,
            "LFO -> LFO intensity modulation must audibly shift target LFO depth"
        );
        assert!(
            cyclic.iter().all(|f| f[0].is_finite() && f[1].is_finite()),
            "Mutual LFO <-> LFO modulation must stay finite and terminate cleanly"
        );
    }

    #[test]
    fn velocity_and_internal_mod_to_ahdsr_attack_changes_attack_time() {
        let sample = dc_sample(0, 0.5, 0.5, 16_000);
        let render_attack = |source: ir::Source, velocity: f64, depth: f32| {
            let group = ir::Group {
                envelope: ir::Envelope {
                    attack: 0.08, // 80 ms base attack
                    hold: 0.0,
                    decay: 0.0,
                    sustain: 1.0,
                    release: 0.01,
                    ..ir::Envelope::GATE
                },
                lfos: vec![ir::Lfo {
                    wave: ir::Wave::Sine,
                    rate: ir::Rate::Hz(1.0),
                    phase: 0.25, // starts at +1.0
                    fade_ms: 0.0,
                    clock: ir::Clock::Voice,
                }],
                mods: vec![ir::Mod {
                    name: "attack_mod".into(),
                    slot: 0,
                    target: 0,
                    bypass: false,
                    route: ir::ModRoute::new(
                        source,
                        ir::ParamAddr::EnvelopeStage {
                            envelope: None,
                            stage: ir::EnvStage::Attack,
                        },
                        depth,
                    )
                    .law(ir::RouteLaw::Time(ir::TimeScale::Linear { power: 1 })),
                }],
                zones: vec![zone_for(0, 0..=127, 60, 16_000)],
                ..ir::Group::DEFAULT
            };
            let inst = ir::Instrument {
                samples: vec![sample.ir.clone()],
                groups: vec![group],
                ..ir::Instrument::DEFAULT
            };
            let (mut engine, _store) = build_engine(&inst, std::slice::from_ref(&sample.source));
            render_blocks(&mut engine, 4096, 256, &[note_on(0, 0, 60, velocity)])
        };

        let low_vel = render_attack(ir::Source::Velocity, 0.1, -0.8);
        let high_vel = render_attack(ir::Source::Velocity, 1.0, -0.8);
        let early_low = mean_channel(&low_vel[768..1280], 0);
        let early_high = mean_channel(&high_vel[768..1280], 0);
        assert!(
            early_high > early_low * 1.5,
            "Velocity -> AHDSR Attack must shorten attack at high velocity: low={early_low}, high={early_high}"
        );

        let no_mod = render_attack(ir::Source::Lfo(0), 1.0, 0.0);
        let lfo_mod = render_attack(ir::Source::Lfo(0), 1.0, -0.8);
        let early_unmod = mean_channel(&no_mod[768..1280], 0);
        let early_lfo = mean_channel(&lfo_mod[768..1280], 0);
        assert!(
            early_lfo > early_unmod * 1.5,
            "Internal LFO -> AHDSR Attack must shorten attack: unmod={early_unmod}, lfo={early_lfo}"
        );
    }

    #[test]
    fn step_mod_oneshot_free_and_synced_holds_final_step() {
        let run_step_mod = |rate: ir::Rate, tempo: f32, total_frames: usize| {
            let sample = dc_sample(0, 0.5, 0.5, total_frames + 4096);
            let group = ir::Group {
                lfos: vec![ir::Lfo {
                    wave: ir::Wave::Ramp,
                    rate,
                    phase: 0.0,
                    fade_ms: 0.0,
                    clock: ir::Clock::VoiceOneShot,
                }],
                shapers: vec![ir::Transfer {
                    source: ir::Source::Lfo(0),
                    table: vec![0.1, 0.3, 0.6, 1.0, 1.0],
                    stepped: true,
                    smooth_s: 0.0,
                }],
                mods: vec![ir::Mod {
                    name: "step_vol".into(),
                    slot: 0,
                    target: 0,
                    bypass: false,
                    route: ir::ModRoute::new(ir::Source::Shaped(0), ir::ParamAddr::Volume, 1.0)
                        .law(ir::RouteLaw::Gain(ir::Curve::Depth { power: 1 })),
                }],
                zones: vec![zone_for(0, 0..=127, 60, total_frames as u64 + 4096)],
                ..ir::Group::DEFAULT
            };
            let inst = ir::Instrument {
                samples: vec![sample.ir],
                groups: vec![group],
                ..ir::Instrument::DEFAULT
            };
            let (mut engine, _store) = build_engine(&inst, &[sample.source]);
            engine.set_tempo(tempo);
            render_blocks(&mut engine, total_frames, 256, &[note_on(0, 0, 60, 1.0)])
        };

        // Free-running one-shot: 20 Hz full cycle = 50 ms (2400 frames).
        let free = run_step_mod(ir::Rate::Hz(20.0), 120.0, 9600);
        let free_start = mean_channel(&free[128..384], 0);
        let free_late = mean_channel(&free[7200..9000], 0);
        assert!(
            free_start < 0.12 && free_late > 0.45,
            "Free StepMod one-shot must start low and hold final step: start={free_start}, late={free_late}"
        );

        // Tempo-synced one-shot: 0.5 beats at 120 BPM = 250 ms (12,000 frames).
        let synced = run_step_mod(
            ir::Rate::Steps {
                beats: 0.5,
                count: 1.0,
            },
            120.0,
            28_800,
        );
        let sync_start = mean_channel(&synced[256..768], 0);
        let sync_late = mean_channel(&synced[22_000..28_000], 0);
        assert!(
            sync_start < 0.12 && sync_late > 0.45,
            "Synced StepMod one-shot must start low and hold final step: start={sync_start}, late={sync_late}"
        );
    }

    #[test]
    fn flex_env_tempo_sync_scales_with_bpm_and_oneshot_ignores_release() {
        let sample = dc_sample(0, 0.5, 0.5, 32_000);
        let build_flex = |tempo_sync: bool, oneshot: bool| {
            let mut group = ir::Group {
                envelope: ir::Envelope {
                    attack: 0.0,
                    hold: 0.0,
                    decay: 0.0,
                    sustain: 1.0,
                    release: 0.5,
                    ..ir::Envelope::GATE
                },
                envelopes: vec![ir::Breakpoints {
                    start: 0.0,
                    points: vec![
                        ir::Breakpoint {
                            ms: 100.0, // 100 ms at 120 BPM -> 200 ms at 60 BPM, 66.7 ms at 180 BPM
                            level: 1.0,
                            curve: 0.0,
                        },
                        ir::Breakpoint {
                            ms: 100.0,
                            level: 0.2,
                            curve: 0.0,
                        },
                    ],
                    sustain: if oneshot { None } else { Some(0) },
                    loop_from: None,
                    stages: false,
                }],
                mods: vec![ir::Mod {
                    name: "flex_vol".into(),
                    slot: 0,
                    target: 0,
                    bypass: false,
                    route: ir::ModRoute::new(ir::Source::Envelope(0), ir::ParamAddr::Volume, 1.0)
                        .law(ir::RouteLaw::Gain(ir::Curve::Depth { power: 1 })),
                }],
                zones: vec![zone_for(0, 0..=127, 60, 32_000)],
                ..ir::Group::DEFAULT
            };
            group.set_envelope_tempo_sync(0, tempo_sync);
            ir::Instrument {
                samples: vec![sample.ir.clone()],
                groups: vec![group],
                ..ir::Instrument::DEFAULT
            }
        };

        // Tempo sync: probe at ~65 ms (3120 frames).
        let inst_sync = build_flex(true, false);
        let (mut eng_60, _s1) = build_engine(&inst_sync, std::slice::from_ref(&sample.source));
        eng_60.set_tempo(60.0);
        let out_60 = render_blocks(&mut eng_60, 4096, 256, &[note_on(0, 0, 60, 1.0)]);

        let (mut eng_180, _s2) = build_engine(&inst_sync, std::slice::from_ref(&sample.source));
        eng_180.set_tempo(180.0);
        let out_180 = render_blocks(&mut eng_180, 4096, 256, &[note_on(0, 0, 60, 1.0)]);

        let lvl_60 = mean_channel(&out_60[2816..3328], 0);
        let lvl_180 = mean_channel(&out_180[2816..3328], 0);
        assert!(
            lvl_180 > lvl_60 * 2.0,
            "FlexEnv tempo sync must scale 3x faster at 180 BPM vs 60 BPM: lvl_60={lvl_60}, lvl_180={lvl_180}"
        );

        // One-shot FlexEnv: send note-off early at 50 ms (2400 frames);
        // one-shot ignores key-up and still climbs to peak 1.0 at 100 ms before descending to 0.2.
        let inst_oneshot = build_flex(false, true);
        let (mut eng_os, _s3) = build_engine(&inst_oneshot, std::slice::from_ref(&sample.source));
        let out_os = render_blocks(
            &mut eng_os,
            12_000,
            256,
            &[note_on(0, 0, 60, 1.0), note_off(2400, 0, 60)],
        );
        let at_peak = mean_channel(&out_os[4608..5120], 0);
        let at_end = mean_channel(&out_os[10_500..11_500], 0);
        assert!(
            at_peak > 0.30 && at_peak > at_end * 2.0,
            "One-shot FlexEnv must complete peak segment despite early release: peak={at_peak}, end={at_end}"
        );
    }

    #[test]
    fn per_voice_polyphonic_envelope_follower_tracks_independently() {
        let s_loud = dc_sample(0, 0.9, 0.9, 16_000);
        let s_quiet = dc_sample(1, 0.05, 0.05, 16_000);
        let group = ir::Group {
            followers: vec![ir::EnvelopeFollower {
                attack_ms: 2.0,
                release_ms: 20.0,
                adaption_ms: 0.0,
                gain_db: 0.0,
            }],
            mods: vec![ir::Mod {
                name: "ef_pan".into(),
                slot: 0,
                target: 0,
                bypass: false,
                route: ir::ModRoute::new(ir::Source::EnvelopeFollower(0), ir::ParamAddr::Pan, 1.0),
            }],
            zones: vec![
                zone_for(0, 60..=60, 60, 16_000),
                zone_for(1, 64..=64, 64, 16_000),
            ],
            ..ir::Group::DEFAULT
        };
        let inst = ir::Instrument {
            samples: vec![s_loud.ir.clone(), s_quiet.ir.clone()],
            groups: vec![group],
            ..ir::Instrument::DEFAULT
        };
        let srcs = [s_loud.source, s_quiet.source];

        let (mut eng_solo, _s1) = build_engine(&inst, &srcs);
        let solo_64 = render_blocks(&mut eng_solo, 4096, 256, &[note_on(0, 0, 64, 1.0)]);

        let (mut eng_60, _s2) = build_engine(&inst, &srcs);
        let solo_60 = render_blocks(&mut eng_60, 4096, 256, &[note_on(0, 0, 60, 1.0)]);

        let (mut eng_both, _s3) = build_engine(&inst, &srcs);
        let both = render_blocks(
            &mut eng_both,
            4096,
            256,
            &[note_on(0, 0, 60, 1.0), note_on(0, 0, 64, 1.0)],
        );

        let loud_l = mean_channel(&solo_60[2048..4096], 0);
        let loud_r = mean_channel(&solo_60[2048..4096], 1);
        assert!(
            loud_r > loud_l * 1.4,
            "Loud voice's EnvelopeFollower must shift its own pan right: L={loud_l}, R={loud_r}"
        );

        let max_cross_talk = both[1024..4096]
            .iter()
            .zip(&solo_60[1024..4096])
            .zip(&solo_64[1024..4096])
            .fold(0.0f32, |m, ((b, a), c)| {
                m.max((b[0] - (a[0] + c[0])).abs())
                    .max((b[1] - (a[1] + c[1])).abs())
            });
        assert!(
            max_cross_talk < 1e-4,
            "Per-voice EnvelopeFollower must have zero cross-voice crosstalk, got {max_cross_talk}"
        );
    }

    // ============================================================================
    // 5. Group Amp Phase Invert, L/R Swap, Direct Out & Bus `-2` Bypass Insert FX
    // ============================================================================

    /// On an instrument with a `PitchBend -> Pitch` route, per-note MPE/CLAP
    /// `NoteExpression::Tune` must tune ONLY that voice by its exact semitone
    /// offset (via `compute_base_step`, without double-counting through the
    /// `PitchBend -> Pitch` route), while channel pitch bend stacks cleanly.
    #[test]
    fn note_expression_tune_with_pitch_bend_route_is_not_double_counted() {
        use std::sync::Arc;

        use kontra_engine::{Engine, Event, Plan, SampleTime, Timed};
        use kontra_events::{HostPattern, NoteExpression};
        use kontra_stream::{Store, StoreConfig};

        let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
        let mut zones = Vec::new();
        for key in [60u8, 64u8] {
            let mut z = crate::common::zone(&mut store, 0.5);
            z.keys = key..=key;
            z.root = key;
            zones.push(z);
        }
        let mut plan = Plan::new(zones, 8);
        plan.groups[0].mods = vec![ir::Mod {
            name: String::new(),
            slot: 0,
            target: 0,
            bypass: false,
            route: ir::ModRoute::new(ir::Source::PitchBend, ir::ParamAddr::Pitch, 1.0).span(12.0),
        }];
        let mut engine = Engine::new(Arc::new(plan), store.client(), crate::common::RATE);

        let step = (crate::common::RATE / 10) as usize;
        let mut at = 0u64;
        let mut run = |eng: &mut Engine, events: &[Timed<Event>]| {
            let shifted: Vec<_> = events
                .iter()
                .map(|e| Timed {
                    at: SampleTime(at),
                    body: e.body,
                })
                .collect();
            let mut out = vec![[0.0; 2]; step];
            for (i, chunk) in out.chunks_mut(512).enumerate() {
                let input: Vec<_> = shifted.iter().copied().filter(|_| i == 0).collect();
                eng.process(chunk, &input);
            }
            at += step as u64;
            let mut pos = [0.0f64; 2];
            for (z, p, _) in eng.voices() {
                if let Some(slot) = pos.get_mut(z) {
                    *slot = p;
                }
            }
            pos
        };

        let a = run(
            &mut engine,
            &[
                crate::common::on_at(0, 60, 1.0),
                crate::common::on_at(0, 64, 1.0),
            ],
        );
        let b = run(&mut engine, &[]);
        let tune = Timed {
            at: SampleTime(0),
            body: Event::Expression(
                HostPattern {
                    port: 0,
                    channel: 0,
                    key: 60,
                    id: -1,
                    clap: true,
                },
                NoteExpression::Tune(12.0),
            ),
        };
        let c = run(&mut engine, &[tune]);
        let d = run(&mut engine, &[]);
        let pace = |x: [f64; 2], y: [f64; 2], n: usize| y[n] - x[n];
        let low = pace(c, d, 0) / pace(a, b, 0);
        let high = pace(c, d, 1) / pace(a, b, 1);
        assert!(
            (low - 2.0).abs() < 0.05,
            "NoteExpression::Tune(12.0) with PitchBend->Pitch(12 st) must give exact 2.0x pace (not double-counted 2.38x): low={low}"
        );
        assert!(
            (high - 1.0).abs() < 0.01,
            "sibling note must remain at 1.0x pace: high={high}"
        );
    }

    /// Tempo-synced Kontakt LFOs use `ir::Rate::Steps { beats, count }`;
    /// `LfoParam::Division` modulation must shift their note division on the
    /// ladder and change oscillation speed (previously ignored `Rate::Steps`).
    #[test]
    fn lfo_division_modulation_changes_rate_steps_speed() {
        let sample = dc_sample(0, 0.5, 0.5, 48_000);
        let render_with_cc1 = |cc1: u8| {
            let group = ir::Group {
                envelope: ir::Envelope::GATE,
                lfos: vec![ir::Lfo {
                    wave: ir::Wave::Sine,
                    rate: ir::Rate::Steps {
                        beats: 1.0,
                        count: 1.0,
                    },
                    phase: 0.0,
                    fade_ms: 0.0,
                    clock: ir::Clock::Voice,
                }],
                mods: vec![
                    ir::Mod {
                        name: String::new(),
                        slot: 0,
                        target: 0,
                        bypass: false,
                        route: ir::ModRoute::new(ir::Source::Lfo(0), ir::ParamAddr::Pan, 1.0),
                    },
                    ir::Mod {
                        name: String::new(),
                        slot: 1,
                        target: 0,
                        bypass: false,
                        route: ir::ModRoute::new(
                            ir::Source::Controller(1),
                            ir::ParamAddr::LfoParam {
                                lfo: 0,
                                param: ir::LfoParam::Division,
                            },
                            0.25,
                        ),
                    },
                ],
                zones: vec![zone_for(0, 0..=127, 60, 48_000)],
                ..ir::Group::DEFAULT
            };
            let inst = ir::Instrument {
                samples: vec![sample.ir.clone()],
                groups: vec![group],
                ..ir::Instrument::DEFAULT
            };
            let (mut eng, _store) = build_engine(&inst, std::slice::from_ref(&sample.source));
            eng.set_tempo(120.0);
            let out = render_blocks(
                &mut eng,
                24_000,
                256,
                &[crate::common::cc_ch(0, 0, 1, cc1), note_on(0, 0, 60, 1.0)],
            );
            // Count zero-crossings of (R - L) stereo balance delta over 0.5 s.
            let mut crossings = 0usize;
            let mut prev = 0.0f32;
            for &[l, r] in &out[256..] {
                let diff = r - l;
                if prev != 0.0 && diff != 0.0 && prev.signum() != diff.signum() {
                    crossings += 1;
                }
                if diff.abs() > 1e-4 {
                    prev = diff;
                }
            }
            crossings
        };

        let base_crossings = render_with_cc1(0);
        let mod_crossings = render_with_cc1(127);
        assert_ne!(
            base_crossings, mod_crossings,
            "LfoParam::Division must modulate ir::Rate::Steps speed: base={base_crossings}, mod={mod_crossings}"
        );
    }

    #[test]
    fn voice_step_cycles_deterministically_and_respects_legato_reset() {
        let sample = super::sine_sample(0, 440.0, 0.7, 24_000);
        let build = |legato: bool| {
            let group = ir::Group {
                mods: vec![ir::Mod {
                    name: "VM".into(),
                    slot: 0,
                    target: 0,
                    bypass: false,
                    route: ir::ModRoute::new(
                        ir::Source::VoiceStep { steps: 3, legato },
                        ir::ParamAddr::Pitch,
                        1.0,
                    )
                    .span(6.0),
                }],
                zones: vec![zone_for(0, 0..=127, 60, 24_000)],
                ..ir::Group::DEFAULT
            };
            let inst = ir::Instrument {
                samples: vec![sample.ir.clone()],
                groups: vec![group],
                ..ir::Instrument::DEFAULT
            };
            build_engine(&inst, std::slice::from_ref(&sample.source))
        };
        let render_one = |eng: &mut kontra_engine::Engine| -> Vec<[f32; 2]> {
            let mut out = vec![[0.0f32; 2]; 2048];
            eng.process(&mut out[..1024], &[note_on(0, 0, 60, 1.0)]);
            eng.process(&mut out[1024..], &[note_off(0, 0, 60)]);
            // Drain release tail completely so no voice remains held.
            let mut tail = vec![[0.0f32; 2]; 4096];
            for _ in 0..4 {
                eng.process(&mut tail, &[]);
            }
            out[..1024].to_vec()
        };
        let rms_diff = |a: &[[f32; 2]], b: &[[f32; 2]]| -> f32 {
            let s: f32 = a.iter().zip(b).map(|(x, y)| (x[0] - y[0]).powi(2)).sum();
            (s / a.len() as f32).sqrt()
        };

        // Non-legato: steps 0, 1, 2 differ; step 3 wraps back to step 0 identically.
        let (mut eng, _store) = build(false);
        let n0 = render_one(&mut eng);
        let n1 = render_one(&mut eng);
        let n2 = render_one(&mut eng);
        let n3 = render_one(&mut eng);
        assert!(rms_diff(&n0, &n1) > 0.1, "step 0 and step 1 must differ");
        assert!(rms_diff(&n1, &n2) > 0.1, "step 1 and step 2 must differ");
        assert!(
            rms_diff(&n0, &n3) < 1e-4,
            "step 3 must wrap back to step 0 deterministically"
        );

        // Legato: released notes reset to step 0, so separated notes produce identical pitch.
        let (mut leg_eng, _store2) = build(true);
        let l0 = render_one(&mut leg_eng);
        let l1 = render_one(&mut leg_eng);
        assert!(
            rms_diff(&l0, &l1) < 1e-4,
            "legato VoiceStep must reset to step 0 after release"
        );
    }
}
