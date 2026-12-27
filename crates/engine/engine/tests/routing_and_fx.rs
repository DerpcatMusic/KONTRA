//! Audio-graph routing, bus/send FX, runtime FX slot loading, real DSP unit
//! verification, and click/continuity regression proofs.
#![allow(
    clippy::expect_used,
    clippy::unwrap_used,
    clippy::indexing_slicing,
    clippy::panic,
    reason = "integration tests assert loudly on fixture setup"
)]

mod common;

mod bus_fx_and_repeats {
    use std::sync::Arc;

    use crate::common::{RATE, dc_zone, ksp::compile_plan_drives as compile_min_ksp};
    use kontra_engine::{
        Engine, EnginePar, Event, HostNote, HostPattern, Plan, Prepared, SampleTime, Timed, ir,
    };
    use kontra_stream::{Store, StoreConfig};

    #[test]
    fn kt22_direct_main_stem0_and_runtime_bus_output_channel_rerouting() {
        let mut store = Store::new(StoreConfig::DEFAULT).expect("store");
        let mut z = dc_zone(&mut store, "kt22_dc", 0.5, 16_384);
        z.group = 0;

        let mut plan = Plan::new(vec![z], 16);
        plan.groups[0].mods.clear();
        plan.groups[0].bus = 1; // Bus 0 ($NI_BUS_OFFSET + 0)
        plan.buses = vec![
            kontra_plan::Bus {
                enabled: true,
                name: "Main".into(),
                gain: 1.0,
                pan: 0.0,
                inserts: Vec::new(),
                sends: Vec::new(),
                to_main: true,
                output: 0,
                muted: false,
                solo: false,
                solo_safe: false,
                mono: false,
                mods: Vec::new(),
                blends: Vec::new(),
                lfos: Vec::new(),
            },
            kontra_plan::Bus {
                enabled: true,
                mono: false,
                name: "Bus0".into(),
                gain: 1.0,
                pan: 0.0,
                inserts: Vec::new(),
                sends: Vec::new(),
                to_main: false,
                output: ir::Bus::DIRECT_MAIN, // Direct stem 0!
                muted: false,
                solo: false,
                solo_safe: false,
                mods: Vec::new(),
                blends: Vec::new(),
                lfos: Vec::new(),
            },
        ];
        // Attenuate Instrument Insert to 0.1x and Instrument Main to 0.2x so we can distinguish:
        // - Direct Stem 0 (`0`): ~0.50 on stem 0
        // - Bypass Inserts (`-2`): 0.50 * 0.20 = ~0.10 on stem 0
        // - Main Mix (`-1`): 0.50 * 0.10 * 0.20 = ~0.01 on stem 0
        // - Direct Stem 2 (`2`): 0.00 on stem 0, ~0.50 on stem 2!
        plan.inserts = vec![Some(ir::Effect {
            kind: ir::EffectKind::Gain(0.1),
            bypass: false,
            output: 1.0,
            dry: 0.0,
        })];
        plan.main = vec![Some(ir::Effect {
            kind: ir::EffectKind::Gain(0.2),
            bypass: false,
            output: 1.0,
            dry: 0.0,
        })];
        plan.scripts.push(compile_min_ksp(
            r#"
        on controller
            if (%CC[20] = 1)
                set_engine_par($ENGINE_PAR_OUTPUT_CHANNEL, -2, -1, -1, $NI_BUS_OFFSET + 0)
            end if
            if (%CC[20] = 2)
                set_engine_par($ENGINE_PAR_OUTPUT_CHANNEL, -1, -1, -1, $NI_BUS_OFFSET + 0)
            end if
            if (%CC[20] = 3)
                set_engine_par($ENGINE_PAR_OUTPUT_CHANNEL, 2, -1, -1, $NI_BUS_OFFSET + 0)
            end if
            if (%CC[20] = 4)
                set_engine_par($ENGINE_PAR_OUTPUT_CHANNEL, 0, -1, -1, $NI_BUS_OFFSET + 0)
            end if
            message(get_engine_par($ENGINE_PAR_OUTPUT_CHANNEL, -1, -1, $NI_BUS_OFFSET + 0))
        end on
        "#,
            &[(
                "$ENGINE_PAR_OUTPUT_CHANNEL",
                ir::Drives::Engine(EnginePar::OutputChannel),
            )],
        ));

        let mut engine = Engine::new(Arc::new(plan), store.client(), RATE);
        let mut stem0 = vec![[0.0f32; 2]; 256];
        let mut stem1 = vec![[0.0f32; 2]; 256];
        let mut stem2 = vec![[0.0f32; 2]; 256];

        let on = Timed {
            at: SampleTime(0),
            body: Event::NoteOn {
                note: HostNote {
                    port: 0,
                    channel: 0,
                    key: 60,
                    id: 1,
                    clap: false,
                },
                velocity: 1.0,
                tune: 0.0,
            },
        };
        engine.process_multi(&mut [&mut stem0, &mut stem1, &mut stem2], &[on]);
        assert!(
            (stem0[128][0] - 0.5).abs() < 0.03,
            "Direct stem 0 (Bus::DIRECT_MAIN) must bypass Insert & Main FX: got {}",
            stem0[128][0]
        );

        let send_cc = |eng: &mut Engine,
                       val: u8,
                       s0: &mut [[f32; 2]],
                       s1: &mut [[f32; 2]],
                       s2: &mut [[f32; 2]]| {
            let ev = Timed {
                at: eng.now(),
                body: Event::midi1(0xB0, 20, val),
            };
            eng.process_multi(&mut [s0, s1, s2], &[ev]);
        };

        // Runtime reroute to -2 (BYPASS_INSERTS): skips 0.1x Insert, runs 0.2x Main -> ~0.10
        send_cc(&mut engine, 1, &mut stem0, &mut stem1, &mut stem2);
        assert_eq!(engine.last_message(), "-2");
        assert!(
            (stem0[128][0] - 0.10).abs() < 0.02,
            "Runtime bus reroute to -2 must bypass Insert FX and run Main FX: got {}",
            stem0[128][0]
        );

        // Runtime reroute to -1 (Main Mix): runs 0.1x Insert * 0.2x Main -> ~0.01
        send_cc(&mut engine, 2, &mut stem0, &mut stem1, &mut stem2);
        assert_eq!(engine.last_message(), "-1");
        assert!(
            (stem0[128][0] - 0.01).abs() < 0.005,
            "Runtime bus reroute to -1 must run Insert + Main FX: got {}",
            stem0[128][0]
        );

        // Runtime reroute to stem 2: stem 0 silent, stem 2 gets ~0.50!
        send_cc(&mut engine, 3, &mut stem0, &mut stem1, &mut stem2);
        assert_eq!(engine.last_message(), "2");
        assert_eq!(engine.output_count(), 3);
        assert!(
            stem0[128][0].abs() < 1e-4,
            "stem 0 must be silent when rerouted to stem 2"
        );
        assert!(
            (stem2[128][0] - 0.50).abs() < 0.03,
            "Runtime bus reroute to stem 2 must output ~0.50 on stem 2: got {}",
            stem2[128][0]
        );

        // Runtime reroute back to 0 (Direct Stem 0): stem 2 silent, stem 0 gets ~0.50!
        send_cc(&mut engine, 4, &mut stem0, &mut stem1, &mut stem2);
        assert_eq!(engine.last_message(), "0");
        assert!(stem2[128][0].abs() < 1e-4);
        assert!((stem0[128][0] - 0.50).abs() < 0.03);
    }

    #[test]
    fn group_output_channel_bus_offset_fallback_and_valid_routing() {
        let mut store = Store::new(StoreConfig::DEFAULT).expect("store");
        let mut z = dc_zone(&mut store, "out_ch_fallback_dc", 0.5, 32_768);
        z.group = 0;

        let mut plan = Plan::new(vec![z], 16);
        plan.groups[0].mods.clear();
        // Main (bus 0) + 16 instrument buses (KSP `$NI_BUS_OFFSET + 0..15`), each
        // with a distinct gain so audio output proves exact routing.
        plan.buses = vec![kontra_plan::Bus {
            enabled: true,
            name: "Main".into(),
            gain: 1.0,
            pan: 0.0,
            inserts: Vec::new(),
            sends: Vec::new(),
            to_main: true,
            output: 0,
            muted: false,
            solo: false,
            solo_safe: false,
            mono: false,
            mods: Vec::new(),
            blends: Vec::new(),
            lfos: Vec::new(),
        }];
        for i in 0..16usize {
            plan.buses.push(kontra_plan::Bus {
                enabled: true,
                name: format!("Bus {}", i + 1),
                // Bus 0..15 gains 0.20..0.50 so every bus is audibly distinct from
                // main (0.50 * 0.50 insert = 0.25) and bypass (-2 -> 0.50).
                gain: 0.20 + (i as f32) * 0.02,
                pan: 0.0,
                inserts: Vec::new(),
                sends: Vec::new(),
                to_main: true,
                output: 0,
                muted: false,
                solo: false,
                solo_safe: false,
                mono: false,
                mods: Vec::new(),
                blends: Vec::new(),
                lfos: Vec::new(),
            });
        }
        plan.inserts = vec![Some(ir::Effect {
            kind: ir::EffectKind::Gain(0.5),
            bypass: false,
            output: 1.0,
            dry: 0.0,
        })];
        plan.scripts.push(compile_min_ksp(
            r#"
        on init
            set_engine_par($ENGINE_PAR_OUTPUT_CHANNEL, $NI_BUS_OFFSET + (-1), 0, -1, -1)
            message(get_engine_par($ENGINE_PAR_OUTPUT_CHANNEL, 0, -1, -1))
        end on
        on controller
            if (%CC[22] < 16)
                set_engine_par($ENGINE_PAR_OUTPUT_CHANNEL, $NI_BUS_OFFSET + %CC[22], 0, -1, -1)
            end if
            if (%CC[22] = 16)
                set_engine_par($ENGINE_PAR_OUTPUT_CHANNEL, $NI_BUS_OFFSET + (-1), 0, -1, -1)
            end if
            if (%CC[22] = 17)
                set_engine_par($ENGINE_PAR_OUTPUT_CHANNEL, $NI_BUS_OFFSET + 16, 0, -1, -1)
            end if
            if (%CC[22] = 18)
                set_engine_par($ENGINE_PAR_OUTPUT_CHANNEL, -1, 0, -1, -1)
            end if
            if (%CC[22] = 19)
                set_engine_par($ENGINE_PAR_OUTPUT_CHANNEL, -2, 0, -1, -1)
            end if
            if (%CC[22] = 20)
                set_engine_par($ENGINE_PAR_OUTPUT_CHANNEL, 2, 0, -1, -1)
            end if
            if (%CC[22] = 21)
                set_engine_par($ENGINE_PAR_OUTPUT_CHANNEL, 0, 0, -1, -1)
            end if
            message(get_engine_par($ENGINE_PAR_OUTPUT_CHANNEL, 0, -1, -1))
        end on
        "#,
            &[(
                "$ENGINE_PAR_OUTPUT_CHANNEL",
                ir::Drives::Engine(EnginePar::OutputChannel),
            )],
        ));

        let mut engine = Engine::new(Arc::new(plan), store.client(), RATE);
        assert_eq!(
            engine.last_message(),
            "-1",
            "on init $NI_BUS_OFFSET + (-1) must fall back to default instrument output (-1)"
        );
        assert_eq!(
            engine.unhandled_actions(),
            [],
            "on init $NI_BUS_OFFSET + (-1) must not emit unhandled_actions"
        );
        assert_eq!(
            engine.unanswered_pars(),
            [],
            "on init $NI_BUS_OFFSET + (-1) must not emit unanswered_pars"
        );

        let mut stem0 = vec![[0.0f32; 2]; 256];
        let mut stem1 = vec![[0.0f32; 2]; 256];
        let mut stem2 = vec![[0.0f32; 2]; 256];
        let on = Timed {
            at: SampleTime(0),
            body: Event::NoteOn {
                note: HostNote {
                    port: 0,
                    channel: 0,
                    key: 60,
                    id: 1,
                    clap: false,
                },
                velocity: 1.0,
                tune: 0.0,
            },
        };
        engine.process_multi(&mut [&mut stem0, &mut stem1, &mut stem2], &[on]);
        // Default main output: 0.50 DC * 0.50 Insert FX = 0.25 on stem 0.
        assert!(
            (stem0[128][0] - 0.25).abs() < 0.02,
            "on init $NI_BUS_OFFSET + (-1) must route to default main output (0.25): got {}",
            stem0[128][0]
        );

        let send_cc = |eng: &mut Engine,
                       val: u8,
                       s0: &mut [[f32; 2]],
                       s1: &mut [[f32; 2]],
                       s2: &mut [[f32; 2]]| {
            let ev = Timed {
                at: eng.now(),
                body: Event::midi1(0xB0, 22, val),
            };
            eng.process_multi(&mut [s0, s1, s2], &[ev]);
        };

        // Valid instrument buses `$NI_BUS_OFFSET + 0..15` route cleanly and read back `1024 + i`.
        for i in 0..16u8 {
            send_cc(&mut engine, i, &mut stem0, &mut stem1, &mut stem2);
            let want_read = (1024 + i32::from(i)).to_string();
            assert_eq!(engine.last_message(), want_read, "bus {i} readback");
            let bus_gain = 0.20 + f32::from(i) * 0.02;
            let want_lvl = 0.5 * bus_gain * 0.5;
            assert!(
                (stem0[128][0] - want_lvl).abs() < 0.02,
                "bus {i} level: want {want_lvl}, got {}",
                stem0[128][0]
            );
        }

        // `$NI_BUS_OFFSET + (-1)` from an active bus returns to default main output (-1, ~0.25).
        send_cc(&mut engine, 16, &mut stem0, &mut stem1, &mut stem2);
        assert_eq!(engine.last_message(), "-1");
        assert!(
            (stem0[128][0] - 0.25).abs() < 0.02,
            "runtime $NI_BUS_OFFSET + (-1) must return to main output: got {}",
            stem0[128][0]
        );

        // Route onto bus 0 first, then verify out-of-range `$NI_BUS_OFFSET + 16` falls back to main.
        send_cc(&mut engine, 0, &mut stem0, &mut stem1, &mut stem2);
        assert_eq!(engine.last_message(), "1024");
        send_cc(&mut engine, 17, &mut stem0, &mut stem1, &mut stem2);
        assert_eq!(engine.last_message(), "-1");
        assert!(
            (stem0[128][0] - 0.25).abs() < 0.02,
            "out-of-range $NI_BUS_OFFSET + 16 must fall back to default main output: got {}",
            stem0[128][0]
        );

        // Explicit `-1` routes cleanly to main output (~0.25).
        send_cc(&mut engine, 0, &mut stem0, &mut stem1, &mut stem2);
        send_cc(&mut engine, 18, &mut stem0, &mut stem1, &mut stem2);
        assert_eq!(engine.last_message(), "-1");
        assert!((stem0[128][0] - 0.25).abs() < 0.02);

        // `-2` bypasses Instrument Insert FX (0.5x) -> ~0.50 on stem 0 and reads back `-2`.
        send_cc(&mut engine, 19, &mut stem0, &mut stem1, &mut stem2);
        assert_eq!(engine.last_message(), "-2");
        assert!(
            (stem0[128][0] - 0.50).abs() < 0.02,
            "group -2 must bypass Instrument Insert FX (0.50): got {}",
            stem0[128][0]
        );

        // Direct output stem `2` routes to stem 2 (~0.50) and silences stem 0.
        send_cc(&mut engine, 20, &mut stem0, &mut stem1, &mut stem2);
        assert_eq!(engine.last_message(), "2");
        assert!(stem0[128][0].abs() < 1e-4);
        assert!((stem2[128][0] - 0.50).abs() < 0.02);

        // `$NI_BUS_OFFSET + (-1)` from a direct stem clears direct_out and returns to main output!
        send_cc(&mut engine, 16, &mut stem0, &mut stem1, &mut stem2);
        assert_eq!(engine.last_message(), "-1");
        assert!(stem2[128][0].abs() < 1e-4);
        assert!((stem0[128][0] - 0.25).abs() < 0.02);

        // `0` also routes to main output (~0.25).
        send_cc(&mut engine, 20, &mut stem0, &mut stem1, &mut stem2);
        send_cc(&mut engine, 21, &mut stem0, &mut stem1, &mut stem2);
        assert_eq!(engine.last_message(), "-1");
        assert!(stem2[128][0].abs() < 1e-4);
        assert!((stem0[128][0] - 0.25).abs() < 0.02);

        assert_eq!(
            engine.unhandled_actions(),
            [],
            "all valid and fallback $ENGINE_PAR_OUTPUT_CHANNEL calls must emit zero unhandled_actions"
        );
        assert_eq!(
            engine.unanswered_pars(),
            [],
            "all valid and fallback $ENGINE_PAR_OUTPUT_CHANNEL calls must emit zero unanswered_pars"
        );
    }

    #[test]
    fn runtime_fx_load_type_stages_next_line_knobs_and_supports_group_slots() {
        let mut store = Store::new(StoreConfig::DEFAULT).expect("store");
        let mut z = dc_zone(&mut store, "fx_stage_dc", 0.5, 16_384);
        z.group = 0;

        let mut plan = Plan::new(vec![z], 16);
        plan.groups[0].mods.clear();
        plan.groups[0].inserts = vec![Some(ir::Effect {
            kind: ir::EffectKind::Gain(1.0),
            bypass: false,
            output: 1.0,
            dry: 0.0,
        })];
        plan.inserts = vec![Some(ir::Effect {
            kind: ir::EffectKind::Gain(0.1),
            bypass: false,
            output: 1.0,
            dry: 0.0,
        })];
        plan.slot_shapes.types.push(ir::SlotType {
            id: 77,
            subtype: false,
            kind: 77,
            reads: 0,
            effect: Some(ir::Effect {
                kind: ir::EffectKind::Gain(1.0),
                bypass: false,
                output: 1.0,
                dry: 0.0,
            }),
            laws: Arc::from([(
                ir::SlotKnob::Knob(0),
                ir::EffectParam::Output,
                ir::Law::Linear { lo: 0.0, hi: 2.0 },
            )]),
            model: None,
        });
        plan.scripts.push(compile_min_ksp(
            r#"
        on controller
            if (%CC[21] = 1)
                set_engine_par($ENGINE_PAR_EFFECT_TYPE, 77, -1, 0, 1)
                set_engine_par($ENGINE_PAR_VOLUME, 400000, -1, 0, 1)
            end if
            if (%CC[21] = 2)
                set_engine_par($ENGINE_PAR_EFFECT_TYPE, 77, 0, 0, -1)
                set_engine_par($ENGINE_PAR_VOLUME, 250000, 0, 0, -1)
            end if
        end on
        "#,
            &[
                (
                    "$ENGINE_PAR_EFFECT_TYPE",
                    ir::Drives::Engine(EnginePar::SlotKind),
                ),
                (
                    "$ENGINE_PAR_VOLUME",
                    ir::Drives::Knob(
                        ir::KnobTarget::Slot(ir::SlotKnob::Knob(0)),
                        ir::Law::Linear { lo: 0.0, hi: 1.0 },
                    ),
                ),
            ],
        ));

        let plan = Arc::new(plan);
        let mut engine = Engine::new(Arc::clone(&plan), store.client(), RATE);
        let mut buf = vec![[0.0f32; 2]; 256];
        let on = Timed {
            at: SampleTime(0),
            body: Event::NoteOn {
                note: HostNote {
                    port: 0,
                    channel: 0,
                    key: 60,
                    id: 1,
                    clap: false,
                },
                velocity: 1.0,
                tune: 0.0,
            },
        };
        engine.process(&mut buf, &[on]);
        assert!((buf[128][0] - 0.05).abs() < 0.01);

        // 1. Trigger runtime load_type + immediate next-line parameter edit on Instrument Insert slot 0:
        let cc1 = Timed {
            at: engine.now(),
            body: Event::midi1(0xB0, 21, 1),
        };
        engine.process(&mut buf, &[cc1]);
        // Before install(), old 0.1x Gain DSP still runs ("nothing until installed"):
        assert!(
            (buf[128][0] - 0.05).abs() < 0.01,
            "Old DSP must remain active until Prepared is installed: got {}",
            buf[128][0]
        );
        let mut reqs = Vec::new();
        engine.drain_requests(|r| reqs.push(r));
        assert_eq!(reqs.len(), 1);
        let old = engine.install(Prepared::new(reqs.pop().expect("req"), Some(&plan), RATE));
        assert!(
            matches!(old.request().effect, Some(ir::Effect { kind: ir::EffectKind::Gain(g), .. }) if (g - 0.1).abs() < 1e-5),
            "Old 0.1x Gain effect must be returned from install()"
        );
        // After install() + 10 ms slot declick glide (480 frames @ 48 kHz), the immediate next-line
        // `400000` -> `0.4 * 2.0 = 0.8x` Gain settles cleanly at 0.5 * 0.8 = 0.40!
        for _ in 0..3 {
            engine.process(&mut buf, &[]);
        }
        assert!(
            (buf[128][0] - 0.40).abs() < 0.02,
            "Installed effect must preserve immediate next-line parameter edit (0.5 * 0.8 = 0.40): got {}",
            buf[128][0]
        );

        // 2. Trigger runtime load_type + immediate next-line parameter edit on Group 0 slot 0:
        let cc2 = Timed {
            at: engine.now(),
            body: Event::midi1(0xB0, 21, 2),
        };
        engine.process(&mut buf, &[cc2]);
        engine.drain_requests(|r| reqs.push(r));
        assert_eq!(reqs.len(), 1);
        assert_eq!(reqs[0].at, ir::RackAt::Group(0));
        let _ = engine.install(Prepared::new(
            reqs.pop().expect("group req"),
            Some(&plan),
            RATE,
        ));
        for _ in 0..3 {
            engine.process(&mut buf, &[]);
        }
        // Group slot 0 now has 0.25 * 2.0 = 0.5x Gain, times Insert 0.8x = 0.5 * 0.5 * 0.8 = 0.20!
        assert!(
            (buf[128][0] - 0.20).abs() < 0.02,
            "Group RackAt::Group(0) runtime load_type + next-line knob edit must apply: got {}",
            buf[128][0]
        );
    }

    #[test]
    fn fast_repeated_notes_with_repeat_cuts_fade_without_bogus_steals() {
        let mut store = Store::new(StoreConfig::DEFAULT).expect("store");
        let mut z = dc_zone(&mut store, "repeat_cuts_dc", 0.4, 24_000);
        z.repeat_cuts = true;

        let mut plan = Plan::new(vec![z], 32);
        plan.groups[0].mods.clear();
        plan.groups[0].envelope.release = 2_000;
        let mut engine = Engine::new(Arc::new(plan), store.client(), RATE);

        let mut events = Vec::new();
        // 20 rapid same-key hits spaced 3 ms apart (144 frames @ 48 kHz, well inside 10 ms fade!):
        for i in 0..20u64 {
            let t = i * 144;
            events.push(Timed {
                at: SampleTime(t),
                body: Event::NoteOn {
                    note: HostNote {
                        port: 0,
                        channel: 0,
                        key: 60,
                        id: i as i32 + 1,
                        clap: false,
                    },
                    velocity: 1.0,
                    tune: 0.0,
                },
            });
            events.push(Timed {
                at: SampleTime(t + 100),
                body: Event::NoteOff(HostPattern {
                    port: 0,
                    channel: 0,
                    key: 60,
                    id: i as i32 + 1,
                    clap: false,
                }),
            });
        }

        let mut out = Vec::new();
        let mut block = [[0.0f32; 2]; 128];
        let mut at = 0u64;
        while at < 4096 {
            let end = at + 128;
            let slice: Vec<_> = events
                .iter()
                .copied()
                .filter(|e| (at..end).contains(&e.at.0))
                .collect();
            engine.process(&mut block, &slice);
            out.extend_from_slice(&block);
            at = end;
        }

        let stats = engine.stats();
        assert_eq!(
            stats.voices_stolen, 0,
            "repeat_cuts same-key choke below polyphony limit must not inflate voices_stolen"
        );
        assert_eq!(
            stats.voices_cut, 0,
            "repeat_cuts must fade smoothly with 0 hard cuts"
        );
        assert_eq!(stats.notes_refused, 0);
        let max_step = out
            .windows(2)
            .map(|w| (w[1][0] - w[0][0]).abs())
            .fold(0.0f32, f32::max);
        assert!(
            max_step < 0.45,
            "repeat_cuts rapid retrigger must remain click-free: max_step={max_step}"
        );
    }

    struct TestFilterModel;
    impl ir::EffectModel for TestFilterModel {
        fn build(&self, _params: &[f32]) -> Option<ir::EffectKind> {
            None
        }
        fn build_effect(&self, params: &[f32], current: &ir::Effect) -> Option<ir::Effect> {
            let &[lp, _hp, hq, _kind, res, _gain] = params else {
                return None;
            };
            let mut kind = current.kind.clone();
            if let ir::EffectKind::Filter(f) = &mut kind {
                f.hz = 100.0 + lp * 9_900.0;
                f.damping = [2.0 - 1.8 * res; 3];
                f.ladder = (hq >= 0.5).then_some(ir::Ladder::ZeroDelay(4));
            }
            Some(ir::Effect { kind, ..*current })
        }
    }

    #[test]
    fn filter_cutoff_and_resonance_sync_into_6_param_filter_knob_model() {
        static MODEL: TestFilterModel = TestFilterModel;
        const TEST_ID: ir::ModelId = ir::ModelId(0x7F77);
        ir::register_model(TEST_ID, &MODEL);

        let mut store = Store::new(StoreConfig::DEFAULT).expect("store");
        let z = dc_zone(&mut store, "flt_sync_dc", 0.5, 8192);
        let mut plan = Plan::new(vec![z], 8);
        plan.groups[0].mods.clear();
        let init_filter = ir::Filter {
            pass: ir::Pass::Low,
            hz: 5050.0,
            stages: 4,
            ladder: None,
            damping: [2.0; 3],
            gain: 1.0,
            octaves: 8.0,
            q_octaves: 0.0,
            band_2v1: false,
        };
        plan.inserts = vec![Some(ir::Effect {
            kind: ir::EffectKind::Filter(init_filter),
            bypass: false,
            output: 1.0,
            dry: 0.0,
        })];
        plan.slot_laws.push(ir::SlotLaw {
            at: ir::RackAt::Inserts,
            slot: 0,
            knob: ir::SlotKnob::Cutoff,
            field: ir::EffectParam::FilterHz,
            law: ir::Law::Linear {
                lo: 100.0,
                hi: 10_000.0,
            },
        });
        plan.slot_models.push((
            ir::RackAt::Inserts,
            0,
            ir::KnobModel {
                id: TEST_ID,
                knobs: vec![
                    ir::SlotKnob::Knob(0),
                    ir::SlotKnob::Knob(1),
                    ir::SlotKnob::Knob(2),
                ]
                .into(),
                saved: vec![0.5, 0.0, 0.0, 33.0, 0.0, 0.0].into(),
            },
        ));
        plan.scripts.push(compile_min_ksp(
            r#"
        on init
            set_engine_par($ENGINE_PAR_CUTOFF, 100000, -1, 0, 1)
            set_engine_par($ENGINE_PAR_FILTER_LADDER_HQ, 1000000, -1, 0, 1)
            message(get_engine_par($ENGINE_PAR_CUTOFF, -1, 0, 1))
        end on
        "#,
            &[
                (
                    "$ENGINE_PAR_CUTOFF",
                    ir::Drives::Knob(
                        ir::KnobTarget::Slot(ir::SlotKnob::Cutoff),
                        ir::Law::Linear { lo: 0.0, hi: 1.0 },
                    ),
                ),
                (
                    "$ENGINE_PAR_FILTER_LADDER_HQ",
                    ir::Drives::Knob(
                        ir::KnobTarget::Slot(ir::SlotKnob::Knob(2)),
                        ir::Law::Linear { lo: 0.0, hi: 1.0 },
                    ),
                ),
            ],
        ));

        let engine = Engine::new(Arc::new(plan), store.client(), RATE);
        let readback: i32 = engine.last_message().parse().expect("cutoff readback");
        assert!(
            (readback - 100_000).abs() <= 5,
            "Toggling FILTER_LADDER_HQ must not clobber live $ENGINE_PAR_CUTOFF back to 500000: got {readback}"
        );
    }

    #[test]
    fn group_async_load_type_preserves_live_sibling_slot_parameters() {
        let mut store = Store::new(StoreConfig::DEFAULT).expect("store");
        let mut z = dc_zone(&mut store, "grp_sibling_dc", 0.5, 16_384);
        z.group = 0;

        let mut plan = Plan::new(vec![z], 16);
        plan.groups[0].mods.clear();
        plan.groups[0].inserts = vec![
            Some(ir::Effect {
                kind: ir::EffectKind::Gain(1.0),
                bypass: false,
                output: 1.0,
                dry: 0.0,
            }),
            None,
        ];
        plan.slot_laws.push(ir::SlotLaw {
            at: ir::RackAt::Group(0),
            slot: 0,
            knob: ir::SlotKnob::Knob(0),
            field: ir::EffectParam::Output,
            law: ir::Law::Linear { lo: 0.0, hi: 2.0 },
        });
        plan.slot_shapes.types.push(ir::SlotType {
            id: 77,
            subtype: false,
            kind: 77,
            reads: 0,
            effect: Some(ir::Effect {
                kind: ir::EffectKind::Gain(1.0),
                bypass: false,
                output: 1.0,
                dry: 0.0,
            }),
            laws: Arc::from([(
                ir::SlotKnob::Knob(0),
                ir::EffectParam::Output,
                ir::Law::Linear { lo: 0.0, hi: 2.0 },
            )]),
            model: None,
        });
        plan.scripts.push(compile_min_ksp(
            r#"
        on controller
            if (%CC[21] = 1)
                set_engine_par($ENGINE_PAR_VOLUME, 200000, 0, 0, -1)
            end if
            if (%CC[21] = 2)
                set_engine_par($ENGINE_PAR_EFFECT_TYPE, 77, 0, 1, -1)
                set_engine_par($ENGINE_PAR_VOLUME, 250000, 0, 1, -1)
            end if
            if (%CC[21] = 3)
                message(get_engine_par($ENGINE_PAR_VOLUME, 0, 0, -1))
            end if
        end on
        "#,
            &[
                (
                    "$ENGINE_PAR_EFFECT_TYPE",
                    ir::Drives::Engine(EnginePar::SlotKind),
                ),
                (
                    "$ENGINE_PAR_VOLUME",
                    ir::Drives::Knob(
                        ir::KnobTarget::Slot(ir::SlotKnob::Knob(0)),
                        ir::Law::Linear { lo: 0.0, hi: 1.0 },
                    ),
                ),
            ],
        ));

        let plan = Arc::new(plan);
        let mut engine = Engine::new(Arc::clone(&plan), store.client(), RATE);
        let mut buf = vec![[0.0f32; 2]; 256];
        let on = Timed {
            at: SampleTime(0),
            body: Event::NoteOn {
                note: HostNote {
                    port: 0,
                    channel: 0,
                    key: 60,
                    id: 1,
                    clap: false,
                },
                velocity: 1.0,
                tune: 0.0,
            },
        };
        engine.process(&mut buf, &[on]);
        assert!((buf[128][0] - 0.50).abs() < 0.02);

        // 1. Live edit sibling Group 0 Slot 0 to 200000 -> 0.2 * 2.0 = 0.4x gain (audio -> 0.5 * 0.4 = 0.20).
        let cc1 = Timed {
            at: engine.now(),
            body: Event::midi1(0xB0, 21, 1),
        };
        engine.process(&mut buf, &[cc1]);
        for _ in 0..3 {
            engine.process(&mut buf, &[]);
        }
        assert!(
            (buf[128][0] - 0.20).abs() < 0.02,
            "Live sibling Group 0 Slot 0 edit must attenuate 0.5 -> 0.20: got {}",
            buf[128][0]
        );

        // 2. Async load_type on Group 0 Slot 1 (0.25 * 2.0 = 0.5x gain) built off-thread from `&plan`
        //    (where `plan.groups[0].inserts[0]` still has `output = 1.0`).
        let cc2 = Timed {
            at: engine.now(),
            body: Event::midi1(0xB0, 21, 2),
        };
        engine.process(&mut buf, &[cc2]);
        let mut reqs = Vec::new();
        engine.drain_requests(|r| reqs.push(r));
        assert_eq!(reqs.len(), 1);
        let _ = engine.install(Prepared::new(reqs.pop().expect("req"), Some(&plan), RATE));
        for _ in 0..3 {
            engine.process(&mut buf, &[]);
        }

        // Sibling Slot 0 (0.4x) AND newly installed Slot 1 (0.5x) must BOTH apply: 0.5 * 0.4 * 0.5 = 0.10!
        assert!(
            (buf[128][0] - 0.10).abs() < 0.015,
            "Installing Group 0 Slot 1 must preserve live sibling Slot 0 parameter (0.5 * 0.4 * 0.5 = 0.10): got {}",
            buf[128][0]
        );
        let cc3 = Timed {
            at: engine.now(),
            body: Event::midi1(0xB0, 21, 3),
        };
        engine.process(&mut buf, &[cc3]);
        let readback: i32 = engine.last_message().parse().expect("slot 0 readback");
        assert!(
            (readback - 200_000).abs() <= 5,
            "Sibling Slot 0 readback must remain ~200000 after Slot 1 install: got {readback}"
        );
    }

    #[test]
    fn svf_retune_stages_zeroes_newly_activated_poles_and_ramps_constant_cutoff_bandpass() {
        use kontra_dsp::filter::{Pass, Shape, Svf};

        // 1. Newly-activated higher stages (1 -> 2) must not burst stale `state[1]` energy.
        let s_4pole = Shape {
            pass: Pass::Low,
            hz: 1200.0,
            stages: 2,
            ladder: None,
            damping: [0.2, 0.2, 2.0],
            gain: 1.0,
            band_2v1: false,
        };
        let mut svf = Svf::new(s_4pole);
        svf.set_cutoff(s_4pole.hz, RATE);
        let mut excite: Vec<[f32; 2]> = (0..128)
            .map(|i| {
                let v = (i as f32 * 0.16).sin() * 0.9;
                [v, -v]
            })
            .collect();
        svf.process(&mut excite);

        // Drop to 2-pole (`stages = 1`) and drain stage 0 completely to silence with zeros.
        let s_2pole = Shape {
            stages: 1,
            ..s_4pole
        };
        svf.retune(s_2pole, RATE);
        let mut silence = vec![[0.0f32; 2]; 2048];
        svf.process(&mut silence);
        assert!(
            silence[2047][0].abs() < 1e-5,
            "2-pole stage 0 should have decayed to silence: got {}",
            silence[2047][0]
        );

        // Re-activate stage 1 (`stages = 2`) on zero input: must stay completely silent (zero stale burst!).
        svf.retune(s_4pole, RATE);
        let mut check = [[0.0f32; 2]; 64];
        svf.process(&mut check);
        let stale_peak = check
            .iter()
            .map(|x| x[0].abs().max(x[1].abs()))
            .fold(0.0f32, f32::max);
        assert!(
            stale_peak < 1e-4,
            "Reactivating higher SVF stage must zero stale state[1] energy: got peak {stale_peak}"
        );

        // 2. Switching `stages` (`2 -> 1`) on `Pass::Band` near the tail of an active ramp
        //    at constant `hz` and `damping` must reset `ramp_left` to `ramp_frames()` (~72 samples)
        //    instead of stepping a 2x cascade-gain change in 2 samples, and remain split-invariant.
        let bp2 = Shape {
            pass: Pass::Band,
            hz: 1000.0,
            stages: 2,
            ladder: None,
            damping: [0.5, 0.5, 2.0],
            gain: 1.0,
            band_2v1: true,
        };
        let bp1 = Shape { stages: 1, ..bp2 };
        let tone = |start_frame: usize, len: usize| -> Vec<[f32; 2]> {
            (start_frame..start_frame + len)
                .map(|i| {
                    let v = (std::f32::consts::TAU * 1000.0 * i as f32 / RATE as f32).sin() * 0.5;
                    [v, 0.8 * v]
                })
                .collect()
        };
        let mut f_whole = Svf::new(bp2);
        f_whole.set_cutoff(bp2.hz, RATE);
        f_whole.process(&mut tone(0, 256));
        // Arm an earlier tiny gain ramp and run 70 of its 72 frames (`ramp_left == 2`).
        f_whole.retune(Shape { gain: 1.001, ..bp2 }, RATE);
        let warm = {
            let mut b = tone(256, 70);
            f_whole.process(&mut b);
            b
        };
        let last_warm = warm[69][0];
        let mut f_split = f_whole.clone();

        // Switch resonant (Q=2, k=0.5) stages 2 -> 1 near end of earlier ramp (ramp_left == 2):
        // `old_cg / unit_cg = 2.0`, so without `shape.stages != self.shape.stages` in `coeff_changed`
        // `prev_gain` (2.0 -> 1.0) would snap in 2 samples instead of ramping over 72 samples!
        let target = Shape { gain: 1.001, ..bp1 };
        f_whole.retune(target, RATE);
        f_split.retune(target, RATE);

        // Ramp span (72 frames = 1.5 ms @ 48 kHz) followed by settled span (56 frames):
        // arbitrary sub-ramp splits (e.g. 9 x 8 frames, then 7 x 8 frames) must match whole-span bit-accurately.
        let cont = tone(326, 128);
        let mut out_whole = cont.clone();
        f_whole.process(&mut out_whole[..72]);
        f_whole.process(&mut out_whole[72..]);

        let mut out_split = cont;
        for chunk in out_split.chunks_mut(8) {
            f_split.process(chunk);
        }
        let step0 = (out_split[0][0] - last_warm).abs();
        assert!(
            step0 < 0.30,
            "Constant-cutoff Pass::Band stages 2->1 transition snapped at frame 0: last_warm={last_warm}, out0={}, step0={step0}",
            out_split[0][0]
        );
        // Mid-ramp peak (frames 4..20) must still sit partway between 2x and 1x (proving 72-frame ramp armed, not 2-frame snap).
        let early_peak = out_whole[4..28]
            .iter()
            .map(|s| s[0].abs())
            .fold(0.0f32, f32::max);
        let late_peak = out_whole[80..128]
            .iter()
            .map(|s| s[0].abs())
            .fold(0.0f32, f32::max);
        assert!(
            early_peak > late_peak * 1.25,
            "72-frame ramp must still be interpolating during frames 4..28: early_peak={early_peak}, late_peak={late_peak}"
        );
        let split_err = out_whole
            .iter()
            .zip(&out_split)
            .map(|(a, b)| (a[0] - b[0]).abs().max((a[1] - b[1]).abs()))
            .fold(0.0f32, f32::max);
        assert!(
            split_err < 1e-4,
            "Constant-cutoff Pass::Band stages 2->1 whole vs 7-sample split mismatch: {split_err:e}"
        );
    }
}

mod real_dsp_routing {
    use std::sync::Arc;

    use crate::common::{RATE, l1_diff, rms, sine_buf};
    use kontra_effects::processors::{Dsp, DspUnit, Responses, processor};
    use kontra_engine::ir;
    use kontra_engine::{Engine, Event, HostNote, Plan, SampleTime, Timed, Zone};
    use kontra_kontakt_effects::{amps, cat, kolor, reverb_delight, skreamer_deluxe};
    use kontra_stream::{BlobKey, Encoding, MemSource, SampleFmt, Store, StoreConfig};
    use kontra_voice::Region;

    fn make_unit(kind: ir::EffectKind) -> DspUnit {
        let e = ir::Effect {
            kind,
            bypass: false,
            output: 1.0,
            dry: 0.0,
        };
        match processor(Some(&e), RATE, &Responses(&[], &[])) {
            Dsp::Wet(u, _) => u,
            _ => panic!("expected wet DSP unit"),
        }
    }

    #[test]
    fn group_send_levels_drive_instrument_send_fx() {
        let run = |send_level: f32| -> Vec<[f32; 2]> {
            let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
            let frames = 240u64; // 5 ms burst
            let bytes: Vec<u8> = (0..frames)
                .flat_map(|i| {
                    let s = 0.5 * (std::f32::consts::TAU * 440.0 * i as f32 / RATE as f32).sin();
                    s.to_le_bytes()
                })
                .collect();
            let fmt = SampleFmt {
                encoding: Encoding::F32,
                channels: 1,
            };
            let key = BlobKey {
                file: format!("g_send_{send_level}").into(),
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
            let region = Region {
                mix: None,
                table: None,
                sample,
                start: 0,
                end: frames,
                loops: Default::default(),
                reverse: false,
            };
            let mut plan = Plan::new(vec![Zone::new(region, 60, RATE)], 4);
            plan.groups[0].envelope.release = 64;
            plan.groups[0].inserts = vec![Some(ir::Effect {
                kind: ir::EffectKind::Sends([send_level, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0]),
                bypass: false,
                output: 1.0,
                dry: 0.0,
            })];
            // Instrument Send FX slot 0: pure-wet 30 ms delay (1440 frames @ 48 kHz)
            plan.sends = vec![Some(ir::Effect {
                kind: ir::EffectKind::Delay(ir::Delay {
                    time: ir::DelayTime::Ms(30.0),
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
                    direct: 0.0,
                }),
                bypass: false,
                output: 1.0,
                dry: 0.0,
            })];
            let mut engine = Engine::new(Arc::new(plan), store.client(), RATE);
            let note_on = [Timed {
                at: SampleTime(0),
                body: Event::NoteOn {
                    note: HostNote {
                        port: 0,
                        channel: 0,
                        key: 60,
                        id: -1,
                        clap: true,
                    },
                    velocity: 1.0,
                    tune: 0.0,
                },
            }];
            let mut out = vec![[0.0f32; 2]; 3000];
            for (i, chunk) in out.chunks_mut(256).enumerate() {
                let ev: &[Timed<Event>] = if i == 0 { &note_on } else { &[] };
                engine.process(chunk, ev);
            }
            out
        };

        let off = run(0.0);
        let on = run(1.0);
        // Dry burst finishes well before frame 600; 30 ms delayed send echo lands at 1440..1700.
        let tail_off = rms(&off[1400..1800]);
        let tail_on = rms(&on[1400..1800]);
        assert!(
            tail_off < 1e-5,
            "send=0 must leave silent send tail, got {tail_off}"
        );
        assert!(
            tail_on > 0.05,
            "send=1 must audibly drive Instrument Send FX, got {tail_on}"
        );
        assert!(
            on.iter().all(|f| f[0].is_finite() && f[1].is_finite()),
            "group send output must stay finite"
        );
    }

    #[test]
    fn raum_freeze_mutes_input_tempo_syncs_predelay_modes_and_low_shelf_act() {
        let raum_kind = |mode: ir::RaumMode,
                         predelay: ir::DelayTime,
                         predelay_feedback: f32,
                         low_shelf_hz: f32,
                         low_shelf_db: f32,
                         freeze: bool,
                         sparse: bool| {
            ir::EffectKind::Reverb(ir::Reverb {
                seconds: 1.8,
                size: 1.0,
                network: Some(ir::Network::Raum(ir::Raum {
                    mode,
                    predelay,
                    predelay_feedback,
                    low_shelf_hz,
                    freeze,
                    sparse,
                })),
                damping: 0.3,
                diffusion: 0.8,
                predelay_ms: 0.0,
                high_cut_hz: 12_000.0,
                low_shelf_db,
                stereo: 1.0,
                modulation_ms: 0.4,
                modulation_hz: 0.5,
            })
        };

        // 1. Freeze: sustains tail without decay/runaway AND mutes new input!
        let active = raum_kind(
            ir::RaumMode::Airy,
            ir::DelayTime::Ms(5.0),
            0.0,
            200.0,
            0.0,
            false,
            false,
        );
        let frozen = raum_kind(
            ir::RaumMode::Airy,
            ir::DelayTime::Ms(5.0),
            0.0,
            200.0,
            0.0,
            true,
            false,
        );
        let mut u_silent = make_unit(active.clone());
        let mut u_loud = make_unit(active);
        let mut seed = vec![[0.0f32; 2]; 4800];
        for (i, f) in seed.iter_mut().take(128).enumerate() {
            let v = 0.4 * (std::f32::consts::TAU * 300.0 * i as f32 / RATE as f32).sin();
            *f = [v, v];
        }
        let mut seed2 = seed.clone();
        u_silent.process(&mut seed);
        u_loud.process(&mut seed2);

        // Engage Freeze on both, then feed silence into u_silent vs loud 1200 Hz into u_loud.
        u_silent.set(&frozen, 120.0);
        u_loud.set(&frozen, 120.0);
        // Let 4ms freeze input gate finish closing (2048 frames ~ 42 ms)
        let mut settle_s = vec![[0.0f32; 2]; 2048];
        let mut settle_l = vec![[0.0f32; 2]; 2048];
        u_silent.process(&mut settle_s);
        u_loud.process(&mut settle_l);
        let rms_start = rms(&settle_s[1024..]);

        let mut hold_s = vec![[0.0f32; 2]; 24_000];
        let mut hold_l = sine_buf(24_000, 1200.0, 0.9);
        u_silent.process(&mut hold_s);
        u_loud.process(&mut hold_l);
        let rms_end_s = rms(&hold_s[20_000..]);
        let rms_end_l = rms(&hold_l[20_000..]);
        assert!(
            rms_start > 0.005 && rms_end_s > rms_start * 0.6 && rms_end_s < rms_start * 1.6,
            "Freeze must hold steady energy without decay or runaway: start={rms_start}, end={rms_end_s}"
        );
        assert!(
            (rms_end_l - rms_end_s).abs() < rms_end_s * 0.05 + 1e-4,
            "Freeze must mute new input from entering tank: silent_in={rms_end_s}, loud_in={rms_end_l}"
        );

        // 2. Live host tempo sync: 60 BPM (500 ms = 24000 frames) vs 180 BPM (166.7 ms = 8000 frames)
        let onset = |tempo: f32| -> usize {
            let kind = raum_kind(
                ir::RaumMode::Grounded,
                ir::DelayTime::Beats(0.5),
                0.0,
                200.0,
                0.0,
                false,
                false,
            );
            let mut u = make_unit(kind.clone());
            u.set(&kind, tempo);
            // Let predelay length fade settle before feeding impulse
            let mut warm = vec![[0.0f32; 2]; 1024];
            u.process(&mut warm);
            let mut io = vec![[0.0f32; 2]; 30_000];
            io[0] = [1.0, 1.0];
            u.process(&mut io);
            io.iter().position(|f| f[0].abs() > 1e-4).unwrap_or(0)
        };
        let on_60 = onset(60.0);
        let on_180 = onset(180.0);
        assert!(
            on_60 > on_180 * 2 + 4000,
            "Raum synced predelay must scale with live tempo: 60bpm={on_60}, 180bpm={on_180}"
        );

        // 3. Grounded / Airy / Cosmic topologies + Sparse produce distinct IRs
        let ir_for = |mode, sparse| {
            let mut u = make_unit(raum_kind(
                mode,
                ir::DelayTime::Ms(2.0),
                0.0,
                200.0,
                0.0,
                false,
                sparse,
            ));
            let mut io = vec![[0.0f32; 2]; 8192];
            io[0] = [1.0, 1.0];
            u.process(&mut io);
            io
        };
        let g = ir_for(ir::RaumMode::Grounded, false);
        let a = ir_for(ir::RaumMode::Airy, false);
        let c = ir_for(ir::RaumMode::Cosmic, false);
        let cs = ir_for(ir::RaumMode::Cosmic, true);
        assert!(l1_diff(&g, &a) > 5.0, "Grounded vs Airy must differ");
        assert!(l1_diff(&a, &c) > 5.0, "Airy vs Cosmic must differ");
        assert!(
            l1_diff(&c, &cs) > 2.0,
            "Cosmic vs Cosmic+Sparse must differ"
        );

        // 4. Active low_shelf_hz shifts low/mid attenuation
        let shelf_rms = |hz: f32| {
            let mut u = make_unit(raum_kind(
                ir::RaumMode::Airy,
                ir::DelayTime::Ms(2.0),
                0.0,
                hz,
                -20.0,
                false,
                false,
            ));
            let mut io = sine_buf(12_000, 350.0, 0.5);
            u.process(&mut io);
            rms(&io[6000..])
        };
        let low_corner = shelf_rms(80.0);
        let high_corner = shelf_rms(1200.0);
        assert!(
            low_corner > high_corner * 1.4,
            "Raising low_shelf_hz from 80 to 1200 Hz must cut 350 Hz energy: lo={low_corner}, hi={high_corner}"
        );
    }

    #[test]
    fn replika_ducker_groove_and_diffusion_are_real() {
        let base_delay = |ext: ir::ReplikaExt| {
            let mut d = ir::Delay {
                time: ir::DelayTime::Ms(50.0),
                depth_ms: 0.0,
                second_head: false,
                input: ir::IDENTITY,
                feedback: [[0.55, 0.0], [0.0, 0.55]],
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
                direct: 0.0,
            };
            d.set_replika_ext(ext);
            ir::EffectKind::Delay(d)
        };

        // 1. Real sidechain ducker: wet echo is attenuated while dry tone plays, recovers in pause
        let duck_ext = ir::ReplikaExt {
            duck_amount: 0.95,
            duck_sense: 0.9,
            duck_release: 0.15,
            shuffle: 0.0,
            feel: 0.5,
            accent: 0.5,
            diffuse: false,
            diffuse_size: 0.5,
            diffuse_amount: 0.5,
            diffuse_dense: false,
        };
        let mut u_duck = make_unit(base_delay(duck_ext));
        let mut u_noduck = make_unit(base_delay(ir::ReplikaExt {
            duck_amount: 0.0,
            ..duck_ext
        }));
        // 50 ms delay = 2400 frames. Feed loud burst on [0..4800], silence on [4800..12000].
        let mut io_duck = vec![[0.0f32; 2]; 12_000];
        let tone = sine_buf(4800, 440.0, 0.8);
        io_duck[..4800].copy_from_slice(&tone);
        let mut io_noduck = io_duck.clone();
        u_duck.process(&mut io_duck);
        u_noduck.process(&mut io_noduck);
        // During dry burst [2600..4600], wet should be heavily ducked vs noduck.
        let ratio_during = rms(&io_duck[2600..4600]) / rms(&io_noduck[2600..4600]).max(1e-6);
        // After dry stops [7600..9600] (~60-100 ms past release), wet should recover strongly.
        let ratio_after = rms(&io_duck[7600..9600]) / rms(&io_noduck[7600..9600]).max(1e-6);
        assert!(
            ratio_during < 0.35 && ratio_after > 0.75,
            "Sidechain ducker must duck during dry burst ({ratio_during:.3}) and recover after ({ratio_after:.3})"
        );

        // 2. Alternating A/B groove (Shuffle + Accent)
        let mut u_grv = make_unit(base_delay(ir::ReplikaExt {
            duck_amount: 0.0,
            duck_sense: 0.0,
            duck_release: 0.0,
            shuffle: 0.8,
            feel: 0.5,
            accent: 0.9,
            diffuse: false,
            diffuse_size: 0.5,
            diffuse_amount: 0.5,
            diffuse_dense: false,
        }));
        let mut grv_io = vec![[0.0f32; 2]; 9000];
        grv_io[0] = [1.0, 1.0];
        u_grv.process(&mut grv_io);
        let peak_in = |lo: usize, hi: usize| {
            (lo..hi)
                .max_by(|&a, &b| grv_io[a][0].abs().total_cmp(&grv_io[b][0].abs()))
                .unwrap()
        };
        let e1 = peak_in(2600, 3500);
        let e2 = peak_in(4400, 5200);
        let e3 = peak_in(7400, 8300);
        let dt1 = e1;
        let dt2 = e2 - e1;
        let dt3 = e3 - e2;
        assert!(
            dt1 > dt2 + 800 && dt3 > dt2 + 800,
            "Shuffle must alternate long/short/long intervals: dt1={dt1}, dt2={dt2}, dt3={dt3}"
        );
        // Accent = 0.9 boosts odd repeats relative to even repeats beyond plain 0.55 feedback decay
        let p1 = grv_io[e1][0].abs();
        let p2 = grv_io[e2][0].abs();
        assert!(
            p2 / p1 < 0.40,
            "Accent must attenuate tap B relative to tap A: p1={p1}, p2={p2}"
        );

        // 3. Diffusion mode smears a single impulse into many active non-zero samples
        let active_samples = |diffuse: bool| {
            let mut u = make_unit(base_delay(ir::ReplikaExt {
                duck_amount: 0.0,
                duck_sense: 0.0,
                duck_release: 0.0,
                shuffle: 0.0,
                feel: 0.5,
                accent: 0.5,
                diffuse,
                diffuse_size: 0.7,
                diffuse_amount: 0.85,
                diffuse_dense: true,
            }));
            let mut io = vec![[0.0f32; 2]; 6000];
            io[0] = [1.0, 1.0];
            u.process(&mut io);
            io[2200..5500].iter().filter(|f| f[0].abs() > 1e-3).count()
        };
        let bare = active_samples(false);
        let diffused = active_samples(true);
        assert!(
            diffused > bare * 20 && diffused > 100,
            "Diffusion mode must smear impulse into dense cluster: bare={bare}, diffused={diffused}"
        );
    }

    #[test]
    fn dirt_dual_stage_topologies_and_independent_stage_b() {
        let run = |d: kolor::dirt::Dirt| {
            let mut u = make_unit(ir::EffectKind::ColorSat(kolor::dirt::color_sat(d)));
            let mut io = sine_buf(2048, 220.0, 0.5);
            u.process(&mut io);
            io
        };
        let base = kolor::dirt::Dirt {
            drive_a: 0.85,
            amount_a: 0.9,
            bias_a: 0.2,
            tilt_a: 0.2,
            mode_a: 0,
            drive_b: 0.85,
            amount_b: 0.9,
            bias_b: 0.8,
            tilt_b: 0.85,
            mode_b: 2,
            blend: 0.65,
            mix: 1.0,
            safety_a: false,
            safety_b: false,
            routing: 0,
        };
        let ab = run(kolor::dirt::Dirt { routing: 0, ..base });
        let ba = run(kolor::dirt::Dirt { routing: 1, ..base });
        let par = run(kolor::dirt::Dirt { routing: 2, ..base });
        let b_mod = run(kolor::dirt::Dirt {
            drive_b: 0.1,
            mode_b: 1,
            ..base
        });
        assert!(
            l1_diff(&ab[256..], &ba[256..]) > 5.0,
            "A->B must differ from B->A"
        );
        assert!(
            l1_diff(&ab[256..], &par[256..]) > 5.0,
            "A->B must differ from Parallel"
        );
        assert!(
            l1_diff(&ba[256..], &par[256..]) > 5.0,
            "B->A must differ from Parallel"
        );
        assert!(
            l1_diff(&ab[256..], &b_mod[256..]) > 5.0,
            "Changing Stage B alone must change output"
        );
    }

    #[test]
    fn wow_flutter_three_modulators_saturation_and_gated_noise() {
        let wf_kind = |ext: ir::WowFlutterExt| {
            let mut d = ir::Delay {
                time: ir::DelayTime::Ms(5.0),
                depth_ms: 0.0,
                second_head: false,
                input: ir::IDENTITY,
                feedback: [[0.0; 2]; 2],
                output: ir::IDENTITY,
                damping_hz: 18_000.0,
                low_cut_hz: 0.0,
                steep_low_cut: false,
                body: std::borrow::Cow::Borrowed(&[]),
                triangle_s: None,
                shape: std::borrow::Cow::Borrowed(&[]),
                noise: [0.0; 2],
                high_shelf: None,
                spread_ms: 0.0,
                rate: ir::Rate::Hz(1.5),
                phase: 0.0,
                direct: 0.0,
            };
            d.set_wow_flutter_ext(ext);
            ir::EffectKind::Delay(d)
        };
        let zero = ir::WowFlutterExt {
            wow: 0.0,
            flutter: 0.0,
            scrape: 0.0,
            speed: 0.5,
            stereo: 0.5,
            age: 0.0,
            saturation: 0.0,
            gate: false,
        };
        let run_tone = |ext| {
            let mut u = make_unit(wf_kind(ext));
            let mut io = sine_buf(8192, 1000.0, 0.5);
            u.process(&mut io);
            io
        };
        let clean = run_tone(zero);
        let wow = run_tone(ir::WowFlutterExt { wow: 0.8, ..zero });
        let flut = run_tone(ir::WowFlutterExt {
            flutter: 0.8,
            ..zero
        });
        let scr = run_tone(ir::WowFlutterExt {
            scrape: 0.8,
            ..zero
        });
        assert!(
            l1_diff(&clean[512..], &wow[512..]) > 50.0,
            "Wow must modulate phase"
        );
        assert!(
            l1_diff(&clean[512..], &flut[512..]) > 20.0,
            "Flutter must modulate phase"
        );
        assert!(
            l1_diff(&clean[512..], &scr[512..]) > 5.0,
            "Scrape must modulate phase"
        );
        assert!(
            l1_diff(&wow[512..], &flut[512..]) > 50.0,
            "Wow & Flutter must be distinct"
        );

        // Continuous saturation increases harmonic distortion smoothly
        let sat_lo = run_tone(ir::WowFlutterExt {
            saturation: 0.25,
            ..zero
        });
        let sat_hi = run_tone(ir::WowFlutterExt {
            saturation: 0.85,
            ..zero
        });
        assert!(
            l1_diff(&clean[512..], &sat_hi[512..]) > l1_diff(&clean[512..], &sat_lo[512..]) * 1.5,
            "Continuous saturation must scale smoothly"
        );

        // Gated noise: quiet on silence, rises when signal is present
        let mut u_gated = make_unit(wf_kind(ir::WowFlutterExt {
            scrape: 0.9,
            age: 0.9,
            gate: true,
            ..zero
        }));
        let mut sil = vec![[0.0f32; 2]; 2048];
        u_gated.process(&mut sil);
        let mut u_ungated = make_unit(wf_kind(ir::WowFlutterExt {
            scrape: 0.9,
            age: 0.9,
            gate: false,
            ..zero
        }));
        let mut sil_un = vec![[0.0f32; 2]; 2048];
        u_ungated.process(&mut sil_un);
        assert!(
            rms(&sil[512..]) < 1e-5 && rms(&sil_un[512..]) > 1e-4,
            "Gated noise must mute during silence ({}) while ungated hisses ({})",
            rms(&sil[512..]),
            rms(&sil_un[512..])
        );
    }

    #[test]
    fn reverb_delight_spring_a_and_b_are_distinct_and_mapped_correctly() {
        let eff_a = reverb_delight::effect(reverb_delight::ReverbDelight {
            verb_type: 0,
            verb_volume: 1.0,
            ..reverb_delight::INIT
        });
        let eff_b = reverb_delight::effect(reverb_delight::ReverbDelight {
            verb_type: 1,
            verb_volume: 1.0,
            ..reverb_delight::INIT
        });
        assert!(matches!(
            eff_a,
            ir::EffectKind::ReverbDelight(ir::ReverbDelight {
                verb_type: ir::DelightType::SpringA,
                ..
            })
        ));
        assert!(matches!(
            eff_b,
            ir::EffectKind::ReverbDelight(ir::ReverbDelight {
                verb_type: ir::DelightType::SpringB,
                ..
            })
        ));
        let run = |k| {
            let mut u = make_unit(k);
            let mut io = vec![[0.0f32; 2]; 4096];
            io[0] = [1.0, 1.0];
            u.process(&mut io);
            io
        };
        let a = run(eff_a);
        let b = run(eff_b);
        assert!(
            l1_diff(&a[64..], &b[64..]) > 5.0,
            "Spring A and Spring B must produce measurably distinct dispersive IRs"
        );
    }

    #[test]
    fn bass_invader_cat_and_skreamer_deluxe_real_dsp() {
        // 1. Bass Invader: lo-mid (250 Hz) and hi-mid (1050 Hz) act independently!
        let bi_rms = |lo_mid: f32, hi_mid: f32, hz: f32| {
            let k = ir::EffectKind::AmpStack(amps::bass_invader::amp(
                amps::bass_invader::BassInvader {
                    lo_mid,
                    hi_mid,
                    volume: 0.25,
                    boost: 0.0,
                    ..amps::bass_invader::INIT
                },
            ));
            let mut u = make_unit(k);
            let mut io = sine_buf(4096, hz, 0.05);
            u.process(&mut io);
            rms(&io[1024..])
        };
        let lo_boost_250 = bi_rms(1.0, 0.5, 250.0) / bi_rms(0.0, 0.5, 250.0);
        let lo_boost_1050 = bi_rms(1.0, 0.5, 1050.0) / bi_rms(0.0, 0.5, 1050.0);
        let hi_boost_1050 = bi_rms(0.5, 1.0, 1050.0) / bi_rms(0.5, 0.0, 1050.0);
        let hi_boost_250 = bi_rms(0.5, 1.0, 250.0) / bi_rms(0.5, 0.0, 250.0);
        assert!(
            lo_boost_250 > 2.5 && lo_boost_250 > lo_boost_1050 * 2.0,
            "Bass Invader lo_mid must selectively target ~250 Hz: 250={lo_boost_250:.2}, 1050={lo_boost_1050:.2}"
        );
        assert!(
            hi_boost_1050 > 2.5 && hi_boost_1050 > hi_boost_250 * 2.0,
            "Bass Invader hi_mid must selectively target ~1050 Hz: 1050={hi_boost_1050:.2}, 250={hi_boost_250:.2}"
        );

        // 2. Cat (ProCo RAT): op-amp slew-rate limiting attenuates hot HF relative to LF + reverse-slope Filter
        let cat_rms = |dist: f32, filter: f32, hz: f32, amp: f32| {
            let k = ir::EffectKind::AmpStack(cat::amp(cat::Cat {
                distortion: dist,
                filter,
                volume: 0.7,
                ..cat::INIT
            }));
            let mut u = make_unit(k);
            let mut io = sine_buf(4096, hz, amp);
            u.process(&mut io);
            rms(&io[1024..])
        };
        let hf_hot = cat_rms(0.95, 0.0, 6000.0, 0.6);
        let lf_hot = cat_rms(0.95, 0.0, 200.0, 0.6);
        assert!(
            hf_hot < lf_hot * 0.75,
            "Cat LM308 slew-rate limiter must attenuate hot HF ({hf_hot:.4}) vs LF ({lf_hot:.4})"
        );
        let filt_open = cat_rms(0.5, 0.0, 4000.0, 0.2);
        let filt_dark = cat_rms(0.5, 0.9, 4000.0, 0.2);
        assert!(
            filt_dark < filt_open * 0.5,
            "Cat reverse-slope Filter must darken highs as filter rises: open={filt_open:.4}, dark={filt_dark:.4}"
        );

        // 3. Skreamer Deluxe: runs real Overdrive DSP across all 3 modes
        let sk_run = |mode: i32, drive: f32| {
            let k =
                ir::EffectKind::AmpStack(skreamer_deluxe::amp(skreamer_deluxe::SkreamerDeluxe {
                    mode,
                    drive,
                    ..skreamer_deluxe::INIT
                }));
            let mut u = make_unit(k);
            let mut io = sine_buf(4096, 330.0, 0.25);
            u.process(&mut io);
            io
        };
        let m0 = sk_run(0, 0.7);
        let m1 = sk_run(1, 0.7);
        let m2 = sk_run(2, 0.7);
        let low_drv = sk_run(0, 0.1);
        assert!(
            rms(&m0[1024..]) > 0.05,
            "Skreamer Deluxe must produce real audio"
        );
        assert!(
            l1_diff(&m0[1024..], &m1[1024..]) > 2.0,
            "Mode 0 vs 1 must differ"
        );
        assert!(
            l1_diff(&m0[1024..], &m2[1024..]) > 2.0,
            "Mode 0 vs 2 must differ"
        );
        assert!(
            l1_diff(&m0[1024..], &low_drv[1024..]) > 5.0,
            "Drive must affect Overdrive"
        );
    }

    #[test]
    fn w2_jester3_click_and_stale_buffer_regressions() {
        use std::borrow::Cow;

        use kontra_dsp::delay::{
            ModDelay, ReplikaSettings, Settings as DelaySettings, WowFlutter, WowFlutterSettings,
        };
        use kontra_dsp::reverb::{Fdn, RaumMode, RaumSettings, Settings as FdnSettings};

        // 1. WowFlutter silent input with high saturation & gate=true must stay < 1e-6 (no DC-step pop).
        let mut wf = WowFlutter::new(
            WowFlutterSettings {
                saturation: 0.8,
                gate: true,
                wow: 0.5,
                flutter: 0.4,
                scrape: 0.3,
                age: 0.5,
                ..WowFlutterSettings::default()
            },
            RATE,
        );
        let mut sil = vec![[0.0f32; 2]; 2048];
        wf.process(&mut sil);
        let pk = sil
            .iter()
            .flat_map(|s| s.iter())
            .fold(0.0f32, |m, v| m.max(v.abs()));
        assert!(
            pk < 1e-6,
            "WowFlutter must not emit DC-step pop on pure silence, got peak={pk:.6}"
        );

        // 2. Raum Cosmic Freeze toggle & mode/predelay changes must not click or bypass Fade.
        let s0 = FdnSettings {
            seconds: 2.5,
            size: 0.6,
            damping: 0.3,
            diffusion: 0.7,
            predelay_ms: 20.0,
            high_cut_hz: 12_000.0,
            low_shelf_db: 0.0,
            stereo: 1.0,
            modulation_ms: 0.3,
            modulation_hz: 0.5,
        };
        let mut cfg = RaumSettings {
            mode: RaumMode::Cosmic,
            sparse: false,
            freeze: false,
            predelay_feedback: 0.3,
            low_shelf_hz: 150.0,
        };
        let mut fdn = Fdn::new_raum(s0, cfg, RATE);
        let mut warm = sine_buf(4096, 440.0, 0.3);
        fdn.process(&mut warm);
        let last_before = warm[warm.len() - 1];
        cfg.freeze = true;
        fdn.set_raum(s0, cfg);
        let mut frozen = vec![[0.0f32; 2]; 1024];
        fdn.process(&mut frozen);
        let step_l = (frozen[0][0] - last_before[0]).abs();
        let step_r = (frozen[0][1] - last_before[1]).abs();
        assert!(
            step_l.max(step_r) < 0.08,
            "Raum Cosmic Freeze toggle must stay phase-continuous without click, got step=({step_l:.4}, {step_r:.4})"
        );
        // Changing mode + predelay simultaneously must fade wet out rather than jumping lengths at full gain.
        let s1 = FdnSettings {
            predelay_ms: 60.0,
            ..s0
        };
        let cfg1 = RaumSettings {
            mode: RaumMode::Grounded,
            freeze: false,
            ..cfg
        };
        fdn.set_raum(s1, cfg1);
        let mut trans = vec![[0.0f32; 2]; 1024];
        fdn.process(&mut trans);
        assert!(trans.iter().flat_map(|s| s.iter()).all(|v| v.is_finite()));

        // 3. Replika groove toggle (shuffle 0.5 -> 0.0 -> 0.5) must flush ring_b without stale burst.
        let mut base = DelaySettings {
            ms: 40.0,
            depth_ms: 0.0,
            second_head: false,
            input: [[1.0, 0.0], [0.0, 1.0]],
            feedback: [[0.5, 0.0], [0.0, 0.5]],
            output: [[1.0, 0.0], [0.0, 1.0]],
            damping_hz: 18_000.0,
            low_cut_hz: 20.0,
            steep_low_cut: false,
            body: Cow::Borrowed(&[]),
            triangle_s: None,
            shape: Cow::Borrowed(&[]),
            noise: [0.0; 2],
            high_shelf: None,
            spread_ms: 0.0,
            lfo_hz: 0.0,
            phase: 0.0,
            direct: 0.0,
        };
        let mut rcfg = ReplikaSettings {
            duck_amount: 0.0,
            duck_sense: 0.5,
            duck_release: 0.3,
            shuffle: 0.5,
            feel: 0.5,
            accent: 0.5,
            diffuse: false,
            diffuse_size: 0.5,
            diffuse_amount: 0.0,
            diffuse_dense: false,
        };
        let mut dly = ModDelay::new_replika(base.clone(), rcfg, RATE, 1000.0);
        let mut burst = sine_buf(4096, 500.0, 0.6);
        dly.process(&mut burst);
        // Turn groove off and drain 1s (25× the 40ms delay) so both ring and ring_b flush to < 1e-6.
        rcfg.shuffle = 0.0;
        dly.set_replika(base.clone(), rcfg);
        let mut drain = vec![[0.0f32; 2]; 48_000];
        dly.process(&mut drain);
        // Turn groove back on with silence — must NOT replay stale echoes from ring_b!
        rcfg.shuffle = 0.5;
        base.feedback = [[0.0; 2]; 2];
        dly.set_replika(base, rcfg);
        let mut reopen = vec![[0.0f32; 2]; 4096];
        dly.process(&mut reopen);
        let stale_pk = reopen
            .iter()
            .flat_map(|s| s.iter())
            .fold(0.0f32, |m, v| m.max(v.abs()));
        assert!(
            stale_pk < 1e-4,
            "Replika re-enabling groove must not blast stale ring_b echoes, got peak={stale_pk:.6}"
        );
    }
}

mod click_audit {
    use std::sync::Arc;

    use crate::common::{
        RATE, cc_at as cc, off_at as note_off, on_at as note_on, render_blocks, saw_region,
        sine_region,
    };
    use kontra_engine::{Engine, Event, Group, Plan, Timed, Zone, ir};
    use kontra_stream::{Store, StoreConfig};
    use kontra_voice::Ahdsr;

    fn render(engine: &mut Engine, events: &[Timed<Event>], total: usize) -> Vec<[f32; 2]> {
        render_blocks(engine, events, total, 128)
    }

    /// Bug #1: Polyphony crossing 3 -> 4 -> 3 with a PreAmp LP4 SVF filter must NOT
    /// produce an integrator scale-mismatch click when voices enter/leave the 4-voice
    /// SIMD filter batch.
    #[test]
    fn polyphony_3_to_4_to_3_svf_transition_has_no_click() {
        let mut store = Store::new(StoreConfig::DEFAULT).expect("store");
        let region = sine_region(&mut store, "svf_trans", 220.0, 48_000);
        let mut grp = Group::standard();
        grp.envelope = Ahdsr {
            attack: 480,
            hold: 0,
            decay: 2_400,
            sustain: 0.8,
            release: 2_400,
            ..Ahdsr::GATE
        };
        grp.inserts = vec![Some(ir::Effect {
            kind: ir::EffectKind::Filter(ir::Filter {
                pass: ir::Pass::Low,
                hz: 800.0,
                stages: 2,
                ladder: None,
                damping: [0.5, 0.5, 0.0],
                gain: 1.0,
                octaves: 4.0,
                q_octaves: 0.0,
                band_2v1: false,
            }),
            bypass: false,
            output: 1.0,
            dry: 0.0,
        })];
        // Per-voice modulation (Velocity -> FilterCutoff) keeps this filter per-voice.
        grp.mods = vec![ir::Mod {
            name: "vel_cut".into(),
            slot: 0,
            target: 0,
            bypass: false,
            route: ir::ModRoute::new(
                ir::Source::Velocity,
                ir::ParamAddr::FilterCutoff { insert: 0 },
                0.5,
            ),
        }];
        grp.refresh_mod_mask();

        let mut zone = Zone::new(region, 60, RATE);
        zone.gain = 0.05; // Deliberately low gain so PreAmp vs PostAmp differs by 20x!
        zone.group = 0;

        let mut plan = Plan::new(vec![zone], 16);
        plan.groups = vec![grp];

        let mut engine = Engine::new(Arc::new(plan), store.client(), RATE);
        let events = vec![
            note_on(0, 60, 0.9),
            note_on(0, 64, 0.9),
            note_on(0, 67, 0.9),
            // At frame 1024, 4th voice enters -> crosses 3 -> 4 batch boundary!
            note_on(1024, 72, 0.9),
            // At frame 2048, 4th voice releases -> crosses 4 -> 3 when it finishes!
            note_off(2048, 72),
        ];
        let out = render(&mut engine, &events, 8192);

        // A 220 Hz sine at gain 0.05 × 0.5 × 4 voices has max amplitude ~0.10 and
        // max sample-to-sample delta < 0.005. A PreAmp/PostAmp state mismatch causes
        // a massive spike >> 0.02 at frame 1024!
        let mut max_delta = 0.0f32;
        let mut worst_at = 0usize;
        for i in 1..out.len() {
            let d = (out[i][0] - out[i - 1][0])
                .abs()
                .max((out[i][1] - out[i - 1][1]).abs());
            if d > max_delta {
                max_delta = d;
                worst_at = i;
            }
        }
        assert!(
            max_delta < 0.015,
            "SVF 3->4->3 polyphony transition clicked! max |y[n]-y[n-1]| = {max_delta:.6} at frame {worst_at}"
        );
    }

    /// Bug #2: Rapid CC1 filter cutoff sweep across 4+ voices must smoothly ramp
    /// SVF coefficients in the SIMD batch (matching scalar `Svf::process`) instead
    /// of stepping instantaneously on 64-sample boundaries.
    #[test]
    fn batched_4voice_svf_cutoff_sweep_has_no_step_clicks() {
        let mut store = Store::new(StoreConfig::DEFAULT).expect("store");
        let region = sine_region(&mut store, "svf_sweep", 330.0, 48_000);
        let mut grp = Group::standard();
        grp.envelope = Ahdsr {
            attack: 480,
            hold: 0,
            decay: 0,
            sustain: 1.0,
            release: 2400,
            ..Ahdsr::GATE
        };
        grp.inserts = vec![Some(ir::Effect {
            kind: ir::EffectKind::Filter(ir::Filter {
                pass: ir::Pass::Low,
                hz: 300.0,
                stages: 2,
                ladder: None,
                damping: [0.3, 0.3, 0.0],
                gain: 1.0,
                octaves: 5.0,
                q_octaves: 0.0,
                band_2v1: false,
            }),
            bypass: false,
            output: 1.0,
            dry: 0.0,
        })];
        // Velocity keeps filter per-voice, CC1 sweeps cutoff aggressively.
        grp.mods = vec![
            ir::Mod {
                name: "vel_cut".into(),
                slot: 0,
                target: 0,
                bypass: false,
                route: ir::ModRoute::new(
                    ir::Source::Velocity,
                    ir::ParamAddr::FilterCutoff { insert: 0 },
                    0.2,
                ),
            },
            ir::Mod {
                name: "cc1_cut".into(),
                slot: 1,
                target: 0,
                bypass: false,
                route: ir::ModRoute::new(
                    ir::Source::Controller(1),
                    ir::ParamAddr::FilterCutoff { insert: 0 },
                    0.9,
                ),
            },
        ];
        grp.refresh_mod_mask();

        let mut zone = Zone::new(region, 60, RATE);
        zone.gain = 0.2;
        zone.group = 0;

        let mut plan = Plan::new(vec![zone], 16);
        plan.groups = vec![grp];

        let mut engine = Engine::new(Arc::new(plan), store.client(), RATE);
        let mut events = vec![
            cc(0, 1, 20),
            note_on(0, 60, 0.8),
            note_on(0, 62, 0.85),
            note_on(0, 64, 0.9),
            note_on(0, 65, 0.95),
        ];
        // Sudden large CC1 jump at frame 1024 (after attack settles).
        events.push(cc(1024, 1, 120));
        events.push(cc(1536, 1, 10));

        let out = render(&mut engine, &events, 3072);
        let mut boundary_max = 0.0f32;
        let mut interior_max = 0.0f32;
        for i in 512..out.len() {
            let d = (out[i][0] - out[i - 1][0]).abs();
            if i % 64 <= 2 || i % 64 >= 62 {
                boundary_max = boundary_max.max(d);
            } else {
                interior_max = interior_max.max(d);
            }
        }
        assert!(
            boundary_max <= interior_max * 2.5 + 0.01,
            "4-voice SIMD SVF cutoff sweep stepped at 64-frame boundary! boundary_max={boundary_max:.6}, interior_max={interior_max:.6}"
        );
    }

    /// Promoted group-shared CC1 linear filter sweeps smoothly with zero clicks
    /// across multiple polyphonic voices and responds identically to CC1 changes.
    #[test]
    fn group_shared_cc1_filter_sweep_is_click_free() {
        let mut store = Store::new(StoreConfig::DEFAULT).expect("store");
        let region = sine_region(&mut store, "shared_cc1", 220.0, 48_000);
        let mut grp = Group::standard();
        grp.inserts = vec![Some(ir::Effect {
            kind: ir::EffectKind::Filter(ir::Filter {
                pass: ir::Pass::Low,
                hz: 60.0,
                stages: 2,
                ladder: None,
                damping: [0.7, 0.7, 0.0],
                gain: 1.0,
                octaves: 5.0,
                q_octaves: 0.0,
                band_2v1: false,
            }),
            bypass: false,
            output: 1.0,
            dry: 0.0,
        })];
        grp.mods = vec![ir::Mod {
            name: "cc1_cut".into(),
            slot: 0,
            target: 0,
            bypass: false,
            route: ir::ModRoute::new(
                ir::Source::Controller(1),
                ir::ParamAddr::FilterCutoff { insert: 0 },
                1.0,
            ),
        }];
        grp.refresh_mod_mask();

        let mut zone = Zone::new(region, 60, RATE);
        zone.gain = 0.25;
        zone.group = 0;
        let mut plan = Plan::new(vec![zone], 16);
        plan.groups = vec![grp];

        let mut engine = Engine::new(Arc::new(plan), store.client(), RATE);
        let mut events = vec![
            note_on(0, 60, 0.9),
            note_on(0, 64, 0.9),
            note_on(0, 67, 0.9),
            note_on(0, 72, 0.9),
        ];
        for step in 0..32u64 {
            let val = ((step * 4).min(127)) as u8;
            events.push(cc(256 + step * 128, 1, val));
        }
        let out = render(&mut engine, &events, 8192);
        let max_delta = out
            .windows(2)
            .map(|w| (w[1][0] - w[0][0]).abs().max((w[1][1] - w[0][1]).abs()))
            .fold(0.0f32, f32::max);
        let max_d2 = out
            .windows(3)
            .map(|w| {
                (w[2][0] - 2.0 * w[1][0] + w[0][0])
                    .abs()
                    .max((w[2][1] - 2.0 * w[1][1] + w[0][1]).abs())
            })
            .fold(0.0f32, f32::max);
        let peak = out
            .iter()
            .map(|f| f[0].abs().max(f[1].abs()))
            .fold(0.0f32, f32::max);
        let rms = |sl: &[[f32; 2]]| {
            (sl.iter().map(|f| f[0] * f[0] + f[1] * f[1]).sum::<f32>() / (2.0 * sl.len() as f32))
                .sqrt()
        };
        let early_rms = rms(&out[64..256]);
        let late_rms = rms(&out[out.len() - 1024..]);
        assert!(peak > 0.1, "expected audible filtered signal, peak={peak}");
        assert!(
            late_rms > early_rms * 3.0,
            "expected CC1 filter sweep to open cutoff (60 Hz -> 1920 Hz): early_rms={early_rms} late_rms={late_rms}"
        );
        // Analytical max slope of 4 in-phase sines (220/277/330/440 Hz @ 0.25) is 0.0415;
        // analytical max 2nd-difference is 0.0019 (any step click jumps d2 by >= step size).
        assert!(
            max_delta < 0.046 && max_d2 < 0.004,
            "group-shared CC1 filter sweep clicked: max_delta={max_delta} max_d2={max_d2} peak={peak}"
        );
    }

    /// Regression proof for C1 + C5:
    /// 4->3 and 8->7 voice transitions during a live resonant LP4 cutoff sweep with
    /// unaligned 1-sample MIDI splits must produce ZERO snap-back pop!
    #[test]
    fn polyphony_4_to_3_and_8_to_7_live_resonant_lp4_sweep_has_no_snapback_pop() {
        for &voices in &[4usize, 8usize] {
            let mut store = Store::new(StoreConfig::DEFAULT).expect("store");
            let region = saw_region(
                &mut store,
                &format!("c1_lp4_sweep_{voices}v"),
                220.0,
                24_000,
            );
            let mut grp = Group::standard();
            grp.envelope = Ahdsr {
                attack: 64,
                decay: 1,
                sustain: 1.0,
                release: 480,
                ..Ahdsr::GATE
            };
            grp.inserts = vec![Some(ir::Effect {
                kind: ir::EffectKind::Filter(ir::Filter {
                    pass: ir::Pass::Low,
                    hz: 120.0,
                    stages: 2,
                    ladder: None,
                    damping: [0.35, 0.35, 1.0],
                    gain: 1.0,
                    octaves: 7.0,
                    q_octaves: 0.0,
                    band_2v1: false,
                }),
                bypass: false,
                output: 1.0,
                dry: 0.0,
            })];
            grp.mods = vec![ir::Mod {
                name: "cc1_cut".into(),
                slot: 0,
                target: 0,
                bypass: false,
                route: ir::ModRoute::new(
                    ir::Source::Controller(1),
                    ir::ParamAddr::FilterCutoff { insert: 0 },
                    1.0,
                ),
            }];
            grp.refresh_mod_mask();

            let mut zone = Zone::new(region, 60, RATE);
            zone.gain = 0.12;
            zone.group = 0;
            let mut plan = Plan::new(vec![zone], 32);
            plan.groups = vec![grp];

            let mut engine = Engine::new(Arc::new(plan), store.client(), RATE);
            let mut events = Vec::new();
            for v in 0..voices {
                events.push(note_on(0, 56 + v as u8, 0.9));
            }
            // Sweep CC1 from 0 -> 127 on intentionally unaligned (1-sample offset!) timestamps
            // to stress BOTH C1 (batched LP4 prev_g staleness) and C5 (1-sample event splits).
            for step in 0..32u64 {
                let at = 257 + step * 97;
                events.push(cc(at, 1, ((step * 4).min(127)) as u8));
            }
            // Drop one voice (4->3 or 8->7) right after the sweep has opened the filter wide,
            // forcing the remaining 3 or 7 voices out of the 4v/8v batch into scalar / 4v+scalar!
            events.push(note_off(2200, 56));
            events.sort_by_key(|e| e.at.0);

            let out = render(&mut engine, &events, 4800);
            // Inspect the entire post-attack window (especially around drop at 2200..3000)
            // for any snap-back pop (2nd-difference spike).
            let window = &out[200..];
            let peak = window
                .iter()
                .map(|f| f[0].abs().max(f[1].abs()))
                .fold(0.0f32, f32::max);
            let max_d2 = window
                .windows(3)
                .map(|w| {
                    (w[2][0] - 2.0 * w[1][0] + w[0][0])
                        .abs()
                        .max((w[2][1] - 2.0 * w[1][1] + w[0][1]).abs())
                })
                .fold(0.0f32, f32::max);
            assert!(
                peak > 0.1,
                "{voices}v: expected audible output, peak={peak}"
            );
            assert!(
                max_d2 < 0.08 * peak + 0.02,
                "{voices}v->{0}v LP4 sweep snapped/popped: max_d2={max_d2} peak={peak}",
                voices - 1
            );
        }
    }

    /// Regression proof for C2 + N4:
    /// `mix_out_multi` with `$OUTPUT_TYPE_AUX_OUT` + active send delay FX must NOT
    /// double-process `self.sends[aux]` AND must keep the aux stem tail ringing
    /// smoothly after `aux_dirty[aux]` drops to 0.
    #[test]
    fn mix_out_multi_aux_out_no_double_process_and_smooth_tail_c2_n4() {
        use kontra_engine::{Callbacks, Controls, EnginePars, LookPars, ScriptPlan};
        use kontra_ksp::{CallbackKind, FIRST_UI_ID, SYMBOL_BASE};

        let src = r#"
on note
    redirect_output($EVENT_ID, $OUTPUT_TYPE_AUX_OUT, 0)
end on
"#;
        let compiled = kontra_ksp::compile(src, &[]).expect("compile aux redirect script");
        let entry = |kind| compiled.callback(kind, None);
        let script_plan = ScriptPlan {
            program: compiled.program.clone(),
            callbacks: Callbacks {
                init: entry(CallbackKind::Init),
                note: entry(CallbackKind::Note),
                release: entry(CallbackKind::Release),
                controller: entry(CallbackKind::Controller),
                rpn: entry(CallbackKind::Rpn),
                nrpn: entry(CallbackKind::Nrpn),
                poly_at: entry(CallbackKind::PolyAt),
                note_controller: entry(CallbackKind::NoteController),
                midi_in: entry(CallbackKind::MidiIn),
                persistence_changed: entry(CallbackKind::PersistenceChanged),
                listener: entry(CallbackKind::Listener),
                pgs_changed: entry(CallbackKind::PgsChanged),
                ui_controls: entry(CallbackKind::UiControls),
                ui_update: entry(CallbackKind::UiUpdate),
                async_complete: entry(CallbackKind::AsyncComplete),
                ui_control: vec![],
                widget: None,
            },
            coroutines: 32,
            hears_own_releases: true,
            held_release_ends_children: true,
            controls: Controls {
                first: FIRST_UI_ID,
                look: LookPars::default(),
                ..Controls::default()
            },
            module_pars: EnginePars {
                first: SYMBOL_BASE,
                by_id: vec![None; compiled.symbols.len()].into(),
                readouts: vec![None; compiled.symbols.len()].into(),
                owners: vec![None; compiled.symbols.len()].into(),
                accepts: vec![None; compiled.symbols.len()].into(),
            },
            view: None,
            links: vec![],
            reverb_laws: ir::ReverbControls::from_fn(|_| ir::Law::Linear { lo: 0.0, hi: 1.0 }),
            reverb_networks: vec![],
            lfo_units: vec![],
            warp_modes: vec![],
            mod_kinds: vec![],
            knobs: vec![],
            foreign: None,
            files: None,
            arrays: vec![],
            data: vec![],
            text_data: vec![],
            source_folder: None,
            library_folder: None,
            rc_folder: None,
            factory_folder: None,
            restore: vec![],
            restore_texts: vec![],
            midi_channel: None,
        };

        let mut store = Store::new(StoreConfig::DEFAULT).expect("store");
        let region = sine_region(&mut store, "c2_aux_tail", 440.0, 24_000);
        let mut grp = Group::standard();
        grp.envelope = Ahdsr {
            attack: 16,
            decay: 1,
            sustain: 1.0,
            release: 64,
            ..Ahdsr::GATE
        };
        let mut zone = Zone::new(region, 60, RATE);
        zone.gain = 0.8;
        zone.group = 0;

        let mut plan = Plan::new(vec![zone], 16);
        plan.groups = vec![grp];
        plan.scripts = vec![script_plan];
        // Configure Send 0 with a 25 ms (1200-sample @ 48 kHz) delay with 0.5 feedback.
        let diag = |g| [[g, 0.0], [0.0, g]];
        plan.sends = vec![Some(ir::Effect {
            kind: ir::EffectKind::Delay(ir::Delay {
                direct: 0.0,
                time: ir::DelayTime::Ms(25.0),
                depth_ms: 0.0,
                second_head: false,
                input: diag(1.0),
                feedback: diag(0.5),
                output: diag(1.0),
                damping_hz: 20_000.0,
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
            dry: 1.0,
        })];

        let mut engine = Engine::new(Arc::new(plan), store.client(), RATE);
        let total = 4800usize;
        let mut main_out = vec![[0.0f32; 2]; total];
        let mut aux0_out = vec![[0.0f32; 2]; total];

        // Play a short 256-sample note on AUX 0 (note-off at 256, release = 64 -> voice silent by ~350).
        let evs = [note_on(0, 60, 1.0), note_off(256, 60)];
        let mut pos = 0usize;
        while pos < total {
            let len = 64.min(total - pos);
            let end = pos + len;
            let slice_evs: Vec<Timed<Event>> = evs
                .iter()
                .copied()
                .filter(|e| (pos as u64..end as u64).contains(&e.at.0))
                .collect();
            engine.process_multi(
                &mut [&mut main_out[pos..end], &mut aux0_out[pos..end]],
                &slice_evs,
            );
            pos = end;
        }

        // 1. Main bus must stay completely silent (no tail leaked from `self.sends[0]` into `main_span`!).
        let main_peak = main_out
            .iter()
            .map(|f| f[0].abs().max(f[1].abs()))
            .fold(0.0f32, f32::max);
        assert!(
            main_peak < 1e-6,
            "aux-redirected send FX leaked into main_span (C2): main_peak={main_peak}"
        );

        // 2. Delay echo MUST arrive at ~1200 samples (25 ms, NOT 600 samples from 2x double-processing!)
        //    AND MUST ring smoothly on `aux0_out` long after the voice stopped (`aux_dirty[0] == 0` -> N4!).
        let early_gap_peak = aux0_out[500..900]
            .iter()
            .map(|f| f[0].abs())
            .fold(0.0f32, f32::max);
        let first_echo_peak = aux0_out[1150..1600]
            .iter()
            .map(|f| f[0].abs())
            .fold(0.0f32, f32::max);
        let second_echo_peak = aux0_out[2350..2800]
            .iter()
            .map(|f| f[0].abs())
            .fold(0.0f32, f32::max);
        assert!(
            early_gap_peak < 0.05,
            "delay echo arrived at half-time (double-processed C2!): early_gap_peak={early_gap_peak}"
        );
        assert!(
            first_echo_peak > 0.2,
            "aux send delay tail was hard-cut after aux_dirty==0 (N4!): first_echo_peak={first_echo_peak}"
        );
        assert!(
            second_echo_peak > 0.08 && second_echo_peak < first_echo_peak,
            "second echo must decay smoothly on aux stem: first={first_echo_peak} second={second_echo_peak}"
        );
    }
}

mod group_amp_and_bus_bypass {
    use crate::common::{
        build_prepared_engine as build_engine, dc_sample, mean_channel, on_ch as note_on, peak_abs,
        render_blocks_pos as render_blocks, sine_sample, zone_for,
    };
    use kontra_engine::ir;

    #[test]
    fn group_amp_phase_invert_lr_swap_direct_out_and_bus_bypass_inserts() {
        // 5A. Phase Invert: Group 0 normal + Group 1 phase-inverted playing same sine -> sum ≈ 0!
        {
            let sample = sine_sample(0, 440.0, 0.5, 4096);
            let g_norm = ir::Group {
                zones: vec![zone_for(0, 0..=127, 60, 4096)],
                ..ir::Group::DEFAULT
            };
            let mut g_inv = ir::Group {
                zones: vec![zone_for(0, 0..=127, 60, 4096)],
                ..ir::Group::DEFAULT
            };
            g_inv.set_phase_invert(true);
            let inst = ir::Instrument {
                samples: vec![sample.ir],
                groups: vec![g_norm, g_inv],
                ..ir::Instrument::DEFAULT
            };
            let (mut engine, _store) = build_engine(&inst, &[sample.source]);
            let out = render_blocks(&mut engine, 2048, 256, &[note_on(0, 0, 60, 1.0)]);
            let residual = peak_abs(&out);
            assert!(
                residual < 1e-5,
                "Normal + phase-inverted group must cancel to ~0, got residual {residual}"
            );
        }

        // 5B. L/R Channel Swap: input [0.8, 0.2] -> output [0.2, 0.8].
        {
            let sample = dc_sample(0, 0.8, 0.2, 4096);
            let mut g_swap = ir::Group {
                zones: vec![zone_for(0, 0..=127, 60, 4096)],
                ..ir::Group::DEFAULT
            };
            g_swap.set_swap_lr(true);
            let inst = ir::Instrument {
                samples: vec![sample.ir],
                groups: vec![g_swap],
                ..ir::Instrument::DEFAULT
            };
            let (mut engine, _store) = build_engine(&inst, &[sample.source]);
            let out = render_blocks(&mut engine, 1024, 256, &[note_on(0, 0, 60, 1.0)]);
            let l = mean_channel(&out[256..768], 0);
            let r = mean_channel(&out[256..768], 1);
            assert!(
                (l - 0.2).abs() < 0.02 && (r - 0.8).abs() < 0.02,
                "L/R swap must output L≈0.2, R≈0.8, got L={l}, R={r}"
            );
        }

        // 5C. Group Direct Out (bypassing Insert FX & direct stem 1).
        {
            let sample = dc_sample(0, 0.5, 0.5, 4096);
            let mut g_direct_main = ir::Group {
                zones: vec![zone_for(0, 60..=60, 60, 4096)],
                ..ir::Group::DEFAULT
            };
            g_direct_main.set_direct_out(Some(0));
            let mut g_direct_stem = ir::Group {
                zones: vec![zone_for(0, 64..=64, 64, 4096)],
                ..ir::Group::DEFAULT
            };
            g_direct_stem.set_direct_out(Some(1));
            let inst = ir::Instrument {
                samples: vec![sample.ir],
                groups: vec![g_direct_main, g_direct_stem],
                inserts: vec![Some(ir::Effect {
                    kind: ir::EffectKind::Gain(0.1),
                    bypass: false,
                    output: 1.0,
                    dry: 0.0,
                })],
                ..ir::Instrument::DEFAULT
            };
            let (mut engine, _store) = build_engine(&inst, std::slice::from_ref(&sample.source));
            assert!(engine.output_count() >= 2);
            let mut main_out = vec![[0.0; 2]; 1024];
            let mut stem1_out = vec![[0.0; 2]; 1024];
            let events = [note_on(0, 0, 60, 1.0)];
            for block in (0..1024).step_by(256) {
                let ev: Vec<_> = events
                    .iter()
                    .copied()
                    .filter(|e| e.at.0 >= block as u64 && e.at.0 < (block + 256) as u64)
                    .collect();
                engine.process_multi(
                    &mut [
                        &mut main_out[block..block + 256],
                        &mut stem1_out[block..block + 256],
                    ],
                    &ev,
                );
            }
            let main_lvl = mean_channel(&main_out[256..768], 0);
            assert!(
                (main_lvl - 0.5).abs() < 0.03,
                "Group DirectOut(0) must bypass 0.1x Instrument Insert FX: got {main_lvl}"
            );
            assert_eq!(peak_abs(&stem1_out), 0.0);

            let (mut engine2, _store2) = build_engine(&inst, &[sample.source]);
            let mut main2 = vec![[0.0; 2]; 1024];
            let mut stem1_2 = vec![[0.0; 2]; 1024];
            let ev64 = [note_on(0, 0, 64, 1.0)];
            for block in (0..1024).step_by(256) {
                let ev: Vec<_> = ev64
                    .iter()
                    .copied()
                    .filter(|e| e.at.0 >= block as u64 && e.at.0 < (block + 256) as u64)
                    .collect();
                engine2.process_multi(
                    &mut [
                        &mut main2[block..block + 256],
                        &mut stem1_2[block..block + 256],
                    ],
                    &ev,
                );
            }
            assert_eq!(
                peak_abs(&main2),
                0.0,
                "DirectOut(1) must not bleed into main"
            );
            let stem_lvl = mean_channel(&stem1_2[256..768], 0);
            assert!(
                (stem_lvl - 0.5).abs() < 0.03,
                "DirectOut(1) must play full level on stem 1: got {stem_lvl}"
            );
        }

        // 5D. Bus `-2` (`Bus::BYPASS_INSERTS`): bypasses Instrument Insert Rack while Bus 0 goes through it!
        {
            let sample = dc_sample(0, 0.5, 0.5, 4096);
            let g_bus0 = ir::Group {
                bus: 0,
                zones: vec![zone_for(0, 60..=60, 60, 4096)],
                ..ir::Group::DEFAULT
            };
            let g_bus_bypass = ir::Group {
                bus: 1,
                zones: vec![zone_for(0, 64..=64, 64, 4096)],
                ..ir::Group::DEFAULT
            };
            let inst = ir::Instrument {
                samples: vec![sample.ir],
                groups: vec![g_bus0, g_bus_bypass],
                buses: vec![
                    ir::Bus::new("Main"),
                    ir::Bus {
                        output: ir::Bus::BYPASS_INSERTS,
                        ..ir::Bus::new("BypassInsertFX")
                    },
                ],
                inserts: vec![Some(ir::Effect {
                    kind: ir::EffectKind::Gain(0.1),
                    bypass: false,
                    output: 1.0,
                    dry: 0.0,
                })],
                ..ir::Instrument::DEFAULT
            };

            let (mut eng_normal, _s1) = build_engine(&inst, std::slice::from_ref(&sample.source));
            assert_eq!(eng_normal.output_count(), 1);
            let out_bus0 = render_blocks(&mut eng_normal, 1024, 256, &[note_on(0, 0, 60, 1.0)]);
            let lvl_bus0 = mean_channel(&out_bus0[256..768], 0);

            let (mut eng_bypass, _s2) = build_engine(&inst, &[sample.source]);
            let out_bus1 = render_blocks(&mut eng_bypass, 1024, 256, &[note_on(0, 0, 64, 1.0)]);
            let lvl_bus1 = mean_channel(&out_bus1[256..768], 0);

            assert!(
                (lvl_bus0 - 0.05).abs() < 0.015,
                "Bus 0 must pass through 0.1x Instrument Insert FX: expected ~0.05, got {lvl_bus0}"
            );
            assert!(
                (lvl_bus1 - 0.50).abs() < 0.03,
                "Bus -2 (BYPASS_INSERTS) must bypass Instrument Insert FX: expected ~0.50, got {lvl_bus1}"
            );
        }

        // Sub-test 3: Group `direct_out` must STILL run summed Group Insert FX chains (not bypass them).
        {
            let frames = 4096usize;
            let sample = dc_sample(0, 0.5, 0.5, frames);
            let mut g_fx = ir::Group {
                envelope: ir::Envelope::GATE,
                zones: vec![zone_for(0, 60..=60, 60, frames as u64)],
                inserts: vec![Some(ir::Effect {
                    kind: ir::EffectKind::Gain(0.25),
                    bypass: false,
                    output: 1.0,
                    dry: 0.0,
                })],
                ..ir::Group::DEFAULT
            };
            g_fx.set_direct_out(Some(0));
            let inst = ir::Instrument {
                samples: vec![sample.ir.clone()],
                groups: vec![g_fx],
                inserts: vec![Some(ir::Effect {
                    kind: ir::EffectKind::Gain(0.1),
                    bypass: false,
                    output: 1.0,
                    dry: 0.0,
                })],
                ..ir::Instrument::DEFAULT
            };
            let (mut eng, _s) = build_engine(&inst, std::slice::from_ref(&sample.source));
            let out = render_blocks(&mut eng, 1024, 256, &[note_on(0, 0, 60, 1.0)]);
            let lvl = mean_channel(&out[256..768], 0);
            // Sample amp 0.5 * Group Insert Gain 0.25 = 0.125 (Instrument Insert 0.1 is bypassed!).
            assert!(
                (lvl - 0.125).abs() < 0.02,
                "direct_out group must run Group Insert FX (0.25) while bypassing Instrument Insert FX (0.1): got {lvl}"
            );
        }
    }

    #[test]
    fn runtime_disk_load_ir_sample_routes_async_off_thread_and_convolves() {
        use std::sync::Arc;

        use crate::common::RATE;
        use kontra_engine::{Engine, Plan, Prepared};
        use kontra_stream::{Store, StoreConfig};

        // Build a minimal 16-bit stereo PCM WAV containing a delayed Dirac impulse at frame 64.
        let ir_frames = 128u32;
        let data_bytes = ir_frames * 4;
        let mut wav = Vec::with_capacity(44 + data_bytes as usize);
        wav.extend_from_slice(b"RIFF");
        wav.extend_from_slice(&(36 + data_bytes).to_le_bytes());
        wav.extend_from_slice(b"WAVEfmt ");
        wav.extend_from_slice(&16u32.to_le_bytes());
        wav.extend_from_slice(&1u16.to_le_bytes()); // PCM
        wav.extend_from_slice(&2u16.to_le_bytes()); // stereo
        wav.extend_from_slice(&RATE.to_le_bytes());
        wav.extend_from_slice(&(RATE * 4).to_le_bytes());
        wav.extend_from_slice(&4u16.to_le_bytes());
        wav.extend_from_slice(&16u16.to_le_bytes());
        wav.extend_from_slice(b"data");
        wav.extend_from_slice(&data_bytes.to_le_bytes());
        for i in 0..ir_frames {
            let s: i16 = if i == 64 { 24_000 } else { 0 };
            wav.extend_from_slice(&s.to_le_bytes());
            wav.extend_from_slice(&s.to_le_bytes());
        }
        let ir_path = std::path::Path::new(env!("CARGO_TARGET_TMPDIR"))
            .join("parity_lane2_async_disk_ir.wav");
        std::fs::write(&ir_path, &wav).expect("write temp IR wav");
        let path_str = ir_path.to_str().expect("utf8 path").replace('\\', "/");

        let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
        let mut plan = Plan::new(
            vec![crate::common::dc_zone(&mut store, "conv_src", 0.5, 48_000)],
            16,
        );
        plan.inserts = vec![Some(ir::Effect {
            kind: ir::EffectKind::Convolution {
                impulse: ir::Impulse::NONE,
            },
            bypass: false,
            output: 1.0,
            dry: 0.0,
        })];
        let ksp = format!(
            r#"
on init
    declare $req_id := 0
end on
on controller
    if ($CC_NUM = 30)
        $req_id := load_ir_sample("{path_str}", 0, 1)
    end if
end on
on async_complete
    if ($NI_ASYNC_ID = $req_id)
        message("ir:" & $NI_ASYNC_EXIT_STATUS)
    end if
end on
"#
        );
        plan.scripts = vec![crate::common::ksp::compile_plan(&ksp)];
        let plan_arc = Arc::new(plan);
        let mut engine = Engine::new(Arc::clone(&plan_arc), store.client(), RATE);

        // Trigger external disk `load_ir_sample` at runtime (audio thread):
        // must queue an async EffectRequest instead of reading disk / building FFT synchronously.
        let mut block = vec![[0.0f32; 2]; 64];
        engine.process(&mut block, &[crate::common::cc_ch(0, 0, 30, 127)]);
        let mut reqs = Vec::new();
        engine.drain_requests(|r| reqs.push(r));
        assert_eq!(
            reqs.len(),
            1,
            "runtime disk load_ir_sample must emit an off-thread EffectRequest"
        );
        assert!(
            reqs[0].response.is_some(),
            "disk IR EffectRequest must carry staged response handle"
        );

        // Prepare off-thread and install back on the audio thread.
        let prepared = Prepared::new(reqs.remove(0), Some(&plan_arc), RATE);
        assert!(
            prepared.response_name().is_some(),
            "Prepared::new must resolve and decode disk IR off-thread"
        );
        let _old = engine.install(prepared);
        engine.process(&mut block, &[]);
        assert_eq!(engine.last_message(), "ir:1");

        // Play a note and confirm the installed disk IR produces wet convolved output.
        let mut out = vec![[0.0f32; 2]; 1024];
        engine.process(&mut out, &[note_on(128, 0, 60, 1.0)]);
        let peak = out.iter().flatten().fold(0.0f32, |m, &v| m.max(v.abs()));
        assert!(
            peak > 0.05,
            "installed off-thread disk IR convolver must produce wet audio: peak={peak}"
        );
    }
}
